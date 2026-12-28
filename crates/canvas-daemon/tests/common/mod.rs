//! In-test fakes of the `canvas-proto` traits.
//!
//! The daemon's unit tests never call the real `canvas-core`, `canvas-effects` or
//! `canvas-adapters` crates: they build the daemon's state from these fakes instead, so
//! the tests do not depend on another area's code being finished.
//!
//! Not every test file uses every fake, so the dead-code warnings are off here.
#![allow(dead_code)]

use canvas_proto::device::{AdapterCapabilities, DeviceId, DeviceInfo, ZoneInfo, ZoneKind};
use canvas_proto::peripheral::{
    PeripheralInfo, PeripheralKind, PeripheralSchema, PeripheralSection, ReadProgress,
};
use canvas_proto::props::{PropKind, PropValue, Props, PropertyDef, PropertySchema};
use canvas_proto::traits::{
    AdapterError, AudioSpectrum, Canvas, DeviceAdapter, Effect, Engine, EngineSettings, FrameSink,
    InputSource, PreviewSink, RenderStats, ScreenFrame,
};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once};

/// A log sink the tests read back (#81). `install` makes it the log of this thread until the guard
/// drops; a `#[tokio::test]` runs on one thread, so a router driven with `oneshot` logs into it.
#[derive(Clone, Default)]
pub struct LogBuf(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for LogBuf {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A subscriber that keeps tracing's callsite interest cache permissive, and records nothing.
///
/// tracing-core keeps one `Interest` per callsite for the whole process (`callsite::register` ->
/// `rebuild_callsite_interest`). It ANDs the answer of every live dispatcher; with exactly one
/// scoped dispatcher live it asks the registering thread's default, and with none it is `never`. A
/// thread with no subscriber in sight caches `Interest::never()` for that callsite, and `tracing`
/// then drops every later event on it -- including the one a capture on another thread is waiting
/// for (class `cause:timing-test`, #45). The cache is only recomputed when a dispatcher is
/// created, so a capture that starts after the bad registration gets the line back, and one that
/// runs across it does not.
///
/// This subscriber is installed once, as the global default, so the cache can never hold `never`:
/// it answers `Interest::sometimes()` for every callsite and `enabled()` is false, so it records
/// nothing and builds no event. A capture's own thread-local subscriber still decides what a
/// capture collects, and lines from other threads still go nowhere.
struct InterestKeeper;

impl tracing::Subscriber for InterestKeeper {
    fn register_callsite(
        &self,
        _metadata: &'static tracing::Metadata<'static>,
    ) -> tracing::subscriber::Interest {
        // `Subscriber`'s default would ask `enabled()`, which is false, and answer `never`; the
        // cache would then hold `never` whenever no capture is running. `sometimes` keeps it
        // permissive for good.
        tracing::subscriber::Interest::sometimes()
    }
    fn enabled(&self, _metadata: &tracing::Metadata<'_>) -> bool {
        false
    }
    fn new_span(&self, _span: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _span: &tracing::span::Id, _values: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _span: &tracing::span::Id, _follows: &tracing::span::Id) {}
    fn event(&self, _event: &tracing::Event<'_>) {}
    fn enter(&self, _span: &tracing::span::Id) {}
    fn exit(&self, _span: &tracing::span::Id) {}
}

static KEEPER: Once = Once::new();

/// Installs the keeper, once per process.
///
/// A global subscriber can be set once, and nothing else in these test binaries sets one (the
/// daemon's own `logging::init` runs in the binary, and in `tests/panic_log.rs`, which does not
/// use this helper). If some other subscriber got there first, the keeper is skipped: that
/// subscriber's own interest decides the cache from then on.
fn keep_the_interest_cache_permissive() {
    KEEPER.call_once(|| {
        let _ = tracing::subscriber::set_global_default(InterestKeeper);
    });
}

impl LogBuf {
    pub fn install(&self) -> tracing::subscriber::DefaultGuard {
        // The keeper first: the capture's own subscriber decides what the capture collects, and
        // the keeper keeps the interest cache from answering `never` for a callsite another thread
        // reached (class `cause:timing-test`, #45).
        keep_the_interest_cache_permissive();
        let sink = self.clone();
        tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_ansi(false)
                .with_max_level(tracing::Level::TRACE)
                .with_writer(move || sink.clone())
                .finish(),
        )
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap_or_else(|e| e.into_inner())).into_owned()
    }
}

/// The lines every thread of this test binary logs, installed once as the process's global
/// subscriber.
///
/// [`LogBuf::install`] is a scoped subscriber: it sees the thread that called it. A line a spawned
/// task logs (the OpenRGB supervisor replaying a record, the identify ticker) reaches a global
/// subscriber only, which is why a test that reads one uses this instead.
pub fn global_logs() -> LogBuf {
    static GLOBAL: Once = Once::new();
    static SLOT: Mutex<Option<LogBuf>> = Mutex::new(None);
    GLOBAL.call_once(|| {
        let logs = LogBuf::default();
        let sink = logs.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || sink.clone())
            .finish();
        // A global subscriber can be set once. If something else got there first this records
        // nothing, and a test that reads it says so rather than passing.
        let _ = tracing::subscriber::set_global_default(subscriber);
        *SLOT.lock().unwrap_or_else(|e| e.into_inner()) = Some(logs);
    });
    SLOT.lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_default()
}

