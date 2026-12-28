//! A software Canvas 2D context backed by `tiny-skia`.
//!
//! The context keeps its own state stack (as the HTML spec requires) and rasterizes into
//! an RGBA8 premultiplied pixmap. Drawing is anti-aliased and source-over with straight
//! alpha, which is what a browser does, so the same script produces the same picture.
//!
//! The JS bindings in [`crate::js`] call into this module; nothing here knows about JS.

use crate::color::CssColor;
use crate::limits::{in_reach, Held, CANVAS_BYTES, MAX_REACH, SEGMENT_BYTES};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tiny_skia::{
    BlendMode, ColorSpace, FillRule, FilterQuality, GradientStop, IntRect, LineCap, LineJoin,
    LinearGradient, Mask, Paint, PathBuilder, PathSegment, Pattern, Pixmap, PixmapPaint, Point,
    PremultipliedColorU8, RadialGradient, Shader, SpreadMode, Stroke, StrokeDash, Transform,
};

/// Default canvas size when the file declares none.
pub const DEFAULT_WIDTH: u32 = 320;
pub const DEFAULT_HEIGHT: u32 = 200;

/// A paint source: a solid color or a gradient.
#[derive(Debug, Clone)]
pub enum FillStyle {
    Solid(CssColor),
    Linear(LinearGradientSpec),
    Radial(RadialGradientSpec),
    Conic(ConicGradientSpec),
}

/// What one gradient color stop costs.
pub const STOP_BYTES: usize = std::mem::size_of::<(f32, CssColor)>();

/// A gradient's color stops. Saved states and styles share one list; every list that exists is
/// counted in the effect's [`Held`] bytes for as long as it lives.
#[derive(Debug, Default)]
pub struct Stops {
    list: Vec<(f32, CssColor)>,
    held: Held,
}

impl Stops {
    pub fn new(held: Held) -> Self {
        Self { list: Vec::new(), held }
    }

    pub fn push(&mut self, offset: f32, color: CssColor) {
        self.held.add(STOP_BYTES);
        self.list.push((offset, color));
    }
}

impl std::ops::Deref for Stops {
    type Target = [(f32, CssColor)];
    fn deref(&self) -> &Self::Target {
        &self.list
    }
}

impl Clone for Stops {
    fn clone(&self) -> Self {
        self.held.add(self.list.len() * STOP_BYTES);
        Self { list: self.list.clone(), held: self.held.clone() }
    }
}

impl Drop for Stops {
    fn drop(&mut self) {
        self.held.sub(self.list.len() * STOP_BYTES);
    }
}

#[derive(Debug, Clone)]
pub struct ConicGradientSpec {
    pub start_angle: f64,
    pub x: f32,
    pub y: f32,
    pub stops: Arc<Stops>,
}

/// The most device pixels one conic gradient paint covers. Each is computed on its own, and the
/// call cannot be stopped once it runs; this many stay within one frame's time and cover the
/// largest canvas the lights are rendered from, 1280 x 800.
pub const MAX_CONIC_PIXELS: u64 = 1_100_000;

/// The rasterizer walks every stop of a linear or radial gradient for every pixel. Past this many
/// stops, a paint is held to [`MAX_STOP_PIXELS`].
const FREE_STOPS: u64 = 16;
/// The most pixels times stops of one linear or radial gradient paint: under a frame's time.
const MAX_STOP_PIXELS: u64 = 400_000_000;

/// The most dashes one stroke is cut into. Each is an outline of its own to build and paint.
pub const MAX_DASHES: f64 = 20_000.0;

#[derive(Debug, Clone)]
pub struct LinearGradientSpec {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    pub stops: Arc<Stops>,
}

#[derive(Debug, Clone)]
pub struct RadialGradientSpec {
    pub x0: f32,
    pub y0: f32,
    pub r0: f32,
    pub x1: f32,
    pub y1: f32,
    pub r1: f32,
    pub stops: Arc<Stops>,
}

/// The composite operations this runtime supports. Assigning anything else keeps the one in
/// force, as in a browser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Composite {
    SourceOver,
    Lighter,
    Copy,
    Source,
    Destination,
    DestinationOver,
    SourceIn,
    DestinationIn,
    SourceOut,
    DestinationOut,
    SourceAtop,
    DestinationAtop,
    Xor,
}

impl Composite {
    /// Parses a `globalCompositeOperation` value, or `None` when the browser would
    /// ignore the assignment and keep the previous operation (#940).
    pub fn parse_known(value: &str) -> Option<Self> {
        match value {
            "source-over" => Some(Self::SourceOver),
            "lighter" => Some(Self::Lighter),
            "copy" => Some(Self::Copy),
            "source" => Some(Self::Source),
            "destination" => Some(Self::Destination),
            "destination-over" => Some(Self::DestinationOver),
            "source-in" => Some(Self::SourceIn),
            "destination-in" => Some(Self::DestinationIn),
            "source-out" => Some(Self::SourceOut),
            "destination-out" => Some(Self::DestinationOut),
            "source-atop" => Some(Self::SourceAtop),
            "destination-atop" => Some(Self::DestinationAtop),
            "xor" => Some(Self::Xor),
            _ => None,
        }
    }

    fn to_blend(self) -> BlendMode {
        match self {
            Self::SourceOver => BlendMode::SourceOver,
            Self::Lighter => BlendMode::Plus,
            Self::Copy => BlendMode::Source,
            Self::Source => BlendMode::Source,
            Self::Destination => BlendMode::Destination,
            Self::DestinationOver => BlendMode::DestinationOver,
            Self::SourceIn => BlendMode::SourceIn,
            Self::DestinationIn => BlendMode::DestinationIn,
            Self::SourceOut => BlendMode::SourceOut,
            Self::DestinationOut => BlendMode::DestinationOut,
            Self::SourceAtop => BlendMode::SourceAtop,
            Self::DestinationAtop => BlendMode::DestinationAtop,
            Self::Xor => BlendMode::Xor,
        }
    }
}

/// The drawing state, as the HTML spec defines it. `save`/`restore` push and pop these.
#[derive(Clone)]
pub struct State {
    pub fill_style: FillStyle,
    pub stroke_style: FillStyle,
    pub global_alpha: f32,
    pub line_width: f32,
    pub line_cap: LineCap,
    pub line_join: LineJoin,
    pub miter_limit: f32,
    pub line_dash: Vec<f64>,
    pub line_dash_offset: f32,
    pub shadow_blur: f32,
    pub shadow_color: CssColor,
    pub shadow_offset_x: f32,
    pub shadow_offset_y: f32,
    pub composite: Composite,
    /// The current transformation matrix.
    pub transform: Transform,
    /// The active clip mask, shared across `save()`/`restore()` until replaced by `clip()`.
    pub clip_mask: Option<Arc<TrackedMask>>,
    /// How many `clip()` calls are active in this state.
    pub clip_depth: usize,
}

impl Default for State {
    fn default() -> Self {
        Self {
            // The spec's initial fillStyle/strokeStyle is "#000000".
            fill_style: FillStyle::Solid(CssColor::BLACK),
            stroke_style: FillStyle::Solid(CssColor::BLACK),
            global_alpha: 1.0,
            line_width: 1.0,
            line_cap: LineCap::Butt,
            line_join: LineJoin::Miter,
            miter_limit: 10.0,
            line_dash: Vec::new(),
            line_dash_offset: 0.0,
            shadow_blur: 0.0,
            shadow_color: CssColor::TRANSPARENT,
            shadow_offset_x: 0.0,
            shadow_offset_y: 0.0,
            composite: Composite::SourceOver,
            transform: Transform::identity(),
            clip_mask: None,
            clip_depth: 0,
        }
    }
}

/// Shared byte counter for all live clip masks belonging to one effect.
#[derive(Debug, Clone, Default)]
pub struct ClipBudget(Arc<AtomicUsize>);

