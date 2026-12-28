//! On-disk config schemas. Every file carries `schema_version`. Writes go to a temp file
//! in the same directory and are renamed over the target. Before a migration and on every
//! daemon start, a snapshot goes to `backups\` (the last 10 of these and the last 10 others are kept, G10).
//!
//! User files live in `%APPDATA%\canvas-rgb\`. `fans.toml` lives in
//! `%ProgramData%\canvas-rgb\` and is written only by the service, on the daemon's
//! request over the pipe.

use crate::api::Power;
use crate::color::{Rgb8, WhiteBalance};
use crate::device::DeviceId;
use crate::fans::{FanProfile, DEFAULT_FLOOR_PERCENT};
use crate::layout::Layout;
use crate::props::{Preset, Props};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;

pub const CONFIG_FILE: &str = "config.toml";
pub const LAYOUTS_FILE: &str = "layouts.json";
pub const ZONES_FILE: &str = "zones.json";
pub const EFFECTS_FILE: &str = "effects.json";
pub const FANS_FILE: &str = "fans.toml";
pub const BACKUPS_DIR: &str = "backups";
pub const BACKUPS_KEPT: usize = 10;

pub const CONFIG_SCHEMA: u32 = 1;
pub const LAYOUTS_SCHEMA: u32 = 1;
pub const ZONES_SCHEMA: u32 = 1;
pub const EFFECTS_SCHEMA: u32 = 1;
pub const FANS_SCHEMA: u32 = 1;
pub const EXPORT_SCHEMA: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum OnQuit {
    /// G3 default.
    #[default]
    Black,
    LeaveLastFrame,
}

/// Settings the editor's Settings page edits (`GET/PATCH /api/v1/settings`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Settings {
    /// 10..=60
    pub fps: u32,
    /// G2: off by default.
    pub black_on_lock: bool,
    /// G3.
    pub on_quit: OnQuit,
    /// G5: the service holds this until the daemon connects. `None` = black.
    pub boot_color: Option<Rgb8>,
    pub brightness: u8,
    pub power: Power,
    /// #50: the global warmth stage, a colour temperature in kelvin
    /// ([`crate::consts::WARMTH_MIN`]..=[`crate::consts::WARMTH_OFF`]). At
    /// [`crate::consts::WARMTH_OFF`] it changes nothing; below, every effect is shifted
    /// warmer ([`crate::color::warmth_gains`]). Configs saved before it load as off.
    #[serde(default = "warmth_off")]
    pub warmth: u16,
    /// Goes up by one with every saved change. A write names the `rev` it was made from as
    /// `expected_rev`, and a stale one is refused. The daemon sets it, so a `rev` in a written body
    /// is ignored; a document saved before revisions existed loads as `0` (see `crate::rev`).
    #[serde(default)]
    #[ts(as = "Option<u32>", optional)]
    pub rev: u64,
    /// Fields a later version wrote. Kept as they are (#913).
    #[serde(flatten)]
    #[ts(skip)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

fn warmth_off() -> u16 {
    crate::consts::WARMTH_OFF
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            fps: 30,
            black_on_lock: false,
            on_quit: OnQuit::Black,
            boot_color: None,
            brightness: 100,
            power: Power::Running,
            warmth: crate::consts::WARMTH_OFF,
            rev: 0,
            extra: Default::default(),
        }
    }
}

/// `config.toml`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConfigFile {
    pub schema_version: u32,
    /// Issue #952: not a setting. The app always uses the fixed ports, as every client does, so a
    /// value in the file is never read. The key is still written, because an older version
    /// refuses a file or a backup without it.
    #[serde(skip_deserializing, default = "fixed_api_port")]
    pub api_port: u16,
    /// As `api_port`.
    #[serde(skip_deserializing, default = "fixed_openrgb_port")]
    pub openrgb_port: u16,
    /// G7: false until first run has auto-placed devices and activated the first-run effect.
    pub first_run_done: bool,
    /// G7: the "size your ARGB headers" panel was dismissed.
    pub zone_panel_dismissed: bool,
    /// The owner finished the first-run onboarding. Configs saved before it existed load as
    /// false, so an existing install is walked through it once.
    #[serde(default)]
    pub onboarding_complete: bool,
    /// Issue #580: the keys of hardware notes the owner hid. A key goes when its condition is
    /// seen healthy again. Configs saved before it existed load as empty.
    #[serde(default)]
    pub dismissed_faults: Vec<String>,
    pub settings: Settings,
    /// Issue #166: the audio source the audio-reactive effects read. Outside `Settings` on
    /// purpose: `PUT /settings` replaces the whole `Settings` from the editor's snapshot, and
    /// must never undo a pick. Configs saved before it load as `FollowDefault`.
    #[serde(default)]
    pub audio_source: crate::audio::AudioSource,
    /// #50: each device's white balance, by device fingerprint. Outside `Settings` for the
    /// same reason as `audio_source`; `PUT /api/v1/devices/{id}/white-balance` is its only
    /// writer. A device with no entry is neutral. Configs saved before it load empty.
    #[serde(default)]
    pub white_balance: BTreeMap<DeviceId, WhiteBalance>,
    /// Fields a later version wrote. Kept as they are (#913).
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl ConfigFile {
    /// `api_port` and `openrgb_port` are skipped while deserializing (`skip_deserializing`
    /// above), so with `extra` flattening they land in `extra` instead of the named fields, and
    /// a save would write each port twice. Drop them from `extra` after a load; the named
    /// fields still write the fixed ports, as before (#913).
    pub fn drop_port_keys_from_extra(&mut self) {
        self.extra.remove("api_port");
        self.extra.remove("openrgb_port");
    }
}

