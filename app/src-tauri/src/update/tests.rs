//! Update tests, all on fakes: the rules and files as plain functions, and the plugin against a fake
//! release server on 127.0.0.1 (tauri's mock runtime, no window, no installer, no real network).
//! The keys under `tests/fixtures/update` are test-only.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use canvas_proto::tauri::{
    CheckFailReason, EditorChoice, TrayPrefs, UpdateChannel, UpdateInfo, UpdatePhase, UpdateState,
};
use semver::Version;
use tauri::test::{mock_builder, mock_context, noop_assets, MockRuntime};
use time::OffsetDateTime;
use url::Url;

use super::launch::{self, LaunchError, RunError, Started};
use super::rules::{self, DownloadPolicy};
use super::state::{self, LastResult, Stored};
use super::*;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/update");

/// How long the fake server waits for a request that never comes. A connection that sends
/// nothing must not hold a thread for the rest of the run (#242).
const SERVER_READ_DEADLINE: std::time::Duration = std::time::Duration::from_secs(5);

/// How long a response that promises a body keeps the connection open without sending it. The
/// client waits for its own deadline; the server holds on past it (#242).
const HOLD_FOREVER: Duration = Duration::from_secs(600);

/// The download deadline the tests use. The production's fifteen minutes would hold a test that
/// waits for a server that never answers (#242); this one fails the test instead.
const TEST_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(10);

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(Path::new(FIXTURES).join(name)).unwrap_or_else(|e| panic!("fixture {name}: {e}"))
}

fn fixture_text(name: &str) -> String {
    String::from_utf8(fixture(name)).unwrap().trim().to_string()
}

fn v(s: &str) -> Version {
    s.parse().unwrap()
}

fn at(s: &str) -> OffsetDateTime {
    state::parse(s).unwrap()
}

// ---- a temp folder that cleans up after itself ----

static COUNTER: AtomicU32 = AtomicU32::new(0);

struct TempDir(PathBuf);

/// Empties `dir` and makes it again.
///
/// A run that was killed leaves its folder behind, with the state file and the result
/// file in it. The next run with the same process id and the same counter takes the same
/// folder and reads those leftovers: a stale `update-result.json` is a report of an
/// earlier install, and the test's verdict turns on it (#242).
fn fresh_dir(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).unwrap();
}

impl TempDir {
    fn new() -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("canvas-rgb-update-test-{}-{n}", std::process::id()));
        fresh_dir(&dir);
        TempDir(dir)
    }
    /// The folder at `path`, emptied: what a run finds when it takes the folder a killed run
    /// left behind.
    fn at(path: PathBuf) -> Self {
        fresh_dir(&path);
        TempDir(path)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The folder a test runs in starts empty, even when a killed run left one behind.
///
/// The folder is named after the process id and a counter, so a run that was killed leaves its
/// folder with the state file and the result file in it, and the next run with the same process id
/// and the same counter takes the same folder. The leftovers would decide this run: a pending
/// version from the earlier run, a report that belongs to it (#242).
#[test]
fn a_test_folder_starts_empty_even_when_a_killed_run_left_something_in_it() {
    let dir = TempDir::new();
    let path = dir.path().to_path_buf();
    std::fs::write(path.join("update.json"), r#"{"pending":{"version":"9.9.9","notes":""}}"#).unwrap();
    std::fs::write(path.join("update-result.json"), r#"{"version":"9.9.9","ok":true}"#).unwrap();
    let again = TempDir::at(path);
    assert!(!again.path().join("update.json").exists(), "the folder starts empty");
    assert!(!again.path().join("update-result.json").exists(), "the folder starts empty");
}

// ---- a fake release server ----

#[derive(Clone)]
struct Resp {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    /// Send the body in pieces of this size, pausing between them.
    chunk: Option<usize>,
    /// Promise the body and never send it: the client waits for bytes that never come.
    hold: bool,
}

impl Resp {
    fn ok(body: impl Into<Vec<u8>>) -> Self {
        Resp { status: 200, headers: vec![], body: body.into(), chunk: None, hold: false }
    }
    fn status(status: u16) -> Self {
        Resp { status, headers: vec![], body: b"{}".to_vec(), chunk: None, hold: false }
    }
    fn chunked(mut self, size: usize) -> Self {
        self.chunk = Some(size);
        self
    }
    /// The body is promised in the header and never sent.
    fn holding(mut self) -> Self {
        self.hold = true;
        self
    }
    fn header(mut self, k: &str, val: &str) -> Self {
        self.headers.push((k.into(), val.into()));
        self
    }
}

struct FakeServer {
    port: u16,
    routes: Arc<Mutex<HashMap<String, Resp>>>,
    hits: Arc<Mutex<HashMap<String, u32>>>,
    /// Body bytes actually written to a socket, over every connection (#752).
    sent: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl FakeServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let routes: Arc<Mutex<HashMap<String, Resp>>> = Arc::default();
        let hits: Arc<Mutex<HashMap<String, u32>>> = Arc::default();
        let sent = Arc::new(AtomicU64::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let (r, h, b, s) = (routes.clone(), hits.clone(), sent.clone(), stop.clone());
        let thread = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if s.load(Ordering::SeqCst) {
                    return;
                }
                if let Ok(stream) = stream {
                    let (r, h, b) = (r.clone(), h.clone(), b.clone());
                    std::thread::spawn(move || serve(stream, &r, &h, &b));
                }
            }
        });
        FakeServer { port, routes, hits, sent, stop, thread: Some(thread) }
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    fn set(&self, path: &str, resp: Resp) {
        self.routes.lock().unwrap().insert(path.to_string(), resp);
    }

    fn hits(&self, path: &str) -> u32 {
        *self.hits.lock().unwrap().get(path).unwrap_or(&0)
    }

    /// Body bytes the server has managed to write to a socket so far (#752). It rises while a
    /// client reads and stops when the client goes away and the writes fail.
    fn sent(&self) -> u64 {
        self.sent.load(Ordering::SeqCst)
    }

    /// Serves a manifest announcing `version` plus the installer at `/setup.exe`.
    fn release(&self, version: &str, signature: &str, payload: Vec<u8>) {
        self.release_at("/latest.json", "/setup.exe", version, signature, payload);
    }

    /// The same on the experimental feed: its manifest at `/experimental.json` and its installer
    /// at `/experimental-setup.exe`.
    fn experimental_release(&self, version: &str, signature: &str, payload: Vec<u8>) {
        self.release_at("/experimental.json", "/experimental-setup.exe", version, signature, payload);
    }

    fn release_at(&self, manifest_path: &str, asset_path: &str, version: &str, signature: &str, payload: Vec<u8>) {
        let manifest = serde_json::json!({
            "version": version,
            "notes": "### Added\n\n- Something new.",
            "pub_date": "2026-10-29T12:00:00Z",
            "platforms": { rules::TARGET: { "signature": signature, "url": self.url(asset_path) } },
        });
        self.set(manifest_path, Resp::ok(manifest.to_string()));
        self.set(asset_path, Resp::ok(payload));
    }
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn serve(
    mut stream: TcpStream,
    routes: &Mutex<HashMap<String, Resp>>,
    hits: &Mutex<HashMap<String, u32>>,
    sent: &AtomicU64,
) {
    // A connection that never sends a request must not hold this thread for the rest of the run:
    // the read has a deadline, so the thread ends and the test's wait stays short (#242).
    let _ = stream.set_read_timeout(Some(SERVER_READ_DEADLINE));
    let mut buf = [0u8; 4096];
    let mut request = Vec::new();
    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
        match stream.read(&mut buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => request.extend_from_slice(&buf[..n]),
        }
    }
    let line = String::from_utf8_lossy(&request);
    let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
    *hits.lock().unwrap().entry(path.clone()).or_insert(0) += 1;
    let resp = routes.lock().unwrap().get(&path).cloned().unwrap_or_else(|| Resp::status(404));
    let mut out = format!("HTTP/1.1 {} X\r\nContent-Length: {}\r\nConnection: close\r\n", resp.status, resp.body.len());
    for (k, val) in &resp.headers {
        out.push_str(&format!("{k}: {val}\r\n"));
    }
    out.push_str("\r\n");
    let _ = stream.write_all(out.as_bytes());
    if resp.hold {
        // The header promised the body; it never comes. The connection stays open, so the client
        // waits for its own deadline (#242).
        std::thread::sleep(HOLD_FOREVER);
        return;
    }
    match resp.chunk {
        None => {
            if stream.write_all(&resp.body).is_ok() {
                sent.fetch_add(resp.body.len() as u64, Ordering::SeqCst);
            }
        }
        Some(size) => {
            for piece in resp.body.chunks(size) {
                // Count only what went out: a client that stopped reading makes the write fail,
                // and the count then stops with it (#752).
                if stream.write_all(piece).is_err() {
                    return;
                }
                sent.fetch_add(piece.len() as u64, Ordering::SeqCst);
                let _ = stream.flush();
                std::thread::sleep(std::time::Duration::from_millis(30));
            }
        }
    }
}

// ---- the controller on the mock runtime ----

#[derive(Clone, Default)]
struct LaunchSeen {
    calls: Arc<Mutex<Vec<Seen>>>,
}

#[derive(Debug, Clone)]
struct Seen {
    pending_in_state_file: Option<String>,
    write_blocked: bool,
    delete_blocked: bool,
}

#[derive(Clone, Copy)]
enum Launch {
    /// Reports a started installer (a handle the tests never wait on).
    Starts,
    /// Reports a started installer with nothing to follow.
    NoHandle,
    /// Starts a harmless real program and hands over its process handle.
    Process,
    /// As `Process`, and writes the installer's report while it "runs": after the tray stamped the
    /// start, as the real installer does.
    ProcessWithReport(&'static str),
    Declined,
    Fails,
}

struct Harness {
    _app: tauri::App<MockRuntime>,
    handle: tauri::AppHandle<MockRuntime>,
    ctl: Arc<Controller>,
    server: FakeServer,
    dir: TempDir,
    states: Arc<Mutex<Vec<UpdateState>>>,
    seen: LaunchSeen,
}

/// Starts the stub (whoami prints its help and exits) and gives its process handle away.
fn spawn_stub(stub: &Path) -> Result<Started, RunError> {
    use std::os::windows::io::IntoRawHandle;
    let child = std::process::Command::new(stub)
        .arg("/?")
        .stdout(std::process::Stdio::null())
        .spawn()
        .map_err(|e| RunError::Failed(e.to_string()))?;
    Ok(Some(launch::ProcessHandle(child.into_raw_handle() as isize)))
}

fn harness(current: &str, pubkey_file: &str, how: Launch) -> Harness {
    harness_on(current, pubkey_file, how, UpdateChannel::Stable)
}

/// A harness whose tray reads the given channel: the prefs file says so before the tray starts.
fn harness_on(current: &str, pubkey_file: &str, how: Launch, channel: UpdateChannel) -> Harness {
    harness_full(current, pubkey_file, how, None, channel)
}

fn harness_with_service(current: &str, pubkey_file: &str, how: Launch, service: Option<ServiceAsker>) -> Harness {
    harness_full(current, pubkey_file, how, service, UpdateChannel::Stable)
}

fn harness_full(
    current: &str,
    pubkey_file: &str,
    how: Launch,
    service: Option<ServiceAsker>,
    channel: UpdateChannel,
) -> Harness {
    let server = FakeServer::start();
    let dir = TempDir::new();
    let settings = Settings {
        endpoint: server.url("/latest.json").parse().unwrap(),
        experimental_endpoint: server.url("/experimental.json").parse().unwrap(),
        pubkey: fixture_text(pubkey_file),
        policy: DownloadPolicy { https_only: false, hosts: vec!["127.0.0.1".into()] },
        updates_dir: dir.path().join("updates"),
        state_path: dir.path().join("update.json"),
        prefs_path: dir.path().join("prefs.json"),
        result_path: dir.path().join("update-result.json"),
        guard_root: dir.path().to_path_buf(),
        progress_every: Duration::ZERO,
        download_timeout: TEST_DOWNLOAD_TIMEOUT,
    };
    // The channel the person chose, as the prefs file would hold it. A stable tray has no prefs
    // file at all: the defaults are the stable channel.
    if channel != UpdateChannel::Stable {
        crate::prefs::save(
            &settings.prefs_path,
            &crate::prefs::Loaded::new(TrayPrefs { editor: EditorChoice::React, channel }),
        )
        .unwrap();
    }

    let mut ctx = mock_context(noop_assets());
    ctx.package_info_mut().version = v(current);
    ctx.config_mut().plugins.0.insert(
        "updater".to_string(),
        serde_json::json!({
            "pubkey": settings.pubkey,
            "endpoints": [],
            "dangerousInsecureTransportProtocol": true,
            "requireSignedVersion": true,
        }),
    );
    let app = mock_builder()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .build(ctx)
        .unwrap();
    let handle = app.handle().clone();

    let seen = LaunchSeen::default();
    let (seen2, state_path) = (seen.clone(), settings.state_path.clone());
    let report_path = settings.result_path.clone();
    let stub = dir.path().join("stub.exe");
    #[cfg(windows)]
    {
        let system = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        std::fs::copy(system.join("System32").join("whoami.exe"), &stub).unwrap();
    }
    let launcher: Launcher = Arc::new(move |path: &Path| {
        // What the editor and the next start can rely on at the moment the installer starts.
        let pending = state::load(&state_path).value.pending.map(|p| p.version);
        let write_blocked = std::fs::OpenOptions::new().write(true).open(path).is_err();
        let delete_blocked = std::fs::remove_file(path).is_err();
        seen2.calls.lock().unwrap().push(Seen { pending_in_state_file: pending, write_blocked, delete_blocked });
        match how {
            Launch::Starts => Ok::<Started, RunError>(Some(launch::ProcessHandle(0))),
            Launch::NoHandle => Ok(None),
            Launch::Process => spawn_stub(&stub),
            Launch::ProcessWithReport(report) => {
                std::fs::write(&report_path, report).map_err(|e| RunError::Failed(e.to_string()))?;
                spawn_stub(&stub)
            }
            Launch::Declined => Err(RunError::Declined),
            Launch::Fails => Err(RunError::Failed("boom".into())),
        }
    });
    let states: Arc<Mutex<Vec<UpdateState>>> = Arc::default();
    let sink = states.clone();
    let mut controller = Controller::new(
        settings,
        v(current),
        launcher,
        Box::new(move |s: &UpdateState| sink.lock().unwrap().push(s.clone())),
    );
    if let Some(service) = service {
        controller = controller.with_service(service);
    }
    let ctl = Arc::new(controller);
    Harness { _app: app, handle, ctl, server, dir, states, seen }
}

impl Harness {
    fn check(&self, manual: bool) -> UpdateState {
        tauri::async_runtime::block_on(self.ctl.check(&self.handle, manual))
    }
    fn install(&self) -> UpdateState {
        tauri::async_runtime::block_on(self.ctl.install())
    }
    fn stored(&self) -> Stored {
        state::load(&self.dir.path().join("update.json")).value
    }
    /// The prefs file the tray reads and writes.
    fn prefs_path(&self) -> PathBuf {
        self.dir.path().join("prefs.json")
    }
    fn installer(&self) -> PathBuf {
        self.dir.path().join("updates").join("canvas-rgb-setup-0.1.1.exe")
    }
    /// The downloaded installer under its own name (a dev build has its own).
    fn installer_named(&self, name: &str) -> PathBuf {
        self.dir.path().join("updates").join(name)
    }
    fn phases(&self) -> Vec<UpdatePhase> {
        self.states.lock().unwrap().iter().map(|s| s.phase.clone()).collect()
    }
}

fn good_release(h: &Harness) {
    h.server.release("0.1.1", &fixture_text("payload.bin.sig"), fixture("payload.bin"));
}

// ---- version rules ----

#[test]
fn version_rule_needs_strictly_newer_stable() {
    let cur = v("0.1.0");
    assert!(!rules::is_update(&cur, &v("0.1.0")), "equal");
    assert!(!rules::is_update(&cur, &v("0.0.9")), "older");
    assert!(!rules::is_update(&cur, &v("0.2.0-beta.1")), "newer pre-release");
    assert!(!rules::is_update(&cur, &v("0.1.0-rc.1")), "pre-release of the running version");
    assert!(!rules::is_update(&cur, &v("0.1.0+build5")), "build metadata does not make it newer");
    assert!(rules::is_update(&cur, &v("0.1.1")), "patch");
    assert!(rules::is_update(&cur, &v("0.2.0")), "minor");
    assert!(rules::is_update(&cur, &v("1.0.0+abc")), "newer with build metadata");
}

#[test]
fn installer_file_name_uses_the_three_numbers_only() {
    assert_eq!(rules::installer_file_name(&v("0.1.1")), "canvas-rgb-setup-0.1.1.exe");
    assert_eq!(rules::installer_file_name(&v("1.2.3+evil")), "canvas-rgb-setup-1.2.3.exe");
}

// ---- download host rules ----

#[test]
fn production_policy_allows_the_three_hosts_over_https() {
    let p = DownloadPolicy::production();
    for host in ["github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com"] {
        let url: Url = format!("https://{host}/iAmChumby/canvas-rgb/releases/download/v0.1.1/canvas-rgb-setup-0.1.1.exe").parse().unwrap();
        assert!(p.check(&url).is_ok(), "{host}");
    }
}

#[test]
fn production_policy_refuses_everything_else() {
    let p = DownloadPolicy::production();
    for bad in [
        "http://github.com/x.exe",
        "https://example.com/x.exe",
        "https://github.com.evil.com/x.exe",
        "https://evilgithub.com/x.exe",
        "https://raw.githubusercontent.com/x.exe",
        "https://github.com:8443/x.exe",
        "https://github.com@evil.com/x.exe",
        "https://user:pw@github.com/x.exe",
        "file:///C:/x.exe",
        "ftp://github.com/x.exe",
    ] {
        let url: Url = bad.parse().unwrap();
        assert!(p.check(&url).is_err(), "{bad} should be refused");
    }
}

#[test]
fn injected_policy_takes_a_loopback_host() {
    let p = DownloadPolicy { https_only: false, hosts: vec!["127.0.0.1".into()] };
    assert!(p.check(&"http://127.0.0.1:9999/x".parse().unwrap()).is_ok());
    assert!(p.check(&"http://localhost:9999/x".parse().unwrap()).is_err());
}

// ---- the state file ----

#[test]
fn state_file_round_trips() {
    let dir = TempDir::new();
    let path = dir.path().join("tray").join("update.json");
    let stored = Stored {
        auto_check: false,
        last_check: Some("2026-10-29T12:00:00Z".into()),
        last_attempt: Some("2026-10-30T12:00:00Z".into()),
        last_result: Some(LastResult::Failed { reason: CheckFailReason::RateLimited }),
        skipped_version: Some("0.1.1".into()),
        snoozed_at: Some("2026-10-29T13:00:00Z".into()),
        pending: Some(info("0.1.2")),
        pending_since_ms: Some(1_790_000_000_000),
        updated_to: Some(info("0.1.0")),
        last_settled: Some("0.1.0".into()),
        last_failed_settled: Some(state::FailedReport { version: "0.0.9".into(), modified_ms: 1_790_000_000_000 }),
    };
    state::save(&path, &state::Loaded::new(stored.clone())).unwrap();
    assert_eq!(state::load(&path).value, stored);
    assert!(!path.with_extension("json.tmp").exists(), "no temp file left behind");
}

#[test]
fn missing_corrupt_and_partial_state_files_are_defaults() {
    let dir = TempDir::new();
    let path = dir.path().join("update.json");
    assert_eq!(state::load(&path).value, Stored::default());
    assert!(Stored::default().auto_check, "automatic check is on by default");
    std::fs::write(&path, "{ not json").unwrap();
    assert_eq!(state::load(&path).value, Stored::default());
    std::fs::write(&path, r#"{"skipped_version":"0.3.0","future_field":1}"#).unwrap();
    let loaded = state::load(&path);
    assert_eq!(loaded.skipped_version.as_deref(), Some("0.3.0"));
    assert!(loaded.auto_check, "fields missing from the file take their defaults");
}

/// #638: a state file that exists but cannot be read is not a missing one. The load keeps the
/// defaults in memory and the save refuses, so the file keeps its bytes.
#[cfg(windows)]
#[test]
fn an_unreadable_state_file_is_left_alone_by_a_save_638() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = TempDir::new();
    let path = dir.path().join("update.json");
    let original = r#"{"pending":{"version":"9.9.9","notes":""}}"#;
    std::fs::write(&path, original).unwrap();
    let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
    let loaded = state::load(&path);
    drop(held);
    assert!(state::save(&path, &loaded).is_err(), "a save refuses a file it could not read");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original, "the file keeps its bytes");
}

// ---- the schedule ----

#[test]
fn automatic_check_runs_once_a_day() {
    let mut s = Stored::default();
    let now = at("2026-10-29T12:00:00Z");
    assert!(state::auto_check_due(&s, now), "never checked");
    s.last_check = Some("2026-10-28T12:00:01Z".into());
    assert!(!state::auto_check_due(&s, now), "23 h 59 m 59 s ago");
    s.last_check = Some("2026-10-28T12:00:00Z".into());
    assert!(state::auto_check_due(&s, now), "exactly 24 h ago");
    s.last_check = Some("2026-10-29T11:59:00Z".into());
    assert!(!state::auto_check_due(&s, now), "a minute ago");
    s.last_check = Some("2026-10-30T00:00:00Z".into());
    assert!(state::auto_check_due(&s, now), "a clock that moved back");
    s.last_check = Some("garbage".into());
    assert!(state::auto_check_due(&s, now), "unreadable time");
}

#[test]
fn the_off_switch_stops_the_automatic_check_only() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    h.ctl.set_auto(false);
    assert!(!h.ctl.auto_due(OffsetDateTime::now_utc()), "never checked, but the switch is off");
    let state = h.check(true);
    assert_eq!(state.phase, UpdatePhase::Available, "Check now works with the switch off");
    assert!(!state.auto_check);
    assert_eq!(h.server.hits("/latest.json"), 1);
    h.ctl.set_auto(true);
    assert!(!h.ctl.auto_due(OffsetDateTime::now_utc()), "just checked");
}

