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
    theme::{ActiveTheme, Bevel},
};

impl Notepad {
    pub(crate) fn render_sidebar(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *cx.theme();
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
                        .text_size(px(t.type_caption))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text_faint)
                        .when(t.classic, |d| d.px(px(8.)).pt(px(8.)).font_weight(FontWeight::BOLD))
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
                    .mx(px(if t.classic { 0. } else { 6. }))
                    .px(px(8.))
                    .py(px(if t.classic { 3. } else { 5. }))
                    .rounded(px(t.radius_control))
                    .when(active, |e| e.bg(t.selected_bg))
                    .when(!active, |e| e.hover(|e| e.bg(t.sidebar_hover)))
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
                    .when(active && !t.classic, |e| {
                        e.child(
                            div()
                                .absolute()
                                .left_0()
                                .top(px(6.))
                                .bottom(px(6.))
                                .w(px(2.))
                                .rounded(px(1.))
                                .bg(t.focus),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(t.type_list))
                            .text_color(match (active && t.classic, untitled) {
                                (true, _) => t.selected_text,
                                (false, true) => t.text_muted,
                                (false, false) => t.text_strong,
                            })
                            .truncate()
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(t.type_meta))
                            .text_color(if active && t.classic { t.selected_text } else { t.text_fainter })
                            .font_features(tabular())
                            .child(stamp_label(note.meta.created, &now)),
                    )
                    .into_any_element(),
            );
        }

        let new_note = div()
            .id("new-note")
            .relative()
            .m(px(if t.classic { 6. } else { 10. }))
            .mb(px(6.))
            .h(px(t.height_control))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(t.radius_control))
            .bg(t.accent)
            .hover(|e| e.bg(t.accent_hover))
            .text_color(t.on_accent)
            .text_size(px(t.type_control))
            .when(!t.classic, |d| d.font_weight(FontWeight::MEDIUM))
            .on_click(cx.listener(|app, _, window, cx| app.new_note(window, cx)))
            .child(div().text_size(px(15.)).child("+"))
            .child("New Note")
            .child(div().ml_auto().text_size(px(t.type_meta)).text_color(t.on_accent_muted).child("Ctrl+N"));
        // Classic: a list box, sunken and white, on the grey dialog face.
        let notes = div()
            .id("notes")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.sidebar_scroll)
            .pb(px(8.))
            .children(list);
        let notes = if t.classic {
            t.bevel(
                div().relative().flex_1().min_h_0().mx(px(6.)).mb(px(6.)).p(px(2.)).flex().flex_col().bg(t.sidebar_bg).child(notes),
                Bevel::Sunken,
            )
            .into_any_element()
        } else {
            notes.into_any_element()
        };

        div()
            .w(px(self.settings.sidebar_width))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(if t.classic { t.chrome_bg } else { t.sidebar_bg })
            .child(t.bevel(new_note, Bevel::Raised))
            .child(notes)
    }
}
