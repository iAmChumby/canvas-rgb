//! Read-only inventory of unsupported HID devices (#1162).
//!
//! Calls `hidapi::HidApi::new()?.device_list()` (`hidapi` 2.6.7, `windows-native` backend). On
//! Windows, `hidapi` itself enumerates each HID interface and calls `CreateFileW` with zero
//! desired access (`FILE_SHARE_READ | FILE_SHARE_WRITE`, `OPEN_EXISTING`, `FILE_FLAG_OVERLAPPED`)
//! — metadata only, neither read nor write access — then calls `HidD_GetAttributes`,
//! `HidD_GetPreparsedData`/`HidP_GetCaps`, `HidD_GetSerialNumberString`,
//! `HidD_GetManufacturerString`, and `HidD_GetProductString`, plus device-node properties
//! (`DEVPKEY_Device_InstanceId`, `DEVPKEY_Device_CompatibleIds`, `DEVPKEY_Device_HardwareIds`,
//! `DEVPKEY_Device_Manufacturer`, and Bluetooth LE `PKEY_DeviceInterface_Bluetooth_*` /
//! `DEVPKEY_NAME`), closing each handle right after.
//!
//! This module never reads `path()`, `serial_number()`, or `manufacturer_string()` from the
//! returned `DeviceInfo` — those fields are dropped immediately when the list is discarded — and
//! never copies a serial number, device path, or container id into [`HidSeen`], [`UnknownDevice`],
//! or any answer. It never calls `open`, `open_path`, `write`, `send_output_report`,
//! `send_feature_report`, or `get_feature_report`.
//!
//! # Candidate filtering rules
//!
//! The classification lives in one place ([`classify_device`]) so the list stays useful instead
//! of drowning real RGB hardware in system noise:
//!
//! - **Excluded (`CandidateClass::Excluded`)**:
//!   - Internal `I2C` / `SPI` buses without keyboard, mouse, controller, or LampArray usages
//!     (laptop internal touchpads, embedded controllers, sensors).
//!   - UPS and battery power devices (`0x0084`, `0x0085`), even if they also carry a vendor
//!     interface for firmware updates.
//!   - Sensors (`0x0020`), barcode readers, scales, and magnetic-stripe readers (`0x008C..=0x008E`).
//!   - Digitizers, touchscreens, pens, and touchpads (`0x000D`) when no keyboard, mouse, gamepad,
//!     or LampArray interface is also present.
//!   - Generic system-only HID controls (`0x0001:0x0080..=0x0083`, `0x0001:0x000C`,
//!     `0x0001:0x0009..=0x000D`).
//!   - Devices whose product name identifies them as a webcam/camera, Bluetooth radio,
//!     touchscreen/touchpad/digitizer, UPS, virtual/software device, or generic system device
//!     (unless a real keyboard, mouse, gamepad, or LampArray usage page overrides the name).
//!   - Known Bluetooth-radio-only USB vendor IDs (`0x8087`, `0x0A12`, `0x0CF3`) without a
//!     keyboard, mouse, gamepad, or LampArray usage.
//! - **RGB candidate (`CandidateClass::RgbCandidate`)**:
//!   - Keyboards, keypads, mice, gamepads, joysticks, multi-axis controllers, force-feedback
//!     devices (`0x000F`), and HID LampArray lighting devices (`0x0059`).
//!   - Headsets, microphones, light strips, lamps, RGB hubs, coolers, mats, stands, and docks
//!     identified by product name.
//!   - Vendor-defined interfaces (`0xFF00..=0xFFFF`) that were not excluded above.
//! - **Other (`CandidateClass::Other`)**:
//!   - Everything ambiguous (for example a standalone Consumer Control dial or generic pointer).
//!     Shown under a second heading, "Other devices", rather than hidden silently.

use canvas_proto::device::{DeviceBus, HidInterface, UnknownDevice, UnknownDevicesResponse};
use std::collections::{BTreeMap, BTreeSet};

