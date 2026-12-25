//! Unit tests for `displays`, `peripherals` (`set`/`read` and encoding) and `audio` commands (#831).

use super::*;
use clap::CommandFactory;
use std::cell::RefCell;
use std::collections::BTreeMap;

/// A fake API that records every call and returns scripted answers or errors.
struct FakeApi {
    calls: RefCell<Vec<(String, String, Option<String>)>>,
    answers: BTreeMap<String, Result<serde_json::Value, CliError>>,
}

impl FakeApi {
    fn new() -> Self {
        Self { calls: RefCell::new(Vec::new()), answers: BTreeMap::new() }
    }

    fn on(mut self, method: &str, path: &str, value: serde_json::Value) -> Self {
        self.answers.insert(format!("{method} {path}"), Ok(value));
        self
    }

    fn fail(mut self, method: &str, path: &str, status: u16, message: &str) -> Self {
        let body = serde_json::json!({ "error": "validation", "message": message });
        self.answers.insert(
            format!("{method} {path}"),
            Err(CliError::Api { status, message: message.to_string(), body: Some(body) }),
        );
        self
    }

    fn calls(&self) -> Vec<(String, String, Option<String>)> {
        self.calls.borrow().clone()
    }
}

impl Api for FakeApi {
    fn call(&self, method: &str, path: &str, body: Option<&str>) -> Result<serde_json::Value, CliError> {
        self.calls.borrow_mut().push((method.to_string(), path.to_string(), body.map(str::to_string)));
        let key = format!("{method} {path}");
        match self.answers.get(&key) {
            Some(Ok(v)) => Ok(v.clone()),
            Some(Err(CliError::Api { status, message, body })) => {
                Err(CliError::Api { status: *status, message: message.clone(), body: body.clone() })
            }
            Some(Err(e)) => Err(CliError::Other(e.to_string())),
            None => panic!("unexpected call: {key} (body={body:?})"),
        }
    }
}

// --------------------------------------------------------------------------- clap parsing

#[test]
fn displays_commands_parse() {
    let cli = Cli::try_parse_from(["canvas-rgb", "displays", "list"]).unwrap();
    assert!(matches!(cli.command, Command::Displays(DisplaysCommand::List)));

    let cli = Cli::try_parse_from([
        "canvas-rgb",
        "displays",
        "set",
        "chione:1",
        "--source",
        "cpu-temp",
        "--unit",
        "f",
        "--decimals",
        "1",
        "--blink-above",
        "80",
    ])
    .unwrap();
    let Command::Displays(DisplaysCommand::Set(args)) = cli.command else { panic!("expected set") };
    assert_eq!(args.id, "chione:1");
    assert_eq!(args.source.as_deref(), Some("cpu-temp"));
    assert_eq!(args.unit.as_deref(), Some("f"));
    assert_eq!(args.decimals, Some(1));
    assert_eq!(args.blink_above.as_deref(), Some("80"));

    // Negative blink threshold works without `--`.
    let cli = Cli::try_parse_from(["canvas-rgb", "displays", "set", "d1", "--blink-above", "-5"]).unwrap();
    let Command::Displays(DisplaysCommand::Set(args)) = cli.command else { panic!("expected set") };
    assert_eq!(args.blink_above.as_deref(), Some("-5"));

    let cli = Cli::try_parse_from(["canvas-rgb", "displays", "delete", "chione:1"]).unwrap();
    assert!(matches!(cli.command, Command::Displays(DisplaysCommand::Delete { id }) if id == "chione:1"));

    let cli = Cli::try_parse_from(["canvas-rgb", "displays", "value", "d1", "-12.5"]).unwrap();
    let Command::Displays(DisplaysCommand::Value(args)) = cli.command else { panic!("expected value") };
    assert_eq!(args.value, Some(-12.5));
    assert!(!args.clear);

    let cli = Cli::try_parse_from(["canvas-rgb", "displays", "value", "d1", "--clear"]).unwrap();
    let Command::Displays(DisplaysCommand::Value(args)) = cli.command else { panic!("expected value") };
    assert_eq!(args.value, None);
    assert!(args.clear);

    // Neither and both are refused.
    assert!(Cli::try_parse_from(["canvas-rgb", "displays", "value", "d1"]).is_err());
    assert!(Cli::try_parse_from(["canvas-rgb", "displays", "value", "d1", "42", "--clear"]).is_err());
    // Delete takes no --run.
    assert!(Cli::try_parse_from(["canvas-rgb", "displays", "delete", "d1", "--run", "r1"]).is_err());
}

