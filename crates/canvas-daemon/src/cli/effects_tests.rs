//! Tests for the effects commands of #831: show, edit, defaults, favorite, thumbnail, preview,
//! preset replace and the draft commands.

use super::*;
use std::path::PathBuf;

/// The effect most of these tests are about.
const INK: &str = "html:ink";

/// A small moving HTML effect with one number property.
const TINY: &str = r##"<head>
  <title>Tiny</title>
  <meta property="speed" label="Speed" type="number" min="0" max="10" default="5" />
</head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
  var c = document.getElementById("c");
  var ctx = c.getContext("2d");
  var x = 0;
  function draw() {
    ctx.fillStyle = "#101020";
    ctx.fillRect(0, 0, 320, 200);
    ctx.fillStyle = "#ff0000";
    ctx.fillRect(x, 40, 20, 20);
    x = (x + 4) % 300;
    window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;

/// `html:ink` as `GET /effects/{id}` answers it.
fn ink_detail() -> serde_json::Value {
    serde_json::json!({
        "schema": {
            "id": "html:ink",
            "name": "Ink",
            "description": "Ink on paper",
            "properties": [
                { "key": "speed", "label": "Speed",
                  "kind": { "type": "number", "min": 0.0, "max": 10.0, "step": 1.0, "default": 5.0 } },
                { "key": "tint", "label": "Tint", "kind": { "type": "color", "default": "#112233" } }
            ],
            "presets": [ { "name": "Calm", "props": { "speed": { "type": "number", "value": 2.0 } } } ]
        },
        "favorite": false,
        "user_presets": [ { "name": "Night", "props": { "speed": { "type": "number", "value": 7.0 } } } ],
        "props": { "speed": { "type": "number", "value": 7.0 }, "tint": { "type": "color", "value": "#112233" } }
    })
}

fn effect_path(effect: &str) -> String {
    effect_route(canvas_proto::api::routes::EFFECT, effect)
}

fn effect_route_for(route: &str, effect: &str) -> String {
    effect_route(route, effect)
}

/// What a fake route answers: a value, or a status and a body.
type Reply = Result<serde_json::Value, (u16, serde_json::Value)>;
type BytesReply = Result<Vec<u8>, (u16, serde_json::Value)>;

/// A fake daemon: answers each route it was told about, `404` for anything else, and records
/// every request including reads.
struct FakeApi {
    routes: Vec<(String, String, Reply)>,
    bytes_routes: Vec<(String, BytesReply)>,
    on_write: Option<Box<dyn Fn()>>,
    asked: std::sync::Mutex<Vec<(String, String, Option<String>)>>,
}

impl FakeApi {
    fn new() -> Self {
        Self {
            routes: Vec::new(),
            bytes_routes: Vec::new(),
            on_write: None,
            asked: std::sync::Mutex::new(Vec::new()),
        }
    }

    fn route(mut self, method: &str, path: &str, answer: serde_json::Value) -> Self {
        self.routes.push((method.to_string(), path.to_string(), Ok(answer)));
        self
    }

    fn refuse(mut self, method: &str, path: &str, status: u16, message: &str) -> Self {
        self.routes.push((
            method.to_string(),
            path.to_string(),
            Err((status, serde_json::json!({ "message": message }))),
        ));
        self
    }

    fn bytes(mut self, path: &str, answer: Vec<u8>) -> Self {
        self.bytes_routes.push((path.to_string(), Ok(answer)));
        self
    }

    fn bytes_refuse(mut self, path: &str, status: u16, message: &str) -> Self {
        self.bytes_routes.push((
            path.to_string(),
            Err((status, serde_json::json!({ "message": message }))),
        ));
        self
    }

    fn on_write(mut self, hook: impl Fn() + 'static) -> Self {
        self.on_write = Some(Box::new(hook));
        self
    }

    fn asked(&self) -> Vec<(String, String, Option<String>)> {
        self.asked.lock().unwrap().clone()
    }

    fn writes(&self) -> Vec<(String, String, Option<String>)> {
        self.asked().into_iter().filter(|(method, _, _)| method != "GET").collect()
    }
}

impl Api for FakeApi {
    fn call(&self, method: &str, path: &str, body: Option<&str>) -> Result<serde_json::Value, CliError> {
        self.asked
            .lock()
            .unwrap()
            .push((method.to_string(), path.to_string(), body.map(str::to_string)));
        if method != "GET" {
            if let Some(hook) = &self.on_write {
                hook();
            }
        }
        for (at_method, at_path, answer) in &self.routes {
            if at_method == method && at_path == path {
                return match answer {
                    Ok(value) => Ok(value.clone()),
                    Err((status, body)) => Err(CliError::Api {
                        status: *status,
                        message: body.get("message").and_then(|m| m.as_str()).unwrap_or_default().to_string(),
                        body: Some(body.clone()),
                    }),
                };
            }
        }
        Err(CliError::Api {
            status: 404,
            message: format!("the fake daemon has no route for {method} {path}"),
            body: None,
        })
    }

    fn bytes(&self, path: &str) -> Result<Vec<u8>, CliError> {
        self.asked
            .lock()
            .unwrap()
            .push(("GET".to_string(), path.to_string(), None));
        for (at_path, answer) in &self.bytes_routes {
            if at_path == path {
                return match answer {
                    Ok(value) => Ok(value.clone()),
                    Err((status, body)) => Err(CliError::Api {
                        status: *status,
                        message: body.get("message").and_then(|m| m.as_str()).unwrap_or_default().to_string(),
                        body: Some(body.clone()),
                    }),
                };
            }
        }
        Err(CliError::Api {
            status: 404,
            message: format!("the fake daemon has no route for GET {path}"),
            body: None,
        })
    }
}

fn text_of(output: Output) -> String {
    match output {
        Output::Text(text) => text,
        other => panic!("expected text, got {other:?}"),
    }
}

fn json_of(output: Output) -> serde_json::Value {
    match output {
        Output::Json(value) => value,
        other => panic!("expected JSON, got {other:?}"),
    }
}

/// A temporary folder for plain files, removed when the test ends.
struct Scratch {
    dir: PathBuf,
}

impl Scratch {
    fn new(tag: &str) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "canvas-rgb-fx831-{}-{tag}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the scratch folder is made");
        Self { dir }
    }

    fn write(&self, name: &str, text: &str) -> String {
        let path = self.dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("the folder is made");
        }
        std::fs::write(&path, text).expect("the scratch file is written");
        path.to_string_lossy().into_owned()
    }

    fn path(&self, name: &str) -> String {
        self.dir.join(name).to_string_lossy().into_owned()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A scratch `CANVAS_RGB_HOME` for one test, removed when the test ends. Shares
/// [`HOME_LOCK`] with the other tests that set the process-wide variable.
struct TempHome {
    dir: PathBuf,
    previous: Option<std::ffi::OsString>,
    _one_at_a_time: std::sync::MutexGuard<'static, ()>,
}

impl TempHome {
    fn new(tag: &str) -> Self {
        let one_at_a_time = super::HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("canvas-rgb-fx831-home-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the scratch home is made");
        let previous = std::env::var_os(crate::paths::HOME_ENV);
        std::env::set_var(crate::paths::HOME_ENV, &dir);
        Self { dir, previous, _one_at_a_time: one_at_a_time }
    }

    fn path(&self) -> &std::path::Path {
        &self.dir
    }

    fn write(&self, name: &str, text: &str) -> String {
        let path = self.dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("the folder is made");
        }
        std::fs::write(&path, text).expect("the file is written");
        path.to_string_lossy().into_owned()
    }

    fn files(&self) -> Vec<PathBuf> {
        fn walk(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
            let Ok(entries) = std::fs::read_dir(dir) else { return };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out);
                } else {
                    out.push(path);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.dir, &mut out);
        out.sort();
        out
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        match &self.previous {
            Some(value) => std::env::set_var(crate::paths::HOME_ENV, value),
            None => std::env::remove_var(crate::paths::HOME_ENV),
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn record_at(home: &TempHome) -> PathBuf {
    home.path().join("agent-runs").join("agent-1.json")
}

fn run_folder(home: &TempHome, folder: &str) -> PathBuf {
    home.path().join("agent-runs").join("agent-1").join(folder)
}

fn file_names_in(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|entries| entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    names.sort();
    names
}

fn record_with_preset_night() -> String {
    serde_json::json!({
        "run": "agent-1",
        "prior_active": "gaming",
        "before": { "active": "gaming", "scenes": [], "group_states": [] },
        "scenes": [],
        "presets": [{ "effect": "html:ink", "name": "Night" }],
    })
    .to_string()
}

fn preset_replace_args(rename_to: Option<&str>, props: &[&str], dry_run: bool) -> PresetReplaceArgs {
    PresetReplaceArgs {
        effect: INK.into(),
        name: "Night".into(),
        rename_to: rename_to.map(str::to_string),
        props: props.iter().map(|p| p.to_string()).collect(),
        run: "agent-1".into(),
        dry_run,
    }
}

/// A thumbnail body: `u16 LE width, height, frames`, then RGB bytes.
fn tile_body(width: u16, height: u16, frames: u16) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&width.to_le_bytes());
    body.extend_from_slice(&height.to_le_bytes());
    body.extend_from_slice(&frames.to_le_bytes());
    let pixels = usize::from(width) * usize::from(height) * usize::from(frames);
    for i in 0..pixels {
        body.extend_from_slice(&[(i % 251) as u8, ((i * 7) % 251) as u8, ((i * 13) % 251) as u8]);
    }
    body
}

