//! The plain-text editor: a full-pane, borderless, word-wrapping text area.
//!
//! Modelled on mkit's `text-area` (the IME handler and UTF-16 bookkeeping follow it), but it
//! paints shaped lines itself in a custom element, scrolls itself, and handles the keys a
//! notepad needs (Enter, Backspace, Delete, Up/Down by visual row, Home/End, word moves,
//! Page Up/Down). Selection and marked ranges are UTF-8 byte offsets internally; the
//! platform-facing handler converts UTF-16 ranges at its boundary.

use std::{collections::HashMap, ops::Range, rc::Rc, sync::Arc, time::Duration};

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, DispatchPhase, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    FontStyle, FontWeight, GlobalElementId, Hitbox, Hsla, HitboxBehavior, InspectorElementId, IntoElement, KeyBinding,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels,
    Point, Render, ScrollWheelEvent, SharedString, Size, StrikethroughStyle, Style, Task, TextAlign, TextRun,
    UTF16Selection, UnderlineStyle, Window, WrappedLine, actions, div, fill, point, prelude::*,
    px, relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::{markdown::{self, Edit, Mark, Mode, Projection}, theme::{self, ActiveTheme}};

actions!(
    editor,
    [
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteWordRight,
        Newline,
        ShiftNewline,
        Tab,
        BackTab,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        Home,
        End,
        SelectHome,
        SelectEnd,
        DocStart,
        DocEnd,
        SelectDocStart,
        SelectDocEnd,
        PageUp,
        PageDown,
        SelectPageUp,
        SelectPageDown,
        SelectAll,
        Undo,
        Redo,
        Copy,
        Cut,
        Paste,
        CopyMarkdown,
        PasteMarkdown,
        ToggleBold,
        ToggleItalic,
    ]
);

pub const KEY_CONTEXT: &str = "Editor";

