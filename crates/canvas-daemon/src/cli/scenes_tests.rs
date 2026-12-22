//! The scene-group and chain commands (#831): clap parse, the exact request sent, the text and
//! `--json` output, and the refusals that need a flag of ours.
//!
//! The fake daemon below answers the routes these commands read (`GET /scenes`, `GET
//! /effects/{id}`) and records every request, like the `FxApi` of `tests.rs`.

use super::*;
use clap::Parser;

/// What a fake route answers: a value, or a status and a body.
type Reply = Result<serde_json::Value, (u16, serde_json::Value)>;

struct GroupApi {
    scenes: serde_json::Value,
    routes: Vec<(String, String, Reply)>,
    asked: std::sync::Mutex<Vec<(String, String, Option<String>)>>,
}

impl GroupApi {
    fn new() -> Self {
        Self { scenes: gaming_scenes(), routes: Vec::new(), asked: std::sync::Mutex::new(Vec::new()) }
    }

    fn route(mut self, method: &str, path: &str, answer: serde_json::Value) -> Self {
        self.routes.push((method.to_string(), path.to_string(), Ok(answer)));
        self
    }

    fn refuse(mut self, method: &str, path: &str, status: u16, message: &str) -> Self {
        self.routes
            .push((method.to_string(), path.to_string(), Err((status, serde_json::json!({ "message": message })))));
        self
    }

    fn asked(&self) -> Vec<(String, String, Option<String>)> {
        self.asked.lock().unwrap().clone()
    }

    fn writes(&self) -> Vec<(String, String, Option<String>)> {
        self.asked().into_iter().filter(|(method, _, _)| method != "GET").collect()
    }
}

