//! Shared commands for the visual toolbar, keyboard, and the Format menu.
use std::ops::Range;

use gpui::{
    Action, App, Context, FocusHandle, Focusable, FontWeight, KeyDownEvent, PathPromptOptions,
    Window, actions, div, prelude::*, px,
};
use jiff::Timestamp;

use crate::{
    app::Notepad,
    dialog::{self, Modal},
    markdown::{self, Block, Edit, Mark, Mode, TableOp},
    store::NoteFormat,
    theme::{ActiveTheme, Bevel},
};

actions!(notepad, [FocusToolbar]);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Command {
    Mode(Mode),
    Mark(Mark),
    Block(Block),
    Link,
    OpenLink,
    Image,
    Rule,
    Code,
    Table,
    TableEdit(TableOp),
    More,
    Convert,
}

#[derive(Clone, PartialEq, Action)]
#[action(namespace = notepad, no_json)]
pub(crate) struct MarkdownCommand(pub Command);

#[derive(Clone, Copy)]
pub(crate) enum MarkdownField {
    Link,
    Code,
    Table,
    Convert,
}

pub(crate) struct Toolbar {
    pub focus: FocusHandle,
    pub expanded: bool,
    index: usize,
}

impl Toolbar {
    pub fn new(cx: &mut Context<Notepad>) -> Self {
        Self {
            focus: cx.focus_handle(),
            expanded: false,
            index: 0,
        }
    }
}

struct Tip(&'static str);
impl Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *cx.theme();
        div()
            .bg(t.panel_bg)
            .text_color(t.text)
            .border_1()
            .border_color(t.divider)
            .px(px(7.))
            .py(px(4.))
            .text_size(px(t.type_meta))
            .child(self.0)
    }
}

#[derive(Clone, Copy)]
struct Control {
    label: &'static str,
    title: &'static str,
    command: Command,
}

const fn control(label: &'static str, title: &'static str, command: Command) -> Control {
    Control {
        label,
        title,
        command,
    }
}

impl Notepad {
    pub(crate) fn markdown_handlers<E: InteractiveElement>(
        &self,
        root: E,
        cx: &mut Context<Self>,
    ) -> E {
        root.on_action(
            cx.listener(|app, a: &MarkdownCommand, window, cx| app.run_markdown(a.0, window, cx)),
        )
        .on_action(cx.listener(|app, _: &FocusToolbar, window, cx| {
            if app.editor.read(cx).mode().is_some() {
                if app.toolbar.focus.is_focused(window) {
                    app.focus_editor(window, cx);
                } else {
                    window.focus(&app.toolbar.focus, cx);
                }
                cx.notify();
            }
        }))
    }

    pub(crate) fn markdown_command_enabled(&self, command: Command, cx: &App) -> bool {
        let ed = self.editor.read(cx);
        match command {
            Command::Mode(Mode::Visual) => !ed.is_large_markdown(),
            Command::Mode(Mode::Source) | Command::More => true,
            Command::Convert => ed.mode().is_none() && !ed.text().trim().is_empty(),
            Command::OpenLink => ed.projection().is_some_and(|p| {
                p.targets.iter().any(|t| {
                    !t.image
                        && t.range.start <= ed.selection().start
                        && ed.selection().end <= t.range.end
                        && markdown::safe_link(&t.destination)
                })
            }),
            Command::TableEdit(_) => {
                !ed.read_only()
                    && ed.projection().is_some_and(|p| {
                        p.tables
                            .iter()
                            .any(|t| t.range.contains(&ed.selection().start))
                    })
            }
            _ => ed.mode().is_some() && !ed.read_only() && !ed.is_large_markdown(),
        }
    }

