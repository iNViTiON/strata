// SPDX-License-Identifier: MIT

use std::{cell::Cell, rc::Rc};

use rune::Key;
use strata_components::viewers::{layout::MAX_UPSCALE, viewport::Mode};
use strata_core::model::Location;
use strata_desktop::settings::ExpandedPreviewStyle;
use strata_fs::services::{PreviewContent, PreviewDetail};

use super::*;
use crate::{
    preview::{expanded, presentation},
    startup::{self, UiThread},
    test_support::{hosted_after, in_own_process},
};

fn expand(h: &mut Offscreen) {
    press(h, Key::Text(" ".into()), SHIFT);
}

fn is_expanded(h: &Offscreen) -> bool {
    expanded::is_open(h.app())
}

fn detail(h: &Offscreen) -> PreviewDetail {
    h.app().preview.presentation.detail()
}

fn current_name(h: &Offscreen) -> Option<String> {
    h.app()
        .preview
        .current
        .as_ref()
        .map(|entry| entry.display_name.clone())
}

fn text(content: &str) -> PreviewContent {
    PreviewContent::Text {
        content: content.to_owned(),
        truncated: false,
    }
}

/// A preview of `first` among `files`, with the listing focused and the text shown.
fn previewing(h: &mut Offscreen, p: &Recorded, files: &[(&str, &str)]) -> tempfile::TempDir {
    install(h, p);
    let dir = listed_with(h, files);
    disable_auto_preview(h);
    select(h, &Location::local(dir.path().join(files[0].0)));
    focus_view(h);
    space(h);
    p.wait_for(h, 0);
    p.answer_as(0, "text/plain", text(files[0].1));
    wait_for_code_preview(h);
    dir
}

hosted_test!(shift_space_expands_the_preview_and_escape_returns, |h| {
    let p = Recorded::default();
    let _dir = previewing(&mut h, &p, &[("a.txt", "alpha"), ("b.txt", "beta")]);
    assert_eq!(detail(&h), PreviewDetail::Standard);

    expand(&mut h);
    assert!(is_expanded(&h));
    assert!(matches!(detail(&h), PreviewDetail::Expanded { width } if width > 0));
    assert!(has_element_key(&h, expanded::CARD_KEY));

    esc(&mut h);
    assert!(!is_expanded(&h));
    assert_eq!(detail(&h), PreviewDetail::Standard);
    assert!(h.app().preview.is_enabled_for_test());
    assert!(!has_element_key(&h, expanded::CARD_KEY));

    esc(&mut h);
    assert!(!h.app().preview.is_enabled_for_test());
});

hosted_test!(shift_space_toggles_and_the_header_button_expands, |h| {
    let p = Recorded::default();
    let _dir = previewing(&mut h, &p, &[("a.txt", "alpha")]);

    expand(&mut h);
    assert!(is_expanded(&h));
    expand(&mut h);
    assert!(!is_expanded(&h));
    assert!(h.app().preview.is_enabled_for_test());

    click_key(&mut h, "preview-expand");
    assert!(is_expanded(&h));
    click_key(&mut h, "preview-collapse");
    assert!(!is_expanded(&h));
    expand(&mut h);
    click_at(&mut h, 4.0, 4.0);
    assert!(!is_expanded(&h), "a press outside the card returns");
});

hosted_test!(shift_space_on_a_closed_preview_opens_it_expanded, |h| {
    let p = Recorded::default();
    install(&mut h, &p);
    let dir = listed_with(&mut h, &[("a.txt", "alpha")]);
    disable_auto_preview(&mut h);
    select(&mut h, &Location::local(dir.path().join("a.txt")));
    focus_view(&mut h);

    expand(&mut h);
    assert!(is_expanded(&h));
    p.wait_for(&mut h, 0);
    assert!(p.request(0).detail.is_expanded());
});

hosted_test!(space_in_the_expanded_view_closes_the_preview, |h| {
    let p = Recorded::default();
    let _dir = previewing(&mut h, &p, &[("a.txt", "alpha")]);
    expand(&mut h);
    space(&mut h);
    assert!(!is_expanded(&h));
    assert!(!h.app().preview.is_enabled_for_test());
    assert_eq!(detail(&h), PreviewDetail::Standard);
});

hosted_test!(presentation_listeners_hear_the_view_open_and_close, |h| {
    let p = Recorded::default();
    let _dir = previewing(&mut h, &p, &[("a.txt", "alpha")]);
    let heard = Rc::new(Cell::new(0));
    let counter = heard.clone();
    h.app_mut()
        .preview
        .presentation
        .on_changed(move |_| counter.set(counter.get() + 1));

    expand(&mut h);
    let opened = heard.get();
    assert!(opened >= 1);
    esc(&mut h);
    assert!(heard.get() > opened);
});

