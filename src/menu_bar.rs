//! Notepad's menu bar: File, Edit, Format, View, Help.
//!
//! Menus open on click or Alt+letter (F10 opens File), switch on hover while one is open,
//! move with the arrow keys, close on Esc or a click elsewhere, and every item has an
//! underlined access key, as in Windows 98. An item runs by dispatching its action to the
//! editor, so editor actions (Undo, Cut…) and window actions (New Note…) share one path.
//! Unavailable items are greyed out, as in Notepad.
//!
//! Right-clicking the editor or a sidebar entry opens a context menu, which is the same
//! dropdown at the pointer, driven by the same keys.

use std::ops::Range;

use gpui::{
    Action, AnyElement, App, Bounds, Context, FocusHandle, HighlightStyle, KeyBinding,
    KeyDownEvent, MouseButton, Pixels, Point, Stateful, StyledText, UnderlineStyle, Window,
    actions, anchored, canvas, deferred, div, prelude::*, px, svg,
};

use crate::{
    app::*,
    editor,
    markdown::{Block, Mark, Mode},
    markdown_toolbar::{Command, FocusToolbar, MarkdownCommand},
    theme::{ActiveTheme, Bevel},
};

actions!(menu, [MenuUp, MenuDown, MenuLeft, MenuRight, MenuConfirm, MenuCancel]);
actions!(
    notepad,
    [OpenFileMenu, OpenEditMenu, OpenFormatMenu, OpenViewMenu, OpenHelpMenu, OpenFirstMenu]
);

pub const KEY_CONTEXT: &str = "MenuBar";

pub fn key_bindings() -> Vec<KeyBinding> {
    let ctx = Some(KEY_CONTEXT);
    let app = Some(crate::app::KEY_CONTEXT);
    vec![
        KeyBinding::new("up", MenuUp, ctx),
        KeyBinding::new("down", MenuDown, ctx),
        KeyBinding::new("left", MenuLeft, ctx),
        KeyBinding::new("right", MenuRight, ctx),
        KeyBinding::new("enter", MenuConfirm, ctx),
        KeyBinding::new("space", MenuConfirm, ctx),
        KeyBinding::new("escape", MenuCancel, ctx),
        KeyBinding::new("f10", MenuCancel, ctx),
        KeyBinding::new("alt-f", OpenFileMenu, app),
        KeyBinding::new("alt-e", OpenEditMenu, app),
        KeyBinding::new("alt-o", OpenFormatMenu, app),
        KeyBinding::new("alt-v", OpenViewMenu, app),
        KeyBinding::new("alt-h", OpenHelpMenu, app),
        KeyBinding::new("f10", OpenFirstMenu, app),
    ]
}

/// `MenuState::open` while a context menu is open.
pub const CONTEXT_MENU: usize = usize::MAX;

/// What a context menu was opened on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextKind {
    Editor,
    /// A sidebar entry (which right-clicking also selects).
    Note,
}

/// Which menu is open and which item is highlighted.
pub struct MenuState {
    /// A menu bar index, or [`CONTEXT_MENU`].
    pub open: Option<usize>,
    /// The open context menu and where it was opened (window coordinates).
    pub context: Option<(ContextKind, Point<Pixels>)>,
    pub highlight: Option<usize>,
    pub focus: FocusHandle,
    /// The bar's bounds last frame; a click there is the bar's to handle, not "outside".
    bar_bounds: Bounds<Pixels>,
}

impl MenuState {
    pub fn new(cx: &mut App) -> Self {
        MenuState {
            open: None,
            context: None,
            highlight: None,
            focus: cx.focus_handle(),
            bar_bounds: Bounds::default(),
        }
    }
}

pub struct Menu {
    title: &'static str,
    entries: Vec<Entry>,
}

pub enum Entry {
    Item(Item),
    Separator,
}

pub struct Item {
    /// The label with `&` before its access key, as in Windows resource files.
    label: &'static str,
    shortcut: Option<&'static str>,
    action: Box<dyn Action>,
    enabled: bool,
    checked: Option<bool>,
}

