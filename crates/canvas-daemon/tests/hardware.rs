//! Integration and unit tests for `GET /api/v1/hardware` (#1186).

use crate::common;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use canvas_daemon::api;
use canvas_daemon::api::hardware::{
    build_hardware_report, needs_diag_checks, DisplayHardware, HardwareInput,
};
use canvas_daemon::state::App;
use canvas_proto::api::{routes, LinkState};
use canvas_proto::device::{
    DeviceId, DeviceInfo, DeviceKind, UntestedDriverInfo, ZoneInfo, ZoneKind,
};
use canvas_proto::fans::{
    ChipProblem, FanHeaderStatus, FanMode, FanTestHeaderResult, FanTestPhase, FanTestResult,
    FanTestStatus, FansStatus, TempReading, TempSource, DID_NOT_PASS_REASON, GPU_FAN_HEADER_PREFIX, NO_CPU_REASON,
    RUN_TEST_REASON, UNLISTED_REASON,
};
use canvas_proto::hardware::{HardwareKind, HardwareReport, HardwareState};
use canvas_proto::peripheral::{
    BatteryKind, ConnectionAbility, ConnectionKind, PeripheralAccess, PeripheralInfo,
    PeripheralKind,
};
use common::{FakeAdapter, FakeEngine};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tower::ServiceExt;

const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const OWNER_BOARD: &str = "PRO B850-P WIFI (MS-7E56)";
const LISTED_BOARD: &str = "MAG X870 TOMAHAWK WIFI (MS-7E51)";
const UNLISTED_BOARD: &str = "MAG B650 TOMAHAWK WIFI (MS-7D75)";

fn no_scrub(s: &str) -> String {
    s.to_string()
}

fn empty_input<'a>() -> HardwareInput<'a> {
    HardwareInput {
        board: None,
        service_up: true,
        openrgb: LinkState::Connected,
        devices: &[],
        fans: None,
        peripherals: &[],
        drivers: &[],
        drivers_error: false,
        displays: &[],
        diag_checks: &[],
        safe_start: false,
    }
}

fn header(id: &str, override_reason: Option<&str>) -> FanHeaderStatus {
    FanHeaderStatus {
        id: id.into(),
        label: id.into(),
        rpm: Some(900),
        pwm_percent: Some(40),
        mode: FanMode::Bios,
        on_bios: true,
        override_reason: override_reason.map(str::to_string),
        available: true,
        override_available: None,
    }
}

fn base_fans() -> FansStatus {
    FansStatus {
        hot_limits_rev: 0,
        chip: Some("NCT6687D-R @ 0xA20".into()),
        hardware_watchdog: Some(true),
        headers: vec![header("cpu_fan", None), header("sys_fan1", None)],
        temps: vec![
            TempReading { source: TempSource::Cpu, label: "CPU".into(), celsius: Some(45.0) },
            TempReading { source: TempSource::Gpu, label: "GPU".into(), celsius: Some(41.0) },
        ],
        active_profile: "Default".into(),
        profiles: vec!["Default".into()],
        profile_revs: Default::default(),
        floor_percent: 20,
        hot: Vec::new(),
        chip_problem: None,
        chip_checked: true,
        gpu_fans_without_board: false,
        read_only: false,
        newer_files: Default::default(),
        test: None,
        can_test: false,
    }
}

fn pad_abilities() -> Vec<ConnectionAbility> {
    vec![
        ConnectionAbility {
            kind: ConnectionKind::ReceiverOrCable,
            supported: true,
            buttons_sticks: true,
            battery: BatteryKind::Coarse,
            read_settings: true,
            change_settings: true,
            rings: true,
            tried: true,
        },
        ConnectionAbility {
            kind: ConnectionKind::Receiver,
            supported: true,
            buttons_sticks: false,
            battery: BatteryKind::None,
            read_settings: false,
            change_settings: false,
            rings: false,
            tried: true,
        },
        ConnectionAbility {
            kind: ConnectionKind::Bluetooth,
            supported: true,
            buttons_sticks: true,
            battery: BatteryKind::Exact,
            read_settings: false,
            change_settings: false,
            rings: false,
            tried: true,
        },
    ]
}