#[test]
fn a_finished_check_and_a_failed_automatic_one_both_start_the_day() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    assert!(h.ctl.auto_due(OffsetDateTime::now_utc()));
    h.server.set("/latest.json", Resp::status(500));
    let s = h.check(false);
    assert!(matches!(s.phase, UpdatePhase::CheckFailed { .. }));
    assert!(s.last_check.is_none(), "a failed check is not a check");
    assert!(!h.ctl.auto_due(OffsetDateTime::now_utc()), "no automatic retry now");
    assert!(!h.ctl.auto_due(OffsetDateTime::now_utc() + time::Duration::hours(23)), "none within 23 h");
    assert!(h.ctl.auto_due(OffsetDateTime::now_utc() + time::Duration::hours(25)), "due again after the day");
    assert!(h.stored().last_attempt.is_some(), "the attempt is remembered across restarts");
    good_release(&h);
    assert_eq!(h.check(true).phase, UpdatePhase::Available, "Check now ignores the wait");
    assert!(h.stored().last_check.is_some());
    assert!(!h.ctl.auto_due(OffsetDateTime::now_utc()));

    // A failed Check now does not hold the automatic check back.
    let h2 = harness("0.1.0", "test.key.pub", Launch::Starts);
    h2.server.set("/latest.json", Resp::status(500));
    h2.check(true);
    assert!(h2.ctl.auto_due(OffsetDateTime::now_utc()), "Check now is unaffected by the daily limit");
}

#[test]
fn later_ends_at_the_next_automatic_check_or_after_a_day() {
    let mut s = Stored::default();
    let t0 = at("2026-10-29T12:00:00Z");
    assert!(!state::snoozed(&s, t0));
    s.snoozed_at = Some(state::rfc3339(t0));
    assert!(state::snoozed(&s, at("2026-10-30T11:59:59Z")));
    assert!(!state::snoozed(&s, at("2026-10-30T12:00:00Z")), "24 h later it ends by itself");

    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    assert!(h.check(true).phase == UpdatePhase::Available);
    assert!(h.ctl.later().snoozed);
    assert!(!h.check(false).snoozed, "the next automatic check ends it");
    h.ctl.later();
    assert!(!h.check(true).snoozed, "a Check now that finds a version ends it");
}

#[test]
fn up_to_date_check_now_keeps_later() {
    let h = harness("0.1.1", "test.key.pub", Launch::Starts);
    good_release(&h);
    h.ctl.later();
    let s = h.check(true);
    assert_eq!(s.phase, UpdatePhase::UpToDate);
    assert!(s.snoozed);
}

#[test]
fn skip_hides_one_version_and_a_newer_one_shows_again() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    let s = h.check(true);
    assert_eq!(tray_version(&s).as_deref(), Some("0.1.1"));
    let s = h.ctl.skip();
    assert_eq!(s.skipped_version.as_deref(), Some("0.1.1"));
    assert_eq!(tray_version(&s), None, "skipped: no tray row, no tooltip line");
    assert!(s.available.is_some(), "the editor still knows it");
    let s = h.ctl.unskip();
    assert_eq!(tray_version(&s).as_deref(), Some("0.1.1"));
    h.ctl.skip();
    h.server.release("0.1.2", &fixture_text("payload.bin.sig"), fixture("payload.bin"));
    let s = h.check(true);
    assert_eq!(s.available.unwrap().version, "0.1.2");
    assert_eq!(tray_version(&h.ctl.state()).as_deref(), Some("0.1.2"), "a newer version shows again");
}

#[test]
fn the_tray_note_reports_what_the_check_did() {
    let h = harness("0.1.1", "test.key.pub", Launch::Starts);
    assert_eq!(check_note_for(&h.ctl.state()), None, "nothing has run yet");
    good_release(&h);
    let s = h.check(true);
    assert_eq!(s.phase, UpdatePhase::UpToDate);
    assert_eq!(check_note_for(&s).as_deref(), Some("Up to date — checked just now"));

    h.server.set("/latest.json", Resp::status(404));
    let s = h.check(true);
    assert!(matches!(s.phase, UpdatePhase::CheckFailed { .. }));
    assert_eq!(check_note_for(&s).as_deref(), Some("Couldn't check for updates"));

    let mut offline = s.clone();
    offline.phase = UpdatePhase::CheckFailed { reason: CheckFailReason::Offline };
    assert_eq!(check_note_for(&offline).as_deref(), Some("Couldn't reach the update server"));
    let mut limited = s.clone();
    limited.phase = UpdatePhase::CheckFailed { reason: CheckFailReason::RateLimited };
    assert_eq!(check_note_for(&limited).as_deref(), Some("The update server is busy; try again later"));

    h.server.release("0.1.2", &fixture_text("payload.bin.sig"), fixture("payload.bin"));
    let s = h.check(true);
    assert_eq!(s.phase, UpdatePhase::Available);
    assert_eq!(check_note_for(&s), None, "the offer has its own row and tooltip line");
}

#[test]
fn a_check_that_finds_nothing_still_rebuilds_the_tray() {
    let h = harness("0.1.1", "test.key.pub", Launch::Starts);
    good_release(&h);
    let before = tray_marks(&h.ctl.state());
    let after = tray_marks(&h.check(true));
    assert_eq!(tray_version(&h.ctl.state()), None, "nothing is offered");
    assert_ne!(before, after, "the check's own note is a tray change too");
}

// ---- check against the fake release server ----

#[test]
fn check_reads_the_manifest() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    let s = h.check(true);
    assert_eq!(s.phase, UpdatePhase::Available);
    let info = s.available.unwrap();
    assert_eq!(info.version, "0.1.1");
    assert_eq!(info.notes, "### Added\n\n- Something new.");
    assert_eq!(info.pub_date.as_deref(), Some("2026-10-29T12:00:00Z"));
    assert_eq!(s.current_version, "0.1.0");
    assert!(s.last_check.is_some());
    assert_eq!(h.phases().first(), Some(&UpdatePhase::Checking));
    assert_eq!(h.stored().last_result, Some(LastResult::Available { version: "0.1.1".into() }));
}

#[test]
fn equal_older_and_pre_release_manifests_are_up_to_date() {
    for (current, announced) in [("0.1.1", "0.1.1"), ("0.1.1", "0.1.0"), ("0.1.0", "0.2.0-beta.1")] {
        let h = harness(current, "test.key.pub", Launch::Starts);
        h.server.release(announced, &fixture_text("payload.bin.sig"), fixture("payload.bin"));
        let s = h.check(true);
        assert_eq!(s.phase, UpdatePhase::UpToDate, "running {current}, manifest {announced}");
        assert!(s.available.is_none());
    }
}

#[test]
fn check_failures_are_told_apart() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    h.server.set("/latest.json", Resp::status(404));
    assert_eq!(h.check(true).phase, UpdatePhase::CheckFailed { reason: CheckFailReason::Other }, "404");

    h.server.set("/latest.json", Resp::status(403).header("x-ratelimit-remaining", "0"));
    assert_eq!(h.check(true).phase, UpdatePhase::CheckFailed { reason: CheckFailReason::RateLimited }, "403 rate limit");

    h.server.set("/latest.json", Resp::status(429).header("x-ratelimit-remaining", "0"));
    assert_eq!(h.check(true).phase, UpdatePhase::CheckFailed { reason: CheckFailReason::RateLimited }, "429 rate limit");

    h.server.set("/latest.json", Resp::status(403));
    assert_eq!(h.check(true).phase, UpdatePhase::CheckFailed { reason: CheckFailReason::Other }, "403 without the header");

    h.server.set("/latest.json", Resp::ok("this is not json"));
    assert_eq!(h.check(true).phase, UpdatePhase::CheckFailed { reason: CheckFailReason::Other }, "garbage manifest");

    h.server.set("/latest.json", Resp::ok(r#"{"version":"0.1.1","platforms":{}}"#));
    assert_eq!(h.check(true).phase, UpdatePhase::CheckFailed { reason: CheckFailReason::Other }, "no windows entry");
    assert_eq!(h.stored().last_check, None, "no failure counts as a check");
}

#[test]
fn a_dead_server_is_offline() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    // The port is held, so no other socket can answer for it while the test runs (#242).
    let dead = crate::api::closed_port();
    let ctl = Controller::new(
        Settings {
            endpoint: format!("http://{}/latest.json", dead.host_port()).parse().unwrap(),
            experimental_endpoint: h.server.url("/experimental.json").parse().unwrap(),
            pubkey: fixture_text("test.key.pub"),
            policy: DownloadPolicy { https_only: false, hosts: vec!["127.0.0.1".into()] },
            updates_dir: h.dir.path().join("u2"),
            state_path: h.dir.path().join("s2.json"),
            prefs_path: h.dir.path().join("p2.json"),
            result_path: h.dir.path().join("r2.json"),
            guard_root: h.dir.path().to_path_buf(),
            progress_every: Duration::ZERO,
            download_timeout: TEST_DOWNLOAD_TIMEOUT,
        },
        v("0.1.0"),
        Arc::new(|_: &Path| Ok(None)),
        Box::new(|_| {}),
    );
    let s = tauri::async_runtime::block_on(ctl.check(&h.handle, true));
    assert_eq!(s.phase, UpdatePhase::CheckFailed { reason: CheckFailReason::Offline });
}

#[test]
fn a_manifest_pointing_at_a_foreign_host_is_not_offered() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    let manifest = serde_json::json!({
        "version": "0.1.1", "notes": "", "pub_date": "2026-10-29T12:00:00Z",
        "platforms": { rules::TARGET: { "signature": fixture_text("payload.bin.sig"), "url": "http://evil.example/setup.exe" } },
    });
    h.server.set("/latest.json", Resp::ok(manifest.to_string()));
    assert_eq!(h.check(true).phase, UpdatePhase::CheckFailed { reason: CheckFailReason::Other });
}

#[test]
fn a_redirect_to_a_foreign_host_is_refused_and_one_to_an_allowed_host_is_followed() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    h.server.set("/hop", Resp::status(302).header("Location", &h.server.url("/latest.json")));
    let moved = h.server.url("/hop");
    // The endpoint is /hop, which redirects to the manifest on an allowed host.
    let ctl = Controller::new(
        Settings {
            endpoint: moved.parse().unwrap(),
            experimental_endpoint: h.server.url("/experimental.json").parse().unwrap(),
            pubkey: fixture_text("test.key.pub"),
            policy: DownloadPolicy { https_only: false, hosts: vec!["127.0.0.1".into()] },
            updates_dir: h.dir.path().join("u3"),
            state_path: h.dir.path().join("s3.json"),
            prefs_path: h.dir.path().join("p3.json"),
            result_path: h.dir.path().join("r3.json"),
            guard_root: h.dir.path().to_path_buf(),
            progress_every: Duration::ZERO,
            download_timeout: TEST_DOWNLOAD_TIMEOUT,
        },
        v("0.1.0"),
        Arc::new(|_: &Path| Ok(None)),
        Box::new(|_| {}),
    );
    assert_eq!(tauri::async_runtime::block_on(ctl.check(&h.handle, true)).phase, UpdatePhase::Available);

    h.server.set("/hop", Resp::status(302).header("Location", "http://evil.example/latest.json"));
    let s = tauri::async_runtime::block_on(ctl.check(&h.handle, true));
    assert_eq!(s.phase, UpdatePhase::CheckFailed { reason: CheckFailReason::Other }, "foreign redirect target");
}

// ---- download and signature ----

#[test]
fn a_good_download_is_written_checked_and_started() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    h.check(true);
    let s = h.install();
    assert_eq!(s.phase, UpdatePhase::Installing);
    assert_eq!(std::fs::read(h.installer()).unwrap(), fixture("payload.bin"));
    let phases = h.phases();
    for want in [UpdatePhase::Verifying, UpdatePhase::WaitingForUac, UpdatePhase::Installing] {
        assert!(phases.contains(&want), "{want:?} in {phases:?}");
    }
    let seen = h.seen.calls.lock().unwrap().clone();
    assert_eq!(seen.len(), 1, "the installer was started once");
    assert_eq!(seen[0].pending_in_state_file.as_deref(), Some("0.1.1"), "pending is on disk before the start");
    assert!(seen[0].write_blocked, "the file cannot be rewritten while the tray holds it");
    assert!(seen[0].delete_blocked, "the file cannot be deleted while the tray holds it");
    assert_eq!(h.stored().pending.map(|p| p.version).as_deref(), Some("0.1.1"));
}

#[test]
fn a_tampered_byte_fails_the_check_and_leaves_no_file() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    let mut bytes = fixture("payload.bin");
    bytes[3] ^= 0x01;
    h.server.release("0.1.1", &fixture_text("payload.bin.sig"), bytes);
    h.check(true);
    let s = h.install();
    assert_eq!(s.phase, UpdatePhase::VerifyFailed);
    assert!(!h.installer().exists());
    assert!(h.seen.calls.lock().unwrap().is_empty(), "nothing was started");
    assert_eq!(h.stored().pending, None);
}

#[test]
fn a_signature_from_another_key_fails_the_check() {
    let h = harness("0.1.0", "other.key.pub", Launch::Starts);
    good_release(&h); // signed with test.key, but this controller trusts other.key
    h.check(true);
    assert_eq!(h.install().phase, UpdatePhase::VerifyFailed);
    assert!(!h.installer().exists());
    assert!(h.seen.calls.lock().unwrap().is_empty());
}

#[test]
fn a_signature_made_for_another_version_is_rejected() {
    // The replay: a manifest announcing 0.1.1 that points at 0.1.0's validly signed installer.
    let h = harness("0.0.9", "test.key.pub", Launch::Starts);
    h.server.release("0.1.1", &fixture_text("payload.v010.sig"), fixture("payload.bin"));
    h.check(true);
    assert_eq!(h.install().phase, UpdatePhase::VerifyFailed);
    assert!(!h.installer().exists());
    assert!(h.seen.calls.lock().unwrap().is_empty());
}

#[test]
fn a_signature_without_a_version_is_rejected() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    h.server.release("0.1.1", &fixture_text("payload.nover.sig"), fixture("payload.bin"));
    h.check(true);
    assert_eq!(h.install().phase, UpdatePhase::VerifyFailed);
    assert!(h.seen.calls.lock().unwrap().is_empty());
}

#[test]
fn a_missing_asset_is_an_install_failure_not_a_signature_failure() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    h.check(true);
    h.server.set("/setup.exe", Resp::status(404));
    assert!(matches!(h.install().phase, UpdatePhase::InstallFailed { .. }));
    assert!(h.seen.calls.lock().unwrap().is_empty());
    assert_eq!(h.stored().pending, None);
    assert_eq!(h.ctl.failed_version().as_deref(), Some("0.1.1"), "the tooltip names the version that failed");
}

#[test]
fn the_host_list_stops_a_download_before_any_request() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    h.check(true);
    // An update whose address was swapped for a foreign host after the check.
    let strict = Controller::new(
        Settings {
            endpoint: h.server.url("/latest.json").parse().unwrap(),
            experimental_endpoint: h.server.url("/experimental.json").parse().unwrap(),
            pubkey: fixture_text("test.key.pub"),
            policy: DownloadPolicy { https_only: false, hosts: vec!["127.0.0.1".into()] },
            updates_dir: h.dir.path().join("u4"),
            state_path: h.dir.path().join("s4.json"),
            prefs_path: h.dir.path().join("p4.json"),
            result_path: h.dir.path().join("r4.json"),
            guard_root: h.dir.path().to_path_buf(),
            progress_every: Duration::ZERO,
            download_timeout: TEST_DOWNLOAD_TIMEOUT,
        },
        v("0.1.0"),
        Arc::new(|_: &Path| Ok(None)),
        Box::new(|_| {}),
    );
    tauri::async_runtime::block_on(strict.check(&h.handle, true));
    {
        let mut inner = strict.lock();
        inner.update.as_mut().unwrap().download_url = "http://evil.example/setup.exe".parse().unwrap();
    }
    let s = tauri::async_runtime::block_on(Arc::new(strict).install());
    assert!(matches!(s.phase, UpdatePhase::InstallFailed { .. }), "{:?}", s.phase);
    assert_eq!(h.server.hits("/setup.exe"), 0, "no request went out");
}

#[test]
fn declined_changes_nothing_and_clears_pending() {
    let h = harness("0.1.0", "test.key.pub", Launch::Declined);
    good_release(&h);
    h.check(true);
    let s = h.install();
    assert_eq!(s.phase, UpdatePhase::Declined);
    assert_eq!(h.stored().pending, None);
    assert_eq!(h.seen.calls.lock().unwrap().len(), 1);
    assert!(s.available.is_some(), "the update stays available to try again");
}

#[test]
fn a_launch_failure_clears_pending() {
    let h = harness("0.1.0", "test.key.pub", Launch::Fails);
    good_release(&h);
    h.check(true);
    let s = h.install();
    assert_eq!(s.phase, UpdatePhase::InstallFailed { message: "boom".into() });
    assert_eq!(h.stored().pending, None);
}

// ---- the service path (#43) ----

/// What the fake service saw when the tray asked.
#[derive(Debug, Clone)]
struct Asked {
    signature: String,
    /// The tray's copy could not be written to while the service looked at it.
    file_held: bool,
    /// `pending` was already in the state file (the tray may die during the install).
    pending_in_state_file: Option<String>,
}

/// A service that answers `answer` and records every request.
fn fake_service(answer: ServiceAnswer) -> (ServiceAsker, Arc<Mutex<Vec<Asked>>>) {
    let asked: Arc<Mutex<Vec<Asked>>> = Arc::default();
    let log = asked.clone();
    let asker: ServiceAsker = Arc::new(move |path: &Path, signature: &str| {
        // `<dir>/updates/<installer>`: the state file sits beside `updates`.
        let state_file = path.parent().unwrap().parent().unwrap().join("update.json");
        log.lock().unwrap().push(Asked {
            signature: signature.to_string(),
            file_held: std::fs::OpenOptions::new().write(true).open(path).is_err(),
            pending_in_state_file: state::load(&state_file).value.pending.map(|p| p.version),
        });
        answer.clone()
    });
    (asker, asked)
}