impl Entry {
    fn item(&self) -> Option<&Item> {
        match self {
            Entry::Item(item) => Some(item),
            Entry::Separator => None,
        }
    }
}

fn item(label: &'static str, shortcut: Option<&'static str>, action: impl Action, enabled: bool) -> Entry {
    Entry::Item(Item { label, shortcut, action: Box::new(action), enabled, checked: None })
}

fn check(label: &'static str, shortcut: Option<&'static str>, action: impl Action, checked: bool, enabled: bool) -> Entry {
    Entry::Item(Item { label, shortcut, action: Box::new(action), enabled, checked: Some(checked) })
}

/// Split `"E&xit"` into `"Exit"`, the byte range of the access key (`x`), and the key.
pub fn parse_label(label: &str) -> (String, Option<(Range<usize>, char)>) {
    let mut text = String::with_capacity(label.len());
    let mut key = None;
    let mut chars = label.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '&' {
            match chars.next() {
                Some('&') => text.push('&'),
                Some(next) => {
                    if key.is_none() {
                        key = Some((text.len()..text.len() + next.len_utf8(), next.to_ascii_lowercase()));
                    }
                    text.push(next);
                }
                None => {}
            }
        } else {
            text.push(ch);
        }
    }
    (text, key)
}

fn access_key(label: &str) -> Option<char> {
    parse_label(label).1.map(|(_, key)| key)
}

/// A label with its access key underlined.
fn label_text(label: &str) -> StyledText {
    let (text, key) = parse_label(label);
    let underline = HighlightStyle {
        underline: Some(UnderlineStyle { thickness: px(1.), color: None, wavy: false }),
        ..Default::default()
    };
    StyledText::new(text).with_highlights(key.map(|(range, _)| (range, underline)))
}

