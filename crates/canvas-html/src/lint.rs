//! Static import scanner for HTML effects (#1182).
//!
//! One scanner used by `canvas-rgb effects check`, `POST /api/v1/effects/inspect`,
//! and the editor's import check panel. It reads untrusted text up to 1 MiB in linear
//! time with no backtracking regular expressions, skips comments/strings/template
//! literal text/regexes, groups findings into one entry per kind of problem (at most
//! [`MAX_LINES_PER_FINDING`] unique lines per kind plus a count), and never blocks an
//! import or modifies the file.

use crate::audio::{is_ident_part, is_ident_start, keyword_allows_regex};
use crate::parse::{find_sub, find_tag_end, memchr, parse_attrs, tag_name, CloseTags};
use std::collections::{BTreeMap, BTreeSet};

/// Maximum unique lines stored on a single finding. Extras are counted in [`Finding::more_lines`].
pub const MAX_LINES_PER_FINDING: usize = 50;
/// Maximum number of distinct finding entries returned by [`inspect`].
pub const MAX_FINDINGS: usize = 50;
/// Maximum input bytes scanned (matches `EFFECT_IMPORT_MAX_BYTES`).
pub const MAX_SCAN_BYTES: usize = canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES;

/// How serious a finding is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
}

/// What kind of finding this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    MissingApi,
    Syntax,
    Runtime,
    Meta,
}

/// One grouped static finding pointing at line numbers in the original file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub severity: Severity,
    pub kind: Kind,
    pub code: &'static str,
    pub lines: Vec<u32>,
    pub more_lines: usize,
    pub column: Option<u32>,
    pub message: String,
}

/// Result of running [`inspect`] on an effect file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Report {
    pub findings: Vec<Finding>,
    pub omitted: usize,
}

struct Rule {
    name: &'static str,
    code: &'static str,
    /// Plain-language summary without trailing period or line list.
    summary: &'static str,
}

/// Text calls/properties collapsed into one `"text"` entry — emitted only when the file
/// draws text (`fillText`/`strokeText`) or calls `measureText` (which stops the script).
const TEXT_DRAW_NOOPS: &[&str] = &["fillText"];
const TEXT_STOPPING_METHODS: &[&str] = &["strokeText", "measureText"];
const TEXT_STATE_PROPS: &[&str] = &["textAlign", "textBaseline"];
const TEXT_ASSIGN_PROPS: &[&str] = &["font"];

/// Canvas 2D methods that are missing (`undefined`) on the runtime's 2D context and stop the script.
const UNSUPPORTED_CTX_PROPS: &[Rule] = &[
    Rule {
        name: "isPointInPath",
        code: "ctx_is_point_in_path",
        summary: "isPointInPath is not available and stops the script here",
    },
    Rule {
        name: "arcTo",
        code: "ctx_arc_to",
        summary: "arcTo is not available and stops the script here",
    },
    Rule {
        name: "roundRect",
        code: "ctx_round_rect",
        summary: "roundRect is not available and stops the script here",
    },
    Rule {
        name: "createPattern",
        code: "ctx_create_pattern",
        summary: "Repeating image patterns (createPattern) are not available and stop the script here",
    },
];

/// Canvas 2D properties that collide with common JS methods (such as `Array.prototype.filter`),
/// so they are flagged only on property assignment (`obj.filter = ...`).
const UNSUPPORTED_CTX_ASSIGN_PROPS: &[Rule] = &[Rule {
    name: "filter",
    code: "ctx_filter",
    summary: "Canvas filters (such as blur) are ignored; the rest still draws",
}];

/// Globals missing (`undefined`) from the runtime's global object.
const UNSUPPORTED_GLOBALS: &[Rule] = &[
    Rule {
        name: "fetch",
        code: "fetch",
        summary: "Network requests (fetch) are not available and stop the script here",
    },
    Rule {
        name: "XMLHttpRequest",
        code: "xml_http_request",
        summary: "Network requests (XMLHttpRequest) are not available and stop the script here",
    },
    Rule {
        name: "WebSocket",
        code: "web_socket",
        summary: "Live network connections (WebSocket) are not available and stop the script here",
    },
    Rule {
        name: "localStorage",
        code: "local_storage",
        summary: "Saved browser storage (localStorage) is not available and stops the script here",
    },
];

