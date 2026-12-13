//! The one place `nvml.dll` is opened, and the flags the open uses.
//!
//! The service runs as LocalSystem. `nvml.dll` must come from System32, where the NVIDIA
//! driver installs it, and never from the DLL search path: a PATH directory may be
//! user-writable, so a load from one is code execution as SYSTEM. Both NVML callers (GPU fans
//! and GPU temperature) call [`load_nvml`]; `crates/canvas-svc/tests/nvml_source.rs` fails
//! when any other Rust source opens NVML itself.

use libloading::os::windows::{Library, LOAD_LIBRARY_SEARCH_SYSTEM32};

/// The bare file name: no directory or drive, so the load flags alone decide where Windows
/// looks.
const NVML_LIBRARY: &str = "nvml.dll";

/// The library name and load flags. The test below asserts this pair exactly.
fn nvml_load_spec() -> (&'static str, u32) {
    (NVML_LIBRARY, LOAD_LIBRARY_SEARCH_SYSTEM32)
}

/// Loads `nvml.dll` from System32 only.
pub(crate) fn load_nvml() -> Result<libloading::Library, libloading::Error> {
    let (name, flags) = nvml_load_spec();
    // SAFETY: loading a DLL runs its initialiser; `nvml.dll` is the NVIDIA driver library and
    // `LOAD_LIBRARY_SEARCH_SYSTEM32` restricts the search to System32.
    unsafe { Library::load_with_flags(name, flags) }.map(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;
    use libloading::os::windows::LOAD_WITH_ALTERED_SEARCH_PATH;

    #[test]
    fn nvml_loads_from_system32_only_and_by_its_bare_name() {
        let (name, flags) = nvml_load_spec();
        assert_eq!(name, "nvml.dll", "the library name must be exactly the bare file name");
        for path_char in ['/', '\\', ':'] {
            assert!(
                !name.contains(path_char),
                "the library name {name:?} holds {path_char:?}: a path element would let Windows reinterpret the load"
            );
        }
        assert_eq!(flags, LOAD_LIBRARY_SEARCH_SYSTEM32, "NVML must load from System32 only");
        assert_ne!(flags, 0, "zero flags mean the full DLL search path");
        assert_eq!(flags & LOAD_WITH_ALTERED_SEARCH_PATH, 0, "LOAD_WITH_ALTERED_SEARCH_PATH must not be set");
    }
}
