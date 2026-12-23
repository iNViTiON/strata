// SPDX-License-Identifier: MIT

use std::{sync::mpsc, time::Instant};

use super::*;
use crate::preview::media::stream::{AUDIO_TAP, handover::crossfade};

pub(super) const TONE_HZ: f32 = 440.0;
pub(super) const DURATION_US: u64 = 10_000_000;
/// Not a whole number of ticks at either rate, and 48,480 samples.
const UNEVEN_US: u64 = 1_010_000;
pub(super) const DRAWER: MediaPreviewSize = MediaPreviewSize {
    width: 320,
    height: 180,
    expanded: false,
    max_fps: 30,
};

thread_local! {
    /// Starts of the clip that report no free worker before one is given.
    pub(super) static BUSY: Cell<u32> = const { Cell::new(0) };
    /// Keeps a gated decoder waiting.
    pub(super) static GATES: RefCell<Vec<mpsc::Sender<()>>> = const { RefCell::new(Vec::new()) };
    pub(super) static LATE: Cell<LateStart> = const { Cell::new(LateStart::Normal) };
}

#[derive(Clone, Copy)]
pub(super) enum LateStart {
    Normal,
    /// Later starts never produce a header.
    Gated,
    /// Later starts fail at once.
    Failing,
}

fn header_for(size: MediaPreviewSize, grid_tick: u32, duration_us: u64) -> Header {
    let size = size.normalized();
    let (width, height) = (size.width as u32 / 10, size.height as u32 / 10);
    let native_fps = 60;
    let fps = if size.expanded {
        media::frame_rate_for(width * 10, height * 10, native_fps, size.max_fps)
    } else {
        30
    };
    Header {
        width,
        height,
        audio: true,
        duration_us,
        start_tick: grid_tick * fps / 30,
        fps,
        native_fps,
        raw_video: false,
    }
}

fn clip(source: SandboxedMedia, grid_tick: u32, duration_us: u64) -> Result<Session, String> {
    SPAWNS.set(SPAWNS.get() + 1);
    TICKS.with_borrow_mut(|ticks| ticks.push(grid_tick));
    let header = header_for(source.size, grid_tick, duration_us);
    if SPAWNS.get() > 1 {
        if BUSY.get() > 0 {
            BUSY.set(BUSY.get() - 1);
            return Err(strata_preview::sandbox::media::BUSY_ERROR.to_owned());
        }
        match LATE.get() {
            LateStart::Normal => {}
            LateStart::Gated => {
                let (release, wait) = mpsc::channel();
                GATES.with_borrow_mut(|gates| gates.push(release));
                return fixtures::gated_stream_tone(header, wait, TONE_HZ);
            }
            LateStart::Failing => return fixtures::failing_stream(),
        }
    }
    fixtures::stream_tone(header, TONE_HZ)
}

pub(super) fn long_clip(source: SandboxedMedia, grid_tick: u32) -> Result<Session, String> {
    clip(source, grid_tick, DURATION_US)
}

pub(super) fn uneven_clip(source: SandboxedMedia, grid_tick: u32) -> Result<Session, String> {
    clip(source, grid_tick, UNEVEN_US)
}

fn short_clip(source: SandboxedMedia, grid_tick: u32) -> Result<Session, String> {
    clip(source, grid_tick, 500_000)
}

pub(super) struct Scenario {
    _decoder: DecGuard,
    pub(super) clock: ClockGuard,
    pub(super) heard_us: Cell<u64>,
    pub(super) since: Cell<Instant>,
    _dir: tempfile::TempDir,
}

impl Scenario {
    /// The audio sink's clock runs only when a test moves it: here, with the wall clock.
    pub(super) fn advance(&self) {
        let now = Instant::now();
        let elapsed = now.duration_since(self.since.replace(now));
        self.heard_us
            .set(self.heard_us.get() + elapsed.as_micros() as u64);
        self.clock.at(self.heard_us.get());
    }
}

