//! Startup ordering: the machine home is secured before anything is read or spawned, and an
//! unsecured home means no config read, no chip, and no OpenRGB spawn.

use crate::app::{build_core, check_confirmation, secure_boot, Deps};
use crate::chip::{FanChip, Nct6687, MSI_ALT1_MAP};
use crate::fakes::FakeChip;
use crate::hardware::Hardware;
use crate::safe_start::{self, Persisted};
use crate::fakes::{FakeLauncher, FakeProcesses, FakeSpawner};
use crate::paths;
use crate::secure::SecureDir;
use crate::store;
use canvas_proto::config::FansFile;
use canvas_proto::fans::FanMode;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Records each call so tests can see what ran, and when.
struct RecordingSecure {
    calls: Arc<Mutex<Vec<String>>>,
    fail: bool,
}

impl SecureDir for RecordingSecure {
    fn secure(&mut self, dir: &Path) -> io::Result<()> {
        self.calls.lock().unwrap().push(format!("secure {}", dir.display()));
        if self.fail {
            Err(io::Error::other("no privilege to set the owner"))
        } else {
            Ok(())
        }
    }

    fn trusted(&self, _path: &Path) -> bool {
        !self.fail
    }
}

/// A fake NCT6687D-R and no sensor: nothing on this PC is opened.
fn fake_hardware() -> Hardware {
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let chip: Box<dyn FanChip> = Box::new(Nct6687::detect(chip, MSI_ALT1_MAP).unwrap());
    Hardware { chip: Some(chip), chip_error: None, chip_problem: None, chip_checked: true, temps: Default::default(), gpu_rated_max_c: None }
}

fn deps(openrgb: &FakeProcesses, daemon: &FakeProcesses, install: &Path) -> Deps {
    Deps {
        spawner: Box::new(FakeSpawner(openrgb.clone())),
        launcher: Box::new(FakeLauncher(daemon.clone())),
        adapter: Box::new(|| Box::new(canvas_adapters::openrgb::OpenRgbAdapter::new("127.0.0.1", 1))),
        install_dir: install.to_path_buf(),
        hardware: Box::new(fake_hardware),
        updates: None,
    }
}

/// A-151: after a long gap (a sleep whose time `Instant` counts, because Windows
/// `QueryPerformanceCounter` counts suspended time) the 1 s service ticker must
/// not burst through every missed tick: one late tick, then the next tick a
/// second later.
#[tokio::test(start_paused = true)]
async fn after_a_long_gap_the_service_ticker_runs_one_late_tick_not_a_burst() {
    use std::future::Future;
    use std::task::{Context, Poll, Waker};

    let mut ticker = crate::app::main_ticker();
    ticker.tick().await;
    tokio::time::advance(std::time::Duration::from_secs(3600)).await;
    // The one late tick is ready now.
    ticker.tick().await;
    // The next tick is not ready at the same instant: no burst of missed ticks.
    let waker = Waker::noop();
    let mut cx = Context::from_waker(waker);
    {
        let mut next = std::pin::pin!(ticker.tick());
        assert!(matches!(next.as_mut().poll(&mut cx), Poll::Pending), "the ticker bursts missed ticks after a long gap");
    }
    // One second of virtual time later it is ready.
    tokio::time::advance(std::time::Duration::from_secs(1)).await;
    let mut next = std::pin::pin!(ticker.tick());
    assert!(matches!(next.as_mut().poll(&mut cx), Poll::Ready(_)), "the ticker did not tick again after 1 s");
}

#[test]
fn the_secure_step_runs_first_and_its_failure_is_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let ok = secure_boot(dir.path(), Box::new(RecordingSecure { calls: Arc::clone(&calls), fail: false }));
    assert!(ok.secured());
    assert_eq!(calls.lock().unwrap().len(), 1, "exactly one secure call, before any Boot exists");

    let failed = secure_boot(dir.path(), Box::new(RecordingSecure { calls: Arc::clone(&calls), fail: true }));
    assert!(!failed.secured());
    assert!(failed.secure_error().unwrap().contains("no privilege"));
}

