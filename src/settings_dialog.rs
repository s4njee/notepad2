//! File → Settings… (Ctrl+,): the theme, picked from cards that preview it, and the
//! editor and window options. Changes apply as they are made; Done closes.

use gpui::{Context, FontWeight, IntoElement, Window, div, prelude::*, px};

use crate::{
    app::{ChooseFont, Notepad, OpenSettings, ToggleSidebar, ToggleStatusBar, ToggleWordWrap},
    dialog::{self, Modal},
    theme::{self, ActiveTheme, Bevel, Theme, ThemeId},
};

impl Notepad {
    pub(crate) fn open_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.open_modal(Modal::Settings, window, cx);
    }

    /// Switch to theme `id` everywhere, now, and remember it.
    pub(crate) fn choose_theme(&mut self, id: ThemeId, cx: &mut Context<Self>) {
        if self.settings.theme == id && cx.theme().id == id {
            return;
        }
        self.settings.theme = id;
        theme::set_theme(id, cx);
        self.apply_font(cx);
        self.save_settings();
        cx.notify();
    }

    /// Up and Down in the dialog move through the themes.
    pub(crate) fn settings_step(&mut self, step: isize, cx: &mut Context<Self>) {
        let all = ThemeId::ALL;
        let ix = all.iter().position(|&id| id == self.settings.theme).unwrap_or(0) as isize;
        let next = all[(ix + step).rem_euclid(all.len() as isize) as usize];
        self.choose_theme(next, cx);
    }

    pub(crate) fn render_settings(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *cx.theme();
        let current = self.settings.theme;
        let font = self.settings.editor_family(&t);
        let size = self.settings.editor_base_size(&t);
        let font_note = if self.settings.editor_font.is_none() { " (theme font)" } else { "" };

        let cards = ThemeId::ALL.map(|id| {
            theme_card(&t, id, id == current)
                .on_click(cx.listener(move |app, _, _, cx| app.choose_theme(id, cx)))
                .into_any_element()
        });
        let [a, b, c, d] = cards;

        dialog::panel(&t, "settings", &self.dialog_focus, 540., "Settings")
            .child(
                group(&t, "Theme")
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(div().flex().gap(px(8.)).child(a).child(b))
                            .child(div().flex().gap(px(8.)).child(c).child(d)),
                    )
                    .child(div().text_size(px(t.type_meta)).text_color(t.text_muted).child(current.description())),
            )
            .child(
                group(&t, "Editor")
                    .child(
                        dialog::checkbox(&t, "settings-wrap", "Word wrap", self.settings.word_wrap)
                            .on_click(cx.listener(|app, _, window, cx| app.toggle_word_wrap(&ToggleWordWrap, window, cx))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(div().flex_1().min_w_0().truncate().child(format!("Font: {font}, {size} px{font_note}")))
                            .child(
                                dialog::button(&t, "settings-font", "Font…", false)
                                    .on_click(cx.listener(|app, _, window, cx| app.choose_font(&ChooseFont, window, cx))),
                            ),
                    ),
            )
            .child(
                group(&t, "Window")
                    .child(
                        dialog::checkbox(&t, "settings-sidebar", "Show the sidebar", self.settings.sidebar_visible)
                            .on_click(cx.listener(|app, _, window, cx| app.toggle_sidebar(&ToggleSidebar, window, cx))),
                    )
                    .child(
                        dialog::checkbox(&t, "settings-status", "Show the status bar", self.settings.status_bar_visible)
                            .on_click(cx.listener(|app, _, window, cx| app.toggle_status_bar(&ToggleStatusBar, window, cx))),
                    ),
            )
            .child(dialog::footer().child(
                dialog::button(&t, "settings-done", "Done", true)
                    .on_click(cx.listener(|app, _, window, cx| app.close_modal(window, cx))),
            ))
    }
}

/// A titled section. Classic draws a Windows group box: an etched frame with the title
/// sitting on its top edge.
fn group(t: &Theme, title: &'static str) -> gpui::Div {
    if t.classic {
        let frame = div().relative().mt(px(8.)).px(px(10.)).pt(px(14.)).pb(px(10.)).flex().flex_col().gap(px(6.));
        let frame = t.bevel(frame, Bevel::Thin);
        frame.child(div().absolute().top(px(-7.)).left(px(8.)).px(px(3.)).bg(t.panel_bg).child(title))
    } else {
        div().pt(px(8.)).flex().flex_col().gap(px(6.)).child(
            div()
                .text_size(px(t.type_meta))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.text_muted)
                .child(title),
        )
    }
}

