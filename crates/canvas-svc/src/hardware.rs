//! Opens the real fan chip and temperature sources. Every failure becomes "unavailable" and
//! is logged; the service still runs, with the fan headers absent from status.

use crate::chip::{ChipError, FanChip, Nct6687, PortIo, RegisterMap};
use crate::gpu_fans::{CompositeChip, GpuFanApi, NvmlFans};
use crate::isa_lock::{IsaLock, NamedMutex, ISA_BUS_MUTEX};
use crate::pawnio::{pawnio_home, IntelPackageSource, PawnIoError, PawnIoPortIo, TctlSource};
use crate::temps::{NvmlSource, TempReader};
use canvas_proto::fans::{ChipProblem, TempSource};
use std::collections::BTreeMap;

pub struct Hardware {
    pub chip: Option<Box<dyn FanChip>>,
    pub chip_error: Option<String>,
    /// Issue #580 (R1): why the NCT half could not be opened, from the open itself. The daemon
    /// must never parse `chip_error` to learn this; a GPU can be present when the NCT is not.
    pub chip_problem: Option<ChipProblem>,
    /// Issue #580 (R13): the chip open was tried, so `chip_problem: None` means "fine". An older
    /// service has no such field and reads false, which is never a healthy observation.
    pub chip_checked: bool,
    pub temps: BTreeMap<TempSource, Box<dyn TempReader>>,
    /// The GPU's slowdown threshold in °C (issue #130), read through the same NVML
    /// loader as the fans. `None` when there is no GPU or the driver reports none.
    pub gpu_rated_max_c: Option<f32>,
}

/// Why the NCT half could not be opened (#580 R1, R17). The human text stays for the log; the
/// `ChipProblem` is the typed answer that crosses the pipe.
#[derive(Debug, Clone, thiserror::Error)]
pub enum ChipOpenError {
    #[error("PawnIO unavailable: {0}")]
    PawnIoUnavailable(String),
    #[error("chip not found: {0}")]
    ChipNotFound(String),
}

impl From<PawnIoError> for ChipOpenError {
    fn from(error: PawnIoError) -> Self {
        Self::PawnIoUnavailable(error.to_string())
    }
}

/// The typed answer for one failed Super I/O port (R17). A transport failure means PawnIO could
/// not be used; a chip that answered with the wrong id or base means no supported chip.
pub fn chip_problem_from(error: &ChipOpenError) -> ChipProblem {
    match error {
        ChipOpenError::PawnIoUnavailable(_) => ChipProblem::PawnIoUnavailable,
        ChipOpenError::ChipNotFound(_) => ChipProblem::ChipNotFound,
    }
}

/// Two ports are tried. A failed PawnIO on either port wins (R17): one port with no driver says
/// more about the machine than one port with no chip.
fn merge_problems(a: Option<ChipProblem>, b: Option<ChipProblem>) -> Option<ChipProblem> {
    match (a, b) {
        (Some(ChipProblem::PawnIoUnavailable), _) | (_, Some(ChipProblem::PawnIoUnavailable)) => {
            Some(ChipProblem::PawnIoUnavailable)
        }
        (Some(ChipProblem::ChipNotFound), _) | (_, Some(ChipProblem::ChipNotFound)) => {
            Some(ChipProblem::ChipNotFound)
        }
        _ => None,
    }
}

/// The problem from the ports that failed, in port order. `None` for a port means it was not
/// tried because an earlier port found a chip; the open then has no problem at all.
fn chip_problem_from_ports(outcomes: &[ChipOpenError]) -> Option<ChipProblem> {
    // A fold over what was actually tried: no fixed port count and nothing to panic on (C7).
    outcomes
        .iter()
        .fold(None, |problem, e| merge_problems(problem, Some(chip_problem_from(e))))
}

/// Opens one Super I/O port. The real opener uses PawnIO; tests inject a fake (C8).
pub trait SioOpener: Send {
    fn open(&self, slot: u64, sio: u16) -> Result<Box<dyn PortIo>, ChipOpenError>;
    /// The turns monitoring programs take at these ports (#924).
    fn isa_lock(&self) -> Box<dyn IsaLock>;
}

/// The PawnIO implementation of [`SioOpener`], with the install directory from the environment.
struct PawnIoOpener {
    home: std::path::PathBuf,
}

