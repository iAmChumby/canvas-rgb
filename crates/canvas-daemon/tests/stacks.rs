//! Effect stacks (D95.6, tests 1–9 and 12–14).
//!
//! Everything here runs on the fakes: the daemon's state is built from `common`, no test binds
//! the API's port, and the compositor is driven by hand with an injected clock and fake effects,
//! so a 250 ms hold is checked without waiting.

use crate::common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_daemon::api;
use canvas_daemon::stack::{
    self, blend_pixel, html_budget, AreaMap, AreaMaps, Clock, LeafBuilder, LiveMap, StackEffect,
};
use canvas_daemon::state::App;
use canvas_proto::api::{routes, StackLayerState};
use canvas_proto::config::EFFECTS_FILE;
use canvas_proto::device::{DeviceId, DeviceInfo, DeviceKind, ZoneInfo, ZoneKind};
use canvas_proto::layout::SamplingMode;
use canvas_proto::props::{InputNeeds, Props, PropertySchema};
use canvas_proto::stack::{BlendMode, LayerArea, LayerMask, MaskSource, Stack, StackLayer, STACKS_FILE};
use canvas_proto::traits::{Canvas, Effect, Inputs, LightLeds, StripRead};
use common::{FakeAdapter, FakeEngine};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tower::ServiceExt;

/// The token the tests use.
const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// A valid HTML effect: it parses, draws and moves. The same one the import tests use.
const VALID_HTML: &str = r##"<head>
  <title>Spark</title>
  <meta description="A test effect." />
  <meta property="speed" label="Speed" type="number" min="0" max="100" default="10" />
</head>
<body><canvas id="stage" width="320" height="200"></canvas></body>
<script>
  var c = document.getElementById("stage");
  var ctx = c.getContext("2d");
  var x = 0;
  function draw() {
    ctx.fillStyle = "#101020";
    ctx.fillRect(0, 0, 320, 200);
    ctx.fillStyle = "#ffcc00";
    ctx.fillRect(x, 40, 30, 30);
    x = (x + 3) % 300;
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;

// ---------------------------------------------------------------- the harness

/// A temporary directory that is removed when it is dropped.
struct TempHome {
    path: PathBuf,
}

impl TempHome {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "canvas-rgb-stacks-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("the temp directory is created");
        Self { path }
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// The router, the state and the temporary home the tests share.
struct Harness {
    router: axum::Router,
    app: Arc<App>,
    engine: Arc<FakeEngine>,
    /// The second engine a stack preview runs on, installed as a fake.
    preview_engine: Arc<FakeEngine>,
    home: TempHome,
    folder: PathBuf,
    /// The draft lease's clock, which a test moves by hand.
    draft_clock: LeaseClock,
}

/// Builds the daemon on a temporary home, with the user effects the test gives (or the real
/// ones). `stacks.json` may be written into the home before this, so a load path can be tested
/// exactly as a start sees it.
fn build(tag: &str) -> Harness {
    build_with(tag, None)
}

fn build_with(tag: &str, user: Option<Arc<canvas_daemon::user_effects::UserEffects>>) -> Harness {
    harness_in(TempHome::new(tag), user, None, None)
}

/// The daemon whose thumbnails cache is the one the test gives: a test that waits out the retry
/// interval of a tile render that ran past its budget uses a short one.
fn build_with_cache(
    tag: &str,
    user: Option<Arc<canvas_daemon::user_effects::UserEffects>>,
    cache: canvas_daemon::thumbnail::ThumbnailCache,
) -> Harness {
    harness_in(TempHome::new(tag), user, None, Some(cache))
}

/// The daemon whose draft route builds with `builder` instead of the real HTML builder: a test
/// that counts a draft's builds, or makes one panic.
fn build_with_draft(tag: &str, builder: canvas_daemon::user_effects::Builder) -> Harness {
    harness_in(TempHome::new(tag), None, Some(builder), None)
}

/// The daemon on a home a test wrote first (a hand-written or corrupt `stacks.json`).
fn harness_at(home: TempHome) -> Harness {
    harness_in(home, None, None, None)
}

fn harness_in(
    home: TempHome,
    user: Option<Arc<canvas_daemon::user_effects::UserEffects>>,
    draft_builder: Option<canvas_daemon::user_effects::Builder>,
    thumbnails: Option<canvas_daemon::thumbnail::ThumbnailCache>,
) -> Harness {
    let folder = home.path.join("effects");
    std::fs::create_dir_all(&folder).expect("the effects folder is created");
    let store = canvas_daemon::storage::Store::at(&home.path);
    let mut store = store;
    // The scene a draft takes over from (Scenes, 0.14.0: the prior is the active scene) and
    // the light it holds.
    let (lights, scenes) = common::a_scene("solid", &Props::new());
    store.lights = lights;
    store.scenes = scenes;
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        store,
        engine.clone(),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    // The tests write effects here, never into the owner's folder.
    app.effects_dir = folder.clone();
    if let Some(user) = user {
        app.user_effects = user;
    }
    if let Some(thumbnails) = thumbnails {
        app.thumbnails = thumbnails;
    }
    app.user_effects.rescan(&folder);
    // The preview engine is a fake, so a test reads its sinks, rate and layout directly.
    let preview_engine = Arc::new(FakeEngine::default());
    app.stack_preview.install_engine(preview_engine.clone());
    // A stack draft's lease is measured on a clock the test moves, never the wall clock.
    let draft_clock = LeaseClock::new();
    app.draft = match draft_builder {
        Some(builder) => canvas_daemon::draft::Draft::with_builder(draft_clock.clock(), builder),
        None => canvas_daemon::draft::Draft::with_clock(draft_clock.clock()),
    };
    let app = Arc::new(app);
    Harness {
        router: api::router(app.clone()),
        app,
        engine,
        preview_engine,
        home,
        folder,
        draft_clock,
    }
}

/// A request with the token.
fn request(method: &str, path: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .header("host", "127.0.0.1:9430")
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .expect("the request builds")
}

/// A request with a body.
fn request_with_body(method: &str, path: &str, body: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .header("host", "127.0.0.1:9430")
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .expect("the request builds")
}

/// The body of a response, as JSON.
async fn json(response: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .expect("the body is bounded");
    serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null)
}

/// The path of one stack, with everything a URI may not carry escaped (a space, a control
/// character). Axum decodes `%XX` back before the handler sees the id.
fn stack_path(id: &str) -> String {
    let mut out = String::from("/api/v1/stacks/");
    for byte in id.bytes() {
        let plain = byte.is_ascii_alphanumeric()
            || matches!(byte, b'-' | b'.' | b'_' | b'~' | b':');
        if plain {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

async fn put_stack(harness: &Harness, stack: &Stack) -> StatusCode {
    let body = serde_json::to_string(stack).expect("a stack writes");
    harness
        .router
        .clone()
        .oneshot(request_with_body("PUT", &stack_path(&stack.id), &body))
        .await
        .expect("the router answers")
        .status()
}

/// A PUT to the stack preview route.
async fn put_preview(
    harness: &Harness,
    stack: &Stack,
    epoch: &str,
    seq: u64,
) -> axum::response::Response {
    let body = serde_json::json!({ "stack": stack, "epoch": epoch, "seq": seq }).to_string();
    harness
        .router
        .clone()
        .oneshot(request_with_body("PUT", routes::STACK_PREVIEW, &body))
        .await
        .expect("the router answers")
}

/// The body of a stack draft PUT.
fn stack_draft_body(stack: &Stack, epoch: &str, seq: u64) -> String {
    serde_json::json!({
        "stack": stack,
        "epoch": epoch,
        "seq": seq,
        "props": {},
    })
    .to_string()
}

/// A PUT to the draft route with a stack body.
async fn put_stack_draft(
    harness: &Harness,
    stack: &Stack,
    epoch: &str,
    seq: u64,
) -> axum::response::Response {
    put_stack_draft_router(harness.router.clone(), stack, epoch, seq).await
}

/// [`put_stack_draft`] on a router the caller owns, so a test can spawn it.
async fn put_stack_draft_router(
    router: axum::Router,
    stack: &Stack,
    epoch: &str,
    seq: u64,
) -> axum::response::Response {
    let body = stack_draft_body(stack, epoch, seq);
    router
        .oneshot(request_with_body("PUT", routes::EFFECT_DRAFT, &body))
        .await
        .expect("the router answers")
}

/// A temporary in-memory server for the preview WebSockets: no port, no operating-system
/// network stack. A loopback socket gave these tests the stack's own faults (a connect that timed
/// out, a read that was reset) on a loaded PC (#194, `cause:timing-test`).
fn serve(router: axum::Router) -> common::MemoryServer {
    common::serve_in_memory(router)
}

/// Opens a preview WebSocket and returns it once the 101 is read. The token rides in the
/// query, as a browser's must.
async fn open_preview_socket(
    server: &common::MemoryServer,
    extra_query: &str,
) -> tokio::io::DuplexStream {
    open_preview_socket_with_buffer(server, extra_query, None).await
}

async fn open_preview_socket_with_buffer(
    server: &common::MemoryServer,
    extra_query: &str,
    buffer: Option<usize>,
) -> tokio::io::DuplexStream {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = match buffer {
        Some(bytes) => server.connect_with_buffer(bytes),
        None => server.connect(),
    };
    let request = format!(
        "GET {}?token={TOKEN}{extra_query} HTTP/1.1\r\nHost: 127.0.0.1:9430\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
        routes::PREVIEW
    );
    stream
        .write_all(request.as_bytes())
        .await
        .expect("the handshake is written");
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        stream.read_exact(&mut byte).await.expect("the answer is read");
        head.push(byte[0]);
        if head.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    assert!(head.contains("101"), "the socket opened: {head}");
    stream
}

/// Reads one server binary message (the server's frames are unmasked).
async fn read_binary_message(stream: &mut tokio::io::DuplexStream) -> Vec<u8> {
    use tokio::io::AsyncReadExt;
    let mut header = [0u8; 2];
    stream
        .read_exact(&mut header)
        .await
        .expect("a frame header is read");
    assert_eq!(header[0] & 0x0f, 0x2, "a binary frame");
    assert_eq!(header[1] & 0x80, 0, "a server frame is unmasked");
    let mut len = u64::from(header[1] & 0x7f);
    if len == 126 {
        let mut extended = [0u8; 2];
        stream.read_exact(&mut extended).await.expect("the length");
        len = u64::from(u16::from_be_bytes(extended));
    } else if len == 127 {
        let mut extended = [0u8; 8];
        stream.read_exact(&mut extended).await.expect("the length");
        len = u64::from_be_bytes(extended);
    }
    let mut payload = vec![0u8; len as usize];
    stream
        .read_exact(&mut payload)
        .await
        .expect("the payload is read");
    payload
}

/// Waits (without a sleep) until the engine has a preview sink, then takes it.
async fn preview_sink(engine: &FakeEngine) -> Arc<dyn canvas_proto::traits::PreviewSink> {
    for _ in 0..2_000 {
        if let Some(sink) = engine.preview.lock().unwrap().clone() {
            return sink;
        }
        tokio::task::yield_now().await;
    }
    panic!("the preview sink was never registered");
}

/// A one-frame submit, so the socket has something to forward.
fn submit_frame(sink: &Arc<dyn canvas_proto::traits::PreviewSink>, rgb: &[u8]) {
    sink.submit(2, 1, rgb.to_vec());
}

// ---------------------------------------------------------------- stack and layer builders

fn layer(id: &str, effect: &str) -> StackLayer {
    StackLayer {
        id: id.to_string(),
        name: format!("Layer {id}"),
        effect: effect.to_string(),
        props: Props::new(),
        area: LayerArea::Canvas,
        blend: BlendMode::Normal,
        opacity: 100,
        visible: true,
        mask: None,
        extra: Default::default(),
    }
}

fn with_area(mut layer: StackLayer, area: LayerArea) -> StackLayer {
    layer.area = area;
    layer
}

fn stack(id: &str, layers: Vec<StackLayer>) -> Stack {
    Stack { rev: 0, id: id.to_string(), layers , extra: Default::default() }
}

/// A clock the tests move by hand: `Instant` plus a millisecond offset.
#[derive(Clone)]
struct ManualClock {
    at: Arc<Mutex<Instant>>,
}

impl ManualClock {
    fn new() -> Self {
        Self { at: Arc::new(Mutex::new(Instant::now())) }
    }

    fn now(&self) -> Instant {
        *self.at.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn advance_ms(&self, ms: u64) {
        let mut at = self.at.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *at += Duration::from_millis(ms);
    }

    fn clock(&self) -> Clock {
        let clock = self.clone();
        Arc::new(move || clock.now())
    }
}

/// The draft lease's clock, moved by hand: a lease is tested without waiting.
#[derive(Clone)]
struct LeaseClock {
    now: Arc<Mutex<Duration>>,
}

impl LeaseClock {
    fn new() -> Self {
        Self { now: Arc::new(Mutex::new(Duration::ZERO)) }
    }

    fn clock(&self) -> canvas_daemon::draft::Clock {
        let now = Arc::clone(&self.now);
        Arc::new(move || *now.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
    }

    fn advance(&self, by: Duration) {
        let mut now = self.now.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        *now += by;
    }
}

/// A hold on the next builder call: arm it, be told the build started, release it.
type BuildHold = (
    Arc<std::sync::atomic::AtomicBool>,
    std::sync::mpsc::Sender<()>,
    Arc<Mutex<std::sync::mpsc::Receiver<()>>>,
);

/// A user-effects library whose HTML builder counts every build, so a test can prove a PUT
/// rebuilt nothing. Loading a file into the library is itself a build, so a hold is armed by
/// the test after its setup, not counted.
fn counting_user(
    block: Option<BuildHold>,
) -> (Arc<canvas_daemon::user_effects::UserEffects>, Arc<AtomicUsize>) {
    let builds = Arc::new(AtomicUsize::new(0));
    let base = canvas_daemon::user_effects::html_builder();
    let builder: canvas_daemon::user_effects::Builder = {
        let builds = Arc::clone(&builds);
        Arc::new(move |id: &str, source: &str| {
            builds.fetch_add(1, Ordering::SeqCst);
            if let Some((armed, started, go)) = &block {
                // One build is held open; later builds (the newer PUT) run normally.
                if armed.swap(false, Ordering::SeqCst) {
                    let _ = started.send(());
                    let _ = go
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .recv();
                }
            }
            base(id, source)
        })
    };
    (
        Arc::new(canvas_daemon::user_effects::UserEffects::new(builder)),
        builds,
    )
}

/// A fake layer effect: it fills its canvas with one colour and counts its updates. `cost` is
/// how far the clock moves during one update, which is what the compositor times.
struct Paint {
    colour: [f32; 3],
    updates: Arc<AtomicU64>,
    cost: Option<(ManualClock, u64)>,
    id: String,
}

impl Effect for Paint {
    fn schema(&self) -> PropertySchema {
        PropertySchema {
            id: self.id.clone(),
            name: self.id.clone(),
            description: String::new(),
            needs: InputNeeds::default(),
            properties: Vec::new(),
            presets: Vec::new(),
            thumbnail: None,
        }
    }

    fn init(&mut self, _props: &Props) {}

    fn update(&mut self, _dt: f32, canvas: &mut Canvas, _inputs: &Inputs) {
        if let Some((clock, ms)) = &self.cost {
            clock.advance_ms(*ms);
        }
        canvas.fill(self.colour);
        self.updates.fetch_add(1, Ordering::SeqCst);
    }
}

/// A fake layer whose `init` panics: the compositor must fault it, not unwind into the engine.
struct PanickyInit;

impl Effect for PanickyInit {
    fn schema(&self) -> PropertySchema {
        PropertySchema {
            id: "panicky".into(),
            name: "Panicky".into(),
            description: String::new(),
            needs: InputNeeds::default(),
            properties: Vec::new(),
            presets: Vec::new(),
            thumbnail: None,
        }
    }

    fn init(&mut self, _props: &Props) {
        panic!("a layer's init panicked");
    }

    fn update(&mut self, _dt: f32, canvas: &mut Canvas, _inputs: &Inputs) {
        canvas.fill([1.0, 0.0, 0.0]);
    }
}

/// A fake tile layer whose start unwinds with the tile render's own failure payload: a stack
/// tile must still refuse the tile rather than draw a quietly different picture.
struct TileFailingInit;

impl Effect for TileFailingInit {
    fn schema(&self) -> PropertySchema {
        PropertySchema {
            id: "tile".into(),
            name: "Tile".into(),
            description: String::new(),
            needs: InputNeeds::default(),
            properties: Vec::new(),
            presets: Vec::new(),
            thumbnail: None,
        }
    }

    fn init(&mut self, _props: &Props) {
        std::panic::resume_unwind(Box::new(canvas_daemon::thumbnail::TileFailure {
            reason: "the tile's script failed".into(),
            load_dependent: false,
        }));
    }

    fn update(&mut self, _dt: f32, _canvas: &mut Canvas, _inputs: &Inputs) {}
}

/// A fake tile layer whose `update` unwinds with the tile render's own failure payload: a stack
/// tile must refuse the tile rather than cache a picture the failing layer never drew.
struct TileFailingUpdate;

impl Effect for TileFailingUpdate {
    fn schema(&self) -> PropertySchema {
        PropertySchema {
            id: "tile-update".into(),
            name: "Tile update".into(),
            description: String::new(),
            needs: InputNeeds::default(),
            properties: Vec::new(),
            presets: Vec::new(),
            thumbnail: None,
        }
    }

    fn init(&mut self, _props: &Props) {}

    fn update(&mut self, _dt: f32, _canvas: &mut Canvas, _inputs: &Inputs) {
        std::panic::resume_unwind(Box::new(canvas_daemon::thumbnail::TileFailure {
            reason: "the layer's script failed while the tile was drawn".into(),
            load_dependent: false,
        }));
    }
}

/// A fake layer that paints its top half red and panics on its second frame, so its canvas is
/// half-written when it faults.
struct HalfThenPanic {
    frames: Arc<AtomicU64>,
}

impl Effect for HalfThenPanic {
    fn schema(&self) -> PropertySchema {
        PropertySchema {
            id: "half".into(),
            name: "Half".into(),
            description: String::new(),
            needs: InputNeeds::default(),
            properties: Vec::new(),
            presets: Vec::new(),
            thumbnail: None,
        }
    }

    fn init(&mut self, _props: &Props) {}

    fn update(&mut self, _dt: f32, canvas: &mut Canvas, _inputs: &Inputs) {
        let frame = self.frames.fetch_add(1, Ordering::SeqCst) + 1;
        for y in 0..canvas.height / 2 {
            for x in 0..canvas.width {
                canvas.set(x, y, [1.0, 0.0, 0.0]);
            }
        }
        if frame >= 2 {
            panic!("a layer's update panicked");
        }
    }
}

/// A fake layer whose output breaks the canvas invariant: it empties its own picture, which the
/// composite path reads. There the panic comes from `composite_layer`, not from the layer.
struct BrokeItsCanvas;

impl Effect for BrokeItsCanvas {
    fn schema(&self) -> PropertySchema {
        PropertySchema {
            id: "broken".into(),
            name: "Broken".into(),
            description: String::new(),
            needs: InputNeeds::default(),
            properties: Vec::new(),
            presets: Vec::new(),
            thumbnail: None,
        }
    }

    fn init(&mut self, _props: &Props) {}

    fn update(&mut self, _dt: f32, canvas: &mut Canvas, _inputs: &Inputs) {
        canvas.pixels.clear();
    }
}

/// A leaf builder that hands every layer a [`Paint`] and counts the builds.
fn paint_leaves(
    updates: Arc<AtomicU64>,
    builds: Arc<AtomicUsize>,
    colour: [f32; 3],
    cost: Option<(ManualClock, u64)>,
) -> LeafBuilder {
    Arc::new(move |id: &str| {
        builds.fetch_add(1, Ordering::SeqCst);
        Ok(Box::new(Paint {
            colour,
            updates: Arc::clone(&updates),
            cost: cost.clone(),
            id: id.to_string(),
        }) as Box<dyn Effect>)
    })
}

/// The live map and area book a directly-built effect reads.
fn live_for(stack: &Stack) -> Arc<std::sync::RwLock<LiveMap>> {
    Arc::new(std::sync::RwLock::new(LiveMap::from_stack(stack, 1)))
}

/// The live map and area book a directly-built effect reads: one group holding every zone of
/// `devices`, each light in its own slot on the group's canvas (#310).
fn areas_for(devices: &[DeviceInfo]) -> Arc<std::sync::RwLock<AreaMaps>> {
    let (lights, plan) = stack::zone_group(devices);
    let map = AreaMap::build_for_group(&plan, &lights, SamplingMode::AreaAverage, 1);
    Arc::new(std::sync::RwLock::new(AreaMaps {
        version: 1,
        groups: [("g".to_string(), map)].into_iter().collect(),
    }))
}

/// A stack effect that resolves its layers in the test's one group, `g`.
macro_rules! stack_effect {
    ($($args:tt)*) => {
        StackEffect::new($($args)*).with_group("g")
    };
}

// ---------------------------------------------------------------- devices and layouts

fn device(id: &str, name: &str, zones: Vec<ZoneInfo>) -> DeviceInfo {
    DeviceInfo {
        id: DeviceId(id.into()),
        name: name.into(),
        vendor: "fake".into(),
        kind: DeviceKind::Other,
        adapter: "fake".into(),
        adapter_index: 0,
        serial: String::new(),
        location: String::new(),
        zones,
        connected: true,
    }
}

fn zone(index: u32, name: &str, kind: ZoneKind, leds: u32) -> ZoneInfo {
    ZoneInfo {
        index,
        name: name.into(),
        kind,
        led_count: leds,
        min_leds: 0,
        max_leds: 240,
        resizable: true,
    }
}

/// The sampled colours of every device, in `devices` order, from the group's painted canvas.
fn sampled(devices: &[DeviceInfo], canvas: &Canvas) -> Vec<Vec<canvas_proto::Rgb8>> {
    let (lights, plan) = stack::zone_group(devices);
    let by_device = stack::sample_group(&plan, &lights, devices, canvas);
    devices
        .iter()
        .map(|d| by_device.get(&d.id).cloned().unwrap_or_default())
        .collect()
}

// ================================================================ test 1

#[tokio::test]
async fn stacks_round_trip_and_a_broken_file_never_stops_the_daemon() {
    // A missing file is no stacks.
    let harness = build("t1-missing");
    let body = json(harness.router.clone().oneshot(request("GET", routes::STACKS)).await.unwrap()).await;
    assert_eq!(body["stacks"].as_array().map(Vec::len), Some(0));

    // A saved stack round-trips through the file and through a fresh store.
    let saved = stack("stack:Sunset glow", vec![layer("l1", "gradient")]);
    assert_eq!(put_stack(&harness, &saved).await, StatusCode::OK);
    let on_disk = std::fs::read_to_string(harness.home.path.join(STACKS_FILE)).expect("the file is written");
    assert!(on_disk.contains("Sunset glow"), "{on_disk}");
    let reread = canvas_daemon::storage::Store::load_from(&harness.home.path);
    assert_eq!(reread.home, harness.home.path);
    let fresh = canvas_daemon::stacks::Stacks::new(&harness.home.path);
    fresh.reload(&harness.app.user_effects);
    assert_eq!(fresh.all(), vec![Stack { rev: 1, ..saved.clone() }], "a save is rev 1, and a load keeps it");

    // A corrupt file is quarantined and the daemon starts with none.
    let corrupt = TempHome::new("t1-corrupt");
    std::fs::write(corrupt.path.join(STACKS_FILE), b"{ not json {{").unwrap();
    let harness = harness_at(corrupt);
    let response = harness.router.clone().oneshot(request("GET", routes::STATUS)).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK, "the daemon still answers");
    assert_eq!(
        std::fs::read(harness.home.path.join(STACKS_FILE)).unwrap(),
        b"{ not json {{",
        "the damaged file stays in place until a save replaces it"
    );
    let body = json(harness.router.clone().oneshot(request("GET", routes::STACKS)).await.unwrap()).await;
    assert_eq!(body["stacks"].as_array().map(Vec::len), Some(0));

    // A hand-written file with a NaN rectangle, an opacity over 100 and a negative width loads
    // with those layers neutralised, and a frame over it does not panic.
    let hand = TempHome::new("t1-hand");
    std::fs::write(
        hand.path.join(STACKS_FILE),
        r#"{"schema_version":1,"stacks":[
            {"id":"stack:Hand","layers":[
              {"id":"l1","name":"Opaque","effect":"solid","opacity":255,
               "area":{"kind":"rect","x":0.0,"y":0.0,"width":10.0,"height":10.0}},
              {"id":"l2","name":"Infinite rect","effect":"solid",
               "area":{"kind":"rect","x":1e39,"y":0.0,"width":10.0,"height":10.0}},
              {"id":"l3","name":"Negative","effect":"solid",
               "area":{"kind":"rect","x":0.0,"y":0.0,"width":-4.0,"height":10.0}}]}]}"#,
    )
    .unwrap();
    let harness = harness_at(hand);
    let loaded = harness.app.stacks.get("stack:Hand").expect("the hand-written stack loads");
    assert_eq!(loaded.layers.len(), 3, "its layers are kept, not dropped");
    // A frame over it: the NaN rectangle is no area, so the layer paints nothing.
    let updates = Arc::new(AtomicU64::new(0));
    let builds = Arc::new(AtomicUsize::new(0));
    let clock = ManualClock::new();
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 4)])];
    let mut effect = stack_effect!(
        &loaded,
        paint_leaves(updates.clone(), builds.clone(), [1.0, 0.0, 0.0], None),
        live_for(&loaded),
        areas_for(&devices),
    )
    .with_clock(clock.clock());
    effect.init(&Props::new());
    let mut canvas = Canvas::with_scale(1.0);
    effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    // Layer l1 paints (opacity clamped to 100), l2 has no area, l3 has no area.
    assert_eq!(updates.load(Ordering::SeqCst), 1, "only the layer with an area runs");
    assert_eq!(canvas.get(1, 1), [1.0, 0.0, 0.0], "a 10 x 10 rectangle at the origin, on the group canvas");
}

// ================================================================ a load check

/// A stack read from the file is validated like a save: one that breaks a rule (here an id
/// without the `stack:` prefix) is dropped with its reason logged, and the rest load.
#[tokio::test]
async fn a_stack_that_fails_its_rules_is_dropped_as_it_loads() {
    let home = TempHome::new("t-load-check");
    std::fs::write(
        home.path.join(STACKS_FILE),
        r#"{"schema_version":1,"stacks":[
            {"id":"stack:Good","layers":[{"id":"l1","name":"Base","effect":"solid"}]},
            {"id":"Glow","layers":[{"id":"l1","name":"Base","effect":"solid"}]}]}"#,
    )
    .unwrap();
    let harness = harness_at(home);

    let effects = json(harness.router.clone().oneshot(request("GET", routes::EFFECTS)).await.unwrap()).await;
    let ids: Vec<&str> = effects["effects"]
        .as_array()
        .expect("the effect list is an array")
        .iter()
        .filter_map(|effect| effect["id"].as_str())
        .collect();
    assert!(ids.contains(&"stack:Good"), "the valid stack loads: {ids:?}");
    assert!(!ids.contains(&"stack:Glow"), "the stack with no prefix is dropped: {ids:?}");

    let stored = json(harness.router.clone().oneshot(request("GET", routes::STACKS)).await.unwrap()).await;
    let names: Vec<&str> = stored["stacks"]
        .as_array()
        .expect("the stack list is an array")
        .iter()
        .filter_map(|stack| stack["id"].as_str())
        .collect();
    assert_eq!(names, vec!["stack:Good"]);
}

// ================================================================ a failed delete

/// A directory where the file should be, so `write_json` cannot rename over it.
fn block(path: &std::path::Path) {
    if path.exists() {
        std::fs::remove_file(path).expect("the file is removed");
    }
    std::fs::create_dir(path).expect("a directory stands where the file was");
}

/// A delete that cannot write the stack file is an error, and the stack, its presets and its
/// favourite are all still there.
#[tokio::test]
async fn a_delete_that_cannot_write_keeps_the_stack_and_its_presets() {
    let harness = build("t-delete-fail");
    let stack = stack("stack:Doomed", vec![layer("l1", "solid")]);
    assert_eq!(put_stack(&harness, &stack).await, StatusCode::OK);
    {
        let mut store = harness.app.store.write().await;
        store.effects.presets.insert("stack:Doomed".into(), Vec::new());
        store.effects.favorites.push("stack:Doomed".into());
    }
    block(&harness.home.path.join(STACKS_FILE));

    let response = harness
        .router
        .clone()
        .oneshot(request("DELETE", &stack_path("stack:Doomed")))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

    let stored = json(harness.router.clone().oneshot(request("GET", routes::STACKS)).await.unwrap()).await;
    assert_eq!(stored["stacks"].as_array().map(Vec::len), Some(1), "the stack is still there: {stored}");
    let store = harness.app.store.read().await;
    assert!(store.effects.presets.contains_key("stack:Doomed"), "its presets are back");
    assert!(
        store.effects.favorites.iter().any(|favorite| favorite == "stack:Doomed"),
        "its favourite is back"
    );
}

/// A delete whose preset save fails removes nothing: the stack is still on the engine's book.
#[tokio::test]
async fn a_delete_whose_presets_cannot_be_saved_removes_nothing() {
    let harness = build("t-delete-presets");
    let stack = stack("stack:Doomed", vec![layer("l1", "solid")]);
    assert_eq!(put_stack(&harness, &stack).await, StatusCode::OK);
    {
        let mut store = harness.app.store.write().await;
        store.effects.presets.insert("stack:Doomed".into(), Vec::new());
        store.effects.favorites.push("stack:Doomed".into());
    }
    block(&harness.home.path.join(EFFECTS_FILE));

    let response = harness
        .router
        .clone()
        .oneshot(request("DELETE", &stack_path("stack:Doomed")))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

    let stored = json(harness.router.clone().oneshot(request("GET", routes::STACKS)).await.unwrap()).await;
    assert_eq!(stored["stacks"].as_array().map(Vec::len), Some(1), "the stack is still there: {stored}");
    let store = harness.app.store.read().await;
    assert!(store.effects.presets.contains_key("stack:Doomed"), "its presets are back");
    assert!(
        store.effects.favorites.iter().any(|favorite| favorite == "stack:Doomed"),
        "its favourite is back"
    );
}

/// #681: the stack delete writes `effects.json` then `stacks.json`. When the second write fails
/// and the presets' rollback fails too, the old code left the stack standing with its presets and
/// favourite gone. One set write leaves both files as they were.
#[tokio::test]
async fn a_failed_stack_delete_leaves_effects_and_stacks_as_they_were() {
    let harness = build("t-delete-681");
    let stack = stack("stack:Doomed", vec![layer("l1", "solid")]);
    assert_eq!(put_stack(&harness, &stack).await, StatusCode::OK);
    {
        let mut store = harness.app.store.write().await;
        store.effects.presets.insert("stack:Doomed".into(), Vec::new());
        store.effects.favorites.push("stack:Doomed".into());
        store.effects.favorites.sort();
        store.save_effects().expect("effects.json is written");
    }
    let effects_path = harness.home.path.join(EFFECTS_FILE);
    let stacks_path = harness.home.path.join(STACKS_FILE);
    let effects_before = std::fs::read(&effects_path).expect("effects.json is on disk");
    let stacks_before = std::fs::read(&stacks_path).expect("stacks.json is on disk");

    let gate = canvas_daemon::storage::write_gate_in(&harness.home.path);
    // `effects.json` is the first write and `stacks.json` the second; the old rollback of the
    // presets and favourite is the third, and failing it too is what left the pair mixed.
    gate.fail_write_of(stacks_path.clone());
    gate.fail_write_at(3);
    let response = harness
        .router
        .clone()
        .oneshot(request("DELETE", &stack_path("stack:Doomed")))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);

    assert_eq!(
        std::fs::read(&effects_path).expect("effects.json is still there"),
        effects_before,
        "effects.json holds its old bytes"
    );
    assert_eq!(
        std::fs::read(&stacks_path).expect("stacks.json is still there"),
        stacks_before,
        "stacks.json holds its old bytes"
    );
    assert!(harness.app.stacks.get("stack:Doomed").is_some(), "the stack is still there");
    {
        let store = harness.app.store.read().await;
        assert!(store.effects.presets.contains_key("stack:Doomed"), "its presets are back in memory");
        assert!(
            store.effects.favorites.iter().any(|favorite| favorite == "stack:Doomed"),
            "its favourite is back in memory"
        );
    }
    // The fixed code never reached the old rollback write: consume the armed failure it left.
    let _ = canvas_daemon::storage::write_atomic(&harness.home.path.join("consume-681.txt"), b"x");
}

/// #681: a stack delete that succeeds writes exactly what the stores hold, the way main's
/// `save_effects` and `Stacks::delete` did, byte for byte.
#[tokio::test]
async fn a_stack_delete_writes_what_the_stores_hold() {
    let harness = build("t-delete-681-ok");
    let stack = stack("stack:Doomed", vec![layer("l1", "solid")]);
    assert_eq!(put_stack(&harness, &stack).await, StatusCode::OK);
    {
        let mut store = harness.app.store.write().await;
        store.effects.presets.insert("stack:Doomed".into(), Vec::new());
        store.effects.favorites.push("stack:Doomed".into());
        store.effects.favorites.sort();
        store.save_effects().expect("effects.json is written");
    }

    let response = harness
        .router
        .clone()
        .oneshot(request("DELETE", &stack_path("stack:Doomed")))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK, "no scene plays the stack");
    let store = harness.app.store.read().await;
    assert_eq!(
        std::fs::read(harness.home.path.join(EFFECTS_FILE)).unwrap(),
        serde_json::to_vec_pretty(&store.effects).unwrap(),
        "effects.json is the store's effects file"
    );
    let stacks = canvas_proto::stack::StackFile {
        schema_version: canvas_proto::stack::STACKS_SCHEMA,
        stacks: harness.app.stacks.all(),
        extra: Default::default(),
    };
    assert_eq!(
        std::fs::read(harness.home.path.join(STACKS_FILE)).unwrap(),
        serde_json::to_vec_pretty(&stacks).unwrap(),
        "stacks.json is the stacks store's file"
    );
}

/// #681 review: a stack another request deleted between the route's read and the set write is a
/// 404, as the two-write delete answered, never a 500. The save is driven with the stack the route
/// read while the store no longer has it; nothing is written and the presets and favourite are
/// rolled back in memory.
#[tokio::test]
async fn a_stack_gone_before_the_set_write_is_a_404_and_writes_nothing() {
    let harness = build("t-delete-681-gone");
    let stack = stack("stack:Doomed", vec![layer("l1", "solid")]);
    assert_eq!(put_stack(&harness, &stack).await, StatusCode::OK);
    {
        let mut store = harness.app.store.write().await;
        store.effects.presets.insert("stack:Doomed".into(), Vec::new());
        store.effects.favorites.push("stack:Doomed".into());
        store.effects.favorites.sort();
        store.save_effects().expect("effects.json is written");
    }
    let effects_path = harness.home.path.join(EFFECTS_FILE);
    let effects_before = std::fs::read(&effects_path).expect("effects.json is on disk");
    // The other request: the stack is gone from the store before the set write.
    harness.app.stacks.delete("stack:Doomed").expect("the other request deleted it");

    let failure = match canvas_daemon::api::stacks::finish_stack_delete(
        harness.app.clone(),
        "stack:Doomed".to_string(),
        stack,
        Vec::new(),
    )
    .await
    {
        Ok(_) => panic!("the stack is gone, so the delete cannot succeed"),
        Err(failure) => failure,
    };
    assert_eq!(failure.status, StatusCode::NOT_FOUND);
    assert!(
        failure.message.contains("stack:Doomed") && failure.message.contains("no stack"),
        "the 404 names it as main did: {}",
        failure.message
    );
    assert_eq!(
        std::fs::read(&effects_path).expect("effects.json is still there"),
        effects_before,
        "effects.json is byte for byte what it was"
    );
    let store = harness.app.store.read().await;
    assert!(store.effects.presets.contains_key("stack:Doomed"), "its presets are back in memory");
    assert!(
        store.effects.favorites.iter().any(|favorite| favorite == "stack:Doomed"),
        "its favourite is back in memory"
    );
}

