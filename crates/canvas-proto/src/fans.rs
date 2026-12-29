//! Fan headers, modes, curves, profiles and the safety floors.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;

/// Header ids are lowercase chip channel names, e.g. `cpu_fan`, `pump_fan`, `sys_fan1`.
pub type HeaderId = String;

pub const CPU_FAN_HEADER: &str = "cpu_fan";

/// Default configurable floor for every header (spec, fans line 5).
pub const DEFAULT_FLOOR_PERCENT: u8 = 20;
/// CPU_FAN never goes below this, whatever the configured floor (spec).
pub const CPU_FAN_MIN_PERCENT: u8 = 30;
/// GPU fan headers are `gpu_fan1`, `gpu_fan2`, ... (NVML fan index + 1). Added at the user's
/// request (lighting session 2), after an NVML write test on the test RTX 5070 Ti.
pub const GPU_FAN_HEADER_PREFIX: &str = "gpu_fan";
/// GPU fans never go below this: NVML's own manual minimum on the RTX 5070 Ti
/// (`nvmlDeviceGetMinMaxFanSpeed` = 30..100).
pub const GPU_FAN_MIN_PERCENT: u8 = 30;
/// G4: while a manual header's curve temperature is at or above this, the hot floors apply.
pub const HOT_TEMP_C: f32 = 50.0;
/// G4: hot floor for every header in a manual mode.
pub const HOT_FLOOR_PERCENT: u8 = 35;
/// G4: hot floor for CPU_FAN in a manual mode.
pub const HOT_CPU_FAN_FLOOR_PERCENT: u8 = 50;
/// Spec: a curve's temperature source missing for this long hands its headers to BIOS.
pub const SENSOR_LOSS_TIMEOUT_MS: u64 = 3000;
/// Spec: curve loop rate.
pub const CURVE_LOOP_HZ: u32 = 1;
pub const CURVE_MIN_POINTS: usize = 2;
pub const CURVE_MAX_POINTS: usize = 8;
/// The lowest curve temperature a save may carry (issue #912): a sensor reading below this is
/// not a temperature the app can show or evaluate meaningfully.
pub const CURVE_TEMP_MIN_C: f32 = -40.0;
/// The highest curve temperature a save may carry (issue #912).
pub const CURVE_TEMP_MAX_C: f32 = 150.0;

/// The one check every save path runs on a curve temperature (#912): a finite number in
/// [`CURVE_TEMP_MIN_C`]..=[`CURVE_TEMP_MAX_C`].
pub fn curve_temp_ok(temp_c: f32) -> bool {
    temp_c.is_finite() && (CURVE_TEMP_MIN_C..=CURVE_TEMP_MAX_C).contains(&temp_c)
}
/// G4: the daemon shows a red banner and tray warning after the pipe is gone this long.
pub const PIPE_LOST_WARN_MS: u64 = 10_000;

/// Why a header may not be written (#1145), in the person's words.
pub const RUN_TEST_REASON: &str = "Run the fan test to control this fan.";
pub const DID_NOT_PASS_REASON: &str = "This fan did not pass the test, so your BIOS controls it.";
pub const UNLISTED_REASON: &str =
    "canvas-rgb can't control fans on this motherboard. Speeds and temperatures are shown.";
