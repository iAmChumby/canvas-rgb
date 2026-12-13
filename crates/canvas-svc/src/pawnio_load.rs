//! The one place `PawnIOLib.dll` is opened, and the flags the open uses.
//!
//! The service runs as LocalSystem. The DLL sits in an admin-owned folder, so the file itself
//! is safe; with a default load its own dependencies would still resolve through the standard
//! DLL search path (the program folder, System32, then PATH), and a PATH folder may be
//! user-writable. [`load_pawnio`] searches the DLL's own folder and System32 only.
//!
//! `LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR` requires a fully qualified path, so a relative install
//! folder is refused before the loader is called. The flags and their meaning are Microsoft's
//! documented ones: <https://learn.microsoft.com/en-us/windows/win32/api/libloaderapi/nf-libloaderapi-loadlibraryexw>
//! ("Directories in the standard search path are not searched"; the DLL's folder "is searched
//! only for dependencies of the DLL to be loaded").
//!
//! `crates/canvas-svc/tests/nvml_source.rs` fails when any other service source opens a
//! library itself.

use libloading::os::windows::{Library, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32};
use std::io;
use std::path::{Path, PathBuf};

/// The bare file name, joined to the install folder by [`pawnio_load_spec`].
const PAWNIO_LIBRARY: &str = "PawnIOLib.dll";

/// The absolute DLL path and the load flags. The test below asserts this pair exactly.
fn pawnio_load_spec(home: &Path) -> io::Result<(PathBuf, u32)> {
    if !home.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{}: the PawnIO install folder is not an absolute path", home.display()),
        ));
    }
    let flags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32;
    Ok((home.join(PAWNIO_LIBRARY), flags))
}

/// Loads `PawnIOLib.dll` from `home`, with its dependencies searched only in `home` and
/// System32. A relative `home` is an error naming it; the loader is never called for one.
pub(crate) fn load_pawnio(home: &Path) -> io::Result<libloading::Library> {
    let (path, flags) = pawnio_load_spec(home)?;
    // SAFETY: loading a DLL runs its initialiser. The path comes from the admin-owned install
    // folder (`pawnio_home` names the default there), and the flags restrict the DLL and its
    // dependencies to that folder and System32. The handle stays alive with the returned value.
    unsafe { Library::load_with_flags(&path, flags) }
        .map(Into::into)
        .map_err(|e| io::Error::other(format!("{}: {e}", path.display())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use libloading::os::windows::{
        LOAD_LIBRARY_SEARCH_APPLICATION_DIR, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_USER_DIRS,
        LOAD_WITH_ALTERED_SEARCH_PATH,
    };

    #[test]
    fn pawnio_loads_from_its_own_folder_and_system32_only() {
        let home = std::env::temp_dir().join("canvas-rgb-pawnio-test");
        let (path, flags) = pawnio_load_spec(&home).expect("an absolute install folder");
        assert_eq!(path, home.join("PawnIOLib.dll"));
        assert_eq!(
            flags,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
            "PawnIO's dependencies must come from its own folder and System32 only"
        );
        assert_ne!(flags, 0, "zero flags mean the full DLL search path");
        for forbidden in [
            LOAD_LIBRARY_SEARCH_APPLICATION_DIR,
            LOAD_LIBRARY_SEARCH_USER_DIRS,
            LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
            LOAD_WITH_ALTERED_SEARCH_PATH,
        ] {
            assert_eq!(flags & forbidden, 0, "{forbidden:#x} must not be set");
        }
    }

    #[test]
    fn a_relative_home_is_refused_before_the_loader_runs() {
        let error = load_pawnio(Path::new("pawnio-test-relative")).expect_err("a relative home is refused");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        let text = error.to_string();
        assert!(text.contains("pawnio-test-relative"), "the error names the folder: {text}");
        assert!(text.contains("not an absolute path"), "the error says why: {text}");
    }
}
