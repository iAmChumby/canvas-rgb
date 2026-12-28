//! The fan test (#1146) over the register simulation. What these assert is what reaches the chip.

use crate::chip::{FanChip, Nct6687, DEFAULT_MAP, MSI_ALT1_MAP, SIO_PORT};
use crate::fakes::{FakeChip, FakeIsaLock, FakeTemp, FAKE_BIOS};
use crate::gpu_fans::CompositeChip;
use crate::fans::{
    FanController, FanTestStatus, TestAnswer, TestPhase, TestResult, BLIND_MESSAGE, BUSY_MESSAGE, NO_RETURN_MESSAGE,
    OTHER_CONTROL_MESSAGE,
};
use crate::paths;
use crate::store::{self, TestedBoard};
use crate::temps::TempReader;
use canvas_proto::api::SafeStartMode;
use canvas_proto::config::FansFile;
use canvas_proto::fans::{FanMode, TempSource};
use std::collections::BTreeMap;
use std::time::{Duration, Instant, SystemTime};
use tempfile::TempDir;

const LISTED: &str = "MAG X870 TOMAHAWK WIFI (MS-7E51)";
const OWNER: &str = "PRO B850-P WIFI (MS-7E56)";
/// Channels of msi_alt1: cpu_fan 0, pump_fan 1, sys_fan1..6 2..7.
const HEADERS: [&str; 8] = ["cpu_fan", "pump_fan", "sys_fan1", "sys_fan2", "sys_fan3", "sys_fan4", "sys_fan5", "sys_fan6"];
/// The raw duty of 100 %.
const FULL: u8 = 255;

struct Rig {
    dir: TempDir,
    chip: FakeChip,
    cpu: FakeTemp,
    lock: FakeIsaLock,
    fans: FanController,
    now: Instant,
    started: Instant,
    wall: SystemTime,
    beating: bool,
}

fn controller(dir: &TempDir, chip: &FakeChip, cpu: &FakeTemp, lock: &FakeIsaLock, board: &str) -> FanController {
    let chip_box: Box<dyn FanChip> = Box::new(
        Nct6687::detect_at_with(chip.clone(), MSI_ALT1_MAP, SIO_PORT, Box::new(lock.clone())).unwrap(),
    );
    let temps = BTreeMap::from([(TempSource::Cpu, Box::new(cpu.clone()) as Box<dyn TempReader>)]);
    let mut fans = FanController::new(dir.path().to_path_buf(), Some(chip_box), None, temps, FansFile::default());
    fans.set_board_product(Some(board.into()));
    fans.set_bios_version(Some(FAKE_BIOS.into()));
    fans.set_state_trusted(true);
    if let Ok(state) = store::load_chip_state(&paths::chip_path(dir.path())) {
        fans.set_tested_board(state.tested);
    }
    fans
}

fn rig_on(board: &str) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let cpu = FakeTemp::new(40.0);
    let lock = FakeIsaLock::default();
    let mut fans = controller(&dir, &chip, &cpu, &lock, board);
    let now = Instant::now();
    fans.startup(now);
    fans.note_daemon_beat(Some(now));
    fans.set_test_seed(u64::MAX); // the blind round comes last: u64::MAX % 9 == 6
    Rig { dir, chip, cpu, lock, fans, now, started: now, wall: SystemTime::UNIX_EPOCH, beating: true }
}

fn rig() -> Rig {
    rig_on(LISTED)
}

impl Rig {
    /// One second of the service loop.
    fn step(&mut self) {
        self.now += Duration::from_secs(1);
        self.wall += Duration::from_secs(1);
        self.chip.advance(Duration::from_secs(1));
        if self.beating {
            self.fans.note_daemon_beat(Some(self.now));
        }
        self.fans.tick_at(self.now, self.wall);
    }

    fn steps(&mut self, n: u32) {
        for _ in 0..n {
            self.step();
        }
    }

    fn status(&self) -> FanTestStatus {
        self.fans.test_status().expect("a test")
    }

    fn phase(&self) -> TestPhase {
        self.status().phase
    }

    fn message(&self) -> String {
        self.status().message.unwrap_or_default()
    }

    fn until(&mut self, phase: TestPhase) {
        for _ in 0..60 {
            if self.phase() == phase {
                return;
            }
            self.step();
        }
        panic!("never {phase:?}: {:?}", self.status());
    }

    /// Starts and reads the fans.
    fn ready(&mut self) {
        self.fans.test_start(self.now).unwrap();
        self.steps(3);
        assert_eq!((self.phase(), self.status().step), (TestPhase::Ready, 1), "{:?}", self.status());
    }

    fn run_next(&mut self) {
        self.fans.test_run_next(self.now).unwrap();
    }

    /// Begins a round and waits for its first write (the blind round has none).
    fn spin_up(&mut self) {
        self.run_next();
        self.until(TestPhase::Spinning);
    }

    fn manual(&self) -> Vec<usize> {
        (0..8).filter(|&ch| self.chip.manual(ch)).collect()
    }

    /// The header this round writes, `None` in the blind round.
    fn round_header(&mut self) -> Option<usize> {
        self.spin_up();
        self.manual().first().copied()
    }

    /// What a person with a correctly wired PC answers.
    fn right_answer(header: Option<usize>) -> TestAnswer {
        match header {
            None => TestAnswer::Nothing,
            Some(0) => TestAnswer::CpuCooler,
            Some(1) => TestAnswer::PumpOrRadiator,
            Some(_) => TestAnswer::CaseFan,
        }
    }

    /// One whole round: speed up, listen, answer once asked.
    fn round(&mut self, answer: impl Fn(Option<usize>) -> TestAnswer) -> Option<usize> {
        self.step();
        let header = self.round_header();
        self.until(TestPhase::Asking);
        self.fans.test_answer(answer(header), self.now).unwrap();
        header
    }

    fn whole_test(&mut self, answer: impl Fn(Option<usize>) -> TestAnswer + Copy) {
        self.ready();
        for _ in 0..20 {
            if self.phase() != TestPhase::Ready {
                break;
            }
            self.round(answer);
        }
        if self.phase() == TestPhase::Restoring {
            for _ in 0..40 {
                if self.phase() != TestPhase::Restoring {
                    return;
                }
                self.step();
            }
        }
        if matches!(self.phase(), TestPhase::Done | TestPhase::Stopped) {
            return;
        }
        panic!("the test never ended: {:?}", self.status());
    }

    fn passed(&self) -> Vec<String> {
        self.status().results.into_iter().filter(|(_, r)| *r == TestResult::Passed).map(|(id, _)| id).collect()
    }

    fn saved(&self) -> Option<TestedBoard> {
        store::load_chip_state(&paths::chip_path(self.dir.path())).unwrap().tested
    }

    fn assert_stopped(&mut self, reason_part: &str) {
        assert_eq!(self.phase(), TestPhase::Stopped, "{reason_part}: {:?}", self.status());
        assert!(self.message().contains(reason_part), "{}", self.message());
        assert!(self.status().results.is_empty(), "nothing of a stopped test counts");
        assert!(self.saved().is_none(), "nothing saved");
    }
}

/// A round that keeps ending back at `Ready` must fail a loop, not spin it.
fn asked_bound(r: &Rig) {
    assert!(r.now < r.started + Duration::from_secs(3600), "the test never ended: {:?}", r.status());
}

/// Every write to a duty register so far.
fn duty_writes(chip: &FakeChip) -> Vec<(u16, u8)> {
    let regs: Vec<u16> = MSI_ALT1_MAP.channels.iter().filter_map(|c| c.pwm_write_reg).collect();
    chip.writes_log().into_iter().filter(|(reg, _)| regs.contains(reg)).collect()
}

fn record(dir: &TempDir) -> Vec<String> {
    store::load_bios_state(&paths::bios_state_path(dir.path())).unwrap().headers.into_keys().collect()
}

#[test]
fn a_correctly_wired_board_passes_every_header_and_is_saved_once_at_the_end() {
    let mut r = rig();
    r.ready();
    assert_eq!(r.status().steps, 9, "8 headers and the blind round");
    let mut asked = 0;
    while r.phase() == TestPhase::Ready {
        assert!(r.saved().is_none(), "not saved before the end");
        asked_bound(&r);
        r.round(Rig::right_answer);
        asked += 1;
    }
    assert_eq!((asked, r.phase()), (9, TestPhase::Restoring));
    assert!(r.saved().is_none(), "not saved before the final watch completes");
    assert_eq!(r.message(), "Checking that every fan is back");
    r.until(TestPhase::Done);
    assert_eq!(r.passed(), HEADERS);
    let saved = r.saved().unwrap();
    assert_eq!(saved.board, LISTED.to_ascii_lowercase());
    assert_eq!(saved.headers.len(), 8);
    assert!(r.fans.may_write(2), "unlocked at once");
    assert!(r.manual().is_empty() && record(&r.dir).is_empty());
    assert_eq!(duty_writes(&r.chip).len(), 16, "two pulses a header, none in the blind round");
    assert!(duty_writes(&r.chip).iter().all(|&(_, raw)| raw == FULL));
}