#[test]
fn a_service_that_accepts_installs_with_no_launch_and_the_release_signature() {
    let (asker, asked) = fake_service(ServiceAnswer::Started);
    let h = harness_with_service("0.1.0", "test.key.pub", Launch::Fails, Some(asker));
    good_release(&h);
    h.check(true);
    let s = h.install();
    assert_eq!(s.phase, UpdatePhase::Installing);
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].signature, fixture_text("payload.bin.sig"), "the release's own signature text");
    assert!(asked[0].file_held, "the file stays held while the service reads it");
    assert_eq!(asked[0].pending_in_state_file.as_deref(), Some("0.1.1"), "pending is saved before the ask");
    assert!(h.seen.calls.lock().unwrap().is_empty(), "the tray did not start the installer itself");
    assert_eq!(h.stored().pending.map(|p| p.version).as_deref(), Some("0.1.1"), "pending stays for the next start");
}

#[test]
fn a_service_that_is_down_falls_back_to_the_launch() {
    let (asker, asked) = fake_service(ServiceAnswer::Unavailable);
    let h = harness_with_service("0.1.0", "test.key.pub", Launch::Starts, Some(asker));
    good_release(&h);
    h.check(true);
    let s = h.install();
    assert_eq!(s.phase, UpdatePhase::Installing);
    assert_eq!(asked.lock().unwrap().len(), 1, "asked first");
    let calls = h.seen.calls.lock().unwrap();
    assert_eq!(calls.len(), 1, "then launched once");
    assert_eq!(calls[0].pending_in_state_file.as_deref(), Some("0.1.1"));
    assert!(calls[0].write_blocked && calls[0].delete_blocked);
}

#[test]
fn a_service_that_refuses_ends_the_update_with_no_launch() {
    let (asker, asked) = fake_service(ServiceAnswer::Refused("the version is not newer".into()));
    let h = harness_with_service("0.1.0", "test.key.pub", Launch::Starts, Some(asker));
    good_release(&h);
    h.check(true);
    let s = h.install();
    match s.phase {
        UpdatePhase::InstallFailed { message } => assert!(message.contains("the version is not newer"), "{message}"),
        other => panic!("expected InstallFailed, got {other:?}"),
    }
    assert_eq!(asked.lock().unwrap().len(), 1);
    assert!(h.seen.calls.lock().unwrap().is_empty(), "no fallback after a refusal");
    assert_eq!(h.stored().pending, None, "nothing started, so nothing pending");
}

#[test]
fn an_unknown_outcome_keeps_pending_and_never_launches() {
    let (asker, asked) = fake_service(ServiceAnswer::Unknown("reset".into()));
    let h = harness_with_service("0.1.0", "test.key.pub", Launch::Starts, Some(asker));
    good_release(&h);
    h.check(true);
    let s = h.install();
    match s.phase {
        UpdatePhase::InstallFailed { message } => {
            assert_eq!(message, "canvas-rgb may be installing the update; it restarts on its own.")
        }
        other => panic!("expected InstallFailed, got {other:?}"),
    }
    assert_eq!(asked.lock().unwrap().len(), 1);
    assert!(h.seen.calls.lock().unwrap().is_empty(), "no second setup beside the service's");
    assert_eq!(h.stored().pending.map(|p| p.version).as_deref(), Some("0.1.1"), "pending stays for the next start");
}

fn after_update_controller(h: &Harness, current: &str) -> Controller {
    Controller::new(
        Settings { ..Settings::production() }.with_dir(h.dir.path()),
        v(current),
        Arc::new(|_: &Path| Ok(None)),
        Box::new(|_| {}),
    )
}

#[test]
fn an_update_started_elsewhere_is_recorded_when_the_installer_starts_the_tray() {
    let h = harness("0.1.1", "test.key.pub", Launch::Starts);
    let result_path = h.dir.path().join("update-result.json");
    std::fs::write(&result_path, r#"{"version":"0.1.1","ok":true}"#).unwrap();
    let ctl = after_update_controller(&h, "0.1.1");
    ctl.settle_unrecorded_update();
    let s = ctl.state();
    assert_eq!(s.updated_to.as_ref().map(|u| u.version.as_str()), Some("0.1.1"));
    assert_eq!(state::load(&h.dir.path().join("update.json")).last_settled.as_deref(), Some("0.1.1"));
    // Dismissed, then a stale report on a later --after-update start: not news again.
    ctl.dismiss_updated();
    let again = after_update_controller(&h, "0.1.1");
    again.settle_unrecorded_update();
    assert_eq!(again.state().updated_to, None, "a version already recorded is not recorded twice");
}

#[test]
fn a_stale_pending_does_not_hide_a_newer_install_from_the_command_line() {
    // pending=0.1.4 from a tray install that ended unknown; `canvas-rgb update` then installed 0.1.5.
    let h = harness("0.1.5", "test.key.pub", Launch::Starts);
    state::save(
        &h.dir.path().join("update.json"),
        &state::Loaded::new(Stored { pending: Some(info("0.1.4")), pending_since_ms: Some(now_ms()), ..Stored::default() }),
    )
    .unwrap();
    std::fs::write(h.dir.path().join("update-result.json"), r#"{"version":"0.1.5","ok":true}"#).unwrap();
    let ctl = after_update_controller(&h, "0.1.5");
    ctl.settle_unrecorded_update();
    ctl.reconcile_pending();
    let s = ctl.state();
    assert_eq!(s.updated_to.as_ref().map(|u| u.version.as_str()), Some("0.1.5"));
    assert_eq!(s.phase, UpdatePhase::Idle, "0.1.4 is not reported as failed or installing");
    assert_eq!(state::load(&h.dir.path().join("update.json")).pending, None);
}

#[test]
fn a_pending_older_than_the_running_version_is_dropped_without_a_failure() {
    let h = harness("0.1.5", "test.key.pub", Launch::Starts);
    state::save(
        &h.dir.path().join("update.json"),
        &state::Loaded::new(Stored { pending: Some(info("0.1.4")), pending_since_ms: Some(now_ms()), ..Stored::default() }),
    )
    .unwrap();
    let ctl = after_update_controller(&h, "0.1.5");
    ctl.reconcile_pending();
    assert_eq!(ctl.state().phase, UpdatePhase::Idle);
    assert_eq!(state::load(&h.dir.path().join("update.json")).pending, None);
}

#[test]
fn a_pending_for_the_running_version_still_settles_with_its_notes() {
    let h = harness("0.1.5", "test.key.pub", Launch::Starts);
    state::save(
        &h.dir.path().join("update.json"),
        &state::Loaded::new(Stored { pending: Some(info("0.1.5")), pending_since_ms: Some(now_ms()), ..Stored::default() }),
    )
    .unwrap();
    std::fs::write(h.dir.path().join("update-result.json"), r#"{"version":"0.1.5","ok":true}"#).unwrap();
    let ctl = after_update_controller(&h, "0.1.5");
    ctl.settle_unrecorded_update();
    ctl.reconcile_pending();
    assert_eq!(ctl.state().updated_to, Some(info("0.1.5")), "the pending's notes travel with it");
}

#[test]
fn an_unrecorded_report_that_does_not_match_is_ignored() {
    let h = harness("0.1.1", "test.key.pub", Launch::Starts);
    let result_path = h.dir.path().join("update-result.json");
    for report in [
        r#"{"version":"0.1.0","ok":true}"#,                 // another version
        r#"{"version":"0.1.1","ok":false,"message":"no"}"#, // failed
    ] {
        std::fs::write(&result_path, report).unwrap();
        let ctl = after_update_controller(&h, "0.1.1");
        ctl.settle_unrecorded_update();
        assert_eq!(ctl.state().updated_to, None, "{report}");
    }
    // A running version that differs from the report's (the old tray is still up).
    std::fs::write(&result_path, r#"{"version":"0.1.1","ok":true}"#).unwrap();
    let ctl = after_update_controller(&h, "0.1.0");
    ctl.settle_unrecorded_update();
    assert_eq!(ctl.state().updated_to, None);
    // No report at all.
    std::fs::remove_file(&result_path).unwrap();
    let ctl = after_update_controller(&h, "0.1.1");
    ctl.settle_unrecorded_update();
    assert_eq!(ctl.state().updated_to, None);
}

#[test]
fn a_failed_update_started_elsewhere_is_shown_when_the_installer_starts_the_tray() {
    // A-160: nothing pending in the tray (the command line started it), setup failed, and the
    // installer started this tray with --after-update. The failure and its reason are shown.
    let h = harness("0.1.1", "test.key.pub", Launch::Starts);
    std::fs::write(
        h.dir.path().join("update-result.json"),
        r#"{"version":"0.1.1","ok":false,"code":10,"message":"Setup could not finish the background part."}"#,
    )
    .unwrap();
    let ctl = after_update_controller(&h, "0.1.1");
    ctl.settle_unrecorded_update();
    let s = ctl.state();
    assert_eq!(s.phase, UpdatePhase::InstallFailed { message: "Setup could not finish the background part.".into() });
    assert_eq!(s.available.as_ref().map(|u| u.version.as_str()), Some("0.1.1"));
    assert_eq!(ctl.failed_version().as_deref(), Some("0.1.1"));
    assert_eq!(s.updated_to, None);
    // Not news again on a later --after-update start with the same stale report.
    let again = after_update_controller(&h, "0.1.1");
    again.settle_unrecorded_update();
    assert_eq!(again.state().phase, UpdatePhase::Idle, "the same failure is not shown twice");
}

#[test]
fn a_failed_unrecorded_report_for_another_version_is_ignored() {
    let h = harness("0.1.1", "test.key.pub", Launch::Starts);
    std::fs::write(
        h.dir.path().join("update-result.json"),
        r#"{"version":"0.1.0","ok":false,"code":10,"message":"Setup could not finish."}"#,
    )
    .unwrap();
    let ctl = after_update_controller(&h, "0.1.1");
    ctl.settle_unrecorded_update();
    assert_eq!(ctl.state().phase, UpdatePhase::Idle);
    assert_eq!(ctl.failed_version(), None);
}

#[test]
fn a_failed_unrecorded_report_for_a_newer_version_is_shown() {
    // A-160: setup fails before it copies anything (downloading a component in
    // PrepareToInstall), so this tray is still the OLD version while the report names the newer
    // one that did not install. The failure is shown either way; an ok report for a newer
    // version still proves nothing here.
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    std::fs::write(
        h.dir.path().join("update-result.json"),
        r#"{"version":"0.1.1","ok":false,"code":10,"message":"Setup could not download a component."}"#,
    )
    .unwrap();
    let ctl = after_update_controller(&h, "0.1.0");
    ctl.settle_unrecorded_update();
    let s = ctl.state();
    assert_eq!(s.phase, UpdatePhase::InstallFailed { message: "Setup could not download a component.".into() });
    assert_eq!(s.available.as_ref().map(|u| u.version.as_str()), Some("0.1.1"));
    assert_eq!(ctl.failed_version().as_deref(), Some("0.1.1"));
    assert_eq!(s.updated_to, None);
}

#[test]
fn a_failed_unrecorded_report_is_shown_again_when_the_same_version_fails_again_later() {
    // The mark is the report file itself (its version and when setup wrote it), not the version
    // alone: the same file is not news twice, but a second failed attempt at the same version
    // writes a new report and is shown again.
    let h = harness("0.1.1", "test.key.pub", Launch::Starts);
    let result_path = h.dir.path().join("update-result.json");
    let write_report = |message: &str, later: std::time::Duration| {
        std::fs::write(&result_path, format!(r#"{{"version":"0.1.1","ok":false,"message":"{message}"}}"#)).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&result_path)
            .unwrap()
            .set_modified(std::time::SystemTime::now() + later)
            .unwrap();
    };
    write_report("first failure", std::time::Duration::ZERO);
    let ctl = after_update_controller(&h, "0.1.1");
    ctl.settle_unrecorded_update();
    assert_eq!(ctl.state().phase, UpdatePhase::InstallFailed { message: "first failure".into() });
    // The same stale file on a later start: not news again.
    let again = after_update_controller(&h, "0.1.1");
    again.settle_unrecorded_update();
    assert_eq!(again.state().phase, UpdatePhase::Idle, "the same report file is not shown twice");
    // The same version fails again later: setup writes a new report, and it is shown again.
    write_report("second failure", std::time::Duration::from_secs(120));
    let third = after_update_controller(&h, "0.1.1");
    third.settle_unrecorded_update();
    assert_eq!(third.state().phase, UpdatePhase::InstallFailed { message: "second failure".into() });
}

#[test]
fn an_unrecorded_failure_is_not_shown_while_setup_still_runs() {
    // Setup writes "did not finish" before it copies, and the service's resume can start this
    // tray beside a repair that is still running (#950). While setup holds its lock the report
    // is not an answer yet: the follow loop looks again and shows the failure once setup ends.
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    std::fs::write(
        h.dir.path().join("update-result.json"),
        r#"{"version":"0.1.1","ok":false,"message":"setup did not finish"}"#,
    )
    .unwrap();
    let lock = std::fs::File::create(h.dir.path().join("update-running.lock")).unwrap();
    let ctl = after_update_controller(&h, "0.1.0");
    ctl.settle_unrecorded_update();
    assert_eq!(ctl.state().phase, UpdatePhase::Idle, "not settled while setup runs");
    assert_eq!(ctl.failed_version(), None);
    assert!(ctl.is_following(), "the follow loop takes over");
    assert!(ctl.follow_service_install(), "and looks again while setup runs");
    drop(lock);
    assert!(!ctl.follow_service_install(), "setup ended: settle now");
    assert_eq!(ctl.state().phase, UpdatePhase::InstallFailed { message: "setup did not finish".into() });
    assert_eq!(ctl.failed_version().as_deref(), Some("0.1.1"));
}

#[test]
fn an_after_update_start_with_no_report_settles_instead_of_waiting() {
    // A-162: --after-update reaches this tray only after setup is over (the service starts it
    // then, and setup writes its report before it relaunches the tray). No report then means
    // setup died without finishing, not "still installing".
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    state::save(
        &h.dir.path().join("update.json"),
        &state::Loaded::new(Stored { pending: Some(info("0.1.1")), pending_since_ms: Some(now_ms()), ..Stored::default() }),
    )
    .unwrap();
    let ctl = after_update_controller(&h, "0.1.0");
    ctl.reconcile_pending();
    assert_eq!(ctl.state().phase, UpdatePhase::Installing, "a plain start beside a running install still waits");
    assert_eq!(state::load(&h.dir.path().join("update.json")).pending.as_ref().map(|p| p.version.as_str()), Some("0.1.1"));
    ctl.reconcile_after_update();
    let s = ctl.state();
    assert!(matches!(&s.phase, UpdatePhase::InstallFailed { message } if message.contains("without finishing")), "{:?}", s.phase);
    assert_eq!(s.available, Some(info("0.1.1")));
    assert_eq!(state::load(&h.dir.path().join("update.json")).pending, None);
}

#[test]
fn an_older_report_does_not_answer_for_the_pending_update() {
    // The normal state after any update: its report is still on disk. Setup for the next version
    // then dies before it writes anything. Both ways a tray learns of it: the running tray, which
    // shows Installing, and a fresh one started by the service.
    for report in [
        r#"{"version":"0.1.0","ok":true}"#,
        r#"{"version":"0.1.0","ok":false,"message":"the old failure"}"#,
        r#"{"version":"0.1.2","ok":false,"message":"the old failure"}"#,
    ] {
        for running_tray in [true, false] {
            let h = harness("0.1.0", "test.key.pub", Launch::Starts);
            std::fs::write(h.dir.path().join("update-result.json"), report).unwrap();
            state::save(
                &h.dir.path().join("update.json"),
                &state::Loaded::new(Stored {
                    pending: Some(info("0.1.1")),
                    pending_since_ms: Some(now_ms() + 60_000),
                    ..Stored::default()
                }),
            )
            .unwrap();
            let ctl = after_update_controller(&h, "0.1.0");
            if running_tray {
                ctl.set_phase(UpdatePhase::Installing);
            }
            ctl.settle_unrecorded_update();
            ctl.reconcile_after_update();
            let s = ctl.state();
            assert!(
                matches!(&s.phase, UpdatePhase::InstallFailed { message } if message.contains("without finishing")),
                "{report} running={running_tray}: {:?}",
                s.phase
            );
            assert_eq!(ctl.failed_version().as_deref(), Some("0.1.1"));
        }
    }
}

#[test]
fn a_newer_report_that_replaces_the_pending_update_ends_installing() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    state::save(
        &h.dir.path().join("update.json"),
        &state::Loaded::new(Stored { pending: Some(info("0.1.1")), pending_since_ms: Some(now_ms() - 60_000), ..Stored::default() }),
    )
    .unwrap();
    std::fs::write(h.dir.path().join("update-result.json"), r#"{"version":"0.1.0","ok":true}"#).unwrap();
    let ctl = after_update_controller(&h, "0.1.0");
    ctl.set_phase(UpdatePhase::Installing);
    ctl.settle_unrecorded_update();
    ctl.reconcile_after_update();
    assert_eq!(ctl.state().phase, UpdatePhase::Idle, "checks and installs are possible again");
}

#[test]
fn an_update_started_elsewhere_is_not_called_failed_while_its_setup_runs_however_long() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    let result_path = h.dir.path().join("update-result.json");
    std::fs::write(&result_path, r#"{"version":"0.1.1","ok":false,"message":"setup did not finish"}"#).unwrap();
    let lock = std::fs::File::create(h.dir.path().join("update-running.lock")).unwrap();
    let ctl = after_update_controller(&h, "0.1.0").with_clock(Box::new(|| now_ms() + 24 * 60 * 60 * 1000));
    ctl.settle_unrecorded_update();
    assert!(ctl.is_following());
    assert!(ctl.follow_service_install(), "it looks again while setup runs");
    assert_eq!(ctl.state().phase, UpdatePhase::Idle, "setup can still finish");
    drop(lock);
    assert!(!ctl.follow_service_install());
    assert_eq!(ctl.state().phase, UpdatePhase::InstallFailed { message: "setup did not finish".into() });
}

#[test]
fn without_a_service_to_ask_the_launch_runs_as_before() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    h.check(true);
    assert_eq!(h.install().phase, UpdatePhase::Installing);
    assert_eq!(h.seen.calls.lock().unwrap().len(), 1);
}

#[test]
fn a_file_changed_after_the_download_fails_the_second_check_and_is_deleted() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    h.check(true);
    let update = h.ctl.begin_install().unwrap();
    let path = tauri::async_runtime::block_on(h.ctl.fetch(&update)).unwrap().expect("the download finished");
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[0] ^= 0xff;
    std::fs::write(&path, bytes).unwrap();
    let (s, _) = h.ctl.launch_stage(&update, &path);
    assert_eq!(s.phase, UpdatePhase::VerifyFailed);
    assert!(!path.exists());
    assert!(h.seen.calls.lock().unwrap().is_empty(), "never started");
    assert_eq!(h.stored().pending, None);
}

// ---- one operation at a time ----

#[test]
fn install_and_check_are_refused_while_an_operation_runs() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    h.check(true);
    let update = h.ctl.begin_install();
    assert!(update.is_some());
    assert!(matches!(h.ctl.state().phase, UpdatePhase::Downloading { .. }));
    assert!(h.ctl.begin_install().is_none(), "a second install is refused");
    let hits = h.server.hits("/latest.json");
    let s = h.check(true);
    assert!(matches!(s.phase, UpdatePhase::Downloading { .. }), "Check now is refused and returns the state");
    assert_eq!(h.server.hits("/latest.json"), hits, "no request went out");
    assert!(!h.ctl.auto_due(OffsetDateTime::now_utc()), "the schedule waits too");
    for busy in [
        UpdatePhase::Checking,
        UpdatePhase::Verifying,
        UpdatePhase::WaitingForUac,
        UpdatePhase::Installing,
    ] {
        h.ctl.set_phase(busy.clone());
        assert!(h.ctl.begin_install().is_none(), "{busy:?}");
        assert_eq!(h.check(true).phase, busy);
    }
}

#[test]
fn install_with_nothing_available_does_nothing() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    assert_eq!(h.install().phase, UpdatePhase::Idle);
    assert!(h.seen.calls.lock().unwrap().is_empty());
}

// ---- after an update ----

fn info(version: &str) -> UpdateInfo {
    UpdateInfo { version: version.into(), notes: format!("### Added

- notes for {version}"), pub_date: None }
}

fn result(version: &str, ok: bool, message: &str) -> InstallResult {
    InstallResult { version: version.into(), ok, message: message.into() }
}

#[test]
fn settle_decides_from_the_running_version_and_the_installers_report() {
    assert_eq!(settle("0.1.1", "0.1.1", Some(&result("0.1.1", true, ""))), Settled::Updated);
    assert_eq!(settle("0.1.1", "0.1.1", None), Settled::Updated, "no report, but the new version runs");
    assert_eq!(
        settle("0.1.1", "0.1.1", Some(&result("0.1.1", false, "Setup could not set up your account."))),
        Settled::Failed("Setup could not set up your account.".into()),
        "the new exe runs, but the installer said it failed"
    );
    assert!(matches!(settle("0.1.1", "0.1.0", None), Settled::Failed(m) if m.contains("without finishing")));
    assert!(matches!(settle("0.1.1", "0.1.0", Some(&result("0.1.1", true, ""))), Settled::Failed(m) if m.contains("still running")));
    assert_eq!(
        settle("0.1.1", "0.1.0", Some(&result("0.1.1", false, "no space"))),
        Settled::Failed("no space".into())
    );
    assert!(
        matches!(settle("0.1.1", "0.1.0", Some(&result("0.0.9", true, ""))), Settled::Failed(_)),
        "a result for another version proves nothing"
    );
}

#[test]
fn start_after_update_turns_pending_into_updated_to() {
    let h = harness("0.1.1", "test.key.pub", Launch::Starts);
    state::save(&h.dir.path().join("update.json"), &state::Loaded::new(Stored { pending: Some(info("0.1.1")), ..Stored::default() })).unwrap();
    std::fs::create_dir_all(h.dir.path().join("updates")).unwrap();
    std::fs::write(h.installer(), b"left over").unwrap();
    let ctl = Controller::new(
        Settings { ..Settings::production() }
            .with_dir(h.dir.path()),
        v("0.1.1"),
        Arc::new(|_: &Path| Ok(None)),
        Box::new(|_| {}),
    );
    ctl.reconcile_pending();
    let s = ctl.state();
    assert_eq!(s.updated_to, Some(info("0.1.1")), "the notes travel with it");
    assert_eq!(s.phase, UpdatePhase::Idle);
    let stored = state::load(&h.dir.path().join("update.json"));
    assert_eq!(stored.pending, None);
    assert_eq!(stored.updated_to, Some(info("0.1.1")));
    assert!(!h.installer().exists(), "the downloaded installer is swept away");
    assert!(ctl.dismiss_updated().updated_to.is_none());
    assert_eq!(state::load(&h.dir.path().join("update.json")).updated_to, None);
}

#[test]
fn start_with_a_failed_install_reports_the_installers_message() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    state::save(&h.dir.path().join("update.json"), &state::Loaded::new(Stored { pending: Some(info("0.1.1")), ..Stored::default() })).unwrap();
    std::fs::write(
        h.dir.path().join("update-result.json"),
        r#"{"version":"0.1.1","ok":false,"code":10,"message":"Setup could not finish."}"#,
    )
    .unwrap();
    let ctl = Controller::new(
        Settings::production().with_dir(h.dir.path()),
        v("0.1.0"),
        Arc::new(|_: &Path| Ok(None)),
        Box::new(|_| {}),
    );
    ctl.reconcile_pending();
    let s = ctl.state();
    assert_eq!(s.phase, UpdatePhase::InstallFailed { message: "Setup could not finish.".into() });
    assert_eq!(s.updated_to, None);
    assert_eq!(state::load(&h.dir.path().join("update.json")).pending, None);
    assert_eq!(s.available, Some(info("0.1.1")), "the failed release is on offer again, so the editor can name it");
    assert_eq!(ctl.failed_version().as_deref(), Some("0.1.1"));
}

#[test]
fn a_start_with_nothing_pending_changes_nothing() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    h.ctl.reconcile_pending();
    assert_eq!(h.ctl.state().phase, UpdatePhase::Idle);
    assert_eq!(h.ctl.state().updated_to, None);
}

impl Settings {
    /// Test helper: production settings, with every path moved under `dir`.
    fn with_dir(mut self, dir: &Path) -> Self {
        self.updates_dir = dir.join("updates");
        self.state_path = dir.join("update.json");
        self.prefs_path = dir.join("prefs.json");
        self.result_path = dir.join("update-result.json");
        self.guard_root = dir.to_path_buf();
        self.progress_every = Duration::ZERO;
        self.download_timeout = TEST_DOWNLOAD_TIMEOUT;
        self
    }
}

#[test]
fn the_after_update_argument_is_found() {
    assert!(has_after_update_arg(&["canvas-rgb.exe", "--after-update"]));
    assert!(!has_after_update_arg(&["canvas-rgb.exe", "--onboard"]));
    assert!(!has_after_update_arg::<&str>(&[]));
}

// ---- starting the installer ----

#[test]
fn installer_arguments_have_update_and_no_suppressed_message_boxes() {
    let args: Vec<&str> = launch::INSTALLER_ARGS.split(' ').collect();
    assert_eq!(args, ["/SILENT", "/NORESTART", "/UPDATE"]);
}

#[test]
fn run_locked_holds_the_file_while_the_installer_starts() {
    let dir = TempDir::new();
    let path = dir.path().join("setup.exe");
    std::fs::write(&path, b"installer bytes").unwrap();
    let seen = Mutex::new(None);
    let out = launch::run_locked(
        &path,
        &|bytes| bytes == b"installer bytes",
        &|p| {
            *seen.lock().unwrap() = Some((
                std::fs::OpenOptions::new().write(true).open(p).is_err(),
                std::fs::remove_file(p).is_err(),
                std::fs::rename(p, p.with_extension("moved")).is_err(),
                std::fs::read(p).is_ok(),
            ));
            Ok(None)
        },
    );
    assert_eq!(out, Ok(None));
    assert_eq!(*seen.lock().unwrap(), Some((true, true, true, true)), "write, delete and rename blocked; reading allowed");
    assert!(std::fs::OpenOptions::new().write(true).open(&path).is_ok(), "released afterwards");
}

#[test]
fn run_locked_deletes_a_file_that_fails_its_check_and_never_runs_it() {
    let dir = TempDir::new();
    let path = dir.path().join("setup.exe");
    std::fs::write(&path, b"tampered").unwrap();
    let ran = AtomicBool::new(false);
    let out = launch::run_locked(&path, &|_| false, &|_| {
        ran.store(true, Ordering::SeqCst);
        Ok(None)
    });
    assert_eq!(out, Err(LaunchError::VerifyFailed));
    assert!(!ran.load(Ordering::SeqCst));
    assert!(!path.exists());
}

#[test]
fn run_locked_maps_declined_and_failures() {
    let dir = TempDir::new();
    let path = dir.path().join("setup.exe");
    std::fs::write(&path, b"x").unwrap();
    assert_eq!(launch::run_locked(&path, &|_| true, &|_| Err(RunError::Declined)), Err(LaunchError::Declined));
    assert_eq!(
        launch::run_locked(&path, &|_| true, &|_| Err(RunError::Failed("no".into()))),
        Err(LaunchError::Failed("no".into()))
    );
    assert!(path.exists(), "a refused or failed start keeps the file for another try");
    assert!(matches!(
        launch::run_locked(&dir.path().join("missing.exe"), &|_| true, &|_| Ok(None)),
        Err(LaunchError::Failed(_))
    ));
}

/// The share mode must not stop Windows from loading the file as a program: copy a harmless
/// system exe, hold it the way the tray does, and run it (it prints its help and exits).
#[cfg(windows)]
#[test]
fn a_held_file_can_still_be_run_as_a_program() {
    let dir = TempDir::new();
    let path = dir.path().join("whoami-copy.exe");
    let system = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    std::fs::copy(system.join("System32").join("whoami.exe"), &path).unwrap();
    let out = launch::run_locked(&path, &|_| true, &|p| {
        let status = std::process::Command::new(p)
            .arg("/?")
            .stdout(std::process::Stdio::null())
            .status()
            .map_err(|e| RunError::Failed(e.to_string()))?;
        if status.success() {
            Ok(None)
        } else {
            Err(RunError::Failed(format!("exit {status}")))
        }
    });
    assert_eq!(out, Ok(None));
}

// ---- the shipped config agrees with the code ----

#[test]
fn tauri_conf_repeats_the_compiled_key_and_feed_and_requires_a_signed_version() {
    let conf: serde_json::Value = serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
    let u = &conf["plugins"]["updater"];
    assert_eq!(u["pubkey"], rules::PUBKEY);
    assert_eq!(rules::PUBKEY, canvas_proto::consts::UPDATE_PUBKEY, "the tray and the service share one key");
    assert_eq!(u["endpoints"], serde_json::json!([rules::ENDPOINT]));
    assert_eq!(u["requireSignedVersion"], true);
    assert!(!u.to_string().contains("dangerous"), "no dangerous switch in the shipped config");
}

#[test]
fn the_editor_cannot_call_the_plugins_install_commands() {
    let caps = include_str!("../../capabilities/default.json");
    assert!(!caps.contains("updater"), "no updater permission for the editor");
}

#[test]
fn the_compiled_key_is_a_minisign_public_key() {
    // base64 of "untrusted comment: minisign public key: "
    assert!(rules::PUBKEY.starts_with("dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6"));
    assert!(!rules::PUBKEY.contains(char::is_whitespace));
}

// ---- hostile folders ----

/// `mklink /J`: a directory junction, the case a symlink check alone would miss.
fn make_junction(link: &Path, target: &Path) {
    let status = std::process::Command::new("cmd")
        .arg("/C")
        .arg("mklink")
        .arg("/J")
        .arg(link)
        .arg(target)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "mklink /J failed");
}

#[test]
fn a_junction_as_the_updates_folder_is_never_written_through_or_cleared() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    h.check(true);
    let target = h.dir.path().join("elsewhere");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("victim.txt"), b"keep me").unwrap();
    make_junction(&h.dir.path().join("updates"), &target);

    let s = h.install();
    match &s.phase {
        UpdatePhase::InstallFailed { message } => assert!(message.contains("junction"), "{message}"),
        other => panic!("expected InstallFailed, got {other:?}"),
    }
    let names: Vec<_> = std::fs::read_dir(&target).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(names, vec![std::ffi::OsString::from("victim.txt")], "nothing written into the target");
    assert_eq!(std::fs::read(target.join("victim.txt")).unwrap(), b"keep me", "nothing deleted from it");
    assert!(h.seen.calls.lock().unwrap().is_empty(), "no installer was started");

    // The sweep after an update leaves it alone too.
    h.ctl.reconcile_pending();
    assert!(target.join("victim.txt").exists());
    drop(h); // the junction goes first (remove_dir on a junction removes only the link)
}

