// SPDX-License-Identifier: MIT

use super::*;

const EXPANDED: MediaPreviewSize = MediaPreviewSize {
    width: 2600,
    height: 1440,
    expanded: true,
    max_fps: 60,
};

fn fast(width: u32, height: u32, start_tick: u32) -> Header {
    Header {
        width,
        height,
        audio: true,
        duration_us: 10_000_000,
        start_tick,
        fps: 60,
        native_fps: 60,
        raw_video: false,
    }
}

fn read(header: Header, size: MediaPreviewSize, start_tick: u32) -> io::Result<Header> {
    Header::read(&mut Cursor::new(hdr_bytes(header)), size, start_tick)
}

fn word(header: Header, offset: usize) -> u32 {
    let bytes = hdr_bytes(header);
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("a word"))
}

#[test]
fn the_header_carries_both_rates_and_keeps_the_flags_word_last() {
    let header = fast(640, 360, 120);
    let bytes = hdr_bytes(header);
    assert_eq!(bytes.len(), HEADER_BYTES);
    assert_eq!(&bytes[..8], b"STRRAW02");
    let words = [32, 36, 40, 44].map(|offset| word(header, offset));
    assert_eq!(words, [120, 60, 60, 0]);
    assert_eq!(read(header, EXPANDED, 60).expect("fast"), header);

    let raw = Header {
        raw_video: true,
        ..header
    };
    assert_eq!(word(raw, 44), 1);
    assert_eq!(read(raw, EXPANDED, 60).expect("raw"), raw);

    let slow_source = Header {
        native_fps: 30,
        fps: 30,
        start_tick: 60,
        ..header
    };
    assert_eq!(
        read(slow_source, EXPANDED, 60).expect("slow source"),
        slow_source
    );
}

#[test]
fn a_header_must_agree_with_the_request_it_answers() {
    let header = fast(640, 360, 120);
    for (bad, why) in [
        (Header { fps: 24, ..header }, "a rate that is not 30 or 60"),
        (
            Header {
                native_fps: 50,
                ..header
            },
            "a source rate that is not 30 or 60",
        ),
        (
            Header {
                start_tick: 61,
                ..header
            },
            "a start that is not the requested grid tick in this rate",
        ),
        (
            Header {
                width: 2561,
                height: 1441,
                ..header
            },
            "a frame too large for the pipe at 60",
        ),
    ] {
        assert!(read(bad, EXPANDED, 60).is_err(), "{why}");
    }
    assert!(
        read(header, MediaPreviewSize::new(640, 480), 60).is_err(),
        "the drawer never asks for 60"
    );
    assert!(
        read(header, EXPANDED.for_refresh_rate(30_000), 60).is_err(),
        "a 30 fps screen never asks for 60"
    );
    let large = Header {
        width: 3200,
        height: 1800,
        fps: 30,
        start_tick: 60,
        ..header
    };
    let screen = MediaPreviewSize::expanded(3200, 1800);
    assert_eq!(read(large, screen, 60).expect("large at 30"), large);
    let large_at_60 = Header {
        fps: 60,
        start_tick: 120,
        ..large
    };
    assert!(
        read(large_at_60, screen, 60).is_err(),
        "resolution comes before frame rate"
    );
    assert!(read(large, MediaPreviewSize::new(1280, 1280), 60).is_err());
}

#[test]
fn frame_rates_follow_the_source_the_screen_and_the_pipe() {
    assert_eq!(FAST_FRAME_PIXELS, 2560 * 1440);
    for (width, height, native, max, want) in [
        (1920, 1080, 60, 60, 60),
        (2560, 1440, 60, 60, 60),
        (2561, 1440, 60, 60, 30),
        (3840, 2160, 60, 60, 30),
        (1920, 1080, 60, 30, 30),
        (1920, 1080, 30, 60, 30),
        (0, 0, 60, 60, 60),
    ] {
        assert_eq!(
            frame_rate_for(width, height, native, max),
            want,
            "{width}x{height} source {native} screen {max}"
        );
    }
}