#[test]
fn no_write_before_every_precondition_holds() {
    type Setup = (&'static str, fn(&mut Rig));
    let cases: [Setup; 12] = [
        ("unlisted board", |r| r.fans.set_board_product(Some("PRO B850 SOMETHING NEW (MS-7F00)".into()))),
        ("owner board", |r| r.fans.set_board_product(Some(OWNER.into()))),
        ("record not trusted", |r| r.fans.set_state_trusted(false)),
        ("chip.toml refused", |r| r.fans.refuse_chip_writes("newer".into())),
        ("chip.toml cannot be written", |r| std::fs::create_dir(r.dir.path().join("chip.toml.tmp")).unwrap()),
        ("safe start", |r| r.fans.sync_hold(SafeStartMode::Safe, r.now)),
        ("just woke", |r| r.fans.on_resume(r.now, "test")),
        ("no daemon", |r| r.fans.note_daemon_beat(None)),
        ("another program's fan", |r| {
            let mut other = Nct6687::detect(r.chip.clone(), MSI_ALT1_MAP).unwrap();
            other.set_manual(3, true).unwrap();
        }),
        ("warm CPU", |r| r.cpu.set(Some(80.0))),
        ("engine open", |r| r.chip.set_engine_open(true)),
        ("busy chip", |r| r.lock.set_other_holds(true)),
    ];
    for (name, setup) in cases {
        let mut r = rig();
        setup(&mut r);
        let before = r.chip.writes_log();
        assert!(r.fans.test_start(r.now).is_err(), "{name} must refuse");
        assert!(r.fans.test_run_next(r.now).is_err(), "{name}");
        assert_eq!(r.chip.writes_log(), before, "{name}: written to");
        assert!(!r.fans.test_active(), "{name}");
    }
    // No chip table but msi_alt1.
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(DEFAULT_MAP);
    let boxed: Box<dyn FanChip> = Box::new(Nct6687::detect(chip.clone(), DEFAULT_MAP).unwrap());
    let mut fans = FanController::new(dir.path().to_path_buf(), Some(boxed), None, BTreeMap::new(), FansFile::default());
    fans.set_board_product(Some(LISTED.into()));
    fans.set_state_trusted(true);
    fans.note_daemon_beat(Some(Instant::now()));
    assert!(fans.test_start(Instant::now()).is_err());
    assert!(chip.writes_log().is_empty());
}

/// What turns up while the fans are being read still stops before any write.
#[test]
fn a_precondition_lost_while_reading_stops_with_no_write() {
    type Change = (&'static str, fn(&mut Rig));
    let cases: [Change; 3] = [
        ("warm CPU", |r| r.cpu.set(Some(85.0))),
        ("engine open", |r| r.chip.set_engine_open(true)),
        ("another program", |r| {
            let mut other = Nct6687::detect(r.chip.clone(), MSI_ALT1_MAP).unwrap();
            other.set_manual(1, true).unwrap();
        }),
    ];
    for (name, change) in cases {
        let mut r = rig();
        r.fans.test_start(r.now).unwrap();
        change(&mut r);
        let before = r.chip.writes_log();
        r.steps(3);
        assert_eq!(r.phase(), TestPhase::Stopped, "{name}");
        assert!(r.fans.test_run_next(r.now).is_err());
        assert_eq!(r.chip.writes_log(), before, "{name}");
    }
}

#[test]
fn the_record_is_on_disk_before_the_first_write() {
    let mut r = rig();
    r.ready();
    // A disk that takes no record: nothing is written to the chip.
    std::fs::create_dir(r.dir.path().join("bios-state.json.tmp")).unwrap();
    let before = r.chip.writes_log();
    r.run_next();
    r.steps(3);
    assert_eq!(r.chip.writes_log(), before);
    r.assert_stopped("could not save its record");

    let mut r = rig();
    r.ready();
    let header = r.round_header().unwrap();
    assert_eq!(record(&r.dir), [HEADERS[header]]);
    assert_eq!(duty_writes(&r.chip), [(MSI_ALT1_MAP.channels[header].pwm_write_reg.unwrap(), FULL)]);
}

#[test]
fn a_fan_goes_back_after_ten_seconds_with_no_answer() {
    let mut r = rig();
    r.ready();
    r.spin_up();
    r.steps(8);
    assert_eq!((r.manual().len(), r.phase()), (1, TestPhase::Spinning));
    r.step();
    assert!(r.manual().is_empty(), "back by the ninth second");
    r.until(TestPhase::Asking);
    assert!(record(&r.dir).is_empty());
}

#[test]
fn an_early_answer_waits_for_both_pulses() {
    let mut r = rig();
    r.ready();
    r.spin_up();
    r.steps(2);
    r.fans.test_answer(TestAnswer::CpuCooler, r.now).unwrap();
    assert_eq!((r.manual(), r.phase()), (vec![0], TestPhase::Spinning), "the pulse goes on");
    assert!(r.fans.test_answer(TestAnswer::CaseFan, r.now).is_err(), "one answer a round");
    r.until(TestPhase::Ready);
    assert_eq!(duty_writes(&r.chip).len(), 2, "two pulses");
    assert_eq!(r.status().results, [("cpu_fan".to_string(), TestResult::Passed)]);
}

#[test]
fn every_stop_rule_restores_and_saves_nothing() {
    type Stop = (&'static str, &'static str, fn(&mut Rig));
    let cases: [Stop; 13] = [
        ("another fan slows", "A fan slowed down", |r| r.chip.set_fan(5, 300.0, 2000.0)),
        ("a mode bit", "A fan setting changed", |r| {
            let mut other = Nct6687::detect(r.chip.clone(), MSI_ALT1_MAP).unwrap();
            other.set_manual(4, true).unwrap();
            other.set_manual(4, true).unwrap();
        }),
        // The return needs a read too, so it is the retry that brings this fan back.
        ("a port error", "did not return", |r| r.chip.set_fail_reads(true)),
        ("duty not reported", "did not report", |r| r.chip.set_stuck_duty(0, true)),
        ("hot CPU", "too hot", |r| r.cpu.set(Some(90.0))),
        ("a slowed fan is heard", "slowed or stopped", |r| {
            r.fans.test_answer(TestAnswer::SomethingSlowed, r.now).unwrap();
        }),
        ("suspend", "went to sleep", |r| r.fans.on_suspend()),
        ("clock jump", "went to sleep", |r| r.wall += Duration::from_secs(3600)),
        ("safe start", "Safe start", |r| r.fans.sync_hold(SafeStartMode::Safe, r.now)),
        ("daemon silent", "stopped answering", |r| {
            r.beating = false;
            r.fans.note_daemon_beat(Some(r.now - Duration::from_secs(9)));
        }),
        ("the person", "You stopped", |r| r.fans.test_cancel(r.now)),
        ("a header hidden", "was changed", |r| r.fans.set_header_override("cpu_fan", false).unwrap()),
        ("another program keeps the chip", "kept using", |r| r.lock.set_other_holds(true)),
    ];
    for (name, reason, change) in cases {
        let mut r = rig();
        r.ready();
        r.spin_up();
        r.step();
        assert_eq!(r.manual(), [0], "{name}");
        change(&mut r);
        // The port error and the busy chip are undone once they have done their work.
        r.steps(4);
        r.chip.set_fail_reads(false);
        r.lock.set_other_holds(false);
        r.steps(40);
        r.assert_stopped(reason);
        // The other program's own fan is its own business.
        let ours: Vec<usize> = r.manual().into_iter().filter(|&ch| name != "a mode bit" || ch != 4).collect();
        assert!(ours.is_empty(), "{name}: {ours:?} still at full speed");
        assert!(record(&r.dir).is_empty(), "{name}: {:?}", record(&r.dir));
        assert!(duty_writes(&r.chip).iter().all(|&(_, raw)| raw == FULL), "{name}");
    }
}

#[test]
fn five_minutes_with_no_request_ends_the_test() {
    let mut r = rig();
    r.ready();
    r.steps(5 * 60);
    r.assert_stopped("5 minutes");
}

#[test]
fn a_service_stop_in_the_middle_hands_the_fan_back_and_saves_nothing() {
    let mut r = rig();
    r.ready();
    r.run_next();
    assert!(r.fans.restore_all("service stop"));
    assert!(r.manual().is_empty() && record(&r.dir).is_empty());
    r.assert_stopped("stopped");
}

#[test]
fn an_empty_header_is_not_unlocked() {
    let mut r = rig();
    r.chip.set_fan(3, 0.0, 0.0);
    r.whole_test(Rig::right_answer);
    assert_eq!(r.phase(), TestPhase::Done, "{:?}", r.status());
    assert!(r.status().results.contains(&("sys_fan2".into(), TestResult::NoRise)));
    assert!(!r.saved().unwrap().headers.contains("sys_fan2"));
    assert!(!r.fans.may_write(3));
}

#[test]
fn a_mismatched_answer_is_not_unlocked() {
    let mut r = rig();
    r.whole_test(|header| match header {
        Some(0) => TestAnswer::CaseFan,
        Some(2) => TestAnswer::CpuCooler,
        Some(3) => TestAnswer::NotSure,
        Some(4) => TestAnswer::Nothing,
        other => Rig::right_answer(other),
    });
    assert_eq!(r.passed(), ["pump_fan", "sys_fan4", "sys_fan5", "sys_fan6"]);
}

#[test]
fn yes_in_the_blind_round_discards_the_session() {
    for heard in [TestAnswer::CpuCooler, TestAnswer::CaseFan, TestAnswer::PumpOrRadiator] {
        let mut r = rig();
        r.whole_test(|header| header.map_or(heard, |h| Rig::right_answer(Some(h))));
        r.assert_stopped(BLIND_MESSAGE);
    }
}

/// The blind round looks like any other, and writes nothing.
#[test]
fn the_blind_round_writes_nothing_and_looks_like_the_others() {
    let mut r = rig();
    r.fans.set_test_seed(0);
    r.ready();
    let before = r.chip.writes_log();
    r.run_next();
    assert_eq!((r.phase(), r.status().step), (TestPhase::Measuring, 1));
    r.until(TestPhase::Spinning);
    r.steps(8);
    assert_eq!(r.phase(), TestPhase::Spinning);
    r.until(TestPhase::Asking);
    assert_eq!(r.chip.writes_log(), before);
}

#[test]
fn a_return_that_keeps_spinning_stops_the_session() {
    let mut r = rig();
    r.ready();
    r.spin_up();
    r.steps(4);
    r.chip.set_keeps_speed(0, true);
    r.steps(60);
    r.assert_stopped(NO_RETURN_MESSAGE);
}

/// A return the chip does not take is retried for as long as it takes, and the header is not
/// taken for the profile meanwhile.
#[test]
fn a_return_that_fails_is_retried_until_it_works() {
    let mut r = rig();
    r.ready();
    r.spin_up();
    r.chip.set_drop_mode_writes(true);
    r.steps(120);
    r.assert_stopped(NO_RETURN_MESSAGE);
    assert_eq!((r.manual(), record(&r.dir)), (vec![0], vec!["cpu_fan".to_string()]));
    r.chip.set_drop_mode_writes(false);
    r.steps(40);
    assert!(r.manual().is_empty() && record(&r.dir).is_empty());
}

#[test]
fn a_crash_after_the_write_is_restored_at_next_start() {
    let mut r = rig();
    r.ready();
    r.spin_up();
    assert_eq!(r.manual(), [0]);
    let Rig { dir, chip, cpu, lock, fans, now, .. } = r;
    drop(fans);
    controller(&dir, &chip, &cpu, &lock, LISTED).startup(now);
    assert!(!chip.manual(0), "handed back at the next start");
    assert!(record(&dir).is_empty());
}

// ---- another program at the chip (#924) ----

#[test]
fn a_busy_chip_before_a_write_writes_nothing_and_the_round_can_be_tried_again() {
    let mut r = rig();
    r.ready();
    r.lock.set_other_holds(true);
    let before = r.chip.port_writes();
    let error = r.fans.test_run_next(r.now).unwrap_err().to_string();
    assert_eq!(error, BUSY_MESSAGE);
    assert_eq!(r.chip.port_writes(), before, "not one port");
    assert!(record(&r.dir).is_empty());
    // Between rounds nothing is at risk, however long it lasts.
    r.steps(20);
    assert_eq!(r.phase(), TestPhase::Ready);
    r.lock.set_other_holds(false);
    r.spin_up();
    assert_eq!(r.manual(), [0]);
}

#[test]
fn a_short_turn_by_another_program_during_a_round_is_waited_out() {
    let mut r = rig();
    r.ready();
    r.spin_up();
    r.lock.set_other_holds(true);
    r.steps(2);
    r.lock.set_other_holds(false);
    r.until(TestPhase::Asking);
    assert!(r.manual().is_empty());
}

#[test]
fn the_return_is_written_while_another_program_keeps_the_chip() {
    let mut r = rig();
    r.ready();
    r.spin_up();
    r.steps(7);
    r.lock.set_other_holds(true);
    r.steps(2);
    assert!(r.manual().is_empty(), "back on time, turn or no turn");
    r.steps(5);
    r.assert_stopped("kept using");
    assert!(record(&r.dir).is_empty());
}

// ---- what else can happen ----

#[test]
fn a_second_start_is_refused_while_one_runs() {
    let mut r = rig();
    r.ready();
    r.run_next();
    let before = r.chip.writes_log();
    assert!(r.fans.test_start(r.now).is_err());
    assert!(r.fans.test_run_next(r.now).is_err(), "one fan at a time");
    assert_eq!(r.chip.writes_log(), before);
    r.fans.test_cancel(r.now);
    r.steps(3);
    r.ready();
}

#[test]
fn another_program_taking_a_fan_between_rounds_stops_before_the_next_write() {
    let mut r = rig();
    r.ready();
    let mut other = Nct6687::detect(r.chip.clone(), MSI_ALT1_MAP).unwrap();
    other.set_manual(0, true).unwrap();
    let before = duty_writes(&r.chip);
    assert_eq!(r.fans.test_run_next(r.now).unwrap_err().to_string(), OTHER_CONTROL_MESSAGE);
    assert_eq!(duty_writes(&r.chip), before);
    r.assert_stopped(OTHER_CONTROL_MESSAGE);
}

#[test]
fn a_header_near_full_speed_or_with_a_duty_that_does_not_read_is_left_out() {
    let mut r = rig();
    r.chip.set_bios_duty(2, 232);
    r.chip.set_stuck_zero_duty(3, true);
    r.whole_test(Rig::right_answer);
    let results = r.status().results;
    assert!(results.contains(&("sys_fan1".into(), TestResult::NearFullSpeed)), "{results:?}");
    assert!(results.contains(&("sys_fan2".into(), TestResult::DutyUnreadable)), "{results:?}");
    assert!(duty_writes(&r.chip).iter().all(|&(reg, _)| reg != 0x265 && reg != 0x264));
}

/// A profile changed during the test is saved and applied after it; the test writes nothing but
/// full speed meanwhile. Fans that had passed before go back first and are driven again after.
#[test]
fn a_profile_change_during_the_test_waits_for_its_end() {
    let mut r = rig();
    r.whole_test(Rig::right_answer);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, r.now).unwrap();
    assert_eq!(r.manual(), [2]);
    r.steps(2);

    r.fans.test_start(r.now).unwrap();
    assert!(r.manual().is_empty(), "our own fans go back before the fans are read");
    let from = duty_writes(&r.chip).len();
    r.steps(15);
    assert_eq!(r.phase(), TestPhase::Ready, "{:?}", r.status());
    r.run_next();
    r.fans.set_header_mode("sys_fan2", FanMode::Fixed { percent: 30 }, r.now).unwrap();
    r.fans.set_profile("Default", r.now).unwrap();
    r.steps(3);
    assert!(duty_writes(&r.chip)[from..].iter().all(|&(_, raw)| raw == FULL));
    r.fans.test_cancel(r.now);
    r.steps(2);
    assert_eq!(r.manual(), [2, 3], "the profile is back");
    assert_eq!((r.chip.duty_raw(2), r.chip.duty_raw(3)), (128, 77));
}

/// A second run replaces the answer for what it tried and keeps the rest.
#[test]
fn a_later_run_updates_what_it_tried() {
    let mut r = rig();
    r.whole_test(Rig::right_answer);
    r.steps(30);
    r.chip.set_bios_duty(2, 232);
    r.whole_test(|header| match header {
        Some(0) => TestAnswer::Nothing,
        other => Rig::right_answer(other),
    });
    assert_eq!(r.phase(), TestPhase::Done, "{:?}", r.status());
    let headers = r.saved().unwrap().headers;
    assert!(!headers.contains("cpu_fan"), "failed this time");
    assert!(headers.contains("sys_fan1"), "not tried this time: the earlier pass stands");
}

#[test]
fn a_result_that_cannot_be_saved_unlocks_nothing() {
    let mut r = rig();
    r.ready();
    std::fs::create_dir(r.dir.path().join("chip.toml.tmp")).unwrap();
    while r.phase() == TestPhase::Ready {
        r.round(Rig::right_answer);
        asked_bound(&r);
    }
    if r.phase() == TestPhase::Restoring {
        r.until(TestPhase::Stopped);
    }
    r.assert_stopped("could not be saved");
    assert!(!r.fans.may_write(2));
}

// ---- the owner's board ----

#[cfg(debug_assertions)]
#[test]
fn a_debug_build_can_run_the_test_on_the_owner_board_when_asked() {
    let mut r = rig_on(OWNER);
    assert!(r.fans.test_start(r.now).is_err(), "not without asking");
    r.fans.allow_fan_test_on_owner_board();
    r.ready();
    assert_eq!(r.status().steps, 7, "six headers and the blind round");
}

#[cfg(not(debug_assertions))]
#[test]
fn a_release_build_never_runs_the_test_on_the_owner_board() {
    let mut r = rig_on(OWNER);
    assert!(r.fans.test_start(r.now).is_err());
}

/// The way in is compiled out of a release build: every line that names it is behind
/// `cfg(debug_assertions)`.
#[test]
fn the_owner_board_switch_is_behind_debug_assertions() {
    let sources = [include_str!("fan_test.rs"), include_str!("fans.rs"), include_str!("app.rs")];
    let mut found = 0;
    for source in sources {
        let lines: Vec<&str> = source.lines().map(str::trim).filter(|l| !l.starts_with("//")).collect();
        for (at, line) in lines.iter().enumerate() {
            let names = ["test_on_owner_board", "allow_fan_test_on_owner_board", "FAN_TEST_ON_OWNER_BOARD"];
            if names.iter().any(|name| line.contains(name)) {
                found += 1;
                let above = &lines[at.saturating_sub(3)..at];
                assert!(above.iter().any(|l| l.contains("#[cfg(debug_assertions)]")), "unguarded: {line}");
            }
        }
    }
    assert!(found >= 4, "the scan found the switch: {found}");
}

// ---- the two safety rules, over random runs ----

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        // xorshift64.
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// Random answers, faults, busy times, suspends, stops and crashes. While a test runs, only full
/// speed is ever written and at most one header is manual, with its record on disk; and whatever
/// happened, once the faults are gone every header is back with the BIOS.
#[test]
fn only_full_speed_is_ever_written_and_every_run_ends_restored() {
    let seed: u64 = std::env::var("FAN_TEST_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(0x5EED_1146);
    println!("fan test property seed {seed} (set FAN_TEST_SEED to repeat another)");
    let mut rng = Rng(seed.max(1));
    let (mut runs_done, mut writes) = (0, 0);
    for run in 0..330 {
        let mut r = rig();
        r.fans.set_test_seed(rng.below(1000));
        let _ = r.fans.test_start(r.now);
        // What a person would hear: the header this round set to full speed.
        let mut heard = None;
        let fault_free = run >= 300;
        let events = if fault_free { 1000 } else { rng.below(1200) };
        for event in 0..events {
            let active = r.fans.test_active();
            let before = duty_writes(&r.chip).len();
            let quiet = fault_free || rng.below(if run % 2 == 0 { 40 } else { 4 }) != 0;
            match if quiet { 0 } else { 1 + rng.below(15) } {
                0 => {
                    if r.fans.test_active() {
                        match r.fans.test_status().map(|s| s.phase) {
                            Some(TestPhase::Ready) => {
                                heard = None;
                                let _ = r.fans.test_run_next(r.now);
                            }
                            Some(TestPhase::Asking) => {
                                let answer = if !fault_free && rng.below(12) == 0 {
                                    TestAnswer::CaseFan
                                } else {
                                    Rig::right_answer(heard)
                                };
                                let _ = r.fans.test_answer(answer, r.now);
                            }
                            _ => {}
                        }
                    }
                    r.step();
                    heard = r.manual().first().copied().or(heard);
                }
                1 => {
                    let answers = [TestAnswer::CpuCooler, TestAnswer::CaseFan, TestAnswer::PumpOrRadiator,
                        TestAnswer::Nothing, TestAnswer::NotSure, TestAnswer::SomethingSlowed];
                    let _ = r.fans.test_answer(answers[rng.below(6) as usize], r.now);
                }
                2 => r.lock.set_other_holds(rng.below(2) == 0),
                3 => r.chip.set_drop_mode_writes(rng.below(3) == 0),
                // A chip that acknowledges nothing is waited for a second at a time: one event, rarely.
                4 if run % 25 == 1 => {
                    r.chip.set_drop_commands(true);
                    if r.fans.test_run_next(r.now).is_err() {
                        r.step();
                    }
                    r.chip.set_drop_commands(false);
                }
                4 => r.step(),
                5 => r.chip.set_drop_duty_writes(rng.below(3) == 0),
                6 => r.chip.set_fail_reads(rng.below(3) == 0),
                7 => r.fans.on_suspend(),
                8 => r.fans.on_resume(r.now, "test"),
                9 => r.fans.sync_hold(if rng.below(2) == 0 { SafeStartMode::Safe } else { SafeStartMode::Normal }, r.now),
                10 => r.beating = rng.below(3) != 0,
                11 => r.wall += Duration::from_secs(rng.below(100)),
                12 => r.cpu.set([Some(40.0), Some(85.0), Some(95.0), None][rng.below(4) as usize]),
                13 => {
                    let _ = r.fans.test_start(r.now);
                }
                14 => {
                    // A crash: the service is gone and starts again with the same files.
                    r.lock.set_other_holds(false);
                    r.fans = controller(&r.dir, &r.chip, &r.cpu, &r.lock, LISTED);
                    r.fans.startup(r.now);
                    r.fans.note_daemon_beat(Some(r.now));
                    r.fans.set_test_seed(u64::from(event as u32));
                }
                _ => {
                    let _ = r.fans.restore_all("test");
                }
            }
            let context = format!("seed {seed} run {run} event {event}");
            let new = duty_writes(&r.chip);
            assert!(new.iter().all(|&(_, raw)| raw == FULL), "{context}: below full speed: {:?}", &new[before..]);
            writes += new.len() - before;
            let manual = r.manual();
            assert!(manual.len() <= 1, "{context}: two fans at once: {manual:?}");
            let taken = record(&r.dir);
            for ch in &manual {
                assert!(taken.contains(&HEADERS[*ch].to_string()), "{context}: {ch} manual with no record");
            }
            if active && !r.fans.test_active() && r.fans.test_status().is_some_and(|s| s.phase == TestPhase::Done) {
                runs_done += 1;
            }
        }
        // The faults pass, and the service goes on.
        r.lock.set_other_holds(false);
        r.chip.set_drop_mode_writes(false);
        r.chip.set_drop_duty_writes(false);
        r.chip.set_fail_reads(false);
        r.cpu.set(Some(40.0));
        r.fans.on_resume(r.now, "test");
        r.fans.sync_hold(SafeStartMode::Normal, r.now);
        r.beating = true;
        r.fans.test_cancel(r.now);
        r.steps(70);
        assert!(r.manual().is_empty(), "seed {seed} run {run}: left manual {:?}: {:?}", r.manual(), r.fans.test_status());
        assert!(record(&r.dir).is_empty(), "seed {seed} run {run}: {:?}", record(&r.dir));
    }
    println!("{writes} duty writes, {runs_done} tests finished");
    assert!(writes > 300 && runs_done >= 20, "the runs reached the writes and the end: {writes}, {runs_done}");
}

// ---- the safety review's cases (#1146) ----

impl Rig {
    /// Sees the round in hand to its end, answering as soon as the question is taken.
    fn finish_round(&mut self, answer: TestAnswer) {
        let step = self.status().step;
        for _ in 0..150 {
            let _ = self.fans.test_answer(answer, self.now);
            if matches!(self.phase(), TestPhase::Stopped | TestPhase::Done)
                || (self.phase() == TestPhase::Ready && self.status().step != step)
            {
                return;
            }
            self.step();
        }
        panic!("the round never ended: {:?}", self.status());
    }

    fn result(&self, header: &str) -> Option<TestResult> {
        self.status().results.into_iter().find(|(id, _)| id == header).map(|(_, r)| r)
    }

    /// Ready, with every fan steady at 1000 rpm and twice that at full speed.
    fn steady() -> Rig {
        let mut r = rig();
        for ch in 0..8 {
            r.chip.set_fan(ch, 1000.0, 2000.0);
        }
        r.ready();
        r
    }

    fn assert_not_passed(&mut self) {
        assert_ne!(self.result("cpu_fan"), Some(TestResult::Passed), "{:?}", self.status());
        assert!(!self.message().contains(NO_RETURN_MESSAGE), "{:?}", self.status());
    }
}

#[test]
fn review1_a_bios_drift_since_the_test_began_is_not_a_rise() {
    for drifted in [1220.0, 1300.0] {
        let mut r = Rig::steady();
        r.steps(120);
        // The write reaches no fan; the BIOS curve has moved on its own.
        r.chip.set_fan(0, drifted, drifted);
        r.run_next();
        r.finish_round(TestAnswer::CpuCooler);
        r.assert_not_passed();
        assert_ne!(r.phase(), TestPhase::Stopped, "{drifted}: {:?}", r.status());
    }
}

#[test]
fn review2_a_second_fan_that_speeds_up_with_the_first_is_no_pass() {
    let mut r = Rig::steady();
    r.chip.set_follows(2, 0);
    r.run_next();
    r.finish_round(TestAnswer::CpuCooler);
    r.assert_not_passed();
    assert!(r.message().contains("cpu_fan") && r.message().contains("sys_fan1"), "{:?}", r.status());
}

#[test]
fn review2_a_bios_that_ramps_everything_is_could_not_tell_and_no_alarm() {
    let mut r = Rig::steady();
    r.run_next();
    r.steps(4);
    for ch in 0..8 {
        r.chip.set_fan(ch, 2000.0, 2000.0);
    }
    r.finish_round(TestAnswer::CpuCooler);
    r.assert_not_passed();
    assert_ne!(r.phase(), TestPhase::Stopped, "{:?}", r.status());
}

#[test]
fn review3_an_early_answer_does_not_skip_the_duty_check() {
    let mut r = Rig::steady();
    r.chip.set_stuck_duty(0, true);
    r.run_next();
    r.chip.set_fan(0, 1300.0, 1300.0);
    r.steps(1);
    r.finish_round(TestAnswer::CpuCooler);
    r.assert_not_passed();
}

#[test]
fn review4_one_high_reading_is_not_a_rise() {
    let mut r = Rig::steady();
    r.chip.set_fan(0, 1000.0, 1000.0);
    r.run_next();
    r.steps(4);
    r.chip.set_fan(0, 1300.0, 1300.0);
    r.step();
    r.chip.set_fan(0, 1000.0, 1000.0);
    r.finish_round(TestAnswer::CpuCooler);
    r.assert_not_passed();
}

#[test]
fn review6_a_fan_that_stops_while_the_question_is_open_fails_the_round() {
    // The fan under test, and a slow neighbor.
    for (stops, slow) in [(0, 1000.0), (3, 150.0)] {
        let mut r = rig();
        r.chip.set_fan(stops, slow, 2000.0);
        r.ready();
        r.run_next();
        r.until(TestPhase::Asking);
        r.chip.set_fan(stops, 0.0, 0.0);
        r.steps(100);
        let _ = r.fans.test_answer(TestAnswer::CpuCooler, r.now);
        r.assert_stopped("slowed");
        assert!(r.manual().is_empty() && record(&r.dir).is_empty());
    }
}

/// The second pulse has to show it too.
#[test]
fn a_rise_seen_in_one_pulse_only_is_could_not_tell() {
    let mut r = Rig::steady();
    r.spin_up();
    r.until(TestPhase::Restoring);
    // The write reaches no fan from here on.
    r.chip.set_fan(0, 1000.0, 1000.0);
    r.finish_round(TestAnswer::CpuCooler);
    assert_eq!(r.result("cpu_fan"), Some(TestResult::CouldNotTell), "{:?}", r.status());
}

/// Each pulse is at most ten seconds at full speed, and the fan is back in between.
#[test]
fn a_round_is_two_short_pulses_with_the_fan_back_in_between() {
    let mut r = rig();
    r.ready();
    r.run_next();
    let (mut pulses, mut at_full, mut longest, mut seconds) = (0, 0, 0, 0);
    while r.phase() != TestPhase::Asking {
        assert!(seconds < 200, "never asked: {:?}", r.status());
        r.step();
        seconds += 1;
        if r.manual().is_empty() {
            at_full = 0;
        } else {
            pulses += u32::from(at_full == 0);
            at_full += 1;
            longest = longest.max(at_full);
        }
    }
    println!("a healthy round asks after {seconds} s");
    assert_eq!(pulses, 2);
    assert!(longest <= 10 && seconds <= 83, "{longest} {seconds}");
    assert_eq!(r.fans.test_answer(TestAnswer::CpuCooler, r.now).map_err(|e| e.to_string()), Ok(()));
    assert_eq!(r.result("cpu_fan"), Some(TestResult::Passed));
}

/// The chip every real PC gets wraps the motherboard chip; its mode registers and its engine
/// must reach the test.
#[test]
fn the_mode_and_engine_checks_work_through_the_composite_chip() {
    fn composite() -> Rig {
        let mut r = rig();
        let nct: Box<dyn FanChip> = Box::new(
            Nct6687::detect_at_with(r.chip.clone(), MSI_ALT1_MAP, SIO_PORT, Box::new(r.lock.clone())).unwrap(),
        );
        let temps = BTreeMap::from([(TempSource::Cpu, Box::new(r.cpu.clone()) as Box<dyn TempReader>)]);
        let chip: Box<dyn FanChip> = Box::new(CompositeChip::new(Some(nct), None));
        r.fans = FanController::new(r.dir.path().to_path_buf(), Some(chip), None, temps, FansFile::default());
        r.fans.set_board_product(Some(LISTED.into()));
        r.fans.set_bios_version(Some(FAKE_BIOS.into()));
        r.fans.set_state_trusted(true);
        r.fans.startup(r.now);
        r.fans.note_daemon_beat(Some(r.now));
        r
    }
    let mut r = composite();
    r.chip.set_engine_open(true);
    assert!(r.fans.test_start(r.now).is_err(), "the engine is busy");

    let mut r = composite();
    r.ready();
    r.spin_up();
    // Somebody else's header goes manual and its fan does not change speed.
    let mut other = Nct6687::detect(r.chip.clone(), MSI_ALT1_MAP).unwrap();
    other.set_manual(4, true).unwrap();
    r.step();
    r.assert_stopped("A fan setting changed");
}

#[test]
fn review7_a_result_from_another_bios_asks_for_a_new_test() {
    let mut r = rig();
    r.whole_test(Rig::right_answer);
    assert_eq!(r.saved().unwrap().bios_version, FAKE_BIOS);
    for bios in [Some("1.B00"), None] {
        r.fans = controller(&r.dir, &r.chip, &r.cpu, &r.lock, LISTED);
        r.fans.set_bios_version(bios.map(str::to_string));
        r.fans.startup(r.now);
        assert!(!(0..8).any(|ch| r.fans.may_write(ch)), "{bios:?}");
    }
    r.fans.note_daemon_beat(Some(r.now));
    assert!(r.fans.test_start(r.now).is_err(), "no result could be kept for an unread BIOS");
    r.fans.set_bios_version(Some(FAKE_BIOS.into()));
    assert!(r.fans.may_write(0), "the same BIOS again");
}

/// What any reading before a pulse showed is no rise in it: several readings, the highest counts.
#[test]
fn a_speed_seen_before_a_pulse_is_no_rise() {
    let mut r = Rig::steady();
    let set = |r: &mut Rig, rpm: f32| r.chip.set_fan(0, rpm, rpm);
    r.run_next();
    // The last reading before each pulse is high, and the fan runs that high through the pulse.
    // `run_next` takes the first reading of the first pulse itself.
    for before_last in [1, 2] {
        set(&mut r, 1000.0);
        r.steps(before_last);
        set(&mut r, 1220.0);
        r.step();
        r.until(TestPhase::Restoring);
        set(&mut r, 1000.0);
        for _ in 0..20 {
            if r.phase() != TestPhase::Restoring {
                break;
            }
            r.step();
        }
    }
    r.finish_round(TestAnswer::CpuCooler);
    assert_eq!(r.result("cpu_fan"), Some(TestResult::NoRise), "{:?}", r.status());
}

/// Finding 4 in both pulses: one high reading each, and nothing else.
#[test]
fn review4_one_high_reading_in_each_pulse_is_not_a_rise() {
    let mut r = Rig::steady();
    r.chip.set_fan(0, 1000.0, 1000.0);
    r.run_next();
    for _ in 0..2 {
        r.until(TestPhase::Spinning);
        r.steps(3);
        r.chip.set_fan(0, 1300.0, 1300.0);
        r.step();
        r.chip.set_fan(0, 1000.0, 1000.0);
        r.until(TestPhase::Restoring);
    }
    r.finish_round(TestAnswer::CpuCooler);
    assert_eq!(r.result("cpu_fan"), Some(TestResult::NoRise), "{:?}", r.status());
}

/// The last look before a write is its own: the engine can be taken after the round began.
#[test]
fn an_engine_taken_while_a_round_is_measured_stops_it_with_no_write() {
    let mut r = rig();
    r.ready();
    r.run_next();
    r.chip.set_engine_open(true);
    r.steps(4);
    assert!(duty_writes(&r.chip).is_empty());
    r.assert_stopped(OTHER_CONTROL_MESSAGE);
}

/// No second pulse while anything the first one moved is still up.
#[test]
fn the_second_pulse_waits_for_every_fan_the_first_one_raised() {
    for stays_up in [0, 2] {
        let mut r = Rig::steady();
        r.chip.set_follows(2, 0);
        r.spin_up();
        r.until(TestPhase::Restoring);
        // Only a little high for the header itself: within "near", and still a rise.
        let rpm = if stays_up == 0 { 1220.0 } else { 2000.0 };
        r.chip.set_fan(stays_up, rpm, rpm);
        r.finish_round(TestAnswer::CpuCooler);
        assert_eq!(duty_writes(&r.chip).len(), 1, "{stays_up}");
        assert_eq!(r.result("cpu_fan"), Some(TestResult::CouldNotTell), "{stays_up}: {:?}", r.status());
    }
}

// ---- second safety review fixes (#1146) ----

#[test]
fn finding1_a_fan_that_stops_after_handback_stops_even_with_an_early_answer() {
    let mut r = Rig::steady();
    r.spin_up();
    r.steps(2);
    r.fans.test_answer(TestAnswer::CpuCooler, r.now).unwrap();
    r.until(TestPhase::Restoring);
    // The BIOS does not resume cpu_fan after handback: it drops to 0 rpm.
    r.chip.set_fan(0, 0.0, 0.0);
    r.steps(40);
    r.assert_stopped("slowed");
}

#[test]
fn finding1_a_fan_that_stops_between_rounds_stops_the_test() {
    let mut r = Rig::steady();
    r.run_next();
    r.finish_round(TestAnswer::CpuCooler);
    assert_eq!(r.phase(), TestPhase::Ready);
    // Handed-back cpu_fan stops while waiting for the next round.
    r.chip.set_fan(0, 0.0, 0.0);
    r.step();
    r.assert_stopped("slowed");
}

#[test]
fn finding2_a_released_fan_that_stops_on_the_bios_stops_the_repeat_test() {
    let mut r = rig();
    r.whole_test(Rig::right_answer);
    let before_saved = r.saved();
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 60 }, r.now).unwrap();
    // Wait until sys_fan1 is spinning under Fixed 60%, then start the repeat test.
    r.steps(3);
    assert_eq!(r.manual(), [2]);
    assert!(r.chip.rpm(2) > 500, "sys_fan1 was spinning before release: {}", r.chip.rpm(2));
    r.fans.test_start(r.now).unwrap();
    // BIOS leaves sys_fan1 stopped once released.
    r.chip.set_fan(2, 0.0, 0.0);
    r.steps(15);
    assert_eq!(r.phase(), TestPhase::Stopped, "{:?}", r.status());
    assert!(r.message().contains("slowed"), "{}", r.message());
    assert!(r.status().results.is_empty(), "nothing of a stopped test counts");
    assert_eq!(r.manual(), [2], "the profile took the fan back, so it turns");
    // Its pass is gone from the file, and only its own: from the next start the BIOS has it.
    let mut expected = before_saved.unwrap();
    assert!(expected.headers.remove("sys_fan1"));
    assert_eq!(r.saved(), Some(expected));
    let next = controller(&r.dir, &r.chip, &r.cpu, &r.lock, LISTED);
    assert!(!next.may_write(2) && next.may_write(1));
}

