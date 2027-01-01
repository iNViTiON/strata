// SPDX-License-Identifier: MIT

use std::sync::atomic::{AtomicUsize, Ordering};

use strata_core::model::Location;
use strata_fs::services::PreviewDetail;
use strata_preview::{media::Header, sandbox::media::fixtures};

use super::*;
use crate::preview::{
    media::{START_DECODER, START_PRELOAD},
    presentation,
};

const FILES: [(&str, &str); 4] = [
    ("a.png", "x"),
    ("b.png", "x"),
    ("c.png", "x"),
    ("d.png", "x"),
];

static DECODES: AtomicUsize = AtomicUsize::new(0);
static PARKS: AtomicUsize = AtomicUsize::new(0);

struct Hooks;
impl Drop for Hooks {
    fn drop(&mut self) {
        START_DECODER.set(None);
        START_PRELOAD.set(None);
    }
}

fn rasterized() -> PreviewContent {
    PreviewContent::Rasterized {
        png: png(4, 4),
        source_size: None,
    }
}

fn open_with_preload(
    h: &mut Offscreen,
    files: &[(&str, &str)],
    shown: &str,
    on: bool,
) -> (Recorded, tempfile::TempDir) {
    let p = Recorded::default();
    install(h, &p);
    let dir = listed_with(h, files);
    disable_auto_preview(h);
    set_prefs(h, move |s| s.preload_neighbor_previews = on);
    select(h, &Location::local(dir.path().join(shown)));
    focus_view(h);
    space(h);
    p.wait_for(h, 0);
    (p, dir)
}

fn neighbors_of(p: &Recorded, h: &mut Offscreen, count: usize) -> Vec<String> {
    assert!(
        h.run_until(PATIENCE, |_| p.preload_count() >= count),
        "neighbor requests"
    );
    let mut names: Vec<_> = (0..p.preload_count())
        .map(|i| p.preload_request(i).entry.display_name)
        .collect();
    names.sort();
    names
}

hosted_test!(
    neighbors_are_prepared_when_the_current_preview_settles,
    |h| {
        let (p, _dir) = open_with_preload(&mut h, &FILES, "b.png", true);
        dwell(&mut h, Duration::from_millis(300));
        assert_eq!(p.preload_count(), 0, "nothing starts while it loads");
        p.answer_as(0, "image/png", rasterized());

        assert_eq!(neighbors_of(&p, &mut h, 2), ["a.png", "c.png"]);
        for i in 0..2 {
            let request = p.preload_request(i);
            assert!(!request.render_document && request.pdf_page == 0);
            assert_eq!(request.detail, PreviewDetail::Standard);
        }
        assert_eq!(h.app().preview.preload.slot_names(), ["a.png", "c.png"]);
    }
);

hosted_test!(neighbors_are_skipped_unless_the_preference_is_on, |h| {
    let (p, _dir) = open_with_preload(&mut h, &FILES, "b.png", false);
    p.answer_as(0, "image/png", rasterized());
    dwell(&mut h, Duration::from_millis(500));
    assert_eq!(p.preload_count(), 0);
    assert!(!h.app().preview.preload.is_enabled());
});

hosted_test!(the_preference_applies_live_and_off_drops_all_work, |h| {
    let (p, _dir) = open_with_preload(&mut h, &FILES, "b.png", false);
    p.answer_as(0, "image/png", rasterized());
    dwell(&mut h, Duration::from_millis(300));
    assert_eq!(p.preload_count(), 0);

    set_prefs(&mut h, |s| s.preload_neighbor_previews = true);
    assert_eq!(neighbors_of(&p, &mut h, 2), ["a.png", "c.png"]);
    assert!(!p.preload_dropped_unanswered(0) && !p.preload_dropped_unanswered(1));

    set_prefs(&mut h, |s| s.preload_neighbor_previews = false);
    assert!(h.app().preview.preload.slot_names().is_empty());
    assert!(p.preload_dropped_unanswered(0) && p.preload_dropped_unanswered(1));
    dwell(&mut h, Duration::from_millis(400));
    assert_eq!(p.preload_count(), 2, "nothing restarts while it is off");
});

