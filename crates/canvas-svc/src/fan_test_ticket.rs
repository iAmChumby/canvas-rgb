//! Single-use permission ticket for starting the fan test (#1173).
//!
//! Only an elevated `canvas-rgb-svc.exe --allow-fan-test` writes `%ProgramData%\canvas-rgb\fan-test-ticket`,
//! with a private DACL (SYSTEM and Administrators only). The service checks the ticket on one
//! exclusively opened handle (no reparse point, not a directory, single hard link, owner SYSTEM or
//! Administrators, no non-admin write ACE), checks both the written timestamp and filesystem mtime
//! are not in the future and are within [`TICKET_MAX_AGE`], checks they agree within
//! [`MAX_CLOCK_SKEW_MS`], refuses any reused nonce or file ID, and deletes the verified ticket
//! before `test_start` runs.
//!
//! A ticket that fails trust verification (wrong owner, link, writable by a non-admin) is never
//! deleted or renamed: it is logged with its path and left alone.

use crate::secure::{self, FileId, PRIVATE_SDDL};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How long a ticket stays valid after `--allow-fan-test` writes it.
pub const TICKET_MAX_AGE: Duration = Duration::from_secs(10 * 60);
/// Largest ticket file accepted.
pub const MAX_TICKET_BYTES: usize = 256;
/// Largest allowed gap between the timestamp inside the file and its filesystem mtime.
/// Neither may ever be in the future.
pub const MAX_CLOCK_SKEW_MS: u64 = 5_000;
const NONCE_HEX_LEN: usize = 32;

/// Strict contents of `fan-test-ticket`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ticket {
    pub at_ms: u64,
    pub nonce: String,
}

impl Ticket {
    pub fn fresh(at_ms: u64) -> Self {
        Self { at_ms, nonce: random_nonce_hex() }
    }
}

fn random_nonce_hex() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let a = RandomState::new().build_hasher().finish();
    let b = RandomState::new().build_hasher().finish();
    format!("{a:016x}{b:016x}")
}

