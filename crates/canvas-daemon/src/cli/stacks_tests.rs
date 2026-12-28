//! Tests of the `stacks` and `patterns` commands: their flags, the requests they send and what
//! they print. The daemon's own router is driven with these commands in `tests/stacks.rs`.

use super::*;
use std::path::PathBuf;

// ---------------------------------------------------------------- stack pack CLI (#1165)

#[test]
fn stacks_export_writes_file_and_refuses_overwrite() {
    let dir = std::env::temp_dir().join(format!("canvas-rgb-cli-sp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("sunset.canvas-stack.json");
    let pack = serde_json::json!({
        "format": "canvas-rgb-stack",
        "format_version": 1,
        "stack": { "id": "stack:Sunset", "layers": [] },
        "effects": [],
        "presets": {}
    });
    let fake = Fake::new().answers("GET", "/api/v1/stacks/stack%3ASunset/export", pack);
    let args = StackExportArgs {
        stack: "Sunset".into(),
        out: out.to_string_lossy().into_owned(),
    };
    let output = stacks_export(&fake, &args, false).expect("first export succeeds");
    match output {
        Output::Text(text) => assert!(text.contains("exported Sunset"), "{text}"),
        other => panic!("expected text, got {other:?}"),
    }
    assert!(out.exists());
    // Refuses to overwrite existing file
    let err = stacks_export(&fake, &args, false).expect_err("second export must refuse overwrite");
    assert!(err.to_string().contains("exists"), "{err}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stacks_import_dry_run_and_flags_send_expected_request() {
    let dir = std::env::temp_dir().join(format!("canvas-rgb-cli-spi-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("in.canvas-stack.json");
    std::fs::write(
        &file,
        serde_json::json!({
            "format": "canvas-rgb-stack",
            "format_version": 1,
            "stack": { "id": "stack:Sunset", "layers": [] },
            "effects": [],
            "presets": {}
        })
        .to_string(),
    )
    .unwrap();

    let reply = serde_json::json!({
        "stack_id": "stack:Sunset 2",
        "stack_name": "Sunset 2",
        "layer_count": 0,
        "saved": false,
        "stack_clash": false,
        "imported_effects": [],
        "reused_effects": [],
        "renamed_effects": {},
        "effect_clashes": [],
        "missing_areas": [],
        "warnings": []
    });
    let fake = Fake::new().answers("POST", "/api/v1/stacks/import?dry_run=true", reply);
    let args = StackImportArgs {
        file: file.to_string_lossy().into_owned(),
        dry_run: true,
        name: Some("Sunset 2".into()),
        replace: false,
        rename_effects: vec!["sky.html=Sky Alt".into()],
        replace_effects: false,
        remap_missing_areas: true,
        run: None,
    };
    let out = stacks_import(&fake, &args, false).expect("dry-run succeeds");
    match out {
        Output::Text(t) => assert!(t.contains("would import stack \"Sunset 2\""), "{t}"),
        other => panic!("expected text, got {other:?}"),
    }
    let calls = fake.calls();
    assert_eq!(calls.len(), 1);
    let body: serde_json::Value = serde_json::from_str(calls[0].2.as_deref().unwrap()).unwrap();
    assert_eq!(body["rename_to"], "Sunset 2");
    assert_eq!(body["rename_effects"]["sky.html"], "Sky Alt");
    assert_eq!(body["remap_missing_areas"], true);

    // Duplicate JSON keys are refused locally before calling the API.
    let dup = dir.join("dup.canvas-stack.json");
    std::fs::write(&dup, r#"{"format":"a","format":"b"}"#).unwrap();
    let dup_args = StackImportArgs { file: dup.to_string_lossy().into_owned(), ..args };
    assert!(stacks_import(&fake, &dup_args, false).is_err());
    assert_eq!(fake.calls().len(), 1);

    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- the fakes

/// A reply the fake API gives.
#[derive(Clone)]
enum Reply {
    Ok(serde_json::Value),
    Api { status: u16, message: String, body: Option<serde_json::Value> },
}

/// An API that answers by method and path, and records every request.
#[derive(Default)]
struct Fake {
    calls: std::sync::Mutex<Vec<(String, String, Option<String>)>>,
    replies: std::sync::Mutex<std::collections::BTreeMap<String, Reply>>,
}

impl Fake {
    fn new() -> Self {
        Self::default()
    }

    fn answers(self, method: &str, path: &str, value: serde_json::Value) -> Self {
        self.replies
            .lock()
            .unwrap()
            .insert(format!("{method} {path}"), Reply::Ok(value));
        self
    }

    /// Changes what one route answers, as the daemon would after the person saved in the app.
    fn set(&self, method: &str, path: &str, value: serde_json::Value) {
        self.replies
            .lock()
            .unwrap()
            .insert(format!("{method} {path}"), Reply::Ok(value));
    }

    /// What `PUT <path>?expected_rev=<rev>` answers: the save of a document made from that rev.
    fn answers_put_replaced(&self, path: &str, rev: u64, value: serde_json::Value) {
        self.set("PUT", &format!("{path}?expected_rev={rev}"), value);
    }

    fn refuses(
        self,
        method: &str,
        path: &str,
        status: u16,
        message: &str,
        body: serde_json::Value,
    ) -> Self {
        self.replies.lock().unwrap().insert(
            format!("{method} {path}"),
            Reply::Api { status, message: message.to_string(), body: Some(body) },
        );
        self
    }

    fn calls(&self) -> Vec<(String, String, Option<String>)> {
        self.calls.lock().unwrap().clone()
    }

    /// Every request that is not a read.
    fn writes(&self) -> Vec<(String, String, Option<String>)> {
        self.calls()
            .into_iter()
            .filter(|(method, _, _)| method != "GET")
            .collect()
    }
}

impl Api for Fake {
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
        match self.replies.lock().unwrap().get(&format!("{method} {path}")) {
            Some(Reply::Ok(value)) => Ok(value.clone()),
            Some(Reply::Api { status, message, body }) => Err(CliError::Api {
                status: *status,
                message: message.clone(),
                body: body.clone(),
            }),
            None => Ok(serde_json::Value::Null),
        }
    }
}

/// A scratch `CANVAS_RGB_HOME` for one test, removed when it ends. The variable is process-wide,
/// so the tests that read a record take one at a time through the CLI's lock, and the value it
/// had before is put back.
struct RunHome {
    dir: PathBuf,
    previous: Option<std::ffi::OsString>,
    _one_at_a_time: std::sync::MutexGuard<'static, ()>,
}

impl RunHome {
    fn new(tag: &str) -> Self {
        let one_at_a_time = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("canvas-rgb-stacks-cli-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the scratch home is made");
        let previous = std::env::var_os(crate::paths::HOME_ENV);
        std::env::set_var(crate::paths::HOME_ENV, &dir);
        Self { dir, previous, _one_at_a_time: one_at_a_time }
    }

    fn path(&self) -> &std::path::Path {
        &self.dir
    }

    /// Writes a file under the home (making its folder) and answers its path.
    fn write(&self, name: &str, text: &str) -> String {
        let path = self.dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("the folder is made");
        }
        std::fs::write(&path, text).expect("the file is written");
        path.to_string_lossy().into_owned()
    }

    /// Every file under the home, so a dry run can be shown to have written nothing.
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

impl Drop for RunHome {
    fn drop(&mut self) {
        match &self.previous {
            Some(value) => std::env::set_var(crate::paths::HOME_ENV, value),
            None => std::env::remove_var(crate::paths::HOME_ENV),
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

// ---------------------------------------------------------------- documents

/// One stack, by id, with a `rev` only when `rev` is given.
fn stack_named(id: &str, rev: Option<u64>) -> serde_json::Value {
    let mut stack = serde_json::json!({
        "id": id,
        "layers": [
            { "id": "l1", "name": "Sunset", "effect": "gradient", "area": { "kind": "canvas" },
              "blend": "normal", "opacity": 100, "visible": true },
            { "id": "l2", "name": "Heat", "effect": "fire",
              "area": { "kind": "zone", "device": "fake:a", "zone": 0 },
              "blend": "add", "opacity": 70, "visible": true },
        ]
    });
    if let Some(rev) = rev {
        stack["rev"] = serde_json::json!(rev);
    }
    stack
}

/// The `GET /stacks/{id}` answer: the stack and what its layers are doing.
fn stack_detail_named(id: &str, rev: u64) -> serde_json::Value {
    serde_json::json!({
        "stack": stack_named(id, Some(rev)),
        "layers": [
            { "id": "l1", "status": "ok" },
            { "id": "l2", "status": "missing_effect", "last_ms": 12.5 },
        ]
    })
}

/// One pattern, by id.
fn pattern_named(id: &str, rev: u64) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "rev": rev,
        "built_on": { "led_count": 16, "arrangement": "strip" },
        "frames": [
            { "colors": ["#000000", "#ff0000"], "hold": 100 },
            { "colors": ["#00ff00", "#0000ff"], "hold": 0,
              "transition": { "kind": "fade", "ms": 250, "easing": "linear" } },
        ],
        "motion": { "type": "none" },
        "playback": { "loop": false },
    })
}

fn stack_path(name: &str) -> String {
    canvas_proto::api::routes::STACK.replace("{id}", &path_segment(name))
}

fn pattern_path(name: &str) -> String {
    canvas_proto::api::routes::PATTERN.replace("{id}", &path_segment(name))
}

// ---------------------------------------------------------------- argument builders

fn stack_save_args(name: &str, from: &str, run: Option<&str>) -> StackSaveArgs {
    StackSaveArgs { name: name.into(), from: from.into(), run: run.map(str::to_string) }
}

fn stack_delete_args(stack: &str, force: bool, run: &str, dry_run: bool) -> StackDeleteArgs {
    StackDeleteArgs { stack: stack.into(), force, run: run.into(), dry_run }
}

fn pattern_save_args(name: &str, from: &str, run: Option<&str>) -> PatternSaveArgs {
    PatternSaveArgs { name: name.into(), from: from.into(), run: run.map(str::to_string) }
}

fn pattern_delete_args(pattern: &str, force: bool, run: &str, dry_run: bool) -> PatternDeleteArgs {
    PatternDeleteArgs { pattern: pattern.into(), force, run: run.into(), dry_run }
}

// ---------------------------------------------------------------- output helpers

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

/// The one request that is not a read.
fn one_write(api: &Fake) -> (String, String, Option<String>) {
    let writes = api.writes();
    assert_eq!(writes.len(), 1, "one write: {writes:?}");
    writes[0].clone()
}

/// The body of a recorded request, as JSON.
fn body_of(call: &(String, String, Option<String>)) -> serde_json::Value {
    serde_json::from_str(call.2.as_deref().expect("the request has a body")).expect("the body is JSON")
}

// ---------------------------------------------------------------- the flags

#[test]
fn every_stacks_and_patterns_command_parses() {
    let cli = Cli::try_parse_from(["canvas-rgb", "stacks", "list"]).unwrap();
    assert!(matches!(cli.command, Command::Stacks(StacksCommand::List)));

    let cli = Cli::try_parse_from(["canvas-rgb", "stacks", "show", "Sunset glow"]).unwrap();
    let Command::Stacks(StacksCommand::Show(args)) = cli.command else { panic!() };
    assert_eq!(args.stack, "Sunset glow");

    let cli = Cli::try_parse_from([
        "canvas-rgb", "stacks", "save", "X", "--from", "f.json", "--run", "r1",
    ])
    .unwrap();
    let Command::Stacks(StacksCommand::Save(args)) = cli.command else { panic!() };
    assert_eq!((args.name.as_str(), args.from.as_str(), args.run.as_deref()), ("X", "f.json", Some("r1")));

    let cli = Cli::try_parse_from([
        "canvas-rgb", "stacks", "delete", "X", "--force", "--run", "r1", "--dry-run",
    ])
    .unwrap();
    let Command::Stacks(StacksCommand::Delete(args)) = cli.command else { panic!() };
    assert_eq!((args.stack.as_str(), args.force, args.run.as_str(), args.dry_run), ("X", true, "r1", true));

    let cli = Cli::try_parse_from([
        "canvas-rgb", "stacks", "preview", "start", "--from", "f.json", "--group", "Fans",
    ])
    .unwrap();
    let Command::Stacks(StacksCommand::Preview(StacksPreviewCommand::Start(args))) = cli.command
    else {
        panic!()
    };
    assert_eq!((args.from.as_str(), args.group.as_deref()), ("f.json", Some("Fans")));

    let cli = Cli::try_parse_from(["canvas-rgb", "stacks", "preview", "stop"]).unwrap();
    assert!(matches!(
        cli.command,
        Command::Stacks(StacksCommand::Preview(StacksPreviewCommand::Stop(_)))
    ));

    let cli = Cli::try_parse_from(["canvas-rgb", "patterns", "list"]).unwrap();
    assert!(matches!(cli.command, Command::Patterns(PatternsCommand::List)));

    let cli = Cli::try_parse_from(["canvas-rgb", "patterns", "show", "Night"]).unwrap();
    let Command::Patterns(PatternsCommand::Show(args)) = cli.command else { panic!() };
    assert_eq!(args.pattern, "Night");

    let cli = Cli::try_parse_from([
        "canvas-rgb", "patterns", "save", "Night", "--from", "p.json", "--run", "r1",
    ])
    .unwrap();
    let Command::Patterns(PatternsCommand::Save(args)) = cli.command else { panic!() };
    assert_eq!((args.name.as_str(), args.from.as_str(), args.run.as_deref()), ("Night", "p.json", Some("r1")));

    let cli = Cli::try_parse_from([
        "canvas-rgb", "patterns", "delete", "Night", "--force", "--run", "r1", "--dry-run",
    ])
    .unwrap();
    let Command::Patterns(PatternsCommand::Delete(args)) = cli.command else { panic!() };
    assert_eq!((args.pattern.as_str(), args.force, args.run.as_str(), args.dry_run), ("Night", true, "r1", true));

    // Each command's required flag is required.
    for args in [
        vec!["canvas-rgb", "stacks", "save", "X"],
        vec!["canvas-rgb", "stacks", "delete", "X"],
        vec!["canvas-rgb", "stacks", "preview", "start"],
        vec!["canvas-rgb", "patterns", "save", "X"],
        vec!["canvas-rgb", "patterns", "delete", "X"],
    ] {
        assert!(Cli::try_parse_from(&args).is_err(), "{args:?} lacks a required flag");
    }
}

// ---------------------------------------------------------------- stacks: list and show

#[test]
fn stacks_list_prints_a_table_or_the_api_answer() {
    let answer = serde_json::json!({ "stacks": [
        { "id": "stack:Sunset glow", "name": "Sunset glow", "layers": 2, "html_layers": 1, "missing": ["l2"] },
        { "id": "stack:Plain", "name": "Plain", "layers": 1, "html_layers": 0, "missing": [] },
    ]});
    let api = Fake::new().answers("GET", canvas_proto::api::routes::STACKS, answer.clone());
    let text = text_of(stacks_list(&api, false).unwrap());
    for want in ["Sunset glow", "stack:Sunset glow", "(missing l2)", "Plain"] {
        assert!(text.contains(want), "{want} in {text}");
    }
    assert_eq!(json_of(stacks_list(&api, true).unwrap()), answer);

    let api = Fake::new().answers(
        "GET",
        canvas_proto::api::routes::STACKS,
        serde_json::json!({ "stacks": [] }),
    );
    assert_eq!(text_of(stacks_list(&api, false).unwrap()), "no stacks\n");
}

#[test]
fn stacks_show_prints_each_layer_and_sends_the_name_as_one_path_segment() {
    let detail = stack_detail_named("stack:Sunset glow", 3);
    let api = Fake::new().answers("GET", &stack_path("stack:Sunset glow"), detail.clone());
    let text = text_of(
        stacks_show(&api, &StackShowArgs { stack: "stack:Sunset glow".into() }, false).unwrap(),
    );
    assert!(text.starts_with("Sunset glow (stack:Sunset glow, rev 3, 2 layers)\n"), "{text}");
    for want in ["l1", "gradient", "canvas", "zone:fake:a#0", "add", "70%", "missing_effect (12.5 ms)"] {
        assert!(text.contains(want), "{want} in {text}");
    }
    // A bare name means the same stack, and --json is the API's answer whole.
    assert_eq!(
        json_of(stacks_show(&api, &StackShowArgs { stack: "Sunset glow".into() }, true).unwrap()),
        detail
    );
}

// ---------------------------------------------------------------- stacks: save

#[test]
fn a_plain_stack_save_reads_the_stack_and_writes_it_with_the_rev_it_read() {
    let home = RunHome::new("stack-save-plain");
    let file = home.write("stack.json", &stack_named("stack:Sunset glow", None).to_string());
    let saved = stack_named("stack:Sunset glow", Some(4));
    let api = Fake::new()
        .answers("GET", &stack_path("stack:Sunset glow"), stack_detail_named("stack:Sunset glow", 3))
        .answers(
            "PUT",
            &format!("{}?expected_rev=3", stack_path("stack:Sunset glow")),
            saved.clone(),
        );

    let text = text_of(stacks_save(&api, &stack_save_args("Sunset glow", &file, None), false).unwrap());
    assert_eq!(text, "saved stack \"Sunset glow\" at rev 4\n");

    let calls = api.calls();
    assert_eq!(calls.len(), 2, "one read, one write: {calls:?}");
    assert_eq!((calls[0].0.as_str(), calls[0].1.as_str()), ("GET", stack_path("stack:Sunset glow").as_str()));
    assert_eq!(
        (calls[1].0.as_str(), calls[1].1.as_str()),
        ("PUT", format!("{}?expected_rev=3", stack_path("stack:Sunset glow")).as_str())
    );
    assert_eq!(body_of(&calls[1]), stack_named("stack:Sunset glow", None), "the file's stack is the body");

    // --json without a run is the API's answer unchanged.
    assert_eq!(json_of(stacks_save(&api, &stack_save_args("Sunset glow", &file, None), true).unwrap()), saved);
}

#[test]
fn a_stack_save_of_a_new_name_creates_it_and_says_created() {
    let home = RunHome::new("stack-save-create");
    let file = home.write("stack.json", &stack_named("stack:New", None).to_string());
    let api = Fake::new()
        .refuses(
            "GET",
            &stack_path("stack:New"),
            404,
            "no stack with the id or name stack:New",
            serde_json::json!({ "error": "not_found", "message": "no stack with the id or name stack:New" }),
        )
        .answers("PUT", &stack_path("stack:New"), stack_named("stack:New", Some(1)));

    let text = text_of(stacks_save(&api, &stack_save_args("New", &file, None), false).unwrap());
    assert_eq!(text, "created stack \"New\" at rev 1\n");
    let write = one_write(&api);
    assert_eq!((write.0.as_str(), write.1.as_str()), ("PUT", stack_path("stack:New").as_str()));
    assert_eq!(write.1.find("expected_rev"), None, "a new stack has no rev to expect");
}

#[test]
fn a_stack_or_pattern_save_to_a_missing_name_with_a_rev_refuses_and_names_removing_rev() {
    let home = RunHome::new("stack-pattern-copy-rev");
    let stack_file = home.write("stack.json", &stack_named("stack:NewCopy", Some(3)).to_string());
    let api = Fake::new().refuses(
        "GET",
        &stack_path("stack:NewCopy"),
        404,
        "no stack",
        serde_json::json!({ "error": "not_found" }),
    );
    let error = stacks_save(&api, &stack_save_args("NewCopy", &stack_file, None), false).unwrap_err();
    assert_eq!(
        error.to_string(),
        "the stack stack:NewCopy does not exist, and the file carries rev 3; remove rev from the file to create it"
    );
    assert_eq!(error.exit_code(), 1);
    assert!(api.writes().is_empty(), "no PUT was sent");

    let pattern_file = home.write("pattern.json", &pattern_named("pattern:NewCopy", 4).to_string());
    let api = Fake::new().refuses(
        "GET",
        &pattern_path("pattern:NewCopy"),
        404,
        "no pattern",
        serde_json::json!({ "error": "not_found" }),
    );
    let error = patterns_save(&api, &pattern_save_args("NewCopy", &pattern_file, None), false).unwrap_err();
    assert_eq!(
        error.to_string(),
        "the pattern pattern:NewCopy does not exist, and the file carries rev 4; remove rev from the file to create it"
    );
    assert_eq!(error.exit_code(), 1);
    assert!(api.writes().is_empty(), "no PUT was sent");
}

#[test]
fn a_stack_save_reads_a_show_answer_that_wraps_the_stack() {
    let home = RunHome::new("stack-save-wrapped");
    let detail = stack_detail_named("stack:Sunset glow", 3);
    let file = home.write("stack.json", &detail.to_string());
    // The daemon has a newer rev, but the file's own rev is what the write expects.
    let api = Fake::new()
        .answers("GET", &stack_path("stack:Sunset glow"), stack_detail_named("stack:Sunset glow", 9))
        .answers(
            "PUT",
            &format!("{}?expected_rev=3", stack_path("stack:Sunset glow")),
            stack_named("stack:Sunset glow", Some(4)),
        );

    let text = text_of(stacks_save(&api, &stack_save_args("Sunset glow", &file, None), false).unwrap());
    assert_eq!(text, "saved stack \"Sunset glow\" at rev 4\n");
    // The wrapper is dropped: the stack itself goes to the daemon, with the rev the file carried.
    assert_eq!(body_of(&one_write(&api)), stack_named("stack:Sunset glow", Some(3)));
}

#[test]
fn a_missing_or_unreadable_stack_file_is_refused_before_the_daemon_is_asked() {
    let api = Fake::new();
    let error = stacks_save(&api, &stack_save_args("X", "no-such-file.json", None), false).unwrap_err();
    assert!(error.to_string().contains("could not read"), "{error}");

    let home = RunHome::new("stack-badfile");
    let file = home.write("bad.json", "{ this is not json");
    let error = stacks_save(&api, &stack_save_args("X", &file, None), false).unwrap_err();
    assert!(error.to_string().contains("is not valid JSON"), "{error}");
    assert!(api.calls().is_empty(), "nothing was sent: {:?}", api.calls());
}

#[test]
fn a_bad_run_id_is_refused_before_the_stack_file_or_the_daemon() {
    let _home = RunHome::new("stack-badrun");
    let api = Fake::new();
    let error = stacks_save(&api, &stack_save_args("X", "no-such-file.json", Some("../x")), false).unwrap_err();
    assert!(error.to_string().contains("is not a run id"), "{error}");
    assert!(api.calls().is_empty());
}

// ---------------------------------------------------------------- stacks: the run

/// The record an earlier save of run `agent-1` would have written, with `named` as given.
fn a_record(named: serde_json::Value) -> String {
    serde_json::json!({
        "run": "agent-1",
        "prior_active": "gaming",
        "before": {},
        "named": named,
    })
    .to_string()
}

/// The record's file under a home.
fn record_at(home: &RunHome) -> PathBuf {
    home.path().join("agent-runs").join("agent-1.json")
}

fn record_json(home: &RunHome) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(record_at(home)).unwrap()).unwrap()
}

#[test]
fn a_run_stack_save_copies_the_old_stack_and_records_the_new_rev() {
    let home = RunHome::new("stack-run-save");
    home.write(
        "agent-runs/agent-1.json",
        &a_record(serde_json::json!([
            { "kind": "stack", "id": "stack:Sunset glow", "name": "Sunset glow", "rev": 3 }
        ])),
    );
    let file = home.write("stack.json", &stack_named("stack:Sunset glow", None).to_string());
    let api = Fake::new()
        .answers("GET", &stack_path("stack:Sunset glow"), stack_detail_named("stack:Sunset glow", 3))
        .answers(
            "PUT",
            &format!("{}?expected_rev=3", stack_path("stack:Sunset glow")),
            stack_named("stack:Sunset glow", Some(4)),
        );

    let document = json_of(
        stacks_save(&api, &stack_save_args("Sunset glow", &file, Some("agent-1")), true).unwrap(),
    );
    assert_eq!(
        document,
        serde_json::json!({
            "saved": true, "run": "agent-1", "stack": "stack:Sunset glow", "rev": 4
        })
    );

    let record = record_json(&home);
    assert_eq!(record["named"][0]["rev"], 4, "the record has the saved rev: {record}");
    assert!(record.get("pending").is_none(), "the pending save is cleared: {record}");

    // The old stack was copied whole, before the save.
    let folder = home.path().join("agent-runs/agent-1/stacks");
    let copies: Vec<PathBuf> = std::fs::read_dir(&folder).unwrap().flatten().map(|e| e.path()).collect();
    assert_eq!(copies.len(), 1, "{copies:?}");
    let copy: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&copies[0]).unwrap()).unwrap();
    assert_eq!(copy, stack_detail_named("stack:Sunset glow", 3), "the whole old answer, as the undo needs it");
}

#[test]
fn a_run_may_not_replace_a_stack_it_did_not_make() {
    let home = RunHome::new("stack-run-notmine");
    home.write("agent-runs/agent-1.json", &a_record(serde_json::json!([])));
    let file = home.write("stack.json", &stack_named("stack:Sunset glow", None).to_string());
    let before = home.files();
    let api = Fake::new().answers(
        "GET",
        &stack_path("stack:Sunset glow"),
        stack_detail_named("stack:Sunset glow", 3),
    );

    let error = stacks_save(&api, &stack_save_args("Sunset glow", &file, Some("agent-1")), false).unwrap_err();
    assert_eq!(
        error.to_string(),
        "the stack stack:Sunset glow was not made by run agent-1; nothing changed"
    );
    assert!(api.writes().is_empty(), "no save was sent: {:?}", api.calls());
    assert_eq!(home.files(), before, "no copy was taken and the record is unchanged");

    // The same with no record at all: the stack is there, so this run did not make it.
    std::fs::remove_file(record_at(&home)).unwrap();
    let error = stacks_save(&api, &stack_save_args("Sunset glow", &file, Some("agent-1")), false).unwrap_err();
    assert_eq!(
        error.to_string(),
        "the stack stack:Sunset glow was not made by run agent-1; nothing changed"
    );
    assert!(api.writes().is_empty());
}

#[test]
fn a_stale_stack_save_reaches_the_person_as_a_conflict_with_the_current_rev() {
    let home = RunHome::new("stack-stale");
    let file = home.write("stack.json", &stack_named("stack:Sunset glow", None).to_string());
    let message = "this stack was changed in another window; its current state is in `current`";
    let body = serde_json::json!({
        "error": "stale",
        "message": message,
        "current": stack_named("stack:Sunset glow", Some(5)),
    });
    let api = Fake::new()
        .answers("GET", &stack_path("stack:Sunset glow"), stack_detail_named("stack:Sunset glow", 3))
        .refuses(
            "PUT",
            &format!("{}?expected_rev=3", stack_path("stack:Sunset glow")),
            409,
            message,
            body.clone(),
        );

    let error = stacks_save(&api, &stack_save_args("Sunset glow", &file, None), false).unwrap_err();
    assert_eq!(error.exit_code(), 1);
    let text = error.to_string();
    assert!(text.contains("the API returned 409"), "{text}");
    assert!(text.contains("stack:Sunset glow is at rev 5 now"), "the current rev is shown: {text}");
    assert_eq!(error.json_body(), Some(&body), "--json still gets the API's body whole");

    // A stack removed in another window says that instead.
    let api = Fake::new()
        .answers("GET", &stack_path("stack:Sunset glow"), stack_detail_named("stack:Sunset glow", 3))
        .refuses(
            "PUT",
            &format!("{}?expected_rev=3", stack_path("stack:Sunset glow")),
            409,
            "this stack was removed in another window",
            serde_json::json!({
                "error": "stale",
                "message": "this stack was removed in another window",
                "current": null,
            }),
        );
    let error = stacks_save(&api, &stack_save_args("Sunset glow", &file, None), false).unwrap_err();
    assert!(
        error.to_string().contains("it was removed in another window"),
        "{error}"
    );
}

// ---------------------------------------------------------------- stacks: delete

#[test]
fn a_run_stack_delete_copies_it_sends_the_api_force_and_forgets_it() {
    let home = RunHome::new("stack-run-delete");
    home.write(
        "agent-runs/agent-1.json",
        &a_record(serde_json::json!([
            { "kind": "stack", "id": "stack:Sunset glow", "name": "Sunset glow", "rev": 3 }
        ])),
    );
    let note = "Sunset glow was deleted, so the groups that played it are dark";
    let api = Fake::new()
        .answers("GET", &stack_path("stack:Sunset glow"), stack_detail_named("stack:Sunset glow", 3))
        .answers(
            "DELETE",
            &format!("{}?force=true", stack_path("stack:Sunset glow")),
            serde_json::json!({
                "ok": true, "id": "stack:Sunset glow", "presets_removed": 1,
                "favorite_removed": false, "note": note,
            }),
        );

    let text = text_of(
        stacks_delete(&api, &stack_delete_args("Sunset glow", true, "agent-1", false), false).unwrap(),
    );
    assert_eq!(text, format!("deleted stack \"Sunset glow\" ({note})\n"));

    let write = one_write(&api);
    assert_eq!(write.0, "DELETE");
    assert_eq!(write.1, format!("{}?force=true", stack_path("stack:Sunset glow")));

    let record = record_json(&home);
    assert!(record.get("named").is_none(), "the stack is forgotten: {record}");
    assert!(record.get("pending").is_none(), "{record}");

    let folder = home.path().join("agent-runs/agent-1/stacks");
    assert_eq!(std::fs::read_dir(folder).unwrap().count(), 1, "the stack was copied first");
}

#[test]
fn a_dry_run_stack_delete_reads_checks_and_writes_nothing() {
    let home = RunHome::new("stack-del-dry");
    home.write(
        "agent-runs/agent-1.json",
        &a_record(serde_json::json!([
            { "kind": "stack", "id": "stack:Sunset glow", "name": "Sunset glow", "rev": 3 }
        ])),
    );
    let before = home.files();
    let record_before = std::fs::read_to_string(record_at(&home)).unwrap();
    let api = Fake::new().answers(
        "GET",
        &stack_path("stack:Sunset glow"),
        stack_detail_named("stack:Sunset glow", 3),
    );

    let text = text_of(
        stacks_delete(&api, &stack_delete_args("Sunset glow", false, "agent-1", true), false).unwrap(),
    );
    assert_eq!(text, "would delete stack \"Sunset glow\"\n");
    let document = json_of(
        stacks_delete(&api, &stack_delete_args("Sunset glow", false, "agent-1", true), true).unwrap(),
    );
    assert_eq!(document["saved"], false);
    assert_eq!(document["deleted"], "stack:Sunset glow");

    assert!(api.writes().is_empty(), "a dry run sends no delete: {:?}", api.calls());
    assert_eq!(home.files(), before, "no copy, no record rewrite");
    assert_eq!(std::fs::read_to_string(record_at(&home)).unwrap(), record_before);
}

#[test]
fn a_delete_of_a_stack_or_a_pattern_the_person_changed_since_is_refused() {
    let home = RunHome::new("named-changed");
    home.write(
        "agent-runs/agent-1.json",
        &a_record(serde_json::json!([
            { "kind": "stack", "id": "stack:Sunset glow", "name": "Sunset glow", "rev": 3 },
            { "kind": "pattern", "id": "pattern:Wave", "name": "Wave", "rev": 2 }
        ])),
    );
    let before = home.files();
    let api = Fake::new()
        .answers("GET", &stack_path("stack:Sunset glow"), stack_detail_named("stack:Sunset glow", 5))
        .answers("GET", &pattern_path("pattern:Wave"), serde_json::json!({ "id": "pattern:Wave", "rev": 4 }));

    for dry_run in [false, true] {
        let error = stacks_delete(&api, &stack_delete_args("Sunset glow", false, "agent-1", dry_run), false).unwrap_err();
        assert_eq!(
            error.to_string(),
            "stack:Sunset glow changed since run agent-1 made it (rev 5, was 3); nothing deleted. Use --force to delete it anyway."
        );
        let error = patterns_delete(&api, &pattern_delete_args("Wave", false, "agent-1", dry_run), false).unwrap_err();
        assert_eq!(
            error.to_string(),
            "pattern:Wave changed since run agent-1 made it (rev 4, was 2); nothing deleted. Use --force to delete it anyway."
        );
    }
    assert!(api.writes().is_empty(), "nothing was sent");
    assert_eq!(home.files(), before, "no copy, no pending entry");
}

/// The run saves the stack at rev 3; then it is replaced at the same rev with other layers
/// (someone deleted it and made a new one of the same name, or the daemon was reset). The rev
/// matches, so only the content can tell the run's stack from the other one.
#[test]
fn a_stack_recreated_at_the_same_rev_with_other_layers_is_not_deleted() {
    let home = RunHome::new("stack-recreated");
    let id = "stack:Sunset glow";
    let document = home.write("stack.json", &stack_named(id, None).to_string());
    let mut other = stack_named(id, Some(3));
    other["layers"][1]["opacity"] = serde_json::json!(60);
    let api = Fake::new()
        .refuses("GET", &stack_path(id), 404, "no such stack", serde_json::json!({}))
        .answers("PUT", &stack_path(id), stack_named(id, Some(3)))
        .answers("DELETE", &stack_path(id), serde_json::json!({ "deleted": id }));
    stacks_save(&api, &stack_save_args("Sunset glow", &document, Some("agent-1")), false).unwrap();
    // Deleted and made again: the same name, the same rev, other layers.
    api.set("GET", &stack_path(id), serde_json::json!({ "stack": other, "layers": [] }));

    for dry_run in [false, true] {
        let error = stacks_delete(&api, &stack_delete_args("Sunset glow", false, "agent-1", dry_run), false)
            .unwrap_err();
        assert!(
            error.to_string().contains("changed since run agent-1 saved it"),
            "recreated at the same rev, the delete is refused with the changed sentence: {error}"
        );
    }
    assert!(api.writes().iter().all(|(m, _, _)| m == "PUT"), "the delete was never sent: {:?}", api.writes());

    // --force keeps its present meaning: it deletes the changed stack anyway.
    let text = text_of(stacks_delete(&api, &stack_delete_args("Sunset glow", true, "agent-1", false), false).unwrap());
    assert_eq!(text, "deleted stack \"Sunset glow\"\n");
}

/// A file kept from before the stack was deleted and made again carries the same rev, and shows
/// nothing about the new stack: the run may not save it over that.
#[test]
fn a_file_from_before_the_stack_was_recreated_is_not_saved_over_it() {
    let home = RunHome::new("stack-stale-file");
    let id = "stack:Sunset glow";
    let document = home.write("stack.json", &stack_named(id, None).to_string());
    let api = Fake::new()
        .refuses("GET", &stack_path(id), 404, "no such stack", serde_json::json!({}))
        .answers("PUT", &stack_path(id), stack_named(id, Some(1)));
    stacks_save(&api, &stack_save_args("Sunset glow", &document, Some("agent-1")), false).unwrap();
    let kept = home.write("kept.json", &stack_named(id, Some(1)).to_string());
    let mut other = stack_named(id, Some(1));
    other["layers"][1]["opacity"] = serde_json::json!(60);
    api.set("GET", &stack_path(id), serde_json::json!({ "stack": other, "layers": [] }));
    let sent = api.writes().len();
    let error = stacks_save(&api, &stack_save_args("Sunset glow", &kept, Some("agent-1")), false).unwrap_err();
    assert!(error.to_string().contains("changed since run agent-1 saved it; nothing changed"), "{error}");
    assert_eq!(api.writes().len(), sent, "nothing was sent: {:?}", api.writes());
}

/// #856 case 4, for a stack: the person edits the run's stack, the run saves over it (its file
/// carries the rev it just read), and from then on the run must never delete it: the person is
/// in its history now, whatever the rev says. A second save-over changes nothing about that.
#[test]
fn a_stack_the_person_edited_and_the_run_saved_over_is_never_deleted_by_the_run_again() {
    let home = RunHome::new("stack-save-over");
    let id = "stack:Sunset glow";
    let document = home.write("stack.json", &stack_named(id, None).to_string());
    let mut persons = stack_named(id, Some(4));
    persons["layers"][1]["opacity"] = serde_json::json!(55);
    let api = Fake::new()
        .refuses("GET", &stack_path(id), 404, "no such stack", serde_json::json!({}))
        .answers("PUT", &stack_path(id), stack_named(id, Some(3)))
        .answers("DELETE", &stack_path(id), serde_json::json!({ "deleted": id }));
    stacks_save(&api, &stack_save_args("Sunset glow", &document, Some("agent-1")), false).unwrap();

    // Without the rev it read, a save over the person's edit is refused and sends nothing.
    api.set("GET", &stack_path(id), serde_json::json!({ "stack": persons.clone(), "layers": [] }));
    let error = stacks_save(&api, &stack_save_args("Sunset glow", &document, Some("agent-1")), false).unwrap_err();
    assert!(
        error.to_string().contains("changed since run agent-1 saved it"),
        "a save-over with no current rev in the file is refused: {error}"
    );
    assert_eq!(api.writes().len(), 1, "only the first save was sent: {:?}", api.writes());

    // With the current rev in the file, the save goes through.
    let over = home.write("over.json", &persons.to_string());
    api.answers_put_replaced(&stack_path(id), 4, stack_named(id, Some(5)));
    stacks_save(&api, &stack_save_args("Sunset glow", &over, Some("agent-1")), false).unwrap();
    api.set("GET", &stack_path(id), serde_json::json!({ "stack": stack_named(id, Some(5)), "layers": [] }));

    // The rev matches what the run last saved, but the person is in the stack's history.
    let error = stacks_delete(&api, &stack_delete_args("Sunset glow", false, "agent-1", false), false).unwrap_err();
    assert!(
        error.to_string().contains("changed since run agent-1 saved it"),
        "the delete is still refused after the save-over: {error}"
    );

    // And after another save-over of its own: still refused, for good.
    let again = home.write("again.json", &stack_named(id, Some(5)).to_string());
    api.answers_put_replaced(&stack_path(id), 5, stack_named(id, Some(6)));
    stacks_save(&api, &stack_save_args("Sunset glow", &again, Some("agent-1")), false).unwrap();
    api.set("GET", &stack_path(id), serde_json::json!({ "stack": stack_named(id, Some(6)), "layers": [] }));
    let error = stacks_delete(&api, &stack_delete_args("Sunset glow", false, "agent-1", true), false).unwrap_err();
    assert!(
        error.to_string().contains("changed since run agent-1 saved it"),
        "more run saves do not give the delete back: {error}"
    );
}

/// The person changed the stack and changed it back: what is there is what the run saved, so
/// the run may delete it. The content, not the history of revs, is what counts.
#[test]
fn a_stack_changed_and_changed_back_is_deleted() {
    let home = RunHome::new("stack-undone");
    let id = "stack:Sunset glow";
    let document = home.write("stack.json", &stack_named(id, None).to_string());
    let api = Fake::new()
        .refuses("GET", &stack_path(id), 404, "no such stack", serde_json::json!({}))
        .answers("PUT", &stack_path(id), stack_named(id, Some(3)))
        .answers("DELETE", &stack_path(id), serde_json::json!({ "deleted": id }));
    stacks_save(&api, &stack_save_args("Sunset glow", &document, Some("agent-1")), false).unwrap();
    api.set(
        "GET",
        &stack_path(id),
        serde_json::json!({ "stack": stack_named(id, Some(3)), "layers": [] }),
    );
    let text = text_of(stacks_delete(&api, &stack_delete_args("Sunset glow", false, "agent-1", false), false).unwrap());
    assert_eq!(text, "deleted stack \"Sunset glow\"\n", "unchanged content deletes, whatever happened between");
}

/// #856 case 3, for a pattern: recreated at the same rev with other frames.
#[test]
fn a_pattern_recreated_at_the_same_rev_with_other_frames_is_not_deleted() {
    let home = RunHome::new("pattern-recreated");
    let id = "pattern:Wave";
    let mut fresh = pattern_named(id, 3);
    fresh.as_object_mut().expect("an object").remove("rev");
    let document = home.write("pattern.json", &fresh.to_string());
    let mut other = pattern_named(id, 3);
    other["frames"][0]["colors"] = serde_json::json!(["#111111", "#222222"]);
    let api = Fake::new()
        .refuses("GET", &pattern_path(id), 404, "no such pattern", serde_json::json!({}))
        .answers("PUT", &pattern_path(id), pattern_named(id, 3))
        .answers("DELETE", &pattern_path(id), serde_json::json!({ "deleted": id }));
    patterns_save(&api, &pattern_save_args("Wave", &document, Some("agent-1")), false).unwrap();
    api.set("GET", &pattern_path(id), other);

    let error = patterns_delete(&api, &pattern_delete_args("Wave", false, "agent-1", false), false).unwrap_err();
    assert!(
        error.to_string().contains("changed since run agent-1 saved it"),
        "recreated at the same rev, the delete is refused: {error}"
    );
    assert!(api.writes().iter().all(|(m, _, _)| m == "PUT"), "the delete was never sent: {:?}", api.writes());
}

#[test]
fn a_delete_of_a_stack_the_run_did_not_make_is_refused_before_the_delete() {
    let home = RunHome::new("stack-del-notmine");
    home.write("agent-runs/agent-1.json", &a_record(serde_json::json!([])));
    let api = Fake::new().answers(
        "GET",
        &stack_path("stack:Sunset glow"),
        stack_detail_named("stack:Sunset glow", 3),
    );
    let error = stacks_delete(&api, &stack_delete_args("Sunset glow", false, "agent-1", false), false)
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "the stack stack:Sunset glow was not made by run agent-1; nothing changed"
    );
    assert!(api.writes().is_empty());

    // A run with no record refuses the same way the scenes commands do.
    let error = stacks_delete(&api, &stack_delete_args("Sunset glow", false, "agent-9", false), false)
        .unwrap_err();
    assert_eq!(error.to_string(), "no record of run agent-9; nothing changed");
}

// ---------------------------------------------------------------- stacks: preview

#[test]
fn a_preview_start_makes_a_new_epoch_and_sends_the_stack_and_the_group() {
    let home = RunHome::new("stack-preview");
    let file = home.write("stack.json", &stack_named("stack:Sunset glow", Some(3)).to_string());
    let epoch = "0123456789abcdef";
    let api = Fake::new().answers(
        "PUT",
        &format!("{}?group=Fans", canvas_proto::api::routes::STACK_PREVIEW),
        serde_json::json!({
            "applied": true, "epoch": epoch, "seq": 1, "running": true,
            "layers": [
                { "id": "l1", "status": "ok" },
                { "id": "l2", "status": "missing_effect", "error": "no effect fire" },
            ],
        }),
    );

    let args = StackPreviewStartArgs { from: file, group: Some("Fans".into()) };
    let text = text_of(stacks_preview_start(&api, &args, false).unwrap());
    assert_eq!(
        text,
        format!("previewing stack:Sunset glow (epoch {epoch}, seq 1)\n  l2  missing_effect: no effect fire\n")
    );

    let calls = api.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "PUT");
    assert_eq!(calls[0].1, format!("{}?group=Fans", canvas_proto::api::routes::STACK_PREVIEW));
    let body = body_of(&calls[0]);
    assert_eq!(body["stack"], stack_named("stack:Sunset glow", Some(3)));
    assert_eq!(body["seq"], 1);
    let made = body["epoch"].as_str().expect("an epoch");
    assert_eq!(made.len(), 16, "16 characters: {made}");
    assert!(made.chars().all(|c| c.is_ascii_hexdigit()), "hexadecimal: {made}");
}

