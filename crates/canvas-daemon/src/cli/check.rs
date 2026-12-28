//! `canvas-rgb effects check`: an effect file checked with no daemon.

use super::*;

/// `canvas-rgb effects check <file> [--png <path>] [--preview <dir>] [--prop k=v]...`
#[derive(Debug, Args)]
pub struct CheckArgs {
    /// The HTML file to check.
    pub file: String,
    /// Write frame 60 as a PNG.
    #[arg(long)]
    pub png: Option<String>,
    /// Write the library tile as a GIF and a contact sheet of its frames into this folder.
    #[arg(long, value_name = "DIR")]
    pub preview: Option<String>,
    /// A property to draw the 120 frames and the PNG with, as `key=value`. Repeatable. The
    /// library tile is always drawn at the defaults (#377).
    #[arg(long = "prop", value_name = "KEY=VALUE")]
    pub props: Vec<String>,
    /// Check the library picture, movement and color strictly, exiting 1 if any check misses.
    #[arg(long)]
    pub strict: bool,
}

/// The canvas the check renders on: the same size the daemon uses.
pub const CHECK_WIDTH: u32 = 320;

pub const CHECK_HEIGHT: u32 = 200;

/// The frames the check renders.
pub const CHECK_FRAMES: u32 = 120;

/// The frame the PNG is taken from.
pub const CHECK_PNG_FRAME: u32 = 60;

/// One property of the checked effect.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckedProperty {
    /// The property's key, which is also the global the script reads.
    pub key: String,
    /// The type: color, number, boolean, choice or hue.
    pub kind: String,
    /// The default value, as the file declares it.
    pub default: String,
}

/// What `effects check` found in a file.
#[derive(Debug, Clone)]
pub struct CheckReport {
    pub name: String,
    pub description: String,
    pub properties: Vec<CheckedProperty>,
    pub frames: u32,
    /// The mean time one frame took, in milliseconds.
    pub mean_frame_ms: f64,
    /// The slowest frame, in milliseconds.
    pub max_frame_ms: f64,
    /// The picture is not the same in every frame.
    pub moves: bool,
    /// The picture is one flat color.
    pub flat: bool,
    /// Every rendered frame stayed fully black.
    pub black: bool,
    /// True when the effect needs audio and was checked with a made-up moving sound.
    pub synthetic_audio: bool,
    /// Where the PNG was written, when one was asked for.
    pub png: Option<String>,
    /// The script errors the runtime reported while the frames were rendered, each with its
    /// line in the file.
    pub errors: Vec<String>,
    /// The parts of the file that were ignored or replaced, each with its line.
    pub warnings: Vec<String>,
    /// `errors` and `warnings` as data.
    pub diagnostics: Vec<Diagnostic>,
}

/// One error or warning of a checked file.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Diagnostic {
    /// `error` or `warning`.
    pub severity: &'static str,
    pub message: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
    pub lines: Vec<u32>,
    pub more_lines: u32,
    /// `missing_api`, `syntax`, `runtime` or `meta`.
    pub kind: &'static str,
}

/// A script error with the line and column an editor shows. An error with no position keeps
/// the runtime's own words.
pub(crate) fn script_diagnostic(source: &str, raw: &str) -> Diagnostic {
    let position = canvas_html::error_position(source, raw);
    // The engine calls a syntax error plain `Error`; its stack names no function.
    let syntax = raw.contains("\n    at eval_script:");
    let message = match position {
        Some(at) => {
            let mut what = raw.split("\n    at ").next().unwrap_or(raw).trim();
            what = what.strip_prefix("script: ").unwrap_or(what);
            if let Some((block, rest)) = what.strip_prefix("script ").and_then(|w| w.split_once(": ")) {
                if block.parse::<usize>().is_ok() {
                    what = rest;
                }
            }
            let what = match what.strip_prefix("Error: ").filter(|_| syntax) {
                Some(rest) => format!("SyntaxError: {rest}"),
                None => what.to_string(),
            };
            format!("line {}, col {}: {what}", at.line, at.column)
        }
        None => raw.to_string(),
    };
    let kind = if raw.contains("is not defined") || raw.contains("not a function") {
        "missing_api"
    } else if syntax {
        "syntax"
    } else {
        "runtime"
    };
    Diagnostic {
        severity: "error",
        message,
        line: position.map(|p| p.line),
        column: position.map(|p| p.column),
        lines: position.map(|p| vec![p.line]).unwrap_or_default(),
        more_lines: 0,
        kind,
    }
}

