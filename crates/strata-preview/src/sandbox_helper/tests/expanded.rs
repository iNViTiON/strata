// SPDX-License-Identifier: MIT

use crate::{
    sandbox::PdfRenderSize,
    sandbox_helper::{media_preview_size, pdf::pdf_render_request},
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
fn a_media_size_argument_keeps_the_expanded_ceiling_and_scaling() {
    let drawer = media_preview_size("2600x1600").expect("drawer size");
    assert_eq!(
        (drawer.width, drawer.height, drawer.expanded),
        (1280, 1280, false)
    );

    let expanded = media_preview_size("2600x1600:e@60").expect("expanded size");
    assert_eq!(
        (expanded.width, expanded.height, expanded.expanded),
        (2600, 1600, true)
    );
    assert_eq!(expanded.max_fps, 60);
    assert_eq!(
        media_preview_size("2600x1600:e@30")
            .expect("slow screen")
            .max_fps,
        30
    );
    assert_eq!(
        media_preview_size("2600x1600:e").expect("rateless").max_fps,
        30
    );
    assert_eq!(
        media_preview_size("2600x1600:e@144")
            .expect("fast screen")
            .max_fps,
        60
    );
    assert!(media_preview_size("2600x1600:e@fast").is_err());
    assert!(media_preview_size("2600x1600:ex").is_err());

    assert_eq!(media_preview_size("0").expect("legacy size").width, 1280);
    assert!(media_preview_size("wide:e").is_err());
}