/// Moves the preview's focus to the file called `name` as a selection change does,
/// and reports whether it was shown at once rather than after the focus delay.
fn focus_shows_at_once(h: &mut Offscreen, names: &[&str]) -> Vec<bool> {
    let names: Vec<String> = names.iter().map(|&name| name.to_owned()).collect();
    let mut shown = Vec::new();
    h.runtime().update(|a: &mut App, tx| {
        for name in &names {
            let entry = (0..)
                .map_while(|i| a.browser.entry_at(0, i))
                .find(|entry| entry.display_name == *name)
                .unwrap();
            crate::preview::session::show_after_focus_change(a, entry, Some(0), tx);
            shown.push(
                a.preview
                    .current
                    .as_ref()
                    .is_some_and(|current| current.display_name == *name)
                    && a.preview.focus_timer.borrow().is_none(),
            );
        }
    });
    shown
}

hosted_test!(a_ready_neighbor_is_shown_without_the_focus_delay, |h| {
    let (p, _dir) = open_with_preload(&mut h, &FILES, "b.png", true);
    p.answer_as(0, "image/png", rasterized());
    neighbors_of(&p, &mut h, 2);
    for name in ["a.png", "c.png"] {
        p.answer_preload(p.preload_of(name).unwrap(), "image/png", rasterized());
    }
    assert!(h.run_until(PATIENCE, |h| {
        h.app().preview.preload.is_ready_for_test("c.png")
            && h.app().preview.preload.is_ready_for_test("a.png")
    }));
    dwell(&mut h, Duration::from_millis(250));

    assert_eq!(
        focus_shows_at_once(&mut h, &["c.png"]),
        [true],
        "a prepared file shows at once"
    );
    assert_eq!(p.count(), 2, "and asks the provider, which has it cached");
    dwell(&mut h, Duration::from_millis(250));
    assert_eq!(
        focus_shows_at_once(&mut h, &["d.png"]),
        [false],
        "a file that is not prepared waits out the debounce"
    );
});

hosted_test!(selections_in_quick_succession_keep_the_focus_delay, |h| {
    let (p, _dir) = open_with_preload(&mut h, &FILES, "b.png", true);
    p.answer_as(0, "image/png", rasterized());
    neighbors_of(&p, &mut h, 2);
    for name in ["a.png", "c.png"] {
        p.answer_preload(p.preload_of(name).unwrap(), "image/png", rasterized());
    }
    assert!(h.run_until(PATIENCE, |h| {
        h.app().preview.preload.is_ready_for_test("c.png")
            && h.app().preview.preload.is_ready_for_test("a.png")
    }));
    dwell(&mut h, Duration::from_millis(250));

    assert_eq!(
        focus_shows_at_once(&mut h, &["c.png", "b.png"]),
        [true, false],
        "key repeat is scrolling, not choosing"
    );
});

hosted_test!(a_failed_neighbor_is_dropped_and_asked_for_again, |h| {
    let (p, _dir) = open_with_preload(&mut h, &FILES, "b.png", true);
    p.answer_as(0, "image/png", rasterized());
    neighbors_of(&p, &mut h, 2);
    let next = p.preload_of("c.png").unwrap();
    p.fail_preload(next, "x");
    h.runtime()
        .update(|a: &mut App, _| a.preview.preload.schedule());
    assert!(h.run_until(PATIENCE, |_| p.preload_count() >= 3));
    assert_eq!(p.preload_request(2).entry.display_name, "c.png");
});

