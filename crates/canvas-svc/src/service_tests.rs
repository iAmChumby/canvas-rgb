//! Service-level tests: the core's tick, what "connected" means for the OpenRGB supervisor, and
//! the boot color while the daemon starts (#163).
//!
//! Everything runs on the fakes: a fake daemon launcher, a fake OpenRGB server, and a fan
//! controller with no chip behind it.

use crate::chip::{FanChip, Nct6687, MSI_ALT1_MAP};
use crate::daemon::DaemonSupervisor;
use crate::fakes::{FakeChip, FakeLauncher, FakeProcesses, FakeSpawner, FakeTemp};
use crate::fans::FanController;
use crate::openrgb::{OpenRgbSupervisor, SERVER_HOST};
use crate::paths;
use crate::service::{Core, PowerEvent};
use crate::store;
use crate::temps::TempReader;
use crate::test_logs::captured_async;
use canvas_adapters::fake::FakeOpenRgbServer;
use canvas_adapters::openrgb::OpenRgbAdapter;
use canvas_proto::api::error_codes;
use canvas_proto::config::FansFile;
use canvas_proto::device::{DeviceId, DeviceInfo, DeviceKind, ZoneInfo, ZoneKind};
use canvas_proto::fans::{FanMode, TempSource};
use canvas_proto::pipe::{PipeRequest, PipeResponse};
use canvas_proto::Rgb8;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tempfile::TempDir;

/// A test's reply deadline is a hang guard, not the verdict: a loaded runner must never turn a
/// slow-but-live reply from the fake into a failed connect and so a dark boot color (#519).
const TEST_REPLY_TIMEOUT: Duration = Duration::from_secs(60);

/// One OpenRGB device with `leds` LEDs in its single zone.
fn device(index: u32, leds: u32) -> DeviceInfo {
    DeviceInfo {
        id: DeviceId(format!("openrgb:test:{index}")),
        name: format!("Test device {index}"),
        vendor: "canvas-rgb tests".into(),
        kind: DeviceKind::Motherboard,
        adapter: "openrgb".into(),
        adapter_index: index,
        // The adapter's device id is `<adapter>:<serial>`, so each fake needs its own serial.
        serial: format!("TEST-{index}"),
        location: String::new(),
        zones: vec![ZoneInfo {
            index: 0,
            name: "Zone".into(),
            kind: ZoneKind::Linear,
            led_count: leds,
            min_leds: leds,
            max_leds: leds,
            resizable: false,
        }],
        connected: true,
    }
}

/// The service core over the fakes: a fan controller with a boot color and no hardware behind it,
/// an OpenRGB supervisor pointed at the fake server, and a daemon supervisor with a fake launcher.
fn core(fake_port: u16, boot: Rgb8, home: &TempDir) -> (Core, FakeProcesses) {
    let processes = FakeProcesses::new();
    let fans = FanController::new(
        home.path().to_path_buf(),
        None,
        None,
        BTreeMap::new(),
        FansFile { boot_color: Some(boot), ..FansFile::default() },
    );
    let daemon = DaemonSupervisor::new(
        PathBuf::from(r"C:\svc\canvas-rgbd.exe"),
        Box::new(FakeLauncher(processes.clone())),
    );
    let openrgb = OpenRgbSupervisor::new(
        home.path().join("openrgb").join("OpenRGB.exe"),
        fake_port,
        home.path().join("openrgb-config"),
        home.path().to_path_buf(),
        Box::new(FakeSpawner(processes.clone())),
        Box::new(move || {
            Box::new(OpenRgbAdapter::new(SERVER_HOST, fake_port).with_reply_timeout(TEST_REPLY_TIMEOUT))
        }),
    );
    (Core::new(fans, openrgb, daemon), processes)
}

