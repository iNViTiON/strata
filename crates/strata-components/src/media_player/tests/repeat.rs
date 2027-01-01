// SPDX-License-Identifier: MIT

use super::*;

const MIN: Duration = time::MIN_LOOP;

/// A paused 100 s video, moved by hand: what the clock says, and what the player asked.
struct Deck {
    st: MediaState,
    clock: FakeClock,
    rt: Runtime<()>,
    now: f64,
}

impl Deck {
    fn new() -> Self {
        let mut st = MediaState::new(Clip {
            kind: MediaKind::Video,
            name: "clip.mp4".into(),
            ..Clip::default()
        });
        st.set_volume(0.5, false);
        Deck {
            st,
            clock: FakeClock::new(Some(secs(100))),
            rt: Runtime::new(
                (),
                |_: &(), _| rune::el(),
                (10.0, 10.0),
                Env::new(false, 1.0),
            ),
            now: 0.0,
        }
    }

    /// Playback stands at `seconds`, playing or paused.
    fn at(&mut self, seconds: f64, playing: bool) {
        self.clock.set_position(Duration::from_secs_f64(seconds));
        if playing {
            self.clock.play_now();
        }
        self.look();
    }

    fn look(&mut self) {
        self.now += DT;
        let (st, clock, now) = (&mut self.st, &self.clock, self.now);
        self.rt.update(|_, tx| {
            st.tick(clock, now, tx);
        });
    }

    /// What the player asked, handed to the clock as the host would.
    fn asked(&mut self) -> Vec<MediaIntent> {
        let asked = self.st.drain_intents();
        for intent in &asked {
            self.clock.apply(intent);
        }
        asked
    }

    fn marks(&self) -> (Option<f64>, Option<f64>) {
        let (a, b) = self.st.loop_marks();
        (a.map(|t| t.as_secs_f64()), b.map(|t| t.as_secs_f64()))
    }
}

#[test]
fn reaching_the_end_mark_seeks_back_to_the_start_mark_only_while_playing_through_it() {
    let mut d = Deck::new();
    d.at(10.0, true);
    assert!(d.st.mark_loop(LoopMark::Start));
    d.at(20.0, true);
    assert!(d.st.mark_loop(LoopMark::End));
    assert_eq!(d.marks(), (Some(10.0), Some(20.0)));
    d.asked();
    d.look();

    d.at(19.9, true);
    assert!(d.asked().is_empty(), "not at the end mark yet");
    d.at(20.1, true);
    assert_eq!(d.asked(), [MediaIntent::Seek(secs(10))]);

    d.at(50.0, true);
    d.st.seek_to(secs(60));
    d.look();
    assert_eq!(
        d.asked(),
        [MediaIntent::Seek(secs(60))],
        "after a seek past the end mark: playback goes on"
    );

    d.at(15.0, true);
    d.st.seek_to(secs(18));
    d.asked();
    d.at(18.0, true);
    d.at(20.5, true);
    assert_eq!(
        d.asked(),
        [MediaIntent::Seek(secs(10))],
        "after a seek back inside: it loops again"
    );

    d.at(19.9, false);
    d.at(20.5, false);
    assert!(d.asked().is_empty(), "paused");
}

#[test]
fn the_marks_keep_their_order_and_never_come_closer_than_the_least_span() {
    let mut d = Deck::new();
    d.at(30.0, false);
    d.st.mark_loop(LoopMark::Start);
    d.at(40.0, false);
    d.st.mark_loop(LoopMark::End);
    assert_eq!(d.marks(), (Some(30.0), Some(40.0)));

    d.st.move_mark(LoopMark::Start, secs(70));
    assert_eq!(
        d.st.loop_marks().0,
        Some(secs(40) - MIN),
        "A stops against B"
    );
    d.st.move_mark(LoopMark::End, secs(5));
    assert_eq!(
        d.st.loop_marks().1,
        Some(secs(40)),
        "B stops against A, which was left at its span"
    );
    d.st.move_mark(LoopMark::End, secs(500));
    assert_eq!(d.st.loop_marks().1, Some(last_frame(secs(100))));
    d.st.move_mark(LoopMark::Start, secs(0));
    assert_eq!(d.st.loop_marks().0, Some(Duration::ZERO));

    d.at(50.0, false);
    d.st.mark_loop(LoopMark::Start);
    assert!(d.st.loop_span().is_some(), "an A before B keeps the span");
    d.st.move_mark(LoopMark::End, secs(60));
    d.at(59.8, false);
    d.st.mark_loop(LoopMark::Start);
    assert_eq!(
        d.st.loop_marks(),
        (Some(Duration::from_secs_f64(59.8)), None),
        "an A too close to B forgets B"
    );
    d.at(40.0, false);
    d.st.mark_loop(LoopMark::End);
    assert_eq!(
        d.st.loop_marks(),
        (None, Some(secs(40))),
        "a B before A forgets A"
    );
}