    pub(crate) fn run_markdown(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.markdown_command_enabled(command, cx) {
            return;
        }
        match command {
            Command::More => {
                self.toolbar.expanded = !self.toolbar.expanded;
                window.focus(&self.toolbar.focus, cx);
                cx.notify();
            }
            Command::Mode(mode) => {
                self.change_markdown_mode(mode, true, cx);
                self.focus_editor(window, cx);
            }
            Command::Mark(mark) => {
                self.editor.update(cx, |e, cx| e.format_mark(mark, cx));
                self.focus_editor(window, cx);
            }
            Command::Block(kind) => {
                self.editor.update(cx, |e, cx| {
                    let edit = markdown::block(e.text(), e.selection(), kind);
                    e.apply_edit(edit, cx);
                });
                self.focus_editor(window, cx);
            }
            Command::Link => self.open_markdown_field(MarkdownField::Link, window, cx),
            Command::OpenLink => {
                let ed = self.editor.read(cx);
                if let Some(target) = ed.projection().and_then(|p| {
                    p.targets.iter().find(|t| {
                        !t.image
                            && t.range.start <= ed.selection().start
                            && ed.selection().end <= t.range.end
                    })
                }) && markdown::safe_link(&target.destination)
                {
                    cx.open_url(&target.destination);
                }
                self.focus_editor(window, cx);
            }
            Command::Code => self.open_markdown_field(MarkdownField::Code, window, cx),
            Command::Table => self.open_markdown_field(MarkdownField::Table, window, cx),
            Command::Convert => self.open_markdown_field(MarkdownField::Convert, window, cx),
            Command::Image => self.insert_markdown_image(window, cx),
            Command::Rule => {
                self.insert_markdown_block("---", 3, window, cx);
            }
            Command::TableEdit(op) => {
                let ed = self.editor.read(cx);
                let cursor = ed.selection().start;
                let edit = ed
                    .projection()
                    .and_then(|p| p.tables.iter().find(|t| t.range.contains(&cursor)))
                    .and_then(|t| markdown::table_edit(ed.text(), t, cursor, op));
                if let Some(edit) = edit {
                    self.editor.update(cx, |e, cx| e.apply_edit(edit, cx));
                } else {
                    self.notify_user("The header row and last column can't be removed.", cx);
                }
                self.focus_editor(window, cx);
            }
        }
    }

    fn toolbar_rows(&self, window: &Window) -> (Vec<Control>, Vec<Control>) {
        use Command::*;
        let compact = f32::from(window.bounds().size.width)
            - if self.settings.sidebar_visible {
                self.settings.sidebar_width
            } else {
                0.
            }
            < 690.;
        let mut first = vec![
            control("Visual", "Visual editing", Mode(markdown::Mode::Visual)),
            control(
                "Source",
                "Edit Markdown source",
                Mode(markdown::Mode::Source),
            ),
            control("B", "Bold (Ctrl+B)", Mark(markdown::Mark::Bold)),
            control("I", "Italic (Ctrl+I)", Mark(markdown::Mark::Italic)),
        ];
        let common = [
            control("H1", "Heading 1", Block(markdown::Block::Heading(1))),
            control("List", "Bulleted list", Block(markdown::Block::Bullet)),
            control("Tasks", "Task list", Block(markdown::Block::Task)),
            control("Link", "Insert or edit link", Link),
        ];
        let mut extra = Vec::new();
        if compact {
            extra.extend(common);
        } else {
            first.extend(common);
        }
        first.push(control("More", "More Markdown tools", More));
        extra.extend([
            control("Text", "Paragraph", Block(markdown::Block::Paragraph)),
            control("H2", "Heading 2", Block(markdown::Block::Heading(2))),
            control("H3", "Heading 3", Block(markdown::Block::Heading(3))),
            control("H4", "Heading 4", Block(markdown::Block::Heading(4))),
            control("H5", "Heading 5", Block(markdown::Block::Heading(5))),
            control("H6", "Heading 6", Block(markdown::Block::Heading(6))),
            control("Strike", "Strikethrough", Mark(markdown::Mark::Strike)),
            control("Inline code", "Inline code", Mark(markdown::Mark::Code)),
            control("1. List", "Numbered list", Block(markdown::Block::Ordered)),
            control("Quote", "Block quote", Block(markdown::Block::Quote)),
            control("Code block", "Insert or edit fenced code block", Code),
            control("Rule", "Horizontal rule", Rule),
            control("Image", "Insert local image", Image),
            control("Table", "Insert a table", Table),
            control("+ Row", "Add table row", TableEdit(TableOp::AddRow)),
            control("− Row", "Remove table row", TableEdit(TableOp::RemoveRow)),
            control(
                "+ Column",
                "Add table column",
                TableEdit(TableOp::AddColumn),
            ),
            control(
                "− Column",
                "Remove table column",
                TableEdit(TableOp::RemoveColumn),
            ),
            control("Open link", "Open the selected link", OpenLink),
        ]);
        (first, extra)
    }

