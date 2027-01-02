//! Loopback HTTP API on 127.0.0.1:9430 under `/api/v1`.
//!
//! Auth (G9): every request needs `Authorization: Bearer <token>` except `GET /api/v1/status`.
//! A request with an `Origin` header not in `consts::API_ALLOWED_ORIGINS` gets 403 `forbidden_origin`; a `Host` that is not
//! `127.0.0.1:9430` or `localhost:9430` gets 403 `bad_host`.

use crate::device::DeviceInfo;
use crate::fans::{FanMode, FanProfile, FansStatus};
use crate::props::{InputNeeds, Preset, Props, PropertySchema};
use crate::scene::{
    Arrangement, ChainPartKind, GroupMode, Light, LightId, Plays, Scene, GROUP_BRIGHTNESS_MAX,
};
use crate::traits::GroupState;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub mod routes {
    pub const PREFIX: &str = "/api/v1";
    pub const STATUS: &str = "/api/v1/status";
    /// The build and the PC it runs on, for Help & About (#574). Static while the daemon runs.
    pub const ABOUT: &str = "/api/v1/about";
    /// The shareable report Help & About shows, copies and pre-fills (#574, #575). The daemon builds
    /// and scrubs it, because only the daemon can read the user, machine and profile names to remove.
    pub const ABOUT_REPORT: &str = "/api/v1/about/report";
    /// Enter or leave safe start (#577): `PUT` with [`SafeStartPut`]. The daemon answers first, then
    /// the service restarts it in the asked mode.
    pub const SAFE_START: &str = "/api/v1/safe-start";
    pub const OUTPUT: &str = "/api/v1/output";
    pub const DEVICES: &str = "/api/v1/devices";
    /// `GET` [`super::super::device::UnknownDevicesResponse`]: unsupported HID devices Windows
    /// already lists, with serials, paths and container ids excluded (#1162).
    pub const DEVICES_UNKNOWN: &str = "/api/v1/devices/unknown";
    /// `GET` [`crate::hardware::HardwareReport`]: what canvas-rgb found on this PC and what it
    /// can control (#1186). Opens no device, starts no scan, and writes nothing.
    pub const HARDWARE: &str = "/api/v1/hardware";
    /// `GET` [`super::super::device::DriversResponse`]: untested drivers whose HID device is
    /// present (#1168). Empty when no shipped driver matches.
    pub const DRIVERS: &str = "/api/v1/drivers";
    /// `PUT` with [`super::super::device::SetDriverRequest`]: switch an untested driver on or off
    /// for the device's current firmware release (#1168).
    pub const DRIVER: &str = "/api/v1/drivers/{id}";
    /// `PATCH` with [`super::PatchZone`].
    pub const DEVICE_ZONE: &str = "/api/v1/devices/{id}/zones/{zone}";
    /// `POST` with [`super::IdentifyRequest`].
    pub const DEVICE_IDENTIFY: &str = "/api/v1/devices/{id}/identify";
    /// #50: `GET` every device's white balance ([`super::WhiteBalances`]).
    pub const WHITE_BALANCE: &str = "/api/v1/white-balance";
    /// #50: `PUT` with a [`crate::color::WhiteBalance`] sets one device's gains (each 0..=1,
    /// 422 otherwise) and answers [`super::WhiteBalances`]; `DELETE` sets it back to neutral.
    /// The device need not be connected: the gains are kept by fingerprint.
    pub const DEVICE_WHITE_BALANCE: &str = "/api/v1/devices/{id}/white-balance";
    pub const EFFECTS: &str = "/api/v1/effects";
    pub const EFFECT: &str = "/api/v1/effects/{id}";
    pub const EFFECT_ACTIVATE: &str = "/api/v1/effects/{id}/activate";
    /// `GET`: a short looping preview of the effect at its default props, rendered headless by
    /// the daemon (no devices touched). Binary: `u16 LE width, u16 LE height, u16 LE frames`, then
    /// frames x width x height x 3 RGB bytes. 64x40, 24 frames at 12 fps. Cached per effect id
    /// until the effect set changes.
    pub const EFFECT_THUMBNAIL: &str = "/api/v1/effects/{id}/thumbnail";
    /// `PUT` with `{ "favorite": bool }`.
    pub const EFFECT_FAVORITE: &str = "/api/v1/effects/{id}/favorite";
    /// `POST` with [`super::ImportEffect`], answers [`super::ImportEffectResponse`]. The daemon
    /// parses the file before it writes it; a file that does not parse is refused with the
    /// parser's message and nothing is written. `DELETE` on [`EFFECT`] removes a user effect's
    /// file (built-ins refuse) and answers [`super::DeleteEffectResponse`]. Its starting values and
    /// its favourite go with it, and so do its presets unless the query says
    /// `?keep_presets=true` ([`super::DeleteEffectQuery`]). A scene that plays it refuses the
    /// delete with 409 naming the scenes until `?force=true` says to delete it anyway.
    pub const EFFECTS_IMPORT: &str = "/api/v1/effects/import";
    /// `POST` with [`super::EffectInspectRequest`], answers [`super::EffectInspectResponse`].
    /// Checks an HTML effect without writing anything to disk: static scan findings with line
    /// numbers, safe opt-in fixes, a 5-frame smoke check, and whether the name clashes (#1182).
    pub const EFFECTS_INSPECT: &str = "/api/v1/effects/inspect";
    /// `POST` with [`super::PresetCreate`]: saves a user preset for the effect. Answers
    /// [`super::PresetsResponse`]. 409 when the name equals, ignoring ASCII case, a built-in or
    /// user preset of that effect; 404 for an unknown effect; 422 for an empty name, one over 40
    /// characters, one with a control, bidirectional or other invisible format character, or
    /// props over the caps (64 keys, 8 KiB). Keys the effect does not have are dropped and numbers
    /// are clamped to the schema's range.
    pub const EFFECT_PRESETS: &str = "/api/v1/effects/{id}/presets";
    /// `PUT` with [`super::PresetReplace`] overwrites and/or renames one user preset; `DELETE`
    /// removes it. Both answer [`super::PresetsResponse`]. 404 for a missing preset or effect;
    /// 409 when `expected` is not what is stored (changed in another window) or `rename_to`
    /// clashes; 422 for a bad name or props over the caps, as for [`EFFECT_PRESETS`].
    pub const EFFECT_PRESET: &str = "/api/v1/effects/{id}/presets/{name}";
    /// `GET`: the HTML source of an `html:` effect, user or stock, and the file name Save
    /// would use ([`super::EffectSource`]). A Rust built-in has no source and answers 404.
    pub const EFFECT_SOURCE: &str = "/api/v1/effects/{id}/source";
    /// `POST` with [`super::EffectPreviewRequest`]: the draft HTML and the editor's props. The
    /// daemon parses and renders the draft headless (no devices touched) and answers
    /// [`super::EffectPreviewResponse`]: the schema, the runtime's errors, the check warnings,
    /// a `source_hash`, and the 64x40, 24-frame loop rendered with those props. The same body
    /// cap as [`EFFECTS_IMPORT`]. A draft whose top-level script never ends is stopped by the
    /// runtime's deadline and answers 422; the API keeps answering while it runs. At most two
    /// previews render at once; a request that finds both busy answers 503
    /// `service_unavailable` with `Retry-After: 1`.
    pub const EFFECT_PREVIEW: &str = "/api/v1/effects/preview";
    /// `GET` the draft on the lights ([`super::DraftStatus`]); `PUT` with
    /// [`super::DraftRequest`] starts it or renews its lease (and updates the props); `DELETE`
    /// stops it. The editor PUTs every [`crate::consts::DRAFT_HEARTBEAT`] while the draft runs;
    /// the slot ends after [`crate::consts::DRAFT_LEASE`] with no PUT. Nothing about a draft is
    /// saved: the previous effect comes back on Stop, on expiry, or when the daemon restarts.
    /// An `activate` or a scene switch ends the draft without restoring anything, because the
    /// owner chose something else. A bad PUT (one that does not parse) leaves a running draft
    /// alone. Same body cap as [`EFFECTS_IMPORT`].
    pub const EFFECT_DRAFT: &str = "/api/v1/effects/draft";
    /// `GET`: every saved stack, summarised; `PUT` is not here: a stack is written whole to
    /// [`STACK`].
    pub const STACKS: &str = "/api/v1/stacks";
    /// `GET` with [`super::StackDetail`]: the whole stack and what each layer is doing.
    /// `PUT` with a [`crate::stack::Stack`]: the whole document in, the saved stack out; 409
    /// when the name is taken ignoring case, 422 for anything D95.1.1 refuses. `DELETE`
    /// removes it and what points at it; 409 `in_use` while the stack runs, unless
    /// `?force=true`.
    pub const STACK: &str = "/api/v1/stacks/{id}";
    /// `GET` [`super::PatternsResponse`].
    pub const PATTERNS: &str = "/api/v1/patterns";
    /// `GET` a [`crate::pattern::Pattern`]; `PUT` the whole document (creates or replaces);
    /// `DELETE` with [`super::DeletePatternQuery`], answering [`super::DeletePatternResponse`].
    pub const PATTERN: &str = "/api/v1/patterns/{id}";
    /// `PUT` with [`super::StackPreviewRequest`]: builds or updates the stack the preview
    /// engine runs and answers [`super::StackPreviewResponse`]. `DELETE` drops the preview and
    /// clears the sequence watermark. The preview engine has no device sink, so nothing here
    /// reaches a light. Same body cap as [`EFFECTS_IMPORT`].
    pub const STACK_PREVIEW: &str = "/api/v1/stacks/preview";
    /// `GET`: exports a stack and its referenced user HTML effects as a single
    /// [`crate::stack_pack::StackPack`] JSON file, without device serials, ids, names or paths.
    pub const STACK_EXPORT: &str = "/api/v1/stacks/{id}/export";
    /// `POST` with [`crate::stack_pack::StackPackImportRequest`] (optional `?dry_run=true`):
    /// validates and previews or imports a [`crate::stack_pack::StackPack`].
    pub const STACKS_IMPORT: &str = "/api/v1/stacks/import";
    pub const FANS: &str = "/api/v1/fans";
    pub const FAN_HEADER: &str = "/api/v1/fans/headers/{h}";
    pub const FAN_PROFILE: &str = "/api/v1/fans/profile";
    /// `PUT` a [`crate::fans::HotLimits`] (issue #130): the user's "don't exceed" temperatures.
    /// 422 outside `HOT_LIMIT_MIN_C..=max_settable_c`; answers the new [`FansStatus`].
    pub const FAN_HOT: &str = "/api/v1/fans/hot";
    /// `PUT`: [`PutFanHeaderAvailability`] (issue #146).
    pub const FAN_HEADER_AVAILABILITY: &str = "/api/v1/fans/headers/{h}/availability";
    /// `PUT`: [`PutGpuFansWithoutBoard`] (issue #925). Answers the new [`FansStatus`].
    pub const FAN_GPU_WITHOUT_BOARD: &str = "/api/v1/fans/gpu-without-board";
    /// `POST`: [`crate::fans::FanTestAction`] (issue #1173). Progress is in `GET /api/v1/fans`.
    pub const FAN_TEST: &str = "/api/v1/fans/test";
    /// `PUT` a [`crate::fans::FanProfile`] to create or replace it. `DELETE` removes it
    /// (409 `conflict` for the active profile or the last remaining one).
    pub const FAN_PROFILES: &str = "/api/v1/fans/profiles/{name}";
    /// `PUT` with [`FanProfileName`]: renames a fan profile in one whole-config push to the
    /// service, so the rename lands whole or changes nothing (#473). The active profile stays
    /// active under the new name, and `?expected_rev=N` names the renamed profile's `rev`.
    pub const FAN_PROFILE_RENAME: &str = "/api/v1/fans/profiles/{name}/rename";
    /// `GET`: every numeric display with its config and the value it shows now ([`super::DisplayStatus`]).
    pub const DISPLAYS: &str = "/api/v1/displays";
    /// `PUT` a [`crate::display::DisplayConfig`] for one display (its `device` must match `{id}`).
    /// A display is driven only while it has a saved config: the daemon never opens or writes one
    /// it was not told to (the vendor app may own it). `DELETE` removes the config, stops writing
    /// and closes the device so the vendor app can take it back.
    pub const DISPLAY: &str = "/api/v1/displays/{id}";
    /// `PUT` with [`super::SetDisplayValue`]: the number a display with `DisplaySource::Api` shows.
    pub const DISPLAY_VALUE: &str = "/api/v1/displays/{id}/value";
    /// `GET`: every peripheral the adapters see ([`crate::peripheral::PeripheralsResponse`]).
    pub const PERIPHERALS: &str = "/api/v1/peripherals";
    /// `GET`: one peripheral's [`crate::peripheral::PeripheralDetail`] (a fresh read from the
    /// device). `PATCH` with [`crate::props::Props`]: write those keys; refused while config writes
    /// are off (see [`PERIPHERAL_ACCESS`]), and for unknown or read-only keys, with nothing sent.
    pub const PERIPHERAL: &str = "/api/v1/peripherals/{id}";
    /// `PUT` with [`crate::peripheral::PeripheralAccess`]: turn reads and config writes on or off
    /// for one device, saved. `writes: true` with `reads: false` is a validation error.
    pub const PERIPHERAL_ACCESS: &str = "/api/v1/peripherals/{id}/access";
    /// `GET`: the [`crate::peripheral::ReadProgress`] of the read of this device that is running now
    /// (`stage: "idle"` when none is). Answers at once, even while `GET` on [`PERIPHERAL`] waits for
    /// the device; the editor polls it to say what a long read is doing.
    pub const PERIPHERAL_READ: &str = "/api/v1/peripherals/{id}/read";
    /// `POST` with [`crate::peripheral::CreateProfileRequest`] (or an empty body): creates a
    /// first saved profile on a controller whose fresh read shows a blank image (#1172). Saves and
    /// reads back a copy of what was on the controller before writing anything.
    pub const PERIPHERAL_CREATE_PROFILE: &str = "/api/v1/peripherals/{id}/profile";
    /// `GET` / `PUT` a [`crate::config::Settings`].
    pub const SETTINGS: &str = "/api/v1/settings";
    /// `GET` [`crate::audio::AudioSources`] (issue #166): the endpoints to pick from and what
    /// the current choice resolved to. Enumerates on demand.
    pub const AUDIO_SOURCES: &str = "/api/v1/audio/sources";
    /// `PUT` an [`crate::audio::AudioSource`]; answers the [`crate::audio::ResolvedAudioSource`].
    /// The only writer of the choice; reopens the capture if it runs.
    pub const AUDIO_SOURCE: &str = "/api/v1/audio/source";
    /// `PUT` an [`crate::audio::AudioTestRequest`] to take a test lease
    /// ([`crate::audio::AudioTestLease`]); `GET ?lease=<id>` reads and renews it
    /// ([`crate::audio::AudioTestState`]); an unknown or expired lease answers 410.
    pub const AUDIO_TEST: &str = "/api/v1/audio/test";
    /// `POST`, no body: dismisses G7's "size your ARGB headers" panel.
    pub const DISMISS_ZONE_PANEL: &str = "/api/v1/first-run/dismiss-zone-panel";
    /// Hide a hardware note (#580): `POST` with the fault's `key`, token. The note comes back when
    /// its cause changes, or after the condition was seen healthy and goes bad again.
    pub const FAULT_DISMISS: &str = "/api/v1/faults/{key}/dismiss";
    /// `POST`, no body: the owner reached the end of the onboarding. Sets
    /// `Status.onboarding_complete`, which stays true.
    pub const ONBOARDING_COMPLETE: &str = "/api/v1/onboarding/complete";
    pub const CONFIG_EXPORT: &str = "/api/v1/config/export";
    pub const CONFIG_IMPORT: &str = "/api/v1/config/import";
    /// `POST`, no body: the daemon applies `on_quit` (G3: black by default), tells the
    /// service it is quitting on purpose (`PipeRequest::DaemonQuitting`), and exits.
    pub const QUIT: &str = "/api/v1/quit";
    /// `POST` [`InstallUpdateRequest`]: the daemon forwards it to the service as
    /// `PipeRequest::InstallUpdate` (#43). `202` [`InstallUpdateResponse`] once setup runs;
    /// `422 validation` for a refused file, signature or version; `409 conflict` while an install
    /// runs; `503 service_unavailable` when the service is down (the tray then falls back to the
    /// permission prompt).
    pub const UPDATE_INSTALL: &str = "/api/v1/update/install";
    /// Diagnostics: current colors as the adapter reads them back from the hardware.
    pub const DIAG_READBACK: &str = "/api/v1/diag/readback";
    /// Diagnostics zip (#575): `GET` lists the files it would hold, `POST` writes the scrubbed zip
    /// and answers [`DiagBundle`]. Token.
    pub const DIAG_BUNDLE: &str = "/api/v1/diag/bundle";
    /// `GET ?problem=`: the troubleshooting checks (#1126).
    pub const DIAG_CHECK: &str = "/api/v1/diag/check";
    /// WebSocket. Binary messages: `u16 LE width, u16 LE height, width*height*3 RGB bytes`,
    /// at most [`crate::consts::PREVIEW_MAX_FPS`]. Without a query it streams the running
    /// effect; `?stack=1` streams the preview engine ([`STACK_PREVIEW`]) instead.
    pub const PREVIEW: &str = "/api/v1/preview";

    // Scenes (0.14.0).
    /// `GET` [`super::ScenesResponse`]; `POST` [`super::SceneCreate`] makes a scene and answers it
    /// (with `dry_run`, see [`super::SceneCreate`]); `PUT` [`super::ScenesWrite`] writes several scenes and/or the scene order in ONE save, all or
    /// nothing: `409 conflict` when any `expected_rev` or the `expected_order` is stale (nothing
    /// is written), `422 validation` for a rule broken, an unknown or repeated id, or an order
    /// that is not a permutation of every scene id; answers [`super::ScenesResponse`]. The
    /// handler is the daemon's (#368, #371); the collection path is reused so no scene id is
    /// shadowed by a static segment.
    pub const SCENES: &str = "/api/v1/scenes";
    /// `PUT` [`super::ScenePut`] replaces a scene whole: `409 conflict` with the current scene
    /// when `expected_rev` is stale, `422 validation` when a scene rule is broken (the HTML-group
    /// limit is the daemon's own check, with its own sentence). With `dry_run` it runs every
    /// check, saves nothing and answers a [`super::SceneDryRun`]. `DELETE` refuses the last
    /// scene with `409`.
    pub const SCENE: &str = "/api/v1/scenes/{id}";
    /// `PUT` [`super::SceneActivePut`]: sets a scene (with a fade).
    pub const SCENE_ACTIVE: &str = "/api/v1/scenes/active";
    /// `PATCH` with a `Props` body: new values for one group's effect, no rebuild. Saved, and the
    /// scene's `rev` goes up by one; answers the whole [`crate::scene::Scene`] with its new `rev`.
    pub const GROUP_PROPS: &str = "/api/v1/scenes/{id}/groups/{group}/props";
    /// `PUT` [`super::GroupBrightnessPut`]. As [`GROUP_PROPS`]: saved, `rev` + 1, answers the scene.
    pub const GROUP_BRIGHTNESS: &str = "/api/v1/scenes/{id}/groups/{group}/brightness";
    /// `POST` [`super::GroupMove`]: moves or copies one group of scene `{id}` to another scene in
    /// ONE save (both scenes land or neither), answers a [`super::GroupMoved`]. `404` for an
    /// unknown scene or group, `409 conflict` (with `which`: `"from"` or `"to"`, and that scene)
    /// when a rev is stale, `422 validation` for the same scene or a broken scene rule. With
    /// `dry_run` every check runs, nothing is saved and `saved` is `false` (#368).
    pub const GROUP_MOVE: &str = "/api/v1/scenes/{id}/groups/{group}/move";
    /// `GET` [`super::LightsResponse`].
    pub const LIGHTS: &str = "/api/v1/lights";
    /// `PATCH` [`super::LightPatch`]. `DELETE` removes a light on a device the daemon never
    /// drives (a leftover of an old `lights.json`) and answers [`super::LightDeleted`]: it takes a
    /// snapshot of `lights.json` and `scenes.json` first, then drops the light from every group and
    /// drops a group it leaves empty. `404` for an unknown light, `409 conflict` for a light on a
    /// device the daemon drives (those are removed through chain setup), `503` when the snapshot or
    /// the save fails, in which case nothing changes (#414).
    pub const LIGHT: &str = "/api/v1/lights/{id}";
    /// `POST` [`super::FlashRequest`]: the named lights white, every other LED black, under the
    /// identify watchdog; `stop: true` ends it.
    pub const LIGHTS_FLASH: &str = "/api/v1/lights/flash";
    /// WebSocket. The first message is JSON mapping a `u16` index to a light id (re-sent when
    /// the scene or the lights change); then binary frames: per light a `u16 LE` index, a
    /// `u16 LE` LED count, then that many RGB triples. At most 15 a second.
    pub const PREVIEW_LIGHTS: &str = "/api/v1/preview/lights";
    /// WebSocket (#378). The picture ONE group draws, as it is handed to the LEDs (the group's
    /// own 80x50 canvas times the group's brightness; black for an Off or failed group; no frame
    /// for a pattern group). Query: `token`, and [`crate::consts::GROUP_PREVIEW_QUERY`] (the
    /// group id). Binary messages in the [`PREVIEW`] format: `u16 LE width, u16 LE height,
    /// width*height*3 RGB bytes`, at most [`crate::consts::PREVIEW_MAX_FPS`]. Its own sink: the
    /// effects editor's [`PREVIEW`] socket is not touched. The newest group socket wins; the
    /// older one is closed with `1013`. The handler is the daemon's.
    pub const PREVIEW_GROUP: &str = "/api/v1/preview/group";
    /// `PATCH` with a `Props` body: an effect's starting values (`EffectsFile.saved`). A group
    /// already playing the effect keeps its own.
    pub const EFFECT_DEFAULTS: &str = "/api/v1/effects/{id}/defaults";
    /// `GET` [`super::ChainsResponse`]: every resizable header and what is set up on it.
    pub const CHAINS: &str = "/api/v1/chains";
    /// `POST` starts a setup session on one header (answers [`super::SetupStarted`]); `DELETE`
    /// with a [`super::SetupEmpty`] body cancels it and puts the length back. `{device}` is the
    /// device id, `{zone}` the zone index.
    pub const CHAIN_SETUP: &str = "/api/v1/chains/{device}/{zone}/setup";
    /// `POST` [`super::SetupLight`]: the coloured runs to show. Also the session's heartbeat.
    pub const CHAIN_SETUP_LIGHT: &str = "/api/v1/chains/{device}/{zone}/setup/light";
    /// `POST` [`super::SetupCommit`]: resize to the parts and save them, all or nothing.
    pub const CHAIN_SETUP_COMMIT: &str = "/api/v1/chains/{device}/{zone}/setup/commit";
    /// `POST` [`super::SetupEmpty`]: nothing is plugged into this header.
    pub const CHAIN_SETUP_EMPTY: &str = "/api/v1/chains/{device}/{zone}/setup/empty";
}