/// One enumerated HID interface with only non-identifying metadata.
///
/// This type intentionally has no serial number, device path, or container id field, and no
/// method that can open or send to a device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HidSeen {
    pub vid: u16,
    pub pid: u16,
    pub release: u16,
    pub interface: i32,
    pub usage_page: u16,
    pub usage: u16,
    pub product: String,
    pub bus: DeviceBus,
}

/// Read-only source of enumerated HID interfaces.
///
/// Implementations must not open devices or send reports.
pub trait HidListing: Send + Sync {
    fn list(&self) -> Result<Vec<HidSeen>, String>;
}

/// The real Windows HID enumerator, using only `hidapi::HidApi::new()?.device_list()`.
///
/// `hidapi` 2.6.7 (`windows-native`) opens each HID interface with zero desired access
/// (metadata only) to query attributes, caps and strings, and reads devnode properties; this
/// wrapper drops `path()`, `serial_number()`, and `manufacturer_string()` unread.
#[derive(Debug, Default, Clone, Copy)]
pub struct RealHidListing;

impl HidListing for RealHidListing {
    fn list(&self) -> Result<Vec<HidSeen>, String> {
        let api = hidapi::HidApi::new().map_err(|e| format!("could not list HID devices: {e}"))?;
        let mut out = Vec::new();
        for info in api.device_list() {
            let usage_page = info.usage_page();
            let usage = info.usage();
            let hid_bus = hid_bus_of(info.bus_type());
            if matches!(hid_bus, HidBus::I2c | HidBus::Spi)
                && !is_explicit_rgb_usage(usage_page, usage)
            {
                continue;
            }
            out.push(HidSeen {
                vid: info.vendor_id(),
                pid: info.product_id(),
                release: info.release_number(),
                interface: info.interface_number(),
                usage_page,
                usage,
                product: info.product_string().unwrap_or_default().to_string(),
                bus: device_bus_of(hid_bus),
            });
        }
        Ok(out)
    }
}

/// An in-memory fake listing for tests and fakes mode.
#[derive(Debug, Default, Clone)]
pub struct FakeHidListing {
    pub devices: Vec<HidSeen>,
}

impl HidListing for FakeHidListing {
    fn list(&self) -> Result<Vec<HidSeen>, String> {
        Ok(self.devices.clone())
    }
}

/// Bus kind used inside [`classify_device`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HidBus {
    Usb,
    Bluetooth,
    I2c,
    Spi,
    Unknown,
}

fn hid_bus_of(bus: hidapi::BusType) -> HidBus {
    match bus {
        hidapi::BusType::Usb => HidBus::Usb,
        hidapi::BusType::Bluetooth => HidBus::Bluetooth,
        hidapi::BusType::I2c => HidBus::I2c,
        hidapi::BusType::Spi => HidBus::Spi,
        hidapi::BusType::Unknown => HidBus::Unknown,
    }
}

/// The bus the person is told. Only a bus Windows named USB is USB: the name of a device that may be
/// Bluetooth can hold a person's name, so the request asks them to check it.
fn device_bus_of(bus: HidBus) -> DeviceBus {
    match bus {
        HidBus::Usb => DeviceBus::Usb,
        HidBus::Bluetooth => DeviceBus::Bluetooth,
        HidBus::I2c | HidBus::Spi | HidBus::Unknown => DeviceBus::Unknown,
    }
}

/// Where an enumerated device belongs in the unsupported-device list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandidateClass {
    /// Likely RGB-capable hardware shown under "Not supported yet".
    RgbCandidate,
    /// Ambiguous device shown under "Other devices".
    Other,
    /// System, virtual, radio, camera, UPS, or touchscreen noise that is omitted.
    Excluded,
}

/// Every `(name, vid, pid)` entry already driven natively by canvas-rgb adapters.
/// Reads each adapter's own `SUPPORTED` constant so no second device table exists.
pub fn supported_entries() -> Vec<(&'static str, u16, u16)> {
    let mut entries = Vec::new();
    for list in [
        crate::royuan::SUPPORTED,
        crate::chione::SUPPORTED,
        crate::attack_shark_x6::SUPPORTED,
        crate::eightbitdo_ultimate2::SUPPORTED,
    ] {
        entries.extend_from_slice(list);
    }
    entries
}

