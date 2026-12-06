//! Whole-note operations: delete to the trash (and Undo Delete), Import, Export, Rename,
//! and the `.LOG` stamp.

use std::path::PathBuf;

use gpui::{Context, Focusable, PathPromptOptions, SharedString, Window, div, prelude::*};
use jiff::{Timestamp, Zoned};

use crate::{
    app::{DeleteNote, ExportNote, ExportPlainText, ImportNote, ImportWithImages, Notepad, RenameNote, UndoDelete},
    dialog::{self, Modal},
    editor::DocState,
    markdown::{self, Mode, Projection},
    store::{self, IMPORT_LIMIT, NoteFormat, decode_markdown, decode_text, export_file_name, title_range, write_atomic},
    theme::ActiveTheme,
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
        self.flush(cx);
        let Some(trashed) = self.store.trash_copy(&id) else { return; };
        let title = self.store.get(&id).map_or(String::new(), |n| n.title().to_owned());
        self.debounce = None;
        let notes = self.store.notes();
        let neighbour = notes.get(ix + 1).or_else(|| ix.checked_sub(1).and_then(|i| notes.get(i)));
        let neighbour = neighbour.map(|n| n.meta.id.clone());

        let (txt, json) = self.store.trash_paths_for(&id, trashed.format);
        let mut remove = self.store.save_job(&id);
        remove.text = None;
        remove.index_json = self.store.index_json_without(Some(&id));
        if let Err(error) = self.writer.trash([(txt, trashed.text.clone()), (json, trashed.meta_json(Timestamp::now()))], remove) {
            self.writer.save(self.store.save_job(&id));
            self.notify_user(format!("Couldn't move note to Trash: {error}"), cx);
            return;
        }
        self.store.forget(&id);

        let next = neighbour.unwrap_or_else(|| self.store.create(Timestamp::now()));
        let next_doc = self.docs.remove(&next).unwrap_or_else(|| {
            DocState::new(self.store.get(&next).map(|n| n.text.clone()).unwrap_or_default())
        });
        let doc = self.editor.update(cx, |e, cx| e.swap_doc(next_doc, cx));
        self.current = next;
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
        let title = if trashed.format == NoteFormat::Text { store::title_of(&trashed.text).to_owned() } else { markdown::title(&trashed.text) };
        let id = self.store.restore(trashed);
        self.writer.save(self.store.save_job(&id));
        // Keep the recovery copy in case restoring the live file fails.
        self.docs.insert(id.clone(), doc);
        self.select(id, window, cx);
        self.scroll_sidebar_to_current();
        self.notify_user(format!("Restored {}.", quoted(&title)), cx);
    }

    // --- Import and Export ---------------------------------------------------------------

    fn import(&mut self, _: &ImportNote, window: &mut Window, cx: &mut Context<Self>) {
        self.import_files(false, window, cx);
    }

    fn import_with_images(&mut self, _: &ImportWithImages, window: &mut Window, cx: &mut Context<Self>) {
        self.import_files(true, window, cx);
    }

    fn import_files(&mut self, images: bool, window: &mut Window, cx: &mut Context<Self>) {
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
            let _ = this.update_in(cx, |app, window, cx| app.finish_import(read, images, window, cx));
        })
        .detach();
    }

    fn finish_import(&mut self, read: Vec<(PathBuf, Result<String, String>)>, images: bool, window: &mut Window, cx: &mut Context<Self>) {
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
                    let format = import_format(&path);
                    let id = self.store.create_as(Timestamp::now(), format);
                    self.store.set_text(&id, &text, Timestamp::now());
                    self.writer.save(self.store.save_job(&id));
                    if images && format == NoteFormat::Markdown {
                        let root = self.store.asset_dir(&id);
                        let note = id.clone();
                        cx.spawn_in(window, async move |this, cx| {
                            let errors = cx.background_spawn(async move { crate::markdown_assets::copy_import(&text, &path, &root) }).await;
                            let _ = this.update_in(cx, |app, _, cx| {
                                if app.current == note { app.editor.update(cx, |e, cx| e.reload_images(cx)); }
                                if let Some(error) = errors.first() { app.notify_user(format!("Some images weren't imported: {error}"), cx); }
                            });
                        }).detach();
                    }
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
        self.export_note(false, window, cx);
    }

    fn export_plain(&mut self, _: &ExportPlainText, window: &mut Window, cx: &mut Context<Self>) {
        self.export_note(true, window, cx);
    }

    fn export_note(&mut self, plain: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.flush(cx);
        let Some(note) = self.store.get(&self.current).filter(|n| !n.is_blank()) else { return };
        let markdown = note.format == NoteFormat::Markdown;
        if markdown && note.read_only_reason.is_some() { self.notify_user("The source file is not valid UTF-8. Copy the original file directly to preserve its bytes.", cx); return; }
        let text = if plain && markdown { Projection::parse(&note.text, None).display } else { note.text.clone() };
        let mut name = export_file_name(note.title());
        let assets = self.store.asset_dir(&self.current);
        if markdown && !plain { name.truncate(name.len() - 3); name.push_str("md"); }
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
            let result = cx.background_spawn(async move {
                if markdown && !plain { crate::markdown_assets::export(&text, &assets, &written) }
                else { write_atomic(&written, text.as_bytes()) }
            }).await;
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
        let e = self.editor.read(cx);
        if e.read_only() { return; }
        if e.mode().is_some() && markdown_title_range(e.text()).is_none() {
            self.change_markdown_mode(Mode::Source, false, cx);
            let range = title_range(self.editor.read(cx).text());
            self.editor.update(cx, |e, cx| e.select_range(range, cx));
            self.notify_user("Edit this note's formatted title in Source.", cx);
            return;
        }
        let title = self.store.get(&self.current).map_or(String::new(), |n| n.title().to_owned());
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
            let md = e.mode().is_some();
            let range = if md { markdown_title_range(text).unwrap_or_else(|| title_range(text)) } else { title_range(text) };
            let chosen = if md { markdown::escape(&name) } else { name.clone() };
            let with = if text.trim().is_empty() { format!("{chosen}{}", markdown::newline_for(text)) } else { chosen };
            let range = if text.trim().is_empty() { 0..text.len() } else { range };
            e.replace_range(range, &with, cx);
        });
        self.close_modal(window, cx);
    }

    pub(crate) fn render_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = *cx.theme();
        let focused = self.rename.field.focus_handle(cx).is_focused(window);
        dialog::panel(&t, "rename", &self.dialog_focus, 340., "Rename Note")
            .child(div().text_color(t.text_muted).child("The name is the note's first line."))
            .child(dialog::field(&t, focused).child(self.rename.field.clone()))
            .child(dialog::error_line(&t, self.rename.error.clone()))
            .child(
                dialog::footer()
                    .child(
                        dialog::button(&t, "rename-ok", "Rename", true)
                            .on_click(cx.listener(|app, _, window, cx| app.rename_submit(window, cx))),
                    )
                    .child(
                        dialog::button(&t, "rename-cancel", "Cancel", false)
                            .on_click(cx.listener(|app, _, window, cx| app.close_modal(window, cx))),
                    ),
            )
    }

    // --- .LOG ------------------------------------------------------------------------------

    /// A note whose first line is `.LOG` gets the time and date added at the end each
    /// time it is opened, with the caret after it, ready to type.
    pub(crate) fn stamp_log(&mut self, cx: &mut Context<Self>) {
        self.editor.update(cx, |e, cx| {
            if e.mode().is_some() || e.read_only() || !is_log(e.text()) {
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
            .on_action(cx.listener(Self::import_with_images))
            .on_action(cx.listener(Self::export))
            .on_action(cx.listener(Self::export_plain))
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
    match import_format(path) { NoteFormat::Text => decode_text(&bytes), NoteFormat::Markdown => decode_markdown(&bytes) }.map_err(str::to_owned)
}

fn import_format(path: &std::path::Path) -> NoteFormat {
    if path.extension().and_then(|e| e.to_str()).is_some_and(|s| s.eq_ignore_ascii_case("md") || s.eq_ignore_ascii_case("markdown")) { NoteFormat::Markdown } else { NoteFormat::Text }
}

fn markdown_title_range(source: &str) -> Option<std::ops::Range<usize>> {
    if source.trim().is_empty() { return Some(0..0); }
    let raw = title_range(source);
    let line = &source[raw.clone()];
    let (block, prefix) = markdown::block_prefix(line);
    if !matches!(block, markdown::Block::Paragraph | markdown::Block::Heading(_)) { return None; }
    let start = raw.start + prefix.end;
    let p = Projection::parse(&source[..source.floor_char_boundary(source.len().min(64 * 1024))], None);
    let v = p.view_at(start);
    let visible = p.display.get(v..)?.lines().next()?.trim_end();
    if visible.is_empty() || !source.get(start..)?.starts_with(visible) || visible.len() > raw.end.saturating_sub(start) { return None; }
    Some(start..start + visible.len())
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
