//! The scrubber's matchers for private things that are known by their shape, not by name: email,
//! IP and MAC addresses, paths outside the user folder, Windows user ids and audio devices.
//!
//! Small hand-written scanners, no regex crate. A false match garbles a log line someone needs, so
//! each one takes only what it can tell apart from ordinary log text.

use std::borrow::Cow;

use super::{
    AUDIO_DEVICE_TOKEN, EMAIL_TOKEN, IP_TOKEN, MACHINE_TOKEN, MAC_TOKEN, PATH_TOKEN, PROFILE_TOKEN,
    SID_TOKEN, USER_TOKEN,
};

/// The range to replace and what replaces it.
type Found = (usize, usize, Cow<'static, str>);
type Matcher<'a> = &'a dyn Fn(&str, usize) -> Option<Found>;

/// The user's and the PC's names in lower case, the short ones too, with what replaces each.
pub(super) type Names = [(String, &'static str)];

/// Runs before the name patterns: a name inside an email or a device name must not stop either
/// from being seen whole.
pub(super) fn before_names(text: &str) -> (String, u32) {
    rewrite(text, &[&audio_line, &endpoint_id, &name_hint, &capture_name, &email], &|_, _| None)
}

/// Runs after the name patterns, so the user folder is already `<profile>`.
pub(super) fn after_names(text: &str, names: &Names) -> (String, u32) {
    let path = |text: &str, at: usize| path(text, at, names);
    // A device id stays whole: its serial may look like a MAC or an address, and taking that part
    // would leave the rest of it where the id's own replacement no longer finds it.
    rewrite(text, &[&path, &encoded_path, &mac, &ip, &sid], &super::device_id_end)
}

/// One left-to-right pass. A matcher may start its range before `at` (an email is found at its
/// `@`), but never before what was already replaced.
fn rewrite(text: &str, matchers: &[Matcher], kept: &dyn Fn(&str, usize) -> Option<usize>) -> (String, u32) {
    let mut out = String::with_capacity(text.len());
    let (mut copied, mut at, mut count) = (0, 0, 0u32);
    while at < text.len() {
        if let Some(end) = text.is_char_boundary(at).then(|| kept(text, at)).flatten() {
            at = end;
            continue;
        }
        let found = if text.is_char_boundary(at) {
            matchers.iter().find_map(|matcher| matcher(text, at)).filter(|f| f.0 >= copied)
        } else {
            None
        };
        match found {
            Some((start, end, token)) => {
                out.push_str(&text[copied..start]);
                out.push_str(&token);
                count += 1;
                copied = end;
                at = end.max(at + 1);
            }
            None => at += 1,
        }
    }
    out.push_str(&text[copied..]);
    (out, count)
}

fn before(text: &str, at: usize) -> Option<char> {
    text[..at].chars().next_back()
}

fn byte(text: &str, at: usize) -> u8 {
    text.as_bytes().get(at).copied().unwrap_or(0)
}

/// The end of the run of bytes from `at` that pass `test`.
fn run(text: &str, at: usize, test: impl Fn(u8) -> bool) -> usize {
    at + text.as_bytes()[at..].iter().take_while(|b| test(**b)).count()
}

fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |i| at + i)
}

/// The closing quote of a string that opened just before `at`, stepping over escapes.
fn closing_quote(text: &str, mut at: usize, quote: u8) -> usize {
    while at < text.len() && byte(text, at) != quote && byte(text, at) != b'\n' {
        at += if byte(text, at) == b'\\' && quote == b'"' { 2 } else { 1 };
    }
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at += 1;
    }
    at
}

/// The line up to 0.25.1 wrote on every capture: `opened <name> (<id>): 48000 Hz, …`.
fn audio_line(text: &str, at: usize) -> Option<Found> {
    const MARKER: &str = "the audio capture opened ";
    if byte(text, at) != b't' || !text[at..].starts_with(MARKER) {
        return None;
    }
    let start = at + MARKER.len();
    let line = &text[start..line_end(text, start)];
    let (close, _) = line.rmatch_indices("): ").find(|(i, _)| {
        let rest = &line[i + 3..];
        let digits = run(rest, 0, |b| b.is_ascii_digit());
        digits > 0 && rest[digits..].starts_with(" Hz")
    })?;
    Some((start, start + close + 1, AUDIO_DEVICE_TOKEN.into()))
}

