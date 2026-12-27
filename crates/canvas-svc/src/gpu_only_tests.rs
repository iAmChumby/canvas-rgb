//! Issue #925: graphics fans with no motherboard fan chip, through the service's own startup and
//! pipe requests, over `FakeGpuFans`. Nothing here opens hardware.

use crate::app::{build_core, check_confirmation, secure_boot, Deps};
use crate::chip::{FanChip, Nct6687, MSI_ALT1_MAP};
use crate::fakes::{FakeChip, FakeGpuFans, FakeLauncher, FakeProcesses, FakeSpawner, FakeTemp};
use crate::fans::{no_board_chip_reason, RESUME_GRACE};
use crate::gpu_fans::{CompositeChip, NVML_ONLY_MAP};
use crate::hardware::Hardware;
use crate::paths;
use crate::secure::SecureDir;
use crate::service::{Core, PowerEvent};
use crate::store;
use crate::temps::TempReader;
use canvas_proto::fans::{ChipProblem, CurvePoint, FanHeaderStatus, FanMode, FanProfile, TempSource};
use canvas_proto::pipe::{PipeRequest, PipeResponse};
use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};
use tempfile::TempDir;

struct Trusting;

impl SecureDir for Trusting {
    fn secure(&mut self, _dir: &Path) -> io::Result<()> {
        Ok(())
    }

    fn trusted(&self, _path: &Path) -> bool {
        true
    }
}

/// A machine home that could not be secured.
struct Failing;

impl SecureDir for Failing {
    fn secure(&mut self, _dir: &Path) -> io::Result<()> {
        Err(io::Error::other("no privilege to set the owner"))
    }

    fn trusted(&self, _path: &Path) -> bool {
        false
    }
}

/// A machine with a graphics card and no motherboard fan chip.
struct Pc {
    home: TempDir,
    install: TempDir,
    gpu: FakeGpuFans,
    temp: FakeTemp,
    /// `None` stands for a PC without PawnIO: there is no CPU sensor at all.
    cpu: Option<FakeTemp>,
}

impl Pc {
    fn new() -> Self {
        Self {
            home: tempfile::tempdir().unwrap(),
            install: tempfile::tempdir().unwrap(),
            gpu: FakeGpuFans::new(2),
            temp: FakeTemp::new(40.0),
            cpu: None,
        }
    }

    /// Starts the service over these fakes, as a first start or a restart.
    fn start(&self) -> Core {
        self.start_secured_by(Box::new(Trusting))
    }

    fn start_secured_by(&self, secure: Box<dyn SecureDir>) -> Core {
        let (gpu, temp, cpu) = (self.gpu.clone(), self.temp.clone(), self.cpu.clone());
        let hardware = move |_| {
            let mut temps: BTreeMap<TempSource, Box<dyn TempReader>> =
                BTreeMap::from([(TempSource::Gpu, Box::new(temp) as Box<dyn TempReader>)]);
            if let Some(cpu) = cpu {
                temps.insert(TempSource::Cpu, Box::new(cpu));
            }
            let chip: Box<dyn FanChip> = Box::new(CompositeChip::new(None, Some(Box::new(gpu))));
            Hardware {
                chip: Some(chip),
                chip_error: None,
                chip_problem: Some(ChipProblem::PawnIoUnavailable),
                chip_checked: true,
                temps,
                gpu_rated_max_c: None,
            }
        };
        let boot = secure_boot(self.home.path(), secure);
        build_core(
            &boot,
            Deps {
                spawner: Box::new(FakeSpawner(FakeProcesses::new())),
                launcher: Box::new(FakeLauncher(FakeProcesses::new())),
                adapter: Box::new(|| Box::new(canvas_adapters::openrgb::OpenRgbAdapter::new("127.0.0.1", 1))),
                install_dir: self.install.path().to_path_buf(),
                board: Box::new(NoBoard),
                hardware: Box::new(hardware),
                updates: None,
            },
        )
    }

    fn manual(&self) -> [bool; 2] {
        [self.gpu.manual_of(0), self.gpu.manual_of(1)]
    }

    fn saved(&self) -> bool {
        store::load_chip_state(&paths::chip_path(self.home.path())).unwrap().gpu_fans_without_board
    }