#[test]
fn audio_leads_two_seconds_at_either_rate() {
    for (fps, block, lead) in [(30, 6_400, 60), (60, 3_200, 120)] {
        let header = Header {
            fps,
            native_fps: fps,
            start_tick: 0,
            ..HDR
        };
        assert_eq!(
            (header.audio_bytes(), header.audio_lead_ticks()),
            (block, lead)
        );
        assert_eq!(audio_bytes(header, 0), block * (lead as usize + 1));
        assert_eq!(audio_bytes(header, 1), block);
        assert_eq!(
            audio_bytes(header, 0) - block,
            2 * SAMPLE_RATE as usize * 4,
            "the lead is two seconds of PCM"
        );
    }
    let silent = Header {
        audio: false,
        ..HDR
    };
    assert_eq!((silent.audio_bytes(), audio_bytes(silent, 0)), (0, 0));
}

#[test]
fn audio_timestamps_are_sample_exact_from_any_start_tick_and_across_a_rate_change() {
    for fps in [FPS, MAX_FPS] {
        for tick in (0..4_000).chain([123_457, 3_999_999]) {
            let samples = samples_at(tick, fps);
            assert_eq!(samples * u64::from(fps), u64::from(tick) * SAMPLE_RATE);
            assert_eq!(
                samples_to_us(samples),
                timestamp_at(tick, fps),
                "tick {tick} at {fps} fps"
            );
        }
    }
    for tick in 0..3_000 {
        assert_eq!(samples_at(tick, FPS), samples_at(tick * 2, MAX_FPS));
        assert_eq!(timestamp(tick), timestamp_at(tick * 2, MAX_FPS));
    }
    let origin = samples_at(1_000_001, FPS);
    let then = samples_at(2_000_100, MAX_FPS) - origin;
    assert_eq!(then, 2_000_100 * 800 - 1_000_001 * 1600);
    assert_ne!(
        timestamp_at(2_000_100, MAX_FPS) - timestamp(1_000_001),
        samples_to_us(then),
        "rounded microsecond differences are what the timeline must not use"
    );
}

#[test]
fn records_of_a_fast_decoder_are_checked_against_its_own_ticks() {
    let header = fast(2, 2, 120);
    let record = |tick: u32, audio: usize| {
        let mut bytes = Vec::new();
        Frame {
            tick,
            pixels: vec![1; header.video_bytes()],
            samples: vec![2; audio],
        }
        .write(&mut bytes, 60)
        .expect("frame");
        bytes
    };
    let mut decoder = Decoder::new(header);
    let first = record(120, audio_bytes(header, 120));
    assert!(matches!(
        decoder.read(&mut Cursor::new(&first)),
        Ok(Packet::Frame(frame)) if frame.samples.len() == 3_200 * 121
    ));
    let next = record(121, header.audio_bytes());
    assert!(matches!(
        decoder.read(&mut Cursor::new(&next)),
        Ok(Packet::Frame(_))
    ));
    assert!(
        Decoder::new(header)
            .read(&mut Cursor::new(record(120, 6_400)))
            .is_err(),
        "a 30 fps block is the wrong length at 60"
    );
    let mut stamped = record(122, header.audio_bytes());
    stamped[8..16].copy_from_slice(&timestamp(122).to_le_bytes());
    assert!(
        decoder.read(&mut Cursor::new(&stamped)).is_err(),
        "a 60 fps tick stamped on the 30 fps grid"
    );
    let end = end_bytes(122, timestamp_at(122, 60));
    assert!(matches!(
        decoder.read(&mut Cursor::new(&end)),
        Ok(Packet::End(_))
    ));
}

#[test]
fn the_unknown_duration_marker_fits_the_tick_count_at_the_fastest_rate() {
    assert!(MAX_DURATION_US * u64::from(MAX_FPS) / 1_000_000 <= u64::from(u32::MAX));
    let long = Header {
        duration_us: MAX_DURATION_US,
        ..fast(16, 16, 0)
    };
    assert_eq!(long.ticks(), u32::MAX);
    assert_eq!(long.seek_ticks(), 2_147_483_648);
}