/// A test engine that records what it was told.
pub struct FakeEngine {
    pub effect_id: Mutex<Option<String>>,
    pub props: Mutex<Props>,
    pub fps: AtomicU32,
    pub power: Mutex<canvas_proto::api::Power>,
    pub brightness: AtomicU32,
    pub warmth: AtomicU32,
    pub white_balance: Mutex<std::collections::HashMap<DeviceId, canvas_proto::color::WhiteBalance>>,
    pub preview: Mutex<Option<Arc<dyn PreviewSink>>>,
    pub sinks: Mutex<BTreeMap<DeviceId, Arc<dyn FrameSink>>>,
    pub input_source: Mutex<Option<Arc<dyn InputSource>>>,
    pub solid_writes: Mutex<Vec<canvas_proto::Rgb8>>,
    pub frames: AtomicU64,
    pub shutdown: AtomicU32,
    pub stats: Mutex<RenderStats>,
    /// The scene the engine was handed (Scenes, 0.14.0): every group, with the id of the
    /// effect it plays and the props it runs with.
    pub scene: Mutex<Vec<(String, Option<String>, Props)>>,
    /// The lights of the scene the engine was last handed, in order: the hardware map the engine
    /// paints.
    pub scene_lights: Mutex<Vec<canvas_proto::scene::Light>>,
    /// Every group's members of the scene the engine was last handed, in group order.
    pub scene_members: Mutex<Vec<Vec<String>>>,
    /// When this is not zero, `set_scene` panics instead of recording the scene.
    pub panic_on_set_scene: AtomicU32,
    /// How many times `set_scene` has panicked: a test waits on this, not on the slot (#282).
    pub set_scene_panics: AtomicU32,
    /// Every `set_group_preview` call, oldest first: the group asked for (`None` stops the
    /// tap) and whether a sink was given. Read it with [`FakeEngine::group_preview_calls`].
    pub group_preview: Mutex<Vec<(Option<String>, bool)>>,
    /// Every group's brightness call, by group id, as last recorded.
    pub group_brightness: Mutex<BTreeMap<String, u8>>,
    /// The sink the last `set_group_preview` call gave (`None` after a stop): a test submits
    /// pictures through it as the engine would.
    pub group_preview_sink: Mutex<Option<Arc<dyn PreviewSink>>>,
    /// The effects on the groups, started, for a test that sets this to `Some`: the real engine
    /// holds them, and a test drives their frames. `None` drops them.
    pub kept: Mutex<Option<BTreeMap<String, Box<dyn Effect>>>>,
}

impl Default for FakeEngine {
    fn default() -> Self {
        Self {
            effect_id: Mutex::new(None),
            props: Mutex::new(Props::new()),
            fps: AtomicU32::new(30),
            power: Mutex::new(canvas_proto::api::Power::Running),
            brightness: AtomicU32::new(100),
            warmth: AtomicU32::new(u32::from(canvas_proto::consts::WARMTH_OFF)),
            white_balance: Mutex::new(std::collections::HashMap::new()),
            preview: Mutex::new(None),
            sinks: Mutex::new(BTreeMap::new()),
            input_source: Mutex::new(None),
            solid_writes: Mutex::new(Vec::new()),
            frames: AtomicU64::new(0),
            shutdown: AtomicU32::new(0),
            stats: Mutex::new(RenderStats::default()),
            scene: Mutex::new(Vec::new()),
            scene_lights: Mutex::new(Vec::new()),
            scene_members: Mutex::new(Vec::new()),
            panic_on_set_scene: AtomicU32::new(0),
            set_scene_panics: AtomicU32::new(0),
            group_preview: Mutex::new(Vec::new()),
            group_brightness: Mutex::new(BTreeMap::new()),
            group_preview_sink: Mutex::new(None),
            kept: Mutex::new(None),
        }
    }
}

impl FakeEngine {
    /// The `(group, sink given)` pair of every `set_group_preview` call so far, oldest first.
    pub fn group_preview_calls(&self) -> Vec<(Option<String>, bool)> {
        self.group_preview.lock().unwrap().clone()
    }
}

impl Engine for FakeEngine {
    fn set_fps(&self, fps: u32) {
        self.fps.store(fps, Ordering::SeqCst);
    }

    fn set_power(&self, power: canvas_proto::api::Power) {
        *self.power.lock().unwrap() = power;
    }

    fn set_brightness(&self, brightness: u8) {
        self.brightness.store(brightness as u32, Ordering::SeqCst);
    }

    fn set_warmth(&self, kelvin: u16) {
        self.warmth.store(u32::from(kelvin), Ordering::SeqCst);
    }

    fn set_white_balance(
        &self,
        balances: std::collections::HashMap<DeviceId, canvas_proto::color::WhiteBalance>,
    ) {
        *self.white_balance.lock().unwrap() = balances;
    }

    fn add_sink(&self, device: DeviceId, sink: Arc<dyn FrameSink>) {
        self.sinks.lock().unwrap().insert(device, sink);
    }

    fn remove_sink(&self, device: &DeviceId) {
        self.sinks.lock().unwrap().remove(device);
    }

    fn set_preview(&self, sink: Option<Arc<dyn PreviewSink>>) {
        *self.preview.lock().unwrap() = sink;
    }

    fn set_input_source(&self, source: Option<Arc<dyn InputSource>>) {
        *self.input_source.lock().unwrap() = source;
    }

    fn write_solid(&self, color: canvas_proto::Rgb8) {
        self.solid_writes.lock().unwrap().push(color);
    }

    fn stats(&self) -> RenderStats {
        self.stats.lock().unwrap().clone()
    }