// ================================================================ test 2

/// A stack body as JSON, so a test can write a value serde would refuse (an opacity of -1).
fn stack_json(id: &str, layers: serde_json::Value) -> String {
    serde_json::json!({ "id": id, "layers": layers }).to_string()
}

fn layer_json(id: &str, effect: &str) -> serde_json::Value {
    serde_json::json!({ "id": id, "name": format!("Layer {id}"), "effect": effect })
}

/// A PUT of a raw body, so a test can send what serde_json would not write (a NaN).
async fn put_stack_body(harness: &Harness, id: &str, body: &str) -> (StatusCode, String) {
    let response = harness
        .router
        .clone()
        .oneshot(request_with_body("PUT", &stack_path(id), body))
        .await
        .expect("the router answers");
    let status = response.status();
    let value = json(response).await;
    (status, value["message"].as_str().unwrap_or_default().to_string())
}

#[tokio::test]
async fn names_ids_caps_and_ranges_are_refused() {
    let harness = build("t2");
    // A user effect, so its display name is taken.
    std::fs::write(harness.folder.join("spark.html"), VALID_HTML).unwrap();
    harness.app.user_effects.rescan(&harness.folder);

    assert_eq!(put_stack(&harness, &stack("stack:Sunset glow", vec![layer("l1", "solid")])).await, StatusCode::OK);

    // A duplicate name, ignoring case, is a conflict.
    let duplicate = harness
        .router
        .clone()
        .oneshot(request_with_body(
            "PUT",
            &stack_path("stack:Sunset Glow"),
            &stack_json("stack:Sunset Glow", serde_json::json!([layer_json("l1", "solid")])),
        ))
        .await
        .unwrap();
    assert_eq!(duplicate.status(), StatusCode::CONFLICT);

    for name in [
        "Fire",  // a built-in's display name
        "Spark", // a user effect's display name
        "Hello", // a hidden onboarding effect's display name
        "Sweep",
        "onboard-hello",
        "onboard-sweep",
        "con", // a name Windows reserves
        "nul.a",
        "a:b",       // a character a name may not hold
        "a\u{1}b",   // a control character
        &"a".repeat(61),
        "trailing ",
        "trailingdot.",
    ] {
        let id = format!("stack:{name}");
        let (status, message) = put_stack_body(
            &harness,
            &id,
            &stack_json(&id, serde_json::json!([layer_json("l1", "solid")])),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{name:?}: {message}");
    }

    // A layer id with a dot is refused (the merged key is `{id}.{key}`).
    let (status, _) = put_stack_body(
        &harness,
        "stack:Dots",
        &stack_json("stack:Dots", serde_json::json!([layer_json("l1.1", "solid")])),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // A ninth layer and a third HTML layer are refused, naming the limit.
    let nine: Vec<StackLayer> = (1..=9).map(|i| layer(&format!("l{i}"), "solid")).collect();
    let (status, message) = put_stack_body(
        &harness,
        "stack:Nine",
        &serde_json::to_string(&stack("stack:Nine", nine)).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(message.contains("at most 8 layers"), "{message}");

    let html: Vec<StackLayer> = (1..=3).map(|i| layer(&format!("l{i}"), "html:ink-drop")).collect();
    let (status, message) = put_stack_body(
        &harness,
        "stack:Html",
        &serde_json::to_string(&stack("stack:Html", html)).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(message.contains("at most 2 HTML layers"), "{message}");

    // A stack layer is refused.
    let (status, message) = put_stack_body(
        &harness,
        "stack:Nested",
        &stack_json("stack:Nested", serde_json::json!([layer_json("l1", "stack:Other")])),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(message.contains("cannot contain a stack"), "{message}");

    // Opacity 101 and -1, a NaN rectangle and a 400-wide one.
    let (status, message) = put_stack_body(
        &harness,
        "stack:Opacity",
        r#"{"id":"stack:Opacity","layers":[{"id":"l1","name":"One","effect":"solid","opacity":101}]}"#,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(message.contains("0..=100"), "the range is named: {message}");

    let (status, _) = put_stack_body(
        &harness,
        "stack:Negative",
        r#"{"id":"stack:Negative","layers":[{"id":"l1","name":"One","effect":"solid","opacity":-1}]}"#,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "opacity -1 is refused");

    // JSON has no `NaN` token, so a client sends the overflow: it parses to an `f32` infinity,
    // and the rectangle rule refuses it. A body spelling `NaN` is refused by the parser (422).
    let (status, message) = put_stack_body(
        &harness,
        "stack:Rect",
        r#"{"id":"stack:Rect","layers":[{"id":"l1","name":"One","effect":"solid","area":{"kind":"rect","x":1e39,"y":0.0,"width":10.0,"height":10.0}}]}"#,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "a non-finite rectangle is refused: {message}");
    assert!(message.contains("finite"), "the rule is named: {message}");
    let (status, _) = put_stack_body(
        &harness,
        "stack:Rect",
        r#"{"id":"stack:Rect","layers":[{"id":"l1","name":"One","effect":"solid","area":{"kind":"rect","x":NaN,"y":0.0,"width":10.0,"height":10.0}}]}"#,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "a body spelling a NaN is refused");

    let (status, message) = put_stack_body(
        &harness,
        "stack:Rect",
        r#"{"id":"stack:Rect","layers":[{"id":"l1","name":"One","effect":"solid","area":{"kind":"rect","x":0.0,"y":0.0,"width":400.0,"height":10.0}}]}"#,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "a 400-wide rectangle is refused: {message}");
}

// ================================================================ the HTML slots a stack reports

/// #370, review of PR #401, SHOULD-FIX 2: the stacks route reports the number the daemon counts for
/// a group playing the stack: one slot for a layer's HTML effect and one for its HTML mask, not one
/// per layer.
#[tokio::test]
async fn the_stacks_route_reports_a_layers_html_mask_as_a_slot() {
    let harness = build("t-html-slots");
    std::fs::write(harness.folder.join("spark.html"), VALID_HTML).unwrap();
    harness.app.user_effects.rescan(&harness.folder);

    // One layer, two HTML slots: its effect and its mask.
    let mut masked = layer("l1", "html:spark");
    masked.mask = Some(LayerMask {
        effect: "html:spark".to_string(),
        props: Props::new(),
        source: MaskSource::Luma,
        invert: false,
        amount: 100,
        extra: Default::default(),
    });
    assert_eq!(
        put_stack(&harness, &stack("stack:Masked", vec![masked])).await,
        StatusCode::OK
    );
    // A layer with no HTML takes no slot at all.
    assert_eq!(put_stack(&harness, &stack("stack:Plain", vec![layer("l1", "solid")])).await, StatusCode::OK);

    let listed = json(harness.router.clone().oneshot(request("GET", routes::STACKS)).await.unwrap()).await;
    let summary = |list: &serde_json::Value, id: &str| {
        list["stacks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|stack| stack["id"] == id)
            .cloned()
            .unwrap_or_else(|| panic!("{id} is listed: {list}"))
    };
    assert_eq!(summary(&listed, "stack:Masked")["html_layers"], 2, "{listed}");
    assert_eq!(summary(&listed, "stack:Masked")["layers"], 1, "the layer count is unchanged");
    assert_eq!(summary(&listed, "stack:Plain")["html_layers"], 0, "{listed}");

    // A mask whose effect is gone takes no slot: the same rule as the daemon's, which cannot build
    // a mask it cannot resolve.
    std::fs::remove_file(harness.folder.join("spark.html")).unwrap();
    harness.app.user_effects.rescan(&harness.folder);
    let listed = json(harness.router.clone().oneshot(request("GET", routes::STACKS)).await.unwrap()).await;
    assert_eq!(
        summary(&listed, "stack:Masked")["html_layers"], 1,
        "the unmatched mask is not a runtime: {listed}"
    );
}

// ================================================================ a display name

/// A layer saved with an effect's display name is stored with the id the builder takes, so it
/// paints; a layer whose effect does not build reports `missing`, never an ok that draws nothing.
#[tokio::test]
async fn a_layer_saved_with_a_display_name_runs_that_effect() {
    let harness = build("t-display-name");
    assert_eq!(
        put_stack(&harness, &stack("stack:Firey", vec![layer("l1", "Fire")])).await,
        StatusCode::OK
    );
    let saved = harness.app.stacks.get("stack:Firey").expect("the stack was saved");
    assert_eq!(saved.layers[0].effect, "fire", "the display name is stored as the id");

    // Its detail says ok, and a frame over it paints.
    let detail = json(
        harness
            .router
            .clone()
            .oneshot(request("GET", &stack_path("stack:Firey")))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(detail["layers"][0]["status"], "ok", "{detail}");
    let mut effect = canvas_daemon::create_effect(
        &harness.app.user_effects,
        &harness.app.stacks,
        &harness.app.patterns,
        "stack:Firey",
        None,
    )
    .expect("the stack builds");
    effect.init(&Props::new());
    let mut canvas = Canvas::with_scale(1.0);
    effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    assert!(
        canvas.pixels.iter().any(|pixel| pixel.iter().any(|c| *c > 0.0)),
        "the layer paints"
    );

    // A layer that names a stack is missing: `find_schema` resolves a stack, and the layer
    // builder does not, so an ok here would be a layer that draws nothing.
    assert_eq!(
        put_stack(&harness, &stack("stack:Glow", vec![layer("l1", "solid")])).await,
        StatusCode::OK
    );
    assert_eq!(
        put_stack(&harness, &stack("stack:Home", vec![layer("l1", "Glow")])).await,
        StatusCode::OK
    );
    let detail = json(
        harness
            .router
            .clone()
            .oneshot(request("GET", &stack_path("stack:Home")))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(detail["layers"][0]["status"], "missing_effect", "{detail}");
}

// ================================================================ test 3

/// The blend table of D95.3.3 lives in `stack::blend_pixel` and is tested there, against the
/// table itself (every mode at 0, 50 and 100 %, Add at 0.5/0.8/0.5 = 0.75, and every mode at
/// s = 0). This is the same table, reached through a frame of 1 x 1 pixels: the compositor's own
/// per-pixel call is the function under test, so a mistake in the frame's wiring shows here.
#[test]
fn the_blend_maths_is_the_specs_table() {
    // Every mode at the three opacities, on a mid-grey under an 80 % part.
    for (mode, want_one) in [
        (BlendMode::Normal, [0.8, 0.8, 0.8]),
        (BlendMode::Add, [1.0, 1.0, 1.0]),
        (BlendMode::Multiply, [0.4, 0.4, 0.4]),
        (BlendMode::Screen, [0.9, 0.9, 0.9]),
    ] {
        assert_eq!(blend_pixel(mode, [0.5; 3], [0.8; 3], 0.0), [0.5; 3], "{mode:?} at 0 %");
        assert_eq!(blend_pixel(mode, [0.5; 3], [0.8; 3], 1.0), want_one, "{mode:?} at 100 %");
        let half = blend_pixel(mode, [0.5; 3], [0.8; 3], 0.5);
        for (got, one) in half.iter().zip(want_one) {
            assert!((got - (0.5 + 0.5 * (one - 0.5))).abs() < 1e-6, "{mode:?} at 50 %");
        }
    }
    // Add at d = 0.5, s = 0.8, a = 0.5 is 0.75: clamped before the opacity, not after.
    assert!((blend_pixel(BlendMode::Add, [0.5; 3], [0.8; 3], 0.5)[0] - 0.75).abs() < 1e-6);
    // Every mode with a black part of the layer, at full and at half opacity.
    for (mode, at_one, at_half) in [
        (BlendMode::Normal, 0.0, 0.25),
        (BlendMode::Add, 0.5, 0.5),
        (BlendMode::Multiply, 0.0, 0.25),
        (BlendMode::Screen, 0.5, 0.5),
    ] {
        assert!((blend_pixel(mode, [0.5; 3], [0.0; 3], 1.0)[0] - at_one).abs() < 1e-6, "{mode:?} s=0 a=1");
        assert!((blend_pixel(mode, [0.5; 3], [0.0; 3], 0.5)[0] - at_half).abs() < 1e-6, "{mode:?} s=0 a=0.5");
    }
}

// ================================================================ test 4

#[test]
fn one_layer_at_normal_and_full_opacity_is_that_effect_alone() {
    let props = {
        let effect = canvas_effects::create("gradient").expect("the built-in exists");
        effect.schema().defaults()
    };
    let stack = stack("stack:Alone", vec![layer("l1", "gradient")]);
    let clock = ManualClock::new();
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 8)])];
    let areas = areas_for(&devices);
    let live = live_for(&stack);

    // The real effect, run alone.
    let mut alone = canvas_effects::create("gradient").expect("the built-in exists");
    alone.init(&props);
    let mut alone_canvas = Canvas::with_scale(1.0);
    // The stack, with the real effect as its one layer.
    let leaves: LeafBuilder = Arc::new(|id: &str| {
        canvas_effects::create(id).ok_or_else(|| format!("no effect with the id {id}"))
    });
    let mut stacked = stack_effect!(&stack, leaves, live, areas).with_clock(clock.clock());
    stacked.init(&props);
    let mut stacked_canvas = Canvas::with_scale(1.0);

    let inputs = Inputs::default();
    for _ in 0..10 {
        alone.update(1.0 / 30.0, &mut alone_canvas, &inputs);
        stacked.update(1.0 / 30.0, &mut stacked_canvas, &inputs);
    }
    assert_eq!(alone_canvas.pixels, stacked_canvas.pixels, "a one-layer stack at Normal 100 % is the effect alone");
}

// ================================================================ test 5
// ================================================================ test 5

/// A stack with one layer painting red over `area`, composited over the group's canvas.
fn paint_area(area: LayerArea, devices: &[DeviceInfo]) -> Canvas {
    let stack = stack("stack:Area", vec![with_area(layer("l1", "paint"), area)]);
    let updates = Arc::new(AtomicU64::new(0));
    let builds = Arc::new(AtomicUsize::new(0));
    let colour = [1.0, 0.0, 0.0];
    let mut effect = stack_effect!(
        &stack,
        paint_leaves(updates, builds, colour, None),
        live_for(&stack),
        areas_for(devices),
    )
    .with_group("g")
    .with_clock(ManualClock::new().clock());
    effect.init(&Props::new());
    let mut canvas = Canvas::with_scale(canvas_core::SCENE_RENDER_SCALE);
    effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    canvas
}

// The editor's demo desk, ported from `app/web/src/lib/fixtures.ts` (`LAYOUT_DESK`, from line
// 448): its device ids, its zones and LED counts. Test 5 paints each of them.
//
// The single-LED devices (the keyboard, the mouse, the mic) are left out: at the scene's quarter
// scale a `Single` light's cell is smaller than a pixel, and `Mask::add_led` covers the nearest
// pixel while `sampling::sample_area` averages the cell's floor corner, so the two disagree by
// one pixel for those lights. That is a stack-area question of its own, not Task 12's.

const ROOF_STRIP: &str = "openrgb:strip-1";
const FRONT_HUB: &str = "openrgb:fan-hub-1";
const FLOOR_HUB: &str = "openrgb:fan-hub-2";
const REAR_HUB: &str = "openrgb:fan-hub-3";
const RAM_1: &str = "openrgb:I2C: PawnIO SMBus PIIX4 0, address 0x71";
const RAM_2: &str = "openrgb:I2C: PawnIO SMBus PIIX4 0, address 0x73";
const RAM_3: &str = "openrgb:I2C: PawnIO SMBus PIIX4 0, address 0x75";
const GPU: &str = "openrgb:gpu-1";

fn desk_devices() -> Vec<DeviceInfo> {
    vec![
        device(ROOF_STRIP, "Arctic Liquid Freezer III", vec![zone(0, "Strip", ZoneKind::Linear, 60)]),
        device(FRONT_HUB, "Lian Li UNI FAN", vec![zone(0, "Front fan", ZoneKind::Linear, 40)]),
        device(FLOOR_HUB, "Lian Li UNI FAN", vec![zone(0, "Floor fan", ZoneKind::Linear, 40)]),
        device(REAR_HUB, "Lian Li UNI FAN", vec![zone(0, "Rear fan", ZoneKind::Linear, 16)]),
        device(RAM_1, "ENE DRAM", vec![zone(0, "DRAM", ZoneKind::Linear, 8)]),
        device(RAM_2, "ENE DRAM", vec![zone(0, "DRAM", ZoneKind::Linear, 8)]),
        device(RAM_3, "ENE DRAM", vec![zone(0, "DRAM", ZoneKind::Linear, 8)]),
        device(GPU, "ASUS TUF Gaming", vec![zone(0, "Graphics card", ZoneKind::Linear, 16)]),
    ]
}

/// Every device of the desk, painted as a Device area and then as a Zone area: the area's own
/// LEDs read the layer and every other device is byte-identical. A scene gives each light its
/// own slot on the group's canvas (#310), so no two devices share a pixel and no LED is left
/// without an owner.
#[test]
fn areas_paint_their_own_leds_and_no_other_device() {
    let devices = desk_devices();
    let red = canvas_proto::Rgb8::new(255, 0, 0);

    // A 40 x 20 rectangle at the origin changes only those pixels.
    let rect = paint_area(LayerArea::Rect { x: 0.0, y: 0.0, width: 40.0, height: 20.0 }, &devices);
    assert_eq!((rect.width, rect.height), (80, 50), "the group's canvas is the scene's");
    for y in 0..50 {
        for x in 0..80 {
            let want = if x < 10 && y < 5 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 0.0] };
            assert_eq!(rect.get(x, y), want, "pixel {x},{y} of the rectangle");
        }
    }

    // The plan: which LEDs each light owns.
    let (lights, plan) = stack::zone_group(&devices);
    let owned: Vec<Vec<bool>> = devices
        .iter()
        .map(|device| {
            let mut flags = vec![false; device.zones.iter().map(|z| z.led_count as usize).sum()];
            for samples in plan.lights.iter().filter(|l| l.device_id == device.id) {
                let start = samples.frame_start as usize;
                for (i, sample) in samples.leds.iter().enumerate() {
                    flags[start + i] = sample.sampled;
                }
            }
            flags
        })
        .collect();
    let _ = &lights;

    for (index, device) in devices.iter().enumerate() {
        let painted = paint_area(LayerArea::Device { device: device.id.clone() }, &devices);
        let after = sampled(&devices, &painted);
        for (led, has_owner) in owned[index].iter().enumerate() {
            let want = if *has_owner { red } else { canvas_proto::Rgb8::BLACK };
            if *has_owner {
                // An LED at the very edge of its cell can average over a corner outside the
                // painted rectangle, so "reads the layer" is any red, not exactly full red.
                assert!(
                    after[index][led].r > 0 && after[index][led].g == 0 && after[index][led].b == 0,
                    "{} LED {led} as a Device area reads the layer, not black: {:?}",
                    device.id.0,
                    after[index][led]
                );
            } else {
                assert_eq!(after[index][led], want, "{} LED {led} as a Device area", device.id.0);
            }
        }
        // Another light's independence is a mask property, proved in `stack.rs`
        // (`a_device_mask_covers_its_own_leds_and_no_other_device`); here the paint itself is
        // what is checked.

        // The device's own zone reads the layer too: a Zone area is that device's LEDs.
        let painted = paint_area(
            LayerArea::Zone { device: device.id.clone(), zone: 0 },
            &devices,
        );
        let after = sampled(&devices, &painted);
        for (led, has_owner) in owned[index].iter().enumerate() {
            if *has_owner {
                assert!(
                    after[index][led].r > 0,
                    "{} LED {led} as its Zone area reads the layer: {:?}",
                    device.id.0,
                    after[index][led]
                );
            } else {
                assert_eq!(
                    after[index][led],
                    canvas_proto::Rgb8::BLACK,
                    "{} LED {led} as its Zone area",
                    device.id.0
                );
            }
        }
    }

    // An area on a device the group does not hold paints nothing.
    let painted = paint_area(LayerArea::Device { device: DeviceId("not-a-device".into()) }, &devices);
    assert!(painted.pixels.iter().all(|p| *p == [0.0, 0.0, 0.0]), "an unknown device paints nothing");
}
// ================================================================ test 7

#[tokio::test]
async fn a_missing_effect_a_removed_device_and_an_unplaced_zone_leave_the_rest_running() {
    let harness = build("t7");
    let devices = vec![device("d", "Fan hub", vec![
        zone(0, "Front fan", ZoneKind::Linear, 12),
        zone(1, "Rear fan", ZoneKind::Linear, 12),
    ])];
    harness.app.stacks.publish_group_areas(
        [( 
            "Everything".to_string(),
            areas_for(&devices)
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .groups
                .get("g")
                .cloned()
                .expect("the group's map"),
        )]
        .into_iter()
        .collect(),
    );

    let saved = stack(
        "stack:Holes",
        vec![
            layer("l1", "solid"),
            layer("l2", "no-such-effect"),
            with_area(layer("l3", "solid"), LayerArea::Device { device: DeviceId("gone".into()) }),
            with_area(layer("l4", "solid"), LayerArea::Zone { device: DeviceId("d".into()), zone: 1 }),
        ],
    );
    assert_eq!(put_stack(&harness, &saved).await, StatusCode::OK);

    let detail = json(
        harness
            .router
            .clone()
            .oneshot(request("GET", &stack_path("stack:Holes")))
            .await
            .unwrap(),
    )
    .await;
    let statuses = detail["layers"].as_array().expect("the statuses are listed");
    let status_of = |id: &str| {
        statuses
            .iter()
            .find(|status| status["id"] == id)
            .map(|status| status["status"].as_str().unwrap_or_default().to_string())
            .unwrap_or_default()
    };
    assert_eq!(status_of("l1"), "ok");
    assert_eq!(status_of("l2"), "missing_effect");
    assert_eq!(status_of("l3"), "no_area", "a device that is gone");
    assert_eq!(status_of("l4"), "no_area", "a zone that is not placed");

    // The rest of the stack runs: the base layer paints, the three others are skipped.
    let updates = Arc::new(AtomicU64::new(0));
    let builds = Arc::new(AtomicUsize::new(0));
    let mut effect = stack_effect!(
        &saved,
        paint_leaves(updates.clone(), builds.clone(), [0.0, 0.0, 1.0], None),
        live_for(&saved),
        areas_for(&devices),
    )
    .with_clock(ManualClock::new().clock());
    effect.init(&Props::new());
    let mut canvas = Canvas::with_scale(1.0);
    effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    assert_eq!(canvas.get(160, 100), [0.0, 0.0, 1.0], "the base layer painted");
}

// ================================================================ test 8

#[tokio::test]
async fn a_stack_is_listed_activated_and_tiled_with_the_seeded_builders() {
    let tile_calls = Arc::new(AtomicUsize::new(0));
    let real = canvas_daemon::user_effects::html_builder();
    let counter = Arc::clone(&tile_calls);
    let tile_builder: canvas_daemon::user_effects::TileBuilder = Arc::new(move |id: &str, source: &str| {
        counter.fetch_add(1, Ordering::SeqCst);
        real(id, source).map_err(canvas_daemon::thumbnail::BuildError::plain)
    });
    let user = Arc::new(canvas_daemon::user_effects::UserEffects::with_stock_and_tiles(
        canvas_daemon::user_effects::html_builder(),
        tile_builder,
        &[],
    ));
    let harness = build_with("t8", Some(user));
    std::fs::write(harness.folder.join("spark.html"), VALID_HTML).unwrap();
    harness.app.user_effects.rescan(&harness.folder);

    let saved = stack("stack:Glow", vec![layer("l1", "html:spark")]);
    assert_eq!(put_stack(&harness, &saved).await, StatusCode::OK);

    // It is in the effect list, with a generated description and its own needs.
    let effects = json(harness.router.clone().oneshot(request("GET", routes::EFFECTS)).await.unwrap()).await;
    let listed = effects["effects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|effect| effect["id"] == "stack:Glow")
        .expect("the stack is in the library");
    assert_eq!(listed["name"], "Glow");
    assert_eq!(listed["description"], "1 layer: Spark");

    // It activates through the normal route.
    let response = harness
        .router
        .clone()
        .oneshot(request_with_body(
            "POST",
            "/api/v1/effects/stack:Glow/activate",
            &serde_json::json!({ "props": {}, "preset": null }).to_string(),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(harness.engine.effect_id.lock().unwrap().clone(), Some("stack:Glow".to_string()));

    // Its tile is rendered with the seeded (tile) builders, and twice is the same bytes.
    let first = harness
        .router
        .clone()
        .oneshot(request("GET", "/api/v1/effects/stack:Glow/thumbnail"))
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let first_bytes = axum::body::to_bytes(first.into_body(), 8 * 1024 * 1024).await.unwrap();
    assert_eq!(tile_calls.load(Ordering::SeqCst), 1, "the tile builder built the layer");
    let second = harness
        .router
        .clone()
        .oneshot(request("GET", "/api/v1/effects/stack:Glow/thumbnail"))
        .await
        .unwrap();
    let second_bytes = axum::body::to_bytes(second.into_body(), 8 * 1024 * 1024).await.unwrap();
    assert_eq!(first_bytes, second_bytes, "the same stack renders the same tile");
    assert_eq!(tile_calls.load(Ordering::SeqCst), 1, "the second answer came from the cache");

    // Editing a layer moves the tiles cache key with the stack, so the tile changes.
    let mut edited = saved.clone();
    edited.layers[0].opacity = 40;
    assert_eq!(put_stack(&harness, &edited).await, StatusCode::OK);
    let third = harness
        .router
        .clone()
        .oneshot(request("GET", "/api/v1/effects/stack:Glow/thumbnail"))
        .await
        .unwrap();
    let third_status = third.status();
    let third_bytes = axum::body::to_bytes(third.into_body(), 8 * 1024 * 1024).await.unwrap();
    let calls = tile_calls.load(Ordering::SeqCst);
    let same = first_bytes == third_bytes;
    assert!(
        calls == 2,
        "the edited stack is rendered again: calls {calls}, status {third_status}, stacks generation {}, user generation {}, first {} bytes, third {} bytes, same {same}",
        harness.app.stacks.generation(),
        harness.app.user_effects.generation(),
        first_bytes.len(),
        third_bytes.len()
    );
    assert!(!same, "an edited layer changes the tile");
}

/// A stack tile whose layer lost its load to the clock is given up and tried again later, like
/// a user effect's tile that timed out: the stack is never cached as a picture without that
/// layer (#58). The layer's build is the real loader, so its top-level script runs past
/// `LOAD_BUDGET_MS` exactly as a busy machine's would.
#[tokio::test]
async fn a_stack_tile_whose_layer_ran_out_of_its_load_budget_is_a_load_timeout() {
    const BUSY_AT_LOAD: &str = r##"<head><title>Busy</title></head>
<body><canvas id="stage" width="8" height="8"></canvas></body>
<script>while (true) {}</script>"##;
    let builds = Arc::new(AtomicUsize::new(0));
    let real = canvas_daemon::user_effects::html_builder_seeded(1);
    let tile_builder: canvas_daemon::user_effects::TileBuilder = {
        let builds = Arc::clone(&builds);
        Arc::new(move |id: &str, _source: &str| {
            builds.fetch_add(1, Ordering::SeqCst);
            real(id, BUSY_AT_LOAD)
        })
    };
    let user = Arc::new(canvas_daemon::user_effects::UserEffects::with_stock_and_tiles(
        canvas_daemon::user_effects::html_builder(),
        tile_builder,
        &[],
    ));
    // A long retry interval, so nothing here depends on the clock: the retry after the interval is
    // the cache's own behaviour, tested for a user effect's tile in tests/api.rs
    // (a_tile_whose_load_ran_out_of_time_is_tried_again_after_the_retry_interval). This test
    // proves a stack tile reaches that same path: a load timeout, not a plain failure.
    let retry = Duration::from_secs(600);
    let cache = canvas_daemon::thumbnail::ThumbnailCache::with_limits(Duration::from_secs(30), retry);
    let harness = build_with_cache("t8-load-timeout", Some(user), cache);
    // The layer is a loaded user effect; its tile build is the real loader on the busy source.
    std::fs::write(harness.folder.join("busy.html"), VALID_HTML).unwrap();
    harness.app.user_effects.rescan(&harness.folder);

    let saved = stack("stack:Stalled", vec![layer("l1", "html:busy")]);
    assert_eq!(put_stack(&harness, &saved).await, StatusCode::OK);

    let ask = || {
        let router = harness.router.clone();
        async move {
            router
                .oneshot(request("GET", "/api/v1/effects/stack:Stalled/thumbnail"))
                .await
                .expect("the router answers")
        }
    };

    // The layer's build ran past its budget, so the stack's tile is given up, naming the layer.
    let response = ask().await;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    let body = json(response).await;
    let message = body.get("message").and_then(|m| m.as_str()).unwrap_or_default().to_string();
    assert!(message.contains("html:busy"), "the answer does not name the layer: {message}");
    assert!(message.contains("load budget"), "the answer does not name the budget: {message}");
    let after_the_first = builds.load(Ordering::SeqCst);
    assert_eq!(after_the_first, 1, "the layer was built once: {after_the_first}");

    // Inside the retry interval the timeout is remembered: the layer is not built again.
    assert_eq!(ask().await.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        builds.load(Ordering::SeqCst),
        after_the_first,
        "a stack tile's load timeout inside the retry interval was built again"
    );
}

// ================================================================ test 9

#[tokio::test]
async fn the_props_guard_and_the_two_delete_routes() {
    let harness = build("t9");
    let saved = stack("stack:Guarded", vec![layer("l1", "solid")]);
    assert_eq!(put_stack(&harness, &saved).await, StatusCode::OK);
    // A preset and a favourite, both keyed by the stack's id.
    let response = harness
        .router
        .clone()
        .oneshot(request_with_body(
            "POST",
            "/api/v1/effects/stack:Guarded/presets",
            &serde_json::json!({ "name": "Warm", "props": {} }).to_string(),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    harness
        .router
        .clone()
        .oneshot(request_with_body(
            "PUT",
            "/api/v1/effects/stack:Guarded/favorite",
            &serde_json::json!({ "favorite": true }).to_string(),
        ))
        .await
        .unwrap();

    // Activate it, so the active layout names it.
    harness
        .router
        .clone()
        .oneshot(request_with_body(
            "POST",
            "/api/v1/effects/stack:Guarded/activate",
            &serde_json::json!({ "props": {}, "preset": null }).to_string(),
        ))
        .await
        .unwrap();


    // The effect delete route names the stack route.
    let wrong_route = harness
        .router
        .clone()
        .oneshot(request("DELETE", "/api/v1/effects/stack:Guarded"))
        .await
        .unwrap();
    assert_eq!(wrong_route.status(), StatusCode::CONFLICT);
    let message = json(wrong_route).await["message"].as_str().unwrap_or_default().to_string();
    assert!(message.contains("/api/v1/stacks/"), "{message}");

    // Deleting the running stack is a conflict unless forced.
    let in_use = harness
        .router
        .clone()
        .oneshot(request("DELETE", &stack_path("stack:Guarded")))
        .await
        .unwrap();
    assert_eq!(in_use.status(), StatusCode::CONFLICT);
    let message = json(in_use).await["message"].as_str().unwrap_or_default().to_string();
    assert!(message.contains("Everything"), "the scene that plays it is named: {message}");

    let forced = harness
        .router
        .clone()
        .oneshot(request("DELETE", &format!("{}?force=true", stack_path("stack:Guarded"))))
        .await
        .unwrap();
    assert_eq!(forced.status(), StatusCode::OK);
    let answer = json(forced).await;
    assert_eq!(answer["presets_removed"], 1);
    assert_eq!(answer["favorite_removed"], true);
    assert_eq!(
        answer["note"],
        "Guarded was deleted, so the groups that played it are dark",
        "the lights went black and it says so, naming the stack (not its id)"
    );
    assert!(harness.app.stacks.get("stack:Guarded").is_none());
    let store = harness.app.store.read().await;
    assert!(!store.effects.presets.contains_key("stack:Guarded"));
    assert!(!store.effects.favorites.iter().any(|f| f == "stack:Guarded"));
    assert_eq!(
        harness.engine.effect_id.lock().unwrap().clone(),
        None,
        "the group of the scene that played the deleted stack is dark"
    );
}

// ================================================================ test 12
// ================================================================ test 13

#[tokio::test]
async fn the_export_carries_the_stacks_and_a_bundle_without_them_imports() {
    let harness = build("t13");
    let saved = stack("stack:Exported", vec![layer("l1", "solid")]);
    assert_eq!(put_stack(&harness, &saved).await, StatusCode::OK);

    let bundle = json(harness.router.clone().oneshot(request("GET", routes::CONFIG_EXPORT)).await.unwrap()).await;
    assert_eq!(bundle["stacks"].as_array().map(Vec::len), Some(1), "the export carries the stacks");

    // A bundle without the field imports, and replaces the saved stacks with none.
    let mut old = bundle.clone();
    old.as_object_mut().unwrap().remove("stacks");
    let imported = harness
        .router
        .clone()
        .oneshot(request_with_body("POST", routes::CONFIG_IMPORT, &old.to_string()))
        .await
        .unwrap();
    assert_eq!(imported.status(), StatusCode::OK, "a bundle without stacks imports");
    assert!(harness.app.stacks.get("stack:Exported").is_none());

    // A bundle whose stack names an HTML layer the machine does not have reports it Missing.
    let mut with_html = old.clone();
    with_html["stacks"] = serde_json::json!([
        { "id": "stack:Gone", "layers": [
            { "id": "l1", "name": "One", "effect": "html:not-here" }
        ] }
    ]);
    let imported = harness
        .router
        .clone()
        .oneshot(request_with_body("POST", routes::CONFIG_IMPORT, &with_html.to_string()))
        .await
        .unwrap();
    assert_eq!(imported.status(), StatusCode::OK);
    let detail = json(
        harness
            .router
            .clone()
            .oneshot(request("GET", &stack_path("stack:Gone")))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(detail["layers"][0]["status"], "missing_effect", "{detail}");
    let list = json(harness.router.clone().oneshot(request("GET", routes::STACKS)).await.unwrap()).await;
    assert_eq!(list["stacks"][0]["missing"], serde_json::json!(["l1"]));
    assert_eq!(list["stacks"][0]["html_layers"], 1);
}

// ================================================================ test 14

/// The compositor's frame cost, measured rather than asserted (D95.6 test 14). Run it by hand:
/// `cargo test -p canvas-daemon --test it stacks:: -- --ignored --nocapture`.
#[test]
#[ignore]
fn frame_cost_by_layer_count_and_scale() {
    let devices = desk_devices();
    for layers in [1usize, 3, 8] {
        {
            let built: Vec<StackLayer> = (1..=layers).map(|i| layer(&format!("l{i}"), "aurora")).collect();
            let stack = stack("stack:Cost", built);
            let leaves: LeafBuilder = Arc::new(|id: &str| {
                canvas_effects::create(id).ok_or_else(|| format!("no effect with the id {id}"))
            });
            let mut effect = stack_effect!(
                &stack,
                leaves,
                live_for(&stack),
                areas_for(&devices),
            )
            .with_clock(ManualClock::new().clock());
            effect.init(&Props::new());
            let mut canvas = Canvas::with_scale(canvas_core::SCENE_RENDER_SCALE);
            let inputs = Inputs::default();
            // Thirty frames of warm-up.
            for _ in 0..30 {
                effect.update(1.0 / 30.0, &mut canvas, &inputs);
            }
            let started = Instant::now();
            for _ in 0..60 {
                effect.update(1.0 / 30.0, &mut canvas, &inputs);
            }
            let each = started.elapsed().as_secs_f64() * 1000.0 / 60.0;
            println!("{layers} layers: {each:.3} ms/frame");
        }
    }

    // Eight layers, every one of them masked (#256): the cost of the masks is the cost of eight
    // more effect updates, so it is measured beside the unmasked eight.
    for (label, masked) in [("unmasked", false), ("masked", true)] {
        let built: Vec<StackLayer> = (1..=8)
            .map(|i| {
                let mut layer = layer(&format!("l{i}"), "aurora");
                if masked {
                    let mut mask = a_mask("fire");
                    mask.amount = 80;
                    layer.mask = Some(mask);
                }
                layer
            })
            .collect();
        let stack = stack("stack:CostMask", built);
        let leaves: LeafBuilder = Arc::new(|id: &str| {
            canvas_effects::create(id).ok_or_else(|| format!("no effect with the id {id}"))
        });
        let mut effect = stack_effect!(&stack, leaves, live_for(&stack), areas_for(&devices))
            .with_clock(ManualClock::new().clock());
        effect.init(&Props::new());
        let mut canvas = Canvas::with_scale(1.0);
        let inputs = Inputs::default();
        for _ in 0..30 {
            effect.update(1.0 / 30.0, &mut canvas, &inputs);
        }
        let started = Instant::now();
        for _ in 0..60 {
            effect.update(1.0 / 30.0, &mut canvas, &inputs);
        }
        let each = started.elapsed().as_secs_f64() * 1000.0 / 60.0;
        println!("8 layers, all {label}: {each:.3} ms/frame");
    }

    // The HTML layers, which are the slow kind: one layer each, over the group's canvas.
    let user = Arc::new(canvas_daemon::user_effects::UserEffects::with_stock(
        canvas_daemon::user_effects::html_builder(),
        canvas_daemon::user_effects::STOCK_EFFECTS,
    ));
    let leaves: LeafBuilder = {
        let user = Arc::clone(&user);
        Arc::new(move |id: &str| {
            user.create(id)
                .unwrap_or_else(|| canvas_effects::create(id).map(Ok).unwrap_or_else(|| Err(format!("no effect {id}"))))
        })
    };
    for (stem, _) in canvas_daemon::user_effects::STOCK_EFFECTS {
        {
            let stack = stack("stack:Html", vec![layer("l1", &format!("html:{stem}"))]);
            let mut effect = stack_effect!(&stack, Arc::clone(&leaves), live_for(&stack), areas_for(&devices))
                .with_clock(ManualClock::new().clock())
                .with_fps(Arc::new(std::sync::atomic::AtomicU32::new(30)));
            effect.init(&Props::new());
            let mut canvas = Canvas::with_scale(canvas_core::SCENE_RENDER_SCALE);
            let inputs = Inputs::default();
            for _ in 0..20 {
                effect.update(1.0 / 30.0, &mut canvas, &inputs);
            }
            let started = Instant::now();
            for _ in 0..180 {
                effect.update(1.0 / 30.0, &mut canvas, &inputs);
            }
            let each = started.elapsed().as_secs_f64() * 1000.0 / 180.0;
            println!("html {stem}: {each:.3} ms/frame");
        }
    }
}

/// The compositor's own buffers: eight layers over sixty frames, with the layer canvases never
/// reallocated after the first frame.
#[test]
fn the_compositor_does_not_allocate_per_frame() {
    let devices = desk_devices();
    let layers: Vec<StackLayer> = (1..=8).map(|i| layer(&format!("l{i}"), "solid")).collect();
    let stack = stack("stack:Budget", layers);
    let leaves: LeafBuilder = Arc::new(|id: &str| {
        canvas_effects::create(id).ok_or_else(|| format!("no effect with the id {id}"))
    });
    let mut effect = stack_effect!(&stack, leaves, live_for(&stack), areas_for(&devices))
        .with_clock(ManualClock::new().clock());
    effect.init(&Props::new());
    let mut canvas = Canvas::with_scale(canvas_core::SCENE_RENDER_SCALE);
    let inputs = Inputs::default();
    effect.update(1.0 / 30.0, &mut canvas, &inputs);
    let after_first = effect.layer_canvas_capacities();
    assert_eq!(after_first.len(), 8);
    for _ in 0..60 {
        effect.update(1.0 / 30.0, &mut canvas, &inputs);
    }
    assert_eq!(
        effect.layer_canvas_capacities(),
        after_first,
        "a layer's canvas was reallocated after the first frame"
    );
}

/// A layer whose `init` panics is faulted, and the rest of the stack keeps running: a panic in
/// one layer's start never unwinds into the engine (D95.3.6).
#[test]
fn a_layer_whose_init_panics_is_faulted_and_the_rest_run() {
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 4)])];
    let stack = stack("stack:Init", vec![layer("l1", "panicky"), layer("l2", "paint")]);
    let leaves: LeafBuilder = Arc::new(|id: &str| {
        if id == "panicky" {
            Ok(Box::new(PanickyInit) as Box<dyn Effect>)
        } else {
            Ok(Box::new(Paint {
                colour: [0.0, 1.0, 0.0],
                updates: Arc::new(AtomicU64::new(0)),
                cost: None,
                id: id.to_string(),
            }) as Box<dyn Effect>)
        }
    });
    let mut effect = stack_effect!(&stack, leaves, live_for(&stack), areas_for(&devices))
        .with_clock(ManualClock::new().clock());
    effect.init(&Props::new());
    assert_eq!(
        effect.layer_status("l1"),
        Some((StackLayerState::Faulted, None)),
        "the panicking layer is faulted"
    );

    let mut canvas = Canvas::with_scale(1.0);
    step(&mut effect, &mut canvas);
    assert_eq!(canvas.get(5, 5), [0.0, 1.0, 0.0], "the other layer still paints");
    assert_eq!(
        effect.layer_status("l2").map(|(state, _)| state),
        Some(StackLayerState::Ok),
        "the other layer is fine"
    );
}

/// A panic in the compositor's own frame work is a black frame for that frame, not an unwind
/// into the engine: the clock here panics where a compositor bug would.
#[test]
fn a_panic_in_the_compositor_clock_is_a_black_frame() {
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 4)])];
    let stack = stack("stack:Broken", vec![layer("l1", "paint")]);
    let clock: Clock = Arc::new(|| panic!("the compositor's own work panicked"));
    let mut effect = stack_effect!(
        &stack,
        paint_leaves(Arc::new(AtomicU64::new(0)), Arc::new(AtomicUsize::new(0)), [1.0, 0.0, 0.0], None),
        live_for(&stack),
        areas_for(&devices),
    )
    .with_clock(clock);
    effect.init(&Props::new());
    let mut canvas = Canvas::with_scale(1.0);
    canvas.fill([1.0, 1.0, 1.0]);
    effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    assert_eq!(canvas.get(5, 5), [0.0, 0.0, 0.0], "the frame is black");
    // The stack keeps running: a second frame is black too, and nothing unwinds.
    effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    assert_eq!(canvas.get(5, 5), [0.0, 0.0, 0.0]);
}

/// A tile's own failure unwinds through the layer's start: `StackEffect::init` hands the payload
/// on as it is, rather than faulting the layer and drawing a different picture.
#[test]
fn a_tile_failure_from_a_layers_init_is_handed_on_by_the_stacks_init() {
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 4)])];
    let stack = stack("stack:Tile", vec![layer("l1", "tile")]);
    let leaves: LeafBuilder = Arc::new(|_id: &str| Ok(Box::new(TileFailingInit) as Box<dyn Effect>));
    let mut effect = stack_effect!(&stack, leaves, live_for(&stack), areas_for(&devices))
        .with_clock(ManualClock::new().clock());
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        effect.init(&Props::new());
    }));
    let payload = outcome.expect_err("the tile failure is handed on, not swallowed");
    assert!(
        payload.downcast_ref::<canvas_daemon::thumbnail::TileFailure>().is_some(),
        "the payload is still the tile's own"
    );
}