#[test]
fn finding2_a_released_curve_sensor_reaching_its_hot_limit_stops_the_test() {
    let mut r = rig();
    r.whole_test(Rig::right_answer);
    let before_saved = r.saved();
    let curve = FanMode::Curve {
        source: TempSource::Board("board_temp1".into()),
        points: vec![
            canvas_proto::fans::CurvePoint { temp_c: 30.0, percent: 40 },
            canvas_proto::fans::CurvePoint { temp_c: 80.0, percent: 100 },
        ],
    };
    r.chip.set_board_temp(1, 40.0);
    r.fans.set_header_mode("sys_fan1", curve, r.now).unwrap();
    r.steps(3);
    assert_eq!(r.manual(), [2]);
    r.fans.test_start(r.now).unwrap();
    r.steps(15);
    assert_eq!(r.phase(), TestPhase::Ready);
    // The board sensor hits the default hot limit (75 °C for board sensors).
    r.chip.set_board_temp(1, 80.0);
    r.step();
    assert_eq!(r.phase(), TestPhase::Stopped, "{:?}", r.status());
    assert!(r.message().contains("hot limit"), "{}", r.message());
    assert!(r.status().results.is_empty(), "nothing of a stopped test counts");
    assert_eq!(r.saved(), before_saved, "earlier result unchanged");
    assert_eq!(r.manual(), [2], "the profile took the fan back");
}

