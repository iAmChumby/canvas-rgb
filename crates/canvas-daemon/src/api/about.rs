//! `GET /api/v1/about` and `GET /api/v1/about/report` (#574).
//!
//! The identity is static while the daemon runs. The report is an allow-list: model-level facts
//! about the machine, never a serial, a device id, a raw location or a private path. The one
//! shared scrubber runs last on every string (see [`crate::scrub`]).

use axum::extract::State;
use axum::Json;
use canvas_proto::api::{About, AboutReport, Conflict, LastExit};
use canvas_proto::device::{DeviceInfo, DeviceKind};
use canvas_proto::peripheral::{PeripheralInfo, PeripheralKind};
use std::sync::{Arc, OnceLock};

use crate::state::App;

/// The report's length cap; a longer one ends with "(truncated)" (#575's prefill uses this too).
const MAX_REPORT_CHARS: usize = 6000;
const TRUNCATED: &str = "(truncated)";

/// `GET /api/v1/about`.
pub async fn about(State(app): State<Arc<App>>) -> Json<About> {
    Json(build_about(&app))
}

/// `GET /api/v1/about/report`: the finished markdown and the bug template's fields.
pub async fn report(State(app): State<Arc<App>>) -> Json<AboutReport> {
    Json(build_report(&app).await)
}

/// The facts Help & About shows at once. `commit` and `build_date` come from `build.rs`; neither
/// is a reason to fail a build when git is not there (#574).
pub fn build_about(app: &App) -> About {
    About {
        version: app.version.clone(),
        commit: build_commit(),
        build_date: build_date(),
        os: windows_version(),
        service_version: app.service_version(),
        last_exit: app.last_exit(), // #577: the service's verdict from the first Hello.
    }
}

fn build_commit() -> Option<String> {
    option_env!("CANVAS_BUILD_COMMIT").filter(|s| !s.is_empty()).map(str::to_string)
}

fn build_date() -> Option<String> {
    option_env!("CANVAS_BUILD_DATE").filter(|s| !s.is_empty()).map(str::to_string)
}

/// Windows edition and build, e.g. `Windows 11 Home 10.0.26300`. The registry read happens
/// once, on the first request, and is cached: an async handler must not block on the registry
/// every time someone opens Help (#574 R7).
fn windows_version() -> Option<String> {
    static CACHED: OnceLock<Option<String>> = OnceLock::new();
    CACHED.get_or_init(|| canvas_diag::system::windows_version(&canvas_diag::system::RealRegistry)).clone()
}

/// Plain words for `last_exit`: the enum name is not a sentence (#574).
fn last_exit_words(exit: LastExit) -> &'static str {
    match exit {
        LastExit::Clean => "ended normally",
        LastExit::Planned => "stopped by Windows or an update",
        LastExit::Unclean => "crashed",
        LastExit::StartupFailure => "failed to start",
        LastExit::Unknown => "unknown",
    }
}

async fn build_report(app: &App) -> AboutReport {
    // Clone out of the lock: the scrubber's patterns are small, and a std mutex must not be held
    // across the awaits that follow.
    let scrubber = app.scrubber.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let about = build_about(app);

    // The registry and the process list block: off the async threads (#1079).
    let facts = tokio::task::spawn_blocking(|| canvas_diag::system::collect_real(true)).await.ok();

    let devices = app.devices.read().await.clone();
    let peripherals = app.peripherals.discover().await;
    let hardware = hardware_lines(&devices, &peripherals, facts.as_ref(), &scrubber);

    let conflicts = app.conflicts.read().await.clone();
    let signalrgb = conflicts.iter().any(|c| matches!(c, Conflict::SignalRgb { .. }));
    let other = match &facts {
        Some(f) => f.other_rgb_text(&scrubber, false),
        // The read task itself failed: the conflict check is all there is, and it says so.
        None if signalrgb => "SignalRGB is running; other RGB apps could not be read".to_string(),
        None => "Other RGB apps could not be read".to_string(),
    };

    let version = scrubber.scrub(&about.version);
    let windows = scrubber.scrub(about.os.as_deref().unwrap_or("unknown"));
    let hardware = scrubber.scrub(&hardware);
    let other = scrubber.scrub(&other);
    let commit = scrubber.scrub(about.commit.as_deref().unwrap_or("unknown"));
    let date = scrubber.scrub(about.build_date.as_deref().unwrap_or("unknown"));
    // Unsent values carry the reason, as Help's identity rows do (F12).
    let service = scrubber.scrub(
        about.service_version.as_deref().unwrap_or("not collected: the fan service has not answered"),
    );
    let last = scrubber.scrub(
        if about.last_exit == LastExit::Unknown {
            "not collected: the service has not reported a last run"
        } else {
            last_exit_words(about.last_exit)
        },
    );

    let facts = [
        ("canvas-rgb", version.as_str()),
        ("Commit", commit.as_str()),
        ("Built", date.as_str()),
        ("Windows", windows.as_str()),
        ("Service", service.as_str()),
        ("Last run", last.as_str()),
    ];
    let markdown = cap(scrubber.scrub(&assemble(&facts, &hardware, &other)));

    AboutReport { markdown, version, windows, hardware, other_rgb_apps: other }
}

