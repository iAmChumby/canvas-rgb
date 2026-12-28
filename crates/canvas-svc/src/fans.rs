//! The fan controller: the 1 Hz curve loop, per-header safety, the BIOS save/restore, and
//! the profile operations the pipe exposes.
//!
//! Rules this module enforces (spec and grill choices G4, the safety body):
//! - Before the first manual write to a header, its BIOS state is saved to `bios-state.json`.
//! - Writes are allowed header by header ([`header_writable`], #1145): every header on the one
//!   checked board, on a listed board those that passed the fan test there, none elsewhere.
//! - Every exit path restores BIOS: `restore_all`, called on stop and at startup. A header that
//!   may not be written goes back only when this service took it over (#1085).
//! - On a listed board a motherboard header is driven only while a CPU temperature is read.
//! - A failed write, a failed read, a readback mismatch, or a curve source missing for
//!   `SENSOR_LOSS_TIMEOUT_MS` hands that header back to BIOS. A handed-back header stays on
//!   BIOS until the user applies it again.
//! - Every target is clamped by `runtime_floor` at write time, so no path drives a header below it.
//! - Startup restores BIOS before any profile is applied: every header that may be written.
//! - A sleep pauses the loop; after a resume the controller waits `RESUME_GRACE` for firmware
//!   to give the fan controller back, then re-applies the profile (see `SleepState`).

use crate::chip::{FanChip, MSI_ALT1_MAP};
use crate::isa_lock::{is_busy, IsaGuard};
use crate::paths;
use crate::store::{self, BiosState, SavedHeader, StoreError, TestedBoard};
use crate::temps::TempReader;
use canvas_proto::api::SafeStartMode;
use canvas_proto::config::{FansFile, FANS_SCHEMA};
use canvas_proto::fan_boards::{board_class, BoardClass};
use canvas_proto::fans::{
    curve_temp_ok, floor_for, hot_limit_status, rated_cpu_max_c, repaired_fan_mode, runtime_floor_at,
    validate_hot_limits, validate_mode, validate_profile, ChipProblem, CurvePoint, FanHeaderStatus, FanMode,
    FanProfile, FanValidationError, FansStatus, HotKind, HotLimitStatus, HotLimits, TempReading, TempSource,
    HOT_LIMIT_MIN_C, NO_CPU_REASON, RUN_TEST_REASON, SENSOR_LOSS_TIMEOUT_MS, DID_NOT_PASS_REASON,
    UNLISTED_REASON,
};
use canvas_proto::Rgb8;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

#[path = "fan_test.rs"]
mod fan_test;
pub use fan_test::*;

/// Readback tolerance for a written duty, in percentage points.
pub const READBACK_TOLERANCE: u8 = 2;
/// How long a new duty may take to show in the chip's PWM readback before it is a mismatch.
pub const READBACK_SETTLE: Duration = Duration::from_secs(3);
/// Readback polls while a duty settles.
const READBACK_POLL: Duration = Duration::from_millis(100);

/// Time constant of the exponential average (falling side only; a rise snaps the average up) that
/// decides a curve's step down, in seconds. A 1 Hz
/// Ryzen `Tctl` jumps about 4 C between reads under light load (issue #17); the average turns
/// those spikes into a drift of about a degree.
pub const CURVE_SMOOTHING_TAU_S: f32 = 4.0;
/// Step down only after the smoothed temperature fell this many degrees below the temperature that
/// raised the duty. Fan Control's curve "Hysteresis" is the same idea: the "minimum temperature
/// difference for a change to occur" (https://getfancontrol.com/docs/). 5 C is above the 4 C
/// spikes of issue #17.
pub const CURVE_STEP_DOWN_DROP_C: f32 = 5.0;
/// Or step down after the duty has been held this long and the smoothed temperature asks for less
/// (Fan Control's "Response time", the minimum time for a change to occur, doubled on a decrease
/// by its Auto curve). Keeps a slow cool-down from leaving the fan high for good.
pub const CURVE_STEP_DOWN_HOLD: Duration = Duration::from_secs(60);
/// The hold alone steps the duty down only when the smoothed temperature asks for at least this many
/// percentage points less. Without it a 50/54 C input dipped the duty by 1 % every hold period.
pub const CURVE_STEP_DOWN_MIN_PERCENT: u8 = 3;
/// Issue #255: the smallest rise of the hot-limit boost, in percentage points per second at the
/// line. The rise grows from here with the error, so "Don't exceed" always answers.
pub const HOT_BOOST_MIN_RISE: f32 = 1.0;
/// Issue #255: how fast the boost grows per degree of error, in percentage points per second per
/// degree, on top of [`HOT_BOOST_MIN_RISE`]. The BIOS Smart Fan step-up shape: the further over
/// the line, the faster. Issue #297: at or above the line this is issue #255's own rise, measured
/// from the line and with no ceiling (see [`CurveState::note_boost`]). Below the line the rise is
/// [`HOT_BOOST_MIN_RISE`] and [`HOT_BOOST_GAIN_PER_C`] sets the answer it climbs to, so this gain
/// only scales the wind-up.
pub const HOT_BOOST_GAIN: f32 = 1.0;
/// Issue #297: the proportional answer's gain, in percentage points per degree over the aim. Ten
/// points a degree makes one degree over the aim ten points of boost, and the aim is a degree
/// under the line, so the answer a reading *at* the line asks for is ten points. This gain only
/// shapes the answer at or under the line; at or above it the wind-up is issue #255's own rise.
pub const HOT_BOOST_GAIN_PER_C: f32 = 10.0;
/// Issue #255: the deadband below the aim ([`HOT_HOLD_AIM_MARGIN_C`] under the line), in degrees,
/// where the boost holds instead of decaying. A temperature hovering at the line never flips the
/// duty (issue #17).
pub const HOT_BOOST_DEADBAND_C: f32 = 2.0;
/// Issue #297 review: how far under the line the hold aims, in degrees. The hot floor latch
/// (#130) moves the CPU header in steps of five points (its 50 % floor against the curve's 45 %
/// at the line), and the loop answers a degree with ten of them, so a hold that settles exactly
/// on the line is carried over it on every latch cycle; the strict seconds over the line are the
/// number the safety rule counts. Aiming a degree under keeps the whole cycle below the line,
/// and still holds it far closer than issue #255's fourteen-degree margin. The aim shapes the
/// answer *under* the line only: at or above the line the wind-up is issue #255's own rise, so
/// the aim can never make the fan slower than #255 there.
pub const HOT_HOLD_AIM_MARGIN_C: f32 = 1.0;
/// Issue #255: how fast the boost decays below the deadband, in percentage points per second.
/// The fall is much slower than the rise, so the fan gives the temperature time to come back.
pub const HOT_BOOST_DECAY: f32 = 0.25;
/// Issue #255 review: the largest tick delta the boost counts, in seconds. A stalled loop, a
/// debugger or a missed resume must not wind the integral term by minutes in one step.
pub const HOT_BOOST_MAX_DT_S: f32 = 2.0;
/// Issue #255 review: the boost's own upper bound, in percentage points (anti-windup). The
/// output is capped at 100 separately, so the term is still there when the curve later drops.
pub const HOT_BOOST_MAX: f32 = 100.0;
/// Issue #297: how often the hot-hold state may be logged per header. The loop runs at 1 Hz and
/// the duty can change on every tick, so a line per tick would bury the log; a change held back
/// by this interval is written by the first tick after it.
pub const HOT_LOG_MIN_INTERVAL: Duration = Duration::from_secs(5);
/// A gap between two curve updates longer than this (a missing sensor, a sleep) restarts the
/// smoothing from the current reading.
const CURVE_RESEED: Duration = Duration::from_secs(10);
/// How long the controller leaves the fan chip alone after a resume before it writes again.
/// Issue #29: a duty write that landed in the resume transition, while firmware still owned the
/// fan controller, read back the BIOS duty for the whole `READBACK_SETTLE` and tripped the safety
/// handback. The logged wake took about 2 s from the clock reset (Kernel-General 1) to the
/// Power-Troubleshooter line, so 5 s covers it with margin. UNKNOWN on real hardware: how long
/// the firmware really holds the controller; the next real wake settles it.
pub const RESUME_GRACE: Duration = Duration::from_secs(5);
/// A wall-clock gap between two ticks longer than this is a sleep whose power event never
/// reached the service (the tick is 1 s; 30 s leaves room for a stalled machine).
pub const TICK_GAP_RESUME: Duration = Duration::from_secs(30);

/// A suspend with no resume holds fan writes at most this many ticks (1 s each). Ticks only run
/// while the machine is awake, so 60 of them mean a resume notification never came; without the cap
/// a missed resume would freeze the fans at their last duty with no temperature read, and the chip
/// has no hardware watchdog (`HARDWARE_WATCHDOG`).
pub const SUSPEND_HOLD_CAP_TICKS: u32 = 60;

/// How many times a BIOS restore is retried a second apart when a header cannot be released
/// (#577 section 4, #923). Meanwhile the header keeps retrying slowly for as long as it is stuck.
pub const HOLD_RESTORE_RETRIES: u32 = 3;
/// The wait between retries after [`HOLD_RESTORE_RETRIES`], for as long as the header stays stuck.
pub const HOLD_RESTORE_SLOW: Duration = Duration::from_secs(30);

/// hardware_watchdog as settled from public sources (see the report): neither the nct6687d
/// driver nor LibreHardwareMonitor's NCT677X handling reaches a chip watchdog register.
pub const HARDWARE_WATCHDOG: Option<bool> = Some(false);

#[derive(Debug, thiserror::Error)]
pub enum FanError {
    #[error("{0}")]
    Validation(String),
    #[error("{0}")]
    NotFound(String),
    #[error("fan chip unavailable: {0}")]
    Unavailable(String),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    Store(#[from] StoreError),
}

impl From<FanValidationError> for FanError {
    fn from(e: FanValidationError) -> Self {
        Self::Validation(e.to_string())
    }
}

/// Per-header state that smooths a curve and holds its output steady (issue #17). A rise is
/// taken at once (a fan never lags a climbing temperature). Step down needs the smoothed temperature
/// to fall `CURVE_STEP_DOWN_DROP_C` below the peak since the last duty change and to stay
/// there for the smoothing time constant, or `CURVE_STEP_DOWN_HOLD` to pass.
#[derive(Default)]
struct CurveState {
    /// The mode this state was built for; a different curve starts it afresh.
    mode: Option<FanMode>,
    smoothed: Option<f32>,
    last_at: Option<Instant>,
    held: Option<u8>,
    /// The highest smoothed temperature since the last duty change. Every fall is measured
    /// from this peak, never from a value re-anchored by a step down, so a spike train
    /// cannot walk the duty down a few degrees at a time.
    peak: f32,
    changed_at: Option<Instant>,
    /// When the smoothed temperature first fell `CURVE_STEP_DOWN_DROP_C` below `peak`,
    /// while that fall lasts.
    below_since: Option<Instant>,
    /// Whether the hot floor (`runtime_floor`) is latched for this header. Issue #130: it engages
    /// on the first reading at or above the source's hot limit (not the fixed `HOT_TEMP_C` any
    /// more) and releases only after the temperature stays below the limit continuously for
    /// `CURVE_STEP_DOWN_HOLD`.
    hot_latched: bool,
    /// When the temperature first fell below the hot limit while the hot floor is latched.
    hot_below_since: Option<Instant>,
    /// Whether the fixed safety ceiling is latched: at or above the ceiling the header runs at
    /// 100 %, whatever the curve asks for. It releases with the same hold-time rule as the hot
    /// floor (issue #130).
    ceiling_latched: bool,
    /// When the temperature first fell below the ceiling while it is latched.
    ceiling_below_since: Option<Instant>,
    /// Issue #255: the closed-loop boost above the hot limit, in percentage points. It rises
    /// while the reference temperature is at or above the line and decays slowly below the
    /// deadband, so the header holds the line instead of sitting on a flat floor.
    hot_boost: f32,
    /// When the boost was last updated, for the tick delta. `None` before the first tick.
    boost_last_at: Option<Instant>,
    /// Issue #297: what the last hot-hold INFO line said, and when it was written. The line is
    /// written on a change, never more often than `HOT_LOG_MIN_INTERVAL`.
    hot_log: Option<HotLogLine>,
    hot_log_at: Option<Instant>,
}

/// Issue #297: the hot-hold state one log line described, so the next tick can tell whether
/// anything changed worth another line.
#[derive(Clone, PartialEq)]
struct HotLogLine {
    engaged: bool,
    asked: u8,
    reason: Option<String>,
}

impl CurveState {
    fn step(&mut self, points: &[CurvePoint], temp: f32, now: Instant) -> u8 {
        let dt = self.last_at.map(|t| now.saturating_duration_since(t));
        self.last_at = Some(now);
        match (self.smoothed, dt) {
            (Some(prev), Some(dt)) if dt <= CURVE_RESEED => {
                let dt = dt.as_secs_f32();
                self.smoothed = Some(if temp >= prev { temp } else { prev + (temp - prev) * dt / (CURVE_SMOOTHING_TAU_S + dt) });
            }
            _ => {
                self.smoothed = Some(temp);
                self.held = None;
            }
        }
        let smoothed = self.smoothed.unwrap_or(temp);
        // The peak rises with the temperature and is only reset by a duty change,
        // so a brief dip inside a spike still measures its fall from the real peak.
        self.peak = self.peak.max(smoothed);
        let raw = curve_percent(points, temp);
        let Some(held) = self.held else {
            self.set(raw, now);
            return raw;
        };
        // A rise is taken at once (issue #37, and Fan Control / BIOS Smart Fan step up
        // immediately): a fan must never lag a temperature that is climbing.
        if raw > held {
            self.set(raw, now);
            return raw;
        }
        let calm = curve_percent(points, smoothed);
        let waited = self.changed_at.is_none_or(|t| now.saturating_duration_since(t) >= CURVE_STEP_DOWN_HOLD)
            && calm.saturating_add(CURVE_STEP_DOWN_MIN_PERCENT) <= held;
        if calm < held && smoothed <= self.peak - CURVE_STEP_DOWN_DROP_C {
            if self.below_since.is_none() {
                self.below_since = Some(now);
            }
        } else {
            self.below_since = None;
        }
        // The fall must persist for the smoothing time constant: the average turns a
        // lone spike into about a degree, so a real cool-down looks like a steady
        // fall, not one tick below the line.
        let dwelled = self
            .below_since
            .is_some_and(|since| now.saturating_duration_since(since) >= Duration::from_millis((CURVE_SMOOTHING_TAU_S * 1000.0) as u64));
        if calm < held && (dwelled || waited) {
            self.set(calm, now);
            return calm;
        }
        held
    }

    fn set(&mut self, percent: u8, now: Instant) {
        self.held = Some(percent);
        // A duty change restarts the peak at the current smoothed temperature:
        // every fall after this is measured from here.
        self.peak = self.smoothed.unwrap_or_default();
        self.changed_at = Some(now);
        self.below_since = None;
    }

    /// Issue #297: whether this tick's hot-hold state is worth an INFO line, and records it.
    /// A line goes out on a change (engaged or released, the duty asked, or the reason), never
    /// more often than `HOT_LOG_MIN_INTERVAL`; a change held back by the interval is written by
    /// the first tick after it, because the state still differs from the last one written.
    fn wants_hot_log(&mut self, now: Instant, engaged: bool, asked: u8, reason: &Option<String>) -> bool {
        let state = HotLogLine { engaged, asked, reason: reason.clone() };
        if self.hot_log.as_ref() == Some(&state) {
            return false;
        }
        if self.hot_log_at.is_some_and(|at| now.saturating_duration_since(at) < HOT_LOG_MIN_INTERVAL) {
            return false;
        }
        self.hot_log = Some(state);
        self.hot_log_at = Some(now);
        true
    }

    /// Latches the hot floor: engages on every reading at or above `limit_c`, and releases only
    /// after the temperature stays below the limit for the curve's hold time. It is a floor
    /// under the curve, never a cap. A missing reading changes nothing.
    fn note_temp(&mut self, temp_c: Option<f32>, limit_c: f32, now: Instant) {
        note_latch(&mut self.hot_latched, &mut self.hot_below_since, temp_c, limit_c, now);
    }