#[test]
fn a_preview_start_that_was_superseded_says_which_page_owns_it() {
    let home = RunHome::new("stack-preview-lost");
    let file = home.write("stack.json", &stack_named("stack:Sunset glow", None).to_string());
    let api = Fake::new().answers(
        "PUT",
        canvas_proto::api::routes::STACK_PREVIEW,
        serde_json::json!({
            "applied": false, "epoch": "ffffffffffffffff", "seq": 7, "layers": [], "running": true,
        }),
    );
    let args = StackPreviewStartArgs { from: file, group: None };
    let error = stacks_preview_start(&api, &args, false).unwrap_err();
    assert_eq!(
        error.to_string(),
        "another page owns the preview (epoch ffffffffffffffff, seq 7); nothing changed"
    );
    assert_eq!(error.exit_code(), 1);
}

#[test]
fn a_preview_stop_sends_no_epoch_and_says_what_it_did() {
    for (answer, want) in [
        (serde_json::json!({ "ok": true, "running": true, "applied": true }), "stopped the stack preview\n"),
        (serde_json::json!({ "ok": true, "running": false, "applied": true }), "no stack preview was running\n"),
        (
            serde_json::json!({ "ok": true, "running": false, "applied": false }),
            "the preview belongs to another page; nothing was stopped\n",
        ),
    ] {
        let api = Fake::new().answers("DELETE", canvas_proto::api::routes::STACK_PREVIEW, answer);
        assert_eq!(text_of(stacks_preview_stop(&api, None, false).unwrap()), want);
        let calls = api.calls();
        assert_eq!(
            (calls[0].0.as_str(), calls[0].1.as_str()),
            ("DELETE", canvas_proto::api::routes::STACK_PREVIEW),
            "no epoch is sent"
        );
    }
}

