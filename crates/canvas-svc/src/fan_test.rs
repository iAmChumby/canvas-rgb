//! The fan test (#1146): a listed board's owner finds out which fans canvas-rgb can control.
//!
//! A round takes one header and does the same thing twice (a "pulse"): read every fan several
//! times, set the header to full speed, hand it back, see it come back. Then the person says what
//! they heard. This module is the engine; nothing starts it yet.
//!
//! A header passes only when the test showed that it is what moved the fan:
//! - in each pulse the chip reports the duty it was given, and the header's speed is above that
//!   pulse's own readings for two readings in a row;
//! - in each pulse it comes back before the next step, within [`RETURN_TIME`];
//! - no other header sped up in the same way in both pulses;
//! - and the answer fits. An early answer waits for the measuring to end.
//!
//! Where the readings do not show that, the header is not passed, and the result says why.
//!
//! The longest a round takes before the question is 83 s: 2 s and 3 s of readings, and twice
//! [`SPIN_TIME`] and [`RETURN_TIME`].
//!
//! The rules that keep it safe:
//! - The only duty ever written is [`TEST_PERCENT`], so every failure leaves a fan faster.
//! - Nothing is written before every precondition holds, and each header is saved to
//!   `bios-state.json` before its write, so a restart hands it back.
//! - A header goes back after [`SPIN_TIME`] whether or not anyone answered. A return that fails is
//!   retried for as long as it takes, like any other handback.
//! - Anything odd stops the whole test and saves nothing.
//!
//! Another program at the chip (#924): before a write, nothing is written and the person is told
//! to try again; between the write and the return a short turn is waited out and one as long as
//! [`SENSOR_LOSS_TIMEOUT_MS`] stops the test; the return itself is written with or without the turn.

use super::{is_gpu_header, return_to_bios, FanController, FanError};
use crate::chip::MSI_ALT1_MAP;
use crate::isa_lock::is_busy;
use crate::paths;
use crate::store::{self, SavedHeader, TestedBoard};
use canvas_proto::fan_boards::{board_class, normalize_board, BoardClass};
use canvas_proto::fans::{hot_limit_status, FanMode, FanTestStop, HotKind, TempSource, SENSOR_LOSS_TIMEOUT_MS};
use std::collections::BTreeSet;
use std::io;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The one duty the test writes.
pub const TEST_PERCENT: u8 = 100;
/// How long after its write a header is handed back. The loop ticks once a second, so this keeps
/// every header at full speed for at most ten seconds.
pub const SPIN_TIME: Duration = Duration::from_secs(9);
/// From this long after the write, the duty read register must show full speed for as long as the
/// header is held there.
pub const DUTY_SETTLE: Duration = Duration::from_secs(3);
/// The shortest time between a return and the question, in every round, the blind one included.
pub const MIN_RESTORE_TIME: Duration = Duration::from_secs(3);
/// How long a returned fan has to come back to its old speed.
pub const RETURN_TIME: Duration = Duration::from_secs(30);
/// How long every fan is watched against the first baseline after the last round before saving.
pub const FINAL_WATCH_TIME: Duration = Duration::from_secs(30);
/// Between the samples of the baseline.
pub const SAMPLE_GAP: Duration = Duration::from_secs(1);
const SAMPLES: usize = 3;
/// How often a header is sped up in its round.
const PULSES: usize = 2;
/// Readings in a row that show a rise, or show a fan back.
const IN_A_ROW: u8 = 2;
/// Consecutive readings at the end of a pulse that must be above baseline.
const END_UP_READINGS: u8 = 3;
/// How long fans this service was driving get to reach their BIOS speed before the baseline.
pub const OWN_FAN_SETTLE: Duration = Duration::from_secs(10);
/// The test ends when the person has asked for nothing this long.
pub const IDLE_LIMIT: Duration = Duration::from_secs(5 * 60);
/// The test ends when the background app has not been heard from this long.
pub const DAEMON_SILENCE: Duration = Duration::from_secs(10);
/// The test does not start with the CPU this hot, and stops at [`STOP_CPU_C`].
pub const START_CPU_C: f32 = 80.0;
pub const STOP_CPU_C: f32 = 90.0;
/// A header already reading this duty or more is not tested.
const NEAR_FULL_PERCENT: u8 = 90;

pub const BUSY_MESSAGE: &str = "Another program is using the fan chip. Try again.";
pub const OTHER_CONTROL_MESSAGE: &str = "Another program is controlling a fan. Close it and try again.";
pub const BLIND_MESSAGE: &str = "The answers did not line up, so nothing was saved. You can try again.";
const WARM_MESSAGE: &str = "The CPU is too warm to test now. Wait a moment and try again.";
const KEPT_MESSAGE: &str = "Another program kept using the fan chip.";
pub const NO_RETURN_MESSAGE: &str = "A fan did not return to its old speed. Restart your PC, and please report this.";
pub const FINAL_WATCH_MESSAGE: &str = "Checking that every fan is back";
/// Ends a stop message when a fan this service was driving lost its pass: it is driven until the
/// next start only.
const LEFT_TO_BIOS_MESSAGE: &str = "Restart your PC. From the next start, canvas-rgb leaves that fan to your BIOS.";