    /// Latches the safety ceiling: engages on every reading at or above `ceiling_c`, and releases
    /// after the temperature stays below the ceiling for the same hold time as the hot floor
    /// (issue #130). A missing reading changes nothing.
    fn note_ceiling(&mut self, temp_c: Option<f32>, ceiling_c: f32, now: Instant) {
        note_latch(&mut self.ceiling_latched, &mut self.ceiling_below_since, temp_c, ceiling_c, now);
    }

    /// Issue #255: one tick of the hot-limit boost. `temp_c` is the reference temperature and
    /// `limit_c` the hot line. Issue #297 splits it two by whether the reading is at or above the
    /// line, which is where issue #255 started winding up:
    ///
    /// - **at or above the line** the loop winds up at issue #255's own rise,
    ///   `max(HOT_BOOST_MIN_RISE, HOT_BOOST_GAIN x degrees over the line)` points a second, or at
    ///   the aim-based rise (`HOT_BOOST_MIN_RISE + HOT_BOOST_GAIN x degrees over the aim`, a point
    ///   a second faster) when that is bigger — whichever it is, never slower than issue #255 was
    ///   at the same reading, and with **no ceiling**: a 35 °C excursion still winds up at 35+
    ///   points a second, as #255 did. Issue #297 review: a ceiling here made this branch answer a
    ///   real heat event slower than main did.
    /// - **below the line** the loop answers in proportion: `HOT_BOOST_GAIN_PER_C` points per
    ///   degree over the aim ([`HOT_HOLD_AIM_MARGIN_C`] under the line), so the answer rises to at
    ///   most ten points as the reading approaches the line, at [`HOT_BOOST_MIN_RISE`] a second,
    ///   and holds there rather than stepping down on noise (issue #17). This is the only place
    ///   the hold smooths: a reading at or under its line settles instead of climbing to full
    ///   speed, and every reading over the line gets #255's answer or faster.
    ///
    /// Below the aim by more than [`HOT_BOOST_DEADBAND_C`] the boost decays at
    /// [`HOT_BOOST_DECAY`], exactly as issue #255 did; inside that deadband it holds.
    ///
    /// While the safety ceiling is latched the boost is frozen: the ceiling already runs the
    /// header at 100 %. A missing reading keeps the boost through the short gap: the Curve arm
    /// holds its write and the Fixed arm keeps its duty until `SENSOR_LOSS_TIMEOUT_MS`. The Curve
    /// handback clears it; the Fixed arm drops it at the timeout and writes its plain duty again.
    fn note_boost(&mut self, temp_c: Option<f32>, limit_c: f32, now: Instant, ceiling_latched: bool) {
        if ceiling_latched {
            self.boost_last_at = Some(now);
            return;
        }
        let Some(temp) = temp_c else {
            // Issue #255 review: a gap shorter than the sensor-loss timeout keeps the boost.
            // The handback resets it when the loss is real.
            self.boost_last_at = Some(now);
            return;
        };
        let dt = self
            .boost_last_at
            .map_or(1.0, |previous| now.saturating_duration_since(previous).as_secs_f32())
            .min(HOT_BOOST_MAX_DT_S);
        self.boost_last_at = Some(now);
        let aim_c = limit_c - HOT_HOLD_AIM_MARGIN_C;
        let off_aim = temp - aim_c;
        if off_aim <= -HOT_BOOST_DEADBAND_C {
            self.hot_boost = (self.hot_boost - HOT_BOOST_DECAY * dt).max(0.0);
            return;
        }
        let over_line = temp - limit_c;
        if over_line >= 0.0 {
            // Issue #297 review: at or above the line the fan must never answer slower than issue
            // #255 did, at any reading. #255's rise is `max(1, degrees over)` a second with no
            // ceiling; the aim term is a point a second faster, and `max` keeps the promise even
            // if the constants move. Anti-windup bounds the term itself, never the output's
            // shortfall, so a curve that steps down while the source is still over the line keeps
            // the fan up.
            let main_rise = HOT_BOOST_MIN_RISE.max(HOT_BOOST_GAIN * over_line);
            let aim_rise = HOT_BOOST_MIN_RISE + HOT_BOOST_GAIN * off_aim;
            self.hot_boost = (self.hot_boost + main_rise.max(aim_rise) * dt).min(HOT_BOOST_MAX);
        } else if off_aim > 0.0 {
            // Below the line: the proportional answer, approached at no more than
            // HOT_BOOST_MIN_RISE a second and never past its own answer, so a reading that stays
            // under the line settles and holds instead of winding up (issue #17, #297).
            let target = HOT_BOOST_GAIN_PER_C * off_aim;
            if self.hot_boost < target {
                self.hot_boost = (self.hot_boost + HOT_BOOST_MIN_RISE * dt).min(target);
            }
        }
        // Inside the deadband, or at a target the loop already holds, nothing moves: a
        // temperature hovering under the line must not flip the duty (issue #17).
    }
}

/// One latched-over-a-line bookkeeping step, shared by the hot floor and the safety ceiling:
/// engage at once at or above `line_c`; release only after `CURVE_STEP_DOWN_HOLD` continuously
/// below `line_c`. The two add nothing the other lacks, so the rule lives in one place.
fn note_latch(latched: &mut bool, below_since: &mut Option<Instant>, temp_c: Option<f32>, line_c: f32, now: Instant) {
    let Some(temp) = temp_c else { return };
    if temp >= line_c {
        *latched = true;
        *below_since = None;
    } else if *latched {
        let since = *below_since.get_or_insert(now);
        if now.saturating_duration_since(since) >= CURVE_STEP_DOWN_HOLD {
            *latched = false;
            *below_since = None;
        }
    }
}

/// The hot-limit kind a mode reads: Fixed reads `fixed` (the kind of
/// [`FanController::fixed_source`]), a curve reads its source's kind, BIOS none.
fn mode_hot_kind(mode: &FanMode, fixed: HotKind) -> Option<HotKind> {
    match mode {
        FanMode::Bios => None,
        FanMode::Fixed { .. } => Some(fixed),
        FanMode::Curve { source, .. } => Some(source.hot_kind()),
    }
}

/// The hot-limit kind a mode reads, for latch preservation across an edit.
fn same_hot_kind(a: &FanMode, b: &FanMode, fixed: HotKind) -> bool {
    mode_hot_kind(a, fixed) == mode_hot_kind(b, fixed)
}

#[derive(Default)]
struct Slot {
    curve: CurveState,
    /// The mode this header was last driven in (issue #255). A change resets the boost: the
    /// closed loop starts over on a new mode.
    mode: Option<FanMode>,
    /// `Some(time)` while this service holds the header in manual mode.
    manual_since: Option<Instant>,
    /// Set by a safety or failure handback. Sticky until the user applies the header again.
    handed_back: bool,
    override_reason: Option<String>,
    /// The last duty this service wrote to the header, so a latched header with a
    /// missing reference temperature can hold it instead of writing a lower duty.
    last_written: Option<u8>,
    /// Failed automatic BIOS-return retries for this header outside safe start (#923).
    stuck_retries: u32,
    /// When the next automatic BIOS-return retry is due outside safe start.
    stuck_retry_at: Option<Instant>,
    /// Original safety reason while a failed hand-back is still retrying (#923).
    handback_reason: Option<String>,
    /// True only while a header is held back because its startup BIOS restore failed (#922, F2).
    /// Once the retry confirms BIOS control, the active profile is applied to it.
    startup_deferred: bool,
    /// #924: the header is to be taken over, and another program had the chip.
    apply_pending: bool,
    /// #924: since when every try at this header has found another program at the chip.
    busy_since: Option<Instant>,
}

/// Sleep and resume bookkeeping. Rust's `Instant` on Windows reads QueryPerformanceCounter, and the
/// std docs say it is "not specified whether system suspends count as elapsed time or not", so
/// `Instant` cannot tell a sleep from a short tick. `SystemTime` follows the wall clock, which the
/// OS sets from the RTC at resume, so a large `SystemTime` gap between ticks marks a sleep.
#[derive(Default)]
struct SleepState {
    /// Between a suspend event and the matching resume: no writes.
    suspended: bool,
    /// Ticks seen since the suspend event; bounds the hold (`SUSPEND_HOLD_CAP_TICKS`).
    held_ticks: u32,
    /// After a resume: no tick writes until this instant.
    grace_until: Option<Instant>,
    /// Headers to re-apply when the grace ends: those under manual control before the sleep, plus
    /// every header the user applied inside the window (held, not written, until then).
    reapply: BTreeSet<usize>,
    /// Wall-clock time of the previous tick, for the gap fallback.
    last_wall: Option<SystemTime>,
    /// Set by a resume; the service core takes it to refresh the daemon heartbeat clock.
    resumed: bool,
}

impl SleepState {
    fn in_window(&self, now: Instant) -> bool {
        self.suspended || self.grace_until.is_some_and(|until| now < until)
    }
}

/// Curve interpolation: linear between points, flat outside. Points must be sorted.
pub fn curve_percent(points: &[CurvePoint], temp: f32) -> u8 {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        // A curve with no points is not a valid mode; full speed is the safe answer.
        return 100;
    };
    if temp <= first.temp_c {
        return first.percent;
    }
    if temp >= last.temp_c {
        return last.percent;
    }
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if temp <= b.temp_c {
            let span = b.temp_c - a.temp_c;
            let t = if span > 0.0 { (temp - a.temp_c) / span } else { 0.0 };
            let value = f32::from(a.percent) + (f32::from(b.percent) - f32::from(a.percent)) * t;
            return value.round().clamp(0.0, 100.0) as u8;
        }
    }
    last.percent
}

/// Why the chip did not take a header over or take a duty.
enum ChipFault {
    /// Another program has the chip (#924). Tried again next tick.
    Busy,
    /// The chip did not do as asked: the header goes back to BIOS.
    Failed(String),
    /// #1145: a listed board lacks a temperature it needs before a takeover. Nothing was
    /// written; the header says why and is tried again.
    NotYet(String),
}

impl ChipFault {
    fn of(what: impl std::fmt::Display, error: io::Error) -> Self {
        if is_busy(&error) {
            Self::Busy
        } else {
            Self::Failed(format!("{what}: {error}"))
        }
    }
}

/// What a header that waits for the chip says once it has waited as long as a lost sensor.
const BUSY_REASON: &str = "another program is using the fan chip";

pub const GPU_WAITS_REASON: &str = "Your graphics card controls this fan until a motherboard fan passes the fan test.";

/// Issue #925: the reason the graphics fans report while there is no motherboard fan chip and
/// the advanced setting is off.
pub fn no_board_chip_reason(problem: Option<ChipProblem>) -> String {
    let cause = match problem {
        Some(ChipProblem::PawnIoUnavailable) => "The fan driver (PawnIO) is missing or did not load",
        Some(ChipProblem::ChipNotFound) => "No supported fan chip was found on this board",
        None => "No motherboard fan chip is available",
    };
    format!("{cause}, so graphics fans stay on automatic. An advanced setting can control them without it.")
}

/// Whether header `ch` of `chip` may be written (#1145). With no motherboard chip only the
/// advanced setting counts (#925). With one: nothing is written through any table but msi_alt1
/// (#1130); the checked board's headers are all allowed; a listed board's are those that passed
/// the fan test on that very board; any other board's are none. A graphics fan follows the
/// motherboard's: allowed as soon as one board header is.
pub(crate) fn header_writable(
    chip: &dyn FanChip,
    ch: usize,
    board: Option<&str>,
    bios_version: Option<&str>,
    tested: Option<&TestedBoard>,
    gpu_fans_without_board: bool,
) -> bool {
    let Some(spec) = chip.channels().get(ch) else { return false };
    if chip.map_name() == crate::gpu_fans::NVML_ONLY_MAP {
        return gpu_fans_without_board;
    }
    if chip.map_name() != MSI_ALT1_MAP.name || !spec.controllable() {
        return false;
    }
    if is_gpu_header(spec.id) {
        return chip.channels().iter().enumerate().any(|(other, c)| {
            !is_gpu_header(c.id) && header_writable(chip, other, board, bios_version, tested, gpu_fans_without_board)
        });
    }
    match board_class(board) {
        BoardClass::Owner => true,
        BoardClass::Listed => {
            tested.is_some_and(|tested| {
                tested.stands_for(board, bios_version, MSI_ALT1_MAP.version) && tested.headers.contains(spec.id)
            })
        }
        BoardClass::Unlisted => false,
    }
}

pub struct FanController {
    home: PathBuf,
    chip: Option<Box<dyn FanChip>>,
    chip_error: Option<String>,
    /// #580: the typed answer from the chip open, reported to the daemon in `FansStatus`.
    chip_problem: Option<ChipProblem>,
    /// #580: true once the open was tried, so `chip_problem: None` can be read as healthy.
    chip_checked: bool,
    temps: BTreeMap<TempSource, Box<dyn TempReader>>,
    config: FansFile,
    slots: Vec<Slot>,
    failed: BTreeSet<TempSource>,
    last_good: BTreeMap<TempSource, Instant>,
    temp_cache: BTreeMap<TempSource, f32>,
    /// Board sensors the last refresh could not read because another program had the chip.
    busy_sources: BTreeSet<TempSource>,
    bios_state: BiosState,
    /// Issue #1145: what the fan test saved in `chip.toml`.
    tested: Option<TestedBoard>,
    /// Headers that lost their pass to a fault stop since this service started. A driven one stays
    /// in `tested` until the next start, and must not be saved back from there.
    dropped_passes: BTreeSet<String>,
    /// The BIOS version the registry reports; `None` when it could not be read.
    bios_version: Option<String>,
    /// #1146: the fan test that runs now, or the last one.
    test: Option<fan_test::Session>,
    /// Where the blind round goes; random when `None`.
    test_seed: Option<u64>,
    /// The background app's last heartbeat.
    daemon_beat: Option<Instant>,
    #[cfg(debug_assertions)]
    test_on_owner_board: bool,
    /// Issue #1145: when the CPU temperature was last really read. Unlike `last_good` it is
    /// never moved without a reading.
    cpu_read_at: Option<Instant>,
    /// Issue #925: the advanced setting, as saved in `chip.toml`.
    gpu_fans_without_board: bool,
    /// Set by the service once the state file passes the owner check.
    state_trusted: bool,
    sleep: SleepState,
    /// Baseboard product from the registry probe (issue #128); `None` until probed.
    board_product: Option<String>,
    /// Headers the board does not route for `board_product` (issue #128), from the table in
    /// `board.rs`. Empty when the board is unknown.
    absent_headers: BTreeSet<String>,
    /// Per-header `available` overrides in `chip.toml` (issue #128): `true` says "show
    /// anyway", `false` says "not on my board". No entry means the table decides.
    header_overrides: BTreeMap<String, bool>,
    /// Issue #130: the rated maximum temperatures the hot lines are measured from. The CPU one
    /// is read from the CPU brand string; the GPU one is NVML's slowdown threshold. `None`
    /// means unknown: the spine's fallback takes over.
    cpu_rated_max_c: Option<f32>,
    gpu_rated_max_c: Option<f32>,
    /// The CPU brand string the rated maximum came from, for the startup hot-limits log.
    cpu_brand: Option<String>,
    /// Whether the one-time hot-limit line has been logged yet.
    hot_logged: bool,
    /// Safe start (#577): while this is on, every writer saves its config and `apply_header`
    /// refuses to drive a header. The gate sits there so profile, config, mode, override and
    /// resume reapply all reach it.
    hold: bool,
    /// What the last BIOS restore for the hold achieved. `None` while unknown, `Some(false)`
    /// while a header is still manual, `Some(true)` once every header is on BIOS control. `None`
    /// also once a board whose writes are not allowed has back what was taken over (#1085).
    fans_on_bios: Option<bool>,
    /// Headers whose last hand-back to BIOS failed: the status never calls them BIOS.
    stuck: BTreeSet<usize>,
    /// Failed restore attempts in this hold: the first `HOLD_RESTORE_RETRIES` retry quickly.
    hold_retries: u32,
    hold_retry_at: Option<Instant>,
    /// Issue #627: `fans.toml` was unreadable and could not be copied aside, so the file is left
    /// as the user wrote it. Every fan save is refused; the chip still works from memory.
    fans_write_refused: Option<String>,
    /// Saved files from a newer version and their stamps, which the status tells (#1103).
    newer_files: BTreeMap<String, String>,
    /// Issue #627: the same for `chip.toml` and its header overrides.
    chip_write_refused: Option<String>,
}

