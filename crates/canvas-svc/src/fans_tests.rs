//! Controller tests over the register simulation (`FakeChip`) and fake temperatures.

use crate::chip::{FanChip, Nct6687, COMMAND_REG, MODE_REG, MSI_ALT1_MAP, SYS_MODE_REG};
use crate::fakes::{FakeChip, FakeIsaLock, FakeTemp};
use crate::fans::{
    curve_percent, FanController, FanError, HOT_BOOST_DEADBAND_C, HOT_BOOST_DECAY, HOT_BOOST_GAIN, HOT_BOOST_MAX,
    HOT_BOOST_MIN_RISE, RESUME_GRACE, SUSPEND_HOLD_CAP_TICKS,
};
use crate::paths;
use crate::store;
use crate::temps::TempReader;
use canvas_proto::config::FansFile;
use canvas_proto::fans::{ChipProblem, CurvePoint, FanMode, FanProfile, TempSource};
use std::collections::BTreeMap;
use std::time::{Duration, Instant, SystemTime};
use tempfile::TempDir;

/// MSI alt1 channel indices: cpu_fan 0, pump_fan 1, sys_fan1 2.
const SYS_FAN1: usize = 2;
const CPU_FAN: usize = 0;

struct Rig {
    dir: TempDir,
    chip: FakeChip,
    cpu: FakeTemp,
    fans: FanController,
}

fn point(temp_c: f32, percent: u8) -> CurvePoint {
    CurvePoint { temp_c, percent }
}

/// The map name `chip.toml` must name for writes to be allowed on the simulated board.
fn confirmed() -> Option<String> {
    Some(MSI_ALT1_MAP.name.to_string())
}

fn controller_with(
    dir: &TempDir,
    chip: &FakeChip,
    cpu: &FakeTemp,
    config: FansFile,
    now: Instant,
    confirmed_map: Option<String>,
) -> FanController {
    let chip_box: Box<dyn FanChip> = Box::new(Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap());
    let temps: BTreeMap<TempSource, Box<dyn TempReader>> =
        BTreeMap::from([(TempSource::Cpu, Box::new(cpu.clone()) as Box<dyn TempReader>)]);
    let mut fans = FanController::new(dir.path().to_path_buf(), Some(chip_box), None, temps, config);
    // A confirmation is what let these tests write; it is now the checked board's name (#1145).
    if confirmed_map == confirmed() {
        fans.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
    }
    fans.startup(now);
    fans
}

fn controller(dir: &TempDir, chip: &FakeChip, cpu: &FakeTemp, config: FansFile, now: Instant) -> FanController {
    controller_with(dir, chip, cpu, config, now, confirmed())
}

fn rig(config: FansFile, now: Instant) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let cpu = FakeTemp::new(40.0);
    let fans = controller(&dir, &chip, &cpu, config, now);
    Rig { dir, chip, cpu, fans }
}


/// The registers a restore to auto may write: the two fan-mode registers, and the command
/// register for the configuration handshake around a mode change.
fn is_restore_reg(reg: u16) -> bool {
    reg == MODE_REG || reg == SYS_MODE_REG || reg == COMMAND_REG
}

/// #924: a controller whose chip takes turns, and the other program.
fn locked_rig(t0: Instant) -> (Rig, FakeIsaLock) {
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let cpu = FakeTemp::new(40.0);
    let lock = FakeIsaLock::default();
    let chip_box: Box<dyn FanChip> = Box::new(
        Nct6687::detect_at_with(chip.clone(), MSI_ALT1_MAP, crate::chip::SIO_PORT, Box::new(lock.clone())).unwrap(),
    );
    let temps = BTreeMap::from([(TempSource::Cpu, Box::new(cpu.clone()) as Box<dyn TempReader>)]);
    let mut fans = FanController::new(dir.path().to_path_buf(), Some(chip_box), None, temps, FansFile::default());
    fans.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
    fans.startup(t0);
    (Rig { dir, chip, cpu, fans }, lock)
}

fn header_status(fans: &mut FanController, id: &str) -> canvas_proto::fans::FanHeaderStatus {
    fans.status().headers.into_iter().find(|h| h.id == id).unwrap()
}

#[test]
fn a_short_turn_by_another_program_hands_nothing_back() {
    let t0 = Instant::now();
    let (mut r, lock) = locked_rig(t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    lock.set_other_holds(true);
    for s in 1..=3 {
        r.fans.tick(t0 + Duration::from_secs(s));
    }
    assert!(r.chip.manual(SYS_FAN1), "still driven");
    lock.set_other_holds(false);
    r.fans.tick(t0 + Duration::from_secs(4));
    assert!(r.chip.manual(SYS_FAN1));
    assert_eq!(r.chip.duty_raw(SYS_FAN1), 128);
    assert_eq!(header_status(&mut r.fans, "sys_fan1").override_reason, None);
}

#[test]
fn a_fan_goes_back_when_another_program_keeps_the_chip() {
    let t0 = Instant::now();
    let (mut r, lock) = locked_rig(t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    lock.set_other_holds(true);
    for s in 1..=8 {
        r.fans.tick(t0 + Duration::from_secs(s));
    }
    assert!(!r.chip.manual(SYS_FAN1), "handed back without the lock");
    let h = header_status(&mut r.fans, "sys_fan1");
    assert!(h.on_bios);
    assert!(h.override_reason.is_some_and(|why| why.contains("another program")));
}

fn board_curve() -> FanMode {
    FanMode::Curve { source: TempSource::Board("board_temp0".into()), points: vec![point(30.0, 50), point(70.0, 100)] }
}

/// A board sensor is read through the same lock, so a busy chip is not a lost sensor.
#[test]
fn a_curve_on_a_board_sensor_is_taken_again_when_the_chip_is_free() {
    let t0 = Instant::now();
    let (mut r, lock) = locked_rig(t0);
    r.chip.set_board_temp(0, 40.0);
    r.fans.tick(t0);
    r.fans.set_header_mode("sys_fan1", board_curve(), t0).unwrap();
    assert!(r.chip.manual(SYS_FAN1));
    lock.set_other_holds(true);
    for s in 1..=3 {
        r.fans.tick(t0 + Duration::from_secs(s));
        assert!(r.chip.manual(SYS_FAN1), "second {s}: a short turn hands nothing back");
    }
    for s in 4..=8 {
        r.fans.tick(t0 + Duration::from_secs(s));
    }
    assert!(!r.chip.manual(SYS_FAN1), "on BIOS while the other program keeps the chip");
    let why = header_status(&mut r.fans, "sys_fan1").override_reason.unwrap();
    assert!(why.contains("another program"), "{why}");
    lock.set_other_holds(false);
    r.fans.tick(t0 + Duration::from_secs(9));
    assert!(r.chip.manual(SYS_FAN1), "driven again with no profile re-applied");
    assert_eq!(header_status(&mut r.fans, "sys_fan1").override_reason, None);
}

/// A sensor that really fails keeps the lost-sensor rule, also after a busy chip: the header
/// stays on BIOS until the profile is applied again.
#[test]
fn a_board_sensor_that_fails_after_a_busy_chip_stays_handed_back() {
    let source = TempSource::Board("board_temp0".into());
    // Failing after a short busy spell, and after a handback for a busy chip.
    for busy_until in [2, 8] {
        let t0 = Instant::now();
        let (mut r, lock) = locked_rig(t0);
        r.chip.set_board_temp(0, 40.0);
        r.fans.tick(t0);
        r.fans.set_header_mode("sys_fan1", board_curve(), t0).unwrap();
        lock.set_other_holds(true);
        for s in 1..=busy_until {
            r.fans.tick(t0 + Duration::from_secs(s));
        }
        r.fans.set_sensor_failed(source.clone(), true);
        lock.set_other_holds(false);
        for s in busy_until + 1..=busy_until + 6 {
            r.fans.tick(t0 + Duration::from_secs(s));
        }
        assert!(!r.chip.manual(SYS_FAN1), "busy until {busy_until}");
        let why = header_status(&mut r.fans, "sys_fan1").override_reason.unwrap();
        assert!(why.contains("unavailable"), "busy until {busy_until}: {why}");
        r.fans.set_sensor_failed(source.clone(), false);
        r.fans.tick(t0 + Duration::from_secs(busy_until + 7));
        assert!(!r.chip.manual(SYS_FAN1), "a lost sensor's handback stays");
    }
}

/// One turn covers the takeover and the first duty: a program that takes the chip as soon as it
/// can never leaves a header manual with no duty written.
#[test]
fn another_program_cannot_get_between_manual_and_the_first_duty() {
    let t0 = Instant::now();
    let (mut r, lock) = locked_rig(t0);
    let chip = r.chip.clone();
    lock.other_takes_it_when(move || chip.manual(SYS_FAN1));
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    assert!(r.chip.manual(SYS_FAN1));
    assert_eq!(r.chip.duty_raw(SYS_FAN1), 128);
}

/// The README states the time the code uses.
#[test]
fn the_readme_states_the_wait_for_a_busy_chip() {
    let wait = format!("for over {} seconds", canvas_proto::fans::SENSOR_LOSS_TIMEOUT_MS / 1000);
    let readme = include_str!("../../../README.md").replace("\r\n", "\n").replace('\n', " ");
    assert!(readme.contains(&format!("keeps the chip {wait}")), "{wait}");
}

#[test]
fn a_fan_handed_back_for_a_busy_chip_is_taken_again_when_it_is_free() {
    let t0 = Instant::now();
    let (mut r, lock) = locked_rig(t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    lock.set_other_holds(true);
    for s in 1..=8 {
        r.fans.tick(t0 + Duration::from_secs(s));
    }
    assert!(!r.chip.manual(SYS_FAN1));
    lock.set_other_holds(false);
    r.fans.tick(t0 + Duration::from_secs(9));
    assert!(r.chip.manual(SYS_FAN1), "driven again with no profile re-applied");
    assert_eq!(r.chip.duty_raw(SYS_FAN1), 128);
    assert_eq!(header_status(&mut r.fans, "sys_fan1").override_reason, None);
}

/// A header whose handback failed stays owed to BIOS while another program has the chip: the
/// handback, which needs no turn, keeps being tried.
#[test]
fn a_busy_chip_does_not_stop_the_retries_of_a_failed_handback() {
    let t0 = Instant::now();
    let (mut r, lock) = locked_rig(t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    // A duty the chip will not take hands the fan back, and that handback fails too.
    r.chip.set_drop_mode_writes(true);
    r.chip.set_drop_duty_writes(true);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 70 }, t0).unwrap();
    assert!(r.chip.manual(SYS_FAN1), "the handback failed");
    r.chip.set_drop_duty_writes(false);
    lock.set_other_holds(true);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 40 }, t0).unwrap();
    r.chip.set_drop_mode_writes(false);
    r.fans.tick(t0 + Duration::from_secs(2));
    assert!(!r.chip.manual(SYS_FAN1), "handed back while the chip is still busy");
    lock.set_other_holds(false);
    r.fans.tick(t0 + Duration::from_secs(3));
    assert!(r.chip.manual(SYS_FAN1), "and then driven as asked");
    assert_eq!(r.chip.duty_raw(SYS_FAN1), 102);
}

#[test]
fn a_fan_is_taken_over_once_the_chip_is_free_again() {
    let t0 = Instant::now();
    let (mut r, lock) = locked_rig(t0);
    lock.set_other_holds(true);
    let before = r.chip.port_writes();
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    for s in 1..=8 {
        r.fans.tick(t0 + Duration::from_secs(s));
    }
    assert_eq!(r.chip.port_writes(), before, "nothing is written to a chip another program has");
    assert!(!paths::bios_state_path(r.dir.path()).exists(), "no record of a fan that was never taken");
    lock.set_other_holds(false);
    r.fans.tick(t0 + Duration::from_secs(9));
    assert!(r.chip.manual(SYS_FAN1));
    assert_eq!(r.chip.duty_raw(SYS_FAN1), 128);
}

#[test]
fn a_stop_hands_the_fans_back_while_another_program_keeps_the_chip() {
    let t0 = Instant::now();
    let (mut r, lock) = locked_rig(t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    r.fans.set_header_mode("cpu_fan", FanMode::Fixed { percent: 60 }, t0).unwrap();
    lock.set_other_holds(true);
    lock.clear_waits();
    assert!(r.fans.restore_all("service stop"));
    assert!(!r.chip.manual(SYS_FAN1) && !r.chip.manual(CPU_FAN));
    assert_eq!(lock.waits().iter().filter(|w| **w >= Duration::from_secs(2)).count(), 1, "one long wait in all");
    let total: Duration = lock.waits().iter().sum();
    assert!(total < Duration::from_secs(5), "{total:?}");
}

/// A CPU sensor that reads its own rating, as the Intel one does.
struct RatedCpu;

impl TempReader for RatedCpu {
    fn read_celsius(&mut self) -> std::io::Result<f32> {
        Ok(55.0)
    }
    fn rated_max_c(&self) -> Option<f32> {
        Some(100.0)
    }
}

/// The processor's sensor has one plain name for both makers, in the status row and in the
/// reason for a handback. A curve names it by its id, which does not change.
#[test]
fn the_processor_sensor_is_named_in_plain_words() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let cpu = FakeTemp::new(40.0);
    let chip: Box<dyn FanChip> = Box::new(Nct6687::detect(FakeChip::new(MSI_ALT1_MAP), MSI_ALT1_MAP).unwrap());
    let temps = BTreeMap::from([(TempSource::Cpu, Box::new(cpu.clone()) as Box<dyn TempReader>)]);
    let mut fans = FanController::new(dir.path().to_path_buf(), Some(chip), None, temps, FansFile::default());
    fans.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
    fans.startup(t0);
    let curve: FanMode = serde_json::from_str(
        r#"{"mode":"curve","source":{"type":"cpu"},"points":[{"temp_c":30,"percent":20},{"temp_c":70,"percent":100}]}"#,
    )
    .unwrap();
    fans.set_header_mode("sys_fan1", curve, t0).unwrap();
    fans.tick(t0);
    let status = fans.status();
    assert_eq!(status.temps.iter().find(|t| t.source == TempSource::Cpu).unwrap().label, "CPU");
    cpu.set(None);
    fans.tick(t0 + Duration::from_secs(10));
    let why = header_status(&mut fans, "sys_fan1").override_reason.unwrap();
    assert_eq!(why, "curve source CPU unavailable for over 3000 ms");
}

/// #1131: the processor's own rated maximum sets the CPU's hot limits, and the reading is not
/// called by AMD's name.
#[test]
fn a_sensor_that_reads_its_rating_sets_the_cpu_hot_limits() {
    let dir = tempfile::tempdir().unwrap();
    let temps = BTreeMap::from([(TempSource::Cpu, Box::new(RatedCpu) as Box<dyn TempReader>)]);
    let mut fans = FanController::new(dir.path().to_path_buf(), None, None, temps, FansFile::default());
    fans.set_rated(Some("Intel(R) Core(TM) Ultra 7 265K"), None);
    fans.tick(Instant::now());
    let status = fans.status();
    let cpu = status.hot.iter().find(|h| h.kind == canvas_proto::fans::HotKind::Cpu).unwrap();
    assert_eq!(cpu.rated_max_c, Some(100.0));
    assert_eq!(cpu.ceiling_c, 95.0);
    let reading = status.temps.iter().find(|t| t.source == TempSource::Cpu).unwrap();
    assert_eq!((reading.label.as_str(), reading.celsius), ("CPU", Some(55.0)));
}

#[test]
fn unconfirmed_writes_nothing_and_every_header_says_why() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let cpu = FakeTemp::new(55.0);
    let mut fans = controller_with(&dir, &chip, &cpu, FansFile::default(), t0, None);
    assert!(!fans.writes_allowed());
    fans.tick(t0);
    // Preparing a mode persists it but applies nothing.
    fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    fans.set_profile("Default", t0).unwrap();
    assert!(chip.writes_log().is_empty(), "no register was written: {:?}", chip.writes_log());
    assert!(!chip.manual(SYS_FAN1));
    assert_eq!(chip.register(MODE_REG), 0);
    assert_eq!(chip.register(SYS_MODE_REG), 0);

    let status = fans.status();
    for h in &status.headers {
        assert!(h.on_bios, "{} reports BIOS", h.id);
        assert_eq!(h.override_reason.as_deref(), Some(canvas_proto::fans::UNLISTED_REASON), "{} carries the reason", h.id);
    }
    // Reads still work.
    assert!(status.headers.iter().any(|h| h.rpm.is_some()));
    let saved = store::load_fans(&paths::fans_path(dir.path())).unwrap().unwrap();
    assert_eq!(saved.profiles[0].headers.get("sys_fan1"), Some(&FanMode::Fixed { percent: 50 }));
}

/// #1130: the standard table is what an unlisted board is read with. A `chip.toml` naming it
/// must not open writes: before, no board was ever read with it, so no board was writable with it.
#[test]
fn a_confirmation_of_the_standard_table_writes_nothing() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(crate::chip::DEFAULT_MAP);
    let chip_box: Box<dyn FanChip> = Box::new(Nct6687::detect(chip.clone(), crate::chip::DEFAULT_MAP).unwrap());
    let cpu = FakeTemp::new(40.0);
    let temps = BTreeMap::from([(TempSource::Cpu, Box::new(cpu) as Box<dyn TempReader>)]);
    let mut fans =
        FanController::new(dir.path().to_path_buf(), Some(chip_box), None, temps, FansFile::default());
    fans.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
    fans.startup(t0);
    fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    assert!(!fans.writes_allowed());
    assert!(chip.writes_log().is_empty(), "no register was written: {:?}", chip.writes_log());
}

#[test]
fn a_header_left_manual_by_an_earlier_run_is_restored_to_auto_at_startup_while_unconfirmed() {
    let t0 = Instant::now();
    // An earlier confirmed run engaged sys_fan1 and then stopped without restoring it.
    let r = rig(FansFile::default(), t0);
    let mut first = r.fans;
    first.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    assert!(r.chip.manual(SYS_FAN1));
    drop(first);

    // The map is now unconfirmed. Startup must hand the header back to auto anyway.
    let cpu = FakeTemp::new(40.0);
    let before = r.chip.writes_log().len();
    let mut unconfirmed = controller_with(&r.dir, &r.chip, &cpu, FansFile::default(), t0, None);
    assert!(!unconfirmed.writes_allowed());
    assert!(!r.chip.manual(SYS_FAN1), "restored to auto at startup");
    assert_eq!(r.chip.register(MODE_REG), 0, "every manual bit cleared");
    assert_eq!(r.chip.register(SYS_MODE_REG), 0, "every system-fan manual bit cleared");
    // And the profile did not re-engage it.
    unconfirmed.tick(t0 + Duration::from_secs(1));
    assert!(!r.chip.manual(SYS_FAN1));
    let since = r.chip.writes_log()[before..].to_vec();
    assert!(!since.is_empty(), "the restore wrote the mode register");
    assert!(since.iter().all(|(reg, _)| is_restore_reg(*reg)), "only restore registers: {since:?}");
    // In each mode register, every write clears bits and never sets one, and it ends at auto (0).
    for mode_reg in [MODE_REG, SYS_MODE_REG] {
        let values: Vec<u8> = since.iter().filter(|(reg, _)| *reg == mode_reg).map(|(_, v)| *v).collect();
        assert!(values.windows(2).all(|w| w[1] & !w[0] == 0), "{mode_reg:#x} only clears bits: {values:?}");
        assert!(values.last().is_none_or(|v| *v == 0), "{mode_reg:#x} ends at auto: {values:?}");
    }
}

#[test]
fn restore_bios_writes_only_the_mode_register_while_unconfirmed() {
    let t0 = Instant::now();
    let r = rig(FansFile::default(), t0);
    let mut first = r.fans;
    first.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    assert!(r.chip.manual(SYS_FAN1));
    drop(first);

    // `--restore-bios` builds its own chip and never consults chip.toml.
    let before = r.chip.written_regs().len();
    let mut chip = Nct6687::detect(r.chip.clone(), MSI_ALT1_MAP).unwrap();
    FanController::restore_from_file(r.dir.path(), &mut chip, |_| false).unwrap();
    let after = r.chip.written_regs();
    assert!(after.len() > before, "restore wrote something");
    assert!(after[before..].iter().all(|reg| is_restore_reg(*reg)), "only restore registers: {:?}", &after[before..]);
    assert!(!r.chip.manual(SYS_FAN1));
}

#[test]
fn chip_state_defaults_to_unconfirmed_and_round_trips() {
    let dir = tempfile::tempdir().unwrap();
    let path = paths::chip_path(dir.path());
    assert_eq!(store::load_chip_state(&path).unwrap(), store::ChipState::unconfirmed());
    store::save_chip_state(&path, &store::ChipState::confirmed("msi_alt1")).unwrap();
    let back = store::load_chip_state(&path).unwrap();
    assert_eq!(back.confirmed_map.as_deref(), Some("msi_alt1"));
}

fn header<'a>(status: &'a canvas_proto::fans::FansStatus, id: &str) -> &'a canvas_proto::fans::FanHeaderStatus {
    status.headers.iter().find(|h| h.id == id).unwrap()
}

#[test]
fn curve_interpolates_linearly_and_is_flat_outside() {
    let points = [point(30.0, 20), point(70.0, 100)];
    assert_eq!(curve_percent(&points, 10.0), 20);
    assert_eq!(curve_percent(&points, 50.0), 60);
    assert_eq!(curve_percent(&points, 90.0), 100);
    assert_eq!(curve_percent(&[], 50.0), 100, "an empty curve fails to full speed");
}

#[test]
fn a_curve_drives_the_header_and_reads_back() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.fans.tick(t0);
    r.cpu.set(Some(50.0));
    r.fans.tick(t0 + Duration::from_secs(1));
    let curve = FanMode::Curve { source: TempSource::Cpu, points: vec![point(30.0, 20), point(70.0, 100)] };
    r.fans.set_header_mode("sys_fan1", curve, t0 + Duration::from_secs(1)).unwrap();
    let status = r.fans.status();
    let h = header(&status, "sys_fan1");
    assert!(!h.on_bios);
    assert_eq!(h.pwm_percent, Some(60), "50 C on a 20..100 curve over 30..70 C is 60 %");
    assert!(r.chip.manual(SYS_FAN1));
    assert_eq!(h.override_reason, None);
}

#[test]
fn the_hot_floor_overrides_a_lower_fixed_value_and_says_why() {
    let t0 = Instant::now();
    // Issue #130: the latch mechanics run here at a user-set 50 °C CPU line; the
    // automatic line is covered by the issue130 tests below.
    let config = FansFile { hot_limits: HotLimits { cpu_c: Some(50.0), gpu_c: None, board_c: None }, ..Default::default() };
    let mut r = rig(config, t0);
    r.cpu.set(Some(55.0));
    r.fans.tick(t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 20 }, t0).unwrap();
    let status = r.fans.status();
    let h = header(&status, "sys_fan1");
    assert_eq!(h.pwm_percent, Some(42), "hot floor 35 % plus the wind-up's first seven points at 55 C");
    assert_eq!(h.mode, FanMode::Fixed { percent: 20 }, "the request is kept");
    assert_eq!(h.override_reason.as_deref(), Some("holding CPU under 50 °C"));

    r.fans.set_header_mode("cpu_fan", FanMode::Fixed { percent: 30 }, t0).unwrap();
    let status = r.fans.status();
    assert_eq!(header(&status, "cpu_fan").pwm_percent, Some(57), "hot floor 50 % plus the wind-up's first seven points at 55 C");
}

#[test]
fn a_lost_curve_sensor_hands_the_header_back_within_three_seconds() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.fans.tick(t0);
    let curve = FanMode::Curve { source: TempSource::Cpu, points: vec![point(30.0, 20), point(70.0, 100)] };
    r.fans.set_header_mode("sys_fan1", curve, t0).unwrap();
    assert!(r.chip.manual(SYS_FAN1));

    r.cpu.set(None);
    r.fans.tick(t0 + Duration::from_secs(1));
    r.fans.tick(t0 + Duration::from_secs(2));
    assert!(r.chip.manual(SYS_FAN1), "still inside the 3 s window");
    r.fans.tick(t0 + Duration::from_secs(3));

    assert!(!r.chip.manual(SYS_FAN1), "chip readback shows BIOS mode for the header");
    let status = r.fans.status();
    let h = header(&status, "sys_fan1");
    assert!(h.on_bios);
    assert!(h.override_reason.as_deref().unwrap_or_default().contains("unavailable"));
}

#[test]
fn a_failed_sensor_diagnostic_hands_back_the_same_way() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.fans.tick(t0);
    let curve = FanMode::Curve { source: TempSource::Cpu, points: vec![point(30.0, 20), point(70.0, 100)] };
    r.fans.set_header_mode("sys_fan1", curve, t0).unwrap();
    r.fans.set_sensor_failed(TempSource::Cpu, true);
    for s in 1..=3 {
        r.fans.tick(t0 + Duration::from_secs(s));
    }
    assert!(!r.chip.manual(SYS_FAN1));
    r.fans.set_sensor_failed(TempSource::Cpu, false);
}

#[test]
fn a_readback_mismatch_hands_the_header_back_and_stays_back() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.fans.tick(t0);
    r.chip.set_drop_duty_writes(true);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    assert!(!r.chip.manual(SYS_FAN1), "the mismatch hands the header back");
    let status = r.fans.status();
    // The chip reads the duty back inside its configuration window, so the mismatch is
    // reported by the write itself.
    let reason = header(&status, "sys_fan1").override_reason.clone().unwrap_or_default();
    assert!(reason.starts_with("write failed:") && reason.contains("read back"), "{reason}");
    // Sticky: later ticks do not drive it again.
    r.chip.set_drop_duty_writes(false);
    r.fans.tick(t0 + Duration::from_secs(1));
    assert!(!r.chip.manual(SYS_FAN1));
}

#[test]
fn bios_state_is_saved_before_the_first_manual_write() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    let saved = store::load_bios_state(&paths::bios_state_path(r.dir.path())).unwrap();
    let entry = saved.headers.get("sys_fan1").expect("sys_fan1 saved");
    assert!(!entry.manual, "the chip was on BIOS before the first write");
    assert!(entry.duty_percent.is_some());

    r.fans.set_header_mode("sys_fan1", FanMode::Bios, t0).unwrap();
    let saved = store::load_bios_state(&paths::bios_state_path(r.dir.path())).unwrap();
    assert!(!saved.headers.contains_key("sys_fan1"), "released headers leave the record");
}

#[test]
fn a_killed_service_restores_bios_before_the_profile_applies() {
    let t0 = Instant::now();
    let r = rig(FansFile::default(), t0);
    let mut first = r.fans;
    first.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    assert!(r.chip.manual(SYS_FAN1));
    // "Process killed": the controller is dropped without restore_all.
    drop(first);

    // The saved profile says BIOS for every header, so the restart must hand sys_fan1 back.
    store::save_fans(&paths::fans_path(r.dir.path()), &FansFile::default()).unwrap();
    let cpu = FakeTemp::new(40.0);
    let _second = controller(&r.dir, &r.chip, &cpu, store::load_fans(&paths::fans_path(r.dir.path())).unwrap().unwrap(), t0);
    assert!(!r.chip.manual(SYS_FAN1), "startup restored BIOS on the header");
    assert!(!paths::bios_state_path(r.dir.path()).exists(), "the crash record was consumed");
}

#[test]
fn a_restart_reapplies_the_saved_profile_after_restoring_bios() {
    let t0 = Instant::now();
    let r = rig(FansFile::default(), t0);
    let mut first = r.fans;
    first.set_header_mode("sys_fan1", FanMode::Fixed { percent: 40 }, t0).unwrap();
    drop(first);
    let cpu = FakeTemp::new(40.0);
    let mut second = controller(&r.dir, &r.chip, &cpu, store::load_fans(&paths::fans_path(r.dir.path())).unwrap().unwrap(), t0);
    assert!(r.chip.manual(SYS_FAN1), "the saved Default profile asks for 40 % again");
    let status = second.status();
    assert_eq!(header(&status, "sys_fan1").pwm_percent, Some(40));
}

#[test]
fn a_profile_below_the_floor_is_refused_and_nothing_is_saved() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    let bad = FanProfile {
        rev: 0,
        name: "Loud".into(),
        headers: BTreeMap::from([("sys_fan1".into(), FanMode::Fixed { percent: 10 })]),
    };
    let err = r.fans.put_profile(bad, t0).err().unwrap();
    assert!(matches!(err, FanError::Validation(_)), "{err}");
    assert!(!paths::fans_path(r.dir.path()).exists(), "a refused profile writes nothing");
}

#[test]
fn the_tach_only_header_cannot_take_a_mode() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    let err = r.fans.set_header_mode("pump_fan2", FanMode::Fixed { percent: 50 }, t0).err().unwrap();
    assert!(matches!(err, FanError::Validation(_)), "{err}");
    let status = r.fans.status();
    assert!(status.headers.iter().any(|h| h.id == "pump_fan2" && h.rpm.is_some()), "tach-only still reports RPM");
}

#[test]
fn an_unknown_profile_is_not_found() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    let err = r.fans.set_profile("Nope", t0).err().unwrap();
    assert!(matches!(err, FanError::NotFound(_)), "{err}");
}