fn base64_tile(body: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(body)
}

// ---------------------------------------------------------------- clap parsing and help

#[test]
fn the_new_effects_commands_parse_and_their_help_says_what_changes_the_lights() {
    use clap::CommandFactory;
    let cli = Cli::try_parse_from(["canvas-rgb", "effects", "show", "html:ink"]).unwrap();
    match cli.command {
        Command::Effects(EffectsCommand::Show(args)) => assert_eq!(args.effect, "html:ink"),
        other => panic!("{other:?}"),
    }
    let cli = Cli::try_parse_from(["canvas-rgb", "effects", "edit", "html:ink", "--from", "f.json"]).unwrap();
    match cli.command {
        Command::Effects(EffectsCommand::Edit(args)) => {
            assert_eq!((args.effect.as_str(), args.from.as_str()), ("html:ink", "f.json"));
        }
        other => panic!("{other:?}"),
    }
    assert!(Cli::try_parse_from(["canvas-rgb", "effects", "edit", "html:ink"]).is_err());
    let cli = Cli::try_parse_from([
        "canvas-rgb", "effects", "defaults", "html:ink", "--prop", "speed=7", "--prop", "tint=#ff0000",
    ])
    .unwrap();
    match cli.command {
        Command::Effects(EffectsCommand::Defaults(args)) => {
            assert_eq!(args.props, ["speed=7", "tint=#ff0000"]);
        }
        other => panic!("{other:?}"),
    }
    assert!(Cli::try_parse_from(["canvas-rgb", "effects", "defaults", "html:ink"]).is_err());
    let cli = Cli::try_parse_from(["canvas-rgb", "effects", "favorite", "html:ink", "on"]).unwrap();
    match cli.command {
        Command::Effects(EffectsCommand::Favorite(args)) => {
            assert!(args.state.is_on(), "on parses as on");
        }
        other => panic!("{other:?}"),
    }
    assert!(Cli::try_parse_from(["canvas-rgb", "effects", "favorite", "html:ink", "maybe"]).is_err());
    let cli = Cli::try_parse_from(["canvas-rgb", "effects", "thumbnail", "html:ink", "--out", "ink.gif"]).unwrap();
    match cli.command {
        Command::Effects(EffectsCommand::Thumbnail(args)) => assert_eq!(args.out, "ink.gif"),
        other => panic!("{other:?}"),
    }
    assert!(Cli::try_parse_from(["canvas-rgb", "effects", "thumbnail", "html:ink"]).is_err());
    let cli = Cli::try_parse_from([
        "canvas-rgb", "effects", "preview", "ink.html", "--prop", "speed=7", "--out", "ink.png",
    ])
    .unwrap();
    match cli.command {
        Command::Effects(EffectsCommand::Preview(args)) => {
            assert_eq!(args.file, "ink.html");
            assert_eq!(args.props, ["speed=7"]);
            assert_eq!(args.out.as_deref(), Some("ink.png"));
        }
        other => panic!("{other:?}"),
    }
    let cli = Cli::try_parse_from([
        "canvas-rgb", "effects", "preset", "replace", "html:ink", "Night", "--rename-to", "Dusk",
        "--prop", "speed=3", "--run", "agent-1", "--dry-run",
    ])
    .unwrap();
    match cli.command {
        Command::Effects(EffectsCommand::Preset(PresetCommand::Replace(args))) => {
            assert_eq!((args.effect.as_str(), args.name.as_str()), ("html:ink", "Night"));
            assert_eq!(args.rename_to.as_deref(), Some("Dusk"));
            assert_eq!(args.props, ["speed=3"]);
            assert_eq!(args.run, "agent-1");
            assert!(args.dry_run);
        }
        other => panic!("{other:?}"),
    }
    assert!(Cli::try_parse_from(["canvas-rgb", "effects", "preset", "replace", "html:ink", "Night"]).is_err());
    let cli = Cli::try_parse_from(["canvas-rgb", "effects", "draft", "show"]).unwrap();
    assert!(matches!(cli.command, Command::Effects(EffectsCommand::Draft(DraftCommand::Show))));
    let cli = Cli::try_parse_from([
        "canvas-rgb", "effects", "draft", "set", "--html", "ink.html", "--prop", "speed=7",
    ])
    .unwrap();
    match cli.command {
        Command::Effects(EffectsCommand::Draft(DraftCommand::Set(args))) => {
            assert_eq!(args.html.as_deref(), Some("ink.html"));
            assert!(args.stack.is_none() && args.pattern.is_none());
            assert_eq!(args.props, ["speed=7"]);
        }
        other => panic!("{other:?}"),
    }
    let cli = Cli::try_parse_from(["canvas-rgb", "effects", "draft", "clear"]).unwrap();
    assert!(matches!(cli.command, Command::Effects(EffectsCommand::Draft(DraftCommand::Clear(_)))));

    let root = Cli::command();
    let effects = root.find_subcommand("effects").expect("effects");
    let edit_help = effects
        .find_subcommand("edit")
        .expect("edit")
        .clone()
        .render_long_help()
        .to_string();
    assert!(
        edit_help.contains("saved values, presets and favourite as a whole"),
        "the edit help says it replaces the whole document: {edit_help}"
    );
    let draft = effects.find_subcommand("draft").expect("draft");
    let set_help = draft
        .find_subcommand("set")
        .expect("set")
        .clone()
        .render_long_help()
        .to_string();
    assert!(set_help.contains("real lights"), "the draft set help says it plays on the real lights: {set_help}");
    assert!(set_help.contains("15 seconds"), "the draft set help says how long the lease is: {set_help}");
    assert!(set_help.contains("draft clear"), "the draft set help says how to end it: {set_help}");
}

// ---------------------------------------------------------------- show