fn fixed_api_port() -> u16 {
    crate::consts::API_PORT
}

fn fixed_openrgb_port() -> u16 {
    crate::consts::OPENRGB_PORT
}

impl Default for ConfigFile {
    fn default() -> Self {
        Self {
            schema_version: CONFIG_SCHEMA,
            api_port: fixed_api_port(),
            openrgb_port: fixed_openrgb_port(),
            first_run_done: false,
            zone_panel_dismissed: false,
            onboarding_complete: false,
            dismissed_faults: Vec::new(),
            settings: Settings::default(),
            audio_source: crate::audio::AudioSource::FollowDefault,
            white_balance: BTreeMap::new(),
            extra: Default::default(),
        }
    }
}

/// `layouts.json`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LayoutsFile {
    pub schema_version: u32,
    pub active: String,
    pub layouts: Vec<Layout>,
}

/// `zones.json`: LED counts by device fingerprint, then zone index. Re-applied on every
/// OpenRGB connect, because OpenRGB does not persist SDK resizes.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ZonesFile {
    pub schema_version: u32,
    pub sizes: BTreeMap<String, BTreeMap<u32, u32>>,
    /// Fields a later version wrote. Kept as they are (#913).
    #[serde(flatten)]
    #[ts(skip)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// `effects.json`
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EffectsFile {
    pub schema_version: u32,
    /// Last props used per effect id.
    pub saved: BTreeMap<String, Props>,
    pub presets: BTreeMap<String, Vec<Preset>>,
    pub favorites: Vec<String>,
    /// Fields a later version wrote. Kept as they are (#913).
    #[serde(flatten)]
    #[ts(skip)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// `fans.toml` (in `%ProgramData%\canvas-rgb\`)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FansFile {
    pub schema_version: u32,
    pub floor_percent: u8,
    pub active_profile: String,
    pub profiles: Vec<FanProfile>,
    /// G5 boot color, mirrored here so the service has it with nobody logged in.
    pub boot_color: Option<Rgb8>,
    /// Issue #130: the user's "don't exceed" temperatures. Old files without it read as
    /// all automatic.
    #[serde(default)]
    pub hot_limits: crate::fans::HotLimits,
    /// Goes up by one with every saved hot-limit change, so a save made from an older one is
    /// refused (`?expected_rev=`, #473). Old files without it read as `0`.
    #[serde(default)]
    #[ts(as = "Option<u32>", optional)]
    pub hot_limits_rev: u64,
}

impl Default for FansFile {
    fn default() -> Self {
        Self {
            schema_version: FANS_SCHEMA,
            floor_percent: DEFAULT_FLOOR_PERCENT,
            active_profile: "Default".into(),
            profiles: vec![
                FanProfile { rev: 0, name: "Default".into(), headers: BTreeMap::new() },
                FanProfile { rev: 0, name: "Quiet".into(), headers: BTreeMap::new() },
            ],
            boot_color: None,
            hot_limits: crate::fans::HotLimits::default(),
            hot_limits_rev: 0,
        }
    }
}

/// `canvas-rgb config export/import` and the editor's Export/Import (G10).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ExportBundle {
    pub schema_version: u32,
    pub exported_at: String,
    pub app_version: String,
    pub settings: Settings,
    pub layouts: LayoutsFile,
    pub zones: ZonesFile,
    pub effects: EffectsFile,
    pub fans: FansFile,
    /// The numeric displays' configs (`displays.json`). Absent in bundles from before displays;
    /// import replaces the saved display configs with these, like the other files.
    #[serde(default)]
    pub displays: Vec<crate::display::DisplayConfig>,
    /// The saved effect stacks (`stacks.json`). Absent in bundles from before stacks; import
    /// replaces the saved stacks with these, like the other files. A bundle never carries the
    /// HTML files a stack's layers may name, so an imported stack whose layers are HTML shows
    /// them `Missing` until those files are imported too.
    #[serde(default)]
    pub stacks: Vec<crate::stack::Stack>,
    /// `lights.json` (0.14.0). Absent in older bundles: import then migrates their layouts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub lights: Option<crate::scene::LightsFile>,
    /// `scenes.json` (0.14.0). Absent in older bundles, as `lights`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub scenes: Option<crate::scene::ScenesFile>,
    /// The saved patterns (`patterns.json`, 0.16.0). Absent in older bundles.
    #[serde(default)]
    pub patterns: Vec<crate::pattern::Pattern>,
}
