//! The missing-fields commands (#831): scenes rename and `--copy-of`, devices `--rescan`,
//! peripherals `--fresh`, output brightness/warmth, and the draft/preview epoch flags.
//!
//! A route-shaped fake records every request and answers the routes these commands read.

use super::*;
use clap::Parser;

type Reply = Result<serde_json::Value, (u16, serde_json::Value)>;

struct FieldsApi {
    routes: Vec<(String, String, Reply)>,
    asked: std::sync::Mutex<Vec<(String, String, Option<String>)>>,
}

impl FieldsApi {
    fn new() -> Self {
        Self { routes: Vec::new(), asked: std::sync::Mutex::new(Vec::new()) }
    }

    fn route(mut self, method: &str, path: &str, answer: serde_json::Value) -> Self {
        self.routes.push((method.to_string(), path.to_string(), Ok(answer)));
        self
    }

    fn asked(&self) -> Vec<(String, String, Option<String>)> {
        self.asked.lock().unwrap().clone()
    }
}

impl Api for FieldsApi {
    fn call(&self, method: &str, path: &str, body: Option<&str>) -> Result<serde_json::Value, CliError> {
        self.asked.lock().unwrap().push((method.to_string(), path.to_string(), body.map(str::to_string)));
        if method == "GET" && path == canvas_proto::api::routes::STATUS {
            return Ok(serde_json::json!({ "version": env!("CARGO_PKG_VERSION") }));
        }
        if method == "GET" && path == canvas_proto::api::routes::SCENES {
            return Ok(scenes_list());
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
}

fn scenes_list() -> serde_json::Value {
    serde_json::json!({
        "active": "gaming",
        "scenes": [
            { "id": "gaming", "name": "Gaming", "rev": 4, "groups": [
                { "id": "desk", "name": "Desk", "members": ["fake:a#z0"], "brightness": 80,
                  "plays": { "type": "effect", "effect": "html:ink", "props": {} } } ] },
        ],
        "group_states": []
    })
}

fn saved_scene(name: &str) -> serde_json::Value {
    serde_json::json!({ "id": "night", "name": name, "rev": 5, "groups": [] })
}

fn body_of(call: &(String, String, Option<String>)) -> serde_json::Value {
    serde_json::from_str(call.2.as_deref().expect("a body")).expect("the body is JSON")
}

fn text_of(output: Output) -> String {
    match output {
        Output::Text(text) => text,
        other => panic!("the output is text, not {other:?}"),
    }
}

#[test]
fn the_new_commands_parse() {
    let cli = Cli::try_parse_from(["canvas-rgb", "scenes", "rename", "Gaming", "Night", "--dry-run"]).unwrap();
    assert!(matches!(
        cli.command,
        Command::Scenes(ScenesCommand::Rename(RenameArgs { scene, new_name, dry_run: true }))
            if scene == "Gaming" && new_name == "Night"
    ));

    let cli = Cli::try_parse_from(["canvas-rgb", "scenes", "create", "Night", "--copy-of", "Gaming"]).unwrap();
    assert!(matches!(
        cli.command,
        Command::Scenes(ScenesCommand::Create(args)) if args.copy_of.as_deref() == Some("Gaming") && args.from.is_none()
    ));

    let cli = Cli::try_parse_from(["canvas-rgb", "devices", "list", "--rescan"]).unwrap();
    assert!(matches!(cli.command, Command::Devices(DevicesCommand::List { rescan: true })));
    let cli = Cli::try_parse_from(["canvas-rgb", "devices", "list"]).unwrap();
    assert!(matches!(cli.command, Command::Devices(DevicesCommand::List { rescan: false })));

    let cli = Cli::try_parse_from(["canvas-rgb", "peripherals", "show", "mouse-1", "--fresh"]).unwrap();
    assert!(matches!(
        cli.command,
        Command::Peripherals(PeripheralsCommand::Show { id, fresh: true }) if id == "mouse-1"
    ));

    let cli = Cli::try_parse_from(["canvas-rgb", "output", "brightness", "40"]).unwrap();
    assert!(matches!(cli.command, Command::Output(OutputCommand::Brightness { brightness: 40 })));
    assert!(Cli::try_parse_from(["canvas-rgb", "output", "brightness", "101"]).is_err());
    let cli = Cli::try_parse_from(["canvas-rgb", "output", "warmth", "off"]).unwrap();
    assert!(matches!(cli.command, Command::Output(OutputCommand::Warmth { warmth }) if warmth == "off"));

    let cli = Cli::try_parse_from(["canvas-rgb", "effects", "draft", "clear", "--epoch", "0123456789abcdef"]).unwrap();
    assert!(matches!(
        cli.command,
        Command::Effects(EffectsCommand::Draft(DraftCommand::Clear(args)))
            if args.epoch.as_deref() == Some("0123456789abcdef")
    ));

    let cli = Cli::try_parse_from(["canvas-rgb", "stacks", "preview", "stop", "--epoch", "fedcba9876543210"]).unwrap();
    assert!(matches!(
        cli.command,
        Command::Stacks(StacksCommand::Preview(StacksPreviewCommand::Stop(args)))
            if args.epoch.as_deref() == Some("fedcba9876543210")
    ));
}

#[test]
fn rename_sends_the_scene_as_read_with_the_new_name_and_the_rev_it_read() {
    let api = FieldsApi::new().route("PUT", "/api/v1/scenes/gaming", saved_scene("Night"));
    let args = RenameArgs { scene: "Gaming".into(), new_name: "Night".into(), dry_run: false };
    assert_eq!(text_of(scenes_rename(&api, &args, false).unwrap()), "renamed Gaming to Night\n");
    let calls = api.asked();
    assert_eq!(calls.len(), 2, "the list, then the write: {calls:?}");
    assert_eq!((calls[1].0.as_str(), calls[1].1.as_str()), ("PUT", "/api/v1/scenes/gaming"));
    let body = body_of(&calls[1]);
    assert_eq!(body["expected_rev"], 4, "the rev that was read: {body}");
    assert_eq!(body["scene"]["name"], "Night");
    assert_eq!(body["scene"]["id"], "gaming");
    assert_eq!(body["scene"]["groups"][0]["id"], "desk", "the groups come back unchanged: {body}");

    // `--json` prints the API's answer unchanged.
    let api = FieldsApi::new().route("PUT", "/api/v1/scenes/gaming", saved_scene("Night"));
    let Output::Json(answer) = scenes_rename(&api, &args, true).unwrap() else { panic!("JSON") };
    assert_eq!(answer, saved_scene("Night"));
}

#[test]
fn rename_dry_run_sends_dry_run_and_unknown_scenes_are_refused_before_any_write() {
    let api = FieldsApi::new().route("PUT", "/api/v1/scenes/gaming", saved_scene("Night"));
    let args = RenameArgs { scene: "gaming".into(), new_name: "Night".into(), dry_run: true };
    assert_eq!(text_of(scenes_rename(&api, &args, false).unwrap()), "would rename Gaming to Night\n");
    let body = body_of(&api.asked()[2]);
    assert_eq!(body["dry_run"], true);

    let api = FieldsApi::new();
    let args = RenameArgs { scene: "Nope".into(), new_name: "Night".into(), dry_run: false };
    let error = scenes_rename(&api, &args, false).unwrap_err();
    assert!(error.to_string().contains("no scene is named Nope"), "{error}");
    assert!(api.asked().iter().all(|(method, _, _)| method == "GET"), "nothing was written");
}

#[test]
fn create_copy_of_sends_the_copied_scenes_id_and_refuses_both_sources() {
    let api = FieldsApi::new().route("POST", canvas_proto::api::routes::SCENES, saved_scene("Night"));
    let args = CreateArgs {
        copy_of: Some("Gaming".into()),
        name: "Night".into(),
        from: None,
        run: None,
        dry_run: false,
    };
    assert_eq!(text_of(scenes_create(&api, &args, false).unwrap()), "created night: 0 groups\n");
    let calls = api.asked();
    let write = calls.iter().find(|(method, _, _)| method == "POST").expect("one write");
    let body = body_of(write);
    assert_eq!(body["copy_of"], "gaming", "the name resolves to the scene's id: {body}");
    assert_eq!(body["name"], "Night");

    let api = FieldsApi::new();
    let args = CreateArgs {
        copy_of: Some("Gaming".into()),
        name: "Night".into(),
        from: Some("groups.json".into()),
        run: None,
        dry_run: false,
    };
    let error = scenes_create(&api, &args, false).unwrap_err();
    assert_eq!(error.to_string(), "give --from or --copy-of, not both");
    assert!(api.asked().is_empty(), "nothing is sent: {:?}", api.asked());
}

/// A copy of a scene that is not there sends nothing, so the run's record holds no create that
/// might have happened.
#[test]
fn a_copy_of_an_unknown_scene_leaves_no_pending_create() {
    let _home = super::tests::TempHome::new("copy-unknown");
    let api = FieldsApi::new();
    let args = CreateArgs {
        copy_of: Some("Nope".into()),
        name: "Night".into(),
        from: None,
        run: Some("agent-1".into()),
        dry_run: false,
    };
    assert!(scenes_create(&api, &args, false).is_err());
    assert!(api.asked().iter().all(|(method, _, _)| method == "GET"));
    assert!(crate::agent_run::read("agent-1").unwrap().is_none(), "no record was started");
}

/// `--preset` goes to the daemon by name, before or after the properties.
#[test]
fn activate_sends_a_preset_by_name() {
    let run = |line: &[&str]| {
        let key = |key: &str| serde_json::json!({ "key": key, "label": key, "kind": { "type": "number", "min": 0.0, "max": 100.0, "step": 1.0, "default": 1.0 } });
        let properties = [key("speed")];
        let api = FieldsApi::new()
            .route("GET", "/api/v1/effects/rain", serde_json::json!({ "schema": { "properties": properties } }))
            .route("POST", "/api/v1/effects/rain/activate", serde_json::json!({ "ok": true }));
        let cli = Cli::try_parse_from([&["canvas-rgb", "effects", "activate"], line].concat()).unwrap();
        let Command::Effects(EffectsCommand::Activate(args)) = cli.command else { panic!() };
        effects_activate(&api, &args, false).unwrap();
        body_of(&api.asked()[1])
    };
    for line in [
        vec!["--preset", "Storm", "rain", "--speed", "5"],
        vec!["rain", "--preset", "Storm", "--speed", "5"],
        vec!["rain", "--speed", "5", "--preset=Storm"],
    ] {
        let body = run(&line);
        assert_eq!((&body["preset"], &body["props"]["speed"]["value"]), (&"Storm".into(), &5.0.into()), "{line:?}");
    }
    assert!(run(&["rain"]).get("preset").is_none());
}

/// #913 (A-081): `--preset` given twice, in the trailing arguments or once as the named flag and
/// once trailing, is refused naming the flag; nothing is activated.
#[test]
fn activate_refuses_a_preset_given_twice() {
    for line in [
        vec!["rain", "--preset", "Storm", "--preset", "Calm"],
        vec!["rain", "--speed", "5", "--preset=Storm", "--preset", "Calm"],
        vec!["--preset", "Storm", "rain", "--speed", "5", "--preset", "Calm"],
        vec!["--preset", "Storm", "rain", "--preset=Calm"],
    ] {
        let key = |key: &str| serde_json::json!({ "key": key, "label": key, "kind": { "type": "number", "min": 0.0, "max": 100.0, "step": 1.0, "default": 1.0 } });
        let api = FieldsApi::new()
            .route("GET", "/api/v1/effects/rain", serde_json::json!({ "schema": { "properties": [key("speed")] } }))
            .route("POST", "/api/v1/effects/rain/activate", serde_json::json!({ "ok": true }));
        // Clap already refuses `--preset` twice before the trailing list starts; that form is
        // refused there. The forms that reach `effects_activate` are refused by the command.
        let Ok(cli) = Cli::try_parse_from([&["canvas-rgb", "effects", "activate"], line.as_slice()].concat()) else {
            continue;
        };
        let Command::Effects(EffectsCommand::Activate(args)) = cli.command else { panic!() };
        let error = effects_activate(&api, &args, false).unwrap_err();
        assert!(error.to_string().contains("--preset is given twice"), "{line:?}: {error}");
        assert!(
            api.asked().iter().all(|(method, _, _)| method == "GET"),
            "{line:?}: nothing is activated: {:?}",
            api.asked()
        );
    }
}

/// #913 (A-083): `white-balance set` refuses a device neither `devices list`, a saved light, nor
/// a saved white balance knows, before writing. A listed device and an unplugged device that
/// already carries a balance are accepted; neutral gains (which store nothing) and `clear` still go through.
#[test]
fn white_balance_set_refuses_an_unknown_device_before_writing() {
    let balances = serde_json::json!({ "devices": { "old-dev": { "red": 0.5, "green": 1.0, "blue": 1.0 } } });
    let api_for = |id: &str| {
        FieldsApi::new()
            .route("GET", "/api/v1/devices", serde_json::json!({ "devices": [{ "id": "dev1" }] }))
            .route("GET", "/api/v1/lights", serde_json::json!({ "lights": [] }))
            .route("GET", "/api/v1/white-balance", balances.clone())
            .route(
                "PUT",
                &format!("/api/v1/devices/{id}/white-balance"),
                serde_json::json!({ "devices": {} }),
            )
            .route("DELETE", &format!("/api/v1/devices/{id}/white-balance"), serde_json::json!({ "devices": {} }))
    };

    let api = api_for("nope-dev");
    let error = devices_white_balance_set(&api, "nope-dev", 0.5, 0.5, 0.5, false).unwrap_err();
    assert!(error.to_string().contains("nope-dev"), "{error}");
    assert!(
        api.asked().iter().all(|(method, _, _)| method == "GET"),
        "nothing is written for an unknown device: {:?}",
        api.asked()
    );

    // Known from `devices list`, and known-but-unplugged from the saved balances: both write.
    for id in ["dev1", "old-dev"] {
        let api = api_for(id);
        devices_white_balance_set(&api, id, 0.5, 0.5, 0.5, false).unwrap();
        assert!(api.asked().iter().any(|(method, _, _)| method == "PUT"), "{id}: {:?}", api.asked());
    }

    // Neutral gains store nothing and clear a leftover entry: still allowed for an unknown id,
    // and `clear` never checks.
    let api = api_for("nope-dev");
    devices_white_balance_set(&api, "nope-dev", 1.0, 1.0, 1.0, false).unwrap();
    devices_white_balance_clear(&api, "nope-dev", false).unwrap();
}

#[test]
fn devices_list_rescan_asks_with_rescan_1() {
    let answer = serde_json::json!({ "devices": [] });
    let api = FieldsApi::new().route("GET", "/api/v1/devices?rescan=1", answer.clone());
    assert_eq!(text_of(devices_list(&api, true, false).unwrap()), "no devices\n");
    assert_eq!(api.asked()[0].1, "/api/v1/devices?rescan=1");

    let api = FieldsApi::new().route("GET", "/api/v1/devices", answer.clone());
    let Output::Json(got) = devices_list(&api, false, true).unwrap() else { panic!("JSON") };
    assert_eq!(got, answer);
    assert_eq!(api.asked()[0].1, "/api/v1/devices", "a plain list sends no query");
}

#[test]
fn peripherals_show_fresh_reads_now() {
    let api = FieldsApi::new()
        .route("GET", "/api/v1/peripherals/mouse-1?fresh=true", serde_json::json!({ "id": "mouse-1" }));
    let Output::Json(answer) = peripherals_show(&api, "mouse-1", true, true).unwrap() else { panic!("JSON") };
    assert_eq!(answer["id"], "mouse-1");
    assert_eq!(api.asked()[0].1, "/api/v1/peripherals/mouse-1?fresh=true");

    let api = FieldsApi::new().route("GET", "/api/v1/peripherals/mouse-1", serde_json::json!({ "id": "mouse-1" }));
    peripherals_show(&api, "mouse-1", false, true).unwrap();
    assert_eq!(api.asked()[0].1, "/api/v1/peripherals/mouse-1", "no flag, no query");
}

#[test]
fn output_brightness_and_warmth_patch_one_field_each() {
    let state = serde_json::json!({ "power": "running", "brightness": 40, "warmth": 6500 });
    let api = FieldsApi::new().route("PATCH", canvas_proto::api::routes::OUTPUT, state.clone());
    assert_eq!(text_of(output_brightness(&api, 40, false).unwrap()), "brightness is 40\n");
    let body = body_of(&api.asked()[0]);
    assert_eq!(body["brightness"], 40);
    assert_eq!(body.get("power").and_then(|v| v.as_str()), None, "power stays out: {body}");
    assert!(body.get("warmth").is_none_or(|v| v.is_null()), "warmth stays out: {body}");

    let api = FieldsApi::new().route("PATCH", canvas_proto::api::routes::OUTPUT, state);
    let Output::Json(answer) = output_brightness(&api, 40, true).unwrap() else { panic!("JSON") };
    assert_eq!(answer["brightness"], 40);

    let warm = serde_json::json!({ "power": "running", "brightness": 40, "warmth": 3200 });
    let api = FieldsApi::new().route("PATCH", canvas_proto::api::routes::OUTPUT, warm);
    assert_eq!(text_of(output_warmth(&api, "3200", false).unwrap()), "warmth is 3200 K\n");
    assert_eq!(body_of(&api.asked()[0])["warmth"], 3200);

    let off = serde_json::json!({ "power": "running", "brightness": 40, "warmth": 6500 });
    let api = FieldsApi::new().route("PATCH", canvas_proto::api::routes::OUTPUT, off);
    assert_eq!(text_of(output_warmth(&api, "off", false).unwrap()), "warmth is off\n");
    assert_eq!(body_of(&api.asked()[0])["warmth"], 6500, "off is WARMTH_OFF");

    // A word that is neither kelvin nor off is refused before anything is sent.
    let api = FieldsApi::new();
    let error = output_warmth(&api, "warm", false).unwrap_err();
    assert!(error.to_string().contains("warmth is kelvin"), "{error}");
    assert!(api.asked().is_empty());
}

#[test]
fn draft_clear_and_preview_stop_send_the_epoch_they_were_given() {
    let api = FieldsApi::new().route(
        "DELETE",
        "/api/v1/effects/draft?epoch=0123456789abcdef",
        serde_json::json!({ "active": false, "applied": true }),
    );
    assert_eq!(text_of(draft_clear(&api, Some("0123456789abcdef"), false).unwrap()), "draft cleared\n");
    assert_eq!(api.asked()[0].1, "/api/v1/effects/draft?epoch=0123456789abcdef");
    // Another page's draft: it is still on the lights, and the command fails with that reason.
    let other_draft = serde_json::json!({ "active": true, "applied": false });
    let api = FieldsApi::new().route(
        "DELETE",
        "/api/v1/effects/draft?epoch=0123456789abcdef",
        other_draft.clone(),
    );
    let error = draft_clear(&api, Some("0123456789abcdef"), false).unwrap_err();
    assert_eq!(error.to_string(), "the draft on the lights belongs to another page; nothing was cleared");
    assert_eq!(error.exit_code(), 1);
    assert_eq!(error.json_body(), Some(&other_draft));
    // No draft at all: nothing was cleared either, so with an epoch it still fails.
    let no_draft = serde_json::json!({ "active": false, "applied": false });
    let api = FieldsApi::new().route(
        "DELETE",
        "/api/v1/effects/draft?epoch=0123456789abcdef",
        no_draft.clone(),
    );
    let error = draft_clear(&api, Some("0123456789abcdef"), true).unwrap_err();
    assert_eq!(error.to_string(), "no draft with that epoch is on the lights; nothing was cleared");
    assert_eq!(error.exit_code(), 1);
    assert_eq!(error.json_body(), Some(&no_draft));

    let api = FieldsApi::new().route(
        "DELETE",
        "/api/v1/stacks/preview?epoch=fedcba9876543210",
        serde_json::json!({ "ok": true, "running": true, "applied": true }),
    );
    assert_eq!(
        text_of(stacks_preview_stop(&api, Some("fedcba9876543210"), false).unwrap()),
        "stopped the stack preview\n"
    );
    assert_eq!(api.asked()[0].1, "/api/v1/stacks/preview?epoch=fedcba9876543210");
    // Another page's stack preview with an explicit epoch fails too.
    let other_preview = serde_json::json!({ "ok": true, "running": true, "applied": false });
    let api = FieldsApi::new().route(
        "DELETE",
        "/api/v1/stacks/preview?epoch=fedcba9876543210",
        other_preview.clone(),
    );
    let error = stacks_preview_stop(&api, Some("fedcba9876543210"), true).unwrap_err();
    assert_eq!(error.to_string(), "the preview belongs to another page; nothing was stopped");
    assert_eq!(error.exit_code(), 1);
    assert_eq!(error.json_body(), Some(&other_preview));
}

#[test]
fn a_superseded_draft_set_never_gives_an_old_drafts_ending_as_its_reason() {
    let dir = std::env::temp_dir().join(format!("canvas-rgb-fields-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("tiny.html");
    std::fs::write(&file, "<html><body>hi</body></html>").unwrap();
    let superseded = serde_json::json!({
        "active": false, "props": {}, "lease_ms": 15000, "applied": false,
        "note": "the last draft ended: its lease ran out",
    });
    let api = FieldsApi::new().route("PUT", canvas_proto::api::routes::EFFECT_DRAFT, superseded);
    let args = DraftSetArgs {
        html: Some(file.to_string_lossy().into_owned()),
        stack: None,
        pattern: None,
        props: vec![],
    };
    let error = draft_set(&api, &args, false).unwrap_err();
    assert_eq!(error.to_string(), "the daemon did not apply the draft: another draft holds the lights; nothing changed");
    assert_eq!(error.exit_code(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}