#[test]
fn finding3_a_cpu_temperature_lost_mid_test_stops_the_test() {
    let mut r = Rig::steady();
    r.run_next();
    r.until(TestPhase::Spinning);
    r.cpu.set(None);
    r.step();
    r.assert_stopped("CPU temperature");
    assert!(r.manual().is_empty() && record(&r.dir).is_empty());
}

#[test]
fn finding4_mismatched_pulse_peaks_are_not_passed() {
    let mut r = Rig::steady();
    r.chip.set_fan(0, 1000.0, 1000.0);
    r.run_next();
    // Pulse 1: stays up at 1300 rpm for the last 3+ readings.
    r.until(TestPhase::Spinning);
    r.steps(5);
    r.chip.set_fan(0, 1300.0, 1300.0);
    r.until(TestPhase::Restoring);
    r.chip.set_fan(0, 1000.0, 1000.0);
    // Pulse 2: stays up at 1900 rpm for the last 3+ readings (peaks differ > 10%).
    r.until(TestPhase::Spinning);
    r.steps(5);
    r.chip.set_fan(0, 1900.0, 1900.0);
    r.until(TestPhase::Restoring);
    r.chip.set_fan(0, 1000.0, 1000.0);
    r.finish_round(TestAnswer::CpuCooler);
    assert_ne!(r.result("cpu_fan"), Some(TestResult::Passed), "{:?}", r.status());
}

