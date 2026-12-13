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
                let text = read_text_until(html, i, "title");
                if out.title.is_none() && !text.trim().is_empty() {
                    out.title = Some(text.trim().to_string());
                }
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
                let body = read_text_until(html, i, "script");
                if !has_src {
                    out.scripts.push(body);
                }
                i = skip_past_close(html, i, "script");
            }
            _ => {}
        }
    }

    out
}

/// What the scanner copies through `to_ascii_lowercase`, for the fuzz test that measures its
/// work (#643). Test-only: the product never reads it. Two helpers read text or skip past a
/// close tag, and each lowercases the whole file to search case-insensitively.
#[cfg(test)]
pub(crate) mod scan_work {
    use std::cell::Cell;

    thread_local! {
        static SCANNED: Cell<usize> = const { Cell::new(0) };
    }

    pub fn add(bytes: usize) {
        SCANNED.with(|scanned| scanned.set(scanned.get() + bytes));
    }

    /// The bytes scanned since the last call, and zero it.
    pub fn take() -> usize {
        SCANNED.with(|scanned| scanned.replace(0))
    }
}

/// The text content of the element that starts at `from`, up to its matching close tag.
/// The close tag is consumed; `from` points just after the opening tag.
fn read_text_until(html: &str, from: usize, tag: &str) -> String {
    let lower = html.to_ascii_lowercase();
    #[cfg(test)]
    scan_work::add(html.len());
    let close = format!("</{tag}");
    let Some(end) = lower[from..].find(&close) else {
        return html[from..].to_string();
    };
    html[from..from + end].to_string()
}

/// Advances `from` past the matching close tag of `tag`, if there is one.
fn skip_past_close(html: &str, from: usize, tag: &str) -> usize {
    let lower = html.to_ascii_lowercase();
    #[cfg(test)]
    scan_work::add(html.len());
    let close = format!("</{tag}");
    let Some(end) = lower[from..].find(&close) else {
        return html.len();
    };
    let after = from + end;
    match lower[after..].find('>') {
        Some(gt) => after + gt + 1,
        None => html.len(),
    }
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
        let scanned = scan_work::take();
        assert!(
            scanned <= 4 * EFFECT.len(),
            "the scanner copied {scanned} bytes for a {} byte effect",
            EFFECT.len()
        );
    }

    /// BREAK: `read_text_until` and `skip_past_close` lowercase the whole file to find one close
    /// tag, and the scanner calls them once (twice for a script) per tag. A file of N `<title>`
    /// or `<script>` tags costs N times the file length: a 1 MiB effect file is allowed by
    /// `EFFECT_IMPORT_MAX_BYTES`, and 1 MiB of `<script></script>` pairs scans about 128 GB.
    /// Minimal failing input: three `<title></title>` tags (45 bytes, 90 scanned against a
    /// linear 45). The fix caches one lowercase copy (or searches case-insensitively without one).
    #[test]
    #[ignore = "break: the scanner copies the whole file once per <title>/<script> tag; issue to be filed"]
    fn break_every_tag_lowercases_the_whole_file() {
        let html = "<title></title>".repeat(64);
        scan_work::take();
        let _ = parse(&html);
        let scanned = scan_work::take();
        assert!(
            scanned <= 2 * html.len(),
            "the scanner copied {scanned} bytes for a {} byte file",
            html.len()
        );
    }
}