    // Scenes (0.14.0): the fake records the groups it was handed, and what the first of them
    // plays, so a test reads "what is running" the same way as before the scene mode.
    fn set_scene(
        &self,
        lights: Vec<canvas_proto::scene::Light>,
        _devices: Vec<DeviceInfo>,
        groups: Vec<canvas_proto::EngineGroup>,
        _fade: bool,
    ) {
        // The panic is one-shot: the flag is cleared as it fires, so the daemon's own answer
        // to a failed build (the groups go dark) can be handed to the engine.
        if self.panic_on_set_scene.swap(0, Ordering::SeqCst) != 0 {
            self.set_scene_panics.fetch_add(1, Ordering::SeqCst);
            panic!("the engine panicked on set_scene");
        }
        let members: Vec<Vec<String>> =
            groups.iter().map(|group| group.members.clone()).collect();
        *self.scene_members.lock().unwrap() = members;
        *self.scene_lights.lock().unwrap() = lights;
        let recorded: Vec<(String, Option<String>, Props)> = groups
            .into_iter()
            .map(|group| {
                let id = group.effect.map(|effect| self.hand(&group.id, effect, &group.props));
                (group.id, id, group.props)
            })
            .collect();
        *self.scene.lock().unwrap() = recorded.clone();
        self.publish_running(recorded.first().cloned());
    }

    fn set_group_effect(&self, group: &str, effect: Option<Box<dyn Effect>>, props: &Props) {
        let id = effect.map(|effect| self.hand(group, effect, props));
        let mut scene = self.scene.lock().unwrap();
        // The real engine drops an effect for a group it does not have
        // (`canvas-core/src/engine.rs`: "set_group_effect: no such group in the running scene"),
        // so the fake does the same: a group that is not in the scene is not added to it.
        if let Some(entry) = scene.iter_mut().find(|(held, _, _)| held == group) {
            entry.1 = id.clone();
            entry.2 = props.clone();
        }
        let first = scene.first().cloned();
        drop(scene);
        self.publish_running(first);
    }

    fn set_group_props(&self, group: &str, props: &Props) {
        let mut scene = self.scene.lock().unwrap();
        if let Some(entry) = scene.iter_mut().find(|(held, _, _)| held == group) {
            entry.2 = props.clone();
        }
        let first = scene.first().cloned();
        drop(scene);
        self.publish_running(first);
    }

    fn set_group_brightness(&self, group: &str, brightness: u8) {
        self.group_brightness.lock().unwrap().insert(group.to_string(), brightness);
    }

    fn set_light_preview(&self, _sink: Option<std::sync::Arc<dyn canvas_proto::LightPreviewSink>>) {}

    fn set_group_preview(&self, group: Option<String>, sink: Option<Arc<dyn PreviewSink>>) {
        self.group_preview.lock().unwrap().push((group, sink.is_some()));
        *self.group_preview_sink.lock().unwrap() = sink;
    }

    fn group_states(&self) -> Vec<canvas_proto::GroupState> {
        Vec::new()
    }

    fn shutdown(&self) {
        self.shutdown.store(1, Ordering::SeqCst);
    }
}

impl FakeEngine {
    /// Keeps `effect` on `group` when the test asked for that, and answers its id.
    fn hand(&self, group: &str, mut effect: Box<dyn Effect>, props: &Props) -> String {
        let id = effect.schema().id;
        if let Some(kept) = self.kept.lock().unwrap().as_mut() {
            effect.init(props);
            kept.insert(group.to_string(), effect);
        }
        id
    }

    /// What the first group of the scene plays, as the old layout-mode path reported it.
    fn publish_running(&self, first: Option<(String, Option<String>, Props)>) {
        let (id, props) = match first {
            Some((_, id, props)) => (id, props),
            None => (None, Props::new()),
        };
        *self.effect_id.lock().unwrap() = id;
        *self.props.lock().unwrap() = props;
    }
}

/// One frame a device was given.
pub type Frame = (DeviceId, Vec<canvas_proto::Rgb8>);

/// A test adapter that records the frames it was given.
pub struct FakeAdapter {
    pub connected: Mutex<bool>,
    pub devices: Mutex<Vec<DeviceInfo>>,
    pub frames: std::sync::Arc<Mutex<Vec<Frame>>>,
    /// Every `set_zone_size` call, in order. An `Arc` so a test keeps the log after the adapter
    /// is boxed: `first_run_app_with`'s hook clones the `Arc` before the `App` takes the adapter.
    pub zone_sizes: std::sync::Arc<Mutex<Vec<(DeviceId, u32, u32)>>>,
    /// `set_zone_size` calls that fail once, as a refused resize or a dropped link does. A call
    /// that matches is removed before it is answered.
    pub fail_zone_sizes: Mutex<Vec<(DeviceId, u32, u32)>>,
    pub identified: Mutex<Vec<(DeviceId, u32, u32)>>,
    pub read_back: Mutex<Vec<canvas_proto::Rgb8>>,
}

impl Default for FakeAdapter {
    fn default() -> Self {
        Self {
            connected: Mutex::new(false),
            devices: Mutex::new(Vec::new()),
            frames: Default::default(),
            zone_sizes: std::sync::Arc::new(Mutex::new(Vec::new())),
            fail_zone_sizes: Mutex::new(Vec::new()),
            identified: Mutex::new(Vec::new()),
            read_back: Mutex::new(Vec::new()),
        }
    }
}

impl canvas_adapters::resume::ResumeBehavior for FakeAdapter {
    fn on_resume(&self) -> canvas_adapters::resume::OnResume {
        // A test fake: it holds no mode.
        canvas_adapters::resume::OnResume::NothingToRestore
    }
}

impl canvas_adapters::frame_lane::FrameLane for FakeAdapter {
    fn frame_lane(&self) -> Option<canvas_adapters::openrgb::OpenRgbAdapter> {
        // A test fake: it has no OpenRGB link, so its frames go through the adapter.
        None
    }
}

