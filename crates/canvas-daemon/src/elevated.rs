//! The daemon and the tray never run as a chosen administrator.
//!
//! SignalRGB and the fan service need different rights; the daemon needs none. If the daemon
//! is started with a token the person chose to elevate it refuses to run, because an elevated
//! daemon would be able to write to the hardware the service owns. A full token alone is not
//! a chosen elevation: with UAC off or under the built-in Administrator a normal launch
//! carries one too, and those run (#949, A-181). The decision is
//! `canvas_proto::elevation::must_refuse`; this module only reads the three facts it takes.

use canvas_proto::elevation::TokenElevationKind;

/// Whether the current process must refuse to run under its token.
#[cfg(windows)]
pub fn must_refuse() -> bool {
    let (kind, uac_enabled, built_in_administrator) = probe();
    if kind == TokenElevationKind::Unknown {
        tracing::error!("could not read the token's elevation; refusing to run");
    }
    canvas_proto::elevation::must_refuse(kind, uac_enabled, built_in_administrator)
}

#[cfg(not(windows))]
pub fn must_refuse() -> bool {
    false
}

#[cfg(windows)]
fn probe() -> (TokenElevationKind, bool, bool) {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::TOKEN_QUERY;
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    // SAFETY: plain token queries on the current process. The token handle is closed on
    // every path out of this function.
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            // If the token cannot be opened, assume the worst and refuse.
            return (TokenElevationKind::Unknown, true, false);
        }
        let kind = elevation_kind(token);
        let built_in = built_in_administrator(token);
        let _ = CloseHandle(token);
        (kind, uac_enabled(), built_in)
    }
}

/// The token's elevation type by `TokenElevationType`; `Unknown` when the read fails.
#[cfg(windows)]
unsafe fn elevation_kind(token: windows::Win32::Foundation::HANDLE) -> TokenElevationKind {
    use windows::Win32::Security::{GetTokenInformation, TokenElevationType, TOKEN_ELEVATION_TYPE};

    // SAFETY: the out-pointer is to a local that outlives the call.
    unsafe {
        let mut kind = TOKEN_ELEVATION_TYPE::default();
        let mut returned: u32 = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevationType,
            Some(std::ptr::addr_of_mut!(kind).cast::<core::ffi::c_void>()),
            std::mem::size_of::<TOKEN_ELEVATION_TYPE>() as u32,
            &mut returned,
        );
        if ok.is_err() {
            return TokenElevationKind::Unknown;
        }
        TokenElevationKind::from_token_type(kind.0 as u32)
    }
}

/// Whether UAC is enabled (`EnableLUA` under the Policies\System key). A failed read counts
/// as enabled: the safe side, and the state of nearly every machine.
#[cfg(windows)]
fn uac_enabled() -> bool {
    use windows::core::w;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY_LOCAL_MACHINE, KEY_READ};

    // SAFETY: the key name is a static literal; the value buffer outlives the query, and
    // the key handle is closed on every path.
    unsafe {
        let mut key = windows::Win32::System::Registry::HKEY::default();
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, w!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\System"), Some(0), KEY_READ, &mut key) != ERROR_SUCCESS {
            return true;
        }
        let mut value: u32 = 1;
        let mut size = std::mem::size_of::<u32>() as u32;
        let ok = RegQueryValueExW(
            key,
            w!("EnableLUA"),
            None,
            None,
            Some(std::ptr::addr_of_mut!(value).cast::<u8>()),
            Some(&mut size),
        ) == ERROR_SUCCESS;
        let _ = RegCloseKey(key);
        !ok || value != 0
    }
}

/// Whether the token carries the built-in Administrator account (a SID ending in RID 500)
/// with its group enabled. Any failed read counts as "not the built-in account".
#[cfg(windows)]
unsafe fn built_in_administrator(token: windows::Win32::Foundation::HANDLE) -> bool {
    use windows::Win32::Security::{GetTokenInformation, TokenGroups};

    // SAFETY: the buffer is sized by a first call, sized again by the second, and every SID
    // pointer it returns points into that buffer, which outlives the reads. The buffer is a
    // byte vector, so the count and the entries are read back unaligned: TOKEN_GROUPS is a
    // u32 count, padding, then {SID pointer, attributes} entries of 16 bytes.
    unsafe {
        let mut needed: u32 = 0;
        let _ = GetTokenInformation(token, TokenGroups, None, 0, &mut needed);
        if needed == 0 {
            return false;
        }
        let mut buffer = vec![0u8; needed as usize];
        let mut returned: u32 = 0;
        if GetTokenInformation(token, TokenGroups, Some(buffer.as_mut_ptr().cast::<core::ffi::c_void>()), needed, &mut returned).is_err() {
            return false;
        }
        let base = buffer.as_ptr() as usize;
        let count = (base as *const u32).read_unaligned() as usize;
        let start = base;
        let end = start + returned as usize;
        (0..count).any(|i| {
            let Some(entry) = base.checked_add(8 + 16 * i) else { return false };
            if entry.checked_add(16).is_none_or(|e| e > end) {
                return false;
            }
            let sid = (entry as *const usize).read_unaligned();
            let attributes = ((entry + 8) as *const u32).read_unaligned();
            // SE_GROUP_ENABLED: the group is present in the token.
            attributes & 0x4 != 0 && sid_rid500(sid, start, end)
        })
    }
}

/// Whether the SID at `sid` (inside the span `start..end`) ends in sub-authority 500. A SID
/// is revision, sub-authority count, authority, then that many u32 sub-authorities; the
/// last one is the RID.
#[cfg(windows)]
unsafe fn sid_rid500(sid: usize, start: usize, end: usize) -> bool {
    // SAFETY: the caller checked the span; the header and the last sub-authority must lie
    // inside it, and a count that runs past the span is a bad read, not a panic.
    unsafe {
        if sid < start || sid.checked_add(8).is_none_or(|e| e > end) {
            return false;
        }
        let count = *((sid + 1) as *const u8) as usize;
        if count == 0 {
            return false;
        }
        let Some(rid_at) = sid.checked_add(8 + 4 * (count - 1)) else { return false };
        rid_at.checked_add(4).is_some_and(|e| e <= end) && *(rid_at as *const u32) == 500
    }
}

/// Why the daemon refused to start.
#[derive(Debug, thiserror::Error)]
#[error("canvas-rgbd must not run as administrator; run it as your normal user, without Run as administrator")]
pub struct ElevatedError;

impl ElevatedError {
    /// Checks the token and returns the error when the daemon must refuse to run.
    pub fn check() -> Result<(), Self> {
        if must_refuse() {
            Err(ElevatedError)
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_elevation_check_answers() {
        // The build may run elevated or not: the check must answer either way. The
        // daemon refuses to start when it must, which is what `check` enforces.
        if must_refuse() {
            assert!(ElevatedError::check().is_err(), "a token that must refuse is refused");
        } else {
            assert!(ElevatedError::check().is_ok(), "a normal process may start");
        }
    }
}