/// The sentence for a file that did not load.
pub(crate) fn load_failure(source: &str, raw: &str) -> String {
    let diagnostic = script_diagnostic(source, raw);
    if diagnostic.line.is_some() {
        return diagnostic.message;
    }
    let sentence = crate::user_effects::load_error_sentence_for("effect", raw);
    match canvas_html::canvas_line(source) {
        Some(line) if raw.contains("per edge") => format!("line {line}: {sentence}"),
        _ => sentence,
    }
}

/// The loader's warnings, each behind the line of the tag it is about.
pub(crate) fn warning_diagnostics(effect: &canvas_html::HtmlEffect) -> Vec<Diagnostic> {
    effect
        .warnings()
        .iter()
        .zip(effect.warning_lines())
        .map(|(warning, &line)| Diagnostic {
            severity: "warning",
            message: format!("line {line}: {warning}"),
            line: Some(line),
            column: None,
            lines: vec![line],
            more_lines: 0,
            kind: "meta",
        })
        .collect()
}

/// Checks a SignalRGB-format HTML effect file, with no daemon involved.
///
/// The file is read and handed to [`check_source`]. The error is the parser's own message, or
/// why the file could not be read.
pub fn check_effect(path: &str, png: Option<&str>) -> Result<CheckReport, String> {
    check_effect_with(path, png, &[])
}

/// [`check_effect`] with `--prop key=value` arguments: the frames and the PNG are drawn with
/// those properties laid over the defaults. The arguments are parsed before the file is read.
/// The file is read through the library's one capped reader
/// ([`crate::user_effects::read_effect_file_for_import`]), at
/// [`canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES`], so a check never loads more than an
/// import would take.
pub fn check_effect_with(path: &str, png: Option<&str>, props: &[String]) -> Result<CheckReport, String> {
    parse_prop_args(props)?;
    let source = read_effect_source_file(path)?;
    check_source_with(&source, png, props)
}

/// An effect file's text, read through the library's one capped reader at the import cap.
///
/// The reader checks the length before it opens the file, so a check never loads more than
/// an import would take (#656). The CLI keeps its own sentences, which name the cap in bytes.
pub(super) fn read_effect_source_file(path: &str) -> Result<String, String> {
    let bytes = crate::user_effects::read_effect_file_for_import(std::path::Path::new(path))
        .map_err(|error| match error {
            crate::user_effects::EffectReadError::TooLarge { .. } => format!(
                "{path} is over {} bytes, more than an effect file may hold",
                canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES
            ),
            crate::user_effects::EffectReadError::Io(error) => {
                format!("could not read {path}: {error}")
            }
        })?;
    String::from_utf8(bytes).map_err(|_| format!("{path} is not text (UTF-8)"))
}

/// Checks a SignalRGB-format HTML effect's source, with no daemon involved.
///
/// The source is parsed with the same runtime the daemon uses, then 120 frames are rendered on
/// the 320x200 canvas. The error is the parser's own message. `effects check` reads a file and
/// calls this; the editor's preview route renders a draft with the same runtime.
pub fn check_source(source: &str, png: Option<&str>) -> Result<CheckReport, String> {
    check_source_with(source, png, &[])
}

/// Runs a check on a spawned thread, the way the daemon plays effects on its render
/// thread, and returns what the check returned. The CLI's main thread is the wrong
/// place for a script: a script that recurses into itself overflows the main thread's
/// stack and aborts the process before the engine can report its own error, while on a
/// spawned thread the same script stops with "Maximum call stack size exceeded" and
/// the check reports it (#927). If the thread cannot be started, the check is an
/// error naming why.
fn run_on_check_thread<T>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String>
where
    T: Send + 'static,
{
    match std::thread::Builder::new().name("effects-check".into()).spawn(work) {
        Ok(handle) => match handle.join() {
            Ok(result) => result,
            Err(_) => Err("the check stopped unexpectedly".to_string()),
        },
        Err(error) => Err(format!("the check could not start: {error}")),
    }
}

