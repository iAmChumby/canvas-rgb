//! SignalRGB-compatible `engine.audio` support for HTML effects.
//!
//! Converts [`canvas_proto::AudioSpectrum`] into the three values SignalRGB's
//! LightScript audio API documents:
//! - `level`: overall level in dB from `-100.0` (silence) to `0.0` (loud)
//! - `density`: spectral spread from `0.0` (silence or a pure tone) to `1.0`
//!   (broadband noise)
//! - `freq`: 200 whole numbers from `0.0` to `100.0` (silence is 200 zeros)
//!
//! Also provides [`script_uses_audio`], a privacy-first static JS scanner that
//! skips comments, strings, template literal text, and regex literals so an
//! effect that only mentions `engine.audio` in a comment or string never opens
//! audio capture.

use canvas_proto::AudioSpectrum;

/// Number of frequency bins exposed in `engine.audio.freq`.
pub const FREQ_BINS: usize = 200;
/// Level reported for silence, in dB.
pub const SILENCE_LEVEL: f32 = -100.0;
/// Density reported for silence.
pub const SILENCE_DENSITY: f32 = 0.0;
/// dB floor used by `canvas-daemon`'s `audio_spectrum` band mapping (`-60..=0 dBFS`).
const BAND_DB_FLOOR: f32 = -60.0;

/// Sanitized audio snapshot pushed into an HTML effect's QuickJS runtime.
#[derive(Debug, Clone, PartialEq)]
pub struct AudioFrame {
    pub level: f32,
    pub density: f32,
    pub freq: [f32; FREQ_BINS],
}

impl AudioFrame {
    /// Clean silence: `level = -100`, `density = 0`, `freq = [0; 200]`.
    pub fn silence() -> Self {
        Self {
            level: SILENCE_LEVEL,
            density: SILENCE_DENSITY,
            freq: [0.0; FREQ_BINS],
        }
    }

    /// Converts an optional [`AudioSpectrum`] into sanitized SignalRGB values.
    ///
    /// `NaN`, infinite, negative, and out-of-range magnitudes are clamped or
    /// replaced with `0.0` so non-finite values can never reach a script.
    pub fn from_spectrum(spectrum: Option<&AudioSpectrum>) -> Self {
        let Some(spectrum) = spectrum else {
            return Self::silence();
        };
        let mags = &spectrum.magnitudes;
        let n = mags.len();
        if n == 0 {
            return Self::silence();
        }
        let mag = |i: usize| -> f32 {
            let v = mags[i];
            if v.is_finite() {
                v.clamp(0.0, 1.0)
            } else {
                0.0
            }
        };

        let mut max_m = 0.0f32;
        let mut sum_m = 0.0f32;
        let mut energy_sum = 0.0f32;
        for i in 0..n {
            let m = mag(i);
            if m > max_m {
                max_m = m;
            }
            sum_m += m;
            if m > 0.0 {
                // Invert the -60..=0 dBFS mapping to recover linear band amplitude.
                let db = m * (-BAND_DB_FLOOR) + BAND_DB_FLOOR;
                let lin = 10.0f32.powf(db / 20.0);
                energy_sum += lin * lin;
            }
        }
        if max_m <= 0.0 {
            return Self::silence();
        }

        let rms = energy_sum.sqrt().min(1.0);
        let raw_level = if rms > 0.0 {
            20.0 * rms.log10()
        } else {
            SILENCE_LEVEL
        };
        let level = if raw_level.is_finite() {
            raw_level.clamp(SILENCE_LEVEL, 0.0)
        } else {
            SILENCE_LEVEL
        };

        // Level-independent spectral spread: 1/N for a single pure tone, 1.0 for flat noise.
        let raw_density = (sum_m / (n as f32)) / max_m;
        let density = if raw_density.is_finite() {
            raw_density.clamp(0.0, 1.0)
        } else {
            SILENCE_DENSITY
        };

        let mut freq = [0.0f32; FREQ_BINS];
        if n == 1 {
            let scaled = (mag(0) * 100.0).round();
            let v = if scaled.is_finite() {
                scaled.clamp(0.0, 100.0)
            } else {
                0.0
            };
            freq.fill(v);
        } else {
            let last = (n - 1) as f32;
            let denom = (FREQ_BINS - 1) as f32;
            for (i, out) in freq.iter_mut().enumerate() {
                let pos = (i as f32 * last) / denom;
                let lo = pos.floor() as usize;
                let hi = (lo + 1).min(n - 1);
                let t = pos - lo as f32;
                let v = mag(lo) * (1.0 - t) + mag(hi) * t;
                let scaled = (v * 100.0).round();
                *out = if scaled.is_finite() {
                    scaled.clamp(0.0, 100.0)
                } else {
                    0.0
                };
            }
        }

        Self { level, density, freq }
    }
}

/// Returns `true` when any inline script contains executable JS referencing
/// `engine.audio`, `engine?.audio`, `window.engine.audio`, or
/// `globalThis.engine.audio`.
///
/// Comments (`//`, `/* */`), quoted strings (`'...'`, `"..."`), template
/// literal text (outside `${...}`), and regex literals are skipped so mentions
/// there never open audio capture.
pub fn script_uses_audio(scripts: &[String]) -> bool {
    scripts.iter().any(|s| scan_js_for_engine_audio(s))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Chain {
    None,
    /// Saw `window` or `globalThis` (not after a property dot).
    GlobalRoot,
    /// Saw `window.` or `globalThis.`.
    GlobalDot,
    /// Saw `engine` (at root, or after `window.` / `globalThis.`).
    Engine,
    /// Saw `engine.` or `engine?.`.
    EngineDot,
}

pub(crate) fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$' || b >= 0x80
}

