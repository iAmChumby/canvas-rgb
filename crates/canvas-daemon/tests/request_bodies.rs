//! Issue #913 (A-084, A-256): a body field the daemon does not know is refused with 422
//! and named, on every route that takes a body, and a non-object body is refused where an
//! object is expected.
//!
//! The table in `rows` is the walk: one row per body route. A new body route must add a
//! row here, or it can silently start ignoring misspelled fields again.
//!
//! Routes deliberately not in the table:
//! - `POST /config/import`: its body is a saved file from an export, possibly made by a
//!   newer build. Saved files keep accepting unknown fields (A-208); the import's own
//!   validation still runs on the fields it knows.
//! - `PUT /patterns/{id}`: a pattern document round-trips its unknown fields by design
//!   (the patterns file keeps them, and the API shows them), so there is no unknown
//!   top-level field to refuse.
//! - `PATCH /peripherals/{id}`: the body is a map of device setting names, whose keys
//!   only the device's adapter knows. The adapter refuses an unknown key, and the route
//!   has no schema of its own to refuse against.
//! - `PATCH /effects/{id}/defaults` and `PATCH /scenes/{id}/groups/{g}/props`: the body
//!   is a map of effect property names, not request fields. A saved preset can hold a
//!   key its effect no longer has, and the editor sends the preset's values as they are;
//!   main drops that key quietly (`fit_props_to_schema`) and applies the rest, and that
//!   stays. The object rule still applies: a non-object body is refused.
//! - The no-body POSTs (`quit`, `diag/bundle`, the dismissals, chain setup start) take
//!   no body, so there is nothing to refuse.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_daemon::api;
use canvas_daemon::state::App;
use crate::common::{FakeAdapter, FakeEngine};
use std::sync::Arc;
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const BOGUS: &str = "bogus913";

struct TempHome {
    path: std::path::PathBuf,
}

