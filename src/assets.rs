//! Bundled assets: Inter 4.0 (OFL) Regular, Medium and SemiBold, and a few SVG glyphs drawn
//! for this app (caption buttons, menu checkmark).
//!
//! The fonts are static instances cut from `assets/fonts/InterVariable.ttf` by
//! `tools/instance_inter.py`: GPUI's font-kit backend only uses a variable font's default
//! instance, so every weight would otherwise render as Regular.

use std::borrow::Cow;

use gpui::{App, AssetSource, Result, SharedString};

const FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../assets/fonts/Inter-SemiBold.ttf"),
];

macro_rules! embed {
    ($($path:literal),* $(,)?) => {
        &[$(($path, include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/", $path)) as &[u8])),*]
    };
}

const FILES: &[(&str, &[u8])] = embed!(
    "icons/minimize.svg",
    "icons/maximize.svg",
    "icons/restore.svg",
    "icons/close.svg",
    "icons/check.svg",
    "icons/arrow-up.svg",
    "icons/arrow-down.svg",
);

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(FILES.iter().find(|(p, _)| *p == path).map(|(_, bytes)| Cow::Borrowed(*bytes)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(FILES
            .iter()
            .filter(|(p, _)| p.starts_with(path))
            .map(|(p, _)| SharedString::from(*p))
            .collect())
    }
}

/// Register the bundled fonts with GPUI's text system.
pub fn load_fonts(cx: &mut App) {
    let fonts = FONTS.iter().map(|b| Cow::Borrowed(*b)).collect();
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        tracing::warn!("failed to load bundled fonts: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_asset_loads() {
        for (path, bytes) in FILES {
            assert!(!bytes.is_empty(), "{path}");
            assert!(Assets.load(path).unwrap().is_some());
        }
        assert!(Assets.load("icons/missing.svg").unwrap().is_none());
    }
}
