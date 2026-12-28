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
use std::collections::{BTreeMap, BTreeSet, HashSet};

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
/// draws text (`fillText`/`strokeText`) or calls `measureText`.
const TEXT_DRAW_NOOPS: &[&str] = &["fillText"];
const TEXT_MISSING_METHODS: &[&str] = &["strokeText", "measureText"];
const TEXT_STATE_PROPS: &[&str] = &["textAlign", "textBaseline"];
const TEXT_ASSIGN_PROPS: &[&str] = &["font"];

/// Canvas 2D methods that are missing (`undefined`) on the runtime's 2D context and are called.
const UNSUPPORTED_CTX_PROPS: &[Rule] = &[
    Rule {
        name: "isPointInPath",
        code: "ctx_is_point_in_path",
        summary: "isPointInPath is not available",
    },
    Rule {
        name: "arcTo",
        code: "ctx_arc_to",
        summary: "arcTo is not available",
    },
    Rule {
        name: "roundRect",
        code: "ctx_round_rect",
        summary: "roundRect is not available",
    },
    Rule {
        name: "createPattern",
        code: "ctx_create_pattern",
        summary: "Repeating image patterns (createPattern) are not available",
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
        summary: "Network requests (fetch) are not available",
    },
    Rule {
        name: "XMLHttpRequest",
        code: "xml_http_request",
        summary: "Network requests (XMLHttpRequest) are not available",
    },
    Rule {
        name: "WebSocket",
        code: "web_socket",
        summary: "Live network connections (WebSocket) are not available",
    },
    Rule {
        name: "localStorage",
        code: "local_storage",
        summary: "Saved browser storage (localStorage) is not available",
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
    summary: "SignalRGB meters (Meter) are not available",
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
    text_missing: BTreeSet<&'static str>,
}

impl Accumulator {
    fn record(&mut self, code: &'static str, summary: &'static str, line: u32, col: u32) {
        self.groups.entry(code).or_default().record(summary, line, col);
    }

    /// A line that draws text, or calls the missing text method named.
    fn record_text(&mut self, line: u32, col: u32, missing: Option<&'static str>) {
        self.record_text_setting(line, col);
        self.text_drawn = true;
        self.text_missing.extend(missing);
    }

    /// A line that only matters when text is drawn.
    fn record_text_setting(&mut self, line: u32, col: u32) {
        if self.text_lines.insert(line) && self.text_first_col.is_none() {
            self.text_first_col = Some(col);
        }
    }

    fn finish(mut self) -> Report {
        if self.text_drawn {
            let missing: Vec<&str> = self.text_missing.iter().copied().collect();
            let summary = match missing.as_slice() {
                [] => "Text is not drawn",
                ["measureText"] => "Text is not drawn, and measureText is not available",
                ["strokeText"] => "Text is not drawn, and strokeText is not available",
                _ => "Text is not drawn, and measureText and strokeText are not available",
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

    let mut toks = Vec::new();
    for (start, end, line, col) in scripts {
        lex(&html[start..end], line, col, &mut toks);
        toks.push(Tok { kind: TokKind::Punct, text: ";", line, col });
    }
    judge(&toks, &mut acc);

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

/// One word or sign of a script, with where it stands in the file.
#[derive(Clone, Copy)]
struct Tok<'a> {
    kind: TokKind,
    text: &'a str,
    line: u32,
    col: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TokKind {
    Ident,
    Punct,
    /// A quoted string or a piece of a template literal; `text` is what is between the quotes.
    Str,
    /// A number or a regular expression.
    Other,
}

/// The signs longer than one byte that the reading needs to tell apart, longest first.
const LONG_PUNCT: &[&str] = &[
    "===", "!==", "=>", "==", "!=", "<=", ">=", "&&", "||", "??", "?.", "+=", "-=", "*=", "/=", "%=", "&=",
    "|=", "^=", "++", "--",
];

/// Splits one inline `<script>` body into words and signs in one linear pass, leaving out comments.
/// A template literal's `${...}` reads as a pair of parentheses.
fn lex<'a>(src: &'a str, start_line: u32, start_col: u32, out: &mut Vec<Tok<'a>>) {
    let bytes = src.as_bytes();
    let mut at = Cursor { at: 0, line: start_line, col: start_col };
    let mut i = 0usize;
    let mut regex_allowed = true;
    // For each open `(`, whether it holds the condition of `if`, `while`, `for` or `with`.
    let mut parens: Vec<bool> = Vec::new();
    // For each open template expression, the braces open inside it.
    let mut templates: Vec<usize> = Vec::new();

    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            while i < bytes.len() && bytes[i] != b'\n' && bytes[i] != b'\r' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i = find_sub(bytes, b"*/", i + 2).map_or(bytes.len(), |end| end + 2);
            continue;
        }
        at.advance_to(src, i);
        let (line, col) = (at.line, at.col);
        let mut push = |kind: TokKind, text: &'a str| out.push(Tok { kind, text, line, col });

        if b == b'/' && regex_allowed {
            i = skip_regex_here(bytes, i + 1);
            push(TokKind::Other, "/");
            regex_allowed = false;
        } else if b == b'\'' || b == b'"' {
            let end = skip_quoted_here(bytes, i + 1, b);
            let inner_end = if end > i + 1 && bytes[end - 1] == b { end - 1 } else { end };
            push(TokKind::Str, src.get(i + 1..inner_end).unwrap_or(""));
            i = end;
            regex_allowed = false;
        } else if b == b'`' || (b == b'}' && templates.last() == Some(&0)) {
            if b == b'}' {
                templates.pop();
                push(TokKind::Punct, ")");
            }
            let (next, entered) = skip_template_here(bytes, i + 1);
            push(TokKind::Str, "`");
            if entered {
                templates.push(0);
                push(TokKind::Punct, "(");
            }
            i = next;
            regex_allowed = entered;
        } else if is_ident_start(b) {
            let mut end = i + 1;
            while end < bytes.len() && is_ident_part(bytes[end]) {
                end += 1;
            }
            let word = &src[i..end];
            push(TokKind::Ident, word);
            i = end;
            regex_allowed = keyword_allows_regex(word);
        } else if b.is_ascii_digit() || (b == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)) {
            let mut end = i + 1;
            while end < bytes.len()
                && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_' || bytes[end] == b'.')
            {
                end += 1;
            }
            push(TokKind::Other, "0");
            i = end;
            regex_allowed = false;
        } else {
            // `a?.5:b` is a condition and a number, not an optional chain.
            let long = LONG_PUNCT.iter().copied().find(|p| {
                bytes[i..].starts_with(p.as_bytes())
                    && !(*p == "?." && bytes.get(i + 2).is_some_and(u8::is_ascii_digit))
            });
            let len = long.map_or(1, str::len);
            let text = src.get(i..i + len).unwrap_or("");
            match text {
                "(" => {
                    let cond = out.last().is_some_and(|t| matches!(t.text, "if" | "while" | "for" | "with"));
                    parens.push(cond);
                    regex_allowed = true;
                }
                ")" => regex_allowed = parens.pop().unwrap_or(false),
                "]" => regex_allowed = false,
                "{" => {
                    if let Some(depth) = templates.last_mut() {
                        *depth += 1;
                    }
                    regex_allowed = true;
                }
                "}" => {
                    if let Some(depth) = templates.last_mut() {
                        *depth = depth.saturating_sub(1);
                    }
                    regex_allowed = true;
                }
                "++" | "--" => {}
                _ => regex_allowed = true,
            }
            out.push(Tok { kind: TokKind::Punct, text, line, col });
            i += len.max(1);
        }
    }
}

/// What the file says about its own names. All of it is judged for the whole file: reading cannot
/// follow which line runs first, so one guard or one definition anywhere keeps the name quiet.
#[derive(Default)]
struct Names<'a> {
    /// Declared, defined or assigned by the file: variables, functions, parameters and patterns,
    /// object keys, methods.
    own: HashSet<&'a str>,
    /// Looked for before use: `typeof`, a condition, `?.`, `&&`, `'name' in`.
    guarded: HashSet<&'a str>,
    /// Variables holding what `getContext` gave.
    contexts: HashSet<&'a str>,
    /// Variables also holding an object, a list or a `new` thing of the file's own.
    objects: HashSet<&'a str>,
    /// Per token: inside the block of a `try`.
    in_try: Vec<bool>,
    /// Per token: the opening bracket of a closing one.
    open_of: Vec<usize>,
}