#[test]
fn switching_profiles_changes_the_modes_and_the_status_shows_it() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    let quiet = FanProfile {
        rev: 0,
        name: "Quiet".into(),
        headers: BTreeMap::from([("sys_fan1".into(), FanMode::Fixed { percent: 30 })]),
    };
    r.fans.put_profile(quiet, t0).unwrap();
    r.fans.set_profile("Quiet", t0).unwrap();
    let status = r.fans.status();
    assert_eq!(status.active_profile, "Quiet");
    assert_eq!(status.profiles, vec!["Default".to_string(), "Quiet".to_string()]);
    assert_eq!(header(&status, "sys_fan1").mode, FanMode::Fixed { percent: 30 });
    assert_eq!(header(&status, "sys_fan1").pwm_percent, Some(30));
    r.fans.set_profile("Default", t0).unwrap();
    assert!(!r.chip.manual(SYS_FAN1), "Default has no header modes, so sys_fan1 goes to BIOS");
}

#[test]
fn the_status_reports_the_chip_temps_and_watchdog() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.fans.tick(t0);
    let status = r.fans.status();
    assert_eq!(status.chip.as_deref(), Some("NCT6687D-R @ 0xA20"));
    assert_eq!(status.hardware_watchdog, Some(false));
    assert_eq!(status.headers.len(), MSI_ALT1_MAP.channels.len());
    assert_eq!(status.floor_percent, 20);
    assert!(status.temps.iter().any(|t| t.source == TempSource::Cpu && t.celsius == Some(40.0)));
}

#[test]
fn restore_all_leaves_every_header_on_bios_with_no_record() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    r.fans.set_header_mode("cpu_fan", FanMode::Fixed { percent: 40 }, t0).unwrap();
    r.fans.restore_all("test");
    assert!(!r.chip.manual(SYS_FAN1));
    assert!(!r.chip.manual(CPU_FAN));
    assert!(!paths::bios_state_path(r.dir.path()).exists());
}

#[test]
fn a_chip_that_is_absent_reports_no_headers_and_refuses_modes() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let mut fans = FanController::new(dir.path().to_path_buf(), None, Some("no chip".into()), BTreeMap::new(), FansFile::default());
    fans.startup(t0);
    let status = fans.status();
    assert!(status.chip.is_none());
    assert!(status.headers.is_empty());
    assert_eq!(fans.chip_error(), Some("no chip"));
    let err = fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).err().unwrap();
    assert!(matches!(err, FanError::Unavailable(_)), "{err}");
}

#[test]
fn status_reports_the_chip_problem_from_the_open_and_stays_unchecked_without_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut fans = FanController::new(dir.path().to_path_buf(), None, Some("no chip".into()), BTreeMap::new(), FansFile::default());
    // No open was tried: an old service, so no note and no healthy observation.
    assert!(!fans.status().chip_checked);
    assert_eq!(fans.status().chip_problem, None);
    fans.set_chip_open(Some(ChipProblem::PawnIoUnavailable), true);
    let status = fans.status();
    assert!(status.chip_checked);
    assert_eq!(status.chip_problem, Some(ChipProblem::PawnIoUnavailable));
    fans.set_chip_open(Some(ChipProblem::ChipNotFound), true);
    assert_eq!(fans.status().chip_problem, Some(ChipProblem::ChipNotFound));
    // A healthy open reports checked and no problem.
    fans.set_chip_open(None, true);
    let status = fans.status();
    assert!(status.chip_checked);
    assert_eq!(status.chip_problem, None);
}

#[test]
fn fans_toml_round_trips_with_curves_and_boot_color() {
    let dir = tempfile::tempdir().unwrap();
    let path = paths::fans_path(dir.path());
    let mut file = FansFile { boot_color: Some(canvas_proto::Rgb8::new(1, 2, 3)), ..FansFile::default() };
    file.profiles[0].headers.insert(
        "sys_fan1".into(),
        FanMode::Curve { source: TempSource::Board("board_temp0".into()), points: vec![point(30.0, 20), point(70.0, 100)] },
    );
    file.profiles[0].headers.insert("cpu_fan".into(), FanMode::Fixed { percent: 45 });
    file.profiles[0].headers.insert("pump_fan".into(), FanMode::Bios);
    store::save_fans(&path, &file).unwrap();
    let back = store::load_fans(&path).unwrap().unwrap();
    assert_eq!(back, file);
    // Atomic write leaves no temp file behind.
    assert!(!dir.path().join("fans.toml.tmp").exists());
}

#[test]
fn board_sensors_read_back_with_the_half_degree_bit() {
    let t0 = Instant::now();
    let r = rig(FansFile::default(), t0);
    r.chip.set_board_temp(0, 42.5);
    r.chip.set_board_temp(3, 31.0);
    let mut chip = Nct6687::detect(r.chip.clone(), MSI_ALT1_MAP).unwrap();
    assert_eq!(chip.read_board_temp("board_temp0").unwrap(), Some(42.5));
    assert_eq!(chip.read_board_temp("board_temp3").unwrap(), Some(31.0));
    // Only four board sensors exist on this chip: the ones behind them read 0.0 °C and are
    // not reported, so the editor does not draw a temperature that is not there.
    assert_eq!(chip.read_board_temp("board_temp4").unwrap(), None);
    assert_eq!(chip.read_board_temp("no_such_sensor").unwrap(), None);
}

#[test]
fn rpm_follows_a_duty_change_with_a_lag_and_settles_within_ten_seconds() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 60 }, t0).unwrap();
    // 60 % of the simulated 2000 RPM full scale is 1200 RPM.
    assert!(r.chip.rpm(SYS_FAN1) < 1200, "RPM lags the duty change");
    r.chip.advance(Duration::from_secs(1));
    let early = r.chip.rpm(SYS_FAN1);
    assert!(early < 1200, "one second in, still climbing (got {early})");
    r.chip.advance(Duration::from_secs(9));
    let settled = r.chip.rpm(SYS_FAN1);
    assert!(settled.abs_diff(1200) <= 120, "within 10 % of target after 10 s (got {settled})");
}

#[test]
fn restore_from_file_hands_every_controllable_header_back() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    r.fans.set_header_mode("cpu_fan", FanMode::Fixed { percent: 40 }, t0).unwrap();
    assert!(r.chip.manual(SYS_FAN1) && r.chip.manual(CPU_FAN));
    // Simulates the panic hook or `--restore-bios` with no controller in memory.
    let mut chip = Nct6687::detect(r.chip.clone(), MSI_ALT1_MAP).unwrap();
    let count = FanController::restore_from_file(r.dir.path(), &mut chip, |_| true).unwrap();
    assert_eq!(count, MSI_ALT1_MAP.channels.iter().filter(|c| c.controllable()).count());
    assert!(!r.chip.manual(SYS_FAN1) && !r.chip.manual(CPU_FAN));
    assert!(!paths::bios_state_path(r.dir.path()).exists());
}

#[test]
fn a_fans_file_with_another_schema_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = paths::fans_path(dir.path());
    let file = FansFile { schema_version: 99, ..FansFile::default() };
    store::save_fans(&path, &file).unwrap();
    let err = store::load_fans(&path).err().unwrap();
    assert!(matches!(err, store::StoreError::Schema { found: 99, .. }), "{err}");
}
#[test]
fn a_profile_can_be_deleted_but_not_the_active_or_last_one() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    // Default is active; Quiet is not.
    assert!(matches!(r.fans.delete_profile("Default"), Err(FanError::Conflict(_))));
    assert!(matches!(r.fans.delete_profile("Nope"), Err(FanError::NotFound(_))));
    r.fans.delete_profile("Quiet").unwrap();
    assert_eq!(r.fans.status().profiles, vec!["Default".to_string()]);
    assert!(matches!(r.fans.delete_profile("Default"), Err(FanError::Conflict(_))), "active and last");
}

#[test]
fn a_system_fan_is_driven_through_the_msi_am5_registers() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    let before = r.chip.writes_log().len();
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    let log = r.chip.writes_log()[before..].to_vec();
    // LibreHardwareMonitor's NCT6687DR mapping: SYSFAN1 duty at 0x265, manual bit 7 of 0x80F.
    assert!(log.contains(&(0x265, 128)), "duty written to 0x265: {log:?}");
    assert_eq!(r.chip.register(SYS_MODE_REG) & 0x80, 0x80, "manual bit 7 of 0x80F set");
    assert_eq!(r.chip.register(MODE_REG), 0, "nothing set in 0xA00: {log:?}");
    assert!(r.chip.manual(SYS_FAN1));
    assert_eq!(r.chip.duty_raw(SYS_FAN1), 128);
}

/// Delegates to a real driver but can be told to fail every `set_manual(.., false)`.
struct FlakyHandback {
    inner: Nct6687<FakeChip>,
    fail: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl FanChip for FlakyHandback {
    fn mode_registers(&mut self) -> std::io::Result<Vec<(u16, u8)>> {
        self.inner.mode_registers()
    }
    fn config_idle(&mut self) -> std::io::Result<bool> {
        self.inner.config_idle()
    }
    fn chip_name(&self) -> String {
        self.inner.chip_name()
    }
    fn map_name(&self) -> &'static str {
        self.inner.map_name()
    }
    fn channels(&self) -> &'static [crate::chip::Channel] {
        self.inner.channels()
    }
    fn board_sensor_names(&self) -> &'static [&'static str] {
        self.inner.board_sensor_names()
    }
    fn read_rpm(&mut self, channel: usize) -> std::io::Result<Option<u32>> {
        self.inner.read_rpm(channel)
    }
    fn read_duty_percent(&mut self, channel: usize) -> std::io::Result<Option<u8>> {
        self.inner.read_duty_percent(channel)
    }
    fn read_manual(&mut self, channel: usize) -> std::io::Result<bool> {
        self.inner.read_manual(channel)
    }
    fn set_manual(&mut self, channel: usize, manual: bool) -> std::io::Result<()> {
        if !manual && self.fail.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(std::io::Error::other("injected hand-back failure"));
        }
        self.inner.set_manual(channel, manual)
    }
    fn write_duty_percent(&mut self, channel: usize, percent: u8) -> std::io::Result<()> {
        self.inner.write_duty_percent(channel, percent)
    }
    fn read_board_temp(&mut self, name: &str) -> std::io::Result<Option<f32>> {
        self.inner.read_board_temp(name)
    }
}

#[test]
fn a_failed_handback_keeps_bios_state_json_for_the_next_start() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let fail = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let boxed: Box<dyn FanChip> =
        Box::new(FlakyHandback { inner: Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap(), fail: fail.clone() });
    let temps: BTreeMap<TempSource, Box<dyn TempReader>> =
        BTreeMap::from([(TempSource::Cpu, Box::new(FakeTemp::new(40.0)) as Box<dyn TempReader>)]);
    let mut fans = FanController::new(dir.path().to_path_buf(), Some(boxed), None, temps, FansFile::default());
    fans.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
    fans.startup(t0);
    fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    let path = paths::bios_state_path(dir.path());
    assert!(path.exists(), "the record exists while sys_fan1 is manual");

    fail.store(true, std::sync::atomic::Ordering::SeqCst);
    fans.restore_all("test stop");
    assert!(chip.manual(SYS_FAN1), "the injected failure left sys_fan1 manual");
    assert!(path.exists(), "bios-state.json must survive a failed hand-back");

    // A later restore that succeeds clears it.
    fail.store(false, std::sync::atomic::Ordering::SeqCst);
    fans.restore_all("test retry");
    assert!(!chip.manual(SYS_FAN1));
    assert!(!path.exists(), "a fully successful restore removes the record");
}

fn recorded_state_file(dir: &TempDir) -> std::path::PathBuf {
    let path = paths::bios_state_path(dir.path());
    let mut state = store::BiosState::default();
    state
        .headers
        .insert("sys_fan1".into(), store::SavedHeader { manual: false, duty_percent: Some(40) });
    store::save_bios_state(&path, &state).unwrap();
    path
}

#[test]
fn with_no_chip_the_recorded_bios_state_is_kept() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let path = recorded_state_file(&dir);
    let temps: BTreeMap<TempSource, Box<dyn TempReader>> = BTreeMap::new();
    let mut fans = FanController::new(dir.path().to_path_buf(), None, None, temps, FansFile::default());
    fans.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
    fans.startup(t0);
    fans.restore_all("test stop");
    assert!(path.exists(), "nothing was handed back, so the record must stay");
}

#[test]
fn a_failed_startup_restore_does_not_apply_the_profile() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let path = recorded_state_file(&dir);
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let fail = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let boxed: Box<dyn FanChip> =
        Box::new(FlakyHandback { inner: Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap(), fail });
    let mut config = FansFile::default();
    config.profiles[0].headers.insert("sys_fan1".into(), FanMode::Fixed { percent: 60 });
    let temps: BTreeMap<TempSource, Box<dyn TempReader>> =
        BTreeMap::from([(TempSource::Cpu, Box::new(FakeTemp::new(40.0)) as Box<dyn TempReader>)]);
    let mut fans = FanController::new(dir.path().to_path_buf(), Some(boxed), None, temps, config);
    fans.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
    fans.startup(t0);
    assert!(path.exists(), "record kept");
    assert!(!chip.manual(SYS_FAN1), "no profile may take a header while the hand-back is failing");
}

// ---- Issue #17: a hovering temperature must not make the fan hunt. ----

fn quiet_curve() -> FanMode {
    FanMode::Curve { source: TempSource::Cpu, points: vec![point(30.0, 20), point(50.0, 45), point(70.0, 70)] }
}

/// Runs one tick a second at `temp`, returns the duty register after the tick.
fn tick_at_temp(r: &mut Rig, t0: Instant, second: u64, temp: f32) -> u8 {
    r.cpu.set(Some(temp));
    r.fans.tick(t0 + Duration::from_secs(second));
    r.chip.duty_raw(SYS_FAN1)
}

#[test]
fn a_temperature_alternating_50_and_54_gives_a_steady_duty() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.cpu.set(Some(50.0));
    r.fans.set_header_mode("sys_fan1", quiet_curve(), t0).unwrap();
    let mut last = r.chip.duty_raw(SYS_FAN1);
    let mut changes = 0;
    for s in 1..=300 {
        let duty = tick_at_temp(&mut r, t0, s, if s % 2 == 0 { 50.0 } else { 54.0 });
        if duty != last {
            changes += 1;
            last = duty;
        }
    }
    assert!(changes <= 2, "the duty changed {changes} times in 300 s");
}

#[test]
fn a_real_rise_raises_the_duty_within_two_seconds() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.cpu.set(Some(50.0));
    r.fans.set_header_mode("sys_fan1", quiet_curve(), t0).unwrap();
    for s in 1..=5 {
        tick_at_temp(&mut r, t0, s, 50.0);
    }
    let before = r.chip.duty_raw(SYS_FAN1);
    tick_at_temp(&mut r, t0, 6, 70.0);
    let after = tick_at_temp(&mut r, t0, 7, 70.0);
    assert!(after >= 175 && after > before, "70 C asks for 70 %: {before} -> {after}");
}

#[test]
fn a_real_fall_lowers_the_duty_after_the_drop_and_then_after_the_hold() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.cpu.set(Some(70.0));
    r.fans.set_header_mode("sys_fan1", quiet_curve(), t0).unwrap();
    let peak = tick_at_temp(&mut r, t0, 1, 70.0);
    // One cool reading changes nothing.
    assert_eq!(tick_at_temp(&mut r, t0, 2, 50.0), peak);
    let mut after_drop = peak;
    for s in 3..=20 {
        after_drop = tick_at_temp(&mut r, t0, s, 50.0);
    }
    assert!(after_drop < peak, "20 C lower for 18 s lowers the duty: {peak} -> {after_drop}");
    let mut settled = after_drop;
    for s in 21..=100 {
        settled = tick_at_temp(&mut r, t0, s, 50.0);
    }
    // 45 % is the curve's answer at 50 C; the hold only steps down for 3 % or more (CURVE_STEP_DOWN_MIN_PERCENT), so up to 8 raw units remain.
    assert!(settled.abs_diff(115) <= 8, "after the hold the duty follows the curve: {settled}");
}

// ---- Issue #29: a sleep must not cost the user their fan profile. ----

/// A wall-clock time `secs` after an arbitrary fixed origin.
fn wall(secs: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000 + secs)
}

/// A rig with sys_fan1 held at a fixed 60 % and one tick done, so the header is under control.
fn driven_rig(t0: Instant) -> Rig {
    let mut r = rig(FansFile::default(), t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 60 }, t0).unwrap();
    r.fans.tick_at(t0 + Duration::from_secs(1), wall(1));
    assert!(r.chip.manual(SYS_FAN1), "the header is under manual control before the sleep");
    r
}

/// The header is driven at 60 % and reports no BIOS fallback.
fn assert_under_control(r: &mut Rig) {
    assert!(r.chip.manual(SYS_FAN1), "the chip's mode bit is manual");
    let status = r.fans.status();
    let h = header(&status, "sys_fan1");
    assert!(!h.on_bios, "status says the header is on BIOS: {:?}", h.override_reason);
    assert_eq!(h.override_reason, None, "no handback reason");
    assert!(h.pwm_percent.is_some_and(|p| p.abs_diff(60) <= 2), "duty {:?}", h.pwm_percent);
}

#[test]
fn a_suspend_and_resume_ends_with_the_header_back_under_manual_control_after_the_grace() {
    let t0 = Instant::now();
    let mut r = driven_rig(t0);

    r.fans.on_suspend();
    let before = r.chip.writes();
    r.fans.tick_at(t0 + Duration::from_secs(2), wall(2));
    assert_eq!(r.chip.writes(), before, "no write while suspended");

    // The wake: firmware owns the fan controller. The old loop wrote straight away, read the BIOS
    // duty back for 3 s, and handed the header back for good.
    r.chip.simulate_resume();
    let t1 = t0 + Duration::from_secs(3600);
    r.fans.on_resume(t1, "test");
    let after_reset = r.chip.writes();
    r.fans.tick_at(t1 + Duration::from_secs(1), wall(3601));
    assert_eq!(r.chip.writes(), after_reset, "no write inside the resume grace");

    r.chip.release_to_service();
    r.fans.tick_at(t1 + RESUME_GRACE + Duration::from_secs(1), wall(3607));
    assert_under_control(&mut r);
    assert!(r.chip.writes() > after_reset, "the profile was written again");
    // And the loop keeps driving afterwards.
    r.fans.tick_at(t1 + RESUME_GRACE + Duration::from_secs(2), wall(3608));
    assert_under_control(&mut r);
}

#[test]
fn a_wall_clock_gap_between_ticks_is_a_resume_with_no_power_event() {
    let t0 = Instant::now();
    let mut r = driven_rig(t0);

    // No Suspend or Resume call: only the ticks show it. `Instant` advanced 2 s (it may not count
    // the sleep), the wall clock advanced 8 h.
    r.chip.simulate_resume();
    let after_reset = r.chip.writes();
    let t1 = t0 + Duration::from_secs(2);
    r.fans.tick_at(t1, wall(8 * 3600));
    assert_eq!(r.chip.writes(), after_reset, "the gap tick holds writes for the grace");
    assert!(r.fans.take_resumed(), "the core is told a resume happened");

    r.chip.release_to_service();
    r.fans.tick_at(t1 + RESUME_GRACE + Duration::from_secs(1), wall(8 * 3600 + 6));
    assert_under_control(&mut r);
}

#[test]
fn an_ordinary_tick_gap_is_not_a_resume() {
    let t0 = Instant::now();
    let mut r = driven_rig(t0);
    r.fans.tick_at(t0 + Duration::from_secs(2), wall(2 + 20));
    assert!(!r.fans.take_resumed(), "a 20 s stall is under the gap threshold");
}

#[test]
fn an_apply_inside_the_resume_window_is_held_and_applied_after_the_grace() {
    let t0 = Instant::now();
    let mut r = driven_rig(t0);
    r.fans.on_suspend();
    r.chip.simulate_resume();
    let t1 = t0 + Duration::from_secs(60);
    r.fans.on_resume(t1, "test");

    // A user applies a second header inside the window. The write that failed in #29 was exactly
    // this kind, so nothing reaches the chip until the grace ends.
    let before = r.chip.writes();
    r.fans.set_header_mode("pump_fan", FanMode::Fixed { percent: 60 }, t1 + Duration::from_secs(1)).unwrap();
    r.fans.set_profile("Default", t1 + Duration::from_secs(2)).unwrap();
    assert_eq!(r.chip.writes(), before, "no chip write for an apply inside the window");
    assert!(!r.chip.manual(1));

    r.chip.release_to_service();
    r.fans.tick_at(t1 + RESUME_GRACE + Duration::from_secs(1), wall(70));
    assert!(r.chip.manual(1), "the held apply landed after the grace");
    assert!(header(&r.fans.status(), "pump_fan").override_reason.is_none());
    assert_under_control(&mut r);
}

#[test]
fn an_apply_while_suspended_is_held() {
    let t0 = Instant::now();
    let mut r = driven_rig(t0);
    r.fans.on_suspend();
    let before = r.chip.writes();
    r.fans.set_header_mode("pump_fan", FanMode::Fixed { percent: 60 }, t0 + Duration::from_secs(2)).unwrap();
    assert_eq!(r.chip.writes(), before, "no chip write while suspended");
    r.fans.on_resume(t0 + Duration::from_secs(3), "test");
    r.fans.tick_at(t0 + Duration::from_secs(3) + RESUME_GRACE, wall(10));
    assert!(r.chip.manual(1), "applied after the resume grace");
}

#[test]
fn a_real_persistent_failure_still_hands_back_and_stays_back_after_the_grace() {
    let t0 = Instant::now();
    let mut r = driven_rig(t0);
    r.fans.on_suspend();
    // The chip reset in the sleep (duty back at the BIOS value) and then ignores duty writes for good.
    r.chip.simulate_resume();
    r.chip.release_to_service();
    r.chip.set_drop_duty_writes(true);
    let t1 = t0 + Duration::from_secs(60);
    r.fans.on_resume(t1, "test");
    r.fans.set_header_mode("pump_fan", FanMode::Fixed { percent: 60 }, t1 + Duration::from_secs(1)).unwrap();

    // Inside the grace the loop leaves the chip alone.
    let in_grace = r.chip.writes();
    r.fans.tick_at(t1 + Duration::from_secs(2), wall(62));
    assert_eq!(r.chip.writes(), in_grace, "no write inside the grace");

    r.fans.tick_at(t1 + RESUME_GRACE + Duration::from_secs(1), wall(70));
    assert!(r.chip.writes() > in_grace, "the re-apply after the grace wrote to the chip");
    assert!(!r.chip.manual(1), "pump_fan stays on BIOS");
    assert!(!r.chip.manual(SYS_FAN1), "sys_fan1 stays on BIOS");
    let status = r.fans.status();
    assert!(header(&status, "pump_fan").override_reason.as_deref().is_some_and(|m| m.starts_with("write failed")));
    assert!(header(&status, "sys_fan1").override_reason.as_deref().is_some_and(|m| m.starts_with("write failed")));

    // Sticky: a later tick makes no further attempt, even if the chip recovers.
    r.chip.set_drop_duty_writes(false);
    let settled = r.chip.writes();
    r.fans.tick_at(t1 + RESUME_GRACE + Duration::from_secs(2), wall(71));
    r.fans.tick_at(t1 + RESUME_GRACE + Duration::from_secs(3), wall(72));
    assert_eq!(r.chip.writes(), settled, "no write after the handback");
    assert!(!r.chip.manual(1) && !r.chip.manual(SYS_FAN1));
}

#[test]
fn a_suspend_with_no_resume_event_ends_its_hold_instead_of_freezing_the_fans() {
    let t0 = Instant::now();
    let mut r = driven_rig(t0);
    r.fans.on_suspend();
    // The machine never slept, or the resume notification was lost: ticks keep coming, one a
    // second, with a steady wall clock. Firmware has the chip reset but does not hold it.
    r.chip.simulate_resume();
    r.chip.release_to_service();
    let mut held_until_cap = true;
    for s in 2..=(u64::from(SUSPEND_HOLD_CAP_TICKS) + RESUME_GRACE.as_secs() + 10) {
        r.fans.tick_at(t0 + Duration::from_secs(s), wall(s));
        if s <= u64::from(SUSPEND_HOLD_CAP_TICKS) / 2 {
            held_until_cap &= !r.chip.manual(SYS_FAN1);
        }
    }
    assert!(held_until_cap, "the hold is real before the cap");
    assert!(r.fans.take_resumed(), "the cap ended the hold through the resume path");
    assert_under_control(&mut r);
}

#[test]
fn a_wall_clock_gap_while_suspended_is_a_resume_with_no_event() {
    let t0 = Instant::now();
    let mut r = driven_rig(t0);
    r.fans.on_suspend();
    r.chip.simulate_resume();
    r.chip.release_to_service();
    // Slept, woke, and the resume event never arrived: the first tick sees an 8 h gap.
    r.fans.tick_at(t0 + Duration::from_secs(2), wall(8 * 3600));
    for s in 1..=RESUME_GRACE.as_secs() + 1 {
        r.fans.tick_at(t0 + Duration::from_secs(2 + s), wall(8 * 3600 + s));
    }
    assert_under_control(&mut r);
}

#[test]
fn the_grace_constant_is_what_decides_when_writes_resume() {
    let t0 = Instant::now();
    let mut r = driven_rig(t0);
    r.fans.on_suspend();
    // Firmware lets go of the controller 3 s after the wake, on the chip's own clock. Nothing in
    // the test releases it: only RESUME_GRACE decides whether the first write lands too early.
    let firmware_busy = Duration::from_secs(3);
    r.chip.set_clock(Duration::ZERO);
    r.chip.simulate_resume_for(firmware_busy);
    let t1 = t0 + Duration::from_secs(3600);
    r.fans.on_resume(t1, "test");
    for s in 1..=RESUME_GRACE.as_secs() + 1 {
        r.chip.set_clock(Duration::from_secs(s));
        r.fans.tick_at(t1 + Duration::from_secs(s), wall(5000 + s));
    }
    assert_under_control(&mut r);
}

#[test]
fn a_curve_sensor_that_is_slow_after_the_wake_gets_its_full_timeout() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    let curve = FanMode::Curve { source: TempSource::Cpu, points: vec![point(30.0, 20), point(70.0, 100)] };
    r.fans.set_header_mode("sys_fan1", curve, t0).unwrap();
    r.fans.tick_at(t0 + Duration::from_secs(1), wall(1));
    assert!(r.chip.manual(SYS_FAN1));

    // The wake, with `Instant` counting the sleep: the last good reading looks 8 h old, and the
    // sensor is down at the first write.
    r.fans.on_suspend();
    r.chip.simulate_resume();
    r.cpu.set(None);
    let t1 = t0 + Duration::from_secs(8 * 3600);
    r.fans.on_resume(t1, "test");
    r.chip.release_to_service();
    r.fans.tick_at(t1 + RESUME_GRACE + Duration::from_secs(1), wall(8 * 3600 + 6));
    assert!(header(&r.fans.status(), "sys_fan1").override_reason.is_none(), "no sensor-loss handback yet");

    r.cpu.set(Some(60.0));
    r.fans.tick_at(t1 + RESUME_GRACE + Duration::from_secs(2), wall(8 * 3600 + 7));
    assert!(r.chip.manual(SYS_FAN1), "the curve drives the header once the sensor is back");
}

#[test]
fn applying_the_profile_again_keeps_the_held_duty_of_a_curve_that_did_not_change() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.cpu.set(Some(70.0));
    r.fans.set_header_mode("sys_fan1", quiet_curve(), t0).unwrap();
    let peak = tick_at_temp(&mut r, t0, 1, 70.0);
    // 62 C is within the drop threshold of 70 C, so the held duty stays.
    assert_eq!(tick_at_temp(&mut r, t0, 2, 62.0), peak);
    // Another header changes; sys_fan1's curve is the same, so its hysteresis must survive.
    r.fans.set_header_mode("pump_fan", FanMode::Fixed { percent: 60 }, t0 + Duration::from_secs(3)).unwrap();
    r.fans.set_profile("Default", t0 + Duration::from_secs(3)).unwrap();
    assert_eq!(tick_at_temp(&mut r, t0, 4, 62.0), peak, "one apply dropped another header's held duty");
    // A changed curve does start afresh.
    let other = FanMode::Curve { source: TempSource::Cpu, points: vec![point(30.0, 20), point(50.0, 40), point(70.0, 60)] };
    r.fans.set_header_mode("sys_fan1", other, t0 + Duration::from_secs(5)).unwrap();
    // Fresh state answers the new curve at 62 C exactly: 52 %, raw 133. A kept hold would sit at 140.
    assert_eq!(tick_at_temp(&mut r, t0, 6, 62.0), 133, "a changed curve starts with no held duty");
}