#[cfg(test)]
mod preview_group_tests {
    use super::*;

    #[test]
    fn the_group_preview_route_and_its_query_key_are_named() {
        assert_eq!(routes::PREVIEW_GROUP, "/api/v1/preview/group");
        assert_eq!(crate::consts::GROUP_PREVIEW_QUERY, "group");
        assert!(routes::PREVIEW_GROUP.starts_with(routes::PREVIEW.trim_end_matches("/preview")));
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ApiError {
    /// One of [`error_codes`].
    pub error: String,
    pub message: String,
    /// For an effect that failed to load (a preview or a draft): the line in its script, when
    /// the runtime gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub line: Option<u32>,
    /// The column, when the runtime gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub column: Option<u32>,
    /// The next step, in plain words (#576): what the person can do about it. `message` says what
    /// happened. Both are scrubbed before they leave the daemon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub hint: Option<String>,
    /// The raw error behind `message` (an OS error, a path), for a problem report. It is never the
    /// main text. Left out when there is none. Scrubbed before it leaves the daemon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub details: Option<String>,
}

/// One file the diagnostics zip holds, or would hold (#575).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DiagFile {
    /// The path inside the zip, e.g. `logs/canvas-rgbd.2026-11-27.log` or `config/zones.json`.
    pub name: String,
    /// Its size on disk before scrubbing.
    #[ts(type = "number")]
    pub bytes: u64,
}

/// `GET` and `POST /api/v1/diag/bundle` (#575). `GET` lists what the zip would hold, before the
/// person saves it; `POST` writes the scrubbed zip and answers with where it went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DiagBundle {
    /// Where the zip was written. `None` for the `GET` preview.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub path: Option<String>,
    pub files: Vec<DiagFile>,
    /// How many names, paths and device ids the scrub replaced. 0 for the `GET` preview.
    #[serde(default)]
    pub replaced: u32,
    /// Why the service logs are not included, when they are not (a refused folder, a reparse
    /// point, a read error). `None` when they are included.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub service_logs: Option<String>,
}