impl Notepad {
    /// The menus, with each item's enabled and checked state as of now.
    pub(crate) fn menus(&self, cx: &App) -> Vec<Menu> {
        let ed = self.editor.read(cx);
        let sel = ed.has_selection();
        let has_text = !ed.text().trim().is_empty();
        let can_find = !self.find.query.read(cx).text().is_empty();
        let md = ed.mode().is_some();
        let writable = !ed.read_only();
        let format = |label, shortcut, cmd| item(label, shortcut, MarkdownCommand(cmd), self.markdown_command_enabled(cmd, cx));
        let mut format_entries = vec![check("&Word Wrap", None, ToggleWordWrap, self.settings.word_wrap, ed.mode() != Some(Mode::Visual)), item("&Font…", None, ChooseFont, true)];
        if md {
            format_entries.extend([Entry::Separator,
                item("Markdown &Toolbar", Some("F6"), FocusToolbar, true),
                check("&Visual", None, MarkdownCommand(Command::Mode(Mode::Visual)), ed.mode() == Some(Mode::Visual), !ed.is_large_markdown()),
                check("S&ource", None, MarkdownCommand(Command::Mode(Mode::Source)), ed.mode() == Some(Mode::Source), true),
                check("&Bold", Some("Ctrl+B"), editor::ToggleBold, ed.mark_active(Mark::Bold), writable),
                check("&Italic", Some("Ctrl+I"), editor::ToggleItalic, ed.mark_active(Mark::Italic), writable),
                format("&Heading 1", None, Command::Block(Block::Heading(1))),
                format("&List", None, Command::Block(Block::Bullet)),
                format("Insert Lin&k…", None, Command::Link),
                format("Insert I&mage…", None, Command::Image),
                format("Insert T&able…", None, Command::Table),
            ]);
        } else { format_entries.push(format("&Convert to Markdown Copy…", None, Command::Convert)); }
        vec![
            Menu {
                title: "&File",
                entries: vec![
                    item("&New Note", Some("Ctrl+N"), NewNote, true),
                    Entry::Separator,
                    item("&Import…", Some("Ctrl+O"), ImportNote, true),
                    item("Import with I&mages…", None, ImportWithImages, true),
                    item("&Export…", Some("Ctrl+Shift+S"), ExportNote, has_text),
                    item("Export &Plain Text…", None, ExportPlainText, md && has_text),
                    Entry::Separator,
                    item("&Rename…", Some("F2"), RenameNote, writable),
                    item("&Delete Note", None, DeleteNote, has_text && writable),
                    Entry::Separator,
                    item("&Settings…", Some("Ctrl+,"), OpenSettings, true),
                    Entry::Separator,
                    item("E&xit", Some("Ctrl+Q"), Quit, true),
                ],
            },
            Menu {
                title: "&Edit",
                entries: vec![
                    item("&Undo", Some("Ctrl+Z"), editor::Undo, ed.can_undo()),
                    item("&Redo", Some("Ctrl+Y"), editor::Redo, ed.can_redo()),
                    Entry::Separator,
                    item("Cu&t", Some("Ctrl+X"), editor::Cut, sel && writable),
                    item("&Copy", Some("Ctrl+C"), editor::Copy, sel),
                    item("&Paste", Some("Ctrl+V"), editor::Paste, writable),
                    item("Copy &Markdown", Some("Ctrl+Shift+C"), editor::CopyMarkdown, md && sel),
                    item("Paste Mar&kdown", Some("Ctrl+Shift+V"), editor::PasteMarkdown, md && writable),
                    item("De&lete", Some("Del"), editor::Delete, sel && writable),
                    Entry::Separator,
                    item("&Find…", Some("Ctrl+F"), Find, true),
                    item("Find &Next", Some("F3"), FindNext, can_find),
                    item("Find Pre&vious", Some("Shift+F3"), crate::find::FindPrevious, can_find),
                    item("R&eplace…", Some("Ctrl+H"), Replace, true),
                    item("&Go To…", Some("Ctrl+G"), GoTo, true),
                    Entry::Separator,
                    item("Select &All", Some("Ctrl+A"), editor::SelectAll, true),
                    item("Time/&Date", Some("F5"), InsertTimeDate, true),
                    Entry::Separator,
                    item("Undo Delete N&ote", None, UndoDelete, !self.trash.is_empty()),
                ],
            },
            Menu {
                title: "F&ormat",
                entries: format_entries,
            },
            Menu {
                title: "&View",
                entries: vec![
                    check("&Sidebar", Some("Ctrl+Shift+B"), ToggleSidebar, self.settings.sidebar_visible, true),
                    check("Status &Bar", None, ToggleStatusBar, self.settings.status_bar_visible, true),
                    Entry::Separator,
                    item("Zoom &In", Some("Ctrl+="), ZoomIn, self.settings.zoom < crate::settings::ZOOM_MAX),
                    item("Zoom &Out", Some("Ctrl+-"), ZoomOut, self.settings.zoom > crate::settings::ZOOM_MIN),
                    item("&Restore Default Zoom", Some("Ctrl+0"), ZoomReset, self.settings.zoom != 100),
                ],
            },
            Menu {
                title: "&Help",
                entries: vec![item("&About Notepad2", None, About, true)],
            },
        ]
    }

    /// A context menu's items.
    fn context_entries(&self, kind: ContextKind, cx: &App) -> Vec<Entry> {
        let ed = self.editor.read(cx);
        let sel = ed.has_selection();
        let has_text = !ed.text().trim().is_empty();
        match kind {
            ContextKind::Editor => vec![
                item("&Undo", Some("Ctrl+Z"), editor::Undo, ed.can_undo()),
                Entry::Separator,
                item("Cu&t", Some("Ctrl+X"), editor::Cut, sel),
                item("&Copy", Some("Ctrl+C"), editor::Copy, sel),
                item("&Paste", Some("Ctrl+V"), editor::Paste, true),
                item("&Delete", Some("Del"), editor::Delete, sel),
                Entry::Separator,
                item("Select &All", Some("Ctrl+A"), editor::SelectAll, true),
            ],
            ContextKind::Note => vec![
                item("&Rename…", Some("F2"), RenameNote, true),
                item("&Export…", Some("Ctrl+Shift+S"), ExportNote, has_text),
                Entry::Separator,
                item("&Delete", None, DeleteNote, has_text),
            ],
        }
    }