/// [`check_source`] with `--prop key=value` arguments laid over the effect's defaults (#377). A
/// key the effect does not have, or a value its kind refuses, is an error and nothing is drawn.
pub fn check_source_with(source: &str, png: Option<&str>, prop_args: &[String]) -> Result<CheckReport, String> {
    let source = source.to_owned();
    let png = png.map(str::to_owned);
    let prop_args = prop_args.to_vec();
    run_on_check_thread(move || check_source_inner(&source, png.as_deref(), &prop_args))
}

fn check_source_inner(source: &str, png: Option<&str>, prop_args: &[String]) -> Result<CheckReport, String> {
    let pairs = parse_prop_args(prop_args)?;
    let mut effect = canvas_html::HtmlEffect::from_source("check", source, &canvas_proto::props::Props::new())
        .map_err(|e| canvas_html::shown_text(&load_failure(source, &e.to_string())))?;
    let schema = effect.schema();
    let mut props = schema.defaults();
    let typed = typed_props(&pairs, |key| {
        Ok(schema.properties.iter().find(|p| p.key == key).map(|p| p.kind.clone()))
    });
    // A refusal may list the file's own choices.
    props.extend(typed.map_err(|e| canvas_html::shown_text(&e))?);
    effect.init(&props);

    let mut canvas = canvas_proto::Canvas::new(CHECK_WIDTH, CHECK_HEIGHT);
    let synthetic_audio = schema.needs.audio;
    let step = 1.0 / 60.0;
    let default_inputs = canvas_proto::Inputs::default();

    let mut times: Vec<f64> = Vec::with_capacity(CHECK_FRAMES as usize);
    let mut hashes: Vec<u64> = Vec::with_capacity(CHECK_FRAMES as usize);
    let mut flash = FlashTracker::new(CHECK_WIDTH as usize, CHECK_HEIGHT as usize);
    let mut all_black = true;
    let mut shot: Option<Vec<u8>> = None;

    for frame in 0..CHECK_FRAMES {
        let inputs = if synthetic_audio {
            let time = frame as f64 * step as f64;
            let phase = (time / 2.0).fract();
            canvas_proto::Inputs {
                time,
                audio: Some(std::sync::Arc::new(crate::thumbnail::moving_spectrum(phase))),
                ..Default::default()
            }
        } else {
            default_inputs.clone()
        };
        let started = std::time::Instant::now();
        effect.update(step, &mut canvas, &inputs);
        times.push(started.elapsed().as_secs_f64() * 1000.0);
        hashes.push(frame_hash(&canvas));
        flash.observe(frame, &canvas);
        if all_black && !is_all_black(&canvas) {
            all_black = false;
        }
        if frame == CHECK_PNG_FRAME {
            shot = Some(rgb_bytes(&canvas));
        }
        // A script that failed is reported once and more frames tell us nothing. A
        // script that hangs would cost the whole frame budget on every frame, so the
        // check stops there too.
        if !effect.errors().is_empty() {
            break;
        }
    }

    // The picture moves when two frames differ.
    let moves = hashes.iter().any(|h| *h != hashes[0]);
    // A flat picture is one colour across the whole canvas.
    let flat = distinct_colours(&canvas) <= 1;
    let black = !times.is_empty() && all_black;

    let mean_frame_ms = if times.is_empty() {
        0.0
    } else {
        times.iter().sum::<f64>() / times.len() as f64
    };
    let max_frame_ms = times.iter().copied().fold(0.0_f64, f64::max);

    let png_path = match (png, shot) {
        (Some(out), Some(bytes)) => {
            write_png(out, CHECK_WIDTH, CHECK_HEIGHT, &bytes)?;
            Some(out.to_string())
        }
        (Some(out), None) => {
            return Err(format!("the file has no frame {CHECK_PNG_FRAME} to write to {out}"))
        }
        (None, _) => None,
    };

    let mut diagnostics: Vec<Diagnostic> =
        effect.errors().iter().map(|e| script_diagnostic(source, e)).collect();
    let mut warned = warning_diagnostics(&effect);
    // The file's own words, held to the same cut as `effects inspect`.
    for d in diagnostics.iter_mut().chain(warned.iter_mut()) {
        d.message = canvas_html::shown_text(&d.message);
    }
    let errors = diagnostics.iter().map(|d| d.message.clone()).collect();
    // Shared static import scanner (#1182): same grouped findings as POST /api/v1/effects/inspect.
    let lint = canvas_html::lint::inspect(source);
    for finding in lint.findings {
        let kind = match finding.kind {
            canvas_html::lint::Kind::MissingApi => "missing_api",
            canvas_html::lint::Kind::Syntax => "syntax",
            canvas_html::lint::Kind::Runtime => "runtime",
            canvas_html::lint::Kind::Meta => "meta",
        };
        let severity = match finding.severity {
            canvas_html::lint::Severity::Error => "error",
            canvas_html::lint::Severity::Warning => "warning",
        };
        warned.push(Diagnostic {
            severity,
            message: finding.message,
            line: finding.lines.first().copied(),
            column: finding.column,
            lines: finding.lines,
            more_lines: finding.more_lines as u32,
            kind,
        });
    }
    if lint.omitted > 0 {
        warned.push(Diagnostic {
            severity: "warning",
            message: format!("and {} more", lint.omitted),
            line: None,
            column: None,
            lines: Vec::new(),
            more_lines: 0,
            kind: "missing_api",
        });
    }
    // WCAG 2.2 SC 2.3.1: > 25% of sampled pixels flashing strongly > 3 times in 1 second.
    if flash.flashes_quickly(times.len() as u32) {
        warned.push(Diagnostic {
            severity: "warning",
            message: "This effect flashes quickly.".to_string(),
            line: None,
            column: None,
            lines: Vec::new(),
            more_lines: 0,
            kind: "runtime",
        });
    }
    let warnings = warned.iter().map(|d| d.message.clone()).collect();
    diagnostics.extend(warned);
    diagnostics.sort_by_key(|d| {
        let rank = if d.severity == "error" { 0u8 } else { 1u8 };
        (rank, d.line.unwrap_or(u32::MAX))
    });

    Ok(CheckReport {
        // Words of the file, held to the same cut as the messages.
        name: canvas_html::shown_text(&schema.name),
        description: canvas_html::shown_text(&schema.description),
        properties: schema
            .properties
            .iter()
            .map(|p| CheckedProperty {
                key: canvas_html::shown_text(&p.key),
                kind: prop_kind_name(&p.kind).to_string(),
                default: canvas_html::shown_text(&prop_default(&p.kind)),
            })
            .collect(),
        frames: times.len() as u32,
        mean_frame_ms,
        max_frame_ms,
        moves,
        flat,
        black,
        synthetic_audio,
        png: png_path,
        errors,
        warnings,
        diagnostics,
    })
}