#[test]
fn a_junction_higher_up_is_refused_and_named() {
    let dir = TempDir::new();
    let real = dir.path().join("real");
    std::fs::create_dir_all(real.join("updates")).unwrap();
    make_junction(&dir.path().join("tray"), &real);
    let err = state::refuse_reparse(dir.path(), &dir.path().join("tray").join("updates")).unwrap_err();
    assert!(err.contains("tray") && err.contains("junction"), "{err}");
    assert!(state::refuse_reparse(dir.path(), &dir.path().join("real").join("updates")).is_ok());
    assert!(state::refuse_reparse(dir.path(), &dir.path().join("not-there").join("updates")).is_ok());
    assert!(state::refuse_reparse(dir.path(), Path::new(r"C:\elsewhere")).is_err(), "outside the root");
}

#[test]
fn a_junction_on_the_load_path_is_refused_and_nothing_is_copied_aside_through_it() {
    let dir = TempDir::new();
    let real = dir.path().join("real");
    std::fs::create_dir_all(&real).unwrap();
    // Damaged content behind the junction: an unguarded load would copy it aside INTO the target.
    std::fs::write(real.join("update.json"), "{ not json").unwrap();
    make_junction(&dir.path().join("tray"), &real);
    let path = dir.path().join("tray").join("update.json");
    let loaded = state::load_guarded(dir.path(), &path);
    assert_eq!(loaded.value, Stored::default());
    assert!(loaded.blocked, "a load refused for a junction refuses saves too");
    assert!(!real.join("update.json.corrupt").exists(), "nothing copied aside through the junction");
    assert_eq!(std::fs::read_to_string(real.join("update.json")).unwrap(), "{ not json", "the file behind the junction keeps its bytes");
    // A plain path under the same root still loads (and copies a damaged file aside) as before.
    let plain = dir.path().join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    std::fs::write(plain.join("update.json"), "{ not json").unwrap();
    let loaded = state::load_guarded(dir.path(), &plain.join("update.json"));
    assert_eq!(loaded.value, Stored::default());
    assert!(!loaded.blocked);
    assert!(plain.join("update.json.corrupt").exists());
}

// ---- no stale offer ----

#[test]
fn a_failed_recheck_withdraws_the_offer() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    assert_eq!(h.check(true).phase, UpdatePhase::Available);
    h.server.set("/latest.json", Resp::status(500));
    let s = h.check(true);
    assert!(matches!(s.phase, UpdatePhase::CheckFailed { .. }));
    assert!(s.available.is_none(), "nothing stale on offer");
    assert!(h.ctl.begin_install().is_none(), "nothing installable either");
    assert!(matches!(h.install().phase, UpdatePhase::CheckFailed { .. }));
    assert_eq!(h.server.hits("/setup.exe"), 0);
    assert!(h.seen.calls.lock().unwrap().is_empty());
}

// ---- after the installer starts ----

#[test]
fn a_started_installer_with_no_process_to_follow_does_not_stick_on_installing() {
    let h = harness("0.1.0", "test.key.pub", Launch::NoHandle);
    good_release(&h);
    h.check(true);
    let s = h.install();
    match &s.phase {
        UpdatePhase::InstallFailed { message } => assert!(message.contains("cannot follow"), "{message}"),
        other => panic!("expected InstallFailed, got {other:?}"),
    }
    assert_eq!(h.stored().pending.map(|p| p.version).as_deref(), Some("0.1.1"), "pending stays: the installer may be running");
    assert_eq!(h.ctl.failed_version().as_deref(), Some("0.1.1"));
}

#[test]
fn the_tray_waits_for_a_real_process_and_then_reads_the_installers_report() {
    for (report, want) in [
        (Some(r#"{"version":"0.1.1","ok":false,"code":10,"message":"Setup could not finish."}"#), "Setup could not finish."),
        (None, "The installer ended without finishing."),
        (
            Some(r#"{"version":"0.1.1","ok":true,"code":0,"message":""}"#),
            "Installed, but the old canvas-rgb is still running. Quit it and start it again.",
        ),
    ] {
        // The report is written by the launcher, after the tray stamped the start, as the real
        // installer does; a file already there before the start would be a previous run's.
        let how = match report {
            Some(report) => Launch::ProcessWithReport(report),
            None => Launch::Process,
        };
        let h = harness("0.1.0", "test.key.pub", how);
        good_release(&h);
        h.check(true);
        let update = h.ctl.begin_install().unwrap();
        let s = tauri::async_runtime::block_on(h.ctl.run_install(&update));
        assert_eq!(s.phase, UpdatePhase::InstallFailed { message: want.into() });
        assert!(h.phases().contains(&UpdatePhase::Installing), "Installing was shown while the process ran");
        assert_eq!(h.stored().pending, None, "settled");
        assert_eq!(h.ctl.failed_version().as_deref(), Some("0.1.1"));
    }
}

// ---- hosts, https, redirects and progress for the download ----

#[test]
fn the_download_follows_a_redirect_to_an_allowed_host_and_refuses_a_foreign_one() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    h.check(true);
    let payload = h.server.routes.lock().unwrap().get("/setup.exe").unwrap().clone();
    h.server.set("/real.exe", payload);
    h.server.set("/setup.exe", Resp::status(302).header("Location", &h.server.url("/real.exe")));
    assert_eq!(h.install().phase, UpdatePhase::Installing, "allowed hop");
    assert_eq!(h.server.hits("/real.exe"), 1);

    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    h.check(true);
    h.server.set("/setup.exe", Resp::status(302).header("Location", "http://evil.example/setup.exe"));
    let s = h.install();
    assert!(matches!(s.phase, UpdatePhase::InstallFailed { .. }), "{:?}", s.phase);
    assert!(h.seen.calls.lock().unwrap().is_empty());
    assert!(!h.installer().exists());
}

#[test]
fn an_http_download_address_is_refused_before_any_request() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    let settings = Settings {
        endpoint: h.server.url("/latest.json").parse().unwrap(),
        experimental_endpoint: h.server.url("/experimental.json").parse().unwrap(),
        pubkey: fixture_text("test.key.pub"),
        policy: DownloadPolicy { https_only: false, hosts: vec!["127.0.0.1".into()] },
        updates_dir: h.dir.path().join("u5"),
        state_path: h.dir.path().join("s5.json"),
        prefs_path: h.dir.path().join("p5.json"),
        result_path: h.dir.path().join("r5.json"),
        guard_root: h.dir.path().to_path_buf(),
        progress_every: Duration::ZERO,
        download_timeout: TEST_DOWNLOAD_TIMEOUT,
    };
    let mut ctl = Controller::new(settings, v("0.1.0"), Arc::new(|_: &Path| Ok(None)), Box::new(|_| {}));
    assert_eq!(tauri::async_runtime::block_on(ctl.check(&h.handle, true)).phase, UpdatePhase::Available);
    ctl.settings.policy = DownloadPolicy { https_only: true, hosts: vec!["127.0.0.1".into()] };
    let s = tauri::async_runtime::block_on(Arc::new(ctl).install());
    assert!(matches!(s.phase, UpdatePhase::InstallFailed { .. }), "{:?}", s.phase);
    assert_eq!(h.server.hits("/setup.exe"), 0);
}

#[test]
fn download_progress_is_sent_with_the_real_byte_counts() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    let payload = fixture("payload.bin");
    h.server.set("/setup.exe", Resp::ok(payload.clone()).chunked(8));
    h.check(true);
    assert_eq!(h.install().phase, UpdatePhase::Installing);
    let phases = h.phases();
    let counts: Vec<(u64, Option<u64>)> = phases
        .iter()
        .filter_map(|p| match p {
            UpdatePhase::Downloading { downloaded, total } if *downloaded > 0 => Some((*downloaded, *total)),
            _ => None,
        })
        .collect();
    assert!(counts.len() >= 2, "several progress events: {counts:?}");
    assert!(counts.windows(2).all(|w| w[0].0 <= w[1].0), "never goes backwards: {counts:?}");
    assert!(counts.iter().all(|c| c.1 == Some(payload.len() as u64)), "total from Content-Length: {counts:?}");
    assert_eq!(counts.last().unwrap().0, payload.len() as u64, "ends at the full size");
    let at = |want: &UpdatePhase| phases.iter().position(|p| p == want).unwrap();
    let last_download = phases.iter().rposition(|p| matches!(p, UpdatePhase::Downloading { .. })).unwrap();
    assert!(last_download < at(&UpdatePhase::Verifying) && at(&UpdatePhase::Verifying) < at(&UpdatePhase::WaitingForUac));
}

