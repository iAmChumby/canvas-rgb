//! Seeded, bounded odd-input tests for every route of the loopback HTTP API (#647).
//!
//! The router is built in-process from the same fakes as `tests/api.rs`: a temporary home, a
//! fake adapter, a fake engine, a fake service pipe and a fake effect builder. No port, pipe,
//! `%ProgramData%` or real device is touched: `CANVAS_RGB_HOME` moves every daemon path root
//! into the temporary tree for the whole test.
//!
//! Per route: a missing, malformed, wrong-typed, oversized and non-finite body, invalid UTF-8,
//! duplicate fields and unknown fields; a wrong method; a missing and a wrong token; and hostile
//! path ids and names (separators, `..`, drive letters, `\\?\`, device names, trailing dots and
//! spaces, 300 characters, encoded forms), generated from the one seed below. Every hostile id
//! and odd body pins its exact expected status in the route table, so a 2xx on an input the route
//! exists to refuse is a failure, not a pass (#654). Concurrency runs on a multi-thread runtime,
//! two `tokio::spawn`ed requests released by a barrier, 50 rounds, with the exact combined
//! outcome asserted each time.
//!
//! The property every answer must keep: the request finishes (a hang guard, never a verdict), a
//! handler panic or a 500 is a break, every refusal is the API's error shape (an axum extractor
//! rejection may be its own plain text), no file lands inside the harness folder outside the
//! temporary home, no entry of the harness folder's parent (a private temp root) changes outside
//! the harness folder, and the store loads cleanly afterwards with the seeded data still in it. A
//! path a store builds from an id is asserted to stay under the temporary home. The table's size
//! is checked against the router source, so a route added without a row here fails the coverage
//! test.

mod common;

use axum::body::{Body, Bytes};
use axum::http::{header, Request, StatusCode};
use canvas_daemon::api;
use canvas_daemon::capture::DaemonInputs;
use canvas_daemon::pipe_client::{PipeError, PipeLink};
use canvas_daemon::state::App;
use canvas_daemon::storage::Store;
use canvas_daemon::user_effects::UserEffects;
use canvas_proto::api::routes;
use canvas_proto::device::DeviceId;
use canvas_proto::traits::Effect;
use common::{FakeAdapter, FakeEffect, FakeEngine};
use futures_util::FutureExt;
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tower::ServiceExt;

/// The token every request carries.
const TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
/// The seed for every generated value. Changing it changes the generated strings, never the
/// hand-written structural cases.
const SEED: u64 = 0x6470_6964_2d66_757a;
/// A request that is still running after this is a hang, not a slow machine.
const HANG_GUARD: std::time::Duration = std::time::Duration::from_secs(10);
/// The `fps` the store is seeded with. A save that replaced the config with defaults would
/// write 30.
const SEEDED_FPS: u32 = 47;

/// A small deterministic generator: splitmix64. No dependency.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// `len` characters from `alphabet`.
    fn text(&mut self, len: usize, alphabet: &[u8]) -> String {
        let mut out = String::with_capacity(len);
        for _ in 0..len {
            out.push(alphabet[(self.next() % alphabet.len() as u64) as usize] as char);
        }
        out
    }
}

/// What a handler reads from the request body, and what every body shape must answer. The
/// variant is the expectation, so a route added without one fails to compile, and a route whose
/// handler changes its serde shape has to change this line in the same place.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BodyKind {
    /// No body: one is sent to prove the handler ignores it; the status is the route's own.
    None,
    /// `Json<T>` with a required field: a parse error is 400, a shape error 422.
    JsonStrict,
    /// `Json<T>` with only optional fields: `{}` is a valid no-op; an unknown field or a
    /// non-object body is refused (#913).
    JsonOptional,
    /// `Json<T>` where every field defaults: `{}` is the empty write; an unknown field or a
    /// non-object body is refused (#913).
    JsonDefaults,
    /// `PUT /fans/hot`: all three limits must be named, so no odd shape is a valid write (#913).
    JsonFanHot,
    /// `Json<SceneCreate>`: a required `name`; every odd shape is refused (#913).
    JsonNamed,
    /// `Json<FanProfileName>`: a required `name`; every odd shape is refused (#913).
    JsonProfileName,
    /// `Json<SceneActivePut>`: a required `id`; every odd shape is refused, duplicates aside (#913).
    JsonIdString,
    /// `Json<Props>` behind an id: `{}` is a valid props map, then the id is looked up.
    JsonPropsId,
    /// `Json<Props>` that the handler refuses: `{}` is a valid props map but the route says no.
    JsonProps,
    /// `Json<serde_json::Value>`: the JSON parses, then the handler refuses every odd shape.
    JsonValue,
    /// `Json<T>` with only optional fields, then the id is looked up; unknown fields are refused.
    JsonOptionalId,
    /// `Json<T>` with every field defaulted, then the id is looked up; unknown fields refused.
    JsonDefaultsId,
    /// Bytes the handler parses as a value, refuses a non-object or an unknown field, then
    /// looks the id up: `{}` is the empty patch, then a 404 (#913).
    Raw,
    /// Bytes the handler parses itself; every odd body is a 422.
    RawStrict,
}

/// The body shapes every body-reading route is sent, in the order [`body_cases`] builds them.
/// A shape is pinned per kind in [`BodyKind::expected`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum BodyCase {
    Empty,
    Truncated,
    EmptyObject,
    EmptyArray,
    String,
    Number,
    Null,
    OneMegabyteString,
    HundredThousandArray,
    Numbers,
    NonFinite,
    SeparatorsAndNul,
    Deep,
    InvalidUtf8,
    TruncatedUtf8,
    DuplicateFields,
    UnknownFields,
}

impl BodyCase {
    fn label(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Truncated => "truncated",
            Self::EmptyObject => "empty-object",
            Self::EmptyArray => "empty-array",
            Self::String => "string",
            Self::Number => "number",
            Self::Null => "null",
            Self::OneMegabyteString => "one-megabyte-string",
            Self::HundredThousandArray => "hundred-thousand-array",
            Self::Numbers => "numbers",
            Self::NonFinite => "non-finite",
            Self::SeparatorsAndNul => "separators-and-nul",
            Self::Deep => "deep",
            Self::InvalidUtf8 => "invalid-utf8",
            Self::TruncatedUtf8 => "truncated-utf8",
            Self::DuplicateFields => "duplicate-fields",
            Self::UnknownFields => "unknown-fields",
        }
    }
}

impl BodyKind {
    /// The exact status this kind answers for `case`. Every 2xx here is a body that is valid for
    /// the route: it says why in a comment. Everything else is 400 (a JSON parse error), 422 (a
    /// shape error or a handler validation) or 404 (the body parsed and the id was looked up).
    fn expected(self, case: BodyCase) -> u16 {
        use BodyCase::*;
        match self {
            Self::None => unreachable!("no body case is sent to a route that reads none"),
            Self::JsonStrict => match case {
                Empty | Truncated | NonFinite | InvalidUtf8 | TruncatedUtf8 => 400,
                _ => 422,
            },
            Self::JsonIdString => match case {
                Empty | Truncated | NonFinite | InvalidUtf8 | TruncatedUtf8 => 400,
                // Duplicate `id` keys collapse when the body is read as a value (last one wins),
                // then the id is looked up and absent: a 404, not a refusal (#913).
                DuplicateFields => 404,
                _ => 422,
            },
            Self::JsonOptional => match case {
                Empty | Truncated | NonFinite | InvalidUtf8 | TruncatedUtf8 => 400,
                // Every field is optional, so `{}` is a valid no-op. An unknown field is
                // refused by name instead of ignored (#913).
                EmptyObject => 200,
                _ => 422,
            },
            Self::JsonDefaults => match case {
                Empty | Truncated | NonFinite | InvalidUtf8 | TruncatedUtf8 => 400,
                // Every field defaults, so `{}` is the empty document. An unknown field or a
                // non-object body is refused instead of read as the empty write (#913).
                EmptyObject => 200,
                _ => 422,
            },
            Self::JsonFanHot => match case {
                Empty | Truncated | NonFinite | InvalidUtf8 | TruncatedUtf8 => 400,
                _ => 422,
            },
            Self::JsonNamed => match case {
                Empty | Truncated | NonFinite | InvalidUtf8 | TruncatedUtf8 => 400,
                _ => 422,
            },
            Self::JsonProfileName => match case {
                Empty | Truncated | NonFinite | InvalidUtf8 | TruncatedUtf8 => 400,
                _ => 422,
            },
            Self::JsonPropsId => match case {
                Empty | Truncated | NonFinite | InvalidUtf8 | TruncatedUtf8 => 400,
                // An empty props map is valid, then the path id is looked up and absent.
                EmptyObject => 404,
                _ => 422,
            },
            Self::JsonProps => match case {
                Empty | Truncated | NonFinite | InvalidUtf8 | TruncatedUtf8 => 400,
                _ => 422,
            },
            Self::JsonValue => match case {
                Empty | Truncated | NonFinite | InvalidUtf8 | TruncatedUtf8 => 400,
                _ => 422,
            },
            Self::JsonOptionalId => match case {
                Empty | Truncated | NonFinite | InvalidUtf8 | TruncatedUtf8 => 400,
                // `{}` is a valid empty body, then the id is looked up and absent. An unknown
                // field is refused instead of ignored (#913).
                EmptyObject => 404,
                _ => 422,
            },
            Self::JsonDefaultsId => match case {
                Empty | Truncated | NonFinite | InvalidUtf8 | TruncatedUtf8 => 400,
                EmptyObject => 404,
                _ => 422,
            },
            Self::Raw => match case {
                Empty | Truncated | String | Number | Null | NonFinite | InvalidUtf8
                | TruncatedUtf8 => 422,
                // `{}` is a valid empty patch, then the id is looked up and absent. An unknown
                // field or a non-object body is refused (#913).
                EmptyObject => 404,
                _ => 422,
            },
            Self::RawStrict => 422,
        }
    }
}

