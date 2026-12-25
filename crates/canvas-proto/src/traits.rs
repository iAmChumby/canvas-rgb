//! The seams between the engine, the effects, the adapters and the daemon.
//!
//! Exported entry points each area crate provides (signatures are fixed by the spine):
//! - `canvas_core::spawn(settings: EngineSettings) -> std::sync::Arc<dyn Engine>`
//! - `canvas_effects::registry() -> Vec<EffectFactory>` (exactly the 12 in `EFFECT_IDS`)
//! - `canvas_effects::create(id: &str) -> Option<Box<dyn Effect>>`
//! - `canvas_html::HtmlEffect::from_source(id, html, default_overrides) -> Result<HtmlEffect, HtmlError>`
//!   (implements [`Effect`]; runs SignalRGB-format `effect.html` with an embedded JS engine and
//!   a Rust Canvas 2D. No browser engine.)
//!   User HTML effects load from `%APPDATA%\canvas-rgb\effects\*.html` (id = `html:` + file stem).
//! - `canvas_adapters::openrgb::OpenRgbAdapter::new(host: &str, port: u16) -> OpenRgbAdapter`
//!   (implements [`DeviceAdapter`])
//! - `canvas_adapters::fake::FakeOpenRgbServer::start(devices) -> FakeOpenRgbServer`
//!   (a real TCP server speaking the OpenRGB SDK protocol, for tests)
//! - `canvas_adapters::zones::ZoneStore` (zones.json load/save/apply)
//! - `canvas_adapters::chione::ChioneDisplay::new() -> ChioneDisplay` (implements
//!   [`NumericDisplayAdapter`]; the GAMDIAS CHIONE Digital Display, USB HID 1B80:B53C)

use crate::api::Power;
use crate::color::Rgb8;
use crate::device::{AdapterCapabilities, DeviceId, DeviceInfo};
use crate::display::{DisplayInfo, DisplayValue};
use crate::layout::{CANVAS_HEIGHT, CANVAS_WIDTH};
use crate::props::{Props, PropertySchema};
use crate::scene::{GroupMode, Light, LightId};
use async_trait::async_trait;
use std::sync::Arc;

// ---------------------------------------------------------------- canvas

/// Linear RGB float buffer, 0..1 per channel, row-major. `width`/`height` are the render
/// size (logical 320x200 times the render scale). Effects draw in logical coordinates
/// and multiply by [`Canvas::scale`].
#[derive(Debug, Clone)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<[f32; 3]>,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Self {
        Self { width, height, pixels: vec![[0.0; 3]; (width * height) as usize] }
    }

    /// Logical canvas at a render-scale factor (1.0, 0.5, 0.25).
    pub fn with_scale(factor: f32) -> Self {
        let w = ((CANVAS_WIDTH as f32 * factor).round() as u32).max(1);
        let h = ((CANVAS_HEIGHT as f32 * factor).round() as u32).max(1);
        Self::new(w, h)
    }

    /// Render pixels per logical unit.
    pub fn scale(&self) -> f32 {
        self.width as f32 / CANVAS_WIDTH as f32
    }

    pub fn get(&self, x: u32, y: u32) -> [f32; 3] {
        self.pixels[(y * self.width + x) as usize]
    }

    pub fn set(&mut self, x: u32, y: u32, c: [f32; 3]) {
        let i = (y * self.width + x) as usize;
        self.pixels[i] = c;
    }

    pub fn fill(&mut self, c: [f32; 3]) {
        self.pixels.fill(c);
    }
}

// ---------------------------------------------------------------- inputs

#[derive(Debug, Clone)]
pub struct ScreenFrame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<Rgb8>,
}

/// Log-spaced bands from WASAPI loopback FFT. `magnitudes[i]` is 0..1 for the band
/// centered on `centers_hz[i]`.
#[derive(Debug, Clone)]
pub struct AudioSpectrum {
    pub centers_hz: Vec<f32>,
    pub magnitudes: Vec<f32>,
}

#[derive(Debug, Clone, Default)]
pub struct Inputs {
    /// Seconds since the effect was activated.
    pub time: f64,
    pub screen: Option<Arc<ScreenFrame>>,
    pub audio: Option<Arc<AudioSpectrum>>,
}

/// Supplies capture data to the engine. The daemon implements this.
pub trait InputSource: Send + Sync {
    fn screen(&self) -> Option<Arc<ScreenFrame>>;
    fn audio(&self) -> Option<Arc<AudioSpectrum>>;
}

// ---------------------------------------------------------------- effects

