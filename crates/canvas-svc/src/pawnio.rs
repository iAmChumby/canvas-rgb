//! PawnIO access: loads `PawnIOLib.dll`, opens a signed PawnIO module by file name, and
//! exposes the LpcIO module as a [`PortIo`] and the AMDFamily17 or IntelMSR module as the CPU
//! temperature source.
//!
//! The C entry points (`pawnio_version`, `pawnio_open`, `pawnio_load`, `pawnio_execute`,
//! `pawnio_close`) and their argument shapes are taken from Hypercolor's
//! `hypercolor-windows-pawnio/src/windows.rs` (Apache-2.0). The LpcIO ioctl names
//! (`ioctl_select_slot`, `ioctl_find_bars`, `ioctl_pio_inb`, `ioctl_pio_outb`) come from
//! PawnIO.Modules `LpcIO.p`. The AMD SMN read and its bit layout come from Hypercolor's
//! `CpuTempReader` and AMD's THM_TCON_CUR_TMP register.
//! The Intel reading uses `ioctl_read_msr` of PawnIO.Modules `IntelMSR.p` and decodes the two
//! registers as LibreHardwareMonitor's `IntelCpu.cs` does.
//!
//! Nothing here runs in the test suite or on this machine. It compiles, and it is
//! exercised only by a real-hardware session.

