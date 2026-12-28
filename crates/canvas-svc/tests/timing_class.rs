//! The `cause:timing-test` class check (docs/bug-classes/timing-test.md; #36 #39 #45 #47 #51 #55 #59 #66).
//!
//! A test that reads its verdict off a real clock fails when a busy machine delays it. This scan
//! runs over the repo's own test code on every `cargo test --workspace` (so in CI) and flags two
//! shapes:
//!
//! 1. A wall-clock upper bound: a measured duration compared with `<` or `<=` against a budget
//!    (`started.elapsed() < ...`, `took < ...`, `waited <= ...`, `.as_millis() < ...`).
//! 2. Sleep-then-assert: a `sleep(` followed within three lines by an `assert`, which asserts that
//!    something happened by the time a sleep ended.
//!
//! Every hit must be on the commented allow-list below, one entry per line, and every entry names
//! why that line is safe. The scan fails on an entry that matches no line, so the list cannot
//! collect dead entries.
//!
//! What it cannot catch (it reads text, one line at a time):
//! - product code with a clock in it (#36 was a flush limit, #66 a whole-second comparison);
//! - a bound with no literal in the test (#51 scaled one timed sample, with no `<` on a clock);
//! - a bound written the other way round (`budget > took`), through a helper, or on a clock
//!   variable with a name that is not listed in [`CLOCK_WORDS`];
//! - a sleep and its assert more than three lines apart, or a `recv_timeout` / poll loop that is
//!   too short for a busy machine (a `while t.elapsed() < limit {` line is the limit of such a
//!   loop, not a verdict, and is not flagged);
//! - a second identical line in a file that already has an allow-list entry for that text: the
//!   entry matches by text, so the new line is allowed with it;
//! - web tests (`findBy*` timeouts, #59): `app/web/vitest.setup.ts` and its test own that;
//! - a missing log line (#45/#55): the mechanism is unknown.
//!
//! Test code is: any file in a `tests/` folder, `tests.rs`, `*_tests.rs`, a file that a `lib.rs`
//! or `main.rs` declares as `#[cfg(test)] mod name;` (e.g. `canvas-core/src/cpu.rs`), and the
//! part of a source file from its last `#[cfg(test)] mod` on. Comment lines never count.

use std::fs;
use std::path::{Path, PathBuf};

/// Names of a measured duration. A line that compares one of these with `<` or `<=` is a bound.
const CLOCK_WORDS: &[&str] = &[
    "elapsed()",
    "elapsed",
    "took",
    "waited",
    "taken",
    // A longest-gap measurement (#520: `stall < 600` on the longest stretch a ticker went without running).
    "stall",
    "stalled",
    "stall_ms",
    "longest_stall",
    "longest_stall_ms",
    "as_millis()",
    "as_secs_f64()",
    "as_secs_f32()",
    "as_secs()",
    "as_micros()",
];

// The ratio shape of #39 (`percent < 0.05`) is NOT in the list: a CPU percentage has no
// distinctive word to match, and a bare `percent` or `ratio` would flag product maths. It is a
// limit of the scan, listed in docs/bug-classes/timing-test.md.

/// Accessors that may sit between the clock word and the comparison.
const ACCESSORS: &[&str] = &[".as_millis()", ".as_secs_f64()", ".as_secs_f32()", ".as_secs()", ".as_micros()"];