#[test]
fn finding4_a_pulse_whose_last_three_readings_are_not_up_is_not_passed() {
    let mut r = Rig::steady();
    r.chip.set_fan(0, 1000.0, 1000.0);
    r.run_next();
    for _ in 0..2 {
        r.until(TestPhase::Spinning);
        // Up for 2 readings, then back down for the end of the pulse.
        r.steps(2);
        r.chip.set_fan(0, 1500.0, 1500.0);
        r.steps(2);
        r.chip.set_fan(0, 1000.0, 1000.0);
        r.until(TestPhase::Restoring);
    }
    r.finish_round(TestAnswer::CpuCooler);
    assert_ne!(r.result("cpu_fan"), Some(TestResult::Passed), "{:?}", r.status());
}

#[test]
fn finding6_a_service_stop_while_spinning_hands_the_fan_back_and_saves_nothing() {
    let mut r = rig();
    r.ready();
    let header = r.round_header().unwrap();
    assert_eq!(r.phase(), TestPhase::Spinning);
    assert_eq!(r.manual(), [header]);
    assert_eq!(record(&r.dir), [HEADERS[header]]);
    assert!(r.fans.restore_all("service stop"));
    assert!(r.manual().is_empty() && record(&r.dir).is_empty());
    r.assert_stopped("stopped");
}

