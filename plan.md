# Notepad2: plan

A small desktop note-taking app in Rust and GPUI. It keeps the single window, menu bar and status bar of `notepad.exe`, with a visual Markdown editor for new notes. Blackbird is the default theme, with mkit and classic Windows looks to choose from (see [Themes](#themes)). The [Markdown implementation plan](plan-markdown.md) describes the migration from plain-text editing. Two other features are new compared with Notepad:

- A **sidebar** on the left lists every note as a timestamped entry, with a **New Note** button at the top.
- Notes **save themselves**. There is no Save button and no "Do you want to save changes?" prompt.

The mockup of the main window is in [`mockup/main-window.html`](mockup/main-window.html).

## 1. Look and feel

### What to keep from Notepad

| Notepad (98/XP) | Notepad2 |
|---|---|
| Title bar reads `Untitled - Notepad` | Title bar reads `<note title> - Notepad2` |
| Menu bar: File, Edit, Format, View, Help, with underlined access keys (Alt+F, Alt+E, …) | Same five menus and access keys |
| Plain text only, one font for the whole document | Editable Visual and Source modes for Markdown, with literal editing for legacy `.txt` notes |
| Format → Word Wrap, Format → Font… | Same |
| View → Status Bar shows `Ln 12, Col 34` | Same, plus the save state and the note's last-edited time |
| Edit → Time/Date (F5) inserts the current time | Same; it suits a timestamped notebook |
| A file starting with `.LOG` gets a timestamp appended each time it opens | Kept as a small easter egg (milestone 6) |

### What changes

- Blackbird's flat, dark surfaces replace the grey 3D bevels. The layout and the menus stay Notepad's; the paint is Blackbird's.
- The sidebar sits between the window's left edge and the text area, with a draggable splitter.
- File → Save and Save As become **Export…**. Markdown notes export their source and managed images, with a separate plain-text export. **Import…** accepts `.md`, `.markdown`, and `.txt`.

### Blackbird tokens

The source of truth is `~/Projects/blackbird/design/tokens.json`. Copy it into this repo as `design/tokens.json` with a `PROVENANCE.md` (source, version, SHA-256), the way retroZ does. Use the desktop palette (`desktop_palette` in the tokens), which is what the Blackbird GPUI app paints with: graphite surfaces and an indigo accent.

| Part of the window | Token | Value |
|---|---|---|
| Window and editor background | `bg/app` | `#101214` |
| Title bar, menu bar | `bg/desktop-toolbar` | `#131619` |
| Sidebar | `bg/desktop-sidebar` | `#16191c` |
| Status bar | `bg/chrome` | `#15181b` |
| Menus, dropdowns, dialogs | `bg/elevated` | `#1a1e22` |
| Borders and the splitter | `border/default` | `#26292e` |
| Text in the editor | `text/body` | `#d6d9dd` |
| Note titles in the sidebar | `text/primary` | `#e8eaed` |
| Timestamps, status bar text | `text/muted` / `text/fainter` | `#9aa0a7` / `#8b9095` |
| Day headings in the sidebar (Today, Yesterday) | `text/faint`, `type/caption`, `letter/caption` | 10px, 0.14em tracking, upper case |
| Selected note | `indigo/sidebar-active` with a 2px `accent/text-indigo` bar | mix of `#35418f` into `bg/panel` at 30% |
| New Note button | `accent/alternate-indigo` fill, `text/on-accent-light` | `#35418f` / `#f4f2ff` |
| Text selection in the editor | `indigo/selection` | mix of `#35418f` into `bg/app` at 22% |
| Focus ring | `accent/text-indigo` | `#9097c1` |
| Save failed | `status/error` | `#e0705a` |

Sizes: sidebar width `width/sidebar` (196px, resizable from 160 to 360), sidebar rows two lines tall (title plus timestamp, about 44px), menu items `height/menu-item` (26px), status bar `height/status-bar` (26px), control radius `radius/control` (3px).

Fonts: **Inter** everywhere, the chrome at 12–12.5px and the editor at 14px with 1.6 line height. This is a deliberate change from Blackbird, which uses IBM Plex. Apple's San Francisco was the reference, but its licence only covers Apple platforms, so it cannot ship in a Linux app. Inter is the closest open equivalent: a screen-first neo-grotesque in the same spirit, with an optical-size axis like SF's Text and Display cuts.

- `assets/fonts/InterVariable.ttf` (Inter 4.0, copied from laikav2) is the source. Add Inter's `OFL.txt` next to it before release.
- Use tabular figures (`tnum`) for timestamps and `Ln, Col` so they don't jitter as digits change.
- The editor is proportional, like Apple Notes, rather than fixed-width like the old Notepad. Format → Font… lets the user pick any installed font, a monospace one included, and the choice applies to every note.
- **GPUI's font-kit backend only uses a variable font's default instance** (found in M0: every weight rendered as Regular). So the app bundles static `Inter-Regular.ttf`, `Inter-Medium.ttf` and `Inter-SemiBold.ttf`, cut from the variable font at text optical size (`opsz` 14) by `tools/instance_inter.py` and named as one family, `Inter`. `cargo run --example font_probe` shows all three weights. Medium is used for the New Note button and the sidebar's day headings.

Generate `src/theme/tokens.rs` from `design/tokens.json` with a `build.rs` (or a small script and a test that fails when the generated file is stale), so colors never get hand-copied.

### Themes

File → Settings… (Ctrl+,) opens a Settings dialog. Its Theme group shows each theme as a card with a small preview window; clicking a card (or pressing Up or Down) applies the theme at once and saves it to `settings.json`. The dialog also holds Word Wrap, the editor font (with a Font… button), and the sidebar and status bar toggles.

| Theme | Source | Look |
|---|---|---|
| Blackbird (default) | `design/tokens.json` | Graphite and indigo, Inter, the editor at 14px |
| mkit Light | `mkit_core::theme::LIGHT` | mkit's light palette, accent, radii and type sizes |
| mkit Dark | `mkit_core::theme::DARK` | mkit's dark palette |
| Classic | `Theme::classic()` | Windows 98: `#c0c0c0` 3D face, navy gradient captions, square corners, white sunken editor, Liberation Sans for the chrome and Liberation Mono 13px in the editor |

- `src/theme.rs` holds one `Theme` struct (colours, fonts and sizes) that every view reads through `cx.theme()`; it is a GPUI global, set by `theme::set_theme`. That also installs mkit's own theme global, so mkit components would match.
- Classic paints its 3D edges with `Theme::bevel` (raised, sunken, window, pressed and thin variants, drawn as 1px lines inside the element) instead of borders and shadows. Selected text is white on navy.
- The editor font follows the theme until Format → Font… picks one; Font… has a Use Theme Font button to go back.
- If a theme's font is not installed (Liberation on a system without it), the theme falls back to the bundled Inter.

## 2. Window layout

```
┌──────────────────────────────────────────────────────────────────────┐
│ ▤ Grocery list - Notepad2                                  ─  ▢  ✕ │  title bar (CSD)
├──────────────────────────────────────────────────────────────────────┤
│ File  Edit  Format  View  Help                                       │  menu bar
├────────────────────┬─────────────────────────────────────────────────┤
│ [+ New Note    ^N] │ Grocery list                                    │
│                    │ - oat milk                                      │
│ TODAY              │ - coffee beans                                  │
│▌Grocery list       │ - lemons                                        │  editor
│ 09:41              │                                                 │
│ Standup notes      │                                                 │
│ 08:15              │                                                 │
│ YESTERDAY          │                                                 │
│ Gift ideas         │                                                 │
│ Thu 3 Dec, 21:02   │                                                 │
│        sidebar     ┆                                                 │
├────────────────────┴─────────────────────────────────────────────────┤
│ Saved · edited 09:42                       Ln 4, Col 9   UTF-8  100% │  status bar
└──────────────────────────────────────────────────────────────────────┘
```

## 3. Features

### Sidebar

- **New Note** button at the top (also File → New Note, Ctrl+N). It creates an empty note, selects it and puts the cursor in the editor.
- One entry per note: the title (first non-empty line, trimmed and cut to fit with an ellipsis; `Untitled` when empty) and its timestamp underneath.
- Entries are sorted **newest created first** and grouped under day headings: Today, Yesterday, This week (two to six days ago), then one heading per month (`November`, or `March 2025` for earlier years). Sorting by creation time means the entry you are typing in does not jump to the top on every keystroke.
- The timestamp shown is the creation time: `09:41` for today, `Thu 3 Dec, 21:02` for older notes. Hovering shows created and last-edited times in full.
- Click to open; Up/Down move through the list when the sidebar has focus; Ctrl+Tab / Ctrl+Shift+Tab move to the next or previous note from anywhere.
- Right-click an entry: Rename (edits the first line), Export…, Delete. Delete moves the note to `trash/` and can be undone from Edit → Undo Delete (for notes deleted since the app started); nothing is ever removed outright from the UI, and `trash/` keeps every deleted note for recovery by hand. Right-clicking the editor gives Notepad's Undo, Cut, Copy, Paste, Delete and Select All.
- View → Sidebar (Ctrl+Shift+B) hides it. Ctrl+B applies bold in Markdown notes.
- A note that is still empty when you leave it is discarded, so pressing New Note by accident leaves no litter.

### Editor

- Native Visual editing and a Markdown toolbar, with Source mode on the same buffer. Selection, clipboard, undo/redo, and IME use the same editor in both modes. Legacy notes remain plain text and can be converted to a Markdown copy.
- Format → Word Wrap applies to Source and literal notes. Visual prose wraps automatically.
- Edit → Find (Ctrl+F), Find Next (F3), Replace (Ctrl+H), Go To line (Ctrl+G), Select All (Ctrl+A), Time/Date (F5).
- View → Zoom in/out/reset (Ctrl+= / Ctrl+- / Ctrl+0), shown as the percentage in the status bar, like Windows 10 Notepad.
- The window title follows the note's title as you type.

### Autosave

- Every edit marks the note dirty and restarts a **750 ms debounce** timer. When it fires, the note is written to disk on a background task.
- Saves also happen immediately when you switch notes, when the window loses focus, and when the app quits (the quit waits for the write to finish).
- Each write uses a temporary file beside its `.md` or `.txt` target, fsync, and rename. A crash mid-save never leaves a half-written note.
- The status bar shows the state: `Saving…`, `Saved · edited 09:42`, or `Couldn't save: <reason>` in `status/error`. On failure, keep the text in memory, retry with backoff (1 s, 2 s, 5 s, then every 30 s), and keep trying on the next edit.
- If a save is still running when the next debounce fires, queue one more save rather than starting a second writer.

### Menus

| Menu | Items |
|---|---|
| File | New Note (Ctrl+N), Import… (Ctrl+O), Export… (Ctrl+Shift+S), Rename… (F2), Delete Note, Exit (Ctrl+Q) |
| Edit | Undo (Ctrl+Z), Redo (Ctrl+Y), Cut, Copy, Paste, Delete, Find…, Find Next, Replace…, Go To…, Select All, Time/Date (F5), Undo Delete |
| Format | Word Wrap, Font…, Markdown Toolbar (F6), mode and formatting shortcuts, or Convert to Markdown Copy… |
| View | Sidebar (Ctrl+Shift+B), Status Bar, Zoom ▸ |
| Help | About Notepad2 |

Menus open on click or Alt+letter (F10 opens File), switch on hover while one is open, close on Esc or a click elsewhere, and move with the arrow keys; a letter runs the item with that access key. Access keys are always underlined, as in Windows 98. Unavailable items are greyed out (Cut with no selection, Undo with nothing to undo).

## 4. Storage

Notes live in the XDG data directory, found with the `directories` crate:

```
~/.local/share/notepad2/
  notes/
    <id>.md              new Markdown notes, readable without the app
    <id>.txt             legacy notes and plain-text imports
  assets/<id>/           managed note images referenced by relative paths
  index.json             metadata for every note
  trash/                 deleted notes (<id>.md or <id>.txt) and their metadata (<id>.json)
  settings.json          font, zoom, word wrap, sidebar width and visibility, window size
```

`index.json` holds `{ "version": 1, "notes": [{ "id", "created", "updated" }] }`. Note IDs are ULIDs, so the file names sort by creation time. Timestamps are stored in UTC (RFC 3339) and shown in local time, using `jiff`.

The note file is the source of truth for its content and the index holds timestamps. On start, reconcile both `.md` and `.txt` files with the index. Notes with the same ID in both formats are shown read-only with a recovery message. No existing `.txt` is automatically rewritten as Markdown.

Plain files rather than SQLite: they stay readable and greppable, sync with any file-sync tool, and the app never holds more than a few hundred notes. Revisit if search across notes becomes a feature.

## 5. Architecture

One binary crate to start; split `notepad2-core` out only if a CLI or tests need it.

```
notepad2/
  Cargo.toml
  build.rs                 tokens.json → src/theme/tokens.rs
  design/tokens.json       copied from Blackbird, with PROVENANCE.md
  assets/fonts/            Inter-{Regular,Medium,SemiBold}.ttf, cut from InterVariable.ttf (+ OFL.txt)
  tools/instance_inter.py  regenerates the static fonts (uvx --from fonttools)
  src/
    main.rs                start the app, load fonts, open the window
    app.rs                 NotepadWindow: the root view; owns the store, the selected note, layout
    title_bar.rs           client-side title bar with min/max/close; drag to move
    menu_bar.rs            the five menus, access keys, keyboard navigation
    sidebar.rs             New Note button, grouped list, context menu, splitter
    editor.rs              the text area (see below)
    find.rs                Find / Replace / Go To bar
    status_bar.rs          save state, Ln/Col, encoding, zoom
    actions.rs             gpui actions and the key map
    store.rs               NoteStore: load, create, update, delete, reconcile (no gpui types)
    autosave.rs            debounce, save queue, retry; drives store.rs on the background executor
    settings.rs            settings.json
    theme/
      mod.rs               Palette built from the tokens
      tokens.rs            generated
```

### Dependencies

Pin the same GPUI build Blackbird uses so code and fixes carry across:

```toml
gpui = { package = "gpui-pre", version = "=0.3.5" }
gpui_platform = { package = "gpui-pre-platform", version = "=0.3.5", features = ["wayland", "x11", "font-kit"] }
mkit-core = { git = "https://github.com/s4njee/mkit", rev = "7d4511a3ae6948ce02e08ed507cc84eab6f2b1ad" }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
jiff = "0.2"
ulid = "1"
directories = "6"
anyhow = "1"
tracing = "0.1"
tracing-subscriber = "0.3"
```

mkit-core pins `serde_json =1.0.151` and `objc2 =0.6.4`, so `Cargo.lock` holds those versions. mkit-core supplies the mkit themes' tokens.

### The editor

GPUI has no ready-made multi-line editor outside Zed's (far too heavy). mkit's `text-area` registry component handles GPUI's `EntityInputHandler` (IME) and UTF-16 bookkeeping, but it is a form field: it only handles Left/Right and the clipboard keys, with no Enter, Backspace, Up/Down or Home/End. So `src/editor.rs` is written from scratch on the same model, as a custom GPUI `Element`:

- Each hard line is shaped and wrapped separately (`shape_text`), so byte offsets stay exact; painting, hit testing and Up/Down all use the same shaped lines.
- It scrolls itself (wheel, caret autoscroll, thin scrollbar) rather than nesting in a scroll container.
- Keys: Enter, Tab, Backspace/Delete (by grapheme), Ctrl+Backspace/Delete (by word), arrows with Up/Down by visual row keeping the column, Home/End, Ctrl+Home/End, Page Up/Down, Shift variants of all of these, Ctrl+A/Z/Y/C/X/V and the Insert-key clipboard shortcuts. Mouse: click, Shift+click, drag, double-click word, triple-click line. Blinking caret.
- Undo is word by word (a space or newline ends a typing run). Each note keeps its own caret, scroll position and undo history while the app runs (`DocState`).

mkit's components are not used yet; only mkit-core's theme tokens are.

A `String` buffer is fine for notes. If very large files ever matter, swap the buffer for `ropey` behind the same API.

### State and data flow

- `NoteStore` owns the list of `NoteMeta` and reads and writes files. It is plain Rust with no gpui types, so it is unit-tested directly.
- `NotepadWindow` holds `Entity<Sidebar>`, `Entity<Editor>`, `Entity<StatusBar>`, the selected note's ID and the `Autosave` state.
- The editor emits `Changed` → the window updates the note's title and `updated` time in memory, re-renders the sidebar entry, and pokes `Autosave`.
- `Autosave` uses `cx.background_executor().timer(750ms)` for the debounce and `cx.background_spawn` for the write, then updates the status bar with the result.
- Selecting a note flushes any pending save of the current note first, then loads the other note's text into the editor.

### Title bar

Use GPUI client-side decorations (`WindowDecorations::Client`) so the title bar can be painted in Blackbird colors with Notepad's layout: the app icon, `<title> - Notepad2`, and minimize, maximize and close on the right. Double-click maximizes; dragging moves the window. If the compositor insists on server-side decorations, hide the custom title bar and set the window title only.

## 6. Milestones

Each milestone ends with the app building, `cargo clippy -- -D warnings` clean, and its tests passing.

| # | Milestone | Done when | Status |
|---|---|---|---|
| M0 | Scaffold | `cargo run` opens an empty 900×600 window painted `bg/app`; tokens generated; Inter loads and renders at 400, 500 and 600 weights | Done |
| M1 | Store | `NoteStore` creates, lists, updates, deletes and reconciles notes in a temp dir; unit tests cover atomic writes and reconcile | Done (`src/store.rs`, 12 tests) |
| M2 | Editor | One note opens in the editor; typing, selection, clipboard, undo, IME work; Ln/Col in the status bar | Done (`src/editor.rs`); IME not yet tried with a real input method |
| M3 | Sidebar and autosave | Sidebar lists notes grouped by day; New Note works; edits save after 750 ms and on switch, blur and quit; status bar shows the save state; empty notes are discarded | Done; checked by driving the app with xdotool |
| M4 | Notepad chrome | Custom title bar, menu bar with access keys and keyboard navigation, all menu items wired to actions | Done (`title_bar.rs`, `menu_bar.rs`, `about.rs`). Items for M6 features are greyed out until built |
| M5 | Notepad features | Find, Replace, Go To, Time/Date, Word Wrap, Font…, Zoom, View → Sidebar / Status Bar, settings persisted | Done (`find.rs`, `goto.rs`, `font_dialog.rs`, `dialog.rs`, `settings.rs`). Settings live in `settings.json` beside the notes, including the window's size, position and maximized state |
| M6 | Polish | Delete to trash with undo, Import/Export, context menu, sidebar resize, `.LOG` easter egg, `.desktop` file and icon | Done (`notes.rs`, context menus in `menu_bar.rs`, `data/`, `tools/install.sh`). Import and Export use the desktop portal's file dialog |
| M7 | Themes | Settings dialog (Ctrl+,) choosing Blackbird, mkit Light, mkit Dark or Classic; every view themed; choice saved | Done (`theme.rs`, `settings_dialog.rs`). Checked in each theme by driving the app |

Run it with `cargo run`. `NOTEPAD2_DATA=/some/dir` points it at another notes folder (handy for testing), and `NOTEPAD2_LOG=info` turns on logging.

### Installing

`tools/install.sh` builds a release binary and installs it for the current user: `~/.local/bin/notepad2`, the launcher `~/.local/share/applications/notepad2.desktop` and the icon `data/icons/notepad2.svg`. `tools/install.sh --uninstall` removes them and leaves the notes alone.

## 7. Testing

- **Unit** (`store.rs`, `autosave.rs`): create/update/delete; reconcile with stray files and missing files; a write that fails midway leaves the old file intact; title derivation (blank lines, whitespace-only notes, very long first lines); day grouping across midnight and time zones.
- **GPUI tests** (`gpui::TestAppContext` with `test-support`): typing schedules exactly one save after the debounce; switching notes flushes the pending save; empty notes are discarded; New Note selects and focuses the new note.
- **Driving the app**: run it under XWayland (`env -u WAYLAND_DISPLAY`) so `xdotool` can send keys and clicks. Take screenshots with `spectacle -b -n -a` (what the compositor shows): ImageMagick's `import` reads XWayland's copy of the window, which can lag behind by several frames.
- **Manual checklist** before each milestone closes: Wayland and X11; HiDPI scaling at 1× and 2×; IME (e.g. fcitx5 with a CJK input method); kill the process with `kill -9` mid-typing and confirm at most 750 ms of text is lost.

## 8. Open questions

1. **Sort order.** The plan sorts by creation time so entries don't jump while you type. If you'd rather recently edited notes rise to the top, the sidebar would show the last-edited time instead.
2. **Light theme.** Settled: mkit Light and Classic are light themes, chosen in Settings.
3. **Search across notes.** Not planned. A filter box at the top of the sidebar is the natural place if it's wanted.
4. **Title bar.** The plan draws its own title bar. The alternative is the system one, which is simpler but won't look like Notepad.
