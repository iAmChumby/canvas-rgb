//! The one scrubber for text that can leave the app (#574).
//!
//! Moved here from `canvas-daemon` in R1 so the daemon and the tray share the same rules. The
//! daemon is the only part that can read the profile path, the user name and the machine name, so
//! this is where they are removed. It runs LAST over every string in the shareable report, before
//! any length cap, and the same function is reused by the diagnostics zip (#575). The editor never
//! rebuilds a scrubbed string.
//!
//! Every spelling is covered: backslash and forward slash, the 8.3 short form, and any case.
//! Windows supplies the real 8.3 path at run time via `GetShortPathNameW`; when it cannot, a
//! fallback follows Windows' rule (drop spaces and invalid characters, first six, `~1`).
//! Bare names match only at token boundaries, so "Ed" does not appear in "collected" and "PC"
//! does not appear in "PCIe"; full profile paths still match as path prefixes. A name shorter than
//! three ASCII characters, or an ordinary log word, is only removed as part of the profile path.
//!
//! What is private by its shape (email, IP and MAC addresses, other paths, user ids, audio
//! devices) is found by the scanners in `matchers` (#1118). Names a person typed for scenes,
//! effects and devices stay.

mod matchers;

/// What replaces the profile path, in every spelling.
pub const PROFILE_TOKEN: &str = "<profile>";
/// What replaces the user name.
pub const USER_TOKEN: &str = "<user>";
/// What replaces the machine name.
pub const MACHINE_TOKEN: &str = "<machine>";
/// What replaces a device id in error text the person reads.
pub const DEVICE_TOKEN: &str = "the device";
/// What replaces an email address.
pub const EMAIL_TOKEN: &str = "<email>";
/// What replaces an IP address that is not this PC's own.
pub const IP_TOKEN: &str = "<ip>";
/// What replaces a MAC address.
pub const MAC_TOKEN: &str = "<mac>";
/// What replaces a path outside the profile and the public folders.
pub const PATH_TOKEN: &str = "<path>";
/// What replaces a person's Windows user id.
pub const SID_TOKEN: &str = "<sid>";
/// What replaces an audio device's name or endpoint id.
pub const AUDIO_DEVICE_TOKEN: &str = "<audio-device>";

/// Names that are ordinary words in a log. Alone, they are left in.
const COMMON_WORDS: &[&str] = &[
    "the", "log", "app", "user", "main", "home", "test", "admin", "guest",
];

/// Adapter prefixes a `DeviceId` may carry, shared by the bundle's alias pass and the error
/// scrubber. `<prefix>:<rest>` is a device fingerprint, never a sentence or a URL.
///
/// `ble:` is written only to `PeripheralInfo.location` in the 8BitDo adapter; the pad's id is
/// built from `ADAPTER_NAME` (`eightbitdo-ultimate-2`). A location is not a DeviceId and no daemon
/// error message interpolates it, so `ble` is deliberately absent here (H3).
pub const ADAPTER_PREFIXES: &[&str] = &[
    "openrgb", "ring", "chione", "royuan", "attack-shark-x6", "eightbitdo-ultimate-2", "hid", "usb", "fake", "cpu",
    "untested",
];

/// Replaces every device-shaped token in text a person may read. Used on error bodies (P6) and
/// on the same text the editor copies or puts in a report URL. The rest of the token is dropped
/// whole, so a serial or a USB location cannot survive as a prefix or a suffix.
pub fn scrub_device_ids(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        if let Some(end) = device_id_end(text, at) {
            out.push_str(DEVICE_TOKEN);
            at = end;
        } else {
            let ch = text[at..].chars().next().unwrap();
            out.push(ch);
            at += ch.len_utf8();
        }
    }
    out
}

/// True when a byte can be part of an identifier (used to decide whether a prefix starts one).
fn is_id_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

/// If a `<prefix>:<id>` starts exactly at `at`, returns the byte offset where the whole id ends.
/// The id runs to whitespace, a quote or a closing bracket, or a sentence-final full stop — not
/// to the second colon, so `royuan:3151:4015` is taken whole (F3).
pub fn device_id_end(text: &str, at: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    if at > 0 && is_id_byte(bytes[at - 1]) {
        return None;
    }
    for prefix in ADAPTER_PREFIXES {
        let p = prefix.as_bytes();
        if bytes.get(at..at + p.len()).is_some_and(|head| head.eq_ignore_ascii_case(p))
            && bytes.get(at + p.len()) == Some(&b':')
        {
            let start = at + p.len() + 1;
            let mut end = start;
            while end < bytes.len() {
                let b = bytes[end];
                if b.is_ascii_whitespace() || matches!(b, b'"' | b'\'' | b',' | b';' | b')' | b']' | b'}' | b'>')
                {
                    break;
                }
                if b == b'.' && (end + 1 == bytes.len() || bytes[end + 1].is_ascii_whitespace()) {
                    break;
                }
                // "openrgb:ABC: timeout" and a trailing "openrgb:ABC:" are one id followed by
                // a separator: keep the colon, including at the very end (H6).
                if b == b':' && bytes.get(end + 1).is_none_or(u8::is_ascii_whitespace) {
                    break;
                }
                // Backslashes that escape a quote in JSON end the id. The ones inside
                // `USB\\VID_1234\\SERIAL` are part of it.
                if b == b'\\' {
                    // The whole run is looked at once, however long it is.
                    let after = end + bytes[end..].iter().take_while(|b| **b == b'\\').count();
                    if bytes.get(after) == Some(&b'"') {
                        break;
                    }
                    end = after;
                    continue;
                }
                end += 1;
            }
            if end > start {
                return Some(end);
            }
        }
    }
    None
}

/// One replacement. Paths match as prefixes; bare names need whole-token boundaries.
#[derive(Debug, Clone)]
struct Pattern {
    text: String,
    token: &'static str,
    bounded: bool,
}

/// A set of replacements, longest first, so a longer path goes before the user name inside it.
#[derive(Debug, Clone, Default)]
pub struct Scrubber {
    patterns: Vec<Pattern>,
    /// Every name, the short ones too, for the folders that stay readable.
    names: Vec<(String, &'static str)>,
}

impl Scrubber {
    /// Reads the three names Windows gives the process. Missing values simply add no pattern;
    /// a scrubber with fewer names still removes the ones it knows. The real 8.3 profile path
    /// comes from the OS; a failure falls back to the Windows naming rule.
    pub fn from_env() -> Self {
        let profile = std::env::var("USERPROFILE").ok();
        let short = profile.as_deref().and_then(short_path_runtime);
        Self::with_short(
            profile,
            std::env::var("USERNAME").ok(),
            std::env::var("COMPUTERNAME").ok(),
            short,
        )
    }