hosted_test!(a_presentation_change_replaces_image_neighbors, |h| {
    let (p, _dir) = open_with_preload(&mut h, &FILES, "b.png", true);
    p.answer_as(0, "image/png", rasterized());
    neighbors_of(&p, &mut h, 2);
    upd(&mut h, |a, _| {
        presentation::set_detail(a, PreviewDetail::Expanded { width: 1600 })
    });

    assert!(h.run_until(PATIENCE, |_| p.preload_count() >= 4));
    let again: Vec<_> = (2..4).map(|i| p.preload_request(i)).collect();
    assert!(again.iter().all(|r| r.detail.is_expanded()));
    assert!(p.preload_dropped_unanswered(0) && p.preload_dropped_unanswered(1));
});

fn audio_header(start_tick: u32) -> Header {
    Header {
        width: 0,
        height: 0,
        audio: true,
        duration_us: 10_000_000,
        start_tick,
        fps: 30,
        native_fps: 30,
        raw_video: false,
    }
}

/// A player on `b.mp3` with `a.mp3` and `c.mp3` parked beside it.
fn parked_audio_neighbors(h: &mut Offscreen) -> (Recorded, tempfile::TempDir) {
    DECODES.store(0, Ordering::Release);
    PARKS.store(0, Ordering::Release);
    START_DECODER.set(Some(|_, tick| {
        DECODES.fetch_add(1, Ordering::AcqRel);
        fixtures::stream(audio_header(tick))
    }));
    START_PRELOAD.set(Some(|_, tick| {
        PARKS.fetch_add(1, Ordering::AcqRel);
        fixtures::stream_preload(audio_header(tick))
    }));
    let files = [("a.mp3", MP3), ("b.mp3", MP3), ("c.mp3", MP3)];
    let (p, dir) = open_with_preload(h, &files, "b.mp3", true);
    p.answer_as(0, "audio/mpeg", sandboxed(dir.path().join("b.mp3"), true));
    wait_media(h, |s| s.duration().is_some(), "player");
    assert_eq!(DECODES.load(Ordering::Acquire), 1);

    assert_eq!(neighbors_of(&p, h, 2), ["a.mp3", "c.mp3"]);
    for name in ["a.mp3", "c.mp3"] {
        let path = dir.path().join(name);
        let i = p.preload_of(name).unwrap();
        p.answer_preload(i, "audio/mpeg", sandboxed(path, true));
    }
    assert!(h.run_until(PATIENCE, |h| {
        h.app().preview.preload.is_ready_for_test("c.mp3")
    }));
    assert_eq!(PARKS.load(Ordering::Acquire), 2);
    dwell(h, Duration::from_millis(250));
    (p, dir)
}

fn promote_c(h: &mut Offscreen, p: &Recorded) {
    assert_eq!(focus_shows_at_once(h, &["c.mp3"]), [true]);
    answer_media(h, p, 1, "c.mp3", "audio/mpeg", true);
    wait_media(
        h,
        |s| s.duration().is_some() && s.clip().name == "c.mp3",
        "promoted",
    );
    assert_eq!(
        DECODES.load(Ordering::Acquire),
        1,
        "the parked decoder carries on instead of a new one"
    );
    assert!(!h.app().preview.preload.has_parked("c.mp3"));
    assert!(h.app().preview.preload.has_parked("a.mp3"));
}

hosted_test!(
    a_parked_neighbor_becomes_the_player_without_a_new_decoder,
    |h| {
        let _hooks = Hooks;
        let (p, _dir) = parked_audio_neighbors(&mut h);
        promote_c(&mut h, &p);
    }
);

hosted_test!(
    parked_neighbors_survive_the_expanded_view_and_are_promoted_in_it,
    |h| {
        let _hooks = Hooks;
        let (p, _dir) = parked_audio_neighbors(&mut h);
        upd(&mut h, |a, _| {
            presentation::set_detail(a, PreviewDetail::Expanded { width: 1600 })
        });
        dwell(&mut h, Duration::from_millis(500));
        assert_eq!(p.preload_count(), 2, "decoders are kept at drawer size");
        assert!(h.app().preview.preload.has_parked("a.mp3"));
        promote_c(&mut h, &p);
    }
);
