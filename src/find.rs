//! Edit → Find / Replace: a bar floating at the top right of the editor. Matches are
//! highlighted as you type; Enter, F3 and the arrows step through them, wrapping around.

use std::ops::Range;

use gpui::{
    App, Context, Entity, Focusable, FontWeight, KeyBinding, SharedString,
    Window, actions, div, prelude::*, px, svg,
};

use crate::{
    app::{Find, FindNext, Notepad, Replace, tabular},
    dialog,
    editor::{Editor, EditorEvent},
    theme::{c, ca, colors, values},
};

actions!(find, [FindPrevious, CloseFind, ToggleMatchCase, ReplaceNext, ReplaceAll]);

pub const KEY_CONTEXT: &str = "FindBar";

pub fn key_bindings() -> Vec<KeyBinding> {
    let ctx = Some(KEY_CONTEXT);
    vec![
        KeyBinding::new("escape", CloseFind, ctx),
        KeyBinding::new("alt-c", ToggleMatchCase, ctx),
        KeyBinding::new("alt-r", ReplaceNext, ctx),
        KeyBinding::new("alt-a", ReplaceAll, ctx),
        KeyBinding::new("shift-f3", FindPrevious, Some(crate::app::KEY_CONTEXT)),
    ]
}

pub struct FindBar {
    pub open: bool,
    pub replace_mode: bool,
    pub query: Entity<Editor>,
    pub replacement: Entity<Editor>,
    /// Matches of the query in the current note, in order.
    pub matches: Vec<Range<usize>>,
}

impl FindBar {
    pub fn new(cx: &mut Context<Notepad>) -> Self {
        FindBar {
            open: false,
            replace_mode: false,
            query: cx.new(|cx| Editor::single_line("Find", cx)),
            replacement: cx.new(|cx| Editor::single_line("Replace with", cx)),
            matches: Vec::new(),
        }
    }

    fn query_text(&self, cx: &App) -> String {
        self.query.read(cx).text().to_owned()
    }
}

/// Every non-overlapping occurrence of `query` in `text`. Without `match_case`, characters
/// are compared by their lowercase forms, one character at a time, so byte offsets always
/// refer to `text` itself.
pub fn find_all(text: &str, query: &str, match_case: bool) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    if match_case {
        return text.match_indices(query).map(|(i, m)| i..i + m.len()).collect();
    }
    let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
    let mut found = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let mut hay = text[start..].char_indices();
        let mut end = None;
        let mut needle = query.chars();
        loop {
            match (needle.next(), hay.next()) {
                (None, next) => {
                    end = Some(start + next.map_or(text.len() - start, |(i, _)| i));
                    break;
                }
                (Some(q), Some((_, t))) if same(q, t) => {}
                _ => break,
            }
        }
        match end {
            Some(end) => {
                found.push(start..end);
                start = end;
            }
            None => start += text[start..].chars().next().map_or(1, char::len_utf8),
        }
    }
    found
}

/// The match to go to from the selection `sel`: the first starting at or after its end
/// (or, in reverse, the last ending at or before its start), wrapping around.
pub fn next_match(matches: &[Range<usize>], sel: &Range<usize>, reverse: bool) -> Option<usize> {
    if matches.is_empty() {
        return None;
    }
    if reverse {
        Some(matches.iter().rposition(|m| m.end <= sel.start && *m != *sel).unwrap_or(matches.len() - 1))
    } else {
        Some(matches.iter().position(|m| m.start >= sel.end && *m != *sel).unwrap_or(0))
    }
}

impl Notepad {
    // --- Opening and closing -----------------------------------------------------------

    fn open_find(&mut self, replace: bool, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.editor.read(cx).selected_text().to_owned();
        self.find.open = true;
        self.find.replace_mode = replace;
        if !selected.is_empty() && !selected.contains('\n') {
            self.find.query.update(cx, |q, cx| q.set_field_text(&selected, cx));
        } else {
            let text = self.find.query_text(cx);
            self.find.query.update(cx, |q, cx| q.set_field_text(&text, cx));
        }
        self.refresh_matches(cx);
        window.focus(&self.find.query.focus_handle(cx), cx);
        cx.notify();
    }

