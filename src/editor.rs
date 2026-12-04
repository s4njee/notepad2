//! The plain-text editor: a full-pane, borderless, word-wrapping text area.
//!
//! Modelled on mkit's `text-area` (the IME handler and UTF-16 bookkeeping follow it), but it
//! paints shaped lines itself in a custom element, scrolls itself, and handles the keys a
//! notepad needs (Enter, Backspace, Delete, Up/Down by visual row, Home/End, word moves,
//! Page Up/Down). Selection and marked ranges are UTF-8 byte offsets internally; the
//! platform-facing handler converts UTF-16 ranges at its boundary.

use std::{ops::Range, rc::Rc, time::Duration};

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, DispatchPhase, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    GlobalElementId, Hitbox, Hsla, HitboxBehavior, InspectorElementId, IntoElement, KeyBinding,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels,
    Point, Render, ScrollWheelEvent, SharedString, Size, Style, Task, TextAlign, TextRun,
    UTF16Selection, UnderlineStyle, Window, WrappedLine, actions, div, fill, point, prelude::*,
    px, relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::theme::{self, c, colors, values};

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
    background: Hsla,
    /// Ranges painted behind the text (search matches).
    highlights: Vec<Range<usize>>,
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
            font_size: px(theme::EDITOR_TEXT),
            padding: point(px(18.), px(14.)),
            background: c(colors::BG_APP),
            highlights: Vec::new(),
        }
    }

    /// A one-line input field in the chrome's style.
    pub fn single_line(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Editor {
            single_line: true,
            wrap: false,
            placeholder: placeholder.into(),
            font_size: px(values::TYPE_CONTROL),
            padding: point(px(8.), px(0.)),
            background: c(colors::BG_CONTROL),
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
        self.doc.text.matches('\n').count() + 1
    }

    /// Put the caret at the start of 1-based `line`. Returns false if there is no such line.
    pub fn go_to_line(&mut self, line: usize, cx: &mut Context<Self>) -> bool {
        if line == 0 || line > self.line_count() {
            return false;
        }
        let start = if line == 1 {
            0
        } else {
            self.doc.text.match_indices('\n').nth(line - 2).map_or(0, |(i, _)| i + 1)
        };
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
        self.autoscroll = true;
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
        self.replace(self.doc.selection.clone(), text, false, cx);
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
        let before = &self.doc.text[..self.cursor()];
        let line = before.matches('\n').count() + 1;
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        (line, before[line_start..].chars().count() + 1)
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
        self.doc.redo.clear();
    }

    /// Replace `range` with `text` and put the caret after it. `typing` coalesces undo steps.
    fn replace(&mut self, range: Range<usize>, text: &str, typing: bool, cx: &mut Context<Self>) {
        if range.is_empty() && text.is_empty() {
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
        self.goal_x = None;
        self.autoscroll = true;
        self.reset_blink(cx);
        cx.emit(EditorEvent::Changed);
        cx.emit(EditorEvent::CursorMoved);
        cx.notify();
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
        self.marked = None;
        self.coalesce = false;
        self.autoscroll = true;
        self.reset_blink(cx);
        cx.emit(EditorEvent::CursorMoved);
        cx.notify();
    }

    fn prev_grapheme(&self, offset: usize) -> usize {
        self.doc.text[..offset].grapheme_indices(true).next_back().map_or(0, |(i, _)| i)
    }

    fn next_grapheme(&self, offset: usize) -> usize {
        self.doc.text[offset..]
            .grapheme_indices(true)
            .nth(1)
            .map_or(self.doc.text.len(), |(i, _)| offset + i)
    }

    fn prev_word(&self, offset: usize) -> usize {
        let before = &self.doc.text[..offset];
        let mut start = 0;
        for (i, word) in before.split_word_bound_indices() {
            if !word.trim().is_empty() {
                start = i;
            }
        }
        start
    }

    fn next_word(&self, offset: usize) -> usize {
        let after = &self.doc.text[offset..];
        for (i, word) in after.split_word_bound_indices() {
            if !word.trim().is_empty() {
                return offset + i + word.len();
            }
        }
        self.doc.text.len()
    }

    fn word_at(&self, offset: usize) -> Range<usize> {
        for (i, word) in self.doc.text.split_word_bound_indices() {
            if offset < i + word.len() || i + word.len() == self.doc.text.len() {
                return i..i + word.len();
            }
        }
        offset..offset
    }

    fn line_range_at(&self, offset: usize) -> Range<usize> {
        let start = self.doc.text[..offset].rfind('\n').map_or(0, |i| i + 1);
        let end = self.doc.text[offset..].find('\n').map_or(self.doc.text.len(), |i| offset + i + 1);
        start..end
    }

    fn line_start(&self, offset: usize) -> usize {
        self.doc.text[..offset].rfind('\n').map_or(0, |i| i + 1)
    }

    fn line_end(&self, offset: usize) -> usize {
        self.doc.text[offset..].find('\n').map_or(self.doc.text.len(), |i| offset + i)
    }

    /// The offset `rows` visual rows above (negative) or below the caret, keeping `goal_x`.
    fn vertical(&mut self, rows: f32) -> usize {
        let cursor = self.cursor();
        let Some(layout) = self.layout.clone().filter(|l| l.text_len == self.doc.text.len()) else {
            return cursor;
        };
        let pos = layout.point_for(cursor);
        let x = *self.goal_x.get_or_insert(pos.x);
        let y = pos.y + layout.line_height * rows + layout.line_height / 2.;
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
        let range = if sel.is_empty() { self.prev_grapheme(sel.start)..sel.start } else { sel };
        self.replace(range, "", false, cx);
    }

    fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        let sel = self.doc.selection.clone();
        let range = if sel.is_empty() { sel.start..self.next_grapheme(sel.start) } else { sel };
        self.replace(range, "", false, cx);
    }

    fn delete_word_left(&mut self, _: &DeleteWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        let sel = self.doc.selection.clone();
        let range = if sel.is_empty() { self.prev_word(sel.start)..sel.start } else { sel };
        self.replace(range, "", false, cx);
    }

    fn delete_word_right(&mut self, _: &DeleteWordRight, _: &mut Window, cx: &mut Context<Self>) {
        let sel = self.doc.selection.clone();
        let range = if sel.is_empty() { sel.start..self.next_word(sel.start) } else { sel };
        self.replace(range, "", false, cx);
    }

    fn newline(&mut self, _: &Newline, _: &mut Window, cx: &mut Context<Self>) {
        if self.single_line {
            cx.emit(EditorEvent::Submit { reverse: false });
            return;
        }
        self.replace(self.doc.selection.clone(), "\n", true, cx);
    }

    fn shift_newline(&mut self, _: &ShiftNewline, _: &mut Window, cx: &mut Context<Self>) {
        if self.single_line {
            cx.emit(EditorEvent::Submit { reverse: true });
            return;
        }
        self.replace(self.doc.selection.clone(), "\n", true, cx);
    }

    fn tab(&mut self, _: &Tab, _: &mut Window, cx: &mut Context<Self>) {
        if self.single_line {
            cx.emit(EditorEvent::TabOut { reverse: false });
            return;
        }
        self.replace(self.doc.selection.clone(), "\t", true, cx);
    }

    fn back_tab(&mut self, _: &BackTab, _: &mut Window, cx: &mut Context<Self>) {
        if self.single_line {
            cx.emit(EditorEvent::TabOut { reverse: true });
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
        self.doc.selection = 0..self.doc.text.len();
        self.doc.reversed = false;
        self.marked = None;
        self.coalesce = false;
        cx.emit(EditorEvent::CursorMoved);
        cx.notify();
    }

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        let Some(snapshot) = self.doc.undo.pop() else { return };
        self.doc.redo.push(Snapshot {
            text: std::mem::take(&mut self.doc.text),
            selection: self.doc.selection.clone(),
        });
        self.restore(snapshot, cx);
    }

    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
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
        self.after_edit(cx);
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        let sel = self.doc.selection.clone();
        if !sel.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.doc.text[sel].to_owned()));
        }
    }

    fn cut(&mut self, _: &Cut, _: &mut Window, cx: &mut Context<Self>) {
        let sel = self.doc.selection.clone();
        if !sel.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.doc.text[sel.clone()].to_owned()));
            self.replace(sel, "", false, cx);
        }
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let mut text = text.replace("\r\n", "\n").replace('\r', "\n");
            if self.single_line {
                text = text.replace('\n', " ");
            }
            self.replace(self.doc.selection.clone(), &text, false, cx);
        }
    }

    // --- Mouse ---------------------------------------------------------------------------

    fn byte_at_window_point(&self, position: Point<Pixels>) -> Option<usize> {
        let layout = self.layout.as_ref()?;
        Some(layout.byte_for(layout.to_content(position)).min(self.doc.text.len()))
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let Some(byte) = self.byte_at_window_point(event.position) else { return };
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
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|r| self.range_to_bytes(&r))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.doc.selection.clone());
        if self.marked.is_some() {
            // Committing an IME composition: its undo step was recorded when it began.
            self.doc.text.replace_range(range.clone(), text);
            let caret = range.start + text.len();
            self.doc.selection = caret..caret;
            self.doc.reversed = false;
            self.marked = None;
            self.coalesce = false;
            self.after_edit(cx);
        } else {
            self.replace(range, text, true, cx);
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
            point(start.x.max(end.x) + px(1.), start.y.max(end.y) + layout.line_height),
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
        div()
            .id("editor")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .size_full()
            .bg(self.background)
            .text_color(c(colors::TEXT_BODY))
            .font_family(self.font_family.clone())
            .text_size(self.font_size)
            .line_height(relative(if self.single_line { 1.3 } else { theme::EDITOR_LEADING }))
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
            .child(EditorElement { editor: cx.entity() })
    }
}

