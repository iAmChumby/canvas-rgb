//! A lenient parser for SignalRGB-format effect files.
//!
//! SignalRGB effect files are small HTML documents that follow a fixed shape: a `<head>`
//! with a `<title>`, a `<meta description>` and one `<meta property=... label=... type=...>`
//! per property, a `<body>` with a `<canvas id=... width=... height=...>`, and one or more
//! inline `<script>` blocks that are the program.
//!
//! A full HTML5 parser would be overkill and would pull a large dependency tree into a
//! crate that must stay lean. This scanner only looks at the tags it needs and treats
//! everything else as text.

/// One parsed `<meta property=...>` element, with its attributes.
#[derive(Debug, Clone, Default)]
pub struct MetaTag {
    pub attrs: Vec<(String, String)>,
}

impl MetaTag {
    /// Attribute lookup is case-insensitive, as in HTML.
    pub fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Everything the runtime needs from an effect file.
#[derive(Debug, Clone, Default)]
pub struct ParsedEffect {
    pub title: Option<String>,
    pub description: Option<String>,
    /// The property metas, in document order.
    pub metas: Vec<MetaTag>,
    /// Inline script bodies, in document order.
    pub scripts: Vec<String>,
    /// The `<meta thumbnail ...>` tag, when the file has one: how its library tile is rendered.
    pub thumbnail: Option<MetaTag>,
    /// The canvas element's attributes (`id`, `width`, `height`).
    pub canvas: Option<MetaTag>,
}

/// Scans an effect file. Never fails: a file with no recognizable structure yields an
/// empty `ParsedEffect` and the caller reports a parse error.
pub fn parse(html: &str) -> ParsedEffect {
    let mut out = ParsedEffect::default();
    let bytes = html.as_bytes();
    let mut i = 0usize;

    while i < bytes.len() {
        // Find the next '<'. Text outside tags is ignored.
        let Some(tag_start) = memchr(bytes, b'<', i) else { break };
        // Comments, doctypes and CDATA are skipped wholesale.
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
        // The end of the tag: '>' not inside a quoted attribute value.
        let Some(tag_end) = find_tag_end(bytes, tag_start) else { break };
        let raw = &html[tag_start + 1..tag_end];
        i = tag_end + 1;

        let Some(name) = tag_name(raw) else {
            // A closing tag or an unparsable one.
            continue;
        };
        let lower = name.to_ascii_lowercase();

        match lower.as_str() {
            "title" => {
                let (text, next) = read_text_until(html, i, "title");
                if out.title.is_none() && !text.trim().is_empty() {
                    out.title = Some(text.trim().to_string());
                }
                i = next;
            }
            "meta" => {
                let attrs = parse_attrs(raw);
                let tag = MetaTag { attrs };
                if tag.attr("property").is_some() {
                    out.metas.push(tag);
                } else if tag.attr("thumbnail").is_some() {
                    if out.thumbnail.is_none() {
                        out.thumbnail = Some(tag);
                    }
                } else if out.description.is_none() {
                    if let Some(d) = tag.attr("description") {
                        if !d.trim().is_empty() {
                            out.description = Some(d.trim().to_string());
                        }
                    }
                }
            }
            "canvas" => {
                if out.canvas.is_none() {
                    out.canvas = Some(MetaTag { attrs: parse_attrs(raw) });
                }
            }
            "script" => {
                // Inline script only: a `src` script has no body here.
                let attrs = parse_attrs(raw);
                let has_src = attrs.iter().any(|(k, _)| k.eq_ignore_ascii_case("src"));
                let (body, next) = read_text_until(html, i, "script");
                if !has_src {
                    out.scripts.push(body);
                }
                i = next;
            }
            _ => {}
        }
    }

    out
}

/// The work the effect-file scanner does, for the tests that measure it (#643, #667).
///
/// Test-only: the product never reads it. A close-tag search reports every byte it examines,
/// and a whole-file copy reports every byte it writes, so a scan that is quadratic in the file
/// length reads as quadratic whichever step copies or re-reads.
#[cfg(test)]
pub(crate) mod scan_work {
    use std::cell::Cell;