/// Every `(vid, pid)` pair already driven natively by canvas-rgb adapters.
pub fn all_supported() -> Vec<(u16, u16)> {
    let mut ids = Vec::new();
    for &(_, vid, pid) in &supported_entries() {
        if !ids.contains(&(vid, pid)) {
            ids.push((vid, pid));
        }
    }
    ids
}

/// The display name from the adapters' own `SUPPORTED` constants for `(vid, pid, bus)`.
/// When two personalities share one `(vid, pid)` (such as Bluetooth and DInput on `2DC8:6012`),
/// the bus selects the matching entry.
pub fn supported_device_name(vid: u16, pid: u16, bus: DeviceBus) -> Option<&'static str> {
    let matches: Vec<&'static str> = supported_entries()
        .into_iter()
        .filter(|&(_, v, p)| v == vid && p == pid)
        .map(|(name, _, _)| name)
        .collect();
    if matches.len() <= 1 {
        return matches.into_iter().next();
    }
    if bus == DeviceBus::Bluetooth {
        matches
            .iter()
            .copied()
            .find(|n| n.to_ascii_lowercase().contains("bluetooth"))
            .or_else(|| matches.into_iter().next())
    } else {
        matches
            .iter()
            .copied()
            .find(|n| !n.to_ascii_lowercase().contains("bluetooth"))
            .or_else(|| matches.into_iter().next())
    }
}

/// True when any OpenRGB device id or location string names this `vid:pid`.
pub fn is_openrgb_controlled(vid: u16, pid: u16, openrgb_ids: &[String]) -> bool {
    let win_pattern = format!("VID_{vid:04X}&PID_{pid:04X}");
    let colon_pattern = format!("{vid:04X}:{pid:04X}");
    openrgb_ids.iter().any(|raw| {
        let upper = raw.to_ascii_uppercase();
        upper.contains(&win_pattern) || upper.contains(&colon_pattern)
    })
}

/// True for usage pages/usages that unambiguously identify a keyboard, mouse, controller,
/// force-feedback device, or HID LampArray lighting device.
fn is_explicit_rgb_usage(usage_page: u16, usage: u16) -> bool {
    match usage_page {
        // Generic Desktop: mouse, joystick, gamepad, keyboard, keypad, multi-axis controllers
        0x0001 => matches!(usage, 0x0002 | 0x0004 | 0x0005 | 0x0006 | 0x0007 | 0x0008 | 0x000E),
        // Keyboard / Keypad page, Physical Interface Device (force feedback), Lighting (LampArray)
        0x0007 | 0x000F | 0x0059 => true,
        _ => false,
    }
}

/// True for generic system power/sleep/wake/radio usages that are never RGB peripherals.
fn is_generic_system_usage(usage_page: u16, usage: u16) -> bool {
    usage_page == 0x0001 && (matches!(usage, 0x0009..=0x000D) || (0x0080..=0x0083).contains(&usage))
}