/// The name of a property type, as the report shows it.
pub(super) fn prop_kind_name(kind: &canvas_proto::props::PropKind) -> &'static str {
    use canvas_proto::props::PropKind;
    match kind {
        PropKind::Color { .. } => "color",
        PropKind::Number { .. } => "number",
        PropKind::Bool { .. } => "boolean",
        PropKind::Choice { .. } => "choice",
        PropKind::Hue { .. } => "hue",
        PropKind::Angle { .. } => "angle",
    }
}

/// The default value of a property, as text.
pub(super) fn prop_default(kind: &canvas_proto::props::PropKind) -> String {
    use canvas_proto::props::PropKind;
    match kind {
        PropKind::Color { default } => default.to_hex(),
        PropKind::Number { default, .. } => format!("{default}"),
        PropKind::Bool { default } => format!("{default}"),
        PropKind::Choice { default, .. } => default.clone(),
        PropKind::Hue { default } => format!("{default}"),
        PropKind::Angle { default } => format!("{default}"),
    }
}

/// A hash of the canvas' pixels, so two frames can be compared.
pub(super) fn frame_hash(canvas: &canvas_proto::Canvas) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for pixel in &canvas.pixels {
        for value in pixel {
            let byte = (value.clamp(0.0, 1.0) * 255.0).round() as u8;
            hash ^= byte as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}

/// Tracks strong opposing relative-luminance transitions per sampled pixel across up to 120
/// 60 Hz frames to check WCAG 2.2 SC 2.3.1 (general flash: > 25% of area flashing > 3 times
/// in any 1-second window).
struct FlashTracker {
    width: usize,
    stride: usize,
    cols: usize,
    rows: usize,
    extreme: Vec<f32>,
    dir: Vec<i8>,
    up_bits: Vec<u128>,
    down_bits: Vec<u128>,
}

impl FlashTracker {
    const STRIDE: usize = 4;
    const MIN_DELTA: f32 = 0.1;
    const DARK_CEILING: f32 = 0.8;
    const WINDOW_FRAMES: u32 = 60;

    fn new(width: usize, height: usize) -> Self {
        let cols = width.div_ceil(Self::STRIDE);
        let rows = height.div_ceil(Self::STRIDE);
        let count = cols * rows;
        Self {
            width,
            stride: Self::STRIDE,
            cols,
            rows,
            extreme: vec![0.0; count],
            dir: vec![0; count],
            up_bits: vec![0; count],
            down_bits: vec![0; count],
        }
    }

    fn linearize(c: f32) -> f32 {
        let c = c.clamp(0.0, 1.0);
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }

    fn observe(&mut self, frame: u32, canvas: &canvas_proto::Canvas) {
        if frame >= 128 {
            return;
        }
        let bit = 1u128 << frame;
        let mut idx = 0usize;
        for row in 0..self.rows {
            let y = row * self.stride;
            for col in 0..self.cols {
                let x = col * self.stride;
                let px = canvas.pixels[y * self.width + x];
                let lum = 0.2126 * Self::linearize(px[0])
                    + 0.7152 * Self::linearize(px[1])
                    + 0.0722 * Self::linearize(px[2]);
                if frame == 0 {
                    self.extreme[idx] = lum;
                } else {
                    match self.dir[idx] {
                        0 => {
                            if lum - self.extreme[idx] >= Self::MIN_DELTA
                                && self.extreme[idx] < Self::DARK_CEILING
                            {
                                self.dir[idx] = 1;
                                self.extreme[idx] = lum;
                                self.up_bits[idx] |= bit;
                            } else if self.extreme[idx] - lum >= Self::MIN_DELTA
                                && lum < Self::DARK_CEILING
                            {
                                self.dir[idx] = -1;
                                self.extreme[idx] = lum;
                                self.down_bits[idx] |= bit;
                            }
                        }
                        1 => {
                            if lum > self.extreme[idx] {
                                self.extreme[idx] = lum;
                            } else if self.extreme[idx] - lum >= Self::MIN_DELTA
                                && lum < Self::DARK_CEILING
                            {
                                self.dir[idx] = -1;
                                self.extreme[idx] = lum;
                                self.down_bits[idx] |= bit;
                            }
                        }
                        _ => {
                            if lum < self.extreme[idx] {
                                self.extreme[idx] = lum;
                            } else if lum - self.extreme[idx] >= Self::MIN_DELTA
                                && self.extreme[idx] < Self::DARK_CEILING
                            {
                                self.dir[idx] = 1;
                                self.extreme[idx] = lum;
                                self.up_bits[idx] |= bit;
                            }
                        }
                    }
                }
                idx += 1;
            }
        }
    }

    fn flashes_quickly(&self, frames: u32) -> bool {
        let total = self.extreme.len();
        if total == 0 || frames < 8 {
            return false;
        }
        let max_start = frames.saturating_sub(Self::WINDOW_FRAMES);
        let window_len = frames.min(Self::WINDOW_FRAMES);
        let base_mask: u128 = if window_len >= 128 {
            u128::MAX
        } else {
            (1u128 << window_len) - 1
        };
        let threshold = total / 4;
        for start in 0..=max_start {
            let mask = base_mask << start;
            let mut flashing = 0usize;
            for i in 0..total {
                let ups = (self.up_bits[i] & mask).count_ones();
                let downs = (self.down_bits[i] & mask).count_ones();
                if ups.min(downs) > 3 {
                    flashing += 1;
                    if flashing > threshold {
                        return true;
                    }
                }
            }
        }
        false
    }
}

/// True when every pixel on the canvas rounds to black.
fn is_all_black(canvas: &canvas_proto::Canvas) -> bool {
    canvas.pixels.iter().all(|pixel| {
        pixel.iter().all(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8 == 0)
    })
}

/// How many different colors the canvas holds.
pub(super) fn distinct_colours(canvas: &canvas_proto::Canvas) -> usize {
    let mut seen = std::collections::HashSet::new();
    for pixel in &canvas.pixels {
        let rgb = pixel.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
        seen.insert(rgb);
        if seen.len() > 1 {
            return seen.len();
        }
    }
    seen.len()
}

/// The canvas' pixels as RGB bytes.
pub(super) fn rgb_bytes(canvas: &canvas_proto::Canvas) -> Vec<u8> {
    let mut out = Vec::with_capacity(canvas.pixels.len() * 3);
    for pixel in &canvas.pixels {
        for value in pixel {
            out.push((value.clamp(0.0, 1.0) * 255.0).round() as u8);
        }
    }
    out
}

/// Writes the RGB bytes as a PNG.
pub(super) fn write_png(path: &str, width: u32, height: u32, rgb: &[u8]) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| format!("could not create {path}: {e}"))?;
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|e| format!("could not write the PNG header of {path}: {e}"))?;
    writer
        .write_image_data(rgb)
        .map_err(|e| format!("could not write the PNG {path}: {e}"))
}

