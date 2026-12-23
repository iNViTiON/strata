// SPDX-License-Identifier: MIT

//! Streams that stand in for a sandboxed decoder in tests.

use super::*;
use crate::media::Frame;

pub fn stream(header: Header) -> Result<Session, String> {
    stream_to(header, header.duration_us)
}

pub fn stream_to(header: Header, end: u64) -> Result<Session, String> {
    stream_with_tone(header, end, None)
}

pub fn stream_tone(header: Header, frequency_hz: f32) -> Result<Session, String> {
    stream_with_tone(header, header.duration_us, Some(frequency_hz))
}

fn stream_with_tone(header: Header, end: u64, tone_hz: Option<f32>) -> Result<Session, String> {
    let slot = WorkerSlot::acquire().ok_or("Media previews are busy (four active players)")?;
    Ok(synthetic(header, end, slot, Duration::ZERO, tone_hz))
}

pub fn stream_preload(header: Header) -> Result<Session, String> {
    stream_preload_after_header(header, Duration::ZERO)
}

/// A preload worker whose first frame follows its header after `hold`, as a slow decoder's would.
pub fn stream_preload_after_header(header: Header, hold: Duration) -> Result<Session, String> {
    let slot = WorkerSlot::acquire_preload().ok_or("Neighbor previews are using every worker")?;
    Ok(synthetic(header, header.duration_us, slot, hold, None))
}

fn synthetic(
    header: Header,
    end: u64,
    slot: WorkerSlot,
    hold: Duration,
    tone_hz: Option<f32>,
) -> Session {
    let slot = Arc::new(slot);
    let worker_slot = slot.clone();
    let cancellation = Cancellation::default();
    let cancelled = cancellation.clone();
    let (sender, receiver) = mpsc::sync_channel(QUEUED_PACKETS);
    let worker = thread::spawn(move || {
        let slot = worker_slot;
        if send(&sender, Event::Prepared(header), &cancelled, &slot.parked).is_err() {
            return;
        }
        thread::sleep(hold);
        let end_tick = Header {
            duration_us: end,
            ..header
        }
        .ticks();
        // A tone follows the media timeline, so decoders that start at different ticks
        // or rates produce the same sound for the same moment.
        let mut sample_index = crate::media::samples_at(header.start_tick, header.fps);
        for tick in header.start_tick..end_tick {
            let bytes = crate::media::audio_bytes(header, tick);
            let samples = match tone_hz {
                Some(frequency) => sine_pcm(bytes, frequency, &mut sample_index),
                None => vec![0; bytes],
            };
            let frame = Frame {
                tick,
                pixels: vec![(tick % 255) as u8; header.video_bytes()],
                samples,
            };
            if send(
                &sender,
                Event::Packet(Packet::Frame(frame)),
                &cancelled,
                &slot.parked,
            )
            .is_err()
            {
                return;
            }
        }
        let _sent = send(
            &sender,
            Event::Packet(Packet::End(end)),
            &cancelled,
            &slot.parked,
        );
    });
    Session {
        cancellation,
        receiver,
        worker,
        slot,
    }
}

/// The PCM `count` sample frames of the tone `stream_tone` plays, from timeline sample `first`.
pub fn tone_pcm(frequency_hz: f32, first: u64, count: usize) -> Vec<u8> {
    sine_pcm(count * 4, frequency_hz, &mut first.clone())
}

fn sine_pcm(byte_len: usize, frequency_hz: f32, sample_index: &mut u64) -> Vec<u8> {
    let frames = byte_len / 4;
    let mut out = Vec::with_capacity(frames * 4);
    let step = std::f32::consts::TAU * frequency_hz / crate::media::SAMPLE_RATE as f32;
    for _ in 0..frames {
        let sample = ((*sample_index as f32 * step).sin() * 16_384.0) as i16;
        let le = sample.to_le_bytes();
        out.extend_from_slice(&[le[0], le[1], le[0], le[1]]);
        *sample_index += 1;
    }
    out
}

/// Holds `Prepared` and all frames until `release` signals (or drops), allowing tests to
/// observe the pre-first-frame stand-in state deterministically before releasing frame 1.
pub fn gated_stream(header: Header, release: mpsc::Receiver<()>) -> Result<Session, String> {
    gated_stream_with_tone(header, release, None)
}

/// A gated stream that plays the tone `stream_tone` plays.
pub fn gated_stream_tone(
    header: Header,
    release: mpsc::Receiver<()>,
    frequency_hz: f32,
) -> Result<Session, String> {
    gated_stream_with_tone(header, release, Some(frequency_hz))
}