pub fn key_bindings() -> Vec<KeyBinding> {
    let ctx = Some(KEY_CONTEXT);
    vec![
        KeyBinding::new("backspace", Backspace, ctx),
        KeyBinding::new("shift-backspace", Backspace, ctx),
        KeyBinding::new("delete", Delete, ctx),
        KeyBinding::new("ctrl-backspace", DeleteWordLeft, ctx),
        KeyBinding::new("ctrl-delete", DeleteWordRight, ctx),
        KeyBinding::new("enter", Newline, ctx),
        KeyBinding::new("shift-enter", ShiftNewline, ctx),
        KeyBinding::new("tab", Tab, ctx),
        KeyBinding::new("shift-tab", BackTab, ctx),
        KeyBinding::new("left", Left, ctx),
        KeyBinding::new("right", Right, ctx),
        KeyBinding::new("up", Up, ctx),
        KeyBinding::new("down", Down, ctx),
        KeyBinding::new("shift-left", SelectLeft, ctx),
        KeyBinding::new("shift-right", SelectRight, ctx),
        KeyBinding::new("shift-up", SelectUp, ctx),
        KeyBinding::new("shift-down", SelectDown, ctx),
        KeyBinding::new("ctrl-left", WordLeft, ctx),
        KeyBinding::new("ctrl-right", WordRight, ctx),
        KeyBinding::new("ctrl-shift-left", SelectWordLeft, ctx),
        KeyBinding::new("ctrl-shift-right", SelectWordRight, ctx),
        KeyBinding::new("home", Home, ctx),
        KeyBinding::new("end", End, ctx),
        KeyBinding::new("shift-home", SelectHome, ctx),
        KeyBinding::new("shift-end", SelectEnd, ctx),
        KeyBinding::new("ctrl-home", DocStart, ctx),
        KeyBinding::new("ctrl-end", DocEnd, ctx),
        KeyBinding::new("ctrl-shift-home", SelectDocStart, ctx),
        KeyBinding::new("ctrl-shift-end", SelectDocEnd, ctx),
        KeyBinding::new("pageup", PageUp, ctx),
        KeyBinding::new("pagedown", PageDown, ctx),
        KeyBinding::new("shift-pageup", SelectPageUp, ctx),
        KeyBinding::new("shift-pagedown", SelectPageDown, ctx),
        KeyBinding::new("ctrl-a", SelectAll, ctx),
        KeyBinding::new("ctrl-z", Undo, ctx),
        KeyBinding::new("ctrl-y", Redo, ctx),
        KeyBinding::new("ctrl-shift-z", Redo, ctx),
        KeyBinding::new("ctrl-c", Copy, ctx),
        KeyBinding::new("ctrl-insert", Copy, ctx),
        KeyBinding::new("ctrl-x", Cut, ctx),
        KeyBinding::new("shift-delete", Cut, ctx),
        KeyBinding::new("ctrl-v", Paste, ctx),
        KeyBinding::new("shift-insert", Paste, ctx),
        KeyBinding::new("ctrl-b", ToggleBold, Some("MarkdownEditor")),
        KeyBinding::new("ctrl-i", ToggleItalic, Some("MarkdownEditor")),
        KeyBinding::new("ctrl-shift-c", CopyMarkdown, Some("MarkdownEditor")),
        KeyBinding::new("ctrl-shift-v", PasteMarkdown, Some("MarkdownEditor")),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorEvent {
    /// The text changed.
    Changed,
    /// The caret or selection moved (the status bar's Ln/Col).
    CursorMoved,
    /// Enter (or Shift+Enter, `reverse`) in a single-line field.
    Submit { reverse: bool },
    /// Tab (or Shift+Tab) in a single-line field: move to the next or previous field.
    TabOut { reverse: bool },
    /// Ctrl+scroll wheel: zoom in (+1) or out (-1).
    Zoom(i32),
}

impl EventEmitter<EditorEvent> for Editor {}

#[derive(Clone)]
struct Snapshot {
    text: String,
    selection: Range<usize>,
}

/// One document's editing state. The app keeps one per note, so switching notes and
/// coming back keeps the caret, scroll position and undo history.
#[derive(Clone, Default)]
pub struct DocState {
    text: String,
    selection: Range<usize>,
    reversed: bool,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    scroll_x: Pixels,
    scroll_y: Pixels,
}

impl DocState {
    pub fn new(text: impl Into<String>) -> Self {
        DocState { text: text.into(), ..Default::default() }
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

const UNDO_LIMIT: usize = 500;
const CARET_WIDTH: Pixels = px(1.5);
const BLINK: Duration = Duration::from_millis(530);

pub struct Editor {
    focus: FocusHandle,
    doc: DocState,
    marked: Option<Range<usize>>,
    /// Consecutive typed characters share one undo step.
    coalesce: bool,
    /// The x position Up/Down aim for, kept across short lines.
    goal_x: Option<Pixels>,
    /// Scroll the caret into view at the next layout.
    autoscroll: bool,
    /// A mouse drag selection: the byte range it started on (a word or line for double and
    /// triple clicks).
    drag: Option<Range<usize>>,
    layout: Option<Rc<Layout>>,
    caret_on: bool,
    blink_epoch: usize,
    _blink: Option<Task<()>>,
    placeholder: SharedString,
    /// A one-line input (find field, Go To field): Enter submits, newlines become spaces.
    single_line: bool,
    wrap: bool,
    font_family: SharedString,
    font_size: Pixels,
    padding: Point<Pixels>,
    /// Ranges painted behind the text (search matches).
    highlights: Vec<Range<usize>>,
    markdown: Option<Mode>,
    projection: Option<Rc<Projection>>,
    pending: Vec<Mark>,
    pending_off: Option<Mark>,
    read_only: bool,
    attach_root: Option<std::path::PathBuf>,
    images: HashMap<String, Option<Arc<gpui::RenderImage>>>,
    scroll_anchor: Option<usize>,
    large_rows: Option<Rc<Vec<Range<usize>>>>,
}

impl Editor {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Editor {
            focus: cx.focus_handle(),
            doc: DocState::default(),
            marked: None,
            coalesce: false,
            goal_x: None,
            autoscroll: false,
            drag: None,
            layout: None,
            caret_on: true,
            blink_epoch: 0,
            _blink: None,
            placeholder: "Start typing…".into(),
            single_line: false,
            wrap: true,
            font_family: theme::SANS.into(),
            font_size: px(14.),
            padding: point(px(18.), px(14.)),
            highlights: Vec::new(),
            markdown: None,
            projection: None,
            pending: Vec::new(),
            pending_off: None,
            read_only: false,
            attach_root: None,
            images: HashMap::new(),
            scroll_anchor: None,
            large_rows: None,
        }
    }

    /// A one-line input field in the chrome's style.
    pub fn single_line(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Editor {
            single_line: true,
            wrap: false,
            placeholder: placeholder.into(),
            padding: point(px(8.), px(0.)),
            ..Editor::new(cx)
        }
    }

    pub fn set_wrap(&mut self, wrap: bool, cx: &mut Context<Self>) {
        if self.wrap != wrap && !self.single_line {
            self.wrap = wrap;
            self.doc.scroll_x = px(0.);
            self.autoscroll = true;
            cx.notify();
        }
    }

    pub fn set_font(&mut self, family: impl Into<SharedString>, size: Pixels, cx: &mut Context<Self>) {
        self.font_family = family.into();
        self.font_size = size;
        self.autoscroll = true;
        cx.notify();
    }

    pub fn set_highlights(&mut self, ranges: Vec<Range<usize>>, cx: &mut Context<Self>) {
        if self.highlights != ranges {
            self.highlights = ranges;
            cx.notify();
        }
    }

    pub(crate) fn configure_note(&mut self, mode: Option<Mode>, read_only: bool, attachments: Option<std::path::PathBuf>, cx: &mut Context<Self>) {
        self.read_only = read_only;
        if self.attach_root != attachments {
            self.images.clear();
            self.attach_root = attachments;
        }
        self.set_mode(mode, cx);
        self.refresh_projection();
        self.refresh_images(cx);
    }

    pub(crate) fn mode(&self) -> Option<Mode> {
        self.markdown.map(|mode| if self.doc.text.len() > markdown::VISUAL_LIMIT { Mode::Source } else { mode })
    }

    pub(crate) fn is_large_markdown(&self) -> bool {
        self.markdown.is_some() && self.doc.text.len() > markdown::VISUAL_LIMIT
    }

    pub(crate) fn read_only(&self) -> bool { self.read_only }

    pub(crate) fn set_mode(&mut self, mode: Option<Mode>, cx: &mut Context<Self>) {
        if self.markdown == mode { return; }
        self.finish_composition(cx);
        self.scroll_anchor = self.layout.as_ref().map(|l| l.byte_for(point(px(0.), self.doc.scroll_y)));
        self.layout = None;
        self.markdown = mode;
        self.pending.clear();
        self.pending_off = None;
        self.coalesce = false;
        self.refresh_projection();
        self.refresh_images(cx);
        cx.notify();
    }

    fn refresh_projection(&mut self) {
        self.projection = (self.markdown.is_some() && self.doc.text.len() <= markdown::VISUAL_LIMIT)
            .then(|| Rc::new(Projection::parse(&self.doc.text, self.marked.clone())));
        self.large_rows = (self.doc.text.len() > markdown::VISUAL_LIMIT).then(|| {
            let text = &self.doc.text;
            let mut rows = Vec::new();
            for mut line in markdown::hard_lines(text) {
                while line.len() > 1024 {
                    let split = text.floor_char_boundary(line.start + 1024);
                    rows.push(line.start..split);
                    line.start = split;
                }
                rows.push(line);
            }
            Rc::new(rows)
        });
    }

    pub(crate) fn reload_images(&mut self, cx: &mut Context<Self>) {
        self.images.retain(|_, image| image.is_some());
        self.refresh_images(cx);
    }

    fn refresh_images(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.attach_root.clone() else { return; };
        let Some(project) = self.visual() else { return; };
        let paths: Vec<_> = project.targets.iter().filter(|t| t.image && crate::markdown_assets::relative(&t.destination).is_some())
            .take(24).map(|t| t.destination.clone()).collect();
        self.images.retain(|name, _| paths.contains(name));
        for name in paths {
            if self.images.contains_key(&name) { continue; }
            self.images.insert(name.clone(), None);
            let root = root.clone();
            cx.spawn(async move |this, cx| {
                let (asset_root, path) = (root.clone(), name.clone());
                let result = cx.background_spawn(async move { crate::markdown_assets::load(&asset_root, &path).ok() }).await;
                let _ = this.update(cx, |e, cx| {
                    if e.attach_root.as_ref() == Some(&root) && let Some(image) = e.images.get_mut(&name) { *image = result; cx.notify(); }
                });
            }).detach();
        }
    }

    pub(crate) fn projection(&self) -> Option<&Projection> { self.projection.as_deref() }

    fn visual(&self) -> Option<&Projection> {
        if self.mode() == Some(Mode::Visual) { self.projection() } else { None }
    }

    pub(crate) fn selected_plain(&self) -> String {
        let r = self.selection();
        self.visual().map_or_else(|| self.selected_text().to_owned(), |p| p.display[p.view_at(r.start)..p.view_at(r.end)].to_owned())
    }

    pub(crate) fn apply_edit(&mut self, edit: Edit, cx: &mut Context<Self>) {
        if self.read_only || self.doc.text.get(edit.range.clone()).is_none_or(|old| old == edit.text) { return; }
        self.finish_composition(cx);
        self.push_undo();
        self.doc.text.replace_range(edit.range, &edit.text);
        let start = self.doc.text.floor_char_boundary(edit.selection.start.min(self.doc.text.len()));
        let end = self.doc.text.floor_char_boundary(edit.selection.end.min(self.doc.text.len()));
        self.doc.selection = start.min(end)..end;
        self.doc.reversed = false;
        self.pending.clear();
        self.pending_off = None;
        self.coalesce = false;
        self.after_edit(cx);
    }

    pub(crate) fn mark_active(&self, mark: Mark) -> bool {
        self.pending_off != Some(mark) && (self.pending.contains(&mark) || self.projection().and_then(|p| p.mark_covering(mark, &self.selection())).is_some())
    }

    pub(crate) fn mark_mixed(&self, mark: Mark) -> bool {
        let sel = self.selection();
        !sel.is_empty() && !self.mark_active(mark) && self.projection().is_some_and(|p| p.marks.iter().any(|(m, _, content)|
            *m == mark && content.start < sel.end && sel.start < content.end))
    }

    pub(crate) fn format_mark(&mut self, mark: Mark, cx: &mut Context<Self>) {
        if self.read_only || self.markdown.is_none() || self.is_large_markdown() { return; }
        self.finish_composition(cx);
        let sel = self.selection();
        if sel.is_empty() {
            if self.pending_off == Some(mark) {
                self.pending_off = None;
            } else if self.projection().and_then(|p| p.mark_covering(mark, &sel)).is_some() {
                self.pending.retain(|m| *m != mark);
                self.pending_off = Some(mark);
            } else if self.pending.contains(&mark) {
                self.pending.retain(|m| *m != mark);
            } else {
                self.pending.push(mark);
            }
            cx.emit(EditorEvent::CursorMoved);
            cx.notify();
            return;
        }
        if let Some(edit) = self.projection().and_then(|p| markdown::inline(self.text(), p, mark, sel.clone())) {
            self.apply_edit(edit, cx);
        }
    }

    fn toggle_bold(&mut self, _: &ToggleBold, _: &mut Window, cx: &mut Context<Self>) { self.format_mark(Mark::Bold, cx); }
    fn toggle_italic(&mut self, _: &ToggleItalic, _: &mut Window, cx: &mut Context<Self>) { self.format_mark(Mark::Italic, cx); }

    pub fn selection(&self) -> Range<usize> {
        self.doc.selection.clone()
    }

    pub fn selected_text(&self) -> &str {
        &self.doc.text[self.doc.selection.clone()]
    }

    /// Select `range` and scroll it into view (the caret goes to its end).
    pub fn select_range(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        let len = self.doc.text.len();
        self.doc.selection = range.start.min(len)..range.end.min(len);
        self.doc.reversed = false;
        self.goal_x = None;
        self.after_move(cx);
    }

    /// Replace `range` with `text` as one undo step, leaving the caret after it.
    pub fn replace_range(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        self.replace(range, text, false, cx);
    }

    /// Replace the whole text as one undo step (Replace All).
    pub fn replace_all_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let caret = self.cursor().min(text.len());
        let mut caret = caret;
        while !text.is_char_boundary(caret) {
            caret -= 1;
        }
        self.replace(0..self.doc.text.len(), text, false, cx);
        self.doc.selection = caret..caret;
    }

    /// Set a field's text, without undo history, and select all of it.
    pub fn set_field_text(&mut self, text: &str, cx: &mut Context<Self>) {
        let text = text.replace(['\n', '\r'], " ");
        self.doc = DocState { selection: 0..text.len(), text, ..Default::default() };
        self.marked = None;
        self.autoscroll = true;
        cx.emit(EditorEvent::Changed);
        cx.notify();
    }

    pub fn line_count(&self) -> usize {
        markdown::hard_lines(self.text()).count()
    }

    /// Put the caret at the start of 1-based `line`. Returns false if there is no such line.
    pub fn go_to_line(&mut self, line: usize, cx: &mut Context<Self>) -> bool {
        let Some(start) = line.checked_sub(1).and_then(|i| markdown::hard_lines(self.text()).nth(i)).map(|r| r.start) else { return false; };
        self.goal_x = None;
        self.move_to(start, cx);
        true
    }

    pub fn text(&self) -> &str {
        &self.doc.text
    }

    /// Swap in another document, returning the current one.
    pub fn swap_doc(&mut self, doc: DocState, cx: &mut Context<Self>) -> DocState {
        let old = std::mem::replace(&mut self.doc, doc);
        self.marked = None;
        self.coalesce = false;
        self.goal_x = None;
        self.drag = None;
        self.layout = None;
        self.scroll_anchor = None;
        self.pending.clear();
        self.pending_off = None;
        self.refresh_projection();
        self.autoscroll = false;
        cx.emit(EditorEvent::CursorMoved);
        cx.notify();
        old
    }

    /// A copy of the current document's state, for stashing.
    pub fn doc(&self) -> &DocState {
        &self.doc
    }

    /// Insert text at the caret, replacing the selection (Edit → Time/Date uses this).
    pub fn insert(&mut self, text: &str, cx: &mut Context<Self>) {
        self.input(self.doc.selection.clone(), text, false, cx);
    }

    pub fn can_undo(&self) -> bool {
        !self.doc.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.doc.redo.is_empty()
    }

    pub fn has_selection(&self) -> bool {
        !self.doc.selection.is_empty()
    }

    /// 1-based line and column of the caret, counted in logical lines and characters.
    pub fn line_col(&self) -> (usize, usize) {
        let cursor = self.cursor();
        let mut rows = markdown::hard_lines(self.text());
        let mut n = 1;
        while let Some(row) = rows.next() {
            if cursor <= row.end || self.text()[row.end..].starts_with("\r\n") && cursor == row.end + 1 {
                return (n, self.text()[row.start..cursor.min(row.end)].chars().count() + 1);
            }
            n += 1;
        }
        (n, 1)
    }

    fn cursor(&self) -> usize {
        if self.doc.reversed { self.doc.selection.start } else { self.doc.selection.end }
    }

    fn anchor(&self) -> usize {
        if self.doc.reversed { self.doc.selection.end } else { self.doc.selection.start }
    }

    // --- Editing -------------------------------------------------------------------------

    fn push_undo(&mut self) {
        self.doc.undo.push(Snapshot {
            text: self.doc.text.clone(),
            selection: self.doc.selection.clone(),
        });
        if self.doc.undo.len() > UNDO_LIMIT {
            self.doc.undo.remove(0);
        }
        while self.doc.undo.len() > 1 && self.doc.undo.iter().map(|s| s.text.len()).sum::<usize>() > 48 * 1024 * 1024 {
            self.doc.undo.remove(0);
        }
        self.doc.redo.clear();
    }

    /// Replace `range` with `text` and put the caret after it. `typing` coalesces undo steps.
    fn replace(&mut self, range: Range<usize>, text: &str, typing: bool, cx: &mut Context<Self>) {
        if self.read_only || self.doc.text.get(range.clone()).is_none_or(|old| old == text) {
            return;
        }
        if !(typing && self.coalesce && range.is_empty()) {
            self.push_undo();
        }
        self.doc.text.replace_range(range.clone(), text);
        let caret = range.start + text.len();
        self.doc.selection = caret..caret;
        self.doc.reversed = false;
        self.marked = None;
        // A space or newline ends a typing run, so undo goes word by word.
        self.coalesce = typing && range.is_empty() && !text.contains(char::is_whitespace);
        self.after_edit(cx);
    }

    fn after_edit(&mut self, cx: &mut Context<Self>) {
        self.refresh_projection();
        if self.marked.is_none() { self.refresh_images(cx); }
        self.goal_x = None;
        self.scroll_anchor = None;
        self.autoscroll = true;
        self.reset_blink(cx);
        if self.marked.is_none() { cx.emit(EditorEvent::Changed); }
        cx.emit(EditorEvent::CursorMoved);
        cx.notify();
    }

    pub(crate) fn finish_composition(&mut self, cx: &mut Context<Self>) {
        if self.marked.take().is_some() {
            self.refresh_projection();
            cx.emit(EditorEvent::Changed);
            cx.notify();
        }
    }

    fn input(&mut self, mut range: Range<usize>, text: &str, typing: bool, cx: &mut Context<Self>) {
        if self.read_only { return; }
        let mut text = text.to_owned();
        if let Some(p) = self.visual() && !text.is_empty() {
            if range.is_empty() {
                let at = p.insertion_at(range.start);
                range = at..at;
            }
            let line = markdown::hard_line(self.text(), range.start);
            let before = &self.text()[line.start..range.start];
            let in_code = self.projection().is_some_and(|p| p.segments.iter().any(|s| s.style.code && s.source.start <= range.start && range.start <= s.source.end));
            if typing && text == " " && range.is_empty() {
                let shortcut = match before {
                    "\\-" | "\\+" | "\\*" | "\\>" => Some(before[1..].to_owned()),
                    s if (1..=6).contains(&s.len().div_ceil(2)) && !s.is_empty() && s.strip_prefix("\\#").is_some() && s.replace("\\#", "").is_empty() => Some(s.replace('\\', "")),
                    s if s.ends_with("\\.") && !s[..s.len()-2].is_empty() && s[..s.len()-2].bytes().all(|c| c.is_ascii_digit()) => Some(s.replace('\\', "")),
                    _ => None,
                };
                if let Some(marker) = shortcut {
                    self.replace(line.start..range.end, &format!("{marker} "), false, cx);
                    return;
                }
            }
            if !in_code || self.pending_off == Some(Mark::Code) { text = markdown::escape(&text); }
            if self.pending_off.is_none() && range.is_empty() && text.chars().all(char::is_whitespace)
                && let Some(p) = self.projection()
            {
                // A trailing blank would invalidate emphasis. Leave the mark before inserting it.
                let after = p.marks.iter().filter(|(_, _, inner)| inner.end == range.start).map(|(_, full, _)| full.end).max();
                if let Some(at) = after { range = at..at; }
            }
        }
        if range.is_empty() && !text.is_empty() && let Some(mark) = self.pending_off
            && let Some((_, full, inner)) = self.projection().and_then(|p| p.mark_covering(mark, &range))
        {
            let mut edit = markdown::split_mark(self.text(), full, inner, &range, &text);
            edit.selection.start = edit.selection.end;
            self.apply_edit(edit, cx);
            return;
        }
        let new_marks: Vec<_> = self.pending.iter().filter(|&&m| self.projection().is_none_or(|p| p.mark_covering(m, &range).is_none())).copied().collect();
        if !new_marks.is_empty() && !text.trim().is_empty() && !text.contains(['\n', '\r']) {
            let mut open = String::new();
            let mut close = String::new();
            for mark in &new_marks {
                open.push_str(mark.delimiter());
                close.insert_str(0, mark.delimiter());
            }
            let caret = range.start + open.len() + text.len();
            let pending = self.pending.clone();
            self.apply_edit(Edit { range, text: format!("{open}{text}{close}"), selection: caret..caret }, cx);
            self.pending = pending;
        } else {
            if !range.is_empty() && self.visual().is_some() {
                self.replace_visual_selection(range, &text, cx);
            } else { self.replace(range, &text, typing, cx); }
        }
    }

    fn move_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        self.doc.selection = offset..offset;
        self.doc.reversed = false;
        self.after_move(cx);
    }

    fn select_to(&mut self, offset: usize, cx: &mut Context<Self>) {
        let anchor = self.anchor();
        self.doc.reversed = offset < anchor;
        self.doc.selection = anchor.min(offset)..anchor.max(offset);
        self.after_move(cx);
    }

    fn after_move(&mut self, cx: &mut Context<Self>) {
        self.finish_composition(cx);
        self.pending.clear();
        self.pending_off = None;
        self.coalesce = false;
        self.scroll_anchor = None;
        self.autoscroll = true;
        self.reset_blink(cx);
        cx.emit(EditorEvent::CursorMoved);
        cx.notify();
    }

    fn prev_grapheme(&self, offset: usize) -> usize {
        if let Some(p) = self.visual() { return p.grapheme(offset, false); }
        self.doc.text[..offset].grapheme_indices(true).next_back().map_or(0, |(i, _)| i)
    }

    fn next_grapheme(&self, offset: usize) -> usize {
        if let Some(p) = self.visual() { return p.grapheme(offset, true); }
        self.doc.text[offset..]
            .grapheme_indices(true)
            .nth(1)
            .map_or(self.doc.text.len(), |(i, _)| offset + i)
    }

    fn prev_word(&self, offset: usize) -> usize {
        let visual = self.visual();
        let before = visual.map_or(&self.doc.text[..offset], |p| &p.display[..p.view_at(offset)]);
        let mut start = 0;
        for (i, word) in before.split_word_bound_indices() {
            if !word.trim().is_empty() {
                start = i;
            }
        }
        visual.map_or(start, |p| p.source_at(start, true))
    }

    fn next_word(&self, offset: usize) -> usize {
        let visual = self.visual();
        let start = visual.map_or(offset, |p| p.view_at(offset));
        let after = visual.map_or(&self.doc.text[offset..], |p| &p.display[start..]);
        for (i, word) in after.split_word_bound_indices() {
            if !word.trim().is_empty() {
                return visual.map_or(offset + i + word.len(), |p| p.source_at(start + i + word.len(), false));
            }
        }
        self.doc.text.len()
    }

    fn word_at(&self, offset: usize) -> Range<usize> {
        let visual = self.visual();
        let text = visual.map_or(self.doc.text.as_str(), |p| p.display.as_str());
        let at = visual.map_or(offset, |p| p.view_at(offset));
        for (i, word) in text.split_word_bound_indices() {
            if at < i + word.len() || i + word.len() == text.len() {
                return visual.map_or(i..i + word.len(), |p| p.source_range(i..i + word.len()));
            }
        }
        offset..offset
    }

    fn line_range_at(&self, offset: usize) -> Range<usize> {
        let mut line = markdown::hard_line(self.text(), offset);
        line.end += if self.text()[line.end..].starts_with("\r\n") { 2 } else if line.end < self.text().len() { 1 } else { 0 };
        line
    }

    fn line_start(&self, offset: usize) -> usize {
        if let Some(p) = self.visual() {
            return p.source_at(markdown::hard_line(&p.display, p.view_at(offset)).start, true);
        }
        markdown::hard_line(self.text(), offset).start
    }

    fn line_end(&self, offset: usize) -> usize {
        if let Some(p) = self.visual() {
            return p.source_at(markdown::hard_line(&p.display, p.view_at(offset)).end, false);
        }
        markdown::hard_line(self.text(), offset).end
    }

    /// The offset `rows` visual rows above (negative) or below the caret, keeping `goal_x`.
    fn vertical(&mut self, rows: f32) -> usize {
        let cursor = self.cursor();
        let Some(layout) = self.layout.clone().filter(|l| l.text_len == self.doc.text.len()) else {
            return cursor;
        };
        let pos = layout.point_for(cursor);
        let x = *self.goal_x.get_or_insert(pos.x);
        let row = layout.row_height_at(cursor);
        let y = if rows == 1. {
            pos.y + row + px(1.)
        } else if rows == -1. {
            pos.y - px(1.)
        } else { pos.y + layout.line_height * rows + row / 2. };
        if y < px(0.) {
            return 0;
        }
        if y >= layout.content_height {
            return self.doc.text.len();
        }
        layout.byte_for(point(x, y))
    }

    fn page_rows(&self) -> f32 {
        self.layout.as_ref().map_or(20., |l| {
            ((l.bounds.size.height - l.padding.y * 2.) / l.line_height).floor().max(1.)
        })
    }

    // --- Actions -------------------------------------------------------------------------

    fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        let sel = self.doc.selection.clone();
        if sel.is_empty() && let Some(p) = self.visual() {
            let v = p.view_at(sel.start);
            let from = p.display[..v].grapheme_indices(true).next_back().map_or(v, |(i, _)| i);
            self.delete_visual(from..v, cx);
            return;
        }
        if !sel.is_empty() && self.visual().is_some() { self.replace_visual_selection(sel, "", cx); return; }
        let range = if sel.is_empty() { self.prev_grapheme(sel.start)..sel.start } else { sel };
        self.replace(range, "", false, cx);
    }

    fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        let sel = self.doc.selection.clone();
        if sel.is_empty() && let Some(p) = self.visual() {
            let v = p.view_at(sel.start);
            let to = p.display[v..].grapheme_indices(true).nth(1).map_or(p.display.len(), |(i, _)| v + i);
            self.delete_visual(v..to, cx);
            return;
        }
        if !sel.is_empty() && self.visual().is_some() { self.replace_visual_selection(sel, "", cx); return; }
        let range = if sel.is_empty() { sel.start..self.next_grapheme(sel.start) } else { sel };
        if self.visual().is_some() { self.replace_visual_selection(range, "", cx); } else { self.replace(range, "", false, cx); }
    }

    fn delete_word_left(&mut self, _: &DeleteWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        let sel = self.doc.selection.clone();
        let range = if sel.is_empty() { self.prev_word(sel.start)..sel.start } else { sel };
        if self.visual().is_some() { self.replace_visual_selection(range, "", cx); } else { self.replace(range, "", false, cx); }
    }

    fn delete_word_right(&mut self, _: &DeleteWordRight, _: &mut Window, cx: &mut Context<Self>) {
        let sel = self.doc.selection.clone();
        let range = if sel.is_empty() { sel.start..self.next_word(sel.start) } else { sel };
        if self.visual().is_some() { self.replace_visual_selection(range, "", cx); } else { self.replace(range, "", false, cx); }
    }

    fn newline(&mut self, _: &Newline, _: &mut Window, cx: &mut Context<Self>) {
        if self.single_line {
            cx.emit(EditorEvent::Submit { reverse: false });
            return;
        }
        let sel = self.selection();
        if let Some(p) = self.visual() {
            let eol = markdown::hard_line(self.text(), sel.end).end;
            let cursor = if p.view_at(eol) == p.view_at(sel.end) { eol } else { sel.end };
            if sel.is_empty() && let Some(edit) = markdown::list_newline(self.text(), cursor) {
                self.apply_edit(edit, cx);
                return;
            }
            let nl = markdown::newline_for(self.text());
            let in_code = p.segments.iter().any(|s| s.source.contains(&sel.end.saturating_sub(1)) && s.style.code && s.style.wide);
            let text = if in_code { nl.to_owned() } else { nl.repeat(2) };
            let range = if sel.is_empty() { cursor..cursor } else { sel };
            self.replace(range, &text, false, cx);
            return;
        }
        let nl = if self.markdown.is_some() { markdown::newline_for(self.text()) } else { "\n" };
        self.replace(sel, nl, true, cx);
    }

    fn shift_newline(&mut self, _: &ShiftNewline, _: &mut Window, cx: &mut Context<Self>) {
        if self.single_line {
            cx.emit(EditorEvent::Submit { reverse: true });
            return;
        }
        let nl = if self.markdown.is_some() { markdown::newline_for(self.text()) } else { "\n" };
        let text = if self.visual().is_some() { format!("  {nl}") } else { nl.into() };
        self.replace(self.doc.selection.clone(), &text, true, cx);
    }

    fn tab(&mut self, _: &Tab, _: &mut Window, cx: &mut Context<Self>) {
        if self.single_line {
            cx.emit(EditorEvent::TabOut { reverse: false });
            return;
        }
        if self.visual().is_some() {
            if self.table_next(false, cx) { return; }
            if let Some(edit) = markdown::indent_list(self.text(), self.selection(), false) {
                self.apply_edit(edit, cx);
                return;
            }
            cx.emit(EditorEvent::TabOut { reverse: false });
            return;
        }
        self.replace(self.doc.selection.clone(), "\t", true, cx);
    }

    fn back_tab(&mut self, _: &BackTab, _: &mut Window, cx: &mut Context<Self>) {
        if self.single_line {
            cx.emit(EditorEvent::TabOut { reverse: true });
        } else if self.visual().is_some() {
            if self.table_next(true, cx) { return; }
            if let Some(edit) = markdown::indent_list(self.text(), self.selection(), true) {
                self.apply_edit(edit, cx);
                return;
            }
            cx.emit(EditorEvent::TabOut { reverse: true });
        }
    }

    fn table_next(&mut self, reverse: bool, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.projection() else { return false; };
        let cursor = self.cursor();
        let Some(table) = p.tables.iter().find(|t| t.range.contains(&cursor)) else { return false; };
        let mut cells = table.rows.iter().flatten();
        let cell = if reverse { cells.rfind(|c| c.end < cursor || c.start < cursor && !c.contains(&cursor)) }
            else { cells.find(|c| c.start > cursor) };
        if let Some(cell) = cell {
            let raw = &self.doc.text[cell.clone()];
            let begin = cell.start + raw.len() - raw.trim_start().len();
            self.select_range(begin..begin, cx);
            return true;
        }
        false
    }

    fn delete_visual(&mut self, view: Range<usize>, cx: &mut Context<Self>) {
        let Some(p) = self.visual() else { return; };
        self.replace_visual_selection(p.source_range(view), "", cx);
    }

    fn replace_visual_selection(&mut self, range: Range<usize>, text: &str, cx: &mut Context<Self>) {
        if range.is_empty() { return; }
        if let Some(edit) = self.visual().map(|p| markdown::replace_visual(self.text(), p, range, text)) {
            self.apply_edit(edit, cx);
        }
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        let sel = self.doc.selection.clone();
        let to = if sel.is_empty() { self.prev_grapheme(sel.start) } else { sel.start };
        self.goal_x = None;
        self.move_to(to, cx);
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        let sel = self.doc.selection.clone();
        let to = if sel.is_empty() { self.next_grapheme(sel.end) } else { sel.end };
        self.goal_x = None;
        self.move_to(to, cx);
    }

    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        let to = self.vertical(-1.);
        self.move_to(to, cx);
    }

    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        let to = self.vertical(1.);
        self.move_to(to, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.select_to(self.prev_grapheme(self.cursor()), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.select_to(self.next_grapheme(self.cursor()), cx);
    }

    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        let to = self.vertical(-1.);
        self.select_to(to, cx);
    }

    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        let to = self.vertical(1.);
        self.select_to(to, cx);
    }

    fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.move_to(self.prev_word(self.cursor()), cx);
    }

    fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.move_to(self.next_word(self.cursor()), cx);
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.select_to(self.prev_word(self.cursor()), cx);
    }

    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.select_to(self.next_word(self.cursor()), cx);
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.move_to(self.line_start(self.cursor()), cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.move_to(self.line_end(self.cursor()), cx);
    }

    fn select_home(&mut self, _: &SelectHome, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.select_to(self.line_start(self.cursor()), cx);
    }

    fn select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.select_to(self.line_end(self.cursor()), cx);
    }

    fn doc_start(&mut self, _: &DocStart, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.move_to(0, cx);
    }

    fn doc_end(&mut self, _: &DocEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.move_to(self.doc.text.len(), cx);
    }

    fn select_doc_start(&mut self, _: &SelectDocStart, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.select_to(0, cx);
    }

    fn select_doc_end(&mut self, _: &SelectDocEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.goal_x = None;
        self.select_to(self.doc.text.len(), cx);
    }

    fn page_up(&mut self, _: &PageUp, _: &mut Window, cx: &mut Context<Self>) {
        let to = self.vertical(-self.page_rows());
        self.move_to(to, cx);
    }

    fn page_down(&mut self, _: &PageDown, _: &mut Window, cx: &mut Context<Self>) {
        let to = self.vertical(self.page_rows());
        self.move_to(to, cx);
    }

    fn select_page_up(&mut self, _: &SelectPageUp, _: &mut Window, cx: &mut Context<Self>) {
        let to = self.vertical(-self.page_rows());
        self.select_to(to, cx);
    }

    fn select_page_down(&mut self, _: &SelectPageDown, _: &mut Window, cx: &mut Context<Self>) {
        let to = self.vertical(self.page_rows());
        self.select_to(to, cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.finish_composition(cx);
        self.doc.selection = 0..self.doc.text.len();
        self.doc.reversed = false;
        self.marked = None;
        self.coalesce = false;
        self.pending.clear();
        self.pending_off = None;
        cx.emit(EditorEvent::CursorMoved);
        cx.notify();
    }

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        if self.read_only { return; }
        let Some(snapshot) = self.doc.undo.pop() else { return };
        self.doc.redo.push(Snapshot {
            text: std::mem::take(&mut self.doc.text),
            selection: self.doc.selection.clone(),
        });
        self.restore(snapshot, cx);
    }

    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        if self.read_only { return; }
        let Some(snapshot) = self.doc.redo.pop() else { return };
        self.doc.undo.push(Snapshot {
            text: std::mem::take(&mut self.doc.text),
            selection: self.doc.selection.clone(),
        });
        self.restore(snapshot, cx);
    }

    fn restore(&mut self, snapshot: Snapshot, cx: &mut Context<Self>) {
        self.doc.text = snapshot.text;
        let len = self.doc.text.len();
        self.doc.selection = snapshot.selection.start.min(len)..snapshot.selection.end.min(len);
        self.doc.reversed = false;
        self.marked = None;
        self.coalesce = false;
        self.pending.clear();
        self.pending_off = None;
        self.after_edit(cx);
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        let sel = self.doc.selection.clone();
        if !sel.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.selected_plain()));
        }
    }

    fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        let sel = self.doc.selection.clone();
        if !sel.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.selected_plain()));
            if self.visual().is_some() { self.replace_visual_selection(sel, "", cx); } else { self.replace(sel, "", false, cx); }
        }
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let mut text = text.replace("\r\n", "\n").replace('\r', "\n");
            if self.single_line {
                text = text.replace('\n', " ");
            }
            if self.markdown.is_some() && markdown::newline_for(self.text()) != "\n" {
                text = text.replace('\n', markdown::newline_for(self.text()));
            }
            self.input(self.doc.selection.clone(), &text, false, cx);
        }
    }

    fn copy_markdown(&mut self, _: &CopyMarkdown, _: &mut Window, cx: &mut Context<Self>) {
        if !self.has_selection() { return; }
        let mut source = self.selection();
        if let Some(p) = self.visual() {
            let display = p.view_at(source.start)..p.view_at(source.end);
            for (_, full, inner) in &p.marks {
                if display.start <= p.view_at(inner.start) && p.view_at(inner.end) <= display.end {
                    source.start = source.start.min(full.start);
                    source.end = source.end.max(full.end);
                }
            }
        }
        cx.write_to_clipboard(ClipboardItem::new_string(self.doc.text[source].to_owned()));
    }

    fn paste_markdown(&mut self, _: &PasteMarkdown, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) { self.replace(self.selection(), &text, false, cx); }
    }

    // --- Mouse ---------------------------------------------------------------------------

    fn byte_at_window_point(&self, position: Point<Pixels>) -> Option<usize> {
        let layout = self.layout.as_ref()?;
        Some(layout.byte_for(layout.to_content(position)).min(self.doc.text.len()))
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let Some(byte) = self.byte_at_window_point(event.position) else { return };
        if let Some(p) = self.visual() {
            if event.modifiers.control && let Some(target) = p.targets.iter().find(|t| t.range.contains(&byte) && !t.image) && markdown::safe_link(&target.destination) {
                cx.open_url(&target.destination);
                return;
            }
            if !self.read_only
                && let Some(view) = self.layout.as_ref().map(|l| l.view_byte_for(l.to_content(event.position)))
                && let Some(task) = p.segments.iter().find(|s| s.display.contains(&view) && p.tasks.contains(&s.source))
            {
                let r = task.source.clone();
                let old = &self.text()[r.clone()];
                if let Some(i) = old.find([' ', 'x', 'X']) {
                    self.replace(r.start + i..r.start + i + 1, if old.as_bytes()[i] == b' ' { "x" } else { " " }, false, cx);
                    return;
                }
            }
        }
        self.goal_x = None;
        let unit = match event.click_count {
            2 => self.word_at(byte),
            n if n >= 3 => self.line_range_at(byte),
            _ => byte..byte,
        };
        if event.modifiers.shift && event.click_count == 1 {
            self.select_to(byte, cx);
            self.drag = Some(self.anchor()..self.anchor());
        } else {
            self.doc.selection = unit.clone();
            self.doc.reversed = false;
            self.drag = Some(unit);
            self.after_move(cx);
        }
    }

    fn mouse_drag(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some(unit) = self.drag.clone() else { return };
        let Some(byte) = self.byte_at_window_point(event.position) else { return };
        if byte < unit.start {
            self.doc.selection = byte..unit.end;
            self.doc.reversed = true;
        } else {
            self.doc.selection = unit.start..byte.max(unit.end);
            self.doc.reversed = false;
        }
        self.after_move(cx);
    }

    fn scroll_by(&mut self, delta: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(layout) = self.layout.as_ref() else { return };
        let x = (self.doc.scroll_x - delta.x).clamp(px(0.), layout.max_scroll_x());
        let y = (self.doc.scroll_y - delta.y).clamp(px(0.), layout.max_scroll());
        if x != self.doc.scroll_x || y != self.doc.scroll_y {
            self.doc.scroll_x = x;
            self.doc.scroll_y = y;
            cx.notify();
        }
    }

    // --- Caret blink ---------------------------------------------------------------------

    fn reset_blink(&mut self, cx: &mut Context<Self>) {
        self.caret_on = true;
        self.blink_epoch += 1;
        let epoch = self.blink_epoch;
        self._blink = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(BLINK).await;
                let keep_going = this
                    .update(cx, |editor, cx| {
                        if editor.blink_epoch != epoch {
                            return false;
                        }
                        editor.caret_on = !editor.caret_on;
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
    }

    // --- Text measurement ----------------------------------------------------------------

    fn utf16_to_byte(&self, offset: usize) -> usize {
        let mut units = 0;
        for (byte, ch) in self.doc.text.char_indices() {
            if units >= offset {
                return byte;
            }
            units += ch.len_utf16();
        }
        self.doc.text.len()
    }

    fn byte_to_utf16(&self, offset: usize) -> usize {
        self.doc.text[..offset.min(self.doc.text.len())].encode_utf16().count()
    }

    fn range_to_bytes(&self, range: &Range<usize>) -> Range<usize> {
        self.utf16_to_byte(range.start)..self.utf16_to_byte(range.end)
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.byte_to_utf16(range.start)..self.byte_to_utf16(range.end)
    }
}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let bytes = self.range_to_bytes(&range);
        *adjusted = Some(self.range_to_utf16(&bytes));
        Some(self.doc.text[bytes].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.doc.selection),
            reversed: self.doc.reversed,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.finish_composition(cx);
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only { return; }
        let range = range
            .map(|r| self.range_to_bytes(&r))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.doc.selection.clone());
        if self.marked.is_some() {
            // Committing an IME composition: its undo step was recorded when it began.
            let text = if self.visual().is_some() { markdown::escape(text) } else { text.to_owned() };
            self.doc.text.replace_range(range.clone(), &text);
            let caret = range.start + text.len();
            self.doc.selection = caret..caret;
            self.doc.reversed = false;
            self.marked = None;
            self.coalesce = false;
            self.after_edit(cx);
        } else {
            self.input(range, text, true, cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only { return; }
        let range = range
            .map(|r| self.range_to_bytes(&r))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.doc.selection.clone());
        if self.marked.is_none() {
            self.push_undo();
        }
        self.doc.text.replace_range(range.clone(), text);
        let start = range.start;
        self.marked = (!text.is_empty()).then(|| start..start + text.len());
        let utf16_to_byte_in = |offset: usize| {
            let mut units = 0;
            for (byte, ch) in text.char_indices() {
                if units >= offset {
                    return byte;
                }
                units += ch.len_utf16();
            }
            text.len()
        };
        self.doc.selection = selected
            .map(|r| start + utf16_to_byte_in(r.start)..start + utf16_to_byte_in(r.end))
            .unwrap_or(start + text.len()..start + text.len());
        self.doc.reversed = false;
        self.coalesce = false;
        self.after_edit(cx);
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self.layout.as_ref()?;
        let bytes = self.range_to_bytes(&range);
        let start = layout.to_window(layout.point_for(bytes.start));
        let end = layout.to_window(layout.point_for(bytes.end));
        Some(Bounds::from_corners(
            point(start.x.min(end.x), start.y.min(end.y)),
            point(start.x.max(end.x) + px(1.), start.y.max(end.y) + layout.row_height_at(bytes.end)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        self.byte_at_window_point(position).map(|b| self.byte_to_utf16(b))
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.doc.text.encode_utf16().count())
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A field takes the theme's chrome font; the document takes the user's font.
        let t = *cx.theme();
        let (bg, family, size, leading) = if self.single_line {
            (t.field_bg, SharedString::from(t.ui_font), px(t.type_control), 1.3)
        } else {
            (t.editor_bg, self.font_family.clone(), self.font_size, t.editor_leading)
        };
        div()
            .id("editor")
            .key_context(if self.markdown.is_some() { "Editor MarkdownEditor" } else { KEY_CONTEXT })
            .track_focus(&self.focus)
            .size_full()
            .bg(bg)
            .text_color(t.text)
            .font_family(family)
            .text_size(size)
            .line_height(relative(leading))
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::delete_word_right))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::shift_newline))
            .on_action(cx.listener(Self::tab))
            .on_action(cx.listener(Self::back_tab))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::doc_start))
            .on_action(cx.listener(Self::doc_end))
            .on_action(cx.listener(Self::select_doc_start))
            .on_action(cx.listener(Self::select_doc_end))
            .on_action(cx.listener(Self::page_up))
            .on_action(cx.listener(Self::page_down))
            .on_action(cx.listener(Self::select_page_up))
            .on_action(cx.listener(Self::select_page_down))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::copy_markdown))
            .on_action(cx.listener(Self::paste_markdown))
            .on_action(cx.listener(Self::toggle_bold))
            .on_action(cx.listener(Self::toggle_italic))
            .child(EditorElement { editor: cx.entity() })
    }
}

