// SPDX-License-Identifier: MIT

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use super::*;
use crate::{
    model::{Location, MetadataValue},
    sandbox::ImageRenderEdge,
    services::PreviewDetail,
};

const EXPANDED: PreviewDetail = PreviewDetail::Expanded { width: 1_900 };

fn request(path: &Path, name: &str, detail: PreviewDetail) -> PreviewRequest {
    let mut request = preview_request(Location::local(path), name);
    request.entry.modified_unix_seconds = MetadataValue::Known(5);
    request.detail = detail;
    request
}

fn png_bytes() -> Vec<u8> {
    let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, 64, 48).expect("surface");
    let mut png = Vec::new();
    surface.write_to_png(&mut png).expect("png");
    png
}

#[test]
fn expanded_requests_pick_the_expanded_operations_and_cache_apart() {
    with_default_main_context(|provider, context| {
        let dir = tempfile::tempdir().expect("dir");
        let image = dir.path().join("photo.png");
        fs::write(&image, png_bytes()).expect("image");
        let raw = dir.path().join("DSCF0001.RAF");
        fs::write(&raw, b"FUJIFILMCCD-RAW 0201FF383501\0").expect("raw");
        let pdf = dir.path().join("book.pdf");
        fs::write(&pdf, b"%PDF-1.4\n").expect("pdf");
        let renders = Arc::new(AtomicUsize::new(0));

        let load = |path: &Path, detail, expect: fn(&ParseOperation) -> bool| {
            let name = path
                .file_name()
                .expect("name")
                .to_string_lossy()
                .into_owned();
            let count = renders.clone();
            let events = load_until_first_event(
                provider,
                context,
                request(path, &name, detail),
                move |_, operation, _, _, _| {
                    assert!(expect(&operation), "{operation:?}");
                    count.fetch_add(1, Ordering::Relaxed);
                    Ok(parse_output(vec![1, 2, 3], 0, 1))
                },
            );
            assert!(
                matches!(events.as_slice(), [PreviewEvent::Ready(_)]),
                "{events:?}"
            );
        };

        let standard_image = |op: &ParseOperation| matches!(op, ParseOperation::PreviewImage);
        let expanded_image = |op: &ParseOperation| {
            *op == ParseOperation::PreviewImageAt(ImageRenderEdge::new(1_900))
        };
        load(&image, EXPANDED, expanded_image);
        load(&image, EXPANDED, expanded_image);
        assert_eq!(
            renders.load(Ordering::Relaxed),
            2,
            "expanded images ask the sized render, which is never cached"
        );
        load(&image, PreviewDetail::Standard, standard_image);
        assert_eq!(
            renders.load(Ordering::Relaxed),
            3,
            "standard ignores the expanded renders"
        );
        load(&image, PreviewDetail::Standard, standard_image);
        assert_eq!(renders.load(Ordering::Relaxed), 3);

        load(&raw, EXPANDED, |op| {
            matches!(op, ParseOperation::PreviewRaw)
        });
        load(&pdf, EXPANDED, |op| {
            matches!(
                op,
                ParseOperation::PreviewPdf(size) if *size == PdfRenderSize::new_expanded(1_900, 3_200)
            )
        });
        load(
            &pdf,
            PreviewDetail::Standard,
            |op| matches!(op, ParseOperation::PreviewPdf(size) if *size == PdfRenderSize::new(640, 1_800)),
        );
    });
}

#[test]
fn pdf_render_sizes_follow_the_detail() {
    let viewport = MediaPreviewSize::new(640, 480);
    assert_eq!(
        pdf_render_size(viewport, PreviewDetail::Standard),
        PdfRenderSize::new(640, 1_800)
    );
    let expanded = pdf_render_size(viewport, EXPANDED);
    assert_eq!(expanded, PdfRenderSize::new_expanded(1_900, 3_200));
    assert_ne!(expanded, PdfRenderSize::new(1_400, 1_800));
    assert_eq!(
        pdf_render_size(viewport, PreviewDetail::Expanded { width: 9_000 }),
        PdfRenderSize::new_expanded(2_400, 3_200)
    );
}

#[test]
fn expanded_renders_never_become_thumbnails() {
    crate::test_support::isolated_test(
        "adapters::local_preview::tests::expanded::expanded_renders_never_become_thumbnails",
        || {
            let dir = tempfile::tempdir().expect("dir");
            let expanded = dir.path().join("expanded.png");
            let standard = dir.path().join("standard.png");
            for path in [&expanded, &standard] {
                fs::write(path, png_bytes()).expect("image");
            }
            let provider = software_provider();
            let context = glib::MainContext::default();
            let _owner = context.acquire().expect("owner");
            for (path, detail) in [(&expanded, EXPANDED), (&standard, PreviewDetail::Standard)] {
                let name = path
                    .file_name()
                    .expect("name")
                    .to_string_lossy()
                    .into_owned();
                let png = png_bytes();
                let events = load_until_first_event(
                    &provider,
                    &context,
                    request(path, &name, detail),
                    move |_, _, _, _, _| Ok(parse_output(png, 0, 0)),
                );
                assert!(matches!(events.as_slice(), [PreviewEvent::Ready(_)]));
            }
            let stored = || crate::adapters::thumbnail_cache::lookup(&standard, 5).is_some();
            context.block_on(async {
                let deadline = std::time::Instant::now() + Duration::from_secs(5);
                while !stored() && std::time::Instant::now() < deadline {
                    glib::timeout_future(Duration::from_millis(5)).await;
                }
            });
            assert!(stored(), "a standard render is stored as the thumbnail");
            assert!(crate::adapters::thumbnail_cache::lookup(&expanded, 5).is_none());
        },
    );
}