// ---------------------------------------------------------------- patterns

#[test]
fn patterns_list_and_show_print_their_fields() {
    let pattern = pattern_named("pattern:Night", 2);
    let list = serde_json::json!({ "patterns": [pattern.clone()] });
    let api = Fake::new()
        .answers("GET", canvas_proto::api::routes::PATTERNS, list.clone())
        .answers("GET", &pattern_path("pattern:Night"), pattern.clone());

    let text = text_of(patterns_list(&api, false).unwrap());
    for want in ["Night", "16", "2", "pattern:Night"] {
        assert!(text.contains(want), "{want} in {text}");
    }
    assert_eq!(json_of(patterns_list(&api, true).unwrap()), list);

    let text = text_of(patterns_show(&api, &PatternShowArgs { pattern: "Night".into() }, false).unwrap());
    for want in ["Night (pattern:Night, rev 2)", "16 LEDs", "strip", "2 frames", "plays once", "frame 2", "fade"] {
        assert!(text.contains(want), "{want} in {text}");
    }
    assert_eq!(
        json_of(patterns_show(&api, &PatternShowArgs { pattern: "pattern:Night".into() }, true).unwrap()),
        pattern
    );

    let api = Fake::new().answers(
        "GET",
        canvas_proto::api::routes::PATTERNS,
        serde_json::json!({ "patterns": [] }),
    );
    assert_eq!(text_of(patterns_list(&api, false).unwrap()), "no patterns\n");
}

