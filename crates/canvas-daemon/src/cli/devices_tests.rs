//! `devices identify|zone|white-balance` and `lights edit|delete|flash` (#831).

use super::*;
use std::sync::Mutex;

/// An API that records what it was asked for and answers with one fixed value (or refuses).
struct DevicesRecordingApi {
    answer: serde_json::Value,
    refuse: bool,
    calls: Mutex<Vec<(String, String, Option<String>)>>,
}

impl DevicesRecordingApi {
    fn new(answer: serde_json::Value) -> Self {
        Self { answer, refuse: false, calls: Mutex::new(Vec::new()) }
    }

    fn calls(&self) -> Vec<(String, String, Option<String>)> {
        self.calls.lock().unwrap().clone()
    }
}

impl Api for DevicesRecordingApi {
    fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<&str>,
    ) -> Result<serde_json::Value, CliError> {
        self.calls
            .lock()
            .unwrap()
            .push((method.to_string(), path.to_string(), body.map(str::to_string)));
        if self.refuse {
            return Err(CliError::Api {
                status: 422,
                message: "the daemon refused it".to_string(),
                body: None,
            });
        }
        Ok(self.answer.clone())
    }
}

/// An API that answers each route from a table, for the white-balance known-device checks (#913 review).
struct RoutedDevicesApi {
    answers: std::collections::BTreeMap<String, serde_json::Value>,
    calls: Mutex<Vec<(String, String, Option<String>)>>,
}

impl RoutedDevicesApi {
    fn new() -> Self {
        Self { answers: std::collections::BTreeMap::new(), calls: Mutex::new(Vec::new()) }
    }

    fn on(mut self, method: &str, path: &str, value: serde_json::Value) -> Self {
        self.answers.insert(format!("{method} {path}"), value);
        self
    }

    fn calls(&self) -> Vec<(String, String, Option<String>)> {
        self.calls.lock().unwrap().clone()
    }
}

impl Api for RoutedDevicesApi {
    fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<&str>,
    ) -> Result<serde_json::Value, CliError> {
        self.calls
            .lock()
            .unwrap()
            .push((method.to_string(), path.to_string(), body.map(str::to_string)));
        let key = format!("{method} {path}");
        self.answers
            .get(&key)
            .cloned()
            .ok_or_else(|| CliError::Other(format!("unexpected call: {key}")))
    }
}

/// #913 review: a device with a saved light is known even while unplugged, so setting its
/// white balance writes; the saved lights list is the evidence, not the held device list.
#[test]
fn white_balance_set_accepts_a_device_known_from_a_saved_light() {
    let api = RoutedDevicesApi::new()
        .on("GET", canvas_proto::api::routes::DEVICES, serde_json::json!({"devices": [{"id": "other"}]}))
        .on(
            "GET",
            canvas_proto::api::routes::LIGHTS,
            serde_json::json!({"lights": [{"light": {"id": "l1", "device_id": "dev1"}, "led_count": 0, "connected": false, "label": "dev1"}]}),
        )
        .on("GET", canvas_proto::api::routes::WHITE_BALANCE, serde_json::json!({"devices": {}}))
        .on(
            "PUT",
            "/api/v1/devices/dev1/white-balance",
            serde_json::json!({"devices": {"dev1": {"red": 0.5, "green": 1.0, "blue": 0.25}}}),
        );
    let text = text_of(devices_white_balance_set(&api, "dev1", 0.5, 1.0, 0.25, false).unwrap());
    assert_eq!(text, "dev1: red 0.5 green 1 blue 0.25\n");
    assert!(api.calls().iter().any(|(method, _, _)| method == "PUT"), "the write went through");
}