// --- Layout ------------------------------------------------------------------------------

/// One hard line of text (a paragraph), shaped and, when wrapping, wrapped.
struct Paragraph {
    start: usize,
    top: Pixels,
    height: Pixels,
    row_height: Pixels,
    wide: bool,
    line: WrappedLine,
    image: Option<(Arc<gpui::RenderImage>, Size<Pixels>, Pixels)>,
}

/// The shaped text of one frame, shared by painting, hit testing and caret movement.
struct Layout {
    bounds: Bounds<Pixels>,
    padding: Point<Pixels>,
    scroll: Point<Pixels>,
    line_height: Pixels,
    paragraphs: Vec<Paragraph>,
    content_width: Pixels,
    content_height: Pixels,
    text_len: usize,
    projection: Option<Rc<Projection>>,
}

impl Layout {
    /// Window coordinates → content coordinates (relative to the first glyph, unscrolled).
    fn to_content(&self, p: Point<Pixels>) -> Point<Pixels> {
        let raw = p - self.bounds.origin - self.padding;
        let y = raw.y + self.scroll.y;
        point(raw.x + self.scroll_x_at(y), y)
    }

    fn to_window(&self, p: Point<Pixels>) -> Point<Pixels> {
        p + self.bounds.origin + self.padding - point(self.scroll_x_at(p.y), self.scroll.y)
    }