fn pad_info(connected: bool, connection: Option<ConnectionKind>) -> PeripheralInfo {
    PeripheralInfo {
        id: DeviceId("eightbitdo-ultimate-2:2dc8".into()),
        name: "8BitDo Ultimate 2 Wireless".into(),
        vendor: "8BitDo".into(),
        kind: PeripheralKind::GameController,
        adapter: "eightbitdo-ultimate-2".into(),
        serial: "PAD-SERIAL-XYZ".into(),
        location: "ble:AA:BB:CC:DD:EE:FF".into(),
        connected,
        battery: None,
        charging: None,
        settings_rev: 0,
        connection,
        connections: pad_abilities(),
    }
}

#[test]
fn confirmed_owner_board_works() {
    let fans = base_fans();
    let input = HardwareInput {
        board: Some(OWNER_BOARD.into()),
        fans: Some(&fans),
        ..empty_input()
    };
    let report = build_hardware_report(&input, &no_scrub);
    let fan = report.rows.iter().find(|r| r.kind == HardwareKind::Fans).unwrap();
    assert_eq!(fan.state, HardwareState::Works);
    assert_eq!(fan.name, OWNER_BOARD);
}

#[test]
fn confirmed_owner_board_with_no_headers_is_unknown() {
    let mut fans = base_fans();
    fans.headers.clear();
    let report = build_hardware_report(
        &HardwareInput { board: Some(OWNER_BOARD.into()), fans: Some(&fans), ..empty_input() },
        &no_scrub,
    );
    let fan = report.rows.iter().find(|r| r.kind == HardwareKind::Fans).unwrap();
    assert_eq!(fan.state, HardwareState::Unknown);
    assert_eq!(fan.can, "No fan headers reported.");
}

#[test]
fn confirmed_owner_board_read_only_reports_service_reason() {
    let mut fans = base_fans();
    fans.read_only = true;
    fans.headers = vec![header("cpu_fan", Some("Waiting for the fan service."))];
    let report = build_hardware_report(
        &HardwareInput { board: Some(OWNER_BOARD.into()), fans: Some(&fans), ..empty_input() },
        &no_scrub,
    );
    let fan = report.rows.iter().find(|r| r.kind == HardwareKind::Fans).unwrap();
    assert_eq!(fan.state, HardwareState::ReadOnly);
    assert_eq!(fan.cannot.as_deref(), Some("Waiting for the fan service."));
    assert!(
        !fan.cannot.as_deref().unwrap_or("").contains("can't control fans on this motherboard"),
        "must not blame the owner board: {:?}",
        fan.cannot
    );

    let mut no_reason = base_fans();
    no_reason.read_only = true;
    no_reason.headers = vec![header("cpu_fan", None)];
    let report = build_hardware_report(
        &HardwareInput { board: Some(OWNER_BOARD.into()), fans: Some(&no_reason), ..empty_input() },
        &no_scrub,
    );
    let fan = report.rows.iter().find(|r| r.kind == HardwareKind::Fans).unwrap();
    assert_eq!(fan.state, HardwareState::ReadOnly);
    assert!(
        !fan.cannot.as_deref().unwrap_or("").contains("can't control fans on this motherboard"),
        "must not blame the owner board: {:?}",
        fan.cannot
    );
}

#[test]
fn listed_board_before_fan_test_is_read_only_and_asks_for_test() {
    let mut fans = base_fans();
    fans.read_only = true;
    fans.can_test = true;
    fans.headers = vec![
        header("cpu_fan", Some(RUN_TEST_REASON)),
        header("sys_fan1", Some(RUN_TEST_REASON)),
    ];
    let input = HardwareInput {
        board: Some(LISTED_BOARD.into()),
        fans: Some(&fans),
        ..empty_input()
    };
    let report = build_hardware_report(&input, &no_scrub);
    let fan = report.rows.iter().find(|r| r.kind == HardwareKind::Fans).unwrap();
    assert_eq!(fan.state, HardwareState::ReadOnly);
    assert!(fan.can.contains("Speeds shown. Run the fan test to control them."), "{}", fan.can);
}