impl Drop for Scenario {
    fn drop(&mut self) {
        BUSY.set(0);
        GATES.with_borrow_mut(Vec::clear);
        LATE.set(LateStart::Normal);
        AUDIO_TAP.with_borrow_mut(|tap| *tap = None);
    }
}

pub(super) fn play(h: &mut Offscreen, start: Start, size: MediaPreviewSize) -> Scenario {
    let decoder = DecGuard::set(start);
    BUSY.set(0);
    LATE.set(LateStart::Normal);
    AUDIO_TAP.with_borrow_mut(|tap| *tap = Some(Vec::new()));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("clip.mp4");
    std::fs::write(&path, b"").unwrap();
    let entry = crate::preview::tests::file_entry(path.clone());
    let media = SandboxedMedia {
        path,
        size,
        backend: MediaPreviewBackend::Software,
        input_owner: None,
        audio_only: false,
        known_audio_duration_us: None,
    };
    h.runtime().update(move |a, tx| {
        crate::shell::saved(a).change(|p| p.preview_autoplay = true);
        a.preview.viewer.stop();
        a.preview.viewer = ready(
            a,
            Arrived {
                entry,
                content_type: "video/mp4".to_owned(),
                media,
            },
            tx,
        );
        tx.wake_after(Duration::ZERO);
    });
    let clock = ClockGuard::set(0);
    wait_playing(h);
    Scenario {
        _decoder: decoder,
        clock,
        heard_us: Cell::new(0),
        since: Cell::new(Instant::now()),
        _dir: dir,
    }
}

fn hand_over(h: &mut Offscreen, size: MediaPreviewSize) -> bool {
    let accepted = std::rc::Rc::new(Cell::new(false));
    let seen = accepted.clone();
    h.runtime().update(move |a, tx| {
        if let Viewer::Media(m) = &mut a.preview.viewer
            && let Some(s) = &mut m.stream
        {
            seen.set(s.hand_over(size, tx.clock()));
            tx.wake_after(Duration::ZERO);
        }
    });
    h.turn();
    accepted.get()
}

fn decode(h: &mut Offscreen, size: [u32; 2], expanded: bool) {
    h.runtime().update(move |a, tx| {
        if let Viewer::Media(m) = &mut a.preview.viewer
            && let Some(s) = &mut m.stream
        {
            crate::preview::media::decode(s, size, expanded, tx.clock());
            tx.wake_after(Duration::ZERO);
        }
    });
    h.turn();
}

/// Audio queued so far ends exactly where the last frame's lead ends, whichever decoder it came from.
fn timeline_holds(h: &Offscreen) -> bool {
    let s = ls(h);
    match (s.header, s.last_tick, &s.audio) {
        (Some(header), Some(tick), Some(_)) => {
            s.audio_origin_samples + s.audio_queued_samples
                == media::samples_at(tick + header.audio_lead_ticks() + 1, header.fps)
        }
        _ => true,
    }
}

pub(super) fn describe(h: &Offscreen) -> String {
    let s = ls(h);
    format!(
        "origin {} queued {} last_tick {:?} header {:?} handover {:?} pos {} playing {} first {} frames {} dec {}",
        s.audio_origin_samples,
        s.audio_queued_samples,
        s.last_tick,
        s.header,
        s.handing_over(),
        s.position_us,
        s.playing,
        s.first_frame,
        s.frames.len(),
        s.decoded_frames
    )
}

/// Plays until `done`, checking on every turn that the audio timeline stays whole and
/// that the playhead never moves back.
fn watch(h: &mut Offscreen, scenario: &Scenario, done: impl Fn(&Stream) -> bool) {
    let furthest = Cell::new(0_u64);
    assert!(
        h.run_until(PATIENCE, |h| {
            assert!(
                timeline_holds(h),
                "the audio timeline broke: {}",
                describe(h)
            );
            let position = ls(h).position_us;
            assert!(position >= furthest.get(), "the playhead went back");
            furthest.set(position);
            scenario.advance();
            done(ls(h))
        }),
        "the handover did not finish: {}",
        describe(h)
    );
}

