//! Static import scanner for HTML effects (#1182).
//!
//! One scanner used by `canvas-rgb effects check`, `POST /api/v1/effects/inspect`,
//! and the editor's import check panel. It reads untrusted text up to 1 MiB in linear
//! time with no backtracking regular expressions, skips comments/strings/regexes,
//! caps findings at [`MAX_FINDINGS`], and strips control, invisible, and right-to-left
//! characters from any file text it echoes via [`crate::one_line`].
//!
//! Every finding is a guess from reading, never a block. Only the two safe mechanical
//! fixes are proposed: stripping a UTF-8 BOM, and replacing `window.innerWidth` /
//! `window.innerHeight` with the numbers from a single static `<canvas width="W" height="H">`.

use crate::audio::{is_ident_part, is_ident_start, keyword_allows_regex};
use crate::parse::{find_sub, find_tag_end, memchr, parse_attrs, tag_name, CloseTags};
use std::collections::BTreeMap;

/// Maximum number of findings returned by [`inspect`]. Any more are counted in [`Report::omitted`].
pub const MAX_FINDINGS: usize = 50;
/// Maximum input bytes scanned (matches `EFFECT_IMPORT_MAX_BYTES`).
pub const MAX_SCAN_BYTES: usize = canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES;
/// Maximum snippet length when echoing a line from the file in a fix diff.
pub const MAX_FIX_LINE_CHARS: usize = 120;

/// How serious a finding is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    Fix,
}

/// One static finding pointing at a line (and optional column) in the original file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub severity: Severity,
    pub kind: Kind,
    pub code: &'static str,
    pub line: u32,
    pub column: Option<u32>,
    pub message: String,
    pub fixable: bool,
}

/// One safe line-by-line text fix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextFix {
    pub line: u32,
    pub label: String,
    pub before: String,
    pub after: String,
}

/// Result of running [`inspect`] on an effect file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Report {
    pub findings: Vec<Finding>,
    pub omitted: usize,
    pub fixes: Vec<TextFix>,
    pub fixed_html: Option<String>,
}

struct Rule {
    name: &'static str,
    code: &'static str,
    /// Plain-language sentence template ending with `(line {line}).`
    summary: &'static str,
}

/// Canvas 2D properties/methods that are missing (`undefined`) on the runtime's 2D context.
const UNSUPPORTED_CTX_PROPS: &[Rule] = &[
    Rule { name: "strokeText", code: "ctx_stroke_text", summary: "Outlined text is not drawn" },
    Rule { name: "measureText", code: "ctx_measure_text", summary: "Text size cannot be measured" },
    Rule { name: "textAlign", code: "ctx_text_align", summary: "Text alignment settings are ignored" },
    Rule { name: "textBaseline", code: "ctx_text_baseline", summary: "Text baseline settings are ignored" },
    Rule { name: "isPointInPath", code: "ctx_is_point_in_path", summary: "Checking whether a point is inside a shape is not supported" },
    Rule { name: "arcTo", code: "ctx_arc_to", summary: "Rounded corners drawn with arcTo are not supported" },
    Rule { name: "roundRect", code: "ctx_round_rect", summary: "Rounded rectangles drawn with roundRect are not supported" },
    Rule { name: "createPattern", code: "ctx_create_pattern", summary: "Repeating image patterns are not supported" },
    Rule { name: "imageSmoothingEnabled", code: "ctx_image_smoothing", summary: "Image smoothing settings are ignored" },
];

/// Canvas 2D properties that collide with common JS methods (such as `Array.prototype.filter`),
/// so they are flagged only on property assignment (`obj.filter = ...`).
const UNSUPPORTED_CTX_ASSIGN_PROPS: &[Rule] = &[
    Rule { name: "filter", code: "ctx_filter", summary: "Canvas filters (such as blur) are ignored" },
    Rule { name: "font", code: "ctx_font", summary: "Text font settings are ignored" },
];

/// Canvas 2D methods that exist on the context only as no-ops (draw nothing).
const UNSUPPORTED_CTX_NOOPS: &[Rule] = &[
    Rule { name: "fillText", code: "ctx_fill_text", summary: "Text is not drawn" },
];

