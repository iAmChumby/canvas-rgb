//! A playing stack follows changes to its layers (#945): a deleted, re-added or re-saved effect
//! reaches the instance on the lights at its next frame, and the other layers are not restarted.
//!
//! The effect each test drives is the one the engine is handed (`canvas_daemon::create_effect`),
//! and every change goes through the API's own routes.

use crate::common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_daemon::api;
use canvas_daemon::stack::{AreaMaps, LeafBuilder, LiveMap, StackEffect};
use canvas_daemon::state::App;
use canvas_proto::api::{routes, StackLayerState};
use canvas_proto::geometry::LedSample;
use canvas_proto::props::{InputNeeds, PropertySchema, Props};
use canvas_proto::scene::{Arrangement, Plays};
use canvas_proto::stack::{BlendMode, LayerArea, LayerMask, MaskSource, Stack, StackLayer};
use canvas_proto::traits::{Canvas, Effect, Inputs, LightLeds, StripRead};
use common::{FakeAdapter, FakeEngine};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// One channel counts the frames drawn, so a restart shows as the count going back to 1.
fn counter(channel: usize) -> String {
    let mut parts = ["'0'"; 3];
    parts[channel] = "n * 5";
    format!(
        r#"<head><title>Count {channel}</title></head>
<body><canvas id="stage" width="320" height="200"></canvas></body>
<script>
  var ctx = document.getElementById("stage").getContext("2d");
  var n = 0;
  function draw() {{
    n += 1;
    ctx.fillStyle = "rgb(" + ({}) + "," + ({}) + "," + ({}) + ")";
    ctx.fillRect(0, 0, 320, 200);
    window.requestAnimationFrame(draw);
  }}
  window.requestAnimationFrame(draw);
</script>"#,
        parts[0], parts[1], parts[2]
    )
}

struct Home(PathBuf);

