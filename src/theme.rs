//! Themes. The window paints from one [`Theme`], installed as a GPUI global and chosen
//! in Settings: Blackbird (the default), mkit Light and mkit Dark (from mkit's tokens), and
//! Classic, the Windows 98 Notepad look.
//!
//! Blackbird's `colors` and `values` are generated from `design/tokens.json` by `build.rs`;
//! the few values the design system doesn't have are defined here and listed under
//! "Deviations" in `design/PROVENANCE.md`.

use gpui::{
    App, Background, BoxShadow, Div, Global, Hsla, ParentElement, Rgba, Styled, div,
    linear_color_stop, linear_gradient, px, rgb,
};
use serde::{Deserialize, Serialize};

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

/// `a` moved toward `b` by `t` (0–1), in RGB.
fn mix(a: Rgba, b: Rgba, t: f32) -> Hsla {
    Rgba { r: a.r + (b.r - a.r) * t, g: a.g + (b.g - a.g) * t, b: a.b + (b.b - a.b) * t, a: 1. }.into()
}

fn with_alpha(color: Rgba, a: f32) -> Hsla {
    Rgba { a, ..color }.into()
}

/// Text selection in the Blackbird editor (deviation: `indigo/selection` is too faint
/// behind text).
pub const EDITOR_SELECTION: u32 = 0x2a3566;
/// The New Note button while hovered: `accent/alternate-indigo`, a step lighter.
pub const INDIGO_HOVER: u32 = 0x3d4aa0;
/// Blackbird's font. Inter stands in for Apple's SF Pro (see plan.md).
pub const SANS: &str = "Inter";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeId {
    #[default]
    Blackbird,
    MkitLight,
    MkitDark,
    Classic,
}

impl ThemeId {
    pub const ALL: [ThemeId; 4] = [ThemeId::Blackbird, ThemeId::MkitLight, ThemeId::MkitDark, ThemeId::Classic];

    pub fn theme(self) -> Theme {
        match self {
            ThemeId::Blackbird => Theme::blackbird(),
            ThemeId::MkitLight => Theme::mkit(self, &mkit_core::theme::LIGHT),
            ThemeId::MkitDark => Theme::mkit(self, &mkit_core::theme::DARK),
            ThemeId::Classic => Theme::classic(),
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            ThemeId::Blackbird => "Graphite and indigo, from the Blackbird design system.",
            ThemeId::MkitLight => "mkit's standard light palette.",
            ThemeId::MkitDark => "mkit's standard dark palette.",
            ThemeId::Classic => "Windows 98 Notepad: grey 3D controls and a monospace page.",
        }
    }
}

/// Everything the window paints with. `Copy`, so render code takes its own copy.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub id: ThemeId,
    pub name: &'static str,
    /// Win32 style: 3D bevels instead of borders, square corners, no shadows, a
    /// gradient caption and selection painted in the highlight colour.
    pub classic: bool,
    pub ui_font: &'static str,
    /// The editor's font unless the user picks one in Format → Font…
    pub editor_font: &'static str,
    pub editor_size: f32,
    pub editor_leading: f32,

    // Surfaces.
    pub editor_bg: Hsla,
    /// Single-line fields (Find, Go To…).
    pub field_bg: Hsla,
    /// Title bar and menu bar.
    pub chrome_bg: Hsla,
    pub status_bg: Hsla,
    pub sidebar_bg: Hsla,
    /// A sidebar row under the pointer.
    pub sidebar_hover: Hsla,
    /// Menus, dialogs and the find bar.
    pub panel_bg: Hsla,
    pub control_bg: Hsla,
    pub control_hover: Hsla,
    /// Behind a dialog.
    pub backdrop: Hsla,

    // Lines.
    pub border: Hsla,
    /// Under the title bar.
    pub border_row: Hsla,
    /// The window's outline and the editor's scrollbars.
    pub border_strong: Hsla,
    pub control_border: Hsla,
    /// Menu and dialog outlines, menu separators.
    pub divider: Hsla,
    /// Focused fields, the active entry's bar, the saving dot.
    pub focus: Hsla,

    // Text.
    pub text: Hsla,
    pub text_strong: Hsla,
    pub text_secondary: Hsla,
    pub text_muted: Hsla,
    pub text_faint: Hsla,
    pub text_fainter: Hsla,
    pub text_disabled: Hsla,

    // Accent: the default button and New Note.
    pub accent: Hsla,
    pub accent_hover: Hsla,
    pub on_accent: Hsla,
    pub on_accent_muted: Hsla,
    /// The selected sidebar entry and the highlighted menu item.
    pub selected_bg: Hsla,
    pub selected_text: Hsla,

    // Editor.
    pub selection: Hsla,
    pub match_bg: Hsla,
    pub caret: Hsla,

    pub success: Hsla,
    pub danger: Hsla,
    pub close_hover: Hsla,
    pub shadow: Option<Hsla>,

    // Title bar: a gradient from `title_bg` to `title_bg_end` (the same colour when flat).
    pub title_bg: Hsla,
    pub title_bg_end: Hsla,
    pub title_inactive_bg: Hsla,
    pub title_inactive_bg_end: Hsla,
    pub title_text: Hsla,
    pub title_text_inactive: Hsla,

    // Sizes, in logical pixels.
    pub radius_control: f32,
    pub radius_card: f32,
    pub radius_window: f32,
    pub height_title: f32,
    pub height_menu_bar: f32,
    pub height_control: f32,
    pub height_menu_item: f32,
    pub height_status_bar: f32,
    pub type_control: f32,
    pub type_meta: f32,
    pub type_caption: f32,
    pub type_list: f32,
    pub type_dialog_title: f32,
}

