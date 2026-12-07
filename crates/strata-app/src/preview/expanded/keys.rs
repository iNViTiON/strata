// SPDX-License-Identifier: MIT

//! The expanded preview's keys: the open view owns the keyboard, and arrows either
//! drive the preview or change file, by whether Shift is held and the saved choice.

use std::time::Duration;

use rune::{KeyEvent, Tx};
use strata_components::{
    media_player::{MediaCommand, Seek as MediaSeek},
    viewers::route::{RouteCommand, Seek as RouteSeek},
};
use strata_desktop::keys::{
    KeyPress, Keys, Modifiers,
    bindings::{
        DOWN, END_KEY, ESCAPE_ANY_SHIFT, EXPAND_PREVIEW, EXPANDED_MUTE, EXPANDED_ZOOM_FIT,
        EXPANDED_ZOOM_IN, EXPANDED_ZOOM_IN_EQUAL, EXPANDED_ZOOM_OUT, HOME_KEY, LEFT, PAGE_DOWN_KEY,
        PAGE_UP_KEY, RIGHT, SPACE, UP,
    },
};

use super::{close, dismiss, is_open, open, open_closed};
use crate::{
    App,
    commands::{self, Action, Call, Outcome, Reads, Situation, Stage},
    location::labels::with_keys,
    preview::{
        DocumentScroll, entry_supports_quick_preview, labels, media, route, scroll_document,
        session, viewer::Viewer,
    },
    shell,
};

const SEEK_STEP: Duration = Duration::from_secs(5);
const SEEK_LEAP: Duration = Duration::from_secs(60);
/// How far an arrow pans a zoomed image, in points.
const PAN_STEP: f32 = 80.0;
/// What one zoom key multiplies a PDF's zoom by.
const PDF_ZOOM_STEP: f32 = 1.25;
const PDF_PAN_STEP: f32 = 120.0;

pub(in crate::preview) const EXPAND: Action<App> =
    Action::new("preview-expand", expand).keys(&[commands::Keys {
        stage: Stage::DirectCommands,
        reads: Reads::Press(reads_expand),
        when: can_expand,
    }]);

pub(in crate::preview) const WHILE_OPEN: Action<App> =
    Action::new("preview-expanded-keys", while_open).keys(&[commands::Keys {
        stage: Stage::DirectCommands,
        reads: Reads::Press(reads),
        when: owns_keys,
    }]);

pub(super) fn collapse_label() -> String {
    with_keys(
        "Back to the small preview (%{keys})",
        Some("Back to the small preview"),
        Keys::One(EXPAND_PREVIEW.shown()),
    )
}

fn reads_expand(press: &KeyPress) -> bool {
    press.is(EXPAND_PREVIEW)
}

/// From the listing, or from the preview where it is not typing.
fn can_expand(app: &App, at: &Situation) -> bool {
    !app.browser.is_chooser_mode()
        && !shell::preferences(app).tenxer_mode
        && (is_open(app) || at.in_view() || (at.within("preview") && !at.text()))
}

fn owns_keys(app: &App, at: &Situation) -> bool {
    is_open(app) && !at.text() && !app.preview.viewer.is_plugin_dropdown_open()
}

fn expand(app: &mut App, _: &Call<'_>, tx: &mut Tx) -> Outcome {
    if is_open(app) {
        close(app, tx);
        return Outcome::Ran;
    }
    // The shelf's drawer may hold the slot; a preview command takes it back first.
    session::uncover(app, tx);
    if app.preview.enabled {
        open(app, tx);
        return Outcome::Ran;
    }
    let (depth, entry) = session::selected_entry(app);
    if let Some(entry) = super::super::preview_target(entry) {
        open_closed(app, entry, depth, tx);
    }
    Outcome::Ran
}

fn while_open(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    match call.press {
        Some(press) => run(app, press, tx),
        None => Outcome::Declined,
    }
}