#[test]
fn peripherals_and_audio_commands_parse() {
    let cli = Cli::try_parse_from([
        "canvas-rgb",
        "peripherals",
        "set",
        "mouse:1",
        "--prop",
        "dpi-stage-1=800",
        "--prop",
        "angle-snap=on",
    ])
    .unwrap();
    let Command::Peripherals(PeripheralsCommand::Set(args)) = cli.command else { panic!("expected set") };
    assert_eq!(args.id, "mouse:1");
    assert_eq!(args.props, vec!["dpi-stage-1=800", "angle-snap=on"]);

    // At least one --prop is required.
    assert!(Cli::try_parse_from(["canvas-rgb", "peripherals", "set", "mouse:1"]).is_err());

    let cli = Cli::try_parse_from(["canvas-rgb", "peripherals", "read", "mouse:1"]).unwrap();
    assert!(matches!(cli.command, Command::Peripherals(PeripheralsCommand::Read { id }) if id == "mouse:1"));

    let cli = Cli::try_parse_from(["canvas-rgb", "audio", "list"]).unwrap();
    assert!(matches!(cli.command, Command::Audio(AudioCommand::List)));

    let cli = Cli::try_parse_from(["canvas-rgb", "audio", "set", "Speakers"]).unwrap();
    assert!(matches!(cli.command, Command::Audio(AudioCommand::Set { target }) if target == "Speakers"));

    let cli = Cli::try_parse_from(["canvas-rgb", "audio", "test", "start", "--listen"]).unwrap();
    let Command::Audio(AudioCommand::Test(AudioTestCommand::Start(args))) = cli.command else {
        panic!("expected start");
    };
    assert!(args.listen);

    let cli = Cli::try_parse_from(["canvas-rgb", "audio", "test", "status", "lease-1"]).unwrap();
    assert!(matches!(
        cli.command,
        Command::Audio(AudioCommand::Test(AudioTestCommand::Status { lease })) if lease == "lease-1"
    ));

    let cli = Cli::try_parse_from(["canvas-rgb", "audio", "test", "stop", "lease-1"]).unwrap();
    assert!(matches!(
        cli.command,
        Command::Audio(AudioCommand::Test(AudioTestCommand::Stop { lease })) if lease == "lease-1"
    ));
}

#[test]
fn audio_test_start_help_documents_lease_and_listen() {
    let mut cmd = Cli::command();
    let audio = cmd.find_subcommand_mut("audio").unwrap();
    let test = audio.find_subcommand_mut("test").unwrap();
    let start = test.find_subcommand_mut("start").unwrap();
    let help = start.render_long_help().to_string();
    assert!(help.contains("3 seconds"), "expected lease duration in help:\n{help}");
    assert!(help.to_ascii_lowercase().contains("microphone"), "expected microphone warning in help:\n{help}");
}

// --------------------------------------------------------------------------- displays

#[test]
fn displays_list_prints_table_and_json() {
    let payload = serde_json::json!([
        {
            "info": {
                "id": "chione:01",
                "name": "Pump Display",
                "digits": 4,
                "max_decimals": 1,
                "modes": ["temperature", "fan_rpm"],
                "connected": true,
                "blocked_by": null
            },
            "config": {
                "device": "chione:01",
                "source": { "kind": "cpu_temp" },
                "unit": "celsius",
                "decimals": 1,
                "blink_above": 85.0
            },
            "shown": {
                "value": 62.5,
                "decimals": 1,
                "unit": "celsius",
                "mode": "temperature",
                "blink": true
            }
        },
        {
            "info": {
                "id": "chione:02",
                "name": "Side Display",
                "digits": 4,
                "max_decimals": 1,
                "modes": ["temperature"],
                "connected": false,
                "blocked_by": "ZEUS CAST"
            },
            "config": {
                "device": "chione:02",
                "source": { "kind": "fan_rpm", "header": "cpu_fan" },
                "unit": "celsius",
                "decimals": 0,
                "blink_above": null
            },
            "shown": null
        }
    ]);
    let api = FakeApi::new().on("GET", "/api/v1/displays", payload.clone());
    let Output::Text(text) = displays_list(&api, false).unwrap() else { panic!("expected text") };
    assert!(text.contains("chione:01") && text.contains("cpu-temp") && text.contains("62.5 (blink)"), "{text}");
    assert!(text.contains("fan-rpm:cpu_fan") && text.contains("blocked by ZEUS CAST"), "{text}");

    let Output::Json(json) = displays_list(&api, true).unwrap() else { panic!("expected json") };
    assert_eq!(json, payload);

    let empty = FakeApi::new().on("GET", "/api/v1/displays", serde_json::json!([]));
    let Output::Text(text) = displays_list(&empty, false).unwrap() else { panic!("expected text") };
    assert_eq!(text, "no displays\n");
}