impl FanController {
    /// Builds the controller. No header may be written until the board's name is set
    /// ([`FanController::set_board_product`]), and on a listed board what the fan test found
    /// ([`FanController::set_tested_board`]). Call [`FanController::startup`] before the first tick.
    pub fn new(
        home: PathBuf,
        chip: Option<Box<dyn FanChip>>,
        chip_error: Option<String>,
        temps: BTreeMap<TempSource, Box<dyn TempReader>>,
        config: FansFile,
    ) -> Self {
        let headers = chip.as_ref().map_or(0, |c| c.channels().len());
        Self {
            home,
            chip,
            chip_error,
            chip_problem: None,
            chip_checked: false,
            temps,
            config,
            slots: (0..headers).map(|_| Slot::default()).collect(),
            failed: BTreeSet::new(),
            last_good: BTreeMap::new(),
            temp_cache: BTreeMap::new(),
            busy_sources: BTreeSet::new(),
            bios_state: BiosState::default(),
            tested: None,
            dropped_passes: BTreeSet::new(),
            bios_version: None,
            test: None,
            test_seed: None,
            daemon_beat: None,
            #[cfg(debug_assertions)]
            test_on_owner_board: false,
            cpu_read_at: None,
            gpu_fans_without_board: false,
            state_trusted: false,
            sleep: SleepState::default(),
            board_product: None,
            absent_headers: BTreeSet::new(),
            header_overrides: BTreeMap::new(),
            cpu_rated_max_c: None,
            gpu_rated_max_c: None,
            cpu_brand: None,
            hot_logged: false,
            hold: false,
            fans_on_bios: None,
            stuck: BTreeSet::new(),
            hold_retries: 0,
            hold_retry_at: None,
            fans_write_refused: None,
            newer_files: BTreeMap::new(),
            chip_write_refused: None,
        }
    }

    /// Loads the advanced setting saved in `chip.toml` (issue #925). Call it before
    /// [`FanController::startup`].
    pub fn set_saved_gpu_fans_without_board(&mut self, enabled: bool) {
        self.gpu_fans_without_board = enabled;
        if self.no_board_chip() {
            tracing::info!(enabled, "no motherboard fan chip: graphics fan control without it");
        }
    }

    /// Whether the open chip is the graphics card alone.
    fn no_board_chip(&self) -> bool {
        self.chip.as_ref().is_some_and(|c| c.map_name() == crate::gpu_fans::NVML_ONLY_MAP)
    }

    /// Issue #925: turns control of the graphics fans with no motherboard chip on or off. The
    /// setting is saved first, so a failed save changes nothing. On applies the active profile;
    /// off hands every driven header back to automatic and reports one that did not confirm
    /// (it stays marked and is retried). With a motherboard chip only the saved value changes.
    pub fn set_gpu_fans_without_board(&mut self, enabled: bool, now: Instant) -> Result<(), FanError> {
        // No chip open at all also covers a machine home that could not be secured: nothing is
        // read or written there.
        if self.chip.is_none() {
            return Err(FanError::Unavailable(
                self.chip_error.clone().unwrap_or_else(|| "no fan chip is attached".into()),
            ));
        }
        let path = paths::chip_path(&self.home);
        if let Some(why) = &self.chip_write_refused {
            return Err(FanError::Store(StoreError::Refused { path, why: why.clone() }));
        }
        let mut state = store::load_chip_state(&path)?;
        state.gpu_fans_without_board = enabled;
        store::save_chip_state(&path, &state)?;
        let was = std::mem::replace(&mut self.gpu_fans_without_board, enabled);
        tracing::info!(enabled, "graphics fan control without a motherboard fan chip saved");
        if !self.no_board_chip() {
            return Ok(());
        }
        if enabled {
            // Asking again for what is already on must not clear a safety hand-back.
            if !was {
                self.apply_profile(now);
            }
            return Ok(());
        }
        if self.fans_on_bios == Some(true) {
            self.fans_on_bios = None;
        }
        self.sleep.reapply.clear();
        for ch in 0..self.slots.len() {
            self.release(ch, "graphics fan control without a motherboard chip turned off", now);
        }
        if !self.stuck.is_empty() {
            return Err(FanError::Unavailable(
                "the setting is off, but a graphics fan did not confirm automatic control; retrying".into(),
            ));
        }
        Ok(())
    }

    /// Records the chip open's answer (#580 R13). Called by the service once it has tried the
    /// chip; a controller built in a test with no open stays unchecked.
    pub fn set_chip_open(&mut self, problem: Option<ChipProblem>, checked: bool) {
        self.chip_problem = problem;
        self.chip_checked = checked;
    }

    /// Sets the baseboard product the service probed at startup (issue #128) and recomputes
    /// which headers the per-board table says this board does not route.
    pub fn set_board_product(&mut self, product: Option<String>) {
        if let Some(p) = &product {
            tracing::info!(board = %p, "baseboard product read at startup");
        }
        self.absent_headers = crate::board::absent_headers_for(product.as_deref());
        self.board_product = product;
    }

    /// Sets the BIOS version the service read at startup: a test result stands for one version.
    pub fn set_bios_version(&mut self, version: Option<String>) {
        self.bios_version = version;
    }

    /// Loads what the fan test saved in `chip.toml` (#1145). Call it before
    /// [`FanController::startup`].
    pub fn set_tested_board(&mut self, tested: Option<TestedBoard>) {
        self.tested = tested;
    }

    /// Whether this controller may write header `ch` (see [`header_writable`]).
    pub fn may_write(&self, ch: usize) -> bool {
        self.chip.as_deref().is_some_and(|chip| {
            let board = self.board_product.as_deref();
            let bios = self.bios_version.as_deref();
            header_writable(chip, ch, board, bios, self.tested.as_ref(), self.gpu_fans_without_board)
        })
    }

    /// Whether every header that could be driven may be written.
    fn may_write_all(&self) -> bool {
        self.chip.as_ref().is_some_and(|chip| {
            chip.channels().iter().enumerate().all(|(ch, spec)| !spec.controllable() || self.may_write(ch))
        })
    }

    /// #1145: a motherboard header on a listed board is driven only beside a CPU temperature.
    /// The checked board keeps a Fixed duty without one, as it did.
    fn needs_cpu(&self, ch: usize) -> bool {
        board_class(self.board_product.as_deref()) == BoardClass::Listed
            && self.chip.as_ref().and_then(|c| c.channels().get(ch)).is_some_and(|spec| !is_gpu_header(spec.id))
    }

    fn cpu_fresh(&self, now: Instant) -> bool {
        self.cpu_read_at.is_some_and(|at| now.saturating_duration_since(at) < Duration::from_millis(SENSOR_LOSS_TIMEOUT_MS))
    }

    /// One reading of a sensor, kept like a tick's.
    fn read_into_cache(&mut self, source: TempSource, now: Instant) {
        if let Some(value) = self.read_temp(&source) {
            if source == TempSource::Cpu {
                self.cpu_read_at = Some(now);
            }
            self.last_good.insert(source.clone(), now);
            self.temp_cache.insert(source, value);
        }
    }

    /// Loads the per-header `available` overrides saved in `chip.toml` (issue #128).
    pub fn set_header_overrides(&mut self, overrides: BTreeMap<String, bool>) {
        self.header_overrides = overrides;
    }

    /// Sets the rated maximum temperatures (issue #130). The CPU one is the sensor's own when it
    /// can read it (Intel, #1131), else looked up by `cpu_brand`, the brand string the service
    /// read from the hardware; `gpu_max_c` is NVML's slowdown threshold. Tests set
    /// either through the same setters with fake values.
    pub fn set_rated(&mut self, cpu_brand: Option<&str>, gpu_max_c: Option<f32>) {
        let read = self.temps.get(&TempSource::Cpu).and_then(|sensor| sensor.rated_max_c());
        self.cpu_rated_max_c = read.or_else(|| cpu_brand.and_then(rated_cpu_max_c));
        self.cpu_brand = cpu_brand.map(str::to_string);
        self.gpu_rated_max_c = gpu_max_c;
        self.hot_logged = false;
    }

    /// Sets the GPU rated maximum (NVML slowdown). Tests go through the fake that carries the
    /// value: `FakeGpuFans::slowdown_threshold_c`.
    pub fn set_gpu_rated_max_c(&mut self, gpu_max_c: Option<f32>) {
        self.gpu_rated_max_c = gpu_max_c;
        self.hot_logged = false;
    }

    /// The config the controller runs on: `fans.toml` as loaded and corrected
    /// (`correct_hot_limits`, #225), plus every change since (#295: the daemon starts each
    /// whole-config push from this).
    pub fn config(&self) -> &FansFile {
        &self.config
    }

    /// Sets the CPU rated maximum from a brand string (tests can set the brand directly).
    pub fn set_cpu_brand(&mut self, cpu_brand: Option<&str>) {
        self.cpu_rated_max_c = cpu_brand.and_then(rated_cpu_max_c);
        self.cpu_brand = cpu_brand.map(str::to_string);
        self.hot_logged = false;
    }

    /// Issue #225: corrects the hot limits loaded from `fans.toml`, in memory. A hand-edited value
    /// under `HOT_LIMIT_MIN_C` is raised to it, the line the runtime clamp in `hot_limit_status`
    /// has always enforced for it, so a typo never loosens the limit. A value over the settable
    /// maximum, or not a finite number, falls back to the automatic line (stricter than the
    /// maximum it would otherwise be clamped to). Each correction logs a WARN naming the value;
    /// the other limits and the rest of the file load as written. Call it after the rated maxima
    /// are set (`set_rated`), because the settable range depends on them.
    ///
    /// The file is not rewritten: saving would drop its comments and any key the schema does not
    /// know, and the owner's edit is theirs to fix. The WARN repeats on every start until they do.
    pub fn correct_hot_limits(&mut self) {
        for kind in [HotKind::Cpu, HotKind::Gpu, HotKind::Board] {
            let Some(celsius) = self.config.hot_limits.get(kind) else { continue };
            let max = hot_limit_status(kind, &self.config.hot_limits, self.rated_for(kind)).max_settable_c;
            // Below the minimum first, so `-inf` lands on the minimum the runtime clamp has always
            // given it, never on the hotter automatic line. NaN fails both comparisons below and
            // falls to automatic, stricter than the NaN the runtime clamp would pass through.
            let corrected = if celsius < HOT_LIMIT_MIN_C {
                tracing::warn!(?kind, celsius, min = HOT_LIMIT_MIN_C, "fans.toml has a hot limit below its allowed range; using the minimum (fans.toml is left as written)");
                Some(HOT_LIMIT_MIN_C)
            } else if !celsius.is_finite() || celsius > max {
                tracing::warn!(?kind, celsius, max, "fans.toml has a hot limit above its allowed range; using the automatic one (fans.toml is left as written)");
                None
            } else {
                continue;
            };
            match kind {
                HotKind::Cpu => self.config.hot_limits.cpu_c = corrected,
                HotKind::Gpu => self.config.hot_limits.gpu_c = corrected,
                HotKind::Board => self.config.hot_limits.board_c = corrected,
            }
        }
    }

    /// Issue #912: repairs curve temperatures loaded from `fans.toml`, in memory, as
    /// [`correct_hot_limits`](Self::correct_hot_limits) corrects the hot limits. The file must
    /// still load and the fans must still be driven, so a curve a save would refuse is repaired
    /// by [`repaired_fan_mode`] toward the FASTER fan, never slower and never to BIOS, and each
    /// repaired header logs one WARN naming it.
    ///
    /// Before the first repaired config can be saved over `fans.toml`, the file as written is
    /// copied aside beside it ([`store::set_aside`], one fixed name per distinct bytes) and the
    /// WARN names the copy; a later save of any header then cannot be the only thing keeping
    /// the owner's bytes. If the copy cannot be written the curve is still repaired and driven,
    /// and the WARN says the copy could not be made.
    pub fn correct_curve_temps(&mut self) {
        let fans_path = paths::fans_path(&self.home);
        let mut aside: Option<Result<PathBuf, String>> = None;
        for profile in &mut self.config.profiles {
            for (header, mode) in &mut profile.headers {
                let Some(repaired_mode) = repaired_fan_mode(mode) else { continue };
                let FanMode::Curve { points, .. } = mode else { continue };
                let bad: Vec<String> = points.iter().filter(|p| !curve_temp_ok(p.temp_c)).map(|p| p.temp_c.to_string()).collect();
                if aside.is_none() {
                    aside = Some(store::set_aside(&fans_path).map_err(|e| e.to_string()));
                }
                let keeping = match aside.as_ref().expect("the copy was just attempted") {
                    Ok(copy) => format!("the file as written was copied aside to {}", copy.display()),
                    Err(e) => format!("the file as written could not be copied aside ({e}); it is repaired anyway"),
                };
                tracing::warn!(
                    profile = %profile.name,
                    header = %header,
                    bad = %bad.join(", "),
                    "fans.toml has a curve temperature outside -40 to 150 °C or not a number; the curve is repaired toward a faster fan ({keeping})"
                );
                *mode = repaired_mode;
            }
        }
    }

    /// The rated maximum for a hot kind, when known. Board sensors have no part maximum.
    fn rated_for(&self, kind: HotKind) -> Option<f32> {
        match kind {
            HotKind::Cpu => self.cpu_rated_max_c,
            HotKind::Gpu => self.gpu_rated_max_c,
            HotKind::Board => None,
        }
    }

    /// The hot line in force per kind, for [`FanController::status`]. Logs the lines once, at
    /// the first call after the rated maxima are known (issue #130).
    pub fn hot_statuses(&mut self) -> Vec<HotLimitStatus> {
        if !self.hot_logged {
            let cpu = hot_limit_status(HotKind::Cpu, &self.config.hot_limits, self.rated_for(HotKind::Cpu));
            let gpu = hot_limit_status(HotKind::Gpu, &self.config.hot_limits, self.rated_for(HotKind::Gpu));
            let board = hot_limit_status(HotKind::Board, &self.config.hot_limits, None);
            let rated = |s: &HotLimitStatus| {
                let origin = if s.user_set { "set by you" } else { "automatic" };
                match s.rated_max_c {
                    Some(r) => format!("{origin}, rated {r:.0} °C"),
                    None => origin.to_string(),
                }
            };
            tracing::info!(
                "the hot limits are CPU {} °C ({}) [{}], GPU {} °C ({}), board {} °C",
                cpu.limit_c, rated(&cpu), self.cpu_brand.as_deref().unwrap_or("unknown CPU"),
                gpu.limit_c, rated(&gpu), board.limit_c,
            );
            self.hot_logged = true;
        }
        [HotKind::Cpu, HotKind::Gpu, HotKind::Board]
            .iter()
            .map(|kind| hot_limit_status(*kind, &self.config.hot_limits, self.rated_for(*kind)))
            .collect()
    }

    /// Whether `header` is routed on this board: a `chip.toml` override wins both ways,
    /// otherwise the per-board table decides (issue #128).
    pub fn header_available(&self, header: &str) -> bool {
        if let Some(available) = self.header_overrides.get(header) {
            return *available;
        }
        !self.absent_headers.contains(header)
    }

    /// Whether the chip reports `header` right now: a board channel, or a graphics fan when the
    /// graphics card answers. With no chip, no header is reported.
    fn header_reported(&self, header: &str) -> bool {
        self.chip.as_ref().is_some_and(|chip| chip.channels().iter().any(|c| c.id == header))
    }