impl Api for GroupApi {
    fn call(&self, method: &str, path: &str, body: Option<&str>) -> Result<serde_json::Value, CliError> {
        self.asked.lock().unwrap().push((method.to_string(), path.to_string(), body.map(str::to_string)));
        if method == "GET" && path == canvas_proto::api::routes::SCENES {
            return Ok(self.scenes.clone());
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

/// The effect the groups play, as `GET /effects/{id}` answers it: a number and a colour.
fn ink_detail() -> serde_json::Value {
    serde_json::json!({
        "schema": {
            "id": "html:ink",
            "name": "Ink",
            "properties": [
                { "key": "speed", "label": "Speed",
                  "kind": { "type": "number", "min": 0.0, "max": 10.0, "step": 1.0, "default": 5.0 } },
                { "key": "tint", "label": "Tint", "kind": { "type": "color", "default": "#112233" } }
            ]
        },
        "favorite": false,
        "user_presets": [],
        "props": {}
    })
}

fn gaming_scenes() -> serde_json::Value {
    serde_json::json!({
        "active": "gaming",
        "scenes": [
            { "id": "gaming", "name": "Gaming", "rev": 4, "groups": [
                { "id": "desk", "name": "Desk", "members": ["fake:a#z0"], "brightness": 80,
                  "plays": { "type": "effect", "effect": "html:ink", "props": {} } },
                { "id": "lamp", "name": "Lamp", "members": ["fake:b#z0"], "brightness": 100,
                  "plays": { "type": "effect", "effect": "html:ink", "props": {} } },
                { "id": "bed", "name": "Bed", "members": [], "brightness": 100,
                  "plays": { "type": "off" } },
                { "id": "stacky", "name": "Stacky", "members": ["fake:c#z0"], "brightness": 100,
                  "plays": { "type": "effect", "effect": "stack:mine", "props": {} } } ] },
            { "id": "movie", "name": "Movie", "rev": 7, "groups": [
                { "id": "fan1", "name": "Fan", "members": [], "plays": { "type": "off" } },
                { "id": "fan2", "name": "Fan", "members": [], "plays": { "type": "off" } } ] },
        ],
        "group_states": []
    })
}

fn body_of(call: &(String, String, Option<String>)) -> serde_json::Value {
    serde_json::from_str(call.2.as_deref().expect("a body")).expect("the body is JSON")
}

fn text_of(output: Output) -> String {
    match output {
        Output::Text(text) => text,
        other => panic!("{other:?}"),
    }
}

fn json_of(output: Output) -> serde_json::Value {
    match output {
        Output::Json(value) => value,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_group_and_chain_commands_parse() {
    let cli = Cli::try_parse_from([
        "canvas-rgb", "scenes", "group", "props", "Gaming", "desk", "--prop", "speed=2", "--prop", "tint=#ff0000",
    ])
    .unwrap();
    assert!(matches!(
        cli.command,
        Command::Scenes(ScenesCommand::Group(ScenesGroupCommand::Props(ref args)))
            if args.scene == "Gaming" && args.group == "desk" && args.props.len() == 2
    ));
    assert!(Cli::try_parse_from(["canvas-rgb", "scenes", "group", "props", "Gaming", "desk"]).is_err());

    let cli = Cli::try_parse_from(["canvas-rgb", "scenes", "group", "brightness", "gaming", "desk", "55"]).unwrap();
    assert!(matches!(
        cli.command,
        Command::Scenes(ScenesCommand::Group(ScenesGroupCommand::Brightness(ref args))) if args.brightness == 55
    ));

    let cli = Cli::try_parse_from(["canvas-rgb", "scenes", "group", "order", "gaming", "lamp", "desk"]).unwrap();
    assert!(matches!(
        cli.command,
        Command::Scenes(ScenesCommand::Group(ScenesGroupCommand::Order(ref args)))
            if args.scene == "gaming" && args.groups == ["lamp", "desk"]
    ));

    let cli = Cli::try_parse_from(["canvas-rgb", "chains", "list"]).unwrap();
    assert!(matches!(cli.command, Command::Chains(ChainsCommand::List)));

    let cli = Cli::try_parse_from(["canvas-rgb", "chains", "setup", "start", "openrgb:mb", "0"]).unwrap();
    assert!(matches!(
        cli.command,
        Command::Chains(ChainsCommand::Setup(ChainSetupCommand::Start(ref args)))
            if args.device == "openrgb:mb" && args.zone == 0
    ));

    let cli = Cli::try_parse_from([
        "canvas-rgb", "chains", "setup", "light", "openrgb:mb", "1", "--session", "s1", "--run", "0:8:#ff0000",
    ])
    .unwrap();
    assert!(matches!(
        cli.command,
        Command::Chains(ChainsCommand::Setup(ChainSetupCommand::Light(ref args)))
            if args.session == "s1" && args.runs == ["0:8:#ff0000"]
    ));

    let cli = Cli::try_parse_from([
        "canvas-rgb", "chains", "setup", "commit", "openrgb:mb", "1", "--session", "s1", "--part", "Fan:8:fan",
    ])
    .unwrap();
    assert!(matches!(
        cli.command,
        Command::Chains(ChainsCommand::Setup(ChainSetupCommand::Commit(ref args)))
            if args.parts == ["Fan:8:fan"]
    ));
}

#[test]
fn group_props_sends_the_typed_patch_and_prints_short_text() {
    let saved = serde_json::json!({ "id": "gaming", "name": "Gaming", "rev": 5, "groups": [] });
    let api = GroupApi::new()
        .route("GET", "/api/v1/effects/html%3Aink", ink_detail())
        .route("PATCH", "/api/v1/scenes/gaming/groups/desk/props", saved.clone());
    let args = GroupPropsArgs {
        scene: "GAMING".into(),
        group: "desk".into(),
        props: vec!["speed=2".into(), "tint=#ff0000".into()],
    };
    let text = text_of(scenes_group_props(&api, &args, false).expect("the patch is sent"));
    assert_eq!(text, "set speed, tint on Desk in Gaming\n");
    let writes = api.writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].0, "PATCH");
    assert_eq!(writes[0].1, "/api/v1/scenes/gaming/groups/desk/props");
    assert_eq!(
        body_of(&writes[0]),
        serde_json::json!({
            "speed": { "type": "number", "value": 2.0 },
            "tint": { "type": "color", "value": "#ff0000" }
        })
    );

    let api = GroupApi::new()
        .route("GET", "/api/v1/effects/html%3Aink", ink_detail())
        .route("PATCH", "/api/v1/scenes/gaming/groups/desk/props", saved.clone());
    let answer = json_of(scenes_group_props(&api, &args, true).expect("the patch is sent"));
    assert_eq!(answer, saved, "--json prints the API answer unchanged");
}

#[test]
fn group_props_refuses_an_unknown_property_before_any_patch() {
    let api = GroupApi::new().route("GET", "/api/v1/effects/html%3Aink", ink_detail());
    let args = GroupPropsArgs { scene: "gaming".into(), group: "desk".into(), props: vec!["nope=1".into()] };
    let error = scenes_group_props(&api, &args, false).expect_err("no such property");
    assert!(error.to_string().contains("nope"), "{error}");
    assert!(api.writes().is_empty(), "nothing was sent: {:?}", api.asked());

    let dup = GroupPropsArgs {
        scene: "gaming".into(),
        group: "desk".into(),
        props: vec!["speed=1".into(), "speed=2".into()],
    };
    let error = scenes_group_props(&api, &dup, false).expect_err("a property given twice");
    assert!(error.to_string().contains("given twice"), "{error}");
    assert!(api.writes().is_empty());

    let fresh = GroupApi::new();
    let empty = GroupPropsArgs { scene: "gaming".into(), group: "desk".into(), props: Vec::new() };
    let error = scenes_group_props(&fresh, &empty, false).expect_err("at least one --prop");
    assert!(error.to_string().contains("--prop"), "{error}");
    assert!(fresh.asked().is_empty(), "nothing was even read: {:?}", fresh.asked());
}

#[test]
fn group_props_on_an_off_or_stack_group_passes_the_daemons_refusal_through() {
    for (group, message) in [
        ("bed", "group bed plays nothing; pick an effect first"),
        ("stacky", "stack:mine is a stack; change its values in the stack builder, not with this route"),
    ] {
        let api = GroupApi::new().refuse(
            "PATCH",
            &format!("/api/v1/scenes/gaming/groups/{group}/props"),
            409,
            message,
        );
        let args = GroupPropsArgs { scene: "gaming".into(), group: group.into(), props: vec!["speed=2".into()] };
        let error = scenes_group_props(&api, &args, false).expect_err("the daemon refuses");
        assert!(error.to_string().contains(message), "the refusal reaches the person whole: {error}");
        let writes = api.writes();
        assert_eq!(writes.len(), 1);
        assert_eq!(body_of(&writes[0]), serde_json::json!({}), "an empty patch went out for the daemon to refuse");
    }
}

#[test]
fn group_commands_refuse_an_ambiguous_group_name_and_list_the_matches() {
    let api = GroupApi::new();
    let args = GroupBrightnessArgs { scene: "movie".into(), group: "fan".into(), brightness: 10 };
    let error = scenes_group_brightness(&api, &args, false).expect_err("the name is ambiguous");
    let message = error.to_string();
    assert!(message.contains("fan1 (Fan)") && message.contains("fan2 (Fan)"), "{message}");
    assert!(api.writes().is_empty());
}

#[test]
fn group_brightness_sends_the_value_and_passes_an_over_100_refusal_through() {
    let saved = serde_json::json!({ "id": "gaming", "name": "Gaming", "rev": 5, "groups": [] });
    let api = GroupApi::new().route("PUT", "/api/v1/scenes/gaming/groups/desk/brightness", saved.clone());
    let args = GroupBrightnessArgs { scene: "Gaming".into(), group: "Desk".into(), brightness: 55 };
    let text = text_of(scenes_group_brightness(&api, &args, false).expect("the brightness is sent"));
    assert_eq!(text, "set Desk in Gaming to 55\n");
    let writes = api.writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].1, "/api/v1/scenes/gaming/groups/desk/brightness");
    assert_eq!(body_of(&writes[0]), serde_json::json!({ "brightness": 55 }));

    let api = GroupApi::new().route("PUT", "/api/v1/scenes/gaming/groups/desk/brightness", saved.clone());
    assert_eq!(json_of(scenes_group_brightness(&api, &args, true).expect("sent")), saved);

    let api = GroupApi::new().refuse(
        "PUT",
        "/api/v1/scenes/gaming/groups/desk/brightness",
        422,
        "brightness is 0 to 100",
    );
    let over = GroupBrightnessArgs { brightness: 150, ..GroupBrightnessArgs { scene: "gaming".into(), group: "desk".into(), brightness: 150 } };
    let error = scenes_group_brightness(&api, &over, false).expect_err("the daemon refuses over 100");
    assert!(error.to_string().contains("brightness is 0 to 100"), "{error}");
    assert_eq!(body_of(&api.writes()[0]), serde_json::json!({ "brightness": 150 }), "sent as typed");
}

#[test]
fn group_order_saves_the_reordered_scene_with_the_rev_that_was_read() {
    let saved = serde_json::json!({ "id": "gaming", "name": "Gaming", "rev": 5, "groups": [] });
    let api = GroupApi::new().route("PUT", "/api/v1/scenes/gaming", saved.clone());
    let args = GroupOrderArgs {
        scene: "gaming".into(),
        groups: vec!["stacky".into(), "bed".into(), "LAMP".into(), "desk".into()],
    };
    let text = text_of(scenes_group_order(&api, &args, false).expect("the scene is saved"));
    assert_eq!(text, "the groups in Gaming are in this order: Stacky, Bed, Lamp, Desk\n");
    let writes = api.writes();
    assert_eq!(writes.len(), 1);
    assert_eq!((writes[0].0.as_str(), writes[0].1.as_str()), ("PUT", "/api/v1/scenes/gaming"));
    let body = body_of(&writes[0]);
    assert_eq!(body["expected_rev"], 4, "the rev that was read");
    assert_eq!(body["scene"]["id"], "gaming");
    let ids: Vec<&str> = body["scene"]["groups"].as_array().expect("groups").iter().map(|g| g["id"].as_str().unwrap()).collect();
    assert_eq!(ids, ["stacky", "bed", "lamp", "desk"]);

    let api = GroupApi::new().route("PUT", "/api/v1/scenes/gaming", saved.clone());
    assert_eq!(json_of(scenes_group_order(&api, &args, true).expect("saved")), saved);
}

#[test]
fn group_order_refuses_a_list_that_is_not_every_group_once() {
    let api = GroupApi::new();
    for groups in [
        vec!["desk".to_string(), "lamp".to_string()],
        vec!["desk".into(), "lamp".into(), "bed".into(), "desk".into()],
        vec!["desk".into(), "lamp".into(), "bed".into(), "nope".into()],
    ] {
        let args = GroupOrderArgs { scene: "gaming".into(), groups };
        let error = scenes_group_order(&api, &args, false).expect_err("not every group once");
        assert!(
            error.to_string().contains("every group") || error.to_string().contains("no group named"),
            "{error}"
        );
    }
    assert!(api.writes().is_empty(), "nothing was saved: {:?}", api.writes());
}

fn chains_answer() -> serde_json::Value {
    serde_json::json!({
        "chains": [
            { "device_id": "openrgb:mb", "device_name": "Board", "zone_index": 0, "zone_name": "JARGB1",
              "state": "not_set_up", "leds": 120, "min_leds": 1, "max_leds": 300,
              "parts": [ { "light": { "id": "openrgb:mb#z0" }, "led_count": 120, "connected": true,
                           "label": "Board JARGB1" } ] },
            { "device_id": "openrgb:mb", "device_name": "Board", "zone_index": 1, "zone_name": "JARGB2",
              "state": "empty", "leds": 60, "min_leds": 1, "max_leds": 300, "parts": [] }
        ]
    })
}

#[test]
fn chains_list_prints_the_headers_and_their_parts() {
    let api = GroupApi::new().route("GET", canvas_proto::api::routes::CHAINS, chains_answer());
    let text = text_of(chains_list(&api, false).expect("the list"));
    assert!(text.contains("openrgb:mb Board zone 0 (JARGB1): not set up, 120 LEDs (1..300)"), "{text}");
    assert!(text.contains("Board JARGB1: 120 LEDs"), "{text}");
    assert!(text.contains("zone 1 (JARGB2): empty, 60 LEDs"), "{text}");
    assert_eq!(api.asked()[0].1, canvas_proto::api::routes::CHAINS);

    let api = GroupApi::new().route("GET", canvas_proto::api::routes::CHAINS, chains_answer());
    assert_eq!(json_of(chains_list(&api, true).expect("the list")), chains_answer());
}

#[test]
fn chains_setup_start_says_commit_or_cancel_ends_it() {
    let started = serde_json::json!({ "session": "setup-1", "restore_to": 120, "raised_to": 300 });
    let api = GroupApi::new().route("POST", "/api/v1/chains/openrgb%3Amb/0/setup", started.clone());
    let args = SetupStartArgs { device: "openrgb:mb".into(), zone: 0 };
    let text = text_of(chains_setup_start(&api, &args, false).expect("the setup starts"));
    assert_eq!(text, "setup setup-1 on openrgb:mb zone 0: raised to 300 LEDs (was 120); commit or cancel ends it\n");
    let writes = api.writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0].2, None, "a start sends no body");

    let api = GroupApi::new().route("POST", "/api/v1/chains/openrgb%3Amb/0/setup", started.clone());
    assert_eq!(json_of(chains_setup_start(&api, &args, true).expect("starts")), started);

    let api = GroupApi::new().refuse("POST", "/api/v1/chains/openrgb%3Amb/0/setup", 409, "a chain setup is already open; finish or cancel it first");
    let error = chains_setup_start(&api, &args, false).expect_err("a second setup is refused");
    assert!(error.to_string().contains("already open"), "{error}");
}