#[test]
fn a_small_steady_fall_steps_down_only_after_the_hold() {
    // 66 C after a 70 C peak is 4 C lower: under the drop threshold, so only the hold can lower the
    // duty. The Quiet curve asks for 65 % at 66 C, 5 % under the held 70 %.
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.cpu.set(Some(70.0));
    r.fans.set_header_mode("sys_fan1", quiet_curve(), t0).unwrap();
    let peak = tick_at_temp(&mut r, t0, 1, 70.0);
    let mut duty = peak;
    for s in 2..=30 {
        duty = tick_at_temp(&mut r, t0, s, 66.0);
    }
    assert_eq!(duty, peak, "inside the hold the duty stays");
    for s in 31..=90 {
        duty = tick_at_temp(&mut r, t0, s, 66.0);
    }
    assert!(duty < peak, "after the hold the duty steps down: {peak} -> {duty}");
}

// ---- Issue #17 follow-up: the hot floor must latch (engage instantly, release after the hold). ----

/// One tick a second at `temp`, returns the cpu_fan duty register after the tick.
fn tick_cpu_at_temp(r: &mut Rig, t0: Instant, second: u64, temp: f32) -> u8 {
    r.cpu.set(Some(temp));
    r.fans.tick(t0 + Duration::from_secs(second));
    r.chip.duty_raw(CPU_FAN)
}

/// A curve whose lowest point clears the cpu_fan floor of 30 %.
fn cpu_curve() -> FanMode {
    FanMode::Curve {
        source: TempSource::Cpu,
        points: vec![point(30.0, 30), point(50.0, 44), point(70.0, 70)],
    }
}

#[test]
fn a_cpu_temp_alternating_49_and_51_gives_a_steady_duty() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.cpu.set(Some(49.0));
    r.fans.set_header_mode("cpu_fan", cpu_curve(), t0).unwrap();
    let mut last = r.chip.duty_raw(CPU_FAN);
    let mut changes = 0;
    for s in 1..=300 {
        let duty = tick_cpu_at_temp(&mut r, t0, s, if s % 2 == 0 { 49.0 } else { 51.0 });
        if duty != last {
            changes += 1;
            last = duty;
        }
    }
    assert!(changes <= 2, "the duty changed {changes} times in 300 s");
}

#[test]
fn a_spike_train_on_cpu_fan_does_not_staircase() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.cpu.set(Some(39.0));
    r.fans.set_header_mode("cpu_fan", cpu_curve(), t0).unwrap();
    // The logged sequence from issue #17 (23:26:56-23:27:40). Rises follow the temperature at
    // once (that is the safe direction); a staircase is the duty stepping DOWN again and again
    // inside the hold. At most one fall over the whole train.
    let mut duties = vec![tick_cpu_at_temp(&mut r, t0, 1, 39.0)];
    for (i, &temp) in [60.0f32, 66.0, 60.0, 50.0, 42.0, 52.0, 62.0, 65.0, 57.0, 50.0, 41.0].iter().enumerate() {
        duties.push(tick_cpu_at_temp(&mut r, t0, (i + 2) as u64, temp));
    }
    let falls = duties.windows(2).filter(|w| w[1] < w[0]).count();
    assert!(falls <= 1, "the duty fell {falls} times over the spike train: {duties:?}");
}

#[test]
fn a_step_from_40_to_51_raises_cpu_fan_to_the_hot_floor_on_the_same_tick() {
    let t0 = Instant::now();
    // Issue #130: at a user-set 50 °C CPU line (see the note above).
    let config = FansFile { hot_limits: HotLimits { cpu_c: Some(50.0), gpu_c: None, board_c: None }, ..Default::default() };
    let mut r = rig(config, t0);
    r.cpu.set(Some(40.0));
    r.fans.set_header_mode("cpu_fan", cpu_curve(), t0).unwrap();
    for s in 1..=3 {
        tick_cpu_at_temp(&mut r, t0, s, 40.0);
    }
    let before = r.chip.duty_raw(CPU_FAN);
    assert!(before < 128, "40 C is below the hot floor: {before}");
    let after = tick_cpu_at_temp(&mut r, t0, 4, 51.0);
    // Issue #297: the floor still engages on the same tick, and the wind-up's first step lands
    // with it: one point from the minimum rise plus one per degree over the aim (two here), so
    // 50 % + 3 = 53 %, raw 135.
    assert_eq!(after, 135, "51 C engages the 50 % hot floor and the first wind-up step on the same tick: {before} -> {after}");
}

#[test]
fn the_hot_floor_releases_after_a_hold_continuously_below_50() {
    let t0 = Instant::now();
    // Issue #130: at a user-set 50 °C CPU line (see the note above).
    let config = FansFile { hot_limits: HotLimits { cpu_c: Some(50.0), gpu_c: None, board_c: None }, ..Default::default() };
    let mut r = rig(config, t0);
    r.cpu.set(Some(51.0));
    r.fans.set_header_mode("cpu_fan", cpu_curve(), t0).unwrap();
    for s in 1..=3 {
        tick_cpu_at_temp(&mut r, t0, s, 51.0);
    }
    assert_eq!(r.chip.duty_raw(CPU_FAN), 150, "the floor is engaged at 51 C, with the boost at 9 points (59 %)");
    let mut duty = 150;
    for s in 4..=20 {
        duty = tick_cpu_at_temp(&mut r, t0, s, 40.0);
    }
    assert_eq!(duty, 140, "16 s below 50 C the latched floor still holds (its 50 % plus 4.75 points of boost that have not decayed yet): {duty}");
    for s in 21..=70 {
        duty = tick_cpu_at_temp(&mut r, t0, s, 40.0);
    }
    assert!(duty < 128, "after 60 s below 50 C the floor released: {duty}");
}

#[test]
fn a_latched_hot_floor_never_caps_a_rising_curve() {
    // Review of PR #142: the latch must be a floor, not a cap. Latch at 51 C, then heat to
    // 85 C: the curve's 100 % must be written on that same tick. (Issue #130: at a user-set
    // 50 °C CPU line with a 9800X3D's 95 °C rated maximum, so the 90 °C ceiling stays above
    // the 85 °C top temperature and only the curve answers.)
    let t0 = Instant::now();
    let config = FansFile { hot_limits: HotLimits { cpu_c: Some(50.0), gpu_c: None, board_c: None }, ..Default::default() };
    let mut r = rig(config, t0);
    r.fans.set_cpu_brand(Some("AMD Ryzen 9 9800X3D 8-Core Processor"));
    let curve = FanMode::Curve {
        source: TempSource::Cpu,
        points: vec![point(30.0, 30), point(50.0, 44), point(85.0, 100)],
    };
    r.cpu.set(Some(51.0));
    r.fans.set_header_mode("cpu_fan", curve, t0).unwrap();
    for s in 1..=3 {
        tick_cpu_at_temp(&mut r, t0, s, 51.0);
    }
    assert_eq!(r.chip.duty_raw(CPU_FAN), 150, "latched at the 50 % hot floor at 51 C, with the boost at 9 points (59 %)");
    let duty = tick_cpu_at_temp(&mut r, t0, 4, 85.0);
    assert_eq!(duty, 255, "85 C takes the curve's 100 % on the same tick: {duty}");
}

#[test]
fn an_oscillating_hot_temperature_still_raises_the_curve_at_once() {
    // Review of PR #142: a temperature alternating 90/54 C must not hold the fan at a low duty.
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    let curve = FanMode::Curve {
        source: TempSource::Cpu,
        points: vec![point(30.0, 30), point(50.0, 44), point(90.0, 100)],
    };
    r.cpu.set(Some(40.0));
    r.fans.set_header_mode("cpu_fan", curve, t0).unwrap();
    tick_cpu_at_temp(&mut r, t0, 1, 40.0);
    let first_hot = tick_cpu_at_temp(&mut r, t0, 2, 90.0);
    assert_eq!(first_hot, 255, "the first 90 C tick takes 100 %: {first_hot}");
    for s in 3..=20 {
        let duty = tick_cpu_at_temp(&mut r, t0, s, if s % 2 == 0 { 90.0 } else { 54.0 });
        assert!(duty >= 128, "never below the hot floor while it oscillates hot: {duty} at {s} s");
    }
}

const MS7E56: &str = "PRO B850-P WIFI (MS-7E56)";

// ---- #1145: one header at a time ----

const LISTED_BOARD: &str = "MAG X870 TOMAHAWK WIFI (MS-7E51)";

fn passed(headers: &[&str]) -> Option<store::TestedBoard> {
    Some(store::TestedBoard {
        bios_version: crate::fakes::FAKE_BIOS.into(),
        map_version: MSI_ALT1_MAP.version,
        board: LISTED_BOARD.to_ascii_lowercase(),
        headers: headers.iter().map(|h| h.to_string()).collect(),
        app_version: "1".into(),
        at_ms: 1,
    })
}

fn every_header(mode: FanMode) -> FansFile {
    let mut file = FansFile::default();
    for id in ["cpu_fan", "pump_fan", "sys_fan1", "sys_fan2", "sys_fan3", "sys_fan4", "sys_fan5", "sys_fan6"] {
        file.profiles[0].headers.insert(id.into(), mode.clone());
    }
    file
}

struct Listed {
    _dir: TempDir,
    chip: FakeChip,
    cpu: FakeTemp,
    lock: FakeIsaLock,
    fans: FanController,
}

/// A listed board on which `headers` passed, not started yet.
fn listed_unstarted(headers: &[&str], file: FansFile) -> Listed {
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let cpu = FakeTemp::new(40.0);
    let lock = FakeIsaLock::default();
    let chip_box: Box<dyn FanChip> = Box::new(
        Nct6687::detect_at_with(chip.clone(), MSI_ALT1_MAP, crate::chip::SIO_PORT, Box::new(lock.clone())).unwrap(),
    );
    let temps = BTreeMap::from([(TempSource::Cpu, Box::new(cpu.clone()) as Box<dyn TempReader>)]);
    let mut fans = FanController::new(dir.path().to_path_buf(), Some(chip_box), None, temps, file);
    fans.set_board_product(Some(LISTED_BOARD.into()));
    fans.set_bios_version(Some(crate::fakes::FAKE_BIOS.into()));
    fans.set_tested_board(passed(headers));
    fans.set_state_trusted(true);
    Listed { _dir: dir, chip, cpu, lock, fans }
}

fn listed(headers: &[&str], file: FansFile, t0: Instant) -> Listed {
    let mut rig = listed_unstarted(headers, file);
    rig.fans.startup(t0);
    rig
}

fn secs(t0: Instant, s: u64) -> Instant {
    t0 + Duration::from_secs(s)
}

#[test]
fn a_listed_board_writes_only_its_tested_headers() {
    let t0 = Instant::now();
    let mut r = listed(&["sys_fan1"], every_header(FanMode::Fixed { percent: 50 }), t0);
    for s in 1..=70 {
        r.fans.tick(secs(t0, s));
    }
    assert!(r.chip.manual(SYS_FAN1) && r.chip.duty_raw(SYS_FAN1) == 128);
    r.fans.restore_all("service stop");
    assert!(!r.chip.manual(SYS_FAN1));
    for (reg, value) in r.chip.writes_log() {
        assert!(reg == 0x265 || is_restore_reg(reg), "wrote {reg:#x}");
        assert!(reg != SYS_MODE_REG || value & !0x80 == 0, "another header's manual bit: {value:#x}");
        assert!(reg != MODE_REG, "cpu_fan and pump_fan are not this run's to touch");
    }
}

#[test]
fn a_listed_board_says_why_each_header_stays_with_the_bios() {
    let t0 = Instant::now();
    let mut r = listed(&["sys_fan1"], FansFile::default(), t0);
    let status = r.fans.status();
    assert!(!status.read_only);
    assert_eq!(header(&status, "sys_fan1").override_reason, None);
    assert_eq!(header(&status, "cpu_fan").override_reason.as_deref(), Some(canvas_proto::fans::DID_NOT_PASS_REASON));
    r.fans.set_tested_board(None);
    let status = r.fans.status();
    assert!(status.read_only);
    assert_eq!(header(&status, "cpu_fan").override_reason.as_deref(), Some(canvas_proto::fans::RUN_TEST_REASON));
}

#[test]
fn fixed_mode_on_a_listed_board_with_no_cpu_temperature_is_handed_back() {
    let t0 = Instant::now();
    let mut r = listed(&["sys_fan1"], every_header(FanMode::Fixed { percent: 50 }), t0);
    r.fans.tick(secs(t0, 1));
    r.cpu.set(None);
    r.fans.tick(secs(t0, 2));
    r.fans.tick(secs(t0, 3));
    assert!(r.chip.manual(SYS_FAN1), "within the timeout");
    r.fans.tick(secs(t0, 4));
    assert!(!r.chip.manual(SYS_FAN1));
    let h = header_status(&mut r.fans, "sys_fan1");
    assert_eq!(h.override_reason.as_deref(), Some(canvas_proto::fans::NO_CPU_REASON));
}

#[test]
fn fixed_mode_on_a_listed_board_with_no_cpu_temperature_is_refused_at_engage() {
    let t0 = Instant::now();
    let mut r = listed_unstarted(&["sys_fan1"], every_header(FanMode::Fixed { percent: 50 }));
    r.cpu.set(None);
    r.fans.startup(t0);
    for s in 1..=5 {
        r.fans.tick(secs(t0, s));
    }
    assert!(!r.chip.manual(SYS_FAN1) && !r.chip.written_regs().contains(&0x265), "{:?}", r.chip.writes_log());
    let h = header_status(&mut r.fans, "sys_fan1");
    assert_eq!(h.override_reason.as_deref(), Some(canvas_proto::fans::NO_CPU_REASON));
    r.cpu.set(Some(40.0));
    r.fans.tick(secs(t0, 6));
    assert!(r.chip.manual(SYS_FAN1) && r.chip.duty_raw(SYS_FAN1) == 128, "taken once it can be read");
}

#[test]
fn the_owner_board_keeps_a_fixed_duty_when_the_reading_is_lost() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    r.cpu.set(None);
    for s in 1..=20 {
        r.fans.tick(secs(t0, s));
    }
    assert!(r.chip.manual(SYS_FAN1) && r.chip.duty_raw(SYS_FAN1) == 128);
}

/// A duty register nobody has watched on this board may hold anything, so a listed board's
/// header is never manual while it waits for a curve's first reading.
#[test]
fn a_listed_board_takes_a_curve_header_only_with_its_first_duty() {
    for source in [TempSource::Cpu, TempSource::Board("board_temp0".into())] {
        let t0 = Instant::now();
        let curve = FanMode::Curve { source: source.clone(), points: vec![point(30.0, 40), point(80.0, 100)] };
        let mut r = listed_unstarted(&["sys_fan1"], every_header(curve));
        r.chip.set_board_temp(0, 55.0);
        r.fans.startup(t0);
        assert!(r.chip.manual(SYS_FAN1), "{source:?}");
        assert!(r.chip.written_regs().contains(&0x265), "{source:?}: the duty came with the takeover");
    }
}

/// #924 and #1145: the readback takes its own short turns, so another program is not kept
/// waiting for as long as a duty takes to settle.
#[test]
fn the_turn_is_given_back_once_the_first_duty_is_written() {
    let t0 = Instant::now();
    let mut r = listed_unstarted(&["sys_fan1"], FansFile::default());
    r.fans.startup(t0);
    let chip = r.chip.clone();
    let at_release = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = std::sync::Arc::clone(&at_release);
    r.lock.other_takes_it_when(move || {
        if chip.duty_raw(SYS_FAN1) == 128 {
            seen.lock().unwrap().push(chip.duty_reads(SYS_FAN1));
        }
        false
    });
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    // The one read is the takeover's own, saving what the BIOS had.
    assert_eq!(at_release.lock().unwrap().first(), Some(&1), "given back before the duty was read back");
}

/// Graphics fans follow the motherboard's: none until one header may be written.
#[test]
fn graphics_fans_wait_until_a_motherboard_header_may_be_written() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = crate::fakes::FakeGpuFans::new(1);
    let board = FakeChip::new(MSI_ALT1_MAP);
    let chip = crate::gpu_fans::CompositeChip::new(
        Some(Box::new(Nct6687::detect(board, MSI_ALT1_MAP).unwrap())),
        Some(Box::new(gpu)),
    );
    let mut fans = FanController::new(dir.path().to_path_buf(), Some(Box::new(chip)), None, BTreeMap::new(), FansFile::default());
    fans.set_board_product(Some(LISTED_BOARD.into()));
    fans.set_bios_version(Some(crate::fakes::FAKE_BIOS.into()));
    let gpu_channel = 9;
    assert!(!fans.may_write(gpu_channel));
    assert_eq!(header_status(&mut fans, "gpu_fan1").override_reason.as_deref(), Some(crate::fans::GPU_WAITS_REASON));
    fans.set_tested_board(passed(&["sys_fan1"]));
    assert!(fans.may_write(gpu_channel));
}

fn board_controller(dir: &tempfile::TempDir, chip: &FakeChip, cpu: &FakeTemp, config: FansFile, now: Instant, board: Option<&str>) -> FanController {
    let chip_box: Box<dyn FanChip> = Box::new(Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap());
    let temps: BTreeMap<TempSource, Box<dyn TempReader>> =
        BTreeMap::from([(TempSource::Cpu, Box::new(cpu.clone()) as Box<dyn TempReader>)]);
    let mut fans = FanController::new(dir.path().to_path_buf(), Some(chip_box), None, temps, config);
    fans.set_board_product(board.map(str::to_string));
    fans.set_bios_version(Some(crate::fakes::FAKE_BIOS.into()));
    fans.startup(now);
    fans
}

#[test]
fn ms7e56_sys_fan5_and_6_are_unavailable_and_refuse_writes_without_a_chip_write() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let cpu = FakeTemp::new(40.0);
    let mut fans = board_controller(&dir, &chip, &cpu, FansFile::default(), t0, Some(MS7E56));
    // The issue's real symptom: the read register of an unrouted channel stays at 0.
    chip.set_stuck_zero_duty(6, true);
    chip.set_stuck_zero_duty(7, true);
    let status = fans.status();
    for id in ["sys_fan5", "sys_fan6"] {
        let h = header(&status, id);
        assert!(!h.available, "{id} reports available");
        assert!(h.on_bios, "{id} stays on BIOS");
        assert_eq!(h.override_reason, None, "{id} carries no other reason");
    }
    for id in ["cpu_fan", "sys_fan1", "sys_fan3"] {
        assert!(header(&status, id).available, "{id} reports available");
    }
    let writes_before = chip.writes();
    let err = fans.set_header_mode("sys_fan5", FanMode::Fixed { percent: 45 }, t0).unwrap_err();
    assert!(matches!(err, FanError::Unavailable(_)), "set_header_mode on an absent header is Unavailable: {err}");
    assert_eq!(chip.writes(), writes_before, "a refused write writes nothing");
}

#[test]
fn ms7e56_profile_apply_skips_the_absent_headers_and_drives_the_rest() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let cpu = FakeTemp::new(40.0);
    let mut profile = FansFile::default().profiles[0].clone();
    profile.headers.insert("cpu_fan".into(), FanMode::Fixed { percent: 50 });
    profile.headers.insert("sys_fan5".into(), FanMode::Fixed { percent: 50 });
    profile.headers.insert("sys_fan6".into(), FanMode::Fixed { percent: 50 });
    let config = FansFile { profiles: vec![profile], ..Default::default() };
    let mut fans = board_controller(&dir, &chip, &cpu, config, t0, Some(MS7E56));
    fans.apply_profile(t0);
    assert!(chip.manual(CPU_FAN), "cpu_fan was driven");
    assert!(!chip.manual(6), "sys_fan5 was skipped");
    assert!(!chip.manual(7), "sys_fan6 was skipped");
    assert!(!chip.written_regs().contains(&0x261), "no write to the sys_fan5 duty register");
    assert!(!chip.written_regs().contains(&0x260), "no write to the sys_fan6 duty register");
}

#[test]
fn an_unknown_board_reports_every_header_available() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let cpu = FakeTemp::new(40.0);
    let mut fans = board_controller(&dir, &chip, &cpu, FansFile::default(), t0, Some("Some other board"));
    let status = fans.status();
    assert!(status.headers.iter().all(|h| h.available), "every header is available on an unknown board");
    let writes_before = chip.writes();
    fans.set_header_mode("sys_fan5", FanMode::Fixed { percent: 45 }, t0).unwrap();
    assert_eq!(chip.writes(), writes_before, "#1145: an unlisted board is never written");
}

#[test]
fn the_header_override_shows_sys_fan5_anyway_and_hides_sys_fan3() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let cpu = FakeTemp::new(40.0);
    let mut fans = board_controller(&dir, &chip, &cpu, FansFile::default(), t0, Some(MS7E56));
    fans.set_header_override("sys_fan5", true).unwrap();
    fans.set_header_override("sys_fan3", false).unwrap();
    let status = fans.status();
    assert!(header(&status, "sys_fan5").available, "show anyway makes sys_fan5 available again");
    assert!(!header(&status, "sys_fan6").available, "sys_fan6 stays absent");
    assert!(!header(&status, "sys_fan3").available, "not on my board hides sys_fan3");
    fans.set_header_mode("sys_fan5", FanMode::Fixed { percent: 45 }, t0).unwrap();
    assert!(chip.manual(6), "an overridden-available header drives again");
    let err = fans.set_header_mode("sys_fan3", FanMode::Fixed { percent: 45 }, t0).unwrap_err();
    assert!(matches!(err, FanError::Unavailable(_)), "a hidden header refuses: {err}");
    assert!(!chip.manual(CPU_FAN + 4), "the hidden header was never taken manual");
    // Overrides persist in chip.toml.
    let saved = store::load_chip_state(&paths::chip_path(dir.path())).unwrap();
    assert_eq!(saved.header_overrides.get("sys_fan5"), Some(&true));
    assert_eq!(saved.header_overrides.get("sys_fan3"), Some(&false));
}

#[test]
fn a_stuck_zero_header_is_left_alone_on_an_unknown_board_and_on_ms7e56() {
    // The #128 symptom on the fakes: the unrouted channel's read register stays at 0. An unknown
    // board is never written (#1145); on MS-7E56 the table marks the header absent.
    let t0 = Instant::now();
    for (board, refused) in [("Some other board", false), (MS7E56, true)] {
        let dir = tempfile::tempdir().unwrap();
        let chip = FakeChip::new(MSI_ALT1_MAP);
        let cpu = FakeTemp::new(40.0);
        let mut fans = board_controller(&dir, &chip, &cpu, FansFile::default(), t0, Some(board));
        chip.set_stuck_zero_duty(6, true);
        let writes_before = chip.writes();
        assert_eq!(fans.set_header_mode("sys_fan5", FanMode::Fixed { percent: 39 }, t0).is_err(), refused);
        let reason = header(&fans.status(), "sys_fan5").override_reason.clone();
        assert!(!reason.unwrap_or_default().starts_with("write failed:"), "{board}: no write, so no failure");
        assert_eq!(chip.writes(), writes_before, "{board}: nothing written");
    }
}

#[test]
fn issue146_clearing_a_shown_anyway_header_on_a_board_hidden_header_releases_it_to_bios() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let cpu = FakeTemp::new(40.0);
    let mut fans = board_controller(&dir, &chip, &cpu, FansFile::default(), t0, Some(MS7E56));
    // MS-7E56 hides sys_fan5; show anyway, then give it a mode so it is manual.
    fans.set_header_override("sys_fan5", true).unwrap();
    fans.set_header_mode("sys_fan5", FanMode::Fixed { percent: 50 }, t0).unwrap();
    assert!(chip.manual(6), "sys_fan5 is manual after the mode is set");
    let saved = store::load_bios_state(&paths::bios_state_path(dir.path())).unwrap();
    assert!(saved.headers.contains_key("sys_fan5"), "bios-state.json names sys_fan5 while it is manual");
    fans.clear_header_override("sys_fan5", t0).unwrap();
    fans.tick(t0 + Duration::from_secs(1));
    assert!(!chip.manual(6), "clearing to a board-hidden header releases it to BIOS");
    let saved = store::load_bios_state(&paths::bios_state_path(dir.path())).unwrap();
    assert!(!saved.headers.contains_key("sys_fan5"), "bios-state.json no longer names sys_fan5");
}

#[test]
fn issue146_clearing_not_on_my_board_resumes_the_profile_mode() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let cpu = FakeTemp::new(40.0);
    let mut fans = board_controller(&dir, &chip, &cpu, FansFile::default(), t0, Some(MS7E56));
    fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    assert!(chip.manual(SYS_FAN1), "sys_fan1 is running Fixed 50%");
    fans.set_header_override("sys_fan1", false).unwrap();
    assert!(!chip.manual(SYS_FAN1), "not on my board releases sys_fan1");
    fans.clear_header_override("sys_fan1", t0).unwrap();
    assert!(chip.manual(SYS_FAN1), "clearing resumes the profile mode: sys_fan1 is manual again");
    assert_eq!(header(&fans.status(), "sys_fan1").pwm_percent, Some(50), "sys_fan1 drives Fixed 50% again");
}

#[test]
fn issue146_a_shown_anyway_header_gets_the_safety_ceiling() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let cpu = FakeTemp::new(40.0);
    let mut fans = board_controller(&dir, &chip, &cpu, FansFile::default(), t0, Some(MS7E56));
    cpu.set(Some(90.0));
    fans.tick(t0);
    fans.set_header_override("sys_fan5", true).unwrap();
    fans.set_header_mode("sys_fan5", FanMode::Fixed { percent: 50 }, t0).unwrap();
    assert_eq!(chip.duty_raw(6), 255, "90 C is above the ceiling: the shown-anyway header runs at 100%");
    assert_eq!(header(&fans.status(), "sys_fan5").pwm_percent, Some(100));
}

#[test]
fn issue146_a_failed_save_on_set_false_changes_nothing() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let cpu = FakeTemp::new(40.0);
    let mut fans = board_controller(&dir, &chip, &cpu, FansFile::default(), t0, Some(MS7E56));
    fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    assert!(chip.manual(SYS_FAN1));
    std::fs::create_dir(paths::chip_path(dir.path())).unwrap();
    let writes_before = chip.writes();
    let err = fans.set_header_override("sys_fan1", false).unwrap_err();
    assert!(matches!(err, FanError::Store(_)), "the save failure is the error: {err}");
    assert_eq!(chip.writes(), writes_before, "a failed save writes nothing to the chip");
    assert!(chip.manual(SYS_FAN1), "the header is still manual: the release never ran");
    assert!(fans.header_available("sys_fan1"), "the in-memory word is unchanged after a failed save");
    assert_eq!(header(&fans.status(), "sys_fan1").override_available, None, "no word is in memory");
}

#[test]
fn issue627_a_refused_fans_write_keeps_the_file_and_reports_a_store_error() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    let why = "fans.toml is unreadable and could not be copied aside".to_string();
    r.fans.refuse_fans_writes(why.clone());
    let err = r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap_err();
    assert!(matches!(err, FanError::Store(_)), "the refused save is the error: {err}");
    assert!(err.to_string().contains("fans.toml"), "the error names the file: {err}");
    assert!(!paths::fans_path(r.dir.path()).exists(), "a refused write creates nothing");
}

#[test]
fn issue627_a_refused_chip_write_keeps_chip_toml_and_changes_nothing() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.fans.refuse_chip_writes("chip.toml is unreadable and could not be copied aside".into());
    let err = r.fans.set_header_override("sys_fan1", false).unwrap_err();
    assert!(matches!(err, FanError::Store(_)), "the refused save is the error: {err}");
    assert!(err.to_string().contains("chip.toml"), "the error names the file: {err}");
    assert!(!paths::chip_path(r.dir.path()).exists(), "a refused write creates nothing");
    assert!(r.fans.header_available("sys_fan1"), "the in-memory word is unchanged");
}

#[test]
fn issue146_a_failed_save_on_clear_changes_nothing() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let cpu = FakeTemp::new(40.0);
    let mut fans = board_controller(&dir, &chip, &cpu, FansFile::default(), t0, Some(MS7E56));
    fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    fans.set_header_override("sys_fan1", false).unwrap();
    assert!(!chip.manual(SYS_FAN1));
    std::fs::remove_file(paths::chip_path(dir.path())).unwrap();
    std::fs::create_dir(paths::chip_path(dir.path())).unwrap();
    let writes_before = chip.writes();
    let err = fans.clear_header_override("sys_fan1", t0).unwrap_err();
    assert!(matches!(err, FanError::Store(_)), "the save failure is the error: {err}");
    assert_eq!(chip.writes(), writes_before, "a failed save writes nothing to the chip");
    assert!(!fans.header_available("sys_fan1"), "the in-memory word is unchanged after a failed clear");
    assert_eq!(header(&fans.status(), "sys_fan1").override_available, Some(false), "the word is still in memory");
}

#[test]
fn issue146_with_no_chip_every_header_is_refused() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let cpu = FakeTemp::new(40.0);
    let temps: BTreeMap<TempSource, Box<dyn TempReader>> =
        BTreeMap::from([(TempSource::Cpu, Box::new(cpu.clone()) as Box<dyn TempReader>)]);
    let mut fans = FanController::new(dir.path().to_path_buf(), None, None, temps, FansFile::default());
    fans.startup(t0);
    for available in [Some(false), Some(true)] {
        let err = match available {
            Some(v) => fans.set_header_override("sys_fan1", v).unwrap_err(),
            None => fans.clear_header_override("sys_fan1", t0).unwrap_err(),
        };
        assert!(matches!(err, FanError::Validation(_)), "no chip: every header is refused: {err}");
        assert!(err.to_string().contains("sys_fan1"), "the error names the header: {err}");
    }
    let err = fans.clear_header_override("sys_fan1", t0).unwrap_err();
    assert!(matches!(err, FanError::Validation(_)), "clear with no chip is refused: {err}");
    assert!(err.to_string().contains("sys_fan1"), "the error names the header: {err}");
}