/// A daemon that has not beaten yet is not connected, so the boot color is painted while it
/// starts (#163). On the branch before the fix the grace made it count as connected, and the
/// lights stayed dark until the daemon said it was up.
#[tokio::test]
async fn the_boot_color_is_painted_while_the_daemon_starts() {
    let fake = FakeOpenRgbServer::start(vec![device(0, 4)]).await.unwrap();
    let home = tempfile::tempdir().unwrap();
    let boot = Rgb8::new(10, 20, 30);
    let (mut core, _processes) = core(fake.port(), boot, &home);
    let t0 = Instant::now();
    core.daemon.start(t0);
    assert!(!core.daemon.is_connected(t0), "a daemon that has not beaten is not connected");
    // The first tick connects to OpenRGB; the device count must hold still before the write.
    core.tick(t0).await;
    assert!(!core.openrgb.boot_written(), "the boot color was written before the detection settled");
    // A second tick a second later: the count has held still, so the boot color goes out.
    core.tick(t0 + Duration::from_secs(1)).await;
    assert_eq!(
        fake.wait_for_colors(0, &[boot; 4]).await,
        vec![boot; 4],
        "the boot color was not painted while the daemon starts"
    );
}

/// A daemon that has beaten owns the devices: the boot color is not painted over its light.
#[tokio::test]
async fn a_daemon_that_has_beaten_suppresses_the_boot_color() {
    let fake = FakeOpenRgbServer::start(vec![device(0, 4)]).await.unwrap();
    let home = tempfile::tempdir().unwrap();
    let boot = Rgb8::new(10, 20, 30);
    let (mut core, _processes) = core(fake.port(), boot, &home);
    let t0 = Instant::now();
    core.daemon.start(t0);
    // The daemon says it is up.
    core.daemon.on_heartbeat(t0);
    assert!(core.daemon.is_connected(t0), "a daemon that has beaten is connected");
    core.tick(t0).await;
    core.tick(t0 + Duration::from_secs(1)).await;
    assert_eq!(
        fake.colors(0),
        vec![Rgb8::BLACK; 4],
        "the boot color was painted while the daemon was connected"
    );
}

/// A resume is not a heartbeat (#163): it refreshes the daemon's clock without claiming the
/// daemon has beaten, and the daemon that is still starting up is not killed for it.
#[tokio::test]
async fn a_resume_is_not_a_first_heartbeat() {
    let fake = FakeOpenRgbServer::start(vec![device(0, 4)]).await.unwrap();
    let home = tempfile::tempdir().unwrap();
    let boot = Rgb8::new(10, 20, 30);
    let (mut core, _processes) = core(fake.port(), boot, &home);
    let t0 = Instant::now();
    core.daemon.start(t0);
    let pid = core.daemon.daemon_pid().expect("a daemon is running");
    // The machine slept and woke. The daemon has not beaten yet.
    let (_, text) = captured_async(async {
        core.on_power(PowerEvent::Resume, t0 + Duration::from_secs(10));
    })
    .await;
    assert!(
        !text.contains("first heartbeat arrived"),
        "the resume logged a first-heartbeat measurement: {text}"
    );
    assert!(
        !core.daemon.is_connected(t0 + Duration::from_secs(10)),
        "the resume claimed the daemon has beaten"
    );
    // The daemon is still starting up: the grace holds, and it is not killed 5 s after the wake.
    core.tick(t0 + Duration::from_secs(31)).await;
    assert_eq!(core.daemon.daemon_pid(), Some(pid), "the daemon was killed after the resume");
    // A real beat after the resume is measured once, from the launch.
    let (_, text) = captured_async(async {
        core.daemon.on_heartbeat(t0 + Duration::from_secs(32));
    })
    .await;
    assert!(
        text.contains("the daemon's first heartbeat arrived 32000 ms after launch"),
        "{text}"
    );
}

// ---- Issue #146: the owner's word on whether a header is on this board ----

/// The MS-7E56 board: its per-board table says System fan 5 and 6 are not routed.
const MS7E56: &str = "PRO B850-P WIFI (MS-7E56)";

/// The MSI alt1 channel indices: cpu_fan 0, pump_fan 1, sys_fan1 2, sys_fan5 6.
const SYS_FAN1: usize = 2;
const SYS_FAN5: usize = 6;