#[test]
fn chains_setup_cancel_and_empty_send_the_session_and_read_the_length_back() {
    let ended = serde_json::json!({ "ok": true, "leds": 120 });
    let api = GroupApi::new().route("DELETE", "/api/v1/chains/openrgb%3Amb/0/setup", ended.clone());
    let args = SetupCancelArgs { device: "openrgb:mb".into(), zone: 0, session: "setup-1".into() };
    let text = text_of(chains_setup_cancel(&api, &args, false).expect("the cancel is sent"));
    assert_eq!(text, "cancelled the setup on openrgb:mb zone 0: 120 LEDs back\n");
    let writes = api.writes();
    assert_eq!((writes[0].0.as_str(), writes[0].1.as_str()), ("DELETE", "/api/v1/chains/openrgb%3Amb/0/setup"));
    assert_eq!(body_of(&writes[0]), serde_json::json!({ "session": "setup-1" }));

    let api = GroupApi::new().route("DELETE", "/api/v1/chains/openrgb%3Amb/0/setup", ended.clone());
    assert_eq!(json_of(chains_setup_cancel(&api, &args, true).expect("sent")), ended);

    let api = GroupApi::new().route("POST", "/api/v1/chains/openrgb%3Amb/1/setup/empty", ended.clone());
    let empty = SetupEmptyArgs { device: "openrgb:mb".into(), zone: 1, session: "setup-1".into() };
    let text = text_of(chains_setup_empty(&api, &empty, false).expect("the empty is sent"));
    assert_eq!(text, "ended the setup on openrgb:mb zone 1: 120 LEDs back\n");
    let writes = api.writes();
    assert_eq!((writes[0].0.as_str(), writes[0].1.as_str()), ("POST", "/api/v1/chains/openrgb%3Amb/1/setup/empty"));
    assert_eq!(body_of(&writes[0]), serde_json::json!({ "session": "setup-1" }));
}

