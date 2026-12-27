//! Tests for the app and settings commands: `app.rs`, `output status` and `diag bundle`.
//!
//! A recording fake `Api` answers from a script, so each test sees exactly what was sent and
//! what the person was shown. No daemon, no token, no bundle on disk: the local bundle path is
//! never invoked here.

use super::*;
use clap::Parser;
use std::collections::VecDeque;
use std::sync::Mutex;

/// An `Api` that records every call and answers from a script, in order.
struct Fake {
    calls: Mutex<Vec<(String, String, Option<String>)>>,
    script: Mutex<VecDeque<Result<serde_json::Value, CliError>>>,
}

impl Fake {
    fn scripted(answers: Vec<Result<serde_json::Value, CliError>>) -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            script: Mutex::new(answers.into()),
        }
    }

    fn calls(&self) -> Vec<(String, String, Option<String>)> {
        self.calls.lock().unwrap().clone()
    }
}

impl Api for Fake {
    fn call(&self, method: &str, path: &str, body: Option<&str>) -> Result<serde_json::Value, CliError> {
        self.calls
            .lock()
            .unwrap()
            .push((method.to_string(), path.to_string(), body.map(str::to_string)));
        self.script
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Ok(serde_json::json!({ "ok": true })))
    }
}

fn api_error(status: u16, message: &str) -> CliError {
    CliError::Api {
        status,
        message: message.to_string(),
        body: Some(serde_json::json!({ "error": "stale", "message": message })),
    }
}

/// The settings document the fake daemon holds, at rev 3.
fn settings_doc() -> serde_json::Value {
    serde_json::json!({
        "fps": 30, "black_on_lock": false, "on_quit": "black", "boot_color": null,
        "brightness": 80, "power": "running", "warmth": 6500, "rev": 3,
    })
}

fn set_args(pairs: &[&str]) -> SettingsSetArgs {
    SettingsSetArgs {
        pairs: pairs.iter().map(|p| p.to_string()).collect(),
        from: None,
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
        other => panic!("expected json, got {other:?}"),
    }
}

#[test]
fn the_new_commands_parse() {
    for words in [
        vec!["canvas-rgb", "settings", "show"],
        vec!["canvas-rgb", "settings", "set", "fps=45"],
        vec!["canvas-rgb", "settings", "set", "--from", "s.json"],
        vec!["canvas-rgb", "about"],
        vec!["canvas-rgb", "about", "--report"],
        vec!["canvas-rgb", "safe-start", "on"],
        vec!["canvas-rgb", "safe-start", "off"],
        vec!["canvas-rgb", "faults", "dismiss", "abc123"],
        vec!["canvas-rgb", "faults", "restore", "abc123"],
        vec!["canvas-rgb", "setup", "dismiss-zone-panel"],
        vec!["canvas-rgb", "setup", "complete"],
        vec!["canvas-rgb", "quit"],
        vec!["canvas-rgb", "output", "status"],
        vec!["canvas-rgb", "diag", "bundle"],
        vec!["canvas-rgb", "diag", "bundle", "--list"],
        vec!["canvas-rgb", "diag", "bundle", "--out", "b.zip"],
    ] {
        Cli::try_parse_from(&words).unwrap_or_else(|e| panic!("{words:?}: {e}"));
    }
    assert!(Cli::try_parse_from(["canvas-rgb", "safe-start", "maybe"]).is_err());
}

#[test]
fn settings_show_prints_rows_and_json_passes_the_answer_through() {
    let api = Fake::scripted(vec![Ok(settings_doc()), Ok(settings_doc())]);
    let text = text_of(settings_show(&api, false).unwrap());
    assert!(text.contains("fps"), "{text}");
    assert!(text.contains("30"), "{text}");
    assert!(text.contains("none"), "{text}");
    assert!(text.contains("rev"), "{text}");
    assert_eq!(json_of(settings_show(&api, true).unwrap()), settings_doc());
    let calls = api.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].0, "GET");
    assert_eq!(calls[0].1, canvas_proto::api::routes::SETTINGS);
    assert_eq!(calls[0].2, None);
}

