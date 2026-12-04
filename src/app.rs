//! The main window: sidebar, editor and status bar, and the note lifecycle (selecting,
//! creating, discarding blank notes, autosave).

use std::{collections::HashMap, sync::Arc, time::Duration};

use gpui::{
    Context, Entity, FocusHandle, Focusable, FontFeatures, KeyBinding, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, ScrollHandle, SharedString, Subscription, Task, Window, WindowBounds,
    actions, div, prelude::*, px,
};
use jiff::Timestamp;

use crate::{
    dialog::{FieldDialog, Modal},
    editor::{DocState, Editor, EditorEvent},
    find::FindBar,
    font_dialog::FontDialog,
    menu_bar::{ContextKind, MenuState},
    settings::{self, SavedWindow, Settings},
    store::{NoteId, Store, Trashed},
    theme::{self, c, colors},
    writer::{Saved, Writer},
};

actions!(
    notepad,
    [
        NewNote,
        NextNote,
        PrevNote,
        ToggleSidebar,
        ToggleStatusBar,
        InsertTimeDate,
        Quit,
        About,
        Find,
        FindNext,
        Replace,
        GoTo,
        ToggleWordWrap,
        ChooseFont,
        ZoomIn,
        ZoomOut,
        ZoomReset,
        ImportNote,
        ExportNote,
        RenameNote,
        DeleteNote,
        UndoDelete,
    ]
);

pub const KEY_CONTEXT: &str = "Notepad";

pub fn key_bindings() -> Vec<KeyBinding> {
    let ctx = Some(KEY_CONTEXT);
    vec![
        KeyBinding::new("ctrl-n", NewNote, ctx),
        KeyBinding::new("ctrl-tab", NextNote, ctx),
        KeyBinding::new("ctrl-pagedown", NextNote, ctx),
        KeyBinding::new("ctrl-shift-tab", PrevNote, ctx),
        KeyBinding::new("ctrl-pageup", PrevNote, ctx),
        KeyBinding::new("ctrl-b", ToggleSidebar, ctx),
        KeyBinding::new("f5", InsertTimeDate, ctx),
        KeyBinding::new("ctrl-q", Quit, ctx),
        KeyBinding::new("ctrl-f", Find, ctx),
        KeyBinding::new("f3", FindNext, ctx),
        KeyBinding::new("ctrl-h", Replace, ctx),
        KeyBinding::new("ctrl-g", GoTo, ctx),
        KeyBinding::new("ctrl-=", ZoomIn, ctx),
        KeyBinding::new("ctrl-+", ZoomIn, ctx),
        KeyBinding::new("ctrl-shift-=", ZoomIn, ctx),
        KeyBinding::new("ctrl--", ZoomOut, ctx),
        KeyBinding::new("ctrl-0", ZoomReset, ctx),
        KeyBinding::new("ctrl-o", ImportNote, ctx),
        KeyBinding::new("ctrl-shift-s", ExportNote, ctx),
        KeyBinding::new("f2", RenameNote, ctx),
    ]
}

/// How long typing must pause before a save.
pub const DEBOUNCE: Duration = Duration::from_millis(750);
/// Retry delays after a failed save; the last repeats.
const RETRY: [Duration; 4] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(30),
];

#[derive(Clone, Debug, PartialEq)]
pub enum SaveStatus {
    /// Nothing typed yet in this note.
    Idle,
    Saving,
    Saved(Timestamp),
    Failed(String),
}

pub struct Notepad {
    pub(crate) store: Store,
    pub(crate) current: NoteId,
    pub(crate) editor: Entity<Editor>,
    /// Editing state (caret, scroll, undo) of notes other than the current one.
    pub(crate) docs: HashMap<NoteId, DocState>,
    pub(crate) writer: Writer,
    pub(crate) debounce: Option<Task<()>>,
    retry: Option<Task<()>>,
    failures: usize,
    pub(crate) status: SaveStatus,
    pub(crate) settings: Settings,
    pub(crate) menu: MenuState,
    pub(crate) modal: Option<Modal>,
    /// Focus for a dialog's panel when no field in it has focus.
    pub(crate) dialog_focus: FocusHandle,
    pub(crate) find: FindBar,
    pub(crate) go_to: FieldDialog,
    pub(crate) rename: FieldDialog,
    pub(crate) font_dialog: Option<FontDialog>,
    /// Notes deleted this session, last on top, with their editing state (Undo Delete).
    pub(crate) trash: Vec<(Trashed, DocState)>,
    /// A message in the status bar (Deleted…, Exported…) until the next edit or switch.
    pub(crate) notice: Option<SharedString>,
    /// A splitter drag: where it started and the sidebar's width then.
    sidebar_drag: Option<(Pixels, f32)>,
    /// Scroll the sidebar to the current note on the next render.
    pub(crate) reveal_current: bool,
    /// A press on the title bar that becomes a window move once the mouse moves.
    pub(crate) title_drag: bool,
    pub(crate) sidebar_scroll: ScrollHandle,
    pub(crate) line_col: (usize, usize),
    window_title: String,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
    _saved: Task<()>,
}

