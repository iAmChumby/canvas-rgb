//! `canvas-rgb hardware [--json]` (#1186).
//!
//! When the background service answers, prints the report from `GET /api/v1/hardware`.
//! When it does not answer, falls back to what Windows already lists (the motherboard name and
//! supported USB devices) and says that it is only what Windows lists.

use super::*;
use canvas_adapters::inventory::{supported_device_name, HidListing, RealHidListing};
use canvas_proto::device::DeviceBus;
use canvas_proto::hardware::{HardwareKind, HardwareReport, HardwareRow, HardwareState};
use std::collections::BTreeSet;

/// Exact note shown when the background service is not answering.
pub const OFFLINE_NOTE: &str =
    "The background service is not answering, so this is only what Windows lists.";

/// Infers the display category for a built-in supported USB device from the adapters' own ids.
fn kind_for_supported(vid: u16, pid: u16) -> HardwareKind {
    if canvas_adapters::royuan::SUPPORTED
        .iter()
        .any(|&(_, v, p)| v == vid && p == pid)
    {
        HardwareKind::Keyboard
    } else if canvas_adapters::chione::SUPPORTED
        .iter()
        .any(|&(_, v, p)| v == vid && p == pid)
    {
        HardwareKind::Display
    } else if canvas_adapters::attack_shark_x6::SUPPORTED
        .iter()
        .any(|&(_, v, p)| v == vid && p == pid)
    {
        HardwareKind::Mouse
    } else if canvas_adapters::eightbitdo_ultimate2::SUPPORTED
        .iter()
        .any(|&(_, v, p)| v == vid && p == pid)
    {
        HardwareKind::Controller
    } else {
        HardwareKind::Lights
    }
}

fn kind_label(kind: HardwareKind) -> &'static str {
    match kind {
        HardwareKind::Lights => "Lights",
        HardwareKind::Fans => "Fans",
        HardwareKind::Temperatures => "Temperatures",
        HardwareKind::Mouse => "Mouse",
        HardwareKind::Controller => "Controller",
        HardwareKind::Keyboard => "Keyboard",
        HardwareKind::Display => "Display",
    }
}

/// Builds the offline report from the motherboard name and Windows' read-only HID listing.
pub fn offline_report_with(
    board: Option<String>,
    hid_listing: &dyn HidListing,
) -> HardwareReport {
    let board = board
        .as_deref()
        .map(canvas_proto::text::device_name)
        .filter(|b| !b.is_empty());
    let mut rows = Vec::new();

    if let Some(board_name) = &board {
        rows.push(HardwareRow {
            kind: HardwareKind::Fans,
            name: board_name.clone(),
            state: HardwareState::Unknown,
            can: "Listed by Windows.".into(),
            cannot: Some("The background service is not answering.".into()),
        });
    }

    if let Ok(listed) = hid_listing.list() {
        let mut seen_ids = BTreeSet::new();
        for item in listed {
            if item.bus != DeviceBus::Usb {
                continue;
            }
            let Some(name) = supported_device_name(item.vid, item.pid, item.bus) else {
                continue;
            };
            if !seen_ids.insert((item.vid, item.pid)) {
                continue;
            }
            rows.push(HardwareRow {
                kind: kind_for_supported(item.vid, item.pid),
                name: canvas_proto::text::device_name(name),
                state: HardwareState::Unknown,
                can: "Listed by Windows over USB.".into(),
                cannot: Some("Start canvas-rgb to see whether it can be controlled.".into()),
            });
        }
    }

    HardwareReport {
        board,
        offline: true,
        note: Some(OFFLINE_NOTE.into()),
        rows,
    }
}

/// `canvas-rgb hardware [--json]`.
pub fn hardware(api: &dyn Api, json: bool) -> Result<Output, CliError> {
    hardware_with(api, json, || {
        let board = canvas_diag::system::board_product(&canvas_diag::system::RealRegistry)
            .ok()
            .flatten();
        offline_report_with(board, &RealHidListing)
    })
}