/// True for word-bounded ASCII substring match (prevents `"ups"` matching `"setup"`).
fn has_word(hay: &str, word: &str) -> bool {
    let mut start = 0;
    while let Some(rel) = hay[start..].find(word) {
        let at = start + rel;
        let end = at + word.len();
        let before_ok = hay[..at].chars().next_back().is_none_or(|c| !c.is_ascii_alphanumeric());
        let after_ok = hay[end..].chars().next().is_none_or(|c| !c.is_ascii_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
        start = at + word.len();
    }
    false
}

fn is_excluded_name(name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    // Webcams and cameras
    if ["webcam", "camera", "uvc", "windows hello"].iter().any(|k| name.contains(k)) {
        return true;
    }
    // Bluetooth radios / adapters
    if name.contains("bluetooth")
        && ["radio", "adapter", "dongle", "hci", "wireless", "intel", "realtek", "mediatek", "broadcom", "qualcomm", "csr", "atheros"]
            .iter()
            .any(|k| name.contains(k))
    {
        return true;
    }
    // Touchscreens, touchpads, digitizers, pens
    if ["touchscreen", "touch screen", "touchpad", "touch pad", "digitizer", "stylus", "pen display"]
        .iter()
        .any(|k| name.contains(k))
    {
        return true;
    }
    // UPS / battery backup
    if has_word(name, "ups")
        || ["uninterruptible", "battery backup", "back-ups", "smart-ups"].iter().any(|k| name.contains(k))
    {
        return true;
    }
    // Virtual / software devices
    if ["virtual", "remote desktop", "software device", "loopback", "emulated"]
        .iter()
        .any(|k| name.contains(k))
        || has_word(name, "rdp")
    {
        return true;
    }
    // Generic system devices
    [
        "hid-compliant system",
        "gpio",
        "acpi",
        "button converter",
        "airplane mode",
        "wireless radio",
        "power button",
        "sleep button",
        "portable device control",
        "converted portable",
        "microsoft input configuration",
        "smbus",
    ]
    .iter()
    .any(|k| name.contains(k))
        || has_word(name, "lid")
        || has_word(name, "tpm")
}

fn is_rgb_candidate_name(name: &str) -> bool {
    [
        "keyboard",
        "keypad",
        "macropad",
        "mouse",
        "trackball",
        "controller",
        "gamepad",
        "joystick",
        "headset",
        "headphone",
        "earphone",
        "earbud",
        "microphone",
        "light",
        "strip",
        "lamp",
        "rgb",
        "argb",
        "hub",
        "commander",
        "cooler",
        "aio",
        "pump",
        "stream deck",
    ]
    .iter()
    .any(|k| name.contains(k))
        || has_word(name, "led")
        || has_word(name, "mic")
        || has_word(name, "fan")
        || has_word(name, "dock")
}

/// Classifies one grouped HID device. See module docs for the complete rule table and reasons.
pub fn classify_device(product: &str, interfaces: &[HidInterface], bus: HidBus) -> CandidateClass {
    classify_device_with_vid(None, product, interfaces, bus)
}

fn classify_device_with_vid(
    vid: Option<u16>,
    product: &str,
    interfaces: &[HidInterface],
    bus: HidBus,
) -> CandidateClass {
    if interfaces.is_empty() {
        return CandidateClass::Excluded;
    }

    let name = product.trim().to_ascii_lowercase();
    let has_explicit = interfaces.iter().any(|i| is_explicit_rgb_usage(i.usage_page, i.usage));
    let has_vendor = interfaces.iter().any(|i| i.usage_page >= 0xFF00);
    let has_power = interfaces.iter().any(|i| matches!(i.usage_page, 0x0084 | 0x0085));
    let has_sensor_or_pos = interfaces
        .iter()
        .any(|i| i.usage_page == 0x0020 || (0x008C..=0x008E).contains(&i.usage_page));
    let has_digitizer = interfaces.iter().any(|i| i.usage_page == 0x000D);
    let only_system = interfaces.iter().all(|i| is_generic_system_usage(i.usage_page, i.usage));

    // Internal laptop buses without an explicit peripheral/lighting usage are system noise.
    if matches!(bus, HidBus::I2c | HidBus::Spi) && !has_explicit {
        return CandidateClass::Excluded;
    }
    // Power/UPS, sensor, and POS pages always exclude, even alongside a firmware vendor page.
    if has_power || has_sensor_or_pos {
        return CandidateClass::Excluded;
    }
    // Generic system-only devices (power/sleep/wake/radio buttons) are noise.
    if only_system {
        return CandidateClass::Excluded;
    }
    // Digitizers/touchscreens exclude unless paired with an explicit keyboard/mouse/gamepad/LampArray.
    if has_digitizer && !has_explicit {
        return CandidateClass::Excluded;
    }
    // Known Bluetooth-radio-only USB vendors exclude when they carry no peripheral usage.
    if vid.is_some_and(|v| matches!(v, 0x8087 | 0x0A12 | 0x0CF3)) && !has_explicit {
        return CandidateClass::Excluded;
    }
    // Explicit name-based exclusions (checked before loose name matches like "controller").
    if is_excluded_name(&name) && !has_explicit {
        return CandidateClass::Excluded;
    }

    if has_explicit || has_vendor || is_rgb_candidate_name(&name) {
        return CandidateClass::RgbCandidate;
    }

    // When in doubt, place under "Other devices" rather than dropping silently.
    CandidateClass::Other
}

/// Groups, filters, classifies and scrubs enumerated HID interfaces into unsupported devices.
///
/// Multiple interfaces sharing `(vid, pid, release, bus)` collapse into one entry. Supported
/// built-in devices and devices OpenRGB already controls are left out.
pub fn unknown_devices_with(
    listed: &[HidSeen],
    supported: &[(u16, u16)],
    openrgb_ids: &[String],
    scrub: &dyn Fn(&str) -> String,
) -> UnknownDevicesResponse {
    type DeviceKey = (u16, u16, u16, DeviceBus);
    type GroupedEntry = (String, BTreeSet<HidInterface>);
    let mut grouped: BTreeMap<DeviceKey, GroupedEntry> = BTreeMap::new();

    for seen in listed {
        if supported.contains(&(seen.vid, seen.pid)) {
            continue;
        }
        if is_openrgb_controlled(seen.vid, seen.pid, openrgb_ids) {
            continue;
        }
        let key = (seen.vid, seen.pid, seen.release, seen.bus);
        let entry = grouped.entry(key).or_insert_with(|| (String::new(), BTreeSet::new()));
        if entry.0.is_empty() {
            // Cleaned before the scrub: an invisible character inside a name would hide it from it.
            let cleaned = canvas_proto::text::device_name(&seen.product);
            if !cleaned.is_empty() {
                entry.0 = scrub(&cleaned);
            }
        }
        entry.1.insert(HidInterface {
            interface: seen.interface,
            usage_page: seen.usage_page,
            usage: seen.usage,
        });
    }

    let mut devices = Vec::new();
    let mut other = Vec::new();

    for ((vid, pid, release, bus), (product, ifaces)) in grouped {
        let interfaces: Vec<HidInterface> = ifaces.into_iter().collect();
        let hid_bus = match bus {
            DeviceBus::Usb => HidBus::Usb,
            DeviceBus::Bluetooth => HidBus::Bluetooth,
            DeviceBus::Unknown => HidBus::Unknown,
        };
        let class = classify_device_with_vid(Some(vid), &product, &interfaces, hid_bus);
        if class == CandidateClass::Excluded {
            continue;
        }
        let product = if product.is_empty() {
            let bus_label = match bus {
                DeviceBus::Usb => "USB",
                DeviceBus::Bluetooth => "Bluetooth",
                DeviceBus::Unknown => "HID",
            };
            format!("{bus_label} device {vid:04X}:{pid:04X}")
        } else {
            product
        };
        let item = UnknownDevice {
            vid,
            pid,
            release,
            interfaces,
            product,
            bus,
            in_openrgb: None,
        };
        match class {
            CandidateClass::RgbCandidate => devices.push(item),
            CandidateClass::Other => other.push(item),
            CandidateClass::Excluded => {}
        }
    }

    let by_name = |a: &UnknownDevice, b: &UnknownDevice| {
        a.product
            .to_ascii_lowercase()
            .cmp(&b.product.to_ascii_lowercase())
            .then_with(|| a.vid.cmp(&b.vid))
            .then_with(|| a.pid.cmp(&b.pid))
            .then_with(|| a.release.cmp(&b.release))
    };
    devices.sort_by(by_name);
    other.sort_by(by_name);

    UnknownDevicesResponse { devices, other }
}

/// Convenience wrapper without an extra scrubber (callers exposing data outside the process must
/// pass the real scrubber via [`unknown_devices_with`]).
pub fn unknown_devices(
    listed: &[HidSeen],
    supported: &[(u16, u16)],
    openrgb_ids: &[String],
) -> UnknownDevicesResponse {
    unknown_devices_with(listed, supported, openrgb_ids, &|s| s.to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_bus_windows_named_usb_is_usb() {
        use super::{device_bus_of, hid_bus_of, DeviceBus};
        for (bus, want) in [
            (hidapi::BusType::Usb, DeviceBus::Usb),
            (hidapi::BusType::Bluetooth, DeviceBus::Bluetooth),
            (hidapi::BusType::Unknown, DeviceBus::Unknown),
            (hidapi::BusType::I2c, DeviceBus::Unknown),
            (hidapi::BusType::Spi, DeviceBus::Unknown),
        ] {
            assert_eq!(device_bus_of(hid_bus_of(bus)), want);
        }
    }

    use super::*;

    #[test]
    fn all_supported_includes_every_builtin_adapter() {
        let ids = all_supported();
        assert!(ids.contains(&(0x3151, 0x4015)), "royuan");
        assert!(ids.contains(&(0x1B80, 0xB53C)), "chione");
        assert!(ids.contains(&(0x1D57, 0xFA60)), "x6");
        assert!(ids.contains(&(0x2DC8, 0x310B)), "8bitdo xinput");
    }

    #[test]
    fn openrgb_match_handles_hid_path_and_colon_forms() {
        let openrgb = vec![
            r"openrgb:HID: \\?\HID#VID_0B05&PID_19AF&MI_00#9&abc".to_string(),
            "openrgb:hid:1234:abcd".to_string(),
        ];
        assert!(is_openrgb_controlled(0x0B05, 0x19AF, &openrgb));
        assert!(is_openrgb_controlled(0x1234, 0xABCD, &openrgb));
        assert!(!is_openrgb_controlled(0x9999, 0x0001, &openrgb));
    }

    #[test]
    fn word_boundary_avoids_false_ups_and_lid_matches() {
        assert!(!is_excluded_name("solid setup pad"));
        assert!(!is_excluded_name("desktop lidar"));
        assert!(is_excluded_name("apc back-ups 600"));
        assert!(is_excluded_name("acpi lid"));
    }

    #[test]
    fn radio_vendor_is_excluded_unless_explicit_peripheral() {
        let vendor_only = [HidInterface { interface: 0, usage_page: 0xFF00, usage: 0x0001 }];
        assert_eq!(
            classify_device_with_vid(Some(0x8087), "Intel Module", &vendor_only, HidBus::Usb),
            CandidateClass::Excluded,
        );
        let keyboard = [HidInterface { interface: 0, usage_page: 0x0001, usage: 0x0006 }];
        assert_eq!(
            classify_device_with_vid(Some(0x8087), "Intel Keyboard", &keyboard, HidBus::Usb),
            CandidateClass::RgbCandidate,
        );
    }

    #[test]
    fn i2c_and_spi_exclude_without_explicit_usage() {
        let vendor = [HidInterface { interface: 0, usage_page: 0xFF00, usage: 0x0001 }];
        assert_eq!(classify_device("Touch Controller", &vendor, HidBus::I2c), CandidateClass::Excluded);
        assert_eq!(classify_device("SPI Device", &vendor, HidBus::Spi), CandidateClass::Excluded);
    }

    #[test]
    fn empty_product_gets_generic_label_without_identifiers() {
        let listed = vec![HidSeen {
            vid: 0xCAFE,
            pid: 0xBABE,
            release: 0x0100,
            interface: 0,
            usage_page: 0x0001,
            usage: 0x0006,
            product: "   ".into(),
            bus: DeviceBus::Bluetooth,
        }];
        let got = unknown_devices(&listed, &[], &[]);
        assert_eq!(got.devices.len(), 1);
        assert_eq!(got.devices[0].product, "Bluetooth device CAFE:BABE");
    }
}