impl ClipBudget {
    fn try_reserve(&self, bytes: usize) -> bool {
        let mut current = self.0.load(Ordering::Relaxed);
        loop {
            let Some(next) = current.checked_add(bytes) else {
                return false;
            };
            if next > MAX_CLIP_BYTES {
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

/// A `tiny-skia::Mask` that returns its bytes to [`ClipBudget`] when dropped.
pub struct TrackedMask {
    mask: Mask,
    budget: ClipBudget,
    bytes: usize,
}

impl Drop for TrackedMask {
    fn drop(&mut self) {
        self.budget.release(self.bytes);
    }
}

/// A cropped source region prepared for `drawImage`.
pub struct DrawSnapshot {
    pixmap: Pixmap,
    tx: f32,
    ty: f32,
    sx: f32,
    sy: f32,
}

/// The most states `save()` keeps. Past it the oldest is forgotten, so an effect that saves every
/// frame and never restores keeps running and its memory stays bounded.
pub const MAX_SAVED_STATES: usize = 256;

/// The most nested `clip()` calls allowed in one state stack.
pub const MAX_CLIP_DEPTH: usize = 32;

/// The most bytes of clip mask data allowed across all canvases of one effect.
pub const MAX_CLIP_BYTES: usize = 32 * 1024 * 1024;

/// The most segments `setLineDash` accepts in one call.
pub const MAX_LINE_DASH: usize = 1024;

/// Maximum allowed `shadowBlur` in logical pixels.
pub const MAX_SHADOW_BLUR: f32 = 64.0;

/// Maximum scratch pixel count allowed for one shadow blur pass (16 MB RGBA).
const MAX_SHADOW_PIXELS: usize = 4 * 1024 * 1024;

/// The most segments one path holds; more are left out. The path is kept outside the script's own
/// memory limit, and a script that never calls `beginPath` adds to the same one for ever.
const MAX_PATH_SEGMENTS: usize = 200_000;

/// The most work one `fill` or `stroke` may be: the rows its segments cross, added up. A paint
/// cannot be stopped once it runs; this many rows take a few seconds, and a shape an effect can
/// draw at any useful frame rate has a small part of it.
const MAX_PAINT_ROWS: f32 = 1e7;

/// The most pairs of edges on the same rows one `fill` or `stroke` may have. The rasterizer puts
/// each edge in its place among all those already on its row, so the time grows with this number.
/// This many take a few seconds.
const MAX_EDGE_PAIRS: u64 = 4_000_000_000;

/// How many edges on the same row one segment can make. A curve is cut where it turns up or down,
/// into three at most, and a stroke has two sides.
const fn edges_of(curve: bool, stroked: bool) -> u64 {
    let pieces = if curve { 3 } else { 1 };
    if stroked { 2 * pieces } else { pieces }
}

/// The rasterizer: a pixmap plus the state stack and the current path.
pub struct Context {
    pixmap: Pixmap,
    /// The device pixmap's size. It follows the render scale; see `set_device_size`.
    width: u32,
    height: u32,
    /// The canvas size the script sees (the file's `<canvas>` size). Coordinates the script
    /// uses, and the image-data calls, are in these units.
    logical_width: u32,
    logical_height: u32,
    /// True when the canvas has a zero logical width or height (drawing is a no-op).
    empty: bool,
    /// Shared clip-mask byte budget for this effect.
    clip_budget: ClipBudget,
    state: State,
    stack: Vec<State>,
    /// The current path, in the space of `path_space`.
    path: PathBuilder,
    /// The transform the points of `path` were given under. See [`Self::place_path`].
    path_space: Transform,
    /// The current path's "is empty" flag, tracked separately because `PathBuilder` has
    /// no way to ask.
    path_has_content: bool,
    /// The centre and radius of the current path when it is exactly one full-turn `arc`
    /// (in user space). A stroke of such a path takes the annulus fast path.
    circle: Option<(f32, f32, f32)>,
    /// Whether a stroke of a full circle may take the annulus fast path. On by default;
    /// the tests turn it off to compare against tiny-skia's stroker.
    pub fast_annulus: bool,
    /// How many strokes took the annulus fast path.
    pub fast_strokes: u64,
    /// The effect's count of held bytes, what this canvas has in it, and what of that is the
    /// saved states.
    held: Held,
    charged: usize,
    stack_bytes: usize,
    /// Why the last paint was refused, for the script to be told.
    refused: Option<String>,
    /// An offscreen canvas's share of the pixel limit, given back when its pixels are freed.
    pub(crate) pixel_charge: Option<crate::js::PixelCharge>,
}

/// The scratch picture a shadow is rendered in, and how far it is then moved.
struct ShadowRegion {
    min_x: i32,
    min_y: i32,
    width: usize,
    height: usize,
    radius: usize,
    ox: i32,
    oy: i32,
}

impl Drop for Context {
    fn drop(&mut self) {
        self.held.sub(self.charged);
    }
}

/// What one saved or current state costs. Its gradient stops and clip mask are counted apart.
fn state_bytes(state: &State) -> usize {
    std::mem::size_of::<State>() + state.line_dash.len() * std::mem::size_of::<f64>()
}

/// Counts the edges of a path by the rows they cross.
struct Crowd {
    top: f32,
    rows_per_band: f32,
    /// For each band of rows, the edges that start in it and the ones that end in it.
    bands: Vec<(u64, u64)>,
}

impl Crowd {
    const BANDS: usize = 4096;

    fn new(top: f32, bottom: f32) -> Self {
        Self {
            top,
            rows_per_band: ((bottom - top) / (Self::BANDS - 1) as f32).max(1.0),
            bands: vec![(0, 0); Self::BANDS],
        }
    }

    fn band(&self, y: f32) -> usize {
        (((y - self.top) / self.rows_per_band) as usize).min(Self::BANDS - 1)
    }

    fn add(&mut self, top: f32, bottom: f32, edges: u64) {
        let (first, last) = (self.band(top), self.band(bottom));
        self.bands[first].0 += edges;
        self.bands[last].1 += edges;
    }

    /// Each edge with the ones on the row it starts on, added up.
    fn pairs(&self) -> u64 {
        let (mut pairs, mut open) = (0u64, 0u64);
        for (start, end) in &self.bands {
            open += start;
            pairs = pairs.saturating_add(start.saturating_mul(open));
            open -= end;
        }
        pairs
    }
}

impl Context {
    /// Creates a context with a transparent-black backing store, one device pixel per
    /// logical pixel.
    pub fn new(width: u32, height: u32) -> Self {
        Self::with_logical(width, height, width, height)
    }

    /// Creates a context whose script-visible canvas is `logical_width` x `logical_height`,
    /// backed by a device pixmap of `device_width` x `device_height`. Every user transform
    /// sits on top of the scale between the two.
    pub fn with_logical(
        logical_width: u32,
        logical_height: u32,
        device_width: u32,
        device_height: u32,
    ) -> Self {
        let empty = logical_width == 0 || logical_height == 0 || device_width == 0 || device_height == 0;
        let mut pixmap = match Pixmap::new(device_width.max(1), device_height.max(1)) {
            Some(pixmap) => pixmap,
            // A size the pixmap cannot hold falls back to 1x1. The stored size follows the
            // pixmap, so the buffer and the size the caller reads always agree.
            None => Pixmap::new(1, 1).expect("a 1x1 pixmap always fits"),
        };
        pixmap.fill(tiny_skia::Color::TRANSPARENT);
        let (width, height) = if empty {
            (device_width, device_height)
        } else {
            (pixmap.width(), pixmap.height())
        };
        Self {
            pixmap,
            width,
            height,
            logical_width,
            logical_height,
            empty,
            clip_budget: ClipBudget::default(),
            state: State::default(),
            stack: Vec::new(),
            path: PathBuilder::new(),
            path_space: Transform::identity(),
            path_has_content: false,
            circle: None,
            fast_annulus: true,
            fast_strokes: 0,
            held: Held::default(),
            charged: 0,
            stack_bytes: 0,
            refused: None,
            pixel_charge: None,
        }
    }

    /// Counts what this canvas holds into the effect's shared count.
    pub fn set_held(&mut self, held: Held) {
        self.held.sub(self.charged);
        self.charged = 0;
        self.held = held;
        self.settle();
    }

    /// Brings the shared count up to what this canvas holds now.
    fn settle(&mut self) {
        let now = CANVAS_BYTES + self.path.len() * SEGMENT_BYTES + state_bytes(&self.state) + self.stack_bytes;
        if now >= self.charged {
            self.held.add(now - self.charged);
        } else {
            self.held.sub(self.charged - now);
        }
        self.charged = now;
    }

    /// The sentence for a paint that was refused since the last call.
    pub fn take_refusal(&mut self) -> Option<String> {
        self.refused.take()
    }

    /// The dash pattern in force.
    pub fn line_dash(&self) -> &[f64] {
        &self.state.line_dash
    }

    /// What `save` would add to the held bytes.
    pub fn save_bytes(&self) -> usize {
        state_bytes(&self.state)
    }

    /// Connects this context to a shared clip-mask budget across an effect's canvases.
    pub fn set_clip_budget(&mut self, budget: ClipBudget) {
        self.clip_budget = budget;
    }

    /// The script-visible canvas width in pixels.
    pub fn logical_width(&self) -> u32 {
        self.logical_width
    }

    /// The script-visible canvas height in pixels.
    pub fn logical_height(&self) -> u32 {
        self.logical_height
    }

    /// Replaces the backing buffer with a freshly cleared canvas of `width` x `height`
    /// and resets drawing state, stack, clip, and path (per HTML canvas resize rules).
    /// Callers must enforce edge and memory budgets before calling this.
    pub fn reset_canvas(&mut self, width: u32, height: u32) -> Result<(), String> {
        // Release old state, clips, and backing buffer before allocating the new one.
        self.state = State::default();
        self.stack.clear();
        self.path = PathBuilder::new();
        self.path_has_content = false;
        self.circle = None;
        self.stack_bytes = 0;
        self.settle();

        if width == 0 || height == 0 {
            self.pixmap = Pixmap::new(1, 1).expect("a 1x1 pixmap always fits");
            self.pixmap.fill(tiny_skia::Color::TRANSPARENT);
            self.width = width;
            self.height = height;
            self.logical_width = width;
            self.logical_height = height;
            self.empty = true;
            return Ok(());
        }

        // Drop the old buffer before allocating the new one so peak memory stays <= new size.
        self.pixmap = Pixmap::new(1, 1).expect("a 1x1 pixmap always fits");
        let mut next = Pixmap::new(width, height)
            .ok_or_else(|| format!("canvas {width}x{height} could not be allocated"))?;
        next.fill(tiny_skia::Color::TRANSPARENT);
        self.pixmap = next;
        self.width = width;
        self.height = height;
        self.logical_width = width;
        self.logical_height = height;
        self.empty = false;
        Ok(())
    }

    /// The canvas' width in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// The canvas' height in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// The RGBA8 pixels, row-major, 4 bytes per pixel.
    pub fn pixels(&self) -> &[u8] {
        self.pixmap.data()
    }

    /// Device pixels per logical pixel, horizontally.
    pub fn scale_x(&self) -> f32 {
        if self.empty || self.logical_width == 0 {
            1.0
        } else {
            self.width as f32 / self.logical_width as f32
        }
    }

    /// Device pixels per logical pixel, vertically.
    pub fn scale_y(&self) -> f32 {
        if self.empty || self.logical_height == 0 {
            1.0
        } else {
            self.height as f32 / self.logical_height as f32
        }
    }

    /// Resizes the device pixmap, keeping the drawing: the old pixels are resampled
    /// (nearest) into the new size, so a trail survives a change of render scale. A size
    /// the pixmap cannot hold leaves the context as it was.
    pub fn set_device_size(&mut self, width: u32, height: u32) {
        if self.empty {
            return;
        }
        let (width, height) = (width.max(1), height.max(1));
        if (width, height) == (self.width, self.height) {
            return;
        }
        let Some(mut next) = Pixmap::new(width, height) else {
            return;
        };
        let (old_w, old_h) = (self.width as usize, self.height as usize);
        let (new_w, new_h) = (width as usize, height as usize);
        let old = self.pixmap.pixels();
        let new = next.pixels_mut();
        for y in 0..new_h {
            let sy = (y * old_h / new_h).min(old_h - 1);
            for x in 0..new_w {
                let sx = (x * old_w / new_w).min(old_w - 1);
                new[y * new_w + x] = old[sy * old_w + sx];
            }
        }
        // Keep active clip masks aligned with the new device pixmap dimensions.
        let mut remapped: HashMap<*const TrackedMask, Option<Arc<TrackedMask>>> = HashMap::new();
        let budget = self.clip_budget.clone();
        let mut remap = |slot: &mut Option<Arc<TrackedMask>>| {
            let Some(old_arc) = slot.take() else { return };
            let key = Arc::as_ptr(&old_arc);
            if let Some(existing) = remapped.get(&key) {
                *slot = existing.clone();
                return;
            }
            let bytes = (width as usize).saturating_mul(height as usize);
            let resampled = resample_mask(&old_arc.mask, width, height)
                .map(|mask| Arc::new(TrackedMask { mask, budget: budget.clone(), bytes }));
            if resampled.is_some() {
                // Account for the replacement mask's bytes; old_arc releases its bytes when dropped.
                budget.0.fetch_add(bytes, Ordering::Relaxed);
            }
            remapped.insert(key, resampled.clone());
            *slot = resampled;
        };
        remap(&mut self.state.clip_mask);
        for saved in &mut self.stack {
            remap(&mut saved.clip_mask);
        }
        self.pixmap = next;
        self.width = width;
        self.height = height;
    }

    /// The transform from the script's user space to device pixels: the current user
    /// transform, then the render scale. The scale sits under every user transform, so
    /// `setTransform` and `resetTransform` keep it.
    fn device_transform(&self) -> Transform {
        let (sx, sy) = (self.scale_x(), self.scale_y());
        let t = self.state.transform;
        Transform::from_row(sx * t.sx, sy * t.ky, sx * t.kx, sy * t.sy, sx * t.tx, sy * t.ty)
    }

    // ------------------------------------------------------------ state

    pub fn save(&mut self) {
        if self.stack.len() >= MAX_SAVED_STATES {
            let oldest = self.stack.remove(0);
            self.stack_bytes -= state_bytes(&oldest);
        }
        self.stack_bytes += state_bytes(&self.state);
        self.stack.push(self.state.clone());
        self.settle();
    }

    /// Pops the saved state. Returns whether there was one: a `restore()` on an empty
    /// stack changes nothing, as in a browser (#940).
    pub fn restore(&mut self) -> bool {
        match self.stack.pop() {
            Some(state) => {
                self.stack_bytes -= state_bytes(&state);
                self.state = state;
                self.settle();
                true
            }
            None => false,
        }
    }

    pub fn set_fill_style(&mut self, style: FillStyle) {
        self.state.fill_style = style;
    }

    pub fn set_stroke_style(&mut self, style: FillStyle) {
        self.state.stroke_style = style;
    }

    pub fn set_global_alpha(&mut self, alpha: f32) {
        // An alpha outside 0..1, or not finite, is ignored, as in a browser (#940):
        // `NaN` clamped stays NaN and would paint transparent, and 1.5 would jump to full.
        if alpha.is_finite() && (0.0..=1.0).contains(&alpha) {
            self.state.global_alpha = alpha;
        }
    }

    pub fn set_line_width(&mut self, width: f32) {
        // A zero, negative or non-finite width is ignored, as in a browser (#940).
        if width.is_finite() && width > 0.0 {
            self.state.line_width = width;
        }
    }

    pub fn set_line_cap(&mut self, cap: LineCap) {
        self.state.line_cap = cap;
    }

    pub fn set_line_join(&mut self, join: LineJoin) {
        self.state.line_join = join;
    }

    pub fn set_miter_limit(&mut self, limit: f32) {
        if limit.is_finite() && limit > 0.0 {
            self.state.miter_limit = limit;
        }
    }

    /// Sets the line dash pattern. Returns `false` (leaving the previous pattern in force)
    /// when any segment is negative or non-finite, or when the list exceeds [`MAX_LINE_DASH`].
    pub fn set_line_dash(&mut self, segments: &[f64]) -> bool {
        if segments.len() > MAX_LINE_DASH {
            return false;
        }
        if segments.iter().any(|v| !v.is_finite() || *v < 0.0) {
            return false;
        }
        let mut dash = segments.to_vec();
        if dash.len() % 2 == 1 {
            dash.extend_from_within(..);
        }
        self.state.line_dash = dash;
        self.settle();
        true
    }

    pub fn set_line_dash_offset(&mut self, offset: f32) {
        if offset.is_finite() {
            self.state.line_dash_offset = offset;
        }
    }

    pub fn set_shadow_blur(&mut self, blur: f32) {
        if blur.is_finite() && blur >= 0.0 {
            self.state.shadow_blur = blur.min(MAX_SHADOW_BLUR);
        }
    }

    pub fn set_shadow_color(&mut self, color: CssColor) {
        self.state.shadow_color = color;
    }

    pub fn set_shadow_offset_x(&mut self, x: f32) {
        if x.is_finite() {
            self.state.shadow_offset_x = x;
        }
    }

    pub fn set_shadow_offset_y(&mut self, y: f32) {
        if y.is_finite() {
            self.state.shadow_offset_y = y;
        }
    }

    /// True when drawing casts a visible shadow. When false, drawing takes the exact
    /// unshadowed fast path with zero extra allocations.
    #[inline]
    pub fn has_shadow(&self) -> bool {
        self.state.shadow_color.a > 0.0
            && (self.state.shadow_blur > 0.0
                || self.state.shadow_offset_x != 0.0
                || self.state.shadow_offset_y != 0.0)
    }

    /// Intersects the current clip region with the current path using `fill_rule`.
    /// Enforces [`MAX_CLIP_DEPTH`] and [`MAX_CLIP_BYTES`] before allocating any mask.
    pub fn clip(&mut self, fill_rule: FillRule) -> Result<(), String> {
        if self.empty {
            return Ok(());
        }
        self.place_path();
        if self.state.clip_depth >= MAX_CLIP_DEPTH {
            return Err(format!("clip depth limit reached ({MAX_CLIP_DEPTH})"));
        }
        let bytes = (self.width as usize)
            .checked_mul(self.height as usize)
            .ok_or_else(|| "clip mask size overflow".to_string())?;
        if !self.clip_budget.try_reserve(bytes) {
            return Err(format!(
                "clip mask memory limit reached ({} MB per effect)",
                MAX_CLIP_BYTES / (1024 * 1024)
            ));
        }

        let built = match &self.state.clip_mask {
            Some(prev) => {
                let mut next = prev.mask.clone();
                match self.path.clone().finish() {
                    Some(path) if self.can_paint(&path, 0.0) => {
                        next.intersect_path(&path, fill_rule, true, self.device_transform());
                    }
                    _ => {
                        next.data_mut().fill(0);
                    }
                }
                next
            }
            None => {
                let Some(mut next) = Mask::new(self.width, self.height) else {
                    self.clip_budget.release(bytes);
                    return Err("clip mask could not be allocated".to_string());
                };
                if let Some(path) = self.path.clone().finish() {
                    if self.can_paint(&path, 0.0) {
                        next.fill_path(&path, fill_rule, true, self.device_transform());
                    }
                }
                next
            }
        };

        let tracked = Arc::new(TrackedMask {
            mask: built,
            budget: self.clip_budget.clone(),
            bytes,
        });
        self.state.clip_mask = Some(tracked);
        self.state.clip_depth += 1;
        Ok(())
    }

    pub fn set_composite(&mut self, composite: Composite) {
        self.state.composite = composite;
    }

    /// Puts `next` in front of the transform: what is drawn goes through `next` first, so each
    /// call works in the space the calls before it made, as in a browser (#1158). A value that is
    /// no number is ignored.
    fn stack(&mut self, next: Transform) {
        if next.is_finite() {
            self.state.transform = self.state.transform.pre_concat(next);
        }
    }

    pub fn translate(&mut self, x: f32, y: f32) {
        self.stack(Transform::from_translate(x, y));
    }

    pub fn scale(&mut self, x: f32, y: f32) {
        self.stack(Transform::from_scale(x, y));
    }

    pub fn rotate(&mut self, radians: f32) {
        let (sin, cos) = radians.sin_cos();
        self.stack(Transform::from_row(cos, sin, -sin, cos, 0.0, 0.0));
    }

    /// `setTransform(a, b, c, d, e, f)` replaces the matrix outright.
    pub fn set_transform(&mut self, a: f32, b: f32, c: f32, d: f32, e: f32, f: f32) {
        self.state.transform = Transform::from_row(a, b, c, d, e, f);
    }

    pub fn reset_transform(&mut self) {
        self.state.transform = Transform::identity();
    }

    // ------------------------------------------------------------ path

    pub fn begin_path(&mut self) {
        self.path = PathBuilder::new();
        self.path_has_content = false;
        self.circle = None;
        self.settle();
    }

    /// Whether the path takes no more points: it is as long as it may get, or the script has
    /// scaled the canvas to nothing since it began the path.
    fn path_is_full(&mut self) -> bool {
        self.path.len() >= MAX_PATH_SEGMENTS || !self.place_path()
    }

    /// A browser fixes a point where the transform puts it when the script adds it, so moving,
    /// turning or scaling afterward leaves the path where it is. The path here is in user space,
    /// so after such a change its points are written again in the new space. False when the
    /// canvas is scaled to nothing: no point of the path can be written in that space.
    ///
    /// This walks the whole path, so every script call that can reach it checks the deadline first.
    fn place_path(&mut self) -> bool {
        let now = self.state.transform;
        if !self.path_has_content || self.path_space == now {
            self.path_space = now;
            return true;
        }
        let moved = now.invert().map(|back| self.path_space.post_concat(back));
        let Some(moved) = moved.filter(Transform::is_finite) else {
            return false;
        };
        let at = |mut p: Point| {
            moved.map_point(&mut p);
            p
        };
        let mut next = PathBuilder::new();
        match self.path.clone().finish() {
            Some(path) => {
                for segment in path.segments() {
                    match segment {
                        PathSegment::MoveTo(p) => {
                            let p = at(p);
                            next.move_to(p.x, p.y);
                        }
                        PathSegment::LineTo(p) => {
                            let p = at(p);
                            next.line_to(p.x, p.y);
                        }
                        PathSegment::QuadTo(c, p) => {
                            let (c, p) = (at(c), at(p));
                            next.quad_to(c.x, c.y, p.x, p.y);
                        }
                        PathSegment::CubicTo(c1, c2, p) => {
                            let (c1, c2, p) = (at(c1), at(c2), at(p));
                            next.cubic_to(c1.x, c1.y, c2.x, c2.y, p.x, p.y);
                        }
                        PathSegment::Close => next.close(),
                    }
                }
            }
            // A path of one `moveTo` is no path yet, but the next line starts there.
            None => {
                if let Some(p) = self.path.last_point().map(at) {
                    next.move_to(p.x, p.y);
                }
            }
        }
        self.path = next;
        self.path_space = now;
        // The fast stroke of a circle needs it round in the space it is stroked in.
        self.circle = self.circle.filter(|_| moved.is_translate()).map(|(x, y, r)| (x + moved.tx, y + moved.ty, r));
        true
    }

    pub fn close_path(&mut self) {
        if self.path_has_content && !self.path_is_full() {
            self.path.close();
            self.settle();
        }
    }

    pub fn move_to(&mut self, x: f32, y: f32) {
        self.circle = None;
        if self.path_is_full() {
            return;
        }
        self.path.move_to(x, y);
        self.path_has_content = true;
        self.settle();
    }

    pub fn line_to(&mut self, x: f32, y: f32) {
        self.circle = None;
        if self.path_is_full() {
            return;
        }
        // A `lineTo` with no current point starts a new subpath, as in a browser.
        if !self.path_has_content {
            self.path.move_to(x, y);
        } else {
            self.path.line_to(x, y);
        }
        self.path_has_content = true;
        self.settle();
    }

    pub fn quadratic_curve_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.circle = None;
        if self.path_is_full() {
            return;
        }
        if !self.path_has_content {
            self.path.move_to(cx, cy);
        }
        self.path.quad_to(cx, cy, x, y);
        self.path_has_content = true;
        self.settle();
    }

    pub fn bezier_curve_to(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) {
        self.circle = None;
        if self.path_is_full() {
            return;
        }
        if !self.path_has_content {
            self.path.move_to(c1x, c1y);
        }
        self.path.cubic_to(c1x, c1y, c2x, c2y, x, y);
        self.path_has_content = true;
        self.settle();
    }

    /// `arc(x, y, radius, start, end, counterclockwise)`. The path gets the arc's line
    /// segment; a full circle becomes four cubic segments, as a browser does.
    pub fn arc(
        &mut self,
        x: f32,
        y: f32,
        radius: f32,
        start: f32,
        end: f32,
        counterclockwise: bool,
    ) {
        if !radius.is_finite() || radius < 0.0 || self.path_is_full() {
            return;
        }
        let mut sweep = end - start;
        if counterclockwise {
            if sweep > 0.0 {
                sweep -= std::f32::consts::TAU;
            }
        } else if sweep < 0.0 {
            sweep += std::f32::consts::TAU;
        }
        // A full turn (or more) is drawn as a closed circle.
        let full = sweep.abs() >= std::f32::consts::TAU - 1e-6;
        // The path is exactly this circle only when the arc is a full turn on an empty path.
        self.circle = if full && !self.path_has_content {
            Some((x, y, radius))
        } else {
            None
        };

        // The arc starts at its start point: a line joins it to the current point when the
        // path has one (as a browser does), otherwise the path starts there.
        let start_point = Point::from_xy(x + radius * start.cos(), y + radius * start.sin());
        let starts_subpath = !self.path_has_content;
        if starts_subpath {
            self.path.move_to(start_point.x, start_point.y);
        } else {
            self.path.line_to(start_point.x, start_point.y);
        }
        self.path_has_content = true;

        if full {
            // Four quarter arcs as cubics, with the standard 0.5523 kappa factor.
            const K: f32 = 0.552_284_8;
            let mut angle = start;
            let step = sweep.signum() * std::f32::consts::FRAC_PI_2;
            for _ in 0..4 {
                let next = angle + step;
                let (sin_a, cos_a) = (angle.sin(), angle.cos());
                let (sin_b, cos_b) = (next.sin(), next.cos());
                let c1x = x + radius * (cos_a - K * sin_a);
                let c1y = y + radius * (sin_a + K * cos_a);
                let c2x = x + radius * (cos_b + K * sin_b);
                let c2y = y + radius * (sin_b - K * cos_b);
                let ex = x + radius * cos_b;
                let ey = y + radius * sin_b;
                self.path.cubic_to(c1x, c1y, c2x, c2y, ex, ey);
                angle = next;
            }
            // Closing a circle that continues a path would draw a line back to the path's start.
            if starts_subpath {
                self.path.close();
            }
            self.settle();
            return;
        }

        let segments = arc_segment_count(sweep.abs());
        let delta = sweep / segments as f32;
        let (mut sin_prev, mut cos_prev) = (start.sin(), start.cos());
        // One cubic per piece of arc; the control-point factor is the standard
        // arc-to-cubic approximation for a piece of `delta` radians.
        let alpha = (4.0 / 3.0) * (delta / 4.0).tan();
        for i in 1..=segments {
            let angle = start + delta * i as f32;
            let (sin_a, cos_a) = (angle.sin(), angle.cos());
            let c1x = x + radius * (cos_prev - alpha * sin_prev);
            let c1y = y + radius * (sin_prev + alpha * cos_prev);
            let c2x = x + radius * (cos_a + alpha * sin_a);
            let c2y = y + radius * (sin_a - alpha * cos_a);
            let ex = x + radius * cos_a;
            let ey = y + radius * sin_a;
            self.path.cubic_to(c1x, c1y, c2x, c2y, ex, ey);
            sin_prev = sin_a;
            cos_prev = cos_a;
        }
        self.settle();
    }

    /// `ellipse(x, y, radiusX, radiusY, rotation, start, end, counterclockwise)`.
    // The arguments are the Canvas 2D `ellipse` signature, one per parameter.
    #[allow(clippy::too_many_arguments)]
    pub fn ellipse(
        &mut self,
        x: f32,
        y: f32,
        radius_x: f32,
        radius_y: f32,
        rotation: f32,
        start: f32,
        end: f32,
        counterclockwise: bool,
    ) {
        self.circle = None;
        if !radius_x.is_finite() || !radius_y.is_finite() || radius_x < 0.0 || radius_y < 0.0 || self.path_is_full() {
            return;
        }
        // Build the ellipse in a unit space and map it with the transform.
        let (sin_r, cos_r) = (rotation.sin(), rotation.cos());
        let map = |ux: f32, uy: f32| -> (f32, f32) {
            let px = ux * radius_x;
            let py = uy * radius_y;
            (x + px * cos_r - py * sin_r, y + px * sin_r + py * cos_r)
        };
        let mut sweep = end - start;
        if counterclockwise {
            if sweep > 0.0 {
                sweep -= std::f32::consts::TAU;
            }
        } else if sweep < 0.0 {
            sweep += std::f32::consts::TAU;
        }
        let full = sweep.abs() >= std::f32::consts::TAU - 1e-6;
        // A sweep past one full turn is one full turn (#940): unclamped, an 8*PI
        // sweep makes each segment a half-turn-plus and the cubic factor explodes.
        let sweep = sweep.clamp(-std::f32::consts::TAU, std::f32::consts::TAU);
        let segments = if full { 4 } else { arc_segment_count(sweep.abs()) };
        let delta = sweep / segments as f32;
        let starts_subpath = !self.path_has_content;

        for i in 0..segments {
            let a0 = start + delta * i as f32;
            let a1 = start + delta * (i + 1) as f32;
            let (sin_a, cos_a) = (a0.sin(), a0.cos());
            let (sin_b, cos_b) = (a1.sin(), a1.cos());
            // The cubic control-point factor for this arc segment.
            let alpha = (4.0 / 3.0) * (delta / 4.0).tan();
            let p0 = map(cos_a, sin_a);
            let c1 = map(cos_a - alpha * sin_a, sin_a + alpha * cos_a);
            let c2 = map(cos_b + alpha * sin_b, sin_b - alpha * cos_b);
            let p1 = map(cos_b, sin_b);
            if i == 0 {
                // The arc starts at its start point: a straight line joins it to the
                // current point when the path has one (as a browser does, and as
                // `arc` does above), otherwise the path starts there (#940).
                if starts_subpath {
                    self.path.move_to(p0.0, p0.1);
                } else {
                    self.path.line_to(p0.0, p0.1);
                }
            }
            self.path.cubic_to(c1.0, c1.1, c2.0, c2.1, p1.0, p1.1);
        }
        self.path_has_content = true;
        if full && starts_subpath {
            self.path.close();
        }
        self.settle();
    }

    /// Adds a rectangle as a closed subpath.
    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32) {
        self.circle = None;
        if self.path_is_full() {
            return;
        }
        // Each rectangle starts fresh (#940): joining it to the previous subpath
        // would stroke a stray line between two rectangles in one path.
        self.path.move_to(x, y);
        self.path.line_to(x + w, y);
        self.path.line_to(x + w, y + h);
        self.path.line_to(x, y + h);
        self.path.close();
        self.path_has_content = true;
        self.settle();
    }

    // ------------------------------------------------------------ painting

    pub fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32) {
        if self.empty {
            return;
        }
        // A `fillRect` paints its own rectangle and leaves the current path untouched.
        let Some(rect) = normalized_rect(x, y, w, h) else {
            return;
        };
        // A solid fill of whole device pixels is fully covered inside, so it is written pixel
        // by pixel in the browser's arithmetic (this is the full-canvas background every frame).
        if self.state.clip_mask.is_none() && !self.has_shadow() {
            if let FillStyle::Solid(c) = self.state.fill_style {
                if self.state.composite == Composite::SourceOver {
                    if let Some((x0, y0, x1, y1)) = self.device_pixel_rect(&rect) {
                        let src = SolidSource::new(c, self.state.global_alpha);
                        let (width, height) = (self.width as i32, self.height as i32);
                        let pixels = self.pixmap.pixels_mut();
                        for py in y0.max(0)..y1.min(height) {
                            for px in x0.max(0)..x1.min(width) {
                                blend_skia(&mut pixels[(py * width + px) as usize], src, 255);
                            }
                        }
                        return;
                    }
                }
            }
        }
        let Some(rect) = self.trimmed(rect) else {
            return;
        };
        let mut pb = PathBuilder::new();
        pb.push_rect(rect);
        let Some(path) = pb.finish() else {
            return;
        };
        let style = self.state.fill_style.clone();
        self.with_paint(&style, &path, 0.0, |ctx, paint| {
            ctx.paint_fill(&path, paint);
        });
    }

    /// The device pixel rectangle `[x0, x1) x [y0, y1)` a user-space rectangle covers, when
    /// its edges land exactly on whole device pixels under the device transform (no skew).
    fn device_pixel_rect(&self, rect: &tiny_skia::Rect) -> Option<(i32, i32, i32, i32)> {
        let t = self.device_transform();
        if t.kx != 0.0 || t.ky != 0.0 {
            return None;
        }
        let (a, b) = (t.sx * rect.left() + t.tx, t.sx * rect.right() + t.tx);
        let (c, d) = (t.sy * rect.top() + t.ty, t.sy * rect.bottom() + t.ty);
        let whole = |v: f32| {
            let r = v.round();
            ((v - r).abs() < 1e-3).then_some(r as i32)
        };
        Some((
            whole(a.min(b))?,
            whole(c.min(d))?,
            whole(a.max(b))?,
            whole(c.max(d))?,
        ))
    }

    pub fn stroke_rect(&mut self, x: f32, y: f32, w: f32, h: f32) {
        if self.empty {
            return;
        }
        // A stroked rect is four open lines, not a closed path (the corners are not
        // joined), which is why a browser strokes it as a separate path.
        let mut pb = PathBuilder::new();
        pb.move_to(x, y);
        pb.line_to(x + w, y);
        pb.line_to(x + w, y + h);
        pb.line_to(x, y + h);
        pb.line_to(x, y);
        if let Some(path) = pb.finish() {
            let style = self.state.stroke_style.clone();
            let stroke = self.make_stroke();
            let grow = stroke_pad(&stroke);
            self.with_paint(&style, &path, grow, |ctx, paint| {
                ctx.paint_stroke(&path, paint, &stroke);
            });
        }
    }

    pub fn clear_rect(&mut self, x: f32, y: f32, w: f32, h: f32) {
        if self.empty {
            return;
        }
        // `clearRect` clears to transparent black regardless of composite mode or shadow.
        let Some(rect) = normalized_rect(x, y, w, h) else {
            return;
        };
        let Some(rect) = self.trimmed(rect) else {
            return;
        };
        let mut pb = PathBuilder::new();
        pb.push_rect(rect);
        if let Some(path) = pb.finish() {
            let paint = Paint {
                shader: Shader::SolidColor(tiny_skia::Color::TRANSPARENT),
                blend_mode: BlendMode::Source,
                anti_alias: false,
                colorspace: ColorSpace::default(),
                force_hq_pipeline: false,
            };
            if self.can_paint(&path, 0.0) {
                let t = self.device_transform();
                let mask = self.state.clip_mask.as_deref().map(|m| &m.mask);
                self.pixmap.fill_path(&path, &paint, FillRule::Winding, t, mask);
            }
        }
    }

    /// Whether painting `path`, with a line `width` wide around it, stays within [`MAX_REACH`],
    /// [`MAX_PAINT_ROWS`] and [`MAX_EDGE_PAIRS`].
    fn can_paint(&self, path: &tiny_skia::Path, width: f32) -> bool {
        use tiny_skia::PathSegment as S;
        let t = self.device_transform();
        // A miter join reaches at most half the miter limit times the line width out.
        let miter = self.state.miter_limit.max(2.0);
        let grow = if width > 0.0 {
            (miter * 0.5 + 1.0) * width * (t.sx.abs() + t.kx.abs()).max(t.sy.abs() + t.ky.abs())
        } else {
            0.0
        };
        if !grow.is_finite() {
            return false;
        }
        let Some(bounds) = path.bounds().transform(t) else {
            return false;
        };
        if [bounds.left(), bounds.top(), bounds.right(), bounds.bottom()].iter().any(|edge| edge.abs() + grow > MAX_REACH) {
            return false;
        }
        // Few edges cannot make many pairs, whatever rows they are on. A contour's closing line is
        // one more.
        let most = path.len() as u64 * (edges_of(true, width > 0.0) + edges_of(false, width > 0.0));
        let mut crowd = (most * most > MAX_EDGE_PAIRS).then(|| Crowd::new(bounds.top() - t.ty - grow, bounds.bottom() - t.ty + grow));
        let row = |p: Point| t.ky * p.x + t.sy * p.y;
        // Dashing has not happened yet: what it will make is counted from the path's length.
        let mut rows = 0.0f32;
        if width > 0.0 && !self.state.line_dash.is_empty() {
            let dashes = self.dashes(path);
            if dashes > MAX_DASHES {
                return false;
            }
            rows = dashes as f32 * (width * (t.sx.abs() + t.kx.abs()).max(t.sy.abs() + t.ky.abs()) + 1.0);
        }
        let mut count = |curve: bool, ys: &[f32]| {
            let top = ys.iter().copied().fold(f32::INFINITY, f32::min);
            let bottom = ys.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            // The rasterizer leaves level lines out of a fill.
            if width <= 0.0 && top == bottom {
                return;
            }
            if let Some(crowd) = &mut crowd {
                crowd.add(top - grow, bottom + grow, edges_of(curve, width > 0.0));
            }
            // A line has two sides.
            rows += bottom - top + 1.0 + if width > 0.0 { bottom - top + grow } else { 0.0 };
        };
        // The row of the current contour's first point, and of the last point so far.
        let (mut first, mut last) = (0.0f32, 0.0f32);
        for segment in path.segments() {
            match segment {
                S::MoveTo(p) => {
                    // A fill closes every contour, also one the script left open.
                    if width <= 0.0 {
                        count(false, &[last, first]);
                    }
                    (first, last) = (row(p), row(p));
                }
                S::LineTo(p) => {
                    count(false, &[last, row(p)]);
                    last = row(p);
                }
                S::QuadTo(a, p) => {
                    count(true, &[last, row(a), row(p)]);
                    last = row(p);
                }
                S::CubicTo(a, b, p) => {
                    count(true, &[last, row(a), row(b), row(p)]);
                    last = row(p);
                }
                S::Close => {
                    count(false, &[last, first]);
                    last = first;
                }
            }
        }
        if width <= 0.0 {
            count(false, &[last, first]);
        }
        rows <= MAX_PAINT_ROWS && crowd.is_none_or(|crowd| crowd.pairs() <= MAX_EDGE_PAIRS)
    }

    /// How many dashes the dash pattern cuts `path` into, at most: the length of its control
    /// polygon, which is no shorter than the path, over the pattern's length.
    fn dashes(&self, path: &tiny_skia::Path) -> f64 {
        let period: f64 = self.state.line_dash.iter().map(|v| f64::from(*v as f32)).sum();
        if period <= 0.0 {
            return 0.0;
        }
        let far = |a: Point, b: Point| f64::from(b.x - a.x).hypot(f64::from(b.y - a.y));
        let (mut first, mut last, mut length) = (Point::zero(), Point::zero(), 0.0f64);
        for segment in path.segments() {
            match segment {
                PathSegment::MoveTo(p) => (first, last) = (p, p),
                PathSegment::LineTo(p) => {
                    length += far(last, p);
                    last = p;
                }
                PathSegment::QuadTo(a, p) => {
                    length += far(last, a) + far(a, p);
                    last = p;
                }
                PathSegment::CubicTo(a, b, p) => {
                    length += far(last, a) + far(a, b) + far(b, p);
                    last = p;
                }
                PathSegment::Close => {
                    length += far(last, first);
                    last = first;
                }
            }
        }
        length / period * (self.state.line_dash.len() / 2) as f64
    }

    fn make_stroke(&self) -> Stroke {
        let dash = if !self.state.line_dash.is_empty() {
            let dash = self.state.line_dash.iter().map(|v| *v as f32).collect();
            StrokeDash::new(dash, self.state.line_dash_offset)
        } else {
            None
        };
        Stroke {
            width: if self.state.line_width <= 0.0 { 0.0 } else { self.state.line_width },
            miter_limit: self.state.miter_limit,
            line_cap: self.state.line_cap,
            line_join: self.state.line_join,
            dash,
        }
    }

    fn paint_fill(&mut self, path: &tiny_skia::Path, paint: &Paint<'_>) {
        if !self.can_paint(path, 0.0) {
            return;
        }
        let t = self.device_transform();
        if self.has_shadow() {
            if let Some(bounds) = path.bounds().transform(t) {
                self.draw_shadow_for_region(bounds, |scratch, st| {
                    scratch.fill_path(path, paint, FillRule::Winding, st, None);
                });
            }
        }
        let mask = self.state.clip_mask.as_deref().map(|m| &m.mask);
        self.pixmap.fill_path(path, paint, FillRule::Winding, t, mask);
    }

    fn paint_stroke(&mut self, path: &tiny_skia::Path, paint: &Paint<'_>, stroke: &Stroke) {
        if !self.state.line_dash.is_empty() && self.dashes(path) > MAX_DASHES {
            self.refused = Some(format!("a dashed line of more than {MAX_DASHES} dashes is not drawn"));
        }
        if !self.can_paint(path, stroke.width) {
            return;
        }
        let t = self.device_transform();
        if self.has_shadow() {
            if let Some(bounds) = path.bounds().transform(t) {
                let scale = (t.sx.abs() + t.kx.abs()).max(t.sy.abs() + t.ky.abs());
                let grow = (stroke.miter_limit.max(2.0) * 0.5 + 1.0) * stroke.width.max(1.0) * scale;
                if let Some(expanded) = tiny_skia::Rect::from_ltrb(
                    bounds.left() - grow,
                    bounds.top() - grow,
                    bounds.right() + grow,
                    bounds.bottom() + grow,
                ) {
                    self.draw_shadow_for_region(expanded, |scratch, st| {
                        scratch.stroke_path(path, paint, stroke, st, None);
                    });
                }
            }
        }
        let mask = self.state.clip_mask.as_deref().map(|m| &m.mask);
        self.pixmap.stroke_path(path, paint, stroke, t, mask);
    }

    /// Where the shadow of `bounds` (device coords) is rendered, or `None` when it has none.
    fn shadow_region(&self, bounds: tiny_skia::Rect) -> Option<ShadowRegion> {
        let scale_x = self.scale_x();
        let scale_y = self.scale_y();
        let scale_avg = ((scale_x + scale_y) * 0.5).max(0.0);
        let blur_px = (self.state.shadow_blur * scale_avg).max(0.0);
        let radius = if blur_px > 0.0 {
            (blur_px * 0.55).round().max(1.0) as usize
        } else {
            0
        };
        let pad = radius.saturating_mul(2).saturating_add(if radius > 0 { 2 } else { 0 });
        let ox = self.state.shadow_offset_x * scale_x;
        let oy = self.state.shadow_offset_y * scale_y;
        if !(in_reach(ox) && in_reach(oy)) {
            return None;
        }
        let ox_i = ox.round() as i32;
        let oy_i = oy.round() as i32;
        let pad_i = pad as i32;

        let min_x = (bounds.left().floor() as i32).saturating_sub(pad_i).max((-ox_i).saturating_sub(pad_i));
        let min_y = (bounds.top().floor() as i32).saturating_sub(pad_i).max((-oy_i).saturating_sub(pad_i));
        let max_x = (bounds.right().ceil() as i32).saturating_add(pad_i).min((self.width as i32).saturating_sub(ox_i).saturating_add(pad_i));
        let max_y = (bounds.bottom().ceil() as i32).saturating_add(pad_i).min((self.height as i32).saturating_sub(oy_i).saturating_add(pad_i));
        if min_x >= max_x || min_y >= max_y {
            return None;
        }
        let bw = (max_x - min_x) as usize;
        let bh = (max_y - min_y) as usize;
        if bw.checked_mul(bh).is_none_or(|p| p == 0 || p > MAX_SHADOW_PIXELS) {
            return None;
        }
        Some(ShadowRegion { min_x, min_y, width: bw, height: bh, radius, ox: ox_i, oy: oy_i })
    }

    /// Renders a cropped shadow alpha mask for `bounds` (device coords), applies a
    /// separable 2-pass box blur when `shadow_blur > 0`, tints with `shadow_color`,
    /// and composites onto `self.pixmap` shifted by the logical shadow offsets.
    fn draw_shadow_for_region(
        &mut self,
        bounds: tiny_skia::Rect,
        draw_fn: impl FnOnce(&mut Pixmap, Transform),
    ) {
        let Some(ShadowRegion { min_x, min_y, width: bw, height: bh, radius, ox: ox_i, oy: oy_i }) =
            self.shadow_region(bounds)
        else {
            return;
        };
        let Some(mut scratch) = Pixmap::new(bw as u32, bh as u32) else {
            return;
        };
        let st = self.device_transform().post_translate(-(min_x as f32), -(min_y as f32));
        draw_fn(&mut scratch, st);

        let mut alpha: Vec<u8> = scratch.pixels().iter().map(|p| p.alpha()).collect();
        if alpha.iter().all(|&a| a == 0) {
            return;
        }
        if radius > 0 {
            let mut tmp = vec![0u8; bw * bh];
            box_blur_h(&alpha, &mut tmp, bw, bh, radius);
            box_blur_v(&tmp, &mut alpha, bw, bh, radius);
            box_blur_h(&alpha, &mut tmp, bw, bh, radius);
            box_blur_v(&tmp, &mut alpha, bw, bh, radius);
        }

        let sc = self.state.shadow_color;
        let pixels = scratch.pixels_mut();
        for (dst, &a_byte) in pixels.iter_mut().zip(&alpha) {
            let a = (a_byte as f32 / 255.0 * sc.a).clamp(0.0, 1.0);
            let a8 = (a * 255.0).round() as u8;
            if a8 == 0 {
                *dst = PremultipliedColorU8::TRANSPARENT;
            } else {
                let r = (sc.r * a * 255.0).round().clamp(0.0, a8 as f32) as u8;
                let g = (sc.g * a * 255.0).round().clamp(0.0, a8 as f32) as u8;
                let b = (sc.b * a * 255.0).round().clamp(0.0, a8 as f32) as u8;
                *dst = PremultipliedColorU8::from_rgba(r, g, b, a8)
                    .unwrap_or(PremultipliedColorU8::TRANSPARENT);
            }
        }

        let paint = PixmapPaint {
            opacity: 1.0,
            blend_mode: self.state.composite.to_blend(),
            quality: FilterQuality::Nearest,
        };
        let mask = self.state.clip_mask.as_deref().map(|m| &m.mask);
        self.pixmap.draw_pixmap(
            min_x + ox_i,
            min_y + oy_i,
            scratch.as_ref(),
            &paint,
            Transform::identity(),
            mask,
        );
    }

    /// The part of a rectangle within [`MAX_REACH`], so that a rectangle made huge to cover the
    /// whole canvas still does. One that is turned or skewed is left as it is.
    fn trimmed(&self, rect: tiny_skia::Rect) -> Option<tiny_skia::Rect> {
        let t = self.device_transform();
        if t.kx != 0.0 || t.ky != 0.0 || t.sx == 0.0 || t.sy == 0.0 {
            return Some(rect);
        }
        let reach = MAX_REACH / 2.0;
        let side = |lo: f32, hi: f32, scale: f32, move_by: f32| {
            let (a, b) = ((-reach - move_by) / scale, (reach - move_by) / scale);
            (lo.max(a.min(b)), hi.min(a.max(b)))
        };
        let (left, right) = side(rect.left(), rect.right(), t.sx, t.tx);
        let (top, bottom) = side(rect.top(), rect.bottom(), t.sy, t.ty);
        tiny_skia::Rect::from_ltrb(left, top, right, bottom)
    }

    /// Fills the current path.
    pub fn fill(&mut self) {
        if !self.place_path() {
            return;
        }
        if self.empty {
            return;
        }
        // The builder is cloned so the path survives, as a browser's path does.
        let Some(path) = self.path.clone().finish() else {
            return;
        };
        let style = self.state.fill_style.clone();
        self.with_paint(&style, &path, 0.0, |ctx, paint| {
            ctx.paint_fill(&path, paint);
        });
    }

    /// Strokes the current path.
    pub fn stroke(&mut self) {
        if !self.place_path() {
            return;
        }
        if self.empty {
            return;
        }
        if let Some((cx, cy, r)) = self.circle {
            if self.stroke_circle_fast(cx, cy, r) {
                return;
            }
        }
        let Some(path) = self.path.clone().finish() else {
            return;
        };
        let style = self.state.stroke_style.clone();
        let stroke = self.make_stroke();
        let grow = stroke_pad(&stroke);
        self.with_paint(&style, &path, grow, |ctx, paint| {
            ctx.paint_stroke(&path, paint, &stroke);
        });
    }

    /// Captures the cropped source region for `drawImage`, handling negative, zero,
    /// non-finite, and out-of-bounds rectangles without panicking or double-locking.
    #[allow(clippy::too_many_arguments)]
    pub fn snapshot_for_draw(
        &self,
        sx: f32,
        sy: f32,
        sw: f32,
        sh: f32,
        dx: f32,
        dy: f32,
        dw: f32,
        dh: f32,
    ) -> Option<DrawSnapshot> {
        if self.empty {
            return None;
        }
        if !sx.is_finite()
            || !sy.is_finite()
            || !sw.is_finite()
            || !sh.is_finite()
            || !dx.is_finite()
            || !dy.is_finite()
            || !dw.is_finite()
            || !dh.is_finite()
            || sw == 0.0
            || sh == 0.0
            || dw == 0.0
            || dh == 0.0
        {
            return None;
        }
        if [sx, sy, sw, sh, dx, dy, dw, dh].iter().any(|v| v.abs() > MAX_REACH) {
            return None;
        }
        let (mut sx, mut sw, mut dx, mut dw) = if sw < 0.0 {
            (sx + sw, -sw, dx + dw, -dw)
        } else {
            (sx, sw, dx, dw)
        };
        let (mut sy, mut sh, mut dy, mut dh) = if sh < 0.0 {
            (sy + sh, -sh, dy + dh, -dh)
        } else {
            (sy, sh, dy, dh)
        };
        let src_logical_w = self.logical_width as f32;
        let src_logical_h = self.logical_height as f32;
        let scale_x = dw / sw;
        let scale_y = dh / sh;
        if sx < 0.0 {
            let cut = -sx;
            sx = 0.0;
            sw -= cut;
            dx += cut * scale_x;
            dw -= cut * scale_x;
        }
        if sy < 0.0 {
            let cut = -sy;
            sy = 0.0;
            sh -= cut;
            dy += cut * scale_y;
            dh -= cut * scale_y;
        }
        if sx + sw > src_logical_w {
            let cut = (sx + sw) - src_logical_w;
            sw -= cut;
            dw -= cut * scale_x;
        }
        if sy + sh > src_logical_h {
            let cut = (sy + sh) - src_logical_h;
            sh -= cut;
            dh -= cut * scale_y;
        }
        if sw <= 0.0 || sh <= 0.0 || dw == 0.0 || dh == 0.0 {
            return None;
        }
        let src_sx = self.scale_x();
        let src_sy = self.scale_y();
        let px0 = (sx * src_sx).floor().clamp(0.0, self.width as f32) as i32;
        let py0 = (sy * src_sy).floor().clamp(0.0, self.height as f32) as i32;
        let px1 = ((sx + sw) * src_sx).ceil().clamp(0.0, self.width as f32) as i32;
        let py1 = ((sy + sh) * src_sy).ceil().clamp(0.0, self.height as f32) as i32;
        if px0 >= px1 || py0 >= py1 {
            return None;
        }
        let rect = IntRect::from_ltrb(px0, py0, px1, py1)?;
        let pixmap = self.pixmap.clone_rect(rect)?;
        let tx = dx + (px0 as f32 / src_sx - sx) * scale_x;
        let ty = dy + (py0 as f32 / src_sy - sy) * scale_y;
        let out_sx = scale_x / src_sx;
        let out_sy = scale_y / src_sy;
        if !tx.is_finite() || !ty.is_finite() || !out_sx.is_finite() || !out_sy.is_finite() {
            return None;
        }
        Some(DrawSnapshot { pixmap, tx, ty, sx: out_sx, sy: out_sy })
    }

    /// Paints a [`DrawSnapshot`] onto this canvas, respecting transforms, alpha, composite, and clip.
    pub fn paint_snapshot(&mut self, snap: DrawSnapshot) {
        if self.empty {
            return;
        }
        let local = Transform::from_row(snap.sx, 0.0, 0.0, snap.sy, snap.tx, snap.ty);
        let transform = self.device_transform().pre_concat(local);
        if ![
            transform.sx,
            transform.kx,
            transform.ky,
            transform.sy,
            transform.tx,
            transform.ty,
        ]
        .iter()
        .all(|v| v.is_finite())
        {
            return;
        }
        let (w, h) = (snap.pixmap.width() as f32, snap.pixmap.height() as f32);
        let corners = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)].map(|(x, y)| {
            let mut p = Point::from_xy(x, y);
            transform.map_point(&mut p);
            p
        });
        if !corners.iter().all(|p| in_reach(p.x) && in_reach(p.y)) {
            return;
        }
        let paint = PixmapPaint {
            opacity: self.state.global_alpha.clamp(0.0, 1.0),
            blend_mode: self.state.composite.to_blend(),
            quality: FilterQuality::Nearest,
        };
        if self.has_shadow() {
            let left = corners.iter().map(|p| p.x).fold(f32::INFINITY, f32::min);
            let top = corners.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
            let right = corners.iter().map(|p| p.x).fold(f32::NEG_INFINITY, f32::max);
            let bottom = corners.iter().map(|p| p.y).fold(f32::NEG_INFINITY, f32::max);
            if let Some(bounds) = tiny_skia::Rect::from_ltrb(left, top, right, bottom) {
                let shadow_paint = PixmapPaint {
                    opacity: paint.opacity,
                    blend_mode: BlendMode::SourceOver,
                    quality: FilterQuality::Nearest,
                };
                let src_ref = snap.pixmap.as_ref();
                self.draw_shadow_for_region(bounds, |scratch, st| {
                    let t = st.pre_concat(local);
                    scratch.draw_pixmap(0, 0, src_ref, &shadow_paint, t, None);
                });
            }
        }
        let mask = self.state.clip_mask.as_deref().map(|m| &m.mask);
        self.pixmap.draw_pixmap(0, 0, snap.pixmap.as_ref(), &paint, transform, mask);
    }

    /// Strokes the current full circle as an anti-aliased annulus, without tiny-skia's
    /// stroker. Returns `false`, painting nothing, when the stroke needs the general path:
    /// the fast path is off, the composite is not source-over, a clip mask or dash pattern
    /// is active, the style is a gradient, the device transform is not a uniform scale plus
    /// translation, or the width or radius is zero.
    fn stroke_circle_fast(&mut self, cx: f32, cy: f32, r: f32) -> bool {
        if !self.fast_annulus
            || self.state.clip_mask.is_some()
            || self.has_shadow()
            || !self.state.line_dash.is_empty()
            || self.state.composite != Composite::SourceOver
            || self.state.line_width.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater)
            || r.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater)
            || !r.is_finite()
        {
            return false;
        }
        let t = self.device_transform();
        if t.kx != 0.0 || t.ky != 0.0 || t.sx != t.sy || t.sx.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
            return false;
        }
        // A circle whose radius is under half the line width is stroked with a hole in the
        // middle. The browser draws that hole (its stroker and tiny-skia's agree), so such
        // circles take the general stroker rather than the annulus.
        if r * t.sx < self.state.line_width * t.sx * 0.5 {
            return false;
        }
        let FillStyle::Solid(c) = &self.state.stroke_style else {
            return false;
        };
        let c = *c;
        self.fast_strokes += 1;
        let src = SolidSource::new(c, self.state.global_alpha);
        // With a uniform scale the centre maps by the translation part, the radius and the
        // width by the scale.
        let scale = t.sx;
        let half = self.state.line_width * scale * 0.5;
        paint_annulus(
            &mut self.pixmap,
            cx * scale + t.tx,
            cy * scale + t.ty,
            (r * scale - half).max(0.0),
            r * scale + half,
            src,
        );
        true
    }

    /// Builds the `tiny-skia` paint for a style, honouring `globalAlpha`.
    fn make_paint(&self, style: &FillStyle) -> Paint<'static> {
        let alpha = self.state.global_alpha;
        let shader = match style {
            FillStyle::Solid(c) => Shader::SolidColor(to_skia_color(*c, alpha)),
            FillStyle::Linear(spec) => {
                let stops = gradient_stops(&spec.stops, alpha);
                match LinearGradient::new(
                    Point::from_xy(spec.x0, spec.y0),
                    Point::from_xy(spec.x1, spec.y1),
                    stops,
                    SpreadMode::Pad,
                    Transform::identity(),
                ) {
                    Some(s) => s,
                    None => Shader::SolidColor(tiny_skia::Color::TRANSPARENT),
                }
            }
            // Two equal circles paint nothing, as in a browser.
            FillStyle::Radial(spec) if spec.x0 == spec.x1 && spec.y0 == spec.y1 && spec.r0 == spec.r1 => {
                Shader::SolidColor(tiny_skia::Color::TRANSPARENT)
            }
            FillStyle::Radial(spec) => {
                let stops = gradient_stops(&spec.stops, alpha);
                match RadialGradient::new(
                    Point::from_xy(spec.x0, spec.y0),
                    // The inner radius: inside r0 the first stop's colour is solid (#940).
                    spec.r0.max(0.0),
                    Point::from_xy(spec.x1, spec.y1),
                    spec.r1,
                    stops,
                    SpreadMode::Pad,
                    Transform::identity(),
                ) {
                    Some(s) => s,
                    None => Shader::SolidColor(tiny_skia::Color::TRANSPARENT),
                }
            }
            // Conic gradients are rendered via `with_paint`, which keeps their backing pixmap alive.
            FillStyle::Conic(_) => Shader::SolidColor(tiny_skia::Color::TRANSPARENT),
        };
        Paint {
            shader,
            blend_mode: self.state.composite.to_blend(),
            anti_alias: true,
            colorspace: ColorSpace::default(),
            force_hq_pipeline: false,
        }
    }

    fn with_paint(
        &mut self,
        style: &FillStyle,
        path: &tiny_skia::Path,
        extra_grow: f32,
        draw: impl FnOnce(&mut Self, &Paint<'_>),
    ) {
        if let FillStyle::Conic(spec) = style {
            if let Some((pixmap, pattern_tx)) = self.conic_gradient_pixmap(spec, path, extra_grow) {
                let paint = Paint {
                    shader: Pattern::new(
                        pixmap.as_ref(),
                        SpreadMode::Pad,
                        FilterQuality::Nearest,
                        1.0,
                        pattern_tx,
                    ),
                    blend_mode: self.state.composite.to_blend(),
                    anti_alias: true,
                    colorspace: ColorSpace::default(),
                    force_hq_pipeline: false,
                };
                return draw(self, &paint);
            }
            // A refused paint leaves the pixels alone, whatever the composite in force.
            if self.refused.is_some() {
                return;
            }
            let paint = Paint {
                shader: Shader::SolidColor(tiny_skia::Color::TRANSPARENT),
                blend_mode: self.state.composite.to_blend(),
                anti_alias: true,
                colorspace: ColorSpace::default(),
                force_hq_pipeline: false,
            };
            return draw(self, &paint);
        }
        let stops = match style {
            FillStyle::Linear(spec) => spec.stops.len(),
            FillStyle::Radial(spec) => spec.stops.len(),
            _ => 0,
        } as u64;
        if stops > FREE_STOPS {
            let pixels = self.paint_area(path, extra_grow).map_or(0, |(x0, y0, x1, y1)| u64::from(x1 - x0) * u64::from(y1 - y0));
            // A shadow paints the shape a second time, also where the shape itself is off the canvas.
            let pixels = pixels + self.shadow_pixels(path, extra_grow);
            if pixels.saturating_mul(stops) > MAX_STOP_PIXELS {
                self.refused = Some(format!(
                    "a gradient of {stops} color stops over {pixels} pixels is not painted: use fewer stops"
                ));
                return;
            }
        }
        let paint = self.make_paint(style);
        draw(self, &paint)
    }

    /// The device pixels a paint of `path` can touch, as `(x0, y0, x1, y1)`, or `None` for none.
    fn paint_area(&self, path: &tiny_skia::Path, extra_grow: f32) -> Option<(u32, u32, u32, u32)> {
        let t = self.device_transform();
        let bounds = path.bounds().transform(t)?;
        let scale = (t.sx.abs() + t.kx.abs()).max(t.sy.abs() + t.ky.abs());
        let grow = (extra_grow * scale + 1.0).max(1.0);
        let x0 = (bounds.left() - grow).floor().max(0.0) as u32;
        let y0 = (bounds.top() - grow).floor().max(0.0) as u32;
        let x1 = (bounds.right() + grow).ceil().min(self.width as f32).max(0.0) as u32;
        let y1 = (bounds.bottom() + grow).ceil().min(self.height as f32).max(0.0) as u32;
        (x0 < x1 && y0 < y1).then_some((x0, y0, x1, y1))
    }

    /// The pixels the shadow of a paint of `path` is rendered over.
    fn shadow_pixels(&self, path: &tiny_skia::Path, extra_grow: f32) -> u64 {
        if !self.has_shadow() {
            return 0;
        }
        let t = self.device_transform();
        let grow = extra_grow * (t.sx.abs() + t.kx.abs()).max(t.sy.abs() + t.ky.abs());
        path.bounds()
            .transform(t)
            .and_then(|b| tiny_skia::Rect::from_ltrb(b.left() - grow, b.top() - grow, b.right() + grow, b.bottom() + grow))
            .and_then(|b| self.shadow_region(b))
            .map_or(0, |r| r.width as u64 * r.height as u64)
    }

    fn conic_gradient_pixmap(
        &mut self,
        spec: &ConicGradientSpec,
        path: &tiny_skia::Path,
        extra_grow: f32,
    ) -> Option<(Pixmap, Transform)> {
        if !spec.start_angle.is_finite() || !spec.x.is_finite() || !spec.y.is_finite() {
            return None;
        }
        let stops = sorted_gradient_stops(&spec.stops);
        if stops.is_empty() {
            return None;
        }
        let t = self.device_transform();
        let inv = t.invert()?;
        if ![inv.sx, inv.kx, inv.ky, inv.sy, inv.tx, inv.ty]
            .iter()
            .all(|v| v.is_finite())
        {
            return None;
        }
        let (x0, y0, x1, y1) = self.paint_area(path, extra_grow)?;
        let bw = x1 - x0;
        let bh = y1 - y0;
        if (bw as u64).checked_mul(bh as u64)? > MAX_CONIC_PIXELS {
            self.refused = Some(format!(
                "a conic gradient over more than {MAX_CONIC_PIXELS} pixels is not painted"
            ));
            return None;
        }
        let mut pixmap = Pixmap::new(bw, bh)?;
        let alpha = self.state.global_alpha.clamp(0.0, 1.0);
        let cx = spec.x as f64;
        let cy = spec.y as f64;
        let start = spec.start_angle;
        let tau = std::f64::consts::TAU;
        let pixels = pixmap.pixels_mut();
        for ly in 0..bh {
            let dy_dev = y0 as f32 + ly as f32 + 0.5;
            for lx in 0..bw {
                let dx_dev = x0 as f32 + lx as f32 + 0.5;
                let mut pt = Point::from_xy(dx_dev, dy_dev);
                inv.map_point(&mut pt);
                let dx = pt.x as f64 - cx;
                let dy = pt.y as f64 - cy;
                let mut rel = (dy.atan2(dx) - start).rem_euclid(tau);
                if rel >= tau {
                    rel = 0.0;
                }
                let pos = (rel / tau) as f32;
                let c = sample_stops(&stops, pos);
                let a = (c.a * alpha).clamp(0.0, 1.0);
                let r = (c.r * a * 255.0).round().clamp(0.0, 255.0) as u8;
                let g = (c.g * a * 255.0).round().clamp(0.0, 255.0) as u8;
                let b = (c.b * a * 255.0).round().clamp(0.0, 255.0) as u8;
                let ab = (a * 255.0).round().clamp(0.0, 255.0) as u8;
                if let Some(px) = PremultipliedColorU8::from_rgba(r, g, b, ab) {
                    pixels[(ly * bw + lx) as usize] = px;
                }
            }
        }
        let pattern_tx = inv.pre_concat(Transform::from_translate(x0 as f32, y0 as f32));
        Some((pixmap, pattern_tx))
    }

    // ------------------------------------------------------------ image data

    /// `getImageData(x, y, w, h)` in the script's (logical) pixels: RGBA bytes, straight
    /// (not premultiplied) alpha, row-major. Each logical pixel reads the device pixel
    /// under its centre, so the call works at any render scale.
    pub fn get_image_data(&self, x: i32, y: i32, w: u32, h: u32) -> Vec<u8> {
        let mut out = vec![0u8; (w as usize) * (h as usize) * 4];
        if self.empty {
            return out;
        }
        let pixels = self.pixmap.pixels();
        let (sx, sy) = (self.scale_x(), self.scale_y());
        // An image without a column has no byte to read, however many rows it is asked to have.
        for row in 0..if w == 0 { 0 } else { h } {
            let dy = ((y as f32 + row as f32 + 0.5) * sy).floor() as i32;
            if dy < 0 || dy >= self.height as i32 {
                continue;
            }
            for col in 0..w {
                let dx = ((x as f32 + col as f32 + 0.5) * sx).floor() as i32;
                if dx < 0 || dx >= self.width as i32 {
                    continue;
                }
                let src = &pixels[(dy as u32 * self.width + dx as u32) as usize];
                // `src` is premultiplied; demultiply to get straight alpha.
                let c = src.demultiply();
                let dst = &mut out[((row * w + col) as usize) * 4..][..4];
                dst[0] = c.red();
                dst[1] = c.green();
                dst[2] = c.blue();
                dst[3] = c.alpha();
            }
        }
        out
    }

    /// `putImageData(data, x, y)` in the script's (logical) pixels: replaces the pixels
    /// outright (no blending). Each image pixel fills every device pixel its logical pixel
    /// covers, so a canvas rendered at 2x or 4x is filled whole, not dotted. The image's own
    /// width is needed to know the stride, so the caller supplies it.
    pub fn put_image_data_with_width(&mut self, data: &[u8], x: i32, y: i32, img_width: u32) {
        if self.empty {
            return;
        }
        let img_width = img_width.max(1);
        let img_height = (data.len() / 4) as u32 / img_width;
        let (sx, sy) = (self.scale_x(), self.scale_y());
        let (dev_w, dev_h) = (self.width as i32, self.height as i32);
        let width = self.width;
        let pixels = self.pixmap.pixels_mut();
        // The device span of logical pixel `i` is [floor(i * s), floor((i + 1) * s)), at least one.
        let span = |i: i32, s: f32| -> (i32, i32) {
            let lo = (i as f32 * s).floor() as i32;
            let hi = ((i.saturating_add(1) as f32 * s).floor() as i32).max(lo.saturating_add(1));
            (lo, hi)
        };
        for row in 0..img_height {
            let (y0, y1) = span(y.saturating_add(row as i32), sy);
            let (y0, y1) = (y0.max(0), y1.min(dev_h));
            if y0 >= y1 {
                continue;
            }
            for col in 0..img_width {
                let (x0, x1) = span(x.saturating_add(col as i32), sx);
                let (x0, x1) = (x0.max(0), x1.min(dev_w));
                if x0 >= x1 {
                    continue;
                }
                let si = ((row * img_width + col) as usize) * 4;
                if si + 3 >= data.len() {
                    continue;
                }
                // The image is straight alpha; the pixmap stores premultiplied values.
                let a = data[si + 3];
                let Some(value) = tiny_skia::PremultipliedColorU8::from_rgba(
                    premultiply(data[si], a),
                    premultiply(data[si + 1], a),
                    premultiply(data[si + 2], a),
                    a,
                ) else {
                    continue;
                };
                for dy in y0..y1 {
                    let base = (dy as u32 * width) as usize;
                    for dx in x0..x1 {
                        pixels[base + dx as usize] = value;
                    }
                }
            }
        }
    }
}

