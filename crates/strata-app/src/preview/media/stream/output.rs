// SPDX-License-Identifier: MIT

//! The stream's audio path: PCM to the sink, and what the sink reports.

use rune::{AudioEvent, AudioOutputState, AudioPushError};
use strata_preview::media::{self, Header};

#[cfg(test)]
use super::AUDIO_TAP;
use super::Stream;

impl Stream {
    pub(super) fn poll_audio_events(&mut self) {
        let Some(audio) = &self.audio else {
            return;
        };
        let mut device_lost = None;
        for event in audio.take_events() {
            if let AudioEvent::DeviceLost(reason) = event {
                device_lost = Some(reason);
            }
        }
        if let Some(reason) = device_lost {
            tracing::warn!(%reason, "audio output device lost; using silent clock");
            self.degrade_to_silent_clock();
        }
    }

    pub(super) fn degrade_to_silent_clock(&mut self) {
        self.ease_in.cancel();
        self.capture_progress(false);
        self.audio = None;
        self.audio_heard_us = 0;
        self.audio_anchored = false;
        self.audio_stuck_since = None;
        self.pending_audio.clear();
        self.audio_eos_pending = false;
        if self.playing && self.first_frame {
            self.anchor = Some((self.now, self.clock_us()));
            self.last_progress = Some(self.now);
        }
        self.flush_room();
    }

    pub(super) fn on_end(&mut self, duration: u64) {
        if self.meet_file_end(duration) {
            return;
        }
        self.handover = None;
        self.end = Some(duration);
        self.audio_eos_pending = self.audio.is_some();
        self.drain_pending_audio();
    }

    pub(super) fn queue_audio(&mut self, header: &Header, samples: Vec<u8>) {
        if self.audio.is_none() || samples.is_empty() {
            return;
        }
        let duration_samples = header.duration_us * media::SAMPLE_RATE / 1_000_000;
        for block in samples.chunks(header.audio_bytes()) {
            let position = self.audio_origin_samples + self.audio_queued_samples;
            let block_end = position + block.len() as u64 / 4;
            let limit = self.audio_limit(position, block_end, duration_samples);
            let samples_left = limit.saturating_sub(position);
            let max_frames = samples_left.min(block.len() as u64 / 4) as usize;
            let trimmed = &block[..max_frames * 4];
            if !trimmed.is_empty() {
                if let Some(history) = &mut self.history {
                    history.push(trimmed);
                }
                self.push_or_pend_audio(trimmed);
            }
            self.audio_queued_samples += block.len() as u64 / 4;
        }
    }

    /// Makes the audio handed on end exactly at output sample `sample`, with silence if
    /// the decoder's sound ran short of it.
    pub(super) fn pad_audio_to(&mut self, sample: u64) {
        if self.audio.is_none() {
            return;
        }
        let queued = self.audio_origin_samples + self.audio_queued_samples;
        if queued < sample {
            let silence = vec![0; (sample - queued) as usize * 4];
            if let Some(history) = &mut self.history {
                history.push(&silence);
            }
            self.push_or_pend_audio(&silence);
        }
        self.audio_queued_samples = sample - self.audio_origin_samples;
    }

    pub(super) fn push_or_pend_audio(&mut self, block: &[u8]) {
        #[cfg(test)]
        AUDIO_TAP.with_borrow_mut(|tap| {
            if let Some(tap) = tap {
                tap.extend_from_slice(block);
            }
        });
        if self.pending_audio.is_empty()
            && let Some(audio) = &self.audio
        {
            match audio.push_bytes(block) {
                Ok(written) if written >= block.len() => return,
                Ok(written) => {
                    self.pending_audio.push_back(block[written..].to_vec());
                    return;
                }
                Err(AudioPushError::Full) => {}
                Err(AudioPushError::DeviceLost) => {
                    self.degrade_to_silent_clock();
                    return;
                }
                Err(_) => return,
            }
        }
        self.pending_audio.push_back(block.to_vec());
    }

    pub(super) fn drain_pending_audio(&mut self) {
        let mut device_lost = false;
        while let Some(front) = self.pending_audio.front_mut() {
            let Some(audio) = &self.audio else {
                self.pending_audio.clear();
                break;
            };
            match audio.push_bytes(front) {
                Ok(written) if written >= front.len() => {
                    self.pending_audio.pop_front();
                }
                Ok(0) | Err(AudioPushError::Full) => break,
                Ok(written) => {
                    front.drain(..written);
                    break;
                }
                Err(AudioPushError::DeviceLost) => {
                    device_lost = true;
                    break;
                }
                Err(_) => {
                    self.pending_audio.pop_front();
                }
            }
        }
        if device_lost {
            self.degrade_to_silent_clock();
            return;
        }
        self.finish_audio_if_eos();
    }

    pub(super) fn finish_audio_if_eos(&mut self) {
        if self.audio_eos_pending && self.pending_audio.is_empty() {
            self.audio_eos_pending = false;
            if let Some(audio) = &self.audio {
                audio.finish();
            }
        }
    }

    pub(super) fn can_accept_more_audio(&self) -> bool {
        if !self.pending_audio.is_empty() {
            return false;
        }
        self.audio.as_ref().is_none_or(|audio| {
            !matches!(
                audio.state(),
                AudioOutputState::Draining | AudioOutputState::Ended
            ) && audio.free_bytes() >= self.header.map_or(0, Header::audio_bytes)
        })
    }
}
