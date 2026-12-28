//! The daemon's integration tests, one module per file.
//!
//! One binary and not one per file: every test binary links the whole daemon, so an edit used to
//! link it about sixty times. Run one file with `cargo test -p canvas-daemon --test it api::`.
//!
//! The modules share one process and run side by side. A file that changes something the whole
//! process sees (an environment variable, the panic hook, a process-wide gate) has its own
//! `[[test]]` in `Cargo.toml` instead; the checks at the end hold both rules.

mod common;

mod api;
mod thumbnail_disk;
mod save_through;
mod api_examples;
mod app_cli;
mod capture_wiring;
mod chain_clash;
mod chain_detach;
mod cli_effects_check;
mod cli_fans;
mod console_window;
mod devices;
mod devices_unknown;
mod diag_check_route;
mod devices_rescan;
mod effects_cli;
mod effects_editor;
mod effects_flash;
mod effects_import;
mod error_codes;
mod exit_lines;
mod fake_settings_hang;
mod fakes_safety;
mod fan_service_age;
mod faults;
mod frame_latest;
mod fuzz_preview;
mod fuzz_saved_files;
mod hardware;
mod header_read_bound;
mod hello_refusal;
mod identify_log;
mod lights;
mod pattern_fit_vectors;
mod patterns;
mod patterns_case;
mod peripheral_background;
mod peripheral_idle;
mod peripherals;
mod peripherals_fakes;
mod pipe_timeouts;
mod preview_cli;
mod preview_group;
mod request_bodies;
mod rescan_supervisor;
mod ring_black_paint;
mod ring_route;
mod save_errors;
mod saved_files;
mod stack_follow;
mod stack_pack;
mod stacks;
mod start_decision_log;
mod starter_templates;
mod unchecked_state;
mod untested_drivers;
mod wave1;
mod white_effect;
mod zone_resize;

use std::collections::BTreeSet;
use std::path::Path;

/// What a module of this binary must not name, and why. A file that needs one of these gets its
/// own `[[test]]` entry in `Cargo.toml`.
const PROCESS_WIDE: &[(&str, &str)] = &[
    ("env::set_var", "an environment variable is seen by every test"),
    ("env::remove_var", "an environment variable is seen by every test"),
    ("set_current_dir", "the working directory is seen by every test"),
    ("global_allocator", "a process has one allocator"),
    ("set_hook", "a process has one panic hook"),
    ("install_panic_hook", "a process has one panic hook"),
    ("set_global_default", "a process has one global subscriber"),
    ("canvas_daemon::logging", "a process has one global subscriber"),
    (".init()", "a process has one global subscriber"),
    ("try_init()", "a process has one global subscriber"),
    ("global_logs", "the global capture holds the lines of every test, and the keeper of a scoped one takes its place"),
    ("current_exe", "a child that is this binary looks its test up by name"),
    ("storage::write_gate;", "the gate stops every test's writes; use write_gate_in"),
    ("write_gate()", "the gate stops every test's writes; use write_gate_in"),
    ("bundle_gate", "the gate stops every test's bundle"),
    ("gate.hold()", "a parked save holds the save lock of the whole process"),
    ("note_resume", "a resume resets every live OpenRGB adapter"),
    ("power::on_resume", "a resume resets every live OpenRGB adapter"),
    ("PowerEvent::Resume", "a resume resets every live OpenRGB adapter"),
    ("set_counts_for_test", "the first call wins for the process"),
    ("first_run::maybe_run", "the first run has one running flag for the process"),
];

fn tests_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests")
}

/// The modules this file declares. One behind an attribute (`#[cfg(..)]`) is left out: it may not
/// be compiled, so it does not count as run.
fn modules() -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut previous = "";
    for line in include_str!("it.rs").lines() {
        if let Some(name) = line.strip_prefix("mod ").and_then(|rest| rest.strip_suffix(';')) {
            if name != "common" && !previous.starts_with("#[") {
                names.insert(name.to_string());
            }
        }
        previous = line;
    }
    names
}

/// The files `Cargo.toml` gives a binary of their own.
fn own_binaries() -> BTreeSet<String> {
    include_str!("../Cargo.toml")
        .lines()
        .filter_map(|line| line.strip_prefix("path = \"tests/")?.strip_suffix(".rs\""))
        .filter(|name| *name != "it")
        .map(str::to_string)
        .collect()
}

/// Cargo no longer finds the test files by itself (`autotests = false`), so a file nobody lists
/// would never run and nothing would fail.
#[test]
fn every_test_file_runs_in_exactly_one_binary() {
    // A folder counts too: Cargo used to run `tests/<name>/main.rs` by itself.
    let files: BTreeSet<String> = std::fs::read_dir(tests_dir())
        .expect("the tests folder")
        .map(|entry| entry.expect("an entry").path())
        .filter(|path| path.is_dir() || path.extension().is_some_and(|e| e == "rs"))
        .filter_map(|path| path.file_stem().and_then(|s| s.to_str()).map(str::to_string))
        .filter(|name| name != "it" && name != "common")
        .collect();
    let (modules, own) = (modules(), own_binaries());
    assert!(!modules.is_empty() && !own.is_empty(), "the two lists could not be read");
    let both: Vec<_> = modules.intersection(&own).collect();
    assert!(both.is_empty(), "in tests/it.rs and in Cargo.toml: {both:?}");
    let listed: BTreeSet<String> = modules.union(&own).cloned().collect();
    let missing: Vec<_> = files.difference(&listed).collect();
    assert!(
        missing.is_empty(),
        "these test files run nowhere; add `mod <name>;` to tests/it.rs: {missing:?}"
    );
}

/// The modules run side by side in one process, so none of them may change what the process shares.
#[test]
fn no_module_changes_what_the_whole_process_shares() {
    let mut found = Vec::new();
    let mut files: Vec<String> = modules().iter().map(|name| format!("{name}.rs")).collect();
    files.push("common/mod.rs".to_string());
    for file in files {
        let source = std::fs::read_to_string(tests_dir().join(&file)).expect("the module's file");
        // The shared helper holds the two subscribers the tests may install; which test may use
        // the global one is checked in the modules.
        let shared = file == "common/mod.rs";
        for (number, line) in source.lines().enumerate() {
            // A comment, and not the `//` of a URL.
            let code = if line.trim_start().starts_with("//") { "" } else { line.split(" // ").next().unwrap_or("") };
            for (what, why) in PROCESS_WIDE {
                if shared && ["set_global_default", "global_logs"].contains(what) {
                    continue;
                }
                if code.contains(what) {
                    found.push(format!("tests/{file}:{} names {what}: {why}", number + 1));
                }
            }
        }
    }
    assert!(
        found.is_empty(),
        "give the file its own [[test]] in Cargo.toml:\n{}",
        found.join("\n")
    );
}
