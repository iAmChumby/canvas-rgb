//! Untested drivers that ship switched off by default (#1168).
//!
//! A driver registered in [`UNTESTED`] is listed only when Windows' read-only HID enumeration
//! ([`crate::inventory`]) reports a device matching its `(vid, pid, usage_page)`. While off,
//! the device is never opened. When on, it receives only a [`Guarded`] transport whose
//! [`PacketShape`] table rejects any packet outside the declared volatile commands, and OpenRGB
//! stops receiving frames for that device before the driver opens.

pub mod guard;

pub use guard::{
    open_guarded, validate_driver_table, DriverOpener, Guarded, PacketKind, PacketShape,
    RawTransport, RealDriverOpener,
};

use crate::inventory::HidSeen;
use canvas_proto::traits::DeviceAdapter;
use canvas_proto::{DeviceId, DeviceInfo};
use serde::{Deserialize, Serialize};

/// Prefix used for device ids reported by untested drivers.
pub const UNTESTED_PREFIX: &str = "untested:";

/// On-disk state file format version.
pub const STATE_FORMAT: u32 = 1;

/// One driver that can ship switched off until the owner enables it for a firmware release.
pub struct UntestedDriver {
    pub id: &'static str,
    pub name: &'static str,
    pub vendor: &'static str,
    pub vid: u16,
    pub pid: u16,
    pub usage_page: u16,
    pub shapes: &'static [PacketShape],
    pub tested_releases: &'static [u16],
    pub build: fn(Guarded) -> Box<dyn DeviceAdapter>,
}

/// The shipped table of untested drivers. Empty until a driver is added in its own change.
pub const UNTESTED: &[UntestedDriver] = &[];

/// One enabled driver entry saved in `untested-drivers.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EnabledDriver {
    pub id: String,
    pub release: u16,
}

/// Contents of `untested-drivers.json` in the daemon home directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UntestedState {
    pub format: u32,
    pub on: Vec<EnabledDriver>,
}

impl Default for UntestedState {
    fn default() -> Self {
        Self { format: STATE_FORMAT, on: Vec::new() }
    }
}

/// Parses `untested-drivers.json`, failing closed (error -> caller treats everything as off).
pub fn parse_state(bytes: &[u8]) -> Result<UntestedState, String> {
    let parsed: UntestedState =
        serde_json::from_slice(bytes).map_err(|e| format!("invalid untested-drivers.json: {e}"))?;
    if parsed.format != STATE_FORMAT {
        return Err(format!(
            "unsupported untested-drivers.json format {} (expected {STATE_FORMAT})",
            parsed.format
        ));
    }
    let mut seen = std::collections::BTreeSet::new();
    for entry in &parsed.on {
        if entry.id.trim().is_empty() {
            return Err("invalid untested-drivers.json: empty driver id".into());
        }
        if !seen.insert(entry.id.as_str()) {
            return Err(format!("invalid untested-drivers.json: duplicate driver id {}", entry.id));
        }
    }
    Ok(parsed)
}

/// Returns the device id used by an untested driver in the composite adapter.
pub fn driver_device_id(driver_id: &str) -> DeviceId {
    DeviceId(format!("{UNTESTED_PREFIX}{driver_id}"))
}

/// Returns the firmware release number when `driver`'s `(vid, pid, usage_page)` is present.
pub fn present_release(listed: &[HidSeen], driver: &UntestedDriver) -> Option<u16> {
    listed
        .iter()
        .find(|seen| {
            seen.vid == driver.vid
                && seen.pid == driver.pid
                && seen.usage_page == driver.usage_page
        })
        .map(|seen| seen.release)
}

/// True when the matching interfaces, as `(release, interface, usage)`, come from more than one
/// device: one device reports each `(interface, usage)` once and one release.
fn two_units(units: &[(u16, i32, u16)]) -> bool {
    let mut seen = std::collections::BTreeSet::new();
    units.iter().any(|&(release, interface, usage)| {
        release != units[0].0 || !seen.insert((interface, usage))
    })
}

/// Why a driver stays off while two of its device are connected.
pub fn second_unit_reason(driver: &UntestedDriver) -> String {
    format!(
        "More than one {} is connected and canvas-rgb cannot tell them apart, so it stayed off. Unplug all but one.",
        driver.name
    )
}

/// True when more than one unit of `driver`'s device is connected.
pub fn has_second_unit(listed: &[HidSeen], driver: &UntestedDriver) -> bool {
    let units: Vec<(u16, i32, u16)> = listed
        .iter()
        .filter(|s| s.vid == driver.vid && s.pid == driver.pid && s.usage_page == driver.usage_page)
        .map(|s| (s.release, s.interface, s.usage))
        .collect();
    two_units(&units)
}

