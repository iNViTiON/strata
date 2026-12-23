// SPDX-License-Identifier: MIT

use std::time::Instant;

use crate::preview::media::stream::SINK_CLOCK_RESETS;

use super::{
    handover::{
        BUSY, GATES, LATE, LateStart, Scenario, TONE_HZ, describe, long_clip, play, tapped,
        uneven_clip,
    },
    *,
};

const SIZE: MediaPreviewSize = MediaPreviewSize {
    width: 320,
    height: 180,
    expanded: false,
    max_fps: 30,
};

/// `play`, with a sink clock that starts over when the sink does.
fn start(h: &mut Offscreen, clip: Start) -> Scenario {
    SINK_CLOCK_RESETS.set(true);
    play(h, clip, SIZE)
}

fn hosted(name: &str, test: impl FnOnce(Offscreen)) {
    crate::test_support::hosted(
        module_path!().strip_prefix("strata_app::").unwrap(),
        name,
        test,
    );
}

/// Plays until `done`; the player must never say it is seeking or stop on the way. Frames and
/// the sink's clock move by a fixed step, so a slow machine cannot skip over part of a pass.
fn run(h: &mut Offscreen, scenario: &Scenario, done: impl Fn(&Live<'_>) -> bool) {
    const STEP: Duration = Duration::from_micros(16_667);
    let playing = live(h).unwrap().st.playing();
    let deadline = Instant::now() + PATIENCE;
    loop {
        assert!(Instant::now() < deadline, "never reached: {}", describe(h));
        h.wait_glib(Duration::from_millis(2));
        h.step_virtual(STEP.as_secs_f64());
        if AUDIO_HEARD_US.get() == Some(0) && scenario.heard_us.get() > 0 {
            // A restart or a switch opened the sink anew.
            scenario.heard_us.set(0);
        }
        // A sink plays no further than what it was given, which ends at a held seam.
        let s = ls(h);
        let given = media::samples_to_us(s.audio_origin_samples + s.audio_queued_samples);
        let cap = given.min(s.clock_limit()).saturating_sub(s.audio_base_us);
        let heard = (scenario.heard_us.get() + STEP.as_micros() as u64).min(cap);
        scenario.heard_us.set(heard);
        scenario.clock.at(heard);
        let live = live(h).unwrap();
        assert_ne!(live.st.playback(), PlaybackState::Seeking);
        assert_eq!(live.st.playing(), playing);
        if done(&live) {
            return;
        }
    }
}

fn seek(h: &mut Offscreen, to: Duration) {
    h.runtime().update(move |a, tx| {
        if let Viewer::Media(m) = &mut a.preview.viewer {
            m.state.seek_to(to);
            for intent in m.state.drain_intents() {
                crate::preview::media::apply(a, intent, tx);
            }
        }
        tx.wake_after(Duration::ZERO);
    });
    h.turn();
}

fn release() {
    GATES.with_borrow_mut(|gates| {
        for gate in gates.drain(..) {
            let _ = gate.send(());
        }
    });
}

/// Marks A at about half a second and B at about three, which starts the repeat.
fn repeat_a_to_b(h: &mut Offscreen, scenario: &Scenario) -> (u64, u64, u64) {
    run(h, scenario, |m| m.s.position_us >= 500_000);
    cmd(h, MediaCommand::MarkLoopStart);
    run(h, scenario, |m| m.s.position_us >= 3_000_000);
    // A restart would open the sink anew, with nothing heard yet.
    scenario.heard_us.set(0);
    scenario.clock.at(0);
    let before = ls(h).session;
    cmd(h, MediaCommand::MarkLoopEnd);
    let (start, end) = live(h).unwrap().st.loop_marks();
    (
        start.unwrap().as_micros() as u64,
        end.unwrap().as_micros() as u64,
        before,
    )
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len().min(4_000))
        .position(|window| window == &needle[..window.len()])
}

#[test]
fn an_ab_repeat_jumps_on_the_end_mark_and_joins_without_stopping() {
    hosted(
        "an_ab_repeat_jumps_on_the_end_mark_and_joins_without_stopping",
        |mut h| {
            let scenario = start(&mut h, long_clip);
            let (start, end, before) = repeat_a_to_b(&mut h, &scenario);
            run(&mut h, &scenario, |m| {
                m.s.session != before && m.s.position_us < end - 500_000
            });
            let session = ls(&h).session;
            // Two seams: back to A each time, each on a decoder that was waiting there.
            for pass in 1..=2 {
                run(&mut h, &scenario, |m| m.s.position_us > end - 500_000);
                run(&mut h, &scenario, |m| {
                    assert!(m.s.position_us <= end, "ran past B: {}", m.s.position_us);
                    m.s.position_us < start + 500_000
                });
                assert_eq!(ls(&h).session, session + pass);
            }
            let from = media::samples_at(media::seek_tick(start, 10_000_000), media::FPS);
            let count = (end * 48 / 1000 - from) as usize;
            let span = fixtures::tone_pcm(TONE_HZ, from, count);
            let pcm = tapped();
            // The clip's own first pass, then the jump: past its eased-in first 10 ms, two
            // passes joined sample on sample.
            let needle = &span[4 * 480..];
            let played = find(&pcm, needle).expect("the clip from A") + 4;
            let jumped = played + find(&pcm[played..], needle).expect("the jump back to A");
            let joined = &pcm[jumped..];
            let expected = [&span[4 * 480..], &span[..48_000]].concat();
            assert!(joined.len() >= expected.len(), "{}", joined.len());
            let wrong = joined.iter().zip(&expected).position(|(a, b)| a != b);
            assert_eq!(wrong, None, "the seam broke the audio; span {}", span.len());
        },
    );
}