/// The service core over the fakes, with the simulated NCT chip behind it and the
/// per-board table loaded. The chip is confirmed, so the headers really are written.
fn core_with_chip(home: &TempDir, chip: &FakeChip, board: Option<&str>, now: Instant) -> Core {
    let chip_box: Box<dyn FanChip> = Box::new(Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap());
    let temps: BTreeMap<TempSource, Box<dyn TempReader>> =
        BTreeMap::from([(TempSource::Cpu, Box::new(FakeTemp::new(40.0)) as Box<dyn TempReader>)]);
    let mut fans = FanController::new(
        home.path().to_path_buf(),
        Some(chip_box),
        None,
        temps,
        FansFile::default(),
    );
    fans.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
    fans.set_board_product(board.map(str::to_string));
    fans.startup(now);
    core_with_fans(fans, home)
}

/// The service core over the fakes, with a fan controller the caller built.
fn core_with_fans(fans: FanController, home: &TempDir) -> Core {
    let processes = FakeProcesses::new();
    let daemon = DaemonSupervisor::new(
        PathBuf::from(r"C:\svc\canvas-rgbd.exe"),
        Box::new(FakeLauncher(processes.clone())),
    );
    let openrgb = OpenRgbSupervisor::new(
        home.path().join("openrgb").join("OpenRGB.exe"),
        1,
        home.path().join("openrgb-config"),
        home.path().to_path_buf(),
        Box::new(FakeSpawner(processes.clone())),
        Box::new(move || Box::new(OpenRgbAdapter::new(SERVER_HOST, 1))),
    );
    Core::new(fans, openrgb, daemon)
}

/// The header's row in the last status the core reported.
fn header_of(core: &mut Core, id: &str) -> canvas_proto::fans::FanHeaderStatus {
    core.fans
        .status()
        .headers
        .into_iter()
        .find(|h| h.id == id)
        .expect("the status reports the header")
}

/// The overrides saved in `chip.toml`.
fn saved_overrides(home: &TempDir) -> BTreeMap<String, bool> {
    store::load_chip_state(&paths::chip_path(home.path())).unwrap().header_overrides
}

/// Marking a header "not on my board" releases it to BIOS and saves the word in `chip.toml`.
#[test]
fn issue146_marking_a_header_not_on_my_board_releases_it_and_saves_chip_toml() {
    let t0 = Instant::now();
    let home = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let mut core = core_with_chip(&home, &chip, Some(MS7E56), t0);
    // The header is under canvas-rgb's hand first, so the release has something to release.
    core.handle(
        PipeRequest::SetHeaderMode { header: "sys_fan1".into(), mode: FanMode::Fixed { percent: 50 } },
        t0,
    );
    assert!(chip.manual(SYS_FAN1), "the header is under canvas-rgb's hand");

    let answer = core.handle(
        PipeRequest::SetHeaderAvailability { header: "sys_fan1".into(), available: Some(false) },
        t0,
    );
    assert!(matches!(answer, PipeResponse::Ok), "the service took the word: {answer:?}");
    assert!(!chip.manual(SYS_FAN1), "the header was released to BIOS");
    assert!(!header_of(&mut core, "sys_fan1").available, "the header reports not available");
    assert_eq!(
        header_of(&mut core, "sys_fan1").override_available,
        Some(false),
        "the status carries the owner's word"
    );
    assert_eq!(
        saved_overrides(&home).get("sys_fan1"),
        Some(&false),
        "the word is saved in chip.toml: {:?}",
        saved_overrides(&home)
    );
}