/// #913 review: while the daemon is still starting (or OpenRGB is not connected) the held
/// device list is empty and nothing can be judged, so the write goes through as it did before.
#[test]
fn white_balance_set_goes_through_when_the_device_list_is_empty() {
    let api = RoutedDevicesApi::new()
        .on("GET", canvas_proto::api::routes::DEVICES, serde_json::json!({"devices": []}))
        .on(
            "PUT",
            "/api/v1/devices/dev1/white-balance",
            serde_json::json!({"devices": {"dev1": {"red": 0.5, "green": 1.0, "blue": 0.25}}}),
        );
    text_of(devices_white_balance_set(&api, "dev1", 0.5, 1.0, 0.25, false).unwrap());
    assert!(api.calls().iter().any(|(method, _, _)| method == "PUT"), "the write went through");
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
    let cli = Cli::try_parse_from([
        "canvas-rgb", "devices", "identify", "dev 1", "--zone", "2", "--led", "5", "--count", "3",
    ])
    .unwrap();
    assert!(matches!(
        cli.command,
        Command::Devices(DevicesCommand::Identify { zone: Some(2), led: Some(5), count: Some(3), stop: false, .. })
    ));

    let cli = Cli::try_parse_from(["canvas-rgb", "devices", "identify", "dev1", "--stop"]).unwrap();
    assert!(matches!(
        cli.command,
        Command::Devices(DevicesCommand::Identify { stop: true, .. })
    ));

    let cli = Cli::try_parse_from(["canvas-rgb", "devices", "zone", "dev1", "1", "--leds", "42"]).unwrap();
    assert!(matches!(
        cli.command,
        Command::Devices(DevicesCommand::Zone { zone: 1, leds: 42, .. })
    ));

    let cli = Cli::try_parse_from(["canvas-rgb", "devices", "white-balance", "list"]).unwrap();
    assert!(matches!(
        cli.command,
        Command::Devices(DevicesCommand::WhiteBalance(WhiteBalanceCommand::List))
    ));

    let cli = Cli::try_parse_from([
        "canvas-rgb", "devices", "white-balance", "set", "dev1", "--red", "0.5", "--green", "1",
        "--blue", "0.25",
    ])
    .unwrap();
    assert!(matches!(
        cli.command,
        Command::Devices(DevicesCommand::WhiteBalance(WhiteBalanceCommand::Set { red, green, blue, .. }))
            if (red, green, blue) == (0.5, 1.0, 0.25)
    ));

    let cli = Cli::try_parse_from(["canvas-rgb", "devices", "white-balance", "clear", "dev1"]).unwrap();
    assert!(matches!(
        cli.command,
        Command::Devices(DevicesCommand::WhiteBalance(WhiteBalanceCommand::Clear { .. }))
    ));

    let cli = Cli::try_parse_from([
        "canvas-rgb", "lights", "edit", "l1", "--name", "Desk", "--arrangement", "ring",
        "--reversed", "on", "--first-led", "3",
    ])
    .unwrap();
    assert!(matches!(
        cli.command,
        Command::Lights(LightsCommand::Edit(args))
            if args.arrangement == Some(ArrangementArg::Ring)
                && args.reversed == Some(Switch::On)
                && args.first_led == Some(3)
    ));

    let cli = Cli::try_parse_from(["canvas-rgb", "lights", "edit", "l1", "--clear-name"]).unwrap();
    assert!(matches!(
        cli.command,
        Command::Lights(LightsCommand::Edit(args)) if args.clear_name
    ));

    let cli = Cli::try_parse_from(["canvas-rgb", "lights", "delete", "l1"]).unwrap();
    assert!(matches!(cli.command, Command::Lights(LightsCommand::Delete { .. })));

    let cli = Cli::try_parse_from(["canvas-rgb", "lights", "flash", "l1", "l2"]).unwrap();
    assert!(matches!(
        cli.command,
        Command::Lights(LightsCommand::Flash { ids, stop: false }) if ids == ["l1", "l2"]
    ));

    let cli = Cli::try_parse_from(["canvas-rgb", "lights", "flash", "--stop"]).unwrap();
    assert!(matches!(
        cli.command,
        Command::Lights(LightsCommand::Flash { stop: true, .. })
    ));

    assert!(Cli::try_parse_from(["canvas-rgb", "lights", "edit", "l1", "--kind", "ring"]).is_err());
}

