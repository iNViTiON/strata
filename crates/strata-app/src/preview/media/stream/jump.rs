// SPDX-License-Identifier: MIT

//! Going to another moment of the clip without stopping.
//!
//! A second decoder starts at the new moment while the current one keeps playing. A
//! seek switches to it when its first picture is in. The next place of a repeat is
//! known ahead, so its decoder starts early and waits on its full pipe, and the
//! switch at the seam leaves the audio output and its clock running: media positions
//! map through the seams the output has played past.

use std::{collections::VecDeque, time::Duration};

use rune::Tx;
use strata_fs::services::MediaPreviewSize;
use strata_preview::{
    media::{self, Frame, Header, Packet},
    sandbox::media::{Event, Session},
};

use super::{
    PRESENTATION_QUEUE, Pump, SEEK_DELAY, SEEK_DWELL, Shown, Stream, handover::crossfade,
    start_session,
};

/// How often a decoder being warmed up is looked at.
const POLL: Duration = Duration::from_millis(8);
/// How often a warm decoder that found no spare worker tries again.
const RETRY: f64 = 0.25;
/// The least time before the end of a repeating file to start the decoder for its start.
const END_LEAD: f64 = 4.0;

/// A decoder started for a moment playback has yet to go to.
struct Warm {
    tick: u32,
    size: MediaPreviewSize,
    session: Session,
    /// Its header and first picture, once in.
    header: Option<Header>,
    first: Option<Frame>,
    started: f64,
    /// How long it took to have its first picture.
    latency: Option<f64>,
}

enum Warmed {
    Waiting,
    Ready,
    Failed,
}

impl Warm {
    fn read(&mut self, now: f64) -> Warmed {
        while self.first.is_none() {
            match self.session.receive() {
                None => return Warmed::Waiting,
                Some(Event::Prepared(header)) => self.header = Some(header),
                Some(Event::Packet(Packet::Frame(frame))) => {
                    self.latency = Some((now - self.started).max(0.0));
                    self.first = Some(frame);
                }
                Some(Event::Packet(Packet::End(_)) | Event::Failed(_)) => return Warmed::Failed,
            }
        }
        Warmed::Ready
    }
}

/// A seek whose decoder is not in yet.
struct Pending {
    target_us: u64,
    tick: u32,
    not_before: f64,
    warm: Option<Warm>,
}

#[derive(Default)]
pub(super) struct Jumps {
    pending: Option<Pending>,
    /// The decoder for the next place of a repeat.
    standby: Option<Warm>,
    /// Cancelled decoders whose workers have yet to exit.
    retired: Vec<Session>,
    /// The A and B marks of the A-B repeat, in microseconds.
    marks: (Option<u64>, Option<u64>),
    standby_after: f64,
    /// Where a standby decoder failed, so it is not started there again.
    failed_at: Option<u32>,
    /// The media time the current decoder's audio and pictures started from.
    from_us: u64,
    /// How far ahead of media time the output timeline runs for the current decoder, in samples.
    shift_samples: u64,
    /// The same, in microseconds, for what is being heard.
    heard_shift_us: u64,
    /// Switches the output has not played up to: `(output time, shift from there)`.
    seams: VecDeque<(u64, u64)>,
    /// The end mark the current decoder's audio was cut at.
    cut_us: Option<u64>,
    /// A seam reached before its decoder was ready, at this output sample.
    waiting: Option<u64>,
    /// How long the last warmed decoder took, in seconds.
    latency: Option<f64>,
    /// A size asked for while between places.
    pub(super) size_owed: bool,
}

impl Jumps {
    /// Drops every decoder and forgets the output timeline, keeping the marks.
    pub(super) fn reset(&mut self) {
        self.retire_pending();
        self.drop_standby();
        self.failed_at = None;
        self.reset_timeline(0);
    }

    fn reset_timeline(&mut self, from_us: u64) {
        self.from_us = from_us;
        self.shift_samples = 0;
        self.heard_shift_us = 0;
        self.seams.clear();
        self.cut_us = None;
        self.waiting = None;
    }