/// Properties missing (`undefined`) on `engine`.
const UNSUPPORTED_ENGINE_PROPS: &[Rule] = &[Rule {
    name: "zone",
    code: "engine_zone",
    summary: "Device zone controls (engine.zone) are not available",
}];

/// Constructors missing (`undefined`) on the runtime, flagged as `new <Name>`.
const UNSUPPORTED_CONSTRUCTORS: &[Rule] = &[Rule {
    name: "Meter",
    code: "meter",
    summary: "SignalRGB meters (Meter) are not available and stop the script here",
}];

/// Formats a list of lines (plus omitted count) in plain words:
/// `(line 12)`, `(lines 12 and 20)`, `(lines 12, 20 and 31)`, or `(lines 4, 5, 6 and 41 more)`.
pub fn format_lines(lines: &[u32], more_lines: usize) -> String {
    let total = lines.len() + more_lines;
    match total {
        0 => String::new(),
        1 => format!("(line {})", lines[0]),
        2 => format!("(lines {} and {})", lines[0], lines[1]),
        3 => format!("(lines {}, {} and {})", lines[0], lines[1], lines[2]),
        n => format!("(lines {}, {}, {} and {} more)", lines[0], lines[1], lines[2], n - 3),
    }
}

#[derive(Default)]
struct Group {
    summary: &'static str,
    lines: BTreeSet<u32>,
    first_col: Option<u32>,
}

impl Group {
    fn record(&mut self, summary: &'static str, line: u32, col: u32) {
        self.summary = summary;
        if self.lines.insert(line) && self.first_col.is_none() {
            self.first_col = Some(col);
        }
    }
}

#[derive(Default)]
struct Accumulator {
    groups: BTreeMap<&'static str, Group>,
    text_lines: BTreeSet<u32>,
    text_first_col: Option<u32>,
    text_drawn: bool,
    text_stops: bool,
}

impl Accumulator {
    fn record(&mut self, code: &'static str, summary: &'static str, line: u32, col: u32) {
        self.groups.entry(code).or_default().record(summary, line, col);
    }

    fn record_text(&mut self, line: u32, col: u32, draws: bool, stops: bool) {
        if self.text_lines.insert(line) && self.text_first_col.is_none() {
            self.text_first_col = Some(col);
        }
        self.text_drawn |= draws;
        self.text_stops |= stops;
    }

    fn finish(mut self) -> Report {
        if self.text_drawn || self.text_stops {
            let summary = if self.text_stops {
                "Text is not drawn and stops the script here"
            } else {
                "Text is not drawn"
            };
            self.groups.insert(
                "text",
                Group {
                    summary,
                    lines: self.text_lines,
                    first_col: self.text_first_col,
                },
            );
        }

        let mut findings: Vec<Finding> = self
            .groups
            .into_iter()
            .map(|(code, group)| {
                let total = group.lines.len();
                let lines: Vec<u32> = group.lines.into_iter().take(MAX_LINES_PER_FINDING).collect();
                let more_lines = total.saturating_sub(lines.len());
                let where_text = format_lines(&lines, more_lines);
                let message = if where_text.is_empty() {
                    format!("{}.", group.summary)
                } else {
                    format!("{} {where_text}.", group.summary)
                };
                Finding {
                    severity: Severity::Warning,
                    kind: Kind::MissingApi,
                    code,
                    lines,
                    more_lines,
                    column: group.first_col,
                    message,
                }
            })
            .collect();

        // Order: errors first, then by first line, then by code for stability.
        findings.sort_by_key(|f| (f.severity, f.lines.first().copied().unwrap_or(u32::MAX), f.code));

        let omitted = findings.len().saturating_sub(MAX_FINDINGS);
        findings.truncate(MAX_FINDINGS);
        Report { findings, omitted }
    }
}