/// One open bracket.
#[derive(Clone, Copy, Default)]
struct Open {
    is_try: bool,
    is_condition: bool,
    /// A `var` list is open in it.
    var_list: bool,
    /// The names in it are bound by it: parameters or a pattern.
    binds: bool,
}

fn is_keyword(word: &str) -> bool {
    matches!(word, "if" | "while" | "for" | "switch" | "catch" | "function" | "return" | "typeof" | "with")
}

/// The index of the closing bracket of each opening one.
fn matches_of(toks: &[Tok<'_>]) -> Vec<usize> {
    let mut close = vec![usize::MAX; toks.len()];
    let mut open: Vec<usize> = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        if t.kind != TokKind::Punct {
            continue;
        }
        match t.text {
            "(" | "[" | "{" => open.push(i),
            ")" | "]" | "}" => {
                if let Some(from) = open.pop() {
                    close[from] = i;
                }
            }
            _ => {}
        }
    }
    close
}

fn punct_at<'a>(toks: &[Tok<'a>], i: usize) -> &'a str {
    match toks.get(i) {
        Some(t) if t.kind == TokKind::Punct => t.text,
        _ => "",
    }
}

fn word_at<'a>(toks: &[Tok<'a>], i: usize) -> Option<&'a str> {
    match toks.get(i) {
        Some(t) if t.kind == TokKind::Ident => Some(t.text),
        _ => None,
    }
}