#[test]
fn reconfirming_the_channel_map_keeps_the_header_overrides() {
    let mut old = store::ChipState::confirmed("msi_alt1");
    old.header_overrides.insert("sys_fan5".into(), true);
    old.header_overrides.insert("sys_fan3".into(), false);
    let state = crate::app::confirmed_state(Some(old), "msi_alt1");
    assert_eq!(state.confirmed_map.as_deref(), Some("msi_alt1"));
    assert_eq!(state.header_overrides.get("sys_fan5"), Some(&true));
    assert_eq!(state.header_overrides.get("sys_fan3"), Some(&false));
    assert!(crate::app::confirmed_state(None, "msi_alt1").header_overrides.is_empty());
}

// ---- Issue #130: movable hot limits and the fixed safety ceiling ----

use canvas_proto::fans::{HotKind, HotLimits};

fn hot_of(r: &mut Rig, kind: HotKind) -> canvas_proto::fans::HotLimitStatus {
    let status = r.fans.status();
    status
        .hot
        .iter()
        .find(|s| s.kind == kind)
        .copied()
        .expect("status reports a hot line for every kind")
}

#[test]
fn issue130_cpu_at_60_with_the_automatic_74_has_no_hot_floor() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.cpu.set(Some(60.0));
    r.fans.tick(t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 20 }, t0).unwrap();
    let status = r.fans.status();
    let h = header(&status, "sys_fan1");
    assert_eq!(h.pwm_percent, Some(20), "60 C is below the 74 C automatic line: nothing raises the duty");
    assert_eq!(h.override_reason, None, "no override is said: the hot latched floor (latch) must stay off");
}

#[test]
fn issue130_a_user_limit_of_55_engages_at_55_and_not_at_52() {
    let t0 = Instant::now();
    let config = FansFile { hot_limits: HotLimits { cpu_c: Some(55.0), gpu_c: None, board_c: None }, ..Default::default() };
    let mut r = rig(config, t0);
    r.cpu.set(Some(52.0));
    r.fans.tick(t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 20 }, t0).unwrap();
    let status = r.fans.status();
    assert_eq!(header(&status, "sys_fan1").pwm_percent, Some(20), "52 C is below the user line of 55 C: no floor");
    assert_eq!(header(&status, "sys_fan1").override_reason, None);

    r.cpu.set(Some(56.0));
    r.fans.tick(t0 + Duration::from_secs(1));
    let status = r.fans.status();
    assert_eq!(header(&status, "sys_fan1").pwm_percent, Some(38), "56 C is at the user line: the hot floor applies, plus the wind-up's first three points");
    assert_eq!(header(&status, "sys_fan1").override_reason.as_deref(), Some("holding CPU under 55 °C"));
}

#[test]
fn issue130_the_safety_ceiling_takes_100_and_releases_after_the_hold() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.cpu.set(Some(84.0));
    r.fans.tick(t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 40 }, t0).unwrap();
    let status = r.fans.status();
    let h = header(&status, "sys_fan1");
    assert_eq!(h.pwm_percent, Some(100), "84 C is the 7800X3D ceiling: the safety ceiling (rule) writes 100 %");
    assert!(
        h.override_reason.as_deref().unwrap_or_default().starts_with("at the safety ceiling"),
        "the ceiling is said out loud: {:?}",
        h.override_reason
    );

    // The release carries the same hold-time rule as the hot latch (CURS hold).
    r.cpu.set(Some(60.0));
    for s in 1..=65 {
        r.fans.tick(t0 + Duration::from_secs(s));
    }
    let status = r.fans.status();
    let h = header(&status, "sys_fan1");
    assert_eq!(h.pwm_percent, Some(40), "after the hold below the ceiling the Fixed duty returns: {:?}", h.pwm_percent);
    assert!(h.override_reason.is_none(), "the ceiling reason clears with the latch: {:?}", h.override_reason);
}

#[test]
fn issue130_a_board_curve_still_reads_its_own_board_line() {
    let t0 = Instant::now();
    // Board at 55 C with a user board line of 60 C: no floor, where the old 50 C would have engaged one.
    let config = FansFile { hot_limits: HotLimits { cpu_c: None, gpu_c: None, board_c: Some(60.0) }, ..Default::default() };
    let mut r = rig(config, t0);
    r.chip.set_board_temp(0, 55.0);
    r.fans.tick(t0);
    let flat = FanMode::Curve {
        source: TempSource::Board("board_temp0".into()),
        points: vec![point(30.0, 20), point(70.0, 20)],
    };
    r.fans.set_header_mode("sys_fan1", flat, t0).unwrap();
    let status = r.fans.status();
    assert_eq!(header(&status, "sys_fan1").pwm_percent, Some(20), "55 C is below the board user line of 60 C: no floor");
    assert_eq!(header(&status, "sys_fan1").override_reason, None);
}

#[test]
fn issue130_board_sensors_keep_the_50_degree_line_by_default() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.chip.set_board_temp(0, 55.0);
    r.fans.tick(t0);
    let flat = FanMode::Curve {
        source: TempSource::Board("board_temp0".into()),
        points: vec![point(30.0, 20), point(70.0, 20)],
    };
    r.fans.set_header_mode("sys_fan1", flat, t0).unwrap();
    let status = r.fans.status();
    assert_eq!(header(&status, "sys_fan1").pwm_percent, Some(42), "the board automatic line stays 50 C: the hot floor applies at 55 C, plus the wind-up's first seven points");
    let board = hot_of(&mut r, HotKind::Board);
    assert_eq!(board.limit_c, 50.0);
    assert_eq!(board.ceiling_c, 90.0);
}

// ---- Issue #297: the hot hold must not swing the fans between the curve and 100 %. ----

#[test]
fn issue297_the_hot_hold_state_is_logged_with_the_reading_and_rate_limited() {
    // The issue's log had no temperature on the hot-hold lines, so the cause could not be
    // read off a real run. Every change now names the reading, the line, the error, whether
    // the hold is engaged, the boost and the duty asked -- and at most one line per 5 s.
    let t0 = Instant::now();
    let mut config = FansFile { hot_limits: HotLimits { cpu_c: Some(50.0), ..Default::default() }, ..Default::default() };
    config.profiles[0].headers.insert("cpu_fan".into(), cpu_curve());
    let (_, text) = crate::test_logs::captured(|| {
        let mut r = rig(config, t0);
        // Eight seconds hot, eight cool, over four minutes: the duty moves most ticks, so a
        // line per tick would print about 240.
        for s in 1..=240 {
            let temp = if (s / 8) % 2 == 0 { 55.0 } else { 45.0 };
            tick_cpu_at_temp(&mut r, t0, s, temp);
        }
        // A long cool-down releases the hold, and the release is a line too (the boost decays
        // at a quarter point a second, so this takes a few hundred seconds of fake clock).
        for s in 241..=800 {
            tick_cpu_at_temp(&mut r, t0, s, 40.0);
        }
    });
    let lines = text.matches("hot hold state").count();
    assert!(lines > 0, "the hold never said anything: {text}");
    assert!(lines <= 161, "{lines} hot-hold lines over 800 s: the 5 s rate limit did not hold");
    assert!(text.contains("celsius=Some("), "the line names the reading: {text}");
    assert!(text.contains("limit_c=50.0"), "the line names the line in force: {text}");
    assert!(text.contains("engaged") && text.contains("released"), "both states are named: {text}");
    assert!(text.contains("asked="), "the line names the duty asked: {text}");
}

// ---- Issue #255: "Don't exceed" is a closed loop, not a flat floor. ----


/// The duty the chip reports for `ch`, in percent (the driver's own readback conversion).
fn duty_percent(r: &Rig, ch: usize) -> u8 {
    ((u32::from(r.chip.duty_raw(ch)) * 100 + 127) / 255) as u8
}

/// A flat 50 % CPU curve, so only the hot-limit boost moves the duty.
fn flat_fifty_curve() -> FanMode {
    FanMode::Curve { source: TempSource::Cpu, points: vec![point(30.0, 50), point(70.0, 50)] }
}

#[test]
fn issue255_a_curve_above_the_hot_limit_speeds_up_to_full_speed() {
    // Issue #255: a curve sitting at 50 % with the reference held at 70 C and a 50 C line
    // climbs tick over tick and reaches 100 %.
    let t0 = Instant::now();
    let config = FansFile { hot_limits: HotLimits { cpu_c: Some(50.0), gpu_c: None, board_c: None }, ..Default::default() };
    let mut r = rig(config, t0);
    r.cpu.set(Some(40.0));
    r.fans.set_header_mode("cpu_fan", flat_fifty_curve(), t0).unwrap();
    for s in 1..=3 {
        tick_cpu_at_temp(&mut r, t0, s, 40.0);
    }
    let mut last = duty_percent(&r, CPU_FAN);
    assert!(last < 100, "40 C is below the line: {last}%");
    let mut duties = Vec::new();
    for s in 4..=10 {
        r.cpu.set(Some(70.0));
        r.fans.tick(t0 + Duration::from_secs(s));
        let duty = duty_percent(&r, CPU_FAN);
        if last < 100 {
            assert!(duty > last, "the duty did not rise on tick {s}: {duties:?} then {duty}%");
        }
        last = duty;
        duties.push(duty);
    }
    assert_eq!(*duties.last().unwrap(), 100, "the boost reaches full speed within 10 ticks: {duties:?}");
}

#[test]
fn issue297_one_degree_over_the_line_answers_at_once_and_winds_up_like_main() {
    // Issue #255's rule was "at least one point a tick for ever", which is the surge #297 reports.
    // Pass 1 of this PR answered a reading one degree over the line proportionally and stopped at
    // 70 %; pass 2 holds the fan to safety first: a reading *over* the line must keep rising at
    // least as fast as #255's `max(1, degrees over)` a second, so it starts at once, at the aim's
    // rise (three points a second here), and winds up. The smoothing is only for readings at or
    // under the line.
    let t0 = Instant::now();
    let config = FansFile { hot_limits: HotLimits { cpu_c: Some(50.0), gpu_c: None, board_c: None }, ..Default::default() };
    let mut r = rig(config, t0);
    r.cpu.set(Some(40.0));
    r.fans.set_header_mode("cpu_fan", flat_fifty_curve(), t0).unwrap();
    for s in 1..=3 {
        tick_cpu_at_temp(&mut r, t0, s, 40.0);
    }
    let mut last = duty_percent(&r, CPU_FAN);
    assert_eq!(last, 50, "40 C under the line leaves the curve's 50 %");
    let mut duties = Vec::new();
    for s in 4..=13 {
        let duty = tick_cpu_at_temp(&mut r, t0, s, 51.0);
        let duty = ((u32::from(duty) * 100 + 127) / 255) as u8;
        assert!(duty > last, "51 C rose only {last} -> {duty} at tick {s}: the answer must start at once");
        assert!(duty - last <= 3, "51 C stepped {last} -> {duty} at tick {s}: three points a second is the rise");
        last = duty;
        duties.push(duty);
    }
    for s in 14..=25 {
        last = ((u32::from(tick_cpu_at_temp(&mut r, t0, s, 51.0)) * 100 + 127) / 255) as u8;
        duties.push(last);
    }
    assert_eq!(last, 100, "one degree over the line winds up to full speed, as #255 did: {duties:?}");
}

#[test]
fn issue255_the_boost_decays_below_the_deadband_and_holds_inside_it() {
    let t0 = Instant::now();
    let config = FansFile { hot_limits: HotLimits { cpu_c: Some(50.0), gpu_c: None, board_c: None }, ..Default::default() };
    let mut r = rig(config, t0);
    r.cpu.set(Some(40.0));
    r.fans.set_header_mode("cpu_fan", flat_fifty_curve(), t0).unwrap();
    for s in 1..=3 {
        tick_cpu_at_temp(&mut r, t0, s, 60.0);
    }
    let hot = duty_percent(&r, CPU_FAN);
    assert!(hot > 50, "60 C raised the duty: {hot}%");
    // Inside the deadband (49 C, one degree below the 50 C line) the boost holds.
    let mut held = Vec::new();
    for s in 4..=8 {
        tick_cpu_at_temp(&mut r, t0, s, 49.0);
        held.push(duty_percent(&r, CPU_FAN));
    }
    assert!(held.iter().all(|&d| d == hot), "the deadband held the boost at {hot}%: {held:?}");
    // Below the deadband (45 C, five degrees under) the boost decays to 0 and the duty returns
    // to the curve's 50 %.
    let mut last = held[0];
    for s in 9..=200 {
        last = tick_cpu_at_temp(&mut r, t0, s, 45.0);
        last = ((u32::from(last) * 100 + 127) / 255) as u8;
    }
    assert_eq!(last, 50, "after the boost decays the curve's 50 % returns: {last}%");
}

#[test]
fn issue255_an_oscillating_temperature_around_the_line_never_steps_the_duty_down() {
    // The original from-zero case: the first tick at the line starts the boost and the rest of
    // the oscillation must never step the duty down.
    let t0 = Instant::now();
    let config = FansFile { hot_limits: HotLimits { cpu_c: Some(50.0), gpu_c: None, board_c: None }, ..Default::default() };
    let mut r = rig(config, t0);
    r.cpu.set(Some(40.0));
    r.fans.set_header_mode("cpu_fan", flat_fifty_curve(), t0).unwrap();
    let mut duties = Vec::new();
    for s in 1..=120 {
        let temp = if s % 2 == 0 { 50.5 } else { 49.5 };
        duties.push(tick_cpu_at_temp(&mut r, t0, s, temp));
    }
    let falls = duties.windows(2).filter(|w| w[1] < w[0]).count();
    assert_eq!(falls, 0, "the duty stepped down {falls} times over 120 ticks: {duties:?}");
    // And the closed loop engaged: the duty ended above where it started.
    assert!(duties.last() > duties.first(), "the boost never engaged: {duties:?}");
}

#[test]
fn issue255_a_pre_built_boost_holds_through_an_oscillation_under_the_line() {
    // A boost built at 55 C, then 120 ticks oscillating just under the line (49.9 and 48.9 C):
    // the window is the deadband holding, not the loop climbing towards the cap. Issue #297 pass 2:
    // a reading *over* the line now winds up like #255 did, so the oscillation that tests the
    // deadband has to stay under the line; the deadband itself is unchanged.
    let t0 = Instant::now();
    let config = FansFile { hot_limits: HotLimits { cpu_c: Some(50.0), gpu_c: None, board_c: None }, ..Default::default() };
    let mut r = rig(config, t0);
    r.cpu.set(Some(40.0));
    r.fans.set_header_mode("cpu_fan", flat_fifty_curve(), t0).unwrap();
    for s in 1..=3 {
        tick_cpu_at_temp(&mut r, t0, s, 55.0);
    }
    let built = r.chip.duty_raw(CPU_FAN);
    assert!(built > 128, "the boost was built at 55 C: raw {built}");
    let mut duties = Vec::new();
    for s in 4..=123 {
        let temp = if s % 2 == 0 { 49.9 } else { 48.9 };
        duties.push(tick_cpu_at_temp(&mut r, t0, s, temp));
    }
    assert!(duties.iter().all(|&d| d == built), "the held answer moved: {duties:?}");
}

#[test]
fn issue255_fixed_mode_speeds_up_above_the_line() {
    let t0 = Instant::now();
    let config = FansFile { hot_limits: HotLimits { cpu_c: Some(50.0), gpu_c: None, board_c: None }, ..Default::default() };
    let mut r = rig(config, t0);
    r.cpu.set(Some(40.0));
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 20 }, t0).unwrap();
    for s in 1..=3 {
        tick_at_temp(&mut r, t0, s, 40.0);
    }
    let start = duty_percent(&r, SYS_FAN1);
    assert!(start < 100, "40 C is below the line: {start}%");
    let mut duties = Vec::new();
    for s in 4..=13 {
        r.cpu.set(Some(60.0));
        r.fans.tick(t0 + Duration::from_secs(s));
        duties.push(duty_percent(&r, SYS_FAN1));
    }
    assert_eq!(duties.last(), Some(&100), "Fixed 20 % reaches full speed within 10 ticks: {duties:?}");
    assert!(duties.windows(2).all(|w| w[1] >= w[0]), "the Fixed duty never steps down while hot: {duties:?}");
}

#[test]
fn issue255_the_gpu_kind_is_covered() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let gpu = crate::fakes::FakeGpuFans::new(1);
    let nct: Box<dyn FanChip> = Box::new(Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap());
    let composite = crate::gpu_fans::CompositeChip::new(Some(nct), Some(Box::new(gpu.clone())));
    let gpu_temp = FakeTemp::new(40.0);
    let temps: BTreeMap<TempSource, Box<dyn TempReader>> = BTreeMap::from([
        (TempSource::Cpu, Box::new(FakeTemp::new(40.0)) as Box<dyn TempReader>),
        (TempSource::Gpu, Box::new(gpu_temp.clone()) as Box<dyn TempReader>),
    ]);
    let config = FansFile { hot_limits: HotLimits { cpu_c: None, gpu_c: Some(50.0), board_c: None }, ..Default::default() };
    let mut fans = FanController::new(dir.path().to_path_buf(), Some(Box::new(composite)), None, temps, config);
    fans.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
    fans.startup(t0);
    let curve = FanMode::Curve { source: TempSource::Gpu, points: vec![point(30.0, 30), point(70.0, 30)] };
    fans.set_header_mode("gpu_fan1", curve, t0).unwrap();
    assert_eq!(gpu.target_of(0), Some(30), "40 C is below the 50 C GPU line: the curve, not the boost");
    let mut targets = Vec::new();
    for s in 1..=10 {
        gpu_temp.set(Some(70.0));
        fans.tick(t0 + Duration::from_secs(s));
        targets.push(gpu.target_of(0).unwrap());
    }
    assert_eq!(targets.last(), Some(&100), "the GPU reaches full speed within 10 ticks at L+20: {targets:?}");
    assert!(targets.windows(2).all(|w| w[1] >= w[0]), "the GPU duty never steps down while hot: {targets:?}");
}

#[test]
fn issue255_the_reason_is_the_stable_holding_sentence() {
    let t0 = Instant::now();
    let config = FansFile { hot_limits: HotLimits { cpu_c: Some(50.0), gpu_c: None, board_c: None }, ..Default::default() };
    let mut r = rig(config, t0);
    r.cpu.set(Some(40.0));
    r.fans.set_header_mode("cpu_fan", flat_fifty_curve(), t0).unwrap();
    for s in 1..=3 {
        tick_cpu_at_temp(&mut r, t0, s, 60.0);
    }
    let status = r.fans.status();
    assert_eq!(header(&status, "cpu_fan").override_reason.as_deref(), Some("holding CPU under 50 °C"));
    // The reason names the limit, never the live temperature: it is the same at 61 C.
    r.cpu.set(Some(61.0));
    r.fans.tick(t0 + Duration::from_secs(4));
    let status = r.fans.status();
    assert_eq!(header(&status, "cpu_fan").override_reason.as_deref(), Some("holding CPU under 50 °C"));
}

#[test]
fn issue255_the_boost_state_survives_a_lower_curve_above_the_line() {
    // Issue #255 review: the boost is an integral term bounded at 100, not the output's
    // shortfall to 100. A curve that steps down while the source is still over the line must
    // not take the fan with it.
    let t0 = Instant::now();
    let config = FansFile { hot_limits: HotLimits { cpu_c: Some(50.0), gpu_c: None, board_c: None }, ..Default::default() };
    let mut r = rig(config, t0);
    let curve = FanMode::Curve { source: TempSource::Cpu, points: vec![point(30.0, 50), point(55.0, 75), point(80.0, 100)] };
    r.cpu.set(Some(40.0));
    r.fans.set_header_mode("cpu_fan", curve, t0).unwrap();
    for s in 1..=5 {
        tick_cpu_at_temp(&mut r, t0, s, 80.0);
    }
    assert_eq!(duty_percent(&r, CPU_FAN), 100, "80 C takes the curve and the boost to full speed");
    let mut duties = Vec::new();
    for s in 6..=16 {
        duties.push(tick_cpu_at_temp(&mut r, t0, s, 55.0));
    }
    let duties: Vec<u8> = duties.iter().map(|&raw| ((u32::from(raw) * 100 + 127) / 255) as u8).collect();
    assert!(
        duties.iter().all(|&d| d == 100),
        "55 C is still 5 C over the line, so the held boost keeps 100 % after the curve steps to 75: {duties:?}"
    );
}

#[test]
fn issue255_a_missing_reading_keeps_the_boost_until_the_handback() {
    let t0 = Instant::now();
    let config = FansFile { hot_limits: HotLimits { cpu_c: Some(50.0), gpu_c: None, board_c: None }, ..Default::default() };
    let mut r = rig(config, t0);
    r.cpu.set(Some(40.0));
    r.fans.set_header_mode("cpu_fan", flat_fifty_curve(), t0).unwrap();
    for s in 1..=3 {
        tick_cpu_at_temp(&mut r, t0, s, 60.0);
    }
    let before = duty_percent(&r, CPU_FAN);
    assert_eq!(before, 86, "the boost reached 36 points: {before}%");
    r.cpu.set(None);
    r.fans.tick(t0 + Duration::from_secs(4));
    assert_eq!(duty_percent(&r, CPU_FAN), before, "the no-write hold keeps the duty across the gap");
    let after = tick_cpu_at_temp(&mut r, t0, 5, 60.0);
    let after = ((u32::from(after) * 100 + 127) / 255) as u8;
    assert!(after >= before, "a gap shorter than the timeout kept the boost: {before} -> {after}");
}

#[test]
fn issue255_a_long_tick_gap_counts_at_most_two_seconds() {
    let t0 = Instant::now();
    let config = FansFile { hot_limits: HotLimits { cpu_c: Some(50.0), gpu_c: None, board_c: None }, ..Default::default() };
    let mut r = rig(config, t0);
    r.cpu.set(Some(40.0));
    r.fans.set_header_mode("cpu_fan", flat_fifty_curve(), t0).unwrap();
    tick_cpu_at_temp(&mut r, t0, 1, 40.0);
    // 25 s at the line plus ten would add 275 points unbound. Two seconds count, at the rise
    // rule's 11 points a second for ten degrees over (issue #297's cap is 12).
    let duty = tick_cpu_at_temp(&mut r, t0, 26, 60.0);
    assert_eq!(((u32::from(duty) * 100 + 127) / 255) as u8, 74, "the gap counted 2 s, not 25: raw {duty}");
}

#[test]
fn issue255_a_hot_limit_change_resets_the_boost() {
    let t0 = Instant::now();
    let config = FansFile { hot_limits: HotLimits { cpu_c: Some(50.0), gpu_c: None, board_c: None }, ..Default::default() };
    let mut r = rig(config, t0);
    r.cpu.set(Some(40.0));
    r.fans.set_header_mode("cpu_fan", flat_fifty_curve(), t0).unwrap();
    for s in 1..=3 {
        tick_cpu_at_temp(&mut r, t0, s, 60.0);
    }
    assert_eq!(duty_percent(&r, CPU_FAN), 86, "the boost is built before the change");
    tick_cpu_at_temp(&mut r, t0, 4, 49.0);
    let file = FansFile {
        hot_limits: HotLimits { cpu_c: Some(60.0), gpu_c: None, board_c: None },
        profiles: vec![FanProfile {
            rev: 0,
            name: "Default".into(),
            headers: BTreeMap::from([("cpu_fan".to_string(), flat_fifty_curve())]),
        }],
        ..Default::default()
    };
    r.fans.put_config(file, t0 + Duration::from_secs(4)).unwrap();
    assert_eq!(duty_percent(&r, CPU_FAN), 50, "a moved hot line starts the boost again");
}

#[test]
fn issue255_a_mode_change_resets_the_boost() {
    let t0 = Instant::now();
    let config = FansFile { hot_limits: HotLimits { cpu_c: Some(50.0), gpu_c: None, board_c: None }, ..Default::default() };
    let mut r = rig(config, t0);
    r.cpu.set(Some(40.0));
    r.fans.set_header_mode("cpu_fan", flat_fifty_curve(), t0).unwrap();
    for s in 1..=3 {
        tick_cpu_at_temp(&mut r, t0, s, 60.0);
    }
    tick_cpu_at_temp(&mut r, t0, 4, 49.0);
    r.fans.set_header_mode("cpu_fan", FanMode::Fixed { percent: 30 }, t0 + Duration::from_secs(4)).unwrap();
    assert_eq!(duty_percent(&r, CPU_FAN), 50, "the mode change starts the boost again: Fixed 30 on the latched 50 % hot floor");
}

#[test]
fn issue255_a_resume_resets_the_boost() {
    let t0 = Instant::now();
    let config = FansFile { hot_limits: HotLimits { cpu_c: Some(50.0), gpu_c: None, board_c: None }, ..Default::default() };
    let mut r = rig(config, t0);
    r.cpu.set(Some(40.0));
    r.fans.set_header_mode("cpu_fan", flat_fifty_curve(), t0).unwrap();
    for s in 1..=3 {
        tick_cpu_at_temp(&mut r, t0, s, 60.0);
    }
    tick_cpu_at_temp(&mut r, t0, 4, 49.0);
    r.fans.on_resume(t0 + Duration::from_secs(4), "test");
    r.fans.tick(t0 + Duration::from_secs(10));
    assert_eq!(duty_percent(&r, CPU_FAN), 50, "a resume starts the boost again");
}

#[test]
fn issue255_a_handback_resets_the_boost() {
    let t0 = Instant::now();
    let config = FansFile { hot_limits: HotLimits { cpu_c: Some(50.0), gpu_c: None, board_c: None }, ..Default::default() };
    let mut r = rig(config, t0);
    r.cpu.set(Some(40.0));
    r.fans.set_header_mode("cpu_fan", flat_fifty_curve(), t0).unwrap();
    for s in 1..=3 {
        tick_cpu_at_temp(&mut r, t0, s, 60.0);
    }
    r.chip.set_stuck_duty(CPU_FAN, true);
    tick_cpu_at_temp(&mut r, t0, 4, 49.0);
    assert!(!r.chip.manual(CPU_FAN), "the stuck readback handed the header back");
    r.chip.set_stuck_duty(CPU_FAN, false);
    r.fans.set_header_mode("cpu_fan", flat_fifty_curve(), t0 + Duration::from_secs(4)).unwrap();
    assert_eq!(duty_percent(&r, CPU_FAN), 50, "a handback starts the boost again");
}

#[test]
fn issue255_a_sensor_loss_handback_resets_the_boost() {
    let t0 = Instant::now();
    let config = FansFile { hot_limits: HotLimits { cpu_c: Some(50.0), gpu_c: None, board_c: None }, ..Default::default() };
    let mut r = rig(config, t0);
    r.cpu.set(Some(40.0));
    r.fans.set_header_mode("cpu_fan", flat_fifty_curve(), t0).unwrap();
    for s in 1..=3 {
        tick_cpu_at_temp(&mut r, t0, s, 60.0);
    }
    r.cpu.set(None);
    for s in 4..=6 {
        r.fans.tick(t0 + Duration::from_secs(s));
    }
    assert!(!r.chip.manual(CPU_FAN), "the sensor loss handed the header back");
    r.cpu.set(Some(49.0));
    r.fans.tick(t0 + Duration::from_secs(7));
    r.fans.set_header_mode("cpu_fan", flat_fifty_curve(), t0 + Duration::from_secs(7)).unwrap();
    assert_eq!(duty_percent(&r, CPU_FAN), 50, "a sensor-loss handback starts the boost again");
}

#[test]
fn issue255_a_fixed_header_drops_the_boost_after_a_lost_reading() {
    // Fixed needs no sensor, so a lost reading is not a handback. The boost is kept through the
    // short gap and dropped at the sensor-loss timeout, when the plain Fixed duty returns.
    let t0 = Instant::now();
    let config = FansFile { hot_limits: HotLimits { cpu_c: Some(50.0), gpu_c: None, board_c: None }, ..Default::default() };
    let mut r = rig(config, t0);
    r.cpu.set(Some(40.0));
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 20 }, t0).unwrap();
    for s in 1..=3 {
        tick_at_temp(&mut r, t0, s, 60.0);
    }
    // Sixty seconds in the deadband release the hot latch but hold the boost.
    for s in 4..=64 {
        tick_at_temp(&mut r, t0, s, 49.0);
    }
    let before = duty_percent(&r, SYS_FAN1);
    assert_eq!(before, 56, "the latch released, leaving Fixed 20 + the held 36-point boost: {before}%");
    r.cpu.set(None);
    r.fans.tick(t0 + Duration::from_secs(65));
    assert_eq!(duty_percent(&r, SYS_FAN1), before, "the short gap keeps the boost");
    r.fans.tick(t0 + Duration::from_secs(66));
    assert_eq!(duty_percent(&r, SYS_FAN1), before, "still inside the sensor-loss timeout");
    r.fans.tick(t0 + Duration::from_secs(67));
    assert_eq!(duty_percent(&r, SYS_FAN1), 20, "after the timeout the plain Fixed duty returns");
}