impl SioOpener for PawnIoOpener {
    fn open(&self, slot: u64, _sio: u16) -> Result<Box<dyn PortIo>, ChipOpenError> {
        PawnIoPortIo::open(&self.home, slot).map(|io| Box::new(io) as Box<dyn PortIo>).map_err(ChipOpenError::from)
    }

    fn isa_lock(&self) -> Box<dyn IsaLock> {
        Box::new(NamedMutex::open(ISA_BUS_MUTEX))
    }
}

/// The chip open and the GPU threshold as one answer (#580 R17): the NCT problem is carried in
/// both the composite case and the case where no chip at all was opened.
struct ChipOpen {
    chip: Result<Box<dyn FanChip>, String>,
    threshold: Option<f32>,
    problem: Option<ChipProblem>,
    nct_error: Option<String>,
}

/// Opens the fan headers: the NCT6687D-R's, then the GPU's through NVML, as one chip. Either
/// half may be missing; both missing is the NCT error. Used by service startup and by
/// `--restore-bios`, so the GPU handback runs in both.
pub fn open_chip(map: RegisterMap) -> Result<Box<dyn FanChip>, String> {
    open_chip_and_threshold(map).chip
}

/// Like [`open_chip`], also returning the motherboard chip error when only the GPU half opened.
pub(crate) fn open_chip_with_nct_error(map: RegisterMap) -> (Result<Box<dyn FanChip>, String>, Option<String>) {
    let opened = open_chip_and_threshold(map);
    (opened.chip, opened.nct_error)
}

/// Like [`open_chip`], with the GPU's slowdown threshold (issue #130) read from the
/// NVML instance before it is boxed into the composite chip, and the NCT's problem.
fn open_chip_and_threshold(map: RegisterMap) -> ChipOpen {
    let nct = open_nct(map);
    let problem = nct.as_ref().err().map(chip_problem_from);
    let nct_error = nct.as_ref().err().map(ToString::to_string);
    let (gpu, threshold): (Option<Box<dyn GpuFanApi>>, Option<f32>) = match NvmlFans::open() {
        Ok(mut fans) => {
            let threshold = match fans.slowdown_threshold_c() {
                Ok(value) => value,
                Err(e) => {
                    tracing::warn!(error = %e, "the GPU slowdown threshold is unknown; the hot limit falls back");
                    None
                }
            };
            (Some(Box::new(fans)), threshold)
        }
        Err(e) => {
            tracing::warn!(error = %e, "GPU fans unavailable; only the motherboard headers will be driven");
            (None, None)
        }
    };
    let chip: Result<Box<dyn FanChip>, String> = match (nct, gpu) {
        (Err(e), None) => Err(e.to_string()),
        (nct, gpu) => {
            let nct = match nct {
                Ok(chip) => Some(chip),
                Err(e) => {
                    tracing::error!(error = %e, "fan chip unavailable; only the GPU fans can be handed back");
                    None
                }
            };
            Ok(Box::new(CompositeChip::new(nct, gpu)))
        }
    };
    ChipOpen { chip, threshold, problem, nct_error }
}

/// Opens the NCT6687D-R through PawnIO's LpcIO module, to be read with the table `map`
/// ([`crate::board::map_for`]), and checks it with the detect path. Both
/// Super I/O ports are tried, 0x2E first; the errors of both are reported.
fn open_nct(map: RegisterMap) -> Result<Box<dyn FanChip>, ChipOpenError> {
    open_nct_with(&PawnIoOpener { home: pawnio_home() }, map)
}

