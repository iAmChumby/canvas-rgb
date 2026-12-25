//! The tray never runs as an administrator the person chose (done-line): such a launch shows a
//! message and exits. `canvas_proto::elevation` says which tokens that is; this module reads them.

#[cfg(windows)]
use canvas_proto::elevation::Token;

/// Whether this process must not start.
#[cfg(windows)]
pub fn must_refuse() -> bool {
    canvas_proto::elevation::must_refuse(token())
}

#[cfg(not(windows))]
pub fn must_refuse() -> bool {
    false
}

/// What Windows says about this process's token, or `None` when any part of it cannot be read.
#[cfg(windows)]
fn token() -> Option<Token> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        IsWellKnownSid, TokenElevation, TokenElevationType, TokenUser, WinAccountAdministratorSid,
        WinLocalSystemSid, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    // SAFETY: plain queries on this process's own token, closed below. `read` gives back a buffer
    // Windows filled for the class it was asked for, aligned to 8 bytes and at least as large as the
    // struct read from it, and the user's SID lies in the buffer that `user` keeps alive.
    unsafe {
        let mut handle = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut handle).ok()?;
        let kind = read(handle, TokenElevationType);
        let elevation = read(handle, TokenElevation);
        let user = read(handle, TokenUser);
        let _ = CloseHandle(handle);
        let (kind, elevation, user) = (kind?, elevation?, user?);
        let sid = (*user.as_ptr().cast::<TOKEN_USER>()).User.Sid;
        Some(Token {
            kind: *kind.as_ptr().cast::<u32>(),
            elevated: (*elevation.as_ptr().cast::<TOKEN_ELEVATION>()).TokenIsElevated != 0,
            uac_on: uac_on(),
            built_in_administrator: IsWellKnownSid(sid, WinAccountAdministratorSid).as_bool(),
            system: IsWellKnownSid(sid, WinLocalSystemSid).as_bool(),
        })
    }
}

/// One `GetTokenInformation` answer.
///
/// # Safety
/// `handle` is an open token with `TOKEN_QUERY`.
#[cfg(windows)]
unsafe fn read(
    handle: windows::Win32::Foundation::HANDLE,
    class: windows::Win32::Security::TOKEN_INFORMATION_CLASS,
) -> Option<Vec<u64>> {
    // SAFETY: the buffer is as large as the size passed with it.
    unsafe {
        let mut size = 0u32;
        let _ = windows::Win32::Security::GetTokenInformation(handle, class, None, 0, &mut size);
        if size == 0 {
            return None;
        }
        let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
        windows::Win32::Security::GetTokenInformation(handle, class, Some(buffer.as_mut_ptr().cast()), size, &mut size)
            .ok()?;
        Some(buffer)
    }
}

/// Whether UAC is on: `EnableLUA` is anything but 0. A failed read counts as on.
#[cfg(windows)]
fn uac_on() -> bool {
    use windows::core::w;
    use windows::Win32::Foundation::ERROR_SUCCESS;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};

    let mut value = 1u32;
    let mut size = 4u32;
    // SAFETY: the names are literals, and Windows writes a DWORD into `value` or nothing.
    let answer = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\System"),
            w!("EnableLUA"),
            RRF_RT_REG_DWORD,
            None,
            Some(std::ptr::addr_of_mut!(value).cast()),
            Some(&mut size),
        )
    };
    answer != ERROR_SUCCESS || value != 0
}

/// Tells the user why canvas-rgb did not start.
#[cfg(windows)]
pub fn refuse() {
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

    // SAFETY: both strings are static, NUL-terminated wide literals; no owner handle.
    unsafe {
        MessageBoxW(
            None,
            w!("canvas-rgb can't start as an administrator. Close this and open canvas-rgb normally, without Run as administrator."),
            w!("canvas-rgb"),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(not(windows))]
pub fn refuse() {}