#[test]
fn issue255_the_floor_reason_names_the_limit_not_the_live_temperature() {
    let t0 = Instant::now();
    let config = FansFile { hot_limits: HotLimits { cpu_c: Some(50.0), gpu_c: None, board_c: None }, ..Default::default() };
    let mut r = rig(config, t0);
    let curve = FanMode::Curve { source: TempSource::Cpu, points: vec![point(30.0, 40), point(70.0, 40)] };
    r.cpu.set(Some(40.0));
    r.fans.set_header_mode("cpu_fan", curve, t0).unwrap();
    for s in 1..=3 {
        tick_cpu_at_temp(&mut r, t0, s, 51.0);
    }
    // Thirty-seven seconds at 40 C decay the nine-point boost under a point; the latch still holds.
    for s in 4..=40 {
        tick_cpu_at_temp(&mut r, t0, s, 40.0);
    }
    let status = r.fans.status();
    assert_eq!(
        header(&status, "cpu_fan").override_reason.as_deref(),
        Some("hot floor 50% until CPU has stayed under 50 °C"),
        "the decay-tail reason says what the latch waits for, with no false temperature claim"
    );
}

#[test]
fn issue255_the_reason_rounds_a_half_limit_like_the_editor() {
    let t0 = Instant::now();
    let config = FansFile { hot_limits: HotLimits { cpu_c: Some(50.5), gpu_c: None, board_c: None }, ..Default::default() };
    let mut r = rig(config, t0);
    r.cpu.set(Some(40.0));
    r.fans.set_header_mode("cpu_fan", flat_fifty_curve(), t0).unwrap();
    for s in 1..=3 {
        tick_cpu_at_temp(&mut r, t0, s, 60.0);
    }
    let status = r.fans.status();
    assert_eq!(
        header(&status, "cpu_fan").override_reason.as_deref(),
        Some("holding CPU under 51 °C"),
        "a .5 limit rounds away from zero, as the editor's Math.round does"
    );
}

#[test]
fn issue255_the_board_kind_reaches_full_speed_within_ten_ticks() {
    let t0 = Instant::now();
    let config = FansFile { hot_limits: HotLimits { cpu_c: None, gpu_c: None, board_c: Some(50.0) }, ..Default::default() };
    let mut r = rig(config, t0);
    r.chip.set_board_temp(0, 70.0);
    r.fans.tick(t0);
    let curve = FanMode::Curve {
        source: TempSource::Board("board_temp0".into()),
        points: vec![point(30.0, 30), point(70.0, 30)],
    };
    r.fans.set_header_mode("sys_fan1", curve, t0).unwrap();
    let mut duties = Vec::new();
    for s in 1..=10 {
        r.chip.set_board_temp(0, 70.0);
        r.fans.tick(t0 + Duration::from_secs(s));
        duties.push(duty_percent(&r, SYS_FAN1));
    }
    assert_eq!(duties.last(), Some(&100), "the board fan reaches full speed at L+20: {duties:?}");
    assert!(duties.windows(2).all(|w| w[1] >= w[0]), "the board duty never steps down while hot: {duties:?}");
}

#[test]
fn issue255_the_safety_ceiling_still_forces_full_speed() {
    let t0 = Instant::now();
    let config = FansFile { hot_limits: HotLimits { cpu_c: Some(50.0), gpu_c: None, board_c: None }, ..Default::default() };
    let mut r = rig(config, t0);
    r.fans.set_cpu_brand(Some("AMD Ryzen 9 9800X3D 8-Core Processor"));
    r.cpu.set(Some(40.0));
    r.fans.set_header_mode("cpu_fan", flat_fifty_curve(), t0).unwrap();
    let duty = tick_cpu_at_temp(&mut r, t0, 1, 90.0);
    assert_eq!(duty, 255, "the ceiling still runs the header at 100 %: {duty}");
    let status = r.fans.status();
    assert_eq!(
        header(&status, "cpu_fan").override_reason.as_deref(),
        Some("at the safety ceiling: CPU reached 90 °C"),
        "the ceiling reason names the fixed ceiling, not the live reading"
    );
}

#[test]
fn issue255_bios_mode_writes_nothing_on_a_tick() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.cpu.set(Some(50.0));
    r.fans.set_header_mode("cpu_fan", FanMode::Fixed { percent: 50 }, t0).unwrap();
    r.fans.set_header_mode("cpu_fan", FanMode::Bios, t0).unwrap();
    assert!(!r.chip.manual(CPU_FAN));
    let before = r.chip.writes_log().len();
    for s in 1..=5 {
        r.fans.tick(t0 + Duration::from_secs(s));
    }
    assert_eq!(r.chip.writes_log().len(), before, "a BIOS header is never written");
}

#[test]
fn issue130_an_invalid_limit_in_a_received_config_is_refused() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    let bad = FansFile { hot_limits: HotLimits { cpu_c: Some(99.0), gpu_c: None, board_c: None }, ..Default::default() };
    let err = r.fans.put_config(bad, t0).err().unwrap();
    assert!(matches!(err, FanError::Validation(_)), "a limit past the ceiling gap is refused: {err}");
    // The running config is unchanged.
    let status = r.fans.status();
    assert_eq!(status.active_profile, "Default");
    let cpu = hot_of(&mut r, HotKind::Cpu);
    assert_eq!(cpu.limit_c, 74.0, "the refused write left the automatic line in force");
}

#[test]
fn issue130_an_unknown_cpu_brand_gets_the_74_degree_automatic_line() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    let cpu = hot_of(&mut r, HotKind::Cpu);
    assert_eq!(cpu.limit_c, 74.0, "89 fallback minus the 15 C margin");
    assert_eq!(cpu.auto_c, 74.0);
    assert_eq!(cpu.ceiling_c, 84.0, "89 minus the 5 C ceiling margin");
    assert_eq!(cpu.max_settable_c, 82.0);
    assert_eq!(cpu.rated_max_c, None, "an unknown CPU reports no rated maximum");
    assert!(!cpu.user_set);
}

#[test]
fn issue130_the_gpu_slowdown_threshold_from_the_fake_nvml_sets_the_gpu_line() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    // The fake NVML reports a 91 C slowdown threshold: that becomes the GPU's rated
    // maximum, so the automatic line is 76 C and the ceiling 86 C.
    let gpu_fake = crate::fakes::FakeGpuFans::new(1);
    gpu_fake.set_slowdown_threshold_c(Some(91.0));
    r.fans.set_gpu_rated_max_c(gpu_fake.slowdown_threshold_c());
    let gpu = hot_of(&mut r, HotKind::Gpu);
    assert_eq!(gpu.limit_c, 76.0, "91 rated minus the 15 C margin");
    assert_eq!(gpu.auto_c, 76.0);
    assert_eq!(gpu.ceiling_c, 86.0, "91 minus the 5 C ceiling margin");
    assert_eq!(gpu.max_settable_c, 84.0);
    assert_eq!(gpu.rated_max_c, Some(91.0));
    assert!(!gpu.user_set);
}

#[test]
fn issue130_the_gpu_defaults_to_the_88_fallback_when_no_slowdown_is_reported() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    let gpu = hot_of(&mut r, HotKind::Gpu);
    assert_eq!(gpu.limit_c, 73.0, "88 fallback minus the 15 C margin");
    assert_eq!(gpu.ceiling_c, 83.0);
    assert_eq!(gpu.rated_max_c, None);
    assert_eq!(r.fans.status().hot.len(), 3, "one status row per kind");
}

#[test]
fn the_brand_string_assembles_eax_ebx_ecx_edx_per_leaf() {
    use canvas_proto::fans::rated_cpu_max_c;
    use crate::fans::brand_string_from_leaves;
    // The registers of a known brand string: the string's bytes, NUL-padded to 48,
    // split into twelve little-endian u32s and grouped into three leaves as
    // (EAX, EBX, ECX, EDX) — the order the CPU documents for leaves 0x80000002..4.
    let mut bytes = [0u8; 48];
    let brand = "AMD Ryzen 7 7800X3D 8-Core Processor";
    bytes[..brand.len()].copy_from_slice(brand.as_bytes());
    let mut words = [0u32; 12];
    for (i, word) in words.iter_mut().enumerate() {
        *word = u32::from_le_bytes([bytes[i * 4], bytes[i * 4 + 1], bytes[i * 4 + 2], bytes[i * 4 + 3]]);
    }
    let leaves = [
        (words[0], words[1], words[2], words[3]),
        (words[4], words[5], words[6], words[7]),
        (words[8], words[9], words[10], words[11]),
    ];
    let assembled = brand_string_from_leaves(leaves).expect("the brand string assembles");
    assert_eq!(assembled, brand, "the round trip through EAX EBX ECX EDX returns the brand");
    assert_eq!(rated_cpu_max_c(&assembled), Some(89.0), "the 7800X3D's rated maximum is 89 °C");
    assert_eq!(brand_string_from_leaves([(0, 0, 0, 0); 3]), None, "no string is None");
}

#[test]
fn the_startup_hot_limits_log_names_the_cpu_brand() {
    // The brand is set through the same path the service uses at startup.
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.fans.set_cpu_brand(Some("AMD Ryzen 7 7800X3D 8-Core Processor"));
    let cpu = hot_of(&mut r, HotKind::Cpu);
    assert_eq!(cpu.rated_max_c, Some(89.0), "the brand from the setter rates the CPU at 89 °C");
}

#[test]
fn a_fixed_header_holds_the_ceiling_duty_through_a_missing_reading_then_hands_back() {
    // Fixed 20 % with the CPU at 90 °C (above the 84 °C ceiling) writes 100 %. The
    // next tick has no CPU reading: while the ceiling is latched the service must hold
    // 100 % and never write the 20 % Fixed duty. After the 3 s sensor-loss timeout it
    // hands the header back to BIOS.
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.cpu.set(Some(90.0));
    r.fans.tick(t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 20 }, t0).unwrap();
    assert_eq!(r.chip.duty_raw(SYS_FAN1), 255, "90 °C takes the ceiling's 100 %");
    r.cpu.set(None);
    r.fans.tick(t0 + Duration::from_secs(1));
    assert_eq!(r.chip.duty_raw(SYS_FAN1), 255, "no reading while latched: 100 % is held, not the 20 % Fixed duty");
    assert!(r.chip.manual(SYS_FAN1), "inside the sensor-loss window the header stays manual");
    r.fans.tick(t0 + Duration::from_secs(3));
    assert!(!r.chip.manual(SYS_FAN1), "after the sensor-loss timeout the header hands back to BIOS");
}

#[test]
fn an_edited_curve_keeps_the_ceiling_latch_until_the_hold_ends() {
    // Latched at 90 °C (ceiling 84 °C), cooled to 80 °C, then the points are edited:
    // the latch must survive the edit and the header stays at 100 % for the hold,
    // instead of dropping to the edited curve's lower duty.
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    let curve = FanMode::Curve {
        source: TempSource::Cpu,
        points: vec![point(30.0, 20), point(70.0, 40)],
    };
    r.cpu.set(Some(90.0));
    r.fans.tick(t0);
    r.fans.set_header_mode("sys_fan1", curve, t0).unwrap();
    assert_eq!(r.chip.duty_raw(SYS_FAN1), 255, "90 °C latches the ceiling at 100 %");
    for s in 1..=3 {
        r.cpu.set(Some(90.0));
        r.fans.tick(t0 + Duration::from_secs(s));
    }
    r.cpu.set(Some(80.0));
    r.fans.tick(t0 + Duration::from_secs(4));
    assert_eq!(r.chip.duty_raw(SYS_FAN1), 255, "80 °C inside the hold still holds 100 %");
    // Edit the points for the same header and source.
    let edited = FanMode::Curve {
        source: TempSource::Cpu,
        points: vec![point(30.0, 20), point(80.0, 30)],
    };
    r.fans.set_header_mode("sys_fan1", edited, t0 + Duration::from_secs(4)).unwrap();
    r.cpu.set(Some(80.0));
    r.fans.tick(t0 + Duration::from_secs(5));
    let duty = r.chip.duty_raw(SYS_FAN1);
    assert_eq!(duty, 255, "the points edit kept the ceiling latch: {duty}");
    // After the hold below the ceiling the latch releases.
    let mut last = duty;
    for s in 6..=70 {
        r.cpu.set(Some(80.0));
        r.fans.tick(t0 + Duration::from_secs(s));
        last = r.chip.duty_raw(SYS_FAN1);
    }
    assert_ne!(last, 255, "after 60 s below the ceiling the latch released: {last}");
}

// ---- Issue #297: a hot limit near the idle temperature must hold smoothly, not surge. ----

/// The issue's live curve, on the CPU: 30 C -> 30 %, 50 -> 45, 70 -> 70, 85 -> 100.
fn issue297_curve() -> FanMode {
    FanMode::Curve {
        source: TempSource::Cpu,
        points: vec![point(30.0, 30), point(50.0, 45), point(70.0, 70), point(85.0, 100)],
    }
}

/// The issue's live config: that curve on the six controllable headers the log names (channels
/// 0-5), with the user's 50 C CPU line. A 7800X3D idles near 50 C, so the hold is engaged.
fn issue297_config() -> FansFile {
    let headers: BTreeMap<String, FanMode> = ["cpu_fan", "pump_fan", "sys_fan1", "sys_fan2", "sys_fan3", "sys_fan4"]
        .iter()
        .map(|id| ((*id).to_string(), issue297_curve()))
        .collect();
    FansFile {
        hot_limits: HotLimits { cpu_c: Some(50.0), gpu_c: None, board_c: None },
        profiles: vec![FanProfile { rev: 0, name: "Default".into(), headers }],
        ..Default::default()
    }
}

/// The six headers the issue's log names, in chip-channel order.
const ISSUE297_CHANNELS: [usize; 6] = [0, 1, 2, 3, 4, 5];

/// One channel's duty, one sample per second.
#[derive(Clone, Default, Debug)]
struct DutyTrace {
    duties: Vec<u8>,
}

impl DutyTrace {
    /// The largest change from one second to the next, in percentage points.
    fn max_step(&self) -> u8 {
        self.duties.windows(2).map(|w| w[0].abs_diff(w[1])).max().unwrap_or(0)
    }

    /// How often the duty turned round: a second whose move is the other way from the second
    /// before. A hover that climbs and falls again has many; a steady answer has none.
    fn direction_changes(&self) -> usize {
        let moves: Vec<i8> = self
            .duties
            .windows(2)
            .map(|w| (i16::from(w[1]) - i16::from(w[0])).signum() as i8)
            .filter(|d| *d != 0)
            .collect();
        moves.windows(2).filter(|w| w[0] != w[1]).count()
    }

    fn secs_at_100(&self) -> usize {
        self.duties.iter().filter(|d| **d == 100).count()
    }

    fn peak(&self) -> u8 {
        self.duties.iter().copied().max().unwrap_or(0)
    }
}

/// The worst of one metric across the six channels, or the whole-run answer for a trace.
fn worst(traces: &[DutyTrace], metric: impl Fn(&DutyTrace) -> usize) -> usize {
    traces.iter().map(metric).max().unwrap_or(0)
}

fn worst_step(traces: &[DutyTrace]) -> u8 {
    traces.iter().map(DutyTrace::max_step).max().unwrap_or(0)
}

fn worst_changes_per_min(traces: &[DutyTrace], seconds: usize) -> f32 {
    traces.iter().map(|t| t.direction_changes() as f32 * 60.0 / seconds as f32).fold(0.0, f32::max)
}

/// One 1 Hz tick of the simulation, at `second` after `t0`, with the CPU reading `temp`.
fn issue297_tick(r: &mut Rig, t0: Instant, second: u64, temp: f32, traces: &mut [DutyTrace]) {
    r.cpu.set(Some(temp));
    r.fans.tick(t0 + Duration::from_secs(second));
    for (trace, ch) in traces.iter_mut().zip(ISSUE297_CHANNELS) {
        trace.duties.push(duty_percent(r, ch));
    }
}

/// The rig at the simulation start, with the profile already applied at `start_c` (the service's
/// startup apply), and the duties it asked on that tick recorded as sample 0.
fn issue297_rig(t0: Instant, start_c: f32) -> (Rig, Vec<DutyTrace>) {
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let cpu = FakeTemp::new(start_c);
    let fans = controller(&dir, &chip, &cpu, issue297_config(), t0);
    let mut r = Rig { dir, chip, cpu, fans };
    // Startup applies the profile with no reading yet (the tick refreshes them), so the first
    // duty really asked is the tick at `t0`; that is sample 0.
    r.fans.tick(t0);
    let mut traces = vec![DutyTrace::default(); ISSUE297_CHANNELS.len()];
    for (trace, ch) in traces.iter_mut().zip(ISSUE297_CHANNELS) {
        trace.duties.push(duty_percent(&r, ch));
    }
    (r, traces)
}

/// The issue's hover: a slow two-minute sine between 48 and 53 C around a 50.5 C mean, so it
/// straddles the 50 C line.
fn issue297_sine(second: usize) -> f32 {
    50.5 + 2.5 * (std::f32::consts::TAU * second as f32 / 120.0).sin()
}

/// A slow two-minute sine that stays under the line: 47.2 to 49.8 C around a 48.5 C mean.
fn issue297_under_sine(second: usize) -> f32 {
    48.5 + 1.3 * (std::f32::consts::TAU * second as f32 / 120.0).sin()
}

/// A deterministic seeded walk inside a temperature range, the shape of a real Ryzen `Tctl` at
/// idle: it wanders instead of following a clean wave, so a fix cannot be tuned to one period.
struct Walk {
    value: f32,
    seed: u64,
    lo: f32,
    hi: f32,
}

impl Walk {
    fn new(lo: f32, hi: f32) -> Self {
        Self { value: (lo + hi) / 2.0, seed: 0x2970_2026_1111, lo, hi }
    }

    fn next(&mut self) -> f32 {
        self.seed = self.seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let unit = ((self.seed >> 33) as f32) / 2_147_483_648.0; // 0..1
        self.value = (self.value + (unit - 0.5) * 2.4).clamp(self.lo, self.hi);
        self.value
    }
}

/// A one-node thermal model, so a fan's answer really moves the temperature: a 7800X3D-sized
/// block (400 J/K) under 63 W, cooled by a radiator whose conductance scales with the CPU fan's
/// duty. At 45 % it settles at 50 C, the issue's idle point, so the loop sits right at the line.
fn issue297_thermal(temp_c: f32, duty: u8, heat_w: f32) -> f32 {
    const AMBIENT_C: f32 = 25.0;
    const COOLING_W_PER_K: f32 = 5.33;
    const CAPACITY_J_PER_K: f32 = 400.0;
    let cooling = COOLING_W_PER_K * (f32::from(duty) / 100.0) * (temp_c - AMBIENT_C);
    temp_c + (heat_w - cooling) / CAPACITY_J_PER_K
}