    /// Builds the patterns from explicit values. Tests pass a fake profile here so no test
    /// depends on the account that happens to run it.
    pub fn new(profile: Option<String>, user: Option<String>, machine: Option<String>) -> Self {
        Self::with_short(profile, user, machine, None)
    }

    /// `real_profile_short` is the whole short path from `GetShortPathNameW`, when the OS gave
    /// one. It is used exactly, because a guessed form is wrong for names with spaces or dots.
    fn with_short(
        profile: Option<String>,
        user: Option<String>,
        machine: Option<String>,
        real_profile_short: Option<String>,
    ) -> Self {
        let mut patterns: Vec<Pattern> = Vec::new();
        let last = |path: &Option<String>| {
            path.as_deref().and_then(|p| p.rsplit(['\\', '/']).find(|s| !s.is_empty())).map(str::to_string)
        };
        let names = [
            (last(&profile), USER_TOKEN),
            (last(&real_profile_short), USER_TOKEN),
            (user.clone(), USER_TOKEN),
            (machine.clone(), MACHINE_TOKEN),
        ]
        .into_iter()
        .filter_map(|(name, token)| Some((name?.trim().to_lowercase(), token)))
        .filter(|(name, _)| !name.is_empty())
        .collect();
        if let Some(profile) = profile.filter(|p| !p.trim().is_empty()) {
            let profile = profile.trim().trim_end_matches(['\\', '/']).to_string();
            for path in spelling_variants(&profile, real_profile_short.as_deref()) {
                patterns.push(Pattern { text: path, token: PROFILE_TOKEN, bounded: false });
            }
            // The path's own last component and its short form also occur on their own, e.g. in
            // a device name a vendor put there. They are names now, so they need boundaries.
            let short_last = real_profile_short
                .as_deref()
                .and_then(|s| s.rsplit(['\\', '/']).next().filter(|s| !s.is_empty()))
                .map(str::to_string);
            if let Some(last) = profile.rsplit(['\\', '/']).next().filter(|s| !s.is_empty()) {
                if let Some(short_last) = short_last {
                    for name in [last.to_string(), short_last] {
                        push_bare(&mut patterns, name, USER_TOKEN);
                    }
                } else {
                    push_name(&mut patterns, last, USER_TOKEN);
                }
            }
        }
        if let Some(user) = user.filter(|u| !u.trim().is_empty()) {
            push_name(&mut patterns, user.trim(), USER_TOKEN);
        }
        if let Some(machine) = machine.filter(|m| !m.trim().is_empty()) {
            push_name(&mut patterns, machine.trim(), MACHINE_TOKEN);
        }
        patterns.sort_by(|a, b| b.text.len().cmp(&a.text.len()).then_with(|| a.text.cmp(&b.text)));
        patterns.dedup_by(|a, b| a.text == b.text);
        Self { patterns, names }
    }

    /// Removes every known name, and everything private by its shape, from one string. The same
    /// function serves the report, the zip and every error answer; callers must not write their
    /// own replacement.
    pub fn scrub(&self, input: &str) -> String {
        self.scrub_count(input).0
    }

    /// `scrub` plus the number of replacements it made. The bundle's `replaced` count comes
    /// from this, so the number on the card is a measurement and never a guess (#575).
    pub fn scrub_count(&self, input: &str) -> (String, u32) {
        let (mut out, mut count) = matchers::before_names(input);
        // Each pattern is a pass over the whole text, and most spellings are of a kind a log does
        // not have at all.
        let (encoded, doubled) = (out.contains('%'), out.contains(r"\\"));
        for pattern in &self.patterns {
            if (!encoded && pattern.text.contains('%')) || (!doubled && pattern.text.contains(r"\\")) {
                continue;
            }
            let (next, n) = replace_counted(&out, &pattern.text, pattern.token, pattern.bounded);
            out = next;
            count = count.saturating_add(n);
        }
        let (out, n) = matchers::after_names(&out, &self.names);
        (out, count.saturating_add(n))
    }