/// Allow-list for rule 1 (wall-clock bound): (path suffix, text the line must contain, why).
///
/// Three kinds of reason: "hang guard" (the bound is many times the work, so only a hang fails it),
/// "the property" (the bound is what the test is about), and "open" (a real sibling of the class,
/// listed in docs/bug-classes/timing-test.md and not yet fixed; deleting its entry is the fix's last step).
const BOUND_ALLOWED: &[(&str, &str, &str)] = &[
    ("canvas-html/tests/stuck.rs", "started.elapsed() < WAITED", "hang guard: the script runs for some ten seconds and the caller stops waiting at its limit plus 3 s (#1150)"),
    ("canvas-html/tests/stuck.rs", "again.elapsed() < Duration::from_millis(500)", "hang guard: a refusal from memory starts no thread; a second start would wait 5 s (#1150)"),
    ("canvas-html/tests/stuck.rs", "after.elapsed() < Duration::from_millis(500)", "hang guard: an effect that is off is not called; a call would wait 3 s (#1150)"),
    ("canvas-html/tests/stuck.rs", "started.elapsed() < Duration::from_secs(120)", "hang guard: a poll for a thread that ends after some ten seconds (#1150)"),
    ("canvas-core/tests/stuck_effect.rs", "started.elapsed() < Duration::from_secs(8)", "hang guard: the script runs for some ten seconds and the caller stops waiting at its limit plus 3 s (#1150)"),
    ("canvas-daemon/tests/effects_stuck.rs", "started.elapsed() < Duration::from_secs(9)", "hang guard: the script runs for some ten seconds and the caller stops waiting at its limit plus 3 s (#1150)"),
    ("canvas-daemon/tests/effects_stuck.rs", "started.elapsed() < Duration::from_secs(8)", "hang guard: the script runs for some ten seconds and the caller stops waiting at its limit plus 3 s (#1150)"),
    ("canvas-daemon/tests/effects_stuck.rs", "started.elapsed() < Duration::from_secs(1)", "hang guard: a file that is skipped is only read; loading it would wait 5 s (#1150)"),
    ("canvas-adapters/tests/openrgb_protocol6.rs", "started.elapsed() >= Duration::from_secs(15)", "safe: tokio's paused clock (start_paused) moves to the call's 15 s bound exactly and no further; the bound is the property under test (the call's bound only), #290"),
    ("canvas-adapters/tests/openrgb_protocol6.rs", "started.elapsed() < Duration::from_millis(100)", "safe: tokio's paused clock (start_paused) moves only when every task waits; the rescan ends on the ACK with no timer, so no virtual time passes, and protocol 5's 1.5 s window would fail it, #290"),
    ("canvas-adapters/tests/openrgb_protocol6.rs", "started.elapsed() < Duration::from_secs(1)", "safe: tokio's paused clock (start_paused); the ACK refuses the request at once, and the 5 s reply timeout it replaces would fail it, #290"),
    ("canvas-core/src/arrangement.rs", "elapsed < std::time::Duration::from_secs(5)", "hang guard: the map walk takes well under a millisecond; the old walk of 10^10 cells takes over a minute"),
    ("canvas-daemon/src/cli/tests.rs", "elapsed.as_millis() < 5_000", "hang guard: 5 s against a check that must stop at its first frame"),
    ("canvas-daemon/src/user_effects.rs", "took < std::time::Duration::from_secs(5)", "hang guard: a 400 ms render budget against a 30 s frame budget; 5 s means the frame was not held to the budget"),
    ("canvas-daemon/src/user_effects.rs", "took < budget + std::time::Duration::from_secs_f64(frame_est)", "measured: the render is held to its budget plus one frame, where the frame is the built effect's own cost (best of three samples after a warm-up), so the slack follows the machine; a stall longer than that fails the test (#51)"),
    ("canvas-daemon/tests/scenes.rs", "start.elapsed() < Duration::from_secs(20)", "hang guard: a 20 s deadline on a poll loop for a brightness change that lands within one frame"),
    ("canvas-daemon/tests/quit.rs", "started.elapsed() < Duration::from_secs(15)", "open: a child process must serve its API within 15 s on a loaded runner"),
    ("canvas-adapters/tests/openrgb_rescan.rs", "assert!(started.elapsed() < Duration::from_secs(2), \"waited past the first window", "open: pins the rescan's 1.5 s first window (no list change means detection did not start); 0.5 s slack over the window it asserts, #290"),
    ("canvas-adapters/tests/openrgb_rescan.rs", "assert!(took >= Duration::from_secs(3) && took < Duration::from_secs(5)", "open: pins the 3 s detection cap set for this test: the call must return at the cap, not before and not long after; 2 s slack, #290"),
    ("canvas-daemon/tests/quit.rs", "took <= EXIT_DEADLINE", "the property: the daemon's own exit deadline"),
    ("canvas-daemon/tests/engine_calls.rs", "answer.took < Duration::from_millis(250)", "the property: the settings route must answer well inside the route's own 500 ms bound on the render engine, or a reader that holds the store's lock across the engine wait shows up (that way it waits about 390 ms)"),
    ("canvas-html/tests/effects.rs", "started.elapsed().as_millis() <= 2_000", "hang guard: a frame after a runaway loop must not be stuck as well; 2 s"),
    ("canvas-html/tests/effects.rs", "elapsed.as_millis() < 30 * canvas_html::FRAME_BUDGET_MS as u128", "hang guard: 30 frames against 30 frame budgets of the engine"),
    ("canvas-html/tests/effects.rs", "elapsed.as_millis() < canvas_html::LOAD_BUDGET_MS as u128", "safe: the memory-limit shapes reach 256 MB in 0 to about 0.25 s against a 2 s load budget (an 8x margin), and the test reads a `Script` error, which the runtime only makes when the deadline did not fire; the bound catches a future engine slow enough for the clock to be the limit instead"),
    ("canvas-html/tests/effects.rs", "elapsed.as_millis() < canvas_html::FRAME_BUDGET_MS as u128", "safe: the frame's 8 MB chunks reach 256 MB in about 7 ms against a 100 ms frame budget (a 14x margin), and the test reads a `Script` error, which the runtime only makes when the deadline did not fire"),
];