/// A card for theme `id`: a little window painted in that theme, and its name.
fn theme_card(t: &Theme, id: ThemeId, selected: bool) -> gpui::Stateful<gpui::Div> {
    let p = id.theme();
    let card = div()
        .id(("theme", id as usize))
        .relative()
        .flex_1()
        .min_w_0()
        .p(px(6.))
        .flex()
        .flex_col()
        .gap(px(5.))
        .rounded(px(t.radius_card))
        .child(preview(&p))
        .child(
            div()
                .font_weight(if t.classic { FontWeight::BOLD } else { FontWeight::SEMIBOLD })
                .text_color(t.text_strong)
                .truncate()
                .child(p.name),
        );
    if t.classic {
        // A selected card is pressed in, like a toggle button.
        t.bevel(card.bg(t.control_bg), if selected { Bevel::Pressed } else { Bevel::Raised })
    } else {
        card.border_2()
            .border_color(if selected { t.focus } else { t.control_border })
            .when(!selected, |d| d.hover(|d| d.bg(t.control_hover)))
    }
}

/// A miniature Notepad2 window in theme `p`: title bar, menu bar, sidebar with the active
/// entry, and a page of text.
fn preview(p: &Theme) -> impl IntoElement {
    let line = |w: f32, color| div().h(px(3.)).w(px(w)).rounded(px(1.)).bg(color);
    let row = |active: bool| {
        div()
            .h(px(9.))
            .px(px(4.))
            .flex()
            .items_center()
            .when(active, |d| d.bg(p.selected_bg))
            .child(line(26., if active && p.classic { p.selected_text } else { p.text_muted }))
    };
    let sidebar = div()
        .relative()
        .w(px(56.))
        .flex_shrink_0()
        .p(px(if p.classic { 3. } else { 2. }))
        .flex()
        .flex_col()
        .gap(px(2.))
        .bg(if p.classic { p.chrome_bg } else { p.sidebar_bg })
        .child(p.bevel(
            div().relative().h(px(9.)).bg(p.accent).flex().items_center().px(px(4.)).child(line(18., p.on_accent)),
            Bevel::ThinRaised,
        ))
        .child({
            let list = div().relative().flex_1().p(px(1.)).flex().flex_col().gap(px(1.)).bg(p.sidebar_bg);
            p.bevel(list.child(row(true)).child(row(false)).child(row(false)), Bevel::Thin)
        });
    let page = p.bevel(
        div()
            .relative()
            .flex_1()
            .p(px(5.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .bg(p.editor_bg)
            .child(line(70., p.text))
            .child(line(96., p.text))
            .child(div().flex().child(line(30., p.text)).child(div().h(px(5.)).w(px(28.)).bg(p.selection)))
            .child(line(54., p.text)),
        Bevel::Thin,
    );
    div()
        .h(px(68.))
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(px(p.radius_window.min(6.)))
        .border_1()
        .border_color(if p.classic { gpui::black() } else { p.border_strong })
        .bg(p.chrome_bg)
        .child(
            div()
                .h(px(12.))
                .flex_shrink_0()
                .px(px(4.))
                .flex()
                .items_center()
                .bg(p.title_background(true))
                .child(line(40., p.title_text)),
        )
        .child(
            div()
                .h(px(9.))
                .flex_shrink_0()
                .px(px(4.))
                .flex()
                .items_center()
                .gap(px(5.))
                .child(line(10., p.text))
                .child(line(10., p.text))
                .child(line(12., p.text)),
        )
        .child(div().flex_1().min_h_0().flex().when(p.classic, |d| d.p(px(2.)).gap(px(2.))).child(sidebar).child(page))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui::test]
    fn choosing_a_theme_installs_and_saves_it(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::store::Store::open(dir.path()).unwrap();
        let (app, cx) = cx.add_window_view(|window, cx| Notepad::new(store, Default::default(), window, cx));
        app.update(cx, |app, cx| {
            app.choose_theme(ThemeId::Classic, cx);
            assert_eq!(cx.theme().id, ThemeId::Classic);
            assert!(cx.theme().classic);
            assert_eq!(app.settings.theme, ThemeId::Classic);
            app.settings_step(1, cx);
            assert_eq!(app.settings.theme, ThemeId::Blackbird, "stepping wraps around");
            assert_eq!(cx.theme().id, ThemeId::Blackbird);
        });
    }
}