#[test]
fn finding7_a_result_from_another_map_version_asks_for_a_new_test() {
    let mut r = rig();
    r.whole_test(Rig::right_answer);
    let path = paths::chip_path(r.dir.path());
    let mut state = store::load_chip_state(&path).unwrap();
    let saved = state.tested.as_mut().unwrap();
    assert_eq!(saved.map_version, MSI_ALT1_MAP.version);

    // An ordinary app update must keep saved results.
    saved.app_version = "99.0.0".into();
    store::save_chip_state(&path, &state).unwrap();
    r.fans = controller(&r.dir, &r.chip, &r.cpu, &r.lock, LISTED);
    assert!(r.fans.may_write(0), "app version alone does not invalidate results");

    // Another register-table version (or a missing one, 0) requires testing again.
    for version in [0, MSI_ALT1_MAP.version + 1] {
        state.tested.as_mut().unwrap().map_version = version;
        store::save_chip_state(&path, &state).unwrap();
        r.fans = controller(&r.dir, &r.chip, &r.cpu, &r.lock, LISTED);
        assert!(!(0..8).any(|ch| r.fans.may_write(ch)), "map_version {version} must re-test");
    }
}

// ---- third safety review fixes (#1146, #1173) ----

#[test]
fn review3_finding1_stop_kind_distinguishes_before_after_and_fan_fault() {
    use canvas_proto::fans::FanTestStop;

    // Stop before any write.
    let mut r = rig();
    r.ready();
    let mut other = Nct6687::detect(r.chip.clone(), MSI_ALT1_MAP).unwrap();
    other.set_manual(0, true).unwrap();
    let _ = r.fans.test_run_next(r.now);
    assert_eq!(r.status().stop, Some(FanTestStop::BeforeWrite));

    // Ordinary stop after a write (CPU too hot while spinning).
    let mut r = rig();
    r.ready();
    r.spin_up();
    r.cpu.set(Some(95.0));
    r.step();
    assert_eq!(r.phase(), TestPhase::Stopped);
    assert_eq!(r.status().stop, Some(FanTestStop::AfterWrite));

    // Cancel after a write.
    let mut r = rig();
    r.ready();
    r.spin_up();
    r.fans.test_cancel(r.now);
    assert_eq!(r.phase(), TestPhase::Stopped);
    assert_eq!(r.status().stop, Some(FanTestStop::AfterWrite));

    // Slowed fan stop.
    let mut r = Rig::steady();
    r.spin_up();
    r.until(TestPhase::Restoring);
    r.chip.set_fan(0, 0.0, 0.0);
    r.steps(40);
    assert_eq!(r.phase(), TestPhase::Stopped);
    assert_eq!(r.status().stop, Some(FanTestStop::FanFault));

    // Did not return (held high).
    let mut r = rig();
    r.ready();
    r.spin_up();
    r.steps(4);
    r.chip.set_keeps_speed(0, true);
    r.steps(60);
    assert_eq!(r.phase(), TestPhase::Stopped);
    assert_eq!(r.status().stop, Some(FanTestStop::FanFault));

    // Person reported a fan slowed or stopped.
    let mut r = Rig::steady();
    r.spin_up();
    r.until(TestPhase::Asking);
    r.fans.test_answer(TestAnswer::SomethingSlowed, r.now).unwrap();
    assert_eq!(r.phase(), TestPhase::Stopped);
    assert_eq!(r.status().stop, Some(FanTestStop::FanFault));
}