    fn retire(&mut self, warm: Warm) {
        warm.session.cancel();
        self.retired.push(warm.session);
    }

    fn drop_standby(&mut self) {
        if let Some(warm) = self.standby.take() {
            self.retire(warm);
        }
    }

    fn retire_pending(&mut self) {
        if let Some(warm) = self.pending.take().and_then(|pending| pending.warm) {
            self.retire(warm);
        }
    }

    /// The span of the A-B repeat, once both marks are set.
    fn span(&self) -> Option<(u64, u64)> {
        self.marks.0.zip(self.marks.1)
    }
}

impl Stream {
    /// Takes the A and B marks of the A-B repeat, so their decoder can start ahead.
    pub(in crate::preview::media) fn set_marks(
        &mut self,
        (start, end): (Option<Duration>, Option<Duration>),
    ) {
        let micros = |at: Option<Duration>| at.map(|at| at.as_micros() as u64);
        let marks = (micros(start), micros(end));
        if self.jumps.marks == marks {
            return;
        }
        self.jumps.marks = marks;
        self.jumps.failed_at = None;
        // Audio already cut at a mark that moved is missing from there on: start over in place.
        let stale = self.jumps.cut_us.is_some_and(|cut| marks.1 != Some(cut));
        if stale || self.jumps.waiting.is_some() {
            self.capture_progress(true);
            if !self.jump(self.position_us, false) {
                self.restart_at(self.position_us);
            }
        }
    }

    /// The target of a seek still on its way.
    pub(super) fn jump_target(&self) -> Option<u64> {
        self.jumps.pending.as_ref().map(|pending| pending.target_us)
    }

    /// Whether playback is between two places: a size change waits, and the file has not ended.
    pub(super) fn is_jumping(&self) -> bool {
        let jumps = &self.jumps;
        jumps.pending.is_some()
            || jumps.waiting.is_some()
            || jumps.cut_us.is_some()
            || !jumps.seams.is_empty()
    }

    /// Whether what shows can stay up while another decoder gets ready.
    fn can_jump(&self) -> bool {
        self.first_frame
            && !self.ended
            && !self.dormant
            && !self.suspended
            && self.restart.is_none()
            && self.pump.is_some()
    }

    fn tick_of(&self, position_us: u64) -> u32 {
        let duration = self
            .header
            .map_or(1, |header| self.end.unwrap_or(header.duration_us));
        media::seek_tick(position_us, duration)
    }

    /// Seeks by warming a decoder at `position_us` behind what plays. A `dwell` lets repeated
    /// seeks replace each other before one starts. Returns `false` when nothing can stay up.
    pub(super) fn jump(&mut self, position_us: u64, dwell: bool) -> bool {
        if !self.can_jump() {
            return false;
        }
        let tick = self.tick_within_marks(position_us, self.tick_of(position_us));
        let size = self.source.size;
        let recent = self
            .last_seek_start
            .filter(|&at| self.now - at < SEEK_DELAY);
        let replacing = self.jumps.pending.is_some();
        self.jumps.retire_pending();
        self.jumps.waiting = None;
        let warm = self
            .jumps
            .standby
            .take_if(|warm| warm.tick == tick && warm.size == size);
        // A run of seeks still starts one every `SEEK_DELAY`.
        let not_before = match (dwell && warm.is_none(), recent, replacing) {
            (true, Some(at), _) => (at + SEEK_DELAY).max(self.now + SEEK_DWELL),
            (true, None, true) => self.now + SEEK_DWELL,
            _ => self.now,
        };
        self.handover = None;
        self.jumps.pending = Some(Pending {
            target_us: media::timestamp(tick),
            tick,
            not_before,
            warm,
        });
        if !self.playing {
            self.paused_at = Some(self.now);
        }
        true
    }