#[test]
fn displays_set_parses_all_sources_and_keeps_existing_fields() {
    let id = "chione:a/b";
    let encoded = "chione%3Aa%2Fb";
    let existing = serde_json::json!([{
        "info": { "id": id, "name": "Pump", "digits": 4, "max_decimals": 1, "modes": [], "connected": true },
        "config": {
            "device": id,
            "source": { "kind": "gpu_temp" },
            "unit": "fahrenheit",
            "decimals": 1,
            "blink_above": 80.0
        },
        "shown": null
    }]);
    let saved = serde_json::json!({
        "device": id,
        "source": { "kind": "board_temp", "sensor": "vrm" },
        "unit": "fahrenheit",
        "decimals": 1,
        "blink_above": null
    });
    let api = FakeApi::new()
        .on("GET", "/api/v1/displays", existing)
        .on("PUT", &format!("/api/v1/displays/{encoded}"), saved.clone());

    let args = DisplaySetArgs {
        id: id.to_string(),
        source: Some("board-temp:vrm".to_string()),
        unit: None,
        decimals: None,
        blink_above: Some("off".to_string()),
    };
    let Output::Text(text) = displays_set(&api, &args, false).unwrap() else { panic!("expected text") };
    assert_eq!(text, "chione:a/b: board-temp:vrm, F, 1 decimals\n");

    let calls = api.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].0, "GET");
    assert_eq!(calls[1].0, "PUT");
    assert_eq!(calls[1].1, format!("/api/v1/displays/{encoded}"));
    let sent: serde_json::Value = serde_json::from_str(calls[1].2.as_deref().unwrap()).unwrap();
    assert_eq!(sent["unit"], "fahrenheit", "omitted --unit keeps saved value");
    assert_eq!(sent["decimals"], 1, "omitted --decimals keeps saved value");
    assert_eq!(sent["source"], serde_json::json!({ "kind": "board_temp", "sensor": "vrm" }));
    assert!(sent["blink_above"].is_null(), "--blink-above off clears it");

    // Source syntax coverage.
    assert_eq!(parse_display_source("cpu-temp").unwrap(), canvas_proto::display::DisplaySource::CpuTemp);
    assert_eq!(parse_display_source("gpu-temp").unwrap(), canvas_proto::display::DisplaySource::GpuTemp);
    assert_eq!(
        parse_display_source("fan-rpm:cpu_fan").unwrap(),
        canvas_proto::display::DisplaySource::FanRpm { header: "cpu_fan".into() }
    );
    assert_eq!(
        parse_display_source("fixed:42.5").unwrap(),
        canvas_proto::display::DisplaySource::Fixed { value: 42.5 }
    );
    assert_eq!(parse_display_source("api").unwrap(), canvas_proto::display::DisplaySource::Api);
    assert!(parse_display_source("fixed:nan").is_err());
    assert!(parse_display_source("fixed:inf").is_err());
    assert!(parse_display_source("bogus").is_err());
}

#[test]
fn displays_set_passes_daemon_refusal_through_whole() {
    let id = "d1";
    let existing = serde_json::json!([{
        "info": { "id": id, "name": "Pump", "digits": 4, "max_decimals": 1, "modes": [], "connected": true },
        "config": { "device": id, "source": { "kind": "cpu_temp" }, "unit": "celsius", "decimals": 1, "blink_above": null },
        "shown": null
    }]);
    let api = FakeApi::new()
        .on("GET", "/api/v1/displays", existing)
        .fail("PUT", "/api/v1/displays/d1", 422, "a fan RPM is shown with 0 decimals");
    let args = DisplaySetArgs {
        id: id.to_string(),
        source: Some("fan-rpm:cpu_fan".to_string()),
        unit: None,
        decimals: None,
        blink_above: None,
    };
    let err = displays_set(&api, &args, false).unwrap_err();
    assert!(err.to_string().contains("a fan RPM is shown with 0 decimals"), "{err}");
    assert_eq!(err.exit_code(), 1);
}

