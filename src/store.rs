//! Notes on disk: one UTF-8 `.md` or legacy `.txt` file per note, plus `index.json` timestamps.
//!
//! ```text
//! <data dir>/notes/<id>.md   Markdown, or `<id>.txt` for literal notes
//! <data dir>/assets/<id>/    managed images
//! <data dir>/index.json      { "version": 1, "notes": [{ "id", "created", "updated" }] }
//! <data dir>/trash/<id>.md   a deleted note (`.md` or `.txt`) and its `<id>.json` metadata
//! ```
//!
//! The text file is the source of truth for a note's content and the index for its
//! timestamps. [`Store::open`] reconciles the two. Blank notes are never written: saving one
//! removes its file. No GPUI types here, so it is tested directly.

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use jiff::{Timestamp, Zoned, civil::Date};
use serde::{Deserialize, Serialize};

/// A note's ID: its UTC creation time plus a random suffix (`20261204T094112Z-3f9a`), so file
/// names sort by creation time and stay readable.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct NoteId(pub String);

impl NoteId {
    pub fn new(now: Timestamp) -> Self {
        let stamp = now.strftime("%Y%m%dT%H%M%SZ");
        NoteId(format!("{stamp}-{:04x}", fastrand::u16(..)))
    }

    /// IDs come from file names; only accept ones that can't escape the notes directory.
    fn is_valid(s: &str) -> bool {
        !s.is_empty()
            && s.len() <= 64
            && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NoteMeta {
    pub id: NoteId,
    pub created: Timestamp,
    pub updated: Timestamp,
}

#[derive(Debug)]
pub struct Note {
    pub meta: NoteMeta,
    pub text: String,
    pub format: NoteFormat,
    pub read_only_reason: Option<String>,
    markdown_title: String,
    /// Bumped on every edit.
    pub revision: u64,
    /// The revision last written to disk.
    pub saved_revision: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteFormat {
    Text,
    #[default]
    Markdown,
}

impl NoteFormat {
    pub fn extension(self) -> &'static str {
        match self { Self::Text => "txt", Self::Markdown => "md" }
    }
}

impl Note {
    pub fn title(&self) -> &str {
        match self.format { NoteFormat::Text => title_of(&self.text), NoteFormat::Markdown => &self.markdown_title }
    }

    fn new(meta: NoteMeta, text: String, format: NoteFormat) -> Self {
        let markdown_title = if format == NoteFormat::Markdown { crate::markdown::title(&text) } else { String::new() };
        Self { meta, text, format, read_only_reason: None, markdown_title, revision: 0, saved_revision: 0 }
    }

    pub fn is_blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    pub fn is_dirty(&self) -> bool {
        self.revision != self.saved_revision
    }
}

/// The first non-empty line, trimmed; empty when the note is blank.
pub fn title_of(text: &str) -> &str {
    &text[title_range(text)]
}

/// Where [`title_of`] lies in `text`: the trimmed first non-empty line, or `0..0`.
pub fn title_range(text: &str) -> std::ops::Range<usize> {
    let mut start = 0;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim_start();
        let body = trimmed.trim_end();
        if !body.is_empty() {
            let from = start + (line.len() - trimmed.len());
            return from..from + body.len();
        }
        start += line.len();
    }
    0..0
}

/// The largest file Import will take.
pub const IMPORT_LIMIT: u64 = 16 * 1024 * 1024;

/// Turn an imported file's bytes into note text: no byte-order mark, `\n` line ends,
/// invalid UTF-8 replaced. Files that look binary (a NUL byte early on) are refused.
pub fn decode_text(bytes: &[u8]) -> Result<String, &'static str> {
    if bytes[..bytes.len().min(8192)].contains(&0) {
        return Err("it doesn't look like a text file");
    }
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let text = String::from_utf8_lossy(bytes);
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

pub fn decode_markdown(bytes: &[u8]) -> Result<String, &'static str> {
    if bytes[..bytes.len().min(8192)].contains(&0) { return Err("it doesn't look like a text file"); }
    String::from_utf8(bytes.to_vec()).map_err(|_| "Markdown must be valid UTF-8")
}