/// Like [`hardware`], with the offline reader injected for tests.
pub fn hardware_with(
    api: &dyn Api,
    json: bool,
    offline: impl FnOnce() -> HardwareReport,
) -> Result<Output, CliError> {
    let report = match api.call("GET", canvas_proto::api::routes::HARDWARE, None) {
        Ok(value) => serde_json::from_value::<HardwareReport>(value)
            .map_err(|e| CliError::Other(format!("could not read the hardware report: {e}")))?,
        Err(CliError::NotRunning(_) | CliError::NotTrusted(_) | CliError::NoAnswer(_)) => offline(),
        Err(error) => return Err(error),
    };
    if json {
        let value = serde_json::to_value(&report)
            .map_err(|e| CliError::Other(format!("could not format the hardware report: {e}")))?;
        return Ok(Output::Json(value));
    }
    Ok(Output::Text(render_hardware(&report)))
}

/// Formats a [`HardwareReport`] as plain terminal text.
pub fn render_hardware(report: &HardwareReport) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    if let Some(note) = &report.note {
        let _ = writeln!(out, "{}", canvas_proto::text::for_terminal(note));
    }
    if let Some(board) = &report.board {
        let _ = writeln!(out, "Motherboard: {}", canvas_proto::text::for_terminal(board));
    }
    if report.rows.is_empty() {
        let _ = writeln!(out, "Nothing found.");
        return out;
    }
    for row in &report.rows {
        let name = canvas_proto::text::for_terminal(&canvas_proto::text::device_name(&row.name));
        let can = canvas_proto::text::for_terminal(&row.can);
        let tail = match &row.cannot {
            Some(cannot) if !cannot.trim().is_empty() => {
                format!(" {can} {}", canvas_proto::text::for_terminal(cannot))
            }
            _ => format!(" {can}"),
        };
        let _ = writeln!(
            out,
            "{:<20}  {:<12}  {} —{}",
            row.state.label(),
            kind_label(row.kind),
            name,
            tail
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use canvas_adapters::inventory::{FakeHidListing, HidSeen};

    struct DownApi;
    impl Api for DownApi {
        fn call(&self, _m: &str, _p: &str, _b: Option<&str>) -> Result<serde_json::Value, CliError> {
            Err(CliError::NotRunning("http://127.0.0.1:9430".into()))
        }
    }

    #[test]
    fn offline_report_lists_board_and_supported_usb_devices_only() {
        let listing = FakeHidListing {
            devices: vec![
                HidSeen {
                    vid: 0x3151,
                    pid: 0x4015,
                    release: 0x0100,
                    interface: 0,
                    usage_page: 0x0001,
                    usage: 0x0006,
                    product: "MonsGeek M1".into(),
                    bus: DeviceBus::Usb,
                },
                HidSeen {
                    vid: 0x3151,
                    pid: 0x4015,
                    release: 0x0100,
                    interface: 2,
                    usage_page: 0xFFFF,
                    usage: 0x0002,
                    product: "MonsGeek M1".into(),
                    bus: DeviceBus::Usb,
                },
                HidSeen {
                    vid: 0x2DC8,
                    pid: 0x6012,
                    release: 0x0100,
                    interface: 0,
                    usage_page: 0x0001,
                    usage: 0x0005,
                    product: "8BitDo BT".into(),
                    bus: DeviceBus::Bluetooth,
                },
                HidSeen {
                    vid: 0x9999,
                    pid: 0x0001,
                    release: 0x0100,
                    interface: 0,
                    usage_page: 0x0001,
                    usage: 0x0002,
                    product: "Unknown Mouse".into(),
                    bus: DeviceBus::Usb,
                },
            ],
        };
        let out = hardware_with(&DownApi, false, || {
            offline_report_with(Some("MAG X870 TOMAHAWK WIFI (MS-7E51)".into()), &listing)
        })
        .unwrap();
        let Output::Text(text) = out else { panic!("expected text") };
        assert!(text.contains(OFFLINE_NOTE), "{text}");
        assert!(text.contains("MAG X870 TOMAHAWK WIFI (MS-7E51)"), "{text}");
        assert!(text.contains("ROYUAN MonsGeek Keyboard"), "{text}");
        assert_eq!(text.matches("ROYUAN MonsGeek Keyboard").count(), 1, "deduped by vid:pid:\n{text}");
        assert!(!text.contains("8BitDo BT"), "bluetooth excluded from offline USB list:\n{text}");
        assert!(!text.contains("Unknown Mouse"), "unsupported USB excluded:\n{text}");
    }
}
