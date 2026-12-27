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
use crate::raster::{Context as RasterContext, FillStyle, LinearGradientSpec, RadialGradientSpec};
use rquickjs::function::Opt;
use rquickjs::{qjs, Array, Context, Ctx, Exception, Function, Object, Runtime, TypedArray, U8Clamped, Value};

/// The shared, mutable Rust state the JS closures reach into.
pub type Shared<T> = std::sync::Arc<std::sync::Mutex<T>>;

/// The host's Rust state: the raster context, the clock and the random source.
pub struct Host {
    /// The canvas' pixel buffer. Drawing goes here.
    pub raster: RasterContext,
    /// The effect clock in milliseconds.
    pub now_ms: f64,
    /// The seeded random source.
    pub rng: Rng,
    /// The deadline of the script call in progress, for the calls that do long work in Rust.
    deadline: Deadline,
}

impl Host {
    fn new(raster: RasterContext, deadline: Deadline) -> Self {
        Self {
            deadline,
            raster,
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
    stops: Shared<Vec<(f32, CssColor)>>,
    /// The stops of every gradient the runtime holds, counted together.
    total: StopCount,
}

type StopCount = std::sync::Arc<std::sync::atomic::AtomicUsize>;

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
}

impl GradientData {
    fn new(geometry: GradientGeometry, total: StopCount) -> Self {
        Self { geometry, total, stops: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())) }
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
        }
    }

    fn push_stop(&self, offset: f32, color: CssColor) {
        use std::sync::atomic::Ordering;
        if let Ok(mut stops) = self.stops.lock() {
            if stops.len() >= MAX_GRADIENT_STOPS || self.total.load(Ordering::Relaxed) >= MAX_ALL_STOPS {
                return;
            }
            self.total.fetch_add(1, Ordering::Relaxed);
            stops.push((offset, color));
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
/// The global the queued zero-delay timers are stored in.
pub const TIMEOUT_SLOT: &str = "__timeouts";
/// The global holding the context's save/restore snapshot stack (#940). Each entry is
/// a plain object with the context's JS-visible properties, so a gradient style keeps
/// its identity across a restore.
pub const STATE_STACK_SLOT: &str = "__ctxStateStack";

/// The values behind the context's state accessors. `save` and `restore` copy them directly:
/// what is in them was checked when the script assigned it.
const STATE_FIELDS: [&str; 5] = ["__fillStyle", "__strokeStyle", "__globalAlpha", "__lineWidth", "__globalCompositeOperation"];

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
    // `save` and `restore` find their stack here, so the script may not put another value in its place.
    ctx.eval::<(), _>(format!("Object.defineProperty(this, '{STATE_STACK_SLOT}', {{ value: [] }});").as_str())?;
    // The engine reads these two of its own while it builds an error, the stop of a script that ran
    // out of time included, and a browser effect has no use for them: setting them does nothing.
    ctx.eval::<(), _>(
        "Object.defineProperties(Error, { \
         prepareStackTrace: { configurable: false, get: function () {}, set: function () {} }, \
         stackTraceLimit: { configurable: false, get: function () { return 10; }, set: function () {} } });",
    )?;
    // `window` is the global object.
    globals.set("window", globals.clone())?;

    // `Math.random` is replaced with a seeded generator, so a run is reproducible.
    let math = globals.get::<_, Object<'js>>("Math")?;
    let random_host = host.clone();
    let random_fn = Function::new(ctx.clone(), move || -> f64 {
        random_host
            .lock()
            .map(|mut host| host.rng.next_unit())
            .unwrap_or(0.0)
    })?;
    math.set("random", random_fn)?;

    // `console.log` forwards to tracing. The four names are aliases made in
    // JavaScript, so no function object has to be cloned (cloning one leaks a context
    // reference in rquickjs).
    let console = Object::new(ctx.clone())?;
    let log_fn = Function::new(ctx.clone(), |args: rquickjs::function::Rest<Value<'js>>| {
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
    let add_color_stop = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>, object: Object<'js>, offset: f64, color: String| -> rquickjs::Result<()> {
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
    let valid_style = Function::new(ctx.clone(), |value: Value<'js>| -> rquickjs::Result<bool> {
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
    let context_2d = make_context_2d(ctx.clone(), host.clone())?;
    globals.set("__canvasContext", context_2d)?;
    // The state properties are accessors, as in a browser (#940): an assignment the
    // browser would ignore (an unparseable colour, an alpha outside 0..1 or not finite,
    // a line width that is not above zero, an unknown composite operation) leaves the
    // previous value in place, and the property reads back what is in force. The backing
    // values live in ordinary properties beside them.
    ctx.eval::<(), _>(
        "__canvasContext.__fillStyle = __canvasContext.fillStyle; \
         __canvasContext.__strokeStyle = __canvasContext.strokeStyle; \
         __canvasContext.__globalAlpha = __canvasContext.globalAlpha; \
         __canvasContext.__lineWidth = __canvasContext.lineWidth; \
         __canvasContext.__globalCompositeOperation = __canvasContext.globalCompositeOperation; \
         (function () { \
         var composites = ['source-over','lighter','copy','source','destination','destination-over',\
                           'source-in','destination-in','source-out','destination-out',\
                           'source-atop','destination-atop','xor']; \
         Object.defineProperties(__canvasContext, { \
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
           globalCompositeOperation: { enumerable: true, configurable: true, \
             get: function () { return this.__globalCompositeOperation; }, \
             set: function (v) { if (composites.indexOf(v) >= 0) { this.__globalCompositeOperation = v; } } } \
         }); })();",
    )?;
    let element = Object::new(ctx.clone())?;
    element.set("id", canvas_id)?;
    element.set("width", width)?;
    element.set("height", height)?;
    globals.set("__canvasElement", element)?;
    // `getContext("2d")` returns the canvas' 2D context. The wrapper is written in
    // JavaScript so no function object has to be cloned.
    ctx.eval::<(), _>(
        "__canvasElement.getContext = function (kind) { return kind === '2d' ? __canvasContext : null; };",
    )?;
    // `document.getElementById(id)` returns the canvas element. The element lives in a
    // global so no object has to be cloned (cloning one leaks a context reference in
    // rquickjs).
    let wanted_id = canvas_id.to_string();
    let get_element_by_id = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>, id: String| -> rquickjs::Result<Object<'js>> {
        if id != wanted_id {
            return Object::new(_this.0.ctx().clone());
        }
        let globals = _this.0.ctx().globals();
        globals.get::<_, Object<'js>>("__canvasElement")
    })?;

    let document = Object::new(ctx.clone())?;
    document.set("getElementById", get_element_by_id)?;
    globals.set("document", document)?;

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
    let now_fn = Function::new(ctx.clone(), move || -> f64 {
        clock_host.lock().map(|h| h.now_ms).unwrap_or(0.0)
    })?;
    performance.set("now", now_fn)?;
    globals.set("performance", performance)?;

    // `Date.now()` is driven by the effect clock too, so an effect that reads it stays
    // in step with `performance.now()`.
    let date_host = host.clone();
    let date = globals.get::<_, Object<'js>>("Date")?;
    let date_now = Function::new(ctx.clone(), move || -> f64 {
        date_host.lock().map(|h| h.now_ms).unwrap_or(0.0)
    })?;
    date.set("now", date_now)?;

    // `setTimeout(fn, delay)` queues the callback with a due time in a JavaScript array;
    // the host runs the entries whose due time has arrived each frame.
    let timer_host = host.clone();
    let set_timeout = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, cb: Function<'js>, delay: Opt<f64>| -> rquickjs::Result<()> {
        let c = this.0.ctx().clone();
        let globals = c.globals();
        let queue = globals.get::<_, Array<'js>>(TIMEOUT_SLOT)?;
        // The entry is `[due_ms, callback]`, due on the effect clock; the host runs it on the
        // first frame at or after that time. A missing, negative or NaN delay is 0, as in browsers.
        let delay = delay.0.filter(|d| d.is_finite() && *d > 0.0).unwrap_or(0.0);
        let now = timer_host.lock().map(|h| h.now_ms).unwrap_or(0.0);
        let entry = Array::new(c.clone())?;
        entry.set(0, now + delay)?;
        entry.set(1, cb)?;
        queue.set(queue.len(), entry)?;
        Ok(())
    })?;
    globals.set("setTimeout", set_timeout)?;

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
    composite: Option<String>,
}