/// One horizontal running-sum box blur pass over an alpha plane.
fn box_blur_h(src: &[u8], dst: &mut [u8], w: usize, h: usize, radius: usize) {
    let win = (radius * 2 + 1) as u32;
    let w_i = w as isize;
    let r_i = radius as isize;
    for y in 0..h {
        let row = y * w;
        let mut sum = 0u32;
        for dx in -r_i..=r_i {
            let x = dx.clamp(0, w_i - 1) as usize;
            sum += src[row + x] as u32;
        }
        dst[row] = ((sum + win / 2) / win) as u8;
        for x in 1..w {
            let add_x = (x as isize + r_i).min(w_i - 1) as usize;
            let rem_x = (x as isize - r_i - 1).max(0) as usize;
            sum += src[row + add_x] as u32;
            sum -= src[row + rem_x] as u32;
            dst[row + x] = ((sum + win / 2) / win) as u8;
        }
    }
}

/// One vertical running-sum box blur pass over an alpha plane.
fn box_blur_v(src: &[u8], dst: &mut [u8], w: usize, h: usize, radius: usize) {
    let win = (radius * 2 + 1) as u32;
    let h_i = h as isize;
    let r_i = radius as isize;
    for x in 0..w {
        let mut sum = 0u32;
        for dy in -r_i..=r_i {
            let y = dy.clamp(0, h_i - 1) as usize;
            sum += src[y * w + x] as u32;
        }
        dst[x] = ((sum + win / 2) / win) as u8;
        for y in 1..h {
            let add_y = (y as isize + r_i).min(h_i - 1) as usize;
            let rem_y = (y as isize - r_i - 1).max(0) as usize;
            sum += src[add_y * w + x] as u32;
            sum -= src[rem_y * w + x] as u32;
            dst[y * w + x] = ((sum + win / 2) / win) as u8;
        }
    }
}

