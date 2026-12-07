// SPDX-License-Identifier: MIT

//! C14 [`ImageView`] adapter for still images, SVGs, and sandboxed covers (`PreviewContent::Rasterized`).

use std::{cell::Cell, rc::Rc};

use rune::{Cx, El, ImageCache, Pixels, Tx};
use strata_components::viewers::{
    image::ImageView,
    layout::MAX_UPSCALE,
    viewport::{Mode, ViewportState},
};
use strata_core::{
    i18n::tr,
    model::{FileEntry, MetadataValue},
};

use strata_fs::services::{
    LoadHandle, MediaPreviewSize, Preview, PreviewContent, PreviewDetail, PreviewEvent,
    PreviewRequest, PreviewRequestId,
};

use super::{
    load::{DEFAULT_MEDIA_EDGE, TEXT_BYTE_LIMIT},
    viewer::Viewer,
};
use crate::{App, shell};

/// Key of the still-image viewer inside the preview drawer.
pub(crate) const IMAGE_KEY: &str = "preview-image";

const MAX_GPU_EDGE: u32 = 8192;

thread_local! {
    static NEXT_VIEWER: Cell<u64> = const { Cell::new(1) };
}

/// A sharper render asked for while the preview is expanded.
struct Sharpening {
    width: i32,
    _load: Option<LoadHandle>,
}

pub(super) struct ImageViewer {
    pub(super) viewport: ViewportState,
    pixels: Pixels,
    name: String,
    size_px: [u32; 2],
    has_alpha: bool,
    id: u64,
    entry: FileEntry,
    sharp: Option<Sharpening>,
    next_request: u64,
}

fn positive_size(size: Option<(u32, u32)>) -> Option<[u32; 2]> {
    size.filter(|&(w, h)| w > 0 && h > 0).map(|(w, h)| [w, h])
}

impl ImageViewer {
    pub(super) fn from_png(
        entry: &FileEntry,
        png: &[u8],
        source_size: Option<(u32, u32)>,
        cache: Option<&ImageCache>,
    ) -> Result<Self, String> {
        let decoded = image::load_from_memory(png).map_err(|err| err.to_string())?;
        let decoded_w = decoded.width().max(1);
        let decoded_h = decoded.height().max(1);
        let decoded_has_alpha = decoded.color().has_alpha();
        let uploaded = if decoded_w > MAX_GPU_EDGE || decoded_h > MAX_GPU_EDGE {
            decoded.resize(
                MAX_GPU_EDGE,
                MAX_GPU_EDGE,
                image::imageops::FilterType::Triangle,
            )
        } else {
            decoded
        };
        let rgba = uploaded.to_rgba8();
        let has_alpha = decoded_has_alpha && rgba.pixels().any(|p| p.0[3] < 255);
        let (tex_w, tex_h) = (rgba.width(), rgba.height());
        let pixels = Pixels::new();
        shell::upload_rgba(cache, &pixels, tex_w, tex_h, rgba.into_raw());

        let mut viewport = ViewportState::new(viewport_mode(entry));
        viewport.set_content(Some([decoded_w as f32, decoded_h as f32]));

        let entry_size = match entry.image_dimensions {
            MetadataValue::Known(dims) => Some(dims),
            MetadataValue::Unknown | MetadataValue::Unavailable => None,
        };
        let size_px = positive_size(source_size)
            .or_else(|| positive_size(entry_size))
            .unwrap_or([decoded_w, decoded_h]);

        Ok(Self {
            viewport,
            pixels,
            name: image_label(entry),
            size_px,
            has_alpha,
            id: NEXT_VIEWER.with(|next| next.replace(next.get().wrapping_add(1))),
            entry: entry.clone(),
            sharp: None,
            next_request: 1,
        })
    }

    pub(super) fn reset(&mut self) {
        let _ = self.viewport.reset();
    }
}

fn viewport_mode(entry: &FileEntry) -> Mode {
    if strata_fs::services::ModelFormat::for_name(&entry.native_name)
        == Some(strata_fs::services::ModelFormat::Gcode)
    {
        Mode::ScaleDown
    } else {
        Mode::FitMax(MAX_UPSCALE)
    }
}