    fn scroll_x_at(&self, y: Pixels) -> Pixels {
        if self.projection.is_none() || self.paragraphs.get(self.paragraphs.partition_point(|p| y >= p.top + p.height)).is_some_and(|p| p.wide) {
            self.scroll.x
        } else { px(0.) }
    }

    fn view(&self) -> Size<Pixels> {
        size(
            (self.bounds.size.width - self.padding.x * 2.).max(px(1.)),
            (self.bounds.size.height - self.padding.y * 2.).max(px(1.)),
        )
    }

    fn max_scroll(&self) -> Pixels {
        (self.content_height - self.view().height).max(px(0.))
    }

    fn max_scroll_x(&self) -> Pixels {
        // Room for the caret past the end of the longest line.
        (self.content_width + px(2.) - self.view().width).max(px(0.))
    }

    /// Top-left of the caret position at `byte`, in content coordinates.
    fn point_for(&self, byte: usize) -> Point<Pixels> {
        self.view_point_for(self.view_at(byte))
    }

    fn view_at(&self, byte: usize) -> usize { self.projection.as_ref().map_or(byte, |p| p.view_at(byte)) }

    fn paragraph_at(&self, view: usize) -> Option<&Paragraph> {
        self.paragraphs.get(self.paragraphs.partition_point(|p| view > p.start + p.line.len())).or(self.paragraphs.last())
    }