impl Global for Theme {}

/// `cx.theme()`: the theme the window paints with.
pub trait ActiveTheme {
    fn theme(&self) -> &Theme;
}

impl ActiveTheme for App {
    fn theme(&self) -> &Theme {
        self.try_global::<Theme>().unwrap_or(&BLACKBIRD_FALLBACK)
    }
}

static BLACKBIRD_FALLBACK: std::sync::LazyLock<Theme> = std::sync::LazyLock::new(Theme::blackbird);

/// Install `id` as the window's theme (and as mkit's, so mkit widgets would match).
pub fn set_theme(id: ThemeId, cx: &mut App) {
    let mut theme = id.theme();
    // A theme's fonts may not be installed (Classic wants Liberation); fall back to Inter.
    let names = cx.text_system().all_font_names();
    let installed = |family: &str| names.iter().any(|n| n == family);
    if !installed(theme.ui_font) {
        tracing::warn!("{} isn't installed; using {SANS}", theme.ui_font);
        theme.ui_font = SANS;
    }
    if !installed(theme.editor_font) {
        theme.editor_font = SANS;
    }
    cx.set_global(theme);
    match id {
        ThemeId::MkitLight | ThemeId::Classic => mkit_core::theme::set_theme(cx, mkit_core::theme::LIGHT),
        ThemeId::MkitDark | ThemeId::Blackbird => mkit_core::theme::set_theme(cx, mkit_core::theme::DARK),
    }
    cx.refresh_windows();
}

// Windows 98's system colours.
mod win98 {
    pub const FACE: u32 = 0xc0c0c0;
    pub const LIGHT: u32 = 0xdfdfdf;
    pub const HIGHLIGHT: u32 = 0xffffff;
    pub const SHADOW: u32 = 0x808080;
    pub const DARK: u32 = 0x000000;
    pub const NAVY: u32 = 0x000080;
    pub const CAPTION_END: u32 = 0x1084d0;
    pub const INACTIVE: u32 = 0x808080;
    pub const INACTIVE_END: u32 = 0xb5b5b5;
}

