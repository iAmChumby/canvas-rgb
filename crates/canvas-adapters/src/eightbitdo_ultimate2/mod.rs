//! The 8BitDo Ultimate 2 Wireless controller, seen through its 2.4G receiver, as a canvas-rgb
//! peripheral.
//!
//! Everything in here was decoded in `peripheral-hub`'s research (the report
//! `peripheral-hub/docs/research/8bitdo-ultimate-2.md`, read in full before this port); this
//! module is the canvas-rgb side of that protocol:
//!
//! - `codec.rs` is the port of the codec: pure bytes in, pure bytes out, no I/O anywhere in it.
//! - This file is the adapter: it finds the pad, says which personality it is showing, reads
//!   the profile image over the vendor channel, decodes it, and can encode a field write of a
//!   setting. **Config writes are off by default**: the write path is behind
//!   [`EightBitDoUltimate2::writes_enabled`], which is **false** until a caller turns it on, and
//!   nothing in this repository turns it on.
//!
//! # The three personalities
//!
//! The pad shows up on USB under one of three product ids, and which one it is decides what can
//! be read at all:
//!
//! | Personality | Product id | Vendor channel | Live input | Battery |
//! |---|---|---|---|---|
//! | XInput (the default) | `2DC8:310B` | yes, usage page `0xFF7A` | through the XInput API | four coarse levels, no percent |
//! | Idle receiver (no controller linked) | `2DC8:6013` | yes, usage page `0xFFA0` | none | none |
//! | DInput | `2DC8:6012` | no (third-party: the receiver's DInput descriptor has no `0x81` output report) | the HID gamepad collection | percent and the charging bit |
//! | Bluetooth (LE) | `2DC8:6012`, HID over GATT | no: Windows lists one gamepad collection and nothing on a vendor page (#566) | the HID gamepad collection, about 120 reports a second | percent and the charging bit |
//!
//! Over Bluetooth the pad pairs as a Bluetooth LE device and shows the DInput product id, so the
//! adapter tells the two apart by the collection's path: a HID-over-GATT path carries the HID
//! service's GUID ([`HOGP_SERVICE`]). The 2026-11-26 press capture (#566) showed the gamepad
//! report filled exactly as the DInput layout below says: the hat, the sticks, the triggers, the
//! buttons, the paddles and the fast bumpers. Without a vendor collection the profiles, the
//! button map and the stick ranges cannot be read over Bluetooth; the read says so in words.
//!
//! The research saw only the XInput personality on this PC (2.2c: "No `6012` node has ever
//! enumerated on this PC"), and the DInput attempt of 2026-10-17 failed (2.2e). So the DInput
//! path here is built from the SDL driver the research quotes (7.1), not from a live device.
//!
//! # The value model
//!
//! A setting is a property, not a string. [`PeripheralAdapter::describe`] says what the pad has:
//! sections, properties, and for every property its range, its step or its list of options,
//! taken from the research. [`PeripheralAdapter::read_settings`] gives the current values in a
//! [`Props`] map keyed by [`PropertyDef::key`], and [`PeripheralAdapter::write_settings`] takes
//! the same map back.
//!
//! | Section | Properties |
//! |---|---|
//! | Profiles | `active-profile` (read-only), `profile-1-in-use` … `profile-3-in-use` (read-only) |
//! | Button remap (active profile) | `button-a` … `button-dpad-right` (read-only) |
//! | Profile 1 / 2 / 3 | `profile-N-stick-left-start` … `profile-N-trigger-right-end`, `profile-N-vibration-left`, `profile-N-vibration-right`, `profile-N-paddle-1` … `profile-N-paddle-4` |
//!
//! The pad holds three profiles and every profile has its own records, so the per-profile
//! sections are the real thing: the ranges, the motor strengths and the four extra buttons are
//! stored per profile.
//!
//! # The paddles
//!
//! The four extra buttons are the vendor's map slots 18..21 (`P1`..`P4`): two back paddles and
//! two fast bumpers. **Which physical button sits behind which slot is UNKNOWN** (research U4),
//! so the properties are named after the vendor's slots and not after a physical button.
//!
//! In the XInput personality the pad's XInput driver drops the paddles from every field: a press
//! moves the packet counter and nothing else (research 2.2d, `packet_watch.py` and
//! `xusb_raw.py`). The DInput personality carries the paddles as ordinary bits (research 7.1),
//! and there the adapter reports them from the gamepad report.
//!
//! **The counter on its own is not a paddle.** The 2026-10-27 runs (the pad on the desk) show
//! the counter taking steps of about 30 packets every poll, steadily, *whether or not a paddle is
//! pressed*: with the paddles pressed (the second run) the rhythm is the same as without
//! (the first). The counter is the pad's heartbeat. The paddle experiment therefore measures
//! that heartbeat over an idle window first ([`IDLE_WINDOW`]) and only calls a packet-only move
//! a **candidate** when it breaks the rhythm; the vendor's own capture of a paddle press on this
//! pad showed a step of +100 (research 2.2d), far outside the heartbeat. With nothing pressed,
//! the experiment says so plainly.
//!
//! # The stick and trigger ranges
//!
//! Each profile stores four stick bytes and four trigger bytes. The vendor stores a percentage as
//! `percent * 255 / 100` (research 1), so the adapter shows them as percentages of the travel.
//! What the two ends of a pair mean is not fully settled: for the triggers the research names
//! them the trigger's range (start = where it begins to move, end = full travel); for the sticks
//! the exact dead-zone semantics are UNKNOWN (research 1: "units, inner vs outer"), so they are
//! shown as the stored range and nothing more is claimed.
//!
//! # Config writes
//!
//! **Config writes are off by default.** [`EightBitDoUltimate2::writes_enabled`] is **false**
//! until a caller turns it on, and nothing in this repository turns it on. A *settings read* does
//! send output reports: the 36 chunk requests of the profile read. They ask the pad for what it
//! already holds and change no setting, but they are still 36 output reports, so the first
//! hardware run of this adapter needs an explicit go-ahead.
//!
//! When writes are on they still refuse what the research does not support: the button map of
//! the face buttons is read-only (the research's own writer covers the range records and the map
//! entries, and nothing else), the active profile is the pad's own button (research U5), and the
//! rumble records are read-only for the same reason as the map.
//!
//! The four paddles of the **active** profile can be written: the third-party layout documents
//! the map writer as one short request-1 chunk per entry (four bytes at the entry's offset)
//! followed by the vendor's own commit (request 6, argument `0x0123`), and the image read is
//! confirmed on the pad (2026-10-27). Only the active profile's paddles are written: the pad
//! applies the map of the profile it is on, so a paddle of another profile is refused instead of
//! being written into a record the pad is not using.
//!
//! # What the protocol does not carry
//!
//! - **The profile names.** The vendor's `byte[32]` has no documented encoding, and the spine's
//!   property model has no text kind, so a name is listed as unreported.
//! - **The LED themes.** The ring themes are colour words whose byte order is UNKNOWN.
//! - **The macros, the gyro mapping and the special-feature bits.** Their encodings are not
//!   settled (research U8).
//! - **A firmware version.** The identify reply carries one byte whose scale is UNKNOWN
//!   (research U3): it is reported as a code, never as `major.minor`.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use canvas_proto::device::DeviceId;
use canvas_proto::props::{PropKind, PropValue, PropertyDef, Props};
use canvas_proto::traits::AdapterError;

pub mod codec;
pub mod probe;
pub mod ring;
pub mod s3;
#[cfg(test)]
mod dinput_tests;

use crate::link::io_failure;
use self::codec::XState;

pub use canvas_proto::peripheral::{
    BatteryKind, ConnectionAbility, ConnectionKind, PeripheralEvent, PeripheralInfo,
    PeripheralKind, PeripheralSchema, PeripheralSection,
};
pub use canvas_proto::traits::PeripheralAdapter;

// ------------------------------------------------------------------------------------- identity

/// The vendor id of every 8BitDo device.
pub const VENDOR_ID: u16 = codec::VENDOR_ID;
/// The product id of the 2.4G receiver in its idle personality.
pub const PRODUCT_ID_IDLE: u16 = codec::PID_IDLE;
/// The product id of the pad in the XInput personality.
pub const PRODUCT_ID_XINPUT: u16 = codec::PID_XINPUT;
/// The product id of the pad in the DInput personality.
pub const PRODUCT_ID_DINPUT: u16 = codec::PID_DINPUT;

/// The name the product canvas-rgb shows.
pub const DISPLAY_NAME: &str = "8BitDo Ultimate 2 Wireless";

/// One entry per personality the pad enumerates under (#580 R10, R19). Each name is the one its
/// device info reports, and the Bluetooth and DInput personalities share the DInput product id.
pub const SUPPORTED: &[(&str, u16, u16)] = &[
    ("8BitDo Ultimate 2 Wireless (2.4G receiver, idle)", VENDOR_ID, PRODUCT_ID_IDLE),
    ("8BitDo Ultimate 2 Wireless (XInput)", VENDOR_ID, PRODUCT_ID_XINPUT),
    ("8BitDo Ultimate 2 Wireless (DInput)", VENDOR_ID, PRODUCT_ID_DINPUT),
    ("8BitDo Ultimate 2 Wireless (Bluetooth)", VENDOR_ID, PRODUCT_ID_DINPUT),
];
/// The manufacturer the device reports.
pub const MANUFACTURER: &str = "8BitDo";
/// The adapter name.
pub const ADAPTER_NAME: &str = "eightbitdo-ultimate-2";

/// The usage page of the vendor collection in the XInput personality.
pub const VENDOR_USAGE_PAGE_XINPUT: u16 = 0xFF7A;
/// The usage page of the vendor collection in the idle personality.
pub const VENDOR_USAGE_PAGE_IDLE: u16 = 0xFFA0;
/// The usage of the vendor collection.
pub const VENDOR_USAGE: u16 = 0x0001;
/// The usage page of the gamepad collection.
pub const GAMEPAD_USAGE_PAGE: u16 = 0x0001;
/// The usage of the gamepad collection.
pub const GAMEPAD_USAGE: u16 = 0x0005;

/// The two gamepad ids above are Windows' own; they are typed here so the crate builds off
/// Windows too, and this holds them to `windows-sys` (#878).
#[cfg(all(test, windows))]
mod windows_usage_tests {
    use windows_sys::Win32::Devices::HumanInterfaceDevice::{HID_USAGE_GENERIC_GAMEPAD, HID_USAGE_PAGE_GENERIC};

    #[test]
    fn the_gamepad_usage_ids_are_windows_own() {
        assert_eq!(super::GAMEPAD_USAGE_PAGE, HID_USAGE_PAGE_GENERIC);
        assert_eq!(super::GAMEPAD_USAGE, HID_USAGE_GENERIC_GAMEPAD);
    }
}

/// Which personality the pad (or its receiver) is showing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Personality {
    /// The 2.4G receiver with no controller linked (`2DC8:6013`).
    Idle,
    /// The pad in the XInput personality (`2DC8:310B`): the default, and the one this PC shows.
    XInput,
    /// The pad in the DInput personality (`2DC8:6012`).
    DInput,
    /// The pad over Bluetooth LE: `2DC8:6012` through HID over GATT, with no vendor collection
    /// (#566).
    Bluetooth,
}

/// What each connection for this controller can do (#1155).
/// Receiver and cable share product id `2DC8:310B`, so they are one entry.
/// DirectInput (DInput) has not been tried on a real controller yet.
pub fn connections() -> Vec<ConnectionAbility> {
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
        ConnectionAbility {
            kind: ConnectionKind::DInput,
            supported: true,
            buttons_sticks: false,
            battery: BatteryKind::None,
            read_settings: false,
            change_settings: false,
            rings: false,
            tried: false,
        },
    ]
}

impl Personality {
    /// The product id this personality enumerates under.
    pub const fn product_id(self) -> u16 {
        match self {
            Personality::Idle => codec::PID_IDLE,
            Personality::XInput => codec::PID_XINPUT,
            Personality::DInput | Personality::Bluetooth => codec::PID_DINPUT,
        }
    }

    /// The connection kind reported for this personality (#1155).
    pub const fn connection_kind(self) -> ConnectionKind {
        match self {
            Personality::XInput => ConnectionKind::ReceiverOrCable,
            Personality::Idle => ConnectionKind::Receiver,
            Personality::Bluetooth => ConnectionKind::Bluetooth,
            Personality::DInput => ConnectionKind::DInput,
        }
    }

    /// What the adapter calls this personality.
    pub const fn label(self) -> &'static str {
        match self {
            Personality::Idle => "2.4G receiver, idle",
            Personality::XInput => "XInput",
            Personality::DInput => "DInput",
            Personality::Bluetooth => "Bluetooth",
        }
    }

    /// The usage page of the vendor collection, when this personality has one.
    pub const fn vendor_usage_page(self) -> Option<u16> {
        match self {
            Personality::Idle => Some(VENDOR_USAGE_PAGE_IDLE),
            Personality::XInput => Some(VENDOR_USAGE_PAGE_XINPUT),
            // The receiver's DInput descriptor has no `0x81` output report (research 5.1).
            Personality::DInput => None,
            // Over Bluetooth Windows lists the gamepad collection alone (#566).
            Personality::Bluetooth => None,
        }
    }

    /// True when the pad's input comes through the HID gamepad collection: the DInput
    /// personality and Bluetooth.
    pub const fn reads_gamepad_collection(self) -> bool {
        matches!(self, Personality::DInput | Personality::Bluetooth)
    }
}

/// The GUID of the Bluetooth HID service (`0x1812`). Windows puts it in the path of every
/// HID-over-GATT collection, which is how a pad over Bluetooth is told from one on a cable.
pub const HOGP_SERVICE: &str = "00001812-0000-1000-8000-00805f9b34fb";

/// What a settings read answers over Bluetooth (#566): the link carries the pad's input and
/// battery, and no vendor channel.
pub const BLUETOOTH_NO_SETTINGS: &str = "Over Bluetooth the pad sends its buttons, sticks, triggers and battery only. \
Its profiles, button map and stick ranges can be read and changed through the 2.4G receiver or a USB cable.";

/// What the pad answers in the DInput personality, where it shows no vendor channel.
pub const DINPUT_NO_SETTINGS: &str = "DirectInput mode has not been tried on a real controller yet, \
so its settings cannot be read or changed here. Switch it to XInput mode and connect through the 2.4G receiver or a USB cable.";

/// What the pad answers when the slot its image names does not exist: it holds no saved profile
/// for the mode it is in, and everything else in the image is erased flash (#1089).
macro_rules! no_profile {
    ($mode:expr) => {
        concat!(
            "This controller has no saved profile for the mode it is in",
            $mode,
            ", so there are no settings to show and its ring lights cannot be set."
        )
    };
}

/// Why kept values are not changeable when the mode they were read in was not kept with them
/// (values an earlier version kept), until a read says the mode (#1205).
pub const MODE_NOT_KNOWN: &str = "canvas-rgb does not know which mode this controller was in when these \
settings were read, so they cannot be changed. Press Read again.";

/// What is said when the pad came back after a power cycle with a different or empty image than
/// the one canvas-rgb last committed (#1205).
pub const LAST_CHANGE_NOT_KEPT: &str = "The controller did not keep the last change.";

/// The stored mode of an image or its first chunk. A chunk too short to say reads as an unknown
/// mode, so that nothing is written.
fn mode_of(head: &[u8]) -> u16 {
    head.get(codec::MODE..codec::MODE + 2).map_or(u16::MAX, |b| u16::from_le_bytes([b[0], b[1]]))
}

/// The stored mode for DInput (#1205).
const MODE_DINPUT: u16 = 1;

/// The stored mode of a pad on XInput.
const MODE_XINPUT: u16 = 3;

/// A write or a copy goes only to a pad in the mode it was made in, and only when canvas-rgb can
/// write that mode (#1205): both DInput (1) and XInput (3) are written, each to its own store.
/// `want` is the mode of the image or copy, `live` the pad's.
fn check_live(live: u16, want: Option<u16>) -> Result<(), AdapterError> {
    if live != MODE_DINPUT && live != MODE_XINPUT {
        let named = codec::mode_name(live).map(|n| format!(" ({n})")).unwrap_or_default();
        return Err(refuse(format!(
            "This controller is in a mode canvas-rgb cannot write to{named}, so nothing was written."
        )));
    }
    match want {
        Some(want) if want != live => {
            let name = |mode| codec::mode_name(mode).unwrap_or("an unknown");
            Err(refuse(format!(
                "This copy was made in {} mode and the controller is in {} mode, so nothing was written.",
                name(want),
                name(live)
            )))
        }
        _ => Ok(()),
    }
}

/// [`no_profile!`] with the mode the image stores, named only when [`codec::mode_name`] knows it.
fn no_profile_words(img: &[u8]) -> &'static str {
    match codec::stored_mode(img) {
        Some("Switch Pro") => no_profile!(" (Switch Pro)"),
        Some("DInput") => no_profile!(" (DInput)"),
        Some("Mac") => no_profile!(" (Mac)"),
        Some("XInput") => no_profile!(" (XInput)"),
        Some("Extend") => no_profile!(" (Extend)"),
        _ => no_profile!(""),
    }
}

/// What a read of an idle receiver answers.
const RECEIVER_IDLE: &str = "The 2.4G receiver is plugged in, but no controller is linked to it. \
Turn the controller on in 2.4G mode, then press Read again.";

/// A pad that did not answer a read.
const PAD_SILENT: &str = "The controller did not answer properly, so its settings were not read. \
Press a button on it to wake it, then press Read again.";

/// Returned when a second create-profile call arrives while one is already in flight (#1172).
pub const CREATE_IN_PROGRESS: &str = "A profile is already being created on this controller.";

/// A change that does not fit what the pad holds.
const NOT_IN_PROFILE: &str = "The controller's saved profile does not take that change, so nothing was changed. \
Press Read again, then check the profile in 8BitDo's own software.";

/// Why a connection carries no settings, when it carries none. `has_vendor` says whether the
/// opener found a vendor channel for the personality.
fn no_settings(personality: Personality, has_vendor: bool) -> Option<&'static str> {
    match personality {
        Personality::Bluetooth => Some(BLUETOOTH_NO_SETTINGS),
        Personality::DInput if !has_vendor => Some(DINPUT_NO_SETTINGS),
        _ => None,
    }
}

/// True when a HID path is a HID-over-GATT (Bluetooth LE) collection.
pub fn is_bluetooth_path(path: &[u8]) -> bool {
    String::from_utf8_lossy(path).to_ascii_lowercase().contains(HOGP_SERVICE)
}

// ------------------------------------------------------------------------------------ transport

/// Reads the input reports of a HID collection.
pub trait InputTransport: Send + Sync {
    /// Reads one input report into `buf`. `Ok(0)` means nothing arrived within `timeout_ms`.
    fn read_input(&mut self, buf: &mut [u8], timeout_ms: i32) -> Result<usize, String>;
}

/// The vendor channel: output reports in, input reports out.
pub trait VendorTransport: InputTransport {
    /// Sends one output report (byte 0 is the report id).
    fn send_report(&mut self, data: &[u8]) -> Result<(), String>;
}

/// The collections the paddle experiment opens: a label and the handle.
pub type OpenedCollections = Vec<(String, Box<dyn InputTransport>)>;

/// Finds and opens the pad's collections.
pub trait Opener: Send + Sync {
    /// Every personality the device is showing, the pad's first.
    fn personalities(&self) -> Vec<Personality>;
    /// True when `personality` shows a vendor channel. An enumeration: nothing is opened.
    fn has_vendor(&self, personality: Personality) -> bool {
        personality.vendor_usage_page().is_some()
    }
    /// Opens the vendor collection of `personality`. `Ok(None)` when it has none.
    fn open_vendor(&self, personality: Personality) -> Result<Option<Box<dyn VendorTransport>>, String>;
    /// Opens the gamepad collection of `personality`. `Ok(None)` when it has none.
    fn open_gamepad(
        &self,
        personality: Personality,
    ) -> Result<Option<Box<dyn InputTransport>>, String>;
    /// Opens every HID collection of the device, for the read-only paddle experiment.
    fn open_collections(&self) -> Result<OpenedCollections, String>;
}

/// `HidDevice` is `Send` but not `Sync`; the mutex supplies `Sync` (it is never contended).
struct HidCollection(std::sync::Mutex<hidapi::HidDevice>);

impl InputTransport for HidCollection {
    fn read_input(&mut self, buf: &mut [u8], timeout_ms: i32) -> Result<usize, String> {
        let dev = self.0.get_mut().map_err(|e| e.to_string())?;
        dev.read_timeout(buf, timeout_ms).map_err(|e| e.to_string())
    }
}

/// The vendor collection: the same handle, with the output report on top.
struct HidVendor(std::sync::Mutex<hidapi::HidDevice>);

impl InputTransport for HidVendor {
    fn read_input(&mut self, buf: &mut [u8], timeout_ms: i32) -> Result<usize, String> {
        let dev = self.0.get_mut().map_err(|e| e.to_string())?;
        dev.read_timeout(buf, timeout_ms).map_err(|e| e.to_string())
    }
}

impl VendorTransport for HidVendor {
    fn send_report(&mut self, data: &[u8]) -> Result<(), String> {
        let dev = self.0.get_mut().map_err(|e| e.to_string())?;
        // The report goes out over the interrupt OUT endpoint. hidapi pads it to the collection's
        // `OutputReportByteLength`, which is the 64 bytes this channel uses, so the length it is
        // given is the length that goes out.
        dev.write(data).map(|_| ()).map_err(|e| e.to_string())
    }
}

/// What the opener needs from a HID context: `hidapi::HidApi` in the product, a counting fake in
/// the tests.
trait HidSource: crate::attack_shark_x6::hid_cache::Scan {
    /// The path of the first collection with this product id, usage page and usage.
    fn find_path(&self, product_id: u16, usage_page: u16, usage: u16) -> Option<std::ffi::CString>;
    /// True when any collection has this product id.
    fn has_product(&self, product_id: u16) -> bool;
    /// True when a collection with this product id is a HID-over-GATT (Bluetooth LE) one.
    fn has_bluetooth_product(&self, _product_id: u16) -> bool {
        false
    }
    /// Opens a vendor collection.
    fn open_vendor_at(&self, path: &std::ffi::CStr) -> Result<Box<dyn VendorTransport>, String>;
    /// Opens a gamepad collection.
    fn open_gamepad_at(&self, path: &std::ffi::CStr) -> Result<Box<dyn InputTransport>, String>;
    /// Opens every collection of the vendor that will open.
    fn open_all(&self) -> OpenedCollections;
}

impl HidSource for hidapi::HidApi {
    fn find_path(&self, product_id: u16, usage_page: u16, usage: u16) -> Option<std::ffi::CString> {
        self.device_list()
            .find(|d| {
                d.vendor_id() == VENDOR_ID
                    && d.product_id() == product_id
                    && d.usage_page() == usage_page
                    && d.usage() == usage
            })
            .map(|d| d.path().to_owned())
    }

    fn has_product(&self, product_id: u16) -> bool {
        self.device_list().any(|d| d.product_id() == product_id)
    }

    fn has_bluetooth_product(&self, product_id: u16) -> bool {
        self.device_list().any(|d| {
            d.vendor_id() == VENDOR_ID
                && d.product_id() == product_id
                && is_bluetooth_path(d.path().to_bytes())
        })
    }

    fn open_vendor_at(&self, path: &std::ffi::CStr) -> Result<Box<dyn VendorTransport>, String> {
        let dev = self.open_path(path).map_err(|e| e.to_string())?;
        Ok(Box::new(HidVendor(std::sync::Mutex::new(dev))))
    }

    fn open_gamepad_at(&self, path: &std::ffi::CStr) -> Result<Box<dyn InputTransport>, String> {
        let dev = self.open_path(path).map_err(|e| e.to_string())?;
        Ok(Box::new(HidCollection(std::sync::Mutex::new(dev))))
    }

    fn open_all(&self) -> OpenedCollections {
        let mut out: OpenedCollections = Vec::new();
        for d in self.device_list().filter(|d| d.vendor_id() == VENDOR_ID) {
            let label = format!(
                "pid={:04x} if={} up={:04x} u={:04x}",
                d.product_id(),
                d.interface_number(),
                d.usage_page(),
                d.usage()
            );
            match self.open_path(d.path()) {
                Ok(dev) => out.push((label, Box::new(HidCollection(std::sync::Mutex::new(dev))))),
                // Windows holds the keyboard and mouse collections exclusively: the research saw
                // the same (2.2d: "Keyboard/mouse collections unreadable (Windows exclusive)").
                Err(e) => tracing::warn!("the collection {label} cannot be opened: {e}"),
            }
        }
        out
    }
}