#[test]
fn listed_board_with_no_headers_is_unknown_whether_read_only_or_writable() {
    let mut ro = base_fans();
    ro.read_only = true;
    ro.headers.clear();
    let report = build_hardware_report(
        &HardwareInput { board: Some(LISTED_BOARD.into()), fans: Some(&ro), ..empty_input() },
        &no_scrub,
    );
    let fan = report.rows.iter().find(|r| r.kind == HardwareKind::Fans).unwrap();
    assert_eq!(fan.state, HardwareState::Unknown);
    assert_eq!(fan.can, "No fan headers reported.");

    let mut rw = base_fans();
    rw.read_only = false;
    rw.headers.clear();
    let report = build_hardware_report(
        &HardwareInput { board: Some(LISTED_BOARD.into()), fans: Some(&rw), ..empty_input() },
        &no_scrub,
    );
    let fan = report.rows.iter().find(|r| r.kind == HardwareKind::Fans).unwrap();
    assert_eq!(fan.state, HardwareState::Unknown);
    assert_eq!(fan.can, "No fan headers reported.");
}

#[test]
fn listed_board_after_fan_test_reports_all_partial_and_none_results() {
    let mut all_passed = base_fans();
    all_passed.read_only = false;
    all_passed.can_test = true;
    all_passed.headers = vec![header("cpu_fan", None), header("sys_fan1", None)];
    let report = build_hardware_report(
        &HardwareInput { board: Some(LISTED_BOARD.into()), fans: Some(&all_passed), ..empty_input() },
        &no_scrub,
    );
    let fan = report.rows.iter().find(|r| r.kind == HardwareKind::Fans).unwrap();
    assert_eq!(fan.state, HardwareState::Works);
    assert_eq!(fan.can, "2 fans can be controlled.");
    assert_eq!(fan.cannot, None);

    let mut all_passed_no_cpu = all_passed.clone();
    all_passed_no_cpu.headers = vec![header("cpu_fan", Some(NO_CPU_REASON)), header("sys_fan1", None)];
    let report = build_hardware_report(
        &HardwareInput {
            board: Some(LISTED_BOARD.into()),
            fans: Some(&all_passed_no_cpu),
            ..empty_input()
        },
        &no_scrub,
    );
    let fan = report.rows.iter().find(|r| r.kind == HardwareKind::Fans).unwrap();
    assert_eq!(fan.state, HardwareState::Partly);
    assert_eq!(fan.can, "1 of 2 fans can be controlled.");
    assert_eq!(fan.cannot.as_deref(), Some(NO_CPU_REASON));

    let mut partial = base_fans();
    partial.read_only = false;
    partial.can_test = true;
    partial.headers = vec![
        header("cpu_fan", None),
        header("sys_fan1", Some(DID_NOT_PASS_REASON)),
    ];
    partial.test = Some(FanTestStatus {
        phase: FanTestPhase::Done,
        step: 2,
        steps: 2,
        message: None,
        results: vec![
            FanTestHeaderResult { header: "cpu_fan".into(), result: FanTestResult::Passed },
            FanTestHeaderResult { header: "sys_fan1".into(), result: FanTestResult::NoRise },
        ],
        stop: None,
    });
    let report = build_hardware_report(
        &HardwareInput { board: Some(LISTED_BOARD.into()), fans: Some(&partial), ..empty_input() },
        &no_scrub,
    );
    let fan = report.rows.iter().find(|r| r.kind == HardwareKind::Fans).unwrap();
    assert_eq!(fan.state, HardwareState::Partly);
    assert_eq!(fan.can, "1 of 2 fans can be controlled.");

    let mut none_passed_ro = base_fans();
    none_passed_ro.read_only = true;
    none_passed_ro.can_test = true;
    none_passed_ro.headers = vec![header("cpu_fan", Some(DID_NOT_PASS_REASON))];
    none_passed_ro.test = Some(FanTestStatus {
        phase: FanTestPhase::Done,
        step: 1,
        steps: 1,
        message: None,
        results: vec![
            FanTestHeaderResult { header: "cpu_fan".into(), result: FanTestResult::NoRise },
        ],
        stop: None,
    });
    let report = build_hardware_report(
        &HardwareInput {
            board: Some(LISTED_BOARD.into()),
            fans: Some(&none_passed_ro),
            ..empty_input()
        },
        &no_scrub,
    );
    let fan = report.rows.iter().find(|r| r.kind == HardwareKind::Fans).unwrap();
    assert_eq!(fan.state, HardwareState::ReadOnly);
    assert!(fan.can.contains("No fan passed"), "{}", fan.can);

    let mut none_passed_rw = none_passed_ro;
    none_passed_rw.read_only = false;
    let report = build_hardware_report(
        &HardwareInput {
            board: Some(LISTED_BOARD.into()),
            fans: Some(&none_passed_rw),
            ..empty_input()
        },
        &no_scrub,
    );
    let fan = report.rows.iter().find(|r| r.kind == HardwareKind::Fans).unwrap();
    assert_eq!(fan.state, HardwareState::ReadOnly);
    assert!(fan.can.contains("No fan passed"), "{}", fan.can);
}