#[async_trait::async_trait]
impl DeviceAdapter for FakeAdapter {
    fn name(&self) -> &'static str {
        "fake"
    }

    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities {
            resizable_zones: true,
            identify: true,
            hardware_brightness: false,
            needs_elevation: false,
        }
    }

    async fn connect(&mut self) -> Result<(), AdapterError> {
        *self.connected.lock().unwrap() = true;
        Ok(())
    }

    async fn disconnect(&mut self) -> Result<(), AdapterError> {
        *self.connected.lock().unwrap() = false;
        Ok(())
    }

    fn is_connected(&self) -> bool {
        *self.connected.lock().unwrap()
    }

    async fn discover(&mut self) -> Result<Vec<DeviceInfo>, AdapterError> {
        Ok(self.devices.lock().unwrap().clone())
    }

    async fn write_frame(
        &mut self,
        device: &DeviceId,
        colors: &[canvas_proto::Rgb8],
    ) -> Result<(), AdapterError> {
        self.frames.lock().unwrap().push((device.clone(), colors.to_vec()));
        Ok(())
    }

    async fn set_zone_size(
        &mut self,
        device: &DeviceId,
        zone: u32,
        leds: u32,
    ) -> Result<(), AdapterError> {
        self.zone_sizes.lock().unwrap().push((device.clone(), zone, leds));
        // A call the test queued to fail: answer as a refused resize does, and leave the device
        // at its size, so the supervisor's refresh is the thing that retries it.
        let refused = {
            let mut failures = self.fail_zone_sizes.lock().unwrap();
            match failures.iter().position(|(d, z, l)| d == device && *z == zone && *l == leds) {
                Some(index) => {
                    failures.remove(index);
                    true
                }
                None => false,
            }
        };
        if refused {
            return Err(AdapterError::Zone {
                device: device.clone(),
                zone,
                reason: "the test refused this resize".into(),
            });
        }
        // The zone has that many LEDs now, as a real adapter's does: the next discovery
        // reports them.
        let mut devices = self.devices.lock().unwrap();
        if let Some(found) = devices.iter_mut().find(|d| &d.id == device) {
            if let Some(found) = found.zones.iter_mut().find(|z| z.index == zone) {
                found.led_count = leds;
                found.min_leds = leds;
                found.max_leds = leds;
            }
        }
        Ok(())
    }

    async fn identify(&mut self, device: &DeviceId, zone: u32, led: u32) -> Result<(), AdapterError> {
        self.identified.lock().unwrap().push((device.clone(), zone, led));
        Ok(())
    }

    async fn read_back(&mut self, _device: &DeviceId) -> Result<Vec<canvas_proto::Rgb8>, AdapterError> {
        Ok(self.read_back.lock().unwrap().clone())
    }
}

/// A test effect with a schema of its own.
pub struct FakeEffect {
    pub schema: PropertySchema,
    pub updates: AtomicU64,
}

impl FakeEffect {
    pub fn new(id: &str) -> Self {
        Self {
            schema: PropertySchema {
                id: id.to_string(),
                name: id.to_string(),
                description: String::new(),
                needs: Default::default(),
                properties: Vec::new(),
                presets: Vec::new(),
                thumbnail: None,
            },
            updates: AtomicU64::new(0),
        }
    }
}

impl Effect for FakeEffect {
    fn schema(&self) -> PropertySchema {
        self.schema.clone()
    }

    fn init(&mut self, _props: &Props) {}

    fn update(&mut self, _dt: f32, _canvas: &mut Canvas, _inputs: &canvas_proto::traits::Inputs) {
        self.updates.fetch_add(1, Ordering::SeqCst);
    }
}

/// An input source with fixed values.
pub struct FakeInputs {
    pub screen: Option<Arc<ScreenFrame>>,
    pub audio: Option<Arc<AudioSpectrum>>,
}

impl FakeInputs {
    pub fn empty() -> Self {
        Self { screen: None, audio: None }
    }
}

impl InputSource for FakeInputs {
    fn screen(&self) -> Option<Arc<ScreenFrame>> {
        self.screen.clone()
    }

    fn audio(&self) -> Option<Arc<AudioSpectrum>> {
        self.audio.clone()
    }
}

/// The lights and scenes of a daemon with one light and one group playing `effect`: the prior
/// a draft takes over from (Scenes, 0.14.0: the prior is the active scene).
pub fn a_scene(
    effect: &str,
    props: &Props,
) -> (canvas_proto::scene::LightsFile, canvas_proto::scene::ScenesFile) {
    let light = canvas_proto::scene::Light {
        id: "fake:x#z0".into(),
        device_id: DeviceId("fake:x".into()),
        zone_index: 0,
        leds: None,
        name: None,
        arrangement: canvas_proto::scene::Arrangement::Strip,
        reversed: false,
        kind: None,
        copies: None,
        first_led: None,
        extra: Default::default(),
    };
    let lights = canvas_proto::scene::LightsFile {
        chains: Vec::new(),
        schema_version: canvas_proto::scene::LIGHTS_SCHEMA,
        lights: vec![light],
        extra: Default::default(),
    };
    let scenes = canvas_proto::scene::ScenesFile {
        schema_version: canvas_proto::scene::SCENES_SCHEMA,
        active: "everything".into(),
        scenes: vec![canvas_proto::scene::Scene {
            id: "everything".into(),
            name: "Everything".into(),
            rev: 1,
            groups: vec![canvas_proto::scene::Group {
                id: "g".into(),
                name: "Everything".into(),
                members: vec!["fake:x#z0".into()],
                plays: canvas_proto::scene::Plays::Effect {
                    effect: effect.to_string(),
                    props: props.clone(),
                },
                mode: canvas_proto::scene::GroupMode::FlowAcross,
                brightness: 100,
                sequence: None,
                extra: Default::default(),
            }],
            extra: Default::default(),
        }],
        extra: Default::default(),
    };
    (lights, scenes)
}