fn now_unix_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn valid_nonce(nonce: &str) -> bool {
    nonce.len() == NONCE_HEX_LEN && nonce.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Snapshot read from a single exclusively held handle to the ticket file.
#[derive(Debug, Clone)]
pub struct TicketSnapshot {
    pub bytes: Vec<u8>,
    pub is_dir: bool,
    pub is_reparse: bool,
    pub hard_links: u32,
    pub owner_trusted: bool,
    pub nonadmin_write: bool,
    pub mtime_ms: u64,
    pub file_id: FileId,
}

/// An opened ticket that has passed handle-level trust checks? The caller consumes it (marks it
/// for deletion) only after every check passes.
pub trait HeldTicket {
    fn snapshot(&self) -> &TicketSnapshot;
    fn delete_and_close(self: Box<Self>) -> io::Result<()>;
}

/// Filesystem seam for ticket issuance and verification.
pub trait TicketFs: Send + Sync {
    /// Checks the parent folder is a real directory owned by SYSTEM or Administrators with no
    /// non-admin write ACE.
    fn check_parent_trusted(&self, parent: &Path) -> io::Result<()>;
    /// Opens an existing ticket exclusively (no follow on reparse points). Returns `Ok(None)` if
    /// the file does not exist.
    fn open_ticket(&self, path: &Path) -> io::Result<Option<Box<dyn HeldTicket>>>;
    /// Writes `bytes` to a temp file born with [`PRIVATE_SDDL`], syncs it, and renames over `path`.
    fn write_private(&self, path: &Path, bytes: &[u8]) -> io::Result<()>;
}

/// Consumes one permission ticket before starting the fan test.
pub trait FanTestTicket: Send + Sync {
    fn consume(&self) -> Result<(), String>;
}

#[derive(Default)]
struct Consumed {
    nonces: BTreeSet<String>,
    file_ids: BTreeSet<(u32, u64)>,
}

/// Production ticket store backed by `%ProgramData%\canvas-rgb\fan-test-ticket`.
pub struct TicketStore<F: TicketFs, C: Fn() -> u64 + Send + Sync> {
    path: PathBuf,
    fs: F,
    clock: C,
    consumed: Mutex<Consumed>,
}

impl TicketStore<WinTicketFs, fn() -> u64> {
    pub fn real(path: PathBuf) -> Self {
        Self::new(path, WinTicketFs, now_unix_ms)
    }
}

impl<F: TicketFs, C: Fn() -> u64 + Send + Sync> TicketStore<F, C> {
    pub fn new(path: PathBuf, fs: F, clock: C) -> Self {
        Self { path, fs, clock, consumed: Mutex::new(Consumed::default()) }
    }

    pub fn consume_at(&self, now_ms: u64) -> Result<(), String> {
        let Some(parent) = self.path.parent() else {
            return Err("Fan test permission ticket path has no parent folder.".into());
        };
        self.fs
            .check_parent_trusted(parent)
            .map_err(|e| format!("Fan test permission folder is not trusted ({}): {e}", parent.display()))?;

        let held = self
            .fs
            .open_ticket(&self.path)
            .map_err(|e| format!("Could not open the fan test permission ticket ({}): {e}", self.path.display()))?;
        let Some(held) = held else {
            return Err("Start the fan test from the app so Windows can ask for permission first.".into());
        };

        let snap = held.snapshot().clone();
        if snap.is_reparse {
            tracing::error!(path = %self.path.display(), "refused fan test ticket: it is a link or junction; leaving it alone");
            return Err("The fan test permission ticket is a link and was refused.".into());
        }
        if snap.is_dir {
            tracing::error!(path = %self.path.display(), "refused fan test ticket: it is a folder; leaving it alone");
            return Err("The fan test permission ticket is not a file and was refused.".into());
        }
        if !snap.owner_trusted {
            tracing::error!(path = %self.path.display(), "refused fan test ticket: owner is not SYSTEM or Administrators; leaving it alone");
            return Err("The fan test permission ticket is not owned by an administrator and was refused.".into());
        }
        if snap.nonadmin_write {
            tracing::error!(path = %self.path.display(), "refused fan test ticket: writable by a non-admin; leaving it alone");
            return Err("The fan test permission ticket can be modified by a non-admin and was refused.".into());
        }
        if snap.hard_links != 1 {
            tracing::error!(path = %self.path.display(), links = snap.hard_links, "refused fan test ticket: hard link count is not 1; leaving it alone");
            return Err("The fan test permission ticket has multiple links and was refused.".into());
        }
        if snap.bytes.len() > MAX_TICKET_BYTES {
            return Err("The fan test permission ticket is too large and was refused.".into());
        }
        let ticket: Ticket = serde_json::from_slice(&snap.bytes)
            .map_err(|_| "The fan test permission ticket could not be read and was refused.".to_string())?;
        if !valid_nonce(&ticket.nonce) {
            return Err("The fan test permission ticket is invalid and was refused.".into());
        }
        if ticket.at_ms == 0 || snap.mtime_ms == 0 {
            return Err("The fan test permission ticket has no valid timestamp.".into());
        }
        if ticket.at_ms > now_ms || snap.mtime_ms > now_ms {
            return Err("The fan test permission ticket is dated in the future and was refused.".into());
        }
        let max_age_ms = TICKET_MAX_AGE.as_millis() as u64;
        if now_ms - ticket.at_ms > max_age_ms || now_ms - snap.mtime_ms > max_age_ms {
            return Err("The fan test permission expired. Ask Windows for permission again.".into());
        }
        if ticket.at_ms.abs_diff(snap.mtime_ms) > MAX_CLOCK_SKEW_MS {
            return Err("The fan test permission ticket timestamp does not match the file time and was refused.".into());
        }

        let mut consumed = self.consumed.lock().unwrap_or_else(|p| p.into_inner());
        let file_key = (snap.file_id.volume, snap.file_id.index);
        if consumed.nonces.contains(&ticket.nonce) || consumed.file_ids.contains(&file_key) {
            return Err("The fan test permission ticket was already used.".into());
        }

        // Delete the verified ticket before returning Ok so one ticket allows strictly one start.
        held.delete_and_close()
            .map_err(|e| format!("Could not remove the used fan test permission ticket: {e}"))?;
        consumed.nonces.insert(ticket.nonce);
        consumed.file_ids.insert(file_key);
        Ok(())
    }
}

impl<F: TicketFs, C: Fn() -> u64 + Send + Sync> FanTestTicket for TicketStore<F, C> {
    fn consume(&self) -> Result<(), String> {
        self.consume_at((self.clock)())
    }
}

/// Checks whether the elevated helper may write a ticket, then writes it.
pub fn issue_ticket(
    path: &Path,
    secured: bool,
    elevated: bool,
    fs: &dyn TicketFs,
    now_ms: u64,
) -> Result<(), String> {
    if !elevated {
        return Err("--allow-fan-test must run as administrator.".into());
    }
    if !secured {
        return Err("Refusing to write the fan test ticket: the machine home is not secured.".into());
    }
    let Some(parent) = path.parent() else {
        return Err("Fan test ticket path has no parent folder.".into());
    };
    fs.check_parent_trusted(parent)
        .map_err(|e| format!("Refusing to write the fan test ticket ({}): {e}", parent.display()))?;
    // Refuse to replace an untrusted entry or link at the destination.
    if let Some(existing) = fs.open_ticket(path).map_err(|e| format!("Could not check {}: {e}", path.display()))? {
        let snap = existing.snapshot();
        if snap.is_reparse || snap.is_dir || !snap.owner_trusted || snap.nonadmin_write {
            return Err(format!("Refusing to overwrite untrusted entry at {}; remove it by hand.", path.display()));
        }
    }
    let bytes = serde_json::to_vec(&Ticket::fresh(now_ms))
        .map_err(|e| format!("Could not encode fan test ticket: {e}"))?;
    fs.write_private(path, &bytes)
        .map_err(|e| format!("Could not write {}: {e}", path.display()))
}

/// Real Windows ticket filesystem: single-handle open, check, and delete-on-use.
pub struct WinTicketFs;

#[cfg(windows)]
fn filetime_to_unix_ms(ft: windows_sys::Win32::Foundation::FILETIME) -> u64 {
    let raw = (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime);
    const EPOCH_DIFF_100NS: u64 = 116_444_736_000_000_000;
    raw.saturating_sub(EPOCH_DIFF_100NS) / 10_000
}

#[cfg(windows)]
struct WinHeldTicket {
    handle: windows_sys::Win32::Foundation::HANDLE,
    snapshot: TicketSnapshot,
}

#[cfg(windows)]
unsafe impl Send for WinHeldTicket {}

#[cfg(windows)]
impl Drop for WinHeldTicket {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        // SAFETY: owned handle opened in `open_ticket`, closed once here.
        unsafe {
            CloseHandle(self.handle);
        }
    }
}