/// How one LED of a strip (or of a ring) reads an effect's picture (#400).
///
/// A strip LED stands at mid-height of its part of the canvas. Most effects are read there, in a
/// small square cell, so a thin moving line (Rain) passes through each LED and is seen. An effect
/// whose meaning is how HIGH it reaches (a flame, a spectrum bar) is missed by a cell at
/// mid-height: it asks for the whole column above and below the LED.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StripRead {
    /// The mean of a small square cell at the LED. The default.
    #[default]
    Cell,
    /// The mean of the cell's width over the full height of the canvas.
    Column,
}

pub trait Effect: Send {
    /// Declared once; the editor renders controls from it.
    fn schema(&self) -> PropertySchema;
    /// Called on activation and on every props change. Missing keys take schema defaults.
    fn init(&mut self, props: &Props);
    /// Draws one frame. `dt` is seconds since the previous frame.
    fn update(&mut self, dt: f32, canvas: &mut Canvas, inputs: &Inputs);
    /// `Some` for a pattern (0.16.0): the engine reads its colours and never calls `update`.
    fn as_pattern(&self) -> Option<&crate::pattern::Pattern> {
        None
    }
    /// How a strip LED reads this effect (#400). Grids and single lights are not affected. The
    /// engine asks once when the effect is set, not every frame, so the answer must not depend on
    /// the props. A stack and an HTML effect keep the default.
    fn strip_read(&self) -> StripRead {
        StripRead::Cell
    }
    /// The colours one light's LEDs show, when this effect works them out itself (#427).
    ///
    /// The engine asks once per light per frame, after [`update`](Self::update). `false` (the
    /// default) means the engine samples the canvas as before; `true` means `out` holds exactly
    /// one colour per LED of `light.leds`, in order, and the engine writes those instead of
    /// sampling. The canvas (the picture the stage shows) is never changed by this call. A stack
    /// whose layers read a strip differently answers it, so each layer is read its own way.
    fn led_colours(&mut self, light: LightLeds<'_>, out: &mut Vec<Rgb8>) -> bool {
        let _ = (light, out);
        false
    }
    /// Why the effect's frames are failing right now, when it keeps failing. `None` for an effect
    /// that is running, one that failed a single frame, and one whose frame was only dropped for
    /// running long on a busy PC. The engine asks after each update; an effect that recovers
    /// answers `None` again. The group is reported as failed with this text while it is set,
    /// and still draws and is still called so it can recover.
    fn failure(&self) -> Option<String> {
        None
    }
}

/// One light of a group as the engine offers it to [`Effect::led_colours`] (#427).
#[derive(Debug, Clone, Copy)]
pub struct LightLeds<'a> {
    pub id: &'a crate::scene::LightId,
    /// How the light's LEDs read the canvas: a strip reads its column, a ring or grid its cell.
    pub arrangement: crate::scene::Arrangement,
    /// One sample region per LED, in the light's LED order, in the group canvas's units.
    pub leds: &'a [crate::geometry::LedSample],
}

pub type EffectFactory = fn() -> Box<dyn Effect>;

// ---------------------------------------------------------------- engine

/// Receives one device's frame, in the device's zone order. Must not block: a slow
/// device drops frames, it never stalls the loop.
pub trait FrameSink: Send + Sync {
    fn submit(&self, colors: Vec<Rgb8>);
}

/// Receives the downscaled canvas for the editor preview (≤ 15 fps).
pub trait PreviewSink: Send + Sync {
    fn submit(&self, width: u32, height: u32, rgb: Vec<u8>);
}

/// One group as the engine runs it (Scenes, 0.14.0): its lights in order, how they share the
/// effect, its brightness and the effect itself. `effect: None` is dark (a group set to Off, or
/// one whose effect could not be built).
pub struct EngineGroup {
    pub id: String,
    pub members: Vec<LightId>,
    pub mode: GroupMode,
    /// 0..=100, multiplied with the global brightness.
    pub brightness: u8,
    pub effect: Option<Box<dyn Effect>>,
    pub props: Props,
    /// How a pattern runs through the members (#468 phase 4), as [`crate::scene::Group::sequence`].
    pub sequence: Option<crate::scene::SequenceShape>,
}

/// How a group of the running scene is doing. `failed` carries the text of a panic in its
/// effect, why its effect could not be built, or why its script keeps failing. A group whose
/// effect could not be built or panicked is dark; a group whose script keeps failing is still
/// drawn and its effect is still called so it can recover.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize, ts_rs::TS)]
#[ts(export)]
pub struct GroupState {
    pub id: String,
    pub failed: Option<String>,
    /// True while the group draws its effect, including while `failed` reports that its script
    /// keeps failing; false when the group is dark because its effect could not be built or
    /// panicked. Absent from older daemons, whose failures were all dark.
    #[serde(default)]
    #[ts(optional, as = "Option<bool>")]
    pub still_drawing: bool,
    /// How a pattern lands on each light of the group (0.16.0). Empty for a canvas effect.
    #[serde(default)]
    pub fits: Vec<crate::pattern::LightFit>,
}