    pub(crate) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.open = false;
        self.find.matches.clear();
        self.editor.update(cx, |e, cx| e.set_highlights(Vec::new(), cx));
        self.focus_editor(window, cx);
        cx.notify();
    }

    fn find_action(&mut self, _: &Find, window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(false, window, cx);
    }

    fn replace_action(&mut self, _: &Replace, window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(true, window, cx);
    }

    fn close_find_action(&mut self, _: &CloseFind, window: &mut Window, cx: &mut Context<Self>) {
        self.close_find(window, cx);
    }

    // --- Matching ------------------------------------------------------------------------

    /// Recompute the matches after the query, the note or its text changed.
    pub(crate) fn refresh_matches(&mut self, cx: &mut Context<Self>) {
        if !self.find.open {
            return;
        }
        let query = self.find.query_text(cx);
        let matches = find_all(self.editor.read(cx).text(), &query, self.settings.match_case);
        self.editor.update(cx, |e, cx| e.set_highlights(matches.clone(), cx));
        self.find.matches = matches;
        cx.notify();
    }

    /// Select the next (or previous) match in the note. With no query, open the bar.
    pub(crate) fn find_step(&mut self, reverse: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.query_text(cx).is_empty() {
            self.open_find(false, window, cx);
            return;
        }
        if !self.find.open {
            self.find.open = true;
            self.refresh_matches(cx);
        }
        let sel = self.editor.read(cx).selection();
        if let Some(ix) = next_match(&self.find.matches, &sel, reverse) {
            let m = self.find.matches[ix].clone();
            self.editor.update(cx, |e, cx| e.select_range(m, cx));
        }
        cx.notify();
    }

    fn find_next_action(&mut self, _: &FindNext, window: &mut Window, cx: &mut Context<Self>) {
        self.find_step(false, window, cx);
    }

    fn find_previous_action(&mut self, _: &FindPrevious, window: &mut Window, cx: &mut Context<Self>) {
        self.find_step(true, window, cx);
    }

    /// As the query is typed, jump to the first match from where the search started.
    fn on_query_changed(&mut self, cx: &mut Context<Self>) {
        self.refresh_matches(cx);
        let sel = self.editor.read(cx).selection();
        let from = sel.start..sel.start;
        if let Some(ix) = next_match(&self.find.matches, &from, false) {
            let m = self.find.matches[ix].clone();
            self.editor.update(cx, |e, cx| e.select_range(m, cx));
        }
    }

    pub(crate) fn on_find_field_event(
        &mut self,
        field: &Entity<Editor>,
        event: EditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_query = *field == self.find.query;
        match event {
            EditorEvent::Changed if is_query => self.on_query_changed(cx),
            EditorEvent::Submit { reverse } if is_query => self.find_step(reverse, window, cx),
            EditorEvent::Submit { .. } => self.replace_next(window, cx),
            EditorEvent::TabOut { .. } => {
                let other = if is_query && self.find.replace_mode { &self.find.replacement } else { &self.find.query };
                window.focus(&other.focus_handle(cx), cx);
            }
            _ => {}
        }
        cx.notify();
    }

    fn toggle_match_case(&mut self, _: &ToggleMatchCase, _: &mut Window, cx: &mut Context<Self>) {
        self.settings.match_case = !self.settings.match_case;
        self.save_settings();
        self.refresh_matches(cx);
    }

    /// Which match (0-based) the selection is, if it is one.
    fn current_match(&self, cx: &App) -> Option<usize> {
        let sel = self.editor.read(cx).selection();
        self.find.matches.binary_search_by_key(&sel.start, |m| m.start).ok().filter(|&i| self.find.matches[i] == sel)
    }

    // --- Replacing -----------------------------------------------------------------------

    /// Replace the selected match, then select the next one.
    fn replace_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.current_match(cx) {
            let m = self.find.matches[ix].clone();
            let with = self.find.replacement.read(cx).text().to_owned();
            self.editor.update(cx, |e, cx| e.replace_range(m, &with, cx));
            self.refresh_matches(cx);
        }
        self.find_step(false, window, cx);
    }

    fn replace_next_action(&mut self, _: &ReplaceNext, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.replace_mode {
            self.replace_next(window, cx);
        }
    }

    /// Replace every match as a single undo step.
    fn replace_all(&mut self, _: &ReplaceAll, _: &mut Window, cx: &mut Context<Self>) {
        if !self.find.replace_mode {
            return;
        }
        self.refresh_matches(cx);
        if self.find.matches.is_empty() {
            return;
        }
        let with = self.find.replacement.read(cx).text().to_owned();
        let text = self.editor.read(cx).text();
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        for m in &self.find.matches {
            out.push_str(&text[last..m.start]);
            out.push_str(&with);
            last = m.end;
        }
        out.push_str(&text[last..]);
        self.editor.update(cx, |e, cx| e.replace_all_text(&out, cx));
        self.refresh_matches(cx);
    }

    pub(crate) fn find_handlers<E: InteractiveElement>(&self, root: E, cx: &mut Context<Self>) -> E {
        root.on_action(cx.listener(Self::find_action))
            .on_action(cx.listener(Self::replace_action))
            .on_action(cx.listener(Self::find_next_action))
            .on_action(cx.listener(Self::find_previous_action))
    }

    // --- Rendering -----------------------------------------------------------------------

    pub(crate) fn render_find_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let focused = |field: &Entity<Editor>, window: &Window, cx: &App| field.focus_handle(cx).is_focused(window);
        let query_focused = focused(&self.find.query, window, cx);
        let replace_focused = focused(&self.find.replacement, window, cx);
        let n = self.find.matches.len();
        let has_query = !self.find.query.read(cx).text().is_empty();
        let count: SharedString = match (has_query, n, self.current_match(cx)) {
            (false, _, _) => "".into(),
            (true, 0, _) => "No results".into(),
            (true, n, Some(i)) => format!("{} of {n}", i + 1).into(),
            (true, n, None) => format!("{n} found").into(),
        };
        let match_case = self.settings.match_case;

        let icon_button = |id: &'static str, icon: &'static str, enabled: bool| {
            div()
                .id(id)
                .size(px(26.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(values::RADIUS_CONTROL))
                .when(enabled, |d| d.hover(|d| d.bg(c(colors::BG_CONTROL_ACTIVE))))
                .child(svg().path(icon).size(px(14.)).text_color(c(if enabled {
                    colors::TEXT_BODY
                } else {
                    colors::STATE_DISABLED
                })))
        };
        let text_button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .h(px(26.))
                .px(px(10.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .rounded(px(values::RADIUS_CONTROL))
                .border_1()
                .border_color(c(colors::BORDER_CONTROL))
                .bg(c(colors::BG_CONTROL))
                .hover(|d| d.bg(c(colors::BG_CONTROL_ACTIVE)))
                .child(label)
        };

        let query_row = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(dialog::field(query_focused).flex_1().min_w_0().h(px(28.)).child(self.find.query.clone()))
            .child(
                div()
                    .w(px(68.))
                    .flex_shrink_0()
                    .text_size(px(values::TYPE_META))
                    .text_color(c(if has_query && n == 0 { colors::STATUS_ERROR } else { colors::TEXT_MUTED }))
                    .font_features(tabular())
                    .text_center()
                    .child(count),
            )
            .child(
                icon_button("find-prev", "icons/arrow-up.svg", n > 0)
                    .on_click(cx.listener(|app, _, window, cx| app.find_step(true, window, cx))),
            )
            .child(
                icon_button("find-next", "icons/arrow-down.svg", n > 0)
                    .on_click(cx.listener(|app, _, window, cx| app.find_step(false, window, cx))),
            )
            .child(
                div()
                    .id("match-case")
                    .size(px(26.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(values::RADIUS_CONTROL))
                    .font_weight(FontWeight::MEDIUM)
                    .when(match_case, |d| {
                        d.bg(ca(colors::ACCENT_ALTERNATE_INDIGO, 0.35)).text_color(c(colors::TEXT_PRIMARY))
                    })
                    .when(!match_case, |d| d.text_color(c(colors::TEXT_MUTED)).hover(|d| d.bg(c(colors::BG_CONTROL_ACTIVE))))
                    .child("Aa")
                    .on_click(cx.listener(|app, _, window, cx| app.toggle_match_case(&ToggleMatchCase, window, cx))),
            )
            .child(
                icon_button("find-close", "icons/close.svg", true)
                    .on_click(cx.listener(|app, _, window, cx| app.close_find(window, cx))),
            );

        div()
            .id("find-bar")
            .key_context(KEY_CONTEXT)
            .absolute()
            .top(px(8.))
            .right(px(20.))
            .w(px(420.))
            .p(px(6.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .occlude()
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .bg(c(colors::BG_ELEVATED))
            .border_1()
            .border_color(c(colors::BORDER_MENU_DIVIDER))
            .rounded(px(values::RADIUS_CARD))
            .shadow(vec![gpui::BoxShadow::new(px(0.), px(6.), ca(0x000000, 0.4)).blur_radius(px(16.))])
            .text_size(px(values::TYPE_CONTROL))
            .text_color(c(colors::TEXT_BODY))
            .on_action(cx.listener(Self::close_find_action))
            .on_action(cx.listener(Self::toggle_match_case))
            .on_action(cx.listener(Self::replace_next_action))
            .on_action(cx.listener(Self::replace_all))
            .child(query_row)
            .when(self.find.replace_mode, |bar| {
                bar.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(
                            dialog::field(replace_focused)
                                .flex_1()
                                .min_w_0()
                                .h(px(28.))
                                .child(self.find.replacement.clone()),
                        )
                        .child(
                            text_button("replace-one", "Replace")
                                .on_click(cx.listener(|app, _, window, cx| app.replace_next(window, cx))),
                        )
                        .child(
                            text_button("replace-all", "Replace All")
                                .on_click(cx.listener(|app, _, window, cx| app.replace_all(&ReplaceAll, window, cx))),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_with_and_without_case() {
        let text = "Cat cat CAT caT";
        assert_eq!(find_all(text, "cat", true), vec![4..7]);
        assert_eq!(find_all(text, "cat", false), vec![0..3, 4..7, 8..11, 12..15]);
        assert!(find_all(text, "", false).is_empty());
        assert_eq!(find_all("aaaa", "aa", false), vec![0..2, 2..4]);
    }

    #[test]
    fn case_folding_keeps_byte_offsets_of_the_text() {
        // 'İ' lowercases to two chars; it shouldn't throw the offsets off.
        let text = "ÉTÉ été İx";
        assert_eq!(find_all(text, "été", false), vec![0..5, 6..11]);
        assert_eq!(find_all(text, "x", false), vec![14..15]);
    }

    #[test]
    fn steps_forward_and_back_with_wrap() {
        let m = vec![0..2, 5..7, 9..11];
        assert_eq!(next_match(&m, &(3..3), false), Some(1));
        assert_eq!(next_match(&m, &(5..7), false), Some(2));
        assert_eq!(next_match(&m, &(9..11), false), Some(0));
        assert_eq!(next_match(&m, &(5..7), true), Some(0));
        assert_eq!(next_match(&m, &(0..2), true), Some(2));
        assert_eq!(next_match(&[], &(0..0), false), None);
    }
}
