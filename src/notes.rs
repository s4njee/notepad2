//! Whole-note operations: delete to the trash (and Undo Delete), Import, Export, Rename,
//! and the `.LOG` stamp.

use std::path::PathBuf;

use gpui::{Context, Focusable, PathPromptOptions, SharedString, Window, div, prelude::*};
use jiff::{Timestamp, Zoned};

use crate::{
    app::{DeleteNote, ExportNote, ImportNote, Notepad, RenameNote, UndoDelete},
    dialog::{self, Modal},
    editor::DocState,
    store::{self, IMPORT_LIMIT, decode_text, export_file_name, title_range, write_atomic},
    theme::{c, colors},
};

/// The stamp F5 inserts and `.LOG` notes get on opening: `14:05 4 Dec 2026`.
pub fn time_date_stamp() -> String {
    Zoned::now().strftime("%H:%M %-d %b %Y").to_string()
}

/// Whether a note keeps a log: its first line is exactly `.LOG`, as in Notepad.
pub fn is_log(text: &str) -> bool {
    text.lines().next().is_some_and(|l| l.trim_end() == ".LOG")
}

/// Quote a title for a status message, shortened if long.
fn quoted(title: &str) -> String {
    let title = if title.is_empty() { "Untitled" } else { title };
    match title.char_indices().nth(40) {
        Some((cut, _)) => format!("“{}…”", title[..cut].trim_end()),
        None => format!("“{title}”"),
    }
}

impl Notepad {
    /// Show a message in the status bar until the next edit or note switch.
    pub(crate) fn notify_user(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.notice = Some(message.into());
        cx.notify();
    }

    // --- Delete and Undo Delete ----------------------------------------------------------

    /// Move the current note to the trash and open its neighbour (the next older note,
    /// else the newer one, else a new blank note).
    pub(crate) fn delete_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.current.clone();
        let Some(ix) = self.store.position(&id) else { return };
        if self.store.notes()[ix].is_blank() {
            return;
        }
        // The trash copy is taken from memory, so a pending save is no longer needed.
        self.debounce = None;
        let notes = self.store.notes();
        let neighbour = notes.get(ix + 1).or_else(|| ix.checked_sub(1).and_then(|i| notes.get(i)));
        let neighbour = neighbour.map(|n| n.meta.id.clone());

        let trashed = self.store.trash(&id).expect("note exists");
        let (txt, json) = self.store.trash_paths(&id);
        self.writer.write(txt, trashed.text.clone());
        self.writer.write(json, trashed.meta_json(Timestamp::now()));
        // Removes the note's file and rewrites the index, after the trash copy is written.
        self.writer.save(self.store.save_job(&id));