/// A Windows audio endpoint id, `{0.0.0.00000000}.{guid}`, wherever it is written.
fn endpoint_id(text: &str, at: usize) -> Option<Found> {
    if byte(text, at) != b'{' {
        return None;
    }
    let rest = text[at..].strip_prefix("{0.0.")?;
    let rest = rest.strip_prefix(['0', '1'])?.strip_prefix(".00000000}.{")?;
    let guid = text.len() - rest.len();
    let end = run(text, guid, |b| b.is_ascii_hexdigit() || b == b'-');
    (end > guid && byte(text, end) == b'}').then(|| (at, end + 1, AUDIO_DEVICE_TOKEN.into()))
}

/// The picked device's name as `config.toml`, a JSON answer or a `{:?}` print holds it.
fn name_hint(text: &str, at: usize) -> Option<Found> {
    if byte(text, at) != b'n' || !text[at..].starts_with("name_hint") {
        return None;
    }
    let space = |b: u8| b == b' ';
    // The key's own closing quote, escaped or not, then `=` or `:`.
    let mut i = run(text, at + "name_hint".len(), |b| b == b'\\');
    i += usize::from(byte(text, i) == b'"');
    i = run(text, i, space);
    if !matches!(byte(text, i), b'=' | b':') {
        return None;
    }
    i = run(text, i + 1, space);
    let slashes = run(text, i, |b| b == b'\\') - i;
    let quote = byte(text, i + slashes);
    if !matches!(quote, b'"' | b'\'') {
        return None;
    }
    let mut start = i + slashes + 1;
    let triple = slashes == 0 && byte(text, start) == quote && byte(text, start + 1) == quote;
    let end = if triple {
        start += 2;
        let close = if quote == b'"' { "\"\"\"" } else { "'''" };
        text[start..].find(close).map_or(text.len(), |n| start + n)
    } else if slashes > 0 {
        // Inside a JSON string: the value ends at the same escaped quote that opened it.
        let close = &text[i..start];
        let line = &text[start..line_end(text, start)];
        line.match_indices(close)
            .map(|(n, _)| start + n)
            .find(|n| byte(text, n - 1) != b'\\')
            .unwrap_or(start + line.len())
    } else {
        closing_quote(text, start, quote)
    };
    (end > start && !text[start..].starts_with(AUDIO_DEVICE_TOKEN))
        .then(|| (start, end, AUDIO_DEVICE_TOKEN.into()))
}

/// The `name="…"` field on the audio capture's own log lines, up to 0.25.3.
fn capture_name(text: &str, at: usize) -> Option<Found> {
    if byte(text, at) != b' ' || !text[at..].starts_with(" name=\"") {
        return None;
    }
    let line = text[..at].rfind('\n').map_or(0, |i| i + 1);
    if !text[line..at].contains("the audio capture") {
        return None;
    }
    let quote = at + " name=".len();
    let end = closing_quote(text, quote + 1, b'"');
    let value = &text[quote + 1..end];
    (!value.is_empty() && value != "none")
        .then(|| (quote, (end + 1).min(text.len()), AUDIO_DEVICE_TOKEN.into()))
}

/// Endings that make `tile@2x.png` a file name and not an address.
const FILE_ENDINGS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "svg", "webp", "html", "htm", "js", "mjs", "ts", "json", "toml",
    "css", "dll", "exe", "sys", "txt", "log",
];

fn email(text: &str, at: usize) -> Option<Found> {
    if byte(text, at) != b'@' {
        return None;
    }
    let local = text[..at]
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_alphanumeric() || "._%+-'".contains(*c))
        .last()?
        .0;
    let local = run(text, local, |b| b == b'\'');
    if local == at {
        return None;
    }
    let label = |from: usize| {
        let len: usize = text[from..]
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '-')
            .map(char::len_utf8)
            .sum();
        from + len
    };
    let mut start = at + 1;
    let mut end = label(start);
    let mut labels = usize::from(end > start);
    while labels > 0 && byte(text, end) == b'.' && label(end + 1) > end + 1 {
        start = end + 1;
        end = label(start);
        labels += 1;
    }
    let last = &text[start..end];
    let top = last.chars().count() >= 2
        && last.chars().all(char::is_alphabetic)
        && !FILE_ENDINGS.iter().any(|e| last.eq_ignore_ascii_case(e));
    (labels >= 2 && top).then(|| (local, end, EMAIL_TOKEN.into()))
}