    /// The items of menu `ix` (or of the context menu).
    fn entries_of(&self, ix: usize, cx: &App) -> Vec<Entry> {
        match (ix, self.menu.context) {
            (CONTEXT_MENU, Some((kind, _))) => self.context_entries(kind, cx),
            (CONTEXT_MENU, None) => Vec::new(),
            _ => self.menus(cx).into_iter().nth(ix).map(|m| m.entries).unwrap_or_default(),
        }
    }

    // --- Opening, closing, moving ------------------------------------------------------

    pub(crate) fn open_context_menu(
        &mut self,
        kind: ContextKind,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.modal.is_some() {
            return;
        }
        self.menu.open = Some(CONTEXT_MENU);
        self.menu.context = Some((kind, position));
        self.menu.highlight = None;
        window.focus(&self.menu.focus, cx);
        // Otherwise the window's root, which tracks focus, takes it back for this click.
        window.prevent_default();
        cx.notify();
    }

    pub(crate) fn open_menu(&mut self, ix: usize, highlight_first: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_some() {
            return;
        }
        let menus = self.menus(cx);
        let ix = ix % menus.len();
        self.menu.open = Some(ix);
        self.menu.context = None;
        self.menu.highlight = if highlight_first { next_enabled(&menus[ix].entries, None, 1) } else { None };
        window.focus(&self.menu.focus, cx);
        cx.notify();
    }