/// Why a header on a listed board is not driven without a CPU temperature (#1145).
pub const NO_CPU_REASON: &str = "No CPU temperature, so this fan stays with your BIOS.";

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case", tag = "type", content = "name")]
pub enum TempSource {
    /// The CPU via PawnIO: AMD Tctl or the Intel package.
    Cpu,
    /// NVML.
    Gpu,
    /// A named NCT6687D-R board sensor.
    Board(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CurvePoint {
    pub temp_c: f32,
    pub percent: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case", tag = "mode")]
pub enum FanMode {
    /// Chip's own automatic control, as the BIOS configured it.
    Bios,
    Fixed { percent: u8 },
    /// 2..=8 points, sorted by `temp_c`; linear between points, flat outside.
    Curve { source: TempSource, points: Vec<CurvePoint> },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FanProfile {
    pub name: String,
    /// Goes up by one with every saved change. A write names the `rev` it was made from as
    /// `expected_rev`, and a stale one is refused. The daemon sets it, so a `rev` in a written body
    /// is ignored; a document saved before revisions existed loads as `0` (see `crate::rev`).
    #[serde(default)]
    #[ts(as = "Option<u32>", optional)]
    pub rev: u64,
    /// Headers not listed stay on BIOS.
    pub headers: BTreeMap<HeaderId, FanMode>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FanHeaderStatus {
    pub id: HeaderId,
    pub label: String,
    pub rpm: Option<u32>,
    /// PWM duty the chip reports, 0..100.
    pub pwm_percent: Option<u8>,
    /// What was asked for.
    pub mode: FanMode,
    /// What the chip is doing: `true` when it is under BIOS control right now
    /// (asked for BIOS, or handed back by safety).
    pub on_bios: bool,
    /// Why the header is not doing what `mode` asks (safety handback, hot floor), if so.
    pub override_reason: Option<String>,
    /// `false` when this board does not route the channel to a header (issue #128: the
    /// chip has the channel, the board has no connector). Such a header stays in the list,
    /// is never written, and cannot be ticked in bulk. Old payloads without it parse as
    /// available.
    #[serde(default = "available_by_default")]
    pub available: bool,
    /// Issue #146: the owner's override behind `available`, when there is one (`Some(false)`
    /// "Not on my board", `Some(true)` "Show anyway"); `None` when the board table decides.
    #[serde(default)]
    pub override_available: Option<bool>,
}

fn available_by_default() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TempReading {
    pub source: TempSource,
    pub label: String,
    pub celsius: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FansStatus {
    /// `"NCT6687D-R @ 0xA20"` once detected.
    pub chip: Option<String>,
    /// G4: whether the chip has a hardware fan watchdog reachable via PawnIO
    /// (`None` = not settled).
    pub hardware_watchdog: Option<bool>,
    pub headers: Vec<FanHeaderStatus>,
    pub temps: Vec<TempReading>,
    pub active_profile: String,
    pub profiles: Vec<String>,
    /// #473: each saved profile's `rev`, by name, as the service holds it, so a Save made from
    /// this status names the revision of the headers it shows (`?expected_rev=`). A service
    /// older than this sends none and it reads empty.
    #[serde(default)]
    #[ts(as = "Option<BTreeMap<String, u32>>", optional)]
    pub profile_revs: BTreeMap<String, u64>,
    pub floor_percent: u8,
    /// Issue #130: the hot line in force per kind of source (CPU, GPU, board), for the curve
    /// chart. Old payloads without it parse as empty.
    #[serde(default)]
    pub hot: Vec<HotLimitStatus>,
    /// #473: the `rev` of the saved hot limits, as the service holds it, so a hot-limit save made
    /// from this status names the revision it was made from (`?expected_rev=`). An older service
    /// sends none and it reads `0`.
    #[serde(default)]
    #[ts(as = "Option<u32>", optional)]
    pub hot_limits_rev: u64,
    /// Issue #580: why the fan chip cannot be reached, when it cannot. `None` while
    /// `chip_checked` is false, and when the chip is fine.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub chip_problem: Option<ChipProblem>,
    /// Issue #580: the service has tried to open the chip and `chip_problem` is its answer. An
    /// older service sends no field and reads false, so a missing answer never reads as healthy.
    #[serde(default)]
    pub chip_checked: bool,
    /// Issue #925: the advanced setting that lets the graphics fans be controlled with no
    /// motherboard fan chip. An older service sends no field and reads false (off).
    #[serde(default)]
    pub gpu_fans_without_board: bool,
    /// Issue #1085: the service drives none of these fans, because nobody confirmed the board's
    /// fan layout (or only the graphics fans are there and their setting is off). What runs them
    /// is then unknown. An older service sends no field and reads false.
    #[serde(default)]
    #[ts(as = "Option<bool>", optional)]
    pub read_only: bool,
    /// Issue #1103: the service's saved files that are from a newer version, by file name
    /// (`fans.toml`, `chip.toml`), each with a stamp that changes when the file does. They are
    /// left as they are. An older service sends no field and reads empty.
    #[serde(default)]
    #[ts(as = "Option<BTreeMap<String, String>>", optional)]
    pub newer_files: BTreeMap<String, String>,
    /// Issue #1173: the running or most recent fan test, when there is one. An older service sends
    /// no field and reads `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub test: Option<FanTestStatus>,
    /// Issue #1173: whether this board and fan chip may run the fan test. An older service sends
    /// no field and reads `false`.
    #[serde(default)]
    #[ts(as = "Option<bool>", optional)]
    pub can_test: bool,
}

/// What the person says they heard or saw during a fan test round (#1146, #1173).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum FanTestAnswer {
    CpuCooler,
    CaseFan,
    PumpOrRadiator,
    Nothing,
    NotSure,
    SomethingSlowed,
}

/// The phase of a fan test session (#1146, #1173).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum FanTestPhase {
    Ready,
    Measuring,
    Spinning,
    Asking,
    Restoring,
    Done,
    Stopped,
}

/// The outcome of testing one fan header (#1146, #1173).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum FanTestResult {
    Passed,
    NoRise,
    Mismatch,
    NearFullSpeed,
    DutyUnreadable,
    CouldNotTell,
    MovedTogether { other: String },
}

/// One header's result in a fan test status (#1146, #1173).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FanTestHeaderResult {
    pub header: HeaderId,
    pub result: FanTestResult,
}

/// Why a stopped fan test ended, so the editor and CLI never guess from text (#1146, #1173).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum FanTestStop {
    /// Stopped before any fan write occurred.
    BeforeWrite,
    /// Stopped after at least one write, for a reason other than a fan slowing, stopping, or failing to return.
    AfterWrite,
    /// Stopped because a fan slowed, stopped, or did not return.
    FanFault,
}

/// Progress and results of the fan test (#1146, #1173).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FanTestStatus {
    pub phase: FanTestPhase,
    /// The round, from 1; 0 while reading the baseline.
    pub step: u8,
    pub steps: u8,
    /// Why the test stopped, or why the last round could not be told.
    #[serde(default)]
    #[ts(optional = nullable)]
    pub message: Option<String>,
    /// Empty after a stop: nothing of a stopped test counts.
    #[serde(default)]
    pub results: Vec<FanTestHeaderResult>,
    /// How a stopped test ended. Absent from older services, which read as the careful wording.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub stop: Option<FanTestStop>,
}