/// A tile's own failure raised by a layer's `update` is handed on to the tile render too: the
/// stack tile is refused (`RenderError::Failed`) instead of being cached with that layer missing.
#[test]
fn a_tile_failure_from_a_layers_update_refuses_the_stack_tile() {
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 4)])];
    let stack = stack("stack:TileUpdate", vec![layer("l1", "tile-update")]);
    let leaves: LeafBuilder = Arc::new(|_id: &str| Ok(Box::new(TileFailingUpdate) as Box<dyn Effect>));
    let mut effect = stack_effect!(&stack, leaves, live_for(&stack), areas_for(&devices));
    let outcome = canvas_daemon::thumbnail::render_within(
        &mut effect,
        &Props::new(),
        Duration::from_secs(5),
    );
    match outcome {
        Err(canvas_daemon::thumbnail::RenderError::Failed(reason)) => {
            assert!(reason.contains("the layer's script failed"), "{reason}");
        }
        other => panic!("the stack tile was not refused: {other:?}"),
    }
}

/// A panic in the composite path is a black frame for that frame, not an unwind into the engine.
/// The panic here comes from a layer's output (it empties its own canvas), so `composite_layer`
/// reads past the picture.
#[test]
fn a_panic_in_the_composite_path_is_a_black_frame() {
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 4)])];
    let stack = stack("stack:BrokenLayer", vec![layer("l1", "broken")]);
    let leaves: LeafBuilder = Arc::new(|_id: &str| Ok(Box::new(BrokeItsCanvas) as Box<dyn Effect>));
    let mut effect = stack_effect!(&stack, leaves, live_for(&stack), areas_for(&devices))
        .with_clock(ManualClock::new().clock());
    effect.init(&Props::new());
    let mut canvas = Canvas::with_scale(1.0);
    canvas.fill([1.0, 1.0, 1.0]);
    step(&mut effect, &mut canvas);
    assert_eq!(canvas.get(5, 5), [0.0, 0.0, 0.0], "the frame is black");
    // The stack keeps running: the next frame is black too, and nothing unwinds.
    canvas.fill([1.0, 1.0, 1.0]);
    step(&mut effect, &mut canvas);
    assert_eq!(canvas.get(5, 5), [0.0, 0.0, 0.0]);
}

/// A layer that paints half its picture and then panics leaves no half-written canvas behind:
/// the faulted layer's picture is black, so its red does not reach the frame.
#[test]
fn a_layer_whose_update_panics_leaves_no_half_written_picture() {
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 4)])];
    let stack = stack("stack:Half", vec![layer("l1", "half")]);
    let frames = Arc::new(AtomicU64::new(0));
    let leaves: LeafBuilder = Arc::new({
        let frames = Arc::clone(&frames);
        move |_id: &str| {
            Ok(Box::new(HalfThenPanic { frames: Arc::clone(&frames) }) as Box<dyn Effect>)
        }
    });
    let mut effect = stack_effect!(&stack, leaves, live_for(&stack), areas_for(&devices))
        .with_clock(ManualClock::new().clock());
    effect.init(&Props::new());
    let mut canvas = Canvas::with_scale(1.0);
    step(&mut effect, &mut canvas);
    assert_eq!(canvas.get(5, 5), [1.0, 0.0, 0.0], "the first frame paints the top half");
    step(&mut effect, &mut canvas);
    assert_eq!(
        canvas.get(5, 5),
        [0.0, 0.0, 0.0],
        "the panicked layer's half-written canvas never reaches the frame"
    );
    assert_eq!(
        effect.layer_status("l1").map(|(state, _)| state),
        Some(StackLayerState::Faulted)
    );
}

/// One frame of a directly-built compositor, at the daemon's default step.
fn step(effect: &mut StackEffect, canvas: &mut Canvas) {
    effect.update(1.0 / 30.0, canvas, &Inputs::default());
}

/// The hold: 250 ms, 500 ms, 1 s, then Faulted, with the last picture composited throughout.
#[test]
fn a_slow_layer_is_held_for_growing_periods_then_faulted() {
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 4)])];
    let stack = stack("stack:Slow", vec![layer("l1", "html:slow")]);
    let updates = Arc::new(AtomicU64::new(0));
    let clock = ManualClock::new();
    let mut effect = stack_effect!(
        &stack,
        paint_leaves(
            updates.clone(),
            Arc::new(AtomicUsize::new(0)),
            [0.0, 1.0, 0.0],
            Some((clock.clone(), 20)),
        ),
        live_for(&stack),
        areas_for(&devices),
    )
    .with_clock(clock.clock())
    .with_fps(Arc::new(std::sync::atomic::AtomicU32::new(30)));
    effect.init(&Props::new());
    let mut canvas = Canvas::with_scale(1.0);

    // The first overrun holds the layer for 250 ms; it keeps its last picture while held.
    step(&mut effect, &mut canvas);
    assert_eq!(updates.load(Ordering::SeqCst), 1);
    assert_eq!(effect.layer_status("l1").map(|(state, _)| state), Some(StackLayerState::Held));
    clock.advance_ms(100);
    step(&mut effect, &mut canvas);
    assert_eq!(updates.load(Ordering::SeqCst), 1, "a held layer is not updated");
    assert_eq!(canvas.get(0, 0), [0.0, 1.0, 0.0], "a held layer keeps its last picture");

    // The trial after the hold overruns: a 500 ms hold from where that trial started.
    clock.advance_ms(151);
    step(&mut effect, &mut canvas);
    assert_eq!(updates.load(Ordering::SeqCst), 2, "the trial frame runs");
    clock.advance_ms(400);
    step(&mut effect, &mut canvas);
    assert_eq!(updates.load(Ordering::SeqCst), 2, "the second hold is 500 ms");
    // and once 500 ms have passed since the trial, it runs again: a 1 s hold.
    clock.advance_ms(100);
    step(&mut effect, &mut canvas);
    assert_eq!(updates.load(Ordering::SeqCst), 3);
    clock.advance_ms(900);
    step(&mut effect, &mut canvas);
    assert_eq!(updates.load(Ordering::SeqCst), 3, "the third hold is 1 s");
    clock.advance_ms(100);
    step(&mut effect, &mut canvas);
    assert_eq!(updates.load(Ordering::SeqCst), 4, "the trial after the third hold runs");
    assert_eq!(
        effect.layer_status("l1").map(|(state, _)| state),
        Some(StackLayerState::Faulted),
        "four overrunning updates in all, then the layer is faulted"
    );

    // Faulted: never updated again, still composited.
    for _ in 0..3 {
        clock.advance_ms(5000);
        step(&mut effect, &mut canvas);
    }
    assert_eq!(updates.load(Ordering::SeqCst), 4, "a faulted layer is never updated again");
    assert_eq!(canvas.get(0, 0), [0.0, 1.0, 0.0], "a faulted layer keeps its last picture");
}

/// A trial frame that fits resets the escalation to 250 ms.
#[test]
fn a_trial_frame_that_fits_resets_the_escalation() {
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 4)])];
    let stack = stack("stack:Resets", vec![layer("l1", "html:slow")]);
    let updates = Arc::new(AtomicU64::new(0));
    let clock = ManualClock::new();
    // A switch the test flips: the fake overruns while it is set.
    let slow = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let slow_in_layer = Arc::clone(&slow);
    let clock_in_layer = clock.clone();
    let updates_in_layer = Arc::clone(&updates);
    let leaves: LeafBuilder = Arc::new(move |id: &str| {
        Ok(Box::new(Switchable {
            colour: [1.0, 1.0, 0.0],
            updates: Arc::clone(&updates_in_layer),
            clock: clock_in_layer.clone(),
            slow: Arc::clone(&slow_in_layer),
            id: id.to_string(),
        }) as Box<dyn Effect>)
    });
    let mut effect = stack_effect!(&stack, leaves, live_for(&stack), areas_for(&devices))
        .with_clock(clock.clock())
        .with_fps(Arc::new(std::sync::atomic::AtomicU32::new(30)));
    effect.init(&Props::new());
    let mut canvas = Canvas::with_scale(1.0);

    // One overrun: held 250 ms.
    step(&mut effect, &mut canvas);
    assert_eq!(effect.layer_status("l1").map(|(state, _)| state), Some(StackLayerState::Held));
    // A fitting trial resets it.
    slow.store(false, Ordering::SeqCst);
    assert_eq!(html_budget(30), Duration::from_millis(8));
    clock.advance_ms(251);
    step(&mut effect, &mut canvas);
    assert_eq!(effect.layer_status("l1").map(|(state, _)| state), Some(StackLayerState::Ok));
    assert_eq!(updates.load(Ordering::SeqCst), 2);
    // An overrun after the reset holds for 250 ms again, not 500: 300 ms later it runs.
    slow.store(true, Ordering::SeqCst);
    step(&mut effect, &mut canvas);
    assert_eq!(effect.layer_status("l1").map(|(state, _)| state), Some(StackLayerState::Held));
    clock.advance_ms(300);
    step(&mut effect, &mut canvas);
    assert_eq!(updates.load(Ordering::SeqCst), 4, "the hold after a reset is 250 ms again");
}

/// A fake effect whose cost the test switches on and off.
struct Switchable {
    colour: [f32; 3],
    updates: Arc<AtomicU64>,
    clock: ManualClock,
    slow: Arc<std::sync::atomic::AtomicBool>,
    id: String,
}

impl Effect for Switchable {
    fn schema(&self) -> PropertySchema {
        PropertySchema {
            id: self.id.clone(),
            name: self.id.clone(),
            description: String::new(),
            needs: InputNeeds::default(),
            properties: Vec::new(),
            presets: Vec::new(),
            thumbnail: None,
        }
    }

    fn init(&mut self, _props: &Props) {}

    fn update(&mut self, _dt: f32, canvas: &mut Canvas, _inputs: &Inputs) {
        if self.slow.load(Ordering::SeqCst) {
            self.clock.advance_ms(20);
        }
        canvas.fill(self.colour);
        self.updates.fetch_add(1, Ordering::SeqCst);
    }
}

/// The properties of a stack's schema are namespaced, and the merged map comes apart again.
#[test]
fn the_schema_namespaces_every_layer_property() {
    let stack = stack(
        "stack:Namespaced",
        vec![
            layer("l1", "gradient"),
            layer("l2", "fire"),
        ],
    );
    let resolve = |id: &str| {
        canvas_effects::create(id).map(|effect| effect.schema())
    };
    let schema = stack::schema_for(&stack, &resolve);
    assert_eq!(schema.id, "stack:Namespaced");
    assert_eq!(schema.name, "Namespaced");
    assert_eq!(schema.description, "2 layers: Gradient, Fire");
    assert!(schema.properties.iter().all(|def| def.key.starts_with("l1.") || def.key.starts_with("l2.")));
    assert!(schema.properties.iter().any(|def| def.label.starts_with("Layer l1 · ")));
    let merged = stack::stack_props(&stack, &resolve);
    assert!(merged.keys().all(|key| key.starts_with("l1.") || key.starts_with("l2.")));
}

// ================================================================ test 10

/// An HTML effect with a prop the test changes without changing the structure.
const TINTED_HTML: &str = r##"<head>
  <title>Tinted</title>
  <meta property="tint" label="Tint" type="color" default="#ffcc00" />
