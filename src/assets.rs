//! Bundled fonts: Inter 4.0 (OFL) Regular, Medium and SemiBold.
//!
//! These are static instances cut from `assets/fonts/InterVariable.ttf` by
//! `tools/instance_inter.py`: GPUI's font-kit backend only uses a variable font's default
//! instance, so every weight would otherwise render as Regular.

use std::borrow::Cow;

use gpui::App;

const FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
];

/// Register the bundled fonts with GPUI's text system.
pub fn load_fonts(cx: &mut App) {
    let fonts = FONTS.iter().map(|b| Cow::Borrowed(*b)).collect();
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        tracing::warn!("failed to load bundled fonts: {e}");
    }
}