/// Allow-list for rule 2 (sleep-then-assert): (path suffix, text the sleep line or the three lines after it must contain, why).
///
/// "safe" reasons: the sleep is a minimum (a slow runner only waits longer), or the assert is about
/// something that did NOT happen (slowness hides a failure, it cannot make one), or the sleep is
/// inside a loop that polls to a deadline. "open" means the sleep stands in for a state the code is
/// expected to reach in time, which a stalled runner can miss: a real sibling, not yet fixed.
const SLEEP_ASSERT_ALLOWED: &[(&str, &str, &str)] = &[
    ("canvas-adapters/tests/openrgb_protocol6.rs", "sleep(Duration::from_millis(500))", "safe: tokio's paused clock (start_paused); the sleep is the sampling step of a loop that reads the list every virtual 500 ms during a detection, and the assert reads every sample, #290"),
    ("canvas-adapters/tests/openrgb_protocol6.rs", "sleep(Duration::from_secs(1))", "safe: tokio's paused clock (start_paused); the sleep is the sampling step of a loop over a virtual minute, and the assert reads every sample, #290"),
    ("canvas-daemon/tests/devices_rescan.rs", "sleep(Duration::from_millis(500))", "safe: tokio's paused clock (start_paused); the sleep is the sampling step of a loop that checks the daemon's list during a detection, and the assert reads every sample, #290"),
    ("canvas-adapters/tests/openrgb_rescan.rs", "tokio::time::sleep(Duration::from_millis(100)).await;", "absence check: a SET_CUSTOM_MODE that must NOT be sent; the frame write before it has already returned, so 100 ms gives a wrong extra write time to land, #290"),
    ("canvas-daemon/tests/devices_rescan.rs", "sleep(Duration::from_secs(5))", "safe: tokio's paused clock (start_paused) moves exactly 5 virtual seconds, one refresh of the supervisor; a slow runner cannot overshoot it, #290"),
    ("canvas-daemon/tests/devices_rescan.rs", "sleep(Duration::from_secs(1))", "safe: tokio's paused clock (start_paused) moves exactly 1 virtual second, inside a detection that lasts 6; asserts the removal has NOT happened yet, #290"),
    ("canvas-daemon/src/scene_migration.rs", "sleep(std::time::Duration::from_millis(30))", "safe: lets the clock move so a same-bytes rewrite of the file shows as a new mtime; a slower runner only widens the gap"),
    ("canvas-daemon/src/storage.rs", "std::thread::sleep(std::time::Duration::from_millis(30))", "safe: lets the clock move so a same-bytes rewrite of layouts.json shows as a new mtime; a slower runner only widens the gap"),
    ("attack_shark_x6/hid_cache.rs", "sleep(Duration::from_millis(350))", "safe: sleeps past a 300 ms TTL; a slower runner only ages the cache more"),
    ("canvas-adapters/tests/adapters_tests.rs", "sleep(Duration::from_millis(1700))", "safe: sleeps past the repeat interval; slowness only passes it further"),
    ("canvas-core/src/cpu.rs", "sleep(Duration::from_millis(10))", "safe: the poll loop that waits for the engine to park, with a 10 s deadline"),
    ("canvas-daemon/src/logging.rs", "|| std::thread::sleep(std::time::Duration::from_secs(5))", "the property: the sleep is the stuck step run_bounded must give up on"),
    ("canvas-daemon/src/peripherals.rs", "sleep(Duration::from_millis(200))", "safe: asserts the gated sink has NOT written yet"),
    ("canvas-daemon/src/peripherals.rs", "sleep(Duration::from_millis(5))", "absence check: polls up to 500 ms for a second kept-values write to reach the disk while the first is parked, and asserts none did (the writer mutex holds it back); a slower runner only gives a wrong second write more time to show, #241"),
    ("canvas-daemon/src/thumbnail.rs", "sleep(std::time::Duration::from_millis(100))", "safe: asserts a waiting task has NOT finished"),
    ("canvas-daemon/src/thumbnail.rs", "sleep(retry * 3)", "safe: sleeps past the retry interval; slowness only passes it further"),
    ("canvas-daemon/tests/scenes.rs", "sleep(Duration::from_millis(10))", "safe: the poll loop that waits for the engine to follow a light patch, with a 20 s deadline"),
    ("canvas-daemon/tests/scenes.rs", "sleep(Duration::from_secs(59))", "safe: tokio's paused clock (start_paused) moves exactly 59 s of virtual time; a slow runner cannot overshoot it"),
    ("canvas-daemon/tests/scenes.rs", "sleep(Duration::from_secs(2))", "safe: tokio's paused clock (start_paused) moves exactly 2 s of virtual time; a slow runner cannot overshoot it"),
    ("canvas-daemon/tests/peripheral_idle.rs", "sleep(base + Duration::from_millis(40))", "safe: sleeps past the first backoff wait and asserts it is over; a slower runner only waits longer (#127)"),
    ("canvas-daemon/tests/peripherals.rs", "sleep(Duration::from_millis(2200))", "safe: sleeps past the 2 s read cache #7 removed and asserts a second device read did NOT happen; a slower runner only waits longer (#7)"),
    ("canvas-daemon/tests/api.rs", "sleep(retry * 2)", "safe: sleeps past the retry interval; slowness only passes it further"),
    ("canvas-daemon/tests/api.rs", "from_millis(60)", "safe: tokio's paused clock (start_paused) advances virtual time to the onboarding timer; a slow runner cannot move the verdict (#72)"),
    ("canvas-daemon/tests/api.rs", "from_millis(70)", "safe: tokio's paused clock (start_paused) advances virtual time to the onboarding timer; a slow runner cannot move the verdict (#72)"),
    ("canvas-daemon/tests/api.rs", "from_millis(250)", "safe: tokio's paused clock (start_paused) advances virtual time to the onboarding timer; a slow runner cannot move the verdict (#72)"),
    ("canvas-daemon/tests/api.rs", "from_millis(300)", "safe: tokio's paused clock (start_paused) advances virtual time past the cancelled timer; a slow runner cannot move the verdict (#72)"),
    ("canvas-daemon/tests/engine_calls.rs", "sleep(Duration::from_millis(150))", "safe: the sleep lets the daemon's copy of the engine's numbers go stale (that copy's bound is 50 ms); the route answers with the copy either way, and a slower runner only ages it more"),
    ("canvas-daemon/tests/engine_calls.rs", "sleep(Duration::from_millis(20))", "safe: the poll loops that wait for the watcher to ask the engine and for the route to show the engine's change, each with a deadline that fails the test"),
    ("canvas-daemon/tests/engine_calls.rs", "sleep(Duration::from_millis(100))", "safe: the sleep lets the writer reach the store's lock behind the stuck scenes request; the route's own answer is what the test measures, and a slower runner only delays that"),
    ("canvas-daemon/tests/exit_lines.rs", "sleep(Duration::from_millis(100))", "safe: the poll loop of a child exit, with a 20 s deadline that panics"),
    ("canvas-daemon/tests/wave1.rs", "sleep(std::time::Duration::from_secs(2))", "open: 2 s for an engine to park, then asserts it parked; a state reached in about 100 ms"),
    ("canvas-svc/src/openrgb_tests.rs", "sleep(Duration::from_millis(200))", "safe: the poll loop breaks when the boot color is written"),
    ("canvas-svc/src/openrgb_tests.rs", "sleep(between)", "open: a real sleep between two steps that run on synthetic clocks, to let the fake OpenRGB server see the first write; whether a stalled runner needs longer is not traced (UNKNOWN)"),
    ("canvas-svc/src/update_install_tests.rs", "sleep(Duration::from_millis(10))", "safe: the poll loop of a killed child, with a 10 s deadline that fails"),
    ("canvas-svc/src/update_install_tests.rs", "sleep(Duration::from_millis(300))", "safe: asserts a suspended setup has NOT run"),
    ("app/src-tauri/src/update/tests.rs", "sleep(Duration::from_millis(500))", "safe: the settle window after an aborted download; the assert checks that the fake server wrote NO more bytes during it, which a slower runner can only make more true, #752"),
    ("canvas-daemon/tests/blocking_saves.rs", "tokio::time::sleep(Duration::from_millis(10)).await;", "safe: the poll loop for the dropped save's memory update, with a 10 s deadline that fails"),
];