/// The index of the interface to open: the only unit, and only at the confirmed `release`.
pub fn pick_unit(
    driver: &UntestedDriver,
    units: &[(u16, i32, u16)],
    release: u16,
) -> Result<usize, String> {
    let Some(first) = units.first() else {
        return Err(format!("{} is not connected", driver.name));
    };
    if two_units(units) {
        return Err(second_unit_reason(driver));
    }
    if first.0 != release {
        return Err(format!("the firmware release of {} changed", driver.name));
    }
    Ok(0)
}

/// OpenRGB's copies of `driver`'s device: its VID:PID is in the id or in the location (the id of
/// a device with a serial number holds the serial only).
pub fn openrgb_copies(driver: &UntestedDriver, devices: &[DeviceInfo]) -> Vec<DeviceId> {
    devices
        .iter()
        .filter(|d| d.adapter == "openrgb")
        .filter(|d| {
            let upper =
                format!("{} {}", d.id.0.to_ascii_uppercase(), d.location.to_ascii_uppercase());
            parse_vid_pids(&upper).contains(&(driver.vid, driver.pid))
        })
        .map(|d| d.id.clone())
        .collect()
}

/// Extracts every `(vid, pid)` encoded as `VID_XXXX&PID_YYYY` or `XXXX:YYYY` in an uppercase string.
pub fn parse_vid_pids(upper: &str) -> Vec<(u16, u16)> {
    let mut out = Vec::new();
    let bytes = upper.as_bytes();
    // Form 1: VID_XXXX&PID_YYYY
    let mut pos = 0;
    while let Some(rel) = upper[pos..].find("VID_") {
        let start = pos + rel;
        if start + 17 <= bytes.len() && &bytes[start + 8..start + 13] == b"&PID_" {
            if let (Ok(v), Ok(p)) = (
                u16::from_str_radix(&upper[start + 4..start + 8], 16),
                u16::from_str_radix(&upper[start + 13..start + 17], 16),
            ) {
                out.push((v, p));
            }
        }
        pos = start + 4;
    }
    // Form 2: bounded XXXX:YYYY hex pair
    for (idx, b) in bytes.iter().enumerate() {
        if *b != b':' || idx < 4 || idx + 5 > bytes.len() {
            continue;
        }
        let before_ok = idx == 4 || !bytes[idx - 5].is_ascii_alphanumeric();
        let after_ok = idx + 5 == bytes.len() || !bytes[idx + 5].is_ascii_alphanumeric();
        if before_ok && after_ok {
            if let (Ok(v), Ok(p)) = (
                u16::from_str_radix(&upper[idx - 4..idx], 16),
                u16::from_str_radix(&upper[idx + 1..idx + 5], 16),
            ) {
                out.push((v, p));
            }
        }
    }
    out
}

