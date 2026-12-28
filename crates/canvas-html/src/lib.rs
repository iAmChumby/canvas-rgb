//! SignalRGB-format HTML effect runtime.
//!
//! An effect file is a small HTML document with a `<head>` that declares the properties
//! as `<meta property=... label=... type=...>` tags, a `<canvas>` and one or more inline
//! `<script>` blocks. This crate parses that file, runs the scripts in an embedded
//! QuickJS engine (no browser engine anywhere in the render path) and rasterizes the
//! 2D context in Rust with `tiny-skia`.
//!
//! The property convention is SignalRGB's: a property named `speed` is a global
//! named `speed`, a color is a `"#rrggbb"` string, a number is a number and a boolean
//! is a boolean. The values are installed as globals before the script runs and again
//! after its top-level code has run, because SignalRGB effects re-declare them with
//! `var` (`var speed = 0;`) and SignalRGB applies the user's values after loading.

mod audio;
mod color;
mod js;
mod limits;
pub mod lint;
mod parse;
pub use parse::Position;
mod raster;
mod worker;
pub use worker::{
    forget_given_up, given_up, stuck_files, trust, HtmlEffect, EFFECT_THREAD_NAME, GIVEN_UP_REASON, SHIPPED_GIVEN_UP_REASON,
    STUCK_REASON,
};

use canvas_proto::{
    Canvas, Effect, InputNeeds, Inputs, PropKind, PropValue, PropertyDef, PropertySchema, Props,
};
use js::JsRuntime;
use rquickjs::Value;
use raster::{DEFAULT_HEIGHT, DEFAULT_WIDTH};
use std::time::Duration;

#[derive(Debug, thiserror::Error)]
pub enum HtmlError {
    #[error("parse: {0}")]
    Parse(String),
    #[error("script: {0}")]
    Script(String),
    /// The script ran longer than its budget and was stopped.
    #[error("timeout: {0}")]
    Timeout(String),
    /// The script did not come back from a call, so its thread was left behind (#1150).
    #[error("{0}")]
    GivenUp(&'static str),
    /// Too many such threads are still running for another effect to start.
    #[error("{}", worker::STUCK_REASON)]
    Stuck,
}

/// The frame rate the effect's animation is defined at. SignalRGB effects are written
/// against `requestAnimationFrame`, i.e. 60 Hz.
const EFFECT_FPS: f32 = 60.0;
/// The most whole frames one `update` may run.
const MAX_FRAMES_PER_UPDATE: u32 = 4;
/// Takes the thrown value off the context and turns it into a message. A script may throw a
/// plain string (`throw 'no canvas'`) as well as an `Error`. Reading an `Error` can run the
/// script's own code (a getter), so call this before the deadline is cleared.
fn thrown_message(ctx: &rquickjs::Ctx<'_>, error: &rquickjs::Error) -> String {
    let thrown = ctx.catch();
    if let Some(exception) = thrown.as_exception() {
        let message = exception.to_string();
        // A getter that failed leaves an exception of its own.
        let _ = ctx.catch();
        return js::shortened(message);
    }
    js::shortened(thrown.as_string().and_then(|text| text.to_string().ok()).unwrap_or_else(|| error.to_string()))
}

/// The name a `<script>` block is compiled under, so a stack says which block it is in.
fn script_file_name(block: usize) -> String {
    match block {
        0 => "eval_script".to_string(),
        n => format!("eval_script_{n}"),
    }
}

/// Splits a thrown error message into the message text and its stack trace.
fn split_stack(message: &str) -> (&str, &str) {
    match message.find("\n    at ") {
        Some(at) => (&message[..at], &message[at..]),
        None => (message, ""),
    }
}

/// Converts a 1-indexed UTF-8 byte column on `line_text` into a 1-indexed character column.
fn byte_column_to_char_column(line_text: &str, byte_column: u32) -> u32 {
    let target = byte_column.saturating_sub(1) as usize;
    let mut bytes = 0usize;
    let mut chars = 0u32;
    for c in line_text.chars() {
        if bytes >= target {
            break;
        }
        bytes += c.len_utf8();
        chars += 1;
    }
    chars + 1
}

/// Splits a thrown message into the block its first stack position is in, and the message with
/// every stack position written as `eval_script:<line>:<col>`, the form its readers look for.
fn name_blocks(message: &str) -> (Option<usize>, String) {
    let (head, stack) = split_stack(message);
    let mut block = None;
    let mut out = String::with_capacity(message.len());
    out.push_str(head);
    let mut rest = stack;
    while let Some(at) = rest.find("eval_script") {
        let (prefix, tail) = rest.split_at(at + "eval_script".len());
        out.push_str(prefix);
        rest = tail;
        let digits = tail.strip_prefix('_').map(|t| (t, t.find(|c: char| !c.is_ascii_digit()).unwrap_or(t.len())));
        match digits {
            Some((t, end)) if end > 0 && t[end..].starts_with(':') => {
                block = block.or_else(|| t[..end].parse().ok());
                rest = &t[end..];
            }
            _ if tail.starts_with(':') => block = block.or(Some(0)),
            _ => {}
        }
    }
    out.push_str(rest);
    (block, out)
}

/// Where in the file a load or frame error happened: its `script <n>:` prefix names the block
/// and the first `eval_script:<line>:<col>` in its stack trace the place in it. `None` when it
/// gave no line.
pub fn error_position(html: &str, message: &str) -> Option<Position> {
    let (head, stack) = split_stack(message);
    let at = stack.find("eval_script:")?;
    let block = head
        .strip_prefix("script: ")
        .unwrap_or(head)
        .strip_prefix("script ")
        .and_then(|rest| rest.split_once(':'))
        .and_then(|(n, _)| n.parse::<usize>().ok())
        .unwrap_or(0);
    let mut numbers = stack[at + "eval_script:".len()..]
        .split(|c: char| !c.is_ascii_digit())
        .map(|n| n.parse::<u32>().ok());
    let line = numbers.next()??;
    let column = numbers.next().flatten().unwrap_or(1);
    let parsed = parse::parse(html);
    let start = *parsed.script_starts.get(block)?;
    let char_column = parsed
        .scripts
        .get(block)
        .and_then(|script| script.split('\n').nth(line.saturating_sub(1) as usize))
        .map_or(column, |text| byte_column_to_char_column(text, column));
    // The block's first line is the rest of the `<script>` tag's line.
    Some(Position {
        line: start.line + line.saturating_sub(1),
        column: if line <= 1 { start.column + char_column.saturating_sub(1) } else { char_column },
    })
}

/// The effect's `<title>` text, if the file declares one.
pub fn title(html: &str) -> Option<String> {
    parse::parse(html).title.map(|title| one_line(&title))
}

/// The file with `title` as its `<title>`: the one the loader reads is replaced, and a file
/// with none gets one at the top.
pub fn with_title(html: &str, title: &str) -> String {
    let escaped = title.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    match parse::parse(html).title_span {
        Some(span) => format!("{}{escaped}{}", &html[..span.start], &html[span.end..]),
        None => format!("<title>{escaped}</title>\n{html}"),
    }
}

/// The file line of the canvas tag, for the error that refuses its size.
pub fn canvas_line(html: &str) -> Option<u32> {
    parse::parse(html).canvas_line
}

/// How many animation-frame and timer callbacks wait for a later frame. Compared before and
/// after a callback that was stopped, it tells whether the callback had queued its next run,
/// also when that is a new function each time (`setTimeout(() => draw(), 16)`, #921).
fn queued_callbacks(globals: &rquickjs::Object<'_>) -> rquickjs::Result<usize> {
    let frames = globals.get::<_, rquickjs::Array<'_>>(js::RAF_SLOT)?;
    let timers = globals.get::<_, rquickjs::Array<'_>>(js::TIMEOUT_SLOT)?;
    let intervals = globals.get::<_, rquickjs::Array<'_>>(js::INTERVAL_SLOT)?;
    Ok(frames.len() + timers.len() + intervals.len())
}

/// The most distinct error messages an instance keeps.
const MAX_REPORTED: usize = 32;
/// How many frames in a row a script error must fail before the instance reports itself failed
/// (#919 A-016). About one second of effect frames at [`EFFECT_FPS`]: a short hiccup is not a
/// broken effect; an effect that keeps failing on every frame is. Any frame that finishes
/// clears the count, so an effect that recovers is running again. A frame dropped for running
/// past its deadline does not count either way.
const FAILED_AFTER_FRAMES: usize = EFFECT_FPS as usize;
/// The time reading the lengths of the two queues may take, in milliseconds.
const QUEUE_READ_MS: u64 = 5;
/// How many times a callback stopped by the deadline is run again on a later frame
/// (#921). One busy moment on the PC must not freeze a playing effect for good, so a
/// timed-out animation-frame or timer callback is queued again behind the callbacks
/// that were already waiting. Ten retries cover a stall of about a second (a game
/// loading, say) at the 100 ms budget; after that many in a row the callback is
/// dropped, so a callback that loops for ever stalls the render thread ten frames
/// once and then no more.
const MAX_TIMEOUT_RETRIES: usize = 10;
/// How much processor time in frames over their budget stops an effect for good: sixty frames
/// of [`FRAME_BUDGET_MS`].
const STOPPED_AFTER_SLOW: Duration = Duration::from_millis(6_000);
/// What one frame in time takes off again.
const PAID_BACK: Duration = Duration::from_millis(10);

/// What counts against an effect for slow frames, after one more frame (#1150). `over` says the
/// frame was past its budget, `ran` that it had a callback to run, `cpu` the processor time its
/// thread used and `elapsed` the time it took.
///
/// A frame over its budget adds only what the thread ran, so a busy or sleeping PC does not
/// stop an honest effect.
fn slow_sum(sum: Duration, over: bool, ran: bool, cpu: Duration, elapsed: Duration) -> Duration {
    if over {
        sum + cpu.min(elapsed)
    } else if ran {
        sum.saturating_sub(PAID_BACK)
    } else {
        sum
    }
}

/// Whether a frame that was stopped spent its time running, and not waiting for a busy PC. Only
/// such a frame counts towards [`MAX_TIMEOUT_RETRIES`]: an effect that got no turn on the processor
/// is run again however long the PC stays busy.
fn used_its_turn(cpu: Duration, budget_ms: u64) -> bool {
    cpu * 2 >= Duration::from_millis(budget_ms)
}

/// The largest canvas edge an effect file may declare. A bigger canvas is a parse error,
/// so a bad file cannot ask for a multi-gigabyte pixel buffer.
pub const MAX_CANVAS_EDGE: u32 = 4096;

/// The time the top-level script of an effect may take, in milliseconds.
///
/// The script runs once, when the effect is built. It sets the effect up: a few lines
/// of state, a canvas, a requestAnimationFrame. Two seconds is a thousand times that,
/// so no real effect is cut off, and a runaway script (`while (true) {}`) cannot hold
/// the daemon's import, its rescan or its render thread for ever.
pub const LOAD_BUDGET_MS: u64 = 2_000;

/// The budget left for the next script of a load, in milliseconds, or `None` when the load
/// budget is used up.
///
/// The budget is one for the whole load, not one per script: the time the earlier scripts took
/// is taken off it. Pure arithmetic, so it can be checked without running a script (class
/// `cause:timing-test`, #51).
pub fn remaining_budget(budget_ms: u64, elapsed_ms: u64) -> Option<u64> {
    budget_ms.checked_sub(elapsed_ms).filter(|left| *left > 0)
}

/// The time one frame's script may take, in milliseconds.
///
/// The engine renders at 10 to 60 frames a second, so a frame lasts 16.7 ms at the
/// fastest rate and 100 ms at the slowest. The budget is one whole frame at the
/// slowest rate: the effect gets the whole slot before it is cut off. The frame is
/// dropped and the last good one stays on the lights, so the render loop keeps
/// running.
///
/// The built-in HTML effects are the slowest things the runtime has to carry: Lumen
/// draws 26 stroked rings over 320x200 and generic.html fills the canvas with a
/// gradient. In a debug build they cost 9 ms and 17 ms a frame on average, and 18 ms
/// and 22 ms at the worst, so the budget is more than four times the worst of them.
/// A release build is several times faster still.
pub const FRAME_BUDGET_MS: u64 = 100;

/// The time one frame's script may take when the effect renders a library tile, in
/// milliseconds.
///
/// A tile has to be the same picture on every machine and under any load, so a tile frame is
/// never dropped for being slow: the live-lights deadline ([`FRAME_BUDGET_MS`]) drops a frame
/// that overruns, and which frames overrun depends on how busy the machine is. A tile frame
/// is held to the whole render budget instead (the daemon's `RENDER_BUDGET`, 30 s), so only a
/// script that never returns is stopped, and that is an error the tile render reports.
pub const TILE_FRAME_BUDGET_MS: u64 = 30_000;

/// The effect as it lives on its own thread; [`HtmlEffect`] is the caller's end of it.
struct Script {
    /// The effect's schema: id, name, description and the property definitions.
    schema: PropertySchema,
    /// The script bodies, in file order.
    scripts: Vec<String>,
    /// The canvas' logical size, as the file declares it.
    width: u32,
    height: u32,
    /// The canvas element's id, so `document.getElementById` finds it.
    canvas_id: String,
    /// The embedded JS engine.
    runtime: JsRuntime,
    /// Things in the file that were ignored and the effect still loaded (a bad thumbnail tag).
    warnings: Vec<String>,
    warning_lines: Vec<u32>,
    /// The fractional frame accumulator.
    accumulator: f32,
    /// The effect clock in seconds, driven by the sum of `dt`.
    time: f64,
    /// The messages already reported, so a repeating error is logged once.
    reported: Vec<String>,
    /// How many script-error frames in a row have failed; reset by any frame that finishes.
    failing_frames: usize,
    /// Why the script keeps failing, once [`FAILED_AFTER_FRAMES`] failed frames in a row have
    /// happened; cleared by the next frame that finishes.
    failure: Option<String>,
    /// The error that ended the script for good: nothing was left to run after it, so the empty
    /// frames that follow finish without the script being well.
    ended_by: Option<String>,
    /// The property values currently installed as globals.
    values: Props,
    /// Whether the script has run.
    loaded: bool,
    /// The time one frame's script may take, in milliseconds: [`FRAME_BUDGET_MS`] on the
    /// lights, [`TILE_FRAME_BUDGET_MS`] for a library tile.
    frame_budget_ms: u64,
    /// When a tile render must be over (the daemon's render budget, from its start). A frame
    /// is held to the time left until then as well as to `frame_budget_ms`, so one update of
    /// several frames cannot run on past the render's budget. `None` on the lights.
    give_up_at: Option<std::time::Instant>,
    /// Whether a frame was stopped for running past its deadline (a timing outcome, unlike a
    /// script error, which fails the same way on every machine).
    timed_out: bool,
    /// How many frames in a row the deadline has stopped. Reset by any frame that
    /// finishes, so retries are granted per stall, not per lifetime (#921).
    consecutive_timeouts: usize,
    /// The processor time of frames over the frame budget, less what frames in time took off;
    /// see [`slow_sum`].
    slow: Duration,
    /// Why the effect was stopped for good; its script is not called again.
    stopped: Option<String>,
    /// The source sizes and destination sizes the blit maps were built for.
    blit_key: (usize, usize, usize, usize),
    /// The source column for each destination column, built once per size pair.
    blit_cols: Vec<usize>,
    /// The source row for each destination row, built once per size pair.
    blit_rows: Vec<usize>,
    /// Last audio spectrum pushed into QuickJS (`None` while showing silence or when
    /// `schema.needs.audio` is false). Held only so `Arc::ptr_eq` cannot suffer ABA reuse.
    last_audio: Option<std::sync::Arc<canvas_proto::AudioSpectrum>>,
    /// Whether this update wrote the picture.
    drawn: bool,
}

impl Script {
    /// A script run on the calling thread, for the tests that look inside it.
    #[cfg(test)]
    fn from_source_seeded(
        id: &str,
        html: &str,
        default_overrides: &Props,
        seed: u32,
    ) -> Result<Self, HtmlError> {
        Self::build(id, html, default_overrides, seed, LOAD_BUDGET_MS, Default::default())
    }

