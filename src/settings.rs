//! `settings.json` in the data directory: font, zoom, word wrap, what's shown, and the
//! window's size and position. Missing or unreadable settings fall back to the defaults.

use std::{fs, path::Path};

use serde::{Deserialize, Serialize};

pub const ZOOM_MIN: u32 = 10;
pub const ZOOM_MAX: u32 = 500;
pub const ZOOM_STEP: u32 = 10;
pub const SIDEBAR_MIN: f32 = 160.;
pub const SIDEBAR_MAX: f32 = 360.;
pub const SIDEBAR_DEFAULT: f32 = 210.;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The editor's font (Format → Font…).
    pub font_family: String,
    pub font_size: f32,
    /// Percent, 10–500 (View → Zoom).
    pub zoom: u32,
    pub word_wrap: bool,
    pub sidebar_visible: bool,
    pub status_bar_visible: bool,
    pub match_case: bool,
    /// Dragged with the splitter, 160–360.
    pub sidebar_width: f32,
    /// Where Import and Export last looked.
    pub last_dir: Option<std::path::PathBuf>,
    pub window: Option<SavedWindow>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedWindow {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            font_family: crate::theme::SANS.into(),
            font_size: crate::theme::EDITOR_TEXT,
            zoom: 100,
            word_wrap: true,
            sidebar_visible: true,
            status_bar_visible: true,
            match_case: false,
            sidebar_width: SIDEBAR_DEFAULT,
            last_dir: None,
            window: None,
        }
    }
}

impl Settings {
    pub fn path(dir: &Path) -> std::path::PathBuf {
        dir.join("settings.json")
    }

    pub fn load(dir: &Path) -> Settings {
        let path = Self::path(dir);
        match fs::read_to_string(&path) {
            Ok(json) => serde_json::from_str::<Settings>(&json)
                .map(Settings::sanitized)
                .unwrap_or_else(|e| {
                    tracing::warn!("ignoring unreadable {}: {e}", path.display());
                    Settings::default()
                }),
            Err(_) => Settings::default(),
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("settings serialize")
    }

    fn sanitized(mut self) -> Settings {
        self.zoom = self.zoom.clamp(ZOOM_MIN, ZOOM_MAX);
        self.sidebar_width = if self.sidebar_width.is_finite() {
            self.sidebar_width.clamp(SIDEBAR_MIN, SIDEBAR_MAX)
        } else {
            SIDEBAR_DEFAULT
        };
        if !(4.0..=200.0).contains(&self.font_size) {
            self.font_size = Settings::default().font_size;
        }
        if self.font_family.trim().is_empty() {
            self.font_family = Settings::default().font_family;
        }
        self
    }

    /// The editor's text size after zoom.
    pub fn editor_px(&self) -> f32 {
        (self.font_size * self.zoom as f32 / 100.).max(2.)
    }

    /// Zoom in (+1), out (-1) or back to 100% (0).
    pub fn step_zoom(&mut self, step: i32) {
        self.zoom = match step {
            0 => 100,
            s if s > 0 => (self.zoom + ZOOM_STEP).min(ZOOM_MAX),
            _ => self.zoom.saturating_sub(ZOOM_STEP).max(ZOOM_MIN),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_fills_in_missing_fields() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Settings::load(dir.path()), Settings::default());
        fs::write(Settings::path(dir.path()), r#"{ "zoom": 150, "word_wrap": false }"#).unwrap();
        let s = Settings::load(dir.path());
        assert_eq!(s.zoom, 150);
        assert!(!s.word_wrap);
        assert!(s.sidebar_visible);
        let back: Settings = serde_json::from_str(&s.to_json()).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn bad_values_are_corrected() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(Settings::path(dir.path()), r#"{ "zoom": 9000, "font_size": -3, "font_family": " " }"#).unwrap();
        let s = Settings::load(dir.path());
        assert_eq!(s.zoom, ZOOM_MAX);
        assert_eq!(s.font_size, Settings::default().font_size);
        assert_eq!(s.font_family, Settings::default().font_family);
        fs::write(Settings::path(dir.path()), "not json").unwrap();
        assert_eq!(Settings::load(dir.path()), Settings::default());
    }

    #[test]
    fn zoom_steps_and_clamps() {
        let mut s = Settings::default();
        s.step_zoom(1);
        assert_eq!(s.zoom, 110);
        s.zoom = ZOOM_MAX;
        s.step_zoom(1);
        assert_eq!(s.zoom, ZOOM_MAX);
        s.zoom = ZOOM_MIN;
        s.step_zoom(-1);
        assert_eq!(s.zoom, ZOOM_MIN);
        s.step_zoom(0);
        assert_eq!(s.zoom, 100);
        assert_eq!(s.editor_px(), 14.0);
    }
}