/// Body of `POST /api/v1/fans/test` and payload of `PipeRequest::FanTest` (#1173).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case", tag = "action", deny_unknown_fields)]
pub enum FanTestAction {
    Start,
    RunNext,
    Answer { answer: FanTestAnswer },
    Cancel,
}

/// Why the fan chip cannot be reached (#580).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum ChipProblem {
    /// PawnIO, the driver used to reach the chip, is not installed or did not load.
    PawnIoUnavailable,
    /// No supported fan chip was found on this board.
    ChipNotFound,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum FanValidationError {
    #[error("{header}: {percent}% is below the floor of {floor}%")]
    BelowFloor { header: HeaderId, percent: u8, floor: u8 },
    #[error("{header}: {percent}% is above 100%")]
    AbovePercent { header: HeaderId, percent: u8 },
    #[error("{header}: a curve needs {CURVE_MIN_POINTS} to {CURVE_MAX_POINTS} points, got {got}")]
    CurvePoints { header: HeaderId, got: usize },
    #[error("{header}: curve points must be sorted by temperature with no repeats")]
    CurveUnsorted { header: HeaderId },
    #[error("{header}: curve temperature {temp_c} °C is outside -40 to 150 °C")]
    CurveTemp { header: HeaderId, temp_c: f32 },
}

/// The lowest percent a header may be set to (what the API rejects below with 422).
/// The configured floor can only raise the default: a floor below
/// [`DEFAULT_FLOOR_PERCENT`] from an imported file, a config edit or a pipe peer is ignored.
pub fn floor_for(header: &str, configured_floor: u8) -> u8 {
    // A configured floor above 100 (a hand-edited file, #912) counts as 100 everywhere the
    // floor is read, so manual modes stay usable at full speed instead of all being refused.
    let floor = configured_floor.clamp(DEFAULT_FLOOR_PERCENT, 100);
    if header == CPU_FAN_HEADER {
        floor.max(CPU_FAN_MIN_PERCENT)
    } else if header.starts_with(GPU_FAN_HEADER_PREFIX) {
        floor.max(GPU_FAN_MIN_PERCENT)
    } else {
        floor
    }
}

/// G4: the floor applied at runtime, given the curve temperature for this header.
pub fn runtime_floor(header: &str, configured_floor: u8, temp_c: Option<f32>) -> u8 {
    let base = floor_for(header, configured_floor);
    match temp_c {
        Some(t) if t >= HOT_TEMP_C => {
            let hot = if header == CPU_FAN_HEADER {
                HOT_CPU_FAN_FLOOR_PERCENT
            } else {
                HOT_FLOOR_PERCENT
            };
            base.max(hot)
        }
        _ => base,
    }
}

/// Rejects any mode that could drive `header` below its floor. Used by the API (422),
/// the service, and config import (G10).
pub fn validate_mode(header: &str, mode: &FanMode, configured_floor: u8) -> Result<(), FanValidationError> {
    let floor = floor_for(header, configured_floor);
    let check = |percent: u8| {
        if percent > 100 {
            Err(FanValidationError::AbovePercent { header: header.into(), percent })
        } else if percent < floor {
            Err(FanValidationError::BelowFloor { header: header.into(), percent, floor })
        } else {
            Ok(())
        }
    };
    match mode {
        FanMode::Bios => Ok(()),
        FanMode::Fixed { percent } => check(*percent),
        FanMode::Curve { points, .. } => {
            if !(CURVE_MIN_POINTS..=CURVE_MAX_POINTS).contains(&points.len()) {
                return Err(FanValidationError::CurvePoints { header: header.into(), got: points.len() });
            }
            // Temperatures first: a NaN would slip past the sorted check below (every
            // comparison with NaN is false), and an extreme one runs the fan at an
            // unintended speed (#912).
            for p in points {
                if !curve_temp_ok(p.temp_c) {
                    return Err(FanValidationError::CurveTemp { header: header.into(), temp_c: p.temp_c });
                }
            }
            if points.windows(2).any(|w| w[0].temp_c >= w[1].temp_c) {
                return Err(FanValidationError::CurveUnsorted { header: header.into() });
            }
            points.iter().try_for_each(|p| check(p.percent))
        }
    }
}

pub fn validate_profile(profile: &FanProfile, configured_floor: u8) -> Result<(), FanValidationError> {
    profile
        .headers
        .iter()
        .try_for_each(|(h, m)| validate_mode(h, m, configured_floor))
}