/// The whole report, in plain GitHub Markdown. `status` is left for the person to fill from
/// their own `canvas-rgb status`: the daemon never copies a command's output into the report.
fn assemble(facts: &[(&str, &str)], hardware: &str, other: &str) -> String {
    let mut out = String::from("# canvas-rgb support report\n\n## Version\n");
    for (label, value) in facts {
        out.push_str(&format!("- {label}: {value}\n"));
    }
    out.push_str(&format!(
        "\n## Hardware\n{hardware}\n\n## Other RGB apps\n{other}\n\n## Status\n\
         Paste the output of your own `canvas-rgb status` here; it is not collected automatically.\n"
    ));
    out
}

fn hardware_lines(
    devices: &[DeviceInfo],
    peripherals: &[PeripheralInfo],
    facts: Option<&canvas_diag::system::SystemFacts>,
    scrubber: &canvas_diag::scrub::Scrubber,
) -> String {
    let board_and_card = match facts {
        Some(f) => f.hardware_lines(scrubber),
        None => "- Motherboard: could not be read\n- Graphics card: could not be read".to_string(),
    };
    let devices = device_lines(devices, peripherals);
    format!("{board_and_card}\n{devices}")
}

fn device_lines(devices: &[DeviceInfo], peripherals: &[PeripheralInfo]) -> String {
    let mut lines: Vec<String> = devices
        .iter()
        .map(|d| line_for(&d.name, &d.vendor, device_kind(d.kind), &d.location))
        .collect();
    lines.extend(
        peripherals
            .iter()
            .map(|p| line_for(&p.name, &p.vendor, peripheral_kind(p.kind), &p.location)),
    );
    if lines.is_empty() {
        "- No devices were found.".to_string()
    } else {
        lines.join("\n")
    }
}

use canvas_diag::system::clean_free_text;

/// One model-level line. No serial, no `DeviceId`, no raw location: only the two parsed pieces.
/// A location that is not `hid:` or `ble:` gets no connection or VID:PID cells at all.
fn line_for(name: &str, vendor: &str, kind: &str, location: &str) -> String {
    let clean_name = clean_free_text(name);
    let clean_vendor = clean_free_text(vendor);
    match parse_location(location) {
        Some((connection, ids)) => {
            format!("- {clean_name} | {clean_vendor} | {kind} | {connection} | {ids}")
        }
        None => format!("- {clean_name} | {clean_vendor} | {kind}"),
    }
}

/// The strict shape `^(hid|ble):([0-9a-f]{4}):([0-9a-f]{4})`, as a prefix (a location may carry
/// more fields after the ids). Everything else is "not parsed", never a guess (#574).
fn parse_location(location: &str) -> Option<(&'static str, String)> {
    let (connection, rest) = if let Some(rest) = location.strip_prefix("hid:") {
        ("hid", rest)
    } else {
        ("ble", location.strip_prefix("ble:")?)
    };
    let mut parts = rest.split(':');
    let vid = parts.next()?;
    let pid = parts.next()?;
    let four_hex = |s: &str| {
        s.len() == 4
            && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    };
    if four_hex(vid) && four_hex(pid) {
        Some((connection, format!("{vid}:{pid}")))
    } else {
        None
    }
}

fn device_kind(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Motherboard => "motherboard",
        DeviceKind::Dram => "DRAM",
        DeviceKind::Keyboard => "keyboard",
        DeviceKind::Mouse => "mouse",
        DeviceKind::Microphone => "microphone",
        DeviceKind::Headset => "headset",
        DeviceKind::LedStrip => "LED strip",
        DeviceKind::Gpu => "GPU",
        DeviceKind::Other => "other",
    }
}