pub mod error_codes {
    /// 401
    pub const UNAUTHORIZED: &str = "unauthorized";
    /// 403
    pub const FORBIDDEN_ORIGIN: &str = "forbidden_origin";
    /// 403
    pub const BAD_HOST: &str = "bad_host";
    /// 404
    pub const NOT_FOUND: &str = "not_found";
    /// 422, e.g. a fan value below the floor
    pub const VALIDATION: &str = "validation";
    /// 503, e.g. the service pipe is down
    pub const SERVICE_UNAVAILABLE: &str = "service_unavailable";
    /// 409, e.g. deleting the active fan profile
    pub const CONFLICT: &str = "conflict";
    /// 409: an import would take a name another effect has; import it under another one.
    pub const NAME_TAKEN: &str = "name_taken";
    /// 409: a write named an `expected_rev` that is no longer the saved one, or the document was
    /// removed (#473; [`crate::rev`]). The body is a [`crate::rev::StaleWrite`].
    pub const STALE: &str = "stale";
    /// 410, e.g. an audio test lease that is unknown or expired
    pub const GONE: &str = "gone";
    /// 500
    pub const INTERNAL: &str = "internal";
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum Power {
    #[default]
    Running,
    /// Writes black once, then stops the render loop.
    Paused,
}

/// What a note in `Status.faults` is about (#580, #909). SignalRGB stays a [`Conflict`]; a
/// controller in a mode with no settings stays on the Peripherals page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum FaultKind {
    /// The fan chip cannot be reached: PawnIO is unavailable or no supported chip was found.
    FanChip,
    /// OpenRGB is down, so the lights reached through it are not available.
    OpenRgbDown,
    /// A saved file could not be understood, so a copy was kept beside it and defaults were used.
    SavedFileSetAside,
}

/// One hardware note in plain words (#580): what is affected, the cause, the fix and when to
/// ignore it. The daemon builds the words; the editor only shows them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Fault {
    pub kind: FaultKind,
    /// The dismissal key: hex FNV-1a of (kind, device id, cause code). Stable across builds; a
    /// new cause gives a new key, so a dismissed note comes back when its text changes.
    pub key: String,
    /// The device the note is about, by its display name, when it is about one device.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub device: Option<String>,
    /// What does not work, e.g. "Fan headers can't be driven".
    pub affected: String,
    /// Why, when it is known.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub cause: Option<String>,
    /// What to do about it.
    pub fix: String,
    /// When the note can be ignored.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub ignore_if: Option<String>,
    /// The owner hid this note. It still counts in the strip's mark; only the page notes hide.
    #[serde(default)]
    pub dismissed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Conflict {
    /// SignalRgb.exe or the SignalRgb.Service service is running.
    SignalRgb { process: bool, service: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum LinkState {
    Connected,
    Connecting,
    Down,
}

/// What the person says is wrong; it picks which checks run (#1125).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum ProblemKind {
    ServiceDown,
    LightsNotWorking,
    DeviceMissing,
    FansNotWorking,
    #[default]
    Other,
}

/// One of the checks (#1125).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum CheckId {
    Service,
    OtherRgbApp,
    Openrgb,
    Pawnio,
    DeviceMissing,
    SavedFiles,
}