impl ScriptState {
    fn read(obj: &Object<'_>) -> rquickjs::Result<Self> {
        Ok(Self {
            alpha: read(obj, "globalAlpha")?,
            line_width: read(obj, "lineWidth")?,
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
fn in_time(host: &Shared<Host>, ctx: &Ctx<'_>) -> rquickjs::Result<()> {
    let Ok(deadline) = host.lock().map(|host| host.deadline.clone()) else { return Ok(()) };
    deadline.check(ctx)
}

/// Registers the 2D context's methods. Each one reads the object's style properties and
/// calls into the Rust raster context.
///
/// Every method takes its context from the call's `this` binding, because a closure
/// may not capture a [`Ctx`] (see the module docs).
fn define_context_methods<'js>(ctx: &Ctx<'js>, obj: &Object<'js>, host: Shared<Host>) {
    // The style properties live on the JS object; the drawing methods read them from
    // the `this` binding the script passes in.
    //
    // The host handle is called `state` throughout, because the drawing methods also
    // take a `height` argument.
    macro_rules! method {
        ($name:literal, $f:expr) => {{
            let f = $f;
            let _ = obj.set($name, f);
        }};
    }

    // --- shapes ---------------------------------------------------------

    let state = host.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, x: f64, y: f64, w: f64, h: f64| {
        let Some(this) = this.0.as_object() else {
            return Ok::<(), rquickjs::Error>(());
        };
        in_time(&state, this.ctx())?;
        let script = ScriptState::read(this)?;
        let style = style_of(this, "fillStyle")?;
        let Ok(mut state) = state.lock() else { return Ok::<(), rquickjs::Error>(()) };
        script.apply(&mut state.raster);
        if let Some(style) = style {
            state.raster.set_fill_style(style);
        }
        state.raster.fill_rect(x as f32, y as f32, w as f32, h as f32);
        Ok::<(), rquickjs::Error>(())
    });
    method!("fillRect", f);

    let state = host.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, x: f64, y: f64, w: f64, h: f64| {
        let Some(this) = this.0.as_object() else {
            return Ok::<(), rquickjs::Error>(());
        };
        in_time(&state, this.ctx())?;
        let script = ScriptState::read(this)?;
        let Ok(mut state) = state.lock() else { return Ok::<(), rquickjs::Error>(()) };
        script.apply(&mut state.raster);
        state.raster.clear_rect(x as f32, y as f32, w as f32, h as f32);
        Ok::<(), rquickjs::Error>(())
    });
    method!("clearRect", f);

    let state = host.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, x: f64, y: f64, w: f64, h: f64| {
        let Some(this) = this.0.as_object() else {
            return Ok::<(), rquickjs::Error>(());
        };
        in_time(&state, this.ctx())?;
        let script = ScriptState::read(this)?;
        let style = style_of(this, "strokeStyle")?;
        let Ok(mut state) = state.lock() else { return Ok::<(), rquickjs::Error>(()) };
        script.apply(&mut state.raster);
        if let Some(style) = style {
            state.raster.set_stroke_style(style);
        }
        state.raster.stroke_rect(x as f32, y as f32, w as f32, h as f32);
        Ok::<(), rquickjs::Error>(())
    });
    method!("strokeRect", f);