/// Folders the same on every PC, needed to read a log: what holds a port, where a service runs.
const PUBLIC_ROOTS: &[&str] = &[
    "c:/program files",
    "c:/program files (x86)",
    "c:/progra~1",
    "c:/progra~2",
    "c:/programdata/canvas-rgb",
    "c:/progra~3/canvas-rgb",
    "c:/windows",
];

/// Under `Windows`, where an account's or a setup's own files are.
const PRIVATE_ROOTS: &[&str] = &["c:/windows/temp", "c:/windows/serviceprofiles", "c:/windows/servic~1"];

/// From these on, a path says which code crashed and nothing about the person.
const SOURCE_TAILS: &[&str] = &[".cargo/registry/src/", "rustlib/src/", "rustc/#/"];

fn is_separator(b: u8) -> bool {
    matches!(b, b'\\' | b'/')
}

/// Where `pattern` ends if `path` starts with it, in any case. A `/` in it takes a run of
/// separators, a `#` a commit hash.
fn matches_path(path: &str, pattern: &str) -> Option<usize> {
    let mut at = 0;
    for want in pattern.bytes() {
        let next = match want {
            b'/' => run(path, at, is_separator),
            b'#' => Some(run(path, at, |b| b.is_ascii_hexdigit())).filter(|n| n - at >= 40).unwrap_or(at),
            _ => at + usize::from(byte(path, at).to_ascii_lowercase() == want),
        };
        if next == at {
            return None;
        }
        at = next;
    }
    Some(at)
}

/// True when `path` is `root` or something in it, and not `root`'s name with more on it.
fn is_under(path: &str, root: &str) -> bool {
    matches_path(path, root).is_some_and(|end| matches!(byte(path, end), 0 | b'\\' | b'/' | b'"' | b'\'' | b')' | b']'))
}

fn is_public(path: &str) -> bool {
    PUBLIC_ROOTS.iter().any(|root| is_under(path, root)) && !PRIVATE_ROOTS.iter().any(|root| is_under(path, root))
}

/// The separator before the first part of `path` that names no person, when it has one.
fn source_tail(path: &str) -> Option<usize> {
    // Most paths hold neither word, and this is asked of every one.
    if !path.as_bytes().windows(4).any(|w| w.eq_ignore_ascii_case(b"rust") || w.eq_ignore_ascii_case(b"carg")) {
        return None;
    }
    path.match_indices(['\\', '/']).map(|(i, _)| i).find(|&i| {
        if i > 0 && is_separator(byte(path, i - 1)) {
            return false;
        }
        let rest = &path[run(path, i, is_separator)..];
        SOURCE_TAILS.iter().any(|tail| matches_path(rest, tail).is_some())
    })
}

/// A public path with every word that holds a name replaced, or `None` when there is none. The
/// name patterns have taken the whole names; this takes `AliceTools` and a name of two letters.
fn without_names(path: &str, names: &Names) -> Option<String> {
    let lower = path.to_lowercase();
    if !names.iter().any(|(name, _)| lower.contains(name.as_str())) {
        return None;
    }
    let mut out = String::with_capacity(path.len());
    let mut changed = false;
    for piece in path.split_inclusive(['\\', '/', ' ']) {
        let word = piece.trim_end_matches(['\\', '/', ' ']);
        let stem = word.to_lowercase();
        let held = names
            .iter()
            .find(|(name, _)| stem == *name || (name.chars().count() >= 3 && stem.contains(name.as_str())));
        match held {
            Some((_, token)) => {
                out.push_str(token);
                out.push_str(&piece[word.len()..]);
                changed = true;
            }
            None => out.push_str(piece),
        }
    }
    changed.then_some(out)
}

fn is_drive(text: &str, at: usize) -> bool {
    byte(text, at).is_ascii_alphabetic()
        && byte(text, at + 1) == b':'
        && is_separator(byte(text, at + 2))
}