fn fan_row(board: &str, headers: Vec<FanHeaderStatus>, name: &str) -> canvas_proto::hardware::HardwareRow {
    let mut fans = base_fans();
    fans.headers = headers;
    let report = build_hardware_report(
        &HardwareInput { board: Some(board.into()), fans: Some(&fans), ..empty_input() },
        &no_scrub,
    );
    report
        .rows
        .into_iter()
        .find(|r| r.kind == HardwareKind::Fans && (r.name == "Graphics fans") == (name == "Graphics fans"))
        .unwrap()
}

/// A fan safety handed back is on BIOS, so it is never counted as controlled: on the confirmed
/// board, on a listed one, and on a graphics card.
#[test]
fn a_fan_handed_back_for_safety_is_not_counted_as_controlled() {
    let lost = Some("the sensor was lost");
    for board in [OWNER_BOARD, LISTED_BOARD] {
        let one = fan_row(board, vec![header("cpu_fan", None), header("sys_fan1", lost)], "board");
        assert_eq!(one.state, HardwareState::Partly, "{board}");
        assert_eq!(one.can, "1 of 2 fans can be controlled.", "{board}");
        assert_eq!(one.cannot.as_deref(), Some("The sensor was lost."), "{board}");

        let all = fan_row(board, vec![header("cpu_fan", lost), header("sys_fan1", lost)], "board");
        assert_eq!(all.state, HardwareState::ReadOnly, "{board}");
        assert_eq!(all.can, "Speeds shown.", "{board}");
        assert_eq!(all.cannot.as_deref(), Some("The sensor was lost."), "{board}");
    }

    let gpu = |n: usize, reason| header(&format!("{GPU_FAN_HEADER_PREFIX}{n}"), reason);
    let one = fan_row(OWNER_BOARD, vec![gpu(1, None), gpu(2, lost)], "Graphics fans");
    assert_eq!(one.state, HardwareState::Partly);
    assert_eq!(one.can, "1 of 2 fans can be controlled (NVIDIA only).");
    let all = fan_row(OWNER_BOARD, vec![gpu(1, lost)], "Graphics fans");
    assert_eq!(all.state, HardwareState::ReadOnly);
    assert_eq!(all.cannot.as_deref(), Some("The sensor was lost."));
}

/// Safe start leaves every fan on BIOS, whatever reason a header still carries from before.
#[test]
fn safe_start_controls_no_fan() {
    let mut fans = base_fans();
    fans.headers = vec![
        header("cpu_fan", Some("holding CPU under 75 \u{b0}C")),
        header("sys_fan1", None),
        header(&format!("{GPU_FAN_HEADER_PREFIX}1"), None),
    ];
    for board in [OWNER_BOARD, LISTED_BOARD] {
        let report = build_hardware_report(
            &HardwareInput {
                board: Some(board.into()),
                fans: Some(&fans),
                safe_start: true,
                ..empty_input()
            },
            &no_scrub,
        );
        let rows: Vec<_> = report.rows.iter().filter(|r| r.kind == HardwareKind::Fans).collect();
        assert_eq!(rows.len(), 2, "{board}");
        for row in rows {
            assert_eq!(row.state, HardwareState::ReadOnly, "{board}");
            assert_eq!(row.cannot.as_deref(), Some("Safe start is on, so canvas-rgb controls no fans."));
        }
    }
}

/// A tach-only fan has no control at all, so it is in no count.
#[test]
fn a_tach_only_fan_is_not_counted() {
    let mut tach = header("pump_fan2", None);
    tach.label = "Pump fan 2 (tach only)".into();
    let row = fan_row(LISTED_BOARD, vec![header("cpu_fan", None), tach.clone()], "board");
    assert_eq!(row.state, HardwareState::Works);
    assert_eq!(row.can, "1 fan can be controlled.");

    let row = fan_row(LISTED_BOARD, vec![header("cpu_fan", Some(NO_CPU_REASON)), tach], "board");
    assert_eq!(row.state, HardwareState::ReadOnly);
    assert_eq!(row.cannot.as_deref(), Some(NO_CPU_REASON));
}