    /// Gives up on staying up: the plain restart at `position_us`.
    fn fall_back(&mut self, position_us: u64) {
        self.restart_at(position_us);
        self.seeking = true;
    }

    /// Moves jumps and repeats on. Returns the picture a switch brought.
    pub(super) fn poll_jumps(&mut self, tx: &mut Tx) -> Option<Shown> {
        self.jumps.retired.retain(|session| !session.finished());
        if self.jumps.pending.is_some() {
            // Its worker matters more than a repeat that is no longer next.
            if !Session::spare_available() {
                self.jumps.drop_standby();
            }
            return self.poll_pending(tx);
        }
        let shown = self.poll_seam(tx);
        self.settle_size();
        self.maintain_standby(tx);
        shown
    }

    fn poll_pending(&mut self, tx: &mut Tx) -> Option<Shown> {
        let mut pending = self.jumps.pending.take()?;
        if pending.warm.is_none() {
            if self.now < pending.not_before {
                tx.wake_after(Duration::from_secs_f64(pending.not_before - self.now));
                self.jumps.pending = Some(pending);
                return None;
            }
            // A cancelled decoder gives its worker back before the next one starts.
            if !self.jumps.retired.is_empty() {
                tx.wake_after(POLL);
                self.jumps.pending = Some(pending);
                return None;
            }
            match self.warm(pending.tick) {
                Ok(warm) => {
                    self.last_seek_start = Some(self.now);
                    pending.warm = Some(warm);
                }
                Err(error) => {
                    tracing::debug!(error, "no spare media decoder; restarting to seek");
                    self.fall_back(pending.target_us);
                    tx.wake_after(Duration::ZERO);
                    return None;
                }
            }
        }
        let mut warm = pending.warm.take()?;
        match warm.read(self.now) {
            Warmed::Waiting => {
                pending.warm = Some(warm);
                self.jumps.pending = Some(pending);
                // The old decoder is not what is waited for.
                self.watchdog_rest();
                tx.wake_after(POLL);
                None
            }
            Warmed::Ready => {
                tx.wake_after(Duration::ZERO);
                self.switch_to(warm)
            }
            Warmed::Failed => {
                self.fall_back(pending.target_us);
                tx.wake_after(Duration::ZERO);
                None
            }
        }
    }

    fn warm(&mut self, tick: u32) -> Result<Warm, String> {
        let size = self.source.size;
        Ok(Warm {
            tick,
            size,
            session: start_session(self.source.clone(), tick)?,
            header: None,
            first: None,
            started: self.now,
            latency: None,
        })
    }

    /// Drops what plays and carries on from `warm`, which has its first picture.
    fn switch_to(&mut self, warm: Warm) -> Option<Shown> {
        let Warm {
            tick,
            size,
            session,
            header: Some(header),
            first: Some(mut first),
            latency,
            ..
        } = warm
        else {
            return None;
        };
        self.restart_at(media::timestamp(tick));
        self.restart = None;
        self.jumps.latency = latency;
        self.decoding_size = size;
        // The old sound was cut off mid-wave; ease the new one in.
        let silence = vec![0; first.samples.len()];
        first.samples = crossfade(&silence, &first.samples);
        self.pump = Some(Pump::adopt(session, self.session, self.inlet.clone()));
        let events = vec![Event::Prepared(header), Event::Packet(Packet::Frame(first))];
        let shown = self.receive(self.session, events, self.now);
        self.start_latency = latency;
        self.seeking = false;
        self.jumps.size_owed = self.source.size != self.decoding_size;
        shown
    }

    /// The output timeline starts over with a decoder at `tick`.
    pub(super) fn reset_jumps(&mut self, tick: u32) {
        self.jumps.retire_pending();
        self.jumps.reset_timeline(media::timestamp(tick));
    }