/// How long the scrubber's own token at the start of `text` is. A folder or a server that was
/// already replaced is still part of its path.
fn token_len(text: &str) -> Option<usize> {
    [PROFILE_TOKEN, USER_TOKEN, MACHINE_TOKEN, EMAIL_TOKEN, AUDIO_DEVICE_TOKEN]
        .iter()
        .find(|token| text.starts_with(**token))
        .map(|token| token.len())
}

/// The server's name in `\\\\server\\share` or `//server/share` starting at `at`, past a `?\\UNC\\` prefix, up to
/// the separator after it. `\\\\.\\pipe\\…` and `\\\\?\\…` are Windows' own names, not a server.
fn server_end(text: &str, mut at: usize, separator: u8) -> Option<usize> {
    if byte(text, at) == b'?' {
        let unc = run(text, at + 1, |b| b == separator);
        if !text.get(unc..unc + 3).is_some_and(|s| s.eq_ignore_ascii_case("unc")) {
            return None;
        }
        at = run(text, unc + 3, |b| b == separator);
    }
    // Host names are not all ASCII (`büro-pc`).
    let first = text.get(at..)?.chars().next()?;
    if !(first.is_alphanumeric() || token_len(&text[at..]).is_some()) {
        return None;
    }
    while at < text.len() {
        if let Some(len) = token_len(&text[at..]) {
            at += len;
        } else if let Some(c) = text[at..].chars().next().filter(|c| c.is_alphanumeric() || "-_.$".contains(*c)) {
            at += c.len_utf8();
        } else {
            break;
        }
    }
    (byte(text, at) == separator).then_some(at)
}

/// Where the part after the drive or the server starts, if an absolute path starts at `at`.
fn path_body(text: &str, at: usize) -> Option<usize> {
    let previous = before(text, at);
    // `https:` is no drive and `a\\b` no server. `\nD:\…` inside a JSON string is one.
    let escape = matches!(previous, Some('n' | 'r' | 't')) && at >= 2 && byte(text, at - 2) == b'\\';
    let body = if is_drive(text, at) {
        if previous.is_some_and(char::is_alphanumeric) && !escape {
            return None;
        }
        run(text, at + 2, is_separator)
    } else {
        let separator = byte(text, at);
        // A server stands at the start of a word. After `%ProgramData%`, `{app}` or `<profile>`
        // the separators are the next folder, as they are after a drive's `C:`. `https://` is a
        // web address, `file://server/` is not.
        let marks = if separator == b'/' { "\"\'=([`,;" } else { "\"\'=([`:,;" };
        let file = separator == b'/' && previous == Some(':') && at >= 5 && text.get(at - 5..at).is_some_and(|s| s.eq_ignore_ascii_case("file:"));
        let starts = escape || file || previous.is_none_or(|c| c.is_whitespace() || marks.contains(c));
        let after_drive = at >= 2 && previous == Some(':') && byte(text, at - 2).is_ascii_alphabetic()
            && !before(text, at - 2).is_some_and(char::is_alphanumeric);
        // Asked first, so a long run of separators is walked once.
        if !starts || after_drive || byte(text, at + 1) != separator {
            return None;
        }
        let server = run(text, at, |b| b == separator);
        if separator == b'/' && server - at != 2 {
            return None;
        }
        run(text, server_end(text, server, separator)?, |b| b == separator)
    };
    let first = byte(text, body);
    // A folder may start with `(` or a quote; a bare `C:\` in prose is followed by one too, with no
    // name after it.
    let named = match first {
        b'(' | b'\'' | b'`' | b',' | b';' => byte(text, body + 1).is_ascii_alphanumeric(),
        b'<' => token_len(&text[body..]).is_some(),
        b'"' | b')' | b'>' | b'|' | b'*' | b'?' | b':' => false,
        _ => first != 0 && !first.is_ascii_whitespace(),
    };
    named.then_some(body)
}

/// The fields the code writes after a path.
const FIELDS: &[&str] = &[
    "address", "code", "column", "copy", "device", "dir", "effect", "error", "exe", "file",
    "group", "holders", "home", "id", "line", "message", "ok", "path", "pid", "port", "reason",
    "same_version", "scene", "staged", "started", "tmp", "url", "version", "written",
];
fn ends_a_field(rest: &str) -> bool {
    rest.starts_with("(os error") || is_drive(rest, 0) || rest.starts_with(r"\\")
}