    fn build(
        id: &str,
        html: &str,
        default_overrides: &Props,
        seed: u32,
        load_budget_ms: u64,
        watch: std::sync::Arc<worker::Watch>,
    ) -> Result<Self, HtmlError> {
        let parsed = parse::parse(html);

        if parsed.scripts.is_empty() {
            return Err(HtmlError::Parse(format!("effect {id} has no script")));
        }

        let width = parsed
            .canvas
            .as_ref()
            .and_then(|c| c.attr("width"))
            .and_then(|w| w.trim().parse::<u32>().ok())
            .filter(|w| *w > 0)
            .unwrap_or(DEFAULT_WIDTH);
        let height = parsed
            .canvas
            .as_ref()
            .and_then(|c| c.attr("height"))
            .and_then(|h| h.trim().parse::<u32>().ok())
            .filter(|h| *h > 0)
            .unwrap_or(DEFAULT_HEIGHT);
        if width > MAX_CANVAS_EDGE || height > MAX_CANVAS_EDGE {
            return Err(HtmlError::Parse(format!(
                "effect {id}: canvas {width}x{height} exceeds {MAX_CANVAS_EDGE} per edge"
            )));
        }
        let canvas_id = parsed
            .canvas
            .as_ref()
            .and_then(|c| c.attr("id"))
            .unwrap_or("canvas")
            .to_string();

        // Build the property definitions. A property the file does not describe properly is
        // ignored with a warning: the effect loads and runs, and the editor shows one
        // property less. A bad property never takes the effect away.
        let mut warnings: Vec<String> = Vec::new();
        let mut properties = Vec::new();
        let mut warning_lines: Vec<u32> = Vec::new();
        for (meta, &line) in parsed.metas.iter().zip(&parsed.meta_lines) {
            let Some(key) = meta.attr("property") else { continue };
            if key.is_empty() {
                continue;
            }
            let label = one_line(meta.attr("label").unwrap_or(key));
            let (kind, note) = match property_kind(meta, &label) {
                Ok(parsed) => parsed,
                Err(error) => {
                    warnings.push(ignored_part(&format!("<meta property={key:?}> tag"), &error));
                    warning_lines.push(line);
                    continue;
                }
            };
            if let Some(note) = note {
                warnings.push(kept_part(&format!("<meta property={key:?}> tag"), &note));
                warning_lines.push(line);
            }
            properties.push(PropertyDef { key: key.to_string(), label, kind });
        }

        let name = one_line(parsed.title.as_deref().unwrap_or(id));
        let description = one_line(parsed.description.as_deref().unwrap_or_default());

        let needs_audio = parsed.needs_audio || audio::script_uses_audio(&parsed.scripts);

        // The defaults are the file's, with the overrides applied on top.
        let mut schema = PropertySchema {
            id: id.to_string(),
            name,
            description,
            // Screen capture is out of scope for HTML effects; audio capture turns on
            // only when the file declares `<meta needs="audio">` or reads `engine.audio`.
            needs: InputNeeds { screen: false, audio: needs_audio },
            properties: properties.clone(),
            presets: Vec::new(),
            // A tile recipe that does not parse is ignored with a warning: the tile only
            // decides how the library draws the effect, and must never take the effect away.
            thumbnail: match &parsed.thumbnail {
                Some(meta) => match thumbnail_recipe(meta, &properties) {
                    Ok(recipe) => Some(recipe),
                    Err(error) => {
                        warnings.push(ignored_part("<meta thumbnail> tag", &error));
                        warning_lines.push(parsed.thumbnail_line.unwrap_or(1));
                        None
                    }
                },
                None => None,
            },
        };
        apply_overrides(&mut schema, default_overrides);

        // The JS engine. `Math.random` is seeded from `seed`.
        let runtime = JsRuntime::watched(width, height, watch).map_err(|e| HtmlError::Script(e.to_string()))?;
        runtime
            .context
            .with(|ctx| {
                js::setup(
                    ctx,
                    runtime.host.clone(),
                    &canvas_id,
                    width,
                    height,
                    seed,
                )
            })
            .map_err(|e| HtmlError::Script(e.to_string()))?;

        let mut effect = Self {
            schema,
            scripts: parsed.scripts,
            width,
            height,
            canvas_id,
            runtime,
            accumulator: 0.0,
            time: 0.0,
            reported: Vec::new(),
            failing_frames: 0,
            failure: None,
            ended_by: None,
            warnings,
            warning_lines,
            values: Props::new(),
            loaded: false,
            frame_budget_ms: FRAME_BUDGET_MS,
            give_up_at: None,
            timed_out: false,
            consecutive_timeouts: 0,
            slow: Duration::ZERO,
            stopped: None,
            blit_key: (0, 0, 0, 0),
            blit_cols: Vec::new(),
            blit_rows: Vec::new(),
            last_audio: None,
            drawn: false,
        };

        // Run the script now so a broken script is reported at load time, as the brief
        // asks. The property globals are installed first, then re-installed after the
        // script's top-level code has run.
        let load_started = std::time::Instant::now();
        let defaults = effect.schema.defaults();
        effect.install_globals(&defaults)?;
        if let Some(ref onload_attr) = parsed.body_onload {
            effect.install_body_onload(onload_attr, load_started, load_budget_ms)?;
        }
        effect.run_scripts(load_started, load_budget_ms)?;
        effect.install_globals(&defaults)?;
        let mut all_code: Vec<&str> = effect.scripts.iter().map(String::as_str).collect();
        if let Some(ref onload_attr) = parsed.body_onload {
            all_code.push(onload_attr.as_str());
        }
        let call_on_ready = !js::script_calls_on_ready(&all_code);
        effect.run_load_events(load_started, load_budget_ms, call_on_ready)?;
        effect.values = defaults;
        effect.loaded = true;

        Ok(effect)
    }