/// "Show anyway" says the header is on this board; it does not write the header.
#[test]
fn issue146_show_anyway_makes_a_hidden_header_available_and_writes_nothing() {
    let t0 = Instant::now();
    let home = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let mut core = core_with_chip(&home, &chip, Some(MS7E56), t0);
    // The board table says System fan 5 is not routed on this board.
    assert!(!header_of(&mut core, "sys_fan5").available, "the table hides System fan 5");

    let answer = core.handle(
        PipeRequest::SetHeaderAvailability { header: "sys_fan5".into(), available: Some(true) },
        t0,
    );
    assert!(matches!(answer, PipeResponse::Ok), "the service took the word: {answer:?}");
    assert!(header_of(&mut core, "sys_fan5").available, "show anyway makes it available");
    assert_eq!(
        header_of(&mut core, "sys_fan5").override_available,
        Some(true),
        "the status carries the owner's word"
    );
    assert_eq!(saved_overrides(&home).get("sys_fan5"), Some(&true), "the word is saved in chip.toml");
    // The header is not written until the owner gives it a mode.
    assert!(!chip.manual(SYS_FAN5), "show anyway never takes the header manual");
}

/// Clearing the word takes the override off, so the board table decides again.
#[test]
fn issue146_clearing_the_word_gives_the_board_table_the_decision_back() {
    let t0 = Instant::now();
    let home = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let mut core = core_with_chip(&home, &chip, Some(MS7E56), t0);
    core.handle(
        PipeRequest::SetHeaderAvailability { header: "sys_fan5".into(), available: Some(false) },
        t0,
    );
    assert!(!header_of(&mut core, "sys_fan5").available, "the word hides the header");
    assert_eq!(saved_overrides(&home).get("sys_fan5"), Some(&false));

    let answer = core.handle(
        PipeRequest::SetHeaderAvailability { header: "sys_fan5".into(), available: None },
        t0,
    );
    assert!(matches!(answer, PipeResponse::Ok), "the service took the word off: {answer:?}");
    assert_eq!(
        saved_overrides(&home).get("sys_fan5"),
        None,
        "the key is gone from chip.toml: {:?}",
        saved_overrides(&home)
    );
    assert_eq!(
        header_of(&mut core, "sys_fan5").override_available,
        None,
        "the status carries no word"
    );
    // The board table decides again: System fan 5 is not routed on MS-7E56.
    assert!(!header_of(&mut core, "sys_fan5").available, "the table hides it again");
}

/// A header the chip does not have is refused: the word is about a header, not a free text.
#[test]
fn issue146_an_unknown_header_is_refused() {
    let t0 = Instant::now();
    let home = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let mut core = core_with_chip(&home, &chip, Some(MS7E56), t0);

    for available in [Some(false), Some(true), None] {
        let answer = core.handle(
            PipeRequest::SetHeaderAvailability { header: "not_a_header".into(), available },
            t0,
        );
        match answer {
            PipeResponse::Error { code, message } => {
                assert_eq!(code, error_codes::VALIDATION, "an unknown header is a validation error");
                assert!(message.contains("not_a_header"), "the message names the header: {message}");
            }
            other => panic!("expected a validation error, got {other:?}"),
        }
    }
    assert!(saved_overrides(&home).is_empty(), "a refused word is not saved");
}

// ---- safe start: the Hello reply and the restart budget (#577 sections 1, 5, 9) ----

/// A core whose daemon supervisor owns a book in this test's home.
fn core_with_book(home: &TempDir, mode: canvas_proto::api::SafeStartMode, streak: u32) -> (Core, FakeProcesses) {
    let (mut core, processes) = core(19430, Rgb8::BLACK, home);
    let state = crate::safe_start::Persisted {
        unclean_streak: streak,
        mode,
        reason: (mode == canvas_proto::api::SafeStartMode::Safe)
            .then_some(canvas_proto::api::SafeStartReason::CrashLoop),
        since: Some("2026-11-26T00:00:00Z".into()),
        ..Default::default()
    };
    crate::safe_start::save(home.path(), &state).unwrap();
    core.daemon.set_book(crate::safe_start::Book::open(
        home.path(),
        crate::safe_start::load(home.path(), |_| true),
        |_| true,
    ));
    (core, processes)
}