/// Finds the pad's collections with hidapi.
///
/// One HID context serves every call (`crate::attack_shark_x6::hid_cache`): each step of a
/// connect used to build its own `HidApi`, which scans every HID device on the machine
/// (issue #7). Every method looks up through `with_retry`: a miss or a failed open on an old list
/// rescans once per ttl, so a replugged pad is found.
struct HidOpener<S: HidSource = hidapi::HidApi> {
    cache: crate::attack_shark_x6::hid_cache::HidCache<S>,
}

impl<S: HidSource> Default for HidOpener<S> {
    fn default() -> Self {
        Self { cache: Default::default() }
    }
}

impl<S: HidSource> Opener for HidOpener<S> {
    fn personalities(&self) -> Vec<Personality> {
        let found = self.cache.with_retry(|api| {
            let mut out = Vec::new();
            // The XInput personality: the vendor collection on the vendor page.
            if api.find_path(PRODUCT_ID_XINPUT, VENDOR_USAGE_PAGE_XINPUT, VENDOR_USAGE).is_some() {
                out.push(Personality::XInput);
            }
            // The pad over Bluetooth: the DInput product id on a HID-over-GATT path (#566).
            // Otherwise the DInput personality: the pad's own product id, on a cable.
            if api.has_bluetooth_product(PRODUCT_ID_DINPUT) {
                out.push(Personality::Bluetooth);
            } else if api.has_product(PRODUCT_ID_DINPUT) {
                out.push(Personality::DInput);
            }
            // The idle receiver: the vendor collection on the other vendor page.
            if api.find_path(PRODUCT_ID_IDLE, VENDOR_USAGE_PAGE_IDLE, VENDOR_USAGE).is_some() {
                out.push(Personality::Idle);
            }
            // No personality is a miss: it rescans once (per ttl) in case the pad just arrived.
            Ok((!out.is_empty()).then_some(out))
        });
        found.ok().flatten().unwrap_or_default()
    }

    fn has_vendor(&self, personality: Personality) -> bool {
        match personality {
            Personality::Bluetooth => false,
            // The wired pad in DInput mode may have a vendor collection on the XInput page, as
            // `open_vendor` looks for it.
            Personality::DInput => {
                let found = self.cache.with_retry(|api| {
                    let path =
                        api.find_path(PRODUCT_ID_DINPUT, VENDOR_USAGE_PAGE_XINPUT, VENDOR_USAGE);
                    Ok(Some(path.is_some()))
                });
                found.ok().flatten().unwrap_or(false)
            }
            Personality::Idle | Personality::XInput => true,
        }
    }

    fn open_vendor(
        &self,
        personality: Personality,
    ) -> Result<Option<Box<dyn VendorTransport>>, String> {
        // Over Bluetooth there is no vendor collection to look for (#566).
        if personality == Personality::Bluetooth {
            return Ok(None);
        }
        // The DInput personality has no vendor collection of its own; the wired pad in DInput
        // mode may still have one on the vendor page.
        let pages: &[u16] = match personality.vendor_usage_page() {
            Some(page) => &[page, VENDOR_USAGE_PAGE_XINPUT][..],
            None => &[VENDOR_USAGE_PAGE_XINPUT][..],
        };
        self.cache.with_retry(|api| {
            for page in pages {
                if let Some(path) = api.find_path(personality.product_id(), *page, VENDOR_USAGE) {
                    return api.open_vendor_at(&path).map(Some);
                }
            }
            Ok(None)
        })
    }

    fn open_gamepad(
        &self,
        personality: Personality,
    ) -> Result<Option<Box<dyn InputTransport>>, String> {
        // Only the DInput personality has a gamepad collection to read: in the XInput
        // personality the pad is an Xbox 360 class device and its input comes through the XInput
        // API, and the HID view Windows shows for it (IG_00) carries the Xbox report, not the
        // DInput one.
        if !personality.reads_gamepad_collection() {
            return Ok(None);
        }
        self.cache.with_retry(|api| {
            match api.find_path(personality.product_id(), GAMEPAD_USAGE_PAGE, GAMEPAD_USAGE) {
                None => Ok(None),
                Some(path) => api.open_gamepad_at(&path).map(Some),
            }
        })
    }

    fn open_collections(&self) -> Result<OpenedCollections, String> {
        // Nothing opened is a miss (stale paths all failed, or the pad just arrived): rescan once
        // per ttl and open again.
        let opened = self.cache.with_retry(|api| {
            let all = api.open_all();
            Ok((!all.is_empty()).then_some(all))
        })?;
        Ok(opened.unwrap_or_default())
    }
}

// ---------------------------------------------------------------------------------- the XInput API

/// The XInput API, loaded at run time: the crate needs no import library for it, and a machine
/// without XInput simply has no pad to read.
#[cfg(windows)]
mod xinput {
    use std::sync::OnceLock;

    use windows_sys::Win32::Foundation::HMODULE;
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };

    use super::codec::XState;

    /// `XINPUT_GAMEPAD`.
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct Gamepad {
        pub buttons: u16,
        pub left_trigger: u8,
        pub right_trigger: u8,
        pub thumb_lx: i16,
        pub thumb_ly: i16,
        pub thumb_rx: i16,
        pub thumb_ry: i16,
    }

    /// `XINPUT_STATE`.
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct State {
        pub packet: u32,
        pub gamepad: Gamepad,
    }

    /// `XINPUT_BATTERY_INFORMATION`.
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct BatteryInformation {
        pub battery_type: u8,
        pub battery_state: u8,
    }

    type GetState = unsafe extern "system" fn(u32, *mut State) -> u32;
    type GetBattery = unsafe extern "system" fn(u32, u8, *mut BatteryInformation) -> u32;

    /// The loaded API.
    pub struct Api {
        #[allow(dead_code)]
        module: HMODULE,
        get_state: GetState,
        get_battery: Option<GetBattery>,
    }

    // The library handle and the function pointers are only read, never moved between threads
    // while a call is in flight.
    unsafe impl Send for Api {}
    unsafe impl Sync for Api {}

    fn load_library(name: &str) -> Option<HMODULE> {
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        // System32 only (#659): the daemon runs as the user, so a planted DLL gains no
        // privilege, but XInput is a system DLL and the rest of the search path adds nothing.
        let handle =
            unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
        (!handle.is_null()).then_some(handle)
    }

    impl Api {
        /// The API, loaded once. `None` when no XInput library is on the machine.
        pub fn load() -> Option<&'static Api> {
            static API: OnceLock<Option<Api>> = OnceLock::new();
            API.get_or_init(|| {
                // The order the research's own poll script uses.
                for name in ["xinput1_4.dll", "xinput1_3.dll", "xinput9_1_0.dll", "xinput1_1.dll"]
                {
                    let Some(module) = load_library(name) else { continue };
                    let Some(state) =
                        (unsafe { GetProcAddress(module, c"XInputGetState".as_ptr().cast()) })
                    else {
                        continue;
                    };
                    let get_state: GetState = unsafe { std::mem::transmute(state) };
                    let battery =
                        unsafe { GetProcAddress(module, c"XInputGetBatteryInformation".as_ptr().cast()) };
                    let get_battery = if battery.is_some() {
                        Some(unsafe { std::mem::transmute::<
                            windows_sys::Win32::Foundation::FARPROC,
                            GetBattery,
                        >(battery) })
                    } else {
                        None
                    };
                    return Some(Api { module, get_state, get_battery });
                }
                None
            })
            .as_ref()
        }

        /// The state of one slot, when a pad is in it.
        pub fn state(&self, slot: u32) -> Option<XState> {
            let mut state = State::default();
            let rc = unsafe { (self.get_state)(slot, &mut state) };
            if rc != 0 {
                return None;
            }
            Some(XState {
                packet: state.packet,
                buttons: state.gamepad.buttons,
                lt: state.gamepad.left_trigger,
                rt: state.gamepad.right_trigger,
                lx: state.gamepad.thumb_lx,
                ly: state.gamepad.thumb_ly,
                rx: state.gamepad.thumb_rx,
                ry: state.gamepad.thumb_ry,
            })
        }

        /// The battery of one slot: the type and the state, when the API reports one.
        pub fn battery(&self, slot: u32) -> Option<(u8, u8)> {
            let get = self.get_battery?;
            let mut info = BatteryInformation::default();
            let rc = unsafe { get(slot, 0, &mut info) };
            if rc != 0 {
                return None;
            }
            // 0 is unknown and 1 is disconnected: neither is a battery.
            if info.battery_type == 0 || info.battery_type == 1 {
                return None;
            }
            Some((info.battery_type, info.battery_state))
        }
    }
}

/// Everywhere else there is no XInput API.
#[cfg(not(windows))]
mod xinput {
    use super::codec::XState;

    /// A stand-in for the API that is never there.
    pub struct Api;

    impl Api {
        /// No XInput outside Windows.
        pub fn load() -> Option<&'static Api> {
            None
        }

        /// No pad outside Windows.
        pub fn state(&self, _slot: u32) -> Option<XState> {
            None
        }

        /// No battery outside Windows.
        pub fn battery(&self, _slot: u32) -> Option<(u8, u8)> {
            None
        }
    }
}

/// The XInput API, as the adapter uses it.
///
/// The real implementation talks to Windows; the tests put one in its place that answers
/// nothing, so a test never depends on what is plugged into the machine.
pub trait XInputSource: Send + Sync {
    /// The state of one slot, when a pad is in it.
    fn state(&self, slot: u32) -> Option<XState>;
    /// The battery of one slot: the type and the state.
    fn battery(&self, slot: u32) -> Option<(u8, u8)>;
}

/// The real XInput API.
struct SystemXInput;

impl XInputSource for SystemXInput {
    fn state(&self, slot: u32) -> Option<XState> {
        xinput::Api::load().and_then(|api| api.state(slot))
    }

    fn battery(&self, slot: u32) -> Option<(u8, u8)> {
        xinput::Api::load().and_then(|api| api.battery(slot))
    }
}

// ---------------------------------------------------------------------------------- property keys

const KEY_ACTIVE_PROFILE: &str = "active-profile";
const KEY_BUTTON_PREFIX: &str = "button-";
const KEY_PADDLE_PREFIX: &str = "paddle-";

/// The property key of a profile's "in use" mark.
fn in_use_key(profile: usize) -> String {
    format!("profile-{}-in-use", profile + 1)
}

/// The property key of a profile's paddle slot.
fn paddle_key(profile: usize, slot: usize) -> String {
    format!("profile-{}-paddle-{}", profile + 1, slot + 1)
}

/// The property key of a button-map slot.
fn button_key(slot: usize) -> String {
    format!("{KEY_BUTTON_PREFIX}{}", codec::MAP_SLOT_NAMES[slot])
}

/// The labels of the range rows, in the order of [`codec::RANGE_ROWS`].
const RANGE_LABELS: [&str; 8] = [
    "Left stick range start (%)",
    "Left stick range end (%)",
    "Right stick range start (%)",
    "Right stick range end (%)",
    "Left trigger range start (%)",
    "Left trigger range end (%)",
    "Right trigger range start (%)",
    "Right trigger range end (%)",
];

/// The property keys this adapter cannot write yet.
fn read_only() -> Vec<String> {
    let mut out = vec![KEY_ACTIVE_PROFILE.to_string()];
    for profile in 0..codec::PROFILES {
        out.push(in_use_key(profile));
        out.push(format!("profile-{}-vibration-left", profile + 1));
        out.push(format!("profile-{}-vibration-right", profile + 1));
    }
    for slot in 0..codec::EXTRA_BUTTON_FIRST {
        out.push(button_key(slot));
    }
    out
}

/// The profile and the map slot a paddle key stands for: `profile-2-paddle-3` is profile 2's
/// third paddle, which is the vendor's map slot 20.
fn paddle_slot(key: &str) -> Option<(usize, usize)> {
    let rest = key.strip_prefix("profile-")?;
    let (profile, suffix) = rest.split_once('-')?;
    let profile: usize = profile.parse().ok()?;
    let slot = suffix.strip_prefix(KEY_PADDLE_PREFIX)?.parse::<usize>().ok()?;
    if !(1..=codec::PROFILES).contains(&profile) || !(1..=4).contains(&slot) {
        return None;
    }
    Some((profile - 1, codec::EXTRA_BUTTON_FIRST + slot - 1))
}

/// The settings the pad holds that this adapter does not report as values.
fn unreported() -> Vec<String> {
    let mut out = Vec::new();
    for profile in 0..codec::PROFILES {
        let n = profile + 1;
        // The name is text, and the property model has no text kind.
        out.push(format!("profile-{n}-name"));
        // The ring themes are colour words whose byte order is UNKNOWN (research 5.4).
        out.push(format!("profile-{n}-ring-theme"));
        // The macro records, the gyro mapping and the special-feature bits: their encodings are
        // not settled (research U8).
        out.push(format!("profile-{n}-macros"));
        out.push(format!("profile-{n}-gyro-mapping"));
        out.push(format!("profile-{n}-special-features"));
        // The XInput rumble range: the motor strengths are the ones the vendor shows.
        out.push(format!("profile-{n}-xinput-rumble-range"));
    }
    // The linear/tactile trigger switch is on the pad, not in the image.
    out.push("trigger-mode".into());
    // The identify reply carries one byte whose scale is UNKNOWN (research U3).
    out.push("firmware-version".into());
    // The XInput API has no percent and no charging flag.
    out.push("battery-percent".into());
    out
}

/// Why a property cannot be written yet.
fn read_only_reason(key: &str) -> &'static str {
    if key == KEY_ACTIVE_PROFILE {
        "The controller changes it with its own profile button."
    } else if key.starts_with(KEY_BUTTON_PREFIX) || key.contains("vibration") {
        "It is shown for information only; canvas-rgb cannot write it."
    } else if key.contains("in-use") {
        "This is the vendor app's mark of a record in use, not a setting."
    } else {
        "Changing it is not supported yet."
    }
}

/// Checks one value against the property's kind: the right shape, and inside the range or the
/// option list.
fn check_value(def: &PropertyDef, value: &PropValue) -> Result<(), AdapterError> {
    match (&def.kind, value) {
        (PropKind::Number { min, max, step, .. }, PropValue::Number(n)) => {
            if *n < *min || *n > *max {
                return Err(refuse(format!("{} is {n}; it takes {min} to {max}.", def.label)));
            }
            if *step > 0.0 && ((*n - *min) / *step).fract() != 0.0 {
                return Err(refuse(format!("{} is {n}; it takes steps of {step}.", def.label)));
            }
            Ok(())
        }
        (PropKind::Choice { options, .. }, PropValue::Choice(c)) => {
            if options.iter().any(|o| o == c) {
                Ok(())
            } else {
                Err(refuse(format!("{} does not offer that option. Pick one the page offers.", def.label)))
            }
        }
        (PropKind::Color { .. }, PropValue::Color(_)) => Ok(()),
        (PropKind::Bool { .. }, PropValue::Bool(_)) => Ok(()),
        (PropKind::Hue { .. }, PropValue::Hue(_)) => Ok(()),
        (PropKind::Angle { .. }, PropValue::Angle(_)) => Ok(()),
        _ => Err(wrong_kind(&def.label)),
    }
}

/// A value of the wrong shape: name the setting by its label, never by its internal key (#572).
fn wrong_kind(label: &str) -> AdapterError {
    refuse(format!("{label} does not take that kind of value. Pick another value."))
}

/// A write the pad refused to take: the detail is in the log (#572).
fn refused_write() -> AdapterError {
    refuse("The controller did not take the change. Check that it is connected, then try again.")
}

fn refuse(message: impl Into<String>) -> AdapterError {
    AdapterError::Protocol(message.into())
}

/// A change the codec cannot build from the pad's image: why goes to the log.
fn not_in_profile(why: String) -> AdapterError {
    tracing::warn!("the change could not be built from the pad's profile: {why}");
    refuse(NOT_IN_PROFILE)
}

/// Windows would not open a collection: why goes to the log.
fn not_opened(why: String) -> AdapterError {
    tracing::warn!("the pad could not be opened: {why}");
    refuse("Windows could not open the controller. Close other programs that use it, then press Read again.")
}

fn join_error(e: tokio::task::JoinError) -> AdapterError {
    tracing::error!("the pad blocking task failed: {e}");
    refuse("Something went wrong inside canvas-rgb while it talked to the controller. Try again.")
}

// ------------------------------------------------------------------------------------- the timing

/// The quiet times the pad needs between its calls.
#[derive(Clone, Copy, Debug)]
struct Pace {
    /// How long one poll waits for a reply.
    poll_ms: i32,
    /// How long to wait between two chunks of the profile read.
    chunk_pause: Duration,
    /// How long to wait between a field write and the commit (research 5.3: about 100 ms).
    write_pause: Duration,
    /// How long the vendor's write wrapper waits after `Reportstate(0)` and before
    /// `Reportstate(1)` (30 ms, `Ultimate2_4Advance2.excerpt.cs`, the static write wrappers).
    session_pause: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            poll_ms: 100,
            chunk_pause: Duration::from_millis(30),
            write_pause: Duration::from_millis(100),
            session_pause: Duration::from_millis(30),
        }
    }
}

/// How many times a chunk is asked for before the read gives up.
const ATTEMPTS: u32 = 3;
/// How many times a reply is polled for one attempt.
const POLLS: u32 = 4;

/// How long the paddle experiment measures the pad's idle heartbeat before it starts counting
/// candidates.
///
/// Three seconds: the pad's own events come about every two seconds (research 3.4 for the mouse,
/// the same dongle rhythm here), so three seconds covers one and a half of them.
pub const IDLE_WINDOW: Duration = Duration::from_secs(3);

// ------------------------------------------------------------------------------- the profile read

/// Reads the whole profile image: 36 chunks of 45 bytes.
///
/// Blocking: call it from `spawn_blocking`. A chunk that is not answered ends the read with the
/// reason the pad gave.
fn read_image(vendor: &mut dyn VendorTransport, pace: Pace) -> Result<Vec<u8>, AdapterError> {
    read_image_raw(vendor, pace).map(|(img, _)| img)
}

/// One chunk of the profile read: its bytes and the raw reply that carried them.
fn read_chunk(
    vendor: &mut dyn VendorTransport,
    pace: Pace,
    offset: usize,
) -> Result<(Vec<u8>, Vec<u8>), AdapterError> {
    let len = codec::CHUNK.min(codec::IMAGE_LEN - offset);
    let request = codec::read_request(offset).map_err(refuse)?;
    let mut last = String::from("no reply");
    for attempt in 1..=ATTEMPTS {
        vendor
            .send_report(&request)
            .map_err(|e| io_failure(format!("the read request for chunk {offset:#x} failed: {e}")))?;
        for _ in 0..POLLS {
            let mut buf = [0u8; codec::REPORT_LEN];
            let n = vendor
                .read_input(&mut buf, pace.poll_ms)
                .map_err(|e| io_failure(format!("the reply to chunk {offset:#x} failed: {e}")))?;
            if n == 0 {
                continue;
            }
            match codec::parse_read_reply(&buf[..n], len, offset) {
                Ok(data) => return Ok((data.to_vec(), buf[..n].to_vec())),
                Err(why) => last = why,
            }
        }
        tracing::warn!(offset = offset, attempt, "{}", last);
    }
    tracing::warn!(offset = format!("{offset:#x}"), reason = %last, "the pad did not answer a read request");
    Err(refuse("The controller did not answer, so its settings were not read. Press Read again."))
}

/// The profile read, keeping the raw reply of every chunk (the ring probe prints and saves them).
///
/// Returns the image and the accepted replies, one per chunk, in order.
fn read_image_raw(
    vendor: &mut dyn VendorTransport,
    pace: Pace,
) -> Result<(Vec<u8>, Vec<Vec<u8>>), AdapterError> {
    let mut img = Vec::with_capacity(codec::IMAGE_LEN);
    let mut replies: Vec<Vec<u8>> = Vec::new();
    while img.len() < codec::IMAGE_LEN {
        let (data, reply) = read_chunk(vendor, pace, img.len())?;
        replies.push(reply);
        img.extend_from_slice(&data);
        if img.len() < codec::IMAGE_LEN {
            std::thread::sleep(pace.chunk_pause);
        }
    }
    Ok((img, replies))
}

// ------------------------------------------------------------------------------ the write session

/// Waits for the pad's acknowledgement of request word `want` and checks it.
///
/// Blocking. A reply that answers another request word, or no reply at all, is an error: the
/// caller stops there.
fn await_ack(
    vendor: &mut dyn VendorTransport,
    pace: Pace,
    want: u16,
    what: &str,
) -> Result<(), AdapterError> {
    for _ in 0..POLLS {
        let mut buf = [0u8; codec::REPORT_LEN];
        let n = vendor.read_input(&mut buf, pace.poll_ms).map_err(|e| {
            tracing::warn!(what, error = %e, "the pad's acknowledgement could not be read");
            refuse("The controller stopped answering during the change. Check that it is connected, then press Read again.")
        })?;
        if n == 0 {
            continue;
        }
        return codec::parse_ack_reply(&buf[..n], want).map_err(|why| {
            tracing::warn!(what, reason = %why, reply = %codec::hex(&buf[..n]), "the pad's acknowledgement was wrong");
            refuse("The controller sent an unexpected answer during the change. Press Read again to see what it holds.")
        });
    }
    tracing::warn!(what, "the pad sent no acknowledgement");
    Err(refuse("The controller did not answer the change. Press Read again to see what it holds."))
}

/// The most queued reports thrown away in one go. A queue that still holds one after that many is
/// not empty.
const DRAIN_MAX: usize = 64;

/// Throws away anything the pad has already queued (a late answer to `Reportstate`, or to an
/// earlier read), so it cannot be mistaken for the reply to what is sent next. False when the
/// queue did not run dry within [`DRAIN_MAX`] reports.
fn drain_input(vendor: &mut dyn VendorTransport, pace: Pace) -> bool {
    for _ in 0..DRAIN_MAX {
        let mut buf = [0u8; codec::REPORT_LEN];
        match vendor.read_input(&mut buf, pace.poll_ms) {
            Ok(n) if n > 0 => {
                tracing::info!(raw = %codec::hex(&buf[..n]), "a queued pad report is dropped before the write");
            }
            _ => return true,
        }
    }
    false
}

/// Why a write session did not go through.
#[derive(Debug)]
enum SessionError {
    /// The gate refused: no session, no chunk and no commit went out.
    Refused(AdapterError),
    /// The session had started, so the pad may hold some of it.
    Failed(AdapterError),
}

/// How many times the platform-select request (`0x14`) is sent while no reply comes.
const PLATFORM_SELECT_TRIES: u32 = 3;

/// Sends the platform-select request (`0x14`) with `mode` and requires a positive reply.
///
/// A wrong or negative reply refuses at once. With no reply at all after three sends, XInput
/// mode goes on: the target starts at XInput and a connection that carries no `0x14` cannot have
/// changed it (whether a 2.4G receiver carries it is UNKNOWN). In DInput mode a missing reply
/// always refuses. `after_chunks` shapes the error: after chunks were sent a failure is a
/// failed session, otherwise it is a refusal before any write.
fn send_platform_select(
    vendor: &mut dyn VendorTransport,
    pace: Pace,
    mode: u16,
    after_chunks: bool,
) -> Result<(), SessionError> {
    let problem = |what: &str| {
        if after_chunks {
            SessionError::Failed(refuse(format!(
                "{what}, so the change was not saved. Press Read again to see what it holds."
            )))
        } else {
            SessionError::Refused(refuse(format!(
                "{what}, so nothing was written. Press Read again."
            )))
        }
    };
    let select = codec::platform_select_request(mode);
    for attempt in 1..=PLATFORM_SELECT_TRIES {
        tracing::info!(mode, attempt, raw = %codec::hex(&select), "the pad platform select goes out");
        vendor.send_report(&select).map_err(|e| {
            tracing::warn!(error = %e, "the pad refused the platform select");
            problem("The controller did not take the mode switch")
        })?;
        for _ in 0..POLLS {
            let mut buf = [0u8; codec::REPORT_LEN];
            let n = vendor.read_input(&mut buf, pace.poll_ms).map_err(|e| {
                tracing::warn!(error = %e, "the pad's platform-select reply could not be read");
                problem("The controller stopped answering the mode switch")
            })?;
            if n == 0 {
                continue;
            }
            match codec::parse_platform_select_reply(&buf[..n]) {
                Ok(()) => return Ok(()),
                Err(why) => {
                    tracing::warn!(reason = %why, reply = %codec::hex(&buf[..n]), "the pad's platform-select reply was wrong");
                    return Err(problem("The controller sent an unexpected answer to the mode switch"));
                }
            }
        }
        tracing::warn!(attempt, mode, "the pad did not answer the platform select");
    }
    if mode == MODE_XINPUT {
        tracing::warn!(
            "the pad sent no reply to the platform select in XInput mode; going on, as the target starts at XInput"
        );
        Ok(())
    } else {
        Err(problem("The controller did not answer the mode switch"))
    }
}