/// Aborting the download stops the bytes (#752, T6 step 1).
///
/// The install task's handle is dropped at its spawn, so nothing can abort it today. This test takes
/// the [`Update`] the check stored, runs the same `download` the install task runs against the fake
/// server, aborts that task (what a Cancel would have to do), and watches the server's byte counter.
/// PASS = the counter stops growing after the abort (one chunk may still be in flight). FAIL = it
/// keeps growing, or the download finishes.
#[test]
fn aborting_the_download_stops_the_bytes() {
    const CHUNK: usize = 64 * 1024;
    // 16 MiB, a chunk every 30 ms: about 8 s in all. Longer than this test waits, so an abort that
    // does nothing shows as a growing counter rather than as a finished download.
    const PAYLOAD: usize = 16 * 1024 * 1024;
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    h.server.set("/setup.exe", Resp::ok(vec![7u8; PAYLOAD]).chunked(CHUNK));
    h.check(true);
    let update = h.ctl.lock().update.clone().expect("the check stored the release");
    let task = tauri::async_runtime::spawn(async move {
        let _ = update.download(|_chunk, _total| {}, || {}).await;
    });
    // Let some bytes flow before aborting.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while h.server.sent() < 4 * CHUNK as u64 {
        assert!(std::time::Instant::now() < deadline, "the fake server sent nothing: {}", h.server.sent());
        assert!(!task.inner().is_finished(), "the download ended before it could be aborted");
        std::thread::sleep(Duration::from_millis(10));
    }
    task.abort();
    let at_abort = h.server.sent();
    std::thread::sleep(Duration::from_secs(2));
    let first = h.server.sent();
    std::thread::sleep(Duration::from_millis(500));
    let second = h.server.sent();
    assert_eq!(
        first, second,
        "the counter kept growing after the abort: {at_abort} at the abort, then {first}, then {second}"
    );
    assert!(
        second - at_abort <= CHUNK as u64,
        "at most one in-flight chunk after the abort: {at_abort} at the abort, {second} after"
    );
    assert!(second < PAYLOAD as u64, "the download completed: {second}");
    eprintln!("bytes written: {at_abort} at the abort, {first} after 2 s, {second} 500 ms later");
}