/// The three answers a check can give. A read that failed is `Unknown`, never `Ok`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum CheckVerdict {
    Found,
    Ok,
    Unknown,
}

/// Something a person can do from the result without administrator rights.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum FixAction {
    Retry,
    RescanDevices,
    OpenPawnIoPage,
    OpenOpenRgbDevices,
}

/// What one check saw, in plain words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CheckResult {
    pub id: CheckId,
    pub verdict: CheckVerdict,
    pub title: String,
    pub summary: String,
    /// What to do next, when there is something to do.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub next: Option<String>,
    #[serde(default)]
    pub fixes: Vec<FixAction>,
}

/// The answer to "what is wrong?" (#1125), the same in the app and on the command line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DiagReport {
    pub problem: ProblemKind,
    pub checks: Vec<CheckResult>,
}

/// The text Help & About shows before it is copied, and the bug template fields Report issue fills
/// (#574, #575). The daemon builds it from an allow-list and scrubs it last (profile path, user name,
/// machine name, in every spelling), before any length cap. The editor shows and copies `markdown` as
/// it is and never rebuilds it.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AboutReport {
    /// The whole report as GitHub Markdown: what the preview shows and Copy puts on the clipboard.
    pub markdown: String,
    /// The bug template's `version` field.
    pub version: String,
    /// The bug template's `windows` field.
    pub windows: String,
    /// The bug template's `hardware` field: one line per device, model-level only.
    pub hardware: String,
    /// The bug template's `other-rgb-apps` field.
    pub other_rgb_apps: String,
}

/// How the daemon's previous run ended, as the service saw it (#577). Only `Unclean` counts
/// toward safe start: a provable crash (a missed heartbeat after the first beat, or a crash exit
/// code). Anything the service cannot prove is `Unknown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum LastExit {
    /// The daemon said it was quitting, or exited 0.
    Clean,
    /// The service or Windows ended it on purpose: a service stop, shutdown, logoff, user switch.
    Planned,
    /// A provable crash.
    Unclean,
    /// It never got going: the first heartbeat never came, or it exited 1 before it.
    StartupFailure,
    #[default]
    Unknown,
}

/// The mode the service starts the daemon in (#577).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum SafeStartMode {
    #[default]
    Normal,
    Safe,
}

/// Why safe start is on (#577).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum SafeStartReason {
    /// The last run crashed; this start only.
    UncleanOnce,
    /// Two or more runs in a row crashed; until the owner chooses Start normally.
    CrashLoop,
    /// The owner chose it; until they choose Start normally.
    UserChose,
}

/// Safe start as every surface shows it (#577): the editor banner, the strip, the tray, the CLI
/// and Help & About read this one value.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SafeStart {
    pub active: bool,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reason: Option<SafeStartReason>,
    /// Crashes in a row, as the service counts them.
    #[serde(default)]
    pub unclean_streak: u32,
    /// When safe start began, RFC 3339.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub since: Option<String>,
    /// `Some(true)` once the service confirms every fan header is on BIOS control, `Some(false)`
    /// when a header could not be released, `None` while unknown.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub fans_on_bios: Option<bool>,
    /// What the lights run, in words: "Breathing", or the fallback such as "One steady colour,
    /// blue". The daemon fills it; `None` from the service and before the lights start.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub lights: Option<String>,
}

/// `PUT /api/v1/safe-start`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct SafeStartPut {
    pub mode: SafeStartMode,
}

/// The answer to `PUT /api/v1/safe-start`, sent before the service restarts the daemon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SafeStartAnswer {
    /// The mode that was asked for.
    pub mode: SafeStartMode,
    /// True when the daemon is about to restart in that mode; false when it was already in force.
    pub restarting: bool,
}

/// The facts Help & About shows and copies (#574). Every field is safe to share as it is: no
/// paths, user or machine names, serials or device ids.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct About {
    /// The daemon's version (`CARGO_PKG_VERSION`), the same as `Status::version`.
    pub version: String,
    /// The short commit the daemon was built from, when the build knew it.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub commit: Option<String>,
    /// The build date, `YYYY-MM-DD`, when the build knew it.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub build_date: Option<String>,
    /// Windows edition and build, e.g. `Windows 11 Home 10.0.26300`, when it could be read.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub os: Option<String>,
    /// The service's version from its pipe `Hello`, when the service is connected.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub service_version: Option<String>,
    /// How the previous run ended (#577).
    pub last_exit: LastExit,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Status {
    pub version: String,
    pub power: Power,
    pub brightness: u8,
    pub fps_target: u32,
    /// Measured over the last second.
    pub fps_measured: f32,
    pub frame_time_ms: f32,
    /// Monotonic count of frames rendered since start. Stops growing when parked or paused.
    #[ts(type = "number")]
    pub frames_rendered: u64,
    /// True when the loop is parked (no device sinks, no preview subscriber).
    pub parked: bool,
    pub devices_connected: u32,
    /// How many devices the daemon knows about, connected or not. The editor draws one card per
    /// device while the list is on its way, so it needs the total and not only the connected
    /// count. A daemon that does not send it (an older one) reports none.
    #[serde(default)]
    pub devices_total: u32,
    pub preview_subscribers: u32,
    /// The active scene (0.14.0). A daemon from before scenes sends none.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub active_scene: Option<SceneRef>,
    /// The effect ids the active scene's groups play, in group order, without repeats.
    #[serde(default)]
    pub active_effects: Vec<String>,
    /// The id of the effect whose picture the main preview feed shows: the first group of the
    /// active scene that plays an effect which is not failing. `None` when none plays or every
    /// playing group is failing. Absent from older daemons.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub preview_effect: Option<String>,
    /// The effects the active scene's groups play that keep failing, with why, in group order.
    /// Absent from an older daemon; empty when none fails.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub failed_effects: Option<Vec<EffectFailure>>,
    pub openrgb: LinkState,
    pub service: LinkState,
    /// Milliseconds the service pipe has been down, if it is (G4 banner after 10 s).
    #[ts(type = "number | null")]
    pub service_down_ms: Option<u64>,
    pub conflicts: Vec<Conflict>,
    /// G7: the editor shows the dismissible "size your ARGB headers" panel.
    pub show_zone_panel: bool,
    /// False until the owner finishes the first-run onboarding (maps their PC). While false,
    /// the tray opens the window by itself (a few times) onto the onboarding.
    #[serde(default)]
    pub onboarding_complete: bool,
    /// Safe start (#577). `None` (and a daemon from before it, which sends none) reads as not
    /// active.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub safe_start: Option<SafeStart>,
    /// Active notes (#580, #909): fan chip, OpenRGB, or saved files set aside at load, dismissed
    /// ones included. Empty from an older daemon.
    #[serde(default)]
    pub faults: Vec<Fault>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct OutputState {
    pub power: Power,
    /// 0..100
    pub brightness: u8,
    /// #50: the global warmth stage in kelvin; [`crate::consts::WARMTH_OFF`] is off.
    #[serde(default = "warmth_off")]
    pub warmth: u16,
}

fn warmth_off() -> u16 {
    crate::consts::WARMTH_OFF
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct PatchOutput {
    pub power: Option<Power>,
    pub brightness: Option<u8>,
    /// [`crate::consts::WARMTH_MIN`]..=[`crate::consts::WARMTH_OFF`], 422 otherwise.
    #[serde(default)]
    pub warmth: Option<u16>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DevicesResponse {
    pub devices: Vec<DeviceInfo>,
}

/// #50: every device's white balance, by fingerprint. A device not listed is neutral.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct WhiteBalances {
    pub devices: std::collections::BTreeMap<crate::device::DeviceId, crate::color::WhiteBalance>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct PatchZone {
    pub led_count: u32,
}

/// Body of `POST /api/v1/update/install` (#43).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct InstallUpdateRequest {
    /// Absolute path of the installer, readable by the calling user.
    pub installer: String,
    /// The text of the installer's `.sig` file (base64 minisign signature, as the release ships it).
    pub signature: String,
}

/// `202` answer of `POST /api/v1/update/install`: setup is running for this signed version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct InstallUpdateResponse {
    pub version: String,
}

/// Shows the owner where a light is. While an identify is active the engine renders nothing
/// else: every LED on every device is black except the target, so the target is the only
/// light in the room. The target is `count` LEDs from `led` (default 1) in a bright colour.
/// It lasts until another identify, `stop: true`, or a few seconds with no request, so a
/// closed window can never leave the PC dark.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct IdentifyRequest {
    pub zone: u32,
    pub led: u32,
    /// How many LEDs from `led` to light (a whole fan). `None` is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub count: Option<u32>,
    #[serde(default)]
    pub stop: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EffectSummary {
    pub id: String,
    pub name: String,
    pub description: String,
    pub needs: InputNeeds,
    pub favorite: bool,
    /// A canvas effect or a pattern (0.16.0).
    #[serde(default)]
    pub kind: EffectKind,
    /// The kind of device a pattern was built on. `None` for a canvas effect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub built_on: Option<crate::pattern::BuiltOn>,
}

/// The two kinds of effect (0.16.0). The UI says "effect" for both and tags a pattern.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum EffectKind {
    #[default]
    Canvas,
    Pattern,
}

