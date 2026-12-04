//! Blackbird colors and sizes. `colors` and `values` are generated from
//! `design/tokens.json` by `build.rs`; the few values the design system doesn't have are
//! defined here and listed under "Deviations" in `design/PROVENANCE.md`.

use gpui::{Hsla, Rgba, rgb};

include!(concat!(env!("OUT_DIR"), "/tokens.rs"));

/// A token color as a GPUI color.
pub fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// A token color with an alpha, for overlays.
pub fn ca(hex: u32, alpha: f32) -> Hsla {
    let mut color: Rgba = rgb(hex);
    color.a = alpha;
    color.into()
}

/// Text selection in the editor (deviation: `indigo/selection` is too faint behind text).
pub const EDITOR_SELECTION: u32 = 0x2a3566;
/// The New Note button while hovered: `accent/alternate-indigo`, a step lighter.
pub const INDIGO_HOVER: u32 = 0x3d4aa0;

/// The font for everything. Inter stands in for Apple's SF Pro (see plan.md).
pub const SANS: &str = "Inter";
/// Editor text size and line height (relative).
pub const EDITOR_TEXT: f32 = 14.0;
pub const EDITOR_LEADING: f32 = 1.6;