/// Nearest-neighbor resample of a clip mask to a new device size.
fn resample_mask(old: &Mask, new_w: u32, new_h: u32) -> Option<Mask> {
    let mut next = Mask::new(new_w, new_h)?;
    let (old_w, old_h) = (old.width() as usize, old.height() as usize);
    let (nw, nh) = (new_w as usize, new_h as usize);
    let src = old.data();
    let dst = next.data_mut();
    for y in 0..nh {
        let sy = (y * old_h / nh).min(old_h - 1);
        for x in 0..nw {
            let sx = (x * old_w / nw).min(old_w - 1);
            dst[y * nw + x] = src[sy * old_w + sx];
        }
    }
    Some(next)
}

/// How far the band's coverage can reach past an edge: half a pixel diagonal.
const EDGE_MARGIN: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// Source-over paint of an anti-aliased annulus into a premultiplied pixmap.
///
/// Coverage is the band's overlap with each pixel, approximated as a linear ramp one pixel
/// wide at each edge: 1 inside the band, 0 outside. Pixels whose centres sit at least half
/// a pixel inside both edges are full coverage, and that test uses squared distances, so
/// only edge pixels take a square root. Each row visits only the columns the band can
/// touch, and skips the hole the band surrounds.
fn paint_annulus(
    pixmap: &mut Pixmap,
    cx: f32,
    cy: f32,
    inner: f32,
    outer: f32,
    src: SolidSource,
) {
    let width = pixmap.width() as i32;
    let height = pixmap.height() as i32;
    let pixels = pixmap.pixels_mut();

    // Pixel centres within half a pixel of an edge can still have coverage.
    let r_out = outer + EDGE_MARGIN;
    let r_in = inner - EDGE_MARGIN;
    let hole = r_in > 0.0;
    let ro2 = r_out * r_out;
    let ri2 = r_in * r_in;

    let y0 = ((cy - r_out).floor() as i32).max(0);
    let y1 = ((cy + r_out).ceil() as i32).min(height - 1);
    for py in y0..=y1 {
        let dy = py as f32 + 0.5 - cy;
        let dy2 = dy * dy;
        if dy2 >= ro2 {
            continue;
        }
        let xo = (ro2 - dy2).sqrt();
        // The spans of this row that the band can touch: the whole outer span, or the two
        // sides of the hole when the row crosses it.
        let mut spans = [(0.0f32, 0.0f32); 2];
        let mut count = 1;
        spans[0] = (cx - xo, cx + xo);
        if hole && dy2 < ri2 {
            let xi = (ri2 - dy2).sqrt();
            spans[0] = (cx - xo, cx - xi);
            spans[1] = (cx + xi, cx + xo);
            count = 2;
        }
        // The margins of the two spans can overlap when the hole is narrow; a pixel is
        // visited once, so each span starts after the columns already visited.
        let mut next_free = 0i32;
        for &(lo, hi) in &spans[..count] {
            let x0 = (((lo - 1.0).floor() as i32).max(0)).max(next_free);
            let x1 = ((hi + 1.0).ceil() as i32).min(width - 1);
            next_free = x1 + 1;
            for px in x0..=x1 {
                let dx = px as f32 + 0.5 - cx;
                let d2 = dx * dx + dy2;
                if d2 >= ro2 || (hole && d2 <= ri2) {
                    continue;
                }
                let coverage = pixel_band_coverage(px as f32, py as f32, cx, cy, inner, outer);
                let cov8 = (coverage * 255.0).round().clamp(0.0, 255.0) as u8;
                if cov8 == 0 {
                    continue;
                }
                blend_skia(&mut pixels[(py * width + px) as usize], src, cov8);
            }
        }
    }
}

