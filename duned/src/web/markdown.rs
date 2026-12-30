//! Markdown for the web transcript: the subset the apps draw, rendered on the host.
//!
//! The apps parse a reply with `IncrementalMarkdown` (blocks) and `InlineMarkdown` (spans) and draw
//! each block with its own view. This is the same subset, done once on the server so the page never
//! needs a markdown library, never trusts a string as markup, and never runs a parser on a phone:
//!
//! * blocks — paragraphs, `#`-headings, `- `/`* ` bullets, `1. ` numbered items, `> ` quotes,
//!   `---`/`***` rules, fenced code with its language, and GitHub pipe tables (the pieces
//!   `MarkdownTableParser` recognises);
//! * inline — `**bold**`, `*italic*`, `` `code` ``, `~~struck~~`, `[label](url)`, `<https://…>`
//!   autolinks, and a bare `https://…` in prose, which both the Mac and the phone linkify too.
//!
//! **Escaping is the structure.** Every piece of a message goes through `maud`'s text interpolation,
//! which escapes `&`, `<`, `>`, `"` before anything else happens; there is no `PreEscaped` on any
//! value that came from a message, and no inner-HTML string is ever built. A message that says
//! `<script>alert(1)</script>` is therefore drawn as those characters, never parsed.
//!
//! Links are the one place a message can name something outside the page, so a URL is only drawn as
//! an `<a href>` when its scheme is `http`, `https` or `mailto`. Anything else (`javascript:`,
//! `data:`) is left as the literal text the model wrote.
//!
//! The parser is deliberately tolerant: it never fails and never throws. An unclosed fence draws as
//! a code block marked `streaming` (exactly what the Mac's `closed` flag is for), an unclosed `**`
//! is literal text, and anything it does not recognise stays prose.

use maud::{html, Markup};

use super::COPY;

// ---------------------------------------------------------------------------------------------
// The block layer
// ---------------------------------------------------------------------------------------------

/// One block of a reply. Owned strings, because the draw below runs after the parse has finished.
enum Block {
    Paragraph(String),
    Heading { level: usize, text: String },
    List { ordered: bool, start: usize, items: Vec<String> },
    Quote(String),
    Code { language: Option<String>, body: String, closed: bool },
    Rule,
    Table { header: Vec<String>, rows: Vec<Vec<String>>, aligns: Vec<Align> },
}

#[derive(Clone, Copy, PartialEq)]
enum Align {
    None,
    Left,
    Center,
    Right,
}

/// Render one message body as safe HTML. The result is a sequence of block elements with no wrapper:
/// the caller decides whether they sit in a `.body`, a `.bubble` or a clamped preview.
pub fn render(text: &str) -> Markup {
    let blocks = parse(text);
    html! {
        @for block in &blocks {
            (draw(block))
        }
    }
}

fn parse(text: &str) -> Vec<Block> {
    // Strip CRLF terminators while retaining the final empty line of a streaming fence.
    let lines: Vec<&str> = text.lines().chain(text.ends_with('\n').then_some("")).collect();
    let mut blocks = Vec::new();
    let mut i = 0;

    while i < lines.len() {
        let line = lines[i];

        // A fence opens a code block: the language is the rest of the fence's line, and everything
        // to the closing fence (or to the end, while streaming) is the body.
        if let Some((marker, fence_len, opening_indent, language)) = opening_fence(line) {
            i += 1;
            let body_start = i;
            while i < lines.len() {
                let candidate = lines[i].trim_start_matches(' ');
                let indent = lines[i].len() - candidate.len();
                let suffix = candidate.trim_start_matches(marker);
                if indent <= 3
                    && candidate.len() - suffix.len() >= fence_len
                    && suffix.trim_matches([' ', '\t']).is_empty()
                {
                    break;
                }
                i += 1;
            }
            let body = lines[body_start..i]
                .iter()
                .map(|line| {
                    let spaces = line.len() - line.trim_start_matches(' ').len();
                    &line[spaces.min(opening_indent)..]
                })
                .collect::<Vec<_>>()
                .join("\n");
            let closed = i < lines.len();
            if closed {
                i += 1;
            }
            blocks.push(Block::Code {
                language: if language.is_empty() { None } else { Some(language.to_string()) },
                body,
                closed,
            });
            continue;
        }

        if line.trim().is_empty() {
            i += 1;
            continue;
        }

        // A table is decided by the delimiter row under the header, so this runs before the line is
        // folded into a paragraph — the order `IncrementalMarkdown.parse` uses.
        if let Some((table, consumed)) = parse_table(&lines, i) {
            blocks.push(table);
            i += consumed;
            continue;
        }

        if let Some((level, text)) = heading_line(line) {
            blocks.push(Block::Heading { level, text: text.to_string() });
            i += 1;
            continue;
        }

        if let Some(rest) = quote_line(line) {
            blocks.push(Block::Quote(rest.trim_end().to_string()));
            i += 1;
            continue;
        }

        if is_rule(line) {
            blocks.push(Block::Rule);
            i += 1;
            continue;
        }

        // Bullets and numbered items group into one list: the Mac draws each item as its own row,
        // and `<ul>`/`<ol>` is the same reading order with the browser's own markers.
        if let Some(rest) = bullet_line(line) {
            let mut items = vec![rest.to_string()];
            i += 1;
            while i < lines.len() {
                if is_rule(lines[i]) {
                    break;
                }
                match bullet_line(lines[i]) {
                    Some(next) => {
                        items.push(next.to_string());
                        i += 1;
                    }
                    None => break,
                }
            }
            blocks.push(Block::List { ordered: false, start: 1, items });
            continue;
        }

        if let Some((number, rest)) = numbered_line(line) {
            let start = number;
            let mut items = vec![rest.to_string()];
            i += 1;
            while i < lines.len() {
                if is_rule(lines[i]) {
                    break;
                }
                match numbered_line(lines[i]) {
                    Some((_, next)) => {
                        items.push(next.to_string());
                        i += 1;
                    }
                    None => break,
                }
            }
            blocks.push(Block::List { ordered: true, start, items });
            continue;
        }

        // Everything else is a paragraph, up to the next blank line or block starter.
        let mut paragraph: Vec<&str> = vec![line.trim()];
        i += 1;
        while i < lines.len() {
            let next = lines[i];
            if next.trim().is_empty()
                || is_block_start(next)
                || parse_table(&lines, i).is_some()
            {
                break;
            }
            paragraph.push(next.trim());
            i += 1;
        }
        blocks.push(Block::Paragraph(paragraph.join("\n")));
    }

    blocks
}