</head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
  var c = document.getElementById("c");
  var ctx = c.getContext("2d");
  var x = 0;
  function draw() {
    ctx.fillStyle = "#101020";
    ctx.fillRect(0, 0, 320, 200);
    ctx.fillStyle = tint;
    ctx.fillRect(x, 40, 40, 40);
    x = (x + 4) % 280;
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;

/// Writes an HTML effect into the harness's folder and loads it.
fn add_html(harness: &Harness, file: &str, html: &str) {
    std::fs::write(harness.folder.join(file), html).expect("the effect file is written");
    harness.app.user_effects.rescan(&harness.folder);
}

/// Puts Solid on the lights and names it on the active scene: what a draft takes over from.
async fn prior_is_solid(harness: &Harness) {
    {
        let mut store = harness.app.store.write().await;
        if let Some(scene) = store.scenes.scenes.first_mut() {
            if let Some(group) = scene.groups.first_mut() {
                group.plays = canvas_proto::scene::Plays::Effect {
                    effect: "solid".into(),
                    props: Props::new(),
                };
            }
        }
        store.save_scenes().expect("the scenes are saved");
    }
    canvas_daemon::scenes::apply_active_ungated(&harness.app, false).await;
}

fn tint(hex: &str) -> canvas_proto::PropValue {
    canvas_proto::PropValue::Color(hex.parse().expect("a #rrggbb colour"))
}

#[tokio::test]
async fn the_stack_preview_runs_on_its_own_double_sinkless_engine() {
    let (user, _builds) = counting_user(None);
    let harness = build_with("t10-engine", Some(user));
    add_html(&harness, "Spark.html", VALID_HTML);
    let preview = stack("stack:Screen", vec![layer("l1", "html:Spark")]);

    let response = put_preview(&harness, &preview, "0123456789abcdef", 1).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = json(response).await;
    assert_eq!(body["applied"], true, "{body}");
    assert_eq!(body["running"], true, "{body}");
    assert_eq!(body["seq"], 1);
    assert_eq!(body["layers"][0]["id"], "l1");
    assert_eq!(body["layers"][0]["status"], "ok");

    // The preview engine has no device sink and was never given one.
    assert!(
        harness.preview_engine.sinks.lock().unwrap().is_empty(),
        "a preview must never have a device sink"
    );
    // 15 fps is its render rate and the sink's cap.
    assert_eq!(
        harness.preview_engine.fps.load(Ordering::SeqCst),
        canvas_proto::consts::PREVIEW_MAX_FPS
    );
    assert_eq!(harness.preview_engine.fps.load(Ordering::SeqCst), 15);
    // The group it shows reached it as the layout reached the main engine.
    assert!(!harness.preview_engine.scene.lock().unwrap().is_empty());
    // This harness does not run the daemon's startup, so it does not wire the capture
    // into the engines: neither engine has an input source here. The daemon's startup
    // does wire it (#1); see `tests/capture_wiring.rs`.
    assert!(harness.preview_engine.input_source.lock().unwrap().is_none());
    assert!(harness.engine.input_source.lock().unwrap().is_none());
    // The main engine was not touched by a preview.
    assert_eq!(*harness.engine.effect_id.lock().unwrap(), None);
    assert_eq!(
        harness.preview_engine.effect_id.lock().unwrap().clone(),
        Some("stack:Screen".to_string())
    );

    // `?stack=1` streams the preview engine; the plain socket still streams the running effect.
    let server = serve(harness.router.clone());
    let mut stack_socket = open_preview_socket(&server, "&stack=1").await;
    let stack_sink = preview_sink(&harness.preview_engine).await;
    submit_frame(&stack_sink, &[1, 2, 3, 4, 5, 6]);
    let frame = tokio::time::timeout(Duration::from_secs(5), read_binary_message(&mut stack_socket))
        .await
        .expect("a stack preview frame arrives");
    assert_eq!(frame, vec![2, 0, 1, 0, 1, 2, 3, 4, 5, 6], "width, height, then RGB");
    assert!(
        harness.engine.preview.lock().unwrap().is_none(),
        "the stack socket did not touch the main engine"
    );

    let mut main_socket = open_preview_socket(&server, "").await;
    let main_sink = preview_sink(&harness.engine).await;
    submit_frame(&main_sink, &[9, 9, 9, 8, 8, 8]);
    let frame = tokio::time::timeout(Duration::from_secs(5), read_binary_message(&mut main_socket))
        .await
        .expect("a running-effect frame arrives");
    assert_eq!(frame, vec![2, 0, 1, 0, 9, 9, 9, 8, 8, 8]);
    assert!(
        harness.preview_engine.preview.lock().unwrap().is_some(),
        "the plain socket did not take over the preview engine"
    );
}

#[tokio::test]
async fn a_preview_put_is_superseded_by_a_newer_epoch_or_sequence_and_delete_clears_it() {
    let harness = build("t10-sequence");
    let preview = stack("stack:Sup", vec![layer("l1", "solid")]);
    let page_a = "aaaaaaaaaaaaaaaa";
    let page_b = "bbbbbbbbbbbbbbbb";

    // An older page opens: its epoch owns the preview.
    let accepted = put_preview(&harness, &preview, page_a, 1).await;
    assert_eq!(accepted.status(), StatusCode::OK);
    assert_eq!(json(accepted).await["applied"], true);

    // A newer page (a reload or a second tab) wins and replaces the watermark.
    let accepted = put_preview(&harness, &preview, page_b, 1).await;
    assert_eq!(accepted.status(), StatusCode::OK);
    assert_eq!(json(accepted).await["applied"], true);

    // A lower sequence in the accepted epoch is superseded and says who owns the preview.
    let stale = put_preview(&harness, &preview, page_b, 0).await;
    assert_eq!(stale.status(), StatusCode::OK, "superseded is still a 200");
    let body = json(stale).await;
    assert_eq!(body["applied"], false);
    assert_eq!(body["epoch"], page_b);
    assert_eq!(body["seq"], 1);

    // The older tab, whose epoch was replaced, learns it lost even with a higher sequence.
    let older = put_preview(&harness, &preview, page_a, 99).await;
    assert_eq!(older.status(), StatusCode::OK);
    let body = json(older).await;
    assert_eq!(body["applied"], false);
    assert_eq!(body["epoch"], page_b);

    // A preview shares the two render slots with `POST /effects/preview`. A beat that starts no
    // build (the same structure, values only) is never refused as busy (#102 review); a new
    // structure, which would start a build, is.
    let first = harness.app.preview_slots.clone().try_acquire_owned().unwrap();
    let second = harness.app.preview_slots.clone().try_acquire_owned().unwrap();
    let same = put_preview(&harness, &preview, page_b, 2).await;
    assert_eq!(same.status(), StatusCode::OK, "a values-only beat takes no render slot");
    let other = stack("stack:Sup", vec![layer("l1", "solid"), layer("l2", "solid")]);
    let busy = put_preview(&harness, &other, page_b, 3).await;
    assert_eq!(busy.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        busy.headers().get("retry-after").and_then(|v| v.to_str().ok()),
        Some("1")
    );
    drop(first);
    drop(second);

    // DELETE drops the effect, paints black and clears the live sequence.
    let dropped = harness
        .router
        .clone()
        .oneshot(request("DELETE", routes::STACK_PREVIEW))
        .await
        .unwrap();
    assert_eq!(dropped.status(), StatusCode::OK);
    assert_eq!(json(dropped).await["running"], true);
    assert!(harness.app.stack_preview.snapshot().is_none());
    assert!(harness.app.stack_preview.watermark().is_none());
    assert_eq!(
        harness.preview_engine.effect_id.lock().unwrap().clone(),
        None,
        "the preview engine no longer shows the stack"
    );
    assert_eq!(*harness.preview_engine.props.lock().unwrap(), canvas_daemon::draft::black());

    // The older page does not take the preview back after the DELETE (item 4).
    let after = put_preview(&harness, &preview, page_a, 2).await;
    assert_eq!(after.status(), StatusCode::OK);
    let body = json(after).await;
    assert_eq!(body["applied"], false);
    assert_eq!(body["epoch"], page_b, "the newest page still owns the preview");

    // The newest page can take it again with its next PUT.
    let resumed = put_preview(&harness, &preview, page_b, 2).await;
    assert_eq!(resumed.status(), StatusCode::OK);
    assert_eq!(json(resumed).await["applied"], true);
}

#[tokio::test]
async fn a_preview_epoch_still_loses_after_forty_page_loads() {
    let harness = build("t10-forty");
    let preview = stack("stack:Forty", vec![layer("l1", "solid")]);
    let oldest = "0000000000000000";
    assert_eq!(
        json(put_preview(&harness, &preview, oldest, 1).await).await["applied"],
        true
    );
    for page in 1..=40u64 {
        let epoch = format!("{page:016x}");
        let answer = put_preview(&harness, &preview, &epoch, 1).await;
        assert_eq!(answer.status(), StatusCode::OK);
        assert_eq!(json(answer).await["applied"], true, "a new page always wins");
    }
    let stale = put_preview(&harness, &preview, oldest, 2).await;
    assert_eq!(stale.status(), StatusCode::OK);
    assert_eq!(
        json(stale).await["applied"],
        false,
        "the tab that owned the preview 40 loads ago is still older"
    );
}

#[tokio::test]
async fn preview_value_changes_never_rebuild_an_html_layer() {
    let (user, builds) = counting_user(None);
    let harness = build_with("t10-values", Some(user));
    add_html(&harness, "Tinted.html", TINTED_HTML);
    builds.store(0, Ordering::SeqCst);

    let mut preview = stack("stack:Tuned", vec![layer("l1", "html:Tinted")]);
    let first = put_preview(&harness, &preview, "eeeeeeeeeeeeeeee", 1).await;
    assert_eq!(first.status(), StatusCode::OK);
    assert_eq!(builds.load(Ordering::SeqCst), 1, "the first preview built the layer");

    // A props change, a blend change, an opacity drag, a visibility toggle and an area change
    // are all values: the structure (layer ids, effects, HTML source) did not move.
    preview.layers[0].props.insert("tint".into(), tint("#2200ff"));
    assert_eq!(put_preview(&harness, &preview, "eeeeeeeeeeeeeeee", 2).await.status(), StatusCode::OK);

    preview.layers[0].blend = BlendMode::Add;
    assert_eq!(put_preview(&harness, &preview, "eeeeeeeeeeeeeeee", 3).await.status(), StatusCode::OK);

    for (seq, opacity) in [(4, 90), (5, 70), (6, 50), (7, 30)] {
        preview.layers[0].opacity = opacity;
        assert_eq!(put_preview(&harness, &preview, "eeeeeeeeeeeeeeee", seq).await.status(), StatusCode::OK);
    }

    preview.layers[0].visible = false;
    assert_eq!(put_preview(&harness, &preview, "eeeeeeeeeeeeeeee", 8).await.status(), StatusCode::OK);

    preview.layers[0].area = LayerArea::Rect { x: 10.0, y: 20.0, width: 100.0, height: 50.0 };
    assert_eq!(put_preview(&harness, &preview, "eeeeeeeeeeeeeeee", 9).await.status(), StatusCode::OK);

    assert_eq!(
        builds.load(Ordering::SeqCst),
        1,
        "no value ever rebuilt the HTML layer"
    );
    // The values still reached the effect through the running instance.
    let props = harness.preview_engine.props.lock().unwrap().clone();
    assert_eq!(props.get("l1.tint"), Some(&tint("#2200ff")));
}

#[tokio::test]
async fn two_preview_puts_out_of_order_leave_the_newer_one_on_screen() {
    let held = HeldBuild::new();
    let (user, _builds) = counting_user(Some(held.hold));
    let harness = build_with("t10-order", Some(user));
    add_html(&harness, "Tinted.html", TINTED_HTML);
    add_html(&harness, "Other.html", &TINTED_HTML.replace("Tinted", "Other"));

    // Two structures: a different HTML file is a different build, not a value.
    let mut red = stack("stack:Order", vec![layer("l1", "html:Tinted")]);
    red.layers[0].props.insert("tint".into(), tint("#ff0000"));
    let mut green = stack("stack:Order", vec![layer("l1", "html:Other")]);
    green.layers[0].props.insert("tint".into(), tint("#00ff00"));

    // The first PUT's build is held open.
    held.armed.store(true, Ordering::SeqCst);
    let first_router = harness.router.clone();
    let first_body =
        serde_json::json!({ "stack": red, "epoch": "eeeeeeeeeeeeeeee", "seq": 1 }).to_string();
    let first = tokio::spawn(async move {
        first_router
            .oneshot(request_with_body("PUT", routes::STACK_PREVIEW, &first_body))
            .await
            .expect("the router answers")
    });
    wait_started(held.started).await;

    // The newer PUT takes the route over and builds beside the held one; it does not wait for
    // the build it superseded.
    let newer_router = harness.router.clone();
    let newer_body =
        serde_json::json!({ "stack": green, "epoch": "eeeeeeeeeeeeeeee", "seq": 2 }).to_string();
    let newer = tokio::spawn(async move {
        newer_router
            .oneshot(request_with_body("PUT", routes::STACK_PREVIEW, &newer_body))
            .await
            .expect("the router answers")
    });
    // The newer PUT has taken the route over once its sequence owns the watermark.
    for _ in 0..2_000 {
        if harness.app.stack_preview.watermark() == Some(("eeeeeeeeeeeeeeee".to_string(), 2)) {
            break;
        }
        tokio::task::yield_now().await;
    }

    held.go.send(()).expect("the first build is released");
    let older = first.await.expect("the task ends");
    assert_eq!(older.status(), StatusCode::OK);
    assert_eq!(json(older).await["applied"], false, "the superseded build landed nowhere");

    let newer = newer.await.expect("the task ends");
    assert_eq!(newer.status(), StatusCode::OK);
    assert_eq!(json(newer).await["applied"], true);

    let props = harness.preview_engine.props.lock().unwrap().clone();
    assert_eq!(
        props.get("l1.tint"),
        Some(&tint("#00ff00")),
        "the late older build did not land over the newer one"
    );
    assert_eq!(
        harness.preview_engine.effect_id.lock().unwrap().clone(),
        Some("stack:Order".to_string())
    );
}

// ================================================================ test 11

#[tokio::test]
async fn a_stack_draft_builds_once_across_its_values_and_a_save() {
    let (user, builds) = counting_user(None);
    let harness = build_with("t11-save", Some(user));
    add_html(&harness, "Tinted.html", TINTED_HTML);
    builds.store(0, Ordering::SeqCst);
    prior_is_solid(&harness).await;

    let mut draft_stack = stack("stack:Session", vec![layer("l1", "html:Tinted")]);
    let first = put_stack_draft(&harness, &draft_stack, "eeeeeeeeeeeeeeee", 1).await;
    assert_eq!(first.status(), StatusCode::OK);
    let status: canvas_proto::api::DraftStatus =
        serde_json::from_value(json(first).await).expect("a DraftStatus");
    assert_eq!(status.applied, Some(true));
    assert!(status.active);
    assert_eq!(status.id.as_deref(), Some("stack:Session"));
    assert_eq!(status.epoch.as_deref(), Some("eeeeeeeeeeeeeeee"));
    assert_eq!(status.seq, Some(1));
    assert_eq!(builds.load(Ordering::SeqCst), 1, "the draft built the layer once");
    assert_eq!(
        harness.engine.effect_id.lock().unwrap().clone(),
        Some("stack:Session".to_string()),
        "the stack draft reached the main engine"
    );

    // An opacity drag, a blend change, a visibility toggle and an area change are values.
    for (seq, opacity) in [(2, 90), (3, 70), (4, 50), (5, 30)] {
        draft_stack.layers[0].opacity = opacity;
        let response = put_stack_draft(&harness, &draft_stack, "eeeeeeeeeeeeeeee", seq).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(json(response).await["applied"], true);
    }
    draft_stack.layers[0].blend = BlendMode::Add;
    assert_eq!(put_stack_draft(&harness, &draft_stack, "eeeeeeeeeeeeeeee", 6).await.status(), StatusCode::OK);
    draft_stack.layers[0].visible = false;
    assert_eq!(put_stack_draft(&harness, &draft_stack, "eeeeeeeeeeeeeeee", 7).await.status(), StatusCode::OK);
    draft_stack.layers[0].area = LayerArea::Rect { x: 4.0, y: 8.0, width: 80.0, height: 40.0 };
    assert_eq!(put_stack_draft(&harness, &draft_stack, "eeeeeeeeeeeeeeee", 8).await.status(), StatusCode::OK);

    assert_eq!(
        builds.load(Ordering::SeqCst),
        1,
        "opacity, blend, visibility and area never rebuilt the layer"
    );

    // Save (write the file, then activate) reuses the running effect: one build for the session.
    assert_eq!(put_stack(&harness, &draft_stack).await, StatusCode::OK);
    let activated = harness
        .router
        .clone()
        .oneshot(request_with_body(
            "POST",
            &routes::EFFECT_ACTIVATE.replace("{id}", "stack:Session"),
            &serde_json::json!({ "props": {}, "preset": null }).to_string(),
        ))
        .await
        .unwrap();
    assert_eq!(activated.status(), StatusCode::OK);
    assert_eq!(
        builds.load(Ordering::SeqCst),
        2,
        "the stack moved from the takeover group to the scene's group, so it was built again"
    );
    assert!(!harness.app.draft.is_active(), "an activate drops the draft");
    assert_eq!(
        harness.engine.effect_id.lock().unwrap().clone(),
        Some("stack:Session".to_string())
    );
}

/// The props the group that plays the stack runs with.
fn stack_group_props(harness: &Harness, id: &str) -> Props {
    let scene = harness.engine.scene.lock().unwrap().clone();
    scene
        .iter()
        .find(|(_, effect, _)| effect.as_deref() == Some(id))
        .map(|(_, _, props)| props.clone())
        .unwrap_or_default()
}

/// A stack that is already running takes its new values on the group that plays it: while a
/// scene runs, the legacy path's one effect is never touched.
#[tokio::test]
async fn a_running_stack_takes_its_new_values_on_the_group_that_plays_it() {
    let (user, builds) = counting_user(None);
    let harness = build_with("t11-reuse", Some(user));
    add_html(&harness, "Tinted.html", TINTED_HTML);
    prior_is_solid(&harness).await;
    // The scene is on the lights: the groups are what play.
    canvas_daemon::scenes::apply_active(&harness.app, false).await;

    // The stack is saved with a value and played on the scene's group.
    let mut saved = stack("stack:Reuse", vec![layer("l1", "html:Tinted")]);
    saved.layers[0].props.insert("tint".into(), tint("#ff0000"));
    assert_eq!(put_stack(&harness, &saved).await, StatusCode::OK);
    let activated = harness
        .router
        .clone()
        .oneshot(request_with_body(
            "POST",
            &routes::EFFECT_ACTIVATE.replace("{id}", "stack:Reuse"),
            &serde_json::json!({ "props": {}, "preset": null }).to_string(),
        ))
        .await
        .unwrap();
    assert_eq!(activated.status(), StatusCode::OK);
    let built = builds.load(Ordering::SeqCst);
    assert_eq!(
        stack_group_props(&harness, "stack:Reuse").get("l1.tint"),
        Some(&tint("#ff0000")),
        "the group plays the stack with its value"
    );

    // The same stack with another value: it is running, so it is reused and not rebuilt.
    saved.layers[0].props.insert("tint".into(), tint("#00ff00"));
    assert_eq!(put_stack(&harness, &saved).await, StatusCode::OK);
    let activated = harness
        .router
        .clone()
        .oneshot(request_with_body(
            "POST",
            &routes::EFFECT_ACTIVATE.replace("{id}", "stack:Reuse"),
            &serde_json::json!({ "props": {}, "preset": null }).to_string(),
        ))
        .await
        .unwrap();
    assert_eq!(activated.status(), StatusCode::OK);
    assert_eq!(
        builds.load(Ordering::SeqCst),
        built,
        "the running stack was not rebuilt"
    );

    // The value is on the group that plays the stack.
    assert_eq!(
        stack_group_props(&harness, "stack:Reuse").get("l1.tint"),
        Some(&tint("#00ff00")),
        "the group has the new value"
    );
}

#[tokio::test]
async fn a_stack_draft_restores_the_prior_on_stop_and_on_expiry() {
    let (user, _builds) = counting_user(None);
    let harness = build_with("t11-restore", Some(user));
    add_html(&harness, "Tinted.html", TINTED_HTML);
    prior_is_solid(&harness).await;
    let draft_stack = stack("stack:Restore", vec![layer("l1", "html:Tinted")]);

    assert_eq!(put_stack_draft(&harness, &draft_stack, "eeeeeeeeeeeeeeee", 1).await.status(), StatusCode::OK);
    assert_eq!(
        harness.engine.effect_id.lock().unwrap().clone(),
        Some("stack:Restore".to_string())
    );
    let stopped = harness
        .router
        .clone()
        .oneshot(request("DELETE", routes::EFFECT_DRAFT))
        .await
        .unwrap();
    assert_eq!(stopped.status(), StatusCode::OK);
    assert_eq!(
        harness.engine.effect_id.lock().unwrap().clone(),
        Some("solid".to_string()),
        "Stop put the prior effect back"
    );
    assert!(!harness.app.draft.is_active());

    // The lease runs out on the injected clock: the prior comes back without a Stop.
    assert_eq!(put_stack_draft(&harness, &draft_stack, "eeeeeeeeeeeeeeee", 2).await.status(), StatusCode::OK);
    assert_eq!(
        harness.engine.effect_id.lock().unwrap().clone(),
        Some("stack:Restore".to_string())
    );
    harness
        .draft_clock
        .advance(canvas_proto::consts::DRAFT_LEASE + Duration::from_secs(1));
    let state = harness
        .router
        .clone()
        .oneshot(request("GET", routes::EFFECT_DRAFT))
        .await
        .unwrap();
    let state: canvas_proto::api::DraftStatus =
        serde_json::from_value(json(state).await).expect("a DraftStatus");
    assert!(!state.active, "the lease ended");
    assert_eq!(
        harness.engine.effect_id.lock().unwrap().clone(),
        Some("solid".to_string()),
        "expiry put the prior effect back"
    );
}

#[tokio::test]
async fn a_stop_during_a_slow_stack_build_answers_without_waiting() {
    let armed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (started_tx, started) = std::sync::mpsc::channel::<()>();
    let (go, go_rx) = std::sync::mpsc::channel::<()>();
    let (user, _builds) =
        counting_user(Some((Arc::clone(&armed), started_tx, Arc::new(Mutex::new(go_rx)))));
    let harness = build_with("t11-slow", Some(user));
    add_html(&harness, "Tinted.html", TINTED_HTML);
    add_html(&harness, "Other.html", &TINTED_HTML.replace("Tinted", "Other"));
    prior_is_solid(&harness).await;

    let first = stack("stack:Slow", vec![layer("l1", "html:Tinted")]);
    assert_eq!(put_stack_draft(&harness, &first, "eeeeeeeeeeeeeeee", 1).await.status(), StatusCode::OK);

    // A structure change: another HTML file, whose build is held open.
    armed.store(true, Ordering::SeqCst);
    let changed = stack("stack:Slow", vec![layer("l1", "html:Other")]);
    let slow_router = harness.router.clone();
    let slow_body = stack_draft_body(&changed, "eeeeeeeeeeeeeeee", 2);
    let slow = tokio::spawn(async move {
        slow_router
            .oneshot(request_with_body("PUT", routes::EFFECT_DRAFT, &slow_body))
            .await
            .expect("the router answers")
    });
    tokio::task::spawn_blocking(move || {
        started
            .recv_timeout(Duration::from_secs(10))
            .expect("the slow build started")
    })
    .await
    .expect("the wait ends");

    // Stop answers while the build is still running, and puts the prior effect back.
    let stop = harness
        .router
        .clone()
        .oneshot(request("DELETE", routes::EFFECT_DRAFT))
        .await
        .unwrap();
    assert_eq!(stop.status(), StatusCode::OK);
    assert_eq!(
        harness.engine.effect_id.lock().unwrap().clone(),
        Some("solid".to_string()),
        "Stop did not wait for the build"
    );
    assert!(!harness.app.draft.is_active());

    go.send(()).expect("the build is released");
    let late = slow.await.expect("the task ends");
    assert_eq!(late.status(), StatusCode::OK);
    assert_eq!(
        json(late).await["applied"],
        false,
        "the build that finished after Stop did not land"
    );
    assert_eq!(
        harness.engine.effect_id.lock().unwrap().clone(),
        Some("solid".to_string()),
        "the stopped draft stayed off the lights"
    );
}

// ================================================================ round 2 (job 72)

/// A page epoch: exactly the 16 hexadecimal characters the builder makes.
fn page(n: u64) -> String {
    format!("{n:016x}")
}

/// A build a test holds open.
struct HeldBuild {
    /// Arms the next build and tells the test when it started.
    hold: BuildHold,
    /// The flag that arms the next build.
    armed: Arc<std::sync::atomic::AtomicBool>,
    /// Says the held build started.
    started: std::sync::mpsc::Receiver<()>,
    /// Releases the held build.
    go: std::sync::mpsc::Sender<()>,
}

impl HeldBuild {
    fn new() -> Self {
        let armed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (started_tx, started) = std::sync::mpsc::channel::<()>();
        let (go, go_rx) = std::sync::mpsc::channel::<()>();
        Self {
            hold: (Arc::clone(&armed), started_tx, Arc::new(Mutex::new(go_rx))),
            armed,
            started,
            go,
        }
    }
}

/// Waits for a held build to start, without a sleep over 100 ms.
async fn wait_started(started: std::sync::mpsc::Receiver<()>) {
    tokio::task::spawn_blocking(move || {
        started
            .recv_timeout(Duration::from_secs(10))
            .expect("the held build started")
    })
    .await
    .expect("the wait ends");
}

/// A user-effects library whose builder counts each effect's builds and can hold one open.
///
/// The test says which effects to hold, waits for a held build to start, and releases it by
/// effect id. Nothing here waits on a clock: a build that waits for another one never announces
/// itself at all, so the hang guard names the wait rather than the machine's speed.
struct GatedUser {
    user: Arc<canvas_daemon::user_effects::UserEffects>,
    /// The same builder, for a route that takes a builder of its own (the HTML draft).
    builder: canvas_daemon::user_effects::Builder,
    /// The effect ids whose next build is held.
    armed: Arc<Mutex<Vec<String>>>,
    /// Names each held build as it starts.
    started: tokio::sync::mpsc::UnboundedReceiver<String>,
    /// Releases the held build of an effect id.
    releases: Arc<Mutex<std::collections::HashMap<String, std::sync::mpsc::Sender<()>>>>,
    /// How many builds each effect id has had.
    builds: Arc<Mutex<std::collections::HashMap<String, usize>>>,
}

impl GatedUser {
    fn new() -> Self {
        let base = canvas_daemon::user_effects::html_builder();
        let armed = Arc::new(Mutex::new(Vec::new()));
        let releases = Arc::new(Mutex::new(std::collections::HashMap::new()));
        let builds = Arc::new(Mutex::new(std::collections::HashMap::new()));
        let (started, started_rx) = tokio::sync::mpsc::unbounded_channel();
        let builder: canvas_daemon::user_effects::Builder = {
            let armed = Arc::clone(&armed);
            let releases = Arc::clone(&releases);
            let builds = Arc::clone(&builds);
            let started = started.clone();
            Arc::new(move |id: &str, source: &str| {
                *builds
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .entry(id.to_string())
                    .or_insert(0) += 1;
                let held = {
                    let mut armed = armed.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                    match armed.iter().position(|file| file == id) {
                        Some(at) => {
                            armed.remove(at);
                            true
                        }
                        None => false,
                    }
                };
                if held {
                    let (go, wait) = std::sync::mpsc::channel();
                    releases
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .insert(id.to_string(), go);
                    let _ = started.send(id.to_string());
                    let _ = wait.recv();
                }
                base(id, source)
            })
        };
        Self {
            user: Arc::new(canvas_daemon::user_effects::UserEffects::new(Arc::clone(&builder))),
            builder,
            armed,
            started: started_rx,
            releases,
            builds,
        }
    }

    /// The builder, for a route that carries one of its own (the HTML draft).
    fn builder(&self) -> canvas_daemon::user_effects::Builder {
        Arc::clone(&self.builder)
    }

    /// Holds the next build of `id`.
    fn hold(&self, id: &str) {
        self.armed
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(id.to_string());
    }

    /// Releases the held build of `id` the test waited for.
    fn release(&self, id: &str) {
        let sender = self
            .releases
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(id)
            .unwrap_or_else(|| panic!("no held build of {id} to release"));
        sender.send(()).expect("the held build waits");
    }

    fn builds_of(&self, id: &str) -> usize {
        self.builds
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(id)
            .copied()
            .unwrap_or(0)
    }

    /// Forgets the builds the setup made, so a test counts only what it asks for.
    fn forget_counts(&self) {
        self.builds
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clear();
    }

    /// Releases every build still held when the test ends, so a failed test's blocking thread
    /// finishes and the test binary can report the failure instead of waiting on it.
    fn release_all(&self) {
        for (_, sender) in self
            .releases
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .drain()
        {
            let _ = sender.send(());
        }
    }

    /// Waits (with a hang guard) for the build of `id` to start.
    async fn wait_started(&mut self, id: &str) {
        let wanted = id.to_string();
        let wait = async {
            while let Some(started) = self.started.recv().await {
                if started == wanted {
                    return;
                }
            }
            panic!("the build of {wanted} never started");
        };
        tokio::time::timeout(Duration::from_secs(5), wait)
            .await
            .unwrap_or_else(|_| {
                panic!("the build of {wanted} did not start; it is waiting for another build")
            });
    }
}

impl Drop for GatedUser {
    fn drop(&mut self) {
        self.release_all();
    }
}

/// A preview PUT of `stack` on `router`, so a test can spawn it.
fn spawn_preview(
    router: axum::Router,
    stack: &Stack,
    epoch: &str,
    seq: u64,
) -> tokio::task::JoinHandle<axum::response::Response> {
    let body = serde_json::json!({ "stack": stack, "epoch": epoch, "seq": seq }).to_string();
    tokio::spawn(async move {
        router
            .oneshot(request_with_body("PUT", routes::STACK_PREVIEW, &body))
            .await
            .expect("the router answers")
    })
}

/// A stack draft PUT of `stack` on `router`, so a test can spawn it.
fn spawn_stack_draft(
    router: axum::Router,
    stack: &Stack,
    epoch: &str,
    seq: u64,
) -> tokio::task::JoinHandle<axum::response::Response> {
    let body = stack_draft_body(stack, epoch, seq);
    tokio::spawn(async move {
        router
            .oneshot(request_with_body("PUT", routes::EFFECT_DRAFT, &body))
            .await
            .expect("the router answers")
    })
}

/// Awaits a spawned PUT, failing with `what` when it did not finish in the hang guard.
async fn answered(
    what: &str,
    put: tokio::task::JoinHandle<axum::response::Response>,
) -> axum::response::Response {
    tokio::time::timeout(Duration::from_secs(5), put)
        .await
        .unwrap_or_else(|_| panic!("{what}"))
        .expect("the task ends")
}

#[tokio::test]
async fn a_stack_draft_build_slower_than_the_beat_still_lands_once() {
    let held = HeldBuild::new();
    let (user, builds) = counting_user(Some(held.hold));
    let harness = build_with("r2-draft-beats", Some(user));
    add_html(&harness, "Tinted.html", TINTED_HTML);
    builds.store(0, Ordering::SeqCst);
    prior_is_solid(&harness).await;
    let epoch = page(0xd1);
    let draft_stack = stack("stack:Slowbeat", vec![layer("l1", "html:Tinted")]);

    // The first PUT's build is held open, as a slow HTML layer would be.
    held.armed.store(true, Ordering::SeqCst);
    let first_router = harness.router.clone();
    let first_body = stack_draft_body(&draft_stack, &epoch, 1);
    let first = tokio::spawn(async move {
        first_router
            .oneshot(request_with_body("PUT", routes::EFFECT_DRAFT, &first_body))
            .await
            .expect("the router answers")
    });
    wait_started(held.started).await;

    // Beats arrive faster than the build: each one joins it instead of starting another.
    for seq in 2..=6 {
        let beat = put_stack_draft(&harness, &draft_stack, &epoch, seq).await;
        assert_eq!(beat.status(), StatusCode::OK);
        assert_eq!(
            json(beat).await["applied"],
            true,
            "a beat of the same structure is not superseded"
        );
    }
    assert_eq!(builds.load(Ordering::SeqCst), 1, "one build for six beats");

    held.go.send(()).expect("the build is released");
    let landed = first.await.expect("the task ends");
    assert_eq!(landed.status(), StatusCode::OK);
    assert_eq!(json(landed).await["applied"], true);
    assert_eq!(
        harness.engine.effect_id.lock().unwrap().clone(),
        Some("stack:Slowbeat".to_string()),
        "the build that outlived the beats landed"
    );
    assert!(harness.app.draft.is_active());
    assert_eq!(builds.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_preview_build_slower_than_the_beat_still_lands_once() {
    let held = HeldBuild::new();
    let (user, builds) = counting_user(Some(held.hold));
    let harness = build_with("r2-preview-beats", Some(user));
    add_html(&harness, "Tinted.html", TINTED_HTML);
    builds.store(0, Ordering::SeqCst);
    let epoch = page(0xd2);
    let preview = stack("stack:Quickview", vec![layer("l1", "html:Tinted")]);

    // The preview's first open builds; its build is held open.
    held.armed.store(true, Ordering::SeqCst);
    let first_router = harness.router.clone();
    let first_body =
        serde_json::json!({ "stack": preview, "epoch": epoch, "seq": 1 }).to_string();
    let first = tokio::spawn(async move {
        first_router
            .oneshot(request_with_body("PUT", routes::STACK_PREVIEW, &first_body))
            .await
            .expect("the router answers")
    });
    wait_started(held.started).await;

    for seq in 2..=6 {
        let beat = put_preview(&harness, &preview, &epoch, seq).await;
        assert_eq!(beat.status(), StatusCode::OK);
        assert_eq!(
            json(beat).await["applied"],
            true,
            "a beat of the structure already building joins it"
        );
    }
    assert_eq!(builds.load(Ordering::SeqCst), 1, "one build for six PUTs");

    held.go.send(()).expect("the build is released");
    let landed = first.await.expect("the task ends");
    assert_eq!(landed.status(), StatusCode::OK);
    let body = json(landed).await;
    assert_eq!(body["applied"], true);
    assert_eq!(body["running"], true);
    assert_eq!(
        harness.preview_engine.effect_id.lock().unwrap().clone(),
        Some("stack:Quickview".to_string()),
        "the preview that outlived the beats landed"
    );
    assert_eq!(builds.load(Ordering::SeqCst), 1);
}

// ================================================================ superseded builds (#102, part 2)

/// The two structures the superseded-build tests move between. Both are the same stack id, so
/// the structure hash is the only identity: a layer's HTML file decides it.
fn superseded_pair() -> (Stack, Stack) {
    let mut older = stack("stack:Newest", vec![layer("l1", "html:Tinted")]);
    older.layers[0].props.insert("tint".into(), tint("#ff0000"));
    let mut newer = stack("stack:Newest", vec![layer("l1", "html:Other")]);
    newer.layers[0].props.insert("tint".into(), tint("#00ff00"));
    (older, newer)
}

/// A harness with both structures' files, and a builder the test can hold.
fn superseded_harness(tag: &str) -> (Harness, GatedUser) {
    let gated = GatedUser::new();
    let harness = build_with(tag, Some(Arc::clone(&gated.user)));
    add_html(&harness, "Tinted.html", TINTED_HTML);
    add_html(&harness, "Other.html", &TINTED_HTML.replace("Tinted", "Other"));
    (harness, gated)
}

fn engine_tint(engine: &FakeEngine) -> Option<canvas_proto::PropValue> {
    engine.props.lock().unwrap().get("l1.tint").cloned()
}

#[tokio::test]
async fn a_preview_beat_does_not_wait_for_a_superseded_build() {
    let (harness, mut gated) = superseded_harness("r3-preview-newest");
    gated.forget_counts();
    let epoch = page(0xe1);
    let (older, newer) = superseded_pair();

    // The older structure's build is held open, as a slow HTML layer would be.
    gated.hold("html:Tinted");
    let older_put = spawn_preview(harness.router.clone(), &older, &epoch, 1);
    gated.wait_started("html:Tinted").await;

    // The newer request takes the route over and starts its own build now.
    gated.hold("html:Other");
    let newer_put = spawn_preview(harness.router.clone(), &newer, &epoch, 2);
    gated.wait_started("html:Other").await;

    // It finishes while the superseded build is still held: the newest beat never waited.
    gated.release("html:Other");
    let answer = answered(
        "the newest PUT waited for the superseded build",
        newer_put,
    )
    .await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(json(answer).await["applied"], true);
    assert_eq!(engine_tint(&harness.preview_engine), Some(tint("#00ff00")));

    // The superseded build still finishes, and its result lands nowhere.
    gated.release("html:Tinted");
    let answer = answered("the released superseded build did not finish", older_put).await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(json(answer).await["applied"], false);
    assert_eq!(
        engine_tint(&harness.preview_engine),
        Some(tint("#00ff00")),
        "the newer result stayed on screen"
    );
}

#[tokio::test]
async fn a_preview_structure_that_comes_back_rejoins_its_running_build() {
    let (harness, mut gated) = superseded_harness("r3-preview-rejoin");
    gated.forget_counts();
    let epoch = page(0xe2);
    let (older, newer) = superseded_pair();

    // Y is building and held; X takes the route over and lands beside it.
    gated.hold("html:Tinted");
    let older_put = spawn_preview(harness.router.clone(), &older, &epoch, 1);
    gated.wait_started("html:Tinted").await;
    let answer = tokio::time::timeout(
        Duration::from_secs(5),
        put_preview(&harness, &newer, &epoch, 2),
    )
    .await
    .expect("the newer structure landed without waiting for the held build");
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(json(answer).await["applied"], true);
    assert_eq!(engine_tint(&harness.preview_engine), Some(tint("#00ff00")));

    // Y comes back: it rejoins the build still making Y, not a second one.
    let answer = tokio::time::timeout(
        Duration::from_secs(5),
        put_preview(&harness, &older, &epoch, 3),
    )
    .await
    .expect("Y rejoined its running build instead of queuing a second one");
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(json(answer).await["applied"], true);
    assert_eq!(
        gated.builds_of("html:Tinted"),
        1,
        "Y was built once, not once per request"
    );

    // The joined build lands, because the newest request re-tokenised it.
    gated.release("html:Tinted");
    let answer = answered("the rejoined build did not finish", older_put).await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(json(answer).await["applied"], true);
    assert_eq!(engine_tint(&harness.preview_engine), Some(tint("#ff0000")));
    assert_eq!(gated.builds_of("html:Tinted"), 1);
}

#[tokio::test]
async fn a_stale_preview_build_never_replaces_a_newer_result() {
    let (harness, mut gated) = superseded_harness("r3-preview-stale");
    gated.forget_counts();
    let epoch = page(0xe3);
    let (older, newer) = superseded_pair();

    gated.hold("html:Tinted");
    let older_put = spawn_preview(harness.router.clone(), &older, &epoch, 1);
    gated.wait_started("html:Tinted").await;

    // The newer result is applied while the older build is still held.
    let answer = tokio::time::timeout(
        Duration::from_secs(5),
        put_preview(&harness, &newer, &epoch, 2),
    )
    .await
    .expect("the newer result did not land while the stale build was held");
    assert_eq!(json(answer).await["applied"], true);
    assert_eq!(engine_tint(&harness.preview_engine), Some(tint("#00ff00")));

    // The stale build finishes after the newer result: it must leave it alone.
    gated.release("html:Tinted");
    let answer = answered("the stale build did not finish", older_put).await;
    assert_eq!(json(answer).await["applied"], false);
    assert_eq!(
        engine_tint(&harness.preview_engine),
        Some(tint("#00ff00")),
        "the stale build replaced the newer result"
    );
    assert_eq!(
        harness.preview_engine.effect_id.lock().unwrap().clone(),
        Some("stack:Newest".to_string())
    );
}

#[tokio::test]
async fn a_stack_draft_beat_does_not_wait_for_a_superseded_build() {
    let (harness, mut gated) = superseded_harness("r3-draft-newest");
    gated.forget_counts();
    let epoch = page(0xe4);
    let (older, newer) = superseded_pair();

    gated.hold("html:Tinted");
    let older_put = spawn_stack_draft(harness.router.clone(), &older, &epoch, 1);
    gated.wait_started("html:Tinted").await;

    gated.hold("html:Other");
    let newer_put = spawn_stack_draft(harness.router.clone(), &newer, &epoch, 2);
    gated.wait_started("html:Other").await;

    gated.release("html:Other");
    let answer = answered("the newest draft waited for the superseded build", newer_put).await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(json(answer).await["applied"], true);
    assert_eq!(engine_tint(&harness.engine), Some(tint("#00ff00")));
    assert!(harness.app.draft.is_active());

    gated.release("html:Tinted");
    let answer = answered("the released superseded draft build did not finish", older_put).await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(json(answer).await["applied"], false);
    assert_eq!(
        engine_tint(&harness.engine),
        Some(tint("#00ff00")),
        "the newer draft stayed on the lights"
    );
}

#[tokio::test]
async fn a_stack_draft_structure_that_comes_back_rejoins_its_running_build() {
    let (harness, mut gated) = superseded_harness("r3-draft-rejoin");
    gated.forget_counts();
    let epoch = page(0xe5);
    let (older, newer) = superseded_pair();

    gated.hold("html:Tinted");
    let older_put = spawn_stack_draft(harness.router.clone(), &older, &epoch, 1);
    gated.wait_started("html:Tinted").await;
    let answer = tokio::time::timeout(
        Duration::from_secs(5),
        put_stack_draft(&harness, &newer, &epoch, 2),
    )
    .await
    .expect("the newer draft structure landed without waiting for the held build");
    assert_eq!(json(answer).await["applied"], true);
    assert_eq!(engine_tint(&harness.engine), Some(tint("#00ff00")));

    let answer = tokio::time::timeout(
        Duration::from_secs(5),
        put_stack_draft(&harness, &older, &epoch, 3),
    )
    .await
    .expect("the returning structure rejoined its running build");
    assert_eq!(json(answer).await["applied"], true);
    assert_eq!(
        gated.builds_of("html:Tinted"),
        1,
        "the returning structure was built once, not twice"
    );

    gated.release("html:Tinted");
    let answer = answered("the rejoined draft build did not finish", older_put).await;
    assert_eq!(json(answer).await["applied"], true);
    assert_eq!(engine_tint(&harness.engine), Some(tint("#ff0000")));
    assert_eq!(gated.builds_of("html:Tinted"), 1);
}

#[tokio::test]
async fn a_stale_stack_draft_build_never_replaces_a_newer_result() {
    let (harness, mut gated) = superseded_harness("r3-draft-stale");
    gated.forget_counts();
    let epoch = page(0xe6);
    let (older, newer) = superseded_pair();

    gated.hold("html:Tinted");
    let older_put = spawn_stack_draft(harness.router.clone(), &older, &epoch, 1);
    gated.wait_started("html:Tinted").await;

    let answer = tokio::time::timeout(
        Duration::from_secs(5),
        put_stack_draft(&harness, &newer, &epoch, 2),
    )
    .await
    .expect("the newer draft result did not land while the stale build was held");
    assert_eq!(json(answer).await["applied"], true);
    assert_eq!(engine_tint(&harness.engine), Some(tint("#00ff00")));

    gated.release("html:Tinted");
    let answer = answered("the stale draft build did not finish", older_put).await;
    assert_eq!(json(answer).await["applied"], false);
    assert_eq!(
        engine_tint(&harness.engine),
        Some(tint("#00ff00")),
        "the stale draft build replaced the newer result"
    );
    assert_eq!(
        harness.engine.effect_id.lock().unwrap().clone(),
        Some("stack:Newest".to_string())
    );
}

#[tokio::test]
async fn an_html_draft_beat_does_not_wait_and_a_returning_source_rejoins() {
    let mut gated = GatedUser::new();
    let harness = build_with_draft("r3-html-draft", gated.builder());
    gated.forget_counts();
    // The HTML draft route builds with the harness's library builder, so both files are built
    // by the gated one under the draft's own id.
    let first = VALID_HTML.to_string();
    let second = VALID_HTML.replace("Spark", "Spark Again");
    let first_id = format!(
        "{}{}",
        canvas_proto::consts::DRAFT_ID_PREFIX,
        canvas_daemon::user_effects::source_hash(&first)
    );
    let second_id = format!(
        "{}{}",
        canvas_proto::consts::DRAFT_ID_PREFIX,
        canvas_daemon::user_effects::source_hash(&second)
    );

    gated.hold(&first_id);
    let first_router = harness.router.clone();
    let first_body = serde_json::json!({ "html": first, "props": {} }).to_string();
    let first_put = tokio::spawn(async move {
        first_router
            .oneshot(request_with_body("PUT", routes::EFFECT_DRAFT, &first_body))
            .await
            .expect("the router answers")
    });
    gated.wait_started(&first_id).await;

    // Another source takes the draft over and finishes while the first build is held.
    gated.hold(&second_id);
    let second_router = harness.router.clone();
    let second_body = serde_json::json!({ "html": second, "props": {} }).to_string();
    let second_put = tokio::spawn(async move {
        second_router
            .oneshot(request_with_body("PUT", routes::EFFECT_DRAFT, &second_body))
            .await
            .expect("the router answers")
    });
    gated.wait_started(&second_id).await;
    gated.release(&second_id);
    let answer = answered("the newest HTML draft waited for the superseded build", second_put).await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(json(answer).await["applied"], true);
    assert_eq!(
        harness.engine.effect_id.lock().unwrap().clone(),
        Some(second_id.clone())
    );

    // The first source comes back: it rejoins the build still making it.
    let returning = put_html_draft(&harness, &first).await;
    assert_eq!(returning.status(), StatusCode::OK);
    assert_eq!(json(returning).await["applied"], true);
    assert_eq!(
        gated.builds_of(&first_id),
        1,
        "the returning source re-used its running build"
    );

    gated.release(&first_id);
    let answer = answered("the rejoined HTML draft build did not finish", first_put).await;
    assert_eq!(json(answer).await["applied"], true);
    assert_eq!(
        harness.engine.effect_id.lock().unwrap().clone(),
        Some(first_id)
    );
}

#[tokio::test]
async fn a_preview_and_a_draft_refuse_a_stack_a_save_would_refuse() {
    let harness = build("r2-caps");
    let three_html = stack(
        "stack:ThreeHtml",
        vec![layer("l1", "html:A"), layer("l2", "html:B"), layer("l3", "html:C")],
    );
    let nine = stack(
        "stack:NineLayers",
        (1..=9).map(|n| layer(&format!("l{n}"), "solid")).collect(),
    );
    let epoch = page(2);

    // Three HTML layers is over the cap of two, on both routes.
    let preview = put_preview(&harness, &three_html, &epoch, 1).await;
    assert_eq!(preview.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let draft = put_stack_draft(&harness, &three_html, &epoch, 1).await;
    assert_eq!(draft.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // Nine layers is over the cap of eight, on both routes.
    let preview = put_preview(&harness, &nine, &epoch, 2).await;
    assert_eq!(preview.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let draft = put_stack_draft(&harness, &nine, &epoch, 2).await;
    assert_eq!(draft.status(), StatusCode::UNPROCESSABLE_ENTITY);

    // Neither route built anything or lit a light.
    assert_eq!(*harness.engine.effect_id.lock().unwrap(), None);
    assert_eq!(*harness.preview_engine.effect_id.lock().unwrap(), None);
    assert!(!harness.app.draft.is_active());
}

#[tokio::test]
async fn a_stack_draft_epoch_still_loses_after_forty_page_loads() {
    let (user, _builds) = counting_user(None);
    let harness = build_with("r2-draft-forty", Some(user));
    add_html(&harness, "Tinted.html", TINTED_HTML);
    prior_is_solid(&harness).await;
    let draft_stack = stack("stack:Fortyloads", vec![layer("l1", "html:Tinted")]);
    let oldest = "0000000000000000";

    assert_eq!(
        json(put_stack_draft(&harness, &draft_stack, oldest, 1).await).await["applied"],
        true
    );
    for load in 1..=40u64 {
        let answer = put_stack_draft(&harness, &draft_stack, &page(load), 1).await;
        assert_eq!(answer.status(), StatusCode::OK);
        assert_eq!(json(answer).await["applied"], true, "a new page always wins");
    }
    let stale = put_stack_draft(&harness, &draft_stack, oldest, 2).await;
    assert_eq!(stale.status(), StatusCode::OK);
    assert_eq!(
        json(stale).await["applied"],
        false,
        "the tab that owned the draft 40 loads ago is still older"
    );
}

#[tokio::test]
async fn a_tab_that_lost_the_draft_cannot_take_it_back_after_a_stop_or_an_expiry() {
    let (user, _builds) = counting_user(None);
    let harness = build_with("r2-draft-tabs", Some(user));
    add_html(&harness, "Tinted.html", TINTED_HTML);
    prior_is_solid(&harness).await;
    let draft_stack = stack("stack:Twotabs", vec![layer("l1", "html:Tinted")]);
    let page_a = page(0xa);
    let page_b = page(0xb);

    // A owns the draft; B (a newer page) takes it.
    assert_eq!(
        json(put_stack_draft(&harness, &draft_stack, &page_a, 1).await).await["applied"],
        true
    );
    assert_eq!(
        json(put_stack_draft(&harness, &draft_stack, &page_b, 1).await).await["applied"],
        true
    );

    // B Stops.
    let stopped = harness
        .router
        .clone()
        .oneshot(request("DELETE", routes::EFFECT_DRAFT))
        .await
        .unwrap();
    assert_eq!(stopped.status(), StatusCode::OK);
    assert_eq!(
        harness.engine.effect_id.lock().unwrap().clone(),
        Some("solid".to_string())
    );

    // A may not re-take the lights with a newer sequence of its older epoch.
    let stale = put_stack_draft(&harness, &draft_stack, &page_a, 2).await;
    assert_eq!(stale.status(), StatusCode::OK);
    assert_eq!(json(stale).await["applied"], false, "the older tab lost the draft");
    assert!(!harness.app.draft.is_active());
    assert_eq!(
        harness.engine.effect_id.lock().unwrap().clone(),
        Some("solid".to_string()),
        "the stale tab did not put its draft back on the lights"
    );

    // The newest page can start again with its next PUT.
    assert_eq!(
        json(put_stack_draft(&harness, &draft_stack, &page_b, 2).await).await["applied"],
        true
    );

    // The lease runs out on the injected clock: A still cannot take the slot back.
    harness
        .draft_clock
        .advance(canvas_proto::consts::DRAFT_LEASE + Duration::from_secs(1));
    let state = harness
        .router
        .clone()
        .oneshot(request("GET", routes::EFFECT_DRAFT))
        .await
        .unwrap();
    let state: canvas_proto::api::DraftStatus =
        serde_json::from_value(json(state).await).expect("a DraftStatus");
    assert!(!state.active, "the lease ended");
    let stale = put_stack_draft(&harness, &draft_stack, &page_a, 3).await;
    assert_eq!(stale.status(), StatusCode::OK);
    assert_eq!(
        json(stale).await["applied"],
        false,
        "the older tab lost the draft to expiry too"
    );
}

#[tokio::test]
async fn the_draft_lease_starts_when_its_build_lands() {
    let held = HeldBuild::new();
    let (user, _builds) = counting_user(Some(held.hold));
    let harness = build_with("r2-draft-lease", Some(user));
    add_html(&harness, "Tinted.html", TINTED_HTML);
    prior_is_solid(&harness).await;
    let draft_stack = stack("stack:Slowlease", vec![layer("l1", "html:Tinted")]);

    // The build is held open, and the clock moves past the whole lease while it runs.
    held.armed.store(true, Ordering::SeqCst);
    let first_router = harness.router.clone();
    let first_body = stack_draft_body(&draft_stack, &page(0x1e), 1);
    let first = tokio::spawn(async move {
        first_router
            .oneshot(request_with_body("PUT", routes::EFFECT_DRAFT, &first_body))
            .await
            .expect("the router answers")
    });
    wait_started(held.started).await;
    harness
        .draft_clock
        .advance(canvas_proto::consts::DRAFT_LEASE + Duration::from_secs(5));
    held.go.send(()).expect("the build is released");
    let landed = first.await.expect("the task ends");
    assert_eq!(json(landed).await["applied"], true);

    let state = harness
        .router
        .clone()
        .oneshot(request("GET", routes::EFFECT_DRAFT))
        .await
        .unwrap();
    let state: canvas_proto::api::DraftStatus =
        serde_json::from_value(json(state).await).expect("a DraftStatus");
    assert!(state.active, "the lease starts when the draft lands, not when the build did");
    assert_eq!(
        state.lease_remaining_ms,
        canvas_proto::consts::DRAFT_LEASE.as_millis() as u64,
        "the whole lease is left"
    );
}

#[tokio::test]
async fn the_preview_engine_reads_the_apps_input_source_when_it_is_made() {
    let harness = build("r2-input-source");
    let preview = stack("stack:Withinput", vec![layer("l1", "solid")]);
    let source: Arc<dyn canvas_proto::traits::InputSource> =
        Arc::new(common::FakeInputs::empty());
    harness.app.set_input_source(Some(Arc::clone(&source)));

    // The engine is configured the first time a preview asks for it.
    let answer = put_preview(&harness, &preview, &page(6), 1).await;
    assert_eq!(answer.status(), StatusCode::OK);

    let reached = harness
        .preview_engine
        .input_source
        .lock()
        .unwrap()
        .clone()
        .expect("the preview engine was given the app's input source");
    assert!(
        Arc::ptr_eq(&reached, &source),
        "the preview engine reads the source the app has when the engine is made"
    );
    assert!(harness.engine.input_source.lock().unwrap().is_some());
}

#[tokio::test]
async fn a_preview_and_a_draft_require_a_sixteen_hex_epoch() {
    let harness = build("r2-epoch-shape");
    let preview = stack("stack:Epochshape", vec![layer("l1", "solid")]);

    for bad in ["", "e", "old", "0123456789abcde", "0123456789abcdef0", "0123456789abcdeg"] {
        assert_eq!(
            put_preview(&harness, &preview, bad, 1).await.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "the preview refuses the epoch {bad:?}"
        );
        assert_eq!(
            put_stack_draft(&harness, &preview, bad, 1).await.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "the draft refuses the epoch {bad:?}"
        );
    }

    // The right shape is accepted on both routes.
    assert_eq!(
        put_preview(&harness, &preview, &page(7), 1).await.status(),
        StatusCode::OK
    );
}

// ================================================================ masks (#256)

/// A flat-colour fake effect for a layer or a mask: it fills its canvas, counts its updates, and
/// panics on every update when `panics` is set.
struct ColourEffect {
    colour: [f32; 3],
    updates: Arc<AtomicU64>,
    panics: bool,
}

impl Effect for ColourEffect {
    fn schema(&self) -> PropertySchema {
        PropertySchema {
            id: "colour".into(),
            name: "Colour".into(),
            description: String::new(),
            needs: InputNeeds::default(),
            properties: Vec::new(),
            presets: Vec::new(),
            thumbnail: None,
        }
    }

    fn init(&mut self, _props: &Props) {}

    fn update(&mut self, _dt: f32, canvas: &mut Canvas, _inputs: &Inputs) {
        self.updates.fetch_add(1, Ordering::SeqCst);
        if self.panics {
            panic!("a mask's effect panicked");
        }
        canvas.fill(self.colour);
    }
}

/// A fake mask that paints its left half white and its right half black: a picture whose coverage
/// differs across the layer's area.
struct SplitMask;

impl Effect for SplitMask {
    fn schema(&self) -> PropertySchema {
        PropertySchema {
            id: "split".into(),
            name: "Split".into(),
            description: String::new(),
            needs: InputNeeds::default(),
            properties: Vec::new(),
            presets: Vec::new(),
            thumbnail: None,
        }
    }

    fn init(&mut self, _props: &Props) {}

    fn update(&mut self, _dt: f32, canvas: &mut Canvas, _inputs: &Inputs) {
        for y in 0..canvas.height {
            for x in 0..canvas.width {
                canvas.set(x, y, if x < canvas.width / 2 { [1.0; 3] } else { [0.0; 3] });
            }
        }
    }
}

/// A leaf builder that gives each id its own fake: a flat colour, a split mask, or a panicking
/// mask. Every build is counted in `updates`.
fn mask_leaves(updates: Arc<AtomicU64>, panic_mask: bool) -> LeafBuilder {
    Arc::new(move |id: &str| {
        let effect: Box<dyn Effect> = match id {
            "mask-black" => Box::new(ColourEffect { colour: [0.0; 3], updates: Arc::clone(&updates), panics: false }),
            "mask-white" => Box::new(ColourEffect { colour: [1.0; 3], updates: Arc::clone(&updates), panics: false }),
            "mask-red" => Box::new(ColourEffect { colour: [1.0, 0.0, 0.0], updates: Arc::clone(&updates), panics: false }),
            "mask-panics" => Box::new(ColourEffect { colour: [0.0; 3], updates: Arc::clone(&updates), panics: panic_mask }),
            "mask-split" => Box::new(SplitMask),
            _ => Box::new(ColourEffect { colour: [1.0, 0.0, 0.0], updates: Arc::clone(&updates), panics: false }),
        };
        Ok(effect)
    })
}

/// A mask with the default source and amount, over the given effect.
fn a_mask(effect: &str) -> canvas_proto::stack::LayerMask {
    canvas_proto::stack::LayerMask {
        effect: effect.into(),
        props: Props::new(),
        source: canvas_proto::stack::MaskSource::Luma,
        invert: false,
        amount: 100,
        extra: Default::default(),
    }
}

fn masked_layer(id: &str, effect: &str, mask: canvas_proto::stack::LayerMask) -> StackLayer {
    let mut layer = layer(id, effect);
    layer.mask = Some(mask);
    layer
}

/// One frame of a stack with one red layer and the given mask, over a 320 × 200 whole-canvas area.
fn masked_frame(mask: canvas_proto::stack::LayerMask, panic_mask: bool) -> (Canvas, StackEffect) {
    let stack = stack("stack:Masked", vec![masked_layer("l1", "layer", mask)]);
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 4)])];
    let updates = Arc::new(AtomicU64::new(0));
    let mut effect = stack_effect!(
        &stack,
        mask_leaves(updates, panic_mask),
        live_for(&stack),
        areas_for(&devices),
    )
    .with_clock(ManualClock::new().clock());
    effect.init(&Props::new());
    let mut canvas = Canvas::with_scale(1.0);
    step(&mut effect, &mut canvas);
    (canvas, effect)
}

#[test]
fn a_black_mask_paints_nothing_and_a_white_mask_paints_the_layer_unchanged() {
    let (white, _) = masked_frame(a_mask("mask-white"), false);
    assert_eq!(white.get(5, 5), [1.0, 0.0, 0.0], "a white mask shows the layer whole");
    assert_eq!(white.get(319, 199), [1.0, 0.0, 0.0], "over the whole picture");

    let (black, _) = masked_frame(a_mask("mask-black"), false);
    assert_eq!(black.get(5, 5), [0.0, 0.0, 0.0], "a black mask hides the layer");
    assert_eq!(black.get(319, 199), [0.0, 0.0, 0.0]);
}

#[test]
fn inverting_a_mask_swaps_what_it_shows() {
    let mut inverted_black = a_mask("mask-black");
    inverted_black.invert = true;
    let (canvas, _) = masked_frame(inverted_black, false);
    assert_eq!(canvas.get(5, 5), [1.0, 0.0, 0.0], "an inverted black mask shows the layer");

    let mut inverted_white = a_mask("mask-white");
    inverted_white.invert = true;
    let (canvas, _) = masked_frame(inverted_white, false);
    assert_eq!(canvas.get(5, 5), [0.0, 0.0, 0.0], "an inverted white mask hides it");
}

#[test]
fn the_amount_blends_between_no_mask_and_the_masks_coverage() {
    let mut none = a_mask("mask-black");
    none.amount = 0;
    let (canvas, _) = masked_frame(none, false);
    assert_eq!(canvas.get(5, 5), [1.0, 0.0, 0.0], "amount 0 leaves the layer whole");

    let mut half = a_mask("mask-black");
    half.amount = 50;
    let (canvas, _) = masked_frame(half, false);
    let pixel = canvas.get(5, 5);
    assert!(
        (pixel[0] - 0.5).abs() < 1e-6 && pixel[1] == 0.0,
        "amount 50 is halfway between hidden and whole: {pixel:?}"
    );
}

#[test]
fn the_brightness_and_alpha_sources_read_different_channels() {
    // A saturated red mask: its luma is 0.2126, while its strongest channel (the picture's
    // alpha stand-in, since the compositor's canvases carry no alpha) is 1.
    let (luma, _) = masked_frame(a_mask("mask-red"), false);
    let pixel = luma.get(5, 5);
    assert!(
        (pixel[0] - 0.2126).abs() < 1e-5,
        "a red luma mask shows 21 % of the layer: {pixel:?}"
    );

    let mut alpha = a_mask("mask-red");
    alpha.source = canvas_proto::stack::MaskSource::Alpha;
    let (canvas, _) = masked_frame(alpha, false);
    assert_eq!(canvas.get(5, 5), [1.0, 0.0, 0.0], "alpha reads the strongest channel");
}

#[test]
fn a_mask_is_mapped_over_the_layers_own_area() {
    // The layer is a 40 × 20 rectangle at the origin; the mask is white on its left half.
    let stack = stack(
        "stack:MaskedArea",
        vec![with_area(
            masked_layer("l1", "layer", a_mask("mask-split")),
            LayerArea::Rect { x: 0.0, y: 0.0, width: 40.0, height: 20.0 },
        )],
    );
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 4)])];
    let mut effect = stack_effect!(
        &stack,
        mask_leaves(Arc::new(AtomicU64::new(0)), false),
        live_for(&stack),
        areas_for(&devices),
    )
    .with_clock(ManualClock::new().clock());
    effect.init(&Props::new());
    let mut canvas = Canvas::with_scale(canvas_core::SCENE_RENDER_SCALE);
    step(&mut effect, &mut canvas);
    // The 40 x 20 rectangle is 10 x 5 pixels on the group canvas; the mask shows its left half.
    assert_eq!(canvas.get(2, 2), [1.0, 0.0, 0.0], "the left half of the rectangle shows");
    assert_eq!(canvas.get(7, 2), [0.0, 0.0, 0.0], "the right half is masked out");
    assert_eq!(canvas.get(12, 2), [0.0, 0.0, 0.0], "and nothing outside the area paints");
}

