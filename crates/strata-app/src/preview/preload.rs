// SPDX-License-Identifier: MIT

//! Neighbor previews: with the preview open, the entries displayed directly
//! above and below the shown file are prepared through the provider's
//! low-priority `preload` path, so moving onto one needs no new decode.
//!
//! Images and PDF pages are rendered into the provider's preview cache. Video
//! and audio become parked decoders, handed to the player when selected.

use std::{
    cell::{Cell, RefCell},
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};

use rune::Tx;
use strata_core::model::{FileEntry, MetadataValue};
use strata_fs::services::{
    LoadHandle, MediaPreviewSize, PreloadKind, PreviewContent, PreviewDetail, PreviewEvent,
    PreviewRequest, SandboxedMedia, guess_content_type, preload_kind,
};

use super::{
    labels,
    load::{DEFAULT_MEDIA_EDGE, TEXT_BYTE_LIMIT},
    media::{self, Parked},
    model, preview_target,
    viewer::Viewer,
};
use crate::{App, shell, slots::Later};

const NEIGHBORS: usize = 2;
const START_DELAY: Duration = Duration::from_millis(150);
const RETRY_DELAY: Duration = Duration::from_millis(250);
const MAX_RETRIES: u32 = 24;
/// Selection changes closer together than this are scrolling, not choosing.
const RAPID_FOCUS: Duration = Duration::from_millis(150);

#[derive(Default)]
struct Shared {
    ready: Cell<bool>,
    failed: Cell<bool>,
    closed: Cell<bool>,
    media: RefCell<Option<Parked>>,
}

struct Slot {
    entry: FileEntry,
    kind: PreloadKind,
    /// Only whether it is expanded matters: renders do not depend on the width.
    expanded: bool,
    shared: Rc<Shared>,
    _load: LoadHandle,
}

impl Slot {
    /// A parked decoder is handed to a player of any size and resized there, so
    /// only the other kinds depend on the detail they were rendered for.
    fn matches(&self, entry: &FileEntry, detail: PreviewDetail) -> bool {
        same_file(&self.entry, entry)
            && (self.kind == PreloadKind::Media || self.expanded == detail.is_expanded())
    }

    fn is_failed(&self) -> bool {
        self.shared.failed.get()
            || self
                .shared
                .media
                .borrow()
                .as_ref()
                .is_some_and(Parked::is_failed)
    }

    fn is_ready(&self) -> bool {
        !self.shared.failed.get()
            && (self.shared.ready.get()
                || self
                    .shared
                    .media
                    .borrow()
                    .as_ref()
                    .is_some_and(Parked::is_ready))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.shared.closed.set(true);
        self.shared.media.borrow_mut().take();
    }
}

fn same_file(a: &FileEntry, b: &FileEntry) -> bool {
    a.location == b.location && a.modified_unix_seconds == b.modified_unix_seconds
}

enum Candidate {
    Prepare(PreloadKind),
    Skip,
    /// Listings fill in modification times later, and without one a result
    /// could not be matched to the file that produced it.
    AwaitingModifiedTime,
}

/// Whether a plugin that previews before the built-in previewer takes the file, so what
/// the sandbox would prepare is never shown.
fn plugin_takes(app: &App, entry: &FileEntry) -> bool {
    if !shell::preferences(app).plugins_enabled {
        return false;
    }
    let (content_type, _) = guess_content_type(Path::new(&entry.native_name));
    let (before_built_in, _) =
        crate::plugins::service(app).candidates_for(entry, Some(&content_type));
    !before_built_in.is_empty()
}

fn candidate(app: &App, entry: &FileEntry) -> Candidate {
    let Some(entry) = preview_target(Some(entry.clone())) else {
        return Candidate::Skip;
    };
    if entry.location.native_path().is_none() || plugin_takes(app, &entry) {
        return Candidate::Skip;
    }
    let Some(kind) = preload_kind(&entry) else {
        return Candidate::Skip;
    };
    match entry.modified_unix_seconds {
        MetadataValue::Known(_) => Candidate::Prepare(kind),
        MetadataValue::Unknown | MetadataValue::Unavailable => Candidate::AwaitingModifiedTime,
    }
}