/// The most links of a chain in front of a `getContext` that are followed.
const MAX_CHAIN_LINKS: usize = 32;

/// The variable that is given what the `getContext` at `i` returns, with the index of its `=` or
/// `:`. `canvas.getContext('2d').createLinearGradient()` gives no context to its variable.
fn context_holder<'a>(toks: &[Tok<'a>], close: &[usize], open_of: &[usize], i: usize) -> Option<(&'a str, usize)> {
    let end = *close.get(i + 1)?;
    if punct_at(toks, i + 1) != "(" || end == usize::MAX || matches!(punct_at(toks, end + 1), "." | "?." | "[") {
        return None;
    }
    // Back over the chain in front: `a.b('x').getContext`, `canvas && canvas.getContext`. A longer
    // chain than any effect has gives no holder, so a file of one long chain stays quick to read.
    let mut at = i;
    let mut links = 0;
    loop {
        links += 1;
        if links > MAX_CHAIN_LINKS {
            return None;
        }
        let before = at.checked_sub(1)?;
        match punct_at(toks, before) {
            "." | "?." => {
                at = before.checked_sub(1)?;
                if punct_at(toks, at) == ")" {
                    at = open_of[at].checked_sub(1)?;
                }
                word_at(toks, at)?;
            }
            "&&" => {
                at = before.checked_sub(1)?;
                word_at(toks, at)?;
            }
            _ => break,
        }
    }
    // `new OffscreenCanvas(1, 1).getContext('2d')`.
    if at.checked_sub(1).and_then(|p| word_at(toks, p)) == Some("new") {
        at -= 1;
    }
    let sign = at.checked_sub(1)?;
    let holder = sign.checked_sub(1)?;
    let name = word_at(toks, holder)?;
    let held = match punct_at(toks, sign) {
        "=" => true,
        // A key of an object literal, and not the `:` of a condition.
        ":" => holder.checked_sub(1).is_some_and(|p| matches!(punct_at(toks, p), "{" | ",")),
        _ => false,
    };
    held.then_some((name, sign))
}