fn quote_line(line: &str) -> Option<&str> {
    let trimmed = line.trim_start_matches(' ');
    if line.len() - trimmed.len() > 3 {
        return None;
    }
    let rest = trimmed.strip_prefix('>')?;
    Some(rest.strip_prefix([' ', '\t']).unwrap_or(rest))
}

/// `- text`, `* text`, or `+ text`.
fn bullet_line(line: &str) -> Option<&str> {
    if indentation_width(line) >= 4 {
        return None;
    }
    let line = line.trim_start_matches(' ');
    line.strip_prefix(['-', '*', '+'])?.strip_prefix([' ', '\t'])
}

/// `1. text` — up to three leading spaces, then the digits, a dot, and a space or tab.
fn numbered_line(line: &str) -> Option<(usize, &str)> {
    if indentation_width(line) >= 4 {
        return None;
    }
    let line = line.trim_start_matches(' ');
    let digits: String = line.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() || digits.len() > 9 {
        return None;
    }
    let rest = line[digits.len()..].strip_prefix('.')?.strip_prefix([' ', '\t'])?;
    Some((digits.parse().ok()?, rest))
}

fn opening_fence(line: &str) -> Option<(char, usize, usize, &str)> {
    let fence = line.trim_start_matches(' ');
    let indent = line.len() - fence.len();
    if indent > 3 {
        return None;
    }
    let marker = fence.chars().next()?;
    if !matches!(marker, '`' | '~') {
        return None;
    }
    let info = fence.trim_start_matches(marker);
    let length = fence.len() - info.len();
    // A backtick in the info string can be part of an inline code span.
    if length < 3 || (marker == '`' && info.contains('`')) {
        return None;
    }
    Some((marker, length, indent, info.trim()))
}

fn heading_line(line: &str) -> Option<(usize, &str)> {
    if indentation_width(line) >= 4 {
        return None;
    }
    let line = line.trim_start_matches(' ');
    let text = line.trim_start_matches('#');
    let level = line.len() - text.len();
    if !(1..=6).contains(&level) || !(text.is_empty() || text.starts_with([' ', '\t'])) {
        return None;
    }
    Some((level, text.trim()))
}

fn is_rule(line: &str) -> bool {
    if indentation_width(line) >= 4 {
        return false;
    }
    let mut markers = line.bytes().filter(|b| !matches!(b, b' ' | b'\t'));
    let Some(marker @ (b'-' | b'*' | b'_')) = markers.next() else {
        return false;
    };
    markers.next() == Some(marker)
        && markers.next() == Some(marker)
        && markers.all(|b| b == marker)
}

fn is_block_start(line: &str) -> bool {
    opening_fence(line).is_some()
        || heading_line(line).is_some()
        || quote_line(line).is_some()
        || is_rule(line)
        || bullet_line(line).is_some()
        || numbered_line(line).is_some()
}

// ---------------------------------------------------------------------------------------------
// Tables — `MarkdownTableParser`'s grammar
// ---------------------------------------------------------------------------------------------

fn parse_table(lines: &[&str], start: usize) -> Option<(Block, usize)> {
    if start + 1 >= lines.len() {
        return None;
    }
    if heading_line(lines[start]).is_some()
        || quote_line(lines[start]).is_some()
        || bullet_line(lines[start]).is_some()
        || numbered_line(lines[start]).is_some()
    {
        return None;
    }
    let aligns = delimiter_alignments(lines[start + 1])?;
    let header = split_cells(lines[start], true)?;
    if header.len() != aligns.len() {
        return None;
    }
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut i = start + 2;
    while i < lines.len() && is_row_line(lines[i]) {
        if let Some(mut cells) = split_cells(lines[i], false) {
            cells.resize(header.len(), String::new());
            cells.truncate(header.len());
            rows.push(cells);
        }
        i += 1;
    }
    Some((
        Block::Table { header, rows, aligns },
        // At least the header and delimiter row; `i` may be past the last row.
        i - start,
    ))
}

