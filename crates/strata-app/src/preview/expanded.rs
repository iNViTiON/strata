// SPDX-License-Identifier: MIT

//! The expanded preview: the live viewer shown large over the window.
//!
//! Nothing is rebuilt. While it is open the drawer stops drawing the viewer and this
//! overlay draws it, so there is one decoder, one scroll position and one zoom. The
//! shared id of the two bodies makes Rune carry the picture between the drawer and the
//! card, and none of it when motion is reduced.

use std::{cell::Cell, time::Duration};

use rune::{El, Tx, col, el, icon, row, text};
use strata_components::preview_drawer::icon_button;
use strata_core::i18n::tr;
use strata_desktop::settings::ExpandedPreviewStyle;
use strata_fs::services::{MediaPreviewSize, PreviewDetail};
use strata_kit::icons::IconName;

use strata_core::model::FileEntry;

use super::{image, media, pdf, presentation, session};
use crate::{
    App, commands, shell,
    slots::{Frame, Part, Place, Setup},
};

mod keys;

pub(super) use keys::{EXPAND, WHILE_OPEN};

/// Key of the expanded preview's card.
pub(crate) const CARD_KEY: &str = "preview-expanded";
const BACKDROP_KEY: &str = "preview-expanded-backdrop";
const BODY_KEY: &str = "preview-expanded-body";
const COLLAPSE_KEY: &str = "preview-collapse";
const DRAWER_BODY_KEY: &str = "preview-drawer-body";
const AWAY_KEY: &str = "preview-drawer-away";
/// The shared id of the drawer's body and the card's, which Rune flies between.
const MORPH: &str = "preview-expanded-morph";
/// The backdrop's share of the window's own background.
const BACKDROP_ALPHA: f32 = 0.55;
/// How much a laid-out width must differ from the one presented before the loads follow.
const WIDTH_TOLERANCE: f32 = 0.05;
/// Rune does not report a screen's refresh rate; the decode assumes the common one.
const ASSUMED_REFRESH_MILLIHERTZ: i32 = 60_000;

#[derive(Default)]
pub(super) struct Expanded {
    open: bool,
    /// Where the keyboard was, when it was not in the preview.
    came_from: Option<String>,
    took_full_screen: bool,
    full_screen: Cell<bool>,
}

pub(crate) fn is_open(app: &App) -> bool {
    app.preview.expanded.open
}

#[cfg(test)]
pub(super) fn took_full_screen(app: &App) -> bool {
    app.preview.expanded.took_full_screen
}

/// Shows the preview large, if it has something to show.
pub(super) fn open(app: &mut App, tx: &mut Tx) -> bool {
    let preview = &app.preview;
    if preview.expanded.open
        || app.browser.is_chooser_mode()
        || !preview.enabled
        || preview.current.is_none()
    {
        return false;
    }
    begin(app, tx);
    true
}

/// Opens the preview of `entry` straight into the expanded view, whose detail its load asks for.
pub(super) fn open_closed(app: &mut App, entry: FileEntry, depth: Option<usize>, tx: &mut Tx) {
    if app.preview.expanded.open || app.browser.is_chooser_mode() {
        return;
    }
    begin(app, tx);
    session::toggle(app, Some(entry), depth, tx);
    if !app.preview.enabled {
        release(app, tx);
    }
}

fn begin(app: &mut App, tx: &mut Tx) {
    keep_place(app, tx);
    let fullscreen =
        shell::preferences(app).expanded_preview_style == ExpandedPreviewStyle::Fullscreen;
    let state = &mut app.preview.expanded;
    state.open = true;
    state.came_from = tx
        .focused()
        .filter(|key| !key.starts_with("preview"))
        .map(str::to_owned);
    if fullscreen && !state.full_screen.get() {
        state.took_full_screen = true;
        tx.set_full_screen(true);
    }
    let points = app.window_size().map_or(0, |(width, _)| width);
    let width = (points as f32 * tx.scale()).round() as i32;
    presentation::set_detail(app, PreviewDetail::Expanded { width });
    focus_viewer(app, tx);
    tx.wake_after(Duration::ZERO);
}