#[test]
fn chains_setup_light_parses_the_runs_and_refuses_a_bad_one_before_sending() {
    let api = GroupApi::new().route("POST", "/api/v1/chains/openrgb%3Amb/0/setup/light", serde_json::json!({ "ok": true }));
    let args = SetupLightArgs {
        device: "openrgb:mb".into(),
        zone: 0,
        session: "setup-1".into(),
        runs: vec!["0:100:#ff0000".into(), "100:50:#00ff00".into()],
    };
    let text = text_of(chains_setup_light(&api, &args, false).expect("the runs are shown"));
    assert_eq!(text, "lit 150 LEDs on openrgb:mb zone 0\n");
    assert_eq!(
        body_of(&api.writes()[0]),
        serde_json::json!({
            "session": "setup-1",
            "runs": [
                { "start": 0, "count": 100, "color": "#ff0000" },
                { "start": 100, "count": 50, "color": "#00ff00" }
            ]
        })
    );

    let api = GroupApi::new().route("POST", "/api/v1/chains/openrgb%3Amb/0/setup/light", serde_json::json!({ "ok": true }));
    assert_eq!(json_of(chains_setup_light(&api, &args, true).expect("shown")), serde_json::json!({ "ok": true }));

    let api = GroupApi::new().route("POST", "/api/v1/chains/openrgb%3Amb/0/setup/light", serde_json::json!({ "ok": true }));
    for bad in ["0:100".to_string(), "x:100:#ff0000".to_string(), "0:100:red".to_string()] {
        let args = SetupLightArgs {
            device: "openrgb:mb".into(),
            zone: 0,
            session: "s".into(),
            runs: vec![bad],
        };
        let error = chains_setup_light(&api, &args, false).expect_err("a bad run is refused");
        assert!(error.to_string().contains("--run"), "{error}");
    }
    assert!(api.writes().is_empty(), "nothing was sent: {:?}", api.writes());
}