/// `| --- | :--: | ---: |` — one alignment per column, or `None` when the line is not a delimiter.
fn delimiter_alignments(line: &str) -> Option<Vec<Align>> {
    if indentation_width(line) >= 4 {
        return None;
    }
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (raw, pipes) = raw_cells(trimmed);
    if pipes == 0 {
        return None;
    }
    let cells = strip_outer_pipes(raw, trimmed);
    if cells.is_empty() {
        return None;
    }
    let mut aligns = Vec::with_capacity(cells.len());
    for cell in cells {
        let text = cell.trim();
        if text.is_empty() {
            return None;
        }
        let leading = text.starts_with(':');
        let trailing = text.ends_with(':');
        let body = text.strip_prefix(':').unwrap_or(text);
        let body = body.strip_suffix(':').unwrap_or(body);
        if body.is_empty() || !body.chars().all(|c| c == '-') {
            return None;
        }
        aligns.push(match (leading, trailing) {
            (true, true) => Align::Center,
            (true, false) => Align::Left,
            (false, true) => Align::Right,
            (false, false) => Align::None,
        });
    }
    Some(aligns)
}

fn split_cells(line: &str, allow_empty: bool) -> Option<Vec<String>> {
    if indentation_width(line) >= 4 {
        return None;
    }
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (raw, pipes) = raw_cells(trimmed);
    if pipes == 0 {
        return None;
    }
    let cells = strip_outer_pipes(raw, trimmed);
    // Only a matching delimiter row can establish an all-empty header.
    if !allow_empty && !cells.iter().any(|cell| !cell.trim().is_empty()) {
        return None;
    }
    Some(cells.into_iter().map(|cell| cell.trim().to_string()).collect())
}

fn is_row_line(line: &str) -> bool {
    if indentation_width(line) >= 4 {
        return false;
    }
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return false;
    }
    if heading_line(trimmed).is_some()
        || trimmed.starts_with('>')
        || opening_fence(line).is_some()
        || bullet_line(trimmed).is_some()
        || numbered_line(line).is_some()
    {
        return false;
    }
    if trimmed.chars().all(|c| c == '-' || c == '*' || c == '_') {
        return false;
    }
    split_cells(line, false).is_some()
}

/// Split on pipes that are not escaped and not inside a backtick span.
fn raw_cells(line: &str) -> (Vec<String>, usize) {
    let mut cells: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut pipes = 0usize;
    let mut code_ticks: Option<usize> = None;
    let chars: Vec<char> = line.chars().collect();
    // Only matched runs protect pipes. Count possible closers once to avoid
    // rescanning the rest of the row for each unmatched opener.
    let mut remaining = std::collections::HashMap::new();
    if line.contains('`') {
        for group in chars.chunk_by(|a, b| a == b) {
            if group[0] == '`' {
                *remaining.entry(group.len()).or_insert(0usize) += 1;
            }
        }
    }
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && i + 1 < chars.len() && chars[i + 1] == '|' {
            current.push('|');
            i += 2;
            continue;
        }
        // Preserve inline escapes for the span parser. An escaped backtick
        // cannot open code across cells, and a doubled backslash escapes itself.
        if code_ticks.is_none() && ch == '\\' && i + 1 < chars.len()
            && matches!(chars[i + 1], '`' | '\\')
        {
            current.push(ch);
            current.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if ch == '`' {
            let mut run = 0;
            while i + run < chars.len() && chars[i + run] == '`' {
                run += 1;
            }
            let count = remaining.entry(run).or_default();
            *count -= 1;
            code_ticks = match code_ticks {
                None if *count > 0 => Some(run),
                Some(open) if open == run => None,
                other => other,
            };
            for _ in 0..run {
                current.push('`');
            }
            i += run;
            continue;
        }
        if ch == '|' && code_ticks.is_none() {
            cells.push(current.clone());
            current.clear();
            pipes += 1;
            i += 1;
            continue;
        }
        current.push(ch);
        i += 1;
    }
    cells.push(current);
    (cells, pipes)
}

fn strip_outer_pipes(mut cells: Vec<String>, trimmed: &str) -> Vec<String> {
    if trimmed.starts_with('|') && cells.len() > 1 {
        cells.remove(0);
    }
    if trimmed.ends_with('|') && !trimmed.ends_with("\\|") && cells.len() > 1 {
        cells.pop();
    }
    cells
}

fn indentation_width(line: &str) -> usize {
    let mut width = 0;
    for ch in line.chars() {
        if ch == ' ' {
            width += 1;
        } else if ch == '\t' {
            width += 4;
        } else {
            break;
        }
        if width >= 4 {
            break;
        }
    }
    width
}

// ---------------------------------------------------------------------------------------------
// The draw
// ---------------------------------------------------------------------------------------------

fn draw(block: &Block) -> Markup {
    match block {
        Block::Paragraph(text) => html! {
            p class="md-p" {
                @for (i, line) in text.split('\n').enumerate() {
                    @if i > 0 { br; }
                    (inline(line))
                }
            }
        },
        Block::Heading { level, text } => heading(*level, text),
        Block::List { ordered, start, items } => {
            if *ordered {
                html! {
                    ol class="md-list" start=(start) {
                        @for item in items { li { (inline(item)) } }
                    }
                }
            } else {
                html! {
                    ul class="md-list" {
                        @for item in items { li { (inline(item)) } }
                    }
                }
            }
        }
        Block::Quote(text) => html! { blockquote class="md-quote" { (inline(text)) } },
        Block::Code { language, body, closed } => code_block(language.as_deref(), body, *closed),
        Block::Rule => html! { hr class="md-rule"; },
        Block::Table { header, rows, aligns } => table(header, rows, aligns),
    }
}