#[test]
fn a_plain_pattern_save_reads_the_rev_and_says_saved_or_created() {
    let home = RunHome::new("pattern-save-plain");
    let file = home.write("pattern.json", &pattern_named("pattern:Night", 2).to_string());
    let api = Fake::new()
        .answers("GET", &pattern_path("pattern:Night"), pattern_named("pattern:Night", 2))
        .answers(
            "PUT",
            &format!("{}?expected_rev=2", pattern_path("pattern:Night")),
            pattern_named("pattern:Night", 3),
        );
    let text = text_of(patterns_save(&api, &pattern_save_args("Night", &file, None), false).unwrap());
    assert_eq!(text, "saved pattern \"Night\" at rev 3\n");
    assert_eq!(body_of(&one_write(&api)), pattern_named("pattern:Night", 2));

    // A new name is a create, and reads nothing but the 404. A file without a rev sends none.
    let mut new = pattern_named("pattern:New", 0);
    new.as_object_mut().unwrap().remove("rev");
    let file = home.write("new.json", &new.to_string());
    let api = Fake::new()
        .refuses(
            "GET",
            &pattern_path("pattern:New"),
            404,
            "no pattern with the id or name New",
            serde_json::json!({ "error": "not_found", "message": "no pattern with the id or name New" }),
        )
        .answers("PUT", &pattern_path("pattern:New"), pattern_named("pattern:New", 1));
    let text = text_of(patterns_save(&api, &pattern_save_args("New", &file, None), false).unwrap());
    assert_eq!(text, "created pattern \"New\" at rev 1\n");
}