#[test]
fn effects_show_prints_the_detail_and_passes_refusals_through() {
    let api = FakeApi::new().route("GET", "/api/v1/effects/html%3Amy%20effect", ink_detail());
    let output = effects_show(
        &api,
        &EffectShowArgs { effect: "html:my effect".into() },
        false,
    )
    .expect("the detail prints");
    let text = text_of(output);
    assert_eq!(
        text,
        "id          html:ink\nname        Ink\ndescription Ink on paper\nfavorite    no\nprops       speed=7 tint=#112233\nbuilt-in    Calm\nyours       Night\n",
        "the id is percent-encoded in the path and the summary lists the values and presets"
    );
    assert_eq!(api.asked(), vec![("GET".into(), "/api/v1/effects/html%3Amy%20effect".into(), None)]);
    let json = json_of(effects_show(&api, &EffectShowArgs { effect: "html:my effect".into() }, true).unwrap());
    assert_eq!(json, ink_detail(), "--json prints the API answer unchanged");

    let api = FakeApi::new().refuse("GET", &effect_path("nope"), 404, "no effect with the id or name nope");
    let error = effects_show(&api, &EffectShowArgs { effect: "nope".into() }, false).unwrap_err();
    assert_eq!(error.to_string(), "the API returned 404: no effect with the id or name nope");
    assert_eq!(error.exit_code(), 1);
}

// ---------------------------------------------------------------- edit

#[test]
fn effects_edit_sends_the_document_and_refuses_a_bad_file_before_any_request() {
    let scratch = Scratch::new("edit");
    let document = ink_detail();
    let file = scratch.write("f.json", &document.to_string());
    let answer = serde_json::json!({ "ok": true, "id": "html:ink" });
    let api = FakeApi::new().route("PUT", &effect_path(INK), answer.clone());
    let args = EffectEditArgs { effect: INK.into(), from: file.clone() };
    let text = text_of(effects_edit(&api, &args, false).unwrap());
    assert_eq!(text, "saved html:ink\n");
    let writes = api.writes();
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert_eq!((writes[0].0.as_str(), writes[0].1.as_str()), ("PUT", "/api/v1/effects/html%3Aink"));
    let sent: serde_json::Value = serde_json::from_str(writes[0].2.as_deref().expect("a body")).unwrap();
    assert_eq!(sent, document, "the document from the file is the body");
    assert_eq!(json_of(effects_edit(&api, &args, true).unwrap()), answer);

    // `effects show --json > f.json`, edit, `save --from f.json` round-trips.
    let show = FakeApi::new().route("GET", &effect_path(INK), document.clone());
    let shown = effects_show(&show, &EffectShowArgs { effect: INK.into() }, true).unwrap();
    let file = scratch.write("shown.json", &json_of(shown).to_string());
    let api = FakeApi::new().route("PUT", &effect_path(INK), answer.clone());
    effects_edit(&api, &EffectEditArgs { effect: INK.into(), from: file }, false).unwrap();
    let sent: serde_json::Value =
        serde_json::from_str(api.writes()[0].2.as_deref().expect("a body")).unwrap();
    assert_eq!(sent, document, "the show --json answer feeds edit --from");

    let api = FakeApi::new();
    let bad = scratch.write("bad.json", "{not json");
    let error = effects_edit(&api, &EffectEditArgs { effect: INK.into(), from: bad }, false).unwrap_err();
    assert!(error.to_string().contains("is not valid JSON"), "{error}");
    let error = effects_edit(
        &api,
        &EffectEditArgs { effect: INK.into(), from: scratch.path("missing.json") },
        false,
    )
    .unwrap_err();
    assert!(error.to_string().contains("could not read"), "{error}");
    assert!(api.asked().is_empty(), "a bad file sends nothing: {:?}", api.asked());

    let good = scratch.write("good.json", &document.to_string());
    let api = FakeApi::new().refuse("PUT", &effect_path(INK), 422, "missing field `schema`");
    let error = effects_edit(&api, &EffectEditArgs { effect: INK.into(), from: good }, false).unwrap_err();
    assert_eq!(error.to_string(), "the API returned 422: missing field `schema`");
}

// ---------------------------------------------------------------- defaults

#[test]
fn effects_defaults_types_props_against_the_schema_and_patches_the_canonical_id() {
    let answer = serde_json::json!({
        "ok": true,
        "id": "html:ink",
        "props": { "speed": { "type": "number", "value": 7.0 }, "tint": { "type": "color", "value": "#112233" } }
    });
    let api = FakeApi::new()
        .route("GET", &effect_path("Ink"), ink_detail())
        .route("PATCH", &effect_route_for(canvas_proto::api::routes::EFFECT_DEFAULTS, INK), answer.clone());
    let args = EffectDefaultsArgs { effect: "Ink".into(), props: vec!["speed=7".into()] };
    let text = text_of(effects_defaults(&api, &args, false).unwrap());
    assert_eq!(text, "set starting values of html:ink\n");
    let asked = api.asked();
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert_eq!((asked[0].0.as_str(), asked[0].1.as_str()), ("GET", "/api/v1/effects/Ink"));
    assert_eq!(
        (asked[1].0.as_str(), asked[1].1.as_str()),
        ("PATCH", "/api/v1/effects/html%3Aink/defaults"),
        "the name resolves to the canonical id in the path"
    );
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(asked[1].2.as_deref().unwrap()).unwrap(),
        serde_json::json!({ "speed": { "type": "number", "value": 7.0 } })
    );
    assert_eq!(
        json_of(effects_defaults(&api, &args, true).unwrap()),
        answer,
        "--json keeps the API answer"
    );

    let api = FakeApi::new().route("GET", &effect_path(INK), ink_detail());
    let error = effects_defaults(
        &api,
        &EffectDefaultsArgs { effect: INK.into(), props: vec!["nope=1".into()] },
        false,
    )
    .unwrap_err();
    assert_eq!(error.to_string(), "nope is not a property of this effect");
    let error = effects_defaults(
        &api,
        &EffectDefaultsArgs { effect: INK.into(), props: vec!["speed=11".into()] },
        false,
    )
    .unwrap_err();
    assert!(error.to_string().contains("--prop speed: 11 is outside 0..=10"), "{error}");
    assert!(api.writes().is_empty(), "a refused prop sends no PATCH: {:?}", api.asked());

    let api = FakeApi::new()
        .route("GET", &effect_path("pattern:Intake"), ink_detail())
        .refuse(
            "PATCH",
            &effect_route_for(canvas_proto::api::routes::EFFECT_DEFAULTS, INK),
            422,
            "html:ink is a pattern; a pattern has no settings, so it has no starting values",
        );
    let error = effects_defaults(
        &api,
        &EffectDefaultsArgs { effect: "pattern:Intake".into(), props: vec!["speed=1".into()] },
        false,
    )
    .unwrap_err();
    assert!(error.to_string().contains("is a pattern; a pattern has no settings"), "{error}");
}

// ---------------------------------------------------------------- favorite

