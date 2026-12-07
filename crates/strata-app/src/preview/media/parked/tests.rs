// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    sync::Mutex,
    time::{Duration, Instant},
};

use strata_fs::services::MediaPreviewSize;
use strata_preview::{
    media::Header,
    sandbox::{MediaPreviewBackend, media::fixtures},
};
use strata_test_support::PrivateContext;

use super::*;

thread_local! {
    static STARTS: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
}

// The worker budgets are process-wide, so tests that count them cannot overlap.
static SERIAL: Mutex<()> = Mutex::new(());

struct Hook {
    _serial: std::sync::MutexGuard<'static, ()>,
}

impl Hook {
    fn install(start: Start) -> Self {
        let guard = SERIAL.lock().unwrap_or_else(|p| p.into_inner());
        STARTS.with_borrow_mut(Vec::clear);
        START.set(Some(start));
        Self { _serial: guard }
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        START.set(None);
    }
}

fn header(start_tick: u32) -> Header {
    Header {
        width: 16,
        height: 16,
        audio: false,
        duration_us: 10_000_000,
        start_tick,
        fps: 30,
        native_fps: 30,
        raw_video: false,
    }
}

fn recording(_: SandboxedMedia, tick: u32) -> Result<Session, String> {
    STARTS.with_borrow_mut(|starts| starts.push(tick));
    fixtures::stream_preload(header(tick))
}

fn source(name: &str) -> SandboxedMedia {
    SandboxedMedia {
        path: format!("/neighbors/{name}").into(),
        size: MediaPreviewSize::new(320, 180),
        backend: MediaPreviewBackend::Software,
        input_owner: None,
        audio_only: false,
        known_audio_duration_us: None,
    }
}

fn on_private_context(test: impl FnOnce(&glib::MainContext)) {
    let context = PrivateContext::new();
    context
        .with_thread_default(|| test(&context))
        .expect("private main context");
}

fn run_until(context: &glib::MainContext, parked: &Parked, done: impl Fn(&Parked) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(parked) {
        assert!(Instant::now() < deadline, "parked decoder deadline");
        context.iteration(false);
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_neighbor_opens_where_a_player_would_and_hands_over_what_it_read() {
    let _hook = Hook::install(recording);
    on_private_context(|context| {
        let parked = Parked::start(source("clip.mp4"), 50).expect("a free preload worker");
        run_until(context, &parked, Parked::is_ready);
        assert_eq!(STARTS.with_borrow(Clone::clone), [0, 150]);

        let mut larger = source("clip.mp4");
        larger.size = MediaPreviewSize::new(1280, 720);
        let mut audio = source("clip.mp4");
        audio.audio_only = true;
        assert!(parked.decodes(&larger));
        assert!(!parked.decodes(&source("other.mp4")) && !parked.decodes(&audio));

        let promoted = parked.promote().expect("a free player slot");
        assert_eq!(promoted.tick, 150);
        assert!(matches!(
            promoted.events.as_slice(),
            [Event::Prepared(_), Event::Packet(Packet::Frame(_))]
        ));
    });
}

#[test]
fn a_neighbor_whose_decoder_fails_is_reported_failed() {
    let _hook = Hook::install(|_, _| fixtures::failing_stream());
    on_private_context(|context| {
        let parked = Parked::start(source("clip.mp4"), 0).expect("a free worker");
        run_until(context, &parked, Parked::is_failed);
        assert!(!parked.is_ready() && parked.promote().is_none());
    });
}
