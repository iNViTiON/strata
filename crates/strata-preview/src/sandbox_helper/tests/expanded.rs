// SPDX-License-Identifier: MIT

use crate::{sandbox::PdfRenderSize, sandbox_helper::pdf::pdf_render_request};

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