hosted_test!(loads_while_expanded_ask_for_the_expanded_detail, |h| {
    let p = Recorded::default();
    let dir = previewing(&mut h, &p, &[("a.txt", "alpha"), ("b.txt", "beta")]);
    expand(&mut h);
    select(&mut h, &Location::local(dir.path().join("b.txt")));
    p.wait_for(&mut h, 1);
    assert!(p.request(1).detail.is_expanded());
    esc(&mut h);
    select(&mut h, &Location::local(dir.path().join("a.txt")));
    p.wait_for(&mut h, 2);
    assert_eq!(p.request(2).detail, PreviewDetail::Standard);
});

hosted_test!(
    arrows_change_file_and_shift_arrows_control_the_preview,
    |h| {
        let p = Recorded::default();
        let _dir = previewing(&mut h, &p, &[("a.txt", "alpha"), ("b.txt", "beta")]);
        expand(&mut h);

        press(&mut h, Key::Down, SHIFT);
        assert_eq!(current_name(&h).as_deref(), Some("a.txt"));

        key(&mut h, Key::Down);
        assert!(h.run_until(PATIENCE, |h| current_name(h).as_deref() == Some("b.txt")));
        assert!(is_expanded(&h), "changing file keeps the view open");
        key(&mut h, Key::Up);
        assert!(h.run_until(PATIENCE, |h| current_name(h).as_deref() == Some("a.txt")));
        key(&mut h, Key::Up);
        assert_eq!(
            current_name(&h).as_deref(),
            Some("a.txt"),
            "the cursor stops at the first file"
        );
        assert!(is_expanded(&h));
    }
);

hosted_test!(the_hold_shift_setting_swaps_the_arrows, |h| {
    let p = Recorded::default();
    let _dir = previewing(&mut h, &p, &[("a.txt", "alpha"), ("b.txt", "beta")]);
    set_prefs(&mut h, |s| s.expanded_preview_shift_controls = false);
    expand(&mut h);

    key(&mut h, Key::Down);
    assert_eq!(current_name(&h).as_deref(), Some("a.txt"));

    press(&mut h, Key::Down, SHIFT);
    assert!(h.run_until(PATIENCE, |h| current_name(h).as_deref() == Some("b.txt")));
});

hosted_test!(
    an_expanded_image_asks_for_a_sharper_render_and_keeps_its_zoom,
    |h| {
        let p = Recorded::default();
        install(&mut h, &p);
        let dir = listed_with(&mut h, &[("pic.png", "")]);
        disable_auto_preview(&mut h);
        select(&mut h, &Location::local(dir.path().join("pic.png")));
        focus_view(&mut h);
        space(&mut h);
        p.wait_for(&mut h, 0);
        p.answer_as(
            0,
            "image/png",
            PreviewContent::Rasterized {
                png: png(64, 32),
                source_size: Some((1024, 512)),
            },
        );
        let content = |h: &Offscreen| match &h.app().preview.viewer {
            Viewer::Image(image) => image.viewport.content(),
            _ => None,
        };
        wait_until(&mut h, |h| content(h) == Some([64.0, 32.0]));
        let shown_edge = |h: &Offscreen| match &h.app().preview.viewer {
            Viewer::Image(image) => Some(image.pixels.size().0),
            _ => None,
        };

        expand(&mut h);
        p.wait_for(&mut h, 1);
        assert!(p.request(1).image_edge.is_some());
        p.answer_as(
            1,
            "image/png",
            PreviewContent::Rasterized {
                png: png(256, 128),
                source_size: Some((1024, 512)),
            },
        );
        wait_until(&mut h, |h| shown_edge(h) == Some(256));

        esc(&mut h);
        assert_eq!(shown_edge(&h), Some(256));
        assert_eq!(
            content(&h),
            Some([64.0, 32.0]),
            "the picture keeps its place"
        );
        assert_eq!(p.count(), 2, "returning asks for nothing new");
    }
);