/// Waits until the fake server has written at least `least` body bytes.
fn wait_for_bytes(h: &Harness, least: u64) {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while h.server.sent() < least {
        assert!(std::time::Instant::now() < deadline, "the fake server sent nothing: {}", h.server.sent());
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Cancel download stops the bytes and keeps the version on offer (#752, T6).
#[test]
fn cancel_download_stops_the_bytes_and_keeps_the_version_on_offer() {
    const CHUNK: usize = 64 * 1024;
    const PAYLOAD: usize = 16 * 1024 * 1024;
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    h.server.set("/setup.exe", Resp::ok(vec![7u8; PAYLOAD]).chunked(CHUNK));
    h.check(true);
    h.ctl.spawn_check_and_install(&h.handle);
    wait_for_bytes(&h, 4 * CHUNK as u64);
    let state = h.ctl.cancel_download();
    let at_cancel = h.server.sent();
    assert_eq!(state.phase, UpdatePhase::Available, "the download stopped, the offer stays");
    assert_eq!(state.available.as_ref().map(|a| a.version.as_str()), Some("0.1.1"), "the version is still on offer");
    std::thread::sleep(Duration::from_secs(2));
    let first = h.server.sent();
    std::thread::sleep(Duration::from_millis(500));
    let second = h.server.sent();
    assert_eq!(
        first, second,
        "the counter kept growing after the cancel: {at_cancel} at the cancel, then {first}, then {second}"
    );
    assert!(
        second - at_cancel <= CHUNK as u64,
        "at most one in-flight chunk after the cancel: {at_cancel} at the cancel, {second} after"
    );
    assert!(second < PAYLOAD as u64, "the download completed: {second}");
    eprintln!("cancel bytes: {at_cancel} at the cancel, {first} after 2 s, {second} 500 ms later");
}

/// Cancel outside a download changes nothing (#752, T6).
#[test]
fn cancel_outside_a_download_changes_nothing() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    h.check(true);
    let before = h.ctl.state();
    let after = h.ctl.cancel_download();
    assert_eq!(after.phase, before.phase, "Available is left alone");
    assert_eq!(after.available, before.available, "the offer is untouched");

    // While the installer runs (Installing): still left alone.
    assert_eq!(h.install().phase, UpdatePhase::Installing);
    let after = h.ctl.cancel_download();
    assert_eq!(after.phase, UpdatePhase::Installing, "an install is not a download");
    assert_eq!(h.seen.calls.lock().unwrap().len(), 1, "the installer still started once");
}

/// Install after a cancel downloads the whole file again, from zero (#752, T6).
#[test]
fn install_after_cancel_downloads_again_from_zero() {
    const CHUNK: usize = 64 * 1024;
    const PAYLOAD: usize = 16 * 1024 * 1024;
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    h.server.set("/setup.exe", Resp::ok(vec![7u8; PAYLOAD]).chunked(CHUNK));
    h.check(true);
    h.ctl.spawn_check_and_install(&h.handle);
    wait_for_bytes(&h, 4 * CHUNK as u64);
    h.ctl.cancel_download();
    // The signed fixture is small: the second install fetches it whole.
    let payload = fixture("payload.bin");
    h.server.set("/setup.exe", Resp::ok(payload.clone()));
    let marks = h.states.lock().unwrap().len();
    let state = h.install();
    assert_eq!(state.phase, UpdatePhase::Installing, "the second install ran");
    let fresh: Vec<u64> = h.states.lock().unwrap()[marks..]
        .iter()
        .filter_map(|s| match &s.phase {
            UpdatePhase::Downloading { downloaded, .. } if *downloaded > 0 => Some(*downloaded),
            _ => None,
        })
        .collect();
    assert_eq!(
        fresh,
        vec![payload.len() as u64],
        "the whole small file in one event: a resumed download would start at the cancelled count, not at zero"
    );
    assert_eq!(h.server.hits("/setup.exe"), 2, "the file was asked for again");
}

// ---- timeouts and a damaged state file ----/// A server that promises the installer and never sends it.
///
/// The download must fail at the deadline the test sets. With the production's fifteen minutes it
/// would hold the test for a quarter of an hour instead, and a run of the suite that met such a
/// server was the one that hung (#242).
#[test]
fn a_download_that_never_ends_fails_at_the_deadline_the_test_sets() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    h.server.set("/setup.exe", Resp::ok(fixture("payload.bin")).holding());
    let ctl = Arc::new(Controller::new(
        Settings {
            endpoint: h.server.url("/latest.json").parse().unwrap(),
            experimental_endpoint: h.server.url("/experimental.json").parse().unwrap(),
            pubkey: fixture_text("test.key.pub"),
            policy: DownloadPolicy { https_only: false, hosts: vec!["127.0.0.1".into()] },
            updates_dir: h.dir.path().join("u9"),
            state_path: h.dir.path().join("s9.json"),
            prefs_path: h.dir.path().join("p9.json"),
            result_path: h.dir.path().join("r9.json"),
            guard_root: h.dir.path().to_path_buf(),
            progress_every: Duration::ZERO,
            download_timeout: Duration::from_secs(1),
        },
        v("0.1.0"),
        Arc::new(|_: &Path| Ok(None)),
        Box::new(|_| {}),
    ));
    assert_eq!(
        tauri::async_runtime::block_on(ctl.check(&h.handle, true)).phase,
        UpdatePhase::Available
    );
    let s = tauri::async_runtime::block_on(ctl.install());
    assert!(matches!(s.phase, UpdatePhase::InstallFailed { .. }), "{:?}", s.phase);
}

#[test]
fn a_timeout_after_connecting_is_not_offline() {
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    let keep = std::thread::spawn(move || {
        // Accept and say nothing, until the client gives up.
        let held: Vec<_> = silent.incoming().take(1).flatten().collect();
        std::thread::sleep(std::time::Duration::from_millis(800));
        drop(held);
    });
    let url = format!("http://127.0.0.1:{port}/latest.json");
    let err = tauri::async_runtime::block_on(async {
        reqwest::Client::builder()
            .timeout(std::time::Duration::from_millis(200))
            .build()
            .unwrap()
            .get(&url)
            .send()
            .await
    })
    .unwrap_err();
    assert!(err.is_timeout() && !err.is_connect(), "{err:?}");
    let reason = tauri::async_runtime::block_on(classify(&tauri_plugin_updater::Error::Reqwest(err), &url.parse().unwrap()));
    assert_eq!(reason, CheckFailReason::Other);
    keep.join().unwrap();
}

#[test]
fn a_corrupt_state_file_is_copied_aside_and_the_tray_carries_on_638() {
    let dir = TempDir::new();
    let path = dir.path().join("update.json");
    let original = r#"{"pending": {"version": "0.1.1", "notes": "n""#;
    std::fs::write(&path, original).unwrap(); // cut off
    let mut loaded = state::load(&path);
    assert_eq!(loaded.skipped_version, None, "the defaults");
    assert_eq!(std::fs::read_to_string(dir.path().join("update.json.corrupt")).unwrap(), original);
    assert!(path.exists(), "the damaged file is not moved: its copy keeps the bytes");
    // Skipping a version is saved and read back from the same folder.
    loaded.skipped_version = Some("0.3.0".into());
    state::save(&path, &loaded).unwrap();
    assert_eq!(state::load(&path).skipped_version.as_deref(), Some("0.3.0"));
}

// ---- review fixes: restart after a failed install, off-thread start, probe, result file ----

/// A tray that restarted after a failed `/UPDATE` run: `pending` is stored, the installer's report is
/// on disk, and no plugin `Update` object exists. Returns the controller and a launch counter.
fn restarted(h: &Harness, current: &str, pending: &str) -> (Arc<Controller>, Arc<AtomicU32>) {
    state::save(&h.dir.path().join("update.json"), &state::Loaded::new(Stored { pending: Some(info(pending)), ..Stored::default() })).unwrap();
    std::fs::write(
        h.dir.path().join("update-result.json"),
        format!(r#"{{"version":"{pending}","ok":false,"code":10,"message":"Setup could not finish."}}"#),
    )
    .unwrap();
    let launches = Arc::new(AtomicU32::new(0));
    let counter = launches.clone();
    let ctl = Arc::new(Controller::new(
        h.ctl.settings.clone(),
        v(current),
        Arc::new(move |_: &Path| {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok(None)
        }),
        Box::new(|_| {}),
    ));
    ctl.reconcile_pending();
    (ctl, launches)
}

/// Presses Update now through the command the editor calls, and waits for it to end.
fn press_update_now(h: &Harness) -> UpdateState {
    h.handle.manage(h.ctl.clone());
    let first = update_install(h.handle.clone());
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let phase = h.ctl.state().phase;
        // `Available` is passed on the way from the check to the download: not an end.
        if matches!(phase, UpdatePhase::CheckFailed { .. } | UpdatePhase::Installing | UpdatePhase::InstallFailed { .. }) {
            return first;
        }
        assert!(Instant::now() < deadline, "Update now never ended: {phase:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The offer on screen can be a day old: Update now installs the release that is out now (#902).
#[test]
fn update_now_installs_the_newest_release_not_the_one_the_last_check_found() {
    let h = harness("0.0.9", "test.key.pub", Launch::NoHandle);
    h.server.release("0.1.0", &fixture_text("payload.v010.sig"), fixture("payload.bin"));
    assert_eq!(h.check(false).available.map(|a| a.version).as_deref(), Some("0.1.0"), "the day's check");
    good_release(&h);
    let first = press_update_now(&h);
    assert_eq!(h.ctl.state().available.map(|a| a.version).as_deref(), Some("0.1.1"));
    let calls = h.seen.calls.lock().unwrap();
    assert_eq!(calls.len(), 1, "one installer started");
    assert_eq!(calls[0].pending_in_state_file.as_deref(), Some("0.1.1"));
    assert_eq!(first.phase, UpdatePhase::Checking, "the answer to the press says what runs");
}

/// Update now with the feed down installs nothing, not even the release it had on offer (#902).
#[test]
fn update_now_installs_nothing_when_its_check_fails() {
    let h = harness("0.1.0", "test.key.pub", Launch::NoHandle);
    good_release(&h);
    h.check(false);
    h.server.set("/latest.json", Resp::status(500));
    press_update_now(&h);
    assert!(matches!(h.ctl.state().phase, UpdatePhase::CheckFailed { .. }), "{:?}", h.ctl.state().phase);
    assert_eq!(h.server.hits("/setup.exe"), 0, "nothing was downloaded");
    assert!(h.seen.calls.lock().unwrap().is_empty());
}

/// Skip or Later pressed while Update now checks calls the install off (#902); one pressed before
/// does not: Update now on a skipped version installs it.
#[test]
fn skip_or_later_during_the_check_calls_the_install_off() {
    type Choice = fn(&Controller) -> UpdateState;
    for (name, choose) in [("skip", Controller::skip as Choice), ("later", Controller::later as Choice)] {
        let h = harness("0.1.0", "test.key.pub", Launch::NoHandle);
        good_release(&h);
        h.check(false);
        assert!(h.ctl.begin(UpdatePhase::Checking));
        choose(&h.ctl);
        let s = tauri::async_runtime::block_on(h.ctl.run_check_and_install(&h.handle, h.ctl.offered()));
        assert_eq!(s.phase, UpdatePhase::Available, "{name}");
        assert_eq!(h.server.hits("/setup.exe"), 0, "{name}: nothing was downloaded");
        assert!(h.seen.calls.lock().unwrap().is_empty(), "{name}: no installer started");
        assert_eq!((s.skipped_version.is_some(), s.snoozed), (name == "skip", name == "later"), "the choice stands");

        // The choice was made before this press, so it installs.
        tauri::async_runtime::block_on(h.ctl.check_and_install(&h.handle));
        assert_eq!(h.seen.calls.lock().unwrap().len(), 1, "{name}: a new press installs");
    }
}

#[test]
fn try_again_after_a_restart_checks_first_and_installs_the_release() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    let (ctl, launches) = restarted(&h, "0.1.0", "0.1.1");
    assert!(matches!(ctl.state().phase, UpdatePhase::InstallFailed { .. }));
    assert!(ctl.begin_install().is_none(), "no live release object after a restart");
    let s = tauri::async_runtime::block_on(ctl.check_and_install(&h.handle));
    assert_eq!(h.server.hits("/latest.json"), 1, "it checked first");
    assert_eq!(launches.load(Ordering::SeqCst), 1, "then started the installer");
    assert!(matches!(s.phase, UpdatePhase::InstallFailed { ref message } if message.contains("cannot follow")), "{:?}", s.phase);
}

#[test]
fn try_again_after_a_restart_says_so_when_the_check_fails_or_finds_nothing() {
    // The feed is down.
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    h.server.set("/latest.json", Resp::status(500));
    let (ctl, launches) = restarted(&h, "0.1.0", "0.1.1");
    let s = tauri::async_runtime::block_on(ctl.check_and_install(&h.handle));
    assert!(matches!(s.phase, UpdatePhase::CheckFailed { .. }), "{:?}", s.phase);
    assert_eq!(launches.load(Ordering::SeqCst), 0);

    // The feed has nothing newer than what runs.
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    h.server.release("0.1.0", &fixture_text("payload.bin.sig"), fixture("payload.bin"));
    let (ctl, launches) = restarted(&h, "0.1.0", "0.1.1");
    let s = tauri::async_runtime::block_on(ctl.check_and_install(&h.handle));
    assert_eq!(s.phase, UpdatePhase::UpToDate);
    assert_eq!(launches.load(Ordering::SeqCst), 0);

    // The feed now offers something older than the release that failed: shown, not installed.
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    let (ctl, launches) = restarted(&h, "0.1.0", "0.1.2");
    let s = tauri::async_runtime::block_on(ctl.check_and_install(&h.handle));
    assert_eq!(s.phase, UpdatePhase::Available);
    assert_eq!(s.available.map(|a| a.version).as_deref(), Some("0.1.1"));
    assert_eq!(launches.load(Ordering::SeqCst), 0);
}

#[test]
fn try_again_after_a_restart_is_single_flight() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    let (ctl, _) = restarted(&h, "0.1.0", "0.1.1");
    ctl.set_phase(UpdatePhase::Installing);
    let hits = h.server.hits("/latest.json");
    let s = tauri::async_runtime::block_on(ctl.check_and_install(&h.handle));
    assert_eq!(s.phase, UpdatePhase::Installing);
    assert_eq!(h.server.hits("/latest.json"), hits, "no request went out");
}

#[test]
fn the_installer_start_runs_off_the_async_thread() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    let seen: Arc<Mutex<Option<std::thread::ThreadId>>> = Arc::default();
    let sink = seen.clone();
    let ctl = Arc::new(Controller::new(
        h.ctl.settings.clone(),
        v("0.1.0"),
        Arc::new(move |_: &Path| {
            *sink.lock().unwrap() = Some(std::thread::current().id());
            Ok(None)
        }),
        Box::new(|_| {}),
    ));
    tauri::async_runtime::block_on(ctl.check(&h.handle, true));
    let update = ctl.begin_install().unwrap();
    let here = std::thread::current().id();
    tauri::async_runtime::block_on(ctl.start_install(&update));
    let ran_on = seen.lock().unwrap().expect("the launcher ran");
    assert_ne!(ran_on, here, "ShellExecuteExW must not wait on the calling (async) thread");
}

#[test]
fn the_probe_maps_a_timeout_after_connecting_to_other_and_a_refusal_to_offline() {
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let url: Url = format!("http://127.0.0.1:{}/latest.json", silent.local_addr().unwrap().port()).parse().unwrap();
    // The connection is held until the probe has answered, not for a fixed time: the probe's
    // deadline is what the test is about, and a fixed hold would let a slow machine decide it.
    let (release, released) = std::sync::mpsc::channel();
    let keep = std::thread::spawn(move || {
        let held: Vec<_> = silent.incoming().take(1).flatten().collect();
        let _ = released.recv();
        drop(held);
    });
    assert_eq!(probe(&url, Duration::from_millis(300)), CheckFailReason::Other);
    let _ = release.send(());
    keep.join().unwrap();

    let dead = crate::api::closed_port();
    let url: Url = format!("http://{}/latest.json", dead.host_port()).parse().unwrap();
    assert_eq!(probe(&url, Duration::from_secs(5)), CheckFailReason::Offline);
}

#[test]
fn the_result_file_is_read_with_a_bom_and_with_non_ascii_or_bad_bytes() {
    let dir = TempDir::new();
    let path = dir.path().join("update-result.json");
    let body = r#"{"version":"0.1.1","ok":false,"code":10,"message":"Setup stopped"}"#;
    let mut with_bom = vec![0xEF, 0xBB, 0xBF];
    with_bom.extend_from_slice(body.as_bytes());
    std::fs::write(&path, &with_bom).unwrap();
    let r = read_result(&path).expect("a BOM does not hide the report");
    assert_eq!((r.version.as_str(), r.ok), ("0.1.1", false));

    std::fs::write(&path, r#"{"version":"0.1.1","ok":false,"message":"Zoë — fini"}"#.as_bytes()).unwrap();
    assert_eq!(read_result(&path).unwrap().message, "Zoë — fini", "UTF-8 round-trips");

    // An ANSI byte (0xE9) in the message: lossy, but still parsed.
    let mut ansi = br#"{"version":"0.1.1","ok":false,"message":"Caf"#.to_vec();
    ansi.push(0xE9);
    ansi.extend_from_slice(br#""}"#);
    std::fs::write(&path, &ansi).unwrap();
    let r = read_result(&path).expect("a stray byte does not hide the report");
    assert!(r.message.starts_with("Caf") && !r.ok);
}

// ---- which token starts the installer (#28) ----

/// Setup must be started with the tray's own non-elevated token and raise its own permission
/// prompt; started elevated, its `ExecAsOriginalUser` relaunch gave an elevated tray that refuses
/// to run. Fails on the old code: `shell_execute_runas` passed the elevating verb.
#[test]
fn the_installer_is_started_without_an_elevating_verb() {
    let request = launch::installer_request(launch::INSTALLER_ARGS);
    assert_eq!(request.verb, None);
    assert_eq!(request.args, launch::INSTALLER_ARGS);
    let source = include_str!("launch.rs").to_lowercase();
    assert!(!source.contains("runas"), "launch.rs must not name an elevating verb");
}

#[test]
fn a_setup_that_ends_cancelled_with_no_result_is_declined_not_failed() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    h.check(true);
    assert_eq!(h.install().phase, UpdatePhase::Installing);
    assert!(h.stored().pending.is_some());
    h.ctl.settle_after_installer(Some(launch::SETUP_CANCELLED_CODE));
    assert_eq!(h.ctl.state().phase, UpdatePhase::Declined);
    assert_eq!(h.stored().pending, None);
}

#[test]
fn a_setup_that_ends_any_other_way_is_settled_from_its_result() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    h.check(true);
    h.install();
    h.ctl.settle_after_installer(Some(4));
    assert!(matches!(h.ctl.state().phase, UpdatePhase::InstallFailed { .. }), "{:?}", h.ctl.state().phase);
}

// ---- a stale result file never decides this run (#28) ----

/// The time a report written `age` after the install it belongs to carries.
///
/// The time is put on the file, so a test's verdict does not depend on the clock of the machine:
/// a clock that steps back, or a file system with a coarse clock, must not make a fresh report
/// look older than the install it belongs to (#242). Without an install to belong to, the report
/// is dated now.
fn written_at(h: &Harness, age: Duration) -> SystemTime {
    match h.stored().pending_since_ms {
        // A second after the start of the install this report belongs to.
        Some(ms) => UNIX_EPOCH + Duration::from_millis(ms) + Duration::from_secs(1) - age,
        None => SystemTime::now() - age,
    }
}

/// Plants a report file with the time it would have been written: `age` after the install it
/// belongs to. Zero means "written by this install", an hour means "left by an earlier one".
fn plant_result(h: &Harness, version: &str, ok: bool, age: Duration) {
    let path = h.dir.path().join("update-result.json");
    std::fs::write(&path, format!(r#"{{"version":"{version}","ok":{ok},"code":0,"message":""}}"#)).unwrap();
    let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_modified(written_at(h, age)).unwrap();
}

// ---- following a service-driven install (#43) ----

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
}

/// A service accepted the install: `pending` is saved, the phase is Installing, nothing launched.
/// Returns the harness and a controller on the same files whose clock is `clock`.
fn service_install_started(clock: Arc<AtomicU64>) -> (Harness, Arc<Controller>) {
    let (asker, _asked) = fake_service(ServiceAnswer::Started);
    let h = harness_with_service("0.1.0", "test.key.pub", Launch::Fails, Some(asker));
    good_release(&h);
    h.check(true);
    assert_eq!(h.install().phase, UpdatePhase::Installing);
    clock.store(h.stored().pending_since_ms.unwrap(), Ordering::SeqCst);
    let c = clock.clone();
    let ctl = Arc::new(
        Controller::new(h.ctl.settings.clone(), v("0.1.0"), Arc::new(|_: &Path| Ok(None)), Box::new(|_| {}))
            .with_clock(Box::new(move || c.load(Ordering::SeqCst))),
    );
    (h, ctl)
}

/// Plants the report the installer would write, with the time it would have been written: after
/// the start of the install it belongs to.
///
/// The time is put on the file, so the test does not read its verdict off the clock of the
/// machine: a clock that steps back, or a file system with a coarse clock, could otherwise make
/// the report look older than the install it belongs to, and the tray would ignore it (#242).
fn plant_report(h: &Harness, version: &str, ok: bool, message: &str) {
    let path = h.dir.path().join("update-result.json");
    std::fs::write(
        &path,
        format!(r#"{{"version":"{version}","ok":{ok},"code":0,"message":"{message}"}}"#),
    )
    .unwrap();
    let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.set_modified(written_at(h, Duration::ZERO)).unwrap();
}

/// The time a report carries is the install's, not the clock of the machine.
///
/// The tray reads a report only when it was written at or after the start of the install it
/// belongs to (`read_fresh_result`). A report dated by the machine's clock can be older than the
/// install it belongs to when the clock steps back, or when the file system's clock is coarse; the
/// tray then ignores a report that is really this install's, and the test's verdict depends on the
/// machine (#242).
#[test]
fn a_report_carries_the_time_of_the_install_it_belongs_to() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    h.check(true);
    h.install();
    let since = h.stored().pending_since_ms.expect("the start is stored with the pending record");
    let fresh = written_at(&h, Duration::ZERO);
    let fresh_ms = fresh.duration_since(UNIX_EPOCH).unwrap().as_millis() as u64;
    assert_eq!(fresh_ms, since + 1000, "a fresh report is dated after the install's start");
    let stale = written_at(&h, Duration::from_secs(3600));
    let stale_ms = stale.duration_since(UNIX_EPOCH).unwrap().as_millis() as u64;
    assert!(stale_ms < since, "an hour earlier is before the install, so the tray ignores it");
}

#[test]
fn a_tray_waiting_on_the_service_sees_a_failed_report_and_shows_its_message() {
    let clock = Arc::new(AtomicU64::new(0));
    let (h, ctl) = service_install_started(clock.clone());
    ctl.reconcile_pending();
    assert!(ctl.is_following(), "pending, no report, young: waiting");
    assert!(ctl.follow_service_install(), "no report yet: look again");
    clock.fetch_add(60_000, Ordering::SeqCst);
    assert!(ctl.follow_service_install(), "a minute on: still looking");
    plant_report(&h, "0.1.1", false, "OpenRGB could not be downloaded");
    assert!(!ctl.follow_service_install(), "a report arrived: stop looking");
    assert_eq!(
        ctl.state().phase,
        UpdatePhase::InstallFailed { message: "OpenRGB could not be downloaded".into() }
    );
    assert_eq!(state::load(&h.dir.path().join("update.json")).pending, None);
    assert!(h.seen.calls.lock().unwrap().is_empty(), "nothing launched");
}

#[test]
fn an_ok_report_while_the_tray_lives_waits_for_the_restart() {
    let clock = Arc::new(AtomicU64::new(0));
    let (h, ctl) = service_install_started(clock);
    plant_report(&h, "0.1.1", true, "");
    assert!(!ctl.follow_service_install(), "setup is done: stop looking");
    assert_eq!(ctl.state().phase, UpdatePhase::Installing);
    assert!(state::load(&h.dir.path().join("update.json")).pending.is_some(), "pending stays for the new tray");
}

#[test]
fn a_report_older_than_the_start_or_for_another_version_is_not_this_installs() {
    let clock = Arc::new(AtomicU64::new(0));
    let (h, ctl) = service_install_started(clock);
    plant_result(&h, "0.1.1", false, Duration::from_secs(3600));
    assert!(ctl.follow_service_install(), "a stale failure is ignored");
    plant_report(&h, "0.0.9", false, "old");
    assert!(ctl.follow_service_install(), "another version's report is ignored");
    assert!(state::load(&h.dir.path().join("update.json")).pending.is_some());
}

#[test]
fn past_the_bound_with_no_report_the_tray_says_it_cannot_follow_and_keeps_pending() {
    let clock = Arc::new(AtomicU64::new(0));
    let (h, ctl) = service_install_started(clock.clone());
    clock.fetch_add(SERVICE_FOLLOW_BOUND.as_millis() as u64 + 1, Ordering::SeqCst);
    assert!(!ctl.follow_service_install());
    match ctl.state().phase {
        UpdatePhase::InstallFailed { message } => assert!(message.contains("cannot follow"), "{message}"),
        other => panic!("expected InstallFailed, got {other:?}"),
    }
    assert!(state::load(&h.dir.path().join("update.json")).pending.is_some(), "the install may still finish");
}

#[test]
fn a_tray_started_beside_a_running_service_install_keeps_pending() {
    let clock = Arc::new(AtomicU64::new(0));
    let (h, ctl) = service_install_started(clock.clone());
    clock.fetch_add(5 * 60_000, Ordering::SeqCst);
    ctl.reconcile_pending();
    assert_eq!(ctl.state().phase, UpdatePhase::Installing, "not 'ended without finishing'");
    assert!(state::load(&h.dir.path().join("update.json")).pending.is_some());
    // The same start after the bound has passed does settle it.
    clock.fetch_add(SERVICE_FOLLOW_BOUND.as_millis() as u64, Ordering::SeqCst);
    ctl.reconcile_pending();
    assert_eq!(ctl.state().phase, UpdatePhase::InstallFailed { message: "The installer ended without finishing.".into() });
    assert_eq!(state::load(&h.dir.path().join("update.json")).pending, None);
}

/// Inno deletes update-result.json only in PrepareToInstall, which never runs when Setup's own
/// permission prompt is declined. Fails on the code that trusted any file present: an ok:true
/// result from the last update read as "The installer ended without finishing".
#[test]
fn a_decline_is_declined_even_with_a_stale_ok_result_from_the_last_update() {
    // (version in the file, whether it is the pending version, how old the file is)
    for (older_version, age) in [(true, Duration::ZERO), (false, Duration::from_secs(3600))] {
        let h = harness("0.1.0", "test.key.pub", Launch::Starts);
        good_release(&h);
        h.check(true);
        h.install();
        let pending = h.stored().pending.unwrap().version;
        let version = if older_version { "0.0.9".to_string() } else { pending };
        plant_result(&h, &version, true, age);
        h.ctl.settle_after_installer(Some(launch::SETUP_CANCELLED_CODE));
        assert_eq!(h.ctl.state().phase, UpdatePhase::Declined, "stale {version} age {age:?}");
        assert_eq!(h.stored().pending, None);
    }
}

#[test]
fn a_fresh_result_for_this_version_is_read_not_called_a_decline() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    h.check(true);
    h.install();
    let pending = h.stored().pending.unwrap().version;
    plant_result(&h, &pending, true, Duration::ZERO);
    h.ctl.settle_after_installer(Some(launch::SETUP_CANCELLED_CODE));
    match h.ctl.state().phase {
        UpdatePhase::InstallFailed { message } => assert!(message.contains("still running"), "{message}"),
        other => panic!("the fresh result was not used: {other:?}"),
    }
}

/// The tray restarts while the pending record is still there (it died during the prompt, or the
/// install is still running): a result left by an earlier run must not be read as this one's.
#[test]
fn after_a_restart_a_result_older_than_the_start_is_ignored() {
    for (age, want) in [
        (Duration::from_secs(3600), "The installer ended without finishing."),
        (Duration::ZERO, "Installed, but the old canvas-rgb is still running. Quit it and start it again."),
    ] {
        let h = harness("0.1.0", "test.key.pub", Launch::Starts);
        good_release(&h);
        h.check(true);
        h.install();
        let pending = h.stored().pending.unwrap().version;
        assert!(h.stored().pending_since_ms.is_some(), "the start is stored with the pending record");
        // A previous run's ok:true report for this version (age an hour), or one written just now.
        if age == Duration::ZERO {
            plant_result(&h, &pending, true, Duration::ZERO);
        } else {
            plant_result(&h, &pending, true, age);
        }
        // Long after the start, so the tray is not still waiting for a service-driven install.
        let later = now_ms() + 31 * 60 * 1000;
        let ctl = Arc::new(
            Controller::new(h.ctl.settings.clone(), v("0.1.0"), Arc::new(|_: &Path| Ok(None)), Box::new(|_| {}))
                .with_clock(Box::new(move || later)),
        );
        ctl.reconcile_pending();
        assert_eq!(ctl.state().phase, UpdatePhase::InstallFailed { message: want.into() }, "age {age:?}");
    }
}

// ---- the experimental update channel (#203) ----

/// The dev build the tests offer: `payload.dev.sig` signs `payload.bin` for this version.
const DEV: &str = "0.1.2-dev.3";
/// The installer name a dev build is written under: only the three numbers are used.
const DEV_INSTALLER: &str = "canvas-rgb-setup-0.1.2.exe";

#[test]
fn the_experimental_feed_is_the_one_the_spine_names() {
    assert_eq!(rules::EXPERIMENTAL_ENDPOINT, canvas_proto::consts::EXPERIMENTAL_FEED_URL);
    assert_ne!(rules::EXPERIMENTAL_ENDPOINT, rules::ENDPOINT, "two feeds, not one");
}

#[test]
fn the_version_rules_order_a_dev_build_against_the_release_it_follows() {
    let cur = v("0.8.3");
    assert!(rules::is_update_experimental(&cur, &v("0.8.4-dev.12")), "a dev build is newer than the release before it");
    assert!(rules::is_newer(&v("0.8.4"), &v("0.8.4-dev.12")), "the release is newer than its own dev build");
    assert!(!rules::is_update(&cur, &v("0.8.4-dev.12")), "the stable rule still refuses a pre-release");
    assert!(rules::is_update(&v("0.8.4-dev.12"), &v("0.8.4")), "the stable release is newer than the dev build running");
    assert!(!rules::is_update(&v("0.8.4"), &v("0.8.4-dev.12")), "a dev build of the running release is not newer");
    assert!(!rules::is_update_experimental(&v("0.8.4"), &v("0.8.4-dev.12")), "not strictly newer either");
}

#[test]
fn the_stable_channel_never_reads_the_experimental_feed() {
    let h = harness_on("0.1.0", "test.key.pub", Launch::Starts, UpdateChannel::Stable);
    good_release(&h);
    h.server.experimental_release(DEV, &fixture_text("payload.dev.sig"), fixture("payload.bin"));
    let s = h.check(true);
    assert_eq!(s.phase, UpdatePhase::Available);
    assert_eq!(s.available.unwrap().version, "0.1.1", "the stable feed's release");
    assert_eq!(h.server.hits("/experimental.json"), 0, "the experimental feed was never read");
}

#[test]
fn no_channel_offers_a_pre_release_from_the_stable_feed() {
    for channel in [UpdateChannel::Stable, UpdateChannel::Experimental] {
        let h = harness_on("0.1.0", "test.key.pub", Launch::Starts, channel);
        h.server.release("0.2.0-beta.1", &fixture_text("payload.dev.sig"), fixture("payload.bin"));
        let s = h.check(true);
        assert_eq!(s.phase, UpdatePhase::UpToDate, "{channel:?}: the stable feed never offers a pre-release");
        assert!(s.available.is_none(), "{channel:?}");
    }
}

#[test]
fn the_experimental_channel_offers_a_newer_dev_build() {
    let h = harness_on("0.1.1", "test.key.pub", Launch::Starts, UpdateChannel::Experimental);
    // The stable feed is read too, and has nothing newer than the running build.
    h.server.release("0.1.1", &fixture_text("payload.bin.sig"), fixture("payload.bin"));
    h.server.experimental_release(DEV, &fixture_text("payload.dev.sig"), fixture("payload.bin"));
    let s = h.check(true);
    assert_eq!(s.phase, UpdatePhase::Available);
    assert_eq!(s.available.unwrap().version, DEV);
    assert_eq!(h.server.hits("/experimental.json"), 1, "the experimental feed was read");
    assert_eq!(h.server.hits("/latest.json"), 1, "the stable feed was read too");
}

#[test]
fn the_experimental_channel_prefers_a_stable_release_newer_than_the_dev_build() {
    let h = harness_on("0.1.1", "test.key.pub", Launch::Starts, UpdateChannel::Experimental);
    h.server.release("0.1.2", &fixture_text("payload.dev.sig"), fixture("payload.bin"));
    h.server.experimental_release(DEV, &fixture_text("payload.dev.sig"), fixture("payload.bin"));
    let s = h.check(true);
    assert_eq!(s.phase, UpdatePhase::Available);
    assert_eq!(s.available.unwrap().version, "0.1.2", "0.1.2 is newer than 0.1.2-dev.3");
}

#[test]
fn the_experimental_channel_refuses_a_dev_build_that_is_not_newer() {
    for announced in [DEV, "0.1.2-dev.2", "0.1.1-dev.9", "0.1.1"] {
        let h = harness_on(DEV, "test.key.pub", Launch::Starts, UpdateChannel::Experimental);
        // The stable feed answers with nothing newer, so the check's answer is the experimental
        // feed's alone (a stable 404 would be a failed check, A-163).
        h.server.release("0.1.1", &fixture_text("payload.bin.sig"), fixture("payload.bin"));
        h.server.experimental_release(announced, &fixture_text("payload.dev.sig"), fixture("payload.bin"));
        let s = h.check(true);
        assert_eq!(s.phase, UpdatePhase::UpToDate, "{announced} is not newer than {DEV}");
        assert!(s.available.is_none(), "{announced}");
    }
}

#[test]
fn the_experimental_channel_refuses_a_signature_made_for_another_version() {
    let h = harness_on("0.1.1", "test.key.pub", Launch::Starts, UpdateChannel::Experimental);
    // The manifest announces the dev build, but the signature was made for 0.1.1.
    h.server.experimental_release(DEV, &fixture_text("payload.bin.sig"), fixture("payload.bin"));
    assert_eq!(h.check(true).phase, UpdatePhase::Available, "the offer is made on the version alone");
    let s = h.install();
    assert_eq!(s.phase, UpdatePhase::VerifyFailed, "the signature is checked after the download");
    assert!(!h.installer_named(DEV_INSTALLER).exists(), "the download was deleted");
    assert!(h.seen.calls.lock().unwrap().is_empty(), "nothing was started");
    assert_eq!(h.stored().pending, None);
}

#[test]
fn the_experimental_channel_refuses_a_tampered_download() {
    let h = harness_on("0.1.1", "test.key.pub", Launch::Starts, UpdateChannel::Experimental);
    let mut bytes = fixture("payload.bin");
    bytes[3] ^= 0x01;
    h.server.experimental_release(DEV, &fixture_text("payload.dev.sig"), bytes);
    h.check(true);
    assert_eq!(h.install().phase, UpdatePhase::VerifyFailed);
    assert!(!h.installer_named(DEV_INSTALLER).exists());
    assert!(h.seen.calls.lock().unwrap().is_empty(), "nothing was started");
}

#[test]
fn the_experimental_channel_refuses_a_download_on_a_foreign_host() {
    let h = harness_on("0.1.1", "test.key.pub", Launch::Starts, UpdateChannel::Experimental);
    let manifest = serde_json::json!({
        "version": DEV, "notes": "", "pub_date": "2026-10-29T12:00:00Z",
        "platforms": { rules::TARGET: { "signature": fixture_text("payload.dev.sig"), "url": "http://evil.example/setup.exe" } },
    });
    h.server.set("/experimental.json", Resp::ok(manifest.to_string()));
    let s = h.check(true);
    assert_eq!(s.phase, UpdatePhase::CheckFailed { reason: CheckFailReason::Other });
    assert!(s.available.is_none());
}

#[test]
fn the_experimental_channel_refuses_a_redirect_to_another_host() {
    let h = harness_on("0.1.1", "test.key.pub", Launch::Starts, UpdateChannel::Experimental);
    h.server.experimental_release(DEV, &fixture_text("payload.dev.sig"), fixture("payload.bin"));
    h.server.set("/experimental-setup.exe", Resp::status(302).header("Location", "http://evil.example/setup.exe"));
    assert_eq!(h.check(true).phase, UpdatePhase::Available);
    let s = h.install();
    assert!(matches!(s.phase, UpdatePhase::InstallFailed { .. }), "{:?}", s.phase);
    assert!(h.seen.calls.lock().unwrap().is_empty(), "nothing was started");
    assert!(!h.installer_named(DEV_INSTALLER).exists());
}

#[test]
fn a_dev_build_from_the_experimental_feed_installs_through_the_service() {
    // The whole path, the same one the stable feed uses: download, signature check, the service
    // ask, and no second setup beside it.
    let (asker, asked) = fake_service(ServiceAnswer::Started);
    let h = harness_full("0.1.1", "test.key.pub", Launch::Fails, Some(asker), UpdateChannel::Experimental);
    h.server.experimental_release(DEV, &fixture_text("payload.dev.sig"), fixture("payload.bin"));
    h.check(true);
    let s = h.install();
    assert_eq!(s.phase, UpdatePhase::Installing);
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 1, "the service was asked once");
    assert_eq!(asked[0].signature, fixture_text("payload.dev.sig"), "the release's own signature text");
    assert!(asked[0].file_held, "the file stays held while the service reads it");
    assert_eq!(asked[0].pending_in_state_file.as_deref(), Some(DEV), "pending is saved before the ask");
    assert!(h.seen.calls.lock().unwrap().is_empty(), "the tray did not start the installer itself");
    assert_eq!(
        std::fs::read(h.installer_named(DEV_INSTALLER)).unwrap(),
        fixture("payload.bin"),
        "the dev build was written out and held"
    );
}

