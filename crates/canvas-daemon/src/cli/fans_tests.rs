//! `canvas-rgb fans ...` (#831), against a fake API. `tests/cli_fans.rs` runs the same commands
//! against the daemon's own routes.

use super::tests::TempHome;
use super::*;
use clap::Parser;
use serde_json::{json, Value};

type Reply = Result<Value, (u16, Value)>;
type Sent = (String, String, Option<String>);
type Script = Box<dyn Fn(&str, &str) -> Reply>;

/// Answers from a script and records what was sent.
struct Fake {
    reply: Script,
    sent: std::sync::Mutex<Vec<Sent>>,
}

impl Fake {
    fn new(reply: impl Fn(&str, &str) -> Reply + 'static) -> Self {
        Self { reply: Box::new(reply), sent: Default::default() }
    }

    fn sent(&self) -> Vec<Sent> {
        self.sent.lock().unwrap().clone()
    }

    /// The writes, as `METHOD path`.
    fn writes(&self) -> Vec<String> {
        self.sent().iter().filter(|s| s.0 != "GET").map(|s| format!("{} {}", s.0, s.1)).collect()
    }

    fn body(&self, at: usize) -> Value {
        serde_json::from_str(self.sent()[at].2.as_deref().expect("a body")).expect("the body is JSON")
    }
}

impl Api for Fake {
    fn call(&self, method: &str, path: &str, body: Option<&str>) -> Result<Value, CliError> {
        self.sent.lock().unwrap().push((method.into(), path.into(), body.map(str::to_string)));
        (self.reply)(method, path).map_err(|(status, body)| CliError::Api {
            status,
            message: body["message"].as_str().unwrap_or_default().to_string(),
            body: Some(body),
        })
    }
}

fn refusal(status: u16, error: &str, message: &str) -> Reply {
    Err((status, json!({ "error": error, "message": message })))
}

/// Parses a `fans` command line and runs it.
fn run(api: &dyn Api, line: &[&str]) -> Result<Output, CliError> {
    let cli = Cli::try_parse_from(["canvas-rgb", "fans"].iter().chain(line)).unwrap_or_else(|e| panic!("{line:?}: {e}"));
    let Command::Fans(command) = &cli.command else { panic!("a fans command") };
    run_fans(api, command, cli.json)
}

fn text(api: &dyn Api, line: &[&str]) -> String {
    match run(api, line) {
        Ok(Output::Text(text)) => text,
        other => panic!("{line:?}: expected text, got {other:?}"),
    }
}

fn parses(line: &[&str]) -> bool {
    Cli::try_parse_from(["canvas-rgb", "fans"].iter().chain(line)).is_ok()
}

#[test]
fn the_fan_commands_parse_and_refuse_what_means_nothing() {
    for good in [
        &["profile"][..],
        &["profile", "Quiet"],
        &["set", "sys_fan1", "--bios"],
        &["set", "sys_fan1", "--fixed", "5"],
        &["set", "sys_fan1", "--curve", "cpu"],
        &["set", "sys_fan1", "--curve", "board:VRM MOS", "--point", "-5:30", "--point", "70:100"],
        &["profile-show", "Night"],
        &["profile-save", "Night"],
        &["profile-save", "Night", "--from", "f.json", "--run", "r"],
        &["profile-delete", "Night", "--run", "r", "--dry-run"],
        &["hot"],
        &["hot", "--cpu", "70", "--gpu", "auto", "--board", "-1"],
        &["availability", "sys_fan1", "shown"],
        &["availability", "sys_fan1", "hidden"],
        &["availability", "sys_fan1", "auto"],
    ] {
        assert!(parses(good), "{good:?}");
    }
    for bad in [
        &["set", "sys_fan1"][..],
        &["set", "sys_fan1", "--bios", "--fixed", "40"],
        &["set", "sys_fan1", "--fixed", "40", "--curve", "cpu"],
        &["set", "sys_fan1", "--fixed", "40", "--point", "30:30"],
        &["set", "sys_fan1", "--curve", "water"],
        &["set", "sys_fan1", "--curve", "board:"],
        &["set", "sys_fan1", "--curve", "cpu", "--point", "30"],
        // JSON has no NaN: it would arrive as null, which `fans hot` reads as automatic.
        &["set", "sys_fan1", "--curve", "cpu", "--point", "nan:30"],
        &["hot", "--cpu", "nan"],
        &["hot", "--cpu", "inf"],
        &["profile-delete", "Night"],
        &["availability", "sys_fan1", "maybe"],
    ] {
        assert!(!parses(bad), "{bad:?}");
    }
}