/// The port loop, driven through an opener. A found chip returns early; otherwise the typed
/// answer is folded from every failure actually seen, with no fixed port count (C7, C8).
fn open_nct_with(opener: &dyn SioOpener, map: RegisterMap) -> Result<Box<dyn FanChip>, ChipOpenError> {
    let mut errors = Vec::new();
    let mut outcomes = Vec::new();
    for (slot, sio) in crate::chip::SIO_PORTS.iter().enumerate() {
        let io = match opener.open(slot as u64, *sio) {
            Ok(io) => io,
            Err(e) => {
                errors.push(format!("{sio:#x}: {e}"));
                outcomes.push(e);
                continue;
            }
        };
        match Nct6687::detect_at_with(io, map, *sio, opener.isa_lock()) {
            Ok(chip) => return Ok(Box::new(chip)),
            Err(e) => {
                errors.push(format!("{sio:#x}: {e}"));
                outcomes.push(match chip_error_problem(&e) {
                    ChipProblem::PawnIoUnavailable => ChipOpenError::PawnIoUnavailable(e.to_string()),
                    ChipProblem::ChipNotFound => ChipOpenError::ChipNotFound(e.to_string()),
                });
            }
        }
    }
    // No chip on any port; the typed answer follows R17's rule. The human text keeps each port's
    // detail for the log.
    let problem = chip_problem_from_ports(&outcomes).unwrap_or(ChipProblem::ChipNotFound);
    Err(match problem {
        ChipProblem::PawnIoUnavailable => ChipOpenError::PawnIoUnavailable(errors.join("; ")),
        ChipProblem::ChipNotFound => ChipOpenError::ChipNotFound(errors.join("; ")),
    })
}

/// One chip-detect failure as a typed problem (R17). A port read that failed is a PawnIO
/// transport failure; a chip that answered with no id or a wrong monitor base is no chip.
pub fn chip_error_problem(error: &ChipError) -> ChipProblem {
    match error {
        ChipError::Io(_) => ChipProblem::PawnIoUnavailable,
        ChipError::NotFound { .. }
        | ChipError::WrongBase { .. }
        | ChipError::CommandTimeout(_)
        | ChipError::Readback { .. } => ChipProblem::ChipNotFound,
    }
}

/// The CPU temperature: AMD's module first, then Intel's. Each refuses the other's processors.
fn cpu_source(
    amd: impl FnOnce() -> Result<Box<dyn TempReader>, PawnIoError>,
    intel: impl FnOnce() -> Result<Box<dyn TempReader>, PawnIoError>,
) -> Option<Box<dyn TempReader>> {
    let amd_error = match amd() {
        Ok(source) => return Some(source),
        Err(e) => e,
    };
    match intel() {
        Ok(source) => Some(source),
        Err(intel_error) => {
            tracing::warn!(amd = %amd_error, intel = %intel_error, "CPU temperature unavailable");
            None
        }
    }
}