/// A file name for exporting a note titled `title`: safe on any file system, `.txt`.
pub fn export_file_name(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| if c.is_control() || r#"/\:*?"<>|"#.contains(c) { ' ' } else { c })
        .collect();
    let joined = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = joined.trim_matches('.').trim();
    let mut name = if trimmed.is_empty() { "Untitled".to_owned() } else { trimmed.to_owned() };
    if name.chars().count() > 60 {
        name = name.chars().take(60).collect::<String>().trim_end().to_owned();
    }
    format!("{name}.txt")
}

/// A note moved to the trash, kept in memory so Undo Delete can bring it back.
#[derive(Clone, Debug)]
pub struct Trashed {
    pub meta: NoteMeta,
    pub text: String,
    pub format: NoteFormat,
}

#[derive(Serialize)]
struct TrashMeta<'a> {
    #[serde(flatten)]
    meta: &'a NoteMeta,
    deleted: Timestamp,
    format: NoteFormat,
}

impl Trashed {
    /// The trash's `<id>.json`: the note's timestamps and when it was deleted.
    pub fn meta_json(&self, deleted: Timestamp) -> String {
        serde_json::to_string_pretty(&TrashMeta { meta: &self.meta, deleted, format: self.format }).expect("meta serializes")
    }
}

#[derive(Serialize, Deserialize)]
struct Index {
    version: u32,
    notes: Vec<NoteMeta>,
}

/// Everything needed to write one note, made on the UI thread and run on the writer thread.
#[derive(Clone, Debug)]
pub struct SaveJob {
    pub id: NoteId,
    pub revision: u64,
    pub path: PathBuf,
    /// `None` removes the file (the note is blank).
    pub text: Option<String>,
    pub index_path: PathBuf,
    pub index_json: String,
}

impl SaveJob {
    pub fn run(&self) -> io::Result<()> {
        match &self.text {
            Some(text) => write_atomic(&self.path, text.as_bytes())?,
            None => match fs::remove_file(&self.path) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            },
        }
        write_atomic(&self.index_path, self.index_json.as_bytes())
    }
}

pub struct Store {
    dir: PathBuf,
    /// Newest created first.
    notes: Vec<Note>,
}

impl Store {
    /// The default location: `$XDG_DATA_HOME/notepad2`, or `$NOTEPAD2_DATA` when set.
    pub fn default_dir() -> PathBuf {
        if let Some(dir) = std::env::var_os("NOTEPAD2_DATA") {
            return dir.into();
        }
        dirs::data_dir().unwrap_or_else(|| PathBuf::from(".")).join("notepad2")
    }