    let state = host.clone();
    let f = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>| {
        if let Ok(mut state) = state.lock() {
            state.raster.begin_path();
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("beginPath", f);

    let state = host.clone();
    let f = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>| {
        if let Ok(mut state) = state.lock() {
            state.raster.close_path();
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("closePath", f);

    let state = host.clone();
    let f = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>, x: f64, y: f64| {
        if let Ok(mut state) = state.lock() {
            state.raster.move_to(x as f32, y as f32);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("moveTo", f);

    let state = host.clone();
    let f = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>, x: f64, y: f64| {
        if let Ok(mut state) = state.lock() {
            state.raster.line_to(x as f32, y as f32);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("lineTo", f);

    let state = host.clone();
    let f = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>, cx: f64, cy: f64, x: f64, y: f64| {
        if let Ok(mut state) = state.lock() {
            state.raster.quadratic_curve_to(cx as f32, cy as f32, x as f32, y as f32);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("quadraticCurveTo", f);

    let state = host.clone();
    let f = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>, c1x: f64, c1y: f64, c2x: f64, c2y: f64, x: f64, y: f64| {
        if let Ok(mut state) = state.lock() {
            state.raster.bezier_curve_to(c1x as f32, c1y as f32, c2x as f32, c2y as f32, x as f32, y as f32);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("bezierCurveTo", f);

    let state = host.clone();
    let f = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>, x: f64, y: f64, r: f64, start: f64, end: f64, ccw: Opt<bool>| {
        let ccw = ccw.0.unwrap_or(false);
        if let Ok(mut state) = state.lock() {
            state.raster.arc(x as f32, y as f32, r as f32, start as f32, end as f32, ccw);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("arc", f);

    // `ellipse` takes eight arguments. A JS function here can take seven parameters in
    // total, so the last two arrive in the rest arguments.
    let state = host.clone();
    let f = Function::new(ctx.clone(), move |x: f64, y: f64, rx: f64, ry: f64, rot: f64, start: f64, rest: rquickjs::function::Rest<Value<'js>>| {
        let end = rest.0.first().and_then(|v| v.as_number()).unwrap_or(0.0);
        let ccw = rest.0.get(1).and_then(|v| v.as_bool()).unwrap_or(false);
        if let Ok(mut state) = state.lock() {
            state.raster.ellipse(x as f32, y as f32, rx as f32, ry as f32, rot as f32, start as f32, end as f32, ccw);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("ellipse", f);

    let state = host.clone();
    let f = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>, x: f64, y: f64, w: f64, h: f64| {
        if let Ok(mut state) = state.lock() {
            state.raster.rect(x as f32, y as f32, w as f32, h as f32);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("rect", f);

    let state = host.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>| {
        let Some(this) = this.0.as_object() else {
            return Ok::<(), rquickjs::Error>(());
        };
        in_time(&state, this.ctx())?;
        let script = ScriptState::read(this)?;
        let style = style_of(this, "fillStyle")?;
        let Ok(mut state) = state.lock() else { return Ok::<(), rquickjs::Error>(()) };
        script.apply(&mut state.raster);
        if let Some(style) = style {
            state.raster.set_fill_style(style);
        }
        state.raster.fill();
        Ok::<(), rquickjs::Error>(())
    });
    method!("fill", f);

    let state = host.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>| {
        let Some(this) = this.0.as_object() else {
            return Ok::<(), rquickjs::Error>(());
        };
        in_time(&state, this.ctx())?;
        let script = ScriptState::read(this)?;
        let style = style_of(this, "strokeStyle")?;
        let Ok(mut state) = state.lock() else { return Ok::<(), rquickjs::Error>(()) };
        script.apply(&mut state.raster);
        if let Some(style) = style {
            state.raster.set_stroke_style(style);
        }
        state.raster.stroke();
        Ok::<(), rquickjs::Error>(())
    });
    method!("stroke", f);

    // --- state ----------------------------------------------------------
    //
    // The script writes the state properties on the context object, so `save` and
    // `restore` snapshot them there.

    // `save` first syncs the JS-visible state into the raster context, then pushes both
    // stacks: the raster state (transform and all) and a snapshot of the JS properties,
    // fillStyle and strokeStyle included (#940). Without the sync, a style changed since
    // the last draw would be lost, and without the snapshot the next draw would read the
    // changed JS property straight back over the restored raster state.
    let state = host.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>| {
        let Some(this) = this.0.as_object() else {
            return Ok::<(), rquickjs::Error>(());
        };
        let script = ScriptState::read(this)?;
        let fill = style_of(this, "fillStyle")?;
        let stroke = style_of(this, "strokeStyle")?;
        // Snapshot the JS-visible properties beside the raster state. Any of these steps can run
        // the script's code, so each error is passed on, as in `read`. The entry has no prototype:
        // a property the script put on `Object.prototype` is not one of the context's.
        let ctx = this.ctx().clone();
        let entry = Object::new(ctx.clone())?;
        entry.set_prototype(None)?;
        for name in STATE_FIELDS {
            if let Some(value) = read::<Value<'js>>(this, name)? {
                entry.set(name, value)?;
            }
        }
        let stack: Array<'js> = ctx.globals().get(STATE_STACK_SLOT)?;
        if stack.len() >= crate::raster::MAX_SAVED_STATES {
            stack.as_object().get::<_, Function<'js>>("shift")?.call::<_, Value<'js>>((rquickjs::function::This(stack.clone()),))?;
        }
        stack.set(stack.len(), entry)?;
        let Ok(mut state) = state.lock() else { return Ok::<(), rquickjs::Error>(()) };
        script.apply(&mut state.raster);
        if let Some(fill) = fill {
            state.raster.set_fill_style(fill);
        }
        if let Some(stroke) = stroke {
            state.raster.set_stroke_style(stroke);
        }
        state.raster.save();
        Ok::<(), rquickjs::Error>(())
    });
    method!("save", f);

    // `restore` pops both stacks and writes the snapshotted properties back onto the JS
    // object. On an empty stack it changes nothing (#940).
    let state = host.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>| {
        let Some(this) = this.0.as_object() else {
            return Ok::<(), rquickjs::Error>(());
        };
        let ctx = this.ctx().clone();
        let stack: Array<'js> = ctx.globals().get(STATE_STACK_SLOT)?;
        let Some(top) = stack.len().checked_sub(1) else {
            return Ok::<(), rquickjs::Error>(());
        };
        let entry: Object<'js> = stack.get(top)?;
        stack.as_object().set("length", top)?;
        {
            let Ok(mut state) = state.lock() else { return Ok::<(), rquickjs::Error>(()) };
            state.raster.restore();
        }
        for name in STATE_FIELDS {
            if let Some(value) = read::<Value<'js>>(&entry, name)? {
                this.set(name, value)?;
            }
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("restore", f);

    let state = host.clone();
    let f = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>, x: f64, y: f64| {
        if let Ok(mut state) = state.lock() {
            state.raster.translate(x as f32, y as f32);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("translate", f);

    let state = host.clone();
    let f = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>, x: f64, y: f64| {
        if let Ok(mut state) = state.lock() {
            state.raster.scale(x as f32, y as f32);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("scale", f);

    let state = host.clone();
    let f = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>, angle: f64| {
        if let Ok(mut state) = state.lock() {
            state.raster.rotate(angle as f32);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("rotate", f);

    let state = host.clone();
    let f = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>, a: f64, b: f64, c: f64, d: f64, e: f64, f: f64| {
        if let Ok(mut state) = state.lock() {
            state.raster.set_transform(a as f32, b as f32, c as f32, d as f32, e as f32, f as f32);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("setTransform", f);

    let state = host.clone();
    let f = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>| {
        if let Ok(mut state) = state.lock() {
            state.raster.reset_transform();
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("resetTransform", f);

    // --- gradients ------------------------------------------------------
    //
    // A gradient is a JS object holding its parsed data in a class instance; the
    // painter reads that data back when the gradient is used as a fill or stroke
    // style. Keeping it on the object means a dropped gradient is collected with
    // it (#941), and the painter never re-reads JavaScript properties per fill.

    let total = StopCount::default();
    let all = total.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, x0: f64, y0: f64, x1: f64, y1: f64| -> rquickjs::Result<Object<'js>> {
        // The gradient object is built in JavaScript, so no context is captured.
        let ctx = this.0.ctx().clone();
        let make: Function<'js> = ctx.globals().get("__makeGradient")?;
        let gradient: Object<'js> = make.call(())?;
        let data = GradientData::new(GradientGeometry::Linear {
            x0: x0 as f32,
            y0: y0 as f32,
            x1: x1 as f32,
            y1: y1 as f32,
        }, all.clone());
        gradient.set("__gradientData", rquickjs::Class::instance(ctx, data)?)?;
        Ok(gradient)
    });
    method!("createLinearGradient", f);

    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, x0: f64, y0: f64, r0: f64, x1: f64, y1: f64, r1: f64| -> rquickjs::Result<Object<'js>> {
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
        }, total.clone());
        gradient.set("__gradientData", rquickjs::Class::instance(ctx, data)?)?;
        Ok(gradient)
    });
    method!("createRadialGradient", f);

    // --- image data -----------------------------------------------------
    //
    // `ImageData.data` is a real `Uint8ClampedArray`, as in a browser, so an effect can
    // read and write individual bytes.

    let state = host.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, w: f64, h: f64| -> rquickjs::Result<Object<'js>> {
        in_time(&state, this.0.ctx())?;
        let (w, h) = image_size(this.0.ctx(), w, h)?;
        let bytes = vec![U8Clamped(0); w as usize * h as usize * 4];
        let image = this.0.ctx().eval::<Object<'js>, _>("({})")?;
        image.set("width", w)?;
        image.set("height", h)?;
        image.set("data", TypedArray::<U8Clamped>::new_copy(this.0.ctx().clone(), &bytes)?)?;
        Ok(image)
    });
    method!("createImageData", f);

    let state = host.clone();
    let f = Function::new(ctx.clone(), move |this: rquickjs::function::This<Value<'js>>, x: f64, y: f64, w: f64, h: f64| -> rquickjs::Result<Object<'js>> {
        in_time(&state, this.0.ctx())?;
        let (w, h) = image_size(this.0.ctx(), w, h)?;
        let bytes = match state.lock() {
            Ok(state) => state.raster.get_image_data(x as i32, y as i32, w, h),
            Err(_) => Vec::new(),
        };
        let clamped: Vec<U8Clamped> = bytes.into_iter().map(U8Clamped).collect();
        let image = this.0.ctx().eval::<Object<'js>, _>("({})")?;
        image.set("width", w)?;
        image.set("height", h)?;
        image.set("data", TypedArray::<U8Clamped>::new_copy(this.0.ctx().clone(), &clamped)?)?;
        Ok(image)
    });
    method!("getImageData", f);

    let state = host.clone();
    let f = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>, image: Object<'js>, x: f64, y: f64| {
        in_time(&state, image.ctx())?;
        let width = read::<u32>(&image, "width")?.unwrap_or(0);
        let bytes = match read::<TypedArray<'js, U8Clamped>>(&image, "data")? {
            Some(array) => match array.as_raw() {
                // SAFETY: the typed array's buffer is alive for the duration of the call.
                Some(raw) => unsafe { raw.as_ref() }.to_vec(),
                None => Vec::new(),
            },
            None => Vec::new(),
        };
        if let Ok(mut state) = state.lock() {
            state.raster.put_image_data_with_width(&bytes, x as i32, y as i32, width);
        }
        Ok::<(), rquickjs::Error>(())
    });
    method!("putImageData", f);

    // `fillText` is a no-op that logs: text rendering needs a font engine, which is out
    // of scope for v1.
    let f = Function::new(ctx.clone(), move |_this: rquickjs::function::This<Value<'js>>, _text: String| {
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

/// The 2D context object, handed to the effect.
fn make_context_2d<'js>(ctx: Ctx<'js>, host: Shared<Host>) -> rquickjs::Result<Object<'js>> {
    let obj = Object::new(ctx.clone())?;

    // The style properties live on the JS object; the drawing methods read them.
    obj.set("fillStyle", "#000000")?;
    obj.set("strokeStyle", "#000000")?;
    obj.set("globalAlpha", 1.0f64)?;
    obj.set("lineWidth", 1.0f64)?;
    obj.set("globalCompositeOperation", "source-over")?;

    define_context_methods(&ctx, &obj, host);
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
    pub fn new(width: u32, height: u32) -> rquickjs::Result<Self> {
        let runtime = Runtime::new()?;
        // The per-call deadline bounds CPU time, not heap. Without a cap an effect that keeps
        // data across frames grows the daemon until the machine is out of memory.
        runtime.set_memory_limit(JS_MEMORY_LIMIT);
        let context = Context::full(&runtime)?;
        // The script runs with a deadline: a runaway script is stopped instead of
        // hanging the thread it runs on.
        // SAFETY: `ctx` is a live context of `runtime`.
        let raw = context.with(|ctx| unsafe { qjs::JS_GetRuntime(ctx.as_raw().as_ptr()) });
        let deadline = Deadline::new(raw);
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
/// The deadline is counted from the instant the runtime was made, so the handler only
/// has to read a clock and compare two numbers: no lock, nothing that can block the
/// engine.
#[derive(Debug, Clone)]
pub struct Deadline {
    /// The instant the runtime was made. The deadlines are counted from here.
    base: std::time::Instant,
    /// The deadline of the call in progress, in milliseconds since `base`.
    /// `u64::MAX` means "no limit".
    at_ms: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// Set when the last call ran out of time.
    timed_out: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// How many stops the call in progress has had.
    stops: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    /// Set while the script may call no function; see [`Deadline::handler`].
    closed: std::sync::Arc<std::sync::atomic::AtomicBool>,
    runtime: RawRuntime,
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
const RUST_CALL_GRACE_MS: u64 = 1000;

impl Deadline {
    /// A deadline with no call in progress.
    fn new(runtime: *mut qjs::JSRuntime) -> Self {
        Self {
            runtime: RawRuntime(runtime),
            closed: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            stops: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            base: std::time::Instant::now(),
            at_ms: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(u64::MAX)),
            timed_out: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }

    /// Starts a call with this budget, in milliseconds.
    pub fn start(&self, budget_ms: u64) {
        use std::sync::atomic::Ordering;
        self.timed_out.store(false, Ordering::Relaxed);
        self.reopen();
        let at = self.base.elapsed().as_millis() as u64 + budget_ms;
        self.at_ms.store(at, Ordering::Relaxed);
    }

    /// Ends the call: there is no limit again.
    pub fn clear(&self) {
        use std::sync::atomic::Ordering;
        self.at_ms.store(u64::MAX, Ordering::Relaxed);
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
        let at = self.at_ms.load(Ordering::Relaxed);
        if self.base.elapsed().as_millis() as u64 <= at.saturating_add(RUST_CALL_GRACE_MS) {
            return Ok(());
        }
        self.timed_out.store(true, Ordering::Relaxed);
        Err(Exception::throw_internal(ctx, "the script ran out of time"))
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
        let at_ms = self.at_ms.clone();
        let timed_out = self.timed_out.clone();
        let base = self.base;
        let (closed, stops, runtime) = (self.closed.clone(), self.stops.clone(), self.runtime);
        Box::new(move || {
            let at = at_ms.load(Ordering::Relaxed);
            if at == u64::MAX {
                return false;
            }
            if base.elapsed().as_millis() as u64 >= at {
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
        let pixels = host.raster.pixels();
        assert!(
            pixels.len() >= 4 && pixels[0] > 200 && pixels[2] < 60,
            "the kept gradient did not paint its red end: {pixels:.8?}"
        );
        drop(host);
        drop(runtime);
    }
}