    /// Makes every save of `chip.toml` fail: its temp file is a directory.
    fn break_saves(&self) {
        std::fs::create_dir(self.home.path().join("chip.toml.tmp")).unwrap();
    }
}

fn set(core: &mut Core, enabled: bool) -> PipeResponse {
    core.handle(PipeRequest::SetGpuFansWithoutBoard { enabled }, Instant::now())
}

fn mode(core: &mut Core, header: &str, mode: FanMode) {
    let response = core.handle(PipeRequest::SetHeaderMode { header: header.into(), mode }, Instant::now());
    assert_eq!(response, PipeResponse::Ok);
}

fn gpu_curve() -> FanMode {
    FanMode::Curve {
        source: TempSource::Gpu,
        points: vec![CurvePoint { temp_c: 30.0, percent: 40 }, CurvePoint { temp_c: 60.0, percent: 70 }],
    }
}

fn headers(core: &mut Core) -> Vec<FanHeaderStatus> {
    core.fans.status().headers
}

/// The mode on, `gpu_fan1` on a curve and `gpu_fan2` at a fixed speed.
fn driving(pc: &Pc) -> Core {
    let mut core = pc.start();
    assert_eq!(set(&mut core, true), PipeResponse::Ok);
    core.fans.tick(Instant::now());
    mode(&mut core, "gpu_fan1", gpu_curve());
    mode(&mut core, "gpu_fan2", FanMode::Fixed { percent: 55 });
    core.fans.tick(Instant::now());
    assert_eq!(pc.manual(), [true, true]);
    core
}

#[test]
fn off_by_default_the_fans_stay_automatic_and_the_reason_names_the_cause() {
    let pc = Pc::new();
    // An installation that ran `--confirm-channel-map nvml-only` is still off.
    store::save_chip_state(&paths::chip_path(pc.home.path()), &store::ChipState::confirmed(NVML_ONLY_MAP)).unwrap();
    let mut core = pc.start();
    pc.gpu.clear_calls();
    mode(&mut core, "gpu_fan1", FanMode::Fixed { percent: 50 });
    core.fans.tick(Instant::now());
    assert!(pc.gpu.speed_calls().is_empty(), "nothing is written: {:?}", pc.gpu.speed_calls());
    assert!(!core.fans.status().gpu_fans_without_board);
    for header in headers(&mut core) {
        let reason = header.override_reason.expect("a locked fan says why");
        assert_eq!(reason, no_board_chip_reason(Some(ChipProblem::PawnIoUnavailable)));
        assert!(reason.contains("fan driver") && reason.contains("advanced setting"), "{reason}");
        assert!(!reason.contains(NVML_ONLY_MAP), "no internal map id: {reason}");
        assert!(header.on_bios);
    }
    assert!(no_board_chip_reason(Some(ChipProblem::ChipNotFound)).starts_with("No supported fan chip"));
}

#[test]
fn the_nvml_only_map_cannot_be_confirmed() {
    let error = check_confirmation(NVML_ONLY_MAP, NVML_ONLY_MAP).unwrap_err();
    assert!(error.contains("advanced setting"), "{error}");
}

#[test]
fn on_a_curve_a_fixed_speed_and_a_profile_drive_the_card_and_survive_a_restart() {
    let pc = Pc::new();
    let mut core = driving(&pc);
    assert!(pc.saved());
    assert!(core.fans.status().gpu_fans_without_board);
    // 40 C on the 30..60 C curve is 50 %.
    assert_eq!((pc.gpu.target_of(0), pc.gpu.target_of(1)), (Some(50), Some(55)));
    let profile = FanProfile { name: "Loud".into(), rev: 0, headers: BTreeMap::from([("gpu_fan1".into(), FanMode::Fixed { percent: 90 })]) };
    assert_eq!(core.handle(PipeRequest::PutProfile { profile }, Instant::now()), PipeResponse::Ok);
    assert_eq!(core.handle(PipeRequest::SetProfile { name: "Loud".into() }, Instant::now()), PipeResponse::Ok);
    assert_eq!(pc.gpu.target_of(0), Some(90));
    assert_eq!(pc.manual(), [true, false], "a header the profile leaves out is automatic");
    core.shutdown("test");
    let mut core = pc.start();
    core.fans.tick(Instant::now());
    assert_eq!((pc.manual(), pc.gpu.target_of(0)), ([true, false], Some(90)));
}