#[test]
fn chains_setup_commit_parses_the_parts_and_refuses_a_bad_one_before_sending() {
    let committed = serde_json::json!({ "lights": [{}, {}], "final_leds": 24 });
    let api = GroupApi::new().route("POST", "/api/v1/chains/openrgb%3Amb/0/setup/commit", committed.clone());
    let args = SetupCommitArgs {
        device: "openrgb:mb".into(),
        zone: 0,
        session: "setup-1".into(),
        parts: vec!["Fan:8:8:fan".into(), "Strip:16:strip".into()],
    };
    let text = text_of(chains_setup_commit(&api, &args, false).expect("the commit is sent"));
    assert_eq!(text, "committed openrgb:mb zone 0: 2 parts, 24 LEDs\n");
    assert_eq!(
        body_of(&api.writes()[0]),
        serde_json::json!({
            "session": "setup-1",
            "parts": [
                { "name": "Fan", "kind": "fan", "leds": 8, "copies": 8 },
                { "name": "Strip", "kind": "strip", "leds": 16 }
            ]
        })
    );

    let api = GroupApi::new().route("POST", "/api/v1/chains/openrgb%3Amb/0/setup/commit", committed.clone());
    assert_eq!(json_of(chains_setup_commit(&api, &args, true).expect("sent")), committed);

    let api = GroupApi::new().route("POST", "/api/v1/chains/openrgb%3Amb/0/setup/commit", committed.clone());
    for bad in ["Fan:8:ring".to_string(), "Fan:x:fan".to_string(), ":8:fan".to_string(), "Fan:8:fan:extra:more".to_string()] {
        let args = SetupCommitArgs {
            device: "openrgb:mb".into(),
            zone: 0,
            session: "s".into(),
            parts: vec![bad],
        };
        let error = chains_setup_commit(&api, &args, false).expect_err("a bad part is refused");
        assert!(error.to_string().contains("--part"), "{error}");
    }
    let none = SetupCommitArgs { device: "openrgb:mb".into(), zone: 0, session: "s".into(), parts: Vec::new() };
    assert!(chains_setup_commit(&api, &none, false).is_err(), "a commit needs a part");
    assert!(api.writes().is_empty(), "nothing was sent: {:?}", api.writes());
}