#[derive(Debug, PartialEq, Eq)]
struct Finding {
    file: String,
    line: usize,
    rule: u8,
    text: String,
}

/// Which allow-list entries suppressed a finding: (list id, index). 1 = bound, 2 = sleep.
type Used = Vec<(u8, usize)>;

fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with("//")
}

/// The code part of a line: a trailing `// comment` is cut off.
fn code_of(line: &str) -> &str {
    match line.find("//") {
        Some(at) => &line[..at],
        None => line,
    }
}

/// Whether `code` compares a measured duration with `<` or `<=`.
fn has_wall_clock_bound(code: &str) -> bool {
    for word in CLOCK_WORDS {
        let mut from = 0;
        while let Some(at) = code[from..].find(word) {
            let start = from + at;
            let mut rest = &code[start + word.len()..];
            from = start + word.len();
            // The word must be a whole name: `elapsed` in `time_elapsed_total` is another name.
            let before = code[..start].chars().next_back();
            if before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
                continue;
            }
            if rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') {
                continue;
            }
            // `elapsed().as_millis()`: an accessor between the word and the comparison.
            loop {
                let trimmed = rest.trim_start();
                match ACCESSORS.iter().find(|a| trimmed.starts_with(*a)) {
                    Some(a) => rest = &trimmed[a.len()..],
                    None => break,
                }
            }
            let rest = rest.trim_start();
            // `<` or `<=`, but not `<<`, `<-`, a generic `<T>` or a closing `</`.
            if let Some(after) = rest.strip_prefix('<') {
                let after = after.strip_prefix('=').unwrap_or(after);
                if after.starts_with(' ')
                    || after.starts_with(|c: char| c.is_ascii_digit())
                    || after.starts_with("std::")
                    || after.starts_with("Duration")
                {
                    return true;
                }
            }
        }
    }
    false
}