fn watch_idle(h: &mut Offscreen, scenario: &Scenario, done: impl Fn(&Stream) -> bool) {
    assert!(
        h.run_until(PATIENCE, |h| {
            scenario.advance();
            done(ls(h))
        }),
        "never reached: {}",
        describe(h)
    );
}

pub(super) fn tapped() -> Vec<u8> {
    AUDIO_TAP.with_borrow(|tap| tap.clone().unwrap_or_default())
}

fn assert_gapless_tone() {
    let pcm = tapped();
    assert!(pcm.len() > 4 * 48_000, "{} bytes", pcm.len());
    let expected = fixtures::tone_pcm(TONE_HZ, 0, pcm.len() / 4);
    let wrong = pcm.iter().zip(&expected).position(|(a, b)| a != b);
    assert!(
        wrong.is_none(),
        "the audio differs from the tone at byte {wrong:?}"
    );
}

#[test]
fn a_handover_at_the_same_rate_keeps_the_audio_gapless() {
    crate::test_support::hosted(
        module_path!().strip_prefix("strata_app::").unwrap(),
        "a_handover_at_the_same_rate_keeps_the_audio_gapless",
        |mut h| {
            let scenario = play(&mut h, long_clip, DRAWER);
            let larger = MediaPreviewSize::new(640, 360);
            assert_eq!(ls(&h).header.map(|header| header.width), Some(32));
            assert!(hand_over(&mut h, larger));
            assert_eq!(ls(&h).handing_over(), Some(larger));
            watch(&mut h, &scenario, |s| {
                s.header.is_some_and(|header| header.width == 64)
            });
            let s = ls(&h);
            assert_eq!(s.header.map(|header| header.fps), Some(30));
            assert_eq!((s.decoding_size(), s.handing_over()), (larger, None));
            assert_eq!(SPAWNS.get(), 2, "one more decoder, not a restart");
            assert!(
                ticks()[1] > 0,
                "started ahead of the playhead: {:?}",
                ticks()
            );
            watch(&mut h, &scenario, |s| s.decoded_frames > 6);
            assert!(live(&h).unwrap().st.playing());
            assert_gapless_tone();
        },
    );
}

#[test]
fn a_handover_from_30_to_60_fps_keeps_the_audio_gapless() {
    crate::test_support::hosted(
        module_path!().strip_prefix("strata_app::").unwrap(),
        "a_handover_from_30_to_60_fps_keeps_the_audio_gapless",
        |mut h| {
            let scenario = play(&mut h, long_clip, DRAWER);
            let expanded = MediaPreviewSize::expanded(640, 360);
            assert!(hand_over(&mut h, expanded));
            watch(&mut h, &scenario, |s| {
                s.header.is_some_and(|header| header.fps == 60)
            });
            let s = ls(&h);
            let header = s.header.unwrap();
            assert_eq!((header.width, header.audio_lead_ticks()), (64, 120));
            assert_eq!(s.decoding_size(), expanded);
            assert!(ticks()[1] > 0 && SPAWNS.get() == 2);
            watch(&mut h, &scenario, |s| s.decoded_frames > 10);
            assert!(live(&h).unwrap().st.playing());
            assert_gapless_tone();
            let before = ls(&h).position_us;
            watch(&mut h, &scenario, |s| s.position_us > before + 200_000);
        },
    );
}

#[test]
fn an_expanded_decode_request_hands_over_and_the_drawers_hands_back() {
    crate::test_support::hosted(
        module_path!().strip_prefix("strata_app::").unwrap(),
        "an_expanded_decode_request_hands_over_and_the_drawers_hands_back",
        |mut h| {
            let scenario = play(&mut h, long_clip, DRAWER);
            decode(&mut h, [640, 360], true);
            let asked = ls(&h)
                .handing_over()
                .expect("a handover to the expanded size");
            assert!(asked.expanded && asked.max_fps == 60, "{asked:?}");
            watch(&mut h, &scenario, |s| s.decoding_size().expanded);
            assert_eq!(SPAWNS.get(), 2, "one more decoder, not a restart");

            decode(&mut h, [320, 180], false);
            let back = ls(&h).handing_over().expect("a handover back");
            assert!(!back.expanded && back.max_fps == 30, "{back:?}");
            watch(&mut h, &scenario, |s| !s.decoding_size().expanded);
            assert_eq!(SPAWNS.get(), 3);
            assert!(live(&h).unwrap().st.playing());
        },
    );
}