#[test]
fn displays_set_new_display_defaults_and_requires_source_or_flag() {
    // A display the adapter found is listed with a default config; setting it up keeps that
    // default except for the flags given (#913: an unlisted id is refused instead).
    let listed = serde_json::json!([{
        "info": { "id": "new 1", "name": "New", "digits": 4, "max_decimals": 1, "modes": [], "connected": true },
        "config": { "device": "new 1", "source": { "kind": "cpu_temp" }, "unit": "celsius", "decimals": 1, "blink_above": null },
        "shown": null
    }]);
    let api = FakeApi::new()
        .on("GET", "/api/v1/displays", listed)
        .on(
            "PUT",
            "/api/v1/displays/new%201",
            serde_json::json!({
                "device": "new 1",
                "source": { "kind": "api" },
                "unit": "celsius",
                "decimals": 0,
                "blink_above": null
            }),
        );
    let args = DisplaySetArgs {
        id: "new 1".to_string(),
        source: Some("api".to_string()),
        unit: None,
        decimals: Some(0),
        blink_above: None,
    };
    let Output::Json(json) = displays_set(&api, &args, true).unwrap() else { panic!("expected json") };
    assert_eq!(json["source"], serde_json::json!({ "kind": "api" }));

    let no_flags = DisplaySetArgs { id: "d1".into(), source: None, unit: None, decimals: None, blink_above: None };
    assert!(displays_set(&api, &no_flags, false).is_err());

    let missing_source = DisplaySetArgs { id: "gone".into(), source: None, unit: Some("f".into()), decimals: None, blink_above: None };
    assert!(displays_set(&api, &missing_source, false).is_err());
}

/// #913 (A-083): `displays set` refuses a display `displays list` does not know, before writing.
/// A saved config for an unplugged display is in that list, so it still accepts a change, and
/// `displays delete` of a leftover entry still works unchecked.
#[test]
fn displays_set_refuses_an_unknown_display_before_writing() {
    let saved_unplugged = serde_json::json!([{
        "info": { "id": "old:1", "name": "display not found", "digits": 0, "max_decimals": 1, "modes": [], "connected": false },
        "config": { "device": "old:1", "source": { "kind": "cpu_temp" }, "unit": "celsius", "decimals": 1, "blink_above": null },
        "shown": null
    }]);
    let api = FakeApi::new()
        .on("GET", "/api/v1/displays", saved_unplugged)
        .on("PUT", "/api/v1/displays/old%3A1", serde_json::json!({ "device": "old:1", "source": { "kind": "api" }, "unit": "celsius", "decimals": 1, "blink_above": null }))
        .on("DELETE", "/api/v1/displays/nope%3A1", serde_json::json!({ "ok": true }));

    let args = DisplaySetArgs { id: "nope:1".into(), source: Some("api".into()), unit: None, decimals: None, blink_above: None };
    let error = displays_set(&api, &args, false).unwrap_err();
    assert!(error.to_string().contains("nope:1"), "{error}");
    assert!(
        api.calls().iter().all(|(method, _, _)| method == "GET"),
        "nothing is written for an unknown display: {:?}",
        api.calls()
    );

    // The unplugged display with a saved config is known: the change writes.
    let args = DisplaySetArgs { id: "old:1".into(), source: Some("api".into()), unit: None, decimals: None, blink_above: None };
    displays_set(&api, &args, false).unwrap();
    assert!(api.calls().iter().any(|(method, _, _)| method == "PUT"));

    // Deleting a leftover entry is not gated on the list.
    displays_delete(&api, "nope:1", false).unwrap();
}

/// #913 review: the display list can be empty right after a start (discovery has not
/// answered yet, or the adapter is busy), so nothing can be judged and the write goes
/// through with a default config, as it did before the unknown-display refusal.
#[test]
fn displays_set_goes_through_when_the_display_list_is_empty() {
    let api = FakeApi::new()
        .on("GET", "/api/v1/displays", serde_json::json!([]))
        .on(
            "PUT",
            "/api/v1/displays/new%3A1",
            serde_json::json!({ "device": "new:1", "source": { "kind": "api" }, "unit": "celsius", "decimals": 1, "blink_above": null }),
        );
    let args = DisplaySetArgs { id: "new:1".into(), source: Some("api".into()), unit: None, decimals: None, blink_above: None };
    displays_set(&api, &args, false).unwrap();
    let write = api.calls().into_iter().find(|(method, _, _)| method == "PUT").expect("one write");
    let body: serde_json::Value = serde_json::from_str(write.2.as_deref().unwrap()).unwrap();
    assert_eq!(body["device"], serde_json::json!("new:1"));
    assert_eq!(body["source"], serde_json::json!({ "kind": "api" }));
}