    /// Installs the property values as globals.
    fn install_globals(&self, props: &Props) -> Result<(), HtmlError> {
        // The values are collected first, then written inside the context closure.
        let values: Vec<(String, PropValue)> = self
            .schema
            .properties
            .iter()
            .map(|def| {
                let value = props
                    .get(&def.key)
                    .cloned()
                    .unwrap_or_else(|| def.kind.default_value());
                (def.key.clone(), value)
            })
            .collect();
        // A script can put its own setter on `window`, so this runs against the deadline too.
        self.runtime.deadline.start(self.frame_budget_ms);
        let result = self.runtime.context.with(|ctx| {
            let globals = ctx.globals();
            for (key, value) in &values {
                // SignalRGB's convention: a color is a "#rrggbb" string, a number is a
                // number, a boolean is a boolean and a choice is its string.
                match value {
                    PropValue::Color(c) => {
                        let text: std::string::String = c.to_hex();
                        globals
                            .set(key.as_str(), text)
                            .map_err(|e| HtmlError::Script(format!("cannot set {key}: {e}")))?;
                    }
                    PropValue::Number(n) => {
                        globals
                            .set(key.as_str(), *n)
                            .map_err(|e| HtmlError::Script(format!("cannot set {key}: {e}")))?;
                    }
                    PropValue::Bool(b) => {
                        globals
                            .set(key.as_str(), *b)
                            .map_err(|e| HtmlError::Script(format!("cannot set {key}: {e}")))?;
                    }
                    PropValue::Choice(s) => {
                        globals
                            .set(key.as_str(), s.clone())
                            .map_err(|e| HtmlError::Script(format!("cannot set {key}: {e}")))?;
                    }
                    PropValue::Hue(h) => {
                        globals
                            .set(key.as_str(), *h)
                            .map_err(|e| HtmlError::Script(format!("cannot set {key}: {e}")))?;
                    }
                    // A SignalRGB file never declares an angle kind; if a value is set
                    // from the API anyway, the script sees its degrees, as a hue's.
                    PropValue::Angle(a) => {
                        globals
                            .set(key.as_str(), *a)
                            .map_err(|e| HtmlError::Script(format!("cannot set {key}: {e}")))?;
                    }
                }
            }
            Ok(())
        });
        self.runtime.deadline.clear();
        result
    }

    /// Runs the script bodies in order, each held to what is left of `load_budget_ms`.
    fn run_scripts(&mut self, load_started: std::time::Instant, load_budget_ms: u64) -> Result<(), HtmlError> {
        let scripts = self.scripts.clone();
        // One budget for the whole load, not one per <script>.
        for (i, body) in scripts.into_iter().enumerate() {
            if self.runtime.deadline.abandoned() {
                break;
            }
            // Browsers run page scripts in sloppy mode unless they say "use strict"; SignalRGB
            // effects rely on that (they assign an undeclared `i` in a `for`). rquickjs
            // defaults to strict, so the option is turned off here.
            //
            // The script runs with a deadline, so a runaway one is stopped instead of
            // hanging the thread it runs on.
            let remaining = match remaining_budget(load_budget_ms, load_started.elapsed().as_millis() as u64) {
                Some(left) => left,
                None => {
                    return Err(HtmlError::Timeout(format!(
                        "the effect's scripts ran longer than {load_budget_ms} ms together"
                    )))
                }
            };
            self.runtime.deadline.new_frame();
            self.runtime.deadline.start(remaining);
            let result = self.runtime.context.with(|ctx| {
                let mut options = rquickjs::context::EvalOptions::default();
                options.strict = false;
                options.filename = Some(script_file_name(i));
                ctx.eval_with_options::<(), _>(body.as_bytes(), options).map_err(|e| thrown_message(&ctx, &e))
            });
            let timed_out = self.runtime.deadline.timed_out();
            self.runtime.deadline.clear();

            if let Err(message) = result {
                if timed_out {
                    return Err(HtmlError::Timeout(format!(
                        "the effect's script ran longer than {load_budget_ms} ms"
                    )));
                }
                // The block the throw happened in, which may be a function of an earlier one.
                let (block, message) = name_blocks(&message);
                return Err(HtmlError::Script(format!("script {}: {message}", block.unwrap_or(i))));
            }
        }
        Ok(())
    }

    /// Installs an inline `<body onload="...">` attribute as `window.onload` before scripts
    /// run so a script assigning `window.onload` replaces it, as in a browser.
    fn install_body_onload(
        &mut self,
        code: &str,
        load_started: std::time::Instant,
        load_budget_ms: u64,
    ) -> Result<(), HtmlError> {
        let remaining = match remaining_budget(load_budget_ms, load_started.elapsed().as_millis() as u64) {
            Some(left) => left,
            None => {
                return Err(HtmlError::Timeout(format!(
                    "the effect's scripts ran longer than {load_budget_ms} ms together"
                )))
            }
        };
        let wrapped = format!("window.onload = function (event) {{\n{code}\n}};");
        self.runtime.deadline.start(remaining);
        let result = self.runtime.context.with(|ctx| {
            let mut options = rquickjs::context::EvalOptions::default();
            options.strict = false;
            options.filename = Some("body_onload".to_string());
            ctx.eval_with_options::<(), _>(wrapped.as_bytes(), options)
                .map_err(|e| thrown_message(&ctx, &e))
        });
        let timed_out = self.runtime.deadline.timed_out();
        self.runtime.deadline.clear();
        if timed_out {
            return Err(HtmlError::Timeout(format!(
                "the effect's script ran longer than {load_budget_ms} ms"
            )));
        }
        result.map_err(|message| HtmlError::Script(format!("body onload: {message}")))
    }

    /// Runs queued `DOMContentLoaded` and `load` listeners, `window.onload`
    /// (`document.body.onload`), and optionally `onReady()` once after the scripts finish,
    /// sharing the same load budget. Skipped when none are present so an effect without
    /// load hooks behaves identically to before.
    fn run_load_events(
        &mut self,
        load_started: std::time::Instant,
        load_budget_ms: u64,
        call_on_ready: bool,
    ) -> Result<(), HtmlError> {
        self.runtime.deadline.start(QUEUE_READ_MS);
        let has_any = self.runtime.context.with(|ctx| js::has_load_events(&ctx));
        self.runtime.deadline.clear();
        if !has_any {
            return Ok(());
        }
        let remaining = match remaining_budget(load_budget_ms, load_started.elapsed().as_millis() as u64) {
            Some(left) => left,
            None => {
                return Err(HtmlError::Timeout(format!(
                    "the effect's scripts ran longer than {load_budget_ms} ms together"
                )))
            }
        };
        self.runtime.deadline.start(remaining);
        let result = self
            .runtime
            .context
            .with(|ctx| js::fire_load_events(&ctx, call_on_ready).map_err(|e| thrown_message(&ctx, &e)));
        let timed_out = self.runtime.deadline.timed_out();
        self.runtime.deadline.clear();

        if timed_out {
            return Err(HtmlError::Timeout(format!(
                "the effect's script ran longer than {load_budget_ms} ms"
            )));
        }
        match result {
            Ok(None) => Ok(()),
            Ok(Some(message)) | Err(message) => {
                let (block, message) = name_blocks(&message);
                Err(HtmlError::Script(match block {
                    Some(b) => format!("script {b}: {message}"),
                    None => message,
                }))
            }
        }
    }