/// Linear interpolation over `points` as written, flat outside the ends, before rounding.
/// Used only to price a repaired bound; an infinite span takes its limit (a segment leaving
/// `-inf` is already at its top end by any finite temperature, one headed for `+inf` has not
/// started moving yet).
fn curve_value_at(points: &[CurvePoint], temp: f32) -> f32 {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return 100.0;
    };
    if temp <= first.temp_c {
        return f32::from(first.percent);
    }
    if temp >= last.temp_c {
        return f32::from(last.percent);
    }
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if temp <= b.temp_c {
            let span = b.temp_c - a.temp_c;
            let t = if span.is_finite() && span > 0.0 {
                (temp - a.temp_c) / span
            } else if a.temp_c == f32::NEG_INFINITY && b.temp_c == f32::INFINITY {
                0.5
            } else if a.temp_c == f32::NEG_INFINITY {
                1.0
            } else {
                0.0
            };
            return f32::from(a.percent) + (f32::from(b.percent) - f32::from(a.percent)) * t;
        }
    }
    f32::from(last.percent)
}

/// The percent a repaired bound point runs at: the fastest percent clamped onto the bound, or
/// the curve as written priced at the bound rounded up, whichever is faster.
fn repaired_bound_percent(points: &[CurvePoint], bound: f32) -> u8 {
    let clamped = points
        .iter()
        .filter(|p| p.temp_c.clamp(CURVE_TEMP_MIN_C, CURVE_TEMP_MAX_C) == bound)
        .map(|p| p.percent)
        .max()
        .unwrap_or(0);
    f32::from(clamped).max(curve_value_at(points, bound).ceil()).clamp(0.0, 100.0) as u8
}

/// Issue #912: repairs a loaded curve whose temperatures a save would refuse, returning the
/// mode to run instead, or `None` when the mode needs no repair. The one pure repair both
/// repair sites share: the fan service at load and the config import before it validates, so
/// an export an older version wrote (0.24.0 saved curves with no temperature check) still
/// imports and cools. Saves stay refused: [`validate_mode`] rejects these curves, and only a
/// load or an import of an existing file repairs them.
///
/// The repair applies only to a curve with a temperature outside
/// [`CURVE_TEMP_MIN_C`]..=[`CURVE_TEMP_MAX_C`] or not a number; a curve whose temperatures are
/// all in range (duplicate temperatures included) is left as it is. A repaired curve never
/// runs slower than the curve as written at any temperature, and never falls back to BIOS:
///
/// - Any NaN temperature, or points that do not strictly rise as written (infinities compare
///   as usual), becomes `Fixed { percent: 100 }`. The points are never re-sorted.
/// - Otherwise each out-of-range temperature clamps to its bound, points landing on one bound
///   merge into one at [`repaired_bound_percent`], and points already in range stay as they
///   are. One point left becomes a flat curve at that point's percent: the header still follows
///   its own sensor, whose overheating protection a fixed speed would lose.
pub fn repaired_fan_mode(mode: &FanMode) -> Option<FanMode> {
    let FanMode::Curve { source, points } = mode else { return None };
    if points.iter().all(|p| curve_temp_ok(p.temp_c)) {
        return None;
    }
    if points.iter().any(|p| p.temp_c.is_nan())
        || points.windows(2).any(|w| w[1].temp_c.partial_cmp(&w[0].temp_c) != Some(std::cmp::Ordering::Greater))
    {
        return Some(FanMode::Fixed { percent: 100 });
    }
    let lo = repaired_bound_percent(points, CURVE_TEMP_MIN_C);
    let hi = repaired_bound_percent(points, CURVE_TEMP_MAX_C);
    let mut merged: Vec<CurvePoint> = Vec::with_capacity(points.len());
    for p in points {
        let temp = p.temp_c.clamp(CURVE_TEMP_MIN_C, CURVE_TEMP_MAX_C);
        let percent = if temp == CURVE_TEMP_MIN_C {
            lo
        } else if temp == CURVE_TEMP_MAX_C {
            hi
        } else {
            p.percent
        };
        match merged.last_mut() {
            Some(last) if last.temp_c == temp => last.percent = last.percent.max(percent),
            _ => merged.push(CurvePoint { temp_c: temp, percent }),
        }
    }
    match merged.len() {
        0 => Some(FanMode::Fixed { percent: 100 }),
        1 => {
            let percent = merged[0].percent;
            let points = [CURVE_TEMP_MIN_C, CURVE_TEMP_MAX_C].map(|temp_c| CurvePoint { temp_c, percent });
            Some(FanMode::Curve { source: source.clone(), points: points.to_vec() })
        }
        _ => Some(FanMode::Curve { source: source.clone(), points: merged }),
    }
}

// ---------------------------------------------------------------------------------------------
// Issue #130: the user says what "hot" is ("don't exceed"), per kind of temperature source,
// instead of the fixed `HOT_TEMP_C`. At or above a source's hot limit, the hot floors above
// apply to every manual header whose curve reads that source (today's G4 shape, with the line
// movable). At or above the source's ceiling, no setting can stop those headers going to 100 %.
// ---------------------------------------------------------------------------------------------

/// The kind of temperature source a hot limit is set for. Every board sensor shares one limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum HotKind {
    Cpu,
    Gpu,
    Board,
}

impl TempSource {
    pub fn hot_kind(&self) -> HotKind {
        match self {
            TempSource::Cpu => HotKind::Cpu,
            TempSource::Gpu => HotKind::Gpu,
            TempSource::Board(_) => HotKind::Board,
        }
    }
}

