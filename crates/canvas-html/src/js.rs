//! The JavaScript side of the runtime: a QuickJS context with the DOM-shaped globals a
//! SignalRGB effect expects, and a `CanvasRenderingContext2D` implemented in Rust.
//!
//! The host API an effect sees:
//! - `window` (the global object), `document.getElementById(id)`, `canvas.getContext("2d")`
//! - `requestAnimationFrame(cb)` / `cancelAnimationFrame(id)` — the callbacks are queued
//!   and each runs once, in order, on the next frame, as in a browser
//! - `Math.random` (seedable, so a run is reproducible)
//! - `performance.now()` / `Date.now()` — driven by the effect's clock
//! - `console.log` — forwarded to `tracing`
//! - `setTimeout(fn, delay)` — queued with a due time on the effect clock, run on the first
//!   frame at or after that time
//!
//! The canvas' 2D context is a plain JS object whose methods call back into the Rust
//! raster context.
//!
//! # Threading and lifetimes
//!
//! `Effect` requires `Send`, so the host state is behind an `Arc<Mutex<..>>`. The
//! queued animation-frame callbacks and timers live in JavaScript globals, so
//! QuickJS owns them and their lifetime matches the runtime's.
//!
//! **No JavaScript closure may capture a [`Ctx`]**. `Ctx::clone` calls
//! `JS_DupContext`, and a closure that lives in the context's own object list would
//! hold that reference past the runtime's teardown, which trips QuickJS's
//! "list_empty(&rt->gc_obj_list)" assertion. The closures therefore take their
//! context from the call's `this` binding ([`rquickjs::function::This`]) and create
//! their objects through it.

use crate::color::CssColor;
use crate::limits::{Held, CANVAS_BYTES, SEGMENT_BYTES};
use crate::raster::{
    ClipBudget, ConicGradientSpec, Context as RasterContext, FillStyle, LinearGradientSpec,
    RadialGradientSpec, Stops, STOP_BYTES,
};
use rquickjs::function::Opt;
use crate::worker::Watch;
use rquickjs::{qjs, Array, Context, Ctx, Exception, Function, Object, Runtime, TypedArray, U8Clamped, Value};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;
use tiny_skia::{FillRule, LineCap, LineJoin};

/// The shared, mutable Rust state the JS closures reach into.
pub type Shared<T> = std::sync::Arc<std::sync::Mutex<T>>;

/// Total offscreen canvas pixel bytes allowed across all `createElement("canvas")`
/// canvases in one effect (32 MB).
pub const MAX_OFFSCREEN_BYTES: usize = 32 * 1024 * 1024;
/// Default size of a newly created offscreen canvas (per HTML Canvas 2D spec).
pub const DEFAULT_OFFSCREEN_WIDTH: u32 = 300;
pub const DEFAULT_OFFSCREEN_HEIGHT: u32 = 150;
/// Maximum number of load/DOMContentLoaded listeners stored across one effect.
pub const MAX_EVENT_LISTENERS: usize = 64;

/// Shared byte counter for all live offscreen canvases belonging to one effect.
#[derive(Debug, Clone, Default)]
pub struct OffscreenBudget(Arc<AtomicUsize>);

impl OffscreenBudget {
    /// Atomically replaces `old_bytes` with `new_bytes` if the total stays within
    /// [`MAX_OFFSCREEN_BYTES`].
    fn try_replace(&self, old_bytes: usize, new_bytes: usize) -> bool {
        let mut current = self.0.load(Ordering::Relaxed);
        loop {
            let base = current.saturating_sub(old_bytes);
            let Some(next) = base.checked_add(new_bytes) else {
                return false;
            };
            if next > MAX_OFFSCREEN_BYTES {
                return false;
            }
            match self.0.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => return true,
                Err(actual) => current = actual,
            }
        }
    }

    fn release(&self, bytes: usize) {
        self.0.fetch_sub(bytes, Ordering::Relaxed);
    }
}

fn canvas_bytes(width: u32, height: u32) -> Option<usize> {
    if width == 0 || height == 0 {
        return Some(0);
    }
    (width as usize).checked_mul(height as usize)?.checked_mul(4)
}

/// What one offscreen canvas has taken of the pixel limit. The raster owns it, so it is given back
/// once, when the pixels are freed, whatever a script does to the canvas element.
pub(crate) struct PixelCharge {
    budget: OffscreenBudget,
    bytes: usize,
}

impl Drop for PixelCharge {
    fn drop(&mut self) {
        self.budget.release(self.bytes);
    }
}

/// Rust backing handle attached to every JS canvas element (main and offscreen).
struct CanvasData {
    raster: Shared<RasterContext>,
}

impl<'js> rquickjs::class::Trace<'js> for CanvasData {
    fn trace<'a>(&self, _tracer: rquickjs::class::Tracer<'a, 'js>) {}
}

unsafe impl<'js> rquickjs::JsLifetime<'js> for CanvasData {
    type Changed<'to> = CanvasData;
}

impl<'js> rquickjs::class::JsClass<'js> for CanvasData {
    const NAME: &'static str = "__CanvasData";

    type Mutable = rquickjs::class::Readable;

    fn constructor(_ctx: &Ctx<'js>) -> rquickjs::Result<Option<rquickjs::Constructor<'js>>> {
        Ok(None)
    }
}

fn canvas_data<'js>(value: &Value<'js>) -> Option<rquickjs::Class<'js, CanvasData>> {
    rquickjs::Class::<CanvasData>::from_value(value).ok()
}

fn canvas_raster<'js>(obj: &Object<'js>) -> rquickjs::Result<Option<Shared<RasterContext>>> {
    let Some(val) = read::<Value<'js>>(obj, "__canvasData")? else {
        return Ok(None);
    };
    let Some(data) = canvas_data(&val) else {
        return Ok(None);
    };
    Ok(data.try_borrow().ok().map(|d| d.raster.clone()))
}

/// Converts a JS canvas dimension to a valid pixel edge, throwing `RangeError` if it
/// exceeds [`crate::MAX_CANVAS_EDGE`]. Zero, negative, NaN, and non-finite values become 0
/// so no memory is allocated.
fn parse_canvas_dim(ctx: &Ctx<'_>, value: f64) -> rquickjs::Result<u32> {
    if !value.is_finite() || value <= 0.0 {
        return Ok(0);
    }
    let floored = value.floor();
    if floored > crate::MAX_CANVAS_EDGE as f64 {
        return Err(Exception::throw_range(
            ctx,
            &format!("canvas edge {floored} exceeds {} per edge", crate::MAX_CANVAS_EDGE),
        ));
    }
    Ok(floored as u32)
}

/// The host's Rust state: the canvas pixel buffer, the clock, and the random source.
pub struct Host {
    /// The main canvas' pixel buffer. Drawing goes here.
    pub raster: Shared<RasterContext>,
    /// Shared offscreen canvas byte budget for this effect.
    pub offscreen_budget: OffscreenBudget,
    /// Shared clip-mask byte budget for this effect.
    pub clip_budget: ClipBudget,
    /// The effect clock in milliseconds.
    pub now_ms: f64,
    /// The seeded random source.
    pub rng: Rng,
    /// The deadline of the script call in progress, for the calls that do long work in Rust.
    deadline: Deadline,
}

impl Host {
    fn new(raster: RasterContext, deadline: Deadline) -> Self {
        let clip_budget = ClipBudget::default();
        let mut raster = raster;
        raster.set_clip_budget(clip_budget.clone());
        raster.set_held(deadline.held.clone());
        Self {
            deadline,
            raster: std::sync::Arc::new(std::sync::Mutex::new(raster)),
            offscreen_budget: OffscreenBudget::default(),
            clip_budget,
            now_ms: 0.0,
            rng: Rng::new(0x1234_5678),
        }
    }
}

/// A gradient's parsed geometry and stops (#941). The data lives in a QuickJS class
/// instance held by the gradient object the script sees, so the painter reads one
/// Rust value per fill instead of re-reading the geometry and every stop out of
/// JavaScript objects, and a gradient the script drops is collected with its
/// instance — nothing on the Rust side retains it. The stops sit behind a mutex
/// because `addColorStop` can arrive at any time, before or after fills.
struct GradientData {
    geometry: GradientGeometry,
    stops: Shared<Arc<Stops>>,
    /// The stops of every gradient the runtime holds, counted together.
    total: StopCount,
}

type StopCount = std::sync::Arc<std::sync::atomic::AtomicUsize>;

/// The most one path operation adds to the held bytes.
const PATH_OP_BYTES: usize = 16 * SEGMENT_BYTES;
// `__wireCanvas` caps the script's half of the saved states with this number written out.
const _: () = assert!(crate::raster::MAX_SAVED_STATES == 256);
/// The most stops one gradient holds, and all gradients of one effect together. More are left
/// out: stops are kept in Rust, where [`JS_MEMORY_LIMIT`] does not count.
const MAX_GRADIENT_STOPS: usize = 16_384;
const MAX_ALL_STOPS: usize = 100_000;
/// The most pixels one `createImageData` or `getImageData` call gives: the largest canvas a file
/// may declare, so all of it can be read back.
const MAX_IMAGE_PIXELS: u64 = (crate::MAX_CANVAS_EDGE as u64) * (crate::MAX_CANVAS_EDGE as u64);

impl Drop for GradientData {
    fn drop(&mut self) {
        let held = self.stops.lock().map(|stops| stops.len()).unwrap_or(0);
        self.total.fetch_sub(held, std::sync::atomic::Ordering::Relaxed);
    }
}

enum GradientGeometry {
    Linear { x0: f32, y0: f32, x1: f32, y1: f32 },
    Radial { x0: f32, y0: f32, r0: f32, x1: f32, y1: f32, r1: f32 },
    Conic { start_angle: f64, x: f32, y: f32 },
}

impl GradientData {
    fn new(geometry: GradientGeometry, total: StopCount, held: Held) -> Self {
        Self { geometry, total, stops: Arc::new(std::sync::Mutex::new(Arc::new(Stops::new(held)))) }
    }

    /// What the next stop adds to the held bytes: a list a style still shares is copied first.
    fn next_stop_bytes(&self) -> usize {
        self.stops.lock().map_or(0, |stops| {
            let copy = if Arc::strong_count(&stops) > 1 { stops.len() * STOP_BYTES } else { 0 };
            copy + STOP_BYTES
        })
    }

    fn fill_style(&self) -> FillStyle {
        let stops = self.stops.lock().map(|stops| stops.clone()).unwrap_or_default();
        match self.geometry {
            GradientGeometry::Linear { x0, y0, x1, y1 } => {
                FillStyle::Linear(LinearGradientSpec { x0, y0, x1, y1, stops })
            }
            GradientGeometry::Radial { x0, y0, r0, x1, y1, r1 } => {
                FillStyle::Radial(RadialGradientSpec { x0, y0, r0, x1, y1, r1, stops })
            }
            GradientGeometry::Conic { start_angle, x, y } => {
                FillStyle::Conic(ConicGradientSpec { start_angle, x, y, stops })
            }
        }
    }

    fn push_stop(&self, offset: f32, color: CssColor) {
        use std::sync::atomic::Ordering;
        if let Ok(mut stops) = self.stops.lock() {
            if stops.len() >= MAX_GRADIENT_STOPS || self.total.load(Ordering::Relaxed) >= MAX_ALL_STOPS {
                return;
            }
            self.total.fetch_add(1, Ordering::Relaxed);
            Arc::make_mut(&mut stops).push(offset, color);
        }
    }
}

// The data holds no JavaScript values, so there is nothing to trace; ignoring a
// trace can only leak a cycle, and the data cannot form one.
impl<'js> rquickjs::class::Trace<'js> for GradientData {
    fn trace<'a>(&self, _tracer: rquickjs::class::Tracer<'a, 'js>) {}
}

unsafe impl<'js> rquickjs::JsLifetime<'js> for GradientData {
    type Changed<'to> = GradientData;
}

impl<'js> rquickjs::class::JsClass<'js> for GradientData {
    const NAME: &'static str = "__GradientData";

    type Mutable = rquickjs::class::Readable;

    fn constructor(
        _ctx: &Ctx<'js>,
    ) -> rquickjs::Result<Option<rquickjs::Constructor<'js>>> {
        Ok(None)
    }
}