    fn row_height_at(&self, byte: usize) -> Pixels {
        self.paragraph_at(self.view_at(byte)).map_or(self.line_height, |p| p.row_height)
    }

    fn view_point_for(&self, byte: usize) -> Point<Pixels> {
        let Some(p) = self.paragraph_at(byte)
        else {
            return point(px(0.), px(0.));
        };
        if byte < p.start { return point(px(0.), p.top); }
        let local = byte.saturating_sub(p.start).min(p.line.len());
        let mut pos = p.line.position_for_index(local, p.row_height).unwrap_or_default();
        pos.y += p.top;
        pos
    }

    /// The byte nearest a point in content coordinates.
    fn byte_for(&self, pos: Point<Pixels>) -> usize {
        let at = self.view_byte_for(pos);
        self.projection.as_ref().map_or(at, |p| {
            let left = p.source_at(at, false);
            let right = p.source_at(at, true);
            // At a paragraph's right edge prefer the editable text before hidden closers.
            let at_eol = p.display.as_bytes().get(at).is_none_or(|b| *b == b'\n');
            if at_eol { left } else { right }
        })
    }

    fn view_byte_for(&self, pos: Point<Pixels>) -> usize {
        let Some(p) = self
            .paragraphs
            .get(self.paragraphs.partition_point(|p| pos.y >= p.top + p.height))
            .or(self.paragraphs.last())
        else {
            return 0;
        };
        let y = (pos.y - p.top).clamp(px(0.), p.height - px(1.));
        let local = match p.line.closest_index_for_position(point(pos.x.max(px(0.)), y), p.row_height) {
            Ok(i) | Err(i) => i,
        };
        p.start + local.min(p.line.len())
    }