/// The longest and the total time a temperature trace spends above `limit_c`.
fn time_above(temps: &[f32], limit_c: f32) -> (usize, usize) {
    let mut total = 0;
    let mut longest = 0;
    let mut run = 0;
    for t in temps {
        if *t > limit_c {
            total += 1;
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    (longest, total)
}

/// The 63 W thermal run from `start_c` for `seconds` ticks: the CPU temperature after every tick
/// (the start itself is index 0) and the six channels' duties. One helper, so the model the
/// safety rule is measured on is the same one the behaviour tests use.
fn issue297_thermal_run(start_c: f32, seconds: usize) -> (Vec<f32>, Vec<DutyTrace>) {
    let t0 = Instant::now();
    let (mut r, mut traces) = issue297_rig(t0, start_c);
    let mut temps = vec![start_c];
    let mut temp = start_c;
    for s in 1..=seconds {
        issue297_tick(&mut r, t0, s as u64, temp, &mut traces);
        temp = issue297_thermal(temp, traces[0].duties.last().copied().unwrap_or(0), 63.0);
        temps.push(temp);
    }
    (temps, traces)
}

// ---- Issue #297 pass 2: the hold may never answer a real heat event slower than #255 did. ----

/// A board-style flat 30 % CPU curve: below the line the curve asks 30 %, above it the 50 % hot
/// floor takes over, so the closed-loop boost is the only thing that can raise the duty quickly.
/// The issue's own curve reaches 100 % at 85 °C by itself and would hide the boost entirely.
fn issue297_low_curve() -> FanMode {
    FanMode::Curve { source: TempSource::Cpu, points: vec![point(30.0, 30), point(70.0, 30)] }
}

/// The config the pass-2 scenarios run on: that low curve on the CPU header and the issue's 50 °C
/// user line. A 9800X3D's 95 °C rated maximum puts the safety ceiling at 90 °C, so an 85 °C
/// reading is a wind-up case and not the ceiling.
fn issue297_low_config() -> FansFile {
    FansFile {
        hot_limits: HotLimits { cpu_c: Some(50.0), gpu_c: None, board_c: None },
        profiles: vec![FanProfile {
            rev: 0,
            name: "Default".into(),
            headers: BTreeMap::from([("cpu_fan".to_string(), issue297_low_curve())]),
        }],
        ..Default::default()
    }
}

/// `origin/main`'s `note_boost`, one tick, copied from `origin/main:crates/canvas-svc/src/fans.rs`
/// (as merged at a72d7dc): at or above the line the boost grows by `max(1, degrees over)` points a
/// second with no ceiling; inside the 2 °C deadband below the line it holds; below that it decays.
/// The pass-2 tests measure this branch against it on the same reading trace. It was checked
/// against the real thing: with origin/main's `note_boost` put back into `fans.rs`, the controller
/// and this reference produced identical duty traces on every pass-2 trace.
fn main_boost_step(boost: f32, temp_c: f32, limit_c: f32, dt: f32) -> f32 {
    let over = temp_c - limit_c;
    if over >= 0.0 {
        (boost + HOT_BOOST_MIN_RISE.max(HOT_BOOST_GAIN * over) * dt).min(HOT_BOOST_MAX)
    } else if over >= -HOT_BOOST_DEADBAND_C {
        boost
    } else {
        (boost - HOT_BOOST_DECAY * dt).max(0.0)
    }
}

/// One reading trace run twice: through the branch (the real controller on the fake chip) and
/// through `origin/main`'s `note_boost` on the same base duty. Both start from a cold boost and
/// the same start reading, and the hot floor latch (#130, unchanged by this pass) is followed in
/// the reference so both ask the same base: the curve's answer, or the 50 % hot floor once the
/// reading has been at or above the line. Only the CPU header is read.
fn issue297_compare(temps: &[f32], curve: FanMode, config: FansFile) -> (Vec<u8>, Vec<u8>) {
    let FanMode::Curve { points, .. } = curve.clone() else { panic!("a curve, not {curve:?}") };
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let cpu = FakeTemp::new(temps[0]);
    let fans = controller(&dir, &chip, &cpu, config, t0);
    let mut r = Rig { dir, chip, cpu, fans };
    r.fans.set_cpu_brand(Some("AMD Ryzen 9 9800X3D 8-Core Processor"));
    r.fans.set_header_mode("cpu_fan", curve, t0).unwrap();
    let mut branch = Vec::new();
    let mut main = Vec::new();
    let mut main_boost = 0.0f32;
    let mut latched = false;
    for (i, temp) in temps.iter().enumerate() {
        r.cpu.set(Some(*temp));
        r.fans.tick(t0 + Duration::from_secs(i as u64));
        branch.push(duty_percent(&r, CPU_FAN));
        latched |= *temp >= 50.0;
        main_boost = main_boost_step(main_boost, *temp, 50.0, 1.0);
        let base = f32::from(curve_percent(&points, *temp)).max(if latched { 50.0 } else { 30.0 });
        main.push((base + main_boost).round().clamp(0.0, 100.0) as u8);
    }
    (branch, main)
}

/// A flat 30 % CPU curve on the issue's 50 °C line: the pass-2 scenarios' answer to "a LOW curve".
fn issue297_compare_low(temps: &[f32]) -> (Vec<u8>, Vec<u8>) {
    issue297_compare(temps, issue297_low_curve(), issue297_low_config())
}

/// The first sample at which a trace reads 100 %, or `None`.
fn first_at_100(duties: &[u8]) -> Option<usize> {
    duties.iter().position(|d| *d == 100)
}

#[test]
fn issue297_a_step_over_the_line_is_never_slower_than_main() {
    // A step from 45 °C to 85 °C on the low curve: main wound up at 35 points a second and read
    // 100 % from its second tick at 85 °C. This branch's `HOT_BOOST_RISE_MAX` (12) took five ticks
    // on a72d7dc, which is a real heat event answered slower than main -- the pass-2 blocker.
    let mut temps = vec![45.0];
    temps.extend(vec![85.0; 9]);
    let (branch, main) = issue297_compare_low(&temps);
    println!("step 45 -> 85: branch {branch:?}, main {main:?}");
    // origin/main's answer for this exact trace, measured by putting main's `note_boost` back:
    // 30 % at 45 °C, then 85 % and 100 % at 85 °C (35 points a second, no ceiling).
    assert_eq!(main, vec![30, 85, 100, 100, 100, 100, 100, 100, 100, 100], "the reference is main's answer");
    assert!(
        branch.iter().zip(&main).all(|(b, m)| b >= m),
        "the branch answered slower than main on a step over the line: branch {branch:?}, main {main:?}"
    );
    assert!(
        first_at_100(&branch) <= first_at_100(&main),
        "the branch reached 100 % at {:?}, main at {:?}: branch {branch:?}, main {main:?}",
        first_at_100(&branch),
        first_at_100(&main)
    );
    assert_eq!(first_at_100(&branch), Some(2), "the branch reaches full speed on its second tick over the line: {branch:?}");
}

#[test]
fn issue297_a_plateau_just_over_the_line_keeps_rising_like_main() {
    // Held at 52.9 °C, inside the old 3 °C band: on a72d7dc the proportional answer stopped at the
    // band's top (+30 points, 80 % here) and stayed there while main kept climbing to 100 %, so the
    // CPU could sit over its line longer than on main. Every reading over the line must keep the
    // boost rising at least as fast as main's `max(1, over)` points a second, and the band's cap
    // may only apply at or under the line.
    //
    // The reading is a fixed trace, so the two metrics the rule counts -- seconds over the line and
    // degree-seconds -- are the same 120 s and 348 degree-seconds for both runs by construction;
    // what the rule adds here is that the fan is never slower than main at it, which the per-tick
    // comparison measures. The coupled version of the same question is the 63 W model test.
    let temps = vec![52.9; 120];
    let (branch, main) = issue297_compare_low(&temps);
    println!(
        "plateau at line + 2.9: branch first 100 % {:?}, main first 100 % {:?}",
        first_at_100(&branch),
        first_at_100(&main)
    );
    assert!(
        branch.iter().zip(&main).all(|(b, m)| b >= m),
        "the branch capped the boost under a plateau over the line: branch {branch:?}, main {main:?}"
    );
    assert!(first_at_100(&branch) <= first_at_100(&main), "the branch reaches 100 % no later than main");
    assert_eq!(first_at_100(&main), Some(17), "main's answer for this trace: 2.9 points a second from the 50 % floor, full speed on its 17th tick");
}

#[test]
fn issue297_a_ramp_from_under_the_line_is_never_slower_than_main() {
    // The reviewer's ramp: 45 °C to 80 °C over 60 s. It passes on the previous head as well as
    // here (branch 19th tick to full speed, main 21st): a ramp that starts under the line warms
    // the boost up in step with the temperature, so the old 12-point ceiling never bound before
    // both rules reached 100 %. Kept because it is the shape asked for, with its numbers reported.
    let temps: Vec<f32> = (0..=60).map(|s| 45.0 + 35.0 * s as f32 / 60.0).collect();
    let (branch, main) = issue297_compare_low(&temps);
    println!(
        "ramp 45 -> 80 over 60 s: branch first 100 % {:?}, main first 100 % {:?}",
        first_at_100(&branch),
        first_at_100(&main)
    );
    assert!(
        branch.iter().zip(&main).all(|(b, m)| b >= m),
        "the branch answered the ramp slower than main: branch {branch:?}, main {main:?}"
    );
    assert_eq!(branch.iter().copied().max(), Some(100), "the ramp takes the fan to full speed");
}

#[test]
fn issue297_a_ramp_over_the_line_from_a_cold_boost_is_never_slower_than_main() {
    // The same load ramp on a CPU that is already 12 °C over its line: 62 °C to 80 °C over 60 s,
    // so the boost starts cold while main's rise is already at 12 points a second and climbing.
    // That is where the old 12-point ceiling differed from main's `max(1, over)`, and this test
    // fails on the previous head from the tick main reaches full speed one tick first.
    let temps: Vec<f32> = (0..=60).map(|s| 62.0 + 18.0 * s as f32 / 60.0).collect();
    let (branch, main) = issue297_compare_low(&temps);
    println!(
        "ramp 62 -> 80: branch {branch:?}, main {main:?}, first 100 % {:?} vs {:?}",
        first_at_100(&branch),
        first_at_100(&main)
    );
    assert!(
        branch.iter().zip(&main).all(|(b, m)| b >= m),
        "the branch answered a warm ramp slower than main: branch {branch:?}, main {main:?}"
    );
    assert!(first_at_100(&branch) <= first_at_100(&main), "the branch reaches 100 % no later than main");
}

#[test]
fn issue297_the_wind_up_is_never_slower_than_main_at_any_reading_over_the_line() {
    // The pass-2 blocker in one line: for one tick from a cold boost, at every reading from just
    // over the line to just under the safety ceiling, the branch's rise must be at least main's.
    // Ahead of a72d7dc a 12-point ceiling made 70-85 °C readings answer at 12 instead of 20-35.
    let mut worse = Vec::new();
    for step in 0..=79 {
        let temp = 50.5 + step as f32 * 0.5;
        let (branch, main) = issue297_compare_low(&[45.0, temp]);
        if branch[1] < main[1] {
            worse.push((temp, branch[1], main[1]));
        }
    }
    assert!(worse.is_empty(), "readings answered slower than main (reading, branch, main): {worse:?}");
}

#[test]
fn issue297_a_hover_under_the_line_does_not_surge_to_full_speed() {
    // The win that survives pass 2: a reading that stays at or under its line settles at the
    // proportional answer and holds there. The sine never crosses 50 °C, so nothing winds up.
    let t0 = Instant::now();
    let (mut r, mut traces) = issue297_rig(t0, issue297_under_sine(0));
    let seconds = 600;
    let mut temps = vec![issue297_under_sine(0)];
    for s in 1..=seconds {
        let temp = issue297_under_sine(s);
        temps.push(temp);
        issue297_tick(&mut r, t0, s as u64, temp, &mut traces);
    }
    let step = worst_step(&traces);
    let changes = worst_changes_per_min(&traces, seconds);
    let full = worst(&traces, DutyTrace::secs_at_100);
    let peak = traces.iter().map(DutyTrace::peak).max().unwrap_or(0);
    let (longest_above, total_above) = time_above(&temps, 50.0);
    println!(
        "hover under the line: max step {step} pts/s, {changes:.1} changes/min, {full} s at 100 %, peak {peak} %, above limit {total_above} s (longest {longest_above} s)"
    );
    assert_eq!(total_above, 0, "the trace is under the line for the whole run");
    assert!(step <= 2, "the duty moved {step} points in one second on a hover: {traces:?}");
    assert!(changes <= 3.0, "the duty turned round {changes:.1} times a minute on a hover: {traces:?}");
    assert_eq!(full, 0, "the duty sat at 100 % for {full} s on a hover under the line: peak {peak} %");
    assert!(peak <= 60, "the hover answered {peak} %, not the proportional answer: {traces:?}");
}

#[test]
fn issue297_a_hover_across_the_line_answers_at_least_as_fast_as_main() {
    // The issue's 48-53 °C sine straddles the line: its mean is half a degree over it. Pass 2's
    // rule (every reading over the line rises at least as fast as #255 did) means this hover can
    // no longer be smoothed: the fans climb to full speed, as main's did, and only a reading at
    // or under the line settles. The test therefore holds the rule that still protects the CPU:
    // at no tick is the branch slower than main. The surge itself is reported in the print below.
    let temps: Vec<f32> = (0..=600).map(issue297_sine).collect();
    let (branch, main) = issue297_compare(&temps, issue297_curve(), issue297_config());
    let full = |d: &[u8]| d.iter().filter(|x| **x == 100).count();
    let step = |d: &[u8]| d.windows(2).map(|w| w[0].abs_diff(w[1])).max().unwrap_or(0);
    println!(
        "hover across the line: branch {} s at 100 % (peak {} %, max step {}), main {} s at 100 % (peak {} %, max step {})",
        full(&branch),
        branch.iter().copied().max().unwrap_or(0),
        step(&branch),
        full(&main),
        main.iter().copied().max().unwrap_or(0),
        step(&main)
    );
    assert!(
        branch.iter().zip(&main).all(|(b, m)| b >= m),
        "the branch fell below main on a hover that crosses the line"
    );
    assert!(step(&branch) <= 5, "the duty moved {} points in one second: {branch:?}", step(&branch));
    assert_eq!(first_at_100(&branch), Some(14), "the branch reaches 100 % on its 14th tick, main's is 24");
}

#[test]
fn issue297_a_seeded_walk_hover_stays_bounded() {
    // A deterministic walk under the line, the shape of a real Ryzen `Tctl` at idle: it wanders
    // instead of following a clean wave, so the hold cannot be tuned to one period.
    let t0 = Instant::now();
    let mut walk = Walk::new(47.5, 49.8);
    let start = walk.next();
    let (mut r, mut traces) = issue297_rig(t0, start);
    let seconds = 600;
    let mut temps = vec![start];
    for s in 1..=seconds {
        let temp = walk.next();
        temps.push(temp);
        issue297_tick(&mut r, t0, s as u64, temp, &mut traces);
    }
    let step = worst_step(&traces);
    let changes = worst_changes_per_min(&traces, seconds);
    let full = worst(&traces, DutyTrace::secs_at_100);
    let peak = traces.iter().map(DutyTrace::peak).max().unwrap_or(0);
    let (longest_above, total_above) = time_above(&temps, 50.0);
    println!(
        "hover walk: max step {step} pts/s, {changes:.1} changes/min, {full} s at 100 %, peak {peak} %, above limit {total_above} s (longest {longest_above} s)"
    );
    assert_eq!(total_above, 0, "the walk stays under the line");
    assert!(step <= 2, "the duty moved {step} points in one second on a hover: {traces:?}");
    assert!(changes <= 3.0, "the duty turned round {changes:.1} times a minute on a hover: {traces:?}");
    assert_eq!(full, 0, "the duty sat at 100 % for {full} s on a hover: peak {peak} %");
}

#[test]
fn issue297_a_start_above_the_limit_starts_from_the_curve_and_winds_up_like_main() {
    // The service starts with the CPU already a little over the line (the issue's log: the
    // curve's 47-53 % in the first seconds, then 100 %). The first ask must be the curve's
    // answer (plus the floor and one step), never a jump to full speed. Pass 2: a start over the
    // line then winds up like main, so reaching 100 % is expected and no later than main's.
    let t0 = Instant::now();
    let start_c = 52.5;
    let (mut r, mut traces) = issue297_rig(t0, start_c);
    let first = traces[0].duties[0];
    let seconds = 120;
    let mut temps = vec![start_c];
    for s in 1..=seconds {
        let temp = issue297_sine(s + 90); // starts near 52.5 and follows the same hover
        temps.push(temp);
        issue297_tick(&mut r, t0, s as u64, temp, &mut traces);
    }
    let step = worst_step(&traces);
    let peak = traces.iter().map(DutyTrace::peak).max().unwrap_or(0);
    let full = worst(&traces, DutyTrace::secs_at_100);
    let (branch, main) = issue297_compare(&temps, issue297_curve(), issue297_config());
    // 52.5 C on the issue's curve asks for 46 %; 50 % is the cpu_fan hot floor, and one
    // proportional step lands with it.
    println!(
        "start-up: first ask {first} %, max step {step} pts/s, peak {peak} %, {full} s at 100 %, first 100 % at {:?} (main {:?})",
        first_at_100(&branch),
        first_at_100(&main)
    );
    assert!(first <= 56, "the first ask at 52.5 C was {first} %, not the curve's answer plus a step");
    assert!(step <= 5, "start-up ramped {step} points in one second: {traces:?}");
    assert!(
        first_at_100(&branch) <= first_at_100(&main),
        "start-up reached 100 % later than main: {:?} against {:?}",
        first_at_100(&branch),
        first_at_100(&main)
    );
}

#[test]
fn issue297_the_hover_meets_the_limit_without_hunting() {
    // A thermal model rather than a fixed trace: the CPU fan's duty moves the temperature, so
    // "the limit is still met" is a real claim. 63 W into a 400 J/K block settles at 50 C at
    // 45 % duty, so the line sits where a 7800X3D idles.
    let (temps, traces) = issue297_thermal_run(54.0, 1800);
    let seconds = 1800;
    let (longest_above, total_above) = time_above(&temps, 50.0);
    let (longest_half, total_half) = time_above(&temps, 50.5);
    let max_temp = temps.iter().copied().fold(f32::MIN, f32::max);
    let excess: f32 = temps.iter().map(|t| (t - 50.0).max(0.0)).sum();
    let changes = worst_changes_per_min(&traces, seconds);
    let full = worst(&traces, DutyTrace::secs_at_100);
    let settled = temps[temps.len() - 60..].iter().sum::<f32>() / 60.0;
    println!(
        "thermal: above 50 {total_above} s (longest {longest_above}), above 50.5 {total_half} s (longest {longest_half}), excess {excess:.1} degree-seconds, max {max_temp:.1} C, settled {settled:.1} C, {changes:.1} changes/min, {full} s at 100 %"
    );
    // Before #297 (origin/main): 28 s above 50 (longest 25), 22 s more than half a degree over,
    // 56.3 degree-seconds over the line, the same 54 C peak, settled 49.6 C, 0.3 changes/min and
    // 71 s at full speed. Pass 2 winds up faster than main at every reading over the line (the
    // rule in `issue297_a_step_over_the_line_is_never_slower_than_main`), so the excursion reaches
    // 100 % sooner and #255's unchanged quarter-point-a-second release then takes longer to bring
    // it back: 185 s at full speed, every one of them at or under the line. What the safety rule
    // counts is the time over the line, and that is lower than main's in its own test below.
    assert!(max_temp <= 54.0, "the peak rose to {max_temp:.1} C");
    assert!(excess <= 56.3, "the CPU was hotter overall: {excess:.1} degree-seconds over the line (was 56.3)");
    assert!(settled <= 51.0, "the loop settled at {settled:.1} C, over the 50 C line");
    assert!(changes <= 3.0, "the duty turned round {changes:.1} times a minute holding the line");
}

/// The rule this pull request is held to, on the model above: main's own numbers.
#[test]
fn issue297_the_thermal_model_spends_no_more_time_over_the_line_than_main_did() {
    // "Nothing may let the CPU run hotter than the limit for longer than it does today." These
    // are origin/main's numbers for this exact model (the issue's curve on six headers, a 50 C
    // CPU line, a 400 J/K block under 63 W, a 54 C start, 1800 ticks), measured by putting
    // main's `note_boost` back and running this model against it:
    //   28 s over 50 C in total, the longest run 25 s.
    // The previous attempt at #297 (`8641bc1`) spent 39 s over the line, longest 26 s, because
    // the loop settled on the line and the latch's five-point cycle crossed it on every cycle.
    const MAIN_TOTAL_ABOVE_S: usize = 28;
    const MAIN_LONGEST_ABOVE_S: usize = 25;
    let (temps, _) = issue297_thermal_run(54.0, 1800);
    let (longest_above, total_above) = time_above(&temps, 50.0);
    println!("thermal over the line: {total_above} s in total, longest {longest_above} s (main: {MAIN_TOTAL_ABOVE_S} / {MAIN_LONGEST_ABOVE_S})");
    assert!(
        total_above <= MAIN_TOTAL_ABOVE_S,
        "the CPU spent {total_above} s over the 50 C line, main spent {MAIN_TOTAL_ABOVE_S} s"
    );
    assert!(
        longest_above <= MAIN_LONGEST_ABOVE_S,
        "the CPU stayed over the 50 C line for {longest_above} s at once, main stayed {MAIN_LONGEST_ABOVE_S} s"
    );
}

// ---- Issue #225: fans.toml hot limits are validated on load ----

fn write_fans_toml(dir: &TempDir, hot_limits: HotLimits) {
    let file = FansFile { hot_limits, ..Default::default() };
    store::save_fans(&paths::fans_path(dir.path()), &file).unwrap();
}

#[test]
fn issue225_a_hand_edited_hot_limit_past_the_ceiling_loads_as_automatic() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    // A hand-edited file: cpu_c is past the ceiling gap, board_c is fine.
    write_fans_toml(&dir, HotLimits { cpu_c: Some(95.0), gpu_c: None, board_c: Some(60.0) });
    let loaded = store::load_fans(&paths::fans_path(dir.path())).unwrap().unwrap();
    assert_eq!(loaded.hot_limits.cpu_c, Some(95.0), "the schema check alone keeps the bad value");

    let chip = FakeChip::new(MSI_ALT1_MAP);
    let cpu = FakeTemp::new(40.0);
    let mut fans = controller(&dir, &chip, &cpu, loaded, t0);
    let (_, log) = crate::test_logs::captured(|| fans.correct_hot_limits());

    let status = fans.status();
    let cpu_row = status.hot.iter().find(|s| s.kind == HotKind::Cpu).unwrap();
    assert!(!cpu_row.user_set, "an out-of-range cpu limit falls back to automatic: {cpu_row:?}");
    assert_eq!(cpu_row.limit_c, cpu_row.auto_c);
    let board_row = status.hot.iter().find(|s| s.kind == HotKind::Board).unwrap();
    assert!(board_row.user_set && board_row.limit_c == 60.0, "the rest of the file still loads: {board_row:?}");
    assert!(log.contains("WARN") && log.contains("95"), "a WARN names the value: {log}");
}

#[test]
fn issue225_a_hand_edited_hot_limit_below_the_minimum_is_enforced_at_the_minimum() {
    use canvas_proto::fans::HOT_LIMIT_MIN_C;
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    // 30 °C is under the 40 °C floor of the settable range. The runtime clamp has always
    // enforced 40 for it; loading must not turn it into the (much hotter) automatic line.
    write_fans_toml(&dir, HotLimits { cpu_c: Some(30.0), gpu_c: None, board_c: Some(30.0) });
    let loaded = store::load_fans(&paths::fans_path(dir.path())).unwrap().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let cpu = FakeTemp::new(40.0);
    let mut fans = controller(&dir, &chip, &cpu, loaded, t0);
    fans.set_cpu_brand(Some("AMD Ryzen 7 7800X3D 8-Core Processor"));
    let (_, log) = crate::test_logs::captured(|| fans.correct_hot_limits());

    let status = fans.status();
    for kind in [HotKind::Cpu, HotKind::Board] {
        let row = status.hot.iter().find(|s| s.kind == kind).unwrap();
        assert!(row.user_set, "{kind:?}: a below-minimum limit stays the user's: {row:?}");
        assert_eq!(row.limit_c, HOT_LIMIT_MIN_C, "{kind:?}: enforced at the minimum, not automatic: {row:?}");
        assert!(row.limit_c < row.auto_c, "{kind:?}: the minimum is stricter than automatic: {row:?}");
    }
    assert!(log.contains("WARN") && log.contains("30"), "a WARN names the value: {log}");
}

#[test]
fn issue225_non_finite_hot_limits_never_load_hotter_than_the_runtime_clamp() {
    use canvas_proto::fans::HOT_LIMIT_MIN_C;
    // TOML accepts inf, -inf and nan. `-inf` was clamped to the 40 °C minimum at run time; it must
    // stay there, never become the hotter automatic line. `+inf` and NaN go to automatic, which is
    // stricter than the maximum (+inf) or the NaN line (NaN) the runtime clamp would give.
    let cases = [
        (f32::NEG_INFINITY, Some(HOT_LIMIT_MIN_C)),
        (f32::INFINITY, None),
        (f32::NAN, None),
    ];
    for (value, want) in cases {
        let t0 = Instant::now();
        let dir = tempfile::tempdir().unwrap();
        let file = FansFile { hot_limits: HotLimits { cpu_c: Some(value), gpu_c: None, board_c: Some(value) }, ..Default::default() };
        let chip = FakeChip::new(MSI_ALT1_MAP);
        let cpu = FakeTemp::new(40.0);
        let mut fans = controller(&dir, &chip, &cpu, file, t0);
        fans.set_cpu_brand(Some("AMD Ryzen 7 7800X3D 8-Core Processor"));
        fans.correct_hot_limits();
        let status = fans.status();
        for kind in [HotKind::Cpu, HotKind::Board] {
            let row = status.hot.iter().find(|s| s.kind == kind).unwrap();
            match want {
                Some(min) => {
                    assert!(row.user_set, "{value} {kind:?}: stays the user's: {row:?}");
                    assert_eq!(row.limit_c, min, "{value} {kind:?}: enforced at the minimum: {row:?}");
                }
                None => {
                    assert!(!row.user_set, "{value} {kind:?}: falls back to automatic: {row:?}");
                    assert_eq!(row.limit_c, row.auto_c, "{value} {kind:?}: {row:?}");
                }
            }
        }
    }
}

#[test]
fn issue225_loading_a_bad_hot_limit_leaves_fans_toml_as_written_and_warns_on_every_start() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let path = paths::fans_path(dir.path());
    // A hand-edited file: a comment and a key the schema does not know, around a saved file
    // whose cpu_c is past the ceiling and whose board_c is under the minimum.
    write_fans_toml(&dir, HotLimits { cpu_c: Some(95.0), gpu_c: None, board_c: Some(30.0) });
    let saved = std::fs::read_to_string(&path).unwrap();
    let original = format!(
        r#"# my fan notes
my_own_key = "keep me"
{saved}# end of my notes
"#
    );
    std::fs::write(&path, &original).unwrap();

    for start in 1..=2 {
        let loaded = store::load_fans(&path).unwrap().unwrap();
        let chip = FakeChip::new(MSI_ALT1_MAP);
        let cpu = FakeTemp::new(40.0);
        let mut fans = controller(&dir, &chip, &cpu, loaded, t0);
        let (_, log) = crate::test_logs::captured(|| fans.correct_hot_limits());
        assert!(log.contains("95") && log.contains("30"), "start {start}: a WARN names both values: {log}");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            original,
            "start {start}: the corrected value is enforced in memory only; the file is left as the owner wrote it"
        );
    }
}

#[test]
fn issue225_valid_hot_limits_are_left_alone_and_nothing_is_logged() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let limits = HotLimits { cpu_c: Some(70.0), gpu_c: None, board_c: Some(60.0) };
    write_fans_toml(&dir, limits);
    let loaded = store::load_fans(&paths::fans_path(dir.path())).unwrap().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let cpu = FakeTemp::new(40.0);
    let mut fans = controller(&dir, &chip, &cpu, loaded, t0);
    let (_, log) = crate::test_logs::captured(|| fans.correct_hot_limits());
    let status = fans.status();
    let cpu_row = status.hot.iter().find(|s| s.kind == HotKind::Cpu).unwrap();
    assert!(cpu_row.user_set && cpu_row.limit_c == 70.0, "{cpu_row:?}");
    assert!(!log.contains("hot limit"), "no line for a valid file: {log}");
}

// ---- Issue #912: curve temperatures from a hand-edited file are repaired at load ----

#[test]
fn issue912_a_saved_curve_temperature_outside_the_range_is_repaired_towards_faster() {
    let t0 = Instant::now();
    let curve = |pts: &[(f32, u8)]| {
        FanMode::Curve {
            source: TempSource::Cpu,
            points: pts.iter().map(|&(t, p)| point(t, p)).collect(),
        }
    };
    let speed_of = |mode: &FanMode, temp: f32| match mode {
        FanMode::Fixed { percent } => *percent,
        FanMode::Curve { points, .. } => curve_percent(points, temp),
        FanMode::Bios => panic!("a repaired curve must never fall back to BIOS"),
    };
    // Every curve below with a temperature outside -40..=150 or not a number, from the two
    // #912 reviews (B1-B4, F1, F1b, F1c) plus the cases the first repair covered. The rule:
    // at every whole temperature the repaired mode runs at least as fast as the curve as
    // written (`curve_percent` on the original points) ran.
    let triggered: Vec<Vec<(f32, u8)>> = vec![
        vec![(30.0, 30), (70.0, 40), (f32::NAN, 100)],
        vec![(30.0, 30), (f32::NAN, 100), (80.0, 50)],
        vec![(30.0, 30), (f32::NAN, 100)],
        vec![(-100.0, 30), (-50.0, 100)],
        vec![(-200.0, 30), (80.0, 100)],
        vec![(-50.0, 30), (200.0, 80)],
        vec![(70.0, 100), (30.0, 30), (200.0, 100)],
        vec![(60.0, 100), (200.0, 30)],
        vec![(-50.0, 30), (70.0, 100)],
        vec![(300.0, 100), (70.0, 30), (200.0, 50)],
        vec![(f32::NAN, 100), (70.0, 100)],
        vec![(200.0, 100)],
        vec![(f32::NAN, 30), (50.0, 45), (70.0, 70)],
        vec![(f32::NAN, 30), (70.0, 70)],
        vec![(f32::NAN, 30), (f32::NAN, 80)],
        vec![(30.0, 30), (f32::INFINITY, 100)],
        vec![(f32::NEG_INFINITY, 30), (70.0, 100)],
        vec![(-50.0, 30), (-40.0, 50), (70.0, 100)],
        vec![(-100.0, 20), (-50.0, 90), (0.0, 50)],
    ];
    for pts in &triggered {
        let dir = tempfile::tempdir().unwrap();
        let mut headers = BTreeMap::new();
        headers.insert("cpu_fan".to_string(), curve(pts));
        let file = FansFile {
            profiles: vec![FanProfile { rev: 0, name: "Default".into(), headers }],
            ..Default::default()
        };
        let chip = FakeChip::new(MSI_ALT1_MAP);
        let cpu = FakeTemp::new(40.0);
        let mut fans = controller(&dir, &chip, &cpu, file, t0);
        let (_, log) = crate::test_logs::captured(|| fans.correct_curve_temps());
        let got = fans.config().profiles[0].headers.get("cpu_fan").cloned().expect("the header stays");
        assert!(log.contains("WARN") && log.contains("cpu_fan"), "a WARN names the header: {log}");
        let original: Vec<CurvePoint> = pts.iter().map(|&(t, p)| point(t, p)).collect();
        for whole in -45..=155 {
            let temp = whole as f32;
            let was = curve_percent(&original, temp);
            let now = speed_of(&got, temp);
            assert!(now >= was, "points {pts:?} at {whole} C: was {was}%, repaired runs {now}%");
        }
    }
    // A curve with no temperature outside the range is left as it is, duplicates included.
    for pts in [
        vec![(30.0, 30), (70.0, 100)],
        vec![(50.0, 30), (50.0, 90), (70.0, 100)],
        vec![(70.0, 100), (30.0, 30)],
    ] {
        let dir = tempfile::tempdir().unwrap();
        let mut headers = BTreeMap::new();
        headers.insert("cpu_fan".to_string(), curve(&pts));
        let file = FansFile {
            profiles: vec![FanProfile { rev: 0, name: "Default".into(), headers }],
            ..Default::default()
        };
        let chip = FakeChip::new(MSI_ALT1_MAP);
        let cpu = FakeTemp::new(40.0);
        let mut fans = controller(&dir, &chip, &cpu, file, t0);
        let (_, log) = crate::test_logs::captured(|| fans.correct_curve_temps());
        let got = fans.config().profiles[0].headers.get("cpu_fan").cloned();
        assert_eq!(got, Some(curve(&pts)), "points {pts:?} are left alone");
        assert!(!log.contains("cpu_fan"), "no line for a curve in range: {log}");
    }
    // Any NaN temperature puts the header at full speed, never BIOS.
    for pts in [vec![(30.0, 30), (f32::NAN, 100)], vec![(f32::NAN, 100), (70.0, 100)]] {
        let dir = tempfile::tempdir().unwrap();
        let mut headers = BTreeMap::new();
        headers.insert("cpu_fan".to_string(), curve(&pts));
        let file = FansFile {
            profiles: vec![FanProfile { rev: 0, name: "Default".into(), headers }],
            ..Default::default()
        };
        let chip = FakeChip::new(MSI_ALT1_MAP);
        let cpu = FakeTemp::new(40.0);
        let mut fans = controller(&dir, &chip, &cpu, file, t0);
        fans.correct_curve_temps();
        assert_eq!(
            fans.config().profiles[0].headers.get("cpu_fan"),
            Some(&FanMode::Fixed { percent: 100 }),
            "points {pts:?}"
        );
    }
}

/// A curve whose points all end up on one bound keeps its sensor: with the graphics card at its
/// ceiling and a cool processor the header still goes to full speed.
#[test]
fn issue912_a_curve_repaired_to_one_speed_keeps_its_sensor_and_its_protection() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let points = vec![point(200.0, 30), point(300.0, 40)];
    let mut headers = BTreeMap::new();
    headers.insert("sys_fan1".to_string(), FanMode::Curve { source: TempSource::Gpu, points });
    let file = FansFile {
        profiles: vec![FanProfile { rev: 0, name: "Default".into(), headers }],
        ..Default::default()
    };
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let (cpu, gpu) = (FakeTemp::new(40.0), FakeTemp::new(100.0));
    let nct = Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap();
    let temps: BTreeMap<TempSource, Box<dyn TempReader>> = BTreeMap::from([
        (TempSource::Cpu, Box::new(cpu) as Box<dyn TempReader>),
        (TempSource::Gpu, Box::new(gpu) as Box<dyn TempReader>),
    ]);
    let mut fans = FanController::new(dir.path().to_path_buf(), Some(Box::new(nct)), None, temps, file);
    fans.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
    fans.set_gpu_rated_max_c(Some(95.0));
    fans.correct_curve_temps();
    fans.startup(t0);
    for s in 1..=5u64 {
        fans.tick_at(t0 + Duration::from_secs(s), wall(s));
    }
    assert_eq!(header(&fans.status(), "sys_fan1").pwm_percent, Some(100), "{:?}", fans.status());
}

#[test]
fn issue912_the_file_as_written_is_copied_aside_before_a_repaired_config_is_saved() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let mut headers = BTreeMap::new();
    headers.insert(
        "cpu_fan".to_string(),
        FanMode::Curve {
            source: TempSource::Cpu,
            points: vec![point(-50.0, 30), point(200.0, 80)],
        },
    );
    let file = FansFile {
        profiles: vec![FanProfile { rev: 0, name: "Default".into(), headers }],
        ..Default::default()
    };
    let path = paths::fans_path(dir.path());
    store::save_fans(&path, &file).unwrap();
    let written = std::fs::read(&path).unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let cpu = FakeTemp::new(40.0);
    let mut fans = controller(&dir, &chip, &cpu, file, t0);
    let (_, log) = crate::test_logs::captured(|| fans.correct_curve_temps());
    // A later change to another header saves the repaired config over fans.toml; the copy keeps
    // the file exactly as its owner wrote it.
    fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    let aside = dir.path().join("fans.toml.corrupt");
    assert!(log.contains("fans.toml.corrupt"), "the WARN names the copy: {log}");
    assert_eq!(std::fs::read(&aside).unwrap(), written, "the copy is the file as written");
    let now = std::fs::read(&path).unwrap();
    assert_ne!(now, written, "the saved file holds the repaired config");
}

// ---- safe start's fan hold (#577 section 4) ----

/// How many duty-register writes the chip has taken so far. A held header writes none more.
fn duty_write_count(chip: &FakeChip) -> usize {
    let duty_regs: Vec<u16> = MSI_ALT1_MAP.channels.iter().filter_map(|c| c.pwm_write_reg).collect();
    chip.written_regs().iter().filter(|r| duty_regs.contains(r)).count()
}

#[test]
fn the_hold_saves_edits_but_writes_nothing_manual() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    assert!(r.chip.manual(SYS_FAN1));

    r.fans.enter_hold(t0);
    assert!(r.fans.hold_active());
    assert_eq!(r.fans.fans_on_bios(), Some(true));
    assert!(!r.chip.manual(SYS_FAN1), "the hold returned every header to BIOS");

    // An edit made while held is saved, not applied, and a tick writes no duty either.
    let before = duty_write_count(&r.chip);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 70 }, t0).unwrap();
    r.fans.tick(t0 + Duration::from_secs(1));
    assert_eq!(duty_write_count(&r.chip), before, "no duty register was touched while held");
    let saved = store::load_fans(&paths::fans_path(r.dir.path())).unwrap().unwrap();
    assert_eq!(
        saved.profiles[0].headers.get("sys_fan1"),
        Some(&FanMode::Fixed { percent: 70 }),
        "the edit was saved for when the hold ends"
    );
}

#[test]
fn a_failed_bios_restore_is_retried_and_reports_not_confirmed() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    // The chip refuses fan-mode writes, so the restore to BIOS cannot be read back.
    r.chip.set_drop_mode_writes(true);

    r.fans.enter_hold(t0);
    assert_eq!(r.fans.fans_on_bios(), Some(false));
    assert!(
        !header(&r.fans.status(), "sys_fan1").on_bios,
        "a failed header keeps manual_since so tick still drives it"
    );
    assert!(
        r.fans.status().headers.iter().any(|h| !h.on_bios),
        "at least the failed header is still not on BIOS"
    );

    // The retry is not early: a tick inside the 1 s window does not try again.
    r.fans.tick(t0 + Duration::from_millis(500));
    assert_eq!(r.fans.fans_on_bios(), Some(false));
    // Once the chip accepts mode writes, the next retry releases everything.
    r.chip.set_drop_mode_writes(false);
    r.fans.tick(t0 + Duration::from_secs(1));
    assert_eq!(r.fans.fans_on_bios(), Some(true));
    assert!(header(&r.fans.status(), "sys_fan1").on_bios);
}