/// The card's capture of a key, ahead of the viewer's own keys.
pub(super) fn on_key_preview(app: &mut App, event: &KeyEvent, tx: &mut Tx) -> bool {
    if !is_open(app) {
        return false;
    }
    let at = Situation::of(app, tx);
    if at.holds().is_some() {
        return false;
    }
    let press = commands::read(app, event, &at, tx);
    if !reads(&press) {
        return false;
    }
    shell::publish(app);
    let taken = run(app, &press, tx) == Outcome::Ran;
    if taken {
        shell::settle(app, tx);
        tx.wake_after(Duration::ZERO);
    }
    taken
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arrow {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Zoom {
    In,
    Out,
    Fit,
}

fn arrow(press: &KeyPress) -> Option<Arrow> {
    [
        (UP, Arrow::Up),
        (DOWN, Arrow::Down),
        (LEFT, Arrow::Left),
        (RIGHT, Arrow::Right),
    ]
    .into_iter()
    .find(|(key, _)| press.is(key.ignoring(Modifiers::SHIFT_MASK)))
    .map(|(_, arrow)| arrow)
}

fn motion(press: &KeyPress) -> Option<DocumentScroll> {
    if press.is(PAGE_UP_KEY) {
        Some(DocumentScroll::Page(-1))
    } else if press.is(PAGE_DOWN_KEY) {
        Some(DocumentScroll::Page(1))
    } else if press.is(HOME_KEY) {
        Some(DocumentScroll::Start)
    } else if press.is(END_KEY) {
        Some(DocumentScroll::End)
    } else {
        None
    }
}

fn zoom(press: &KeyPress) -> Option<Zoom> {
    if press.is_any(&[EXPANDED_ZOOM_IN, EXPANDED_ZOOM_IN_EQUAL]) {
        Some(Zoom::In)
    } else if press.is(EXPANDED_ZOOM_OUT) {
        Some(Zoom::Out)
    } else if press.is(EXPANDED_ZOOM_FIT) {
        Some(Zoom::Fit)
    } else {
        None
    }
}

fn reads(press: &KeyPress) -> bool {
    press.is(ESCAPE_ANY_SHIFT)
        || press.is(EXPAND_PREVIEW)
        || press.is(SPACE)
        || press.is(EXPANDED_MUTE)
        || arrow(press).is_some()
        || motion(press).is_some()
        || zoom(press).is_some()
}

/// What a key does to the open view; declined, it goes on to the viewer.
pub(super) fn run(app: &mut App, press: &KeyPress, tx: &mut Tx) -> Outcome {
    if press.is(ESCAPE_ANY_SHIFT) || press.is(EXPAND_PREVIEW) {
        close(app, tx);
        return Outcome::Ran;
    }
    if press.is(SPACE) {
        if !play_pause(app, tx) {
            dismiss(app, tx);
        }
        return Outcome::Ran;
    }
    if press.is(EXPANDED_MUTE) {
        return taken(media::command(app, MediaCommand::Mute, tx));
    }
    if let Some(arrow) = arrow(press) {
        return arrow_key(
            app,
            arrow,
            press.modifiers().contains(Modifiers::SHIFT_MASK),
            tx,
        );
    }
    if let Some(motion) = motion(press) {
        return taken(scroll_document(app, motion, tx));
    }
    match zoom(press) {
        Some(step) => taken(zoom_viewer(app, step, tx)),
        None => Outcome::Declined,
    }
}

fn taken(done: bool) -> Outcome {
    if done {
        Outcome::Ran
    } else {
        Outcome::Declined
    }
}

fn play_pause(app: &mut App, tx: &mut Tx) -> bool {
    match &app.preview.viewer {
        Viewer::Media(_) => media::command(app, MediaCommand::PlayPause, tx),
        Viewer::Route(_) => route::command(app, RouteCommand::PlayPause),
        _ => false,
    }
}

/// Viewers whose arrows are their own: the archive's tree, the model's camera and a plugin's controls.
fn keeps_arrows(viewer: &Viewer) -> bool {
    matches!(
        viewer,
        Viewer::Archive(_) | Viewer::ArchivePrompt(_) | Viewer::Model(_) | Viewer::Plugin(_)
    )
}

fn arrow_key(app: &mut App, arrow: Arrow, shift: bool, tx: &mut Tx) -> Outcome {
    if keeps_arrows(&app.preview.viewer) {
        return Outcome::Declined;
    }
    let shift_controls = shell::preferences(app).expanded_preview_shift_controls;
    if shift == shift_controls && control(app, arrow, tx) {
        return Outcome::Ran;
    }
    let way = match arrow {
        Arrow::Up | Arrow::Left => -1,
        Arrow::Down | Arrow::Right => 1,
    };
    step_file(app, way, tx);
    Outcome::Ran
}

/// Drives the viewer with an arrow: true when it had something to do.
fn control(app: &mut App, arrow: Arrow, tx: &mut Tx) -> bool {
    match &app.preview.viewer {
        Viewer::Media(_) => {
            let seek = match arrow {
                Arrow::Left => MediaSeek::Back(SEEK_STEP),
                Arrow::Right => MediaSeek::Forward(SEEK_STEP),
                Arrow::Up => MediaSeek::Forward(SEEK_LEAP),
                Arrow::Down => MediaSeek::Back(SEEK_LEAP),
            };
            media::command(app, MediaCommand::Seek(seek), tx)
        }
        Viewer::Route(_) => {
            let seconds = match arrow {
                Arrow::Left => -SEEK_STEP.as_secs_f64(),
                Arrow::Right => SEEK_STEP.as_secs_f64(),
                Arrow::Up => SEEK_LEAP.as_secs_f64(),
                Arrow::Down => -SEEK_LEAP.as_secs_f64(),
            };
            route::command(app, RouteCommand::Seek(RouteSeek::By(seconds)))
        }
        Viewer::Image(_) => pan_image(app, arrow),
        Viewer::Pdf(_) => control_pdf(app, arrow, tx),
        Viewer::Code(_) | Viewer::Document(_) => scroll_with(app, arrow, tx),
        _ => false,
    }
}

fn scroll_with(app: &mut App, arrow: Arrow, tx: &mut Tx) -> bool {
    let motion = match arrow {
        Arrow::Up => DocumentScroll::Line(-1),
        Arrow::Down => DocumentScroll::Line(1),
        Arrow::Left => DocumentScroll::Page(-1),
        Arrow::Right => DocumentScroll::Page(1),
    };
    scroll_document(app, motion, tx)
}

fn pan_image(app: &mut App, arrow: Arrow) -> bool {
    let Viewer::Image(image) = &mut app.preview.viewer else {
        return false;
    };
    let delta = match arrow {
        Arrow::Left => [PAN_STEP, 0.0],
        Arrow::Right => [-PAN_STEP, 0.0],
        Arrow::Up => [0.0, PAN_STEP],
        Arrow::Down => [0.0, -PAN_STEP],
    };
    image.viewport.pan_by(delta)
}

fn control_pdf(app: &mut App, arrow: Arrow, tx: &mut Tx) -> bool {
    if matches!(arrow, Arrow::Up | Arrow::Down) {
        return scroll_with(app, arrow, tx);
    }
    let Viewer::Pdf(pdf) = &mut app.preview.viewer else {
        return false;
    };
    let forward = arrow == Arrow::Right;
    if pdf.state.level() > 1.0 + f32::EPSILON {
        let x =
            pdf.state.scroll_pos().offset[0] + if forward { PDF_PAN_STEP } else { -PDF_PAN_STEP };
        tx.scroll_to_x(pdf.state.scroll_key(), x.max(0.0));
        return true;
    }
    let page = pdf.state.current_page();
    let target = if forward {
        page + 1
    } else {
        page.saturating_sub(1)
    };
    pdf.state.jump_to_page(target, tx);
    true
}

fn zoom_viewer(app: &mut App, step: Zoom, tx: &mut Tx) -> bool {
    match &mut app.preview.viewer {
        Viewer::Image(image) => {
            match step {
                Zoom::In => image.viewport.zoom_step(1),
                Zoom::Out => image.viewport.zoom_step(-1),
                Zoom::Fit => image.viewport.reset(),
            };
            true
        }
        Viewer::Pdf(pdf) => {
            let level = pdf.state.level();
            match step {
                Zoom::In => pdf.state.set_level(level * PDF_ZOOM_STEP),
                Zoom::Out => pdf.state.set_level(level / PDF_ZOOM_STEP),
                Zoom::Fit => {
                    pdf.state.reset_zoom(tx);
                }
            }
            true
        }
        _ => false,
    }
}

/// Moves the listing's cursor to the previous or next file that can be previewed.
fn step_file(app: &mut App, way: isize, tx: &mut Tx) {
    let (Some(depth), Some(view)) = (app.preview.current_depth, shell::shown_view(app)) else {
        return;
    };
    let Some((entries, _)) = labels::active_listing(app) else {
        return;
    };
    let from = if crate::filter::targets::showing_at(app, depth) {
        crate::filter::targets::cursor_at(app, depth).map(|entry| entry.location)
    } else {
        session::selected_entry(app).1.map(|entry| entry.location)
    }
    .or_else(|| {
        app.preview
            .current
            .as_ref()
            .map(|entry| entry.location.clone())
    });
    let Some(index) = from.and_then(|from| entries.iter().position(|e| e.location == from)) else {
        return;
    };
    let mut next = index.checked_add_signed(way);
    while let Some(at) = next {
        let Some(entry) = entries.get(at) else { return };
        if entry_supports_quick_preview(entry) {
            let row = (depth, shell::id_of(app, &entry.location));
            (view.rows.select_only)(app, row, tx);
            (view.rows.reveal)(app, row, tx);
            return;
        }
        next = at.checked_add_signed(way);
    }
}