pub(super) struct Preload {
    later: Later<App>,
    enabled: bool,
    slots: Vec<Slot>,
    timer: Rc<RefCell<Option<glib::SourceId>>>,
    retries: u32,
    last_focus: Option<Instant>,
}

impl Preload {
    pub(super) fn new(later: Later<App>, enabled: bool) -> Self {
        Self {
            later,
            enabled,
            slots: Vec::new(),
            timer: Rc::default(),
            retries: 0,
            last_focus: None,
        }
    }

    /// Follows the saved choice; turning it off drops all neighbor work at once.
    pub(super) fn set_enabled(&mut self, enabled: bool) {
        if self.enabled == enabled {
            return;
        }
        self.enabled = enabled;
        if enabled {
            self.schedule();
        } else {
            self.clear();
        }
    }

    pub(super) fn clear(&mut self) {
        self.cancel_timer();
        self.slots.clear();
    }

    fn cancel_timer(&self) {
        if let Some(timer) = self.timer.borrow_mut().take() {
            timer.remove();
        }
    }

    /// Records a selection change; `true` while the selection is moving quickly.
    pub(super) fn note_focus_change(&mut self) -> bool {
        let now = Instant::now();
        self.last_focus
            .replace(now)
            .is_some_and(|previous| now.duration_since(previous) < RAPID_FOCUS)
    }

    /// Whether `entry` can be shown from work that is already done.
    pub(super) fn is_ready(&self, entry: &FileEntry, detail: PreviewDetail) -> bool {
        self.enabled
            && self
                .slots
                .iter()
                .any(|slot| slot.matches(entry, detail) && slot.is_ready())
    }

    /// Takes the parked decoder for `source`'s file, to be promoted by its player.
    pub(super) fn take_media(
        &mut self,
        source: &SandboxedMedia,
        entry: &FileEntry,
    ) -> Option<Parked> {
        let index = self.slots.iter().position(|slot| {
            same_file(&slot.entry, entry)
                && slot
                    .shared
                    .media
                    .borrow()
                    .as_ref()
                    .is_some_and(|media| media.decodes(source))
        })?;
        let slot = self.slots.remove(index);
        slot.shared.media.borrow_mut().take()
    }

    /// Starts neighbor work once the current preview has settled.
    pub(super) fn schedule(&mut self) {
        self.retries = 0;
        self.arm(START_DELAY);
    }

    fn retry(&mut self) {
        if self.retries < MAX_RETRIES {
            self.retries += 1;
            self.arm(RETRY_DELAY);
        }
    }

    fn arm(&mut self, delay: Duration) {
        if !self.enabled {
            return;
        }
        self.cancel_timer();
        let later = self.later.clone();
        let slot = self.timer.clone();
        let source = glib::timeout_add_local_once(delay, move || {
            slot.borrow_mut().take();
            later.then(|app: &mut App, _: &mut Tx| {
                run(app);
                false
            });
        });
        self.timer.replace(Some(source));
    }

    #[cfg(test)]
    pub(super) fn is_enabled(&self) -> bool {
        self.enabled
    }

    #[cfg(test)]
    pub(super) fn slot_names(&self) -> Vec<String> {
        let mut names: Vec<_> = self
            .slots
            .iter()
            .map(|slot| slot.entry.display_name.clone())
            .collect();
        names.sort();
        names
    }

    #[cfg(test)]
    pub(super) fn is_ready_for_test(&self, name: &str) -> bool {
        self.slots
            .iter()
            .any(|slot| slot.entry.display_name == name && slot.is_ready())
    }

    #[cfg(test)]
    pub(super) fn has_parked(&self, name: &str) -> bool {
        self.slots
            .iter()
            .any(|slot| slot.entry.display_name == name && slot.shared.media.borrow().is_some())
    }
}

/// Whether the shown preview has finished loading, so neighbors cannot compete with it.
fn settled(app: &App) -> bool {
    app.preview.pending_focus.is_none()
        && app.preview.focus_timer.borrow().is_none()
        && !app.preview.loader.is_active()
        && !matches!(app.preview.viewer, Viewer::Loading | Viewer::Decoding(_))
}