/// A device with one zone.
pub fn device(name: &str, kind: canvas_proto::device::DeviceKind, leds: u32) -> DeviceInfo {
    DeviceInfo {
        id: DeviceId(format!("fake:{name}")),
        name: name.to_string(),
        vendor: "fake".to_string(),
        kind,
        adapter: "fake".to_string(),
        adapter_index: 0,
        serial: name.to_string(),
        location: String::new(),
        zones: vec![ZoneInfo {
            index: 0,
            name: "Zone 1".to_string(),
            kind: ZoneKind::Linear,
            led_count: leds,
            min_leds: 1,
            max_leds: 512,
            resizable: true,
        }],
        connected: true,
    }
}

/// The engine settings the daemon starts with.
pub fn engine_settings() -> EngineSettings {
    EngineSettings {
        fps: 30,
        power: canvas_proto::api::Power::Running,
        brightness: 100,
        warmth: canvas_proto::consts::WARMTH_OFF,
    }
}

/// What a [`FakeDisplay`] was asked to do, and what it did. Tests set the `found`, `fail_*` and
/// `refuse_at` knobs before the call under test and read the counters after it.
#[derive(Debug, Default)]
pub struct DisplayLog {
    /// The displays the enumeration reports.
    pub found: Vec<canvas_proto::display::DisplayInfo>,
    pub connected: bool,
    pub connects: u32,
    pub disconnects: u32,
    pub discovers: u32,
    /// Accepted writes only, in order.
    pub writes: Vec<(DeviceId, canvas_proto::display::DisplayValue)>,
    /// Makes this many connects fail.
    pub fail_connect: u32,
    /// Makes this many writes fail. A failed write drops the connection, as the CHIONE does.
    pub fail_write: u32,
    /// Refuses a value at or above this. A refusal keeps the connection and writes nothing.
    pub refuse_at: Option<f32>,
}

/// A numeric display that records everything. Never opens a device.
pub struct FakeDisplay(pub std::sync::Arc<Mutex<DisplayLog>>);

/// The CHIONE as the enumeration reports it.
pub fn chione_info() -> canvas_proto::display::DisplayInfo {
    canvas_proto::display::DisplayInfo {
        id: DeviceId("chione:1b80:b53c".into()),
        name: "GAMDIAS CHIONE Digital Display".into(),
        digits: 4,
        max_decimals: 1,
        modes: vec![
            canvas_proto::display::DisplayMode::Temperature,
            canvas_proto::display::DisplayMode::FanRpm,
        ],
        connected: false,
        blocked_by: None,
    }
}

impl canvas_adapters::resume::ResumeBehavior for FakeDisplay {
    fn on_resume(&self) -> canvas_adapters::resume::OnResume {
        // A test fake: it holds no mode.
        canvas_adapters::resume::OnResume::NothingToRestore
    }
}

#[async_trait::async_trait]
impl canvas_proto::traits::NumericDisplayAdapter for FakeDisplay {
    fn name(&self) -> &'static str {
        "fake-display"
    }

    async fn connect(&mut self) -> Result<(), AdapterError> {
        let mut log = self.0.lock().unwrap();
        log.connects += 1;
        if log.fail_connect > 0 {
            log.fail_connect -= 1;
            return Err(AdapterError::Io(std::io::Error::new(std::io::ErrorKind::TimedOut, "no reply")));
        }
        if log.found.is_empty() {
            return Err(AdapterError::NotConnected);
        }
        log.connected = true;
        Ok(())
    }

    async fn disconnect(&mut self) -> Result<(), AdapterError> {
        let mut log = self.0.lock().unwrap();
        log.disconnects += 1;
        log.connected = false;
        Ok(())
    }

    fn is_connected(&self) -> bool {
        self.0.lock().unwrap().connected
    }

    async fn discover(&mut self) -> Result<Vec<canvas_proto::display::DisplayInfo>, AdapterError> {
        let mut log = self.0.lock().unwrap();
        log.discovers += 1;
        Ok(log.found.clone())
    }

    async fn write_value(
        &mut self,
        device: &DeviceId,
        value: &canvas_proto::display::DisplayValue,
    ) -> Result<(), AdapterError> {
        let mut log = self.0.lock().unwrap();
        if !log.connected {
            return Err(AdapterError::NotConnected);
        }
        if log.fail_write > 0 {
            log.fail_write -= 1;
            log.connected = false;
            return Err(AdapterError::Io(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "write failed")));
        }
        if let (Some(at), Some(v)) = (log.refuse_at, value.value) {
            if v >= at {
                return Err(AdapterError::Protocol(format!("{v} does not fit four digits")));
            }
        }
        log.writes.push((device.clone(), *value));
        Ok(())
    }

    fn write_interval_ms(&self) -> u32 {
        250
    }
}