/// Each light's colours for the editor's live LEDs, after the group's brightness and before
/// the global stages (brightness, warmth, white balance).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LightFrame {
    pub lights: Vec<(LightId, Vec<Rgb8>)>,
}

/// Receives [`LightFrame`]s, at most 15 a second. Must not block.
pub trait LightPreviewSink: Send + Sync {
    fn submit(&self, frame: LightFrame);
}

#[derive(Debug, Clone)]
pub struct EngineSettings {
    pub fps: u32,
    pub power: Power,
    /// 0..100, applied after sampling.
    pub brightness: u8,
    /// Kelvin, applied with the brightness ([`crate::color::warmth_gains`]);
    /// [`crate::consts::WARMTH_OFF`] is off.
    pub warmth: u16,
}

#[derive(Debug, Clone, Default)]
pub struct RenderStats {
    pub fps_measured: f32,
    pub frame_time_ms: f32,
    pub frames_rendered: u64,
    pub parked: bool,
    pub sinks: u32,
    pub preview: bool,
}

/// The render loop handle. One thread, fixed-step at `fps`. Parks with no sinks and no
/// preview. `Paused` writes black to every sink once, then stops rendering.
pub trait Engine: Send + Sync {
    fn set_fps(&self, fps: u32);
    fn set_power(&self, power: Power);
    fn set_brightness(&self, brightness: u8);
    /// #50: the global warmth stage, in kelvin. Applied to every device with the brightness.
    fn set_warmth(&self, kelvin: u16);
    /// #50: each device's white balance, replacing the whole map. A device not in it is
    /// neutral. Applied to that device's colours with the brightness and warmth.
    fn set_white_balance(&self, balances: std::collections::HashMap<DeviceId, crate::color::WhiteBalance>);
    fn add_sink(&self, device: DeviceId, sink: Arc<dyn FrameSink>);
    fn remove_sink(&self, device: &DeviceId);
    fn set_preview(&self, sink: Option<Arc<dyn PreviewSink>>);
    fn set_input_source(&self, source: Option<Arc<dyn InputSource>>);
    /// Writes one solid color to every sink now (quit, sleep, identify background). A raw
    /// write: the brightness, the warmth stage and the white balance are not applied (every
    /// caller writes black, on which they change nothing).
    fn write_solid(&self, color: Rgb8);
    fn stats(&self) -> RenderStats;
    /// Stops the thread. Does not write anything; callers write black first if wanted.
    fn shutdown(&self);

    // Scenes (0.14.0). After `set_scene` the loop runs one canvas per group.

    /// Runs a scene: `lights` and `devices` give each group's members their LEDs. `fade`
    /// blends the frames last sent into the new scene's over [`crate::scene::SCENE_FADE_MS`].
    fn set_scene(&self, lights: Vec<Light>, devices: Vec<DeviceInfo>, groups: Vec<EngineGroup>, fade: bool);
    /// Replaces one group's effect (`None` is dark) and clears its failure.
    fn set_group_effect(&self, group: &str, effect: Option<Box<dyn Effect>>, props: &Props);
    /// New values for one group's effect.
    fn set_group_props(&self, group: &str, props: &Props);
    /// One group's brightness, 0..=100.
    fn set_group_brightness(&self, group: &str, brightness: u8);
    fn set_light_preview(&self, sink: Option<Arc<dyn LightPreviewSink>>);
    /// #378: sends the picture of group `group` (its own canvas times its brightness; black for
    /// an Off or failed group) to `sink`, at most [`crate::consts::PREVIEW_MAX_FPS`] a second,
    /// through a sink of its own so the effects editor's preview is not touched. `None` for
    /// either stops it and copies nothing. Required, like [`Engine::set_light_preview`]: an
    /// engine that forgot it would compile and show a blank stage.
    fn set_group_preview(&self, group: Option<String>, sink: Option<Arc<dyn PreviewSink>>);
    /// Every group of the running scene, in scene order. Empty outside scene mode.
    fn group_states(&self) -> Vec<GroupState>;
}

// ---------------------------------------------------------------- adapters