#[test]
fn leaving_the_hold_applies_the_profile_saved_during_it() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    r.fans.enter_hold(t0);
    let before = duty_write_count(&r.chip);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 70 }, t0).unwrap();
    assert_eq!(duty_write_count(&r.chip), before, "still held");

    r.fans.leave_hold(t0 + Duration::from_secs(2));
    assert!(!r.fans.hold_active());
    assert_eq!(r.fans.fans_on_bios(), None);
    assert!(r.chip.manual(SYS_FAN1));
    assert_eq!(r.chip.duty_raw(SYS_FAN1), ((70u32 * 255 + 50) / 100) as u8, "the saved profile is applied");
}

#[test]
fn startup_in_safe_mode_restores_bios_and_does_not_apply_the_profile() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let cpu = FakeTemp::new(40.0);
    let mut config = FansFile::default();
    config.profiles[0].headers.insert("sys_fan1".into(), FanMode::Fixed { percent: 70 });
    let chip_box: Box<dyn FanChip> = Box::new(Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap());
    let temps: BTreeMap<TempSource, Box<dyn TempReader>> =
        BTreeMap::from([(TempSource::Cpu, Box::new(cpu.clone()) as Box<dyn TempReader>)]);
    let mut fans = FanController::new(dir.path().to_path_buf(), Some(chip_box), None, temps, config);
    fans.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
    fans.startup_in_mode(t0, true);
    assert!(fans.hold_active());
    assert_eq!(fans.fans_on_bios(), Some(true));
    assert!(!chip.manual(SYS_FAN1));
    assert_eq!(duty_write_count(&chip), 0, "no profile duty was applied at a safe start");
}

#[test]
fn b2_a_safe_startup_whose_bios_restore_fails_still_sets_the_hold() {
    let t0 = Instant::now();
    // A header an earlier run left manual, and a chip that then refuses the restore.
    let mut earlier = rig(FansFile::default(), t0);
    earlier.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    let chip = earlier.chip.clone();
    chip.set_drop_mode_writes(true);
    let dir = tempfile::tempdir().unwrap();
    let chip_box: Box<dyn FanChip> = Box::new(Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap());
    let mut fans = FanController::new(dir.path().to_path_buf(), Some(chip_box), None, BTreeMap::new(), FansFile::default());
    fans.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
    fans.startup_in_mode(t0, true);
    assert!(fans.hold_active(), "the hold is on although the restore failed");
    assert_eq!(fans.fans_on_bios(), Some(false));
    assert!(!header(&fans.status(), "sys_fan1").on_bios, "the status does not claim BIOS");
}

#[test]
fn b2_a_bios_edit_during_the_hold_releases_the_stuck_header() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    r.chip.set_drop_mode_writes(true);
    r.fans.enter_hold(t0);
    assert!(r.chip.manual(SYS_FAN1), "the restore failed");
    r.chip.set_drop_mode_writes(false);
    r.fans.set_header_mode("sys_fan1", FanMode::Bios, t0).unwrap();
    assert!(!r.chip.manual(SYS_FAN1), "the header is not left at its last duty");
}

/// R6: the BIOS restore is retried for as long as the hold lasts, every 30 s after the three
/// quick tries, and the status turns true once the header is released.
#[test]
fn r6_a_stuck_header_keeps_retrying_until_it_is_released() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    r.chip.set_drop_mode_writes(true);
    r.fans.enter_hold(t0);
    // Seconds 1..=40: the first try, three more a second apart, and a fifth at 33 s all fail.
    for s in 1..=40 {
        r.fans.tick(t0 + Duration::from_secs(s));
    }
    assert_eq!(r.fans.fans_on_bios(), Some(false));
    assert!(!header(&r.fans.status(), "sys_fan1").on_bios);
    r.chip.set_drop_mode_writes(false);
    // The next try is 30 s after the last one, not sooner.
    r.fans.tick(t0 + Duration::from_secs(50));
    assert_eq!(r.fans.fans_on_bios(), Some(false));
    r.fans.tick(t0 + Duration::from_secs(63));
    assert_eq!(r.fans.fans_on_bios(), Some(true));
    assert!(!r.chip.manual(SYS_FAN1));
    assert!(header(&r.fans.status(), "sys_fan1").on_bios);
}

#[test]
fn a_header_mode_change_raises_the_active_profiles_rev_473() {
    // #473 review: the header PATCH writes the active profile, so a profile PUT made from the rev
    // before it must see a newer rev (and be refused as stale), not silently put the old header back.
    let t0 = Instant::now();
    let r = rig(FansFile::default(), t0);
    let mut fans = r.fans;
    let active = fans.status().active_profile;
    let before = store::load_fans(&paths::fans_path(r.dir.path())).unwrap().map_or(0, |f| {
        f.profiles.iter().find(|p| p.name == active).map_or(0, |p| p.rev)
    });
    fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    let saved = store::load_fans(&paths::fans_path(r.dir.path())).unwrap().unwrap();
    let after = saved.profiles.iter().find(|p| p.name == active).unwrap();
    assert_eq!(after.headers.get("sys_fan1"), Some(&FanMode::Fixed { percent: 50 }));
    assert_eq!(after.rev, before + 1, "the header write raised the profile's rev");
}

#[test]
fn the_status_carries_each_profiles_rev_473() {
    // #473: the editor's Save names the revision of the headers it shows, so the status the
    // headers come from carries every profile's rev, and a header write raises the active one's.
    let t0 = Instant::now();
    let r = rig(FansFile::default(), t0);
    let mut fans = r.fans;
    let status = fans.status();
    assert_eq!(status.profile_revs.len(), status.profiles.len(), "{status:?}");
    let before = status.profile_revs[&status.active_profile];
    fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    let after = fans.status();
    assert_eq!(after.profile_revs[&after.active_profile], before + 1);
}

#[test]
fn issue910_saving_a_profile_keeps_the_stored_curves_of_headers_the_chip_does_not_report() {
    // Issue #910: pressing Save on Fans with no chip found sent the headers the page reports
    // (none) and replaced the profile with them, deleting its saved board curves.
    let t0 = Instant::now();
    let curve = FanMode::Curve { source: TempSource::Cpu, points: vec![point(30.0, 30), point(70.0, 100)] };
    let mut config = FansFile::default();
    config.profiles.iter_mut().find(|p| p.name == "Quiet").unwrap().headers.insert("sys_fan1".into(), curve.clone());
    let dir = tempfile::tempdir().unwrap();
    let mut fans = FanController::new(dir.path().to_path_buf(), None, Some("no chip".into()), BTreeMap::new(), config);
    fans.startup(t0);
    assert!(fans.status().headers.is_empty(), "no chip reports no headers");

    // The page's Save sends the headers it reports: none.
    fans.put_profile(FanProfile { name: "Quiet".into(), rev: 0, headers: BTreeMap::new() }, t0).unwrap();
    let saved = fans.config().profiles.iter().find(|p| p.name == "Quiet").unwrap();
    assert_eq!(saved.headers.get("sys_fan1"), Some(&curve), "the stored curve stays");
    assert_eq!(saved.rev, 1, "the save still bumps the profile's rev");
}

#[test]
fn issue910_with_only_graphics_fans_a_save_keeps_the_board_curves() {
    // Chip absent but the graphics card reports its fans: the page saves gpu_fan1 and leaves the
    // stored board curve alone.
    let t0 = Instant::now();
    let curve = FanMode::Curve { source: TempSource::Cpu, points: vec![point(30.0, 30), point(70.0, 100)] };
    let mut config = FansFile::default();
    let default = config.profiles.iter_mut().find(|p| p.name == "Default").unwrap();
    default.headers.insert("sys_fan1".into(), curve.clone());
    default.headers.insert("gpu_fan1".into(), FanMode::Fixed { percent: 40 });
    let dir = tempfile::tempdir().unwrap();
    let gpu = crate::fakes::FakeGpuFans::new(1);
    let chip = crate::gpu_fans::CompositeChip::new(None, Some(Box::new(gpu.clone())));
    let mut fans = FanController::new(
        dir.path().to_path_buf(),
        Some(Box::new(chip)),
        None,
        BTreeMap::new(),
        config,
    );
    fans.set_saved_gpu_fans_without_board(true);
    fans.startup(t0);
    let status = fans.status();
    assert_eq!(status.headers.iter().map(|h| h.id.as_str()).collect::<Vec<_>>(), ["gpu_fan1"]);

    fans.put_profile(
        FanProfile {
            name: "Default".into(),
            rev: 0,
            headers: BTreeMap::from([("gpu_fan1".into(), FanMode::Fixed { percent: 60 })]),
        },
        t0,
    )
    .unwrap();
    let saved = fans.config().profiles.iter().find(|p| p.name == "Default").unwrap();
    assert_eq!(saved.headers.get("gpu_fan1"), Some(&FanMode::Fixed { percent: 60 }), "the reported header changed");
    assert_eq!(saved.headers.get("sys_fan1"), Some(&curve), "the stored board curve stays");
    assert_eq!(gpu.target_of(0), Some(60), "the changed graphics header applied");

    // The board headers are known names while the board chip is absent; a misspelt one, and a fan
    // the card in the PC does not have, are not.
    // Neither is a mode on a header that only reads a speed.
    for (id, known) in [("sys_fan2", true), ("cpu_fna", false), ("gpu_fan3", false), ("gpu_fan01", false), ("pump_fan2", false)] {
        let headers = BTreeMap::from([(id.to_string(), FanMode::Fixed { percent: 60 })]);
        let answer = fans.put_profile(FanProfile { name: "Default".into(), rev: 0, headers }, t0);
        assert_eq!(answer.is_ok(), known, "{id}: {answer:?}");
    }
}

#[test]
fn issue910_with_the_graphics_card_absent_a_save_changes_and_removes_reported_headers_only() {
    // Graphics card absent but the board chip reports: a reported header can be changed or left
    // out (removed); an unreported header left out keeps its stored curve, and one the save names
    // takes what was sent.
    let t0 = Instant::now();
    let gpu_curve = FanMode::Curve { source: TempSource::Gpu, points: vec![point(30.0, 30), point(70.0, 80)] };
    let mut config = FansFile::default();
    let quiet = config.profiles.iter_mut().find(|p| p.name == "Quiet").unwrap();
    quiet.headers.insert("gpu_fan1".into(), gpu_curve.clone());
    quiet.headers.insert("sys_fan1".into(), FanMode::Fixed { percent: 40 });
    quiet.headers.insert("cpu_fan".into(), FanMode::Fixed { percent: 45 });
    let mut r = rig(config, t0);
    assert!(!r.fans.status().headers.iter().any(|h| h.id == "gpu_fan1"), "the graphics card is absent");

    r.fans
        .put_profile(
            FanProfile {
                name: "Quiet".into(),
                rev: 0,
                headers: BTreeMap::from([
                    ("sys_fan1".into(), FanMode::Fixed { percent: 60 }),
                ]),
            },
            t0,
        )
        .unwrap();
    let saved = r.fans.config().profiles.iter().find(|p| p.name == "Quiet").unwrap();
    assert_eq!(saved.headers.get("sys_fan1"), Some(&FanMode::Fixed { percent: 60 }), "a reported header changed");
    assert_eq!(saved.headers.get("cpu_fan"), None, "a reported header left out of the save was removed");
    assert_eq!(saved.headers.get("gpu_fan1"), Some(&gpu_curve), "the unreported header keeps its stored curve");

    for mode in [FanMode::Fixed { percent: 70 }, FanMode::Bios] {
        let headers = BTreeMap::from([("gpu_fan1".to_string(), mode.clone())]);
        r.fans.put_profile(FanProfile { name: "Quiet".into(), rev: 0, headers }, t0).unwrap();
        let saved = r.fans.config().profiles.iter().find(|p| p.name == "Quiet").unwrap();
        assert_eq!(saved.headers.get("gpu_fan1"), Some(&mode), "an edit of an unreported header is kept");
    }
}

#[test]
fn issue910_a_save_still_refuses_a_header_name_nothing_knows() {
    // With the board chip answering, a misspelt header in a file is refused. A copy under a new
    // name carries the entries another saved profile holds for hardware that is absent now.
    let t0 = Instant::now();
    let gpu = FanMode::Fixed { percent: 55 };
    let old_board = FanMode::Fixed { percent: 40 };
    let mut config = FansFile::default();
    config.profiles[0].headers.insert("gpu_fan1".into(), gpu.clone());
    config.profiles[0].headers.insert("old_board_fan".into(), old_board.clone());
    let mut r = rig(config, t0);
    let copy = |headers| FanProfile { name: "Copy".into(), rev: 0, headers };
    let err = r
        .fans
        .put_profile(copy(BTreeMap::from([("sys_fan_9".into(), FanMode::Fixed { percent: 50 })])), t0)
        .expect_err("a header nothing knows is refused");
    assert!(err.to_string().contains("unknown header sys_fan_9"), "{err}");
    assert!(r.fans.config().profiles.iter().all(|p| p.name != "Copy"), "the refused save wrote nothing");

    let headers = BTreeMap::from([("gpu_fan1".to_string(), gpu), ("old_board_fan".to_string(), old_board)]);
    r.fans.put_profile(copy(headers.clone()), t0).unwrap();
    assert_eq!(r.fans.config().profiles.iter().find(|p| p.name == "Copy").unwrap().headers, headers);
}

#[test]
fn issue910_a_whole_config_push_accepts_stored_absent_headers_and_still_refuses_unknown_ones() {
    // A hot-limit change, a boot-color sync or an imported config sends the whole config back.
    // A stored entry for a header that is absent now must not make that push fail; a header from
    // another board that is neither stored nor reported is still refused.
    let t0 = Instant::now();
    let gpu_curve = FanMode::Curve { source: TempSource::Gpu, points: vec![point(30.0, 30), point(70.0, 80)] };
    let mut config = FansFile::default();
    config.profiles[0].headers.insert("gpu_fan1".into(), gpu_curve.clone());
    let mut r = rig(config.clone(), t0);
    let mut pushed = config.clone();
    pushed.hot_limits.cpu_c = Some(70.0);
    r.fans.put_config(pushed, t0).unwrap();
    assert_eq!(r.fans.config().profiles[0].headers.get("gpu_fan1"), Some(&gpu_curve), "the stored curve stays");
    assert_eq!(r.fans.config().hot_limits.cpu_c, Some(70.0), "the new limit landed");

    let mut other_board = r.fans.config().clone();
    other_board.profiles[0].headers.insert("sys_fan_9".into(), FanMode::Fixed { percent: 50 });
    let err = r.fans.put_config(other_board, t0).expect_err("an unknown header is still refused");
    assert!(matches!(err, FanError::Validation(_)), "{err}");
    assert_eq!(r.fans.config().profiles[0].headers.get("sys_fan_9"), None, "the refused config saved nothing");

    // A config from a backup with a graphics header while the graphics card is absent is known
    // hardware, not another board: it is kept for when the card returns.
    let mut from_backup = r.fans.config().clone();
    from_backup.profiles[0].headers.insert("gpu_fan2".into(), FanMode::Fixed { percent: 45 });
    r.fans.put_config(from_backup, t0).unwrap();
    assert_eq!(r.fans.config().profiles[0].headers.get("gpu_fan2"), Some(&FanMode::Fixed { percent: 45 }));
}

#[test]
fn issue910_a_new_unreported_header_is_saved_as_sent_and_imported_configs_keep_their_headers() {
    // A command-line save from a file while the chip is absent still writes a new profile's
    // headers; and an imported config keeps the headers it carries.
    let t0 = Instant::now();
    let curve = FanMode::Curve { source: TempSource::Cpu, points: vec![point(30.0, 30), point(70.0, 100)] };
    let dir = tempfile::tempdir().unwrap();
    let mut fans = FanController::new(dir.path().to_path_buf(), None, Some("no chip".into()), BTreeMap::new(), FansFile::default());
    fans.startup(t0);
    fans.put_profile(
        FanProfile {
            name: "Night".into(),
            rev: 0,
            headers: BTreeMap::from([("sys_fan1".into(), curve.clone())]),
        },
        t0,
    )
    .unwrap();
    assert_eq!(
        fans.config().profiles.iter().find(|p| p.name == "Night").unwrap().headers.get("sys_fan1"),
        Some(&curve),
        "a new profile keeps the headers a save from a file sends"
    );
    for id in ["cpu_fna", "pump_fan2"] {
        let headers = BTreeMap::from([(id.to_string(), FanMode::Fixed { percent: 60 })]);
        let answer = fans.put_profile(FanProfile { name: "Night".into(), rev: 0, headers }, t0);
        assert!(matches!(answer, Err(FanError::Validation(_))), "{id} with no chip: {answer:?}");
    }
    let mut imported = fans.config().clone();
    let night = imported.profiles.iter_mut().find(|p| p.name == "Night").unwrap();
    night.headers.insert("cpu_fan".into(), FanMode::Fixed { percent: 50 });
    fans.put_config(imported, t0).unwrap();
    let saved = fans.config().profiles.iter().find(|p| p.name == "Night").unwrap();
    assert_eq!(saved.headers.get("sys_fan1"), Some(&curve), "the imported config keeps its headers");
    assert_eq!(saved.headers.get("cpu_fan"), Some(&FanMode::Fixed { percent: 50 }));
}

/// #473: a `fans.toml` that cannot be written leaves the running config, and so the fans, as the
/// file has them. Every command that saves is tried.
#[test]
fn a_failed_fans_save_changes_neither_the_config_nor_the_chip() {
    let t0 = Instant::now();
    let mut two = FansFile::default();
    let mut extra = two.profiles[0].clone();
    extra.name = "Extra".into();
    two.profiles.push(extra.clone());
    let mut r = rig(two.clone(), t0);
    // A folder where the file goes: every write of it fails.
    let path = paths::fans_path(r.dir.path());
    let _ = std::fs::remove_file(&path);
    std::fs::create_dir_all(&path).unwrap();
    let before = r.fans.config().clone();
    let writes = r.chip.writes();

    let fixed = FanMode::Fixed { percent: 50 };
    let mut changed = before.profiles[0].clone();
    changed.headers.insert("sys_fan1".into(), fixed.clone());
    let mut whole = before.clone();
    whole.profiles[0] = changed.clone();

    assert!(r.fans.set_header_mode("sys_fan1", fixed, t0).is_err());
    assert!(r.fans.put_profile(changed, t0).is_err());
    assert!(r.fans.set_profile("Extra", t0).is_err());
    assert!(r.fans.delete_profile("Extra").is_err());
    assert!(r.fans.put_config(whole, t0).is_err());

    assert_eq!(r.fans.config(), &before);
    r.fans.tick(t0);
    assert!(!r.chip.manual(SYS_FAN1), "the header stays as the saved profile has it");
    assert_eq!(r.chip.writes(), writes);
}

// ---- Issue #923 PR 1: stuck hand-backs, partial restore, unrelated saves ----

#[test]
fn issue923_a137_failed_safety_handback_stays_not_on_bios_and_retries() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    assert!(r.chip.manual(SYS_FAN1));

    // Both duty and mode writes fail: the safety hand-back cannot return sys_fan1 to BIOS.
    r.chip.set_drop_duty_writes(true);
    r.chip.set_drop_mode_writes(true);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 70 }, t0).unwrap();
    assert!(r.chip.manual(SYS_FAN1), "hardware still holds sys_fan1 in manual mode");
    let status = r.fans.status();
    let h = header(&status, "sys_fan1");
    assert!(!h.on_bios, "status must not claim BIOS when handback failed: {h:?}");
    let saved = store::load_bios_state(&paths::bios_state_path(r.dir.path())).unwrap();
    assert!(saved.headers.contains_key("sys_fan1"), "bios-state.json must keep sys_fan1 until confirmed: {saved:?}");

    // Once mode writes work again, the retry returns sys_fan1 to BIOS and keeps it handed back.
    r.chip.set_drop_mode_writes(false);
    r.chip.set_drop_duty_writes(false);
    for s in 1..=5 {
        r.fans.tick(t0 + Duration::from_secs(s));
    }
    assert!(!r.chip.manual(SYS_FAN1), "retry must hand sys_fan1 back to BIOS");
    assert!(header(&r.fans.status(), "sys_fan1").on_bios);
    let saved = store::load_bios_state(&paths::bios_state_path(r.dir.path())).unwrap();
    assert!(!saved.headers.contains_key("sys_fan1"), "bios-state.json drops sys_fan1 once confirmed");
    // Wait another tick to ensure the safety handback stays sticky (not driven back to manual).
    r.fans.tick(t0 + Duration::from_secs(6));
    assert!(!r.chip.manual(SYS_FAN1), "safety handback must stay sticky after retry succeeds");
}

#[test]
fn issue923_a137_failed_user_bios_release_keeps_state_and_retries() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    assert!(r.chip.manual(SYS_FAN1));

    r.chip.set_drop_mode_writes(true);
    r.fans.set_header_mode("sys_fan1", FanMode::Bios, t0).unwrap();
    assert!(r.chip.manual(SYS_FAN1));
    assert!(!header(&r.fans.status(), "sys_fan1").on_bios);
    let saved = store::load_bios_state(&paths::bios_state_path(r.dir.path())).unwrap();
    assert!(saved.headers.contains_key("sys_fan1"), "bios-state.json must keep sys_fan1 while release failed: {saved:?}");

    r.chip.set_drop_mode_writes(false);
    for s in 1..=5 {
        r.fans.tick(t0 + Duration::from_secs(s));
    }
    assert!(!r.chip.manual(SYS_FAN1), "retry must return sys_fan1 to BIOS");
    assert!(header(&r.fans.status(), "sys_fan1").on_bios);
    let saved = store::load_bios_state(&paths::bios_state_path(r.dir.path())).unwrap();
    assert!(!saved.headers.contains_key("sys_fan1"));
}

#[test]
fn issue923_a140_gpu_only_restore_fails_when_saved_state_names_board_headers() {
    let dir = tempfile::tempdir().unwrap();
    let state_path = paths::bios_state_path(dir.path());
    let mut saved = store::BiosState::default();
    saved.headers.insert("sys_fan1".into(), store::SavedHeader { manual: false, duty_percent: Some(40) });
    saved.headers.insert("gpu_fan1".into(), store::SavedHeader { manual: false, duty_percent: Some(30) });
    store::save_bios_state(&state_path, &saved).unwrap();

    use crate::gpu_fans::GpuFanApi;
    let mut gpu = crate::fakes::FakeGpuFans::new(1);
    gpu.set_speed(0, 60).unwrap();
    let mut chip = crate::gpu_fans::CompositeChip::new(None, Some(Box::new(gpu.clone())));
    let res = FanController::restore_from_file(dir.path(), &mut chip, |_| true);
    assert!(res.is_err(), "restore_from_file must fail when sys_fan1 was not restored: {res:?}");
    assert!(state_path.exists(), "bios-state.json must be kept when board headers were not restored");
    assert!(!gpu.manual_of(0), "the GPU fan that IS present must still be restored");

    // Same for FanController::restore_all at startup/stop.
    let mut fans = FanController::new(
        dir.path().to_path_buf(),
        Some(Box::new(crate::gpu_fans::CompositeChip::new(None, Some(Box::new(gpu.clone()))))),
        Some("NCT missing".into()),
        BTreeMap::new(),
        FansFile::default(),
    );
    fans.set_state_trusted(true);
    assert!(!fans.restore_all("test"), "restore_all must return false when sys_fan1 is missing");
    assert!(state_path.exists(), "bios-state.json must be kept by restore_all");

    // A GPU-only machine whose state names only gpu_fan1 still restores cleanly.
    let mut gpu_only = store::BiosState::default();
    gpu_only.headers.insert("gpu_fan1".into(), store::SavedHeader { manual: false, duty_percent: Some(30) });
    store::save_bios_state(&state_path, &gpu_only).unwrap();
    let mut chip2 = crate::gpu_fans::CompositeChip::new(None, Some(Box::new(gpu.clone())));
    assert_eq!(FanController::restore_from_file(dir.path(), &mut chip2, |_| true).unwrap(), 1);
    assert!(!state_path.exists(), "bios-state.json is removed when every saved header was restored");

    // F3: a missing GPU header alone (card replaced or NVML gone) must NOT block uninstall/restore.
    let mut missing_gpu = store::BiosState::default();
    missing_gpu.headers.insert("gpu_fan1".into(), store::SavedHeader { manual: false, duty_percent: Some(30) });
    store::save_bios_state(&state_path, &missing_gpu).unwrap();
    let nct = FakeChip::new(MSI_ALT1_MAP);
    let mut board_only = Nct6687::detect(nct.clone(), MSI_ALT1_MAP).unwrap();
    assert!(
        FanController::restore_from_file(dir.path(), &mut board_only, |_| true).is_ok(),
        "missing GPU header must not block restore_from_file"
    );
    assert!(!state_path.exists(), "bios-state.json must be removed when only a GPU header was missing");

    store::save_bios_state(&state_path, &missing_gpu).unwrap();
    let mut board_fans = FanController::new(
        dir.path().to_path_buf(),
        Some(Box::new(Nct6687::detect(nct, MSI_ALT1_MAP).unwrap())),
        None,
        BTreeMap::new(),
        FansFile::default(),
    );
    board_fans.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
    board_fans.set_state_trusted(true);
    assert!(board_fans.restore_all("test"), "missing GPU header must not fail restore_all");
    assert!(!state_path.exists(), "bios-state.json must be removed by restore_all when only GPU header was missing");
}

#[test]
fn issue923_a144_unrelated_save_does_not_retake_a_handed_back_fan() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    assert!(r.chip.manual(SYS_FAN1));

    // Trigger safety handback on sys_fan1.
    r.chip.set_drop_duty_writes(true);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 70 }, t0).unwrap();
    assert!(!r.chip.manual(SYS_FAN1), "safety handback returned sys_fan1 to BIOS");
    assert!(header(&r.fans.status(), "sys_fan1").override_reason.is_some());

    // Hardware stops dropping writes; now save unrelated settings via put_config.
    r.chip.set_drop_duty_writes(false);
    let mut boot_cfg = r.fans.config().clone();
    boot_cfg.boot_color = Some(canvas_proto::Rgb8 { r: 10, g: 20, b: 30 });
    r.fans.put_config(boot_cfg, t0 + Duration::from_secs(1)).unwrap();
    assert!(!r.chip.manual(SYS_FAN1), "boot color save must not re-engage a handed-back fan");
    assert!(header(&r.fans.status(), "sys_fan1").override_reason.is_some());

    // Save a non-active profile and push the whole config (what the daemon does).
    let quiet = FanProfile {
        name: "Quiet".into(),
        rev: 0,
        headers: BTreeMap::from([("cpu_fan".into(), FanMode::Fixed { percent: 40 })]),
    };
    r.fans.put_profile(quiet, t0 + Duration::from_secs(2)).unwrap();
    let whole = r.fans.config().clone();
    r.fans.put_config(whole, t0 + Duration::from_secs(2)).unwrap();
    assert!(!r.chip.manual(SYS_FAN1), "non-active profile save must not re-engage a handed-back fan");
    assert!(header(&r.fans.status(), "sys_fan1").override_reason.is_some());

    // Rename the active profile, as the daemon does: one whole config, the same modes (#473).
    let mut renamed = r.fans.config().clone();
    let was = renamed.active_profile.clone();
    renamed.profiles.iter_mut().find(|p| p.name == was).unwrap().name = "Gaming".into();
    renamed.active_profile = "Gaming".into();
    r.fans.put_config(renamed, t0 + Duration::from_secs(2)).unwrap();
    assert_eq!(r.fans.status().active_profile, "Gaming");
    assert!(!r.chip.manual(SYS_FAN1), "a rename must not re-engage a handed-back fan");
    assert!(header(&r.fans.status(), "sys_fan1").override_reason.is_some());

    // A real switch to another profile still applies it.
    let mut switched = r.fans.config().clone();
    switched.profiles.iter_mut().find(|p| p.name == "Quiet").unwrap().headers =
        BTreeMap::from([("sys_fan1".into(), FanMode::Fixed { percent: 60 })]);
    switched.active_profile = "Quiet".into();
    r.fans.put_config(switched, t0 + Duration::from_secs(2)).unwrap();
    assert!(r.chip.manual(SYS_FAN1), "a switch applies the other profile");

    // Explicit apply of sys_fan1 clears the handback and drives it again.
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0 + Duration::from_secs(3)).unwrap();
    assert!(r.chip.manual(SYS_FAN1), "explicit apply re-engages sys_fan1");
}