/// The parsed gradient held under `__gradientData` on a gradient object, if the
/// value stored there is one (#941).
fn gradient_data<'js>(value: &Value<'js>) -> Option<rquickjs::Class<'js, GradientData>> {
    rquickjs::Class::<GradientData>::from_value(value).ok()
}

/// A small, fast, seedable PRNG. The reference harness uses mulberry32; matching it
/// makes a Rust run comparable with a Chromium run when the same seed is used.
#[derive(Debug, Clone)]
pub struct Rng {
    state: u32,
}

impl Rng {
    pub fn new(seed: u32) -> Self {
        Self { state: seed }
    }

    /// mulberry32, the generator the reference Chromium harness uses.
    pub fn next_unit(&mut self) -> f64 {
        self.state = self.state.wrapping_add(0x6d2b_79f5);
        let mut t = self.state;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        ((t ^ (t >> 14)) as f64) / 4_294_967_296.0
    }
}

/// The longest log line or error message taken from a script, in bytes. The text is kept in Rust,
/// where [`JS_MEMORY_LIMIT`] does not count.
pub const MAX_MESSAGE: usize = 4096;

/// `text` cut to [`MAX_MESSAGE`].
pub fn shortened(text: String) -> String {
    if text.len() <= MAX_MESSAGE {
        return text;
    }
    let end = (0..=MAX_MESSAGE).rev().find(|at| text.is_char_boundary(*at)).unwrap_or(0);
    // A new string: cutting the old one in place would keep its whole buffer.
    format!("{}…", &text[..end])
}

/// The global the queued animation-frame callbacks are stored in, oldest first.
/// Each entry is `[id, callback]` (#940).
pub const RAF_SLOT: &str = "__rafCbs";
/// The callbacks of the frame in progress, in the same form. A callback canceled by an
/// earlier one of the same frame has `null` in its entry.
pub const RAF_RUNNING_SLOT: &str = "__rafRunning";
/// The most callbacks one frame may queue. A browser has no limit, but a script that queues
/// several new functions in each callback multiplies its own work every frame.
pub const MAX_QUEUED_FRAMES: usize = 64;
/// The global the queued timers are stored in. Each entry is `[id, due_ms, callback]`.
pub const TIMEOUT_SLOT: &str = "__timeouts";
/// The timers of the frame in progress. One canceled during the frame holds `null` as its callback.
pub const TIMEOUT_RUNNING_SLOT: &str = "__timeoutsRunning";
/// The global the active intervals are stored in. Each entry is `[id, next_due_ms, interval_ms, callback]`.
pub const INTERVAL_SLOT: &str = "__intervals";
/// The intervals of the frame in progress. One canceled during the frame holds `null` as its callback.
pub const INTERVAL_RUNNING_SLOT: &str = "__intervalsRunning";
/// Maximum combined active timeouts and intervals per effect.
pub const MAX_TIMERS: usize = 128;
/// Minimum effective interval in milliseconds (one frame at 60 Hz).
pub const MIN_INTERVAL_MS: f64 = 16.0;
/// The global holding queued `DOMContentLoaded` and `load` listeners.
pub const EVENT_LISTENERS_SLOT: &str = "__eventListeners";
/// Private non-writable globals holding the original `engine.audio` object and its
/// backing `Float32Array(200)` so replacing `engine` or `engine.audio` only breaks
/// the script itself.
const AUDIO_OBJ_SLOT: &str = "__engineAudioObj";
const AUDIO_FREQ_SLOT: &str = "__engineAudioFreq";

/// Updates the effect's private `engine.audio` backing object and 200-bin
/// `Float32Array` in place without allocating. Exceptions caused by a script
/// freezing or overriding properties on `engine.audio` are swallowed so the
/// script can only break itself.
pub fn set_audio(ctx: &Ctx<'_>, frame: &crate::audio::AudioFrame) {
    let globals = ctx.globals();
    if let Ok(freq) = globals.get::<_, TypedArray<'_, f32>>(AUDIO_FREQ_SLOT) {
        let byte_len = crate::audio::FREQ_BINS * std::mem::size_of::<f32>();
        if let Some(mut raw) = freq.as_raw() {
            if raw.len() == byte_len {
                // SAFETY: `freq` is alive for the duration of this call on the JS thread,
                // and writing bytes avoids any `f32` alignment assumption on the buffer.
                let dst = unsafe { raw.as_mut() };
                for (chunk, sample) in dst.as_chunks_mut::<4>().0.iter_mut().zip(frame.freq.iter()) {
                    chunk.copy_from_slice(&sample.to_ne_bytes());
                }
            }
        }
    } else {
        let _ = ctx.catch();
    }
    if let Ok(obj) = globals.get::<_, Object<'_>>(AUDIO_OBJ_SLOT) {
        if obj.set("level", frame.level).is_err() {
            let _ = ctx.catch();
        }
        if obj.set("density", frame.density).is_err() {
            let _ = ctx.catch();
        }
    } else {
        let _ = ctx.catch();
    }
}

/// True when a `DOMContentLoaded` listener, a `load` listener, `window.onload`,
/// or a global `onReady` property may need to run after the scripts finish.
///
/// Uses `Object.getOwnPropertyDescriptor` inside JS so hostile getters are never
/// invoked during the presence probe.
pub fn has_load_events(ctx: &Ctx<'_>) -> bool {
    let globals = ctx.globals();
    let Ok(func) = globals.get::<_, Function<'_>>("__hasLoadEvents") else {
        return false;
    };
    func.call::<_, bool>(()).unwrap_or(false)
}

/// Runs queued `DOMContentLoaded` listeners, `load` listeners, `window.onload`
/// (aliased by `document.body.onload`), and optionally `onReady()` once, clearing
/// and marking load complete first so reassigning `onload` never re-runs it.
/// Returns `Ok(Some(message))` if a handler threw a non-timeout script error.
pub fn fire_load_events(ctx: &Ctx<'_>, call_on_ready: bool) -> rquickjs::Result<Option<String>> {
    let globals = ctx.globals();
    let Ok(func) = globals.get::<_, Function<'_>>("__fireLoadEvents") else {
        return Ok(None);
    };
    let result: Value<'_> = func.call((call_on_ready,))?;
    if let Some(s) = result.as_string() {
        let msg = shortened(s.to_string().unwrap_or_default());
        if !msg.is_empty() {
            return Ok(Some(msg));
        }
    }
    Ok(None)
}

/// True when any executable code in `scripts` calls `onReady(...)` (outside a
/// `function onReady` declaration, comments, strings, template text, or regex literals).
pub fn script_calls_on_ready(scripts: &[&str]) -> bool {
    scripts.iter().any(|src| calls_on_ready(src))
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$'
}

fn is_ident_part(b: u8) -> bool {
    is_ident_start(b) || b.is_ascii_digit()
}

fn calls_on_ready(src: &str) -> bool {
    let bytes = src.as_bytes();
    let mut i = 0usize;
    let mut prev_word = String::new();
    let mut prev_was_dot = false;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        // Skip line and block comments.
        if b == b'/' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'/' {
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            if bytes[i + 1] == b'*' {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                i = (i + 2).min(bytes.len());
                continue;
            }
        }
        // Skip single- and double-quoted strings and template literal text.
        if b == b'"' || b == b'\'' || b == b'`' {
            let quote = b;
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i = (i + 2).min(bytes.len());
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            prev_word.clear();
            prev_was_dot = false;
            continue;
        }
        if is_ident_start(b) {
            let start = i;
            i += 1;
            while i < bytes.len() && is_ident_part(bytes[i]) {
                i += 1;
            }
            let word = &src[start..i];
            if word == "onReady" && (prev_was_dot || prev_word != "function") {
                let mut j = i;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'(' {
                    return true;
                }
            }
            prev_word.clear();
            prev_word.push_str(word);
            prev_was_dot = false;
            continue;
        }
        prev_was_dot = b == b'.';
        if !prev_was_dot {
            prev_word.clear();
        }
        i += 1;
    }
    false
}