/// Slices per edge pixel for the coverage integral.
const COVERAGE_SLICES: usize = 8;

/// The exact area of the pixel `[x0, x0+1] x [y0, y0+1]` covered by the annulus of radii
/// `[inner, outer]` centred on `(cx, cy)`, as a fraction in 0..1.
///
/// A pixel whose nearest corner is outside the band, or whose farthest corner is inside the
/// hole, is decided with squared distances. Any other pixel is integrated over x in
/// `COVERAGE_SLICES` slices: within a slice the band is two y-intervals, measured exactly.
fn pixel_band_coverage(x0: f32, y0: f32, cx: f32, cy: f32, inner: f32, outer: f32) -> f32 {
    let x1 = x0 + 1.0;
    let y1 = y0 + 1.0;
    let ro2 = outer * outer;
    let ri2 = inner * inner;
    let nx = cx.clamp(x0, x1);
    let ny = cy.clamp(y0, y1);
    let near2 = (nx - cx) * (nx - cx) + (ny - cy) * (ny - cy);
    let fx = if cx >= (x0 + x1) * 0.5 { x0 } else { x1 };
    let fy = if cy >= (y0 + y1) * 0.5 { y0 } else { y1 };
    let far2 = (fx - cx) * (fx - cx) + (fy - cy) * (fy - cy);
    if near2 >= ro2 || far2 <= ri2 {
        return 0.0;
    }
    if far2 <= ro2 && near2 >= ri2 {
        return 1.0;
    }
    let mut total = 0.0;
    for k in 0..COVERAGE_SLICES {
        let x = x0 + (k as f32 + 0.5) / COVERAGE_SLICES as f32;
        let u = (x - cx) * (x - cx);
        if u >= ro2 {
            continue;
        }
        let yo = (ro2 - u).sqrt();
        let yi = if u < ri2 { (ri2 - u).sqrt() } else { 0.0 };
        total += interval_overlap(cy + yi, cy + yo, y0, y1) + interval_overlap(cy - yo, cy - yi, y0, y1);
    }
    total / COVERAGE_SLICES as f32
}