#[test]
fn a_second_decoder_that_starts_late_catches_up_and_takes_over_mid_stream() {
    crate::test_support::hosted(
        module_path!().strip_prefix("strata_app::").unwrap(),
        "a_second_decoder_that_starts_late_catches_up_and_takes_over_mid_stream",
        |mut h| {
            let scenario = play(&mut h, long_clip, DRAWER);
            LATE.set(LateStart::Gated);
            assert!(hand_over(&mut h, MediaPreviewSize::expanded(640, 360)));
            let passed = ls(&h).position_us + 800_000;
            watch(&mut h, &scenario, |s| s.position_us > passed);
            assert_eq!(ls(&h).header.map(|header| header.fps), Some(30));
            GATES.with_borrow_mut(|gates| gates.drain(..).for_each(|gate| gate.send(()).unwrap()));
            watch(&mut h, &scenario, |s| {
                s.header.is_some_and(|header| header.fps == 60)
            });
            watch(&mut h, &scenario, |s| s.decoded_frames > 10);
            assert_gapless_tone();
        },
    );
}

#[test]
fn a_handover_from_60_back_to_30_fps_meets_on_a_whole_tick() {
    crate::test_support::hosted(
        module_path!().strip_prefix("strata_app::").unwrap(),
        "a_handover_from_60_back_to_30_fps_meets_on_a_whole_tick",
        |mut h| {
            let expanded = MediaPreviewSize::expanded(640, 360);
            let scenario = play(&mut h, long_clip, expanded);
            assert_eq!(ls(&h).header.map(|header| header.fps), Some(60));
            assert!(hand_over(&mut h, DRAWER));
            watch(&mut h, &scenario, |s| {
                s.header.is_some_and(|header| header.fps == 30)
            });
            assert_eq!(ls(&h).header.map(|header| header.width), Some(32));
            watch(&mut h, &scenario, |s| s.decoded_frames > 6);
            assert_gapless_tone();
        },
    );
}

#[test]
fn a_handover_that_finds_no_free_worker_tries_again() {
    crate::test_support::hosted(
        module_path!().strip_prefix("strata_app::").unwrap(),
        "a_handover_that_finds_no_free_worker_tries_again",
        |mut h| {
            let scenario = play(&mut h, long_clip, DRAWER);
            BUSY.set(2);
            let expanded = MediaPreviewSize::expanded(640, 360);
            assert!(hand_over(&mut h, expanded));
            assert_eq!(ls(&h).handing_over(), Some(expanded));
            let retries = SPAWNS.get();
            watch(&mut h, &scenario, |s| {
                s.header.is_some_and(|header| header.fps == 60)
            });
            assert!(
                SPAWNS.get() >= retries + 2,
                "tried again after each refusal: {}",
                SPAWNS.get()
            );
            assert!(live(&h).unwrap().st.error().is_none());
            assert_gapless_tone();
        },
    );
}