    /// Rectangles (window coordinates) covering `range`, one per visual row.
    fn range_rects(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        let full_right = self.content_width.max(self.view().width);
        let a = self.point_for(range.start);
        let b = self.point_for(range.end);
        if a == b { return Vec::new(); }
        let mut rects = Vec::new();
        let mut rect = |x0: Pixels, y: Pixels, x1: Pixels, lh: Pixels| {
            let tl = self.to_window(point(x0, y));
            let br = tl + point((x1 - x0).max(px(4.)), lh);
            rects.push(Bounds::from_corners(tl, br));
        };
        if a.y == b.y {
            rect(a.x, a.y, b.x, self.row_height_at(range.start));
        } else {
            let row = |y| self.paragraphs.get(self.paragraphs.partition_point(|p| y >= p.top + p.height)).map_or(self.line_height, |p| p.row_height);
            let ah = row(a.y);
            rect(a.x, a.y, full_right, ah);
            let mut y = a.y + ah;
            while y < b.y {
                let h = row(y);
                rect(px(0.), y, full_right, h);
                y += h;
            }
            rect(px(0.), b.y, b.x, self.row_height_at(range.end));
        }
        rects
    }
}

struct EditorElement {
    editor: Entity<Editor>,
}

struct PrepaintState {
    layout: Rc<Layout>,
    hitbox: Hitbox,
    quads: Vec<PaintQuad>,
    caret: Option<PaintQuad>,
    placeholder: Option<WrappedLine>,
    scrollbars: Vec<PaintQuad>,
}