/// `GET` [`routes::PATTERNS`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PatternsResponse {
    pub patterns: Vec<crate::pattern::Pattern>,
}

/// `DELETE` [`routes::PATTERN`]: `force` deletes a pattern a scene still plays.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DeletePatternQuery {
    #[serde(default)]
    pub force: bool,
}

/// `DELETE` [`routes::PATTERN`] answer, as [`DeleteStackResponse`] with no presets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DeletePatternResponse {
    pub ok: bool,
    pub id: String,
    pub favorite_removed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EffectsResponse {
    pub effects: Vec<EffectSummary>,
    pub active: Option<String>,
    /// User effect files in the effects folder that did not load (a parse error, or a script
    /// that ran out of time), so an author sees why.
    pub failed: Vec<FailedEffect>,
    /// The active scene's effects that keep failing while they play, with why. Absent from an
    /// older daemon; empty when none fails.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub failed_effects: Option<Vec<EffectFailure>>,
}

/// An effect of the active scene that keeps failing while it plays, and why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EffectFailure {
    pub effect: String,
    pub reason: String,
}

/// A user effect file that did not load: it did not parse, or its script ran out of time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FailedEffect {
    /// The file name inside the effects folder, e.g. `"my-effect.html"`.
    pub file: String,
    /// Why it did not load: the parser's message, or a sentence saying the script ran out of time.
    pub error: String,
}

/// `POST /effects/import`: a SignalRGB-format HTML effect to add to the effects folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct ImportEffect {
    /// The file name to save it as: letters, digits, space, `-`, `_` and `.`, ending in
    /// `.html`. No folders. The effect's id becomes `html:` + the stem.
    pub file_name: String,
    /// The file's contents, at most [`crate::consts::EFFECT_IMPORT_MAX_BYTES`].
    pub html: String,
    /// Overwrite a user effect of the same name. Without it, a clash is a conflict.
    pub replace: bool,
    /// Import it under this name instead of the file's: it becomes the effect's title, and the
    /// file's name is made from it. It never replaces: a name in use is `name_taken`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub name: Option<String>,
    /// True writes a file under a shipped effect's name when there is none yet: saving changes
    /// to that effect. Without it, the name is `name_taken`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub over_shipped: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ImportEffectResponse {
    pub effect: EffectSummary,
    /// True when an existing file was overwritten.
    pub replaced: bool,
}

/// Request body of `POST` [`routes::EFFECTS_INSPECT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct EffectInspectRequest {
    pub file_name: String,
    pub html: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum EffectDiagnosticSeverity {
    Error,
    Warning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum EffectDiagnosticKind {
    MissingApi,
    Syntax,
    Runtime,
    Meta,
}

/// One error or warning reported for an HTML effect file (#1182).
/// Grouped into one entry per kind of problem, with up to 50 lines plus `more_lines`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EffectDiagnostic {
    pub severity: EffectDiagnosticSeverity,
    pub lines: Vec<u32>,
    pub more_lines: u32,
    pub column: Option<u32>,
    pub code: String,
    pub kind: EffectDiagnosticKind,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum EffectImportClashKind {
    /// A built-in or shipped effect holds this name; pick another name.
    NameTaken,
    /// A user effect file with this name already exists; can replace or rename.
    FileExists,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EffectImportClash {
    pub kind: EffectImportClashKind,
    pub message: String,
}

/// Answer of `POST` [`routes::EFFECTS_INSPECT`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EffectInspectResponse {
    /// False when the file failed to load, which blocks importing. Also true when the load
    /// outlasted the check (`slow_load`): the import decides then.
    pub ok: bool,
    pub diagnostics: Vec<EffectDiagnostic>,
    /// How many findings were omitted past the cap.
    pub omitted: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub clash: Option<EffectImportClash>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EffectDetail {
    pub schema: PropertySchema,
    pub favorite: bool,
    /// User presets saved for this effect (built-ins are in `schema.presets`).
    pub user_presets: Vec<Preset>,
    /// Current values if this effect is active, else the saved values or defaults.
    pub props: Props,
}

/// A new user preset: props only, never a copy of the effect.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct PresetCreate {
    pub name: String,
    pub props: Props,
}

/// Overwrite and/or rename a user preset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct PresetReplace {
    /// The new name, or none to keep it.
    #[serde(default)]
    pub rename_to: Option<String>,
    pub props: Props,
    /// The props the client last saw for this preset. A mismatch is a conflict, so an edit made
    /// in another window is never overwritten silently.
    pub expected: Props,
}

/// Query of `DELETE /api/v1/effects/{id}`: what happens to the user presets of the effect that
/// is removed, and whether a scene that still plays it may lose it. Left out, the presets are
/// deleted with it; with `keep_presets=true` they stay in `effects.json`, so importing the same
/// file again brings them back. A scene that plays the effect refuses the delete with 409 naming
/// the scenes; `force=true` deletes it anyway and those groups go dark.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DeleteEffectQuery {
    #[serde(default)]
    pub keep_presets: bool,
    #[serde(default)]
    pub force: bool,
}

/// `DELETE /api/v1/effects/{id}` answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DeleteEffectResponse {
    pub ok: bool,
    pub id: String,
    pub presets_removed: usize,
    /// Set when the delete ended a draft on the lights, so the editor can tell the person the
    /// lights fell back. A delete with no draft on the lights leaves it out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub draft_ended: Option<DraftEnded>,
}

/// What a delete did to a draft that took the deleted effect over from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DraftEnded {
    /// The same sentence a Stop carries when the prior effect could not be restored: its file
    /// is gone with the delete, so the lights are black.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
}

/// `GET /api/v1/stacks`: one row per saved stack.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct StacksResponse {
    pub stacks: Vec<StackSummary>,
}

/// A stack as the library lists it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct StackSummary {
    /// `stack:` + the name.
    pub id: String,
    /// The id without the prefix.
    pub name: String,
    /// How many layers it has.
    pub layers: u32,
    /// How many HTML runtimes it starts (the slow, capped kind): one for each layer whose effect is HTML and one for each HTML mask.
    pub html_layers: u32,
    /// The ids of the layers whose effect could not be found, so the library can say so.
    #[serde(default)]
    pub missing: Vec<String>,
}

/// What one layer of a saved stack is doing now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum StackLayerState {
    #[default]
    Ok,
    /// The layer's effect id resolves to nothing (a deleted file, an unknown stock id).
    MissingEffect,
    /// The layer names another stack, which a stack may not contain.
    NestedStack,
    /// The layer's area covers no pixel: a device or zone that is gone or unplaced.
    NoArea,
    /// The layer's update overran its budget and is not being called for a while.
    Held,
    /// The layer overran its budget three times running: it is frozen on its last picture.
    Faulted,
}

/// One layer of a stack, as `GET /api/v1/stacks/{id}` reports it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct StackLayerStatus {
    /// The layer's id (`l1`, `l2`).
    pub id: String,
    pub status: StackLayerState,
    /// The measured time of the last update that overran, in milliseconds, for a held or
    /// faulted layer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub last_ms: Option<f32>,
}

/// `GET /api/v1/stacks/{id}`: the stack itself and what each of its layers is doing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct StackDetail {
    pub stack: crate::stack::Stack,
    pub layers: Vec<StackLayerStatus>,
}

/// Query of `DELETE /api/v1/stacks/{id}`. A stack that is running is only deleted with
/// `?force=true`, because the lights would go black.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DeleteStackQuery {
    #[serde(default)]
    pub force: bool,
}

/// `DELETE /api/v1/stacks/{id}` answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DeleteStackResponse {
    pub ok: bool,
    pub id: String,
    /// How many presets of the stack went with it.
    pub presets_removed: usize,
    /// True when the stack was one of the owner's favourites.
    pub favorite_removed: bool,
    /// Set when the deleted stack was on the lights and they went black: the sentence the
    /// editor shows instead of silently losing the effect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
}

/// `PUT /api/v1/stacks/preview`: the draft stack and its position in the builder session.
///
/// `epoch` is made by the page when the builder opens (16 random hex characters) and `seq`
/// starts at 1 for that epoch. A PUT whose epoch is the stored one and whose seq is not above
/// the stored one is superseded: it answers 200 with `applied: false`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct StackPreviewRequest {
    pub stack: crate::stack::Stack,
    pub epoch: String,
    #[ts(type = "number")]
    pub seq: u64,
}

/// One layer of a previewed stack, as `PUT /api/v1/stacks/preview` reports it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct StackPreviewLayer {
    pub id: String,
    pub status: StackLayerState,
    /// Why the layer cannot run: its effect is gone, or it names another stack.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub error: Option<String>,
}