#[test]
fn a_mark_steps_with_the_keyboard_and_clearing_or_a_new_clip_forgets_both() {
    let mut d = Deck::new();
    d.at(10.0, false);
    d.st.mark_loop(LoopMark::Start);
    d.at(30.0, false);
    d.st.mark_loop(LoopMark::End);
    d.st.step_mark(LoopMark::End, 2);
    d.st.step_mark(LoopMark::Start, -1);
    assert_eq!(d.marks(), (Some(5.0), Some(40.0)));
    assert!(d.st.command(MediaCommand::ClearLoop) && d.st.loop_span().is_none());
    assert_eq!(d.st.loop_marks(), (None, None));

    d.at(10.0, false);
    d.st.command(MediaCommand::MarkLoopStart);
    d.st.set_clip(Clip {
        kind: MediaKind::Video,
        name: "next.mp4".into(),
        ..Clip::default()
    });
    assert_eq!(d.st.loop_marks(), (None, None), "state is per file");
    assert!(
        !d.st.mark_loop(LoopMark::Start),
        "nothing to mark before the length is known"
    );
}

#[test]
fn repeat_keys_and_commands_ask_the_host_to_keep_the_choice() {
    let keys = MediaKeys::default_map();
    let focused =
        |key: &str| keys.command_on(KeyScope::Focused, &txt(key, false), KeyPlatform::Linux);
    assert_eq!(
        (focused("r"), focused("["), focused("]"), focused("\\")),
        (
            Some(MediaCommand::ToggleRepeat),
            Some(MediaCommand::MarkLoopStart),
            Some(MediaCommand::MarkLoopEnd),
            Some(MediaCommand::ClearLoop),
        )
    );

    let mut d = Deck::new();
    assert!(d.st.command(MediaCommand::ToggleRepeat) && d.st.repeat());
    assert!(d.st.command(MediaCommand::ToggleRepeat) && !d.st.repeat());
    assert_eq!(
        d.st.drain_intents(),
        [MediaIntent::SetRepeat(true), MediaIntent::SetRepeat(false)]
    );
    d.st.set_repeat(true);
    assert!(d.st.repeat() && d.st.drain_intents().is_empty());

    d.at(10.0, false);
    d.st.mark_loop(LoopMark::Start);
    d.at(20.0, false);
    d.st.mark_loop(LoopMark::End);
    d.st.press_repeat();
    assert_eq!(
        (d.st.loop_span(), d.st.repeat(), d.st.drain_intents().len()),
        (None, true, 0),
        "with an A-B repeat set the button clears it and leaves repeat alone"
    );
    d.st.press_repeat();
    assert!(!d.st.repeat());
}

#[test]
fn the_repeat_button_and_the_marks_on_the_timeline_follow_and_drag_the_state() {
    let mut p = Rig::new();
    p.clip(MediaKind::Video, "clip.mp4");
    p.f(10);
    assert!(p.has("media-repeat") && !p.has("media-loop-start"));

    let (x, y) = p.pt("media-repeat", 0.5, 0.5);
    p.0.pointer_move(x, y);
    p.0.pointer_down(x, y);
    p.f(1);
    p.0.pointer_up(x, y);
    p.f(4);
    assert!(p.m().repeat());
    assert_eq!(
        p.a11y("media-repeat").and_then(|n| n.toggled()),
        Some(Toggled::True)
    );

    p.m().seek_to(secs(25));
    p.f(4);
    p.m().command(MediaCommand::MarkLoopStart);
    p.m().seek_to(secs(75));
    p.f(4);
    p.m().command(MediaCommand::MarkLoopEnd);
    p.f(4);
    assert!(p.has("media-loop-start") && p.has("media-loop-end") && p.has("media-loop-span"));
    let start = p.a11y("media-loop-start").expect("start mark");
    assert_eq!(start.label(), Some("Repeat start"));

    let timeline = p.rect("media-timeline");
    let handle = p.pt("media-loop-end", 0.5, 0.5);
    p.drag(handle, (-timeline[2] * 0.25, 0.0));
    let end = p.m().loop_marks().1.expect("end").as_secs_f64();
    assert!((end - 50.0).abs() < 4.0, "dragged a quarter back: {end}");

    let handle = p.pt("media-loop-start", 0.5, 0.5);
    p.drag(handle, (timeline[2] * 0.9, 0.0));
    let (start, end) = p.m().loop_marks();
    assert_eq!(
        start,
        end.map(|end| end - MIN),
        "A is stopped by B, not swapped past it"
    );
}