/// What `effects check` found in the effect's library tile (see [`crate::thumbnail`]).
#[derive(Debug, Clone)]
pub struct TileCheck {
    /// The tile's measures, the same ones the quality bar reads.
    pub score: crate::thumbnail::TileScore,
    /// What the tile fails of the bar. Empty when it passes.
    pub problems: Vec<String>,
    /// Script errors reported while the library picture was drawn.
    pub errors: Vec<String>,
    /// Parts of the file ignored while the library picture was loaded.
    pub warnings: Vec<String>,
    /// Plain notes about the library picture.
    pub notes: Vec<String>,
    /// The recipe the file carries (`<meta thumbnail ...>`), when it has one.
    pub recipe: Option<canvas_proto::props::ThumbnailRecipe>,
    /// The GIF of the tile, when a preview folder was given.
    pub gif: Option<String>,
    /// The contact sheet of the tile's frames, when a preview folder was given.
    pub sheet: Option<String>,
}

/// The factor the preview GIF is scaled up by (64x40 becomes 320x200).
pub(super) const PREVIEW_GIF_SCALE: usize = 5;

/// The factor the contact sheet's frames are scaled up by.
pub(super) const PREVIEW_SHEET_SCALE: usize = 2;

/// The contact sheet's columns, and the gap between frames in pixels.
pub(super) const PREVIEW_SHEET_COLUMNS: usize = 6;