impl Notepad {
    pub fn new(store: Store, settings: Settings, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut store = store;
        let current = match store.notes().first() {
            Some(note) => note.meta.id.clone(),
            None => store.create(Timestamp::now()),
        };
        let editor = cx.new(Editor::new);
        let text = store.get(&current).map(|n| n.text.clone()).unwrap_or_default();
        editor.update(cx, |e, cx| {
            e.swap_doc(DocState::new(text), cx);
            e.set_wrap(settings.word_wrap, cx);
            e.set_font(settings.font_family.clone(), px(settings.editor_px()), cx);
        });
        let find = FindBar::new(cx);
        let (go_to, go_to_sub) = FieldDialog::new("Line number", Modal::GoTo, window, cx);
        let (rename, rename_sub) = FieldDialog::new("Name", Modal::Rename, window, cx);

        let (writer, saved) = Writer::spawn();
        let saved = cx.spawn(async move |this, cx| {
            while let Ok(saved) = saved.recv().await {
                if this.update(cx, |app, cx| app.on_saved(saved, cx)).is_err() {
                    break;
                }
            }
        });

        let subscriptions = vec![
            cx.subscribe(&editor, |app, _, event: &EditorEvent, cx| app.on_editor_event(*event, cx)),
            cx.subscribe_in(&find.query, window, |app, field, event: &EditorEvent, window, cx| {
                app.on_find_field_event(field, *event, window, cx)
            }),
            cx.subscribe_in(&find.replacement, window, |app, field, event: &EditorEvent, window, cx| {
                app.on_find_field_event(field, *event, window, cx)
            }),
            go_to_sub,
            rename_sub,
            cx.observe_window_bounds(window, |app, window, _| app.track_window(window)),
            cx.observe_window_activation(window, |app, window, cx| {
                if !window.is_window_active() {
                    app.flush(cx);
                }
            }),
        ];

        let status = match store.get(&current) {
            Some(note) if !note.is_blank() => SaveStatus::Saved(note.meta.updated),
            _ => SaveStatus::Idle,
        };
        Notepad {
            store,
            current,
            editor,
            docs: HashMap::new(),
            writer,
            debounce: None,
            retry: None,
            failures: 0,
            status,
            settings,
            menu: MenuState::new(cx),
            modal: None,
            dialog_focus: cx.focus_handle(),
            find,
            go_to,
            rename,
            font_dialog: None,
            trash: Vec::new(),
            notice: None,
            sidebar_drag: None,
            reveal_current: false,
            title_drag: false,
            sidebar_scroll: ScrollHandle::new(),
            line_col: (1, 1),
            window_title: String::new(),
            focus: cx.focus_handle(),
            _subscriptions: subscriptions,
            _saved: saved,
        }
    }

    pub fn title(&self) -> &str {
        match self.store.get(&self.current).map(|n| n.title()) {
            Some(t) if !t.is_empty() => t,
            _ => "Untitled",
        }
    }

    // --- Autosave ------------------------------------------------------------------------

    fn on_editor_event(&mut self, event: EditorEvent, cx: &mut Context<Self>) {
        match event {
            EditorEvent::Changed => {
                self.notice = None;
                let text = self.editor.read(cx).text().to_owned();
                if self.store.set_text(&self.current, &text, Timestamp::now()) {
                    self.schedule_save(cx);
                }
                self.refresh_matches(cx);
            }
            EditorEvent::CursorMoved => {
                self.line_col = self.editor.read(cx).line_col();
            }
            EditorEvent::Zoom(step) => self.zoom(step, cx),
            // Only single-line fields send these.
            EditorEvent::Submit { .. } | EditorEvent::TabOut { .. } => {}
        }
        cx.notify();
    }

