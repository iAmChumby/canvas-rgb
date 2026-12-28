//! `GET /api/v1/hardware` (#1186): one list of what canvas-rgb found on this PC and what it can
//! control.
//!
//! Built strictly from state the daemon already holds and read-only helpers the other pages use:
//! - Fan board class from `canvas_proto::fan_boards::board_class` (#1145)
//! - Fan and temperature states from `App::fans` (`FansStatus`)
//! - Peripheral connection states and abilities from `PeripheralInfo` (#1155)
//! - Untested drivers from `App::untested` (`UntestedDriverInfo`, #1168)
//! - Service, OpenRGB, and PawnIO check sentences from `canvas_diag::diagnose` (#1126)
//! - Device names from device listings, cleaned with `canvas_proto::text::device_name` and scrubbed
//!
//! Opens no device, starts no scan, and writes nothing. Never includes serial numbers, raw device
//! paths, or Bluetooth addresses.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use axum::extract::State;
use axum::Json;
use canvas_diag::diagnose::{self, DaemonFacts, FanFacts};
use canvas_proto::api::{CheckId, CheckResult, LinkState, ProblemKind};
use canvas_proto::device::{DeviceInfo, DeviceKind, UntestedDriverInfo};
use canvas_proto::fan_boards::{board_class, BoardClass};
use canvas_proto::fans::{
    ChipProblem, FanHeaderStatus, FanTestPhase, FanTestResult, FansStatus, TempSource,
    DID_NOT_PASS_REASON, GPU_FAN_HEADER_PREFIX, RUN_TEST_REASON, UNLISTED_REASON,
};
use canvas_proto::hardware::{HardwareKind, HardwareReport, HardwareRow, HardwareState};
use canvas_proto::peripheral::{BatteryKind, PeripheralAccess, PeripheralInfo, PeripheralKind};

use crate::state::App;

/// Display state read from `DisplayHub::runtime` and saved configs, without serials or ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayHardware {
    pub name: String,
    pub saved: bool,
    pub connected: bool,
    pub blocked_by: Option<String>,
}

/// Everything needed to build a [`HardwareReport`] purely in memory.
pub struct HardwareInput<'a> {
    pub board: Option<String>,
    pub service_up: bool,
    pub openrgb: LinkState,
    pub devices: &'a [DeviceInfo],
    pub fans: Option<&'a FansStatus>,
    pub peripherals: &'a [(PeripheralInfo, PeripheralAccess)],
    pub drivers: &'a [UntestedDriverInfo],
    pub drivers_error: bool,
    pub displays: &'a [DisplayHardware],
    pub diag_checks: &'a [CheckResult],
    /// Safe start is on: the background service writes to no fan (#577).
    pub safe_start: bool,
}

/// Cleans a name that came from hardware or outside text: removes control, invisible and
/// right-to-left characters, strips device-id tokens, scrubs private values, and caps length.
pub fn clean_device_name(raw: &str, scrub: &dyn Fn(&str) -> String) -> String {
    let stripped = canvas_proto::text::device_name(raw);
    let no_ids = canvas_diag::scrub::scrub_device_ids(&stripped);
    canvas_proto::text::device_name(&scrub(&no_ids))
}

/// Cleans a motherboard name without treating a colon as a device-id token.
pub fn clean_board_name(raw: &str, scrub: &dyn Fn(&str) -> String) -> String {
    let stripped = canvas_proto::text::device_name(raw);
    canvas_proto::text::device_name(&scrub(&stripped))
}