/// Scans an HTML effect file (at most [`MAX_SCAN_BYTES`]) and returns grouped findings.
pub fn inspect(html: &str) -> Report {
    let html = cap_utf8(html, MAX_SCAN_BYTES);
    let bytes = html.as_bytes();
    let close_tags = CloseTags::new(html);
    let mut scripts: Vec<(usize, usize, u32, u32)> = Vec::new();
    let mut acc = Accumulator::default();

    let mut i = 0usize;
    let mut cursor = Cursor::default();

    while i < bytes.len() {
        let Some(tag_start) = memchr(bytes, b'<', i) else { break };
        cursor.advance_to(html, tag_start);
        if bytes[tag_start..].starts_with(b"<!--") {
            match find_sub(bytes, b"-->", tag_start + 4) {
                Some(end) => {
                    i = end + 3;
                    continue;
                }
                None => break,
            }
        }
        if bytes[tag_start..].starts_with(b"<!") {
            match memchr(bytes, b'>', tag_start) {
                Some(end) => {
                    i = end + 1;
                    continue;
                }
                None => break,
            }
        }
        let Some(tag_end) = find_tag_end(bytes, tag_start) else { break };
        let raw = &html[tag_start + 1..tag_end];
        let tag_line = cursor.line;
        let tag_col = cursor.col;
        i = tag_end + 1;

        let Some(name) = tag_name(raw) else { continue };
        if name.eq_ignore_ascii_case("script") {
            let attrs = parse_attrs(raw);
            let has_src = attrs.iter().any(|(k, _)| k.eq_ignore_ascii_case("src"));
            let is_module = attrs
                .iter()
                .any(|(k, v)| k.eq_ignore_ascii_case("type") && v.trim().eq_ignore_ascii_case("module"));
            if has_src {
                acc.record(
                    "external_script",
                    "Scripts loaded from outside this file are skipped",
                    tag_line,
                    tag_col,
                );
            } else if is_module {
                acc.record(
                    "module_script",
                    "Module scripts run as ordinary scripts, so import and export do not work",
                    tag_line,
                    tag_col,
                );
            }
            let body_end = close_tags.first_close(i, "script").unwrap_or(bytes.len());
            if !has_src {
                cursor.advance_to(html, i);
                scripts.push((i, body_end, cursor.line, cursor.col));
            }
            i = if body_end < bytes.len() {
                close_tags.after_close(body_end, bytes.len())
            } else {
                bytes.len()
            };
        }
    }

    for (start, end, line, col) in scripts {
        scan_script(&html[start..end], line, col, &mut acc);
    }

    acc.finish()
}

fn cap_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Tracks 1-based line and character column while moving strictly forward.
struct Cursor {
    at: usize,
    line: u32,
    col: u32,
}

impl Default for Cursor {
    fn default() -> Self {
        Self { at: 0, line: 1, col: 1 }
    }
}