use crate::chip::PortIo;
use crate::temps::TempReader;
use libloading::{Library, Symbol};
use std::ffi::{c_char, c_void, CString};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Environment override for the PawnIO install directory (`PawnIOLib.dll` and `modules\`). An
/// administrator sets it in the service's own environment; the loader refuses a relative value.
pub const PAWNIO_HOME_ENV: &str = "CANVAS_RGB_PAWNIO_HOME";
/// Default install directory. Services run as LocalSystem, so this must be admin-owned.
pub const DEFAULT_PAWNIO_HOME: &str = r"C:\Program Files\PawnIO";
pub const LPC_MODULE: &str = "LpcIO.bin";
pub const AMD_MODULE: &str = "AMDFamily17.bin";
pub const INTEL_MODULE: &str = "IntelMSR.bin";

type PawnVersion = unsafe extern "C" fn(*mut u32) -> i32;
type PawnOpen = unsafe extern "C" fn(*mut *mut c_void) -> i32;
type PawnLoad = unsafe extern "C" fn(*mut c_void, *const u8, usize) -> i32;
type PawnExecute = unsafe extern "C" fn(*mut c_void, *const c_char, *const u64, usize, *mut u64, usize, *mut usize) -> i32;
type PawnClose = unsafe extern "C" fn(*mut c_void) -> i32;

/// The install directory: env override, else the default.
pub fn pawnio_home() -> PathBuf {
    std::env::var_os(PAWNIO_HOME_ENV)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_PAWNIO_HOME))
}

fn io_other(detail: impl std::fmt::Display) -> io::Error {
    io::Error::other(detail.to_string())
}

/// Why PawnIO could not be opened (#580 R1). One value today: the runtime, a signed module or the
/// driver is unavailable. The service turns this into `ChipProblem::PawnIoUnavailable`; it never
/// parses the human text back.
#[derive(Debug, thiserror::Error)]
pub enum PawnIoError {
    // The detail only: `ChipOpenError` adds the one "PawnIO unavailable" prefix in logs and in
    // `chip_error` (fix pass 2).
    #[error("{0}")]
    Unavailable(String),
}

impl From<io::Error> for PawnIoError {
    fn from(error: io::Error) -> Self {
        Self::Unavailable(error.to_string())
    }
}

fn check(operation: &str, status: i32) -> io::Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(io_other(format!("{operation} failed with status {status:#x}")))
    }
}

/// The loaded `PawnIOLib.dll` entry points. Shared by every module handle.
struct Runtime {
    _library: Library,
    open: PawnOpen,
    load: PawnLoad,
    execute: PawnExecute,
    close: PawnClose,
}

impl Runtime {
    fn load(home: &Path) -> Result<Arc<Self>, PawnIoError> {
        // The seam owns the load flags and refuses a relative `home`; `Library::new` here
        // would let the DLL's own dependencies resolve through the standard search path (#659).
        let library = crate::pawnio_load::load_pawnio(home)?;
        // SAFETY: each symbol is looked up under the documented name; the copied function
        // pointers are used only while `library` is alive (it is stored in the same struct).
        let (version, open, load, execute, close) = unsafe {
            let version: Symbol<PawnVersion> = library.get(b"pawnio_version\0").map_err(io_other)?;
            let open: Symbol<PawnOpen> = library.get(b"pawnio_open\0").map_err(io_other)?;
            let load: Symbol<PawnLoad> = library.get(b"pawnio_load\0").map_err(io_other)?;
            let execute: Symbol<PawnExecute> = library.get(b"pawnio_execute\0").map_err(io_other)?;
            let close: Symbol<PawnClose> = library.get(b"pawnio_close\0").map_err(io_other)?;
            (*version, *open, *load, *execute, *close)
        };
        let mut raw = 0u32;
        // SAFETY: `raw` is a valid out pointer.
        check("pawnio_version", unsafe { version(&mut raw) })?;
        tracing::info!(version = format_args!("{}.{}.{}", raw >> 16, (raw >> 8) & 0xff, raw & 0xff), "PawnIO runtime loaded");
        Ok(Arc::new(Self { _library: library, open, load, execute, close }))
    }
}

/// One opened PawnIO module. Closed on drop.
pub struct Module {
    runtime: Arc<Runtime>,
    handle: *mut c_void,
}

// SAFETY: the handle is an opaque PawnIO handle used from one owner at a time; PawnIO
// serialises its own ioctls. `Module` is never shared (no `Sync`).
unsafe impl Send for Module {}

impl Module {
    /// Opens `modules_dir\file_name` (a `.bin` PawnIO module) on a fresh handle.
    pub fn open(home: &Path, file_name: &str) -> Result<Self, PawnIoError> {
        let runtime = Runtime::load(home)?;
        let blob_path = home.join("modules").join(file_name);
        let blob = std::fs::read(&blob_path).map_err(|e| io_other(format!("{}: {e}", blob_path.display())))?;
        let mut handle: *mut c_void = std::ptr::null_mut();
        // SAFETY: `handle` is a valid out pointer.
        check("pawnio_open", unsafe { (runtime.open)(&mut handle) })?;
        // SAFETY: `handle` came from pawnio_open; `blob` is valid for the call.
        let loaded = unsafe { (runtime.load)(handle, blob.as_ptr(), blob.len()) };
        if let Err(e) = check(&format!("pawnio_load {file_name}"), loaded) {
            // SAFETY: `handle` is open and not used again.
            unsafe { (runtime.close)(handle) };
            return Err(e.into());
        }
        Ok(Self { runtime, handle })
    }

    /// Calls one named ioctl with 64-bit input cells and fills `output`. Returns the number of
    /// output cells PawnIO reports.
    pub fn call(&mut self, name: &str, input: &[u64], output: &mut [u64]) -> io::Result<usize> {
        let c_name = CString::new(name).map_err(io_other)?;
        let mut returned = 0usize;
        // SAFETY: the handle is open; the name, input and output buffers are valid for the call.
        let status = unsafe {
            (self.runtime.execute)(
                self.handle,
                c_name.as_ptr(),
                input.as_ptr(),
                input.len(),
                output.as_mut_ptr(),
                output.len(),
                &mut returned,
            )
        };
        check(name, status)?;
        Ok(returned)
    }
}

impl Drop for Module {
    fn drop(&mut self) {
        // SAFETY: the handle was opened by `Module::open` and is closed exactly once here.
        unsafe { (self.runtime.close)(self.handle) };
    }
}

/// Port access on the real board: the PawnIO LpcIO module. Port reads and writes go through
/// `ioctl_pio_inb` / `ioctl_pio_outb`, which allow only the Super I/O ports and the BARs that
/// `ioctl_find_bars` discovers.
pub struct PawnIoPortIo {
    module: Module,
}

impl PawnIoPortIo {
    /// Opens LpcIO and selects a Super I/O slot: 0 is port 0x2E, 1 is port 0x4E.
    pub fn open(home: &Path, slot: u64) -> Result<Self, PawnIoError> {
        let mut module = Module::open(home, LPC_MODULE)?;
        module.call("ioctl_select_slot", &[slot], &mut []).map_err(PawnIoError::from)?;
        Ok(Self { module })
    }
}

impl PortIo for PawnIoPortIo {
    fn read_port(&mut self, port: u16) -> io::Result<u8> {
        let mut out = [0u64; 1];
        self.module.call("ioctl_pio_inb", &[u64::from(port)], &mut out)?;
        Ok(out[0] as u8)
    }

    fn write_port(&mut self, port: u16, value: u8) -> io::Result<()> {
        self.module.call("ioctl_pio_outb", &[u64::from(port), u64::from(value)], &mut [])?;
        Ok(())
    }

    fn config_mode_entered(&mut self) -> io::Result<()> {
        self.module.call("ioctl_find_bars", &[], &mut [])?;
        Ok(())
    }
}

/// AMD Family 17h CPU temperature (Tctl) through the AMDFamily17 module's SMN read.
pub struct TctlSource {
    module: Module,
}

/// `THM_TCON_CUR_TMP` in the SMN space (Hypercolor's `AMD_F17_THM_TCON_CUR_TMP`).
pub const AMD_THM_TCON_CUR_TMP: u64 = 0x0005_9800;

impl TctlSource {
    pub fn open(home: &Path) -> Result<Self, PawnIoError> {
        Ok(Self { module: Module::open(home, AMD_MODULE)? })
    }
}

/// Decodes `THM_TCON_CUR_TMP`: CurTmp in bits 31:21 at 0.125 C per step, minus 49 C when
/// CurTempRangeSel (bit 19) is set.
pub fn decode_tctl(raw: u32) -> f32 {
    let cur = (raw >> 21) & 0x7FF;
    let mut celsius = cur as f32 * 0.125;
    if raw & (1 << 19) != 0 {
        celsius -= 49.0;
    }
    celsius
}

impl TempReader for TctlSource {
    fn read_celsius(&mut self) -> io::Result<f32> {
        let mut out = [0u64; 1];
        self.module.call("ioctl_read_smn", &[AMD_THM_TCON_CUR_TMP], &mut out)?;
        Ok(decode_tctl(out[0] as u32))
    }
}

/// One named call into an opened module, so a test can stand in for PawnIO.
pub trait Ioctl: Send {
    fn call(&mut self, name: &str, input: &[u64], output: &mut [u64]) -> io::Result<usize>;
}

impl Ioctl for Module {
    fn call(&mut self, name: &str, input: &[u64], output: &mut [u64]) -> io::Result<usize> {
        Module::call(self, name, input, output)
    }
}

/// `IA32_TEMPERATURE_TARGET`: the temperature the processor is rated to (TjMax).
const MSR_TEMPERATURE_TARGET: u64 = 0x1A2;
/// `IA32_PACKAGE_THERM_STATUS`: how far the package is below TjMax.
const MSR_PACKAGE_THERM_STATUS: u64 = 0x1B1;

/// TjMax from `IA32_TEMPERATURE_TARGET`, bits 23:16, when it is one a processor can have.
pub fn decode_tjmax(msr_1a2: u64) -> Option<f32> {
    let tjmax = (msr_1a2 >> 16) & 0xFF;
    (60..=125).contains(&tjmax).then_some(tjmax as f32)
}

/// Package temperature from `IA32_PACKAGE_THERM_STATUS`: nothing unless bit 31 says the reading
/// is valid, else `tjmax` less the distance in bits 22:16.
pub fn decode_package(msr_1b1: u64, tjmax: f32) -> Option<f32> {
    if msr_1b1 & (1 << 31) == 0 {
        return None;
    }
    let celsius = tjmax - ((msr_1b1 >> 16) & 0x7F) as f32;
    (celsius >= 0.0).then_some(celsius)
}

/// Intel package temperature through PawnIO's IntelMSR module. It only ever reads.
pub struct IntelPackageSource {
    module: Box<dyn Ioctl>,
    tjmax: f32,
}

impl IntelPackageSource {
    pub fn open(home: &Path) -> Result<Self, PawnIoError> {
        Self::with(Box::new(Module::open(home, INTEL_MODULE)?))
    }

    pub fn with(mut module: Box<dyn Ioctl>) -> Result<Self, PawnIoError> {
        let target = read_msr(module.as_mut(), MSR_TEMPERATURE_TARGET)?;
        let tjmax = decode_tjmax(target).ok_or_else(|| {
            PawnIoError::Unavailable(format!("the processor reports no rated temperature ({target:#x})"))
        })?;
        Ok(Self { module, tjmax })
    }
}

fn read_msr(module: &mut dyn Ioctl, msr: u64) -> io::Result<u64> {
    let mut out = [0u64; 1];
    module.call("ioctl_read_msr", &[msr], &mut out)?;
    Ok(out[0])
}

impl TempReader for IntelPackageSource {
    fn read_celsius(&mut self) -> io::Result<f32> {
        let status = read_msr(self.module.as_mut(), MSR_PACKAGE_THERM_STATUS)?;
        decode_package(status, self.tjmax).ok_or_else(|| io_other(format!("no valid package reading ({status:#x})")))
    }

    fn rated_max_c(&self) -> Option<f32> {
        Some(self.tjmax)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Raw values built from the layout in Intel's SDM (vol. 4) and LibreHardwareMonitor's
    /// `IntelCpu.cs`: TjMax in bits 23:16, the reading valid in bit 31 and its distance below
    /// TjMax in bits 22:16. Not captured from a processor.
    const TARGET_100: u64 = 100 << 16;
    const VALID: u64 = 0x8000_0000;

    #[test]
    fn the_package_temperature_is_tjmax_less_the_distance() {
        assert_eq!(decode_package(VALID | (38 << 16), 100.0), Some(62.0));
        // The other fields of the register change nothing.
        assert_eq!(decode_package(0xFFFF_FFFF_8880_0FFF | (38 << 16), 100.0), Some(62.0));
        assert_eq!(decode_package(38 << 16, 100.0), None, "the valid bit is clear");
        assert_eq!(decode_package(VALID | (101 << 16), 100.0), None, "below zero");
    }

    #[test]
    fn tjmax_is_accepted_only_when_a_processor_can_have_it() {
        assert_eq!(decode_tjmax(TARGET_100), Some(100.0));
        assert_eq!(decode_tjmax(TARGET_100 | 0x0A00_1234), Some(100.0));
        assert_eq!(decode_tjmax(0), None);
        assert_eq!(decode_tjmax(200 << 16), None);
    }

    type Calls = Arc<Mutex<Vec<(String, Vec<u64>)>>>;

    struct FakeMsr(Calls);

    impl Ioctl for FakeMsr {
        fn call(&mut self, name: &str, input: &[u64], output: &mut [u64]) -> io::Result<usize> {
            self.0.lock().unwrap().push((name.to_string(), input.to_vec()));
            output[0] = if input[0] == 0x1A2 { TARGET_100 } else { VALID | (45 << 16) };
            Ok(1)
        }
    }

    #[test]
    fn the_reader_only_reads_msrs() {
        let calls = Calls::default();
        let mut source = IntelPackageSource::with(Box::new(FakeMsr(Arc::clone(&calls)))).unwrap();
        assert_eq!(source.read_celsius().unwrap(), 55.0);
        assert_eq!(source.read_celsius().unwrap(), 55.0);
        assert_eq!(source.rated_max_c(), Some(100.0), "the processor's own rating");
        let read = |msr: u64| ("ioctl_read_msr".to_string(), vec![msr]);
        assert_eq!(*calls.lock().unwrap(), [read(0x1A2), read(0x1B1), read(0x1B1)], "TjMax once, then the package");
    }

    #[test]
    fn tctl_decodes_the_documented_layout() {
        // CurTmp = 400 steps = 50.0 C, range select clear.
        assert_eq!(decode_tctl(400 << 21), 50.0);
        // Range select set subtracts 49 C.
        assert_eq!(decode_tctl((400 << 21) | (1 << 19)), 1.0);
    }
}