pub(super) const PREVIEW_SHEET_GAP: usize = 4;

/// Renders the effect's library tile exactly as the daemon does, scores it against the
/// quality bar, and (given a folder) writes the tile as a GIF and a contact sheet of its
/// frames, so the picture can be looked at and not only measured.
pub fn check_tile(path: &str, preview_dir: Option<&str>) -> Result<TileCheck, String> {
    let source = read_effect_source_file(path)?;
    // The tile render runs on a spawned thread like the source check, so a script that
    // recurses into itself is reported instead of aborting the process (#927).
    let path = path.to_owned();
    let preview_dir = preview_dir.map(str::to_owned);
    run_on_check_thread(move || check_tile_inner(&source, &path, preview_dir.as_deref()))
}

fn check_tile_inner(source: &str, path: &str, preview_dir: Option<&str>) -> Result<TileCheck, String> {
    // The tile is rendered with the fixed tile seed, so the check scores the same picture
    // every time it is run.
    let mut effect = canvas_html::HtmlEffect::from_source_seeded(
        "check",
        source,
        &canvas_proto::props::Props::new(),
        crate::thumbnail::TILE_SEED,
    )
    .map_err(|e| canvas_html::shown_text(&load_failure(source, &e.to_string())))?
    // A tile frame is never dropped for being slow, so the check scores the same picture on
    // any machine.
    .tile_mode();
    let mut schema = effect.schema();
    if let Some(recipe) = &mut schema.thumbnail {
        for reason in [&mut recipe.dark_on_purpose, &mut recipe.loop_jump_on_purpose].into_iter().flatten() {
            *reason = canvas_html::shown_text(reason);
        }
    }
    let body = crate::thumbnail::render(&mut effect, &schema.defaults())
        .map_err(|e| canvas_html::shown_text(&e.to_string()))?;
    let score = crate::thumbnail::score(&body).ok_or("the tile render was malformed")?;
    let warnings: Vec<String> =
        warning_diagnostics(&effect).into_iter().map(|d| canvas_html::shown_text(&d.message)).collect();
    // A frame that failed is a failure of the tile, not a quietly different picture.
    let errors: Vec<String> = effect
        .errors()
        .iter()
        .map(|e| {
            let said = script_diagnostic(source, e).message;
            canvas_html::shown_text(&format!("the script failed while the tile was drawn: {said}"))
        })
        .collect();
    let notes = crate::thumbnail::notes(&score, schema.thumbnail.as_ref());
    let mut problems = warnings.clone();
    problems.extend(errors.iter().cloned());
    problems.extend(crate::thumbnail::problems(&score, schema.thumbnail.as_ref()));

    let (mut gif, mut sheet) = (None, None);
    if let Some(dir) = preview_dir {
        std::fs::create_dir_all(dir).map_err(|e| format!("could not create {dir}: {e}"))?;
        let stem = std::path::Path::new(path)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "effect".to_string());
        let gif_path = std::path::Path::new(dir).join(format!("{stem}.gif"));
        let sheet_path = std::path::Path::new(dir).join(format!("{stem}-sheet.png"));
        write_tile_gif(&gif_path, &body)?;
        write_tile_sheet(&sheet_path, &body)?;
        gif = Some(gif_path.to_string_lossy().into_owned());
        sheet = Some(sheet_path.to_string_lossy().into_owned());
    }
    Ok(TileCheck { score, problems, errors, warnings, notes, recipe: schema.thumbnail, gif, sheet })
}