    /// What one measured stretch of scanning did.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub struct Work {
        /// Bytes examined by close-tag searches, plus bytes copied.
        pub bytes: usize,
        /// Searches that began behind the start of an earlier search.
        pub backwards: usize,
    }

    thread_local! {
        static BYTES: Cell<usize> = const { Cell::new(0) };
        static LAST_START: Cell<usize> = const { Cell::new(usize::MAX) };
        static BACKWARDS: Cell<usize> = const { Cell::new(0) };
    }

    /// Records `bytes` of scan work: a byte position examined by a search, or a byte copied.
    pub fn add(bytes: usize) {
        BYTES.with(|counter| counter.set(counter.get() + bytes));
    }

    /// Records where a close-tag search began, and counts it when that is behind the last one.
    pub fn start(at: usize) {
        LAST_START.with(|last| {
            let previous = last.replace(at);
            if previous != usize::MAX && at < previous {
                BACKWARDS.with(|backwards| backwards.set(backwards.get() + 1));
            }
        });
    }

    /// Takes the work measured since the last call and resets it.
    pub fn take() -> Work {
        LAST_START.with(|last| last.set(usize::MAX));
        Work {
            bytes: BYTES.with(|bytes| bytes.replace(0)),
            backwards: BACKWARDS.with(|backwards| backwards.replace(0)),
        }
    }
}

/// The text content of the element that starts at `from`, and the position just past its
/// matching close tag (or the end of the file when the element never closes).
///
/// The close tag is searched once, forward from `from`, with a case-insensitive byte compare.
/// The scanner calls this once per `<title>` or `<script>` tag, so a file of N tags costs one
/// pass over the file instead of N passes (#667).
fn read_text_until(html: &str, from: usize, tag: &str) -> (String, usize) {
    #[cfg(test)]
    scan_work::start(from);
    let bytes = html.as_bytes();
    let close = format!("</{tag}");
    match find_ignore_ascii_case(bytes, close.as_bytes(), from) {
        Some(at) => {
            let next = after_gt(bytes, at + close.len());
            (html[from..at].to_string(), next)
        }
        None => (html[from..].to_string(), html.len()),
    }
}

/// The index just past the first `>` at or after `from`, or the end of the file.
fn after_gt(bytes: &[u8], from: usize) -> usize {
    match memchr(bytes, b'>', from) {
        Some(gt) => {
            #[cfg(test)]
            scan_work::add(gt - from + 1);
            gt + 1
        }
        None => {
            #[cfg(test)]
            scan_work::add(bytes.len().saturating_sub(from));
            bytes.len()
        }
    }
}

/// The index of the first `needle` at or after `from`, comparing ASCII letters without regard
/// to case. Every byte position the search reads is counted in the tests (#667).
fn find_ignore_ascii_case(bytes: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from > bytes.len() {
        return None;
    }
    let last = bytes.len().checked_sub(needle.len())?;
    let mut i = from;
    while i <= last {
        #[cfg(test)]
        scan_work::add(1);
        if bytes[i].eq_ignore_ascii_case(&needle[0]) {
            #[cfg(test)]
            scan_work::add(needle.len() - 1);
            if bytes[i..i + needle.len()].eq_ignore_ascii_case(needle) {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

/// The tag name of a raw tag body (without the angle brackets), if it is an opening tag.
fn tag_name(raw: &str) -> Option<&str> {
    let raw = raw.trim_start_matches('/');
    let name: String = raw
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == ':')
        .collect();
    if name.is_empty() {
        None
    } else {
        Some(raw.split(|c: char| c.is_whitespace() || c == '/' || c == '>').next().unwrap_or(""))
    }
}

/// Parses the attributes of a tag body into (name, value) pairs. Values are unescaped
/// for the basic HTML entities an effect file can contain.
fn parse_attrs(raw: &str) -> Vec<(String, String)> {
    let bytes = raw.as_bytes();
    let mut attrs = Vec::new();
    let mut i = 0usize;

    // Skip the tag name.
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-' || bytes[i] == b':') {
        i += 1;
    }
    while i < bytes.len() {
        // Skip whitespace and any stray '/'.
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        // The attribute name.
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
            && bytes[i] != b'>'
        {
            i += 1;
        }
        let name = raw[name_start..i].to_string();
        if name.is_empty() {
            i += 1;
            continue;
        }
        // Skip whitespace before '='.
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if i < bytes.len() && bytes[i] == b'=' {
            i += 1;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let quote = bytes[i];
                i += 1;
                let value_start = i;
                while i < bytes.len() && bytes[i] != quote {
                    i += 1;
                }
                value = raw[value_start..i].to_string();
                if i < bytes.len() {
                    i += 1;
                }
            } else {
                let value_start = i;
                while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'>' {
                    i += 1;
                }
                value = raw[value_start..i].to_string();
            }
        }
        attrs.push((name, unescape(&value)));
    }
    attrs
}

/// The handful of HTML entities an effect file can contain in an attribute value.
fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    s.replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
}