impl Theme {
    pub fn blackbird() -> Theme {
        Theme {
            id: ThemeId::Blackbird,
            name: "Blackbird",
            classic: false,
            ui_font: SANS,
            editor_font: SANS,
            editor_size: 14.,
            editor_leading: 1.6,
            editor_bg: c(colors::BG_APP),
            field_bg: c(colors::BG_CONTROL),
            chrome_bg: c(colors::BG_DESKTOP_TOOLBAR),
            status_bg: c(colors::BG_CHROME),
            sidebar_bg: c(colors::BG_DESKTOP_SIDEBAR),
            sidebar_hover: c(colors::BG_ELEVATED),
            panel_bg: c(colors::BG_ELEVATED),
            control_bg: c(colors::BG_CONTROL),
            control_hover: c(colors::BG_CONTROL_ACTIVE),
            backdrop: ca(colors::BG_CANVAS, 0.6),
            border: c(colors::BORDER_DEFAULT),
            border_row: c(colors::BORDER_ROW),
            border_strong: c(colors::BORDER_STRONG),
            control_border: c(colors::BORDER_CONTROL),
            divider: c(colors::BORDER_MENU_DIVIDER),
            focus: c(colors::ACCENT_TEXT_INDIGO),
            text: c(colors::TEXT_BODY),
            text_strong: c(colors::TEXT_PRIMARY),
            text_secondary: c(colors::TEXT_SECONDARY),
            text_muted: c(colors::TEXT_MUTED),
            text_faint: c(colors::TEXT_FAINT),
            text_fainter: c(colors::TEXT_FAINTER),
            text_disabled: c(colors::STATE_DISABLED),
            accent: c(colors::ACCENT_ALTERNATE_INDIGO),
            accent_hover: c(INDIGO_HOVER),
            on_accent: c(colors::TEXT_ON_ACCENT_LIGHT),
            on_accent_muted: c(0xc6c3e6),
            selected_bg: c(colors::INDIGO_SIDEBAR_ACTIVE),
            selected_text: c(colors::TEXT_PRIMARY),
            selection: c(EDITOR_SELECTION),
            match_bg: ca(colors::ACCENT, 0.28),
            caret: c(colors::TEXT_PRIMARY),
            success: c(colors::PROGRESS_COMPLETE),
            danger: c(colors::STATUS_ERROR),
            close_hover: c(0xc4402f),
            shadow: Some(ca(0x000000, 0.5)),
            title_bg: c(colors::BG_DESKTOP_TOOLBAR),
            title_bg_end: c(colors::BG_DESKTOP_TOOLBAR),
            title_inactive_bg: c(colors::BG_DESKTOP_TOOLBAR),
            title_inactive_bg_end: c(colors::BG_DESKTOP_TOOLBAR),
            title_text: c(colors::TEXT_PRIMARY),
            title_text_inactive: c(colors::TEXT_MUTED),
            radius_control: values::RADIUS_CONTROL,
            radius_card: values::RADIUS_CARD,
            radius_window: values::RADIUS_WINDOW,
            height_title: 32.,
            height_menu_bar: 26.,
            height_control: values::HEIGHT_CONTROL,
            height_menu_item: values::HEIGHT_MENU_ITEM,
            height_status_bar: values::HEIGHT_STATUS_BAR,
            type_control: values::TYPE_CONTROL,
            type_meta: values::TYPE_META,
            type_caption: values::TYPE_CAPTION,
            type_list: values::TYPE_TABLE_TEXT,
            type_dialog_title: values::TYPE_SETTINGS_TITLE,
        }
    }