#[test]
fn a_run_pattern_save_and_delete_record_copy_and_forget_it() {
    let home = RunHome::new("pattern-run");
    home.write(
        "agent-runs/agent-1.json",
        &a_record(serde_json::json!([
            { "kind": "pattern", "id": "pattern:Night", "name": "Night", "rev": 2 }
        ])),
    );
    let file = home.write("pattern.json", &pattern_named("pattern:Night", 2).to_string());
    let api = Fake::new()
        .answers("GET", &pattern_path("pattern:Night"), pattern_named("pattern:Night", 2))
        .answers(
            "PUT",
            &format!("{}?expected_rev=2", pattern_path("pattern:Night")),
            pattern_named("pattern:Night", 3),
        );

    let document = json_of(
        patterns_save(&api, &pattern_save_args("Night", &file, Some("agent-1")), true).unwrap(),
    );
    assert_eq!(
        document,
        serde_json::json!({ "saved": true, "run": "agent-1", "pattern": "pattern:Night", "rev": 3 })
    );
    let record = record_json(&home);
    assert_eq!(record["named"][0]["kind"], "pattern");
    assert_eq!(record["named"][0]["rev"], 3);

    // The delete reads the pattern at the rev the save left it at, and copies that.
    let api = Fake::new()
        .answers("GET", &pattern_path("pattern:Night"), pattern_named("pattern:Night", 3))
        .answers(
            "DELETE",
            &format!("{}?force=true", pattern_path("pattern:Night")),
            serde_json::json!({ "ok": true, "id": "pattern:Night", "favorite_removed": false }),
        );
    let text = text_of(
        patterns_delete(&api, &pattern_delete_args("Night", true, "agent-1", false), false).unwrap(),
    );
    assert_eq!(text, "deleted pattern \"Night\"\n");
    let record = record_json(&home);
    assert!(record.get("named").is_none(), "{record}");
    assert_eq!(
        std::fs::read_dir(home.path().join("agent-runs/agent-1/patterns")).unwrap().count(),
        2,
        "the replace at rev 2 and the delete at rev 3 are two copies"
    );

    // A pattern the record no longer lists is refused.
    let api = Fake::new().answers("GET", &pattern_path("pattern:Night"), pattern_named("pattern:Night", 3));
    let error = patterns_delete(&api, &pattern_delete_args("Night", false, "agent-1", false), false)
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "the pattern pattern:Night was not made by run agent-1; nothing changed"
    );
    assert!(api.writes().is_empty());
}

