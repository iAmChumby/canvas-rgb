//! The routes whose save and apply are one unit: a client that leaves during the save still
//! gets the apply, and memory, disk and the fake engine or device agree afterwards.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_daemon::api;
use canvas_daemon::fakes::FakePipeLink;
use canvas_daemon::state::App;
use canvas_daemon::storage::{write_gate_in, Store, WriteGate};
use canvas_proto::api::{
    routes, GroupBrightnessPut, GroupMove, SceneActivePut, ScenePut, SceneWrite, ScenesWrite,
};
use canvas_proto::audio::AudioSource;
use canvas_proto::color::Rgb8;
use canvas_proto::config::Settings;
use canvas_proto::device::DeviceId;
use canvas_proto::display::{DisplayConfig, DisplaySource, DisplayUnit};
use canvas_proto::layout::LedSlice;
use canvas_proto::pattern::{BuiltOn, Frame, Motion, Pattern};
use canvas_proto::props::{PropValue, Props};
use canvas_proto::scene::{
    Arrangement, Group, GroupMode, Light, LightsFile, Plays, Scene, ScenesFile, LIGHTS_SCHEMA,
    SCENES_SCHEMA,
};
use common::{FakeAdapter, FakeDisplay, FakeEngine, FakePeripheral};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const UNDRIVEN: &str = "openrgb:HID: hid#VID_3151&PID_4015&MI_02#7&abc";
const LIGHT_ID: &str = "openrgb:HID: hid#VID_3151&PID_4015&MI_02#7&abc#z0";

struct TempHome(std::path::PathBuf);

impl TempHome {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "canvas-rgb-route-units-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("the temp home is created");
        Self(path)
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn gaming(effect: &str, props: Props, brightness: u8) -> Scene {
    Scene {
        id: "gaming".into(),
        name: "Gaming".into(),
        rev: 1,
        groups: vec![Group {
            id: "g".into(),
            name: "Gaming".into(),
            members: vec![LIGHT_ID.into()],
            plays: Plays::Effect { effect: effect.into(), props },
            mode: GroupMode::FlowAcross,
            brightness,
            sequence: None,
            extra: Default::default(),
        }],
        extra: Default::default(),
    }
}

fn other(effect: &str) -> Scene {
    Scene {
        id: "other".into(),
        name: "Other".into(),
        rev: 1,
        groups: vec![Group {
            id: "o".into(),
            name: "Other".into(),
            members: vec![LIGHT_ID.into()],
            plays: Plays::Effect { effect: effect.into(), props: Props::new() },
            mode: GroupMode::FlowAcross,
            brightness: 100,
            sequence: None,
            extra: Default::default(),
        }],
        extra: Default::default(),
    }
}

fn base_store() -> Store {
    let light = Light {
        id: LIGHT_ID.into(),
        device_id: DeviceId(UNDRIVEN.into()),
        zone_index: 0,
        leds: Some(LedSlice { start: 0, count: 8, extra: Default::default() }),
        name: Some("First".into()),
        arrangement: Arrangement::Strip,
        reversed: false,
        kind: None,
        copies: None,
        first_led: None,
        extra: Default::default(),
    };
    let mut store = Store {
        lights: LightsFile { schema_version: LIGHTS_SCHEMA, chains: Vec::new(), lights: vec![light], extra: Default::default() },
        ..Default::default()
    };
    store.scenes = ScenesFile {
        schema_version: SCENES_SCHEMA,
        active: "gaming".into(),
        scenes: vec![gaming("solid", Props::new(), 100), other("aurora")],
        extra: Default::default(),
    };
    store
}

struct Rig {
    router: axum::Router,
    app: Arc<App>,
    engine: Arc<FakeEngine>,
    fake: FakePeripheral,
    display: Arc<Mutex<common::DisplayLog>>,
    home: TempHome,
}

fn build_rig(name: &str) -> Rig {
    build_rig_with_inputs(name, Arc::new(canvas_daemon::capture::DaemonInputs::empty()))
}

fn build_rig_with_inputs(name: &str, inputs: Arc<canvas_daemon::capture::DaemonInputs>) -> Rig {
    let home = TempHome::new(name);
    let engine = Arc::new(FakeEngine::default());
    let fake = FakePeripheral::default();
    let display = Arc::new(Mutex::new(common::DisplayLog {
        found: vec![common::chione_info()],
        ..Default::default()
    }));
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut store = base_store();
    store.home = home.0.clone();
    let mut app = App::with_displays(
        store,
        engine.clone(),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
        Box::new(FakeDisplay(display.clone())),
    )
    .with_peripherals(vec![Box::new(fake.clone()) as Box<dyn canvas_daemon::peripherals::Peripheral>]);
    app.fakes = true;
    app.pipe = Arc::new(FakePipeLink::default());
    app.inputs = inputs;
    app.effects_dir = home.0.join("effects");
    let app = Arc::new(app);
    let router = api::router(app.clone());
    Rig { router, app, engine, fake, display, home }
}

fn request(method: &str, uri: &str, body: Option<String>) -> Request<Body> {
    let builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "127.0.0.1:9430")
        .header("authorization", format!("Bearer {TOKEN}"));
    let builder = if body.is_some() { builder.header("content-type", "application/json") } else { builder };
    builder.body(body.map(Body::from).unwrap_or_else(Body::empty)).expect("the request builds")
}