fn allowed(list: &[(&str, &str, &str)], id: u8, rel: &str, line: &str, used: &mut Used) -> bool {
    let mut hit = false;
    for (i, (suffix, text, _why)) in list.iter().enumerate() {
        if rel.ends_with(suffix) && line.contains(text) {
            used.push((id, i));
            hit = true;
        }
    }
    hit
}

/// Whether the file is test code from its first line. `test_only` holds the files a `lib.rs` or
/// `main.rs` declares as `#[cfg(test)] mod name;` (their file need not be named like a test, e.g.
/// `canvas-core/src/cpu.rs`).
fn is_test_file(rel: &str, test_only: &[String]) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    rel.contains("/tests/") || name == "tests.rs" || name.ends_with("_tests.rs") || test_only.iter().any(|t| t == rel)
}

/// The files that `rel` (a `lib.rs` or `main.rs`) declares as `#[cfg(test)] mod name;`, as
/// repo-relative paths.
fn test_only_modules(rel: &str, text: &str) -> Vec<String> {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    if name != "lib.rs" && name != "main.rs" {
        return Vec::new();
    }
    let dir = rel.rsplit_once('/').map_or("", |(d, _)| d);
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let attr = line.trim_start();
        // `#[cfg(test)]` or `#[cfg(all(test, windows))]`.
        if !(attr.starts_with("#[cfg(") && attr.contains("test")) {
            continue;
        }
        let Some(next) = lines.get(i + 1) else { continue };
        let next = next.trim();
        let decl = next.strip_prefix("pub(crate) ").or_else(|| next.strip_prefix("pub ")).unwrap_or(next);
        if let Some(module) = decl.strip_prefix("mod ").and_then(|m| m.strip_suffix(';')) {
            out.push(format!("{dir}/{}.rs", module.trim()));
        }
    }
    out
}

