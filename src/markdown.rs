//! A lossless source buffer's visual projection. Only explicit edit commands write source.
use std::ops::Range;

use pulldown_cmark::{Alignment, Event, LinkType, Options, Parser, Tag, TagEnd};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub const VISUAL_LIMIT: usize = 512 * 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Visual,
    Source,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: bool,
    pub muted: bool,
    pub heading: u8,
    pub wide: bool,
    pub table: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Bold,
    Italic,
    Strike,
    Code,
}

impl Mark {
    pub fn delimiter(self) -> &'static str {
        match self {
            Self::Bold => "**",
            Self::Italic => "*",
            Self::Strike => "~~",
            Self::Code => "`",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Segment {
    pub source: Range<usize>,
    pub display: Range<usize>,
    pub style: Style,
    /// True for ornaments or replacements, whose interior has no editable position.
    synthetic: bool,
}

#[derive(Debug, Clone)]
pub struct Target {
    pub range: Range<usize>,
    pub destination: String,
    pub image: bool,
    pub link_type: LinkType,
}

#[derive(Debug, Clone)]
pub struct Table {
    pub range: Range<usize>,
    pub rows: Vec<Vec<Range<usize>>>,
    alignment: Vec<Alignment>,
}

#[derive(Debug, Default)]
pub struct Projection {
    pub display: String,
    pub segments: Vec<Segment>,
    pub marks: Vec<(Mark, Range<usize>, Range<usize>)>,
    pub tasks: Vec<Range<usize>>,
    pub targets: Vec<Target>,
    pub tables: Vec<Table>,
    end: usize,
}

impl Projection {
    pub fn parse(source: &str, marked: Option<Range<usize>>) -> Self {
        let mut p = Self::default();
        let mut at = 0;
        let mut style = Style::default();
        let mut stack = Vec::new();
        let mut lists: Vec<Option<u64>> = Vec::new();
        let mut row_cell = 0;
        let opts =
            Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS | Options::ENABLE_STRIKETHROUGH;
        let parser = Parser::new_ext(source, opts);
        let mut definitions: Vec<_> = parser
            .reference_definitions()
            .iter()
            .map(|(_, def)| def.span.clone())
            .collect();
        definitions.sort_by_key(|r| r.start);
        let mut definitions = definitions.into_iter().peekable();
        for (event, r) in parser.into_offset_iter() {
            let tag = match &event {
                Event::Start(Tag::Strong) => Some((Mark::Bold, 2)),
                Event::Start(Tag::Emphasis) => Some((Mark::Italic, 1)),
                Event::Start(Tag::Strikethrough) => Some((
                    Mark::Strike,
                    source[r.clone()].bytes().take_while(|&b| b == b'~').count(),
                )),
                _ => None,
            };
            if let Some((m, n)) = tag {
                p.marks
                    .push((m, r.clone(), r.start + n..r.end.saturating_sub(n)));
            }
            // The end event carries the enclosing span, not the offset of the closing token.
            let is_end = matches!(event, Event::End(_));
            let boundary = if is_end { r.end } else { r.start };
            while definitions.peek().is_some_and(|def| def.end <= boundary) {
                let def = definitions.next().unwrap();
                if def.start >= at {
                    p.gap(source, at..def.start, marked.as_ref());
                    p.put(
                        &source[def.clone()],
                        def.clone(),
                        Style {
                            muted: true,
                            ..Style::default()
                        },
                        false,
                    );
                    at = def.end;
                }
            }
            match event {
                Event::Start(tag) => {
                    if !(style.table
                        && matches!(tag, Tag::TableRow)
                        && source[at..at.max(r.start)].contains('|'))
                    {
                        p.gap(source, at..at.max(r.start), marked.as_ref());
                    }
                    at = at.max(r.start);
                    stack.push(style);
                    match tag {
                        Tag::Heading { level, .. } => {
                            style.heading = level as u8;
                            style.bold = true;
                        }
                        Tag::Strong => style.bold = true,
                        Tag::Emphasis => style.italic = true,
                        Tag::Strikethrough => style.strike = true,
                        Tag::CodeBlock(kind) => {
                            style.code = true;
                            style.wide = true;
                            if let pulldown_cmark::CodeBlockKind::Fenced(language) = kind
                                && !language.trim().is_empty()
                            {
                                p.put(
                                    language.trim(),
                                    r.start..r.start,
                                    Style {
                                        muted: true,
                                        ..style
                                    },
                                    true,
                                );
                            }
                        }
                        Tag::Link {
                            dest_url,
                            link_type,
                            ..
                        }
                        | Tag::Image {
                            dest_url,
                            link_type,
                            ..
                        } => {
                            let image = matches!(source.as_bytes().get(r.start), Some(b'!'));
                            p.targets.push(Target {
                                range: r.clone(),
                                destination: dest_url.into_string(),
                                image,
                                link_type,
                            });
                            style.link = !image;
                            if image {
                                p.put(
                                    "▧ ",
                                    r.start..r.start,
                                    Style {
                                        muted: true,
                                        ..style
                                    },
                                    true,
                                );
                            }
                        }
                        Tag::List(n) => lists.push(n),
                        Tag::Item => {
                            let depth = lists.len().saturating_sub(1);
                            let line = hard_line(source, r.start);
                            let raw = &source[r.start..line.end];
                            let n = raw.find([' ', '\t']).map_or(raw.len(), |i| {
                                i + raw[i..]
                                    .bytes()
                                    .take_while(|&b| matches!(b, b' ' | b'\t'))
                                    .count()
                            });
                            let task = raw.get(n..).is_some_and(|s| {
                                s.starts_with("[ ]") || s.starts_with("[x]") || s.starts_with("[X]")
                            });
                            let bullet = if let Some(Some(n)) = lists.last_mut() {
                                let number = *n;
                                *n = n.saturating_add(1);
                                format!("{number}. ")
                            } else {
                                "• ".into()
                            };
                            let bullet = if task { "" } else { &bullet };
                            p.put(
                                &format!("{}{bullet}", "  ".repeat(depth)),
                                r.start..r.start + n,
                                Style {
                                    muted: true,
                                    ..style
                                },
                                true,
                            );
                            at = at.max(r.start + n);
                        }
                        Tag::BlockQuote(_) => p.put(
                            "▎ ",
                            r.start..r.start,
                            Style {
                                muted: true,
                                ..style
                            },
                            true,
                        ),
                        Tag::Table(alignment) => {
                            style.wide = true;
                            style.table = true;
                            p.tables.push(Table {
                                range: r.clone(),
                                rows: Vec::new(),
                                alignment,
                            });
                        }
                        Tag::TableHead | Tag::TableRow => {
                            style.bold |= matches!(tag, Tag::TableHead);
                            row_cell = 0;
                            if let Some(t) = p.tables.last_mut() {
                                t.rows.push(Vec::new());
                            }
                        }
                        Tag::TableCell => {
                            if row_cell > 0 {
                                p.put(
                                    "  │  ",
                                    r.start..r.start,
                                    Style {
                                        muted: true,
                                        ..style
                                    },
                                    true,
                                );
                            }
                            row_cell += 1;
                            if let Some(row) = p.tables.last_mut().and_then(|t| t.rows.last_mut()) {
                                row.push(r.clone());
                            }
                            if source[r.clone()].trim().is_empty() {
                                let at = r.start + r.len() / 2;
                                p.put(" ", at..at, style, true);
                            }
                        }
                        _ => {}
                    }
                }
                Event::End(tag) => {
                    // Inline closers and table delimiters are hidden. Block tails still carry line breaks.
                    let inline = matches!(
                        tag,
                        TagEnd::Emphasis
                            | TagEnd::Strong
                            | TagEnd::Strikethrough
                            | TagEnd::Link
                            | TagEnd::Image
                            | TagEnd::TableCell
                    );
                    if !inline {
                        p.gap(source, at..at.max(r.end), marked.as_ref());
                    } else if let Some(m) =
                        marked.as_ref().filter(|m| m.start < r.end && at < m.end)
                    {
                        let visible = at.max(m.start)..r.end.min(m.end);
                        p.put(&source[visible.clone()], visible, style, false);
                    }
                    at = at.max(r.end);
                    style = stack.pop().unwrap_or_default();
                }
                event => {
                    if r.start < at {
                        continue;
                    }
                    let escaped = matches!(event, Event::Text(_))
                        && at < r.start
                        && source.as_bytes()[r.start - 1] == b'\\'
                        && source[r.clone()]
                            .as_bytes()
                            .first()
                            .is_some_and(u8::is_ascii_punctuation);
                    let start = r.start - usize::from(escaped);
                    let tight = (at < start
                        && source[at..start].chars().all(|c| matches!(c, ' ' | '\t')))
                        && (style.wide && !style.code
                            || p.tasks.last().is_some_and(|t| t.end == at));
                    if !tight {
                        p.gap(source, at..start, marked.as_ref());
                    }
                    match event {
                        Event::Text(s) | Event::Html(s) | Event::InlineHtml(s) => {
                            let raw = &source[start..r.end];
                            if marked
                                .as_ref()
                                .is_some_and(|m| m.start < r.end && r.start < m.end)
                            {
                                p.put(raw, start..r.end, style, false);
                            } else if escaped && r.start < r.end && raw[1..] == *s {
                                let n = s.chars().next().map_or(0, char::len_utf8);
                                p.put(&s[..n], start..r.start + n, style, true);
                                p.put(&s[n..], r.start + n..r.end, style, false);
                            } else {
                                p.text(&s, raw, start, style);
                            }
                        }
                        Event::Code(s) => {
                            let raw = &source[r.clone()];
                            let n = raw.bytes().take_while(|&b| b == b'`').count();
                            let mut inner = r.start + n..r.end - n;
                            if source[inner.clone()] != *s
                                && source[inner.clone()].starts_with(' ')
                                && source[inner.clone()].ends_with(' ')
                                && inner.len() >= 2
                            {
                                inner.start += 1;
                                inner.end -= 1;
                            }
                            p.marks.push((Mark::Code, r.clone(), inner.clone()));
                            p.text(
                                &s,
                                &source[inner.clone()],
                                inner.start,
                                Style {
                                    code: true,
                                    ..style
                                },
                            );
                        }
                        Event::SoftBreak | Event::HardBreak => {
                            p.put("\n", r.clone(), style, &source[r.clone()] != "\n")
                        }
                        Event::Rule => p.put(
                            "━━━━━━━━━━━━━━━━",
                            r.clone(),
                            Style {
                                muted: true,
                                ..style
                            },
                            true,
                        ),
                        Event::TaskListMarker(done) => {
                            p.tasks.push(r.clone());
                            p.put(if done { "☑ " } else { "☐ " }, r.clone(), style, true);
                        }
                        _ => p.put(&source[r.clone()], r.clone(), style, false),
                    }
                    at = r.end;
                }
            }
        }
        for def in definitions {
            if def.start >= at {
                p.gap(source, at..def.start, marked.as_ref());
                p.put(
                    &source[def.clone()],
                    def.clone(),
                    Style {
                        muted: true,
                        ..Style::default()
                    },
                    false,
                );
                at = def.end;
            }
        }
        p.gap(source, at..source.len(), marked.as_ref());
        p.end = source.len();
        p.pad_tables(source);
        p
    }

    fn pad_tables(&mut self, source: &str) {
        let mut padding = Vec::new();
        for table in &self.tables {
            let n = table.alignment.len();
            let mut widths = vec![1; n];
            let cells: Vec<_> = table
                .rows
                .iter()
                .flat_map(|row| row.iter().enumerate())
                .filter_map(|(i, cell)| {
                    if i >= n {
                        return None;
                    }
                    let raw = &source[cell.clone()];
                    let text = raw.trim();
                    let at = if text.is_empty() {
                        cell.start + cell.len() / 2
                    } else {
                        cell.start + raw.len() - raw.trim_start().len()
                    };
                    let past = at + text.len();
                    let view = self.view_at(at)..self.view_at(past);
                    let width = self.display[view.clone()].width().max(1);
                    widths[i] = widths[i].max(width);
                    Some((i, at, past, view, width))
                })
                .collect();
            for (i, at, past, view, width) in cells {
                let space = widths[i].saturating_sub(width).min(80);
                let left = match table.alignment[i] {
                    Alignment::Right => space,
                    Alignment::Center => space / 2,
                    _ => 0,
                };
                if left > 0 {
                    padding.push((view.start, at, left));
                }
                if space > left {
                    padding.push((view.end, past, space - left));
                }
            }
        }
        if padding.is_empty() {
            return;
        }
        padding.sort_unstable_by_key(|&(view, src, _)| (view, src));
        let segments = std::mem::take(&mut self.segments);
        let display = std::mem::take(&mut self.display);
        let mut padding = padding.into_iter().peekable();
        for s in segments {
            // Padding is inserted at cell boundaries, between the cell and the separator.
            while padding.peek().is_some_and(|pad| pad.0 <= s.display.start) {
                let (_, src, n) = padding.next().unwrap();
                self.put(
                    &" ".repeat(n),
                    src..src,
                    Style {
                        table: true,
                        wide: true,
                        ..Style::default()
                    },
                    true,
                );
            }
            self.put(&display[s.display], s.source, s.style, s.synthetic);
        }
        for (_, src, n) in padding {
            self.put(
                &" ".repeat(n),
                src..src,
                Style {
                    table: true,
                    wide: true,
                    ..Style::default()
                },
                true,
            );
        }
    }

    fn put(&mut self, visible: &str, source: Range<usize>, style: Style, synthetic: bool) {
        if visible.is_empty() {
            return;
        }
        let start = self.display.len();
        self.display.push_str(visible);
        self.segments.push(Segment {
            source,
            display: start..self.display.len(),
            style,
            synthetic,
        });
    }

    fn text(&mut self, visible: &str, raw: &str, at: usize, style: Style) {
        if visible == raw {
            self.put(visible, at..at + raw.len(), style, false);
        } else if raw.contains('\r') && visible == raw.replace("\r\n", "\n").replace('\r', "\n") {
            for (i, l) in raw.split_inclusive('\r').scan(0, |i, l| {
                let at = *i;
                *i += l.len();
                Some((at, l))
            }) {
                // A CR in CRLF is skipped. A lone CR is a source-mapped newline.
                let t = l.strip_suffix('\r').unwrap_or(l);
                self.put(t, at + i..at + i + t.len(), style, false);
                if t.len() < l.len() && raw.as_bytes().get(i + l.len()) != Some(&b'\n') {
                    self.put("\n", at + i + t.len()..at + i + l.len(), style, true);
                }
            }
        } else {
            self.put(visible, at..at + raw.len(), style, true);
        }
    }

    fn gap(&mut self, source: &str, range: Range<usize>, marked: Option<&Range<usize>>) {
        if range.is_empty() {
            return;
        }
        let raw = &source[range.clone()];
        // Preserve physical line breaks and whitespace between inline events, not their markup.
        // Do not turn the line break inside a closing fence into a separate selectable marker.
        if raw.chars().all(char::is_whitespace) && !raw.contains('\r') {
            self.put(raw, range, Style::default(), false);
            return;
        }
        for (i, ch) in raw.char_indices() {
            let from = range.start + i;
            let span = from..from + ch.len_utf8();
            if ch == '\n' || marked.is_some_and(|m| m.contains(&from)) {
                self.put(&source[span.clone()], span, Style::default(), false);
            } else if ch == '\r' && source.as_bytes().get(from + 1) != Some(&b'\n') {
                self.put("\n", span, Style::default(), true);
            }
        }
    }

    pub fn view_at(&self, source: usize) -> usize {
        let i = self.segments.partition_point(|s| s.source.end <= source);
        match self.segments.get(i) {
            Some(s) if source > s.source.start && !s.synthetic => {
                s.display.start + source - s.source.start
            }
            Some(s)
                if source > s.source.start && (source - s.source.start) * 2 > s.source.len() =>
            {
                s.display.end
            }
            Some(s) => s.display.start,
            None => self.display.len(),
        }
    }

    /// Choose the right or left source edge at a display offset shared by hidden tokens.
    pub fn source_at(&self, view: usize, right: bool) -> usize {
        let i = self.segments.partition_point(|s| {
            if right {
                s.display.end <= view
            } else {
                s.display.end < view
            }
        });
        match self.segments.get(i) {
            Some(s) if !s.synthetic => {
                s.source.start + view.saturating_sub(s.display.start).min(s.display.len())
            }
            Some(s) if (view.saturating_sub(s.display.start)) * 2 > s.display.len() => s.source.end,
            Some(s) => s.source.start,
            None => self.segments.last().map_or(self.end, |s| s.source.end),
        }
    }

    pub fn source_range(&self, r: Range<usize>) -> Range<usize> {
        let a = self.source_at(r.start, true);
        let b = self.source_at(r.end, false);
        a..a.max(b)
    }

    pub fn insertion_at(&self, requested: usize) -> usize {
        let view = self.view_at(requested);
        let a = self.source_at(view, false);
        let b = self.source_at(view, true);
        // Keep a valid point's affinity, including before a closing emphasis marker.
        // A Source caret before a hidden heading/list prefix is not a valid insertion point.
        if requested == a || requested == b {
            requested
        } else if requested < a.min(b) {
            b
        } else if requested > a.max(b) && view == self.display.len() {
            requested
        } else {
            b
        }
    }

    pub fn is_literal(&self, r: &Range<usize>) -> bool {
        let i = self.segments.partition_point(|s| s.source.end <= r.start);
        self.segments
            .get(i)
            .is_some_and(|s| !s.synthetic && s.source.start <= r.start && r.end <= s.source.end)
    }

    pub fn grapheme(&self, source: usize, forward: bool) -> usize {
        let at = self.view_at(source);
        let next = if forward {
            self.display[at..]
                .grapheme_indices(true)
                .nth(1)
                .map_or(self.display.len(), |(i, _)| at + i)
        } else {
            self.display[..at]
                .grapheme_indices(true)
                .next_back()
                .map_or(0, |(i, _)| i)
        };
        if next == at {
            return source;
        }
        self.source_at(next, !forward)
    }

    pub fn mark_covering(
        &self,
        m: Mark,
        r: &Range<usize>,
    ) -> Option<&(Mark, Range<usize>, Range<usize>)> {
        self.marks.iter().find(|(mark, full, inner)| {
            *mark == m && ((inner.start <= r.start && r.end <= inner.end) || full == r)
        })
    }
}

pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if matches!(
            ch,
            '\\' | '`'
                | '*'
                | '_'
                | '{'
                | '}'
                | '['
                | ']'
                | '<'
                | '>'
                | '('
                | ')'
                | '#'
                | '+'
                | '-'
                | '.'
                | '!'
                | '|'
                | '~'
                | '&'
                | '='
        ) {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

pub fn safe_link(target: &str) -> bool {
    !target.chars().any(char::is_control)
        && target.split_once(':').is_some_and(|(scheme, value)| {
            !value.is_empty()
                && matches!(
                    scheme.to_ascii_lowercase().as_str(),
                    "http" | "https" | "mailto"
                )
        })
}

pub fn link_destination(source: &str, target: &Target) -> Option<Range<usize>> {
    let raw = &source[target.range.clone()];
    match target.link_type {
        LinkType::Autolink | LinkType::Email => Some(target.range.start + 1..target.range.end - 1),
        LinkType::Inline => {
            // Keep the label and title byte-for-byte. Locate the unescaped closing label bracket.
            let mut depth = 0usize;
            let mut escaped = false;
            let mut begin = None;
            for (i, c) in raw.char_indices() {
                if escaped {
                    escaped = false;
                    continue;
                }
                match c {
                    '\\' => escaped = true,
                    '[' => depth += 1,
                    ']' => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 && raw[i + 1..].starts_with('(') {
                            begin = Some(i + 2);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let mut begin = begin?;
            begin += raw[begin..].len() - raw[begin..].trim_start().len();
            let tail = &raw[begin..];
            if let Some(angle) = tail.strip_prefix('<') {
                let end = angle.find('>')?;
                return Some(target.range.start + begin..target.range.start + begin + end + 2);
            }
            let mut nested = 0usize;
            let mut escaped = false;
            for (i, c) in tail.char_indices() {
                if escaped {
                    escaped = false;
                    continue;
                }
                match c {
                    '\\' => escaped = true,
                    '(' => nested += 1,
                    ')' if nested > 0 => nested -= 1,
                    ')' => return Some(target.range.start + begin..target.range.start + begin + i),
                    c if c.is_whitespace() && nested == 0 => {
                        return Some(target.range.start + begin..target.range.start + begin + i);
                    }
                    _ => {}
                }
            }
            None
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Block {
    Paragraph,
    Heading(u8),
    Bullet,
    Ordered,
    Task,
    Quote,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<usize>,
    pub text: String,
    pub selection: Range<usize>,
}

pub fn inline(source: &str, p: &Projection, mark: Mark, sel: Range<usize>) -> Option<Edit> {
    if let Some((_, full, inner)) = p.mark_covering(mark, &sel) {
        if sel == *full || sel == *inner || sel.is_empty() {
            let selection = if sel.is_empty() {
                let caret = full.start + sel.start.saturating_sub(inner.start).min(inner.len());
                caret..caret
            } else {
                full.start..full.start + inner.len()
            };
            return Some(Edit {
                range: full.clone(),
                text: source[inner.clone()].into(),
                selection,
            });
        }
        // Split the containing mark around a partial selection.
        return Some(split_mark(source, full, inner, &sel, &source[sel.clone()]));
    }
    if sel.is_empty() {
        return None;
    }
    let raw = &source[sel.clone()];
    let start_ws = raw.len() - raw.trim_start().len();
    let body = raw.trim();
    if body.is_empty() || body.contains(['\n', '\r']) {
        return None;
    }
    let start = sel.start + start_ws;
    let end = start + body.len();
    let token = if mark == Mark::Code {
        "`".repeat(longest_run(body, '`') + 1)
    } else {
        mark.delimiter().into()
    };
    let pad = if mark == Mark::Code && (body.starts_with('`') || body.ends_with('`')) {
        " "
    } else {
        ""
    };
    let inner = start + token.len() + pad.len();
    Some(Edit {
        range: start..end,
        text: format!("{token}{pad}{body}{pad}{token}"),
        selection: inner..inner + body.len(),
    })
}

pub fn split_mark(
    source: &str,
    full: &Range<usize>,
    inner: &Range<usize>,
    selection: &Range<usize>,
    plain: &str,
) -> Edit {
    let open = &source[full.start..inner.start];
    let close = &source[inner.end..full.end];
    let left = &source[inner.start..selection.start];
    let right = &source[selection.end..inner.end];
    let l = left.trim_end();
    let r = right.trim_start();
    let mut text = String::new();
    if !l.is_empty() {
        text.push_str(open);
        text.push_str(l);
        text.push_str(close);
    }
    text.push_str(&left[l.len()..]);
    let start = full.start + text.len();
    text.push_str(plain);
    text.push_str(&right[..right.len() - r.len()]);
    if !r.is_empty() {
        text.push_str(open);
        text.push_str(r);
        text.push_str(close);
    }
    Edit {
        range: full.clone(),
        text,
        selection: start..start + plain.len(),
    }
}

/// Replace visible content without stranding a delimiter on either side of the selection.
pub fn replace_visual(source: &str, p: &Projection, mut range: Range<usize>, text: &str) -> Edit {
    let wrappers = p
        .marks
        .iter()
        .map(|(_, a, b)| (a.clone(), b.clone()))
        .chain(p.targets.iter().filter_map(|t| {
            let label = if t.image { 2 } else { 1 };
            let a = t.range.start + label;
            let b = source[t.range.clone()]
                .rfind("](")
                .or_else(|| source[t.range.clone()].find(']'))?
                + t.range.start;
            (a <= b && b < t.range.end).then_some((t.range.clone(), a..b))
        }))
        .collect::<Vec<_>>();
    let old = range.clone();
    for (full, inner) in &wrappers {
        if old.start <= inner.start && inner.end <= old.end && !inner.is_empty() {
            // Replacing the whole content of a single wrapper should retain its style.
            if text.is_empty() || old != *inner {
                range.start = range.start.min(full.start);
                range.end = range.end.max(full.end);
            }
        }
    }
    let mut delimiters = Vec::new();
    for (full, inner) in wrappers {
        if inner.start < old.start
            && old.start < inner.end
            && inner.end <= old.end
            && full.end <= range.end
        {
            delimiters.push(inner.end..full.end);
        } else if old.start <= full.start && inner.start < old.end && old.end < inner.end {
            delimiters.push(full.start..inner.start);
        }
    }
    delimiters.sort_unstable_by_key(|r| (r.start, r.end));
    let caret = range.start + text.len();
    let mut with = text.to_owned();
    for r in delimiters {
        with.push_str(&source[r]);
    }
    Edit {
        range,
        text: with,
        selection: caret..caret,
    }
}

pub fn longest_run(text: &str, needle: char) -> usize {
    let mut run = 0;
    let mut longest = 0;
    for ch in text.chars() {
        run = if ch == needle { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    longest
}

pub fn newline_for(source: &str) -> &'static str {
    if source.contains("\r\n") {
        "\r\n"
    } else if !source.contains('\n') && source.contains('\r') {
        "\r"
    } else {
        "\n"
    }
}

pub fn hard_line(source: &str, at: usize) -> Range<usize> {
    let at = if source.as_bytes().get(at) == Some(&b'\n')
        && at > 0
        && source.as_bytes()[at - 1] == b'\r'
    {
        at - 1
    } else {
        at
    };
    let bytes = source.as_bytes();
    let start = memchr::memrchr2(b'\n', b'\r', &bytes[..at]).map_or(0, |i| i + 1);
    let end = memchr::memchr2(b'\n', b'\r', &bytes[at..]).map_or(source.len(), |i| at + i);
    start..end
}

pub fn hard_lines(source: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut next = Some(0);
    std::iter::from_fn(move || {
        let start = next?;
        let end = memchr::memchr2(b'\r', b'\n', &source.as_bytes()[start..])
            .map_or(source.len(), |i| start + i);
        next = (end < source.len()).then(|| {
            end + if source[end..].starts_with("\r\n") {
                2
            } else {
                1
            }
        });
        Some(start..end)
    })
}

/// The span of a recognized block marker (relative to the start of a line), after indentation.
pub fn block_prefix(line: &str) -> (Block, Range<usize>) {
    let i = line.len() - line.trim_start_matches([' ', '\t']).len();
    let tail = &line[i..];
    let (kind, n) = if let Some(k) = tail
        .bytes()
        .take_while(|&b| b == b'#')
        .count()
        .checked_sub(1)
        .filter(|&n| n < 6)
    {
        if tail
            .as_bytes()
            .get(k + 1)
            .is_none_or(|b| b.is_ascii_whitespace())
        {
            (Block::Heading((k + 1) as u8), k + 1)
        } else {
            (Block::Paragraph, 0)
        }
    } else if tail.starts_with('>') {
        (Block::Quote, 1)
    } else if tail.starts_with("- [ ] ")
        || tail.starts_with("- [x] ")
        || tail.starts_with("- [X] ")
        || tail.starts_with("* [ ] ")
        || tail.starts_with("* [x] ")
        || tail.starts_with("+ [ ] ")
    {
        (Block::Task, 5)
    } else if matches!(tail.as_bytes().first(), Some(b'-' | b'*' | b'+'))
        && tail.as_bytes().get(1).is_some_and(u8::is_ascii_whitespace)
    {
        (Block::Bullet, 1)
    } else {
        let n = tail.bytes().take_while(u8::is_ascii_digit).count();
        if (1..=9).contains(&n)
            && matches!(tail.as_bytes().get(n), Some(b'.' | b')'))
            && tail
                .as_bytes()
                .get(n + 1)
                .is_some_and(u8::is_ascii_whitespace)
        {
            (Block::Ordered, n + 1)
        } else {
            (Block::Paragraph, 0)
        }
    };
    let spaces = if n == 0 {
        0
    } else {
        tail[n..]
            .bytes()
            .take_while(|&b| matches!(b, b' ' | b'\t'))
            .count()
    };
    (kind, i..i + n + spaces)
}

fn marker(block: Block, index: usize) -> String {
    match block {
        Block::Paragraph => String::new(),
        Block::Heading(n) => format!("{} ", "#".repeat(usize::from(n.clamp(1, 6)))),
        Block::Bullet => "- ".into(),
        Block::Ordered => format!("{}. ", index + 1),
        Block::Task => "- [ ] ".into(),
        Block::Quote => "> ".into(),
    }
}

pub fn block(source: &str, selection: Range<usize>, target: Block) -> Edit {
    let start = hard_line(source, selection.start).start;
    let last = if !selection.is_empty() && source[..selection.end].ends_with(['\n', '\r']) {
        source[..selection.end].trim_end_matches(['\n', '\r']).len()
    } else {
        selection.end
    };
    let end = hard_line(source, last.max(start)).end;
    let mut text = String::new();
    let mut at = start;
    let mut index = 0;
    let mut new_selection = selection.clone();
    let mut shift = 0isize;
    while at <= end {
        let line = hard_line(source, at);
        let raw = &source[line.clone()];
        let (kind, prefix) = block_prefix(raw);
        let wanted = if kind == target && !matches!(target, Block::Heading(_) | Block::Paragraph) {
            Block::Paragraph
        } else {
            target
        };
        let new = marker(wanted, index);
        text.push_str(&raw[..prefix.start]);
        text.push_str(&new);
        text.push_str(&raw[prefix.end..]);
        let adjust = |p: usize| {
            if p < line.start + prefix.start {
                return p.saturating_add_signed(shift);
            }
            (line.start + prefix.start + new.len() + p.saturating_sub(line.start + prefix.end))
                .saturating_add_signed(shift)
        };
        if line.contains(&selection.start) || selection.start == line.end {
            new_selection.start = adjust(selection.start);
        }
        if line.contains(&selection.end) || selection.end == line.end {
            new_selection.end = adjust(selection.end);
        }
        shift += new.len() as isize - prefix.len() as isize;
        if line.end >= end {
            break;
        }
        let len = if source[line.end..].starts_with("\r\n") {
            2
        } else {
            1
        };
        text.push_str(&source[line.end..line.end + len]);
        at = line.end + len;
        index += 1;
    }
    if selection.end > end {
        new_selection.end = selection.end.saturating_add_signed(shift);
    }
    Edit {
        range: start..end,
        text,
        selection: new_selection,
    }
}

pub fn list_newline(source: &str, caret: usize) -> Option<Edit> {
    let line = hard_line(source, caret);
    let raw = &source[line.clone()];
    let (kind, prefix) = block_prefix(raw);
    if !matches!(
        kind,
        Block::Bullet | Block::Ordered | Block::Task | Block::Quote
    ) || caret < line.start + prefix.end
    {
        return None;
    }
    if raw[prefix.end..].trim().is_empty() {
        let start = line.start + prefix.start;
        return Some(Edit {
            range: start..line.end,
            text: String::new(),
            selection: start..start,
        });
    }
    let old = &raw[prefix.clone()];
    let token = match kind {
        Block::Ordered => {
            let n = old.bytes().take_while(u8::is_ascii_digit).count();
            let number: u64 = old[..n].parse().unwrap_or(1);
            format!("{}{}", number + 1, &old[n..])
        }
        Block::Task => old.replace("[x]", "[ ]").replace("[X]", "[ ]"),
        _ => old.into(),
    };
    let text = format!("{}{}{token}", newline_for(source), &raw[..prefix.start]);
    let end = caret + text.len();
    Some(Edit {
        range: caret..caret,
        text,
        selection: end..end,
    })
}

pub fn indent_list(source: &str, selection: Range<usize>, out: bool) -> Option<Edit> {
    let line = hard_line(source, selection.start);
    let (kind, prefix) = block_prefix(&source[line.clone()]);
    if !matches!(kind, Block::Bullet | Block::Ordered | Block::Task) {
        return None;
    }
    let indent = if kind == Block::Task {
        2
    } else {
        prefix.len().max(2)
    };
    let n = if out { prefix.start.min(indent) } else { 0 };
    let shift = if out { -(n as isize) } else { indent as isize };
    Some(Edit {
        range: line.start..line.start + n,
        text: if out {
            String::new()
        } else {
            " ".repeat(indent)
        },
        selection: selection.start.saturating_add_signed(shift)
            ..selection.end.saturating_add_signed(shift),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableOp {
    AddRow,
    RemoveRow,
    AddColumn,
    RemoveColumn,
}

pub fn make_table(columns: usize, rows: usize, nl: &str) -> String {
    let row = |cell: &str| format!("| {} |", vec![cell; columns].join(" | "));
    let mut table = format!("{}{nl}{}", row("Heading"), row("---"));
    for _ in 0..rows {
        table.push_str(nl);
        table.push_str(&row(" "));
    }
    table
}

pub fn table_edit(source: &str, table: &Table, caret: usize, op: TableOp) -> Option<Edit> {
    let first = table.rows.first()?.first()?;
    let columns = table.rows[0].len();
    let header = hard_line(source, first.start);
    let nl = newline_for(source);
    let end_after = |at: usize| {
        at + if source[at..].starts_with("\r\n") {
            2
        } else if source[at..].starts_with(['\n', '\r']) {
            1
        } else {
            0
        }
    };
    let sep = hard_line(source, end_after(header.end));
    let row_at = table
        .rows
        .iter()
        .position(|row| {
            row.first().is_some_and(|cell| {
                let line = hard_line(source, cell.start);
                line.start <= caret && caret <= line.end
            })
        })
        .unwrap_or(0);
    let column = table.rows[row_at]
        .iter()
        .position(|cell| caret <= cell.end)
        .unwrap_or(columns - 1);
    match op {
        TableOp::AddRow => {
            let at = if row_at == 0 {
                sep.end
            } else {
                hard_line(source, table.rows[row_at].first()?.start).end
            };
            let text = format!("{nl}| {} |", vec!["  "; columns].join(" | "));
            let cursor = at + nl.len() + 2;
            Some(Edit {
                range: at..at,
                text,
                selection: cursor..cursor,
            })
        }
        TableOp::RemoveRow => {
            if row_at == 0 {
                return None;
            }
            let line = hard_line(source, table.rows[row_at].first()?.start);
            let previous = if row_at == 1 {
                sep
            } else {
                hard_line(source, table.rows[row_at - 1].first()?.start)
            };
            Some(Edit {
                range: previous.end..line.end,
                text: String::new(),
                selection: previous.end..previous.end,
            })
        }
        TableOp::AddColumn | TableOp::RemoveColumn => {
            if op == TableOp::RemoveColumn && columns == 1 {
                return None;
            }
            let mut out = String::new();
            let mut row_lines = Vec::new();
            let edit = |mut cells: Vec<String>, other: &str| {
                if op == TableOp::AddColumn {
                    cells.insert((column + 1).min(cells.len()), other.to_owned());
                } else if column < cells.len() {
                    cells.remove(column);
                }
                format!("| {} |", cells.join(" | "))
            };
            for (i, row) in table.rows.iter().enumerate() {
                if i > 0 {
                    out.push_str(nl);
                }
                row_lines.push(out.len());
                let mut cells: Vec<_> = row
                    .iter()
                    .map(|c| source[c.clone()].trim().to_owned())
                    .collect();
                cells.resize(columns, " ".into());
                out.push_str(&edit(cells, if i == 0 { "Heading" } else { " " }));
                if i == 0 {
                    let cells: Vec<_> = source[sep.clone()]
                        .trim()
                        .trim_matches('|')
                        .split('|')
                        .map(|s| s.trim().to_owned())
                        .collect();
                    out.push_str(nl);
                    out.push_str(&edit(cells, "---"));
                }
            }
            let end = table
                .rows
                .last()
                .and_then(|r| r.first())
                .map_or(sep.end, |cell| {
                    hard_line(source, cell.start).end.max(sep.end)
                });
            let cursor = header.start + row_lines[row_at] + 2;
            let indent = &source[header.start
                ..header.start
                    + source[header.clone()]
                        .bytes()
                        .take_while(|&b| b == b' ')
                        .count()];
            if !indent.is_empty() {
                out = out
                    .split(nl)
                    .map(|line| format!("{indent}{line}"))
                    .collect::<Vec<_>>()
                    .join(nl);
            }
            Some(Edit {
                range: header.start..end,
                text: out,
                selection: cursor..cursor,
            })
        }
    }
}

pub fn title(source: &str) -> String {
    // Limit title derivation for exceptionally large notes without altering the buffer.
    let source = &source[..source.floor_char_boundary(source.len().min(64 * 1024))];
    let p = Projection::parse(source, None);
    let mut readable = String::new();
    for s in &p.segments {
        if s.synthetic && (s.source.is_empty() || s.style.muted || p.tasks.contains(&s.source)) {
            continue;
        }
        readable.push_str(&p.display[s.display.clone()]);
    }
    readable
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_styles_and_offsets() {
        let source =
            "# Hello **a *👩‍💻e\u{301}***\n\nText &amp; \\* and [link](https://example.com)\r\n";
        let p = Projection::parse(source, None);
        assert!(
            p.display.starts_with("Hello a 👩‍💻e\u{301}\n"),
            "{:?}",
            p.display
        );
        assert!(p.display.contains("Text & * and link"), "{:?}", p.display);
        let offset = source.find('👩').unwrap();
        let at = p.view_at(offset);
        assert_eq!(&p.display[at..at + "👩‍💻".len()], "👩‍💻");
        assert_eq!(p.grapheme(offset, true), offset + "👩‍💻".len());
        assert!(p.segments.iter().any(|s| s.source.contains(&offset)
            && s.style.bold
            && s.style.italic
            && s.style.heading == 1));
        assert_eq!(p.targets[0].destination, "https://example.com");
    }

    #[test]
    fn structures_are_projected_without_touching_source() {
        let p = Projection::parse(
            "- [x] done\n- next\n\n| A | B |\n| --- | --- |\n| C | D |\n\n```rust\nlet x = 1;\n```\n\n[ref]: https://example.com\n",
            None,
        );
        assert!(p.display.contains("☑ done"), "{:?}", p.display);
        assert!(p.display.contains("A  │  B"), "{:?}", p.display);
        assert!(p.display.contains("let x = 1;"));
        assert!(!p.display.contains("```rust"));
        assert!(p.display.contains("[ref]:"));
    }

    #[test]
    fn escaped_characters_and_entities_are_single_visual_edits() {
        let source = "a \\* &amp; **bold** normal";
        let p = Projection::parse(source, None);
        let a = p.display.find('*').unwrap();
        assert_eq!(&source[p.source_range(a..a + 1)], "\\*");
        let b = p.display.find('&').unwrap();
        assert_eq!(&source[p.source_range(b..b + 1)], "&amp;");
        let from = p.display.find("old").unwrap();
        let to = p.display.find("ormal").unwrap();
        let edit = replace_visual(source, &p, p.source_range(from..to), "");
        let mut actual = source.to_owned();
        actual.replace_range(edit.range, &edit.text);
        assert_eq!(actual, "a \\* &amp; **b**ormal");
    }

    #[test]
    fn table_edits_preserve_escaped_pipes_and_alignment() {
        let src = "| A | Long name |\r\n| :--- | ---: |\r\n| x\\|y | z |\r\n";
        let p = Projection::parse(src, None);
        let table = &p.tables[0];
        let cell = src.find("x\\|").unwrap();
        let edit = table_edit(src, table, cell, TableOp::AddColumn).unwrap();
        let mut out = src.to_owned();
        out.replace_range(edit.range, &edit.text);
        assert!(out.contains("| x\\|y |   | z |"), "{out:?}");
        assert!(out.contains("| :--- | --- | ---: |\r\n"));
        let changed = Projection::parse(&out, None);
        assert_eq!(changed.tables[0].rows[0].len(), 3);
    }

    #[test]
    fn large_and_mixed_line_inputs_keep_byte_offsets() {
        assert_eq!(
            hard_lines("a\r\nb\rc\n").collect::<Vec<_>>(),
            vec![0..1, 3..4, 5..6, 7..7]
        );
        let legacy = "# Recipes\n- whole wheat *flour*\n";
        let p = Projection::parse(&escape(legacy), None);
        assert_eq!(p.display, legacy);
    }
}