fn names_of<'a>(toks: &[Tok<'a>]) -> Names<'a> {
    let close = matches_of(toks);
    let punct = |i: usize| punct_at(toks, i);
    let word = |i: usize| word_at(toks, i);
    let before = |i: usize| i.checked_sub(1).map_or("", |p| toks[p].text);

    let mut open_of = vec![0; toks.len()];
    for (from, &to) in close.iter().enumerate() {
        if to != usize::MAX {
            open_of[to] = from;
        }
    }
    let mut names = Names { in_try: vec![false; toks.len()], ..Default::default() };
    let mut open: Vec<Open> = Vec::new();
    let mut tries = 0usize;
    let mut conditions = 0usize;
    let mut top_var = false;
    // Every `name = {`, `[` or `new`, and every `=` that gives a variable a context.
    let mut made: Vec<(&str, usize)> = Vec::new();
    let mut context_signs: HashSet<usize> = HashSet::new();

    for i in 0..toks.len() {
        names.in_try[i] = tries > 0;
        let t = toks[i];
        match t.kind {
            TokKind::Punct => match t.text {
                "(" | "[" | "{" => {
                    let end = close[i];
                    let previous = before(i);
                    let binds = if t.text == "(" {
                        // The parameters of a function, a method, an arrow or a `catch`.
                        end != usize::MAX
                            && !matches!(previous, "if" | "while" | "for" | "switch" | "with")
                            && matches!(punct(end + 1), "{" | "=>")
                    } else {
                        // A pattern inside another, after `var`, or assigned to; `a[i] = 1` is none.
                        let nested = open.last().is_some_and(|o| o.binds)
                            && matches!(previous, "(" | "," | "[" | "{" | ":" | ".");
                        let indexes = t.text == "["
                            && i.checked_sub(1).is_some_and(|p| word(p).is_some() || matches!(punct(p), ")" | "]"));
                        nested
                            || matches!(previous, "var" | "let" | "const")
                            || (!indexes && end != usize::MAX && punct(end + 1) == "=")
                    };
                    let is_try = t.text == "{" && previous == "try";
                    let is_condition = t.text == "(" && matches!(previous, "if" | "while");
                    tries += usize::from(is_try);
                    conditions += usize::from(is_condition);
                    open.push(Open { is_try, is_condition, var_list: false, binds });
                }
                ")" | "]" | "}" => {
                    if let Some(done) = open.pop() {
                        tries -= usize::from(done.is_try);
                        conditions -= usize::from(done.is_condition);
                    }
                }
                ";" => match open.last_mut() {
                    Some(last) => last.var_list = false,
                    None => top_var = false,
                },
                "," => {
                    let listing = open.last().map_or(top_var, |last| last.var_list);
                    if listing && matches!(punct(i + 2), "=" | "," | ";") {
                        if let Some(name) = word(i + 1) {
                            names.own.insert(name);
                        }
                    }
                }
                _ => {}
            },
            TokKind::Str => {
                if word(i + 1) == Some("in") {
                    names.guarded.insert(t.text);
                }
            }
            TokKind::Ident => {
                let name = t.text;
                if matches!(name, "var" | "let" | "const") {
                    match open.last_mut() {
                        Some(last) => last.var_list = true,
                        None => top_var = true,
                    }
                }
                if name == "typeof" {
                    let mut at = i + 1;
                    while punct(at) == "(" {
                        at += 1;
                    }
                    while matches!(punct(at + 1), "." | "?.") && word(at + 2).is_some() {
                        at += 2;
                    }
                    if let Some(looked_for) = word(at) {
                        names.guarded.insert(looked_for);
                    }
                }
                let next = punct(i + 1);
                let member = matches!(before(i), "." | "?.");
                if matches!(before(i), "var" | "let" | "const" | "function" | "class") {
                    names.own.insert(name);
                }
                // A name a parameter list or a pattern binds, `...rest` included.
                let rest = i >= 3 && (1..=3).all(|back| punct(i - back) == ".");
                if open.last().is_some_and(|o| o.binds)
                    && next != ":"
                    && (rest || matches!(before(i), "(" | "," | "[" | "{" | ":"))
                {
                    names.own.insert(name);
                }
                // `name: value` in an object, `name => ...`, `name(...) {` and `name = value`.
                if (next == ":" && matches!(before(i), "{" | ","))
                    || next == "=>"
                    || (next == "="
                        && !matches!(name, "filter" | "font" | "textAlign" | "textBaseline"))
                    || (next == "("
                        && !member
                        && !is_keyword(name)
                        && close[i + 1] != usize::MAX
                        && punct(close[i + 1] + 1) == "{")
                {
                    names.own.insert(name);
                }
                if matches!(next, "?." | "&&" | "||" | "??" | "?")
                    || (conditions > 0 && !matches!(next, "(" | "." | "[" | "="))
                {
                    names.guarded.insert(name);
                }
                if next == "=" && (matches!(punct(i + 2), "{" | "[") || word(i + 2) == Some("new")) {
                    made.push((name, i + 1));
                }
                if name == "getContext" {
                    if let Some((holder, sign)) = context_holder(toks, &close, &open_of, i) {
                        names.contexts.insert(holder);
                        context_signs.insert(sign);
                    }
                }
            }
            TokKind::Other => {}
        }
    }
    names.objects =
        made.into_iter().filter(|(_, sign)| !context_signs.contains(sign)).map(|(name, _)| name).collect();
    names.open_of = open_of;
    names
}