#[test]
fn turning_the_experimental_channel_off_offers_nothing_older() {
    let h = harness_on(DEV, "test.key.pub", Launch::Starts, UpdateChannel::Experimental);
    // The stable feed has an older release; the experimental feed a newer dev build.
    h.server.release("0.1.1", &fixture_text("payload.bin.sig"), fixture("payload.bin"));
    h.server.experimental_release("0.1.3-dev.1", &fixture_text("payload.dev.sig"), fixture("payload.bin"));
    assert_eq!(
        h.check(true).available.map(|a| a.version).as_deref(),
        Some("0.1.3-dev.1"),
        "the dev build is on offer"
    );
    // The person turns the experimental channel off.
    h.ctl.set_channel(UpdateChannel::Stable);
    let s = h.check(true);
    assert_eq!(s.phase, UpdatePhase::UpToDate, "the older stable release is not offered: no downgrade");
    assert!(s.available.is_none());
    assert_eq!(h.server.hits("/experimental.json"), 1, "the experimental feed is not read again");
}

/// Every pairing of the two feeds' answers decides the check (A-163): any offer wins; with no
/// offer, any failure is the check's failure (the stable feed's reason first); only two feeds
/// that answered with nothing newer are "up to date". A 404 from the experimental feed is an
/// empty feed (no experimental release exists yet); a 404 from the stable feed is a failure
/// (its release may still be attaching).
#[test]
fn every_pair_of_feed_answers_decides_the_check() {
    #[derive(Clone, Copy, Debug)]
    enum Side {
        Offer,
        Nothing,
        NotFound,
        ServerError,
    }
    use Side::*;

    #[derive(Debug)]
    enum Expected {
        Available(&'static str),
        UpToDate,
        Failed,
    }
    use Expected as E;

    fn serve(h: &Harness, stable: Side, experimental: Side) {
        match stable {
            Offer => h.server.release("0.1.2", &fixture_text("payload.bin.sig"), fixture("payload.bin")),
            Nothing => h.server.release("0.1.1", &fixture_text("payload.bin.sig"), fixture("payload.bin")),
            NotFound => h.server.set("/latest.json", Resp::status(404)),
            ServerError => h.server.set("/latest.json", Resp::status(500)),
        }
        match experimental {
            Offer => h.server.experimental_release(DEV, &fixture_text("payload.dev.sig"), fixture("payload.bin")),
            Nothing => h.server.experimental_release("0.1.1", &fixture_text("payload.bin.sig"), fixture("payload.bin")),
            NotFound => h.server.set("/experimental.json", Resp::status(404)),
            ServerError => h.server.set("/experimental.json", Resp::status(500)),
        }
    }

    let rows: [(Side, Side, E); 16] = [
        (Offer, Offer, E::Available("0.1.2")),
        (Offer, Nothing, E::Available("0.1.2")),
        (Offer, NotFound, E::Available("0.1.2")),
        (Offer, ServerError, E::Available("0.1.2")),
        (Nothing, Offer, E::Available(DEV)),
        (Nothing, Nothing, E::UpToDate),
        (Nothing, NotFound, E::UpToDate),
        (Nothing, ServerError, E::Failed),
        (NotFound, Offer, E::Available(DEV)),
        (NotFound, Nothing, E::Failed),
        (NotFound, NotFound, E::Failed),
        (NotFound, ServerError, E::Failed),
        (ServerError, Offer, E::Available(DEV)),
        (ServerError, Nothing, E::Failed),
        (ServerError, NotFound, E::Failed),
        (ServerError, ServerError, E::Failed),
    ];
    for (stable, experimental, expected) in rows {
        let h = harness_on("0.1.1", "test.key.pub", Launch::Starts, UpdateChannel::Experimental);
        serve(&h, stable, experimental);
        let s = h.check(true);
        match expected {
            E::Available(version) => {
                assert_eq!(s.phase, UpdatePhase::Available, "stable {stable:?}, experimental {experimental:?}");
                assert_eq!(s.available.as_ref().map(|a| a.version.as_str()), Some(version), "stable {stable:?}, experimental {experimental:?}");
            }
            E::UpToDate => {
                assert_eq!(s.phase, UpdatePhase::UpToDate, "stable {stable:?}, experimental {experimental:?}");
                assert!(s.available.is_none(), "stable {stable:?}, experimental {experimental:?}");
            }
            E::Failed => {
                assert!(matches!(s.phase, UpdatePhase::CheckFailed { .. }), "stable {stable:?}, experimental {experimental:?}: {s:?}");
                assert!(s.available.is_none(), "stable {stable:?}, experimental {experimental:?}");
                assert_eq!(h.stored().last_check, None, "a failed check is not a check: stable {stable:?}, experimental {experimental:?}");
                assert!(matches!(h.stored().last_result, Some(LastResult::Failed { .. })), "stable {stable:?}, experimental {experimental:?}");
            }
        }
    }

    // Both feeds failing: the stable feed's reason is the check's reason.
    let limited = Resp::status(403).header("x-ratelimit-remaining", "0");
    let h = harness_on("0.1.1", "test.key.pub", Launch::Starts, UpdateChannel::Experimental);
    h.server.set("/latest.json", limited.clone());
    h.server.set("/experimental.json", Resp::status(500));
    assert_eq!(h.check(true).phase, UpdatePhase::CheckFailed { reason: CheckFailReason::RateLimited }, "the stable feed's reason wins");
    let h = harness_on("0.1.1", "test.key.pub", Launch::Starts, UpdateChannel::Experimental);
    h.server.set("/latest.json", Resp::status(500));
    h.server.set("/experimental.json", limited);
    assert_eq!(h.check(true).phase, UpdatePhase::CheckFailed { reason: CheckFailReason::Other }, "the stable feed's reason wins again");
}

/// After a restart, an offer the last check found is found again at once (A-004), without
/// waiting for the daily automatic check. People who are up to date are not checked again,
/// and a feed that is down is not hammered: one failed look at the start, and no second one
/// in the same run.
#[test]
fn a_restart_rediscovers_the_offer_once_and_people_up_to_date_are_left_alone() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    assert_eq!(h.check(true).phase, UpdatePhase::Available);
    assert!(!h.ctl.auto_due(OffsetDateTime::now_utc()), "in the run that found it, no second check");

    // The restart: a fresh controller over the same state file.
    let ctl = Controller::new(h.ctl.settings.clone(), v("0.1.0"), Arc::new(|_: &Path| Ok(None)), Box::new(|_| {}));
    assert!(ctl.auto_due(OffsetDateTime::now_utc()), "the offer is due to be found again at once");
    let s = tauri::async_runtime::block_on(ctl.check(&h.handle, false));
    assert_eq!(s.phase, UpdatePhase::Available);
    assert!(!ctl.auto_due(OffsetDateTime::now_utc()), "and not again in this run");

    // Up to date at the last check: the daily schedule alone decides.
    let h = harness("0.1.1", "test.key.pub", Launch::Starts);
    good_release(&h);
    assert_eq!(h.check(true).phase, UpdatePhase::UpToDate);
    let ctl = Controller::new(h.ctl.settings.clone(), v("0.1.1"), Arc::new(|_: &Path| Ok(None)), Box::new(|_| {}));
    assert!(!ctl.auto_due(OffsetDateTime::now_utc()), "up to date: no check at every start");

    // The remembered offer is no longer newer than the running version: nothing is due.
    let h = harness("0.1.1", "test.key.pub", Launch::Starts);
    state::save(
        &h.dir.path().join("update.json"),
        &state::Loaded::new(Stored {
            last_check: Some(state::rfc3339(OffsetDateTime::now_utc())),
            last_result: Some(LastResult::Available { version: "0.1.1".into() }),
            ..Stored::default()
        }),
    )
    .unwrap();
    let ctl = Controller::new(h.ctl.settings.clone(), v("0.1.1"), Arc::new(|_: &Path| Ok(None)), Box::new(|_| {}));
    assert!(!ctl.auto_due(OffsetDateTime::now_utc()), "0.1.1 is not newer than the running 0.1.1");

    // The feed is down at the restart: one failed look; the day's check stays where it was.
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    h.check(true);
    h.server.set("/latest.json", Resp::status(500));
    let ctl = Controller::new(h.ctl.settings.clone(), v("0.1.0"), Arc::new(|_: &Path| Ok(None)), Box::new(|_| {}));
    assert!(ctl.auto_due(OffsetDateTime::now_utc()));
    let s = tauri::async_runtime::block_on(ctl.check(&h.handle, false));
    assert!(matches!(s.phase, UpdatePhase::CheckFailed { .. }));
    assert!(!ctl.auto_due(OffsetDateTime::now_utc()), "no hammering a down feed");
    assert!(!ctl.auto_due(OffsetDateTime::now_utc() + time::Duration::hours(23)), "not within the day either");
    assert!(ctl.auto_due(OffsetDateTime::now_utc() + time::Duration::hours(25)), "the day's check still comes");
    assert_eq!(h.stored().last_result, Some(LastResult::Available { version: "0.1.1".into() }), "the offer is not forgotten");
    let next = Controller::new(h.ctl.settings.clone(), v("0.1.0"), Arc::new(|_: &Path| Ok(None)), Box::new(|_| {}));
    assert!(next.auto_due(OffsetDateTime::now_utc()), "the next start looks again");
    assert_eq!(h.server.hits("/latest.json"), 3, "the found offer, the one failed restart check and its single probe");
}

/// The restart's look for a remembered offer never takes away what the start has to say: a
/// failed install keeps its message.
#[test]
fn a_restart_that_settled_a_failed_install_keeps_its_message() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    good_release(&h);
    assert_eq!(h.check(true).phase, UpdatePhase::Available);
    let mut stored = h.stored();
    stored.pending = Some(info("0.1.1"));
    stored.pending_since_ms = Some(now_ms() - 60_000);
    state::save(&h.dir.path().join("update.json"), &state::Loaded::new(stored)).unwrap();
    std::fs::write(h.dir.path().join("update-result.json"), r#"{"version":"0.1.1","ok":false,"message":"no disk space"}"#).unwrap();
    let ctl = after_update_controller(&h, "0.1.0");
    ctl.settle_unrecorded_update();
    ctl.reconcile_after_update();
    assert_eq!(ctl.state().phase, UpdatePhase::InstallFailed { message: "no disk space".into() });
    assert!(!ctl.auto_due(OffsetDateTime::now_utc()), "no check replaces the message right away");
    assert!(ctl.auto_due(OffsetDateTime::now_utc() + time::Duration::hours(25)), "the daily check still comes");
}

/// Later holds across a restart; a version the person has not seen ends it.
#[test]
fn later_holds_across_a_restart_until_a_newer_version_is_found() {
    for (remembered, snoozed) in [("0.1.1", true), ("0.1.0-dev.9", false)] {
        let h = harness_on("0.1.0-dev.1", "test.key.pub", Launch::Starts, UpdateChannel::Experimental);
        good_release(&h);
        assert_eq!(h.check(true).phase, UpdatePhase::Available);
        h.ctl.later();
        let mut stored = h.stored();
        stored.last_result = Some(LastResult::Available { version: remembered.into() });
        state::save(&h.dir.path().join("update.json"), &state::Loaded::new(stored)).unwrap();
        let ctl = Controller::new(h.ctl.settings.clone(), v("0.1.0-dev.1"), Arc::new(|_: &Path| Ok(None)), Box::new(|_| {}));
        assert!(ctl.auto_due(OffsetDateTime::now_utc()));
        let s = tauri::async_runtime::block_on(ctl.check(&h.handle, false));
        assert_eq!(s.phase, UpdatePhase::Available);
        assert_eq!(h.stored().snoozed_at.is_some(), snoozed, "remembered {remembered}");
    }
}

/// The remembered offer is read on the channel chosen now (A-004 with A-164): a dev build on
/// offer does not make the check due on the stable channel, and does on the experimental one.
#[test]
fn the_offer_remembered_across_a_restart_is_read_on_the_current_channel() {
    for (channel, due) in [(UpdateChannel::Stable, false), (UpdateChannel::Experimental, true)] {
        let h = harness_on("0.1.0", "test.key.pub", Launch::Starts, channel);
        state::save(
            &h.dir.path().join("update.json"),
            &state::Loaded::new(Stored {
                last_check: Some(state::rfc3339(OffsetDateTime::now_utc())),
                last_result: Some(LastResult::Available { version: "0.1.3-dev.1".into() }),
                ..Stored::default()
            }),
        )
        .unwrap();
        let ctl = Controller::new(h.ctl.settings.clone(), v("0.1.0"), Arc::new(|_: &Path| Ok(None)), Box::new(|_| {}));
        assert_eq!(ctl.auto_due(OffsetDateTime::now_utc()), due, "channel {channel:?}");
    }
}

/// The slow stable manifest and the dev release it must not stop the check from finding (A-164).
fn slow_stable_manifest(h: &Harness) {
    let manifest = serde_json::json!({
        "version": "0.1.1",
        "notes": "### Added\n\n- Something new.",
        "pub_date": "2026-10-29T12:00:00Z",
        "platforms": { rules::TARGET: { "signature": fixture_text("payload.bin.sig"), "url": h.server.url("/setup.exe") } },
    });
    h.server.set("/latest.json", Resp::ok(manifest.to_string()).chunked(16));
    h.server.set("/setup.exe", Resp::ok(fixture("payload.bin")));
}

/// Turning the channel to experimental while the stable feed is still being read: the check
/// ends on the new channel, so the dev build is found (A-164).
#[test]
fn turning_the_channel_on_during_a_check_ends_on_the_new_channel() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    slow_stable_manifest(&h);
    h.server.experimental_release("0.1.3-dev.1", &fixture_text("payload.dev.sig"), fixture("payload.bin"));
    let (ctl, handle) = (h.ctl.clone(), h.handle.clone());
    let join = std::thread::spawn(move || tauri::async_runtime::block_on(ctl.check(&handle, true)));
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while h.server.hits("/latest.json") == 0 {
        assert!(std::time::Instant::now() < deadline, "the check never read the stable feed");
        std::thread::sleep(Duration::from_millis(5));
    }
    h.ctl.set_channel(UpdateChannel::Experimental);
    let s = join.join().unwrap();
    assert_eq!(s.available.map(|a| a.version).as_deref(), Some("0.1.3-dev.1"), "the dev build on the new channel");
    assert!(h.server.hits("/experimental.json") >= 1, "the experimental feed was read");
}

/// Turning the channel back to stable while the feeds are read: no dev build is offered (A-164).
#[test]
fn turning_the_channel_off_during_a_check_never_offers_the_dev_build() {
    let h = harness_on("0.1.0", "test.key.pub", Launch::Starts, UpdateChannel::Experimental);
    slow_stable_manifest(&h);
    h.server.experimental_release("0.1.3-dev.1", &fixture_text("payload.dev.sig"), fixture("payload.bin"));
    let (ctl, handle) = (h.ctl.clone(), h.handle.clone());
    let join = std::thread::spawn(move || tauri::async_runtime::block_on(ctl.check(&handle, true)));
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while h.server.hits("/latest.json") == 0 {
        assert!(std::time::Instant::now() < deadline, "the check never read the stable feed");
        std::thread::sleep(Duration::from_millis(5));
    }
    h.ctl.set_channel(UpdateChannel::Stable);
    let s = join.join().unwrap();
    assert_ne!(s.available.map(|a| a.version).as_deref(), Some("0.1.3-dev.1"), "no dev build on the stable channel");
}

/// The dev installer, sent one byte at a time so a channel flip lands mid-download (A-164).
/// The stable feed answers with nothing newer for a 0.1.1 tray, so the follow-up check on the
/// stable channel reads as up to date.
fn slow_dev_download(h: &Harness) {
    h.server.release("0.1.1", &fixture_text("payload.bin.sig"), fixture("payload.bin"));
    // 0.1.2-dev.3 is the version payload.dev.sig was signed for, so the download verifies.
    h.server.experimental_release("0.1.2-dev.3", &fixture_text("payload.dev.sig"), fixture("payload.bin"));
    h.server.set("/experimental-setup.exe", Resp::ok(fixture("payload.bin")).chunked(1));
}

/// Turning the channel off during a download does what Cancel does and more: the download is
/// stopped, the dev offer is dropped, and the check the switch asks for then runs on the new
/// channel (A-164). The dev installer is never started.
#[test]
fn turning_the_channel_off_during_a_download_cancels_it_and_checks_the_new_channel() {
    let h = harness_on("0.1.1", "test.key.pub", Launch::Starts, UpdateChannel::Experimental);
    slow_dev_download(&h);
    h.ctl.spawn_check_and_install(&h.handle);
    wait_for_bytes(&h, 4);
    h.ctl.set_channel(UpdateChannel::Stable);
    let s = h.ctl.state();
    assert_eq!(s.phase, UpdatePhase::Idle, "the switch cancels the download");
    assert!(s.available.is_none(), "no dev offer left on the stable channel");
    // The switch's own follow-up check (the command spawns it; here it is run directly) reads
    // the stable feed only, and the experimental feed is not read again.
    let (stable_hits, experimental_hits) = (h.server.hits("/latest.json"), h.server.hits("/experimental.json"));
    let s = h.check(true);
    assert_eq!(s.phase, UpdatePhase::UpToDate, "the stable channel checked: nothing newer there");
    assert!(s.available.is_none());
    assert_eq!(h.server.hits("/latest.json"), stable_hits + 1, "the follow-up check read the stable feed");
    assert_eq!(h.server.hits("/experimental.json"), experimental_hits, "the experimental feed was not read again");
    assert!(h.seen.calls.lock().unwrap().is_empty(), "the dev installer never started: {:?}", h.seen.calls.lock().unwrap());
}

/// The race at the end of a download (A-164): the last byte has arrived but the download has
/// not moved on to Verifying yet, and the channel switch lands in that window. The switch
/// cancels the download, so the plugin's finished callback, arriving after it, changes
/// nothing and the download reads as stale.
#[test]
fn a_channel_switch_after_the_last_byte_still_stops_the_download_before_verifying() {
    let h = harness_on("0.1.1", "test.key.pub", Launch::Starts, UpdateChannel::Experimental);
    slow_dev_download(&h);
    assert_eq!(h.check(true).phase, UpdatePhase::Available);
    let update = h.ctl.begin_install().expect("the install begins");
    assert_eq!(update.version, "0.1.2-dev.3");
    let gen = h.ctl.lock().install_gen;
    h.ctl.set_channel(UpdateChannel::Stable);
    // The finished callback for that download, arriving after the switch.
    h.ctl.note_download_finished(gen);
    assert!(h.ctl.download_stale(gen), "the download is stale after the switch");
    let s = h.ctl.state();
    assert_eq!(s.phase, UpdatePhase::Idle, "never reaches Verifying");
    assert!(s.available.is_none(), "no dev offer left on the stable channel");
}

/// A running install is never disturbed by the channel switch (A-164): the installer that
/// started keeps running, and no check is squeezed in beside it.
#[test]
fn turning_the_channel_during_an_install_leaves_the_install_alone() {
    let h = harness_on("0.1.0", "test.key.pub", Launch::Starts, UpdateChannel::Experimental);
    h.server.experimental_release("0.1.2-dev.3", &fixture_text("payload.dev.sig"), fixture("payload.bin"));
    assert_eq!(h.check(true).phase, UpdatePhase::Available);
    assert_eq!(h.install().phase, UpdatePhase::Installing);
    h.ctl.set_channel(UpdateChannel::Stable);
    let s = h.ctl.state();
    assert_eq!(s.phase, UpdatePhase::Installing, "the running install is not disturbed");
    assert_eq!(h.seen.calls.lock().unwrap().len(), 1, "the installer started once");
    h.ctl.tick(&h.handle);
    assert_eq!(h.ctl.state().phase, UpdatePhase::Installing, "no check runs beside the install");
}