impl TempHome {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "canvas-rgb-reqbodies-{}-{:?}",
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

fn build_seeded(seed: impl FnOnce(&std::path::Path)) -> (axum::Router, TempHome) {
    let home = TempHome::new();
    seed(&home.path);
    let store = canvas_daemon::storage::Store::load_from(&home.path);
    let engine = Arc::new(FakeEngine::default());
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = Arc::new(App::new(
        store,
        engine,
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    ));
    (api::router(app), home)
}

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

async fn text(response: axum::response::Response) -> String {
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
        .await
        .expect("the body is bounded");
    String::from_utf8_lossy(&bytes).into_owned()
}

/// One scene on disk, playing the built-in `aurora` effect in one group, so the
/// group-props route has a schema to check prop names against.
fn seed_a_scene(home: &std::path::Path) {
    std::fs::write(
        home.join("lights.json"),
        r#"{"schema_version":1,"lights":[{"id":"light1","device_id":"dev","zone_index":0,"arrangement":"single","reversed":false}],"chains":[]}"#,
    )
    .expect("the seeded lights file writes");
    std::fs::write(
        home.join("scenes.json"),
        r#"{"schema_version":1,"active":"main","scenes":[{"id":"main","name":"Main","rev":1,"groups":[{"id":"left","name":"Left","members":["light1"],"plays":{"type":"effect","effect":"aurora","props":{}}}]}]}"#,
    )
    .expect("the seeded scenes file writes");
}

struct Row {
    name: &'static str,
    method: &'static str,
    path: &'static str,
    body: String,
}

/// Every route that takes a JSON body, with a body that is valid apart from one unknown
/// field (`bogus913`). Settings is walked separately, from its own GET.
fn rows() -> Vec<Row> {
    let b = BOGUS;
    let stack = r#"{"id":"stack:x","rev":0,"layers":[]}"#;
    let scene = r#"{"id":"s1","name":"S","rev":1,"groups":[]}"#;
    vec![
        Row { name: "safe-start", method: "PUT", path: "/api/v1/safe-start", body: format!(r#"{{"mode":"normal","{b}":1}}"#) },
        Row { name: "output", method: "PATCH", path: "/api/v1/output", body: format!(r#"{{"brightness":80,"{b}":1}}"#) },
        Row { name: "device zone", method: "PATCH", path: "/api/v1/devices/dev/zones/0", body: format!(r#"{{"led_count":10,"{b}":1}}"#) },
        Row { name: "identify", method: "POST", path: "/api/v1/devices/dev/identify", body: format!(r#"{{"zone":0,"led":0,"{b}":1}}"#) },
        Row { name: "white-balance", method: "PUT", path: "/api/v1/devices/dev/white-balance", body: format!(r#"{{"red":1.0,"green":1.0,"blue":1.0,"{b}":1}}"#) },
        Row { name: "effect put", method: "PUT", path: "/api/v1/effects/aurora", body: format!(r#"{{"schema":{{}},"favorite":false,"user_presets":[],"props":{{}},"{b}":1}}"#) },
        Row { name: "effect import", method: "POST", path: "/api/v1/effects/import", body: format!(r#"{{"file_name":"x.html","html":"<html></html>","replace":false,"{b}":1}}"#) },
        Row { name: "effect inspect", method: "POST", path: "/api/v1/effects/inspect", body: format!(r#"{{"file_name":"x.html","html":"<html></html>","{b}":1}}"#) },
        Row { name: "preset create", method: "POST", path: "/api/v1/effects/aurora/presets", body: format!(r#"{{"name":"p","props":{{}},"{b}":1}}"#) },
        Row { name: "preset replace", method: "PUT", path: "/api/v1/effects/aurora/presets/p", body: format!(r#"{{"props":{{}},"expected":{{}},"{b}":1}}"#) },
        Row { name: "effect activate", method: "POST", path: "/api/v1/effects/aurora/activate", body: format!(r#"{{"props":{{}},"preset":null,"{b}":1}}"#) },
        Row { name: "effect favorite", method: "PUT", path: "/api/v1/effects/aurora/favorite", body: format!(r#"{{"favorite":true,"{b}":1}}"#) },
        Row { name: "effect preview", method: "POST", path: "/api/v1/effects/preview", body: format!(r#"{{"html":"<html></html>","props":{{}},"{b}":1}}"#) },
        Row { name: "effect draft", method: "PUT", path: "/api/v1/effects/draft", body: format!(r#"{{"html":"<html></html>","props":{{}},"{b}":1}}"#) },
        Row { name: "scene create", method: "POST", path: "/api/v1/scenes", body: format!(r#"{{"name":"x","{b}":1}}"#) },
        Row { name: "scenes write", method: "PUT", path: "/api/v1/scenes", body: format!(r#"{{"{b}":1}}"#) },
        Row { name: "scene put", method: "PUT", path: "/api/v1/scenes/s1", body: format!(r#"{{"scene":{scene},"expected_rev":1,"{b}":1}}"#) },
        Row { name: "scene active", method: "PUT", path: "/api/v1/scenes/active", body: format!(r#"{{"id":"s1","{b}":1}}"#) },
        Row { name: "group brightness", method: "PUT", path: "/api/v1/scenes/main/groups/left/brightness", body: format!(r#"{{"brightness":50,"{b}":1}}"#) },
        Row { name: "group move", method: "POST", path: "/api/v1/scenes/main/groups/left/move", body: format!(r#"{{"to":"s2","copy":false,"expected_rev_from":1,"expected_rev_to":1,"{b}":1}}"#) },
        Row { name: "lights flash", method: "POST", path: "/api/v1/lights/flash", body: format!(r#"{{"lights":[],"{b}":1}}"#) },
        Row { name: "light patch", method: "PATCH", path: "/api/v1/lights/light1", body: format!(r#"{{"reversed":true,"{b}":1}}"#) },
        Row { name: "chain setup light", method: "POST", path: "/api/v1/chains/dev/0/setup/light", body: format!(r#"{{"session":"s","runs":[],"{b}":1}}"#) },
        Row { name: "chain setup cancel", method: "DELETE", path: "/api/v1/chains/dev/0/setup", body: format!(r#"{{"session":"s","{b}":1}}"#) },
        Row { name: "chain setup commit", method: "POST", path: "/api/v1/chains/dev/0/setup/commit", body: format!(r#"{{"session":"s","parts":[],"{b}":1}}"#) },
        Row { name: "chain setup empty", method: "POST", path: "/api/v1/chains/dev/0/setup/empty", body: format!(r#"{{"session":"s","{b}":1}}"#) },
        Row { name: "stack preview", method: "PUT", path: "/api/v1/stacks/preview", body: format!(r#"{{"stack":{stack},"epoch":"e","seq":1,"{b}":1}}"#) },
        Row { name: "stack put", method: "PUT", path: "/api/v1/stacks/stack:x", body: format!(r#"{{"id":"stack:x","rev":0,"layers":[],"{b}":1}}"#) },
        Row { name: "display put", method: "PUT", path: "/api/v1/displays/dev:1", body: format!(r#"{{"device":"dev:1","source":{{"kind":"api"}},"unit":"celsius","decimals":1,"blink_above":null,"{b}":1}}"#) },
        Row { name: "display value", method: "PUT", path: "/api/v1/displays/dev:1/value", body: format!(r#"{{"value":1.0,"{b}":1}}"#) },
        Row { name: "peripheral access", method: "PUT", path: "/api/v1/peripherals/dev/access", body: format!(r#"{{"reads":true,"writes":false,"{b}":1}}"#) },
        Row { name: "fan hot", method: "PUT", path: "/api/v1/fans/hot", body: format!(r#"{{"cpu_c":81.0,"gpu_c":null,"board_c":null,"{b}":1}}"#) },
        Row { name: "fan gpu without board", method: "PUT", path: "/api/v1/fans/gpu-without-board", body: format!(r#"{{"enabled":true,"{b}":1}}"#) },
        Row { name: "fan header", method: "PATCH", path: "/api/v1/fans/headers/cpu_fan", body: format!(r#"{{"mode":"fixed","percent":50,"{b}":1}}"#) },
        Row { name: "fan header availability", method: "PUT", path: "/api/v1/fans/headers/cpu_fan/availability", body: format!(r#"{{"available":true,"{b}":1}}"#) },
        Row { name: "fan profile switch", method: "PATCH", path: "/api/v1/fans/profile", body: format!(r#"{{"name":"Quiet","{b}":1}}"#) },
        Row { name: "fan profile put", method: "PUT", path: "/api/v1/fans/profiles/Quiet", body: format!(r#"{{"name":"Quiet","headers":{{}},"{b}":1}}"#) },
        Row { name: "settings", method: "PUT", path: "/api/v1/settings", body: String::new() },
        Row { name: "audio source", method: "PUT", path: "/api/v1/audio/source", body: format!(r#"{{"kind":"follow_default","{b}":1}}"#) },
        Row { name: "audio test", method: "PUT", path: "/api/v1/audio/test", body: format!(r#"{{"listen":true,"{b}":1}}"#) },
        Row { name: "fail sensor", method: "POST", path: "/api/v1/diag/fail-sensor", body: format!(r#"{{"source":"cpu","{b}":1}}"#) },
        Row { name: "update install", method: "POST", path: "/api/v1/update/install", body: format!(r#"{{"installer":"x","signature":"y","{b}":1}}"#) },
    ]
}

/// The walk (A-256): every body route refuses an unknown field with 422 naming it.
#[tokio::test]
async fn every_body_route_refuses_an_unknown_field_and_names_it() {
    let (router, _home) = build_seeded(seed_a_scene);
    let mut failures = Vec::new();
    for row in rows() {
        let body = if row.name == "settings" {
            let response = router
                .clone()
                .oneshot(Request::builder().method("GET").uri(row.path).header("host", "127.0.0.1:9430").header("authorization", format!("Bearer {TOKEN}")).body(Body::empty()).expect("the request builds"))
                .await
                .expect("the router answers");
            let mut settings: serde_json::Value =
                serde_json::from_str(&text(response).await).expect("the settings read as JSON");
            settings[BOGUS] = serde_json::json!(1);
            settings.to_string()
        } else {
            row.body.clone()
        };
        let response = router
            .clone()
            .oneshot(request_with_body(row.method, row.path, &body))
            .await
            .expect("the router answers");
        let status = response.status();
        let body_text = text(response).await;
        if status != StatusCode::UNPROCESSABLE_ENTITY || !body_text.contains(BOGUS) {
            failures.push(format!(
                "{} ({} {}): status {}, body: {}",
                row.name,
                row.method,
                row.path,
                status,
                body_text.chars().take(300).collect::<String>()
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "body routes that did not refuse an unknown field by name:\n{}",
        failures.join("\n")
    );
}

/// The same walk with `[]` as the body: no body route expects an array, so every one
/// refuses it instead of reading it as an empty object (A-084's other half).
#[tokio::test]
async fn every_body_route_refuses_an_array_body() {
    let (router, _home) = build_seeded(seed_a_scene);
    let mut failures = Vec::new();
    for row in rows() {
        for body in ["[]", r#"["x"]"#, "5"] {
            let response = router
                .clone()
                .oneshot(request_with_body(row.method, row.path, body))
                .await
                .expect("the router answers");
            let status = response.status();
            let body_text = text(response).await;
            if status != StatusCode::UNPROCESSABLE_ENTITY {
                failures.push(format!(
                    "{} ({} {} with body {}): status {}, body: {}",
                    row.name,
                    row.method,
                    row.path,
                    body,
                    status,
                    body_text.chars().take(200).collect::<String>()
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "body routes that accepted an array body:\n{}",
        failures.join("\n")
    );
}

/// A-084: `PUT /fans/hot` takes exactly the object the editor and the command line send
/// to go back to automatic (all three kinds, `null` each). An empty object, a partial
/// object and a misspelled key are refused instead of clearing every limit.
#[tokio::test]
async fn fan_hot_refuses_anything_but_the_full_object_and_keeps_all_null() {
    let (router, _home) = build_seeded(|_| {});
    for body in [
        "{}",
        r#"{"cpu_c":81.0}"#,
        r#"{"cpu_cx":81.0,"gpu_c":null,"board_c":null}"#,
        r#"{"cpu":null,"gpu":null,"board":null}"#,
        "[]",
        "null",
        r#"{"cpu_c":81.0,"gpu_c":null}"#,
    ] {
        let response = router
            .clone()
            .oneshot(request_with_body("PUT", "/api/v1/fans/hot", body))
            .await
            .expect("the router answers");
        assert_eq!(
            response.status(),
            StatusCode::UNPROCESSABLE_ENTITY,
            "fan hot body {body} is refused"
        );
    }
    // All three nulls is the editor's and the command line's way back to automatic: it
    // is not refused for its shape. With no fan service here it answers 503, never 422.
    let response = router
        .oneshot(request_with_body("PUT", "/api/v1/fans/hot", r#"{"cpu_c":null,"gpu_c":null,"board_c":null}"#))
        .await
        .expect("the router answers");
    assert_ne!(
        response.status(),
        StatusCode::UNPROCESSABLE_ENTITY,
        "the all-null body back to automatic still works"
    );
}

/// A group takes a saved preset's values as they are: a key the effect no longer has
/// is dropped quietly and the rest apply (the editor sends preset values verbatim).
/// These keys are property names, not request fields, so no unknown-field refusal.
#[tokio::test]
async fn a_group_takes_a_presets_values_with_one_outdated_key() {
    let (router, _home) = build_seeded(seed_a_scene);
    let body = r#"{"speed":{"type":"number","value":1.5},"outdated913":{"type":"number","value":9.0}}"#;
    let response = router
        .oneshot(request_with_body("PATCH", "/api/v1/scenes/main/groups/left/props", body))
        .await
        .expect("the router answers");
    assert_eq!(response.status(), StatusCode::OK, "the outdated key is dropped, not refused");
    let scene: serde_json::Value =
        serde_json::from_str(&text(response).await).expect("the scene reads as JSON");
    let props = &scene["groups"][0]["plays"]["props"];
    assert_eq!(props["speed"], serde_json::json!({"type": "number", "value": 1.5}), "the known key applied");
    assert!(props.get("outdated913").is_none(), "the outdated key was dropped: {props}");
}

/// #913 review: every route that checks a body against a hand-written field list accepts a
/// body carrying every field of its type, serialized from the type itself. A field added to
/// one of those types and forgotten from its list would refuse a real client; this fails
/// first. The answer may still refuse the body for another reason (no fan service, a stale
/// rev), so the assertion is only that no field is named unknown.
#[tokio::test]
async fn every_hand_listed_route_accepts_a_fully_populated_body_of_its_type() {
    use canvas_proto::api::{LightPatch, SceneWrite, ScenesWrite};
    use canvas_proto::audio::{AudioFlow, AudioSource, AudioTestRequest};
    use canvas_proto::color::WhiteBalance;
    use canvas_proto::config::Settings;
    use canvas_proto::device::DeviceId;
    use canvas_proto::display::{DisplayConfig, DisplaySource, DisplayUnit};
    use canvas_proto::fans::{CurvePoint, FanMode, FanProfile, HotLimits, TempSource};
    use canvas_proto::peripheral::PeripheralAccess;
    use canvas_proto::scene::{Arrangement, ChainPartKind, Group, Plays, Scene};
    use canvas_proto::stack::{BlendMode, LayerArea, Stack, StackLayer};

    let scene = Scene {
        id: "main".into(),
        name: "Main".into(),
        rev: 1,
        groups: vec![Group {
            id: "left".into(),
            name: "Left".into(),
            members: vec!["light1".into()],
            plays: Plays::Effect { effect: "aurora".into(), props: Default::default() },
            mode: Default::default(),
            brightness: 100,
            sequence: None,
            extra: Default::default(),
        }],
        extra: Default::default(),
    };
    let settings = Settings { rev: 3, ..Settings::default() };
    let cases: Vec<(&str, &str, String)> = vec![
        ("PUT", "/api/v1/settings", serde_json::to_string(&settings).unwrap()),
        (
            "PUT",
            "/api/v1/devices/dev/white-balance",
            serde_json::to_string(&WhiteBalance { red: 0.5, green: 1.0, blue: 1.0, extra: Default::default() }).unwrap(),
        ),
        (
            "PUT",
            "/api/v1/displays/dev1",
            serde_json::to_string(&DisplayConfig {
                rev: 0,
                device: DeviceId("dev1".into()),
                source: DisplaySource::Fixed { value: 12.5 },
                unit: DisplayUnit::Celsius,
                decimals: 1,
                blink_above: Some(80.0),
                extra: Default::default(),
            })
            .unwrap(),
        ),
        (
            "PUT",
            "/api/v1/fans/profiles/Default",
            serde_json::to_string(&FanProfile {
                name: "Default".into(),
                rev: 1,
                headers: Default::default(),
            })
            .unwrap(),
        ),
        (
            "PUT",
            "/api/v1/fans/hot",
            serde_json::to_string(&HotLimits { cpu_c: Some(75.0), gpu_c: None, board_c: None }).unwrap(),
        ),
        (
            "PUT",
            "/api/v1/peripherals/fake:pad/access",
            serde_json::to_string(&PeripheralAccess { reads: true, writes: true, extra: Default::default() }).unwrap(),
        ),
        (
            "PUT",
            "/api/v1/audio/source",
            serde_json::to_string(&AudioSource::Endpoint {
                id: "endpoint-1".into(),
                flow: AudioFlow::Render,
                name_hint: "Speakers".into(),
            })
            .unwrap(),
        ),
        (
            "PUT",
            "/api/v1/audio/test",
            serde_json::to_string(&AudioTestRequest { listen: false }).unwrap(),
        ),
        (
            "PATCH",
            "/api/v1/fans/headers/cpu_fan",
            serde_json::to_string(&FanMode::Fixed { percent: 50 }).unwrap(),
        ),
        (
            "PATCH",
            "/api/v1/fans/headers/cpu_fan",
            serde_json::to_string(&FanMode::Curve {
                source: TempSource::Cpu,
                points: vec![
                    CurvePoint { temp_c: 40.0, percent: 30 },
                    CurvePoint { temp_c: 70.0, percent: 90 },
                ],
            })
            .unwrap(),
        ),
        (
            "PUT",
            "/api/v1/stacks/stack:full",
            serde_json::to_string(&Stack {
                id: "stack:full".into(),
                rev: 1,
                layers: vec![StackLayer {
                    id: "l1".into(),
                    name: "Base".into(),
                    effect: "solid".into(),
                    props: Default::default(),
                    area: LayerArea::Canvas,
                    blend: BlendMode::Normal,
                    opacity: 100,
                    visible: true,
                    mask: None,
                    extra: Default::default(),
                }],
                extra: Default::default(),
            })
            .unwrap(),
        ),
        (
            "PUT",
            "/api/v1/scenes",
            serde_json::to_string(&ScenesWrite {
                scenes: vec![SceneWrite { scene: scene.clone(), expected_rev: 1 }],
                order: Some(vec!["main".into()]),
                expected_order: Some(vec!["main".into()]),
            })
            .unwrap(),
        ),
        (
            "PATCH",
            "/api/v1/lights/light1",
            serde_json::to_string(&LightPatch {
                name: Some(Some("Desk".into())),
                arrangement: Some(Arrangement::Ring),
                reversed: Some(true),
                kind: Some(ChainPartKind::Fan),
                first_led: Some(0),
            })
            .unwrap(),
        ),
    ];
    for (method, path, body) in cases {
        let (router, _home) = build_seeded(seed_a_scene);
        let response = router
            .oneshot(request_with_body(method, path, &body))
            .await
            .expect("the router answers");
        let status = response.status();
        let body_text = text(response).await;
        assert!(
            !(status == StatusCode::UNPROCESSABLE_ENTITY && body_text.contains("unknown field")),
            "{method} {path} refused a field of its own type as unknown: {body_text} (body: {body})"
        );
    }
}
