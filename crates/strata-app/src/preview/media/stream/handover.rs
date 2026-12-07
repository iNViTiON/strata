// SPDX-License-Identifier: MIT

//! Changing the decode size or frame rate of a playing stream without a restart.
//!
//! A second decoder starts at the new size a little ahead of the playhead and
//! decodes in the background while the first keeps playing. When the first
//! delivers a frame at the same moment as one the second has ready, the stream
//! switches: earlier frames and their audio came from the first decoder, later
//! ones from the second, and the audio output and the playback clock carry on
//! unchanged. The two may run at different frame rates; both start and meet on
//! whole ticks of the 30 fps seek grid.

use std::time::Duration;

use rune::Tx;
use strata_fs::services::MediaPreviewSize;
use strata_preview::{
    media::{self, Frame, Header, Packet},
    sandbox::media::{Event, Session},
};

use super::{Pump, Stream, start_session};

/// A second decoder that has not lined up with the first within this long is dropped.
pub(super) const TIMEOUT: f64 = 4.0;
/// Until a decoder has measured its own start-up time, assume this.
const DEFAULT_LATENCY: f64 = 0.7;
const LEAD_MARGIN: f64 = 1.2;
const MIN_LEAD: f64 = 0.25;
const MAX_LEAD: f64 = 1.5;
/// How often the second decoder is looked at while it catches up.
const POLL: Duration = Duration::from_millis(16);
/// How often a handover that found no free worker tries again.
const RETRY: f64 = 0.25;
/// A handover this close to the end is not worth a second decoder.
const MIN_TICKS_LEFT: u32 = 8;
/// A crossfade at the seam lasts this many 48 kHz sample frames: 10 ms.
const FADE_FRAMES: usize = (media::SAMPLE_RATE as usize) / 100;

pub(super) struct Handover {
    size: MediaPreviewSize,
    stage: Stage,
}

enum Stage {
    /// No worker was free; the first decoder carries on and this tries again.
    Waiting {
        retry_at: f64,
    },
    Decoding(Decoding),
}

struct Decoding {
    session: Session,
    header: Option<Header>,
    /// The frame of the new decoder that waits for the old one to reach its moment.
    pending: Option<Frame>,
    started: f64,
}

enum Reached {
    /// Nothing at this moment yet.
    Not,
    /// The frame at this moment is `pending`.
    Frame,
    /// The new decoder failed or ended before it lined up.
    Lost,
}

impl Decoding {
    /// Reads what the new decoder has produced, up to the frame at the moment of
    /// tick `tick` of a decoder running at `fps`. Frames from before that moment are
    /// dropped; a frame from after it waits.
    fn reach(&mut self, tick: u32, fps: u32) -> Reached {
        loop {
            if let (Some(frame), Some(header)) = (&self.pending, self.header) {
                match moment(frame.tick, header.fps, tick, fps) {
                    std::cmp::Ordering::Less => self.pending = None,
                    std::cmp::Ordering::Equal => {
                        return Reached::Frame;
                    }
                    std::cmp::Ordering::Greater => return Reached::Not,
                }
            }
            match self.session.receive() {
                None => return Reached::Not,
                Some(Event::Prepared(header)) => self.header = Some(header),
                Some(Event::Packet(Packet::Frame(frame))) => self.pending = Some(frame),
                Some(Event::Packet(Packet::End(_)) | Event::Failed(_)) => return Reached::Lost,
            }
        }
    }
}

/// Compares the moments of tick `a` at `a_fps` and tick `b` at `b_fps`.
fn moment(a: u32, a_fps: u32, b: u32, b_fps: u32) -> std::cmp::Ordering {
    (u64::from(a) * u64::from(b_fps)).cmp(&(u64::from(b) * u64::from(a_fps)))
}