#[test]
fn effects_favorite_sends_on_and_off() {
    for (state, favorite, text_expected) in [
        (Switch::On, true, "marked html:ink as a favorite\n"),
        (Switch::Off, false, "removed html:ink from favorites\n"),
    ] {
        let answer = serde_json::json!({ "ok": true, "id": "html:ink", "favorite": favorite });
        let api = FakeApi::new().route(
            "PUT",
            &effect_route_for(canvas_proto::api::routes::EFFECT_FAVORITE, INK),
            answer.clone(),
        );
        let args = EffectFavoriteArgs { effect: INK.into(), state };
        assert_eq!(text_of(effects_favorite(&api, &args, false).unwrap()), text_expected);
        let writes = api.writes();
        assert_eq!(writes.len(), 1);
        assert_eq!(
            (writes[0].0.as_str(), writes[0].1.as_str()),
            ("PUT", "/api/v1/effects/html%3Aink/favorite")
        );
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(writes[0].2.as_deref().unwrap()).unwrap(),
            serde_json::json!({ "favorite": favorite })
        );
        assert_eq!(json_of(effects_favorite(&api, &args, true).unwrap()), answer);
    }
    let api = FakeApi::new().refuse(
        "PUT",
        &effect_route_for(canvas_proto::api::routes::EFFECT_FAVORITE, "nope"),
        404,
        "no effect with the id or name nope",
    );
    let error = effects_favorite(
        &api,
        &EffectFavoriteArgs { effect: "nope".into(), state: Switch::On },
        false,
    )
    .unwrap_err();
    assert_eq!(error.to_string(), "the API returned 404: no effect with the id or name nope");
}

// ---------------------------------------------------------------- thumbnail

#[test]
fn effects_thumbnail_writes_a_gif_or_contact_sheet_png_and_refuses_bad_files() {
    let scratch = Scratch::new("thumb");
    let route = effect_route_for(canvas_proto::api::routes::EFFECT_THUMBNAIL, INK);
    let body = tile_body(2, 2, 2);

    let gif = scratch.path("tile.gif");
    let api = FakeApi::new().bytes(&route, body.clone());
    let args = EffectThumbnailArgs { effect: INK.into(), out: gif.clone() };
    let text = text_of(effects_thumbnail(&api, &args, false).unwrap());
    assert_eq!(text, format!("wrote 2 frames of html:ink to {gif} (GIF)\n"));
    let bytes = std::fs::read(&gif).expect("the GIF was written");
    assert!(bytes.starts_with(b"GIF8"), "a GIF: {:?}", &bytes[..4.min(bytes.len())]);
    assert_eq!(api.asked(), vec![("GET".into(), route.clone(), None)]);
    let gif_json = scratch.path("tile-json.gif");
    let args_json = EffectThumbnailArgs { effect: INK.into(), out: gif_json.clone() };
    let document = json_of(effects_thumbnail(&api, &args_json, true).unwrap());
    assert_eq!(document["effect"], "html:ink");
    assert_eq!(document["out"], gif_json.as_str());
    assert_eq!(document["format"], "gif");
    assert_eq!(document["width"], 2);
    assert_eq!(document["height"], 2);
    assert_eq!(document["frames"], 2);
    assert_eq!(document["bytes"], body.len());

    let png = scratch.path("tile.png");
    let api = FakeApi::new().bytes(&route, body.clone());
    let args = EffectThumbnailArgs { effect: INK.into(), out: png.clone() };
    let text = text_of(effects_thumbnail(&api, &args, false).unwrap());
    assert_eq!(text, format!("wrote 2 frames of html:ink to {png} (contact sheet PNG)\n"));
    let bytes = std::fs::read(&png).expect("the PNG was written");
    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"), "a PNG");

    // An ending other than .png or .gif is refused before a request is made.
    let api = FakeApi::new();
    let jpg = scratch.path("tile.jpg");
    let error = effects_thumbnail(
        &api,
        &EffectThumbnailArgs { effect: INK.into(), out: jpg.clone() },
        false,
    )
    .unwrap_err();
    assert_eq!(error.to_string(), format!("{jpg} must end in .png or .gif"));
    assert!(api.asked().is_empty(), "no request for a bad ending: {:?}", api.asked());

    // An existing file is never written over: refused before a request too.
    let existing = scratch.path("there.gif");
    std::fs::write(&existing, b"keep me").unwrap();
    let error = effects_thumbnail(
        &api,
        &EffectThumbnailArgs { effect: INK.into(), out: existing.clone() },
        false,
    )
    .unwrap_err();
    assert_eq!(error.to_string(), format!("{existing} already exists; pick another file name"));
    assert_eq!(std::fs::read(&existing).unwrap(), b"keep me");
    assert!(api.asked().is_empty());

    // A malformed body is refused and leaves no file behind.
    let bad = scratch.path("bad.gif");
    let api = FakeApi::new().bytes(&route, vec![0, 0, 0]);
    let error = effects_thumbnail(
        &api,
        &EffectThumbnailArgs { effect: INK.into(), out: bad.clone() },
        false,
    )
    .unwrap_err();
    assert!(error.to_string().contains("not in the tile format"), "{error}");
    assert!(!std::path::Path::new(&bad).exists(), "no file is left behind");

    // The API's refusal reaches the person whole.
    let refused = scratch.path("refused.gif");
    let api = FakeApi::new().bytes_refuse(&route, 503, "the thumbnail render was given up");
    let error = effects_thumbnail(
        &api,
        &EffectThumbnailArgs { effect: INK.into(), out: refused.clone() },
        false,
    )
    .unwrap_err();
    assert_eq!(error.to_string(), "the API returned 503: the thumbnail render was given up");
    assert!(!std::path::Path::new(&refused).exists());
}

// ---------------------------------------------------------------- preview

fn preview_answer(body: &[u8]) -> serde_json::Value {
    serde_json::json!({
        "schema": {
            "id": "draft:abc",
            "name": "Tiny",
            "properties": [
                { "key": "speed", "label": "Speed",
                  "kind": { "type": "number", "min": 0.0, "max": 10.0, "step": 1.0, "default": 5.0 } }
            ],
            "presets": []
        },
        "source_hash": "abc",
        "errors": [],
        "warnings": ["the picture does not move"],
        "thumbnail": base64_tile(body),
    })
}