/// Globals missing (`undefined`) from the runtime's global object.
const UNSUPPORTED_GLOBALS: &[Rule] = &[
    Rule { name: "fetch", code: "fetch", summary: "Network requests with fetch are not available" },
    Rule { name: "XMLHttpRequest", code: "xml_http_request", summary: "Network requests with XMLHttpRequest are not available" },
    Rule { name: "WebSocket", code: "web_socket", summary: "Live network connections (WebSocket) are not available" },
    Rule { name: "localStorage", code: "local_storage", summary: "Saved browser storage (localStorage) is not available" },
];

/// Properties missing (`undefined`) on `engine`.
const UNSUPPORTED_ENGINE_PROPS: &[Rule] = &[
    Rule { name: "zone", code: "engine_zone", summary: "Device zone controls (engine.zone) are not available" },
];

/// Constructors missing (`undefined`) on the runtime, flagged as `new <Name>`.
const UNSUPPORTED_CONSTRUCTORS: &[Rule] = &[
    Rule { name: "Meter", code: "meter", summary: "SignalRGB meters (Meter) are not available" },
];

/// Formats a slice of untrusted file text safely on one line, truncated to `max_chars`.
pub fn safe_snippet(text: &str, max_chars: usize) -> String {
    let cleaned = crate::one_line(text);
    let trimmed = cleaned.trim_end();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Scans an HTML effect file (at most [`MAX_SCAN_BYTES`]) and returns findings and safe opt-in fixes.
pub fn inspect(html: &str) -> Report {
    let html = cap_utf8(html, MAX_SCAN_BYTES);
    let mut report = Report::default();
    let has_bom = html.starts_with('\u{feff}');
    if has_bom {
        push_finding(
            &mut report,
            Finding {
                severity: Severity::Warning,
                kind: Kind::Fix,
                code: "utf8_bom",
                line: 1,
                column: Some(1),
                message: "Starts with a hidden byte-order mark (line 1).".to_string(),
                fixable: true,
            },
        );
    }

    let bytes = html.as_bytes();
    let close_tags = CloseTags::new(html);
    let mut scripts: Vec<(usize, usize, u32, u32)> = Vec::new();
    let mut canvases: Vec<Option<(u32, u32)>> = Vec::new();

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
        let lower = name.to_ascii_lowercase();
        match lower.as_str() {
            "canvas" => {
                let attrs = parse_attrs(raw);
                let w = attrs
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("width"))
                    .and_then(|(_, v)| parse_static_dim(v));
                let h = attrs
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("height"))
                    .and_then(|(_, v)| parse_static_dim(v));
                canvases.push(w.zip(h));
            }
            "script" => {
                let attrs = parse_attrs(raw);
                let has_src = attrs.iter().any(|(k, _)| k.eq_ignore_ascii_case("src"));
                let is_module = attrs
                    .iter()
                    .any(|(k, v)| k.eq_ignore_ascii_case("type") && v.trim().eq_ignore_ascii_case("module"));
                if has_src {
                    push_finding(
                        &mut report,
                        Finding {
                            severity: Severity::Warning,
                            kind: Kind::MissingApi,
                            code: "external_script",
                            line: tag_line,
                            column: Some(tag_col),
                            message: format!("Scripts loaded from outside this file are skipped (line {tag_line})."),
                            fixable: false,
                        },
                    );
                } else if is_module {
                    push_finding(
                        &mut report,
                        Finding {
                            severity: Severity::Warning,
                            kind: Kind::MissingApi,
                            code: "module_script",
                            line: tag_line,
                            column: Some(tag_col),
                            message: format!("Module scripts run as ordinary scripts, so import and export do not work (line {tag_line})."),
                            fixable: false,
                        },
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
            _ => {}
        }
    }

    let single_canvas = if canvases.len() == 1 { canvases[0] } else { None };
    let mut edits: Vec<Edit> = Vec::new();
    for (start, end, line, col) in scripts {
        scan_script(
            &html[start..end],
            start,
            line,
            col,
            single_canvas,
            &mut report,
            &mut edits,
        );
    }

    if has_bom || !edits.is_empty() {
        build_fixes(html, has_bom, &edits, &mut report);
    }

    report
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

fn parse_static_dim(value: &str) -> Option<u32> {
    let trimmed = value.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: u32 = trimmed.parse().ok()?;
    (1..=crate::MAX_CANVAS_EDGE).contains(&n).then_some(n)
}

fn push_finding(report: &mut Report, finding: Finding) {
    if report.findings.len() < MAX_FINDINGS {
        report.findings.push(finding);
    } else {
        report.omitted += 1;
    }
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

#[derive(Clone, Copy)]
struct Edit {
    start: usize,
    end: usize,
    line: u32,
    replacement: u32,
    is_width: bool,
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
fn scan_script(
    src: &str,
    base_offset: usize,
    start_line: u32,
    start_col: u32,
    single_canvas: Option<(u32, u32)>,
    report: &mut Report,
    edits: &mut Vec<Edit>,
) {
    let bytes = src.as_bytes();
    let mut i = 0usize;
    let mut line = start_line;
    let mut col = start_col;
    let mut chain = Chain::None;
    let mut chain_start = 0usize;
    let mut chain_line = start_line;
    let mut chain_col = start_col;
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
                    push_finding(
                        report,
                        Finding {
                            severity: Severity::Warning,
                            kind: Kind::MissingApi,
                            code: rule.code,
                            line: word_line,
                            column: Some(word_col),
                            message: format!("{} (line {word_line}).", rule.summary),
                            fixable: false,
                        },
                    );
                }
            } else if chain == Chain::WindowDot && (word == "innerWidth" || word == "innerHeight") {
                if let Some((w, h)) = single_canvas {
                    let is_width = word == "innerWidth";
                    let replacement = if is_width { w } else { h };
                    let code = if is_width { "window_inner_width" } else { "window_inner_height" };
                    let label = if is_width { "width" } else { "height" };
                    push_finding(
                        report,
                        Finding {
                            severity: Severity::Warning,
                            kind: Kind::Fix,
                            code,
                            line: chain_line,
                            column: Some(chain_col),
                            message: format!(
                                "Uses window.{word}; this file's canvas is {replacement} {label} (line {chain_line})."
                            ),
                            fixable: true,
                        },
                    );
                    edits.push(Edit {
                        start: base_offset + chain_start,
                        end: base_offset + end,
                        line: chain_line,
                        replacement,
                        is_width,
                    });
                }
            } else if chain == Chain::EngineDot {
                if let Some(rule) = UNSUPPORTED_ENGINE_PROPS.iter().find(|r| r.name == word) {
                    push_finding(
                        report,
                        Finding {
                            severity: Severity::Warning,
                            kind: Kind::MissingApi,
                            code: rule.code,
                            line: word_line,
                            column: Some(word_col),
                            message: format!("{} (line {word_line}).", rule.summary),
                            fixable: false,
                        },
                    );
                }
            } else if after_dot {
                if let Some(rule) = UNSUPPORTED_CTX_PROPS
                    .iter()
                    .chain(UNSUPPORTED_CTX_NOOPS.iter())
                    .find(|r| r.name == word)
                {
                    push_finding(
                        report,
                        Finding {
                            severity: Severity::Warning,
                            kind: Kind::MissingApi,
                            code: rule.code,
                            line: word_line,
                            column: Some(word_col),
                            message: format!("{} (line {word_line}).", rule.summary),
                            fixable: false,
                        },
                    );
                } else if let Some(rule) = UNSUPPORTED_CTX_ASSIGN_PROPS.iter().find(|r| r.name == word) {
                    if is_assignment_after(bytes, end) {
                        push_finding(
                            report,
                            Finding {
                                severity: Severity::Warning,
                                kind: Kind::MissingApi,
                                code: rule.code,
                                line: word_line,
                                column: Some(word_col),
                                message: format!("{} (line {word_line}).", rule.summary),
                                fixable: false,
                            },
                        );
                    }
                } else if chain == Chain::GlobalDot || chain == Chain::WindowDot {
                    if let Some(rule) = UNSUPPORTED_GLOBALS.iter().find(|r| r.name == word) {
                        push_finding(
                            report,
                            Finding {
                                severity: Severity::Warning,
                                kind: Kind::MissingApi,
                                code: rule.code,
                                line: word_line,
                                column: Some(word_col),
                                message: format!("{} (line {word_line}).", rule.summary),
                                fixable: false,
                            },
                        );
                    }
                }
            } else if let Some(rule) = UNSUPPORTED_GLOBALS.iter().find(|r| r.name == word) {
                push_finding(
                    report,
                    Finding {
                        severity: Severity::Warning,
                        kind: Kind::MissingApi,
                        code: rule.code,
                        line: word_line,
                        column: Some(word_col),
                        message: format!("{} (line {word_line}).", rule.summary),
                        fixable: false,
                    },
                );
            }

            chain = if word == "window" && !after_dot {
                chain_start = word_start;
                chain_line = word_line;
                chain_col = word_col;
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

/// Builds `fixed_html` (preserving every untouched byte, comment, and line ending)
/// and scrubbed line-by-line [`TextFix`] entries.
fn build_fixes(html: &str, has_bom: bool, edits: &[Edit], report: &mut Report) {
    let base_start = if has_bom { '\u{feff}'.len_utf8() } else { 0 };
    let mut fixed = String::with_capacity(html.len());
    let mut pos = base_start;
    for edit in edits {
        if edit.start >= pos && edit.end <= html.len() {
            fixed.push_str(&html[pos..edit.start]);
            fixed.push_str(&edit.replacement.to_string());
            pos = edit.end;
        }
    }
    fixed.push_str(&html[pos..]);

    // Line-by-line diff entries.
    if has_bom {
        let after_bom = &html[base_start..];
        let first_line_end = after_bom
            .find(['\r', '\n'])
            .unwrap_or(after_bom.len());
        let first = safe_snippet(&after_bom[..first_line_end], MAX_FIX_LINE_CHARS);
        report.fixes.push(TextFix {
            line: 1,
            label: "Remove hidden start-of-file mark".to_string(),
            before: format!("[BOM]{first}"),
            after: first,
        });
    }

    let mut by_line: BTreeMap<u32, Vec<&Edit>> = BTreeMap::new();
    for edit in edits {
        by_line.entry(edit.line).or_default().push(edit);
    }
    if !by_line.is_empty() {
        let spans = line_byte_spans(html);
        for (line_num, line_edits) in by_line {
            let Some(&(line_start, line_end)) = spans.get(line_num.saturating_sub(1) as usize) else {
                continue;
            };
            let orig_line = &html[line_start..line_end];
            let mut after_line = String::with_capacity(orig_line.len());
            let mut lp = line_start;
            for edit in &line_edits {
                if edit.start >= lp && edit.end <= line_end {
                    after_line.push_str(&html[lp..edit.start]);
                    after_line.push_str(&edit.replacement.to_string());
                    lp = edit.end;
                }
            }
            after_line.push_str(&html[lp..line_end]);
            let has_w = line_edits.iter().any(|e| e.is_width);
            let has_h = line_edits.iter().any(|e| !e.is_width);
            let label = match (has_w, has_h) {
                (true, true) => "Use the canvas width and height".to_string(),
                (true, false) => format!(
                    "Use the canvas width ({})",
                    line_edits.iter().find(|e| e.is_width).unwrap().replacement
                ),
                (false, true) => format!(
                    "Use the canvas height ({})",
                    line_edits.iter().find(|e| !e.is_width).unwrap().replacement
                ),
                (false, false) => "Use the canvas size".to_string(),
            };
            let before = orig_line.strip_prefix('\u{feff}').unwrap_or(orig_line);
            let after = after_line.strip_prefix('\u{feff}').unwrap_or(&after_line);
            report.fixes.push(TextFix {
                line: line_num,
                label,
                before: safe_snippet(before, MAX_FIX_LINE_CHARS),
                after: safe_snippet(after, MAX_FIX_LINE_CHARS),
            });
        }
    }

    report.fixed_html = Some(fixed);
}

fn line_byte_spans(html: &str) -> Vec<(usize, usize)> {
    let bytes = html.as_bytes();
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\r' {
            out.push((start, i));
            i += if i + 1 < bytes.len() && bytes[i + 1] == b'\n' { 2 } else { 1 };
            start = i;
        } else if bytes[i] == b'\n' {
            out.push((start, i));
            i += 1;
            start = i;
        } else {
            i += 1;
        }
    }
    out.push((start, bytes.len()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lint_flags_silent_ctx_filter_and_font_with_line() {
        let html = format!(
            "<head><title>T</title></head>\n<body><canvas id=\"c\" width=\"320\" height=\"200\"></canvas></body>\n<script>\n{}\nctx.filter = \"blur(4px)\";\nctx.font = \"16px sans-serif\";\n</script>",
            (4..14).map(|i| format!("// line {i}")).collect::<Vec<_>>().join("\n")
        );
        let report = inspect(&html);
        let filter = report
            .findings
            .iter()
            .find(|f| f.code == "ctx_filter")
            .expect("should flag ctx.filter");
        assert_eq!(filter.line, 14, "filter finding should be on line 14: {filter:?}");
        assert!(filter.message.contains("line 14"), "{}", filter.message);
        let font = report
            .findings
            .iter()
            .find(|f| f.code == "ctx_font")
            .expect("should flag ctx.font");
        assert_eq!(font.line, 15, "font finding should be on line 15: {font:?}");
        assert!(font.message.contains("line 15"), "{}", font.message);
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
    fn lint_flags_network_and_external_script() {
        let html = r#"<head><title>Net</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script src="https://example.com/lib.js"></script>
<script>
fetch("https://example.com/data");
var x = new XMLHttpRequest();
var ws = new WebSocket("wss://example.com");
</script>"#;
        let report = inspect(html);
        let ext = report.findings.iter().find(|f| f.code == "external_script").expect("external script");
        assert_eq!(ext.line, 3);
        let fetch = report.findings.iter().find(|f| f.code == "fetch").expect("fetch");
        assert_eq!(fetch.line, 5);
        let xhr = report.findings.iter().find(|f| f.code == "xml_http_request").expect("xhr");
        assert_eq!(xhr.line, 6);
        let ws = report.findings.iter().find(|f| f.code == "web_socket").expect("ws");
        assert_eq!(ws.line, 7);
    }

    #[test]
    fn lint_flags_module_script() {
        let html = r#"<head><title>Mod</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script type="module">
import x from "./other.js";
</script>"#;
        let report = inspect(html);
        let m = report.findings.iter().find(|f| f.code == "module_script").expect("module script");
        assert_eq!(m.line, 3);
    }

    #[test]
    fn lint_proposes_window_inner_width_fix_without_touching_license() {
        let license = "<!--\n  Copyright (c) 2026 Example Author\n  SPDX-License-Identifier: MIT\n-->\n";
        let html = format!(
            "{license}<head><title>Size</title></head>\n<body><canvas id=\"c\" width=\"320\" height=\"200\"></canvas></body>\n<script>\nvar w = window.innerWidth;\nvar h = window.innerHeight;\n</script>"
        );
        let report = inspect(&html);
        assert!(report.fixes.iter().any(|f| f.line == 8 && f.before.contains("window.innerWidth") && f.after.contains("320")));
        assert!(report.fixes.iter().any(|f| f.line == 9 && f.before.contains("window.innerHeight") && f.after.contains("200")));
        let fixed = report.fixed_html.expect("fixed_html should be present");
        assert!(fixed.starts_with(license), "license header must be untouched byte-for-byte");
        assert!(fixed.contains("var w = 320;"));
        assert!(fixed.contains("var h = 200;"));
    }

    #[test]
    fn lint_skips_window_inner_width_fix_when_two_canvases() {
        let html = r#"<head><title>Two</title></head>
<body>
<canvas id="a" width="320" height="200"></canvas>
<canvas id="b" width="100" height="100"></canvas>
</body>
<script>
var w = window.innerWidth;
</script>"#;
        let report = inspect(html);
        assert!(report.fixes.is_empty(), "must not guess size with two canvases: {:?}", report.fixes);
        assert!(report.fixed_html.is_none());
    }

    #[test]
    fn lint_proposes_bom_fix_preserving_line_numbers() {
        let html = "\u{feff}<head><title>B</title></head>\n<body><canvas id=\"c\" width=\"320\" height=\"200\"></canvas></body>\n<script>\nctx.fillText(\"hi\", 1, 2);\n</script>";
        let report = inspect(html);
        assert!(report.fixes.iter().any(|f| f.line == 1));
        let fixed = report.fixed_html.expect("fixed_html strips BOM");
        assert!(!fixed.starts_with('\u{feff}'));
        assert!(fixed.starts_with("<head>"));
        let text = report.findings.iter().find(|f| f.code == "ctx_fill_text").expect("fillText");
        assert_eq!(text.line, 4);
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
        let report = inspect(html);
        assert!(report.findings.is_empty(), "expected no findings: {:?}", report.findings);
    }

    #[test]
    fn lint_flags_finding_inside_template_string_expression() {
        let html = "<head><title>Tpl</title></head>\n<body><canvas id=\"c\" width=\"320\" height=\"200\"></canvas></body>\n<script>\nvar s = `value=${\nfetch(\"https://example.com\")\n}`;\n</script>";
        let report = inspect(html);
        let f = report.findings.iter().find(|f| f.code == "fetch").expect("fetch inside ${...}");
        assert_eq!(f.line, 5, "should report line 5: {f:?}");
    }

    #[test]
    fn lint_crlf_line_numbers_match_editor() {
        let html = "<head><title>CRLF</title></head>\r\n<body><canvas id=\"c\" width=\"320\" height=\"200\"></canvas></body>\r\n<script>\r\nvar a = 1;\r\nctx.fillText(\"hi\", 0, 0);\r\n</script>";
        let report = inspect(html);
        let f = report.findings.iter().find(|f| f.code == "ctx_fill_text").expect("fillText");
        assert_eq!(f.line, 5, "CRLF must count as one line break: {f:?}");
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
        let elapsed = started.elapsed();
        assert!(elapsed.as_secs() < 2, "took too long on 1 MiB nested comments: {elapsed:?}");
        assert!(report.findings.is_empty(), "unclosed comment should not produce findings");
    }

    #[test]
    fn lint_caps_findings_at_50_and_counts_omitted() {
        let mut body = String::new();
        for _ in 0..65 {
            body.push_str("localStorage.getItem(\"x\");\n");
        }
        let html = format!("<head><title>Many</title></head>\n<body><canvas id=\"c\" width=\"320\" height=\"200\"></canvas></body>\n<script>\n{body}</script>");
        let report = inspect(&html);
        assert_eq!(report.findings.len(), MAX_FINDINGS);
        assert_eq!(report.omitted, 15);
    }

    #[test]
    fn lint_scrubs_control_invisible_and_rtl_chars_from_fix_diff() {
        let html = "<head><title>Bidi</title></head>\n<body><canvas id=\"c\" width=\"320\" height=\"200\"></canvas></body>\n<script>\nvar x = window.innerWidth; // \u{202e}evil\u{0007}\n</script>";
        let report = inspect(html);
        let fix = report.fixes.iter().find(|f| f.line == 4).expect("fix for line 4");
        assert!(!fix.before.contains('\u{202e}'), "RTL override leaked: {:?}", fix.before);
        assert!(!fix.before.contains('\u{0007}'), "control char leaked: {:?}", fix.before);
        assert!(!fix.after.contains('\u{202e}'), "RTL override leaked: {:?}", fix.after);
    }

    #[test]
    fn every_flagged_call_is_absent_from_the_runtime() {
        let mut checks = String::new();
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
        // Verify no-ops draw nothing.
        for rule in UNSUPPORTED_CTX_NOOPS {
            checks.push_str(&format!(
                "if (typeof ctx.{name} !== 'function') {{ throw new Error('ctx.{name} missing'); }}\n",
                name = rule.name
            ));
        }
        checks.push_str("ctx.fillStyle = '#000000'; ctx.fillRect(0, 0, 320, 200);\n");
        checks.push_str("ctx.fillStyle = '#ffffff'; ctx.fillText('HELLO', 10, 100);\n");

        let html = format!(
            "<head><title>RuntimeCheck</title></head><body><canvas id=\"c\" width=\"320\" height=\"200\"></canvas></body><script>\nvar ctx = document.getElementById('c').getContext('2d');\n{checks}</script>"
        );
        let mut effect = crate::HtmlEffect::from_source("check", &html, &canvas_proto::Props::new())
            .expect("every flagged API should be absent from the runtime");
        effect.init(&canvas_proto::Props::new());
        let mut canvas = canvas_proto::Canvas::new(320, 200);
        use canvas_proto::Effect;
        effect.update(1.0 / 60.0, &mut canvas, &canvas_proto::Inputs::default());
        assert!(effect.errors().is_empty(), "errors: {:?}", effect.errors());
        assert!(
            canvas.pixels.iter().all(|p| *p == [0.0, 0.0, 0.0]),
            "fillText unexpectedly drew pixels"
        );
    }
}