async fn wait_for(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < deadline, "{what}");
        tokio::task::yield_now().await;
    }
}

struct Release(WriteGate);

impl Drop for Release {
    fn drop(&mut self) {
        self.0.release();
    }
}

/// Parks the route's save on the write gate, cancels the client request, then lets the save go.
async fn drop_between_save_and_apply(rig: &Rig, req: Request<Body>) {
    let gate = write_gate_in(&rig.home.0);
    gate.hold();
    let release = Release(gate.clone());
    let task = {
        let router = rig.router.clone();
        tokio::spawn(async move { router.oneshot(req).await.expect("the router answers") })
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while !gate.wait_until_entered(Duration::ZERO) {
        assert!(Instant::now() < deadline, "no save reached the gate");
        tokio::task::yield_now().await;
    }
    task.abort();
    assert!(task.await.is_err(), "the request task was cancelled");
    gate.release();
    drop(release);
}

#[derive(Clone, Copy, Debug)]
enum Case {
    Settings,
    ScenePut,
    ScenesPut,
    SceneActive,
    SceneMove,
    SceneDelete,
    GroupProps,
    GroupBrightness,
    LightPatch,
    LightDelete,
    PatternPut,
    EffectActivate,
    AudioSource,
    PeripheralAccess,
    DisplayDelete,
}

impl Case {
    fn name(self) -> &'static str {
        match self {
            Self::Settings => "settings",
            Self::ScenePut => "scene-put",
            Self::ScenesPut => "scenes-put",
            Self::SceneActive => "scene-active",
            Self::SceneMove => "scene-move",
            Self::SceneDelete => "scene-delete",
            Self::GroupProps => "group-props",
            Self::GroupBrightness => "group-brightness",
            Self::LightPatch => "light-patch",
            Self::LightDelete => "light-delete",
            Self::PatternPut => "pattern-put",
            Self::EffectActivate => "effect-activate",
            Self::AudioSource => "audio-source",
            Self::PeripheralAccess => "peripheral-access",
            Self::DisplayDelete => "display-delete",
        }
    }
}