fn peripheral_kind(kind: PeripheralKind) -> &'static str {
    match kind {
        PeripheralKind::Mouse => "mouse",
        PeripheralKind::GameController => "game controller",
        PeripheralKind::Keyboard => "keyboard",
    }
}

fn cap(text: String) -> String {
    if text.chars().count() <= MAX_REPORT_CHARS {
        return text;
    }
    let mut out: String = text.chars().take(MAX_REPORT_CHARS - TRUNCATED.len()).collect();
    out.push_str(TRUNCATED);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scrub::Scrubber;

    #[test]
    fn only_the_strict_location_shape_gives_connection_and_ids() {
        assert_eq!(
            parse_location("hid:1d57:fa60:usage0b"),
            Some(("hid", "1d57:fa60".to_string()))
        );
        assert_eq!(
            parse_location("ble:2a3b:4c5d"),
            Some(("ble", "2a3b:4c5d".to_string()))
        );
        for other in [
            "HID:1d57:fa60",
            "smbus:1d57:fa60",
            "2.4G receiver",
            "hid:1d57:FA60",
            "hid:1d5:fa60",
            "hid:zzzz:fa60",
            "hid:1d57",
        ] {
            assert_eq!(parse_location(other), None, "{other} was parsed");
        }
    }

    #[test]
    fn a_device_line_never_carries_a_serial_id_or_raw_location() {
        let line = line_for("Desk pad", "Maker", "LED strip", "hid:1d57:fa60:unit-12345");
        assert_eq!(line, "- Desk pad | Maker | LED strip | hid | 1d57:fa60");
        assert!(!line.contains("unit-12345"));
        let odd = line_for("Desk pad", "Maker", "LED strip", "smbus:unit-12345");
        assert_eq!(odd, "- Desk pad | Maker | LED strip");
        assert!(!odd.contains("unit-12345"));
    }

    #[test]
    fn the_report_scrubs_free_text_and_the_assembled_markdown() {
        let scrubber = Scrubber::new(
            Some(concat!("C:\\", "Use", "rs\\Alice").into()),
            Some("Alice".into()),
            Some("ALICE-PC".into()),
        );
        let hardware = scrubber.scrub(&line_for(
            concat!("ALICE-PC pad (C:/", "Use", "rs/alice/device)"),
            "Maker",
            "mouse",
            "ble:2a3b:4c5d",
        ));
        let facts = [
            ("canvas-rgb", "0.20.0"),
            ("Commit", "abc1234"),
            ("Built", "2026-11-26"),
            ("Windows", "Windows 11 Home 10.0.26300"),
            ("Service", "0.9.1"),
            ("Last run", "unknown"),
        ];
        let markdown = scrubber.scrub(&assemble(&facts, &hardware, "not checked"));
        assert!(!markdown.to_ascii_lowercase().contains("alice"), "{markdown}");
        assert!(markdown.contains("<profile>"), "{markdown}");
        assert!(markdown.contains("2a3b:4c5d"), "{markdown}");
    }

    #[test]
    fn free_text_cannot_break_the_report_table() {
        // A device's name and vendor are free text: a newline would add a row to the table and a
        // pipe would add a cell, so both are neutralised before the line is assembled.
        let line = line_for("Bad\nName", "Acme|Corp", "mouse", "hid:1d57:fa60");
        assert_eq!(line, "- Bad Name | Acme\\|Corp | mouse | hid | 1d57:fa60");
        assert!(!line.contains('\n'));
        assert!(!line.contains('\r'));
    }

    #[test]
    fn last_exit_is_plain_words() {
        assert_eq!(last_exit_words(LastExit::Clean), "ended normally");
        assert_eq!(last_exit_words(LastExit::Unclean), "crashed");
        assert_eq!(last_exit_words(LastExit::Unknown), "unknown");
    }

    #[test]
    fn overlong_reports_say_they_were_truncated() {
        let long = "x".repeat(MAX_REPORT_CHARS + 10);
        let out = cap(long);
        assert!(out.ends_with(TRUNCATED));
        assert_eq!(out.chars().count(), MAX_REPORT_CHARS);
        assert_eq!(cap("short".to_string()), "short");
    }
}
