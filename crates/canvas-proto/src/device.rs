//! Devices, zones and adapter capabilities as the daemon, engine and editor see them.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Stable device fingerprint: `<adapter>:<serial>`, or `<adapter>:<location>` when the
/// device reports no serial. Zone sizes in `zones.json` are keyed by this.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(transparent)]
pub struct DeviceId(pub String);

impl std::fmt::Display for DeviceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Motherboard,
    Dram,
    Keyboard,
    Mouse,
    Microphone,
    Headset,
    LedStrip,
    Gpu,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum ZoneKind {
    Single,
    Linear,
    /// `map[row * width + col]` is the LED index inside the zone, or `None` for a gap.
    Matrix {
        width: u32,
        height: u32,
        map: Vec<Option<u32>>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ZoneInfo {
    pub index: u32,
    pub name: String,
    pub kind: ZoneKind,
    pub led_count: u32,
    pub min_leds: u32,
    pub max_leds: u32,
    /// True when `led_count` can be changed (`set_zone_size`), e.g. MSI JARGB headers.
    pub resizable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DeviceInfo {
    pub id: DeviceId,
    pub name: String,
    pub vendor: String,
    pub kind: DeviceKind,
    /// Adapter name, e.g. `"openrgb"`.
    pub adapter: String,
    /// Adapter-local index (OpenRGB controller index). Changes across reconnects.
    pub adapter_index: u32,
    pub serial: String,
    pub location: String,
    pub zones: Vec<ZoneInfo>,
    pub connected: bool,
}

impl DeviceInfo {
    /// Total LEDs across zones; frames for this device are this long, in zone order.
    pub fn led_count(&self) -> u32 {
        self.zones.iter().map(|z| z.led_count).sum()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
pub struct AdapterCapabilities {
    pub resizable_zones: bool,
    pub identify: bool,
    pub hardware_brightness: bool,
    pub needs_elevation: bool,
}

/// The bus Windows reported for an unsupported HID device (#1162).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum DeviceBus {
    Usb,
    Bluetooth,
    /// Windows did not say, or named another bus. The device may be Bluetooth.
    Unknown,
}

/// One HID interface (interface number, usage page and usage) reported by Windows (#1162).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HidInterface {
    pub interface: i32,
    pub usage_page: u16,
    pub usage: u16,
}

/// One unsupported device from Windows' HID enumeration (#1162).
///
/// By construction this type never holds a serial number, a device path, or a container id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UnknownDevice {
    pub vid: u16,
    pub pid: u16,
    pub release: u16,
    pub interfaces: Vec<HidInterface>,
    pub product: String,
    pub bus: DeviceBus,
    /// `None` when OpenRGB support was not checked; `Some(true)` / `Some(false)` when known.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub in_openrgb: Option<bool>,
}

/// `GET /api/v1/devices/unknown` (#1162): RGB candidates first, then uncertain devices.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UnknownDevicesResponse {
    pub devices: Vec<UnknownDevice>,
    #[serde(default)]
    pub other: Vec<UnknownDevice>,
}

/// One untested driver whose HID device is currently present (#1168).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UntestedDriverInfo {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub vid: u16,
    pub pid: u16,
    /// Current firmware release number reported by Windows HID enumeration.
    pub release: u16,
    /// True only when this driver is switched on for this exact firmware release.
    pub on: bool,
    /// True while it is off but saved as on, for the release that is present or while the device
    /// is unplugged: it comes on by itself, or at the next start. Turning it off ends that. False
    /// while the device is present with another release than the saved one.
    #[serde(default)]
    pub waiting: bool,
    /// Previous saved firmware release when the device's release changed since it was turned on.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub changed_from_release: Option<u16>,
    /// True when this release is listed as tested by a user.
    #[serde(default)]
    pub tested: bool,
    /// Why turning on is currently refused (for example an unmatched OpenRGB device of the same maker).
    #[serde(default)]
    #[ts(optional = nullable)]
    pub blocked_reason: Option<String>,
    /// Last error from opening the driver, sending a packet, or saving state.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub last_error: Option<String>,
}

/// `GET /api/v1/drivers` (#1168).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DriversResponse {
    pub drivers: Vec<UntestedDriverInfo>,
}

/// `PUT /api/v1/drivers/{id}` (#1168).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct SetDriverRequest {
    pub on: bool,
}