/// `PUT /api/v1/stacks/preview` answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct StackPreviewResponse {
    /// False when the PUT was superseded by a newer one (or a newer epoch owns the preview):
    /// the answer is a 200 and the page stops resending that change.
    pub applied: bool,
    /// The epoch that owns the preview after this PUT.
    pub epoch: String,
    /// The highest sequence accepted for that epoch.
    #[ts(type = "number")]
    pub seq: u64,
    /// What each layer of the previewed stack is doing.
    pub layers: Vec<StackPreviewLayer>,
    /// True while the preview engine has a stack effect.
    pub running: bool,
}

/// The effect's user presets after a change, in their stored order.
#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PresetsResponse {
    pub user_presets: Vec<Preset>,
}

/// `GET /effects/{id}/source`: the HTML the editor opens, and the file name Save writes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EffectSource {
    pub source: String,
    /// The name `POST /effects/import` would use with `replace: true`: the file that is
    /// there for a user effect (its own case), or `<stem>.html` for a stock effect.
    pub file_name: String,
}

/// `POST /effects/preview`: the draft's HTML and the props the editor has set.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct EffectPreviewRequest {
    /// The draft, at most [`crate::consts::EFFECT_IMPORT_MAX_BYTES`].
    pub html: String,
    /// The props the preview is rendered with, laid under the effect's tile recipe.
    pub props: Props,
}

/// One error the runtime reported while the draft was parsed or drawn.
///
/// `message` is the runtime's own text, unchanged; `line` and `column` are the position it gave
/// (its `eval_script:<line>:<col>`), so the editor can mark the gutter without parsing the
/// message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EffectError {
    pub message: String,
    /// The line in the draft's script, when the runtime gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub line: Option<u32>,
    /// The column, when the runtime gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub column: Option<u32>,
}

/// The preview of a draft: its schema, what the runtime reported, and its loop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EffectPreviewResponse {
    /// The draft's schema. `id` is `draft:` + [`EffectPreviewResponse::source_hash`]: a draft is
    /// never a saved effect.
    pub schema: PropertySchema,
    /// The hash of the exact HTML this preview was rendered from. The editor keeps the last good
    /// loop when a later preview fails and labels it with this, so a stale loop is never
    /// mistaken for the current draft.
    pub source_hash: String,
    /// What the runtime reported while the draft was parsed and drawn. A preview with errors still
    /// carries the loop: the last good frame stays drawn, so the editor can show it while it
    /// says what failed.
    pub errors: Vec<EffectError>,
    /// The check's warnings: a picture that does not move, one that is one flat colour, and
    /// anything the file declared that the loader ignored.
    pub warnings: Vec<String>,
    /// The 64x40, 24-frame loop rendered with the editor's props, base64. Decoded it is the
    /// thumbnail format: `u16 LE width, u16 LE height, u16 LE frames`, then
    /// frames x width x height x 3 RGB bytes (see [`crate::api::routes::EFFECT_THUMBNAIL`]).
    pub thumbnail: String,
}

/// `PUT /effects/draft`: the draft to put on the lights.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct DraftRequest {
    /// The draft HTML, at most [`crate::consts::EFFECT_IMPORT_MAX_BYTES`]. Sent on every beat
    /// by #2's editor. A stack draft leaves it out (which reads as empty); exactly one of
    /// `html` and `stack` is set.
    #[serde(default)]
    pub html: String,
    /// A whole stack as the draft (D95.4.5). It is built against the main engine, with its
    /// layer settings from this document, and its props laid under `props`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub stack: Option<crate::stack::Stack>,
    /// A pattern as the draft (0.16.0): exactly one of `html`, `stack` and `pattern` is set. A
    /// pattern draft needs `epoch` and `seq`, as a stack draft does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pattern: Option<crate::pattern::Pattern>,
    /// The builder session's epoch, as for [`StackPreviewRequest`]. A stack draft needs it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub epoch: Option<String>,
    /// The sequence in that epoch; a dropped PUT answers 200 `applied: false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub seq: Option<u64>,
    /// The props the draft runs with.
    pub props: Props,
}

/// The draft on the lights, as `GET`/`PUT`/`DELETE /effects/draft` answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DraftStatus {
    /// True while a draft is on the lights.
    pub active: bool,
    /// The draft effect's id: `draft:` + `source_hash`. It is never a saved effect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub source_hash: Option<String>,
    /// The props the draft is running with. Empty when no draft runs.
    #[serde(default)]
    pub props: Props,
    /// Milliseconds left in the lease; 0 when no draft runs. A PUT renews it.
    #[ts(type = "number")]
    pub lease_remaining_ms: u64,
    /// How often to PUT to keep the draft alive; [`crate::consts::DRAFT_HEARTBEAT`].
    #[ts(type = "number")]
    pub heartbeat_ms: u64,
    /// How long the draft survives without a PUT; [`crate::consts::DRAFT_LEASE`].
    #[ts(type = "number")]
    pub lease_ms: u64,
    /// A sentence about the ending, when it needs saying: the prior effect could not be
    /// restored (its file was deleted mid-draft), so the lights are black. Absent when the
    /// prior, or black for a group with no effect, went on normally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
    /// A PUT's answer: whether it left a draft on the lights. A stack draft that was superseded
    /// by a newer epoch or sequence answers `false` with a 200. A DELETE that carries the page's
    /// epoch answers `false` when that page does not own the draft, which is left running.
    /// Absent on GET and on a DELETE with no epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub applied: Option<bool>,
    /// The epoch that owns a stack draft, when one is running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub epoch: Option<String>,
    /// The highest sequence accepted for that epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub seq: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct ActivateEffect {
    /// Overrides on top of the saved values or defaults (or on top of the preset).
    #[serde(default)]
    pub props: Props,
    /// A built-in preset (`schema.presets`) or a user preset, by name. A preset's props sit on
    /// the defaults, not on the saved values, so two presets never leak into each other.
    pub preset: Option<String>,
    /// Scenes: the groups of the active scene to play it on, by name. `None` plays it on every
    /// group, from the effect's starting values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub groups: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct SetFavorite {
    pub favorite: bool,
}

/// `PATCH /fans/headers/{h}` body is a [`FanMode`].
pub type PatchFanHeader = FanMode;

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct FanProfileName {
    pub name: String,
}

/// `POST /api/v1/config/import`: the bundle's files were written, and what became of its fans.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ConfigImported {
    pub ok: bool,
    pub fans: ImportedFans,
}

/// What a config import did with the bundle's fan profiles. The fan service holds the fans, and it
/// can be down or refuse them, so the rest of the import stands either way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ImportedFans {
    /// `true` when the fan service holds the bundle's profiles, active profile and hot limits.
    pub restored: bool,
    /// Why they were not restored, as a sentence without its full stop. Absent when they were.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reason: Option<String>,
}

/// `GET /fans` when the service is down returns 503; otherwise this.
pub type FansResponse = FansStatus;

pub type PutFanProfile = FanProfile;

/// `PUT /fans/hot` body (issue #130). A `null` kind is automatic.
pub type PutFanHot = crate::fans::HotLimits;

/// `PUT /fans/headers/{h}/availability` body (issue #146): `false` "Not on my board",
/// `true` "Show anyway", `null` back to the board table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct PutFanHeaderAvailability {
    pub available: Option<bool>,
}

/// `PUT /fans/gpu-without-board` body (issue #925): control the graphics fans with no
/// motherboard fan chip. Off by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct PutGpuFansWithoutBoard {
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReadbackDevice {
    pub device_id: String,
    pub name: String,
    pub colors: Vec<crate::color::Rgb8>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReadbackResponse {
    pub devices: Vec<ReadbackDevice>,
}

/// One display as `GET /displays` reports it: what it is, how it is set, and what it shows now
/// (`shown: None` when it is blank or not written yet). `saved` says whether a config is stored
/// for the display, so a stored display that shows nothing (unplugged, held by another app, or
/// with no value to show) is not mistaken for one that was never set up. An older daemon sends
/// no `saved`; the editor then falls back to `shown`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DisplayStatus {
    pub info: crate::display::DisplayInfo,
    pub config: crate::display::DisplayConfig,
    pub shown: Option<crate::display::DisplayValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub saved: Option<bool>,
}

/// Body of `PUT /displays/{id}/value`. `value: None` blanks the display.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct SetDisplayValue {
    pub value: Option<f32>,
}

// ---------------------------------------------------------------- scenes (0.14.0)

/// `GET` [`routes::SCENES`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ScenesResponse {
    pub active: String,
    pub scenes: Vec<Scene>,
    /// The active scene's groups, in its order.
    pub group_states: Vec<GroupState>,
}

/// `POST` [`routes::SCENES`]. With `copy_of`, the new scene copies that scene's groups under
/// new ids; with `groups` (#377), the new scene holds exactly those groups; without either, one
/// group of every light, set to Off. `copy_of` and `groups` together are refused with `422`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct SceneCreate {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub copy_of: Option<String>,
    /// The groups the new scene holds, in order. The daemon mints each group's id and runs the
    /// scene rules and the HTML-group limit before it saves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub groups: Option<Vec<NewGroup>>,
    /// Run every check and save nothing: the answer is a [`SceneDryRun`] with `saved: false`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub dry_run: bool,
}