/// The length of `[a, b]` inside `[c, d]`.
fn interval_overlap(a: f32, b: f32, c: f32, d: f32) -> f32 {
    (b.min(d) - a.max(c)).max(0.0)
}

/// Skia's 8-bit `SkMulDiv255Round`: `a * b / 255`, rounded.
fn mul_div255_round(a: u32, b: u32) -> u32 {
    let prod = a * b + 128;
    (prod + (prod >> 8)) >> 8
}

/// A solid colour as the browser's canvas stores it: its alpha byte (with `globalAlpha`
/// applied) and its colour premultiplied by that alpha, both rounded to bytes.
#[derive(Debug, Clone, Copy)]
struct SolidSource {
    alpha: u8,
    pm: [u8; 3],
}

impl SolidSource {
    fn new(c: CssColor, global_alpha: f32) -> Self {
        let alpha = (c.a * global_alpha * 255.0).round().clamp(0.0, 255.0) as u8;
        let byte = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u32;
        let pm = [byte(c.r), byte(c.g), byte(c.b)]
            .map(|v| mul_div255_round(v, alpha as u32).min(255) as u8);
        Self { alpha, pm }
    }
}

/// Source-over of a solid colour onto one premultiplied pixel, with coverage `cov` (0..=255),
/// in Skia's 8-bit arithmetic: the source is scaled by its coverage as Skia's blitter scales
/// it (`v * (cov + 1) >> 8`), then `dst' = src + (dst * (256 - src_a)) >> 8`. A browser's
/// canvas stores pixels this way, so a repeated fill settles where the browser's does.
fn blend_skia(dst: &mut PremultipliedColorU8, src: SolidSource, cov: u8) {
    let scale = cov as u32 + 1;
    let src_a = (src.alpha as u32 * scale) >> 8;
    if src_a == 0 {
        return;
    }
    let keep = 256 - src_a;
    let mix = |s: u8, d: u8| (((s as u32 * scale) >> 8) + ((d as u32 * keep) >> 8)).min(255) as u8;
    let a = (src_a + ((dst.alpha() as u32 * keep) >> 8)).min(255) as u8;
    let r = mix(src.pm[0], dst.red());
    let g = mix(src.pm[1], dst.green());
    let b = mix(src.pm[2], dst.blue());
    if let Some(pixel) = PremultipliedColorU8::from_rgba(r.min(a), g.min(a), b.min(a), a) {
        *dst = pixel;
    }
}