#[tokio::test]
async fn an_unsecured_home_is_not_read_and_no_openrgb_is_spawned() {
    let home = tempfile::tempdir().unwrap();
    // A saved profile that a read would apply. An unsecured boot must not see it.
    let file = FansFile { active_profile: "Quiet".into(), ..FansFile::default() };
    store::save_fans(&paths::fans_path(home.path()), &file).unwrap();

    let calls = Arc::new(Mutex::new(Vec::new()));
    let boot = secure_boot(home.path(), Box::new(RecordingSecure { calls, fail: true }));
    let openrgb = FakeProcesses::new();
    let daemon = FakeProcesses::new();
    let install = tempfile::tempdir().unwrap();
    let mut core = build_core(&boot, deps(&openrgb, &daemon, install.path()));

    assert_eq!(core.fans.status().active_profile, "Default", "fans.toml was not read");
    assert!(core.fans.status().chip.is_none(), "the chip was not opened");
    core.tick(Instant::now()).await;
    core.tick(Instant::now()).await;
    assert!(openrgb.spawns().is_empty(), "OpenRGB was never spawned");
}

#[test]
fn a_confirmation_must_name_exactly_the_detected_map() {
    assert!(check_confirmation("msi_alt1", "msi_alt1").is_ok());
    let err = check_confirmation("msi_alt1", "default").unwrap_err();
    assert!(err.contains("detected channel map is msi_alt1"), "{err}");
    let err = crate::app::check_confirmation_with_nct_error("nvml-only", "msi_alt1", Some("PawnIO unavailable: missing")).unwrap_err();
    assert!(err.contains("PawnIO unavailable: missing"), "must surface NCT error instead of nvml-only: {err}");
}

/// The run loop production uses (`run` builds the core, then calls `run_core`) must start the thread
/// that finishes a pending update, or an update whose setup stopped the old service never finishes.
#[tokio::test(flavor = "multi_thread")]
async fn the_production_run_loop_resumes_a_pending_update_on_start() {
    use crate::update_install_tests::{rig, wait_until};
    let rig = rig("0.1.1");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    rig.leave_pending(0, 0, now);
    assert!(rig.marker_exists());
    rig.write_result(true, "0.1.1");

    let fan_home = tempfile::tempdir().unwrap();
    let mut core = crate::pipe_server::tests::test_core(fan_home.path().to_path_buf());
    core.updates = Some(Arc::clone(&rig.installer));
    let name = format!(r"\\.\pipe\canvas-rgb-svc-test-run-core-{}", std::process::id());
    let first = crate::pipe_server::create_instance(&name, true).unwrap();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let (_power_tx, power_rx) = tokio::sync::mpsc::unbounded_channel();
    let run = tokio::spawn(crate::app::run_core(
        Arc::new(tokio::sync::Mutex::new(core)),
        name,
        first,
        async move {
            let _ = stop_rx.await;
        },
        power_rx,
    ));

    wait_until("the pending update to be finished by the run loop", || rig.commands().len() == 2 && !rig.marker_exists());
    assert!(rig.staged_files().is_empty(), "{:?}", rig.staged_files());
    let _ = stop_tx.send(());
    tokio::time::timeout(std::time::Duration::from_secs(10), run).await.expect("the run loop stops").unwrap().unwrap();
}

#[test]
fn a_service_without_an_installer_starts_no_resume_thread() {
    assert!(crate::app::start_update_resume(None).is_none());
}

/// R3: a service stop or restart, a reboot included, leaves the safe-start state exactly as it
/// is, and the next service start launches the daemon in it with the fans held.
#[tokio::test]
async fn r3_a_service_restart_keeps_the_safe_start_state_and_holds_the_fans() {
    use canvas_proto::api::{SafeStartMode, SafeStartReason};
    for (mode, reason, streak) in [
        (SafeStartMode::Safe, Some(SafeStartReason::CrashLoop), 2),
        (SafeStartMode::Safe, Some(SafeStartReason::UncleanOnce), 1),
        (SafeStartMode::Normal, None, 1),
    ] {
        let home = tempfile::tempdir().unwrap();
        let state = Persisted {
            unclean_streak: streak,
            mode,
            reason,
            since: reason.map(|_| "2026-11-26T00:00:00Z".to_string()),
            ..Default::default()
        };
        safe_start::save(home.path(), &state).unwrap();
        let install = tempfile::tempdir().unwrap();
        let daemon = FakeProcesses::new();
        for restart in 0..3 {
            let calls = Arc::new(Mutex::new(Vec::new()));
            let boot = secure_boot(home.path(), Box::new(RecordingSecure { calls, fail: false }));
            let mut core = build_core(&boot, deps(&FakeProcesses::new(), &daemon, install.path()));
            assert_eq!(daemon.spawns().len(), restart + 1, "the daemon is launched");
            assert_eq!(core.daemon.start_decision().0, mode, "{reason:?}, start {restart}");
            assert_eq!(core.fans.hold_active(), mode == SafeStartMode::Safe, "{reason:?}, start {restart}");
            // The service stops: the daemon is ended with it, as at a reboot.
            core.daemon.stop();
            core.daemon.mark_service_stopped();
            let kept = safe_start::load(home.path(), |_| true).persisted;
            assert_eq!((kept.mode, kept.reason, kept.unclean_streak), (mode, reason, streak), "after stop {restart}");
            assert_eq!(kept.since, state.since);
        }
    }
}