/// Sets up the whole JS environment: `window`, `document`, `console`, `Math.random`,
/// `performance`, `requestAnimationFrame` and `setTimeout`.
///
/// `host` is shared with the drawing methods; `canvas_id` is the id the effect looks the canvas up with.
pub fn setup<'js>(
    ctx: Ctx<'js>,
    host: Shared<Host>,
    canvas_id: &str,
    width: u32,
    height: u32,
    seed: u32,
) -> rquickjs::Result<()> {
    let globals = ctx.globals();

    // The seed makes the effect's random sequence reproducible.
    if let Ok(mut host) = host.lock() {
        host.rng = Rng::new(seed);
    }

    // The queues of animation-frame callbacks and zero-delay timers. Both are
    // JavaScript values, so QuickJS owns their lifetime.
    globals.set(RAF_SLOT, Array::new(ctx.clone()))?;
    globals.set(RAF_RUNNING_SLOT, Array::new(ctx.clone()))?;
    globals.set(TIMEOUT_SLOT, Array::new(ctx.clone()))?;
    globals.set(TIMEOUT_RUNNING_SLOT, Array::new(ctx.clone()))?;
    globals.set(INTERVAL_SLOT, Array::new(ctx.clone()))?;
    globals.set(INTERVAL_RUNNING_SLOT, Array::new(ctx.clone()))?;
    // The engine reads these two of its own while it builds an error, the stop of a script that ran
    // out of time included, and a browser effect has no use for them: setting them does nothing.
    ctx.eval::<(), _>(
        "Object.defineProperties(Error, { \
         prepareStackTrace: { configurable: false, get: function () {}, set: function () {} }, \
         stackTraceLimit: { configurable: false, get: function () { return 10; }, set: function () {} } });",
    )?;
    // Event listener queue and helpers shared by window, document, and every canvas.
    ctx.eval::<(), _>(format!(
        "(function (global) {{ \
           var dcl = []; var load = []; \
           var loadDone = false; \
           var max = {MAX_EVENT_LISTENERS}; \
           function add(type, fn) {{ \
             if (loadDone) {{ return; }} \
             if (typeof fn !== 'function') {{ return; }} \
             var list = type === 'DOMContentLoaded' ? dcl : (type === 'load' ? load : null); \
             if (!list) {{ return; }} \
             if (list.indexOf(fn) >= 0) {{ return; }} \
             if (dcl.length + load.length >= max) {{ return; }} \
             list.push(fn); \
           }} \
           function remove(type, fn) {{ \
             var list = type === 'DOMContentLoaded' ? dcl : (type === 'load' ? load : null); \
             if (!list) {{ return; }} \
             var idx = list.indexOf(fn); \
             if (idx >= 0) {{ list.splice(idx, 1); }} \
           }} \
           function hasProp(name) {{ \
             var d = Object.getOwnPropertyDescriptor(global, name); \
             if (!d) {{ return false; }} \
             if (d.get) {{ return true; }} \
             return typeof d.value === 'function'; \
           }} \
           Object.defineProperty(global, '{EVENT_LISTENERS_SLOT}', {{ value: {{ add: add, remove: remove }} }}); \
           Object.defineProperty(global, '__hasLoadEvents', {{ value: function () {{ \
             return dcl.length > 0 || load.length > 0 || hasProp('onload') || hasProp('onReady'); \
           }} }}); \
           Object.defineProperty(global, '__fireLoadEvents', {{ value: function (callOnReady) {{ \
             if (loadDone) {{ return ''; }} \
             loadDone = true; \
             var firstErr = ''; \
             function record(e) {{ \
               if (!firstErr) {{ firstErr = String(e && e.stack ? e + '\\n' + e.stack : e); }} \
             }} \
             var dclSnap = dcl; var loadSnap = load; \
             dcl = []; load = []; \
             var batches = [['DOMContentLoaded', dclSnap], ['load', loadSnap]]; \
             for (var b = 0; b < batches.length; b++) {{ \
               var type = batches[b][0]; var list = batches[b][1]; \
               for (var i = 0; i < list.length; i++) {{ \
                 try {{ list[i]({{ type: type }}); }} catch (e) {{ record(e); }} \
               }} \
             }} \
             var onloadFn; \
             try {{ onloadFn = global.onload; }} catch (e) {{ record(e); onloadFn = null; }} \
             if (typeof onloadFn === 'function') {{ \
               try {{ onloadFn.call(global, {{ type: 'load' }}); }} catch (e) {{ record(e); }} \
             }} \
             if (callOnReady) {{ \
               var readyFn; \
               try {{ readyFn = global.onReady; }} catch (e) {{ record(e); readyFn = null; }} \
               if (typeof readyFn === 'function' && readyFn !== onloadFn && loadSnap.indexOf(readyFn) < 0 && dclSnap.indexOf(readyFn) < 0) {{ \
                 try {{ readyFn.call(global); }} catch (e) {{ record(e); }} \
               }} \
             }} \
             return firstErr; \
           }} }}); \
           global.addEventListener = add; \
           global.removeEventListener = remove; \
         }})(this);"
    ).as_str())?;
    // `window` is the global object.
    globals.set("window", globals.clone())?;
    globals.set("innerWidth", width)?;
    globals.set("innerHeight", height)?;

    // SignalRGB-compatible `engine.audio`, initialized to clean silence. Each effect
    // gets its own object and Float32Array(200), so mutating or replacing `engine`,
    // `engine.audio`, or `freq` affects only this effect.
    let silence = crate::audio::AudioFrame::silence();
    let audio_freq = TypedArray::<f32>::new_copy(ctx.clone(), silence.freq)?;
    let audio_obj = Object::new(ctx.clone())?;
    audio_obj.set("level", silence.level)?;
    audio_obj.set("density", silence.density)?;
    audio_obj.set("freq", audio_freq.clone())?;
    let engine_obj = Object::new(ctx.clone())?;
    engine_obj.set("audio", audio_obj.clone())?;
    globals.set("engine", engine_obj)?;
    globals.set("__tmpAudioObj", audio_obj)?;
    globals.set("__tmpAudioFreq", audio_freq)?;
    ctx.eval::<(), _>(format!(
        "Object.defineProperty(this, '{AUDIO_OBJ_SLOT}', {{ value: __tmpAudioObj, writable: false, configurable: false, enumerable: false }}); \
         Object.defineProperty(this, '{AUDIO_FREQ_SLOT}', {{ value: __tmpAudioFreq, writable: false, configurable: false, enumerable: false }}); \
         delete this.__tmpAudioObj; delete this.__tmpAudioFreq;"
    ).as_str())?;

    // `Math.random` is replaced with a seeded generator, so a run is reproducible.
    let math = globals.get::<_, Object<'js>>("Math")?;
    let random_host = host.clone();
    let random_fn = Function::new(ctx.clone(), move |c: Ctx<'js>| -> rquickjs::Result<f64> {
        let (value, deadline) = random_host
            .lock()
            .map(|mut host| (host.rng.next_unit(), host.deadline.clone()))
            .expect("host mutex poisoned");
        in_time(&deadline, &c)?;
        Ok(value)
    })?;
    math.set("random", random_fn)?;

    // `console.log` forwards to tracing. The four names are aliases made in
    // JavaScript, so no function object has to be cloned (cloning one leaks a context
    // reference in rquickjs).
    let console = Object::new(ctx.clone())?;
    let log_host = host.clone();
    let log_fn = Function::new(ctx.clone(), move |c: Ctx<'js>, args: rquickjs::function::Rest<Value<'js>>| {
        let deadline = log_host.lock().map(|h| h.deadline.clone()).expect("host mutex poisoned");
        in_time(&deadline, &c)?;
        let mut text = String::new();
        for v in &args.0 {
            if text.len() >= MAX_MESSAGE {
                break;
            }
            if !text.is_empty() {
                text.push(' ');
            }
            match v.as_string() {
                Some(s) => text.push_str(&s.to_string().unwrap_or_default()),
                None => text.push_str("<value>"),
            }
        }
        tracing::debug!("[effect] {}", shortened(text));
        Ok::<(), rquickjs::Error>(())
    })?;
    let _ = console.set("log", log_fn);
    let _ = globals.set("console", console);
    // `info`, `warn` and `error` are the same function.
    ctx.eval::<(), _>(
        "console.info = console.log; console.warn = console.log; console.error = console.log;",
    )?;

    // The canvas element and its 2D context are built once, here, so the closures
    // never have to create an object.
    //
    // `addColorStop` is one function shared by every gradient: it appends the stop to
    // the parsed data the gradient object holds, so a dropped gradient is collected
    // by QuickJS with everything it owns (#941). It is exposed to the script through a
    // small JavaScript wrapper, so no JavaScript function object has to be cloned
    // (cloning one leaks a context reference in rquickjs).
    let stop_deadline = host.lock().map(|h| h.deadline.clone()).expect("host mutex poisoned");
    let add_color_stop = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>, object: Object<'js>, offset: f64, color: String| -> rquickjs::Result<()> {
        in_time(&stop_deadline, object.ctx())?;
        // A colour that does not parse, or a non-finite offset, adds no stop (#940):
        // the gradient a browser builds keeps its other stops untouched.
        let Some(css) = crate::color::parse(&color) else {
            return Ok(());
        };
        if !offset.is_finite() {
            return Ok(());
        }
        if let Some(value) = read::<Value<'js>>(&object, "__gradientData")? {
            if let Some(data) = gradient_data(&value) {
                if let Ok(data) = data.try_borrow() {
                    stop_deadline.room(object.ctx(), data.next_stop_bytes())?;
                    data.push_stop(offset as f32, css);
                }
            }
        }
        Ok(())
    })?;
    globals.set("__addColorStop", add_color_stop)?;
    // The gradient factory is a JavaScript function, defined once. The Rust side calls it
    // through the global, so no function object is cloned into a closure.
    ctx.eval::<(), _>(
        "function __makeGradient() { return { addColorStop: function (offset, color) { __addColorStop(this, offset, color); } }; }",
    )?;
    // Whether a style value may be assigned to fillStyle/strokeStyle: a colour string
    // the parser accepts, or one of this runtime's gradient objects (#940).
    let dl = host.lock().map(|h| h.deadline.clone()).expect("host mutex poisoned");
    let valid_color = Function::new(ctx.clone(), move |value: Value<'js>| -> rquickjs::Result<bool> {
        in_time(&dl, value.ctx())?;
        let Some(text) = value.as_string() else {
            return Ok(false);
        };
        Ok(crate::color::parse(&text.to_string().unwrap_or_default()).is_some())
    })?;
    globals.set("__validColor", valid_color)?;
    let dl = host.lock().map(|h| h.deadline.clone()).expect("host mutex poisoned");
    let valid_style = Function::new(ctx.clone(), move |value: Value<'js>| -> rquickjs::Result<bool> {
        in_time(&dl, value.ctx())?;
        if let Some(text) = value.as_string() {
            let text = text.to_string().unwrap_or_default();
            return Ok(crate::color::parse(&text).is_some());
        }
        match value.as_object() {
            Some(object) => Ok(gradient_style(object)?.is_some()),
            None => Ok(false),
        }
    })?;
    globals.set("__validStyle", valid_style)?;
    let (main_raster, deadline, offscreen_budget, clip_budget) = host
        .lock()
        .map(|h| {
            (
                h.raster.clone(),
                h.deadline.clone(),
                h.offscreen_budget.clone(),
                h.clip_budget.clone(),
            )
        })
        .expect("host mutex poisoned");

    // Shared JS helper to install accessors, defaults, state stack, and resize hooks
    // on every canvas element and its 2D context (main and offscreen).
    let resize_deadline = deadline.clone();
    let resize_fn = Function::new(
        ctx.clone(),
        move |this: rquickjs::function::This<Value<'js>>, canvas_obj: Object<'js>, new_w_val: f64, new_h_val: f64| -> rquickjs::Result<()> {
            let c = this.0.ctx().clone();
            in_time(&resize_deadline, &c)?;
            let Some(data_val) = read::<Value<'js>>(&canvas_obj, "__canvasData")? else {
                return Ok(());
            };
            let Some(data_cls) = canvas_data(&data_val) else {
                return Ok(());
            };
            let new_w = parse_canvas_dim(&c, new_w_val)?;
            let new_h = parse_canvas_dim(&c, new_h_val)?;
            let Some(new_bytes) = canvas_bytes(new_w, new_h) else {
                return Err(Exception::throw_range(
                    &c,
                    "offscreen canvas limit reached (32 MB per effect)",
                ));
            };
            let raster = data_cls.borrow().raster.clone();
            let charge = locked(&raster, &resize_deadline.held)
                .and_then(|r| r.pixel_charge.as_ref().map(|c| (c.budget.clone(), c.bytes)));
            if let Some((budget, old_bytes)) = &charge {
                if !budget.try_replace(*old_bytes, new_bytes) {
                    // Give unreferenced temporary canvases one chance to be collected before failing.
                    let fits = resize_deadline.may_collect() && {
                        c.run_gc();
                        budget.try_replace(*old_bytes, new_bytes)
                    };
                    if !fits {
                        return Err(Exception::throw_range(
                            &c,
                            "offscreen canvas limit reached (32 MB per effect)",
                        ));
                    }
                }
            }
            let res = if let Some(mut r) = locked(&raster, &resize_deadline.held) {
                let res = r.reset_canvas(new_w, new_h);
                if let (Ok(()), Some(c)) = (&res, r.pixel_charge.as_mut()) {
                    c.bytes = new_bytes;
                }
                res
            } else {
                Ok(())
            };
            if let Err(msg) = res {
                if let Some((budget, old_bytes)) = &charge {
                    // Roll back reservation on allocation failure.
                    budget.try_replace(new_bytes, *old_bytes);
                }
                return Err(Exception::throw_range(&c, &msg));
            }
            canvas_obj.set("__width", new_w)?;
            canvas_obj.set("__height", new_h)?;
            if let Some(reset_ctx) = read::<Function<'js>>(&canvas_obj, "__resetContextState")? {
                let _: Value<'js> = reset_ctx.call(())?;
            }
            Ok(())
        },
    )?;
    globals.set("__resizeCanvas", resize_fn)?;
    ctx.eval::<(), _>(
        "function __wireCanvas(element, context) { \
           var composites = ['source-over','lighter','copy','source','destination','destination-over',\
                             'source-in','destination-in','source-out','destination-out',\
                             'source-atop','destination-atop','xor']; \
           var caps = ['butt','round','square']; \
           var joins = ['miter','round','bevel']; \
           function resetState() { \
             context.__fillStyle = '#000000'; \
             context.__strokeStyle = '#000000'; \
             context.__globalAlpha = 1; \
             context.__lineWidth = 1; \
             context.__lineCap = 'butt'; \
             context.__lineJoin = 'miter'; \
             context.__miterLimit = 10; \
             context.__lineDashOffset = 0; \
             context.__shadowBlur = 0; \
             context.__shadowColor = 'rgba(0, 0, 0, 0)'; \
             context.__shadowOffsetX = 0; \
             context.__shadowOffsetY = 0; \
             context.__globalCompositeOperation = 'source-over'; \
             stack.length = 0; \
           } \
           var stack = []; \
           var nativeSave = context.save; \
           var nativeRestore = context.restore; \
           context.save = function () { \
             nativeSave.call(context); \
             if (stack.length >= 256) { stack.shift(); } \
             stack.push([context.__fillStyle, context.__strokeStyle, context.__globalAlpha, context.__lineWidth, \
               context.__lineCap, context.__lineJoin, context.__miterLimit, context.__lineDashOffset, \
               context.__shadowBlur, context.__shadowColor, context.__shadowOffsetX, context.__shadowOffsetY, \
               context.__globalCompositeOperation]); \
           }; \
           context.restore = function () { \
             if (!stack.length) { return; } \
             var s = stack.pop(); \
             nativeRestore.call(context); \
             context.__fillStyle = s[0]; context.__strokeStyle = s[1]; context.__globalAlpha = s[2]; \
             context.__lineWidth = s[3]; context.__lineCap = s[4]; context.__lineJoin = s[5]; \
             context.__miterLimit = s[6]; context.__lineDashOffset = s[7]; context.__shadowBlur = s[8]; \
             context.__shadowColor = s[9]; context.__shadowOffsetX = s[10]; context.__shadowOffsetY = s[11]; \
             context.__globalCompositeOperation = s[12]; \
           }; \
           Object.defineProperty(element, '__resetContextState', { value: resetState }); \
           resetState(); \
           Object.defineProperties(context, { \
             fillStyle: { enumerable: true, configurable: true, \
               get: function () { return this.__fillStyle; }, \
               set: function (v) { if (__validStyle(v)) { this.__fillStyle = v; } } }, \
             strokeStyle: { enumerable: true, configurable: true, \
               get: function () { return this.__strokeStyle; }, \
               set: function (v) { if (__validStyle(v)) { this.__strokeStyle = v; } } }, \
             globalAlpha: { enumerable: true, configurable: true, \
               get: function () { return this.__globalAlpha; }, \
               set: function (v) { var n = +v; if (Number.isFinite(n) && n >= 0 && n <= 1) { this.__globalAlpha = n; } } }, \
             lineWidth: { enumerable: true, configurable: true, \
               get: function () { return this.__lineWidth; }, \
               set: function (v) { var n = +v; if (Number.isFinite(n) && n > 0) { this.__lineWidth = n; } } }, \
             lineCap: { enumerable: true, configurable: true, \
               get: function () { return this.__lineCap; }, \
               set: function (v) { if (caps.indexOf(v) >= 0) { this.__lineCap = v; } } }, \
             lineJoin: { enumerable: true, configurable: true, \
               get: function () { return this.__lineJoin; }, \
               set: function (v) { if (joins.indexOf(v) >= 0) { this.__lineJoin = v; } } }, \
             miterLimit: { enumerable: true, configurable: true, \
               get: function () { return this.__miterLimit; }, \
               set: function (v) { var n = +v; if (Number.isFinite(n) && n > 0) { this.__miterLimit = n; } } }, \
             lineDashOffset: { enumerable: true, configurable: true, \
               get: function () { return this.__lineDashOffset; }, \
               set: function (v) { var n = +v; if (Number.isFinite(n)) { this.__lineDashOffset = n; } } }, \
             shadowBlur: { enumerable: true, configurable: true, \
               get: function () { return this.__shadowBlur; }, \
               set: function (v) { var n = +v; if (Number.isFinite(n) && n >= 0) { this.__shadowBlur = n > 64 ? 64 : n; } } }, \
             shadowColor: { enumerable: true, configurable: true, \
               get: function () { return this.__shadowColor; }, \
               set: function (v) { if (__validColor(v)) { this.__shadowColor = v; } } }, \
             shadowOffsetX: { enumerable: true, configurable: true, \
               get: function () { return this.__shadowOffsetX; }, \
               set: function (v) { var n = +v; if (Number.isFinite(n)) { this.__shadowOffsetX = n; } } }, \
             shadowOffsetY: { enumerable: true, configurable: true, \
               get: function () { return this.__shadowOffsetY; }, \
               set: function (v) { var n = +v; if (Number.isFinite(n)) { this.__shadowOffsetY = n; } } }, \
             globalCompositeOperation: { enumerable: true, configurable: true, \
               get: function () { return this.__globalCompositeOperation; }, \
               set: function (v) { if (composites.indexOf(v) >= 0) { this.__globalCompositeOperation = v; } } } \
           }); \
           Object.defineProperties(element, { \
             width: { enumerable: true, configurable: true, \
               get: function () { return this.__width; }, \
               set: function (v) { __resizeCanvas(this, +v, this.__height); } }, \
             height: { enumerable: true, configurable: true, \
               get: function () { return this.__height; }, \
               set: function (v) { __resizeCanvas(this, this.__width, +v); } } \
           }); \
           element.style = {}; \
           element.addEventListener = __eventListeners.add; \
           element.removeEventListener = __eventListeners.remove; \
           element.getContext = function (kind) { return kind === '2d' ? context : null; }; \
         }",
    )?;

    let element = make_canvas_element(
        ctx.clone(),
        canvas_id,
        width,
        height,
        main_raster,
        deadline.clone(),
    )?;
    let main_ctx: Object<'js> = element.get::<_, Function<'js>>("getContext")?.call((rquickjs::function::This(element.clone()), "2d"))?;
    globals.set("__canvasContext", main_ctx)?;
    globals.set("__canvasElement", element)?;

    // `document.getElementById(id)` returns the main canvas element.
    let wanted_id = canvas_id.to_string();
    let dl = deadline.clone();
    let get_element_by_id = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>, id: String| -> rquickjs::Result<Object<'js>> {
        in_time(&dl, _this.0.ctx())?;
        if id != wanted_id {
            return Object::new(_this.0.ctx().clone());
        }
        let globals = _this.0.ctx().globals();
        globals.get::<_, Object<'js>>("__canvasElement")
    })?;

    let make_deadline = deadline.clone();
    let create_element = Function::new(
        ctx.clone(),
        move |this: rquickjs::function::This<Value<'js>>, tag: String| -> rquickjs::Result<Object<'js>> {
            let c = this.0.ctx().clone();
            let deadline = &make_deadline;
            in_time(deadline, &c)?;
            if !tag.eq_ignore_ascii_case("canvas") {
                return Err(Exception::throw_message(
                    &c,
                    &format!("document.createElement(\"{tag}\") is not supported; only \"canvas\" is available"),
                ));
            }
            let (w, h) = (DEFAULT_OFFSCREEN_WIDTH, DEFAULT_OFFSCREEN_HEIGHT);
            let bytes = canvas_bytes(w, h).ok_or_else(|| {
                Exception::throw_range(&c, "offscreen canvas limit reached (32 MB per effect)")
            })?;
            deadline.room(&c, CANVAS_BYTES)?;
            if !offscreen_budget.try_replace(0, bytes) {
                let fits = deadline.may_collect() && {
                    c.run_gc();
                    offscreen_budget.try_replace(0, bytes)
                };
                if !fits {
                    return Err(Exception::throw_range(
                        &c,
                        "offscreen canvas limit reached (32 MB per effect)",
                    ));
                }
            }
            let mut off_raster = RasterContext::new(w, h);
            off_raster.set_clip_budget(clip_budget.clone());
            off_raster.set_held(deadline.held.clone());
            off_raster.pixel_charge = Some(PixelCharge { budget: offscreen_budget.clone(), bytes });
            let shared = std::sync::Arc::new(std::sync::Mutex::new(off_raster));
            make_canvas_element(c.clone(), "", w, h, shared, deadline.clone())
        },
    )?;

    let document = Object::new(ctx.clone())?;
    document.set("getElementById", get_element_by_id)?;
    document.set("createElement", create_element)?;
    globals.set("document", document)?;
    ctx.eval::<(), _>(format!(
        "(function (doc, w, h) {{ \
           function sizeProps(obj) {{ \
             Object.defineProperties(obj, {{ \
               clientWidth: {{ value: w, writable: false, enumerable: true, configurable: true }}, \
               clientHeight: {{ value: h, writable: false, enumerable: true, configurable: true }}, \
               offsetWidth: {{ value: w, writable: false, enumerable: true, configurable: true }}, \
               offsetHeight: {{ value: h, writable: false, enumerable: true, configurable: true }} \
             }}); \
             return obj; \
           }} \
           doc.body = sizeProps({{ style: {{}}, appendChild: function (node) {{ return node; }} }}); \
           Object.defineProperty(doc.body, 'onload', {{ \
             enumerable: true, configurable: true, \
             get: function () {{ return window.onload; }}, \
             set: function (v) {{ window.onload = v; }} \
           }}); \
           doc.documentElement = sizeProps({{ style: {{}} }}); \
           function matchesCanvas(sel) {{ \
             if (typeof sel !== 'string') {{ sel = String(sel); }} \
             var s = sel.trim(); \
             var lower = s.toLowerCase(); \
             if (lower === 'canvas') {{ return true; }} \
             var id = window.__canvasElement ? window.__canvasElement.id : ''; \
             if (!id) {{ return false; }} \
             return s === '#' + id || lower === 'canvas#' + id.toLowerCase(); \
           }} \
           doc.getElementsByTagName = function (tag) {{ \
             var s = (typeof tag === 'string' ? tag : String(tag)).trim().toLowerCase(); \
             return s === 'canvas' && window.__canvasElement ? [window.__canvasElement] : []; \
           }}; \
           doc.querySelector = function (sel) {{ \
             return matchesCanvas(sel) && window.__canvasElement ? window.__canvasElement : null; \
           }}; \
           doc.querySelectorAll = function (sel) {{ \
             return matchesCanvas(sel) && window.__canvasElement ? [window.__canvasElement] : []; \
           }}; \
           doc.addEventListener = __eventListeners.add; \
           doc.removeEventListener = __eventListeners.remove; \
         }})(document, {width}, {height});"
    ).as_str())?;

    // `requestAnimationFrame` appends the callback to a queue in a global; the host runs the
    // whole queue, in order, once per frame (#940). Both functions are JavaScript, so QuickJS
    // owns everything they hold. The window is the global object, so they are defined there.
    //
    // One difference from a browser: a function that is already waiting for the next frame is
    // not queued again. A draw function that asks for its next frame twice would otherwise
    // double its work every frame.
    ctx.eval::<(), _>(format!(
        "(function (window) {{ \
           var nextId = 1; \
           window.requestAnimationFrame = function (cb) {{ \
             if (typeof cb !== 'function') {{ throw new TypeError('requestAnimationFrame needs a function'); }} \
             var queue = window.{RAF_SLOT}; \
             for (var i = 0; i < queue.length; i++) {{ if (queue[i][1] === cb) {{ return queue[i][0]; }} }} \
             var id = nextId++; \
             if (queue.length < {MAX_QUEUED_FRAMES}) {{ queue.push([id, cb]); }} \
             return id; }}; \
           window.cancelAnimationFrame = function (id) {{ \
             id = +id; \
             var queue = window.{RAF_SLOT}; \
             for (var i = 0; i < queue.length; i++) {{ if (queue[i][0] === id) {{ queue.splice(i, 1); return; }} }} \
             var running = window.{RAF_RUNNING_SLOT}; \
             for (var j = 0; j < running.length; j++) {{ if (running[j][0] === id) {{ running[j][1] = null; return; }} }} }}; \
         }})(this);"
    ).as_str())?;

    // `performance.now()` returns the effect clock.
    let clock_host = host.clone();
    let performance = Object::new(ctx.clone())?;
    let now_fn = Function::new(ctx.clone(), move |c: Ctx<'js>| -> rquickjs::Result<f64> {
        let (now, deadline) = clock_host.lock().map(|h| (h.now_ms, h.deadline.clone())).expect("host mutex poisoned");
        in_time(&deadline, &c)?;
        Ok(now)
    })?;
    performance.set("now", now_fn)?;
    globals.set("performance", performance)?;

    // `Date.now()` is driven by the effect clock too, so an effect that reads it stays
    // in step with `performance.now()`.
    let date_host = host.clone();
    let date = globals.get::<_, Object<'js>>("Date")?;
    let date_now = Function::new(ctx.clone(), move |c: Ctx<'js>| -> rquickjs::Result<f64> {
        let (now, deadline) = date_host.lock().map(|h| (h.now_ms, h.deadline.clone())).expect("host mutex poisoned");
        in_time(&deadline, &c)?;
        Ok(now)
    })?;
    date.set("now", date_now)?;

    // `setTimeout`, `clearTimeout`, `setInterval`, and `clearInterval` share a single
    // numeric ID space and a combined cap of `MAX_TIMERS`, driven by the effect clock.
    let next_timer_id = Arc::new(AtomicU32::new(1));
    let timer_host = host.clone();
    let tid = next_timer_id.clone();
    let dl = deadline.clone();
    let set_timeout = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, cb: Function<'js>, delay: Opt<f64>| -> rquickjs::Result<u32> {
        let c = this.0.ctx().clone();
        in_time(&dl, &c)?;
        let globals = c.globals();
        let queue = globals.get::<_, Array<'js>>(TIMEOUT_SLOT)?;
        let intervals = globals.get::<_, Array<'js>>(INTERVAL_SLOT)?;
        if queue.len() + intervals.len() >= MAX_TIMERS {
            return Err(Exception::throw_range(
                &c,
                &format!("timer limit reached ({MAX_TIMERS} active timers)"),
            ));
        }
        let id = tid.fetch_add(1, Ordering::Relaxed);
        let delay = delay.0.filter(|d| d.is_finite() && *d > 0.0).unwrap_or(0.0);
        let now = timer_host.lock().map(|h| h.now_ms).unwrap_or(0.0);
        let entry = Array::new(c)?;
        entry.set(0, id)?;
        entry.set(1, now + delay)?;
        entry.set(2, cb)?;
        queue.set(queue.len(), entry)?;
        Ok(id)
    })?;
    globals.set("setTimeout", set_timeout)?;

    let interval_host = host.clone();
    let tid = next_timer_id;
    let dl = deadline.clone();
    let set_interval = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, cb: Function<'js>, delay: Opt<f64>| -> rquickjs::Result<u32> {
        let c = this.0.ctx().clone();
        in_time(&dl, &c)?;
        let globals = c.globals();
        let queue = globals.get::<_, Array<'js>>(TIMEOUT_SLOT)?;
        let intervals = globals.get::<_, Array<'js>>(INTERVAL_SLOT)?;
        if queue.len() + intervals.len() >= MAX_TIMERS {
            return Err(Exception::throw_range(
                &c,
                &format!("timer limit reached ({MAX_TIMERS} active timers)"),
            ));
        }
        let id = tid.fetch_add(1, Ordering::Relaxed);
        let interval = delay
            .0
            .filter(|d| d.is_finite() && *d >= MIN_INTERVAL_MS)
            .unwrap_or(MIN_INTERVAL_MS);
        let now = interval_host.lock().map(|h| h.now_ms).unwrap_or(0.0);
        let entry = Array::new(c)?;
        entry.set(0, id)?;
        entry.set(1, now + interval)?;
        entry.set(2, interval)?;
        entry.set(3, cb)?;
        intervals.set(intervals.len(), entry)?;
        Ok(id)
    })?;
    globals.set("setInterval", set_interval)?;

    // `clearTimeout` and `clearInterval` share the ID space (per HTML spec).
    ctx.eval::<(), _>(format!(
        "(function (window) {{ \
           function clearById(id) {{ \
             id = +id; \
             if (!Number.isFinite(id)) {{ return; }} \
             var tq = window.{TIMEOUT_SLOT}; \
             for (var i = 0; i < tq.length; i++) {{ if (tq[i][0] === id) {{ tq.splice(i, 1); return; }} }} \
             var tr = window.{TIMEOUT_RUNNING_SLOT}; \
             for (var i = 0; i < tr.length; i++) {{ if (tr[i][0] === id) {{ tr[i][2] = null; return; }} }} \
             var iq = window.{INTERVAL_SLOT}; \
             for (var i = 0; i < iq.length; i++) {{ if (iq[i][0] === id) {{ iq.splice(i, 1); return; }} }} \
             var ir = window.{INTERVAL_RUNNING_SLOT}; \
             for (var i = 0; i < ir.length; i++) {{ if (ir[i][0] === id) {{ ir[i][3] = null; return; }} }} \
           }} \
           window.clearTimeout = clearById; \
           window.clearInterval = clearById; \
         }})(this);"
    ).as_str())?;

    Ok(())
}

