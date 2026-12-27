//! Taking turns with other monitoring programs at the Super I/O chip (#924).
//!
//! The chip is reached in several port accesses (page, index, data), so a second program that
//! gets in between sends the data to its own register. HWiNFO, AIDA64, SIV, Argus Monitor and
//! LibreHardwareMonitor (which FanControl reads through) hold one named Windows mutex around
//! each sequence:
//! <https://github.com/LibreHardwareMonitor/LibreHardwareMonitor/blob/master/LibreHardwareMonitorLib/Hardware/Mutexes.cs>
//! and <https://help.argusmonitor.com/simultaneous_access/>.

use std::io;
use std::time::Duration;
use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::System::Threading::{
    CreateMutexExW, OpenMutexW, ReleaseMutex, WaitForSingleObject, MUTEX_ALL_ACCESS, MUTEX_MODIFY_STATE,
    SYNCHRONIZATION_SYNCHRONIZE,
};

/// The name the tools above share for the ISA bus, where the Super I/O chip is.
pub const ISA_BUS_MUTEX: &str = r"Global\Access_ISABUS.HTP.Method";
/// How long a read or a duty write waits for its turn.
pub const ACCESS_WAIT: Duration = Duration::from_millis(100);
/// How long a handback to BIOS waits for its turn before it writes anyway.
pub const HANDBACK_WAIT: Duration = Duration::from_secs(2);

/// Full control for everyone, as LibreHardwareMonitor creates it: the service creates the mutex
/// as LocalSystem, and a tool run by the signed-in person has to be able to open it.
const SHARED_SDDL: &str = "D:(A;;0x001F0001;;;WD)";

/// The turn, held until it is dropped.
pub trait IsaGuard {}

impl IsaGuard for () {}

/// Something that gives turns at the chip.
pub trait IsaLock: Send {
    /// The turn, or `None` when someone else kept it for all of `wait`. A Windows mutex belongs
    /// to the thread that took it, so the guard is not `Send`: take it and drop it in one call.
    fn lock(&self, wait: Duration) -> Option<Box<dyn IsaGuard>>;
}

/// No one to take turns with: fakes that test something else.
pub struct NoLock;

impl IsaLock for NoLock {
    fn lock(&self, _wait: Duration) -> Option<Box<dyn IsaGuard>> {
        Some(Box::new(()))
    }
}

/// The error of a read or write that did not get its turn. No port was touched.
pub fn busy() -> io::Error {
    io::Error::new(io::ErrorKind::WouldBlock, "another program is using the fan chip")
}

pub fn is_busy(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::WouldBlock
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A named Windows mutex. When it can be neither made nor opened (another object has the name,
/// or its owner keeps this account out), every turn is given at once: the chip is then used as
/// it was before #924, and the log says so.
pub struct NamedMutex {
    handle: HANDLE,
}

// SAFETY: a mutex handle may be used from any thread of the process; only ownership is per
// thread, and that stays inside [`MutexGuard`], which is not `Send`.
unsafe impl Send for NamedMutex {}

impl NamedMutex {
    pub fn open(name: &str) -> Self {
        let wide_name = wide(name);
        let sddl = wide(SHARED_SDDL);
        let mut descriptor = std::ptr::null_mut();
        // SAFETY: `sddl` is a NUL-terminated string and `descriptor` a valid out pointer.
        let converted = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(), SDDL_REVISION_1, &mut descriptor, std::ptr::null_mut())
        };
        let mut handle: HANDLE = std::ptr::null_mut();
        if converted != 0 {
            let attributes = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: descriptor,
                bInheritHandle: 0,
            };
            // SAFETY: the attributes and the name outlive the call. An existing mutex is opened.
            handle = unsafe { CreateMutexExW(&attributes, wide_name.as_ptr(), 0, MUTEX_ALL_ACCESS) };
            // SAFETY: the descriptor came from the conversion above and is freed once.
            unsafe { LocalFree(descriptor) };
        }
        if handle.is_null() {
            // SAFETY: the name is a NUL-terminated string.
            handle = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE | MUTEX_MODIFY_STATE, 0, wide_name.as_ptr()) };
        }
        if handle.is_null() {
            tracing::warn!(name, error = %io::Error::last_os_error(), "cannot open the lock that monitoring programs share; the fan chip is used without taking turns");
        }
        Self { handle }
    }
}

impl IsaLock for NamedMutex {
    fn lock(&self, wait: Duration) -> Option<Box<dyn IsaGuard>> {
        if self.handle.is_null() {
            return Some(Box::new(()));
        }
        let millis = u32::try_from(wait.as_millis()).unwrap_or(u32::MAX - 1);
        // SAFETY: the handle is open for as long as `self` lives.
        match unsafe { WaitForSingleObject(self.handle, millis) } {
            WAIT_OBJECT_0 => Some(Box::new(MutexGuard { handle: self.handle })),
            // The program that held it ended without releasing it. The turn is ours.
            WAIT_ABANDONED => {
                tracing::warn!("a program ended while it held the fan chip lock");
                Some(Box::new(MutexGuard { handle: self.handle }))
            }
            _ => None,
        }
    }
}

impl Drop for NamedMutex {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: opened in `open`, closed once.
            unsafe { CloseHandle(self.handle) };
        }
    }
}

struct MutexGuard {
    handle: HANDLE,
}

impl IsaGuard for MutexGuard {}

impl Drop for MutexGuard {
    fn drop(&mut self) {
        // SAFETY: this thread took the mutex (the guard cannot leave it) and releases it once.
        unsafe { ReleaseMutex(self.handle) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A name of this test run's own: the real one is never touched by a test.
    fn name(test: &str) -> String {
        format!(r"Local\canvas-rgb-test-isa-{test}-{}", std::process::id())
    }

    #[test]
    fn a_second_holder_waits_and_times_out_until_the_first_lets_go() {
        let name = name("turns");
        let mine = NamedMutex::open(&name);
        let held = mine.lock(Duration::ZERO).expect("free");
        let other = name.clone();
        let refused = std::thread::spawn(move || NamedMutex::open(&other).lock(Duration::from_millis(20)).is_none());
        assert!(refused.join().unwrap(), "held elsewhere");
        drop(held);
        let other = name.clone();
        let taken = std::thread::spawn(move || NamedMutex::open(&other).lock(Duration::ZERO).is_some());
        assert!(taken.join().unwrap(), "released");
    }

    #[test]
    fn an_abandoned_mutex_is_taken_over() {
        let name = name("abandoned");
        let mine = NamedMutex::open(&name);
        let other = name.clone();
        std::thread::spawn(move || {
            let theirs = NamedMutex::open(&other);
            std::mem::forget(theirs.lock(Duration::ZERO).expect("free"));
            std::mem::forget(theirs);
        })
        .join()
        .unwrap();
        assert!(mine.lock(Duration::ZERO).is_some());
    }
}