/// The service joins its own sentence and the error when a handback fails.
#[test]
fn a_failed_handback_reads_as_one_sentence() {
    let mut stuck = header("cpu_fan", None);
    stuck.on_bios = false;
    stuck.override_reason = Some(format!("{NO_CPU_REASON}; could not return to BIOS: busy"));
    let row = fan_row(LISTED_BOARD, vec![stuck, header("sys_fan1", None)], "board");
    assert_eq!(row.state, HardwareState::Partly);
    let why = row.cannot.unwrap();
    assert!(!why.contains(".;"), "{why}");
    assert!(why.ends_with("could not return to BIOS: busy."), "{why}");
}

/// The hot limit also writes a reason, on a fan canvas-rgb is driving: that fan is controlled.
/// One that could not go back to BIOS is not, though it is not on BIOS either.
#[test]
fn a_fan_the_hot_limit_speeds_up_still_counts_as_controlled_and_a_stuck_one_does_not() {
    let mut hot = header("cpu_fan", Some("above the hot limit"));
    hot.on_bios = false;
    let row = fan_row(OWNER_BOARD, vec![hot, header("sys_fan1", None)], "board");
    assert_eq!(row.state, HardwareState::Works);
    assert_eq!(row.cannot, None);

    let mut stuck = header("cpu_fan", Some("could not return to BIOS yet; trying again"));
    stuck.on_bios = false;
    let row = fan_row(OWNER_BOARD, vec![stuck, header("sys_fan1", None)], "board");
    assert_eq!(row.state, HardwareState::Partly);
    assert_eq!(row.cannot.as_deref(), Some("Could not return to BIOS yet; trying again."));
}

#[test]
fn unlisted_board_read_only_and_not_read_only_never_claim_works() {
    let mut fans = base_fans();
    fans.read_only = true;
    fans.headers = vec![header("cpu_fan", Some(UNLISTED_REASON))];
    let report = build_hardware_report(
        &HardwareInput { board: Some(UNLISTED_BOARD.into()), fans: Some(&fans), ..empty_input() },
        &no_scrub,
    );
    let fan = report.rows.iter().find(|r| r.kind == HardwareKind::Fans).unwrap();
    assert_eq!(fan.state, HardwareState::ReadOnly);
    assert_eq!(fan.cannot.as_deref(), Some(UNLISTED_REASON));

    let mut writable = base_fans();
    writable.read_only = false;
    let report = build_hardware_report(
        &HardwareInput { board: Some(UNLISTED_BOARD.into()), fans: Some(&writable), ..empty_input() },
        &no_scrub,
    );
    let fan = report.rows.iter().find(|r| r.kind == HardwareKind::Fans).unwrap();
    assert_eq!(fan.state, HardwareState::Unknown);
    assert_eq!(fan.cannot.as_deref(), Some("This motherboard is not on the supported list."));

    let report = build_hardware_report(
        &HardwareInput { board: None, fans: Some(&writable), ..empty_input() },
        &no_scrub,
    );
    let fan = report.rows.iter().find(|r| r.kind == HardwareKind::Fans).unwrap();
    assert_eq!(fan.state, HardwareState::Unknown);
    assert_eq!(fan.cannot.as_deref(), Some("Motherboard name could not be read."));
}

#[test]
fn connected_light_with_zero_leds_is_unknown() {
    let devices = vec![DeviceInfo {
        id: DeviceId("openrgb:empty".into()),
        name: "Empty Controller".into(),
        vendor: "Test".into(),
        kind: DeviceKind::LedStrip,
        adapter: "openrgb".into(),
        adapter_index: 0,
        serial: String::new(),
        location: String::new(),
        zones: vec![ZoneInfo {
            index: 0,
            name: "Main".into(),
            kind: ZoneKind::Linear,
            led_count: 0,
            min_leds: 0,
            max_leds: 10,
            resizable: false,
        }],
        connected: true,
    }];
    let report = build_hardware_report(
        &HardwareInput { devices: &devices, ..empty_input() },
        &no_scrub,
    );
    let light = report.rows.iter().find(|r| r.name == "Empty Controller").unwrap();
    assert_eq!(light.state, HardwareState::Unknown);
    assert_eq!(light.can, "Connected, no LEDs reported.");
}