    /// Runs one animation frame: calls every queued `requestAnimationFrame` callback
    /// in registration order and drains the zero-delay timer queue (#940).
    fn run_frame(&mut self) -> Result<(), HtmlError> {
        // The callback and the queued timers live in JavaScript globals, so QuickJS
        // owns them and their lifetime matches the runtime's.
        let timestamp = self.time * 1000.0;
        // The frame's script runs with a deadline, so a runaway callback is stopped
        // instead of freezing the render loop.
        let mut budget_ms = self.frame_budget_ms;
        if let Some(at) = self.give_up_at {
            let left = at.saturating_duration_since(std::time::Instant::now());
            budget_ms = budget_ms.min(left.as_millis() as u64);
            if budget_ms == 0 {
                return Err(HtmlError::Timeout(
                    "the render's deadline passed before this frame could finish".to_string(),
                ));
            }
        }
        // A callback stopped by the deadline may run again on a later frame, up to
        // ten times in a row (#921); the count is reset below by any frame that finishes.
        let retry_timed_out = self.consecutive_timeouts < MAX_TIMEOUT_RETRIES;
        self.runtime.deadline.new_frame();
        self.runtime.deadline.start(budget_ms);
        // Whether the frame had a callback to run.
        let mut ran = false;
        let started = std::time::Instant::now();
        let used = worker::own_time();
        let result = self.runtime.context.with(|ctx| (|| -> rquickjs::Result<Option<String>> {
            let globals = ctx.globals();

            // Take the queued callbacks out of their queue: each runs once this
            // frame, in registration order, and one registered during the frame
            // waits for the next. The script re-registers the ones it wants again.
            let callbacks = globals.get::<_, rquickjs::Array<'_>>(js::RAF_SLOT)?;
            globals.set(js::RAF_SLOT, rquickjs::Array::new(ctx.clone())?)?;
            globals.set(js::RAF_RUNNING_SLOT, callbacks.clone())?;
            let mut first_error = None;
            // The queues are globals the script can write to, so no loop over one goes past the
            // cap its own functions hold it to.
            let queued_frames = callbacks.len().min(js::MAX_QUEUED_FRAMES);
            for i in 0..queued_frames {
                if self.runtime.deadline.abandoned() {
                    break;
                }
                // Each entry is `[id, callback]`; one canceled during this frame holds `null`.
                let entry = callbacks.get::<rquickjs::Array<'_>>(i)?;
                let callback = entry.get::<Value<'_>>(1)?;
                if let Some(func) = callback.as_function() {
                    let queued_before = queued_callbacks(&globals)?;
                    ran = true;
                    // The callback receives the frame timestamp in milliseconds.
                    if let Err(e) = func.call::<_, Value<'_>>((timestamp,)) {
                        // Out of time: the frame is over, and the callbacks behind this one wait
                        // for the next. After any other failure they still run, as in a browser.
                        if self.runtime.deadline.timed_out() {
                            let waiting = rquickjs::Array::new(ctx.clone())?;
                            let queued = globals.get::<_, rquickjs::Array<'_>>(js::RAF_SLOT)?;
                            for (list, from) in [(&callbacks, i + 1), (&queued, 0)] {
                                for k in from..list.len().min(js::MAX_QUEUED_FRAMES) {
                                    if waiting.len() >= js::MAX_QUEUED_FRAMES {
                                        break;
                                    }
                                    waiting.set(waiting.len(), list.get::<Value<'_>>(k)?)?;
                                }
                            }
                            // The stopped callback itself runs again on a later frame
                            // (#921), behind the ones that were already waiting, unless
                            // the retries are used up, the queue is full, or it had queued
                            // its next run (a frame or a timer) before it stalled: a retry
                            // beside that would run the effect twice a frame from then on.
                            if retry_timed_out
                                && waiting.len() < js::MAX_QUEUED_FRAMES
                                && queued_callbacks(&globals)? <= queued_before
                            {
                                waiting.set(waiting.len(), entry)?;
                            }
                            globals.set(js::RAF_SLOT, waiting)?;
                            return Err(e);
                        }
                        let message = thrown_message(&ctx, &e);
                        first_error.get_or_insert(message);
                    }
                }
            }

            // Drain due timeouts. The queue is swapped for an empty one first, so a timer
            // that queues another runs in the next frame rather than being dropped.
            let now_ms = self.time * 1000.0;
            let timers = globals.get::<_, rquickjs::Array<'_>>(js::TIMEOUT_SLOT)?;
            let count = timers.len().min(js::MAX_TIMERS);
            if count > 0 {
                let fresh = rquickjs::Array::new(ctx.clone())?;
                globals.set(js::TIMEOUT_SLOT, fresh.clone())?;
                globals.set(js::TIMEOUT_RUNNING_SLOT, timers.clone())?;
                for i in 0..count {
                    if self.runtime.deadline.abandoned() {
                        break;
                    }
                    // Each entry is `[id, due_ms, callback]`. One cleared during this frame holds `null`.
                    let entry = timers.get::<rquickjs::Array<'_>>(i)?;
                    let timer = entry.get::<Value<'_>>(2)?;
                    let Some(func) = timer.as_function() else {
                        continue;
                    };
                    let due = entry.get::<f64>(1)?;
                    if due > now_ms {
                        fresh.set(fresh.len(), entry)?;
                        continue;
                    }
                    let queued_before = queued_callbacks(&globals)?;
                    ran = true;
                    if let Err(e) = func.call::<_, Value<'_>>(()) {
                        let queued_its_next_run = queued_callbacks(&globals)? > queued_before;
                        for k in i + 1..count {
                            let rest = timers.get::<rquickjs::Array<'_>>(k)?;
                            if rest.get::<Value<'_>>(2)?.is_function() {
                                fresh.set(fresh.len(), rest)?;
                            }
                        }
                        if self.runtime.deadline.timed_out() {
                            if retry_timed_out && !queued_its_next_run && entry.get::<Value<'_>>(2)?.is_function() {
                                fresh.set(fresh.len(), entry)?;
                            }
                            return Err(e);
                        }
                        let message = thrown_message(&ctx, &e);
                        first_error.get_or_insert(message);
                        break;
                    }
                }
            }

            // Fire due intervals, capped at 1 catch-up firing per frame so a pause never bursts.
            let intervals = globals.get::<_, rquickjs::Array<'_>>(js::INTERVAL_SLOT)?;
            let icount = intervals.len().min(js::MAX_TIMERS);
            if icount > 0 {
                let fresh_intervals = rquickjs::Array::new(ctx.clone())?;
                globals.set(js::INTERVAL_SLOT, fresh_intervals.clone())?;
                globals.set(js::INTERVAL_RUNNING_SLOT, intervals.clone())?;
                for i in 0..icount {
                    if self.runtime.deadline.abandoned() {
                        break;
                    }
                    // Each entry is `[id, next_due_ms, interval_ms, callback]`.
                    let entry = intervals.get::<rquickjs::Array<'_>>(i)?;
                    let cb = entry.get::<Value<'_>>(3)?;
                    let Some(func) = cb.as_function() else {
                        continue;
                    };
                    let due = entry.get::<f64>(1)?;
                    if due > now_ms {
                        fresh_intervals.set(fresh_intervals.len(), entry)?;
                        continue;
                    }
                    let interval_ms = entry.get::<f64>(2)?;
                    let mut next_due = due + interval_ms;
                    if next_due <= now_ms {
                        next_due = now_ms + interval_ms;
                    }
                    entry.set(1, next_due)?;
                    let queued_before = queued_callbacks(&globals)?;
                    ran = true;
                    if let Err(e) = func.call::<_, Value<'_>>(()) {
                        let queued_its_next_run = queued_callbacks(&globals)? > queued_before;
                        let still_live = entry.get::<Value<'_>>(3)?.is_function();
                        if self.runtime.deadline.timed_out() {
                            for k in i + 1..icount {
                                let rest = intervals.get::<rquickjs::Array<'_>>(k)?;
                                if rest.get::<Value<'_>>(3)?.is_function() {
                                    fresh_intervals.set(fresh_intervals.len(), rest)?;
                                }
                            }
                            if retry_timed_out && !queued_its_next_run && still_live {
                                fresh_intervals.set(fresh_intervals.len(), entry)?;
                            }
                            return Err(e);
                        }
                        if still_live {
                            fresh_intervals.set(fresh_intervals.len(), entry)?;
                        }
                        let message = thrown_message(&ctx, &e);
                        first_error.get_or_insert(message);
                        continue;
                    }
                    // Keep the interval active unless its own callback called `clearInterval`.
                    if entry.get::<Value<'_>>(3)?.is_function() {
                        fresh_intervals.set(fresh_intervals.len(), entry)?;
                    }
                }
            }
            Ok(first_error)
        })().map_err(|e| thrown_message(&ctx, &e)));
        let timed_out = self.runtime.deadline.timed_out();
        self.runtime.deadline.clear();
        // Elapsed time too: a frame of a few very long drawing calls is over its time without the
        // engine ever asking for a stop.
        let elapsed = started.elapsed();
        // With no processor time to read, the clock stands in for it.
        let cpu = worker::own_time().zip(used).map_or(elapsed, |(now, then)| now.saturating_sub(then));
        let over = timed_out || elapsed > Duration::from_millis(self.frame_budget_ms);
        self.count_slow_frame(slow_sum(self.slow, over, ran, cpu, elapsed));
        if !timed_out {
            self.consecutive_timeouts = 0;
        } else if used_its_turn(cpu, budget_ms) {
            self.consecutive_timeouts += 1;
        }

        match result {
            _ if timed_out => {
                Err(HtmlError::Timeout(format!("the effect's script ran longer than {budget_ms} ms")))
            }
            Ok(None) => Ok(()),
            Ok(Some(message)) | Err(message) => Err(HtmlError::Script(match name_blocks(&message) {
                (Some(block), message) if block > 0 => format!("script {block}: {message}"),
                (_, message) => message,
            })),
        }
    }

    /// A canvas a panic left unusable draws nothing from then on, while the script, which may have
    /// caught the error, runs on. Say so, and count the effect as failed.
    fn report_broken(&mut self) {
        let poisoned = self.runtime.host.lock().map_or(true, |host| host.raster.is_poisoned());
        if !poisoned && !self.runtime.deadline.held.broken() {
            return;
        }
        let error = HtmlError::Script("drawing stopped working after an internal error".to_string());
        self.report(&error);
        self.failure = Some(error.to_string());
    }

    /// Keeps the sum after a frame. At [`STOPPED_AFTER_SLOW`] the effect is stopped for good.
    fn count_slow_frame(&mut self, sum: Duration) {
        self.slow = sum;
        if self.slow >= STOPPED_AFTER_SLOW && self.stopped.is_none() {
            let why = format!(
                "this effect is too slow: frames that took longer than {} ms used {} seconds of processor time, so it was stopped",
                self.frame_budget_ms,
                STOPPED_AFTER_SLOW.as_secs()
            );
            self.report(&HtmlError::Timeout(why.clone()));
            self.stopped = Some(why);
        }
    }

    /// One more frame in a row that the script did not get through.
    fn count_failed_frame(&mut self, why: String) {
        self.failing_frames += 1;
        if self.failing_frames >= FAILED_AFTER_FRAMES {
            self.failure = Some(why);
        }
    }

    /// Whether the script has asked for no other frame and no timer.
    fn nothing_left_to_run(&self) -> bool {
        // The queues are globals the script can replace, so reading them has a deadline too: a short
        // one, because the frame has already used its own.
        self.runtime.deadline.start(QUEUE_READ_MS);
        let queued = self.runtime.context.with(|ctx| {
            let queued = queued_callbacks(&ctx.globals());
            if queued.is_err() {
                let _ = ctx.catch();
            }
            queued
        });
        self.runtime.deadline.clear();
        matches!(queued, Ok(0))
    }

    /// Reports an error once per distinct message. At most `MAX_REPORTED` distinct messages
    /// are kept, so a script that fails with a changing message cannot grow the list forever.
    fn report(&mut self, error: &HtmlError) {
        if matches!(error, HtmlError::Timeout(_)) {
            self.timed_out = true;
        }
        let message = error.to_string();
        if self.reported.contains(&message) {
            return;
        }
        tracing::warn!("[effect {}] {message}", self.schema.id);
        if self.reported.len() < MAX_REPORTED {
            self.reported.push(message);
        }
    }

    /// The memory the effect holds in Rust, as counted against its limit.
    #[cfg(test)]
    fn held_bytes(&self) -> usize {
        self.runtime.deadline.held.used()
    }

    /// The distinct errors this instance has reported so far.
    fn errors(&self) -> &[String] {
        &self.reported
    }

    /// Pushes the latest audio spectrum into the JS runtime when this effect needs
    /// audio and the spectrum pointer changed (or switched between sound and silence).
    fn sync_audio(&mut self, incoming: Option<&std::sync::Arc<canvas_proto::AudioSpectrum>>) {
        let unchanged = match (&self.last_audio, incoming) {
            (None, None) => true,
            (Some(prev), Some(next)) => std::sync::Arc::ptr_eq(prev, next),
            _ => false,
        };
        if unchanged {
            return;
        }
        self.last_audio = incoming.cloned();
        let frame = audio::AudioFrame::from_spectrum(incoming.map(std::sync::Arc::as_ref));
        self.runtime.deadline.start(QUEUE_READ_MS);
        self.runtime.context.with(|ctx| js::set_audio(&ctx, &frame));
        self.runtime.deadline.clear();
    }

    /// Copies the rendered pixels into the engine's canvas, resampling if the render
    /// target is a different size than the effect's canvas.
    ///
    /// The raster stores premultiplied alpha. The copied colour is straight (demultiplied),
    /// as `getImageData` reads a browser canvas, so the comparison with the Chromium
    /// reference uses the same convention.
    fn blit(&mut self, canvas: &mut Canvas) {
        let Ok(host) = self.runtime.host.lock() else { return };
        let Ok(raster) = host.raster.lock() else { return };
        let pixels = raster.pixels();
        let src_w = raster.width() as usize;
        let src_h = raster.height() as usize;
        let dst_w = canvas.width as usize;
        let dst_h = canvas.height as usize;
        if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 || pixels.len() < src_w * src_h * 4 {
            return;
        }
        if canvas.pixels.len() < dst_w * dst_h {
            return;
        }

        // Nearest-neighbour resampling; the render scale is a factor of 2 or 4 at most,
        // so a box filter would not buy much. The source index of each destination row and
        // column is computed once per size pair, not per pixel.
        let key = (src_w, src_h, dst_w, dst_h);
        if self.blit_key != key {
            self.blit_cols = (0..dst_w).map(|x| (x * src_w / dst_w).min(src_w - 1)).collect();
            self.blit_rows = (0..dst_h).map(|y| (y * src_h / dst_h).min(src_h - 1)).collect();
            self.blit_key = key;
        }
        self.drawn = true;
        // A byte-to-float table replaces a division per channel.
        let lut: [f32; 256] = std::array::from_fn(|i| i as f32 * (1.0 / 255.0));
        for (y, &sy) in self.blit_rows.iter().enumerate() {
            let src_row = &pixels[sy * src_w * 4..(sy + 1) * src_w * 4];
            let dst_row = &mut canvas.pixels[y * dst_w..(y + 1) * dst_w];
            for (dst, &sx) in dst_row.iter_mut().zip(&self.blit_cols) {
                let si = sx * 4;
                let a = src_row[si + 3];
                *dst = if a == 255 {
                    [lut[src_row[si] as usize], lut[src_row[si + 1] as usize], lut[src_row[si + 2] as usize]]
                } else if a == 0 {
                    [0.0; 3]
                } else {
                    // The pixmap is premultiplied; a canvas read back (getImageData) is straight.
                    let straight = |v: u8| -> f32 {
                        let a = a as u32;
                        ((v as u32 * 255 + a / 2) / a).min(255) as f32 / 255.0
                    };
                    [straight(src_row[si]), straight(src_row[si + 1]), straight(src_row[si + 2])]
                };
            }
        }
    }
}

