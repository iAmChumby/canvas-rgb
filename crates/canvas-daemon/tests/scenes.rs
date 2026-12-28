//! The scenes API and the daemon running a scene (Scenes plan, Task 6).
//!
//! A real engine with two fake devices and a recording sink on each: a route that changes what
//! plays is proved by what the sinks are handed, not by what the handler says. No device, no
//! port 9430: the router is driven in-process.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_daemon::state::App;
use canvas_proto::api::{routes, ScenePut, ScenesResponse, Status};
use canvas_proto::device::{DeviceId, DeviceInfo, DeviceKind, ZoneInfo, ZoneKind};
use canvas_proto::props::{PropValue, Props, PropertySchema};
use canvas_proto::scene::{
    Arrangement, Group, GroupMode, Light, LightsFile, Plays, Scene, ScenesFile, LIGHTS_SCHEMA,
    SCENES_SCHEMA,
};
use canvas_proto::traits::{Canvas, Effect, Engine, EngineSettings, FrameSink, Inputs, PreviewSink};
use canvas_proto::Rgb8;
use common::FakeAdapter;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

const A: &str = "fake:a";
const B: &str = "fake:b";
/// The third device: a scene loaded from disk can hold a third HTML group on it.
const C: &str = "fake:c";
const LEDS: u32 = 12;

struct TempHome {
    path: std::path::PathBuf,
}

