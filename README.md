# Notepad2

[![Rust 1.92+](docs/badges/rust.svg)](Cargo.toml)
[![Linux on Wayland and X11](docs/badges/linux.svg)](#getting-started)
[![Built with GPUI 0.3.5](docs/badges/gpui.svg)](Cargo.toml)
[![CommonMark with selected GFM extensions](docs/badges/markdown.svg)](#writing-notes)
[![MIT license](docs/badges/license.svg)](#license)

**A native desktop notepad for the things you want to write down and get back to.** Edit Markdown in place, switch to its source when you need it, and let Notepad2 save as you type. Notes are ordinary files on your machine. There’s no account, server, or database to set up.

[Getting started](#getting-started) · [Writing notes](#writing-notes) · [Keyboard shortcuts](#keyboard-shortcuts) · [Storage and backups](#storage-and-backups)

[![Notepad2 in the Blackbird theme, showing the Visual toolbar, a timestamped sidebar, and a release checklist with tasks and a table](docs/screenshots/blackbird-visual.png)](docs/screenshots/blackbird-visual.png)

*The running app in Blackbird, the default theme. In Visual mode you edit formatted text directly.*

## Getting started

Download the archive for your platform from [GitHub Releases](https://github.com/s4njee/notepad2/releases). Releases ship as a Windows x64 `.zip` containing `notepad2.exe`, macOS `.zip` bundles for Apple silicon and Intel, and a Linux x64 `.tar.gz` containing `notepad2`. The macOS builds are ad-hoc signed and not notarized. Each release includes SHA-256 checksums.

To build from a local checkout, you’ll need **Rust 1.92 or newer**, Cargo, Git, and the system libraries required by the GPUI backend. On Linux, use a Wayland or X11 session. If Cargo reports a missing `pkg-config` dependency such as Fontconfig or xkbcommon, install the corresponding development package for your distribution. The first build fetches Rust dependencies and a pinned revision of `mkit-core`.

Start the development build from the repository root.

```sh
cargo run --locked
```

On Linux, run `./tools/install.sh` to build and install for the current user. It installs the binary to `${XDG_BIN_HOME:-$HOME/.local/bin}` and adds a **Notepad2** entry and icon to your desktop launcher. If the bin directory is on `PATH`, you can also launch the app with `notepad2`.

To uninstall, run `./tools/install.sh --uninstall`. This removes the application and launcher, but leaves your notes and settings in place.

## Writing notes

- **Visual** is the default for new Markdown notes. Select text and use the toolbar for headings, bold, italic, strikethrough, inline code, lists, task checkboxes, quotes, links, images, rules, tables, and fenced code blocks. Open **More** for additional controls, including table row and column actions.
- **Source** shows the underlying Markdown, with highlighting. Both modes edit the same note and share undo history, so switching modes doesn’t rewrite the file. Notes larger than 512 KiB open in Source to keep editing responsive.
- **Find and Replace** searches displayed text in Visual and the exact Markdown in Source. If a replacement would cross formatting that can’t safely be changed in Visual, Notepad2 reveals it in Source. **Go To** jumps to a source line.
- **Photos and illustrations** can be inserted from local PNG, JPEG, WebP, or GIF files. The app manages a copy inside the note store. It doesn’t automatically fetch remote images.
- **Themes and layout** are in **File → Settings**. Choose Blackbird, mkit Light, mkit Dark, or Classic, adjust the editor font and zoom, and hide or resize the sidebar if you prefer a simpler window.

[![The same Blackbird window in Source mode, showing raw Markdown for the headings, tasks, table, and inline code](docs/screenshots/blackbird-source.png)](docs/screenshots/blackbird-source.png)

*The same note in Source mode. Both screenshots were captured from the running app using sample notes.*

### Import, export, and legacy notes

| Action | What happens |
| --- | --- |
| **File → Import…** | Copies `.md` and `.markdown` in as Markdown, and `.txt` in as literal text. The import limit is 16 MiB per file. |
| **File → Import with Images…** | Also copies supported relative images from the Markdown file’s directory tree into the app’s store. |
| **File → Export…** | Writes Markdown source and its referenced managed images, or a `.txt` file for a plain-text note. |
| **File → Export Plain Text…** | Writes readable text from a Markdown note without its formatting syntax. |
| **Format → Convert to Markdown Copy…** | Creates a Markdown version of a plain-text note while leaving the original intact. |

Existing `.txt` notes are never silently reinterpreted as Markdown. A literal note starting with `.LOG` still gets a timestamp appended when opened. Markdown support is CommonMark plus tables, task lists, and strikethrough. Raw HTML is shown as text.

## Keyboard shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+N` | New note |
| `Ctrl+Tab` / `Ctrl+Shift+Tab` | Next / previous note |
| `Ctrl+O` / `Ctrl+Shift+S` | Import / export |
| `F2` / `F5` | Rename note / insert the current time and date |
| `F6` | Focus the Markdown toolbar or return to the note. Use arrow keys and `Enter` on the toolbar. |
| `Ctrl+B` / `Ctrl+I` | Bold / italic in a Markdown note |
| `Ctrl+Shift+C` / `Ctrl+Shift+V` | Copy / paste Markdown explicitly |
| `Ctrl+F` / `Ctrl+H` / `Ctrl+G` | Find / Replace / Go To |
| `F3` / `Shift+F3` | Next / previous search result |
| `Ctrl+Z` / `Ctrl+Y` | Undo / redo |
| `Ctrl+Shift+B` | Show or hide the note sidebar |
| `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | Zoom in / out / reset |
| `Ctrl+,` | Settings |

## Storage and backups

Notepad2 uses your platform’s per-user data directory. On Linux the default is `${XDG_DATA_HOME:-$HOME/.local/share}/notepad2`; `NOTEPAD2_DATA` overrides it on every platform. New notes are saved as UTF-8 `.md` files and appear in the sidebar grouped by creation date. Edits normally save after a 750 ms pause, and pending edits are flushed when you switch notes, leave the window, or quit. The status bar shows whether the current note is saving, saved, or needs a retry.

```text
notepad2/
├── notes/          Markdown notes and legacy .txt notes
├── assets/         Local images, grouped by note ID
├── trash/          Deleted notes and their recovery metadata
├── index.json      Note IDs and timestamps
└── settings.json   Theme, editor preferences, and window state
```

Back up the **whole directory** if you want to keep images, timestamps, and deleted notes as well as the text. To take a single note elsewhere, use **Export**. Deleted notes can be brought back through **Edit → Undo Delete Note** during the current session, with recovery copies on disk for later retrieval.

Use a temporary directory to try Notepad2 without touching your usual notes.

```sh
NOTEPAD2_DATA="$(mktemp -d)" cargo run --locked
```

Set `NOTEPAD2_LOG=info` to see more detail in the terminal when troubleshooting.

## Development

```sh
cargo check --locked --all-targets
cargo test --locked
```

- [Editor](src/editor.rs), [Markdown projection](src/markdown.rs), and [toolbar](src/markdown_toolbar.rs) share one editable source buffer.
- [Store](src/store.rs) and [background writer](src/writer.rs) handle local files, timestamps, and saves.
- [Markdown implementation plan](plan-markdown.md) records the design, migration decisions, verification, and remaining manual checks. The [original project plan](plan.md) covers the desktop shell and design history.
- [Blackbird token provenance](design/PROVENANCE.md) documents where the default palette comes from.

## License

The app’s [Cargo manifest](Cargo.toml) declares MIT. The bundled Inter fonts are distributed under the [SIL Open Font License](assets/fonts/OFL.txt).