#[test]
fn review3_finding2_last_handback_failing_and_coasting_stops_during_final_watch() {
    use canvas_proto::fans::FanTestStop;

    let mut r = rig();
    r.ready();
    // Complete rounds 1..8 normally. With seed u64::MAX, round 9 (index 8) is sys_fan6 (ch 7).
    for _ in 0..8 {
        r.round(Rig::right_answer);
    }
    assert_eq!((r.phase(), r.status().step), (TestPhase::Ready, 9));
    // Start round 9 (sys_fan6), let pulse 1 finish normally, then pulse 2 spin up.
    r.spin_up();
    let ch = r.manual()[0];
    assert_eq!(HEADERS[ch], "sys_fan6");
    let baseline_rpm = r.chip.rpm(ch) as f32;
    r.until(TestPhase::Restoring);
    r.until(TestPhase::Measuring);
    r.until(TestPhase::Spinning);
    // Give an early answer while spinning, like a quick user.
    r.steps(2);
    r.fans.test_answer(TestAnswer::CaseFan, r.now).unwrap();
    r.until(TestPhase::Restoring);
    // Second handback fails on the BIOS side: sys_fan6 coasts through its old speed (1.1x -> 0.95x
    // for 2+ readings after MIN_RESTORE_TIME), then continues down to 0 rpm.
    r.chip.set_fan(ch, baseline_rpm * 1.1, 2000.0);
    r.steps(2);
    r.chip.set_fan(ch, baseline_rpm * 0.95, 2000.0);
    r.steps(2);
    r.chip.set_fan(ch, 0.0, 2000.0);
    r.steps(35);
    assert_eq!(r.phase(), TestPhase::Stopped, "{:?}", r.status());
    assert_eq!(r.status().stop, Some(FanTestStop::FanFault));
    assert!(r.saved().is_none(), "nothing saved when the last fan stops during the final watch");
    assert!(r.status().results.is_empty(), "nothing of a stopped test counts");
}

#[test]
fn review3_finding2_chip_kept_busy_through_final_watch_stops_test() {
    use canvas_proto::fans::FanTestStop;

    let mut r = rig();
    r.ready();
    for _ in 0..9 {
        r.round(Rig::right_answer);
    }
    assert_eq!(r.phase(), TestPhase::Restoring, "{:?}", r.status());
    assert!(r.saved().is_none(), "not saved before the final watch completes");
    r.lock.set_other_holds(true);
    r.steps(35);
    assert_eq!(r.phase(), TestPhase::Stopped, "{:?}", r.status());
    assert_eq!(r.status().stop, Some(FanTestStop::FanFault));
    assert!(r.saved().is_none(), "a busy chip must never pass the final watch");
}

#[test]
fn review3_finding2_cancel_works_during_final_watch() {
    use canvas_proto::fans::FanTestStop;

    let mut r = rig();
    r.ready();
    for _ in 0..9 {
        r.round(Rig::right_answer);
    }
    assert_eq!(r.phase(), TestPhase::Restoring, "{:?}", r.status());
    assert_eq!(r.message(), "Checking that every fan is back");
    assert!(r.saved().is_none());
    r.steps(10);
    r.fans.test_cancel(r.now);
    assert_eq!(r.phase(), TestPhase::Stopped);
    assert_eq!(r.status().stop, Some(FanTestStop::AfterWrite));
    assert!(r.saved().is_none());
}

#[test]
fn review3_finding3_repeat_test_with_fast_profile_reaches_ready() {
    let mut r = rig();
    r.whole_test(Rig::right_answer);
    // Run sys_fan1 well above its BIOS speed (Fixed 100%).
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 100 }, r.now).unwrap();
    r.steps(10);
    assert_eq!(r.manual(), [2]);
    let fast_rpm = r.chip.rpm(2);
    assert!(fast_rpm > 1500, "sys_fan1 spinning fast before release: {fast_rpm}");
    r.fans.test_start(r.now).unwrap();
    r.steps(15);
    assert_eq!(r.phase(), TestPhase::Ready, "{:?}", r.status());
    let bios_rpm = r.chip.rpm(2);
    assert!(bios_rpm >= 100 && bios_rpm < fast_rpm, "dropped to normal BIOS speed: {bios_rpm} < {fast_rpm}");
}

#[test]
fn review3_finding3_released_fan_that_was_already_stopped_does_not_fault() {
    let mut r = rig();
    r.whole_test(Rig::right_answer);
    // Fan was already turning below 100 rpm before release.
    r.chip.set_fan(2, 0.0, 0.0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 100 }, r.now).unwrap();
    r.steps(3);
    assert_eq!(r.manual(), [2]);
    assert!(r.chip.rpm(2) < 100);
    r.fans.test_start(r.now).unwrap();
    r.steps(15);
    assert_eq!(r.phase(), TestPhase::Ready, "{:?}", r.status());
}

#[test]
fn review3_finding5_slowed_header_leaves_saved_result_and_writable_is_false() {
    use canvas_proto::fans::FanTestStop;

    let mut r = rig();
    r.whole_test(Rig::right_answer);
    assert!(r.fans.may_write(0));
    assert!(r.fans.may_write(1));
    assert!(r.saved().unwrap().headers.contains("cpu_fan"));

    // Repeat test: cpu_fan (ch 0) stops after handback.
    r.ready();
    r.spin_up();
    assert_eq!(r.manual(), [0]);
    r.until(TestPhase::Restoring);
    r.chip.set_fan(0, 0.0, 2000.0);
    r.steps(40);
    assert_eq!(r.phase(), TestPhase::Stopped, "{:?}", r.status());
    assert_eq!(r.status().stop, Some(FanTestStop::FanFault));
    assert!(!r.fans.may_write(0), "header_writable must be false for cpu_fan at once");
    assert!(r.fans.may_write(1), "other headers keep their pass");
    let saved = r.saved().unwrap();
    assert!(!saved.headers.contains("cpu_fan"), "cpu_fan removed from chip.toml");
    assert_eq!(saved.headers.len(), 7, "all other 7 headers kept: {:?}", saved.headers);
}

#[test]
fn review3_finding5_held_high_header_leaves_saved_result() {
    use canvas_proto::fans::FanTestStop;

    let mut r = rig();
    r.whole_test(Rig::right_answer);
    assert!(r.fans.may_write(0));

    // Repeat test: cpu_fan (ch 0) stays held high after return.
    r.ready();
    r.spin_up();
    assert_eq!(r.manual(), [0]);
    r.steps(4);
    r.chip.set_keeps_speed(0, true);
    r.steps(60);
    assert_eq!(r.phase(), TestPhase::Stopped, "{:?}", r.status());
    assert_eq!(r.status().stop, Some(FanTestStop::FanFault));
    assert!(!r.fans.may_write(0), "header_writable must be false for cpu_fan at once");
    assert!(r.fans.may_write(1), "other headers keep their pass");
    let saved = r.saved().unwrap();
    assert!(!saved.headers.contains("cpu_fan"), "cpu_fan removed from chip.toml");
    assert_eq!(saved.headers.len(), 7);
}

#[test]
fn review3_finding5_failed_save_still_drops_from_memory_and_says_so() {
    use canvas_proto::fans::FanTestStop;

    let mut r = rig();
    r.whole_test(Rig::right_answer);
    assert!(r.fans.may_write(0));

    // Repeat test starts while chip.toml is writable; block saving right before the stop.
    r.ready();
    r.spin_up();
    assert_eq!(r.manual(), [0]);
    r.until(TestPhase::Restoring);
    std::fs::create_dir(r.dir.path().join("chip.toml.tmp")).unwrap();
    r.chip.set_fan(0, 0.0, 2000.0);
    r.steps(40);
    assert_eq!(r.phase(), TestPhase::Stopped, "{:?}", r.status());
    assert_eq!(r.status().stop, Some(FanTestStop::FanFault));
    assert!(!r.fans.may_write(0), "cpu_fan must still leave memory even when chip.toml fails");
    assert!(r.fans.may_write(1), "other headers keep their pass");
    assert!(r.message().contains("could not be saved"), "{}", r.message());
}