#[test]
fn a_failed_stack_or_pattern_write_has_the_run_failure_document() {
    use clap::Parser as _;
    let error = CliError::Other("boom".into());
    for (words, run) in [
        (vec!["stacks", "save", "Night", "--from", "f.json"], serde_json::Value::Null),
        (vec!["stacks", "delete", "Night", "--run", "r1"], serde_json::json!("r1")),
        (vec!["patterns", "save", "Wave", "--from", "f.json", "--run", "r1"], serde_json::json!("r1")),
        (vec!["patterns", "delete", "Wave", "--run", "r1"], serde_json::json!("r1")),
    ] {
        let cli = Cli::parse_from(std::iter::once("canvas-rgb").chain(words.iter().copied()));
        assert_eq!(
            failure_document(&cli.command, &error),
            Some(serde_json::json!({ "saved": false, "run": run, "error": "boom" })),
            "{words:?}"
        );
    }
}

// ---------------------------------------------------------------- stack import and runs (#1165)

const IMPORT: &str = "/api/v1/stacks/import";
const PREVIEW: &str = "/api/v1/stacks/import?dry_run=true";

fn import_args(file: String, run: Option<&str>) -> StackImportArgs {
    StackImportArgs {
        file,
        dry_run: false,
        name: None,
        replace: false,
        rename_effects: Vec::new(),
        replace_effects: false,
        remap_missing_areas: false,
        run: run.map(str::to_string),
    }
}