/// What a [`FakePeripheral`] was asked to do, and what it did. The tests read the counters to
/// check that the daemon opened nothing it was not told to.
#[derive(Debug, Clone)]
pub struct PeripheralLog {
    /// The peripherals the enumeration reports. Empty means the device is not plugged in.
    pub found: Vec<PeripheralInfo>,
    pub connected: bool,
    pub connects: u32,
    pub disconnects: u32,
    pub discovers: u32,
    pub describes: u32,
    /// The reads that were answered.
    pub reads: u32,
    /// The writes that were accepted, in order.
    pub writes: Vec<Props>,
    /// Whether the adapter may write. The daemon turns it with the saved access.
    pub writes_enabled: bool,
    /// The values a read returns.
    pub values: Props,
    /// The schema the fake describes.
    pub schema: PeripheralSchema,
    /// The stages a read reports through the sink, in order. Empty: the fake reports none.
    pub stages: Vec<ReadProgress>,
    /// Where the daemon asked the read to report (`set_read_sink`).
    pub sink: SinkSlot,
    /// When set, a read stops after each reported stage until the test lets it go on.
    pub gate: Option<StageGate>,
    /// The gate also holds `connect`, so the "opening" stage can be looked at.
    pub gate_connect: bool,
    /// Makes this many reads fail (after they reported their stages), as a pulled cable does.
    pub fail_read: u32,
    /// A key the device changes by itself when anything is written (as the X6 forces a
    /// brightness): the device's own values change, and the adapter reports it back.
    pub side_effect: Option<(String, PropValue)>,
    /// Makes the enumeration fail, as a HID scan that errors does.
    pub fail_discover: bool,
    /// Makes this many writes fail with an I/O error (a cable pulled mid-write).
    pub fail_write: u32,
    /// Makes this many connects fail with an I/O error (a device that will not open).
    pub fail_connect: u32,
    /// Makes this many disconnects fail with an I/O error (a device that will not close).
    pub fail_disconnect: u32,
    /// Holds a write on its own task, as a real adapter's blocking write does, so the write
    /// finishes on the device even if its caller goes away.
    pub write_gate: Option<StageGate>,
    /// A person-written refusal from the adapter, sent back on the next write before any bytes
    /// reach the device. The adapter's own refusal is already in words (#572).
    pub write_refusal: Option<String>,
    /// The battery the fake's input reports carry, for `Peripheral::battery` (#566).
    pub battery: Option<(Option<u8>, bool)>,
    /// How many times the hub asked the fake for its battery.
    pub battery_reads: u32,
}

/// The sink the daemon gave the fake. `ReadSink` has no `Debug`, so the log holds it in here.
#[derive(Clone, Default)]
pub struct SinkSlot(pub Option<canvas_adapters::ReadSink>);

impl std::fmt::Debug for SinkSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SinkSlot({})", if self.0.is_some() { "set" } else { "none" })
    }
}

/// Holds a read between its stages so a test can look at the stage while the read is open: the
/// read sends on `reached` after each stage and waits for a permit on `go`.
#[derive(Clone, Debug)]
pub struct StageGate {
    pub reached: tokio::sync::mpsc::UnboundedSender<()>,
    pub go: Arc<tokio::sync::Semaphore>,
}

/// The id of the fake peripheral.
pub fn fake_peripheral_id() -> DeviceId {
    DeviceId("fake-peripheral:0001:0001".into())
}

/// The schema of the fake peripheral: two DPI stages, a colour and a read-only profile.
pub fn fake_peripheral_schema(device: &DeviceId) -> PeripheralSchema {
    PeripheralSchema {
        device: device.clone(),
        kind: PeripheralKind::Mouse,
        sections: vec![PeripheralSection {
            id: "dpi".into(),
            title: "DPI".into(),
            properties: vec![
                PropertyDef {
                    key: "dpi-stage-1".into(),
                    label: "DPI stage 1".into(),
                    kind: PropKind::Number { min: 100.0, max: 20000.0, step: 50.0, default: 800.0 },
                },
                PropertyDef {
                    key: "dpi-stage-2".into(),
                    label: "DPI stage 2".into(),
                    kind: PropKind::Number { min: 100.0, max: 20000.0, step: 50.0, default: 1600.0 },
                },
                PropertyDef {
                    key: "led-colour".into(),
                    label: "LED color".into(),
                    kind: PropKind::Color { default: canvas_proto::Rgb8::new(0xEF, 0x3F, 0xFF) },
                },
                PropertyDef {
                    key: "profile".into(),
                    label: "Profile".into(),
                    kind: PropKind::Choice { options: vec!["1".into(), "2".into()], default: "1".into() },
                },
            ],
        }],
        read_only: vec!["profile".into()],
        unreported: vec!["lift-off".into()],
    }
}

/// A peripheral that records everything. It never opens a device.
#[derive(Clone)]
pub struct FakePeripheral(pub Arc<Mutex<PeripheralLog>>);

impl Default for FakePeripheral {
    fn default() -> Self {
        let device = fake_peripheral_id();
        let schema = fake_peripheral_schema(&device);
        let found = vec![PeripheralInfo {
            battery: None,
            charging: None,
            settings_rev: 0,
            id: device.clone(),
            name: "Fake Mouse".into(),
            vendor: "Fake".into(),
            kind: PeripheralKind::Mouse,
            adapter: "fake-peripheral".into(),
            serial: String::new(),
            location: "hid:0001:0001:usage0b".into(),
            connected: false,
            connection: None,
            connections: Vec::new(),
        }];
        let mut values = Props::new();
        values.insert("dpi-stage-1".into(), PropValue::Number(800.0));
        values.insert("dpi-stage-2".into(), PropValue::Number(1600.0));
        values.insert("led-colour".into(), PropValue::Color(canvas_proto::Rgb8::new(0xEF, 0x3F, 0xFF)));
        Self(Arc::new(Mutex::new(PeripheralLog {
            found,
            connected: false,
            connects: 0,
            disconnects: 0,
            discovers: 0,
            describes: 0,
            reads: 0,
            writes: Vec::new(),
            writes_enabled: false,
            values,
            schema,
            stages: Vec::new(),
            sink: SinkSlot(None),
            gate: None,
            gate_connect: false,
            fail_read: 0,
            side_effect: None,
            fail_discover: false,
            fail_write: 0,
            fail_connect: 0,
            fail_disconnect: 0,
            write_gate: None,
            write_refusal: None,
            battery: None,
            battery_reads: 0,
        })))
    }
}

impl FakePeripheral {
    /// The id of the fake device.
    pub fn id(&self) -> DeviceId {
        self.0.lock().unwrap().schema.device.clone()
    }