fn gated_stream_with_tone(
    header: Header,
    release: mpsc::Receiver<()>,
    tone_hz: Option<f32>,
) -> Result<Session, String> {
    let slot = WorkerSlot::acquire().ok_or("Media previews are busy (four active players)")?;
    let slot = Arc::new(slot);
    let worker_slot = slot.clone();
    let cancellation = Cancellation::default();
    let cancelled = cancellation.clone();
    let (sender, receiver) = mpsc::sync_channel(QUEUED_PACKETS);
    let worker = thread::spawn(move || {
        let slot = worker_slot;
        loop {
            if cancelled.is_cancelled() {
                return;
            }
            match release.recv_timeout(std::time::Duration::from_millis(5)) {
                Ok(()) => break,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
        if send(&sender, Event::Prepared(header), &cancelled, &slot.parked).is_err() {
            return;
        }
        let end_tick = header.ticks();
        let mut sample_index = crate::media::samples_at(header.start_tick, header.fps);
        for tick in header.start_tick..end_tick {
            let bytes = crate::media::audio_bytes(header, tick);
            let frame = Frame {
                tick,
                pixels: vec![(tick % 255) as u8; header.video_bytes()],
                samples: match tone_hz {
                    Some(frequency) => sine_pcm(bytes, frequency, &mut sample_index),
                    None => vec![0; bytes],
                },
            };
            if send(
                &sender,
                Event::Packet(Packet::Frame(frame)),
                &cancelled,
                &slot.parked,
            )
            .is_err()
            {
                return;
            }
        }
        let _sent = send(
            &sender,
            Event::Packet(Packet::End(header.duration_us)),
            &cancelled,
            &slot.parked,
        );
    });
    Ok(Session {
        cancellation,
        receiver,
        worker,
        slot,
    })
}

pub fn failing_stream() -> Result<Session, String> {
    let slot = WorkerSlot::acquire().ok_or("Media previews are busy (four active players)")?;
    let slot = Arc::new(slot);
    let worker_slot = slot.clone();
    let cancellation = Cancellation::default();
    let cancelled = cancellation.clone();
    let (sender, receiver) = mpsc::sync_channel(QUEUED_PACKETS);
    let worker = thread::spawn(move || {
        let slot = worker_slot;
        let _sent = send(
            &sender,
            Event::Failed("failed to fill whole buffer".into()),
            &cancelled,
            &slot.parked,
        );
    });
    Ok(Session {
        cancellation,
        receiver,
        worker,
        slot,
    })
}

/// Emits `Prepared(header)`, `frames` decoded frames starting at `header.start_tick`,
/// and then `Event::Failed(error)` to simulate a mid-stream decoder failure.
pub fn failing_after(
    header: Header,
    frames: u32,
    error: impl Into<String>,
) -> Result<Session, String> {
    let slot = WorkerSlot::acquire().ok_or("Media previews are busy (four active players)")?;
    let slot = Arc::new(slot);
    let worker_slot = slot.clone();
    let cancellation = Cancellation::default();
    let cancelled = cancellation.clone();
    let (sender, receiver) = mpsc::sync_channel(QUEUED_PACKETS);
    let error = error.into();
    let worker = thread::spawn(move || {
        let slot = worker_slot;
        if send(&sender, Event::Prepared(header), &cancelled, &slot.parked).is_err() {
            return;
        }
        let end_tick = header.start_tick.saturating_add(frames).min(header.ticks());
        for tick in header.start_tick..end_tick {
            let frame = Frame {
                tick,
                pixels: vec![(tick % 255) as u8; header.video_bytes()],
                samples: vec![0; crate::media::audio_bytes(header, tick)],
            };
            if send(
                &sender,
                Event::Packet(Packet::Frame(frame)),
                &cancelled,
                &slot.parked,
            )
            .is_err()
            {
                return;
            }
        }
        let _sent = send(&sender, Event::Failed(error), &cancelled, &slot.parked);
    });
    Ok(Session {
        cancellation,
        receiver,
        worker,
        slot,
    })
}

/// A decoder that runs the real helper's decode in this process, without the sandbox, and
/// streams what it writes as a session would.
pub fn helper_stream(source: &SandboxedMedia, start_tick: u32) -> Result<Session, String> {
    let slot = WorkerSlot::acquire().ok_or("Media previews are busy (four active players)")?;
    let slot = Arc::new(slot);
    let worker_slot = slot.clone();
    let cancellation = Cancellation::default();
    let cancelled = cancellation.clone();
    let (sender, receiver) = mpsc::sync_channel(QUEUED_PACKETS);
    let directory = tempfile::tempdir().map_err(|error| error.to_string())?;
    let pipe = directory.path().join("decoded");
    rustix::fs::mkfifoat(
        rustix::fs::CWD,
        &pipe,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
    )
    .map_err(|error| error.to_string())?;
    let size = source.size.normalized();
    let arguments: Vec<String> = [
        if source.audio_only {
            "preview-audio"
        } else {
            "preview-media"
        },
        &source.path.to_string_lossy(),
        &pipe.to_string_lossy(),
        &super::super::command::media_size_argument(size),
        "software",
        &start_tick.to_string(),
    ]
    .map(str::to_owned)
    .into();
    let decoder = thread::spawn(move || crate::sandbox_helper::run(&arguments));
    let worker = thread::spawn(move || {
        let slot = worker_slot;
        let _directory = directory;
        let Ok(mut reader) = std::fs::File::open(&pipe) else {
            return;
        };
        let header = match Header::read(&mut reader, size, start_tick) {
            Ok(header) => header,
            Err(error) => {
                let _sent = send(
                    &sender,
                    Event::Failed(error.to_string()),
                    &cancelled,
                    &slot.parked,
                );
                return;
            }
        };
        if send(&sender, Event::Prepared(header), &cancelled, &slot.parked).is_err() {
            return;
        }
        let mut packets = Decoder::new(header);
        loop {
            match packets.read(&mut reader) {
                Ok(packet) => {
                    let end = matches!(packet, Packet::End(_));
                    if send(&sender, Event::Packet(packet), &cancelled, &slot.parked).is_err()
                        || end
                    {
                        break;
                    }
                }
                Err(error) => {
                    let _sent = send(
                        &sender,
                        Event::Failed(error.to_string()),
                        &cancelled,
                        &slot.parked,
                    );
                    break;
                }
            }
        }
        drop(reader);
        let _ = decoder.join();
    });
    Ok(Session {
        cancellation,
        receiver,
        worker,
        slot,
    })
}