    /// Open (creating if needed) the store in `dir`, reconciling the index with the files.
    pub fn open(dir: impl Into<PathBuf>) -> io::Result<Store> {
        let dir = dir.into();
        fs::create_dir_all(dir.join("notes"))?;
        fs::create_dir_all(dir.join("trash"))?;

        let index_path = dir.join("index.json");
        let index: Vec<NoteMeta> = match fs::read_to_string(&index_path) {
            Ok(json) => match serde_json::from_str::<Index>(&json) {
                Ok(index) => index.notes,
                Err(e) => {
                    // Keep the unreadable file for inspection and rebuild from the notes.
                    let aside = dir.join(format!("index.json.bad-{}", Timestamp::now().as_second()));
                    tracing::warn!("index.json is unreadable ({e}); moved to {}", aside.display());
                    let _ = fs::rename(&index_path, &aside);
                    Vec::new()
                }
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e),
        };

        let mut notes = Vec::new();
        for entry in fs::read_dir(dir.join("notes"))? {
            let path = entry?.path();
            let format = match path.extension().and_then(|e| e.to_str()) {
                Some("txt") => NoteFormat::Text,
                Some("md") => NoteFormat::Markdown,
                _ => continue,
            };
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else { continue };
            if !NoteId::is_valid(stem) {
                continue;
            }
            let id = NoteId(stem.to_owned());
            let other = path.with_extension(if format == NoteFormat::Text { "md" } else { "txt" });
            let collision = other.is_file();
            if collision && format == NoteFormat::Markdown { continue; }
            let bytes = fs::read(&path)?;
            let invalid = format == NoteFormat::Markdown && std::str::from_utf8(&bytes).is_err();
            let text = String::from_utf8(bytes)
                .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
            let meta = match index.iter().find(|m| m.id == id) {
                Some(meta) => meta.clone(),
                None => {
                    // A file dropped in by hand: date it from the file system.
                    let md = fs::metadata(&path)?;
                    let modified = md.modified().ok().and_then(|t| Timestamp::try_from(t).ok());
                    let created = md.created().ok().and_then(|t| Timestamp::try_from(t).ok());
                    let updated = modified.unwrap_or_else(Timestamp::now);
                    NoteMeta { id, created: created.unwrap_or(updated), updated }
                }
            };
            let mut note = Note::new(meta, text, format);
            if collision {
                note.read_only_reason = Some(format!("Read-only: another note has the same ID. Import {} as a new note, then move the original out of notes/.", other.display()));
            } else if invalid {
                note.read_only_reason = Some("Read-only: this Markdown file is not valid UTF-8. The original file has not been modified.".into());
            }
            notes.push(note);
        }
        let mut store = Store { dir, notes };
        store.sort();
        Ok(store)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn asset_dir(&self, id: &NoteId) -> PathBuf { self.dir.join("assets").join(&id.0) }

    /// Newest created first.
    pub fn notes(&self) -> &[Note] {
        &self.notes
    }

    pub fn get(&self, id: &NoteId) -> Option<&Note> {
        self.notes.iter().find(|n| &n.meta.id == id)
    }

    fn get_mut(&mut self, id: &NoteId) -> Option<&mut Note> {
        self.notes.iter_mut().find(|n| &n.meta.id == id)
    }

    pub fn position(&self, id: &NoteId) -> Option<usize> {
        self.notes.iter().position(|n| &n.meta.id == id)
    }

    /// A new, empty note. It reaches the disk only once it has text.
    pub fn create(&mut self, now: Timestamp) -> NoteId {
        self.create_as(now, NoteFormat::Markdown)
    }

    pub fn create_as(&mut self, now: Timestamp, format: NoteFormat) -> NoteId {
        let mut id = NoteId::new(now);
        while self.get(&id).is_some() || [NoteFormat::Text, NoteFormat::Markdown].iter().any(|&f| self.path_for(&id, f).exists() || self.trash_paths_for(&id, f).0.exists()) {
            id = NoteId::new(now);
        }
        let meta = NoteMeta { id: id.clone(), created: now, updated: now };
        self.notes.push(Note::new(meta, String::new(), format));
        self.sort();
        id
    }

    /// Replace a note's text. Returns false when the text didn't change.
    pub fn set_text(&mut self, id: &NoteId, text: &str, now: Timestamp) -> bool {
        let Some(note) = self.get_mut(id) else { return false };
        if note.text == text || note.read_only_reason.is_some() {
            return false;
        }
        note.text = text.to_owned();
        if note.format == NoteFormat::Markdown { note.markdown_title = crate::markdown::title(text); }
        note.meta.updated = now;
        note.revision += 1;
        true
    }

    /// Forget a note in memory (used for blank notes being left). Its file, if any, is
    /// removed by the [`SaveJob`] the caller sends next, or was never written.
    pub fn forget(&mut self, id: &NoteId) -> Option<Note> {
        let ix = self.position(id)?;
        if self.notes[ix].read_only_reason.is_some() { return None; }
        Some(self.notes.remove(ix))
    }

    /// Take a note out of the store for the trash. The caller writes the trash copy and
    /// then sends [`Store::save_job`] for the id, which removes the note's file.
    pub fn trash(&mut self, id: &NoteId) -> Option<Trashed> {
        let note = self.forget(id)?;
        Some(Trashed { meta: note.meta, text: note.text, format: note.format })
    }

    pub fn trash_copy(&self, id: &NoteId) -> Option<Trashed> {
        let note = self.get(id)?;
        if note.read_only_reason.is_some() || note.is_blank() { return None; }
        Some(Trashed { meta: note.meta.clone(), text: note.text.clone(), format: note.format })
    }

    /// The trash copy of a note: its text and its metadata.
    pub fn trash_paths(&self, id: &NoteId) -> (PathBuf, PathBuf) {
        self.trash_paths_for(id, self.get(id).map_or_else(NoteFormat::default, |n| n.format))
    }

    pub fn trash_paths_for(&self, id: &NoteId, format: NoteFormat) -> (PathBuf, PathBuf) {
        let trash = self.dir.join("trash");
        (trash.join(format!("{}.{}", id.0, format.extension())), trash.join(format!("{}.json", id.0)))
    }

    /// Put a trashed note back. It comes back unsaved, so the next save rewrites it.
    pub fn restore(&mut self, trashed: Trashed) -> NoteId {
        let id = trashed.meta.id.clone();
        if self.get(&id).is_none() {
            let mut note = Note::new(trashed.meta, trashed.text, trashed.format);
            note.revision = 1;
            self.notes.push(note);
            self.sort();
        }
        id
    }

    pub fn note_path(&self, id: &NoteId) -> PathBuf {
        self.path_for(id, self.get(id).map_or_else(NoteFormat::default, |n| n.format))
    }

    pub fn path_for(&self, id: &NoteId, format: NoteFormat) -> PathBuf {
        self.dir.join("notes").join(format!("{}.{}", id.0, format.extension()))
    }

    /// The job that brings note `id` up to date on disk. For a note that is no longer in
    /// the store (forgotten), the job removes its file.
    pub fn save_job(&self, id: &NoteId) -> SaveJob {
        self.save_job_for(id, self.get(id).map_or_else(NoteFormat::default, |n| n.format))
    }

    pub fn save_job_for(&self, id: &NoteId, format: NoteFormat) -> SaveJob {
        let note = self.get(id);
        SaveJob {
            id: id.clone(),
            revision: note.map_or(0, |n| n.revision),
            path: self.path_for(id, format),
            text: note.filter(|n| !n.is_blank()).map(|n| n.text.clone()),
            index_path: self.dir.join("index.json"),
            index_json: self.index_json(),
        }
    }

    pub fn mark_saved(&mut self, id: &NoteId, revision: u64) {
        if let Some(note) = self.get_mut(id) {
            note.saved_revision = note.saved_revision.max(revision);
        }
    }

    /// Notes that have text: the ones that exist on disk.
    fn index_json(&self) -> String {
        self.index_json_without(None)
    }

    pub fn index_json_without(&self, excluding: Option<&NoteId>) -> String {
        let mut notes: Vec<NoteMeta> =
            self.notes.iter().filter(|n| Some(&n.meta.id) != excluding && (!n.is_blank() || n.read_only_reason.is_some())).map(|n| n.meta.clone()).collect();
        notes.sort_by(|a, b| a.id.cmp(&b.id));
        serde_json::to_string_pretty(&Index { version: 1, notes }).expect("index serializes")
    }

    fn sort(&mut self) {
        self.notes.sort_by(|a, b| {
            b.meta.created.cmp(&a.meta.created).then_with(|| b.meta.id.cmp(&a.meta.id))
        });
    }
}

/// Write `bytes` to `path` so that a crash leaves either the old file or the new one:
/// write a temporary file beside it, fsync, then rename over the original.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let tmp = parent.join(format!(".notepad2-{:016x}.tmp", fastrand::u64(..)));
    let file = fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    let result = (|| -> io::Result<()> {
        let mut file = file;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        if let Ok(dir) = fs::File::open(parent) { let _ = dir.sync_all(); }
        Ok(())
    })();
    if result.is_err() { let _ = fs::remove_file(&tmp); }
    result
}