#[test]
fn hello_carries_the_decision_and_the_last_verdict() {
    use canvas_proto::api::{LastExit, SafeStartMode};
    let home = tempfile::tempdir().unwrap();
    let (mut core, processes) = core_with_book(&home, SafeStartMode::Safe, 2);
    let hello = PipeRequest::Hello { protocol: canvas_proto::pipe::PROTOCOL_VERSION, daemon_pid: 1 };
    let reply = core.handle(hello.clone(), Instant::now());
    assert!(
        matches!(&reply, PipeResponse::Hello { start_mode, last_exit, .. }
            if *start_mode == SafeStartMode::Safe && *last_exit == LastExit::Unknown),
        "{reply:?}"
    );

    let t0 = Instant::now();
    core.daemon.start(t0);
    processes.exit_last_with(0xC000_0005u32 as i32);
    core.daemon.tick(t0 + Duration::from_secs(1));
    let reply = core.handle(hello, Instant::now());
    assert!(
        matches!(&reply, PipeResponse::Hello { start_mode, last_exit, .. }
            if *start_mode == SafeStartMode::Safe && *last_exit == LastExit::Unclean),
        "{reply:?}"
    );
    assert!(crate::safe_start::load(home.path(), |_| true).persisted.unclean_streak >= 3);
}

#[test]
fn exit_zero_without_a_notice_does_not_spend_a_restart() {
    let home = tempfile::tempdir().unwrap();
    let (mut core, processes) = core_with_book(&home, canvas_proto::api::SafeStartMode::Normal, 0);
    let t0 = Instant::now();
    core.daemon.start(t0);
    for i in 1..=(canvas_proto::consts::DAEMON_RESTART_LIMIT + 2) {
        processes.exit_last_with(0);
        // Spaced out, so the start-rate limit (its own test) delays none of them.
        let action = core.daemon.tick(t0 + Duration::from_secs(3 * i as u64));
        assert_eq!(action, crate::daemon::DaemonAction::None, "exit 0 was treated as a crash at {i}");
    }
    assert!(!core.daemon.stopped(), "the daemon was crash-stopped by clean exits");
    assert_eq!(processes.spawns().len() as u32, canvas_proto::consts::DAEMON_RESTART_LIMIT + 3);
}

#[test]
fn a_clean_stop_removes_the_service_run_marker_but_not_the_streak() {
    let home = tempfile::tempdir().unwrap();
    let (mut core, _processes) = core_with_book(&home, canvas_proto::api::SafeStartMode::Safe, 2);
    crate::safe_start::write_svc_run(home.path()).unwrap();
    assert!(crate::safe_start::svc_run_path(home.path()).exists());
    core.shutdown("test stop");
    assert!(!crate::safe_start::svc_run_path(home.path()).exists());
    let saved = crate::safe_start::load(home.path(), |_| true);
    assert_eq!(saved.persisted.unclean_streak, 2, "a stop does not delete safe-start.json");
    assert!(!saved.leftover);
}

// ---- #577 fix pass 1 ----

const CRASH: i32 = 0xC000_0005u32 as i32;
const LOGOFF: i32 = 0x4001_0004u32 as i32;

#[tokio::test]
async fn b1_the_fan_hold_follows_a_runtime_crash_and_the_return_to_normal() {
    use canvas_proto::api::SafeStartMode;
    let home = tempfile::tempdir().unwrap();
    let (mut core, processes) = core_with_book(&home, SafeStartMode::Normal, 0);
    // No OpenRGB spawn, so "the last spawn" is always the daemon.
    core.openrgb.disable("test");
    let t0 = Instant::now();
    core.daemon.start(t0);
    assert!(!core.fans.hold_active());
    processes.exit_last_with(CRASH);
    core.tick(t0 + Duration::from_secs(1)).await;
    assert_eq!(processes.spawns().iter().filter(|s| s.0.ends_with("canvas-rgbd.exe")).count(), 2);
    assert!(core.fans.hold_active(), "an unclean end relaunches in safe start with the hold on");
    processes.exit_last_with(0);
    core.tick(t0 + Duration::from_secs(20)).await;
    assert!(!core.fans.hold_active(), "the return to normal releases the hold");
}