#[test]
fn a_second_decoder_that_never_lines_up_or_fails_is_dropped_and_playback_goes_on() {
    crate::test_support::hosted(
        module_path!().strip_prefix("strata_app::").unwrap(),
        "a_second_decoder_that_never_lines_up_or_fails_is_dropped_and_playback_goes_on",
        |mut h| {
            let scenario = play(&mut h, long_clip, DRAWER);
            let expanded = MediaPreviewSize::expanded(640, 360);
            for late in [LateStart::Gated, LateStart::Failing] {
                LATE.set(late);
                assert!(hand_over(&mut h, expanded));
                let at = ls(&h).position_us;
                if matches!(late, LateStart::Gated) {
                    assert!(ls(&h).handing_over().is_some());
                    h.step_virtual(super::super::handover::TIMEOUT + 0.5);
                }
                watch(&mut h, &scenario, |s| s.handing_over().is_none());
                let s = ls(&h);
                assert_eq!(s.header.map(|header| header.fps), Some(30));
                assert_eq!(s.decoding_size(), DRAWER);
                assert!(live(&h).unwrap().st.error().is_none());
                watch(&mut h, &scenario, |s| s.position_us > at + 100_000);
                assert!(
                    hand_over(&mut h, DRAWER),
                    "asking for the size it has changes nothing"
                );
                assert_eq!(ls(&h).handing_over(), None);
            }
            assert_gapless_tone();
        },
    );
}

#[test]
fn a_seek_cancels_a_handover_and_the_new_size_applies_to_the_restart() {
    crate::test_support::hosted(
        module_path!().strip_prefix("strata_app::").unwrap(),
        "a_seek_cancels_a_handover_and_the_new_size_applies_to_the_restart",
        |mut h| {
            let _scenario = play(&mut h, long_clip, DRAWER);
            LATE.set(LateStart::Gated);
            let expanded = MediaPreviewSize::expanded(640, 360);
            assert!(hand_over(&mut h, expanded));
            assert!(ls(&h).handing_over().is_some());
            LATE.set(LateStart::Normal);
            cmd(
                &mut h,
                MediaCommand::Seek(Seek::Forward(Duration::from_secs(3))),
            );
            assert_eq!(ls(&h).handing_over(), None);
            wait(&mut h, |m| m.s.first_frame && m.s.position_us >= 3_000_000);
            assert_eq!(
                ls(&h).header.map(|header| header.fps),
                Some(60),
                "the restart decodes at the size asked for"
            );
        },
    );
}

#[test]
fn pausing_during_a_handover_still_ends_at_the_larger_size() {
    crate::test_support::hosted(
        module_path!().strip_prefix("strata_app::").unwrap(),
        "pausing_during_a_handover_still_ends_at_the_larger_size",
        |mut h| {
            let scenario = play(&mut h, long_clip, DRAWER);
            LATE.set(LateStart::Gated);
            let expanded = MediaPreviewSize::expanded(640, 360);
            assert!(hand_over(&mut h, expanded));
            assert!(ls(&h).handing_over().is_some());
            cmd(&mut h, MediaCommand::PlayPause);
            LATE.set(LateStart::Normal);
            watch_idle(&mut h, &scenario, |s| {
                s.first_frame && s.header.is_some_and(|header| header.width == 64)
            });
            assert!(!ls(&h).playing, "still paused");
            assert_eq!(ls(&h).decoding_size(), expanded);
        },
    );
}

#[test]
fn only_a_playing_stream_far_from_its_end_hands_over() {
    crate::test_support::hosted(
        module_path!().strip_prefix("strata_app::").unwrap(),
        "only_a_playing_stream_far_from_its_end_hands_over",
        |mut h| {
            let expanded = MediaPreviewSize::expanded(640, 360);
            {
                let _scenario = play(&mut h, long_clip, DRAWER);
                cmd(&mut h, MediaCommand::PlayPause);
                assert!(!ls(&h).playing);
                assert!(
                    !hand_over(&mut h, expanded),
                    "paused: restart the plain way"
                );
                assert_eq!(ls(&h).handing_over(), None);
                assert_eq!(ls(&h).source.size, DRAWER, "and nothing was changed");
            }
            {
                let _scenario = play(&mut h, short_clip, DRAWER);
                assert!(hand_over(&mut h, expanded));
                assert_eq!(
                    (ls(&h).handing_over(), SPAWNS.get()),
                    (None, 1),
                    "too close to the end for a second decoder"
                );
                assert_eq!(ls(&h).source.size, expanded, "the next restart adopts it");
            }
        },
    );
}