/// The width, height and RGB frames of a thumbnail body.
pub(super) fn tile_frames(body: &[u8]) -> (usize, usize, Vec<&[u8]>) {
    let w = u16::from_le_bytes([body[0], body[1]]) as usize;
    let h = u16::from_le_bytes([body[2], body[3]]) as usize;
    (w, h, body[6..].chunks_exact(w * h * 3).collect())
}

/// Scales an RGB frame up by whole pixels.
pub(super) fn scale_up(frame: &[u8], w: usize, h: usize, factor: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(w * h * factor * factor * 3);
    for y in 0..h * factor {
        for x in 0..w * factor {
            let i = ((y / factor) * w + x / factor) * 3;
            out.extend_from_slice(&frame[i..i + 3]);
        }
    }
    out
}

/// Writes the tile as a looping GIF at the library's 12 frames a second.
pub fn write_tile_gif(path: &std::path::Path, body: &[u8]) -> Result<(), String> {
    let (w, h, frames) = tile_frames(body);
    let (gw, gh) = (w * PREVIEW_GIF_SCALE, h * PREVIEW_GIF_SCALE);
    let file = std::fs::File::create(path).map_err(|e| format!("could not create {}: {e}", path.display()))?;
    let mut encoder = gif::Encoder::new(std::io::BufWriter::new(file), gw as u16, gh as u16, &[])
        .map_err(|e| format!("could not write the GIF {}: {e}", path.display()))?;
    encoder
        .set_repeat(gif::Repeat::Infinite)
        .map_err(|e| format!("could not write the GIF {}: {e}", path.display()))?;
    for frame in frames {
        let rgb = scale_up(frame, w, h, PREVIEW_GIF_SCALE);
        let mut f = gif::Frame::from_rgb_speed(gw as u16, gh as u16, &rgb, 10);
        // Hundredths of a second: 12.5 frames a second is 8, so 24 frames play in 1.92 seconds.
        f.delay = 8;
        encoder
            .write_frame(&f)
            .map_err(|e| format!("could not write the GIF {}: {e}", path.display()))?;
    }
    Ok(())
}

