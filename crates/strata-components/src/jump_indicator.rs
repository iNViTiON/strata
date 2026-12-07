// SPDX-License-Identifier: MIT

//! The pill that shows the prefix of a jump to a name, pinned above the footer at the window's bottom-right.

use rune::{El, row, text};
use strata_kit::icons::IconName;
use strata_kit::look::Look;

const RADIUS: f32 = 9.0;
const MAX_WIDTH: f32 = 320.0;
/// The distance from the window's bottom: the footer's height and a gap.
const BOTTOM: f32 = 48.0;

/// What the pill says and how.
pub struct JumpIndicator<'a> {
    /// The element's key.
    pub key: &'a str,
    /// The prefix, or the hint that names what to type.
    pub shown: &'a str,
    /// Whether `shown` is the hint, which reads muted.
    pub placeholder: bool,
    /// Whether an entry's name begins with the prefix; the pill reads as an error when none does.
    pub matched: bool,
    /// The accessible name.
    pub label: &'a str,
}

impl JumpIndicator<'_> {
    pub fn build(&self, look: &Look) -> El {
        let k = &look.kit;
        let c = &k.c;
        let (color, border, glyph) = match (self.matched, self.placeholder) {
            (false, _) => (c.danger.fg, c.danger.border, c.danger.icon),
            (true, true) => (c.text_muted, c.border_base, c.icon_accent),
            (true, false) => (c.text_base, c.border_base, c.icon_accent),
        };
        let mut pill = row()
            .key(self.key.to_owned())
            .role("status")
            .label(self.label.to_owned())
            .inert()
            .items_center()
            .gap(look.space.sm)
            .h(look.frame.control.min(28.0))
            .px(look.space.md)
            .max_w(MAX_WIDTH)
            .pin(None, None, Some(look.space.lg), Some(BOTTOM))
            .radius(look.round(RADIUS))
            .fill(c.layer_01)
            .border(1.0, look.transparency.frosted_border(border))
            .child(
                rune::icon(look.icon(IconName::Search), look.icon_size.md)
                    .color(glyph)
                    .a11y_hidden(),
            )
            .child(
                text(self.shown.to_owned())
                    .font(k.ty.ui)
                    .color(color)
                    .truncate()
                    .shrink()
                    .min_w(0.0)
                    .a11y_hidden(),
            );
        if look.transparency.frosted_glass {
            pill = pill.backdrop_blur(look.transparency.backdrop_blur);
        }
        k.shadow_layers(&k.elevation.overlay)
            .fold(pill, |pill, shadow| pill.box_shadow(shadow))
    }
}