/// The dev offer on screen is withdrawn the moment the channel goes back to stable, before any
/// new check: an Install click after the switch can never install it (review of #221).
#[test]
fn turning_the_experimental_channel_off_withdraws_the_dev_offer_at_once() {
    let h = harness_on("0.1.0", "test.key.pub", Launch::Starts, UpdateChannel::Experimental);
    h.server.experimental_release("0.1.3-dev.1", &fixture_text("payload.dev.sig"), fixture("payload.bin"));
    let offered = h.check(true);
    assert_eq!(offered.phase, UpdatePhase::Available);
    assert_eq!(offered.available.map(|a| a.version).as_deref(), Some("0.1.3-dev.1"));
    h.ctl.set_channel(UpdateChannel::Stable);
    let s = h.ctl.state();
    assert!(s.available.is_none(), "no dev offer is left on the stable channel");
    assert_ne!(s.phase, UpdatePhase::Available);
}

#[test]
fn a_stable_release_newer_than_the_dev_build_running_is_offered() {
    let h = harness_on(DEV, "test.key.pub", Launch::Starts, UpdateChannel::Stable);
    h.server.release("0.1.2", &fixture_text("payload.dev.sig"), fixture("payload.bin"));
    let s = h.check(true);
    assert_eq!(s.phase, UpdatePhase::Available);
    assert_eq!(s.available.unwrap().version, "0.1.2", "0.1.2 is newer than 0.1.2-dev.3");
}

#[test]
fn a_missing_prefs_file_reads_as_the_stable_channel() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    assert!(!h.prefs_path().exists(), "no prefs file at all");
    assert_eq!(h.ctl.channel(), UpdateChannel::Stable);
    assert_eq!(h.ctl.prefs().editor, EditorChoice::React);
}

#[test]
fn a_damaged_prefs_file_reads_as_the_defaults_and_never_crashes() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    std::fs::write(h.prefs_path(), "{ not json").unwrap();
    let ctl = Controller::new(h.ctl.settings.clone(), v("0.1.0"), Arc::new(|_: &Path| Ok(None)), Box::new(|_| {}));
    assert_eq!(ctl.channel(), UpdateChannel::Stable, "the defaults");
    assert_eq!(ctl.prefs().editor, EditorChoice::React);
    assert!(h.prefs_path().exists(), "the damaged file is left in place");
    assert_eq!(std::fs::read_to_string(h.prefs_path().with_extension("json.corrupt")).unwrap(), "{ not json", "its bytes are kept beside it");
}

#[test]
fn setting_the_channel_keeps_it_for_the_next_start() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    let prefs = h.ctl.set_channel(UpdateChannel::Experimental);
    assert_eq!(prefs.channel, UpdateChannel::Experimental);
    assert_eq!(prefs.editor, EditorChoice::React, "the editor choice is kept");
    assert_eq!(h.ctl.channel(), UpdateChannel::Experimental);
    let text = std::fs::read_to_string(h.prefs_path()).unwrap();
    assert!(text.contains("experimental"), "{text}");
    assert!(!h.prefs_path().with_extension("json.tmp").exists(), "no temp file left behind");
    // The next start reads it.
    let ctl = Controller::new(h.ctl.settings.clone(), v("0.1.0"), Arc::new(|_: &Path| Ok(None)), Box::new(|_| {}));
    assert_eq!(ctl.channel(), UpdateChannel::Experimental);
    assert_eq!(ctl.prefs().editor, EditorChoice::React);
}

// ---- the manifest parse and the version rule, fuzzed (#669) ----
//
// `latest.json` is parsed by `restore_update`, the same parse a check runs, with the tray's own
// comparator (`rules.rs:31-42`); the address rule is `update/mod.rs:629`/`:825`, the signature
// check `:885`. No server is involved.

/// The updater the tray builds, on tauri's mock runtime: no window, no network, no installer.
fn manifest_updater(current: &Version) -> tauri_plugin_updater::Updater {
    let mut ctx = mock_context(noop_assets());
    ctx.package_info_mut().version = current.clone();
    ctx.config_mut().plugins.0.insert(
        "updater".to_string(),
        serde_json::json!({
            "pubkey": rules::PUBKEY,
            "endpoints": [],
            "dangerousInsecureTransportProtocol": false,
            "requireSignedVersion": true,
        }),
    );
    let app = mock_builder()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .build(ctx)
        .unwrap();
    app.updater_builder()
        .pubkey(rules::PUBKEY.to_string())
        .target(rules::TARGET)
        .version_comparator(|current: Version, release: tauri_plugin_updater::RemoteRelease| {
            rules::is_update(&current, &release.version)
        })
        .endpoints(vec![rules::ENDPOINT.parse().unwrap()])
        .unwrap()
        .build()
        .unwrap()
}

/// A valid `latest.json` body for `version`, as `tools/make-update-manifest.ps1` writes it.
fn manifest(version: &str, url: &str, signature: &str) -> serde_json::Value {
    serde_json::json!({
        "version": version,
        "notes": "notes",
        "pub_date": "2026-01-02T03:04:05Z",
        "platforms": { rules::TARGET: { "url": url, "signature": signature } }
    })
}

/// SplitMix64 for the version shapes; fixed seeds, so a failure replays.
struct FuzzRng(u64);

impl FuzzRng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }
}

/// One seeded version: small cores, and optionally a pre-release.
fn version_of(rng: &mut FuzzRng) -> Version {
    let mut text = format!("{}.{}.{}", rng.below(6), rng.below(6), rng.below(6));
    if rng.below(4) == 0 {
        text.push_str("-dev.");
        text.push_str(&rng.below(5).to_string());
    }
    text.parse().expect("the generated version is valid")
}

#[test]
fn the_version_rule_offers_only_a_strictly_newer_release() {
    let current = v("0.21.2");
    let updater = manifest_updater(&current);
    let allowed = "https://github.com/iAmChumby/canvas-rgb/releases/download/v0.0.1/setup.exe";
    let signature = "unused-signature".to_string();

    // Equal is never offered, and build metadata does not make it newer (`rules.rs:31-35`).
    for equal in [current.to_string(), format!("{}+build.7", current)] {
        let parsed = updater.restore_update(manifest(&equal, allowed, &signature)).unwrap();
        assert!(parsed.is_none(), "an equal version ({equal}) is never offered");
        assert!(!rules::is_update(&current, &equal.parse::<Version>().unwrap()));
    }
    // Lower: never offered.
    if (current.major, current.minor, current.patch) != (0, 0, 0) {
        let lower: Version = "0.0.0".parse().unwrap();
        let parsed = updater.restore_update(manifest("0.0.0", allowed, &signature)).unwrap();
        assert!(parsed.is_none(), "a lower version is never offered");
        assert!(!rules::is_update(&current, &lower));
    }
    // A pre-release on the stable feed is never offered; the experimental feed accepts it
    // (`rules.rs:37-42`), and 0.8.4 outranks 0.8.4-dev.12 there.
    let pre = format!("{}.{}.{}-dev.1", current.major, current.minor, current.patch + 1);
    assert!(!rules::is_update(&current, &pre.parse().unwrap()));
    assert!(updater.restore_update(manifest(&pre, allowed, &signature)).unwrap().is_none());
    assert!(rules::is_update_experimental(&current, &pre.parse().unwrap()));
    let base: Version = "0.8.3".parse().unwrap();
    assert!(rules::is_update_experimental(&base, &"0.8.4-dev.12".parse().unwrap()));
    assert!(!rules::is_update_experimental(&"0.8.4".parse().unwrap(), &"0.8.4-dev.12".parse().unwrap()));
    assert!(rules::is_update(&base, &"0.8.4".parse().unwrap()));

    // Newer: offered. `999999999999.0.0` parses (semver's major is a u64) and is newer.
    let parsed = updater
        .restore_update(manifest("999999999999.0.0", allowed, &signature))
        .unwrap()
        .expect("a newer version is offered");
    assert_eq!(parsed.version, "999999999999.0.0");
    assert!(rules::is_update(&current, &"999999999999.0.0".parse().unwrap()));

    // Mutated versions that are not semver: refused by the parse, never a crash.
    for bad in ["0.0.0-", "not-a-version", "0.1.0-\u{e9}", "1.2.3.4", "", " 1.2.3"] {
        let parsed = updater.restore_update(manifest(bad, allowed, &signature));
        assert!(parsed.is_err(), "version {bad:?} must be refused");
    }
    // Missing parts: the manifest must name a version and its platform's url and signature.
    for broken in [
        serde_json::json!({}),
        serde_json::json!({ "version": "9.9.9" }),
        serde_json::json!({ "version": "9.9.9", "platforms": {} }),
        serde_json::json!({ "platforms": { rules::TARGET: { "url": allowed, "signature": "x" } } }),
        serde_json::json!({ "version": "9.9.9", "url": allowed }),
    ] {
        assert!(updater.restore_update(broken.clone()).is_err(), "{broken} must be refused");
    }
    // Seeded version pairs: the stable rule is the experimental rule plus "no pre-release"; an
    // equal version is never offered; a lower core is never offered.
    let mut rng = FuzzRng(0x0669_9001);
    for _ in 0..2000 {
        let (a, b) = (version_of(&mut rng), version_of(&mut rng));
        let stable = rules::is_update(&a, &b);
        let experimental = rules::is_update_experimental(&a, &b);
        assert_eq!(stable, b.pre.is_empty() && experimental, "{a} -> {b}");
        if (a.major, a.minor, a.patch) == (b.major, b.minor, b.patch) && a.pre == b.pre {
            assert!(!stable && !experimental, "an equal version is never offered: {a} -> {b}");
        }
        if (b.major, b.minor, b.patch) < (a.major, a.minor, a.patch) {
            assert!(!experimental, "a lower core is never offered: {a} -> {b}");
        }
        if stable {
            assert!(rules::is_newer(&b, &a), "{a} -> {b} is newer");
        }
    }
}

#[test]
fn a_manifest_url_or_signature_the_rules_refuse_is_refused() {
    let current = v("0.21.2");
    let newer = format!("{}.{}.{}", current.major, current.minor, current.patch + 1);
    let updater = manifest_updater(&current);
    let policy = DownloadPolicy::production();

    // The address rule is the tray's own check (`update/mod.rs:629` and `:825`): every host
    // outside the release list, a non-https scheme, a port and a login are refused; the three
    // release hosts pass.
    for (url, allowed) in [
        ("https://evil.example/setup.exe", false),
        ("https://github.com.evil.example/setup.exe", false),
        ("https://github.com@evil.example/setup.exe", false),
        ("http://github.com/iAmChumby/canvas-rgb/setup.exe", false),
        ("https://github.com:8443/iAmChumby/canvas-rgb/setup.exe", false),
        ("https://raw.githubusercontent.com/iAmChumby/canvas-rgb/main/setup.exe", false),
        ("https://github.com/iAmChumby/canvas-rgb/releases/download/v0.0.2/setup.exe", true),
        ("https://objects.githubusercontent.com/x/setup.exe", true),
        ("https://release-assets.githubusercontent.com/x/setup.exe", true),
    ] {
        let parsed = updater
            .restore_update(manifest(&newer, url, &fixture_text("payload.bin.sig")))
            .unwrap()
            .expect("the manifest parses");
        assert_eq!(policy.check(&parsed.download_url).is_ok(), allowed, "{url}");
    }

    // An empty or garbled signature parses into an offer and is refused by `Update::verify`
    // (`update/mod.rs:885`) before anything is launched.
    for signature in ["", "   ", "not a minisign signature", "AAAA"] {
        let parsed = updater
            .restore_update(manifest(
                &newer,
                "https://github.com/iAmChumby/canvas-rgb/releases/download/v0.0.2/setup.exe",
                signature,
            ))
            .unwrap()
            .expect("the manifest parses");
        assert!(
            parsed.verify(b"the installer bytes").is_err(),
            "signature {signature:?} must be refused"
        );
    }

    // The installer file name is built from the three numbers only (`rules.rs:94-98`), so a
    // version string cannot reach the path.
    for version in ["999999999999.0.0", "1.2.3-dev.4+build.5", "0.0.0"] {
        let name = rules::installer_file_name(&version.parse().unwrap());
        assert!(name.starts_with("canvas-rgb-setup-") && name.ends_with(".exe"), "{name}");
        assert!(!name.contains(['/', '\\', ':']), "{name} carries no path");
        assert!(name.is_ascii(), "{name} is ASCII");
    }
}

/// An older install task that ends late never clears the handle of the task that replaced it,
/// so Cancel download can still stop the newer one (#752, T6).
#[test]
fn a_late_end_of_an_old_install_task_keeps_the_new_handle() {
    let h = harness("0.1.0", "test.key.pub", Launch::Starts);
    let old_seq = h.ctl.next_install_seq();
    let old = tauri::async_runtime::spawn(std::future::pending::<()>());
    h.ctl.keep_install_task(old_seq, old);
    let new_seq = h.ctl.next_install_seq();
    let new = tauri::async_runtime::spawn(std::future::pending::<()>());
    h.ctl.keep_install_task(new_seq, new);

    h.ctl.finish_install_task(old_seq);
    let kept = h.ctl.lock().install_task.as_ref().map(|(seq, _)| *seq);
    assert_eq!(kept, Some(new_seq), "the old task's end left the new handle in place");

    h.ctl.finish_install_task(new_seq);
    assert!(h.ctl.lock().install_task.is_none(), "the new task's own end clears it");
}

// ---- repairing a half-copied update (#950) ----

/// Setup copied the new tray and then failed: the tray already is that version, so the same one
/// has to be on offer again, or nothing can repair the folder.
#[test]
fn a_failed_report_offers_the_same_version_again_and_never_an_older_one() {
    let cases = [
        ("a failed setup", r#"{"version":"0.1.1","ok":false}"#, "0.1.1", UpdatePhase::Available),
        ("a finished setup", r#"{"version":"0.1.1","ok":true}"#, "0.1.1", UpdatePhase::UpToDate),
        ("a failed setup of another version", r#"{"version":"0.1.0","ok":false}"#, "0.1.1", UpdatePhase::UpToDate),
        ("an older release", r#"{"version":"0.1.1","ok":false}"#, "0.1.0", UpdatePhase::UpToDate),
    ];
    for (label, report, announced, phase) in cases {
        let h = harness("0.1.1", "test.key.pub", Launch::Starts);
        std::fs::write(h.dir.path().join("update-result.json"), report).unwrap();
        h.server.release(announced, &fixture_text("payload.bin.sig"), fixture("payload.bin"));
        assert_eq!(h.check(true).phase, phase, "{label}");
    }
}

/// The service refuses the version it already is, so the repair is the installer itself.
#[test]
fn a_repair_of_the_same_version_starts_the_installer_without_asking_the_service() {
    let (asker, asked) = fake_service(ServiceAnswer::Refused("the version is already installed".into()));
    let h = harness_with_service("0.1.1", "test.key.pub", Launch::Starts, Some(asker));
    std::fs::write(h.dir.path().join("update-result.json"), r#"{"version":"0.1.1","ok":false}"#).unwrap();
    good_release(&h);
    h.check(true);
    assert_eq!(h.install().phase, UpdatePhase::Installing);
    assert!(asked.lock().unwrap().is_empty());
    assert_eq!(h.seen.calls.lock().unwrap().len(), 1);
}

/// The repair of the running version was started and setup never ran it: the tray restarts (a
/// reboot at the permission prompt, say) with only the old failed report. Running that version
/// proves nothing here, so it is not "Updated" and the repair stays on offer.
#[test]
fn a_repair_that_never_ran_is_not_reported_as_updated() {
    let started = || {
        let h = harness("0.1.1", "test.key.pub", Launch::Starts);
        let report = h.dir.path().join("update-result.json");
        std::fs::write(&report, r#"{"version":"0.1.1","ok":false,"message":"half copied"}"#).unwrap();
        // Written by an earlier run.
        let file = std::fs::File::options().write(true).open(&report).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(60)).unwrap();
        good_release(&h);
        h.check(true);
        assert_eq!(h.install().phase, UpdatePhase::Installing);
        h
    };
    let failed = UpdatePhase::InstallFailed { message: "half copied".into() };

    // The next tray start.
    let h = started();
    let again = after_update_controller(&h, "0.1.1");
    again.reconcile_pending();
    assert_eq!(again.state().phase, failed);
    assert_eq!(again.state().updated_to, None);

    // Setup ends with another code than a declined prompt, and writes nothing.
    let h = started();
    h.ctl.settle_after_installer(Some(1));
    assert_eq!(h.ctl.state().phase, failed);
    assert_eq!(h.ctl.state().updated_to, None);

    // A finished repair says so itself.
    let h = started();
    std::fs::write(h.dir.path().join("update-result.json"), r#"{"version":"0.1.1","ok":true}"#).unwrap();
    let done = after_update_controller(&h, "0.1.1");
    done.reconcile_pending();
    assert_eq!(done.state().updated_to.map(|u| u.version).as_deref(), Some("0.1.1"));
}

/// The service's resume starts the tray while a repair is still running (#950): the report then
/// says "did not finish" only because setup has not written its outcome. It is not an answer
/// until setup, which holds `update-running.lock` open, has ended.
#[test]
fn a_report_is_not_settled_as_failed_while_setup_still_runs() {
    let started = || {
        let h = harness("0.1.1", "test.key.pub", Launch::Starts);
        state::save(
            &h.dir.path().join("update.json"),
            // Started a moment before setup wrote its report.
            &state::Loaded::new(Stored { pending: Some(info("0.1.1")), pending_since_ms: Some(now_ms() - 1000), ..Stored::default() }),
        )
        .unwrap();
        let report = h.dir.path().join("update-result.json");
        std::fs::write(&report, r#"{"version":"0.1.1","ok":false,"message":"setup did not finish"}"#).unwrap();
        // Setup's own handle on the lock.
        let lock = std::fs::File::create(h.dir.path().join("update-running.lock")).unwrap();
        let ctl = after_update_controller(&h, "0.1.1");
        ctl.reconcile_pending();
        assert_eq!(ctl.state().phase, UpdatePhase::Installing, "not settled while setup runs");
        assert!(ctl.is_following());
        assert!(ctl.failed_report().is_none(), "and no repair is offered");
        assert!(ctl.follow_service_install(), "and it looks again");
        assert!(state::load(&h.dir.path().join("update.json")).pending.is_some());
        (h, ctl, lock)
    };

    // The repair finishes.
    let (h, ctl, lock) = started();
    std::fs::write(h.dir.path().join("update-result.json"), r#"{"version":"0.1.1","ok":true}"#).unwrap();
    drop(lock);
    assert!(!ctl.follow_service_install());
    assert_eq!(ctl.state().phase, UpdatePhase::Idle);
    assert_eq!(ctl.state().updated_to.map(|u| u.version).as_deref(), Some("0.1.1"));

    // Setup is killed: the file is still there, nobody holds it.
    let (_h, ctl, lock) = started();
    drop(lock);
    assert!(!ctl.follow_service_install());
    assert_eq!(ctl.state().phase, UpdatePhase::InstallFailed { message: "setup did not finish".into() });

    // Setup never ends: the wait has the same bound as any other, and nothing is settled.
    let (h, ctl, _lock) = started();
    let ctl = ctl.with_clock(Box::new(|| now_ms() + 24 * 60 * 60 * 1000));
    assert!(!ctl.follow_service_install());
    assert!(matches!(ctl.state().phase, UpdatePhase::InstallFailed { ref message } if message.contains("cannot follow")));
    assert!(state::load(&h.dir.path().join("update.json")).pending.is_some());
}