const PACK_FILE: &str = r#"{"format":"canvas-rgb-stack","format_version":1,"stack":{"id":"stack:Sunset","layers":[]},"effects":[],"presets":{}}"#;

fn import_answer(clash: bool, imported: &[&str], replaced: &[&str]) -> serde_json::Value {
    serde_json::json!({
        "stack_id": "stack:Sunset", "stack_name": "Sunset", "layer_count": 0, "saved": true,
        "stack_clash": clash, "imported_effects": imported, "reused_effects": [],
        "replaced_effects": replaced, "added_presets": [], "renamed_effects": {},
        "effect_clashes": [], "missing_areas": [], "warnings": []
    })
}

#[test]
fn a_run_may_not_import_over_a_stack_or_an_effect_it_did_not_make() {
    let home = RunHome::new("stack-import-notmine");
    let file = home.write("in.canvas-stack.json", PACK_FILE);
    let theirs = serde_json::json!({ "stack": { "id": "stack:Sunset", "rev": 3, "layers": [] } });

    for (clash, replaced, what) in [(true, &[] as &[&str], "stack:Sunset"), (false, &["sky.html"], "html:sky")] {
        let fake = Fake::new()
            .answers("POST", PREVIEW, import_answer(clash, &["sky.html"], replaced))
            .answers("POST", IMPORT, import_answer(false, &["sky.html"], replaced))
            .answers("GET", "/api/v1/stacks/stack%3ASunset", theirs.clone());
        let mut args = import_args(file.clone(), Some("r1"));
        args.replace = true;
        args.replace_effects = true;
        let error = stacks_import(&fake, &args, false).expect_err("refused").to_string();
        assert!(error.contains(what) && error.contains("was not made by run r1"), "{error}");
        assert!(fake.calls().iter().all(|(_, path, _)| path != IMPORT), "nothing was imported");
        assert!(crate::agent_run::read("r1").unwrap().is_none(), "nothing was recorded");
    }
}