    /// What the fake was asked to do.
    pub fn log(&self) -> PeripheralLog {
        self.0.lock().unwrap().clone()
    }

    /// The write itself, without a hold: validated, recorded and merged as the hub expects.
    async fn write_now(&mut self, device: &DeviceId, props: &Props) -> Result<Props, AdapterError> {
        canvas_proto::traits::PeripheralAdapter::write_settings(self, device, props).await?;
        let mut effective = props.clone();
        if let Some((key, value)) = self.0.lock().unwrap().side_effect.clone() {
            effective.insert(key, value);
        }
        Ok(effective)
    }
}

/// Checks a value against its kind, the way the real adapters do.
fn check_prop_value(def: &PropertyDef, value: &PropValue) -> Result<(), AdapterError> {
    let wrong = |_value: &PropValue| {
        AdapterError::Protocol(format!(
            "{} does not take that kind of value. Pick another value.",
            def.label
        ))
    };
    match (&def.kind, value) {
        (PropKind::Number { min, max, .. }, PropValue::Number(number)) => {
            if number < min || number > max {
                return Err(AdapterError::Protocol(format!(
                    "{} is {number}; it takes {min} to {max}.",
                    def.label
                )));
            }
            Ok(())
        }
        (PropKind::Number { .. }, other) => Err(wrong(other)),
        (PropKind::Bool { .. }, PropValue::Bool(_)) => Ok(()),
        (PropKind::Bool { .. }, other) => Err(wrong(other)),
        (PropKind::Choice { options, .. }, PropValue::Choice(choice)) => {
            if !options.contains(choice) {
                return Err(AdapterError::Protocol(format!(
                    "{} does not offer that option. Pick one the page offers.",
                    def.label
                )));
            }
            Ok(())
        }
        (PropKind::Choice { .. }, other) => Err(wrong(other)),
        (PropKind::Color { .. }, PropValue::Color(_)) => Ok(()),
        (PropKind::Color { .. }, other) => Err(wrong(other)),
        (PropKind::Hue { .. }, PropValue::Hue(hue)) => {
            if !(0.0..=360.0).contains(hue) {
                return Err(AdapterError::Protocol(format!(
                    "{} takes a hue from 0 to 360.",
                    def.label
                )));
            }
            Ok(())
        }
        (PropKind::Hue { .. }, other) => Err(wrong(other)),
        (PropKind::Angle { .. }, PropValue::Angle(angle)) => {
            if !(0.0..=360.0).contains(angle) {
                return Err(AdapterError::Protocol(format!(
                    "{} takes an angle from 0 to 360.",
                    def.label
                )));
            }
            Ok(())
        }
        (PropKind::Angle { .. }, other) => Err(wrong(other)),
    }
}

impl canvas_adapters::resume::ResumeBehavior for FakePeripheral {
    fn on_resume(&self) -> canvas_adapters::resume::OnResume {
        // A test fake: it holds no mode.
        canvas_adapters::resume::OnResume::NothingToRestore
    }
}

#[async_trait::async_trait]
impl canvas_proto::traits::PeripheralAdapter for FakePeripheral {
    fn name(&self) -> &'static str {
        "fake-peripheral"
    }

    async fn connect(&mut self) -> Result<(), AdapterError> {
        // A gated connect stops like a slow open does, so a test can look at the "opening" stage.
        let gate = {
            let log = self.0.lock().unwrap();
            if log.gate_connect { log.gate.clone() } else { None }
        };
        if let Some(gate) = gate {
            let _ = gate.reached.send(());
            gate.go.acquire().await.expect("the gate stays open").forget();
        }
        let mut log = self.0.lock().unwrap();
        log.connects += 1;
        if log.fail_connect > 0 {
            log.fail_connect -= 1;
            return Err(AdapterError::Io(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "the device did not open",
            )));
        }
        log.connected = true;
        Ok(())
    }

    async fn disconnect(&mut self) -> Result<(), AdapterError> {
        let mut log = self.0.lock().unwrap();
        log.disconnects += 1;
        if log.fail_disconnect > 0 {
            log.fail_disconnect -= 1;
            return Err(AdapterError::Io(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "the device did not close",
            )));
        }
        log.connected = false;
        Ok(())
    }

    fn is_connected(&self) -> bool {
        self.0.lock().unwrap().connected
    }

    async fn discover(&mut self) -> Result<Vec<PeripheralInfo>, AdapterError> {
        let mut log = self.0.lock().unwrap();
        log.discovers += 1;
        if log.fail_discover {
            return Err(AdapterError::Io(std::io::Error::other("scan failed")));
        }
        Ok(log.found.clone())
    }

    async fn describe(&mut self, device: &DeviceId) -> Result<PeripheralSchema, AdapterError> {
        let mut log = self.0.lock().unwrap();
        log.describes += 1;
        if &log.schema.device != device {
            return Err(AdapterError::UnknownDevice(device.clone()));
        }
        Ok(log.schema.clone())
    }

    async fn read_settings(&mut self, device: &DeviceId) -> Result<Props, AdapterError> {
        let (stages, sink, gate) = {
            let mut log = self.0.lock().unwrap();
            if &log.schema.device != device {
                return Err(AdapterError::UnknownDevice(device.clone()));
            }
            if !log.connected {
                return Err(AdapterError::NotConnected);
            }
            log.reads += 1;
            (log.stages.clone(), log.sink.0.clone(), log.gate.clone())
        };
        // The way the real adapter does it: report each stage, and carry on.
        for stage in stages {
            if let Some(sink) = &sink {
                sink(stage);
            }
            if let Some(gate) = &gate {
                let _ = gate.reached.send(());
                gate.go.acquire().await.expect("the gate stays open").forget();
            }
        }
        let mut log = self.0.lock().unwrap();
        if log.fail_read > 0 {
            log.fail_read -= 1;
            return Err(AdapterError::Io(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "read failed")));
        }
        Ok(log.values.clone())
    }

    async fn write_settings(&mut self, device: &DeviceId, props: &Props) -> Result<(), AdapterError> {
        let mut log = self.0.lock().unwrap();
        if &log.schema.device != device {
            return Err(AdapterError::UnknownDevice(device.clone()));
        }
        if !log.writes_enabled {
            return Err(AdapterError::Unsupported(
                "Changes are off for this device. Turn on Change first.",
            ));
        }
        if props.is_empty() {
            return Ok(());
        }
        // The adapters' own validation: an unknown key, a read-only key or a value out of
        // range is refused, and nothing is sent.
        for (key, value) in props {
            let Some(def) = log.schema.property(key) else {
                return Err(AdapterError::Protocol(
                    "This device has no setting with that name. Pick one the page offers.".to_string(),
                ));
            };
            if !log.schema.is_writable(key) {
                return Err(AdapterError::Protocol(format!("{} cannot be changed.", def.label)));
            }
            check_prop_value(def, value)?;
        }
        if let Some(words) = log.write_refusal.take() {
            return Err(AdapterError::Protocol(words));
        }
        if log.fail_write > 0 {
            log.fail_write -= 1;
            return Err(AdapterError::Io(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "write failed")));
        }
        log.writes.push(props.clone());
        // The device's own values follow what was written, and its side effect.
        for (key, value) in props {
            log.values.insert(key.clone(), value.clone());
        }
        if let Some((key, value)) = log.side_effect.clone() {
            log.values.insert(key, value);
        }
        Ok(())
    }

    fn writes_enabled(&self) -> bool {
        self.0.lock().unwrap().writes_enabled
    }
}