/// Back to the drawer.
pub(super) fn close(app: &mut App, tx: &mut Tx) -> bool {
    keep_place(app, tx);
    let came_from = app.preview.expanded.came_from.take();
    if !release(app, tx) {
        return false;
    }
    match came_from {
        Some(key) => tx.focus(key, true),
        None => focus_viewer(app, tx),
    }
    tx.wake_after(Duration::ZERO);
    true
}

/// Closes the preview altogether.
pub(super) fn dismiss(app: &mut App, tx: &mut Tx) {
    release(app, tx);
    session::close(app, tx);
    if let Some(view) = shell::view_focus(app) {
        tx.focus(view, true);
    }
}

/// Ends the expanded view without moving the keyboard, for what ends the preview under it.
pub(super) fn release(app: &mut App, tx: &mut Tx) -> bool {
    let state = &mut app.preview.expanded;
    if !state.open {
        return false;
    }
    state.open = false;
    state.came_from = None;
    if std::mem::take(&mut state.took_full_screen) {
        tx.set_full_screen(false);
    }
    presentation::set_detail(app, PreviewDetail::Standard);
    true
}

/// Keeps the text at the line it shows at the top while it moves between the drawer and the
/// card, where lines wrap differently and a pixel offset would land elsewhere.
fn keep_place(app: &App, tx: &mut Tx) {
    if let Some(code) = app.preview.viewer.code_state() {
        code.scroll_to_row(code.first_row(), tx);
    }
}

fn focus_viewer(app: &mut App, tx: &mut Tx) {
    super::arm_focus_handoff(app, tx);
    if app.preview.viewer.focus_into(tx) {
        return;
    }
    match app.preview.viewer.focus_key() {
        Some(key) => tx.focus_when_shown(key, true),
        None if is_open(app) => tx.focus_when_shown(BODY_KEY, true),
        None => {
            if let Some(view) = shell::view_focus(app) {
                tx.focus(view, true);
            }
        }
    }
}

/// Makes the open viewer and its loads follow how the preview is presented.
pub(super) fn follow_presentation(app: &mut App) {
    pdf::follow_presentation(app);
    media::follow_presentation(app);
    image::follow_presentation(app);
}

/// The size to decode a video at for the expanded view, in device pixels.
pub(super) fn media_size([width, height]: [u32; 2]) -> MediaPreviewSize {
    let size = MediaPreviewSize::expanded(
        i32::try_from(width).unwrap_or(i32::MAX),
        i32::try_from(height).unwrap_or(i32::MAX),
    );
    let screen = rune::displays()
        .into_iter()
        .find(|display| display.primary)
        .map_or((i32::MAX, i32::MAX), |display| {
            (
                i32::try_from(display.size.0).unwrap_or(i32::MAX),
                i32::try_from(display.size.1).unwrap_or(i32::MAX),
            )
        });
    size.within(screen.0, screen.1)
        .for_refresh_rate(ASSUMED_REFRESH_MILLIHERTZ)
}

/// What the drawer shows in the place of the viewer: the viewer itself, or room for it while it is large.
pub(super) fn drawer_body(app: &App, body: impl FnOnce() -> El) -> El {
    if is_open(app) {
        return col().key(AWAY_KEY).w_full().h_full();
    }
    col()
        .key(DRAWER_BODY_KEY)
        .w_full()
        .h_full()
        .matched(MORPH)
        .child(body())
}

fn on_layout(app: &mut App, [_, _, width, _]: [f32; 4], tx: &mut Tx) {
    tx.live_only();
    if !is_open(app) {
        return;
    }
    let wanted = (width * tx.scale()).round() as i32;
    let PreviewDetail::Expanded { width: shown } = app.preview.presentation.detail() else {
        return;
    };
    if wanted > 0 && (wanted - shown).abs() as f32 > shown as f32 * WIDTH_TOLERANCE {
        presentation::set_detail(app, PreviewDetail::Expanded { width: wanted });
    }
}

fn collapsed(app: &mut App, tx: &mut Tx) {
    close(app, tx);
}

fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    app.preview
        .expanded
        .full_screen
        .set(frame.cx.is_full_screen());
    if !is_open(app) {
        return None;
    }
    let look = &app.look;
    let kit = &look.kit;
    let body = app
        .preview
        .viewer
        .build(app, frame.cx)
        .unwrap_or_else(|| el().key("preview-awaiting").w_full().h_full());
    let body = col()
        .key(BODY_KEY)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .focusable(true)
        .no_focus_ring()
        .matched(MORPH)
        .child(app.preview.raw.wrap_body(look, body));

    let margin = look.space.xl;
    let mut card = col()
        .key(CARD_KEY)
        .role("dialog")
        .label(tr("Expanded preview"))
        .pin(Some(margin), Some(margin), Some(margin), Some(margin))
        .radius(look.round(12.0))
        .clip_rounded(look.round(12.0))
        .fill(kit.c.layer_01)
        .border(1.0, look.transparency.frosted_border(kit.c.border_base))
        .child(header(app))
        .child(body)
        .on_key_preview(keys::on_key_preview)
        .on_layout_tx(on_layout);
    card = if look.glow.on {
        card.shadow(
            0.0,
            look.glow.radius,
            look.glow.color.alpha(look.glow.opacity),
        )
    } else {
        kit.shadow_layers(&kit.elevation.overlay)
            .fold(card, |card, shadow| card.box_shadow(shadow))
    };
    if look.transparency.frosted_glass {
        card = card.backdrop_blur(look.transparency.backdrop_blur);
    }

    let backdrop = el()
        .key(BACKDROP_KEY)
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .fill(kit.alpha(kit.c.bg_base, kit.c.bg_base.a * BACKDROP_ALPHA))
        .a11y_hidden()
        .on_press_tx(|app: &mut App, tx: &mut Tx| collapsed(app, tx));
    frame.layer.push(backdrop);
    frame.layer.push(card);
    None
}

fn header(app: &App) -> El {
    let look = &app.look;
    let k = &look.kit;
    let info = &app.preview.header;
    let mut heading = col().grow(1.0).min_w(0.0).clip_soft(0.0);
    if !info.title.is_empty() {
        heading = heading.child(
            text(info.title.clone())
                .key("preview-expanded-title")
                .w_full()
                .font(k.ty.text_xsmall_medium)
                .color(k.c.text_base)
                .truncate(),
        );
    }
    if !info.details.is_empty() {
        heading = heading.child(
            text(info.details.join(" · "))
                .key("preview-expanded-details")
                .w_full()
                .font(k.ty.small)
                .color(k.c.text_muted)
                .truncate(),
        );
    }
    let mut handle = row().grow(1.0).min_w(0.0).gap(look.space.sm).items_center();
    if let Some(glyph) = info.icon {
        handle = handle.child(
            icon(glyph, look.icon_size.md)
                .color(k.c.icon_accent)
                .a11y_hidden(),
        );
    }
    row()
        .key("preview-expanded-header")
        .w_full()
        .min_h(look.frame.bar + 2.0 * look.frame.inset)
        .py(look.frame.inset)
        .pl(look.space.md)
        .pr(look.space.sm)
        .gap(look.space.xs)
        .items_center()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_base)
        .child(handle.child(heading))
        .child(icon_button(
            COLLAPSE_KEY,
            IconName::Restore,
            &keys::collapse_label(),
            look,
            |app: &mut App, tx: &mut Tx| collapsed(app, tx),
        ))
}

/// What draws the card and watches the keyboard while it is up.
pub(crate) struct Overlay;

impl Part for Overlay {
    const PLACE: Place<App> = Place::Overlays(build);

    fn new(_: &Setup<'_>) -> Self {
        Self
    }

    fn switched(app: &mut App, tx: &mut Tx) {
        release(app, tx);
    }

    fn tab_hidden(app: &mut App, tx: &mut Tx) {
        release(app, tx);
    }

    fn poll(app: &mut App, _: f64, tx: &mut Tx) -> bool {
        if !is_open(app) {
            return false;
        }
        let at = commands::Situation::of(app, tx);
        let strayed =
            at.holds().is_none() && at.focused().is_some_and(|key| !key.starts_with("preview"));
        if strayed {
            focus_viewer(app, tx);
            return true;
        }
        false
    }
}