#[test]
fn h1_a_stale_daemon_at_start_does_not_change_a_persisted_safe_mode() {
    use canvas_proto::api::{SafeStartMode, SafeStartReason};
    let home = tempfile::tempdir().unwrap();
    let state = crate::safe_start::Persisted {
        unclean_streak: 1,
        mode: SafeStartMode::Safe,
        reason: Some(SafeStartReason::UncleanOnce),
        since: Some("t0".into()),
        ..Default::default()
    };
    crate::safe_start::save(home.path(), &state).unwrap();
    let (mut core, processes) = core(19430, Rgb8::BLACK, &home);
    core.daemon.set_book(crate::safe_start::Book::open(home.path(), crate::safe_start::load(home.path(), |_| true), |_| true));
    processes.add_running(4242, r"C:\svc\canvas-rgbd.exe", 1);
    processes.set_console(1);
    core.daemon.start(Instant::now());
    assert_eq!(core.daemon.start_decision().0, SafeStartMode::Safe);
}

#[test]
fn h1_an_unclean_end_of_a_chosen_safe_run_stays_user_chose() {
    use canvas_proto::api::{LastExit, SafeStartMode, SafeStartReason};
    let home = tempfile::tempdir().unwrap();
    let mut book = crate::safe_start::Book::open(home.path(), crate::safe_start::load(home.path(), |_| true), |_| true);
    book.set_user_choice(SafeStartMode::Safe, "t0");
    book.record_end(LastExit::Unclean, "t1");
    assert_eq!(book.reason(), Some(SafeStartReason::UserChose));
    assert_eq!(book.persisted.unclean_streak, 1, "the streak still counts");
}

#[test]
fn h2_a_crash_code_during_a_logoff_records_planned_only_and_leaks_no_streak() {
    use canvas_proto::api::{LastExit, SafeStartMode};
    let home = tempfile::tempdir().unwrap();
    let (mut core, processes) = core_with_book(&home, SafeStartMode::Normal, 0);
    let t0 = Instant::now();
    processes.set_console(1);
    core.daemon.start(t0);
    processes.log_off(1);
    processes.exit_last_with(CRASH);
    core.daemon.tick(t0 + Duration::from_secs(1));
    assert_eq!(core.daemon.start_decision(), (SafeStartMode::Normal, LastExit::Planned));
    assert_eq!(crate::safe_start::load(home.path(), |_| true).persisted.unclean_streak, 0);
}

#[test]
fn h2_a_session_end_code_records_planned_only() {
    use canvas_proto::api::{LastExit, SafeStartMode};
    let home = tempfile::tempdir().unwrap();
    let (mut core, processes) = core_with_book(&home, SafeStartMode::Normal, 0);
    let t0 = Instant::now();
    core.daemon.start(t0);
    processes.exit_last_with(LOGOFF);
    core.daemon.tick(t0 + Duration::from_secs(1));
    assert_eq!(core.daemon.start_decision(), (SafeStartMode::Normal, LastExit::Planned));
}

#[test]
fn r3_a_clean_end_does_not_leave_a_crash_loop() {
    use canvas_proto::api::SafeStartMode;
    let home = tempfile::tempdir().unwrap();
    let (mut core, processes) = core_with_book(&home, SafeStartMode::Safe, 3);
    let t0 = Instant::now();
    core.daemon.start(t0);
    processes.exit_last_with(0);
    core.daemon.tick(t0 + Duration::from_secs(1));
    let kept = crate::safe_start::load(home.path(), |_| true).persisted;
    assert_eq!((kept.mode, kept.unclean_streak), (SafeStartMode::Safe, 3));
}