#[test]
fn a_panicking_mask_leaves_the_layer_unmasked_and_says_why() {
    let stack = stack(
        "stack:PanicMask",
        vec![masked_layer("l1", "layer", a_mask("mask-panics"))],
    );
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 4)])];
    let statuses = Arc::new(Mutex::new(Vec::new()));
    let log = common::LogBuf::default();
    let mut effect = stack_effect!(
        &stack,
        mask_leaves(Arc::new(AtomicU64::new(0)), true),
        live_for(&stack),
        areas_for(&devices),
    )
    .with_clock(ManualClock::new().clock())
    .with_status_sink(Arc::clone(&statuses));
    let mut canvas = Canvas::with_scale(1.0);
    {
        let _guard = log.install();
        effect.init(&Props::new());
        step(&mut effect, &mut canvas);
    }

    assert_eq!(
        canvas.get(5, 5),
        [1.0, 0.0, 0.0],
        "the mask panicked, so the layer draws unmasked rather than going black"
    );
    let text = log.text();
    assert!(
        text.contains("a layer's mask panicked") && text.contains("a mask's effect panicked"),
        "the log says the mask failed and why: {text}"
    );
    assert_eq!(
        effect.layer_status("l1").map(|(state, _)| state),
        Some(StackLayerState::Ok),
        "the layer itself is fine"
    );
    let reported = statuses.lock().unwrap().clone();
    assert_eq!(
        reported.iter().find(|status| status.id == "l1").map(|status| status.status),
        Some(StackLayerState::Faulted),
        "the layer's status says its mask failed: {reported:?}"
    );
}

#[test]
fn a_mask_that_does_not_build_leaves_the_layer_unmasked() {
    let statuses = Arc::new(Mutex::new(Vec::new()));
    let log = common::LogBuf::default();
    let mut effect = {
        let _guard = log.install();
        let stack = stack(
            "stack:GoneMask",
            vec![masked_layer("l1", "layer", a_mask("no-such-effect"))],
        );
        let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 4)])];
            let leaves: LeafBuilder = Arc::new(|id: &str| {
            if id == "no-such-effect" {
                Err("no effect with that id".to_string())
            } else {
                Ok(Box::new(ColourEffect {
                    colour: [1.0, 0.0, 0.0],
                    updates: Arc::new(AtomicU64::new(0)),
                    panics: false,
                }) as Box<dyn Effect>)
            }
        });
        stack_effect!(&stack, leaves, live_for(&stack), areas_for(&devices))
            .with_clock(ManualClock::new().clock())
            .with_status_sink(Arc::clone(&statuses))
    };
    let mut canvas = Canvas::with_scale(1.0);
    {
        let _guard = log.install();
        effect.init(&Props::new());
        step(&mut effect, &mut canvas);
    }
    assert_eq!(canvas.get(5, 5), [1.0, 0.0, 0.0], "the layer draws unmasked");
    let text = log.text();
    assert!(
        text.contains("a layer's mask did not build") && text.contains("no effect with that id"),
        "the log says the mask did not build and why: {text}"
    );
    let reported = statuses.lock().unwrap().clone();
    assert_eq!(
        reported.iter().find(|status| status.id == "l1").map(|status| status.status),
        Some(StackLayerState::MissingEffect),
        "the layer's status says its mask is missing: {reported:?}"
    );
}

#[tokio::test]
async fn a_mask_is_validated_like_a_layer_and_an_html_mask_counts_toward_the_cap() {
    let harness = build("t-mask-validation");
    add_html(&harness, "a.html", VALID_HTML);
    add_html(&harness, "b.html", VALID_HTML);

    // A mask that names an effect nothing builds is refused, naming the mask.
    let bad = stack(
        "stack:BadMask",
        vec![masked_layer("l1", "solid", a_mask("no-such-effect"))],
    );
    let (status, message) = put_stack_body(
        &harness,
        "stack:BadMask",
        &serde_json::to_string(&bad).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(message.contains("mask effect"), "the rule is named: {message}");

    // A mask that names a stack is refused.
    let nested = stack(
        "stack:NestedMask",
        vec![masked_layer("l1", "solid", a_mask("stack:Other"))],
    );
    let (status, message) = put_stack_body(
        &harness,
        "stack:NestedMask",
        &serde_json::to_string(&nested).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(message.contains("cannot contain a stack"), "{message}");

    // Two HTML layers and an HTML mask is over the cap of two.
    let over = stack(
        "stack:HtmlMask",
        vec![
            layer("l1", "html:a"),
            layer("l2", "html:b"),
            masked_layer("l3", "solid", a_mask("html:a")),
        ],
    );
    let (status, message) = put_stack_body(
        &harness,
        "stack:HtmlMask",
        &serde_json::to_string(&over).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(message.contains("at most 2 HTML layers"), "{message}");

    // One HTML layer and an HTML mask is two, and saves.
    let fits = stack(
        "stack:HtmlMaskFits",
        vec![layer("l1", "html:a"), masked_layer("l2", "solid", a_mask("html:b"))],
    );
    assert_eq!(
        put_stack(&harness, &fits).await,
        StatusCode::OK,
        "an HTML layer plus an HTML mask is the cap, not over it"
    );

    // A mask's amount over 100 is refused.
    let mut wide = a_mask("fire");
    wide.amount = 101;
    let (status, message) = put_stack_body(
        &harness,
        "stack:WideMask",
        &serde_json::to_string(&stack("stack:WideMask", vec![masked_layer("l1", "solid", wide)]))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(message.contains("0..=100"), "{message}");
}

#[tokio::test]
async fn a_mask_saved_by_display_name_runs_that_effect() {
    let harness = build("t-mask-display-name");
    let saved = stack(
        "stack:WarmFlame",
        vec![masked_layer("l1", "White", a_mask("Fire"))],
    );
    assert_eq!(put_stack(&harness, &saved).await, StatusCode::OK);
    let stored = harness.app.stacks.get("stack:WarmFlame").expect("the stack saved");
    assert_eq!(stored.layers[0].effect, "white");
    assert_eq!(
        stored.layers[0].mask.as_ref().map(|mask| mask.effect.as_str()),
        Some("fire"),
        "the mask's display name is stored as the id"
    );
}

#[test]
fn a_masks_effect_is_part_of_the_stacks_structure() {
    let plain = stack("stack:S", vec![layer("l1", "white")]);
    let fire = stack(
        "stack:S",
        vec![masked_layer("l1", "white", a_mask("fire"))],
    );
    let mut rain = fire.clone();
    rain.layers[0].mask.as_mut().unwrap().effect = "rain".into();
    let hash = |stack: &Stack| {
        stack::structure_hash(&stack::structure(stack, &|_id| None))
    };
    assert_ne!(hash(&plain), hash(&fire), "adding a mask is a structure change");
    assert_ne!(hash(&fire), hash(&rain), "changing the mask effect is one too");

    // A mask's values are not structure: amount and invert rebuild nothing.
    let mut half = fire.clone();
    let mask = half.layers[0].mask.as_mut().unwrap();
    mask.amount = 40;
    mask.invert = true;
    assert_eq!(hash(&fire), hash(&half));
}

/// A hand-written file whose mask names an effect nothing builds keeps that mask: the layer draws
/// unmasked and reports it missing, and the mask is still written back on a save (#256).
#[tokio::test]
async fn a_file_with_a_mask_that_does_not_resolve_keeps_the_mask_and_draws_unmasked() {
    let home = TempHome::new("t-mask-load");
    std::fs::write(
        home.path.join(STACKS_FILE),
        r#"{"schema_version":1,"stacks":[
            {"id":"stack:HandMask","layers":[
              {"id":"l1","name":"Base","effect":"white","mask":{"effect":"no-such-effect"}},
              {"id":"l2","name":"Kept","effect":"white","mask":{"effect":"fire","amount":50}}]}]}"#,
    )
    .unwrap();
    let harness = harness_at(home);
    let loaded = harness.app.stacks.get("stack:HandMask").expect("the stack loads");
    assert_eq!(loaded.layers.len(), 2, "a bad mask does not drop its layer");
    assert_eq!(
        loaded.layers[0].mask.as_ref().map(|mask| mask.effect.as_str()),
        Some("no-such-effect"),
        "the unresolvable mask is kept, as saved"
    );
    let mask = loaded.layers[1].mask.as_ref().expect("the good mask stays");
    assert_eq!(mask.effect, "fire");
    assert_eq!(mask.amount, 50);

    // The detail says the mask is missing, and the compositor draws the layer unmasked.
    let detail = json(
        harness
            .router
            .clone()
            .oneshot(request("GET", &stack_path("stack:HandMask")))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(detail["layers"][0]["status"], "missing_effect", "{detail}");
    let mut effect = canvas_daemon::create_effect(
        &harness.app.user_effects,
        &harness.app.stacks,
        &harness.app.patterns,
        "stack:HandMask",
        None,
    )
    .expect("the stack builds");
    effect.init(&Props::new());
    let mut canvas = Canvas::with_scale(1.0);
    effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    assert!(
        canvas.pixels.iter().any(|pixel| pixel.iter().any(|c| *c > 0.0)),
        "the layer with the missing mask still paints, unmasked"
    );

    // A save writes the file back with the mask still in it: a load never loses it.
    harness.app.stacks.save().expect("the store writes");
    let text = std::fs::read_to_string(harness.home.path.join(STACKS_FILE)).expect("the file is read");
    let file: canvas_proto::stack::StackFile = serde_json::from_str(&text).expect("the file parses");
    let saved = file.stacks.iter().find(|stack| stack.id == "stack:HandMask").expect("the stack is saved");
    assert_eq!(
        saved.layers[0].mask.as_ref().map(|mask| mask.effect.as_str()),
        Some("no-such-effect"),
        "the mask is still in stacks.json after a load and a save: {text}"
    );
}

/// The HTML cap is one rule: a layer and its mask take one slot each, and the same count refuses
/// the save and trims a file found on disk. Two HTML layers each with an HTML mask is four slots,
/// so the save is a 422 and a hand-written file keeps only the first layer (two slots).
#[tokio::test]
async fn the_html_cap_counts_a_layer_and_its_mask_the_same_at_save_and_load() {
    let harness = build("t-html-slots");
    for file in ["a.html", "b.html", "c.html", "d.html"] {
        add_html(&harness, file, VALID_HTML);
    }
    let four = stack(
        "stack:FourSlots",
        vec![
            masked_layer("l1", "html:a", a_mask("html:b")),
            masked_layer("l2", "html:c", a_mask("html:d")),
        ],
    );
    let (status, message) = put_stack_body(
        &harness,
        "stack:FourSlots",
        &serde_json::to_string(&four).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(message.contains("at most 2 HTML layers") && message.contains("4"), "{message}");

    // The same stack found on disk keeps only what fits the two slots: the first layer with its
    // mask, and the second layer is left out (never a mask on its own).
    let home = TempHome::new("t-html-slots-load");
    std::fs::write(
        home.path.join(STACKS_FILE),
        serde_json::json!({
            "schema_version": 1,
            "stacks": [four],
        })
        .to_string(),
    )
    .unwrap();
    let harness = harness_at(home);
    for file in ["a.html", "b.html", "c.html", "d.html"] {
        add_html(&harness, file, VALID_HTML);
    }
    harness.app.stacks.reload(&harness.app.user_effects);
    let loaded = harness.app.stacks.get("stack:FourSlots").expect("the stack loads");
    assert_eq!(loaded.layers.len(), 1, "one layer fits the two slots");
    assert_eq!(loaded.layers[0].id, "l1");
    assert_eq!(
        loaded.layers[0].mask.as_ref().map(|mask| mask.effect.as_str()),
        Some("html:b"),
        "a layer's mask is not dropped on its own"
    );
}

/// A second HTML effect for the cap tests: the same source with another title (display name).
fn glow_html() -> String {
    VALID_HTML.replace("<title>Spark</title>", "<title>Glow</title>")
}

#[tokio::test]
async fn a_config_import_keeps_a_stack_whose_mask_effect_is_gone() {
    let harness = build("fp2-import-mask");
    let bundle = json(harness.router.clone().oneshot(request("GET", routes::CONFIG_EXPORT)).await.unwrap()).await;
    let mut with_mask = bundle.clone();
    with_mask["stacks"] = serde_json::json!([{
        "id": "stack:GoneMask",
        "layers": [{ "id": "l1", "name": "One", "effect": "white", "mask": { "effect": "no-such-effect" } }]
    }]);
    let imported = harness
        .router
        .clone()
        .oneshot(request_with_body("POST", routes::CONFIG_IMPORT, &with_mask.to_string()))
        .await
        .unwrap();
    assert_eq!(imported.status(), StatusCode::OK, "a missing mask does not refuse the import");

    let detail = json(
        harness
            .router
            .clone()
            .oneshot(request("GET", &stack_path("stack:GoneMask")))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(
        detail["stack"]["layers"][0]["mask"]["effect"], "no-such-effect",
        "the mask is still in the imported stack: {detail}"
    );
    assert_eq!(detail["layers"][0]["status"], "missing_effect", "{detail}");
}

#[tokio::test]
async fn a_config_import_canonicalises_display_names_before_the_html_cap() {
    let harness = build("fp2-import-html");
    add_html(&harness, "spark.html", VALID_HTML);
    add_html(&harness, "glow.html", &glow_html());
    let bundle = json(harness.router.clone().oneshot(request("GET", routes::CONFIG_EXPORT)).await.unwrap()).await;

    // Three layers spelled by HTML display names: after canonicalising they are three slots.
    let mut over = bundle.clone();
    over["stacks"] = serde_json::json!([{
        "id": "stack:Names",
        "layers": [
            { "id": "l1", "name": "One", "effect": "Spark" },
            { "id": "l2", "name": "Two", "effect": "Glow" },
            { "id": "l3", "name": "Three", "effect": "Spark" }
        ]
    }]);
    let refused = harness
        .router
        .clone()
        .oneshot(request_with_body("POST", routes::CONFIG_IMPORT, &over.to_string()))
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let message = json(refused).await["message"].as_str().unwrap_or_default().to_string();
    assert!(message.contains("at most 2 HTML layers") && message.contains("3"), "{message}");

    // Two fit, and the stored layers are the ids the names resolve to.
    let mut fits = bundle.clone();
    fits["stacks"] = serde_json::json!([{
        "id": "stack:Names",
        "layers": [
            { "id": "l1", "name": "One", "effect": "Spark" },
            { "id": "l2", "name": "Two", "effect": "Glow" }
        ]
    }]);
    let imported = harness
        .router
        .clone()
        .oneshot(request_with_body("POST", routes::CONFIG_IMPORT, &fits.to_string()))
        .await
        .unwrap();
    assert_eq!(imported.status(), StatusCode::OK);
    let stored = harness.app.stacks.get("stack:Names").expect("the stack imported");
    let effects: Vec<&str> = stored.layers.iter().map(|layer| layer.effect.as_str()).collect();
    assert_eq!(effects, vec!["html:spark", "html:glow"]);
}

/// A hand-written file whose mask names an HTML effect nothing builds: the mask takes no HTML
/// slot, so every layer still loads beside two real HTML layers (#256).
#[tokio::test]
async fn a_missing_html_mask_takes_no_slot_so_every_layer_loads() {
    let home = TempHome::new("fp2-slots");
    std::fs::write(
        home.path.join(STACKS_FILE),
        r#"{"schema_version":1,"stacks":[
            {"id":"stack:Slots","layers":[
              {"id":"l1","name":"One","effect":"white","mask":{"effect":"html:gone"}},
              {"id":"l2","name":"Two","effect":"html:spark"},
              {"id":"l3","name":"Three","effect":"html:glow"}]}]}"#,
    )
    .unwrap();
    let harness = harness_at(home);
    add_html(&harness, "spark.html", VALID_HTML);
    add_html(&harness, "glow.html", &glow_html());
    harness.app.stacks.reload(&harness.app.user_effects);
    let loaded = harness.app.stacks.get("stack:Slots").expect("the stack loads");
    assert_eq!(loaded.layers.len(), 3, "all three layers fit: {loaded:?}");
    assert_eq!(
        loaded.layers[0].mask.as_ref().map(|mask| mask.effect.as_str()),
        Some("html:gone"),
        "the missing mask is kept, as saved"
    );
}

/// A loaded stack whose mask is gone is refused when it is saved or previewed, naming the mask.
#[tokio::test]
async fn a_put_or_a_preview_of_a_stack_whose_mask_is_gone_is_refused_naming_the_mask() {
    let home = TempHome::new("fp2-put-gone");
    std::fs::write(
        home.path.join(STACKS_FILE),
        r#"{"schema_version":1,"stacks":[
            {"id":"stack:GoneMask","layers":[
              {"id":"l1","name":"One","effect":"white","mask":{"effect":"no-such-effect"}}]}]}"#,
    )
    .unwrap();
    let harness = harness_at(home);
    let loaded = harness.app.stacks.get("stack:GoneMask").expect("the stack loads");

    let (status, message) = put_stack_body(
        &harness,
        "stack:GoneMask",
        &serde_json::to_string(&loaded).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        message.contains("mask effect") && message.contains("no-such-effect"),
        "the refusal names the mask: {message}"
    );

    let preview = put_preview(&harness, &loaded, &page(9), 1).await;
    assert_eq!(preview.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let body = json(preview).await;
    let message = body["message"].as_str().unwrap_or_default().to_string();
    assert!(
        message.contains("mask effect") && message.contains("no-such-effect"),
        "the preview refusal names the mask: {message}"
    );
}


/// A mask that overruns its budget is held, then faulted; a faulted mask leaves the layer
/// unmasked, as the comments promise (#256).
#[test]
fn a_mask_faulted_by_overrun_leaves_the_layer_unmasked() {
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 4)])];
    let stack = stack(
        "stack:SlowMask",
        vec![masked_layer("l1", "layer", a_mask("html:slow"))],
    );
    let clock = ManualClock::new();
    let leaves: LeafBuilder = {
        let clock = clock.clone();
        Arc::new(move |id: &str| {
            let (colour, cost) = if id == "html:slow" {
                ([0.0, 0.0, 0.0], Some((clock.clone(), 20)))
            } else {
                ([1.0, 0.0, 0.0], None)
            };
            Ok(Box::new(Paint {
                colour,
                updates: Arc::new(AtomicU64::new(0)),
                cost,
                id: id.to_string(),
            }) as Box<dyn Effect>)
        })
    };
    let statuses = Arc::new(Mutex::new(Vec::new()));
    let mut effect = stack_effect!(&stack, leaves, live_for(&stack), areas_for(&devices))
        .with_clock(clock.clock())
        .with_fps(Arc::new(std::sync::atomic::AtomicU32::new(30)))
        .with_status_sink(Arc::clone(&statuses));
    effect.init(&Props::new());
    let mut canvas = Canvas::with_scale(1.0);

    // The first overrun holds the mask for 250 ms; a held mask keeps its last picture (black).
    step(&mut effect, &mut canvas);
    assert_eq!(canvas.get(5, 5), [0.0, 0.0, 0.0], "a held mask still shapes the layer");
    assert_eq!(
        statuses.lock().unwrap().iter().find(|status| status.id == "l1").map(|status| status.status),
        Some(StackLayerState::Held)
    );
    clock.advance_ms(100);
    step(&mut effect, &mut canvas);
    assert_eq!(canvas.get(5, 5), [0.0, 0.0, 0.0], "the held mask is not updated");

    // The trials overrun too: 500 ms, 1 s, then the mask is faulted and the layer is unmasked.
    clock.advance_ms(151);
    step(&mut effect, &mut canvas);
    clock.advance_ms(400);
    step(&mut effect, &mut canvas);
    clock.advance_ms(100);
    step(&mut effect, &mut canvas);
    clock.advance_ms(900);
    step(&mut effect, &mut canvas);
    clock.advance_ms(100);
    step(&mut effect, &mut canvas);
    assert_eq!(
        canvas.get(5, 5),
        [1.0, 0.0, 0.0],
        "a mask faulted by overrun no longer shapes the layer"
    );
    assert_eq!(
        statuses.lock().unwrap().iter().find(|status| status.id == "l1").map(|status| status.status),
        Some(StackLayerState::Faulted),
        "the layer's status says its mask faulted"
    );
}

/// HTML whose script does not parse: the builder refuses it, so a PUT of it answers 422.
const BROKEN_HTML: &str = "<head><title>Broken</title></head><body><canvas id=\"c\"></canvas></body><script>\nvar = ;\n</script>";

/// A PUT to the draft route with one HTML file, as #2's editor sends it.
async fn put_html_draft(harness: &Harness, html: &str) -> axum::response::Response {
    let body = serde_json::json!({ "html": html, "props": {} }).to_string();
    harness
        .router
        .clone()
        .oneshot(request_with_body("PUT", routes::EFFECT_DRAFT, &body))
        .await
        .expect("the router answers")
}

/// A builder that panics once, when it is armed, and then builds as the real one does.
fn panicking_builder() -> (canvas_daemon::user_effects::Builder, Arc<std::sync::atomic::AtomicBool>) {
    let armed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = Arc::clone(&armed);
    let base = canvas_daemon::user_effects::html_builder();
    let builder: canvas_daemon::user_effects::Builder = Arc::new(move |id: &str, source: &str| {
        if flag.swap(false, Ordering::SeqCst) {
            panic!("the builder panicked");
        }
        base(id, source)
    });
    (builder, armed)
}

/// A user-effects library whose builder panics once, when it is armed, and then behaves.
/// Loading a file into the library is itself a build, so the test arms it after its setup.
fn panicking_user() -> (Arc<canvas_daemon::user_effects::UserEffects>, Arc<std::sync::atomic::AtomicBool>) {
    let (builder, armed) = panicking_builder();
    (Arc::new(canvas_daemon::user_effects::UserEffects::new(builder)), armed)
}

#[tokio::test]
async fn a_failed_draft_build_answers_its_error_on_every_beat() {
    let builds = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&builds);
    let base = canvas_daemon::user_effects::html_builder();
    let builder: canvas_daemon::user_effects::Builder = Arc::new(move |id: &str, source: &str| {
        counted.fetch_add(1, Ordering::SeqCst);
        base(id, source)
    });
    let harness = build_with_draft("r3-draft-failure", builder);
    prior_is_solid(&harness).await;

    // Three beats of a file that cannot load: each one is refused, and the route stays free
    // (the second beat answers the stored error rather than joining the dead build).
    for beat in 1..=3 {
        let response = put_html_draft(&harness, BROKEN_HTML).await;
        assert_eq!(
            response.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "beat {beat} of a broken draft is refused"
        );
    }
    assert_eq!(
        builds.load(Ordering::SeqCst),
        1,
        "the source that cannot load is not loaded again on every beat"
    );
    assert_eq!(
        harness.engine.effect_id.lock().unwrap().clone(),
        Some("solid".to_string()),
        "no failed build reached the lights"
    );
}