#[test]
fn quit_hands_the_fans_back() {
    let pc = Pc::new();
    let mut core = driving(&pc);
    core.shutdown("service stop");
    assert_eq!(pc.manual(), [false, false]);
    assert!(!paths::bios_state_path(pc.home.path()).exists());
}

#[test]
fn a_restart_after_a_crash_hands_the_fans_back_before_anything_else() {
    let pc = Pc::new();
    drop(driving(&pc));
    assert_eq!(pc.manual(), [true, true], "the crash left them manual");
    assert!(paths::bios_state_path(pc.home.path()).exists(), "the marker is on disk");
    pc.gpu.clear_calls();
    // The card refuses new speeds, so what is left is the startup hand-back.
    pc.gpu.set_fail_set_speed(true);
    let _core = pc.start();
    assert!(pc.gpu.default_calls().starts_with(&[0, 1]), "{:?}", pc.gpu.default_calls());
    assert_eq!(pc.manual(), [false, false]);
}

#[test]
fn a_lost_sensor_hands_the_curve_fan_back() {
    let pc = Pc::new();
    let mut core = driving(&pc);
    pc.temp.set(None);
    let later = Instant::now() + Duration::from_secs(4);
    core.fans.tick(later);
    // Nothing but this reading protects the card, so the fixed fan goes back too, hot or not.
    assert_eq!(pc.manual(), [false, false]);
    for header in headers(&mut core) {
        let reason = header.override_reason.expect("a handed back fan says why");
        assert!(reason.contains("unavailable for over"), "{reason}");
    }
}

#[test]
fn sleep_hands_the_fans_back_and_the_resume_takes_them_again() {
    let pc = Pc::new();
    let mut core = driving(&pc);
    let now = Instant::now();
    core.on_power(PowerEvent::Suspend, now);
    assert_eq!(pc.manual(), [false, false]);
    pc.gpu.clear_calls();
    core.fans.tick(now);
    assert!(pc.gpu.speed_calls().is_empty(), "nothing is written while asleep");
    core.on_power(PowerEvent::Resume, now);
    core.fans.tick(now);
    assert_eq!(pc.manual(), [false, false], "nothing before the grace ends");
    core.fans.tick(now + RESUME_GRACE + Duration::from_secs(1));
    assert_eq!(pc.manual(), [true, true]);
}

#[test]
fn switching_off_hands_the_fans_back_at_once_and_stays_off() {
    let pc = Pc::new();
    let mut core = driving(&pc);
    assert_eq!(set(&mut core, false), PipeResponse::Ok);
    assert_eq!(pc.manual(), [false, false]);
    assert!(!pc.saved());
    assert!(!paths::bios_state_path(pc.home.path()).exists());
    pc.gpu.clear_calls();
    core.fans.tick(Instant::now());
    assert!(pc.gpu.speed_calls().is_empty());
    assert!(headers(&mut core).iter().all(|h| h.on_bios && h.override_reason.is_some()));
    let mut core = pc.start();
    core.fans.tick(Instant::now());
    assert_eq!(pc.manual(), [false, false]);
}

#[test]
fn a_hand_back_the_card_does_not_confirm_is_reported_and_retried() {
    let pc = Pc::new();
    let mut core = driving(&pc);
    pc.gpu.set_drop_set_default(true);
    assert!(matches!(set(&mut core, false), PipeResponse::Error { .. }));
    for header in headers(&mut core) {
        assert!(!header.on_bios, "{} is still manual", header.id);
        assert!(header.override_reason.unwrap().contains("could not return to BIOS"));
    }
    pc.gpu.set_drop_set_default(false);
    core.fans.tick(Instant::now() + Duration::from_secs(2));
    assert_eq!(pc.manual(), [false, false]);
    assert!(headers(&mut core).iter().all(|h| h.on_bios));
}