    /// Where a repeat goes next, if playback is in one.
    fn next_place(&self) -> Option<u32> {
        let duration = self.duration_us();
        if let Some((start, end)) = self.jumps.span() {
            return (self.jumps.from_us < end).then(|| self.tick_of(start));
        }
        // The B mark alone repeats nothing; A alone may be about to be joined by it.
        let near_end = duration.is_some_and(|duration| {
            let lead = END_LEAD.max(self.jumps.latency.unwrap_or(0.0) * 2.0);
            let lead = (lead * 1_000_000.0) as u64;
            // While a seam is still to be heard, the position is the last pass's.
            duration <= lead
                || (self.jumps.seams.is_empty()
                    && duration.saturating_sub(self.position_us) <= lead)
        });
        if self.looped && near_end {
            return Some(0);
        }
        self.jumps.marks.0.map(|start| self.tick_of(start))
    }

    /// Keeps a decoder waiting at the next place of a repeat, leaving a worker for others.
    fn maintain_standby(&mut self, tx: &mut Tx) {
        let wanted = self
            .next_place()
            .filter(|_| self.can_jump() && self.handover.is_none())
            .filter(|&tick| self.jumps.failed_at != Some(tick));
        let size = self.source.size;
        if self
            .jumps
            .standby
            .as_ref()
            .is_some_and(|warm| Some(warm.tick) != wanted || warm.size != size)
        {
            self.jumps.drop_standby();
        }
        let Some(tick) = wanted else {
            return;
        };
        if self.jumps.standby.is_none() {
            if self.now < self.jumps.standby_after {
                tx.wake_after(Duration::from_secs_f64(self.jumps.standby_after - self.now));
                return;
            }
            match spare_worker().and_then(|()| self.warm(tick)) {
                Ok(warm) => self.jumps.standby = Some(warm),
                Err(error) => {
                    tracing::debug!(error, "no spare media decoder for the repeat");
                    self.jumps.standby_after = self.now + RETRY;
                    tx.wake_after(Duration::from_secs_f64(RETRY));
                    return;
                }
            }
        }
        let now = self.now;
        let Some(warm) = self.jumps.standby.as_mut() else {
            return;
        };
        let was_ready = warm.first.is_some();
        match warm.read(now) {
            Warmed::Waiting => tx.wake_after(POLL),
            Warmed::Ready if !was_ready => self.jumps.latency = warm.latency,
            Warmed::Ready => {}
            Warmed::Failed => {
                self.jumps.drop_standby();
                self.jumps.failed_at = Some(tick);
            }
        }
    }

    /// The end mark as an output sample, while the current decoder runs towards it.
    fn end_mark_sample(&self) -> Option<u64> {
        let (_, end) = self.jumps.span()?;
        (self.jumps.from_us < end).then(|| self.jumps.shift_samples + samples_of(end))
    }

    /// `tick`, or the one before when rounding `position_us` to it would step over the end
    /// mark and so drop the repeat.
    pub(super) fn tick_within_marks(&self, position_us: u64, tick: u32) -> u32 {
        match self.jumps.span() {
            Some((_, end)) if position_us < end && media::timestamp(tick) >= end => {
                tick.saturating_sub(1)
            }
            _ => tick,
        }
    }

    /// Where the current decoder's audio stops, in output samples, for a block from
    /// `block_start` to `block_end`; `limit` is the file's end.
    pub(super) fn audio_limit(&mut self, block_start: u64, block_end: u64, limit: u64) -> u64 {
        let limit = self.jumps.shift_samples + limit;
        if let Some(cut) = self.jumps.cut_us {
            return limit.min(self.jumps.shift_samples + samples_of(cut));
        }
        // Sound already handed on past the mark cannot be taken back; nor is a seek on
        // its way held at it.
        let Some(cut) = self
            .end_mark_sample()
            .filter(|&cut| block_start <= cut && self.jumps.pending.is_none())
        else {
            return limit;
        };
        if block_end > cut {
            self.jumps.cut_us = self.jumps.span().map(|(_, end)| end);
        }
        limit.min(cut)
    }