#[cfg(windows)]
impl HeldTicket for WinHeldTicket {
    fn snapshot(&self) -> &TicketSnapshot {
        &self.snapshot
    }

    fn delete_and_close(self: Box<Self>) -> io::Result<()> {
        use windows_sys::Win32::Storage::FileSystem::{
            FileDispositionInfo, SetFileInformationByHandle, FILE_DISPOSITION_INFO,
        };
        let info = FILE_DISPOSITION_INFO { DeleteFile: true };
        // SAFETY: `self.handle` is valid and held with DELETE access and share mode 0.
        let ok = unsafe {
            SetFileInformationByHandle(
                self.handle,
                FileDispositionInfo,
                (&info as *const FILE_DISPOSITION_INFO).cast(),
                std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        // `Drop` closes the handle and Windows deletes the file.
        Ok(())
    }
}

#[cfg(windows)]
fn handle_security_info(handle: windows_sys::Win32::Foundation::HANDLE) -> io::Result<(bool, bool)> {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{GetSecurityInfo, SE_FILE_OBJECT};
    use windows_sys::Win32::Security::{ACL, DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION};

    let mut owner: *mut c_void = std::ptr::null_mut();
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut descriptor: *mut c_void = std::ptr::null_mut();
    // SAFETY: `handle` is open with READ_CONTROL; `owner` and `dacl` point inside `descriptor`.
    let status = unsafe {
        GetSecurityInfo(
            handle,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            std::ptr::null_mut(),
            &mut dacl,
            std::ptr::null_mut(),
            &mut descriptor,
        )
    };
    if status != 0 {
        return Err(io::Error::from_raw_os_error(status as i32));
    }
    let result = (|| {
        let owner_sid = secure::sid_string(owner)?;
        let owner_trusted = secure::owner_is_trusted_sid(&owner_sid);
        let nonadmin_write = if dacl.is_null() {
            true
        } else {
            secure::acl_grants_nonadmin(dacl, secure::ENTRY_WRITE_MASK)?
        };
        Ok((owner_trusted, nonadmin_write))
    })();
    // SAFETY: `descriptor` came from `GetSecurityInfo` and is freed once.
    unsafe {
        LocalFree(descriptor);
    }
    result
}

#[cfg(windows)]
impl TicketFs for WinTicketFs {
    fn check_parent_trusted(&self, parent: &Path) -> io::Result<()> {
        use crate::secure::FsAcl;
        let fs = secure::WinFs;
        if !fs.exists(parent)? {
            return Err(io::Error::new(io::ErrorKind::NotFound, "folder does not exist"));
        }
        if fs.is_reparse(parent)? {
            return Err(io::Error::other("folder is a junction or symlink"));
        }
        if !fs.is_dir(parent)? {
            return Err(io::Error::other("path is not a folder"));
        }
        if !fs.owner_trusted(parent)? {
            return Err(io::Error::other("folder is not owned by SYSTEM or Administrators"));
        }
        if fs.has_nonadmin_write(parent)? {
            return Err(io::Error::other("folder has write access granted to a non-admin"));
        }
        Ok(())
    }

    fn open_ticket(&self, path: &Path) -> io::Result<Option<Box<dyn HeldTicket>>> {
        use windows_sys::Win32::Foundation::{
            CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, INVALID_HANDLE_VALUE,
        };
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, GetFileInformationByHandle, ReadFile, BY_HANDLE_FILE_INFORMATION,
            DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_FLAG_BACKUP_SEMANTICS,
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, OPEN_EXISTING, READ_CONTROL,
        };

        let target = secure::wide(path.as_os_str());
        // Share mode 0 prevents concurrent rename/write/delete while we verify and consume.
        // SAFETY: `target` is NUL-terminated.
        let handle = unsafe {
            CreateFileW(
                target.as_ptr(),
                FILE_GENERIC_READ | READ_CONTROL | DELETE,
                0,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            let err = io::Error::last_os_error();
            return match err.raw_os_error().map(|c| c as u32) {
                Some(ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) => Ok(None),
                _ => Err(err),
            };
        }
        let inspected = (|| -> io::Result<TicketSnapshot> {
            // SAFETY: all-zero BY_HANDLE_FILE_INFORMATION is a valid out buffer.
            let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
            // SAFETY: `handle` is valid.
            if unsafe { GetFileInformationByHandle(handle, &mut info) } == 0 {
                return Err(io::Error::last_os_error());
            }
            let is_dir = info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0;
            let is_reparse = info.dwFileAttributes & secure::FILE_ATTRIBUTE_REPARSE_POINT != 0;
            let (owner_trusted, nonadmin_write) = handle_security_info(handle)?;
            let mut bytes = Vec::new();
            if !is_dir && !is_reparse && owner_trusted && !nonadmin_write && info.nNumberOfLinks == 1 {
                let mut buf = [0u8; MAX_TICKET_BYTES + 1];
                let mut read = 0u32;
                // SAFETY: `handle` is valid and `buf` is live.
                if unsafe { ReadFile(handle, buf.as_mut_ptr(), buf.len() as u32, &mut read, std::ptr::null_mut()) } == 0 {
                    return Err(io::Error::last_os_error());
                }
                bytes.extend_from_slice(&buf[..read as usize]);
            }
            Ok(TicketSnapshot {
                bytes,
                is_dir,
                is_reparse,
                hard_links: info.nNumberOfLinks,
                owner_trusted,
                nonadmin_write,
                mtime_ms: filetime_to_unix_ms(info.ftLastWriteTime),
                file_id: FileId {
                    volume: info.dwVolumeSerialNumber,
                    index: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
                },
            })
        })();
        match inspected {
            Ok(snapshot) => Ok(Some(Box::new(WinHeldTicket { handle, snapshot }))),
            Err(e) => {
                // SAFETY: closing on error path.
                unsafe {
                    CloseHandle(handle);
                }
                Err(e)
            }
        }
    }

    fn write_private(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, FlushFileBuffers, MoveFileExW, WriteFile, CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_WRITE,
            MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        };

        let tmp = path.with_file_name(format!(
            "{}.{}.tmp",
            path.file_name().and_then(|n| n.to_str()).unwrap_or("fan-test-ticket"),
            random_nonce_hex(),
        ));
        let descriptor = secure::SddlDescriptor::parse_sddl(PRIVATE_SDDL)?;
        let attrs = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor.0,
            bInheritHandle: 0,
        };
        let wide_tmp = secure::wide(tmp.as_os_str());
        // SAFETY: `wide_tmp` is NUL-terminated; `attrs` and `descriptor` stay alive for the call.
        let handle = unsafe {
            CreateFileW(
                wide_tmp.as_ptr(),
                FILE_GENERIC_WRITE,
                0,
                &attrs,
                CREATE_NEW,
                FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let written = (|| -> io::Result<()> {
            let mut offset = 0;
            while offset < bytes.len() {
                let mut wrote = 0u32;
                let chunk = &bytes[offset..];
                // SAFETY: `handle` is valid and `chunk` is live.
                if unsafe {
                    WriteFile(handle, chunk.as_ptr(), chunk.len() as u32, &mut wrote, std::ptr::null_mut())
                } == 0
                {
                    return Err(io::Error::last_os_error());
                }
                offset += wrote as usize;
            }
            // SAFETY: `handle` is valid.
            if unsafe { FlushFileBuffers(handle) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        })();
        // SAFETY: `handle` was opened above and is closed once.
        unsafe {
            CloseHandle(handle);
        }
        written?;
        let wide_path = secure::wide(path.as_os_str());
        // SAFETY: both wide strings are NUL-terminated.
        if unsafe { MoveFileExW(wide_tmp.as_ptr(), wide_path.as_ptr(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

#[cfg(not(windows))]
impl TicketFs for WinTicketFs {
    fn check_parent_trusted(&self, _parent: &Path) -> io::Result<()> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "fan test tickets require Windows"))
    }
    fn open_ticket(&self, _path: &Path) -> io::Result<Option<Box<dyn HeldTicket>>> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "fan test tickets require Windows"))
    }
    fn write_private(&self, _path: &Path, _bytes: &[u8]) -> io::Result<()> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "fan test tickets require Windows"))
    }
}