// --- Layout ------------------------------------------------------------------------------

/// One hard line of text (a paragraph), shaped and, when wrapping, wrapped.
struct Paragraph {
    start: usize,
    top: Pixels,
    height: Pixels,
    line: WrappedLine,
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
}

impl Layout {
    /// Window coordinates → content coordinates (relative to the first glyph, unscrolled).
    fn to_content(&self, p: Point<Pixels>) -> Point<Pixels> {
        p - self.bounds.origin - self.padding + self.scroll
    }

    fn to_window(&self, p: Point<Pixels>) -> Point<Pixels> {
        p + self.bounds.origin + self.padding - self.scroll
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
        let Some(p) = self
            .paragraphs
            .iter()
            .find(|p| byte <= p.start + p.line.len())
            .or(self.paragraphs.last())
        else {
            return point(px(0.), px(0.));
        };
        let local = byte.saturating_sub(p.start).min(p.line.len());
        let mut pos = p.line.position_for_index(local, self.line_height).unwrap_or_default();
        pos.y += p.top;
        pos
    }

    /// The byte nearest a point in content coordinates.
    fn byte_for(&self, pos: Point<Pixels>) -> usize {
        let Some(p) = self
            .paragraphs
            .iter()
            .find(|p| pos.y < p.top + p.height)
            .or(self.paragraphs.last())
        else {
            return 0;
        };
        let y = (pos.y - p.top).clamp(px(0.), p.height - px(1.));
        let local = match p.line.closest_index_for_position(point(pos.x.max(px(0.)), y), self.line_height) {
            Ok(i) | Err(i) => i,
        };
        p.start + local.min(p.line.len())
    }