fn image_label(entry: &FileEntry) -> String {
    if strata_fs::services::is_model(entry) {
        tr("Model preview")
    } else if strata_preview::sandbox::CoverFormat::for_name(&entry.native_name).is_some() {
        tr("Cover preview")
    } else {
        entry.display_name.clone()
    }
}

/// Asks for a sharper render once the preview is presented larger than the drawer.
/// It replaces the picture in place, so the zoom and the place in it stay.
pub(super) fn follow_presentation(app: &mut App) {
    let PreviewDetail::Expanded { width } = app.preview.presentation.detail() else {
        return;
    };
    let provider = app.preview.loader.provider();
    let later = app.preview.loader.later.clone();
    let Viewer::Image(image) = &mut app.preview.viewer else {
        return;
    };
    let sharper = image
        .sharp
        .as_ref()
        .is_none_or(|sharp| width as f32 > sharp.width as f32 * 1.08);
    if !sharper
        || strata_preview::sandbox::CoverFormat::for_name(&image.entry.native_name).is_some()
    {
        return;
    }
    let (id, serial) = (image.id, image.next_request);
    image.next_request = serial.wrapping_add(1);
    let request = PreviewRequest {
        id: PreviewRequestId(u64::MAX / 4 + serial),
        entry: image.entry.clone(),
        text_byte_limit: TEXT_BYTE_LIMIT,
        render_document: false,
        pdf_page: 0,
        media_size: MediaPreviewSize::for_viewport(DEFAULT_MEDIA_EDGE, DEFAULT_MEDIA_EDGE, 1),
        detail: PreviewDetail::Expanded { width },
        model_palette: Default::default(),
        model_view: Default::default(),
        archive_password: None,
    };
    let emit = Rc::new(move |event: PreviewEvent| {
        later.then(move |app: &mut App, tx: &mut Tx| on_sharper(app, (id, width), event, tx));
    });
    let load = provider.load(request, emit);
    if let Viewer::Image(image) = &mut app.preview.viewer {
        image.sharp = Some(Sharpening {
            width,
            _load: Some(load),
        });
    }
}

/// Whether the open picture is still waiting for the sharper render asked at `width`.
fn sharpening(app: &App, id: u64, width: i32) -> bool {
    matches!(&app.preview.viewer, Viewer::Image(image)
        if image.id == id && image.sharp.as_ref().is_some_and(|sharp| sharp.width == width))
}

fn on_sharper(app: &mut App, (id, width): (u64, i32), event: PreviewEvent, _: &mut Tx) -> bool {
    if !sharpening(app, id, width) {
        return false;
    }
    let PreviewEvent::Ready(Preview {
        content: PreviewContent::Rasterized { png, .. },
        ..
    }) = event
    else {
        return false;
    };
    let later = app.preview.loader.later.clone();
    glib::MainContext::default().spawn_local(async move {
        let decoded = gio::spawn_blocking(move || {
            image::load_from_memory(&png).map(|decoded| decoded.to_rgba8())
        })
        .await;
        if let Ok(Ok(rgba)) = decoded {
            later.then(move |app: &mut App, _: &mut Tx| {
                sharpening(app, id, width) && swap_raster(app, id, rgba)
            });
        }
    });
    false
}

fn swap_raster(app: &mut App, id: u64, rgba: image::RgbaImage) -> bool {
    let cache = app.window.image_cache().cloned();
    let Viewer::Image(image) = &mut app.preview.viewer else {
        return false;
    };
    if image.id != id {
        return false;
    }
    let (width, height) = rgba.dimensions();
    shell::upload_rgba(
        cache.as_deref(),
        &image.pixels,
        width,
        height,
        rgba.into_raw(),
    );
    image
        .viewport
        .replace_content([width as f32, height as f32]);
    true
}

pub(super) fn build_view(
    viewer: &ImageViewer,
    app: &App,
    cx: &mut Cx<App>,
    access: fn(&mut App) -> &mut ViewportState,
) -> El {
    ImageView::new(&viewer.viewport, access)
        .key(IMAGE_KEY)
        .pixels(&viewer.pixels)
        .name(viewer.name.clone())
        .size_px(viewer.size_px)
        .transparent(viewer.has_alpha)
        .drag_source(crate::dnd::binder(app), crate::dnd::preview_drag_source())
        .build(&app.look, cx)
}

#[cfg(test)]
mod tests;