// ---- Issue #627: an unreadable file is copied aside before defaults replace it ----

/// A `fans.toml` that will not parse must keep its bytes when the next fan save writes the
/// defaults over it. The service starts from defaults, the save goes through, and the user's
/// original text is still there as `fans.toml.corrupt`.
#[test]
fn a_malformed_fans_toml_is_copied_aside_before_a_fan_save_overwrites_it() {
    let home = tempfile::tempdir().unwrap();
    let fans_file = paths::fans_path(home.path());
    let original = b"schema_version = 1\nactive_profile = \"Quiet\"\nthis line is not toml\n";
    fs::write(&fans_file, original).unwrap();
    // The chip is confirmed, so the save path really writes to the chip and the file.
    store::save_chip_state(&paths::chip_path(home.path()), &store::ChipState::confirmed(MSI_ALT1_MAP.name)).unwrap();
    let boot = secure_boot(home.path(), Box::new(RecordingSecure { calls: Arc::new(Mutex::new(Vec::new())), fail: false }));
    let install = tempfile::tempdir().unwrap();
    let mut core = build_core(&boot, deps(&FakeProcesses::new(), &FakeProcesses::new(), install.path()));
    assert_eq!(core.fans.status().active_profile, "Default", "the service starts from defaults");

    core.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, Instant::now()).unwrap();

    let copy = fans_file.with_file_name("fans.toml.corrupt");
    assert_eq!(fs::read(&copy).unwrap(), original, "the unreadable file's bytes are kept beside it");
    assert_ne!(fs::read(&fans_file).unwrap(), original, "the fan save really did replace the file");
}

/// A `chip.toml` that will not parse is copied aside at startup, before the service runs on an
/// unconfirmed map. A later save must not be the first thing that keeps the bytes.
#[test]
fn a_malformed_chip_toml_is_copied_aside_before_defaults_are_used() {
    let home = tempfile::tempdir().unwrap();
    let chip_file = paths::chip_path(home.path());
    let original = b"schema_version = 1\nheader_overrides = \"not a map\"\n";
    fs::write(&chip_file, original).unwrap();
    let boot = secure_boot(home.path(), Box::new(RecordingSecure { calls: Arc::new(Mutex::new(Vec::new())), fail: false }));
    let install = tempfile::tempdir().unwrap();
    let core = build_core(&boot, deps(&FakeProcesses::new(), &FakeProcesses::new(), install.path()));
    assert!(!core.fans.writes_allowed(), "the channel map starts unconfirmed");

    let copy = chip_file.with_file_name("chip.toml.corrupt");
    assert_eq!(fs::read(&copy).unwrap(), original, "the unreadable file's bytes are kept beside it");
}

/// The one chip.toml save path that ignored a parse error: `--confirm-channel-map` read the
/// file with `.ok()` and wrote over it. It copies an unreadable file aside first.
#[test]
fn a_malformed_chip_toml_is_copied_aside_before_a_confirmation_replaces_it() {
    let home = tempfile::tempdir().unwrap();
    let chip_file = paths::chip_path(home.path());
    let original = b"schema_version = 1\nheader_overrides = \"not a map\"\n";
    fs::write(&chip_file, original).unwrap();

    let existing = crate::app::load_chip_before_confirm(&chip_file).unwrap();

    assert!(existing.is_none(), "nothing was read from the unreadable file");
    let copy = chip_file.with_file_name("chip.toml.corrupt");
    assert_eq!(fs::read(&copy).unwrap(), original, "the unreadable file's bytes are kept beside it");
}

// ---- #1085: `--restore-bios` and the panic hook read chip.toml to know what they may write ----

/// Runs `--restore-bios` against a fake chip with `cpu_fan` and `sys_fan1` manual, and says
/// which of the two are still manual afterwards.
fn restore_bios_on(chip_toml: Option<&[u8]>, record: Option<&[u8]>) -> (bool, bool) {
    let home = tempfile::tempdir().unwrap();
    if let Some(bytes) = chip_toml {
        fs::write(paths::chip_path(home.path()), bytes).unwrap();
    }
    if let Some(bytes) = record {
        fs::write(paths::bios_state_path(home.path()), bytes).unwrap();
    }
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let mut open = Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap();
    open.write_duty_percent(0, 55).unwrap();
    open.write_duty_percent(2, 55).unwrap();
    let boot = secure_boot(home.path(), Box::new(RecordingSecure { calls: Arc::new(Mutex::new(Vec::new())), fail: false }));
    crate::app::restore_bios_with(&boot, &mut open).unwrap();
    (chip.manual(0), chip.manual(2))
}