/// The sidebar's day headings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DayGroup {
    Today,
    Yesterday,
    /// Two to six days ago.
    ThisWeek,
    /// Older notes, by month.
    Month { year: i16, month: i8 },
}

impl DayGroup {
    pub fn of(created: Timestamp, now: &Zoned) -> DayGroup {
        let today = now.date();
        let day = created.to_zoned(now.time_zone().clone()).date();
        let days_ago = days_between(day, today);
        match days_ago {
            ..=0 => DayGroup::Today,
            1 => DayGroup::Yesterday,
            2..=6 => DayGroup::ThisWeek,
            _ => DayGroup::Month { year: day.year(), month: day.month() },
        }
    }

    pub fn label(self, now: &Zoned) -> String {
        match self {
            DayGroup::Today => "Today".into(),
            DayGroup::Yesterday => "Yesterday".into(),
            DayGroup::ThisWeek => "This week".into(),
            DayGroup::Month { year, month } => {
                let name = MONTHS[(month - 1) as usize];
                if year == now.year() { name.into() } else { format!("{name} {year}") }
            }
        }
    }
}

const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September",
    "October", "November", "December",
];

fn days_between(earlier: Date, later: Date) -> i64 {
    earlier.until(later).map(|span| span.get_days() as i64).unwrap_or(0)
}