impl Cursor {
    fn advance_to(&mut self, html: &str, to: usize) {
        let bytes = html.as_bytes();
        let mut i = self.at;
        while i < to && i < bytes.len() {
            let b = bytes[i];
            if b == b'\r' {
                self.line += 1;
                self.col = 1;
                i += if i + 1 < bytes.len() && bytes[i + 1] == b'\n' { 2 } else { 1 };
                continue;
            }
            if b == b'\n' {
                self.line += 1;
                self.col = 1;
                i += 1;
                continue;
            }
            let ch = html[i..].chars().next().unwrap();
            if !(self.line == 1 && self.col == 1 && ch == '\u{feff}') {
                self.col += 1;
            }
            i += ch.len_utf8();
        }
        self.at = to;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Chain {
    None,
    GlobalRoot,
    GlobalDot,
    Window,
    WindowDot,
    Engine,
    EngineDot,
}

/// Scans a single inline `<script>` body in one linear pass, tracking exact file lines and columns.
fn scan_script(src: &str, start_line: u32, start_col: u32, acc: &mut Accumulator) {
    let bytes = src.as_bytes();
    let mut i = 0usize;
    let mut line = start_line;
    let mut col = start_col;
    let mut chain = Chain::None;
    let mut after_dot = false;
    let mut after_new = false;
    let mut regex_allowed = true;
    let mut template_stack: Vec<usize> = Vec::new();

    let advance_slice = |from: usize, to: usize, line: &mut u32, col: &mut u32| {
        let mut p = from;
        while p < to {
            let b = bytes[p];
            if b == b'\r' {
                *line += 1;
                *col = 1;
                p += if p + 1 < to && bytes[p + 1] == b'\n' { 2 } else { 1 };
            } else if b == b'\n' {
                *line += 1;
                *col = 1;
                p += 1;
            } else {
                let step = if b < 0x80 {
                    1
                } else {
                    src[p..].chars().next().map_or(1, char::len_utf8)
                };
                *col += 1;
                p += step;
            }
        }
    };

    while i < bytes.len() {
        let b = bytes[i];

        if b == b'\r' {
            line += 1;
            col = 1;
            i += if i + 1 < bytes.len() && bytes[i + 1] == b'\n' { 2 } else { 1 };
            continue;
        }
        if b == b'\n' {
            line += 1;
            col = 1;
            i += 1;
            continue;
        }
        if b.is_ascii_whitespace() {
            col += 1;
            i += 1;
            continue;
        }

        // Line comment.
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i += 2;
            col += 2;
            while i < bytes.len() && bytes[i] != b'\n' && bytes[i] != b'\r' {
                let step = if bytes[i] < 0x80 {
                    1
                } else {
                    src[i..].chars().next().map_or(1, char::len_utf8)
                };
                col += 1;
                i += step;
            }
            continue;
        }

        // Block comment (non-nesting, linear).
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let mut end = i + 2;
            while end + 1 < bytes.len() && !(bytes[end] == b'*' && bytes[end + 1] == b'/') {
                end += 1;
            }
            let next = if end + 1 < bytes.len() { end + 2 } else { bytes.len() };
            advance_slice(i, next, &mut line, &mut col);
            i = next;
            continue;
        }

        // Regex literal vs division operator.
        if b == b'/' {
            if regex_allowed {
                let next = skip_regex_here(bytes, i + 1);
                advance_slice(i, next, &mut line, &mut col);
                i = next;
                regex_allowed = false;
            } else {
                i += 1;
                col += 1;
                regex_allowed = true;
            }
            chain = Chain::None;
            after_dot = false;
            after_new = false;
            continue;
        }

        // Single or double quoted string.
        if b == b'\'' || b == b'"' {
            let next = skip_quoted_here(bytes, i + 1, b);
            advance_slice(i, next, &mut line, &mut col);
            i = next;
            chain = Chain::None;
            after_dot = false;
            after_new = false;
            regex_allowed = false;
            continue;
        }

        // Template literal.
        if b == b'`' {
            let (next, entered) = skip_template_here(bytes, i + 1);
            advance_slice(i, next, &mut line, &mut col);
            i = next;
            if entered {
                template_stack.push(1);
                regex_allowed = true;
            } else {
                regex_allowed = false;
            }
            chain = Chain::None;
            after_dot = false;
            after_new = false;
            continue;
        }

        // Optional chaining `?.` (ignore before digit, which is ternary).
        if b == b'?'
            && bytes.get(i + 1) == Some(&b'.')
            && !bytes.get(i + 2).is_some_and(u8::is_ascii_digit)
        {
            chain = match chain {
                Chain::GlobalRoot => Chain::GlobalDot,
                Chain::Window => Chain::WindowDot,
                Chain::Engine => Chain::EngineDot,
                _ => Chain::None,
            };
            after_dot = true;
            after_new = false;
            regex_allowed = false;
            i += 2;
            col += 2;
            continue;
        }

        // Property dot `.` (ignore float literals like `.5`).
        if b == b'.' && !bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
            chain = match chain {
                Chain::GlobalRoot => Chain::GlobalDot,
                Chain::Window => Chain::WindowDot,
                Chain::Engine => Chain::EngineDot,
                _ => Chain::None,
            };
            after_dot = true;
            after_new = false;
            regex_allowed = false;
            i += 1;
            col += 1;
            continue;
        }