#[test]
fn identify_sends_the_zone_led_and_count_and_prints_it() {
    let api = DevicesRecordingApi::new(serde_json::json!({"ok": true}));
    let text = text_of(devices_identify(&api, "dev 1#x", Some(2), Some(5), Some(3), false, false).unwrap());
    assert_eq!(text, "dev 1#x: identifying zone 2 LED 5 (3 LED(s))\n");
    let calls = api.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "POST");
    assert_eq!(calls[0].1, "/api/v1/devices/dev%201%23x/identify");
    assert_eq!(body_of(&calls[0]), serde_json::json!({"zone": 2, "led": 5, "count": 3, "stop": false}));

    // `--json` prints the API's answer unchanged.
    let api = DevicesRecordingApi::new(serde_json::json!({"ok": true}));
    let Output::Json(answer) = devices_identify(&api, "dev1", Some(0), Some(0), None, false, true).unwrap() else {
        panic!("the output is JSON");
    };
    assert_eq!(answer, serde_json::json!({"ok": true}));
    assert_eq!(body_of(&api.calls()[0]), serde_json::json!({"zone": 0, "led": 0, "stop": false}));
}

#[test]
fn identify_stop_and_the_meaningless_combinations() {
    let api = DevicesRecordingApi::new(serde_json::json!({"ok": true}));
    let text = text_of(devices_identify(&api, "dev1", None, None, None, true, false).unwrap());
    assert_eq!(text, "dev1: identify stopped\n");
    assert_eq!(body_of(&api.calls()[0]), serde_json::json!({"zone": 0, "led": 0, "stop": true}));

    for (zone, led, count, stop) in [
        (Some(0), None, None, false),
        (None, Some(0), None, false),
        (Some(0), Some(0), None, true),
        (None, None, Some(2), true),
    ] {
        let api = DevicesRecordingApi::new(serde_json::json!({"ok": true}));
        let error = devices_identify(&api, "dev1", zone, led, count, stop, false).unwrap_err();
        assert!(api.calls().is_empty(), "nothing is sent for ({zone:?}, {led:?}, {count:?}, {stop}): {error}");
    }
}

#[test]
fn zone_sends_the_led_count_and_prints_the_answer() {
    let api = DevicesRecordingApi::new(
        serde_json::json!({"ok": true, "device_id": "dev1", "zone": 1, "led_count": 42}),
    );
    let text = text_of(devices_zone(&api, "dev1", 1, 42, false).unwrap());
    assert_eq!(text, "dev1 zone 1: 42 LEDs\n");
    let calls = api.calls();
    assert_eq!((calls[0].0.as_str(), calls[0].1.as_str()), ("PATCH", "/api/v1/devices/dev1/zones/1"));
    assert_eq!(body_of(&calls[0]), serde_json::json!({"led_count": 42}));

    let api = DevicesRecordingApi::new(
        serde_json::json!({"ok": true, "device_id": "dev1", "zone": 1, "led_count": 42}),
    );
    let Output::Json(answer) = devices_zone(&api, "dev1", 1, 42, true).unwrap() else {
        panic!("the output is JSON");
    };
    assert_eq!(answer["led_count"], 42);
}

#[test]
fn a_refusal_from_the_daemon_passes_through_whole() {
    let mut api = DevicesRecordingApi::new(serde_json::Value::Null);
    api.refuse = true;
    let error = devices_zone(&api, "dev1", 1, 42, false).unwrap_err();
    assert_eq!(error.to_string(), "the API returned 422: the daemon refused it");
    assert_eq!(error.exit_code(), 1);
}