/// The automatic hot limit sits this far under the part's rated maximum.
pub const HOT_MARGIN_C: f32 = 15.0;
/// The safety ceiling sits this far under the part's rated maximum. Fixed: no setting moves it.
pub const CEILING_MARGIN_C: f32 = 5.0;
/// A hot limit may be set no closer to the ceiling than this.
pub const HOT_LIMIT_CEILING_GAP_C: f32 = 2.0;
/// No hot limit may be set below this.
pub const HOT_LIMIT_MIN_C: f32 = 40.0;
/// The rated maximum used for a CPU that is not in [`rated_cpu_max_c`]'s table. The lowest
/// Tjmax among the listed parts (7800X3D), so an unknown CPU gets the most cautious line.
pub const FALLBACK_CPU_MAX_C: f32 = 89.0;
/// The rated maximum used for a GPU whose driver does not report a slowdown threshold.
pub const FALLBACK_GPU_MAX_C: f32 = 88.0;
/// The band a reported rated maximum must fall in to be believed (°C). Outside it, the
/// fallback is used. Every listed part is inside it (89..=95).
pub const RATED_MAX_SANE_MIN_C: f32 = 60.0;
pub const RATED_MAX_SANE_MAX_C: f32 = 115.0;
/// Board sensors have no rated part maximum: the automatic limit stays today's `HOT_TEMP_C`,
/// and the ceiling is this fixed value.
pub const BOARD_CEILING_C: f32 = 90.0;

/// Rated maximum operating temperature (Tjmax) of a CPU, from its brand string, when it is
/// one we have the vendor's figure for. Source: AMD's product pages (checked 2026-11-05).
pub fn rated_cpu_max_c(brand: &str) -> Option<f32> {
    let b = brand.to_ascii_uppercase();
    const TABLE: &[(&str, f32)] = &[("7800X3D", 89.0), ("9800X3D", 95.0), ("5800X3D", 90.0)];
    TABLE.iter().find(|(model, _)| b.contains(model)).map(|(_, c)| *c)
}

/// What the user set. `None` for a kind means automatic: the part's rated maximum minus
/// [`HOT_MARGIN_C`] (board sensors: `HOT_TEMP_C`). Old `fans.toml` files without it read as
/// all automatic.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HotLimits {
    #[serde(default)]
    pub cpu_c: Option<f32>,
    #[serde(default)]
    pub gpu_c: Option<f32>,
    #[serde(default)]
    pub board_c: Option<f32>,
}

impl HotLimits {
    pub fn get(&self, kind: HotKind) -> Option<f32> {
        match kind {
            HotKind::Cpu => self.cpu_c,
            HotKind::Gpu => self.gpu_c,
            HotKind::Board => self.board_c,
        }
    }
}

/// The hot limit in force for one kind, as the editor draws it on the curve chart.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HotLimitStatus {
    pub kind: HotKind,
    /// The line in force: the user's value, or the automatic one.
    pub limit_c: f32,
    /// `true` when the user set it; `false` when it is automatic.
    pub user_set: bool,
    /// The automatic value (what "Reset to default" gives).
    pub auto_c: f32,
    /// The part's rated maximum, when known (`None` for board sensors).
    pub rated_max_c: Option<f32>,
    /// At or above this, every manual header on this source goes to 100 %. Fixed.
    pub ceiling_c: f32,
    /// The highest value the user may set.
    pub max_settable_c: f32,
}

/// The status of one kind, given what the user set and the part's rated maximum
/// (`rated_max_c` is ignored for [`HotKind::Board`]).
pub fn hot_limit_status(kind: HotKind, limits: &HotLimits, rated_max_c: Option<f32>) -> HotLimitStatus {
    let (auto_c, rated, ceiling_c) = match kind {
        HotKind::Board => (HOT_TEMP_C, None, BOARD_CEILING_C),
        HotKind::Cpu | HotKind::Gpu => {
            let fallback = if kind == HotKind::Cpu { FALLBACK_CPU_MAX_C } else { FALLBACK_GPU_MAX_C };
            // A rated maximum outside a sane band (a driver that reports 0, or 200) is not
            // believed: the cautious fallback stands, so the ceiling can never move up past a
            // real part's limit and the settable range is never empty.
            let sane = rated_max_c.filter(|r| r.is_finite() && (RATED_MAX_SANE_MIN_C..=RATED_MAX_SANE_MAX_C).contains(r));
            let rated = sane.unwrap_or(fallback);
            (rated - HOT_MARGIN_C, sane, rated - CEILING_MARGIN_C)
        }
    };
    let max_settable_c = ceiling_c - HOT_LIMIT_CEILING_GAP_C;
    let user = limits.get(kind);
    HotLimitStatus {
        kind,
        limit_c: user.map(|c| c.clamp(HOT_LIMIT_MIN_C, max_settable_c)).unwrap_or(auto_c),
        user_set: user.is_some(),
        auto_c,
        rated_max_c: rated,
        ceiling_c,
        max_settable_c,
    }
}