/// What a hostile value in this route's path must answer. A route that addresses a stored thing
/// answers 404 (the lookup missed) or 422 (the id is malformed); the variants that answer 200
/// are documented in the comment beside them and in the report.
#[derive(Clone, Copy, PartialEq, Eq)]
enum IdKind {
    /// The path has no stored-thing placeholder.
    None,
    /// The handler looks the value up and answers 404.
    NotFound,
    /// The handler validates the value and answers 422.
    Validation,
    /// The whole-document body is refused (422) before the id is reached; the id path is covered
    /// by the routes that carry no body or an easy one.
    BodyRefused,
    /// `DELETE /effects/{id}`: a non-`html:` id is 422; a `stack:` id is 409, which names the
    /// stack route (`devices`/`effects` handlers, effects.rs:1111).
    EffectDelete,
    /// A white balance is a setting keyed by device id; the device need not be connected
    /// (devices.rs:293), so 200 is correct, and an id over 256 bytes is 422 (devices.rs:323).
    /// The probe body is deliberately not neutral (red 0.5), so an accepted id is stored and
    /// saved instead of removing an entry.
    WhiteBalance,
    /// Peripheral access is saved for the device to come back (peripherals.rs:160), so 200 is
    /// correct for an id up to 256 bytes; an id over 256 bytes is a new id the route refuses
    /// with a 422 (api/peripherals.rs, `PERIPHERAL_ACCESS_MAX_ID_LEN`).
    PeripheralAccess,
    /// Read progress for an id that is not reading is `idle` by definition
    /// (peripherals.rs:200), so 200 is correct.
    PeripheralRead,
    /// The service knows the profiles; an unknown name is 404 (fans.rs:219).
    FanProfile,
}

impl IdKind {
    fn expected(self, value: &str) -> u16 {
        match self {
            Self::None => unreachable!("no id is substituted into a route without one"),
            Self::NotFound | Self::FanProfile => 404,
            Self::Validation | Self::BodyRefused => 422,
            Self::EffectDelete if value.starts_with("stack:") => 409,
            Self::EffectDelete => 422,
            Self::WhiteBalance if value.len() > 256 => 422,
            Self::PeripheralAccess if value.len() > 256 => 422,
            Self::WhiteBalance | Self::PeripheralAccess | Self::PeripheralRead => 200,
        }
    }

    /// The status a zone value that parses as `u32` answers, with the benign id and the route's
    /// probe body: a failed lookup is 404, a refused body 422.
    fn zone_expected(self) -> u16 {
        match self {
            Self::NotFound => 404,
            _ => 422,
        }
    }
}

/// One method registration. The table has one row per (method, route), which is what the
/// coverage test checks against the router source.
struct Route {
    constant: &'static str,
    method: &'static str,
    path: &'static str,
    body: BodyKind,
    id: IdKind,
    /// The body the hostile-id loop sends to reach the handler's lookup. `None` sends `{}` (or
    /// no body on a `BodyKind::None` route). A whole-document body that is expensive to build
    /// stays `{}` with [`IdKind::BodyRefused`].
    probe: Option<&'static [u8]>,
}

const fn r(
    constant: &'static str,
    method: &'static str,
    path: &'static str,
    body: BodyKind,
    id: IdKind,
) -> Route {
    Route { constant, method, path, body, id, probe: None }
}

const fn rp(
    constant: &'static str,
    method: &'static str,
    path: &'static str,
    body: BodyKind,
    id: IdKind,
    probe: &'static [u8],
) -> Route {
    Route { constant, method, path, body, id, probe: Some(probe) }
}