fn heading(level: usize, text: &str) -> Markup {
    // A closing hash run needs a separator. Keep literal suffixes such as C#.
    let prefix = text.trim_end_matches('#');
    let text = if prefix.is_empty() || prefix.ends_with([' ', '\t']) {
        prefix.trim_end()
    } else {
        text
    };
    let inner = inline(text);
    match level {
        1 => html! { h1 class="md-heading" { (inner) } },
        2 => html! { h2 class="md-heading" { (inner) } },
        3 => html! { h3 class="md-heading" { (inner) } },
        4 => html! { h4 class="md-heading" { (inner) } },
        5 => html! { h5 class="md-heading" { (inner) } },
        _ => html! { h6 class="md-heading" { (inner) } },
    }
}

/// A fenced block: its language, a `streaming` mark while the fence is still open, a copy control,
/// and the body. The copy control carries no text of its own — the script reads the `<code>` node —
/// so the code is written once and the button cannot disagree with it.
fn code_block(language: Option<&str>, body: &str, closed: bool) -> Markup {
    html! {
        div class="md-code" {
            div class="md-code-head" {
                span class="md-code-lang" { (language.unwrap_or("code")) }
                @if !closed { span class="md-code-state" { "streaming" } }
                button type="button" class="md-copy" data-action="copy-code"
                       title="Copy this code" aria-label="Copy this code" {
                    (maud::PreEscaped(COPY))
                    span class="md-copy-label" { "Copy" }
                }
            }
            pre class="md-pre" { code { (body) } }
        }
    }
}