/// The index of the '>' that ends a tag, skipping quoted attribute values.
fn find_tag_end(bytes: &[u8], from: usize) -> Option<usize> {
    let mut i = from + 1;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(i),
            None => {}
        }
        i += 1;
    }
    None
}

fn memchr(bytes: &[u8], needle: u8, from: usize) -> Option<usize> {
    bytes[from..].iter().position(|&b| b == needle).map(|p| p + from)
}

/// The index just past the first occurrence of `needle` at or after `from`.
fn find_sub(bytes: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from > bytes.len() {
        return None;
    }
    bytes[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EFFECT_HEAD: &str = r##"
<head>
  <title>Lumen</title>
  <meta description="Slow rings of light drifting across a dark canvas." />
  <meta publisher="canvas-rgb" />
  <meta
    property="background"
    label="Background"
    type="color"
    min="0"
    max="360"
    default="#0b1b3a"
  />
  <meta property="speed" label="Speed" type="number" min="0" max="100" default="12" />
</head>
<body style="margin: 0; padding: 0">
  <canvas id="stage" width="320" height="200"></canvas>
</body>
<script>
  var c = document.getElementById("stage");
  ctx.fillRect(0, 0, width, height);
</script>
"##;

    #[test]
    fn parses_an_effect_head() {
        let p = parse(EFFECT_HEAD);
        assert_eq!(p.title.as_deref(), Some("Lumen"));
        assert_eq!(
            p.description.as_deref(),
            Some("Slow rings of light drifting across a dark canvas.")
        );
        assert_eq!(p.metas.len(), 2);
        assert_eq!(p.metas[0].attr("property"), Some("background"));
        assert_eq!(p.metas[0].attr("type"), Some("color"));
        assert_eq!(p.metas[0].attr("default"), Some("#0b1b3a"));
        assert_eq!(p.metas[1].attr("property"), Some("speed"));
        assert_eq!(p.metas[1].attr("default"), Some("12"));
        let canvas = p.canvas.expect("canvas element");
        assert_eq!(canvas.attr("id"), Some("stage"));
        assert_eq!(canvas.attr("width"), Some("320"));
        assert_eq!(canvas.attr("height"), Some("200"));
        assert_eq!(p.scripts.len(), 1);
        assert!(p.scripts[0].contains("getElementById"));
    }

    #[test]
    fn attributes_are_case_insensitive() {
        let p = parse(r#"<meta Property="x" TYPE="number" DEFAULT="3"/>"#);
        assert_eq!(p.metas.len(), 1);
        assert_eq!(p.metas[0].attr("property"), Some("x"));
        assert_eq!(p.metas[0].attr("type"), Some("number"));
        assert_eq!(p.metas[0].attr("default"), Some("3"));
    }

    #[test]
    fn multiple_scripts_keep_order() {
        let p = parse("<script>var a=1;</script><script>var b=2;</script>");
        assert_eq!(p.scripts, vec!["var a=1;".to_string(), "var b=2;".to_string()]);
    }

    #[test]
    fn comments_are_skipped() {
        let p = parse("<!-- <title>No</title> --><title>Yes</title>");
        assert_eq!(p.title.as_deref(), Some("Yes"));
    }

    #[test]
    fn entities_are_unescaped() {
        let p = parse(r#"<meta property="a" label="A &amp; B" type="textfield"/>"#);
        assert_eq!(p.metas[0].attr("label"), Some("A & B"));
    }

    #[test]
    fn quoted_gt_inside_attribute_does_not_end_the_tag() {
        let p = parse(r#"<meta property="a" label="x > y" type="color"/>"#);
        assert_eq!(p.metas.len(), 1);
        assert_eq!(p.metas[0].attr("label"), Some("x > y"));
    }

    #[test]
    fn script_with_src_has_no_body() {
        let p = parse(r#"<script src="x.js"></script>"#);
        assert!(p.scripts.is_empty());
    }

    /// The shape the scanner gives every effect file the repo ships, pinned (#667): the title,
    /// the property names in order and the script count. A scanner change that alters what any
    /// bundled effect parses to fails here. Every `.html` in the two folders needs an entry, so
    /// a new bundled effect cannot be left out of the comparison.
    #[test]
    fn bundled_effects_parse_to_the_same_shape() {
        type Golden = (&'static str, Option<&'static str>, &'static [&'static str], usize);
        const GOLDEN: &[Golden] = &[
            (
                "tests/fixtures/generic.html",
                Some("Generic Test Effect"),
                &["speed", "showArc", "primary", "secondary"],
                1,
            ),
            (
                "tests/fixtures/lumen.html",
                Some("Lumen"),
                &["background", "tint1", "tint2", "tint3", "speed"],
                1,
            ),
            (
                "../canvas-daemon/stock-effects/ink-drop.html",
                Some("Ink Drop"),
                &["water", "ink1", "ink2", "ink3", "speed", "curl", "seed"],
                1,
            ),
            (
                "../canvas-daemon/stock-effects/palette-knife.html",
                Some("Palette Knife"),
                &["colour1", "colour2", "colour3", "colour4", "speed", "slabs", "seed"],
                1,
            ),
            (
                "../canvas-daemon/stock-effects/wet-smear.html",
                Some("Wet Smear"),
                &["ground", "paint1", "paint2", "paint3", "speed", "smear", "seed"],
                1,
            ),
        ];

        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        for (relative, title, properties, scripts) in GOLDEN {
            let path = root.join(relative);
            let html = match std::fs::read_to_string(&path) {
                Ok(html) => html,
                Err(error) => panic!("{relative}: {error}"),
            };
            let parsed = parse(&html);
            let names: Vec<&str> = parsed
                .metas
                .iter()
                .filter_map(|meta| meta.attr("property"))
                .collect();
            assert_eq!(parsed.title.as_deref(), *title, "{relative}: title");
            assert_eq!(names, *properties, "{relative}: property names");
            assert_eq!(parsed.scripts.len(), *scripts, "{relative}: script count");
        }
        for folder in ["tests/fixtures", "../canvas-daemon/stock-effects"] {
            let entries = match std::fs::read_dir(root.join(folder)) {
                Ok(entries) => entries,
                Err(error) => panic!("{folder}: {error}"),
            };
            let mut files: Vec<String> = entries
                .map(|entry| entry.expect("a directory entry").file_name().to_string_lossy().into_owned())
                .filter(|name| name.ends_with(".html"))
                .collect();
            files.sort();
            for name in files {
                let relative = format!("{folder}/{name}");
                assert!(
                    GOLDEN.iter().any(|(known, ..)| *known == relative.as_str()),
                    "{relative} has no golden entry; add one"
                );
            }
        }
    }
}

#[cfg(test)]
mod fuzz {
    //! Seeded, bounded fuzz tests for the effect-file scanner (#643).
    //!
    //! The scanner is the first thing an imported effect or a file in the effects folder goes
    //! through, before any script runs, so a panic or unbounded work here stops the import or the
    //! start-up rescan. Inputs: random text, every truncation and flip of a valid effect head,
    //! and the shapes a hand-written or hostile file takes.

    use super::*;

    const SEEDS: [u64; 4] = [0x0643_5001, 0x0643_5002, 0x0643_5003, 0x0643_5004];

    struct Rng(u64);

    impl Rng {
        const fn new(seed: u64) -> Self {
            Self(seed)
        }

        fn next_u64(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        fn below(&mut self, n: usize) -> usize {
            (self.next_u64() % n as u64) as usize
        }

        fn len(&mut self) -> usize {
            const BOUNDS: [usize; 14] = [0, 1, 2, 3, 4, 8, 16, 32, 64, 256, 1024, 4096, 65536, 1_000_000];
            if self.below(4) == 0 {
                return BOUNDS[self.below(BOUNDS.len())];
            }
            self.below(8192)
        }
    }

    fn probe(seed: u64, input: &str, case: impl FnOnce()) {
        if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(case)) {
            let message = payload
                .downcast_ref::<&str>()
                .map(|s| (*s).to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "a panic with no text".into());
            let shown: String = input.chars().take(200).collect();
            panic!(
                "fuzz case panicked: seed {seed:#x}, {} bytes: {message}\ninput starts: {shown:?}",
                input.len()
            );
        }
    }

    fn variants(base: &str, f: &mut impl FnMut(&str)) {
        f(base);
        for end in (0..base.len()).step_by(8) {
            // Only at a character boundary: most of this file is ASCII, the rest is a stride.
            if base.is_char_boundary(end) {
                f(&base[..end]);
            }
        }
        let bytes = base.as_bytes();
        for at in (0..bytes.len()).step_by(8) {
            for bit in 0..8 {
                let mut v = bytes.to_vec();
                v[at] ^= 1 << bit;
                if let Ok(text) = std::str::from_utf8(&v) {
                    f(text);
                }
            }
            for byte in [b'<', b'>', b'"', 0x00, 0xff] {
                let mut v = bytes.to_vec();
                v[at] = byte;
                if let Ok(text) = std::str::from_utf8(&v) {
                    f(text);
                }
            }
        }
    }

    const EFFECT: &str = r##"<head>
  <title>Lumen</title>
  <meta description="Slow rings of light drifting across a dark canvas." />
  <meta property="background" label="Background" type="color" default="#0b1b3a" />
  <meta property="speed" label="Speed" type="number" min="0" max="100" default="12" />
  <meta property="hue" label="Hue" type="hue" default="120" />
  <meta property="mode" label="Mode" type="combobox" values="a,b,c" default="b" />
  <meta thumbnail warm_up="1" loop="4.5" props="speed=50;background=#ff0000" />
</head>
<body><canvas id="stage" width="320" height="200"></canvas></body>
<script>var x = 0;</script>
"##;

    /// The hand-written shapes a file can take: nesting, enormous attributes and text,
    /// unterminated constructs, CRLF, a BOM, multi-byte characters and quote soup.
    fn shapes() -> Vec<String> {
        let mut out = vec![
            String::new(),
            "\u{feff}".into(),
            "\0\0\0".into(),
            "<title>".repeat(64),
            "<!--".repeat(10_000),
            "<!-->".repeat(10_000),
            "<script>".repeat(64),
            "<script></script>".repeat(64),
            "<meta ".repeat(10_000),
            "<".repeat(100_000),
            ">".repeat(100_000),
            "\"".repeat(100_000),
            "<meta property=\"a\" label=\"".to_string() + &"x".repeat(1_000_000) + "\" type=\"text\" />",
            "<title>".to_string() + &"x".repeat(1_000_000) + "</title>",
            "<script>".to_string() + &"x".repeat(1_000_000) + "</script>",
            "<meta property=\"a\" label=\"😀\u{0301}\" type=\"color\" default=\"#fff\" />".into(),
            "<title>a\r\nb</title>\r\n<meta property=\"x\" />\r\n".into(),
            "<META PROPERTY=\"a\" TYPE=\"Number\" MIN=\"-1e308\" MAX=\"1e308\" DEFAULT=\"1e308\" />".into(),
            "<meta property=\"n\" type=\"number\" min=\"NaN\" max=\"Infinity\" default=\"-Infinity\" />".into(),
            "<meta property=\"h\" type=\"hue\" default=\"NaN\" />".into(),
            "<meta property=\"n\" type=\"number\" min=\"5\" max=\"5\" step=\"NaN\" />".into(),
            "<canvas width=\"4294967296\" height=\"0\">".into(),
        ];
        // Every tag cut at every point, so a `<` and a `>` on either side of the cut are tried.
        for tag in ["<script></script>", "<meta property=\"a\"/>", "<!-- x -->", "<title>t</title>"] {
            for end in 0..tag.len() {
                out.push(tag[..end].to_string());
            }
        }
        out
    }

    #[test]
    fn arbitrary_effect_text_never_panics() {
        for seed in SEEDS {
            let mut rng = Rng::new(seed);
            for _ in 0..500 {
                let len = rng.len();
                let text: String = (0..len)
                    .map(|_| match rng.below(16) {
                        0 => '<',
                        1 => '>',
                        2 => '/',
                        3 => '!',
                        4 => '-',
                        5 => '"',
                        6 => '\'',
                        7 => '=',
                        8 => '\n',
                        9 => '\r',
                        10 => '\u{0000}',
                        11 => 'é',
                        12 => '😀',
                        _ => char::from(b'a' + (rng.below(26) as u8)),
                    })
                    .collect();
                probe(seed, &text, || {
                    let _ = parse(&text);
                });
            }
        }
        // Every truncation and a stride of flips of a valid effect file.
        let mut run = |text: &str| {
            probe(0x6430_5001, text, || {
                let _ = parse(text);
            });
        };
        variants(EFFECT, &mut run);
        println!("effect scanner cases: {}", 4 * 500 + 1 + EFFECT.len().div_ceil(8) + EFFECT.len().div_ceil(8) * 13);
    }

    #[test]
    fn hand_written_shapes_never_panic() {
        for shape in shapes() {
            probe(0x6430_5002, &shape, || {
                let _ = parse(&shape);
            });
        }
    }

    /// The work the scanner does is linear in the file: one pass per element, no more. A fix for
    /// the ignored test below keeps this passing.
    #[test]
    fn a_normal_effect_is_scanned_in_linear_work() {
        scan_work::take();
        let _ = parse(EFFECT);
        let work = scan_work::take();
        assert!(
            work.bytes <= 4 * EFFECT.len(),
            "the scanner examined {} bytes for a {} byte effect",
            work.bytes,
            EFFECT.len()
        );
        assert_eq!(work.backwards, 0, "a close-tag search restarted behind the previous one");
    }

    /// The close-tag search reads the file once, not once per tag (#667).
    ///
    /// `read_text_until` and `skip_past_close` used to lowercase the whole file for every
    /// `<title>` and `<script>` tag, so a file of N tags cost N times its length. A fix that
    /// still searches from the start of the file for every tag is just as quadratic, so this
    /// counts the bytes each search examines (and any bytes copied) and asks for a small
    /// constant times the file length. No wall clock: the count is the same on every machine.
    #[test]
    fn break_every_tag_lowercases_the_whole_file() {
        fn check(name: &str, html: &str) {
            scan_work::take();
            let _ = parse(html);
            let work = scan_work::take();
            assert_eq!(
                work.backwards, 0,
                "{name}: a close-tag search began behind an earlier search"
            );
            assert!(
                work.bytes <= 4 * html.len(),
                "{name}: the scanner examined {} bytes for a {} byte file",
                work.bytes,
                html.len()
            );
        }

        check("64 empty titles", &"<title></title>".repeat(64));
        check("10,000 script pairs", &"<script></script>".repeat(10_000));
        check(
            "one unclosed script and 100 KiB of text",
            &("<script>".to_string() + &"x".repeat(100 * 1024)),
        );
        check("mixed-case tags", &"<SCRIPT></ScRiPt>".repeat(1_000));
        // The unclosed tag above must not make every later tag search to the end of the file.
        check(
            "many titles and one close at the end",
            &("<title>".repeat(64) + "</title>"),
        );
    }
}