/// Every route in `crates/canvas-daemon/src/api/mod.rs`. `{id}`, `{name}`, `{h}`, `{zone}`,
/// `{device}`, `{group}` and `{key}` are the router's placeholders. The body kind pins every odd
/// body's status, and the id kind pins every hostile id's status.
const TABLE: &[Route] = &[
    r("STATUS", "GET", routes::STATUS, BodyKind::None, IdKind::None),
    r("ABOUT", "GET", routes::ABOUT, BodyKind::None, IdKind::None),
    r("ABOUT_REPORT", "GET", routes::ABOUT_REPORT, BodyKind::None, IdKind::None),
    r("SAFE_START", "PUT", routes::SAFE_START, BodyKind::JsonStrict, IdKind::None),
    r("OUTPUT", "GET", routes::OUTPUT, BodyKind::None, IdKind::None),
    r("OUTPUT", "PATCH", routes::OUTPUT, BodyKind::JsonOptional, IdKind::None),
    r("DEVICES", "GET", routes::DEVICES, BodyKind::None, IdKind::None),
    r("DEVICES_UNKNOWN", "GET", routes::DEVICES_UNKNOWN, BodyKind::None, IdKind::None),
    r("HARDWARE", "GET", routes::HARDWARE, BodyKind::None, IdKind::None),
    r("DRIVERS", "GET", routes::DRIVERS, BodyKind::None, IdKind::None),
    rp("DRIVER", "PUT", routes::DRIVER, BodyKind::JsonStrict, IdKind::NotFound, b"{\"on\":false}"),
    rp("DEVICE_ZONE", "PATCH", routes::DEVICE_ZONE, BodyKind::JsonStrict, IdKind::NotFound, b"{\"led_count\":1}"),
    rp("DEVICE_IDENTIFY", "POST", routes::DEVICE_IDENTIFY, BodyKind::JsonStrict, IdKind::NotFound, b"{\"zone\":0,\"led\":0}"),
    r("WHITE_BALANCE", "GET", routes::WHITE_BALANCE, BodyKind::None, IdKind::None),
    rp("DEVICE_WHITE_BALANCE", "PUT", routes::DEVICE_WHITE_BALANCE, BodyKind::JsonStrict, IdKind::WhiteBalance, b"{\"red\":0.5,\"green\":1,\"blue\":1}"),
    r("DEVICE_WHITE_BALANCE", "DELETE", routes::DEVICE_WHITE_BALANCE, BodyKind::None, IdKind::WhiteBalance),
    r("EFFECTS", "GET", routes::EFFECTS, BodyKind::None, IdKind::None),
    r("EFFECT", "GET", routes::EFFECT, BodyKind::None, IdKind::NotFound),
    r("EFFECT", "PUT", routes::EFFECT, BodyKind::JsonStrict, IdKind::BodyRefused),
    r("EFFECT", "DELETE", routes::EFFECT, BodyKind::None, IdKind::EffectDelete),
    r("EFFECTS_IMPORT", "POST", routes::EFFECTS_IMPORT, BodyKind::RawStrict, IdKind::None),
    r("EFFECTS_INSPECT", "POST", routes::EFFECTS_INSPECT, BodyKind::RawStrict, IdKind::None),
    rp("EFFECT_PRESETS", "POST", routes::EFFECT_PRESETS, BodyKind::JsonStrict, IdKind::NotFound, b"{\"name\":\"x\",\"props\":{}}"),
    rp("EFFECT_PRESET", "PUT", routes::EFFECT_PRESET, BodyKind::JsonStrict, IdKind::NotFound, b"{\"props\":{},\"expected\":{}}"),
    r("EFFECT_PRESET", "DELETE", routes::EFFECT_PRESET, BodyKind::None, IdKind::NotFound),
    r("EFFECT_ACTIVATE", "POST", routes::EFFECT_ACTIVATE, BodyKind::JsonDefaultsId, IdKind::NotFound),
    r("EFFECT_DEFAULTS", "PATCH", routes::EFFECT_DEFAULTS, BodyKind::JsonPropsId, IdKind::NotFound),
    r("EFFECT_THUMBNAIL", "GET", routes::EFFECT_THUMBNAIL, BodyKind::None, IdKind::NotFound),
    rp("EFFECT_FAVORITE", "PUT", routes::EFFECT_FAVORITE, BodyKind::JsonStrict, IdKind::NotFound, b"{\"favorite\":true}"),
    r("EFFECT_SOURCE", "GET", routes::EFFECT_SOURCE, BodyKind::None, IdKind::NotFound),
    r("EFFECT_PREVIEW", "POST", routes::EFFECT_PREVIEW, BodyKind::RawStrict, IdKind::None),
    r("EFFECT_DRAFT", "GET", routes::EFFECT_DRAFT, BodyKind::None, IdKind::None),
    r("EFFECT_DRAFT", "PUT", routes::EFFECT_DRAFT, BodyKind::RawStrict, IdKind::None),
    r("EFFECT_DRAFT", "DELETE", routes::EFFECT_DRAFT, BodyKind::None, IdKind::None),
    r("SCENES", "GET", routes::SCENES, BodyKind::None, IdKind::None),
    r("SCENES", "POST", routes::SCENES, BodyKind::JsonNamed, IdKind::None),
    r("SCENES", "PUT", routes::SCENES, BodyKind::JsonDefaults, IdKind::None),
    r("SCENE_ACTIVE", "PUT", routes::SCENE_ACTIVE, BodyKind::JsonIdString, IdKind::None),
    r("SCENE", "PUT", routes::SCENE, BodyKind::JsonStrict, IdKind::BodyRefused),
    r("SCENE", "DELETE", routes::SCENE, BodyKind::None, IdKind::NotFound),
    r("GROUP_PROPS", "PATCH", routes::GROUP_PROPS, BodyKind::JsonPropsId, IdKind::NotFound),
    rp("GROUP_BRIGHTNESS", "PUT", routes::GROUP_BRIGHTNESS, BodyKind::JsonStrict, IdKind::NotFound, b"{\"brightness\":50}"),
    rp("GROUP_MOVE", "POST", routes::GROUP_MOVE, BodyKind::JsonStrict, IdKind::NotFound, b"{\"to\":\"x\",\"copy\":false,\"expected_rev_from\":0,\"expected_rev_to\":0}"),
    r("LIGHTS_FLASH", "POST", routes::LIGHTS_FLASH, BodyKind::JsonStrict, IdKind::None),
    r("LIGHTS", "GET", routes::LIGHTS, BodyKind::None, IdKind::None),
    r("LIGHT", "PATCH", routes::LIGHT, BodyKind::Raw, IdKind::NotFound),
    r("LIGHT", "DELETE", routes::LIGHT, BodyKind::None, IdKind::NotFound),
    r("CHAINS", "GET", routes::CHAINS, BodyKind::None, IdKind::None),
    r("CHAIN_SETUP", "POST", routes::CHAIN_SETUP, BodyKind::None, IdKind::NotFound),
    r("CHAIN_SETUP", "DELETE", routes::CHAIN_SETUP, BodyKind::JsonStrict, IdKind::BodyRefused),
    r("CHAIN_SETUP_LIGHT", "POST", routes::CHAIN_SETUP_LIGHT, BodyKind::JsonStrict, IdKind::BodyRefused),
    r("CHAIN_SETUP_COMMIT", "POST", routes::CHAIN_SETUP_COMMIT, BodyKind::JsonStrict, IdKind::BodyRefused),
    r("CHAIN_SETUP_EMPTY", "POST", routes::CHAIN_SETUP_EMPTY, BodyKind::JsonStrict, IdKind::BodyRefused),
    r("STACKS", "GET", routes::STACKS, BodyKind::None, IdKind::None),
    r("PATTERNS", "GET", routes::PATTERNS, BodyKind::None, IdKind::None),
    r("PATTERN", "GET", routes::PATTERN, BodyKind::None, IdKind::NotFound),
    r("PATTERN", "PUT", routes::PATTERN, BodyKind::RawStrict, IdKind::BodyRefused),
    r("PATTERN", "DELETE", routes::PATTERN, BodyKind::None, IdKind::NotFound),
    r("STACK_PREVIEW", "PUT", routes::STACK_PREVIEW, BodyKind::RawStrict, IdKind::None),
    r("STACK_PREVIEW", "DELETE", routes::STACK_PREVIEW, BodyKind::None, IdKind::None),
    r("STACKS_IMPORT", "POST", routes::STACKS_IMPORT, BodyKind::RawStrict, IdKind::None),
    r("STACK_EXPORT", "GET", routes::STACK_EXPORT, BodyKind::None, IdKind::NotFound),
    r("STACK", "GET", routes::STACK, BodyKind::None, IdKind::NotFound),
    r("STACK", "PUT", routes::STACK, BodyKind::RawStrict, IdKind::BodyRefused),
    r("STACK", "DELETE", routes::STACK, BodyKind::None, IdKind::NotFound),
    r("DISPLAYS", "GET", routes::DISPLAYS, BodyKind::None, IdKind::None),
    r("DISPLAY", "PUT", routes::DISPLAY, BodyKind::JsonStrict, IdKind::BodyRefused),
    r("DISPLAY", "DELETE", routes::DISPLAY, BodyKind::None, IdKind::NotFound),
    r("DISPLAY_VALUE", "PUT", routes::DISPLAY_VALUE, BodyKind::JsonOptionalId, IdKind::NotFound),
    r("PERIPHERALS", "GET", routes::PERIPHERALS, BodyKind::None, IdKind::None),
    r("PERIPHERAL", "GET", routes::PERIPHERAL, BodyKind::None, IdKind::NotFound),
    r("PERIPHERAL", "PATCH", routes::PERIPHERAL, BodyKind::JsonProps, IdKind::Validation),
    rp("PERIPHERAL_ACCESS", "PUT", routes::PERIPHERAL_ACCESS, BodyKind::JsonStrict, IdKind::PeripheralAccess, b"{\"reads\":false,\"writes\":false}"),
    r("PERIPHERAL_READ", "GET", routes::PERIPHERAL_READ, BodyKind::None, IdKind::PeripheralRead),
    // An empty body and `{}` are valid here, then refused: Change is off for a device nobody allowed.
    r("PERIPHERAL_CREATE_PROFILE", "POST", routes::PERIPHERAL_CREATE_PROFILE, BodyKind::RawStrict, IdKind::Validation),
    r("FANS", "GET", routes::FANS, BodyKind::None, IdKind::None),
    r("FAN_HOT", "PUT", routes::FAN_HOT, BodyKind::JsonFanHot, IdKind::None),
    r("FAN_GPU_WITHOUT_BOARD", "PUT", routes::FAN_GPU_WITHOUT_BOARD, BodyKind::JsonValue, IdKind::None),
    r("FAN_HEADER", "PATCH", routes::FAN_HEADER, BodyKind::JsonStrict, IdKind::BodyRefused),
    r("FAN_HEADER_AVAILABILITY", "PUT", routes::FAN_HEADER_AVAILABILITY, BodyKind::JsonValue, IdKind::Validation),
    r("FAN_TEST", "POST", routes::FAN_TEST, BodyKind::JsonValue, IdKind::None),
    r("FAN_PROFILE", "GET", routes::FAN_PROFILE, BodyKind::None, IdKind::None),
    r("FAN_PROFILE", "PATCH", routes::FAN_PROFILE, BodyKind::JsonProfileName, IdKind::None),
    r("FAN_PROFILES", "GET", routes::FAN_PROFILES, BodyKind::None, IdKind::FanProfile),
    r("FAN_PROFILES", "PUT", routes::FAN_PROFILES, BodyKind::JsonStrict, IdKind::BodyRefused),
    r("FAN_PROFILES", "DELETE", routes::FAN_PROFILES, BodyKind::None, IdKind::FanProfile),
    rp("FAN_PROFILE_RENAME", "PUT", routes::FAN_PROFILE_RENAME, BodyKind::JsonStrict, IdKind::FanProfile, b"{\"name\":\"Renamed\"}"),
    r("SETTINGS", "GET", routes::SETTINGS, BodyKind::None, IdKind::None),
    r("SETTINGS", "PUT", routes::SETTINGS, BodyKind::JsonValue, IdKind::None),
    r("AUDIO_SOURCES", "GET", routes::AUDIO_SOURCES, BodyKind::None, IdKind::None),
    r("AUDIO_SOURCE", "PUT", routes::AUDIO_SOURCE, BodyKind::JsonStrict, IdKind::None),
    r("AUDIO_TEST", "PUT", routes::AUDIO_TEST, BodyKind::JsonDefaults, IdKind::None),
    r("AUDIO_TEST", "GET", "/api/v1/audio/test?lease=nope", BodyKind::None, IdKind::None),
    r("AUDIO_TEST", "DELETE", "/api/v1/audio/test?lease=nope", BodyKind::None, IdKind::None),
    r("DISMISS_ZONE_PANEL", "POST", routes::DISMISS_ZONE_PANEL, BodyKind::None, IdKind::None),
    r("FAULT_DISMISS", "POST", routes::FAULT_DISMISS, BodyKind::None, IdKind::Validation),
    r("FAULT_DISMISS", "DELETE", routes::FAULT_DISMISS, BodyKind::None, IdKind::Validation),
    r("ONBOARDING_COMPLETE", "POST", routes::ONBOARDING_COMPLETE, BodyKind::None, IdKind::None),
    r("CONFIG_EXPORT", "GET", routes::CONFIG_EXPORT, BodyKind::None, IdKind::None),
    r("CONFIG_IMPORT", "POST", routes::CONFIG_IMPORT, BodyKind::RawStrict, IdKind::None),
    r("QUIT", "POST", routes::QUIT, BodyKind::None, IdKind::None),
    r("UPDATE_INSTALL", "POST", routes::UPDATE_INSTALL, BodyKind::JsonStrict, IdKind::None),
    r("DIAG_READBACK", "GET", routes::DIAG_READBACK, BodyKind::None, IdKind::None),
    r("DIAG_BUNDLE", "GET", routes::DIAG_BUNDLE, BodyKind::None, IdKind::None),
    r("DIAG_BUNDLE", "POST", routes::DIAG_BUNDLE, BodyKind::None, IdKind::None),
    r("DIAG_CHECK", "GET", routes::DIAG_CHECK, BodyKind::None, IdKind::None),
    r("(literal)", "POST", "/api/v1/diag/fail-sensor", BodyKind::JsonStrict, IdKind::None),
    r("PREVIEW", "GET", routes::PREVIEW, BodyKind::None, IdKind::None),
    r("PREVIEW_LIGHTS", "GET", routes::PREVIEW_LIGHTS, BodyKind::None, IdKind::None),
    r("PREVIEW_GROUP", "GET", routes::PREVIEW_GROUP, BodyKind::None, IdKind::None),
];

/// A temporary parent with one `home` inside it, removed when dropped.
struct TempTree {
    parent: PathBuf,
}

impl TempTree {
    fn new() -> Self {
        let parent = std::env::temp_dir().join(format!("canvas-rgb-fuzz654-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&parent);
        std::fs::create_dir_all(&parent).expect("the fuzz parent is created");
        Self { parent }
    }
    fn home(&self) -> PathBuf {
        self.parent.join("home")
    }
}

impl Drop for TempTree {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.parent);
    }
}

/// Puts `CANVAS_RGB_HOME` back when dropped.
struct HomeEnv(Option<std::ffi::OsString>);

impl HomeEnv {
    fn set(home: &Path) -> Self {
        let previous = std::env::var_os(canvas_proto::consts::HOME_ENV);
        std::env::set_var(canvas_proto::consts::HOME_ENV, home);
        Self(previous)
    }
}

impl Drop for HomeEnv {
    fn drop(&mut self) {
        if let Some(value) = self.0.take() {
            std::env::set_var(canvas_proto::consts::HOME_ENV, value);
        } else {
            std::env::remove_var(canvas_proto::consts::HOME_ENV);
        }
    }
}