    pub(crate) fn render_markdown_toolbar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = *cx.theme();
        let ed = self.editor.read(cx);
        let mode = ed.mode();
        let (first, mut extra) = self.toolbar_rows(window);
        if !self.toolbar.expanded {
            extra.clear();
        }
        let focussed = self.toolbar.focus.is_focused(window);
        let index = self.toolbar.index;
        let is_large = ed.is_large_markdown();
        let buttons = first
            .iter()
            .chain(&extra)
            .copied()
            .enumerate()
            .map(|(i, c)| {
                let active = match c.command {
                    Command::Mode(m) => mode == Some(m),
                    Command::Mark(m) => ed.mark_active(m),
                    Command::More => self.toolbar.expanded,
                    Command::Block(kind) if !is_large => {
                        let sel = ed.selection();
                        let line = markdown::hard_line(ed.text(), sel.start);
                        !matches!(kind, Block::Paragraph)
                            && markdown::block_prefix(&ed.text()[line]).0 == kind
                    }
                    _ => false,
                };
                let enabled = self.markdown_command_enabled(c.command, cx);
                let mixed = matches!(c.command, Command::Mark(m) if ed.mark_mixed(m));
                let button = div()
                    .id(("markdown-tool", i))
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .h(px(25.))
                    .px(px(5.))
                    .border_1()
                    .border_color(if focussed && index == i || mixed {
                        t.focus
                    } else if active {
                        t.control_border
                    } else {
                        t.chrome_bg
                    })
                    .when(!t.classic, |d| d.rounded(px(t.radius_control)))
                    .text_color(if enabled { t.text } else { t.text_disabled })
                    .when(active, |d| d.bg(t.selected_bg))
                    .when(c.command == Command::Mark(Mark::Bold), |d| {
                        d.font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(c.command == Command::Mark(Mark::Italic), |d| d.italic())
                    .when(enabled, |d| {
                        d.hover(|d| d.bg(t.control_hover)).on_click(cx.listener(
                            move |app, _, window, cx| {
                                app.toolbar.index = i;
                                app.run_markdown(c.command, window, cx);
                            },
                        ))
                    })
                    .tooltip(move |_, cx| cx.new(|_| Tip(c.title)).into())
                    .child(c.label);
                t.bevel(button, if active { Bevel::Sunken } else { Bevel::Raised })
                    .into_any_element()
            })
            .collect::<Vec<_>>();
        let mut buttons = buttons.into_iter();
        let primary = div()
            .flex()
            .flex_wrap()
            .gap(px(3.))
            .children(buttons.by_ref().take(first.len()));
        let more = div()
            .id("markdown-tools-overflow")
            .max_h(px(125.))
            .overflow_y_scroll()
            .flex()
            .flex_wrap()
            .gap(px(3.))
            .children(buttons);
        div()
            .id("markdown-toolbar")
            .track_focus(&self.toolbar.focus)
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap(px(3.))
            .p(px(3.))
            .bg(t.chrome_bg)
            .border_b_1()
            .border_color(t.border)
            .text_size(px(t.type_control))
            .on_key_down(cx.listener(Self::markdown_toolbar_key))
            .child(primary)
            .when(!extra.is_empty(), |d| d.child(more))
            .when(is_large, |d| {
                d.child(
                    div()
                        .text_color(t.text_muted)
                        .child("Large note · visual editing is off"),
                )
            })
    }

    fn markdown_toolbar_key(
        &mut self,
        e: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (mut buttons, extra) = self.toolbar_rows(window);
        if self.toolbar.expanded {
            buttons.extend(extra);
        }
        let n = buttons.len();
        self.toolbar.index = self.toolbar.index.min(n - 1);
        match e.keystroke.key.as_str() {
            "right" | "down" | "left" | "up" => {
                let step = if matches!(e.keystroke.key.as_str(), "right" | "down") {
                    1
                } else {
                    n - 1
                };
                for _ in 0..n {
                    self.toolbar.index = (self.toolbar.index + step) % n;
                    if self.markdown_command_enabled(buttons[self.toolbar.index].command, cx) {
                        break;
                    }
                }
            }
            "enter" | "space" => self.run_markdown(buttons[self.toolbar.index].command, window, cx),
            "escape" | "tab" => self.focus_editor(window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn open_markdown_field(
        &mut self,
        field: MarkdownField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let e = self.editor.read(cx);
        if matches!(field, MarkdownField::Link)
            && let Some(target) = link_selection(e)
            && markdown::link_destination(e.text(), target).is_none()
        {
            let range = target.range.clone();
            self.change_markdown_mode(Mode::Source, false, cx);
            self.editor.update(cx, |e, cx| e.select_range(range, cx));
            self.notify_user(
                "Edit the shared link destination in Source to keep its reference intact.",
                cx,
            );
            self.focus_editor(window, cx);
            return;
        }
        let initial = match field {
            MarkdownField::Link => {
                link_selection(e).map_or("https://".to_owned(), |t| t.destination.clone())
            }
            MarkdownField::Code => {
                code_block(e).map_or(String::new(), |(_, r)| e.text()[r].trim().to_owned())
            }
            MarkdownField::Table => "3 × 2".into(),
            MarkdownField::Convert => String::new(),
        };
        self.markdown_input = Some(field);
        self.markdown_field.error = None;
        self.markdown_field
            .field
            .update(cx, |e, cx| e.set_field_text(&initial, cx));
        self.open_modal(Modal::Markdown, window, cx);
        if !matches!(field, MarkdownField::Convert) {
            window.focus(&self.markdown_field.field.focus_handle(cx), cx);
        }
    }

    pub(crate) fn render_markdown_dialog(
        &self,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let t = *cx.theme();
        let field = self.markdown_input.unwrap_or(MarkdownField::Link);
        let (title, text, ok) = match field {
            MarkdownField::Link => (
                "Markdown Link",
                "Enter an HTTP, HTTPS, or email URL. Ctrl+click a link to open it in Visual mode.",
                "Apply",
            ),
            MarkdownField::Code => (
                "Code Block",
                "Optional language, for example rust or python.",
                "Apply",
            ),
            MarkdownField::Table => (
                "Insert Table",
                "Enter the number of columns × body rows. The header is added separately.",
                "Insert",
            ),
            MarkdownField::Convert => (
                "Convert to Markdown Copy",
                "Preview of the new note. The original remains unchanged.",
                "Create Copy",
            ),
        };
        let preview = matches!(field, MarkdownField::Convert).then(|| {
            let text = self.editor.read(cx).text();
            let out = markdown::escape(&text[..text.floor_char_boundary(text.len().min(1024))]);
            div()
                .max_h(px(115.))
                .overflow_hidden()
                .font_family("Liberation Mono")
                .child(out)
        });
        dialog::panel(&t, "markdown-dialog", &self.dialog_focus, 375., title)
            .child(div().child(text))
            .children(preview)
            .when(!matches!(field, MarkdownField::Convert), |d| {
                d.child(dialog::field(&t, true).child(self.markdown_field.field.clone()))
            })
            .child(dialog::error_line(&t, self.markdown_field.error.clone()))
            .child(
                dialog::footer()
                    .child(dialog::button(&t, "markdown-confirm", ok, true).on_click(
                        cx.listener(|app, _, window, cx| app.markdown_submit(window, cx)),
                    ))
                    .child(
                        dialog::button(&t, "markdown-cancel", "Cancel", false).on_click(
                            cx.listener(|app, _, window, cx| app.close_modal(window, cx)),
                        ),
                    ),
            )
    }

    pub(crate) fn markdown_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.markdown_input else {
            return;
        };
        let value = self.markdown_field.field.read(cx).text().trim().to_owned();
        let ed = self.editor.read(cx);
        let raw = ed.text();
        let nl = markdown::newline_for(raw);
        let result = match field {
            MarkdownField::Convert => {
                let text = markdown::escape(raw);
                let id = self.store.create_as(Timestamp::now(), NoteFormat::Markdown);
                self.store.set_text(&id, &text, Timestamp::now());
                self.writer.save(self.store.save_job(&id));
                self.close_modal(window, cx);
                self.select(id, window, cx);
                self.scroll_sidebar_to_current();
                return;
            }
            MarkdownField::Link => {
                if !markdown::safe_link(&value) {
                    Err("Use an http:, https:, or mailto: URL.")
                } else {
                    let destination = value
                        .replace(' ', "%20")
                        .replace('<', "%3C")
                        .replace('>', "%3E");
                    if let Some(target) = link_selection(ed)
                        && let Some(range) = markdown::link_destination(raw, target)
                    {
                        let text = if target.link_type == pulldown_cmark::LinkType::Inline {
                            format!("<{destination}>")
                        } else {
                            destination
                        };
                        let old = ed.selection();
                        let map = |at: usize| {
                            if at >= range.end {
                                at.saturating_add_signed(text.len() as isize - range.len() as isize)
                            } else {
                                at.min(range.start)
                            }
                        };
                        let selection = if target.link_type == pulldown_cmark::LinkType::Inline {
                            map(old.start)..map(old.end)
                        } else {
                            range.start..range.start + text.len()
                        };
                        Ok(Edit {
                            range,
                            text,
                            selection,
                        })
                    } else {
                        let r = ed.selection();
                        let label = ed.selected_plain();
                        let label = if label.trim().is_empty() {
                            "Link".into()
                        } else {
                            markdown::escape(&label)
                        };
                        let end = r.start + label.len() + 1;
                        Ok(Edit {
                            range: r,
                            text: format!("[{label}](<{destination}>)"),
                            selection: end..end,
                        })
                    }
                }
            }
            MarkdownField::Code => {
                if value.chars().any(|c| {
                    !(c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '_' | '.' | '#'))
                }) {
                    Err("Use letters, numbers, or + - _ . # in the language name.")
                } else if let Some((_, language)) = code_block(ed) {
                    let delta = value.len() as isize - language.len() as isize;
                    let map = |at: usize| {
                        if at > language.end {
                            at.saturating_add_signed(delta)
                        } else {
                            at.min(language.start)
                        }
                    };
                    let caret = ed.selection();
                    let selection = map(caret.start)..map(caret.end);
                    Ok(Edit {
                        range: language,
                        text: value,
                        selection,
                    })
                } else {
                    let selected = ed.selected_plain();
                    let fence = "`".repeat((markdown::longest_run(&selected, '`') + 1).max(3));
                    let inner = fence.len() + value.len() + nl.len();
                    let block = format!("{fence}{value}{nl}{selected}{nl}{fence}");
                    Ok(insert_block(raw, ed.selection(), &block, inner))
                }
            }
            MarkdownField::Table => {
                let dims: Vec<_> = value
                    .split(['×', 'x', 'X'])
                    .map(|s| s.trim().parse::<usize>())
                    .collect();
                if let [Ok(c @ 1..=16), Ok(r @ 0..=50)] = dims.as_slice() {
                    let block = markdown::make_table(*c, *r, nl);
                    let mut edit = insert_block(raw, ed.selection(), &block, 2);
                    edit.selection.end += "Heading".len();
                    Ok(edit)
                } else {
                    Err("Use 1–16 columns and 0–50 body rows, for example 3 × 2.")
                }
            }
        };
        match result {
            Ok(edit) => {
                self.editor.update(cx, |e, cx| e.apply_edit(edit, cx));
                self.close_modal(window, cx);
            }
            Err(error) => {
                self.markdown_field.error = Some(error.into());
                cx.notify();
            }
        }
    }

    fn insert_markdown_block(
        &mut self,
        block: &str,
        caret: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.editor.update(cx, |e, cx| {
            let edit = insert_block(e.text(), e.selection(), block, caret);
            e.apply_edit(edit, cx);
        });
        self.focus_editor(window, cx);
    }

    fn insert_markdown_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Insert Image".into()),
        });
        let id = self.current.clone();
        let root = self.store.asset_dir(&id);
        let expected = self.editor.read(cx).text().to_owned();
        let selection = self.editor.read(cx).selection();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let asset_root = root.clone();
            let result = cx
                .background_spawn(async move { crate::markdown_assets::insert(&asset_root, &path) })
                .await;
            let _ = this.update_in(cx, |app, window, cx| match result {
                Ok((relative, alt))
                    if app.current == id && app.editor.read(cx).text() == expected =>
                {
                    let text = format!("![{}]({relative})", markdown::escape(&alt));
                    let end = selection.start + text.len();
                    app.editor.update(cx, |e, cx| {
                        e.apply_edit(
                            Edit {
                                range: selection,
                                text,
                                selection: end..end,
                            },
                            cx,
                        )
                    });
                    app.focus_editor(window, cx);
                }
                Ok((relative, _)) => {
                    let _ = std::fs::remove_file(root.join(relative));
                    app.notify_user("Image not inserted because the note changed.", cx);
                }
                Err(e) => app.notify_user(format!("Couldn't insert image: {e}"), cx),
            });
        })
        .detach();
    }
}