/// Fourth review, finding 1: a fan that stops while nothing is at full speed loses its pass.
#[test]
fn review4_a_fan_that_stops_between_rounds_loses_its_pass() {
    let mut r = rig();
    r.whole_test(Rig::right_answer);
    r.ready();
    r.chip.set_fan(1, 0.0, 2000.0);
    r.steps(20);
    assert_eq!(r.phase(), TestPhase::Stopped, "{:?}", r.status());
    assert!(!r.fans.may_write(1));
    assert!(r.fans.may_write(0), "a fan that kept turning keeps its pass");
}

/// Fourth review, finding 1: the person heard the fan under test stop.
#[test]
fn review4_a_fan_the_person_heard_stop_loses_its_pass() {
    let mut r = rig();
    r.whole_test(Rig::right_answer);
    r.ready();
    r.spin_up();
    assert_eq!(r.manual(), [0]);
    r.fans.test_answer(TestAnswer::SomethingSlowed, r.now).unwrap();
    assert_eq!(r.phase(), TestPhase::Stopped, "{:?}", r.status());
    assert!(!r.fans.may_write(0));
    assert!(r.fans.may_write(1));
}

/// Fourth review, finding 3: the write fails and so does the return. The words must not say that
/// the BIOS has the fan.
#[test]
fn review4_a_failed_write_with_a_failed_return_is_a_fan_fault() {
    use canvas_proto::fans::FanTestStop;

    let mut r = rig();
    r.whole_test(Rig::right_answer);
    // The duty register still holds the 100 % of the last run, so that a dropped write would read
    // back right: put it back to the BIOS's own, and the write itself fails.
    r.chip.simulate_resume();
    r.chip.release_to_service();
    r.ready();
    r.run_next();
    r.chip.set_drop_duty_writes(true);
    r.chip.set_keep_manual(true);
    r.steps(20);
    assert_eq!(r.manual(), [0], "the write took the fan and the return did not give it back");
    assert_eq!(r.phase(), TestPhase::Stopped, "{:?}", r.status());
    assert_eq!(r.status().stop, Some(FanTestStop::FanFault));
    assert_eq!(r.message(), NO_RETURN_MESSAGE);
    assert!(!r.fans.may_write(0));
}

// ---- the fifth safety review's cases (#1145) ----

const LEFT_TO_BIOS: &str = "Restart your PC. From the next start, canvas-rgb leaves that fan to your BIOS.";

impl Rig {
    /// A finished first test, then sys_fan1 (ch 2) driven by canvas-rgb.
    fn driving_sys_fan1() -> Rig {
        let mut r = rig();
        r.whole_test(Rig::right_answer);
        r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 60 }, r.now).unwrap();
        r.steps(3);
        assert_eq!(r.manual(), [2]);
        r
    }

    /// The repeat test stops because sys_fan1, which canvas-rgb was driving, stands on the BIOS.
    fn drop_the_driven_fan(&mut self) {
        self.fans.test_start(self.now).unwrap();
        self.chip.set_fan(2, 0.0, 0.0);
        self.steps(15);
        assert_eq!(self.phase(), TestPhase::Stopped, "{:?}", self.status());
    }
}

#[test]
fn review5_finding1_a_driven_fan_that_lost_its_pass_is_named_in_the_stop_message() {
    let mut r = Rig::driving_sys_fan1();
    r.drop_the_driven_fan();
    assert!(r.message().ends_with(LEFT_TO_BIOS), "{}", r.message());

    let mut r = rig();
    r.whole_test(Rig::right_answer);
    r.ready();
    r.chip.set_fan(1, 0.0, 2000.0);
    r.steps(20);
    assert!(!r.fans.may_write(1));
    assert!(!r.message().contains(LEFT_TO_BIOS), "a fan canvas-rgb was not driving: {}", r.message());
}

#[test]
fn review5_finding2_another_program_slowing_a_fan_before_speed_up_costs_no_pass() {
    let mut r = rig();
    r.whole_test(Rig::right_answer);
    r.ready();
    // Another program takes pump_fan and stops it.
    r.chip.set_keep_manual(false);
    let mut other = Nct6687::detect_at_with(r.chip.clone(), MSI_ALT1_MAP, SIO_PORT, Box::new(r.lock.clone())).unwrap();
    other.write_duty_percent(1, 0).unwrap();
    r.chip.set_fan(1, 0.0, 0.0);
    assert!(r.fans.test_run_next(r.now).is_err());
    r.assert_saved_keeps_pump_fan();
    assert_eq!(r.message(), OTHER_CONTROL_MESSAGE);
}

impl Rig {
    fn assert_saved_keeps_pump_fan(&self) {
        assert_eq!(self.phase(), TestPhase::Stopped, "{:?}", self.status());
        assert!(self.saved().unwrap().headers.contains("pump_fan"));
        assert!(self.fans.may_write(1));
    }
}

#[test]
fn review5_finding3_a_fan_that_stopped_before_speed_up_loses_its_pass() {
    let mut r = rig();
    r.whole_test(Rig::right_answer);
    r.ready();
    r.chip.set_fan(1, 0.0, 2000.0);
    assert!(r.fans.test_run_next(r.now).is_err());
    assert!(!r.fans.may_write(1));
    assert!(!r.saved().unwrap().headers.contains("pump_fan"));
}

#[test]
fn review5_finding3_a_fan_that_stops_during_a_round_loses_its_pass() {
    let mut r = rig();
    r.whole_test(Rig::right_answer);
    r.ready();
    r.spin_up();
    assert_eq!(r.manual(), [0]);
    r.chip.set_fan(1, 0.0, 2000.0);
    r.step();
    assert_eq!(r.phase(), TestPhase::Stopped, "{:?}", r.status());
    assert!(!r.fans.may_write(1));
    assert!(!r.saved().unwrap().headers.contains("pump_fan"));
}

#[test]
fn review5_finding4_a_dropped_pass_stays_dropped_when_a_later_run_skips_the_header() {
    let mut r = Rig::driving_sys_fan1();
    r.drop_the_driven_fan();
    // It turns again on the BIOS, near full speed, so the next run leaves it out.
    r.chip.set_fan(2, 1000.0, 2000.0);
    r.chip.set_bios_duty(2, 240);
    r.fans.test_start(r.now).unwrap();
    r.steps(15);
    assert_eq!(r.phase(), TestPhase::Ready, "{:?}", r.status());
    for _ in 0..20 {
        if r.phase() != TestPhase::Ready {
            break;
        }
        r.round(Rig::right_answer);
    }
    r.steps(40);
    assert_eq!(r.phase(), TestPhase::Done, "{:?}", r.status());
    assert_eq!(r.result("sys_fan1"), Some(TestResult::NearFullSpeed));
    assert!(!r.saved().unwrap().headers.contains("sys_fan1"), "{:?}", r.saved());
    assert!(r.fans.may_write(2), "it is driven until the next start, so that it turns");
    let next = controller(&r.dir, &r.chip, &r.cpu, &r.lock, LISTED);
    assert!(!next.may_write(2) && next.may_write(1));
}

#[test]
fn review5_finding5_a_fan_stuck_when_the_test_starts_loses_its_pass() {
    let mut r = Rig::driving_sys_fan1();
    r.chip.set_keep_manual(true);
    assert!(r.fans.test_start(r.now).is_err());
    assert_eq!(r.phase(), TestPhase::Stopped, "{:?}", r.status());
    assert!(!r.saved().unwrap().headers.contains("sys_fan1"));
    assert!(r.saved().unwrap().headers.contains("cpu_fan"));
    assert!(r.message().ends_with(LEFT_TO_BIOS), "{}", r.message());
}

#[test]
fn review5_finding5_cancel_with_the_pulsed_fan_stopped_loses_its_pass() {
    use canvas_proto::fans::FanTestStop;

    let mut r = rig();
    r.whole_test(Rig::right_answer);
    r.ready();
    r.spin_up();
    assert_eq!(r.manual(), [0]);
    r.until(TestPhase::Restoring);
    r.chip.set_fan(0, 0.0, 2000.0);
    r.step();
    r.fans.test_cancel(r.now);
    assert_eq!(r.status().stop, Some(FanTestStop::FanFault), "{:?}", r.status());
    assert!(!r.fans.may_write(0));
    assert!(r.fans.may_write(1));
}

/// A fan still coasting down, and a zero-RPM fan that stood before the pulse, look healthy.
#[test]
fn review5_finding5_cancel_while_a_healthy_fan_returns_keeps_its_pass() {
    use canvas_proto::fans::FanTestStop;

    for zero_rpm in [false, true] {
        let mut r = rig();
        r.whole_test(Rig::right_answer);
        if zero_rpm {
            r.chip.set_fan(0, 0.0, 2000.0);
        }
        r.ready();
        r.spin_up();
        assert_eq!(r.manual(), [0]);
        r.until(TestPhase::Restoring);
        if zero_rpm {
            r.steps(2);
        }
        r.fans.test_cancel(r.now);
        assert_eq!(r.status().stop, Some(FanTestStop::AfterWrite), "{zero_rpm}: {:?}", r.status());
        assert!(r.fans.may_write(0), "{zero_rpm}");
    }
}