impl TempHome {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "canvas-rgb-scenes-{}-{:?}",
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

/// The first run has one running token for the process (`first_run::RUNNING`), so two tests
/// that drive `maybe_run` at once would skip one. The tests that drive it take this lock.
static FIRST_RUN_TEST: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// `apply_devices` starts a first run on a task of its own, and the daemon's "a first run is in
/// progress" flag is one per process: a test that is not about the first run keeps its app out of
/// it, or a first run under test is skipped as already running.
fn no_first_run(app: &App) {
    app.first_run_attempted.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// The most frames a [`Rec`] keeps; the oldest go first.
const REC_HISTORY: usize = 4096;

/// A sink that keeps every frame it is given (the newest [`REC_HISTORY`]) and counts them.
#[derive(Default)]
struct Rec {
    frames: Mutex<std::collections::VecDeque<Vec<Rgb8>>>,
    seen: std::sync::atomic::AtomicUsize,
}

impl Rec {
    fn last(&self) -> Option<Vec<Rgb8>> {
        self.frames.lock().unwrap_or_else(|e| e.into_inner()).back().cloned()
    }

    /// How many frames the sink has been handed so far.
    fn seen(&self) -> usize {
        self.seen.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// The frames handed over after the first `since` of them.
    fn since(&self, since: usize) -> Vec<Vec<Rgb8>> {
        let frames = self.frames.lock().unwrap_or_else(|e| e.into_inner());
        let total = self.seen();
        let kept_from = total - frames.len();
        frames.iter().skip(since.saturating_sub(kept_from)).cloned().collect()
    }
}

impl FrameSink for Rec {
    fn submit(&self, colors: Vec<Rgb8>) {
        let mut frames = self.frames.lock().unwrap_or_else(|e| e.into_inner());
        if frames.len() == REC_HISTORY {
            frames.pop_front();
        }
        frames.push_back(colors);
        self.seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// A main-preview sink that keeps the newest picture it was handed.
#[derive(Default)]
struct RecPreview {
    last: Mutex<Option<(u32, u32, Vec<u8>)>>,
}

impl RecPreview {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn first_pixel(&self) -> Option<Rgb8> {
        self.last
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .filter(|(_, _, rgb)| rgb.len() >= 3)
            .map(|(_, _, rgb)| Rgb8::new(rgb[0], rgb[1], rgb[2]))
    }
}

impl PreviewSink for RecPreview {
    fn submit(&self, width: u32, height: u32, rgb: Vec<u8>) {
        *self.last.lock().unwrap_or_else(|e| e.into_inner()) = Some((width, height, rgb));
    }
}

fn device(id: &str) -> DeviceInfo {
    DeviceInfo {
        id: DeviceId(id.into()),
        name: id.into(),
        vendor: "test".into(),
        kind: DeviceKind::Other,
        adapter: "fake".into(),
        adapter_index: 0,
        serial: String::new(),
        location: String::new(),
        zones: vec![ZoneInfo {
            index: 0,
            name: "zone0".into(),
            kind: ZoneKind::Linear,
            led_count: LEDS,
            min_leds: LEDS,
            max_leds: LEDS,
            resizable: false,
        }],
        connected: true,
    }
}

fn light(device: &str) -> Light {
    Light {
        id: format!("{device}#z0"),
        device_id: DeviceId(device.into()),
        zone_index: 0,
        leds: None,
        name: None,
        arrangement: Arrangement::Strip,
        reversed: false,
        kind: None,
        copies: None,
        first_led: None,
        extra: Default::default(),
    }
}

fn color(rgb: (u8, u8, u8)) -> Props {
    let mut props = Props::new();
    props.insert("color".into(), PropValue::Color(Rgb8::new(rgb.0, rgb.1, rgb.2)));
    props
}

fn group(id: &str, members: &[&str], effect: &str, props: Props) -> Group {
    Group {
        id: id.into(),
        name: id.to_uppercase(),
        members: members.iter().map(|m| m.to_string()).collect(),
        plays: Plays::Effect { effect: effect.into(), props },
        mode: GroupMode::FlowAcross,
        brightness: 100,
        sequence: None,
        extra: Default::default(),
    }
}

const RED: (u8, u8, u8) = (200, 0, 0);
const BLUE: (u8, u8, u8) = (0, 0, 200);
const GREEN: (u8, u8, u8) = (0, 200, 0);
/// The colour the activation test gives the effect it activates: nothing else paints it.
const MAGENTA: (u8, u8, u8) = (255, 0, 255);

fn rgb(c: (u8, u8, u8)) -> Rgb8 {
    Rgb8::new(c.0, c.1, c.2)
}

/// Two scenes: `main` (left = A red, right = B blue) is active; `other` plays green on both.
fn scenes_file() -> ScenesFile {
    ScenesFile {
        schema_version: SCENES_SCHEMA,
        active: "main".into(),
        scenes: vec![
            Scene {
                id: "main".into(),
                name: "Main".into(),
                rev: 1,
                groups: vec![
                    group("left", &["fake:a#z0"], "solid", color(RED)),
                    group("right", &["fake:b#z0"], "solid", color(BLUE)),
                ],
                extra: Default::default(),
            },
            Scene {
                id: "other".into(),
                name: "Other".into(),
                rev: 1,
                groups: vec![group("all", &["fake:a#z0", "fake:b#z0"], "solid", color(GREEN))],
                extra: Default::default(),
            },
        ],
        extra: Default::default(),
    }
}

/// The source of the saved user effect the rig's user effects hold.
const MINE: &str = "<html><body>the saved effect</body></html>";
/// The source of the saved user effect that asks for the audio capture.
const AUDIO: &str = "<html><body>the audio effect</body></html>";
/// A source no saved effect has: a draft of it plays on every light.
const UNUSED: &str = "<html><body>an effect nobody saved</body></html>";

/// An effect that paints one colour, whatever it is.
struct Solid {
    colour: Rgb8,
    schema: PropertySchema,
    /// When this is set and armed, the schema panics: the effect is found (its schema was
    /// built when the rig was made) and cannot be built any more.
    panic: Option<Arc<std::sync::atomic::AtomicBool>>,
}

impl Effect for Solid {
    fn schema(&self) -> PropertySchema {
        if let Some(flag) = &self.panic {
            if flag.load(std::sync::atomic::Ordering::SeqCst) {
                panic!("the effect's schema panicked");
            }
        }
        self.schema.clone()
    }

    fn init(&mut self, _props: &Props) {}

    fn update(&mut self, _dt: f32, canvas: &mut Canvas, _inputs: &Inputs) {
        let c = self.colour;
        canvas.fill([c.r as f32 / 255.0, c.g as f32 / 255.0, c.b as f32 / 255.0]);
    }
}

/// The builder the rig's effects and drafts use: a draft paints green, the saved effect it
/// takes over paints red, and an effect whose id says it is an audio one asks for the audio
/// capture.
fn fake_builder() -> canvas_daemon::user_effects::Builder {
    fake_builder_with_panic(None)
}

/// The builder that panics in the schema when the flag is armed: the effect is found (its
/// schema was built when the rig was made) and cannot be built any more.
fn fake_builder_with_panic(
    panic: Option<Arc<std::sync::atomic::AtomicBool>>,
) -> canvas_daemon::user_effects::Builder {
    Arc::new(move |id: &str, _source: &str| {
        let colour = if id.starts_with("draft:") { rgb(GREEN) } else { rgb(RED) };
        let needs = canvas_proto::InputNeeds {
            audio: id.contains("audio"),
            ..Default::default()
        };
        let schema = PropertySchema {
            id: id.to_string(),
            name: id.to_string(),
            description: String::new(),
            needs,
            properties: Vec::new(),
            presets: Vec::new(),
            thumbnail: None,
        };
        Ok(Box::new(Solid { colour, schema, panic: panic.clone() }) as Box<dyn Effect>)
    })
}

/// The scenes the draft tests use: the left group plays the saved user effect, the right one a
/// solid colour.
fn draft_scenes_file() -> ScenesFile {
    ScenesFile {
        schema_version: SCENES_SCHEMA,
        active: "main".into(),
        scenes: vec![
            Scene {
                id: "main".into(),
                name: "Main".into(),
                rev: 1,
                groups: vec![
                    group("left", &["fake:a#z0"], "html:mine", Props::new()),
                    group("right", &["fake:b#z0"], "solid", color(BLUE)),
                ],
                extra: Default::default(),
            },
            Scene {
                id: "other".into(),
                name: "Other".into(),
                rev: 1,
                groups: vec![group("all", &["fake:a#z0", "fake:b#z0"], "solid", color(GREEN))],
                extra: Default::default(),
            },
        ],
        extra: Default::default(),
    }
}

/// The scenes the stack guard test uses: the scene that is not active plays the stack.
fn stack_scenes_file() -> ScenesFile {
    let mut scenes = draft_scenes_file();
    scenes.scenes[1].groups = vec![group("all", &["fake:a#z0"], "stack:Glow", Props::new())];
    scenes
}

struct Rig {
    router: axum::Router,
    app: Arc<App>,
    a: Arc<Rec>,
    b: Arc<Rec>,
    home: TempHome,
}

/// The daemon's state around a real engine and the two devices, with `scenes` active.
///
/// The user effects and the drafts are fakes: a draft paints green and the saved effect it
/// takes over paints red, so a test knows the picture it sees.
async fn rig_with(scenes: ScenesFile) -> Rig {
    rig_in(scenes, &[]).await
}

/// [`rig_with`] with HTML effect files in the daemon's effects folder.
async fn rig_in(scenes: ScenesFile, html: &[(&str, &str)]) -> Rig {
    let rig = rig_unstarted(scenes, html).await;
    // The way start-up applies the saved scenes.
    canvas_daemon::scenes::restore_active(&rig.app).await;
    rig
}

/// The rig before start-up has run: the engine has its device sinks and nothing else.
async fn rig_unstarted(scenes: ScenesFile, html: &[(&str, &str)]) -> Rig {
    rig_unstarted_with(scenes, html, fake_builder()).await
}

/// [`rig_unstarted`] with the builder the rig's effects and drafts use.
async fn rig_unstarted_with(
    scenes: ScenesFile,
    html: &[(&str, &str)],
    builder: canvas_daemon::user_effects::Builder,
) -> Rig {
    let home = TempHome::new();
    let effects = home.path.join("effects");
    std::fs::create_dir_all(&effects).expect("the effects folder is created");
    for (name, source) in html {
        std::fs::write(effects.join(name), source).expect("the effect file is written");
    }
    let mut store = canvas_daemon::storage::Store::at(&home.path);
    store.lights = LightsFile { chains: Vec::new(), schema_version: LIGHTS_SCHEMA, lights: vec![light(A), light(B)], extra: Default::default() };
    store.scenes = scenes;
    rig_of(home, store, builder, &[A, B]).await
}

/// The rig as a start-up finds it: `lights.json` and `scenes.json` written first, then loaded with
/// [`canvas_daemon::storage::Store::load_from`], so the file goes through `repair` as it does on a
/// real start. Three lights, so a scene can hold three groups.
async fn rig_loaded(scenes: &ScenesFile, html: &[(&str, &str)]) -> Rig {
    let home = TempHome::new();
    let effects = home.path.join("effects");
    std::fs::create_dir_all(&effects).expect("the effects folder is created");
    for (name, source) in html {
        std::fs::write(effects.join(name), source).expect("the effect file is written");
    }
    let lights = LightsFile {
        chains: Vec::new(),
        schema_version: LIGHTS_SCHEMA,
        lights: vec![light(A), light(B), light(C)],
        extra: Default::default(),
    };
    std::fs::write(home.path.join("lights.json"), serde_json::to_vec(&lights).unwrap())
        .expect("lights.json is written");
    std::fs::write(home.path.join("scenes.json"), serde_json::to_vec(scenes).unwrap())
        .expect("scenes.json is written");
    let store = canvas_daemon::storage::Store::load_from(&home.path);
    let rig = rig_of(home, store, fake_builder(), &[A, B, C]).await;
    // The way start-up applies the saved scenes.
    canvas_daemon::scenes::restore_active(&rig.app).await;
    rig
}

/// The daemon around `store`, in `home`, with a device sink for each device in `devices`.
async fn rig_of(
    home: TempHome,
    store: canvas_daemon::storage::Store,
    builder: canvas_daemon::user_effects::Builder,
    devices: &[&str],
) -> Rig {
    let effects = home.path.join("effects");
    let engine: Arc<dyn Engine> = canvas_core::spawn(EngineSettings {
        fps: 30,
        power: canvas_proto::api::Power::Running,
        brightness: 100,
        warmth: canvas_proto::consts::WARMTH_OFF,
    });
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        store,
        Arc::clone(&engine),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.0.0-test".to_string(),
        tx,
    );
    app.effects_dir = effects.clone();
    // The saved user effect the draft tests take over: its source is `MINE`, so a draft of
    // that source is that effect.
    app.user_effects = Arc::new(canvas_daemon::user_effects::UserEffects::with_stock(
        builder.clone(),
        &[("mine", MINE), ("audio", AUDIO)],
    ));
    // The drafts are built by the same fake, so a draft's picture is known.
    app.draft = canvas_daemon::draft::Draft::with_builder(Arc::new(|| Duration::ZERO), builder);
    app.user_effects.rescan(&effects);
    let app = Arc::new(app);
    *app.devices.write().await = devices.iter().map(|id| device(id)).collect();
    let (a, b) = (Arc::new(Rec::default()), Arc::new(Rec::default()));
    engine.add_sink(DeviceId(A.into()), a.clone());
    engine.add_sink(DeviceId(B.into()), b.clone());
    for id in devices {
        if *id != A && *id != B {
            engine.add_sink(DeviceId((*id).into()), Arc::new(Rec::default()));
        }
    }
    Rig { router: canvas_daemon::api::router(app.clone()), app, a, b, home }
}

async fn rig() -> Rig {
    rig_with(scenes_file()).await
}

async fn send(
    rig: &Rig,
    method: &str,
    path: &str,
    body: Option<serde_json::Value>,
) -> (StatusCode, serde_json::Value) {
    send_on(&rig.router, method, path, body).await
}

async fn send_on(
    router: &axum::Router,
    method: &str,
    path: &str,
    body: Option<serde_json::Value>,
) -> (StatusCode, serde_json::Value) {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "127.0.0.1:9430")
        .header("authorization", format!("Bearer {TOKEN}"));
    let body = match body {
        Some(value) => {
            builder = builder.header("content-type", "application/json");
            Body::from(value.to_string())
        }
        None => Body::empty(),
    };
    let response = router.clone().oneshot(builder.body(body).unwrap()).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let json = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
    (status, json)
}

fn route(template: &str, pairs: &[(&str, &str)]) -> String {
    pairs.iter().fold(template.to_string(), |path, (key, value)| path.replace(&format!("{{{key}}}"), value))
}

/// Like [`shows`], for a frame that arrived after the first `since` frames of the sink.
async fn shows_after(sink: &Rec, since: usize, want: Rgb8, what: &str) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(20) {
        if sink.since(since).iter().any(|f| f.len() == LEDS as usize && f.iter().all(|c| *c == want)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{what}: no frame after #{since} showed {want:?}");
}

/// Waits (real time) until `check` is true, for at most ten seconds.
async fn wait_until(mut check: impl FnMut() -> bool) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if check() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("the condition did not come true");
}

/// Waits (real time) until `sink`'s newest frame has `leds` LEDs that are all `want`.
async fn shows(sink: &Rec, want: Rgb8, what: &str) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(20) {
        if sink.last().is_some_and(|f| f.len() == LEDS as usize && f.iter().all(|c| *c == want)) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{what}: never showed {want:?}; last frame starts {:?}", sink.last().map(|f| f[..3.min(f.len())].to_vec()));
}

async fn stored(rig: &Rig, id: &str) -> Scene {
    rig.app.store.read().await.scenes.scenes.iter().find(|s| s.id == id).cloned().expect("the scene exists")
}

fn scene_of(json: serde_json::Value) -> Scene {
    serde_json::from_value(json).expect("a Scene")
}

// ---------------------------------------------------------------- reading

#[tokio::test]
async fn list_returns_the_active_scene_and_its_groups() {
    let rig = rig().await;
    let (status, body) = send(&rig, "GET", routes::SCENES, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let list: ScenesResponse = serde_json::from_value(body).unwrap();
    assert_eq!(list.active, "main");
    assert_eq!(list.scenes.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["main", "other"]);
    let ids: Vec<&str> = list.group_states.iter().map(|g| g.id.as_str()).collect();
    assert_eq!(ids, ["left", "right"], "the active scene's groups, in its order");
    assert!(list.group_states.iter().all(|g| g.failed.is_none()), "{:?}", list.group_states);
}

#[tokio::test]
async fn status_names_the_active_scene() {
    let rig = rig().await;
    let (status, body) = send(&rig, "GET", routes::STATUS, None).await;
    assert_eq!(status, StatusCode::OK);
    let status: Status = serde_json::from_value(body).unwrap();
    let scene = status.active_scene.expect("the active scene is named");
    assert_eq!((scene.id.as_str(), scene.name.as_str()), ("main", "Main"));
    assert_eq!(status.active_effects, vec!["solid".to_string()], "one entry per distinct effect");
}

// ---------------------------------------------------------------- the whole-scene write

#[tokio::test]
async fn put_scene_applies_and_bumps_rev() {
    let rig = rig().await;
    shows(&rig.a, rgb(RED), "before").await;
    let mut scene = stored(&rig, "main").await;
    scene.groups[0].plays = Plays::Effect { effect: "solid".into(), props: color(GREEN) };
    let body = serde_json::to_value(ScenePut { scene, expected_rev: 1, dry_run: false }).unwrap();
    let (status, answer) = send(&rig, "PUT", &route(routes::SCENE, &[("id", "main")]), Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(scene_of(answer).rev, 2);
    assert_eq!(stored(&rig, "main").await.rev, 2);
    let on_disk: ScenesFile =
        serde_json::from_slice(&std::fs::read(rig.home.path.join("scenes.json")).unwrap()).unwrap();
    assert_eq!(on_disk.scenes[0].rev, 2, "saved");
    shows(&rig.a, rgb(GREEN), "after").await;
    shows(&rig.b, rgb(BLUE), "the other group is untouched").await;
}

/// #468 phase 4: a group's `sequence` passes the scene checks, is saved to disk, comes back from
/// the list, and `None` is the absence of the field.
#[tokio::test]
async fn a_scene_put_round_trips_a_groups_sequence() {
    use canvas_proto::scene::SequenceShape;
    let rig = rig().await;
    let mut scene = stored(&rig, "main").await;
    assert_eq!(scene.groups[0].sequence, None, "a group starts with none");
    scene.groups[0].sequence = Some(SequenceShape::Ring);
    scene.groups[1].sequence = Some(SequenceShape::Line);
    let body = serde_json::to_value(ScenePut { scene, expected_rev: 1, dry_run: false }).unwrap();
    let (status, answer) = send(&rig, "PUT", &route(routes::SCENE, &[("id", "main")]), Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let saved = scene_of(answer);
    assert_eq!(saved.groups[0].sequence, Some(SequenceShape::Ring));
    assert_eq!(saved.groups[1].sequence, Some(SequenceShape::Line));
    let on_disk: ScenesFile =
        serde_json::from_slice(&std::fs::read(rig.home.path.join("scenes.json")).unwrap()).unwrap();
    assert_eq!(on_disk.scenes[0].groups[0].sequence, Some(SequenceShape::Ring), "saved to disk");
    let (status, list) = send(&rig, "GET", routes::SCENES, None).await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let list: ScenesResponse = serde_json::from_value(list).unwrap();
    assert_eq!(list.scenes[0].groups[0].sequence, Some(SequenceShape::Ring), "read back");
    // Each light again: the field is gone from the file, not written as null.
    let mut scene = stored(&rig, "main").await;
    scene.groups[0].sequence = None;
    let rev = scene.rev;
    let body = serde_json::to_value(ScenePut { scene, expected_rev: rev, dry_run: false }).unwrap();
    let (status, answer) = send(&rig, "PUT", &route(routes::SCENE, &[("id", "main")]), Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let raw = std::fs::read_to_string(rig.home.path.join("scenes.json")).unwrap();
    let file: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert!(file["scenes"][0]["groups"][0].get("sequence").is_none(), "{raw}");
    assert_eq!(file["scenes"][0]["groups"][1]["sequence"], "line");
}

/// Review Focus 4: two editor windows write the same scene.
#[tokio::test]
async fn stale_rev_is_a_conflict() {
    let rig = rig().await;
    let before = rig.app.store.read().await.scenes.clone();
    let mut scene = stored(&rig, "main").await;
    scene.name = "Renamed".into();
    let body = serde_json::to_value(ScenePut { scene, expected_rev: 99, dry_run: false }).unwrap();
    let (status, answer) = send(&rig, "PUT", &route(routes::SCENE, &[("id", "main")]), Some(body)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert_eq!(answer["error"], "conflict");
    let current = scene_of(answer["scene"].clone());
    assert_eq!((current.name.as_str(), current.rev), ("Main", 1), "the body carries the current scene");
    assert_eq!(rig.app.store.read().await.scenes, before, "the store is unchanged");
    assert!(!rig.home.path.join("scenes.json").exists(), "nothing was written");
}

#[tokio::test]
async fn a_light_in_two_groups_is_a_422() {
    let rig = rig().await;
    let before = stored(&rig, "main").await;
    let mut scene = before.clone();
    scene.groups[1].members.push("fake:a#z0".into());
    let body = serde_json::to_value(ScenePut { scene, expected_rev: 1, dry_run: false }).unwrap();
    let (status, answer) = send(&rig, "PUT", &route(routes::SCENE, &[("id", "main")]), Some(body)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert_eq!(answer["error"], "validation");
    assert_eq!(stored(&rig, "main").await, before, "refused: the stored groups are as they were");
    let on_disk = rig.home.path.join("scenes.json");
    assert!(!on_disk.exists(), "refused: nothing was written");
}

/// A scene's HTML runtimes are limited by the daemon (`check_html_limit`), not by the spine's
/// `validate_scene` (#370): two save, and three are refused with the daemon's own sentence.
const HTML_LIMIT_SENTENCE: &str = "A scene runs 2 HTML effects at a time. This one has 3. Move one to another scene.";

/// A third light, so a scene can hold three groups. The rig's engine does not know it: the
/// scene API only needs it in `lights.json`.
async fn add_third_light(rig: &Rig) {
    rig.app.store.write().await.lights.lights.push(light("fake:c"));
}

/// Adds a third group playing `effect` on a third light to the stored scene `id`, after start-up:
/// the limit is two HTML groups, so a test that needs a scene "at the limit" holds two and one
/// more is the change under test.
async fn add_third_group(rig: &Rig, id: &str, effect: &str) {
    add_third_light(rig).await;
    let mut store = rig.app.store.write().await;
    let scene = store.scenes.scenes.iter_mut().find(|s| s.id == id).expect("the scene is there");
    scene.groups.push(group("third", &["fake:c#z0"], effect, Props::new()));
}

#[tokio::test]
async fn two_html_groups_save() {
    let rig = rig().await;
    let mut scene = stored(&rig, "main").await;
    scene.groups[0].plays = Plays::Effect { effect: "html:mine".into(), props: Props::new() };
    scene.groups[1].plays = Plays::Effect { effect: "html:audio".into(), props: Props::new() };
    let body = serde_json::to_value(ScenePut { scene, expected_rev: 1, dry_run: false }).unwrap();
    let (status, answer) = send(&rig, "PUT", &route(routes::SCENE, &[("id", "main")]), Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let saved = stored(&rig, "main").await;
    assert_eq!(saved.rev, 2, "saved");
    assert_eq!(canvas_proto::scene::html_groups(&saved), 2);
}

#[tokio::test]
async fn three_html_groups_are_a_422_with_the_daemons_sentence() {
    let rig = rig().await;
    add_third_light(&rig).await;
    let before = stored(&rig, "main").await;
    let mut scene = before.clone();
    scene.groups[0].plays = Plays::Effect { effect: "html:one".into(), props: Props::new() };
    scene.groups[1].plays = Plays::Effect { effect: "html:two".into(), props: Props::new() };
    scene.groups.push(group("third", &["fake:c#z0"], "html:three", Props::new()));
    let body = serde_json::to_value(ScenePut { scene, expected_rev: 1, dry_run: false }).unwrap();
    let (status, answer) = send(&rig, "PUT", &route(routes::SCENE, &[("id", "main")]), Some(body)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert_eq!(answer["error"], "validation");
    let message = answer["message"].as_str().unwrap_or_default();
    assert!(message.contains(HTML_LIMIT_SENTENCE), "the daemon's sentence: {message}");
    assert!(!message.contains("more than"), "not the spine's text: {message}");
    assert_eq!(stored(&rig, "main").await, before, "refused: the stored groups are as they were");
    assert!(!rig.home.path.join("scenes.json").exists(), "refused: nothing was written");
}

/// `scenes::check_saveable` is the one door every write path goes through (#391): it runs the
/// spine's `validate_scene`, the name check and the HTML limit, and each refusal keeps the
/// sentence it had when the PUT handler called the three separately.
async fn saveable(rig: &Rig, scene: &Scene) -> Result<(), canvas_daemon::api::ApiFailure> {
    let store = rig.app.store.read().await;
    canvas_daemon::scenes::check_saveable(&rig.app, scene, &store.lights.lights)
}

#[tokio::test]
async fn check_saveable_refuses_three_html_groups_with_the_daemons_sentence() {
    let rig = rig().await;
    add_third_light(&rig).await;
    let mut scene = stored(&rig, "main").await;
    scene.groups[0].plays = Plays::Effect { effect: "html:one".into(), props: Props::new() };
    scene.groups[1].plays = Plays::Effect { effect: "html:two".into(), props: Props::new() };
    scene.groups.push(group("third", &["fake:c#z0"], "html:three", Props::new()));
    let refused = saveable(&rig, &scene).await.expect_err("three HTML groups are refused");
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(refused.message.contains(HTML_LIMIT_SENTENCE), "{}", refused.message);
    assert!(!refused.message.contains("more than"), "not the spine's text: {}", refused.message);
    scene.groups.pop();
    saveable(&rig, &scene).await.expect("two HTML groups are saveable");
}

#[tokio::test]
async fn check_saveable_refuses_a_repeated_group_id_with_the_spines_sentence() {
    let rig = rig().await;
    let mut scene = stored(&rig, "main").await;
    let first = scene.groups[0].id.clone();
    scene.groups[1].id = first.clone();
    let refused = saveable(&rig, &scene).await.expect_err("a repeated group id is refused");
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(refused.message, format!("two groups have the id {first}"));
}

#[tokio::test]
async fn check_saveable_refuses_an_unknown_light_with_the_spines_sentence() {
    let rig = rig().await;
    let mut scene = stored(&rig, "main").await;
    scene.groups[0].members = vec!["fake:nope#z0".into()];
    let refused = saveable(&rig, &scene).await.expect_err("an unknown light is refused");
    assert_eq!(refused.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(refused.message, "there is no light fake:nope#z0");
}

#[tokio::test]
async fn check_saveable_refuses_an_empty_scene_name_with_the_name_sentence() {
    let rig = rig().await;
    let mut scene = stored(&rig, "main").await;
    scene.name = "  ".into();
    let refused = saveable(&rig, &scene).await.expect_err("a blank name is refused");
    assert_eq!(refused.message, "a scene needs a name");
}

// ---------------------------------------------------------------- create, delete, set

#[tokio::test]
async fn create_with_copy_of_copies_groups_under_new_ids() {
    let rig = rig().await;
    let body = serde_json::json!({ "name": "Evening", "copy_of": "main" });
    let (status, answer) = send(&rig, "POST", routes::SCENES, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let copy = scene_of(answer);
    let main = stored(&rig, "main").await;
    assert_eq!((copy.id.as_str(), copy.name.as_str(), copy.rev), ("evening", "Evening", 1));
    assert_eq!(copy.groups.len(), main.groups.len());
    for (new, old) in copy.groups.iter().zip(&main.groups) {
        assert_ne!(new.id, old.id, "a fresh group id");
        assert_eq!((&new.members, &new.plays, new.mode, new.brightness), (&old.members, &old.plays, old.mode, old.brightness));
    }
    assert_eq!(stored(&rig, "evening").await, copy, "stored");
    assert_eq!(rig.app.store.read().await.scenes.active, "main", "creating does not set it");

    // Without copy_of: one group of every light, set to Off.
    let (status, answer) = send(&rig, "POST", routes::SCENES, Some(serde_json::json!({ "name": "Blank" }))).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let blank = scene_of(answer);
    assert_eq!(blank.groups.len(), 1);
    assert_eq!(blank.groups[0].members, vec!["fake:a#z0".to_string(), "fake:b#z0".to_string()]);
    assert_eq!(blank.groups[0].plays, Plays::Off);

    // A copy of a scene that is not there is a 404; an empty name is a 422.
    let (status, _) = send(&rig, "POST", routes::SCENES, Some(serde_json::json!({ "name": "X", "copy_of": "nope" }))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(&rig, "POST", routes::SCENES, Some(serde_json::json!({ "name": "  " }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn the_last_scene_cannot_be_deleted() {
    let rig = rig().await;
    let (status, _) = send(&rig, "DELETE", &route(routes::SCENE, &[("id", "other")]), None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, answer) = send(&rig, "DELETE", &route(routes::SCENE, &[("id", "main")]), None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert_eq!(rig.app.store.read().await.scenes.scenes.len(), 1);
    let (status, _) = send(&rig, "DELETE", &route(routes::SCENE, &[("id", "nope")]), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn deleting_the_active_scene_activates_another() {
    let rig = rig().await;
    let (status, answer) = send(&rig, "DELETE", &route(routes::SCENE, &[("id", "main")]), None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let list: ScenesResponse = serde_json::from_value(answer).unwrap();
    assert_eq!(list.active, "other");
    assert_eq!(rig.app.store.read().await.scenes.active, "other");
    shows(&rig.a, rgb(GREEN), "the new active scene plays").await;
    shows(&rig.b, rgb(GREEN), "the new active scene plays").await;
}

#[tokio::test]
async fn setting_a_scene_changes_what_the_fake_devices_show() {
    let rig = rig().await;
    shows(&rig.a, rgb(RED), "main").await;
    shows(&rig.b, rgb(BLUE), "main").await;
    let (status, answer) = send(&rig, "PUT", routes::SCENE_ACTIVE, Some(serde_json::json!({ "id": "other" }))).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(serde_json::from_value::<ScenesResponse>(answer).unwrap().active, "other");
    shows(&rig.a, rgb(GREEN), "other").await;
    shows(&rig.b, rgb(GREEN), "other").await;
    assert_eq!(rig.app.store.read().await.scenes.active, "other");
    let (status, _) = send(&rig, "PUT", routes::SCENE_ACTIVE, Some(serde_json::json!({ "id": "nope" }))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ---------------------------------------------------------------- takeovers

/// A draft plays on the groups of the active scene that play its effect.
#[tokio::test]
async fn a_draft_plays_on_the_groups_that_play_its_effect() {
    let rig = rig_with(draft_scenes_file()).await;
    shows(&rig.a, rgb(RED), "the saved effect plays").await;
    shows(&rig.b, rgb(BLUE), "the other group plays").await;
    // The draft is the saved effect's own source, so it plays where that effect plays.
    let body = serde_json::json!({ "html": MINE, "props": {} });
    let (status, answer) = send(&rig, "PUT", routes::EFFECT_DRAFT, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    shows(&rig.a, rgb(GREEN), "the draft plays on the group that plays its effect").await;
    shows(&rig.b, rgb(BLUE), "the other group keeps its own effect").await;
}

/// A draft of an effect no group plays goes on one temporary group of every light.
#[tokio::test]
async fn a_draft_for_an_unused_effect_plays_on_every_light() {
    let rig = rig_with(draft_scenes_file()).await;
    shows(&rig.a, rgb(RED), "before").await;
    shows(&rig.b, rgb(BLUE), "before").await;
    let body = serde_json::json!({ "html": UNUSED, "props": {} });
    let (status, answer) = send(&rig, "PUT", routes::EFFECT_DRAFT, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    shows(&rig.a, rgb(GREEN), "the draft plays on every light").await;
    shows(&rig.b, rgb(GREEN), "the draft plays on every light").await;
}

/// Stopping a draft puts the active scene back.
#[tokio::test]
async fn stopping_a_draft_restores_the_active_scene() {
    let rig = rig_with(draft_scenes_file()).await;
    shows(&rig.a, rgb(RED), "before").await;
    shows(&rig.b, rgb(BLUE), "before").await;
    let body = serde_json::json!({ "html": UNUSED, "props": {} });
    let (status, answer) = send(&rig, "PUT", routes::EFFECT_DRAFT, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    shows(&rig.a, rgb(GREEN), "the draft is on").await;
    let (status, answer) = send(&rig, "DELETE", routes::EFFECT_DRAFT, None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    shows(&rig.a, rgb(RED), "the active scene is back").await;
    shows(&rig.b, rgb(BLUE), "the active scene is back").await;
}

/// A stack a group of any scene plays is not deleted without `?force=true`, and the refusal
/// names the scenes it is in.
#[tokio::test]
async fn a_stack_played_by_a_group_in_an_inactive_scene_cannot_be_deleted() {
    let rig = rig_with(stack_scenes_file()).await;
    // The stack is saved first: the delete route answers 404 for a stack that is not there.
    let stack = serde_json::json!({
        "id": "stack:Glow",
        "layers": [{ "id": "l1", "name": "l1", "effect": "solid", "area": { "kind": "canvas" } }],
    });
    let (status, answer) = send(&rig, "PUT", "/api/v1/stacks/stack:Glow", Some(stack)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    // The scene that plays it is not the active one, and the guard still refuses.
    assert_eq!(rig.app.store.read().await.scenes.active, "main");
    let (status, answer) = send(&rig, "DELETE", "/api/v1/stacks/stack:Glow", None).await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    let message = answer["message"].as_str().unwrap_or_default();
    assert!(message.contains("Other"), "the refusal names the scene: {message}");
    // The Effects page shows this sentence beside its Delete anyway key (#937).
    assert!(message.starts_with("Glow plays in "), "in a person's words: {message}");
    assert!(rig.app.stacks.get("stack:Glow").is_some(), "the stack is still there");
    // With the force it goes, and the group that played it is dark.
    let (status, answer) = send(&rig, "DELETE", "/api/v1/stacks/stack:Glow?force=true", None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(rig.app.stacks.get("stack:Glow").is_none(), "the stack is gone");
}

/// A draft that moves from the takeover group to a group of the scene lands on that group: the
/// engine holds the takeover group, and an effect for a group it does not have is dropped.
#[tokio::test]
async fn a_draft_that_moves_to_a_scene_group_lands_on_that_group() {
    let rig = rig_with(draft_scenes_file()).await;
    // The first draft is of an effect no group plays: it lands on the takeover group, and
    // every light follows it.
    let body = serde_json::json!({ "html": UNUSED, "props": {} });
    let (status, answer) = send(&rig, "PUT", routes::EFFECT_DRAFT, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    shows(&rig.a, rgb(GREEN), "the draft is on every light").await;
    shows(&rig.b, rgb(GREEN), "the draft is on every light").await;

    // The next draft is of the effect the left group plays: it lands on that group, and the
    // other group keeps its own effect.
    let body = serde_json::json!({ "html": MINE, "props": {} });
    let (status, answer) = send(&rig, "PUT", routes::EFFECT_DRAFT, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    shows(&rig.a, rgb(GREEN), "the draft plays on the group that plays its effect").await;
    shows(&rig.b, rgb(BLUE), "the other group keeps its own effect").await;
}

/// Identify is a sink-level override: it does not take the lights away from a draft, and
/// stopping it does not put the scene back over the draft.
#[tokio::test]
async fn identify_during_a_draft_leaves_the_draft_on_the_lights() {
    let rig = rig_with(draft_scenes_file()).await;
    let body = serde_json::json!({ "html": UNUSED, "props": {} });
    let (status, answer) = send(&rig, "PUT", routes::EFFECT_DRAFT, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    shows(&rig.a, rgb(GREEN), "the draft is on the lights").await;

    // The identify flashes one light: it overrides what the engine sends.
    let (status, answer) = send(
        &rig,
        "POST",
        routes::LIGHTS_FLASH,
        Some(serde_json::json!({ "lights": ["fake:a#z0"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    // The identify stops: the draft is still the thing on the lights.
    let (status, answer) = send(
        &rig,
        "POST",
        routes::LIGHTS_FLASH,
        Some(serde_json::json!({ "lights": ["fake:a#z0"], "stop": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(
        rig.app.draft.snapshot().is_some(),
        "the draft is still the draft: the identify did not end it"
    );
    assert!(
        !rig.app.scene.held().takeover.is_empty(),
        "the draft still holds the lights: the identify did not put the scene back over it"
    );
}

/// A stack draft's first instance resolves its areas in the group it lands on.
#[tokio::test]
async fn a_stack_draft_resolves_its_areas_in_the_group_it_lands_on() {
    let rig = rig_with(draft_scenes_file()).await;
    // A stack with a layer over the device of the left group.
    let stack = serde_json::json!({
        "id": "stack:Area",
        "layers": [{
            "id": "l1",
            "name": "l1",
            "effect": "solid",
            "area": { "kind": "device", "device": "fake:a" },
        }],
    });
    let (status, answer) = send(&rig, "PUT", "/api/v1/stacks/stack:Area", Some(stack)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    // The draft of that stack: no group plays it, so it lands on the takeover group of every
    // light, and its areas resolve in that group's plan.
    let body = serde_json::json!({
        "stack": {
            "id": "stack:Area",
            "layers": [{
                "id": "l1",
                "name": "l1",
                "effect": "solid",
                "area": { "kind": "device", "device": "fake:a" },
            }],
        },
        "epoch": "0123456789abcdef",
        "seq": 1,
        "props": {},
    });
    let (status, answer) = send(&rig, "PUT", routes::EFFECT_DRAFT, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        rig.app.stacks.running_group().as_deref(),
        Some(canvas_daemon::scenes::TAKEOVER_GROUP),
        "the draft's stack resolves in the takeover group's plan"
    );
}

/// A stack with an HTML layer cannot be saved while another group of the scene plays HTML: the
/// scene would run more HTML groups than it may.
#[tokio::test]
async fn a_stack_with_an_html_layer_is_refused_when_the_scene_is_at_the_limit() {
    let mut scenes = draft_scenes_file();
    // The left group plays a stack, the right one an HTML effect: the scene is at the limit.
    scenes.scenes[0].groups[0].plays =
        Plays::Effect { effect: "stack:Html".into(), props: Props::new() };
    scenes.scenes[0].groups[1].plays =
        Plays::Effect { effect: "html:mine".into(), props: Props::new() };
    let rig = rig_with(scenes).await;
    // A third group plays an HTML effect too: with the stack still plain, the scene is AT the
    // limit of two.
    add_third_group(&rig, "main", "html:audio").await;
    // The stack is saved first: it has no HTML layer yet.
    let stack = serde_json::json!({
        "id": "stack:Html",
        "layers": [{ "id": "l1", "name": "l1", "effect": "solid" }],
    });
    let (status, answer) = send(&rig, "PUT", "/api/v1/stacks/stack:Html", Some(stack)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    // Now it has an HTML layer: the scene would run three HTML groups.
    let stack = serde_json::json!({
        "id": "stack:Html",
        "layers": [{ "id": "l1", "name": "l1", "effect": "html:mine" }],
    });
    let (status, answer) = send(&rig, "PUT", "/api/v1/stacks/stack:Html", Some(stack)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    let message = answer["message"].as_str().unwrap_or_default();
    assert!(message.contains("HTML"), "the refusal says why: {message}");
}

/// The first run sizes the JARGB headers: the zones it sized are lights now, and they join the
/// first-run scene, so they are lit and not dark.
#[tokio::test]
async fn the_sized_jargb_headers_join_the_first_run_scene() {
    let home = TempHome::new();
    // The MSI header, with a zone that has no LEDs yet.
    let mut header = device("fake:MSI B850 Mystic Light");
    header.name = "MSI B850 Mystic Light".into();
    header.zones[0].name = "JARGB1".into();
    header.zones[0].led_count = 0;
    header.zones[0].min_leds = 0;
    header.zones[0].max_leds = 0;
    header.zones[0].resizable = true;

    let mut store = canvas_daemon::storage::Store::at(&home.path);
    // The first-run scene: the default one, with no light yet: the header had no LEDs when the
    // scene was made.
    store.lights = canvas_proto::scene::LightsFile {
        chains: Vec::new(),
        schema_version: LIGHTS_SCHEMA,
        lights: Vec::new(),
        extra: Default::default(),
    };
    store.scenes = canvas_daemon::scenes::default_scenes(&store.lights);
    let engine: Arc<dyn Engine> = canvas_core::spawn(EngineSettings {
        fps: 30,
        power: canvas_proto::api::Power::Running,
        brightness: 100,
        warmth: canvas_proto::consts::WARMTH_OFF,
    });
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    // The adapter the daemon holds has the header in it.
    let adapter = FakeAdapter::default();
    *adapter.devices.lock().unwrap() = vec![header.clone()];
    let mut app = App::new(
        store,
        engine,
        Box::new(adapter),
        TOKEN.to_string(),
        "0.0.0-test".to_string(),
        tx,
    );
    app.user_effects = Arc::new(canvas_daemon::user_effects::UserEffects::with_stock(
        fake_builder(),
        &[("mine", MINE)],
    ));
    let app = Arc::new(app);
    *app.devices.write().await = vec![header.clone()];

    // The first run sizes the header: the zone gets LEDs, and the light joins the scene.
    let counts = canvas_daemon::first_run::JargbCounts {
        source: canvas_daemon::first_run::CountSource::Unknown,
        counts: vec![12],
    };
    let sized = canvas_daemon::first_run::size_headers(&app, std::slice::from_ref(&header), &counts).await;
    assert!(sized.saved, "the sizing was not saved");
    assert_eq!(sized.devices[0].zones[0].led_count, 12, "the header was sized");

    let store = app.store.read().await;
    assert_eq!(
        store.lights.lights.len(),
        1,
        "the sized header is a light now: {:?}",
        store.lights.lights
    );
    let scene = canvas_daemon::scenes::active_scene(&store.scenes);
    assert_eq!(
        scene.groups[0].members,
        vec![store.lights.lights[0].id.clone()],
        "and it joins the first run's group"
    );
}

/// The JARGB header the first run sizes: 0 LEDs until the sizing gives it some, and resizable,
/// as the MSI board's headers report themselves.
fn jargb_header() -> DeviceInfo {
    let mut header = device("fake:MSI B850 Mystic Light");
    header.name = "MSI B850 Mystic Light".into();
    header.zones[0].name = "JARGB1".into();
    header.zones[0].led_count = 0;
    header.zones[0].min_leds = 0;
    header.zones[0].max_leds = 0;
    header.zones[0].resizable = true;
    header
}

/// The counts that size [`jargb_header`]: 12 LEDs on its one header.
fn twelve_leds() -> canvas_daemon::first_run::JargbCounts {
    canvas_daemon::first_run::JargbCounts {
        source: canvas_daemon::first_run::CountSource::Unknown,
        counts: vec![12],
    }
}

/// The App the first run sizes a header through: the store loaded from `home`, the saved zone
/// sizes in `app.zones` the way start-up loads them, and a fake adapter holding `header`.
async fn first_run_app(home: &TempHome, header: &DeviceInfo) -> Arc<App> {
    first_run_app_with(home, header, |_| {}).await
}

/// [`first_run_app`] with a hook that prepares the fake adapter before it is boxed: it can
/// queue a refused resize, or clone the `zone_sizes` log the adapter will keep.
async fn first_run_app_with(
    home: &TempHome,
    header: &DeviceInfo,
    prepare: impl FnOnce(&mut FakeAdapter),
) -> Arc<App> {
    let store = canvas_daemon::storage::Store::load_from(&home.path);
    let mut adapter = FakeAdapter::default();
    prepare(&mut adapter);
    app_with_store_and(store, header, adapter).await
}

/// The App around an already loaded `store`, for a test that loads while a file is held.
async fn app_with_store(store: canvas_daemon::storage::Store, header: &DeviceInfo) -> Arc<App> {
    app_with_store_and(store, header, FakeAdapter::default()).await
}

/// The App around a loaded `store` and a prepared fake adapter.
async fn app_with_store_and(
    store: canvas_daemon::storage::Store,
    header: &DeviceInfo,
    adapter: FakeAdapter,
) -> Arc<App> {
    let zones = store.zones.sizes.clone();
    let engine: Arc<dyn Engine> = canvas_core::spawn(EngineSettings {
        fps: 30,
        power: canvas_proto::api::Power::Running,
        brightness: 100,
        warmth: canvas_proto::consts::WARMTH_OFF,
    });
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    *adapter.devices.lock().unwrap() = vec![header.clone()];
    let mut app = App::new(
        store,
        engine,
        Box::new(adapter),
        TOKEN.to_string(),
        "0.0.0-test".to_string(),
        tx,
    );
    app.user_effects = Arc::new(canvas_daemon::user_effects::UserEffects::with_stock(
        fake_builder(),
        &[("mine", MINE)],
    ));
    *app.zones.write().await = zones;
    let app = Arc::new(app);
    *app.devices.write().await = vec![header.clone()];
    app
}

/// The owner's `zones.json` from before the first run: no sizes yet.
fn write_empty_zones(home: &TempHome) -> Vec<u8> {
    let bytes = serde_json::to_vec_pretty(&canvas_proto::config::ZonesFile {
        schema_version: canvas_proto::config::ZONES_SCHEMA,
        sizes: std::collections::BTreeMap::new(),
        extra: Default::default(),
    })
    .expect("the zones file serialises");
    std::fs::write(home.path.join(canvas_proto::config::ZONES_FILE), &bytes)
        .expect("zones.json is written");
    bytes
}

/// #681 review: a reported failure publishes nothing to memory. The store's zone sizes, lights,
/// scenes and held migration are what they were before the call.
async fn assert_memory_as_before(
    app: &Arc<App>,
    before: &canvas_daemon::storage::Store,
    what: &str,
) {
    let after = app.store.read().await.clone();
    assert_eq!(
        after.zones.sizes, before.zones.sizes,
        "{what}: the zone sizes are in memory"
    );
    assert_eq!(
        serde_json::to_value(&after.lights).unwrap(),
        serde_json::to_value(&before.lights).unwrap(),
        "{what}: the lights are in memory"
    );
    assert_eq!(
        serde_json::to_value(&after.scenes).unwrap(),
        serde_json::to_value(&before.scenes).unwrap(),
        "{what}: the scenes are in memory"
    );
    assert_eq!(
        after.scenes_pending.is_some(),
        before.scenes_pending.is_some(),
        "{what}: the held migration is not still pending"
    );
}

/// #681: the first run writes `zones.json` (the sized JARGB headers) and then the lights and
/// scenes it made. When the second write fails, the old code left the new zone sizes beside
/// scenes from before the sizing, so the files disagreed until they were repaired by hand. The
/// set now leaves every file as it was, and a file that did not exist before does not exist
/// after.
#[tokio::test]
async fn a_failed_first_run_save_leaves_the_zone_sizes_and_scenes_as_they_were() {
    let home = TempHome::new();
    let header = jargb_header();
    let old_zones = write_empty_zones(&home);
    let app = first_run_app(&home, &header).await;
    let before = app.store.read().await.clone();
    assert!(
        before.scenes_pending.is_some(),
        "the migration is held: the first device list has not written lights and scenes yet"
    );
    let lights_path = home.path.join(canvas_proto::scene::LIGHTS_FILE);
    let scenes_path = home.path.join(canvas_proto::scene::SCENES_FILE);

    // The second write of the action, `scenes.json`, fails.
    let gate = canvas_daemon::storage::write_gate_in(&home.path);
    gate.fail_write_of(scenes_path.clone());
    let sizing = canvas_daemon::first_run::size_headers(&app, std::slice::from_ref(&header), &twelve_leds()).await;
    // The set failed, so nothing was applied: the sizing reports that, and the list it returns
    // is the unsized one it read.
    assert!(!sizing.saved, "a failed set reported the sizing as saved");
    assert_eq!(sizing.devices[0].zones[0].led_count, 0, "a failed set reports the sizing as applied");

    assert_eq!(
        std::fs::read(home.path.join(canvas_proto::config::ZONES_FILE)).expect("zones.json is still there"),
        old_zones,
        "zones.json holds its old bytes"
    );
    assert!(!lights_path.exists(), "lights.json did not exist before and does not after");
    assert!(!scenes_path.exists(), "scenes.json did not exist before and does not after");
    assert_memory_as_before(&app, &before, "the failed set").await;
}

/// #681: the same action on a home whose first device list already wrote the first-run scene:
/// a failed second write leaves `zones.json`, `lights.json` and `scenes.json` byte for byte as
/// they were, so the sizes never sit beside scenes from before them.
#[tokio::test]
async fn a_failed_first_run_save_leaves_lights_and_scenes_as_they_were() {
    let home = TempHome::new();
    let header = jargb_header();
    // The first device list wrote the first-run scene before the sizing, as on a real start.
    let mut seed = canvas_daemon::storage::Store::load_from(&home.path);
    assert!(seed.finish_scenes(std::slice::from_ref(&header)), "the first device list writes lights and scenes");
    seed.save_zones().expect("zones.json is written");
    drop(seed);

    let app = first_run_app(&home, &header).await;
    let memory_before = app.store.read().await.clone();
    let zones_path = home.path.join(canvas_proto::config::ZONES_FILE);
    let lights_path = home.path.join(canvas_proto::scene::LIGHTS_FILE);
    let scenes_path = home.path.join(canvas_proto::scene::SCENES_FILE);
    let files_before: Vec<Vec<u8>> = [&zones_path, &lights_path, &scenes_path]
        .iter()
        .map(|path| std::fs::read(path).expect("the files from before the sizing are on disk"))
        .collect();

    let gate = canvas_daemon::storage::write_gate_in(&home.path);
    gate.fail_write_of(scenes_path.clone());
    let sizing = canvas_daemon::first_run::size_headers(&app, std::slice::from_ref(&header), &twelve_leds()).await;
    // The failed set reports the unsized list it read, as it leaves the store.
    assert!(!sizing.saved, "a failed set reported the sizing as saved");
    assert_eq!(sizing.devices[0].zones[0].led_count, 0, "a failed set reports the sizing as applied");

    for (path, old) in [(&zones_path, &files_before[0]), (&lights_path, &files_before[1]), (&scenes_path, &files_before[2])] {
        assert_eq!(
            &std::fs::read(path).expect("the file is still there"),
            old,
            "{} holds its old bytes",
            path.file_name().unwrap_or_default().to_string_lossy()
        );
    }
    assert_memory_as_before(&app, &memory_before, "the failed set").await;
}

/// #681 review: a `scenes.json` the store could not read at load is never written over by the
/// first run (#626). main still wrote `zones.json` on that input and refused both lights and
/// scenes; the block stands until the daemon restarts.
#[cfg(windows)]
#[tokio::test]
async fn the_first_run_leaves_an_unreadable_scenes_file_alone() {
    use std::os::windows::fs::OpenOptionsExt;
    let home = TempHome::new();
    let header = jargb_header();
    let scenes_path = home.path.join(canvas_proto::scene::SCENES_FILE);
    let owner_scenes = b"the owner's scenes, which no version of the app wrote".to_vec();
    std::fs::write(&scenes_path, &owner_scenes).expect("the owner's scenes file is written");
    // The file cannot be read at load, so the store holds it as blocked.
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&scenes_path)
        .expect("the file is held");
    let store = canvas_daemon::storage::Store::load_from(&home.path);
    assert!(store.scenes_blocked, "the file that could not be read is held as blocked");
    drop(held);
    let app = app_with_store(store, &header).await;
    let lights_path = home.path.join(canvas_proto::scene::LIGHTS_FILE);

    let sized = canvas_daemon::first_run::size_headers(&app, std::slice::from_ref(&header), &twelve_leds()).await;
    assert!(sized.saved, "the sizing was not saved");
    assert_eq!(sized.devices[0].zones[0].led_count, 12, "the header was sized in memory");

    assert_eq!(
        std::fs::read(&scenes_path).expect("scenes.json is still there"),
        owner_scenes,
        "scenes.json holds its old bytes"
    );
    assert!(!lights_path.exists(), "lights.json is not written: main refused it too");
    let store = app.store.read().await;
    assert!(store.scenes_blocked, "the block stands until the daemon restarts");
    assert_eq!(
        std::fs::read(home.path.join(canvas_proto::config::ZONES_FILE)).unwrap(),
        serde_json::to_vec_pretty(&store.zones).unwrap(),
        "zones.json is written as main wrote it"
    );
}

/// #681 review: a `lights.json` the store could not read at load is never written over by the
/// first run (#626). main still wrote `zones.json` and, because the scenes file read fine and the
/// first-run scene changed, `scenes.json`; it refused `lights.json`.
#[cfg(windows)]
#[tokio::test]
async fn the_first_run_leaves_an_unreadable_lights_file_alone_but_writes_the_scenes() {
    use std::os::windows::fs::OpenOptionsExt;
    let home = TempHome::new();
    let header = jargb_header();
    // The scenes file reads fine and is the first-run scene, holding a light that is not here:
    // the refresh changes it, so main wrote scenes.json.
    let scenes = canvas_daemon::scenes::default_scenes(&LightsFile {
        chains: Vec::new(),
        schema_version: LIGHTS_SCHEMA,
        lights: vec![light("fake:other")],
        extra: Default::default(),
    });
    std::fs::write(
        home.path.join(canvas_proto::scene::SCENES_FILE),
        serde_json::to_vec_pretty(&scenes).expect("the scenes file serialises"),
    )
    .expect("scenes.json is written");
    let lights_path = home.path.join(canvas_proto::scene::LIGHTS_FILE);
    let owner_lights = b"the owner's lights, which no version of the app wrote".to_vec();
    std::fs::write(&lights_path, &owner_lights).expect("the owner's lights file is written");
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&lights_path)
        .expect("the file is held");
    let store = canvas_daemon::storage::Store::load_from(&home.path);
    assert!(store.lights_blocked, "the file that could not be read is held as blocked");
    assert!(!store.scenes_blocked, "the scenes file read fine");
    drop(held);
    let app = app_with_store(store, &header).await;

    let sized = canvas_daemon::first_run::size_headers(&app, std::slice::from_ref(&header), &twelve_leds()).await;
    assert!(sized.saved, "the sizing was not saved");
    assert_eq!(sized.devices[0].zones[0].led_count, 12, "the header was sized in memory");

    assert_eq!(
        std::fs::read(&lights_path).expect("lights.json is still there"),
        owner_lights,
        "lights.json holds its old bytes"
    );
    let store = app.store.read().await;
    assert_eq!(
        std::fs::read(home.path.join(canvas_proto::config::ZONES_FILE)).unwrap(),
        serde_json::to_vec_pretty(&store.zones).unwrap(),
        "zones.json is written as main wrote it"
    );
    assert_eq!(
        std::fs::read(home.path.join(canvas_proto::scene::SCENES_FILE)).unwrap(),
        serde_json::to_vec_pretty(&store.scenes).unwrap(),
        "scenes.json is written as main wrote it"
    );
    assert!(
        store.lights_save_warned,
        "the refused lights save still warns once, as main's save_lights did"
    );
}

/// #681: a first run that succeeds writes exactly what the stores hold, the way main's
/// `zones.json`, `lights.json` and `scenes.json` saves did, and the held migration is done.
#[tokio::test]
async fn the_first_run_writes_what_the_stores_hold() {
    let home = TempHome::new();
    let header = jargb_header();
    write_empty_zones(&home);
    let app = first_run_app(&home, &header).await;
    assert!(
        app.store.read().await.scenes_pending.is_some(),
        "the migration is held from an empty home"
    );

    let sized = canvas_daemon::first_run::size_headers(&app, std::slice::from_ref(&header), &twelve_leds()).await;
    assert!(sized.saved, "the sizing was not saved");
    assert_eq!(sized.devices[0].zones[0].led_count, 12, "the header was sized in memory");

    let store = app.store.read().await;
    assert!(store.scenes_pending.is_none(), "the set landed: the migration is done");
    for (path, bytes, name) in [
        (
            home.path.join(canvas_proto::config::ZONES_FILE),
            serde_json::to_vec_pretty(&store.zones).unwrap(),
            "zones.json",
        ),
        (
            home.path.join(canvas_proto::scene::LIGHTS_FILE),
            serde_json::to_vec_pretty(&store.lights).unwrap(),
            "lights.json",
        ),
        (
            home.path.join(canvas_proto::scene::SCENES_FILE),
            serde_json::to_vec_pretty(&store.scenes).unwrap(),
            "scenes.json",
        ),
    ] {
        assert_eq!(
            std::fs::read(&path).unwrap_or_else(|_| panic!("{name} is on disk")),
            bytes,
            "{name} is the store's file"
        );
    }
    let scene = canvas_daemon::scenes::active_scene(&store.scenes);
    assert_eq!(
        scene.groups[0].members,
        vec![store.lights.lights[0].id.clone()],
        "the sized header is in the first-run scene"
    );
}

/// #473 review: a first run whose `first_run_done` could not be saved does not run again on the
/// next device list, so a header size changed since stays changed.
#[tokio::test(start_paused = true)]
async fn a_first_run_whose_done_flag_cannot_be_saved_does_not_run_again_in_the_same_start() {
    let _first_run = FIRST_RUN_TEST.lock().await;
    canvas_daemon::first_run::set_counts_for_test(twelve_leds());
    let home = TempHome::new();
    let header = jargb_header();
    write_empty_zones(&home);
    let app = first_run_app(&home, &header).await;

    let gate = canvas_daemon::storage::write_gate_in(&home.path);
    gate.fail_write_of(home.path.join(canvas_proto::config::CONFIG_FILE));
    canvas_daemon::first_run::maybe_run(&app).await;
    assert!(!app.store.read().await.config.first_run_done, "the flag was saved: the write did not fail");

    // The person changes the header, and another device list arrives.
    app.adapter.lock().await.set_zone_size(&header.id, 0, 8).await.expect("the fake resizes");
    canvas_daemon::first_run::maybe_run(&app).await;
    let on_device = app.adapter.lock().await.discover().await.expect("the fake adapter answers");
    assert_eq!(on_device[0].zones[0].led_count, 8, "the first run ran again and put its size back");
}

/// #473 follow-up: the sizes were saved and `first_run_done` was not, so the next start runs the
/// first run again. A header the person has sized since keeps their size.
#[tokio::test(start_paused = true)]
async fn a_repeated_first_run_keeps_a_header_size_set_since() {
    let _first_run = FIRST_RUN_TEST.lock().await;
    canvas_daemon::first_run::set_counts_for_test(twelve_leds());
    let home = TempHome::new();
    let header = jargb_header();
    write_empty_zones(&home);
    let app = first_run_app(&home, &header).await;
    let gate = canvas_daemon::storage::write_gate_in(&home.path);
    gate.fail_write_of(home.path.join(canvas_proto::config::CONFIG_FILE));
    canvas_daemon::first_run::maybe_run(&app).await;
    assert!(!canvas_daemon::storage::Store::load_from(&home.path).config.first_run_done);

    // The person sets the header to 8 LEDs; then the next start.
    let mut store = canvas_daemon::storage::Store::load_from(&home.path);
    store.zones.sizes.entry(header.id.0.clone()).or_default().insert(0, 8);
    store.save_zones().expect("zones.json is written");
    drop(store);
    let mut sized = header.clone();
    sized.zones[0].led_count = 8;
    let app = first_run_app(&home, &sized).await;
    canvas_daemon::first_run::maybe_run(&app).await;

    let on_device = app.adapter.lock().await.discover().await.expect("the fake adapter answers");
    assert_eq!(on_device[0].zones[0].led_count, 8, "the repeated first run resized the header");
    let disk = canvas_daemon::storage::Store::load_from(&home.path);
    assert_eq!(disk.zones.sizes[&header.id.0][&0], 8, "the saved size was overwritten");
    assert!(disk.config.first_run_done, "the repeated first run was not marked done");
}

/// #692: a first run whose sizing could not be saved is not marked done. The set write fails,
/// so the store, the shared zone map and the files stay unsized, the fake header is never
/// resized, and `first_run_done` stays false in memory and on disk. The same start does not try
/// again (a later device list must not spin), and the next start sizes the header and writes all
/// three files.
#[tokio::test(start_paused = true)]
async fn a_first_run_whose_sizing_cannot_be_saved_runs_again_on_the_next_start() {
    let _first_run = FIRST_RUN_TEST.lock().await;
    canvas_daemon::first_run::set_counts_for_test(twelve_leds());
    let home = TempHome::new();
    let header = jargb_header();
    let old_zones = write_empty_zones(&home);
    let app = first_run_app(&home, &header).await;
    let before = app.store.read().await.clone();
    let zones_path = home.path.join(canvas_proto::config::ZONES_FILE);
    let lights_path = home.path.join(canvas_proto::scene::LIGHTS_FILE);
    let scenes_path = home.path.join(canvas_proto::scene::SCENES_FILE);

    // The set write of the sizing fails on the scenes file, as a full disk or a held file does.
    let gate = canvas_daemon::storage::write_gate_in(&home.path);
    gate.fail_write_of(scenes_path.clone());
    canvas_daemon::first_run::maybe_run(&app).await;

    assert!(
        !app.store.read().await.config.first_run_done,
        "first_run_done is true in memory after a sizing that was not saved"
    );
    assert!(
        !canvas_daemon::storage::Store::load_from(&home.path).config.first_run_done,
        "first_run_done is true on disk after a sizing that was not saved"
    );
    let on_device = app.adapter.lock().await.discover().await.expect("the fake adapter answers");
    assert_eq!(on_device[0].zones[0].led_count, 0, "the fake header was resized by a failed first run");
    assert!(
        app.zones.read().await.is_empty(),
        "the shared zone map holds a size after a failed first run"
    );
    assert_memory_as_before(&app, &before, "the failed first run").await;
    for path in [&lights_path, &scenes_path] {
        assert!(
            !path.exists(),
            "{} was written by a failed first run",
            path.file_name().unwrap_or_default().to_string_lossy()
        );
    }
    assert_eq!(
        std::fs::read(&zones_path).expect("zones.json is still there"),
        old_zones,
        "zones.json holds its old bytes"
    );

    // A later device list in the same start asks again: the first run does not spin.
    canvas_daemon::first_run::maybe_run(&app).await;
    assert!(!lights_path.exists(), "the same start ran the first run again after its save failed");

    // The next start: a new daemon on the same home, and the write lands this time.
    let app = first_run_app(&home, &header).await;
    canvas_daemon::first_run::maybe_run(&app).await;
    assert!(app.store.read().await.config.first_run_done, "the next start did not finish the first run");
    assert!(
        canvas_daemon::storage::Store::load_from(&home.path).config.first_run_done,
        "first_run_done was not saved by the next start"
    );
    let on_device = app.adapter.lock().await.discover().await.expect("the fake adapter answers");
    assert_eq!(on_device[0].zones[0].led_count, 12, "the next start did not size the header on the fake device");
    assert_eq!(
        app.devices.read().await[0].zones[0].led_count,
        12,
        "the next start did not publish the sized header"
    );
    let store = app.store.read().await;
    for (path, bytes, name) in [
        (
            home.path.join(canvas_proto::config::ZONES_FILE),
            serde_json::to_vec_pretty(&store.zones).unwrap(),
            "zones.json",
        ),
        (
            home.path.join(canvas_proto::scene::LIGHTS_FILE),
            serde_json::to_vec_pretty(&store.lights).unwrap(),
            "lights.json",
        ),
        (
            home.path.join(canvas_proto::scene::SCENES_FILE),
            serde_json::to_vec_pretty(&store.scenes).unwrap(),
            "scenes.json",
        ),
    ] {
        assert_eq!(
            std::fs::read(&path).unwrap_or_else(|_| panic!("{name} is on disk")),
            bytes,
            "{name} is the store's file"
        );
    }
}

/// #692 review: a header the device reports as not resizable is left out of the sizing before
/// the set is built, so the set never records a size the device cannot take, nor the light that
/// size would make. main attempted the resize, was refused, and still wrote the requested size
/// to `zones.json`; it made no light for the header, because the lights came from the re-read.
#[tokio::test(start_paused = true)]
async fn a_header_the_device_reports_as_not_resizable_is_left_out_of_the_first_run() {
    let _first_run = FIRST_RUN_TEST.lock().await;
    canvas_daemon::first_run::set_counts_for_test(twelve_leds());
    let home = TempHome::new();
    let mut header = jargb_header();
    header.zones[0].resizable = false;
    write_empty_zones(&home);
    let app = first_run_app(&home, &header).await;

    canvas_daemon::first_run::maybe_run(&app).await;

    let store = app.store.read().await;
    assert!(
        !store.zones.sizes.contains_key(&header.id.0),
        "a non-resizable header was sized: {:?}",
        store.zones.sizes
    );
    assert!(
        !store.lights.lights.iter().any(|light| light.device_id == header.id),
        "a non-resizable header is a light: {:?}",
        store.lights.lights
    );
    let on_device = app.adapter.lock().await.discover().await.expect("the fake adapter answers");
    assert_eq!(on_device[0].zones[0].led_count, 0, "a non-resizable header was resized");
    assert!(
        store.config.first_run_done,
        "a first run with nothing it can size is not done"
    );
}

/// #692 review: the set lands, then the device refuses (or the link drops) the resize. The saved
/// size stays on disk and in memory, and the supervisor's own refresh body applies it later, so
/// memory, disk and the device agree again. This fails the first `set_zone_size` on the fake and
/// then runs `refresh_devices`, the body of the supervisor's 5 s refresh
/// (`crates/canvas-daemon/src/openrgb_supervisor.rs`).
#[tokio::test(start_paused = true)]
async fn a_resize_that_fails_after_the_set_lands_is_applied_by_the_supervisor_refresh() {
    let _first_run = FIRST_RUN_TEST.lock().await;
    canvas_daemon::first_run::set_counts_for_test(twelve_leds());
    let home = TempHome::new();
    let header = jargb_header();
    write_empty_zones(&home);
    let calls = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&calls);
    let refused = (header.id.clone(), 0, 12);
    let app = first_run_app_with(&home, &header, move |adapter| {
        adapter.zone_sizes = log;
        adapter.fail_zone_sizes.lock().unwrap().push(refused);
    })
    .await;

    canvas_daemon::first_run::maybe_run(&app).await;

    let store = app.store.read().await;
    assert_eq!(
        store.zones.sizes.get(&header.id.0).and_then(|zones| zones.get(&0)),
        Some(&12),
        "the set did not save the size"
    );
    assert_eq!(store.lights.lights.len(), 1, "the set did not make the light");
    assert!(store.config.first_run_done, "a first run whose set landed is not done");
    drop(store);
    assert_eq!(
        app.zones.read().await.get(&header.id.0).and_then(|zones| zones.get(&0)),
        Some(&12),
        "memory lost the saved size"
    );
    assert_eq!(calls.lock().unwrap().len(), 1, "the first run did not try the resize");
    let on_device = app.adapter.lock().await.discover().await.expect("the fake adapter answers");
    assert_eq!(on_device[0].zones[0].led_count, 0, "the refused resize changed the device");

    // The supervisor's 5 s refresh body, with no holds: it finds the saved size the device lacks.
    let zones = app.zones.read().await.clone();
    let applied = {
        let mut adapter = app.adapter.lock().await;
        canvas_daemon::openrgb_supervisor::refresh_devices(adapter.as_mut(), &zones).await
    }
    .expect("the refresh reads the devices");
    assert_eq!(
        applied[0].zones[0].led_count, 12,
        "the supervisor refresh did not apply the saved size"
    );
    assert_eq!(calls.lock().unwrap().len(), 2, "the refresh did not send the resize");
    let on_device = app.adapter.lock().await.discover().await.expect("the fake adapter answers");
    assert_eq!(on_device[0].zones[0].led_count, 12, "the fake header is not at the saved size");
    let store = app.store.read().await;
    assert_eq!(
        std::fs::read(home.path.join(canvas_proto::config::ZONES_FILE)).unwrap(),
        serde_json::to_vec_pretty(&store.zones).unwrap(),
        "zones.json is not the size memory holds"
    );
}

/// #692 review: a home whose `zones.json` is blocked on every start repeats the first run, but a
/// header the device already reports at the saved size is not resized again: the refresh skips
/// it instead of sending a RESIZE_ZONE and re-enumerating. The block is set as the load sets it;
/// the #626 tests prove that load path.
#[tokio::test(start_paused = true)]
async fn a_second_start_does_not_resize_a_header_already_at_its_saved_size() {
    let _first_run = FIRST_RUN_TEST.lock().await;
    canvas_daemon::first_run::set_counts_for_test(twelve_leds());
    let home = TempHome::new();
    let header = jargb_header();
    write_empty_zones(&home);

    // The first start: the size cannot be saved, so it is applied in memory and on the device
    // only, and the lights and scenes still land.
    let first_calls = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&first_calls);
    let mut store = canvas_daemon::storage::Store::load_from(&home.path);
    store.blocked.insert(canvas_proto::config::ZONES_FILE);
    let app = app_with_store_and(
        store,
        &header,
        FakeAdapter { zone_sizes: log, ..FakeAdapter::default() },
    )
    .await;
    canvas_daemon::first_run::maybe_run(&app).await;
    assert_eq!(
        first_calls.lock().unwrap().len(),
        1,
        "the first start did not size the header"
    );
    let on_device = app.adapter.lock().await.discover().await.expect("the fake adapter answers");
    assert_eq!(on_device[0].zones[0].led_count, 12, "the first start did not size the fake header");

    // The second start: the same home, the same block, and the device already at the size.
    let mut sized = header.clone();
    sized.zones[0].led_count = 12;
    sized.zones[0].min_leds = 12;
    sized.zones[0].max_leds = 12;
    let second_calls = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&second_calls);
    let mut store = canvas_daemon::storage::Store::load_from(&home.path);
    store.blocked.insert(canvas_proto::config::ZONES_FILE);
    let app = app_with_store_and(
        store,
        &sized,
        FakeAdapter { zone_sizes: log, ..FakeAdapter::default() },
    )
    .await;
    canvas_daemon::first_run::maybe_run(&app).await;
    assert!(
        second_calls.lock().unwrap().is_empty(),
        "the second start resized a header already at its saved size: {:?}",
        second_calls.lock().unwrap()
    );
    let on_device = app.adapter.lock().await.discover().await.expect("the fake adapter answers");
    assert_eq!(on_device[0].zones[0].led_count, 12, "the second start changed the fake header's size");
}

/// #626: a `zones.json` that exists but could not be read at start is not written over by the
/// first run's sizing. The block is set at load, so it stands even once the file can be read
/// again, until the daemon restarts.
#[cfg(windows)]
#[tokio::test]
async fn the_first_run_leaves_an_unreadable_zones_file_alone() {
    use std::os::windows::fs::OpenOptionsExt;
    let home = TempHome::new();
    let mut header = device("fake:MSI B850 Mystic Light");
    header.name = "MSI B850 Mystic Light".into();
    header.zones[0].name = "JARGB1".into();
    header.zones[0].led_count = 0;
    header.zones[0].min_leds = 0;
    header.zones[0].max_leds = 0;
    header.zones[0].resizable = true;

    // The owner's zone sizes. They cannot be read at load, because the file is held.
    let zones_path = home.path.join(canvas_proto::config::ZONES_FILE);
    std::fs::write(&zones_path, b"the owner's zone sizes").expect("the file is written");
    let before = std::fs::read(&zones_path).expect("the file is read");
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&zones_path)
        .expect("the file is held");
    let store = canvas_daemon::storage::Store::load_from(&home.path);
    assert!(
        store.blocked.contains(canvas_proto::config::ZONES_FILE),
        "the file that could not be read is held as blocked"
    );
    // The file can be read again, but the block stands until the daemon restarts.
    drop(held);

    let engine: Arc<dyn Engine> = canvas_core::spawn(EngineSettings {
        fps: 30,
        power: canvas_proto::api::Power::Running,
        brightness: 100,
        warmth: canvas_proto::consts::WARMTH_OFF,
    });
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let adapter = FakeAdapter::default();
    *adapter.devices.lock().unwrap() = vec![header.clone()];
    let mut app = App::new(
        store,
        engine,
        Box::new(adapter),
        TOKEN.to_string(),
        "0.0.0-test".to_string(),
        tx,
    );
    app.user_effects = Arc::new(canvas_daemon::user_effects::UserEffects::with_stock(
        fake_builder(),
        &[("mine", MINE)],
    ));
    let app = Arc::new(app);
    *app.devices.write().await = vec![header.clone()];

    // The first run sizes the header. `zones.json` is blocked, so it alone is not written: the
    // sizing holds in memory and on the device, and the first run is not done (#692).
    let counts = canvas_daemon::first_run::JargbCounts {
        source: canvas_daemon::first_run::CountSource::Unknown,
        counts: vec![12],
    };
    let sizing = canvas_daemon::first_run::size_headers(&app, std::slice::from_ref(&header), &counts).await;
    assert!(!sizing.saved, "a sizing whose zones.json is blocked reported saved");
    assert_eq!(sizing.devices[0].zones[0].led_count, 12, "the header was sized in memory");

    assert_eq!(
        std::fs::read(&zones_path).expect("the file is read"),
        before,
        "zones.json is byte for byte what it was"
    );
}

/// A draft on one group keeps the capture the other groups need: the captures are set, not
/// merged, so the needs of every group the engine holds have to be in them.
#[tokio::test]
async fn a_draft_on_one_group_keeps_the_capture_the_other_groups_need() {
    let mut scenes = draft_scenes_file();
    // The right group plays the built-in effect that asks for the audio capture.
    scenes.scenes[0].groups[1].plays =
        Plays::Effect { effect: "audio_spectrum".into(), props: Props::new() };
    let rig = rig_with(scenes).await;
    assert!(rig.app.inputs.audio_needed(), "the audio effect asks for the capture");

    // The draft of the effect the left group plays: it lands on that group alone.
    let body = serde_json::json!({ "html": MINE, "props": {} });
    let (status, answer) = send(&rig, "PUT", routes::EFFECT_DRAFT, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(
        rig.app.inputs.audio_needed(),
        "the group that plays the audio effect still needs the capture"
    );
}

/// A change to a group a draft holds is saved, and the draft keeps the lights: the change
/// lands when the draft ends, because its restore applies the active scene.
#[tokio::test]
async fn a_group_brightness_during_a_draft_keeps_the_draft_on_the_lights() {
    let rig = rig_with(draft_scenes_file()).await;
    let body = serde_json::json!({ "html": UNUSED, "props": {} });
    let (status, answer) = send(&rig, "PUT", routes::EFFECT_DRAFT, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    shows(&rig.a, rgb(GREEN), "the draft is on the lights").await;

    // The brightness of the left group changes while the draft holds the lights.
    let path = route(routes::GROUP_BRIGHTNESS, &[("id", "main"), ("group", "left")]);
    let (status, answer) = send(&rig, "PUT", &path, Some(serde_json::json!({ "brightness": 20 }))).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    // The draft still holds the lights: the takeover is on, and the slot is there.
    assert!(
        !rig.app.scene.held().takeover.is_empty(),
        "the draft still holds the lights: {:?}",
        rig.app.scene.held()
    );
    assert!(rig.app.draft.snapshot().is_some(), "the draft is still the draft");
    assert_eq!(
        stored(&rig, "main").await.groups[0].brightness,
        20,
        "the change is saved"
    );

    // The draft ends: the scene comes back with the change.
    let (status, _) = send(&rig, "DELETE", routes::EFFECT_DRAFT, None).await;
    assert_eq!(status, StatusCode::OK);
    // The scene is back, and the group is at 20 %: the red of the saved effect, dimmed.
    shows(&rig.a, Rgb8::new(40, 0, 0), "the scene is back with the change").await;
    shows(&rig.b, rgb(BLUE), "the scene is back").await;
    assert_eq!(stored(&rig, "main").await.groups[0].brightness, 20, "with the change");
}

/// The same, for a change of a group's effect: the draft holds the lights until it ends.
#[tokio::test]
async fn a_group_props_change_during_a_draft_keeps_the_draft_on_the_lights() {
    let rig = rig_with(draft_scenes_file()).await;
    let body = serde_json::json!({ "html": UNUSED, "props": {} });
    let (status, answer) = send(&rig, "PUT", routes::EFFECT_DRAFT, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    shows(&rig.a, rgb(GREEN), "the draft is on the lights").await;

    let path = route(routes::GROUP_PROPS, &[("id", "main"), ("group", "left")]);
    let (status, answer) = send(&rig, "PATCH", &path, Some(serde_json::json!(color(GREEN)))).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(
        !rig.app.scene.held().takeover.is_empty(),
        "the draft still holds the lights: {:?}",
        rig.app.scene.held()
    );
    assert!(rig.app.draft.snapshot().is_some(), "the draft is still the draft");

    let (status, _) = send(&rig, "DELETE", routes::EFFECT_DRAFT, None).await;
    assert_eq!(status, StatusCode::OK);
    shows(&rig.b, rgb(BLUE), "the scene is back").await;
}

/// The same, for a light's arrangement: the scene is not rebuilt over the draft.
#[tokio::test]
async fn a_light_patch_during_a_draft_keeps_the_draft_on_the_lights() {
    let rig = rig_with(draft_scenes_file()).await;
    let body = serde_json::json!({ "html": UNUSED, "props": {} });
    let (status, answer) = send(&rig, "PUT", routes::EFFECT_DRAFT, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    shows(&rig.a, rgb(GREEN), "the draft is on the lights").await;

    let (status, answer) = send(
        &rig,
        "PATCH",
        "/api/v1/lights/fake:a%23z0",
        Some(serde_json::json!({ "reversed": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(
        !rig.app.scene.held().takeover.is_empty(),
        "the draft still holds the lights: {:?}",
        rig.app.scene.held()
    );
    assert!(rig.app.draft.snapshot().is_some(), "the draft is still the draft");

    let (status, _) = send(&rig, "DELETE", routes::EFFECT_DRAFT, None).await;
    assert_eq!(status, StatusCode::OK);
    shows(&rig.b, rgb(BLUE), "the scene is back").await;
}

/// A stack with an HTML layer is refused when the scene it would land on is at the limit: the
/// draft's own layers count, not the saved stack's.
#[tokio::test]
async fn a_stack_draft_with_an_html_layer_is_refused_when_the_scene_is_at_the_limit() {
    let mut scenes = draft_scenes_file();
    // The left group plays a stack, the right one an HTML effect: the scene is at the limit.
    scenes.scenes[0].groups[0].plays =
        Plays::Effect { effect: "stack:Html".into(), props: Props::new() };
    scenes.scenes[0].groups[1].plays =
        Plays::Effect { effect: "html:mine".into(), props: Props::new() };
    let rig = rig_with(scenes).await;
    add_third_group(&rig, "main", "html:audio").await;
    // The stack is saved first: it has no HTML layer yet.
    let stack = serde_json::json!({
        "id": "stack:Html",
        "layers": [{ "id": "l1", "name": "l1", "effect": "solid" }],
    });
    let (status, answer) = send(&rig, "PUT", "/api/v1/stacks/stack:Html", Some(stack)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    // A draft of it with an HTML layer: the scene would run three HTML groups.
    let body = serde_json::json!({
        "stack": {
            "id": "stack:Html",
            "layers": [{ "id": "l1", "name": "l1", "effect": "html:mine" }],
        },
        "epoch": "0123456789abcdef",
        "seq": 1,
        "props": {},
    });
    let (status, answer) = send(&rig, "PUT", routes::EFFECT_DRAFT, Some(body)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    let message = answer["message"].as_str().unwrap_or_default();
    assert!(message.contains("HTML"), "the refusal says why: {message}");
}

/// A stack with an HTML layer is refused when a scene that is not the active one plays it beside
/// two other HTML groups: that scene would run three when the owner sets it.
#[tokio::test]
async fn a_stack_with_an_html_layer_is_refused_when_another_scene_plays_it() {
    let mut scenes = draft_scenes_file();
    // The scene that is not active plays the stack beside two HTML effects: at the limit of two
    // once the stack has an HTML layer, it would run three.
    scenes.scenes[1].groups = vec![
        group("all", &["fake:a#z0"], "stack:Html", Props::new()),
        group("other", &["fake:b#z0"], "html:mine", Props::new()),
        group("third", &["fake:c#z0"], "html:audio", Props::new()),
    ];
    let rig = rig_with(scenes).await;
    add_third_light(&rig).await;
    let stack = serde_json::json!({
        "id": "stack:Html",
        "layers": [{ "id": "l1", "name": "l1", "effect": "html:mine" }],
    });
    let (status, answer) = send(&rig, "PUT", "/api/v1/stacks/stack:Html", Some(stack)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert!(
        answer["message"].as_str().unwrap_or_default().contains("HTML"),
        "{answer}"
    );
}

/// #917: a beat that joined a build which then failed leaves nothing on the lights, so the
/// command line, which sends no epoch, is not turned away by it.
#[tokio::test]
async fn a_failed_build_that_a_beat_joined_does_not_lock_the_command_line_out() {
    let building = Arc::new(tokio::sync::Notify::new());
    let (release, released) = std::sync::mpsc::channel::<()>();
    let released = std::sync::Mutex::new(released);
    let inner = fake_builder_with_panic(None);
    let started = building.clone();
    let builder: canvas_daemon::user_effects::Builder = Arc::new(move |id, source| {
        if source.contains("broken") {
            started.notify_one();
            let _ = released.lock().unwrap().recv_timeout(std::time::Duration::from_secs(20));
            return Err("the effect does not load".into());
        }
        inner(id, source)
    });
    let rig = rig_unstarted_with(draft_scenes_file(), &[], builder).await;
    canvas_daemon::scenes::restore_active(&rig.app).await;
    let beat = |seq: u64| {
        serde_json::json!({
            "html": "<html><body>broken</body></html>", "props": {},
            "epoch": "bbbbbbbbbbbbbbbb", "seq": seq,
        })
    };
    let router = rig.router.clone();
    let first_body = beat(1);
    let first = tokio::spawn(async move {
        send_on(&router, "PUT", routes::EFFECT_DRAFT, Some(first_body)).await
    });
    building.notified().await;
    let (status, joined) = send(&rig, "PUT", routes::EFFECT_DRAFT, Some(beat(2))).await;
    assert_eq!(status, StatusCode::OK, "{joined}");
    release.send(()).unwrap();
    let (status, failed) = first.await.unwrap();
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{failed}");

    let body = serde_json::json!({ "html": UNUSED, "props": {} });
    let (status, answer) = send(&rig, "PUT", routes::EFFECT_DRAFT, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["applied"], true, "{answer}");
    assert_eq!(answer["active"], true, "{answer}");
}

/// #917: an HTML draft the scene's HTML limit refuses is turned away before its file is built:
/// the builder runs no script for it, on the first beat or a later one.
#[tokio::test]
async fn an_html_draft_over_the_limit_is_refused_before_it_is_built() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let builds = Arc::new(AtomicUsize::new(0));
    let inner = fake_builder_with_panic(None);
    let counted = builds.clone();
    let builder: canvas_daemon::user_effects::Builder = Arc::new(move |id, source| {
        counted.fetch_add(1, Ordering::SeqCst);
        inner(id, source)
    });
    let mut scenes = draft_scenes_file();
    // The left group plays the saved effect the draft is of, the right one another HTML
    // effect, and a third group a third: the draft would run three HTML runtimes.
    scenes.scenes[0].groups[1].plays =
        Plays::Effect { effect: "html:audio".into(), props: Props::new() };
    let rig = rig_unstarted_with(scenes, &[], builder).await;
    canvas_daemon::scenes::restore_active(&rig.app).await;
    add_third_group(&rig, "main", "html:audio").await;
    let before = builds.load(Ordering::SeqCst);
    for _ in 0..2 {
        let body = serde_json::json!({ "html": MINE, "props": {} });
        let (status, answer) = send(&rig, "PUT", routes::EFFECT_DRAFT, Some(body)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        let message = answer["message"].as_str().unwrap_or_default();
        assert!(message.contains("HTML"), "the limit refusal is the answer: {message}");
    }
    assert_eq!(
        builds.load(Ordering::SeqCst),
        before,
        "a refused draft built nothing, so no beat runs its scripts"
    );
    assert!(rig.app.draft.snapshot().is_none(), "no draft is on the lights");
}

/// A scene that would run more HTML groups than a scene may is refused before it is set.
#[tokio::test]
async fn setting_a_scene_that_runs_too_many_html_groups_is_refused() {
    let mut scenes = draft_scenes_file();
    // The scene that is not active runs three HTML groups.
    scenes.scenes[1].groups = vec![
        group("all", &["fake:a#z0"], "html:mine", Props::new()),
        group("other", &["fake:b#z0"], "html:audio", Props::new()),
        group("third", &["fake:c#z0"], "html:more", Props::new()),
    ];
    let rig = rig_with(scenes).await;
    add_third_light(&rig).await;
    let (status, answer) = send(&rig, "PUT", routes::SCENE_ACTIVE, Some(serde_json::json!({ "id": "other" }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    let message = answer["message"].as_str().unwrap_or_default();
    assert!(message.contains(HTML_LIMIT_SENTENCE), "the daemon's sentence: {message}");
    assert_eq!(rig.app.store.read().await.scenes.active, "main", "the scene did not change");
}

/// A takeover that moves to a group of the scene goes on the whole scene again: the groups
/// whose effect cannot be built are dark, and the daemon says so.
#[tokio::test]
async fn a_re_land_records_the_group_whose_effect_could_not_be_built() {
    let mut scenes = draft_scenes_file();
    // The right group plays an effect that is not there.
    scenes.scenes[0].groups[1].plays =
        Plays::Effect { effect: "no-such-effect".into(), props: Props::new() };
    let rig = rig_with(scenes).await;
    // The first draft lands on the takeover group.
    let body = serde_json::json!({ "html": UNUSED, "props": {} });
    let (status, answer) = send(&rig, "PUT", routes::EFFECT_DRAFT, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    // The next draft lands on a group of the scene: the whole scene goes on again.
    let body = serde_json::json!({ "html": MINE, "props": {} });
    let (status, answer) = send(&rig, "PUT", routes::EFFECT_DRAFT, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let failures = rig.app.scene.failures();
    assert!(failures.contains_key("right"), "the group that could not be built is named: {failures:?}");
    // What landed: the scene's groups, with the takeover on the one the draft landed on.
    let held = rig.app.scene.held();
    assert_eq!(held.groups, vec!["left".to_string(), "right".to_string()]);
    assert_eq!(held.takeover, vec!["left".to_string()]);
}

/// The scenes the takeover tests use: the left group plays the saved effect (the draft's
/// target), the right one the built-in effect that asks for the audio capture.
fn takeover_scenes_file() -> ScenesFile {
    let mut scenes = draft_scenes_file();
    scenes.scenes[0].groups[1].plays =
        Plays::Effect { effect: "audio_spectrum".into(), props: Props::new() };
    scenes
}

/// A draft on the group of the scene that plays the saved effect: the takeover lands on that
/// group, not on the takeover group of every light.
async fn draft_on_a_scene_group(rig: &Rig) {
    let body = serde_json::json!({ "html": MINE, "props": {} });
    let (status, answer) = send(rig, "PUT", routes::EFFECT_DRAFT, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    shows(&rig.a, rgb(GREEN), "the draft is on the group that plays its effect").await;
    assert_eq!(
        rig.app.scene.held().takeover,
        vec!["left".to_string()],
        "the draft took that group over"
    );
}

/// The needs of a scene: what every group of it needs from the screen and the audio capture.
///
/// This is what the daemon's `needs_of(scene)` says about a scene, worked out here so the test
/// does not depend on the daemon's own helper to check the daemon's own helper.
fn scene_needs(rig: &Rig, scene: &Scene) -> canvas_proto::InputNeeds {
    let mut needs = canvas_proto::InputNeeds::default();
    for group in &scene.groups {
        let Plays::Effect { effect, .. } = &group.plays else { continue };
        let Some(schema) = canvas_daemon::api::effects::find_schema(
            &rig.app.user_effects,
            &rig.app.stacks,
            &rig.app.patterns,
            effect,
        ) else {
            continue;
        };
        needs.screen |= schema.needs.screen;
        needs.audio |= schema.needs.audio;
    }
    needs
}

/// After a route that ended the draft: the group the draft was on plays the scene's effect
/// again, the draft is gone, the takeover is over, and the captures are the scene's.
async fn assert_the_draft_ended(rig: &Rig) {
    shows(&rig.a, rgb(RED), "the scene's effect plays on the group the draft held").await;
    assert!(rig.app.draft.snapshot().is_none(), "the draft is gone");
    assert!(rig.app.scene.held().takeover.is_empty(), "the takeover is over");
    let scene = stored(rig, "main").await;
    let needs = scene_needs(rig, &scene);
    assert_eq!(
        rig.app.inputs.audio_needed(),
        needs.audio,
        "the capture is the one the scene's groups need"
    );
}

/// A save that changes another group ends the draft on the engine: the group the draft was on
/// plays the scene's effect again.
#[tokio::test]
async fn a_scene_put_over_a_draft_ends_the_draft_on_the_engine() {
    let rig = rig_with(takeover_scenes_file()).await;
    draft_on_a_scene_group(&rig).await;

    // The save changes only the other group.
    let mut scene = stored(&rig, "main").await;
    scene.groups[1].brightness = 20;
    let body = serde_json::to_value(ScenePut { scene, expected_rev: 1, dry_run: false }).unwrap();
    let (status, answer) =
        send(&rig, "PUT", &route(routes::SCENE, &[("id", "main")]), Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_the_draft_ended(&rig).await;
}

/// An activation of another group ends the draft on the engine.
#[tokio::test]
async fn an_activation_over_a_draft_ends_the_draft_on_the_engine() {
    let rig = rig_with(takeover_scenes_file()).await;
    draft_on_a_scene_group(&rig).await;

    let body = serde_json::json!({ "props": {}, "preset": null, "groups": ["right"] });
    let (status, answer) = send(
        &rig,
        "POST",
        &routes::EFFECT_ACTIVATE.replace("{id}", "solid"),
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_the_draft_ended(&rig).await;
}

/// An activation that changes nothing ends the draft on the engine too.
#[tokio::test]
async fn an_activation_that_changes_nothing_ends_the_draft_on_the_engine() {
    let rig = rig_with(takeover_scenes_file()).await;
    draft_on_a_scene_group(&rig).await;

    // The same effect on the same group, with the same values: nothing changes.
    let body = serde_json::json!({ "props": {}, "preset": null, "groups": ["left"] });
    let (status, answer) = send(
        &rig,
        "POST",
        &routes::EFFECT_ACTIVATE.replace("{id}", "html:mine"),
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_the_draft_ended(&rig).await;
}

/// The legacy layout switch ends the draft on the engine: the scene plays, and the captures
/// are the ones the scene's groups need.
#[tokio::test]
async fn a_change_to_the_group_the_draft_holds_leaves_the_draft_alone() {
    let rig = rig_with(takeover_scenes_file()).await;
    draft_on_a_scene_group(&rig).await;

    // The props of the group the draft is on.
    let path = route(routes::GROUP_PROPS, &[("id", "main"), ("group", "left")]);
    let (status, answer) = send(&rig, "PATCH", &path, Some(serde_json::json!(color(GREEN)))).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        rig.app.scene.held().takeover,
        vec!["left".to_string()],
        "the draft still holds the group"
    );
    assert!(rig.app.draft.snapshot().is_some(), "the draft is still the draft");
}

/// A takeover whose build fails leaves the engine and the failures it had: the partial map of
/// the failed build is not written over them.
#[tokio::test]
async fn a_failed_takeover_leaves_the_failures_it_had() {
    let mut scenes = takeover_scenes_file();
    // The right group plays an effect that is not there: it is dark, and the API says so.
    scenes.scenes[0].groups[1].plays =
        Plays::Effect { effect: "not_an_effect".into(), props: Props::new() };
    let rig = rig_with(scenes).await;
    let before = rig.app.scene.failures();
    assert!(before.contains_key("right"), "the dark group is named: {before:?}");

    // A draft of an effect nobody saved: it holds the takeover group, so the takeover that
    // follows lands on a group of the scene and the whole scene goes on again.
    let body = serde_json::json!({ "html": UNUSED, "props": {} });
    let (status, answer) = send(&rig, "PUT", routes::EFFECT_DRAFT, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    // The takeover's build fails: nothing lands, and the failures are the ones the engine had.
    let builder: canvas_daemon::scenes::EffectBuilder =
        Arc::new(|_group| Err("the effect could not be built".to_string()));
    let error =
        canvas_daemon::scenes::apply_takeover(&rig.app, "html:mine", &Props::new(), None, builder)
            .await;
    assert!(error.is_err(), "the takeover failed: {error:?}");
    assert_eq!(rig.app.scene.failures(), before, "the failures are the ones the engine had");
}

/// The onboarding greeting holds the lights: a takeover with no draft behind it.
async fn greeting_on_the_lights(rig: &Rig) {
    let body = serde_json::json!({ "props": {}, "preset": null });
    let (status, answer) = send(
        rig,
        "POST",
        &routes::EFFECT_ACTIVATE.replace("{id}", "onboard-hello"),
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        rig.app.scene.held().takeover,
        vec!["takeover".to_string()],
        "the greeting holds the lights"
    );
}

/// After a route that ended the greeting: the takeover is over.
async fn assert_the_greeting_ended(rig: &Rig) {
    assert!(rig.app.scene.held().takeover.is_empty(), "the takeover is over");
}

/// An activation ends the greeting on the engine: the scene plays again.
#[tokio::test]
async fn an_activation_ends_the_greeting_on_the_engine() {
    let rig = rig_with(draft_scenes_file()).await;
    greeting_on_the_lights(&rig).await;

    let body = serde_json::json!({
        "props": { "color": { "type": "color", "value": "#ff00ff" } },
        "preset": null,
        "groups": ["left"],
    });
    let (status, answer) = send(
        &rig,
        "POST",
        &routes::EFFECT_ACTIVATE.replace("{id}", "solid"),
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_the_greeting_ended(&rig).await;
    shows(&rig.a, rgb(MAGENTA), "the group plays the effect it was given").await;
}

/// A scene save ends the greeting on the engine: the scene plays again.
#[tokio::test]
async fn a_scene_save_ends_the_greeting_on_the_engine() {
    let rig = rig_with(draft_scenes_file()).await;
    greeting_on_the_lights(&rig).await;

    let mut scene = stored(&rig, "main").await;
    scene.groups[1].brightness = 20;
    let body = serde_json::to_value(ScenePut { scene, expected_rev: 1, dry_run: false }).unwrap();
    let (status, answer) =
        send(&rig, "PUT", &route(routes::SCENE, &[("id", "main")]), Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_the_greeting_ended(&rig).await;
    shows(&rig.a, rgb(RED), "the scene's effect plays again").await;
}

/// A layout switch ends the greeting on the engine: the scene plays again.
#[tokio::test]
async fn a_failed_activation_after_a_draft_puts_the_scene_back() {
    let rig = rig_with(draft_scenes_file()).await;
    // A draft holds the lights.
    let body = serde_json::json!({ "html": MINE, "props": {} });
    let (status, answer) = send(&rig, "PUT", routes::EFFECT_DRAFT, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(!rig.app.scene.held().takeover.is_empty(), "the draft holds the lights");

    // The store cannot write the scenes: the save fails.
    std::fs::create_dir_all(rig.home.path.join("scenes.json")).expect("the scenes file is blocked");

    // The activation ends the draft and then fails to save the scene.
    let body = serde_json::json!({ "props": {}, "preset": null, "groups": ["left"] });
    let (status, answer) = send(
        &rig,
        "POST",
        &routes::EFFECT_ACTIVATE.replace("{id}", "solid"),
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{answer}");

    // The scene is back on the lights and the takeover is over.
    assert!(rig.app.scene.held().takeover.is_empty(), "the takeover is over");
    shows(&rig.a, rgb(RED), "the scene's effect plays again").await;
}

/// A route that goes away after the guard ended the takeover still ends it on the engine: the
/// guard's drop puts the scene back on the lights.
#[tokio::test]
async fn a_route_that_goes_away_ends_the_takeover_on_the_engine() {
    let rig = rig_with(draft_scenes_file()).await;
    // A draft holds the lights.
    let body = serde_json::json!({ "html": MINE, "props": {} });
    let (status, answer) = send(&rig, "PUT", routes::EFFECT_DRAFT, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(!rig.app.scene.held().takeover.is_empty(), "the draft holds the lights");

    // The client goes away: the request is dropped at the first await it cannot finish, which
    // is the apply's build, after the guard took the takeover.
    let dropped = tokio::time::timeout(
        Duration::ZERO,
        send_on(
            &rig.router,
            "POST",
            &routes::EFFECT_ACTIVATE.replace("{id}", "solid"),
            Some(serde_json::json!({
                "props": { "color": { "type": "color", "value": "#ff00ff" } },
                "preset": null,
                "groups": ["left"],
            })),
        ),
    )
    .await;
    assert!(dropped.is_err(), "the request was dropped");
    assert!(!rig.app.draft.is_active(), "the guard was taken before the drop");

    // The guard's drop put the scene back on the lights: the takeover is over.
    wait_until(|| rig.app.scene.held().takeover.is_empty()).await;
    shows(&rig.a, rgb(MAGENTA), "the scene plays the effect it was given").await;
}

/// A panic between the guard and the answer still ends the takeover on the engine: the guard's
/// drop puts the scene back on the lights.
#[tokio::test]
async fn a_panic_after_the_guard_ends_the_takeover_on_the_engine() {
    let rig = rig_with(draft_scenes_file()).await;
    // A draft holds the lights.
    let body = serde_json::json!({ "html": MINE, "props": {} });
    let (status, answer) = send(&rig, "PUT", routes::EFFECT_DRAFT, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(!rig.app.scene.held().takeover.is_empty(), "the draft holds the lights");

    // A route that takes the guard and then panics: the guard is dropped with the debt unpaid.
    let app = rig.app.clone();
    let task = tokio::spawn(async move {
        let _replace = canvas_daemon::draft::hold_for_replace(&app).await;
        panic!("the route panicked after the guard");
    });
    assert!(task.await.is_err(), "the task panicked");

    // The guard's drop put the scene back on the lights: the takeover is over.
    wait_until(|| rig.app.scene.held().takeover.is_empty()).await;
    shows(&rig.a, rgb(RED), "the scene's effect plays again").await;
}

/// A takeover that lands while the guard's debt is unpaid is not put over by the guard's
/// apply: the new takeover holds the lights, and its own end puts the scene back.
#[tokio::test]
async fn a_new_takeover_is_not_put_over_by_the_dropped_guard() {
    let rig = rig_with(draft_scenes_file()).await;
    // A draft holds the lights.
    let body = serde_json::json!({ "html": MINE, "props": {} });
    let (status, answer) = send(&rig, "PUT", routes::EFFECT_DRAFT, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(!rig.app.scene.held().takeover.is_empty(), "the draft holds the lights");

    // A route that takes the guard and then waits: the gate is held, and the guard is dropped
    // when the route goes away.
    let app = rig.app.clone();
    let route = tokio::spawn(async move {
        let _replace = canvas_daemon::draft::hold_for_replace(&app).await;
        std::future::pending::<()>().await;
    });
    // The guard was taken: the draft is gone.
    wait_until(|| !rig.app.draft.is_active()).await;

    // A new takeover lands while the route still holds the gate: the guard's apply must not
    // put the scene over it. The takeover's effect is a draft's, so the lights show green.
    let user = fake_builder();
    let builder: canvas_daemon::scenes::EffectBuilder =
        Arc::new(move |_group| user("draft:new", ""));
    let target = canvas_daemon::scenes::apply_takeover(
        &rig.app,
        "draft:new",
        &Props::new(),
        None,
        builder,
    )
    .await
    .expect("the takeover lands");
    assert_eq!(target, vec!["takeover".to_string()]);

    // The route goes away: the guard is dropped with the debt unpaid.
    route.abort();

    // The new takeover still holds the lights: the guard's apply did not put the scene over it.
    wait_until(|| rig.app.scene.held().takeover == vec!["takeover".to_string()]).await;
    shows(&rig.a, rgb(GREEN), "the new takeover is on the lights").await;
}

/// Waits for a state, without reading a verdict off a clock. Returns false at the deadline.
async fn eventually(check: impl Fn() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if check() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    false
}

/// Deleting the effect a group plays re-applies the active scene. A takeover that lands in that
/// apply's window must survive it: the apply ends by clearing the takeover flag, so an apply
/// that runs with the gate free forgets a takeover that landed under the gate (#500).
///
/// The apply is parked at a user effect's builder with a std condvar (no sleep): the takeover
/// then lands under the real draft gate while the apply is in flight. On the buggy code the gate
/// is free at the park, the takeover lands inside the window and the apply clears it. With the
/// fix the delete holds the gate across its apply, so the takeover waits for the delete and is
/// left alone.
#[tokio::test]
async fn deleting_an_effect_keeps_a_takeover_that_lands_during_the_apply() {
    // The left group plays the effect we delete; the right one plays a user effect whose build
    // we park, so the delete's apply stops at a deterministic point inside its window.
    let mut scenes = draft_scenes_file();
    scenes.scenes[0].groups[1] = group("right", &["fake:b#z0"], "html:keep", Props::new());

    let reached = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let armed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let go = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let (reached_park, armed_park, go_park) = (reached.clone(), armed.clone(), go.clone());
    let builder: canvas_daemon::user_effects::Builder = Arc::new(move |id: &str, _source: &str| {
        if id == "html:keep" && armed_park.load(std::sync::atomic::Ordering::SeqCst) {
            reached_park.store(true, std::sync::atomic::Ordering::SeqCst);
            let (lock, cvar) = &*go_park;
            let mut released = lock.lock().unwrap_or_else(|e| e.into_inner());
            while !*released {
                released = cvar.wait(released).unwrap_or_else(|e| e.into_inner());
            }
            armed_park.store(false, std::sync::atomic::Ordering::SeqCst);
        }
        let colour = if id.starts_with("draft:") { rgb(GREEN) } else { rgb(RED) };
        let schema = PropertySchema {
            id: id.to_string(),
            name: id.to_string(),
            description: String::new(),
            needs: Default::default(),
            properties: Vec::new(),
            presets: Vec::new(),
            thumbnail: None,
        };
        Ok(Box::new(Solid { colour, schema, panic: None }) as Box<dyn Effect>)
    });

    let rig = rig_unstarted_with(scenes, &[("mine.html", MINE), ("keep.html", MINE)], builder).await;
    canvas_daemon::scenes::restore_active(&rig.app).await;
    // Arm the park for the delete's apply only.
    armed.store(true, std::sync::atomic::Ordering::SeqCst);

    let delete = tokio::spawn({
        let router = rig.router.clone();
        // The left group plays html:mine, so the delete carries the API's force flag.
        async move { send_on(&router, "DELETE", "/api/v1/effects/html:mine?force=true", None).await }
    });
    // The delete's apply is in flight, parked at html:keep.
    assert!(
        eventually(|| reached.load(std::sync::atomic::Ordering::SeqCst)).await,
        "the delete's apply never reached the park"
    );
    // On the buggy code the gate is free here; with the fix the delete holds it across the apply.
    let gate_held = rig.app.draft.gate().try_lock().is_err();

    // Land a takeover the way the product does: under the draft gate, with a green effect.
    let takeover = tokio::spawn({
        let app = rig.app.clone();
        async move {
            let _gate = app.draft.gate().lock().await;
            let build: canvas_daemon::scenes::EffectBuilder = Arc::new(|_group| {
                let schema = PropertySchema {
                    id: "draft:new".to_string(),
                    name: "draft:new".to_string(),
                    description: String::new(),
                    needs: Default::default(),
                    properties: Vec::new(),
                    presets: Vec::new(),
                    thumbnail: None,
                };
                Ok(Box::new(Solid { colour: rgb(GREEN), schema, panic: None }) as Box<dyn Effect>)
            });
            canvas_daemon::scenes::apply_takeover(&app, "draft:new", &Props::new(), None, build).await
        }
    });

    if !gate_held {
        // The gate was free, so the takeover lands inside the apply's window. Let it land
        // before the apply finishes, which is what clears the flag on the old code.
        assert!(
            eventually(|| rig.app.scene.is_taken_over()).await,
            "the takeover could not land with the gate free"
        );
    }

    // Let the delete's apply finish.
    {
        let (lock, cvar) = &*go;
        *lock.lock().unwrap_or_else(|e| e.into_inner()) = true;
        cvar.notify_one();
    }
    let (status, _) = delete.await.expect("the delete task ends");
    assert_eq!(status, StatusCode::OK, "the effect was deleted");
    takeover.await.expect("the takeover task ends").expect("the takeover lands");

    // The takeover still holds the lights: the delete's apply did not clear its flag.
    assert!(
        eventually(|| rig.app.scene.is_taken_over()).await,
        "the takeover was dropped by the delete's apply"
    );
    shows(&rig.a, rgb(GREEN), "the takeover is still on the lights").await;
}

/// The legacy path (no scene on the lights): an activation whose effect cannot start answers
/// the error and says so in the log, the way the layout route does.
#[tokio::test]
async fn an_activation_that_cannot_start_answers_the_error() {
    let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    // The rig before start-up, on a scene of one group: no scene is on the lights yet.
    let mut scenes = draft_scenes_file();
    scenes.active = "other".into();
    let rig = rig_unstarted_with(
        scenes,
        &[],
        fake_builder_with_panic(Some(Arc::clone(&flag))),
    )
    .await;
    // The effect is found (its schema was built with the rig) and cannot be built any more.
    flag.store(true, std::sync::atomic::Ordering::SeqCst);

    let (status, answer) = send(
        &rig,
        "POST",
        &routes::EFFECT_ACTIVATE.replace("{id}", "html:mine"),
        Some(serde_json::json!({ "props": {}, "preset": null, "groups": ["all"] })),
    )
    .await;
    // The activation itself lands (the scene is saved with the effect on `right`); the group
    // whose effect cannot be built is dark and named, never silently black. (The warn is
    // logged from the build's blocking thread, where a test's scoped subscriber cannot see it.)
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(
        rig.app.scene.failures().get("all").is_some_and(|why| !why.is_empty()),
        "the group is reported failed: {:?}",
        rig.app.scene.failures()
    );
}

// ---------------------------------------------------------------- one group

#[tokio::test]
async fn patch_group_props_changes_one_group_only() {
    let rig = rig().await;
    shows(&rig.a, rgb(RED), "before").await;
    let path = route(routes::GROUP_PROPS, &[("id", "main"), ("group", "left")]);
    let body = serde_json::to_value(color(GREEN)).unwrap();
    let (status, answer) = send(&rig, "PATCH", &path, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let scene = scene_of(answer);
    assert_eq!(scene.rev, 2, "saved: rev + 1");
    assert_eq!(scene.groups[0].plays, Plays::Effect { effect: "solid".into(), props: color(GREEN) });
    assert_eq!(scene.groups[1], stored(&rig, "main").await.groups[1], "the other group is as it was");
    shows(&rig.a, rgb(GREEN), "the patched group").await;
    shows(&rig.b, rgb(BLUE), "the other group").await;
    let on_disk: ScenesFile =
        serde_json::from_slice(&std::fs::read(rig.home.path.join("scenes.json")).unwrap()).unwrap();
    assert_eq!(on_disk.scenes[0].rev, 2);

    let (status, _) = send(&rig, "PATCH", &route(routes::GROUP_PROPS, &[("id", "main"), ("group", "zz")]), Some(serde_json::json!({}))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn put_group_brightness_saves_bumps_rev_and_answers_the_scene() {
    let rig = rig().await;
    let path = route(routes::GROUP_BRIGHTNESS, &[("id", "main"), ("group", "left")]);
    let (status, answer) = send(&rig, "PUT", &path, Some(serde_json::json!({ "brightness": 50 }))).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let scene = scene_of(answer);
    assert_eq!((scene.rev, scene.groups[0].brightness, scene.groups[1].brightness), (2, 50, 100));
    // 200 at half brightness is 100, give or take a rounding step.
    let start = Instant::now();
    loop {
        let r = rig.a.last().map(|f| f[0].r);
        if r.is_some_and(|r| (99..=101).contains(&r)) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "group A never dimmed: {r:?}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    shows(&rig.b, rgb(BLUE), "the other group").await;
    let (status, _) = send(&rig, "PUT", &path, Some(serde_json::json!({ "brightness": 101 }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(stored(&rig, "main").await.rev, 2, "a refused value changes nothing");
}

// ---------------------------------------------------------------- playing an effect

#[tokio::test]
async fn activate_with_no_groups_plays_on_every_group() {
    let rig = rig().await;
    let body = serde_json::json!({ "props": serde_json::to_value(color((0, 150, 150))).unwrap() });
    let (status, answer) = send(&rig, "POST", &route(routes::EFFECT_ACTIVATE, &[("id", "solid")]), Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    shows(&rig.a, rgb((0, 150, 150)), "A").await;
    shows(&rig.b, rgb((0, 150, 150)), "B").await;
    let scene = stored(&rig, "main").await;
    assert_eq!(scene.rev, 2);
    assert!(scene.groups.iter().all(|g| matches!(&g.plays, Plays::Effect { effect, props } if effect == "solid" && *props == color((0, 150, 150)))));
}

#[tokio::test]
async fn activate_with_a_group_plays_only_there() {
    let rig = rig().await;
    let body = serde_json::json!({
        "props": serde_json::to_value(color(GREEN)).unwrap(),
        "groups": ["RIGHT"],
    });
    let (status, answer) = send(&rig, "POST", &route(routes::EFFECT_ACTIVATE, &[("id", "solid")]), Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    shows(&rig.b, rgb(GREEN), "the named group").await;
    shows(&rig.a, rgb(RED), "the other group").await;
    let scene = stored(&rig, "main").await;
    assert_eq!(scene.groups[0].plays, Plays::Effect { effect: "solid".into(), props: color(RED) });

    let body = serde_json::json!({ "groups": ["nobody"] });
    let (status, _) = send(&rig, "POST", &route(routes::EFFECT_ACTIVATE, &[("id", "solid")]), Some(body)).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "a group name the scene does not have");
}

#[tokio::test]
async fn effect_defaults_do_not_touch_a_playing_group() {
    let rig = rig().await;
    let path = route(routes::EFFECT_DEFAULTS, &[("id", "solid")]);
    let (status, answer) = send(&rig, "PATCH", &path, Some(serde_json::to_value(color(GREEN)).unwrap())).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let saved = rig.app.store.read().await.effects.saved.get("solid").cloned().expect("starting values are kept");
    assert_eq!(saved.get("color"), Some(&PropValue::Color(rgb(GREEN))));
    let on_disk = std::fs::read_to_string(rig.home.path.join("effects.json")).unwrap();
    assert!(on_disk.contains("solid"), "{on_disk}");
    let main = stored(&rig, "main").await;
    assert_eq!(main.rev, 1, "no scene changed");
    assert_eq!(main.groups[0].plays, Plays::Effect { effect: "solid".into(), props: color(RED) });
    shows(&rig.a, rgb(RED), "the playing group keeps its own values").await;
    let (status, _) = send(&rig, "PATCH", &route(routes::EFFECT_DEFAULTS, &[("id", "no-such-effect")]), Some(serde_json::json!({}))).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

// ---------------------------------------------------------------- one group fails, the rest run

/// Review Focus 3: a group names an effect that no longer exists.
#[tokio::test]
async fn missing_effect_darkens_only_its_group() {
    let mut scenes = scenes_file();
    scenes.scenes[0].groups[0].plays = Plays::Effect { effect: "html:deleted".into(), props: Props::new() };
    let rig = rig_with(scenes).await;
    shows(&rig.a, Rgb8::BLACK, "the group with no effect is dark").await;
    shows(&rig.b, rgb(BLUE), "the other group runs").await;
    let (status, body) = send(&rig, "GET", routes::SCENES, None).await;
    assert_eq!(status, StatusCode::OK);
    let list: ScenesResponse = serde_json::from_value(body).unwrap();
    let left = list.group_states.iter().find(|g| g.id == "left").unwrap();
    let right = list.group_states.iter().find(|g| g.id == "right").unwrap();
    assert!(left.failed.as_deref().is_some_and(|why| why.contains("deleted")), "names the cause: {left:?}");
    assert_eq!(right.failed, None);
}

/// Task 3's planner skips a member that names no light; the daemon hands it through.
#[tokio::test]
async fn a_member_naming_no_light_is_skipped_and_the_rest_light() {
    let mut scenes = scenes_file();
    scenes.scenes[0].groups[0].members = vec!["fake:gone#z9".into(), "fake:a#z0".into()];
    let rig = rig_with(scenes).await;
    shows(&rig.a, rgb(RED), "the real member").await;
    shows(&rig.b, rgb(BLUE), "the other group").await;
}

// ---------------------------------------------------------------- flash

#[tokio::test]
async fn flash_lights_the_named_lights_and_blacks_the_rest_then_restores() {
    let rig = rig().await;
    let (tx_a, mut rx_a) = tokio::sync::watch::channel(Vec::new());
    let (tx_b, mut rx_b) = tokio::sync::watch::channel(Vec::new());
    rig.app.identify.register(DeviceId(A.into()), tx_a);
    rig.app.identify.register(DeviceId(B.into()), tx_b);

    let body = serde_json::json!({ "lights": ["fake:a#z0"], "stop": false });
    let (status, answer) = send(&rig, "POST", routes::LIGHTS_FLASH, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(rig.app.identify.is_active(), "the override holds the lights");
    let a = rx_a.borrow_and_update().clone();
    let b = rx_b.borrow_and_update().clone();
    assert_eq!(a, vec![Rgb8::WHITE; LEDS as usize], "the named light is white");
    assert_eq!(b, vec![Rgb8::BLACK; LEDS as usize], "everything else is black");

    // Several lights at once.
    let body = serde_json::json!({ "lights": ["fake:a#z0", "fake:b#z0"], "stop": false });
    let (status, _) = send(&rig, "POST", routes::LIGHTS_FLASH, Some(body)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rx_a.borrow_and_update().clone(), vec![Rgb8::WHITE; LEDS as usize]);
    assert_eq!(rx_b.borrow_and_update().clone(), vec![Rgb8::WHITE; LEDS as usize]);

    // An id that names no light is a 404.
    let body = serde_json::json!({ "lights": ["fake:nope#z0"] });
    let (status, _) = send(&rig, "POST", routes::LIGHTS_FLASH, Some(body)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Stop restores the normal frames: the device sinks show the scene again, in frames that came
    // after the stop (the flag alone proves nothing about the lights).
    let (a_seen, b_seen) = (rig.a.seen(), rig.b.seen());
    let (status, _) = send(&rig, "POST", routes::LIGHTS_FLASH, Some(serde_json::json!({ "stop": true }))).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!rig.app.identify.is_active(), "the override is released");
    shows_after(&rig.a, a_seen, rgb(RED), "A after the flash").await;
    shows_after(&rig.b, b_seen, rgb(BLUE), "B after the flash").await;
    // Silence past the watchdog restores too.

    let body = serde_json::json!({ "lights": ["fake:b#z0"] });
    send(&rig, "POST", routes::LIGHTS_FLASH, Some(body)).await;
    assert!(rig.app.identify.is_active());
    let devices = rig.app.devices.read().await.clone();
    let later = Instant::now() + canvas_daemon::identify::WATCHDOG;
    assert_eq!(rig.app.identify.tick(later, &devices), canvas_daemon::identify::Tick::Expired);
    assert!(!rig.app.identify.is_active(), "the watchdog ends it");
}

// ---------------------------------------------------------------- the daemon follows the devices

#[tokio::test]
async fn a_device_list_puts_the_daemon_in_scene_mode() {
    let rig = rig().await;
    assert!(rig.app.scene.is_on(), "apply_active puts the engine in scene mode");
    let app = Arc::clone(&rig.app);
    no_first_run(&app);
    // The list arrives again (a rescan): the scene is applied to it, and the legacy layout path
    // does not take the engine back out of scene mode.
    canvas_daemon::device_sync::apply_devices(&app, vec![device(A), device(B)]).await;
    assert_eq!(
        rig.app.engine.group_states().iter().map(|g| g.id.as_str()).collect::<Vec<_>>(),
        ["left", "right"],
        "the engine still runs the scene"
    );
    // `apply_devices` gave each device its own writer sink; put the recorders back on top.
    let (a, b) = (Arc::new(Rec::default()), Arc::new(Rec::default()));
    rig.app.engine.add_sink(DeviceId(A.into()), a.clone());
    rig.app.engine.add_sink(DeviceId(B.into()), b.clone());
    shows(&a, rgb(RED), "A").await;
    shows(&b, rgb(BLUE), "B").await;
}

// ---------------------------------------------------------------- the migration wait (Task 5 left it UNKNOWN)

fn placed(id: &str, x: f32) -> canvas_proto::layout::PlacedZone {
    use canvas_proto::layout::{PlacedZone, ZoneShape};
    PlacedZone {
        device_id: DeviceId(id.to_string()),
        zone_index: 0,
        x,
        y: 0.0,
        width: 160.0,
        height: 200.0,
        rotation_deg: 0.0,
        reversed: false,
        visible: true,
        shape: ZoneShape::Auto,
        label: None,
        leds: None,
        part: None,
        locked: false,
    }
}

/// `apply_devices` with a device the layouts place missing from the list: the migration waits, the
/// timer fires 60 s after the first list on tokio's paused clock, and `lights.json` and
/// `scenes.json` are written from the layouts and the devices present.
#[tokio::test(start_paused = true)]
async fn the_wait_timer_writes_the_scenes_when_a_placed_device_never_arrives() {
    let (app, _router, home, layouts) = held_app().await;

    no_first_run(&app);
    canvas_daemon::device_sync::apply_devices(&app, vec![device(A)]).await;
    assert!(app.store.read().await.scenes_pending.is_some(), "fake:gone is placed and absent: it waits");
    assert!(!home.path.join("scenes.json").exists() && !home.path.join("lights.json").exists());

    // The wait is 60 s (SCENES_DEVICE_WAIT) and the timer adds 50 ms: at 59 s the scenes are still
    // held, at 61 s they are written, with the devices present.
    assert_eq!(canvas_daemon::storage::SCENES_DEVICE_WAIT, Duration::from_secs(60));
    tokio::time::sleep(Duration::from_secs(59)).await;
    assert!(app.store.read().await.scenes_pending.is_some(), "59 s in, still waiting");
    assert!(!home.path.join("scenes.json").exists());
    tokio::time::sleep(Duration::from_secs(2)).await;
    let store = app.store.read().await;
    assert!(store.scenes_pending.is_none(), "the timer wrote the scenes");
    assert!(home.path.join("scenes.json").exists() && home.path.join("lights.json").exists());
    let ids: Vec<&str> = store.lights.lights.iter().map(|l| l.id.as_str()).collect();
    assert!(ids.contains(&"fake:a#z0") && ids.contains(&"fake:gone#z0"), "{ids:?}");
    let scene = canvas_daemon::scenes::active_scene(&store.scenes);
    assert_eq!(scene.name, "Desk");
    assert!(layouts_file_untouched(&home, &layouts));
}

fn layouts_file_untouched(home: &TempHome, layouts: &canvas_proto::config::LayoutsFile) -> bool {
    std::fs::read(home.path.join("layouts.json")).unwrap() == serde_json::to_vec(layouts).unwrap()
}

// ---------------------------------------------------------------- the lights API follows the engine

/// `PATCH /lights/{id}` (the lights builder's route) re-applies the scene: reversing the light
/// that plays a static left-to-right gradient puts the blue end first.
#[tokio::test]
async fn light_patch_renames_and_sets_ring_and_the_engine_follows() {
    let mut props = Props::new();
    props.insert("color1".into(), PropValue::Color(Rgb8::new(255, 0, 0)));
    props.insert("color2".into(), PropValue::Color(Rgb8::new(0, 0, 255)));
    props.insert("angle".into(), PropValue::Angle(0.0));
    props.insert("scroll_speed".into(), PropValue::Number(0.0));
    let mut scenes = scenes_file();
    scenes.scenes[0].groups = vec![group("solo", &["fake:a#z0"], "gradient", props)];
    let rig = rig_with(scenes).await;

    let start = Instant::now();
    let first = |rig: &Rig| rig.a.last().filter(|f| f.len() == LEDS as usize).map(|f| (f[0], f[f.len() - 1]));
    loop {
        if first(&rig).is_some_and(|(head, tail)| head.r > head.b && tail.b > tail.r) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "the gradient never ran red to blue: {:?}", first(&rig));
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    let path = route(routes::LIGHT, &[("id", "fake:a%23z0")]);
    let body = serde_json::json!({ "name": "Desk strip", "reversed": true });
    let (status, answer) = send(&rig, "PATCH", &path, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["label"], "Desk strip");
    let stored = rig.app.store.read().await.lights.lights[0].clone();
    assert_eq!((stored.name.as_deref(), stored.reversed), (Some("Desk strip"), true));
    let start = Instant::now();
    loop {
        if first(&rig).is_some_and(|(head, tail)| head.b > head.r && tail.r > tail.b) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "the engine never followed the patch: {:?}", first(&rig));
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    // A ring reads the gradient round a circle. LED j sits 30 degrees * j clockwise from the top,
    // and the gradient depends on x alone, so the 12 LEDs fall into 7 colours by their x: the two
    // that share a side, top and bottom, the left and right extremes. The classes below are those
    // from the left (LED 9) to the right (LED 3); each class is one colour, and the colour runs
    // from red to blue across them.
    let (status, _) = send(&rig, "PATCH", &path, Some(serde_json::json!({ "arrangement": "ring", "reversed": false }))).await;
    assert_eq!(status, StatusCode::OK);
    let start = Instant::now();
    let ring = loop {
        // On a strip LED 0 and LED 6 differ (opposite ends of the gradient); on a ring they share an x.
        if let Some(f) = rig.a.last().filter(|f| f.len() == LEDS as usize && f[0] == f[6] && f[9] != f[3]) {
            break f;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "the engine never read the light as a ring: {:?}", rig.a.last());
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    let classes: [&[usize]; 7] = [&[9], &[8, 10], &[7, 11], &[6, 0], &[5, 1], &[4, 2], &[3]];
    for class in classes {
        assert!(class.iter().all(|&j| ring[j] == ring[class[0]]), "LEDs {class:?} share an x, so one colour: {ring:?}");
    }
    for pair in classes.windows(2) {
        let (left, right) = (ring[pair[0][0]], ring[pair[1][0]]);
        assert!(left.r > right.r && left.b < right.b, "from LED {:?} to LED {:?} the gradient runs red to blue: {left:?} then {right:?}", pair[0], pair[1]);
    }
}

// ---------------------------------------------------------------- the light feed (PREVIEW_LIGHTS)

/// A WebSocket client over an in-memory connection: the handshake by hand and the server's frames
/// (unmasked) read back. The daemon has no WebSocket client crate to lean on, and these few bytes
/// of framing are all the feed uses.
#[derive(Debug)]
struct Ws {
    stream: tokio::io::DuplexStream,
    buf: Vec<u8>,
}

/// What a refused handshake answered.
#[derive(Debug)]
struct Refused {
    status: String,
    body: String,
}

impl Ws {
    /// The handshake. `headers` are extra lines (`Origin: ...`); `host` is the `Host` header.
    async fn open_with(
        stream: tokio::io::DuplexStream,
        target: &str,
        host: &str,
        headers: &[&str],
    ) -> Result<Ws, Refused> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut stream = stream;
        let mut request = format!(
            "GET {target} HTTP/1.1\r\nHost: {host}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\
             Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n"
        );
        for line in headers {
            request.push_str(line);
            request.push_str("\r\n");
        }
        request.push_str("\r\n");
        stream.write_all(request.as_bytes()).await.expect("the handshake is written");
        let mut buf = Vec::new();
        let head_end = loop {
            if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break at + 4;
            }
            let mut chunk = [0u8; 512];
            let n = stream.read(&mut chunk).await.expect("the handshake answer is read");
            assert!(n > 0, "the server closed before it answered");
            buf.extend_from_slice(&chunk[..n]);
        };
        let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
        let status = head.lines().next().unwrap_or("").to_string();
        if status.contains(" 101 ") {
            buf.drain(..head_end);
            return Ok(Ws { stream, buf });
        }
        let length = head
            .lines()
            .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0)))
            .unwrap_or(0);
        while buf.len() < head_end + length {
            let mut chunk = [0u8; 512];
            let n = stream.read(&mut chunk).await.expect("the refusal body is read");
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
        }
        Err(Refused { status, body: String::from_utf8_lossy(&buf[head_end..]).to_string() })
    }

    async fn open(server: &common::MemoryServer, query: &str) -> Result<Ws, Refused> {
        Self::open_with(server.connect(), &format!("{}{query}", routes::PREVIEW_LIGHTS), "127.0.0.1:9430", &[]).await
    }

    /// The next frame within `limit`: `(opcode, payload)`. 1 is text, 2 is binary.
    async fn frame_within(&mut self, limit: Duration) -> Result<(u8, Vec<u8>), String> {
        use tokio::io::AsyncReadExt;
        tokio::time::timeout(limit, async {
            loop {
                if self.buf.len() >= 2 {
                    let opcode = self.buf[0] & 0x0f;
                    let (len, head) = match self.buf[1] & 0x7f {
                        126 if self.buf.len() >= 4 => (u16::from_be_bytes([self.buf[2], self.buf[3]]) as usize, 4),
                        127 if self.buf.len() >= 10 => {
                            (u64::from_be_bytes(self.buf[2..10].try_into().unwrap()) as usize, 10)
                        }
                        n @ 0..=125 => (n as usize, 2),
                        _ => (usize::MAX, 0),
                    };
                    if head > 0 && self.buf.len() >= head + len {
                        let payload = self.buf[head..head + len].to_vec();
                        self.buf.drain(..head + len);
                        return Ok((opcode, payload));
                    }
                }
                let mut chunk = [0u8; 4096];
                let n = self.stream.read(&mut chunk).await.map_err(|e| format!("the frame read failed: {e}"))?;
                if n == 0 {
                    return Err("the server closed the socket".to_string());
                }
                self.buf.extend_from_slice(&chunk[..n]);
            }
        })
        .await
        .unwrap_or_else(|_| Err(format!("no complete frame arrived within {limit:?}")))
    }

    /// The next frame: `(opcode, payload)`. 1 is text, 2 is binary.
    async fn frame(&mut self) -> (u8, Vec<u8>) {
        self.frame_within(Duration::from_secs(20)).await.unwrap_or_else(|e| panic!("{e}"))
    }

    /// The next text frame within `limit` (binary frames are skipped), as JSON.
    async fn next_index_within(&mut self, limit: Duration) -> Result<serde_json::Value, String> {
        let deadline = tokio::time::Instant::now() + limit;
        let mut skipped = 0usize;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(format!("no text index frame arrived within {limit:?} (skipped {skipped} non-text frame(s))"));
            }
            let (opcode, payload) = match self.frame_within(remaining).await {
                Ok(frame) => frame,
                Err(_) => {
                    return Err(format!(
                        "no text index frame arrived within {limit:?} (skipped {skipped} non-text frame(s))"
                    ));
                }
            };
            if opcode == 1 {
                return serde_json::from_slice(&payload).map_err(|e| format!("the text frame is not valid JSON: {e}"));
            }
            skipped += 1;
        }
    }

    /// The next text frame (binary frames are skipped), as JSON.
    async fn next_index(&mut self) -> serde_json::Value {
        self.next_index_within(Duration::from_secs(20)).await.unwrap_or_else(|e| panic!("{e}"))
    }

    /// Waits up to `limit` for a binary light frame satisfying `pred`.
    async fn wait_for_lights_within(
        &mut self,
        limit: Duration,
        mut pred: impl FnMut(&[(u16, Vec<Rgb8>)]) -> bool,
    ) -> Result<(), String> {
        let deadline = tokio::time::Instant::now() + limit;
        let mut non_binary = 0usize;
        let mut last: Option<Vec<(u16, Vec<Rgb8>)>> = None;
        loop {
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            if remaining.is_zero() {
                return Err(format!(
                    "no matching binary light frame arrived within {limit:?} (skipped {non_binary} non-binary frame(s); last {last:?})"
                ));
            }
            let (opcode, payload) = match self.frame_within(remaining).await {
                Ok(frame) => frame,
                Err(_) => {
                    return Err(format!(
                        "no matching binary light frame arrived within {limit:?} (skipped {non_binary} non-binary frame(s); last {last:?})"
                    ));
                }
            };
            if opcode != 2 {
                non_binary += 1;
                continue;
            }
            let lights = decode_lights(&payload);
            if pred(&lights) {
                return Ok(());
            }
            last = Some(lights);
        }
    }
}

/// A binary light frame: `u16 index, u16 count, count RGB triples`, repeated.
fn decode_lights(payload: &[u8]) -> Vec<(u16, Vec<Rgb8>)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < payload.len() {
        let index = u16::from_le_bytes([payload[at], payload[at + 1]]);
        let count = u16::from_le_bytes([payload[at + 2], payload[at + 3]]) as usize;
        at += 4;
        let colors = payload[at..at + count * 3].chunks(3).map(|c| Rgb8::new(c[0], c[1], c[2])).collect();
        at += count * 3;
        out.push((index, colors));
    }
    out
}

#[tokio::test]
async fn the_light_feed_opens_with_only_a_query_token_and_streams_the_lights() {
    let rig = rig().await;
    let server = common::serve_in_memory(rig.router.clone());
    // A browser sends the token in the query and nothing else.
    let mut ws = Ws::open(&server, &format!("?token={TOKEN}")).await.expect("the socket opens");
    let (opcode, first) = ws.frame().await;
    assert_eq!(opcode, 1, "the first message is text");
    let index: serde_json::Value = serde_json::from_slice(&first).unwrap();
    assert_eq!(index, serde_json::json!({ "0": "fake:a#z0", "1": "fake:b#z0" }));
    // Then binary frames: light A (red) is index 0 and light B (blue) is index 1, 12 LEDs each.
    let red = vec![rgb(RED); LEDS as usize];
    let blue = vec![rgb(BLUE); LEDS as usize];
    ws.wait_for_lights_within(Duration::from_secs(20), |lights| {
        lights.iter().any(|(i, c)| *i == 0 && *c == red) && lights.iter().any(|(i, c)| *i == 1 && *c == blue)
    })
    .await
    .unwrap_or_else(|e| panic!("no frame showed A red and B blue: {e}"));
}

fn ws_frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + 2);
    out.push(0x80 | opcode);
    assert!(payload.len() < 126);
    out.push(payload.len() as u8);
    out.extend_from_slice(payload);
    out
}

#[tokio::test]
async fn next_index_fails_promptly_when_only_binary_frames_arrive() {
    use tokio::io::AsyncWriteExt;
    let (client, mut server) = tokio::io::duplex(4096);
    let _writer = tokio::spawn(async move {
        let frame = ws_frame(2, &[0, 0, 0, 0]);
        while server.write_all(&frame).await.is_ok() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });
    let mut ws = Ws { stream: client, buf: Vec::new() };
    let err = tokio::time::timeout(Duration::from_secs(5), ws.next_index_within(Duration::from_millis(200)))
        .await
        .expect("next_index_within returned within the outer hang guard")
        .expect_err("binary-only frames must fail next_index_within");
    assert!(err.contains("no text index frame") && err.contains("non-text frame"), "unexpected error: {err}");
}

#[tokio::test]
async fn the_light_feed_wait_fails_promptly_when_only_text_frames_arrive() {
    use tokio::io::AsyncWriteExt;
    let (client, mut server) = tokio::io::duplex(4096);
    let _writer = tokio::spawn(async move {
        let frame = ws_frame(1, br#"{"0":"fake:a#z0"}"#);
        while server.write_all(&frame).await.is_ok() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });
    let mut ws = Ws { stream: client, buf: Vec::new() };
    let red = vec![rgb(RED); LEDS as usize];
    let blue = vec![rgb(BLUE); LEDS as usize];
    let err = tokio::time::timeout(
        Duration::from_secs(5),
        ws.wait_for_lights_within(Duration::from_millis(200), |lights| {
            lights.iter().any(|(i, c)| *i == 0 && *c == red) && lights.iter().any(|(i, c)| *i == 1 && *c == blue)
        }),
    )
    .await
    .expect("wait_for_lights_within returned within the outer hang guard")
    .expect_err("text-only frames must fail wait_for_lights_within");
    assert!(err.contains("no matching binary light frame") && err.contains("non-binary frame"), "unexpected error: {err}");
}

#[tokio::test]
async fn the_light_feed_without_a_token_or_with_a_bad_one_is_a_401_from_the_handler() {
    let rig = rig().await;
    let server = common::serve_in_memory(rig.router.clone());
    let none = Ws::open(&server, "").await.expect_err("no token is refused");
    assert!(none.status.contains("401"), "{none:?}");
    assert!(none.body.contains("the light preview needs a token"), "the handler answered, not the guard: {none:?}");
    let bad = Ws::open(&server, "?token=not-the-token").await.expect_err("a bad token is refused");
    assert!(bad.status.contains("401"), "{bad:?}");
    assert!(bad.body.contains("the API token is not valid"), "the handler answered, not the guard: {bad:?}");
    assert_eq!(rig.app.scene.feed.watchers(), 0, "a refused handshake joins nothing");
}

#[tokio::test]
async fn the_light_feed_still_checks_the_origin_and_the_host() {
    let rig = rig().await;
    let server = common::serve_in_memory(rig.router.clone());
    let target = format!("{}?token={TOKEN}", routes::PREVIEW_LIGHTS);
    let origin = Ws::open_with(server.connect(), &target, "127.0.0.1:9430", &["Origin: http://evil.example"])
        .await
        .expect_err("a foreign origin is refused");
    assert!(origin.status.contains("403") && origin.body.contains("forbidden_origin"), "{origin:?}");
    let host = Ws::open_with(server.connect(), &target, "evil.example", &[]).await.expect_err("a foreign host is refused");
    assert!(host.status.contains("403") && host.body.contains("bad_host"), "{host:?}");
}

#[tokio::test]
async fn the_light_feed_sends_the_index_again_when_the_scene_or_the_lights_change() {
    let rig = rig().await;
    let server = common::serve_in_memory(rig.router.clone());
    let mut ws = Ws::open(&server, &format!("?token={TOKEN}")).await.expect("the socket opens");
    assert_eq!(ws.next_index().await.as_object().unwrap().len(), 2);

    // A scene change sends it again.
    let (status, _) = send(&rig, "PUT", routes::SCENE_ACTIVE, Some(serde_json::json!({ "id": "other" }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ws.next_index().await.as_object().unwrap().len(), 2, "after a scene change");

    // A light that appears is in the next index.
    {
        let mut store = rig.app.store.write().await;
        let mut third = light(A);
        third.id = "fake:c#z0".into();
        store.lights.lights.push(third);
    }
    rig.app.scene.notify();
    let index = ws.next_index().await;
    assert_eq!(index["2"], "fake:c#z0", "after a light change: {index}");
}

#[tokio::test]
async fn the_light_feed_takes_a_few_windows_and_answers_503_past_that() {
    let rig = rig().await;
    let server = common::serve_in_memory(rig.router.clone());
    let cap = canvas_daemon::scenes::LIGHT_FEED_MAX_WATCHERS;
    let mut open = Vec::new();
    for _ in 0..cap {
        open.push(Ws::open(&server, &format!("?token={TOKEN}")).await.expect("a window within the cap opens"));
    }
    assert_eq!(rig.app.scene.feed.watchers(), cap);
    let over = Ws::open(&server, &format!("?token={TOKEN}")).await.expect_err("one past the cap is refused");
    assert!(over.status.contains("503"), "{over:?}");
    assert_eq!(rig.app.scene.feed.watchers(), cap, "the refused window took no slot");
    // A window that leaves frees its slot.
    drop(open.pop());
    let start = Instant::now();
    loop {
        if Ws::open(&server, &format!("?token={TOKEN}")).await.is_ok() {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "the freed slot never came back");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn a_window_that_stops_reading_loses_its_slot() {
    let rig = rig().await;
    rig.app.scene.feed.set_send_timeout(Duration::from_millis(200));
    let server = common::serve_in_memory(rig.router.clone());
    // A pipe of 256 bytes each way: the handshake answer and the index fit, the frames do not.
    let stuck = Ws::open_with(
        server.connect_with_buffer(256),
        &format!("{}?token={TOKEN}", routes::PREVIEW_LIGHTS),
        "127.0.0.1:9430",
        &[],
    )
    .await
    .expect("the socket opens");
    assert_eq!(rig.app.scene.feed.watchers(), 1);
    // `stuck` stays open and unread. The server gives up on it after the send timeout.
    let start = Instant::now();
    while rig.app.scene.feed.watchers() != 0 {
        assert!(start.elapsed() < Duration::from_secs(20), "the stuck window still holds its slot");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    drop(stuck);
}

#[tokio::test]
async fn a_watcher_whose_task_dies_gives_its_slot_back() {
    let rig = rig().await;
    let app = Arc::clone(&rig.app);
    let task = tokio::spawn(async move {
        let _watch = canvas_daemon::scenes::LightWatch::join(&app).expect("a slot is free");
        assert_eq!(app.scene.feed.watchers(), 1);
        panic!("the feed task dies");
    });
    assert!(task.await.is_err(), "the task panicked");
    assert_eq!(rig.app.scene.feed.watchers(), 0, "the guard gave the slot back");
}

// ---------------------------------------------------------------- what a save hands the engine (fix pass)

/// The scenes held in memory: a `layouts.json` that places a device the list never brings, so the
/// migration waits and the scenes live only in memory. The engine is a fake; the daemon is in scene
/// mode, as start-up leaves it.
async fn held_app() -> (Arc<App>, axum::Router, TempHome, canvas_proto::config::LayoutsFile) {
    use canvas_proto::layout::{CaseForm, Layout, RenderScale, SamplingMode};
    let home = TempHome::new();
    let layouts = canvas_proto::config::LayoutsFile {
        schema_version: canvas_proto::config::LAYOUTS_SCHEMA,
        active: "desk".into(),
        layouts: vec![Layout {
            id: "desk".into(),
            name: "Desk".into(),
            render_scale: RenderScale::P100,
            sampling: SamplingMode::AreaAverage,
            zones: vec![placed(A, 0.0), placed("fake:gone", 160.0)],
            effect: None,
            case_form: CaseForm::None,
            landmarks: Vec::new(),
        }],
    };
    std::fs::write(home.path.join("layouts.json"), serde_json::to_vec(&layouts).unwrap()).unwrap();
    let mut store = canvas_daemon::storage::Store::load_from(&home.path);
    assert!(store.scenes_pending.is_some(), "no scenes.json: the migration is held");
    store.config.first_run_done = true;
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(App::new(
        store,
        Arc::new(common::FakeEngine::default()),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.0.0-test".to_string(),
        tx,
    ));
    let router = canvas_daemon::api::router(app.clone());
    (app, router, home, layouts)
}

/// S1: a props or brightness change is already what the engine runs, so the next device list (the
/// supervisor repeats it every few seconds) rebuilds nothing and no effect restarts.
#[tokio::test]
async fn a_group_change_is_not_rebuilt_by_the_next_device_list() {
    let rig = rig().await;
    let built = rig.app.scene.builds();
    assert_eq!(built, 2, "start-up built the two groups once");

    let path = route(routes::GROUP_PROPS, &[("id", "main"), ("group", "left")]);
    let (status, _) = send(&rig, "PATCH", &path, Some(serde_json::to_value(color(GREEN)).unwrap())).await;
    assert_eq!(status, StatusCode::OK);
    canvas_daemon::scenes::apply_for_devices(&rig.app).await;
    assert_eq!(rig.app.scene.builds(), built, "a props patch, then the same device list, built nothing");

    let path = route(routes::GROUP_BRIGHTNESS, &[("id", "main"), ("group", "right")]);
    let (status, _) = send(&rig, "PUT", &path, Some(serde_json::json!({ "brightness": 40 }))).await;
    assert_eq!(status, StatusCode::OK);
    canvas_daemon::scenes::apply_for_devices(&rig.app).await;
    assert_eq!(rig.app.scene.builds(), built, "a brightness change, then the same device list, built nothing");
    shows(&rig.a, rgb(GREEN), "the patched group still plays").await;
}

/// Review 327 verify: a device list that arrives while a group change holds the scene lock is never
/// recorded as applied by that change, so the `apply_for_devices` that follows still takes it.
#[tokio::test]
async fn a_device_list_that_lands_during_a_group_change_is_still_applied() {
    let rig = rig().await;
    let built = rig.app.scene.builds();

    // The supervisor has written the new list (device A grew) but not yet applied it.
    let mut grown = device(A);
    grown.zones[0].led_count = LEDS * 2;
    *rig.app.devices.write().await = vec![grown, device(B)];

    let path = route(routes::GROUP_PROPS, &[("id", "main"), ("group", "left")]);
    let (status, _) = send(&rig, "PATCH", &path, Some(serde_json::to_value(color(GREEN)).unwrap())).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rig.app.scene.builds(), built, "the props patch alone rebuilds nothing");

    canvas_daemon::scenes::apply_for_devices(&rig.app).await;
    assert!(rig.app.scene.builds() > built, "the new device list is applied, not skipped as a repeat");
}

/// A save rebuilds only what it changed: values and brightness keep the running effect, one
/// group's new effect builds one effect, a changed membership takes the whole scene again.
#[tokio::test]
async fn put_scene_rebuilds_only_what_changed() {
    let rig = rig().await;
    let built = rig.app.scene.builds();
    let path = route(routes::SCENE, &[("id", "main")]);

    let mut scene = stored(&rig, "main").await;
    scene.groups[0].plays = Plays::Effect { effect: "solid".into(), props: color(GREEN) };
    scene.groups[1].brightness = 60;
    let body = serde_json::to_value(ScenePut { scene, expected_rev: 1, dry_run: false }).unwrap();
    let (status, _) = send(&rig, "PUT", &path, Some(body)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rig.app.scene.builds(), built, "new values and a new brightness rebuild nothing");

    let mut scene = stored(&rig, "main").await;
    scene.groups[0].plays = Plays::Effect { effect: "gradient".into(), props: Props::new() };
    let body = serde_json::to_value(ScenePut { scene, expected_rev: 2, dry_run: false }).unwrap();
    let (status, _) = send(&rig, "PUT", &path, Some(body)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rig.app.scene.builds(), built + 1, "one group's new effect builds one effect");

    let mut scene = stored(&rig, "main").await;
    scene.groups[0].members.push("fake:b#z0".into());
    scene.groups.remove(1);
    let body = serde_json::to_value(ScenePut { scene, expected_rev: 3, dry_run: false }).unwrap();
    let (status, _) = send(&rig, "PUT", &path, Some(body)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rig.app.scene.builds(), built + 2, "a changed membership takes the one group that is left, built again");
}

/// A light patch that renames rebuilds nothing; one that changes what the engine plays does.
#[tokio::test]
async fn a_name_only_light_patch_builds_nothing() {
    let rig = rig().await;
    let built = rig.app.scene.builds();
    let path = route(routes::LIGHT, &[("id", "fake:a%23z0")]);
    let (status, _) = send(&rig, "PATCH", &path, Some(serde_json::json!({ "name": "Desk" }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rig.app.scene.builds(), built, "a rename builds nothing");
    let (status, _) = send(&rig, "PATCH", &path, Some(serde_json::json!({ "reversed": true }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(rig.app.scene.builds(), built + 2, "a direction change takes the whole scene again");
}

/// S2: while the scenes are held in memory a change would be lost, so activate says so.
#[tokio::test]
async fn activate_during_the_migration_wait_is_a_503() {
    let (app, router, home, layouts) = held_app().await;
    canvas_daemon::scenes::apply_active(&app, false).await;
    assert!(app.scene.is_on(), "start-up put the engine in scene mode");
    let held = send_on(&router, "POST", &route(routes::EFFECT_ACTIVATE, &[("id", "solid")]), Some(serde_json::json!({}))).await;
    assert_eq!(held.0, StatusCode::SERVICE_UNAVAILABLE, "{}", held.1);
    assert_eq!(held.1["error"], "service_unavailable");
    assert!(held.1["message"].as_str().is_some_and(|m| m.contains("not written yet")), "{}", held.1);
    assert!(app.store.read().await.effects.saved.is_empty(), "nothing was saved");
    assert!(!home.path.join("effects.json").exists());
    assert_eq!(std::fs::read(home.path.join("layouts.json")).unwrap(), serde_json::to_vec(&layouts).unwrap(), "layouts.json is as it was");
}

/// S3: a whole-scene write passes the same caps and schema fit as a props patch.
#[tokio::test]
async fn put_scene_caps_and_fits_the_props_like_a_patch() {
    let rig = rig().await;
    let path = route(routes::SCENE, &[("id", "main")]);

    let mut huge = Props::new();
    for i in 0..10_000 {
        huge.insert(format!("key{i}"), PropValue::Bool(true));
    }
    let mut scene = stored(&rig, "main").await;
    scene.groups[0].plays = Plays::Effect { effect: "gradient".into(), props: huge };
    let body = serde_json::to_value(ScenePut { scene, expected_rev: 1, dry_run: false }).unwrap();
    let (status, answer) = send(&rig, "PUT", &path, Some(body)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "10 000 keys: {answer}");
    assert_eq!(stored(&rig, "main").await.rev, 1, "refused: nothing changed");

    // A value outside the range is clamped, a key the effect does not have is dropped.
    let mut props = Props::new();
    props.insert("scroll_speed".into(), PropValue::Number(99_999.0));
    props.insert("nonsense".into(), PropValue::Bool(true));
    let mut scene = stored(&rig, "main").await;
    scene.groups[0].plays = Plays::Effect { effect: "gradient".into(), props };
    let body = serde_json::to_value(ScenePut { scene, expected_rev: 1, dry_run: false }).unwrap();
    let (status, answer) = send(&rig, "PUT", &path, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let answered = scene_of(answer);
    let Plays::Effect { props, .. } = &answered.groups[0].plays else { panic!("plays an effect") };
    assert_eq!(props.get("scroll_speed"), Some(&PropValue::Number(100.0)), "clamped to the schema's maximum");
    assert!(!props.contains_key("nonsense"), "a key the effect lacks is dropped: {props:?}");
    assert_eq!(stored(&rig, "main").await, answered, "stored as answered");
}

/// S4: in scene mode activate plays on groups and leaves the effect's starting values alone; only
/// `PATCH /effects/{id}/defaults` writes them.
#[tokio::test]
async fn activate_in_scene_mode_never_writes_the_starting_values() {
    let rig = rig().await;
    let body = serde_json::json!({ "props": serde_json::to_value(color((0, 150, 150))).unwrap(), "groups": ["LEFT"] });
    let (status, answer) = send(&rig, "POST", &route(routes::EFFECT_ACTIVATE, &[("id", "solid")]), Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    shows(&rig.a, rgb((0, 150, 150)), "the group plays the values it was given").await;
    assert!(!rig.app.store.read().await.effects.saved.contains_key("solid"), "no starting values were written");
    assert!(!rig.home.path.join("effects.json").exists(), "effects.json was never written");
    // The route that does write them still does.
    let (status, _) = send(&rig, "PATCH", &route(routes::EFFECT_DEFAULTS, &[("id", "solid")]), Some(serde_json::to_value(color(GREEN)).unwrap())).await;
    assert_eq!(status, StatusCode::OK);
    assert!(rig.app.store.read().await.effects.saved.contains_key("solid"));
}

/// An activate with no values starts from the effect's saved starting values.
#[tokio::test]
async fn activate_with_no_props_starts_from_the_saved_values() {
    let rig = rig().await;
    let (status, _) = send(&rig, "PATCH", &route(routes::EFFECT_DEFAULTS, &[("id", "solid")]), Some(serde_json::to_value(color((0, 90, 200))).unwrap())).await;
    assert_eq!(status, StatusCode::OK);
    let (status, answer) = send(&rig, "POST", &route(routes::EFFECT_ACTIVATE, &[("id", "solid")]), Some(serde_json::json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    shows(&rig.a, rgb((0, 90, 200)), "A starts from the saved values").await;
    shows(&rig.b, rgb((0, 90, 200)), "B starts from the saved values").await;
    assert!(stored(&rig, "main").await.groups.iter().all(|g| matches!(&g.plays, Plays::Effect { props, .. } if *props == color((0, 90, 200)))));
}

// ---------------------------------------------------------------- HTML effects, names, caps (fix pass)

/// An HTML effect that draws a moving square on a dark ground: never all black once it runs.
const SPARK: &str = r##"<head>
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
    ctx.fillRect(x, 0, 320, 200);
    x = (x + 3) % 300;
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;

async fn save_stack(rig: &Rig, name: &str, effect: &str) {
    let body = serde_json::json!({
        "id": format!("stack:{name}"),
        "layers": [{ "id": "l1", "name": "One", "effect": effect }],
    });
    let (status, answer) = send(rig, "PUT", &format!("/api/v1/stacks/stack:{name}"), Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
}

fn plays(effect: &str) -> Plays {
    Plays::Effect { effect: effect.into(), props: Props::new() }
}

/// S6: a stack with an HTML layer is an HTML group, on a whole-scene write and on activate.
#[tokio::test]
async fn a_stack_with_an_html_layer_counts_toward_the_html_limit() {
    let rig = rig_in(scenes_file(), &[("spark.html", SPARK)]).await;
    add_third_group(&rig, "main", "solid").await;
    save_stack(&rig, "Glow", "html:spark").await;
    save_stack(&rig, "Plain", "solid").await;
    let path = route(routes::SCENE, &[("id", "main")]);
    let before = stored(&rig, "main").await;

    // PUT: an HTML stack and two HTML effects are three HTML groups (the limit is two).
    let mut scene = before.clone();
    scene.groups[0].plays = plays("stack:Glow");
    scene.groups[1].plays = plays("html:spark");
    scene.groups[2].plays = plays("html:spark");
    let body = serde_json::to_value(ScenePut { scene, expected_rev: 1, dry_run: false }).unwrap();
    let (status, answer) = send(&rig, "PUT", &path, Some(body)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert!(answer["message"].as_str().is_some_and(|m| m.contains("HTML")), "{answer}");
    assert_eq!(stored(&rig, "main").await, before, "refused: nothing changed");

    // A stack without an HTML layer is not one: two of them pass, beside a plain group.
    let mut scene = before.clone();
    scene.groups[0].plays = plays("stack:Plain");
    scene.groups[1].plays = plays("stack:Plain");
    let body = serde_json::to_value(ScenePut { scene, expected_rev: 1, dry_run: false }).unwrap();
    let (status, answer) = send(&rig, "PUT", &path, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    // Activate on every group: three groups playing one HTML effect, or one HTML stack, is over
    // the limit of two.
    let before = stored(&rig, "main").await;
    for effect in ["html:spark", "stack:Glow"] {
        let (status, answer) = send(&rig, "POST", &route(routes::EFFECT_ACTIVATE, &[("id", effect)]), Some(serde_json::json!({}))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{effect}: {answer}");
    }
    assert_eq!(stored(&rig, "main").await, before, "refused: the scene is as it was");
}

/// Three groups, each playing an HTML effect, on the rig's three lights: the scene starts three
/// runtimes where the limit is two. The first two share `html:mine`, so a takeover of it lands on
/// two groups; the third plays `html:audio`.
fn three_html_scenes() -> ScenesFile {
    ScenesFile {
        schema_version: SCENES_SCHEMA,
        active: "main".into(),
        scenes: vec![Scene {
            id: "main".into(),
            name: "Main".into(),
            rev: 1,
            groups: vec![
                group("one", &["fake:a#z0"], "html:mine", Props::new()),
                group("two", &["fake:b#z0"], "html:mine", Props::new()),
                group("three", &["fake:c#z0"], "html:audio", Props::new()),
            ],
            extra: Default::default(),
        }],
        extra: Default::default(),
    }
}

/// The lights of [`three_html_scenes`], as a bundle and as `lights.json` carry them.
fn three_html_lights() -> LightsFile {
    LightsFile {
        chains: Vec::new(),
        schema_version: LIGHTS_SCHEMA,
        lights: vec![light(A), light(B), light(C)],
        extra: Default::default(),
    }
}

/// #370: a scene loaded from disk keeps every group the owner saved. Nothing goes Off, the first
/// two HTML runtimes run, and the third is not built and says why on its row.
#[tokio::test]
async fn a_stored_scene_over_the_html_limit_keeps_its_groups_and_marks_the_third() {
    let written = three_html_scenes();
    let rig = rig_loaded(&written, &[]).await;

    // The file reads back as it was written, group for group: repair did not turn the third Off.
    let on_disk: ScenesFile =
        serde_json::from_slice(&std::fs::read(rig.home.path.join("scenes.json")).unwrap()).unwrap();
    assert_eq!(on_disk, written, "the scene in the file is the scene the owner wrote");
    assert_eq!(stored(&rig, "main").await, written.scenes[0].clone());

    // Two of the three were built: the first two HTML runtimes, in scene order.
    assert_eq!(rig.app.scene.builds(), 2, "the third group was not built");
    let failures = rig.app.scene.failures();
    assert_eq!(failures.len(), 1, "the groups under the limit ran: {failures:?}");
    assert_eq!(failures.get("three").map(String::as_str), Some(HTML_LIMIT_SENTENCE), "{failures:?}");

    // And the row of the third says it, through the API.
    let (status, body) = send(&rig, "GET", routes::SCENES, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let list: ScenesResponse = serde_json::from_value(body).unwrap();
    let failed: Vec<Option<&str>> = list.group_states.iter().map(|g| g.failed.as_deref()).collect();
    assert_eq!(failed, [None, None, Some(HTML_LIMIT_SENTENCE)], "{:?}", list.group_states);
}

/// #370: an imported bundle with an over-limit scene keeps every group too: the file is the
/// bundle's scene, and the third group waits with the same sentence on its row.
#[tokio::test]
async fn an_imported_bundle_over_the_html_limit_keeps_its_groups_and_marks_the_third() {
    let rig = rig_in(scenes_file(), &[]).await;
    // The owner's own export, with the three-group scene and its lights swapped in.
    let (status, mut bundle) = send(&rig, "GET", routes::CONFIG_EXPORT, None).await;
    assert_eq!(status, StatusCode::OK, "{bundle}");
    let written = three_html_scenes();
    bundle["scenes"] = serde_json::to_value(&written).unwrap();
    bundle["lights"] = serde_json::to_value(three_html_lights()).unwrap();
    // The third light is on this machine.
    *rig.app.devices.write().await = vec![device(A), device(B), device(C)];

    let built = rig.app.scene.builds();
    let (status, answer) = send(&rig, "POST", routes::CONFIG_IMPORT, Some(bundle)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    let on_disk: ScenesFile =
        serde_json::from_slice(&std::fs::read(rig.home.path.join("scenes.json")).unwrap()).unwrap();
    assert_eq!(on_disk, written, "the imported file is the bundle's scene, group for group");
    assert_eq!(stored(&rig, "main").await, written.scenes[0].clone());
    assert_eq!(rig.app.scene.builds() - built, 2, "the import built the first two runtimes only");
    let failures = rig.app.scene.failures();
    assert_eq!(failures.get("three").map(String::as_str), Some(HTML_LIMIT_SENTENCE), "{failures:?}");
}

/// #370, review of PR #401, BLOCKER 1: a stack save beside a scene that is already over the limit
/// is allowed when the stack is plain and no scene plays it. The file's over-limit scene is not a
/// reason to refuse a save that cannot change it.
#[tokio::test]
async fn a_plain_stack_saves_beside_a_scene_that_is_already_over_the_limit() {
    let plain = serde_json::json!({
        "id": "stack:Plain",
        "layers": [{ "id": "l1", "name": "One", "effect": "solid" }],
    });
    // The control: the same save on a file whose scene is within the limit.
    let mut within = three_html_scenes();
    within.scenes[0].groups[2].plays = plays("solid");
    let control = rig_loaded(&within, &[]).await;
    let (status, answer) =
        send(&control, "PUT", "/api/v1/stacks/stack:Plain", Some(plain.clone())).await;
    assert_eq!(status, StatusCode::OK, "control, two HTML groups: {answer}");

    // The file the review describes: three HTML groups saved by an older version.
    let rig = rig_loaded(&three_html_scenes(), &[]).await;
    let (status, answer) = send(&rig, "PUT", "/api/v1/stacks/stack:Plain", Some(plain)).await;
    assert_eq!(status, StatusCode::OK, "the plain stack touches no scene: {answer}");
    assert!(rig.app.stacks.get("stack:Plain").is_some(), "the stack was written");
}

/// #370, review of PR #401, BLOCKER 1: the stack a scene over the limit plays can still be saved
/// when the save takes HTML away from it, which is how the owner fixes the scene; a save that adds
/// an HTML layer is refused with the sentence and writes nothing.
#[tokio::test]
async fn a_stack_a_scene_over_the_limit_plays_saves_when_it_takes_html_away() {
    // The scene on file plays the stack beside two HTML effects: the stack's two HTML layers make
    // four runtimes, over the limit of two.
    let mut scenes = three_html_scenes();
    scenes.scenes[0].groups[0].plays = plays("stack:Html");
    let rig = rig_loaded(&scenes, &[]).await;
    // The stack as saved, written past the route as an older version would have left it.
    let legacy: canvas_proto::stack::Stack = serde_json::from_value(serde_json::json!({
        "id": "stack:Html",
        "layers": [
            { "id": "l1", "name": "One", "effect": "html:mine" },
            { "id": "l2", "name": "Two", "effect": "html:audio" },
        ],
    }))
    .expect("a stack");
    let known = canvas_daemon::stacks::KnownEffects::from_user(&rig.app.user_effects);
    rig.app.stacks.put(legacy, &known).expect("the legacy stack is written");

    // One HTML layer fewer: the scene's count drops from four to three, so the save is allowed
    // even though the scene is still over the limit. This is the owner's way out of the loop.
    let fewer = serde_json::json!({
        "id": "stack:Html",
        "layers": [{ "id": "l1", "name": "One", "effect": "html:mine" }],
    });
    let (status, answer) = send(&rig, "PUT", "/api/v1/stacks/stack:Html", Some(fewer)).await;
    assert_eq!(status, StatusCode::OK, "the save lowers the count: {answer}");
    let file = std::fs::read(rig.home.path.join("stacks.json")).unwrap();

    // More HTML layers: the scene would run four again, and nothing is written.
    let more = serde_json::json!({
        "id": "stack:Html",
        "layers": [
            { "id": "l1", "name": "One", "effect": "html:mine" },
            { "id": "l2", "name": "Two", "effect": "html:audio" },
        ],
    });
    let (status, answer) = send(&rig, "PUT", "/api/v1/stacks/stack:Html", Some(more)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    // Four runtimes: the two-layer stack and the scene's two HTML groups.
    let four = canvas_daemon::scenes::html_limit_sentence(4);
    let message = answer["message"].as_str().unwrap_or_default();
    // The refusal names the scene first: the stack builder shows it, away from any scene.
    assert!(message.ends_with(four.as_str()) && message.len() > four.len() + 2, "{answer}");
    let kept = rig.app.stacks.get("stack:Html").expect("the stack is still there");
    assert_eq!(kept.layers.len(), 1, "refused: the saved stack is the one-lower one");
    assert_eq!(kept.layers[0].effect, "html:mine", "refused: nothing was written");
    assert_eq!(
        std::fs::read(rig.home.path.join("stacks.json")).unwrap(),
        file,
        "refused: the file is as it was"
    );
}

/// #370, review of PR #401, NIT 8: a group whose effect cannot be built still takes its place in
/// the scene's order, so the first two HTML runtimes are the first two groups, built or not, and a
/// later group does not move up into the slot a failed build left free.
#[tokio::test]
async fn a_group_whose_build_fails_still_takes_its_html_runtime() {
    let mut scenes = three_html_scenes();
    scenes.scenes[0].groups[0].plays = plays("html:gone");
    let rig = rig_loaded(&scenes, &[]).await;

    // The first group took the first runtime and its build was attempted and failed; the second
    // took the second and built. The third was never attempted: the failed group kept its slot.
    assert_eq!(rig.app.scene.builds(), 2, "the first two groups were attempted, the third was not");
    let failures = rig.app.scene.failures();
    assert!(
        failures.get("one").is_some_and(|why| why.as_str() != HTML_LIMIT_SENTENCE),
        "the first group says why it could not build: {failures:?}"
    );
    assert_eq!(
        failures.get("three").map(String::as_str),
        Some(HTML_LIMIT_SENTENCE),
        "the third waits for the slot the failed group kept: {failures:?}"
    );
}

/// #419: a save of one group's brightness or props does not retry a group the HTML limit left
/// dark. The save freed no runtime, so building that group would run the scene past the cap it was
/// loaded past. The two groups that run keep running, the third stays dark, and nothing is built.
#[tokio::test]
async fn a_group_save_beside_a_scene_over_the_html_limit_builds_nothing() {
    let scene = Scene {
        id: "main".into(),
        name: "Main".into(),
        rev: 1,
        groups: vec![
            group("one", &["fake:a#z0"], "html:spark", Props::new()),
            group("two", &["fake:b#z0"], "html:spark", Props::new()),
            group("three", &["fake:c#z0"], "html:spark", Props::new()),
        ],
        extra: Default::default(),
    };
    let written = ScenesFile { schema_version: SCENES_SCHEMA, active: "main".into(), scenes: vec![scene], extra: Default::default() };
    // The real HTML builder, so the effect's own schema keeps the property the patch names: a
    // props route that changes nothing would not exercise the path a slider or an editor takes.
    let rig = rig_unstarted_with(written, &[("spark.html", SPARK)], canvas_daemon::user_effects::html_builder()).await;
    canvas_daemon::scenes::restore_active(&rig.app).await;
    let built = rig.app.scene.builds();
    assert_eq!(built, 2, "start-up built the two runtimes the limit allows");
    assert_eq!(
        rig.app.scene.failures().get("three").map(String::as_str),
        Some(HTML_LIMIT_SENTENCE),
        "the third group is the one the limit leaves dark"
    );

    // A brightness write on one running group: what a slider sends.
    let path = route(routes::GROUP_BRIGHTNESS, &[("id", "main"), ("group", "one")]);
    let (status, answer) = send(&rig, "PUT", &path, Some(serde_json::json!({ "brightness": 40 }))).await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    // A props change on the other running group: a real change, so the route does its work.
    let path = route(routes::GROUP_PROPS, &[("id", "main"), ("group", "two")]);
    let mut patch = Props::new();
    patch.insert("speed".into(), PropValue::Number(42.0));
    let (status, answer) = send(&rig, "PATCH", &path, Some(serde_json::to_value(patch).unwrap())).await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    // No effect was built: the dark group was not retried, so the engine runs two HTML effects,
    // not three.
    assert_eq!(
        rig.app.scene.builds(),
        built,
        "a group save builds nothing, so the dark group does not run past the cap"
    );
    let failures = rig.app.scene.failures();
    assert_eq!(failures.len(), 1, "one group is still dark: {failures:?}");
    assert_eq!(
        failures.get("three").map(String::as_str),
        Some(HTML_LIMIT_SENTENCE),
        "the group the limit left dark is still the same one: {failures:?}"
    );

    // Both writes landed in the store: a full build puts them on the lights.
    let saved = stored(&rig, "main").await;
    assert_eq!(saved.groups[0].brightness, 40, "the brightness write was saved");
    assert!(
        matches!(&saved.groups[1].plays, Plays::Effect { props, .. } if props.get("speed") == Some(&PropValue::Number(42.0))),
        "the props change was saved: {:?}",
        saved.groups[1].plays
    );
}

/// #419 keeps what was already there: a group dark because its effect could not be built is still
/// tried again on every save, because the file may be back.
#[tokio::test]
async fn a_group_dark_for_a_build_failure_is_still_retried_by_a_save() {
    let mut scenes = scenes_file();
    scenes.scenes[0].groups[0].plays = plays("html:not-there");
    let rig = rig_in(scenes, &[]).await;
    let built = rig.app.scene.builds();
    let state = |rig: &Rig| rig.app.scene.failures().get("left").cloned();
    assert!(state(&rig).is_some_and(|why| why.contains("not-there")), "named: {:?}", state(&rig));

    // A brightness save on the dark group names no effect change, and still tries it.
    let path = route(routes::GROUP_BRIGHTNESS, &[("id", "main"), ("group", "left")]);
    let (status, answer) = send(&rig, "PUT", &path, Some(serde_json::json!({ "brightness": 30 }))).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(rig.app.scene.builds(), built + 1, "a group dark for a real failure is tried again");
    assert!(state(&rig).is_some_and(|why| why.contains("not-there")), "still dark, still named: {:?}", state(&rig));
}

/// #419 with #384: a scene over the HTML limit whose rows were put in another order. Which groups
/// run is what `build_and_set` kept by id, not the first rows of the order the scene lists, and a
/// save reads the same choice: a brightness write beside that scene builds nothing, and the group
/// left dark is the one `build_and_set` keeps dark.
#[tokio::test]
async fn a_group_save_reads_the_html_limit_in_the_order_build_and_set_decided() {
    let rig = rig_loaded(&three_html_scenes(), &[]).await;
    let built = rig.app.scene.builds();
    assert_eq!(built, 2, "start-up built the first two runtimes");
    assert_eq!(rig.app.scene.html_kept("main"), ["one", "two"], "the first build kept the first two on");

    // The rows are put in the order three, one, two, which is what a saved reorder leaves: the
    // scene's order and the choice of groups now say different things, and `three` is listed first
    // while `build_and_set` still leaves it dark (#384).
    {
        let mut store = rig.app.store.write().await;
        store.scenes.scenes[0].groups.rotate_left(2);
    }
    canvas_daemon::scenes::apply_active(&rig.app, false).await;
    let built = rig.app.scene.builds();
    let dark = |rig: &Rig| rig.app.scene.failures();
    let failures = dark(&rig);
    assert_eq!(failures.len(), 1, "one group is dark: {failures:?}");
    assert_eq!(
        failures.get("three").map(String::as_str),
        Some(HTML_LIMIT_SENTENCE),
        "the group kept dark is the one kept from the first build, not the first row: {failures:?}"
    );

    // A brightness write on the group the scene lists first: it is dark for the limit, so nothing
    // is built. Read in scene order, the save would have taken `two` for the dark one and built
    // `three`, running three HTML effects where the cap is two.
    let path = route(routes::GROUP_BRIGHTNESS, &[("id", "main"), ("group", "three")]);
    let (status, answer) = send(&rig, "PUT", &path, Some(serde_json::json!({ "brightness": 30 }))).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(rig.app.scene.builds(), built, "a brightness write builds nothing, the dark group included");
    let failures = dark(&rig);
    assert_eq!(
        failures.get("three").map(String::as_str),
        Some(HTML_LIMIT_SENTENCE),
        "the same group is still the dark one: {failures:?}"
    );

    // A value change on a group that runs builds nothing either, and does not retry the dark one.
    let path = route(routes::GROUP_PROPS, &[("id", "main"), ("group", "one")]);
    let mut patch = Props::new();
    patch.insert("speed".into(), PropValue::Number(42.0));
    let (status, answer) = send(&rig, "PATCH", &path, Some(serde_json::to_value(patch).unwrap())).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(rig.app.scene.builds(), built, "a value change on a group that runs builds nothing");

    // The group the save left dark is the group `build_and_set` keeps dark: a full apply decides
    // the limit itself, and leaves the same single group out.
    canvas_daemon::scenes::apply_active(&rig.app, false).await;
    let failures = dark(&rig);
    assert_eq!(failures.len(), 1, "one group is dark after the full apply: {failures:?}");
    assert_eq!(
        failures.get("three").map(String::as_str),
        Some(HTML_LIMIT_SENTENCE),
        "the full apply keeps the same group dark: {failures:?}"
    );
    assert_eq!(rig.app.scene.builds(), built + 2, "the full apply built the two groups that run");
    let saved = stored(&rig, "main").await;
    let three = saved.groups.iter().find(|g| g.id == "three").expect("the dark group is saved");
    assert_eq!(three.brightness, 30, "the brightness write was saved");
}

/// #370: a scene over the limit stays a valid file, and each door that would put it on the lights
/// refuses with the daemon's sentence and writes nothing: setting it, activating an effect on its
/// groups, and a takeover of one of its effects.
#[tokio::test]
async fn set_scene_activate_and_takeover_refuse_an_over_limit_scene() {
    let rig = rig_loaded(&three_html_scenes(), &[]).await;
    let before = stored(&rig, "main").await;
    let file = std::fs::read(rig.home.path.join("scenes.json")).unwrap();

    // Set scene.
    let body = serde_json::json!({ "id": "main" });
    let (status, answer) = send(&rig, "PUT", routes::SCENE_ACTIVE, Some(body)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert_eq!(answer["message"].as_str(), Some(HTML_LIMIT_SENTENCE), "{answer}");

    // Activate: the whole scene is the target, so all three groups would play it.
    let body = serde_json::json!({});
    let (status, answer) = send(&rig, "POST", &route(routes::EFFECT_ACTIVATE, &[("id", "html:audio")]), Some(body)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert_eq!(answer["message"].as_str(), Some(HTML_LIMIT_SENTENCE), "{answer}");

    // Takeover: a draft of the saved effect lands on the two groups that play it, and the third
    // group's own runtime makes three.
    let body = serde_json::json!({ "html": MINE, "props": {} });
    let (status, answer) = send(&rig, "PUT", routes::EFFECT_DRAFT, Some(body)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert_eq!(answer["message"].as_str(), Some(HTML_LIMIT_SENTENCE), "{answer}");

    assert_eq!(stored(&rig, "main").await, before, "refused: the scene is as it was");
    assert_eq!(std::fs::read(rig.home.path.join("scenes.json")).unwrap(), file, "refused: nothing was written");
}

/// #370, design Q5: a stack with two HTML layers plus one HTML group is over the limit, and every
/// door that would save it refuses with the daemon's sentence and writes nothing.
#[tokio::test]
async fn a_stack_with_two_html_layers_plus_a_group_is_refused_by_every_save() {
    let rig = rig_in(scenes_file(), &[]).await;
    add_third_light(&rig).await;
    // A stack with one HTML layer, saved before a scene plays it.
    let one_layer = serde_json::json!({
        "id": "stack:Twice",
        "layers": [
            { "id": "l1", "name": "One", "effect": "html:mine" },
        ],
    });
    let (status, answer) = send(&rig, "PUT", "/api/v1/stacks/stack:Twice", Some(one_layer)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    // Save: one group plays the stack and one plays an HTML effect, which is two runtimes, and
    // saves. A third HTML group makes it three.
    let before = stored(&rig, "main").await;
    let mut two = before.clone();
    two.groups[0].plays = plays("stack:Twice");
    two.groups[1].plays = plays("html:mine");
    let body = serde_json::to_value(ScenePut { scene: two, expected_rev: 1, dry_run: false }).unwrap();
    let (status, answer) = send(&rig, "PUT", &route(routes::SCENE, &[("id", "main")]), Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let saved = stored(&rig, "main").await;

    let mut three = saved.clone();
    three.groups.push(group("third", &["fake:c#z0"], "html:mine", Props::new()));
    let body = serde_json::to_value(ScenePut { scene: three, expected_rev: 2, dry_run: false }).unwrap();
    let (status, answer) = send(&rig, "PUT", &route(routes::SCENE, &[("id", "main")]), Some(body)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert_eq!(answer["message"].as_str(), Some(HTML_LIMIT_SENTENCE), "{answer}");
    assert_eq!(stored(&rig, "main").await, saved, "refused: nothing was written");

    // A stack save that puts the saved scene over the limit is refused too: a second HTML layer
    // makes the stack two runtimes, and the scene already has one HTML group.
    let two_layers = serde_json::json!({
        "id": "stack:Twice",
        "layers": [
            { "id": "l1", "name": "One", "effect": "html:mine" },
            { "id": "l2", "name": "Two", "effect": "html:audio" },
        ],
    });
    let (status, answer) = send(&rig, "PUT", "/api/v1/stacks/stack:Twice", Some(two_layers)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    // A stack save's refusal names the scene it would put over the limit.
    let named = format!("Main: {HTML_LIMIT_SENTENCE}");
    assert_eq!(answer["message"].as_str(), Some(named.as_str()), "{answer}");
    assert_eq!(stored(&rig, "main").await, saved, "refused: nothing was written");
}

/// A whole-scene write refuses an empty scene or group name, as create does, and an over-long one.
#[tokio::test]
async fn put_scene_refuses_empty_names() {
    use canvas_proto::scene::{GROUP_NAME_MAX, SCENE_NAME_MAX};
    let rig = rig().await;
    let path = route(routes::SCENE, &[("id", "main")]);
    let before = stored(&rig, "main").await;
    type Change = Box<dyn Fn(&mut Scene)>;
    let cases: [(&str, Change); 4] = [
        ("an empty scene name", Box::new(|s| s.name = "   ".into())),
        ("an empty group name", Box::new(|s| s.groups[0].name = String::new())),
        ("a long scene name", Box::new(|s| s.name = "n".repeat(SCENE_NAME_MAX + 1))),
        ("a long group name", Box::new(|s| s.groups[1].name = "n".repeat(GROUP_NAME_MAX + 1))),
    ];
    for (what, change) in cases {
        let mut scene = before.clone();
        change(&mut scene);
        let body = serde_json::to_value(ScenePut { scene, expected_rev: 1, dry_run: false }).unwrap();
        let (status, answer) = send(&rig, "PUT", &path, Some(body)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{what}: {answer}");
    }
    assert_eq!(stored(&rig, "main").await, before, "every refusal left the scene as it was");
}

/// The flash takes a bounded list: a longer one is refused before any light is looked up.
#[tokio::test]
async fn flash_lights_takes_a_bounded_list() {
    let rig = rig().await;
    let cap = canvas_daemon::api::scenes::FLASH_LIGHTS_MAX;
    let lights: Vec<&str> = vec!["fake:a#z0"; cap + 1];
    let (status, answer) = send(&rig, "POST", routes::LIGHTS_FLASH, Some(serde_json::json!({ "lights": lights }))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert!(!rig.app.identify.is_active(), "nothing flashed");
    let lights: Vec<&str> = vec!["fake:a#z0"; cap];
    let (status, _) = send(&rig, "POST", routes::LIGHTS_FLASH, Some(serde_json::json!({ "lights": lights }))).await;
    assert_eq!(status, StatusCode::OK, "a list at the cap is taken");
}

/// Whether `sink`'s newest frame has a lit LED.
fn is_lit(sink: &Rec) -> bool {
    sink.last().is_some_and(|f| f.iter().any(|c| *c != Rgb8::BLACK))
}

async fn wait_lit(sink: &Rec, what: &str) {
    let start = Instant::now();
    while !is_lit(sink) {
        assert!(start.elapsed() < Duration::from_secs(20), "{what}: never lit");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A group dark because its effect file was gone comes back when a save names the same effect once
/// the file is there again.
#[tokio::test]
async fn a_dark_group_is_rebuilt_when_its_file_returns_and_a_save_names_it() {
    let mut scenes = scenes_file();
    scenes.scenes[0].groups[0].plays = plays("html:spark");
    let rig = rig_in(scenes, &[]).await;
    shows(&rig.a, Rgb8::BLACK, "no file: dark").await;
    let state = |rig: &Rig| rig.app.scene.failures().get("left").cloned();
    assert!(state(&rig).is_some_and(|why| why.contains("spark")), "named: {:?}", state(&rig));

    // The file returns. A save that names the same effect (and changes only a value) lights it.
    std::fs::write(rig.home.path.join("effects").join("spark.html"), SPARK).unwrap();
    rig.app.user_effects.rescan(&rig.home.path.join("effects"));
    let mut scene = stored(&rig, "main").await;
    scene.groups[0].plays = Plays::Effect { effect: "html:spark".into(), props: color(GREEN) };
    let body = serde_json::to_value(ScenePut { scene, expected_rev: 1, dry_run: false }).unwrap();
    let (status, answer) = send(&rig, "PUT", &route(routes::SCENE, &[("id", "main")]), Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(state(&rig), None, "no longer named as failed");
    wait_lit(&rig.a, "the rebuilt group").await;
    shows(&rig.b, rgb(BLUE), "the other group is untouched").await;
}

/// A save names an effect that cannot be built: the store keeps what was saved, the group is dark
/// and named, the other group runs. Store and engine agree: the store says what the group is meant
/// to play, the engine says why it is dark.
#[tokio::test]
async fn a_save_that_cannot_build_leaves_the_store_and_the_engine_agreeing() {
    let rig = rig().await;
    shows(&rig.a, rgb(RED), "before").await;
    let mut scene = stored(&rig, "main").await;
    scene.groups[0].plays = plays("html:not-there");
    let body = serde_json::to_value(ScenePut { scene, expected_rev: 1, dry_run: false }).unwrap();
    let (status, answer) = send(&rig, "PUT", &route(routes::SCENE, &[("id", "main")]), Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(stored(&rig, "main").await.groups[0].plays, plays("html:not-there"), "the store keeps what was saved");
    shows(&rig.a, Rgb8::BLACK, "the group is dark, not still red").await;
    shows(&rig.b, rgb(BLUE), "the other group runs").await;
    let list: ScenesResponse = serde_json::from_value(send(&rig, "GET", routes::SCENES, None).await.1).unwrap();
    let left = list.group_states.iter().find(|g| g.id == "left").unwrap();
    assert!(left.failed.as_deref().is_some_and(|why| why.contains("not-there")), "named: {left:?}");
}

// ---------------------------------------------------------------- the rest of the plan's rules (fix pass)

/// The status names the active scene's effects once each, and only the active scene's.
#[tokio::test]
async fn status_lists_each_active_effect_once_and_only_from_the_active_scene() {
    let mut scenes = scenes_file();
    scenes.scenes[1].groups[0].plays = plays("gradient");
    let rig = rig_with(scenes).await;
    let effects = |rig: &Rig| {
        let app = Arc::clone(&rig.app);
        async move {
            app.status()
                .await
                .expect("the render engine answered")
                .active_effects
        }
    };
    // Two groups play solid and the other scene plays gradient: one entry, no gradient.
    assert_eq!(effects(&rig).await, vec!["solid".to_string()]);
    // A second effect in the active scene is a second entry, in the scene's order.
    let mut scene = stored(&rig, "main").await;
    scene.groups[1].plays = plays("gradient");
    let body = serde_json::to_value(ScenePut { scene, expected_rev: 1, dry_run: false }).unwrap();
    let (status, answer) = send(&rig, "PUT", &route(routes::SCENE, &[("id", "main")]), Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(effects(&rig).await, vec!["solid".to_string(), "gradient".to_string()]);
}

/// A scene change fades: frames between the old and the new colour reach the device.
#[tokio::test]
async fn setting_a_scene_fades_through_frames_between_the_two() {
    let rig = rig().await;
    shows(&rig.a, rgb(RED), "main").await;
    let seen = rig.a.seen();
    let (status, _) = send(&rig, "PUT", routes::SCENE_ACTIVE, Some(serde_json::json!({ "id": "other" }))).await;
    assert_eq!(status, StatusCode::OK);
    shows(&rig.a, rgb(GREEN), "other").await;
    let blended = rig.a.since(seen).into_iter().any(|f| f.iter().all(|c| c.r > 0 && c.r < 200 && c.g > 0 && c.g < 200));
    assert!(blended, "no frame between red and green was sent: {:?}", rig.a.since(seen).iter().map(|f| f[0]).collect::<Vec<_>>());
}

/// Start-up: the saved active scene plays through the same function `main` calls, with no fade, and
/// a group whose effect is gone is dark and named.
#[tokio::test]
async fn start_up_applies_the_active_scene() {
    let mut scenes = scenes_file();
    scenes.scenes[0].groups[1].plays = plays("html:deleted");
    let rig = rig_unstarted(scenes, &[]).await;
    assert!(!rig.app.scene.is_on(), "before start-up the engine runs no scene");
    canvas_daemon::scenes::restore_active(&rig.app).await;
    assert!(rig.app.scene.is_on());
    shows(&rig.a, rgb(RED), "the saved scene's first group").await;
    shows(&rig.b, Rgb8::BLACK, "the group whose effect is gone is dark").await;
    assert!(rig.app.scene.failures().get("right").is_some_and(|why| why.contains("deleted")));
    // No fade at start-up: no frame between the colours the engine has not shown.
}

// ---------------------------------------------------------------- moving groups, writing the list (#368, #371)

/// The two routes of #368 and #371, driven in-process on the fakes (no port 9430).
mod scene_ops {
    use super::*;
    use canvas_proto::api::{GroupMove, GroupMoved, NewGroup, SceneCreate, SceneDryRun, SceneWrite, ScenesWrite};

    /// `main` (active, rev 1): left = A red, right = B blue. `other` (rev 1): all = A and B green.
    /// `spare` (rev 1): no group at all.
    fn ops_file() -> ScenesFile {
        let mut file = scenes_file();
        file.scenes.push(Scene { id: "spare".into(), name: "Spare".into(), rev: 1, groups: Vec::new(), extra: Default::default() });
        file
    }

    async fn ops_rig() -> Rig {
        let rig = rig_with(ops_file()).await;
        persist(&rig).await;
        rig
    }

    /// Writes the store's scenes to `scenes.json` now, so a later test can compare the file's bytes.
    async fn persist(rig: &Rig) {
        rig.app.store.read().await.save_scenes().expect("the scenes are written");
    }

    fn file_bytes(rig: &Rig) -> Option<Vec<u8>> {
        std::fs::read(rig.home.path.join("scenes.json")).ok()
    }

    async fn all_scenes(rig: &Rig) -> Vec<Scene> {
        rig.app.store.read().await.scenes.scenes.clone()
    }

    fn mv_body(to: &str, copy: bool, rev_from: u64, rev_to: u64, dry_run: bool) -> serde_json::Value {
        serde_json::to_value(GroupMove { to: to.into(), copy, expected_rev_from: rev_from, expected_rev_to: rev_to, dry_run })
            .unwrap()
    }

    async fn mv(
        rig: &Rig,
        from: &str,
        group: &str,
        body: serde_json::Value,
    ) -> (StatusCode, serde_json::Value) {
        let path = route(routes::GROUP_MOVE, &[("id", from), ("group", group)]);
        send(rig, "POST", &path, Some(body)).await
    }

    fn moved(json: serde_json::Value) -> GroupMoved {
        serde_json::from_value(json).expect("a GroupMoved")
    }

    fn ids(scene: &Scene) -> Vec<&str> {
        scene.groups.iter().map(|g| g.id.as_str()).collect()
    }

    fn write(scenes: Vec<(Scene, u64)>, order: Option<&[&str]>, expected: Option<&[&str]>) -> serde_json::Value {
        let list = |o: &[&str]| o.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        serde_json::to_value(ScenesWrite {
            scenes: scenes.into_iter().map(|(scene, expected_rev)| SceneWrite { scene, expected_rev }).collect(),
            order: order.map(list),
            expected_order: expected.map(list),
        })
        .unwrap()
    }

    // ---- move

    #[tokio::test]
    async fn a_move_takes_the_lights_out_of_the_target_groups() {
        let rig = ops_rig().await;
        let (status, answer) = mv(&rig, "main", "left", mv_body("other", false, 1, 1, false)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let done = moved(answer);
        assert!(done.saved);
        assert_eq!(done.group_id, "left");
        assert_eq!(done.taken.len(), 1);
        assert_eq!((done.taken[0].group_id.as_str(), done.taken[0].lights.clone()), ("all", vec!["fake:a#z0".to_string()]));
        assert!(done.emptied.is_empty());
        let other = stored(&rig, "other").await;
        assert_eq!(ids(&other), ["all", "left"], "the moved group lands at the end");
        assert_eq!(other.groups[0].members, ["fake:b#z0"], "A was taken out of `all`");
        let main = stored(&rig, "main").await;
        assert_eq!(ids(&main), ["right"]);
        assert_eq!((main.rev, other.rev), (2, 2));
        assert_eq!(done.scenes, vec![main, other], "the answer is [from, to] after");
        let on_disk: ScenesFile = serde_json::from_slice(&file_bytes(&rig).unwrap()).unwrap();
        assert_eq!(on_disk, rig.app.store.read().await.scenes, "one save wrote both scenes");
    }

    #[tokio::test]
    async fn a_move_that_empties_a_group_removes_it() {
        let rig = ops_rig().await;
        // `all` holds A and B: moving it to `main` takes both lights, which empties `left` and `right`.
        let (status, answer) = mv(&rig, "other", "all", mv_body("main", false, 1, 1, false)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let done = moved(answer);
        assert_eq!(done.emptied, ["LEFT", "RIGHT"]);
        assert_eq!(done.taken.len(), 2);
        let main = stored(&rig, "main").await;
        assert_eq!(ids(&main), ["all"]);
        assert!(stored(&rig, "other").await.groups.is_empty(), "the source may be left with no group");
    }

    #[tokio::test]
    async fn move_keeps_the_id_when_free_and_mints_when_taken() {
        let rig = ops_rig().await;
        let (_, answer) = mv(&rig, "main", "left", mv_body("spare", false, 1, 1, false)).await;
        assert_eq!(moved(answer).group_id, "left", "the target had no `left`: the id stays");

        // Now `other` holds `all` (A, B); `spare` holds `left` (A). Move `all` there: it takes A
        // out of `left`, which is removed, so the id `all` is free anyway. Make the id collide
        // with a group that keeps a light instead: a group `all` in `spare` on another light.
        let rig = ops_rig().await;
        {
            let mut store = rig.app.store.write().await;
            let spare = store.scenes.scenes.iter_mut().find(|s| s.id == "spare").unwrap();
            spare.groups.push(group("left", &["fake:b#z0"], "solid", color(BLUE)));
        }
        let (status, answer) = mv(&rig, "main", "left", mv_body("spare", false, 1, 1, false)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let done = moved(answer);
        assert_eq!(done.group_id, "left-2", "the target keeps its own `left`");
        let spare = stored(&rig, "spare").await;
        assert_eq!(ids(&spare), ["left", "left-2"]);
        assert_eq!(spare.groups[1].members, ["fake:a#z0"]);
    }

    #[tokio::test]
    async fn copy_mints_a_fresh_id() {
        let rig = ops_rig().await;
        let (status, answer) = mv(&rig, "main", "left", mv_body("spare", true, 1, 1, false)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let done = moved(answer);
        assert_eq!(done.group_id, "left-2", "a copy never keeps the id, even into a scene that lacks it");
        assert_eq!(ids(&stored(&rig, "spare").await), ["left-2"]);
    }

    #[tokio::test]
    async fn copy_keeps_the_source_byte_for_byte() {
        let rig = ops_rig().await;
        let before = serde_json::to_vec(&stored(&rig, "main").await).unwrap();
        let (status, answer) = mv(&rig, "main", "left", mv_body("other", true, 1, 1, false)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let after = serde_json::to_vec(&stored(&rig, "main").await).unwrap();
        assert_eq!(before, after, "the source is the same bytes, rev 1 included");
        let done = moved(answer);
        assert_eq!(done.scenes[0], done.before[0], "the answer says so too");
        assert_eq!(stored(&rig, "other").await.rev, 2, "only the target's rev rose");
        let on_disk: ScenesFile = serde_json::from_slice(&file_bytes(&rig).unwrap()).unwrap();
        assert_eq!(on_disk.scenes[0], stored(&rig, "main").await);
    }

    #[tokio::test]
    async fn a_move_of_a_group_whose_lights_sit_in_two_groups_of_the_target_takes_from_both() {
        let rig = ops_rig().await;
        // `other.all` holds A and B; `main.left` holds A, `main.right` holds B. Move `all` into
        // `main`: A and B come out of two different groups.
        let (status, answer) = mv(&rig, "other", "all", mv_body("main", false, 1, 1, false)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let done = moved(answer);
        let from_groups: Vec<_> = done.taken.iter().map(|t| (t.group_id.as_str(), t.lights.len())).collect();
        assert_eq!(from_groups, [("left", 1), ("right", 1)]);
        let main = stored(&rig, "main").await;
        let mut lights: Vec<_> = main.groups.iter().flat_map(|g| g.members.clone()).collect();
        lights.sort();
        assert_eq!(lights, ["fake:a#z0", "fake:b#z0"], "each light is in exactly one group");
    }

    #[tokio::test]
    async fn move_to_the_same_scene_is_422() {
        let rig = ops_rig().await;
        let before = all_scenes(&rig).await;
        let (status, answer) = mv(&rig, "main", "left", mv_body("main", false, 1, 1, false)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        assert_eq!(answer["message"], "A group goes to another scene.");
        assert_eq!(all_scenes(&rig).await, before);
    }

    #[tokio::test]
    async fn move_with_a_stale_rev_is_409_which_from_and_which_to() {
        let rig = ops_rig().await;
        let before = all_scenes(&rig).await;
        let bytes = file_bytes(&rig);
        let (status, answer) = mv(&rig, "main", "left", mv_body("other", false, 99, 1, false)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{answer}");
        assert_eq!(answer["error"], "conflict");
        assert_eq!(answer["which"], "from");
        assert_eq!(answer["scene"]["id"], "main", "the body carries the stale scene as it is now");
        assert_eq!(answer["scene"]["rev"], 1);
        let (status, answer) = mv(&rig, "main", "left", mv_body("other", false, 1, 99, false)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{answer}");
        assert_eq!(answer["which"], "to");
        assert_eq!(answer["scene"]["id"], "other");
        assert_eq!(all_scenes(&rig).await, before, "a 409 writes nothing");
        assert_eq!(file_bytes(&rig), bytes);
    }

    #[tokio::test]
    async fn move_of_an_unknown_group_or_scene_is_404() {
        let rig = ops_rig().await;
        // The control: the same call with a real group answers (the route exists).
        let (status, _) = mv(&rig, "main", "left", mv_body("other", false, 1, 1, true)).await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = mv(&rig, "main", "nope", mv_body("other", false, 1, 1, false)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _) = mv(&rig, "main", "left", mv_body("nowhere", false, 1, 1, false)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _) = mv(&rig, "nowhere", "left", mv_body("other", false, 1, 1, false)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    /// `other` holds two HTML groups (A and B); `main` holds a third HTML group on a third light.
    async fn html_rig() -> Rig {
        let rig = ops_rig().await;
        add_third_light(&rig).await;
        {
            let mut store = rig.app.store.write().await;
            for scene in &mut store.scenes.scenes {
                match scene.id.as_str() {
                    "other" => {
                        scene.groups = vec![
                            group("h1", &["fake:a#z0"], "html:one", Props::new()),
                            group("h2", &["fake:b#z0"], "html:two", Props::new()),
                        ]
                    }
                    "main" => scene.groups = vec![group("h3", &["fake:c#z0"], "html:three", Props::new())],
                    _ => {}
                }
            }
        }
        persist(&rig).await;
        rig
    }

    #[tokio::test]
    async fn moving_an_html_group_into_an_html_scene_is_422() {
        let rig = html_rig().await;
        let before = all_scenes(&rig).await;
        let bytes = file_bytes(&rig);
        let (status, answer) = mv(&rig, "main", "h3", mv_body("other", false, 1, 1, false)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        let message = answer["message"].as_str().unwrap_or_default();
        assert!(message.contains(HTML_LIMIT_SENTENCE), "the daemon's sentence: {message}");
        assert_eq!(all_scenes(&rig).await, before);
        assert_eq!(file_bytes(&rig), bytes, "nothing was written");
    }

    // ---- dry run, failed save, atomicity

    #[tokio::test]
    async fn dry_run_saves_nothing() {
        let rig = ops_rig().await;
        let bytes = file_bytes(&rig);
        let before = all_scenes(&rig).await;
        let (status, answer) = mv(&rig, "main", "left", mv_body("other", false, 1, 1, true)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let probe = moved(answer);
        assert!(!probe.saved, "a dry run says it saved nothing");
        assert_eq!(file_bytes(&rig), bytes, "the file's bytes are the same");
        assert_eq!(all_scenes(&rig).await, before, "the store is the same, revs included");
        // The real move answers the same body, with saved: true.
        let (_, answer) = mv(&rig, "main", "left", mv_body("other", false, 1, 1, false)).await;
        let real = moved(answer);
        assert_eq!(GroupMoved { saved: false, ..real }, probe, "the dry run is the real answer");
    }

    #[tokio::test]
    async fn a_dry_run_still_refuses_what_the_real_move_refuses() {
        let rig = html_rig().await;
        let (status, _) = mv(&rig, "main", "h3", mv_body("other", false, 1, 1, true)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        let (status, _) = mv(&rig, "main", "h3", mv_body("other", false, 7, 1, true)).await;
        assert_eq!(status, StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn a_failed_save_leaves_both_scenes_as_they_were() {
        let rig = ops_rig().await;
        let before = all_scenes(&rig).await;
        let bytes = file_bytes(&rig);
        // The scenes file refuses a write: both replaced scenes must come back.
        rig.app.store.write().await.scenes_blocked = true;
        let (status, answer) = mv(&rig, "main", "left", mv_body("other", false, 1, 1, false)).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{answer}");
        assert_eq!(all_scenes(&rig).await, before, "the first scene was put back, and so was the second");
        assert_eq!(file_bytes(&rig), bytes, "the file on disk is the old file");
        // The same for the whole-list write.
        let (status, _) = send(&rig, "PUT", routes::SCENES, Some(write(vec![], Some(&["other", "main", "spare"]), None))).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(all_scenes(&rig).await, before, "the order is back too");
    }

    /// The second half fails its checks (the target would hold three HTML groups) while the first
    /// half (the source) is perfectly saveable: the first half must not be written either.
    #[tokio::test]
    async fn a_move_whose_second_scene_fails_writes_the_first_scene_neither() {
        let rig = html_rig().await;
        let bytes = file_bytes(&rig);
        let (status, _) = mv(&rig, "main", "h3", mv_body("other", false, 1, 1, false)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(ids(&stored(&rig, "main").await), ["h3"], "the source still holds the group");
        assert_eq!(stored(&rig, "main").await.rev, 1);
        assert_eq!(file_bytes(&rig), bytes);
    }

    // ---- the engine

    #[tokio::test]
    async fn moving_a_group_of_the_active_scene_reapplies_it() {
        let rig = ops_rig().await;
        let built = rig.app.scene.builds();
        // `right` (B, blue) leaves the playing scene: its shape changes, so the engine takes the
        // scene again.
        let (status, answer) = mv(&rig, "main", "right", mv_body("other", false, 1, 1, false)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert!(rig.app.scene.builds() > built, "the playing scene was applied again");
        shows(&rig.a, rgb(RED), "the group that stayed still plays").await;
    }

    #[tokio::test]
    async fn moving_a_group_into_the_active_scene_puts_it_on_the_lights_and_undo_takes_it_off() {
        let rig = ops_rig().await;
        let built = rig.app.scene.builds();
        let seen = (rig.a.seen(), rig.b.seen());
        // Copy `all` (green on A and B) into the playing scene: it takes both lights.
        let (status, answer) = mv(&rig, "other", "all", mv_body("main", true, 1, 1, false)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let done = moved(answer);
        assert!(rig.app.scene.builds() > built, "the playing scene was applied again");
        shows_after(&rig.a, seen.0, rgb(GREEN), "A plays the copied group").await;
        shows_after(&rig.b, seen.1, rgb(GREEN), "B plays the copied group").await;

        // Undo: the whole-list write with the scenes as they were.
        let seen = (rig.a.seen(), rig.b.seen());
        let built = rig.app.scene.builds();
        let back: Vec<(Scene, u64)> = done.before.iter().cloned().zip(done.scenes.iter().map(|s| s.rev)).collect();
        let (status, answer) = send(&rig, "PUT", routes::SCENES, Some(write(back, None, None))).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert!(rig.app.scene.builds() > built, "the undo applied the playing scene again");
        shows_after(&rig.a, seen.0, rgb(RED), "A is back to its own group").await;
        shows_after(&rig.b, seen.1, rgb(BLUE), "B is back to its own group").await;
    }

    #[tokio::test]
    async fn moving_between_two_scenes_that_do_not_play_leaves_the_lights_alone() {
        let rig = ops_rig().await;
        let built = rig.app.scene.builds();
        let (status, _) = mv(&rig, "other", "all", mv_body("spare", false, 1, 1, false)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(rig.app.scene.builds(), built, "the engine was not told");
    }

    // ---- PUT /api/v1/scenes

    #[tokio::test]
    async fn scenes_write_restores_both_scenes_and_bumps_rev() {
        let rig = ops_rig().await;
        let before = all_scenes(&rig).await;
        let (_, answer) = mv(&rig, "main", "left", mv_body("other", false, 1, 1, false)).await;
        let done = moved(answer);
        // A later edit bumped `main` again: the undo reads the current revs, not the move's.
        let back = vec![(done.before[0].clone(), 2), (done.before[1].clone(), 2)];
        let (status, answer) = send(&rig, "PUT", routes::SCENES, Some(write(back, None, None))).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let now = all_scenes(&rig).await;
        assert_eq!(now[0].groups, before[0].groups);
        assert_eq!(now[1].groups, before[1].groups);
        assert_eq!((now[0].rev, now[1].rev), (3, 3), "rev is the current one plus 1, never the old one");
        let on_disk: ScenesFile = serde_json::from_slice(&file_bytes(&rig).unwrap()).unwrap();
        assert_eq!(on_disk.scenes, now, "one save wrote both");
        let list: ScenesResponse = serde_json::from_value(answer).unwrap();
        assert_eq!(list.scenes, now, "the answer is the whole list");
    }

    #[tokio::test]
    async fn scenes_write_with_one_stale_rev_writes_nothing() {
        let rig = ops_rig().await;
        let before = all_scenes(&rig).await;
        let bytes = file_bytes(&rig);
        let mut renamed = before[0].clone();
        renamed.name = "Renamed".into();
        let mut other = before[1].clone();
        other.name = "Also renamed".into();
        // The FIRST scene is current, the SECOND is stale: neither may be written.
        let (status, answer) =
            send(&rig, "PUT", routes::SCENES, Some(write(vec![(renamed, 1), (other, 99)], None, None))).await;
        assert_eq!(status, StatusCode::CONFLICT, "{answer}");
        assert_eq!(answer["scene"]["id"], "other", "the body names the stale scene");
        assert_eq!(answer["scene"]["rev"], 1);
        assert!(answer.get("which").is_none() && answer.get("order").is_none());
        assert_eq!(all_scenes(&rig).await, before, "the current scene was not written");
        assert_eq!(file_bytes(&rig), bytes);
    }

    #[tokio::test]
    async fn scenes_write_refuses_three_html_groups() {
        let rig = html_rig().await;
        let before = all_scenes(&rig).await;
        let bytes = file_bytes(&rig);
        let mut scene = before[1].clone();
        scene.groups.push(group("h3", &["fake:c#z0"], "html:three", Props::new()));
        // A second, perfectly good scene rides along: it must not be written either.
        let mut fine = before[0].clone();
        fine.name = "Fine".into();
        let (status, answer) =
            send(&rig, "PUT", routes::SCENES, Some(write(vec![(fine, 1), (scene, 1)], None, None))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        let message = answer["message"].as_str().unwrap_or_default();
        assert!(message.contains(HTML_LIMIT_SENTENCE), "the daemon's sentence: {message}");
        assert_eq!(all_scenes(&rig).await, before);
        assert_eq!(file_bytes(&rig), bytes);
    }

    #[tokio::test]
    async fn scenes_write_refuses_what_validate_scene_refuses() {
        let rig = ops_rig().await;
        let before = all_scenes(&rig).await;
        let mut scene = before[0].clone();
        scene.groups[1].members.push("fake:a#z0".into());
        let (status, answer) = send(&rig, "PUT", routes::SCENES, Some(write(vec![(scene, 1)], None, None))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        // The response layer replaces device ids in error text with "the device" (P6/F2).
        assert_eq!(answer["message"], "light the device is in more than one group");
        assert_eq!(all_scenes(&rig).await, before);
    }

    #[tokio::test]
    async fn scenes_write_order_is_a_permutation_or_422() {
        let rig = ops_rig().await;
        let before = all_scenes(&rig).await;
        let bytes = file_bytes(&rig);
        let sentence = "The order must name every scene once.";
        // A missing id, an extra id, a repeated id: all 422, nothing written.
        for bad in [vec!["other", "main"], vec!["other", "main", "spare", "ghost"], vec!["main", "main", "other"]] {
            let (status, answer) = send(&rig, "PUT", routes::SCENES, Some(write(vec![], Some(&bad), None))).await;
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad:?}: {answer}");
            assert_eq!(answer["message"], sentence, "{bad:?}");
        }
        assert_eq!(all_scenes(&rig).await, before);
        assert_eq!(file_bytes(&rig), bytes);
        // A permutation is written; the revs do not change and the active scene stays.
        let built = rig.app.scene.builds();
        let (status, answer) =
            send(&rig, "PUT", routes::SCENES, Some(write(vec![], Some(&["spare", "main", "other"]), Some(&["main", "other", "spare"])))).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let list: ScenesResponse = serde_json::from_value(answer).unwrap();
        let order: Vec<_> = list.scenes.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(order, ["spare", "main", "other"]);
        assert!(list.scenes.iter().all(|s| s.rev == 1), "an order write bumps no rev");
        assert_eq!(list.active, "main");
        let on_disk: ScenesFile = serde_json::from_slice(&file_bytes(&rig).unwrap()).unwrap();
        assert_eq!(on_disk.scenes.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["spare", "main", "other"]);
        assert_eq!(rig.app.scene.builds(), built, "an order write does not touch the engine");
    }

    #[tokio::test]
    async fn scenes_write_with_a_missing_id_in_the_order_is_422() {
        let rig = ops_rig().await;
        let (status, answer) =
            send(&rig, "PUT", routes::SCENES, Some(write(vec![], Some(&["main", "other"]), Some(&["main", "other", "spare"])))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        assert_eq!(answer["message"], "The order must name every scene once.");
    }

    #[tokio::test]
    async fn scenes_write_with_a_stale_order_is_409() {
        let rig = ops_rig().await;
        let bytes = file_bytes(&rig);
        let (status, answer) =
            send(&rig, "PUT", routes::SCENES, Some(write(vec![], Some(&["spare", "main", "other"]), Some(&["other", "main", "spare"])))).await;
        assert_eq!(status, StatusCode::CONFLICT, "{answer}");
        assert_eq!(answer["error"], "conflict");
        assert_eq!(answer["order"], serde_json::json!(["main", "other", "spare"]), "the body carries the current order");
        assert!(answer.get("scene").is_none());
        assert_eq!(file_bytes(&rig), bytes, "nothing was written");
    }

    #[tokio::test]
    async fn scenes_write_with_a_stale_order_writes_no_scene_either() {
        let rig = ops_rig().await;
        let before = all_scenes(&rig).await;
        let mut renamed = before[0].clone();
        renamed.name = "Renamed".into();
        let (status, _) = send(
            &rig,
            "PUT",
            routes::SCENES,
            Some(write(vec![(renamed, 1)], Some(&["spare", "main", "other"]), Some(&["other", "main", "spare"]))),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(all_scenes(&rig).await, before);
    }

    #[tokio::test]
    async fn scenes_write_with_an_unknown_or_repeated_id_is_422() {
        let rig = ops_rig().await;
        let before = all_scenes(&rig).await;
        let bytes = file_bytes(&rig);
        let ghost = Scene { id: "ghost".into(), name: "Ghost".into(), rev: 1, groups: Vec::new(), extra: Default::default() };
        let (status, answer) = send(&rig, "PUT", routes::SCENES, Some(write(vec![(ghost, 1)], None, None))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        assert_eq!(answer["message"], "there is no scene with the id ghost");
        let twice = vec![(before[0].clone(), 1), (before[0].clone(), 1)];
        let (status, answer) = send(&rig, "PUT", routes::SCENES, Some(write(twice, None, None))).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        assert_eq!(answer["message"], "the scene main is named twice");
        assert_eq!(all_scenes(&rig).await, before);
        assert_eq!(file_bytes(&rig), bytes);
    }

    #[tokio::test]
    async fn scenes_write_with_the_same_order_is_a_200_with_no_write() {
        let rig = ops_rig().await;
        let bytes = file_bytes(&rig);
        let (status, _) =
            send(&rig, "PUT", routes::SCENES, Some(write(vec![], Some(&["main", "other", "spare"]), Some(&["main", "other", "spare"])))).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(file_bytes(&rig), bytes);
    }

    // ---- who may call them

    /// A request the way a hostile or careless caller makes it, with the headers named.
    async fn raw(
        rig: &Rig,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: serde_json::Value,
    ) -> (StatusCode, String) {
        let mut request = Request::builder().method(method).uri(path).header("content-type", "application/json");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = rig.router.clone().oneshot(request.body(Body::from(body.to_string())).unwrap()).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        (status, json["error"].as_str().unwrap_or_default().to_string())
    }

    /// The new routes refuse a request without the token, with the wrong token, from a browser
    /// origin and from a foreign host exactly as `PUT /api/v1/scenes/{id}` does.
    #[tokio::test]
    async fn the_new_routes_refuse_what_put_scene_refuses() {
        let rig = ops_rig().await;
        let before = all_scenes(&rig).await;
        let bearer = format!("Bearer {TOKEN}");
        let cases: [(&str, Vec<(&str, &str)>); 4] = [
            ("no token", vec![("host", "127.0.0.1:9430")]),
            ("wrong token", vec![("host", "127.0.0.1:9430"), ("authorization", "Bearer not-the-token")]),
            ("browser origin", vec![("host", "127.0.0.1:9430"), ("origin", "https://evil.example"), ("authorization", &bearer)]),
            ("foreign host", vec![("host", "evil.example"), ("authorization", &bearer)]),
        ];
        let scene_path = route(routes::SCENE, &[("id", "main")]);
        let put_scene_body = serde_json::to_value(ScenePut { scene: before[0].clone(), expected_rev: 1, dry_run: false }).unwrap();
        let move_path = route(routes::GROUP_MOVE, &[("id", "main"), ("group", "left")]);
        for (what, headers) in &cases {
            let reference = raw(&rig, "PUT", &scene_path, headers, put_scene_body.clone()).await;
            assert!(
                reference.0 == StatusCode::UNAUTHORIZED || reference.0 == StatusCode::FORBIDDEN,
                "{what}: the reference route refuses ({reference:?})"
            );
            let mover = raw(&rig, "POST", &move_path, headers, mv_body("other", false, 1, 1, false)).await;
            assert_eq!(mover, reference, "{what}: the move route answers as PUT /scenes/{{id}} does");
            let writer = raw(&rig, "PUT", routes::SCENES, headers, write(vec![], Some(&["other", "main", "spare"]), None)).await;
            assert_eq!(writer, reference, "{what}: the whole-list write answers as PUT /scenes/{{id}} does");
        }
        assert_eq!(all_scenes(&rig).await, before, "a refused request changed nothing");
        // The control: with the token both routes answer, so the refusals above are the guard's
        // and not a missing route's.
        let (status, _) = send(&rig, "POST", &move_path, Some(mv_body("other", false, 1, 1, true))).await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = send(&rig, "PUT", routes::SCENES, Some(write(vec![], Some(&["other", "main", "spare"]), None))).await;
        assert_eq!(status, StatusCode::OK);
    }

    // ---- POST /api/v1/scenes with groups, and dry runs (#377)

    fn new_group(name: &str, members: &[&str], effect: &str) -> NewGroup {
        NewGroup {
            name: name.into(),
            members: members.iter().map(|m| m.to_string()).collect(),
            plays: Plays::Effect { effect: effect.into(), props: Props::new() },
            mode: GroupMode::FlowAcross,
            brightness: 100,
            sequence: None,
        }
    }

    /// A group that plays nothing: no effect has to exist for the group rules to be checked.
    fn off_group(name: &str, members: &[&str]) -> NewGroup {
        NewGroup { plays: Plays::Off, ..new_group(name, members, "solid") }
    }

    fn create_body(
        name: &str,
        groups: Option<Vec<NewGroup>>,
        copy_of: Option<&str>,
        dry_run: bool,
    ) -> serde_json::Value {
        serde_json::to_value(SceneCreate { name: name.into(), copy_of: copy_of.map(str::to_string), groups, dry_run })
            .unwrap()
    }

    async fn create(rig: &Rig, body: serde_json::Value) -> (StatusCode, serde_json::Value) {
        send(rig, "POST", routes::SCENES, Some(body)).await
    }

    /// The scene the route would save, from a dry run's answer.
    fn dry_run_of(json: serde_json::Value) -> SceneDryRun {
        serde_json::from_value(json).expect("a SceneDryRun")
    }

    /// The whole scenes file as the store holds it, so a test can compare it with the disk.
    async fn stored_file(rig: &Rig) -> ScenesFile {
        rig.app.store.read().await.scenes.clone()
    }

    #[tokio::test]
    async fn create_with_groups_saves_one_scene() {
        let rig = ops_rig().await;
        let bytes = file_bytes(&rig);
        let active = rig.app.store.read().await.scenes.active.clone();
        let built = rig.app.scene.builds();
        // `other` already holds `all` and `main` holds `left`: each id is minted against every
        // group of every scene, as a copy's are.
        let groups = vec![
            new_group("All", &["fake:a#z0"], "solid"),
            new_group("Left", &["fake:b#z0"], "solid"),
        ];
        let (status, answer) = create(&rig, create_body("Night", Some(groups), None, false)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let scene = scene_of(answer);
        assert_eq!((scene.id.as_str(), scene.name.as_str(), scene.rev), ("night", "Night", 1));
        assert_eq!(
            scene.groups.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(),
            ["all-2", "left-2"],
            "the ids are minted from the names, against every scene"
        );
        assert_eq!(scene.groups[0].members, ["fake:a#z0"]);
        assert_eq!(scene.groups[1].members, ["fake:b#z0"]);
        let now = all_scenes(&rig).await;
        assert_eq!(now.last(), Some(&scene), "one scene, at the end, as the answer says");
        let on_disk: ScenesFile = serde_json::from_slice(&file_bytes(&rig).unwrap()).unwrap();
        assert_eq!(on_disk, stored_file(&rig).await, "ONE save wrote the whole file");
        assert_ne!(file_bytes(&rig), bytes, "the one save changed the file");
        assert_eq!(rig.app.store.read().await.scenes.active, active, "the new scene is not active");
        assert_eq!(rig.app.scene.builds(), built, "the engine was not told");
    }

    #[tokio::test]
    async fn create_with_groups_runs_the_scene_rules() {
        let rig = ops_rig().await;
        add_third_light(&rig).await;
        let before = all_scenes(&rig).await;
        let bytes = file_bytes(&rig);

        // The spine's rules, through the door a PUT goes through.
        let twice = vec![
            new_group("Fans", &["fake:a#z0"], "solid"),
            new_group("Desk", &["fake:a#z0"], "solid"),
        ];
        let (status, answer) = create(&rig, create_body("Night", Some(twice), None, false)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        // The response layer replaces device ids in error text with "the device" (P6/F2).
        assert_eq!(answer["message"], "light the device is in more than one group");

        let ghost = vec![off_group("Fans", &["fake:ghost#z0"])];
        let (status, answer) = create(&rig, create_body("Night", Some(ghost), None, false)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        assert_eq!(answer["message"], "there is no light the device");

        // The HTML limit is the daemon's own (two runtimes), with its own sentence.
        let count = canvas_proto::scene::SCENE_HTML_MAX + 1;
        let lights = ["fake:a#z0", "fake:b#z0", "fake:c#z0"];
        let html: Vec<NewGroup> = lights
            .iter()
            .enumerate()
            .map(|(at, light)| new_group(&format!("H{}", at + 1), &[*light], &format!("html:{}", at + 1)))
            .collect();
        assert_eq!(html.len(), count);
        let (status, answer) = create(&rig, create_body("Night", Some(html), None, false)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        let message = answer["message"].as_str().unwrap_or_default();
        assert_eq!(message, canvas_daemon::scenes::html_limit_sentence(count), "the daemon's sentence");

        // A name past the limit, for the scene and for a group.
        let long = "x".repeat(canvas_proto::scene::SCENE_NAME_MAX + 1);
        let (status, answer) = create(&rig, create_body(&long, Some(vec![off_group("Fans", &["fake:a#z0"])]), None, false)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        let message = answer["message"].as_str().unwrap_or_default();
        assert_eq!(
            message,
            format!("a scene's name is at most {} characters", canvas_proto::scene::SCENE_NAME_MAX)
        );
        let long_group = "y".repeat(canvas_proto::scene::GROUP_NAME_MAX + 1);
        let (status, answer) = create(&rig, create_body("Night", Some(vec![off_group(&long_group, &["fake:a#z0"])]), None, false)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        let message = answer["message"].as_str().unwrap_or_default();
        assert!(message.contains("is too long"), "the spine's name sentence: {message}");

        assert_eq!(all_scenes(&rig).await, before, "no refused create left a scene");
        assert_eq!(file_bytes(&rig), bytes, "no refused create wrote the file");
    }

    #[tokio::test]
    async fn create_dry_run_saves_nothing() {
        let rig = ops_rig().await;
        let bytes = file_bytes(&rig);
        let before = all_scenes(&rig).await;
        let groups = vec![
            new_group("Fans", &["fake:a#z0"], "solid"),
            new_group("Desk", &["fake:b#z0"], "solid"),
        ];
        let (status, answer) = create(&rig, create_body("Night", Some(groups.clone()), None, true)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let probe = dry_run_of(answer);
        assert!(!probe.saved, "a dry run says it saved nothing");
        assert_eq!((probe.scene.id.as_str(), probe.scene.rev), ("night", 1));
        assert_eq!(
            probe.scene.groups.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(),
            ["fans", "desk"],
            "the answer carries the minted ids"
        );
        assert_eq!(all_scenes(&rig).await, before, "the store is the same, every rev included");
        assert_eq!(file_bytes(&rig), bytes, "the file's bytes are the same");
        // The real create answers that very scene.
        let (status, answer) = create(&rig, create_body("Night", Some(groups), None, false)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(scene_of(answer), probe.scene, "the dry run carried what would be saved");
    }

    /// A dry run answers what the real write would: a scenes file that cannot be written is a
    /// 503 for the create and for the save, and nothing changes.
    #[tokio::test]
    async fn a_dry_run_refuses_when_the_scenes_cannot_be_saved() {
        let rig = ops_rig().await;
        let before = all_scenes(&rig).await;
        let bytes = file_bytes(&rig);
        rig.app.store.write().await.scenes_blocked = true;
        let groups = vec![new_group("Fans", &["fake:a#z0"], "solid")];
        let (status, answer) = create(&rig, create_body("Night", Some(groups), None, true)).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{answer}");
        let scene = stored(&rig, "main").await;
        let path = route(routes::SCENE, &[("id", "main")]);
        let body = serde_json::to_value(ScenePut { scene, expected_rev: 1, dry_run: true }).unwrap();
        let (status, answer) = send(&rig, "PUT", &path, Some(body)).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{answer}");
        assert_eq!(all_scenes(&rig).await, before, "the store is as it was");
        assert_eq!(file_bytes(&rig), bytes, "the file's bytes are the same");
    }

    #[tokio::test]
    async fn a_failed_save_leaves_no_scene() {
        let rig = ops_rig().await;
        let before = all_scenes(&rig).await;
        let bytes = file_bytes(&rig);
        // The scenes file refuses a write: the pushed scene must come back out.
        rig.app.store.write().await.scenes_blocked = true;
        let groups = vec![new_group("Fans", &["fake:a#z0"], "solid")];
        let (status, answer) = create(&rig, create_body("Night", Some(groups), None, false)).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{answer}");
        assert_eq!(all_scenes(&rig).await, before, "no scene was left in the store");
        assert_eq!(file_bytes(&rig), bytes, "the file on disk is the old file");
    }

    #[tokio::test]
    async fn put_dry_run_saves_nothing() {
        let rig = ops_rig().await;
        let bytes = file_bytes(&rig);
        let before = all_scenes(&rig).await;
        let built = rig.app.scene.builds();
        let mut scene = stored(&rig, "main").await;
        scene.groups[1].brightness = 40;
        let path = route(routes::SCENE, &[("id", "main")]);
        let body = serde_json::to_value(ScenePut { scene: scene.clone(), expected_rev: 1, dry_run: true }).unwrap();
        let (status, answer) = send(&rig, "PUT", &path, Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let probe = dry_run_of(answer);
        assert!(!probe.saved);
        assert_eq!(probe.scene.rev, 2, "the rev it would be saved at");
        assert_eq!(probe.scene.groups[1].brightness, 40, "the answer carries the change");
        assert_eq!(stored(&rig, "main").await.rev, 1, "the rev was not bumped");
        assert_eq!(all_scenes(&rig).await, before, "the store is as it was");
        assert_eq!(file_bytes(&rig), bytes, "the file's bytes are the same");
        assert_eq!(rig.app.scene.builds(), built, "the engine was not told, though the scene plays");

        // A stale expected_rev is still a 409 in a dry run, and writes nothing.
        let stale = serde_json::to_value(ScenePut { scene, expected_rev: 99, dry_run: true }).unwrap();
        let (status, answer) = send(&rig, "PUT", &path, Some(stale)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{answer}");
        assert_eq!(answer["error"], "conflict");
        assert_eq!(file_bytes(&rig), bytes);
    }

    #[tokio::test]
    async fn create_without_groups_is_unchanged() {
        let rig = ops_rig().await;
        // One group of every light, Off, as the route always made it.
        let (status, answer) = create(&rig, create_body("Night", None, None, false)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let scene = scene_of(answer.clone());
        assert_eq!((scene.id.as_str(), scene.rev), ("night", 1));
        assert_eq!(scene.groups.len(), 1);
        assert_eq!(scene.groups[0].members, ["fake:a#z0", "fake:b#z0"]);
        assert_eq!(scene.groups[0].plays, Plays::Off);
        assert!(answer.get("saved").is_none(), "a real create answers a Scene, as it always did");
        // A copy still copies under fresh ids.
        let (status, answer) = create(&rig, create_body("Copy", None, Some("other"), false)).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let copied = scene_of(answer);
        assert_eq!(
            copied.groups.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(),
            ["all-2"],
            "a copy mints its ids as it did"
        );
        assert_eq!(copied.groups[0].members, ["fake:a#z0", "fake:b#z0"]);
    }

    #[tokio::test]
    async fn groups_and_copy_of_together_is_refused() {
        let rig = ops_rig().await;
        let before = all_scenes(&rig).await;
        let bytes = file_bytes(&rig);
        let body = create_body("Night", Some(vec![off_group("Fans", &["fake:a#z0"])]), Some("other"), false);
        let (status, answer) = create(&rig, body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
        assert_eq!(answer["error"], "validation");
        assert_eq!(
            answer["message"],
            "A scene takes either a copy of another scene or its own groups, not both."
        );
        assert_eq!(all_scenes(&rig).await, before);
        assert_eq!(file_bytes(&rig), bytes);
    }

    /// A create with groups refuses a request without the token, with the wrong token, from a
    /// browser origin and from a foreign host exactly as `PUT /api/v1/scenes/{id}` does.
    #[tokio::test]
    async fn create_with_groups_refuses_what_put_scene_refuses() {
        let rig = ops_rig().await;
        let before = all_scenes(&rig).await;
        let bearer = format!("Bearer {TOKEN}");
        let cases: [(&str, Vec<(&str, &str)>); 4] = [
            ("no token", vec![("host", "127.0.0.1:9430")]),
            ("wrong token", vec![("host", "127.0.0.1:9430"), ("authorization", "Bearer not-the-token")]),
            ("browser origin", vec![("host", "127.0.0.1:9430"), ("origin", "https://evil.example"), ("authorization", &bearer)]),
            ("foreign host", vec![("host", "evil.example"), ("authorization", &bearer)]),
        ];
        let scene_path = route(routes::SCENE, &[("id", "main")]);
        let put_body = serde_json::to_value(ScenePut { scene: before[0].clone(), expected_rev: 1, dry_run: false }).unwrap();
        let body = create_body("Night", Some(vec![off_group("Fans", &["fake:a#z0"])]), None, false);
        for (what, headers) in &cases {
            let reference = raw(&rig, "PUT", &scene_path, headers, put_body.clone()).await;
            assert!(
                reference.0 == StatusCode::UNAUTHORIZED || reference.0 == StatusCode::FORBIDDEN,
                "{what}: the reference route refuses ({reference:?})"
            );
            let made = raw(&rig, "POST", routes::SCENES, headers, body.clone()).await;
            assert_eq!(made, reference, "{what}: the create with groups answers as PUT /scenes/{{id}} does");
        }
        assert_eq!(all_scenes(&rig).await, before, "a refused request changed nothing");
        // The control: with the token the create answers, so the refusals above are the guard's
        // and not a missing route's.
        let (status, answer) = create(&rig, body).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }
}

// ---------------------------------------------------------------- group order is display order (#384)

/// The order a scene's groups are listed in is display order only (#384). A reorder of the playing
/// scene builds no effect and hands the engine nothing: every group keeps the effect it runs, so
/// the lights never restart. The saved order is the new one, and every group's report is the same,
/// by id.
#[tokio::test]
async fn reordering_the_groups_of_the_playing_scene_rebuilds_nothing() {
    let rig = rig().await;
    let built = rig.app.scene.builds();
    assert_eq!(built, 2, "start-up built the two groups once");
    let path = route(routes::SCENE, &[("id", "main")]);
    let states = |body: &serde_json::Value| {
        let list: ScenesResponse = serde_json::from_value(body.clone()).unwrap();
        let mut states: Vec<(String, Option<String>)> =
            list.group_states.iter().map(|g| (g.id.clone(), g.failed.clone())).collect();
        states.sort();
        states
    };
    let before_states = states(&send(&rig, "GET", routes::SCENES, None).await.1);

    // `right` goes above `left`: the same two groups, in another order.
    let mut scene = stored(&rig, "main").await;
    scene.groups.reverse();
    let body = serde_json::to_value(ScenePut { scene, expected_rev: 1, dry_run: false }).unwrap();
    let (status, answer) = send(&rig, "PUT", &path, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(rig.app.scene.builds(), built, "a reorder builds no effect, so no light restarts");

    let now = stored(&rig, "main").await;
    assert_eq!(
        now.groups.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(),
        ["right", "left"],
        "the saved order is the new one"
    );
    assert_eq!(now.rev, 2, "the save landed");
    shows(&rig.a, rgb(RED), "the left group still plays its own effect").await;
    shows(&rig.b, rgb(BLUE), "the right group still plays its own effect").await;
    assert_eq!(
        states(&send(&rig, "GET", routes::SCENES, None).await.1),
        before_states,
        "every group's report is the same, by id"
    );
    let (status, body) = send(&rig, "GET", routes::SCENES, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let list: ScenesResponse = serde_json::from_value(body).unwrap();
    assert_eq!(
        list.group_states.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(),
        ["right", "left"],
        "the rows are handed over in the new order, which is display order"
    );

    // A save after the reorder pairs the groups by id too: a value change on one of them builds
    // nothing, whatever place it holds now.
    let path = route(routes::GROUP_PROPS, &[("id", "main"), ("group", "left")]);
    let (status, answer) = send(&rig, "PATCH", &path, Some(serde_json::to_value(color(GREEN)).unwrap())).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(rig.app.scene.builds(), built, "the group is paired by id, not by place");
    shows(&rig.a, rgb(GREEN), "the left group took the new value").await;
    shows(&rig.b, rgb(BLUE), "the right group was not touched").await;
}

/// Which groups of a scene over the HTML limit run is keyed on their ids, not their place (#384).
/// A full apply — a device list, a pattern change, a takeover's end — keeps the groups the first
/// build kept on, whatever order the scene's rows are in, so the dark group never moves because a
/// row moved. The first build seeds the choice from the saved order, which is what the scene did
/// before this change (and an over-limit scene cannot be reordered through the API at all:
/// `check_saveable` refuses a save of one, #370).
#[tokio::test]
async fn a_scene_over_the_html_limit_keeps_the_same_groups_on_whatever_order_it_is_in() {
    let rig = rig_loaded(&three_html_scenes(), &[]).await;
    let built = rig.app.scene.builds();
    assert_eq!(built, 2, "start-up built the first two runtimes");
    let dark = |rig: &Rig| rig.app.scene.failures();
    assert_eq!(
        dark(&rig).get("three").map(String::as_str),
        Some(HTML_LIMIT_SENTENCE),
        "the third in the saved order is the dark one"
    );

    // The scene's rows are put in the order three, one, two: what a saved reorder leaves behind.
    {
        let mut store = rig.app.store.write().await;
        store.scenes.scenes[0].groups.rotate_left(2);
    }
    canvas_daemon::scenes::apply_active(&rig.app, false).await;
    let failures = dark(&rig);
    assert_eq!(failures.len(), 1, "still one dark group: {failures:?}");
    assert_eq!(
        failures.get("three").map(String::as_str),
        Some(HTML_LIMIT_SENTENCE),
        "the full apply kept the same groups on: {failures:?}"
    );
    assert_eq!(
        rig.app.scene.builds(),
        built + 2,
        "the two kept groups were built again, the third not"
    );
}

/// A scene saved before this change loads exactly as it did (#384): the groups that run are the
/// first two in the saved order, even where their ids would sort another way, because the first
/// build of the scene seeds the choice from the file.
#[tokio::test]
async fn a_scene_saved_before_this_change_loads_with_the_same_groups_on() {
    // Ids sort alpha, middle, zebra; the file order is zebra, alpha, middle.
    let written = ScenesFile {
        schema_version: SCENES_SCHEMA,
        active: "main".into(),
        scenes: vec![Scene {
            id: "main".into(),
            name: "Main".into(),
            rev: 1,
            groups: vec![
                group("zebra", &["fake:a#z0"], "html:mine", Props::new()),
                group("alpha", &["fake:b#z0"], "html:audio", Props::new()),
                group("middle", &["fake:c#z0"], "html:more", Props::new()),
            ],
            extra: Default::default(),
        }],
        extra: Default::default(),
    };
    let rig = rig_loaded(&written, &[]).await;
    assert_eq!(rig.app.scene.builds(), 2, "the first two in the saved order were built");
    let failures = rig.app.scene.failures();
    assert_eq!(failures.len(), 1, "one group is over the limit: {failures:?}");
    assert_eq!(
        failures.get("middle").map(String::as_str),
        Some(HTML_LIMIT_SENTENCE),
        "the third in the saved order is the dark one, as it was before: {failures:?}"
    );
    // The rows keep the file's order, so the editor's row index — the accent it takes (#384, step
    // 2) — is what it was before this change.
    let (status, body) = send(&rig, "GET", routes::SCENES, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let list: ScenesResponse = serde_json::from_value(body).unwrap();
    assert_eq!(
        list.group_states.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(),
        ["zebra", "alpha", "middle"],
        "the saved order is the order the editor is handed, as before"
    );
}

/// One save that reorders the groups and changes one group's effect does both: the groups are
/// paired by id, so only the group whose effect changed is built, and the row that moved keeps
/// what it plays (#384). A pairing by place would have handed the untouched group the other's
/// values, or built both.
#[tokio::test]
async fn a_reorder_and_one_group_s_effect_change_in_one_save_builds_that_group_only() {
    let rig = rig().await;
    let built = rig.app.scene.builds();
    assert_eq!(built, 2, "start-up built the two groups once");

    // `right` goes above `left`, and `left` takes another effect: one PUT does both.
    let mut scene = stored(&rig, "main").await;
    scene.groups.reverse();
    scene.groups[1].plays = Plays::Effect { effect: "white".into(), props: Props::new() };
    let path = route(routes::SCENE, &[("id", "main")]);
    let body = serde_json::to_value(ScenePut { scene, expected_rev: 1, dry_run: false }).unwrap();
    let (status, answer) = send(&rig, "PUT", &path, Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        rig.app.scene.builds(),
        built + 1,
        "exactly the group whose effect changed was built, though both rows moved"
    );

    // The changed group plays the new effect (a flat white, no colour of its own), and the one
    // that only moved keeps its own (blue): a pairing by place would have swapped the two.
    let start = Instant::now();
    let mut white = None;
    while start.elapsed() < Duration::from_secs(20) {
        if let Some(frame) = rig.a.last() {
            let flat = frame.len() == LEDS as usize && frame.iter().all(|c| *c == frame[0]);
            if flat && frame[0] != rgb(RED) && frame[0] != rgb(BLUE) {
                white = frame.first().copied();
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        white.is_some(),
        "the left group took its new effect; last frame {:?}",
        rig.a.last().map(|f| f[0])
    );
    shows(&rig.b, rgb(BLUE), "the group that only moved kept its own effect").await;
    let now = stored(&rig, "main").await;
    assert_eq!(
        now.groups.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(),
        ["right", "left"],
        "the saved order is the new one, and the change is in the same scene"
    );
}

/// Removing one group and adding another with a new id is a change of the scene's shape: the
/// engine takes the whole scene again, so every effect is built, and the new group plays (#384).
#[tokio::test]
async fn a_group_removed_and_another_added_in_one_save_takes_the_whole_scene_again() {
    let rig = rig().await;
    let built = rig.app.scene.builds();
    assert_eq!(built, 2, "start-up built the two groups once");

    let mut scene = stored(&rig, "main").await;
    scene.groups.retain(|g| g.id != "right");
    scene.groups.push(group("new", &["fake:b#z0"], "solid", color(GREEN)));
    let body = serde_json::to_value(ScenePut { scene, expected_rev: 1, dry_run: false }).unwrap();
    let (status, answer) = send(&rig, "PUT", &route(routes::SCENE, &[("id", "main")]), Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        rig.app.scene.builds(),
        built + 2,
        "a group added and one removed is a change of shape: the whole scene is built again"
    );
    shows(&rig.a, rgb(RED), "the group that stayed still plays its own effect").await;
    shows(&rig.b, rgb(GREEN), "the new group plays").await;
    let now = stored(&rig, "main").await;
    assert_eq!(
        now.groups.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(),
        ["left", "new"],
        "the scene holds the group that stayed and the one that was added"
    );
}

/// A deleted scene leaves no record of the HTML runtimes it kept: `html_kept` is keyed by scene id,
/// and nothing else names a deleted scene (#418 review, NIT 2).
#[tokio::test]
async fn deleting_a_scene_over_the_html_limit_forgets_the_groups_it_kept() {
    let mut written = three_html_scenes();
    written.scenes.push(Scene {
        id: "other".into(),
        name: "Other".into(),
        rev: 1,
        groups: vec![group("all", &["fake:a#z0"], "html:mine", Props::new())],
        extra: Default::default(),
    });
    let rig = rig_loaded(&written, &[]).await;
    assert_eq!(rig.app.scene.html_kept("main").len(), 2, "the first build kept two groups on");
    assert!(rig.app.scene.html_kept("other").is_empty(), "a scene under the limit keeps nothing");

    // `other` plays, so `main` can be deleted; what `main` kept is still remembered until then.
    let (status, answer) = send(&rig, "PUT", routes::SCENE_ACTIVE, Some(serde_json::json!({ "id": "other" }))).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(rig.app.scene.html_kept("main").len(), 2, "another scene's apply left it alone");

    let (status, answer) = send(&rig, "DELETE", &route(routes::SCENE, &[("id", "main")]), None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert!(
        rig.app.scene.html_kept("main").is_empty(),
        "a deleted scene keeps no record: {:?}",
        rig.app.scene.html_kept("main")
    );
}

// ---------------------------------------------------------------- broken effects (#919 A-016, A-094)

/// An HTML effect that paints red and then throws on every frame it runs.
const THROWS_EVERY_FRAME: &str = r##"<head><title>Broken</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  function draw() {
    window.requestAnimationFrame(draw);
    ctx.fillStyle = "#ff0000";
    ctx.fillRect(0, 0, 16, 16);
    oops.nothing();
  }
  window.requestAnimationFrame(draw);
</script>"##;

/// An HTML effect that throws on its first frame only, then paints green.
const THROWS_ONCE: &str = r##"<head><title>Once</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  var n = 0;
  function draw() {
    window.requestAnimationFrame(draw);
    n++;
    ctx.fillStyle = "#00ff00";
    ctx.fillRect(0, 0, 16, 16);
    if (n === 1) { oops.nothing(); }
  }
  window.requestAnimationFrame(draw);
</script>"##;

/// An HTML effect that throws for its first 90 frames, then paints green.
const RECOVERS_AFTER_SIXTY: &str = r##"<head><title>Recover</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  var n = 0;
  function draw() {
    window.requestAnimationFrame(draw);
    n++;
    if (n <= 90) { oops.nothing(); return; }
    ctx.fillStyle = "#00ff00";
    ctx.fillRect(0, 0, 16, 16);
  }
  window.requestAnimationFrame(draw);
</script>"##;

/// A scene whose first group plays [effect] on A and whose second plays solid blue on B.
fn broken_scene(effect: &str) -> ScenesFile {
    ScenesFile {
        schema_version: SCENES_SCHEMA,
        active: "main".into(),
        scenes: vec![Scene {
            id: "main".into(),
            name: "Main".into(),
            rev: 1,
            groups: vec![
                group("broken", &["fake:a#z0"], effect, Props::new()),
                group("good", &["fake:b#z0"], "solid", color(BLUE)),
            ],
            extra: Default::default(),
        }],
        extra: Default::default(),
    }
}

/// The rig with an HTML effect file named [name] and the real HTML builder.
async fn html_rig(scenes: ScenesFile, name: &str, source: &str) -> Rig {
    let rig = rig_unstarted_with(
        scenes,
        &[(name, source)],
        canvas_daemon::user_effects::html_builder(),
    )
    .await;
    // Without the daemon's watcher thread, the route asks the engine once the cached copy is
    // older than this; keep it short so a short-lived failure is seen by the test.
    *rig.app.engine_cache_max_age.lock().unwrap_or_else(|e| e.into_inner()) =
        Duration::from_millis(20);
    canvas_daemon::scenes::restore_active(&rig.app).await;
    rig
}

/// Polls the scenes route up to 500 times until `broken` reports a failure containing `needle`.
async fn wait_broken(rig: &Rig, needle: &str) {
    let mut last = serde_json::Value::Null;
    for _ in 0..500 {
        let (_, body) = send(rig, "GET", routes::SCENES, None).await;
        if let Some(reason) = body["group_states"]
            .as_array()
            .and_then(|a| a.iter().find(|g| g["id"] == "broken"))
            .and_then(|g| g["failed"].as_str())
        {
            if reason.contains(needle) {
                return;
            }
        }
        last = body;
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the broken group never reported {needle:?}: {last}");
}

#[tokio::test]
async fn a_broken_html_effect_is_reported_failed_with_its_reason_everywhere() {
    let rig = html_rig(broken_scene("html:broken"), "broken.html", THROWS_EVERY_FRAME).await;
    let preview = RecPreview::new();
    rig.app.engine.set_preview(Some(preview.clone()));
    wait_broken(&rig, "oops").await;

    let (_, scenes) = send(&rig, "GET", routes::SCENES, None).await;
    let broken = scenes["group_states"]
        .as_array()
        .and_then(|a| a.iter().find(|g| g["id"] == "broken"))
        .expect("the broken group is listed");
    assert!(
        broken["failed"].as_str().is_some_and(|r| r.contains("oops")),
        "the scene group reports the script error: {scenes}"
    );
    assert_eq!(broken["still_drawing"], true, "the group still draws: {scenes}");

    let (status, body) = send(&rig, "GET", routes::STATUS, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let failed = body["failed_effects"]
        .as_array()
        .unwrap_or_else(|| panic!("status has no failed_effects: {body}"));
    let entry = failed.iter().find(|f| f["effect"] == "html:broken")
        .unwrap_or_else(|| panic!("status does not name the failing effect: {body}"));
    assert!(
        entry["reason"].as_str().is_some_and(|r| r.contains("oops")),
        "the reason names the script error: {entry}"
    );
    assert_eq!(
        body["preview_effect"], "html:broken",
        "the preview is the failing effect's own picture: {body}"
    );

    let (status, body) = send(&rig, "GET", routes::EFFECTS, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let failed = body["failed_effects"]
        .as_array()
        .unwrap_or_else(|| panic!("effects list has no failed_effects: {body}"));
    assert!(
        failed.iter().any(|f| f["effect"] == "html:broken"),
        "the effects list names the failing effect: {body}"
    );

    shows(&rig.a, rgb((255, 0, 0)), "the failing effect still paints red on its lights").await;
    shows(&rig.b, rgb(BLUE), "the other group keeps running while one fails").await;
    wait_until(|| preview.first_pixel() == Some(rgb((255, 0, 0)))).await;
}

#[tokio::test]
async fn one_bad_frame_is_not_a_failed_effect() {
    let rig = html_rig(broken_scene("html:once"), "once.html", THROWS_ONCE).await;
    // Let the effect run well past the one bad frame.
    shows(&rig.a, rgb((0, 255, 0)), "the effect drew after its one bad frame").await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    let (_, scenes) = send(&rig, "GET", routes::SCENES, None).await;
    let broken = scenes["group_states"]
        .as_array()
        .and_then(|a| a.iter().find(|g| g["id"] == "broken"))
        .expect("the broken group is listed");
    assert!(
        broken["failed"].is_null(),
        "one failed frame is not reported as failed: {scenes}"
    );
    let (_, status) = send(&rig, "GET", routes::STATUS, None).await;
    assert!(
        status["failed_effects"].is_null() || status["failed_effects"] == serde_json::json!([]),
        "no effect is reported failing: {status}"
    );
    assert_eq!(status["preview_effect"], "html:once", "{status}");
}

#[tokio::test]
async fn a_failing_effect_that_recovers_is_running_again() {
    let rig = html_rig(broken_scene("html:recover"), "recover.html", RECOVERS_AFTER_SIXTY).await;
    wait_broken(&rig, "oops").await;
    let (_, status) = send(&rig, "GET", routes::STATUS, None).await;
    assert_eq!(
        status["preview_effect"], "html:recover",
        "while the first effect keeps failing its own picture stays the preview: {status}"
    );

    // It stops throwing: the group reports no failure, and it still paints and previews itself.
    shows(&rig.a, rgb((0, 255, 0)), "the effect recovered and painted").await;
    let mut polls = 0;
    loop {
        let (_, scenes) = send(&rig, "GET", routes::SCENES, None).await;
        let broken = scenes["group_states"]
            .as_array()
            .and_then(|a| a.iter().find(|g| g["id"] == "broken"))
            .expect("the broken group is listed");
        let (_, status) = send(&rig, "GET", routes::STATUS, None).await;
        if broken["failed"].is_null()
            && status["failed_effects"] == serde_json::json!([])
            && status["preview_effect"] == "html:recover"
        {
            return;
        }
        polls += 1;
        assert!(
            polls < 500,
            "the recovered effect stays failed: scenes {scenes}; status {status}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn status_names_the_working_effect_when_the_first_group_cannot_build() {
    let rig = html_rig(broken_scene("html:missing"), "unused.html", THROWS_ONCE).await;
    let (status, body) = send(&rig, "GET", routes::STATUS, None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["preview_effect"], "solid",
        "the preview is the working group's effect, not the failed first group's: {body}"
    );
    let failed = body["failed_effects"].as_array().unwrap_or_else(|| panic!("no failed_effects: {body}"));
    let entry = failed.iter().find(|f| f["effect"] == "html:missing")
        .unwrap_or_else(|| panic!("the failed group's effect is named: {body}"));
    assert!(
        entry["reason"].as_str().is_some_and(|r| !r.is_empty()),
        "the failure carries its reason: {entry}"
    );
}

/// #1113: when `lights.json` is damaged, the first start copies it aside and rebuilds whole-zone
/// lights from the devices; the second start must not drop the split lights and chains from the
/// scenes.
#[tokio::test]
async fn a_damaged_lights_file_does_not_drop_split_lights_and_chains_from_scenes() {
    use canvas_proto::layout::LedSlice;
    use canvas_proto::scene::{part_light_id, ChainPartKind, ChainRecord, ChainState};
    let home = TempHome::new();
    let split_1 = part_light_id(&DeviceId(A.into()), 0, 1);
    let split_2 = part_light_id(&DeviceId(A.into()), 0, 2);
    let chain_1 = part_light_id(&DeviceId(B.into()), 0, 1);
    let chain_2 = part_light_id(&DeviceId(B.into()), 0, 2);
    let lights = LightsFile {
        schema_version: LIGHTS_SCHEMA,
        lights: vec![
            Light {
                id: split_1.clone(),
                device_id: DeviceId(A.into()),
                zone_index: 0,
                leds: Some(LedSlice { start: 0, count: 6, extra: Default::default() }),
                name: Some("Left half".into()),
                arrangement: Arrangement::Strip,
                reversed: false,
                kind: None,
                copies: None,
                first_led: None,
                extra: Default::default(),
            },
            Light {
                id: split_2.clone(),
                device_id: DeviceId(A.into()),
                zone_index: 0,
                leds: Some(LedSlice { start: 6, count: 6, extra: Default::default() }),
                name: Some("Right half".into()),
                arrangement: Arrangement::Strip,
                reversed: false,
                kind: None,
                copies: None,
                first_led: None,
                extra: Default::default(),
            },
            Light {
                id: chain_1.clone(),
                device_id: DeviceId(B.into()),
                zone_index: 0,
                leds: Some(LedSlice { start: 0, count: 6, extra: Default::default() }),
                name: Some("Fan 1".into()),
                arrangement: Arrangement::Ring,
                reversed: false,
                kind: Some(ChainPartKind::Fan),
                copies: None,
                first_led: None,
                extra: Default::default(),
            },
            Light {
                id: chain_2.clone(),
                device_id: DeviceId(B.into()),
                zone_index: 0,
                leds: Some(LedSlice { start: 6, count: 6, extra: Default::default() }),
                name: Some("Fan 2".into()),
                arrangement: Arrangement::Ring,
                reversed: false,
                kind: Some(ChainPartKind::Fan),
                copies: None,
                first_led: None,
                extra: Default::default(),
            },
        ],
        chains: vec![ChainRecord {
            device_id: DeviceId(B.into()),
            zone_index: 0,
            state: ChainState::SetUp,
            extra: Default::default(),
        }],
        extra: Default::default(),
    };
    let scenes = ScenesFile {
        schema_version: SCENES_SCHEMA,
        active: "desk".into(),
        scenes: vec![Scene {
            id: "desk".into(),
            name: "Desk".into(),
            rev: 1,
            groups: vec![
                group("splits", &[split_1.as_str(), split_2.as_str()], "solid", color((255, 0, 0))),
                group("chain", &[chain_1.as_str(), chain_2.as_str()], "solid", color((0, 255, 0))),
            ],
            extra: Default::default(),
        }],
        extra: Default::default(),
    };
    let scenes_path = home.path.join(canvas_proto::scene::SCENES_FILE);
    std::fs::write(&scenes_path, serde_json::to_vec_pretty(&scenes).unwrap()).unwrap();
    // Write a valid lights.json first, then damage it.
    let lights_path = home.path.join(canvas_proto::scene::LIGHTS_FILE);
    std::fs::write(&lights_path, serde_json::to_vec_pretty(&lights).unwrap()).unwrap();
    std::fs::write(&lights_path, b"{ damaged lights json").unwrap();

    // First start: lights.json is copied aside and whole-zone lights are rebuilt from the devices.
    let first_store = canvas_daemon::storage::Store::load_from(&home.path);
    assert!(first_store.lights.lights.is_empty(), "damaged lights.json starts empty");
    let first_effects = TempHome { path: home.path.with_extension("effects") };
    let _ = std::fs::create_dir_all(&first_effects.path);
    let first_rig = rig_of(first_effects, first_store, fake_builder(), &[A, B]).await;
    no_first_run(&first_rig.app);
    canvas_daemon::device_sync::apply_devices(&first_rig.app, vec![device(A), device(B)]).await;
    drop(first_rig);

    // Second start: lights.json now holds the rebuilt whole-zone lights.
    let second_store = canvas_daemon::storage::Store::load_from(&home.path);
    assert!(!second_store.lights.lights.is_empty(), "rebuilt lights.json loaded on second start");
    let on_disk: ScenesFile = serde_json::from_slice(&std::fs::read(&scenes_path).unwrap()).unwrap();
    let kept_mem: Vec<&str> = second_store.scenes.scenes[0]
        .groups
        .iter()
        .flat_map(|g| g.members.iter().map(String::as_str))
        .collect();
    let kept_disk: Vec<&str> = on_disk.scenes[0]
        .groups
        .iter()
        .flat_map(|g| g.members.iter().map(String::as_str))
        .collect();
    assert_eq!(
        kept_mem,
        vec![split_1.as_str(), split_2.as_str(), chain_1.as_str(), chain_2.as_str()],
        "second start must keep the scene's split lights and chains in memory"
    );
    assert_eq!(
        kept_disk,
        vec![split_1.as_str(), split_2.as_str(), chain_1.as_str(), chain_2.as_str()],
        "second start must keep the scene's split lights and chains on disk"
    );
}