/// What the person says they heard or saw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestAnswer {
    CpuCooler,
    CaseFan,
    PumpOrRadiator,
    Nothing,
    NotSure,
    SomethingSlowed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestPhase {
    /// Reading the fans (`step` 0), or waiting to speed up the next one.
    Ready,
    /// Reading the fans before a pulse of the round in hand.
    Measuring,
    Spinning,
    Asking,
    Restoring,
    Done,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestResult {
    Passed,
    /// Its speed was not measured to rise.
    NoRise,
    /// The answer does not fit the header.
    Mismatch,
    /// Not tested: already near full speed.
    NearFullSpeed,
    /// Not tested: its duty reads 0 while the fan turns, so it does not read true.
    DutyUnreadable,
    /// The readings do not show whether this header moved the fan.
    CouldNotTell,
    /// This other header sped up with it both times.
    MovedTogether(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FanTestStatus {
    pub phase: TestPhase,
    /// The round, from 1; 0 while the fans are read.
    pub step: u8,
    pub steps: u8,
    /// Why the test stopped, or why the last round could not be told.
    pub message: Option<String>,
    /// Empty after a stop: nothing of a stopped test counts.
    pub results: Vec<(String, TestResult)>,
    /// How a stopped test ended (#1146).
    pub stop: Option<FanTestStop>,
}

/// One reading of every header of the chip.
struct Reading {
    rpm: Vec<u32>,
    duty: Vec<Option<u8>>,
    manual: Vec<bool>,
    modes: Vec<(u16, u8)>,
}

/// The fans as the BIOS runs them.
struct Baseline {
    /// Median speed per header.
    rpm: Vec<u32>,
    /// Highest speed per header: what a rise has to beat.
    peak: Vec<u32>,
    modes: Vec<(u16, u8)>,
}

/// What one pulse showed.
struct Pulse {
    /// The highest speed of the round's header while it was at full speed.
    peak: u32,
    /// Readings in a row above the pulse's baseline, per header. For the pulsed header,
    /// `watch_return` does not call `look`, so this stays at the end-of-pulse count.
    run: Vec<u8>,
    /// Which headers did that [`IN_A_ROW`] times.
    rose: Vec<bool>,
}

impl Pulse {
    fn new(headers: usize) -> Self {
        Self { peak: 0, run: vec![0; headers], rose: vec![false; headers] }
    }

    fn look(&mut self, ch: usize, base: u32, rpm: u32) {
        self.run[ch] = if rose(base, rpm) { self.run[ch].saturating_add(1) } else { 0 };
        self.rose[ch] |= self.run[ch] >= IN_A_ROW;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Measuring,
    /// Since the write.
    Full(Instant),
    /// Since the return.
    Returning(Instant),
    Asking,
}

/// The round in hand.
struct Round {
    step: Step,
    samples: Vec<Reading>,
    next_sample: Instant,
    /// The fans just before the pulse in hand.
    base: Option<Baseline>,
    pulse: Pulse,
    done: Vec<Pulse>,
    /// Readings in a row that show the fans back.
    back: u8,
    answer: Option<TestAnswer>,
}

pub(super) struct Session {
    phase: TestPhase,
    /// Channel per round; `None` is the blind round, which writes nothing.
    rounds: Vec<Option<usize>>,
    at: usize,
    round: Option<Round>,
    samples: Vec<Reading>,
    next_sample: Instant,
    baseline: Option<Baseline>,
    last_request: Instant,
    busy_since: Option<Instant>,
    results: Vec<(usize, TestResult)>,
    message: Option<String>,
    /// Whether the CPU temperature was readable when the test began.
    had_cpu_temp: bool,
    /// Non-GPU headers this service was driving before release, with their RPM then.
    released: Vec<(usize, u32)>,
    /// Temperature sensors followed by fans this service released for the test.
    released_sources: BTreeSet<TempSource>,
    /// Whether this session has written to any fan header (including releasing one).
    wrote: bool,
    /// How this session stopped, once `phase` is [`TestPhase::Stopped`].
    stop: Option<FanTestStop>,
    /// When the 30-second watch after the last round began.
    final_watch: Option<Instant>,
}

impl Session {
    fn active(&self) -> bool {
        !matches!(self.phase, TestPhase::Done | TestPhase::Stopped)
    }

    /// The channel this round wrote and has not handed back.
    fn written(&self) -> Option<usize> {
        self.round.as_ref().filter(|round| matches!(round.step, Step::Full(_)))?;
        self.rounds.get(self.at).copied().flatten()
    }
}

fn conflict(message: &str) -> FanError {
    FanError::Conflict(message.into())
}

/// A number nobody chose: where the blind round goes. Std's hasher keys are random per instance.
fn random_seed() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new().build_hasher().finish()
}

fn median(mut values: Vec<u32>) -> u32 {
    values.sort_unstable();
    values.get(values.len() / 2).copied().unwrap_or(0)
}

/// Whether `rpm` is measurably above `base`.
fn rose(base: u32, rpm: u32) -> bool {
    if base < 100 {
        rpm > 300
    } else {
        rpm >= (base.saturating_mul(6) / 5).max(base + 200)
    }
}

/// Within 25 % of `base`. A fan that stood still may read a little over zero.
fn back_to(base: u32, rpm: u32) -> bool {
    let slack = (base / 4).max(100);
    rpm <= base + slack && rpm + slack >= base
}

/// Well below `base`, or standing still.
fn slowed(base: u32, rpm: u32) -> bool {
    rpm < base - base / 4 && (base - rpm > 200 || (base >= 100 && rpm < 100))
}

/// Every header that lost speed against `base`.
fn slowed_headers(base: &[u32], rpm: &[u32]) -> Vec<usize> {
    base.iter().zip(rpm).enumerate().filter(|(_, (&b, &r))| slowed(b, r)).map(|(ch, _)| ch).collect()
}

/// A header that was handed back and still runs near its full speed: far above its own readings,
/// which a BIOS curve moving is not.
fn held_high(base: u32, pulse_peak: u32, rpm: u32) -> bool {
    rpm >= (base.saturating_mul(3) / 2).max(base + 500) && u64::from(rpm) * 10 >= u64::from(pulse_peak) * 9
}

/// Whether two pulse peaks agree within 10 %.
fn peaks_agree(a: u32, b: u32) -> bool {
    let high = a.max(b);
    let low = a.min(b);
    high > 0 && u64::from(low) * 10 >= u64::from(high) * 9
}

fn baseline_of(samples: &[Reading]) -> Baseline {
    let count = samples.first().map_or(0, |s| s.rpm.len());
    Baseline {
        rpm: (0..count).map(|ch| median(samples.iter().map(|s| s.rpm[ch]).collect())).collect(),
        peak: (0..count).map(|ch| samples.iter().map(|s| s.rpm[ch]).max().unwrap_or(0)).collect(),
        modes: samples.first().map(|s| s.modes.clone()).unwrap_or_default(),
    }
}

fn fits(header: &str, answer: TestAnswer) -> bool {
    use TestAnswer::{CaseFan, CpuCooler, PumpOrRadiator};
    match header {
        "cpu_fan" => matches!(answer, CpuCooler | PumpOrRadiator),
        "pump_fan" => matches!(answer, PumpOrRadiator | CpuCooler | CaseFan),
        _ => matches!(answer, CaseFan | PumpOrRadiator),
    }
}

impl FanController {
    #[cfg(test)]
    pub(crate) fn set_test_seed(&mut self, seed: u64) {
        self.test_seed = Some(seed);
    }

    /// Lets the fan test run on the one checked board, as if it were only listed. For the one
    /// hands-on run; a release build does not have it.
    #[cfg(debug_assertions)]
    pub fn allow_fan_test_on_owner_board(&mut self) {
        self.test_on_owner_board = true;
    }

    fn owner_may_test(&self) -> bool {
        #[cfg(debug_assertions)]
        {
            self.test_on_owner_board
        }
        #[cfg(not(debug_assertions))]
        {
            false
        }
    }

    /// The last heartbeat of the background app, as the service saw it.
    pub fn note_daemon_beat(&mut self, beat: Option<Instant>) {
        self.daemon_beat = beat;
    }

    pub fn test_active(&self) -> bool {
        self.test.as_ref().is_some_and(Session::active)
    }

    pub fn test_status(&self) -> Option<FanTestStatus> {
        let test = self.test.as_ref()?;
        let results = test.results.iter().map(|&(ch, result)| (self.header_id(ch).to_string(), result)).collect();
        Some(FanTestStatus {
            phase: test.phase,
            step: if test.baseline.is_none() { 0 } else { (test.at + 1).min(test.rounds.len()) as u8 },
            steps: test.rounds.len() as u8,
            message: test.message.clone(),
            results,
            stop: test.stop,
        })
    }

    fn header_id(&self, ch: usize) -> &'static str {
        self.chip.as_ref().and_then(|c| c.channels().get(ch)).map_or("", |spec| spec.id)
    }

    fn daemon_heard(&self, now: Instant) -> bool {
        self.daemon_beat.is_some_and(|beat| now.saturating_duration_since(beat) < DAEMON_SILENCE)
    }

    fn cpu_c(&self) -> Option<f32> {
        self.temp_cache.get(&TempSource::Cpu).copied()
    }

    /// Everything that can be told without the chip.
    fn test_eligibility(&self, now: Instant) -> Result<(), FanError> {
        if self.test_active() {
            return Err(conflict("The fan test is already running."));
        }
        let class = board_class(self.board_product.as_deref());
        if !(class == BoardClass::Listed || (class == BoardClass::Owner && self.owner_may_test())) {
            return Err(conflict("The fan test is not for this motherboard."));
        }
        let Some(chip) = self.chip.as_ref() else { return Err(conflict("No supported fan chip was found.")) };
        if chip.map_name() != MSI_ALT1_MAP.name {
            return Err(conflict("The fan chip on this board cannot be tested."));
        }
        if self.bios_version.is_none() {
            return Err(conflict("canvas-rgb could not read the BIOS version, so it cannot keep a test result."));
        }
        if !self.state_trusted || self.chip_write_refused.is_some() {
            return Err(conflict("canvas-rgb cannot save a test result on this PC."));
        }
        if self.hold {
            return Err(conflict("Safe start is on. Leave it first."));
        }
        if self.sleep.in_window(now) {
            return Err(conflict("The PC just woke up. Try again in a moment."));
        }
        if !self.stuck.is_empty() {
            return Err(conflict("A fan is not back with the BIOS yet. Try again in a moment."));
        }
        if !self.daemon_heard(now) {
            return Err(conflict("The background app is not answering."));
        }
        Ok(())
    }

    /// Every header, the mode registers and the engine, read in one go. An error names no header:
    /// any reading that fails ends what was being done.
    fn read_all(&mut self) -> io::Result<Reading> {
        let chip = self.chip.as_mut().ok_or_else(|| io::Error::other("no fan chip"))?;
        let count = chip.channels().len();
        let mut reading = Reading { rpm: Vec::new(), duty: Vec::new(), manual: Vec::new(), modes: chip.mode_registers()? };
        for ch in 0..count {
            // Graphics fans are not tested and are not the board's to watch.
            let gpu = is_gpu_header(chip.channels()[ch].id);
            reading.rpm.push(if gpu { 0 } else { chip.read_rpm(ch)?.unwrap_or(0) });
            reading.duty.push(if gpu { None } else { chip.read_duty_percent(ch)? });
            reading.manual.push(!gpu && chip.channels()[ch].controllable() && chip.read_manual(ch)?);
        }
        Ok(reading)
    }

    /// What must hold of the fans before any of them is written. `ours` are headers this service
    /// is driving, which it hands back itself.
    fn check_before_any_write(&mut self, reading: &Reading, ours: &BTreeSet<usize>) -> Result<(), FanError> {
        if reading.manual.iter().enumerate().any(|(ch, manual)| *manual && !ours.contains(&ch)) {
            return Err(conflict(OTHER_CONTROL_MESSAGE));
        }
        if self.cpu_c().is_some_and(|t| t >= START_CPU_C) {
            return Err(conflict("The CPU is too warm to test now. Close what is busy and try again."));
        }
        let idle = self.chip.as_mut().map(|c| c.config_idle()).unwrap_or(Ok(true));
        match idle {
            Ok(true) => Ok(()),
            Ok(false) => Err(conflict(OTHER_CONTROL_MESSAGE)),
            Err(e) => Err(read_failed(&e)),
        }
    }

    /// The headers a test of this board covers, by what one reading says.
    fn testable(&self, reading: &Reading) -> (Vec<usize>, Vec<(usize, TestResult)>) {
        let mut test = Vec::new();
        let mut skipped = Vec::new();
        let channels = self.chip.as_ref().map_or(&[][..], |c| c.channels());
        for (ch, spec) in channels.iter().enumerate() {
            // `pump_fan2` has no control, and graphics fans are NVIDIA's.
            if !spec.controllable() || is_gpu_header(spec.id) || !self.header_available(spec.id) {
                continue;
            }
            match reading.duty[ch] {
                Some(duty) if duty >= NEAR_FULL_PERCENT => skipped.push((ch, TestResult::NearFullSpeed)),
                Some(0) if reading.rpm[ch] > 0 => skipped.push((ch, TestResult::DutyUnreadable)),
                Some(_) => test.push(ch),
                None => skipped.push((ch, TestResult::DutyUnreadable)),
            }
        }
        (test, skipped)
    }

    /// Checks everything and begins to read the fans. Nothing is written unless this returns `Ok`,
    /// and then only to hand back fans this service was driving.
    ///
    /// The test engine checks no authorization. Whoever wires it to the pipe or the API keeps:
    /// - `test_start` only behind a fresh administrator ticket: written by the elevated exe, in a
    ///   folder and file the service trusts by owner, age-limited with future times refused, used
    ///   up before any chip write, one start each;
    /// - the pipe request behind `admit_daemon`, never the plain `admit`;
    /// - the API behind its token, refusing web-page origins;
    /// - `test_run_next`, `test_answer` and `test_cancel` bound to the session that started;
    /// - the CLI refusing piped input, `--json` and `--run`;
    /// - `FailSensor` refused while a test runs (done in `service.rs`): it takes away the CPU
    ///   temperature and with it the stop at [`STOP_CPU_C`];
    /// - the owner-board switch behind `debug_assertions`, and the heartbeat stop.
    pub fn test_start(&mut self, now: Instant) -> Result<(), FanError> {
        self.test_eligibility(now)?;
        self.refresh_temps(now);
        let ours = self.controlled();
        let reading = self.read_all().map_err(|e| read_failed(&e))?;
        self.check_before_any_write(&reading, &ours)?;
        // Fans this service drives read as it set them; they are looked at again once handed back.
        if ours.is_empty() && self.testable(&reading).0.is_empty() {
            return Err(conflict("No fan on this board can be tested now."));
        }
        // The result has to be savable before any fan is touched.
        let path = paths::chip_path(&self.home);
        store::load_chip_state(&path).and_then(|state| store::save_chip_state(&path, &state))?;

        let released: Vec<(usize, u32)> = ours
            .iter()
            .copied()
            .filter(|&ch| !is_gpu_header(self.header_id(ch)))
            .map(|ch| (ch, reading.rpm[ch]))
            .collect();
        let released_sources: BTreeSet<TempSource> = ours
            .iter()
            .filter_map(|&ch| match self.desired(ch) {
                FanMode::Curve { source, .. } => Some(source),
                FanMode::Fixed { .. } => Some(self.fixed_source()),
                FanMode::Bios => None,
            })
            .collect();
        if let Some(why) = self.released_source_hot(&released_sources) {
            return Err(conflict(why));
        }
        let had_cpu_temp = self.cpu_c().is_some();

        self.test = Some(Session {
            phase: TestPhase::Ready,
            rounds: Vec::new(),
            at: 0,
            round: None,
            samples: Vec::new(),
            next_sample: if ours.is_empty() { now } else { now + OWN_FAN_SETTLE },
            baseline: None,
            last_request: now,
            busy_since: None,
            results: Vec::new(),
            message: None,
            had_cpu_temp,
            released,
            released_sources,
            wrote: !ours.is_empty(),
            stop: None,
            final_watch: None,
        });
        // Fans this service drives go back to the BIOS: the test measures against it. With the
        // session in place, nothing takes them again until the test ends.
        self.sleep.reapply.clear();
        for ch in 0..self.slots.len() {
            self.slots[ch].apply_pending = false;
        }
        for ch in ours {
            self.release(ch, "fan test", now);
        }
        if !self.stuck.is_empty() {
            let stuck = self.stuck.iter().copied().collect();
            self.test_stop_fault_drop("A fan did not go back to the BIOS.", stuck, now);
            return Err(conflict("A fan is not back with the BIOS yet. Try again in a moment."));
        }
        tracing::info!("fan test: started");
        self.test_tick(now);
        Ok(())
    }

    /// Begins the next round: the readings start now, and the loop does the two pulses. The blind
    /// round goes the same way and writes nothing.
    pub fn test_run_next(&mut self, now: Instant) -> Result<(), FanError> {
        let ready = self.test.as_ref().is_some_and(|t| t.phase == TestPhase::Ready && t.baseline.is_some());
        if !ready {
            return Err(conflict("The fan test is not ready for the next fan."));
        }
        if let Some(test) = self.test.as_mut() {
            test.last_request = now;
            test.message = None;
        }
        self.refresh_temps(now);
        if self.test.as_ref().is_some_and(|t| t.had_cpu_temp) && self.cpu_c().is_none() {
            let why = "The CPU temperature could not be read.";
            self.test_stop(why, now);
            return Err(conflict(why));
        }
        if self.cpu_c().is_some_and(|t| t >= START_CPU_C) {
            return Err(conflict(WARM_MESSAGE));
        }
        let reading = match self.read_all() {
            Ok(reading) => reading,
            Err(e) if is_busy(&e) => return Err(conflict(BUSY_MESSAGE)),
            Err(e) => {
                let why = read_failed(&e).to_string();
                self.test_stop(&why, now);
                return Err(conflict(&why));
            }
        };
        let idle = self.chip.as_mut().map_or(Ok(true), |c| c.config_idle());
        let modes = self.test.as_ref().and_then(|t| t.baseline.as_ref()).map(|b| &b.modes);
        // Another program at the fans is looked for first: a fan it slowed is not a fan that failed.
        let other = reading.manual.iter().any(|&m| m) || matches!(idle, Ok(false)) || modes != Some(&reading.modes);
        if let Some(baseline) = self.test.as_ref().and_then(|t| t.baseline.as_ref()).filter(|_| !other) {
            let lost = slowed_headers(&baseline.rpm, &reading.rpm);
            if !lost.is_empty() {
                self.test_stop_fault_drop("A fan slowed down or stopped.", lost, now);
                return Err(conflict("A fan slowed down or stopped."));
            }
        }
        if other || idle.is_err() {
            if matches!(&idle, Err(e) if is_busy(e)) {
                return Err(conflict(BUSY_MESSAGE));
            }
            self.test_stop(OTHER_CONTROL_MESSAGE, now);
            return Err(conflict(OTHER_CONTROL_MESSAGE));
        }
        let headers = reading.rpm.len();
        if let Some(test) = self.test.as_mut() {
            test.round = Some(Round {
                step: Step::Measuring,
                samples: vec![reading],
                next_sample: now + SAMPLE_GAP,
                base: None,
                pulse: Pulse::new(headers),
                done: Vec::new(),
                back: 0,
                answer: None,
            });
            test.phase = TestPhase::Measuring;
        }
        Ok(())
    }

    /// Ends the round with nothing kept of it, so that it can be tried again. Only while nothing
    /// is at full speed.
    fn abort_round(&mut self, why: &str) {
        if let Some(test) = self.test.as_mut() {
            test.round = None;
            test.busy_since = None;
            test.phase = TestPhase::Ready;
            test.message = Some(why.to_string());
        }
    }

    /// One turn at the chip covers the last look and the write. A busy chip or a warm CPU ends
    /// the round with nothing written; anything else that is wrong stops the test.
    fn write_full_speed(&mut self, ch: usize, now: Instant) -> bool {
        let Some(chip) = self.chip.as_mut() else {
            self.test_stop("No supported fan chip was found.", now);
            return false;
        };
        let looked = chip.take_turn(ch).and_then(|turn| {
            let manual = chip.read_manual(ch)?;
            Ok((turn, manual, chip.mode_registers()?, chip.read_duty_percent(ch)?, chip.config_idle()?))
        });
        let (turn, manual, modes, duty, idle) = match looked {
            Ok(looked) => looked,
            Err(e) if is_busy(&e) => {
                self.abort_round(BUSY_MESSAGE);
                return false;
            }
            Err(e) => {
                self.test_stop(&read_failed(&e).to_string(), now);
                return false;
            }
        };
        let expected = self.test.as_ref().and_then(|t| t.baseline.as_ref()).map(|b| &b.modes);
        if manual || !idle || Some(&modes) != expected {
            self.test_stop(OTHER_CONTROL_MESSAGE, now);
            return false;
        }
        self.refresh_temps(now);
        if self.test.as_ref().is_some_and(|t| t.had_cpu_temp) && self.cpu_c().is_none() {
            self.test_stop("The CPU temperature could not be read.", now);
            return false;
        }
        if self.cpu_c().is_some_and(|t| t >= START_CPU_C) {
            self.abort_round(WARM_MESSAGE);
            return false;
        }
        // On disk before the write, so that a restart hands this header back.
        let id = self.header_id(ch);
        self.bios_state.board = self.board_product.clone();
        self.bios_state.headers.insert(id.to_string(), SavedHeader { manual: false, duty_percent: duty });
        if let Err(e) = store::save_bios_state(&paths::bios_state_path(&self.home), &self.bios_state) {
            self.bios_state.headers.remove(id);
            self.test_stop(&format!("canvas-rgb could not save its record of the fan: {e}."), now);
            return false;
        }
        if let Some(test) = self.test.as_mut() {
            test.wrote = true;
        }
        let written = match self.chip.as_mut() {
            Some(chip) => chip.write_duty_percent(ch, TEST_PERCENT),
            None => Err(io::Error::other("no fan chip")),
        };
        drop(turn);
        if let Err(e) = written {
            // Part of the write may have landed: the header goes back at once.
            if self.test_return(ch, now) {
                self.test_stop(&format!("The fan chip did not take the speed: {e}."), now);
            } else {
                self.test_stop_fault_drop(NO_RETURN_MESSAGE, vec![ch], now);
            }
            return false;
        }
        true
    }

    /// Takes the person's answer. It is used once the measuring is over; the pulses go on.
    pub fn test_answer(&mut self, answer: TestAnswer, now: Instant) -> Result<(), FanError> {
        let asked = self.test.as_ref().is_some_and(|t| {
            t.active()
                && t.round.as_ref().is_some_and(|r| {
                    r.answer.is_none() && (r.step != Step::Measuring || !r.done.is_empty())
                })
        });
        if !asked {
            return Err(conflict("There is no question to answer."));
        }
        if answer == TestAnswer::SomethingSlowed {
            // The fan under test is the likely one, and it was heard, not measured: its pass goes.
            let current = self.test.as_ref().and_then(|t| t.rounds.get(t.at).copied().flatten());
            self.test_stop_fault_drop("You said a fan slowed or stopped.", current.into_iter().collect(), now);
            return Ok(());
        }
        let Some(test) = self.test.as_mut() else { return Ok(()) };
        test.last_request = now;
        if let Some(round) = test.round.as_mut() {
            round.answer = Some(answer);
        }
        self.judge(now);
        Ok(())
    }

    /// The person ends the test.
    pub fn test_cancel(&mut self, now: Instant) {
        match self.pulsed_fan_stopped() {
            Some(ch) => self.test_stop_fault_drop("You stopped the test. A fan had stopped.", vec![ch], now),
            None => self.test_stop("You stopped the test.", now),
        }
    }

    /// The header of the round in hand, if its fan turned before the pulse and stands now. A fan
    /// that stood before (a zero-RPM curve) looks healthy and is not named, nor is one that could
    /// not be read.
    fn pulsed_fan_stopped(&mut self) -> Option<usize> {
        let test = self.test.as_ref().filter(|test| test.active())?;
        let ch = test.rounds.get(test.at).copied().flatten()?;
        let before = *test.round.as_ref()?.base.as_ref()?.rpm.get(ch)?;
        let rpm = self.chip.as_mut()?.read_rpm(ch).ok()??;
        (before >= 100 && rpm < 100).then_some(ch)
    }

    /// Ends the full-speed part of a pulse and hands back the header, if the round has one.
    fn end_spin(&mut self, now: Instant) {
        let Some(test) = self.test.as_mut() else { return };
        if !test.active() {
            return;
        }
        let ch = test.rounds.get(test.at).copied().flatten();
        let Some(round) = test.round.as_mut().filter(|r| matches!(r.step, Step::Full(_))) else { return };
        round.step = Step::Returning(now);
        round.back = 0;
        test.phase = TestPhase::Restoring;
        if let Some(ch) = ch {
            if !self.test_return(ch, now) {
                self.test_stop_fault_drop(NO_RETURN_MESSAGE, vec![ch], now);
            }
        }
    }

    /// Writes BIOS on a header the test wrote. A failure keeps it in `bios-state.json` and retries
    /// it for as long as it takes. Never skipped for a busy chip.
    fn test_return(&mut self, ch: usize, now: Instant) -> bool {
        let id = self.header_id(ch);
        let result = match self.chip.as_mut() {
            Some(chip) => return_to_bios(chip.as_mut(), ch),
            None => Err("no fan chip".into()),
        };
        match result {
            Ok(()) => {
                self.remove_saved_header(id);
                true
            }
            Err(e) => {
                tracing::error!(header = id, error = %e, "fan test: could not return the header to BIOS; retrying");
                self.stuck.insert(ch);
                if let Some(slot) = self.slots.get_mut(ch) {
                    slot.stuck_retries = 0;
                    slot.stuck_retry_at = Some(now + Duration::from_secs(1));
                    slot.override_reason = Some(format!("could not return to BIOS: {e}"));
                }
                false
            }
        }
    }

    /// Removes one header from the saved test result, in memory and in `chip.toml`.
    /// Returns a note when `chip.toml` could not be saved; memory is still updated first.
    ///
    /// `driven`: canvas-rgb was driving this fan when the test began. It leaves only `chip.toml`
    /// then, so the profile takes it back and it turns now, instead of standing still on the BIOS;
    /// from the next start the BIOS has it.
    fn drop_tested_header(&mut self, ch: usize, driven: bool) -> Option<String> {
        let id = self.header_id(ch);
        if id.is_empty() {
            return None;
        }
        let matches = self.tested.as_ref().is_some_and(|t| {
            t.stands_for(self.board_product.as_deref(), self.bios_version.as_deref(), MSI_ALT1_MAP.version)
                && t.headers.contains(id)
        });
        if !matches {
            return None;
        }
        self.dropped_passes.insert(id.to_string());
        // Leave memory first so `header_writable` is false at once, even if saving fails.
        if let Some(tested) = self.tested.as_mut().filter(|_| !driven) {
            tested.headers.remove(id);
        }
        let path = paths::chip_path(&self.home);
        let saved = store::load_chip_state(&path).and_then(|mut state| {
            if let Some(tested) = state.tested.as_mut() {
                tested.headers.remove(id);
            }
            store::save_chip_state(&path, &state)
        });
        match saved {
            Ok(()) => {
                tracing::warn!(header = id, "fan test: dropped header from saved test result");
                None
            }
            Err(e) => {
                tracing::error!(header = id, error = %e, "fan test: could not save dropped header");
                Some(format!("The change could not be saved to chip.toml: {e}."))
            }
        }
    }

    /// Ends the test with nothing saved because a fan slowed, stopped, or did not return.
    fn test_stop_fault(&mut self, why: &str, now: Instant) {
        self.test_stop_inner(why, true, Vec::new(), now);
    }

    /// Like [`Self::test_stop_fault`], also dropping the headers that failed from the saved
    /// result: a fan that slowed or stopped on the BIOS must not be driven, and released, again.
    fn test_stop_fault_drop(&mut self, why: &str, failed: Vec<usize>, now: Instant) {
        self.test_stop_inner(why, true, failed, now);
    }

    /// Ends the test with nothing saved: the fan in hand goes back, and then the profile is
    /// applied again, which safe start and a sleep hold back as always.
    pub(super) fn test_stop(&mut self, why: &str, now: Instant) {
        self.test_stop_inner(why, false, Vec::new(), now);
    }

    fn test_stop_inner(&mut self, why: &str, mut fault: bool, mut failed: Vec<usize>, now: Instant) {
        if !self.test_active() {
            return;
        }
        let written = self.test.as_ref().and_then(Session::written);
        let mut message = why.to_string();
        if let Some(ch) = written {
            if !self.test_return(ch, now) {
                message = NO_RETURN_MESSAGE.into();
                fault = true;
                if !failed.contains(&ch) {
                    failed.push(ch);
                }
            }
        }
        // Drop the failed headers before the session shows as stopped. One note is enough.
        let mut note = None;
        let mut left_to_bios = false;
        for ch in failed {
            let driven = self.test.as_ref().is_some_and(|t| t.released.iter().any(|&(released, _)| released == ch));
            let unsaved = self.drop_tested_header(ch, driven);
            left_to_bios |= driven && unsaved.is_none() && self.dropped_passes.contains(self.header_id(ch));
            note = unsaved.or(note);
        }
        if let Some(note) = note {
            message = format!("{message} {note}");
        }
        if left_to_bios {
            message = format!("{message} {LEFT_TO_BIOS_MESSAGE}");
        }
        if let Some(test) = self.test.as_mut() {
            test.phase = TestPhase::Stopped;
            test.results.clear();
            test.round = None;
            test.final_watch = None;
            test.message = Some(message);
            test.stop = Some(if fault {
                FanTestStop::FanFault
            } else if test.wrote {
                FanTestStop::AfterWrite
            } else {
                FanTestStop::BeforeWrite
            });
        }
        tracing::warn!(reason = why, "fan test: stopped, nothing saved");
        // A header still owed to the BIOS is not taken again before it is back.
        for ch in 0..self.slots.len() {
            if self.stuck.contains(&ch) {
                self.slots[ch].startup_deferred = self.may_write(ch);
            } else {
                self.apply_header(ch, now);
            }
        }
    }

    /// Ends the test without a write of its own, for a caller that hands every header back.
    pub(super) fn test_abandon(&mut self, why: &str) {
        if let Some(test) = self.test.as_mut().filter(|test| test.active()) {
            test.phase = TestPhase::Stopped;
            test.results.clear();
            test.round = None;
            test.final_watch = None;
            test.message = Some(why.to_string());
            test.stop = Some(if test.wrote { FanTestStop::AfterWrite } else { FanTestStop::BeforeWrite });
            tracing::warn!(reason = why, "fan test: stopped, nothing saved");
        }
    }

    /// The test's part of the 1 Hz loop, after the temperatures are read.
    pub(super) fn test_tick(&mut self, now: Instant) {
        if !self.test_active() {
            return;
        }
        if let Some(why) = self.must_stop(now) {
            self.test_stop(why, now);
            return;
        }
        let Some(test) = self.test.as_ref() else { return };
        if test.baseline.is_none() && now < test.next_sample {
            return;
        }
        let reading = match self.read_all() {
            Ok(reading) => reading,
            Err(e) if is_busy(&e) => {
                self.test_wait_for_chip(now);
                return;
            }
            Err(e) => {
                self.test_stop(&read_failed(&e).to_string(), now);
                return;
            }
        };
        if let Some(test) = self.test.as_mut() {
            test.busy_since = None;
        }
        if self.test.as_ref().is_some_and(|t| t.baseline.is_none()) {
            self.take_sample(reading, now);
        } else {
            self.watch_round(reading, now);
        }
    }

    /// Whether a sensor followed by a released fan has reached its hot limit.
    fn released_source_hot(&self, sources: &BTreeSet<TempSource>) -> Option<&'static str> {
        for source in sources {
            let Some(&temp) = self.temp_cache.get(source) else { continue };
            let kind = source.hot_kind();
            let limit_c = hot_limit_status(kind, &self.config.hot_limits, self.rated_for(kind)).limit_c;
            if temp >= limit_c {
                return Some(match kind {
                    HotKind::Cpu => "The CPU reached its hot limit.",
                    HotKind::Gpu => "The GPU reached its hot limit.",
                    HotKind::Board => "A board temperature reached its hot limit.",
                });
            }
        }
        None
    }

    /// The stops that need no reading of the chip.
    fn must_stop(&self, now: Instant) -> Option<&'static str> {
        let test = self.test.as_ref()?;
        if test.had_cpu_temp && self.cpu_c().is_none() {
            return Some("The CPU temperature could not be read.");
        }
        if self.cpu_c().is_some_and(|t| t >= STOP_CPU_C) {
            return Some("The CPU got too hot.");
        }
        if let Some(why) = self.released_source_hot(&test.released_sources) {
            return Some(why);
        }
        if now.saturating_duration_since(test.last_request) >= IDLE_LIMIT {
            return Some("Nothing was asked for 5 minutes.");
        }
        if !self.daemon_heard(now) {
            return Some("The background app stopped answering.");
        }
        None
    }

    /// Another program has the chip. The fan in hand still goes back on time.
    fn test_wait_for_chip(&mut self, now: Instant) {
        let Some(test) = self.test.as_mut() else { return };
        // Between rounds nothing is at full speed, so it may keep the chip as long as it likes.
        // During the final watch before saving, a busy chip must stop the test rather than pass it.
        let Some(step) = test.round.as_ref().map(|r| r.step) else {
            if let Some(started) = test.final_watch {
                let since = *test.busy_since.get_or_insert(now);
                if now.saturating_duration_since(since) >= Duration::from_millis(SENSOR_LOSS_TIMEOUT_MS)
                    || now.saturating_duration_since(started) >= FINAL_WATCH_TIME
                {
                    self.test_stop_fault(KEPT_MESSAGE, now);
                }
                return;
            }
            if test.baseline.is_some() {
                test.busy_since = None;
                return;
            }
            let since = *test.busy_since.get_or_insert(now);
            if now.saturating_duration_since(since) >= Duration::from_millis(SENSOR_LOSS_TIMEOUT_MS) {
                self.test_stop(KEPT_MESSAGE, now);
            }
            return;
        };
        let since = *test.busy_since.get_or_insert(now);
        let spinning_out = matches!(step, Step::Full(at) if now >= at + SPIN_TIME);
        let unverified = matches!(step, Step::Returning(at) if now >= at + RETURN_TIME);
        if now.saturating_duration_since(since) >= Duration::from_millis(SENSOR_LOSS_TIMEOUT_MS) || unverified {
            if step == Step::Measuring {
                self.abort_round(KEPT_MESSAGE);
            } else {
                self.test_stop(KEPT_MESSAGE, now);
            }
        } else if spinning_out {
            self.end_spin(now);
        }
    }

    fn take_sample(&mut self, reading: Reading, now: Instant) {
        if let Err(e) = self.check_before_any_write(&reading, &BTreeSet::new()) {
            self.test_stop(&e.to_string(), now);
            return;
        }
        let Some(test) = self.test.as_mut() else { return };
        if test.samples.first().is_some_and(|first| first.modes != reading.modes) {
            self.test_stop(OTHER_CONTROL_MESSAGE, now);
            return;
        }
        test.samples.push(reading);
        test.next_sample = now + SAMPLE_GAP;
        if test.samples.len() < SAMPLES {
            return;
        }
        let samples = std::mem::take(&mut test.samples);
        let baseline = baseline_of(&samples);
        let stopped: Vec<usize> = test
            .released
            .iter()
            .filter(|&&(ch, before)| before >= 100 && baseline.rpm.get(ch).is_some_and(|&rpm| rpm < 100))
            .map(|&(ch, _)| ch)
            .collect();
        if !stopped.is_empty() {
            let why = "A fan canvas-rgb was controlling slowed down or stopped on the BIOS.";
            self.test_stop_fault_drop(why, stopped, now);
            return;
        }
        let Some(last) = samples.last() else { return };
        let (mut eligible, mut skipped) = self.testable(last);
        // A header that looked near full or unreadable in any sample is left out.
        for sample in &samples {
            for (ch, why) in self.testable(sample).1 {
                if eligible.contains(&ch) {
                    eligible.retain(|&e| e != ch);
                    skipped.push((ch, why));
                }
            }
        }
        if eligible.is_empty() {
            self.test_stop("No fan on this board can be tested now.", now);
            return;
        }
        let seed = self.test_seed.unwrap_or_else(random_seed);
        let mut rounds: Vec<Option<usize>> = eligible.into_iter().map(Some).collect();
        rounds.insert((seed % (rounds.len() as u64 + 1)) as usize, None);
        if let Some(test) = self.test.as_mut() {
            test.rounds = rounds;
            test.results = skipped;
            test.baseline = Some(baseline);
        }
    }

    /// Watches the whole chip while a round is in hand, and moves the round along.
    fn watch_round(&mut self, reading: Reading, now: Instant) {
        let Some(test) = self.test.as_ref() else { return };
        let Some(initial) = test.baseline.as_ref() else { return };
        let current = test.rounds.get(test.at).copied().flatten();

        let mut expected = initial.modes.clone();
        if let Some(ch) = test.written() {
            let spec = self.chip.as_ref().and_then(|c| c.channels().get(ch));
            if let Some((reg, bit)) = spec.and_then(|s| Some((s.mode_reg, s.mode_bit?))) {
                for (at, value) in &mut expected {
                    if *at == reg {
                        *value |= 1 << bit;
                    }
                }
            }
        }
        if reading.modes != expected {
            self.test_stop("A fan setting changed that the test did not change.", now);
            return;
        }
        let Some(round) = test.round.as_ref() else {
            let lost = slowed_headers(&initial.rpm, &reading.rpm);
            if !lost.is_empty() {
                self.test_stop_fault_drop("A fan slowed down or stopped.", lost, now);
                return;
            }
            if let Some(started) = test.final_watch {
                if now.saturating_duration_since(started) >= FINAL_WATCH_TIME {
                    self.finish_test(now);
                }
            }
            return;
        };
        // No fan may lose speed while a round is in hand, the question included. The header being
        // pulsed is left out only while it is up or on its way down.
        let pulsing = matches!(round.step, Step::Full(_) | Step::Returning(_));
        let before = match round.base.as_ref() {
            Some(base) => Some(&base.rpm),
            None => round.samples.first().map(|s| &s.rpm),
        };
        let mut lost = before.map_or_else(Vec::new, |before| slowed_headers(before, &reading.rpm));
        lost.retain(|&ch| !(pulsing && current == Some(ch)));
        if !lost.is_empty() {
            self.test_stop_fault_drop("A fan slowed down or stopped.", lost, now);
            return;
        }
        match round.step {
            Step::Measuring => self.measure(reading, current, now),
            Step::Full(since) => self.watch_full(&reading, current, since, now),
            Step::Returning(since) => self.watch_return(&reading, current, since, now),
            Step::Asking => {}
        }
    }

    /// Takes a pulse's baseline, and writes once there are enough readings.
    fn measure(&mut self, reading: Reading, current: Option<usize>, now: Instant) {
        let Some(round) = self.test.as_mut().and_then(|t| t.round.as_mut()) else { return };
        if now < round.next_sample {
            return;
        }
        round.samples.push(reading);
        round.next_sample = now + SAMPLE_GAP;
        if round.samples.len() < SAMPLES {
            return;
        }
        let base = baseline_of(&std::mem::take(&mut round.samples));
        round.pulse = Pulse::new(base.rpm.len());
        let peak = current.map_or(0, |ch| base.peak[ch]);
        round.base = Some(base);
        if let Some(ch) = current {
            if !self.write_full_speed(ch, now) {
                return;
            }
            tracing::info!(header = self.header_id(ch), baseline_rpm = peak, "fan test: full speed");
        }
        if let Some(test) = self.test.as_mut() {
            if let Some(round) = test.round.as_mut() {
                round.step = Step::Full(now);
                test.phase = TestPhase::Spinning;
            }
        }
    }

    fn watch_full(&mut self, reading: &Reading, current: Option<usize>, since: Instant, now: Instant) {
        let elapsed = now.saturating_duration_since(since);
        let Some(round) = self.test.as_mut().and_then(|t| t.round.as_mut()) else { return };
        let Some(base) = round.base.as_ref() else { return };
        for (ch, &rpm) in reading.rpm.iter().enumerate() {
            round.pulse.look(ch, base.peak[ch], rpm);
        }
        if let Some(ch) = current {
            round.pulse.peak = round.pulse.peak.max(reading.rpm[ch]);
            let told = reading.duty[ch].is_some_and(|duty| duty >= 98);
            if elapsed >= DUTY_SETTLE && !told {
                self.test_stop("The fan chip did not report the speed it was given.", now);
                return;
            }
        }
        if elapsed >= SPIN_TIME {
            self.end_spin(now);
        }
    }

    /// Waits until the pulsed header, and every header that rose with it, is back down.
    fn watch_return(&mut self, reading: &Reading, current: Option<usize>, since: Instant, now: Instant) {
        let elapsed = now.saturating_duration_since(since);
        let Some(round) = self.test.as_mut().and_then(|t| t.round.as_mut()) else { return };
        let Some(base) = round.base.as_ref() else { return };
        let mut back = true;
        for (ch, &rpm) in reading.rpm.iter().enumerate() {
            if current == Some(ch) {
                back &= back_to(base.rpm[ch], rpm) && !rose(base.peak[ch], rpm);
            } else {
                round.pulse.look(ch, base.peak[ch], rpm);
                back &= !(round.pulse.rose[ch] && rose(base.peak[ch], rpm));
            }
        }
        round.back = if back { round.back.saturating_add(1) } else { 0 };
        if elapsed >= MIN_RESTORE_TIME && round.back >= IN_A_ROW {
            let headers = base.rpm.len();
            round.done.push(std::mem::replace(&mut round.pulse, Pulse::new(headers)));
            if round.done.len() < PULSES {
                round.step = Step::Measuring;
                round.next_sample = now + SAMPLE_GAP;
                if let Some(test) = self.test.as_mut() {
                    test.phase = TestPhase::Measuring;
                }
                return;
            }
        } else if elapsed >= RETURN_TIME {
            // The pulse is not kept, so the header cannot pass.
            // Stop whenever the pulsed fan came back slowed or stopped, early answer or not.
            if current.is_some_and(|ch| slowed(base.rpm[ch], reading.rpm[ch])) {
                self.test_stop_fault_drop("A fan slowed down or stopped.", current.into_iter().collect(), now);
                return;
            }
            // The chip has taken the return. A header far above its speed with no other fan up is
            // one that did not come down; anything else is the fans moving on their own.
            let alone = !round.pulse.rose.iter().enumerate().any(|(ch, &up)| up && current != Some(ch));
            if current.is_some_and(|ch| alone && held_high(base.rpm[ch], round.pulse.peak, reading.rpm[ch])) {
                self.test_stop_fault_drop(NO_RETURN_MESSAGE, current.into_iter().collect(), now);
                return;
            }
        } else {
            return;
        }
        round.step = Step::Asking;
        self.judge(now);
    }

    /// Ends the round once the measuring is over and the person has answered.
    fn judge(&mut self, now: Instant) {
        let Some(test) = self.test.as_mut() else { return };
        if !test.active() {
            return;
        }
        let Some(round) = test.round.as_ref() else { return };
        if round.step != Step::Asking {
            return;
        }
        let Some(answer) = round.answer else {
            test.phase = TestPhase::Asking;
            return;
        };
        let channels = self.chip.as_ref().map_or(&[][..], |c| c.channels());
        match test.rounds.get(test.at).copied().flatten() {
            None => {
                if !matches!(answer, TestAnswer::Nothing | TestAnswer::NotSure) {
                    self.test_stop(BLIND_MESSAGE, now);
                    return;
                }
            }
            Some(ch) => {
                let header = channels.get(ch).map_or("", |s| s.id);
                // A pulse is kept only once its fans came back. Its duty was read back, or the test
                // stopped (see `watch_full`).
                let told = round.done.len() == PULSES;
                let rises = round.done.iter().filter(|p| p.rose[ch]).count();
                let ended_up = told && round.done.iter().all(|p| p.run[ch] >= END_UP_READINGS);
                let agree = told && peaks_agree(round.done[0].peak, round.done[1].peak);
                let with = (0..channels.len()).find(|&other| other != ch && round.done.iter().all(|p| p.rose[other]));
                let result = if !told {
                    TestResult::CouldNotTell
                } else if rises == 0 {
                    TestResult::NoRise
                } else if rises < PULSES || !ended_up || !agree {
                    TestResult::CouldNotTell
                } else if let Some(other) = with {
                    TestResult::MovedTogether(channels[other].id)
                } else if !fits(header, answer) {
                    TestResult::Mismatch
                } else {
                    TestResult::Passed
                };
                test.message = match result {
                    TestResult::MovedTogether(other) => Some(format!(
                        "{header} and {other} sped up together, so canvas-rgb could not tell which one it controls. You can run the test again."
                    )),
                    TestResult::CouldNotTell => Some(format!(
                        "canvas-rgb could not tell whether it controls {header}. You can run the test again."
                    )),
                    _ => None,
                };
                tracing::info!(header, ?answer, rises, ?result, "fan test: header done");
                test.results.push((ch, result));
            }
        }
        let Some(test) = self.test.as_mut() else { return };
        test.round = None;
        test.at += 1;
        if test.at < test.rounds.len() {
            test.phase = TestPhase::Ready;
        } else {
            test.final_watch = Some(now);
            test.busy_since = None;
            test.phase = TestPhase::Restoring;
            test.message = Some(FINAL_WATCH_MESSAGE.into());
        }
    }

    /// Saves what passed, once, and applies the profile again.
    fn finish_test(&mut self, now: Instant) {
        let Some(board) = self.board_product.as_deref().map(normalize_board) else { return };
        let Some(test) = self.test.as_ref() else { return };
        // An earlier result of this board stands for the headers this run did not try.
        let mut headers = self
            .tested
            .as_ref()
            .filter(|tested| {
                tested.stands_for(
                    self.board_product.as_deref(),
                    self.bios_version.as_deref(),
                    MSI_ALT1_MAP.version,
                )
            })
            .map_or_else(BTreeSet::new, |tested| tested.headers.clone());
        // A driven fan that lost its pass is still in memory, so that it turns: it is not saved
        // back. A run that tried it again has the last word.
        let tried: BTreeSet<&str> = test
            .results
            .iter()
            .filter(|(_, result)| !matches!(result, TestResult::NearFullSpeed | TestResult::DutyUnreadable))
            .map(|&(ch, _)| self.header_id(ch))
            .collect();
        let still_driven: Vec<String> = self
            .dropped_passes
            .iter()
            .filter(|&id| !tried.contains(id.as_str()) && headers.remove(id))
            .cloned()
            .collect();
        for &(ch, result) in &test.results {
            match result {
                TestResult::Passed => headers.insert(self.header_id(ch).to_string()),
                TestResult::NoRise
                | TestResult::Mismatch
                | TestResult::CouldNotTell
                | TestResult::MovedTogether(_) => headers.remove(self.header_id(ch)),
                TestResult::NearFullSpeed | TestResult::DutyUnreadable => false,
            };
        }
        let tested = TestedBoard {
            board,
            headers,
            bios_version: self.bios_version.clone().unwrap_or_default(),
            map_version: MSI_ALT1_MAP.version,
            app_version: env!("CARGO_PKG_VERSION").into(),
            at_ms: SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64),
        };
        let path = paths::chip_path(&self.home);
        let saved = store::load_chip_state(&path).and_then(|mut state| {
            state.tested = Some(tested.clone());
            store::save_chip_state(&path, &state)
        });
        match saved {
            Ok(()) => {
                tracing::info!(headers = ?tested.headers, "fan test: finished and saved");
                self.dropped_passes.retain(|id| !tried.contains(id.as_str()));
                let mut tested = tested;
                tested.headers.extend(still_driven);
                self.tested = Some(tested);
                if let Some(test) = self.test.as_mut() {
                    test.phase = TestPhase::Done;
                    test.final_watch = None;
                    test.message = None;
                }
                self.apply_profile(now);
            }
            Err(e) => self.test_stop(&format!("The result could not be saved: {e}."), now),
        }
    }
}

fn read_failed(error: &io::Error) -> FanError {
    if is_busy(error) {
        conflict(BUSY_MESSAGE)
    } else {
        FanError::Conflict(format!("The fan chip could not be read: {error}."))
    }
}