#[test]
fn untested_drivers_listing_error_shows_an_unknown_row() {
    let report = build_hardware_report(
        &HardwareInput { drivers_error: true, ..empty_input() },
        &no_scrub,
    );
    let row = report.rows.iter().find(|r| r.name == "Untested drivers").unwrap();
    assert_eq!(row.kind, HardwareKind::Lights);
    assert_eq!(row.state, HardwareState::Unknown);
    assert_eq!(row.can, "Could not list untested drivers right now.");
}

#[test]
fn diag_checks_run_only_when_a_row_needs_a_sentence() {
    let healthy = base_fans();
    assert!(!needs_diag_checks(LinkState::Connected, true, Some(&healthy)));
    assert!(!needs_diag_checks(LinkState::Connecting, true, Some(&healthy)));
    assert!(!needs_diag_checks(LinkState::Connected, true, None));

    let mut no_chip = base_fans();
    no_chip.chip = None;
    no_chip.chip_problem = Some(ChipProblem::ChipNotFound);
    assert!(!needs_diag_checks(LinkState::Connected, true, Some(&no_chip)));

    assert!(needs_diag_checks(LinkState::Down, true, Some(&healthy)));
    assert!(needs_diag_checks(LinkState::Connected, false, Some(&healthy)));

    let mut no_pawnio = base_fans();
    no_pawnio.chip = None;
    no_pawnio.chip_problem = Some(ChipProblem::PawnIoUnavailable);
    assert!(needs_diag_checks(LinkState::Connected, true, Some(&no_pawnio)));
}

#[test]
fn no_fan_chip_and_no_pawnio_cannot_be_controlled() {
    let mut no_chip = base_fans();
    no_chip.chip = None;
    no_chip.chip_problem = Some(ChipProblem::ChipNotFound);
    no_chip.headers = Vec::new();
    let report = build_hardware_report(
        &HardwareInput { board: Some(UNLISTED_BOARD.into()), fans: Some(&no_chip), ..empty_input() },
        &no_scrub,
    );
    let fan = report.rows.iter().find(|r| r.kind == HardwareKind::Fans).unwrap();
    assert_eq!(fan.state, HardwareState::NotControlled);
    assert!(fan.can.contains("No supported fan chip"));

    let mut no_pawnio = base_fans();
    no_pawnio.chip = None;
    no_pawnio.chip_problem = Some(ChipProblem::PawnIoUnavailable);
    no_pawnio.headers = Vec::new();
    let report = build_hardware_report(
        &HardwareInput { board: Some(OWNER_BOARD.into()), fans: Some(&no_pawnio), ..empty_input() },
        &no_scrub,
    );
    let fan = report.rows.iter().find(|r| r.kind == HardwareKind::Fans).unwrap();
    assert_eq!(fan.state, HardwareState::NotControlled);
    assert!(fan.cannot.as_deref().unwrap_or("").contains("PawnIO"));
}

#[test]
fn unreadable_cpu_temperature_reports_partly_or_not_controlled() {
    let mut partial = base_fans();
    partial.temps = vec![
        TempReading { source: TempSource::Cpu, label: "CPU".into(), celsius: None },
        TempReading { source: TempSource::Gpu, label: "GPU".into(), celsius: Some(42.0) },
    ];
    let report = build_hardware_report(
        &HardwareInput { fans: Some(&partial), ..empty_input() },
        &no_scrub,
    );
    let temp = report.rows.iter().find(|r| r.kind == HardwareKind::Temperatures).unwrap();
    assert_eq!(temp.state, HardwareState::Partly);
    assert_eq!(temp.cannot.as_deref(), Some("CPU temperature is not readable."));

    let mut none = base_fans();
    none.temps = vec![TempReading { source: TempSource::Cpu, label: "CPU".into(), celsius: None }];
    let report = build_hardware_report(
        &HardwareInput { fans: Some(&none), ..empty_input() },
        &no_scrub,
    );
    let temp = report.rows.iter().find(|r| r.kind == HardwareKind::Temperatures).unwrap();
    assert_eq!(temp.state, HardwareState::NotControlled);
    assert_eq!(temp.can, "CPU temperature is not readable.");
}

