//! Running the downloaded installer. The file is opened denying write and delete to everyone
//! else, read back, checked against the release key once more, and started while that handle is
//! held, so nothing can swap the file between the check and the start.

use std::io::Read;
use std::path::Path;

// Starting Setup lives in `canvas-client`, which `canvas-rgb rollback` uses too.
pub use canvas_client::launch::*;

#[derive(Debug, PartialEq, Eq)]
pub enum LaunchError {
    /// The file failed its signature check and was deleted.
    VerifyFailed,
    Declined,
    Failed(String),
}

#[cfg(windows)]
fn open_deny_write(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    // FILE_SHARE_READ only: no other handle may write, delete or rename the file while this lives.
    std::fs::OpenOptions::new().read(true).share_mode(1).open(path)
}

#[cfg(not(windows))]
fn open_deny_write(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::File::open(path)
}

/// Opens `path` denying write/delete, reads it, runs `verify` on the bytes and, when they pass,
/// `run` with the handle still open. A failed check deletes the file.
pub fn run_locked(
    path: &Path,
    verify: &dyn Fn(&[u8]) -> bool,
    run: &dyn Fn(&Path) -> Result<Started, RunError>,
) -> Result<Started, LaunchError> {
    let mut file = open_deny_write(path).map_err(|e| LaunchError::Failed(format!("could not open the installer: {e}")))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|e| LaunchError::Failed(format!("could not read the installer: {e}")))?;
    if !verify(&bytes) {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(LaunchError::VerifyFailed);
    }
    let outcome = run(path);
    drop(file);
    outcome.map_err(|e| match e {
        RunError::Declined => LaunchError::Declined,
        RunError::Failed(m) => LaunchError::Failed(m),
    })
}