#[test]
fn white_balance_list_set_and_clear() {
    let both = serde_json::json!({"devices": {
        "dev1": {"red": 0.5, "green": 1.0, "blue": 0.25},
        "dev2": {"red": 1.0, "green": 0.75, "blue": 1.0},
    }});
    let api = DevicesRecordingApi::new(both.clone());
    let text = text_of(devices_white_balance_list(&api, false).unwrap());
    assert_eq!(text, "dev1: red 0.5 green 1 blue 0.25\ndev2: red 1 green 0.75 blue 1\n");
    assert_eq!(api.calls()[0].0, "GET");
    assert_eq!(api.calls()[0].1, canvas_proto::api::routes::WHITE_BALANCE);

    // No entry: every device is neutral.
    let api = DevicesRecordingApi::new(serde_json::json!({"devices": {}}));
    assert_eq!(
        text_of(devices_white_balance_list(&api, false).unwrap()),
        "no white balances: every device is neutral\n"
    );

    // Set: the gains go up whole; an out-of-range gain is the daemon's refusal to pass through.
    // The device is known from the saved balances this fake answers, so the write follows the
    // two list reads that check it (#913).
    let api = DevicesRecordingApi::new(both.clone());
    let text = text_of(devices_white_balance_set(&api, "dev1", 0.5, 1.0, 0.25, false).unwrap());
    assert_eq!(text, "dev1: red 0.5 green 1 blue 0.25\n");
    let calls = api.calls();
    let write = calls.iter().find(|(method, _, _)| method == "PUT").expect("one write");
    assert_eq!((write.0.as_str(), write.1.as_str()), ("PUT", "/api/v1/devices/dev1/white-balance"));
    assert_eq!(body_of(write), serde_json::json!({"red": 0.5, "green": 1.0, "blue": 0.25}));

    let api = DevicesRecordingApi::new(serde_json::json!({"devices": {}}));
    let text = text_of(devices_white_balance_set(&api, "dev1", 1.0, 1.0, 1.0, false).unwrap());
    assert_eq!(text, "dev1: neutral (red 1, green 1, blue 1)\n");

    // Clear: a DELETE with no body; the device reads back neutral.
    let api = DevicesRecordingApi::new(serde_json::json!({"devices": {}}));
    let Output::Json(answer) = devices_white_balance_clear(&api, "dev1", true).unwrap() else {
        panic!("the output is JSON");
    };
    assert_eq!(answer, serde_json::json!({"devices": {}}));
    let calls = api.calls();
    assert_eq!((calls[0].0.as_str(), calls[0].1.as_str()), ("DELETE", "/api/v1/devices/dev1/white-balance"));
    assert!(calls[0].2.is_none());
}

#[test]
fn white_balance_set_refuses_non_finite_and_out_of_range_gains_without_sending() {
    for (red, green, blue, channel) in [
        (f32::NAN, 1.0, 1.0, "--red"),
        (1.0, f32::INFINITY, 1.0, "--green"),
        (1.0, 1.0, f32::NEG_INFINITY, "--blue"),
        (-0.1, 1.0, 1.0, "--red"),
        (1.0, 1.5, 1.0, "--green"),
    ] {
        let api = DevicesRecordingApi::new(serde_json::json!({"devices": {}}));
        let err = devices_white_balance_set(&api, "dev1", red, green, blue, false)
            .unwrap_err()
            .to_string();
        assert!(err.contains(channel), "{err}");
        assert!(err.contains("0 to 1"), "{err}");
        assert!(api.calls().is_empty(), "must not send invalid gains: {:?}", api.calls());
    }
}

fn a_light_view() -> serde_json::Value {
    serde_json::json!({
        "light": {"id": "l1", "name": "Desk strip"},
        "led_count": 12,
        "connected": true,
        "label": "Desk strip",
    })
}

fn edit(
    name: Option<&str>,
    clear_name: bool,
    arrangement: Option<ArrangementArg>,
    reversed: Option<Switch>,
    first_led: Option<u32>,
) -> LightEditArgs {
    LightEditArgs {
        id: "l1".to_string(),
        name: name.map(str::to_string),
        clear_name,
        kind: None,
        arrangement,
        reversed,
        first_led,
    }
}

/// The kind goes out alone: the daemon sets the shape that goes with it (#845).
#[test]
fn lights_edit_sends_the_kind() {
    for (word, sent) in [("fan", "fan"), ("strip", "strip"), ("other", "other")] {
        let cli = Cli::try_parse_from(["canvas-rgb", "lights", "edit", "l1", "--kind", word]).unwrap();
        let Command::Lights(LightsCommand::Edit(args)) = &cli.command else { panic!("lights edit") };
        let api = DevicesRecordingApi::new(a_light_view());
        lights_edit(&api, args, false).unwrap();
        let calls = api.calls();
        assert_eq!(calls.len(), 1);
        let body: serde_json::Value = serde_json::from_str(calls[0].2.as_deref().unwrap()).unwrap();
        assert_eq!(body, serde_json::json!({ "kind": sent }));
    }
}