#[test]
fn pad_on_receiver_or_cable_idle_and_bluetooth_never_leaks_identifiers() {
    let rw = PeripheralAccess { reads: true, writes: true, extra: Default::default() };

    let over_receiver = vec![(pad_info(true, Some(ConnectionKind::ReceiverOrCable)), rw.clone())];
    let report = build_hardware_report(
        &HardwareInput { peripherals: &over_receiver, ..empty_input() },
        &no_scrub,
    );
    let json = serde_json::to_string(&report).unwrap();
    assert!(!json.contains("PAD-SERIAL-XYZ"));
    assert!(!json.contains("AA:BB:CC:DD:EE:FF"));
    let row = report.rows.iter().find(|r| r.kind == HardwareKind::Controller).unwrap();
    assert_eq!(row.state, HardwareState::Works);
    assert!(row.can.contains("2.4G receiver or cable"), "{}", row.can);

    let idle = vec![(pad_info(true, Some(ConnectionKind::Receiver)), rw.clone())];
    let report = build_hardware_report(
        &HardwareInput { peripherals: &idle, ..empty_input() },
        &no_scrub,
    );
    let row = report.rows.iter().find(|r| r.kind == HardwareKind::Controller).unwrap();
    assert_eq!(row.state, HardwareState::Unknown);
    assert!(row.can.contains("No controller linked"), "{}", row.can);

    let bt = vec![(pad_info(true, Some(ConnectionKind::Bluetooth)), rw)];
    let report = build_hardware_report(
        &HardwareInput { peripherals: &bt, ..empty_input() },
        &no_scrub,
    );
    let row = report.rows.iter().find(|r| r.kind == HardwareKind::Controller).unwrap();
    assert_eq!(row.state, HardwareState::Partly);
    assert!(row.can.contains("Bluetooth"), "{}", row.can);
    assert!(row.cannot.as_deref().unwrap_or("").contains("receiver or a cable"));
}

#[test]
fn untested_driver_off_is_not_controlled() {
    let drivers = vec![UntestedDriverInfo {
        id: "demo-strip".into(),
        name: "Demo Strip".into(),
        vendor: "Demo".into(),
        vid: 0x1234,
        pid: 0x5678,
        release: 0x0100,
        on: false,
        waiting: false,
        changed_from_release: None,
        tested: false,
        blocked_reason: None,
        last_error: None,
    }];
    let report = build_hardware_report(
        &HardwareInput { drivers: &drivers, ..empty_input() },
        &no_scrub,
    );
    let row = report.rows.iter().find(|r| r.name == "Demo Strip").unwrap();
    assert_eq!(row.state, HardwareState::NotControlled);
    assert!(row.can.contains("switched off"), "{}", row.can);
    assert!(row.cannot.as_deref().unwrap_or("").contains("Nobody has tested"), "{:?}", row.cannot);

    // A release someone did test is never called untested, on or off.
    let mut tested = drivers[0].clone();
    tested.tested = true;
    let mut changed = drivers[0].clone();
    changed.changed_from_release = Some(0x0099);
    let mut on = drivers[0].clone();
    on.on = true;
    let mut failed = drivers[0].clone();
    failed.last_error = Some("Could not turn it on".into());
    let mut waiting = drivers[0].clone();
    waiting.waiting = true;
    waiting.last_error = Some("Could not open it".into());
    for (driver, can, cannot) in [
        (tested, "Found, switched off.", "Turn it on in Devices to use it."),
        (changed, "Found, switched off.", "Its firmware changed, so it turned off. Turn it on again in Devices."),
        (failed, "Found, switched off.", "Could not turn it on"),
        (waiting, "Switched on, but not running right now.", "Could not open it"),
        (
            on,
            "On. Only changes forgotten when you unplug it are allowed.",
            "Not confirmed on real hardware yet.",
        ),
    ] {
        let one = [driver];
        let report = build_hardware_report(&HardwareInput { drivers: &one, ..empty_input() }, &no_scrub);
        let row = report.rows.iter().find(|r| r.name == "Demo Strip").unwrap();
        assert_eq!(row.can, can);
        assert_eq!(row.cannot.as_deref(), Some(cannot));
    }
}

#[test]
fn nothing_found_at_all_and_service_stopped_and_openrgb_down_are_unknown() {
    let report = build_hardware_report(
        &HardwareInput { service_up: false, openrgb: LinkState::Down, ..empty_input() },
        &no_scrub,
    );
    let light = report.rows.iter().find(|r| r.kind == HardwareKind::Lights).unwrap();
    assert_eq!(light.state, HardwareState::Unknown);
    assert!(light.can.contains("OpenRGB is not answering"));

    let fan = report.rows.iter().find(|r| r.kind == HardwareKind::Fans).unwrap();
    assert_eq!(fan.state, HardwareState::Unknown);
    assert!(fan.can.contains("background service is not answering"));

    let temp = report.rows.iter().find(|r| r.kind == HardwareKind::Temperatures).unwrap();
    assert_eq!(temp.state, HardwareState::Unknown);
    assert!(temp.can.contains("background service is not answering"));

    let all_text = serde_json::to_string(&report).unwrap();
    assert!(!all_text.to_ascii_lowercase().contains("daemon"), "{all_text}");
    assert!(!all_text.to_ascii_lowercase().contains("not found"), "{all_text}");
}