fn run(app: &mut App) {
    let preview = &app.preview;
    if !preview.preload.enabled
        || !preview.enabled
        || !preview.drawer.is_open()
        || preview.drawer.is_suspended()
        || preview.current.is_none()
    {
        return;
    }
    if !settled(app) || strata_preview::sandbox::browser::thumbnails_pending() {
        app.preview.preload.retry();
        return;
    }
    let Some(neighbors) = neighbors(app) else {
        app.preview.preload.slots.clear();
        return;
    };
    if reconcile(app, neighbors) {
        app.preview.preload.retry();
    }
}

/// The entries displayed directly before and after the shown file, as `[previous, next]`.
fn neighbors(app: &App) -> Option<[Option<FileEntry>; 2]> {
    let current = &app.preview.current.as_ref()?.location;
    let (entries, _) = labels::active_listing(app)?;
    let index = entries
        .iter()
        .position(|entry| entry.location == *current)?;
    let at = |offset: isize| entries.get(index.checked_add_signed(offset)?).cloned();
    Some([at(-1), at(1)])
}

/// Makes the slots match the eligible neighbors: matching work is kept,
/// everything else is dropped, and missing work is started. `true` while a
/// neighbor is waiting for its modification time.
fn reconcile(app: &mut App, neighbors: [Option<FileEntry>; 2]) -> bool {
    let [previous, next] = neighbors;
    let mut waiting = false;
    let wanted: Vec<(FileEntry, PreloadKind)> = [next, previous]
        .into_iter()
        .flatten()
        .filter_map(|entry| match candidate(app, &entry) {
            Candidate::Prepare(kind) => Some((entry, kind)),
            Candidate::Skip => None,
            Candidate::AwaitingModifiedTime => {
                waiting = true;
                None
            }
        })
        .take(NEIGHBORS)
        .collect();
    let detail = app.preview.presentation.detail();
    app.preview.preload.slots.retain(|slot| {
        !slot.is_failed() && wanted.iter().any(|(entry, _)| slot.matches(entry, detail))
    });
    for (entry, kind) in wanted {
        let known = app
            .preview
            .preload
            .slots
            .iter()
            .any(|slot| slot.matches(&entry, detail));
        if known || (kind == PreloadKind::Media && !media::preload_available()) {
            continue;
        }
        tracing::debug!(?kind, "neighbor preview requested");
        let slot = start(app, entry, kind, detail);
        app.preview.preload.slots.push(slot);
    }
    waiting
}

fn start(app: &mut App, entry: FileEntry, kind: PreloadKind, detail: PreviewDetail) -> Slot {
    let shared = Rc::new(Shared::default());
    let weak = Rc::downgrade(&shared);
    let configured_start = shell::preferences(app).preview_video_start;
    let emit = Rc::new(move |event: PreviewEvent| {
        let Some(shared) = weak.upgrade().filter(|shared| !shared.closed.get()) else {
            return;
        };
        match event {
            PreviewEvent::Ready(preview) => match preview.content {
                PreviewContent::SandboxedMedia { media } if media::preload_available() => {
                    match media::park(&preview.content_type, media, configured_start) {
                        Ok(parked) => {
                            shared.media.replace(Some(parked));
                        }
                        Err(error) => {
                            tracing::debug!(error, "neighbor preview not started");
                            shared.failed.set(true);
                        }
                    }
                }
                PreviewContent::Rasterized { .. } | PreviewContent::Pdf { .. } => {
                    shared.ready.set(true);
                }
                _ => shared.failed.set(true),
            },
            PreviewEvent::Failed { .. } | PreviewEvent::NeedsPassword { .. } => {
                shared.failed.set(true);
            }
            PreviewEvent::Progress { .. } => {}
        }
    });
    let request = PreviewRequest {
        id: app.preview.loader.next_id(),
        entry: entry.clone(),
        text_byte_limit: TEXT_BYTE_LIMIT,
        render_document: false,
        pdf_page: 0,
        media_size: MediaPreviewSize::for_viewport(DEFAULT_MEDIA_EDGE, DEFAULT_MEDIA_EDGE, 1),
        image_edge: None,
        detail,
        model_palette: model::palette(&app.look),
        model_view: Default::default(),
        archive_password: None,
    };
    let load = app.preview.loader.provider().preload(request, emit);
    Slot {
        entry,
        kind,
        expanded: detail.is_expanded(),
        shared,
        _load: load,
    }
}