/// A-203: one table over every route that saves and then applies. The client leaves while the
/// save is parked; after the unit finishes, memory, disk and the fake device agree.
#[tokio::test]
async fn a_dropped_client_between_save_and_apply_leaves_memory_disk_and_device_agreeing() {
    let cases = [
        Case::Settings,
        Case::ScenePut,
        Case::ScenesPut,
        Case::SceneActive,
        Case::SceneMove,
        Case::SceneDelete,
        Case::GroupProps,
        Case::GroupBrightness,
        Case::LightPatch,
        Case::LightDelete,
        Case::PatternPut,
        Case::EffectActivate,
        Case::AudioSource,
        Case::PeripheralAccess,
        Case::DisplayDelete,
    ];
    for case in cases {
        let rig = build_rig(case.name());
        let color = PropValue::Color(Rgb8::new(0xff, 0, 0));
        let mut props = Props::new();
        props.insert("color".into(), color.clone());
        let mut builds = 0usize;
        let req = match case {
            Case::Settings => {
                canvas_daemon::scenes::apply_active(&rig.app, false).await;
                let settings = Settings { fps: 45, brightness: 60, warmth: 4000, ..Default::default() };
                request("PUT", routes::SETTINGS, Some(serde_json::to_string(&settings).unwrap()))
            }
            Case::ScenePut => {
                canvas_daemon::scenes::apply_active(&rig.app, false).await;
                let put = ScenePut { scene: gaming("aurora", Props::new(), 100), expected_rev: 1, dry_run: false };
                request("PUT", &routes::SCENE.replace("{id}", "gaming"), Some(serde_json::to_string(&put).unwrap()))
            }
            Case::ScenesPut => {
                canvas_daemon::scenes::apply_active(&rig.app, false).await;
                let write = ScenesWrite {
                    scenes: vec![SceneWrite { scene: gaming("aurora", Props::new(), 100), expected_rev: 1 }],
                    ..Default::default()
                };
                request("PUT", routes::SCENES, Some(serde_json::to_string(&write).unwrap()))
            }
            Case::SceneActive => {
                canvas_daemon::scenes::apply_active(&rig.app, false).await;
                let put = SceneActivePut { id: "other".into() };
                request("PUT", routes::SCENE_ACTIVE, Some(serde_json::to_string(&put).unwrap()))
            }
            Case::SceneMove => {
                canvas_daemon::scenes::apply_active(&rig.app, false).await;
                let mv = GroupMove {
                    to: "other".into(),
                    copy: false,
                    expected_rev_from: 1,
                    expected_rev_to: 1,
                    dry_run: false,
                };
                let path = routes::GROUP_MOVE.replace("{id}", "gaming").replace("{group}", "g");
                request("POST", &path, Some(serde_json::to_string(&mv).unwrap()))
            }
            Case::SceneDelete => {
                rig.app.store.write().await.scenes.active = "other".into();
                canvas_daemon::scenes::apply_active(&rig.app, false).await;
                request("DELETE", &routes::SCENE.replace("{id}", "other"), None)
            }
            Case::GroupProps => {
                canvas_daemon::scenes::apply_active(&rig.app, false).await;
                let path = routes::GROUP_PROPS.replace("{id}", "gaming").replace("{group}", "g");
                request("PATCH", &path, Some(serde_json::to_string(&props).unwrap()))
            }
            Case::GroupBrightness => {
                canvas_daemon::scenes::apply_active(&rig.app, false).await;
                let path = routes::GROUP_BRIGHTNESS.replace("{id}", "gaming").replace("{group}", "g");
                request("PUT", &path, Some(serde_json::to_string(&GroupBrightnessPut { brightness: 42 }).unwrap()))
            }
            Case::LightPatch => {
                canvas_daemon::scenes::apply_active(&rig.app, false).await;
                let path = routes::LIGHT.replace("{id}", &LIGHT_ID.replace('#', "%23").replace(' ', "%20"));
                request("PATCH", &path, Some(r#"{"arrangement":"ring"}"#.to_string()))
            }
            Case::LightDelete => {
                canvas_daemon::scenes::apply_active(&rig.app, false).await;
                let path = routes::LIGHT.replace("{id}", &LIGHT_ID.replace('#', "%23").replace(' ', "%20"));
                request("DELETE", &path, None)
            }
            Case::PatternPut => {
                let initial = Pattern {
                    rev: 0,
                    id: "pattern:P".into(),
                    built_on: BuiltOn { led_count: 4, arrangement: Arrangement::Ring, grid: None, extra: Default::default() },
                    frames: vec![Frame {
                        colors: vec![Rgb8::BLACK; 4],
                        hold: 0,
                        transition: None,
                        extra: serde_json::Map::new(),
                    }],
                    motion: Motion::none(),
                    playback: None,
                    extra: serde_json::Map::new(),
                };
                let saved = rig.app.patterns.put_checked(initial, None).expect("the pattern saves");
                {
                    let mut store = rig.app.store.write().await;
                    store.scenes = ScenesFile {
                        schema_version: SCENES_SCHEMA,
                        active: "gaming".into(),
                        scenes: vec![gaming("pattern:P", Props::new(), 100)],
                        extra: Default::default(),
                    };
                }
                canvas_daemon::scenes::apply_active(&rig.app, false).await;
                builds = rig.app.scene.builds() as usize;
                let updated = Pattern {
                    rev: 0,
                    id: "pattern:P".into(),
                    built_on: BuiltOn { led_count: 4, arrangement: Arrangement::Ring, grid: None, extra: Default::default() },
                    frames: vec![Frame {
                        colors: vec![Rgb8::new(0xff, 0, 0); 4],
                        hold: 0,
                        transition: None,
                        extra: serde_json::Map::new(),
                    }],
                    motion: Motion::none(),
                    playback: None,
                    extra: serde_json::Map::new(),
                };
                request(
                    "PUT",
                    &format!("{}?expected_rev={}", routes::PATTERN.replace("{id}", "pattern:P"), saved.rev),
                    Some(serde_json::to_string(&updated).unwrap()),
                )
            }
            Case::EffectActivate => {
                canvas_daemon::scenes::apply_active(&rig.app, false).await;
                request("POST", &routes::EFFECT_ACTIVATE.replace("{id}", "aurora"), Some("{}".to_string()))
            }
            Case::AudioSource => {
                let source = AudioSource::Endpoint {
                    id: "mic".into(),
                    flow: canvas_proto::audio::AudioFlow::Capture,
                    name_hint: "Mic".into(),
                };
                request("PUT", routes::AUDIO_SOURCE, Some(serde_json::to_string(&source).unwrap()))
            }
            Case::PeripheralAccess => {
                let path = routes::PERIPHERAL_ACCESS.replace("{id}", &rig.fake.id().0);
                request("PUT", &path, Some(r#"{"reads":true,"writes":false}"#.to_string()))
            }
            Case::DisplayDelete => {
                let config = DisplayConfig {
                    rev: 0,
                    device: DeviceId("chione:1b80:b53c".into()),
                    source: DisplaySource::CpuTemp,
                    unit: DisplayUnit::Celsius,
                    decimals: 0,
                    blink_above: None,
                    extra: Default::default(),
                };
                rig.app.store.write().await.displays.displays.push(config);
                let path = routes::DISPLAY.replace("{id}", "chione:1b80:b53c");
                request("DELETE", &path, None)
            }
        };
        drop_between_save_and_apply(&rig, req).await;
        let home = rig.home.0.clone();
        match case {
            Case::Settings => {
                wait_for("settings applied", || {
                    rig.app.store.try_read().is_ok_and(|s| s.config.settings.fps == 45)
                        && rig.engine.fps.load(std::sync::atomic::Ordering::SeqCst) == 45
                        && rig.engine.brightness.load(std::sync::atomic::Ordering::SeqCst) == 60
                })
                .await;
                let disk = Store::load_from(&home).config.settings;
                assert_eq!((disk.fps, disk.brightness), (45, 60), "{case:?}");
                assert_eq!(rig.engine.warmth.load(std::sync::atomic::Ordering::SeqCst), 4000);
            }
            Case::ScenePut | Case::ScenesPut | Case::EffectActivate => {
                wait_for("scene effect applied", || {
                    rig.engine.effect_id.lock().unwrap().as_deref() == Some("aurora")
                })
                .await;
                let disk = Store::load_from(&home).scenes;
                let plays = &disk.scenes.iter().find(|s| s.id == "gaming").unwrap().groups[0].plays;
                match case {
                    Case::EffectActivate => assert!(
                        matches!(plays, Plays::Effect { effect, .. } if effect == "aurora"),
                        "{case:?}: {plays:?}"
                    ),
                    _ => assert_eq!(
                        *plays,
                        Plays::Effect { effect: "aurora".into(), props: Props::new() },
                        "{case:?}"
                    ),
                }
            }
            Case::SceneActive => {
                wait_for("active scene applied", || {
                    rig.engine.effect_id.lock().unwrap().as_deref() == Some("aurora")
                })
                .await;
                let disk = Store::load_from(&home).scenes;
                assert_eq!(disk.active, "other", "{case:?}");
            }
            Case::SceneMove => {
                wait_for("moved scene applied", || {
                    rig.engine.scene_members.lock().unwrap().is_empty()
                })
                .await;
                let disk = Store::load_from(&home).scenes;
                let gaming = disk.scenes.iter().find(|s| s.id == "gaming").unwrap();
                assert!(gaming.groups.is_empty(), "{case:?}: {gaming:?}");
                let other = disk.scenes.iter().find(|s| s.id == "other").unwrap();
                assert!(other.groups.iter().any(|g| g.members.contains(&LIGHT_ID.to_string())), "{case:?}");
            }
            Case::SceneDelete => {
                wait_for("deleted scene applied", || {
                    rig.engine.effect_id.lock().unwrap().as_deref() == Some("solid")
                })
                .await;
                let disk = Store::load_from(&home).scenes;
                assert_eq!(disk.active, "gaming", "{case:?}");
                assert_eq!(disk.scenes.len(), 1, "{case:?}");
            }
            Case::GroupProps => {
                wait_for("group props applied", || {
                    rig.engine.props.lock().unwrap().get("color") == Some(&color)
                })
                .await;
                let disk = Store::load_from(&home).scenes;
                let plays = &disk.scenes.iter().find(|s| s.id == "gaming").unwrap().groups[0].plays;
                assert_eq!(*plays, Plays::Effect { effect: "solid".into(), props }, "{case:?}");
            }
            Case::GroupBrightness => {
                wait_for("group brightness applied", || {
                    rig.engine.group_brightness.lock().unwrap().get("g") == Some(&42)
                })
                .await;
                let disk = Store::load_from(&home).scenes;
                assert_eq!(disk.scenes.iter().find(|s| s.id == "gaming").unwrap().groups[0].brightness, 42);
            }
            Case::LightPatch => {
                wait_for("light arrangement applied", || {
                    rig.engine
                        .scene_lights
                        .lock()
                        .unwrap()
                        .first()
                        .is_some_and(|l| l.arrangement == Arrangement::Ring)
                })
                .await;
                let disk = Store::load_from(&home).lights;
                assert_eq!(disk.lights[0].arrangement, Arrangement::Ring, "{case:?}");
            }
            Case::LightDelete => {
                wait_for("deleted light applied", || {
                    rig.engine.scene_lights.lock().unwrap().is_empty()
                })
                .await;
                let disk = Store::load_from(&home).lights;
                assert!(disk.lights.is_empty(), "{case:?}");
            }
            Case::PatternPut => {
                wait_for("pattern applied", || {
                    rig.app.scene.builds() as usize > builds
                })
                .await;
                let saved = rig.app.patterns.get("pattern:P").expect("the pattern is saved");
                assert_eq!(saved.frames[0].colors[0], Rgb8::new(0xff, 0, 0), "{case:?}");
                assert_eq!(rig.engine.effect_id.lock().unwrap().as_deref(), Some("pattern:P"));
            }
            Case::AudioSource => {
                let source = AudioSource::Endpoint {
                    id: "mic".into(),
                    flow: canvas_proto::audio::AudioFlow::Capture,
                    name_hint: "Mic".into(),
                };
                wait_for("audio source applied", || rig.app.inputs.requested() == source).await;
                let disk = Store::load_from(&home).config.audio_source;
                assert_eq!(disk, source, "{case:?}");
                assert!(rig.app.store.try_read().is_ok_and(|s| s.config.audio_source == source));
            }
            Case::PeripheralAccess => {
                wait_for("peripheral access applied", || rig.fake.log().connected).await;
                let disk = Store::load_from(&home).peripherals;
                let id = rig.fake.id();
                assert_eq!(disk.access(&id), canvas_proto::peripheral::PeripheralAccess { reads: true, writes: false, extra: Default::default() }, "{case:?}");
            }
            Case::DisplayDelete => {
                wait_for("display closed", || rig.display.lock().unwrap().disconnects == 1).await;
                let disk = Store::load_from(&home).displays;
                assert!(disk.displays.is_empty(), "{case:?}");
            }
        }
        assert!(rig.app.store.try_read().is_ok(), "{case:?}: the store is readable");
    }
}

/// The output route shows its values before it saves them: a client that leaves while another
/// save is being written still gets them saved, so the lights never show what nothing holds.
#[tokio::test]
async fn an_output_change_whose_client_leaves_before_the_save_is_still_saved() {
    let rig = build_rig("output-early-drop");
    let gate = write_gate_in(&rig.home.0);
    gate.hold();
    let release = Release(gate.clone());
    let spawn = |req: Request<Body>| {
        let router = rig.router.clone();
        tokio::spawn(async move { router.oneshot(req).await.expect("the router answers") })
    };
    let first = spawn(request("PATCH", routes::OUTPUT, Some(r#"{"warmth":4000}"#.into())));
    wait_for("the first save is being written", || gate.wait_until_entered(Duration::ZERO)).await;
    let second = spawn(request("PATCH", routes::OUTPUT, Some(r#"{"brightness":55}"#.into())));
    wait_for("the lights show the new brightness", || {
        rig.engine.brightness.load(std::sync::atomic::Ordering::SeqCst) == 55
    })
    .await;
    second.abort();
    assert!(second.await.is_err(), "the request task was cancelled");
    drop(release);
    assert_eq!(first.await.expect("the first change finished").status(), StatusCode::OK);
    wait_for("the brightness on the lights was never saved", || {
        rig.app.store.try_read().is_ok_and(|s| s.config.settings.brightness == 55)
    })
    .await;
    assert_eq!(Store::load_from(&rig.home.0).config.settings.brightness, 55);
}

// ---- A-318: a saved setting is applied even at quit ----

/// A-318: the save took the new value and quit began before the apply; the lights are not
/// changed after quit, while the file and memory hold the saved setting.
#[tokio::test]
async fn settings_saved_at_quit_light_nothing() {
    let rig = build_rig("settings-quit");
    canvas_daemon::scenes::apply_active(&rig.app, false).await;
    let fps_before = rig.engine.fps.load(std::sync::atomic::Ordering::SeqCst);
    let brightness_before = rig.engine.brightness.load(std::sync::atomic::Ordering::SeqCst);
    let settings = Settings { fps: 45, brightness: 60, ..Default::default() };
    let gate = write_gate_in(&rig.home.0);
    gate.hold();
    let release = Release(gate.clone());
    let task = {
        let router = rig.router.clone();
        tokio::spawn(async move {
            router
                .oneshot(request("PUT", routes::SETTINGS, Some(serde_json::to_string(&settings).unwrap())))
                .await
                .expect("the router answers")
        })
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while !gate.wait_until_entered(Duration::ZERO) {
        assert!(Instant::now() < deadline, "the settings save never parked");
        tokio::task::yield_now().await;
    }
    rig.app.shutting_down.store(1, std::sync::atomic::Ordering::SeqCst);
    gate.release();
    drop(release);
    let response = task.await.expect("the settings task finished");
    assert_eq!(response.status(), StatusCode::OK);
    let app = Arc::clone(&rig.app);
    wait_for("the setting reached memory", || {
        app.store.try_read().is_ok_and(|s| s.config.settings.fps == 45 && s.config.settings.brightness == 60)
    })
    .await;
    assert_eq!(Store::load_from(&rig.home.0).config.settings.fps, 45);
    assert_eq!(rig.engine.fps.load(std::sync::atomic::Ordering::SeqCst), fps_before, "quit kept the lights off");
    assert_eq!(rig.engine.brightness.load(std::sync::atomic::Ordering::SeqCst), brightness_before);
    rig.app.shutting_down.store(0, std::sync::atomic::Ordering::SeqCst);
}

// ---- A-202: a slow abandoned scene does not beat the next choice ----

struct WatchedEngine {
    inner: Arc<FakeEngine>,
    scenes: tokio::sync::mpsc::UnboundedSender<Vec<String>>,
}

impl canvas_proto::traits::Engine for WatchedEngine {
    fn set_fps(&self, fps: u32) { self.inner.set_fps(fps); }
    fn set_power(&self, power: canvas_proto::api::Power) { self.inner.set_power(power); }
    fn set_brightness(&self, brightness: u8) { self.inner.set_brightness(brightness); }
    fn set_warmth(&self, kelvin: u16) { self.inner.set_warmth(kelvin); }
    fn set_white_balance(
        &self,
        balances: std::collections::HashMap<DeviceId, canvas_proto::color::WhiteBalance>,
    ) {
        self.inner.set_white_balance(balances);
    }
    fn add_sink(&self, device: DeviceId, sink: Arc<dyn canvas_proto::traits::FrameSink>) {
        self.inner.add_sink(device, sink);
    }
    fn remove_sink(&self, device: &DeviceId) { self.inner.remove_sink(device); }
    fn set_preview(&self, sink: Option<Arc<dyn canvas_proto::traits::PreviewSink>>) { self.inner.set_preview(sink); }
    fn set_input_source(&self, source: Option<Arc<dyn canvas_proto::traits::InputSource>>) {
        self.inner.set_input_source(source);
    }
    fn write_solid(&self, color: Rgb8) { self.inner.write_solid(color); }
    fn stats(&self) -> canvas_proto::traits::RenderStats { self.inner.stats() }
    fn shutdown(&self) { self.inner.shutdown(); }
    fn set_scene(
        &self,
        lights: Vec<canvas_proto::scene::Light>,
        devices: Vec<canvas_proto::device::DeviceInfo>,
        groups: Vec<canvas_proto::EngineGroup>,
        fade: bool,
    ) {
        let ids: Vec<String> = groups
            .iter()
            .filter_map(|g| g.effect.as_ref().map(|e| canvas_proto::traits::Effect::schema(e.as_ref()).id))
            .collect();
        self.inner.set_scene(lights, devices, groups, fade);
        let _ = self.scenes.send(ids);
    }
    fn set_group_effect(&self, group: &str, effect: Option<Box<dyn canvas_proto::traits::Effect>>, props: &Props) {
        self.inner.set_group_effect(group, effect, props);
    }
    fn set_group_props(&self, group: &str, props: &Props) { self.inner.set_group_props(group, props); }
    fn set_group_brightness(&self, group: &str, brightness: u8) { self.inner.set_group_brightness(group, brightness); }
    fn set_light_preview(&self, sink: Option<Arc<dyn canvas_proto::LightPreviewSink>>) {
        self.inner.set_light_preview(sink);
    }
    fn set_group_preview(&self, group: Option<String>, sink: Option<Arc<dyn canvas_proto::traits::PreviewSink>>) {
        self.inner.set_group_preview(group, sink);
    }
    fn group_states(&self) -> Vec<canvas_proto::GroupState> { self.inner.group_states() }
}

/// A-202: the client gives up during a slow scene build, then picks another scene. The slow
/// build must finish before the newer choice and not overwrite it afterwards.
#[tokio::test]
async fn an_abandoned_slow_scene_does_not_overwrite_the_newer_scene() {
    let home = TempHome::new("slow-scene");
    let folder = home.0.join("effects");
    std::fs::create_dir_all(&folder).expect("the effects folder is created");
    for name in ["slow", "fast"] {
        std::fs::write(folder.join(format!("{name}.html")), format!("{name}\n<canvas></canvas>"))
            .expect("the effect file is written");
    }
    let engine = Arc::new(FakeEngine::default());
    let (scenes_tx, mut scenes_rx) = tokio::sync::mpsc::unbounded_channel();
    let watched = Arc::new(WatchedEngine { inner: engine.clone(), scenes: scenes_tx });
    let (started_tx, mut started_rx) = tokio::sync::mpsc::unbounded_channel();
    let armed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let builder_armed = Arc::clone(&armed);
    let builder: canvas_daemon::user_effects::Builder = Arc::new(move |id: &str, _source: &str| {
        if id == "html:slow" && builder_armed.load(std::sync::atomic::Ordering::SeqCst) {
            let _ = started_tx.send(());
            std::thread::sleep(Duration::from_millis(400));
        }
        Ok(Box::new(common::FakeEffect::new(id)) as Box<dyn canvas_proto::traits::Effect>)
    });
    let mut store = base_store();
    store.home = home.0.clone();
    store.scenes.scenes = vec![gaming("html:slow", Props::new(), 100), other("html:fast")];
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::with_displays(
        store,
        watched,
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
        Box::new(canvas_daemon::displays::NoDisplays),
    );
    app.fakes = true;
    app.pipe = Arc::new(FakePipeLink::default());
    app.inputs = Arc::new(canvas_daemon::capture::DaemonInputs::empty());
    app.effects_dir = folder.clone();
    app.user_effects = Arc::new(canvas_daemon::user_effects::UserEffects::new(builder));
    app.user_effects.rescan(&folder);
    armed.store(true, std::sync::atomic::Ordering::SeqCst);
    let app_for_effect = Arc::new(app);
    let router = api::router(app_for_effect.clone());
    let slow = tokio::spawn({
        let router = router.clone();
        async move {
            router
                .oneshot(request("PUT", routes::SCENE_ACTIVE, Some(r#"{"id":"gaming"}"#.into())))
                .await
                .expect("the router answers")
        }
    });
    started_rx.recv().await.expect("the slow effect started loading");
    slow.abort();
    assert!(slow.await.is_err(), "the slow scene's client left");
    let fast = {
        let router = router.clone();
        tokio::spawn(async move {
            router
                .oneshot(request("PUT", routes::SCENE_ACTIVE, Some(r#"{"id":"other"}"#.into())))
                .await
                .expect("the router answers")
        })
    };
    let response = fast.await.expect("the fast scene task finished");
    assert_eq!(response.status(), StatusCode::OK);
    // Wait for the slow build to reach the engine, whenever it does.
    loop {
        match scenes_rx.recv().await {
            Some(ids) if ids.iter().any(|id| id == "html:slow") => break,
            Some(_) => continue,
            None => panic!("the engine saw no slow scene"),
        }
    }
    assert_eq!(
        app_for_effect.store.read().await.scenes.active,
        "other",
        "the store holds the newer scene"
    );
    assert_eq!(
        engine.effect_id.lock().unwrap().as_deref(),
        Some("html:fast"),
        "the lights show the newer scene, not the abandoned slow one"
    );
}

// ---- A-297: two quick audio picks end on the last one saved ----

struct SlowAudio {
    inner: canvas_daemon::capture::audio::FakeBackend,
    started: Mutex<Option<tokio::sync::mpsc::UnboundedSender<()>>>,
}

impl canvas_daemon::capture::audio::AudioBackend for SlowAudio {
    fn enumerate(&self) -> Vec<canvas_proto::audio::AudioEndpoint> {
        canvas_daemon::capture::audio::AudioBackend::enumerate(&self.inner)
    }
    fn resolve(&self, requested: &AudioSource) -> canvas_proto::audio::ResolvedAudioSource {
        if matches!(requested, AudioSource::Endpoint { id, .. } if id == "slow") {
            if let Some(tx) = self.started.lock().unwrap().take() {
                let _ = tx.send(());
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        canvas_daemon::capture::audio::resolve_from(&[], requested)
    }
    fn open(
        &self,
        resolved: &canvas_proto::audio::ResolvedAudioSource,
        shared: &canvas_daemon::capture::audio::Shared,
        snapshot: &Arc<Mutex<canvas_daemon::capture::audio::CaptureSnapshot>>,
        stop: &Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<(), canvas_daemon::capture::audio::OpenError> {
        canvas_daemon::capture::audio::AudioBackend::open(&self.inner, resolved, shared, snapshot, stop)
    }
    fn peak(&self, resolved: &canvas_proto::audio::ResolvedAudioSource) -> Option<f32> {
        canvas_daemon::capture::audio::AudioBackend::peak(&self.inner, resolved)
    }
}

/// A-297: two quick picks save A then B; A's resolve finishes after B's. Live capture must end
/// on B, the pick the file holds.
#[tokio::test]
async fn two_quick_audio_picks_end_on_the_later_saved_one() {
    let (started_tx, mut started_rx) = tokio::sync::mpsc::unbounded_channel();
    let backend = Arc::new(SlowAudio {
        inner: canvas_daemon::capture::audio::FakeBackend::new(),
        started: Mutex::new(Some(started_tx)),
    });
    let inputs = Arc::new(canvas_daemon::capture::DaemonInputs::with_backend(backend));
    let rig = build_rig_with_inputs("audio-race", inputs);
    let slow = AudioSource::Endpoint {
        id: "slow".into(),
        flow: canvas_proto::audio::AudioFlow::Capture,
        name_hint: "Slow".into(),
    };
    let fast = AudioSource::Endpoint {
        id: "fast".into(),
        flow: canvas_proto::audio::AudioFlow::Capture,
        name_hint: "Fast".into(),
    };
    let first = {
        let router = rig.router.clone();
        let body = serde_json::to_string(&slow).unwrap();
        tokio::spawn(async move {
            router
                .oneshot(request("PUT", routes::AUDIO_SOURCE, Some(body)))
                .await
                .expect("the router answers")
        })
    };
    started_rx.recv().await.expect("the slow resolve started");
    let second = {
        let router = rig.router.clone();
        let body = serde_json::to_string(&fast).unwrap();
        tokio::spawn(async move {
            router
                .oneshot(request("PUT", routes::AUDIO_SOURCE, Some(body)))
                .await
                .expect("the router answers")
        })
    };
    assert_eq!(first.await.expect("first finished").status(), StatusCode::OK);
    assert_eq!(second.await.expect("second finished").status(), StatusCode::OK);
    assert_eq!(rig.app.inputs.requested(), fast, "live capture is on the later pick");
    assert_eq!(rig.app.inputs.resolved().requested, fast, "the recorded resolve is the later pick");
    assert_eq!(Store::load_from(&rig.home.0).config.audio_source, fast);
}