impl Stream {
    /// The size a handover is waiting for a worker or decoding for.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "called by features that decode larger than the drawer"
        )
    )]
    pub(in crate::preview::media) fn handing_over(&self) -> Option<MediaPreviewSize> {
        self.handover.as_ref().map(|handover| handover.size)
    }

    /// The size the decoder now feeding the stream was started at.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "called by features that decode larger than the drawer"
        )
    )]
    pub(in crate::preview::media) fn decoding_size(&self) -> MediaPreviewSize {
        self.decoding_size
    }

    /// Asks the stream to decode at `size` without stopping: a second decoder starts
    /// in the background and takes over at a frame both have. Returns `false` when the
    /// stream is not in a state for it (not playing, still starting, ended, asleep or
    /// seeking), and the caller should `resize` the plain way. Repeating a request for
    /// a size already on its way is free, and a request for the size the decoder
    /// already has cancels one for another size.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "called by features that decode larger than the drawer"
        )
    )]
    pub(in crate::preview::media) fn hand_over(
        &mut self,
        size: MediaPreviewSize,
        now: f64,
    ) -> bool {
        self.now = now;
        if self
            .handover
            .as_ref()
            .is_some_and(|handover| handover.size == size)
        {
            return true;
        }
        if !self.can_hand_over() {
            return false;
        }
        self.handover = None;
        self.source.size = size;
        self.resized_at = None;
        if size == self.decoding_size {
            return true;
        }
        self.begin_handover(size);
        true
    }

    fn can_hand_over(&self) -> bool {
        self.playing
            && self.first_frame
            && self.end.is_none()
            && !self.dormant
            && !self.seeking
            && self.restart.is_none()
            && self.pump.is_some()
            && !self.has_fatal_error()
            && self.has_video()
    }

    fn begin_handover(&mut self, size: MediaPreviewSize) {
        let Some(header) = self.header else {
            return;
        };
        self.capture_progress(true);
        let lead =
            (self.start_latency.unwrap_or(DEFAULT_LATENCY) * LEAD_MARGIN).clamp(MIN_LEAD, MAX_LEAD);
        let playhead = media::seek_tick(self.position_us, header.duration_us);
        let start = playhead + (lead * f64::from(media::FPS)).round() as u32;
        if start + MIN_TICKS_LEFT >= header.seek_ticks() {
            return;
        }
        let stage = match start_session(self.source.clone(), start) {
            Ok(session) => Stage::Decoding(Decoding {
                session,
                header: None,
                pending: None,
                started: self.now,
            }),
            Err(error) => {
                tracing::debug!(error, "media handover could not start");
                Stage::Waiting {
                    retry_at: self.now + RETRY,
                }
            }
        };
        self.handover = Some(Handover { size, stage });
    }

    /// A handover given up because playback paused leaves the old decoder showing, while
    /// the source already holds the size asked for: let the plain restart carry it out.
    fn restart_for_size_if_paused(&mut self) {
        if !self.playing && self.source.size != self.decoding_size {
            self.resized_at = Some(self.now);
        }
    }

    /// Feeds the second decoder and retries a handover that had no worker.
    pub(super) fn poll_handover(&mut self, tx: &mut Tx) {
        let Some(handover) = self.handover.take() else {
            return;
        };
        if !self.can_hand_over() {
            self.restart_for_size_if_paused();
            return;
        }
        let Handover { size, stage } = handover;
        let stage = match stage {
            Stage::Waiting { retry_at } if self.now < retry_at => {
                tx.wake_after(Duration::from_secs_f64(retry_at - self.now));
                Stage::Waiting { retry_at }
            }
            Stage::Waiting { .. } => {
                self.begin_handover(size);
                if self.handover.is_some() {
                    tx.wake_after(POLL);
                }
                return;
            }
            Stage::Decoding(mut decoding) => {
                if self.now - decoding.started > TIMEOUT {
                    tracing::debug!("media handover dropped: the new decoder did not line up");
                    return;
                }
                let Some(current) = self.header else {
                    return;
                };
                let next = self.last_tick.map_or(0, |tick| tick + 1);
                if matches!(decoding.reach(next, current.fps), Reached::Lost) {
                    tracing::debug!("media handover dropped: the new decoder stopped");
                    return;
                }
                tx.wake_after(POLL);
                Stage::Decoding(decoding)
            }
        };
        self.handover = Some(Handover { size, stage });
    }

    /// If the new decoder has the frame at the moment of `outgoing`, switches to it and
    /// returns that frame, with the audio of its first block crossfaded from `outgoing`'s.
    pub(super) fn switch_at(&mut self, outgoing: &Frame) -> Option<Frame> {
        let current = self.header?;
        let Handover { size, stage } = self.handover.take()?;
        let mut decoding = match stage {
            Stage::Decoding(decoding) => decoding,
            waiting @ Stage::Waiting { .. } => {
                self.handover = Some(Handover {
                    size,
                    stage: waiting,
                });
                return None;
            }
        };
        let mut seam = match decoding.reach(outgoing.tick, current.fps) {
            Reached::Frame => decoding.pending.take()?,
            Reached::Not => {
                self.handover = Some(Handover {
                    size,
                    stage: Stage::Decoding(decoding),
                });
                return None;
            }
            Reached::Lost => return None,
        };
        let next = decoding
            .header
            .filter(|next| next.audio == current.audio && next.width > 0)?;
        // The first record of a decoder carries the whole audio lead, all but its last
        // block already delivered by the first decoder.
        let block = next.audio_bytes();
        if block > 0 && seam.samples.len() > block {
            seam.samples.drain(..seam.samples.len() - block);
        }
        if !outgoing.samples.is_empty() && !seam.samples.is_empty() {
            seam.samples = crossfade(&outgoing.samples, &seam.samples);
        }
        if let Some(pump) = self.pump.take() {
            pump.cancel();
            if !pump.finished() {
                self.stopping = Some(pump);
            }
        }
        self.session += 1;
        self.pump = Some(Pump::adopt(
            decoding.session,
            self.session,
            self.inlet.clone(),
        ));
        self.header = Some(next);
        self.decoding_size = size;
        tracing::debug!(
            width = next.width,
            height = next.height,
            fps = next.fps,
            "sandboxed media handed over to a new decoder"
        );
        Some(seam)
    }
}

/// 16-bit stereo audio at 48 kHz, eased from `outgoing` to `incoming` over the
/// first 10 ms. Decoders that start from a seek can land a few samples apart
/// (Opus does), which a straight join turns into a click. The chunks may differ
/// in length when the decoders run at different frame rates.
pub(super) fn crossfade(outgoing: &[u8], incoming: &[u8]) -> Vec<u8> {
    const BYTES_PER_FRAME: usize = 4;
    let mut mixed = incoming.to_vec();
    let fade = FADE_FRAMES
        .min(mixed.len() / BYTES_PER_FRAME)
        .min(outgoing.len() / BYTES_PER_FRAME);
    for frame in 0..fade {
        let weight = frame as f32 / fade as f32;
        for byte in (frame * BYTES_PER_FRAME..(frame + 1) * BYTES_PER_FRAME).step_by(2) {
            let sample = |data: &[u8]| f32::from(i16::from_le_bytes([data[byte], data[byte + 1]]));
            let value = sample(outgoing) * (1.0 - weight) + sample(incoming) * weight;
            mixed[byte..byte + 2].copy_from_slice(&(value.round() as i16).to_le_bytes());
        }
    }
    mixed
}