fn check_summary(checks: &[CheckResult], id: CheckId) -> Option<String> {
    checks
        .iter()
        .find(|c| c.id == id)
        .map(|c| c.summary.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn fan_count(count: usize) -> String {
    if count == 1 {
        "1 fan".to_string()
    } else {
        format!("{count} fans")
    }
}

fn is_locked_header(header: &FanHeaderStatus) -> bool {
    matches!(
        header.override_reason.as_deref(),
        Some(RUN_TEST_REASON | DID_NOT_PASS_REASON | UNLISTED_REASON)
    )
}

/// `true` when canvas-rgb does not control this fan now, although fans may be written: it is on
/// BIOS (or the card's own control) for a reason, or stuck on its way back there. A reason alone
/// is not enough: the hot limit writes one on a fan it is speeding up.
fn is_held(header: &FanHeaderStatus) -> bool {
    header.override_reason.as_deref().is_some_and(|r| {
        !r.trim().is_empty() && (header.on_bios || r.contains("could not return to BIOS"))
    })
}

/// A header with a speed and no control, as the background service labels it.
fn is_tach_only(header: &FanHeaderStatus) -> bool {
    header.label.ends_with("(tach only)")
}

/// A reason from the background service as a sentence: cleaned, a capital first, a stop last.
/// The service joins a sentence of its own and an error with ";", so a stop before it goes.
fn sentence(raw: &str, scrub: &dyn Fn(&str) -> String) -> Option<String> {
    let text = clean_board_name(&raw.replace(".;", ";"), scrub);
    let mut chars = text.trim().trim_end_matches('.').chars();
    let first = chars.next()?;
    Some(format!("{}{}.", first.to_uppercase(), chars.as_str()))
}

/// What to say about fans that may be written, by how many of them really are controlled now.
fn controlled(
    headers: &[&FanHeaderStatus],
    all: String,
    suffix: &str,
    safe_start: bool,
    scrub: &dyn Fn(&str) -> String,
) -> (HardwareState, String, Option<String>) {
    if safe_start {
        return (
            HardwareState::ReadOnly,
            format!("Speeds shown{suffix}."),
            Some("Safe start is on, so canvas-rgb controls no fans.".to_string()),
        );
    }
    let held = headers.iter().filter(|h| is_held(h)).count();
    if held == 0 {
        return (HardwareState::Works, all, None);
    }
    // A failed or missing fan test has its own words; any other reason is said as it is.
    let why = headers
        .iter()
        .filter(|h| is_held(h) && !is_locked_header(h))
        .find_map(|h| sentence(h.override_reason.as_deref()?, scrub));
    if held < headers.len() {
        return (
            HardwareState::Partly,
            format!("{} of {} can be controlled{suffix}.", headers.len() - held, fan_count(headers.len())),
            why.or_else(|| Some("The rest stay with your BIOS.".to_string())),
        );
    }
    match why {
        Some(why) => (HardwareState::ReadOnly, format!("Speeds shown{suffix}."), Some(why)),
        None => (
            HardwareState::ReadOnly,
            "Speeds shown. No fan passed the test.".to_string(),
            Some("Your BIOS controls them all. Run the fan test to try again.".to_string()),
        ),
    }
}

fn join_names(names: &[&str]) -> String {
    match names.split_last() {
        None => String::new(),
        Some((last, [])) => (*last).to_string(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

fn light_rows(input: &HardwareInput<'_>, scrub: &dyn Fn(&str) -> String, rows: &mut Vec<HardwareRow>) {
    if input.openrgb == LinkState::Down {
        rows.push(HardwareRow {
            kind: HardwareKind::Lights,
            name: "OpenRGB lights".into(),
            state: HardwareState::Unknown,
            can: "OpenRGB is not answering right now.".into(),
            cannot: check_summary(input.diag_checks, CheckId::Openrgb)
                .or_else(|| Some("Restart your PC if it stays like this.".into())),
        });
    }

    let mut light_count = 0usize;
    for device in input.devices {
        // Untested drivers get their own richer row from `input.drivers` below.
        if device.adapter.starts_with("untested:") || device.id.0.starts_with("untested:") {
            continue;
        }
        light_count += 1;
        let kind = if device.kind == DeviceKind::Keyboard {
            HardwareKind::Keyboard
        } else {
            HardwareKind::Lights
        };
        let raw_name = if device.name.trim().is_empty() {
            "Light device"
        } else {
            device.name.as_str()
        };
        let name = clean_device_name(raw_name, scrub);
        let leds = device.led_count();
        let (state, can) = if device.connected {
            match leds {
                0 => (HardwareState::Unknown, "Connected, no LEDs reported.".to_string()),
                1 => (HardwareState::Works, "1 LED controlled.".to_string()),
                n => (HardwareState::Works, format!("{n} LEDs controlled.")),
            }
        } else {
            (HardwareState::Unknown, "Not connected right now.".to_string())
        };
        rows.push(HardwareRow {
            kind,
            name: if name.is_empty() { "Light device".into() } else { name },
            state,
            can,
            cannot: None,
        });
    }

    if light_count == 0 && input.openrgb == LinkState::Connecting {
        rows.push(HardwareRow {
            kind: HardwareKind::Lights,
            name: "OpenRGB lights".into(),
            state: HardwareState::Unknown,
            can: "Still connecting to OpenRGB.".into(),
            cannot: None,
        });
    }

    for driver in input.drivers {
        let name = clean_device_name(&driver.name, scrub);
        let name = if name.is_empty() { "Untested device".into() } else { name };
        let (state, can, cannot) = if driver.on && driver.tested {
            (
                HardwareState::Works,
                "Driver is on.".to_string(),
                driver.last_error.clone().map(|e| clean_device_name(&e, scrub)),
            )
        } else if driver.on {
            (
                HardwareState::Partly,
                "On. Only changes forgotten when you unplug it are allowed.".to_string(),
                driver
                    .last_error
                    .clone()
                    .or_else(|| driver.blocked_reason.clone())
                    .map(|e| clean_device_name(&e, scrub))
                    .or_else(|| Some("Not confirmed on real hardware yet.".into())),
            )
        } else if driver.waiting {
            (
                HardwareState::Unknown,
                "Switched on, but not running right now.".to_string(),
                driver
                    .blocked_reason
                    .clone()
                    .or_else(|| driver.last_error.clone())
                    .map(|e| clean_device_name(&e, scrub)),
            )
        } else {
            (
                HardwareState::NotControlled,
                "Found, switched off.".to_string(),
                driver
                    .blocked_reason
                    .clone()
                    .or_else(|| driver.last_error.clone())
                    .map(|e| clean_device_name(&e, scrub))
                    .or_else(|| {
                        let why = if driver.changed_from_release.is_some() {
                            "Its firmware changed, so it turned off. Turn it on again in Devices."
                        } else if driver.tested {
                            "Turn it on in Devices to use it."
                        } else {
                            "Nobody has tested this driver yet. Turn it on in Devices to try it."
                        };
                        Some(why.into())
                    }),
            )
        };
        rows.push(HardwareRow { kind: HardwareKind::Lights, name, state, can, cannot });
    }

    if input.drivers_error {
        rows.push(HardwareRow {
            kind: HardwareKind::Lights,
            name: "Untested drivers".into(),
            state: HardwareState::Unknown,
            can: "Could not list untested drivers right now.".into(),
            cannot: None,
        });
    }
}

fn fan_rows(
    input: &HardwareInput<'_>,
    board_clean: Option<&str>,
    scrub: &dyn Fn(&str) -> String,
    rows: &mut Vec<HardwareRow>,
) {
    let board_name = board_clean.unwrap_or("Motherboard").to_string();

    if !input.service_up {
        rows.push(HardwareRow {
            kind: HardwareKind::Fans,
            name: board_name,
            state: HardwareState::Unknown,
            can: "The background service is not answering.".into(),
            cannot: check_summary(input.diag_checks, CheckId::Service)
                .or_else(|| Some("Restart your PC if it stays stopped.".into())),
        });
        return;
    }

    let Some(fans) = input.fans else {
        rows.push(HardwareRow {
            kind: HardwareKind::Fans,
            name: board_name,
            state: HardwareState::Unknown,
            can: "Waiting for the background service to report fans.".into(),
            cannot: None,
        });
        return;
    };

    let mb_headers: Vec<&FanHeaderStatus> = fans
        .headers
        .iter()
        .filter(|h| h.available && !is_tach_only(h) && !h.id.starts_with(GPU_FAN_HEADER_PREFIX))
        .collect();
    let gpu_headers: Vec<&FanHeaderStatus> = fans
        .headers
        .iter()
        .filter(|h| h.available && h.id.starts_with(GPU_FAN_HEADER_PREFIX))
        .collect();

    if !fans.chip_checked {
        rows.push(HardwareRow {
            kind: HardwareKind::Fans,
            name: board_name,
            state: HardwareState::Unknown,
            can: "The background service has not checked the fan chip yet.".into(),
            cannot: None,
        });
    } else if fans.chip_problem == Some(ChipProblem::PawnIoUnavailable) {
        rows.push(HardwareRow {
            kind: HardwareKind::Fans,
            name: board_name,
            state: HardwareState::NotControlled,
            can: "Motherboard fans cannot be read or controlled.".into(),
            cannot: Some(
                check_summary(input.diag_checks, CheckId::Pawnio)
                    .unwrap_or_else(|| "Install PawnIO, then restart your PC.".into()),
            ),
        });
    } else if fans.chip_problem == Some(ChipProblem::ChipNotFound) {
        rows.push(HardwareRow {
            kind: HardwareKind::Fans,
            name: board_name,
            state: HardwareState::NotControlled,
            can: "No supported fan chip was found on this motherboard.".into(),
            cannot: Some("Your BIOS controls these fans.".into()),
        });
    } else if fans.chip.is_none() {
        rows.push(HardwareRow {
            kind: HardwareKind::Fans,
            name: board_name,
            state: HardwareState::Unknown,
            can: "The background service did not report a fan chip.".into(),
            cannot: None,
        });
    } else {
        let class = board_class(input.board.as_deref());
        let (state, can, cannot) = match class {
            BoardClass::Owner if fans.read_only => {
                let reason = mb_headers
                    .iter()
                    .filter_map(|h| h.override_reason.as_deref())
                    .map(str::trim)
                    .find(|r| !r.is_empty())
                    .map(str::to_string)
                    .or_else(|| {
                        Some("The background service is keeping fans read only.".to_string())
                    });
                (HardwareState::ReadOnly, "Speeds shown.".to_string(), reason)
            }
            BoardClass::Owner => {
                if mb_headers.is_empty() {
                    (
                        HardwareState::Unknown,
                        "No fan headers reported.".to_string(),
                        None,
                    )
                } else {
                    controlled(&mb_headers, "Speeds shown and fans can be controlled.".to_string(), "", input.safe_start, scrub)
                }
            }
            BoardClass::Listed if fans.read_only => {
                let test_done_none = fans.test.as_ref().is_some_and(|t| {
                    t.phase == FanTestPhase::Done
                        && !t.results.iter().any(|r| r.result == FanTestResult::Passed)
                }) || mb_headers
                    .iter()
                    .any(|h| h.override_reason.as_deref() == Some(DID_NOT_PASS_REASON));
                if test_done_none {
                    (
                        HardwareState::ReadOnly,
                        "Speeds shown. No fan passed the test.".to_string(),
                        Some("Your BIOS controls them all. Run the fan test to try again.".to_string()),
                    )
                } else if mb_headers.is_empty() {
                    (
                        HardwareState::Unknown,
                        "No fan headers reported.".to_string(),
                        None,
                    )
                } else {
                    (
                        HardwareState::ReadOnly,
                        "Speeds shown. Run the fan test to control them.".to_string(),
                        None,
                    )
                }
            }
            BoardClass::Listed => {
                if mb_headers.is_empty() {
                    (
                        HardwareState::Unknown,
                        "No fan headers reported.".to_string(),
                        None,
                    )
                } else {
                    let all = format!("{} can be controlled.", fan_count(mb_headers.len()));
                    controlled(&mb_headers, all, "", input.safe_start, scrub)
                }
            }
            BoardClass::Unlisted if fans.read_only => (
                HardwareState::ReadOnly,
                "Speeds shown.".to_string(),
                Some(UNLISTED_REASON.to_string()),
            ),
            BoardClass::Unlisted => {
                let cannot = if input.board.is_none() {
                    "Motherboard name could not be read."
                } else {
                    "This motherboard is not on the supported list."
                };
                (
                    HardwareState::Unknown,
                    "Speeds shown.".to_string(),
                    Some(cannot.to_string()),
                )
            }
        };
        rows.push(HardwareRow { kind: HardwareKind::Fans, name: board_name, state, can, cannot });
    }

    if !gpu_headers.is_empty() {
        let (state, can, cannot) = if fans.chip_problem.is_some() && fans.gpu_fans_without_board {
            let all = "Controlled by the advanced setting (NVIDIA only).".to_string();
            controlled(&gpu_headers, all, " (NVIDIA only)", input.safe_start, scrub)
        } else if fans.chip_problem.is_some() {
            (
                HardwareState::ReadOnly,
                "Speeds shown (NVIDIA only).".to_string(),
                Some("An advanced setting on the Fans page can control them.".to_string()),
            )
        } else if fans.read_only {
            (
                HardwareState::ReadOnly,
                "Speeds shown (NVIDIA only).".to_string(),
                Some("Your graphics card controls these fans until a motherboard fan passes the test.".to_string()),
            )
        } else {
            let all = "Speeds shown and fans can be controlled (NVIDIA only).".to_string();
            controlled(&gpu_headers, all, " (NVIDIA only)", input.safe_start, scrub)
        };
        rows.push(HardwareRow {
            kind: HardwareKind::Fans,
            name: "Graphics fans".into(),
            state,
            can,
            cannot,
        });
    }
}

fn temp_rows(input: &HardwareInput<'_>, rows: &mut Vec<HardwareRow>) {
    if !input.service_up {
        rows.push(HardwareRow {
            kind: HardwareKind::Temperatures,
            name: "Temperatures".into(),
            state: HardwareState::Unknown,
            can: "The background service is not answering.".into(),
            cannot: None,
        });
        return;
    }

    let Some(fans) = input.fans else {
        rows.push(HardwareRow {
            kind: HardwareKind::Temperatures,
            name: "Temperatures".into(),
            state: HardwareState::Unknown,
            can: "Waiting for the background service to report temperatures.".into(),
            cannot: None,
        });
        return;
    };

    let cpu_reading = fans.temps.iter().find(|t| t.source == TempSource::Cpu);
    let gpu_readable = fans
        .temps
        .iter()
        .any(|t| t.source == TempSource::Gpu && t.celsius.is_some());
    let board_readable = fans
        .temps
        .iter()
        .any(|t| matches!(t.source, TempSource::Board(_)) && t.celsius.is_some());
    let cpu_readable = cpu_reading.is_some_and(|t| t.celsius.is_some());

    let mut readable = Vec::new();
    if cpu_readable {
        readable.push("CPU");
    }
    if gpu_readable {
        readable.push("GPU");
    }
    if board_readable {
        readable.push("board");
    }

    let (state, can, cannot) = if readable.is_empty() {
        (
            HardwareState::NotControlled,
            "CPU temperature is not readable.".to_string(),
            Some("No temperature sensors are answering.".to_string()),
        )
    } else if !cpu_readable {
        (
            HardwareState::Partly,
            format!("{} shown.", join_names(&readable)),
            Some("CPU temperature is not readable.".to_string()),
        )
    } else {
        let mut missing = Vec::new();
        if fans
            .temps
            .iter()
            .any(|t| t.source == TempSource::Gpu && t.celsius.is_none())
        {
            missing.push("GPU");
        }
        if fans
            .temps
            .iter()
            .any(|t| matches!(t.source, TempSource::Board(_)) && t.celsius.is_none())
        {
            missing.push("board");
        }
        if missing.is_empty() {
            (
                HardwareState::Works,
                format!("{} shown.", join_names(&readable)),
                None,
            )
        } else {
            (
                HardwareState::Partly,
                format!("{} shown.", join_names(&readable)),
                Some(format!("{} not readable.", join_names(&missing))),
            )
        }
    };

    rows.push(HardwareRow {
        kind: HardwareKind::Temperatures,
        name: "Temperatures".into(),
        state,
        can,
        cannot,
    });
}

fn peripheral_rows(
    input: &HardwareInput<'_>,
    scrub: &dyn Fn(&str) -> String,
    rows: &mut Vec<HardwareRow>,
) {
    for (info, access) in input.peripherals {
        let kind = match info.kind {
            PeripheralKind::Mouse => HardwareKind::Mouse,
            PeripheralKind::GameController => HardwareKind::Controller,
            PeripheralKind::Keyboard => HardwareKind::Keyboard,
        };
        let raw_name = if info.name.trim().is_empty() {
            match info.kind {
                PeripheralKind::Mouse => "Mouse",
                PeripheralKind::GameController => "Game controller",
                PeripheralKind::Keyboard => "Keyboard",
            }
        } else {
            info.name.as_str()
        };
        let name = clean_device_name(raw_name, scrub);
        let name = if name.is_empty() { "Peripheral".into() } else { name };

        if !info.connected {
            rows.push(HardwareRow {
                kind,
                name,
                state: HardwareState::Unknown,
                can: "Not connected right now.".into(),
                cannot: access.reads.then(|| "Last read settings are kept.".into()),
            });
            continue;
        }

        let conn_label = info.connection.map(|c| c.label());
        let ability = info
            .connection
            .and_then(|c| info.connections.iter().find(|a| a.kind == c));

        let (state, can, cannot) = match ability {
            Some(a) if !a.supported => (
                HardwareState::NotControlled,
                match conn_label {
                    Some(label) => format!("Connected over {label}."),
                    None => "Connected.".to_string(),
                },
                Some("Not supported yet.".to_string()),
            ),
            Some(a) if a.read_settings && a.change_settings => {
                let prefix = match conn_label {
                    Some(label) => format!("Connected over {label}. "),
                    None => String::new(),
                };
                if access.reads && access.writes {
                    (
                        HardwareState::Works,
                        format!("{prefix}Settings can be read and changed."),
                        None,
                    )
                } else if access.reads {
                    (
                        HardwareState::ReadOnly,
                        format!("{prefix}Settings can be read."),
                        Some("Turn on writes on the Mouse and Controller page to change settings.".to_string()),
                    )
                } else {
                    (
                        HardwareState::Partly,
                        format!("{prefix}Ready once you turn on reads."),
                        Some("Reads are off for this device.".to_string()),
                    )
                }
            }
            Some(a) => {
                let mut shown = Vec::new();
                if a.buttons_sticks {
                    shown.push("buttons and sticks");
                }
                match a.battery {
                    BatteryKind::Exact => shown.push("battery percent"),
                    BatteryKind::Coarse => shown.push("rough battery level"),
                    BatteryKind::None => {}
                }
                let prefix = match conn_label {
                    Some(label) => format!("Connected over {label}"),
                    None => "Connected".to_string(),
                };
                if shown.is_empty() {
                    (
                        HardwareState::Unknown,
                        format!("{prefix}. No controller linked."),
                        Some("Turn on the device to read its settings.".to_string()),
                    )
                } else {
                    let cannot = if !a.tried {
                        "This mode has not been tried on real hardware yet."
                    } else {
                        "Settings need the 2.4G receiver or a cable."
                    };
                    (
                        HardwareState::Partly,
                        format!("{prefix}: {} shown.", join_names(&shown)),
                        Some(cannot.to_string()),
                    )
                }
            }
            None => {
                let prefix = match conn_label {
                    Some(label) => format!("Connected over {label}. "),
                    None => String::new(),
                };
                if access.reads && access.writes {
                    (
                        HardwareState::Works,
                        format!("{prefix}Settings can be read and changed."),
                        None,
                    )
                } else if access.reads {
                    (
                        HardwareState::ReadOnly,
                        format!("{prefix}Settings can be read."),
                        Some("Turn on writes on the Mouse and Controller page to change settings.".to_string()),
                    )
                } else {
                    (
                        HardwareState::NotControlled,
                        format!("{prefix}Reads are off for this device."),
                        None,
                    )
                }
            }
        };

        rows.push(HardwareRow { kind, name, state, can, cannot });
    }
}

fn display_rows(
    input: &HardwareInput<'_>,
    scrub: &dyn Fn(&str) -> String,
    rows: &mut Vec<HardwareRow>,
) {
    for display in input.displays {
        let name = clean_device_name(&display.name, scrub);
        let name = if name.is_empty() { "Display".into() } else { name };
        let (state, can, cannot) = if let Some(vendor) = &display.blocked_by {
            let vendor = clean_device_name(vendor, scrub);
            (
                HardwareState::NotControlled,
                "Found.".to_string(),
                Some(format!("Close {vendor} to control this display.")),
            )
        } else if display.saved && display.connected {
            (
                HardwareState::Works,
                "Showing its configured number.".to_string(),
                None,
            )
        } else if display.saved {
            (
                HardwareState::Unknown,
                "Saved, not connected right now.".to_string(),
                None,
            )
        } else {
            (
                HardwareState::Partly,
                "Found, not set up yet.".to_string(),
                Some("Set a source on the Displays page.".to_string()),
            )
        };
        rows.push(HardwareRow { kind: HardwareKind::Display, name, state, can, cannot });
    }
}

/// Builds the complete [`HardwareReport`] purely from `input`, with no I/O.
pub fn build_hardware_report(
    input: &HardwareInput<'_>,
    scrub: &dyn Fn(&str) -> String,
) -> HardwareReport {
    let board = input.board.as_deref().map(|b| clean_board_name(b, scrub)).filter(|b| !b.is_empty());
    let mut rows = Vec::new();

    light_rows(input, scrub, &mut rows);
    fan_rows(input, board.as_deref(), scrub, &mut rows);
    temp_rows(input, &mut rows);
    peripheral_rows(input, scrub, &mut rows);
    display_rows(input, scrub, &mut rows);

    if rows.is_empty() {
        rows.push(HardwareRow {
            kind: HardwareKind::Lights,
            name: "Hardware".into(),
            state: HardwareState::Unknown,
            can: "Nothing found yet.".into(),
            cannot: None,
        });
    }

    HardwareReport {
        board,
        offline: false,
        note: None,
        rows,
    }
}

/// Whether any row in [`build_hardware_report`] will read a sentence from `diagnose::run_checks`.
pub fn needs_diag_checks(
    openrgb: LinkState,
    service_up: bool,
    fans: Option<&FansStatus>,
) -> bool {
    openrgb == LinkState::Down
        || !service_up
        || fans.is_some_and(|f| {
            f.chip_checked && f.chip_problem == Some(ChipProblem::PawnIoUnavailable)
        })
}

/// `GET /api/v1/hardware` (#1186).
///
/// Opens no device, starts no scan, and writes nothing.
pub async fn get_hardware(State(app): State<Arc<App>>) -> Json<HardwareReport> {
    let scrubber = app.scrubber.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let machine = Arc::clone(&app.diag_machine);

    let openrgb = match *app.openrgb.read().await {
        LinkState::Connecting if app.openrgb_failed.load(Ordering::SeqCst) => LinkState::Down,
        link => link,
    };
    let service_up = app.service_down_ms.load(Ordering::SeqCst) == 0;
    let devices = app.devices.read().await.clone();
    let fans = app.fans.read().await.clone();

    let found_peripherals = app.peripherals.discover().await;
    let peripherals_file = app.store.read().await.peripherals.clone();
    let peripherals: Vec<(PeripheralInfo, PeripheralAccess)> = found_peripherals
        .into_iter()
        .map(|info| {
            let access = peripherals_file.access(&info.id);
            (info, access)
        })
        .collect();

    let (drivers, drivers_error) = match app.untested.list(&app).await {
        Ok(resp) => (resp.drivers, false),
        Err(error) => {
            tracing::warn!(error = %error, "hardware report could not list untested drivers");
            (Vec::new(), true)
        }
    };

    let display_configs = app.store.read().await.displays.displays.clone();
    let runtime = app.displays.runtime.read().await;
    let mut displays = Vec::new();
    for config in &display_configs {
        let info = runtime.found.iter().find(|f| f.id == config.device);
        let name = info.map(|i| i.name.clone()).unwrap_or_else(|| "Display".into());
        let blocked_by = runtime
            .vendor_blocked
            .then(|| crate::displays::VENDOR_NAME.to_string());
        displays.push(DisplayHardware {
            name,
            saved: true,
            connected: info.is_some() && runtime.connected,
            blocked_by,
        });
    }
    for info in runtime
        .found
        .iter()
        .filter(|i| !display_configs.iter().any(|c| c.device == i.id))
    {
        displays.push(DisplayHardware {
            name: info.name.clone(),
            saved: false,
            connected: false,
            blocked_by: None,
        });
    }
    drop(runtime);

    let run_diag = needs_diag_checks(openrgb, service_up, fans.as_ref());
    let daemon_facts = run_diag.then(|| DaemonFacts {
        openrgb: Some(openrgb),
        devices_connected: devices.iter().filter(|d| d.connected).count() as u32,
        devices_total: devices.len() as u32,
        reset_files: Vec::new(),
        newer_files: Vec::new(),
        service_down: !service_up,
        service_files_checked: service_up && fans.is_some(),
        fans: fans.as_ref().filter(|_| service_up).map(|f| FanFacts {
            chip_checked: f.chip_checked,
            has_chip: f.chip.is_some(),
            chip_problem: f.chip_problem.filter(|_| f.chip_checked),
            read_only: f.read_only,
            handed_back: f
                .headers
                .iter()
                .filter(|h| h.available && h.on_bios && h.mode != canvas_proto::fans::FanMode::Bios)
                .count(),
            graphics_fans: f
                .headers
                .iter()
                .any(|h| h.id.starts_with(GPU_FAN_HEADER_PREFIX)),
            gpu_fans_without_board: f.gpu_fans_without_board,
        }),
    });

    let scrubber_for_blocking = scrubber.clone();
    let (board, diag_checks) = tokio::task::spawn_blocking(move || {
        let board = canvas_diag::system::board_product(machine.registry()).ok().flatten();
        let checks = match daemon_facts {
            Some(facts) => diagnose::run_checks(
                ProblemKind::Other,
                Some(facts),
                machine,
                &scrubber_for_blocking,
                diagnose::CHECK_LIMIT,
            )
            .checks,
            None => Vec::new(),
        };
        (board, checks)
    })
    .await
    .unwrap_or((None, Vec::new()));

    let input = HardwareInput {
        board,
        service_up,
        openrgb,
        devices: &devices,
        fans: fans.as_ref(),
        peripherals: &peripherals,
        drivers: &drivers,
        drivers_error,
        displays: &displays,
        diag_checks: &diag_checks,
        safe_start: app.safe_start_status().is_some(),
    };

    Json(build_hardware_report(&input, &|s| scrubber.scrub(s)))
}