#[test]
fn effects_preview_posts_the_html_and_typed_props_then_writes_the_loop() {
    let scratch = Scratch::new("preview");
    let file = scratch.write("tiny.html", TINY);
    let body = tile_body(2, 2, 2);
    let answer = preview_answer(&body);

    let api = FakeApi::new().route("POST", canvas_proto::api::routes::EFFECT_PREVIEW, answer.clone());
    let args = EffectPreviewArgs { file: file.clone(), props: vec!["speed=7".into()], out: None };
    let text = text_of(effects_preview(&api, &args, false).unwrap());
    assert_eq!(
        text,
        "id          draft:abc\nname        Tiny\nhash        abc\nwarning     the picture does not move\n"
    );
    let writes = api.writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(
        (writes[0].0.as_str(), writes[0].1.as_str()),
        ("POST", "/api/v1/effects/preview")
    );
    let sent: serde_json::Value = serde_json::from_str(writes[0].2.as_deref().unwrap()).unwrap();
    assert_eq!(sent["html"], TINY);
    assert_eq!(sent["props"], serde_json::json!({ "speed": { "type": "number", "value": 7.0 } }));
    assert_eq!(json_of(effects_preview(&api, &args, true).unwrap()), answer);

    // --out writes a contact sheet PNG or a GIF, and --json still prints the API answer.
    let png = scratch.path("preview.png");
    let api = FakeApi::new().route("POST", canvas_proto::api::routes::EFFECT_PREVIEW, answer.clone());
    let args = EffectPreviewArgs { file: file.clone(), props: vec![], out: Some(png.clone()) };
    let text = text_of(effects_preview(&api, &args, false).unwrap());
    assert_eq!(
        text,
        format!("id          draft:abc\nname        Tiny\nhash        abc\nthumbnail   2x2, 2 frames\nout         {png}\nwarning     the picture does not move\n")
    );
    assert!(std::fs::read(&png).expect("the PNG was written").starts_with(b"\x89PNG\r\n\x1a\n"));
    let sent: serde_json::Value =
        serde_json::from_str(api.writes()[0].2.as_deref().unwrap()).unwrap();
    assert_eq!(sent["props"], serde_json::json!({}), "no --prop sends an empty props map");
    let png_json = scratch.path("preview-json.png");
    let args_json = EffectPreviewArgs { file: file.clone(), props: vec![], out: Some(png_json) };
    assert_eq!(json_of(effects_preview(&api, &args_json, true).unwrap()), answer);

    let gif = scratch.path("preview.gif");
    let api = FakeApi::new().route("POST", canvas_proto::api::routes::EFFECT_PREVIEW, answer.clone());
    let args = EffectPreviewArgs { file: file.clone(), props: vec![], out: Some(gif.clone()) };
    let text = text_of(effects_preview(&api, &args, false).unwrap());
    assert!(text.contains("out         "), "{text}");
    assert!(std::fs::read(&gif).expect("the GIF was written").starts_with(b"GIF8"));

    // Runtime errors are printed with their position; a refusal passes through whole.
    let with_error = serde_json::json!({
        "schema": { "id": "draft:bad", "name": "Bad", "properties": [], "presets": [] },
        "source_hash": "bad",
        "errors": [{ "message": "boom", "line": 3, "column": 4 }],
        "warnings": [],
        "thumbnail": base64_tile(&body),
    });
    let api = FakeApi::new().route("POST", canvas_proto::api::routes::EFFECT_PREVIEW, with_error);
    let text = text_of(effects_preview(&api, &args_no_out(&file), false).unwrap());
    assert!(text.contains("error       3:4 boom"), "{text}");

    // A bad ending or an existing file is refused before a request or a file read.
    let api = FakeApi::new();
    let error = effects_preview(
        &api,
        &EffectPreviewArgs { file: scratch.path("missing.html"), props: vec![], out: Some(scratch.path("x.bmp")) },
        false,
    )
    .unwrap_err();
    assert!(error.to_string().ends_with("must end in .png or .gif"), "{error}");
    assert!(api.asked().is_empty());
    let there = scratch.path("there.gif");
    std::fs::write(&there, b"keep").unwrap();
    let error = effects_preview(
        &api,
        &EffectPreviewArgs { file: file.clone(), props: vec![], out: Some(there.clone()) },
        false,
    )
    .unwrap_err();
    assert_eq!(error.to_string(), format!("{there} already exists; pick another file name"));
    assert!(api.asked().is_empty());

    // A bad property is refused before the POST; a missing file too.
    let api = FakeApi::new();
    let error = effects_preview(
        &api,
        &EffectPreviewArgs { file: file.clone(), props: vec!["nope=1".into()], out: None },
        false,
    )
    .unwrap_err();
    assert_eq!(error.to_string(), "nope is not a property of this effect");
    let error = effects_preview(
        &api,
        &EffectPreviewArgs { file: file.clone(), props: vec!["speed=11".into()], out: None },
        false,
    )
    .unwrap_err();
    assert!(error.to_string().contains("--prop speed: 11 is outside 0..=10"), "{error}");
    assert!(api.asked().is_empty(), "no request for a bad prop: {:?}", api.asked());
    let error = effects_preview(&api, &args_no_out(&scratch.path("missing.html")), false).unwrap_err();
    assert!(error.to_string().contains("could not read"), "{error}");
    assert!(api.asked().is_empty());

    // A file that does not parse goes to the daemon with no props, so its refusal is the daemon's.
    let broken = scratch.write("broken.html", "<head><title>Empty</title></head><body></body>");
    let api = FakeApi::new().refuse(
        "POST",
        canvas_proto::api::routes::EFFECT_PREVIEW,
        422,
        "the file has no script",
    );
    let error = effects_preview(&api, &args_no_out(&broken), false).unwrap_err();
    assert_eq!(error.to_string(), "the API returned 422: the file has no script");
}

fn args_no_out(file: &str) -> EffectPreviewArgs {
    EffectPreviewArgs { file: file.to_string(), props: vec![], out: None }
}

// ---------------------------------------------------------------- preset replace

#[test]
fn preset_replace_refuses_bad_runs_missing_presets_and_presets_the_run_did_not_save() {
    let home = TempHome::new("replace-refuse");
    let detail = ink_detail();
    for bad in ["../x", "", "con"] {
        let api = FakeApi::new();
        let args = PresetReplaceArgs {
            effect: INK.into(),
            name: "Night".into(),
            rename_to: None,
            props: vec![],
            run: bad.into(),
            dry_run: false,
        };
        let error = preset_replace(&api, &args, false).unwrap_err();
        assert!(error.to_string().contains("is not a run id"), "{bad:?}: {error}");
        assert!(api.asked().is_empty(), "a bad run id sends nothing: {:?}", api.asked());
    }
    // A missing record refuses before any request.
    let api = FakeApi::new();
    let args = PresetReplaceArgs {
        effect: INK.into(),
        name: "Night".into(),
        rename_to: None,
        props: vec![],
        run: "agent-1".into(),
        dry_run: false,
    };
    let error = preset_replace(&api, &args, false).unwrap_err();
    assert_eq!(error.to_string(), "no record of run agent-1; nothing changed");
    assert!(api.asked().is_empty());

    home.write("agent-runs/agent-1.json", &record_with_preset_night());
    let api = FakeApi::new().route("GET", &effect_path(INK), detail.clone());
    let mut args = preset_replace_args(None, &[], false);
    args.name = "Nope".into();
    let error = preset_replace(&api, &args, false).unwrap_err();
    assert_eq!(error.to_string(), "html:ink has no preset of yours named \"Nope\"; nothing changed");
    assert!(api.writes().is_empty());

    home.write(
        "agent-runs/agent-1.json",
        &serde_json::json!({
            "run": "agent-1",
            "prior_active": "gaming",
            "before": { "active": "gaming", "scenes": [], "group_states": [] },
            "scenes": [],
            "presets": [{ "effect": "html:other", "name": "Night" }],
        })
        .to_string(),
    );
    let api = FakeApi::new().route("GET", &effect_path(INK), detail.clone());
    let error = preset_replace(&api, &preset_replace_args(Some("Dusk"), &["speed=3"], false), false).unwrap_err();
    assert_eq!(
        error.to_string(),
        "the preset \"Night\" of html:ink was not made by run agent-1; nothing changed"
    );
    assert!(api.writes().is_empty());
    assert!(
        !run_folder(&home, "presets").exists(),
        "nothing was copied for a preset the run did not save"
    );

    // A bad property is refused after the detail read and before any copy or PUT.
    home.write("agent-runs/agent-1.json", &record_with_preset_night());
    let api = FakeApi::new().route("GET", &effect_path(INK), detail);
    let error = preset_replace(&api, &preset_replace_args(None, &["speed=99"], false), false).unwrap_err();
    assert!(error.to_string().contains("--prop speed: 99 is outside 0..=10"), "{error}");
    assert!(api.writes().is_empty());
    assert!(!run_folder(&home, "presets").exists());
}

#[test]
fn preset_replace_dry_run_checks_and_writes_nothing() {
    let home = TempHome::new("replace-dry");
    home.write("agent-runs/agent-1.json", &record_with_preset_night());
    let before = home.files();
    let api = FakeApi::new().route("GET", &effect_path(INK), ink_detail());
    let args = preset_replace_args(Some("Dusk"), &["speed=3"], true);
    let text = text_of(preset_replace(&api, &args, false).unwrap());
    assert_eq!(text, "would replace preset \"Night\" of html:ink as \"Dusk\"\n");
    let document = json_of(preset_replace(&api, &args, true).unwrap());
    assert_eq!(document["saved"], false);
    assert_eq!(document["run"], "agent-1");
    assert_eq!(document["effect"], "html:ink");
    assert_eq!(document["preset"], "Night");
    assert_eq!(document["renamed_to"], "Dusk");
    assert_eq!(document["user_presets"], serde_json::Value::Null);
    assert!(api.writes().is_empty(), "a dry run sends no PUT: {:?}", api.asked());
    assert_eq!(api.asked().len(), 2, "the read of the preset is the only traffic: {:?}", api.asked());
    assert_eq!(home.files(), before, "a dry run writes no record and takes no copy");
}

