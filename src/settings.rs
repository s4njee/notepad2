//! `settings.json` in the data directory: theme, font, zoom, word wrap, what's shown, and
//! the window's size and position. Missing or unreadable settings fall back to the defaults.

use std::{fs, path::Path};

use serde::{Deserialize, Serialize};

use crate::theme::{Theme, ThemeId};

pub const ZOOM_MIN: u32 = 10;
pub const ZOOM_MAX: u32 = 500;
pub const ZOOM_STEP: u32 = 10;
pub const SIDEBAR_MIN: f32 = 160.;
pub const SIDEBAR_MAX: f32 = 360.;
pub const SIDEBAR_DEFAULT: f32 = 210.;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemeId,
    /// The editor's font (Format → Font…); `None` uses the theme's.
    pub editor_font: Option<String>,
    pub editor_size: Option<f32>,
    /// Percent, 10–500 (View → Zoom).
    pub zoom: u32,
    pub word_wrap: bool,
    pub sidebar_visible: bool,
    pub status_bar_visible: bool,
    pub match_case: bool,
    pub(crate) markdown_mode: crate::markdown::Mode,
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
            theme: ThemeId::default(),
            editor_font: None,
            editor_size: None,
            zoom: 100,
            word_wrap: true,
            sidebar_visible: true,
            status_bar_visible: true,
            match_case: false,
            markdown_mode: crate::markdown::Mode::Visual,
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
        self.editor_size = self.editor_size.filter(|s| (4.0..=200.0).contains(s));
        self.editor_font = self.editor_font.take().filter(|f| !f.trim().is_empty());
        self
    }

    /// The editor's font family under `theme`.
    pub fn editor_family(&self, theme: &Theme) -> String {
        self.editor_font.clone().unwrap_or_else(|| theme.editor_font.to_owned())
    }

    /// The editor's text size before zoom.
    pub fn editor_base_size(&self, theme: &Theme) -> f32 {
        self.editor_size.unwrap_or(theme.editor_size)
    }

    /// The editor's text size after zoom.
    pub fn editor_px(&self, theme: &Theme) -> f32 {
        (self.editor_base_size(theme) * self.zoom as f32 / 100.).max(2.)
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
        fs::write(Settings::path(dir.path()), r#"{ "zoom": 150, "word_wrap": false, "theme": "classic" }"#).unwrap();
        let s = Settings::load(dir.path());
        assert_eq!(s.zoom, 150);
        assert_eq!(s.theme, ThemeId::Classic);
        assert!(!s.word_wrap);
        assert!(s.sidebar_visible);
        let back: Settings = serde_json::from_str(&s.to_json()).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn bad_values_are_corrected() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(Settings::path(dir.path()), r#"{ "zoom": 9000, "editor_size": -3, "editor_font": " " }"#).unwrap();
        let s = Settings::load(dir.path());
        assert_eq!(s.zoom, ZOOM_MAX);
        assert_eq!(s.editor_size, None);
        assert_eq!(s.editor_font, None);
        // An unknown theme falls back to the defaults rather than failing silently later.
        fs::write(Settings::path(dir.path()), r#"{ "theme": "vaporwave" }"#).unwrap();
        assert_eq!(Settings::load(dir.path()), Settings::default());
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
        assert_eq!(s.editor_px(&Theme::blackbird()), 14.0);
        assert_eq!(s.editor_px(&Theme::classic()), 13.0);
        s.zoom = 200;
        s.editor_size = Some(10.);
        assert_eq!(s.editor_px(&Theme::classic()), 20.0);
        assert_eq!(s.editor_family(&Theme::classic()), "Liberation Mono");
        s.editor_font = Some("Hack".into());
        assert_eq!(s.editor_family(&Theme::classic()), "Hack");
    }
}