#[async_trait::async_trait]
impl canvas_daemon::peripherals::Peripheral for FakePeripheral {
    async fn battery(&mut self) -> Option<(Option<u8>, bool)> {
        let mut log = self.0.lock().unwrap();
        log.battery_reads += 1;
        log.battery
    }

    /// Only the check a dry run makes: this fake has no profile to write (#1172).
    async fn create_profile(
        &mut self,
        device: &DeviceId,
        _backup_path: &std::path::Path,
        dry_run: bool,
    ) -> Result<String, AdapterError> {
        if &self.0.lock().unwrap().schema.device != device {
            return Err(AdapterError::UnknownDevice(device.clone()));
        }
        if !dry_run {
            return Err(AdapterError::Unsupported("the fake peripheral writes no profile"));
        }
        Ok("DInput".to_string())
    }

    async fn write_effective(&mut self, device: &DeviceId, props: &Props) -> Result<Props, AdapterError> {
        let gate = self.0.lock().unwrap().write_gate.clone();
        let Some(gate) = gate else {
            return self.write_now(device, props).await;
        };
        // A real adapter's write runs on a thread that outlives a dropped caller; the hold is
        // outside the future the hub awaits, so the same is true here.
        let mut writer = self.clone();
        let device = device.clone();
        let props = props.clone();
        let (done, answer) = tokio::sync::oneshot::channel();
        tokio::spawn(async move {
            let _ = gate.reached.send(());
            let _ = gate.go.acquire().await;
            let result = writer.write_now(&device, &props).await;
            let _ = done.send(result);
        });
        answer.await.map_err(|_| AdapterError::NotConnected)?
    }

    fn set_config_writes(&mut self, on: bool) {
        self.0.lock().unwrap().writes_enabled = on;
    }

    fn set_read_sink(&mut self, sink: Option<canvas_adapters::ReadSink>) {
        self.0.lock().unwrap().sink = SinkSlot(sink);
    }
}

// ---------------------------------------------------------------- an in-memory server

/// The way into an in-memory server: each [`MemoryServer::connect`] is one connection.
///
/// A test that drives a real HTTP/WebSocket handshake needs hyper's connection code, not the
/// operating system's network stack. A loopback socket gave the test the stack's own faults:
/// on a loaded PC a connect timed out (`10060`) and a read was reset (`10054`) with the server
/// untouched (#194, `cause:timing-test`). A `tokio::io::duplex` pair runs the same hyper code
/// with nothing between the two ends to drop a packet.
pub struct MemoryServer {
    connections: tokio::sync::mpsc::UnboundedSender<tokio::io::DuplexStream>,
}

impl MemoryServer {
    /// Opens a connection: the returned end is the client's, and the server has the other.
    pub fn connect(&self) -> tokio::io::DuplexStream {
        self.connect_with_buffer(64 * 1024)
    }

    /// Like [`MemoryServer::connect`] with a pipe that holds only `bytes` each way: a client that
    /// stops reading then blocks the server's sends after a few frames.
    pub fn connect_with_buffer(&self, bytes: usize) -> tokio::io::DuplexStream {
        let (client, server) = tokio::io::duplex(bytes);
        self.connections
            .send(server)
            .expect("the in-memory server is serving");
        client
    }
}

/// The server's side: it hands `axum::serve` each duplex end as a connection.
struct MemoryListener {
    incoming: tokio::sync::mpsc::UnboundedReceiver<tokio::io::DuplexStream>,
}

impl axum::serve::Listener for MemoryListener {
    type Io = tokio::io::DuplexStream;
    type Addr = ();

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.incoming.recv().await {
            Some(io) => (io, ()),
            // The server handle is gone: nothing more will connect.
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        Ok(())
    }
}

/// Serves `router` over in-memory connections, on the current runtime.
pub fn serve_in_memory(router: axum::Router) -> MemoryServer {
    let (connections, incoming) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        let _ = axum::serve(MemoryListener { incoming }, router).await;
    });
    MemoryServer { connections }
}