#[tokio::test]
async fn a_draft_that_timed_out_loading_is_built_again_on_a_later_beat() {
    // A-086: the first build runs past its load budget (the machine was busy), so it must not be
    // remembered like a script error. A later beat builds it again, after a pause, and it lands.
    let builds = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&builds);
    let base = canvas_daemon::user_effects::html_builder();
    let builder: canvas_daemon::user_effects::Builder = Arc::new(move |id: &str, source: &str| {
        if counted.fetch_add(1, Ordering::SeqCst) == 0 {
            return Err("timeout: the effect's script ran longer than 2000 ms".to_string());
        }
        base(id, source)
    });
    let harness = build_with_draft("r3-draft-timeout-retry", builder);
    prior_is_solid(&harness).await;

    let first = put_html_draft(&harness, VALID_HTML).await;
    assert_eq!(first.status(), StatusCode::UNPROCESSABLE_ENTITY, "the timed-out beat is refused");
    assert_eq!(builds.load(Ordering::SeqCst), 1);

    // The next beat too soon still answers the stored error: a slow script must not cost a core
    // on every beat.
    let soon = put_html_draft(&harness, VALID_HTML).await;
    assert_eq!(soon.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(builds.load(Ordering::SeqCst), 1, "no rebuild before the pause is over");

    // After the pause the same source is built again, and this time it lands.
    harness.draft_clock.advance(Duration::from_secs(10));
    let retried = put_html_draft(&harness, VALID_HTML).await;
    assert_eq!(retried.status(), StatusCode::OK, "a load timeout is retried on a later beat");
    assert_eq!(json(retried).await["applied"], true);
    assert_eq!(builds.load(Ordering::SeqCst), 2, "the draft was built again exactly once");
}

#[tokio::test]
async fn a_draft_that_always_times_out_stops_being_rebuilt() {
    // A-086: a script slower than the load budget on every machine is rebuilt only a few times;
    // after that the stored error stands, as a script error's does.
    let builds = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&builds);
    let builder: canvas_daemon::user_effects::Builder = Arc::new(move |_id: &str, _source: &str| {
        counted.fetch_add(1, Ordering::SeqCst);
        Err("timeout: the effect's script ran longer than 2000 ms".to_string())
    });
    let harness = build_with_draft("r3-draft-timeout-cap", builder);
    prior_is_solid(&harness).await;

    for beat in 1..=6 {
        let response = put_html_draft(&harness, VALID_HTML).await;
        assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY, "beat {beat} is refused");
        harness.draft_clock.advance(Duration::from_secs(10));
    }
    assert_eq!(
        builds.load(Ordering::SeqCst),
        3,
        "a draft that always times out is built a few times at most, not on every beat for ever"
    );
}

#[tokio::test]
async fn a_builder_that_panics_leaves_the_draft_route_free() {
    let (builder, armed) = panicking_builder();
    let harness = build_with_draft("r3-draft-panic", builder);
    prior_is_solid(&harness).await;

    // The first build panics: the daemon answers 500, as a daemon problem, not the file's.
    armed.store(true, Ordering::SeqCst);
    let panicked = put_html_draft(&harness, VALID_HTML).await;
    assert_eq!(panicked.status(), StatusCode::INTERNAL_SERVER_ERROR);

    // The route is free: the next beat builds and lands instead of joining the dead build.
    let landed = put_html_draft(&harness, VALID_HTML).await;
    assert_eq!(landed.status(), StatusCode::OK);
    assert_eq!(json(landed).await["applied"], true);
    let hash = canvas_daemon::user_effects::source_hash(VALID_HTML);
    assert_eq!(
        harness.engine.effect_id.lock().unwrap().clone(),
        Some(format!("{}{hash}", canvas_proto::consts::DRAFT_ID_PREFIX)),
        "the beat after the panic reached the lights"
    );
}

#[tokio::test]
async fn a_builder_that_panics_leaves_the_preview_route_free() {
    let (user, armed) = panicking_user();
    let harness = build_with("r3-preview-panic", Some(user));
    add_html(&harness, "Spark.html", VALID_HTML);
    let preview = stack("stack:Panes", vec![layer("l1", "html:Spark")]);
    let epoch = page(0xe1);

    armed.store(true, Ordering::SeqCst);
    let panicked = put_preview(&harness, &preview, &epoch, 1).await;
    assert_eq!(panicked.status(), StatusCode::INTERNAL_SERVER_ERROR);

    // The next beat builds the same structure again and it lands on the preview engine.
    let landed = put_preview(&harness, &preview, &epoch, 2).await;
    assert_eq!(landed.status(), StatusCode::OK);
    assert_eq!(json(landed).await["applied"], true);
    assert_eq!(
        harness.preview_engine.effect_id.lock().unwrap().clone(),
        Some("stack:Panes".to_string()),
        "the beat after the panic reached the preview engine"
    );
}

#[tokio::test]
async fn a_layer_written_by_display_name_counts_as_its_html_layer_on_every_route() {
    let harness = build("r3-display-names");
    add_html(&harness, "Spark.html", VALID_HTML);
    let epoch = page(0xf1);

    // Two layers named "Spark" are the two HTML layers they become: allowed everywhere.
    let two = stack(
        "stack:TwoByName",
        vec![layer("l1", "Spark"), layer("l2", "Spark")],
    );
    assert_eq!(put_stack(&harness, &two).await, StatusCode::OK);
    assert_eq!(json(put_preview(&harness, &two, &epoch, 1).await).await["applied"], true);
    assert_eq!(json(put_stack_draft(&harness, &two, &epoch, 1).await).await["applied"], true);

    // Three are over the cap of two, on all three routes, before anything is built.
    let three = stack(
        "stack:ThreeByName",
        vec![layer("l1", "Spark"), layer("l2", "Spark"), layer("l3", "Spark")],
    );
    assert_eq!(
        put_stack(&harness, &three).await,
        StatusCode::UNPROCESSABLE_ENTITY,
        "a Save counts the layers a display name becomes"
    );
    assert_eq!(
        put_preview(&harness, &three, &epoch, 2).await.status(),
        StatusCode::UNPROCESSABLE_ENTITY,
        "a preview counts them too"
    );
    assert_eq!(
        put_stack_draft(&harness, &three, &epoch, 2).await.status(),
        StatusCode::UNPROCESSABLE_ENTITY,
        "and so does a stack draft"
    );
}

#[tokio::test]
async fn a_stack_and_its_own_name_in_another_case_are_the_same_conflict_everywhere() {
    let harness = build("r3-name-case");
    let epoch = page(0xf2);
    let saved = stack("stack:Foo", vec![layer("l1", "solid")]);
    let other_case = stack("stack:foo", vec![layer("l1", "solid")]);

    assert_eq!(put_stack(&harness, &saved).await, StatusCode::OK);

    // Save's answer for another case of the same name is a 409: the preview and the draft say
    // the same, on the same rule (the stack being edited is left out by its exact id).
    let save = put_stack(&harness, &other_case).await;
    assert_eq!(save, StatusCode::CONFLICT);
    let preview = put_preview(&harness, &other_case, &epoch, 1).await;
    assert_eq!(preview.status(), StatusCode::CONFLICT);
    let body = json(preview).await;
    assert_eq!(body["error"], "conflict");
    assert!(
        body["message"].as_str().unwrap_or_default().contains("another stack's name"),
        "the reason names the rule: {body}"
    );
    let draft = put_stack_draft(&harness, &other_case, &epoch, 1).await;
    assert_eq!(draft.status(), StatusCode::CONFLICT);

    // The saved stack itself is not another stack: both routes still take it.
    assert_eq!(
        json(put_preview(&harness, &saved, &epoch, 2).await).await["applied"],
        true
    );
    assert_eq!(
        json(put_stack_draft(&harness, &saved, &epoch, 2).await).await["applied"],
        true
    );
}

#[tokio::test]
async fn a_beat_that_joins_a_slow_build_keeps_the_draft_alive_until_it_lands() {
    let held = HeldBuild::new();
    let (user, _builds) = counting_user(Some(held.hold));
    let harness = build_with("r3-join-lease", Some(user));
    add_html(&harness, "Tinted.html", TINTED_HTML);
    add_html(&harness, "Other.html", &TINTED_HTML.replace("Tinted", "Other"));
    prior_is_solid(&harness).await;
    let epoch = page(0x31);

    // t=0: a good draft lands, with the whole lease left.
    let landed = stack("stack:Joinlease", vec![layer("l1", "html:Tinted")]);
    assert_eq!(put_stack_draft(&harness, &landed, &epoch, 1).await.status(), StatusCode::OK);
    harness.draft_clock.advance(Duration::from_secs(5));

    // t=5 s: a structure change starts a slow build, held open.
    held.armed.store(true, Ordering::SeqCst);
    let changed = stack("stack:Joinlease", vec![layer("l1", "html:Other")]);
    let slow_router = harness.router.clone();
    let slow_body = stack_draft_body(&changed, &epoch, 2);
    let slow = tokio::spawn(async move {
        slow_router
            .oneshot(request_with_body("PUT", routes::EFFECT_DRAFT, &slow_body))
            .await
            .expect("the router answers")
    });
    wait_started(held.started).await;

    // A beat of the same structure joins the build and renews the lease of the slot on the
    // lights: ten seconds were left, and the whole lease is left now.
    assert_eq!(
        json(put_stack_draft(&harness, &changed, &epoch, 3).await).await["applied"],
        true
    );
    let status: canvas_proto::api::DraftStatus = serde_json::from_value(
        json(harness.router.clone().oneshot(request("GET", routes::EFFECT_DRAFT)).await.unwrap()).await,
    )
    .expect("a DraftStatus");
    assert_eq!(
        status.lease_remaining_ms,
        canvas_proto::consts::DRAFT_LEASE.as_millis() as u64,
        "the joining beat renewed the lease"
    );

    // The clock runs past the lease while the build is still loading: the draft stays active,
    // because the page that owns it has a build in flight for its epoch.
    harness
        .draft_clock
        .advance(canvas_proto::consts::DRAFT_LEASE + Duration::from_secs(5));
    let status: canvas_proto::api::DraftStatus = serde_json::from_value(
        json(harness.router.clone().oneshot(request("GET", routes::EFFECT_DRAFT)).await.unwrap()).await,
    )
    .expect("a DraftStatus");
    assert!(status.active, "a slot does not expire under its own page's build");
    assert_eq!(
        harness.engine.effect_id.lock().unwrap().clone(),
        Some("stack:Joinlease".to_string()),
        "the prior effect was not put back"
    );

    // The build lands, and the lease starts again from the landing.
    held.go.send(()).expect("the build is released");
    let late = slow.await.expect("the task ends");
    assert_eq!(json(late).await["applied"], true);
    let status: canvas_proto::api::DraftStatus = serde_json::from_value(
        json(harness.router.clone().oneshot(request("GET", routes::EFFECT_DRAFT)).await.unwrap()).await,
    )
    .expect("a DraftStatus");
    assert!(status.active, "the build that outlived the lease landed");
    assert_eq!(
        status.lease_remaining_ms,
        canvas_proto::consts::DRAFT_LEASE.as_millis() as u64,
        "the landing set a fresh lease"
    );
}

#[tokio::test]
async fn a_stale_pages_stop_and_delete_end_nothing() {
    let (user, _builds) = counting_user(None);
    let harness = build_with("r3-epoch-gate", Some(user));
    add_html(&harness, "Tinted.html", TINTED_HTML);
    prior_is_solid(&harness).await;
    let draft_stack = stack("stack:Gated", vec![layer("l1", "html:Tinted")]);
    let page_a = page(0xa1);
    let page_b = page(0xb1);

    // B opens first; A is the newer page and takes the draft.
    assert_eq!(
        json(put_stack_draft(&harness, &draft_stack, &page_b, 1).await).await["applied"],
        true
    );
    assert_eq!(
        json(put_stack_draft(&harness, &draft_stack, &page_a, 1).await).await["applied"],
        true
    );

    // B's Stop ends nothing, and says who owns the draft.
    let stale = harness
        .router
        .clone()
        .oneshot(request("DELETE", &format!("{}?epoch={page_b}", routes::EFFECT_DRAFT)))
        .await
        .unwrap();
    assert_eq!(stale.status(), StatusCode::OK);
    let body = json(stale).await;
    assert_eq!(body["applied"], false, "{body}");
    assert_eq!(body["active"], true, "A's draft is still on the lights: {body}");
    assert_eq!(body["epoch"], page_a.as_str());
    assert_eq!(
        harness.engine.effect_id.lock().unwrap().clone(),
        Some("stack:Gated".to_string()),
        "the prior effect was not put back"
    );

    // A's own Stop applies, and an older caller's Stop with no epoch still works as it did.
    let owned = harness
        .router
        .clone()
        .oneshot(request("DELETE", &format!("{}?epoch={page_a}", routes::EFFECT_DRAFT)))
        .await
        .unwrap();
    let body = json(owned).await;
    assert_eq!(body["applied"], true);
    assert_eq!(body["active"], false);
    assert_eq!(
        harness.engine.effect_id.lock().unwrap().clone(),
        Some("solid".to_string())
    );
    let without_epoch = harness
        .router
        .clone()
        .oneshot(request("DELETE", routes::EFFECT_DRAFT))
        .await
        .unwrap();
    assert_eq!(without_epoch.status(), StatusCode::OK);
    let body = json(without_epoch).await;
    assert!(body["applied"].is_null(), "a DELETE with no epoch answers no applied: {body}");

    // The preview route takes the same epoch, with the same rule.
    let preview = stack("stack:Previewgate", vec![layer("l1", "solid")]);
    assert_eq!(json(put_preview(&harness, &preview, &page_b, 1).await).await["applied"], true);
    assert_eq!(json(put_preview(&harness, &preview, &page_a, 1).await).await["applied"], true);
    let stale = harness
        .router
        .clone()
        .oneshot(request("DELETE", &format!("{}?epoch={page_b}", routes::STACK_PREVIEW)))
        .await
        .unwrap();
    assert_eq!(stale.status(), StatusCode::OK);
    let body = json(stale).await;
    assert_eq!(body["applied"], false, "{body}");
    assert_eq!(body["running"], false, "nothing was dropped: {body}");
    assert!(
        harness.app.stack_preview.snapshot().is_some(),
        "A's preview is still on screen"
    );

    let owned = harness
        .router
        .clone()
        .oneshot(request("DELETE", &format!("{}?epoch={page_a}", routes::STACK_PREVIEW)))
        .await
        .unwrap();
    let body = json(owned).await;
    assert_eq!(body["applied"], true);
    assert_eq!(body["running"], true);
    assert!(harness.app.stack_preview.snapshot().is_none());

    // An epoch that is not 16 hex characters is refused before anything ends.
    for bad in ["", "e", "0123456789abcde", "0123456789abcdeg"] {
        assert_eq!(
            harness
                .router
                .clone()
                .oneshot(request("DELETE", &format!("{}?epoch={bad}", routes::EFFECT_DRAFT)))
                .await
                .unwrap()
                .status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "the draft Stop refuses the epoch {bad:?}"
        );
        assert_eq!(
            harness
                .router
                .clone()
                .oneshot(request("DELETE", &format!("{}?epoch={bad}", routes::STACK_PREVIEW)))
                .await
                .unwrap()
                .status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "the preview DELETE refuses the epoch {bad:?}"
        );
    }
}

/// Reads one server frame: its opcode and payload (the server's frames are unmasked).
async fn read_frame(stream: &mut tokio::io::DuplexStream) -> (u8, Vec<u8>) {
    use tokio::io::AsyncReadExt;
    let mut header = [0u8; 2];
    stream
        .read_exact(&mut header)
        .await
        .expect("a frame header is read");
    let opcode = header[0] & 0x0f;
    assert_eq!(header[1] & 0x80, 0, "a server frame is unmasked");
    let mut len = u64::from(header[1] & 0x7f);
    if len == 126 {
        let mut extended = [0u8; 2];
        stream.read_exact(&mut extended).await.expect("the length");
        len = u64::from(u16::from_be_bytes(extended));
    } else if len == 127 {
        let mut extended = [0u8; 8];
        stream.read_exact(&mut extended).await.expect("the length");
        len = u64::from_be_bytes(extended);
    }
    let mut payload = vec![0u8; len as usize];
    stream
        .read_exact(&mut payload)
        .await
        .expect("the payload is read");
    (opcode, payload)
}

#[tokio::test]
async fn a_second_stack_preview_socket_is_refused_with_a_reason() {
    let harness = build("r3-one-socket");
    let server = serve(harness.router.clone());

    // The first stack socket takes the preview engine's sink.
    let mut first = open_preview_socket(&server, "&stack=1").await;
    let sink = preview_sink(&harness.preview_engine).await;

    // The second is closed at once, with a reason the page can show, and takes nothing.
    let mut second = open_preview_socket(&server, "&stack=1").await;
    let (opcode, payload) = tokio::time::timeout(Duration::from_secs(10), read_frame(&mut second))
        .await
        .expect("the second socket is answered, not left hanging");
    assert_eq!(opcode, 0x8, "a close frame, not a stream");
    assert!(payload.len() >= 2, "the close carries a code");
    let code = u16::from_be_bytes([payload[0], payload[1]]);
    assert_eq!(code, 1013, "try again later");
    let reason = String::from_utf8_lossy(&payload[2..]).into_owned();
    assert!(
        reason.contains("stack preview"),
        "the reason says what is open: {reason:?}"
    );

    // The first socket still streams from the same sink.
    submit_frame(&sink, &[1, 2, 3, 4, 5, 6]);
    let (opcode, payload) = tokio::time::timeout(Duration::from_secs(10), read_frame(&mut first))
        .await
        .expect("the first socket still streams");
    assert_eq!(opcode, 0x2, "the first socket still streams");
    assert_eq!(payload, vec![2, 0, 1, 0, 1, 2, 3, 4, 5, 6]);
}

/// Waits on tokio's clock (paused in these tests, so no wall time passes) while `busy` holds, for
/// at most `limit`. The caller asserts on the state afterwards.
async fn wait_while_within(limit: Duration, busy: impl Fn() -> bool) {
    let started = tokio::time::Instant::now();
    while busy() && started.elapsed() < limit {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(start_paused = true)]
async fn a_stack_preview_client_that_never_reads_is_dropped_and_the_next_opens() {
    let harness = build("r3-stalled-stack-socket");
    let server = serve(harness.router.clone());

    // A pipe of 512 bytes each way, and a client that never reads: a 12,000-byte frame blocks
    // the server's send.
    let stalled = open_preview_socket_with_buffer(&server, "&stack=1", Some(512)).await;
    let sink = preview_sink(&harness.preview_engine).await;
    assert_eq!(harness.app.stack_subs.subscribers(), 1);

    for _ in 0..4 {
        sink.submit(80, 50, vec![0; 12_000]);
    }

    // Within the feed's send timeout (on tokio's paused clock), the stalled session ends and
    // gives back the engine's preview sink.
    let limit = harness.app.scene.feed.send_timeout() + Duration::from_millis(200);
    let started = tokio::time::Instant::now();
    wait_while_within(limit, || harness.app.stack_subs.subscribers() != 0).await;
    assert_eq!(
        harness.app.stack_subs.subscribers(),
        0,
        "the stalled stack preview still holds its subscriber slot after {:?}",
        started.elapsed()
    );
    assert!(
        harness.preview_engine.preview.lock().unwrap().is_none(),
        "the engine's preview sink was not released"
    );

    // A new stack preview socket can open and stream frames.
    let mut fresh = open_preview_socket(&server, "&stack=1").await;
    let fresh_sink = preview_sink(&harness.preview_engine).await;
    submit_frame(&fresh_sink, &[1, 2, 3, 4, 5, 6]);
    let (opcode, payload) = tokio::time::timeout(Duration::from_secs(5), read_frame(&mut fresh))
        .await
        .expect("the new stack preview socket streams");
    assert_eq!(opcode, 0x2, "a binary frame");
    assert_eq!(payload, vec![2, 0, 1, 0, 1, 2, 3, 4, 5, 6]);
    drop(stalled);
}

#[tokio::test(start_paused = true)]
async fn a_refused_stack_preview_socket_that_never_reads_does_not_hold_the_session() {
    let harness = build("r3-refused-stalled-socket");
    let server = serve(harness.router.clone());

    let first = open_preview_socket(&server, "&stack=1").await;
    let _sink = preview_sink(&harness.preview_engine).await;
    assert_eq!(harness.app.stack_subs.subscribers(), 1);

    // A 32-byte duplex holds less than the 1013 close frame (~49 bytes), and this client never
    // reads after the 101 head.
    let stalled_second = open_preview_socket_with_buffer(&server, "&stack=1", Some(32)).await;
    drop(first);

    let limit = harness.app.scene.feed.send_timeout() + Duration::from_millis(200);
    let started = tokio::time::Instant::now();
    wait_while_within(limit, || harness.app.stack_subs.subscribers() != 0).await;
    assert_eq!(
        harness.app.stack_subs.subscribers(),
        0,
        "the refused stalled socket still holds the session after {:?}",
        started.elapsed()
    );
    assert!(
        harness.preview_engine.preview.lock().unwrap().is_none(),
        "the engine's preview sink was not released"
    );

    let mut third = open_preview_socket(&server, "&stack=1").await;
    let third_sink = preview_sink(&harness.preview_engine).await;
    submit_frame(&third_sink, &[7, 8, 9, 1, 2, 3]);
    let (opcode, payload) = tokio::time::timeout(Duration::from_secs(5), read_frame(&mut third))
        .await
        .expect("a third stack preview opens and streams");
    assert_eq!(opcode, 0x2);
    assert_eq!(payload, vec![2, 0, 1, 0, 7, 8, 9, 1, 2, 3]);
    drop(stalled_second);
}

#[tokio::test(start_paused = true)]
async fn a_plain_preview_client_that_never_reads_is_dropped_and_the_engine_parks() {
    let harness = build("r3-stalled-plain-socket");
    let server = serve(harness.router.clone());

    let stalled = open_preview_socket_with_buffer(&server, "", Some(512)).await;
    let sink = preview_sink(&harness.engine).await;
    assert_eq!(harness.app.preview_subs.subscribers(), 1);

    for _ in 0..4 {
        sink.submit(80, 50, vec![0; 12_000]);
    }

    let limit = harness.app.scene.feed.send_timeout() + Duration::from_millis(200);
    let started = tokio::time::Instant::now();
    wait_while_within(limit, || harness.app.preview_subs.subscribers() != 0).await;
    assert_eq!(
        harness.app.preview_subs.subscribers(),
        0,
        "the stalled plain preview still holds its subscriber slot after {:?}",
        started.elapsed()
    );
    assert!(
        harness.engine.preview.lock().unwrap().is_none(),
        "the main engine's preview sink was not released"
    );
    drop(stalled);
}

/// #831: an editor window and `canvas-rgb preview effect` watch at the same time. A second plain
/// socket used to take the engine's one sink, which closed the first.
#[tokio::test(start_paused = true)]
async fn every_plain_preview_socket_gets_the_pictures_until_it_leaves() {
    let harness = build("r3-two-plain-sockets");
    let server = serve(harness.router.clone());
    let limit = Duration::from_secs(5);
    let subs = || harness.app.preview_subs.subscribers();

    let mut first = open_preview_socket(&server, "").await;
    wait_while_within(limit, || subs() != 1).await;
    let mut second = open_preview_socket(&server, "").await;
    wait_while_within(limit, || subs() != 2).await;

    // The second socket's subscription is counted just before its sink joins, so pictures are
    // offered until it has one.
    let submit = async {
        loop {
            submit_frame(&preview_sink(&harness.engine).await, &[7, 7, 7, 7, 7, 7]);
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let read = async {
        for socket in [&mut first, &mut second] {
            let (opcode, payload) = tokio::time::timeout(limit, read_frame(socket)).await.expect("a picture");
            assert_eq!((opcode, payload.len()), (0x2, 10));
        }
    };
    tokio::select! {
        _ = submit => unreachable!(),
        _ = read => {}
    }

    drop(first);
    wait_while_within(limit, || subs() != 1).await;
    assert!(harness.engine.preview.lock().unwrap().is_some(), "one socket still watches");
    // Whatever was queued before is read first; the new picture must still come.
    submit_frame(&preview_sink(&harness.engine).await, &[9, 9, 9, 9, 9, 9]);
    let marked = async {
        while read_frame(&mut second).await.1[4..] != [9, 9, 9, 9, 9, 9] {}
    };
    tokio::time::timeout(limit, marked).await.expect("the second socket keeps streaming");

    drop(second);
    wait_while_within(limit, || harness.engine.preview.lock().unwrap().is_some()).await;
    assert!(harness.engine.preview.lock().unwrap().is_none(), "the last one parks the engine");
}

// ================================================================ the review fixes

/// A spawned HTML draft PUT, so a test can hold one build and move on.
fn spawn_html_draft(
    harness: &Harness,
    html: &str,
) -> tokio::task::JoinHandle<axum::response::Response> {
    let body = serde_json::json!({ "html": html, "props": {} }).to_string();
    let router = harness.router.clone();
    tokio::spawn(async move {
        router
            .oneshot(request_with_body("PUT", routes::EFFECT_DRAFT, &body))
            .await
            .expect("the router answers")
    })
}

fn draft_id_of(html: &str) -> String {
    format!(
        "{}{}",
        canvas_proto::consts::DRAFT_ID_PREFIX,
        canvas_daemon::user_effects::source_hash(html)
    )
}

#[tokio::test]
async fn a_distinct_draft_source_does_not_build_while_the_draft_slots_are_held() {
    let mut gated = GatedUser::new();
    let harness = build_with_draft("r4-draft-bound", gated.builder());
    gated.forget_counts();
    prior_is_solid(&harness).await;
    let first = VALID_HTML.to_string();
    let second = VALID_HTML.replace("Spark", "Spark Two");
    let third = VALID_HTML.replace("Spark", "Spark Three");

    // Two builds hold the two preview render slots.
    gated.hold(&draft_id_of(&first));
    let first_put = spawn_html_draft(&harness, &first);
    gated.wait_started(&draft_id_of(&first)).await;
    gated.hold(&draft_id_of(&second));
    let second_put = spawn_html_draft(&harness, &second);
    gated.wait_started(&draft_id_of(&second)).await;

    // A third distinct source starts no build: the daemon answers 503 with Retry-After,
    // as the preview routes do, and the draft book is left alone.
    let busy = put_html_draft(&harness, &third).await;
    assert_eq!(busy.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        busy.headers().get("retry-after").and_then(|v| v.to_str().ok()),
        Some("1")
    );
    assert_eq!(
        gated.builds_of(&draft_id_of(&third)),
        0,
        "no build of the third source started while both slots were held"
    );

    // A slot frees when a held build finishes; the next beat builds the third source.
    gated.release(&draft_id_of(&first));
    let answer = answered("the first held build did not finish", first_put).await;
    assert_eq!(answer.status(), StatusCode::OK);
    let built = tokio::time::timeout(Duration::from_secs(5), put_html_draft(&harness, &third))
        .await
        .expect("the third source did not build once a slot freed");
    assert_eq!(built.status(), StatusCode::OK);
    assert_eq!(json(built).await["applied"], true);
    assert_eq!(gated.builds_of(&draft_id_of(&third)), 1);

    gated.release(&draft_id_of(&second));
    let answer = answered("the second held build did not finish", second_put).await;
    assert_eq!(answer.status(), StatusCode::OK);
}

#[tokio::test]
async fn an_aborted_preview_put_keeps_its_slot_until_the_build_finishes() {
    let (harness, mut gated) = superseded_harness("r4-preview-abort-slot");
    gated.forget_counts();
    let epoch = page(0xe7);
    gated.hold("html:Tinted");
    let stack = stack("stack:Abortslot", vec![layer("l1", "html:Tinted")]);
    let put = spawn_preview(harness.router.clone(), &stack, &epoch, 1);
    gated.wait_started("html:Tinted").await;

    // The client goes away mid-build, as hyper drops the handler's future: the build keeps
    // running, and its slot stays taken until it finishes.
    put.abort();
    let _ = put.await;
    assert_eq!(
        harness.app.preview_slots.available_permits(),
        1,
        "the build still holds its slot after the PUT's future is dropped"
    );
    gated.release("html:Tinted");
    let freed = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if harness.app.preview_slots.available_permits() == 2 {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await;
    assert!(freed.is_ok(), "the slot freed once the build ended");
}

#[tokio::test]
async fn a_joining_page_keeps_the_draft_out_of_the_sweepers_hands() {
    let (harness, mut gated) = superseded_harness("r4-join-epoch");
    gated.forget_counts();
    prior_is_solid(&harness).await;
    let page_one = page(0xe11);
    let page_two = page(0xe12);
    let landed = stack("stack:Joinepoch", vec![layer("l1", "html:Tinted")]);

    // Page one's draft lands: the slot is on the lights, with the whole lease ahead.
    assert_eq!(
        json(put_stack_draft(&harness, &landed, &page_one, 1).await).await["applied"],
        true
    );
    harness.draft_clock.advance(Duration::from_secs(5));

    // Page one's next structure starts a build, held open.
    let changed = stack("stack:Joinepoch", vec![layer("l1", "html:Other")]);
    gated.hold("html:Other");
    let rebuild_router = harness.router.clone();
    let rebuild_body = stack_draft_body(&changed, &page_one, 2);
    let rebuild = tokio::spawn(async move {
        rebuild_router
            .oneshot(request_with_body("PUT", routes::EFFECT_DRAFT, &rebuild_body))
            .await
            .expect("the router answers")
    });
    gated.wait_started("html:Other").await;

    // A newer page joins that build; its beat applies.
    let beat = json(put_stack_draft(&harness, &changed, &page_two, 1).await).await;
    assert_eq!(beat["applied"], true, "the joining page's beat applies");

    // The clock runs past the draft's lease while the joined build is still loading: the
    // page that joined does not watch its draft expire under it.
    harness
        .draft_clock
        .advance(canvas_proto::consts::DRAFT_LEASE + Duration::from_secs(6));
    let status: canvas_proto::api::DraftStatus = serde_json::from_value(
        json(harness.router.clone().oneshot(request("GET", routes::EFFECT_DRAFT)).await.unwrap()).await,
    )
    .expect("a DraftStatus");
    assert!(status.active, "the joining page's draft is still on the lights");
    assert_eq!(
        harness.engine.effect_id.lock().unwrap().clone(),
        Some("stack:Joinepoch".to_string()),
        "the prior effect was not put back while the joined build was still loading"
    );

    // The joining page's next beat also applies, instead of finding its draft gone.
    let beat = json(put_stack_draft(&harness, &changed, &page_two, 2).await).await;
    assert_eq!(beat["applied"], true);

    gated.release("html:Other");
    let answer = answered("the joined build did not finish", rebuild).await;
    assert_eq!(json(answer).await["applied"], true);
}

// ================================================================ #407: a stack reads the strip

/// A leaf builder that hands every layer a real built-in effect, by id.
///
/// The stack compositor is what #407 is about, so the layers here are the real effects: Fire
/// and Audio Spectrum answer the column, Rain answers the cell.
fn real_leaves() -> LeafBuilder {
    Arc::new(|id: &str| match id {
        "fire" => Ok(Box::new(canvas_effects::fire::Fire::with_seed(372)) as Box<dyn Effect>),
        "rain" => Ok(Box::new(canvas_effects::rain::Rain::with_seed(372)) as Box<dyn Effect>),
        "audio_spectrum" => Ok(Box::new(canvas_effects::audio_spectrum::AudioSpectrum::new())
            as Box<dyn Effect>),
        other => Err(format!("no effect with the id {other}")),
    })
}

/// The colours every LED shows on a painted group canvas, with the read the group answers
/// (#407).
///
/// This is the engine's own rule (`canvas-core`'s scene engine): a strip LED reads its whole
/// column when the group's effect asks for it, and its cell at mid-height otherwise.
fn strip_colours(
    devices: &[DeviceInfo],
    canvas: &Canvas,
    read: StripRead,
) -> Vec<canvas_proto::Rgb8> {
    let (_lights, plan) = stack::zone_group(devices);
    let scale = canvas_core::SCENE_RENDER_SCALE;
    let mut out = Vec::new();
    for samples in &plan.lights {
        let scaled: Vec<canvas_core::geometry::LedSample> = samples
            .leds
            .iter()
            .map(|sample| canvas_core::geometry::LedSample {
                center_x: sample.center_x * scale,
                center_y: sample.center_y * scale,
                bounds: sample.bounds.map(|v| v * scale),
                sampled: sample.sampled,
            })
            .collect();
        let mut colours = Vec::new();
        if read == StripRead::Column {
            canvas_core::sampling::sample_led_columns(
                &canvas.pixels,
                canvas.width,
                canvas.height,
                &scaled,
                &mut colours,
            );
        } else {
            canvas_core::sampling::sample_leds(
                &canvas.pixels,
                canvas.width,
                canvas.height,
                &scaled,
                canvas_core::SCENE_SAMPLING,
                &mut colours,
            );
        }
        out.extend(colours);
    }
    out
}

/// The level a strip shows: the mean of every LED's colour, 0..255.
fn strip_level(devices: &[DeviceInfo], canvas: &Canvas, read: StripRead) -> f64 {
    let colours = strip_colours(devices, canvas, read);
    if colours.is_empty() {
        return 0.0;
    }
    let sum: f64 = colours
        .iter()
        .map(|c| (f64::from(c.r) + f64::from(c.g) + f64::from(c.b)) / 3.0)
        .sum();
    sum / colours.len() as f64
}

/// The brightest LED the strip shows: the mean of its colour, 0..255.
fn strip_peak(devices: &[DeviceInfo], canvas: &Canvas, read: StripRead) -> f64 {
    strip_colours(devices, canvas, read)
        .iter()
        .map(|c| (f64::from(c.r) + f64::from(c.g) + f64::from(c.b)) / 3.0)
        .fold(0.0, f64::max)
}

/// The group's canvas, at the size the engine renders a group in.
fn group_canvas() -> Canvas {
    Canvas::with_scale(canvas_core::SCENE_RENDER_SCALE)
}

/// The props of the layer `l1`: a fire at full intensity, so the flame is bright. It still
/// cools inside the bottom half of the canvas, so the cell at mid-height reads the cold gap
/// above it and the column reads the flame.
fn fire_props() -> Props {
    let mut props = Props::new();
    props.insert("l1.intensity".to_string(), canvas_proto::PropValue::Number(100.0));
    props
}

/// The props of a rain layer: the "Purple Rain" values of #372, which move a strip LED by more
/// than the bar of 30 (of 255) that a strip LED has to move for the rain to be seen.
///
/// The prefix is the layer's id, or empty for a rain that is not in a stack.
fn rain_props(layer: &str) -> Props {
    let prefix = if layer.is_empty() { String::new() } else { format!("{layer}.") };
    let mut props = Props::new();
    props.insert(format!("{prefix}density"), canvas_proto::PropValue::Number(252.0));
    props.insert(format!("{prefix}speed"), canvas_proto::PropValue::Number(247.0));
    props.insert(
        format!("{prefix}drop_color"),
        canvas_proto::PropValue::Color(canvas_proto::Rgb8::new(0x55, 0x2b, 0x7b)),
    );
    props.insert(
        format!("{prefix}background"),
        canvas_proto::PropValue::Color(canvas_proto::Rgb8::new(0x1b, 0x00, 0x3c)),
    );
    props
}

/// What a strip shows over a run of frames: how far each LED moves, and how bright it is at
/// the end.
#[derive(Default)]
struct StripTrace {
    low: Vec<[u8; 3]>,
    high: Vec<[u8; 3]>,
    last: Vec<canvas_proto::Rgb8>,
}

impl StripTrace {
    fn push(&mut self, colours: &[canvas_proto::Rgb8]) {
        if self.low.len() != colours.len() {
            self.low = vec![[255; 3]; colours.len()];
            self.high = vec![[0; 3]; colours.len()];
        }
        for (index, colour) in colours.iter().enumerate() {
            for (channel, value) in [colour.r, colour.g, colour.b].into_iter().enumerate() {
                self.low[index][channel] = self.low[index][channel].min(value);
                self.high[index][channel] = self.high[index][channel].max(value);
            }
        }
        self.last = colours.to_vec();
    }

    /// The widest channel range of every LED, of 255: the measure of #372.
    fn ranges(&self) -> Vec<u32> {
        self.low
            .iter()
            .zip(self.high.iter())
            .map(|(low, high)| {
                (0..3).map(|c| u32::from(high[c]) - u32::from(low[c])).max().unwrap_or(0)
            })
            .collect()
    }

    /// The mean level of the last frame, of 255.
    fn level(&self) -> f64 {
        if self.last.is_empty() {
            return 0.0;
        }
        let sum: f64 = self
            .last
            .iter()
            .map(|c| (f64::from(c.r) + f64::from(c.g) + f64::from(c.b)) / 3.0)
            .sum();
        sum / self.last.len() as f64
    }
}

/// #407: a stack whose layer is Fire shows the flame on the strip.
///
/// The stack draws one picture, so it reads every layer with that layer's own reading: Fire
/// answers the column, and the stack paints the LED the column of the flame.
#[test]
fn a_stack_whose_layer_is_fire_reads_a_lit_strip() {
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 8)])];
    let stack = stack("stack:Fire", vec![layer("l1", "fire")]);
    let mut effect = stack_effect!(&stack, real_leaves(), live_for(&stack), areas_for(&devices));
    effect.init(&fire_props());
    let mut canvas = group_canvas();
    for _ in 0..120 {
        effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    }
    let read = effect.strip_read();
    let level = strip_level(&devices, &canvas, StripRead::Column);
    let peak = strip_peak(&devices, &canvas, StripRead::Column);
    println!("#407 the fire stack answers {read:?}: the strip shows {level:.1} (peak {peak:.1})");
    assert_eq!(read, StripRead::Column, "every layer answers the column, so the stack does");
    assert!(peak > 15.0, "the strip shows the flame: peak {peak:.1}");
}