hosted_test!(
    an_expanded_pdf_renders_within_the_larger_limits_and_back,
    |h| {
        let p = Recorded::default();
        install(&mut h, &p);
        let dir = listed_with(&mut h, &[("doc.pdf", "")]);
        disable_auto_preview(&mut h);
        select(&mut h, &Location::local(dir.path().join("doc.pdf")));
        focus_view(&mut h);
        space(&mut h);
        upd(&mut h, |a, _| {
            super::super::show_pdf_for_test(a, &png(40, 60))
        });
        let renders_expanded = |h: &Offscreen| match &h.app().preview.viewer {
            Viewer::Pdf(pdf) => Some(pdf.renders_expanded()),
            _ => None,
        };
        assert_eq!(renders_expanded(&h), Some(false));

        expand(&mut h);
        assert_eq!(renders_expanded(&h), Some(true));
        esc(&mut h);
        assert_eq!(renders_expanded(&h), Some(false));
    }
);

hosted_test!(the_expanded_decode_follows_the_screen_and_frame_rate, |h| {
    let size = expanded::media_size([5000, 2000]);
    assert!(size.expanded);
    assert_eq!(size.max_fps, 60);
    assert!(size.width <= strata_fs::services::MediaPreviewSize::MAX_EXPANDED_EDGE);
    let _ = &mut h;
});

hosted_test!(
    the_fullscreen_style_takes_the_window_and_gives_it_back,
    |h| {
        let p = Recorded::default();
        let _dir = previewing(&mut h, &p, &[("a.txt", "alpha")]);
        set_prefs(&mut h, |s| {
            s.expanded_preview_style = ExpandedPreviewStyle::Fullscreen
        });
        expand(&mut h);
        assert!(expanded::took_full_screen(h.app()));
        esc(&mut h);
        assert!(!expanded::took_full_screen(h.app()));
        set_prefs(&mut h, |s| {
            s.expanded_preview_style = ExpandedPreviewStyle::Overlay
        });
        expand(&mut h);
        assert!(!expanded::took_full_screen(h.app()));
    }
);

hosted_test!(presentation_follows_the_detail_it_was_given, |h| {
    upd(&mut h, |a, _| {
        presentation::set_detail(a, PreviewDetail::Expanded { width: 900 })
    });
    assert_eq!(detail(&h), PreviewDetail::Expanded { width: 900 });
    upd(&mut h, |a, _| {
        presentation::set_detail(a, PreviewDetail::Standard)
    });
    assert_eq!(detail(&h), PreviewDetail::Standard);
});

#[test]
fn saved_expanded_preview_choices_apply_before_settings_opens() {
    hosted_after(
        module_path!().strip_prefix("strata_app::").unwrap(),
        "saved_expanded_preview_choices_apply_before_settings_opens",
        || {
            let file = strata_core::storage::config_directory().join("settings.toml");
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(
                file,
                "expanded_preview_style = \"fullscreen\"\nexpanded_preview_shift_controls = false\n",
            )
            .unwrap();
        },
        |mut h| {
            let p = Recorded::default();
            let _dir = previewing(&mut h, &p, &[("a.txt", "alpha"), ("b.txt", "beta")]);
            expand(&mut h);
            assert!(expanded::took_full_screen(h.app()));

            key(&mut h, Key::Down);
            assert_eq!(current_name(&h).as_deref(), Some("a.txt"));
            press(&mut h, Key::Down, SHIFT);
            assert!(h.run_until(PATIENCE, |h| current_name(h).as_deref() == Some("b.txt")));
        },
    );
}

#[test]
fn a_sibling_window_follows_the_expanded_preview_settings_live() {
    in_own_process(
        &format!("{MODULE}::expanded::a_sibling_window_follows_the_expanded_preview_settings_live"),
        &[],
        || {
            let ui = UiThread::claim().unwrap();
            let mut w1 = Offscreen::new(ui, startup::load_settings());
            let mut w2 = Offscreen::new(ui, shell::share_settings(w1.app()));
            let p = Recorded::default();
            let _dir = previewing(&mut w2, &p, &[("a.txt", "alpha"), ("b.txt", "beta")]);
            expand(&mut w2);

            set_prefs(&mut w1, |s| {
                s.expanded_preview_shift_controls = false;
                s.expanded_preview_style = ExpandedPreviewStyle::Fullscreen;
            });
            while w2.turn() {}
            let prefs = |h: &Offscreen| {
                let prefs = shell::preferences(h.app());
                (
                    prefs.expanded_preview_shift_controls,
                    prefs.expanded_preview_style,
                )
            };
            assert_eq!(prefs(&w2), (false, ExpandedPreviewStyle::Fullscreen));

            key(&mut w2, Key::Down);
            assert_eq!(
                current_name(&w2).as_deref(),
                Some("a.txt"),
                "plain arrows control the preview here now"
            );
            press(&mut w2, Key::Down, SHIFT);
            assert!(w2.run_until(PATIENCE, |h| current_name(h).as_deref() == Some("b.txt")));

            esc(&mut w2);
            expand(&mut w2);
            assert!(expanded::took_full_screen(w2.app()));
        },
    );
}