pub(crate) fn is_ident_part(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$' || b >= 0x80
}

pub(crate) fn keyword_allows_regex(word: &str) -> bool {
    matches!(
        word,
        "return"
            | "throw"
            | "case"
            | "delete"
            | "void"
            | "typeof"
            | "yield"
            | "await"
            | "in"
            | "instanceof"
            | "new"
            | "of"
            | "else"
            | "do"
    )
}

pub(crate) fn skip_quoted(bytes: &[u8], mut i: usize, quote: u8) -> usize {
    // `i` points right after the opening quote.
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i = (i + 2).min(bytes.len()),
            b if b == quote => return i + 1,
            _ => i += 1,
        }
    }
    bytes.len()
}

/// Scans template literal text starting right after `` ` `` or a closing `}`
/// of a `${...}` expression. Returns `(next_index, entered_interpolation)`.
pub(crate) fn skip_template_text(bytes: &[u8], mut i: usize) -> (usize, bool) {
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

pub(crate) fn skip_regex(bytes: &[u8], mut i: usize) -> usize {
    // `i` points right after the opening `/`.
    let mut in_class = false;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i = (i + 2).min(bytes.len()),
            b'\n' | b'\r' => return i + 1,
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

fn scan_js_for_engine_audio(src: &str) -> bool {
    let bytes = src.as_bytes();
    let mut i = 0usize;
    let mut chain = Chain::None;
    let mut after_dot = false;
    let mut regex_allowed = true;
    // Remaining `{` nesting depth for each active template `${...}` expression.
    let mut template_stack: Vec<usize> = Vec::new();

    while i < bytes.len() {
        let b = bytes[i];

        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }

        // Line comment.
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' && bytes[i] != b'\r' {
                i += 1;
            }
            continue;
        }

        // Block comment.
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }

        // Regex literal vs division operator.
        if b == b'/' {
            if regex_allowed {
                i = skip_regex(bytes, i + 1);
                regex_allowed = false;
            } else {
                i += 1;
                regex_allowed = true;
            }
            chain = Chain::None;
            after_dot = false;
            continue;
        }

        // Single or double quoted string.
        if b == b'\'' || b == b'"' {
            i = skip_quoted(bytes, i + 1, b);
            chain = Chain::None;
            after_dot = false;
            regex_allowed = false;
            continue;
        }

        // Template literal.
        if b == b'`' {
            let (next, entered) = skip_template_text(bytes, i + 1);
            i = next;
            if entered {
                template_stack.push(1);
                regex_allowed = true;
            } else {
                regex_allowed = false;
            }
            chain = Chain::None;
            after_dot = false;
            continue;
        }

        // Optional chaining `?.` (ignore `?.` before a digit, which is ternary).
        if b == b'?'
            && bytes.get(i + 1) == Some(&b'.')
            && !bytes.get(i + 2).is_some_and(u8::is_ascii_digit)
        {
            chain = match chain {
                Chain::GlobalRoot => Chain::GlobalDot,
                Chain::Engine => Chain::EngineDot,
                _ => Chain::None,
            };
            after_dot = true;
            regex_allowed = false;
            i += 2;
            continue;
        }

        // Property dot `.` (ignore float literals like `.5`).
        if b == b'.' && !bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
            chain = match chain {
                Chain::GlobalRoot => Chain::GlobalDot,
                Chain::Engine => Chain::EngineDot,
                _ => Chain::None,
            };
            after_dot = true;
            regex_allowed = false;
            i += 1;
            continue;
        }

        // Identifier / keyword.
        if is_ident_start(b) {
            let start = i;
            i += 1;
            while i < bytes.len() && is_ident_part(bytes[i]) {
                i += 1;
            }
            let word = &src[start..i];
            if chain == Chain::EngineDot && word == "audio" {
                return true;
            }
            chain = if word == "engine" && (!after_dot || chain == Chain::GlobalDot) {
                Chain::Engine
            } else if !after_dot && (word == "window" || word == "globalThis") {
                Chain::GlobalRoot
            } else {
                Chain::None
            };
            after_dot = false;
            regex_allowed = keyword_allows_regex(word);
            continue;
        }

        // Numeric literal.
        if b.is_ascii_digit() {
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.') {
                i += 1;
            }
            chain = Chain::None;
            after_dot = false;
            regex_allowed = false;
            continue;
        }

        // Braces track template expression nesting.
        if b == b'{' {
            if let Some(depth) = template_stack.last_mut() {
                *depth += 1;
            }
            chain = Chain::None;
            after_dot = false;
            regex_allowed = true;
            i += 1;
            continue;
        }
        if b == b'}' {
            if let Some(depth) = template_stack.last_mut() {
                *depth -= 1;
                if *depth == 0 {
                    template_stack.pop();
                    let (next, entered) = skip_template_text(bytes, i + 1);
                    i = next;
                    if entered {
                        template_stack.push(1);
                        regex_allowed = true;
                    } else {
                        regex_allowed = false;
                    }
                    chain = Chain::None;
                    after_dot = false;
                    continue;
                }
            }
            chain = Chain::None;
            after_dot = false;
            regex_allowed = true;
            i += 1;
            continue;
        }

        // Any other punctuation / operator.
        regex_allowed = !matches!(b, b')' | b']');
        chain = Chain::None;
        after_dot = false;
        i += 1;
    }

    false
}