#[test]
fn preset_replace_copies_the_old_preset_first_then_puts_with_expected_and_updates_the_record() {
    let home = TempHome::new("replace-ok");
    home.write("agent-runs/agent-1.json", &record_with_preset_night());
    let seen_record = std::sync::Arc::new(std::sync::Mutex::new((String::new(), Vec::new())));
    let captured = std::sync::Arc::clone(&seen_record);
    let home_path = home.path().to_path_buf();
    let answer = serde_json::json!({
        "user_presets": [{ "name": "Dusk", "props": { "speed": { "type": "number", "value": 3.0 } } }]
    });
    let api = FakeApi::new()
        .route("GET", &effect_path(INK), ink_detail())
        .route(
            "PUT",
            &preset_route(INK, "Night"),
            answer.clone(),
        )
        .on_write(move || {
            let folder = home_path.join("agent-runs").join("agent-1").join("presets");
            let record = std::fs::read_to_string(home_path.join("agent-runs").join("agent-1.json")).unwrap_or_default();
            *captured.lock().unwrap() = (record, file_names_in(&folder));
        });
    let args = preset_replace_args(Some("Dusk"), &["speed=3"], false);
    let text = text_of(preset_replace(&api, &args, false).unwrap());
    assert_eq!(text, "replaced preset \"Night\" of html:ink as \"Dusk\"\n");

    let writes = api.writes();
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert_eq!(
        (writes[0].0.as_str(), writes[0].1.as_str()),
        ("PUT", "/api/v1/effects/html%3Aink/presets/Night")
    );
    let body: serde_json::Value = serde_json::from_str(writes[0].2.as_deref().unwrap()).unwrap();
    assert_eq!(
        body,
        serde_json::json!({
            "rename_to": "Dusk",
            "props": { "speed": { "type": "number", "value": 3.0 } },
            "expected": { "speed": { "type": "number", "value": 7.0 } },
        }),
        "expected is the values the preset was read with"
    );

    let (record_text, files) = seen_record.lock().unwrap().clone();
    assert_eq!(files.len(), 1, "the copy was on disk when the PUT went out: {files:?}");
    let record_during: serde_json::Value = serde_json::from_str(&record_text).unwrap();
    assert_eq!(
        record_during["pending"],
        serde_json::json!([{ "op": "preset-replace", "scene": "html:ink/Night" }])
    );
    let copy: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            home.path().join("agent-runs").join("agent-1").join("presets").join(&files[0]),
        )
        .expect("the copy is there"),
    )
    .unwrap();
    assert_eq!(copy["effect"], "html:ink");
    assert_eq!(copy["preset"], ink_detail()["user_presets"][0], "the whole old preset");

    let record: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(record_at(&home)).unwrap()).unwrap();
    assert_eq!(record["presets"], serde_json::json!([{ "effect": "html:ink", "name": "Dusk", "fingerprint": "40054b6c4b2d9d09b1fed9cf78bff11f3bc6e3e26945ceb84c9b5bc8cb91a12d" }]));
    assert!(record.get("pending").is_none(), "the pending entry is gone: {record}");

    // The same replace with --json: one document with the run, the names and the new preset list.
    home.write("agent-runs/agent-1.json", &record_with_preset_night());
    let api = FakeApi::new()
        .route("GET", &effect_path(INK), ink_detail())
        .route("PUT", &preset_route(INK, "Night"), answer.clone());
    let document = json_of(preset_replace(&api, &args, true).unwrap());
    assert_eq!(document["saved"], true);
    assert_eq!(document["run"], "agent-1");
    assert_eq!(document["effect"], "html:ink");
    assert_eq!(document["preset"], "Night");
    assert_eq!(document["renamed_to"], "Dusk");
    assert_eq!(document["user_presets"], answer["user_presets"]);
}

#[test]
fn preset_replace_keeps_the_name_without_rename_and_passes_a_conflict_through() {
    let home = TempHome::new("replace-conflict");
    home.write("agent-runs/agent-1.json", &record_with_preset_night());
    let detail = ink_detail();
    let answer = serde_json::json!({
        "user_presets": [{ "name": "Night", "props": { "speed": { "type": "number", "value": 3.0 } } }]
    });
    let api = FakeApi::new()
        .route("GET", &effect_path(INK), detail.clone())
        .route("PUT", &preset_route(INK, "Night"), answer);
    let text = text_of(preset_replace(&api, &preset_replace_args(None, &["speed=3"], false), false).unwrap());
    assert_eq!(text, "replaced preset \"Night\" of html:ink\n");
    let body: serde_json::Value =
        serde_json::from_str(api.writes()[0].2.as_deref().unwrap()).unwrap();
    assert_eq!(body["rename_to"], serde_json::Value::Null);
    let record: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(record_at(&home)).unwrap()).unwrap();
    assert_eq!(record["presets"], serde_json::json!([{ "effect": "html:ink", "name": "Night", "fingerprint": "40054b6c4b2d9d09b1fed9cf78bff11f3bc6e3e26945ceb84c9b5bc8cb91a12d" }]));

    // The daemon's 409 reaches the person as a conflict, and the pending entry is cleared.
    home.write("agent-runs/agent-1.json", &record_with_preset_night());
    let api = FakeApi::new()
        .route("GET", &effect_path(INK), detail.clone())
        .refuse("PUT", &preset_route(INK, "Night"), 409, "Night was changed in another window");
    let error = preset_replace(&api, &preset_replace_args(Some("Dusk"), &["speed=3"], false), false).unwrap_err();
    assert_eq!(error.to_string(), "the API returned 409: Night was changed in another window");
    assert_eq!(error.exit_code(), 1);
    let record: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(record_at(&home)).unwrap()).unwrap();
    assert!(record.get("pending").is_none(), "a refusal leaves no pending entry: {record}");
    assert_eq!(record["presets"], serde_json::json!([{ "effect": "html:ink", "name": "Night" }]));

    // A rename that clashes is the same 409, with the daemon's own sentence.
    let api = FakeApi::new()
        .route("GET", &effect_path(INK), detail)
        .refuse("PUT", &preset_route(INK, "Night"), 409, "Dusk is already a preset of this effect");
    let error = preset_replace(&api, &preset_replace_args(Some("Dusk"), &["speed=3"], false), false).unwrap_err();
    assert_eq!(error.to_string(), "the API returned 409: Dusk is already a preset of this effect");

    // A copy that cannot be written sends nothing and leaves the record as it was.
    home.write("agent-runs/agent-1.json", &record_with_preset_night());
    let _ = std::fs::remove_dir_all(home.path().join("agent-runs").join("agent-1").join("presets"));
    home.write("agent-runs/agent-1/presets", "in the way");
    let record_before = std::fs::read_to_string(record_at(&home)).unwrap();
    let api = FakeApi::new().route("GET", &effect_path(INK), ink_detail());
    let error = preset_replace(&api, &preset_replace_args(None, &["speed=3"], false), false).unwrap_err();
    assert!(error.to_string().contains("could not save the preset"), "{error}");
    assert!(api.writes().is_empty(), "no PUT after a failed copy: {:?}", api.asked());
    assert_eq!(std::fs::read_to_string(record_at(&home)).unwrap(), record_before);
}

// ---------------------------------------------------------------- draft