#[test]
fn a_shrunk_request_cancels_a_handover_to_the_larger_size() {
    crate::test_support::hosted(
        module_path!().strip_prefix("strata_app::").unwrap(),
        "a_shrunk_request_cancels_a_handover_to_the_larger_size",
        |mut h| {
            let _scenario = play(&mut h, long_clip, DRAWER);
            LATE.set(LateStart::Gated);
            assert!(hand_over(&mut h, MediaPreviewSize::expanded(640, 360)));
            assert!(ls(&h).handing_over().is_some());
            assert!(hand_over(&mut h, DRAWER));
            assert_eq!(ls(&h).handing_over(), None);
            assert_eq!(ls(&h).source.size, DRAWER);
        },
    );
}

fn tone(frames: usize, level: i16) -> Vec<u8> {
    std::iter::repeat_n(level.to_le_bytes(), frames * 2)
        .flatten()
        .collect()
}

fn left(data: &[u8], frame: usize) -> i16 {
    i16::from_le_bytes([data[frame * 4], data[frame * 4 + 1]])
}

#[test]
fn a_crossfade_eases_from_the_old_audio_into_the_new_within_ten_milliseconds() {
    let old = tone(1_600, 1_000);
    let new = tone(1_600, -1_000);
    let mixed = crossfade(&old, &new);
    assert_eq!(mixed.len(), new.len());
    assert_eq!(left(&mixed, 0), 1_000, "starts where the old audio was");
    assert!((0..479).all(|frame| left(&mixed, frame) >= left(&mixed, frame + 1)));
    assert_eq!(left(&mixed, 480), -1_000, "10 ms in, only the new audio");
    assert_eq!(&mixed[480 * 4..], &new[480 * 4..]);
    let step = |frame: usize| i32::from(left(&mixed, frame + 1) - left(&mixed, frame)).abs();
    assert!(
        (0..479).all(|frame| step(frame) <= 5),
        "no jump larger than 5"
    );
}

#[test]
fn identical_audio_passes_through_a_crossfade_unchanged_and_blocks_may_differ_in_length() {
    let audio = fixtures::tone_pcm(TONE_HZ, 12_345, 1_600);
    assert_eq!(crossfade(&audio, &audio), audio);
    assert_eq!(crossfade(&audio, &audio[..3_200]), &audio[..3_200]);
    let mixed = crossfade(&tone(100, 500), &tone(100, 900));
    assert_eq!(mixed.len(), 100 * 4);
    assert_eq!(left(&mixed, 0), 500);
    assert!(
        left(&mixed, 99) > 800,
        "a short block fades over what there is"
    );
}

fn assert_audio_ends_on_the_exact_sample(mut h: Offscreen, size: MediaPreviewSize, fps: u32) {
    let scenario = play(&mut h, uneven_clip, size);
    assert_eq!(ls(&h).header.map(|header| header.fps), Some(fps));
    watch(&mut h, &scenario, |s| s.end.is_some());
    let pcm = tapped();
    assert_eq!(pcm.len(), 48_480 * 4);
    assert_eq!(pcm, fixtures::tone_pcm(TONE_HZ, 0, 48_480));
}

#[test]
fn audio_ends_on_the_exact_sample_of_the_clip_at_30_fps() {
    crate::test_support::hosted(
        module_path!().strip_prefix("strata_app::").unwrap(),
        "audio_ends_on_the_exact_sample_of_the_clip_at_30_fps",
        |h| assert_audio_ends_on_the_exact_sample(h, DRAWER, 30),
    );
}

#[test]
fn audio_ends_on_the_exact_sample_of_the_clip_at_60_fps() {
    crate::test_support::hosted(
        module_path!().strip_prefix("strata_app::").unwrap(),
        "audio_ends_on_the_exact_sample_of_the_clip_at_60_fps",
        |h| assert_audio_ends_on_the_exact_sample(h, MediaPreviewSize::expanded(640, 360), 60),
    );
}