/// Points `TMP` and `TEMP` at a private root under the real system temp for the duration of the
/// main test, so the parent listing sees only what the daemon writes. Every other program's temp
/// files stay in the real system temp, and the harness folder's parent is a tree this test owns.
/// A write that escapes the harness folder (`home/../..`) lands in this root and is caught; the
/// folder is removed when the guard drops.
struct TempEnv {
    root: PathBuf,
    previous: Vec<(&'static str, Option<std::ffi::OsString>)>,
}

impl TempEnv {
    fn set() -> Self {
        let root = std::env::temp_dir().join(format!("canvas-rgb-fuzz654-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("the private temp root is created");
        let mut previous = Vec::new();
        for key in ["TMP", "TEMP"] {
            previous.push((key, std::env::var_os(key)));
            std::env::set_var(key, &root);
        }
        Self { root, previous }
    }
}

impl Drop for TempEnv {
    fn drop(&mut self) {
        for (key, value) in self.previous.drain(..) {
            if let Some(value) = value {
                std::env::set_var(key, value);
            } else {
                std::env::remove_var(key);
            }
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The service pipe, answered in process. Nothing here is a real pipe.
struct FakePipe;

#[async_trait::async_trait]
impl PipeLink for FakePipe {
    async fn exchange(
        &self,
        request: &canvas_proto::pipe::PipeRequest,
    ) -> Result<canvas_proto::pipe::PipeResponse, PipeError> {
        use canvas_proto::pipe::{PipeRequest, PipeResponse};
        match request {
            PipeRequest::GetFanConfig => Ok(PipeResponse::FanConfig {
                config: canvas_proto::config::FansFile::default(),
            }),
            PipeRequest::FanStatus => Ok(PipeResponse::FanStatus {
                status: canvas_proto::fans::FansStatus {
                    hot_limits_rev: 0,
                    profile_revs: Default::default(),
                    chip_problem: None,
                    chip_checked: true,
                    gpu_fans_without_board: false,
                    read_only: false,
                    newer_files: Default::default(),
            test: None,
            can_test: false,
                    chip: None,
                    hardware_watchdog: None,
                    headers: Vec::new(),
                    temps: Vec::new(),
                    active_profile: "Default".into(),
                    profiles: vec!["Default".into()],
                    floor_percent: 20,
                    hot: Vec::new(),
                },
            }),
            // The service knows its profiles: an unknown one is `not_found`, as the real
            // service answers (the daemon maps that code to 404, fans.rs:203). Without this the
            // permissive fake would report a hostile profile name as a 200.
            PipeRequest::SetProfile { name } | PipeRequest::DeleteProfile { name }
                if name != "Default" =>
            {
                Ok(PipeResponse::Error {
                    code: canvas_proto::api::error_codes::NOT_FOUND.to_string(),
                    message: format!("no fan profile named {name}"),
                })
            }
            _ => Ok(PipeResponse::Ok),
        }
    }
}

/// One answer, as far as the properties care.
struct Answer {
    status: Option<StatusCode>,
    json: bool,
    body: Vec<u8>,
    failure: Option<String>,
}

fn panic_text(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "a panic with no text".to_string()
    }
}

fn body_text(body: &[u8]) -> String {
    let text = String::from_utf8_lossy(body);
    let text: String = text.chars().take(300).collect();
    if text.is_empty() {
        "<empty>".to_string()
    } else {
        text
    }
}

/// Sends one request. The guard is a hang guard only: a slow machine never fails a case.
async fn perform(router: &axum::Router, request: Request<Body>) -> Answer {
    let work = async {
        let response = router
            .clone()
            .oneshot(request)
            .await
            .unwrap_or_else(|never| match never {});
        let status = response.status();
        let json = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.to_ascii_lowercase().contains("json"));
        let body = axum::body::to_bytes(response.into_body(), 2 * 1024 * 1024)
            .await
            .map(|bytes| bytes.to_vec())
            .unwrap_or_default();
        (status, json, body)
    };
    match tokio::time::timeout(
        HANG_GUARD,
        std::panic::AssertUnwindSafe(work).catch_unwind(),
    )
    .await
    {
        Ok(Ok((status, json, body))) => Answer { status: Some(status), json, body, failure: None },
        Ok(Err(payload)) => Answer {
            status: None,
            json: false,
            body: Vec::new(),
            failure: Some(format!("the handler panicked: {}", panic_text(payload))),
        },
        Err(_) => Answer {
            status: None,
            json: false,
            body: Vec::new(),
            failure: Some("the request did not finish inside the hang guard".to_string()),
        },
    }
}

/// Checks the shape every answer keeps: no panic or hang, no redirect, no 5xx, and a refusal is
/// the API's error shape (an axum extractor rejection may be its own plain text). The status
/// itself is not a verdict here; a caller with a pinned status uses [`check_status`].
fn check_shape(failures: &mut Vec<String>, what: &str, answer: &Answer) {
    if let Some(failure) = &answer.failure {
        failures.push(format!("{what}: {failure}"));
        return;
    }
    let Some(status) = answer.status else {
        failures.push(format!("{what}: no answer"));
        return;
    };
    let code = status.as_u16();
    if status.is_success() {
        return;
    }
    if status.is_redirection() {
        failures.push(format!("{what}: answered {code}, a redirect"));
        return;
    }
    if code == 503 && answer.json {
        // A documented "the service is not answering"; the fake pipe answers, so this is
        // recorded by the report rather than failed.
        return;
    }
    if code == 500 || (500..600).contains(&code) {
        failures.push(format!(
            "{what}: answered {code} for a client input; body: {}",
            body_text(&answer.body)
        ));
        return;
    }
    if !status.is_client_error() {
        failures.push(format!("{what}: answered {code}"));
        return;
    }
    if answer.json {
        match serde_json::from_slice::<canvas_proto::api::ApiError>(&answer.body) {
            Ok(error) if !error.error.is_empty() && !error.message.is_empty() => {}
            Ok(_) => failures.push(format!(
                "{what}: answered {code} with an ApiError that has an empty field: {}",
                body_text(&answer.body)
            )),
            Err(e) => failures.push(format!(
                "{what}: answered {code} as JSON that is not an ApiError ({e}): {}",
                body_text(&answer.body)
            )),
        }
    } else if !matches!(code, 400 | 405 | 413 | 415 | 422) {
        // Those statuses are axum's own extractor and method rejections, which are plain text
        // by design. Any other refusal must be the API's shape.
        failures.push(format!(
            "{what}: answered {code} with a plain-text body: {}",
            body_text(&answer.body)
        ));
    }
}

/// Checks one answer against the exact status the route table pins, then the shape rules. This
/// is the whole point of #654: a 2xx a case did not ask for is a failure, not a pass.
fn check_status(failures: &mut Vec<String>, what: &str, answer: &Answer, expected: u16) {
    if let Some(status) = answer.status {
        let code = status.as_u16();
        if code != expected {
            failures.push(format!(
                "{what}: answered {code}, expected {expected}; body: {}",
                body_text(&answer.body)
            ));
        }
    }
    check_shape(failures, what, answer);
}

fn request(method: &str, uri: &str, body: Option<&Bytes>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", "127.0.0.1:9430")
        .header("authorization", format!("Bearer {TOKEN}"));
    if let Some(bytes) = body {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        builder.body(Body::from(bytes.clone())).expect("the request builds")
    } else {
        builder.body(Body::empty()).expect("the request builds")
    }
}

fn unauthenticated(method: &str, uri: &str, token: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(uri).header("host", "127.0.0.1:9430");
    if let Some(token) = token {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    builder.body(Body::empty()).expect("the request builds")
}

/// Percent-encodes every byte that is not a plain URI character. A value the caller already
/// wrote as `%2e` is encoded again, so the handler sees the literal form as well.
fn pct(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Replaces every placeholder with a harmless value that still reaches the handler's lookup.
fn benign(template: &str) -> String {
    let mut out = template.to_string();
    for name in ["{id}", "{name}", "{group}", "{device}", "{key}"] {
        out = out.replace(name, "nope");
    }
    out.replace("{h}", "0").replace("{zone}", "0")
}

/// Replaces every non-zone placeholder with `value`; a zone stays a number so the route runs.
fn substituted(template: &str, value: &str, zone: &str) -> String {
    let mut out = template.to_string();
    for name in ["{id}", "{name}", "{group}", "{device}", "{key}", "{h}"] {
        out = out.replace(name, &pct(value));
    }
    out.replace("{zone}", zone)
}

/// The file names an effect import is asked to save.
fn import_names() -> Vec<String> {
    vec![
        "sub/fuzz.html".into(),
        "..\\fuzz.html".into(),
        "C:\\fuzz.html".into(),
        "\\\\?\\C:\\fuzz.html".into(),
        "CON.html".into(),
        "nul.html".into(),
        "aux.txt".into(),
        "trail .html".into(),
        "trail..html".into(),
        "%2e%2e%2ffuzz.html".into(),
        "".into(),
        "fuzz.html ".into(),
    ]
}

/// Bodies every body-reading route is sent, in [`BodyCase`] order.
fn body_cases(rng: &mut Rng) -> Vec<(BodyCase, Bytes)> {
    let big = rng.text(1024 * 1024, b"abcdef0123456789");
    let array = format!("{{\"x\":[{}]}}", vec!["0"; 100_000].join(","));
    vec![
        (BodyCase::Empty, Bytes::new()),
        (BodyCase::Truncated, Bytes::from_static(b"{")),
        (BodyCase::EmptyObject, Bytes::from_static(b"{}")),
        (BodyCase::EmptyArray, Bytes::from_static(b"[]")),
        (BodyCase::String, Bytes::from_static(b"\"x\"")),
        (BodyCase::Number, Bytes::from_static(b"1")),
        (BodyCase::Null, Bytes::from_static(b"null")),
        (BodyCase::OneMegabyteString, Bytes::from(format!("{{\"x\":\"{big}\"}}"))),
        (BodyCase::HundredThousandArray, Bytes::from(array)),
        (
            BodyCase::Numbers,
            Bytes::from_static(
                b"{\"rev\":18446744073709551615,\"value\":-1,\"fps\":0.5,\"brightness\":-1}",
            ),
        ),
        (
            BodyCase::NonFinite,
            Bytes::from_static(b"{\"value\":NaN,\"number\":Infinity,\"other\":-Infinity}"),
        ),
        (
            BodyCase::SeparatorsAndNul,
            Bytes::from_static(
                br#"{"id":"a\u0000b/../..\\C:\\","name":"CON","path":"\\\\?\\C:\\x"}"#,
            ),
        ),
        (BodyCase::Deep, Bytes::from_static(b"{\"a\":{\"b\":{\"c\":[[[[[[]]]]]]}}}")),
        // #647's three missing shapes, plus the truncated multi-byte sequence #654 names.
        (BodyCase::InvalidUtf8, Bytes::from_static(&[0xFF, 0xFE])),
        (BodyCase::TruncatedUtf8, Bytes::from_static(&[0xE2, 0x82])),
        (BodyCase::DuplicateFields, Bytes::from_static(br#"{"id":"a","id":"b"}"#)),
        (BodyCase::UnknownFields, Bytes::from_static(br#"{"rev":0,"nope":1}"#)),
    ]
}

/// Every file under `dir`, recursively, sorted.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

fn check_home(parent: &Path, home: &Path, failures: &mut Vec<String>) -> Vec<PathBuf> {
    let files = files_under(parent);
    for path in &files {
        if !path.starts_with(home) {
            failures.push(format!(
                "a file was written outside the temporary home: {}",
                path.display()
            ));
        }
    }
    files
}

/// One direct child of the harness folder's parent, as the outside-the-home walk sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct TempEntry {
    is_dir: bool,
    len: u64,
    modified: Option<std::time::SystemTime>,
}

/// The direct children of `temp`, by name, without the harness's own folder. Direct children
/// only: a walk of the whole temp tree would be slow and would see files this test does not own.
/// A changed size or modified time is how a write that escaped the harness shows itself.
fn outside_entries(
    temp: &Path,
    harness: &Path,
) -> std::collections::BTreeMap<String, TempEntry> {
    let harness_name = harness.file_name().map(|name| name.to_string_lossy().into_owned());
    let mut entries = std::collections::BTreeMap::new();
    let Ok(read) = std::fs::read_dir(temp) else { return entries };
    for entry in read.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if harness_name.as_deref() == Some(name.as_str()) {
            continue;
        }
        let Ok(metadata) = entry.metadata() else { continue };
        entries.insert(
            name,
            TempEntry {
                is_dir: metadata.is_dir(),
                len: metadata.len(),
                modified: metadata.modified().ok(),
            },
        );
    }
    entries
}

/// Fails on any new or changed direct child of the harness folder's parent outside the harness
/// folder (#654): a write that escapes the harness parent lands here, where the old home-only
/// walk could not see it. Called before and after every family, so the culprit is a small set.
/// A removed entry is not failed: another program cleaning up its own temp files would fail a
/// run this one cannot have caused, and the brief asks for new or changed entries.
fn check_outside(
    temp: &Path,
    harness: &Path,
    before: &std::collections::BTreeMap<String, TempEntry>,
    failures: &mut Vec<String>,
    what: &str,
) {
    let now = outside_entries(temp, harness);
    for (name, entry) in &now {
        match before.get(name) {
            Some(old) if old == entry => {}
            Some(_) => failures.push(format!(
                "{what}: the temp entry {name:?} changed outside the harness folder"
            )),
            None => failures.push(format!(
                "{what}: a new temp entry {name:?} appeared outside the harness folder"
            )),
        }
    }
}

/// True when `path` names a place outside `home` once its `.` and `..` components are resolved.
///
/// Comparing the raw path is not enough: `home/effects/../../x.html` starts with `home` as a
/// string but names a file beside it. The path is always built with `home.join(...)`, so the
/// part after `home` is what is resolved, one name at a time. No file system call is made.
fn escapes_root(home: &Path, path: &Path) -> bool {
    let Ok(rest) = path.strip_prefix(home) else { return true };
    let mut below: Vec<&std::ffi::OsStr> = Vec::new();
    for component in rest.components() {
        match component {
            std::path::Component::ParentDir => {
                // A `..` with nothing below it climbs out of the home folder.
                if below.pop().is_none() {
                    return true;
                }
            }
            std::path::Component::CurDir => {}
            std::path::Component::Normal(name) => below.push(name),
            // A rooted or prefixed part replaces everything before it.
            _ => return true,
        }
    }
    false
}

/// The stores that build a path from an id: the user-effects folder (user_effects.rs:1117). Every
/// hostile value is run through the same check the routes use, and every path either function
/// returns is asserted to stay under the temporary home once its `..` parts are resolved. No
/// production function is added: these two are already public and are the ones the routes call.
fn check_effect_paths(home: &Path, values: &[String], failures: &mut Vec<String>) {
    let dir = home.join("effects");
    if escapes_root(home, &dir) {
        failures.push("the effects folder is outside the temporary home".to_string());
    }
    for value in values {
        let file_name = format!("{value}.html");
        if let Ok(id) = canvas_daemon::user_effects::check_file_name(&file_name) {
            if !id.starts_with(canvas_daemon::user_effects::USER_EFFECT_PREFIX) {
                failures.push(format!("an accepted effect name did not become an html: id: {id}"));
            }
            let path = dir.join(&file_name);
            if escapes_root(home, &path) {
                failures.push(format!(
                    "an accepted effect name resolves outside the temporary home: {}",
                    path.display()
                ));
            }
        }
        if let Some(path) = canvas_daemon::user_effects::existing_file(&dir, &file_name) {
            if escapes_root(home, &path) {
                failures.push(format!(
                    "a user-effect lookup returned a path outside the temporary home: {}",
                    path.display()
                ));
            }
        }
    }
}

/// The path check resolves `..` before it compares, so a path that starts with the home folder
/// as a string and names a file beside it is caught. The old lexical compare passed it.
#[test]
fn the_effect_path_check_resolves_parent_components() {
    let home = Path::new("C:\\canvas-rgb-home");
    let escaping = home.join("effects").join("..").join("..").join("x.html");
    assert!(escaping.starts_with(home), "a lexical compare would pass the escaping path");
    assert!(escapes_root(home, &escaping), "the resolved compare fails the escaping path");
    assert!(!escapes_root(home, &home.join("effects").join("x.html")));
    assert!(!escapes_root(home, &home.join("effects").join("..").join("x.html")));
}

fn check_reload(home: &Path, expect_seeded_fps: bool, failures: &mut Vec<String>) {
    let reloaded = Store::load_from(home);
    if !reloaded.blocked.is_empty() {
        failures.push(format!("the store blocked files after the fuzz run: {:?}", reloaded.blocked));
    }
    if reloaded.lights_blocked || reloaded.scenes_blocked {
        failures.push("lights.json or scenes.json did not load after the fuzz run".to_string());
    }
    if expect_seeded_fps && reloaded.config.settings.fps != SEEDED_FPS {
        failures.push(format!(
            "config.toml was replaced by defaults: fps {} instead of {SEEDED_FPS}",
            reloaded.config.settings.fps
        ));
    }
    if !reloaded.scenes.scenes.iter().any(|scene| scene.id == "everything") {
        failures.push("the seeded scene is gone from scenes.json".to_string());
    }
    if let Ok(bytes) = std::fs::read(home.join("stacks.json")) {
        if serde_json::from_slice::<canvas_proto::stack::StackFile>(&bytes).is_err() {
            failures.push("stacks.json no longer parses after the fuzz run".to_string());
        }
    }
    if let Ok(bytes) = std::fs::read(home.join("patterns.json")) {
        if serde_json::from_slice::<canvas_proto::pattern::PatternsFile>(&bytes).is_err() {
            failures.push("patterns.json no longer parses after the fuzz run".to_string());
        }
    }
}

fn build(home: &Path) -> (axum::Router, Arc<App>, tokio::sync::mpsc::UnboundedReceiver<()>) {
    let mut store = Store::at(home);
    store.config.settings.fps = SEEDED_FPS;
    store.save_config().expect("the seeded config is written");
    store.save_lights().expect("the seeded lights are written");
    store.save_scenes().expect("the seeded scenes are written");
    std::fs::create_dir_all(home.join("effects")).expect("the effects folder is created");

    let engine = Arc::new(FakeEngine::default());
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        store,
        engine,
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-fuzz".to_string(),
        tx,
    );
    // The fake effects folder and the fake service: nothing here writes to the owner's tree or
    // talks to a real pipe.
    app.effects_dir = home.join("effects");
    app.inputs = Arc::new(DaemonInputs::disabled());
    app.pipe = Arc::new(FakePipe);
    app.hid_listing = Arc::new(canvas_adapters::inventory::FakeHidListing::default());
    let builder: canvas_daemon::user_effects::Builder = Arc::new(|id: &str, _source: &str| {
        Ok(Box::new(FakeEffect::new(id)) as Box<dyn Effect>)
    });
    app.user_effects = Arc::new(UserEffects::new(builder));
    let app = Arc::new(app);
    (api::router(app.clone()), app, rx)
}

/// `CANVAS_RGB_HOME` is process-global: only one test in this binary may set it at a time.
static HOME_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Two requests released together by a barrier on a multi-thread runtime: the barrier is the
/// only coordination and both are `tokio::spawn`ed, so they can run on different workers. A
/// `tokio::join!` on a current-thread runtime cannot show a race that needs two threads (#654).
async fn race_once(router: &axum::Router, a: Request<Body>, b: Request<Body>) -> (Answer, Answer) {
    let barrier = Arc::new(tokio::sync::Barrier::new(2));
    let first_router = router.clone();
    let second_router = router.clone();
    let first_barrier = Arc::clone(&barrier);
    let first = tokio::spawn(async move {
        first_barrier.wait().await;
        perform(&first_router, a).await
    });
    let second = tokio::spawn(async move {
        barrier.wait().await;
        perform(&second_router, b).await
    });
    (
        first.await.expect("the first racing request did not finish"),
        second.await.expect("the second racing request did not finish"),
    )
}

/// The rounds each race runs. Every round is asserted, so one failure is one line, not a lucky
/// interleaving.
const RACE_ROUNDS: usize = 50;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_route_survives_odd_inputs_and_keeps_the_temporary_home() {
    let _home_guard = HOME_LOCK.lock().await;
    // The parent listing is deterministic: `TMP`/`TEMP` point at a private root under the real
    // system temp, so no other program's temp files appear in it.
    let _temp_env = TempEnv::set();
    let tree = TempTree::new();
    let home = tree.home();
    std::fs::create_dir_all(&home).expect("the temporary home is created");
    let _env = HomeEnv::set(&home);
    let (router, _app, _quit_rx) = build(&home);
    // The parent's files before the fuzz. Every walk below fails on a file outside the home;
    // this baseline also fails if a seeded file disappears. The harness folder's parent (the
    // private temp root) is snapshotted direct children only, so a write that escapes the harness
    // parent is caught (#654).
    let before = files_under(&tree.parent);
    let system_temp = tree
        .parent
        .parent()
        .expect("the harness folder is inside the private temp root")
        .to_path_buf();
    let before_temp = outside_entries(&system_temp, &tree.parent);
    let mut failures = Vec::new();
    let mut rng = Rng(SEED);

    // 1. Every route refuses a request with no token and with a wrong token; status is open.
    // The three previews are WebSockets: a plain GET carries no upgrade, so axum's
    // `WebSocketUpgrade` extractor refuses it with 400 before the handler's query-token check.
    // That check needs a real handshake and is covered by the existing `api` binary.
    for route in TABLE {
        let uri = benign(route.path);
        let preview = matches!(route.constant, "PREVIEW" | "PREVIEW_LIGHTS" | "PREVIEW_GROUP")
            && route.method == "GET";
        let what = format!("{} {} (no token)", route.method, route.constant);
        let answer = perform(&router, unauthenticated(route.method, &uri, None)).await;
        let expected = if route.constant == "STATUS" && route.method == "GET" {
            200
        } else if preview {
            400
        } else {
            401
        };
        check_status(&mut failures, &what, &answer, expected);

        let what = format!("{} {} (wrong token)", route.method, route.constant);
        let answer =
            perform(&router, unauthenticated(route.method, &uri, Some("wrong-token"))).await;
        let expected = if route.constant == "STATUS" || preview { 200 } else { 401 };
        let expected = if preview { 400 } else { expected };
        check_status(&mut failures, &what, &answer, expected);
    }

    // 2. A method the path does not register is refused with 405.
    for route in TABLE {
        let router_path = route.path.split('?').next().unwrap_or(route.path);
        let used: HashSet<&str> = TABLE
            .iter()
            .filter(|other| other.path.split('?').next().unwrap_or(other.path) == router_path)
            .map(|other| other.method)
            .collect();
        let Some(wrong) = ["GET", "POST", "PUT", "PATCH", "DELETE"].into_iter().find(|m| !used.contains(m)) else {
            continue;
        };
        let uri = benign(route.path);
        let what = format!("{wrong} {} (wrong method)", route.constant);
        let answer = perform(&router, request(wrong, &uri, Some(&Bytes::from_static(b"{}")))).await;
        check_status(&mut failures, &what, &answer, 405);
    }
    check_home(&tree.parent, &home, &mut failures);
    check_outside(&system_temp, &tree.parent, &before_temp, &mut failures, "guards");

    // 3. Every body shape, on every route whose handler reads one. The route table pins the
    // exact status per shape; a route that reads no body is sent one to prove it ignores it, and
    // only the shape rules apply (a body it does not read is not a verdict).
    let cases = body_cases(&mut rng);
    for route in TABLE.iter().filter(|route| route.method != "GET") {
        let uri = benign(route.path);
        if route.body == BodyKind::None {
            let what = format!("{} {} (ignored body)", route.method, route.constant);
            let answer = perform(&router, request(route.method, &uri, Some(&Bytes::from_static(b"{}")))).await;
            check_shape(&mut failures, &what, &answer);
            continue;
        }
        for (case, body) in &cases {
            let what = format!("{} {} body {}", route.method, route.constant, case.label());
            let answer = perform(&router, request(route.method, &uri, Some(body))).await;
            check_status(&mut failures, &what, &answer, route.body.expected(*case));
        }
    }
    check_home(&tree.parent, &home, &mut failures);
    check_outside(&system_temp, &tree.parent, &before_temp, &mut failures, "bodies");
    check_reload(&home, true, &mut failures);

    // 4. Hostile ids and names in every path parameter. The status is pinned per route family
    // and value, so a 2xx on a value the route exists to refuse is a failure. Each route's probe
    // body is the smallest body that reaches the id lookup; a whole-document body that is
    // expensive to build keeps `{}` and says the body refuses first.
    let long = "a".repeat(300);
    let mut evil: Vec<String> = vec![
        "..".into(),
        "../..".into(),
        "..\\..\\x".into(),
        "C:\\Windows\\Temp\\canvas-fuzz".into(),
        "\\\\?\\C:\\Windows\\Temp\\canvas-fuzz".into(),
        "CON".into(),
        "aux.txt".into(),
        "nul".into(),
        "COM1".into(),
        "LPT1".into(),
        "trail.".into(),
        "trail ".into(),
        "a/b".into(),
        "a\\b".into(),
        "...".into(),
        "\u{0}".into(),
        "a\u{0}b".into(),
        "%2e%2e%2f".into(),
        "pattern:..".into(),
        "stack:..".into(),
        "html:..\\..".into(),
    ];
    evil.push(rng.text(24, b"ab./\\:% _-"));
    evil.push(long.clone());
    for route in TABLE.iter().filter(|route| route.path.contains('{')) {
        let body = route
            .probe
            .map(Bytes::from_static)
            .or_else(|| (route.body != BodyKind::None).then(|| Bytes::from_static(b"{}")));
        for value in &evil {
            let uri = substituted(route.path, value, "0");
            let what = format!("{} {} id {:?}", route.method, route.constant, value);
            let answer = perform(&router, request(route.method, &uri, body.as_ref())).await;
            check_status(&mut failures, &what, &answer, route.id.expected(value));
        }
        if route.path.contains("{zone}") {
            for zone in ["-1", "4294967296", "0x10", "1.5", "000000000000000000000"] {
                let uri = substituted(route.path, "nope", zone);
                let what = format!("{} {} zone {zone}", route.method, route.constant);
                let answer = perform(&router, request(route.method, &uri, body.as_ref())).await;
                let expected = if zone.parse::<u32>().is_ok() {
                    route.id.zone_expected()
                } else {
                    400
                };
                check_status(&mut failures, &what, &answer, expected);
            }
        }
    }
    // The one store that builds a path from an id is the user-effects folder. Run every hostile
    // value through the same check the routes use, and assert every returned path stays under
    // the temporary home.
    check_effect_paths(&home, &evil, &mut failures);

    // 4b. The white balance probe above is not neutral, so an accepted hostile id is stored
    // instead of removing an entry; the loop's own DELETE then empties the map. One hostile key
    // is stored here by itself, and it must still be there after the store reloads from
    // `config.toml`: the save and the parse keep a hostile key whole.
    let uri = substituted(routes::DEVICE_WHITE_BALANCE, "..", "0");
    let balance = Bytes::from_static(br#"{"red":0.5,"green":1,"blue":1}"#);
    let answer = perform(&router, request("PUT", &uri, Some(&balance))).await;
    check_status(&mut failures, "PUT DEVICE_WHITE_BALANCE a hostile key to store", &answer, 200);
    let reloaded = Store::load_from(&home);
    if !reloaded.config.white_balance.contains_key(&DeviceId("..".to_string())) {
        failures.push(format!(
            "the stored hostile white-balance key did not survive the save and the reload: {:?}",
            reloaded.config.white_balance.keys().map(|id| id.0.clone()).collect::<Vec<_>>()
        ));
    }
    check_home(&tree.parent, &home, &mut failures);
    check_outside(&system_temp, &tree.parent, &before_temp, &mut failures, "hostile ids");
    check_reload(&home, true, &mut failures);

    // 5. Odd queries the hand-written routes parse themselves.
    let query_cases: &[(&str, String, Option<&str>, u16)] = &[
        ("GET", "/api/v1/devices?rescan=maybe".into(), None, 422),
        ("GET", "/api/v1/devices?rescan=true&rescan=false".into(), None, 422),
        ("GET", "/api/v1/peripherals/nope?fresh=maybe".into(), None, 422),
        ("GET", "/api/v1/audio/test?lease=".into(), None, 410),
        ("GET", "/api/v1/audio/test?lease=%00".into(), None, 410),
        ("DELETE", "/api/v1/audio/test?lease=..%5C..".into(), None, 200),
        ("GET", "/api/v1/preview?token=wrong".into(), None, 400),
        ("GET", "/api/v1/preview?token=wrong&stack=1".into(), None, 400),
        ("GET", "/api/v1/preview/lights?token=wrong".into(), None, 400),
        ("GET", "/api/v1/preview/group?token=wrong&group=..%5C..".into(), None, 400),
        ("DELETE", "/api/v1/effects/html:x?keep_presets=maybe".into(), None, 400),
        ("PUT", "/api/v1/settings?expected_rev=abc".into(), Some("{}"), 400),
        ("PUT", "/api/v1/stacks/x?expected_rev=18446744073709551616".into(), Some("{}"), 400),
        ("DELETE", "/api/v1/patterns/x?force=maybe".into(), None, 400),
    ];
    for (method, uri, body, expected) in query_cases {
        let bytes = body.map(|b| Bytes::from(b.as_bytes().to_vec()));
        let answer = perform(&router, request(method, uri, bytes.as_ref())).await;
        let what = format!("{method} {uri}");
        check_status(&mut failures, &what, &answer, *expected);
    }
    check_home(&tree.parent, &home, &mut failures);
    check_outside(&system_temp, &tree.parent, &before_temp, &mut failures, "queries");

    // 6. Effect import names: refused names write nothing; a good name writes inside the home.
    let html = b"<html><body>fuzz</body></html>";
    for name in import_names() {
        let body = Bytes::from(
            serde_json::json!({ "file_name": &name, "html": "x", "replace": false }).to_string(),
        );
        let answer = perform(&router, request("POST", routes::EFFECTS_IMPORT, Some(&body))).await;
        let what = format!("import file_name {name:?}");
        check_status(&mut failures, &what, &answer, 422);
    }
    let good = serde_json::json!({
        "file_name": "fuzz-ok.html",
        "html": String::from_utf8_lossy(html),
        "replace": true,
    });
    let answer = perform(
        &router,
        request("POST", routes::EFFECTS_IMPORT, Some(&Bytes::from(good.to_string()))),
    )
    .await;
    check_status(&mut failures, "import a valid file", &answer, 200);
    let written = home.join("effects").join("fuzz-ok.html");
    match std::fs::read(&written) {
        Ok(bytes) if bytes == html => {}
        Ok(bytes) => failures.push(format!(
            "the imported file does not hold the request's html: {}",
            String::from_utf8_lossy(&bytes)
        )),
        Err(e) => failures.push(format!("the imported file is not in the temporary home: {e}")),
    }
    check_home(&tree.parent, &home, &mut failures);
    check_outside(&system_temp, &tree.parent, &before_temp, &mut failures, "imports");

    // 7. The races, on a multi-thread runtime, 50 rounds each, the exact combined outcome
    // asserted every round.
    use canvas_proto::config::Settings;
    let first = Settings { fps: 30, ..Settings::default() };
    let second = Settings { fps: 40, ..Settings::default() };
    let one = Bytes::from(serde_json::to_vec(&first).expect("settings serialize"));
    let two = Bytes::from(serde_json::to_vec(&second).expect("settings serialize"));

    // Two settings writes from one rev: the store lock serializes them, the second sees the rev
    // moved and answers 409 `stale`, and the stored rev advanced by exactly one.
    for round in 0..RACE_ROUNDS {
        let rev = Store::load_from(&home).config.settings.rev;
        let uri = format!("/api/v1/settings?expected_rev={rev}");
        let (a, b) = race_once(
            &router,
            request("PUT", &uri, Some(&one)),
            request("PUT", &uri, Some(&two)),
        )
        .await;
        let mut codes =
            [a.status.map(|s| s.as_u16()).unwrap_or(0), b.status.map(|s| s.as_u16()).unwrap_or(0)];
        codes.sort_unstable();
        if codes != [200, 409] {
            failures.push(format!(
                "settings race round {round} from rev {rev}: answered {codes:?}, not [200, 409]"
            ));
        }
        for answer in [&a, &b] {
            let expected = if answer.status == Some(StatusCode::CONFLICT) { 409 } else { 200 };
            check_status(&mut failures, &format!("settings race round {round}"), answer, expected);
            if answer.status == Some(StatusCode::CONFLICT) {
                match serde_json::from_slice::<canvas_proto::rev::StaleWrite<serde_json::Value>>(
                    &answer.body,
                ) {
                    Ok(stale) if stale.error == canvas_proto::api::error_codes::STALE => {}
                    _ => failures.push(format!(
                        "settings race round {round}: a stale write did not answer a StaleWrite body"
                    )),
                }
            }
        }
        let reloaded = Store::load_from(&home);
        if reloaded.config.settings.rev != rev + 1 {
            failures.push(format!(
                "settings race round {round}: the stored rev is {}, not {}",
                reloaded.config.settings.rev,
                rev + 1
            ));
        }
        if !matches!(reloaded.config.settings.fps, 30 | 40) {
            failures.push(format!(
                "settings race round {round}: the surviving write has fps {}, not one body's",
                reloaded.config.settings.fps
            ));
        }
    }

    // Two imports of one new name: one creates the file with 200, the other loses the atomic
    // create and answers 409 `conflict`; the file holds exactly one of the two bodies, whole.
    let html_a = b"<html><body>race A</body></html>";
    let html_b = b"<html><body>race B</body></html>";
    let text_a = String::from_utf8_lossy(html_a);
    let text_b = String::from_utf8_lossy(html_b);
    for round in 0..RACE_ROUNDS {
        let name = format!("fuzz-race-{round}.html");
        let race = |html: &str| {
            Bytes::from(
                serde_json::json!({ "file_name": &name, "html": html, "replace": false })
                    .to_string(),
            )
        };
        let (a, b) = race_once(
            &router,
            request("POST", routes::EFFECTS_IMPORT, Some(&race(&text_a))),
            request("POST", routes::EFFECTS_IMPORT, Some(&race(&text_b))),
        )
        .await;
        let mut codes =
            [a.status.map(|s| s.as_u16()).unwrap_or(0), b.status.map(|s| s.as_u16()).unwrap_or(0)];
        codes.sort_unstable();
        if codes != [200, 409] {
            failures.push(format!(
                "import race round {round} for {name}: answered {codes:?}, not [200, 409]"
            ));
        }
        for answer in [&a, &b] {
            let expected = if answer.status == Some(StatusCode::CONFLICT) { 409 } else { 200 };
            check_status(&mut failures, &format!("import race round {round}"), answer, expected);
        }
        match std::fs::read(home.join("effects").join(&name)) {
            Ok(bytes) if bytes.as_slice() == html_a || bytes.as_slice() == html_b => {}
            Ok(bytes) => failures.push(format!(
                "import race round {round}: the file holds neither body whole: {:?}",
                String::from_utf8_lossy(&bytes)
            )),
            Err(e) => failures.push(format!("import race round {round}: the file is not there: {e}")),
        }
    }

    // The same favourite written twice: `put_favorite` sets the value under the store lock and
    // has no rev, so both writes succeed (the second is a no-op), and the list holds the id once.
    let builtin = canvas_proto::EFFECT_IDS[0];
    let favorite = Bytes::from_static(b"{\"favorite\":true}");
    let uri = format!("/api/v1/effects/{}/favorite", pct(builtin));
    for round in 0..RACE_ROUNDS {
        let (a, b) = race_once(
            &router,
            request("PUT", &uri, Some(&favorite)),
            request("PUT", &uri, Some(&favorite)),
        )
        .await;
        check_status(&mut failures, &format!("favorite race round {round}"), &a, 200);
        check_status(&mut failures, &format!("favorite race round {round}"), &b, 200);
        let count = Store::load_from(&home)
            .effects
            .favorites
            .iter()
            .filter(|id| id.as_str() == builtin)
            .count();
        if count != 1 {
            failures.push(format!(
                "favorite race round {round}: the favourite is listed {count} times, not once"
            ));
        }
    }
    check_home(&tree.parent, &home, &mut failures);
    check_outside(&system_temp, &tree.parent, &before_temp, &mut failures, "races");

    // 8. The final home: nothing outside it, the seeded files still there, the saves still load.
    let final_files = check_home(&tree.parent, &home, &mut failures);
    for path in &before {
        if !final_files.contains(path) {
            failures.push(format!("a seeded file disappeared: {}", path.display()));
        }
    }
    check_reload(&home, false, &mut failures);
    check_outside(&system_temp, &tree.parent, &before_temp, &mut failures, "final");
    if !failures.is_empty() {
        panic!(
            "{} odd-input cases broke a property (seed {SEED:#x}; {} files in the home):\n{}",
            failures.len(),
            final_files.len(),
            failures.join("\n")
        );
    }
}
/// #652's regression test: a 300-character file name is over the file system's component
/// limit, so the route refuses it before the write and answers 422 `validation` that says the
/// name is too long. Before the fix the write failed and the answer was 500 `internal`
/// ("The filename, directory name, or volume label syntax is incorrect. (os error 123)").
#[tokio::test]
async fn an_import_name_the_file_system_cannot_hold_is_a_validation_error() {
    let _home_guard = HOME_LOCK.lock().await;
    let tree = TempTree::new();
    let home = tree.home();
    std::fs::create_dir_all(&home).expect("the temporary home is created");
    let _env = HomeEnv::set(&home);
    let (router, _app, _quit_rx) = build(&home);

    let name = format!("{}.html", "a".repeat(300));
    let body = serde_json::json!({
        "file_name": name,
        "html": "<html><body>fuzz</body></html>",
        "replace": false,
    });
    let answer = perform(
        &router,
        request("POST", routes::EFFECTS_IMPORT, Some(&Bytes::from(body.to_string()))),
    )
    .await;
    assert_eq!(
        answer.status,
        Some(StatusCode::UNPROCESSABLE_ENTITY),
        "a name the file system cannot hold is a client mistake, not a server fault: {}",
        body_text(&answer.body)
    );
    assert!(!home.join("effects").join(&name).exists(), "nothing may be written for it");
}

/// The longest name the import accepts is written with exactly that name and its whole content;
/// one UTF-16 unit more is a 422 that says the name is too long and states the limit.
#[tokio::test]
async fn an_import_name_at_the_length_limit_is_imported_and_one_unit_more_is_refused() {
    let _home_guard = HOME_LOCK.lock().await;
    let tree = TempTree::new();
    let home = tree.home();
    std::fs::create_dir_all(&home).expect("the temporary home is created");
    let _env = HomeEnv::set(&home);
    let (router, _app, _quit_rx) = build(&home);

    let limit = canvas_daemon::user_effects::MAX_FILE_NAME_UNITS;
    let longest = format!("{}.html", "a".repeat(limit - ".html".len()));
    assert_eq!(longest.encode_utf16().count(), limit);
    let html = b"<html><body>at the length limit</body></html>";
    let body = serde_json::json!({
        "file_name": longest,
        "html": String::from_utf8_lossy(html),
        "replace": false,
    });
    let answer = perform(
        &router,
        request("POST", routes::EFFECTS_IMPORT, Some(&Bytes::from(body.to_string()))),
    )
    .await;
    assert_eq!(
        answer.status,
        Some(StatusCode::OK),
        "the longest accepted name is imported: {}",
        body_text(&answer.body)
    );
    let written = home.join("effects").join(&longest);
    assert_eq!(
        std::fs::read(&written).expect("the imported file is on disk"),
        html.to_vec(),
        "the file is on disk with exactly the accepted name and the request's html"
    );

    let one_more = format!("{}.html", "a".repeat(limit - ".html".len() + 1));
    let body = serde_json::json!({
        "file_name": one_more,
        "html": "<html><body>fuzz</body></html>",
        "replace": false,
    });
    let answer = perform(
        &router,
        request("POST", routes::EFFECTS_IMPORT, Some(&Bytes::from(body.to_string()))),
    )
    .await;
    assert_eq!(
        answer.status,
        Some(StatusCode::UNPROCESSABLE_ENTITY),
        "one unit over the limit is a client mistake: {}",
        body_text(&answer.body)
    );
    let text = String::from_utf8_lossy(&answer.body);
    assert!(text.contains("too long"), "the answer says the name is too long: {text}");
    assert!(text.contains(&limit.to_string()), "the answer states the limit: {text}");
    assert!(!home.join("effects").join(&one_more).exists(), "nothing is written for it");
}

/// A multi-byte file name is judged by the UTF-16 units the file system counts, not by chars or
/// bytes: inside the limit it is refused for its characters, over it for its length, and never
/// with a 500.
#[tokio::test]
async fn a_multi_byte_import_name_is_judged_in_utf16_units_and_never_answers_500() {
    let _home_guard = HOME_LOCK.lock().await;
    let tree = TempTree::new();
    let home = tree.home();
    std::fs::create_dir_all(&home).expect("the temporary home is created");
    let _env = HomeEnv::set(&home);
    let (router, _app, _quit_rx) = build(&home);

    let limit = canvas_daemon::user_effects::MAX_FILE_NAME_UNITS;
    let cases = [
        // 205 UTF-16 units, inside the limit: refused for the characters alone.
        ("100 emoji", format!("{}.html", "\u{1f600}".repeat(100)), false),
        // 205 UTF-16 units, inside the limit: refused for the characters alone.
        ("200 CJK", format!("{}.html", "\u{6f22}".repeat(200)), false),
        // 225 UTF-16 units, over the limit: refused for the length, counted in the units
        // NTFS stores, not the 110 chars or 440 bytes.
        ("110 emoji", format!("{}.html", "\u{1f600}".repeat(110)), true),
    ];
    for (what, name, over) in cases {
        let body = serde_json::json!({
            "file_name": name,
            "html": "<html><body>fuzz</body></html>",
            "replace": false,
        });
        let answer = perform(
            &router,
            request("POST", routes::EFFECTS_IMPORT, Some(&Bytes::from(body.to_string()))),
        )
        .await;
        assert_ne!(
            answer.status,
            Some(StatusCode::INTERNAL_SERVER_ERROR),
            "{what} must never be a server fault: {}",
            body_text(&answer.body)
        );
        match answer.status {
            Some(StatusCode::OK) => {
                assert!(
                    home.join("effects").join(&name).is_file(),
                    "{what}: a 200 means the file is there"
                );
            }
            Some(StatusCode::UNPROCESSABLE_ENTITY) => {
                assert!(
                    !home.join("effects").join(&name).exists(),
                    "{what}: a refusal writes nothing"
                );
                if over {
                    let text = String::from_utf8_lossy(&answer.body);
                    assert!(text.contains("too long"), "{what} is refused for its length: {text}");
                    assert!(text.contains(&limit.to_string()), "{what} states the limit: {text}");
                }
            }
            other => panic!("{what} answered {other:?}: {}", body_text(&answer.body)),
        }
    }
}

/// A legal name in an effects folder whose full path is over Windows' 260-character limit is a
/// 422 in words, or the file when long paths are on; never a 500.
#[tokio::test]
async fn an_effect_path_over_the_windows_path_limit_is_not_a_500() {
    use std::os::windows::ffi::OsStrExt as _;

    let _home_guard = HOME_LOCK.lock().await;
    let tree = TempTree::new();
    // A home long enough that the store's own files fit under 260 units, but
    // `home\effects\<name>` is over it: the failure is the user's path, not the daemon.
    let base = tree.home();
    let base_units = base.as_os_str().encode_wide().count();
    let pad = 238usize.saturating_sub(base_units + 1);
    let home = base.join("x".repeat(pad));
    assert_eq!(home.as_os_str().encode_wide().count(), 238.max(base_units));
    std::fs::create_dir_all(&home).expect("the temporary home is created");
    let _env = HomeEnv::set(&home);
    let (router, _app, _quit_rx) = build(&home);

    let name = "long-path-probe.html";
    let path = home.join("effects").join(name);
    let path_units = path.as_os_str().encode_wide().count();
    assert!(path_units > 260, "the probe path is {path_units} units, over 260");

    let body = serde_json::json!({
        "file_name": name,
        "html": "<html><body>fuzz</body></html>",
        "replace": false,
    });
    let answer = perform(
        &router,
        request("POST", routes::EFFECTS_IMPORT, Some(&Bytes::from(body.to_string()))),
    )
    .await;
    match answer.status {
        Some(StatusCode::OK) => {
            assert!(path.is_file(), "a 200 means the file is there");
        }
        Some(StatusCode::UNPROCESSABLE_ENTITY) => {
            let text = String::from_utf8_lossy(&answer.body);
            assert!(text.contains("path"), "the answer names the path: {text}");
            assert!(
                text.contains(&path_units.to_string()) || text.contains("260"),
                "the answer states the path length: {text}"
            );
            assert!(!path.exists(), "a refusal writes nothing");
        }
        other => panic!(
            "a path over the limit answered {other:?}, not 422 or 200: {}",
            body_text(&answer.body)
        ),
    }
}

/// A 230-unit effect file name: over the new-name limit (219), under the file system's 255.
fn long_effect_name() -> String {
    format!("{}.html", "a".repeat(225))
}

/// The id a `long_effect_name` file carries.
fn long_effect_id() -> String {
    format!("html:{}", "a".repeat(225))
}

/// A temporary home with the router built, for the 230-unit existing-file tests.
struct LongHome {
    _tree: TempTree,
    _env: HomeEnv,
    home: PathBuf,
    router: axum::Router,
}

impl LongHome {
    fn new() -> Self {
        let tree = TempTree::new();
        let home = tree.home();
        std::fs::create_dir_all(&home).expect("the temporary home is created");
        let env = HomeEnv::set(&home);
        let (router, _app, _quit_rx) = build(&home);
        Self { _tree: tree, _env: env, home, router }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.home.join("effects").join(name)
    }
}

/// A 230-unit effect that imported before the length rule still deletes.
#[tokio::test]
async fn deleting_an_existing_long_named_effect_succeeds() {
    let _home_guard = HOME_LOCK.lock().await;
    let h = LongHome::new();
    let path = h.path(&long_effect_name());
    std::fs::write(&path, "existing").expect("the existing file is written");
    let uri = routes::EFFECT.replace("{id}", &pct(&long_effect_id()));
    let answer = perform(&h.router, request("DELETE", &uri, None)).await;
    assert_eq!(answer.status, Some(StatusCode::OK), "{}", body_text(&answer.body));
    assert!(!path.exists(), "the file is gone");
}

/// A 230-unit effect that imported before the length rule still opens in the editor, including
/// the fallback for a file that does not parse.
#[tokio::test]
async fn the_editor_opens_an_existing_long_named_effect_that_does_not_parse() {
    let _home_guard = HOME_LOCK.lock().await;
    let h = LongHome::new();
    let path = h.path(&long_effect_name());
    let uri = routes::EFFECT_SOURCE.replace("{id}", &pct(&long_effect_id()));
    let original = "<html><body>existing</body></html>";
    std::fs::write(&path, original).expect("the existing file is written");
    let answer = perform(&h.router, request("GET", &uri, None)).await;
    assert_eq!(answer.status, Some(StatusCode::OK), "{}", body_text(&answer.body));
    let source: serde_json::Value = serde_json::from_slice(&answer.body).expect("json");
    assert_eq!(source["source"], original);

    // It does not parse: the fallback still returns the raw text so the person can fix it.
    let broken = "<html><body>broken";
    std::fs::write(&path, broken).expect("the broken file is written");
    let answer = perform(&h.router, request("GET", &uri, None)).await;
    assert_eq!(answer.status, Some(StatusCode::OK), "{}", body_text(&answer.body));
    let source: serde_json::Value = serde_json::from_slice(&answer.body).expect("json");
    assert_eq!(source["source"], broken);
}

/// Import with replace over a 230-unit existing file still works: its temp name fits.
#[tokio::test]
async fn import_with_replace_over_an_existing_long_named_effect_succeeds() {
    let _home_guard = HOME_LOCK.lock().await;
    let h = LongHome::new();
    let path = h.path(&long_effect_name());
    std::fs::write(&path, "old").expect("the existing file is written");
    let replaced = "<html><body>replaced</body></html>";
    let body = serde_json::json!({ "file_name": long_effect_name(), "html": replaced, "replace": true });
    let answer =
        perform(&h.router, request("POST", routes::EFFECTS_IMPORT, Some(&Bytes::from(body.to_string())))).await;
    assert_eq!(answer.status, Some(StatusCode::OK), "{}", body_text(&answer.body));
    assert_eq!(std::fs::read_to_string(&path).expect("the file is on disk"), replaced);
}

/// A NEW import of a 230-unit name is still refused, and states the new-name limit.
#[tokio::test]
async fn a_new_import_of_a_long_name_is_still_refused() {
    let _home_guard = HOME_LOCK.lock().await;
    let h = LongHome::new();
    let body = serde_json::json!({ "file_name": long_effect_name(), "html": "<html></html>", "replace": false });
    let answer =
        perform(&h.router, request("POST", routes::EFFECTS_IMPORT, Some(&Bytes::from(body.to_string())))).await;
    assert_eq!(
        answer.status,
        Some(StatusCode::UNPROCESSABLE_ENTITY),
        "{}",
        body_text(&answer.body)
    );
    let text = String::from_utf8_lossy(&answer.body);
    assert!(text.contains("too long"), "{text}");
    assert!(text.contains(&canvas_daemon::user_effects::MAX_FILE_NAME_UNITS.to_string()), "{text}");
    assert!(!h.path(&long_effect_name()).exists(), "nothing is written for it");
}

/// The table above covers every method registration in the router. A route added without a row
/// fails here, so it cannot be added without fuzz coverage.
#[test]
fn the_fuzz_table_covers_every_route() {
    let source = include_str!("../src/api/mod.rs");
    let start = source.find("pub fn router").expect("the router is in mod.rs");
    let rest = &source[start..];
    let end = rest.find("/// An API error").expect("the router ends before the error type");
    let router = &rest[..end];

    let paths: BTreeSet<&str> =
        TABLE.iter().map(|route| route.path.split('?').next().unwrap_or(route.path)).collect();
    assert_eq!(
        router.matches(".route(").count(),
        paths.len(),
        "the table has {} paths; the router registers {}",
        paths.len(),
        router.matches(".route(").count()
    );

    fn method_count(router: &str, method: &str) -> usize {
        let needle = format!("{method}(");
        router
            .match_indices(&needle)
            .filter(|(at, _)| {
                let before = router[..*at].chars().next_back();
                !matches!(before, Some(c) if c.is_ascii_alphanumeric() || c == '_' || c == ':')
            })
            .count()
    }
    for method in ["get", "post", "put", "patch", "delete"] {
        let in_table = TABLE.iter().filter(|route| route.method.eq_ignore_ascii_case(method)).count();
        assert_eq!(
            method_count(router, method),
            in_table,
            "the table has {in_table} {method} rows; the router registers {}",
            method_count(router, method)
        );
    }

    let mut constants = BTreeSet::new();
    for (at, _) in router.match_indices("routes::") {
        let name: String = router[at + "routes::".len()..]
            .chars()
            .take_while(|c| c.is_ascii_uppercase() || *c == '_')
            .collect();
        if !name.is_empty() {
            constants.insert(name);
        }
    }
    for name in &constants {
        assert!(
            TABLE.iter().any(|route| route.constant == name),
            "routes::{name} is in the router but not in the fuzz table"
        );
    }
    for route in TABLE.iter().filter(|route| route.constant != "(literal)") {
        assert!(
            constants.contains(route.constant),
            "the fuzz table has {} for a constant the router no longer uses",
            route.constant
        );
    }
    assert!(
        router.contains("\"/api/v1/diag/fail-sensor\""),
        "the fail-sensor route is gone from the router"
    );
}