#[test]
fn h3_every_kind_of_exit_is_rate_limited_and_backs_off() {
    use canvas_proto::api::SafeStartMode;
    let home = tempfile::tempdir().unwrap();
    let (mut core, processes) = core_with_book(&home, SafeStartMode::Normal, 0);
    let t0 = Instant::now();
    core.daemon.start(t0);
    // A daemon that ends cleanly the moment it starts, ticked once a second for a minute.
    let mut at = Vec::new();
    let mut seen = processes.spawns().len();
    for s in 1..=300u64 {
        if core.daemon.daemon_pid().is_some() {
            processes.exit_last_with(0);
        }
        core.daemon.tick(t0 + Duration::from_secs(s));
        if processes.spawns().len() > seen {
            seen = processes.spawns().len();
            at.push(s);
        }
    }
    assert!(!core.daemon.stopped(), "a clean exit is not a crash");
    assert!(at.len() <= 15, "{} relaunches in 300 s: {at:?}", at.len());
    let gaps: Vec<u64> = at.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(gaps.iter().all(|g| *g <= 62), "the back-off is capped at 60 s: {gaps:?}");
    assert!(gaps.iter().any(|g| *g >= 60), "the back-off reaches its cap: {gaps:?}");
}

#[test]
fn m2_hello_carries_the_record_and_the_last_exit_survives_a_service_restart() {
    use canvas_proto::api::{LastExit, SafeStartMode, SafeStartReason};
    let home = tempfile::tempdir().unwrap();
    let (mut core, processes) = core_with_book(&home, SafeStartMode::Normal, 0);
    let t0 = Instant::now();
    core.daemon.start(t0);
    processes.exit_last_with(CRASH);
    core.daemon.tick(t0 + Duration::from_secs(1));
    let hello = PipeRequest::Hello { protocol: canvas_proto::pipe::PROTOCOL_VERSION, daemon_pid: 1 };
    let PipeResponse::Hello { safe_start: Some(record), .. } = core.handle(hello, t0) else {
        panic!("no safe-start record on the Hello");
    };
    assert!(record.active);
    assert_eq!(record.reason, Some(SafeStartReason::UncleanOnce));
    assert_eq!(record.unclean_streak, 1);
    let since = record.since.expect("since");
    assert!(since.len() == 20 && since.ends_with('Z'), "RFC 3339: {since}");
    assert_eq!(record.fans_on_bios, None, "the daemon fills this");
    let reopened = crate::safe_start::Book::open(home.path(), crate::safe_start::load(home.path(), |_| true), |_| true);
    assert_eq!(reopened.last_exit(), LastExit::Unclean);
}

#[test]
fn l2_a_mode_change_to_the_mode_in_force_does_nothing() {
    use canvas_proto::api::SafeStartMode;
    let home = tempfile::tempdir().unwrap();
    let (mut core, processes) = core_with_book(&home, SafeStartMode::Normal, 1);
    core.daemon.start(Instant::now());
    assert_eq!(core.handle(PipeRequest::LeaveSafeStart, Instant::now()), PipeResponse::Ok);
    assert_eq!(processes.spawns().len(), 1, "no restart");
    assert_eq!(crate::safe_start::load(home.path(), |_| true).persisted.unclean_streak, 1, "streak kept");
}

/// M1: a file that is not trusted is never renamed over, whatever the service learns later.
#[test]
fn m1_an_untrusted_state_file_is_never_written_over() {
    use canvas_proto::api::{LastExit, SafeStartMode};
    let home = tempfile::tempdir().unwrap();
    let path = crate::safe_start::safe_start_path(home.path());
    std::fs::write(&path, b"planted").unwrap();
    let mut book = crate::safe_start::Book::open(home.path(), crate::safe_start::load(home.path(), |p| p != path.as_path()), {
        let path = path.clone();
        move |p: &std::path::Path| p != path.as_path()
    });
    book.record_end(LastExit::Unclean, "t0");
    assert_eq!(book.mode(), SafeStartMode::Safe, "the service keeps running in memory");
    book.set_user_choice(SafeStartMode::Normal, "t1");
    assert_eq!(std::fs::read(&path).unwrap(), b"planted");
}