        // Identifier / keyword.
        if is_ident_start(b) {
            let word_start = i;
            let word_line = line;
            let word_col = col;
            let mut end = i + 1;
            while end < bytes.len() && is_ident_part(bytes[end]) {
                end += 1;
            }
            advance_slice(i, end, &mut line, &mut col);
            i = end;
            let word = &src[word_start..end];

            if after_new && !after_dot {
                if let Some(rule) = UNSUPPORTED_CONSTRUCTORS
                    .iter()
                    .chain(UNSUPPORTED_GLOBALS.iter())
                    .find(|r| r.name == word)
                {
                    acc.record(rule.code, rule.summary, word_line, word_col);
                }
            } else if chain == Chain::EngineDot {
                if let Some(rule) = UNSUPPORTED_ENGINE_PROPS.iter().find(|r| r.name == word) {
                    acc.record(rule.code, rule.summary, word_line, word_col);
                }
            } else if after_dot {
                if TEXT_DRAW_NOOPS.contains(&word) {
                    acc.record_text(word_line, word_col, true, false);
                } else if TEXT_STOPPING_METHODS.contains(&word) {
                    acc.record_text(word_line, word_col, true, true);
                } else if TEXT_STATE_PROPS.contains(&word) {
                    acc.record_text(word_line, word_col, false, false);
                } else if TEXT_ASSIGN_PROPS.contains(&word) {
                    if is_assignment_after(bytes, end) {
                        acc.record_text(word_line, word_col, false, false);
                    }
                } else if let Some(rule) = UNSUPPORTED_CTX_PROPS.iter().find(|r| r.name == word) {
                    acc.record(rule.code, rule.summary, word_line, word_col);
                } else if let Some(rule) = UNSUPPORTED_CTX_ASSIGN_PROPS.iter().find(|r| r.name == word) {
                    if is_assignment_after(bytes, end) {
                        acc.record(rule.code, rule.summary, word_line, word_col);
                    }
                } else if chain == Chain::GlobalDot || chain == Chain::WindowDot {
                    if let Some(rule) = UNSUPPORTED_GLOBALS.iter().find(|r| r.name == word) {
                        acc.record(rule.code, rule.summary, word_line, word_col);
                    }
                }
            } else if let Some(rule) = UNSUPPORTED_GLOBALS.iter().find(|r| r.name == word) {
                acc.record(rule.code, rule.summary, word_line, word_col);
            }

            chain = if word == "window" && !after_dot {
                Chain::Window
            } else if word == "globalThis" && !after_dot {
                Chain::GlobalRoot
            } else if word == "engine" && (!after_dot || chain == Chain::GlobalDot || chain == Chain::WindowDot) {
                Chain::Engine
            } else {
                Chain::None
            };
            after_dot = false;
            after_new = word == "new";
            regex_allowed = keyword_allows_regex(word);
            continue;
        }

        // Numeric literal.
        if b.is_ascii_digit() {
            let mut end = i + 1;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_' || bytes[end] == b'.')
            {
                end += 1;
            }
            col += (end - i) as u32;
            i = end;
            chain = Chain::None;
            after_dot = false;
            after_new = false;
            regex_allowed = false;
            continue;
        }

        // Braces track template expression nesting.
        if b == b'{' {
            if let Some(depth) = template_stack.last_mut() {
                *depth += 1;
            }
            i += 1;
            col += 1;
            chain = Chain::None;
            after_dot = false;
            after_new = false;
            regex_allowed = true;
            continue;
        }
        if b == b'}' {
            if let Some(depth) = template_stack.last_mut() {
                *depth -= 1;
                if *depth == 0 {
                    template_stack.pop();
                    let (next, entered) = skip_template_here(bytes, i + 1);
                    advance_slice(i, next, &mut line, &mut col);
                    i = next;
                    if entered {
                        template_stack.push(1);
                        regex_allowed = true;
                    } else {
                        regex_allowed = false;
                    }
                    chain = Chain::None;
                    after_dot = false;
                    after_new = false;
                    continue;
                }
            }
            i += 1;
            col += 1;
            chain = Chain::None;
            after_dot = false;
            after_new = false;
            regex_allowed = true;
            continue;
        }

        let step = if b < 0x80 {
            1
        } else {
            src[i..].chars().next().map_or(1, char::len_utf8)
        };
        regex_allowed = !matches!(b, b')' | b']');
        chain = Chain::None;
        after_dot = false;
        after_new = false;
        col += 1;
        i += step;
    }
}