#[test]
fn issue923_f4_stuck_retries_continue_every_30s_quietly_until_recovered() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
    r.chip.set_drop_mode_writes(true);
    r.fans.set_header_mode("sys_fan1", FanMode::Bios, t0).unwrap();
    let mode_writes_at_start = r.chip.writes_log().iter().filter(|(reg, _)| *reg == SYS_MODE_REG).count();

    // Tick for 300 s while mode writes keep failing: 3 fast tries (1, 2, 3 s), then every 30 s
    // (4, 34, 64, 94, 124, 154, 184, 214, 244, 274 s) = 13 retries.
    let (_, log) = crate::test_logs::captured(|| {
        for s in 1..=300 {
            r.fans.tick(t0 + Duration::from_secs(s));
        }
    });
    let after_300 = r.chip.writes_log().iter().filter(|(reg, _)| *reg == SYS_MODE_REG).count();
    let retries_done = after_300 - mode_writes_at_start;
    assert_eq!(
        retries_done,
        13,
        "must keep retrying: 3 fast then every 30 s for as long as stuck"
    );
    assert!(!header(&r.fans.status(), "sys_fan1").on_bios);
    let warn_count = log.lines().filter(|l| l.contains("WARN") || l.contains("ERROR")).count();
    assert!(
        warn_count <= 2,
        "slow retries must not flood WARN/ERROR (got {warn_count}):\n{log}"
    );

    // Once hardware recovers after 300 s, the next slow retry (304 s) returns the fan to BIOS.
    r.chip.set_drop_mode_writes(false);
    r.fans.tick(t0 + Duration::from_secs(304));
    assert!(!r.chip.manual(SYS_FAN1), "slow retry after recovery must return sys_fan1 to BIOS");
    assert!(header(&r.fans.status(), "sys_fan1").on_bios);

    // An explicit choice of BIOS still tries immediately.
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0 + Duration::from_secs(305)).unwrap();
    r.chip.set_drop_mode_writes(true);
    r.fans.set_header_mode("sys_fan1", FanMode::Bios, t0 + Duration::from_secs(306)).unwrap();
    r.chip.set_drop_mode_writes(false);
    r.fans.set_header_mode("sys_fan1", FanMode::Bios, t0 + Duration::from_secs(306)).unwrap();
    assert!(!r.chip.manual(SYS_FAN1));
    assert!(header(&r.fans.status(), "sys_fan1").on_bios);
}

#[test]
fn issue923_f5_leaving_hold_with_unconfirmed_map_schedules_stuck_retry() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    // Leave sys_fan1 manual from an earlier run.
    let mut prev = Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap();
    prev.write_duty_percent(SYS_FAN1, 55).unwrap();
    assert!(chip.manual(SYS_FAN1));

    // Start with unconfirmed map and failing mode writes inside safe start hold.
    chip.set_drop_mode_writes(true);
    save_record(&dir, &["sys_fan1"]);
    let mut fans = FanController::new(
        dir.path().to_path_buf(),
        Some(Box::new(Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap())),
        None,
        BTreeMap::new(),
        FansFile::default(),
    );
    fans.set_state_trusted(true);
    fans.startup_in_mode(t0, true);
    assert!(fans.hold_active());
    assert!(!header(&fans.status(), "sys_fan1").on_bios);

    // Leave safe start while the map is unconfirmed and hardware recovers: retry must still run.
    fans.leave_hold(t0 + Duration::from_secs(1));
    assert!(!fans.hold_active());
    assert!(!fans.writes_allowed());
    chip.set_drop_mode_writes(false);
    for s in 2..=5 {
        fans.tick(t0 + Duration::from_secs(s));
    }
    assert!(!chip.manual(SYS_FAN1), "leaving hold with unconfirmed map must schedule stuck retry");
    assert!(header(&fans.status(), "sys_fan1").on_bios);
}

/// A fan safe start could not release follows the profile again when safe start ends: no later
/// retry may hand it to the motherboard while the status shows the profile's mode.
#[test]
fn issue923_leaving_hold_keeps_driving_a_fan_the_hold_could_not_release() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let mut fans = FanController::new(
        dir.path().to_path_buf(),
        Some(Box::new(Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap())),
        None,
        BTreeMap::new(),
        FansFile::default(),
    );
    fans.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
    fans.startup(t0);
    fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 60 }, t0).unwrap();
    assert!(chip.manual(SYS_FAN1));

    chip.set_drop_mode_writes(true);
    fans.enter_hold(t0 + Duration::from_secs(1));
    assert!(chip.manual(SYS_FAN1), "the release failed");
    assert!(header(&fans.status(), "sys_fan1").override_reason.is_some());
    fans.leave_hold(t0 + Duration::from_secs(2));
    chip.set_drop_mode_writes(false);
    for s in 3..=40 {
        fans.tick(t0 + Duration::from_secs(s));
    }
    assert!(chip.manual(SYS_FAN1), "the profile drives sys_fan1 again");
    let status = fans.status();
    assert!(!header(&status, "sys_fan1").on_bios);
    assert_eq!(header(&status, "sys_fan1").pwm_percent, Some(60));
}

/// The note that a fan could not be handed back goes once safe start did hand it back.
#[test]
fn issue922_a_release_that_works_later_clears_its_failure_note() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let mut fans = FanController::new(
        dir.path().to_path_buf(),
        Some(Box::new(Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap())),
        None,
        BTreeMap::new(),
        FansFile::default(),
    );
    fans.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
    fans.startup(t0);
    fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 60 }, t0).unwrap();
    chip.set_drop_mode_writes(true);
    fans.enter_hold(t0 + Duration::from_secs(1));
    chip.set_drop_mode_writes(false);
    fans.tick(t0 + Duration::from_secs(3));
    let status = fans.status();
    assert!(header(&status, "sys_fan1").on_bios);
    assert_eq!(header(&status, "sys_fan1").override_reason, None);
}

/// The driver may show the new mode a moment after it took the call, or never answer the read:
/// both are a hand-back that worked.
#[test]
fn issue923_a_late_or_missing_mode_read_is_no_failed_handback() {
    let gpu = crate::fakes::FakeGpuFans::new(1);
    let mut chip = crate::gpu_fans::CompositeChip::new(None, Some(Box::new(gpu.clone())));
    gpu.set_policy_lag_reads(3);
    assert_eq!(FanController::restore_chip_only(&mut chip).unwrap(), 1);
    gpu.set_policy_lag_reads(0);
    gpu.set_fail_policy(true);
    assert_eq!(FanController::restore_chip_only(&mut chip).unwrap(), 1);
    // A card that said "manual" and then stopped answering has not confirmed anything.
    gpu.set_policy_lag_reads(1);
    assert!(FanController::restore_chip_only(&mut chip).is_err());
}

/// A fan handed back for safety says why again once safe start's failed release has worked.
#[test]
fn issue922_a_safety_reason_survives_a_release_that_failed_once() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let mut fans = FanController::new(
        dir.path().to_path_buf(),
        Some(Box::new(Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap())),
        None,
        BTreeMap::new(),
        FansFile::default(),
    );
    fans.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
    fans.startup(t0);
    fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 60 }, t0).unwrap();
    // The chip stops taking duty writes: the safety logic hands the fan back.
    chip.set_drop_duty_writes(true);
    fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 70 }, t0).unwrap();
    chip.set_drop_duty_writes(false);
    let reason = header(&fans.status(), "sys_fan1").override_reason.clone();
    assert!(reason.as_deref().is_some_and(|r| r.starts_with("write failed")), "{reason:?}");

    let mut other = Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap();
    other.write_duty_percent(SYS_FAN1, 60).unwrap();
    chip.set_drop_mode_writes(true);
    fans.enter_hold(t0 + Duration::from_secs(1));
    assert!(header(&fans.status(), "sys_fan1").override_reason.clone().unwrap().contains("could not return"));
    chip.set_drop_mode_writes(false);
    fans.tick(t0 + Duration::from_secs(3));
    let status = fans.status();
    assert!(header(&status, "sys_fan1").on_bios);
    assert_eq!(header(&status, "sys_fan1").override_reason, reason);
}

/// A damaged record does not block an uninstall when every motherboard header was handed back.
#[test]
fn issue923_a_damaged_record_blocks_the_restore_only_without_the_board_chip() {
    let dir = tempfile::tempdir().unwrap();
    let path = paths::bios_state_path(dir.path());
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"{ cut").unwrap();
    let gpu = crate::fakes::FakeGpuFans::new(1);
    let mut gpu_only = crate::gpu_fans::CompositeChip::new(None, Some(Box::new(gpu)));
    assert!(FanController::restore_from_file(dir.path(), &mut gpu_only, |_| true).is_err());
    assert!(path.exists());
    let mut board = Nct6687::detect(FakeChip::new(MSI_ALT1_MAP), MSI_ALT1_MAP).unwrap();
    assert!(FanController::restore_from_file(dir.path(), &mut board, |_| true).is_ok());
    assert!(!path.exists());
}

#[test]
fn issue923_handback_stays_stuck_until_read_confirms_bios() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let nct = FakeChip::new(MSI_ALT1_MAP);
    let gpu = crate::fakes::FakeGpuFans::new(1);
    let chip = crate::gpu_fans::CompositeChip::new(
        Some(Box::new(Nct6687::detect(nct, MSI_ALT1_MAP).unwrap())),
        Some(Box::new(gpu.clone())),
    );
    let mut fans = FanController::new(
        dir.path().to_path_buf(),
        Some(Box::new(chip)),
        None,
        BTreeMap::new(),
        FansFile::default(),
    );
    fans.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
    fans.startup(t0);
    fans.set_header_mode("gpu_fan1", FanMode::Fixed { percent: 60 }, t0).unwrap();
    assert!(gpu.manual_of(0));

    // Driver returns Ok(()) from set_default without leaving manual mode.
    gpu.set_drop_set_default(true);
    fans.set_header_mode("gpu_fan1", FanMode::Bios, t0).unwrap();
    assert!(gpu.manual_of(0));
    let status = fans.status();
    let h = header(&status, "gpu_fan1");
    assert!(!h.on_bios, "unconfirmed GPU handback must stay marked not on BIOS: {h:?}");

    // Once set_default truly takes effect, the next retry confirms via read_manual and clears stuck.
    gpu.set_drop_set_default(false);
    fans.tick(t0 + Duration::from_secs(1));
    assert!(!gpu.manual_of(0));
    assert!(header(&fans.status(), "gpu_fan1").on_bios);
}

// ---- Issue #923 PR 2: safety latches across Fixed <-> Curve switches ----

#[test]
fn issue923_a145_fixed_to_cpu_curve_keeps_ceiling_latch() {
    let t0 = Instant::now();
    let mut r = rig(FansFile::default(), t0);
    r.fans.set_rated(Some("AMD Ryzen 7 7800X3D 8-Core Processor"), Some(91.0));
    let cpu_ceiling = r
        .fans
        .status()
        .hot
        .iter()
        .find(|s| s.kind == canvas_proto::fans::HotKind::Cpu)
        .unwrap()
        .ceiling_c;

    // Drive Fixed at the CPU ceiling so ceiling_latched engages (100 %).
    r.cpu.set(Some(cpu_ceiling));
    r.fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 40 }, t0).unwrap();
    r.fans.tick(t0 + Duration::from_secs(1));
    assert_eq!(header(&r.fans.status(), "sys_fan1").pwm_percent, Some(100));

    // CPU drops just below the ceiling; switch to a CPU curve that asks for 40 %.
    r.cpu.set(Some(cpu_ceiling - 1.0));
    r.fans.tick(t0 + Duration::from_secs(2));
    let curve = FanMode::Curve {
        source: TempSource::Cpu,
        points: vec![point(30.0, 40), point(100.0, 40)],
    };
    r.fans.set_header_mode("sys_fan1", curve, t0 + Duration::from_secs(3)).unwrap();
    assert_eq!(
        header(&r.fans.status(), "sys_fan1").pwm_percent,
        Some(100),
        "Fixed -> CPU Curve must keep the CPU ceiling latch until the hold ends"
    );
    let reason = header(&r.fans.status(), "sys_fan1").override_reason.clone().unwrap_or_default();
    assert!(reason.contains("safety ceiling"), "reason should still report the ceiling: {reason}");
}

#[test]
fn issue923_a145_gpu_curve_to_fixed_does_not_keep_gpu_ceiling_latch() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let cpu = FakeTemp::new(40.0);
    let gpu = FakeTemp::new(40.0);
    let chip_box: Box<dyn FanChip> = Box::new(Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap());
    let temps: BTreeMap<TempSource, Box<dyn TempReader>> = BTreeMap::from([
        (TempSource::Cpu, Box::new(cpu.clone()) as Box<dyn TempReader>),
        (TempSource::Gpu, Box::new(gpu.clone()) as Box<dyn TempReader>),
    ]);
    let mut fans = FanController::new(
        dir.path().to_path_buf(),
        Some(chip_box),
        None,
        temps,
        FansFile::default(),
    );
    fans.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
    fans.set_rated(Some("AMD Ryzen 7 7800X3D 8-Core Processor"), Some(91.0));
    fans.startup(t0);
    let gpu_ceiling = fans
        .status()
        .hot
        .iter()
        .find(|s| s.kind == canvas_proto::fans::HotKind::Gpu)
        .unwrap()
        .ceiling_c;

    // GPU curve hits the GPU ceiling (CPU is cool at 40 C).
    gpu.set(Some(gpu_ceiling));
    let curve = FanMode::Curve {
        source: TempSource::Gpu,
        points: vec![point(30.0, 40), point(100.0, 40)],
    };
    fans.set_header_mode("sys_fan1", curve, t0).unwrap();
    fans.tick(t0 + Duration::from_secs(1));
    assert_eq!(header(&fans.status(), "sys_fan1").pwm_percent, Some(100));

    // Switch to Fixed (which reads CPU, still cool at 40 C): must NOT mislabel GPU latch as CPU.
    fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 40 }, t0 + Duration::from_secs(2)).unwrap();
    let status = fans.status();
    let h = header(&status, "sys_fan1");
    assert_eq!(
        h.pwm_percent,
        Some(40),
        "GPU Curve -> Fixed with cool CPU must reset the GPU latch: {h:?}"
    );
}

// ---- Issue #922 PR 3: one failing fan stops the rest ----

/// Delegates to `inner` and fails `set_manual(ch, false)` only for `fail_ch`.
struct FailOneRestore {
    inner: Box<dyn FanChip>,
    fail_ch: usize,
    fail: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl FanChip for FailOneRestore {
    fn mode_registers(&mut self) -> std::io::Result<Vec<(u16, u8)>> {
        self.inner.mode_registers()
    }
    fn config_idle(&mut self) -> std::io::Result<bool> {
        self.inner.config_idle()
    }
    fn chip_name(&self) -> String { self.inner.chip_name() }
    fn map_name(&self) -> &'static str { self.inner.map_name() }
    fn channels(&self) -> &'static [crate::chip::Channel] { self.inner.channels() }
    fn board_sensor_names(&self) -> &'static [&'static str] { self.inner.board_sensor_names() }
    fn read_rpm(&mut self, ch: usize) -> std::io::Result<Option<u32>> { self.inner.read_rpm(ch) }
    fn read_duty_percent(&mut self, ch: usize) -> std::io::Result<Option<u8>> { self.inner.read_duty_percent(ch) }
    fn read_manual(&mut self, ch: usize) -> std::io::Result<bool> { self.inner.read_manual(ch) }
    fn set_manual(&mut self, ch: usize, manual: bool) -> std::io::Result<()> {
        if !manual && ch == self.fail_ch && self.fail.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(std::io::Error::other("injected single-header restore failure"));
        }
        self.inner.set_manual(ch, manual)
    }
    fn write_duty_percent(&mut self, ch: usize, percent: u8) -> std::io::Result<()> {
        self.inner.write_duty_percent(ch, percent)
    }
    fn min_duty_percent(&self, ch: usize) -> u8 { self.inner.min_duty_percent(ch) }
    fn read_board_temp(&mut self, name: &str) -> std::io::Result<Option<f32>> { self.inner.read_board_temp(name) }
}

#[test]
fn issue922_a018_restore_chip_only_continues_past_first_failure() {
    use crate::gpu_fans::GpuFanApi;
    let nct = FakeChip::new(MSI_ALT1_MAP);
    let mut gpu = crate::fakes::FakeGpuFans::new(1);
    let mut inner = crate::gpu_fans::CompositeChip::new(
        Some(Box::new(Nct6687::detect(nct.clone(), MSI_ALT1_MAP).unwrap())),
        Some(Box::new(gpu.clone())),
    );
    // Put sys_fan1 and gpu_fan1 into manual mode first.
    inner.write_duty_percent(SYS_FAN1, 60).unwrap();
    gpu.set_speed(0, 60).unwrap();
    assert!(nct.manual(SYS_FAN1) && gpu.manual_of(0));

    let fail = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let mut chip = FailOneRestore { inner: Box::new(inner), fail_ch: CPU_FAN, fail };
    let res = FanController::restore_chip_only(&mut chip);
    assert!(res.is_err(), "restore_chip_only must still report the cpu_fan failure: {res:?}");
    assert!(!nct.manual(SYS_FAN1), "sys_fan1 after the failing cpu_fan must still be restored");
    assert!(!gpu.manual_of(0), "gpu_fan1 after the failing cpu_fan must still be restored");
}

#[test]
fn issue922_a142_hot_limit_save_works_when_gpu_or_board_is_missing() {
    let t0 = Instant::now();
    // Case 1: profile names gpu_fan1 and gpu_fan2, card now reports only gpu_fan1.
    let mut cfg = FansFile::default();
    cfg.profiles[0].headers.insert("gpu_fan1".into(), FanMode::Fixed { percent: 50 });
    cfg.profiles[0].headers.insert("gpu_fan2".into(), FanMode::Fixed { percent: 55 });
    let dir = tempfile::tempdir().unwrap();
    let nct = FakeChip::new(MSI_ALT1_MAP);
    let gpu = crate::fakes::FakeGpuFans::new(1);
    let chip = crate::gpu_fans::CompositeChip::new(
        Some(Box::new(Nct6687::detect(nct, MSI_ALT1_MAP).unwrap())),
        Some(Box::new(gpu)),
    );
    let mut fans = FanController::new(dir.path().to_path_buf(), Some(Box::new(chip)), None, BTreeMap::new(), cfg.clone());
    fans.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
    fans.startup(t0);
    let mut updated = fans.config().clone();
    updated.hot_limits.cpu_c = Some(72.0);
    fans.put_config(updated, t0).unwrap();
    assert_eq!(fans.config().hot_limits.cpu_c, Some(72.0));
    assert_eq!(fans.config().profiles[0].headers.get("gpu_fan2"), Some(&FanMode::Fixed { percent: 55 }));

    // Case 2 (mirror): profile names sys_fan1, NCT absent, GPU works.
    let mut cfg2 = FansFile::default();
    cfg2.profiles[0].headers.insert("sys_fan1".into(), FanMode::Fixed { percent: 50 });
    let dir2 = tempfile::tempdir().unwrap();
    let gpu2 = crate::fakes::FakeGpuFans::new(1);
    let chip2 = crate::gpu_fans::CompositeChip::new(None, Some(Box::new(gpu2)));
    let mut fans2 = FanController::new(
        dir2.path().to_path_buf(),
        Some(Box::new(chip2)),
        Some("NCT missing".into()),
        BTreeMap::new(),
        cfg2,
    );
    fans2.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
    fans2.startup(t0);
    let mut updated2 = fans2.config().clone();
    updated2.hot_limits.gpu_c = Some(75.0);
    fans2.put_config(updated2, t0).unwrap();
    assert_eq!(fans2.config().hot_limits.gpu_c, Some(75.0));
    assert_eq!(fans2.config().profiles[0].headers.get("sys_fan1"), Some(&FanMode::Fixed { percent: 50 }));
}

#[test]
fn issue922_a143_one_failed_startup_restore_skips_only_that_fan_and_retries() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    let fail = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let boxed: Box<dyn FanChip> = Box::new(FailOneRestore {
        inner: Box::new(Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap()),
        fail_ch: CPU_FAN,
        fail: fail.clone(),
    });
    let mut config = FansFile::default();
    config.profiles[0].headers.insert("cpu_fan".into(), FanMode::Fixed { percent: 60 });
    config.profiles[0].headers.insert("sys_fan1".into(), FanMode::Fixed { percent: 55 });
    let temps: BTreeMap<TempSource, Box<dyn TempReader>> =
        BTreeMap::from([(TempSource::Cpu, Box::new(FakeTemp::new(40.0)) as Box<dyn TempReader>)]);
    let mut fans = FanController::new(dir.path().to_path_buf(), Some(boxed), None, temps, config);
    fans.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
    fans.startup(t0);

    // sys_fan1 restored cleanly so it should follow the profile.
    assert!(chip.manual(SYS_FAN1), "healthy sys_fan1 must still follow the profile");
    // cpu_fan failed startup restore so it stays marked not on BIOS with a reason.
    let status = fans.status();
    let cpu = header(&status, "cpu_fan");
    assert!(!cpu.on_bios, "failed cpu_fan must stay marked not on BIOS: {cpu:?}");
    assert!(cpu.override_reason.is_some(), "failed cpu_fan must say why it is held: {cpu:?}");

    // Once cpu_fan stops failing, the retry confirms BIOS and applies the active profile (F2).
    fail.store(false, std::sync::atomic::Ordering::SeqCst);
    for s in 1..=5 {
        fans.tick(t0 + Duration::from_secs(s));
    }
    assert!(chip.manual(CPU_FAN), "startup-deferred cpu_fan must follow the active profile once retry confirms BIOS");
    assert!(!header(&fans.status(), "cpu_fan").on_bios);
    assert!(header(&fans.status(), "cpu_fan").override_reason.is_none());
}

#[test]
fn issue922_f1_startup_keeps_unconfirmed_entries_in_bios_state() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let state_path = paths::bios_state_path(dir.path());
    // Killed with cpu_fan and sys_fan1 manual (and an extra board header not on this chip).
    let mut previous = store::BiosState::default();
    previous.headers.insert("cpu_fan".into(), store::SavedHeader { manual: true, duty_percent: Some(50) });
    previous.headers.insert("sys_fan1".into(), store::SavedHeader { manual: true, duty_percent: Some(55) });
    previous.headers.insert("extra_board_fan".into(), store::SavedHeader { manual: true, duty_percent: Some(40) });
    store::save_bios_state(&state_path, &previous).unwrap();

    let chip = FakeChip::new(MSI_ALT1_MAP);
    let fail = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let boxed: Box<dyn FanChip> = Box::new(FailOneRestore {
        inner: Box::new(Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap()),
        fail_ch: CPU_FAN,
        fail: fail.clone(),
    });
    let mut config = FansFile::default();
    config.profiles[0].headers.insert("sys_fan1".into(), FanMode::Fixed { percent: 55 });
    let temps: BTreeMap<TempSource, Box<dyn TempReader>> =
        BTreeMap::from([(TempSource::Cpu, Box::new(FakeTemp::new(40.0)) as Box<dyn TempReader>)]);
    let mut fans = FanController::new(dir.path().to_path_buf(), Some(boxed), None, temps, config);
    fans.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
    fans.set_state_trusted(true);
    fans.startup(t0);

    // Engaging sys_fan1 must NOT erase cpu_fan or extra_board_fan from bios-state.json.
    let after_startup = store::load_bios_state(&state_path).unwrap();
    assert!(after_startup.headers.contains_key("sys_fan1"), "{after_startup:?}");
    assert!(after_startup.headers.contains_key("cpu_fan"), "failed cpu_fan must stay in bios-state.json: {after_startup:?}");
    assert!(after_startup.headers.contains_key("extra_board_fan"), "missing board header must stay in bios-state.json: {after_startup:?}");

    // Setting sys_fan1 back to BIOS must NOT delete bios-state.json while cpu_fan and extra_board_fan remain.
    fans.set_header_mode("sys_fan1", FanMode::Bios, t0 + Duration::from_secs(1)).unwrap();
    assert!(state_path.exists(), "bios-state.json must survive sys_fan1 returning to BIOS");
    let after_bios = store::load_bios_state(&state_path).unwrap();
    assert!(!after_bios.headers.contains_key("sys_fan1"));
    assert!(after_bios.headers.contains_key("cpu_fan"), "{after_bios:?}");
    assert!(after_bios.headers.contains_key("extra_board_fan"), "{after_bios:?}");
}

// ---- #1085: an unconfirmed board is written to only to undo what this service did ----

/// Another program holds `header` at a manual speed.
fn held_by_another_program(chip: &FakeChip, header: usize) {
    Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap().write_duty_percent(header, 55).unwrap();
}

fn save_record(dir: &TempDir, headers: &[&str]) {
    let mut state = store::BiosState::default();
    for id in headers {
        state.headers.insert((*id).to_string(), store::SavedHeader { manual: false, duty_percent: Some(40) });
    }
    store::save_bios_state(&paths::bios_state_path(dir.path()), &state).unwrap();
}

/// A controller on an unconfirmed board, not yet started.
fn unconfirmed_unstarted(dir: &TempDir, chip: &FakeChip) -> FanController {
    let chip_box: Box<dyn FanChip> = Box::new(Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap());
    FanController::new(dir.path().to_path_buf(), Some(chip_box), None, BTreeMap::new(), FansFile::default())
}

#[test]
fn an_unconfirmed_board_with_no_record_gets_no_register_write() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    held_by_another_program(&chip, SYS_FAN1);
    let before = chip.writes_log().len();
    let mut fans = controller_with(&dir, &chip, &FakeTemp::new(55.0), FansFile::default(), t0, None);
    for s in 1..=70 {
        fans.tick(t0 + Duration::from_secs(s));
    }
    assert!(fans.restore_all("service stop"));
    assert_eq!(chip.writes_log().len(), before, "no register was written");
    assert!(chip.manual(SYS_FAN1), "the other program's setting stands");
}

#[test]
fn an_unconfirmed_board_hands_back_only_the_recorded_header() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    held_by_another_program(&chip, SYS_FAN1);
    held_by_another_program(&chip, CPU_FAN);
    save_record(&dir, &["sys_fan1"]);
    let mut fans = unconfirmed_unstarted(&dir, &chip);
    fans.set_state_trusted(true);
    fans.startup(t0);
    assert!(!chip.manual(SYS_FAN1), "the recorded header is handed back");
    assert!(chip.manual(CPU_FAN), "the other program's setting stands");
    assert!(!paths::bios_state_path(dir.path()).exists(), "the record is gone");
}

#[test]
fn an_unconfirmed_board_with_an_unreadable_record_hands_every_header_back() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    held_by_another_program(&chip, SYS_FAN1);
    held_by_another_program(&chip, CPU_FAN);
    std::fs::write(paths::bios_state_path(dir.path()), b"{ cut").unwrap();
    let mut fans = unconfirmed_unstarted(&dir, &chip);
    fans.set_state_trusted(true);
    fans.startup(t0);
    assert!(!chip.manual(SYS_FAN1) && !chip.manual(CPU_FAN), "the file proves a header was taken over");
}

#[test]
fn an_unconfirmed_board_with_an_untrusted_record_hands_every_header_back() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    held_by_another_program(&chip, SYS_FAN1);
    held_by_another_program(&chip, CPU_FAN);
    save_record(&dir, &["sys_fan1"]);
    let mut fans = unconfirmed_unstarted(&dir, &chip);
    fans.set_state_trusted(false);
    fans.startup(t0);
    assert!(!chip.manual(SYS_FAN1) && !chip.manual(CPU_FAN));
}

#[test]
fn safe_start_on_an_unconfirmed_board_writes_nothing_and_claims_nothing() {
    let t0 = Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    held_by_another_program(&chip, SYS_FAN1);
    let before = chip.writes_log().len();
    let mut fans = unconfirmed_unstarted(&dir, &chip);
    fans.startup_in_mode(t0, true);
    for s in 1..=70 {
        fans.tick(t0 + Duration::from_secs(s));
    }
    assert_eq!(chip.writes_log().len(), before, "no register was written");
    assert!(chip.manual(SYS_FAN1));
    assert_eq!(fans.fans_on_bios(), None);
    assert!(fans.status().read_only, "the daemon then claims neither way");
}

#[test]
fn restore_from_file_on_an_unconfirmed_board_with_no_record_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    held_by_another_program(&chip, SYS_FAN1);
    let before = chip.writes_log().len();
    let mut open = Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap();
    assert_eq!(FanController::restore_from_file(dir.path(), &mut open, |_| false).unwrap(), 0);
    assert_eq!(chip.writes_log().len(), before, "no register was written");
    assert!(chip.manual(SYS_FAN1));
}

#[test]
fn restore_from_file_on_an_unconfirmed_board_restores_the_recorded_header() {
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    held_by_another_program(&chip, SYS_FAN1);
    held_by_another_program(&chip, CPU_FAN);
    save_record(&dir, &["sys_fan1"]);
    let mut open = Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap();
    assert_eq!(FanController::restore_from_file(dir.path(), &mut open, |_| false).unwrap(), 1);
    assert!(!chip.manual(SYS_FAN1));
    assert!(chip.manual(CPU_FAN), "the other program's setting stands");
    assert!(!paths::bios_state_path(dir.path()).exists());
}

#[test]
fn restore_from_file_on_an_unconfirmed_board_with_a_damaged_record_restores_every_header() {
    let dir = tempfile::tempdir().unwrap();
    let chip = FakeChip::new(MSI_ALT1_MAP);
    held_by_another_program(&chip, SYS_FAN1);
    held_by_another_program(&chip, CPU_FAN);
    std::fs::write(paths::bios_state_path(dir.path()), b"{ cut").unwrap();
    let mut open = Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap();
    FanController::restore_from_file(dir.path(), &mut open, |_| false).unwrap();
    assert!(!chip.manual(SYS_FAN1) && !chip.manual(CPU_FAN));
}
