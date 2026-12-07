// SPDX-License-Identifier: MIT

use super::{PDF_PREVIEW, check_valid, has_all, has_none, joined};
use crate::sandbox::{EXPANDED_IMAGE_EDGE, MediaPreviewBackend, ParseOperation, PdfRenderSize};

fn png(width: u32, height: u32) -> Vec<u8> {
    [
        b"\x89PNG\r\n\x1a\n".as_slice(),
        &13u32.to_be_bytes(),
        b"IHDR",
        &width.to_be_bytes(),
        &height.to_be_bytes(),
    ]
    .concat()
}

fn sw(operation: ParseOperation, value: i32) -> String {
    joined(
        "/home/alice/Documents/large.pdf",
        operation,
        value,
        MediaPreviewBackend::Software,
        &[],
    )
}

#[test]
fn expanded_previews_pass_their_own_limits_to_the_helper() {
    let expanded = ParseOperation::PreviewPdf(PdfRenderSize::new_expanded(1_900, 3_200));
    has_all(
        &sw(expanded, 1),
        &["preview-pdf /input.pdf /output/result.png 1:1900x3200:e software"],
    );
    let standard = sw(PDF_PREVIEW.clone(), 1);
    has_all(&standard, &["1:640x800 software"]);
    has_none(&standard, &[":e"]);
    has_all(
        &sw(ParseOperation::PreviewImageExpanded, 0),
        &["preview-image-expanded /input.pdf /output/result.png 0 software"],
    );
}

#[test]
fn expanded_outputs_are_bounded_by_their_own_limits() {
    let edge = EXPANDED_IMAGE_EDGE;
    check_valid(
        &ParseOperation::PreviewImageExpanded,
        &[(&png(edge, edge), true), (&png(edge + 1, 1), false)],
    );
    check_valid(
        &ParseOperation::PreviewImage,
        &[(&png(800, 800), true), (&png(801, 1), false)],
    );
    check_valid(
        &ParseOperation::PreviewPdf(PdfRenderSize::new_expanded(2_400, 3_200)),
        &[(&png(2_400, 3_200), true), (&png(2_401, 1), false)],
    );
    check_valid(&PDF_PREVIEW, &[(&png(1_400, 1_800), false)]);
}

#[test]
fn expanded_pdf_sizes_clamp_to_their_own_kind() {
    let standard = PdfRenderSize::for_viewport_width(9_000);
    assert_eq!(standard, PdfRenderSize::new(1_400, 1_800));
    assert!(!standard.is_expanded());
    let expanded = PdfRenderSize::for_expanded_width(9_000);
    assert_eq!(expanded, PdfRenderSize::new_expanded(2_400, 3_200));
    assert!(expanded.is_expanded());
    assert_ne!(
        PdfRenderSize::for_expanded_width(1_400),
        PdfRenderSize::new(1_400, 1_800)
    );
    assert_eq!(expanded.image_limits(), (2_400, 3_200, 7_680_000));
    assert_eq!(standard.image_limits(), (1_400, 1_800, 2_500_000));
    let drawer_sized_but_expanded = PdfRenderSize::new_expanded(9_000, 9_000);
    assert_eq!(drawer_sized_but_expanded.normalized(), expanded);
}