fn link_selection(e: &crate::editor::Editor) -> Option<&markdown::Target> {
    let sel = e.selection();
    e.projection()?
        .targets
        .iter()
        .find(|t| !t.image && t.range.start <= sel.start && sel.end <= t.range.end)
}

fn code_block(e: &crate::editor::Editor) -> Option<(Range<usize>, Range<usize>)> {
    use pulldown_cmark::{CodeBlockKind, Event, Parser, Tag};
    let caret = e.selection().start;
    let source = e.text();
    Parser::new(source).into_offset_iter().find_map(|(ev, r)| {
        if !r.contains(&caret)
            || !matches!(ev, Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(_))))
        {
            return None;
        }
        let line = markdown::hard_line(source, r.start);
        let n = source[r.start..line.end]
            .bytes()
            .take_while(|&b| b == b'`' || b == b'~')
            .count();
        Some((r.clone(), r.start + n..line.end))
    })
}

fn insert_block(source: &str, range: Range<usize>, block: &str, inner: usize) -> Edit {
    let nl = markdown::newline_for(source);
    let before = &source[..range.start];
    let prefix = if before.is_empty() {
        String::new()
    } else if before.ends_with(nl) {
        nl.into()
    } else {
        nl.repeat(2)
    };
    let after = &source[range.end..];
    let suffix = if after.is_empty() || after.starts_with(nl) {
        nl.into()
    } else {
        nl.repeat(2)
    };
    let caret = range.start + prefix.len() + inner;
    Edit {
        range,
        text: format!("{prefix}{block}{suffix}"),
        selection: caret..caret,
    }
}