#[test]
fn lights_edit_sends_only_the_given_fields() {
    let api = DevicesRecordingApi::new(a_light_view());
    let text = text_of(
        lights_edit(&api, &edit(Some("Desk"), false, Some(ArrangementArg::Ring), Some(Switch::On), Some(3)), false)
            .unwrap(),
    );
    assert_eq!(text, "l1: Desk strip (12 LEDs, connected yes)\n");
    let calls = api.calls();
    assert_eq!((calls[0].0.as_str(), calls[0].1.as_str()), ("PATCH", "/api/v1/lights/l1"));
    assert_eq!(
        body_of(&calls[0]),
        serde_json::json!({"name": "Desk", "arrangement": "ring", "reversed": true, "first_led": 3})
    );

    // Clearing the name sends an explicit null; the other fields stay out.
    let api = DevicesRecordingApi::new(a_light_view());
    lights_edit(&api, &edit(None, true, None, None, None), false).unwrap();
    assert_eq!(body_of(&api.calls()[0]), serde_json::json!({"name": null}));

    // `--json` prints the view unchanged.
    let api = DevicesRecordingApi::new(a_light_view());
    let Output::Json(answer) =
        lights_edit(&api, &edit(None, false, None, Some(Switch::Off), None), true).unwrap()
    else {
        panic!("the output is JSON");
    };
    assert_eq!(answer, a_light_view());
    assert_eq!(body_of(&api.calls()[0]), serde_json::json!({"reversed": false}));
}

#[test]
fn lights_edit_with_no_flag_refuses_and_sends_nothing() {
    let api = DevicesRecordingApi::new(a_light_view());
    let error = lights_edit(&api, &edit(None, false, None, None, None), false).unwrap_err();
    assert!(error.to_string().contains("nothing to change"), "{error}");
    assert!(api.calls().is_empty());

    let api = DevicesRecordingApi::new(a_light_view());
    let error = lights_edit(&api, &edit(Some("Desk"), true, None, None, None), false).unwrap_err();
    assert!(error.to_string().contains("not both"), "{error}");
    assert!(api.calls().is_empty());
}

#[test]
fn lights_delete_prints_the_groups_it_emptied() {
    let answer = serde_json::json!({
        "ok": true,
        "id": "l1",
        "emptied_groups": [
            {"scene_id": "gaming", "group_id": "g1", "name": "Desk"},
            {"scene_id": "movie", "group_id": "g2", "name": "Wall"},
        ],
    });
    let api = DevicesRecordingApi::new(answer.clone());
    let text = text_of(lights_delete(&api, "l1", false).unwrap());
    assert_eq!(text, "l1 deleted\nemptied group Desk (gaming/g1)\nemptied group Wall (movie/g2)\n");
    let calls = api.calls();
    assert_eq!((calls[0].0.as_str(), calls[0].1.as_str()), ("DELETE", "/api/v1/lights/l1"));
    assert!(calls[0].2.is_none());

    let api = DevicesRecordingApi::new(answer);
    let Output::Json(got) = lights_delete(&api, "l1", true).unwrap() else {
        panic!("the output is JSON");
    };
    assert_eq!(got["emptied_groups"][0]["name"], "Desk");
}

#[test]
fn lights_flash_sends_the_ids_or_the_stop() {
    let api = DevicesRecordingApi::new(serde_json::json!({"ok": true}));
    let text = text_of(lights_flash(&api, &["l1".to_string(), "l2".to_string()], false, false).unwrap());
    assert_eq!(text, "flashing 2 light(s): l1, l2\n");
    let calls = api.calls();
    assert_eq!((calls[0].0.as_str(), calls[0].1.as_str()), ("POST", "/api/v1/lights/flash"));
    assert_eq!(body_of(&calls[0]), serde_json::json!({"lights": ["l1", "l2"], "stop": false}));

    let api = DevicesRecordingApi::new(serde_json::json!({"ok": true}));
    assert_eq!(text_of(lights_flash(&api, &[], true, false).unwrap()), "flash stopped\n");
    assert_eq!(body_of(&api.calls()[0]), serde_json::json!({"lights": [], "stop": true}));

    for (ids, stop) in [(Vec::new(), false), (vec!["l1".to_string()], true)] {
        let api = DevicesRecordingApi::new(serde_json::json!({"ok": true}));
        let error = lights_flash(&api, &ids, stop, false).unwrap_err();
        assert!(api.calls().is_empty(), "nothing is sent: {error}");
    }
}