    /// True when there is nothing to remove (e.g. Windows gave no names at all).
    pub fn is_empty(&self) -> bool {
        self.patterns.is_empty()
    }
}

/// Adds the long name and its 8.3 form, both bounded to whole names.
fn push_name(patterns: &mut Vec<Pattern>, name: &str, token: &'static str) {
    for form in [name.to_string(), short_form(name)] {
        push_bare(patterns, form, token);
    }
}

/// A name on its own, unless replacing it would garble ordinary words.
fn push_bare(patterns: &mut Vec<Pattern>, name: String, token: &'static str) {
    // Two letters of another alphabet are a whole name and no log word.
    if (name.chars().count() >= 3 || !name.is_ascii()) && !COMMON_WORDS.iter().any(|w| name.eq_ignore_ascii_case(w)) {
        patterns.push(Pattern { text: name, token, bounded: true });
    }
}

/// Windows' 8.3 rule for a component: drop spaces, dots and invalid characters, keep the first
/// six characters, uppercase, then `~1`. `Luke Smith` becomes `LUKESM~1`.
fn short_form(component: &str) -> String {
    let head: String = component
        .chars()
        .filter(|c| {
            !c.is_whitespace()
                && !c.is_control()
                && !matches!(c, '.' | '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        })
        .take(6)
        .flat_map(char::to_uppercase)
        .collect();
    format!("{head}~1")
}

/// Asks Windows for the real short path. The first call sizes the buffer, the second fills it.
/// A missing path, a short-name-disabled volume or any API failure returns `None` and the caller
/// uses the rule above instead.
#[cfg(windows)]
fn short_path_runtime(path: &str) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetShortPathNameW;

    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let needed = GetShortPathNameW(PCWSTR(wide.as_ptr()), None);
        if needed == 0 {
            return None;
        }
        let mut buffer = vec![0u16; needed as usize + 1];
        let written = GetShortPathNameW(PCWSTR(wide.as_ptr()), Some(&mut buffer));
        if written == 0 || written > needed {
            return None;
        }
        let text = String::from_utf16_lossy(&buffer[..written as usize]);
        (!text.is_empty()).then_some(text)
    }
}

#[cfg(not(windows))]
fn short_path_runtime(_path: &str) -> Option<String> {
    None
}

/// Both slash directions for a path, with the long and the fallback short form of its last
/// component. When Windows gave a real short path it is used verbatim as another spelling.
fn spelling_variants(path: &str, real_short: Option<&str>) -> Vec<String> {
    let split = |p: &str| -> Vec<String> {
        p.split(['\\', '/']).filter(|s| !s.is_empty()).map(str::to_string).collect()
    };
    let components = split(path);
    let short_components = real_short.map(split);
    let mut variants = Vec::new();
    for separator in ['\\', '/'] {
        let sep = separator.to_string();
        variants.push(components.join(&sep));
        if let Some(short) = &short_components {
            if !short.is_empty() {
                variants.push(short.join(&sep));
            }
        } else if components.len() > 1 {
            let mut short = components.clone();
            if let Some(last) = short.last_mut() {
                *last = short_form(last);
            }
            variants.push(short.join(&sep));
        }
    }
    // The same paths as JSON escapes them and as a URL encodes them.
    for plain in std::mem::take(&mut variants) {
        if plain.contains('\\') {
            variants.push(plain.replace('\\', "\\\\"));
        }
        let parts: Vec<String> = plain.split(['\\', '/']).map(url_encoded).collect();
        // Either colon with any separator. Matching ignores case, so `%c3%ab` is covered.
        for separator in ["%5C", "%2F", "/"] {
            let joined = parts.join(separator);
            variants.push(joined.replace("%3A", ":"));
            variants.push(joined);
        }
        variants.push(plain);
    }
    variants.sort();
    variants.dedup();
    variants
}

fn url_encoded(part: &str) -> String {
    part.bytes()
        .map(|b| match b {
            b'-' | b'.' | b'_' | b'~' => char::from(b).to_string(),
            _ if b.is_ascii_alphanumeric() => char::from(b).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// A bare name is a whole token: the characters on either side are not letters or digits.
fn token_boundary(text: &str, start: usize, end: usize) -> bool {
    let before = text[..start].chars().next_back();
    let after = text.get(end..).and_then(|rest| rest.chars().next());
    !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
}

/// Where `needle` ends if it starts `hay`, in any case, é and я included.
fn match_len(hay: &str, needle: &str) -> Option<usize> {
    let mut rest = hay.chars();
    for want in needle.chars() {
        let got = rest.next()?;
        if got != want && !got.to_lowercase().eq(want.to_lowercase()) {
            return None;
        }
    }
    Some(hay.len() - rest.as_str().len())
}

/// Case-insensitive replace, optionally restricted to whole-token matches, with a count.
fn replace_counted(haystack: &str, needle: &str, replacement: &str, bounded: bool) -> (String, u32) {
    let Some(&first) = needle.as_bytes().first() else {
        return (haystack.to_string(), 0);
    };
    let bytes = haystack.as_bytes();
    let mut out = String::with_capacity(haystack.len());
    let (mut count, mut copied, mut at) = (0u32, 0, 0);
    while at < bytes.len() {
        // The cheap test first: this runs over whole log files, once per pattern.
        let may_start = if first.is_ascii() {
            bytes[at].eq_ignore_ascii_case(&first)
        } else {
            bytes[at] >= 0xc0
        };
        let end = may_start
            .then(|| match_len(&haystack[at..], needle))
            .flatten()
            .map(|len| at + len)
            .filter(|end| !bounded || token_boundary(haystack, at, *end));
        match end {
            Some(end) => {
                out.push_str(&haystack[copied..at]);
                out.push_str(replacement);
                count += 1;
                copied = end;
                at = end;
            }
            None => at += 1,
        }
    }
    out.push_str(&haystack[copied..]);
    (out, count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake() -> Scrubber {
        Scrubber::new(
            Some(concat!("C:\\", "Use", "rs\\Alice").to_string()),
            Some("Alice".to_string()),
            Some("ALICE-PC".to_string()),
        )
    }

    #[test]
    fn a_fake_profile_is_removed_in_every_spelling() {
        let scrubber = fake();
        let input = concat!(
            "from C:\\", "Use", "rs\\Alice\\Documents\\scenes.json ",
            "and C:/", "Use", "rs/alice/notes and C:\\", "Use", "rs\\ALICE~1\\logs ",
            "by ALICE on ALICE-PC",
        );
        let out = scrubber.scrub(input);
        assert!(!out.to_ascii_lowercase().contains("alice"), "{out}");
        assert!(!out.contains("ALICE-PC"), "{out}");
        assert!(out.contains(PROFILE_TOKEN), "{out}");
        assert!(out.contains(USER_TOKEN), "{out}");
        assert!(out.contains(MACHINE_TOKEN), "{out}");
    }

    #[test]
    fn the_counted_scrub_counts_every_replacement() {
        let (out, n) = fake().scrub_count(concat!(
            "C:\\", "Use", "rs\\Alice\\x and C:\\", "Use", "rs\\Alice\\y by ALICE-PC"
        ));
        assert!(!out.to_ascii_lowercase().contains("alice"), "{out}");
        assert!(n >= 3, "the two paths and the machine name were replaced: {n}");
    }

    #[test]
    fn an_empty_scrubber_leaves_the_text_alone() {
        let input = "Alice on alice-pc";
        assert_eq!(Scrubber::default().scrub(input), input);
        assert_eq!(Scrubber::default().scrub_count(input), (input.to_string(), 0));
    }

    // The nine original scrubber tests, restored in the move (P8).
    #[test]
    fn a_device_name_in_free_text_is_scrubbed_too() {
        let out = fake().scrub(concat!("ALICE-PC keyboard (C:/", "Use", "rs/ALICE~1/device)"));
        assert_eq!(out, "<machine> keyboard (<profile>/device)");
    }

    #[test]
    fn case_and_slash_variants_do_not_need_a_matching_case() {
        let out = fake().scrub(concat!("c:/", "USERS/alice on alice-pc"));
        assert!(!out.to_ascii_lowercase().contains("alice"), "{out}");
        assert!(!out.to_ascii_lowercase().contains("alice-pc"), "{out}");
    }

    #[test]
    fn a_short_name_with_a_space_is_scrubbed() {
        let scrubber = Scrubber::new(
            Some(concat!("C:\\", "Use", "rs\\Luke Smith").into()),
            Some("Luke Smith".into()),
            None,
        );
        let out = scrubber.scrub(concat!("in C:\\", "Use", "rs\\LUKESM~1\\notes"));
        assert!(!out.contains("LUKESM"), "the real 8.3 name survived: {out}");
        assert!(out.contains(PROFILE_TOKEN), "{out}");
    }

    #[test]
    fn the_real_short_path_is_used_exactly_when_windows_gives_one() {
        let scrubber = Scrubber::with_short(
            Some(concat!("C:\\", "Use", "rs\\Luke Smith").into()),
            None,
            None,
            Some(concat!("C:\\", "Use", "rs\\LUKESM~2").into()),
        );
        let out = scrubber.scrub(concat!(
            "at C:/", "Use", "RS/LUKESM~2/notes and C:\\", "Use", "rs\\LUKESM~1\\old"
        ));
        assert!(!out.contains("LUKESM~2"), "{out}");
        assert!(out.contains(PROFILE_TOKEN), "{out}");
        // Not this profile, so it goes as any other folder does.
        assert!(out.ends_with(PATH_TOKEN), "{out}");
    }

    #[test]
    fn the_fallback_follows_the_windows_naming_rule() {
        assert_eq!(short_form("Luke Smith"), "LUKESM~1");
        assert_eq!(short_form("John.Doe"), "JOHNDO~1");
        assert_eq!(short_form("Ed"), "ED~1");
    }

    #[test]
    fn a_domain_suffixed_profile_folder_leaves_no_suffix_behind() {
        let scrubber = Scrubber::new(
            Some(concat!("C:\\", "Use", "rs\\Luke.SMITH").to_string()),
            Some("Luke".to_string()),
            None,
        );
        let out = scrubber.scrub("Luke.SMITH pad, and Luke alone");
        assert_eq!(out, "<user> pad, and <user> alone");
    }

    #[test]
    fn bare_names_only_match_whole_names() {
        let scrubber = Scrubber::new(None, Some("Edo".into()), Some("RIG".into()));
        let out = scrubber.scrub("Edouard rigged Edo RIG");
        assert_eq!(out, "Edouard rigged <user> <machine>");
        let with_path = Scrubber::new(Some(concat!("C:\\", "Use", "rs\\Ed").into()), None, None);
        assert!(with_path.scrub(concat!("C:\\", "Use", "rs\\Ed\\notes")).contains(PROFILE_TOKEN));
    }

    #[test]
    fn a_device_id_in_error_text_becomes_the_device() {
        let out = scrub_device_ids("the device openrgb:SERIAL-42 refused, and hid:VID_1234 too");
        assert_eq!(out, "the device the device refused, and the device too");
        assert!(!out.contains("SERIAL-42") && !out.contains("VID_1234"), "{out}");
    }

    #[test]
    fn ids_are_taken_whole_in_every_wire_shape() {
        let forms = [
            "device=openrgb:ABC",
            "[openrgb:ABC]",
            "id=\"hid:VID_1234&PID_5678\"",
            "royuan:3151:4015 refused",
            "untested:ABC-kb refused",
            "openrgb:ABC.",
            "openrgb:ABC",
            "openrgb:ABC; next",
        ];
        for form in forms {
            let out = scrub_device_ids(form);
            assert!(!out.contains("ABC"), "{form} -> {out}");
            assert!(!out.contains("3151:4015"), "{form} -> {out}");
            assert!(!out.contains("VID_1234"), "{form} -> {out}");
        }
        assert_eq!(scrub_device_ids("royuan:3151:4015 refused"), "the device refused");
        assert_eq!(scrub_device_ids("openrgb:ABC."), "the device.");
        assert_eq!(scrub_device_ids("This driver is untested: try it"), "This driver is untested: try it");
        assert_eq!(scrub_device_ids("openrgb:ABC"), "the device");
        assert_eq!(scrub_device_ids("failed on openrgb:ABC: timeout"), "failed on the device: timeout");
        assert_eq!(scrub_device_ids("openrgb:ABC:"), "the device:");
    }

    /// The `NAME` and value of a same-file `const NAME: &str = "value";`.
    fn string_const(line: &str) -> Option<(String, String)> {
        let at = line.find("const ")?;
        let rest = &line[at + "const ".len()..];
        let name = rest[..rest.find(':')?].trim().to_string();
        let value = rest[rest.find('=')? + 1..].trim_start().strip_prefix('"')?;
        Some((name, value.split('"').next()?.to_string()))
    }

    /// Replaces `{CONST}` references in a `DeviceId(format!("..."))` literal with same-file consts.
    fn expand_consts(literal: &str, consts: &std::collections::BTreeMap<String, String>) -> String {
        let mut out = literal.to_string();
        for (name, value) in consts {
            out = out.replace(&format!("{{{name}}}"), value);
        }
        out
    }

    /// One source line's production DeviceIds: literal prefixes and `{CONST}:` references.
    fn prefixes_on_line(
        line: &str,
        consts: &std::collections::BTreeMap<String, String>,
        found: &mut std::collections::BTreeSet<String>,
    ) {
        for marker in ["DeviceId(format!(\"", "DeviceId(\""] {
            if let Some(i) = line.find(marker) {
                let literal = line[i + marker.len()..].split('"').next().unwrap_or("");
                let expanded = expand_consts(literal, consts);
                if let Some((prefix, _)) = expanded.split_once(':') {
                    let prefix = prefix.trim_end_matches(':');
                    if !prefix.is_empty()
                        && prefix.chars().all(|c| {
                            c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_'
                        })
                    {
                        found.insert(prefix.to_string());
                    }
                }
            }
        }
    }

    /// The source with comments and string and char literals taken out, line breaks kept, so a
    /// `"{"` cannot shift the brace depth (K3).
    fn code_only(text: &str) -> String {
        let chars: Vec<char> = text.chars().collect();
        let len = chars.len();
        let ident = |c: char| c.is_alphanumeric() || c == '_';
        let mut out = String::with_capacity(text.len());
        let mut i = 0;
        while i < len {
            let c = chars[i];
            let next = chars.get(i + 1).copied();
            // Where the comment or literal that starts here ends.
            let end = if c == '/' && next == Some('/') {
                Some((i..len).find(|&j| chars[j] == '\n').unwrap_or(len))
            } else if c == '/' && next == Some('*') {
                Some((i + 3..len).find(|&j| chars[j - 1] == '*' && chars[j] == '/').map_or(len, |j| j + 1))
            } else if c == 'r' && (i == 0 || chars[i - 1] == 'b' || !ident(chars[i - 1])) {
                let hashes = chars[i + 1..].iter().take_while(|&&h| h == '#').count();
                let quote = i + 1 + hashes;
                (chars.get(quote) == Some(&'"')).then(|| {
                    let closes = |j: usize| {
                        chars[j] == '"' && chars[j + 1..].iter().take_while(|&&h| h == '#').count() >= hashes
                    };
                    (quote + 1..len).find(|&j| closes(j)).map_or(len, |j| j + 1 + hashes)
                })
            } else if c == '"' {
                let mut j = i + 1;
                while j < len && chars[j] != '"' {
                    j += if chars[j] == '\\' { 2 } else { 1 };
                }
                Some((j + 1).min(len))
            } else if c == '\'' && next == Some('\\') {
                Some((i + 3..len).find(|&j| chars[j] == '\'').map_or(len, |j| j + 1))
            } else if c == '\'' && chars.get(i + 2) == Some(&'\'') {
                Some(i + 3)
            } else {
                None // code, or the quote of a lifetime
            };
            match end {
                Some(end) => {
                    out.extend(chars[i..end].iter().filter(|&&ch| ch == '\n'));
                    i = end;
                }
                None => {
                    out.push(c);
                    i += 1;
                }
            }
        }
        out
    }

    /// Scans one file, skipping only items marked `#[cfg(test)]` (a `mod` or `fn` block, brace
    /// matched), so a `#[cfg(test)]` early in a file cannot hide the production ids after it (H3).
    fn production_prefixes(text: &str) -> std::collections::BTreeSet<String> {
        use std::collections::{BTreeMap, BTreeSet};
        let consts: BTreeMap<String, String> = text.lines().filter_map(string_const).collect();
        let mut found = BTreeSet::new();
        enum State {
            Normal,
            Pending,
            Seeking,
            Skipping(usize),
        }
        /// Where a test item stands after a line of its head: inside its block, over (a block
        /// closed on the line, or a braceless `mod x;`), or still before its `{`.
        fn after_head(code: &str, opens: usize, closes: usize) -> State {
            if opens > closes {
                State::Skipping(opens - closes)
            } else if opens > 0 || code.trim_end().ends_with(';') {
                State::Normal
            } else {
                State::Seeking // a signature that spans lines
            }
        }
        let mut state = State::Normal;
        let code = code_only(text);
        for (line, code) in text.lines().zip(code.split('\n')) {
            let trimmed = code.trim_start();
            let opens = code.matches('{').count();
            let closes = code.matches('}').count();
            match state {
                State::Normal => match trimmed.strip_prefix("#[cfg(test)]") {
                    Some(rest) if rest.trim().is_empty() => state = State::Pending,
                    Some(rest) => state = after_head(rest, opens, closes),
                    None => prefixes_on_line(line, &consts, &mut found),
                },
                State::Pending => {
                    if trimmed.trim_end().is_empty() || trimmed.starts_with('#') {
                        continue; // a comment, or another attribute on the same test item
                    }
                    let is_test_item = trimmed.starts_with("mod ")
                        || trimmed.starts_with("fn ")
                        || trimmed.starts_with("async fn ")
                        || trimmed.starts_with("pub fn ")
                        || trimmed.starts_with("pub async fn ");
                    if !is_test_item {
                        state = State::Normal;
                        prefixes_on_line(line, &consts, &mut found);
                    } else {
                        state = after_head(trimmed, opens, closes);
                    }
                }
                State::Seeking => state = after_head(trimmed, opens, closes),
                State::Skipping(depth) => {
                    // Net depth, so a line like `} else {` does not end the test block early.
                    let depth = (depth + opens).saturating_sub(closes);
                    state = if depth == 0 { State::Normal } else { State::Skipping(depth) };
                }
            }
        }
        found
    }

    #[test]
    fn every_adapter_prefix_in_the_adapters_is_scrubbed() {
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let roots = [crates.join("canvas-adapters/src"), crates.join("canvas-daemon/src")];
        let mut found = std::collections::BTreeSet::new();
        fn walk(dir: &std::path::Path, found: &mut std::collections::BTreeSet<String>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, found);
                } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                    found.extend(production_prefixes(&std::fs::read_to_string(&path).unwrap()));
                }
            }
        }
        for root in &roots {
            walk(root, &mut found);
        }
        // `fake` appears only in test-only DeviceIds, which still reach error text through the
        // fakes; `cpu` is a fan source name, never a DeviceId. Both stay explicit (H3).
        found.insert("fake".to_string());
        found.insert("cpu".to_string());
        // Prove the scan sees the three const/literal shapes that regressed before.
        for required in ["openrgb", "ring", "eightbitdo-ultimate-2", "chione", "royuan", "attack-shark-x6"] {
            assert!(found.contains(required), "the guard did not find {required} in source");
        }
        for prefix in found {
            assert!(ADAPTER_PREFIXES.contains(&prefix.as_str()), "missing adapter prefix {prefix:?}");
        }
    }

    #[test]
    fn a_braceless_test_item_does_not_hide_the_lines_after_it() {
        for item in ["#[cfg(test)]\nmod x;\n", "#[cfg(test)] mod x;\n"] {
            let text = format!("{item}fn real(id: &str) -> DeviceId {{ DeviceId(format!(\"openrgb:{{id}}\")) }}\n");
            assert!(production_prefixes(&text).contains("openrgb"), "{item:?}");
        }
    }

    #[test]
    fn a_brace_inside_a_test_literal_does_not_hide_the_lines_after_it() {
        let text = r##"#[cfg(test)]
fn only_in_tests<'a>(name: &'a str) {
    let open = "{";
    let more = ('{', '\'', "\"{", r#"{"#); // {
    /* { */
    let id = DeviceId("testonly:1".into());
}
fn real() -> DeviceId { DeviceId("openrgb:1".into()) }
"##;
        let found = production_prefixes(text);
        assert!(found.contains("openrgb"));
        assert!(!found.contains("testonly"));
    }

    #[test]
    fn a_cfg_test_block_does_not_hide_a_later_openrgb_id() {
        // The early `#[cfg(test)] fn moved` in openrgb.rs must not hide `openrgb:{fingerprint}`.
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let text = std::fs::read_to_string(crates.join("canvas-adapters/src/openrgb.rs")).unwrap();
        assert!(production_prefixes(&text).contains("openrgb"));
    }

    fn hides(scrubber: &Scrubber, input: &str, expected: &str) {
        assert_eq!(scrubber.scrub(input), expected);
    }

    fn kept(line: &str) {
        hides(&fake(), line, line);
    }

    #[test]
    fn emails_are_replaced_without_touching_version_tags() {
        hides(&fake(), "contact alice.smith+test@example.org v0.25.1.", "contact <email> v0.25.1.");
        hides(&fake(), "from анна@почта.рф, to <bob@mail.co.uk>", "from <email>, to <<email>>");
        kept("cargo pkg@1.2.3 loaded tile@2x.png and @System32\\drivers,-1");
    }

    #[test]
    fn non_loopback_ips_are_replaced_and_loopback_and_versions_survive() {
        hides(
            &fake(),
            "peer 192.168.1.42 and fe80::1ff:fe23:4567:890a on 127.0.0.1:9430 ::1 v10.0.26300",
            "peer <ip> and <ip> on 127.0.0.1:9430 ::1 v10.0.26300",
        );
        hides(&fake(), "[fe80::1%12]:9430 and fd00::2.", "[<ip>]:9430 and <ip>.");
        hides(&fake(), "2001:db8:0:1:2:3:4:5 via ::ffff:10.0.0.7", "<ip> via <ip>");
        hides(&fake(), "addr=10.0.0.5:6742: refused", "addr=<ip>:6742: refused");
    }

    #[test]
    fn mac_addresses_are_replaced() {
        hides(&fake(), "adapter AA:BB:CC:DD:EE:FF and 11-22-33-44-55-66", "adapter <mac> and <mac>");
        hides(&fake(), "ble:e4:17:d8:0a:1b:2c, mac:AA:BB:CC:DD:EE:FF.", "ble:<mac>, mac:<mac>.");
    }

    #[test]
    fn paths_outside_profile_are_replaced_and_allowlisted_roots_survive() {
        hides(
            &fake(),
            r"opened D:\AliceWork\secret.html and C:/Users/Other/file.txt and C:\Program Files\canvas-rgb\openrgb\OpenRGB.exe",
            r"opened <path> and <path> and C:\Program Files\canvas-rgb\openrgb\OpenRGB.exe",
        );
        hides(&fake(), r#"{"dir":"E:\\Bob Stuff\\a b","n":1}"#, r#"{"dir":"<path>","n":1}"#);
        hides(&fake(), r"skipped path=D:\Bob Jones\fx.html error=Access is denied. (os error 5)", "skipped path=<path> error=Access is denied. (os error 5)");
        hides(&fake(), r"could not read D:\Bob Jones\my fx.html because it is busy", "could not read <path> because it is busy");
        hides(&fake(), r"D:\Bob's Files (old)\x\y: not found", "<path>: not found");
        hides(&fake(), r"open 'D:\Bob\a.txt' failed (D:\Bob) os error", "open '<path>' failed (<path>) os error");
        hides(&fake(), r"\\nas\Bob Share\a.txt: denied; file:///D:/Bob/a.html", "<path>: denied; file:///<path>");
        kept(r"pipe \\.\pipe\canvas-rgb-svc and \\?\hid#x, URL https://example.org/a/b at C:\ now");
        kept(r#"path=C:\ProgramData\canvas-rgb\logs\canvas-rgb-svc.log exe=C:\Windows\System32\cmd.exe at "C:\\Program Files\\PawnIO\\x.sys""#);
    }

    #[test]
    fn json_escaped_and_url_encoded_profile_paths_are_replaced() {
        let input = concat!(r#"{"p":"C:\\"#, "Use", r#"rs\\Alice\\a.txt"} C%3A%5CUsers%5CAlice%5Cb.txt c%3a%2fusers%2falice"#);
        hides(&fake(), input, r#"{"p":"<profile>\\a.txt"} <profile>%5Cb.txt <profile>"#);
        let spaced = Scrubber::new(Some(r"C:\Users\Zoë Lee".into()), None, None);
        hides(&spaced, "file:///C:/Users/Zo%C3%AB%20Lee/a.html", "file:///<profile>/a.html");
    }

    #[test]
    fn non_ascii_username_is_scrubbed_regardless_of_case() {
        let scrubber = Scrubber::new(Some(r"C:\Users\Анна".into()), Some("Анна".into()), None);
        hides(&scrubber, r"user анна and АННА at c:\users\АННА\x, not Аннап", r"user <user> and <user> at <profile>\x, not Аннап");
        let scrubber = Scrubber::new(None, Some("José".into()), None);
        hides(&scrubber, "JOSÉ and josé", "<user> and <user>");
    }

    #[test]
    fn short_and_stopword_usernames_do_not_mangle_logs() {
        let scrubber = Scrubber::new(Some(r"C:\Users\in".into()), Some("in".into()), Some("PC".into()));
        hides(&scrubber, r"logged in on PC at C:\Users\in\file", r"logged in on PC at <profile>\file");
    }

    #[test]
    fn user_sids_are_replaced_and_well_known_sids_survive() {
        hides(
            &fake(),
            "owner S-1-5-21-123456-7890-1111-1001 vs S-1-5-18, S-1-5-32-544 and S-1-12-1-22-33.",
            "owner <sid> vs S-1-5-18, S-1-5-32-544 and <sid>.",
        );
    }

    #[test]
    fn audio_device_names_and_endpoint_ids_are_hidden() {
        hides(
            &fake(),
            "the audio capture opened Anna's AirPods (2) ({0.0.0.00000000}.{deadbeef-1234}): 48000 Hz, 2 channels",
            "the audio capture opened <audio-device>: 48000 Hz, 2 channels",
        );
        hides(
            &fake(),
            r#"WARN the audio capture could not open the resolved source requested=Some(Endpoint { id: "{0.0.1.00000000}.{ab-12}", flow: Capture, name_hint: "Anna \"A\" Mic" }) endpoint="x" name="Anna's Mic""#,
            r#"WARN the audio capture could not open the resolved source requested=Some(Endpoint { id: "<audio-device>", flow: Capture, name_hint: "<audio-device>" }) endpoint="x" name=<audio-device>"#,
        );
        hides(&fake(), "name_hint = \"Anna's AirPods\"\nflow = \"render\"\n", "name_hint = \"<audio-device>\"\nflow = \"render\"\n");
        hides(&fake(), "name_hint = 'Anna \"A\"'", "name_hint = '<audio-device>'");
        hides(&fake(), r#"{"name_hint":"Anna's","kind":"endpoint"}"#, r#"{"name_hint":"<audio-device>","kind":"endpoint"}"#);
        kept("the audio capture opened the resolved source name=\"none\"");
        kept("scene = \"Evening\" name=\"Desk strip\"");
    }

    #[test]
    fn a_name_or_email_inside_another_path_does_not_keep_the_rest_of_it() {
        let s = fake();
        hides(&s, r"D:\Alice\secret\x.html", "<path>");
        hides(&s, r"\\nas\Alice\secret.txt and \\ALICE-PC\share\x.txt", "<path> and <path>");
        hides(&s, r"D:\bob@example.org\notes\a b.txt, E:\x\bob@example.org\y", "<path>, <path>");
        hides(&s, r"D:\(private)\x.txt and D:\'quoted\y", "<path> and <path>");
    }

    #[test]
    fn a_dot_or_an_apostrophe_inside_a_name_does_not_end_the_path() {
        let s = fake();
        hides(&s, r"D:\Clients\Dr.Smith divorce papers.html", "<path>");
        hides(&s, r"D:\James' Files\x\y.html: denied", "<path>: denied");
        hides(&s, r"'D:\Bob's Files\a.txt' failed", "'<path>' failed");
    }

    #[test]
    fn a_server_name_in_any_alphabet_and_after_any_mark_is_a_path() {
        let s = fake();
        hides(&s, r"\\büro-pc\share\a.txt", "<path>");
        hides(&s, r"\\Сервер\share", "<path>");
        for before in ["`", "path:", "found,", r"line\n"] {
            hides(&s, &format!(r"{before}\\nas\share\a.txt"), &format!("{before}<path>"));
        }
    }

    #[test]
    fn an_extended_length_unc_path_is_a_path() {
        hides(&fake(), r"\\?\UNC\nas\share\a.txt", "<path>");
        hides(&fake(), r#"{"p":"\\\\?\\UNC\\nas\\share"}"#, r#"{"p":"<path>"}"#);
    }

    #[test]
    fn a_two_letter_name_in_another_alphabet_is_still_hidden() {
        let scrubber = Scrubber::new(None, Some("王伟".into()), None);
        hides(&scrubber, "owner 王伟 here", "owner <user> here");
    }

    #[test]
    fn a_crash_location_keeps_the_part_that_names_no_person() {
        let s = fake();
        hides(
            &s,
            r"panicked location=C:\Users\runneradmin\.cargo\registry\src\index.crates.io-1949cf8c6b5b557f\tokio-1.44.0\src\runtime\x.rs:12:5",
            r"panicked location=<path>\.cargo\registry\src\index.crates.io-1949cf8c6b5b557f\tokio-1.44.0\src\runtime\x.rs:12:5",
        );
        hides(&s, r"at D:\Bob Jones\.rustup\toolchains\stable\lib\rustlib\src\rust\library\core\src\option.rs:2013", r"at <path>\rustlib\src\rust\library\core\src\option.rs:2013");
        hides(&s, "at C:/Users/bob/rust/rustc/9fc6b43126469e3858e2fe86cafb4f0fd5068869/library/std/src/panicking.rs:1", "at <path>/rustc/9fc6b43126469e3858e2fe86cafb4f0fd5068869/library/std/src/panicking.rs:1");
        kept("at /rustc/9fc6b43126469e3858e2fe86cafb4f0fd5068869/library/core/src/panicking.rs:75:14");
    }

    #[test]
    fn program_files_and_windows_stay_readable_in_every_spelling() {
        for line in [
            r"held by pid 4321 (C:\Program Files\nodejs\node.exe), pid 4 (C:\Windows\explorer.exe)",
            r"C:\Program Files (x86)\SignalRGB\x.dll c:/PROGRAM FILES/SignalRGB C:\PROGRA~1\nodejs C:\PROGRA~2\a",
            r#""C:\\Program Files\\nodejs\\node.exe" \\?\C:\Windows\SystemTemp\canvas-rgb-setup.tmp"#,
            "file:///C:/Program%20Files/nodejs/a.js and C%3A%5CWindows%5CSystem32%5Ccmd.exe",
        ] {
            kept(line);
        }
    }

    #[test]
    fn a_hidden_program_keeps_its_file_name_and_private_windows_folders_are_hidden() {
        let s = fake();
        hides(&s, r"held by pid 4321 (D:\tools\Bob Stuff\bun.exe), pid 9 (E:\a\Node.EXE)", r"held by pid 4321 (<path>\bun.exe), pid 9 (<path>\Node.EXE)");
        hides(&s, r"C:\Windows\Temp\abc\x.log: denied", "<path>: denied");
        hides(&s, r"C:\WINDOWS\ServiceProfiles\LocalService\y.txt and C:\Windows\SERVIC~1\a", "<path> and <path>");
        hides(&s, r"C:\Windows\Temp\abc\setup.exe", r"<path>\setup.exe");
        hides(&s, r"C:\Program Files\AliceTools\a.txt", r"C:\Program Files\<user>\a.txt");
        let short = Scrubber::new(Some(r"C:\Users\ed".into()), Some("ed".into()), None);
        hides(&short, r"C:\Program Files\ed\a.txt edited", r"C:\Program Files\<user>\a.txt edited");
    }

    #[test]
    fn brackets_quotes_and_equals_signs_in_folder_names_do_not_show_the_rest() {
        let s = fake();
        hides(&s, r"D:\x\James' stuff\diary.txt", "<path>");
        hides(&s, r"'D:\James' stuff\diary.txt' failed", "'<path>' failed");
        hides(&s, r"D:\a\1) Bob\y.txt: denied", "<path>: denied");
        hides(&s, r"D:\Backups\my secret=1\f", "<path>");
        hides(&s, r"D:\a] b} c\y", "<path>");
    }

    /// The shapes the code writes keep their facts.
    #[test]
    fn real_log_line_shapes_keep_their_facts() {
        let s = fake();
        for (line, want) in [
            (r"a.toml did not parse path=D:\x\a.toml error=TOML parse error at line 1, column 2", "a.toml did not parse path=<path> error=TOML parse error at line 1, column 2"),
            (r"could not read path=D:\x y\a.json: The system cannot find the file specified. (os error 2)", "could not read path=<path>: The system cannot find the file specified. (os error 2)"),
            (r"leaving it alone staged=D:\x\canvas-rgb-setup.exe", r"leaving it alone staged=<path>\canvas-rgb-setup.exe"),
            (r"the update marker names a folder tmp=D:\x\t written=4 started=5", "the update marker names a folder tmp=<path> written=4 started=5"),
            (r"a user effect was loaded path=D:\fx\a.html id=html:a", "a user effect was loaded path=<path> id=html:a"),
            (r"port 9430 (D:\a\node.exe), url https://example.org/x", r"port 9430 (<path>\node.exe), url https://example.org/x"),
            (r"[D:\a b\c] then {D:\d}", "[<path>] then {<path>}"),
            (r"copied it aside path=D:\a\s.json copy=D:\a\s.bak", "copied it aside path=<path> copy=<path>"),
        ] {
            hides(&s, line, want);
        }
    }

    #[test]
    fn encoded_and_forward_slash_spellings_are_hidden_and_web_addresses_are_not() {
        let s = Scrubber::new(Some(r"C:\Users\Anna Lee".into()), Some("Anna Lee".into()), None);
        hides(&s, "file:///c%3A/Users/Anna%20Lee/a", "file:///<profile>/a");
        let z = Scrubber::new(Some(r"C:\Users\Zoë".into()), None, None);
        hides(&z, "C:%5CUsers%5CZo%c3%ab", "<profile>");
        hides(&s, "open //nas/Bob Smith/a.mp4", "open <path>");
        hides(&s, "file://nas/Bob/a.html", "file:<path>");
        hides(&s, "src=D%3A%5CBob%5Ca.txt&x=1 and D%3a%2fBob", "src=<path>&x=1 and <path>");
        hides(&s, "mail o'brien@example.com or 'bob@example.com'", "mail <email> or '<email>'");
        for line in [
            "https://example.org/a//b and http://nas/x and ws://127.0.0.1:9430/s",
            "// a comment, a//b, /// doc/x",
        ] {
            hides(&s, line, line);
        }
    }

    #[test]
    fn a_version_after_a_product_word_is_not_an_address() {
        for line in ["AMD Chipset 6.10.22.027", "SignalRGB 2.5.51.0", "OpenRGB 0.9.100.12", "v 1.2.30.4"] {
            kept(line);
        }
        hides(&fake(), "peer 192.168.1.20", "peer <ip>");
    }

    /// A scanner that reads the rest of the text at every character would not finish this.
    #[test]
    fn long_runs_of_one_mark_are_read_once() {
        let s = fake();
        for unit in ["\\", "/", ")", "\\)", ":", "'"] {
            for head in ["hid:", "openrgb:", "D:\\a", "x "] {
                let line = format!("{head}{}", unit.repeat(200_000));
                std::hint::black_box(s.scrub(&line));
                std::hint::black_box(scrub_device_ids(&line));
            }
        }
    }

    #[test]
    fn a_device_id_that_looks_like_an_address_is_left_whole() {
        for id in ["openrgb:AA:BB:CC:DD:EE:FF-SERIAL99", "hid:192.168.1.20-SERIAL99", "usb:S-1-5-21-1-2-SERIAL99"] {
            let line = format!("{id} failed");
            let out = fake().scrub(&line);
            assert_eq!(out, line);
            assert_eq!(scrub_device_ids(&out), "the device failed");
        }
    }

    /// Text in any alphabet right after any mark: nothing may be cut inside a letter.
    #[test]
    fn no_mark_followed_by_another_alphabet_stops_the_scrubber() {
        let s = fake();
        let marks = [" ", "(", ")", "[", "]", "{", "}", "'", "\"", "=", " x=", "\\", "/", ":", ".", "%", "@", "<", "-"];
        for head in ["", "D:\\a", "(D:\\a\\b)", "'D:\\Bob'", "\\\\nas\\x", "//nas/x", "hid:", "name_hint", "C%3A%5C", "S-1-5-21-1-", "10.0.0.", "fe80::", "a@"] {
            for first in marks {
                for second in marks {
                    std::hint::black_box(s.scrub(&format!("{head}{first}é{second}я {head}{first}{second}é")));
                }
            }
        }
    }

    #[test]
    fn uppercase_adapter_prefix_is_scrubbed() {
        assert_eq!(scrub_device_ids("OPENRGB:SERIAL-99 failed"), "the device failed");
    }

    #[test]
    fn real_log_lines_stay_readable() {
        for line in [
            "2026-12-27T06:01:02.123456Z  INFO canvas_daemon::capture::audio: the API is listening address=127.0.0.1:9430",
            "Windows: Windows 11 Home 10.0.26300.1; Graphics card: NVIDIA (driver 32.0.15.6094)",
            "driver version 1.0.0.0, firmware: 2.0.5.1, fw=3.1.0.2, v1.2.3.4",
            "ZEUS CAST 2.4.2.2 pump display; only `C:\\`, `D:\\`) are listed",
            r#"%ProgramData%\\canvas-rgb\\fans.toml {app}\\installer\\a.ps1 <profile>\\AppData\\x.log"#,
            r#""C:\\Windows\\System32\\cmd.exe" C:\\ProgramData\\canvas-rgb\\logs"#,
            "frame 01:02:03 at 16:9, id 3151:4015, bytes 0a 1b 2c, dump 01:02:03:04:05:06:07:08",
            "canvas_daemon::capture: std::io::Error add::de cafe::babe d3d::D3D11 ::",
            "the mask is 0.0.0.0, localhost, 127.0.0.53",
            "guid {4d1e55b2-f16f-11cf-88cb-001111000030} build 0.25.1",
        ] {
            kept(line);
        }
    }

    #[test]
    fn the_new_replacements_are_counted() {
        let (_, n) = fake().scrub_count("a@b.org 10.1.1.1 AA:BB:CC:DD:EE:FF S-1-5-21-1-2 D:\\x\\y");
        assert_eq!(n, 5);
    }
}
