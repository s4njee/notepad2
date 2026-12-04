//! The sidebar: the New Note button and the notes, grouped by the day they were created.

use gpui::{
    Context, ElementId, FontWeight, IntoElement, MouseButton, MouseDownEvent, SharedString, div,
    prelude::*, px,
};
use jiff::Zoned;

use crate::{
    app::{Notepad, tabular},
    menu_bar::ContextKind,
    store::{DayGroup, stamp_label},
    theme::{self, c, colors, values},
};

impl Notepad {
    pub(crate) fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let now = Zoned::now();
        let mut list = Vec::new();
        let mut last_group = None;
        for note in self.store.notes() {
            let group = DayGroup::of(note.meta.created, &now);
            if last_group != Some(group) {
                last_group = Some(group);
                list.push(
                    div()
                        .px(px(14.))
                        .pt(px(12.))
                        .pb(px(4.))
                        .text_size(px(values::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(c(colors::TEXT_FAINT))
                        .child(group.label(&now).to_uppercase())
                        .into_any_element(),
                );
            }
            let id = note.meta.id.clone();
            let active = id == self.current;
            if active && self.reveal_current {
                self.reveal_current = false;
                self.sidebar_scroll.scroll_to_item(list.len());
            }
            let title = note.title();
            let untitled = title.is_empty();
            let title: SharedString = if untitled { "Untitled".into() } else { title.to_owned().into() };
            list.push(
                div()
                    .id(ElementId::Name(id.0.clone().into()))
                    .relative()
                    .mx(px(6.))
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(values::RADIUS_CONTROL))
                    .when(active, |e| e.bg(c(colors::INDIGO_SIDEBAR_ACTIVE)))
                    .when(!active, |e| e.hover(|e| e.bg(c(colors::BG_ELEVATED))))
                    .on_click(cx.listener({
                        let id = id.clone();
                        move |app, _, window, cx| app.select(id.clone(), window, cx)
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |app, event: &MouseDownEvent, window, cx| {
                            app.select(id.clone(), window, cx);
                            app.open_context_menu(ContextKind::Note, event.position, window, cx);
                        }),
                    )
                    .when(active, |e| {
                        e.child(
                            div()
                                .absolute()
                                .left_0()
                                .top(px(6.))
                                .bottom(px(6.))
                                .w(px(2.))
                                .rounded(px(1.))
                                .bg(c(colors::ACCENT_TEXT_INDIGO)),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(values::TYPE_TABLE_TEXT))
                            .text_color(c(if untitled { colors::TEXT_MUTED } else { colors::TEXT_PRIMARY }))
                            .truncate()
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(values::TYPE_META))
                            .text_color(c(colors::TEXT_FAINTER))
                            .font_features(tabular())
                            .child(stamp_label(note.meta.created, &now)),
                    )
                    .into_any_element(),
            );
        }

        div()
            .w(px(self.settings.sidebar_width))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(c(colors::BG_DESKTOP_SIDEBAR))
            .child(
                div()
                    .id("new-note")
                    .m(px(10.))
                    .mb(px(6.))
                    .h(px(values::HEIGHT_CONTROL))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(values::RADIUS_CONTROL))
                    .bg(c(colors::ACCENT_ALTERNATE_INDIGO))
                    .hover(|e| e.bg(c(theme::INDIGO_HOVER)))
                    .text_color(c(colors::TEXT_ON_ACCENT_LIGHT))
                    .text_size(px(values::TYPE_CONTROL))
                    .font_weight(FontWeight::MEDIUM)
                    .on_click(cx.listener(|app, _, window, cx| app.new_note(window, cx)))
                    .child(div().text_size(px(15.)).child("+"))
                    .child("New Note")
                    .child(div().ml_auto().text_size(px(values::TYPE_META)).text_color(gpui::rgb(0xc6c3e6)).child("Ctrl+N")),
            )
            .child(
                div()
                    .id("notes")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.sidebar_scroll)
                    .pb(px(8.))
                    .children(list),
            )
    }
}