/// Rejects a hot limit outside `HOT_LIMIT_MIN_C..=max_settable_c` (or not a finite number).
/// Used by the API (422), the service and config import.
pub fn validate_hot_limits(
    limits: &HotLimits,
    rated_cpu_max_c: Option<f32>,
    rated_gpu_max_c: Option<f32>,
) -> Result<(), HotLimitError> {
    for (kind, rated) in [(HotKind::Cpu, rated_cpu_max_c), (HotKind::Gpu, rated_gpu_max_c), (HotKind::Board, None)] {
        if let Some(c) = limits.get(kind) {
            let max = hot_limit_status(kind, limits, rated).max_settable_c;
            if !c.is_finite() || c < HOT_LIMIT_MIN_C || c > max {
                return Err(HotLimitError::OutOfRange { kind, celsius: c, min: HOT_LIMIT_MIN_C, max });
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum HotLimitError {
    #[error("the {kind:?} hot limit of {celsius} °C is outside {min} to {max} °C")]
    OutOfRange { kind: HotKind, celsius: f32, min: f32, max: f32 },
}

/// [`runtime_floor`] with the hot line at `hot_c` instead of the fixed `HOT_TEMP_C`.
pub fn runtime_floor_at(header: &str, configured_floor: u8, temp_c: Option<f32>, hot_c: f32) -> u8 {
    let base = floor_for(header, configured_floor);
    match temp_c {
        Some(t) if t >= hot_c => {
            let hot = if header == CPU_FAN_HEADER { HOT_CPU_FAN_FLOOR_PERCENT } else { HOT_FLOOR_PERCENT };
            base.max(hot)
        }
        _ => base,
    }
}

#[cfg(test)]
mod hot_limit_tests {
    use super::*;

    #[test]
    fn the_7800x3d_gets_74_automatic_and_an_84_ceiling() {
        let rated = rated_cpu_max_c("AMD Ryzen 7 7800X3D 8-Core Processor");
        assert_eq!(rated, Some(89.0));
        let s = hot_limit_status(HotKind::Cpu, &HotLimits::default(), rated);
        assert_eq!((s.limit_c, s.auto_c, s.ceiling_c, s.max_settable_c, s.user_set), (74.0, 74.0, 84.0, 82.0, false));
    }

    #[test]
    fn an_unknown_cpu_uses_the_cautious_fallback() {
        assert_eq!(rated_cpu_max_c("Some Future CPU"), None);
        let s = hot_limit_status(HotKind::Cpu, &HotLimits::default(), None);
        assert_eq!((s.limit_c, s.ceiling_c, s.rated_max_c), (FALLBACK_CPU_MAX_C - HOT_MARGIN_C, FALLBACK_CPU_MAX_C - CEILING_MARGIN_C, None));
    }

    #[test]
    fn board_sensors_keep_todays_line_by_default() {
        let s = hot_limit_status(HotKind::Board, &HotLimits::default(), Some(200.0));
        assert_eq!((s.limit_c, s.ceiling_c, s.rated_max_c), (HOT_TEMP_C, BOARD_CEILING_C, None));
    }

    #[test]
    fn a_user_value_wins_and_a_value_past_the_ceiling_is_refused() {
        let limits = HotLimits { cpu_c: Some(70.0), ..Default::default() };
        let s = hot_limit_status(HotKind::Cpu, &limits, Some(89.0));
        assert_eq!((s.limit_c, s.user_set), (70.0, true));
        assert!(validate_hot_limits(&limits, Some(89.0), None).is_ok());
        let too_hot = HotLimits { cpu_c: Some(83.0), ..Default::default() };
        assert!(validate_hot_limits(&too_hot, Some(89.0), None).is_err());
        let too_cold = HotLimits { gpu_c: Some(30.0), ..Default::default() };
        assert!(validate_hot_limits(&too_cold, None, None).is_err());
        let nan = HotLimits { board_c: Some(f32::NAN), ..Default::default() };
        assert!(validate_hot_limits(&nan, None, None).is_err());
    }

    #[test]
    fn the_floor_follows_the_movable_line() {
        assert_eq!(runtime_floor_at(CPU_FAN_HEADER, 20, Some(60.0), 74.0), CPU_FAN_MIN_PERCENT);
        assert_eq!(runtime_floor_at(CPU_FAN_HEADER, 20, Some(74.0), 74.0), HOT_CPU_FAN_FLOOR_PERCENT);
        assert_eq!(runtime_floor_at("sys_fan1", 20, Some(74.0), 74.0), HOT_FLOOR_PERCENT);
        // The fixed-line function is unchanged.
        assert_eq!(runtime_floor(CPU_FAN_HEADER, 20, Some(50.0)), runtime_floor_at(CPU_FAN_HEADER, 20, Some(50.0), HOT_TEMP_C));
    }

    #[test]
    fn a_nonsense_rated_maximum_falls_back_and_never_panics() {
        for bad in [0.0, -5.0, 200.0, f32::NAN, f32::INFINITY, 59.0, 116.0] {
            let s = hot_limit_status(HotKind::Gpu, &HotLimits { gpu_c: Some(70.0), ..Default::default() }, Some(bad));
            assert_eq!(s.rated_max_c, None, "{bad} is not believed");
            assert_eq!(s.ceiling_c, FALLBACK_GPU_MAX_C - CEILING_MARGIN_C);
            assert!(s.max_settable_c >= HOT_LIMIT_MIN_C);
            assert!(validate_hot_limits(&HotLimits { gpu_c: Some(70.0), ..Default::default() }, None, Some(bad)).is_ok());
        }
    }

    #[test]
    fn old_files_without_hot_limits_read_as_automatic() {
        let parsed: HotLimits = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed, HotLimits::default());
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_header_status_without_available_parses_as_available() {
        // Issue #128: payloads from before the field must still parse, as available headers.
        let old = r#"{"id":"sys_fan1","label":"System fan 1","rpm":null,"pwm_percent":null,"mode":{"mode":"bios"},"on_bios":true,"override_reason":null}"#;
        let status: FanHeaderStatus = serde_json::from_str(old).expect("an old payload parses");
        assert!(status.available);
        let back = serde_json::to_value(&status).unwrap();
        assert_eq!(back["available"], serde_json::json!(true));
    }

    use super::*;

    #[test]
    fn a_fans_status_from_an_older_service_reads_as_unchecked() {
        // Issue #580 (R13): a payload without the chip fields never reads as a healthy chip.
        let old = r#"{"chip":null,"hardware_watchdog":null,"headers":[],"temps":[],"active_profile":"Default","profiles":["Default"],"floor_percent":20}"#;
        let status: FansStatus = serde_json::from_str(old).expect("an old payload parses");
        assert!(!status.chip_checked);
        assert_eq!(status.chip_problem, None);
        assert!(!status.gpu_fans_without_board, "no field means off");
        assert!(!status.read_only, "no field means the service drives the fans");
        let back = serde_json::to_value(&status).unwrap();
        assert_eq!(back["chip_checked"], serde_json::json!(false));
        let checked = r#"{"chip":null,"hardware_watchdog":null,"headers":[],"temps":[],"active_profile":"Default","profiles":[],"floor_percent":20,"chip_checked":true,"chip_problem":"pawn_io_unavailable"}"#;
        let status: FansStatus = serde_json::from_str(checked).unwrap();
        assert_eq!(status.chip_problem, Some(ChipProblem::PawnIoUnavailable));
    }

    /// Issue #925: an older daemon reads a newer service's status and ignores what it does not
    /// know; this stands in for it with a status that carries a field no build has yet.
    #[test]
    fn a_status_with_an_unknown_field_still_parses() {
        let newer = r#"{"chip":null,"hardware_watchdog":null,"headers":[],"temps":[],"active_profile":"Default","profiles":[],"floor_percent":20,"gpu_fans_without_board":true,"added_later":1}"#;
        let status: FansStatus = serde_json::from_str(newer).expect("an unknown field is ignored");
        assert!(status.gpu_fans_without_board);
    }

    #[test]
    fn floors() {
        assert_eq!(floor_for("sys_fan1", 20), 20);
        assert_eq!(floor_for(CPU_FAN_HEADER, 20), 30);
        assert_eq!(floor_for(CPU_FAN_HEADER, 40), 40);
        assert_eq!(floor_for("gpu_fan1", 20), GPU_FAN_MIN_PERCENT);
        assert_eq!(floor_for("gpu_fan2", 45), 45);
        assert!(validate_mode("gpu_fan1", &FanMode::Fixed { percent: 29 }, 20).is_err());
        // A floor below the default (e.g. from an imported file) is ignored.
        assert_eq!(floor_for("sys_fan1", 0), DEFAULT_FLOOR_PERCENT);
        assert!(validate_mode("sys_fan1", &FanMode::Fixed { percent: 5 }, 0).is_err());
        assert_eq!(runtime_floor("sys_fan1", 0, None), DEFAULT_FLOOR_PERCENT);
        assert!(validate_mode("sys_fan1", &FanMode::Fixed { percent: 19 }, 20).is_err());
        assert!(validate_mode("sys_fan1", &FanMode::Fixed { percent: 20 }, 20).is_ok());
        assert!(validate_mode(CPU_FAN_HEADER, &FanMode::Fixed { percent: 29 }, 20).is_err());
        assert_eq!(runtime_floor("sys_fan1", 20, Some(55.0)), 35);
        assert_eq!(runtime_floor(CPU_FAN_HEADER, 20, Some(50.0)), 50);
        assert_eq!(runtime_floor(CPU_FAN_HEADER, 20, Some(49.9)), 30);
    }

    #[test]
    fn curve_rules() {
        let c = |pts: &[(f32, u8)]| FanMode::Curve {
            source: TempSource::Cpu,
            points: pts.iter().map(|&(t, p)| CurvePoint { temp_c: t, percent: p }).collect(),
        };
        assert!(validate_mode("sys_fan1", &c(&[(30.0, 30)]), 20).is_err());
        assert!(validate_mode("sys_fan1", &c(&[(30.0, 30), (70.0, 100)]), 20).is_ok());
        assert!(validate_mode("sys_fan1", &c(&[(70.0, 30), (30.0, 100)]), 20).is_err());
        assert!(validate_mode("sys_fan1", &c(&[(30.0, 10), (70.0, 100)]), 20).is_err());
    }

    #[test]
    fn curve_temperatures_must_be_finite_and_in_range() {
        let c = |pts: &[(f32, u8)]| FanMode::Curve {
            source: TempSource::Cpu,
            points: pts.iter().map(|&(t, p)| CurvePoint { temp_c: t, percent: p }).collect(),
        };
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -50.0, 200.0] {
            let err = validate_mode("sys_fan1", &c(&[(bad, 30), (70.0, 100)]), 20).unwrap_err();
            let words = err.to_string();
            assert!(words.contains("sys_fan1"), "{bad}: the header is named: {words}");
            assert!(words.contains(&bad.to_string()), "{bad}: the value is named: {words}");
        }
        // The bounds themselves are allowed.
        assert!(validate_mode("sys_fan1", &c(&[(-40.0, 30), (150.0, 100)]), 20).is_ok());
    }

    #[test]
    fn a_loaded_curve_is_repaired_towards_faster_and_valid_curves_are_left_alone() {
        let c = |pts: &[(f32, u8)]| FanMode::Curve {
            source: TempSource::Cpu,
            points: pts.iter().map(|&(t, p)| CurvePoint { temp_c: t, percent: p }).collect(),
        };
        // In-range curves, duplicate temperatures included, need no repair.
        assert_eq!(repaired_fan_mode(&c(&[(30.0, 30), (70.0, 100)])), None);
        assert_eq!(repaired_fan_mode(&c(&[(50.0, 30), (50.0, 90)])), None);
        assert_eq!(repaired_fan_mode(&FanMode::Fixed { percent: 50 }), None);
        assert_eq!(repaired_fan_mode(&FanMode::Bios), None);
        // Any NaN, or points not strictly rising as written, runs at full speed.
        assert_eq!(
            repaired_fan_mode(&c(&[(30.0, 30), (f32::NAN, 100)])),
            Some(FanMode::Fixed { percent: 100 })
        );
        assert_eq!(
            repaired_fan_mode(&c(&[(70.0, 100), (30.0, 30), (200.0, 100)])),
            Some(FanMode::Fixed { percent: 100 })
        );
        // Clamped ends take the faster of their own percent and the written curve priced at
        // the bound, rounded up: at -40 the (-50, 30)-(200, 80) curve is worth 32.
        let repaired = repaired_fan_mode(&c(&[(-50.0, 30), (200.0, 80)])).unwrap();
        assert_eq!(repaired, c(&[(-40.0, 32), (150.0, 80)]));
        assert!(validate_mode("sys_fan1", &repaired, 20).is_ok());
        // One point left is a flat curve at that point's percent, on the same sensor.
        let flat = repaired_fan_mode(&c(&[(200.0, 30), (300.0, 40)])).unwrap();
        assert_eq!(flat, c(&[(-40.0, 40), (150.0, 40)]));
        assert!(validate_mode("sys_fan1", &flat, 20).is_ok());
        assert_eq!(repaired_fan_mode(&c(&[(200.0, 100)])), Some(c(&[(-40.0, 100), (150.0, 100)])));
    }

    #[test]
    fn a_floor_above_100_counts_as_100() {
        assert_eq!(floor_for("sys_fan1", 120), 100);
        assert_eq!(floor_for(CPU_FAN_HEADER, 120), 100);
        assert_eq!(runtime_floor("sys_fan1", 120, None), 100);
        assert!(validate_mode("sys_fan1", &FanMode::Fixed { percent: 100 }, 120).is_ok());
        assert!(validate_mode("sys_fan1", &FanMode::Fixed { percent: 99 }, 120).is_err());
    }

    #[test]
    fn fan_test_status_defaults_and_round_trips() {
        let old = r#"{"chip":null,"hardware_watchdog":null,"headers":[],"temps":[],"active_profile":"Default","profiles":[],"floor_percent":20}"#;
        let status: FansStatus = serde_json::from_str(old).expect("old status parses");
        assert_eq!(status.test, None);
        assert!(!status.can_test);
        let full = FanTestStatus {
            phase: FanTestPhase::Done,
            step: 2,
            steps: 2,
            message: Some("ok".into()),
            results: vec![
                FanTestHeaderResult { header: "cpu_fan".into(), result: FanTestResult::Passed },
                FanTestHeaderResult {
                    header: "sys_fan1".into(),
                    result: FanTestResult::MovedTogether { other: "sys_fan2".into() },
                },
            ],
            stop: Some(FanTestStop::AfterWrite),
        };
        let encoded = serde_json::to_value(&full).unwrap();
        assert_eq!(encoded["phase"], "done");
        assert_eq!(encoded["stop"], "after_write");
        assert_eq!(encoded["results"][1]["result"], serde_json::json!({ "kind": "moved_together", "other": "sys_fan2" }));
        assert_eq!(serde_json::from_value::<FanTestStatus>(encoded).unwrap(), full);
        let legacy = serde_json::json!({ "phase": "stopped", "step": 1, "steps": 2, "results": [] });
        assert_eq!(serde_json::from_value::<FanTestStatus>(legacy).unwrap().stop, None);
    }
}