fn draft_status(active: bool, id: Option<&str>, remaining: u64, lease: u64, note: Option<&str>) -> serde_json::Value {
    let mut status = serde_json::json!({
        "active": active,
        "props": if active { serde_json::json!({ "speed": { "type": "number", "value": 7.0 } }) } else { serde_json::json!({}) },
        "lease_remaining_ms": remaining,
        "heartbeat_ms": 5000,
        "lease_ms": lease,
    });
    if let Some(id) = id {
        status["id"] = serde_json::json!(id);
    }
    if let Some(note) = note {
        status["note"] = serde_json::json!(note);
    }
    status
}

#[test]
fn draft_show_prints_the_draft_on_the_lights_or_says_none() {
    let api = FakeApi::new().route(
        "GET",
        canvas_proto::api::routes::EFFECT_DRAFT,
        draft_status(false, None, 0, 15000, None),
    );
    let text = text_of(draft_show(&api, false).unwrap());
    assert_eq!(text, "no draft on the lights\n");
    assert_eq!(
        api.asked(),
        vec![("GET".into(), canvas_proto::api::routes::EFFECT_DRAFT.into(), None)]
    );
    let json = json_of(draft_show(&api, true).unwrap());
    assert_eq!(json, draft_status(false, None, 0, 15000, None));

    let api = FakeApi::new().route(
        "GET",
        canvas_proto::api::routes::EFFECT_DRAFT,
        draft_status(false, None, 0, 15000, Some("the lights are black")),
    );
    let text = text_of(draft_show(&api, false).unwrap());
    assert_eq!(text, "no draft on the lights: the lights are black\n");

    let active = draft_status(true, Some("draft:abc"), 14500, 15000, None);
    let api = FakeApi::new().route("GET", canvas_proto::api::routes::EFFECT_DRAFT, active.clone());
    let text = text_of(draft_show(&api, false).unwrap());
    assert_eq!(text, "id          draft:abc\nlease       14.5 s left of 15 s\nprops       speed=7\n");
    assert_eq!(json_of(draft_show(&api, true).unwrap()), active);

    let api = FakeApi::new().refuse("GET", canvas_proto::api::routes::EFFECT_DRAFT, 503, "busy");
    let error = draft_show(&api, false).unwrap_err();
    assert_eq!(error.to_string(), "the API returned 503: busy");
}

#[test]
fn draft_set_puts_html_with_typed_props_and_says_how_long_and_how_to_end_it() {
    let scratch = Scratch::new("draft-html");
    let file = scratch.write("tiny.html", TINY);
    let answer = draft_status(true, Some("draft:abc"), 15000, 15000, None);
    let api = FakeApi::new().route("PUT", canvas_proto::api::routes::EFFECT_DRAFT, answer.clone());
    let args = DraftSetArgs {
        html: Some(file.clone()),
        stack: None,
        pattern: None,
        props: vec!["speed=7".into()],
    };
    let text = text_of(draft_set(&api, &args, false).unwrap());
    assert_eq!(
        text,
        "draft draft:abc on the lights for up to 15 s; canvas-rgb effects draft clear ends it\n"
    );
    let writes = api.writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(
        (writes[0].0.as_str(), writes[0].1.as_str()),
        ("PUT", "/api/v1/effects/draft")
    );
    let body: serde_json::Value = serde_json::from_str(writes[0].2.as_deref().unwrap()).unwrap();
    assert_eq!(
        body,
        serde_json::json!({
            "html": TINY,
            "props": { "speed": { "type": "number", "value": 7.0 } },
        }),
        "an HTML draft carries no stack, pattern, epoch or seq"
    );
    assert_eq!(json_of(draft_set(&api, &args, true).unwrap()), answer);

    // No --prop sends an empty props map.
    let api = FakeApi::new().route("PUT", canvas_proto::api::routes::EFFECT_DRAFT, answer);
    let args = DraftSetArgs { html: Some(file.clone()), stack: None, pattern: None, props: vec![] };
    draft_set(&api, &args, false).unwrap();
    let body: serde_json::Value = serde_json::from_str(api.writes()[0].2.as_deref().unwrap()).unwrap();
    assert_eq!(body["props"], serde_json::json!({}));

    // A superseded PUT (applied: false, still a 200) is an error: nothing changed.
    let superseded = serde_json::json!({
        "active": true, "id": "draft:other", "props": {}, "lease_remaining_ms": 15000,
        "heartbeat_ms": 5000, "lease_ms": 15000, "applied": false,
    });
    let api = FakeApi::new().route("PUT", canvas_proto::api::routes::EFFECT_DRAFT, superseded);
    let error = draft_set(&api, &args, false).unwrap_err();
    assert_eq!(error.to_string(), "the daemon did not apply the draft: another draft holds the lights; nothing changed");
    assert_eq!(error.exit_code(), 1);

    // A bad prop is refused before any request.
    let api = FakeApi::new();
    let bad = DraftSetArgs { html: Some(file), stack: None, pattern: None, props: vec!["nope=1".into()] };
    let error = draft_set(&api, &bad, false).unwrap_err();
    assert_eq!(error.to_string(), "nope is not a property of this effect");
    assert!(api.asked().is_empty());

    // One of the three sources, never none or more than one.
    let api = FakeApi::new();
    let none = DraftSetArgs { html: None, stack: None, pattern: None, props: vec![] };
    let error = draft_set(&api, &none, false).unwrap_err();
    assert_eq!(error.to_string(), "give one of --html, --stack or --pattern");
    let many = DraftSetArgs {
        html: Some(scratch.write("a.html", TINY)),
        stack: Some(scratch.write("s.json", "{}")),
        pattern: None,
        props: vec![],
    };
    let error = draft_set(&api, &many, false).unwrap_err();
    assert_eq!(error.to_string(), "give one of --html, --stack or --pattern, not more than one");
    assert!(api.asked().is_empty());

    // The daemon's refusal (a file that does not parse) passes through whole.
    let broken = scratch.write("broken.html", "<head><title>Empty</title></head><body></body>");
    let api = FakeApi::new().refuse(
        "PUT",
        canvas_proto::api::routes::EFFECT_DRAFT,
        422,
        "the file has no script",
    );
    let args = DraftSetArgs { html: Some(broken), stack: None, pattern: None, props: vec![] };
    let error = draft_set(&api, &args, false).unwrap_err();
    assert_eq!(error.to_string(), "the API returned 422: the file has no script");
}