        let next = neighbour.unwrap_or_else(|| self.store.create(Timestamp::now()));
        let next_doc = self.docs.remove(&next).unwrap_or_else(|| {
            DocState::new(self.store.get(&next).map(|n| n.text.clone()).unwrap_or_default())
        });
        let doc = self.editor.update(cx, |e, cx| e.swap_doc(next_doc, cx));
        self.current = next;
        let title = store::title_of(&trashed.text).to_owned();
        self.trash.push((trashed, doc));
        self.after_switch(window, cx);
        self.notify_user(format!("Deleted {}. Edit → Undo Delete Note brings it back.", quoted(&title)), cx);
    }

    fn delete_action(&mut self, _: &DeleteNote, window: &mut Window, cx: &mut Context<Self>) {
        self.delete_current(window, cx);
    }

    /// Bring back the note deleted last, with its undo history.
    fn undo_delete(&mut self, _: &UndoDelete, window: &mut Window, cx: &mut Context<Self>) {
        let Some((trashed, doc)) = self.trash.pop() else { return };
        let (txt, json) = self.store.trash_paths(&trashed.meta.id);
        let title = store::title_of(&trashed.text).to_owned();
        let id = self.store.restore(trashed);
        self.writer.save(self.store.save_job(&id));
        self.writer.remove(txt);
        self.writer.remove(json);
        self.docs.insert(id.clone(), doc);
        self.select(id, window, cx);
        self.scroll_sidebar_to_current();
        self.notify_user(format!("Restored {}.", quoted(&title)), cx);
    }

    // --- Import and Export ---------------------------------------------------------------

    fn import(&mut self, _: &ImportNote, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Import".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let paths = match paths.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Err(e)) => {
                    let _ = this.update(cx, |app, cx| app.notify_user(format!("Couldn't open the file chooser: {e}"), cx));
                    return;
                }
                _ => return,
            };
            let read = cx
                .background_spawn(async move {
                    paths.into_iter().map(|path| {
                        let result = read_text_file(&path);
                        (path, result)
                    }).collect::<Vec<_>>()
                })
                .await;
            let _ = this.update_in(cx, |app, window, cx| app.finish_import(read, window, cx));
        })
        .detach();
    }

    fn finish_import(&mut self, read: Vec<(PathBuf, Result<String, String>)>, window: &mut Window, cx: &mut Context<Self>) {
        let mut imported = Vec::new();
        let mut failed = Vec::new();
        for (path, result) in read {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if let Some(parent) = path.parent() {
                self.settings.last_dir = Some(parent.to_owned());
            }
            match result {
                Ok(text) if text.trim().is_empty() => failed.push(format!("{name} is empty")),
                Ok(text) => {
                    let id = self.store.create(Timestamp::now());
                    self.store.set_text(&id, &text, Timestamp::now());
                    self.writer.save(self.store.save_job(&id));
                    imported.push(id);
                }
                Err(e) => failed.push(format!("{name}: {e}")),
            }
        }
        self.save_settings();
        let message = match (imported.len(), failed.first()) {
            (_, Some(first)) => format!("Couldn't import {first}{}", if failed.len() > 1 { format!(" (and {} more)", failed.len() - 1) } else { String::new() }),
            (1, None) => "Imported 1 note.".into(),
            (n, None) => format!("Imported {n} notes."),
        };
        // Open the first one imported; they all sort to the top.
        if let Some(id) = imported.first().cloned() {
            self.select(id, window, cx);
            self.scroll_sidebar_to_current();
        }
        self.notify_user(message, cx);
    }

    fn export(&mut self, _: &ExportNote, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.store.get(&self.current).filter(|n| !n.is_blank()) else { return };
        let text = note.text.clone();
        let name = export_file_name(note.title());
        let dir = self
            .settings
            .last_dir
            .clone()
            .filter(|d| d.is_dir())
            .or_else(dirs::document_dir)
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        let path = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let path = match path.await {
                Ok(Ok(Some(path))) => path,
                Ok(Err(e)) => {
                    let _ = this.update(cx, |app, cx| app.notify_user(format!("Couldn't open the file chooser: {e}"), cx));
                    return;
                }
                _ => return,
            };
            let written = path.clone();
            let result = cx.background_spawn(async move { write_atomic(&written, text.as_bytes()) }).await;
            let _ = this.update(cx, |app, cx| {
                let shown = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                match result {
                    Ok(()) => {
                        app.settings.last_dir = path.parent().map(|p| p.to_owned());
                        app.save_settings();
                        app.notify_user(format!("Exported to {shown}."), cx);
                    }
                    Err(e) => app.notify_user(format!("Couldn't export to {shown}: {e}"), cx),
                }
            });
        })
        .detach();
    }

    // --- Rename --------------------------------------------------------------------------

    fn rename_action(&mut self, _: &RenameNote, window: &mut Window, cx: &mut Context<Self>) {
        let title = store::title_of(self.editor.read(cx).text()).to_owned();
        self.rename.error = None;
        self.rename.field.update(cx, |f, cx| f.set_field_text(&title, cx));
        self.open_modal(Modal::Rename, window, cx);
        window.focus(&self.rename.field.focus_handle(cx), cx);
    }

    /// Replace the note's first line with the new name, as one undoable edit.
    pub(crate) fn rename_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.rename.field.read(cx).text().trim().to_owned();
        if name.is_empty() {
            self.rename.error = Some("Type a name.".into());
            cx.notify();
            return;
        }
        self.editor.update(cx, |e, cx| {
            let text = e.text();
            let range = title_range(text);
            let with = if text.trim().is_empty() { format!("{name}\n") } else { name.clone() };
            let range = if text.trim().is_empty() { 0..text.len() } else { range };
            e.replace_range(range, &with, cx);
        });
        self.close_modal(window, cx);
    }

    pub(crate) fn render_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let focused = self.rename.field.focus_handle(cx).is_focused(window);
        dialog::panel("rename", &self.dialog_focus, 340., "Rename Note")
            .child(div().text_color(c(colors::TEXT_MUTED)).child("The name is the note's first line."))
            .child(dialog::field(focused).child(self.rename.field.clone()))
            .child(dialog::error_line(self.rename.error.clone()))
            .child(
                dialog::footer()
                    .child(
                        dialog::button("rename-ok", "Rename", true)
                            .on_click(cx.listener(|app, _, window, cx| app.rename_submit(window, cx))),
                    )
                    .child(
                        dialog::button("rename-cancel", "Cancel", false)
                            .on_click(cx.listener(|app, _, window, cx| app.close_modal(window, cx))),
                    ),
            )
    }

    // --- .LOG ------------------------------------------------------------------------------

    /// A note whose first line is `.LOG` gets the time and date added at the end each
    /// time it is opened, with the caret after it, ready to type.
    pub(crate) fn stamp_log(&mut self, cx: &mut Context<Self>) {
        self.editor.update(cx, |e, cx| {
            if !is_log(e.text()) {
                return;
            }
            let len = e.text().len();
            let sep = if e.text().ends_with('\n') { "" } else { "\n" };
            e.select_range(len..len, cx);
            e.insert(&format!("{sep}{}\n", time_date_stamp()), cx);
        });
    }

    pub(crate) fn note_handlers<E: InteractiveElement>(&self, root: E, cx: &mut Context<Self>) -> E {
        root.on_action(cx.listener(Self::delete_action))
            .on_action(cx.listener(Self::undo_delete))
            .on_action(cx.listener(Self::import))
            .on_action(cx.listener(Self::export))
            .on_action(cx.listener(Self::rename_action))
    }
}

/// Read a file for Import, refusing huge and binary ones.
fn read_text_file(path: &std::path::Path) -> Result<String, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > IMPORT_LIMIT {
        return Err(format!("it is larger than {} MB", IMPORT_LIMIT / 1024 / 1024));
    }
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    decode_text(&bytes).map_err(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_notes() {
        assert!(is_log(".LOG\nfirst entry"));
        assert!(is_log(".LOG"));
        assert!(is_log(".LOG \r\n"));
        assert!(!is_log(".log\n"));
        assert!(!is_log("x\n.LOG"));
        assert!(!is_log(".LOGBOOK"));
    }

    #[test]
    fn quotes_titles() {
        assert_eq!(quoted(""), "“Untitled”");
        assert_eq!(quoted("Groceries"), "“Groceries”");
        assert_eq!(quoted(&"a".repeat(50)), format!("“{}…”", "a".repeat(40)));
    }
}