/// A whole image with the write chunks of `packets` applied: what the pad's memory holds after the
/// session's writes.
fn image_after_packets(image: &[u8], packets: &[Vec<u8>]) -> Vec<u8> {
    let mut out = image.to_vec();
    for p in packets {
        if p.len() < codec::DATA_AT || p[0] != codec::OUT_ID || p[1] != 0x04 {
            continue;
        }
        let word = u16::from_le_bytes([p[2], p[3]]);
        if word != codec::REQ_WRITE {
            continue;
        }
        let len_word = u32::from_le_bytes([p[6], p[7], p[8], p[9]]);
        let len = (len_word & 0xFFFF) as usize;
        let offset = u32::from_le_bytes([p[14], p[15], p[16], p[17]]) as usize;
        if codec::DATA_AT + len <= p.len() && offset + len <= out.len() {
            out[offset..offset + len].copy_from_slice(&p[codec::DATA_AT..codec::DATA_AT + len]);
        }
    }
    out
}

/// The mode the pad says it is in now, asked with the input queue empty so that a reply left over
/// from an earlier read cannot answer (#1205).
fn mode_now(vendor: &mut dyn VendorTransport, pace: Pace) -> Result<u16, AdapterError> {
    if !drain_input(vendor, pace) {
        return Err(refuse(
            "The controller keeps sending old answers, so nothing was written. Press Read again.",
        ));
    }
    read_chunk(vendor, pace, 0).map(|(head, _)| mode_of(&head))
}

/// The one gate of every write (#1205). The pad itself is asked which mode it is in, right before
/// the session, and nothing but that read goes out unless [`check_live`] allows the answer.
/// Returns that mode, which the pad has to read as again before the commit.
fn check_mode(
    vendor: &mut dyn VendorTransport,
    pace: Pace,
    want: Option<u16>,
) -> Result<u16, SessionError> {
    let live = mode_now(vendor, pace).map_err(|e| match e {
        // A report the pad would not take: told and treated as a refused start of a session.
        AdapterError::Io(_) => SessionError::Failed(refused_write()),
        _ => SessionError::Refused(refuse(
            "The controller did not answer, so nothing was written. Press Read again.",
        )),
    })?;
    check_live(live, want).map_err(SessionError::Refused)?;
    Ok(live)
}

/// One config write, bracketed the way the vendor's write wrappers bracket it
/// (`Ultimate2_4Advance2.excerpt.cs`, the static write wrappers): `Reportstate(0)`, 30 ms, the
/// write chunk(s), about 100 ms (research 5.3), the commit, 30 ms, `Reportstate(1)`.
///
/// All packets use the no-length framing (research 5.2). The pad's reply is read after every
/// write chunk (request word 1) and after the commit (request word 6); the commit is never sent
/// unless every write chunk got a good reply. `Reportstate(1)` is always sent last, even after a
/// failure. `packets` is the plan: the write chunks, then the commit.
///
/// Every write to the pad goes through here. [`check_mode`] runs before the first of it, selects
/// the store with `0x14`, and after the chunks asks the mode again: a pad that restarted in
/// between loaded a store and reset its write target. The store is selected again with that
/// confirmed mode and its reply is required, then the commit goes out at once (#1205).
fn write_session(
    vendor: &mut dyn VendorTransport,
    pace: Pace,
    packets: &[Vec<u8>],
    want: Option<u16>,
) -> Result<(), SessionError> {
    let Some((commit, writes)) = packets.split_last() else {
        return Ok(());
    };
    let at_commit = check_mode(vendor, pace, want)?;
    let outcome = (|| -> Result<(), SessionError> {
        vendor.send_report(&codec::report_state_request(0)).map_err(|e| {
            tracing::warn!(error = %e, "the pad refused the start of a write session");
            SessionError::Failed(refused_write())
        })?;
        std::thread::sleep(pace.session_pause);
        drain_input(vendor, pace);
        // The platform select picks which store the commit writes.
        send_platform_select(vendor, pace, at_commit, false)?;
        for (i, packet) in writes.iter().enumerate() {
            tracing::info!(raw = %codec::hex(packet), "the pad write goes out");
            vendor.send_report(packet).map_err(|e| {
                tracing::warn!(error = %e, "the pad refused a write chunk");
                SessionError::Failed(refused_write())
            })?;
            await_ack(vendor, pace, codec::REQ_WRITE, &format!("write chunk {}", i + 1))
                .map_err(SessionError::Failed)?;
        }
        std::thread::sleep(pace.write_pause);
        // The mode is asked again after the chunks: a pad that restarted in between loaded a
        // store, and a restart resets the write target to XInput even in the same mode. Select the
        // mode this read confirmed again and require its reply, then commit at once.
        let mode = mode_now(vendor, pace);
        let mode = match mode {
            Ok(m) if m == at_commit => m,
            other => {
                tracing::warn!(?other, expected = at_commit, "the pad's mode is not confirmed; no commit");
                return Err(SessionError::Failed(refuse(
                    "The controller changed or stopped answering during the change, so it was not saved. Press Read again to see what it holds.",
                )));
            }
        };
        send_platform_select(vendor, pace, mode, true)?;
        tracing::info!(raw = %codec::hex(commit), "the pad commit goes out");
        vendor.send_report(commit).map_err(|e| {
            tracing::warn!(error = %e, "the pad refused the write commit");
            SessionError::Failed(refused_write())
        })?;
        await_ack(vendor, pace, codec::REQ_COMMIT, "commit")
            .map_err(|e| {
                tracing::warn!(error = %e, "the write went out but the commit was not confirmed");
                SessionError::Failed(refuse(
                    "The change may be only partly on the controller. Press Read again to see what it holds.",
                ))
            })
            .map(|_| ())
    })();
    std::thread::sleep(pace.session_pause);
    let closing = vendor.send_report(&codec::report_state_request(1)).map_err(|e| {
        tracing::warn!(error = %e, "the pad refused the end of a write session");
        refused_write()
    });
    match (outcome, closing) {
        (Err(SessionError::Failed(e)), Err(c)) => {
            tracing::warn!(closing = %c, "the pad also refused the end of the write session");
            Err(SessionError::Failed(e))
        }
        (Err(SessionError::Refused(e)), Err(c)) => {
            tracing::warn!(closing = %c, "the pad also refused the end of the write session");
            Err(SessionError::Refused(e))
        }
        (Err(e), Ok(())) => Err(e),
        (Ok(()), Err(c)) => Err(SessionError::Failed(c)),
        (Ok(()), Ok(())) => Ok(()),
    }
}

/// The image as properties.
///
/// The pad holds three profiles and every profile has its own records, so the image is decoded
/// for all three. The button map is the active profile's: the research's writer covers the range
/// records only, so the map of the other profiles is not shown.
fn props_from_image(img: &[u8]) -> Result<Props, String> {
    let active = codec::active_profile(img).ok_or("the image names no active profile")?;
    let mut props = Props::new();
    props.insert(KEY_ACTIVE_PROFILE.into(), PropValue::Choice((active + 1).to_string()));
    for profile in 0..codec::PROFILES {
        let decoded = codec::decode_profile(img, profile)?;
        props.insert(in_use_key(profile), PropValue::Bool(decoded.in_use));
        // The ranges: the stored byte as a percentage of the travel.
        for (row, (_, _, _)) in codec::RANGE_ROWS.iter().enumerate() {
            let bytes = if row < 4 { decoded.stick } else { decoded.trigger };
            let percent = codec::byte_to_percent(bytes[row % 4]);
            props.insert(
                codec::range_key(profile, row_suffix(row)),
                PropValue::Number(percent),
            );
        }
        // The motor strengths. The vendor stores them as 0.0..1.0 in 0.2 steps, so they are shown
        // as the percent that is: 0, 20, 40, 60, 80 or 100. A value outside that is not a
        // strength the editor could show, so it is held inside the range.
        for (side, strength) in ["left", "right"].into_iter().zip(decoded.vibration) {
            let percent = if strength.is_finite() {
                ((f64::from(strength) * 100.0) / 20.0).round() * 20.0
            } else {
                0.0
            };
            props.insert(
                format!("profile-{}-vibration-{side}", profile + 1),
                PropValue::Number(percent.clamp(0.0, 100.0)),
            );
        }
        // The four extra buttons: the target each one produces.
        for slot in 0..4 {
            let mask = decoded.map[codec::EXTRA_BUTTON_FIRST + slot];
            props.insert(
                paddle_key(profile, slot),
                PropValue::Choice(codec::button_target(mask).to_string()),
            );
        }
    }
    // The button map of the active profile.
    let decoded = codec::decode_profile(img, active)?;
    for (slot, &mask) in decoded.map.iter().enumerate().take(codec::MAP_SLOTS) {
        if slot >= codec::EXTRA_BUTTON_FIRST {
            // The four extra buttons are in the per-profile sections.
            continue;
        }
        props.insert(button_key(slot), PropValue::Choice(codec::button_target(mask).to_string()));
    }
    Ok(props)
}

/// The suffix of the n-th range row.
fn row_suffix(row: usize) -> &'static str {
    codec::RANGE_ROWS[row].0
}

// ------------------------------------------------------------------------------ the shared handle

/// Where the daemon says how long the person has been away from the keyboard and mouse.
pub type IdleSource = Arc<dyn Fn() -> Duration + Send + Sync>;

/// What was last committed through this handle (#1205): the mode and hashes of the image before
/// and after the commit, with the active-slot bytes left out (a profile button changes them).
#[derive(Clone, Copy)]
struct Committed {
    mode: u16,
    before_hash: u64,
    after_hash: u64,
}