/// The timestamp under a sidebar entry: `09:41` today, `Thu 3 Dec, 21:02` this year,
/// `3 Dec 2025, 21:02` before that.
pub fn stamp_label(created: Timestamp, now: &Zoned) -> String {
    let local = created.to_zoned(now.time_zone().clone());
    if local.date() == now.date() {
        local.strftime("%H:%M").to_string()
    } else if local.year() == now.year() {
        local.strftime("%a %-d %b, %H:%M").to_string()
    } else {
        local.strftime("%-d %b %Y, %H:%M").to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jiff::tz::TimeZone;

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn now_utc(s: &str) -> Zoned {
        ts(s).to_zoned(TimeZone::UTC)
    }

    fn save(store: &mut Store, id: &NoteId) {
        let job = store.save_job(id);
        job.run().unwrap();
        store.mark_saved(id, job.revision);
    }

    #[test]
    fn title_range_finds_the_first_line_with_text() {
        assert_eq!(title_range("  \n\t Hello there  \nnext"), 5..16);
        assert_eq!(title_of("  \n\t Hello there  \nnext"), "Hello there");
        assert_eq!(title_range("one"), 0..3);
        assert_eq!(title_range(" \n \n"), 0..0);
        assert_eq!(title_range("a\r\nb"), 0..1);
    }

    #[test]
    fn decodes_imported_text() {
        assert_eq!(decode_text(b"\xef\xbb\xbfone\r\ntwo\rthree"), Ok("one\ntwo\nthree".into()));
        assert_eq!(decode_text(b"caf\xe9"), Ok("caf\u{fffd}".into()));
        assert!(decode_text(b"PK\x03\x04\0\0").is_err());
    }

    #[test]
    fn export_names_are_safe() {
        assert_eq!(export_file_name("Groceries: week 3/4"), "Groceries week 3 4.txt");
        assert_eq!(export_file_name(""), "Untitled.txt");
        assert_eq!(export_file_name("..."), "Untitled.txt");
        assert_eq!(export_file_name(&"x".repeat(100)).len(), 64);
    }

    #[test]
    fn trash_and_restore() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path()).unwrap();
        let id = store.create(ts("2026-12-01T10:00:00Z"));
        store.set_text(&id, "keep me", Timestamp::now());
        save(&mut store, &id);

        let trashed = store.trash(&id).unwrap();
        let (txt, json) = store.trash_paths(&id);
        write_atomic(&txt, trashed.text.as_bytes()).unwrap();
        write_atomic(&json, trashed.meta_json(Timestamp::now()).as_bytes()).unwrap();
        store.save_job(&id).run().unwrap();
        assert!(!store.note_path(&id).exists());
        assert_eq!(fs::read_to_string(&txt).unwrap(), "keep me");
        assert!(fs::read_to_string(&json).unwrap().contains("\"deleted\""));
        assert!(Store::open(dir.path()).unwrap().notes().is_empty());

        assert_eq!(store.restore(trashed), id);
        assert!(store.get(&id).unwrap().is_dirty());
        save(&mut store, &id);
        let reopened = Store::open(dir.path()).unwrap();
        assert_eq!(reopened.get(&id).unwrap().text, "keep me");
        assert_eq!(reopened.get(&id).unwrap().meta.created, ts("2026-12-01T10:00:00Z"));
    }

    #[test]
    fn create_edit_save_and_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path()).unwrap();
        let t0 = ts("2026-12-04T09:41:00Z");
        let id = store.create(t0);
        assert!(store.set_text(&id, "Grocery list\n- oat milk\n", ts("2026-12-04T09:42:00Z")));
        assert!(store.get(&id).unwrap().is_dirty());
        save(&mut store, &id);
        assert!(!store.get(&id).unwrap().is_dirty());

        let reopened = Store::open(dir.path()).unwrap();
        let note = reopened.get(&id).unwrap();
        assert_eq!(note.text, "Grocery list\n- oat milk\n");
        assert_eq!(note.meta.created, t0);
        assert_eq!(note.meta.updated, ts("2026-12-04T09:42:00Z"));
        assert_eq!(note.title(), "Grocery list");
    }

    #[test]
    fn blank_notes_never_reach_the_disk() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path()).unwrap();
        let id = store.create(Timestamp::now());
        save(&mut store, &id);
        assert!(!store.note_path(&id).exists());

        store.set_text(&id, "hello", Timestamp::now());
        save(&mut store, &id);
        assert!(store.note_path(&id).exists());

        // Emptied again: saving removes the file and the index entry.
        store.set_text(&id, "  \n", Timestamp::now());
        save(&mut store, &id);
        assert!(!store.note_path(&id).exists());
        assert!(Store::open(dir.path()).unwrap().notes().is_empty());
    }

    #[test]
    fn forgotten_note_job_removes_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path()).unwrap();
        let id = store.create(Timestamp::now());
        store.set_text(&id, "x", Timestamp::now());
        save(&mut store, &id);
        store.forget(&id);
        store.save_job(&id).run().unwrap();
        assert!(!store.note_path(&id).exists());
    }

    #[test]
    fn reconcile_adds_stray_files_and_drops_missing_ones() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path()).unwrap();
        let kept = store.create(ts("2026-12-01T10:00:00Z"));
        let lost = store.create(ts("2026-12-02T10:00:00Z"));
        store.set_text(&kept, "kept", ts("2026-12-01T10:00:00Z"));
        store.set_text(&lost, "lost", ts("2026-12-02T10:00:00Z"));
        save(&mut store, &kept);
        save(&mut store, &lost);
        fs::remove_file(store.note_path(&lost)).unwrap();
        fs::write(dir.path().join("notes/dropped-in.txt"), "by hand").unwrap();
        fs::write(dir.path().join("notes/markdown.md"), "# Markdown note").unwrap();
        fs::write(dir.path().join("notes/bad name!.txt"), "unsafe id").unwrap();

        let store = Store::open(dir.path()).unwrap();
        let mut ids: Vec<&str> = store.notes().iter().map(|n| n.meta.id.0.as_str()).collect();
        ids.sort();
        assert_eq!(ids, vec![kept.0.as_str(), "dropped-in", "markdown"]);
    }

    #[test]
    fn unreadable_index_is_set_aside() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("notes")).unwrap();
        fs::write(dir.path().join("index.json"), "{ not json").unwrap();
        fs::write(dir.path().join("notes/a.txt"), "still here").unwrap();
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(store.notes().len(), 1);
        assert!(fs::read_dir(dir.path()).unwrap().any(|e| {
            e.unwrap().file_name().to_string_lossy().starts_with("index.json.bad-")
        }));
    }

    #[test]
    fn invalid_utf8_is_loaded_lossily() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("notes")).unwrap();
        fs::write(dir.path().join("notes/a.txt"), b"caf\xe9").unwrap();
        let store = Store::open(dir.path()).unwrap();
        assert_eq!(store.notes()[0].text, "caf\u{fffd}");
    }

    #[test]
    fn a_collision_is_read_only_and_never_claims_the_markdown_file() {
        let dir = tempfile::tempdir().unwrap();
        let notes = dir.path().join("notes");
        fs::create_dir_all(&notes).unwrap();
        fs::write(notes.join("same.txt"), "# Legacy literal\r\n").unwrap();
        fs::write(notes.join("same.md"), "# Keep this Markdown\r\n").unwrap();
        let mut s = Store::open(dir.path()).unwrap();
        let id = NoteId("same".into());
        let note = s.get(&id).unwrap();
        assert_eq!(note.format, NoteFormat::Text);
        assert_eq!(note.title(), "# Legacy literal");
        assert!(note.read_only_reason.is_some());
        assert!(!s.set_text(&id, "no", Timestamp::now()));
        assert!(s.forget(&id).is_none());
        assert_eq!(fs::read(notes.join("same.md")).unwrap(), b"# Keep this Markdown\r\n");
    }

    #[test]
    fn markdown_import_and_store_keep_bom_and_newlines() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = Store::open(dir.path()).unwrap();
        let id = s.create(Timestamp::now());
        let raw = b"\xef\xbb\xbf# Title\r\n\r\n**content**\r\n";
        let text = decode_markdown(raw).unwrap();
        s.set_text(&id, &text, Timestamp::now());
        save(&mut s, &id);
        assert_eq!(s.note_path(&id).extension().unwrap(), "md");
        assert_eq!(fs::read(s.note_path(&id)).unwrap(), raw);
        assert_eq!(Store::open(dir.path()).unwrap().get(&id).unwrap().text, text);
        assert!(decode_markdown(b"caf\xe9").is_err());
    }

    #[test]
    fn atomic_write_replaces_and_leaves_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        write_atomic(&path, b"one").unwrap();
        write_atomic(&path, b"two").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "two");
        assert!(!dir.path().join("a.txt.tmp").exists());
    }

    #[test]
    fn notes_sort_newest_created_first() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path()).unwrap();
        let old = store.create(ts("2026-11-01T00:00:00Z"));
        let new = store.create(ts("2026-12-01T00:00:00Z"));
        // Editing the old note doesn't move it.
        store.set_text(&old, "edited", ts("2026-12-04T00:00:00Z"));
        let order: Vec<&NoteId> = store.notes().iter().map(|n| &n.meta.id).collect();
        assert_eq!(order, vec![&new, &old]);
    }

    #[test]
    fn titles() {
        assert_eq!(title_of(""), "");
        assert_eq!(title_of("   \n\n"), "");
        assert_eq!(title_of("\n\n  Hello world  \nsecond"), "Hello world");
    }

    #[test]
    fn day_groups() {
        let now = now_utc("2026-12-04T09:00:00Z");
        let group = |s| DayGroup::of(ts(s), &now);
        assert_eq!(group("2026-12-04T00:00:00Z"), DayGroup::Today);
        assert_eq!(group("2026-12-03T23:59:59Z"), DayGroup::Yesterday);
        assert_eq!(group("2026-11-28T12:00:00Z"), DayGroup::ThisWeek);
        assert_eq!(group("2026-11-27T12:00:00Z"), DayGroup::Month { year: 2026, month: 11 });
        assert_eq!(DayGroup::Month { year: 2026, month: 11 }.label(&now), "November");
        assert_eq!(DayGroup::Month { year: 2025, month: 3 }.label(&now), "March 2025");
    }

    #[test]
    fn day_groups_follow_the_local_time_zone() {
        // 23:30 UTC on the 3rd is already the 4th in Tokyo.
        let tz = TimeZone::get("Asia/Tokyo").unwrap();
        let now = ts("2026-12-04T03:00:00Z").to_zoned(tz);
        assert_eq!(DayGroup::of(ts("2026-12-03T23:30:00Z"), &now), DayGroup::Today);
    }

    #[test]
    fn stamps() {
        let now = now_utc("2026-12-04T09:00:00Z");
        assert_eq!(stamp_label(ts("2026-12-04T08:15:00Z"), &now), "08:15");
        assert_eq!(stamp_label(ts("2026-12-03T21:02:00Z"), &now), "Thu 3 Dec, 21:02");
        assert_eq!(stamp_label(ts("2025-12-03T21:02:00Z"), &now), "3 Dec 2025, 21:02");
    }
}
