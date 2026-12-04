//! Format → Font…: the editor's typeface and size. The chrome keeps Inter.

use gpui::{
    Context, FontWeight, ScrollStrategy, SharedString, UniformListScrollHandle, Window, div,
    prelude::*, px, uniform_list,
};

use crate::{
    app::{ChooseFont, Notepad},
    dialog::{self, Modal},
    theme::{self, c, ca, colors, values},
};

pub const SIZES: [f32; 16] = [8., 9., 10., 11., 12., 13., 14., 15., 16., 18., 20., 22., 24., 28., 32., 36.];
const ROW: f32 = 24.;

pub struct FontDialog {
    pub families: Vec<SharedString>,
    pub family: usize,
    pub size: f32,
    pub scroll: UniformListScrollHandle,
}

/// The installed families worth listing: sorted, without duplicates or hidden (dot) names.
pub fn clean_families(mut names: Vec<String>) -> Vec<SharedString> {
    names.retain(|n| !n.is_empty() && !n.starts_with('.'));
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names.into_iter().map(SharedString::from).collect()
}

impl Notepad {
    pub(crate) fn choose_font(&mut self, _: &ChooseFont, window: &mut Window, cx: &mut Context<Self>) {
        let families = clean_families(cx.text_system().all_font_names());
        let family = families
            .iter()
            .position(|f| f.as_ref() == self.settings.font_family)
            .or_else(|| families.iter().position(|f| f.as_ref() == theme::SANS))
            .unwrap_or(0);
        let scroll = UniformListScrollHandle::new();
        scroll.scroll_to_item(family, ScrollStrategy::Center);
        self.font_dialog = Some(FontDialog { families, family, size: self.settings.font_size, scroll });
        self.open_modal(Modal::Font, window, cx);
    }

    pub(crate) fn font_step(&mut self, step: isize, cx: &mut Context<Self>) {
        if let Some(d) = &mut self.font_dialog
            && !d.families.is_empty()
        {
            d.family = (d.family as isize + step).clamp(0, d.families.len() as isize - 1) as usize;
            d.scroll.scroll_to_item(d.family, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    pub(crate) fn font_apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.font_dialog.take()
            && let Some(family) = d.families.get(d.family)
        {
            self.settings.font_family = family.to_string();
            self.settings.font_size = d.size;
            self.apply_font(cx);
            self.save_settings();
        }
        self.close_modal(window, cx);
    }

    pub(crate) fn render_font_dialog(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let Some(d) = &self.font_dialog else {
            return div().into_any_element();
        };
        let family = d.families.get(d.family).cloned().unwrap_or_else(|| theme::SANS.into());
        let size = d.size;

        let list_box = |child: gpui::AnyElement| {
            div()
                .h(px(ROW * 9.))
                .flex_shrink_0()
                .rounded(px(values::RADIUS_CONTROL))
                .border_1()
                .border_color(c(colors::BORDER_CONTROL))
                .bg(c(colors::BG_APP))
                .overflow_hidden()
                .child(child)
        };
        let row = |selected: bool| {
            div()
                .w_full()
                .h(px(ROW))
                .px(px(8.))
                .flex()
                .items_center()
                .truncate()
                .when(selected, |d| d.bg(c(theme::EDITOR_SELECTION)).text_color(c(colors::TEXT_PRIMARY)))
                .when(!selected, |d| d.hover(|d| d.bg(ca(colors::BG_CONTROL_ACTIVE, 0.7))))
        };

        let families = uniform_list(
            "font-families",
            d.families.len(),
            cx.processor(move |app: &mut Notepad, range: std::ops::Range<usize>, _, cx| {
                let Some(d) = &app.font_dialog else { return Vec::new() };
                range
                    .map(|ix| {
                        row(ix == d.family)
                            .id(("family", ix))
                            .child(d.families[ix].clone())
                            .on_click(cx.listener(move |app, _, _, cx| {
                                if let Some(d) = &mut app.font_dialog {
                                    d.family = ix;
                                    cx.notify();
                                }
                            }))
                    })
                    .collect()
            }),
        )
        .track_scroll(&d.scroll)
        .size_full();

        let sizes = div().id("font-sizes").size_full().overflow_y_scroll().children(SIZES.iter().map(|&s| {
            row(s == size)
                .id(("size", s as usize))
                .font_features(crate::app::tabular())
                .child(format!("{s}"))
                .on_click(cx.listener(move |app, _, _, cx| {
                    if let Some(d) = &mut app.font_dialog {
                        d.size = s;
                        cx.notify();
                    }
                }))
        }));

        let label = |text: &'static str| {
            div().text_size(px(values::TYPE_META)).font_weight(FontWeight::MEDIUM).text_color(c(colors::TEXT_MUTED)).child(text)
        };

        dialog::panel("font", &self.dialog_focus, 460., "Font")
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(6.)).child(label("Family")).child(list_box(families.into_any_element())))
                    .child(div().w(px(80.)).flex().flex_col().gap(px(6.)).child(label("Size")).child(list_box(sizes.into_any_element()))),
            )
            .child(div().pt(px(6.)).child(label("Preview")))
            .child(
                div()
                    .h(px(72.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .rounded(px(values::RADIUS_CONTROL))
                    .border_1()
                    .border_color(c(colors::BORDER_CONTROL))
                    .bg(c(colors::BG_APP))
                    .font_family(family)
                    .text_size(px(size))
                    .text_color(c(colors::TEXT_BODY))
                    .whitespace_nowrap()
                    .child("The quick brown fox jumps over the lazy dog"),
            )
            .child(
                dialog::footer()
                    .child(
                        dialog::button("font-ok", "OK", true)
                            .on_click(cx.listener(|app, _, window, cx| app.font_apply(window, cx))),
                    )
                    .child(
                        dialog::button("font-cancel", "Cancel", false)
                            .on_click(cx.listener(|app, _, window, cx| app.close_modal(window, cx))),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families_are_cleaned() {
        let names = ["Zed", ".Hidden", "inter", "Inter", "", "Arial"].map(String::from).to_vec();
        let got: Vec<String> = clean_families(names).iter().map(|s| s.to_string()).collect();
        assert_eq!(got, ["Arial", "inter", "Zed"]);
    }
}