#[test]
fn set_sends_the_mode_asked_for_and_names_the_profile_it_changed() {
    let api = Fake::new(|method, _| Ok(if method == "GET" { json!({ "name": "Night" }) } else { json!({ "ok": true }) }));
    let said = text(&api, &["set", "sys_fan1", "--fixed", "5"]);
    assert_eq!(said, "sys_fan1 is fixed 5%, saved in the fan profile Night\n", "a value below the floor goes out as asked");
    assert_eq!(api.sent()[0].0, "PATCH");
    assert_eq!(api.sent()[0].1, "/api/v1/fans/headers/sys_fan1");
    assert_eq!(api.body(0), json!({ "mode": "fixed", "percent": 5 }));
    assert_eq!(api.sent()[1].1, "/api/v1/fans/profile");

    let said = text(&api, &["set", "a/b", "--bios"]);
    assert_eq!(said, "a/b is BIOS, saved in the fan profile Night\n");
    assert_eq!(api.sent()[2].1, "/api/v1/fans/headers/a%2Fb");
    assert_eq!(api.body(2), json!({ "mode": "bios" }));

    let said = text(&api, &["set", "sys_fan1", "--curve", "board:VRM MOS", "--point", "70:40", "--point", "30:90"]);
    assert_eq!(said, "sys_fan1 is curve (2 points), saved in the fan profile Night\n");
    assert_eq!(
        api.body(4),
        json!({ "mode": "curve", "source": { "type": "board", "name": "VRM MOS" },
                "points": [{ "temp_c": 70.0, "percent": 40 }, { "temp_c": 30.0, "percent": 90 }] }),
        "the name keeps its case and the points their order"
    );
}

#[test]
fn set_with_json_prints_the_answer_unchanged_and_a_refusal_ends_it() {
    let answer = json!({ "ok": true, "header": "sys_fan1", "mode": { "mode": "bios" } });
    let copy = answer.clone();
    let api = Fake::new(move |_, _| Ok(copy.clone()));
    assert_eq!(run(&api, &["set", "sys_fan1", "--bios", "--json"]).unwrap(), Output::Json(answer));
    assert_eq!(api.sent().len(), 1);

    let api = Fake::new(|_, _| refusal(422, "validation", "sys_fan1: 5% is below the floor of 20%"));
    let error = run(&api, &["set", "sys_fan1", "--fixed", "5"]).unwrap_err();
    assert_eq!(error.to_string(), "the API returned 422: sys_fan1: 5% is below the floor of 20%");
    assert_eq!(error.exit_code(), 1);
    assert_eq!(api.sent().len(), 1, "nothing is read after a refusal");

    let api = Fake::new(|method, _| if method == "GET" { refusal(503, "service_unavailable", "gone") } else { Ok(Value::Null) });
    let said = text(&api, &["set", "sys_fan1", "--bios"]);
    assert!(said.starts_with("sys_fan1 is BIOS, saved in the active fan profile (its name could not be read:"), "{said}");
}

