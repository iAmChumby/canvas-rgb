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
    /// `missing_api`, `syntax`, `runtime` or `meta`.
    pub kind: &'static str,
}

/// A script error with the line and column an editor shows. An error with no position keeps
/// the runtime's own words.
fn script_diagnostic(source: &str, raw: &str) -> Diagnostic {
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
        kind,
    }
}

/// The sentence for a file that did not load.
fn load_failure(source: &str, raw: &str) -> String {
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
fn warning_diagnostics(effect: &canvas_html::HtmlEffect) -> Vec<Diagnostic> {
    effect
        .warnings()
        .iter()
        .zip(effect.warning_lines())
        .map(|(warning, &line)| Diagnostic {
            severity: "warning",
            message: format!("line {line}: {warning}"),
            line: Some(line),
            column: None,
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
        .map_err(|e| load_failure(source, &e.to_string()))?;
    let schema = effect.schema();
    let mut props = schema.defaults();
    props.extend(typed_props(&pairs, |key| {
        Ok(schema.properties.iter().find(|p| p.key == key).map(|p| p.kind.clone()))
    })?);
    effect.init(&props);

    let mut canvas = canvas_proto::Canvas::new(CHECK_WIDTH, CHECK_HEIGHT);
    let synthetic_audio = schema.needs.audio;
    let step = 1.0 / 60.0;
    let default_inputs = canvas_proto::Inputs::default();

    let mut times: Vec<f64> = Vec::with_capacity(CHECK_FRAMES as usize);
    let mut hashes: Vec<u64> = Vec::with_capacity(CHECK_FRAMES as usize);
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
    let errors = diagnostics.iter().map(|d| d.message.clone()).collect();
    let warned = warning_diagnostics(&effect);
    let warnings = warned.iter().map(|d| d.message.clone()).collect();
    diagnostics.extend(warned);

    Ok(CheckReport {
        name: schema.name,
        description: schema.description,
        properties: schema
            .properties
            .iter()
            .map(|p| CheckedProperty {
                key: p.key.clone(),
                kind: prop_kind_name(&p.kind).to_string(),
                default: prop_default(&p.kind),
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
    .map_err(|e| load_failure(source, &e.to_string()))?
    // A tile frame is never dropped for being slow, so the check scores the same picture on
    // any machine.
    .tile_mode();
    let schema = effect.schema();
    let body = crate::thumbnail::render(&mut effect, &schema.defaults())?;
    let score = crate::thumbnail::score(&body).ok_or("the tile render was malformed")?;
    let warnings: Vec<String> = warning_diagnostics(&effect).into_iter().map(|d| d.message).collect();
    // A frame that failed is a failure of the tile, not a quietly different picture.
    let errors: Vec<String> = effect
        .errors()
        .iter()
        .map(|e| format!("the script failed while the tile was drawn: {}", script_diagnostic(source, e).message))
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