#[test]
fn display_blocked_by_vendor_and_long_hostile_name_are_sanitized() {
    let long = format!("Alpha\u{200B}\u{202E}\u{0007} {}", "X".repeat(200));
    let displays = vec![DisplayHardware {
        name: long,
        saved: true,
        connected: false,
        blocked_by: Some("ZEUS CAST".into()),
    }];
    let report = build_hardware_report(
        &HardwareInput { displays: &displays, ..empty_input() },
        &no_scrub,
    );
    let row = report.rows.iter().find(|r| r.kind == HardwareKind::Display).unwrap();
    assert_eq!(row.state, HardwareState::NotControlled);
    assert!(row.name.chars().count() <= canvas_proto::text::DEVICE_NAME_MAX);
    assert!(!row.name.contains('\u{202E}'));
    assert!(!row.name.contains('\u{200B}'));
    assert!(!row.name.contains('\u{0007}'));
    assert!(row.cannot.as_deref().unwrap_or("").contains("ZEUS CAST"));
}

fn build_app() -> Arc<App> {
    let engine = Arc::new(FakeEngine::default());
    let adapter = FakeAdapter::default();
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let home = std::env::temp_dir().join(format!(
        "canvas-rgb-hw-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let _ = std::fs::create_dir_all(&home);
    let mut app = App::new(
        canvas_daemon::storage::Store::at(&home),
        engine,
        Box::new(adapter),
        TOKEN.to_string(),
        "0.26.0".to_string(),
        tx,
    );
    app.inputs = Arc::new(canvas_daemon::capture::DaemonInputs::disabled());
    app.hid_listing = Arc::new(canvas_adapters::inventory::FakeHidListing::default());
    Arc::new(app)
}

async fn get_hardware(app: &Arc<App>) -> HardwareReport {
    let router = api::router(Arc::clone(app));
    let req = Request::builder()
        .method("GET")
        .uri(routes::HARDWARE)
        .header("host", "127.0.0.1:9430")
        .header("authorization", format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .unwrap();
    let resp = router.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK, "expected 200 from GET {}", routes::HARDWARE);
    let bytes = axum::body::to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).expect("valid HardwareReport JSON")
}

#[tokio::test]
async fn hardware_route_answers_with_valid_report_and_no_secrets() {
    let app = build_app();
    *app.openrgb.write().await = LinkState::Connected;
    app.devices.write().await.push(DeviceInfo {
        id: DeviceId("openrgb:SERIAL-SECRET-999".into()),
        name: "Case\u{202E} Strip\u{1B}[2J".into(),
        vendor: "Test".into(),
        kind: DeviceKind::LedStrip,
        adapter: "openrgb".into(),
        adapter_index: 0,
        serial: "SERIAL-SECRET-999".into(),
        location: "ble:AA:BB:CC:DD:EE:FF".into(),
        zones: vec![ZoneInfo {
            index: 0,
            name: "Main".into(),
            kind: ZoneKind::Linear,
            led_count: 10,
            min_leds: 1,
            max_leds: 100,
            resizable: true,
        }],
        connected: true,
    });
    app.service_down_ms.store(0, Ordering::SeqCst);
    *app.fans.write().await = Some(base_fans());

    let report = get_hardware(&app).await;
    let json = serde_json::to_string(&report).unwrap();
    assert!(!json.contains("SERIAL-SECRET-999"), "{json}");
    assert!(!json.contains("AA:BB:CC:DD:EE:FF"), "{json}");
    assert!(!json.contains('\u{202E}'), "{json}");
    assert!(!json.contains('\u{1B}'), "{json}");
    let light = report.rows.iter().find(|r| r.kind == HardwareKind::Lights).unwrap();
    assert_eq!(light.state, HardwareState::Works);
    assert_eq!(light.name, "Case Strip [2J");
}