#[test]
fn a_repeat_whose_decoder_is_late_holds_at_the_end_mark() {
    hosted(
        "a_repeat_whose_decoder_is_late_holds_at_the_end_mark",
        |mut h| {
            let scenario = start(&mut h, long_clip);
            LATE.set(LateStart::Gated);
            let (start, end, _) = repeat_a_to_b(&mut h, &scenario);
            // The jump the mark asked for is not in yet: what played plays on.
            let session = ls(&h).session;
            run(&mut h, &scenario, |m| m.s.decoded_frames > 0);
            assert_eq!(ls(&h).session, session);
            release();
            run(&mut h, &scenario, |m| {
                m.s.session != session && m.s.position_us < end
            });
            let session = ls(&h).session;
            run(&mut h, &scenario, |m| m.s.position_us + 40_000 >= end);
            let since = Instant::now();
            run(&mut h, &scenario, |m| {
                assert!(m.s.position_us <= end);
                since.elapsed() > Duration::from_millis(500)
            });
            assert_eq!(ls(&h).session, session);
            release();
            run(&mut h, &scenario, |m| {
                m.s.session != session && m.s.position_us < start + 500_000
            });
        },
    );
}

#[test]
fn a_repeating_file_joins_its_end_to_its_start() {
    hosted("a_repeating_file_joins_its_end_to_its_start", |mut h| {
        let scenario = start(&mut h, uneven_clip);
        cmd(&mut h, MediaCommand::ToggleRepeat);
        for _ in 0..3 {
            run(&mut h, &scenario, |m| m.s.position_us > 700_000);
            run(&mut h, &scenario, |m| m.s.position_us < 300_000);
        }
        let pass = fixtures::tone_pcm(TONE_HZ, 0, 48_480);
        let expected = pass.repeat(3);
        let pcm = tapped();
        assert!(pcm.len() >= expected.len(), "{}", pcm.len());
        let wrong = pcm.iter().zip(&expected).position(|(a, b)| a != b);
        assert_eq!(wrong, None, "a seam broke the audio");
    });
}

fn silent_clip(_: SandboxedMedia, tick: u32) -> Result<Session, String> {
    fixtures::stream(Header {
        width: 16,
        height: 16,
        audio: false,
        duration_us: 2_000_000,
        start_tick: tick,
        fps: 30,
        native_fps: 30,
        raw_video: false,
    })
}

#[test]
fn a_repeating_silent_file_that_fell_behind_starts_its_next_pass_at_the_start() {
    hosted(
        "a_repeating_silent_file_that_fell_behind_starts_its_next_pass_at_the_start",
        |mut h| {
            let _scenario = start(&mut h, silent_clip);
            cmd(&mut h, MediaCommand::ToggleRepeat);
            let session = ls(&h).session;
            // The clock is ten seconds ahead of the pictures the decoder has delivered.
            h.runtime().update(|a, _| {
                if let Viewer::Media(m) = &mut a.preview.viewer
                    && let Some((since, _)) =
                        m.stream.as_mut().and_then(|stream| stream.anchor.as_mut())
                {
                    *since -= 10.0;
                }
            });
            // Frames of a fixed length, so a slow machine cannot play far into the pass.
            let started = Instant::now();
            while ls(&h).session == session {
                assert!(started.elapsed() < PATIENCE, "{}", describe(&h));
                h.wait_glib(Duration::from_millis(2));
                h.step_virtual(1.0 / 60.0);
            }
            let at = ls(&h).position_us;
            assert!(at < 1_000_000, "the next pass began at {at}");
        },
    );
}

#[test]
fn a_seek_keeps_what_plays_until_the_new_place_is_ready() {
    hosted(
        "a_seek_keeps_what_plays_until_the_new_place_is_ready",
        |mut h| {
            let scenario = start(&mut h, long_clip);
            LATE.set(LateStart::Gated);
            let session = ls(&h).session;
            seek(&mut h, Duration::from_secs(5));
            // Another before the first is in replaces it.
            seek(&mut h, Duration::from_secs(7));
            let frames = ls(&h).decoded_frames;
            run(&mut h, &scenario, |m| {
                assert_eq!(m.st.position(), Duration::from_secs(7));
                m.s.decoded_frames > frames + 5 && SPAWNS.get() == 3
            });
            assert_eq!(ls(&h).session, session);
            release();
            run(&mut h, &scenario, |m| {
                m.s.session != session && m.s.position_us >= 7_000_000
            });
            assert_eq!(ticks().last(), Some(&210));

            // Paused: the picture is held, and nothing starts playing.
            cmd(&mut h, MediaCommand::PlayPause);
            let session = ls(&h).session;
            seek(&mut h, Duration::from_secs(2));
            run(&mut h, &scenario, |_| SPAWNS.get() == 4);
            assert!(ls(&h).first_frame);
            release();
            run(&mut h, &scenario, |m| {
                m.s.session != session && m.s.first_frame
            });
            assert_eq!(ls(&h).position_us, 2_000_000);
        },
    );
}

#[test]
fn a_seek_with_no_free_worker_restarts_the_decoder() {
    hosted(
        "a_seek_with_no_free_worker_restarts_the_decoder",
        |mut h| {
            let _scenario = start(&mut h, long_clip);
            BUSY.set(1);
            let session = ls(&h).session;
            seek(&mut h, Duration::from_secs(5));
            wait(&mut h, |m| {
                m.s.session != session && m.s.first_frame && m.s.position_us >= 5_000_000
            });
            // The first decoder, the one refused and the restart.
            assert_eq!(SPAWNS.get(), 3);
        },
    );
}