    /// Takes a frame at or past the end mark as the moment to go back to the start mark.
    /// `false` lets the frame through.
    pub(super) fn meet_end_mark(&mut self, frame: &Frame) -> bool {
        if self.jumps.waiting.is_some() {
            return true;
        }
        let (Some(header), Some((_, end))) = (self.header, self.jumps.span()) else {
            return false;
        };
        let at = media::timestamp_at(frame.tick, header.fps);
        // With sound, the switch follows the audio cut; without, the mark alone.
        let sample = if self.audio.is_some() {
            (self.jumps.cut_us == Some(end)).then(|| self.jumps.shift_samples + samples_of(end))
        } else {
            self.end_mark_sample().filter(|_| self.position_us < end)
        };
        let Some(sample) = sample.filter(|_| self.first_frame && at >= end) else {
            return false;
        };
        if self.jumps.pending.is_none() {
            let start = self.jumps.span().map_or(0, |(start, _)| start);
            self.reach_seam(sample, self.tick_of(start));
        }
        true
    }

    /// The decoder reached the file's end: repeats go on from their next place.
    pub(super) fn meet_file_end(&mut self, duration_us: u64) -> bool {
        if self.jumps.waiting.is_some() {
            return true;
        }
        let place = match self.jumps.span() {
            Some((start, _)) => Some(self.tick_of(start)),
            None => self.looped.then_some(0),
        };
        let Some(tick) = place.filter(|_| self.jumps.pending.is_none()) else {
            return false;
        };
        let standing = self.jumps.standby.as_ref().map(|warm| warm.tick);
        // Without a decoder for it or a worker to spare, the plain restart takes over.
        if standing != Some(tick) && !(self.playing && Session::spare_available()) {
            return false;
        }
        self.reach_seam(self.jumps.shift_samples + samples_of(duration_us), tick);
        true
    }

    fn reach_seam(&mut self, sample: u64, tick: u32) {
        let now = self.now;
        if self
            .jumps
            .standby
            .as_ref()
            .is_some_and(|warm| warm.tick != tick)
        {
            self.jumps.drop_standby();
        }
        if self.jumps.standby.is_none() {
            // A span shorter than the audio's lead reaches its end before the next poll.
            self.jumps.standby = self.warm(tick).ok();
        }
        match self.jumps.standby.as_mut().map(|warm| warm.read(now)) {
            Some(Warmed::Ready) => self.cross(sample),
            _ => self.jumps.waiting = Some(sample),
        }
    }

    /// A seam reached before its decoder was ready holds the last picture until it is.
    fn poll_seam(&mut self, tx: &mut Tx) -> Option<Shown> {
        let sample = self.jumps.waiting?;
        let now = self.now;
        match self.jumps.standby.as_mut().map(|warm| warm.read(now)) {
            Some(Warmed::Waiting) => {
                self.watchdog_rest();
                tx.wake_after(POLL);
                None
            }
            Some(Warmed::Ready) => {
                tx.wake_after(Duration::ZERO);
                self.cross(sample);
                None
            }
            Some(Warmed::Failed) | None => {
                let back = self.jumps.span().map_or(0, |(start, _)| start);
                self.jumps.drop_standby();
                self.fall_back(back);
                tx.wake_after(Duration::ZERO);
                None
            }
        }
    }