#[test]
fn profile_with_no_name_reads_and_with_a_name_switches_as_before() {
    let api = Fake::new(|_, _| Ok(json!({ "name": "Quiet" })));
    assert_eq!(text(&api, &["profile"]), "the fan profile is Quiet\n");
    assert_eq!(run(&api, &["profile", "--json"]).unwrap(), Output::Json(json!({ "name": "Quiet" })));
    assert!(api.writes().is_empty());

    assert_eq!(text(&api, &["profile", "Quiet"]), "the fan profile is Quiet\n");
    let last = api.sent().pop().unwrap();
    assert_eq!(last, ("PATCH".into(), "/api/v1/fans/profile".into(), Some(r#"{"name":"Quiet"}"#.into())));
}

fn hot_status(cpu_set: bool) -> Value {
    json!({ "hot": [
        { "kind": "cpu", "limit_c": 70.0, "user_set": cpu_set, "auto_c": 74.0, "rated_max_c": 89.0, "ceiling_c": 84.0, "max_settable_c": 82.0 },
        { "kind": "gpu", "limit_c": 73.0, "user_set": false, "auto_c": 73.0, "rated_max_c": 88.0, "ceiling_c": 83.0, "max_settable_c": 81.0 },
        { "kind": "board", "limit_c": 60.0, "user_set": true, "auto_c": 50.0, "rated_max_c": null, "ceiling_c": 90.0, "max_settable_c": 88.0 },
    ] })
}

#[test]
fn hot_keeps_the_limits_the_person_set_and_changes_only_the_named_ones() {
    let api = Fake::new(|_, _| Ok(hot_status(true)));
    let said = text(&api, &["hot", "--gpu", "75"]);
    assert_eq!(said, "cpu    70 C (yours)\ngpu    73 C (automatic)\nboard  60 C (yours)\n");
    assert_eq!(api.sent()[0].1, "/api/v1/fans");
    assert_eq!(api.sent()[1].0, "PUT");
    assert_eq!(api.sent()[1].1, "/api/v1/fans/hot");
    assert_eq!(api.body(1), json!({ "cpu_c": 70.0, "gpu_c": 75.0, "board_c": 60.0 }));

    run(&api, &["hot", "--board", "auto"]).unwrap();
    assert_eq!(api.body(3), json!({ "cpu_c": 70.0, "gpu_c": null, "board_c": null }), "an automatic row stays null");
    assert_eq!(run(&api, &["hot", "--cpu", "200", "--json"]).unwrap(), Output::Json(hot_status(true)));
    assert_eq!(api.body(5)["cpu_c"], 200.0, "no value is clamped");
}

#[test]
fn hot_sends_nothing_without_a_flag_or_without_the_limits_in_force() {
    let api = Fake::new(|_, _| Ok(hot_status(true)));
    let error = run(&api, &["hot"]).unwrap_err().to_string();
    assert_eq!(error, "give --cpu, --gpu or --board; nothing was changed");
    assert!(api.sent().is_empty());

    let api = Fake::new(|_, _| Ok(json!({ "hot": [] })));
    let error = run(&api, &["hot", "--cpu", "70"]).unwrap_err().to_string();
    assert!(error.contains("did not report the limits in force"), "{error}");
    assert!(api.writes().is_empty());
    run(&api, &["hot", "--cpu", "70", "--gpu", "auto", "--board", "auto"]).unwrap();
    assert_eq!(api.writes(), ["PUT /api/v1/fans/hot"], "all three named needs no current value");

    let api = Fake::new(|method, _| {
        if method == "GET" { Ok(hot_status(true)) } else { refusal(422, "validation", "the Cpu hot limit of 90 °C is outside 40 to 82 °C") }
    });
    let error = run(&api, &["hot", "--cpu", "90"]).unwrap_err().to_string();
    assert_eq!(error, "the API returned 422: the Cpu hot limit of 90 °C is outside 40 to 82 °C");
}

#[test]
fn availability_sends_the_word() {
    let api = Fake::new(|_, _| Ok(json!({ "ok": true })));
    for (word, sent, said) in [
        ("shown", json!(true), "sys_fan1 is shown\n"),
        ("hidden", json!(false), "sys_fan1 is hidden as not on this board\n"),
        ("auto", json!(null), "sys_fan1 is left to the board's own list\n"),
    ] {
        assert_eq!(text(&api, &["availability", "sys_fan1", word]), said);
        let at = api.sent().len() - 1;
        assert_eq!(api.sent()[at].0, "PUT");
        assert_eq!(api.sent()[at].1, "/api/v1/fans/headers/sys_fan1/availability");
        assert_eq!(api.body(at), json!({ "available": sent }));
    }
    assert_eq!(run(&api, &["availability", "sys_fan1", "auto", "--json"]).unwrap(), Output::Json(json!({ "ok": true })));

    let api = Fake::new(|_, _| refusal(422, "validation", "unknown header nope"));
    let error = run(&api, &["availability", "nope", "hidden"]).unwrap_err().to_string();
    assert_eq!(error, "the API returned 422: unknown header nope");
}

fn profile(name: &str, rev: u64) -> Value {
    json!({ "name": name, "rev": rev, "headers": { "sys_fan1": { "mode": "fixed", "percent": 40 } } })
}

/// The same profile with the person's own values in it.
fn person_profile(name: &str, rev: u64) -> Value {
    json!({ "name": name, "rev": rev, "headers": { "sys_fan1": { "mode": "fixed", "percent": 55 } } })
}

/// A daemon with `saved` profiles, `Default` current. `write` answers a save or a delete.
fn profiles(saved: Vec<Value>, write: Reply) -> Fake {
    Fake::new(move |method, path| {
        if path == "/api/v1/scenes" {
            return Ok(json!({ "active": "gaming", "scenes": [] }));
        }
        if method != "GET" {
            return write.clone();
        }
        if path == "/api/v1/fans/profile" {
            return Ok(json!({ "name": "Default" }));
        }
        let name = path.rsplit('/').next().unwrap_or_default();
        match saved.iter().find(|p| p["name"] == name) {
            Some(found) => Ok(found.clone()),
            None => refusal(404, "not_found", "no fan profile of that name"),
        }
    })
}

#[test]
fn profile_save_without_a_file_copies_the_current_profile() {
    let api = profiles(vec![profile("Default", 3)], Ok(profile("Night", 1)));
    assert_eq!(text(&api, &["profile-save", "Night"]), "saved fan profile Night\n");
    assert_eq!(api.writes(), ["PUT /api/v1/fans/profiles/Night"], "one write, and a new name sends no expected_rev");
    let body = api.body(api.sent().len() - 1);
    assert_eq!(body, json!({ "name": "Night", "headers": profile("Default", 3)["headers"] }));
    assert_eq!(run(&api, &["profile-save", "Night", "--json"]).unwrap(), Output::Json(profile("Night", 1)));

    let api = profiles(vec![profile("Default", 3), profile("Night", 7)], Ok(profile("Night", 8)));
    run(&api, &["profile-save", "Night"]).unwrap();
    assert_eq!(api.writes().pop().unwrap(), "PUT /api/v1/fans/profiles/Night?expected_rev=7");
}

#[test]
fn profile_save_from_a_file_sends_its_rev_and_a_conflict_writes_nothing() {
    let home = TempHome::new("fans-from");
    let with_rev = home.write("with.json", &profile("Night", 2).to_string());
    let without = home.write("without.json", r#"{"name":"Night","headers":{}}"#);
    let api = profiles(vec![profile("Night", 7)], Ok(profile("Night", 8)));
    run(&api, &["profile-save", "Night", "--from", &without]).unwrap();
    assert_eq!(api.writes().pop().unwrap(), "PUT /api/v1/fans/profiles/Night?expected_rev=7", "the rev just read");

    let api = profiles(vec![profile("Night", 7)], refusal(409, "stale", "this fan profile was changed in another window"));
    let error = run(&api, &["profile-save", "Night", "--from", &with_rev]).unwrap_err();
    assert_eq!(api.writes().pop().unwrap(), "PUT /api/v1/fans/profiles/Night?expected_rev=2", "the file's rev");
    assert_eq!(api.body(api.sent().len() - 1), profile("Night", 2));
    assert_eq!(error.to_string(), "the API returned 409: this fan profile was changed in another window");
}

#[test]
fn profile_save_to_a_missing_name_with_a_rev_refuses_and_names_removing_rev() {
    let home = TempHome::new("fans-copy-rev");
    let with_rev = home.write("copy.json", &profile("CopyOfDefault", 6).to_string());
    let api = profiles(vec![profile("Default", 6)], Ok(profile("CopyOfDefault", 1)));
    let error = run(&api, &["profile-save", "CopyOfDefault", "--from", &with_rev]).unwrap_err();
    assert_eq!(
        error.to_string(),
        "the fan profile CopyOfDefault does not exist, and the file carries rev 6; remove rev from the file to create it"
    );
    assert_eq!(error.exit_code(), 1);
    assert!(api.writes().is_empty(), "no PUT was sent: {:?}", api.writes());
}

#[test]
fn a_file_or_a_profile_that_cannot_be_read_sends_no_write() {
    let home = TempHome::new("fans-bad-file");
    let broken = home.write("broken.json", "{");
    let api = profiles(Vec::new(), Ok(Value::Null));
    for file in [broken.as_str(), "no-such-profile.json"] {
        assert!(run(&api, &["profile-save", "Night", "--from", file]).is_err());
    }
    assert!(api.sent().is_empty());

    // Only a 404 means there is no such profile.
    let api = Fake::new(|_, _| refusal(503, "service_unavailable", "the service's fan config could not be read"));
    let error = run(&api, &["profile-save", "Night"]).unwrap_err().to_string();
    assert!(error.starts_with("the API returned 503:"), "{error}");
    assert!(api.writes().is_empty());
}

#[test]
fn profile_show_prints_the_answer_and_writes_a_curve_out() {
    let answer = json!({ "name": "my night", "rev": 4, "headers": {
        "pump_fan": { "mode": "bios" },
        "sys_fan1": { "mode": "curve", "source": { "type": "gpu" }, "points": [{ "temp_c": 40.0, "percent": 30 }, { "temp_c": 70.0, "percent": 100 }] },
    } });
    let copy = answer.clone();
    let api = Fake::new(move |_, _| Ok(copy.clone()));
    assert_eq!(
        text(&api, &["profile-show", "my night"]),
        "fan profile my night (rev 4)\npump_fan       BIOS\nsys_fan1       curve on gpu: 40 C 30%, 70 C 100%\n"
    );
    assert_eq!(api.sent()[0], ("GET".into(), "/api/v1/fans/profiles/my%20night".into(), None));
    assert_eq!(run(&api, &["profile-show", "my night", "--json"]).unwrap(), Output::Json(answer));
}

#[test]
fn a_run_owns_only_a_profile_it_made() {
    let _home = TempHome::new("fans-own");
    let api = profiles(vec![profile("Default", 3), profile("Mine", 1)], Ok(profile("Night", 1)));
    // #856 case 1: a run may not save over a profile it did not make.
    let before_writes = api.writes().len();
    let error = run(&api, &["profile-save", "Mine", "--run", "r1"]).unwrap_err().to_string();
    assert_eq!(error, "the fan profile Mine was not made by run r1; nothing changed");
    assert_eq!(api.writes().len(), before_writes, "nothing was sent");
    assert!(crate::agent_run::read("r1").unwrap().is_none(), "nothing to record");

    assert_eq!(text(&api, &["profile-save", "Night", "--run", "r1"]), "saved fan profile Night\n");
    let record = crate::agent_run::load("r1").unwrap();
    assert_eq!(record.fan_profiles, ["Night"]);
    assert!(record.pending.is_empty());

    let before = api.sent().len();
    let error = run(&api, &["profile-delete", "Mine", "--run", "r1"]).unwrap_err().to_string();
    assert_eq!(error, "the fan profile Mine was not made by run r1; nothing changed");
    assert_eq!(api.sent().len(), before, "refused before anything is sent");
    assert!(run(&api, &["profile-delete", "Night", "--run", "other"]).is_err());

    let answer = run(&api, &["profile-save", "Fresh", "--run", "r1", "--json"]).unwrap();
    assert_eq!(answer, Output::Json(json!({ "saved": true, "run": "r1", "owned": true, "profile": profile("Night", 1) })));
}

#[test]
fn a_refused_save_leaves_no_pending_write_in_the_record() {
    let _home = TempHome::new("fans-refused");
    let api = profiles(vec![profile("Default", 3)], refusal(422, "validation", "cpu_fan: 5% is below the floor of 30%"));
    let error = run(&api, &["profile-save", "Night", "--run", "r1"]).unwrap_err();
    assert_eq!(error.to_string(), "the API returned 422: cpu_fan: 5% is below the floor of 30%");
    let record = crate::agent_run::load("r1").unwrap();
    assert!(record.pending.is_empty() && record.fan_profiles.is_empty(), "{record:?}");

    let cli = Cli::try_parse_from(["canvas-rgb", "fans", "profile-save", "Night", "--run", "r1"]).unwrap();
    let document = failure_document(&cli.command, &error).expect("a run write has a failure document");
    assert_eq!(document["saved"], false);
    assert_eq!(document["run"], "r1");
}

/// A run record that says it made `Night`.
fn made_night() {
    let mut record = crate::agent_run::RunRecord::start("r1", &json!({}));
    record.note_fan_profile("Night", None, None);
    record.save().unwrap();
}

#[test]
fn profile_delete_copies_the_profile_then_deletes_it() {
    let home = TempHome::new("fans-delete");
    made_night();
    let api = profiles(vec![profile("Night", 4)], Ok(json!({ "ok": true, "name": "Night" })));

    let files = home.files();
    assert_eq!(text(&api, &["profile-delete", "Night", "--run", "r1", "--dry-run"]), "would delete fan profile Night\n");
    assert!(api.writes().is_empty(), "a dry run sends no write: {:?}", api.writes());
    assert_eq!(home.files(), files, "a dry run writes no file");

    let answer = run(&api, &["profile-delete", "Night", "--run", "r1", "--json"]).unwrap();
    assert_eq!(answer, Output::Json(json!({ "saved": true, "run": "r1", "deleted": "Night" })));
    assert_eq!(api.writes().pop().unwrap(), "DELETE /api/v1/fans/profiles/Night");
    assert!(crate::agent_run::load("r1").unwrap().fan_profiles.is_empty());
    let copy = home.files().into_iter().find(|f| f.to_string_lossy().contains("fan-profiles")).expect("a copy");
    assert_eq!(serde_json::from_slice::<Value>(&std::fs::read(copy).unwrap()).unwrap(), profile("Night", 4));
}

#[test]
fn a_refused_delete_keeps_the_profile_in_the_record() {
    let _home = TempHome::new("fans-delete-refused");
    made_night();
    let api = profiles(vec![profile("Night", 4)], refusal(409, "conflict", "\"Night\" is the active profile; switch to another one first"));
    let error = run(&api, &["profile-delete", "Night", "--run", "r1"]).unwrap_err().to_string();
    assert_eq!(error, "the API returned 409: \"Night\" is the active profile; switch to another one first");
    let record = crate::agent_run::load("r1").unwrap();
    assert_eq!(record.fan_profiles, ["Night"]);
    assert!(record.pending.is_empty());
}

/// #856 case 2: the person edits the profile the run saved (at the same rev, and at a newer
/// one); the run's delete is then refused, dry run included, and nothing is sent.
#[test]
fn a_profile_the_person_changed_since_the_run_saved_it_is_not_deleted() {
    let _home = TempHome::new("fans-changed-delete");
    let api = profiles(vec![profile("Default", 3)], Ok(profile("Night", 1)));
    text(&api, &["profile-save", "Night", "--run", "r1"]);

    for edited in [person_profile("Night", 1), person_profile("Night", 2)] {
        let api = profiles(vec![profile("Default", 3), edited], Ok(json!({ "ok": true, "name": "Night" })));
        for line in [
            &["profile-delete", "Night", "--run", "r1"][..],
            &["profile-delete", "Night", "--run", "r1", "--dry-run"][..],
        ] {
            let error = run(&api, line).unwrap_err().to_string();
            assert!(error.contains("changed since run r1 saved it"), "{line:?}: {error}");
            assert!(api.writes().is_empty(), "nothing was sent: {:?}", api.writes());
        }
    }
}

/// #856 case 4, for a fan profile: the run may save over its own profile the person has since
/// changed only from a file carrying the rev it just read, and then it may not delete it any
/// more. Without that rev the save is refused and sends nothing.
#[test]
fn a_run_saving_over_its_own_changed_profile_needs_the_rev_it_read() {
    let home = TempHome::new("fans-save-over");
    let api = profiles(vec![profile("Default", 3)], Ok(profile("Night", 1)));
    text(&api, &["profile-save", "Night", "--run", "r1"]);

    let persons = person_profile("Night", 2);
    let api = profiles(vec![profile("Default", 3), persons.clone()], Ok(profile("Night", 3)));
    // No --from: the document is built from the current profile and carries no rev.
    let error = run(&api, &["profile-save", "Night", "--run", "r1"]).unwrap_err().to_string();
    assert!(error.contains("changed since run r1 saved it"), "{error}");
    assert!(api.writes().is_empty(), "{:?}", api.writes());

    // With the current rev in the file, the save goes through...
    let with_rev = home.write("with.json", &persons.to_string());
    assert_eq!(text(&api, &["profile-save", "Night", "--from", &with_rev, "--run", "r1"]), "saved fan profile Night\n");

    // ...and the run may not delete it any more, even at the rev it just saved.
    let api = profiles(vec![profile("Default", 3), profile("Night", 3)], Ok(json!({ "ok": true, "name": "Night" })));
    let error = run(&api, &["profile-delete", "Night", "--run", "r1"]).unwrap_err().to_string();
    assert!(error.contains("changed since run r1 saved it"), "{error}");
    assert!(api.writes().is_empty(), "{:?}", api.writes());
}

#[test]
fn fans_test_refuses_json_run_and_piped_input() {
    for (json, run_id, is_tty) in [(true, None, true), (false, Some("r1"), true), (false, None, false)] {
        let err = fans_test_refusal(json, run_id, is_tty).expect("must refuse");
        assert_eq!(err.exit_code(), 2);
        assert_eq!(err.to_string(), FAN_TEST_NEEDS_PERSON);
    }
    assert!(fans_test_refusal(false, None, true).is_none());
}

#[test]
fn fans_test_status_and_cancel_reach_the_api() {
    let api = Fake::new(|method, path| {
        if method == "GET" && path == "/api/v1/fans" {
            Ok(json!({
                "test": {
                    "phase": "asking",
                    "step": 2,
                    "steps": 4,
                    "message": null,
                    "results": []
                }
            }))
        } else if method == "POST" && path == "/api/v1/fans/test" {
            Ok(json!({ "ok": true }))
        } else {
            panic!("unexpected {method} {path}");
        }
    });
    assert_eq!(text(&api, &["test", "status"]), "fan test: asking (step 2 of 4)\n");
    assert_eq!(text(&api, &["test", "cancel"]), "fan test canceled; nothing was saved\n");
    assert_eq!(api.body(1), json!({ "action": "cancel" }));
}

#[test]
fn fans_test_interactive_loop_runs_and_stops_cleanly() {
    let step = std::sync::Mutex::new(0usize);
    let api = Fake::new(move |method, path| {
        let mut n = step.lock().unwrap();
        if method == "POST" && path == "/api/v1/fans/test" {
            Ok(json!({ "ok": true }))
        } else if method == "GET" && path == "/api/v1/fans" {
            *n += 1;
            let status = match *n {
                1 => json!({ "test": { "phase": "ready", "step": 1, "steps": 1, "message": null, "results": [] } }),
                2 => json!({ "test": { "phase": "asking", "step": 1, "steps": 1, "message": null, "results": [] } }),
                _ => json!({
                    "test": {
                        "phase": "done",
                        "step": 1,
                        "steps": 1,
                        "message": null,
                        "results": [{ "header": "sys_fan1", "result": { "kind": "passed" } }]
                    }
                }),
            };
            Ok(status)
        } else {
            panic!("unexpected {method} {path}");
        }
    });
    let mut answers = vec!["", "2"].into_iter();
    let elevated = std::cell::Cell::new(false);
    let out = run_interactive_fan_test(
        &api,
        || {
            elevated.set(true);
            Ok(())
        },
        &mut |_| Ok(answers.next().unwrap_or("q").to_string()),
        || {},
    )
    .unwrap();
    assert!(elevated.get(), "elevation must run before start");
    assert_eq!(out, Output::Text("1 fans can now be controlled. The rest stay with your BIOS.\n".into()));
    assert_eq!(api.body(0), json!({ "action": "start" }));
    assert_eq!(api.body(2), json!({ "action": "run_next" }));
    assert_eq!(api.body(4), json!({ "action": "answer", "answer": "case_fan" }));
}

#[test]
fn fans_test_stop_messages_use_stop_kind_and_never_claim_bios_on_fan_fault() {
    let cases = [
        (
            Some("fan_fault"),
            "A fan slowed down or stopped.",
            Some("If a fan is silent or has stopped, restart your PC."),
            false,
        ),
        (
            None, // Older service with no `stop` field reads as careful wording.
            "The CPU got too hot.",
            Some("If a fan is silent or has stopped, restart your PC."),
            false,
        ),
        (
            Some("after_write"),
            "The CPU got too hot.",
            Some("Your BIOS controls your fans again. If one is silent or has stopped, restart your PC."),
            true,
        ),
        (
            Some("after_write"),
            "A fan slowed down or stopped.",
            Some("Your BIOS controls your fans again. If one is silent or has stopped, restart your PC."),
            true,
        ),
        (
            Some("before_write"),
            "Another program is controlling a fan. Close it and try again.",
            None,
            false,
        ),
    ];
    for (stop, message, expected_tail, expect_bios) in cases {
        let mut test = json!({
            "phase": "stopped",
            "step": 2,
            "steps": 4,
            "message": message,
            "results": []
        });
        if let Some(kind) = stop {
            test["stop"] = json!(kind);
        }
        let api = Fake::new(move |method, path| {
            if method == "POST" && path == "/api/v1/fans/test" {
                Ok(json!({ "ok": true }))
            } else if method == "GET" && path == "/api/v1/fans" {
                Ok(json!({ "test": test.clone() }))
            } else {
                panic!("unexpected {method} {path}");
            }
        });
        let err = run_interactive_fan_test(&api, || Ok(()), &mut |_| Ok(String::new()), || {})
            .unwrap_err()
            .to_string();
        assert!(err.contains(message), "stop={stop:?}: {err}");
        assert_eq!(err.contains("BIOS"), expect_bios, "stop={stop:?}: {err}");
        assert!(!err.contains("Your fans are back with your BIOS"), "stop={stop:?}: {err}");
        if let Some(tail) = expected_tail {
            assert!(err.ends_with(tail), "stop={stop:?}: {err}");
        }
    }
}