/// Reads a property the script can answer with its own code (a getter, a proxy). A value of the
/// wrong type is `None`; an exception is passed on, because it may be the deadline stopping the
/// script, and a stop that is dropped here lets an endless loop run on. Never call this with the
/// host locked: the script's code may call back into the host.
fn read<'js, T: rquickjs::FromJs<'js>>(obj: &Object<'js>, name: &str) -> rquickjs::Result<Option<T>> {
    match obj.get::<_, T>(name) {
        Ok(value) => Ok(Some(value)),
        Err(rquickjs::Error::Exception) => Err(rquickjs::Error::Exception),
        Err(_) => Ok(None),
    }
}

/// Reads a style property, a color string or a gradient object. `None` for anything else: the
/// previous style stays, as in a browser (#940).
fn style_of(obj: &Object<'_>, name: &str) -> rquickjs::Result<Option<FillStyle>> {
    let Some(value) = read::<Value<'_>>(obj, name)? else { return Ok(None) };
    if let Some(text) = value.as_string() {
        return Ok(crate::color::parse(&text.to_string().unwrap_or_default()).map(FillStyle::Solid));
    }
    match value.as_object() {
        Some(object) => gradient_style(object),
        None => Ok(None),
    }
}

/// The context object's state properties. The script writes them as plain properties
/// (`ctx.globalAlpha = 0.5`), so they are read before every drawing operation.
struct ScriptState {
    alpha: Option<f64>,
    line_width: Option<f64>,
    line_cap: Option<String>,
    line_join: Option<String>,
    miter_limit: Option<f64>,
    line_dash_offset: Option<f64>,
    shadow_blur: Option<f64>,
    shadow_color: Option<CssColor>,
    shadow_offset_x: Option<f64>,
    shadow_offset_y: Option<f64>,
    composite: Option<String>,
}

