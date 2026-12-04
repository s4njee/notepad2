//! The main window: sidebar, editor and status bar, and the note lifecycle (selecting,
//! creating, discarding blank notes, autosave).

use std::{collections::HashMap, sync::Arc, time::Duration};

use gpui::{
    Context, Entity, FocusHandle, Focusable, FontFeatures, KeyBinding, ScrollHandle, Subscription,
    Task, Window, actions, div, prelude::*, px,
};
use jiff::{Timestamp, Zoned};

use crate::{
    editor::{DocState, Editor, EditorEvent},
    store::{NoteId, Store},
    theme::{self, c, colors},
    writer::{Saved, Writer},
};

actions!(notepad, [NewNote, NextNote, PrevNote, ToggleSidebar, InsertTimeDate, Quit]);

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
    docs: HashMap<NoteId, DocState>,
    writer: Writer,
    debounce: Option<Task<()>>,
    retry: Option<Task<()>>,
    failures: usize,
    pub(crate) status: SaveStatus,
    pub(crate) sidebar_visible: bool,
    pub(crate) sidebar_scroll: ScrollHandle,
    pub(crate) line_col: (usize, usize),
    window_title: String,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
    _saved: Task<()>,
}

impl Notepad {
    pub fn new(store: Store, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut store = store;
        let current = match store.notes().first() {
            Some(note) => note.meta.id.clone(),
            None => store.create(Timestamp::now()),
        };
        let editor = cx.new(Editor::new);
        let text = store.get(&current).map(|n| n.text.clone()).unwrap_or_default();
        editor.update(cx, |e, cx| e.swap_doc(DocState::new(text), cx));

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
            sidebar_visible: true,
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
                let text = self.editor.read(cx).text().to_owned();
                if self.store.set_text(&self.current, &text, Timestamp::now()) {
                    self.schedule_save(cx);
                }
            }
            EditorEvent::CursorMoved => {
                self.line_col = self.editor.read(cx).line_col();
            }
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
        let next = self.docs.remove(&id).unwrap_or_else(|| {
            DocState::new(self.store.get(&id).map(|n| n.text.clone()).unwrap_or_default())
        });
        let previous = self.editor.update(cx, |e, cx| e.swap_doc(next, cx));
        let left = std::mem::replace(&mut self.current, id);
        self.leave(left, previous);

        self.status = match self.store.get(&self.current) {
            Some(n) if n.is_dirty() => SaveStatus::Saving,
            Some(n) if !n.is_blank() => SaveStatus::Saved(n.meta.updated),
            _ => SaveStatus::Idle,
        };
        self.line_col = self.editor.read(cx).line_col();
        self.focus_editor(window, cx);
        cx.notify();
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
        self.sidebar_scroll.scroll_to_item(0);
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

    /// Flush everything to disk before the app exits.
    pub fn shutdown(&mut self, cx: &mut Context<Self>) {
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
        self.sidebar_visible = !self.sidebar_visible;
        cx.notify();
    }

    fn insert_time_date(&mut self, _: &InsertTimeDate, _: &mut Window, cx: &mut Context<Self>) {
        let stamp = Zoned::now().strftime("%H:%M %-d %b %Y").to_string();
        self.editor.update(cx, |e, cx| e.insert(&stamp, cx));
    }

    fn quit(&mut self, _: &Quit, _: &mut Window, cx: &mut Context<Self>) {
        self.shutdown(cx);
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

        div()
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::new_note_action))
            .on_action(cx.listener(Self::next_note))
            .on_action(cx.listener(Self::prev_note))
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_action(cx.listener(Self::insert_time_date))
            .on_action(cx.listener(Self::quit))
            .size_full()
            .flex()
            .flex_col()
            .bg(c(colors::BG_APP))
            .font_family(theme::SANS)
            .text_color(c(colors::TEXT_BODY))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .when(self.sidebar_visible, |row| {
                        row.child(self.render_sidebar(cx))
                            .child(div().w(px(1.)).h_full().bg(c(colors::BORDER_DEFAULT)))
                    })
                    .child(div().flex_1().min_w_0().h_full().child(self.editor.clone())),
            )
            .child(self.render_status_bar())
    }
}