    /// Joins the standby decoder onto the output at `sample`, without touching the sink.
    fn cross(&mut self, sample: u64) {
        let Some(Warm {
            tick,
            size,
            session,
            header: Some(header),
            first: Some(first),
            latency,
            ..
        }) = self.jumps.standby.take()
        else {
            return;
        };
        // A size on its way was lining up with the decoder being left.
        if self.handover.take().is_some() {
            self.jumps.size_owed = true;
        }
        self.pad_audio_to(sample);
        self.hold_silent_clock_at(media::samples_to_us(sample));
        let from = media::samples_at(tick, media::FPS);
        let shift = sample.saturating_sub(from);
        self.jumps
            .seams
            .push_back((media::samples_to_us(sample), media::samples_to_us(shift)));
        self.jumps.shift_samples = shift;
        self.jumps.from_us = media::timestamp(tick);
        self.jumps.cut_us = None;
        self.jumps.waiting = None;
        self.jumps.latency = latency;
        if let Some(pump) = self.pump.take() {
            pump.cancel();
            if !pump.finished() {
                self.stopping = Some(pump);
            }
        }
        self.session += 1;
        let pump = Pump::adopt(session, self.session, self.inlet.clone());
        // Its first picture is already out of the worker.
        pump.room.set(PRESENTATION_QUEUE - 1);
        self.pump = Some(pump);
        self.header = Some(header);
        self.decoding_size = size;
        self.last_tick = None;
        self.end = None;
        self.audio_eos_pending = false;
        self.accept_frame(first);
    }

    /// A silent clock runs on while a late decoder reaches a seam. What it ran past the seam
    /// at `seam_us` is not taken off the next pass.
    fn hold_silent_clock_at(&mut self, seam_us: u64) {
        let Some((since, from)) = self.anchor else {
            return;
        };
        let played = ((self.now - since).max(0.0) * 1_000_000.0) as u64;
        if from.saturating_add(played) > seam_us {
            self.anchor = Some((self.now, seam_us));
        }
    }

    /// The output time of media time `media_us` from the current decoder.
    pub(super) fn output_us(&self, media_us: u64) -> u64 {
        media_us + media::samples_to_us(self.jumps.shift_samples)
    }

    /// The output time now playing.
    pub(super) fn clock_us(&self) -> u64 {
        self.position_us + self.jumps.heard_shift_us
    }

    /// The furthest the output time runs: the file's end, or a seam yet to be joined.
    pub(super) fn clock_limit(&self) -> u64 {
        let end = self
            .end
            .or(self.header.map(|header| header.duration_us))
            .map_or(u64::MAX, |end| self.output_us(end));
        let cut = self
            .jumps
            .cut_us
            .map(|cut| self.jumps.shift_samples + samples_of(cut));
        let silent = self
            .end_mark_sample()
            .filter(|_| self.audio.is_none())
            .filter(|&sample| media::samples_to_us(sample) >= self.clock_us());
        let seam = self
            .jumps
            .waiting
            .or(cut)
            .or(silent)
            // Just short of it: a playhead on the end mark reads as one that ran past.
            .map_or(u64::MAX, |sample| {
                media::samples_to_us(sample).saturating_sub(1)
            });
        end.min(seam)
    }

    /// Moves the media position to what plays at output time `clock_us`. True when it changed.
    pub(super) fn set_clock(&mut self, clock_us: u64) -> bool {
        while let Some(&(at, shift)) = self.jumps.seams.front()
            && at <= clock_us
        {
            self.jumps.heard_shift_us = shift;
            self.jumps.seams.pop_front();
        }
        let position = clock_us.saturating_sub(self.jumps.heard_shift_us);
        std::mem::replace(&mut self.position_us, position) != position
    }

    /// A size asked for while between places goes on once there.
    fn settle_size(&mut self) {
        if !self.jumps.size_owed || self.is_jumping() {
            return;
        }
        self.jumps.size_owed = false;
        let (size, now) = (self.source.size, self.now);
        if size != self.decoding_size && !self.hand_over(size, now) {
            self.resized_at = Some(now);
        }
    }

    fn watchdog_rest(&mut self) {
        self.audio_stuck_since = None;
        if self.playing {
            self.last_progress = Some(self.now);
        }
    }
}

fn samples_of(us: u64) -> u64 {
    (u128::from(us) * u128::from(media::SAMPLE_RATE) / 1_000_000) as u64
}

/// Whether a decoder nobody asked for can start and still leave one worker free.
fn spare_worker() -> Result<(), String> {
    if Session::spare_available() {
        Ok(())
    } else {
        Err(strata_preview::sandbox::media::BUSY_ERROR.to_owned())
    }
}