impl ScriptState {
    fn read(obj: &Object<'_>) -> rquickjs::Result<Self> {
        let shadow_color = read::<String>(obj, "shadowColor")?
            .and_then(|s| crate::color::parse(&s));
        Ok(Self {
            alpha: read(obj, "globalAlpha")?,
            line_width: read(obj, "lineWidth")?,
            line_cap: read(obj, "lineCap")?,
            line_join: read(obj, "lineJoin")?,
            miter_limit: read(obj, "miterLimit")?,
            line_dash_offset: read(obj, "lineDashOffset")?,
            shadow_blur: read(obj, "shadowBlur")?,
            shadow_color,
            shadow_offset_x: read(obj, "shadowOffsetX")?,
            shadow_offset_y: read(obj, "shadowOffsetY")?,
            composite: read(obj, "globalCompositeOperation")?,
        })
    }

    /// Copies the state into the raster context, which keeps the previous value in place of an
    /// invalid one, as a browser does (#940).
    fn apply(&self, raster: &mut RasterContext) {
        if let Some(alpha) = self.alpha {
            raster.set_global_alpha(alpha as f32);
        }
        if let Some(width) = self.line_width {
            raster.set_line_width(width as f32);
        }
        if let Some(cap) = self.line_cap.as_deref() {
            match cap {
                "butt" => raster.set_line_cap(LineCap::Butt),
                "round" => raster.set_line_cap(LineCap::Round),
                "square" => raster.set_line_cap(LineCap::Square),
                _ => {}
            }
        }
        if let Some(join) = self.line_join.as_deref() {
            match join {
                "miter" => raster.set_line_join(LineJoin::Miter),
                "round" => raster.set_line_join(LineJoin::Round),
                "bevel" => raster.set_line_join(LineJoin::Bevel),
                _ => {}
            }
        }
        if let Some(limit) = self.miter_limit {
            raster.set_miter_limit(limit as f32);
        }
        if let Some(offset) = self.line_dash_offset {
            raster.set_line_dash_offset(offset as f32);
        }
        if let Some(blur) = self.shadow_blur {
            raster.set_shadow_blur(blur as f32);
        }
        if let Some(color) = self.shadow_color {
            raster.set_shadow_color(color);
        }
        if let Some(ox) = self.shadow_offset_x {
            raster.set_shadow_offset_x(ox as f32);
        }
        if let Some(oy) = self.shadow_offset_y {
            raster.set_shadow_offset_y(oy as f32);
        }
        if let Some(composite) = self.composite.as_deref().and_then(crate::raster::Composite::parse_known) {
            raster.set_composite(composite);
        }
    }
}

/// Reads a gradient object back into a fill style: one read of the parsed data it
/// holds, then the stops are cloned out of it (#941).
fn gradient_style(obj: &Object<'_>) -> rquickjs::Result<Option<FillStyle>> {
    let stored = read::<Value<'_>>(obj, "__gradientData")?;
    let data = stored.as_ref().and_then(gradient_data);
    Ok(data.and_then(|data| data.try_borrow().ok().map(|data| data.fill_style())))
}

/// [`Deadline::check`] for a call that does long work in Rust. The host is not locked while the
/// error is made: that can run the script's code.
fn in_time(deadline: &Deadline, ctx: &Ctx<'_>) -> rquickjs::Result<()> {
    deadline.check(ctx)
}

/// A canvas' raster, locked. A panic while it was held leaves it unusable for good, which the
/// effect then reports like any other failure.
fn locked<'a>(
    raster: &'a Shared<RasterContext>,
    held: &Held,
) -> Option<std::sync::MutexGuard<'a, RasterContext>> {
    let guard = raster.lock().ok();
    if guard.is_none() {
        held.set_broken();
    }
    guard
}

/// The script's error for a paint the raster refused.
fn refused(ctx: &Ctx<'_>, why: Option<String>) -> rquickjs::Result<()> {
    match why {
        Some(why) => Err(Exception::throw_range(ctx, &why)),
        None => Ok(()),
    }
}