/// FNV-1a over the image bytes, leaving out the active-slot bytes (`cur_slot` at [`codec::CUR_SLOT`]):
/// the pad's profile button changes those and persists them without changing the profile.
/// Small, deterministic, no dependency.
fn hash_image(image: &[u8]) -> u64 {
    let slot = codec::CUR_SLOT..codec::CUR_SLOT + 2;
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for (i, &b) in image.iter().enumerate() {
        if slot.contains(&i) {
            continue;
        }
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}

struct HandleInner {
    /// The open vendor channel, or `None` while the pad's reads are off or the pad is away.
    slot: std::sync::Mutex<Option<Box<dyn VendorTransport>>>,
    /// The peripheral write gate: the daemon turns it with the pad's saved access.
    writes: std::sync::atomic::AtomicBool,
    /// True while the pad shows the personality that has a vendor channel (XInput).
    present: std::sync::atomic::AtomicBool,
    idle: std::sync::Mutex<Option<IdleSource>>,
    /// Whether a channel is open, as the last `open_with` or `close` left it. `is_open` reads
    /// this and never the slot, so an async task can ask while a session holds the lock.
    open: std::sync::atomic::AtomicBool,
    /// An open or a close that found the slot locked by a session. The next `with` takes it
    /// before it runs, and a session that was running when it arrived takes it as it ends.
    pending: std::sync::Mutex<Option<Pending>>,
    /// Set while the pad on this connection was last seen with no saved profile (#1089).
    no_profile: std::sync::Mutex<Option<NoProfile>>,
    /// True while a first-profile write is in progress on this handle (#1172 Rule 6).
    creating_profile: std::sync::atomic::AtomicBool,
    /// The mode the last image on this connection stored (#1205).
    mode: std::sync::Mutex<Option<u16>>,
    /// The last image committed through this handle and its mode (#1205).
    committed: std::sync::Mutex<Option<Committed>>,
    /// True once the pad has been away (channel closed or replaced) since that commit.
    away_since_commit: std::sync::atomic::AtomicBool,
    /// True when the first read after that away found a different or empty image.
    last_change_not_kept: std::sync::atomic::AtomicBool,
}

#[derive(Clone, Copy)]
struct NoProfile {
    words: &'static str,
    /// The rings have said so in the log.
    logged: bool,
}

/// A change of the channel that waited for the session in flight.
enum Pending {
    Open(Box<dyn VendorTransport>),
    Close,
}

/// The pad's vendor channel, shared.
///
/// The peripheral adapter owns the channel's life (it opens it when the pad's reads are turned on
/// and closes it when they are turned off, #127) and reads the settings through it. The ring
/// adapter writes its stills through the same channel and never opens a second one. One mutex
/// guards the channel, so a settings read, a write session and a still never interleave their
/// reports; each takes the lock for its whole session.
///
/// The handle also carries the two gates a ring write must obey: the peripheral **write gate**
/// (what `PERIPHERAL_ACCESS` turns on and off) and the **idle** reading, so a ring write waits
/// for the same quiet a settings read does. Cloning shares everything.
#[derive(Clone)]
pub struct VendorHandle {
    inner: Arc<HandleInner>,
}

impl Default for VendorHandle {
    fn default() -> Self {
        Self {
            inner: Arc::new(HandleInner {
                slot: std::sync::Mutex::new(None),
                writes: std::sync::atomic::AtomicBool::new(false),
                present: std::sync::atomic::AtomicBool::new(false),
                idle: std::sync::Mutex::new(None),
                open: std::sync::atomic::AtomicBool::new(false),
                pending: std::sync::Mutex::new(None),
                no_profile: std::sync::Mutex::new(None),
                creating_profile: std::sync::atomic::AtomicBool::new(false),
                mode: std::sync::Mutex::new(None),
                committed: std::sync::Mutex::new(None),
                away_since_commit: std::sync::atomic::AtomicBool::new(false),
                last_change_not_kept: std::sync::atomic::AtomicBool::new(false),
            }),
        }
    }
}

impl VendorHandle {
    /// A closed handle, with the write gate off.
    pub fn new() -> Self {
        Self::default()
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Box<dyn VendorTransport>>> {
        self.inner.slot.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// True while a vendor channel is open. **Never blocks**: it reads a flag, not the channel,
    /// so it answers at once while a session holds the lock.
    pub fn is_open(&self) -> bool {
        self.inner.open.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Puts `transport` in the handle. The peripheral adapter does this when it opens the pad.
    /// **Never blocks**: when a session holds the channel, the transport waits in a pending
    /// slot and the session in flight takes it as it ends.
    pub fn open_with(&self, transport: Box<dyn VendorTransport>) {
        if self.inner.open.load(std::sync::atomic::Ordering::SeqCst) {
            self.mark_away();
        }
        self.inner.open.store(true, std::sync::atomic::Ordering::SeqCst);
        self.set_no_profile(None);
        self.set_mode(None);
        self.change(Pending::Open(transport));
    }

    /// Closes the channel. **Never blocks**, as `open_with`: a session in flight finishes on the
    /// channel it has and then lets go of it.
    pub fn close(&self) {
        self.mark_away();
        self.inner.open.store(false, std::sync::atomic::Ordering::SeqCst);
        self.set_no_profile(None);
        self.set_mode(None);
        self.change(Pending::Close);
    }

    fn blank(&self) -> std::sync::MutexGuard<'_, Option<NoProfile>> {
        self.inner.no_profile.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What the last image on this connection said about having no saved profile. A repeat
    /// keeps the note that it was logged.
    fn set_no_profile(&self, words: Option<&'static str>) {
        let mut blank = self.blank();
        let logged = words.is_some() && blank.is_some_and(|b| b.logged);
        *blank = words.map(|words| NoProfile { words, logged });
    }

    /// The mode the last image on this connection stored, `None` while none was read.
    fn set_mode(&self, mode: Option<u16>) {
        *self.inner.mode.lock().unwrap_or_else(|e| e.into_inner()) = mode;
    }

    fn mode(&self) -> Option<u16> {
        *self.inner.mode.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The pad went away (its channel closed or was replaced) after the last commit.
    fn mark_away(&self) {
        let committed = self.inner.committed.lock().unwrap_or_else(|e| e.into_inner());
        if committed.is_some() {
            self.inner.away_since_commit.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// Remembers a successful commit: the mode and the images before and after it, with the
    /// active-slot bytes left out. The note about a lost change is not cleared: it lasts until
    /// the app restarts, or a new handle.
    fn remember_commit(&self, before: &[u8], after: &[u8]) {
        let mode = mode_of(after);
        *self.inner.committed.lock().unwrap_or_else(|e| e.into_inner()) = Some(Committed {
            mode,
            before_hash: hash_image(before),
            after_hash: hash_image(after),
        });
        self.inner.away_since_commit.store(false, std::sync::atomic::Ordering::SeqCst);
    }

    /// Compares an image read from the pad with the last commit. The note is set only when the
    /// pad went away and came back in the same mode showing the image from before the commit
    /// (not the committed one): the change went back. Any other image is somebody else's change:
    /// the remembered commit is forgotten and nothing is said. The note itself is never cleared
    /// here; it lasts until the app restarts.
    fn check_after_away(&self, image: &[u8]) {
        let mut committed = self.inner.committed.lock().unwrap_or_else(|e| e.into_inner());
        let Some(c) = *committed else { return };
        let away = self.inner.away_since_commit.load(std::sync::atomic::Ordering::SeqCst);
        let mode = mode_of(image);
        let hash = hash_image(image);
        if mode == c.mode && hash == c.after_hash {
            // The pad kept the change. Once it has been away and come back, stop watching it.
            if away {
                *committed = None;
                self.inner.away_since_commit.store(false, std::sync::atomic::Ordering::SeqCst);
            }
            return;
        }
        // Not what was committed: somebody else's change, or the pad went back to before.
        *committed = None;
        self.inner.away_since_commit.store(false, std::sync::atomic::Ordering::SeqCst);
        if away && mode == c.mode && hash == c.before_hash {
            self.inner.last_change_not_kept.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// Why the last change was not kept, when the check after a power cycle found that out. It
    /// lasts until the app restarts.
    fn change_note(&self) -> Option<&'static str> {
        self.inner
            .last_change_not_kept
            .load(std::sync::atomic::Ordering::SeqCst)
            .then_some(LAST_CHANGE_NOT_KEPT)
    }

    /// Why nothing can be read from or written to the profile, when the pad has none saved.
    fn no_profile(&self) -> Option<&'static str> {
        self.blank().map(|b| b.words)
    }

    /// The words to log, once per connection.
    fn take_no_profile_log(&self) -> Option<&'static str> {
        let mut blank = self.blank();
        let b = blank.as_mut().filter(|b| !b.logged)?;
        b.logged = true;
        Some(b.words)
    }

    /// Leaves `change` for the slot's next holder, then takes the slot itself if it is free.
    ///
    /// The change is set before the slot is tried, and a session looks at the pending slot after
    /// it lets go: either this call finds the slot free and applies the change, or the holder
    /// has not let go yet and sees the change when it does.
    fn change(&self, change: Pending) {
        *self.pending() = Some(change);
        self.settle();
    }

    fn pending(&self) -> std::sync::MutexGuard<'_, Option<Pending>> {
        self.inner.pending.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Applies a pending change if the slot is free; leaves it for the holder when it is not.
    fn settle(&self) {
        let slot = match self.inner.slot.try_lock() {
            Ok(slot) => slot,
            Err(std::sync::TryLockError::Poisoned(e)) => e.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return,
        };
        let mut slot = slot;
        let change = self.pending().take();
        self.apply(&mut slot, change);
    }

    fn apply(&self, slot: &mut Option<Box<dyn VendorTransport>>, change: Option<Pending>) {
        *slot = match change {
            Some(Pending::Open(transport)) => {
                if slot.is_some() {
                    self.mark_away();
                }
                Some(transport)
            }
            Some(Pending::Close) => {
                self.mark_away();
                None
            }
            None => return,
        };
        // Again here: the session this change waited for may have said it of the old channel.
        self.set_no_profile(None);
        self.set_mode(None);
    }

    /// Runs `f` with the channel to itself and returns what it returns; `None` when the channel is
    /// closed. **Blocking**: the lock is held for all of `f`, a whole read or write session, so
    /// call it from `spawn_blocking`.
    pub(crate) fn with<R>(&self, f: impl FnOnce(&mut dyn VendorTransport) -> R) -> Option<R> {
        let mut slot = self.slot();
        // An open or a close that came while the last session ran lands before this one starts.
        let pending = self.pending().take();
        self.apply(&mut slot, pending);
        let out = slot.as_mut().map(|transport| f(transport.as_mut()));
        drop(slot);
        // One that came during `f` lands now, so the channel does not stay as it was.
        self.settle();
        out
    }

    /// The peripheral write gate. False until the daemon turns it on with the pad's access; the
    /// ring adapter sends nothing while it is false.
    pub fn writes_enabled(&self) -> bool {
        self.inner.writes.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Turns the write gate on or off.
    pub fn set_writes_enabled(&self, on: bool) {
        self.inner.writes.store(on, std::sync::atomic::Ordering::SeqCst);
    }

    /// True while the pad shows a personality with a vendor channel. The ring device is listed
    /// while this holds.
    pub fn pad_present(&self) -> bool {
        self.inner.present.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn set_pad_present(&self, present: bool) {
        self.inner.present.store(present, std::sync::atomic::Ordering::SeqCst);
    }

    /// Where the idle time comes from. The daemon sets this to the same clock it reads the pad's
    /// settings by, so a ring write and a settings read wait for the same quiet.
    pub fn set_idle_source(&self, source: IdleSource) {
        *self.inner.idle.lock().unwrap_or_else(|e| e.into_inner()) = Some(source);
    }

    /// How long the person has been away from the keyboard and mouse, or `None` when no source
    /// is set (the ring adapter then sends nothing: it cannot tell the person is away).
    pub fn idle_for(&self) -> Option<Duration> {
        let source = self.inner.idle.lock().unwrap_or_else(|e| e.into_inner()).clone();
        source.map(|f| f())
    }
}

// -------------------------------------------------------------------------------- the adapter

/// The 8BitDo Ultimate 2 Wireless controller.
pub struct EightBitDoUltimate2 {
    opener: Arc<dyn Opener>,
    xinput: Arc<dyn XInputSource>,
    personality: Option<Personality>,
    /// Why the connection carries no settings, as the last enumeration found it.
    unavailable: Option<&'static str>,
    /// The personality the open handles were opened for.
    bound: Option<Personality>,
    vendor: VendorHandle,
    gamepad: Option<Box<dyn InputTransport>>,
    /// The failing gamepad read was warned about; a report that arrives ends the outage.
    read_warned: bool,
    /// False until a caller turns config writes on. Nothing is written to the hardware while it
    /// is false.
    writes_enabled: bool,
    pace: Pace,
    /// The image as last read.
    image: Option<Vec<u8>>,
    /// The last XInput state, so the extra-button signature can be seen.
    last_xinput: Option<XState>,
}

impl Default for EightBitDoUltimate2 {
    fn default() -> Self {
        Self::new()
    }
}

impl EightBitDoUltimate2 {
    /// The adapter for the 8BitDo Ultimate 2 Wireless.
    pub fn new() -> Self {
        Self {
            opener: Arc::new(HidOpener::<hidapi::HidApi>::default()),
            xinput: Arc::new(SystemXInput),
            personality: None,
            unavailable: None,
            bound: None,
            vendor: VendorHandle::new(),
            gamepad: None,
            read_warned: false,
            writes_enabled: false,
            pace: Pace::default(),
            image: None,
            last_xinput: None,
        }
    }

    /// The adapter over a vendor handle of the caller's, so the ring adapter can share the
    /// channel this adapter opens.
    pub fn with_handle(handle: VendorHandle) -> Self {
        Self { vendor: handle, ..Self::new() }
    }

    /// The adapter over a given opener: the tests of other crates run it on the fake pad. The
    /// XInput API is still the machine's.
    pub fn with_opener(opener: Arc<dyn Opener>) -> Self {
        Self { opener, ..Self::new() }
    }

    /// The shared vendor channel. Hand a clone to the ring adapter.
    pub fn vendor_handle(&self) -> VendorHandle {
        self.vendor.clone()
    }

    /// Turns config writes on or off. They are off until a caller says otherwise. The gate is
    /// shared with the ring adapter through the vendor handle.
    pub fn set_writes_enabled(&mut self, on: bool) {
        self.writes_enabled = on;
        self.vendor.set_writes_enabled(on);
    }

    /// The stable id of this pad.
    pub fn device_id(&self) -> DeviceId {
        DeviceId(format!("{ADAPTER_NAME}:{VENDOR_ID:04x}"))
    }

    /// The personality the pad is showing, when the adapter has found it.
    pub fn personality(&self) -> Option<Personality> {
        self.personality
    }

    /// Why the pad's settings cannot be read or changed over its current connection, in words
    /// for the person. `None` when they can, or when no pad has been seen.
    pub fn settings_unavailable(&self) -> Option<&'static str> {
        self.unavailable.or_else(|| self.no_saved_profile())
    }

    /// Why there are no settings when the connection carries them and the pad has no saved
    /// profile (#1089). Unlike a connection's reason, a later read can end it.
    pub fn no_saved_profile(&self) -> Option<&'static str> {
        match self.unavailable {
            Some(_) => None,
            None => self.vendor.no_profile(),
        }
    }

    /// The mode the last read on this connection found, by name (#1205). The daemon keeps it with
    /// the values it keeps.
    pub fn read_mode(&self) -> Option<&'static str> {
        self.vendor.mode().map(|m| codec::mode_name(m).unwrap_or("unknown"))
    }

    /// Why the last change was not kept, when the check after a power cycle found that out.
    pub fn change_note(&self) -> Option<&'static str> {
        self.vendor.change_note()
    }

    /// Why settings that are shown cannot be changed (#1205): the mode behind the values on show
    /// is not known (values an earlier version kept). `kept_mode` is the mode kept with those
    /// values, for a connection that has not read the pad yet. `None` when changes are allowed.
    pub fn changes_blocked(&self, kept_mode: Option<&str>) -> Option<&'static str> {
        match self.read_mode().or(kept_mode) {
            Some(_) => None,
            None => Some(MODE_NOT_KNOWN),
        }
    }

    /// True when the pad is on the cable or 2.4G receiver and the last read saw a blank image
    /// with a known mode (#1172).
    pub fn can_create_profile(&self) -> bool {
        self.bound == Some(Personality::XInput)
            && self.unavailable.is_none()
            && self.no_saved_profile().is_some_and(|w| w.contains('('))
    }

    /// Creates a first saved profile on a controller whose fresh read shows a blank image (#1172).
    ///
    /// Rules enforced here, right before the write:
    /// 1. Only one create may run at a time on the same [`VendorHandle`].
    /// 2. Writes must be enabled, the pad must be on XInput (cable or 2.4G receiver), a fresh read
    ///    must show a blank image, and its mode must be one [`codec::mode_name`] knows.
    /// 3. The old image is saved to `backup_path`, synced to disk, and read back and compared byte
    ///    for byte before the first write chunk goes out.
    /// 4. The write reuses [`ring::put_and_verify_for`] (chunking, commit, byte-for-byte read-back
    ///    and exact restore).
    ///
    /// Returns the mode name the controller reported.
    pub async fn create_profile(
        &mut self,
        device: &DeviceId,
        backup_path: &std::path::Path,
        dry_run: bool,
    ) -> Result<String, AdapterError> {
        self.create_profile_inner(device, backup_path, dry_run, s3::save_and_verify_backup)
            .await
    }

    async fn create_profile_inner(
        &mut self,
        device: &DeviceId,
        backup_path: &std::path::Path,
        dry_run: bool,
        save_backup: impl FnOnce(&std::path::Path, &probe::ProfileCapture) -> Result<(), String>
            + Send
            + 'static,
    ) -> Result<String, AdapterError> {
        self.check_id(device)?;
        // Rule 6: prevent concurrent create-profile writes on the same controller handle.
        if self
            .vendor
            .inner
            .creating_profile
            .compare_exchange(
                false,
                true,
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::SeqCst,
            )
            .is_err()
        {
            return Err(AdapterError::Unsupported(CREATE_IN_PROGRESS));
        }
        struct CreateGuard(VendorHandle);
        impl Drop for CreateGuard {
            fn drop(&mut self) {
                self.0
                    .inner
                    .creating_profile
                    .store(false, std::sync::atomic::Ordering::SeqCst);
            }
        }
        let _guard = CreateGuard(self.vendor.clone());

        self.rebind_if_personality_changed().await?;
        if self.bound != Some(Personality::XInput) {
            return Err(refuse(
                "A profile can only be created through the 2.4G receiver or a USB cable.",
            ));
        }
        if !self.vendor.is_open() {
            return Err(self.not_connected());
        }
        if !self.vendor.writes_enabled() {
            return Err(AdapterError::Unsupported(
                "Changes are turned off for this controller. Turn Change on, then try again.",
            ));
        }

        let pace = self.pace;
        let handle = self.vendor.clone();
        let bound = self.bound;
        let backup = backup_path.to_path_buf();
        let backup_label = backup_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| backup_path.display().to_string());
        let outcome = tokio::task::spawn_blocking(move || {
            handle.with(|v| {
                // Rule 1 (checked right before the write, under the channel lock):
                // writes on, cable or 2.4G receiver, fresh blank image, known mode.
                if !handle.writes_enabled() {
                    return Err(AdapterError::Unsupported(
                        "Changes are turned off for this controller. Turn Change on, then try again.",
                    ));
                }
                if bound != Some(Personality::XInput) {
                    return Err(refuse(
                        "A profile can only be created through the 2.4G receiver or a USB cable.",
                    ));
                }
                let (saved, replies) = read_image_raw(v, pace)?;
                // Before the blank check, the dry run and the backup: nothing is created here.
                handle.set_mode(Some(mode_of(&saved)));
                if !codec::is_blank_image(&saved) {
                    return Err(refuse(
                        "This controller already has saved profile data, so nothing was written.",
                    ));
                }
                let Some(mode) = codec::stored_mode(&saved) else {
                    return Err(refuse(
                        "This controller reports an unknown mode, so no profile was created and nothing was written.",
                    ));
                };
                let new_image = codec::new_profile_image(&saved).map_err(refuse)?;
                if dry_run {
                    return Ok((mode.to_string(), None));
                }

                // Rule 2: save the old image to disk and read it back before the first write byte.
                let capture = probe::ProfileCapture {
                    personality: Some(Personality::XInput.label().to_string()),
                    requests_sent: replies.len(),
                    replies,
                    image: saved.clone(),
                };
                save_backup(&backup, &capture).map_err(|e| {
                    refuse(format!(
                        "The backup copy could not be saved and verified ({e}); nothing was written."
                    ))
                })?;

                // Re-check the write gate and re-read right before the first write chunk so an
                // unplug, a mode-switch move, or a newly saved profile during backup I/O never
                // gets overwritten.
                if !handle.writes_enabled() {
                    return Err(refuse(format!(
                        "Changes were turned off before writing; nothing was written. A copy of what was on the controller is at peripheral-backups/{backup_label}."
                    )));
                }
                let (again, _) = read_image_raw(v, pace).map_err(|e| {
                    refuse(format!(
                        "The controller could not be re-read before writing ({e}); nothing was written. A copy of what was on the controller is at peripheral-backups/{backup_label}."
                    ))
                })?;
                if again != saved {
                    return Err(refuse(format!(
                        "The controller's mode or saved data changed before writing; nothing was written. A copy of what was on the controller is at peripheral-backups/{backup_label}."
                    )));
                }

                // Rules 3 and 4: reuse ring.rs / s3.rs chunking, commit, read-back and restore.
                let prepared = ring::Prepared {
                    saved,
                    active: 0,
                    at: 0,
                    record: new_image.clone(),
                };
                if let Err(e) =
                    ring::put_and_verify_for(v, pace, &prepared, "the controller's profile")
                {
                    let detail = match e {
                        AdapterError::Protocol(m) => m,
                        other => other.to_string(),
                    };
                    return Err(refuse(format!(
                        "{detail} A copy of what was on the controller is at peripheral-backups/{backup_label}."
                    )));
                }
                handle.remember_commit(&prepared.saved, &new_image);
                Ok((mode.to_string(), Some(new_image)))
            })
        })
        .await
        .map_err(join_error)?;

        let Some(result) = outcome else {
            return Err(self.not_connected());
        };
        let (mode, written) = result?;
        if let Some(image) = written {
            self.image = Some(image);
            self.vendor.set_no_profile(None);
        }
        Ok(mode)
    }

    /// Asks the opener which personality comes first, and keeps it together with why it carries
    /// no settings when it does not. `None` when no pad is there.
    async fn look(&mut self) -> Result<Option<Personality>, AdapterError> {
        let opener = self.opener.clone();
        let seen = tokio::task::spawn_blocking(move || {
            let first = opener.personalities().first().copied()?;
            Some((first, no_settings(first, opener.has_vendor(first))))
        })
        .await
        .map_err(join_error)?;
        if let Some((personality, unavailable)) = seen {
            self.personality = Some(personality);
            self.unavailable = unavailable;
        } else {
            self.personality = None;
            self.unavailable = None;
        }
        let present = seen.map(|(personality, _)| personality);
        self.vendor.set_pad_present(present == Some(Personality::XInput));
        Ok(present)
    }

    /// The profile image as the last read brought it back, all 1592 bytes.
    ///
    /// The probe writes this out so the bytes can be looked at off the device.
    pub fn image(&self) -> Option<&[u8]> {
        self.image.as_deref()
    }

    /// The packets a batch of changes would put on the wire, without sending them.
    ///
    /// The probe prints these before it writes, so the exact bytes that go out are on the record
    /// before they go out.
    ///
    /// The result is the whole session in order: `Reportstate(0)`, the write chunk(s), the
    /// commit, `Reportstate(1)`.
    pub fn plan_packets(&self, props: &Props) -> Result<Vec<Vec<u8>>, AdapterError> {
        let mut packets = vec![codec::report_state_request(0)];
        packets.extend(self.plan(props)?);
        packets.push(codec::report_state_request(1));
        Ok(packets)
    }

    fn check_id(&self, id: &DeviceId) -> Result<(), AdapterError> {
        if *id == self.device_id() {
            Ok(())
        } else {
            Err(AdapterError::UnknownDevice(id.clone()))
        }
    }

    /// The connection in use right now, when the pad is present (#1155).
    pub fn connection(&self) -> Option<ConnectionKind> {
        self.personality.map(Personality::connection_kind)
    }

    /// The pad as the hub sees it, from this adapter's own metadata. Public so the daemon's
    /// fakes mode can report the same shape without opening anything (#243).
    pub fn info(&self) -> PeripheralInfo {
        PeripheralInfo {
            battery: None,
            charging: None,
            settings_rev: 0,
            id: self.device_id(),
            name: DISPLAY_NAME.into(),
            vendor: MANUFACTURER.into(),
            kind: PeripheralKind::GameController,
            adapter: ADAPTER_NAME.into(),
            serial: String::new(),
            location: match self.personality {
                Some(Personality::Bluetooth) => format!("ble:{VENDOR_ID:04x}:{:04x}", Personality::Bluetooth.product_id()),
                Some(personality) => format!("hid:{VENDOR_ID:04x}:{:04x}", personality.product_id()),
                None => format!("hid:{VENDOR_ID:04x}"),
            },
            connected: self.vendor.is_open() || self.gamepad.is_some(),
            connection: self.connection(),
            connections: connections(),
        }
    }

    /// The pad's metadata when it is not connected (#1155).
    pub fn offline_info(&self) -> PeripheralInfo {
        PeripheralInfo {
            battery: None,
            charging: None,
            settings_rev: 0,
            id: self.device_id(),
            name: DISPLAY_NAME.into(),
            vendor: MANUFACTURER.into(),
            kind: PeripheralKind::GameController,
            adapter: ADAPTER_NAME.into(),
            serial: String::new(),
            location: format!("hid:{VENDOR_ID:04x}"),
            connected: false,
            connection: None,
            connections: connections(),
        }
    }

    /// What the pad has: its sections, its properties and their ranges, regardless of the
    /// current connection (used to display kept values read earlier, #1155).
    pub fn full_schema(&self) -> PeripheralSchema {
        let mut sections = Vec::new();

        // Profiles: which one is active, and which ones the pad holds.
        let mut profiles = vec![PropertyDef {
            key: KEY_ACTIVE_PROFILE.into(),
            label: "Active profile".into(),
            kind: PropKind::Choice {
                options: (1..=codec::PROFILES).map(|n| n.to_string()).collect(),
                default: "1".into(),
            },
        }];
        for profile in 0..codec::PROFILES {
            profiles.push(PropertyDef {
                key: in_use_key(profile),
                label: format!("Profile {} in use", profile + 1),
                kind: PropKind::Bool { default: false },
            });
        }
        sections.push(PeripheralSection { id: "profiles".into(), title: "Profiles".into(), properties: profiles });

        // The button map of the active profile. The paddles are in the profile sections.
        let mut buttons = Vec::new();
        for slot in 0..codec::EXTRA_BUTTON_FIRST {
            buttons.push(PropertyDef {
                key: button_key(slot),
                label: codec::MAP_SLOT_LABELS[slot].into(),
                kind: PropKind::Choice { options: codec::target_options(), default: "none".into() },
            });
        }
        sections.push(PeripheralSection {
            id: "buttons".into(),
            title: "Button remap (active profile)".into(),
            properties: buttons,
        });

        // One section per profile: its ranges, its motors and its four extra buttons.
        for profile in 0..codec::PROFILES {
            let n = profile + 1;
            let mut properties = Vec::new();
            for (row, (suffix, _, _)) in codec::RANGE_ROWS.iter().enumerate() {
                properties.push(PropertyDef {
                    key: codec::range_key(profile, suffix),
                    label: format!("{} (profile {n})", RANGE_LABELS[row]),
                    kind: PropKind::Number {
                        min: 0.0,
                        max: 100.0,
                        step: 1.0,
                        default: 0.0,
                    },
                });
            }
            for (side, label) in [("left", "Left motor"), ("right", "Right motor")] {
                properties.push(PropertyDef {
                    key: format!("profile-{n}-vibration-{side}"),
                    label: format!("{label} strength (%, profile {n})"),
                    // The vendor stores the motor strength as 0.0..1.0 in steps of 0.2, so the
                    // percent it is shown as moves in steps of 20.
                    kind: PropKind::Number { min: 0.0, max: 100.0, step: 20.0, default: 0.0 },
                });
            }
            for slot in 0..4 {
                properties.push(PropertyDef {
                    key: paddle_key(profile, slot),
                    label: format!("{} (profile {n})", codec::MAP_SLOT_LABELS[codec::EXTRA_BUTTON_FIRST + slot]),
                    kind: PropKind::Choice { options: codec::target_options(), default: "none".into() },
                });
            }
            sections.push(PeripheralSection {
                id: format!("profile-{n}"),
                title: format!("Profile {n}"),
                properties,
            });
        }

        PeripheralSchema {
            device: self.device_id(),
            kind: PeripheralKind::GameController,
            sections,
            read_only: read_only(),
            unreported: unreported(),
        }
    }

    /// What the pad has on its current connection: empty sections when settings are unavailable.
    pub fn schema(&self) -> PeripheralSchema {
        let mut schema = self.full_schema();
        if self.settings_unavailable().is_some() {
            schema.sections.clear();
            schema.read_only.clear();
            schema.unreported.clear();
        }
        schema
    }

    /// Reads the pad's settings: the whole profile image, 36 chunks.
    ///
    /// The read sends the vendor's chunk requests. They change no setting, but they are 36
    /// output reports, so the first run of this on hardware needs an explicit go-ahead.
    pub async fn read_settings(&mut self, device: &DeviceId) -> Result<Props, AdapterError> {
        self.read_props(device).await
    }

    /// The read itself: the whole profile image, 36 chunks.
    async fn read_props(&mut self, device: &DeviceId) -> Result<Props, AdapterError> {
        self.check_id(device)?;
        self.rebind_if_personality_changed().await?;
        if let Some(why) = self.unavailable {
            return Err(refuse(why));
        }
        if !self.vendor.is_open() {
            return Err(self.not_connected());
        }
        let pace = self.pace;
        let handle = self.vendor.clone();
        let result = tokio::task::spawn_blocking(move || handle.with(|v| read_image(v, pace)))
            .await
            .map_err(join_error)?;
        let Some(result) = result else {
            return Err(self.not_connected());
        };
        let image = match result {
            Ok(image) => image,
            Err(e) => {
                // An I/O failure means the handle is dead (unplugged pad): close it, so the next
                // read opens a fresh one. Silence from an asleep pad keeps the handle.
                if matches!(e, AdapterError::Io(_)) {
                    self.vendor.close();
                    self.gamepad = None;
                    self.image = None;
                    self.bound = None;
                    return Err(e);
                }
                // The chunk and the reply go to the log; the person gets what to do, and not
                // what an earlier read said of the profile.
                tracing::warn!("the profile read failed: {e}");
                self.vendor.set_no_profile(None);
                return Err(refuse(match self.bound {
                    Some(Personality::Idle) => RECEIVER_IDLE,
                    _ => PAD_SILENT,
                }));
            }
        };
        self.vendor.set_mode(Some(mode_of(&image)));
        self.vendor.check_after_away(&image);
        // Nothing in a blank image is a setting: none of it is decoded or kept. The no-profile
        // sentence stays the reason; a note about a lost change stands beside it.
        if codec::active_profile(&image).is_none() {
            let why = no_profile_words(&image);
            self.image = None;
            self.vendor.set_no_profile(Some(why));
            return Err(refuse(why));
        }
        self.vendor.set_no_profile(None);
        let props = props_from_image(&image).map_err(|why| {
            tracing::warn!("the profile image could not be decoded: {why}");
            refuse("The controller sent settings canvas-rgb could not understand. Press Read again.")
        })?;
        self.image = Some(image);
        Ok(props)
    }

    /// The handle is bound to the personality present when it was opened. When the pad has
    /// since changed personality (the receiver was idle at boot and the pad linked later),
    /// that handle hears nothing: close it and open the current one.
    async fn rebind_if_personality_changed(&mut self) -> Result<(), AdapterError> {
        if !self.vendor.is_open() && self.gamepad.is_none() {
            return Ok(());
        }
        let present = self.look().await?;
        if present.is_some() && present != self.bound {
            self.vendor.close();
            self.gamepad = None;
            self.image = None;
            self.bound = None;
            self.connect().await?;
        }
        Ok(())
    }

    /// Why the adapter cannot talk to the pad.
    ///
    /// On a connection with no settings the answer is the sentence the Peripherals view shows in
    /// place of them ([`BLUETOOTH_NO_SETTINGS`], [`DINPUT_NO_SETTINGS`]).
    fn not_connected(&self) -> AdapterError {
        match (self.unavailable, self.personality) {
            (Some(why), _) => refuse(why),
            (None, Some(Personality::Idle)) => refuse(RECEIVER_IDLE),
            _ => AdapterError::NotConnected,
        }
    }

    /// Writes the given settings back to the pad.
    ///
    /// The stick and trigger ranges and the four paddles of the **active** profile can be
    /// written: the research's own writer covers the range records, and the third-party layout
    /// documents the map writer as one short request-1 chunk per entry, followed by the vendor's
    /// own commit (request 6, argument `0x0123`). The button map of the other profiles, the
    /// active profile, the rumble records and the map rows of the face buttons stay read-only.
    async fn write_props(&mut self, device: &DeviceId, props: &Props) -> Result<(), AdapterError> {
        self.check_id(device)?;
        if !self.writes_enabled {
            return Err(AdapterError::Unsupported(
                "Changes are turned off for this controller. Turn Change on, then try again.",
            ));
        }
        if props.is_empty() {
            return Ok(());
        }
        // A pad that moved to Bluetooth since it was opened still has the old vendor handle and
        // the old profile image: rebind first, as a read does, so a write is never planned from
        // that image nor sent on a channel the pad left (#566). A connection with no settings is
        // refused in words, before anything else.
        self.rebind_if_personality_changed().await?;
        if let Some(why) = self.settings_unavailable() {
            return Err(refuse(why));
        }
        if self.personality == Some(Personality::Idle) || self.bound == Some(Personality::Idle) {
            return Err(refuse(RECEIVER_IDLE));
        }
        let schema = self.schema();
        for (key, value) in props {
            let Some(def) = schema.property(key) else {
                return Err(refuse(
                    "This controller has no setting with that name. Pick one the page offers.",
                ));
            };
            if !schema.is_writable(key) {
                return Err(refuse(format!(
                    "{} cannot be changed. {}",
                    def.label,
                    read_only_reason(key)
                )));
            }
            check_value(def, value)?;
        }
        self.check_writable_profile(props)?;
        let packets = self.plan(props)?;
        let before = self.image.clone().unwrap_or_default();
        let expected = image_after_packets(&before, &packets);
        // The planned bytes came from the image read in its stored mode: a pad that loaded the
        // other store since must not take them (#1205).
        let want = Some(mode_of(&expected));
        if !self.vendor.is_open() {
            return Err(self.not_connected());
        }
        let pace = self.pace;
        let handle = self.vendor.clone();
        let result = tokio::task::spawn_blocking(move || {
            handle.with(|v| write_session(v, pace, &packets, want))
        })
        .await
        .map_err(join_error)?;
        let Some(result) = result else {
            return Err(self.not_connected());
        };
        // A session that went wrong may have sent chunks. Keep the sentence written for the
        // person (#572): the hub still treats it as a link failure (and drops what it kept),
        // but the API now answers with these words instead of "the device stopped answering".
        match result {
            Ok(()) => {
                self.image = Some(expected.clone());
                self.vendor.remember_commit(&before, &expected);
                Ok(())
            }
            Err(SessionError::Failed(AdapterError::Protocol(message))) => {
                Err(crate::write_failure::write_failure(message))
            }
            Err(SessionError::Failed(other)) => Err(other),
            Err(SessionError::Refused(e)) => Err(e),
        }
    }

    /// The pad applies the map of the profile it is on, so only that profile's paddles are
    /// written. A paddle of another profile is refused instead of being written into a record
    /// the pad is not using.
    fn check_writable_profile(&self, props: &Props) -> Result<(), AdapterError> {
        let Some(image) = self.image.as_ref() else {
            return Ok(());
        };
        let active = codec::active_profile(image).unwrap_or(0);
        for key in props.keys() {
            let Some((profile, _)) = paddle_slot(key) else { continue };
            if profile != active {
                return Err(refuse(format!(
                    "That button belongs to profile {}, but the controller is on profile {}. Only \
                     the active profile's extra buttons can be changed.",
                    profile + 1,
                    active + 1
                )));
            }
        }
        Ok(())
    }

    /// The label a person knows a setting by, for the messages about their changes (#572).
    fn label_of(&self, key: &str) -> String {
        self.schema()
            .property(key)
            .map(|def| def.label.clone())
            .unwrap_or_else(|| "This setting".to_string())
    }

    /// The packets a batch of changes needs: one field write per record or map entry, then the
    /// commit.
    fn plan(&self, props: &Props) -> Result<Vec<Vec<u8>>, AdapterError> {
        let Some(image) = self.image.as_ref() else {
            return Err(refuse(
                "The settings have not been read yet. Press Read again, then make the change.",
            ));
        };
        let mut records: Vec<(usize, Vec<u8>)> = Vec::new();
        for (key, value) in props {
            if let Some((profile, slot)) = paddle_slot(key) {
                let PropValue::Choice(target) = value else {
                    return Err(wrong_kind(&self.label_of(key)));
                };
                let (at, entry) = codec::patched_map_entry(image, profile, slot, target)
                    .map_err(|why| {
                        tracing::warn!("the button map entry could not be built: {why}");
                        refuse("canvas-rgb cannot give a button that action, so nothing was changed. Pick another one.")
                    })?;
                if !records.iter().any(|(a, _)| *a == at) {
                    records.push((at, entry));
                }
                continue;
            }
            let PropValue::Number(n) = value else {
                return Err(wrong_kind(&self.label_of(key)));
            };
            let (at, record) =
                codec::patched_record(image, key, *n).map_err(not_in_profile)?;
            if !records.iter().any(|(a, _)| *a == at) {
                records.push((at, record));
            }
        }
        let mut packets = Vec::new();
        for (at, record) in &records {
            packets.extend(codec::write_requests(*at, record).map_err(not_in_profile)?);
        }
        packets.push(codec::commit_request());
        Ok(packets)
    }

    /// Reads what the pad reports outside its settings: the battery, and the paddles in the
    /// DInput personality.
    ///
    /// In the XInput personality the battery comes from the XInput API, which has four coarse
    /// levels and no percent, so no percentage is ever reported.
    pub async fn read_events(&mut self, timeout_ms: i32) -> Result<Vec<PeripheralEvent>, AdapterError> {
        let mut out = Vec::new();
        for slot in 0..4 {
            let Some(now) = self.xinput.state(slot) else { continue };
            // The XInput driver's packet counter moves on its own: the pad's heartbeat moves it
            // about every two seconds whatever is pressed (the 2026-10-27 runs). A moved counter
            // therefore says nothing about the paddles, so there is no notice here: the paddle
            // experiment measures the heartbeat and is the only thing that can say something.
            self.last_xinput = Some(now);
        }
        if let Some((kind, level)) = self.xinput.battery(0) {
            out.push(PeripheralEvent::Battery { level: None, charging: false });
            out.push(PeripheralEvent::Notice {
                message: format!(
                    "xinput-battery={} type={}",
                    codec::battery_level_name(level),
                    codec::battery_type_name(kind)
                ),
            });
        }
        if let Some(mut gamepad) = self.gamepad.take() {
            let (gamepad, events, read) = tokio::task::spawn_blocking(move || {
                let mut buf = [0u8; 64];
                let mut out = Vec::new();
                let read = gamepad.read_input(&mut buf, timeout_ms);
                match &read {
                    Ok(0) => {}
                    Ok(n) => match codec::decode_dinput(&buf[..*n]) {
                        Ok(report) => {
                            if let Some(level) = report.battery {
                                out.push(PeripheralEvent::Battery {
                                    level: Some(level),
                                    charging: report.charging,
                                });
                            }
                            if report.left_paddle() {
                                out.push(PeripheralEvent::Notice {
                                    message: "left-paddle".into(),
                                });
                            }
                            if report.right_paddle() {
                                out.push(PeripheralEvent::Notice {
                                    message: "right-paddle".into(),
                                });
                            }
                            if report.l4() {
                                out.push(PeripheralEvent::Notice { message: "l4".into() });
                            }
                            if report.r4() {
                                out.push(PeripheralEvent::Notice { message: "r4".into() });
                            }
                        }
                        Err(why) => tracing::warn!("the pad sent a malformed gamepad report: {why}"),
                    },
                    Err(_) => {}
                }
                (gamepad, out, read)
            })
            .await
            .map_err(join_error)?;
            match read {
                // Silence is an asleep pad: the handle stays.
                Ok(n) => {
                    if n > 0 {
                        self.read_warned = false;
                    }
                    self.gamepad = Some(gamepad);
                }
                // An error is a dead handle, which never reads again: close it (#1088).
                Err(e) => {
                    if self.read_warned {
                        tracing::debug!("the pad gamepad read failed again: {e}");
                    } else {
                        tracing::warn!("the pad gamepad read failed: {e}");
                        self.read_warned = true;
                    }
                    self.vendor.close();
                    self.image = None;
                    self.bound = None;
                }
            }
            out.extend(events);
        }
        Ok(out)
    }

    /// The read-only paddle experiment of the research (section 6, experiment E1).
    ///
    /// It sends nothing: it reads the XInput state of every slot and the input reports of every
    /// HID collection the pad shows, and says what moved.
    ///
    /// The first [`IDLE_WINDOW`] seconds are the idle window: nothing is pressed then, so the
    /// pad's own heartbeat is measured over it. After that a packet-only move (the counter moved
    /// and nothing else did) is a **candidate** only when it breaks that rhythm: the heartbeat
    /// moves the counter steadily whether or not a paddle is pressed, so the signature on its
    /// own is a false positive (the 2026-10-27 runs show the same ~31-step rhythm with and
    /// without a press).
    pub async fn paddle_probe(&mut self, seconds: f64) -> Result<PaddleProbe, AdapterError> {
        let opener = self.opener.clone();
        let (collections, mut probe) = tokio::task::spawn_blocking(move || {
            let collections = opener.open_collections().unwrap_or_default();
            let probe = PaddleProbe::default();
            (collections, probe)
        })
        .await
        .map_err(join_error)?;
        let mut collections = collections;
        let start = std::time::Instant::now();
        let idle_until = start + IDLE_WINDOW;
        let deadline = start + Duration::from_secs_f64(seconds.max(0.0));
        let mut samples: Vec<codec::Sample> = Vec::new();
        let mut last: Vec<Option<XState>> = vec![None; 4];
        let mut previous: Vec<Option<Vec<u8>>> = vec![None; collections.len()];
        while std::time::Instant::now() < deadline {
            let at = std::time::Instant::now();
            let idle = at < idle_until;
            for (slot, last_slot) in last.iter_mut().enumerate() {
                let Some(now) = self.xinput.state(slot as u32) else { continue };
                if last_slot.is_none_or(|prev| prev != now) {
                    samples.push(codec::Sample { state: now, idle });
                }
                *last_slot = Some(now);
            }
            for (i, (label, transport)) in collections.iter_mut().enumerate() {
                let mut buf = [0u8; 64];
                match transport.read_input(&mut buf, 1) {
                    Ok(0) => {}
                    Ok(n) => {
                        let bytes = buf[..n].to_vec();
                        if previous[i].as_ref() != Some(&bytes) {
                            probe.hid_changes.push((label.clone(), codec::hex(&bytes)));
                            previous[i] = Some(bytes);
                        }
                    }
                    Err(e) => {
                        tracing::warn!("a collection read failed: {e}");
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        for (label, _) in &collections {
            probe.opened.push(label.clone());
        }
        probe.xinput = codec::analyse_run(&samples);
        Ok(probe)
    }
}

/// What the read-only paddle experiment saw.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PaddleProbe {
    /// The collections the experiment could open.
    pub opened: Vec<String>,
    /// What the XInput slots showed: the pad's own heartbeat, the buttons and triggers it
    /// reported, and the packet-only moves that broke the heartbeat's rhythm.
    pub xinput: codec::XInputRun,
    /// The changes the HID collections showed: the collection and the bytes it showed.
    pub hid_changes: Vec<(String, String)>,
}

#[async_trait]
impl PeripheralAdapter for EightBitDoUltimate2 {
    fn name(&self) -> &'static str {
        ADAPTER_NAME
    }

    async fn connect(&mut self) -> Result<(), AdapterError> {
        if self.vendor.is_open() || self.gamepad.is_some() {
            return Ok(());
        }
        let Some(personality) = self.look().await? else {
            return Err(AdapterError::NotConnected);
        };
        let opener = self.opener.clone();
        let (vendor, gamepad) = tokio::task::spawn_blocking(move || {
            let vendor = opener.open_vendor(personality).map_err(not_opened)?;
            let gamepad = opener.open_gamepad(personality).map_err(not_opened)?;
            Ok::<_, AdapterError>((vendor, gamepad))
        })
        .await
        .map_err(join_error)??;
        match vendor {
            Some(transport) => self.vendor.open_with(transport),
            None => self.vendor.close(),
        }
        self.gamepad = gamepad;
        self.bound = Some(personality);
        if !self.vendor.is_open() && self.gamepad.is_none() {
            return Err(self.not_connected());
        }
        Ok(())
    }

    async fn disconnect(&mut self) -> Result<(), AdapterError> {
        self.vendor.close();
        self.gamepad = None;
        self.bound = None;
        self.image = None;
        self.last_xinput = None;
        self.read_warned = false;
        Ok(())
    }

    fn is_connected(&self) -> bool {
        self.vendor.is_open() || self.gamepad.is_some()
    }

    async fn discover(&mut self) -> Result<Vec<PeripheralInfo>, AdapterError> {
        let present = self.look().await?;
        // A pad with no saved profile that went away: only a new connection asks it again (#1089).
        if self.vendor.no_profile().is_some() && present != self.bound {
            self.disconnect().await?;
        }
        let Some(present) = present else {
            self.disconnect().await?;
            return Ok(Vec::new());
        };
        // The pad moved between Bluetooth and its cable or receiver: the old handle hears
        // nothing there and may never say so, so it is closed (#1088). A receiver that goes
        // between idle and linked keeps its handle until the next read, which binds it again.
        if self.bound.is_some_and(|bound| {
            bound != present && (bound.reads_gamepad_collection() || present.reads_gamepad_collection())
        }) {
            self.disconnect().await?;
        }
        Ok(vec![self.info()])
    }

    async fn describe(&mut self, device: &DeviceId) -> Result<PeripheralSchema, AdapterError> {
        self.check_id(device)?;
        Ok(self.schema())
    }

    async fn read_settings(&mut self, device: &DeviceId) -> Result<Props, AdapterError> {
        self.read_props(device).await
    }

    async fn write_settings(&mut self, device: &DeviceId, props: &Props) -> Result<(), AdapterError> {
        self.write_props(device, props).await
    }

    fn writes_enabled(&self) -> bool {
        self.writes_enabled
    }
}

impl crate::resume::ResumeBehavior for EightBitDoUltimate2 {
    fn on_resume(&self) -> crate::resume::OnResume {
        // Nothing to restore: no mode is set when the pad connects, and the app writes a setting
        // only on request (the stick and trigger ranges and the paddle map of the active
        // profile), which the pad stores in its profile. The app writes no LED state to this
        // pad. Whether the firmware keeps a written profile over a sleep is UNKNOWN: nothing
        // was observed across a real sleep, and no re-send is invented here. One real wake
        // after a write would settle it.
        crate::resume::OnResume::NothingToRestore
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake_pad::ble_capture;
    use std::collections::{BTreeSet, VecDeque};
    use std::sync::Mutex;

    /// What the fake pad holds.
    #[derive(Default)]
    struct Shared {
        /// The personalities the fake shows.
        personalities: Vec<Personality>,
        /// The image the fake answers the profile read from.
        image: Vec<u8>,
        /// Every report the adapter sent, in order.
        sent: Vec<Vec<u8>>,
        /// The replies the fake has ready, in order. `None` means the fake answers from the image.
        queued: VecDeque<Option<Vec<u8>>>,
        /// The gamepad reports the fake hands over.
        gamepad: VecDeque<Vec<u8>>,
        /// The collections the fake can open.
        collections: Vec<String>,
        opens: u32,
        /// Makes every vendor read fail with an I/O error, as an unplugged pad does.
        fail_io: bool,
        /// Counts the times the link dropped: a handle from an earlier link only errors.
        link: u32,
        /// Makes every gamepad read fail, on a new handle too.
        fail_gamepad: bool,
        /// How the fake answers a write chunk (request word 1).
        write_ack: Ack,
        /// How the fake answers the commit (request word 6).
        commit_ack: Ack,
        /// How many reports had been sent when the last one was answered: each gets one reply.
        answered: usize,
        /// A late reply that arrives once the next write session has started.
        after_report_state: Option<Vec<u8>>,
        /// How the fake answers the platform select (request word 0x14).
        select_ack: Ack,
    }

    /// How the fake pad answers a write or commit request.
    #[derive(Clone, Copy, Default, PartialEq)]
    enum Ack {
        /// A good acknowledgement of the request word.
        #[default]
        Good,
        /// An acknowledgement of another request word (a read's).
        WrongWord,
        /// No reply.
        Silent,
    }

    struct FakeOpener(Arc<Mutex<Shared>>);
    /// A vendor handle bound to the collection of one personality; it only hears the pad while
    /// that personality is the one present.
    struct FakeVendor(Arc<Mutex<Shared>>, Personality);
    struct FakeGamepad(Arc<Mutex<Shared>>, u32);

    /// An XInput API that has nothing in it, so a test never depends on what is plugged in.
    struct FakeXInput;

    impl XInputSource for FakeXInput {
        fn state(&self, _slot: u32) -> Option<XState> {
            None
        }

        fn battery(&self, _slot: u32) -> Option<(u8, u8)> {
            None
        }
    }

    impl InputTransport for FakeVendor {
        fn read_input(&mut self, buf: &mut [u8], _timeout_ms: i32) -> Result<usize, String> {
            let mut s = self.0.lock().unwrap();
            if s.fail_io {
                return Err("the device is gone".into());
            }
            if s.personalities.first() != Some(&self.1) {
                return Ok(0);
            }
            let queued = s.queued.pop_front();
            match queued {
                Some(Some(bytes)) => {
                    let n = bytes.len().min(buf.len());
                    buf[..n].copy_from_slice(&bytes[..n]);
                    Ok(n)
                }
                Some(None) => Ok(0),
                None => {
                    // Answer the last request by its request word: reads from the image, writes
                    // and commits as the test set the fake up; everything else is not answered.
                    if s.answered == s.sent.len() {
                        return Ok(0);
                    }
                    let request = s.sent.last().cloned().unwrap_or_default();
                    if request.len() < 18 || request[0] != codec::OUT_ID || request[1] != 0x04 {
                        return Ok(0);
                    }
                    let word = u16::from_le_bytes([request[2], request[3]]);
                    let ack = match word {
                        codec::REQ_WRITE => Some(s.write_ack),
                        codec::REQ_COMMIT => Some(s.commit_ack),
                        codec::REQ_PLATFORM_SELECT => Some(s.select_ack),
                        _ => None,
                    };
                    if let Some(ack) = ack {
                        let reply = match ack {
                            Ack::Silent => return Ok(0),
                            Ack::Good => codec::ack_frame(word),
                            Ack::WrongWord => codec::ack_frame(codec::REQ_READ),
                        };
                        let n = reply.len().min(buf.len());
                        buf[..n].copy_from_slice(&reply[..n]);
                        s.answered = s.sent.len();
                        return Ok(n);
                    }
                    if word != codec::REQ_READ {
                        return Ok(0);
                    }
                    let len = (u32::from_le_bytes(request[6..10].try_into().unwrap()) & 0xFFFF) as usize;
                    let offset = u32::from_le_bytes(request[14..18].try_into().unwrap()) as usize;
                    if offset >= s.image.len() {
                        return Ok(0);
                    }
                    let end = (offset + len).min(s.image.len());
                    let data = &s.image[offset..end];
                    let reply = codec::reply_frame(len, true, offset as u32, data);
                    let n = reply.len().min(buf.len());
                    buf[..n].copy_from_slice(&reply[..n]);
                    s.answered = s.sent.len();
                    Ok(n)
                }
            }
        }
    }

    impl VendorTransport for FakeVendor {
        fn send_report(&mut self, data: &[u8]) -> Result<(), String> {
            let mut s = self.0.lock().unwrap();
            s.sent.push(data.to_vec());
            if data == codec::report_state_request(0) {
                if let Some(late) = s.after_report_state.take() {
                    s.queued.push_back(Some(late));
                }
            }
            // A write request (request word 1) carries bytes into the image at its offset. The
            // fake is a small model of the pad, so a re-read shows what was written.
            if data.len() >= codec::DATA_AT
                && data[0] == codec::OUT_ID
                && u16::from_le_bytes([data[2], data[3]]) == codec::REQ_WRITE
            {
                let word = u32::from_le_bytes(data[6..10].try_into().unwrap());
                let len = (word & 0xFFFF) as usize;
                let offset = u32::from_le_bytes(data[14..18].try_into().unwrap()) as usize;
                if codec::DATA_AT + len <= data.len() && offset + len <= s.image.len() {
                    s.image[offset..offset + len]
                        .copy_from_slice(&data[codec::DATA_AT..codec::DATA_AT + len]);
                }
            }
            Ok(())
        }
    }

    impl InputTransport for FakeGamepad {
        fn read_input(&mut self, buf: &mut [u8], _timeout_ms: i32) -> Result<usize, String> {
            let mut s = self.0.lock().unwrap();
            // Measured 2026-12-26: the device stays listed while the old handle errors.
            if s.fail_gamepad || s.link != self.1 {
                return Err("The device is not connected. (os error 1167)".into());
            }
            match s.gamepad.pop_front() {
                None => Ok(0),
                Some(report) => {
                    let n = report.len().min(buf.len());
                    buf[..n].copy_from_slice(&report[..n]);
                    Ok(n)
                }
            }
        }
    }

    impl Opener for FakeOpener {
        fn personalities(&self) -> Vec<Personality> {
            self.0.lock().unwrap().personalities.clone()
        }

        fn open_vendor(
            &self,
            personality: Personality,
        ) -> Result<Option<Box<dyn VendorTransport>>, String> {
            let mut s = self.0.lock().unwrap();
            // Over Bluetooth the real opener finds no vendor collection (#566).
            if s.personalities.is_empty() || personality == Personality::Bluetooth {
                return Ok(None);
            }
            s.opens += 1;
            Ok(Some(Box::new(FakeVendor(self.0.clone(), personality))))
        }

        fn open_gamepad(
            &self,
            personality: Personality,
        ) -> Result<Option<Box<dyn InputTransport>>, String> {
            let s = self.0.lock().unwrap();
            if s.personalities.is_empty() || !personality.reads_gamepad_collection() {
                return Ok(None);
            }
            Ok(Some(Box::new(FakeGamepad(self.0.clone(), s.link))))
        }

        fn open_collections(&self) -> Result<Vec<(String, Box<dyn InputTransport>)>, String> {
            let s = self.0.lock().unwrap();
            Ok(s
                .collections
                .iter()
                .map(|label| (label.clone(), Box::new(FakeGamepad(self.0.clone(), s.link)) as Box<dyn InputTransport>))
                .collect())
        }
    }

    /// The adapter over a fake pad that answers with the synthetic image.
    fn rig() -> (EightBitDoUltimate2, Arc<Mutex<Shared>>) {
        let shared = Arc::new(Mutex::new(Shared {
            personalities: vec![Personality::XInput],
            image: codec::synthetic_image(),
            ..Default::default()
        }));
        let mut adapter = EightBitDoUltimate2::new();
        adapter.opener = Arc::new(FakeOpener(shared.clone()));
        adapter.xinput = Arc::new(FakeXInput);
        adapter.pace = Pace {
            poll_ms: 1,
            chunk_pause: Duration::ZERO,
            write_pause: Duration::ZERO,
            session_pause: Duration::ZERO,
        };
        (adapter, shared)
    }

    /// A blank pad in XInput mode, the one a first profile can be written to.
    fn blank_xinput() -> Vec<u8> {
        let mut image = crate::fake_pad::blank_profile_image();
        image[codec::MODE..codec::MODE + 2].copy_from_slice(&3u16.to_le_bytes());
        image
    }

    /// What a write sent since `before`, without the mode reads: one ahead of every write session
    /// and one ahead of its commit (#1205).
    fn session(shared: &Mutex<Shared>, before: usize) -> Vec<Vec<u8>> {
        let mut sent = shared.lock().unwrap().sent[before..].to_vec();
        let mode_read = codec::read_request(0).unwrap();
        assert_eq!(sent[0], mode_read, "the mode is read first");
        if let Some(commit) = sent.iter().position(|r| *r == codec::commit_request()) {
            assert_eq!(sent[commit - 2], mode_read, "and again after the chunks");
            assert_eq!(
                sent[commit - 1],
                codec::platform_select_request(codec::MODE_XINPUT),
                "then the select goes out right before the commit"
            );
        }
        sent.retain(|r| *r != mode_read);
        sent
    }

    fn number(pairs: &[(&str, f64)]) -> Props {
        pairs.iter().map(|(k, v)| ((*k).to_string(), PropValue::Number(*v))).collect()
    }

    fn choice(pairs: &[(&str, &str)]) -> Props {
        pairs.iter().map(|(k, v)| ((*k).to_string(), PropValue::Choice((*v).into()))).collect()
    }

    // ------------------------------------------------------------------------------ discovery

    #[tokio::test]
    async fn discover_is_empty_when_the_pad_is_not_there() {
        let (mut a, s) = rig();
        s.lock().unwrap().personalities.clear();
        assert!(a.discover().await.unwrap().is_empty());
        assert!(matches!(a.connect().await, Err(AdapterError::NotConnected)));
        assert!(!a.is_connected());
    }

    #[tokio::test]
    async fn discover_names_the_pad_and_says_which_personality_is_present() {
        for (personality, kind) in [
            (Personality::XInput, ConnectionKind::ReceiverOrCable),
            (Personality::Idle, ConnectionKind::Receiver),
            (Personality::DInput, ConnectionKind::DInput),
            (Personality::Bluetooth, ConnectionKind::Bluetooth),
        ] {
            let (mut a, s) = rig();
            s.lock().unwrap().personalities = vec![personality];
            let found = a.discover().await.unwrap();
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].id, DeviceId("eightbitdo-ultimate-2:2dc8".into()));
            assert_eq!(found[0].name, "8BitDo Ultimate 2 Wireless");
            assert_eq!(found[0].connection, Some(kind));
            assert_eq!(found[0].connections.len(), 4);
            assert_eq!(found[0].kind, PeripheralKind::GameController);
            assert_eq!(found[0].adapter, "eightbitdo-ultimate-2");
            let prefix = if personality == Personality::Bluetooth { "ble" } else { "hid" };
            assert_eq!(found[0].location, format!("{prefix}:2dc8:{:04x}", personality.product_id()));
            assert!(!found[0].connected);
            assert_eq!(s.lock().unwrap().opens, 0, "the enumeration opens nothing");
            assert_eq!(a.name(), "eightbitdo-ultimate-2");
        }
    }

    #[tokio::test]
    async fn connect_opens_the_collections_and_disconnect_closes_them() {
        let (mut a, s) = rig();
        a.connect().await.unwrap();
        assert!(a.is_connected());
        assert_eq!(s.lock().unwrap().opens, 1);
        a.connect().await.unwrap();
        assert_eq!(s.lock().unwrap().opens, 1, "a second connect is a no-op");
        a.disconnect().await.unwrap();
        assert!(!a.is_connected());
    }

    /// The class `cause:sleep-state` (#5, #29): the pad declares `NothingToRestore`, and a
    /// resume through the production path makes it send nothing it would not have sent anyway.
    #[tokio::test]
    #[allow(clippy::await_holding_lock)] // the lock keeps `note_resume` tests one at a time
    async fn a_resume_makes_the_pad_send_nothing_extra() {
        let _serial = crate::resume_serial();
        let (mut a, s) = rig();
        let id = a.device_id();
        a.connect().await.unwrap();
        a.read_settings(&id).await.unwrap();
        let before = s.lock().unwrap().sent.len();
        a.read_settings(&id).await.unwrap();
        let ordinary = s.lock().unwrap().sent[before..].to_vec();
        assert!(!ordinary.is_empty(), "an ordinary read sends its chunk requests");

        crate::note_resume();

        let before = s.lock().unwrap().sent.len();
        a.read_settings(&id).await.unwrap();
        let g = s.lock().unwrap();
        assert_eq!(g.sent[before..], ordinary[..], "the read after the resume sent more than the read does");
        assert_eq!(g.opens, 1, "the resume reopened the pad");
    }

    #[tokio::test]
    async fn a_handle_opened_in_the_idle_personality_is_replaced_when_the_pad_wakes() {
        let (mut a, s) = rig();
        s.lock().unwrap().personalities = vec![Personality::Idle];
        a.connect().await.unwrap();
        // The pad links up: the receiver now shows the XInput personality.
        s.lock().unwrap().personalities = vec![Personality::XInput];
        let id = a.device_id();
        let props = a.read_settings(&id).await;
        assert!(props.is_ok(), "the read must reopen on the new personality: {props:?}");
        assert_eq!(s.lock().unwrap().opens, 2, "one open per personality");
    }

    #[tokio::test]
    async fn a_silent_pad_keeps_its_handle() {
        let (mut a, s) = rig();
        a.connect().await.unwrap();
        s.lock().unwrap().image.clear(); // the fake stops answering: every poll returns 0 bytes
        let id = a.device_id();
        assert!(a.read_settings(&id).await.is_err());
        assert!(a.is_connected(), "an asleep pad is silence, not a dead handle");
        assert_eq!(s.lock().unwrap().opens, 1, "no reopen churn");
    }

    #[tokio::test]
    async fn a_hid_failure_closes_the_handle_so_the_next_read_reopens() {
        let (mut a, s) = rig();
        a.connect().await.unwrap();
        s.lock().unwrap().fail_io = true;
        let id = a.device_id();
        assert!(a.read_settings(&id).await.is_err());
        assert!(!a.is_connected(), "a dead handle must not stay open");
        s.lock().unwrap().fail_io = false;
        a.connect().await.unwrap();
        assert!(a.read_settings(&id).await.is_ok());
        assert_eq!(s.lock().unwrap().opens, 2);
    }

    /// The pad over Bluetooth with its gamepad collection open.
    async fn open_over_bluetooth() -> (EightBitDoUltimate2, Arc<Mutex<Shared>>) {
        let (mut a, s) = rig();
        s.lock().unwrap().personalities = vec![Personality::Bluetooth];
        a.connect().await.unwrap();
        (a, s)
    }

    #[tokio::test]
    async fn a_failed_gamepad_read_drops_the_connection_1088() {
        let (mut a, s) = open_over_bluetooth().await;
        s.lock().unwrap().link += 1;
        a.read_events(10).await.unwrap();
        assert_eq!(a.discover().await.unwrap().len(), 1, "Windows still lists the pad");
        assert!(!a.is_connected(), "the dead handle must not stay open");
        a.connect().await.unwrap();
        s.lock().unwrap().gamepad.push_back(ble_capture::REST.to_vec());
        let events = a.read_events(10).await.unwrap();
        assert!(events.contains(&PeripheralEvent::Battery { level: Some(90), charging: false }), "{events:?}");
    }

    #[tokio::test]
    async fn a_pad_that_moves_to_or_from_bluetooth_lets_go_of_the_old_handle_1088() {
        for (from, to) in [
            (Personality::XInput, Personality::Bluetooth),
            (Personality::Idle, Personality::Bluetooth),
            (Personality::Bluetooth, Personality::XInput),
        ] {
            let (mut a, s) = rig();
            s.lock().unwrap().personalities = vec![from];
            a.connect().await.unwrap();
            s.lock().unwrap().personalities = vec![to];
            let found = a.discover().await.unwrap();
            assert!(!found[0].connected, "{from:?} to {to:?}: the old handle hears nothing");
            a.connect().await.unwrap();
            assert_eq!(a.bound, Some(to));
        }
    }

    #[tokio::test]
    async fn a_receiver_that_goes_idle_keeps_its_handle_1088() {
        let (mut a, s) = rig();
        a.connect().await.unwrap();
        s.lock().unwrap().personalities = vec![Personality::Idle];
        assert!(a.discover().await.unwrap()[0].connected);
    }

    #[tokio::test]
    async fn a_silent_gamepad_is_an_asleep_pad_and_keeps_its_handle_1088() {
        let (mut a, _s) = open_over_bluetooth().await;
        a.read_events(10).await.unwrap();
        assert!(a.is_connected());
    }

    #[tokio::test]
    async fn a_pad_whose_reads_keep_failing_is_warned_about_once_1088() {
        let logs = crate::test_logs::LogBuf::default();
        let _guard = logs.install();
        let (mut a, s) = open_over_bluetooth().await;
        s.lock().unwrap().fail_gamepad = true;
        for _ in 0..3 {
            a.connect().await.unwrap();
            a.read_events(10).await.unwrap();
        }
        let warned = logs.text().matches("WARN").count();
        assert_eq!(warned, 1, "{}", logs.text());
    }

    // ------------------------------------------------------------------------- no saved profile

    const BLANK_WORDS: &str = "This controller has no saved profile for the mode it is in (DInput), so there are no \
        settings to show and its ring lights cannot be set.";

    #[tokio::test]
    async fn a_pad_with_no_saved_profile_says_so_and_takes_no_write_1089() {
        let (mut a, s) = rig();
        s.lock().unwrap().image = crate::fake_pad::blank_profile_image();
        let id = a.device_id();
        a.set_writes_enabled(true);
        a.connect().await.unwrap();
        let read = a.read_settings(&id).await;
        assert!(matches!(&read, Err(AdapterError::Protocol(m)) if m == BLANK_WORDS), "{read:?}");
        assert_eq!(a.settings_unavailable(), Some(BLANK_WORDS));
        assert!(a.describe(&id).await.unwrap().sections.is_empty(), "no made-up controls");
        assert!(a.image().is_none(), "nothing from the blank image is kept");
        assert!(a.is_connected());
        let before = s.lock().unwrap().sent.len();
        let write = a.write_settings(&id, &number(&[("profile-1-stick-left-start", 10.0)])).await;
        assert!(matches!(&write, Err(AdapterError::Protocol(m)) if m == BLANK_WORDS), "{write:?}");
        assert_eq!(s.lock().unwrap().sent.len(), before, "nothing was sent");
    }

    #[tokio::test]
    async fn a_mode_the_research_does_not_name_is_left_out_of_the_words_1089() {
        let (mut a, s) = rig();
        let mut image = crate::fake_pad::blank_profile_image();
        image[codec::MODE] = 9;
        s.lock().unwrap().image = image;
        let id = a.device_id();
        a.connect().await.unwrap();
        assert!(a.read_settings(&id).await.is_err());
        assert_eq!(
            a.settings_unavailable(),
            Some("This controller has no saved profile for the mode it is in, so there are no settings to show and its ring lights cannot be set.")
        );
    }

    /// A profile saved in 8BitDo's app is found by the next read, and the real image takes a write.
    #[tokio::test]
    async fn a_profile_saved_later_is_read_and_takes_a_write_1089() {
        let (mut a, s) = rig();
        s.lock().unwrap().image = crate::fake_pad::blank_profile_image();
        let id = a.device_id();
        a.set_writes_enabled(true);
        a.connect().await.unwrap();
        assert!(a.read_settings(&id).await.is_err());
        s.lock().unwrap().image = crate::fake_pad::real_profile_capture().image;
        let props = a.read_settings(&id).await.unwrap();
        assert_eq!(props["active-profile"], PropValue::Choice("1".into()));
        assert_eq!(a.settings_unavailable(), None);
        assert!(!a.describe(&id).await.unwrap().sections.is_empty());
        a.write_settings(&id, &number(&[("profile-1-stick-left-start", 10.0)])).await.unwrap();
        let after = a.read_settings(&id).await.unwrap();
        assert_eq!(after["profile-1-stick-left-start"], PropValue::Number(10.0));
    }

    /// An open pad that was read and has no saved profile.
    async fn read_as_blank() -> (EightBitDoUltimate2, Arc<Mutex<Shared>>) {
        let (mut a, s) = rig();
        s.lock().unwrap().image = crate::fake_pad::blank_profile_image();
        let id = a.device_id();
        a.connect().await.unwrap();
        assert!(a.read_settings(&id).await.is_err());
        assert_eq!(a.no_saved_profile(), Some(BLANK_WORDS));
        (a, s)
    }

    /// The pad is unplugged, or the receiver goes idle: what the last connection said is over.
    #[tokio::test]
    async fn a_new_connection_does_not_carry_the_blank_profile_over_1089() {
        for away in [vec![], vec![Personality::Idle]] {
            let (mut a, s) = read_as_blank().await;
            assert_eq!(a.discover().await.unwrap().len(), 1);
            assert!(a.is_connected(), "a pad that stays keeps its handle");
            s.lock().unwrap().personalities = away.clone();
            a.discover().await.unwrap();
            assert!(!a.is_connected(), "{away:?}");
            assert_eq!(a.no_saved_profile(), None, "{away:?}");
            s.lock().unwrap().personalities = vec![Personality::XInput];
            s.lock().unwrap().image = codec::synthetic_image();
            a.connect().await.unwrap();
            assert_eq!(a.settings_unavailable(), None, "{away:?}");
            let id = a.device_id();
            assert!(a.read_settings(&id).await.is_ok());
        }
    }

    #[tokio::test]
    async fn a_blank_pad_that_then_does_not_answer_says_that_instead_1089() {
        let (mut a, s) = read_as_blank().await;
        s.lock().unwrap().image.clear();
        let id = a.device_id();
        let read = a.read_settings(&id).await;
        assert!(matches!(&read, Err(AdapterError::Protocol(m)) if m == PAD_SILENT), "{read:?}");
        assert_eq!(a.settings_unavailable(), None);
    }

    /// The rings find the blank profile while the channel is being closed or replaced: that
    /// answer belongs to the old connection.
    #[tokio::test]
    async fn a_blank_profile_found_on_a_replaced_channel_is_forgotten_1089() {
        let (mut a, s) = rig();
        a.connect().await.unwrap();
        let handle = a.vendor_handle();
        let opener = FakeOpener(s.clone());
        handle.with(|_| {
            handle.open_with(opener.open_vendor(Personality::XInput).unwrap().unwrap());
            handle.set_no_profile(Some(BLANK_WORDS));
        });
        assert_eq!(handle.no_profile(), None, "the new channel starts clean");
        handle.with(|_| {
            handle.close();
            handle.set_no_profile(Some(BLANK_WORDS));
        });
        assert_eq!(handle.no_profile(), None, "a closed channel says nothing");
    }

    // ------------------------------------------------------------------- create first profile

    fn temp_backup(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir()
            .join(format!("canvas-rgb-1172-{tag}-{}-{nanos}.txt", std::process::id()))
    }

    fn fake_pad_adapter(
        image: Vec<u8>,
        personality: Personality,
    ) -> (EightBitDoUltimate2, crate::fake_pad::FakePad) {
        let pad = crate::fake_pad::FakePad::with_image(image, personality);
        let mut a = EightBitDoUltimate2::with_opener(Arc::new(pad.clone()));
        a.pace = Pace {
            poll_ms: 1,
            chunk_pause: Duration::ZERO,
            write_pause: Duration::ZERO,
            session_pause: Duration::ZERO,
        };
        (a, pad)
    }

    #[tokio::test]
    async fn create_is_refused_when_a_profile_exists_1172() {
        // Real profile image.
        let (mut a, pad) = fake_pad_adapter(
            crate::fake_pad::real_profile_capture().image,
            Personality::XInput,
        );
        a.set_writes_enabled(true);
        a.connect().await.unwrap();
        let path = temp_backup("exists-real");
        let err = a.create_profile(&a.device_id(), &path, false).await.unwrap_err();
        assert!(err.to_string().contains("already has saved profile"), "{err}");
        assert_eq!(pad.report_counts().1, 0, "no write chunks sent");
        assert!(!path.exists(), "no backup written when refused");

        // Invalid cur_slot (3) but slot 0 flag is ENABLED: still NOT blank.
        let mut partial = blank_xinput();
        partial[codec::FLAGS..codec::FLAGS + 4].copy_from_slice(&codec::ENABLED.to_le_bytes());
        let (mut a2, pad2) = fake_pad_adapter(partial, Personality::XInput);
        a2.set_writes_enabled(true);
        a2.connect().await.unwrap();
        let path2 = temp_backup("exists-flag");
        let err2 = a2.create_profile(&a2.device_id(), &path2, false).await.unwrap_err();
        assert!(err2.to_string().contains("already has saved profile"), "{err2}");
        assert_eq!(pad2.report_counts().1, 0, "no write chunks sent");
        assert!(!path2.exists());
    }

    #[tokio::test]
    async fn create_is_refused_with_writes_off_1172() {
        let (mut a, pad) = fake_pad_adapter(
            blank_xinput(),
            Personality::XInput,
        );
        a.connect().await.unwrap();
        let path = temp_backup("writes-off");
        let err = a.create_profile(&a.device_id(), &path, false).await.unwrap_err();
        assert!(err.to_string().contains("turned off"), "{err}");
        assert_eq!(pad.report_counts(), (0, 0, 0, 0), "nothing sent at all");
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn create_is_refused_if_writes_turn_off_before_blocking_write_1172() {
        let (mut a, pad) = fake_pad_adapter(
            blank_xinput(),
            Personality::XInput,
        );
        a.connect().await.unwrap();
        // Flip the shared handle gate directly while leaving the adapter's cached flag true,
        // proving the adapter checks the live gate right before writing.
        a.writes_enabled = true;
        a.vendor.set_writes_enabled(false);
        let path = temp_backup("writes-off-late");
        let err = a.create_profile(&a.device_id(), &path, false).await.unwrap_err();
        assert!(err.to_string().contains("turned off"), "{err}");
        assert_eq!(pad.report_counts(), (0, 0, 0, 0), "nothing sent at all");
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn create_is_refused_over_bluetooth_1172() {
        let (mut a, pad) = fake_pad_adapter(
            blank_xinput(),
            Personality::Bluetooth,
        );
        a.set_writes_enabled(true);
        a.connect().await.unwrap();
        let path = temp_backup("bt");
        let err = a.create_profile(&a.device_id(), &path, false).await.unwrap_err();
        assert!(err.to_string().contains("2.4G receiver or a USB cable"), "{err}");
        assert!(pad.sent_reports().is_empty(), "nothing sent over Bluetooth");
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn create_is_refused_on_idle_dinput_and_unknown_mode_1172() {
        for p in [Personality::Idle, Personality::DInput] {
            let (mut a, pad) = fake_pad_adapter(blank_xinput(), p);
            a.set_writes_enabled(true);
            a.connect().await.unwrap();
            let path = temp_backup("personality");
            let err = a.create_profile(&a.device_id(), &path, false).await.unwrap_err();
            assert!(err.to_string().contains("2.4G receiver or a USB cable"), "{p:?}: {err}");
            assert_eq!(pad.report_counts().1, 0, "{p:?}: no write chunks");
            assert!(!path.exists());
        }

        let mut bad_mode = blank_xinput();
        bad_mode[codec::MODE..codec::MODE + 2].copy_from_slice(&9u16.to_le_bytes());
        let (mut a, pad) = fake_pad_adapter(bad_mode, Personality::XInput);
        a.set_writes_enabled(true);
        a.connect().await.unwrap();
        let path = temp_backup("unknown-mode");
        let err = a.create_profile(&a.device_id(), &path, false).await.unwrap_err();
        assert!(err.to_string().contains("unknown mode"), "{err}");
        assert_eq!(pad.report_counts().1, 0, "no write chunks for unknown mode");
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn create_saves_a_copy_before_the_first_write_1172() {
        let blank = blank_xinput();
        let (mut a, pad) = fake_pad_adapter(blank.clone(), Personality::XInput);
        a.set_writes_enabled(true);
        a.connect().await.unwrap();
        let path = temp_backup("saved-copy");
        let mode = a.create_profile(&a.device_id(), &path, false).await.unwrap();
        assert_eq!(mode, "XInput");
        let text = std::fs::read_to_string(&path).expect("backup file exists");
        let parsed = probe::ProfileCapture::from_text(&text).expect("backup parses");
        assert_eq!(parsed.image, blank, "backup holds the exact old blank image");
        let _ = std::fs::remove_file(&path);
        assert!(pad.report_counts().1 > 0);

        // Failed save sends zero write chunks.
        let (mut a2, pad2) = fake_pad_adapter(blank.clone(), Personality::XInput);
        a2.set_writes_enabled(true);
        a2.connect().await.unwrap();
        let bad_path = temp_backup("save-fail");
        std::fs::create_dir_all(&bad_path).unwrap();
        let err = a2.create_profile(&a2.device_id(), &bad_path, false).await.unwrap_err();
        assert!(err.to_string().contains("backup copy could not be saved"), "{err}");
        assert_eq!(pad2.report_counts().1, 0, "zero write chunks when save fails");
        let _ = std::fs::remove_dir_all(&bad_path);

        // Failed read-back verification sends zero write chunks.
        fn corrupt_backup(_: &std::path::Path, _: &probe::ProfileCapture) -> Result<(), String> {
            Err("the saved backup did not match what was read from the controller".into())
        }
        let (mut a3, pad3) = fake_pad_adapter(blank, Personality::XInput);
        a3.set_writes_enabled(true);
        a3.connect().await.unwrap();
        let err3 = a3
            .create_profile_inner(&a3.device_id(), &temp_backup("verify-fail"), false, corrupt_backup)
            .await
            .unwrap_err();
        assert!(err3.to_string().contains("did not match"), "{err3}");
        assert_eq!(pad3.report_counts().1, 0, "zero write chunks when backup verify fails");
    }

    #[tokio::test]
    async fn a_failed_read_back_restores_the_copy_1172() {
        let blank = blank_xinput();
        let (mut a, pad) = fake_pad_adapter(blank.clone(), Personality::XInput);
        a.set_writes_enabled(true);
        a.connect().await.unwrap();
        pad.scribble_on_next_commit(codec::NAME);
        let path = temp_backup("restore-ok");
        let err = a.create_profile(&a.device_id(), &path, false).await.unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("did not read back as written"), "{msg}");
        assert!(msg.contains("read back as saved"), "{msg}");
        assert_eq!(pad.image(), blank, "copy was restored byte for byte");
        let _ = std::fs::remove_file(&path);

        // When restore itself cannot be confirmed (write landed wrong, then pad stops taking
        // writes), error says so and names the copy.
        let (mut a2, pad2) = fake_pad_adapter(blank, Personality::XInput);
        a2.set_writes_enabled(true);
        a2.connect().await.unwrap();
        pad2.scribble_on_next_commit(codec::NAME);
        pad2.vanish_after_write_chunks(37); // vanishes during the restore's first write chunk
        let path2 = temp_backup("restore-fail");
        let name2 = path2.file_name().unwrap().to_string_lossy().into_owned();
        let err2 = a2.create_profile(&a2.device_id(), &path2, false).await.unwrap_err();
        let msg2 = err2.to_string();
        assert!(msg2.contains("could not be confirmed back"), "{msg2}");
        assert!(msg2.contains(&name2), "error names backup file: {msg2}");
        let _ = std::fs::remove_file(&path2);
    }

    #[tokio::test]
    async fn pad_vanishes_after_first_chunk_says_what_is_known_and_where_the_copy_is_1172() {
        let blank = blank_xinput();
        let (mut a, pad) = fake_pad_adapter(blank, Personality::XInput);
        a.set_writes_enabled(true);
        a.connect().await.unwrap();
        pad.vanish_after_write_chunks(1);
        let path = temp_backup("vanish-chunk1");
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let err = a.create_profile(&a.device_id(), &path, false).await.unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("could not be confirmed back"), "{msg}");
        assert!(msg.contains("may be partly written"), "{msg}");
        assert!(msg.contains(&format!("peripheral-backups/{name}")), "error names backup file: {msg}");
        assert!(path.exists(), "backup file stays on disk");
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn pad_vanishes_mid_write_reports_partly_written_and_backup_1172() {
        let blank = blank_xinput();
        let (mut a, pad) = fake_pad_adapter(blank, Personality::XInput);
        a.set_writes_enabled(true);
        a.connect().await.unwrap();
        pad.vanish_after_write_chunks(5);
        let path = temp_backup("vanish-chunk5");
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let err = a.create_profile(&a.device_id(), &path, false).await.unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("could not be confirmed back"), "{msg}");
        assert!(msg.contains("may be partly written"), "{msg}");
        assert!(msg.contains(&format!("peripheral-backups/{name}")), "error names backup file: {msg}");
        assert!(path.exists(), "backup file stays on disk");
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn pad_unplugged_between_backup_and_write_sends_zero_write_chunks_1172() {
        let blank = blank_xinput();
        let (mut a, pad) = fake_pad_adapter(blank, Personality::XInput);
        a.set_writes_enabled(true);
        a.connect().await.unwrap();
        let path = temp_backup("unplug-after-backup");
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let pad_hook = pad.clone();
        let err = a
            .create_profile_inner(&a.device_id(), &path, false, move |p, c| {
                s3::save_and_verify_backup(p, c)?;
                pad_hook.vanish_now();
                Ok(())
            })
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("could not be re-read before writing"), "{msg}");
        assert!(msg.contains("nothing was written"), "{msg}");
        assert!(msg.contains(&format!("peripheral-backups/{name}")), "{msg}");
        assert_eq!(pad.report_counts().1, 0, "zero write chunks sent");
        assert!(path.exists(), "backup file stays on disk");
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn mode_changes_between_read_and_write_sends_zero_write_chunks_1172() {
        let blank = blank_xinput();
        let mut shifted = blank.clone();
        shifted[codec::MODE..codec::MODE + 2].copy_from_slice(&0u16.to_le_bytes());
        let (mut a, pad) = fake_pad_adapter(blank, Personality::XInput);
        a.set_writes_enabled(true);
        a.connect().await.unwrap();
        let path = temp_backup("mode-change");
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let pad_hook = pad.clone();
        let shifted_hook = shifted.clone();
        let err = a
            .create_profile_inner(&a.device_id(), &path, false, move |p, c| {
                s3::save_and_verify_backup(p, c)?;
                pad_hook.set_image(shifted_hook);
                Ok(())
            })
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("mode or saved data changed before writing"), "{msg}");
        assert!(msg.contains("nothing was written"), "{msg}");
        assert!(msg.contains(&format!("peripheral-backups/{name}")), "{msg}");
        assert_eq!(pad.report_counts().1, 0, "zero write chunks sent");
        assert_eq!(pad.image(), shifted, "pad's new mode image was untouched");
        assert!(path.exists(), "backup file stays on disk");
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn writes_turned_off_between_backup_and_write_sends_zero_write_chunks_1172() {
        let blank = blank_xinput();
        let (mut a, pad) = fake_pad_adapter(blank.clone(), Personality::XInput);
        a.set_writes_enabled(true);
        a.connect().await.unwrap();
        let path = temp_backup("writes-off-after-backup");
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let handle_hook = a.vendor.clone();
        let err = a
            .create_profile_inner(&a.device_id(), &path, false, move |p, c| {
                s3::save_and_verify_backup(p, c)?;
                handle_hook.set_writes_enabled(false);
                Ok(())
            })
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("turned off before writing"), "{msg}");
        assert!(msg.contains("nothing was written"), "{msg}");
        assert!(msg.contains(&format!("peripheral-backups/{name}")), "{msg}");
        assert_eq!(pad.report_counts().1, 0, "zero write chunks sent");
        assert_eq!(pad.image(), blank);
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn restore_fails_when_pad_ignores_writes_tells_person_what_happened_1172() {
        let blank = blank_xinput();
        let (mut a, pad) = fake_pad_adapter(blank.clone(), Personality::XInput);
        a.set_writes_enabled(true);
        a.connect().await.unwrap();
        pad.scribble_on_next_commit(codec::NAME);
        pad.ignore_writes_after_commit();
        let path = temp_backup("restore-ignored");
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let err = a.create_profile(&a.device_id(), &path, false).await.unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("did not read back as written"), "{msg}");
        assert!(msg.contains("could not be confirmed back"), "{msg}");
        assert!(msg.contains("still differs"), "{msg}");
        assert!(msg.contains("may be partly written"), "{msg}");
        assert!(msg.contains(&format!("peripheral-backups/{name}")), "{msg}");
        assert_ne!(pad.image(), blank, "pad really did not return to blank");
        assert!(path.exists(), "backup file stays on disk");
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn pad_vanishes_after_commit_says_what_is_known_and_where_the_copy_is_1172() {
        let blank = blank_xinput();
        let (mut a, pad) = fake_pad_adapter(blank, Personality::XInput);
        a.set_writes_enabled(true);
        a.connect().await.unwrap();
        pad.vanish_after_commit();
        let path = temp_backup("vanish-commit");
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let err = a.create_profile(&a.device_id(), &path, false).await.unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("commit was sent"), "{msg}");
        assert!(msg.contains("could not be read back"), "{msg}");
        assert!(msg.contains(&name), "error names backup file: {msg}");
        assert!(path.exists(), "backup file stays on disk");
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn the_new_image_keeps_the_mode_and_selects_slot_0_1172() {
        let blank = blank_xinput();
        let (mut a, pad) = fake_pad_adapter(blank.clone(), Personality::XInput);
        a.set_writes_enabled(true);
        a.connect().await.unwrap();
        let id = a.device_id();
        let path = temp_backup("happy");
        let mode = a.create_profile(&id, &path, false).await.unwrap();
        assert_eq!(mode, "XInput");
        let img = pad.image();
        assert_eq!(codec::stored_mode(&img), Some("XInput"), "mode kept");
        assert_eq!(codec::active_profile(&img), Some(0), "slot 0 selected");
        assert_eq!(&img[codec::FLAGS..codec::FLAGS + 4], &codec::ENABLED.to_le_bytes());
        // Unknown fields stay untouched as read from the blank pad.
        assert_eq!(&img[0x0C..0x10], &blank[0x0C..0x10], "crc_value kept");
        assert_eq!(&img[codec::SINGLE + ring::SINGLE_LEN..], &blank[codec::SINGLE + ring::SINGLE_LEN..]);

        // Settings read now succeeds.
        let props = a.read_settings(&id).await.unwrap();
        assert_eq!(props["active-profile"], PropValue::Choice("1".into()));

        // A ring write is now accepted on the same handle.
        let handle = a.vendor_handle();
        handle.set_idle_source(Arc::new(|| Duration::from_secs(60)));
        let mut rings = ring::RingLightAdapter::without_store(handle).without_pauses();
        use canvas_proto::traits::DeviceAdapter as _;
        let red = vec![canvas_proto::color::Rgb8::new(255, 0, 0); ring::RING_LEDS];
        rings.write_frame(&ring::ring_device_id(), &red).await.unwrap();
        assert!(rings.status().complete, "ring write succeeded: {:?}", rings.status());
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn a_concurrent_create_cannot_start_a_second_write_1172() {
        let blank = blank_xinput();
        let (mut a, pad) = fake_pad_adapter(blank, Personality::XInput);
        a.set_writes_enabled(true);
        a.connect().await.unwrap();
        // Simulate an in-flight create on the shared handle (e.g. CLI while UI clicked).
        a.vendor
            .inner
            .creating_profile
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let path = temp_backup("concurrent");
        let err = a.create_profile(&a.device_id(), &path, false).await.unwrap_err();
        assert!(matches!(err, AdapterError::Unsupported(CREATE_IN_PROGRESS)), "{err:?}");
        assert_eq!(pad.report_counts(), (0, 0, 0, 0), "zero reports sent");
        assert!(!path.exists());
        a.vendor
            .inner
            .creating_profile
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }

    #[tokio::test]
    async fn dry_run_checks_everything_without_writing_1172() {
        let blank = blank_xinput();
        let (mut a, pad) = fake_pad_adapter(blank.clone(), Personality::XInput);
        a.set_writes_enabled(true);
        a.connect().await.unwrap();
        let path = temp_backup("dry-run");
        let mode = a.create_profile(&a.device_id(), &path, true).await.unwrap();
        assert_eq!(mode, "XInput");
        assert_eq!(pad.report_counts(), (36, 0, 0, 0), "only the fresh read ran");
        assert_eq!(pad.image(), blank);
        assert!(!path.exists(), "dry run writes no backup file");
    }

    #[test]
    fn save_and_verify_backup_rejects_corrupted_file_1172() {
        let path = temp_backup("verify-corrupt");
        let capture = crate::fake_pad::capture_of(
            &blank_xinput(),
            Personality::XInput,
        );
        s3::save_and_verify_backup(&path, &capture).unwrap();
        let mut wrong = capture.image.clone();
        wrong[0] ^= 0x01;
        let err = s3::verify_backup_file(&path, &wrong).unwrap_err();
        assert!(err.contains("did not match"), "{err}");
        // A file the disk damaged after the save fails the save itself.
        let other = crate::fake_pad::capture_of(
            &crate::fake_pad::ring_fixture_image(),
            Personality::XInput,
        );
        for damaged in [other.to_text(), String::new()] {
            assert!(s3::save_and_verify_backup_after(&path, &capture, |p| {
                std::fs::write(p, &damaged).unwrap();
            })
            .is_err());
        }
        let _ = std::fs::remove_file(&path);
    }

    // -------------------------------------------------------------------------------- describe

    #[tokio::test]
    async fn the_schema_has_the_sections_the_pad_has() {
        let (mut a, _) = rig();
        let schema = a.describe(&a.device_id()).await.unwrap();
        assert_eq!(schema.kind, PeripheralKind::GameController);
        let ids: Vec<&str> = schema.sections.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, ["profiles", "buttons", "profile-1", "profile-2", "profile-3"]);
        assert_eq!(schema.sections[0].title, "Profiles");
        assert_eq!(schema.sections[2].title, "Profile 1");
    }

    #[tokio::test]
    async fn the_schema_carries_the_real_ranges_steps_and_options() {
        let (mut a, _) = rig();
        let schema = a.describe(&a.device_id()).await.unwrap();
        let kind = |key: &str| schema.property(key).unwrap().kind.clone();
        assert_eq!(
            kind("active-profile"),
            PropKind::Choice { options: vec!["1".into(), "2".into(), "3".into()], default: "1".into() }
        );
        assert_eq!(kind("profile-1-in-use"), PropKind::Bool { default: false });
        // The ranges are percentages of the travel.
        assert_eq!(
            kind("profile-1-stick-left-start"),
            PropKind::Number { min: 0.0, max: 100.0, step: 1.0, default: 0.0 }
        );
        assert_eq!(
            kind("profile-2-trigger-right-end"),
            PropKind::Number { min: 0.0, max: 100.0, step: 1.0, default: 0.0 }
        );
        // The motor strengths are 0 to 100 in steps of 20: the vendor stores 0.0..1.0 in 0.2 steps.
        assert_eq!(
            kind("profile-3-vibration-left"),
            PropKind::Number { min: 0.0, max: 100.0, step: 20.0, default: 0.0 }
        );
        // A button row offers the named targets and "another action".
        let PropKind::Choice { options, .. } = kind("button-a") else { panic!("button-a is a choice") };
        assert!(options.contains(&"a".to_string()));
        assert!(options.contains(&"other".to_string()));
        // Every target the sources name, and "another action" on top.
        assert_eq!(options.len(), codec::TARGETS.len() + 1);
        for (id, _) in codec::TARGETS {
            assert!(options.contains(&id.to_string()), "{id} is missing");
        }
        let PropKind::Choice { options, .. } = kind("profile-1-paddle-1") else {
            panic!("profile-1-paddle-1 is a choice")
        };
        assert!(options.contains(&"none".to_string()));
    }

    #[tokio::test]
    async fn the_active_profile_the_map_and_the_motors_are_read_only() {
        let (mut a, _) = rig();
        let schema = a.describe(&a.device_id()).await.unwrap();
        assert!(!schema.is_writable("active-profile"));
        assert!(!schema.is_writable("profile-1-in-use"));
        for slot in 0..codec::EXTRA_BUTTON_FIRST {
            assert!(!schema.is_writable(&button_key(slot)), "{slot} must be read-only");
        }
        for profile in 0..codec::PROFILES {
            assert!(!schema.is_writable(&format!("profile-{}-vibration-left", profile + 1)));
        }
        // The ranges are the only things this adapter writes.
        for key in [
            "profile-1-stick-left-start",
            "profile-1-trigger-right-end",
            "profile-3-stick-right-start",
        ] {
            assert!(schema.is_writable(key), "{key} must be writable");
        }
        // The paddles of the active profile can be written: the map writer is the vendor's own
        // shape (one short chunk per entry, then the commit).
        for profile in 0..codec::PROFILES {
            for slot in 0..4 {
                assert!(
                    schema.is_writable(&paddle_key(profile, slot)),
                    "{} must be writable",
                    paddle_key(profile, slot)
                );
            }
        }
    }

    #[tokio::test]
    async fn the_settings_this_build_cannot_name_are_listed_as_unreported() {
        let (mut a, _) = rig();
        let schema = a.describe(&a.device_id()).await.unwrap();
        for key in ["profile-1-name", "profile-2-ring-theme", "profile-3-macros", "trigger-mode", "firmware-version"] {
            assert!(schema.unreported.contains(&key.to_string()), "{key} is not listed");
        }
    }

    // -------------------------------------------------------------------------------- the read

    #[tokio::test]
    async fn the_read_returns_the_values_the_image_holds() {
        let (mut a, _) = rig();
        a.connect().await.unwrap();
        let props = a.read_settings(&a.device_id()).await.unwrap();
        // The synthetic image has the active profile 3.
        assert_eq!(props.get("active-profile"), Some(&PropValue::Choice("3".into())));
        assert_eq!(props.get("profile-1-in-use"), Some(&PropValue::Bool(true)));
        assert_eq!(props.get("profile-2-in-use"), Some(&PropValue::Bool(false)));
        // Profile 1: the stick bytes 10, 120, 11, 121 as percentages.
        assert_eq!(
            props.get("profile-1-stick-left-start"),
            Some(&PropValue::Number(codec::byte_to_percent(10)))
        );
        assert_eq!(
            props.get("profile-1-stick-right-end"),
            Some(&PropValue::Number(codec::byte_to_percent(121)))
        );
        assert_eq!(
            props.get("profile-1-trigger-left-start"),
            Some(&PropValue::Number(codec::byte_to_percent(5)))
        );
        // The motors: 0.8 and 0.4 as the percent the vendor stores them in.
        assert_eq!(props.get("profile-1-vibration-left"), Some(&PropValue::Number(80.0)));
        assert_eq!(props.get("profile-1-vibration-right"), Some(&PropValue::Number(40.0)));
        // The four extra buttons of profile 1: A, none, Start and an unnamed mask.
        assert_eq!(props.get("profile-1-paddle-1"), Some(&PropValue::Choice("a".into())));
        assert_eq!(props.get("profile-1-paddle-2"), Some(&PropValue::Choice("none".into())));
        assert_eq!(props.get("profile-1-paddle-3"), Some(&PropValue::Choice("start".into())));
        assert_eq!(props.get("profile-1-paddle-4"), Some(&PropValue::Choice("other".into())));
        // The button map of the active profile (3): its map record is not in use, so every slot
        // holds nothing.
        assert_eq!(props.get("button-a"), Some(&PropValue::Choice("none".into())));
    }

    #[tokio::test]
    async fn describe_and_read_settings_agree_on_the_keys() {
        let (mut a, _) = rig();
        a.connect().await.unwrap();
        let schema = a.describe(&a.device_id()).await.unwrap();
        let props = a.read_settings(&a.device_id()).await.unwrap();
        let schema_keys: BTreeSet<&str> = schema.properties().map(|p| p.key.as_str()).collect();
        let read_keys: BTreeSet<&str> = props.keys().map(|k| k.as_str()).collect();
        assert_eq!(schema_keys, read_keys, "every property the pad has is read back");
        // Nothing is invented: a profile name is text and the property model has no text kind.
        assert!(schema.property("profile-1-name").is_none());
        assert!(!props.contains_key("profile-1-name"));
    }

    #[tokio::test]
    async fn every_value_read_lies_inside_its_kind() {
        let (mut a, _) = rig();
        a.connect().await.unwrap();
        let schema = a.describe(&a.device_id()).await.unwrap();
        let props = a.read_settings(&a.device_id()).await.unwrap();
        for def in schema.properties() {
            let value = props.get(&def.key).unwrap_or_else(|| panic!("{} was not read", def.key));
            match (&def.kind, value) {
                (PropKind::Number { min, max, step, .. }, PropValue::Number(n)) => {
                    assert!(*n >= *min && *n <= *max, "{} is {n}, outside {min}..{max}", def.key);
                    assert!(
                        ((*n - *min) / *step).fract() == 0.0,
                        "{} is {n}, not a multiple of {step}",
                        def.key
                    );
                }
                (PropKind::Choice { options, .. }, PropValue::Choice(c)) => {
                    assert!(options.contains(c), "{} has the option {c:?}", def.key);
                }
                (PropKind::Bool { .. }, PropValue::Bool(_)) => {}
                other => panic!("{} has the wrong kind of value: {other:?}", def.key),
            }
        }
    }

    #[tokio::test]
    async fn the_read_sends_the_thirty_six_chunk_requests_of_the_image() {
        let (mut a, s) = rig();
        a.connect().await.unwrap();
        a.read_settings(&a.device_id()).await.unwrap();
        let sent = s.lock().unwrap().sent.clone();
        assert_eq!(sent.len(), 36);
        for request in &sent {
            assert_eq!(request.len(), 64, "every report goes out at its full length");
            assert_eq!(request[0], 0x81);
            assert_eq!(request[1], 0x04);
            assert_eq!(u16::from_le_bytes([request[2], request[3]]), 2, "request word 2 is a read");
        }
        // The offsets walk the image in order.
        let mut at = 0usize;
        for request in &sent {
            assert_eq!(u32::from_le_bytes(request[14..18].try_into().unwrap()) as usize, at);
            at += (u32::from_le_bytes(request[6..10].try_into().unwrap()) & 0xFFFF) as usize;
        }
        assert_eq!(at, codec::IMAGE_LEN);
    }

    #[tokio::test]
    async fn a_pad_that_answers_nothing_is_an_error() {
        let (mut a, s) = rig();
        s.lock().unwrap().image = Vec::new();
        a.connect().await.unwrap();
        let err = a.read_settings(&a.device_id()).await.unwrap_err();
        assert!(
            matches!(&err, AdapterError::Protocol(m) if m.contains("did not answer")),
            "{err:?}"
        );
    }

    // ------------------------------------------------------------------------------- the events

    #[test]
    fn a_bluetooth_path_carries_the_hid_service_guid_566() {
        // The interface path Windows gives the pad's HID-over-GATT collection, and a cable's.
        let ble = br"\?\hid#{00001812-0000-1000-8000-00805f9b34fb}_dev_vid&022dc8_pid&6012_rev&0001_000000000000#b&0000000&0&000f#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        let upper = br"\?\HID#{00001812-0000-1000-8000-00805F9B34FB}_Dev_VID&022dc8_PID&6012";
        let cable = br"\?\hid#vid_2dc8&pid_6012&mi_00#8&1234&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        // The shape hidapi listed for a real pad (the Bluetooth address and instance are made up).
        let listed = br"\\?\HID#{00001812-0000-1000-8000-00805f9b34fb}_Dev_VID&122dc8_PID&6012_REV&0001_000000000000#c&0000000&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert!(is_bluetooth_path(listed));
        assert!(is_bluetooth_path(ble));
        assert!(is_bluetooth_path(upper), "the match ignores case");
        assert!(!is_bluetooth_path(cable));
    }

    #[tokio::test]
    async fn over_bluetooth_the_pad_reports_its_battery_and_says_why_settings_are_unavailable_566() {
        let (mut a, s) = rig();
        s.lock().unwrap().personalities = vec![Personality::Bluetooth];
        s.lock().unwrap().gamepad.push_back(ble_capture::REST.to_vec());
        a.connect().await.expect("the gamepad collection opens over Bluetooth");

        let info = a.info();
        assert_eq!(info.name, DISPLAY_NAME);
        assert_eq!(info.connection, Some(ConnectionKind::Bluetooth));
        assert_eq!(info.location, "ble:2dc8:6012");
        assert!(info.connected);

        let events = a.read_events(10).await.unwrap();
        assert_eq!(events, vec![PeripheralEvent::Battery { level: Some(90), charging: false }]);

        let err = a.read_settings(&a.device_id()).await.unwrap_err();
        assert!(matches!(&err, AdapterError::Protocol(m) if m == BLUETOOTH_NO_SETTINGS), "{err:?}");
        assert!(s.lock().unwrap().sent.is_empty(), "nothing is sent to the pad over Bluetooth");
    }

    #[tokio::test]
    async fn a_write_after_the_pad_moved_to_bluetooth_sends_nothing_566() {
        let (mut a, s) = rig();
        a.set_writes_enabled(true);
        a.connect().await.unwrap();
        let id = a.device_id();
        a.read_settings(&id).await.expect("the XInput pad reads");
        let sent_before = s.lock().unwrap().sent.len();
        // The pad leaves the receiver for Bluetooth; the old vendor handle is still open.
        s.lock().unwrap().personalities = vec![Personality::Bluetooth];
        let err = a.write_settings(&id, &number(&[("profile-1-stick-left-start", 20.0)])).await.unwrap_err();
        assert!(matches!(&err, AdapterError::Protocol(m) if m == BLUETOOTH_NO_SETTINGS), "{err:?}");
        assert_eq!(s.lock().unwrap().sent.len(), sent_before, "nothing goes out on the old channel");
    }

    #[tokio::test]
    async fn a_write_over_dinput_or_idle_receiver_sends_nothing_1155() {
        for (personality, expected) in [
            (Personality::DInput, DINPUT_NO_SETTINGS),
            (Personality::Idle, RECEIVER_IDLE),
        ] {
            let (mut a, s) = rig();
            a.set_writes_enabled(true);
            s.lock().unwrap().personalities = vec![Personality::XInput];
            a.connect().await.unwrap();
            let id = a.device_id();
            a.read_settings(&id).await.expect("initial XInput read");
            let sent_before = s.lock().unwrap().sent.len();

            s.lock().unwrap().personalities = vec![personality];
            let err = a.write_settings(&id, &number(&[("profile-1-stick-left-start", 20.0)])).await.unwrap_err();
            assert!(matches!(&err, AdapterError::Protocol(m) if m == expected), "{personality:?}: {err:?}");
            assert_eq!(s.lock().unwrap().sent.len(), sent_before, "{personality:?}: nothing was sent");
        }
    }

    #[test]
    fn dinput_is_marked_not_tried_and_messages_are_plain_1155() {
        let rows = connections();
        let dinput = rows.iter().find(|c| c.kind == ConnectionKind::DInput).expect("dinput row");
        assert!(!dinput.tried, "DInput has not been tried on hardware");
        assert!(!dinput.read_settings && !dinput.change_settings && !dinput.rings);
        assert!(!dinput.buttons_sticks);
        assert_eq!(dinput.battery, BatteryKind::None);
        plain(DINPUT_NO_SETTINGS);
        plain(BLUETOOTH_NO_SETTINGS);
    }

    /// Words only a developer understands: no message a person reads may carry them.
    fn plain(message: &str) {
        let lower = message.to_ascii_lowercase();
        for word in ["research", "descriptor", "0x", "vendor channel", "personality", "report", "chunk", "hid"] {
            assert!(!lower.contains(word), "{word:?} in {message:?}");
        }
    }

    /// A connection that carries no settings offers none: the editor draws no control for it and
    /// does not promise a later read. The DInput arm is the pad on the receiver, where no vendor
    /// collection exists.
    #[tokio::test]
    async fn a_connection_with_no_settings_offers_none_and_says_why_in_plain_words() {
        for personality in [Personality::Bluetooth, Personality::DInput] {
            let (mut a, s) = rig();
            a.set_writes_enabled(true);
            s.lock().unwrap().personalities = vec![personality];
            a.discover().await.unwrap();
            let id = a.device_id();
            let schema = a.describe(&id).await.unwrap();
            assert!(schema.sections.is_empty(), "{personality:?}: {:?}", schema.sections);

            a.connect().await.unwrap();
            let AdapterError::Protocol(read) = a.read_settings(&id).await.unwrap_err() else {
                panic!("{personality:?}: the read is refused in words");
            };
            plain(&read);
            assert!(read.contains("2.4G receiver"), "it says what to do: {read}");
            let AdapterError::Protocol(write) = a
                .write_settings(&id, &number(&[("profile-1-stick-left-start", 20.0)]))
                .await
                .unwrap_err()
            else {
                panic!("{personality:?}: the write is refused in words");
            };
            assert_eq!(write, read);
            assert!(s.lock().unwrap().sent.is_empty(), "nothing is sent to the pad");

            // Back on the receiver in XInput the settings are offered again.
            s.lock().unwrap().personalities = vec![Personality::XInput];
            a.discover().await.unwrap();
            assert!(!a.describe(&id).await.unwrap().sections.is_empty());
        }
    }

    #[tokio::test]
    async fn a_pad_that_stays_silent_is_reported_in_plain_words() {
        for personality in [Personality::XInput, Personality::Idle] {
            let (mut a, s) = rig();
            s.lock().unwrap().personalities = vec![personality];
            s.lock().unwrap().image = Vec::new();
            a.connect().await.unwrap();
            let AdapterError::Protocol(message) = a.read_settings(&a.device_id()).await.unwrap_err()
            else {
                panic!("a silent pad keeps its handle");
            };
            plain(&message);
            assert!(message.contains("Read again"), "{message}");
            assert_eq!(
                message.contains("no controller is linked"),
                personality == Personality::Idle,
                "{message}"
            );
        }
    }

    #[tokio::test]
    async fn the_dinput_personality_reports_the_battery_and_the_paddles() {
        let (mut a, s) = rig();
        s.lock().unwrap().personalities = vec![Personality::DInput];
        let mut report = vec![0u8; 34];
        report[0] = 0x04;
        report[8] = 0x20; // the left paddle
        report[14] = 0x80 | 42; // charging, 42 %
        s.lock().unwrap().gamepad.push_back(report);
        a.connect().await.unwrap();
        let events = a.read_events(10).await.unwrap();
        assert_eq!(
            events,
            vec![
                PeripheralEvent::Battery { level: Some(42), charging: true },
                PeripheralEvent::Notice { message: "left-paddle".into() },
            ]
        );
    }

    // ------------------------------------------------------------------------------- the writes

    #[tokio::test]
    async fn writes_are_off_until_a_caller_turns_them_on() {
        let (mut a, s) = rig();
        a.connect().await.unwrap();
        a.read_settings(&a.device_id()).await.unwrap();
        let before = s.lock().unwrap().sent.len();
        let err = a
            .write_settings(
                &a.device_id(),
                &number(&[("profile-1-stick-left-start", 20.0)]),
            )
            .await
            .unwrap_err();
        assert!(matches!(err, AdapterError::Unsupported(_)), "{err:?}");
        assert_eq!(s.lock().unwrap().sent.len(), before, "nothing reached the pad");
        assert!(!a.writes_enabled());
    }

    #[tokio::test]
    async fn a_write_sends_the_field_write_and_then_the_commit() {
        let (mut a, s) = rig();
        a.connect().await.unwrap();
        a.read_settings(&a.device_id()).await.unwrap();
        let before = s.lock().unwrap().sent.len();
        a.set_writes_enabled(true);
        assert!(a.writes_enabled());
        a.write_settings(&a.device_id(), &number(&[("profile-1-stick-left-start", 20.0)]))
            .await
            .unwrap();
        let sent = session(&s, before);
        assert_eq!(
            sent.len(),
            6,
            "Reportstate(0), the select, the write, the select, the commit, Reportstate(1)"
        );
        assert_eq!(sent[0], codec::report_state_request(0));
        assert_eq!(sent[1], codec::platform_select_request(codec::MODE_XINPUT));
        assert_eq!(sent[2].len(), 64);
        assert_eq!(u16::from_le_bytes([sent[2][2], sent[2][3]]), 1, "request word 1 is a write");
        assert_eq!(sent[3], codec::platform_select_request(codec::MODE_XINPUT));
        assert_eq!(sent[4], codec::commit_request());
        assert_eq!(sent[5], codec::report_state_request(1));
        // The byte that went out is the percentage the caller asked for.
        let field = codec::field_of("profile-1-stick-left-start").unwrap();
        let at = u32::from_le_bytes(sent[2][14..18].try_into().unwrap()) as usize;
        assert_eq!(at, field.record_at);
        assert_eq!(sent[2][codec::DATA_AT + field.byte_in_record], codec::percent_to_byte(20.0));
    }

    #[tokio::test]
    async fn the_ring_adapter_sees_the_channel_the_pad_adapter_opens_and_nothing_else() {
        let (mut a, s) = rig();
        let handle = a.vendor_handle();
        assert!(!handle.is_open(), "closed until the pad adapter opens it");
        a.connect().await.unwrap();
        assert!(handle.is_open(), "the clone sees the channel the adapter opened");
        assert_eq!(s.lock().unwrap().opens, 1, "one open, shared, never a second");
        // A report sent through the shared handle lands on the same pad channel.
        let sent = handle
            .with(|v| v.send_report(&codec::read_request(0).unwrap()))
            .expect("the channel is open")
            .is_ok();
        assert!(sent);
        assert_eq!(s.lock().unwrap().sent.last(), Some(&codec::read_request(0).unwrap()));
        a.disconnect().await.unwrap();
        assert!(!handle.is_open(), "closing the adapter closes the shared channel");
        assert!(handle.with(|_| ()).is_none());
    }

    #[tokio::test]
    async fn the_write_gate_and_the_present_flag_are_shared_through_the_handle() {
        let (mut a, _s) = rig();
        let handle = a.vendor_handle();
        assert!(!handle.writes_enabled());
        a.set_writes_enabled(true);
        assert!(handle.writes_enabled(), "the daemon turns one gate and both adapters obey it");
        a.set_writes_enabled(false);
        assert!(!handle.writes_enabled());
        assert!(!handle.pad_present());
        a.discover().await.unwrap();
        assert!(handle.pad_present(), "an XInput pad is present once discovered");
    }

    #[tokio::test]
    async fn a_settings_read_through_a_shared_handle_still_reads_the_whole_image() {
        let (mut a, s) = rig();
        a.connect().await.unwrap();
        let props = a.read_settings(&a.device_id()).await.unwrap();
        assert!(!props.is_empty());
        assert_eq!(s.lock().unwrap().sent.len(), 36, "36 read reports, as before the refactor");
        assert_eq!(a.image().map(<[u8]>::len), Some(codec::IMAGE_LEN));
    }

    #[tokio::test]
    async fn a_write_without_a_prior_read_is_refused() {
        let (mut a, s) = rig();
        a.connect().await.unwrap();
        a.set_writes_enabled(true);
        let before = s.lock().unwrap().sent.len();
        let err = a
            .write_settings(&a.device_id(), &number(&[("profile-1-stick-left-start", 20.0)]))
            .await
            .unwrap_err();
        assert!(matches!(&err, AdapterError::Protocol(m) if m.contains("Press Read again")), "{err:?}");
        assert_eq!(s.lock().unwrap().sent.len(), before);
    }

    #[tokio::test]
    async fn an_unknown_key_is_refused_with_a_clear_error() {
        let (mut a, s) = rig();
        a.connect().await.unwrap();
        a.read_settings(&a.device_id()).await.unwrap();
        a.set_writes_enabled(true);
        let before = s.lock().unwrap().sent.len();
        let err = a
            .write_settings(&a.device_id(), &number(&[("profile-9-stick-left-start", 20.0)]))
            .await
            .unwrap_err();
        assert!(
            matches!(&err, AdapterError::Protocol(m) if m.contains("no setting with that name")),
            "{err:?}"
        );
        let err = a
            .write_settings(&a.device_id(), &choice(&[("profile-1-name", "Racing")]))
            .await
            .unwrap_err();
        assert!(
            matches!(&err, AdapterError::Protocol(m) if m.contains("no setting with that name")),
            "{err:?}"
        );
        assert_eq!(s.lock().unwrap().sent.len(), before);
    }

    /// #572: a refusal a person reads names what they can pick, not the schema's internal key.
    #[tokio::test]
    async fn a_refused_change_is_in_plain_words_on_the_fake_pad() {
        let (mut a, s) = rig();
        a.connect().await.unwrap();
        a.read_settings(&a.device_id()).await.unwrap();
        a.set_writes_enabled(true);
        let before = s.lock().unwrap().sent.len();
        let err = a
            .write_settings(&a.device_id(), &number(&[("profile-3-paddle-1", 20.0)]))
            .await
            .unwrap_err();
        let AdapterError::Protocol(message) = &err else { panic!("a refusal: {err:?}") };
        assert!(message.starts_with(char::is_uppercase), "{message}");
        assert!(!message.contains("profile-"), "{message}");
        assert!(message.contains("Paddle 1 (P1)"), "{message}");
        assert!(message.contains("Pick another value"), "{message}");

        let err = a
            .write_settings(&a.device_id(), &number(&[("profile-9-paddle-1", 20.0)]))
            .await
            .unwrap_err();
        let AdapterError::Protocol(message) = &err else { panic!("a refusal: {err:?}") };
        assert!(message.starts_with(char::is_uppercase), "{message}");
        assert!(!message.contains("profile-"), "{message}");
        assert!(message.contains("Pick one the page offers"), "{message}");
        assert_eq!(s.lock().unwrap().sent.len(), before, "nothing reaches the pad");
    }

    #[tokio::test]
    async fn a_read_only_key_is_refused_with_a_clear_error() {
        let (mut a, s) = rig();
        a.connect().await.unwrap();
        a.read_settings(&a.device_id()).await.unwrap();
        a.set_writes_enabled(true);
        let before = s.lock().unwrap().sent.len();
        for (key, value) in [
            ("active-profile", PropValue::Choice("2".into())),
            ("button-a", PropValue::Choice("b".into())),
            ("profile-1-vibration-left", PropValue::Number(0.5)),
        ] {
            let err = a
                .write_settings(&a.device_id(), &Props::from([(key.to_string(), value)]))
                .await
                .unwrap_err();
            assert!(matches!(&err, AdapterError::Protocol(m) if m.contains("cannot be changed")), "{key}: {err:?}");
        }
        assert_eq!(s.lock().unwrap().sent.len(), before);
    }

    #[tokio::test]
    async fn a_value_outside_its_range_is_refused() {
        let (mut a, s) = rig();
        a.connect().await.unwrap();
        a.read_settings(&a.device_id()).await.unwrap();
        a.set_writes_enabled(true);
        let before = s.lock().unwrap().sent.len();
        for (props, why) in [
            (number(&[("profile-1-stick-left-start", 101.0)]), "takes 0 to 100"),
            (number(&[("profile-1-stick-left-start", -1.0)]), "takes 0 to 100"),
            (number(&[("profile-1-stick-left-start", 10.5)]), "steps of 1"),
        ] {
            let err = a.write_settings(&a.device_id(), &props).await.unwrap_err();
            assert!(matches!(&err, AdapterError::Protocol(m) if m.contains(why)), "{err:?} (wanted {why})");
        }
        assert_eq!(s.lock().unwrap().sent.len(), before, "no refused change reached the pad");
    }

    #[tokio::test]
    async fn a_value_of_the_wrong_shape_is_refused() {
        let (mut a, _) = rig();
        a.connect().await.unwrap();
        a.read_settings(&a.device_id()).await.unwrap();
        a.set_writes_enabled(true);
        let err = a
            .write_settings(
                &a.device_id(),
                &choice(&[("profile-1-stick-left-start", "20")]),
            )
            .await
            .unwrap_err();
        assert!(matches!(&err, AdapterError::Protocol(m) if m.contains("kind of value")), "{err:?}");
    }

    #[tokio::test]
    async fn a_write_to_another_device_is_refused() {
        let (mut a, _) = rig();
        a.connect().await.unwrap();
        let other = DeviceId("eightbitdo-ultimate-2:2dc9".into());
        assert!(matches!(
            a.write_settings(&other, &number(&[("profile-1-stick-left-start", 20.0)])).await,
            Err(AdapterError::UnknownDevice(_))
        ));
        assert!(matches!(a.read_settings(&other).await, Err(AdapterError::UnknownDevice(_))));
        assert!(matches!(a.describe(&other).await, Err(AdapterError::UnknownDevice(_))));
    }

    #[tokio::test]
    async fn the_unchanged_value_write_leaves_every_byte_alone() {
        let (mut a, s) = rig();
        a.connect().await.unwrap();
        let props = a.read_settings(&a.device_id()).await.unwrap();
        let before = s.lock().unwrap().sent.len();
        a.set_writes_enabled(true);
        let change: Props = props
            .iter()
            .filter(|(k, _)| k.starts_with("profile-1-stick") || k.starts_with("profile-1-trigger"))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        a.write_settings(&a.device_id(), &change).await.unwrap();
        let sent = session(&s, before);
        // Two records changed (the stick one and the trigger one), so Reportstate(0), the select,
        // two writes, the select, the commit and Reportstate(1).
        assert_eq!(sent.len(), 7);
        let image = codec::synthetic_image();
        for packet in &sent[2..4] {
            let at = u32::from_le_bytes(packet[14..18].try_into().unwrap()) as usize;
            let len = (u32::from_le_bytes(packet[6..10].try_into().unwrap()) & 0xFFFF) as usize;
            assert_eq!(&packet[codec::DATA_AT..codec::DATA_AT + len], &image[at..at + len]);
        }
    }

    // ---------------------------------------------------------------------------- the paddles

    #[tokio::test]
    async fn a_paddle_write_sends_the_entry_and_the_commit_and_the_pad_holds_it() {
        // The synthetic image has profile 3 as the active profile, so profile 3's paddles are the
        // ones the pad applies.
        let (mut a, s) = rig();
        a.connect().await.unwrap();
        a.read_settings(&a.device_id()).await.unwrap();
        let image_before = s.lock().unwrap().image.clone();
        let before = s.lock().unwrap().sent.len();
        a.set_writes_enabled(true);
        a.write_settings(&a.device_id(), &choice(&[("profile-3-paddle-1", "a")])).await.unwrap();
        let sent = session(&s, before);
        assert_eq!(
            sent.len(),
            6,
            "Reportstate(0), the select, the entry, the select, the commit, Reportstate(1)"
        );

        // The write request: request word 1, the entry's offset, four bytes of data.
        let at = codec::map_entry_offset(2, 18).expect("profile 3's first paddle");
        let write = &sent[2];
        assert_eq!(write.len(), codec::REPORT_LEN);
        assert_eq!(u16::from_le_bytes([write[2], write[3]]), 1, "request word 1 is a write");
        assert_eq!(u32::from_le_bytes(write[14..18].try_into().unwrap()) as usize, at);
        let word = u32::from_le_bytes(write[6..10].try_into().unwrap());
        assert_eq!((word & 0xFFFF) as usize, 4, "four bytes: one target mask");
        assert_eq!(word >> 16, u32::from(codec::crc16(&[0x00, 0x20, 0x00, 0x00])), "the CRC of the entry");
        assert_eq!(&write[codec::DATA_AT..codec::DATA_AT + 4], &[0x00, 0x20, 0x00, 0x00]);

        // The commit: request 6 with the argument 0x0123, the vendor's own packet.
        assert_eq!(sent[4], codec::commit_request());
        assert_eq!(u16::from_le_bytes([sent[4][2], sent[4][3]]), 6);
        assert_eq!(u16::from_le_bytes([sent[4][4], sent[4][5]]), 0x0123);

        // The pad holds it: the re-read shows the new mapping and nothing else moved.
        let props = a.read_settings(&a.device_id()).await.unwrap();
        assert_eq!(props.get("profile-3-paddle-1"), Some(&PropValue::Choice("a".into())));
        assert_eq!(props.get("profile-3-paddle-2"), Some(&PropValue::Choice("none".into())));
        let image_after = s.lock().unwrap().image.clone();
        let moved: Vec<usize> = (0..image_after.len())
            .filter(|i| image_before[*i] != image_after[*i])
            .collect();
        assert!(
            moved.iter().all(|i| (at..at + 4).contains(i)),
            "only the entry moved: {moved:?}"
        );
        assert_eq!(&image_after[at..at + 4], &[0x00, 0x20, 0x00, 0x00], "the mask of A");
    }

    #[tokio::test]
    async fn a_paddle_of_a_profile_the_pad_is_not_on_is_refused() {
        let (mut a, s) = rig();
        a.connect().await.unwrap();
        a.read_settings(&a.device_id()).await.unwrap();
        let before = s.lock().unwrap().sent.len();
        a.set_writes_enabled(true);
        let err = a
            .write_settings(&a.device_id(), &choice(&[("profile-1-paddle-1", "a")]))
            .await
            .unwrap_err();
        assert!(
            matches!(&err, AdapterError::Protocol(m) if m.contains("active profile")),
            "{err:?}"
        );
        assert_eq!(s.lock().unwrap().sent.len(), before, "nothing reached the pad");
    }

    #[tokio::test]
    async fn two_paddles_of_the_active_profile_go_out_as_two_chunks_and_one_commit() {
        let (mut a, s) = rig();
        a.connect().await.unwrap();
        a.read_settings(&a.device_id()).await.unwrap();
        let before = s.lock().unwrap().sent.len();
        a.set_writes_enabled(true);
        a.write_settings(
            &a.device_id(),
            &choice(&[("profile-3-paddle-1", "a"), ("profile-3-paddle-2", "b")]),
        )
        .await
        .unwrap();
        let sent = session(&s, before);
        assert_eq!(
            sent.len(),
            7,
            "Reportstate(0), the select, two entries, the select, the commit, Reportstate(1)"
        );
        let first = u32::from_le_bytes(sent[2][14..18].try_into().unwrap()) as usize;
        let second = u32::from_le_bytes(sent[3][14..18].try_into().unwrap()) as usize;
        assert_eq!(first, codec::map_entry_offset(2, 18).unwrap());
        assert_eq!(second, codec::map_entry_offset(2, 19).unwrap());
        assert_eq!(sent[5], codec::commit_request());
        assert_eq!(sent[6], codec::report_state_request(1));
    }

    #[tokio::test]
    async fn a_paddle_target_this_build_does_not_name_is_refused() {
        let (mut a, s) = rig();
        a.connect().await.unwrap();
        a.read_settings(&a.device_id()).await.unwrap();
        let before = s.lock().unwrap().sent.len();
        a.set_writes_enabled(true);
        let err = a
            .write_settings(&a.device_id(), &choice(&[("profile-3-paddle-1", "other")]))
            .await
            .unwrap_err();
        assert!(matches!(&err, AdapterError::Protocol(m) if m.contains("cannot give a button that action")), "{err:?}");
        assert_eq!(s.lock().unwrap().sent.len(), before);
    }

    // ------------------------------------------------------------------ the write session

    fn hx(s: &str) -> Vec<u8> {
        let s: String = s.split_whitespace().collect();
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect()
    }

    /// Pad out a packet's leading bytes to a 64-byte report.
    fn report(lead: &str) -> Vec<u8> {
        let mut v = hx(lead);
        v.resize(codec::REPORT_LEN, 0);
        v
    }

    async fn ready() -> (EightBitDoUltimate2, Arc<Mutex<Shared>>) {
        let (mut a, s) = rig();
        a.connect().await.unwrap();
        a.read_settings(&a.device_id()).await.unwrap();
        a.set_writes_enabled(true);
        (a, s)
    }

    #[tokio::test]
    async fn the_whole_session_is_byte_exact() {
        // Profile 3 is active in the synthetic image; its first paddle sits at map_entry_offset.
        let (mut a, s) = ready().await;
        let before = s.lock().unwrap().sent.len();
        a.write_settings(&a.device_id(), &choice(&[("profile-3-paddle-1", "a")])).await.unwrap();
        let sent = session(&s, before);
        let at = codec::map_entry_offset(2, 18).unwrap() as u32;
        let data = [0x00u8, 0x20, 0x00, 0x00];
        let mut write = report("81 04 01 00 00 00");
        write[6..10].copy_from_slice(&(4u32 | (u32::from(codec::crc16(&data)) << 16)).to_le_bytes());
        write[10..14].copy_from_slice(&0x638u32.to_le_bytes());
        write[14..18].copy_from_slice(&at.to_le_bytes());
        write[18..22].copy_from_slice(&data);
        let mut select = report("81 04 14 00 03 00");
        select[6..10].copy_from_slice(&0xFFFF_0000u32.to_le_bytes());
        let expected = vec![
            report("81 04 07 00 00 00"),
            select.clone(),
            write,
            select,
            report("81 04 06 00 23 01"),
            report("81 04 07 00 01 00"),
        ];
        assert_eq!(sent, expected);
        // No packet uses the length-byte form.
        assert!(sent.iter().all(|p| p[1] == 0x04));
    }

    #[tokio::test]
    async fn a_wrong_reply_to_the_write_stops_before_the_commit_but_closes_the_bracket() {
        let (mut a, s) = ready().await;
        s.lock().unwrap().write_ack = Ack::WrongWord;
        let before = s.lock().unwrap().sent.len();
        let err = a
            .write_settings(&a.device_id(), &choice(&[("profile-3-paddle-1", "a")]))
            .await
            .unwrap_err();
        assert!(
            matches!(&err, AdapterError::Io(m) if m.to_string().contains("unexpected answer") && m.to_string().contains("Press Read again")),
            "{err:?}"
        );
        let sent = session(&s, before);
        assert_eq!(sent.len(), 4, "Reportstate(0), the select, the write, Reportstate(1): no commit");
        assert_eq!(sent[0], codec::report_state_request(0));
        assert_eq!(sent[1], codec::platform_select_request(codec::MODE_XINPUT));
        assert_eq!(sent[3], codec::report_state_request(1));
        assert!(sent.iter().all(|p| *p != codec::commit_request()));
    }

    #[tokio::test]
    async fn no_reply_to_the_write_stops_before_the_commit_but_closes_the_bracket() {
        let (mut a, s) = ready().await;
        s.lock().unwrap().write_ack = Ack::Silent;
        let before = s.lock().unwrap().sent.len();
        let err = a
            .write_settings(&a.device_id(), &choice(&[("profile-3-paddle-1", "a")]))
            .await
            .unwrap_err();
        assert!(matches!(&err, AdapterError::Io(m) if m.to_string().contains("did not answer the change")), "{err:?}");
        let sent = session(&s, before);
        assert_eq!(sent.len(), 4);
        assert_eq!(sent[3], codec::report_state_request(1));
        assert!(sent.iter().all(|p| *p != codec::commit_request()));
    }

    #[tokio::test]
    async fn a_bad_commit_reply_is_an_error_and_the_bracket_still_closes() {
        for ack in [Ack::WrongWord, Ack::Silent] {
            let (mut a, s) = ready().await;
            s.lock().unwrap().commit_ack = ack;
            let before = s.lock().unwrap().sent.len();
            let err = a
                .write_settings(&a.device_id(), &choice(&[("profile-3-paddle-1", "a")]))
                .await
                .unwrap_err();
            assert!(
                matches!(&err, AdapterError::Io(m) if m.to_string().contains("partly on the controller") && m.to_string().contains("Press Read again")),
                "{err:?}"
            );
            let sent = session(&s, before);
            assert_eq!(sent.len(), 6, "the commit went out, then Reportstate(1)");
            assert_eq!(sent[4], codec::commit_request());
            assert_eq!(sent[5], codec::report_state_request(1));
        }
    }

    #[tokio::test]
    async fn a_stale_reply_queued_before_the_write_is_dropped_not_mistaken_for_its_answer() {
        let (mut a, s) = ready().await;
        // A late answer to Reportstate(0): request word 7.
        s.lock().unwrap().after_report_state = Some(codec::ack_frame(7));
        a.write_settings(&a.device_id(), &choice(&[("profile-3-paddle-1", "a")])).await.unwrap();
    }

    // ---------------------------------------------------------------------------- the fake device

    #[test]
    fn the_fake_pad_answers_the_read_requests_from_its_image() {
        // The fake and the codec agree on the request layout: a request carries the offset it
        // asks for and the length of the chunk.
        let request = codec::read_request(0x2D).unwrap();
        assert_eq!(u32::from_le_bytes(request[14..18].try_into().unwrap()), 0x2D);
        let len = (u32::from_le_bytes(request[6..10].try_into().unwrap()) & 0xFFFF) as usize;
        assert_eq!(len, codec::CHUNK);
        let image = codec::synthetic_image();
        let reply = codec::reply_frame(len, true, 0x2D, &image[0x2D..0x2D + len]);
        assert_eq!(codec::parse_read_reply(&reply, len, 0x2D).unwrap(), &image[0x2D..0x2D + len]);
    }

    #[tokio::test]
    async fn the_read_only_paddle_probe_never_sends_anything() {
        // The probe opens collections and reads them; it never writes a report.
        let (mut a, s) = rig();
        s.lock().unwrap().collections = vec!["pid=310b if=2 up=ff7a u=0001".into()];
        let probe = a.paddle_probe(0.0).await.unwrap();
        assert_eq!(probe.opened, vec!["pid=310b if=2 up=ff7a u=0001".to_string()]);
        assert!(s.lock().unwrap().sent.is_empty(), "the probe sent nothing");
    }

    // ------------------------------------------------------ the HID context (issue #7)

    use crate::attack_shark_x6::hid_cache::{HidCache, Scan};
    use std::cell::Cell;

    thread_local! {
        static SCANS: Cell<u32> = const { Cell::new(0) };
        static STALE_OPENS: Cell<u32> = const { Cell::new(0) };
        static PLUGGED: Cell<bool> = const { Cell::new(true) };
        static ON_BLUETOOTH: Cell<bool> = const { Cell::new(false) };
        static NO_VENDOR_PAGE: Cell<bool> = const { Cell::new(false) };
    }

    struct CountingApi {
        plugged: bool,
    }

    impl Scan for CountingApi {
        fn first() -> Result<Self, String> {
            SCANS.with(|s| s.set(s.get() + 1));
            Ok(CountingApi { plugged: PLUGGED.with(Cell::get) })
        }

        fn rescan(&mut self) -> Result<(), String> {
            SCANS.with(|s| s.set(s.get() + 1));
            self.plugged = PLUGGED.with(Cell::get);
            Ok(())
        }
    }

    fn stale_open() -> bool {
        STALE_OPENS.with(|s| s.replace(s.get().saturating_sub(1)) > 0)
    }

    struct NullVendor;

    impl InputTransport for NullVendor {
        fn read_input(&mut self, _buf: &mut [u8], _timeout_ms: i32) -> Result<usize, String> {
            Ok(0)
        }
    }

    impl VendorTransport for NullVendor {
        fn send_report(&mut self, _data: &[u8]) -> Result<(), String> {
            Ok(())
        }
    }

    impl HidSource for CountingApi {
        fn find_path(&self, product_id: u16, page: u16, _usage: u16) -> Option<std::ffi::CString> {
            let hidden = page == VENDOR_USAGE_PAGE_XINPUT && NO_VENDOR_PAGE.with(Cell::get);
            (self.plugged && product_id == PRODUCT_ID_DINPUT && !hidden)
                .then(|| std::ffi::CString::new("fake/8bitdo").unwrap())
        }

        fn has_product(&self, product_id: u16) -> bool {
            self.plugged && product_id == PRODUCT_ID_DINPUT
        }

        fn has_bluetooth_product(&self, product_id: u16) -> bool {
            self.has_product(product_id) && ON_BLUETOOTH.with(Cell::get)
        }

        fn open_vendor_at(&self, _p: &std::ffi::CStr) -> Result<Box<dyn VendorTransport>, String> {
            if stale_open() {
                return Err("the path is gone".into());
            }
            Ok(Box::new(NullVendor))
        }

        fn open_gamepad_at(&self, _p: &std::ffi::CStr) -> Result<Box<dyn InputTransport>, String> {
            if stale_open() {
                return Err("the path is gone".into());
            }
            Ok(Box::new(NullVendor))
        }

        fn open_all(&self) -> OpenedCollections {
            if !self.plugged || stale_open() {
                return Vec::new();
            }
            vec![("fake".to_string(), Box::new(NullVendor) as Box<dyn InputTransport>)]
        }
    }

    fn opener() -> HidOpener<CountingApi> {
        SCANS.with(|s| s.set(0));
        STALE_OPENS.with(|s| s.set(0));
        PLUGGED.with(|s| s.set(true));
        ON_BLUETOOTH.with(|s| s.set(false));
        HidOpener { cache: HidCache::with_ttl(Duration::from_secs(3600)) }
    }

    fn scans() -> u32 {
        SCANS.with(Cell::get)
    }

    #[test]
    fn a_6012_pad_on_a_hid_over_gatt_path_is_the_bluetooth_personality_566() {
        let o = opener();
        assert_eq!(o.personalities(), vec![Personality::DInput], "6012 on a cable is DInput");
        let o = opener();
        ON_BLUETOOTH.with(|s| s.set(true));
        assert_eq!(o.personalities(), vec![Personality::Bluetooth]);
        assert!(o.open_vendor(Personality::Bluetooth).unwrap().is_none(), "no vendor channel over Bluetooth");
        assert!(o.open_gamepad(Personality::Bluetooth).unwrap().is_some(), "the gamepad collection opens");
    }

    #[test]
    fn dinput_has_settings_only_where_a_vendor_collection_is_listed_572() {
        let o = opener();
        NO_VENDOR_PAGE.with(|s| s.set(false));
        assert!(o.has_vendor(Personality::DInput), "a cable that lists the vendor page");
        assert!(!o.has_vendor(Personality::Bluetooth));
        NO_VENDOR_PAGE.with(|s| s.set(true));
        let o = opener();
        assert!(!o.has_vendor(Personality::DInput), "the receiver in DInput mode lists none");
        NO_VENDOR_PAGE.with(|s| s.set(false));
    }

    #[test]
    fn a_stale_vendor_path_is_rescanned_once_and_opens_on_the_retry() {
        let o = opener();
        assert!(!o.personalities().is_empty());
        STALE_OPENS.with(|s| s.set(1));
        assert!(o.open_vendor(Personality::DInput).unwrap().is_some());
        assert_eq!(scans(), 2, "the first scan and one forced rescan");
    }

    #[test]
    fn a_stale_gamepad_path_is_rescanned_once_and_opens_on_the_retry() {
        let o = opener();
        assert!(!o.personalities().is_empty());
        STALE_OPENS.with(|s| s.set(1));
        assert!(o.open_gamepad(Personality::DInput).unwrap().is_some());
        assert_eq!(scans(), 2);
    }

    #[test]
    fn the_collections_are_opened_again_after_one_rescan_when_none_opened() {
        let o = opener();
        assert!(!o.personalities().is_empty());
        STALE_OPENS.with(|s| s.set(1));
        assert_eq!(o.open_collections().unwrap().len(), 1);
        assert_eq!(scans(), 2);
    }

    #[test]
    fn a_missing_pad_is_rescanned_at_most_once_per_ttl() {
        let o = opener();
        PLUGGED.with(|s| s.set(false));
        for _ in 0..5 {
            assert!(o.personalities().is_empty());
            assert!(o.open_vendor(Personality::DInput).unwrap().is_none());
            assert!(o.open_gamepad(Personality::DInput).unwrap().is_none());
        }
        assert_eq!(scans(), 2, "the first scan and one forced rescan, not one per call");
    }

    #[test]
    fn a_pad_plugged_in_after_the_last_scan_is_found_inside_the_ttl() {
        let o = opener();
        PLUGGED.with(|s| s.set(false));
        assert!(o.personalities().is_empty());
        PLUGGED.with(|s| s.set(true));
        assert!(!o.personalities().is_empty());
        assert_eq!(scans(), 2);
    }
}
