// SPDX-License-Identifier: MIT

use std::time::Duration;

use rune::{Key, KeyEvent};
use strata_desktop::keys::{Binding, Key as Dk, Map, bindings};
use strata_fs::services::SandboxedMedia;
use strata_preview::sandbox::media::Session;

use super::{media_state as state, *};
use crate::{
    host::offscreen::Offscreen,
    preview::media::START_DECODER,
    shell,
    startup::{self, UiThread},
    test_support::in_own_process,
};

const TL_KEY: &str = "preview-media-timeline";

fn video_60s(_: SandboxedMedia, t: u32) -> Result<Session, String> {
    make_stream(16, 16, false, 60_000_000, t)
}
fn video_2s(_: SandboxedMedia, t: u32) -> Result<Session, String> {
    make_stream(16, 16, false, 2_000_000, t)
}
fn looping(h: &Offscreen) -> bool {
    matches!(&h.app().preview.viewer, Viewer::Media(m) if m.is_looping())
}
fn saved_repeat(h: &mut Offscreen) -> bool {
    let mut repeat = false;
    upd(h, |a, _| repeat = shell::preferences(a).preview_repeat);
    repeat
}
fn open_clip(h: &mut Offscreen, decoder: fn(SandboxedMedia, u32) -> Result<Session, String>) {
    START_DECODER.set(Some(decoder));
    set_prefs(h, |s| {
        s.tenxer_mode = false;
        s.preview_autoplay = false;
        s.preview_video_start = 0;
        s.show_thumbnails = false;
    });
    let (_p, _dir) = open_media(h, &[("alpha.mp4", MP4)], "alpha.mp4", "video/mp4");
    wait_media(h, |s| s.has_frame() && s.duration().is_some(), "ready");
    std::mem::forget((_p, _dir));
}
fn open_and_focus(h: &mut Offscreen, decoder: fn(SandboxedMedia, u32) -> Result<Session, String>) {
    open_clip(h, decoder);
    focus_key(h, TL_KEY);
}
fn pos(h: &Offscreen) -> Duration {
    state(h).unwrap().position()
}

#[test]
fn repeat_key_saves_the_choice_and_loops_the_stream_and_follows_other_windows() {
    in_own_process(
        &format!(
            "{MODULE}::media_repeat::repeat_key_saves_the_choice_and_loops_the_stream_and_follows_other_windows"
        ),
        &[],
        || {
            let ui = UiThread::claim().unwrap();
            let mut w1 = Offscreen::new(ui, startup::load_settings());
            let mut w2 = Offscreen::new(ui, shell::share_settings(w1.app()));
            open_and_focus(&mut w1, video_60s);
            open_and_focus(&mut w2, video_60s);
            assert!(!looping(&w1) && !state(&w1).unwrap().repeat());

            ch(&mut w1, "r");
            assert!(state(&w1).unwrap().repeat() && looping(&w1) && saved_repeat(&mut w1));
            while w2.turn() {}
            assert!(state(&w2).unwrap().repeat() && looping(&w2));

            ch(&mut w2, "r");
            while w1.turn() {}
            assert!(!state(&w1).unwrap().repeat() && !looping(&w1) && !saved_repeat(&mut w1));
        },
    );
}

/// Turns in frames of a fixed length, so a slow machine cannot skip over part of a clip.
fn step_until(h: &mut Offscreen, mut done: impl FnMut(&Offscreen) -> bool) -> bool {
    let deadline = std::time::Instant::now() + PATIENCE;
    while std::time::Instant::now() < deadline {
        h.wait_glib(Duration::from_millis(2));
        h.step_virtual(1.0 / 60.0);
        if done(h) {
            return true;
        }
    }
    false
}

hosted_test!(
    a_repeating_clip_starts_over_at_its_end_instead_of_stopping,
    |h| {
        open_and_focus(&mut h, video_2s);
        ch(&mut h, "r");
        // A repeating clip never runs out of work, so the key is not waited on to settle.
        let play = KeyEvent {
            key: Key::Text(" ".into()),
            mods: Default::default(),
        };
        send_key(&mut h, play);
        let mut top = Duration::ZERO;
        let mut wrapped = false;
        assert!(
            step_until(&mut h, |h| {
                let s = state(h).unwrap();
                top = top.max(s.position());
                wrapped |=
                    top > Duration::from_millis(1_200) && s.position() < Duration::from_millis(600);
                wrapped && s.playing()
            }),
            "reached {top:?}, wrapped: {wrapped}"
        );
    }
);

hosted_test!(the_repeat_keys_work_in_the_expanded_preview_too, |h| {
    open_clip(&mut h, video_60s);
    press(&mut h, Key::Text(" ".into()), SHIFT);
    assert!(h.run_until(PATIENCE, |h| crate::preview::expanded::is_open(h.app())));
    ch(&mut h, "r");
    assert!(state(&h).unwrap().repeat() && looping(&h));
    ch(&mut h, "[");
    assert_eq!(state(&h).unwrap().loop_marks().0, Some(Duration::ZERO));
});

hosted_test!(
    a_b_keys_mark_the_loop_from_the_playhead_and_clear_it_and_rebinding_follows,
    |h| {
        open_and_focus(&mut h, video_60s);
        let marks = |h: &Offscreen| state(h).unwrap().loop_marks();
        key(&mut h, Key::PageUp);
        assert_eq!(pos(&h), Duration::from_secs(30));
        ch(&mut h, "[");
        assert_eq!(marks(&h), (Some(Duration::from_secs(30)), None));
        key(&mut h, Key::Right);
        ch(&mut h, "]");
        assert_eq!(
            marks(&h),
            (Some(Duration::from_secs(30)), Some(Duration::from_secs(35)))
        );
        ch(&mut h, "\\");
        assert_eq!(marks(&h), (None, None));

        set_prefs(&mut h, |s| {
            s.keymap.set_bindings(
                Map::Default,
                bindings::MEDIA_LOOP_START,
                vec![Binding::plain(Dk::F9)],
            );
        });
        while h.turn() {}
        ch(&mut h, "[");
        assert_eq!(marks(&h), (None, None), "the old key no longer marks");
        key(&mut h, Key::Function(9));
        assert_eq!(marks(&h).0, Some(Duration::from_secs(35)));
    }
);