/// Writes every frame of the tile in a grid, in order, left to right and top to bottom.
pub fn write_tile_sheet(path: &std::path::Path, body: &[u8]) -> Result<(), String> {
    let (w, h, frames) = tile_frames(body);
    let (fw, fh) = (w * PREVIEW_SHEET_SCALE, h * PREVIEW_SHEET_SCALE);
    let columns = PREVIEW_SHEET_COLUMNS.min(frames.len().max(1));
    let rows = frames.len().div_ceil(columns);
    let gap = PREVIEW_SHEET_GAP;
    let (sw, sh) = (columns * fw + (columns + 1) * gap, rows * fh + (rows + 1) * gap);
    // A mid grey between the frames, so a black frame still shows its edge.
    let mut sheet = vec![0x40u8; sw * sh * 3];
    for (n, frame) in frames.iter().enumerate() {
        let big = scale_up(frame, w, h, PREVIEW_SHEET_SCALE);
        let (ox, oy) = (gap + (n % columns) * (fw + gap), gap + (n / columns) * (fh + gap));
        for y in 0..fh {
            let from = y * fw * 3;
            let to = ((oy + y) * sw + ox) * 3;
            sheet[to..to + fw * 3].copy_from_slice(&big[from..from + fw * 3]);
        }
    }
    write_png(&path.to_string_lossy(), sw as u32, sh as u32, &sheet)
}

#[cfg(test)]
mod flash_tests {
    use super::*;

    fn fill_canvas(canvas: &mut canvas_proto::Canvas, rgb: [f32; 3]) {
        canvas.pixels.fill(rgb);
    }

    #[test]
    fn flash_tracker_flags_4hz_full_canvas_strobe() {
        let mut tracker = FlashTracker::new(CHECK_WIDTH as usize, CHECK_HEIGHT as usize);
        let mut canvas = canvas_proto::Canvas::new(CHECK_WIDTH, CHECK_HEIGHT);
        for frame in 0..CHECK_FRAMES {
            // 4 Hz strobe at 60 Hz: toggles every 7 frames (~4.3 cycles/s).
            let bright = (frame / 7) % 2 == 1;
            fill_canvas(&mut canvas, if bright { [1.0, 1.0, 1.0] } else { [0.0, 0.0, 0.0] });
            tracker.observe(frame, &canvas);
        }
        assert!(tracker.flashes_quickly(CHECK_FRAMES));
    }

    #[test]
    fn flash_tracker_ignores_slow_pulse_and_small_area_and_bright_pair() {
        let mut slow = FlashTracker::new(CHECK_WIDTH as usize, CHECK_HEIGHT as usize);
        let mut small = FlashTracker::new(CHECK_WIDTH as usize, CHECK_HEIGHT as usize);
        let mut bright = FlashTracker::new(CHECK_WIDTH as usize, CHECK_HEIGHT as usize);
        let mut canvas = canvas_proto::Canvas::new(CHECK_WIDTH, CHECK_HEIGHT);
        let mut small_canvas = canvas_proto::Canvas::new(CHECK_WIDTH, CHECK_HEIGHT);
        let mut bright_canvas = canvas_proto::Canvas::new(CHECK_WIDTH, CHECK_HEIGHT);

        for frame in 0..CHECK_FRAMES {
            // 2 Hz pulse: toggles every 15 frames (2 cycles/s).
            let on_slow = (frame / 15) % 2 == 1;
            fill_canvas(&mut canvas, if on_slow { [1.0, 1.0, 1.0] } else { [0.0, 0.0, 0.0] });
            slow.observe(frame, &canvas);

            // Fast strobe on only ~10% of the canvas (width 32 of 320).
            let on_fast = (frame / 7) % 2 == 1;
            fill_canvas(&mut small_canvas, [0.0, 0.0, 0.0]);
            if on_fast {
                for y in 0..CHECK_HEIGHT as usize {
                    for x in 0..32 {
                        small_canvas.pixels[y * CHECK_WIDTH as usize + x] = [1.0, 1.0, 1.0];
                    }
                }
            }
            small.observe(frame, &small_canvas);

            // Fast alternation where darker state is already above WCAG 0.8 luminance.
            fill_canvas(&mut bright_canvas, if on_fast { [1.0, 1.0, 1.0] } else { [0.94, 0.94, 0.94] });
            bright.observe(frame, &bright_canvas);
        }

        assert!(!slow.flashes_quickly(CHECK_FRAMES), "2 Hz must not warn");
        assert!(!small.flashes_quickly(CHECK_FRAMES), "10% area must not warn");
        assert!(!bright.flashes_quickly(CHECK_FRAMES), "luminance >= 0.8 must not warn");
    }
}