/// Switched off with a card that does not confirm automatic: the fans are still manual, so they
/// stay watched until it does, and are not taken again after that.
fn still_manual_fans_stay_watched(hold: bool) {
    let pc = Pc::new();
    let mut core = driving(&pc);
    pc.gpu.set_drop_set_default(true);
    let now = Instant::now();
    if hold {
        core.fans.enter_hold(now);
    }
    assert!(matches!(set(&mut core, false), PipeResponse::Error { .. }));
    pc.temp.set(Some(95.0));
    core.fans.tick(now + Duration::from_secs(2));
    assert_eq!(pc.manual(), [true, true]);
    assert_eq!((pc.gpu.target_of(0), pc.gpu.target_of(1)), (Some(100), Some(100)));
    assert!(headers(&mut core).iter().all(|h| !h.on_bios));
    pc.gpu.set_drop_set_default(false);
    core.fans.tick(now + Duration::from_secs(40));
    assert_eq!(pc.manual(), [false, false]);
    pc.gpu.clear_calls();
    core.fans.tick(now + Duration::from_secs(41));
    assert!(pc.gpu.speed_calls().is_empty(), "not taken again: {:?}", pc.gpu.speed_calls());
}

#[test]
fn switched_off_fans_that_are_still_manual_keep_their_heat_protection() {
    still_manual_fans_stay_watched(false);
}

#[test]
fn switched_off_during_safe_start_still_manual_fans_keep_their_heat_protection() {
    still_manual_fans_stay_watched(true);
}

#[test]
fn a_failed_save_leaves_the_setting_as_it_was() {
    let pc = Pc::new();
    let mut core = pc.start();
    pc.break_saves();
    assert!(matches!(set(&mut core, true), PipeResponse::Error { .. }));
    assert!(!core.fans.status().gpu_fans_without_board && !core.fans.writes_allowed() && !pc.saved());

    let pc = Pc::new();
    let mut core = driving(&pc);
    pc.break_saves();
    assert!(matches!(set(&mut core, false), PipeResponse::Error { .. }));
    assert!(core.fans.status().gpu_fans_without_board && core.fans.writes_allowed() && pc.saved());
    assert_eq!(pc.manual(), [true, true], "still driven");
}

#[test]
fn an_unsecured_home_takes_no_setting() {
    let pc = Pc::new();
    let mut core = pc.start_secured_by(Box::new(Failing));
    assert!(matches!(set(&mut core, true), PipeResponse::Error { .. }));
    assert!(!paths::chip_path(pc.home.path()).exists(), "nothing is written there");
}

#[test]
fn without_a_cpu_sensor_a_fixed_fan_takes_the_card_s_own_heat_protection() {
    let pc = Pc::new();
    let mut core = driving(&pc);
    // The automatic GPU line is 73 C and the ceiling 83 C.
    let mut now = Instant::now();
    pc.temp.set(Some(75.0));
    for _ in 0..3 {
        now += Duration::from_secs(1);
        core.fans.tick(now);
    }
    assert!(pc.gpu.target_of(1).unwrap() > 55, "{:?}", pc.gpu.target_of(1));
    assert!(headers(&mut core)[1].override_reason.as_deref().unwrap().contains("holding GPU under 73"));
    pc.temp.set(Some(84.0));
    core.fans.tick(now + Duration::from_secs(1));
    assert_eq!((pc.gpu.target_of(0), pc.gpu.target_of(1)), (Some(100), Some(100)));
    // And a hot fan whose reading is lost goes back to the card.
    pc.temp.set(None);
    core.fans.tick(now + Duration::from_secs(6));
    assert_eq!(pc.manual(), [false, false]);
}

#[test]
fn a_cpu_sensor_does_not_replace_the_card_s_own_reading_for_a_fixed_fan() {
    let mut pc = Pc::new();
    let cpu = FakeTemp::new(95.0);
    pc.cpu = Some(cpu.clone());
    let mut core = driving(&pc);
    assert_eq!(pc.gpu.target_of(1), Some(55), "the CPU does not heat the card");
    cpu.set(Some(40.0));
    pc.temp.set(Some(95.0));
    core.fans.tick(Instant::now() + Duration::from_secs(1));
    assert_eq!(pc.gpu.target_of(1), Some(100), "the card is past its ceiling");
}