/// Returns a plain-language reason if OpenRGB has a device of the same maker that cannot be told
/// apart from `driver`'s device.
pub fn openrgb_conflict(driver: &UntestedDriver, openrgb_devices: &[DeviceInfo]) -> Option<String> {
    let target_vid = format!("VID_{:04X}", driver.vid);
    let maker = driver.vendor.trim().to_ascii_lowercase();
    for device in openrgb_devices {
        if device.adapter != "openrgb" {
            continue;
        }
        let upper = format!(
            "{} {}",
            device.id.0.to_ascii_uppercase(),
            device.location.to_ascii_uppercase()
        );
        let pairs = parse_vid_pids(&upper);
        if !pairs.is_empty() {
            // We can identify this device's VID:PID: exact match is suppressed safely; different
            // VID or PID is clearly another product.
            continue;
        }
        let vid_only = upper.contains(&target_vid);
        let dev_vendor = device.vendor.trim().to_ascii_lowercase();
        let vendor_matches = !maker.is_empty()
            && !dev_vendor.is_empty()
            && (dev_vendor == maker || dev_vendor.contains(&maker) || maker.contains(&dev_vendor));
        if vid_only || vendor_matches {
            return Some(format!(
                "OpenRGB also lists a {} device ({}) that canvas-rgb cannot tell apart from this one, so it stayed off to avoid both sending commands at once.",
                driver.vendor, device.name
            ));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use canvas_proto::device::{DeviceBus, DeviceKind, ZoneInfo, ZoneKind};
    use canvas_proto::traits::AdapterError;
    use canvas_proto::Rgb8;
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    type SentLog = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

    struct RecordingRaw {
        sent: SentLog,
    }

    impl RawTransport for RecordingRaw {
        fn send_feature(&mut self, data: &[u8]) -> Result<(), String> {
            self.sent.lock().unwrap().push(("feature".into(), data.to_vec()));
            Ok(())
        }
        fn send_output(&mut self, data: &[u8]) -> Result<(), String> {
            self.sent.lock().unwrap().push(("output".into(), data.to_vec()));
            Ok(())
        }
        fn write(&mut self, data: &[u8]) -> Result<(), String> {
            self.sent.lock().unwrap().push(("write".into(), data.to_vec()));
            Ok(())
        }
        fn get_feature(&mut self, _buf: &mut [u8]) -> Result<usize, String> {
            Ok(0)
        }
        fn read_timeout(&mut self, _buf: &mut [u8], _timeout_ms: i32) -> Result<usize, String> {
            Ok(0)
        }
    }

    struct FakeDriverOpener {
        sent: SentLog,
    }

    impl DriverOpener for FakeDriverOpener {
        fn open(&self, _driver: &UntestedDriver, _release: u16) -> Result<Box<dyn RawTransport>, String> {
            Ok(Box::new(RecordingRaw { sent: Arc::clone(&self.sent) }))
        }
    }

    struct DummyAdapter;
    #[async_trait]
    impl DeviceAdapter for DummyAdapter {
        fn name(&self) -> &'static str { "dummy" }
        fn capabilities(&self) -> canvas_proto::device::AdapterCapabilities {
            canvas_proto::device::AdapterCapabilities::default()
        }
        async fn connect(&mut self) -> Result<(), AdapterError> { Ok(()) }
        async fn disconnect(&mut self) -> Result<(), AdapterError> { Ok(()) }
        fn is_connected(&self) -> bool { true }
        async fn discover(&mut self) -> Result<Vec<DeviceInfo>, AdapterError> { Ok(vec![]) }
        async fn write_frame(&mut self, _device: &DeviceId, _colors: &[Rgb8]) -> Result<(), AdapterError> { Ok(()) }
        async fn set_zone_size(&mut self, _device: &DeviceId, _zone: u32, _leds: u32) -> Result<(), AdapterError> {
            Err(AdapterError::Unsupported("not supported"))
        }
        async fn identify(&mut self, _device: &DeviceId, _zone: u32, _led: u32) -> Result<(), AdapterError> {
            Err(AdapterError::Unsupported("not supported"))
        }
        async fn read_back(&mut self, _device: &DeviceId) -> Result<Vec<Rgb8>, AdapterError> { Ok(vec![]) }
    }

    fn build_dummy(_g: Guarded) -> Box<dyn DeviceAdapter> {
        Box::new(DummyAdapter)
    }

    const fn shape(kind: PacketKind) -> PacketShape {
        PacketShape {
            kind,
            report_id: 0x00,
            prefix: &[0x0E, 0x01],
            len: 5,
            source: "Test fixture: volatile RAM color write, forgotten on unplug",
        }
    }

    const FAKE_SHAPES: &[PacketShape] =
        &[shape(PacketKind::Feature), shape(PacketKind::Output), shape(PacketKind::Write)];

    const FAKE_DRIVER: UntestedDriver = UntestedDriver {
        id: "fake-kb",
        name: "Fake Keyboard",
        vendor: "FakeCorp",
        vid: 0xCAFE,
        pid: 0x1234,
        usage_page: 0xFF00,
        shapes: FAKE_SHAPES,
        tested_releases: &[],
        build: build_dummy,
    };

    fn fake_openrgb(id: &str, location: &str, vendor: &str, name: &str) -> DeviceInfo {
        DeviceInfo {
            id: DeviceId(id.into()),
            name: name.into(),
            vendor: vendor.into(),
            kind: DeviceKind::Keyboard,
            adapter: "openrgb".into(),
            adapter_index: 0,
            serial: String::new(),
            location: location.into(),
            zones: vec![ZoneInfo {
                index: 0,
                name: "Keys".into(),
                kind: ZoneKind::Single,
                led_count: 1,
                min_leds: 1,
                max_leds: 1,
                resizable: false,
            }],
            connected: true,
        }
    }

    #[test]
    fn shipped_table_is_empty_and_valid() {
        assert!(UNTESTED.is_empty(), "shipped UNTESTED table must contain no drivers in #1168");
        assert!(validate_driver_table(UNTESTED).is_ok());
    }

    #[test]
    fn driver_with_empty_source_or_bad_shape_fails_validation() {
        const EMPTY_SRC: &[PacketShape] = &[PacketShape {
            kind: PacketKind::Feature,
            report_id: 0x00,
            prefix: &[0x01],
            len: 4,
            source: "   ",
        }];
        let bad = [UntestedDriver { shapes: EMPTY_SRC, ..FAKE_DRIVER }];
        assert!(validate_driver_table(&bad).is_err(), "empty source must fail validation");
    }

    #[test]
    fn guard_refuses_bad_packets_across_feature_output_and_write() {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let opener = FakeDriverOpener { sent: Arc::clone(&sent) };
        let mut g = open_guarded(&opener, &FAKE_DRIVER, 1).unwrap();

        // Wrong prefix, wrong length, wrong report id, empty
        for bad in [
            vec![],
            vec![0x01, 0x0E, 0x01, 0xAA, 0xBB],
            vec![0x00, 0x0E, 0x02, 0xAA, 0xBB],
            vec![0x00, 0x0E, 0x01, 0xAA],
            vec![0x00, 0x0E, 0x01, 0xAA, 0xBB, 0xCC],
        ] {
            let e1 = g.send_feature(&bad).expect_err("feature must refuse");
            let e2 = g.send_output(&bad).expect_err("output must refuse");
            let e3 = g.write(&bad).expect_err("write must refuse");
            for msg in [e1, e2, e3] {
                assert!(msg.contains("nothing was sent"), "error must be plain: {msg}");
            }
        }
        assert!(sent.lock().unwrap().is_empty(), "refused packets must never reach inner transport");

        // Exact match succeeds on all three send paths
        let ok = [0x00, 0x0E, 0x01, 0xFF, 0x00];
        assert!(g.send_feature(&ok).is_ok());
        assert!(g.send_output(&ok).is_ok());
        assert!(g.write(&ok).is_ok());
        assert_eq!(sent.lock().unwrap().len(), 3);
    }

    #[test]
    fn a_shape_allows_only_its_own_transfer_kind() {
        const ONLY_FEATURE: &[PacketShape] = &[shape(PacketKind::Feature)];
        let driver = UntestedDriver { shapes: ONLY_FEATURE, ..FAKE_DRIVER };
        let sent = Arc::new(Mutex::new(Vec::new()));
        let opener = FakeDriverOpener { sent: Arc::clone(&sent) };
        let mut g = open_guarded(&opener, &driver, 1).unwrap();
        let packet = [0x00, 0x0E, 0x01, 0xFF, 0x00];
        assert!(g.send_output(&packet).is_err(), "a feature command went out as an output report");
        assert!(g.write(&packet).is_err(), "a feature command went out as a write");
        assert!(sent.lock().unwrap().is_empty());
        assert!(g.send_feature(&packet).is_ok());
    }

    #[test]
    fn an_empty_prefix_is_refused() {
        const ANY: &[PacketShape] =
            &[PacketShape { prefix: &[], ..shape(PacketKind::Feature) }];
        let driver = UntestedDriver { shapes: ANY, ..FAKE_DRIVER };
        assert!(validate_driver_table(&[driver]).is_err(), "any command of that length passed");
    }

    #[test]
    fn the_opener_picks_only_the_confirmed_unit() {
        assert_eq!(pick_unit(&FAKE_DRIVER, &[(0x0100, 2, 1)], 0x0100), Ok(0));
        assert!(pick_unit(&FAKE_DRIVER, &[(0x0200, 2, 1)], 0x0100).is_err(), "other release");
        assert!(
            pick_unit(&FAKE_DRIVER, &[(0x0100, 2, 1), (0x0100, 2, 1)], 0x0100).is_err(),
            "two identical units"
        );
        assert!(
            pick_unit(&FAKE_DRIVER, &[(0x0100, 2, 1), (0x0200, 3, 1)], 0x0100).is_err(),
            "two releases"
        );
        assert_eq!(
            pick_unit(&FAKE_DRIVER, &[(0x0100, 2, 1), (0x0100, 2, 2)], 0x0100),
            Ok(0),
            "one unit with two collections"
        );
    }

    #[test]
    fn present_release_requires_matching_vid_pid_and_usage_page() {
        let listed = vec![
            HidSeen {
                vid: 0xCAFE,
                pid: 0x1234,
                release: 0x0200,
                interface: 0,
                usage_page: 0x0001, // wrong usage page
                usage: 0x0006,
                product: "Fake Keyboard".into(),
                bus: DeviceBus::Usb,
            },
        ];
        assert_eq!(present_release(&listed, &FAKE_DRIVER), None);

        let mut ok = listed;
        ok.push(HidSeen {
            vid: 0xCAFE,
            pid: 0x1234,
            release: 0x0201,
            interface: 2,
            usage_page: 0xFF00,
            usage: 0x0001,
            product: "Fake Keyboard".into(),
            bus: DeviceBus::Usb,
        });
        assert_eq!(present_release(&ok, &FAKE_DRIVER), Some(0x0201));
    }

    #[test]
    fn state_parser_fails_closed_on_wrong_format() {
        assert!(parse_state(br#"{"format":2,"on":[{"id":"fake-kb","release":1}]}"#).is_err());
        assert!(parse_state(br#"{"format":1,"on":[{"id":"fake-kb"}]}"#).is_err());
        assert!(parse_state(br#"not json"#).is_err());
        let ok = parse_state(br#"{"format":1,"on":[{"id":"fake-kb","release":256}]}"#).unwrap();
        assert_eq!(ok.on, vec![EnabledDriver { id: "fake-kb".into(), release: 256 }]);
    }

    #[test]
    fn openrgb_conflict_refuses_unmatched_same_maker_and_allows_exact_or_other_maker() {
        // Exact same VID:PID -> not a conflict (we suppress OpenRGB's copy)
        let exact = fake_openrgb(
            r"openrgb:HID: \\?\HID#VID_CAFE&PID_1234&MI_00#9&abc",
            r"HID: \\?\HID#VID_CAFE&PID_1234&MI_00#9&abc",
            "FakeCorp",
            "Fake Keyboard",
        );
        assert!(openrgb_conflict(&FAKE_DRIVER, &[exact]).is_none());

        // Different PID, same VID -> not a conflict
        let other_pid = fake_openrgb(
            r"openrgb:HID: \\?\HID#VID_CAFE&PID_9999&MI_00#9&abc",
            r"HID: \\?\HID#VID_CAFE&PID_9999&MI_00#9&abc",
            "FakeCorp",
            "Fake Mouse",
        );
        assert!(openrgb_conflict(&FAKE_DRIVER, &[other_pid]).is_none());

        // Same maker, no VID:PID -> refused
        let unmatched = fake_openrgb("openrgb:SERIAL123", "", "FakeCorp", "Fake Board");
        let reason = openrgb_conflict(&FAKE_DRIVER, &[unmatched])
            .expect("unmatched same-maker device must refuse");
        assert!(reason.contains("FakeCorp"), "reason names maker: {reason}");

        // Different maker, no VID:PID -> allowed
        let other_maker = fake_openrgb("openrgb:SERIAL456", "", "OtherCorp", "Other Board");
        assert!(openrgb_conflict(&FAKE_DRIVER, &[other_maker]).is_none());

        // Same VID without PID -> refused
        let no_pid = fake_openrgb("openrgb:HID: VID_CAFE", "", "", "Mystery");
        assert!(openrgb_conflict(&FAKE_DRIVER, &[no_pid]).is_some());
    }

    #[test]
    fn source_scan_only_guard_may_touch_hidapi_or_raw_handles() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("untested");
        let banned = [
            "hidapi",
            "HidApi",
            "HidDevice",
            "open_path",
            "send_feature_report",
            "send_output_report",
            "CreateFile",
            "HidD_",
            "windows_sys",
            "as_raw_handle",
            "from_raw_handle",
            "std::fs",
            "std::os",
        ];
        fn visit(dir: &Path, banned: &[&str], out: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let path = entry.path();
                if path.is_dir() {
                    visit(&path, banned, out);
                    continue;
                }
                let name = path.file_name().unwrap().to_string_lossy();
                if !name.ends_with(".rs") || name == "guard.rs" {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                // Strip the test module at the bottom of mod.rs so this test doesn't match itself.
                let body = text.split("#[cfg(test)]").next().unwrap_or(&text);
                for needle in banned {
                    if body.contains(needle) {
                        out.push(format!("{}: contains `{needle}`", path.display()));
                    }
                }
            }
        }
        let mut hits = Vec::new();
        visit(&dir, &banned, &mut hits);
        assert!(hits.is_empty(), "only guard.rs may touch HID handles: {hits:?}");

        // Also ensure guard.rs never exposes its inner handle or RealRawTransport publicly.
        let guard_src = std::fs::read_to_string(dir.join("guard.rs")).unwrap();
        assert!(!guard_src.contains("pub inner"), "Guarded.inner must stay private");
        assert!(!guard_src.contains("pub struct RealRawTransport"), "RealRawTransport must stay private");
        assert!(!guard_src.contains("impl Deref"), "Guarded must not expose Deref");
        assert!(!guard_src.contains("impl AsRef"), "Guarded must not expose AsRef");
    }
}