/// Opens every source the service can read. Nothing here panics on a missing driver.
pub fn open(map: RegisterMap) -> Hardware {
    let opened = open_chip_and_threshold(map);
    let (chip, chip_error) = match opened.chip {
        Ok(chip) => {
            tracing::info!(chip = %chip.chip_name(), map = chip.map_name(), "fan chip detected");
            (Some(chip), None)
        }
        Err(e) => {
            tracing::error!(error = %e, "fan chip unavailable; fan headers will not be driven");
            (None, Some(e))
        }
    };
    let mut temps: BTreeMap<TempSource, Box<dyn TempReader>> = BTreeMap::new();
    let home = pawnio_home();
    let cpu = cpu_source(
        || TctlSource::open(&home).map(|s| Box::new(s) as Box<dyn TempReader>),
        || IntelPackageSource::open(&home).map(|s| Box::new(s) as Box<dyn TempReader>),
    );
    if let Some(source) = cpu {
        temps.insert(TempSource::Cpu, source);
    }
    match NvmlSource::open() {
        Ok(source) => {
            temps.insert(TempSource::Gpu, Box::new(source));
        }
        Err(e) => tracing::warn!(error = %e, "GPU temperature unavailable"),
    }
    Hardware {
        chip,
        chip_error,
        chip_problem: opened.problem,
        chip_checked: true,
        temps,
        gpu_rated_max_c: opened.threshold,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chip::MSI_ALT1_MAP;

    #[test]
    fn chip_errors_map_to_the_two_problems_r17() {
        let io = ChipError::Io(std::io::Error::other("port read failed"));
        assert_eq!(chip_error_problem(&io), ChipProblem::PawnIoUnavailable);
        assert_eq!(
            chip_error_problem(&ChipError::NotFound { port: 0x2E, id: 0x1234 }),
            ChipProblem::ChipNotFound
        );
        assert_eq!(
            chip_error_problem(&ChipError::WrongBase { found: 0xA30, expected: 0xA20 }),
            ChipProblem::ChipNotFound
        );
    }

    #[test]
    fn every_nct_outcome_gives_the_documented_problem_r17() {
        let available = ChipOpenError::PawnIoUnavailable("no driver".into());
        let missing = ChipOpenError::ChipNotFound("no chip".into());
        // Both ports with no PawnIO: unavailable.
        assert_eq!(chip_problem_from_ports(&[available.clone(), available.clone()]), Some(ChipProblem::PawnIoUnavailable));
        // Either port with no PawnIO wins, even when the other found no chip.
        assert_eq!(chip_problem_from_ports(&[missing.clone(), available.clone()]), Some(ChipProblem::PawnIoUnavailable));
        assert_eq!(chip_problem_from_ports(&[available, missing.clone()]), Some(ChipProblem::PawnIoUnavailable));
        // No chip on both ports: chip not found.
        assert_eq!(chip_problem_from_ports(&[missing.clone(), missing.clone()]), Some(ChipProblem::ChipNotFound));
        // The loop folds whatever outcomes it saw, so no fixed array length is assumed (C7).
        assert_eq!(chip_problem_from_ports(&[]), None);
        assert_eq!(
            chip_problem_from_ports(std::slice::from_ref(&missing)),
            Some(ChipProblem::ChipNotFound)
        );
        assert_eq!(
            chip_problem_from_ports(&[missing.clone(), missing.clone(), missing]),
            Some(ChipProblem::ChipNotFound)
        );
    }

    use std::io;

    #[test]
    fn a_pawnio_failure_has_one_prefix_in_logs_and_chip_error() {
        let error = ChipOpenError::from(PawnIoError::Unavailable("LpcIO open failed".into()));
        let text = error.to_string();
        assert!(text.starts_with("PawnIO unavailable:"), "{text}");
        assert_eq!(text.matches("PawnIO").count(), 1, "{text}");
        assert!(!text.contains("unavailable: PawnIO"), "{text}");
    }

    /// A Super I/O port that answers zero to every probe, so the detect path reports NotFound.
    #[derive(Default)]
    struct ZeroPort;

    impl crate::chip::PortIo for ZeroPort {
        fn read_port(&mut self, _port: u16) -> io::Result<u8> {
            Ok(0)
        }
        fn write_port(&mut self, _port: u16, _value: u8) -> io::Result<()> {
            Ok(())
        }
    }

    /// The fake opener drives the same loop as PawnIO without opening a real port (C8).
    struct FakeOpener {
        first_port_unavailable: bool,
    }

    impl SioOpener for FakeOpener {
        fn open(&self, slot: u64, _sio: u16) -> Result<Box<dyn crate::chip::PortIo>, ChipOpenError> {
            if slot == 0 && self.first_port_unavailable {
                return Err(ChipOpenError::PawnIoUnavailable("fake PawnIO failure".into()));
            }
            Ok(Box::new(ZeroPort))
        }
        fn isa_lock(&self) -> Box<dyn IsaLock> {
            Box::new(crate::isa_lock::NoLock)
        }
    }

    fn open_owner(opener: &dyn SioOpener) -> Box<dyn FanChip> {
        open_nct_with(opener, crate::board::map_for(Some("PRO B850-P WIFI (MS-7E56)"))).unwrap()
    }

    /// The chip is read with the table the board picked: System fan 1's speed is at 0x144 in the
    /// standard table and at 0x15E in msi_alt1.
    #[test]
    fn the_port_loop_reads_with_the_table_it_is_given() {
        let fake = crate::fakes::FakeChip::new(crate::chip::DEFAULT_MAP);
        let opener = RecordingOpener(fake, Default::default());
        let mut chip = open_nct_with(&opener, crate::chip::DEFAULT_MAP).unwrap();
        assert_eq!(chip.map_name(), "default");
        assert_eq!(chip.read_rpm(2).unwrap(), Some(900));
    }

    struct Reading(f32);

    impl TempReader for Reading {
        fn read_celsius(&mut self) -> io::Result<f32> {
            Ok(self.0)
        }
    }

    #[test]
    fn the_cpu_sensor_is_amds_and_else_intels() {
        let amd = || Ok::<_, PawnIoError>(Box::new(Reading(1.0)) as Box<dyn TempReader>);
        let intel = || Ok(Box::new(Reading(2.0)) as Box<dyn TempReader>);
        let no = || Err(PawnIoError::Unavailable("not this vendor".into()));
        let read = |source: Option<Box<dyn TempReader>>| source.map(|mut s| s.read_celsius().unwrap());
        assert_eq!(read(cpu_source(amd, || panic!("an AMD PC never loads the Intel module"))), Some(1.0));
        assert_eq!(read(cpu_source(no, intel)), Some(2.0));
        assert_eq!(read(cpu_source(no, no)), None);
    }

    #[test]
    fn the_port_loop_itself_reports_the_problem_c8() {
        let unavailable = FakeOpener { first_port_unavailable: true };
        let error = open_nct_with(&unavailable, MSI_ALT1_MAP).err().expect("no chip on a fake port");
        assert_eq!(chip_problem_from(&error), ChipProblem::PawnIoUnavailable);
        let not_found = FakeOpener { first_port_unavailable: false };
        let error = open_nct_with(&not_found, MSI_ALT1_MAP).err().expect("every fake port reports no chip");
        assert_eq!(chip_problem_from(&error), ChipProblem::ChipNotFound);
    }

    /// Records every port write on the way to the fake chip, detect sequence included.
    struct Recorder(crate::fakes::FakeChip, std::sync::Arc<std::sync::Mutex<Vec<(u16, u8)>>>);

    impl crate::chip::PortIo for Recorder {
        fn read_port(&mut self, port: u16) -> io::Result<u8> {
            self.0.read_port(port)
        }
        fn write_port(&mut self, port: u16, value: u8) -> io::Result<()> {
            self.1.lock().unwrap().push((port, value));
            self.0.write_port(port, value)
        }
    }

    struct RecordingOpener(crate::fakes::FakeChip, std::sync::Arc<std::sync::Mutex<Vec<(u16, u8)>>>);

    impl SioOpener for RecordingOpener {
        fn open(&self, _slot: u64, _sio: u16) -> Result<Box<dyn crate::chip::PortIo>, ChipOpenError> {
            Ok(Box::new(Recorder(self.0.clone(), std::sync::Arc::clone(&self.1))))
        }
        fn isa_lock(&self) -> Box<dyn IsaLock> {
            Box::new(crate::fakes::FakeIsaLock::default())
        }
    }

    /// FNV-1a over the writes, so the whole order is compared without a file of thousands of lines.
    fn digest(writes: &[(u16, u8)]) -> u64 {
        writes.iter().flat_map(|(p, v)| [p.to_le_bytes()[0], p.to_le_bytes()[1], *v]).fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        })
    }

    /// Issue #1130: the confirmed board's port writes, from the open through fixed and curve
    /// duties, a handback at stop and a restore after a crash. The numbers were recorded on the
    /// code before each board got its own table; a change to them is a change to the owner's fans.
    #[test]
    fn the_owner_board_writes_exactly_what_it_wrote_before() {
        use crate::fakes::{FakeChip, FakeTemp};
        use crate::fans::FanController;
        use canvas_proto::fans::{FanMode, TempSource};
        use std::time::{Duration, Instant};

        let fake = FakeChip::new(crate::chip::MSI_ALT1_MAP);
        let writes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let dir = tempfile::tempdir().unwrap();
        let cpu = FakeTemp::new(40.0);
        let t0 = Instant::now();
        let open = || {
            let opener = RecordingOpener(fake.clone(), std::sync::Arc::clone(&writes));
            open_owner(&opener)
        };
        let controller = |chip| {
            let temps = BTreeMap::from([(TempSource::Cpu, Box::new(cpu.clone()) as Box<dyn TempReader>)]);
            let mut fans = FanController::new(
                dir.path().to_path_buf(),
                Some(chip),
                None,
                temps,
                Default::default(),
            );
            fans.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
            fans.startup(t0);
            fans
        };
        let mut fans = controller(open());
        fans.set_header_mode("sys_fan1", FanMode::Fixed { percent: 50 }, t0).unwrap();
        fans.set_header_mode("cpu_fan", FanMode::Fixed { percent: 60 }, t0).unwrap();
        for i in 1..=3 {
            fans.tick(t0 + Duration::from_secs(i));
        }
        fans.restore_all("service stop");
        fans.set_header_mode("sys_fan2", FanMode::Fixed { percent: 45 }, t0).unwrap();
        // A crash: the controller goes away with a header manual, and the next start hands it back.
        drop(fans);
        controller(open());
        let log = writes.lock().unwrap().clone();
        assert_eq!((log.len(), digest(&log)), (1566, 3_620_804_751_046_290_278), "port writes changed");
    }
}