#[test]
fn the_setting_changes_nothing_beside_a_motherboard_chip() {
    let dir = tempfile::tempdir().unwrap();
    let gpu = FakeGpuFans::new(1);
    let board = FakeChip::new(MSI_ALT1_MAP);
    let chip = CompositeChip::new(Some(Box::new(Nct6687::detect(board.clone(), MSI_ALT1_MAP).unwrap())), Some(Box::new(gpu.clone())));
    let mut fans = crate::fans::FanController::new(dir.path().to_path_buf(), Some(Box::new(chip)), None, BTreeMap::new(), Default::default());
    let now = Instant::now();
    fans.startup(now);
    let reason = fans.status().headers[0].override_reason.clone();
    fans.set_gpu_fans_without_board(true, now).unwrap();
    assert!(!fans.writes_allowed(), "an unconfirmed map stays locked");
    assert_eq!(fans.status().headers[0].override_reason, reason);
    fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, now).unwrap();
    fans.set_header_mode("gpu_fan1", FanMode::Fixed { percent: 50 }, now).unwrap();
    assert!(!board.manual(2) && !gpu.manual_of(0) && gpu.speed_calls().is_empty());
}

#[test]
fn confirming_a_board_map_keeps_the_setting() {
    let mut old = store::ChipState::unconfirmed();
    old.gpu_fans_without_board = true;
    assert!(crate::app::confirmed_state(Some(old), MSI_ALT1_MAP.name).gpu_fans_without_board);
}

/// Switched off while the card refuses automatic: the fan is still manual, so a mode or a profile
/// picked meanwhile must not take its heat protection away.
#[test]
fn a_mode_or_profile_picked_while_a_hand_back_is_pending_never_slows_a_hot_fan() {
    let mut pc = Pc::new();
    let cpu = FakeTemp::new(40.0);
    pc.cpu = Some(cpu);
    let mut core = driving(&pc);
    let now = Instant::now();
    pc.temp.set(Some(95.0));
    core.fans.tick(now + Duration::from_secs(1));
    assert_eq!((pc.gpu.target_of(0), pc.gpu.target_of(1)), (Some(100), Some(100)));
    pc.gpu.set_drop_set_default(true);
    assert!(matches!(set(&mut core, false), PipeResponse::Error { .. }));

    let cool = FanMode::Curve {
        source: TempSource::Cpu,
        points: vec![CurvePoint { temp_c: 30.0, percent: 30 }, CurvePoint { temp_c: 90.0, percent: 60 }],
    };
    core.handle(PipeRequest::SetHeaderMode { header: "gpu_fan1".into(), mode: cool.clone() }, now);
    let profile = |name: &str, headers| FanProfile { name: name.into(), rev: 0, headers };
    let quiet = profile("Quiet", BTreeMap::from([("gpu_fan1".into(), cool), ("gpu_fan2".into(), FanMode::Fixed { percent: 30 })]));
    for (step, next) in [quiet, profile("None", BTreeMap::new())].into_iter().enumerate() {
        let name = next.name.clone();
        core.handle(PipeRequest::PutProfile { profile: next }, now);
        core.handle(PipeRequest::SetProfile { name: name.clone() }, now);
        core.fans.tick(now + Duration::from_secs(2 + step as u64));
        assert_eq!((pc.gpu.target_of(0), pc.gpu.target_of(1)), (Some(100), Some(100)), "{name}");
    }

    // Cool again, the reason is why the fan is still manual, not the heat that is over.
    pc.temp.set(Some(40.0));
    for s in 5..400 {
        core.fans.tick(now + Duration::from_secs(s));
    }
    for header in headers(&mut core) {
        let reason = header.override_reason.unwrap_or_default();
        assert!(reason.contains("could not return to BIOS"), "{}: {reason}", header.id);
    }
    pc.gpu.set_drop_set_default(false);
    for s in 400..500 {
        core.fans.tick(now + Duration::from_secs(s));
    }
    assert_eq!(pc.manual(), [false, false], "handed back once the card confirms");
}

/// No motherboard name: this PC's registry is never read.
struct NoBoard;

impl crate::board::BoardProbe for NoBoard {
    fn bios_version(&self) -> Option<String> {
        None
    }
    fn base_board_product(&self) -> Option<String> {
        None
    }
}