/// Text from the file that is shown as a name or a sentence: a control character in it, a line
/// break included, becomes a space, so it cannot pass for a line of its own where it is listed.
/// So does an invisible or right-to-left character, as in a preset name, so a name reads as it
/// is stored.
pub(crate) fn one_line(text: &str) -> String {
    text.replace(|c: char| c.is_control() || canvas_proto::text::is_format_char(c), " ")
}

/// The most characters of the file's own words an answer about it shows.
pub const SHOWN_MAX_CHARS: usize = 200;

/// A message that may hold words of the file, ready to show: on one line, with nothing invisible
/// in it, and no longer than [`SHOWN_MAX_CHARS`].
pub fn shown_text(text: &str) -> String {
    let line = one_line(text);
    if line.chars().count() <= SHOWN_MAX_CHARS {
        return line;
    }
    let mut cut: String = line.chars().take(SHOWN_MAX_CHARS - 1).collect();
    cut.push('\u{2026}');
    cut
}

/// The warning for a part of the file that was ignored.
///
/// A file may hold a part the runtime cannot read: a property whose type or default does
/// not make sense, a tile tag that does not parse. The part is ignored and the effect
/// loads and runs without it. This is the one place that says so, so every kind of part
/// is reported the same way (bug class `cause:bad-file-part`).
fn ignored_part(part: &str, error: &HtmlError) -> String {
    format!("the {part} was ignored: {error}")
}

/// The warning for a part of the file that was kept with a value the runtime replaced.
///
/// A part can still be used when one value is unusable: a `step` of zero or below becomes the
/// default step, and the property keeps its control in the editor. The warning says so, in the
/// same list the ignored parts use (bug class `cause:bad-file-part`, #668).
fn kept_part(part: &str, note: &str) -> String {
    format!("the {part} was kept: {note}")
}

/// A seed for one instance's `Math.random`. The clock's nanoseconds are mixed with a
/// process-wide counter, so two instances created back to back never share a seed. The
/// mix is splitmix64.
fn entropy_seed() -> u32 {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut x = nanos ^ n.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    (x ^ (x >> 32)) as u32
}

/// The step a number property gets when its `step` is missing, or is zero or below.
const DEFAULT_STEP: f64 = 1.0;