fn is_assignment_after(bytes: &[u8], mut i: usize) -> bool {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    bytes.get(i) == Some(&b'=') && bytes.get(i + 1) != Some(&b'=')
}

fn skip_quoted_here(bytes: &[u8], mut i: usize, quote: u8) -> usize {
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i = (i + 2).min(bytes.len()),
            b if b == quote => return i + 1,
            _ => i += 1,
        }
    }
    bytes.len()
}

fn skip_template_here(bytes: &[u8], mut i: usize) -> (usize, bool) {
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i = (i + 2).min(bytes.len()),
            b'`' => return (i + 1, false),
            b'$' if bytes.get(i + 1) == Some(&b'{') => return (i + 2, true),
            _ => i += 1,
        }
    }
    (bytes.len(), false)
}

fn skip_regex_here(bytes: &[u8], mut i: usize) -> usize {
    let mut in_class = false;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i = (i + 2).min(bytes.len()),
            b'\n' | b'\r' => return i,
            b'[' => {
                in_class = true;
                i += 1;
            }
            b']' => {
                in_class = false;
                i += 1;
            }
            b'/' if !in_class => {
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                    i += 1;
                }
                return i;
            }
            _ => i += 1,
        }
    }
    bytes.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_lines_matches_plain_english_examples() {
        assert_eq!(format_lines(&[12], 0), "(line 12)");
        assert_eq!(format_lines(&[12, 20], 0), "(lines 12 and 20)");
        assert_eq!(format_lines(&[12, 20, 31], 0), "(lines 12, 20 and 31)");
        assert_eq!(format_lines(&[4, 5, 6], 41), "(lines 4, 5, 6 and 41 more)");
    }

    #[test]
    fn lint_groups_repeated_lines_into_one_entry_per_kind() {
        let html = r#"<head><title>G</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
localStorage.getItem("a");
localStorage.getItem("a");
localStorage.setItem("b", "1");
localStorage.removeItem("b");
localStorage.clear();
</script>"#;
        let report = inspect(html);
        assert_eq!(report.findings.len(), 1, "expected 1 grouped entry: {:?}", report.findings);
        let f = &report.findings[0];
        assert_eq!(f.code, "local_storage");
        assert_eq!(f.lines, vec![4, 5, 6, 7, 8]);
        assert_eq!(f.more_lines, 0);
        assert!(
            f.message.contains("stops the script") && f.message.contains("(lines 4, 5, 6 and 2 more)."),
            "unexpected message: {}",
            f.message
        );
    }

    #[test]
    fn lint_caps_lines_per_kind_at_50_and_counts_more_lines() {
        let mut body = String::new();
        for i in 0..65 {
            body.push_str(&format!("localStorage.getItem(\"k{i}\");\n"));
        }
        let html = format!("<head><title>Many</title></head>\n<body><canvas id=\"c\" width=\"320\" height=\"200\"></canvas></body>\n<script>\n{body}</script>");
        let report = inspect(&html);
        assert_eq!(report.findings.len(), 1);
        let f = &report.findings[0];
        assert_eq!(f.lines.len(), MAX_LINES_PER_FINDING);
        assert_eq!(f.more_lines, 15);
        assert!(
            f.message.contains("(lines 4, 5, 6 and 62 more)."),
            "unexpected message: {}",
            f.message
        );
    }

    #[test]
    fn lint_groups_text_only_when_drawing_or_measuring_text() {
        // font / textAlign / textBaseline alone produce NO finding.
        let setup_only = r#"<head><title>SetupOnly</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
ctx.font = "16px sans-serif";
ctx.textAlign = "center";
ctx.textBaseline = "middle";
</script>"#;
        assert!(inspect(setup_only).findings.is_empty(), "text setup alone should stay quiet");

        // fillText + font/textAlign/textBaseline collapse into one "Text is not drawn" entry.
        let draw_only = r#"<head><title>DrawOnly</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
ctx.font = "16px sans-serif";
ctx.textAlign = "center";
ctx.fillText("hi", 10, 20);
</script>"#;
        let report = inspect(draw_only);
        assert_eq!(report.findings.len(), 1, "{:?}", report.findings);
        assert_eq!(report.findings[0].code, "text");
        assert_eq!(report.findings[0].lines, vec![4, 5, 6]);
        assert_eq!(report.findings[0].message, "Text is not drawn (lines 4, 5 and 6).");

        // measureText / strokeText stop the script and still collapse into one "text" entry.
        let stopping = r#"<head><title>Stop</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
ctx.font = "16px sans-serif";
ctx.measureText("hi");
ctx.strokeText("hi", 0, 0);
</script>"#;
        let report = inspect(stopping);
        assert_eq!(report.findings.len(), 1, "{:?}", report.findings);
        assert_eq!(report.findings[0].code, "text");
        assert_eq!(report.findings[0].lines, vec![4, 5, 6]);
        assert!(
            report.findings[0].message.contains("Text is not drawn")
                && report.findings[0].message.contains("stops the script"),
            "{}",
            report.findings[0].message
        );
    }

    #[test]
    fn lint_ignores_image_smoothing_bom_and_window_inner_sizes() {
        let html = "\u{feff}<head><title>Quiet</title></head>\n<body><canvas id=\"c\" width=\"320\" height=\"200\"></canvas></body>\n<script>\nvar w = window.innerWidth;\nvar h = window.innerHeight;\nctx.imageSmoothingEnabled = false;\n</script>";
        let report = inspect(html);
        assert!(report.findings.is_empty(), "expected quiet file: {:?}", report.findings);
    }

    #[test]
    fn lint_distinguishes_ignored_settings_from_stopping_calls() {
        let html = format!(
            "<head><title>T</title></head>\n<body><canvas id=\"c\" width=\"320\" height=\"200\"></canvas></body>\n<script>\n{}\nctx.filter = \"blur(4px)\";\nctx.roundRect(0, 0, 10, 10, 2);\n</script>",
            (4..14).map(|i| format!("// line {i}")).collect::<Vec<_>>().join("\n")
        );
        let report = inspect(&html);
        assert_eq!(report.findings.len(), 2, "{:?}", report.findings);
        let filter = &report.findings[0];
        assert_eq!(filter.code, "ctx_filter");
        assert_eq!(filter.lines, vec![14]);
        assert!(filter.message.contains("rest still draws"), "{}", filter.message);
        let rr = &report.findings[1];
        assert_eq!(rr.code, "ctx_round_rect");
        assert_eq!(rr.lines, vec![15]);
        assert!(rr.message.contains("stops the script"), "{}", rr.message);
    }

    #[test]
    fn lint_does_not_flag_array_filter_method_call() {
        let html = r#"<head><title>T</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
var out = [1, 2, 3].filter(function(x) { return x > 1; });
</script>"#;
        let report = inspect(html);
        assert!(report.findings.is_empty(), "unexpected findings: {:?}", report.findings);
    }

    #[test]
    fn lint_flags_network_external_and_module_scripts() {
        let html = r#"<head><title>Net</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script src="https://example.com/lib.js"></script>
<script type="module">
fetch("https://example.com/data");
var x = new XMLHttpRequest();
var ws = new WebSocket("wss://example.com");
</script>"#;
        let report = inspect(html);
        let codes: Vec<&str> = report.findings.iter().map(|f| f.code).collect();
        assert_eq!(codes, vec!["external_script", "module_script", "fetch", "xml_http_request", "web_socket"]);
    }

    #[test]
    fn lint_ignores_matches_inside_comments_strings_and_plain_template_text() {
        let html = r#"<head><title>Clean</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
// fetch("https://example.com");
/* ctx.filter = "blur(4px)"; localStorage.getItem("k"); */
var a = "ctx.strokeText('x', 0, 0)";
var b = 'new WebSocket("wss://example.com")';
var c = `ctx.roundRect(0, 0, 10, 10, 2) and fetch("nope")`;
var re = /fetch\(|ctx\.fillText/;
</script>"#;
        assert!(inspect(html).findings.is_empty());
    }

    #[test]
    fn lint_flags_finding_inside_template_string_expression() {
        let html = "<head><title>Tpl</title></head>\n<body><canvas id=\"c\" width=\"320\" height=\"200\"></canvas></body>\n<script>\nvar s = `value=${\nfetch(\"https://example.com\")\n}`;\n</script>";
        let report = inspect(html);
        let f = report.findings.iter().find(|f| f.code == "fetch").expect("fetch inside ${...}");
        assert_eq!(f.lines, vec![5]);
    }

    #[test]
    fn lint_crlf_line_numbers_match_editor() {
        let html = "<head><title>CRLF</title></head>\r\n<body><canvas id=\"c\" width=\"320\" height=\"200\"></canvas></body>\r\n<script>\r\nvar a = 1;\r\nctx.fillText(\"hi\", 0, 0);\r\n</script>";
        let report = inspect(html);
        let f = report.findings.iter().find(|f| f.code == "text").expect("text");
        assert_eq!(f.lines, vec![5]);
    }

    #[test]
    fn lint_1mib_nested_comment_starts_finishes_linearly() {
        let mut html = String::with_capacity(MAX_SCAN_BYTES);
        html.push_str("<head><title>Huge</title></head><body><canvas id=\"c\" width=\"320\" height=\"200\"></canvas></body><script>");
        while html.len() + 3 <= MAX_SCAN_BYTES - 9 {
            html.push_str("/* ");
        }
        html.push_str("</script>");
        let started = std::time::Instant::now();
        let report = inspect(&html);
        assert!(started.elapsed().as_secs() < 2);
        assert!(report.findings.is_empty());
    }

    #[test]
    fn every_flagged_call_is_absent_from_the_runtime() {
        let mut checks = String::new();
        for name in TEXT_STOPPING_METHODS
            .iter()
            .chain(TEXT_STATE_PROPS.iter())
            .chain(TEXT_ASSIGN_PROPS.iter())
        {
            checks.push_str(&format!(
                "if (typeof ctx.{name} !== 'undefined') {{ throw new Error('ctx.{name} is defined'); }}\n"
            ));
        }
        for rule in UNSUPPORTED_CTX_PROPS.iter().chain(UNSUPPORTED_CTX_ASSIGN_PROPS.iter()) {
            checks.push_str(&format!(
                "if (typeof ctx.{name} !== 'undefined') {{ throw new Error('ctx.{name} is defined'); }}\n",
                name = rule.name
            ));
        }
        for rule in UNSUPPORTED_GLOBALS.iter().chain(UNSUPPORTED_CONSTRUCTORS.iter()) {
            checks.push_str(&format!(
                "if (typeof globalThis.{name} !== 'undefined') {{ throw new Error('globalThis.{name} is defined'); }}\n",
                name = rule.name
            ));
        }
        for rule in UNSUPPORTED_ENGINE_PROPS {
            checks.push_str(&format!(
                "if (typeof engine.{name} !== 'undefined') {{ throw new Error('engine.{name} is defined'); }}\n",
                name = rule.name
            ));
        }
        for name in TEXT_DRAW_NOOPS {
            checks.push_str(&format!(
                "if (typeof ctx.{name} !== 'function') {{ throw new Error('ctx.{name} missing'); }}\n"
            ));
        }
        checks.push_str("ctx.fillStyle = '#000000'; ctx.fillRect(0, 0, 320, 200);\n");
        checks.push_str("ctx.fillStyle = '#ffffff'; ctx.fillText('HELLO', 10, 100);\n");

        let html = format!(
            "<head><title>RuntimeCheck</title></head><body><canvas id=\"c\" width=\"320\" height=\"200\"></canvas></body><script>\nvar ctx = document.getElementById('c').getContext('2d');\n{checks}</script>"
        );
        let mut effect = crate::HtmlEffect::from_source("check", &html, &canvas_proto::Props::new())
            .expect("every flagged API should be absent from the runtime");
        use canvas_proto::Effect;
        effect.init(&canvas_proto::Props::new());
        let mut canvas = canvas_proto::Canvas::new(320, 200);
        effect.update(1.0 / 60.0, &mut canvas, &canvas_proto::Inputs::default());
        assert!(effect.errors().is_empty(), "errors: {:?}", effect.errors());
        assert!(
            canvas.pixels.iter().all(|p| *p == [0.0, 0.0, 0.0]),
            "fillText unexpectedly drew pixels"
        );
    }
}