/// A rectangle from `(x, y, w, h)`, with a negative size flipped to a positive one as a
/// browser does. A zero-area rectangle is `None`: nothing is painted.
fn normalized_rect(x: f32, y: f32, w: f32, h: f32) -> Option<tiny_skia::Rect> {
    let (left, right) = if w >= 0.0 { (x, x + w) } else { (x + w, x) };
    let (top, bottom) = if h >= 0.0 { (y, y + h) } else { (y + h, y) };
    tiny_skia::Rect::from_ltrb(left, top, right, bottom)
}

/// One straight-alpha channel scaled by its alpha, rounded, for the premultiplied store.
fn premultiply(channel: u8, alpha: u8) -> u8 {
    ((channel as u32 * alpha as u32 + 127) / 255) as u8
}

/// Number of cubic segments used for an arc of `sweep` radians. Browsers use at most
/// four quarter-turns' worth for small arcs.
fn arc_segment_count(sweep: f32) -> u32 {
    let quarter = std::f32::consts::FRAC_PI_2;
    let n = (sweep / quarter).ceil();
    n.clamp(1.0, 8.0) as u32
}

/// Converts a CSS color to a `tiny-skia` color, applying `globalAlpha`.
fn to_skia_color(c: CssColor, alpha: f32) -> tiny_skia::Color {
    let a = (c.a * alpha).clamp(0.0, 1.0);
    tiny_skia::Color::from_rgba(c.r, c.g, c.b, a).unwrap_or(tiny_skia::Color::TRANSPARENT)
}

fn stroke_pad(stroke: &Stroke) -> f32 {
    (stroke.miter_limit.max(2.0) * 0.5 + 1.0) * stroke.width.max(1.0)
}

fn sorted_gradient_stops(stops: &[(f32, CssColor)]) -> Vec<(f32, CssColor)> {
    let mut out: Vec<(f32, CssColor)> = stops
        .iter()
        .copied()
        .filter(|&(pos, c)| {
            pos.is_finite() && c.r.is_finite() && c.g.is_finite() && c.b.is_finite() && c.a.is_finite()
        })
        .map(|(pos, c)| (pos.clamp(0.0, 1.0), c))
        .collect();
    out.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    out
}

fn sample_stops(stops: &[(f32, CssColor)], pos: f32) -> CssColor {
    let first = stops[0];
    if pos <= first.0 {
        return first.1;
    }
    let last = stops[stops.len() - 1];
    // A position that is no number takes the last color.
    if pos >= last.0 || pos.is_nan() {
        return last.1;
    }
    // The first stop at or past `pos`: the pair that ends there holds it.
    let at = stops.partition_point(|stop| stop.0 < pos);
    let ((p0, c0), (p1, c1)) = (stops[at - 1], stops[at]);
    let span = p1 - p0;
    if span <= 0.0 {
        return c1;
    }
    let t = (pos - p0) / span;
    CssColor {
        r: c0.r + (c1.r - c0.r) * t,
        g: c0.g + (c1.g - c0.g) * t,
        b: c0.b + (c1.b - c0.b) * t,
        a: c0.a + (c1.a - c0.a) * t,
    }
}