/// The length of the `key` in `key=…` at the start of `rest`.
fn field_key(rest: &str) -> Option<usize> {
    let key = run(rest, 0, |b| b.is_ascii_lowercase() || b == b'_');
    (key > 0 && byte(rest, key) == b'=').then_some(key)
}

/// Whether more folders follow: a separator before anything that ends a path for certain. The
/// answer holds for every earlier start up to where it was found, so a line is read once.
struct Lookahead {
    upto: usize,
    goes_on: bool,
}

impl Lookahead {
    fn goes_on(&mut self, text: &str, from: usize) -> bool {
        if from <= self.upto {
            return self.goes_on;
        }
        let mut at = from;
        self.goes_on = false;
        while at < text.len() {
            // A letter may be several bytes: cut only just after a space.
            match byte(text, at) {
                b'\\' | b'/' => {
                    self.goes_on = true;
                    break;
                }
                b'"' | b'\n' | b'\r' | b'\t' | b'|' | b'*' | b'?' | b':' | b'<' | b'>' => break,
                b' ' if ends_a_field(&text[at + 1..])
                    || field_key(&text[at + 1..]).is_some_and(|k| FIELDS.contains(&&text[at + 1..at + 1 + k])) =>
                {
                    break
                }
                _ => at += 1,
            }
        }
        self.upto = at;
        self.goes_on
    }
}

/// Whether `path` ends in a file name's ending.
fn has_ending(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ending)| is_ending(ending))
}

fn is_ending(ending: &str) -> bool {
    FILE_ENDINGS.iter().chain(MORE_PATH_ENDINGS).any(|e| ending.eq_ignore_ascii_case(e))
}

/// The end of the path whose body starts at `body`. Paths hold spaces, brackets, apostrophes and
/// `=`, so one of those ends a path only when no further folder follows: showing part of a
/// folder's name is worse than hiding a few words.
fn path_end(text: &str, body: usize, quoted: bool) -> usize {
    let mut ahead = Lookahead { upto: 0, goes_on: false };
    let mut depth = 0i32;
    let mut at = body;
    while at < text.len() {
        let rest = &text[at..];
        let c = rest.chars().next().unwrap_or('\n');
        match c {
            '"' | '\n' | '\r' | '\t' | '|' | '*' | '?' | ':' | '>' => break,
            '<' => match token_len(rest) {
                Some(len) => {
                    at += len;
                    continue;
                }
                None => break,
            },
            // `James' Files` goes on. Only the quote that opened `'D:\a'` closes it.
            '\'' if quoted && !rest[1..].starts_with(char::is_alphanumeric) && !ahead.goes_on(text, at + 1) => break,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth > 0 => depth -= 1,
            ')' | ']' | '}' if has_ending(&text[body..at]) || !ahead.goes_on(text, at + 1) => break,
            ' ' if ends_a_field(&rest[1..]) => break,
            ' ' => {
                if let Some(key) = field_key(&rest[1..]) {
                    if FIELDS.contains(&&rest[1..=key]) || !ahead.goes_on(text, at + key + 2) {
                        break;
                    }
                }
            }
            _ => {}
        }
        at += c.len_utf8();
    }
    at
}

/// Endings, besides [`FILE_ENDINGS`], after which the words of a sentence go on.
const MORE_PATH_ENDINGS: &[&str] = &[
    "bak", "bat", "cfg", "csv", "dat", "ini", "md", "msi", "pdf", "ps1", "tmp", "xml", "yml", "zip",
];

/// The words after a file name are not part of it: cuts `a.txt because…` after `.txt`. Only a
/// known ending cuts, and the last one: `Dr.Smith papers.html` is one name.
fn after_file_name(path: &str) -> usize {
    let name = path.rfind(['\\', '/']).map_or(0, |i| i + 1);
    path[name..]
        .match_indices('.')
        .filter_map(|(dot, _)| {
            let from = name + dot + 1;
            let end = run(path, from, |b| b.is_ascii_alphanumeric());
            (is_ending(&path[from..end]) && matches!(byte(path, end), b' ' | b',' | b';')).then_some(end)
        })
        .next_back()
        .unwrap_or(path.len())
}