#[test]
fn a_run_notes_a_fingerprint_for_each_new_effect() {
    let home = RunHome::new("stack-import-new");
    let file = home.write("in.canvas-stack.json", PACK_FILE);
    let fake = Fake::new()
        .answers("POST", PREVIEW, import_answer(false, &["sky.html"], &[]))
        .answers("POST", IMPORT, import_answer(false, &["sky.html"], &[]))
        .answers("GET", "/api/v1/stacks/stack%3ASunset", serde_json::json!({ "stack": { "id": "stack:Sunset", "rev": 1, "layers": [] } }))
        .answers("GET", "/api/v1/effects/html%3Asky/source", serde_json::json!({ "source": "<title>Sky</title>" }));
    stacks_import(&fake, &import_args(file, Some("r2")), false).expect("imported");
    let record = crate::agent_run::read("r2").unwrap().expect("a record");
    assert!(record.made_effect("html:sky").expect("noted").fingerprint.is_some(), "with a fingerprint");
}

#[test]
fn text_from_a_stack_file_reaches_the_terminal_without_control_characters() {
    let home = RunHome::new("stack-import-esc");
    let file = home.write("in.canvas-stack.json", PACK_FILE);
    let mut answer = import_answer(true, &[], &[]);
    answer["missing_areas"] = serde_json::json!([{ "layer_id": "l1", "layer_name": "Sky\u{1b}[2J\u{202E}x", "area_kind": "device" }]);
    answer["effect_clashes"] = serde_json::json!([{ "file_name": "a.html", "title": "t", "reason": "r\u{9b}", "suggested_name": "New\u{1b}]0;hi\u{7}", "can_replace": true }]);
    let fake = Fake::new().answers("POST", PREVIEW, answer);
    let mut args = import_args(file.clone(), None);
    args.dry_run = true;
    let Output::Text(text) = stacks_import(&fake, &args, false).expect("previewed") else { panic!("text") };
    assert!(text.chars().all(|c| c == '\n' || !(c.is_control() || c == '\u{202E}')), "{text:?}");

    let fake = Fake::new().refuses("POST", IMPORT, 422, "layer l1\u{1b}[2J is bad", serde_json::json!({}));
    let error = stacks_import(&fake, &import_args(file, None), false).expect_err("refused").to_string();
    assert!(!error.contains('\u{1b}'), "{error:?}");
}

#[test]
fn a_run_without_replace_effects_never_asks_to_replace_an_effect() {
    let home = RunHome::new("stack-import-noflag");
    let file = home.write("in.canvas-stack.json", PACK_FILE);
    let stack = serde_json::json!({ "stack": { "id": "stack:Sunset", "rev": 1, "layers": [] } });
    let source = serde_json::json!({ "source": "<title>Sky</title>" });
    let first = Fake::new()
        .answers("POST", PREVIEW, import_answer(false, &["sky.html"], &[]))
        .answers("POST", IMPORT, import_answer(false, &["sky.html"], &[]))
        .answers("GET", "/api/v1/stacks/stack%3ASunset", stack)
        .answers("GET", "/api/v1/effects/html%3Asky/source", source.clone());
    stacks_import(&first, &import_args(file.clone(), Some("r3")), false).expect("imported");

    // Its own effect, then one that another run never made.
    for run in ["r3", "r4"] {
        let fake = Fake::new()
            .answers("POST", PREVIEW, import_answer(false, &["sky.html"], &["sky.html"]))
            .answers("GET", "/api/v1/effects/html%3Asky/source", source.clone())
            .refuses("POST", IMPORT, 409, "An effect is already called Sky.", serde_json::json!({}));
        let error = stacks_import(&fake, &import_args(file.clone(), Some(run)), false)
            .expect_err("refused")
            .to_string();
        assert!(error.contains("already called Sky"), "{run}: {error}");
        let sent: Vec<_> = fake.calls().into_iter().filter(|(_, path, _)| path == IMPORT).collect();
        let body: serde_json::Value = serde_json::from_str(sent[0].2.as_deref().unwrap()).unwrap();
        assert_eq!(body["replace_effects"], serde_json::json!(false), "{run}: {body}");
    }
}
