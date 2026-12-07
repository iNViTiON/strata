// SPDX-License-Identifier: MIT

use super::{png_size, run_helper};
use crate::{
    sandbox::{EXPANDED_IMAGE_EDGE, PdfRenderSize, browser::wire::Operation},
    sandbox_helper::{browser_render, document_media, pdf::pdf_render_request},
};

#[test]
fn pdf_requests_carry_their_kind_of_limits() {
    assert_eq!(
        pdf_render_request("3:1900x3200:e"),
        Ok((3, PdfRenderSize::new_expanded(1_900, 3_200)))
    );
    assert_eq!(
        pdf_render_request("3:9999x9999:e"),
        Ok((3, PdfRenderSize::new_expanded(2_400, 3_200)))
    );
    assert_eq!(
        pdf_render_request("3:9999x9999"),
        Ok((3, PdfRenderSize::new(1_400, 1_800)))
    );
    assert!(pdf_render_request("3:1900x3200:x").is_err());
    assert!(pdf_render_request("3:1900x3200:e:e").is_err());
}

#[test]
fn expanded_image_previews_keep_far_more_pixels_than_the_drawer() {
    let directory = tempfile::tempdir().expect("fixture directory");
    let path = directory.path().join("large.png");
    let pixbuf = gdk_pixbuf::Pixbuf::new(gdk_pixbuf::Colorspace::Rgb, false, 8, 3_600, 2_400)
        .expect("large pixbuf");
    pixbuf.fill(0x3366_99ff);
    pixbuf.savev(&path, "png", &[]).expect("write fixture");

    assert_eq!(
        png_size(&document_media::image(&path, 800).expect("standard")),
        Some((800, 533))
    );
    let edge = EXPANDED_IMAGE_EDGE;
    assert_eq!(
        png_size(&document_media::image(&path, edge).expect("expanded")),
        Some((2_880, 1_920))
    );

    let output = directory.path().join("result.png");
    run_helper("preview-image-expanded", &path, &output, "0").expect("helper");
    assert_eq!(
        png_size(&std::fs::read(&output).expect("output")),
        Some((2_880, 1_920))
    );
    assert_eq!(
        std::fs::read_to_string(directory.path().join("result.meta")).expect("metadata"),
        "3600 2400"
    );

    let response = browser_render(&path, Operation::PreviewImageExpanded);
    assert_eq!(png_size(&response.png), Some((2_880, 1_920)));
    assert!(!response.metadata.is_empty());

    let small = directory.path().join("small.png");
    gdk_pixbuf::Pixbuf::new(gdk_pixbuf::Colorspace::Rgb, false, 8, 400, 300)
        .expect("small pixbuf")
        .savev(&small, "png", &[])
        .expect("write small fixture");
    assert_eq!(
        png_size(&document_media::image(&small, edge).expect("small")),
        Some((400, 300)),
        "a small image keeps its native size"
    );
}