fn path(text: &str, at: usize, names: &Names) -> Option<Found> {
    let first = byte(text, at);
    if !(is_separator(first) || (first.is_ascii_alphabetic() && byte(text, at + 1) == b':')) {
        return None;
    }
    let body = path_body(text, at)?;
    let stop = path_end(text, body, before(text, at) == Some('\''));
    let cut = at + after_file_name(&text[at..stop]);
    let mut end = at + text[at..cut].trim_end_matches([' ', '.', ',', ';']).len();
    // In `\"D:\\a\"` the last backslash belongs to the quote.
    if byte(text, end) == b'"' && text[..at].ends_with("\\\"") && byte(text, end - 1) == b'\\' {
        end -= 1;
    }
    if end <= body {
        return None;
    }
    let whole = &text[at..end];
    if let Some(tail) = source_tail(whole) {
        return Some((at, at + tail, PATH_TOKEN.into()));
    }
    // `file:///C:/Program%20Files/…` is the same folder.
    if is_public(&decoded(whole)) {
        return without_names(whole, names).map(|shown| (at, end, shown.into()));
    }
    // A program keeps its file name: the line about a held port says who holds it.
    let name = whole.rfind(['\\', '/']).map_or(0, |i| whole[..i].trim_end_matches(['\\', '/']).len());
    let program = name > 0 && whole.len() >= 4 && whole.as_bytes()[whole.len() - 4..].eq_ignore_ascii_case(b".exe");
    Some((at, if program { at + name } else { end }, PATH_TOKEN.into()))
}

/// `D%3A%5CBob%5Ca.txt`: a path as a URL carries it, which has no spaces.
fn encoded_path(text: &str, at: usize) -> Option<Found> {
    if !byte(text, at).is_ascii_alphabetic() || before(text, at).is_some_and(char::is_alphanumeric) {
        return None;
    }
    let encoded = |from: usize, codes: &[&str]| {
        codes.iter().any(|code| text.get(from..from + 3).is_some_and(|s| s.eq_ignore_ascii_case(code)))
    };
    let slash = ["%5c", "%2f"];
    let drive = match byte(text, at + 1) {
        b':' => encoded(at + 2, &slash),
        b'%' => encoded(at + 1, &["%3a"]) && (encoded(at + 4, &slash) || is_separator(byte(text, at + 4))),
        _ => false,
    };
    if !drive {
        return None;
    }
    let stop = run(text, at, |b| !b.is_ascii_whitespace() && !b"\"'&#<>".contains(&b));
    let end = at + text[at..stop].trim_end_matches(['.', ',', ';', ')']).len();
    (!is_public(&decoded(&text[at..end]))).then(|| (at, end, PATH_TOKEN.into()))
}

fn decoded(text: &str) -> Cow<'_, str> {
    if !text.contains('%') {
        return text.into();
    }
    let mut out = Vec::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        let hex = text.get(at + 1..at + 3).and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(b) if bytes[at] == b'%' => {
                out.push(b);
                at += 3;
            }
            _ => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned().into()
}

/// Six pairs of hex digits joined by one of `:` or `-`, and not part of a longer run of them.
fn mac(text: &str, at: usize) -> Option<Found> {
    if !byte(text, at).is_ascii_hexdigit() {
        return None;
    }
    let pair = |i: usize| byte(text, i).is_ascii_hexdigit() && byte(text, i + 1).is_ascii_hexdigit();
    let separator = byte(text, at + 2);
    if !matches!(separator, b':' | b'-') {
        return None;
    }
    let whole = (0..6).all(|n| pair(at + n * 3) && (n == 5 || byte(text, at + n * 3 + 2) == separator));
    let end = at + 17;
    if !whole || before(text, at).is_some_and(char::is_alphanumeric) || byte(text, end).is_ascii_alphanumeric() {
        return None;
    }
    let lone = |i: usize| !byte(text, i).is_ascii_alphanumeric();
    let longer_before = at >= 3
        && byte(text, at - 1) == separator
        && pair(at - 3)
        && (at == 3 || lone(at - 4));
    let longer_after = byte(text, end) == separator && pair(end + 1) && lone(end + 3);
    (!longer_before && !longer_after).then(|| (at, end, MAC_TOKEN.into()))
}