    /// Marks a header available ("show anyway") or absent ("not on my board") and persists
    /// it in `chip.toml` (issue #128, decision 3). A header marked absent is returned to
    /// BIOS here, and never written afterwards.
    ///
    /// "Show anyway" only says the header is on this board: it is not written here, and the
    /// header is written when the owner gives it a mode. The pipe request that reaches this
    /// is `PipeRequest::SetHeaderAvailability` (issue #146).
    pub fn set_header_override(&mut self, header: &str, available: bool) -> Result<(), FanError> {
        self.check_known_header(header)?;
        // Build the new map and save it first: a failed save changes nothing in memory
        // and writes nothing to the chip (issue #146 review S1).
        let mut next = self.header_overrides.clone();
        next.insert(header.to_string(), available);
        self.save_header_overrides_with(&next)?;
        self.header_overrides = next;
        tracing::info!(header, available, "header availability override saved");
        self.test_stop("A fan header was changed.", Instant::now());
        if !available {
            if let Some(ch) = self.channel_of(header) {
                self.release(ch, "header marked not on this board", Instant::now());
            }
        }
        Ok(())
    }

    /// Takes the owner's word off a header (issue #146): the key leaves `header_overrides`,
    /// `chip.toml` is saved and the per-board table decides again, as if no word had ever
    /// been given. If the board table hides the header it is released to BIOS; if the
    /// board routes it the active profile's mode for it resumes (or BIOS if the profile
    /// says BIOS), via `apply_header`.
    pub fn clear_header_override(&mut self, header: &str, now: Instant) -> Result<(), FanError> {
        self.check_known_header(header)?;
        // Save first, mutate after: a failed save changes nothing in memory.
        let mut next = self.header_overrides.clone();
        next.remove(header);
        self.save_header_overrides_with(&next)?;
        self.header_overrides = next;
        tracing::info!(header, "the header availability override was cleared");
        self.test_stop("A fan header was changed.", now);
        if self.header_available(header) {
            if let Some(ch) = self.channel_of(header) {
                self.apply_header(ch, now);
            }
        } else if let Some(ch) = self.channel_of(header) {
            self.release(ch, "header cleared to a board-hidden header", now);
        }
        Ok(())
    }

    /// The chip channel index for a header id, when the chip has it.
    fn channel_of(&self, header: &str) -> Option<usize> {
        self.chip.as_ref().and_then(|c| c.channels().iter().position(|s| s.id == header))
    }

    /// Refuses a header the chip does not have. A header the chip reads is known, whatever
    /// the board routes: the table decides that, the owner does not. With no chip every
    /// header is refused: there is no channel list to know it from.
    fn check_known_header(&self, header: &str) -> Result<(), FanError> {
        match self.chip.as_ref() {
            Some(chip) if chip.channels().iter().any(|c| c.id == header) => Ok(()),
            _ => Err(FanError::Validation(format!("unknown header {header}"))),
        }
    }

    /// Writes the per-header overrides back to `chip.toml`.
    fn save_header_overrides_with(&self, overrides: &BTreeMap<String, bool>) -> Result<(), FanError> {
        let path = paths::chip_path(&self.home);
        if let Some(why) = &self.chip_write_refused {
            return Err(FanError::Store(StoreError::Refused { path, why: why.clone() }));
        }
        let mut state = store::load_chip_state(&path)?;
        state.header_overrides = overrides.clone();
        store::save_chip_state(&path, &state)?;
        Ok(())
    }

    /// Whether this controller may write any header.
    pub fn writes_allowed(&self) -> bool {
        (0..self.slots.len()).any(|ch| self.may_write(ch))
    }

    /// Whether `bios-state.json` passed the owner check. Startup reads it only then.
    pub fn set_state_trusted(&mut self, trusted: bool) {
        self.state_trusted = trusted;
    }

    /// Issue #627: `fans.toml` could not be read and could not be copied aside, so this run
    /// refuses every save to it. The file stays exactly as the user left it.
    pub fn refuse_fans_writes(&mut self, why: String) {
        tracing::error!(%why, "fans.toml writes are refused for this run; the file is left as it is");
        self.fans_write_refused = Some(why);
    }

    /// Issue #1103: saved files from a newer version. The status says so from the start.
    pub fn set_newer_files(&mut self, files: BTreeMap<String, String>) {
        self.newer_files = files;
    }

    /// Issue #627: the same refusal for `chip.toml` (the per-header overrides).
    pub fn refuse_chip_writes(&mut self, why: String) {
        tracing::error!(%why, "chip.toml writes are refused for this run; the file is left as it is");
        self.chip_write_refused = Some(why);
    }

    /// Why the fan chip is unavailable, if it is (set at startup, logged then).
    pub fn chip_error(&self) -> Option<&str> {
        self.chip_error.as_deref()
    }

    pub fn boot_color(&self) -> Option<Rgb8> {
        self.config.boot_color
    }

    pub fn active_profile(&self) -> &str {
        &self.config.active_profile
    }

    /// Reads `bios-state.json` only when it passed the owner check (see `set_state_trusted`).
    fn read_state(&self, path: &std::path::Path) -> Result<BiosState, StoreError> {
        if self.state_trusted {
            store::load_bios_state(path)
        } else {
            Ok(BiosState::default())
        }
    }

    /// Restores BIOS (see [`FanController::restore_all`]), then applies the active profile. A `bios-state.json`
    /// left by an earlier run is logged as an unclean exit.
    pub fn startup(&mut self, now: Instant) {
        self.startup_in_mode(now, false);
    }

    /// As [`FanController::startup`], but in safe start the profile is not applied at all and
    /// the hold begins at once: the service decides the mode before this call, so there is no
    /// window where a fan is driven before the hold (#577 R12).
    pub fn startup_in_mode(&mut self, now: Instant, safe: bool) {
        let path = paths::bios_state_path(&self.home);
        match self.read_state(&path) {
            Ok(previous) if !previous.headers.is_empty() => {
                let names: Vec<&String> = previous.headers.keys().collect();
                tracing::warn!(headers = ?names, "bios-state.json present: an earlier run did not restore BIOS; restoring now");
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "cannot read bios-state.json; restoring every header anyway"),
        }
        // A header this service took over goes back even while unconfirmed: it must never stay
        // manual because the map is unconfirmed. Applying the profile is not allowed then.
        let restored = self.restore_all("startup: BIOS before any profile");
        if safe {
            // The hold goes on also after a failed restore: it keeps retrying, and the profile
            // is not applied in safe start.
            tracing::info!(restored, "safe start: the profile is held until safe start ends");
            self.enter_hold(now);
            return;
        }
        if !self.writes_allowed() {
            if !restored {
                self.schedule_stuck_retries(now, false);
            }
            tracing::warn!("fan writes are not allowed on this board: the profile is not applied");
            return;
        }
        if !restored {
            // Issue #922: one header failing to hand back at startup no longer turns off the
            // whole profile. Failed headers stay marked not on BIOS with their reason and retry
            // (and apply the active profile once confirmed back on BIOS); headers that restored
            // cleanly still follow the profile.
            self.schedule_stuck_retries(now, true);
            tracing::error!(
                stuck = ?self.stuck,
                "BIOS restore incomplete: failed header(s) stay held and retrying; applying the profile to the rest"
            );
            for ch in 0..self.slots.len() {
                if !self.stuck.contains(&ch) {
                    self.apply_header(ch, now);
                }
            }
            return;
        }
        self.apply_profile(now);
    }

    /// The one place the hold follows the start mode (#577): safe start holds, normal releases
    /// and applies the profile again. A call that changes nothing does nothing.
    pub fn sync_hold(&mut self, mode: SafeStartMode, now: Instant) {
        match (mode, self.hold) {
            (SafeStartMode::Safe, false) => self.enter_hold(now),
            (SafeStartMode::Normal, true) => self.leave_hold(now),
            _ => {}
        }
    }

    /// Turns the hold on and asks every header for BIOS control. A failed header keeps its
    /// `manual_since`, so `tick` still drives it and it is never left at a fixed duty; the
    /// restore is retried once a second [`HOLD_RESTORE_RETRIES`] times, then every
    /// [`HOLD_RESTORE_SLOW`] until it works or the hold ends.
    pub fn enter_hold(&mut self, now: Instant) {
        self.hold = true;
        self.hold_retries = 0;
        self.hold_retry_at = None;
        self.test_stop("Safe start came on.", now);
        self.try_release(now);
    }

    /// Turns the hold off and applies the saved profile, which every writer path has kept
    /// current while it was on (#577 section 4). Any header still stuck (for example when the
    /// channel map is unconfirmed, so `apply_profile` does nothing) is scheduled to retry (#923).
    /// A header the profile drives again is no longer waiting for BIOS: a retry must not release it.
    pub fn leave_hold(&mut self, now: Instant) {
        self.hold = false;
        self.fans_on_bios = None;
        self.hold_retry_at = None;
        self.hold_retries = 0;
        self.apply_profile(now);
        for ch in self.stuck.iter().copied().collect::<Vec<_>>() {
            if self.driven(ch) {
                self.stuck.remove(&ch);
                continue;
            }
            if let Some(slot) = self.slots.get_mut(ch) {
                if slot.stuck_retry_at.is_none() {
                    slot.stuck_retries = 0;
                    slot.stuck_retry_at = Some(now + Duration::from_secs(1));
                }
            }
        }
    }

    pub fn hold_active(&self) -> bool {
        self.hold
    }

    /// Whether `tick` drives this header with a fixed duty or a curve.
    fn driven(&self, ch: usize) -> bool {
        self.may_write(ch)
            && self.slots.get(ch).is_some_and(|slot| slot.manual_since.is_some() && !slot.handed_back)
            && !matches!(self.desired(ch), FanMode::Bios)
            && self
                .chip
                .as_ref()
                .and_then(|c| c.channels().get(ch))
                .is_some_and(|spec| self.header_available(spec.id))
    }

    pub fn fans_on_bios(&self) -> Option<bool> {
        self.fans_on_bios
    }

    /// One restore attempt, due when `now` reaches the retry time. The result is what the
    /// banner reports: `Some(true)` only when every controllable header went back to BIOS, and
    /// `None` when writes are not allowed: the headers nobody took over were never checked (#1085).
    fn try_release(&mut self, now: Instant) {
        if self.hold_retry_at.is_some_and(|at| now < at) {
            return;
        }
        self.hold_retry_at = None;
        if self.restore_all("safe start") {
            self.fans_on_bios = self.may_write_all().then_some(true);
        } else {
            self.fans_on_bios = Some(false);
            self.hold_retries = self.hold_retries.saturating_add(1);
            // Quickly at first, then slowly for as long as the hold lasts.
            let wait = if self.hold_retries <= HOLD_RESTORE_RETRIES {
                Duration::from_secs(1)
            } else {
                HOLD_RESTORE_SLOW
            };
            self.hold_retry_at = Some(now + wait);
        }
    }

    /// The headers [`FanController::restore_all`] hands back (see [`headers_to_release`]).
    fn headers_held(&self) -> Vec<usize> {
        let Some(chip) = self.chip.as_deref() else { return Vec::new() };
        let path = paths::bios_state_path(&self.home);
        // `None`: the file is there and cannot be read or believed.
        let record = match path.try_exists() {
            Ok(false) => Some(BiosState::default()),
            _ if self.state_trusted => store::load_bios_state(&path).ok(),
            _ => None,
        };
        headers_to_release(chip, |ch| self.may_write(ch), record.as_ref(), |ch, id| {
            self.bios_state.headers.contains_key(id)
                || self.slots.get(ch).is_some_and(|slot| slot.manual_since.is_some())
                || self.stuck.contains(&ch)
        })
    }