impl Home {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "canvas-rgb-follow-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(path.join("effects")).unwrap();
        Self(path)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Daemon {
    router: axum::Router,
    engine: Arc<FakeEngine>,
    preview: Arc<FakeEngine>,
    app: Arc<App>,
    /// How many HTML effects were built.
    builds: Arc<AtomicUsize>,
    /// Set to n for the n-th HTML build from now to fail, as one out of its load budget does.
    fail_at: Arc<AtomicUsize>,
}

/// A daemon on `home`: a second call on the same folder is a restart.
fn daemon(home: &Path) -> Daemon {
    let folder = home.join("effects");
    let mut store = canvas_daemon::storage::Store::at(home);
    let (lights, scenes) = common::a_scene("solid", &Props::new());
    store.lights = lights;
    store.scenes = scenes;
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let engine = Arc::new(FakeEngine::default());
    let preview = Arc::new(FakeEngine::default());
    *engine.kept.lock().unwrap() = Some(Default::default());
    *preview.kept.lock().unwrap() = Some(Default::default());
    let mut app = App::new(
        store,
        engine.clone(),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    app.effects_dir = folder.clone();
    let builds = Arc::new(AtomicUsize::new(0));
    let base = canvas_daemon::user_effects::html_builder();
    let counted = Arc::clone(&builds);
    let fail_at = Arc::new(AtomicUsize::new(0));
    let failing = Arc::clone(&fail_at);
    app.user_effects = Arc::new(canvas_daemon::user_effects::UserEffects::new(Arc::new(
        move |id: &str, source: &str| {
            counted.fetch_add(1, Ordering::SeqCst);
            let left = failing.load(Ordering::SeqCst);
            failing.store(left.saturating_sub(1), Ordering::SeqCst);
            if left == 1 {
                return Err("the load ran out of time".to_string());
            }
            if source.contains("breaks-when-bad") {
                let read = StripRead::Cell;
                return Ok(Box::new(Fake { read }) as Box<dyn Effect>);
            }
            base(id, source)
        },
    )));
    app.user_effects.rescan(&folder);
    // Never the PC's own microphone or screen.
    app.inputs = Arc::new(canvas_daemon::capture::DaemonInputs::disabled());
    // A frozen clock: a slow frame on a busy machine must not hold a layer.
    let now = std::time::Instant::now();
    app.stacks =
        Arc::new(canvas_daemon::stacks::Stacks::new(home).with_clock(Arc::new(move || now)));
    app.stacks.reload(&app.user_effects);
    app.stack_preview.install_engine(preview.clone());
    let app = Arc::new(app);
    Daemon {
        router: api::router(app.clone()),
        engine,
        preview,
        app,
        builds,
        fail_at,
    }
}

impl Daemon {
    async fn send(
        &self,
        method: &str,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> serde_json::Value {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("host", "127.0.0.1:9430")
            .header("authorization", format!("Bearer {TOKEN}"))
            .header("content-type", "application/json")
            .body(body.map_or_else(Body::empty, |b| Body::from(b.to_string())))
            .unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 4 * 1024 * 1024)
            .await
            .unwrap();
        let answer = serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null);
        assert_eq!(status, StatusCode::OK, "{method} {path}: {answer}");
        answer
    }

    async fn import(&self, name: &str, html: &str) {
        let body = serde_json::json!({ "file_name": name, "html": html, "replace": true });
        self.send("POST", routes::EFFECTS_IMPORT, Some(body)).await;
    }

    async fn delete(&self, stem: &str) {
        self.send("DELETE", &format!("/api/v1/effects/html:{stem}"), None)
            .await;
    }

    async fn save(&self, stack: &Stack) {
        let path = format!("/api/v1/stacks/{}", stack.id);
        self.send("PUT", &path, Some(serde_json::to_value(stack).unwrap()))
            .await;
    }

    async fn statuses(&self, id: &str) -> Vec<String> {
        let detail = self
            .send("GET", &format!("/api/v1/stacks/{id}"), None)
            .await;
        detail["layers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|layer| layer["status"].as_str().unwrap().to_string())
            .collect()
    }

    /// The instance the engine would be handed, started.
    fn play(&self, id: &str) -> Playing {
        let app = &self.app;
        let mut effect =
            canvas_daemon::create_effect(&app.user_effects, &app.stacks, &app.patterns, id, None)
                .expect("the stack builds");
        effect.init(&Props::new());
        Playing {
            effect,
            canvas: Canvas::with_scale(1.0),
        }
    }
}

/// One frame of each effect an engine holds.
fn frames(engine: &FakeEngine) -> Vec<([u8; 3], [u8; 3])> {
    let mut kept = engine.kept.lock().unwrap();
    let kept = kept.as_mut().expect("the engine keeps effects");
    assert!(!kept.is_empty(), "something is on the engine");
    kept.values_mut()
        .map(|effect| {
            // The group canvas the engine gives a group.
            let mut canvas = Canvas::new(80, 50);
            effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
            halves(&canvas)
        })
        .collect()
}

/// The colors of the left and the right half, in 0 to 255.
fn halves(canvas: &Canvas) -> ([u8; 3], [u8; 3]) {
    let at = |x: u32| {
        canvas
            .get(x, canvas.height / 2)
            .map(|c| (c * 255.0).round() as u8)
    };
    (at(canvas.width / 4), at(canvas.width * 3 / 4))
}

struct Playing {
    effect: Box<dyn Effect>,
    canvas: Canvas,
}

impl Playing {
    /// One frame; the colors of the left and the right half, in 0 to 255.
    fn frame(&mut self) -> ([u8; 3], [u8; 3]) {
        self.effect
            .update(1.0 / 30.0, &mut self.canvas, &Inputs::default());
        halves(&self.canvas)
    }
}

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

fn right_half(mut layer: StackLayer) -> StackLayer {
    layer.area = LayerArea::Rect {
        x: 160.0,
        y: 0.0,
        width: 160.0,
        height: 200.0,
    };
    layer
}

fn masked(mut layer: StackLayer, effect: &str) -> StackLayer {
    layer.mask = Some(LayerMask {
        effect: effect.to_string(),
        source: MaskSource::Luma,
        invert: false,
        amount: 100,
        props: Props::new(),
        extra: Default::default(),
    });
    layer
}

/// `under` over the whole canvas, `over` on its right half.
fn two() -> Stack {
    Stack {
        rev: 0,
        id: "stack:Two".to_string(),
        layers: vec![
            layer("l1", "html:under"),
            right_half(layer("l2", "html:over")),
        ],
        extra: Default::default(),
    }
}

async fn two_playing(tag: &str) -> (Home, Daemon) {
    let home = Home::new(tag);
    let daemon = daemon(&home.0);
    daemon.import("under.html", &counter(0)).await;
    daemon.import("over.html", &counter(2)).await;
    daemon.save(&two()).await;
    (home, daemon)
}

#[tokio::test]
async fn a_deleted_effect_leaves_a_playing_stack_and_the_other_layer_runs_on() {
    let (_home, daemon) = two_playing("delete").await;
    let mut playing = daemon.play("stack:Two");
    playing.frame();
    assert_eq!(playing.frame(), ([20, 0, 0], [0, 0, 20]));

    daemon.delete("over").await;
    // The very next frame: no deleted picture, no black, and the lower layer counts on.
    assert_eq!(playing.frame(), ([30, 0, 0], [30, 0, 0]));
    assert_eq!(daemon.statuses("stack:Two").await, ["ok", "missing_effect"]);

    // Undo is an import of the same file.
    daemon.import("over.html", &counter(2)).await;
    assert_eq!(playing.frame(), ([40, 0, 0], [0, 0, 10]));
    assert_eq!(daemon.statuses("stack:Two").await, ["ok", "ok"]);
}

#[tokio::test]
async fn a_save_with_the_same_content_restarts_nothing_and_the_last_of_two_saves_wins() {
    let (_home, daemon) = two_playing("resave").await;
    let mut playing = daemon.play("stack:Two");
    assert_eq!(playing.frame(), ([10, 0, 0], [0, 0, 10]));

    daemon.import("over.html", &counter(2)).await;
    assert_eq!(
        playing.frame(),
        ([20, 0, 0], [0, 0, 20]),
        "nothing restarted"
    );

    // Two changes before the next frame.
    daemon.import("over.html", &counter(0)).await;
    daemon.import("over.html", &counter(1)).await;
    assert_eq!(playing.frame(), ([30, 0, 0], [0, 10, 0]));
}

#[tokio::test]
async fn a_deleted_mask_leaves_the_layer_unmasked_until_it_is_back() {
    let home = Home::new("mask");
    let daemon = daemon(&home.0);
    daemon.import("under.html", &counter(0)).await;
    // Black: it hides the whole layer it masks.
    let black = counter(0).replace("n * 5", "0");
    daemon.import("black.html", &black).await;
    let stack = Stack {
        rev: 0,
        id: "stack:Masked".to_string(),
        layers: vec![masked(layer("l1", "html:under"), "html:black")],
        extra: Default::default(),
    };
    daemon.save(&stack).await;
    let mut playing = daemon.play("stack:Masked");
    assert_eq!(playing.frame().0, [0, 0, 0]);

    daemon.delete("black").await;
    assert_eq!(
        playing.frame().0,
        [20, 0, 0],
        "unmasked, and the layer itself ran on"
    );
    daemon.import("black.html", &black).await;
    assert_eq!(playing.frame().0, [0, 0, 0]);
}

#[tokio::test]
async fn a_layer_whose_effect_does_not_load_joins_when_it_is_saved_right() {
    let home = Home::new("broken");
    std::fs::write(
        home.0.join("effects").join("over.html"),
        "<script>throw 1;</script>",
    )
    .unwrap();
    let daemon = daemon(&home.0);
    daemon.import("under.html", &counter(0)).await;
    daemon.save(&two()).await;
    let mut playing = daemon.play("stack:Two");
    assert_eq!(playing.frame(), ([10, 0, 0], [10, 0, 0]));

    daemon.import("over.html", &counter(2)).await;
    assert_eq!(playing.frame(), ([20, 0, 0], [0, 0, 10]));
}

#[tokio::test]
async fn a_stack_previewed_and_on_the_lights_takes_the_change_without_building_again() {
    let (_home, daemon) = two_playing("both").await;
    let stack = two();
    // The preview body names no `props`; the draft body does (#913: an unnamed field is refused).
    let beat = |seq: u64| serde_json::json!({ "stack": stack, "epoch": "0123456789abcdef", "seq": seq });
    let draft = |seq: u64| serde_json::json!({ "stack": stack, "epoch": "0123456789abcdef", "seq": seq, "props": {} });
    daemon
        .send("PUT", routes::STACK_PREVIEW, Some(beat(1)))
        .await;
    daemon
        .send("PUT", routes::EFFECT_DRAFT, Some(draft(1)))
        .await;
    for engine in [&daemon.preview, &daemon.engine] {
        assert_eq!(frames(engine), [([10, 0, 0], [0, 0, 10])]);
    }

    daemon.delete("over").await;
    for engine in [&daemon.preview, &daemon.engine] {
        assert_eq!(frames(engine), [([20, 0, 0], [20, 0, 0])]);
    }
    let before = daemon.builds.load(Ordering::SeqCst);
    daemon
        .send("PUT", routes::STACK_PREVIEW, Some(beat(2)))
        .await;
    assert_eq!(
        daemon.builds.load(Ordering::SeqCst),
        before,
        "the preview built no layer again"
    );
    daemon
        .send("PUT", routes::EFFECT_DRAFT, Some(draft(2)))
        .await;
    assert_eq!(
        daemon.builds.load(Ordering::SeqCst),
        before,
        "the draft built no layer again"
    );
}

#[tokio::test]
async fn after_a_restart_a_stack_without_the_effect_plays_and_takes_it_back() {
    let (home, daemon_before) = two_playing("restart").await;
    daemon_before.delete("over").await;
    drop(daemon_before);

    let daemon = daemon(&home.0);
    assert_eq!(daemon.statuses("stack:Two").await, ["ok", "missing_effect"]);
    let mut playing = daemon.play("stack:Two");
    assert_eq!(playing.frame(), ([10, 0, 0], [10, 0, 0]));
    daemon.import("over.html", &counter(2)).await;
    assert_eq!(playing.frame(), ([20, 0, 0], [0, 0, 10]));
    daemon.delete("over").await;
    assert_eq!(playing.frame(), ([30, 0, 0], [30, 0, 0]));
}

// ---------------------------------------------------------------- capture (A-089, A-088)

#[tokio::test]
async fn capture_follows_the_layers_that_can_appear() {
    let home = Home::new("capture");
    let daemon = daemon(&home.0);
    let stack = Stack {
        rev: 0,
        id: "stack:Loud".to_string(),
        layers: vec![masked(layer("l1", "html:under"), "audio_spectrum")],
        extra: Default::default(),
    };
    let activate = "/api/v1/effects/stack:Loud/activate";

    // The layer's own effect is missing, so its audio mask never runs.
    daemon.save(&stack).await;
    daemon
        .send("POST", activate, Some(serde_json::json!({})))
        .await;
    assert!(
        !daemon.app.inputs.audio_needed(),
        "no capture for a layer that cannot appear"
    );

    daemon.import("under.html", &counter(0)).await;
    assert!(
        daemon.app.inputs.audio_needed(),
        "the layer is back, and its mask listens"
    );

    daemon.delete("under").await;
    assert!(!daemon.app.inputs.audio_needed());
}

/// The active scene as three groups, `a`, `b` and `c`, playing these.
async fn set_groups(daemon: &Daemon, effects: [&str; 3]) {
    {
        let mut store = daemon.app.store.write().await;
        let scene = &mut store.scenes.scenes[0];
        let first = scene.groups[0].clone();
        scene.groups = ["a", "b", "c"]
            .into_iter()
            .zip(effects)
            .map(|(id, effect)| {
                let mut group = first.clone();
                group.id = id.to_string();
                group.name = id.to_string();
                group.plays = Plays::Effect { effect: effect.to_string(), props: Props::new() };
                group
            })
            .collect();
    }
}

/// A mask whose file is missing takes no HTML runtime. One that comes back to a scene that has
/// since filled up leaves a group dark, as applying that scene would.
#[tokio::test]
async fn an_effect_that_comes_back_stays_inside_the_scenes_html_limit() {
    let home = Home::new("limit");
    let daemon = daemon(&home.0);
    for name in ["mask.html", "one.html", "two.html"] {
        daemon.import(name, &counter(0)).await;
    }
    let stack = Stack {
        rev: 0,
        id: "stack:Masked".to_string(),
        layers: vec![masked(layer("l1", "solid"), "html:mask")],
        extra: Default::default(),
    };
    daemon.save(&stack).await;
    daemon.delete("mask").await;
    set_groups(&daemon, ["stack:Masked", "html:one", "html:two"]).await;
    canvas_daemon::scenes::apply_active(&daemon.app, false).await;
    assert!(daemon.app.scene.failures().is_empty());

    daemon.import("mask.html", &counter(0)).await;
    assert_eq!(daemon.app.scene.failures().len(), 1, "one group is over the limit");
}

/// A layer whose effect does not build runs no mask, so nothing listens for it: named in another
/// case than the file, or a build that fails when the file arrives.
#[tokio::test]
async fn a_layer_that_does_not_build_asks_for_no_capture() {
    for (tag, named) in [("case", "html:Under"), ("fails", "html:under")] {
        let home = Home::new(tag);
        let daemon = daemon(&home.0);
        let stack = Stack {
            rev: 0,
            id: "stack:Loud".to_string(),
            layers: vec![masked(layer("l1", named), "audio_spectrum")],
            extra: Default::default(),
        };
        daemon.save(&stack).await;
        daemon.send("POST", "/api/v1/effects/stack:Loud/activate", Some(serde_json::json!({}))).await;
        if tag == "fails" {
            // The import's check and its rescan load the file; the stack's own build is third.
            daemon.fail_at.store(3, Ordering::SeqCst);
        }
        daemon.import("under.html", &counter(0)).await;
        assert!(!daemon.app.inputs.audio_needed(), "{tag}: capture is on");
        if tag == "case" {
            daemon.import("under.html", &counter(1)).await;
            assert!(!daemon.app.inputs.audio_needed(), "{tag}: capture is on after a new save");
        }
        let mut kept = daemon.engine.kept.lock().unwrap();
        for effect in kept.as_mut().unwrap().values_mut() {
            effect.update(1.0 / 30.0, &mut Canvas::new(80, 50), &Inputs::default());
            assert!(!effect.schema().needs.audio, "{tag}: the mask is built");
        }
    }
}

/// A replaced mask starts with the value on the lights, not the one it was built with.
#[tokio::test]
async fn a_replaced_mask_starts_with_the_live_values() {
    // A mask that panics while `bad` is true.
    let mask = |note: &str| {
        format!(r#"<head></head><body></body><script>// breaks-when-bad {note}</script>"#)
    };
    let home = Home::new("live-mask");
    let daemon = daemon(&home.0);
    daemon.import("under.html", &counter(0)).await;
    daemon.import("m.html", &mask("one")).await;
    let mut stack = Stack {
        rev: 0,
        id: "stack:Masked".to_string(),
        layers: vec![masked(layer("l1", "html:under"), "html:m")],
        extra: Default::default(),
    };
    let props = &mut stack.layers[0].mask.as_mut().unwrap().props;
    props.insert("bad".into(), canvas_proto::PropValue::Bool(true));
    daemon.save(&stack).await;
    let mut playing = daemon.play("stack:Masked");
    stack.layers[0].mask.as_mut().unwrap().props.insert("bad".into(), canvas_proto::PropValue::Bool(false));
    stack.rev = 0;
    daemon.save(&stack).await;
    playing.frame();

    daemon.import("m.html", &mask("two")).await;
    playing.frame();
    assert_eq!(daemon.statuses("stack:Masked").await, ["ok"]);
}

/// While a takeover holds the lights the HTML limit and the captures wait for its end, so a part
/// that needs one of them does too.
#[tokio::test]
async fn an_import_during_a_takeover_starts_no_effect_past_the_limit() {
    let home = Home::new("takeover");
    let daemon = daemon(&home.0);
    for name in ["mask.html", "one.html", "two.html"] {
        daemon.import(name, &counter(0)).await;
    }
    let stack = Stack {
        rev: 0,
        id: "stack:Masked".to_string(),
        layers: vec![masked(layer("l1", "solid"), "html:mask")],
        extra: Default::default(),
    };
    daemon.save(&stack).await;
    set_groups(&daemon, ["stack:Masked", "html:one", "solid"]).await;
    canvas_daemon::scenes::apply_active(&daemon.app, false).await;
    let beat = serde_json::json!({ "stack": stack, "epoch": "0123456789abcdef", "seq": 1, "props": {} });
    daemon.send("PUT", routes::EFFECT_DRAFT, Some(beat)).await;
    daemon.delete("mask").await;
    // The scene fills up while the draft holds the lights.
    set_groups(&daemon, ["stack:Masked", "html:one", "html:two"]).await;

    daemon.import("mask.html", &counter(0).replace("n * 5", "0")).await;
    let mut kept = daemon.engine.kept.lock().unwrap();
    let draft = kept.as_mut().unwrap().get_mut("a").expect("the draft is on the group");
    let mut canvas = Canvas::new(80, 50);
    draft.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    assert_ne!(halves(&canvas).0, [0, 0, 0], "a third HTML runtime started");
}

// ---------------------------------------------------------------- A-090, A-092

struct Fake {
    read: StripRead,
}

impl Effect for Fake {
    fn schema(&self) -> PropertySchema {
        PropertySchema {
            id: "fake".into(),
            name: "Fake".into(),
            description: String::new(),
            needs: InputNeeds::default(),
            properties: Vec::new(),
            presets: Vec::new(),
            thumbnail: None,
        }
    }
    fn init(&mut self, props: &Props) {
        let bad = props.get("bad") == Some(&canvas_proto::PropValue::Bool(true));
        assert!(!bad, "a value this effect cannot take");
    }
    fn update(&mut self, _dt: f32, canvas: &mut Canvas, _inputs: &Inputs) {
        canvas.fill([1.0, 0.0, 0.0]);
    }
    fn strip_read(&self) -> StripRead {
        self.read
    }
}

fn fakes() -> LeafBuilder {
    Arc::new(|id: &str| {
        let read = if id == "column" {
            StripRead::Column
        } else {
            StripRead::Cell
        };
        Ok(Box::new(Fake { read }) as Box<dyn Effect>)
    })
}

fn built(stack: &Stack) -> (StackEffect, Arc<std::sync::RwLock<LiveMap>>) {
    let live = Arc::new(std::sync::RwLock::new(LiveMap::from_stack(stack, 1)));
    let areas = Arc::new(std::sync::RwLock::new(AreaMaps::default()));
    (
        StackEffect::new(stack, fakes(), Arc::clone(&live), areas),
        live,
    )
}

fn change(live: &std::sync::RwLock<LiveMap>, stack: &Stack) {
    let mut next = LiveMap::from_stack(stack, 0);
    let mut held = live.write().unwrap();
    next.version = held.version + 1;
    *held = next;
}

/// A-090: showing a layer that reads a strip differently from the rest, while the stack plays,
/// takes the per-LED path.
#[test]
fn a_layer_shown_later_is_read_on_a_strip_its_own_way() {
    for (first, second) in [("column", "cell"), ("cell", "column")] {
        let mut stack = Stack {
            rev: 0,
            id: "stack:Strip".to_string(),
            layers: vec![layer("l1", first), layer("l2", second)],
            extra: Default::default(),
        };
        stack.layers[1].visible = false;
        let (mut effect, live) = built(&stack);
        effect.init(&Props::new());
        let mut canvas = Canvas::with_scale(1.0);
        let leds = [LedSample {
            center_x: 10.0,
            center_y: 100.0,
            bounds: [0.0, 90.0, 20.0, 110.0],
            sampled: true,
        }];
        let id = "fake:x#z0".to_string();
        let mut out = Vec::new();
        let light = || LightLeds {
            id: &id,
            arrangement: Arrangement::Strip,
            leds: &leds,
        };
        effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
        assert!(
            !effect.led_colours(light(), &mut out),
            "{first}: one read, one picture"
        );

        stack.layers[1].visible = true;
        change(&live, &stack);
        effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
        assert!(
            effect.led_colours(light(), &mut out),
            "{second} shown over {first}"
        );
    }
}

/// A-092: a live mask value that breaks the mask is reported at once.
#[test]
fn a_mask_broken_by_a_live_value_is_reported() {
    let mut stack = Stack {
        rev: 0,
        id: "stack:Broken".to_string(),
        layers: vec![masked(layer("l1", "cell"), "cell")],
        extra: Default::default(),
    };
    let (effect, live) = built(&stack);
    let reported = Arc::new(Mutex::new(Vec::new()));
    let mut effect = effect.with_status_sink(Arc::clone(&reported));
    effect.init(&Props::new());
    let mut canvas = Canvas::with_scale(1.0);
    effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    assert!(reported.lock().unwrap().is_empty());

    stack.layers[0]
        .mask
        .as_mut()
        .unwrap()
        .props
        .insert("bad".into(), canvas_proto::PropValue::Bool(true));
    change(&live, &stack);
    effect.update(1.0 / 30.0, &mut canvas, &Inputs::default());
    let reported = reported.lock().unwrap();
    assert_eq!(
        reported.first().map(|s| s.status),
        Some(StackLayerState::Faulted),
        "{reported:?}"
    );
}
