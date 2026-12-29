//! Peripherals: devices canvas-rgb configures rather than lights, such as a mouse or a game
//! controller. Their settings reuse the effect property model (`crate::props`), so the editor
//! renders a peripheral's DPI, polling rate or dead zones with the same controls it uses for an
//! effect's properties. The adapter trait is `PeripheralAdapter` in `traits`.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::device::DeviceId;
use crate::props::{PropValue, PropertyDef, Props};

/// What a peripheral is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum PeripheralKind {
    /// A mouse.
    Mouse,
    /// A game controller.
    GameController,
    /// A keyboard that holds settings but has no LEDs of its own.
    Keyboard,
}

/// One group of a peripheral's settings: a panel in the editor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PeripheralSection {
    /// Stable id, e.g. `"dpi"`, `"lighting"`.
    pub id: String,
    /// The title the editor shows.
    pub title: String,
    /// The properties of this section, in the order the editor shows them.
    pub properties: Vec<PropertyDef>,
}

/// What a peripheral has: its sections, its properties, and what cannot be written yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PeripheralSchema {
    /// The peripheral this schema describes.
    pub device: DeviceId,
    /// What kind of peripheral it is.
    pub kind: PeripheralKind,
    /// The sections, in the order the editor shows them.
    pub sections: Vec<PeripheralSection>,
    /// The property keys the adapter cannot write yet.
    pub read_only: Vec<String>,
    /// The ids of the settings the device holds that this adapter does not report as values: the
    /// fields the device has that this build cannot name, and the settings the device's firmware
    /// does not carry at all.
    pub unreported: Vec<String>,
}

impl PeripheralSchema {
    /// Every property of every section, in order.
    pub fn properties(&self) -> impl Iterator<Item = &PropertyDef> {
        self.sections.iter().flat_map(|s| s.properties.iter())
    }

    /// The property with this key, when the device has one.
    pub fn property(&self, key: &str) -> Option<&PropertyDef> {
        self.properties().find(|p| p.key == key)
    }

    /// True when the adapter may write this property.
    pub fn is_writable(&self, key: &str) -> bool {
        !self.read_only.iter().any(|k| k == key)
    }

    /// The default value of this property, from its kind.
    pub fn default_value(&self, key: &str) -> Option<PropValue> {
        self.property(key).map(|p| p.kind.default_value())
    }
}

/// Something the peripheral reported about itself outside a settings read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum PeripheralEvent {
    /// The battery: a level when the device reports one that can be trusted, and whether it is
    /// charging.
    Battery {
        /// The battery level in percent, when the device reports one this adapter can trust.
        level: Option<u8>,
        /// The device is charging.
        charging: bool,
    },
    /// The device changed something by itself. The message names it, e.g. `"active-dpi-stage=4"`.
    Notice {
        /// What changed.
        message: String,
    },
}

/// How a peripheral is connected (or the connection kept values were read over) (#1155).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionKind {
    /// 2.4G receiver or USB cable (when both report the same id).
    ReceiverOrCable,
    /// 2.4G receiver.
    Receiver,
    /// Bluetooth LE.
    Bluetooth,
    /// USB cable.
    Cable,
    /// DirectInput (DInput) mode.
    #[serde(rename = "dinput")]
    DInput,
}

impl ConnectionKind {
    /// Plain name for this connection, for the command line and logs.
    pub const fn label(self) -> &'static str {
        match self {
            ConnectionKind::ReceiverOrCable => "2.4G receiver or cable",
            ConnectionKind::Receiver => "2.4G receiver",
            ConnectionKind::Bluetooth => "Bluetooth",
            ConnectionKind::Cable => "USB cable",
            ConnectionKind::DInput => "DirectInput mode",
        }
    }
}

/// How accurately a connection reports the battery (#1155).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum BatteryKind {
    /// Percent battery reading.
    Exact,
    /// Coarse levels only (no percent).
    Coarse,
    /// No battery reading.
    None,
}

const fn default_true() -> bool {
    true
}

/// What one connection for a peripheral can do (#1155).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ConnectionAbility {
    /// Which connection this row describes.
    pub kind: ConnectionKind,
    /// False when canvas-rgb does not recognize this connection yet ("Not supported yet").
    #[serde(default = "default_true")]
    pub supported: bool,
    /// True when canvas-rgb reads buttons and sticks over this connection.
    pub buttons_sticks: bool,
    /// How accurately the battery is reported over this connection.
    pub battery: BatteryKind,
    /// True when settings can be read over this connection.
    pub read_settings: bool,
    /// True when settings can be changed over this connection.
    pub change_settings: bool,
    /// True when RGB rings can be driven over this connection.
    pub rings: bool,
    /// False when nobody has tried this connection on real hardware yet ("Not tried").
    pub tried: bool,
}