    /// Returns headers to BIOS control, then clears the saved state: every controllable header
    /// when writes are allowed, otherwise only those this service took over (#1085).
    /// Failures are logged per header; the rest still get restored. Writes only the fan-mode
    /// register, and only to clear a header's manual bit (auto), so it runs while unconfirmed.
    /// Returns true only when every header it had to hand back and every motherboard header named in
    /// `bios-state.json` was confirmed back on BIOS by a read. Missing graphics-card headers are
    /// logged and dropped so a replaced card or absent NVML never blocks restore (#923). With no
    /// chip, a missing motherboard header, or after any failure, `bios-state.json` stays on disk
    /// and the result is false.
    pub fn restore_all(&mut self, reason: &str) -> bool {
        // The service stops, or a restore was asked for: the header a test holds is in
        // `bios_state`, so it goes back below with the rest.
        self.test_abandon("The background service stopped the test.");
        let mut any_failed = self.chip.is_none();
        let held = self.headers_held();
        let mut released: Vec<(usize, &'static str)> = Vec::new();
        let mut failed: Vec<(usize, &'static str, Option<u8>, String)> = Vec::new();
        let mut missing_board = Vec::new();
        let mut missing_gpu = Vec::new();
        if let Some(chip) = self.chip.as_mut() {
            for (ch, spec) in chip.channels().iter().enumerate() {
                if !held.contains(&ch) {
                    continue;
                }
                match return_to_bios(chip.as_mut(), ch) {
                    Ok(()) => {
                        released.push((ch, spec.id));
                        tracing::info!(header = spec.id, reason, "header returned to BIOS control");
                    }
                    Err(e) => {
                        any_failed = true;
                        let duty = chip.read_duty_percent(ch).ok().flatten();
                        failed.push((ch, spec.id, duty, e.clone()));
                        tracing::error!(header = spec.id, error = %e, reason, "could not return header to BIOS");
                    }
                }
            }
            let (board, gpu) = missing_saved_headers(&self.bios_state, chip.as_ref());
            missing_board.extend(board);
            missing_gpu.extend(gpu);
        }
        if self.state_trusted {
            let path = paths::bios_state_path(&self.home);
            if let Ok(disk) = self.read_state(&path) {
                // Issue #922 (F1): keep unconfirmed entries from disk in `self.bios_state` so a
                // later `engage` or `remove_saved_header` never overwrites and erases them.
                if self.bios_state.board.is_none() {
                    self.bios_state.board = disk.board.clone();
                }
                for (id, entry) in &disk.headers {
                    self.bios_state.headers.entry(id.clone()).or_insert_with(|| entry.clone());
                }
                if let Some(chip) = self.chip.as_ref() {
                    let (board, gpu) = missing_saved_headers(&disk, chip.as_ref());
                    for id in board {
                        if !missing_board.contains(&id) {
                            missing_board.push(id);
                        }
                    }
                    for id in gpu {
                        if !missing_gpu.contains(&id) {
                            missing_gpu.push(id);
                        }
                    }
                }
            }
        }
        if !missing_gpu.is_empty() {
            tracing::warn!(headers = ?missing_gpu, reason, "saved graphics-card header(s) absent from the opened chip; dropping them");
            for id in &missing_gpu {
                self.bios_state.headers.remove(id);
            }
        }
        if !missing_board.is_empty() {
            any_failed = true;
            tracing::error!(headers = ?missing_board, reason, "saved motherboard header(s) not present on the opened chip; keeping bios-state.json");
        }
        // #577: a header that could not be released keeps `manual_since`. Clearing it on
        // failure would stop `tick` from driving it and leave it stuck at its last duty.
        for (ch, id) in released {
            self.slots[ch].manual_since = None;
            self.slots[ch].stuck_retries = 0;
            self.slots[ch].stuck_retry_at = None;
            self.slots[ch].startup_deferred = false;
            // The "could not return" note goes once it did; a safety reason behind it comes back.
            let reason = self.slots[ch].handback_reason.take();
            if self.stuck.remove(&ch) {
                self.slots[ch].override_reason = reason;
            }
            self.bios_state.headers.remove(id);
        }
        for (ch, id, duty, err) in failed {
            // A header the safety logic had handed back keeps its reason for when this works again.
            if self.stuck.insert(ch) && self.slots[ch].handed_back {
                self.slots[ch].handback_reason = self.slots[ch].override_reason.take();
            }
            self.bios_state
                .headers
                .entry(id.to_string())
                .or_insert(SavedHeader { manual: true, duty_percent: duty });
            if let Some(slot) = self.slots.get_mut(ch) {
                slot.override_reason = Some(format!("could not return to BIOS: {err}"));
            }
        }
        if any_failed {
            // A header may still be manual: keep bios-state.json so the next start restores it.
            tracing::error!(reason, "keeping bios-state.json: nothing or not every header was handed back");
            return false;
        }
        self.bios_state = BiosState::default();
        if let Err(e) = store::remove_bios_state(&paths::bios_state_path(&self.home)) {
            tracing::error!(error = %e, "could not remove bios-state.json");
        }
        true
    }

    /// Restores BIOS from the saved state. Used by `--restore-bios` and by the panic hook, which
    /// run without a controller. A controllable header goes back when `writable` says so or the
    /// saved state names it, and every one when that state is damaged (#1085).
    /// Returns how many were restored; 0 is a success.
    /// Fails and keeps `bios-state.json` when any saved motherboard header is absent from the
    /// opened chip (for example, the motherboard chip failed to open while NVML worked, #923).
    /// Absent graphics-card headers are logged and dropped so a replaced card or absent NVML
    /// never blocks uninstall.
    pub fn restore_from_file(
        home: &std::path::Path,
        chip: &mut dyn FanChip,
        writable: impl Fn(usize) -> bool,
    ) -> io::Result<usize> {
        let path = paths::bios_state_path(home);
        let loaded = store::load_bios_state(&path);
        let held = headers_to_release(chip, writable, loaded.as_ref().ok(), |_, _| false);
        let count = restore_channels(chip, &held)?;
        let saved = match loaded {
            Ok(saved) => saved,
            // Every motherboard header was just handed back, so a damaged record hides nothing.
            Err(e) if chip.channels().iter().any(|c| c.controllable() && !is_gpu_header(c.id)) => {
                tracing::warn!(error = %e, "bios-state.json is damaged; every header was handed back, removing it");
                BiosState::default()
            }
            Err(e) => return Err(io::Error::other(format!("could not read bios-state.json (kept it): {e}"))),
        };
        let (missing_board, missing_gpu) = missing_saved_headers(&saved, chip);
        if !missing_gpu.is_empty() {
            tracing::warn!(headers = ?missing_gpu, "saved graphics-card header(s) absent from the opened chip; dropping them");
        }
        if !missing_board.is_empty() {
            tracing::error!(headers = ?missing_board, "saved motherboard header(s) not present on the opened chip; keeping bios-state.json");
            return Err(io::Error::other(format!(
                "could not restore saved motherboard header(s) not present on the opened chip: {}",
                missing_board.join(", ")
            )));
        }
        store::remove_bios_state(&path).map_err(|e| io::Error::other(e.to_string()))?;
        Ok(count)
    }

    /// Hands every controllable header to auto and touches no file. Used when the machine home
    /// could not be secured (it may be a junction), so no file operation happens there.
    /// Tries every header even if an earlier one fails, and reports all failures at the end (#922).
    pub fn restore_chip_only(chip: &mut dyn FanChip) -> io::Result<usize> {
        // The saved state is not read here: every controllable header is set to auto regardless.
        let every = headers_to_release(chip, |_| true, None, |_, _| false);
        restore_channels(chip, &every)
    }

    fn desired(&self, ch: usize) -> FanMode {
        let Some(id) = self.chip.as_ref().and_then(|c| c.channels().get(ch)).map(|c| c.id) else {
            return FanMode::Bios;
        };
        self.config
            .profiles
            .iter()
            .find(|p| p.name == self.config.active_profile)
            .and_then(|p| p.headers.get(id).cloned())
            .unwrap_or(FanMode::Bios)
    }

    /// Applies the active profile to every header.
    pub fn apply_profile(&mut self, now: Instant) {
        for ch in 0..self.slots.len() {
            self.apply_header(ch, now);
        }
    }

    fn apply_header(&mut self, ch: usize, now: Instant) {
        // #1146: while the fan test runs, nothing else writes. A change is saved and applied when
        // it ends.
        if ch >= self.slots.len() || !self.may_write(ch) || self.test_active() {
            return;
        }
        self.slots[ch].apply_pending = false;
        let header = self.chip.as_ref().and_then(|c| c.channels().get(ch)).map(|s| s.id.to_string());
        if let Some(id) = header.as_deref() {
            if !self.header_available(id) {
                tracing::info!(header = id, "header not on this board: skipped");
                return;
            }
        }
        if self.hold {
            // #577: every writer saves its config before it reaches this gate. Nothing is
            // written to the chip until safe start ends, and the status says so.
            if matches!(self.desired(ch), FanMode::Bios) {
                // Asking for BIOS is not driving: a header the hold could not release is
                // released now and never left at its last duty.
                self.release(ch, "mode set to BIOS during safe start", now);
                if self.stuck.is_empty() && self.fans_on_bios == Some(false) {
                    self.fans_on_bios = self.may_write_all().then_some(true);
                    self.hold_retry_at = None;
                }
            } else {
                tracing::info!(header = header.as_deref().unwrap_or("?"), "edit saved; applies when safe start ends");
            }
            return;
        }
        if self.sleep.in_window(now) {
            // Issue #29: a write during the resume transition is exactly what failed. The config is
            // already saved; the header is applied when the window ends.
            tracing::info!(channel = ch, "apply held until the resume grace ends");
            self.sleep.reapply.insert(ch);
            return;
        }
        self.slots[ch].handed_back = false;
        self.slots[ch].stuck_retries = 0;
        self.slots[ch].stuck_retry_at = None;
        self.slots[ch].handback_reason = None;
        self.slots[ch].startup_deferred = false;
        if self.slots[ch].manual_since.is_none() {
            // A header taken over afresh starts its hysteresis afresh. One that stays under control
            // keeps its held duty when the profile is applied again, unless its curve changed
            // (`drive` notices that).
            self.slots[ch].curve = CurveState::default();
        }
        self.slots[ch].override_reason = None;
        match self.desired(ch) {
            FanMode::Bios => self.release(ch, "mode set to BIOS", now),
            _ => {
                // #924: one turn covers the takeover and the first duty write, so another program
                // cannot get between them. It is given back before the readback, which may take
                // [`READBACK_SETTLE`]. A curve with no reading yet (the checked board at service
                // start) is still taken here and gets its duty on the first tick.
                let mut turn = None;
                if self.slots[ch].manual_since.is_none() {
                    match self.take_over(ch, now) {
                        Ok(taken) => turn = taken,
                        Err(ChipFault::NotYet(why)) => {
                            // Nothing was written; tried again each tick. A header still owed to
                            // BIOS keeps its handback retries first.
                            if self.stuck.contains(&ch) {
                                self.slots[ch].stuck_retry_at = Some(now + Duration::from_secs(1));
                                self.slots[ch].startup_deferred = true;
                            } else {
                                self.slots[ch].apply_pending = true;
                            }
                            self.slots[ch].override_reason = Some(why);
                            return;
                        }
                        Err(ChipFault::Busy) => {
                            // Nothing was written. A header still owed to BIOS keeps its
                            // handback retries, which need no turn, and is applied after them;
                            // any other stays with BIOS and is tried again next tick.
                            let since = *self.slots[ch].busy_since.get_or_insert(now);
                            if self.stuck.contains(&ch) {
                                self.slots[ch].stuck_retry_at = Some(now + Duration::from_secs(1));
                                self.slots[ch].startup_deferred = true;
                                self.slots[ch].override_reason = Some("could not return to BIOS yet; trying again".into());
                                return;
                            }
                            self.slots[ch].apply_pending = true;
                            if now.saturating_duration_since(since) >= Duration::from_millis(SENSOR_LOSS_TIMEOUT_MS) {
                                self.slots[ch].override_reason = Some(BUSY_REASON.into());
                            }
                            return;
                        }
                        Err(ChipFault::Failed(reason)) => {
                            self.hand_back(ch, reason, now);
                            return;
                        }
                    }
                }
                self.drive(ch, now, turn);
            }
        }
    }

    /// Takes a header from BIOS inside one turn at the chip, which the caller keeps for the first
    /// duty. A curve whose board sensor could not be read for a busy chip has no duty to write
    /// yet, so it waits too.
    fn take_over(&mut self, ch: usize, now: Instant) -> Result<Option<Box<dyn IsaGuard>>, ChipFault> {
        if matches!(self.desired(ch), FanMode::Curve { source, .. } if self.busy_sources.contains(&source)) {
            return Err(ChipFault::Busy);
        }
        if self.needs_cpu(ch) {
            self.read_into_cache(TempSource::Cpu, now);
            if !self.cpu_fresh(now) {
                return Err(ChipFault::NotYet(NO_CPU_REASON.into()));
            }
            // The curve's own reading too: on a board whose duty registers nobody has watched,
            // a header is never left manual while it waits for its first duty.
            if let FanMode::Curve { source, .. } = self.desired(ch) {
                if !self.temp_cache.contains_key(&source) {
                    self.read_into_cache(source.clone(), now);
                }
                if self.busy_sources.contains(&source) {
                    return Err(ChipFault::Busy);
                }
                if !self.temp_cache.contains_key(&source) {
                    return Err(ChipFault::NotYet(format!("curve source {} unavailable", source_label(&source))));
                }
            }
        }
        let chip = self.chip.as_mut().ok_or_else(|| ChipFault::Failed("no fan chip".into()))?;
        let turn = chip.take_turn(ch).map_err(|e| ChipFault::of("take the fan chip", e))?;
        self.engage(ch, now)?;
        Ok(turn)
    }

    /// Saves the header's BIOS state, then takes it to manual. Refuses when the save fails.
    fn engage(&mut self, ch: usize, now: Instant) -> Result<(), ChipFault> {
        let no_chip = || ChipFault::Failed("no fan chip".into());
        let chip = self.chip.as_mut().ok_or_else(no_chip)?;
        let spec = *chip.channels().get(ch).ok_or_else(|| ChipFault::Failed("no such header".into()))?;
        let manual = chip.read_manual(ch).map_err(|e| ChipFault::of("read manual bit", e))?;
        let duty = chip.read_duty_percent(ch).ok().flatten();
        self.bios_state.board = self.board_product.clone();
        self.bios_state.headers.insert(spec.id.to_string(), SavedHeader { manual, duty_percent: duty });
        store::save_bios_state(&paths::bios_state_path(&self.home), &self.bios_state)
            .map_err(|e| ChipFault::Failed(format!("cannot save bios-state.json: {e}")))?;
        chip.set_manual(ch, true).map_err(|e| ChipFault::of("set manual", e))?;
        // The header is this service's again: an earlier failed hand-back no longer describes it.
        self.stuck.remove(&ch);
        tracing::info!(header = spec.id, "header taken to manual control");
        self.slots[ch].manual_since = Some(now);
        self.slots[ch].busy_since = None;
        Ok(())
    }

    /// Takes a manual header back to BIOS when the user asks for BIOS. Keeps the header marked
    /// stuck and keeps it in `bios-state.json` until a read confirms BIOS control (#923).
    fn release(&mut self, ch: usize, reason: &str, now: Instant) {
        let Some(slot) = self.slots.get_mut(ch) else { return };
        if slot.manual_since.is_none() && !self.stuck.contains(&ch) {
            return;
        }
        slot.handback_reason = None;
        slot.startup_deferred = false;
        let id = self.chip.as_ref().and_then(|c| c.channels().get(ch)).map_or("", |s| s.id);
        let result = match self.chip.as_mut() {
            Some(chip) => return_to_bios(chip.as_mut(), ch),
            None => Err("no fan chip".into()),
        };
        match result {
            Ok(()) => {
                self.stuck.remove(&ch);
                if let Some(slot) = self.slots.get_mut(ch) {
                    // Issue #255: the closed loop ends with the header. The boost is dropped
                    // with it.
                    slot.curve.hot_boost = 0.0;
                    slot.curve.boost_last_at = None;
                    slot.mode = None;
                    slot.manual_since = None;
                    slot.stuck_retries = 0;
                    slot.stuck_retry_at = None;
                    slot.override_reason = None;
                }
                self.remove_saved_header(id);
                tracing::info!(header = id, reason, "header returned to BIOS control");
            }
            Err(e) => {
                self.stuck.insert(ch);
                if let Some(slot) = self.slots.get_mut(ch) {
                    slot.stuck_retries = 0;
                    slot.stuck_retry_at = Some(now + Duration::from_secs(1));
                    slot.override_reason = Some(format!("could not return to BIOS: {e}"));
                }
                tracing::error!(header = id, error = %e, reason, "could not return header to BIOS; keeping header marked not on BIOS");
            }
        }
    }

    /// Removes `id` from `bios_state` and persists (or removes the file when empty).
    fn remove_saved_header(&mut self, id: &str) {
        if self.bios_state.headers.remove(id).is_none() {
            return;
        }
        let path = paths::bios_state_path(&self.home);
        let res = if self.bios_state.headers.is_empty() {
            store::remove_bios_state(&path)
        } else {
            store::save_bios_state(&path, &self.bios_state)
        };
        if let Err(e) = res {
            tracing::error!(error = %e, "could not update bios-state.json");
        }
    }

    /// Schedules automatic BIOS-return retries for every currently stuck header.
    /// `defer_apply` is true only when a header was held back solely because its startup restore
    /// failed (#922, F2), so the active profile is applied once the retry confirms BIOS control.
    fn schedule_stuck_retries(&mut self, now: Instant, defer_apply: bool) {
        for &ch in &self.stuck {
            if let Some(slot) = self.slots.get_mut(ch) {
                slot.stuck_retries = 0;
                slot.stuck_retry_at = Some(now + Duration::from_secs(1));
                slot.startup_deferred = defer_apply;
            }
        }
    }

    /// Retries stuck BIOS returns outside safe start: [`HOLD_RESTORE_RETRIES`] quick tries a
    /// second apart, then every [`HOLD_RESTORE_SLOW`] for as long as the header stays stuck (#923).
    /// Only ever calls `set_manual(ch, false)` (BIOS), so it never fights an explicit BIOS choice.
    /// Slow retries log at debug so a dead chip does not flood the log.
    fn retry_stuck(&mut self, now: Instant) {
        let due: Vec<usize> = self
            .stuck
            .iter()
            .copied()
            .filter(|&ch| {
                self.slots.get(ch).is_some_and(|slot| slot.stuck_retry_at.is_some_and(|at| now >= at))
            })
            .collect();
        for ch in due {
            let Some(id) = self.chip.as_ref().and_then(|c| c.channels().get(ch)).map(|s| s.id) else {
                continue;
            };
            let result = match self.chip.as_mut() {
                Some(chip) => return_to_bios(chip.as_mut(), ch),
                None => Err("no fan chip".into()),
            };
            match result {
                Ok(()) => {
                    self.stuck.remove(&ch);
                    let mut apply_after = false;
                    if let Some(slot) = self.slots.get_mut(ch) {
                        slot.manual_since = None;
                        slot.stuck_retries = 0;
                        slot.stuck_retry_at = None;
                        apply_after = std::mem::take(&mut slot.startup_deferred);
                        if let Some(base) = slot.handback_reason.take() {
                            slot.override_reason = Some(base);
                        } else if !slot.handed_back {
                            slot.override_reason = None;
                        }
                    }
                    self.remove_saved_header(id);
                    tracing::info!(header = id, "stuck header returned to BIOS control");
                    if apply_after {
                        self.apply_header(ch, now);
                    }
                }
                Err(e) => {
                    let slot = &mut self.slots[ch];
                    slot.stuck_retries = slot.stuck_retries.saturating_add(1);
                    let wait = if slot.stuck_retries <= HOLD_RESTORE_RETRIES {
                        Duration::from_secs(1)
                    } else {
                        HOLD_RESTORE_SLOW
                    };
                    slot.stuck_retry_at = Some(now + wait);
                    if slot.stuck_retries == HOLD_RESTORE_RETRIES + 1 {
                        tracing::warn!(
                            header = id,
                            error = %e,
                            wait_s = wait.as_secs(),
                            "header is still not back on BIOS; retrying every {} s",
                            HOLD_RESTORE_SLOW.as_secs()
                        );
                    } else {
                        tracing::debug!(
                            header = id,
                            error = %e,
                            retry = slot.stuck_retries,
                            wait_s = wait.as_secs(),
                            "retry returning header to BIOS failed"
                        );
                    }
                }
            }
        }
    }

    /// Headers this service drives in manual mode right now.
    fn controlled(&self) -> BTreeSet<usize> {
        (0..self.slots.len())
            .filter(|&ch| self.slots[ch].manual_since.is_some() && !self.slots[ch].handed_back)
            .collect()
    }

    /// The machine is going to sleep (`PBT_APMSUSPEND`): stop writing. The headers under control
    /// now are re-applied after the resume. Beside a motherboard chip nothing is handed back on
    /// purpose; the chip keeps the last duty, and firmware takes over whatever it takes over.
    /// Graphics fans with no motherboard chip are handed back (issue #925).
    pub fn on_suspend(&mut self) {
        self.sleep.suspended = true;
        self.sleep.held_ticks = 0;
        self.sleep.grace_until = None;
        self.test_stop("The PC went to sleep.", Instant::now());
        let held = self.controlled();
        tracing::info!(headers = ?held, "suspend: fan writes paused");
        // Issue #925: with no motherboard chip the graphics fans go back to automatic for the
        // sleep, so no fixed duty is left on a card nothing is watching. The resume takes them again.
        if self.no_board_chip() {
            for &ch in &held {
                self.release(ch, "suspend", Instant::now());
            }
        }
        self.sleep.reapply.extend(held);
    }

    /// The machine woke (`PBT_APMRESUME*`, or a tick gap). Writes stay off for `RESUME_GRACE`,
    /// then every header that was under control is re-applied, which clears a handback.
    pub fn on_resume(&mut self, now: Instant, source: &str) {
        self.sleep.suspended = false;
        self.sleep.grace_until = Some(now + RESUME_GRACE);
        self.sleep.resumed = true;
        self.test_stop("The PC went to sleep.", now);
        // The resume is handled. The next tick's wall-clock gap spans the sleep and must not count
        // it a second time (that would restart the grace).
        self.sleep.last_wall = None;
        // Issue #255: a resume restarts every closed loop. The heat history before the sleep
        // says nothing about the temperature after it.
        for slot in &mut self.slots {
            slot.curve.hot_boost = 0.0;
            slot.curve.boost_last_at = None;
            slot.busy_since = None;
        }
        let held = self.controlled();
        tracing::info!(source, headers = ?held, grace_ms = RESUME_GRACE.as_millis() as u64, "resume: fan writes held, profile re-applies after the grace");
        self.sleep.reapply.extend(held);
    }

    /// True once after each resume. The service core uses it to refresh the daemon's heartbeat
    /// clock, because a heartbeat that looks hours old after a sleep is not a crash.
    pub fn take_resumed(&mut self) -> bool {
        std::mem::take(&mut self.sleep.resumed)
    }

    /// Re-applies the headers queued for the end of a grace window. One attempt each; a failure
    /// here is a real failure and the handback sticks.
    fn reapply_after_grace(&mut self, now: Instant) {
        let queued = std::mem::take(&mut self.sleep.reapply);
        if queued.is_empty() {
            return;
        }
        tracing::info!(headers = ?queued, "resume grace over: re-applying the profile");
        for ch in queued {
            self.apply_header(ch, now);
        }
    }

    /// Hands a header back to BIOS for safety and makes the handback sticky. If the chip does
    /// not confirm BIOS control via a read, the header stays marked stuck, stays in
    /// `bios-state.json`, and is retried for as long as it is stuck (#923).
    fn hand_back(&mut self, ch: usize, reason: String, now: Instant) {
        let Some(chip) = self.chip.as_mut() else { return };
        let Some(id) = chip.channels().get(ch).map(|s| s.id) else { return };
        tracing::warn!(header = id, reason = %reason, "safety handback: header returned to BIOS");
        let confirmed = return_to_bios(chip.as_mut(), ch);
        match confirmed {
            Ok(()) => {
                self.stuck.remove(&ch);
                self.remove_saved_header(id);
                if let Some(slot) = self.slots.get_mut(ch) {
                    slot.manual_since = None;
                    slot.handed_back = true;
                    slot.override_reason = Some(reason);
                    slot.stuck_retries = 0;
                    slot.stuck_retry_at = None;
                    slot.handback_reason = None;
                    slot.startup_deferred = false;
                    // Issue #255: a handback ends the closed loop; the boost starts over when the
                    // header is applied again.
                    slot.curve.hot_boost = 0.0;
                    slot.curve.boost_last_at = None;
                    slot.mode = None;
                }
            }
            Err(e) => {
                tracing::error!(header = id, error = %e, "handback write failed; keeping header marked not on BIOS");
                self.stuck.insert(ch);
                if let Some(slot) = self.slots.get_mut(ch) {
                    slot.manual_since = None;
                    slot.handed_back = true;
                    slot.handback_reason = Some(reason.clone());
                    slot.override_reason = Some(format!("{reason}; could not return to BIOS: {e}"));
                    slot.stuck_retries = 0;
                    slot.stuck_retry_at = Some(now + Duration::from_secs(1));
                    slot.startup_deferred = false;
                    slot.curve.hot_boost = 0.0;
                    slot.curve.boost_last_at = None;
                    slot.mode = None;
                }
            }
        }
    }

    fn read_temp(&mut self, source: &TempSource) -> Option<f32> {
        if self.failed.contains(source) {
            return None;
        }
        let value = match source {
            TempSource::Board(name) => match self.chip.as_mut()?.read_board_temp(name) {
                Ok(value) => value,
                Err(e) => {
                    if is_busy(&e) {
                        self.busy_sources.insert(source.clone());
                    }
                    None
                }
            },
            other => self.temps.get_mut(other)?.read_celsius().ok(),
        }?;
        value.is_finite().then_some(value)
    }

    fn refresh_temps(&mut self, now: Instant) {
        let mut sources: Vec<TempSource> = self.temps.keys().cloned().collect();
        if let Some(chip) = self.chip.as_ref() {
            sources.extend(chip.board_sensor_names().iter().map(|n| TempSource::Board((*n).to_string())));
        }
        self.temp_cache.clear();
        self.busy_sources.clear();
        for source in sources {
            self.read_into_cache(source, now);
        }
    }

    /// One 1 Hz pass: refresh temperatures, then drive every header in a manual mode.
    /// Does not depend on any pipe client being connected.
    pub fn tick(&mut self, now: Instant) {
        self.tick_at(now, SystemTime::now());
    }

    /// [`FanController::tick`] with the wall clock passed in, so tests can move it.
    pub fn tick_at(&mut self, now: Instant, wall: SystemTime) {
        let gap = self.sleep.last_wall.and_then(|previous| wall.duration_since(previous).ok());
        let gap_resume = gap.is_some_and(|g| g > TICK_GAP_RESUME);
        if self.sleep.suspended {
            self.sleep.held_ticks += 1;
            if gap_resume {
                tracing::warn!(gap_s = gap.map_or(0, |g| g.as_secs()), "suspended, but the wall clock jumped and no resume event came: treating it as a resume");
                self.on_resume(now, "tick gap while suspended");
            } else if self.sleep.held_ticks > SUSPEND_HOLD_CAP_TICKS {
                tracing::warn!(ticks = self.sleep.held_ticks, "suspended with no resume event while the machine is awake: ending the hold");
                self.on_resume(now, "suspend hold cap");
            }
        } else if gap_resume {
            tracing::warn!(gap_s = gap.map_or(0, |g| g.as_secs()), "no power event, but the wall clock jumped between ticks: treating it as a resume");
            self.on_resume(now, "tick gap");
        }
        self.sleep.last_wall = Some(wall);
        if self.sleep.suspended {
            return;
        }
        self.refresh_temps(now);
        if self.test_active() {
            self.test_tick(now);
            return;
        }
        if self.hold {
            // Retry a failed BIOS restore on the 1 s tick; a header that is still manual keeps
            // `manual_since` and is driven below, so it is never left at a fixed duty.
            if self.hold_retry_at.is_some() {
                self.try_release(now);
            }
            if self.fans_on_bios != Some(false) {
                return;
            }
        }
        if let Some(until) = self.sleep.grace_until {
            if now < until {
                return;
            }
            self.sleep.grace_until = None;
            // `Instant` may or may not have counted the sleep, so a sensor's last good reading can
            // look hours old, and a sensor that is slow to return after a wake (NVML) would trip the
            // sensor-loss handback on the first write. Each sensor gets its full loss timeout from
            // the end of the grace.
            for last in self.last_good.values_mut() {
                *last = now;
            }
            self.reapply_after_grace(now);
            return;
        }
        if !self.hold && !self.stuck.is_empty() {
            self.retry_stuck(now);
        }
        // Issue #925: graphics fans with no motherboard chip that were switched off but did not
        // confirm automatic are still manual, so their mode and hot limits keep running while
        // the retries go on. A confirmed hand-back clears `manual_since`, so none is taken again.
        if !self.writes_allowed() && !self.no_board_chip() {
            return;
        }
        for ch in 0..self.slots.len() {
            let slot = &self.slots[ch];
            if slot.manual_since.is_some() && !slot.handed_back {
                self.drive(ch, now, None);
                // Why it is still manual stays on screen, unless the drive has more to say.
                let writable = self.may_write(ch);
                let slot = &mut self.slots[ch];
                if !writable && slot.override_reason.is_none() {
                    slot.override_reason = Some("could not return to BIOS yet; trying again".into());
                }
            }
        }
        // #924: headers that found another program at the chip when they were to be taken over.
        for ch in 0..self.slots.len() {
            if self.slots[ch].apply_pending {
                self.apply_header(ch, now);
            }
        }
    }

    /// The temperature a Fixed duty is watched against: the CPU's, or (issue #925) the card's own
    /// when there is no motherboard chip, since the only fans then are the card's.
    fn fixed_source(&self) -> TempSource {
        if self.no_board_chip() {
            TempSource::Gpu
        } else {
            TempSource::Cpu
        }
    }

    /// Computes this header's target, clamps it, writes it and reads it back.
    fn drive(&mut self, ch: usize, now: Instant, turn: Option<Box<dyn IsaGuard>>) {
        // A fan driven only until it is confirmed back on automatic (issue #925) keeps the mode it
        // had: a mode or profile picked meanwhile is for later, and a colder source or a lower
        // duty would take away the heat protection this fan still needs.
        let mode = match &self.slots[ch].mode {
            Some(kept) if !self.may_write(ch) => kept.clone(),
            _ => self.desired(ch),
        };
        let Some(spec) = self.chip.as_ref().and_then(|c| c.channels().get(ch).copied()) else { return };
        // Issue #128: never drive a header the board does not route.
        if !self.header_available(spec.id) {
            return;
        }
        // Issue #255: a mode change restarts the closed loop. The boost is an integral term
        // over the current mode; carrying it across a change would apply one mode's heat
        // history to another.
        // #1145: the reading is gone, and on this board a duty must never stand without one.
        if mode != FanMode::Bios && self.needs_cpu(ch) && !self.cpu_fresh(now) {
            self.hand_back(ch, NO_CPU_REASON.into(), now);
            return;
        }
        // Issue #923: the safety latches (hot floor and ceiling) survive edits of the same
        // hot-limit kind (including Fixed <-> CPU curve) and reset only on a kind change.
        let fixed_source = self.fixed_source();
        if self.slots[ch].mode.as_ref() != Some(&mode) {
            let same_kind = self.slots[ch].mode.as_ref().is_some_and(|prev| same_hot_kind(prev, &mode, fixed_source.hot_kind()));
            let curve = &mut self.slots[ch].curve;
            curve.hot_boost = 0.0;
            curve.boost_last_at = None;
            if !same_kind {
                curve.hot_latched = false;
                curve.hot_below_since = None;
                curve.ceiling_latched = false;
                curve.ceiling_below_since = None;
            }
            self.slots[ch].mode = Some(mode.clone());
        }
        let fixed_name = hot_name(&source_label(&fixed_source)).to_string();
        let (target, reference, kind) = match &mode {
            FanMode::Bios => return,
            FanMode::Fixed { percent } => {
                let reference = self.temp_cache.get(&fixed_source).copied();
                // A Fixed header has no curve source: its reference temperature is the CPU
                // reading (see the report on #130), so it takes the CPU hot limit and the CPU
                // ceiling.
                (*percent, reference, fixed_source.hot_kind())
            }
            FanMode::Curve { source, points } => {
                if let Some(temp) = self.temp_cache.get(source).copied() {
                    let curve = &mut self.slots[ch].curve;
                    if curve.mode.as_ref() != Some(&mode) {
                        // A mode or points change restarts the curve's smoothing; the safety
                        // latches were already kept or reset above by comparing `slots[ch].mode`
                        // across Fixed and Curve edits (#923).
                        let (hot, hot_since, ceiling, ceiling_since) = (
                            curve.hot_latched,
                            curve.hot_below_since,
                            curve.ceiling_latched,
                            curve.ceiling_below_since,
                        );
                        *curve = CurveState {
                            mode: Some(mode.clone()),
                            hot_latched: hot,
                            hot_below_since: hot_since,
                            ceiling_latched: ceiling,
                            ceiling_below_since: ceiling_since,
                            ..CurveState::default()
                        };
                    }
                    // The curve keeps stepping while the hot floor is latched: the latch is a
                    // floor under it (`target.max(floor)` below), never a cap, so a CPU that
                    // keeps heating still gets the curve's higher duty at once.
                    let target = curve.step(points, temp, now);
                    (target, Some(temp), source.hot_kind())
                } else if self.busy_sources.contains(source) {
                    // #924: busy is not failed: the same wait, and the same way back, as a duty
                    // that found the chip busy.
                    self.wait_for_the_chip(ch, now);
                    return;
                } else {
                    self.slots[ch].busy_since = None;
                    // Issue #255 review: a reading missing for less than the sensor-loss
                    // timeout keeps the boost (nothing is written this tick). The hand_back
                    // below clears it when the loss is real.
                    let since = self.slots[ch].manual_since.unwrap_or(now);
                    let last = self.last_good.get(source).copied().unwrap_or(since);
                    if now.saturating_duration_since(last) >= Duration::from_millis(SENSOR_LOSS_TIMEOUT_MS) {
                        self.hand_back(
                            ch,
                            format!("curve source {} unavailable for over {} ms", source_label(source), SENSOR_LOSS_TIMEOUT_MS),
                            now,
                        );
                    }
                    return;
                }
            }
        };
        let base = floor_for(spec.id, self.config.floor_percent);
        // The hot floor is latched per header, in the same state as the curve: it engages on
        // the first reading at or above the source's hot limit (issue #130: the user's line,
        // not the fixed 50 °C) and stays a floor until the temperature has stayed below the
        // limit for the curve's hold time, so a temperature hovering at the line cannot flip
        // the duty every tick (issue #17). It is only ever a floor: a higher curve or Fixed
        // duty always wins (`target.max(floor)`).
        let limit_status = hot_limit_status(kind, &self.config.hot_limits, self.rated_for(kind));
        let limit_c = limit_status.limit_c;
        let ceiling_c = limit_status.ceiling_c;
        let hot = runtime_floor_at(spec.id, self.config.floor_percent, Some(limit_c), limit_c);
        self.slots[ch].curve.note_temp(reference, limit_c, now);
        self.slots[ch].curve.note_ceiling(reference, ceiling_c, now);
        let latched = self.slots[ch].curve.hot_latched;
        let ceiling_latched = self.slots[ch].curve.ceiling_latched;
        // Issue #255 review: a Fixed header needs no sensor, so a lost reading is not a
        // handback by itself. Its kept boost lives through the short gap, and after the
        // sensor-loss timeout it is dropped so the plain Fixed duty returns. Issue #925: with no
        // motherboard chip that reading is all that protects the card, so the header goes back
        // to automatic then, hot or not.
        if matches!(mode, FanMode::Fixed { .. }) && reference.is_none() {
            let since = self.slots[ch].manual_since.unwrap_or(now);
            let last = self.last_good.get(&fixed_source).copied().unwrap_or(since);
            if now.saturating_duration_since(last) >= Duration::from_millis(SENSOR_LOSS_TIMEOUT_MS) {
                if self.no_board_chip() {
                    self.hand_back(
                        ch,
                        format!("{fixed_name} unavailable for over {} ms", SENSOR_LOSS_TIMEOUT_MS),
                        now,
                    );
                    return;
                }
                self.slots[ch].curve.hot_boost = 0.0;
            }
        }
        // Issue #255: the closed-loop boost. It runs after the latches so the ceiling freeze
        // sees the latch this tick engaged. A missing reading keeps it for the short gap (see
        // the Fixed case above and the Curve hold and handback below).
        self.slots[ch].curve.note_boost(reference, limit_c, now, ceiling_latched);
        // A Fixed header with no reference reading while a safety latch is set must not
        // write its lower Fixed duty over the latched 100 %. Hold the last written duty
        // (write nothing) and hand back after the sensor-loss timeout, exactly as the
        // Curve path above does for a missing source.
        if reference.is_none() && (latched || ceiling_latched) {
            let since = self.slots[ch].manual_since.unwrap_or(now);
            let last = self.last_good.get(&fixed_source).copied().unwrap_or(since);
            if now.saturating_duration_since(last) >= Duration::from_millis(SENSOR_LOSS_TIMEOUT_MS) {
                self.hand_back(
                    ch,
                    format!("{fixed_name} unavailable for over {} ms", SENSOR_LOSS_TIMEOUT_MS),
                    now,
                );
            }
            return;
        }
        let floor = if latched && reference.is_some() {
            hot
        } else {
            runtime_floor_at(spec.id, self.config.floor_percent, reference, limit_c)
        };
        let base_duty = target.max(floor);
        // Issue #255: the boost is a closed loop on top of the curve or the Fixed duty. Its
        // own state is bounded at 100 (anti-windup) and only the OUTPUT is capped here, so a
        // curve that steps down while the source is still over the line keeps the fan up.
        let boost = self.slots[ch].curve.hot_boost;
        let mut percent = (f32::from(base_duty) + boost).round().clamp(0.0, 100.0) as u8;
        // The limit as the editor rounds it: no decimals, ties away from zero. `{:.0}` on an
        // f32 rounds ties to even, which would disagree with `Math.round` on a .5 limit.
        let limit_text = limit_c.round() as i32;
        let ceiling_text = ceiling_c.round() as i32;
        let mut reason = None;
        if ceiling_latched && reference.is_some() {
            // The fixed safety ceiling (issue #130): whatever the curve or the setting asks
            // for, the header runs at full speed. Name the fixed ceiling, not the live reading,
            // so the announced sentence stays stable.
            percent = 100;
            let name = match &mode {
                FanMode::Curve { source, .. } => source_label(source),
                _ => fixed_name.clone(),
            };
            reason = Some(format!("at the safety ceiling: {} reached {ceiling_text} °C", ceiling_name(&name)));
        } else if boost >= 1.0 {
            // Issue #255: the closed loop is holding the line. The reason names the limit,
            // never the live temperature, so the editor's stable sentence rule holds.
            let name = match &mode {
                FanMode::Curve { source, .. } => source_label(source),
                _ => fixed_name.clone(),
            };
            reason = Some(format!("holding {} under {limit_text} °C", hot_name(&name)));
        } else if floor > base && base_duty == floor {
            // Issue #255 review: the latch can still hold after the boost has decayed under a
            // point. Say what the latch is waiting for, not a temperature claim that is false.
            let name = match &mode {
                FanMode::Curve { source, .. } => source_label(source),
                _ => fixed_name.clone(),
            };
            reason = Some(format!(
                "hot floor {floor}% until {} has stayed under {limit_text} °C",
                hot_name(&name)
            ));
        }
        // Issue #297: the hot hold's state at INFO, rate-limited, so a real run can confirm why
        // the fans moved: the reading, the line, the error, engaged or released, the boost and
        // the duty asked. The issue's log had no temperature on any of these lines.
        let engaged = latched || boost >= 1.0;
        if self.slots[ch].curve.wants_hot_log(now, engaged, percent, &reason) {
            tracing::info!(
                header = spec.id,
                celsius = ?reference,
                limit_c,
                error_c = reference.map(|t| t - limit_c),
                hold = if engaged { "engaged" } else { "released" },
                latched,
                boost,
                asked = percent,
                reason = ?reason,
                "hot hold state"
            );
        }
        // Issue #923: respect the hardware's own minimum manual duty (e.g. a GPU whose
        // nvmlDeviceGetMinMaxFanSpeed floor is above 30 %) so the readback agrees with the write
        // instead of failing and handing the fan back to automatic control.
        let min_duty = self.chip.as_ref().map_or(0, |c| c.min_duty_percent(ch));
        let percent = percent.max(min_duty);
        match self.write_and_verify(ch, percent, turn) {
            Ok(()) => {
                if let Some(slot) = self.slots.get_mut(ch) {
                    slot.override_reason = reason;
                    slot.last_written = Some(percent);
                    slot.busy_since = None;
                }
            }
            // #924: the header keeps its last duty while another program has the chip, and goes
            // back to BIOS, which needs no turn, when that lasts as long as a lost sensor may.
            Err(ChipFault::Busy) => self.wait_for_the_chip(ch, now),
            Err(ChipFault::Failed(e)) => self.hand_back(ch, format!("write failed: {e}"), now),
            Err(ChipFault::NotYet(why)) => self.hand_back(ch, why, now),
        }
    }

    /// A tick that another program kept off the chip. The header keeps its last duty, and goes
    /// back to BIOS, which needs no turn, when this lasts as long as a lost sensor may.
    fn wait_for_the_chip(&mut self, ch: usize, now: Instant) {
        let since = *self.slots[ch].busy_since.get_or_insert(now);
        if now.saturating_duration_since(since) < Duration::from_millis(SENSOR_LOSS_TIMEOUT_MS) {
            return;
        }
        self.hand_back(ch, format!("{BUSY_REASON} for over {SENSOR_LOSS_TIMEOUT_MS} ms"), now);
        // Unlike a fault, this ends by itself: the header is taken again once the chip is free.
        // One that did not get back to BIOS waits for that first.
        if let Some(slot) = self.slots.get_mut(ch) {
            if self.stuck.contains(&ch) {
                slot.startup_deferred = true;
            } else {
                slot.apply_pending = true;
            }
        }
    }

    /// `turn` is the takeover's, given back once the duty is written: each read after it takes a
    /// short turn of its own.
    fn write_and_verify(&mut self, ch: usize, percent: u8, turn: Option<Box<dyn IsaGuard>>) -> Result<(), ChipFault> {
        let chip = self.chip.as_mut().ok_or_else(|| ChipFault::Failed("no fan chip".into()))?;
        let written = chip.write_duty_percent(ch, percent);
        drop(turn);
        written.map_err(|e| ChipFault::of(format_args!("write {percent}%"), e))?;
        // The EC applies a new duty a moment after it accepts it (nct6687d: writes "don't take
        // effect immediately" on some MSI boards), so the readback gets READBACK_SETTLE.
        let started = Instant::now();
        let mut seen = Vec::new();
        let mut waited_for_a_turn = false;
        loop {
            let read = match chip.read_duty_percent(ch) {
                Err(e) if is_busy(&e) && started.elapsed() < READBACK_SETTLE => {
                    waited_for_a_turn = true;
                    std::thread::sleep(READBACK_POLL);
                    continue;
                }
                read => read.map_err(|e| ChipFault::of("readback", e))?,
            };
            match read {
                Some(read) if read.abs_diff(percent) <= READBACK_TOLERANCE => {
                    if !seen.is_empty() {
                        tracing::info!(channel = ch, percent, settle_ms = started.elapsed().as_millis() as u64, ?seen, "the duty settled");
                    }
                    break;
                }
                Some(read) => seen.push(read),
                None => return Err(ChipFault::Failed("no duty readback".into())),
            }
            if started.elapsed() >= READBACK_SETTLE {
                // Part of the time to settle went to another program: the next tick writes again.
                if waited_for_a_turn {
                    return Err(ChipFault::Busy);
                }
                // Issue #29: the error keeps only the last reading. Log every reading and the mode
                // bit, so a reset chip (manual = false) tells apart from one firmware still owns.
                let manual = chip.read_manual(ch);
                tracing::warn!(channel = ch, percent, ?seen, manual = ?manual, "the duty never settled");
                let last = seen.last().copied().unwrap_or_default();
                return Err(ChipFault::Failed(format!("readback {last}% for {percent}% after {} ms", READBACK_SETTLE.as_millis())));
            }
            std::thread::sleep(READBACK_POLL);
        }
        if !chip.read_manual(ch).map_err(|e| ChipFault::of("manual readback", e))? {
            return Err(ChipFault::Failed("chip reports BIOS control after a manual write".into()));
        }
        Ok(())
    }

    /// Writes `next`, and makes it the running config only once it is saved (#473): a failed save
    /// leaves the config, and so the fans, as the file has them.
    fn commit(&mut self, next: FansFile) -> Result<(), FanError> {
        let before = std::mem::replace(&mut self.config, next);
        self.persist().inspect_err(|_| self.config = before)
    }

    fn persist(&self) -> Result<(), FanError> {
        if let Some(why) = &self.fans_write_refused {
            return Err(FanError::Store(StoreError::Refused {
                path: paths::fans_path(&self.home),
                why: why.clone(),
            }));
        }
        store::save_fans(&paths::fans_path(&self.home), &self.config)?;
        Ok(())
    }

    fn check_headers(&self, headers: &BTreeMap<String, FanMode>) -> Result<(), FanError> {
        let Some(chip) = self.chip.as_ref() else { return Ok(()) };
        for (id, mode) in headers {
            let spec = chip
                .channels()
                .iter()
                .find(|c| c.id == id.as_str())
                .ok_or_else(|| FanError::Validation(format!("unknown header {id}")))?;
            if !spec.controllable() && *mode != FanMode::Bios {
                return Err(FanError::Validation(format!("{id} is tach-only and cannot take a mode")));
            }
        }
        Ok(())
    }

    /// The headers of a saved profile or a whole config. One the chip does not report is accepted
    /// when a saved profile already holds it, or when it belongs to hardware that is absent now: a
    /// graphics fan with no graphics card, a board header with no board chip (#910). Any other name
    /// is refused, and so is a mode on a tach-only header, absent or not.
    fn check_saved_headers(&self, headers: &BTreeMap<String, FanMode>) -> Result<(), FanError> {
        use crate::gpu_fans::{GPU_CHANNELS, NVML_ONLY_MAP};
        let reported = self.chip.as_ref().map_or(&[][..], |chip| chip.channels());
        let no_card = !reported.iter().any(|r| GPU_CHANNELS.iter().any(|c| c.id == r.id));
        let no_board = self.chip.as_ref().is_none_or(|chip| chip.map_name() == NVML_ONLY_MAP);
        for (id, mode) in headers {
            let named = |c: &&crate::chip::Channel| c.id == id.as_str();
            let stored = |same: &dyn Fn(&FanMode) -> bool| self.config.profiles.iter().any(|p| p.headers.get(id).is_some_and(same));
            let here = reported.iter().find(named);
            let gpu = GPU_CHANNELS.iter().find(named);
            let board = crate::chip::MAPS.iter().flat_map(|map| map.channels).find(named);
            if here.is_none() && !stored(&|_| true) && !(no_card && gpu.is_some()) && !(no_board && board.is_some()) {
                return Err(FanError::Validation(format!("unknown header {id}")));
            }
            let tach_only = here.or(gpu).or(board).is_some_and(|c| !c.controllable());
            // A file that already holds such an entry can still be sent back while nothing reports it.
            if tach_only && *mode != FanMode::Bios && (here.is_some() || !stored(&|m| m == mode)) {
                return Err(FanError::Validation(format!("{id} is tach-only and cannot take a mode")));
            }
        }
        Ok(())
    }

    /// Switches the active profile and applies it.
    pub fn set_profile(&mut self, name: &str, now: Instant) -> Result<(), FanError> {
        if !self.config.profiles.iter().any(|p| p.name == name) {
            return Err(FanError::NotFound(format!("no profile named {name}")));
        }
        let mut next = self.config.clone();
        next.active_profile = name.to_string();
        self.commit(next)?;
        self.apply_profile(now);
        Ok(())
    }

    /// Creates or replaces a profile after validating every mode in it.
    ///
    /// The saved `rev` is the service's own (#473): a `rev` in the request is ignored, and the
    /// daemon sets it before it sends. The daemon reads the same saved profile, so its answer and
    /// this copy carry the same `rev`.
    ///
    /// Issue #910: a save only edits the headers the chip reports right now (no chip, no graphics
    /// card, or a header the chip does not have). An unreported header the save leaves out keeps
    /// the entry the saved profile holds, so a save from a page that cannot show it erases nothing;
    /// one the save names (a file for the command line) takes what was sent.
    pub fn put_profile(&mut self, profile: FanProfile, now: Instant) -> Result<(), FanError> {
        validate_profile(&profile, self.config.floor_percent)?;
        let saved = self.config.profiles.iter().find(|p| p.name == profile.name).cloned();
        let mut profile = profile;
        if let Some(saved) = &saved {
            for (id, mode) in &saved.headers {
                if !self.header_reported(id) {
                    profile.headers.entry(id.clone()).or_insert_with(|| mode.clone());
                }
            }
        }
        self.check_saved_headers(&profile.headers)?;
        let active = profile.name == self.config.active_profile;
        let rev = saved.as_ref().map_or(1, |saved| saved.rev.saturating_add(1));
        profile.rev = rev;
        let mut next = self.config.clone();
        match next.profiles.iter_mut().find(|p| p.name == profile.name) {
            Some(existing) => *existing = profile,
            None => next.profiles.push(profile),
        }
        self.commit(next)?;
        if active {
            self.apply_profile(now);
        }
        Ok(())
    }

    /// Removes a saved profile. The active profile and the last remaining one can't be removed.
    pub fn delete_profile(&mut self, name: &str) -> Result<(), FanError> {
        if !self.config.profiles.iter().any(|p| p.name == name) {
            return Err(FanError::NotFound(format!("no fan profile named {name:?}")));
        }
        if name == self.config.active_profile {
            return Err(FanError::Conflict(format!("{name:?} is the active profile; switch to another one first")));
        }
        if self.config.profiles.len() <= 1 {
            return Err(FanError::Conflict("the last fan profile can't be removed".into()));
        }
        let mut next = self.config.clone();
        next.profiles.retain(|p| p.name != name);
        self.commit(next)?;
        tracing::info!(profile = name, "fan profile deleted");
        Ok(())
    }

    /// Sets one header's mode in the active profile, validates it, and applies it.
    /// Refused when no fan chip is attached: nothing could be driven.
    pub fn set_header_mode(&mut self, header: &str, mode: FanMode, now: Instant) -> Result<(), FanError> {
        if self.chip.is_none() {
            return Err(FanError::Unavailable(
                self.chip_error.clone().unwrap_or_else(|| "no fan chip is attached".into()),
            ));
        }
        // Issue #128: a header this board does not route is never written. BIOS is not a
        // write, so it stays allowed; every driving mode is refused before anything is
        // persisted or applied.
        if !self.header_available(header) && mode != FanMode::Bios {
            return Err(FanError::Unavailable(format!(
                "{header} is not on this board: the chip has the channel, the board has no connector"
            )));
        }
        validate_mode(header, &mode, self.config.floor_percent)?;
        let single = BTreeMap::from([(header.to_string(), mode.clone())]);
        self.check_headers(&single)?;
        let active = self.config.active_profile.clone();
        let mut next = self.config.clone();
        let profile = next
            .profiles
            .iter_mut()
            .find(|p| p.name == active)
            .ok_or_else(|| FanError::NotFound(format!("no profile named {active}")))?;
        profile.headers.insert(header.to_string(), mode);
        // #473: a header write is a saved change to the active profile, so its rev goes up and a
        // profile PUT made from the rev before it is refused as stale instead of putting the old
        // header back.
        profile.rev = profile.rev.saturating_add(1);
        self.commit(next)?;
        if let Some(ch) = self.chip.as_ref().and_then(|c| c.channels().iter().position(|s| s.id == header)) {
            self.apply_header(ch, now);
        }
        Ok(())
    }

    /// Replaces the whole `fans.toml` (the daemon's `PutFanConfig`).
    pub fn put_config(&mut self, file: FansFile, now: Instant) -> Result<(), FanError> {
        if file.schema_version != FANS_SCHEMA {
            return Err(FanError::Validation(format!("schema_version {} is not {FANS_SCHEMA}", file.schema_version)));
        }
        for profile in &file.profiles {
            validate_profile(profile, file.floor_percent)?;
            self.check_saved_headers(&profile.headers)?;
        }
        // Issue #130: the service validates the hot limits again on receipt; a value
        // outside 40..=max_settable_c is refused here even if the daemon let it through.
        if let Err(e) = validate_hot_limits(&file.hot_limits, self.cpu_rated_max_c, self.gpu_rated_max_c) {
            tracing::warn!(error = %e, "refused a fans config with an invalid hot limit");
            return Err(FanError::Validation(e.to_string()));
        }
        if !file.profiles.iter().any(|p| p.name == file.active_profile) {
            return Err(FanError::NotFound(format!("no profile named {}", file.active_profile)));
        }
        // Issue #255 review: a header whose hot line moved starts its closed loop again; the
        // heat built against the old line says nothing about the new one.
        let previous_limits = self.config.hot_limits;
        let new_limits = file.hot_limits;
        // #473: a rename is no switch. The old name is gone and the same modes stand under the new
        // one, so nothing is applied again and a header the safety hand-back returned to the BIOS
        // stays there.
        let renamed = {
            let was = &self.config.active_profile;
            let headers = |file: &FansFile, name: &str| {
                file.profiles.iter().find(|p| p.name == name).map(|p| p.headers.clone())
            };
            headers(&file, was).is_none()
                && headers(&self.config, &file.active_profile).is_none()
                && headers(&file, &file.active_profile) == headers(&self.config, was)
        };
        let active_changed = file.active_profile != self.config.active_profile && !renamed;
        let previous_modes: Vec<FanMode> = (0..self.slots.len()).map(|ch| self.desired(ch)).collect();
        self.commit(file)?;
        self.reset_boost_for_changed_limits(&previous_limits, &new_limits);
        // Issue #923: an unrelated save (boot color, hot limit, non-active profile push) must not
        // clear a safety hand-back and retake a failing fan. Only switching the active profile or
        // changing that header's own mode applies it again.
        if active_changed {
            self.apply_profile(now);
        } else {
            for ch in 0..self.slots.len() {
                let mode_changed = previous_modes[ch] != self.desired(ch);
                if mode_changed || (!self.slots[ch].handed_back && !self.stuck.contains(&ch)) {
                    self.apply_header(ch, now);
                }
            }
        }
        Ok(())
    }

    /// Zeroes the boost for every header reading a kind whose hot line changed. A header whose
    /// line is unchanged keeps its integral term, and a mode change is handled by `drive`.
    fn reset_boost_for_changed_limits(&mut self, before: &HotLimits, after: &HotLimits) {
        for ch in 0..self.slots.len() {
            let mode = self.desired(ch);
            let Some(kind) = mode_hot_kind(&mode, self.fixed_source().hot_kind()) else { continue };
            let rated = self.rated_for(kind);
            let old = hot_limit_status(kind, before, rated).limit_c;
            let new = hot_limit_status(kind, after, rated).limit_c;
            if (old - new).abs() > f32::EPSILON {
                self.slots[ch].curve.hot_boost = 0.0;
                self.slots[ch].curve.boost_last_at = None;
            }
        }
    }

    pub fn set_boot_color(&mut self, color: Rgb8) -> Result<(), FanError> {
        self.config.boot_color = Some(color);
        self.persist()
    }

    /// Diagnostics: treats a temperature source as failed until cleared.
    pub fn set_sensor_failed(&mut self, source: TempSource, failed: bool) {
        tracing::warn!(source = %source_label(&source), failed, "diagnostic sensor failure toggled");
        if failed {
            self.failed.insert(source);
        } else {
            self.failed.remove(&source);
        }
    }

    /// What the status says about a header that may not be written.
    fn locked_reason(&self, header: &str) -> String {
        let map = self.chip.as_ref().map_or("", |c| c.map_name());
        if map == crate::gpu_fans::NVML_ONLY_MAP {
            return no_board_chip_reason(self.chip_problem);
        }
        if map != MSI_ALT1_MAP.name || board_class(self.board_product.as_deref()) != BoardClass::Listed {
            return UNLISTED_REASON.into();
        }
        let tested_here = self.tested.as_ref().is_some_and(|tested| {
            tested.stands_for(
                self.board_product.as_deref(),
                self.bios_version.as_deref(),
                MSI_ALT1_MAP.version,
            )
        });
        match (is_gpu_header(header), tested_here) {
            (true, _) => GPU_WAITS_REASON,
            (false, true) => DID_NOT_PASS_REASON,
            (false, false) => RUN_TEST_REASON,
        }
        .into()
    }

    /// Current status, reading each header live from the chip.
    pub fn status(&mut self) -> FansStatus {
        let headers = match self.chip.as_ref().map(|c| c.channels()) {
            Some(specs) => specs.to_vec(),
            None => Vec::new(),
        };
        let mut out = Vec::with_capacity(headers.len());
        let any_writable = self.writes_allowed();
        for (ch, spec) in headers.iter().enumerate() {
            let mode = self.desired(ch);
            let writable = self.may_write(ch);
            let locked = (!writable && (spec.controllable() || !any_writable)).then(|| self.locked_reason(spec.id));
            let slot = &self.slots[ch];
            let (rpm, pwm) = match self.chip.as_mut() {
                Some(chip) => (
                    chip.read_rpm(ch).ok().flatten(),
                    chip.read_duty_percent(ch).ok().flatten(),
                ),
                None => (None, None),
            };
            let available = self.header_available(spec.id);
            let on_bios = !self.stuck.contains(&ch)
                && (!available || !writable || slot.manual_since.is_none() || matches!(mode, FanMode::Bios));
            let override_reason = if !available {
                None
            } else if self.stuck.contains(&ch) {
                slot.override_reason.clone()
            } else {
                locked.or_else(|| slot.override_reason.clone())
            };
            out.push(FanHeaderStatus {
                id: spec.id.to_string(),
                label: spec.label.to_string(),
                rpm,
                pwm_percent: pwm,
                mode,
                on_bios,
                override_reason,
                available,
                override_available: self.header_overrides.get(spec.id).copied(),
            });
        }
        let mut temps: Vec<TempReading> = Vec::new();
        let mut sources: Vec<TempSource> = self.temps.keys().cloned().collect();
        if let Some(chip) = self.chip.as_ref() {
            sources.extend(chip.board_sensor_names().iter().map(|n| TempSource::Board((*n).to_string())));
        }
        for source in sources {
            temps.push(TempReading {
                label: source_label(&source),
                celsius: self.temp_cache.get(&source).copied(),
                source,
            });
        }
        FansStatus {
            // #580: the answer from the chip open, not from `chip_error` (R1, R13, R17).
            chip_problem: self.chip_problem,
            chip_checked: self.chip_checked,
            chip: self.chip.as_ref().map(|c| c.chip_name()),
            hardware_watchdog: HARDWARE_WATCHDOG,
            headers: out,
            temps,
            active_profile: self.config.active_profile.clone(),
            profiles: self.config.profiles.iter().map(|p| p.name.clone()).collect(),
            profile_revs: self.config.profiles.iter().map(|p| (p.name.clone(), p.rev)).collect(),
            floor_percent: self.config.floor_percent,
            hot: self.hot_statuses(),
            hot_limits_rev: self.config.hot_limits_rev,
            gpu_fans_without_board: self.gpu_fans_without_board,
            read_only: self.chip.is_some() && !any_writable,
            newer_files: self.newer_files.clone(),
            test: self.proto_test_status(),
            can_test: self.can_test(),
        }
    }

    /// Whether this motherboard and fan chip may run the fan test (#1146, #1173).
    pub fn can_test(&self) -> bool {
        let class = board_class(self.board_product.as_deref());
        let owner_ok = {
            #[cfg(debug_assertions)]
            {
                self.test_on_owner_board
            }
            #[cfg(not(debug_assertions))]
            {
                false
            }
        };
        (class == BoardClass::Listed || (class == BoardClass::Owner && owner_ok))
            && self.chip.as_ref().is_some_and(|c| c.map_name() == MSI_ALT1_MAP.name)
    }

    fn proto_test_status(&self) -> Option<canvas_proto::fans::FanTestStatus> {
        let status = self.test_status()?;
        let phase = match status.phase {
            fan_test::TestPhase::Ready => canvas_proto::fans::FanTestPhase::Ready,
            fan_test::TestPhase::Measuring => canvas_proto::fans::FanTestPhase::Measuring,
            fan_test::TestPhase::Spinning => canvas_proto::fans::FanTestPhase::Spinning,
            fan_test::TestPhase::Asking => canvas_proto::fans::FanTestPhase::Asking,
            fan_test::TestPhase::Restoring => canvas_proto::fans::FanTestPhase::Restoring,
            fan_test::TestPhase::Done => canvas_proto::fans::FanTestPhase::Done,
            fan_test::TestPhase::Stopped => canvas_proto::fans::FanTestPhase::Stopped,
        };
        let results = status
            .results
            .into_iter()
            .map(|(header, result)| {
                let result = match result {
                    fan_test::TestResult::Passed => canvas_proto::fans::FanTestResult::Passed,
                    fan_test::TestResult::NoRise => canvas_proto::fans::FanTestResult::NoRise,
                    fan_test::TestResult::Mismatch => canvas_proto::fans::FanTestResult::Mismatch,
                    fan_test::TestResult::NearFullSpeed => canvas_proto::fans::FanTestResult::NearFullSpeed,
                    fan_test::TestResult::DutyUnreadable => canvas_proto::fans::FanTestResult::DutyUnreadable,
                    fan_test::TestResult::CouldNotTell => canvas_proto::fans::FanTestResult::CouldNotTell,
                    fan_test::TestResult::MovedTogether(other) => {
                        canvas_proto::fans::FanTestResult::MovedTogether { other: other.to_string() }
                    }
                };
                canvas_proto::fans::FanTestHeaderResult { header, result }
            })
            .collect();
        Some(canvas_proto::fans::FanTestStatus {
            phase,
            step: status.step,
            steps: status.steps,
            message: status.message,
            results,
            stop: status.stop,
        })
    }
}

/// How often a hand-back is read again while the chip still reports manual control, and the wait
/// between two reads: a graphics driver may show the change a moment after it took the call.
const HANDBACK_READS: u32 = 5;
const HANDBACK_READ_WAIT: Duration = Duration::from_millis(20);

/// Returns a header to BIOS control and confirms with a read that manual mode is clear (#923).
/// A chip that took the call but cannot be read is believed: a card that never answers the read
/// must not keep its fan "stuck" and block an uninstall. The motherboard chip's `set_manual` has
/// read the bit back itself before it returns, so a busy chip here (#924) hides nothing.
fn return_to_bios(chip: &mut dyn FanChip, ch: usize) -> Result<(), String> {
    chip.set_manual(ch, false).map_err(|e| e.to_string())?;
    for read in 1..=HANDBACK_READS {
        match chip.read_manual(ch) {
            Ok(false) => return Ok(()),
            Ok(true) if read < HANDBACK_READS => std::thread::sleep(HANDBACK_READ_WAIT),
            Ok(true) => break,
            // It answered "manual" a moment ago: that answer stands.
            Err(_) if read > 1 => break,
            Err(e) => {
                tracing::warn!(channel = ch, error = %e, "handed back, but the control mode could not be read");
                return Ok(());
            }
        }
    }
    Err("chip still reports manual control after handback".into())
}

/// The headers to hand back to BIOS: each controllable one that `writable` allows, and each
/// that this service can be shown to have taken over: `record` (`bios-state.json`) names it, or
/// `held` says so. A record that exists and cannot be read or believed (`None`) proves a header
/// was taken over without saying which, so then every one goes back (#1085).
fn headers_to_release(
    chip: &dyn FanChip,
    writable: impl Fn(usize) -> bool,
    record: Option<&BiosState>,
    held: impl Fn(usize, &str) -> bool,
) -> Vec<usize> {
    chip.channels()
        .iter()
        .enumerate()
        .filter(|(ch, spec)| {
            spec.controllable()
                && (writable(*ch)
                    || record.is_none_or(|r| r.headers.contains_key(spec.id))
                    || held(*ch, spec.id))
        })
        .map(|(ch, _)| ch)
        .collect()
}

/// Hands the given headers to auto, trying each even if an earlier one fails (#922).
fn restore_channels(chip: &mut dyn FanChip, channels: &[usize]) -> io::Result<usize> {
    let specs = chip.channels();
    let mut count = 0;
    let mut failures = Vec::new();
    for &ch in channels {
        let id = specs[ch].id;
        match return_to_bios(chip, ch) {
            Ok(()) => {
                count += 1;
                tracing::info!(header = id, "restored BIOS control");
            }
            Err(e) => {
                tracing::error!(header = id, error = %e, "could not restore BIOS control");
                failures.push(format!("{id}: {e}"));
            }
        }
    }
    if !failures.is_empty() {
        return Err(io::Error::other(format!("could not restore BIOS control on {}", failures.join("; "))));
    }
    Ok(count)
}

fn is_gpu_header(id: &str) -> bool {
    crate::gpu_fans::GPU_CHANNELS.iter().any(|c| c.id == id)
}

/// Splits saved header ids not present on `chip` into `(missing_board, missing_gpu)`.
/// Only missing motherboard headers fail restore (#923, A-140); missing graphics-card headers
/// are logged and dropped so a replaced card or absent NVML never blocks uninstall.
fn missing_saved_headers(saved: &BiosState, chip: &dyn FanChip) -> (Vec<String>, Vec<String>) {
    let mut board = Vec::new();
    let mut gpu = Vec::new();
    for id in saved.headers.keys() {
        if chip.channels().iter().any(|c| c.id == id.as_str()) {
            continue;
        }
        if is_gpu_header(id) {
            gpu.push(id.clone());
        } else {
            board.push(id.clone());
        }
    }
    (board, gpu)
}

fn source_label(source: &TempSource) -> String {
    match source {
        TempSource::Cpu => "CPU".into(),
        TempSource::Gpu => "GPU (NVML)".into(),
        TempSource::Board(name) => name.clone(),
    }
}

/// The short name a reason sentence uses for a source: "GPU (NVML)" reads as "GPU" in a
/// reason; a board sensor keeps its own name.
fn hot_name(label: &str) -> &str {
    match label {
        "GPU (NVML)" => "GPU",
        other => other,
    }
}

/// Same short name for the ceiling reason; the ceiling's is the safety one.
fn ceiling_name(label: &str) -> &str {
    hot_name(label)
}

/// Assembles the CPU brand string from the three extended CPUID leaves
/// 0x80000002..4, each given as (EAX, EBX, ECX, EDX) in that order — the register
/// order Intel and AMD document for the brand string (EAX, EBX, ECX, EDX per leaf).
/// Pure, so tests can drive it with the registers of a known brand string.
/// `None` when the leaves carry no string.
pub fn brand_string_from_leaves(leaves: [(u32, u32, u32, u32); 3]) -> Option<String> {
    let mut bytes = [0u8; 48];
    for (i, (eax, ebx, ecx, edx)) in leaves.iter().enumerate() {
        for (j, reg) in [eax, ebx, ecx, edx].iter().enumerate() {
            bytes[i * 16 + j * 4..i * 16 + j * 4 + 4].copy_from_slice(&reg.to_le_bytes());
        }
    }
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(48);
    let brand = String::from_utf8_lossy(&bytes[..end]).trim().to_string();
    if brand.is_empty() {
        None
    } else {
        Some(brand)
    }
}

/// The CPU brand string from CPUID leaves 0x80000002..4 (x86_64), for the rated-maximum
/// table in the spine. `None` on any other architecture or when the leaf reports nothing.
#[cfg(target_arch = "x86_64")]
pub fn cpu_brand_string() -> Option<String> {
    // __cpuid is a safe function; the extended leaves are only read after the max-leaf
    // check below, and the string is NUL-padded by the CPU.
    let leaf = |id: u32| {
        let r = std::arch::x86_64::__cpuid(id);
        (r.eax, r.ebx, r.ecx, r.edx)
    };
    let max = std::arch::x86_64::__cpuid(0x8000_0000).eax;
    if max < 0x8000_0004 {
        return None;
    }
    brand_string_from_leaves([leaf(0x8000_0002), leaf(0x8000_0003), leaf(0x8000_0004)])
}

#[cfg(not(target_arch = "x86_64"))]
pub fn cpu_brand_string() -> Option<String> {
    None
}