/// Registers the 2D context's methods. Each one reads the object's style properties and
/// calls into that canvas's Rust raster context.
///
/// Every method takes its context from the call's `this` binding, because a closure
/// may not capture a [`Ctx`] (see the module docs).
fn define_context_methods<'js>(
    ctx: &Ctx<'js>,
    obj: &Object<'js>,
    raster: Shared<RasterContext>,
    deadline: Deadline,
) {
    // The style properties live on the JS object; the drawing methods read them from
    // the `this` binding the script passes in.
    macro_rules! method {
        ($name:literal, $f:expr) => {{
            let f = $f;
            let _ = obj.set($name, f);
        }};
    }

    // --- shapes ---------------------------------------------------------

    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, x: f64, y: f64, w: f64, h: f64| {
        let Some(this) = this.0.as_object() else {
            return Ok::<(), rquickjs::Error>(());
        };
        in_time(&dl, this.ctx())?;
        let script = ScriptState::read(this)?;
        let style = style_of(this, "fillStyle")?;
        let Some(mut state) = locked(&state, &dl.held) else { return Ok::<(), rquickjs::Error>(()) };
        script.apply(&mut state);
        if let Some(style) = style {
            state.set_fill_style(style);
        }
        state.fill_rect(x as f32, y as f32, w as f32, h as f32);
        let why = state.take_refusal();
        drop(state);
        refused(this.ctx(), why)?;
        Ok::<(), rquickjs::Error>(())
    });
    method!("fillRect", f);

    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, x: f64, y: f64, w: f64, h: f64| {
        let Some(this) = this.0.as_object() else {
            return Ok::<(), rquickjs::Error>(());
        };
        in_time(&dl, this.ctx())?;
        let script = ScriptState::read(this)?;
        let Some(mut state) = locked(&state, &dl.held) else { return Ok::<(), rquickjs::Error>(()) };
        script.apply(&mut state);
        state.clear_rect(x as f32, y as f32, w as f32, h as f32);
        Ok::<(), rquickjs::Error>(())
    });
    method!("clearRect", f);

    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, x: f64, y: f64, w: f64, h: f64| {
        let Some(this) = this.0.as_object() else {
            return Ok::<(), rquickjs::Error>(());
        };
        in_time(&dl, this.ctx())?;
        let script = ScriptState::read(this)?;
        let style = style_of(this, "strokeStyle")?;
        let Some(mut state) = locked(&state, &dl.held) else { return Ok::<(), rquickjs::Error>(()) };
        script.apply(&mut state);
        if let Some(style) = style {
            state.set_stroke_style(style);
        }
        state.stroke_rect(x as f32, y as f32, w as f32, h as f32);
        let why = state.take_refusal();
        drop(state);
        refused(this.ctx(), why)?;
        Ok::<(), rquickjs::Error>(())
    });
    method!("strokeRect", f);

    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>| {
        in_time(&dl, _this.0.ctx())?;
        if let Some(mut state) = locked(&state, &dl.held) {
            state.begin_path();
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("beginPath", f);

    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>| {
        in_time(&dl, this.0.ctx())?;
        dl.room(this.0.ctx(), PATH_OP_BYTES)?;
        if let Some(mut state) = locked(&state, &dl.held) {
            state.close_path();
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("closePath", f);

    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, x: f64, y: f64| {
        in_time(&dl, this.0.ctx())?;
        dl.room(this.0.ctx(), PATH_OP_BYTES)?;
        if let Some(mut state) = locked(&state, &dl.held) {
            state.move_to(x as f32, y as f32);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("moveTo", f);

    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, x: f64, y: f64| {
        in_time(&dl, this.0.ctx())?;
        dl.room(this.0.ctx(), PATH_OP_BYTES)?;
        if let Some(mut state) = locked(&state, &dl.held) {
            state.line_to(x as f32, y as f32);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("lineTo", f);

    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, cx: f64, cy: f64, x: f64, y: f64| {
        in_time(&dl, this.0.ctx())?;
        dl.room(this.0.ctx(), PATH_OP_BYTES)?;
        if let Some(mut state) = locked(&state, &dl.held) {
            state.quadratic_curve_to(cx as f32, cy as f32, x as f32, y as f32);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("quadraticCurveTo", f);

    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, c1x: f64, c1y: f64, c2x: f64, c2y: f64, x: f64, y: f64| {
        in_time(&dl, this.0.ctx())?;
        dl.room(this.0.ctx(), PATH_OP_BYTES)?;
        if let Some(mut state) = locked(&state, &dl.held) {
            state.bezier_curve_to(c1x as f32, c1y as f32, c2x as f32, c2y as f32, x as f32, y as f32);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("bezierCurveTo", f);

    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, x: f64, y: f64, r: f64, start: f64, end: f64, ccw: Opt<bool>| {
        in_time(&dl, this.0.ctx())?;
        dl.room(this.0.ctx(), PATH_OP_BYTES)?;
        let ccw = ccw.0.unwrap_or(false);
        if let Some(mut state) = locked(&state, &dl.held) {
            state.arc(x as f32, y as f32, r as f32, start as f32, end as f32, ccw);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("arc", f);

    // `ellipse` takes eight arguments. A JS function here can take seven parameters in
    // total, so the last two arrive in the rest arguments.
    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |x: f64, y: f64, rx: f64, ry: f64, rot: f64, start: f64, rest: rquickjs::function::Rest<Value<'js>>| {
        // A browser throws when the end angle is missing; nothing is drawn here.
        let Some(last) = rest.0.first() else {
            return Ok::<(), rquickjs::Error>(());
        };
        in_time(&dl, last.ctx())?;
        dl.room(last.ctx(), PATH_OP_BYTES)?;
        let end = last.as_number().unwrap_or(0.0);
        let ccw = rest.0.get(1).and_then(|v| v.as_bool()).unwrap_or(false);
        if let Some(mut state) = locked(&state, &dl.held) {
            state.ellipse(x as f32, y as f32, rx as f32, ry as f32, rot as f32, start as f32, end as f32, ccw);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("ellipse", f);

    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, x: f64, y: f64, w: f64, h: f64| {
        in_time(&dl, this.0.ctx())?;
        dl.room(this.0.ctx(), PATH_OP_BYTES)?;
        if let Some(mut state) = locked(&state, &dl.held) {
            state.rect(x as f32, y as f32, w as f32, h as f32);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("rect", f);

    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>| {
        let Some(this) = this.0.as_object() else {
            return Ok::<(), rquickjs::Error>(());
        };
        in_time(&dl, this.ctx())?;
        let script = ScriptState::read(this)?;
        let style = style_of(this, "fillStyle")?;
        let Some(mut state) = locked(&state, &dl.held) else { return Ok::<(), rquickjs::Error>(()) };
        script.apply(&mut state);
        if let Some(style) = style {
            state.set_fill_style(style);
        }
        state.fill();
        let why = state.take_refusal();
        drop(state);
        refused(this.ctx(), why)?;
        Ok::<(), rquickjs::Error>(())
    });
    method!("fill", f);

    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>| {
        let Some(this) = this.0.as_object() else {
            return Ok::<(), rquickjs::Error>(());
        };
        in_time(&dl, this.ctx())?;
        let script = ScriptState::read(this)?;
        let style = style_of(this, "strokeStyle")?;
        let Some(mut state) = locked(&state, &dl.held) else { return Ok::<(), rquickjs::Error>(()) };
        script.apply(&mut state);
        if let Some(style) = style {
            state.set_stroke_style(style);
        }
        state.stroke();
        let why = state.take_refusal();
        drop(state);
        refused(this.ctx(), why)?;
        Ok::<(), rquickjs::Error>(())
    });
    method!("stroke", f);

    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, rule: Opt<String>| {
        let Some(this) = this.0.as_object() else {
            return Ok::<(), rquickjs::Error>(());
        };
        let c = this.ctx().clone();
        in_time(&dl, &c)?;
        let fill_rule = match rule.0.as_deref() {
            None | Some("nonzero") => FillRule::Winding,
            Some("evenodd") => FillRule::EvenOdd,
            Some(other) => {
                return Err(Exception::throw_type(
                    &c,
                    &format!("invalid clip fillRule {other:?}"),
                ));
            }
        };
        let res = if let Some(mut state) = locked(&state, &dl.held) {
            state.clip(fill_rule)
        } else {
            Ok(())
        };
        if let Err(msg) = res {
            return Err(Exception::throw_range(&c, &msg));
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("clip", f);

    // --- dashes ---------------------------------------------------------

    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, segments: Value<'js>| {
        let Some(this) = this.0.as_object() else {
            return Ok::<(), rquickjs::Error>(());
        };
        let c = this.ctx().clone();
        in_time(&dl, &c)?;
        let Some(arr) = segments.as_array() else {
            return Err(Exception::throw_type(&c, "setLineDash requires an array"));
        };
        if arr.len() > crate::raster::MAX_LINE_DASH {
            return Ok::<(), rquickjs::Error>(());
        }
        let mut vals = Vec::with_capacity(arr.len());
        for i in 0..arr.len() {
            let v: f64 = match arr.get(i) {
                Ok(n) => n,
                Err(rquickjs::Error::Exception) => return Err(rquickjs::Error::Exception),
                Err(_) => return Ok::<(), rquickjs::Error>(()),
            };
            if !v.is_finite() || v < 0.0 {
                return Ok::<(), rquickjs::Error>(());
            }
            vals.push(v);
        }
        dl.room(&c, vals.len() * 2 * std::mem::size_of::<f64>())?;
        if let Some(mut r) = locked(&state, &dl.held) {
            r.set_line_dash(&vals);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("setLineDash", f);

    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>| -> rquickjs::Result<Array<'js>> {
        let c = this.0.ctx().clone();
        in_time(&dl, &c)?;
        let dash = locked(&state, &dl.held).map(|r| r.line_dash().to_vec()).unwrap_or_default();
        let out = Array::new(c)?;
        for (i, v) in dash.into_iter().enumerate() {
            out.set(i, v)?;
        }
        Ok(out)
    });
    method!("getLineDash", f);

    // --- state ----------------------------------------------------------
    //
    // These keep the raster's half of the state. `__wireCanvas` wraps them in the script's half:
    // the values of the style properties, on a stack the script cannot reach.

    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>| {
        let Some(this) = this.0.as_object() else {
            return Ok::<(), rquickjs::Error>(());
        };
        in_time(&dl, this.ctx())?;
        let script = ScriptState::read(this)?;
        let fill = style_of(this, "fillStyle")?;
        let stroke = style_of(this, "strokeStyle")?;
        let bytes = locked(&state, &dl.held).map(|r| r.save_bytes()).unwrap_or(0);
        dl.room(this.ctx(), bytes)?;
        let Some(mut state) = locked(&state, &dl.held) else { return Ok::<(), rquickjs::Error>(()) };
        script.apply(&mut state);
        if let Some(fill) = fill {
            state.set_fill_style(fill);
        }
        if let Some(stroke) = stroke {
            state.set_stroke_style(stroke);
        }
        state.save();
        Ok::<(), rquickjs::Error>(())
    });
    method!("save", f);

    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>| {
        in_time(&dl, this.0.ctx())?;
        if let Some(mut state) = locked(&state, &dl.held) {
            state.restore();
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("restore", f);

    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>, x: f64, y: f64| {
        in_time(&dl, _this.0.ctx())?;
        if let Some(mut state) = locked(&state, &dl.held) {
            state.translate(x as f32, y as f32);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("translate", f);

    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>, x: f64, y: f64| {
        in_time(&dl, _this.0.ctx())?;
        if let Some(mut state) = locked(&state, &dl.held) {
            state.scale(x as f32, y as f32);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("scale", f);

    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>, angle: f64| {
        in_time(&dl, _this.0.ctx())?;
        if let Some(mut state) = locked(&state, &dl.held) {
            state.rotate(angle as f32);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("rotate", f);

    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>, a: f64, b: f64, c: f64, d: f64, e: f64, f: f64| {
        in_time(&dl, _this.0.ctx())?;
        if let Some(mut state) = locked(&state, &dl.held) {
            state.set_transform(a as f32, b as f32, c as f32, d as f32, e as f32, f as f32);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("setTransform", f);

    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>| {
        in_time(&dl, _this.0.ctx())?;
        if let Some(mut state) = locked(&state, &dl.held) {
            state.reset_transform();
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("resetTransform", f);

    // --- drawImage ------------------------------------------------------

    let dst_raster = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(
        ctx.clone(),
        move |this: rquickjs::function::This<Value<'js>>, source: Value<'js>, rest: rquickjs::function::Rest<Value<'js>>| {
            let Some(this) = this.0.as_object() else {
                return Ok::<(), rquickjs::Error>(());
            };
            let c = this.ctx().clone();
            in_time(&dl, &c)?;
            let Some(src_obj) = source.as_object() else {
                return Err(Exception::throw_type(
                    &c,
                    "drawImage only supports canvas sources",
                ));
            };
            let Some(src_raster) = canvas_raster(src_obj)? else {
                return Err(Exception::throw_type(
                    &c,
                    "drawImage only supports canvas sources",
                ));
            };
            let num = |idx: usize| -> Option<f64> {
                rest.0.get(idx).and_then(|v| v.as_number())
            };
            let (sx, sy, sw, sh, dx, dy, dw, dh) = match rest.0.len() {
                2 => {
                    let (Some(dx), Some(dy)) = (num(0), num(1)) else {
                        return Ok(());
                    };
                    let (w, h) = match locked(&src_raster, &dl.held) {
                        Some(s) => (s.logical_width() as f64, s.logical_height() as f64),
                        None => return Ok(()),
                    };
                    (0.0, 0.0, w, h, dx, dy, w, h)
                }
                4 => {
                    let (Some(dx), Some(dy), Some(dw), Some(dh)) = (num(0), num(1), num(2), num(3)) else {
                        return Ok(());
                    };
                    let (w, h) = match locked(&src_raster, &dl.held) {
                        Some(s) => (s.logical_width() as f64, s.logical_height() as f64),
                        None => return Ok(()),
                    };
                    (0.0, 0.0, w, h, dx, dy, dw, dh)
                }
                8 => {
                    let (Some(sx), Some(sy), Some(sw), Some(sh), Some(dx), Some(dy), Some(dw), Some(dh)) =
                        (num(0), num(1), num(2), num(3), num(4), num(5), num(6), num(7))
                    else {
                        return Ok(());
                    };
                    (sx, sy, sw, sh, dx, dy, dw, dh)
                }
                _ => {
                    return Err(Exception::throw_type(
                        &c,
                        "drawImage expects 3, 5, or 9 arguments",
                    ));
                }
            };
            let script = ScriptState::read(this)?;
            if Arc::ptr_eq(&dst_raster, &src_raster) {
                let Some(mut dst) = locked(&dst_raster, &dl.held) else { return Ok(()) };
                script.apply(&mut dst);
                if let Some(snap) = dst.snapshot_for_draw(
                    sx as f32, sy as f32, sw as f32, sh as f32,
                    dx as f32, dy as f32, dw as f32, dh as f32,
                ) {
                    dst.paint_snapshot(snap);
                }
            } else {
                let snap = match locked(&src_raster, &dl.held) {
                    Some(src) => src.snapshot_for_draw(
                        sx as f32, sy as f32, sw as f32, sh as f32,
                        dx as f32, dy as f32, dw as f32, dh as f32,
                    ),
                    None => None,
                };
                if let Some(snap) = snap {
                    let Some(mut dst) = locked(&dst_raster, &dl.held) else { return Ok(()) };
                    script.apply(&mut dst);
                    dst.paint_snapshot(snap);
                }
            }
            Ok::<(), rquickjs::Error>(())
        },
    );
    method!("drawImage", f);

    // --- gradients ------------------------------------------------------
    //
    // A gradient is a JS object holding its parsed data in a class instance; the
    // painter reads that data back when the gradient is used as a fill or stroke
    // style. Keeping it on the object means a dropped gradient is collected with
    // it (#941), and the painter never re-reads JavaScript properties per fill.

    let total = StopCount::default();
    let all = total.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, x0: f64, y0: f64, x1: f64, y1: f64| -> rquickjs::Result<Object<'js>> {
        in_time(&dl, this.0.ctx())?;
        // The gradient object is built in JavaScript, so no context is captured.
        let ctx = this.0.ctx().clone();
        let make: Function<'js> = ctx.globals().get("__makeGradient")?;
        let gradient: Object<'js> = make.call(())?;
        let data = GradientData::new(GradientGeometry::Linear {
            x0: x0 as f32,
            y0: y0 as f32,
            x1: x1 as f32,
            y1: y1 as f32,
        }, all.clone(), dl.held.clone());
        gradient.set("__gradientData", rquickjs::Class::instance(ctx, data)?)?;
        Ok(gradient)
    });
    method!("createLinearGradient", f);

    let all = total.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, x0: f64, y0: f64, r0: f64, x1: f64, y1: f64, r1: f64| -> rquickjs::Result<Object<'js>> {
        in_time(&dl, this.0.ctx())?;
        let ctx = this.0.ctx().clone();
        let make: Function<'js> = ctx.globals().get("__makeGradient")?;
        let gradient: Object<'js> = make.call(())?;
        let data = GradientData::new(GradientGeometry::Radial {
            x0: x0 as f32,
            y0: y0 as f32,
            r0: r0 as f32,
            x1: x1 as f32,
            y1: y1 as f32,
            r1: r1 as f32,
        }, all.clone(), dl.held.clone());
        gradient.set("__gradientData", rquickjs::Class::instance(ctx, data)?)?;
        Ok(gradient)
    });
    method!("createRadialGradient", f);

    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, start_angle: Value<'js>, x: Value<'js>, y: Value<'js>| -> rquickjs::Result<Object<'js>> {
        let ctx = this.0.ctx().clone();
        in_time(&dl, &ctx)?;
        let num_fn: Function<'js> = ctx.globals().get("Number")?;
        let start_angle: f64 = num_fn.call((start_angle,))?;
        let x: f64 = num_fn.call((x,))?;
        let y: f64 = num_fn.call((y,))?;
        in_time(&dl, &ctx)?;
        let make: Function<'js> = ctx.globals().get("__makeGradient")?;
        let gradient: Object<'js> = make.call(())?;
        let data = GradientData::new(GradientGeometry::Conic {
            start_angle,
            x: x as f32,
            y: y as f32,
        }, total.clone(), dl.held.clone());
        gradient.set("__gradientData", rquickjs::Class::instance(ctx, data)?)?;
        Ok(gradient)
    });
    method!("createConicGradient", f);

    // --- image data -----------------------------------------------------
    //
    // `ImageData.data` is a real `Uint8ClampedArray`, as in a browser, so an effect can
    // read and write individual bytes.

    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, w: f64, h: f64| -> rquickjs::Result<Object<'js>> {
        in_time(&dl, this.0.ctx())?;
        let (w, h) = image_size(this.0.ctx(), w, h)?;
        let bytes = vec![U8Clamped(0); w as usize * h as usize * 4];
        let image = this.0.ctx().eval::<Object<'js>, _>("({})")?;
        image.set("width", w)?;
        image.set("height", h)?;
        image.set("data", TypedArray::<U8Clamped>::new_copy(this.0.ctx().clone(), &bytes)?)?;
        Ok(image)
    });
    method!("createImageData", f);

    let state = raster.clone();
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, x: f64, y: f64, w: f64, h: f64| -> rquickjs::Result<Object<'js>> {
        in_time(&dl, this.0.ctx())?;
        let (w, h) = image_size(this.0.ctx(), w, h)?;
        let bytes = match locked(&state, &dl.held) {
            Some(state) => state.get_image_data(x as i32, y as i32, w, h),
            None => Vec::new(),
        };
        let clamped: Vec<U8Clamped> = bytes.into_iter().map(U8Clamped).collect();
        let image = this.0.ctx().eval::<Object<'js>, _>("({})")?;
        image.set("width", w)?;
        image.set("height", h)?;
        image.set("data", TypedArray::<U8Clamped>::new_copy(this.0.ctx().clone(), &clamped)?)?;
        Ok(image)
    });
    method!("getImageData", f);

    let state = raster;
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>, image: Object<'js>, x: f64, y: f64| {
        in_time(&dl, image.ctx())?;
        let width = read::<u32>(&image, "width")?.unwrap_or(0);
        let bytes = match read::<TypedArray<'js, U8Clamped>>(&image, "data")? {
            Some(array) => match array.as_raw() {
                // No more than the largest image this context gives: the script's array may be as
                // large as its whole memory.
                Some(raw) => {
                    // SAFETY: the typed array's buffer is alive for the duration of the call.
                    let data = unsafe { raw.as_ref() };
                    data[..data.len().min(MAX_IMAGE_PIXELS as usize * 4)].to_vec()
                }
                None => Vec::new(),
            },
            None => Vec::new(),
        };
        if let Some(mut state) = locked(&state, &dl.held) {
            state.put_image_data_with_width(&bytes, x as i32, y as i32, width);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("putImageData", f);

    // `fillText` is a no-op that logs: text rendering needs a font engine, which is out
    // of scope for v1.
    let dl = deadline.clone();
    let f = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>, _text: String| {
        in_time(&dl, _this.0.ctx())?;
        tracing::debug!("[effect] fillText is not supported; the text was not drawn");
        Ok::<(), rquickjs::Error>(())
    });
    method!("fillText", f);
}

/// The size of an image the script asks for, or a `RangeError`. Its bytes are allocated in Rust,
/// where [`JS_MEMORY_LIMIT`] does not count and a failed allocation ends the process, so the size
/// is held to what the script's own copy could fit in.
fn image_size(ctx: &Ctx<'_>, w: f64, h: f64) -> rquickjs::Result<(u32, u32)> {
    let (w, h) = (w.max(0.0) as u32, h.max(0.0) as u32);
    if u64::from(w) * u64::from(h) > MAX_IMAGE_PIXELS {
        return Err(Exception::throw_range(ctx, &format!("an image of {w} x {h} is too large")));
    }
    Ok((w, h))
}

/// Builds a canvas JS element and its paired 2D context, sharing the same wiring for
/// both the main canvas and offscreen canvases from `document.createElement("canvas")`.
fn make_canvas_element<'js>(
    ctx: Ctx<'js>,
    canvas_id: &str,
    width: u32,
    height: u32,
    raster: Shared<RasterContext>,
    deadline: Deadline,
) -> rquickjs::Result<Object<'js>> {
    let context_2d = make_context_2d(ctx.clone(), raster.clone(), deadline)?;
    let element = Object::new(ctx.clone())?;
    element.set("id", canvas_id)?;
    element.set("__width", width)?;
    element.set("__height", height)?;
    let data = CanvasData { raster };
    element.set("__canvasData", rquickjs::Class::instance(ctx.clone(), data)?)?;
    let wire: Function<'js> = ctx.globals().get("__wireCanvas")?;
    let _: Value<'js> = wire.call((element.clone(), context_2d))?;
    Ok(element)
}

/// The 2D context object, handed to the effect.
fn make_context_2d<'js>(
    ctx: Ctx<'js>,
    raster: Shared<RasterContext>,
    deadline: Deadline,
) -> rquickjs::Result<Object<'js>> {
    let obj = Object::new(ctx.clone())?;

    // The style properties live on the JS object; the drawing methods read them.
    obj.set("fillStyle", "#000000")?;
    obj.set("strokeStyle", "#000000")?;
    obj.set("globalAlpha", 1.0f64)?;
    obj.set("lineWidth", 1.0f64)?;
    obj.set("lineCap", "butt")?;
    obj.set("lineJoin", "miter")?;
    obj.set("miterLimit", 10.0f64)?;
    obj.set("lineDashOffset", 0.0f64)?;
    obj.set("shadowBlur", 0.0f64)?;
    obj.set("shadowColor", "rgba(0, 0, 0, 0)")?;
    obj.set("shadowOffsetX", 0.0f64)?;
    obj.set("shadowOffsetY", 0.0f64)?;
    obj.set("globalCompositeOperation", "source-over")?;

    define_context_methods(&ctx, &obj, raster, deadline);
    Ok(obj)
}

/// A QuickJS runtime, its context and the state they drive.
///
/// The fields are ordered by their drop order, which Rust takes as the declaration
/// order: the context must go before the runtime it borrows from.
pub struct JsRuntime {
    /// The QuickJS context. It borrows from the runtime, so it is dropped before it.
    pub context: Context,
    /// The QuickJS runtime. The context borrows from it, so it must outlive the
    /// context; it is kept here and dropped last.
    #[allow(dead_code)]
    pub runtime: Runtime,
    /// The host's Rust state.
    pub host: Shared<Host>,
    /// The deadline of the script call in progress.
    pub deadline: Deadline,
}

/// The most heap one effect may hold: the largest allowed canvas (4096 x 4096) reads back as a
/// 64 MB buffer, so the cap leaves room for that plus the script's own data.
pub const JS_MEMORY_LIMIT: usize = 256 * 1024 * 1024;

impl JsRuntime {
    /// Creates a runtime with a canvas of the given size.
    #[cfg(test)]
    pub fn new(width: u32, height: u32) -> rquickjs::Result<Self> {
        Self::watched(width, height, Default::default())
    }

    /// The same, with the deadline the caller of the effect's thread watches.
    pub(crate) fn watched(width: u32, height: u32, watch: std::sync::Arc<Watch>) -> rquickjs::Result<Self> {
        let runtime = Runtime::new()?;
        // The per-call deadline bounds CPU time, not heap. Without a cap an effect that keeps
        // data across frames grows the daemon until the machine is out of memory.
        runtime.set_memory_limit(JS_MEMORY_LIMIT);
        let context = Context::full(&runtime)?;
        // The script runs with a deadline: a runaway script is stopped instead of
        // hanging the thread it runs on.
        // SAFETY: `ctx` is a live context of `runtime`.
        let raw = context.with(|ctx| unsafe { qjs::JS_GetRuntime(ctx.as_raw().as_ptr()) });
        let deadline = Deadline::new(raw, watch);
        let host = std::sync::Arc::new(std::sync::Mutex::new(Host::new(
            RasterContext::new(width, height),
            deadline.clone(),
        )));
        runtime.set_interrupt_handler(Some(deadline.handler()));
        Ok(Self { context, runtime, host, deadline })
    }
}

/// The deadline of the script call in progress.
///
/// QuickJS calls the interrupt handler while the script runs. When the handler says
/// yes, the engine raises an exception that the script cannot catch, and the call
/// returns to Rust. That is what stops a runaway script.
///
/// The handler only has to read a clock and a few atomics: no lock, nothing that can
/// block the engine.
#[derive(Debug, Clone)]
pub struct Deadline {
    /// The deadline of the call in progress, as the thread that waits for it sees it too.
    watch: std::sync::Arc<Watch>,
    /// Set when the last call ran out of time.
    timed_out: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// How many stops the call in progress has had.
    stops: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    /// Set while the script may call no function; see [`Deadline::handler`].
    closed: std::sync::Arc<std::sync::atomic::AtomicBool>,
    runtime: RawRuntime,
    /// What the effect holds in Rust.
    pub held: Held,
    /// Set once the frame in progress has had its collection.
    collected: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

/// The runtime a [`Deadline`] belongs to.
#[derive(Debug, Clone, Copy)]
struct RawRuntime(*mut qjs::JSRuntime);

// SAFETY: the pointer is used only where the runtime is not running on another thread: inside its
// own interrupt handler, and between calls by the `JsRuntime` that owns it, through `&mut self`.
unsafe impl Send for RawRuntime {}
unsafe impl Sync for RawRuntime {}

impl RawRuntime {
    fn set_stack(self, bytes: usize) {
        // SAFETY: see the `Send` impl; the runtime outlives its handler and its `JsRuntime`.
        unsafe { qjs::JS_SetMaxStackSize(self.0, bytes as _) }
    }

    fn set_memory(self, bytes: usize) {
        // SAFETY: as for `set_stack`.
        unsafe { qjs::JS_SetMemoryLimit(self.0, bytes as _) }
    }
}

/// QuickJS's own default (`JS_DEFAULT_STACK_SIZE`).
const JS_STACK: usize = 1024 * 1024;

/// Room for the exception that stops a script which has used up [`JS_MEMORY_LIMIT`]. Every stop adds
/// it again: a script that swallowed one stop may have used up its room.
const STOP_ROOM: usize = 1024 * 1024;

/// How far past the deadline a drawing call that does long work in Rust still starts. The engine
/// asks the handler only once in thousands of steps, so a loop of such calls would run for minutes;
/// a frame that is only late is left to the handler, as before.
const RUST_CALL_GRACE_MS: u64 = 250;

impl Deadline {
    /// A deadline with no call in progress.
    fn new(runtime: *mut qjs::JSRuntime, watch: std::sync::Arc<Watch>) -> Self {
        Self {
            runtime: RawRuntime(runtime),
            held: Held::default(),
            collected: Arc::default(),
            closed: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            stops: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            watch,
            timed_out: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }

    /// Starts a frame, or a script of the load: it may collect garbage once again.
    pub fn new_frame(&self) {
        self.collected.store(false, std::sync::atomic::Ordering::Relaxed);
    }

    /// True the first time it is asked in a frame. A collection walks the whole heap, so a script
    /// that is refused over and over may not ask for one each time.
    fn may_collect(&self) -> bool {
        !self.collected.swap(true, std::sync::atomic::Ordering::Relaxed)
    }

    /// Whether the effect may hold `bytes` more, after collecting what it has dropped if that is
    /// what it takes. A `RangeError` otherwise.
    fn room(&self, ctx: &Ctx<'_>, bytes: usize) -> rquickjs::Result<()> {
        if self.held.has_room(bytes) {
            return Ok(());
        }
        if self.may_collect() {
            ctx.run_gc();
            if self.held.has_room(bytes) {
                return Ok(());
            }
        }
        Err(Exception::throw_range(
            ctx,
            &format!(
                "this effect holds too much: {} MB of canvases, paths, saved states and gradient colors is the limit",
                crate::limits::MAX_HELD_BYTES / (1024 * 1024)
            ),
        ))
    }

    /// Starts a call with this budget, in milliseconds.
    pub fn start(&self, budget_ms: u64) {
        use std::sync::atomic::Ordering;
        self.timed_out.store(false, Ordering::Relaxed);
        self.reopen();
        let at = self.watch.elapsed_ms() + budget_ms;
        self.watch.at_ms.store(at, Ordering::Relaxed);
    }

    /// Ends the call: there is no limit again.
    pub fn clear(&self) {
        use std::sync::atomic::Ordering;
        self.watch.at_ms.store(u64::MAX, Ordering::Relaxed);
        self.reopen();
    }

    /// Lets the script call functions again.
    fn reopen(&self) {
        if self.closed.swap(false, std::sync::atomic::Ordering::Relaxed) {
            self.runtime.set_stack(JS_STACK);
        }
        if self.stops.swap(0, std::sync::atomic::Ordering::Relaxed) > 0 {
            self.runtime.set_memory(JS_MEMORY_LIMIT);
        }
    }

    /// Refuses a call that does long work in Rust once the deadline is well past.
    fn check(&self, ctx: &Ctx<'_>) -> rquickjs::Result<()> {
        use std::sync::atomic::Ordering;
        let at = self.watch.at_ms.load(Ordering::Relaxed);
        if !self.watch.abandoned() && self.watch.elapsed_ms() <= at.saturating_add(RUST_CALL_GRACE_MS) {
            return Ok(());
        }
        self.timed_out.store(true, Ordering::Relaxed);
        Err(Exception::throw_internal(ctx, "the script ran out of time"))
    }

    /// Whether the thread that waited for this effect has given it up.
    pub fn abandoned(&self) -> bool {
        self.watch.abandoned()
    }

    /// True when the call that is over ran out of time.
    pub fn timed_out(&self) -> bool {
        use std::sync::atomic::Ordering;
        self.timed_out.load(Ordering::Relaxed)
    }

    /// The handler the runtime calls while the script runs.
    ///
    /// The exception it raises ends the call, so being asked again in the same call means that
    /// something swallowed it: the engine itself does, in a promise's executor. The script would
    /// then go on for ever. From there on it may call no function, its own or ours, so it cannot
    /// get back to where the stop is swallowed and the next one ends it.
    fn handler(&self) -> rquickjs::runtime::InterruptHandler {
        use std::sync::atomic::Ordering;
        let watch = self.watch.clone();
        let timed_out = self.timed_out.clone();
        let (closed, stops, runtime) = (self.closed.clone(), self.stops.clone(), self.runtime);
        Box::new(move || {
            let at = watch.at_ms.load(Ordering::Relaxed);
            let abandoned = watch.abandoned();
            if at == u64::MAX && !abandoned {
                return false;
            }
            if abandoned || watch.elapsed_ms() >= at {
                // With no memory left the exception cannot be made, and what the engine raises in
                // its place can be caught.
                let stop = stops.fetch_add(1, Ordering::Relaxed).saturating_add(1);
                runtime.set_memory(JS_MEMORY_LIMIT.saturating_add(STOP_ROOM.saturating_mul(stop)));
                if timed_out.swap(true, Ordering::Relaxed) && !closed.swap(true, Ordering::Relaxed) {
                    // Every call is over this limit.
                    runtime.set_stack(1);
                }
                return true;
            }
            false
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A runtime that has been set up must tear down cleanly.
    ///
    /// QuickJS asserts that every object is freed when the runtime goes, so a leaked
    /// context reference (which is what capturing a `Ctx` in a JavaScript closure
    /// causes) aborts the process here rather than at the end of the daemon's life.
    #[test]
    fn a_set_up_runtime_tears_down_cleanly() {
        let runtime = JsRuntime::new(64, 64).expect("a runtime");
        runtime
            .context
            .with(|ctx| {
                setup(
                    ctx.clone(),
                    runtime.host.clone(),
                    "c",
                    64,
                    64,
                    1,
                )
                .expect("the setup runs");
                ctx.eval::<(), _>("requestAnimationFrame(function () {});")
                    .expect("the script runs");
            });
        drop(runtime);
    }

    /// The same, with a script that draws and registers a gradient.
    #[test]
    fn a_drawing_runtime_tears_down_cleanly() {
        let runtime = JsRuntime::new(64, 64).expect("a runtime");
        runtime
            .context
            .with(|ctx| {
                setup(
                    ctx.clone(),
                    runtime.host.clone(),
                    "c",
                    64,
                    64,
                    1,
                )
                .expect("the setup runs");
                let result = ctx.eval::<(), _>(
                    "var c = document.getElementById('c'); \
                     var ctx = c.getContext('2d'); \
                     ctx.fillStyle = '#ff0000'; \
                     ctx.fillRect(0, 0, 10, 10); \
                     var g = ctx.createLinearGradient(0, 0, 10, 10); \
                     g.addColorStop(0, '#000000'); \
                     g.addColorStop(1, '#ffffff'); \
                     ctx.fillStyle = g; \
                     ctx.fillRect(0, 0, 10, 10);",
                );
                if let Err(e) = result {
                    let message = ctx.catch().as_exception().map(|ex| ex.to_string());
                    panic!("the script runs: {e:?} {message:?}");
                }
            });
        drop(runtime);
    }

    /// A gradient the script keeps must still paint after thousands of dropped ones,
    /// and the dropped ones must not be retained (#941): their geometry and stops live
    /// in class instances the gradient objects hold, so they are collected with the
    /// objects and the heap stays bounded however many were made.
    #[test]
    fn a_kept_gradient_still_paints_after_thousands_of_dropped_ones() {
        let runtime = JsRuntime::new(64, 64).expect("a runtime");
        runtime.context.with(|ctx| {
            setup(ctx.clone(), runtime.host.clone(), "c", 64, 64, 1)
                .expect("setup");
            ctx.eval::<(), _>(
                "var c = document.getElementById('c'); var ctx = c.getContext('2d'); \
                 var kept = ctx.createLinearGradient(0, 0, 8, 0); \
                 kept.addColorStop(0, '#ff0000'); kept.addColorStop(1, '#0000ff'); \
                 for (var i = 0; i < 20000; i++) { \
                   var g = (i % 2 === 0) ? ctx.createLinearGradient(0, 0, 8, 8) : ctx.createRadialGradient(4, 4, 1, 4, 4, 4); \
                   g.addColorStop(0, '#ff0000'); g.addColorStop(1, '#0000ff'); \
                   ctx.fillStyle = g; ctx.fillRect(0, 0, 8, 8); \
                 } \
                 ctx.fillStyle = kept; ctx.fillRect(0, 0, 8, 8);",
            )
            .expect("the script runs");
        });
        let usage = runtime.runtime.memory_usage();
        assert!(
            usage.malloc_size < 8 * 1024 * 1024,
            "the JS heap holds dropped gradients: {} bytes",
            usage.malloc_size
        );
        let host = runtime.host.lock().expect("the host");
        let raster = host.raster.lock().expect("the raster");
        let pixels = raster.pixels();
        assert!(
            pixels.len() >= 4 && pixels[0] > 200 && pixels[2] < 60,
            "the kept gradient did not paint its red end: {pixels:.8?}"
        );
        drop(raster);
        drop(host);
        drop(runtime);
    }

    /// #1150: every native entry a script can call in a loop asks the deadline.
    #[test]
    fn every_native_entry_refuses_once_the_time_is_well_past() {
        const CALLS: &[&str] = &[
            "x.fillRect(0,0,1,1)", "x.clearRect(0,0,1,1)", "x.strokeRect(0,0,1,1)", "x.beginPath()", "x.closePath()",
            "x.moveTo(0,0)", "x.lineTo(1,1)", "x.quadraticCurveTo(0,0,1,1)", "x.bezierCurveTo(0,0,1,1,2,2)",
            "x.arc(0,0,1,0,1)", "x.ellipse(0,0,1,1,0,0,1)", "x.rect(0,0,1,1)", "x.fill()", "x.stroke()", "x.clip()",
            "x.setLineDash([1])", "x.getLineDash()", "x.save()", "x.restore()", "x.translate(1,1)", "x.scale(1,1)",
            "x.rotate(1)", "x.setTransform(1,0,0,1,0,0)", "x.resetTransform()", "x.drawImage(c,0,0)",
            "x.createLinearGradient(0,0,1,1)", "x.createRadialGradient(0,0,0,1,1,1)", "x.createConicGradient(0,0,0)",
            "g.addColorStop(0,'red')", "x.createImageData(1,1)", "x.getImageData(0,0,1,1)", "x.putImageData(i,0,0)",
            "x.fillText('a')", "x.fillStyle='red'", "x.strokeStyle='red'", "x.shadowColor='red'", "c.width=4",
            "c.height=4", "document.getElementById('c')", "document.createElement('canvas')", "setTimeout(f,0)",
            "setInterval(f,100)", "Math.random()", "performance.now()", "Date.now()", "console.log('a')",
        ];
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let runtime = JsRuntime::new(8, 8).expect("a runtime");
            let answered: Vec<&str> = runtime.context.with(|ctx| {
                setup(ctx.clone(), runtime.host.clone(), "c", 8, 8, 1).expect("setup");
                ctx.eval::<(), _>(
                    "var c = document.getElementById('c'), x = c.getContext('2d'), f = function () {}; \
                     var g = x.createLinearGradient(0, 0, 1, 1), i = x.createImageData(1, 1); x.save();",
                )
                .expect("the things to call");
                runtime.deadline.start(0);
                std::thread::sleep(std::time::Duration::from_millis(RUST_CALL_GRACE_MS + 50));
                CALLS
                    .iter()
                    .copied()
                    .filter(|call| {
                        // Twice over, since the engine's own stop may land on the first try.
                        let stopped = (0..2).any(|_| {
                            let ran = ctx.eval::<(), _>(*call).is_ok();
                            let thrown = ctx.catch();
                            let text = thrown.as_exception().map(|e| e.to_string()).unwrap_or_default();
                            !ran && text.contains("ran out of time")
                        });
                        !stopped
                    })
                    .collect()
            });
            runtime.deadline.clear();
            let _ = tx.send(answered);
        });
        let answered = rx.recv_timeout(std::time::Duration::from_secs(10)).expect("over in time");
        assert!(answered.is_empty(), "these did not ask the deadline: {answered:?}");
    }
}