/// Marks A at `a` and B at `b`, then lets the clock settle what the marking asked.
fn spanned(a: f64, b: f64, playing: bool) -> (Deck, Vec<MediaIntent>) {
    let mut d = Deck::new();
    d.at(a, playing);
    d.st.mark_loop(LoopMark::Start);
    d.at(b, playing);
    d.st.mark_loop(LoopMark::End);
    let asked = d.asked();
    d.look();
    (d, asked)
}

/// A paused span whose playhead was then taken back inside it.
fn marked(a: f64, b: f64) -> Deck {
    let (mut d, _) = spanned(a, b, false);
    d.st.seek_to(secs(15));
    d.asked();
    d.look();
    d
}

#[test]
fn marking_the_end_while_playing_starts_the_repeat_at_once() {
    let (_, asked) = spanned(10.0, 20.0, true);
    assert_eq!(asked, [MediaIntent::Seek(secs(10))]);

    let (mut d, asked) = spanned(10.0, 20.0, false);
    assert!(asked.is_empty(), "paused: the playhead stays");
    assert_eq!(d.st.position(), secs(20));
    d.st.toggle();
    assert_eq!(d.asked(), [MediaIntent::Seek(secs(10)), MediaIntent::Play]);

    let (mut d, _) = spanned(10.0, 20.0, false);
    d.st.seek_to(secs(30));
    d.st.toggle();
    assert_eq!(
        d.asked(),
        [MediaIntent::Seek(secs(30)), MediaIntent::Play],
        "a seek past B after marking it is respected"
    );

    let (_, asked) = spanned(19.8, 20.0, true);
    assert!(
        asked.is_empty(),
        "too short a span drops A: nothing repeats"
    );
}

#[test]
fn moving_the_end_behind_the_playhead_jumps_and_a_late_change_is_not_missed() {
    let mut d = marked(10.0, 30.0);
    d.at(27.0, true);
    d.st.step_mark(LoopMark::End, -1);
    assert_eq!(d.asked(), [MediaIntent::Seek(secs(10))]);

    let mut d = marked(10.0, 30.0);
    d.at(15.0, true);
    d.st.seek_to(secs(50));
    d.asked();
    d.at(50.0, true);
    d.st.step_mark(LoopMark::End, -1);
    assert!(d.asked().is_empty(), "already past B by a seek");

    let mut d = marked(10.0, 30.0);
    d.at(19.9, true);
    d.st.move_mark(LoopMark::End, Duration::from_secs_f64(19.95));
    d.at(20.0, true);
    assert_eq!(d.asked(), [MediaIntent::Seek(secs(10))]);
}

#[test]
fn a_dragged_end_mark_jumps_only_when_it_is_let_go() {
    let mut d = marked(10.0, 30.0);
    d.st.set_timeline_width(1000.0);
    d.at(27.0, true);
    d.st.drag_mark(LoopMark::End, -100.0);
    d.look();
    d.at(28.0, true);
    assert!(d.asked().is_empty(), "still held");
    d.st.end_mark_drag();
    assert_eq!(d.asked(), [MediaIntent::Seek(secs(10))]);
}

#[test]
fn repeat_keys_work_with_the_video_players_buttons_focused() {
    let mut p = Rig::new();
    p.clip(MediaKind::Video, "clip.mp4");
    p.f(10);
    for button in ["media-play", "media-repeat", "media-mute"] {
        let (x, y) = p.pt(button, 0.5, 0.5);
        p.0.pointer_move(x, y);
        p.0.pointer_down(x, y);
        p.f(1);
        p.0.pointer_up(x, y);
        p.f(4);
        p.m().clear_loop();
        let repeat = p.m().repeat();
        for key in ["[", "r"] {
            p.0.key(txt(key, false));
            p.f(2);
        }
        assert!(p.m().loop_marks().0.is_some(), "[ with {button} focused");
        assert_ne!(p.m().repeat(), repeat, "r with {button} focused");
        p.0.key(txt("\\", false));
        p.f(2);
        assert_eq!(p.m().loop_marks(), (None, None), "\\ with {button} focused");
    }
}