fn table(header: &[String], rows: &[Vec<String>], aligns: &[Align]) -> Markup {
    html! {
        div class="md-table" {
            table {
                thead {
                    tr {
                        @for (i, cell) in header.iter().enumerate() {
                            th class=(align_class(aligns.get(i))) { (inline(cell)) }
                        }
                    }
                }
                tbody {
                    @for row in rows {
                        tr {
                            @for (i, cell) in row.iter().enumerate() {
                                td class=(align_class(aligns.get(i))) { (inline(cell)) }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn align_class(align: Option<&Align>) -> &'static str {
    match align {
        Some(Align::Center) => "md-center",
        Some(Align::Right) => "md-right",
        Some(Align::Left) => "md-left",
        _ => "",
    }
}

// ---------------------------------------------------------------------------------------------
// The inline layer — `InlineMarkdown`'s spans
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Default, PartialEq)]
struct Styles {
    strong: bool,
    emphasis: bool,
    code: bool,
    strike: bool,
}

#[derive(Clone)]
struct Span {
    text: String,
    styles: Styles,
    link: Option<String>,
}

fn inline(text: &str) -> Markup {
    let spans = linkify(parse_inline(text));
    html! {
        @for span in &spans {
            (span_markup(span))
        }
    }
}

fn span_markup(span: &Span) -> Markup {
    let mut node = html! { (span.text) };
    if span.styles.code {
        node = html! { code { (node) } };
    }
    if span.styles.strike {
        node = html! { del { (node) } };
    }
    if span.styles.emphasis {
        node = html! { em { (node) } };
    }
    if span.styles.strong {
        node = html! { strong { (node) } };
    }
    if let Some(link) = span.link.as_deref().and_then(safe_href) {
        node = html! { a href=(link) rel="noopener noreferrer" { (node) } };
    }
    node
}

/// Only the schemes a chat message should be able to open. Everything else stays literal text, so a
/// `[click](javascript:…)` in a reply is drawn as the words it is.
fn safe_href(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if trimmed.is_empty()
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
        || trimmed.contains('"')
        || trimmed.contains('<')
        || trimmed.contains('>')
    {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:") {
        Some(trimmed.to_string())
    } else {
        None
    }
}

fn parse_inline(text: &str) -> Vec<Span> {
    if text.is_empty() {
        return Vec::new();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut parser = InlineParser { chars, index: 0, out: Vec::new(), buffer: String::new() };
    let end = parser.chars.len();
    parser.parse(Styles::default(), None, end);
    parser.finish()
}

struct InlineParser {
    chars: Vec<char>,
    index: usize,
    out: Vec<Span>,
    buffer: String,
}

impl InlineParser {
    fn parse(&mut self, styles: Styles, link: Option<&str>, end: usize) {
        while self.index < end {
            match self.chars[self.index] {
                '\\' => {
                    if self.index + 1 < end && is_ascii_punctuation(self.chars[self.index + 1]) {
                        self.buffer.push(self.chars[self.index + 1]);
                        self.index += 2;
                    } else {
                        self.buffer.push(self.chars[self.index]);
                        self.index += 1;
                    }
                }
                '`' => self.code_span(styles, link, end),
                '[' => self.link_span(styles, link, end),
                '<' => self.autolink(styles, link, end),
                '*' | '_' | '~' => {
                    let character = self.chars[self.index];
                    self.emphasis(styles, link, end, character);
                }
                other => {
                    self.buffer.push(other);
                    self.index += 1;
                }
            }
        }
        self.flush(styles, link);
    }

    fn finish(mut self) -> Vec<Span> {
        self.flush(Styles::default(), None);
        let spans = self.out;
        let mut merged: Vec<Span> = Vec::new();
        for span in spans.into_iter().filter(|span| !span.text.is_empty()) {
            let same = merged.last().map_or(false, |last: &Span| {
                last.styles == span.styles && last.link == span.link
            });
            if same {
                if let Some(last) = merged.last_mut() {
                    last.text.push_str(&span.text);
                }
            } else {
                merged.push(span);
            }
        }
        merged
    }

    fn flush(&mut self, styles: Styles, link: Option<&str>) {
        if self.buffer.is_empty() {
            return;
        }
        self.out.push(Span {
            text: std::mem::take(&mut self.buffer),
            styles,
            link: link.map(str::to_string),
        });
    }

    fn code_span(&mut self, styles: Styles, link: Option<&str>, end: usize) {
        let open = self.index;
        let mut run = 0;
        while open + run < end && self.chars[open + run] == '`' {
            run += 1;
        }
        let mut cursor = open + run;
        while cursor < end {
            if self.chars[cursor] != '`' {
                cursor += 1;
                continue;
            }
            let mut close_run = 0;
            while cursor + close_run < end && self.chars[cursor + close_run] == '`' {
                close_run += 1;
            }
            if close_run == run {
                let mut body: String = self.chars[open + run..cursor].iter().collect();
                if body.starts_with(' ') && body.ends_with(' ') && !body.trim_matches(' ').is_empty() {
                    body = body[1..body.len() - 1].to_string();
                }
                self.flush(styles, link);
                if !body.is_empty() {
                    let mut inner = styles;
                    inner.code = true;
                    self.out.push(Span { text: body, styles: inner, link: link.map(str::to_string) });
                }
                self.index = cursor + close_run;
                return;
            }
            cursor += close_run;
        }
        // Unclosed backticks are literal, so a streaming `` ` `` never swallows the rest.
        for _ in 0..run {
            self.buffer.push('`');
        }
        self.index = open + run;
    }

    fn link_span(&mut self, styles: Styles, link: Option<&str>, end: usize) {
        let mut depth = 0i32;
        let mut cursor = self.index;
        let mut label_end: Option<usize> = None;
        while cursor < end {
            match self.chars[cursor] {
                '[' => depth += 1,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        label_end = Some(cursor);
                        break;
                    }
                }
                _ => {}
            }
            cursor += 1;
        }
        let Some(label_end) = label_end else {
            self.buffer.push('[');
            self.index += 1;
            return;
        };
        if label_end + 1 >= end || self.chars[label_end + 1] != '(' {
            self.buffer.push('[');
            self.index += 1;
            return;
        }
        // Balanced parentheses are legal in a URL; count them rather than stopping at the first `)`.
        let mut url_end: Option<usize> = None;
        let mut paren_depth = 0i32;
        let mut scan = label_end + 2;
        while scan < end {
            match self.chars[scan] {
                '(' => paren_depth += 1,
                ')' => {
                    if paren_depth == 0 {
                        url_end = Some(scan);
                        break;
                    }
                    paren_depth -= 1;
                }
                _ => {}
            }
            scan += 1;
        }
        let Some(url_end) = url_end else {
            self.buffer.push('[');
            self.index += 1;
            return;
        };
        let raw_url: String = self.chars[label_end + 2..url_end].iter().collect();
        let raw_url = raw_url.trim();
        let Some(href) = safe_href(raw_url) else {
            self.buffer.push('[');
            self.index += 1;
            return;
        };
        self.flush(styles, link);
        self.index = self.index + 1;
        self.parse(styles, Some(href.as_str()), label_end);
        self.flush(styles, Some(href.as_str()));
        self.index = url_end + 1;
    }

    fn autolink(&mut self, styles: Styles, link: Option<&str>, end: usize) {
        let mut cursor = self.index + 1;
        while cursor < end && self.chars[cursor] != '>' {
            cursor += 1;
        }
        if cursor >= end {
            self.buffer.push('<');
            self.index += 1;
            return;
        }
        let inner: String = self.chars[self.index + 1..cursor].iter().collect();
        let lower = inner.to_ascii_lowercase();
        let http = lower.starts_with("http://") || lower.starts_with("https://");
        if !http || inner.chars().any(char::is_whitespace) {
            self.buffer.push('<');
            self.index += 1;
            return;
        }
        self.flush(styles, link);
        let href = inner.clone();
        self.out.push(Span { text: inner, styles, link: Some(href) });
        self.index = cursor + 1;
    }

    fn emphasis(&mut self, styles: Styles, link: Option<&str>, end: usize, character: char) {
        let open = self.index;
        let mut run = 0;
        while open + run < end && self.chars[open + run] == character {
            run += 1;
        }
        let is_tilde = character == '~';
        let length = if is_tilde { run.min(2) } else { run.min(3) };
        if length < if is_tilde { 2 } else { 1 } {
            self.buffer.push(character);
            self.index += 1;
            return;
        }
        let body_start = open + length;
        // A delimiter needs text on its inside: `* text*` is not emphasis.
        if body_start >= end || self.chars[body_start].is_whitespace() {
            self.append_literal(run);
            return;
        }
        if character == '_' && open > 0 {
            let previous = self.chars[open - 1];
            // Intra-word underscores are snake_case, not emphasis.
            if previous.is_alphanumeric() {
                self.append_literal(run);
                return;
            }
        }
        let Some(close) = self.find_closing(character, length, body_start, end) else {
            self.append_literal(run);
            return;
        };
        self.flush(styles, link);
        let mut inner = styles;
        if is_tilde {
            inner.strike = true;
        } else if length == 3 {
            inner.strong = true;
            inner.emphasis = true;
        } else if length == 2 {
            inner.strong = true;
        } else {
            inner.emphasis = true;
        }
        self.index = body_start;
        self.parse(inner, link, close);
        self.flush(inner, link);
        self.index = close + length;
    }

    fn find_closing(&self, character: char, length: usize, from: usize, end: usize) -> Option<usize> {
        let mut cursor = from;
        while cursor < end {
            if self.chars[cursor] != character {
                cursor += 1;
                continue;
            }
            let mut run = 0;
            while cursor + run < end && self.chars[cursor + run] == character {
                run += 1;
            }
            let preceded_by_space = cursor == 0 || self.chars[cursor - 1].is_whitespace();
            if run >= length && !preceded_by_space {
                if character == '_'
                    && cursor + length < self.chars.len()
                    && self.chars[cursor + length].is_alphanumeric()
                {
                    cursor += run;
                    continue;
                }
                return Some(cursor);
            }
            cursor += run;
        }
        None
    }

    fn append_literal(&mut self, count: usize) {
        for _ in 0..count {
            if self.index < self.chars.len() {
                self.buffer.push(self.chars[self.index]);
                self.index += 1;
            }
        }
    }
}

fn is_ascii_punctuation(character: char) -> bool {
    character.is_ascii() && "!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~".contains(character)
}

// ---------------------------------------------------------------------------------------------
// Bare URLs — `InlineMarkdown.linkified`
// ---------------------------------------------------------------------------------------------

/// A URL written as plain text is still a link; code spans and existing links are left alone.
fn linkify(spans: Vec<Span>) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    for span in spans {
        if span.styles.code || span.link.is_some() {
            out.push(span);
            continue;
        }
        let text = span.text.clone();
        let mut cursor = 0usize;
        let mut found = false;
        while let Some(start) = find_url_start(&text, cursor) {
            let raw_end = url_end(&text, start);
            let end = trim_url_end(&text, start, raw_end);
            if end <= start {
                break;
            }
            if start > cursor {
                out.push(Span { text: text[cursor..start].to_string(), styles: span.styles, link: None });
            }
            let literal = text[start..end].to_string();
            out.push(Span { text: literal.clone(), styles: span.styles, link: Some(literal) });
            cursor = end;
            found = true;
        }
        if !found {
            out.push(span);
            continue;
        }
        if cursor < text.len() {
            out.push(Span { text: text[cursor..].to_string(), styles: span.styles, link: None });
        }
    }
    out
}

fn find_url_start(text: &str, from: usize) -> Option<usize> {
    let https = text[from..].find("https://").map(|at| from + at);
    let http = text[from..].find("http://").map(|at| from + at);
    match (https, http) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

fn url_end(text: &str, start: usize) -> usize {
    let mut end = start;
    for (offset, ch) in text[start..].char_indices() {
        if ch.is_whitespace() || matches!(ch, '<' | '>' | '"' | '`' | '\u{201c}' | '\u{201d}') {
            return start + offset;
        }
        end = start + offset + ch.len_utf8();
    }
    end
}

/// Give sentence punctuation back to the prose — and a closing bracket whose opener is not inside
/// the URL — so a link at the end of a sentence does not swallow the full stop.
fn trim_url_end(text: &str, start: usize, mut end: usize) -> usize {
    loop {
        if end <= start {
            return end;
        }
        let body = &text[start..end];
        let last = match body.chars().next_back() {
            Some(ch) => ch,
            None => return end,
        };
        if (last == '»' && text[..start].ends_with('«'))
            || (last == '«' && text[..start].ends_with('»'))
        {
            end -= last.len_utf8();
            continue;
        }
        if matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | '\'' | '\u{2019}' | '\u{2026}' | '。' | '！' | '？') {
            end -= last.len_utf8();
            continue;
        }
        if matches!(last, ')' | ']' | '}') {
            let open = match last {
                ')' => '(',
                ']' => '[',
                _ => '{',
            };
            if body.matches(open).count() < body.matches(last).count() {
                end -= last.len_utf8();
                continue;
            }
        }
        return end;
    }
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn html_of(text: &str) -> String {
        render(text).into_string()
    }

    #[test]
    fn list_items_are_neither_table_rows_nor_headers() {
        for marker in ["-", "+", "*", "2."] {
            let body = html_of(&format!("Key | Value\n--- | ---\na | b\n{marker}\tleft | right"));
            assert!(body.contains("<li>left | right</li>"), "{body}");
            let body = html_of(&format!("{marker} left | right\n--- | ---"));
            assert!(body.contains("<li>left | right</li>"), "{body}");
        }
    }

    #[test]
    fn indented_headings_interrupt_prose() {
        for spaces in 1..=3 {
            let body = html_of(&format!("Intro\n{}## Setup", " ".repeat(spaces)));
            assert!(body.contains(r#"<h2 class="md-heading">Setup</h2>"#), "{body}");
        }
        assert_eq!(heading_line("    ## Setup"), None);
        assert_eq!(heading_line("  #123"), None);
    }

    #[test]
    fn thematic_breaks_interrupt_bullets() {
        for rule in ["----", "___", "   ***", "- - -", "*\t* *"] {
            let html = html_of(&format!("- item\n{rule}\nAfter"));
            assert!(html.contains("</ul><hr class=\"md-rule\">"), "{html}");
        }
        for text in ["    ---", "- * -", "**", "---x"] {
            assert!(!is_rule(text));
        }
    }

    #[test]
    fn quotes_accept_an_optional_separator() {
        for marker in [">", "> ", ">\t"] {
            let body = html_of(&format!("Intro\n  {marker}quoted words"));
            assert!(body.contains(r#"<blockquote class="md-quote">quoted words</blockquote>"#), "{body}");
        }
    }

    #[test]
    fn long_numeric_identifiers_stay_literal() {
        let body = html_of("0000000001. Record");
        assert!(body.contains("0000000001. Record"), "{body}");
        let table = html_of("Record | Status\n--- | ---\n0000000001. Record | Open");
        assert!(table.contains("<td") && table.contains("0000000001. Record"), "{table}");
        assert_eq!(numbered_line("123456789. Step"), Some((123456789, "Step")));
    }

    #[test]
    fn heading_closing_hashes_are_markup() {
        let body = html_of("## Setup ###  \n## C#\n## Release #2\n## ###");
        assert_eq!(body, concat!(
            r#"<h2 class="md-heading">Setup</h2>"#,
            r#"<h2 class="md-heading">C#</h2>"#,
            r#"<h2 class="md-heading">Release #2</h2>"#,
            r#"<h2 class="md-heading"></h2>"#,
        ));
    }

    #[test]
    fn escaping_comes_first() {
        let body = html_of("<script>alert(1)</script> and <img src=x onerror=alert(2)>");
        assert!(!body.contains("<script"), "a script tag must not reach the page: {body}");
        assert!(!body.contains("<img"), "nor any other tag: {body}");
        assert!(body.contains("&lt;script&gt;"), "it is drawn as its own characters: {body}");
        assert!(body.contains("&lt;img"), "{body}");
    }

    #[test]
    fn escaping_survives_inline_markup() {
        let body = html_of("**<b>bold</b>**");
        assert!(body.contains("<strong>"), "the emphasis is structure: {body}");
        assert!(body.contains("&lt;b&gt;bold&lt;/b&gt;"), "{body}");
        assert!(!body.contains("<b>bold</b>"), "{body}");
    }

    #[test]
    fn hashes_in_issue_references_are_literal() {
        let body = html_of("Updates\n#123 resolved\n\n#release\n\n####### text\n\n##\tDetails");
        for literal in ["#123 resolved", "#release", "####### text"] {
            assert!(body.contains(literal), "{body}");
        }
        assert!(body.contains("<h2 class=\"md-heading\">Details</h2>"), "{body}");
    }

    #[test]
    fn indented_bullets_interrupt_paragraphs_and_group_as_a_list() {
        for marker in ["-", "*", "+"] {
            for indent in [" ", "  ", "   "] {
                let body = html_of(&format!("Intro\n{indent}{marker} one\n{indent}{marker} two"));
                assert!(body.contains(r#"<ul class="md-list"><li>one</li><li>two</li></ul>"#), "{body}");
            }
        }
        assert!(!html_of("    - text").contains("<ul"));
    }

    #[test]
    fn headings_lists_code_and_links_are_elements() {
        let quote = html_of("> a | b\n--- | ---");
        assert!(quote.contains("<blockquote"), "{quote}");
        let body = html_of("# Title\n\n- one\n- two\n\n1. first\n2. second\n\n```rust\nfn main() {}\n```");
        assert!(body.contains("<h1 class=\"md-heading\">Title</h1>"), "{body}");
        assert!(body.contains("<ul class=\"md-list\"><li>one</li><li>two</li></ul>"), "{body}");
        assert!(body.contains("<ol class=\"md-list\" start=\"1\"><li>first</li><li>second</li></ol>"), "{body}");
        assert!(body.contains("<pre class=\"md-pre\"><code>fn main() {}</code></pre>"), "{body}");
        assert!(body.contains("data-action=\"copy-code\""), "a code block carries its copy control: {body}");
        assert!(body.contains("md-code-lang\">rust<"), "the fence's language is named: {body}");
    }

    #[test]
    fn inline_code_preserves_space_only_content() {
        let body = html_of("Indent with `    ` or ` tab `.");
        assert!(body.contains("<code>    </code>"), "{body}");
        assert!(body.contains("<code>tab</code>"), "{body}");
    }

    #[test]
    fn inline_runs_carry_their_own_elements() {
        let body = html_of("this is **bold**, *italic*, `code` and ~~gone~~");
        assert!(body.contains("<strong>bold</strong>"), "{body}");
        assert!(body.contains("<em>italic</em>"), "{body}");
        assert!(body.contains("<code>code</code>"), "{body}");
        assert!(body.contains("<del>gone</del>"), "{body}");
    }

    #[test]
    fn only_openable_schemes_become_links() {
        let ok = html_of("see [the docs](https://example.com/a?b=1) and <https://example.org>");
        assert!(ok.contains("<a href=\"https://example.com/a?b=1\""), "{ok}");
        assert!(ok.contains("<a href=\"https://example.org\""), "{ok}");
        let bad = html_of("[click](javascript:alert(1)) [data](data:text/html,x)");
        assert!(!bad.contains("<a "), "an unsafe scheme is not a link: {bad}");
        assert!(bad.contains("javascript:alert(1)"), "it is the words it is: {bad}");
    }

    #[test]
    fn a_bare_url_in_prose_is_linkified_but_not_inside_code() {
        let body = html_of("go to https://example.com/x. now");
        assert!(body.contains("href=\"https://example.com/x\""), "{body}");
        assert!(body.contains("</a>."), "the full stop stays prose: {body}");
        let internal = html_of("https://example.com/it’s-here");
        assert!(internal.contains("href=\"https://example.com/it’s-here\""), "{internal}");
        let quoted = html_of("Open ‘https://example.com/docs’.");
        assert!(quoted.contains("href=\"https://example.com/docs\""), "{quoted}");
        assert!(quoted.contains("</a>’."), "{quoted}");
        for (open, close) in [('«', '»'), ('»', '«')] {
            let quoted = html_of(&format!("Open {open}https://example.com/docs{close}."));
            assert!(quoted.contains("href=\"https://example.com/docs\""), "{quoted}");
        }
        let path = html_of("https://example.com/a»b");
        assert!(path.contains("href=\"https://example.com/a»b\""), "{path}");
        for stop in ["。", "！", "？"] {
            let sentence = html_of(&format!("参照 https://example.com/docs{stop}"));
            assert!(sentence.contains(r#"href="https://example.com/docs""#), "{sentence}");
            let close = String::from("</a>") + stop;
            assert!(sentence.contains(&close), "{sentence}");
            let path = html_of(&format!("https://example.com/a{stop}b"));
            assert!(path.contains(&format!(r#"href="https://example.com/a{stop}b""#)), "{path}");
        }
        let code = html_of("`https://example.com`");
        assert!(!code.contains("<a "), "a URL in a code span is text about a URL: {code}");
    }

    #[test]
    fn an_unclosed_fence_is_a_code_block_marked_streaming() {
        let body = html_of("```sh\nls -la");
        assert!(body.contains("<pre class=\"md-pre\">"), "{body}");
        assert!(body.contains("streaming"), "{body}");
    }

    #[test]
    fn blank_table_headers_require_a_matching_delimiter() {
        let heading = html_of("# a | b\n--- | ---");
        assert!(!heading.contains("<table>") && heading.contains(r#"<h1 class="md-heading">a | b</h1>"#), "{heading}");
        let body = html_of("| | |\n| --- | ---: |\n| a | b |");
        assert!(body.contains(r#"<th class=""></th><th class="md-right"></th>"#), "{body}");
        assert!(body.contains(r#"<td class="md-right">b</td>"#), "{body}");
        assert!(html_of("|\n|---|").contains("<table>"));
        assert!(!html_of("| | |\n|---|").contains("<table>"));
        assert!(!html_of("| | |").contains("<table>"));
    }

    #[test]
    fn a_literal_backtick_does_not_swallow_table_columns() {
        let body = html_of("| Key | Meaning |\n| --- | --- |\n| ` | Grave accent |\n| `a|b` | Pattern |");
        assert!(body.contains("<td class=\"\">Grave accent</td>"), "{body}");
        assert!(body.contains("<td class=\"\">Pattern</td>"), "{body}");
    }

    #[test]
    fn inline_code_at_row_start_does_not_end_a_table() {
        assert!(!is_row_line("```rust | example"));
        let body = html_of("Name | State\n--- | ---\n```foo``` | Ready\nbar | Done");
        assert_eq!(body.matches("<td").count(), 4, "{body}");
        assert!(body.contains("<code>foo</code>"), "{body}");
    }

    #[test]
    fn escaped_backticks_do_not_join_table_cells() {
        let body = html_of("| Key | Example |\n| --- | --- |\n| \\` | \\`x |");
        assert!(body.contains(r#"<td class="">`</td><td class="">`x</td>"#), "{body}");
    }

    #[test]
    fn a_pipe_table_is_a_table() {
        for invalid in ["::---", "---::"] {
            let body = html_of(&format!("Name | Status\n{invalid} | ---\na | b"));
            assert!(!body.contains("<table>") && body.contains(invalid), "{body}");
        }
        let body = html_of("| a | b |\n| --- | ---: |\n| 1 | 2 |");
        assert!(body.contains("<table>"), "{body}");
        assert!(body.contains("<th class=\"\">a</th>"), "{body}");
        assert!(body.contains("<th class=\"md-right\">b</th>"), "{body}");
        assert!(body.contains("<td class=\"\">1</td>"), "{body}");
    }

    #[test]
    fn indented_quotes_interrupt_paragraphs() {
        for spaces in 0..=4 {
            let body = html_of(&format!("Intro\n{}> quoted words", " ".repeat(spaces)));
            assert_eq!(body.contains("<blockquote class=\"md-quote\">quoted words</blockquote>"), spaces <= 3, "{body}");
        }
    }

    #[test]
    fn a_quote_and_a_rule_are_block_elements() {
        let body = html_of("> quoted words\n\n---");
        assert!(body.contains("<blockquote class=\"md-quote\">quoted words</blockquote>"), "{body}");
        assert!(body.contains("<hr class=\"md-rule\">"), "{body}");
    }

    #[test]
    fn a_half_streamed_delimiter_stays_text() {
        let body = html_of("an **unclosed bold");
        assert!(body.contains("**unclosed bold"), "{body}");
        assert!(!body.contains("<strong>"), "{body}");
    }
}
