// SPDX-License-Identifier: MIT

use super::*;

fn sample_input(start_tick: u32, expanded: bool) -> Input {
    Input {
        header: Header {
            width: 320,
            height: 180,
            audio: true,
            duration_us: 3_600_000_000,
            start_tick,
            fps: 30,
            native_fps: 30,
            raw_video: false,
        },
        video: Some(0),
        audio: Some(1),
        cover: false,
        gif_period_us: None,
        raw_video: false,
        expanded,
    }
}

fn flattened_audio(frames: &[Frame]) -> Vec<u8> {
    frames
        .iter()
        .flat_map(|frame| frame.samples.iter().copied())
        .collect()
}

#[test]
fn the_expanded_view_decodes_at_the_source_frame_rate_up_to_the_screen_cap() {
    let directory = tempfile::tempdir().expect("fixtures");
    let fast = directory.path().join("fast.mkv");
    fixture(&fast, "320x180", 60, 1, true);

    let (header, frames, end) = decoded(&fast, "640x360:e@60", 0);
    assert_eq!((header.fps, header.native_fps), (60, 60));
    assert_eq!(frames.len(), 60);
    assert_eq!(frames[0].samples.len(), 3_200 * 121, "the lead, at 60");
    assert!(frames[1..].iter().all(|frame| frame.samples.len() == 3_200));
    assert_eq!(end, 1_000_000);
    assert!(frames.iter().any(|frame| audible(&frame.samples)));

    let (header, frames, _) = decoded(&fast, "640x360:e@30", 0);
    assert_eq!((header.fps, header.native_fps), (30, 60), "a slower screen");
    assert_eq!(frames.len(), 30);

    let (header, frames30, _) = decoded(&fast, "640x360", 0);
    assert_eq!((header.fps, header.native_fps), (30, 60), "the drawer");
    assert_eq!(frames30[0].samples.len(), 6_400 * 61);

    let (_, frames60, _) = decoded(&fast, "640x360:e@60", 0);
    assert_eq!(
        flattened_audio(&frames30),
        flattened_audio(&frames60),
        "the same PCM on the same timeline at either rate"
    );

    let (header, frames, _) = decoded(&fast, "640x360:e@60", 15);
    assert_eq!(
        header.start_tick, 30,
        "half a second in, at 60 ticks a second"
    );
    assert_eq!(frames[0].tick, 30);
    assert_eq!(frames.len(), 30);

    let slow = directory.path().join("slow.mkv");
    fixture(&slow, "320x180", 24, 1, false);
    let (header, _, _) = decoded(&slow, "640x360:e@60", 0);
    assert_eq!(
        (header.fps, header.native_fps),
        (30, 30),
        "a slow source stays at 30"
    );
}

#[test]
fn large_expanded_frames_keep_their_resolution_at_thirty_frames_a_second() {
    let directory = tempfile::tempdir().expect("fixtures");
    let large = directory.path().join("large.mkv");
    fixture(&large, "2880x1620", 60, 1, false);
    let (header, frames, _) = decoded(&large, "2880x1620:e@60", 0);
    assert_eq!((header.width, header.height), (2880, 1620));
    assert_eq!((header.fps, header.native_fps), (30, 60));
    assert_eq!(frames.len(), 30);

    let (header, _, _) = decoded(&large, "1280x720:e@60", 0);
    assert_eq!((header.width, header.height), (1280, 720));
    assert_eq!(header.fps, 60, "smaller frames can carry 60");

    let (header, _, _) = decoded(&large, "2880x1620", 0);
    assert_eq!(
        (header.width, header.height),
        (1280, 720),
        "the drawer's cap"
    );
}

#[test]
fn covers_gifs_and_webp_stay_on_the_seek_grid_in_the_expanded_view() {
    let directory = tempfile::tempdir().expect("fixtures");
    let gif = directory.path().join("loop.gif");
    ff(
        "-f lavfi -i testsrc2=size=64x48:rate=60:duration=1 -threads 1",
        &gif,
    );
    let (header, _, _) = decoded(&gif, "640x360:e@60", 0);
    assert_eq!((header.fps, header.native_fps), (30, 30));
}

#[test]
fn expanded_video_scales_carefully_and_at_the_decoders_rate() {
    let mut expanded = sample_input(215_700, true);
    expanded.header.fps = 60;
    expanded.header.native_fps = 60;
    let args = sw_args(&expanded, Track::Video).join(" ");
    assert!(args.contains("flags=bilinear"), "{args}");
    assert!(!args.contains("fast_bilinear"));
    assert!(args.contains("fps=60:start_time=0"), "{args}");
    assert!(args.contains("-ss 3595.000000"), "{args}");
    assert!(args.contains("-frames:v"), "{args}");

    let drawer = sw_args(&sample_input(107850, false), Track::Video).join(" ");
    assert!(drawer.contains("flags=fast_bilinear"), "{drawer}");
    assert!(drawer.contains("fps=30:start_time=0"), "{drawer}");
}

#[test]
fn the_probe_reads_the_source_frame_rate() {
    let size = MediaPreviewSize::expanded(1280, 720);
    let probed = |rate: &str| {
        let json = format!(
            r#"{{"streams":[{{"index":0,"codec_type":"video","width":320,"height":180,"avg_frame_rate":"{rate}"}}],"format":{{"duration":"2"}}}}"#
        );
        meta(json.as_bytes(), size, 30).expect("probe").header
    };
    for (rate, native, fps) in [
        ("30/1", 30, 30),
        ("24000/1001", 30, 30),
        ("60/1", 60, 60),
        ("60000/1001", 60, 60),
        ("50/1", 60, 60),
        ("31/1", 30, 30),
        ("0/0", 30, 30),
    ] {
        let header = probed(rate);
        assert_eq!((header.native_fps, header.fps), (native, fps), "{rate}");
        assert_eq!(header.start_tick, 30 * fps / 30, "{rate}");
    }
    let json = br#"{"streams":[{"index":0,"codec_type":"video","width":320,"height":180,"r_frame_rate":"60/1"}],"format":{"duration":"2"}}"#;
    assert_eq!(meta(json, size, 0).expect("r_frame_rate").header.fps, 60);
    assert_eq!(
        meta(json, MediaPreviewSize::new(640, 360), 0)
            .expect("drawer")
            .header
            .fps,
        30
    );
}