    /// A theme from mkit's semantic tokens. mkit leaves fonts to the app: Inter.
    pub fn mkit(id: ThemeId, m: &mkit_core::theme::Theme) -> Theme {
        let k = &m.colors;
        let dark = id == ThemeId::MkitDark;
        let black = Rgba { r: 0., g: 0., b: 0., a: 1. };
        let white = Rgba { r: 1., g: 1., b: 1., a: 1. };
        let toward_text = |base: Rgba, t: f32| mix(base, k.text, t);
        Theme {
            id,
            name: if dark { "mkit Dark" } else { "mkit Light" },
            classic: false,
            ui_font: SANS,
            editor_font: SANS,
            editor_size: m.typography.body,
            editor_leading: 1.6,
            editor_bg: k.surface.into(),
            field_bg: k.surface.into(),
            chrome_bg: k.background.into(),
            status_bg: k.background.into(),
            sidebar_bg: toward_text(k.background, if dark { 0.02 } else { 0.025 }),
            sidebar_hover: toward_text(k.background, 0.06),
            panel_bg: k.elevated_surface.into(),
            control_bg: k.surface.into(),
            control_hover: toward_text(k.surface, 0.07),
            backdrop: with_alpha(black, if dark { 0.55 } else { 0.3 }),
            border: k.border.into(),
            border_row: k.border.into(),
            border_strong: toward_text(k.border, 0.15),
            control_border: k.border.into(),
            divider: k.border.into(),
            focus: k.focus.into(),
            text: k.text.into(),
            text_strong: k.text.into(),
            text_secondary: mix(k.text, k.text_muted, 0.5),
            text_muted: k.text_muted.into(),
            text_faint: k.text_muted.into(),
            text_fainter: mix(k.text_muted, k.background, 0.3),
            text_disabled: k.disabled.into(),
            accent: k.accent.into(),
            accent_hover: mix(k.accent, if dark { white } else { black }, 0.12),
            on_accent: k.accent_text.into(),
            on_accent_muted: with_alpha(k.accent_text, 0.75),
            selected_bg: mix(k.background, k.accent, if dark { 0.2 } else { 0.12 }),
            selected_text: k.text.into(),
            selection: mix(k.surface, k.accent, if dark { 0.35 } else { 0.25 }),
            match_bg: with_alpha(k.warning, if dark { 0.35 } else { 0.3 }),
            caret: k.text.into(),
            success: k.success.into(),
            danger: k.danger.into(),
            close_hover: k.danger.into(),
            shadow: Some(m.shadows.large.color.into()),
            title_bg: k.background.into(),
            title_bg_end: k.background.into(),
            title_inactive_bg: k.background.into(),
            title_inactive_bg_end: k.background.into(),
            title_text: k.text.into(),
            title_text_inactive: k.text_muted.into(),
            radius_control: m.radii.small,
            radius_card: m.radii.medium,
            radius_window: m.radii.medium,
            height_title: 34.,
            height_menu_bar: 28.,
            height_control: m.controls.xsmall,
            height_menu_item: m.controls.xsmall,
            height_status_bar: 26.,
            type_control: m.typography.body - 1.,
            type_meta: m.typography.caption,
            type_caption: m.typography.caption - 1.,
            type_list: m.typography.body - 1.,
            type_dialog_title: m.typography.heading_small,
        }
    }

    /// Windows 98: the system palette, 3D bevels, a navy gradient caption, and the
    /// metric-compatible Liberation fonts standing in for MS Sans Serif and Courier New.
    pub fn classic() -> Theme {
        use win98::*;
        Theme {
            id: ThemeId::Classic,
            name: "Classic",
            classic: true,
            ui_font: "Liberation Sans",
            editor_font: "Liberation Mono",
            editor_size: 13.,
            editor_leading: 1.3,
            editor_bg: c(HIGHLIGHT),
            field_bg: c(HIGHLIGHT),
            chrome_bg: c(FACE),
            status_bg: c(FACE),
            sidebar_bg: c(HIGHLIGHT),
            sidebar_hover: c(HIGHLIGHT),
            panel_bg: c(FACE),
            control_bg: c(FACE),
            control_hover: c(FACE),
            backdrop: ca(0, 0.),
            border: c(SHADOW),
            border_row: c(FACE),
            border_strong: c(SHADOW),
            control_border: c(SHADOW),
            divider: c(SHADOW),
            focus: c(DARK),
            text: c(DARK),
            text_strong: c(DARK),
            text_secondary: c(DARK),
            text_muted: c(0x404040),
            text_faint: c(SHADOW),
            text_fainter: c(SHADOW),
            text_disabled: c(SHADOW),
            accent: c(FACE),
            accent_hover: c(FACE),
            on_accent: c(DARK),
            on_accent_muted: c(0x404040),
            selected_bg: c(NAVY),
            selected_text: c(HIGHLIGHT),
            selection: c(NAVY),
            match_bg: ca(0xffff00, 0.7),
            caret: c(DARK),
            success: c(0x008000),
            danger: c(0xa00000),
            close_hover: c(FACE),
            shadow: None,
            title_bg: c(NAVY),
            title_bg_end: c(CAPTION_END),
            title_inactive_bg: c(INACTIVE),
            title_inactive_bg_end: c(INACTIVE_END),
            title_text: c(HIGHLIGHT),
            title_text_inactive: c(FACE),
            radius_control: 0.,
            radius_card: 0.,
            radius_window: 0.,
            height_title: 22.,
            height_menu_bar: 22.,
            height_control: 23.,
            height_menu_item: 20.,
            height_status_bar: 22.,
            type_control: 12.,
            type_meta: 11.5,
            type_caption: 11.,
            type_list: 12.,
            type_dialog_title: 12.,
        }
    }