fn ip(text: &str, at: usize) -> Option<Found> {
    let first = byte(text, at);
    if !(first.is_ascii_hexdigit() || first == b':') {
        return None;
    }
    if before(text, at).is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.') {
        return None;
    }
    ipv6(text, at).or_else(|| ipv4(text, at))
}

/// Anything Rust's parser takes as IPv6, minus what log text writes the same way.
fn ipv6(text: &str, at: usize) -> Option<Found> {
    // `fe80::1` is read from its start only; `addr:fe80::1` from after the label.
    if at >= 2 && byte(text, at - 1) == b':' && (byte(text, at - 2).is_ascii_hexdigit() || byte(text, at - 2) == b':') {
        return None;
    }
    let stop = run(text, at, |b| b.is_ascii_hexdigit() || b == b':' || b == b'.');
    if byte(text, stop).is_ascii_alphanumeric() || byte(text, stop) == b'_' {
        return None;
    }
    let mut candidate = text[at..stop].trim_end_matches('.');
    if candidate.ends_with(':') && !candidate.ends_with("::") {
        candidate = &candidate[..candidate.len() - 1];
    }
    let address: std::net::Ipv6Addr = candidate.parse().ok()?;
    // Eight pairs are a byte dump, and `add::de` without a digit is a Rust path.
    let looks_meant = candidate.bytes().any(|b| b.is_ascii_digit())
        && (candidate.contains("::") || candidate.split(':').any(|group| group.len() >= 3));
    let this_pc = address.is_loopback()
        || address.is_unspecified()
        || address.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback());
    if !looks_meant || this_pc {
        return None;
    }
    let mut end = at + candidate.len();
    if byte(text, end) == b'%' && byte(text, end + 1).is_ascii_alphanumeric() {
        end = run(text, end + 1, |b| b.is_ascii_alphanumeric());
    }
    Some((at, end, IP_TOKEN.into()))
}

/// Words that make four dotted numbers a version.
const VERSION_WORDS: &[&str] = &[
    "version", "ver", "v", "firmware", "fw", "driver", "chipset", "signalrgb", "openrgb",
];

fn ipv4(text: &str, at: usize) -> Option<Found> {
    let mut end = at;
    let (mut first, mut all_small) = (0, true);
    for n in 0..4 {
        if n > 0 {
            if byte(text, end) != b'.' {
                return None;
            }
            end += 1;
        }
        let next = run(text, end, |b| b.is_ascii_digit());
        if next == end || next - end > 3 {
            return None;
        }
        let octet: u8 = text[end..next].parse().ok()?;
        if n == 0 {
            first = octet;
        }
        all_small &= octet < 10;
        end = next;
    }
    let longer = byte(text, end).is_ascii_alphanumeric()
        || (byte(text, end) == b'.' && byte(text, end + 1).is_ascii_digit());
    // 127.x and 0.x are this PC. Four small numbers are a version (`ZEUS CAST 2.4.2.2`); home and
    // provider addresses are not made that way.
    if longer || first == 127 || first == 0 || all_small {
        return None;
    }
    let lead = text[..at].trim_end_matches([' ', ':', '=', '"']);
    let word = lead.rsplit(|c: char| !c.is_ascii_alphabetic()).next().unwrap_or("");
    (!VERSION_WORDS.iter().any(|v| word.eq_ignore_ascii_case(v))).then(|| (at, end, IP_TOKEN.into()))
}

/// A person's account id. Windows' own (`S-1-5-18`, `S-1-5-32-544`) stay.
fn sid(text: &str, at: usize) -> Option<Found> {
    if !matches!(byte(text, at), b'S' | b's') || before(text, at).is_some_and(char::is_alphanumeric) {
        return None;
    }
    let lead = ["-1-5-21-", "-1-12-1-"]
        .iter()
        .find(|lead| text[at + 1..].starts_with(**lead))?;
    let mut end = at + 1 + lead.len();
    let mut groups = 0;
    loop {
        let next = run(text, end, |b| b.is_ascii_digit());
        if next == end {
            break;
        }
        groups += 1;
        end = next;
        if byte(text, end) != b'-' || !byte(text, end + 1).is_ascii_digit() {
            break;
        }
        end += 1;
    }
    (groups >= 2).then(|| (at, end, SID_TOKEN.into()))
}