    pub(crate) fn close_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.open.take().is_some() {
            self.menu.highlight = None;
            self.menu.context = None;
            if self.modal.is_none() {
                self.focus_editor(window, cx);
            }
            cx.notify();
        }
    }

    fn activate(&mut self, menu_ix: usize, item_ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let entries = self.entries_of(menu_ix, cx);
        let Some(item) = entries.get(item_ix).and_then(Entry::item) else {
            return;
        };
        if !item.enabled {
            return;
        }
        let action = item.action.boxed_clone();
        self.close_menu(window, cx);
        // The editor has focus again, so its actions reach it and the rest bubble up here.
        window.dispatch_action(action, cx);
    }

    fn menu_up(&mut self, _: &MenuUp, _: &mut Window, cx: &mut Context<Self>) {
        self.move_highlight(-1, cx);
    }

    fn menu_down(&mut self, _: &MenuDown, _: &mut Window, cx: &mut Context<Self>) {
        self.move_highlight(1, cx);
    }

    fn move_highlight(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(open) = self.menu.open else { return };
        self.menu.highlight = next_enabled(&self.entries_of(open, cx), self.menu.highlight, step);
        cx.notify();
    }

    fn menu_left(&mut self, _: &MenuLeft, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.menu.open.filter(|&o| o != CONTEXT_MENU) {
            let count = self.menus(cx).len();
            self.open_menu((open + count - 1) % count, true, window, cx);
        }
    }

    fn menu_right(&mut self, _: &MenuRight, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(open) = self.menu.open.filter(|&o| o != CONTEXT_MENU) {
            self.open_menu(open + 1, true, window, cx);
        }
    }

    fn menu_confirm(&mut self, _: &MenuConfirm, window: &mut Window, cx: &mut Context<Self>) {
        if let (Some(open), Some(item)) = (self.menu.open, self.menu.highlight) {
            self.activate(open, item, window, cx);
        }
    }

    fn menu_cancel(&mut self, _: &MenuCancel, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(window, cx);
    }

    /// A letter while a menu is open runs the item with that access key; Alt+letter
    /// switches to the menu with that key.
    fn menu_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = self.menu.open else { return };
        let ks = &event.keystroke;
        if ks.modifiers.control || ks.modifiers.platform {
            return;
        }
        let mut chars = ks.key.chars();
        let (Some(key), None) = (chars.next(), chars.next()) else { return };
        let key = key.to_ascii_lowercase();
        let menus = self.menus(cx);
        if ks.modifiers.alt {
            if let Some(ix) = menus.iter().position(|m| access_key(m.title) == Some(key)) {
                self.open_menu(ix, true, window, cx);
                cx.stop_propagation();
            }
            return;
        }
        let hit = self.entries_of(open, cx).iter().position(|e| {
            e.item().is_some_and(|i| i.enabled && access_key(i.label) == Some(key))
        });
        if let Some(ix) = hit {
            cx.stop_propagation();
            self.activate(open, ix, window, cx);
        }
    }

    fn open_file(&mut self, _: &OpenFileMenu, window: &mut Window, cx: &mut Context<Self>) {
        self.open_menu(0, true, window, cx);
    }
    fn open_edit(&mut self, _: &OpenEditMenu, window: &mut Window, cx: &mut Context<Self>) {
        self.open_menu(1, true, window, cx);
    }
    fn open_format(&mut self, _: &OpenFormatMenu, window: &mut Window, cx: &mut Context<Self>) {
        self.open_menu(2, true, window, cx);
    }
    fn open_view(&mut self, _: &OpenViewMenu, window: &mut Window, cx: &mut Context<Self>) {
        self.open_menu(3, true, window, cx);
    }
    fn open_help(&mut self, _: &OpenHelpMenu, window: &mut Window, cx: &mut Context<Self>) {
        self.open_menu(4, true, window, cx);
    }
    fn open_first(&mut self, _: &OpenFirstMenu, window: &mut Window, cx: &mut Context<Self>) {
        self.open_menu(0, true, window, cx);
    }

    /// Handlers for the actions that open menus, attached to the window's root.
    pub(crate) fn menu_openers<E: InteractiveElement>(&self, root: E, cx: &mut Context<Self>) -> E {
        root.on_action(cx.listener(Self::open_file))
            .on_action(cx.listener(Self::open_edit))
            .on_action(cx.listener(Self::open_format))
            .on_action(cx.listener(Self::open_view))
            .on_action(cx.listener(Self::open_help))
            .on_action(cx.listener(Self::open_first))
    }

    // --- Rendering -----------------------------------------------------------------------

    pub(crate) fn render_menu_bar(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *cx.theme();
        let menus = self.menus(cx);
        let open = self.menu.open;
        let entity = cx.entity();

        let titles = menus.iter().enumerate().map(|(ix, menu)| {
            let is_open = open == Some(ix);
            div()
                .id(("menu-title", ix))
                .relative()
                .h_full()
                .py(px(2.))
                .child({
                    let title = div()
                        .relative()
                        .h_full()
                        .px(px(if t.classic { 6. } else { 8. }))
                        .flex()
                        .items_center()
                        .rounded(px(t.radius_control))
                        .child(label_text(menu.title));
                    if t.classic {
                        // Windows 98: the open menu's title looks pressed in.
                        if is_open { t.bevel(title, Bevel::Thin) } else { title }
                    } else {
                        title
                            .when(is_open, |d| d.bg(t.control_hover).text_color(t.text_strong))
                            .hover(|d| d.bg(t.control_hover).text_color(t.text_strong))
                    }
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |app, _, window, cx| {
                        cx.stop_propagation();
                        if app.menu.open == Some(ix) {
                            app.close_menu(window, cx);
                        } else {
                            app.open_menu(ix, false, window, cx);
                        }
                    }),
                )
                .on_hover(cx.listener(move |app, hovered: &bool, window, cx| {
                    if *hovered && app.menu.open.is_some_and(|o| o != ix && o != CONTEXT_MENU) {
                        app.open_menu(ix, false, window, cx);
                    }
                }))
                .when(is_open, |d| d.child(self.render_dropdown(ix, &menu.entries, cx)))
        })
        .collect::<Vec<_>>();

        div()
            .id("menu-bar")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.menu.focus)
            .on_action(cx.listener(Self::menu_up))
            .on_action(cx.listener(Self::menu_down))
            .on_action(cx.listener(Self::menu_left))
            .on_action(cx.listener(Self::menu_right))
            .on_action(cx.listener(Self::menu_confirm))
            .on_action(cx.listener(Self::menu_cancel))
            .on_key_down(cx.listener(Self::menu_key))
            .relative()
            .h(px(t.height_menu_bar))
            .flex_shrink_0()
            .flex()
            .gap(px(if t.classic { 0. } else { 2. }))
            .px(px(if t.classic { 2. } else { 4. }))
            .bg(t.chrome_bg)
            .when(!t.classic, |d| d.border_b_1().border_color(t.border))
            .text_size(px(t.type_control))
            .text_color(t.text)
            .child(
                canvas(
                    move |bounds, _, cx| entity.update(cx, |app, _| app.menu.bar_bounds = bounds),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .children(titles)
    }

    fn render_dropdown(&self, menu_ix: usize, entries: &[Entry], cx: &mut Context<Self>) -> impl IntoElement + use<> {
        // Below the title, above everything else.
        div()
            .absolute()
            .left_0()
            .top_full()
            .child(deferred(anchored().child(self.render_panel(menu_ix, entries, cx))).with_priority(1))
    }

    /// The open context menu, at the pointer and kept inside the window.
    pub(crate) fn render_context_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (Some(CONTEXT_MENU), Some((kind, position))) = (self.menu.open, self.menu.context) else {
            return None;
        };
        let entries = self.context_entries(kind, cx);
        Some(
            deferred(
                anchored()
                    .position(position)
                    .snap_to_window_with_margin(px(4.))
                    .child(self.render_panel(CONTEXT_MENU, &entries, cx)),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// A menu's panel of items. A click outside it (and outside the bar, whose titles
    /// handle their own clicks) closes it.
    fn render_panel(&self, menu_ix: usize, entries: &[Entry], cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        let t = *cx.theme();
        let highlight = self.menu.highlight;
        let rows = entries.iter().enumerate().map(|(ix, entry)| match entry {
            // Classic separators are etched: a grey line over a white one.
            Entry::Separator if t.classic => div()
                .my(px(3.))
                .mx(px(1.))
                .child(div().h(px(1.)).bg(t.divider))
                .child(div().h(px(1.)).bg(gpui::white()))
                .into_any_element(),
            Entry::Separator => div()
                .my(px(4.))
                .mx(px(2.))
                .h(px(1.))
                .bg(t.divider)
                .into_any_element(),
            Entry::Item(item) => {
                let lit = highlight == Some(ix) && item.enabled;
                let text = if !item.enabled {
                    t.text_disabled
                } else if lit && t.classic {
                    t.selected_text
                } else if lit {
                    t.text_strong
                } else {
                    t.text
                };
                div()
                    .id(("menu-item", ix))
                    .h(px(t.height_menu_item))
                    .pr(px(10.))
                    .flex()
                    .items_center()
                    .rounded(px(t.radius_control))
                    .text_color(text)
                    .when(lit, |d| d.bg(t.selected_bg))
                    .on_mouse_move(cx.listener(move |app, _, _, cx| {
                        if app.menu.highlight != Some(ix) {
                            app.menu.highlight = Some(ix);
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |app, _, window, cx| app.activate(menu_ix, ix, window, cx)))
                    .child(
                        div().w(px(26.)).flex_shrink_0().flex().justify_center().when(
                            item.checked == Some(true),
                            |d| d.child(svg().path("icons/check.svg").size(px(14.)).text_color(text)),
                        ),
                    )
                    .child(div().flex_1().child(label_text(item.label)))
                    .when_some(item.shortcut, |d, shortcut| {
                        d.child(
                            div()
                                .pl(px(24.))
                                .text_size(px(t.type_meta))
                                .text_color(match (item.enabled, lit && t.classic) {
                                    (false, _) => t.text_disabled,
                                    (true, true) => t.selected_text,
                                    (true, false) if t.classic => t.text,
                                    (true, false) => t.text_fainter,
                                })
                                .child(shortcut),
                        )
                    })
                    .into_any_element()
            }
        });

        let panel = div()
            .id(("menu-panel", menu_ix))
            .relative()
            .occlude()
            .min_w(px(if menu_ix == CONTEXT_MENU { 200. } else { 220. }))
            .p(px(if t.classic { 3. } else { 4. }))
            .bg(t.panel_bg)
            .when(!t.classic, |d| d.border_1().border_color(t.divider))
            .rounded(px(t.radius_card))
            .shadow(t.drop_shadow(10., 24.))
            .font_family(t.ui_font)
            .text_size(px(t.type_control))
            .text_color(t.text)
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_down_out(cx.listener(|app, event: &gpui::MouseDownEvent, window, cx| {
                if !app.menu.bar_bounds.contains(&event.position) {
                    app.close_menu(window, cx);
                }
            }))
            .children(rows);
        t.bevel(panel, Bevel::Raised)
    }
}

/// The next enabled item after `from` in direction `step`, wrapping around.
fn next_enabled(entries: &[Entry], from: Option<usize>, step: isize) -> Option<usize> {
    let n = entries.len() as isize;
    if n == 0 {
        return None;
    }
    let mut ix = match from {
        Some(i) => i as isize,
        None if step > 0 => -1,
        None => n,
    };
    for _ in 0..n {
        ix = (ix + step).rem_euclid(n);
        if entries[ix as usize].item().is_some_and(|i| i.enabled) {
            return Some(ix as usize);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_and_access_keys() {
        assert_eq!(parse_label("E&xit"), ("Exit".into(), Some((1..2, 'x'))));
        assert_eq!(parse_label("&File"), ("File".into(), Some((0..1, 'f'))));
        assert_eq!(parse_label("Tom && Jerry"), ("Tom & Jerry".into(), None));
        assert_eq!(parse_label("Time/&Date").1.map(|k| k.1), Some('d'));
    }

    #[test]
    fn highlight_skips_separators_and_disabled_items() {
        let entries = vec![
            item("&A", None, NewNote, true),
            Entry::Separator,
            item("&B", None, NewNote, false),
            item("&C", None, NewNote, true),
        ];
        assert_eq!(next_enabled(&entries, None, 1), Some(0));
        assert_eq!(next_enabled(&entries, Some(0), 1), Some(3));
        assert_eq!(next_enabled(&entries, Some(3), 1), Some(0));
        assert_eq!(next_enabled(&entries, Some(0), -1), Some(3));
        assert_eq!(next_enabled(&entries, None, -1), Some(3));
    }

    /// Every menu and item has an access key, unique among the titles and within each menu.
    #[gpui::test]
    fn access_keys_are_unique(cx: &mut gpui::TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::store::Store::open(dir.path()).unwrap();
        let (app, cx) = cx.add_window_view(|window, cx| Notepad::new(store, Default::default(), window, cx));
        app.update(cx, |app, cx| {
            let menus = app.menus(cx);
            let unique = |labels: Vec<&str>| {
                let mut keys: Vec<char> = labels
                    .iter()
                    .map(|l| access_key(l).unwrap_or_else(|| panic!("{l} has no access key")))
                    .collect();
                let n = keys.len();
                keys.sort();
                keys.dedup();
                assert_eq!(keys.len(), n, "duplicate access key among {labels:?}");
            };
            unique(menus.iter().map(|m| m.title).collect());
            for menu in &menus {
                unique(menu.entries.iter().filter_map(Entry::item).map(|i| i.label).collect());
            }
            for kind in [ContextKind::Editor, ContextKind::Note] {
                let entries = app.context_entries(kind, cx);
                unique(entries.iter().filter_map(Entry::item).map(|i| i.label).collect());
            }
        });
    }
}