/// The peripheral as the hub sees it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PeripheralInfo {
    /// Stable device fingerprint.
    pub id: DeviceId,
    /// The product name.
    pub name: String,
    /// The manufacturer.
    pub vendor: String,
    /// What kind of peripheral it is.
    pub kind: PeripheralKind,
    /// Adapter name, e.g. `"attack-shark-x6"`.
    pub adapter: String,
    /// The serial number, empty when the device reports none.
    pub serial: String,
    /// Where it is, e.g. `"hid:1d57:fa60:usage0b"`.
    pub location: String,
    /// True when the adapter has it open.
    pub connected: bool,
    /// The battery in percent, when an open device's own input reports carry it (#566). Read
    /// passively from a device that is already open: nothing is sent to get it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub battery: Option<u8>,
    /// True while the device charges, false while it does not. Present whenever a battery
    /// report is known, even when the level is not (`battery` absent): the page shows
    /// "Charging" with no number then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub charging: Option<bool>,
    /// Bumped by the hub whenever the kept settings of this device change, a DPI button
    /// press included (#937): an open page reloads the device's detail when it moves, so
    /// the kept values it serves follow the device by themselves. Older clients ignore it.
    #[serde(default)]
    pub settings_rev: u32,
    /// Which connection is in use right now, when connected (#1155).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub connection: Option<ConnectionKind>,
    /// What each connection for this device can do (#1155).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<ConnectionAbility>>")]
    pub connections: Vec<ConnectionAbility>,
}

/// `GET /peripherals`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PeripheralsResponse {
    pub peripherals: Vec<PeripheralInfo>,
}

/// `GET /peripherals/{id}`: what the device is, what it has, and what it holds now.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PeripheralDetail {
    pub info: PeripheralInfo,
    pub schema: PeripheralSchema,
    /// The values read from the device, keyed by property key. A key the device did not report
    /// this time is absent; all are absent while reads are off.
    pub values: Props,
    /// What the daemon may do with this device.
    pub access: PeripheralAccess,
    /// Why the values are missing, when they are: reads are off, the device did not answer, the
    /// vendor app holds it. `None` after a good read.
    pub problem: Option<String>,
    /// A note about the last change the controller did not keep (#1205). It stands beside any
    /// `problem` and lasts until the app restarts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub change_note: Option<String>,
    /// Issue #127: when `values` were last read from the device, in Unix milliseconds. The daemon
    /// answers from kept values (they survive restarts), so the editor shows how old they are.
    /// `None` when nothing has been read yet, and from daemons before this field existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub read_at_ms: Option<u64>,
    /// Issue #1155: which connection `values` were last read over. `None` when nothing has been
    /// read yet, or from older files / daemons that did not record it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub read_from: Option<ConnectionKind>,
}

/// Where a long device read is. The read of a peripheral can take seconds (a mouse on its 2.4 GHz
/// receiver may be asleep and the adapter waits for it to wake), so the editor asks for this while
/// `GET /peripherals/{id}` is still open and says what the daemon is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum ReadStage {
    /// No read is running.
    #[default]
    Idle,
    /// The daemon is opening the device.
    Opening,
    /// The device is asleep and the adapter is waiting for it to wake.
    Waking,
    /// The settings are being read, one report at a time: see `done` and `total`.
    Reading,
}

/// `GET /peripherals/{id}/read`: the stage of the read that is running now.
///
/// Answers at once, also while a read of the same device is still open: it never waits on the
/// device. Nothing is opened or sent to the device by asking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReadProgress {
    /// The stage of the read.
    pub stage: ReadStage,
    /// The reports read so far while `stage` is `reading`; 0 in the other stages.
    #[serde(default)]
    pub done: u32,
    /// The reports the read will make; 0 when the adapter does not know a count.
    #[serde(default)]
    pub total: u32,
}

impl ReadProgress {
    /// No read is running.
    pub const IDLE: Self = Self { stage: ReadStage::Idle, done: 0, total: 0 };

    /// A stage with no count.
    pub const fn at(stage: ReadStage) -> Self {
        Self { stage, done: 0, total: 0 }
    }

    /// The settings are being read: `done` of `total` reports are in.
    pub const fn reading(done: u32, total: u32) -> Self {
        Self { stage: ReadStage::Reading, done, total }
    }
}

/// What the daemon may do with one peripheral. Both are off until the owner turns them on, so
/// the daemon never opens or writes a device it was not told to (the vendor app may own it).
/// Saved per device id in `%APPDATA%\canvas-rgb\peripherals.json`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PeripheralAccess {
    /// Open the device and read its settings. A read may send the device a request that changes
    /// no setting.
    pub reads: bool,
    /// Send config writes. Needs `reads`: a write patches what the device last reported.
    pub writes: bool,
    /// Fields a later version wrote. Kept as they are (#913).
    #[serde(flatten)]
    #[ts(skip)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// Body of `POST /api/v1/peripherals/{id}/profile` (#1172).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CreateProfileRequest {
    /// Check every precondition on a fresh read without saving a copy or writing to the device.
    #[serde(default)]
    pub dry_run: bool,
}

/// Answer of `POST /api/v1/peripherals/{id}/profile` (#1172).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CreateProfileResponse {
    /// True when the profile was written and read back byte for byte; false for a dry run.
    pub created: bool,
    /// The mode the controller reported and the new profile keeps (for example, `"DInput"`).
    pub mode: String,
    /// The file name of the backup copy kept in `peripheral-backups/`, when one was saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub backup: Option<String>,
    /// What happened, in plain words for the person.
    pub message: String,
}