#[test]
fn settings_set_sends_the_whole_document_with_the_rev_it_read() {
    let saved = serde_json::json!({ "fps": 45, "rev": 4 });
    let api = Fake::scripted(vec![Ok(settings_doc()), Ok(saved.clone())]);
    let args = set_args(&["fps=45", "black_on_lock=true", "power=paused", "on_quit=leave_last_frame", "boot_color=#ff1000", "warmth=3200"]);
    let text = text_of(settings_set(&api, &args, false).unwrap());
    assert!(text.contains("fps=45"), "{text}");
    let calls = api.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].0, "GET");
    assert_eq!(calls[1].0, "PUT");
    assert_eq!(calls[1].1, format!("{}?expected_rev=3", canvas_proto::api::routes::SETTINGS));
    let body: serde_json::Value =
        serde_json::from_str(calls[1].2.as_deref().expect("a body")).unwrap();
    assert_eq!(body["fps"], 45);
    assert_eq!(body["black_on_lock"], true);
    assert_eq!(body["power"], "paused");
    assert_eq!(body["on_quit"], "leave_last_frame");
    assert_eq!(body["boot_color"], "#ff1000");
    assert_eq!(body["warmth"], 3200);
    assert_eq!(body["brightness"], 80, "an unmentioned key keeps its read value");
}

#[test]
fn settings_set_json_prints_the_answer() {
    let saved = settings_doc();
    let api = Fake::scripted(vec![Ok(settings_doc()), Ok(saved.clone())]);
    let out = settings_set(&api, &set_args(&["brightness=50"]), true).unwrap();
    assert_eq!(json_of(out), saved);
}

#[test]
fn settings_set_refuses_an_unknown_key_before_anything_is_sent() {
    let api = Fake::scripted(vec![]);
    let error = settings_set(&api, &set_args(&["rev=9"]), false).unwrap_err();
    let message = error.to_string();
    assert!(message.contains("rev"), "{message}");
    assert!(message.contains("fps"), "the known keys are listed: {message}");
    assert!(message.contains("warmth"), "{message}");
    assert!(api.calls().is_empty(), "nothing was sent: {:?}", api.calls());

    let api = Fake::scripted(vec![]);
    let error = settings_set(&api, &set_args(&["nope=1"]), false).unwrap_err();
    assert!(error.to_string().contains("nope"), "{error}");
    assert!(api.calls().is_empty());
}

#[test]
fn settings_set_refuses_a_bad_value_before_anything_is_sent() {
    for pair in ["fps=many", "brightness=-1", "power=sideways", "on_quit=explode", "black_on_lock=maybe", "boot_color=zzz"] {
        let api = Fake::scripted(vec![]);
        let error = settings_set(&api, &set_args(&[pair]), false).unwrap_err();
        assert!(!error.to_string().is_empty(), "{pair}");
        assert!(api.calls().is_empty(), "{pair} sent something: {:?}", api.calls());
    }
}

#[test]
fn settings_set_refuses_no_pairs_and_both_forms() {
    let api = Fake::scripted(vec![]);
    assert!(settings_set(&api, &set_args(&[]), false).is_err());
    assert!(api.calls().is_empty());

    let api = Fake::scripted(vec![]);
    let both = SettingsSetArgs {
        pairs: vec!["fps=45".to_string()],
        from: Some("s.json".to_string()),
    };
    let error = settings_set(&api, &both, false).unwrap_err();
    assert!(error.to_string().contains("--from"), "{error}");
    assert!(api.calls().is_empty());
}