impl IntoElement for EditorElement {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> PrepaintState {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = style.line_height_in_pixels(window.rem_size());
        let base_run = TextRun {
            len: 0,
            font: style.font(),
            color: style.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };

        let t = *cx.theme();
        let editor = self.editor.read(cx);
        let source_len = editor.doc.text.len();
        let syntax = editor.projection.clone();
        let projection = syntax.clone().filter(|_| editor.mode() == Some(Mode::Visual));
        let text = projection.as_ref().map_or(editor.doc.text.as_str(), |p| &p.display);
        let view_range = |r: &Range<usize>| projection.as_ref().map_or_else(|| r.clone(), |p| p.view_at(r.start)..p.view_at(r.end));
        let marked = editor.marked.as_ref().map(view_range);
        let focused = editor.focus.is_focused(window);
        let caret_on = editor.caret_on;
        let selection = editor.doc.selection.clone();
        let display_selection = view_range(&selection);
        let cursor = editor.cursor();
        let placeholder_text = editor.placeholder.clone();
        let highlights = editor.highlights.clone();
        let mut padding = editor.padding;
        if editor.single_line {
            // Centre the one line vertically in whatever height the field has.
            padding.y = ((bounds.size.height - line_height) / 2.).max(px(0.));
        }
        let sparse = editor.large_rows.as_deref();
        let wrap_width = (sparse.is_none() && (editor.wrap || projection.is_some())).then(|| (bounds.size.width - padding.x * 2.).max(px(40.)));

        // Shape each hard line on its own so byte offsets stay exact.
        let mut paragraphs = Vec::new();
        let mut top = px(0.);
        let mut content_width = px(0.);
        let mut virtual_scroll = editor.doc.scroll_y;
        let ranges: Box<dyn Iterator<Item = Range<usize>> + '_> = if let Some(rows) = sparse {
            let count = ((bounds.size.height / line_height).ceil() as usize).max(1);
            let mut first = (editor.doc.scroll_y / line_height).floor().max(0.) as usize;
            if editor.autoscroll {
                let row = rows.partition_point(|line| line.end < cursor);
                if row < first || row >= first + count {
                    first = row.saturating_sub(count / 2);
                    virtual_scroll = line_height * first as f32;
                }
            }
            first = first.saturating_sub(3).min(rows.len());
            top = line_height * first as f32;
            Box::new(rows[first..(first + count + 8).min(rows.len())].iter().cloned())
        } else { Box::new(markdown::hard_lines(text)) };
        for range in ranges {
            let (start, end) = (range.start, range.end);
            let piece = &text[range];
            let selected = t
                .selected_editor_text()
                .filter(|_| marked.is_none() && !selection.is_empty())
                .map(|color| (&display_selection, color));
            let (runs, heading, wide) = if let Some(p) = &syntax {
                markdown_runs(&base_run, start..end, p, projection.is_some(), marked.as_ref(), selected, &t)
            } else { (runs_for(&base_run, start..end, marked.as_ref(), selected), 0, false) };
            let scale = match heading { 1 => 1.85, 2 => 1.55, 3 => 1.35, 4 => 1.2, 5 => 1.1, _ => 1. };
            let row_height = line_height * scale;
            let line = window
                .text_system()
                .shape_text(SharedString::from(piece.to_owned()), font_size * scale, &runs, if wide { None } else { wrap_width }, None)
                .ok()
                .and_then(|mut lines| lines.pop())
                .unwrap_or_default();
            let size = line.size(row_height);
            content_width = content_width.max(size.width);
            let height = size.height.max(row_height);
            let image = projection.as_ref().and_then(|p| p.targets.iter()
                .filter(|target| target.image && (start..end).contains(&p.view_at(target.range.start)))
                .find_map(|target| editor.images.get(&target.destination)?.clone()))
                .map(|img| {
                    let size = img.size(0);
                    let (w, h) = (size.width.0.max(1) as f32, size.height.0.max(1) as f32);
                    let scale = (f32::from(wrap_width.unwrap_or(px(520.))) / w).min(360. / h).min(1.);
                    (img, gpui::size(px(w * scale), px(h * scale)), height + px(4.))
                });
            let height = height + image.as_ref().map_or(px(0.), |(_, size, offset)| size.height + *offset - height + px(6.));
            paragraphs.push(Paragraph { start, top, height, row_height, wide, line, image });
            top += height;
        }
        if let Some(rows) = sparse { top = line_height * rows.len() as f32; }
        let empty = text.is_empty() && source_len == 0;

        let mut layout = Layout {
            bounds,
            padding,
            scroll: point(px(0.), px(0.)),
            line_height,
            paragraphs,
            content_width,
            content_height: top,
            text_len: source_len,
            projection,
        };

        // Scroll: keep the caret in view after edits and moves, and clamp after resizes.
        let view = layout.view();
        let scroll = self.editor.update(cx, |editor, _| {
            let (max_x, max_y) = (layout.max_scroll_x(), layout.max_scroll());
            let mut x = editor.doc.scroll_x.clamp(px(0.), max_x);
            let mut y = virtual_scroll.clamp(px(0.), max_y);
            if let Some(anchor) = editor.scroll_anchor.take() {
                y = layout.point_for(anchor).y.clamp(px(0.), max_y);
                editor.autoscroll = false;
            } else if editor.autoscroll {
                editor.autoscroll = false;
                let caret = layout.point_for(cursor);
                if caret.y < y {
                    y = caret.y;
                } else if caret.y + layout.row_height_at(cursor) > y + view.height {
                    y = caret.y + layout.row_height_at(cursor) - view.height;
                }
                let margin = px(24.).min(view.width / 4.);
                if layout.projection.is_some() && !layout.paragraph_at(layout.view_at(cursor)).is_some_and(|p| p.wide) {
                    // Horizontal scrolling belongs to code and tables in Visual mode.
                } else if caret.x < x + margin {
                    x = caret.x - margin;
                } else if caret.x > x + view.width - margin {
                    x = caret.x - view.width + margin;
                }
                x = x.clamp(px(0.), max_x);
                y = y.clamp(px(0.), max_y);
            }
            editor.doc.scroll_x = x;
            editor.doc.scroll_y = y;
            point(x, y)
        });
        layout.scroll = scroll;

        // Search matches, then the selection, both behind the text.
        let mut quads = Vec::new();
        let corner = if t.classic { px(0.) } else { px(2.) };
        for range in highlights.iter().filter(|r| r.end <= source_len) {
            for rect in layout.range_rects(range.clone()) {
                quads.push(fill(rect, t.match_bg).corner_radii(corner));
            }
        }
        if !selection.is_empty() && marked.is_none() {
            for rect in layout.range_rects(selection.clone()) {
                quads.push(fill(rect, t.selection));
            }
        }

        let caret = (focused && caret_on && selection.is_empty()).then(|| {
            let pos = layout.to_window(layout.point_for(cursor));
            let line_height = layout.row_height_at(cursor);
            let inset = (line_height * 0.15).round();
            fill(
                Bounds::new(point(pos.x, pos.y + inset), size(CARET_WIDTH, line_height - inset * 2.)),
                t.caret,
            )
        });

        let placeholder = empty.then(|| {
            let run = TextRun { len: placeholder_text.len(), color: t.text_faint, ..base_run.clone() };
            window
                .text_system()
                .shape_text(placeholder_text, font_size, &[run], wrap_width, None)
                .ok()
                .and_then(|mut l| l.pop())
                .unwrap_or_default()
        });