/// One group of a scene being made with [`SceneCreate::groups`]: a [`Group`] without its id.
/// Deliberately not strict about unknown fields: the command line also reads this shape from a
/// local `groups.json` file, and one copied from a `GET /scenes` answer carries the group's
/// `id`, which has always been ignored there. The scene-create route itself still refuses an
/// unknown top-level field (#913 review).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct NewGroup {
    pub name: String,
    pub members: Vec<LightId>,
    pub plays: Plays,
    /// Left out: [`GroupMode::FlowAcross`], as a [`Group`] reads it.
    #[serde(default)]
    #[ts(optional, as = "Option<GroupMode>")]
    pub mode: GroupMode,
    /// 0..=100. Left out: 100, as a [`Group`] reads it.
    #[serde(default = "default_new_group_brightness")]
    #[ts(optional, as = "Option<u8>")]
    pub brightness: u8,
    /// How a pattern runs through the members (#504), as [`crate::scene::Group::sequence`]. Left
    /// out: each light plays the whole pattern on its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub sequence: Option<crate::scene::SequenceShape>,
}

fn default_new_group_brightness() -> u8 {
    GROUP_BRIGHTNESS_MAX
}

/// `PUT` [`routes::SCENE`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct ScenePut {
    pub scene: Scene,
    /// The `rev` the change was made from.
    #[ts(type = "number")]
    pub expected_rev: u64,
    /// Run every check and save nothing: the answer is a [`SceneDryRun`] with `saved: false`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub dry_run: bool,
}

/// What a dry run of a scene write answers (#377): the scene as it would be saved (`rev`
/// included), and `saved: false`. A move's dry run answers the real [`GroupMoved`] the same way,
/// with `saved: false`: one shape for "what would happen".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SceneDryRun {
    /// Always `false` for a dry run.
    pub saved: bool,
    pub scene: Scene,
}

#[cfg(test)]
mod scene_skill_tests {
    //! #377: groups and dry runs on create and put, and the one dry-run answer.
    use super::*;

    fn scene(id: &str, rev: u64) -> Scene {
        Scene { id: id.into(), name: id.to_uppercase(), rev, groups: Vec::new(), extra: Default::default() }
    }

    fn round_trip<T>(value: &T) -> String
    where
        T: Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
    {
        let json = serde_json::to_string(value).unwrap();
        assert_eq!(&serde_json::from_str::<T>(&json).unwrap(), value, "{json}");
        json
    }

    #[test]
    fn an_old_scene_create_body_still_loads() {
        let old: SceneCreate = serde_json::from_str(r#"{"name":"Evening","copy_of":"main"}"#).unwrap();
        assert_eq!((old.groups.is_none(), old.dry_run), (true, false));
        let bare: SceneCreate = serde_json::from_str(r#"{"name":"Blank"}"#).unwrap();
        assert_eq!((bare.copy_of, bare.groups, bare.dry_run), (None, None, false));
        // What the old editor writes is what the new one writes when it uses none of the new fields.
        assert_eq!(
            serde_json::to_string(&SceneCreate { name: "x".into(), copy_of: None, groups: None, dry_run: false }).unwrap(),
            r#"{"name":"x"}"#
        );
    }

    #[test]
    fn a_scene_create_with_groups_round_trips_and_a_new_group_defaults_like_a_group() {
        let json = r#"{"name":"Night","dry_run":true,"groups":[
            {"name":"Fans","members":["fake:a#z0"],"plays":{"type":"off"}},
            {"name":"Desk","members":["fake:b#z0"],"plays":{"type":"effect","effect":"html:ink-drop","props":{}},"mode":"each_its_own","brightness":40}]}"#;
        let body: SceneCreate = serde_json::from_str(json).unwrap();
        assert!(body.dry_run);
        let groups = body.groups.clone().unwrap();
        assert_eq!((groups[0].mode, groups[0].brightness), (GroupMode::FlowAcross, 100), "left out: as a Group reads it");
        assert_eq!((groups[1].mode, groups[1].brightness), (GroupMode::EachItsOwn, 40));
        round_trip(&body);
    }

    #[test]
    fn an_old_scene_put_body_still_loads_and_a_dry_run_is_off() {
        let body = format!(r#"{{"scene":{},"expected_rev":1}}"#, serde_json::to_string(&scene("a", 1)).unwrap());
        let old: ScenePut = serde_json::from_str(&body).unwrap();
        assert!(!old.dry_run);
        assert_eq!(serde_json::to_string(&old).unwrap(), body, "a real put writes what it always wrote");
        let probe = ScenePut { dry_run: true, ..old };
        assert!(round_trip(&probe).contains(r#""dry_run":true"#));
    }

    #[test]
    fn a_scene_dry_run_round_trips_with_saved_false() {
        assert!(round_trip(&SceneDryRun { saved: false, scene: scene("a", 2) }).contains(r#""saved":false"#));
    }

    #[test]
    fn the_skill_cli_names_are_distinct_from_the_old_ones() {
        use crate::cli::*;
        let all = [
            SCENES_LIST, SCENES_SET, LIGHTS_LIST, SCENES_CREATE, SCENES_EDIT, SCENES_DELETE,
            EFFECTS_LIST, EFFECTS_ACTIVATE, EFFECTS_DELETE, EFFECTS_PRESET_LIST,
            EFFECTS_PRESET_SAVE, EFFECTS_PRESET_DELETE, EFFECTS_SOURCE, SCENES_GROUP_ORDER,
        ];
        let mut seen = std::collections::HashSet::new();
        for name in all {
            assert!(seen.insert(name), "{name:?} is named twice");
        }
    }
}

/// `PUT` [`routes::SCENE_ACTIVE`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct SceneActivePut {
    pub id: String,
}

/// `PUT` [`routes::GROUP_BRIGHTNESS`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct GroupBrightnessPut {
    /// 0..=100.
    pub brightness: u8,
}

/// `POST` [`routes::GROUP_MOVE`] (#368).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct GroupMove {
    /// The id of the scene the group goes to.
    pub to: String,
    /// Copy instead of move: the source scene keeps the group and its `rev`; the copy always gets
    /// a fresh group id.
    pub copy: bool,
    /// The `rev` of the source scene (the `{id}` of the route) the request was made from.
    #[ts(type = "number")]
    pub expected_rev_from: u64,
    /// The `rev` of the target scene the request was made from.
    #[ts(type = "number")]
    pub expected_rev_to: u64,
    /// Run every check and save nothing: the answer is the [`GroupMoved`] it would have been,
    /// with `saved: false`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub dry_run: bool,
}

/// The lights a move or copy took out of another group of the target, so the target holds each
/// light once. A group left with no lights is removed (see [`GroupMoved::emptied`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GroupTaken {
    /// The target scene's group the lights were taken from.
    pub group_id: String,
    pub group_name: String,
    pub lights: Vec<LightId>,
}

/// The answer to [`GroupMove`] (#368).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GroupMoved {
    /// The id the group has in the target scene: its own when the target lacks it, else a fresh
    /// one; a copy always has a fresh one.
    pub group_id: String,
    /// `false` for a dry run: nothing was written and the scenes below are what would be.
    pub saved: bool,
    /// The scenes after, `[from, to]`; a copy leaves `from` as it was (same `rev`).
    pub scenes: Vec<Scene>,
    /// The scenes before, `[from, to]`: what an undo writes back.
    pub before: Vec<Scene>,
    /// The lights taken out of the target's other groups.
    pub taken: Vec<GroupTaken>,
    /// The names of the groups (of either scene) that held no light afterwards and were removed.
    pub emptied: Vec<String>,
}

/// One scene of a [`ScenesWrite`]: the whole scene and the `rev` it was made from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct SceneWrite {
    pub scene: Scene,
    #[ts(type = "number")]
    pub expected_rev: u64,
}

/// `PUT` [`routes::SCENES`] (#368 undo/redo, #371 scene order). Every check runs before anything
/// is written, then ONE save writes the lot. Each written scene lands at `rev` = current + 1.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct ScenesWrite {
    /// Scenes to replace whole. Left out (or empty) for an order-only write.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<SceneWrite>>")]
    pub scenes: Vec<SceneWrite>,
    /// The new order: every scene id exactly once. The same order as now is a `200` with no write.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub order: Option<Vec<String>>,
    /// The order the caller last saw; a different current order is a `409` carrying it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub expected_order: Option<Vec<String>>,
}

#[cfg(test)]
mod scenes_ops_tests {
    //! #368, #371: the move route, the answer types and the whole-list write.
    use super::*;

    fn scene(id: &str, rev: u64) -> Scene {
        Scene { id: id.into(), name: id.to_uppercase(), rev, groups: Vec::new(), extra: Default::default() }
    }

    fn round_trip<T>(value: &T) -> String
    where
        T: Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
    {
        let json = serde_json::to_string(value).unwrap();
        assert_eq!(&serde_json::from_str::<T>(&json).unwrap(), value, "{json}");
        json
    }