/// Builds a property's kind from its `<meta>` tag.
///
/// The second value is a note when the property was kept but one value was replaced (a `step`
/// at or below zero); the caller pushes it as a warning. An `Err` means the property itself is
/// ignored with a warning (#16, #668).
fn property_kind(
    meta: &parse::MetaTag,
    label: &str,
) -> Result<(PropKind, Option<String>), HtmlError> {
    let ty = meta.attr("type").unwrap_or("").trim().to_ascii_lowercase();
    let default = meta.attr("default").unwrap_or("").trim().to_string();

    match ty.as_str() {
        "color" => {
            let hex = default.strip_prefix('#').unwrap_or(&default);
            let parsed = if hex.len() == 3 {
                // #rgb expands to #rrggbb.
                let mut out = String::new();
                for c in hex.chars() {
                    out.push(c);
                    out.push(c);
                }
                out
            } else {
                hex.to_string()
            };
            let rgb: canvas_proto::Rgb8 = format!("#{parsed}")
                .parse()
                .map_err(|_| HtmlError::Parse(format!("{label}: bad color default {default:?}")))?;
            Ok((PropKind::Color { default: rgb }, None))
        }
        "number" => {
            // min, max, step and the default are the numeric attributes of a number property,
            // and every one of them goes through `numeric_attr` (#668).
            let min = numeric_attr(meta, "min", 0.0, label)?;
            let max = numeric_attr(meta, "max", 100.0, label)?;
            let mut step = numeric_attr(meta, "step", DEFAULT_STEP, label)?;
            let default = numeric_attr(meta, "default", min, label)?;
            // The range is held to what `f64::clamp` accepts: it panics on a minimum above the
            // maximum. A property that cannot be clamped is ignored with a warning, like any
            // other part of the file the runtime cannot read.
            if min > max {
                return Err(HtmlError::Parse(format!(
                    "{label}: the minimum ({min}) is above the maximum ({max})"
                )));
            }
            // The editor's slider divides by the step (zero gives NaN) and multiplies by it (a
            // negative step moves the cap the wrong way). The property is kept, because a
            // third-party file that ships `step="0"` should not lose its control, and the step
            // becomes the one a missing attribute gets.
            let mut note = None;
            if step <= 0.0 {
                note = Some(format!(
                    "{label}: the step ({step}) is not above zero, so {DEFAULT_STEP} was used"
                ));
                step = DEFAULT_STEP;
            }
            Ok((PropKind::Number { min, max, step, default }, note))
        }
        "boolean" => {
            // SignalRGB writes booleans as "true" or "1".
            let default = matches!(default.to_ascii_lowercase().as_str(), "true" | "1");
            Ok((PropKind::Bool { default }, None))
        }
        "combobox" | "list" | "select" => {
            let options: Vec<String> = meta
                .attr("values")
                .unwrap_or("")
                .split(',')
                .map(|s| one_line(s).trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if options.is_empty() {
                return Err(HtmlError::Parse(format!("{label}: no values")));
            }
            // The default must be one of the options; otherwise the first one wins.
            let default = one_line(&default).trim().to_string();
            let default = if options.contains(&default) {
                default
            } else {
                options[0].clone()
            };
            Ok((PropKind::Choice { options, default }, None))
        }
        "hue" => {
            // A hue's only numeric attribute is its default.
            let default = numeric_attr(meta, "default", 0.0, label)?;
            Ok((PropKind::Hue { default }, None))
        }
        "textfield" | "text" => {
            let default = one_line(&default);
            // A text field is a free-form string; the editor shows it as a choice with
            // the single current value.
            Ok((PropKind::Choice { options: vec![default.clone()], default }, None))
        }
        // An unknown type is treated as a text field rather than failing the load.
        _ => {
            let default = one_line(&default);
            Ok((PropKind::Choice { options: vec![default.clone()], default }, None))
        }
    }
}

/// Reads one numeric attribute of a property tag, and refuses a value the runtime cannot use.
///
/// Every numeric attribute of a property goes through here (#668), so a new one cannot skip
/// the finite test: `NaN`, `inf`, `-inf`, `Infinity` and a value that overflows to infinity all
/// parse as numbers, and would otherwise reach the effect's globals, the API (where a NaN is
/// serialised as `null`) and the editor's slider. A value that is not a number at all keeps the
/// documented fallback, as it did before.
fn numeric_attr(
    meta: &parse::MetaTag,
    name: &str,
    fallback: f64,
    label: &str,
) -> Result<f64, HtmlError> {
    let value = match meta.attr(name).map(str::trim).filter(|text| !text.is_empty()) {
        None => return Ok(fallback),
        Some(text) => match text.parse::<f64>() {
            Ok(value) => value,
            Err(_) => return Ok(fallback),
        },
    };
    if !value.is_finite() {
        return Err(HtmlError::Parse(format!(
            "{label}: the {name} ({value}) must be finite"
        )));
    }
    Ok(value)
}

/// Builds the library tile's recipe from a `<meta thumbnail ...>` tag:
///
/// ```html
/// <meta thumbnail warm_up="1" loop="4.5" crossfade="0" props="speed=100;ink1=#ff0000" dark_on_purpose="a spark on black" />
/// ```
///
/// Every attribute is optional and the renderer's defaults fill what is missing: `warm_up`
/// and `loop` are seconds, `crossfade` is a frame count, `props` is `key=value` pairs
/// separated by `;` (each key must be one of the file's properties, each value valid for
/// that property's type) and `dark_on_purpose` is the reason a mostly dark tile is right.
fn thumbnail_recipe(
    meta: &parse::MetaTag,
    properties: &[PropertyDef],
) -> Result<canvas_proto::props::ThumbnailRecipe, HtmlError> {
    let mut recipe = canvas_proto::props::ThumbnailRecipe::default();
    // A recipe's prop pairs each name a property. Looking each one up with a linear scan of
    // the whole schema is work that grows with the square of the file (#667), so the schema
    // is indexed once. The first property of a repeated key wins, as a linear search did.
    let mut by_key: std::collections::HashMap<&str, &PropertyDef> = std::collections::HashMap::new();
    for def in properties {
        by_key.entry(def.key.as_str()).or_insert(def);
    }
    let seconds = |name: &str| -> Result<Option<f64>, HtmlError> {
        match meta.attr(name).map(str::trim).filter(|v| !v.is_empty()) {
            None => Ok(None),
            Some(v) => match v.parse::<f64>() {
                Ok(n) if n.is_finite() && n >= 0.0 => Ok(Some(n)),
                _ => Err(HtmlError::Parse(format!("thumbnail {name}: {v:?} is not a number of seconds"))),
            },
        }
    };
    if let Some(n) = seconds("warm_up")? {
        recipe.warm_up_s = n;
    }
    if let Some(n) = seconds("loop")? {
        recipe.loop_s = n;
    }
    if let Some(n) = seconds("crossfade")? {
        recipe.crossfade_frames = n as u32;
    }
    if let Some(reason) = meta.attr("dark_on_purpose").map(str::trim).filter(|v| !v.is_empty()) {
        recipe.dark_on_purpose = Some(reason.to_string());
    }
    if let Some(reason) = meta.attr("loop_jump_on_purpose").map(str::trim).filter(|v| !v.is_empty()) {
        recipe.loop_jump_on_purpose = Some(reason.to_string());
    }
    for pair in meta.attr("props").unwrap_or("").split(';').map(str::trim).filter(|p| !p.is_empty()) {
        let Some((key, text)) = pair.split_once('=') else {
            return Err(HtmlError::Parse(format!("thumbnail props: {pair:?} is not key=value")));
        };
        let (key, text) = (key.trim(), text.trim());
        let Some(def) = by_key.get(key).copied() else {
            return Err(HtmlError::Parse(format!("thumbnail props: the file has no property {key:?}")));
        };
        let bad = || HtmlError::Parse(format!("thumbnail props: {text:?} is not a valid {key}"));
        let value = match &def.kind {
            PropKind::Color { .. } => PropValue::Color(text.parse().map_err(|_| bad())?),
            PropKind::Number { min, max, .. } => {
                let n = text.parse::<f64>().ok().filter(|n| n.is_finite()).ok_or_else(bad)?;
                PropValue::Number(n.clamp(*min, *max))
            }
            PropKind::Hue { .. } => {
                let h = text.parse::<f64>().ok().filter(|h| h.is_finite()).ok_or_else(bad)?;
                PropValue::Hue(h.clamp(0.0, 360.0))
            }
            // An HTML file never declares an angle kind; this arm only completes the match.
            PropKind::Angle { .. } => {
                let a = text.parse::<f64>().ok().filter(|a| a.is_finite()).ok_or_else(bad)?;
                PropValue::Angle(a.clamp(0.0, 360.0))
            }
            PropKind::Bool { .. } => match text.to_ascii_lowercase().as_str() {
                "true" | "1" => PropValue::Bool(true),
                "false" | "0" => PropValue::Bool(false),
                _ => return Err(bad()),
            },
            PropKind::Choice { options, .. } => {
                // A choice the file does not offer is not a valid value for it.
                if !options.iter().any(|o| o == text) {
                    return Err(bad());
                }
                PropValue::Choice(text.to_string())
            }
        };
        recipe.props.insert(key.to_string(), value);
    }
    Ok(recipe)
}

/// Replaces the schema's declared defaults with the overrides.
fn apply_overrides(schema: &mut PropertySchema, overrides: &Props) {
    for def in &mut schema.properties {
        let Some(value) = overrides.get(&def.key) else { continue };
        def.kind = match (&def.kind, value) {
            (PropKind::Color { .. }, PropValue::Color(c)) => PropKind::Color { default: *c },
            (PropKind::Number { min, max, step, .. }, PropValue::Number(n)) => {
                PropKind::Number { min: *min, max: *max, step: *step, default: *n }
            }
            (PropKind::Bool { .. }, PropValue::Bool(b)) => PropKind::Bool { default: *b },
            (PropKind::Choice { options, .. }, PropValue::Choice(s)) => {
                let mut options = options.clone();
                if !options.contains(s) {
                    options.push(s.clone());
                }
                PropKind::Choice { options, default: s.clone() }
            }
            (PropKind::Hue { .. }, PropValue::Hue(h)) => PropKind::Hue { default: *h },
            (PropKind::Angle { .. }, PropValue::Angle(a)) => PropKind::Angle { default: *a },
            // A type mismatch keeps the declared kind.
            _ => def.kind.clone(),
        };
    }
}

impl Effect for Script {
    fn schema(&self) -> PropertySchema {
        self.schema.clone()
    }

    fn init(&mut self, props: &Props) {
        // The values are merged over the schema's defaults, so a partial props map keeps
        // the rest at their defaults.
        let mut merged = self.schema.defaults();
        for (key, value) in props {
            merged.insert(key.clone(), value.clone());
        }
        // A number outside its declared range, or not a number at all, is held to the range
        // (or the default): a value from a preset, a recipe or the API never reaches the
        // script as NaN or infinity.
        for def in &self.schema.properties {
            let Some(value) = merged.get_mut(&def.key) else { continue };
            match (&def.kind, value) {
                (PropKind::Number { min, max, default, .. }, PropValue::Number(n)) => {
                    *n = if n.is_finite() { n.clamp(*min, *max) } else { *default };
                }
                (PropKind::Hue { default }, PropValue::Hue(h)) => {
                    *h = if h.is_finite() { h.clamp(0.0, 360.0) } else { *default };
                }
                (PropKind::Angle { default }, PropValue::Angle(a)) => {
                    *a = if a.is_finite() { a.clamp(0.0, 360.0) } else { *default };
                }
                _ => {}
            }
        }
        self.values = merged.clone();
        if self.stopped.is_some() {
            return;
        }
        // A props change on a live instance only sets the globals; the script is not
        // reloaded.
        if let Err(e) = self.install_globals(&merged) {
            self.report(&e);
        }
    }

    fn update(&mut self, dt: f32, canvas: &mut Canvas, inputs: &Inputs) {
        if !self.loaded {
            return;
        }
        // A stopped effect keeps showing its last picture.
        if self.stopped.is_some() {
            self.blit(canvas);
            return;
        }
        if self.schema.needs.audio {
            self.sync_audio(inputs.audio.as_ref());
        }
        self.time += dt as f64;
        if let Ok(mut host) = self.runtime.host.lock() {
            host.now_ms = self.time * 1000.0;
            // The device pixmap follows the render scale: its size is the incoming canvas.
            // The script still sees the file's size; the transform maps between them.
            if let Ok(mut raster) = host.raster.lock() {
                raster.set_device_size(canvas.width, canvas.height);
            }
        }

        // The effect runs at its own rate; the accumulator turns the engine's variable
        // step into whole 60 Hz frames.
        self.accumulator += dt * EFFECT_FPS;
        let mut frames = 0u32;
        while self.accumulator >= 1.0 && frames < MAX_FRAMES_PER_UPDATE
            && self.stopped.is_none()
            && !self.runtime.deadline.abandoned()
        {
            self.accumulator -= 1.0;
            frames += 1;
            match self.run_frame() {
                Ok(()) => match self.ended_by.clone() {
                    Some(why) => self.count_failed_frame(why),
                    None => {
                        self.failing_frames = 0;
                        self.failure = None;
                    }
                },
                Err(e) => {
                    self.report(&e);
                    // A frame stopped for running past its deadline says how busy the PC was,
                    // not that the script is broken. A script error counts; the instance is
                    // failed only once frames keep failing in a row, never for one bad frame.
                    if !matches!(&e, HtmlError::Timeout(_)) {
                        self.count_failed_frame(e.to_string());
                    }
                    if self.nothing_left_to_run() {
                        self.ended_by = Some(e.to_string());
                    }
                    // Keep the last good frame; the accumulator is reset so a broken script
                    // does not spin.
                    self.accumulator = 0.0;
                    break;
                }
            }
        }
        if self.accumulator > EFFECT_FPS * MAX_FRAMES_PER_UPDATE as f32 {
            self.accumulator = 0.0;
        }

        self.blit(canvas);
        self.report_broken();
    }

    fn failure(&self) -> Option<String> {
        self.stopped.clone().or_else(|| self.failure.clone())
    }
}


#[cfg(test)]
mod tests {
    use super::HtmlError;
    use std::time::Duration;

    /// #1150: a new helper canvas every frame that the script drops keeps working, and what the
    /// effect holds stays where it was.
    #[test]
    fn a_dropped_helper_canvas_every_frame_keeps_working_and_stays_flat() {
        use canvas_proto::{Canvas, Effect, Inputs, Props};
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // Each frame: a canvas of one pixel (the pixel budget never fills) holding a long
            // path, a gradient and a saved state.
            let html = r#"<canvas id="c" width="8" height="8"></canvas><script>var n = 0;
              function f() {
                var o = document.createElement('canvas'); o.width = 1; o.height = 1; var x = o.getContext('2d');
                var g = x.createLinearGradient(0, 0, 1, 1); for (var i = 0; i < 100; i++) { g.addColorStop(i / 99, '#f00'); }
                x.fillStyle = g; x.save();
                for (var j = 0; j < 1000; j++) { x.arc(0, 0, 1, 0, 7); }
                requestAnimationFrame(f);
              }
              requestAnimationFrame(f);</script>"#;
            let mut effect = super::Script::from_source_seeded("t", html, &Props::new(), 1)
                .expect("loads");
            effect.frame_budget_ms = crate::TILE_FRAME_BUDGET_MS;
            let mut canvas = Canvas::new(8, 8);
            let mut held = Vec::new();
            for _ in 0..600 {
                effect.update(1.0 / 60.0, &mut canvas, &Inputs::default());
                held.push(effect.held_bytes());
            }
            let _ = tx.send((effect.errors().to_vec(), held));
        });
        let (errors, held) = rx.recv_timeout(std::time::Duration::from_secs(30)).expect("600 frames");
        assert!(errors.is_empty(), "{errors:?}");
        let peak = |part: &[usize]| part.iter().copied().max().unwrap_or(0);
        // 600 canvases of 160 KB each are 96 MB, over the limit: they were collected.
        assert!(peak(&held) <= crate::limits::MAX_HELD_BYTES + 1024 * 1024, "{}", peak(&held));
        assert!(peak(&held[450..]) <= peak(&held[..450]), "it keeps growing");
    }

    /// #1150: saved states and styles share one gradient's colors.
    #[test]
    fn saved_states_share_a_gradients_colors() {
        use canvas_proto::Props;
        let html = r#"<canvas id="c" width="8" height="8"></canvas><script>
          var ctx = document.getElementById('c').getContext('2d');
          var g = ctx.createLinearGradient(0, 0, 8, 8); for (var i = 0; i < 16384; i++) { g.addColorStop(i / 16383, '#f00'); }
          ctx.fillStyle = g; ctx.strokeStyle = g; for (var j = 0; j < 256; j++) { ctx.save(); }</script>"#;
        let effect = super::Script::from_source_seeded("t", html, &Props::new(), 1).expect("loads");
        assert!(effect.held_bytes() < 1024 * 1024, "{}", effect.held_bytes());
    }

    /// #1150: a canvas a panic left unusable is reported, not left silent.
    #[test]
    fn a_broken_canvas_is_reported() {
        use canvas_proto::{Canvas, Effect, Inputs, Props};
        let html = r#"<canvas id="c" width="8" height="8"></canvas><script>var x = 1;</script>"#;
        let mut effect = super::Script::from_source_seeded("t", html, &Props::new(), 1).expect("loads");
        let raster = effect.runtime.host.lock().expect("the host").raster.clone();
        let panicked = std::thread::spawn(move || {
            let _held = raster.lock().expect("the raster");
            panic!("a panic in a drawing call");
        })
        .join();
        assert!(panicked.is_err());
        effect.update(1.0 / 60.0, &mut Canvas::new(8, 8), &Inputs::default());
        assert!(effect.errors().iter().any(|e| e.contains("drawing stopped")), "{:?}", effect.errors());
        assert!(effect.failure().is_some());
    }

    /// #1150: slow frames that add up stop an effect, and it is called no more; a frame in time
    /// takes a little off. The budget is set low and the frame is one long drawing call, which
    /// the engine does not interrupt. The sum starts just under the limit, so the test does not
    /// hang on how fast this PC draws.
    #[test]
    fn an_effect_that_is_slow_frame_after_frame_is_stopped() {
        use canvas_proto::{Canvas, Effect, Inputs, Props};
        let html = r##"<canvas id="c" width="2048" height="2048"></canvas><script>
          var ctx = document.getElementById('c').getContext('2d'); var slow = true; var calls = 0;
          var g = ctx.createLinearGradient(0, 0, 2048, 2048); g.addColorStop(0, '#f00'); g.addColorStop(1, '#00f');
          function f() { requestAnimationFrame(f); calls++; if (slow) { ctx.fillStyle = g; ctx.fillRect(0, 0, 2048, 2048); } }
          requestAnimationFrame(f);</script>"##;
        let mut effect = super::Script::from_source_seeded("t", html, &Props::new(), 1).expect("loads");
        // The device size the script draws at is the incoming canvas's.
        let mut canvas = Canvas::new(1024, 1024);
        let inputs = Inputs::default();
        let set = |effect: &super::Script, slow: bool| {
            effect.runtime.context.with(|ctx| ctx.globals().set("slow", slow).expect("sets"));
        };
        let frame = |effect: &mut super::Script, canvas: &mut Canvas, slow: bool| {
            set(effect, slow);
            effect.frame_budget_ms = if slow { 1 } else { 1000 };
            effect.update(1.001 / 60.0, canvas, &inputs);
        };
        let under = super::STOPPED_AFTER_SLOW - MS;
        effect.slow = under;
        frame(&mut effect, &mut canvas, false);
        assert_eq!(effect.slow, under - super::PAID_BACK, "a frame in time takes some off");
        assert_eq!(effect.failure(), None);
        effect.slow = under;
        // Windows counts a thread's time in steps, so one frame's may read as none.
        for _ in 0..1000 {
            if effect.failure().is_some() {
                break;
            }
            frame(&mut effect, &mut canvas, true);
        }
        let why = effect.failure().expect("the slow frames add up");
        assert!(why.contains("too slow"), "{why}");
        let calls = |effect: &super::Script| {
            effect.runtime.context.with(|ctx| ctx.globals().get::<_, u32>("calls").expect("calls"))
        };
        let before = calls(&effect);
        for _ in 0..5 {
            frame(&mut effect, &mut canvas, false);
        }
        assert_eq!(calls(&effect), before, "it is not called again");
        assert_eq!(effect.failure(), Some(why), "and stays failed");
        assert!(canvas.pixels.iter().any(|p| p[0] > 0.0 || p[2] > 0.0), "the last picture stays");
    }

    const MS: Duration = Duration::from_millis(1);

    /// `count` frames that each took `elapsed`, over their budget, with `cpu` of processor time.
    fn over(mut sum: Duration, count: u32, cpu: Duration, elapsed: Duration) -> Duration {
        for _ in 0..count {
            sum = super::slow_sum(sum, true, true, cpu, elapsed);
        }
        sum
    }

    /// A frame in time that ran a callback.
    fn quick(sum: Duration) -> Duration {
        super::slow_sum(sum, false, true, 5 * MS, 5 * MS)
    }

    /// #1150: sixty frames of 100 ms of work stop an effect.
    #[test]
    fn sixty_slow_frames_of_a_tenth_of_a_second_stop_an_effect() {
        assert!(over(Duration::ZERO, 59, 100 * MS, 101 * MS) < super::STOPPED_AFTER_SLOW);
        assert!(over(Duration::ZERO, 60, 100 * MS, 101 * MS) >= super::STOPPED_AFTER_SLOW);
    }

    /// #1150: frames of 2.9 s with a quick one now and then add up.
    #[test]
    fn long_frames_with_a_quick_one_between_them_stop_an_effect() {
        let mut sum = Duration::ZERO;
        for _ in 0..3 {
            sum = quick(over(sum, 1, 2900 * MS, 2900 * MS));
        }
        assert!(sum >= super::STOPPED_AFTER_SLOW, "{sum:?}");
    }

    /// #1150: only a frame that had the processor counts as a failed try.
    #[test]
    fn a_frame_that_waited_for_the_processor_is_not_a_failed_try() {
        const MS: std::time::Duration = std::time::Duration::from_millis(1);
        assert!(super::used_its_turn(100 * MS, 100), "a loop that never ends counts");
        assert!(super::used_its_turn(50 * MS, 100));
        assert!(!super::used_its_turn(20 * MS, 100), "a busy PC gave it a fifth of the time");
        assert!(!super::used_its_turn(std::time::Duration::ZERO, 100));
    }

    /// #1150: a game loading for ten seconds makes the frames long, and the effect's own work in
    /// them stays small: it is never stopped.
    #[test]
    fn a_busy_pc_does_not_stop_an_effect() {
        let sum = over(Duration::ZERO, 90, 5 * MS, 111 * MS);
        assert_eq!(sum, 450 * MS);
    }

    /// #1150: an effect that needs 30 ms a frame is in time, for an hour.
    #[test]
    fn an_effect_in_time_is_never_stopped() {
        let mut sum = Duration::ZERO;
        for _ in 0..60 * 3600 {
            sum = super::slow_sum(sum, false, true, 30 * MS, 30 * MS);
            assert_eq!(sum, Duration::ZERO);
        }
    }

    /// #1150: a quick frame takes 10 ms off, never below nothing; a frame with nothing to run
    /// takes nothing off; a slow one adds no more than it took.
    #[test]
    fn what_a_frame_adds_and_takes_off() {
        assert_eq!(quick(100 * MS), 90 * MS);
        assert_eq!(quick(3 * MS), Duration::ZERO);
        assert_eq!(super::slow_sum(100 * MS, false, false, MS, MS), 100 * MS);
        assert_eq!(over(Duration::ZERO, 1, 125 * MS, 110 * MS), 110 * MS);
    }

    /// What the effect's own thread costs a frame: 600 frames of each shipped effect, run on the
    /// calling thread (as before #1150) and on a thread of its own, in turns.
    #[test]
    #[ignore = "timing benchmark; run with --release -- --ignored --nocapture"]
    fn measure_the_cost_of_an_effects_own_thread() {
        use canvas_proto::{Canvas, Effect, Inputs, Props};
        fn six_hundred(effect: &mut dyn Effect) -> f64 {
            let mut canvas = Canvas::new(80, 50);
            let started = std::time::Instant::now();
            for _ in 0..600 {
                effect.update(1.001 / 60.0, &mut canvas, &Inputs::default());
            }
            started.elapsed().as_secs_f64() * 1000.0
        }
        for (name, html) in [
            ("ink-drop", include_str!("../../canvas-daemon/stock-effects/ink-drop.html")),
            ("wet-smear", include_str!("../../canvas-daemon/stock-effects/wet-smear.html")),
            ("palette-knife", include_str!("../../canvas-daemon/stock-effects/palette-knife.html")),
        ] {
            let (mut before, mut after) = (Vec::new(), Vec::new());
            for _ in 0..5 {
                let mut direct = super::Script::from_source_seeded("t", html, &Props::new(), 1).expect("loads");
                before.push(six_hundred(&mut direct));
                let mut threaded = super::HtmlEffect::from_source_seeded("t", html, &Props::new(), 1).expect("loads");
                after.push(six_hundred(&mut threaded));
                assert!(threaded.errors().is_empty(), "{:?}", threaded.errors());
            }
            before.sort_by(f64::total_cmp);
            after.sort_by(f64::total_cmp);
            eprintln!("{name}: 600 frames, median of 5: before {:.1} ms, after {:.1} ms; all before {before:.1?}, after {after:.1?}", before[2], after[2]);
        }
    }

    /// #1136: error columns count characters as an editor shows them, not UTF-8 bytes, across
    /// accents, Japanese and emoji, in the first and a later script block, and with text before
    /// the script on the same line.
    #[test]
    fn error_columns_count_characters_not_utf8_bytes() {
        let cases: &[(&str, &str, super::Position)] = &[
            // Inline first script: `<script>` (8) + `var s='café ✨ 😀'; ` (18 chars) => col 27.
            (
                "first script inline",
                "<script>var s='café ✨ 😀'; missing_na2();</script>",
                super::Position { line: 1, column: 27 },
            ),
            // Non-ASCII both before `<script>` and inside it on the same line:
            // `<!-- café ✨ 😀 -->` (17) + `<script>` (8) + `var s='日本語'; ` (13) => col 39.
            (
                "text before script on same line",
                "<!-- café ✨ 😀 --><script>var s='日本語'; missing_pre();</script>",
                super::Position { line: 1, column: 39 },
            ),
            // Later line in first script: `var s='café ✨ 😀'; ` (18 chars) => col 19.
            (
                "later line in first script",
                "<script>\nvar s='café ✨ 😀'; missing_na3();\n</script>",
                super::Position { line: 2, column: 19 },
            ),
            // Later script block with Japanese, accents and emoji before the error:
            // `var s='日本語 café ✨ 😀'; ` (22 chars) => col 23.
            (
                "later script block",
                "<title>T</title>\n<script>var a = 1;</script>\n<script>\nvar s='日本語 café ✨ 😀'; missing_jp();\n</script>",
                super::Position { line: 4, column: 23 },
            ),
        ];
        for (label, html, want) in cases {
            let err = super::HtmlEffect::from_source("test", html, &super::Props::new())
                .err()
                .expect("effect should fail to load");
            let got = super::error_position(html, &err.to_string());
            assert_eq!(got, Some(*want), "{label}: raw error was {err}");
        }
    }

    /// #1136: a thrown message containing `eval_script:1:1` must not move the reported block,
    /// line or column; the place comes from the stack trace only.
    #[test]
    fn thrown_message_with_eval_script_does_not_move_the_place() {
        let html = "<title>T</title>\n<script>var a=1;</script>\n<script>\nthrow new Error('bad eval_script:1:1');\n</script>";
        let err = super::HtmlEffect::from_source("test", html, &super::Props::new())
            .err()
            .expect("effect should fail to load");
        let got = super::error_position(html, &err.to_string());
        assert_eq!(got, Some(super::Position { line: 4, column: 11 }), "raw error was {err}");

        let html2 = "<script>\nthrow new Error('bad eval_script_1:1:1');\n</script>";
        let err2 = super::HtmlEffect::from_source("test", html2, &super::Props::new())
            .err()
            .expect("effect should fail to load");
        assert!(err2.to_string().contains("eval_script_1:1:1"), "message kept verbatim: {err2}");
        assert_eq!(
            super::error_position(html2, &err2.to_string()),
            Some(super::Position { line: 2, column: 11 }),
            "raw error was {err2}"
        );
    }

    /// The daemon gets a build error as text (the builders return `Result<_, String>`), and
    /// tells a load that ran out of time from a real failure by this prefix
    /// (`canvas-daemon`'s `thumbnail::build_error_depends_on_load`). If the wording here
    /// changes, a busy machine would be treated as a broken effect again (#56), so the prefix
    /// is pinned. The daemon pins the other side with the real variant's text.
    #[test]
    fn a_timeout_reads_with_the_prefix_the_daemon_matches() {
        let text = HtmlError::Timeout("the effect's script ran longer than 2000 ms".into()).to_string();
        assert!(text.starts_with("timeout: "), "{text}");
        // The other kinds never carry it.
        assert!(!HtmlError::Parse("x".into()).to_string().starts_with("timeout: "));
        assert!(!HtmlError::Script("x".into()).to_string().starts_with("timeout: "));
    }

    /// BREAK: `property_kind` refuses a non-finite minimum, maximum or default for a `number`
    /// property (the #16 sibling), but a `hue` property's default and a `number` property's
    /// `step` take any parseable float. `default="NaN"` on a hue loads with no warning and
    /// installs NaN in the effect; `step="NaN"` reaches the editor's slider.
    ///
    /// Every numeric attribute of a property tag is covered, with every spelling of a value
    /// that is not a finite number, and each case names the property and the attribute. A step
    /// of zero or below is not this test: it is kept with the default step and a warning, in the
    /// integration test `a_step_at_or_below_zero_keeps_the_property_with_the_default_step_and_a_warning`.
    #[test]
    fn break_a_non_finite_hue_default_or_step_loads_silently() {
        let meta = |attrs: &[(&str, &str)]| super::parse::MetaTag {
            attrs: attrs.iter().map(|(k, v)| ((*k).to_string(), (*v).to_string())).collect(),
        };
        let refuse = |case: &str,
                      kind: Result<(super::PropKind, Option<String>), HtmlError>,
                      wants: &str| {
            match kind {
                Err(HtmlError::Parse(text)) => assert!(
                    text.contains(wants),
                    "{case}: refused for the wrong reason: {text}"
                ),
                Err(other) => panic!("{case}: unexpected error {other:?}"),
                Ok((other, _)) => panic!("{case}: accepted into the effect as {other:?}"),
            }
        };
        // NaN and the infinities, in the forms a file can write. `1e999` overflows to infinity
        // when it is parsed.
        for value in ["NaN", "inf", "-inf", "Infinity", "1e999"] {
            let hue = meta(&[
                ("property", "hue"),
                ("label", "Hue"),
                ("type", "hue"),
                ("default", value),
            ]);
            refuse(
                &format!("hue default={value}"),
                super::property_kind(&hue, "Hue"),
                "must be finite",
            );
            // The numeric attributes of a number property: min, max, step and the default.
            for attribute in ["min", "max", "step", "default"] {
                let tag = meta(&[
                    ("property", "n"),
                    ("label", "N"),
                    ("type", "number"),
                    (attribute, value),
                ]);
                refuse(
                    &format!("N {attribute}={value}"),
                    super::property_kind(&tag, "N"),
                    "must be finite",
                );
            }
        }
    }
}