/// Gradient stops in `tiny-skia` form, with the global alpha folded into each color.
/// Stops are sorted by offset first (#940): a script may add them in any order, and
/// tiny-skia clamps each stop up to the previous stop's position, which would flatten
/// an out-of-order gradient to one colour. A stop with a non-finite offset or colour
/// channel never reaches the painter.
fn gradient_stops(stops: &[(f32, CssColor)], alpha: f32) -> Vec<GradientStop> {
    sorted_gradient_stops(stops)
        .into_iter()
        .map(|(pos, c)| {
            let a = (c.a * alpha).clamp(0.0, 1.0);
            GradientStop::new(
                pos,
                tiny_skia::Color::from_rgba(c.r, c.g, c.b, a)
                    .unwrap_or(tiny_skia::Color::TRANSPARENT),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    /// #1150: the binary search picks the colors the walk through the stops picked.
    #[test]
    fn sampling_a_gradient_matches_a_walk_through_its_stops() {
        fn walk(stops: &[(f32, super::CssColor)], pos: f32) -> super::CssColor {
            if pos <= stops[0].0 {
                return stops[0].1;
            }
            let last = stops[stops.len() - 1];
            if pos >= last.0 {
                return last.1;
            }
            for pair in stops.windows(2) {
                let ((p0, c0), (p1, c1)) = (pair[0], pair[1]);
                if pos >= p0 && pos <= p1 {
                    let span = p1 - p0;
                    if span <= 0.0 {
                        return c1;
                    }
                    let t = (pos - p0) / span;
                    let mix = |a: f32, b: f32| a + (b - a) * t;
                    return super::CssColor { r: mix(c0.r, c1.r), g: mix(c0.g, c1.g), b: mix(c0.b, c1.b), a: mix(c0.a, c1.a) };
                }
            }
            last.1
        }
        let color = |v: f32| super::CssColor { r: v, g: 1.0 - v, b: v * v, a: 1.0 };
        for offsets in [
            vec![0.5],
            vec![0.0, 1.0],
            vec![0.2, 0.2, 0.8],
            vec![0.0, 0.5, 0.5, 0.5, 1.0],
            vec![0.25, 0.25],
            (0..97).map(|i| (i as f32 / 96.0).powi(2)).collect(),
        ] {
            let stops: Vec<_> = offsets.iter().enumerate().map(|(i, &o)| (o, color((i % 7) as f32 / 6.0))).collect();
            let positions = (0..=1000).map(|i| i as f32 / 1000.0).chain(offsets.iter().copied()).chain([f32::NAN]);
            for pos in positions {
                let (a, b) = (super::sample_stops(&stops, pos), walk(&stops, pos));
                assert_eq!([a.r, a.g, a.b, a.a], [b.r, b.g, b.b, b.a], "{offsets:?} at {pos}");
            }
        }
    }

    use super::*;

    #[test]
    fn clear_rect_makes_transparent() {
        let mut ctx = Context::new(4, 4);
        ctx.fill_rect(0.0, 0.0, 4.0, 4.0);
        assert!(ctx.pixels().iter().any(|&b| b != 0));
        ctx.clear_rect(0.0, 0.0, 4.0, 4.0);
        assert!(ctx.pixels().iter().all(|&b| b == 0));
    }

    #[test]
    fn fill_rect_writes_the_color() {
        let mut ctx = Context::new(4, 4);
        ctx.set_fill_style(FillStyle::Solid(CssColor::from_rgba8(255, 0, 0, 1.0)));
        ctx.fill_rect(0.0, 0.0, 4.0, 4.0);
        let px = ctx.pixels();
        assert_eq!(px[0], 255);
        assert_eq!(px[1], 0);
    }

    #[test]
    fn an_invalid_global_alpha_or_line_width_keeps_the_previous_value() {
        // A-275 / #940: Chromium keeps 0.5 after NaN, 1.5 and -1 alpha assignments,
        // and keeps lineWidth 5 after 0, NaN and negative assignments.
        let mut ctx = Context::new(4, 4);
        ctx.set_global_alpha(0.5);
        for bad in [f32::NAN, f32::INFINITY, 1.5, -1.0] {
            ctx.set_global_alpha(bad);
            assert_eq!(ctx.state.global_alpha, 0.5, "alpha assignment {bad} must be ignored");
        }
        ctx.set_line_width(5.0);
        for bad in [0.0, f32::NAN, f32::INFINITY, -2.0] {
            ctx.set_line_width(bad);
            assert_eq!(ctx.state.line_width, 5.0, "line-width assignment {bad} must be ignored");
        }
        // The kept alpha still paints at half strength.
        ctx.set_fill_style(FillStyle::Solid(CssColor::from_rgba8(255, 0, 0, 1.0)));
        ctx.fill_rect(0.0, 0.0, 4.0, 4.0);
        assert!((ctx.pixels()[3] as i32 - 128).abs() <= 1, "alpha byte {}", ctx.pixels()[3]);
    }

    #[test]
    fn save_restore_restores_the_state() {
        let mut ctx = Context::new(4, 4);
        ctx.set_line_width(7.0);
        ctx.save();
        ctx.set_line_width(2.0);
        ctx.restore();
        assert_eq!(ctx.state.line_width, 7.0);
    }

    #[test]
    fn transform_translate_moves_the_fill() {
        let mut ctx = Context::new(8, 8);
        ctx.set_fill_style(FillStyle::Solid(CssColor::from_rgba8(255, 0, 0, 1.0)));
        ctx.translate(4.0, 4.0);
        ctx.fill_rect(0.0, 0.0, 2.0, 2.0);
        // The red pixels must not be in the top-left corner.
        let top_left_red = ctx.pixels()[0] == 255;
        assert!(!top_left_red);
    }

    #[test]
    fn get_image_data_returns_straight_alpha() {
        let mut ctx = Context::new(2, 2);
        ctx.set_fill_style(FillStyle::Solid(CssColor::from_rgba8(255, 0, 0, 0.5)));
        ctx.fill_rect(0.0, 0.0, 2.0, 2.0);
        let data = ctx.get_image_data(0, 0, 2, 2);
        assert_eq!(data.len(), 16);
        // Straight alpha: red is 255 even at half opacity.
        assert_eq!(data[0], 255);
        assert!((data[3] as i32 - 128).abs() <= 1);
    }

    #[test]
    fn arc_draws_something() {
        let mut ctx = Context::new(32, 32);
        ctx.set_fill_style(FillStyle::Solid(CssColor::from_rgba8(255, 255, 255, 1.0)));
        ctx.begin_path();
        ctx.arc(16.0, 16.0, 8.0, 0.0, std::f32::consts::TAU, false);
        ctx.fill();
        assert!(ctx.pixels().iter().any(|&b| b != 0));
    }

    #[test]
    fn fill_rect_leaves_the_current_path_alone() {
        // A path with a triangle, then a fillRect elsewhere: the fill must paint only the
        // rectangle, not the triangle too.
        let mut ctx = Context::new(16, 16);
        ctx.set_fill_style(FillStyle::Solid(CssColor::from_rgba8(255, 0, 0, 1.0)));
        ctx.begin_path();
        ctx.move_to(0.0, 0.0);
        ctx.line_to(4.0, 0.0);
        ctx.line_to(0.0, 4.0);
        ctx.fill_rect(10.0, 10.0, 2.0, 2.0);
        // The triangle's interior is untouched.
        let inside_triangle = (16 + 1) * 4;
        assert_eq!(ctx.pixels()[inside_triangle + 3], 0);
        // The rectangle is painted.
        let inside_rect = (10usize * 16 + 10) * 4;
        assert_eq!(ctx.pixels()[inside_rect + 3], 255);
    }

    #[test]
    fn put_image_data_fills_the_whole_device_block_at_a_larger_render_scale() {
        // A 2x2 logical canvas at 8x8 device pixels: each image pixel covers a 4x4 block.
        let mut ctx = Context::new(2, 2);
        ctx.set_device_size(8, 8);
        ctx.put_image_data_with_width(&[255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255], 0, 0, 2);
        let px = ctx.pixels();
        // The byte of channel `c` at device pixel (x, y).
        let at = |x: usize, y: usize, c: usize| px[(y * 8 + x) * 4 + c];
        assert_eq!((at(0, 0, 0), at(3, 3, 0)), (255, 255), "the red block is whole");
        assert_eq!((at(4, 0, 1), at(7, 3, 1)), (255, 255), "the green block is whole");
        assert_eq!((at(0, 4, 2), at(3, 7, 2)), (255, 255), "the blue block is whole");
        assert_eq!(at(5, 5, 0), 255, "the white block is whole");
        assert_eq!(at(4, 0, 0), 0, "the green block holds no red");
    }

    #[test]
    fn put_image_data_keeps_partial_alpha_as_premultiplied() {
        // A straight-alpha white pixel at alpha 128 must be stored as premultiplied 128.
        let mut ctx = Context::new(2, 2);
        ctx.put_image_data_with_width(&[255, 255, 255, 128], 0, 0, 1);
        let px = &ctx.pixels()[0..4];
        assert_eq!(px[3], 128);
        assert_eq!(px[0], 128);
    }

    /// The exact area fraction of pixel `(x0, y0)` inside the annulus, by dense point
    /// sampling. It is the reference the browser-like output is measured against.
    fn exact_area(x0: usize, y0: usize, cx: f32, cy: f32, inner: f32, outer: f32) -> f32 {
        const N: usize = 64;
        let (ri2, ro2) = (inner * inner, outer * outer);
        let mut hit = 0usize;
        for j in 0..N {
            let y = y0 as f32 + (j as f32 + 0.5) / N as f32;
            for i in 0..N {
                let x = x0 as f32 + (i as f32 + 0.5) / N as f32;
                let d2 = (x - cx) * (x - cx) + (y - cy) * (y - cy);
                if d2 >= ri2 && d2 < ro2 {
                    hit += 1;
                }
            }
        }
        hit as f32 / (N * N) as f32
    }

    /// The annulus fast path against an exact-area reference and against tiny-skia's
    /// stroker. Full circles with several radii, widths 1..11, colour alpha 0x88, centres
    /// partly off the canvas. Each circle is drawn on a fresh canvas by each path.
    /// Circles with radius under half the width are the whole disc (every point within
    /// w/2 of the path), checked separately.
    #[test]
    fn annulus_fast_path_matches_exact_coverage() {
        const W: usize = 48;
        let centres = [(10.3f32, 12.7f32), (-4.0, 20.0), (44.5, 46.0), (24.0, 0.0)];
        let radii = [1.5f32, 3.0, 5.0, 8.5, 12.0, 16.0, 21.0];
        let widths = [1.0f32, 2.0, 3.0, 4.0, 5.0, 7.0, 9.0, 11.0];
        let color = [255.0f32, 64.0, 128.0];
        let alpha = 136.0f32 / 255.0;

        let mut circles = 0u64;
        let mut discs = 0u64;
        // Per comparison: bytes within 2 levels, total bytes, worst difference.
        let mut fast_vs_exact = (0usize, 0usize, 0i32);
        let mut tiny_vs_exact = (0usize, 0usize, 0i32);
        let mut fast_vs_tiny = (0usize, 0usize, 0i32);
        let tally = |acc: &mut (usize, usize, i32), a: u8, b: u8| {
            let d = (a as i32 - b as i32).abs();
            acc.1 += 1;
            if d <= 2 {
                acc.0 += 1;
            }
            acc.2 = acc.2.max(d);
        };

        for &(cx, cy) in &centres {
            for &r in &radii {
                for &w in &widths {
                    let mut fast = Context::new(W as u32, W as u32);
                    let mut slow = Context::new(W as u32, W as u32);
                    slow.fast_annulus = false;
                    for ctx in [&mut fast, &mut slow] {
                        ctx.set_stroke_style(FillStyle::Solid(CssColor::from_rgba8(
                            255, 64, 128, alpha,
                        )));
                        ctx.set_line_width(w);
                        ctx.begin_path();
                        ctx.arc(cx, cy, r, 0.0, std::f32::consts::TAU, false);
                        ctx.stroke();
                    }
                    circles += 1;
                    assert_eq!(slow.fast_strokes, 0);
                    // A radius under half the width leaves a hole, which the general stroker
                    // draws (as the browser does), so the fast path declines those circles.
                    if r < w / 2.0 {
                        assert_eq!(fast.fast_strokes, 0, "a holed circle must not take the fast path");
                        discs += 1;
                        continue;
                    }
                    assert_eq!(fast.fast_strokes, 1, "the fast path must run for a full circle");

                    let (inner, outer) = ((r - w / 2.0).max(0.0), r + w / 2.0);
                    for y in 0..W {
                        for x in 0..W {
                            let cov = exact_area(x, y, cx, cy, inner, outer);
                            let i = (y * W + x) * 4;
                            let reference = [
                                (color[0] * alpha * cov).round() as u8,
                                (color[1] * alpha * cov).round() as u8,
                                (color[2] * alpha * cov).round() as u8,
                                (alpha * 255.0 * cov).round() as u8,
                            ];
                            for (k, &expected) in reference.iter().enumerate() {
                                let f = fast.pixels()[i + k];
                                let s = slow.pixels()[i + k];
                                tally(&mut fast_vs_exact, f, expected);
                                tally(&mut tiny_vs_exact, s, expected);
                                tally(&mut fast_vs_tiny, f, s);
                            }
                        }
                    }
                }
            }
        }

        let report = |name: &str, acc: (usize, usize, i32)| {
            let pct = acc.0 as f64 / acc.1 as f64 * 100.0;
            eprintln!("{name}: {:.3}% of {} bytes within 2 levels, worst {}", pct, acc.1, acc.2);
            pct
        };
        eprintln!("annulus: {circles} circles, {discs} disc cases checked separately");
        let fe = report("fast vs exact area", fast_vs_exact);
        report("tiny-skia vs exact area", tiny_vs_exact);
        report("fast vs tiny-skia", fast_vs_tiny);

        assert!(fe >= 99.0, "fast vs exact: only {fe:.3}% of bytes within 2 levels");
        assert!(fast_vs_exact.2 <= 16, "fast vs exact: worst byte differs by {}", fast_vs_exact.2);
    }

    #[test]
    fn the_render_scale_sits_under_the_user_transform() {
        // An 8x8 logical canvas at 4x4 device pixels: a logical fillRect(0,0,4,4) covers
        // device pixels (0,0) and (1,1), and nothing beyond.
        let mut ctx = Context::with_logical(8, 8, 4, 4);
        ctx.set_fill_style(FillStyle::Solid(CssColor::from_rgba8(255, 0, 0, 1.0)));
        ctx.fill_rect(0.0, 0.0, 4.0, 4.0);
        let alpha = |ctx: &Context, x: usize, y: usize| ctx.pixels()[(y * ctx.width() as usize + x) * 4 + 3];
        assert_eq!(alpha(&ctx, 1, 1), 255);
        assert_eq!(alpha(&ctx, 2, 2), 0);

        // getImageData takes logical coordinates: logical (0,0) is opaque, (4,4) is clear.
        let data = ctx.get_image_data(0, 0, 8, 8);
        assert_eq!(data[3], 255);
        assert_eq!(data[((4 * 8 + 4) * 4) + 3], 0);

        // A device resize keeps the drawing: 4 -> 8 doubles each device pixel, so the old
        // (1,1) block now covers device (2..3, 2..3).
        ctx.set_device_size(8, 8);
        assert_eq!(ctx.width(), 8);
        assert_eq!(alpha(&ctx, 3, 3), 255);
        assert_eq!(alpha(&ctx, 4, 4), 0);
    }

    #[test]
    fn a_stroked_arc_draws_something() {
        let mut ctx = Context::new(32, 32);
        ctx.set_stroke_style(FillStyle::Solid(CssColor::from_rgba8(255, 0, 0, 1.0)));
        ctx.set_line_width(3.0);
        ctx.begin_path();
        ctx.arc(16.0, 16.0, 8.0, 0.0, std::f32::consts::TAU, false);
        ctx.stroke();
        let painted = ctx.pixels().iter().filter(|&&b| b != 0).count();
        assert!(painted > 20, "only {painted} pixels were painted");
    }
}