#[test]
fn restore_bios_hands_every_header_back_on_a_confirmed_board() {
    let confirmed = format!("schema_version = 1\nconfirmed_map = \"{}\"\n", MSI_ALT1_MAP.name);
    assert_eq!(restore_bios_on(Some(confirmed.as_bytes()), None), (false, false));
}

#[test]
fn restore_bios_with_an_unreadable_chip_toml_hands_back_only_what_was_recorded() {
    let record = br#"{"headers":{"sys_fan1":{"manual":false,"duty_percent":40}}}"#;
    assert_eq!(restore_bios_on(Some(b"not toml ["), Some(record)), (true, false));
    assert_eq!(restore_bios_on(None, None), (true, true), "nothing recorded: nothing written");
}

/// Issue #1103: a `fans.toml` from a newer version is left as it is, even after a fan change,
/// whether or not this version can parse the rest of it.
#[test]
fn a_fans_toml_from_a_newer_version_is_never_written_over() {
    for newer in ["schema_version = 2\n", "schema_version = 2\nprofiles = \"a new shape\"\n"] {
        let home = tempfile::tempdir().unwrap();
        let fans_file = paths::fans_path(home.path());
        fs::write(&fans_file, newer).unwrap();
        store::save_chip_state(&paths::chip_path(home.path()), &store::ChipState::confirmed(MSI_ALT1_MAP.name)).unwrap();
        let boot = secure_boot(home.path(), Box::new(RecordingSecure { calls: Arc::new(Mutex::new(Vec::new())), fail: false }));
        let install = tempfile::tempdir().unwrap();
        let mut core = build_core(&boot, deps(&FakeProcesses::new(), &FakeProcesses::new(), install.path()));

        let saved = core.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, Instant::now());

        let error = saved.expect_err("the change is refused").to_string();
        assert!(error.contains("newer canvas-rgb"), "{error}");
        assert_eq!(fs::read_to_string(&fans_file).unwrap(), newer, "the file is as it was");
    }
}

/// #1103: the confirmation never replaces a `chip.toml` from a newer version.
#[test]
fn a_newer_chip_toml_refuses_the_confirmation() {
    let home = tempfile::tempdir().unwrap();
    let chip_file = paths::chip_path(home.path());
    let newer = "schema_version = 99\n";
    fs::write(&chip_file, newer).unwrap();

    let refused = crate::app::load_chip_before_confirm(&chip_file);

    let error = refused.expect_err("the confirmation is refused");
    assert!(error.contains("newer canvas-rgb"), "{error}");
    assert_eq!(fs::read_to_string(&chip_file).unwrap(), newer);
    assert!(!chip_file.with_file_name("chip.toml.corrupt").exists());
}

/// #1103: a newer `fans.toml` is in the status from the start, before any change is tried.
#[test]
fn a_newer_fans_toml_is_in_the_status_at_once() {
    let home = tempfile::tempdir().unwrap();
    fs::write(paths::fans_path(home.path()), "schema_version = 99\n").unwrap();
    let boot = secure_boot(home.path(), Box::new(RecordingSecure { calls: Arc::new(Mutex::new(Vec::new())), fail: false }));
    let install = tempfile::tempdir().unwrap();
    let mut core = build_core(&boot, deps(&FakeProcesses::new(), &FakeProcesses::new(), install.path()));

    let status = serde_json::to_value(core.fans.status()).unwrap();

    assert!(status["newer_files"]["fans.toml"].is_string(), "{status}");
}

/// #1103: a newer `chip.toml` is in the status too.
#[test]
fn a_newer_chip_toml_is_in_the_status_at_once() {
    let home = tempfile::tempdir().unwrap();
    fs::write(paths::chip_path(home.path()), "schema_version = 99\n").unwrap();
    let boot = secure_boot(home.path(), Box::new(RecordingSecure { calls: Arc::new(Mutex::new(Vec::new())), fail: false }));
    let install = tempfile::tempdir().unwrap();
    let mut core = build_core(&boot, deps(&FakeProcesses::new(), &FakeProcesses::new(), install.path()));

    let status = serde_json::to_value(core.fans.status()).unwrap();

    assert!(status["newer_files"]["chip.toml"].is_string(), "{status}");
}
