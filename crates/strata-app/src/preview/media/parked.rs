// SPDX-License-Identifier: MIT

//! A neighbor's decoder, parked after its first picture.
//!
//! The sandboxed worker decodes until its pipe is full and then waits, so a
//! parked neighbor costs memory but no CPU. Selecting the file promotes the
//! worker to the player's budget and hands it over without a restart.

use std::{cell::RefCell, rc::Rc, time::Duration};

use strata_fs::services::SandboxedMedia;
use strata_preview::{
    media::{self, Header, Packet},
    sandbox::media::{Event, Session},
};

use super::stream::{Promoted, opening_position, recall_opening};

const POLL: Duration = Duration::from_millis(16);

#[cfg(test)]
type Start = fn(SandboxedMedia, u32) -> Result<Session, String>;

#[cfg(test)]
thread_local! {
    /// What starts a neighbor's decoder in tests: a fixture stream in the sandbox's place.
    pub(in crate::preview) static START: std::cell::Cell<Option<Start>> =
        const { std::cell::Cell::new(None) };
}

fn start_session(source: SandboxedMedia, tick: u32) -> Result<Session, String> {
    #[cfg(test)]
    if let Some(start) = START.get() {
        return start(source, tick);
    }
    Session::start_preload(source, tick)
}

/// Whether another neighbor decoder fits in the process's preload budget.
pub(in crate::preview) fn available() -> bool {
    Session::preload_available()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Decoding,
    Ready,
    Failed,
}

struct Inner {
    source: SandboxedMedia,
    session: Option<Session>,
    tick: u32,
    start_percent: u32,
    restore: Option<u64>,
    /// A restart at this tick waits for the cancelled worker to give its slot back.
    reopen: Option<u32>,
    /// Its header and first picture, which the player takes as already received.
    events: Vec<Event>,
    stage: Stage,
    timer: Option<glib::JoinHandle<()>>,
}

pub(in crate::preview) struct Parked {
    inner: Rc<RefCell<Inner>>,
}

impl Parked {
    /// Starts decoding `source` where a player would open it.
    pub(in crate::preview) fn start(
        source: SandboxedMedia,
        start_percent: u32,
    ) -> Result<Self, String> {
        let session = start_session(source.clone(), 0)?;
        let (start_percent, restore) = recall_opening(&source.path, start_percent);
        let inner = Rc::new(RefCell::new(Inner {
            source,
            session: Some(session),
            tick: 0,
            start_percent,
            restore,
            reopen: None,
            events: Vec::new(),
            stage: Stage::Decoding,
            timer: None,
        }));
        let weak = Rc::downgrade(&inner);
        let timer = glib::MainContext::ref_thread_default().spawn_local(async move {
            loop {
                glib::timeout_future(POLL).await;
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                let mut inner = inner.borrow_mut();
                if inner.advance() != Stage::Decoding {
                    inner.timer = None;
                    return;
                }
            }
        });
        inner.borrow_mut().timer = Some(timer);
        Ok(Self { inner })
    }

    /// The first picture is decoded and the worker is waiting.
    pub(in crate::preview) fn is_ready(&self) -> bool {
        self.inner.borrow().stage == Stage::Ready
    }

    pub(in crate::preview) fn is_failed(&self) -> bool {
        self.inner.borrow().stage == Stage::Failed
    }

    /// Whether this decodes `source`'s file, whatever size it was asked for.
    pub(in crate::preview) fn decodes(&self, source: &SandboxedMedia) -> bool {
        let own = &self.inner.borrow().source;
        own.path == source.path
            && own.backend == source.backend
            && own.input_owner == source.input_owner
            && own.audio_only == source.audio_only
    }

    /// Moves the worker onto the players' budget and hands it over. `None` while
    /// every player slot is taken, or when nothing was decoded.
    pub(super) fn promote(self) -> Option<Promoted> {
        let mut inner = self.inner.borrow_mut();
        if inner.stage != Stage::Ready || !inner.session.as_ref()?.promote() {
            return None;
        }
        Some(Promoted {
            session: inner.session.take()?,
            events: std::mem::take(&mut inner.events),
            tick: inner.tick,
            size: inner.source.size,
        })
    }
}

impl Drop for Parked {
    fn drop(&mut self) {
        if let Some(timer) = self.inner.borrow_mut().timer.take() {
            timer.abort();
        }
    }
}

impl Inner {
    fn advance(&mut self) -> Stage {
        if let Some(tick) = self.reopen
            && !self.restart(tick)
        {
            return self.stage;
        }
        while self.stage == Stage::Decoding {
            let Some(event) = self.session.as_ref().and_then(Session::receive) else {
                break;
            };
            match event {
                Event::Prepared(header) => self.prepared(header),
                Event::Packet(Packet::Frame(frame)) => {
                    self.events.push(Event::Packet(Packet::Frame(frame)));
                    self.stage = Stage::Ready;
                }
                Event::Packet(Packet::End(_)) | Event::Failed(_) => self.stage = Stage::Failed,
            }
            if self.reopen.is_some() {
                break;
            }
        }
        self.stage
    }

    fn prepared(&mut self, header: Header) {
        let restore = self.restore.take();
        let percent = std::mem::take(&mut self.start_percent);
        match opening_position(&header, restore, percent) {
            Some(position) => {
                let tick = media::seek_tick(position, header.duration_us);
                if let Some(session) = &self.session {
                    session.cancel();
                }
                self.reopen = Some(tick);
                self.restart(tick);
            }
            None => self.events.push(Event::Prepared(header)),
        }
    }

    /// Starts the decoder again at `tick` once the worker it replaces has exited.
    fn restart(&mut self, tick: u32) -> bool {
        if self
            .session
            .as_ref()
            .is_some_and(|session| !session.finished())
        {
            return false;
        }
        self.session = None;
        self.events.clear();
        self.reopen = None;
        match start_session(self.source.clone(), tick) {
            Ok(session) => {
                self.session = Some(session);
                self.tick = tick;
                true
            }
            Err(error) => {
                tracing::debug!(error, "neighbor preview restart failed");
                self.stage = Stage::Failed;
                false
            }
        }
    }
}

#[cfg(test)]
mod tests;