    /// Save the current note once typing pauses for [`DEBOUNCE`].
    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        self.status = SaveStatus::Saving;
        let id = self.current.clone();
        self.debounce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DEBOUNCE).await;
            let _ = this.update(cx, |app, _| {
                app.debounce = None;
                app.save_now(&id);
            });
        }));
    }

    fn save_now(&mut self, id: &NoteId) {
        self.writer.save(self.store.save_job(id));
    }

    /// Save any pending edit to the current note right away (switching notes, losing
    /// focus, quitting).
    pub fn flush(&mut self, _: &mut Context<Self>) {
        if self.debounce.take().is_some() {
            let id = self.current.clone();
            self.save_now(&id);
        }
    }

    fn on_saved(&mut self, saved: Saved, cx: &mut Context<Self>) {
        match saved.result {
            Ok(()) => {
                self.store.mark_saved(&saved.id, saved.revision);
                self.failures = 0;
                self.retry = None;
                if saved.id == self.current
                    && self.debounce.is_none()
                    && let Some(note) = self.store.get(&saved.id)
                    && !note.is_dirty()
                {
                    self.status = if note.is_blank() {
                        SaveStatus::Idle
                    } else {
                        SaveStatus::Saved(note.meta.updated)
                    };
                }
            }
            Err(message) => {
                // Keep the text in memory and try again with backoff.
                self.status = SaveStatus::Failed(message);
                let delay = RETRY[self.failures.min(RETRY.len() - 1)];
                self.failures += 1;
                let id = saved.id;
                self.retry = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(delay).await;
                    let _ = this.update(cx, |app, _| {
                        if app.store.get(&id).is_some_and(|n| n.is_dirty()) {
                            app.save_now(&id);
                        }
                    });
                }));
            }
        }
        cx.notify();
    }

    // --- Notes ---------------------------------------------------------------------------

    pub fn select(&mut self, id: NoteId, window: &mut Window, cx: &mut Context<Self>) {
        if id == self.current || self.store.get(&id).is_none() {
            self.focus_editor(window, cx);
            return;
        }
        self.flush(cx);
        self.notice = None;
        let next = self.docs.remove(&id).unwrap_or_else(|| {
            DocState::new(self.store.get(&id).map(|n| n.text.clone()).unwrap_or_default())
        });
        let previous = self.editor.update(cx, |e, cx| e.swap_doc(next, cx));
        let left = std::mem::replace(&mut self.current, id);
        self.leave(left, previous);
        self.after_switch(window, cx);
    }

    /// Bring the status bar, find matches and focus up to date with a newly opened note.
    pub(crate) fn after_switch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.status = match self.store.get(&self.current) {
            Some(n) if n.is_dirty() => SaveStatus::Saving,
            Some(n) if !n.is_blank() => SaveStatus::Saved(n.meta.updated),
            _ => SaveStatus::Idle,
        };
        self.stamp_log(cx);
        self.line_col = self.editor.read(cx).line_col();
        self.refresh_matches(cx);
        self.focus_editor(window, cx);
        cx.notify();
    }

    /// Once the window is up: stamp a `.LOG` note and put the caret in the editor.
    pub fn on_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stamp_log(cx);
        self.focus_editor(window, cx);
    }

    pub(crate) fn scroll_sidebar_to_current(&mut self) {
        self.reveal_current = true;
    }

    /// Put away the note being left: a blank one is discarded (and its file, if it had
    /// one, removed); any other keeps its editing state for when it's opened again.
    fn leave(&mut self, id: NoteId, doc: DocState) {
        if self.store.get(&id).is_some_and(|n| n.is_blank()) {
            self.store.forget(&id);
            self.save_now(&id);
        } else {
            self.docs.insert(id, doc);
        }
    }

    pub fn new_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Already on an empty note: just go to it rather than piling up blank ones.
        if self.store.get(&self.current).is_some_and(|n| n.is_blank()) {
            self.focus_editor(window, cx);
            return;
        }
        let id = self.store.create(Timestamp::now());
        self.select(id, window, cx);
        self.scroll_sidebar_to_current();
    }

    fn step(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let notes = self.store.notes();
        if notes.is_empty() {
            return;
        }
        let ix = self.store.position(&self.current).unwrap_or(0) as isize;
        let next = (ix + delta).rem_euclid(notes.len() as isize) as usize;
        let id = notes[next].meta.id.clone();
        self.select(id, window, cx);
    }

    pub fn focus_editor(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.editor.focus_handle(cx), cx);
    }

    // --- Settings ------------------------------------------------------------------------

    /// Queue settings.json for writing (behind any note saves).
    pub(crate) fn save_settings(&self) {
        self.writer.write(Settings::path(self.store.dir()), self.settings.to_json());
    }

    pub(crate) fn apply_font(&mut self, cx: &mut Context<Self>) {
        let (family, size) = (self.settings.font_family.clone(), px(self.settings.editor_px()));
        self.editor.update(cx, |e, cx| e.set_font(family, size, cx));
    }

    fn zoom(&mut self, step: i32, cx: &mut Context<Self>) {
        let before = self.settings.zoom;
        self.settings.step_zoom(step);
        if self.settings.zoom != before {
            self.apply_font(cx);
            self.save_settings();
        }
        cx.notify();
    }

    /// Note the window's size and position. While maximized, the size and position kept
    /// are the last ones it had unmaximized, so it can restore to them next time.
    fn track_window(&mut self, window: &Window) {
        // The position is the window's own (as it is given when opening one); the size
        // leaves out the shadow inset, which opening a window adds back.
        let origin = window.window_bounds().get_bounds().origin;
        let (bounds, maximized) = match window.inner_window_bounds() {
            WindowBounds::Windowed(b) => (b, false),
            WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b) => (b, true),
        };
        let fresh = SavedWindow {
            x: f32::from(origin.x),
            y: f32::from(origin.y),
            width: f32::from(bounds.size.width),
            height: f32::from(bounds.size.height),
            maximized,
        };
        self.settings.window = Some(match self.settings.window {
            Some(last) if maximized => SavedWindow { maximized: true, ..last },
            _ => fresh,
        });
    }

    /// Save the window's size and position for next time.
    fn remember_window(&mut self, window: &Window) {
        self.track_window(window);
        self.save_settings();
    }

    /// Flush everything to disk before the app exits.
    pub fn shutdown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.remember_window(window);
        self.flush(cx);
        let id = self.current.clone();
        if self.store.get(&id).is_some_and(|n| n.is_blank()) {
            self.store.forget(&id);
            self.save_now(&id);
        }
        if !self.writer.flush(Duration::from_secs(3)) {
            tracing::warn!("some notes may not have been saved before quitting");
        }
    }

    // --- Actions -------------------------------------------------------------------------

    fn new_note_action(&mut self, _: &NewNote, window: &mut Window, cx: &mut Context<Self>) {
        self.new_note(window, cx);
    }

    fn next_note(&mut self, _: &NextNote, window: &mut Window, cx: &mut Context<Self>) {
        self.step(1, window, cx);
    }

    fn prev_note(&mut self, _: &PrevNote, window: &mut Window, cx: &mut Context<Self>) {
        self.step(-1, window, cx);
    }

    fn toggle_sidebar(&mut self, _: &ToggleSidebar, _: &mut Window, cx: &mut Context<Self>) {
        self.settings.sidebar_visible = !self.settings.sidebar_visible;
        self.save_settings();
        cx.notify();
    }

    fn toggle_status_bar(&mut self, _: &ToggleStatusBar, _: &mut Window, cx: &mut Context<Self>) {
        self.settings.status_bar_visible = !self.settings.status_bar_visible;
        self.save_settings();
        cx.notify();
    }

    fn toggle_word_wrap(&mut self, _: &ToggleWordWrap, _: &mut Window, cx: &mut Context<Self>) {
        self.settings.word_wrap = !self.settings.word_wrap;
        let wrap = self.settings.word_wrap;
        self.editor.update(cx, |e, cx| e.set_wrap(wrap, cx));
        self.save_settings();
        cx.notify();
    }

    fn insert_time_date(&mut self, _: &InsertTimeDate, _: &mut Window, cx: &mut Context<Self>) {
        let stamp = crate::notes::time_date_stamp();
        self.editor.update(cx, |e, cx| e.insert(&stamp, cx));
    }

    // --- Sidebar splitter ----------------------------------------------------------------

    fn start_sidebar_drag(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if event.click_count >= 2 {
            self.settings.sidebar_width = settings::SIDEBAR_DEFAULT;
            self.save_settings();
            cx.notify();
        } else {
            self.sidebar_drag = Some((event.position.x, self.settings.sidebar_width));
        }
    }

    fn drag_sidebar(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some((start_x, start_width)) = self.sidebar_drag else { return };
        if event.pressed_button != Some(MouseButton::Left) {
            self.end_sidebar_drag(cx);
            return;
        }
        let width = (start_width + f32::from(event.position.x - start_x))
            .clamp(settings::SIDEBAR_MIN, settings::SIDEBAR_MAX)
            .round();
        if width != self.settings.sidebar_width {
            self.settings.sidebar_width = width;
            cx.notify();
        }
    }

    fn end_sidebar_drag(&mut self, cx: &mut Context<Self>) {
        if self.sidebar_drag.take().is_some() {
            self.save_settings();
            cx.notify();
        }
    }

    fn quit(&mut self, _: &Quit, window: &mut Window, cx: &mut Context<Self>) {
        self.shutdown(window, cx);
        cx.quit();
    }
}