#[test]
fn draft_set_parses_a_stack_or_pattern_with_a_generated_epoch_and_seq() {
    let scratch = Scratch::new("draft-stack-pattern");
    let answer = draft_status(true, Some("stack:Draft"), 15000, 15000, None);
    let stack_file = scratch.write(
        "stack.json",
        &serde_json::json!({
            "id": "stack:Draft",
            "layers": [{ "id": "l1", "name": "Ink", "effect": "html:ink" }],
        })
        .to_string(),
    );
    let api = FakeApi::new()
        .route("GET", &effect_path(INK), ink_detail())
        .route("PUT", canvas_proto::api::routes::EFFECT_DRAFT, answer.clone());
    let args = DraftSetArgs {
        html: None,
        stack: Some(stack_file.clone()),
        pattern: None,
        props: vec!["l1.speed=3".into()],
    };
    draft_set(&api, &args, false).expect("the stack draft is sent");
    let asked = api.asked();
    assert_eq!(asked.len(), 2, "the layer's schema is read, then the draft is put: {asked:?}");
    assert_eq!(asked[0].0, "GET");
    assert_eq!(asked[0].1, effect_path(INK));
    assert_eq!(asked[1].0, "PUT");
    let body: serde_json::Value = serde_json::from_str(asked[1].2.as_deref().unwrap()).unwrap();
    assert_eq!(body["html"], "");
    assert_eq!(body["stack"]["id"], "stack:Draft");
    assert_eq!(body["stack"]["layers"][0]["effect"], "html:ink");
    let epoch = body["epoch"].as_str().expect("an epoch");
    assert_eq!(epoch.len(), 16, "16 hex characters: {epoch}");
    assert!(epoch.bytes().all(|b| b.is_ascii_hexdigit()), "{epoch}");
    assert_eq!(body["seq"], 1);
    assert_eq!(body["props"]["l1.speed"], serde_json::json!({ "type": "number", "value": 3.0 }));
    assert!(body.get("pattern").is_none());

    // A stack with no props needs no schema read.
    let api = FakeApi::new().route("PUT", canvas_proto::api::routes::EFFECT_DRAFT, answer.clone());
    let args = DraftSetArgs { html: None, stack: Some(stack_file), pattern: None, props: vec![] };
    draft_set(&api, &args, false).unwrap();
    assert_eq!(api.asked().len(), 1, "only the PUT: {:?}", api.asked());
    let body: serde_json::Value = serde_json::from_str(api.writes()[0].2.as_deref().unwrap()).unwrap();
    assert_eq!(body["props"], serde_json::json!({}));
    assert_eq!(body["seq"], 1);
    assert_ne!(body["epoch"].as_str(), Some(epoch), "each invocation gets its own epoch");

    // A stack that does not parse is refused before any request.
    let api = FakeApi::new();
    let bad = DraftSetArgs {
        html: None,
        stack: Some(scratch.write("bad-stack.json", "{\"id\": 3}")),
        pattern: None,
        props: vec![],
    };
    let error = draft_set(&api, &bad, false).unwrap_err();
    assert!(error.to_string().contains("is not a stack"), "{error}");
    assert!(api.asked().is_empty());

    // A stack's layer key that names no layer is refused before any PUT.
    let api = FakeApi::new();
    let args = DraftSetArgs {
        html: None,
        stack: Some(scratch.write(
            "stack.json",
            &serde_json::json!({ "id": "stack:Draft", "layers": [{ "id": "l1", "effect": "html:ink" }] }).to_string(),
        )),
        pattern: None,
        props: vec!["l9.speed=3".into()],
    };
    let error = draft_set(&api, &args, false).unwrap_err();
    assert!(error.to_string().contains("this stack has no layer l9"), "{error}");
    assert!(api.writes().is_empty());

    // A pattern draft carries a pattern, an epoch and seq 1, and no props.
    let pattern_file = scratch.write(
        "pattern.json",
        &serde_json::json!({
            "id": "pattern:Dusk",
            "built_on": { "led_count": 1, "arrangement": "strip" },
            "frames": [{ "colors": ["#ff0000"] }],
        })
        .to_string(),
    );
    let api = FakeApi::new().route("PUT", canvas_proto::api::routes::EFFECT_DRAFT, answer);
    let args = DraftSetArgs { html: None, stack: None, pattern: Some(pattern_file.clone()), props: vec![] };
    draft_set(&api, &args, false).expect("the pattern draft is sent");
    let body: serde_json::Value = serde_json::from_str(api.writes()[0].2.as_deref().unwrap()).unwrap();
    assert_eq!(body["html"], "");
    assert_eq!(body["pattern"]["id"], "pattern:Dusk");
    let epoch = body["epoch"].as_str().expect("an epoch");
    assert_eq!(epoch.len(), 16);
    assert!(epoch.bytes().all(|b| b.is_ascii_hexdigit()));
    assert_eq!(body["seq"], 1);
    assert_eq!(body["props"], serde_json::json!({}));
    assert!(body.get("stack").is_none());

    // --prop with --pattern is refused before any request: a pattern has no properties.
    let api = FakeApi::new();
    let args = DraftSetArgs {
        html: None,
        stack: None,
        pattern: Some(pattern_file),
        props: vec!["speed=7".into()],
    };
    let error = draft_set(&api, &args, false).unwrap_err();
    assert_eq!(error.to_string(), "a pattern has no properties; do not give --prop with --pattern");
    assert!(api.asked().is_empty());
}

#[test]
fn draft_clear_deletes_the_draft_and_prints_any_note() {
    let answer = draft_status(false, None, 0, 15000, None);
    let api = FakeApi::new().route("DELETE", canvas_proto::api::routes::EFFECT_DRAFT, answer.clone());
    let text = text_of(draft_clear(&api, None, false).unwrap());
    assert_eq!(text, "draft cleared\n");
    let asked = api.asked();
    assert_eq!(asked, vec![("DELETE".into(), canvas_proto::api::routes::EFFECT_DRAFT.into(), None)]);
    assert_eq!(json_of(draft_clear(&api, None, true).unwrap()), answer);

    let with_note = draft_status(false, None, 0, 15000, Some("the lights are black"));
    let api = FakeApi::new().route("DELETE", canvas_proto::api::routes::EFFECT_DRAFT, with_note);
    let text = text_of(draft_clear(&api, None, false).unwrap());
    assert_eq!(text, "draft cleared; the lights are black\n");

    let api = FakeApi::new().refuse("DELETE", canvas_proto::api::routes::EFFECT_DRAFT, 503, "busy");
    let error = draft_clear(&api, None, false).unwrap_err();
    assert_eq!(error.to_string(), "the API returned 503: busy");
}

// ---------------------------------------------------------------- failure document and bytes

#[test]
fn a_failed_preset_replace_with_json_answers_the_run_failure_document() {
    let args = preset_replace_args(None, &["speed=3"], false);
    let command = Command::Effects(EffectsCommand::Preset(PresetCommand::Replace(args)));
    let error = CliError::Other("boom".into());
    assert_eq!(
        failure_document(&command, &error),
        Some(serde_json::json!({ "saved": false, "run": "agent-1", "error": "boom" }))
    );
}

#[test]
fn the_default_bytes_method_refuses_and_the_real_client_reads_binary_and_errors() {
    struct CallOnly;
    impl Api for CallOnly {
        fn call(&self, _: &str, _: &str, _: Option<&str>) -> Result<serde_json::Value, CliError> {
            Ok(serde_json::Value::Null)
        }
    }
    let error = CallOnly.bytes("/api/v1/effects/solid/thumbnail").unwrap_err();
    assert_eq!(error.to_string(), "this API client cannot read a binary answer");
    assert_eq!(error.exit_code(), 1);

    use std::io::{Read, Write};
    fn serve_once(status: &'static str, body: Vec<u8>) -> (u16, std::thread::JoinHandle<()>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral port");
        let port = listener.local_addr().expect("the local address").port();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("one connection");
            let mut buf = [0u8; 2048];
            let _ = stream.read(&mut buf);
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        });
        (port, handle)
    }
    fn client_for(port: u16) -> Client {
        Client {
            base: format!("http://127.0.0.1:{port}"),
            token: "0123456789abcdef".to_string(),
            agent: bounded_agent(),
        }
    }
    let (port, handle) = serve_once("200 OK", vec![0x00, 0xff, 0x01, 0x02]);
    let bytes = client_for(port).bytes("/api/v1/effects/html%3Aink/thumbnail").unwrap();
    handle.join().ok();
    assert_eq!(bytes, vec![0x00, 0xff, 0x01, 0x02], "the binary body comes back unchanged");

    let (port, handle) = serve_once(
        "404 Not Found",
        br#"{"error":"not_found","message":"no effect named nope"}"#.to_vec(),
    );
    let error = client_for(port).bytes("/api/v1/effects/nope/thumbnail").unwrap_err();
    handle.join().ok();
    assert_eq!(error.to_string(), "the API returned 404: no effect named nope");
}