/// Scans one file's text. `rel` is the repo-relative path with `/` separators.
fn scan_text_used(rel: &str, text: &str, test_only: &[String], used: &mut Used) -> Vec<Finding> {
    let lines: Vec<&str> = text.lines().collect();
    let first_test_line = if is_test_file(rel, test_only) {
        0
    } else {
        // The test module: the last `#[cfg(test)]` line whose next line opens a `mod`. A `#[cfg(test)]`
        // on a single item in the middle of product code does not start test code.
        let starts_module = |at: usize| {
            lines.get(at + 1).is_some_and(|next| {
                let next = next.trim_start();
                next.starts_with("mod ") || next.starts_with("pub mod ") || next.starts_with("pub(crate) mod ")
            })
        };
        match (0..lines.len()).rev().find(|&at| lines[at].trim_start().starts_with("#[cfg(test)]") && starts_module(at)) {
            Some(at) => at,
            None => return Vec::new(),
        }
    };
    let mut found = Vec::new();
    for (i, raw) in lines.iter().enumerate().skip(first_test_line) {
        if is_comment(raw) {
            continue;
        }
        let code = code_of(raw);
        // `while t.elapsed() < limit {`: the limit on a wait for a condition, not a verdict.
        let waits_for_a_condition = code.trim_start().starts_with("while ");
        if !waits_for_a_condition && has_wall_clock_bound(code) && !allowed(BOUND_ALLOWED, 1, rel, raw, used) {
            found.push(Finding { file: rel.to_string(), line: i + 1, rule: 1, text: raw.trim().to_string() });
        }
        if code.contains("sleep(") && !code.contains("fn ") {
            let following: Vec<&str> =
                lines.iter().skip(i + 1).copied().filter(|l| !l.trim().is_empty() && !is_comment(l)).take(3).collect();
            let asserts_soon = following.iter().any(|l| l.trim_start().starts_with("assert"));
            // An allow-list entry for a sleep matches the sleep line or the three lines after
            // it, so two identical sleeps in one file can have different entries.
            let window = format!("{raw}
{}", following.join("
"));
            if asserts_soon && !allowed(SLEEP_ASSERT_ALLOWED, 2, rel, &window, used) {
                found.push(Finding { file: rel.to_string(), line: i + 1, rule: 2, text: raw.trim().to_string() });
            }
        }
    }
    found
}

fn scan_text(rel: &str, text: &str) -> Vec<Finding> {
    scan_text_used(rel, text, &[], &mut Vec::new())
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn skipped_dir(name: &str) -> bool {
    matches!(name, "target" | "node_modules" | "examples" | ".git" | "out" | ".next" | "fixtures")
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if !skipped_dir(&name) {
                collect(&path, out);
            }
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

fn scan_repo() -> (usize, Vec<Finding>, Used) {
    let root = repo_root();
    let mut files = Vec::new();
    collect(&root.join("crates"), &mut files);
    // The tray's own test code (`app/src-tauri/src`): the same class, another area (#242).
    collect(&root.join("app/src-tauri/src"), &mut files);
    let mut read = Vec::new();
    for path in &files {
        let rel = path
            .strip_prefix(&root)
            .unwrap_or(path)
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        let rel = rel.trim_start_matches("../").to_string();
        // Lossy: a non-UTF-8 byte must not hide a file from the scan.
        let text = String::from_utf8_lossy(&fs::read(path).expect("read a source file")).into_owned();
        read.push((rel, text));
    }
    let test_only: Vec<String> = read.iter().flat_map(|(rel, text)| test_only_modules(rel, text)).collect();
    let mut found = Vec::new();
    let mut used = Used::new();
    for (rel, text) in &read {
        // This file names every pattern it scans for; it is not a test of a clock.
        if rel.ends_with("canvas-svc/tests/timing_class.rs") {
            continue;
        }
        found.extend(scan_text_used(rel, text, &test_only, &mut used));
    }
    (files.len(), found, used)
}

#[test]
fn no_test_reads_its_verdict_off_a_wall_clock_unless_the_line_says_why() {
    let (scanned, found, used) = scan_repo();
    assert!(scanned > 50, "the scan found only {scanned} files: the roots moved?");
    let report: Vec<String> = found
        .iter()
        .map(|f| {
            let what = match f.rule {
                1 => "a wall-clock upper bound in a test (count events, inject a clock, or allow-list the line with a reason)",
                _ => "sleeps, then asserts (wait for the condition, or allow-list the line with a reason)",
            };
            format!("{}:{}: {what}: {}", f.file, f.line, f.text)
        })
        .collect();
    assert!(report.is_empty(), "timing-test findings ({} files scanned):\n{}", scanned, report.join("\n"));
    let mut stale = Vec::new();
    for (id, list) in [(1u8, BOUND_ALLOWED), (2u8, SLEEP_ASSERT_ALLOWED)] {
        for (i, (suffix, text, why)) in list.iter().enumerate() {
            if !used.contains(&(id, i)) {
                stale.push(format!("{suffix}: `{text}` ({why})"));
            }
        }
    }
    assert!(stale.is_empty(), "allow-list entries that matched no line (delete them):\n{}", stale.join("\n"));
}

// ---- the scanner itself: each rule fires on the shape of the bug it exists for ----

fn rules(rel: &str, text: &str) -> Vec<u8> {
    scan_text(rel, text).iter().map(|f| f.rule).collect()
}

#[test]
fn rule_1_catches_a_bound_on_a_measured_duration() {
    for bad in [
        "assert!(started.elapsed() < Duration::from_millis(500));",
        "assert!(took < budget + Duration::from_millis(400), \"slow\");",
        "assert!(t.elapsed().as_millis() < 50);",
        "assert!(waited <= std::time::Duration::from_secs(1));",
        "assert!(start.elapsed().as_secs_f64() < 0.5);",
        // #520: the verdict of a test that measured the longest stretch a ticker did not run.
        "assert!(stall < 600, \"the runtime ran no other task for {stall} ms during the rescan ({took:?} in all)\");",
        "assert!(longest_stall_ms <= 600);",
        "assert!(stalled < Duration::from_millis(600));",
    ] {
        let src = format!("fn t() {{\n    {bad}\n}}\n");
        assert_eq!(rules("crates/x/tests/a.rs", &src), vec![1], "{bad}");
    }
}

#[test]
fn rule_1_leaves_other_comparisons_alone() {
    for fine in [
        "assert!(took > Duration::from_millis(100));",
        "assert!(count < 5);",
        "let v: Vec<Duration> = Vec::new();",
        "let x = elapsed_total < 3;",
        "assert!(finished_at >= started);",
        "// assert!(started.elapsed() < Duration::from_millis(500));",
        "let a = took << 2;",
    ] {
        let src = format!("fn t() {{\n    {fine}\n}}\n");
        assert!(rules("crates/x/tests/a.rs", &src).is_empty(), "{fine}");
    }
}

#[test]
fn rule_1_reads_only_test_code_of_a_source_file() {
    let product = "fn f() {\n    if t.elapsed() < limit { return; }\n}\n";
    assert!(rules("crates/x/src/a.rs", product).is_empty(), "product code is not scanned");
    let with_tests =
        "fn f() {}\n#[cfg(test)]\nmod tests {\n    fn t() {\n        assert!(t.elapsed() < Duration::from_secs(1));\n    }\n}\n";
    assert_eq!(rules("crates/x/src/a.rs", with_tests), vec![1]);
    assert_eq!(rules("crates/x/src/a_tests.rs", "fn t() {\n    assert!(took < budget);\n}\n"), vec![1]);
}

#[test]
fn rule_2_catches_a_sleep_followed_by_an_assert() {
    let bad = "fn t() {\n    std::thread::sleep(Duration::from_millis(50));\n    assert!(done());\n}\n";
    assert_eq!(rules("crates/x/tests/a.rs", bad), vec![2]);
    let far = "fn t() {\n    sleep(d);\n    a();\n    b();\n    c();\n    d();\n    assert!(done());\n}\n";
    assert!(rules("crates/x/tests/a.rs", far).is_empty(), "an assert four statements on is not the sleep's");
    let poll = "fn t() {\n    while !done() { std::thread::sleep(d); }\n    assert!(done());\n}\n";
    assert_eq!(
        rules("crates/x/tests/a.rs", poll),
        vec![2],
        "the text scan cannot tell a poll loop from a bare sleep: allow-list it"
    );
}

#[test]
fn an_allow_list_entry_applies_to_its_file_and_line_only() {
    let mut used = Used::new();
    let line = "assert!(x.elapsed() < Duration::from_secs(1));";
    assert!(!allowed(&[("crates/x/tests/a.rs", "x.elapsed()", "why")], 1, "crates/y/tests/a.rs", line, &mut used));
    assert!(used.is_empty());
    assert!(allowed(&[("crates/x/tests/a.rs", "x.elapsed()", "why")], 1, "crates/x/tests/a.rs", line, &mut used));
    assert_eq!(used, vec![(1, 0)]);
}

#[test]
fn a_file_declared_as_a_cfg_test_module_is_test_code_from_its_first_line() {
    let lib = "pub mod a;
#[cfg(all(test, windows))]
mod cpu;
#[cfg(test)]
pub(crate) mod b_tests;
#[cfg(test)]
mod inline {
}
";
    assert_eq!(
        test_only_modules("crates/x/src/lib.rs", lib),
        vec!["crates/x/src/cpu.rs".to_string(), "crates/x/src/b_tests.rs".to_string()]
    );
    assert!(test_only_modules("crates/x/src/other.rs", lib).is_empty());
    let body = "fn t() {
    assert!(started.elapsed() < Duration::from_secs(1));
}
";
    let test_only = vec!["crates/x/src/cpu.rs".to_string()];
    assert_eq!(scan_text_used("crates/x/src/cpu.rs", body, &test_only, &mut Used::new()).len(), 1);
    assert!(scan_text_used("crates/x/src/other.rs", body, &test_only, &mut Used::new()).is_empty());
}