    /// Rectangles (window coordinates) covering `range`, one per visual row.
    fn range_rects(&self, range: Range<usize>) -> Vec<Bounds<Pixels>> {
        let full_right = self.content_width.max(self.view().width);
        let a = self.point_for(range.start);
        let b = self.point_for(range.end);
        let lh = self.line_height;
        let mut rects = Vec::new();
        let mut rect = |x0: Pixels, y: Pixels, x1: Pixels| {
            let tl = self.to_window(point(x0, y));
            let br = self.to_window(point(x1.max(x0 + px(4.)), y + lh));
            rects.push(Bounds::from_corners(tl, br));
        };
        if a.y == b.y {
            rect(a.x, a.y, b.x);
        } else {
            rect(a.x, a.y, full_right);
            let mut y = a.y + lh;
            while y < b.y {
                rect(px(0.), y, full_right);
                y += lh;
            }
            rect(px(0.), b.y, b.x);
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

        let editor = self.editor.read(cx);
        let text = editor.doc.text.clone();
        let marked = editor.marked.clone();
        let focused = editor.focus.is_focused(window);
        let caret_on = editor.caret_on;
        let selection = editor.doc.selection.clone();
        let cursor = editor.cursor();
        let placeholder_text = editor.placeholder.clone();
        let highlights = editor.highlights.clone();
        let mut padding = editor.padding;
        if editor.single_line {
            // Centre the one line vertically in whatever height the field has.
            padding.y = ((bounds.size.height - line_height) / 2.).max(px(0.));
        }
        let wrap_width =
            editor.wrap.then(|| (bounds.size.width - padding.x * 2.).max(px(40.)));

        // Shape each hard line on its own so byte offsets stay exact.
        let mut paragraphs = Vec::new();
        let mut top = px(0.);
        let mut start = 0;
        let mut content_width = px(0.);
        for piece in text.split('\n') {
            let end = start + piece.len();
            let runs = runs_for(&base_run, start..end, marked.as_ref());
            let line = window
                .text_system()
                .shape_text(SharedString::from(piece.to_owned()), font_size, &runs, wrap_width, None)
                .ok()
                .and_then(|mut lines| lines.pop())
                .unwrap_or_default();
            let size = line.size(line_height);
            content_width = content_width.max(size.width);
            let height = size.height.max(line_height);
            paragraphs.push(Paragraph { start, top, height, line });
            top += height;
            start = end + 1;
        }

        let mut layout = Layout {
            bounds,
            padding,
            scroll: point(px(0.), px(0.)),
            line_height,
            paragraphs,
            content_width,
            content_height: top,
            text_len: text.len(),
        };

        // Scroll: keep the caret in view after edits and moves, and clamp after resizes.
        let view = layout.view();
        let scroll = self.editor.update(cx, |editor, _| {
            let (max_x, max_y) = (layout.max_scroll_x(), layout.max_scroll());
            let mut x = editor.doc.scroll_x.clamp(px(0.), max_x);
            let mut y = editor.doc.scroll_y.clamp(px(0.), max_y);
            if editor.autoscroll {
                editor.autoscroll = false;
                let caret = layout.point_for(cursor);
                if caret.y < y {
                    y = caret.y;
                } else if caret.y + line_height > y + view.height {
                    y = caret.y + line_height - view.height;
                }
                let margin = px(24.).min(view.width / 4.);
                if caret.x < x + margin {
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
        let match_color = theme::ca(colors::ACCENT, 0.28);
        for range in highlights.iter().filter(|r| r.end <= text.len()) {
            for rect in layout.range_rects(range.clone()) {
                quads.push(fill(rect, match_color).corner_radii(px(2.)));
            }
        }
        if !selection.is_empty() && marked.is_none() {
            for rect in layout.range_rects(selection.clone()) {
                quads.push(fill(rect, c(theme::EDITOR_SELECTION)));
            }
        }

        let caret = (focused && caret_on && selection.is_empty()).then(|| {
            let pos = layout.to_window(layout.point_for(cursor));
            let inset = (line_height * 0.15).round();
            fill(
                Bounds::new(point(pos.x, pos.y + inset), size(CARET_WIDTH, line_height - inset * 2.)),
                c(colors::TEXT_PRIMARY),
            )
        });

        let placeholder = text.is_empty().then(|| {
            let run = TextRun { len: placeholder_text.len(), color: c(colors::TEXT_FAINT), ..base_run.clone() };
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
                    c(colors::BORDER_STRONG),
                )
                .corner_radii(px(2.5)),
            );
        }
        if layout.max_scroll_x() > px(0.) && !self.editor.read(cx).single_line {
            let total = layout.content_width + px(2.) + padding.x * 2.;
            let (len, at) = thumb(bounds.size.width, total, scroll.x, layout.max_scroll_x());
            scrollbars.push(
                fill(
                    Bounds::new(point(bounds.left() + at + px(2.), bounds.bottom() - px(8.)), size(len - px(4.), px(5.))),
                    c(colors::BORDER_STRONG),
                )
                .corner_radii(px(2.5)),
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
                    layout.line_height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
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

/// Text runs for the paragraph `range`, underlining the part inside an IME composition.
fn runs_for(base: &TextRun, range: Range<usize>, marked: Option<&Range<usize>>) -> Vec<TextRun> {
    let len = range.len();
    let run = |len| TextRun { len, ..base.clone() };
    let Some(m) = marked else { return vec![run(len)] };
    let ms = m.start.clamp(range.start, range.end) - range.start;
    let me = m.end.clamp(range.start, range.end) - range.start;
    if ms >= me {
        return vec![run(len)];
    }
    let underline =
        UnderlineStyle { color: Some(base.color), thickness: px(1.), wavy: false };
    [
        run(ms),
        TextRun { len: me - ms, underline: Some(underline), ..base.clone() },
        run(len - me),
    ]
    .into_iter()
    .filter(|r| r.len > 0)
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
        let runs = runs_for(&base, 10..20, Some(&(12..15)));
        assert_eq!(runs.iter().map(|r| r.len).collect::<Vec<_>>(), vec![2, 3, 5]);
        assert!(runs[1].underline.is_some());
        assert_eq!(runs_for(&base, 10..20, Some(&(0..5))).len(), 1);
        assert_eq!(runs_for(&base, 10..10, None)[0].len, 0);
    }
}