/// Whether what stands at `at`, in front of a `.`, is known to be a canvas context: a variable
/// given one, or the `getContext(...)` call itself.
fn is_context(toks: &[Tok<'_>], names: &Names<'_>, at: usize) -> bool {
    match toks.get(at) {
        Some(t) if t.kind == TokKind::Ident => {
            names.contexts.contains(t.text) && !names.objects.contains(t.text)
        }
        Some(t) if t.text == ")" => {
            names.open_of[at].checked_sub(1).and_then(|p| word_at(toks, p)) == Some("getContext")
        }
        _ => false,
    }
}

/// Records what the words of all the scripts say the person loses.
fn judge(toks: &[Tok<'_>], acc: &mut Accumulator) {
    let names = names_of(toks);
    let text_of = |i: usize| toks.get(i).map_or("", |t| t.text);

    for (i, t) in toks.iter().enumerate() {
        if t.kind != TokKind::Ident {
            continue;
        }
        let name = t.text;
        let before = i.checked_sub(1).map_or("", text_of);
        let receiver = i.checked_sub(2).map_or("", text_of);
        let next = text_of(i + 1);
        let member = matches!(before, "." | "?.");
        // `?.` asks first, and a name of the file's own is not the missing one.
        if before == "?." || names.own.contains(name) {
            continue;
        }
        // A canvas call is only said of a receiver that is known to be a canvas context.
        let on_context = member && i.checked_sub(2).is_some_and(|at| is_context(toks, &names, at));
        // Text is not drawn whether or not the script asks first.
        if on_context && TEXT_DRAW_NOOPS.contains(&name) {
            acc.record_text(t.line, t.col, None);
            continue;
        }
        if names.guarded.contains(name) || names.in_try[i] || (next == ":" && matches!(before, "{" | ",")) {
            continue;
        }
        let find = |rules: &'static [Rule]| rules.iter().find(|r| r.name == name);
        // `var self = this` makes `self` the file's own, and no global object.
        let global_member = member
            && matches!(receiver, "window" | "globalThis" | "self")
            && !names.own.contains(receiver)
            && !matches!(i.checked_sub(3).map_or("", text_of), "." | "?.");
        let found = if before == "new" {
            find(UNSUPPORTED_CONSTRUCTORS).or_else(|| find(UNSUPPORTED_GLOBALS))
        } else if !member {
            find(UNSUPPORTED_GLOBALS)
        } else if receiver == "engine" && !names.own.contains(receiver) {
            find(UNSUPPORTED_ENGINE_PROPS)
        } else if global_member {
            find(UNSUPPORTED_GLOBALS)
        } else if !on_context {
            None
        } else if let Some(method) = TEXT_MISSING_METHODS.iter().copied().find(|m| *m == name) {
            acc.record_text(t.line, t.col, Some(method));
            None
        } else if TEXT_STATE_PROPS.contains(&name) || (TEXT_ASSIGN_PROPS.contains(&name) && next == "=") {
            acc.record_text_setting(t.line, t.col);
            None
        } else if let Some(rule) = find(UNSUPPORTED_CTX_ASSIGN_PROPS) {
            (next == "=").then_some(rule)
        } else {
            find(UNSUPPORTED_CTX_PROPS)
        };
        if let Some(rule) = found {
            acc.record(rule.code, rule.summary, t.line, t.col);
        }
    }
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
            f.message.contains("not available (lines 4, 5, 6 and 2 more)."),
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
<script>var ctx = document.getElementById('c').getContext('2d');
ctx.font = "16px sans-serif";
ctx.textAlign = "center";
ctx.textBaseline = "middle";
</script>"#;
        assert!(inspect(setup_only).findings.is_empty(), "text setup alone should stay quiet");

        // fillText + font/textAlign/textBaseline collapse into one "Text is not drawn" entry.
        let draw_only = r#"<head><title>DrawOnly</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>var ctx = document.getElementById('c').getContext('2d');
ctx.font = "16px sans-serif";
ctx.textAlign = "center";
ctx.fillText("hi", 10, 20);
</script>"#;
        let report = inspect(draw_only);
        assert_eq!(report.findings.len(), 1, "{:?}", report.findings);
        assert_eq!(report.findings[0].code, "text");
        assert_eq!(report.findings[0].lines, vec![4, 5, 6]);
        assert_eq!(report.findings[0].message, "Text is not drawn (lines 4, 5 and 6).");

        // measureText / strokeText are missing and still collapse into one "text" entry.
        let stopping = r#"<head><title>Stop</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>var ctx = document.getElementById('c').getContext('2d');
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
                && report.findings[0].message.contains("measureText and strokeText are not available"),
            "{}",
            report.findings[0].message
        );
    }

    #[test]
    fn lint_ignores_image_smoothing_bom_and_window_inner_sizes() {
        let html = "\u{feff}<head><title>Quiet</title></head>\n<body><canvas id=\"c\" width=\"320\" height=\"200\"></canvas></body>\n<script>\nvar ctx = document.getElementById('c').getContext('2d');\nvar w = window.innerWidth;\nvar h = window.innerHeight;\nctx.imageSmoothingEnabled = false;\n</script>";
        let report = inspect(html);
        assert!(report.findings.is_empty(), "expected quiet file: {:?}", report.findings);
    }

    #[test]
    fn lint_distinguishes_ignored_settings_from_missing_calls() {
        let html = format!(
            "<head><title>T</title></head>\n<body><canvas id=\"c\" width=\"320\" height=\"200\"></canvas></body>\n<script>var ctx = document.getElementById('c').getContext('2d');\n{}\nctx.filter = \"blur(4px)\";\nctx.roundRect(0, 0, 10, 10, 2);\n</script>",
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
        assert!(rr.message.contains("is not available"), "{}", rr.message);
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
var ctx = document.getElementById('c').getContext('2d');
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
        let html = "<head><title>CRLF</title></head>\r\n<body><canvas id=\"c\" width=\"320\" height=\"200\"></canvas></body>\r\n<script>\r\nvar ctx = document.getElementById('c').getContext('2d');\r\nctx.fillText(\"hi\", 0, 0);\r\n</script>";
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
        let report = inspect(&html);
        assert!(report.findings.is_empty());
    }

    fn scan(script: &str) -> Vec<Finding> {
        inspect(&format!(
            "<head><title>T</title></head>\n<body><canvas id=\"c\" width=\"320\" height=\"200\"></canvas></body>\n<script>\nvar ctx = document.getElementById('c').getContext('2d');\n{script}\n</script>"
        ))
        .findings
    }

    /// A guarded line, an object key, and a method or name of the effect's own are no finding.
    #[test]
    fn lint_stays_quiet_about_guarded_and_own_names() {
        let quiet = [
            "if (ctx.roundRect) { ctx.roundRect(0, 0, 1, 1, 1); }",
            "if (ctx.roundRect)\n  ctx.roundRect(0, 0, 1, 1, 1);",
            "var ok = typeof fetch === 'function';",
            "var has = typeof localStorage;",
            "if (window.localStorage) { window.localStorage.getItem('a'); }",
            "try { localStorage.setItem('a', '1'); } catch (e) {}",
            "try { if (1) { ctx.createPattern(null, 'repeat'); } } catch (e) {}",
            "ctx.roundRect?.(0, 0, 1, 1, 1);",
            "var o = { fetch: 1, localStorage: 2 };",
            "function fetch(x) { return x; }\nfetch(1);",
            "var fetch = 1;",
            "class A { fetch() { return 1; } }\nnew A().fetch();",
            "var o = { fetch() { return 1; } };",
            "function f(fetch) { return fetch; }",
            "var g = (fetch) => fetch(1);",
            "var util = { roundRect: function () {} };\nutil.roundRect();",
            "function Tape() {}\nTape.prototype.measureText = function () {};\nvar tape = new Tape();\ntape.measureText('a');",
            "var state = {};\nstate.filter = 2;",
            "var state = { filter: '' };\nstate.filter = 'all';",
            "if (1) /'/.test('a'); var z = 'ctx.roundRect(fetch)';",
        ];
        for script in quiet {
            assert_eq!(scan(script), Vec::new(), "{script}");
        }
    }

    /// What reading cannot settle says what is known and never that the script stops.
    #[test]
    fn lint_never_claims_the_script_stops() {
        for script in [
            "if (false) ctx.createPattern(null, 'repeat');",
            "ctx.roundRect(0, 0, 1, 1, 1);",
            "fetch('a'); localStorage.x; new WebSocket('b'); ctx.measureText('a'); new Meter();",
        ] {
            let findings = scan(script);
            assert!(!findings.is_empty(), "{script}");
            for f in findings {
                assert!(!f.message.contains("stop"), "{}", f.message);
                assert!(f.message.contains("not available") || f.message.contains("not drawn"), "{}", f.message);
            }
        }
    }

    /// A call on something that is not known to be a canvas context says nothing.
    #[test]
    fn lint_says_nothing_about_a_receiver_that_is_not_a_canvas_context() {
        for script in [
            "class A { filter = 'all'; go() { this.filter = 'low'; } }\nnew A().go();",
            "var state = load();\nstate.filter = 'low';",
            "tape.roundRect(1);",
            "chart.fillText('a'); chart.font = '9px x'; chart.measureText('a');",
            "function f(c) { c.filter = 'blur(2px)'; c.createPattern(); }",
            "var shade = ctx.createLinearGradient(0, 0, 1, 1); shade.filter = 'x';",
            "var g = document.getElementById('c').getContext('2d').createLinearGradient(0, 0, 1, 1);\ng.filter = 'x';",
            "var self = this; self.fetch('a');",
            "function f(engine) { return engine.zone; }",
        ] {
            assert_eq!(scan(script), Vec::new(), "{script}");
        }
        // A chain nobody writes is not followed to its start.
        let chain = |links: usize| format!("var g = a{}.getContext('2d'); g.roundRect();", ".b".repeat(links));
        assert_eq!(scan(&chain(20)).len(), 1);
        assert_eq!(scan(&chain(1000)), Vec::new());
    }

    /// The forms a canvas context comes in are all still read.
    #[test]
    fn lint_reads_every_way_the_file_gets_its_context() {
        for script in [
            "ctx.roundRect(0, 0, 1, 1, 1);",
            "var a; a = document.getElementById('c').getContext('2d'); a.roundRect();",
            "var o = { pen: document.getElementById('c').getContext('2d') }; o.pen.roundRect();",
            "this.pen = canvas && canvas.getContext('2d', {alpha: false}); this.pen.roundRect();",
            "document.getElementById('c').getContext('2d').roundRect();",
            "var b = new OffscreenCanvas(1, 1).getContext('2d'); b.roundRect();",
        ] {
            let codes: Vec<&str> = scan(script).iter().map(|f| f.code).collect();
            assert_eq!(codes, ["ctx_round_rect"], "{script}");
        }
    }

    /// A name bound by a pattern is the file's own: arrays, objects, defaults, rest and `catch`.
    #[test]
    fn lint_takes_names_from_patterns_as_the_files_own() {
        for script in [
            "function go([fetch]) { fetch(); }",
            "function go({ fetch }) { fetch(); }",
            "function go({ a: fetch }) { fetch(); }",
            "function go([a, [fetch = 2]]) { fetch(); }",
            "function go(...fetch) { fetch(); }",
            "var go = ([, fetch]) => fetch();",
            "var [fetch] = list; fetch();",
            "const [, fetch] = list; fetch();",
            "const { a: fetch } = o; fetch();",
            "let { a, ...fetch } = o; fetch();",
            "for (const [k, fetch] of list) { fetch(); }",
            "var fetch_ = 0; [a, fetch] = [b, c]; fetch();",
            "({ fetch } = o); fetch();",
            "var a = 1, [fetch] = list; fetch();",
            "try { run(); } catch (fetch) { fetch(); }",
            "try { run(); } catch ({ fetch }) { fetch(); }",
        ] {
            assert_eq!(scan(script), Vec::new(), "{script}");
        }
        // A pattern does not swallow what stands beside it.
        for script in ["var [a] = [1]; fetch(a);", "data[0] = 1; fetch('a');", "function f([a]) { fetch(a); }"] {
            assert_eq!(scan(script).len(), 1, "{script}");
        }
    }

    #[test]
    fn every_flagged_call_is_absent_from_the_runtime() {
        let mut checks = String::new();
        for name in TEXT_MISSING_METHODS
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