    /// The title bar's background: a left-to-right gradient (flat unless classic).
    pub fn title_background(&self, active: bool) -> Background {
        let (from, to) = if active {
            (self.title_bg, self.title_bg_end)
        } else {
            (self.title_inactive_bg, self.title_inactive_bg_end)
        };
        linear_gradient(90., linear_color_stop(from, 0.), linear_color_stop(to, 1.))
    }

    /// A drop shadow `y` down, blurred by `blur`; none in classic.
    pub fn drop_shadow(&self, y: f32, blur: f32) -> Vec<BoxShadow> {
        self.shadow.map(|color| BoxShadow::new(px(0.), px(y), color).blur_radius(px(blur))).into_iter().collect()
    }

    /// Selected text in the editor: classic paints it in the highlight colour, white on
    /// navy; the others keep the text colour over a tinted selection.
    pub fn selected_editor_text(&self) -> Option<Hsla> {
        self.classic.then_some(self.selected_text)
    }

    /// Draw a Win32 3D edge inside `el` (classic only; other themes return it as is).
    /// `el` must be positioned (relative or absolute), and keep two pixels of padding for
    /// the edge to sit in.
    pub fn bevel<E: ParentElement + Styled>(&self, el: E, kind: Bevel) -> E {
        if !self.classic {
            return el;
        }
        use win98::*;
        // (top-left, bottom-right) colours, outer ring then inner ring.
        let rings: &[(u32, u32)] = match kind {
            Bevel::Raised => &[(HIGHLIGHT, DARK), (LIGHT, SHADOW)],
            Bevel::Window => &[(LIGHT, DARK), (HIGHLIGHT, SHADOW)],
            Bevel::Sunken => &[(SHADOW, HIGHLIGHT), (DARK, LIGHT)],
            Bevel::Pressed => &[(DARK, HIGHLIGHT), (SHADOW, LIGHT)],
            Bevel::Thin => &[(SHADOW, HIGHLIGHT)],
            Bevel::ThinRaised => &[(HIGHLIGHT, SHADOW)],
        };
        el.children(rings.iter().enumerate().flat_map(|(i, &(tl, br))| edges(i as f32, c(tl), c(br))))
    }
}

/// A Win32 edge style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bevel {
    /// Buttons, menus, dialogs.
    Raised,
    /// A window's frame.
    Window,
    /// Text fields and the edit area.
    Sunken,
    /// A button held down, or a toggle that is on.
    Pressed,
    /// Status bar panes.
    Thin,
    /// A menu bar title under the pointer.
    ThinRaised,
}

/// One ring of a 3D edge, `inset` pixels in: top and left in `tl`, bottom and right in `br`.
fn edges(inset: f32, tl: Hsla, br: Hsla) -> [Div; 4] {
    let i = px(inset);
    let line = || div().absolute();
    [
        line().top(i).left(i).right(i).h(px(1.)).bg(tl),
        line().top(i).left(i).bottom(i).w(px(1.)).bg(tl),
        line().bottom(i).left(i).right(i).h(px(1.)).bg(br),
        line().top(i).right(i).bottom(i).w(px(1.)).bg(br),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_theme_is_complete_and_round_trips() {
        for id in ThemeId::ALL {
            let theme = id.theme();
            assert_eq!(theme.id, id);
            assert!(!theme.name.is_empty());
            assert!(theme.height_control > 0. && theme.type_control > 0.);
            let json = serde_json::to_string(&id).unwrap();
            assert_eq!(serde_json::from_str::<ThemeId>(&json).unwrap(), id);
        }
        assert_eq!(serde_json::to_string(&ThemeId::MkitDark).unwrap(), "\"mkit-dark\"");
    }

    #[test]
    fn mkit_themes_use_mkit_tokens() {
        let light = ThemeId::MkitLight.theme();
        assert_eq!(light.accent, Hsla::from(mkit_core::theme::LIGHT.colors.accent));
        assert_eq!(light.editor_bg, Hsla::from(mkit_core::theme::LIGHT.colors.surface));
        let dark = ThemeId::MkitDark.theme();
        assert_eq!(dark.text, Hsla::from(mkit_core::theme::DARK.colors.text));
    }
}