#[derive(Debug, thiserror::Error)]
pub enum AdapterError {
    #[error("not connected")]
    NotConnected,
    #[error("unknown device {0}")]
    UnknownDevice(DeviceId),
    #[error("zone {zone} of {device}: {reason}")]
    Zone { device: DeviceId, zone: u32, reason: String },
    #[error("unsupported: {0}")]
    Unsupported(&'static str),
    #[error("protocol: {0}")]
    Protocol(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

#[async_trait]
pub trait DeviceAdapter: Send + Sync {
    fn name(&self) -> &'static str;
    fn capabilities(&self) -> AdapterCapabilities;
    async fn connect(&mut self) -> Result<(), AdapterError>;
    async fn disconnect(&mut self) -> Result<(), AdapterError>;
    fn is_connected(&self) -> bool;
    async fn discover(&mut self) -> Result<Vec<DeviceInfo>, AdapterError>;
    /// Asks the hardware side to look for devices again, so a device plugged in after the last
    /// detection is found by the next [`discover`](Self::discover) (#290). The default says this
    /// adapter cannot; the caller then reads the list as it stands. An implementation is bounded
    /// by its own timeout and must not break the link when the hardware cannot be looked at.
    async fn rescan(&mut self) -> Result<(), AdapterError> {
        Err(AdapterError::Unsupported("this adapter cannot re-detect its devices"))
    }
    /// Puts the device in direct/custom mode if needed and writes all LEDs.
    async fn write_frame(&mut self, device: &DeviceId, colors: &[Rgb8]) -> Result<(), AdapterError>;
    async fn set_zone_size(&mut self, device: &DeviceId, zone: u32, leds: u32) -> Result<(), AdapterError>;
    /// One white LED at `led` in `zone`, everything else on the device black.
    async fn identify(&mut self, device: &DeviceId, zone: u32, led: u32) -> Result<(), AdapterError>;
    /// Colors as the hardware side reports them (OpenRGB REQUEST_CONTROLLER_DATA).
    async fn read_back(&mut self, device: &DeviceId) -> Result<Vec<Rgb8>, AdapterError>;
}

/// A display that shows one number (see `display`). The daemon writes the current value at the
/// device's own rate; the adapter encodes it and refuses what the digits cannot show.
#[async_trait]
pub trait NumericDisplayAdapter: Send + Sync {
    fn name(&self) -> &'static str;
    async fn connect(&mut self) -> Result<(), AdapterError>;
    async fn disconnect(&mut self) -> Result<(), AdapterError>;
    fn is_connected(&self) -> bool;
    async fn discover(&mut self) -> Result<Vec<DisplayInfo>, AdapterError>;
    async fn write_value(&mut self, device: &DeviceId, value: &DisplayValue) -> Result<(), AdapterError>;
    /// How often the device expects a write (the CHIONE: every 250 ms).
    fn write_interval_ms(&self) -> u32;
}

/// A peripheral canvas-rgb can drive: a mouse, a game controller, a keyboard.
///
/// The sibling of `DeviceAdapter` (devices with LEDs) and `NumericDisplayAdapter` (devices with
/// a number on them): this one reads and writes the *settings* of a device that has no LEDs of
/// its own. The settings are the spine's own properties, so the editor needs no new code to
/// render them.
#[async_trait]
pub trait PeripheralAdapter: Send + Sync {
    /// Adapter name, e.g. `"attack-shark-x6"`.
    fn name(&self) -> &'static str;
    /// Opens the device.
    async fn connect(&mut self) -> Result<(), AdapterError>;
    /// Closes it.
    async fn disconnect(&mut self) -> Result<(), AdapterError>;
    /// True when the device is open.
    fn is_connected(&self) -> bool;
    /// Every peripheral this adapter sees.
    async fn discover(&mut self) -> Result<Vec<crate::peripheral::PeripheralInfo>, AdapterError>;
    /// What the device has: its sections, its properties, and for every property its range, its
    /// step or its list of options.
    async fn describe(&mut self, device: &crate::device::DeviceId) -> Result<crate::peripheral::PeripheralSchema, AdapterError>;
    /// The device's current values, keyed by [`crate::props::PropertyDef::key`]. A property the device could
    /// not report this time is simply absent.
    ///
    /// A read may send the device a request (a feature report that asks for what it holds); it
    /// never changes a setting.
    async fn read_settings(&mut self, device: &crate::device::DeviceId) -> Result<crate::props::Props, AdapterError>;
    /// Writes the given properties back to the device. Only the keys present are written; an
    /// unknown key, a read-only key or a value outside its kind is refused and nothing is sent.
    async fn write_settings(&mut self, device: &crate::device::DeviceId, props: &crate::props::Props) -> Result<(), AdapterError>;
    /// True when this adapter may send config writes to the hardware. False until a caller turns
    /// config writes on.
    fn writes_enabled(&self) -> bool;
}