/// M1: the run marker follows the same rule. An untrusted marker is neither written over nor
/// deleted, and an untrusted temp name blocks the write that would rename it.
#[test]
fn m1_an_untrusted_run_marker_is_never_written_over_or_deleted() {
    let planted = |name: &str| {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join(name);
        std::fs::write(&path, b"planted").unwrap();
        let bad = path.clone();
        let book = crate::safe_start::Book::open(
            home.path(),
            crate::safe_start::load(home.path(), |p| p != path.as_path()),
            move |p: &std::path::Path| p != bad.as_path(),
        );
        (home, path, book)
    };

    let (_home, marker, book) = planted(crate::safe_start::SVC_RUN_FILE);
    book.mark_running();
    assert_eq!(std::fs::read(&marker).unwrap(), b"planted");
    book.mark_stopped();
    assert_eq!(std::fs::read(&marker).unwrap(), b"planted");

    let (home, temp, book) = planted(&format!("{}.tmp", crate::safe_start::SVC_RUN_FILE));
    book.mark_running();
    assert_eq!(std::fs::read(&temp).unwrap(), b"planted");
    assert!(!home.path().join(crate::safe_start::SVC_RUN_FILE).exists());
}

/// #947: a wake that only the tick gap shows restarts the color watch, as a power event does.
#[tokio::test]
async fn a_wake_seen_from_the_tick_gap_restarts_the_boot_color_watch() {
    let fake = FakeOpenRgbServer::start(vec![device(0, 4)]).await.unwrap();
    let home = tempfile::tempdir().unwrap();
    let boot = Rgb8::new(10, 20, 30);
    let (mut core, _processes) = core(fake.port(), boot, &home);
    let t0 = Instant::now();
    core.tick(t0).await;
    core.tick(t0 + Duration::from_secs(1)).await;
    assert!(core.openrgb.boot_pending(), "the watch window runs after the first write");

    // Eight hours on the wall clock between two ticks, and no power event.
    let woke = t0 + Duration::from_secs(3600);
    core.fans.tick_at(woke, std::time::SystemTime::now() + Duration::from_secs(8 * 3600));
    core.tick(woke).await;
    assert!(core.openrgb.boot_pending(), "the watch window ended at the wake");
}

/// The fan test runs only while the background app answers, and the core's tick is what tells the
/// fan controller when it last did (#1146).
#[tokio::test]
async fn issue1146_the_tick_tells_the_fan_test_when_the_daemon_was_last_heard() {
    let home = tempfile::tempdir().unwrap();
    let chip_box: Box<dyn FanChip> =
        Box::new(Nct6687::detect(FakeChip::new(MSI_ALT1_MAP), MSI_ALT1_MAP).unwrap());
    let temps: BTreeMap<TempSource, Box<dyn TempReader>> =
        BTreeMap::from([(TempSource::Cpu, Box::new(FakeTemp::new(40.0)) as Box<dyn TempReader>)]);
    let mut fans =
        FanController::new(home.path().to_path_buf(), Some(chip_box), None, temps, FansFile::default());
    fans.set_board_product(Some("MAG X870 TOMAHAWK WIFI (MS-7E51)".into()));
    fans.set_bios_version(Some("1.A70".into()));
    fans.set_state_trusted(true);
    let t0 = Instant::now();
    fans.startup(t0);
    let mut core = core_with_fans(fans, &home);
    core.tick(t0).await;
    assert!(core.fans.test_start(t0).is_err(), "no daemon has been heard");
    let later = t0 + Duration::from_secs(1);
    core.daemon.on_heartbeat(later);
    core.tick(later).await;
    core.fans.test_start(later).expect("the tick passed the beat on");
    let fail = PipeRequest::FailSensor { source: TempSource::Cpu, failed: true };
    let answer = core.handle(fail.clone(), later);
    assert!(matches!(answer, PipeResponse::Error { .. }), "no failed sensor during a test: {answer:?}");
    core.fans.test_cancel(later);
    assert_eq!(core.handle(fail, later), PipeResponse::Ok);
}