        // Thin scrollbars: vertical on the right, horizontal along the bottom.
        let mut scrollbars = Vec::new();
        let thumb = |track: Pixels, total: Pixels, offset: Pixels, max: Pixels| {
            let len = (track * (track / total)).max(px(24.)).min(track);
            (len, (track - len) * (offset / max))
        };
        if layout.max_scroll() > px(0.) {
            let total = layout.content_height + padding.y * 2.;
            let (len, at) = thumb(bounds.size.height, total, scroll.y, layout.max_scroll());
            scrollbars.push(
                fill(
                    Bounds::new(point(bounds.right() - px(8.), bounds.top() + at + px(2.)), size(px(5.), len - px(4.))),
                    t.border_strong,
                )
                .corner_radii(if t.classic { px(0.) } else { px(2.5) }),
            );
        }
        if layout.max_scroll_x() > px(0.) && !self.editor.read(cx).single_line {
            let total = layout.content_width + px(2.) + padding.x * 2.;
            let (len, at) = thumb(bounds.size.width, total, scroll.x, layout.max_scroll_x());
            scrollbars.push(
                fill(
                    Bounds::new(point(bounds.left() + at + px(2.), bounds.bottom() - px(8.)), size(len - px(4.), px(5.))),
                    t.border_strong,
                )
                .corner_radii(if t.classic { px(0.) } else { px(2.5) }),
            );
        }

        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let layout = Rc::new(layout);
        self.editor.update(cx, |editor, _| editor.layout = Some(layout.clone()));
        PrepaintState { layout, hitbox, quads, caret, placeholder, scrollbars }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        state: &mut PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.editor.read(cx).focus.clone();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.editor.clone()), cx);
        window.set_cursor_style(CursorStyle::IBeam, &state.hitbox);

        let layout = state.layout.clone();
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            for quad in state.quads.drain(..) {
                window.paint_quad(quad);
            }
            if let Some(placeholder) = &state.placeholder {
                let _ = placeholder.paint(
                    layout.to_window(point(px(0.), px(0.))),
                    layout.line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
            let view_top = layout.scroll.y - layout.padding.y;
            let view_bottom = view_top + bounds.size.height;
            for p in &layout.paragraphs {
                if p.top + p.height < view_top || p.top > view_bottom {
                    continue;
                }
                let _ = p.line.paint(
                    layout.to_window(point(px(0.), p.top)),
                    p.row_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
                if let Some((image, size, offset)) = &p.image {
                    let image_bounds = Bounds::new(layout.to_window(point(px(0.), p.top + *offset)), *size);
                    let _ = window.paint_image(bounds, image_bounds, gpui::Corners::default(), image.clone(), 0, false);
                }
            }
            if let Some(caret) = state.caret.take() {
                window.paint_quad(caret);
            }
            for bar in state.scrollbars.drain(..) {
                window.paint_quad(bar);
            }
        });

        // Mouse: press inside starts a selection; drags and releases are tracked anywhere so
        // a selection can be dragged past the edge.
        let hitbox = state.hitbox.clone();
        let editor = self.editor.clone();
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble
                && event.button == MouseButton::Left
                && hitbox.is_hovered(window)
            {
                editor.update(cx, |e, cx| e.mouse_down(event, window, cx));
            }
        });
        let editor = self.editor.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
            if phase == DispatchPhase::Bubble && event.pressed_button == Some(MouseButton::Left) {
                editor.update(cx, |e, cx| e.mouse_drag(event, cx));
            }
        });
        let editor = self.editor.clone();
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Bubble && event.button == MouseButton::Left {
                editor.update(cx, |e, _| e.drag = None);
            }
        });
        let hitbox = state.hitbox.clone();
        let editor = self.editor.clone();
        window.on_mouse_event(move |event: &ScrollWheelEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || !hitbox.is_hovered(window) {
                return;
            }
            let mut delta = event.delta.pixel_delta(layout.line_height);
            if event.modifiers.control {
                if delta.y != px(0.) {
                    let step = if delta.y > px(0.) { 1 } else { -1 };
                    editor.update(cx, |_, cx| cx.emit(EditorEvent::Zoom(step)));
                }
                return;
            }
            if event.modifiers.shift && delta.x == px(0.) {
                delta = point(delta.y, px(0.));
            }
            editor.update(cx, |e, cx| e.scroll_by(delta, cx));
        });
    }
}

fn markdown_runs(
    base: &TextRun, range: Range<usize>, p: &Projection, visual: bool,
    marked: Option<&Range<usize>>, selected: Option<(&Range<usize>, Hsla)>, t: &theme::Theme,
) -> (Vec<TextRun>, u8, bool) {
    if range.is_empty() { return (vec![base.clone()], 0, false); }
    let extent = |s: &markdown::Segment| if visual { s.display.clone() } else { s.source.clone() };
    let i = p.segments.partition_point(|s| extent(s).end <= range.start);
    let segments = &p.segments[i..];
    let mut cuts = vec![range.start, range.end];
    let mut heading = 0;
    let mut wide = false;
    for s in segments.iter().take_while(|s| extent(s).start < range.end) {
        let r = extent(s);
        cuts.extend([r.start.max(range.start), r.end.min(range.end)]);
        if visual { heading = heading.max(s.style.heading); wide |= s.style.wide; }
    }
    for r in [marked, selected.map(|(r, _)| r)].into_iter().flatten() {
        cuts.extend([r.start.clamp(range.start, range.end), r.end.clamp(range.start, range.end)]);
    }
    cuts.sort_unstable();
    cuts.dedup();
    let mut runs = Vec::new();
    for w in cuts.windows(2) {
        let (at, end) = (w[0], w[1]);
        let s = if visual {
            let i = segments.partition_point(|s| s.display.end <= at);
            segments.get(i).filter(|s| s.display.contains(&at)).map_or(markdown::Style::default(), |s| s.style)
        } else {
            let i = segments.partition_point(|s| s.source.end <= at);
            segments.get(i).filter(|s| s.source.contains(&at)).map_or(markdown::Style { muted: true, ..Default::default() }, |s| s.style)
        };
        let mut run = base.clone();
        run.len = end - at;
        if (s.code || s.table) && visual { run.font.family = "Liberation Mono".into(); }
        if s.code && visual { run.background_color = Some(t.field_bg); }
        if s.bold { run.font.weight = FontWeight::SEMIBOLD; }
        if s.italic {
            // The bundled Inter instances are upright. Use an installed family with an italic face.
            if run.font.family.as_ref() == "Inter" { run.font.family = "Liberation Sans".into(); }
            run.font.style = FontStyle::Italic;
        }
        if s.muted { run.color = t.text_muted; }
        if s.link { run.color = t.focus; }
        if let Some((r, color)) = selected.filter(|(r, _)| r.contains(&at)) { let _ = r; run.color = color; }
        if s.link || marked.is_some_and(|r| r.contains(&at)) { run.underline = Some(UnderlineStyle { color: Some(run.color), thickness: px(1.), wavy: false }); }
        if s.strike { run.strikethrough = Some(StrikethroughStyle { color: Some(run.color), thickness: px(1.) }); }
        runs.push(run);
    }
    (runs, heading, wide)
}

/// Text runs for the paragraph `range`: the part inside an IME composition underlined, and
/// the selected part in `selected`'s colour (classic paints selected text white).
fn runs_for(
    base: &TextRun,
    range: Range<usize>,
    marked: Option<&Range<usize>>,
    selected: Option<(&Range<usize>, Hsla)>,
) -> Vec<TextRun> {
    let len = range.len();
    if len == 0 {
        return vec![TextRun { len: 0, ..base.clone() }];
    }
    let local = |r: &Range<usize>| {
        (r.start.clamp(range.start, range.end) - range.start)..(r.end.clamp(range.start, range.end) - range.start)
    };
    let marked = marked.map(local);
    let selected = selected.map(|(r, color)| (local(r), color));
    let mut cuts = vec![0, len];
    cuts.extend(marked.iter().flat_map(|m| [m.start, m.end]));
    cuts.extend(selected.iter().flat_map(|(s, _)| [s.start, s.end]));
    cuts.sort_unstable();
    cuts.dedup();
    let underline = UnderlineStyle { color: Some(base.color), thickness: px(1.), wavy: false };
    cuts.windows(2)
        .map(|w| {
            let at = w[0];
            let color = match &selected {
                Some((s, color)) if s.contains(&at) => *color,
                _ => base.color,
            };
            let underline = marked.as_ref().filter(|m| m.contains(&at)).map(|_| underline);
            TextRun { len: w[1] - w[0], color, underline, ..base.clone() }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marked_runs_cover_the_paragraph() {
        let base = TextRun {
            len: 0,
            font: gpui::font("Inter"),
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = runs_for(&base, 10..20, Some(&(12..15)), None);
        assert_eq!(runs.iter().map(|r| r.len).collect::<Vec<_>>(), vec![2, 3, 5]);
        assert!(runs[1].underline.is_some());
        assert_eq!(runs_for(&base, 10..20, Some(&(0..5)), None).len(), 1);
        assert_eq!(runs_for(&base, 10..10, None, None)[0].len, 0);
    }

    #[test]
    fn selected_runs_take_the_selection_colour() {
        let base = TextRun {
            len: 0,
            font: gpui::font("Inter"),
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let white = gpui::white();
        // The selection runs from the previous line into this one.
        let runs = runs_for(&base, 10..20, None, Some((&(5..14), white)));
        assert_eq!(runs.iter().map(|r| (r.len, r.color == white)).collect::<Vec<_>>(), vec![(4, true), (6, false)]);
        // Composition and selection overlapping.
        let runs = runs_for(&base, 0..10, Some(&(2..6)), Some((&(4..8), white)));
        assert_eq!(runs.iter().map(|r| r.len).collect::<Vec<_>>(), vec![2, 2, 2, 2, 2]);
        assert_eq!(runs.iter().map(|r| r.underline.is_some()).collect::<Vec<_>>(), vec![false, true, true, false, false]);
        assert_eq!(runs.iter().map(|r| r.color == white).collect::<Vec<_>>(), vec![false, false, true, true, false]);
    }
}