/// #407: the same for Audio Spectrum, with a fake spectrum: the bars reach a quarter of the
/// canvas, so the cell at mid-height is above them and reads black.
#[test]
fn a_stack_whose_layer_is_audio_spectrum_reads_a_lit_strip() {
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 8)])];
    let stack = stack("stack:Audio", vec![layer("l1", "audio_spectrum")]);
    let mut effect = stack_effect!(&stack, real_leaves(), live_for(&stack), areas_for(&devices));
    effect.init(&Props::new());
    let mut canvas = group_canvas();
    let spectrum = Arc::new(canvas_proto::traits::AudioSpectrum {
        centers_hz: (0..32).map(|i| 60.0 * 2f32.powf(i as f32 / 4.0)).collect(),
        magnitudes: vec![0.25; 32],
    });
    let inputs = Inputs { time: 0.0, screen: None, audio: Some(spectrum) };
    for _ in 0..30 {
        effect.update(1.0 / 30.0, &mut canvas, &inputs);
    }
    let read = effect.strip_read();
    let level = strip_level(&devices, &canvas, StripRead::Column);
    let peak = strip_peak(&devices, &canvas, StripRead::Column);
    println!("#407 the audio stack answers {read:?}: the strip shows {level:.1} (peak {peak:.1})");
    assert_eq!(read, StripRead::Column, "every layer answers the column, so the stack does");
    assert!(peak > 15.0, "the strip shows the bars: peak {peak:.1}");
}

/// #407: a stack of a flame and the bars fills a strip too: both layers answer the column, so
/// the stack answers it.
#[test]
fn a_stack_of_fire_and_audio_spectrum_reads_a_lit_strip() {
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 8)])];
    let stack = stack(
        "stack:Both",
        vec![layer("l1", "fire"), layer("l2", "audio_spectrum")],
    );
    let mut effect = stack_effect!(&stack, real_leaves(), live_for(&stack), areas_for(&devices));
    let mut props = Props::new();
    props.insert("l1.intensity".to_string(), canvas_proto::PropValue::Number(100.0));
    effect.init(&props);
    let mut canvas = group_canvas();
    let spectrum = Arc::new(canvas_proto::traits::AudioSpectrum {
        centers_hz: (0..32).map(|i| 60.0 * 2f32.powf(i as f32 / 4.0)).collect(),
        magnitudes: vec![0.25; 32],
    });
    let inputs = Inputs { time: 0.0, screen: None, audio: Some(spectrum) };
    for _ in 0..30 {
        effect.update(1.0 / 30.0, &mut canvas, &inputs);
    }
    let read = effect.strip_read();
    let level = strip_level(&devices, &canvas, read);
    let peak = strip_peak(&devices, &canvas, read);
    println!(
        "#407 the fire and the bars answer {read:?}: the strip shows {level:.1} (peak {peak:.1})"
    );
    assert_eq!(read, StripRead::Column, "every layer answers the column, so the stack does");
    assert!(peak > 15.0, "the strip shows the flame and the bars: peak {peak:.1}");
}

/// #407: a layer kept to a zone is masked to that zone, and the mask is read with the layer's
/// own reading, so the strip reads the flame and not only the cell at mid-height.
#[test]
fn a_stack_whose_fire_layer_is_kept_to_a_zone_reads_a_lit_strip() {
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 8)])];
    let stack = stack(
        "stack:Fire",
        vec![with_area(
            layer("l1", "fire"),
            LayerArea::Zone { device: DeviceId("d".into()), zone: 0 },
        )],
    );
    let mut effect = stack_effect!(&stack, real_leaves(), live_for(&stack), areas_for(&devices));
    effect.init(&fire_props());
    let mut canvas = group_canvas();
    for _ in 0..120 {
        effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    }
    let read = effect.strip_read();
    let level = strip_level(&devices, &canvas, StripRead::Column);
    let peak = strip_peak(&devices, &canvas, StripRead::Column);
    println!(
        "#407 the masked fire stack answers {read:?}: the strip shows {level:.1} (peak {peak:.1})"
    );
    assert_eq!(read, StripRead::Column, "every layer answers the column, so the stack does");
    assert!(
        peak > 15.0,
        "the strip shows the flame through the zone's mask: peak {peak:.1}"
    );
}

/// #407: the ruling — a stack reads every layer with that layer's own reading, and paints
/// each strip LED the blend of those reads.
#[test]
fn a_stack_whose_layers_disagree_answers_the_cell_and_reads_each_layer_on_its_own() {
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 8)])];
    // The Fire at the bottom, the Rain over it: one layer answers the column, the other the
    // cell, and the stack answers the cell because that is where it paints the blend.
    let mixed = stack("stack:Two", vec![layer("l1", "fire"), layer("l2", "rain")]);
    let effect = stack_effect!(&mixed, real_leaves(), live_for(&mixed), areas_for(&devices));
    assert_eq!(effect.strip_read(), StripRead::Cell);
    // A stack whose layers agree answers what they agree on.
    let same = stack("stack:Two", vec![layer("l1", "fire"), layer("l2", "fire")]);
    let effect = stack_effect!(&same, real_leaves(), live_for(&same), areas_for(&devices));
    assert_eq!(effect.strip_read(), StripRead::Column);
    let cells = stack("stack:Two", vec![layer("l1", "rain"), layer("l2", "rain")]);
    let effect = stack_effect!(&cells, real_leaves(), live_for(&cells), areas_for(&devices));
    assert_eq!(effect.strip_read(), StripRead::Cell);
}

/// #407: the rain over a flame keeps its motion on the strip, and reads as the rain alone.
///
/// The stack answers one read for the whole picture, and the column over the full height
/// averages a falling line away: the rain's own cell is what the strip must see. The bar is
/// #372's: a strip LED has to move 30 (of 255) for the rain to be seen.
#[test]
fn rain_over_fire_keeps_the_rains_motion_on_a_strip() {
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 8)])];
    let mixed = stack("stack:Two", vec![layer("l1", "fire"), layer("l2", "rain")]);
    let mut effect = stack_effect!(&mixed, real_leaves(), live_for(&mixed), areas_for(&devices));
    effect.init(&rain_props("l2"));
    let mut canvas = group_canvas();
    // The same rain, not in a stack: the same seed, the same props, the same frames.
    let mut alone = canvas_effects::rain::Rain::with_seed(372);
    alone.init(&rain_props(""));
    let mut alone_canvas = group_canvas();
    // A warm-up of 120 frames, then 120 measured ones: the same measure #372 took.
    let read = effect.strip_read();
    let mut trace = StripTrace::default();
    for frame in 0..240 {
        effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
        alone.update(1.0 / 30.0, &mut alone_canvas, &Inputs::default());
        if frame >= 120 {
            trace.push(&strip_colours(&devices, &canvas, read));
        }
    }
    let ranges = trace.ranges();
    let level = trace.level();
    println!(
        "#407 the rain over the fire answers {read:?}: the strip's LED ranges {ranges:?} of 255, \
         the level is {level:.1}"
    );
    for (led, range) in ranges.iter().enumerate() {
        assert!(
            *range >= 30,
            "LED {led} moved only {range} of 255 in 120 frames: {ranges:?}, the bar is 30"
        );
    }
    assert!(level > 0.0, "the strip is not dark: the level is {level:.1}");

    // The rain is on top at full opacity, so the strip shows what the rain reads alone: the
    // fire is under it and the stack reads the rain by its own cell, not by a column.
    let in_stack = strip_colours(&devices, &canvas, read);
    let not_in_stack = strip_colours(&devices, &alone_canvas, StripRead::Cell);
    let mut worst = 0i32;
    for (index, (a, b)) in in_stack.iter().zip(not_in_stack.iter()).enumerate() {
        let delta = [
            (i32::from(a.r) - i32::from(b.r)).abs(),
            (i32::from(a.g) - i32::from(b.g)).abs(),
            (i32::from(a.b) - i32::from(b.b)).abs(),
        ]
        .into_iter()
        .max()
        .unwrap_or(0);
        worst = worst.max(delta);
        assert!(
            delta <= 1,
            "LED {index} reads {a:?} over the fire and {b:?} out of it, off by {delta}"
        );
    }
    println!("#407 the rain over the fire reads as the rain alone: the worst LED is off by {worst}");
}

/// #407: a stack that mixes a flame with another effect answers the cell, and the strip shows
/// the top layer's cell.
///
/// The stack draws one picture, so one read has to serve every layer: the flame answers the
/// column, the rain the cell. The stack answers the cell when its layers disagree, and the
/// strip reads the picture's cell at mid-height. With the flame on top that cell is the cold
/// gap above the flame, so the strip reads dark; with the rain on top it is the rain's own
/// cell, and the rain keeps moving.
///
/// The two orders are measured here, so the release note and the code say the same thing.
#[test]
fn fire_over_rain_answers_the_cell_and_the_strip_shows_the_fires_cell() {
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 8)])];
    // The rain under the flame: the flame is painted last, so at the Normal blend its cell is
    // what the strip shows.
    let mixed = stack("stack:Two", vec![layer("l1", "rain"), layer("l2", "fire")]);
    let mut effect = stack_effect!(&mixed, real_leaves(), live_for(&mixed), areas_for(&devices));
    let mut props = rain_props("l1");
    props.insert("l2.intensity".to_string(), canvas_proto::PropValue::Number(100.0));
    effect.init(&props);
    let mut canvas = group_canvas();
    for _ in 0..120 {
        effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    }
    let read = effect.strip_read();
    assert_eq!(read, StripRead::Cell, "the layers disagree, so the stack answers the cell");
    let level = strip_level(&devices, &canvas, read);
    let peak = strip_peak(&devices, &canvas, read);
    println!(
        "#407 the fire over the rain answers {read:?}: the strip shows {level:.1} (peak {peak:.1})"
    );
    // The cell at mid-height is the cold gap above the flame: the strip reads dark.
    assert!(
        level < 5.0,
        "the strip shows the fire's cell, the cold gap above the flame: the level is {level:.1}"
    );
}

/// #407: the rain over the flame keeps its motion on the strip, and the strip shows the rain's
/// own cell.
///
/// The strip reads the picture's cell, and the rain is painted last at the Normal blend, so the
/// cell is the rain's: the rain moves, and the bar is #372's.
#[test]
fn rain_over_fire_answers_the_cell_and_the_strip_shows_the_rains_cell() {
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 8)])];
    let mixed = stack("stack:Two", vec![layer("l1", "fire"), layer("l2", "rain")]);
    let mut effect = stack_effect!(&mixed, real_leaves(), live_for(&mixed), areas_for(&devices));
    let mut props = rain_props("l2");
    props.insert("l1.intensity".to_string(), canvas_proto::PropValue::Number(100.0));
    effect.init(&props);
    let mut canvas = group_canvas();
    let mut trace = StripTrace::default();
    for frame in 0..240 {
        effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
        if frame >= 120 {
            trace.push(&strip_colours(&devices, &canvas, StripRead::Cell));
        }
    }
    let read = effect.strip_read();
    assert_eq!(read, StripRead::Cell, "the layers disagree, so the stack answers the cell");
    let ranges = trace.ranges();
    let level = trace.level();
    println!(
        "#407 the rain over the fire answers {read:?}: the strip's LED ranges {ranges:?} of 255, \
         the level is {level:.1}"
    );
    for (led, range) in ranges.iter().enumerate() {
        assert!(
            *range >= 30,
            "LED {led} moved only {range} of 255 in 120 frames: {ranges:?}, the bar is 30"
        );
    }
    assert!(level > 0.0, "the strip is not dark: the level is {level:.1}");
}

/// #407: a rain alone in a stack reads exactly as a rain that is not in a stack.
///
/// The stack paints the LED the blend of the layers' reads; with one layer that is the layer's
/// own read, the same cell the engine reads from the rain's picture.
#[test]
fn rain_alone_in_a_stack_reads_as_rain_alone() {
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 8)])];
    let stack = stack("stack:Rain", vec![layer("l1", "rain")]);
    let mut effect = stack_effect!(&stack, real_leaves(), live_for(&stack), areas_for(&devices));
    effect.init(&rain_props("l1"));
    let mut canvas = group_canvas();
    // The same rain, not in a stack: the same seed, the same props, the same frames.
    let mut alone = canvas_effects::rain::Rain::with_seed(372);
    alone.init(&rain_props(""));
    let mut alone_canvas = group_canvas();
    for _ in 0..120 {
        effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
        alone.update(1.0 / 30.0, &mut alone_canvas, &Inputs::default());
    }
    let in_stack = strip_colours(&devices, &canvas, StripRead::Cell);
    let not_in_stack = strip_colours(&devices, &alone_canvas, StripRead::Cell);
    assert_eq!(in_stack.len(), not_in_stack.len());
    let mut worst = 0i32;
    for (index, (a, b)) in in_stack.iter().zip(not_in_stack.iter()).enumerate() {
        let delta = [
            (i32::from(a.r) - i32::from(b.r)).abs(),
            (i32::from(a.g) - i32::from(b.g)).abs(),
            (i32::from(a.b) - i32::from(b.b)).abs(),
        ]
        .into_iter()
        .max()
        .unwrap_or(0);
        worst = worst.max(delta);
        assert_eq!(a, b, "LED {index} reads {a:?} in the stack and {b:?} out of it");
    }
    println!("#407 the rain alone in a stack reads as the rain out of it: the worst LED is off by {worst}");
}

/// #407: a stack of cell layers reads a keyboard exactly as it did before (#407's own
/// change must not move any light that is not a strip).
///
/// The keyboard sits in its own slot on the group's canvas, so the stack's strip pixels never
/// touch it: its colours are the ones the composite gives, to the bit.
#[test]
fn a_stack_of_cell_layers_reads_a_keyboard_exactly_as_before() {
    let devices = vec![device(
        "d",
        "d",
        vec![
            zone(0, "strip", ZoneKind::Linear, 8),
            zone(
                1,
                "keys",
                ZoneKind::Matrix { width: 2, height: 4, map: (0..8).map(Some).collect() },
                8,
            ),
        ],
    )];
    let stack = stack("stack:Two", vec![layer("l1", "rain"), layer("l2", "rain")]);
    let mut effect = stack_effect!(&stack, real_leaves(), live_for(&stack), areas_for(&devices));
    effect.init(&rain_props("l1"));
    let mut canvas = group_canvas();
    for _ in 0..120 {
        effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    }
    let (_lights, plan) = stack::zone_group(&devices);
    let frame = stack::sample_group(&plan, &_lights, &devices, &canvas);
    let keys = frame.get(&DeviceId("d".into())).cloned().unwrap_or_default();
    let keys = &keys[8..16];
    for (index, colour) in keys.iter().enumerate() {
        println!("#407 the keyboard LED {index} reads {} {} {}", colour.r, colour.g, colour.b);
    }
    assert_eq!(
        keys,
        &[
            canvas_proto::Rgb8::new(15, 20, 34),
            canvas_proto::Rgb8::new(28, 38, 54),
            canvas_proto::Rgb8::new(15, 21, 35),
            canvas_proto::Rgb8::new(21, 29, 44),
            canvas_proto::Rgb8::new(17, 23, 37),
            canvas_proto::Rgb8::new(24, 33, 48),
            canvas_proto::Rgb8::new(12, 18, 31),
            canvas_proto::Rgb8::new(20, 27, 42),
        ],
        "the keyboard reads exactly as it did before"
    );
}

/// A group with a strip and a fan on one device: the strip is a zone, the fan is the same
/// kind of zone read as a ring, and each sits in its own slot on the group's canvas.
fn strip_and_fan() -> (
    Vec<DeviceInfo>,
    Vec<canvas_proto::scene::Light>,
    canvas_core::arrangement::GroupPlan,
) {
    use canvas_proto::scene::{zone_light_id, Arrangement, GroupMode, Light};
    let devices = vec![device(
        "d",
        "d",
        vec![zone(0, "strip", ZoneKind::Linear, 8), zone(1, "ring", ZoneKind::Linear, 8)],
    )];
    let lights = vec![
        Light {
            id: zone_light_id(&devices[0].id, 0),
            device_id: DeviceId("d".into()),
            zone_index: 0,
            leds: None,
            name: None,
            arrangement: Arrangement::Strip,
            reversed: false,
            kind: None,
            copies: None,
            first_led: None,
            extra: Default::default(),
        },
        Light {
            id: zone_light_id(&devices[0].id, 1),
            device_id: DeviceId("d".into()),
            zone_index: 1,
            leds: None,
            name: None,
            arrangement: Arrangement::Ring,
            reversed: false,
            kind: None,
            copies: None,
            first_led: None,
            extra: Default::default(),
        },
    ];
    let members: Vec<String> = lights.iter().map(|l| l.id.clone()).collect();
    let plan = canvas_core::arrangement::build_group_plan(
        &members,
        GroupMode::FlowAcross,
        &lights,
        &devices,
    );
    (devices, lights, plan)
}

/// The area book of a group with a strip and a fan.
fn strip_and_fan_areas(
    lights: &[canvas_proto::scene::Light],
    plan: &canvas_core::arrangement::GroupPlan,
) -> Arc<std::sync::RwLock<AreaMaps>> {
    let map = AreaMap::build_for_group(plan, lights, SamplingMode::AreaAverage, 1);
    Arc::new(std::sync::RwLock::new(AreaMaps {
        version: 1,
        groups: [("g".to_string(), map)].into_iter().collect(),
    }))
}

/// The colours every LED of a plan shows on a painted group canvas: the engine's own rule.
///
/// A strip LED reads the column when the effect asks for it, and every other light its cell.
fn plan_colours(
    plan: &canvas_core::arrangement::GroupPlan,
    lights: &[canvas_proto::scene::Light],
    canvas: &Canvas,
    read: StripRead,
) -> Vec<canvas_proto::Rgb8> {
    let scale = canvas_core::SCENE_RENDER_SCALE;
    let mut out = Vec::new();
    for samples in &plan.lights {
        let scaled: Vec<canvas_core::geometry::LedSample> = samples
            .leds
            .iter()
            .map(|sample| canvas_core::geometry::LedSample {
                center_x: sample.center_x * scale,
                center_y: sample.center_y * scale,
                bounds: sample.bounds.map(|v| v * scale),
                sampled: sample.sampled,
            })
            .collect();
        let column = read == StripRead::Column
            && lights
                .iter()
                .find(|l| l.id == samples.light)
                .is_some_and(|l| l.arrangement == canvas_proto::scene::Arrangement::Strip);
        let mut colours = Vec::new();
        if column {
            canvas_core::sampling::sample_led_columns(
                &canvas.pixels,
                canvas.width,
                canvas.height,
                &scaled,
                &mut colours,
            );
        } else {
            canvas_core::sampling::sample_leds(
                &canvas.pixels,
                canvas.width,
                canvas.height,
                &scaled,
                canvas_core::SCENE_SAMPLING,
                &mut colours,
            );
        }
        out.extend(colours);
    }
    out
}

/// #407: the same for a fan, whose LEDs stand on a circle and so are read from a cell of
/// their own.
#[test]
fn a_stack_of_cell_layers_reads_a_fan_exactly_as_before() {
    let (devices, lights, plan) = strip_and_fan();
    let areas = strip_and_fan_areas(&lights, &plan);
    let stack = stack("stack:Two", vec![layer("l1", "rain"), layer("l2", "rain")]);
    let mut effect = stack_effect!(&stack, real_leaves(), live_for(&stack), areas);
    effect.init(&rain_props("l1"));
    let mut canvas = group_canvas();
    for _ in 0..120 {
        effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    }
    let frame = stack::sample_group(&plan, &lights, &devices, &canvas);
    let ring = frame.get(&DeviceId("d".into())).cloned().unwrap_or_default();
    let ring = &ring[8..16];
    for (index, colour) in ring.iter().enumerate() {
        println!("#407 the fan LED {index} reads {} {} {}", colour.r, colour.g, colour.b);
    }
    assert_eq!(
        ring,
        &[
            canvas_proto::Rgb8::new(5, 8, 20),
            canvas_proto::Rgb8::new(19, 26, 41),
            canvas_proto::Rgb8::new(32, 43, 59),
            canvas_proto::Rgb8::new(5, 8, 20),
            canvas_proto::Rgb8::new(48, 63, 83),
            canvas_proto::Rgb8::new(5, 8, 20),
            canvas_proto::Rgb8::new(5, 8, 20),
            canvas_proto::Rgb8::new(5, 8, 20),
        ],
        "the fan reads exactly as it did before"
    );
}

/// #407: a stack whose layer is Fire reads the fan as it did before, and the strip lit.
///
/// The stack answers the column for the strip, and the fan's LEDs are not a strip: they read
/// their own cells, and the layer paints them over its own box exactly as it always did.
#[test]
fn a_fire_stack_reads_a_fan_exactly_as_before_and_the_strip_lit() {
    let (devices, lights, plan) = strip_and_fan();
    let areas = strip_and_fan_areas(&lights, &plan);
    let stack = stack("stack:Fire", vec![layer("l1", "fire")]);
    let mut effect = stack_effect!(&stack, real_leaves(), live_for(&stack), areas);
    effect.init(&fire_props());
    let mut canvas = group_canvas();
    for _ in 0..120 {
        effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    }
    let frame = stack::sample_group(&plan, &lights, &devices, &canvas);
    let colours = frame.get(&DeviceId("d".into())).cloned().unwrap_or_default();
    let ring = &colours[8..16];
    for (index, colour) in ring.iter().enumerate() {
        println!("#407 the fan in the fire stack LED {index} reads {} {} {}", colour.r, colour.g, colour.b);
    }
    // The engine's own rule: the strip reads the column, the fan its cell.
    let read = effect.strip_read();
    let all = plan_colours(&plan, &lights, &canvas, read);
    assert_eq!(&all[8..16], ring, "the fan reads the same by the engine's rule");
    assert_eq!(
        ring,
        &[
            canvas_proto::Rgb8::new(0, 0, 0),
            canvas_proto::Rgb8::new(0, 0, 0),
            canvas_proto::Rgb8::new(0, 0, 0),
            canvas_proto::Rgb8::new(57, 8, 8),
            canvas_proto::Rgb8::new(84, 12, 5),
            canvas_proto::Rgb8::new(102, 15, 4),
            canvas_proto::Rgb8::new(0, 0, 0),
            canvas_proto::Rgb8::new(0, 0, 0),
        ],
        "the fan reads exactly as it did before"
    );
    // The strip reads the flame's column, and is lit.
    let strip = &all[0..8];
    let level: f64 = strip
        .iter()
        .map(|c| (f64::from(c.r) + f64::from(c.g) + f64::from(c.b)) / 3.0)
        .sum::<f64>()
        / strip.len() as f64;
    println!("#407 the fire stack answers {read:?}: the strip shows {level:.1}");
    assert!(level > 5.0, "the strip shows the flame: the level is {level:.1}");
}

/// #407: a flame kept to a device, and a fan in the same group.
///
/// The stack answers the column for the strip, and the fan is not a strip: it reads its cell.
/// The layer is painted over the strip's columns, and over the fan's cell over the device's own
/// box, so the fan reads exactly what it read before the change, and the strip is lit.
///
/// The goldens are the colours the fan read before #407: they are the same in a stack whose
/// layer covers the whole canvas, and this test is the one that reaches the case where the
/// layer is kept to a device.
#[test]
fn a_fire_layer_kept_to_a_device_reads_a_fan_exactly_as_before_and_the_strip_lit() {
    let (devices, lights, plan) = strip_and_fan();
    let areas = strip_and_fan_areas(&lights, &plan);
    let stack = stack(
        "stack:Fire",
        vec![with_area(
            layer("l1", "fire"),
            LayerArea::Device { device: DeviceId("d".into()) },
        )],
    );
    let mut effect = stack_effect!(&stack, real_leaves(), live_for(&stack), areas);
    effect.init(&fire_props());
    let mut canvas = group_canvas();
    for _ in 0..120 {
        effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    }
    let frame = stack::sample_group(&plan, &lights, &devices, &canvas);
    let colours = frame.get(&DeviceId("d".into())).cloned().unwrap_or_default();
    let ring = &colours[8..16];
    for (index, colour) in ring.iter().enumerate() {
        println!("#407 the fan beside the kept flame LED {index} reads {} {} {}", colour.r, colour.g, colour.b);
    }
    // The engine's own rule: the strip reads the column, the fan its cell.
    let read = effect.strip_read();
    let all = plan_colours(&plan, &lights, &canvas, read);
    assert_eq!(&all[8..16], ring, "the fan reads the same by the engine's rule");
    assert_eq!(
        ring,
        &[
            canvas_proto::Rgb8::new(0, 0, 0),
            canvas_proto::Rgb8::new(0, 0, 0),
            canvas_proto::Rgb8::new(0, 0, 0),
            canvas_proto::Rgb8::new(51, 7, 7),
            canvas_proto::Rgb8::new(230, 76, 0),
            canvas_proto::Rgb8::new(95, 14, 4),
            canvas_proto::Rgb8::new(0, 0, 0),
            canvas_proto::Rgb8::new(0, 0, 0),
        ],
        "the fan reads exactly as it did before"
    );
    // The strip reads the flame's column, and is lit.
    let strip = &all[0..8];
    let level: f64 = strip
        .iter()
        .map(|c| (f64::from(c.r) + f64::from(c.g) + f64::from(c.b)) / 3.0)
        .sum::<f64>()
        / strip.len() as f64;
    println!("#407 the kept flame answers {read:?}: the strip shows {level:.1}");
    assert!(level > 5.0, "the strip shows the flame: the level is {level:.1}");
}

/// An effect that panics when it is asked how a strip reads it.
struct PanicsOnStripRead {
    /// How many times the stack called the effect.
    updates: Arc<AtomicUsize>,
}

impl Effect for PanicsOnStripRead {
    fn schema(&self) -> PropertySchema {
        PropertySchema {
            id: "panics".into(),
            name: "Panics".into(),
            description: String::new(),
            needs: InputNeeds::default(),
            properties: Vec::new(),
            presets: Vec::new(),
            thumbnail: None,
        }
    }

    fn init(&mut self, _props: &Props) {}

    fn update(&mut self, _dt: f32, canvas: &mut Canvas, _inputs: &Inputs) {
        self.updates.fetch_add(1, Ordering::SeqCst);
        canvas.set(0, 0, [1.0, 1.0, 1.0]);
    }

    fn strip_read(&self) -> StripRead {
        panic!("this effect cannot say how a strip reads it");
    }
}

/// #407: a layer whose `strip_read` panics is faulted the way the engine faults an effect that
/// panics there: it is installed as failed, its picture is black, and it is not called again.
/// The rest of the stack runs.
#[test]
fn a_layer_whose_strip_read_panics_is_faulted_and_the_stack_runs_the_rest() {
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 8)])];
    let updates = Arc::new(AtomicUsize::new(0));
    let leaves: LeafBuilder = Arc::new({
        let updates = updates.clone();
        move |id: &str| match id {
            "panics" => Ok(Box::new(PanicsOnStripRead { updates: updates.clone() }) as Box<dyn Effect>),
            "fire" => Ok(Box::new(canvas_effects::fire::Fire::with_seed(372)) as Box<dyn Effect>),
            other => Err(format!("no effect with the id {other}")),
        }
    });
    // The panicking layer is under the flame, so the flame's picture is what the strip shows.
    let mixed = stack("stack:Two", vec![layer("l1", "panics"), layer("l2", "fire")]);
    let mut effect = stack_effect!(&mixed, leaves, live_for(&mixed), areas_for(&devices));
    let mut props = Props::new();
    props.insert("l2.intensity".to_string(), canvas_proto::PropValue::Number(100.0));
    effect.init(&props);
    // The layer is installed as failed, with the text of the panic.
    let (state, _) = effect.layer_status("l1").expect("the layer reports its state");
    assert_eq!(state, StackLayerState::Faulted, "the layer that panicked is faulted");
    // And it is not called again.
    let mut canvas = group_canvas();
    for _ in 0..30 {
        effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    }
    assert_eq!(
        updates.load(Ordering::SeqCst),
        0,
        "the faulted layer is not called again"
    );
    // The rest of the stack runs: the flame is on the strip.
    let read = effect.strip_read();
    let level = strip_level(&devices, &canvas, read);
    println!("#407 the faulted layer answers {read:?}: the strip shows {level:.1}");
    assert!(level > 5.0, "the flame layer still runs: the level is {level:.1}");

    // A stack of only that layer shows a black picture.
    let only = stack("stack:Only", vec![layer("l1", "panics")]);
    let leaves: LeafBuilder = Arc::new({
        let updates = updates.clone();
        move |id: &str| match id {
            "panics" => Ok(Box::new(PanicsOnStripRead { updates: updates.clone() }) as Box<dyn Effect>),
            other => Err(format!("no effect with the id {other}")),
        }
    });
    let mut only_effect = stack_effect!(&only, leaves, live_for(&only), areas_for(&devices));
    only_effect.init(&Props::new());
    let mut only_canvas = group_canvas();
    for _ in 0..10 {
        only_effect.update(1.0 / 30.0, &mut only_canvas, &Inputs::default());
    }
    assert!(
        only_canvas.pixels.iter().all(|pixel| *pixel == [0.0, 0.0, 0.0]),
        "the faulted layer's picture is black"
    );
}

// ================================================================ #427: a mixed stack reads each layer its own way

/// The colours a group's lights get through the engine's per-LED path (#427): ask the effect for
/// each light as the engine does after `update`, and sample the canvas for a light it declines
/// (a fan or a keyboard). This is the end-to-end path the daemon and core changes make.
fn led_path_colours(
    effect: &mut StackEffect,
    plan: &canvas_core::arrangement::GroupPlan,
    lights: &[canvas_proto::scene::Light],
    canvas: &Canvas,
) -> Vec<canvas_proto::Rgb8> {
    let scale = canvas_core::SCENE_RENDER_SCALE;
    let mut out = Vec::new();
    for (samples, light) in plan.lights.iter().zip(lights.iter()) {
        let scaled: Vec<canvas_core::geometry::LedSample> = samples
            .leds
            .iter()
            .map(|sample| canvas_core::geometry::LedSample {
                center_x: sample.center_x * scale,
                center_y: sample.center_y * scale,
                bounds: sample.bounds.map(|v| v * scale),
                sampled: sample.sampled,
            })
            .collect();
        let mut colours = Vec::new();
        let answered = effect.led_colours(
            LightLeds { id: &light.id, arrangement: light.arrangement, leds: &scaled },
            &mut colours,
        );
        if !answered {
            canvas_core::sampling::sample_leds(
                &canvas.pixels,
                canvas.width,
                canvas.height,
                &scaled,
                canvas_core::SCENE_SAMPLING,
                &mut colours,
            );
        }
        out.extend(colours);
    }
    out
}

/// The mean level of a strip's colours, 0..255.
fn level_of(colours: &[canvas_proto::Rgb8]) -> f64 {
    if colours.is_empty() {
        return 0.0;
    }
    colours
        .iter()
        .map(|c| (f64::from(c.r) + f64::from(c.g) + f64::from(c.b)) / 3.0)
        .sum::<f64>()
        / colours.len() as f64
}

/// #427: Fire over Rain at 100 % / Normal lights the strip, and reads it differently from the
/// old single-cell read of the same picture. That read was dark (level 0.0); reading the Fire
/// layer as a column and the Rain layer as a cell, then blending, is lit.
#[test]
fn fire_over_rain_lights_the_strip_and_differs_from_the_old_cell_read() {
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 8)])];
    // Rain at the bottom, Fire on top: the old mid-height cell was the cold gap above the flame.
    let mixed = stack("stack:Two", vec![layer("l1", "rain"), layer("l2", "fire")]);
    let mut effect = stack_effect!(&mixed, real_leaves(), live_for(&mixed), areas_for(&devices));
    let mut props = rain_props("l1");
    props.insert("l2.intensity".to_string(), canvas_proto::PropValue::Number(100.0));
    effect.init(&props);
    let (lights, plan) = stack::zone_group(&devices);
    let mut canvas = group_canvas();
    for _ in 0..120 {
        effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    }
    let per_led = led_path_colours(&mut effect, &plan, &lights, &canvas);
    let old_cell = strip_colours(&devices, &canvas, StripRead::Cell);
    let level = level_of(&per_led);
    let old_level = level_of(&old_cell);
    let worst = per_led
        .iter()
        .zip(old_cell.iter())
        .map(|(a, b)| {
            [i32::from(a.r) - i32::from(b.r), i32::from(a.g) - i32::from(b.g), i32::from(a.b) - i32::from(b.b)]
                .into_iter()
                .map(i32::abs)
                .max()
                .unwrap_or(0)
        })
        .max()
        .unwrap_or(0);
    println!(
        "#427 fire over rain: per-LED level {level:.1}, old cell level {old_level:.1}, worst LED delta {worst}"
    );
    assert!(level > 15.0, "the strip is lit through the per-LED path: {level:.1}");
    assert!(worst > 10, "the per-LED read differs from the old single-cell read: {worst}");
}

/// #427: the other order — Rain on top of Fire — still keeps the rain's motion above #372's bar
/// of 30/255 on every LED, now through the per-LED path.
#[test]
fn rain_over_fire_keeps_the_rains_motion_through_the_per_led_path() {
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 8)])];
    let mixed = stack("stack:Two", vec![layer("l1", "fire"), layer("l2", "rain")]);
    let mut effect = stack_effect!(&mixed, real_leaves(), live_for(&mixed), areas_for(&devices));
    let mut props = rain_props("l2");
    props.insert("l1.intensity".to_string(), canvas_proto::PropValue::Number(100.0));
    effect.init(&props);
    let (lights, plan) = stack::zone_group(&devices);
    let mut canvas = group_canvas();
    let mut trace = StripTrace::default();
    for frame in 0..240 {
        effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
        if frame >= 120 {
            trace.push(&led_path_colours(&mut effect, &plan, &lights, &canvas));
        }
    }
    let ranges = trace.ranges();
    println!("#427 rain over fire per-LED: ranges {ranges:?}, level {:.1}", trace.level());
    for (led, range) in ranges.iter().enumerate() {
        assert!(*range >= 30, "LED {led} moved only {range}/255: {ranges:?}, the bar is 30");
    }
}