#[test]
fn displays_delete_and_value_encode_ids_and_handle_clear() {
    let id = "chione:01/main";
    let encoded = "chione%3A01%2Fmain";
    let api = FakeApi::new()
        .on("DELETE", &format!("/api/v1/displays/{encoded}"), serde_json::json!({ "ok": true, "device_id": id }))
        .on("PUT", &format!("/api/v1/displays/{encoded}/value"), serde_json::json!({ "value": 55.0 }));

    let Output::Text(text) = displays_delete(&api, id, false).unwrap() else { panic!("expected text") };
    assert_eq!(text, format!("removed {id}\n"));
    let Output::Json(json) = displays_delete(&api, id, true).unwrap() else { panic!("expected json") };
    assert_eq!(json["ok"], true);

    let set_args = DisplayValueArgs { id: id.into(), value: Some(55.0), clear: false };
    let Output::Text(text) = displays_value(&api, &set_args, false).unwrap() else { panic!("expected text") };
    assert_eq!(text, format!("{id}: 55\n"));

    let clear_api = FakeApi::new()
        .on("PUT", &format!("/api/v1/displays/{encoded}/value"), serde_json::json!({ "value": null }));
    let clear_args = DisplayValueArgs { id: id.into(), value: None, clear: true };
    let Output::Text(text) = displays_value(&clear_api, &clear_args, false).unwrap() else { panic!("expected text") };
    assert_eq!(text, format!("{id}: cleared\n"));
    assert_eq!(clear_api.calls()[0].2.as_deref(), Some(r#"{"value":null}"#));

    let nan_args = DisplayValueArgs { id: id.into(), value: Some(f32::NAN), clear: false };
    assert!(displays_value(&clear_api, &nan_args, false).is_err());
}

// --------------------------------------------------------------------------- peripherals

#[test]
fn peripherals_paths_percent_encode_ids() {
    let id = "pad:045e/02ea v1";
    assert_eq!(peripheral_path(id), "/api/v1/peripherals/pad%3A045e%2F02ea%20v1");
    assert_eq!(access_path(id), "/api/v1/peripherals/pad%3A045e%2F02ea%20v1/access");
    assert_eq!(read_path(id), "/api/v1/peripherals/pad%3A045e%2F02ea%20v1/read");
}

#[test]
fn peripherals_set_types_values_from_schema_and_forwards_refusals() {
    let id = "mouse:01";
    let encoded = "mouse%3A01";
    let detail = serde_json::json!({
        "schema": {
            "sections": [{
                "id": "dpi",
                "title": "DPI",
                "properties": [
                    { "key": "dpi-stage-1", "kind": { "type": "number", "min": 100.0, "max": 26000.0, "step": 100.0, "default": 800.0 } },
                    { "key": "angle-snap", "kind": { "type": "bool", "default": false } },
                    { "key": "mode", "kind": { "type": "choice", "options": ["low", "high"], "default": "low" } }
                ]
            }]
        }
    });
    let expected_reply = serde_json::json!({
        "angle-snap": { "type": "bool", "value": true },
        "dpi-stage-1": { "type": "number", "value": 1600.0 },
        "mode": { "type": "choice", "value": "high" }
    });
    let api = FakeApi::new()
        .on("GET", &format!("/api/v1/peripherals/{encoded}"), detail.clone())
        .on("PATCH", &format!("/api/v1/peripherals/{encoded}"), expected_reply.clone());

    let args = PeripheralSetArgs {
        id: id.into(),
        props: vec!["dpi-stage-1=1600".into(), "angle-snap=on".into(), "mode=HIGH".into()],
    };
    let Output::Text(text) = peripherals_set(&api, &args, false).unwrap() else { panic!("expected text") };
    assert!(text.contains("dpi-stage-1") && text.contains("1600") && text.contains("angle-snap"), "{text}");
    assert!(text.contains("on") && text.contains("high"), "{text}");

    let calls = api.calls();
    assert_eq!(calls[0].0, "GET");
    assert_eq!(calls[1].0, "PATCH");
    assert_eq!(calls[1].1, format!("/api/v1/peripherals/{encoded}"));
    let sent: serde_json::Value = serde_json::from_str(calls[1].2.as_deref().unwrap()).unwrap();
    assert_eq!(sent["dpi-stage-1"], serde_json::json!({ "type": "number", "value": 1600.0 }));
    assert_eq!(sent["angle-snap"], serde_json::json!({ "type": "bool", "value": true }));
    assert_eq!(sent["mode"], serde_json::json!({ "type": "choice", "value": "high" }));

    // Unknown property fails locally before PATCH.
    let bad = PeripheralSetArgs { id: id.into(), props: vec!["nope=1".into()] };
    assert!(peripherals_set(&api, &bad, false).unwrap_err().to_string().contains("not a property of this peripheral"));

    // Out-of-range fails locally.
    let bad_range = PeripheralSetArgs { id: id.into(), props: vec!["dpi-stage-1=50".into()] };
    assert!(peripherals_set(&api, &bad_range, false).unwrap_err().to_string().contains("outside"));

    // Daemon refusal (e.g. writes off) passes through whole.
    let refused = FakeApi::new()
        .on("GET", &format!("/api/v1/peripherals/{encoded}"), detail)
        .fail("PATCH", &format!("/api/v1/peripherals/{encoded}"), 422, "Changes are off for Fake Mouse. Turn on Change first.");
    let err = peripherals_set(&refused, &args, false).unwrap_err();
    assert!(err.to_string().contains("Changes are off for Fake Mouse. Turn on Change first."), "{err}");
}

#[test]
fn peripherals_read_prints_stage_and_progress() {
    let id = "mouse:01";
    let encoded = "mouse%3A01";
    let api = FakeApi::new()
        .on("GET", &format!("/api/v1/peripherals/{encoded}/read"), serde_json::json!({ "stage": "reading", "done": 3, "total": 10 }));
    let Output::Text(text) = peripherals_read(&api, id, false).unwrap() else { panic!("expected text") };
    assert_eq!(text, "mouse:01: reading (3/10)\n");

    let idle_api = FakeApi::new()
        .on("GET", &format!("/api/v1/peripherals/{encoded}/read"), serde_json::json!({ "stage": "idle", "done": 0, "total": 0 }));
    let Output::Text(text) = peripherals_read(&idle_api, id, false).unwrap() else { panic!("expected text") };
    assert_eq!(text, "mouse:01: idle\n");
    let Output::Json(json) = peripherals_read(&idle_api, id, true).unwrap() else { panic!("expected json") };
    assert_eq!(json["stage"], "idle");
}

// --------------------------------------------------------------------------- audio

fn sample_audio_sources() -> serde_json::Value {
    serde_json::json!({
        "endpoints": [
            { "id": "{0.0.0}.{out-1}", "flow": "render", "name": "Speakers", "is_default": true, "state": "active" },
            { "id": "{0.0.1}.{in-1}", "flow": "capture", "name": "Headset", "is_default": false, "state": "active" },
            { "id": "{0.0.0}.{out-2}", "flow": "render", "name": "Headset", "is_default": false, "state": "active" }
        ],
        "current": {
            "requested": { "kind": "follow_default" },
            "endpoint_id": "{0.0.0}.{out-1}",
            "name": "Speakers",
            "flow": "render",
            "fallback": null
        }
    })
}

#[test]
fn audio_list_and_set_default_or_id_or_name() {
    let sources = sample_audio_sources();
    let resolved_default = serde_json::json!({
        "requested": { "kind": "follow_default" },
        "endpoint_id": "{0.0.0}.{out-1}",
        "name": "Speakers",
        "flow": "render",
        "fallback": null
    });
    let resolved_speakers = serde_json::json!({
        "requested": { "kind": "endpoint", "id": "{0.0.0}.{out-1}", "flow": "render", "name_hint": "Speakers" },
        "endpoint_id": "{0.0.0}.{out-1}",
        "name": "Speakers",
        "flow": "render",
        "fallback": null
    });

    let api = FakeApi::new()
        .on("GET", "/api/v1/audio/sources", sources.clone())
        .on("PUT", "/api/v1/audio/source", resolved_default);
    let Output::Text(text) = audio_list(&api, false).unwrap() else { panic!("expected text") };
    assert!(text.contains("default -> Speakers (render)") && text.contains("Headset"), "{text}");

    let Output::Json(json) = audio_list(&api, true).unwrap() else { panic!("expected json") };
    assert_eq!(json, sources);

    // `default` sends follow_default without enumerating first.
    let default_api = FakeApi::new().on(
        "PUT",
        "/api/v1/audio/source",
        serde_json::json!({ "requested": { "kind": "follow_default" }, "endpoint_id": null, "name": null, "flow": null, "fallback": null }),
    );
    let Output::Text(text) = audio_set(&default_api, "default", false).unwrap() else { panic!("expected text") };
    assert!(text.contains("default"), "{text}");
    assert_eq!(default_api.calls().len(), 1);
    assert_eq!(default_api.calls()[0].2.as_deref(), Some(r#"{"kind":"follow_default"}"#));

    // Case-insensitive unique name populates id, flow, and name_hint from GET /audio/sources.
    let name_api = FakeApi::new()
        .on("GET", "/api/v1/audio/sources", sources.clone())
        .on("PUT", "/api/v1/audio/source", resolved_speakers.clone());
    let Output::Json(json) = audio_set(&name_api, "speakers", true).unwrap() else { panic!("expected json") };
    assert_eq!(json, resolved_speakers);
    let sent: serde_json::Value = serde_json::from_str(name_api.calls()[1].2.as_deref().unwrap()).unwrap();
    assert_eq!(sent["kind"], "endpoint");
    assert_eq!(sent["id"], "{0.0.0}.{out-1}");
    assert_eq!(sent["flow"], "render");
    assert_eq!(sent["name_hint"], "Speakers");

    // Exact id resolves even when name is ambiguous.
    let id_api = FakeApi::new()
        .on("GET", "/api/v1/audio/sources", sources.clone())
        .on("PUT", "/api/v1/audio/source", serde_json::json!({
            "requested": { "kind": "endpoint", "id": "{0.0.1}.{in-1}", "flow": "capture", "name_hint": "Headset" },
            "endpoint_id": "{0.0.1}.{in-1}",
            "name": "Headset",
            "flow": "capture",
            "fallback": null
        }));
    let Output::Text(text) = audio_set(&id_api, "{0.0.1}.{in-1}", false).unwrap() else { panic!("expected text") };
    assert!(text.contains("Headset (capture, {0.0.1}.{in-1})"), "{text}");

    // Ambiguous name refuses and lists matches.
    let err = audio_set(&name_api, "headset", false).unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("multiple audio endpoints match") && msg.contains("{0.0.1}.{in-1}") && msg.contains("{0.0.0}.{out-2}"), "{msg}");

    // Unknown name refuses cleanly.
    let err = audio_set(&name_api, "no-such-device", false).unwrap_err();
    assert!(err.to_string().contains("no audio endpoint matches"), "{err}");
}

/// #880: the saved device that is away is listed too. It says so, can still be picked, and does
/// not make its name ambiguous with the same device plugged in under a new id.
#[test]
fn audio_list_and_set_with_a_saved_device_that_is_away() {
    let gone = serde_json::json!({ "id": "old", "flow": "render", "name": "Headphones", "is_default": false, "state": "not_connected" });
    let new = serde_json::json!({ "id": "new", "flow": "render", "name": "Headphones", "is_default": false, "state": "active" });
    let resolved = serde_json::json!({ "requested": { "kind": "follow_default" }, "endpoint_id": null, "name": null, "flow": null, "fallback": null });
    let sent = |endpoints: serde_json::Value, target: &str| {
        let api = FakeApi::new()
            .on("GET", "/api/v1/audio/sources", serde_json::json!({ "current": resolved, "endpoints": endpoints }))
            .on("PUT", "/api/v1/audio/source", resolved.clone());
        let Output::Text(list) = audio_list(&api, false).unwrap() else { panic!("expected text") };
        assert!(list.contains("not connected") && list.contains("Headphones"), "{list}");
        audio_set(&api, target, false).unwrap();
        serde_json::from_str::<serde_json::Value>(api.calls().last().unwrap().2.as_deref().unwrap()).unwrap()
    };

    let only_gone = sent(serde_json::json!([gone]), "headphones");
    assert_eq!((only_gone["id"].as_str(), only_gone["name_hint"].as_str()), (Some("old"), Some("Headphones")));
    assert_eq!(sent(serde_json::json!([gone, new]), "Headphones")["id"], "new");
    assert_eq!(sent(serde_json::json!([gone, new]), "old")["id"], "old");
}

#[test]
fn audio_test_start_status_stop_and_expired_lease() {
    let api = FakeApi::new()
        .on("PUT", "/api/v1/audio/test", serde_json::json!({ "lease_id": "abc/1" }))
        .on(
            "GET",
            "/api/v1/audio/test?lease=abc%2F1",
            serde_json::json!({
                "status": "live",
                "source": { "requested": { "kind": "follow_default" }, "endpoint_id": "e1", "name": "Speakers", "flow": "render", "fallback": null },
                "sample_rate": 48000,
                "channels": 2,
                "bits_per_sample": 32,
                "format_tag": 3,
                "peak": 0.5,
                "peak_db": -6.0,
                "bands": [0.2, 0.4],
                "packets": 100,
                "silent_packets": 5
            }),
        )
        .on("DELETE", "/api/v1/audio/test?lease=abc%2F1", serde_json::json!({ "ok": true }));

    let Output::Text(text) = audio_test_start(&api, &AudioTestStartArgs { listen: true }, false).unwrap() else {
        panic!("expected text");
    };
    assert!(text.contains("abc/1") && text.contains("3 s"), "{text}");
    assert_eq!(api.calls()[0].2.as_deref(), Some(r#"{"listen":true}"#));

    let Output::Text(text) = audio_test_status(&api, "abc/1", false).unwrap() else { panic!("expected text") };
    assert!(text.contains("status   live") && text.contains("48000 Hz") && text.contains("-6.0 dBFS"), "{text}");

    let Output::Text(text) = audio_test_stop(&api, "abc/1", false).unwrap() else { panic!("expected text") };
    assert_eq!(text, "stopped abc/1\n");

    let expired = FakeApi::new().fail(
        "GET",
        "/api/v1/audio/test?lease=old",
        410,
        "the audio test lease is unknown or expired; take a new one",
    );
    let err = audio_test_status(&expired, "old", false).unwrap_err();
    assert!(err.to_string().contains("410") && err.to_string().contains("unknown or expired"), "{err}");
}

/// A fan speed takes no decimals. A display that has none configured, listed with its default
/// config, or one that showed a temperature with a decimal, moves to a fan without the person
/// having to know that rule. A display the list does not know at all is refused (#913).
#[test]
fn a_fan_source_drops_the_decimals_unless_a_number_is_named() {
    struct Listed(serde_json::Value, std::cell::RefCell<Vec<serde_json::Value>>);
    impl Api for Listed {
        fn call(&self, method: &str, _path: &str, body: Option<&str>) -> Result<serde_json::Value, CliError> {
            if method == "GET" {
                return Ok(self.0.clone());
            }
            let sent: serde_json::Value = serde_json::from_str(body.unwrap()).unwrap();
            self.1.borrow_mut().push(sent.clone());
            Ok(sent)
        }
    }
    let saved = serde_json::json!([{ "info": { "id": "a" }, "config": {
        "device": "a", "source": { "kind": "cpu_temp" }, "unit": "celsius", "decimals": 1, "blink_above": null
    }, "shown": null }]);
    for (listed, decimals, expected) in [
        (saved.clone(), None, Some(0)),
        (saved, Some(1), Some(1)),
    ] {
        let api = Listed(listed, Default::default());
        let args = DisplaySetArgs {
            id: "a".into(),
            source: Some("fan-rpm:sys1".into()),
            unit: None,
            decimals,
            blink_above: None,
        };
        displays_set(&api, &args, true).unwrap();
        assert_eq!(api.1.borrow()[0]["decimals"], expected.unwrap());
    }

    // Unlisted in a non-empty list: refused, and nothing is written. (An empty list right
    // after a start goes through instead; see displays_set_goes_through_when_the_display_list_is_empty.)
    let api = Listed(
        serde_json::json!([{ "info": { "id": "other" }, "config": {
            "device": "other", "source": { "kind": "cpu_temp" }, "unit": "celsius", "decimals": 1, "blink_above": null
        }, "shown": null }]),
        Default::default(),
    );
    let args = DisplaySetArgs {
        id: "a".into(),
        source: Some("fan-rpm:sys1".into()),
        unit: None,
        decimals: None,
        blink_above: None,
    };
    assert!(displays_set(&api, &args, true).is_err());
    assert!(api.1.borrow().is_empty());
}