/// Tabular figures, so timestamps and Ln/Col don't jitter.
pub fn tabular() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}

impl Focusable for Notepad {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Notepad {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = format!("{} - Notepad2", self.title());
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }

        let client_decorated = matches!(window.window_decorations(), gpui::Decorations::Client { .. });
        // While a dialog is up, the window's own shortcuts are off (it is modal).
        let root = div()
            .when(self.modal.is_none(), |d| d.key_context(KEY_CONTEXT))
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::new_note_action))
            .on_action(cx.listener(Self::next_note))
            .on_action(cx.listener(Self::prev_note))
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_action(cx.listener(Self::toggle_status_bar))
            .on_action(cx.listener(Self::insert_time_date))
            .on_action(cx.listener(Self::quit))
            .on_action(cx.listener(Self::show_about))
            .on_action(cx.listener(Self::toggle_word_wrap))
            .on_action(cx.listener(Self::go_to_action))
            .on_action(cx.listener(Self::choose_font))
            .on_action(cx.listener(|app, _: &ZoomIn, _, cx| app.zoom(1, cx)))
            .on_action(cx.listener(|app, _: &ZoomOut, _, cx| app.zoom(-1, cx)))
            .on_action(cx.listener(|app, _: &ZoomReset, _, cx| app.zoom(0, cx)));
        let root = self.find_handlers(root, cx);
        let root = self.note_handlers(root, cx);
        let root = self.dialog_handlers(root, cx);
        let find_bar = self.find.open.then(|| self.render_find_bar(window, cx));
        let modal = self.render_modal(window, cx);
        let context_menu = self.render_context_menu(cx);
        let dragging = self.sidebar_drag.is_some();
        let content = self
            .menu_openers(root, cx)
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(c(colors::BG_APP))
            .font_family(theme::SANS)
            .text_color(c(colors::TEXT_BODY))
            .on_mouse_move(cx.listener(Self::drag_sidebar))
            .on_mouse_up(MouseButton::Left, cx.listener(|app, _, _, cx| app.end_sidebar_drag(cx)))
            .when(dragging, |d| d.cursor_col_resize())
            .when(client_decorated, |d| d.child(self.render_title_bar(window, cx)))
            .child(self.render_menu_bar(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(self.settings.sidebar_visible, |row| {
                        row.child(self.render_sidebar(cx)).child(
                            // The border, with a grip for resizing over the sidebar's edge
                            // (the editor, drawn later, would cover anything to its right).
                            div().relative().w(px(1.)).h_full().bg(c(colors::BORDER_DEFAULT)).child(
                                div()
                                    .id("sidebar-splitter")
                                    .absolute()
                                    .top_0()
                                    .bottom_0()
                                    .left(px(-5.))
                                    .w(px(6.))
                                    .cursor_col_resize()
                                    .on_mouse_down(MouseButton::Left, cx.listener(Self::start_sidebar_drag)),
                            ),
                        )
                    })
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(|app, event: &MouseDownEvent, window, cx| {
                                    app.open_context_menu(ContextKind::Editor, event.position, window, cx)
                                }),
                            )
                            .child(self.editor.clone())
                            .children(find_bar),
                    ),
            )
            .when(self.settings.status_bar_visible, |d| d.child(self.render_status_bar()))
            .children(context_menu)
            .children(modal)
            .into_any_element();
        self.render_frame(content, window)
    }
}