    #[test]
    fn group_move_round_trips_and_a_dry_run_is_off_when_left_out() {
        let body = GroupMove { to: "movie".into(), copy: true, expected_rev_from: 3, expected_rev_to: 5, dry_run: false };
        let json = round_trip(&body);
        assert!(!json.contains("dry_run"), "a real move writes no dry_run: {json}");
        let probe = GroupMove { dry_run: true, ..body };
        assert!(round_trip(&probe).contains(r#""dry_run":true"#));
        let old: GroupMove =
            serde_json::from_str(r#"{"to":"m","copy":false,"expected_rev_from":1,"expected_rev_to":2}"#).unwrap();
        assert!(!old.dry_run);
    }

    #[test]
    fn group_moved_round_trips_with_saved_true_and_false() {
        let moved = |saved| GroupMoved {
            group_id: "desk".into(),
            saved,
            scenes: vec![scene("a", 2), scene("b", 4)],
            before: vec![scene("a", 1), scene("b", 3)],
            taken: vec![GroupTaken { group_id: "all".into(), group_name: "Everything".into(), lights: vec!["d#z0".into()] }],
            emptied: vec!["Everything".into()],
        };
        round_trip(&moved(true));
        assert!(round_trip(&moved(false)).contains(r#""saved":false"#));
    }

    #[test]
    fn scenes_write_reads_an_order_only_body_and_a_scenes_only_body() {
        let order_only: ScenesWrite = serde_json::from_str(r#"{"order":["b","a"],"expected_order":["a","b"]}"#).unwrap();
        assert!(order_only.scenes.is_empty());
        assert_eq!(order_only.order.as_deref(), Some(&["b".to_string(), "a".to_string()][..]));
        let scenes_only: ScenesWrite =
            serde_json::from_str(&format!(r#"{{"scenes":[{{"scene":{},"expected_rev":2}}]}}"#, serde_json::to_string(&scene("a", 2)).unwrap()))
                .unwrap();
        assert_eq!((scenes_only.scenes.len(), scenes_only.order, scenes_only.expected_order), (1, None, None));
        let json = round_trip(&ScenesWrite {
            scenes: vec![SceneWrite { scene: scene("a", 3), expected_rev: 2 }],
            order: Some(vec!["a".into()]),
            expected_order: Some(vec!["a".into()]),
        });
        assert!(json.contains("expected_rev") && json.contains("expected_order"), "{json}");
        assert_eq!(serde_json::to_string(&ScenesWrite::default()).unwrap(), "{}");
    }

    #[test]
    fn the_move_route_names_both_placeholders_and_the_order_write_reuses_the_collection() {
        assert_eq!(routes::GROUP_MOVE, "/api/v1/scenes/{id}/groups/{group}/move");
        assert!(routes::GROUP_MOVE.starts_with(routes::GROUP_PROPS.trim_end_matches("/props")));
        // The order write reuses the collection path, so no static segment hides a scene id.
        assert_eq!(routes::SCENES, "/api/v1/scenes");
    }

    #[test]
    fn the_scene_ops_cli_names_are_distinct_from_the_old_ones() {
        use crate::cli::*;
        let all = [SCENES_LIST, SCENES_SET, SCENES_ORDER, SCENES_GROUP_MOVE, SCENES_GROUP_ORDER, EFFECTS_SOURCE];
        let mut seen = std::collections::HashSet::new();
        for name in all {
            assert!(seen.insert(name), "{name:?} is named twice");
        }
    }
}

/// `GET` [`routes::LIGHTS`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LightsResponse {
    pub lights: Vec<LightView>,
}

/// A light with what the editor shows beside it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LightView {
    pub light: Light,
    /// The LEDs it has now: its run clamped to the zone, or the zone's count.
    pub led_count: u32,
    pub connected: bool,
    /// The owner's name, else the device and zone name; for a device that is gone, a readable
    /// stand-in. Never an id.
    pub label: String,
}

fn present<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

/// A group that a light delete left empty, so the daemon dropped it (#414).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct EmptiedGroup {
    pub scene_id: String,
    pub group_id: String,
    /// The group's name, for the sentence the editor shows.
    pub name: String,
}

/// `DELETE` [`routes::LIGHT`] answer (#414).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LightDeleted {
    pub ok: bool,
    pub id: String,
    /// Groups the light was the last member of; each was dropped with it.
    pub emptied_groups: Vec<EmptiedGroup>,
}

/// `PATCH` [`routes::LIGHT`]. A field left out is unchanged; `name: null` clears the name.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct LightPatch {
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "string | null")]
    pub name: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub arrangement: Option<Arrangement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reversed: Option<bool>,
    /// What the part is. Setting it sets `arrangement` from it; setting `arrangement` alone
    /// leaves `kind` as it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub kind: Option<ChainPartKind>,
    /// Which LED is first (#468), see [`crate::scene::Light::first_led`]. 0 resets it. Must be
    /// below the light's LED count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub first_led: Option<u32>,
}

/// `POST` [`routes::LIGHTS_FLASH`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct FlashRequest {
    #[serde(default)]
    pub lights: Vec<LightId>,
    #[serde(default)]
    pub stop: bool,
}

/// A header's setup state, as the editor shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum ChainSetupState {
    NotSetUp,
    Empty,
    SetUp,
}

/// One resizable header.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ChainView {
    pub device_id: crate::device::DeviceId,
    pub device_name: String,
    pub zone_index: u32,
    pub zone_name: String,
    pub state: ChainSetupState,
    /// The length the header has now.
    pub leds: u32,
    pub min_leds: u32,
    pub max_leds: u32,
    /// Its lights in chain order: the parts, or the whole-zone light.
    pub parts: Vec<LightView>,
}

/// `GET` [`routes::CHAINS`]: resizable zones only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ChainsResponse {
    pub chains: Vec<ChainView>,
}

/// `POST` [`routes::CHAIN_SETUP`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SetupStarted {
    pub session: String,
    /// The length the header goes back to if the setup ends without a commit.
    pub restore_to: u32,
    /// The length it was raised to: the zone's maximum.
    pub raised_to: u32,
}

/// One coloured run, by LED index inside the zone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct SetupRun {
    pub start: u32,
    pub count: u32,
    pub color: crate::color::Rgb8,
}

/// `POST` [`routes::CHAIN_SETUP_LIGHT`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct SetupLight {
    pub session: String,
    pub runs: Vec<SetupRun>,
}

/// One part as the owner described it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct SetupPart {
    pub name: String,
    pub kind: ChainPartKind,
    pub leds: u32,
    /// How many times the header shows this run (#381, #382): 8 fans that all show the same
    /// 8 LEDs are ONE part of 8 LEDs with `copies: 8`. Left out (or 1): once. At most
    /// [`crate::scene::COPIES_MAX`]; 2 or more only when this is the header's only part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub copies: Option<u32>,
}

#[cfg(test)]
mod chain_copies_tests {
    //! #381, #382: `copies` on the setup part.
    use super::*;

    fn round_trip<T>(value: &T) -> String
    where
        T: Serialize + serde::de::DeserializeOwned + PartialEq + std::fmt::Debug,
    {
        let json = serde_json::to_string(value).unwrap();
        assert_eq!(&serde_json::from_str::<T>(&json).unwrap(), value, "{json}");
        json
    }

    #[test]
    fn a_setup_part_without_copies_loads_and_with_copies_round_trips() {
        let old: SetupPart = serde_json::from_str(r#"{"name":"Fan","kind":"fan","leds":12}"#).unwrap();
        assert_eq!(old.copies, None);
        assert!(!serde_json::to_string(&old).unwrap().contains("copies"), "a part without copies writes none");
        let mirror = SetupPart { name: "Same lights, shown 8 times".into(), kind: ChainPartKind::Other, leds: 8, copies: Some(8) };
        assert!(round_trip(&mirror).contains(r#""copies":8"#));
    }

    #[test]
    fn the_cap_is_what_the_design_names() {
        assert_eq!(crate::scene::COPIES_MAX, 32);
    }
}

/// `POST` [`routes::CHAIN_SETUP_COMMIT`]: parts in chain order; their LEDs add up to the final
/// length.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct SetupCommit {
    pub session: String,
    pub parts: Vec<SetupPart>,
}

/// `POST` [`routes::CHAIN_SETUP_EMPTY`], and the body of a cancel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(deny_unknown_fields)]
pub struct SetupEmpty {
    pub session: String,
}

/// What a commit made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SetupCommitted {
    pub lights: Vec<LightView>,
    pub final_leds: u32,
}

/// A scene by id and name, for the status.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SceneRef {
    pub id: String,
    pub name: String,
}

#[cfg(test)]
mod scene_payload_tests {
    use super::*;

    #[test]
    fn light_patch_tells_a_cleared_name_from_an_absent_one() {
        let absent: LightPatch = serde_json::from_str("{}").unwrap();
        assert_eq!(absent.name, None);
        let cleared: LightPatch = serde_json::from_str(r#"{"name":null}"#).unwrap();
        assert_eq!(cleared.name, Some(None));
        let set: LightPatch = serde_json::from_str(r#"{"name":"Top fan","reversed":true}"#).unwrap();
        assert_eq!(set.name, Some(Some("Top fan".into())));
        assert_eq!(set.reversed, Some(true));
        assert_eq!(set.kind, None);
        let kind: LightPatch = serde_json::from_str(r#"{"kind":"other"}"#).unwrap();
        assert_eq!(kind.kind, Some(ChainPartKind::Other));
    }

    #[test]
    fn an_old_activate_body_plays_on_every_group() {
        let body: ActivateEffect = serde_json::from_str(r#"{"props":{},"preset":null}"#).unwrap();
        assert_eq!(body.groups, None);
    }
}