/// #427: a fan in the same group as a mixed stack keeps exactly the colours it got before — the
/// stack declines it, so the engine samples its cell from the unchanged canvas, byte for byte.
#[test]
fn a_fan_in_a_mixed_group_keeps_its_exact_colours() {
    let (_, lights, plan) = strip_and_fan();
    let areas = strip_and_fan_areas(&lights, &plan);
    let mixed = stack("stack:Two", vec![layer("l1", "fire"), layer("l2", "rain")]);
    let mut effect = stack_effect!(&mixed, real_leaves(), live_for(&mixed), areas);
    let mut props = rain_props("l2");
    props.insert("l1.intensity".to_string(), canvas_proto::PropValue::Number(100.0));
    effect.init(&props);
    let mut canvas = group_canvas();
    for _ in 0..120 {
        effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    }
    // The fan's light is not a strip: the stack answers false for it.
    let fan = &lights[1];
    let scaled: Vec<canvas_core::geometry::LedSample> = plan.lights[1]
        .leds
        .iter()
        .map(|s| canvas_core::geometry::LedSample {
            center_x: s.center_x * canvas_core::SCENE_RENDER_SCALE,
            center_y: s.center_y * canvas_core::SCENE_RENDER_SCALE,
            bounds: s.bounds.map(|v| v * canvas_core::SCENE_RENDER_SCALE),
            sampled: s.sampled,
        })
        .collect();
    let mut fan_out = Vec::new();
    let answered = effect.led_colours(
        LightLeds { id: &fan.id, arrangement: fan.arrangement, leds: &scaled },
        &mut fan_out,
    );
    assert!(!answered, "a fan is not a strip: the stack leaves its colours to the canvas");
    let per_led = led_path_colours(&mut effect, &plan, &lights, &canvas);
    let main = plan_colours(&plan, &lights, &canvas, StripRead::Cell);
    assert_eq!(&per_led[8..16], &main[8..16], "the fan is byte-equal to the main path");
}

/// #427: the per-LED read never touches the group's picture — the stage canvas is byte-identical
/// before and after it (Luke's decision 2).
#[test]
fn a_per_led_read_leaves_the_group_canvas_byte_identical() {
    let devices = vec![device("d", "d", vec![zone(0, "z", ZoneKind::Linear, 8)])];
    let mixed = stack("stack:Two", vec![layer("l1", "rain"), layer("l2", "fire")]);
    let mut effect = stack_effect!(&mixed, real_leaves(), live_for(&mixed), areas_for(&devices));
    let mut props = rain_props("l1");
    props.insert("l2.intensity".to_string(), canvas_proto::PropValue::Number(100.0));
    effect.init(&props);
    let (lights, plan) = stack::zone_group(&devices);
    let mut canvas = group_canvas();
    for _ in 0..120 {
        effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    }
    let before = canvas.pixels.clone();
    assert!(before.iter().any(|p| *p != [0.0, 0.0, 0.0]), "the canvas holds the stack's picture");
    let _ = led_path_colours(&mut effect, &plan, &lights, &canvas);
    assert_eq!(canvas.pixels, before, "the per-LED read must not patch the picture");
}

// ============================================================ #427 review fix: per-layer reads use
// the compositor's own painting path

/// A fake effect that paints one flat colour and answers a chosen strip read. A flat picture reads
/// the same as a cell and as a column, so a mixed stack of two of them must light the strip exactly
/// as the stage picture does, for every blend mode.
struct Flat {
    colour: [f32; 3],
    read: StripRead,
}

impl Effect for Flat {
    fn schema(&self) -> PropertySchema {
        PropertySchema {
            id: "flat".into(),
            name: "Flat".into(),
            description: String::new(),
            needs: InputNeeds::default(),
            properties: Vec::new(),
            presets: Vec::new(),
            thumbnail: None,
        }
    }
    fn init(&mut self, _props: &Props) {}
    fn update(&mut self, _dt: f32, canvas: &mut Canvas, _inputs: &Inputs) {
        canvas.fill(self.colour);
    }
    fn strip_read(&self) -> StripRead {
        self.read
    }
}

/// A leaf builder whose `id` names a flat colour and its strip read: `column` and `cell`.
fn flat_leaves(column: [f32; 3], cell: [f32; 3]) -> LeafBuilder {
    Arc::new(move |id: &str| {
        let (colour, read) = if id == "column" { (column, StripRead::Column) } else { (cell, StripRead::Cell) };
        Ok(Box::new(Flat { colour, read }) as Box<dyn Effect>)
    })
}

/// Two devices so a layer kept to the second one cannot reach the first one's strip.
fn two_devices() -> Vec<DeviceInfo> {
    vec![
        device("d", "d", vec![zone(0, "strip", ZoneKind::Linear, 8)]),
        device("e", "e", vec![zone(0, "strip", ZoneKind::Linear, 8)]),
    ]
}

/// The biggest absolute channel difference between two sets of LED colours.
fn worst_delta(a: &[canvas_proto::Rgb8], b: &[canvas_proto::Rgb8]) -> i32 {
    a.iter()
        .zip(b.iter())
        .map(|(x, y)| {
            [i32::from(x.r) - i32::from(y.r), i32::from(x.g) - i32::from(y.g), i32::from(x.b) - i32::from(y.b)]
                .into_iter()
                .map(i32::abs)
                .max()
                .unwrap_or(0)
        })
        .max()
        .unwrap_or(0)
}

/// #427 review: a column layer kept to a Device or a Zone area lights its strip LEDs. Before the
/// fix the per-LED area check rounded the LED centre to a pixel the area mask does not cover, so
/// the layer was dropped and every LED read R 0 while the picture read R 5-250.
#[test]
fn review_427_a_column_layer_on_a_device_or_a_zone_area_lights_its_strip_leds() {
    let devices = two_devices();
    for area in [
        LayerArea::Device { device: DeviceId("d".into()) },
        LayerArea::Zone { device: DeviceId("d".into()), zone: 0 },
    ] {
        // Fire (column) on d, Rain (cell) on e: the strip of d sees only the flame, and the stack
        // is mixed so the engine takes the per-LED path.
        let mixed = stack(
            "stack:Mixed",
            vec![
                with_area(layer("l1", "fire"), area.clone()),
                with_area(layer("l2", "rain"), LayerArea::Device { device: DeviceId("e".into()) }),
            ],
        );
        let mut effect = stack_effect!(&mixed, real_leaves(), live_for(&mixed), areas_for(&devices));
        effect.init(&fire_props());
        let (lights, plan) = stack::zone_group(&devices);
        let mut canvas = group_canvas();
        for _ in 0..120 {
            effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
        }
        let got = led_path_colours(&mut effect, &plan, &lights, &canvas);
        let got = &got[..8];

        // Reference: the same Fire layer alone on the same area is a single-read stack, so the
        // picture is mapped over the columns and the stage's column read is the ground truth.
        let single = stack("stack:Single", vec![with_area(layer("l1", "fire"), area.clone())]);
        let mut reference = stack_effect!(&single, real_leaves(), live_for(&single), areas_for(&devices));
        reference.init(&fire_props());
        let mut ref_canvas = group_canvas();
        for _ in 0..120 {
            reference.update(1.0 / 30.0, &mut ref_canvas, &Inputs::default());
        }
        let want = strip_colours(&devices, &ref_canvas, StripRead::Column);
        let want = &want[..8];

        let level = level_of(got);
        let worst = worst_delta(got, want);
        println!(
            "#427 review {area:?}: per-LED level {level:.1}, picture level {:.1}, worst delta {worst}",
            level_of(want)
        );
        assert!(level > 15.0, "{area:?}: the strip is lit: {level:.1}");
        assert!(worst <= 3, "{area:?}: the per-LED read matches the picture's column read: {worst}");
    }
}

/// #427 review: a Rect-area layer lights only the LEDs inside the rectangle, and reads the same
/// picture as the stage. Before the fix a Rect area had no per-LED mask, so the layer painted every
/// LED and its picture was not mapped into the rectangle box.
#[test]
fn review_427_a_rect_area_layer_lights_only_the_leds_inside_it_and_matches_the_stage() {
    let devices = two_devices();
    let (_lights, plan) = stack::zone_group(&devices);
    let xs: Vec<f32> = plan.lights[0].leds.iter().map(|led| led.center_x).collect();
    let min_x = xs.iter().cloned().fold(f32::INFINITY, f32::min);
    let max_x = xs.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
    let cut = (min_x + max_x) / 2.0;
    assert!(min_x < cut && cut < max_x, "the strip spans the cut: {min_x} .. {max_x}");
    // A flat column layer kept to device e makes the stack mixed without reaching d's strip. The
    // flat cell layer covers only the left half of d's strip, so only those LEDs may light.
    let mixed = stack(
        "stack:Rect",
        vec![
            with_area(layer("column", "column"), LayerArea::Device { device: DeviceId("e".into()) }),
            with_area(
                layer("cell", "cell"),
                LayerArea::Rect { x: 0.0, y: 0.0, width: cut, height: 200.0 },
            ),
        ],
    );
    let mut effect = stack_effect!(
        &mixed,
        flat_leaves([0.2, 0.4, 0.6], [0.8, 0.3, 0.1]),
        live_for(&mixed),
        areas_for(&devices)
    );
    effect.init(&Props::new());
    let (lights, plan) = stack::zone_group(&devices);
    let mut canvas = group_canvas();
    for _ in 0..3 {
        effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    }
    let all = led_path_colours(&mut effect, &plan, &lights, &canvas);
    let got = &all[..8];
    let picture = strip_colours(&devices, &canvas, StripRead::Cell);
    let want = &picture[..8];
    let worst = worst_delta(got, want);
    let level = level_of(got);
    println!("#427 review rect: per-LED level {level:.1}, stage level {:.1}, worst delta {worst}", level_of(want));
    assert_eq!(worst, 0, "the per-LED read is the stage's cell read: {worst}");
    assert!(xs.iter().any(|x| *x < cut - 2.0), "some LEDs are inside the rect");
    assert!(xs.iter().any(|x| *x > cut + 2.0), "some LEDs are outside the rect");
    for (x, colour) in xs.iter().zip(got.iter()) {
        if *x < cut - 2.0 {
            assert!(level_of(std::slice::from_ref(colour)) > 20.0, "an LED inside the rect is lit: {colour:?}");
        } else if *x > cut + 2.0 {
            assert_eq!(*colour, canvas_proto::Rgb8::BLACK, "an LED outside the rect is dark: {colour:?}");
        }
    }
}

/// #427 review: a column layer whose mask effect paints black does not light the strip. Before the
/// fix the layer's mask effect was ignored on the per-LED path, so the layer shone at full strength.
#[test]
fn review_427_a_column_layer_masked_fully_black_does_not_light_the_strip() {
    let devices = two_devices();
    let mut fire = layer("l1", "fire");
    fire.mask = Some(a_mask("mask-black"));
    let mixed = stack(
        "stack:Masked",
        vec![fire, with_area(layer("l2", "rain"), LayerArea::Device { device: DeviceId("e".into()) })],
    );
    let updates = Arc::new(AtomicU64::new(0));
    let leaves: LeafBuilder = Arc::new(move |id: &str| {
        let effect: Box<dyn Effect> = match id {
            "fire" => Box::new(canvas_effects::fire::Fire::with_seed(372)),
            "rain" => Box::new(canvas_effects::rain::Rain::with_seed(372)),
            "mask-black" => Box::new(ColourEffect { colour: [0.0; 3], updates: Arc::clone(&updates), panics: false }),
            other => return Err(format!("no effect with the id {other}")),
        };
        Ok(effect)
    });
    let mut effect = stack_effect!(&mixed, leaves, live_for(&mixed), areas_for(&devices));
    effect.init(&fire_props());
    let (lights, plan) = stack::zone_group(&devices);
    let mut canvas = group_canvas();
    for _ in 0..120 {
        effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    }
    let all = led_path_colours(&mut effect, &plan, &lights, &canvas);
    let level = level_of(&all[..8]);
    println!("#427 review black mask: the strip level is {level:.1}");
    assert!(level < 1.0, "a fully masked column layer does not light the strip: {level:.1}");
}

/// #427 review: a whole-canvas Fire over Rain at full opacity reads exactly like Fire alone. A
/// later layer at Normal 100 % replaces what is under it, so the mixed per-LED path must land on
/// the same level the single Fire picture's column read gives.
#[test]
fn review_427_whole_canvas_fire_over_rain_reads_like_fire_alone() {
    let devices = two_devices();
    let mixed = stack("stack:Two", vec![layer("l1", "rain"), layer("l2", "fire")]);
    let mut props = rain_props("l1");
    props.insert("l2.intensity".to_string(), canvas_proto::PropValue::Number(100.0));
    let mut effect = stack_effect!(&mixed, real_leaves(), live_for(&mixed), areas_for(&devices));
    effect.init(&props);
    let (lights, plan) = stack::zone_group(&devices);
    let mut canvas = group_canvas();
    for _ in 0..120 {
        effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    }
    let mixed_level = level_of(&led_path_colours(&mut effect, &plan, &lights, &canvas));

    let single = stack("stack:Fire", vec![layer("l1", "fire")]);
    let mut reference = stack_effect!(&single, real_leaves(), live_for(&single), areas_for(&devices));
    reference.init(&fire_props());
    let mut ref_canvas = group_canvas();
    for _ in 0..120 {
        reference.update(1.0 / 30.0, &mut ref_canvas, &Inputs::default());
    }
    let alone_level = level_of(&strip_colours(&devices, &ref_canvas, StripRead::Column));
    println!("#427 review whole canvas: fire over rain {mixed_level:.1}, fire alone {alone_level:.1}");
    assert!(
        (mixed_level - alone_level).abs() <= 2.0,
        "full-opacity Fire over Rain reads like Fire alone: {mixed_level:.1} vs {alone_level:.1}"
    );
}

/// #427 review: for whole-canvas layers every blend mode's per-LED read matches the stage picture's
/// cell read with delta 0. Flat layers read identically as cells and columns, so this isolates the
/// blend arithmetic from the read shape.
#[test]
fn review_427_whole_canvas_blend_modes_match_the_picture_cell_read() {
    let devices = two_devices();
    for mode in [BlendMode::Normal, BlendMode::Add, BlendMode::Multiply, BlendMode::Screen] {
        let mut top = layer("cell", "cell");
        top.blend = mode;
        let mixed = stack("stack:Blend", vec![layer("column", "column"), top]);
        let mut effect = stack_effect!(
            &mixed,
            flat_leaves(
                [64.0 / 255.0, 128.0 / 255.0, 192.0 / 255.0],
                [192.0 / 255.0, 64.0 / 255.0, 128.0 / 255.0],
            ),
            live_for(&mixed),
            areas_for(&devices)
        );
        effect.init(&Props::new());
        let (lights, plan) = stack::zone_group(&devices);
        let mut canvas = group_canvas();
        for _ in 0..3 {
            effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
        }
        let got = led_path_colours(&mut effect, &plan, &lights, &canvas);
        let picture = strip_colours(&devices, &canvas, StripRead::Cell);
        let worst = worst_delta(&got, &picture);
        println!("#427 review blend {mode:?}: worst delta {worst}");
        assert_eq!(worst, 0, "{mode:?}: the per-LED read matches the picture's cell read: {worst}");
    }
}

// ================================================== #427 fix pass 2: coverage that varies in space

/// A picture that varies in space, used both as a layer and as its own mask. `Vertical` is white
/// in the lower half; `Checker` alternates every pixel. A read of the composed picture then
/// averages a source that is half white, which averaging source and coverage separately used to
/// read as a quarter (#427 fix pass 2).
#[derive(Clone, Copy)]
enum Pattern {
    Vertical,
    Checker,
}

struct PatternEffect {
    pattern: Pattern,
    read: StripRead,
}

impl Effect for PatternEffect {
    fn schema(&self) -> PropertySchema {
        PropertySchema {
            id: "pattern".into(),
            name: "Pattern".into(),
            description: String::new(),
            needs: InputNeeds::default(),
            properties: Vec::new(),
            presets: Vec::new(),
            thumbnail: None,
        }
    }
    fn init(&mut self, _props: &Props) {}
    fn update(&mut self, _dt: f32, canvas: &mut Canvas, _inputs: &Inputs) {
        for y in 0..canvas.height {
            for x in 0..canvas.width {
                let on = match self.pattern {
                    Pattern::Vertical => y >= canvas.height / 2,
                    Pattern::Checker => (x + y) % 2 == 0,
                };
                canvas.set(x, y, if on { [1.0; 3] } else { [0.0; 3] });
            }
        }
    }
    fn strip_read(&self) -> StripRead {
        self.read
    }
}

/// The patterned pictures, plus flat cell/column layers on another device that only make a stack
/// mixed (they never reach device d's strip).
fn pattern_leaves() -> LeafBuilder {
    Arc::new(|id: &str| {
        let effect: Box<dyn Effect> = match id {
            "pattern-v" => Box::new(PatternEffect { pattern: Pattern::Vertical, read: StripRead::Column }),
            "pattern-c" => Box::new(PatternEffect { pattern: Pattern::Checker, read: StripRead::Cell }),
            "cell" => Box::new(Flat { colour: [0.0; 3], read: StripRead::Cell }),
            "column" => Box::new(Flat { colour: [0.0; 3], read: StripRead::Column }),
            other => return Err(format!("no effect with the id {other}")),
        };
        Ok(effect)
    })
}

/// #427 fix pass 2: a column layer whose mask covers only the lower half of the canvas, over a
/// source that is white in the lower half, lights the strip with the stage's column read: the
/// mean of source*coverage (128), not (mean source)*(mean coverage) (64). The reference is the
/// same layer alone, whose single read makes the stage paint and read it as a column.
#[test]
fn review_427_a_partly_covering_mask_matches_the_stages_column_read() {
    let devices = two_devices();
    let mut patterned = layer("pattern-v", "pattern-v");
    patterned.mask = Some(a_mask("pattern-v"));
    let mixed = stack(
        "stack:Mixed",
        vec![
            patterned.clone(),
            with_area(layer("cell", "cell"), LayerArea::Device { device: DeviceId("e".into()) }),
        ],
    );
    let mut effect = stack_effect!(&mixed, pattern_leaves(), live_for(&mixed), areas_for(&devices));
    effect.init(&Props::new());
    let (lights, plan) = stack::zone_group(&devices);
    let mut canvas = group_canvas();
    for _ in 0..3 {
        effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    }
    let all = led_path_colours(&mut effect, &plan, &lights, &canvas);
    let got = &all[..8];

    let single = stack("stack:Single", vec![patterned]);
    let mut reference = stack_effect!(&single, pattern_leaves(), live_for(&single), areas_for(&devices));
    reference.init(&Props::new());
    let mut ref_canvas = group_canvas();
    for _ in 0..3 {
        reference.update(1.0 / 30.0, &mut ref_canvas, &Inputs::default());
    }
    let want = &strip_colours(&devices, &ref_canvas, StripRead::Column)[..8];

    let level = level_of(got);
    let worst = worst_delta(got, want);
    println!(
        "#427 fix pass 2 partial mask: per-LED level {level:.1}, stage column level {:.1}, worst delta {worst}",
        level_of(want)
    );
    assert!(
        (level - 128.0).abs() <= 6.0,
        "the strip reads the mean of source*coverage, not source times coverage: {level:.1}"
    );
    assert!(worst <= 6, "the per-LED read matches the stage's column read: {worst}");
}

/// #427 fix pass 2: a cell layer whose mask alternates every pixel inside one LED's cell still
/// matches the stage's cell read. Both the picture and its mask are the same checkerboard, so the
/// stage averages source*coverage (half white) inside the cell instead of averaging them apart
/// (a quarter). A flat column layer on another device makes the stack mixed.
#[test]
fn review_427_a_mask_varying_inside_a_cell_matches_the_stages_cell_read() {
    let devices = two_devices();
    let mut patterned = layer("pattern-c", "pattern-c");
    patterned.mask = Some(a_mask("pattern-c"));
    let mixed = stack(
        "stack:Mixed",
        vec![
            patterned.clone(),
            with_area(layer("column", "column"), LayerArea::Device { device: DeviceId("e".into()) }),
        ],
    );
    let mut effect = stack_effect!(&mixed, pattern_leaves(), live_for(&mixed), areas_for(&devices));
    effect.init(&Props::new());
    let (lights, plan) = stack::zone_group(&devices);
    let mut canvas = group_canvas();
    for _ in 0..3 {
        effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    }
    let all = led_path_colours(&mut effect, &plan, &lights, &canvas);
    let got = &all[..8];

    let single = stack("stack:Single", vec![patterned]);
    let mut reference = stack_effect!(&single, pattern_leaves(), live_for(&single), areas_for(&devices));
    reference.init(&Props::new());
    let mut ref_canvas = group_canvas();
    for _ in 0..3 {
        reference.update(1.0 / 30.0, &mut ref_canvas, &Inputs::default());
    }
    let want = &strip_colours(&devices, &ref_canvas, StripRead::Cell)[..8];

    let level = level_of(got);
    let worst = worst_delta(got, want);
    println!(
        "#427 fix pass 2 cell mask: per-LED level {level:.1}, stage cell level {:.1}, worst delta {worst}",
        level_of(want)
    );
    assert!(
        (level - 128.0).abs() <= 6.0,
        "a mask varying inside the cell still reads the mean of source*coverage: {level:.1}"
    );
    assert_eq!(worst, 0, "the per-LED read matches the stage's cell read: {worst}");
}

/// A column layer whose update overruns: it keeps its green picture and is faulted after four
/// trials, the way a slow HTML layer is (the clock is moved by hand, so no test waits).
struct SlowColumn {
    clock: ManualClock,
    updates: Arc<AtomicU64>,
}

impl Effect for SlowColumn {
    fn schema(&self) -> PropertySchema {
        PropertySchema {
            id: "slow-column".into(),
            name: "Slow column".into(),
            description: String::new(),
            needs: InputNeeds::default(),
            properties: Vec::new(),
            presets: Vec::new(),
            thumbnail: None,
        }
    }
    fn init(&mut self, _props: &Props) {}
    fn update(&mut self, _dt: f32, canvas: &mut Canvas, _inputs: &Inputs) {
        self.clock.advance_ms(20);
        canvas.fill([0.0, 1.0, 0.0]);
        self.updates.fetch_add(1, Ordering::SeqCst);
    }
    fn strip_read(&self) -> StripRead {
        StripRead::Column
    }
}

/// Four overrunning trials fault the layer; the clock is moved between holds.
fn fault_four_trials(effect: &mut StackEffect, canvas: &mut Canvas, clock: &ManualClock) {
    step(effect, canvas);
    clock.advance_ms(251);
    step(effect, canvas);
    clock.advance_ms(501);
    step(effect, canvas);
    clock.advance_ms(1001);
    step(effect, canvas);
}

/// #427 fix pass 2: the per-LED read skips nothing the stage still draws. `composite_layer`
/// paints a faulted layer's last picture (only its update is skipped), so the strip must show it
/// too. Before the fix the faulted layer was dropped from the per-LED read and device d's strip
/// went black while the stage still showed green.
#[test]
fn review_427_a_faulted_layer_keeps_lighting_the_strip_like_the_stage() {
    let devices = two_devices();
    let clock = ManualClock::new();
    let leaves = slow_column_leaves(&clock);
    let mixed = stack(
        "stack:Mixed",
        vec![
            layer("l1", "html:slow"),
            with_area(layer("l2", "cell"), LayerArea::Device { device: DeviceId("e".into()) }),
        ],
    );
    let mut effect = stack_effect!(&mixed, leaves, live_for(&mixed), areas_for(&devices))
        .with_clock(clock.clock())
        .with_fps(Arc::new(std::sync::atomic::AtomicU32::new(30)));
    effect.init(&Props::new());
    let mut canvas = group_canvas();
    fault_four_trials(&mut effect, &mut canvas, &clock);
    assert_eq!(
        effect.layer_status("l1").map(|(state, _)| state),
        Some(StackLayerState::Faulted),
        "the slow layer faulted"
    );
    step(&mut effect, &mut canvas);
    let (lights, plan) = stack::zone_group(&devices);
    let got = led_path_colours(&mut effect, &plan, &lights, &canvas);
    let got = &got[..8];

    // The same layer alone is a single-read stack, so its stage column read is the ground truth
    // for what a faulted column layer still shows.
    let ref_clock = ManualClock::new();
    let single = stack("stack:Single", vec![layer("l1", "html:slow")]);
    let mut reference = stack_effect!(
        &single,
        slow_column_leaves(&ref_clock),
        live_for(&single),
        areas_for(&devices)
    )
    .with_clock(ref_clock.clock())
    .with_fps(Arc::new(std::sync::atomic::AtomicU32::new(30)));
    reference.init(&Props::new());
    let mut ref_canvas = group_canvas();
    fault_four_trials(&mut reference, &mut ref_canvas, &ref_clock);
    assert_eq!(
        reference.layer_status("l1").map(|(state, _)| state),
        Some(StackLayerState::Faulted),
        "the reference layer faulted too"
    );
    let want = &strip_colours(&devices, &ref_canvas, StripRead::Column)[..8];

    let level = level_of(got);
    let worst = worst_delta(got, want);
    println!(
        "#427 fix pass 2 faulted layer: per-LED level {level:.1}, stage column level {:.1}, worst delta {worst}",
        level_of(want)
    );
    assert!((level - 85.0).abs() <= 3.0, "a faulted layer keeps its green picture on the strip: {level:.1}");
    assert_eq!(worst, 0, "a faulted layer's per-LED read matches the stage: {worst}");
}

/// A leaf builder for the faulted-layer test: the slow column layer plus a flat cell layer on
/// another device that makes the stack mixed without reaching device d's strip.
fn slow_column_leaves(clock: &ManualClock) -> LeafBuilder {
    let clock = clock.clone();
    Arc::new(move |id: &str| {
        let effect: Box<dyn Effect> = match id {
            "html:slow" => Box::new(SlowColumn { clock: clock.clone(), updates: Arc::new(AtomicU64::new(0)) }),
            "cell" => Box::new(Flat { colour: [0.0; 3], read: StripRead::Cell }),
            other => return Err(format!("no effect with the id {other}")),
        };
        Ok(effect)
    })
}



// ---------------------------------------------------------------- #473: the save carries a rev

/// A PUT of a stack with the `expected_rev` the two windows read, through the real router.
async fn put_stack_expecting(
    harness: &Harness,
    stack: &Stack,
    expected_rev: Option<u64>,
) -> (StatusCode, serde_json::Value) {
    let body = serde_json::to_string(stack).expect("a stack writes");
    let path = match expected_rev {
        Some(rev) => format!("{}?expected_rev={rev}", stack_path(&stack.id)),
        None => stack_path(&stack.id),
    };
    let response = harness
        .router
        .clone()
        .oneshot(request_with_body("PUT", &path, &body))
        .await
        .expect("the router answers");
    let status = response.status();
    (status, json(response).await)
}

/// Two editor windows read the same stack, then both save. The second is refused with `stale` and
/// the stack it missed, and its own change is never written (#473).
#[tokio::test]
async fn a_stack_save_from_an_older_rev_is_stale_and_carries_the_saved_stack() {
    let harness = build("rev-stale");
    let base = stack("stack:Two windows", vec![layer("l1", "solid")]);
    assert_eq!(put_stack(&harness, &base).await, StatusCode::OK);
    let read = harness.app.stacks.get("stack:Two windows").expect("the stack saved");
    assert_eq!(read.rev, 1, "a first save is rev 1");

    // Both windows read rev 1, then each changes one value.
    let mut window_a = read.clone();
    window_a.layers[0].opacity = 40;
    let mut window_b = read.clone();
    window_b.layers[0].opacity = 90;

    let (status, answer) = put_stack_expecting(&harness, &window_a, Some(1)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["rev"], 1 + 1, "the save lands at rev 2: {answer}");

    let (status, answer) = put_stack_expecting(&harness, &window_b, Some(1)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert_eq!(answer["error"], "stale", "{answer}");
    assert_eq!(answer["current"]["rev"], 2, "the body carries the stack as it is now: {answer}");
    assert_eq!(answer["current"]["layers"][0]["opacity"], 40, "current is the other window's save");

    let stored = harness.app.stacks.get("stack:Two windows").expect("the stack is there");
    assert_eq!(stored.layers[0].opacity, 40, "the stale window's change is not saved");
}

/// The CLI and any client older than #473 send no `expected_rev`: the write still wins, and the
/// rev still goes up.
#[tokio::test]
async fn a_stack_save_without_a_rev_still_wins_and_raises_the_rev() {
    let harness = build("rev-absent");
    let mut once = stack("stack:No rev", vec![layer("l1", "solid")]);
    let (status, first) = put_stack_expecting(&harness, &once, None).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["rev"], 1);
    once.layers[0].opacity = 60;
    let (status, second) = put_stack_expecting(&harness, &once, None).await;
    assert_eq!(status, StatusCode::OK, "a save with no expected_rev is never refused: {second}");
    assert_eq!(second["rev"], 2);
    assert_eq!(second["layers"][0]["opacity"], 60);
}

/// The query string is read by the real router: `?expected_rev=3` on a stack at rev 3 saves, and
/// one the same shape at rev 1 is stale.
#[tokio::test]
async fn the_expected_rev_query_parses_through_the_router() {
    let harness = build("rev-query");
    let mut stack = stack("stack:Parsed", vec![layer("l1", "solid")]);
    // Rev 1, 2, then 3.
    for _ in 0..3 {
        let (status, _) = put_stack_expecting(&harness, &stack, None).await;
        assert_eq!(status, StatusCode::OK);
    }
    let mut at_three = stack.clone();
    at_three.layers[0].opacity = 70;
    let (status, answer) = put_stack_expecting(&harness, &at_three, Some(3)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["rev"], 4, "{answer}");

    stack.layers[0].opacity = 10;
    let (status, answer) = put_stack_expecting(&harness, &stack, Some(1)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert_eq!(answer["error"], "stale");
}

/// A stack read from the file keeps its saved rev, so a daemon restart never forgets it (#473).
#[tokio::test]
async fn a_stack_loaded_from_disk_keeps_its_rev() {
    let home = TempHome::new("rev-reload");
    let saved = Stack { rev: 7, id: "stack:Kept".into(), layers: vec![layer("l1", "solid")] , extra: Default::default() };
    canvas_daemon::stacks::write_file(&home.path, std::slice::from_ref(&saved))
        .expect("stacks.json is written");
    let harness = harness_at(home);
    let loaded = harness.app.stacks.get("stack:Kept").expect("the stack loads");
    assert_eq!(loaded.rev, 7, "a load carries the saved rev, never resets it");
    assert_eq!(loaded, saved);
}

// ---------------------------------------------------------------- the CLI on the real routes

/// An API that replays answers the daemon's own routes gave, and records what the CLI asked.
struct ReplayApi {
    answers: std::collections::BTreeMap<String, serde_json::Value>,
    calls: Mutex<Vec<(String, String, Option<String>)>>,
}

impl ReplayApi {
    fn new() -> Self {
        Self { answers: std::collections::BTreeMap::new(), calls: Mutex::new(Vec::new()) }
    }

    fn answers(mut self, method: &str, path: &str, value: serde_json::Value) -> Self {
        self.answers.insert(format!("{method} {path}"), value);
        self
    }

    fn calls(&self) -> Vec<(String, String, Option<String>)> {
        self.calls.lock().unwrap().clone()
    }
}

impl canvas_daemon::cli::Api for ReplayApi {
    fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<&str>,
    ) -> Result<serde_json::Value, canvas_daemon::cli::CliError> {
        self.calls
            .lock()
            .unwrap()
            .push((method.to_string(), path.to_string(), body.map(str::to_string)));
        self.answers
            .get(&format!("{method} {path}"))
            .cloned()
            .ok_or_else(|| {
                canvas_daemon::cli::CliError::Other(format!("the test has no answer for {method} {path}"))
            })
    }
}

/// The path the CLI asks for: it percent-encodes every byte but an unreserved one, so the `:` of
/// `stack:` is `%3A` where an HTTP client may leave it plain. Axum decodes either to the same id.
fn cli_stack_path(id: &str) -> String {
    let mut out = String::from("/api/v1/stacks/");
    for byte in id.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The CLI's stacks commands against the daemon's real routes: the list and the detail it prints,
/// and a save that reads the rev the route has and writes it back as `expected_rev`.
#[tokio::test]
async fn the_cli_saves_shows_and_lists_a_stack_through_the_real_routes() {
    let harness = build("cli-stacks");
    let mut stack = stack("stack:CLI stack", vec![layer("l1", "solid")]);
    assert_eq!(put_stack(&harness, &stack).await, StatusCode::OK);

    let list = json(harness.router.clone().oneshot(request("GET", routes::STACKS)).await.unwrap()).await;
    let detail = json(
        harness
            .router
            .clone()
            .oneshot(request("GET", &stack_path(&stack.id)))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(detail["stack"]["rev"], 1, "{detail}");

    // A file made from the show answer, with one layer changed: its rev is the one to expect.
    let mut document = detail["stack"].clone();
    document["layers"][0]["opacity"] = serde_json::json!(40);
    let file = harness.home.path.join("cli-stack.json");
    std::fs::write(&file, document.to_string()).unwrap();
    stack.layers[0].opacity = 40;
    assert_eq!(put_stack(&harness, &stack).await, StatusCode::OK);
    let saved = json(
        harness
            .router
            .clone()
            .oneshot(request("GET", &stack_path(&stack.id)))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(saved["stack"]["rev"], 2, "{saved}");

    let api = ReplayApi::new()
        .answers("GET", routes::STACKS, list)
        .answers("GET", &cli_stack_path(&stack.id), detail)
        .answers("PUT", &format!("{}?expected_rev=1", cli_stack_path(&stack.id)), saved["stack"].clone());

    let canvas_daemon::cli::Output::Text(text) = canvas_daemon::cli::stacks_list(&api, false).unwrap()
    else {
        panic!("the list is text")
    };
    assert!(text.contains("CLI stack"), "{text}");
    let canvas_daemon::cli::Output::Text(text) = canvas_daemon::cli::stacks_show(
        &api,
        &canvas_daemon::cli::StackShowArgs { stack: stack.id.clone() },
        false,
    )
    .unwrap() else {
        panic!("the detail is text")
    };
    assert!(text.contains("rev 1"), "{text}");
    let canvas_daemon::cli::Output::Text(text) = canvas_daemon::cli::stacks_save(
        &api,
        &canvas_daemon::cli::StackSaveArgs {
            name: stack.id.clone(),
            from: file.to_string_lossy().into_owned(),
            run: None,
        },
        false,
    )
    .unwrap() else {
        panic!("the save is text")
    };
    assert_eq!(text, "saved stack \"CLI stack\" at rev 2\n");

    let calls = api.calls();
    let puts: Vec<_> = calls.iter().filter(|call| call.0 == "PUT").collect();
    assert_eq!(puts.len(), 1, "{calls:?}");
    assert_eq!(puts[0].1, format!("{}?expected_rev=1", cli_stack_path(&stack.id)));
}