#[test]
fn settings_set_from_a_file_sends_the_file_with_its_own_rev() {
    let dir = std::env::temp_dir().join(format!("canvas-rgb-app-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("settings.json");
    let mut doc = settings_doc();
    doc["rev"] = serde_json::json!(7);
    doc["fps"] = serde_json::json!(50);
    std::fs::write(&file, doc.to_string()).unwrap();
    let api = Fake::scripted(vec![Ok(settings_doc()), Ok(doc.clone())]);
    let args = SettingsSetArgs {
        pairs: vec![],
        from: Some(file.display().to_string()),
    };
    let text = text_of(settings_set(&api, &args, false).unwrap());
    assert!(text.contains("settings.json"), "{text}");
    let calls = api.calls();
    assert_eq!(calls[1].1, format!("{}?expected_rev=7", canvas_proto::api::routes::SETTINGS));
    let body: serde_json::Value =
        serde_json::from_str(calls[1].2.as_deref().expect("a body")).unwrap();
    assert_eq!(body["fps"], 50);
    let _ = std::fs::remove_file(&file);
}

#[test]
fn settings_set_from_accepts_the_wrapped_show_output_and_falls_back_to_the_read_rev() {
    let dir = std::env::temp_dir().join(format!("canvas-rgb-app-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("wrapped.json");
    let inner = serde_json::json!({ "fps": 55, "brightness": 10 });
    std::fs::write(&file, serde_json::json!({ "settings": inner }).to_string()).unwrap();
    let api = Fake::scripted(vec![Ok(settings_doc()), Ok(settings_doc())]);
    let args = SettingsSetArgs {
        pairs: vec![],
        from: Some(file.display().to_string()),
    };
    settings_set(&api, &args, false).unwrap();
    let calls = api.calls();
    assert_eq!(calls[1].1, format!("{}?expected_rev=3", canvas_proto::api::routes::SETTINGS),
        "no rev in the file: the rev just read goes");
    let body: serde_json::Value =
        serde_json::from_str(calls[1].2.as_deref().expect("a body")).unwrap();
    assert_eq!(body["fps"], 55);
    let _ = std::fs::remove_file(&file);
}

#[test]
fn settings_set_from_a_missing_file_fails_before_anything_is_sent() {
    let api = Fake::scripted(vec![]);
    let args = SettingsSetArgs {
        pairs: vec![],
        from: Some("no-such-settings-file-831.json".to_string()),
    };
    let error = settings_set(&api, &args, false).unwrap_err();
    assert!(error.to_string().contains("no-such-settings-file-831.json"), "{error}");
    assert!(api.calls().is_empty());
}

#[test]
fn settings_set_passes_a_409_through_whole() {
    let api = Fake::scripted(vec![Ok(settings_doc()), Err(api_error(409, "settings changed since rev 3"))]);
    let error = settings_set(&api, &set_args(&["fps=45"]), false).unwrap_err();
    let message = error.to_string();
    assert!(message.contains("409"), "{message}");
    assert!(message.contains("settings changed since rev 3"), "{message}");
    assert_eq!(api.calls().len(), 2);
}

#[test]
fn about_prints_the_facts_and_the_report_prints_the_markdown() {
    let facts = serde_json::json!({
        "version": "0.22.0", "commit": "abc", "build_date": "2026-12-22",
        "os": "Windows 11", "service_version": "0.22.0", "last_exit": "clean",
    });
    let report = serde_json::json!({ "markdown": "# canvas-rgb report\n" });
    let api = Fake::scripted(vec![Ok(facts.clone()), Ok(report.clone()), Ok(report.clone())]);
    let bare = AboutArgs { report: false };
    let text = text_of(about(&api, &bare, false).unwrap());
    assert!(text.contains("0.22.0"), "{text}");
    assert!(text.contains("abc"), "{text}");
    assert_eq!(json_of(about(&api, &AboutArgs { report: true }, true).unwrap()), report);
    let text = text_of(about(&api, &AboutArgs { report: true }, false).unwrap());
    assert_eq!(text, "# canvas-rgb report\n");
    let calls = api.calls();
    assert_eq!(calls[0].1, canvas_proto::api::routes::ABOUT);
    assert_eq!(calls[1].1, canvas_proto::api::routes::ABOUT_REPORT);
}

#[test]
fn output_status_prints_power_brightness_and_warmth() {
    let state = serde_json::json!({ "power": "running", "brightness": 75, "warmth": 6500 });
    let api = Fake::scripted(vec![Ok(state.clone()), Ok(state.clone())]);
    let text = text_of(output_status(&api, false).unwrap());
    assert_eq!(text, "power      running\nbrightness 75\nwarmth     off\n", "6500 is the daemon's word for off");
    assert_eq!(json_of(output_status(&api, true).unwrap()), state);
    assert_eq!(api.calls()[0].0, "GET");
    assert_eq!(api.calls()[0].1, canvas_proto::api::routes::OUTPUT);

    let warm = serde_json::json!({ "power": "paused", "brightness": 5, "warmth": 3200 });
    let text = text_of(output_status(&Fake::scripted(vec![Ok(warm)]), false).unwrap());
    assert_eq!(text, "power      paused\nbrightness 5\nwarmth     3200 K\n");
}

#[test]
fn safe_start_sends_the_mode_and_reports_the_restart() {
    let api = Fake::scripted(vec![
        Ok(serde_json::json!({ "mode": "safe", "restarting": true })),
        Ok(serde_json::json!({ "mode": "normal", "restarting": false })),
    ]);
    let text = text_of(safe_start(&api, true, false).unwrap());
    assert!(text.contains("asked for safe start on") && text.contains("restarts"), "{text}");
    let text = text_of(safe_start(&api, false, false).unwrap());
    assert!(text.contains("already off"), "{text}");
    let calls = api.calls();
    assert_eq!(calls[0].0, "PUT");
    assert_eq!(calls[0].1, canvas_proto::api::routes::SAFE_START);
    assert_eq!(calls[0].2.as_deref(), Some("{\"mode\":\"safe\"}"));
    assert_eq!(calls[1].2.as_deref(), Some("{\"mode\":\"normal\"}"));
}

#[test]
fn faults_dismiss_and_restore_hit_the_keyed_path() {
    let api = Fake::scripted(vec![Ok(serde_json::json!({})), Ok(serde_json::json!({}))]);
    let text = text_of(faults_dismiss(&api, "a b/c", false).unwrap());
    assert!(text.contains("dismissed"), "{text}");
    assert_eq!(json_of(faults_restore(&api, "a b/c", true).unwrap()), serde_json::json!({}));
    let calls = api.calls();
    assert_eq!(calls[0].0, "POST");
    assert_eq!(calls[0].1, "/api/v1/faults/a%20b%2Fc/dismiss");
    assert_eq!(calls[1].0, "DELETE");
    assert_eq!(calls[1].1, "/api/v1/faults/a%20b%2Fc/dismiss");
}

#[test]
fn faults_pass_a_refusal_through() {
    let api = Fake::scripted(vec![Err(api_error(404, "That hardware note is not active"))]);
    let error = faults_dismiss(&api, "deadbeef", false).unwrap_err();
    assert!(error.to_string().contains("not active"), "{error}");
}

#[test]
fn setup_commands_post_to_their_routes() {
    let api = Fake::scripted(vec![Ok(serde_json::json!({})), Ok(serde_json::json!({}))]);
    assert!(text_of(setup_dismiss_zone_panel(&api, false).unwrap()).contains("zone panel"));
    assert!(text_of(setup_complete(&api, false).unwrap()).contains("onboarding"));
    let calls = api.calls();
    assert_eq!(calls[0].1, canvas_proto::api::routes::DISMISS_ZONE_PANEL);
    assert_eq!(calls[1].1, canvas_proto::api::routes::ONBOARDING_COMPLETE);
    assert_eq!(calls[0].0, "POST");
    assert_eq!(calls[1].0, "POST");
}

#[test]
fn quit_exit_zero_when_the_daemon_closes_as_it_answers() {
    let api = Fake::scripted(vec![
        Err(CliError::Other("connection reset".to_string())),
        Err(CliError::NotTrusted("canvas-rgb daemon not running".to_string())),
    ]);
    let text = text_of(quit(&api, false).unwrap());
    assert_eq!(text, "quitting\n");
    let calls = api.calls();
    assert_eq!(calls[0].0, "POST");
    assert_eq!(calls[0].1, canvas_proto::api::routes::QUIT);
    assert_eq!(calls[1].0, "GET");
    assert_eq!(calls[1].1, canvas_proto::api::routes::STATUS);
}

#[test]
fn quit_json_when_closed_is_the_quitting_document() {
    let api = Fake::scripted(vec![
        Err(CliError::Other("connection reset".to_string())),
        Err(CliError::NotRunning("http://127.0.0.1:9430".to_string())),
    ]);
    assert_eq!(json_of(quit(&api, true).unwrap()), serde_json::json!({ "quitting": true }));
}

#[test]
fn quit_passes_an_api_refusal_and_a_dead_token_problem_through() {
    let api = Fake::scripted(vec![Err(api_error(500, "boom"))]);
    let error = quit(&api, false).unwrap_err();
    assert!(error.to_string().contains("boom"), "{error}");
    assert_eq!(api.calls().len(), 1, "an API refusal is not retried as a closed connection");

    let api = Fake::scripted(vec![
        Err(CliError::Other("the API token at x does not exist".to_string())),
        Err(CliError::Other("the API token at x does not exist".to_string())),
    ]);
    let error = quit(&api, false).unwrap_err();
    assert!(error.to_string().contains("token"), "{error}");
}

#[test]
fn diag_bundle_list_asks_the_daemon_and_prints_the_files() {
    let list = serde_json::json!({
        "path": null,
        "files": [
            { "name": "config/config.toml", "bytes": 42 },
            { "name": "logs/canvas-rgbd.log", "bytes": 7 },
        ],
        "replaced": 0, "service_logs": null,
    });
    let api = Fake::scripted(vec![Ok(list.clone()), Ok(list.clone())]);
    let text = text_of(diag_bundle(&api, &None, true, false).unwrap());
    assert!(text.contains("config/config.toml"), "{text}");
    assert!(text.contains("42"), "{text}");
    assert_eq!(json_of(diag_bundle(&api, &None, true, true).unwrap()), list);
    assert_eq!(api.calls()[0].0, "GET");
    assert_eq!(api.calls()[0].1, canvas_proto::api::routes::DIAG_BUNDLE);
}

#[test]
fn diag_bundle_with_no_out_asks_the_daemon_to_write_it() {
    let written = serde_json::json!({ "path": "somewhere/bundle.zip", "files": [], "replaced": 2 });
    let api = Fake::scripted(vec![Ok(written.clone()), Ok(written.clone())]);
    let text = text_of(diag_bundle(&api, &None, false, false).unwrap());
    assert!(text.contains("somewhere/bundle.zip"), "{text}");
    assert_eq!(json_of(diag_bundle(&api, &None, false, true).unwrap()), written);
    assert_eq!(api.calls()[0].0, "POST");
}

#[test]
fn diag_bundle_a_daemon_refusal_is_an_error_not_a_fallback() {
    let api = Fake::scripted(vec![Err(api_error(500, "the disk is full"))]);
    let error = diag_bundle(&api, &None, false, false).unwrap_err();
    assert!(error.to_string().contains("disk is full"), "{error}");

    let api = Fake::scripted(vec![Err(CliError::NoAnswer("the daemon did not answer".to_string()))]);
    let error = diag_bundle(&api, &None, false, false).unwrap_err();
    assert!(error.to_string().contains("did not answer"), "{error}");
}

#[test]
fn diag_bundle_list_and_out_is_refused_locally() {
    let api = Fake::scripted(vec![]);
    let error = diag_bundle(&api, &Some("b.zip".to_string()), true, false).unwrap_err();
    assert!(error.to_string().contains("--list"), "{error}");
    assert!(api.calls().is_empty());
}

#[test]
fn diag_bundle_list_falls_back_locally_when_daemon_is_down() {
    let fake_list = || canvas_proto::api::DiagBundle {
        path: None,
        files: vec![canvas_proto::api::DiagFile {
            name: "config/lights.json".to_string(),
            bytes: 12,
        }],
        replaced: 0,
        service_logs: None,
    };
    for err in [
        CliError::NotRunning("no daemon".to_string()),
        CliError::NotTrusted("untrusted listener".to_string()),
    ] {
        let api = Fake::scripted(vec![Err(err)]);
        let answer = json_of(diag_bundle_with_local_list(&api, &None, true, true, fake_list).unwrap());
        assert_eq!(answer["files"][0]["name"], "config/lights.json", "{answer}");
    }
}

#[test]
fn diag_bundle_list_a_daemon_refusal_is_an_error_not_a_fallback() {
    let called = std::cell::Cell::new(false);
    let api = Fake::scripted(vec![Err(api_error(500, "the disk is full"))]);
    let error = diag_bundle_with_local_list(&api, &None, true, false, || {
        called.set(true);
        canvas_proto::api::DiagBundle { path: None, files: vec![], replaced: 0, service_logs: None }
    })
    .unwrap_err();
    assert!(error.to_string().contains("disk is full"), "{error}");
    assert!(!called.get(), "must not fall back on an active refusal");

    let api = Fake::scripted(vec![Err(CliError::NoAnswer("the daemon did not answer".to_string()))]);
    let error = diag_bundle_with_local_list(&api, &None, true, false, || {
        called.set(true);
        canvas_proto::api::DiagBundle { path: None, files: vec![], replaced: 0, service_logs: None }
    })
    .unwrap_err();
    assert!(error.to_string().contains("did not answer"), "{error}");
    assert!(!called.get(), "must not fall back on NoAnswer");
}

#[test]
fn run_dispatchers_reach_every_new_command() {
    let api = Fake::scripted(vec![
        Ok(settings_doc()),
        Ok(serde_json::json!({})),
        Ok(serde_json::json!({})),
        Ok(serde_json::json!({})),
    ]);
    run_settings(&api, &SettingsCommand::Show, false).unwrap();
    run_faults(&api, &FaultsCommand::Dismiss { key: "k".to_string() }, false).unwrap();
    run_setup(&api, &SetupCommand::Complete, false).unwrap();
    run_output(&api, &OutputCommand::Status, false).unwrap();
    assert_eq!(api.calls().len(), 4);
}