fn small_video(
    _: strata_fs::services::SandboxedMedia,
    tick: u32,
) -> Result<strata_preview::sandbox::media::Session, String> {
    super::make_stream(16, 16, false, 10_000_000, tick)
}

/// Waits for the shown player to draw a frame within, or beyond, the drawer's upscale cap.
fn wait_fit(h: &mut Offscreen, name: &str, expanded: bool) {
    let fits = |h: &Offscreen| {
        let viewport = &super::media_state(h)?.viewport;
        let level = viewport.level()?;
        Some(if expanded {
            viewport.mode() == Mode::Fit && level > MAX_UPSCALE
        } else {
            viewport.mode() == Mode::FitMax(MAX_UPSCALE) && level <= MAX_UPSCALE
        })
    };
    assert!(
        h.run_until(PATIENCE, |h| current_name(h).as_deref() == Some(name)
            && fits(h) == Some(true)),
        "{name} expanded={expanded}: {:?}",
        super::media_state(h).map(|state| (state.viewport.mode(), state.viewport.level()))
    );
}

hosted_test!(
    a_small_video_fills_the_expanded_view_and_returns_to_its_cap,
    |h| {
        crate::preview::media::START_DECODER.set(Some(small_video));
        let files = [("alpha.mp4", "x"), ("beta.mp4", "x")];
        let (p, dir) = super::open_media(&mut h, &files, "alpha.mp4", "video/mp4");
        wait_fit(&mut h, "alpha.mp4", false);

        expand(&mut h);
        wait_fit(&mut h, "alpha.mp4", true);

        key(&mut h, Key::Down);
        super::answer_media(&mut h, &p, 1, "beta.mp4", "video/mp4", false);
        wait_fit(&mut h, "beta.mp4", true);

        esc(&mut h);
        wait_fit(&mut h, "beta.mp4", false);

        esc(&mut h);
        select(&mut h, &Location::local(dir.path().join("alpha.mp4")));
        focus_view(&mut h);
        expand(&mut h);
        super::answer_media(&mut h, &p, 2, "alpha.mp4", "video/mp4", false);
        wait_fit(&mut h, "alpha.mp4", true);
    }
);

thread_local! {
    static CLIP: std::cell::RefCell<Option<std::path::PathBuf>> = const { std::cell::RefCell::new(None) };
}

fn decoded_for_real(
    mut source: strata_fs::services::SandboxedMedia,
    tick: u32,
) -> Result<strata_preview::sandbox::media::Session, String> {
    source.path = CLIP.with_borrow(Clone::clone).expect("the clip");
    strata_preview::sandbox::media::fixtures::helper_stream(&source, tick)
}

fn full_hd_clip(directory: &std::path::Path) -> std::path::PathBuf {
    let path = directory.join("clip.mkv");
    let made = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-f", "lavfi", "-i"])
        .arg("testsrc2=size=1920x1080:rate=60:duration=30")
        .args([
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=30",
        ])
        .args(["-c:v", "mpeg4", "-q:v", "12", "-c:a", "pcm_s16le"])
        .arg(&path)
        .status()
        .expect("ffmpeg");
    assert!(made.success());
    path
}

hosted_test!(
    expanding_a_video_decodes_it_larger_through_the_real_decoder,
    |h| {
        let clips = tempfile::tempdir().unwrap();
        CLIP.set(Some(full_hd_clip(clips.path())));
        crate::preview::media::START_DECODER.set(Some(decoded_for_real));
        let (_p, _dir) = super::open_media(&mut h, &[("alpha.mp4", "x")], "alpha.mp4", "video/mp4");
        let shown = |h: &Offscreen| {
            super::media_state(h)
                .and_then(|state| state.viewport.content())
                .map(|[width, _]| width)
        };
        set_prefs(&mut h, |s| s.preview_autoplay = true);
        assert!(h.run_until(super::PATIENCE, |h| shown(h).is_some_and(|w| w > 800.0)));
        upd(&mut h, |a, tx| {
            assert!(crate::preview::media::command(
                a,
                strata_components::media_player::MediaCommand::PlayPause,
                tx
            ));
        });
        let drawer = shown(&h).unwrap();

        expand(&mut h);
        assert!(
            h.run_until(super::PATIENCE, |h| shown(h)
                .is_some_and(|w| w > drawer + 100.0)),
            "the drawer's {drawer} px frame was only stretched: {:?}",
            shown(&h)
        );
        CLIP.set(None);
    }
);