/// True when this process runs with an elevated administrator token.
#[cfg(windows)]
pub fn is_elevated() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: `token` receives the process token and is closed below.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return false;
    }
    let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut ret = 0u32;
    // SAFETY: `token` is valid and `elevation` matches `TokenElevation`.
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret,
        )
    };
    // SAFETY: `token` is closed once.
    unsafe {
        CloseHandle(token);
    }
    ok != 0 && elevation.TokenIsElevated != 0
}

#[cfg(not(windows))]
pub fn is_elevated() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    const T0: u64 = 1_700_000_000_000;

    #[derive(Clone, Default)]
    struct FakeTicketState {
        parent_err: Option<String>,
        file: Option<TicketSnapshot>,
        deleted_count: usize,
        written: Option<Vec<u8>>,
    }

    #[derive(Clone, Default)]
    struct FakeTicketFs(Arc<Mutex<FakeTicketState>>);

    struct FakeHeld {
        state: Arc<Mutex<FakeTicketState>>,
        snap: TicketSnapshot,
    }

    impl HeldTicket for FakeHeld {
        fn snapshot(&self) -> &TicketSnapshot {
            &self.snap
        }
        fn delete_and_close(self: Box<Self>) -> io::Result<()> {
            let mut st = self.state.lock().unwrap();
            st.file = None;
            st.deleted_count += 1;
            Ok(())
        }
    }

    impl TicketFs for FakeTicketFs {
        fn check_parent_trusted(&self, _parent: &Path) -> io::Result<()> {
            match &self.0.lock().unwrap().parent_err {
                Some(msg) => Err(io::Error::other(msg.clone())),
                None => Ok(()),
            }
        }
        fn open_ticket(&self, _path: &Path) -> io::Result<Option<Box<dyn HeldTicket>>> {
            let snap = self.0.lock().unwrap().file.clone();
            Ok(snap.map(|s| Box::new(FakeHeld { state: Arc::clone(&self.0), snap: s }) as Box<dyn HeldTicket>))
        }
        fn write_private(&self, _path: &Path, bytes: &[u8]) -> io::Result<()> {
            let mut st = self.0.lock().unwrap();
            st.written = Some(bytes.to_vec());
            let ticket: Ticket = serde_json::from_slice(bytes).unwrap();
            st.file = Some(good_snap(ticket.at_ms, &ticket.nonce, 1));
            Ok(())
        }
    }

    fn good_snap(at_ms: u64, nonce: &str, id: u64) -> TicketSnapshot {
        TicketSnapshot {
            bytes: serde_json::to_vec(&Ticket { at_ms, nonce: nonce.into() }).unwrap(),
            is_dir: false,
            is_reparse: false,
            hard_links: 1,
            owner_trusted: true,
            nonadmin_write: false,
            mtime_ms: at_ms,
            file_id: FileId { volume: 1, index: id },
        }
    }

    fn store_with(snap: Option<TicketSnapshot>) -> (TicketStore<FakeTicketFs, impl Fn() -> u64 + Send + Sync>, FakeTicketFs) {
        let fs = FakeTicketFs::default();
        fs.0.lock().unwrap().file = snap;
        let path = PathBuf::from(r"C:\ProgramData\canvas-rgb\fan-test-ticket");
        (TicketStore::new(path, fs.clone(), || T0), fs)
    }

    const NONCE_A: &str = "0123456789abcdef0123456789abcdef";
    const NONCE_B: &str = "fedcba9876543210fedcba9876543210";

    #[test]
    fn no_ticket_is_refused() {
        let (store, _) = store_with(None);
        assert!(store.consume_at(T0).is_err());
    }

    #[test]
    fn valid_ticket_is_consumed_once_and_deleted() {
        let (store, fs) = store_with(Some(good_snap(T0 - 1_000, NONCE_A, 10)));
        assert!(store.consume_at(T0).is_ok());
        assert_eq!(fs.0.lock().unwrap().deleted_count, 1);
        assert!(fs.0.lock().unwrap().file.is_none());
        // Reused after deletion: refused.
        assert!(store.consume_at(T0).is_err());
    }

    #[test]
    fn old_ticket_is_refused_and_left_alone() {
        let too_old = T0 - TICKET_MAX_AGE.as_millis() as u64 - 1;
        let (store, fs) = store_with(Some(good_snap(too_old, NONCE_A, 11)));
        assert!(store.consume_at(T0).unwrap_err().contains("expired"));
        assert_eq!(fs.0.lock().unwrap().deleted_count, 0);
    }

    #[test]
    fn future_dated_ticket_is_refused() {
        let (store, _) = store_with(Some(good_snap(T0 + 1, NONCE_A, 12)));
        assert!(store.consume_at(T0).unwrap_err().contains("future"));
        let mut future_mtime = good_snap(T0, NONCE_A, 13);
        future_mtime.mtime_ms = T0 + 1;
        let (store2, _) = store_with(Some(future_mtime));
        assert!(store2.consume_at(T0).unwrap_err().contains("future"));
    }

    #[test]
    fn copied_ticket_with_fresh_mtime_or_replayed_nonce_or_hard_link_is_refused() {
        // Old content copied so mtime looks fresh.
        let mut mismatched = good_snap(T0 - 60_000, NONCE_A, 14);
        mismatched.mtime_ms = T0;
        let (store, _) = store_with(Some(mismatched));
        assert!(store.consume_at(T0).unwrap_err().contains("does not match"));

        // Hard link (copied directory entry).
        let mut linked = good_snap(T0, NONCE_A, 15);
        linked.hard_links = 2;
        let (store, fs) = store_with(Some(linked));
        assert!(store.consume_at(T0).unwrap_err().contains("links"));
        assert_eq!(fs.0.lock().unwrap().deleted_count, 0);

        // Same nonce placed back after first use.
        let (store, fs) = store_with(Some(good_snap(T0, NONCE_A, 16)));
        assert!(store.consume_at(T0).is_ok());
        fs.0.lock().unwrap().file = Some(good_snap(T0, NONCE_A, 17));
        assert!(store.consume_at(T0).unwrap_err().contains("already used"));

        // Same file ID with a different nonce.
        fs.0.lock().unwrap().file = Some(good_snap(T0, NONCE_B, 16));
        assert!(store.consume_at(T0).unwrap_err().contains("already used"));
    }

    #[test]
    fn link_wrong_owner_and_nonadmin_writable_are_refused_and_never_deleted() {
        let mut reparse = good_snap(T0, NONCE_A, 20);
        reparse.is_reparse = true;
        let (store, fs) = store_with(Some(reparse));
        assert!(store.consume_at(T0).unwrap_err().contains("link"));
        assert_eq!(fs.0.lock().unwrap().deleted_count, 0);

        let mut wrong_owner = good_snap(T0, NONCE_A, 21);
        wrong_owner.owner_trusted = false;
        let (store, fs) = store_with(Some(wrong_owner));
        assert!(store.consume_at(T0).unwrap_err().contains("administrator"));
        assert_eq!(fs.0.lock().unwrap().deleted_count, 0);

        let mut writable = good_snap(T0, NONCE_A, 22);
        writable.nonadmin_write = true;
        let (store, fs) = store_with(Some(writable));
        assert!(store.consume_at(T0).unwrap_err().contains("non-admin"));
        assert_eq!(fs.0.lock().unwrap().deleted_count, 0);
    }

    #[test]
    fn two_starts_racing_only_one_succeeds() {
        let fs = FakeTicketFs::default();
        fs.0.lock().unwrap().file = Some(good_snap(T0, NONCE_A, 30));
        let store = Arc::new(TicketStore::new(PathBuf::from(r"C:\ProgramData\canvas-rgb\fan-test-ticket"), fs.clone(), || T0));
        let s1 = Arc::clone(&store);
        let s2 = Arc::clone(&store);
        let h1 = std::thread::spawn(move || s1.consume_at(T0));
        let h2 = std::thread::spawn(move || s2.consume_at(T0));
        let results = [h1.join().unwrap(), h2.join().unwrap()];
        let ok_count = results.iter().filter(|r| r.is_ok()).count();
        assert_eq!(ok_count, 1, "exactly one racing start may win: {results:?}");
        assert_eq!(fs.0.lock().unwrap().deleted_count, 1);
    }

    #[test]
    fn issue_requires_elevation_and_secured_home_and_refuses_untrusted_existing() {
        let path = PathBuf::from(r"C:\ProgramData\canvas-rgb\fan-test-ticket");
        let fs = FakeTicketFs::default();
        assert!(issue_ticket(&path, true, false, &fs, T0).unwrap_err().contains("administrator"));
        assert!(issue_ticket(&path, false, true, &fs, T0).unwrap_err().contains("not secured"));
        let mut link = good_snap(T0, NONCE_A, 40);
        link.is_reparse = true;
        fs.0.lock().unwrap().file = Some(link);
        assert!(issue_ticket(&path, true, true, &fs, T0).unwrap_err().contains("untrusted"));
        assert!(fs.0.lock().unwrap().written.is_none());

        fs.0.lock().unwrap().file = None;
        assert!(issue_ticket(&path, true, true, &fs, T0).is_ok());
        assert!(fs.0.lock().unwrap().written.is_some());
    }

    #[test]
    fn extra_fields_and_bad_nonce_are_refused() {
        let mut extra = good_snap(T0, NONCE_A, 50);
        extra.bytes = format!(r#"{{"at_ms":{T0},"nonce":"{NONCE_A}","extra":1}}"#).into_bytes();
        let (store, _) = store_with(Some(extra));
        assert!(store.consume_at(T0).is_err());

        let (store, _) = store_with(Some(good_snap(T0, "not-hex", 51)));
        assert!(store.consume_at(T0).is_err());
    }
}
