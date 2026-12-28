//! On-disk state: `config.toml`, `layouts.json`, `zones.json`, `effects.json`, plus
//! snapshots (G10) and the export/import bundle.
//!
//! Every write goes to a temp file in the same directory and is renamed over the target,
//! so a crash mid-write never leaves a half-written file. A user action that writes several
//! files goes through [`write_set`]: every file is written to its temp and synced first, then
//! the temps are renamed into place, and a reported error puts every file back as it was. A
//! crash between two renames of that second phase can still leave a mixed set: the set write is
//! failure-atomic, not crash-atomic, and there is no journal. A file that will not parse is
//! snapshotted aside, logged at ERROR, and replaced by the default.

use canvas_proto::config::{
    ConfigFile, EffectsFile, ExportBundle, FansFile, LayoutsFile, Settings, ZonesFile, CONFIG_FILE,
    EFFECTS_FILE, EFFECTS_SCHEMA, EXPORT_SCHEMA, LAYOUTS_FILE, LAYOUTS_SCHEMA, ZONES_FILE,
    ZONES_SCHEMA, CONFIG_SCHEMA,
};
use canvas_proto::fans::{repaired_fan_mode, validate_hot_limits, validate_profile, FanValidationError, HotLimitError};
use canvas_proto::scene::{
    zone_light_id, Arrangement, Light, LightsFile, ScenesFile, LIGHTS_FILE, LIGHTS_SCHEMA,
    SCENES_FILE, SCENES_SCHEMA,
};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use canvas_proto::device::DeviceInfo;

use crate::displays::{DisplaysFile, DISPLAYS_FILE, DISPLAYS_SCHEMA};
use crate::paths;
use crate::peripherals::{PeripheralsFile, PERIPHERALS_FILE, PERIPHERALS_SCHEMA};

/// The daemon's copy of the last fan config it pushed to the service. Only the daemon writes it,
/// and only `Store::load_from` decides whether it can be read (`Store::blocked`).
pub const FANS_LAST_FILE: &str = "fans.last.toml";

/// Records that `lights.json` was rebuilt from the devices after being quarantined as damaged
/// (#1113), naming the `.corrupt` copy beside it. While this file exists and any scene names a
/// light absent from `lights.json`, scene repair keeps unknown members and the app raises the
/// damaged-file note again.
pub const LIGHTS_REBUILT_FILE: &str = "lights-rebuilt.json";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct RebuiltLights {
    copy: String,
}

enum RebuiltMarker {
    Absent,
    Found(String),
    Unreadable,
}

fn read_rebuilt_marker(home: &Path) -> RebuiltMarker {
    let path = home.join(LIGHTS_REBUILT_FILE);
    let bytes = match paths::read_checked(&path) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return RebuiltMarker::Absent,
        Err(error) => {
            tracing::error!(
                path = %path.display(), error = %error,
                "{LIGHTS_REBUILT_FILE} exists but could not be read; scene repair keeps unknown lights until it can"
            );
            return RebuiltMarker::Unreadable;
        }
    };
    let body = without_bom(&bytes);
    if is_blank(body) {
        return RebuiltMarker::Absent;
    }
    match serde_json::from_slice::<RebuiltLights>(body) {
        Ok(marker) if !marker.copy.trim().is_empty() => RebuiltMarker::Found(marker.copy),
        Ok(_) => {
            tracing::error!(
                path = %path.display(),
                "{LIGHTS_REBUILT_FILE} has no copy name; scene repair keeps unknown lights"
            );
            RebuiltMarker::Unreadable
        }
        Err(error) => {
            tracing::error!(
                path = %path.display(), error = %error,
                "{LIGHTS_REBUILT_FILE} did not parse; scene repair keeps unknown lights"
            );
            RebuiltMarker::Unreadable
        }
    }
}

fn clear_rebuilt_marker(home: &Path) {
    let path = home.join(LIGHTS_REBUILT_FILE);
    match std::fs::remove_file(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            tracing::warn!(
                path = %path.display(), error = %e,
                "could not remove {LIGHTS_REBUILT_FILE}"
            );
        }
    }
}

/// A test-only gate in the atomic writer (#241).
///
/// Production never creates it: [`write_atomic`] looks the gate up with `OnceLock::get`, which
/// finds nothing unless a test called [`write_gate`], and a gate that is not held passes at once.
/// A test holds it to model a slow or stalled disk and watches [`WriteGate::wait_until_entered`]
/// to know a write is parked there. It is a type on its own, not `#[cfg(test)]`, so a test in
/// `tests/` can reach it the same way it reaches the daemon's other seams.
#[derive(Debug, Clone, Default)]
pub struct WriteGate {
    inner: Arc<WriteGateInner>,
}

#[derive(Debug, Default)]
struct WriteGateInner {
    state: std::sync::Mutex<WriteGateState>,
    changed: std::sync::Condvar,
    entered: std::sync::atomic::AtomicUsize,
}

#[derive(Debug, Default)]
struct WriteGateState {
    held: bool,
    released: bool,
    /// One parked write may go on; the gate stays held for the next ([`WriteGate::step`]).
    step: bool,
    /// The next write that passes the gate fails with an injected I/O error instead of writing.
    fail_next: bool,
    /// Writes that passed the gate since this counter was reset ([`WriteGate::fail_write_at`]).
    writes: usize,
    /// The write with this 1-based number fails ([`WriteGate::fail_write_at`]).
    fail_write_at: Option<usize>,
    /// Target paths whose next write fails ([`WriteGate::fail_write_of`]).
    fail_writes: Vec<PathBuf>,
    /// Renames that passed the gate since this counter was reset
    /// ([`WriteGate::fail_rename_at`]).
    renames: usize,
    /// The rename with this 1-based number fails ([`WriteGate::fail_rename_at`]).
    fail_rename_at: Option<usize>,
    /// Target paths whose next rename fails ([`WriteGate::fail_rename_of`]).
    fail_renames: Vec<PathBuf>,
}

static WRITE_GATE: std::sync::OnceLock<WriteGate> = std::sync::OnceLock::new();

/// Gates that cover one folder, so tests that run side by side in one process each stall only
/// their own home. Created by [`write_gate_in`].
static FOLDER_GATES: std::sync::OnceLock<std::sync::Mutex<Vec<(PathBuf, WriteGate)>>> =
    std::sync::OnceLock::new();

/// The writer gate for writes under `dir`. Calling this creates it, so only a test does; the same
/// folder gives the same gate. A write outside `dir` never meets it.
pub fn write_gate_in(dir: &Path) -> WriteGate {
    let mut gates = FOLDER_GATES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some((_, gate)) = gates.iter().find(|(folder, _)| folder == dir) {
        return gate.clone();
    }
    let gate = WriteGate::default();
    gates.push((dir.to_path_buf(), gate.clone()));
    gate
}

/// Passes `path` through every gate that covers it.
fn pass_gates(path: &Path) -> std::io::Result<()> {
    if let Some(gate) = WRITE_GATE.get() {
        gate.pass(path)?;
    }
    let Some(gates) = FOLDER_GATES.get() else {
        return Ok(());
    };
    let covering: Vec<WriteGate> = gates
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|(folder, _)| path.starts_with(folder))
        .map(|(_, gate)| gate.clone())
        .collect();
    for gate in covering {
        gate.pass(path)?;
    }
    Ok(())
}

/// Passes a rename of `path` through every gate that covers it. A rename is phase two of a
/// set write ([`write_set`]), so a test can fail it the way a full or read-only disk would.
pub(crate) fn pass_rename_gates(path: &Path) -> std::io::Result<()> {
    if let Some(gate) = WRITE_GATE.get() {
        gate.pass_rename(path)?;
    }
    let Some(gates) = FOLDER_GATES.get() else {
        return Ok(());
    };
    let covering: Vec<WriteGate> = gates
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|(folder, _)| path.starts_with(folder))
        .map(|(_, gate)| gate.clone())
        .collect();
    for gate in covering {
        gate.pass_rename(path)?;
    }
    Ok(())
}

/// The process-wide writer gate. Calling this creates it, so only a test does; until then
/// [`write_atomic`] finds no gate and skips it.
pub fn write_gate() -> &'static WriteGate {
    WRITE_GATE.get_or_init(WriteGate::default)
}

impl WriteGate {
    /// Parks the next write here until [`WriteGate::release`] is called.
    pub fn hold(&self) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        state.held = true;
        state.released = false;
        self.inner.entered.store(0, std::sync::atomic::Ordering::SeqCst);
    }

    /// Makes the next write fail with an injected I/O error, as a full or read-only disk does. If
    /// the gate is also held, the write fails once it is released; the file on disk is untouched.
    pub fn fail_next(&self) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        state.fail_next = true;
    }

    /// Makes the next write to exactly `path` fail with an injected I/O error. A temp file of a
    /// set write has another path, and the snapshot writes into its own folder, so this names one
    /// file of a user action without counting the writes before it.
    pub fn fail_write_of(&self, path: impl Into<PathBuf>) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        state.fail_writes.push(path.into());
    }

    /// Makes the write with this 1-based number, counted from this call, fail with an injected
    /// I/O error. Counting is how a test reaches a write the code makes only after another one
    /// failed, such as a rollback.
    pub fn fail_write_at(&self, number: usize) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        state.writes = 0;
        state.fail_write_at = Some(number.max(1));
    }

    /// Makes the next rename of exactly `path` fail with an injected I/O error. A set write
    /// renames its temp files into place in phase two ([`write_set`]); this fails that step for
    /// one target, as a lock or a full disk can.
    pub fn fail_rename_of(&self, path: impl Into<PathBuf>) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        state.fail_renames.push(path.into());
    }

    /// Makes the rename with this 1-based number, counted from this call, fail with an injected
    /// I/O error.
    pub fn fail_rename_at(&self, number: usize) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        state.renames = 0;
        state.fail_rename_at = Some(number.max(1));
    }

    /// Lets a parked write finish.
    pub fn release(&self) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        state.released = true;
        self.inner.changed.notify_all();
    }

    /// Lets one parked write finish and parks the one after it, so a test can settle writes one
    /// at a time.
    pub fn step(&self) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        state.step = true;
        self.inner.changed.notify_all();
    }

    /// How many writes are parked in the gate right now.
    pub fn parked(&self) -> usize {
        self.inner.entered.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Waits until a write is parked in the gate. `true` means one got here.
    pub fn wait_until_entered(&self, timeout: std::time::Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        while std::time::Instant::now() < deadline {
            if self.inner.entered.load(std::sync::atomic::Ordering::SeqCst) > 0 {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        self.inner.entered.load(std::sync::atomic::Ordering::SeqCst) > 0
    }

    /// Called by [`write_atomic`] before it touches the disk. An error stops the write.
    fn pass(&self, path: &Path) -> std::io::Result<()> {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.held && !state.released {
            self.inner.entered.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            while state.held && !state.released && !state.step {
                state = self.inner.changed.wait(state).unwrap_or_else(|e| e.into_inner());
            }
            self.inner.entered.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            if !std::mem::take(&mut state.step) {
                state.held = false;
                state.released = false;
            }
        }
        state.writes += 1;
        if state.fail_write_at == Some(state.writes) {
            state.fail_write_at = None;
            return Err(std::io::Error::other("injected write failure"));
        }
        if let Some(index) = state.fail_writes.iter().position(|failed| failed == path) {
            state.fail_writes.remove(index);
            return Err(std::io::Error::other("injected write failure"));
        }
        if std::mem::take(&mut state.fail_next) {
            return Err(std::io::Error::other("injected write failure"));
        }
        Ok(())
    }

    /// Called by [`write_set`] before it renames one temp file into place.
    fn pass_rename(&self, path: &Path) -> std::io::Result<()> {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        state.renames += 1;
        if state.fail_rename_at == Some(state.renames) {
            state.fail_rename_at = None;
            return Err(std::io::Error::other("injected rename failure"));
        }
        if let Some(index) = state.fail_renames.iter().position(|failed| failed == path) {
            state.fail_renames.remove(index);
            return Err(std::io::Error::other("injected rename failure"));
        }
        Ok(())
    }
}

/// Writes `bytes` to `path` atomically (temp file in the same dir, then rename).
///
/// Takes [`SET_WRITER`], so a single-file save cannot land between two renames of a set and be
/// overwritten by that set's rollback. The lock is held for the disk work only, never for a store
/// guard: a caller that holds `app.store` and waits here still waits with the store lock held, so
/// routes keep the #241 order (change under the lock, drop it, write on the blocking pool).
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    refuse_too_large(path, bytes)?;
    let _writer = SET_WRITER.lock().unwrap_or_else(|e| e.into_inner());
    write_atomic_locked(path, bytes)
}

/// A file over the read cap could not be read back at the next start (#912), so it is never
/// written: the save is refused and the file that is there stays.
fn refuse_too_large(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if bytes.len() as u64 <= paths::MAX_CONFIG_BYTES {
        return Ok(());
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::FileTooLarge,
        format!(
            "{} would be {} bytes, over the {} bytes the daemon reads",
            file_name(path),
            bytes.len(),
            paths::MAX_CONFIG_BYTES
        ),
    ))
}

/// [`write_atomic`] for the one caller that already holds [`SET_WRITER`]: a set write's rollback.
fn write_atomic_locked(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    // The gates exist only once a test has asked for one (`write_gate()`, `write_gate_in()`): a
    // daemon never creates them, so this is two atomic loads that find nothing.
    pass_gates(path)?;
    let dir = path.parent().ok_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("{} has no parent", path.display()))
    })?;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(
        ".{}.tmp",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("canvas-rgb")
    ));
    // Write then flush: rename must not expose a partially written file.
    fill_temp(&tmp, |f| {
        use std::io::Write as _;
        f.write_all(bytes)?;
        f.flush()?;
        // flush is not fsync: without sync_all a power loss after the rename can leave the
        // target empty. The service's store.rs does the same.
        f.sync_all()
    })?;
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// Creates the temp file `tmp` and fills it. A fill that fails (a full disk, say) takes the
/// part-written file with it.
fn fill_temp(tmp: &Path, fill: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>) -> std::io::Result<()> {
    let mut file = std::fs::File::create(tmp)?;
    let filled = fill(&mut file);
    drop(file);
    if filled.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    filled
}

/// Writes a JSON document atomically, pretty-printed so the editor can diff it.
pub fn write_json<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    let bytes = serde_json::to_vec_pretty(value)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    write_atomic(path, &bytes)
}

/// Writes a TOML document atomically.
pub fn write_toml<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    let text = toml::to_string_pretty(value)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    write_atomic(path, text.as_bytes())
}

/// The error names the file it is about, so a caller that reports it names the file that failed.
fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn named_file_error(path: &Path, what: &str, error: std::io::Error) -> std::io::Error {
    std::io::Error::new(error.kind(), format!("{what} {}: {error}", file_name(path)))
}

/// Serialises a JSON document for a set write.
pub(crate) fn json_bytes<T: Serialize>(name: &str, value: &T) -> std::io::Result<Vec<u8>> {
    serde_json::to_vec_pretty(value).map_err(|e| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("could not serialize {name}: {e}"),
        )
    })
}

/// Serialises a TOML document for a set write.
fn toml_bytes<T: Serialize>(name: &str, value: &T) -> std::io::Result<Vec<u8>> {
    toml::to_string_pretty(value).map(|text| text.into_bytes()).map_err(|e| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("could not serialize {name}: {e}"),
        )
    })
}

/// One set writer at a time. Two sets never share a temp name, and the file on disk is always
/// one whole set, never the tail of one mixed with the head of another.
static SET_WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The temp a file of a set is written to: in the same folder, so the rename that follows is on
/// the same volume. The name is fixed, which the one-set-at-a-time lock makes safe, and a temp a
/// crash left behind is truncated by the next set write instead of accumulating.
fn set_temp_path(path: &Path) -> std::io::Result<PathBuf> {
    let dir = path.parent().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{} has no parent", path.display()),
        )
    })?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("canvas-rgb");
    Ok(dir.join(format!(".{name}.set.tmp")))
}

fn write_set_temp(path: &Path, temp: &Path, bytes: &[u8]) -> std::io::Result<()> {
    // The gate is the storage writer's own (#241): a test parks or fails the write here, and a
    // daemon finds no gate.
    pass_gates(path)?;
    let dir = path.parent().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{} has no parent", path.display()),
        )
    })?;
    std::fs::create_dir_all(dir)?;
    use std::io::Write as _;
    let mut file = std::fs::File::create(temp)?;
    file.write_all(bytes)?;
    file.flush()?;
    // Rename must not expose a partially written file, so the bytes are on disk before phase two.
    file.sync_all()?;
    Ok(())
}

fn cleanup_temps(temps: &[PathBuf]) {
    for temp in temps {
        let _ = std::fs::remove_file(temp);
    }
}

/// Puts one file of a set back to its bytes from before the set was written. A file that did not
/// exist before is removed, so a set that fails leaves an absent file absent.
///
/// Uses [`write_atomic_locked`] because [`write_set`] already holds [`SET_WRITER`].
fn restore_file(path: &Path, before: &Option<Vec<u8>>) -> std::io::Result<()> {
    match before {
        Some(bytes) => write_atomic_locked(path, bytes),
        None => match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        },
    }
}

/// A file the rollback left alone, and why: another save changed it after this set renamed it,
/// or it could not be read to check.
struct LeftAlone {
    path: PathBuf,
    reason: String,
    /// The file could not be read to check, so it may still hold the set's new bytes.
    may_hold_new: bool,
}

/// A set write that failed and left files holding the new bytes. It rides inside the
/// [`std::io::Error`] of [`write_set`]; its text names everything for the log, and `files` lets a
/// route say which settings changed.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct HalfWritten {
    pub files: Vec<String>,
    message: String,
}

/// The error of phase two: the rename that failed, every file left alone because another save
/// changed it, and every file that could not be put back.
fn rename_error(
    failed: &Path,
    cause: &std::io::Error,
    left_alone: &[LeftAlone],
    not_put_back: &[(PathBuf, std::io::Error)],
) -> std::io::Error {
    let mut details: Vec<String> = Vec::new();
    for left in left_alone {
        details.push(format!("{} {}, left as is", file_name(&left.path), left.reason));
    }
    if !not_put_back.is_empty() {
        let reasons: Vec<String> = not_put_back
            .iter()
            .map(|(path, error)| format!("{}: {error}", file_name(path)))
            .collect();
        let names: Vec<String> = not_put_back.iter().map(|(path, _)| file_name(path)).collect();
        details.push(format!(
            "{} hold the new bytes and could not be put back ({})",
            names.join(", "),
            reasons.join("; ")
        ));
    }
    let tail = if details.is_empty() {
        "every file of the set is as it was".to_string()
    } else {
        format!("{}; every other file of the set is as it was", details.join("; "))
    };
    let message = format!("could not move {} into place: {cause}; {tail}", file_name(failed));
    let files: Vec<String> = not_put_back
        .iter()
        .map(|(path, _)| path)
        .chain(left_alone.iter().filter(|left| left.may_hold_new).map(|left| &left.path))
        .map(|path| file_name(path))
        .collect();
    if files.is_empty() {
        std::io::Error::new(cause.kind(), message)
    } else {
        std::io::Error::new(cause.kind(), HalfWritten { files, message })
    }
}

/// Writes a set of files so that a reported error leaves every file as it was.
///
/// This is how a user action that saves several files stays one thing on disk: `save_all`, the
/// first-run scenes migration, a chain commit and the config import. It has two phases.
///
/// 1. Every file is written to its `.<name>.set.tmp` in its own folder and synced to disk. Any
///    failure deletes the temps written so far and returns the error; no target is touched.
/// 2. The temps are renamed over their targets in the order given. A rename that fails puts back
///    every file already renamed, from the bytes read before phase one, and returns an error that
///    names the file that failed and any file that could not be put back. A file another save
///    changed after this set renamed it is left as it is and named, never overwritten with the old
///    bytes.
///
/// The old bytes are held in memory, not in `.old-<n>` siblings: these are small config files,
/// and renaming a temp over the target never leaves the target missing, while the two renames a
/// sibling needs leave it absent between them. A crash between two renames of phase two still
/// leaves a mixed set: this is failure-atomic, not crash-atomic, and there is no journal. A
/// leftover `.<name>.set.tmp` is ignored by every reader and truncated by the next set write.
pub fn write_set(files: &[(PathBuf, Vec<u8>)]) -> std::io::Result<()> {
    write_set_with(files, &mut |_| {})
}

/// [`write_set`] with an observer that runs after each temp is renamed into place, so a unit test
/// can stand in for another program writing a file between phase two's renames. Production passes
/// a no-op.
fn write_set_with(
    files: &[(PathBuf, Vec<u8>)],
    after_rename: &mut dyn FnMut(usize),
) -> std::io::Result<()> {
    for (path, bytes) in files {
        refuse_too_large(path, bytes)?;
    }
    let _writer = SET_WRITER.lock().unwrap_or_else(|e| e.into_inner());
    if files.is_empty() {
        return Ok(());
    }
    let mut old: Vec<Option<Vec<u8>>> = Vec::with_capacity(files.len());
    for (path, _) in files {
        match paths::read_checked(path) {
            Ok(bytes) => old.push(bytes),
            Err(e) => {
                return Err(named_file_error(path, "could not be read before the set was written;", e))
            }
        }
    }

    let mut temps: Vec<PathBuf> = Vec::with_capacity(files.len());
    for (path, bytes) in files {
        let temp = set_temp_path(path)?;
        match write_set_temp(path, &temp, bytes) {
            Ok(()) => temps.push(temp),
            Err(e) => {
                cleanup_temps(&temps);
                cleanup_temps(std::slice::from_ref(&temp));
                return Err(named_file_error(path, "could not be written;", e));
            }
        }
    }

    for (index, ((path, _), temp)) in files.iter().zip(temps.iter()).enumerate() {
        let renamed = pass_rename_gates(path).and_then(|()| std::fs::rename(temp, path));
        if let Err(e) = renamed {
            cleanup_temps(&temps[index..]);
            let mut left_alone: Vec<LeftAlone> = Vec::new();
            let mut not_put_back: Vec<(PathBuf, std::io::Error)> = Vec::new();
            for ((file, new_bytes), before) in
                files[..index].iter().zip(&old[..index]).rev()
            {
                // The compare-read is capped like every other read (#681): a file over the cap
                // cannot hold the bytes this set wrote, so it counts as another save's and is
                // left alone instead of being read whole.
                match paths::read_checked(file) {
                    // Another program wrote newer bytes after this set renamed the file. Putting
                    // the old bytes back would silently erase that save, so it is left alone.
                    Ok(Some(current)) if &current != new_bytes => left_alone.push(LeftAlone {
                        path: file.clone(),
                        reason: "changed by another save".to_string(),
                        may_hold_new: false,
                    }),
                    Ok(Some(_)) => {
                        if let Err(error) = restore_file(file, before) {
                            not_put_back.push((file.clone(), error));
                        }
                    }
                    // The file was removed, or is now over the cap. A restore could only guess,
                    // so it is left alone and named.
                    Ok(None) => left_alone.push(LeftAlone {
                        path: file.clone(),
                        reason: "was removed before it could be put back".to_string(),
                        may_hold_new: false,
                    }),
                    Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
                        left_alone.push(LeftAlone {
                            path: file.clone(),
                            reason: "changed by another save".to_string(),
                            may_hold_new: false,
                        })
                    }
                    Err(error) => left_alone.push(LeftAlone {
                        path: file.clone(),
                        reason: format!("could not be read to check ({error})"),
                        may_hold_new: true,
                    }),
                }
            }
            return Err(rename_error(path, &e, &left_alone, &not_put_back));
        }
        after_rename(index);
    }
    Ok(())
}

/// A UTF-8 byte-order mark some editors (Windows PowerShell 5.1's UTF8, say) put at the start of
/// a saved file. It is not part of the document and the parsers reject it (#909 A-207).
const UTF8_BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

/// The bytes without a leading UTF-8 byte-order mark: a hand-edited file saved with one is the
/// same document as one without.
pub(crate) fn without_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(&UTF8_BOM).unwrap_or(bytes)
}

/// Bytes that are empty or hold only ASCII whitespace (spaces, tabs, line breaks): a saved file
/// with nothing written in it counts as empty, not damaged (#909 review round 2).
pub(crate) fn is_blank(bytes: &[u8]) -> bool {
    bytes.iter().all(u8::is_ascii_whitespace)
}

/// Reads and parses a JSON or TOML file.
///
/// A missing or empty file yields `Ok(None)`. A file that exists but cannot be read yields `Err`:
/// it is never treated as missing, because the caller would then save a default over it (#626).
/// A file that parses but has the wrong schema version yields `Ok(None)` too: the caller starts
/// from defaults and the file is snapshotted first. A file that does not parse is copied aside as
/// `*.corrupt` (its original left in place until a save replaces it) and logged at ERROR; a copy
/// that cannot be made is an `Err`, so nothing is written over the file.
pub fn read_parsed<T: DeserializeOwned + SchemaVersioned>(
    path: &Path,
    schema_version: u32,
    expected: &str,
) -> Result<Option<T>, StorageError> {
    read_parsed_inner(path, schema_version, expected, false)
}

/// What every refusal and note about a file from a newer format says of it (#1103). `logged` in
/// the API looks for it, so a save answers with a next step that can work.
pub(crate) const NEWER: &str = "was saved by a newer canvas-rgb";

/// What helps with a newer file. A restart does not.
pub(crate) const NEWER_HELP: &str = "Update canvas-rgb, or go back to the copy from before the update.";

/// The whole sentence about `name`.
pub(crate) fn newer_words(name: &str) -> String {
    format!("{name} {NEWER}. It is left as it is, and changes to it are not saved. {NEWER_HELP}")
}

/// The schema this build writes for a saved file, or `None` for a file with no schema.
fn schema_of(name: &str) -> Option<u32> {
    use canvas_proto::{config, pattern, stack};
    Some(match name {
        CONFIG_FILE => CONFIG_SCHEMA,
        ZONES_FILE => ZONES_SCHEMA,
        EFFECTS_FILE => EFFECTS_SCHEMA,
        DISPLAYS_FILE => DISPLAYS_SCHEMA,
        PERIPHERALS_FILE => PERIPHERALS_SCHEMA,
        LIGHTS_FILE => LIGHTS_SCHEMA,
        SCENES_FILE => SCENES_SCHEMA,
        FANS_LAST_FILE => config::FANS_SCHEMA,
        stack::STACKS_FILE => stack::STACKS_SCHEMA,
        pattern::PATTERNS_FILE => pattern::PATTERNS_SCHEMA,
        _ => return None,
    })
}

/// Whether these bytes name a schema above `expected`. Read loosely, before the typed parse: a
/// newer file may hold shapes this build cannot parse, and that must not make it "damaged".
fn is_newer_schema(path: &Path, bytes: &[u8], expected: u32) -> bool {
    let bytes = without_bom(bytes);
    let found = if path.extension().is_some_and(|e| e == "toml") {
        std::str::from_utf8(bytes)
            .ok()
            .and_then(|text| toml::from_str::<toml::Value>(text).ok())
            .and_then(|value| value.get("schema_version").and_then(toml::Value::as_integer))
            .and_then(|found| u64::try_from(found).ok())
    } else {
        serde_json::from_slice::<serde_json::Value>(bytes)
            .ok()
            .and_then(|value| value.get("schema_version").and_then(serde_json::Value::as_u64))
    };
    found.is_some_and(|found| found > u64::from(expected))
}

/// Whether the file now at `name` in `home` is from a newer format.
/// A file that cannot be read says nothing here; the write that follows refuses it by itself.
pub(crate) fn is_newer_file(home: &Path, name: &str) -> bool {
    let path = home.join(name);
    let Some(schema) = schema_of(name) else { return false };
    matches!(paths::read_checked(&path), Ok(Some(bytes)) if is_newer_schema(&path, &bytes, schema))
}

/// Whether the load found `name` in `home` to be from a newer format: a note with no copy name,
/// because the file itself is what was kept.
pub(crate) fn newer_at_load(home: &Path, name: &str) -> bool {
    set_aside_in(home).iter().any(|entry| entry.file == name && entry.copy.is_empty())
}

/// [`read_parsed`] for a startup load path that falls back to defaults when a damaged file is
/// copied aside: records the bare file name and copy name so the app raises a dismissible note
/// (#909 A-200). Do not call this from mid-run export/import reads.
pub fn read_parsed_recorded<T: DeserializeOwned + SchemaVersioned>(
    path: &Path,
    schema_version: u32,
    expected: &str,
) -> Result<Option<T>, StorageError> {
    read_parsed_inner(path, schema_version, expected, true)
}

fn read_parsed_inner<T: DeserializeOwned + SchemaVersioned>(
    path: &Path,
    schema_version: u32,
    expected: &str,
    record: bool,
) -> Result<Option<T>, StorageError> {
    let Some(bytes) = paths::read_checked(path)? else {
        return Ok(None);
    };
    match parse_bytes(path, &bytes, schema_version, expected, record)? {
        ParsedBytes::Parsed(value) => Ok(Some(value)),
        ParsedBytes::Empty | ParsedBytes::Damaged => Ok(None),
    }
}

/// What parsing a saved file's bytes found.
enum ParsedBytes<T> {
    /// The file held a document of this schema.
    Parsed(T),
    /// The file exists and has no bytes (after any byte-order mark): nothing is damaged.
    Empty,
    /// The file did not parse or was from another schema, and its copy was kept beside it.
    Damaged,
}

/// The parse half of [`read_parsed`], for bytes already read: a file that parses and has the
/// right schema yields `Parsed`; an empty file yields `Empty`; one that does not is copied aside
/// (never renamed: a failed save must leave the original in place, #909 A-027) and yields
/// `Damaged`. A copy that cannot be made is an error: the caller treats the file as unreadable
/// and never writes over it.
fn parse_bytes<T: DeserializeOwned + SchemaVersioned>(
    path: &Path,
    bytes: &[u8],
    schema_version: u32,
    expected: &str,
    record: bool,
) -> Result<ParsedBytes<T>, StorageError> {
    let bytes = without_bom(bytes);
    if is_blank(bytes) {
        tracing::warn!(path = %path.display(), "{expected} is empty; starting from defaults");
        return Ok(ParsedBytes::Empty);
    }
    if is_newer_schema(path, bytes, schema_version) {
        let words = newer_words(&file_name(path));
        tracing::warn!(path = %path.display(), "{words}");
        if record {
            record_set_aside(path, "");
        }
        return Err(StorageError::Newer(words));
    }
    let parsed: Result<T, _> = if path.extension().is_some_and(|e| e == "toml") {
        match std::str::from_utf8(bytes) {
            Ok(text) => toml::from_str(text).map_err(|e| e.to_string()),
            Err(e) => Err(e.to_string()),
        }
    } else {
        serde_json::from_slice(bytes).map_err(|e| e.to_string())
    };
    match parsed {
        Ok(value) => {
            if version_of(&value) != schema_version {
                tracing::warn!(
                    path = %path.display(),
                    found = version_of(&value),
                    expected = schema_version,
                    "schema version mismatch; starting from defaults"
                );
                if let Some(copy) = quarantine(path)? {
                    if record {
                        record_set_aside(path, &copy);
                    }
                }
                Ok(ParsedBytes::Damaged)
            } else {
                Ok(ParsedBytes::Parsed(value))
            }
        }
        Err(e) => {
            tracing::error!(path = %path.display(), error = %e, "{expected} did not parse; starting from defaults");
            if let Some(copy) = quarantine(path)? {
                if record {
                    record_set_aside(path, &copy);
                }
            }
            Ok(ParsedBytes::Damaged)
        }
    }
}

/// What reading a file that must not be mistaken for an absent one found.
enum Loaded<T> {
    /// The file does not exist.
    Absent,
    /// The file exists and has no bytes: nothing is damaged.
    Empty,
    /// The file exists but could not be read (or a damaged one could not be copied aside): it stays
    /// where it is and nothing is written over it.
    Unreadable,
    /// The file did not parse or had the wrong schema, and a copy was kept beside it as `*.corrupt`.
    Quarantined,
    Parsed(T),
}

/// [`read_parsed`] for the scenes files: tells absent from unreadable, and logs the path of a
/// read error. Every daemon file read tells absent from unreadable the same way
/// ([`paths::read_checked`]); this one also keeps the file's bytes out of the store.
fn load_checked<T: DeserializeOwned + SchemaVersioned>(
    path: &Path,
    schema_version: u32,
    expected: &str,
) -> Loaded<T> {
    let bytes = match paths::read_checked(path) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Loaded::Absent,
        Err(e) => {
            tracing::error!(
                path = %path.display(), error = %e,
                "{expected} exists but could not be read; it is left alone and nothing is written over it"
            );
            return Loaded::Unreadable;
        }
    };
    match parse_bytes(path, &bytes, schema_version, expected, true) {
        Ok(ParsedBytes::Parsed(value)) => Loaded::Parsed(value),
        Ok(ParsedBytes::Empty) => Loaded::Empty,
        Ok(ParsedBytes::Damaged) => Loaded::Quarantined,
        Err(e) => {
            tracing::error!(path = %path.display(), error = %e, "{expected} is left alone and nothing is written over it");
            Loaded::Unreadable
        }
    }
}

/// Issue #952: one plain line when a config file that loaded names a port other than the fixed
/// one. The values are ignored (see `ConfigFile`) and the next save writes the fixed ones;
/// everything else in the file is kept.
fn warn_ignored_config_ports(path: &Path) {
    let Ok(Some(bytes)) = crate::paths::read_checked(path) else { return };
    let Ok(text) = std::str::from_utf8(&bytes) else { return };
    let Ok(value) = toml::from_str::<toml::Value>(text) else { return };
    let table = match value.as_table() {
        Some(table) => table,
        None => return,
    };
    let ports = [
        ("api_port", i64::from(canvas_proto::consts::API_PORT)),
        ("openrgb_port", i64::from(canvas_proto::consts::OPENRGB_PORT)),
    ];
    let mut ignored: Vec<String> = Vec::new();
    for (key, fixed) in ports {
        match table.get(key) {
            Some(toml::Value::Integer(port)) if *port != fixed => {
                ignored.push(format!("{key} = {port}"));
            }
            Some(toml::Value::String(text))
                if text.trim().parse::<i64>().ok().is_some_and(|p| p != fixed) =>
            {
                ignored.push(format!("{key} = {text}"));
            }
            Some(toml::Value::Integer(_) | toml::Value::String(_)) => {}
            Some(_) => ignored.push(key.to_string()),
            None => {}
        }
    }
    if !ignored.is_empty() {
        tracing::warn!(
            "config.toml names {}: ignored; the fixed ports {} (API) and {} (OpenRGB) are used",
            ignored.join(" and "),
            canvas_proto::consts::API_PORT,
            canvas_proto::consts::OPENRGB_PORT
        );
    }
}

/// [`read_parsed`] for a store file: a read error is logged with the path and the file is
/// recorded as blocked, so its save refuses, instead of the store starting from defaults and
/// writing them over it (#626).
fn read_or_block<T: DeserializeOwned + SchemaVersioned>(
    path: &Path,
    schema_version: u32,
    name: &'static str,
    blocked: &mut BTreeSet<&'static str>,
) -> Option<T> {
    match read_parsed_recorded(path, schema_version, name) {
        Ok(value) => value,
        Err(e) => {
            tracing::error!(
                path = %path.display(), error = %e,
                "{name} exists but could not be read; it is left alone and nothing is written over it"
            );
            blocked.insert(name);
            None
        }
    }
}

/// Reads `layouts.json` for the 0.14.0 migration, and only for it.
///
/// The file is never written and never moved aside: one log line (with the file's name, never the
/// absolute path) says why it was not a source, and the scenes start from the first-run migration.
/// `None` when it is absent, unreadable or from another schema.
fn read_layouts_read_only(path: &Path) -> Option<LayoutsFile> {
    let bytes = match paths::read_checked(path) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return None,
        Err(e) => {
            tracing::error!(
                file = LAYOUTS_FILE, error = %e,
                "layouts.json could not be read; it is not migrated and is left as it is"
            );
            return None;
        }
    };
    let bytes = without_bom(&bytes);
    if is_blank(bytes) {
        tracing::warn!(file = LAYOUTS_FILE, "layouts.json is empty; it is not migrated and is left as it is");
        return None;
    }
    match serde_json::from_slice::<LayoutsFile>(bytes) {
        Ok(value) if value.schema_version == LAYOUTS_SCHEMA => Some(value),
        Ok(value) => {
            tracing::warn!(
                file = LAYOUTS_FILE,
                found = value.schema_version,
                expected = LAYOUTS_SCHEMA,
                "layouts.json is from another schema; it is not migrated and is left as it is"
            );
            None
        }
        Err(e) => {
            tracing::error!(
                file = LAYOUTS_FILE, error = %e,
                "layouts.json could not be read; it is not migrated and is left as it is"
            );
            None
        }
    }
}

/// A document that carries a schema version.
pub trait SchemaVersioned {
    fn schema_version(&self) -> u32;
}

macro_rules! impl_schema_version {
    ($($t:ty),* $(,)?) => {
        $(impl SchemaVersioned for $t {
            fn schema_version(&self) -> u32 {
                self.schema_version
            }
        })*
    };
}

impl_schema_version!(ConfigFile, LayoutsFile, ZonesFile, EffectsFile, FansFile, LightsFile, ScenesFile);

impl SchemaVersioned for canvas_proto::stack::StackFile {
    fn schema_version(&self) -> u32 {
        self.schema_version
    }
}

impl SchemaVersioned for canvas_proto::pattern::PatternsFile {
    fn schema_version(&self) -> u32 {
        self.schema_version
    }
}

impl SchemaVersioned for DisplaysFile {
    fn schema_version(&self) -> u32 {
        self.schema_version
    }
}

impl SchemaVersioned for PeripheralsFile {
    fn schema_version(&self) -> u32 {
        self.schema_version
    }
}

/// Reads the `schema_version` field of a parsed document, if it has one.
fn version_of<T: SchemaVersioned>(value: &T) -> u32 {
    value.schema_version()
}

/// One file set aside in this run because it could not be read as expected (#909 A-200).
/// Only bare file names are kept, never a full path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetAsideFile {
    /// The original file name, e.g. `"config.toml"`.
    pub file: String,
    /// The copy kept beside it, e.g. `"config.toml.20261224-235000.corrupt"`.
    pub copy: String,
    /// For a file from a newer version, which has no copy: when it was written (#1103).
    pub stamp: String,
}

static SET_ASIDE: std::sync::OnceLock<
    std::sync::Mutex<BTreeMap<PathBuf, BTreeMap<String, SetAsideFile>>>,
> = std::sync::OnceLock::new();

/// Records that a saved file could not be read at load and was copied aside before defaults took
/// its place (#909 A-200). Call only from those load paths — never from `check_before_replace`,
/// `keep_aside_after_a_dropped_load`, exports, or imports.
pub fn record_set_aside(path: &Path, copy: &str) {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let file = file_name(path);
    let written = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let stamp = written
        .filter(|_| copy.is_empty())
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or_else(String::new, |since| since.as_nanos().to_string());
    let mut map = SET_ASIDE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    map.entry(dir.to_path_buf()).or_default().insert(
        file.clone(),
        SetAsideFile {
            file,
            copy: copy.to_string(),
            stamp,
        },
    );
}

/// Every file directly in `home` recorded as set aside at load in this run, ordered by file name.
/// One entry per file. Uses `home` directly with no filesystem syscall.
pub fn set_aside_in(home: &Path) -> Vec<SetAsideFile> {
    let Some(lock) = SET_ASIDE.get() else {
        return Vec::new();
    };
    let map = lock.lock().unwrap_or_else(|e| e.into_inner());
    map.get(home)
        .map(|entries| entries.values().cloned().collect())
        .unwrap_or_default()
}

/// The keys `key_of` gives two or more entries in `entries`, once each, in file order (#912
/// A-300): an entry copied by hand inside a saved file.
fn duplicate_keys<T>(entries: &[T], mut key_of: impl FnMut(&T) -> String) -> Vec<String> {
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut reported: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut duplicated = Vec::new();
    for entry in entries {
        let key = key_of(entry);
        if !seen.insert(key.clone()) && reported.insert(key.clone()) {
            duplicated.push(key);
        }
    }
    duplicated
}

/// Keeps the first entry for each key in `entries` and drops the rest (#912 A-300). Returns the
/// dropped keys, once each, in file order.
fn dedupe_first_by<T>(entries: &mut Vec<T>, mut key_of: impl FnMut(&T) -> String) -> Vec<String> {
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut reported: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut dropped = Vec::new();
    entries.retain(|entry| {
        let key = key_of(entry);
        if seen.insert(key.clone()) {
            return true;
        }
        if reported.insert(key.clone()) {
            dropped.push(key);
        }
        false
    });
    dropped
}

/// Copies `path` aside as [`quarantine`] does, for a load that is about to drop entries the
/// file holds (#912 A-300): the dropped entries stay recoverable from the copy. Nothing is
/// recorded for the copy: the file was read fine, so the set-aside note ("could not be read
/// and was reset") would be false for a copied entry. The caller's log line names the drop.
/// True when nothing on disk can be lost (a copy was kept, or there is no file); false when the
/// copy could not be made, so the caller keeps the entries as they are.
fn copied_aside(path: &Path) -> bool {
    match quarantine(path) {
        Ok(Some(_copy)) => true,
        Ok(None) => true,
        Err(error) => {
            tracing::error!(
                path = %path.display(), error = %error,
                "the file could not be copied aside; its copied entries load as they are"
            );
            false
        }
    }
}

/// Copies a file that would not parse aside as `<name>.<stamp>.corrupt`, so it is not lost when
/// the next save replaces the original. The original is never renamed or deleted here: a failed
/// save after a partly damaged load must leave it in place (#909 A-027). An identical copy
/// already beside it is reused, so restarts with the file still unfixed never make more copies; a
/// different set of bytes takes a new name (`.corrupt`, then `-1`, `-2`, ... before `.corrupt`).
///
/// Returns the bare copy file name when a copy was reused or written, or `Ok(None)` when `path`
/// does not exist. Does NOT raise a user note on its own: callers that actually fall back to
/// defaults at load pass the returned copy name to [`record_set_aside`].
pub fn quarantine(path: &Path) -> std::io::Result<Option<String>> {
    let Some(bytes) = paths::read_checked(path)? else {
        return Ok(None);
    };
    let name = file_name(path);
    let stamp = timestamp();
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let entry_name = entry.file_name().to_string_lossy().into_owned();
            if entry_name.starts_with(&format!("{name}.")) && entry_name.ends_with(".corrupt")
                && std::fs::read(entry.path()).is_ok_and(|kept| kept == bytes)
            {
                return Ok(Some(entry_name));
            }
        }
    }
    for attempt in 0..100u32 {
        let copy_name = if attempt == 0 {
            format!("{name}.{stamp}.corrupt")
        } else {
            format!("{name}.{stamp}-{attempt}.corrupt")
        };
        let target = path.with_file_name(&copy_name);
        if target.exists() {
            if std::fs::read(&target).is_ok_and(|kept| kept == bytes) {
                return Ok(Some(copy_name));
            }
            continue;
        }
        write_atomic(&target, &bytes)?;
        tracing::warn!(
            path = %path.display(), copy = %target.display(),
            "the damaged file was copied aside before it is replaced"
        );
        return Ok(Some(copy_name));
    }
    Err(std::io::Error::other(format!("no free .corrupt name beside {name}")))
}

/// Whether an identical `.corrupt` copy of a file that does not parse is already beside it.
pub(crate) fn has_copy_aside(path: &Path, bytes: &[u8]) -> bool {
    let name = file_name(path);
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let entry_name = entry.file_name().to_string_lossy().into_owned();
        entry_name.starts_with(&format!("{name}.")) && entry_name.ends_with(".corrupt")
            && std::fs::read(entry.path()).is_ok_and(|kept| kept == bytes)
    })
}

/// Checks a file that a save is about to replace, through the one load-and-save rule (#909):
/// - missing or empty: nothing to keep;
/// - unreadable (a read error, or over the read cap): `Err`, so the file is never written over;
/// - damaged (does not parse by `parses`): copied aside as `*.corrupt` before it is replaced.
///
/// The files with a store that records its load state use that state instead; this is for the
/// small records read at the moment of the save (chain records, an agent run's record).
pub fn check_before_replace(
    path: &Path,
    expected: &str,
    parses: impl FnOnce(&[u8]) -> bool,
) -> std::io::Result<()> {
    let bytes = match paths::read_checked(path) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return Ok(()),
        Err(e) => {
            tracing::error!(
                path = %path.display(), error = %e,
                "{expected} exists but could not be read; it is left alone and nothing is written over it"
            );
            return Err(std::io::Error::other(format!(
                "{expected} exists but could not be read at start, so it is not written over"
            )));
        }
    };
    let body = without_bom(&bytes);
    if is_blank(body) || parses(body) {
        return Ok(());
    }
    tracing::error!(path = %path.display(), "{expected} did not parse; its copy is kept aside before it is replaced");
    quarantine(path).map(|_| ())
}

pub fn timestamp() -> String {
    canvas_diag::paths::timestamp()
}

/// The record a snapshot keeps of files it could not capture. A restore reads it and leaves each
/// named file as it is, so a skipped file is never deleted or replaced with an empty one.
pub const SNAPSHOT_SKIPS_FILE: &str = "snapshot-skips.json";

/// Every file a snapshot of the user directory copies.
pub(crate) const SNAPSHOT_KEEP: [&str; 11] = [
    "config.toml",
    "layouts.json",
    "zones.json",
    "effects.json",
    // The scenes files (§ review 323 B1): an import writes both, so a bundle that lacks a
    // split light or carries damaged scenes must leave the old ones recoverable.
    LIGHTS_FILE,
    SCENES_FILE,
    canvas_proto::stack::STACKS_FILE,
    // The patterns travel with the bundle too (0.16.0): an import replaces them, so the ones
    // this machine had must stay recoverable.
    canvas_proto::pattern::PATTERNS_FILE,
    DISPLAYS_FILE,
    PERIPHERALS_FILE,
    FANS_LAST_FILE,
];

/// The files a config import writes. Its snapshot must capture every one of these; the other
/// files on [`SNAPSHOT_KEEP`] are best effort.
pub const IMPORT_FILES: [&str; 9] = [
    LIGHTS_FILE,
    SCENES_FILE,
    CONFIG_FILE,
    ZONES_FILE,
    EFFECTS_FILE,
    DISPLAYS_FILE,
    canvas_proto::stack::STACKS_FILE,
    canvas_proto::pattern::PATTERNS_FILE,
    FANS_LAST_FILE,
];

/// Copies the user directory into a snapshot folder under `backups\`, requiring only the files
/// in `required`: a file that cannot be read is skipped, logged once and recorded in
/// [`SNAPSHOT_SKIPS_FILE`], so one locked or oversized old file never stops an action that does
/// not write it (#909 A-198). A required file that cannot be read or copied refuses the
/// snapshot, with the file named, so an action that needs it refuses before changing anything.
/// The copies go through [`write_atomic`], so the writer gate sees them too.
pub fn snapshot_required(
    home: &Path,
    label: &str,
    required: &[&str],
) -> std::io::Result<PathBuf> {
    snapshot_at(home, label, &timestamp(), required)
}

/// The best-effort snapshot the daemon takes at start: copies every readable file on
/// [`SNAPSHOT_KEEP`], skips and records any that cannot be read, and refuses nothing but a
/// folder it could not create (#909 A-198). When no file was skipped and the newest existing
/// startup backup holds the exact same files and bytes, the new folder is removed and that
/// existing folder's path is returned (#1086).
pub fn snapshot(home: &Path, label: &str) -> std::io::Result<PathBuf> {
    snapshot_at(home, label, &timestamp(), &[])
}

/// The snapshot before a config import: required for exactly the files the import writes, best
/// effort for the rest of [`SNAPSHOT_KEEP`].
///
/// A file the import will write that cannot be read or copied refuses the snapshot, with the file
/// named. A file the import does not write that cannot be read is skipped, logged once, and
/// recorded in [`SNAPSHOT_SKIPS_FILE`], so the import is not refused by a file it was never going
/// to touch (#635's left-alone state, or a file another program holds).
pub fn snapshot_for_import(home: &Path, required: &[&str]) -> std::io::Result<PathBuf> {
    snapshot_at(home, "pre-import", &timestamp(), required)
}

/// [`snapshot`] with the moment and the required files passed in, so a test drives both.
fn snapshot_at(
    home: &Path,
    label: &str,
    stamp: &str,
    required: &[&str],
) -> std::io::Result<PathBuf> {
    let dir = create_snapshot_dir(home, label, stamp)?;
    let mut skipped: BTreeMap<String, String> = BTreeMap::new();
    let copied = (|| -> std::io::Result<()> {
        for name in SNAPSHOT_KEEP {
            let src = home.join(name);
            let needed = required.contains(&name);
            let failure = match paths::read_checked(&src) {
                Ok(Some(bytes)) => write_atomic(&dir.join(name), &bytes).err(),
                Ok(None) => None,
                Err(e) => Some(e),
            };
            if let Some(e) = failure {
                if needed {
                    return Err(named_file_error(
                        &src,
                        "could not be copied into the snapshot;",
                        e,
                    ));
                }
                tracing::warn!(
                    file = name,
                    error = %e,
                    "a file the snapshot does not need is not in it; it is left as it is"
                );
                skipped.insert(name.to_string(), e.to_string());
            }
        }
        Ok(())
    })();
    if let Err(e) = copied {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(e);
    }
    if !skipped.is_empty() {
        let written = serde_json::to_vec_pretty(&skipped)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
            .and_then(|bytes| write_atomic(&dir.join(SNAPSHOT_SKIPS_FILE), &bytes));
        if let Err(e) = written {
            let _ = std::fs::remove_dir_all(&dir);
            return Err(named_file_error(
                &dir.join(SNAPSHOT_SKIPS_FILE),
                "could not be written;",
                e,
            ));
        }
    }
    let backups = paths::backups_dir_in(home);
    if label == "startup" && skipped.is_empty() {
        let previous = sorted_snapshot_dirs(&backups).into_iter().find(|path| {
            path != &dir
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(is_startup_snapshot)
        });
        if let Some(previous) = previous {
            if snapshots_match(&dir, &previous) {
                match std::fs::remove_dir_all(&dir) {
                    Ok(()) => {
                        prune_snapshots_in(&backups);
                        return Ok(previous);
                    }
                    Err(e) => {
                        tracing::warn!(
                            path = %dir.display(),
                            error = %e,
                            "could not remove the duplicate startup backup; keeping both"
                        );
                    }
                }
            }
        }
    }
    prune_snapshots_in(&backups);
    Ok(dir)
}

/// Parses a startup backup folder name into `((date, time), attempt)`.
/// Accepts `<stamp>-startup` (attempt 0) and `<stamp>-startup-<n>` (attempt `n`),
/// where `<stamp>` is `YYYYMMDD-HHMMSS` or `YYYYMMDDTHHMMSS` and `<n>` is ASCII digits.
fn parse_startup_snapshot(folder_name: &str) -> Option<((&str, &str), u64)> {
    let (stamp, rest) = folder_name.split_at_checked(15)?;
    let b = stamp.as_bytes();
    let valid_stamp = b[..8].iter().all(u8::is_ascii_digit)
        && matches!(b[8], b'-' | b'T')
        && b[9..15].iter().all(u8::is_ascii_digit);
    if !valid_stamp {
        return None;
    }
    let suffix = rest.strip_prefix("-startup")?;
    if suffix.is_empty() {
        return Some(((&stamp[..8], &stamp[9..15]), 0));
    }
    let digits = suffix.strip_prefix('-')?;
    if digits.is_empty() || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let attempt = digits.parse::<u64>().ok()?;
    Some(((&stamp[..8], &stamp[9..15]), attempt))
}

/// True when `folder_name` is a startup backup (`<stamp>-startup` or `<stamp>-startup-<n>`).
/// Every other label returns `false`.
fn is_startup_snapshot(folder_name: &str) -> bool {
    parse_startup_snapshot(folder_name).is_some()
}

/// Lists a snapshot folder's regular files by name. Returns `None` if the folder cannot be read,
/// contains anything other than a regular file (a subfolder or a link), or carries
/// [`SNAPSHOT_SKIPS_FILE`] (a skipped file means its contents are unknown).
fn snapshot_file_names(dir: &Path) -> Option<std::collections::BTreeSet<std::ffi::OsString>> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut names = std::collections::BTreeSet::new();
    for entry in entries {
        let entry = entry.ok()?;
        let file_type = entry.file_type().ok()?;
        if !file_type.is_file() {
            return None;
        }
        let name = entry.file_name();
        if name == SNAPSHOT_SKIPS_FILE {
            return None;
        }
        if !names.insert(name) {
            return None;
        }
    }
    Some(names)
}

/// True only when both snapshot folders hold the exact same set of regular files with identical
/// bytes, and neither carries [`SNAPSHOT_SKIPS_FILE`]. Any doubt (a read error, a missing or extra
/// file, a subfolder or link, a file over the read cap) returns `false`.
fn snapshots_match(first: &Path, second: &Path) -> bool {
    let (Some(first_names), Some(second_names)) =
        (snapshot_file_names(first), snapshot_file_names(second))
    else {
        return false;
    };
    if first_names != second_names {
        return false;
    }
    for name in first_names {
        let first_path = first.join(&name);
        let second_path = second.join(&name);
        let (Ok(Some(first_bytes)), Ok(Some(second_bytes))) =
            (paths::read_checked(&first_path), paths::read_checked(&second_path))
        else {
            return false;
        };
        if first_bytes != second_bytes {
            return false;
        }
    }
    true
}

/// Snapshot folders under `backups`, newest first. Ties on modification time break by parsed
/// `(date, time, attempt)` for startup backups and then by folder name, so two snapshots written
/// in the same clock tick still have a stable order.
fn sorted_snapshot_dirs(backups: &Path) -> Vec<PathBuf> {
    struct SnapshotDir {
        path: PathBuf,
        modified: std::time::SystemTime,
        startup_key: Option<((String, String), u64)>,
        name: std::ffi::OsString,
    }
    let Ok(entries) = std::fs::read_dir(backups) else {
        return Vec::new();
    };
    let mut dirs: Vec<SnapshotDir> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let path = e.path();
            let modified = e.metadata().ok()?.modified().ok()?;
            let name = e.file_name();
            let startup_key = name
                .to_str()
                .and_then(parse_startup_snapshot)
                .map(|((date, time), attempt)| ((date.to_string(), time.to_string()), attempt));
            Some(SnapshotDir {
                path,
                modified,
                startup_key,
                name,
            })
        })
        .collect();
    dirs.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| b.startup_key.cmp(&a.startup_key))
            .then_with(|| b.name.cmp(&a.name))
    });
    dirs.into_iter().map(|entry| entry.path).collect()
}

/// Creates a snapshot folder that is new to this call. `<stamp>-<label>` is used when it is free;
/// otherwise `-1`, `-2`, ... A folder this call did not create is never reused or removed, so two
/// imports in the same second keep their own snapshots.
fn create_snapshot_dir(home: &Path, label: &str, stamp: &str) -> std::io::Result<PathBuf> {
    let backups = paths::backups_dir_in(home);
    std::fs::create_dir_all(&backups)?;
    for attempt in 0..10_000u32 {
        let name = if attempt == 0 {
            format!("{stamp}-{label}")
        } else {
            format!("{stamp}-{label}-{attempt}")
        };
        let dir = backups.join(name);
        match std::fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other(format!(
        "no free snapshot folder name for {stamp}-{label}"
    )))
}

/// Keeps the newest [`paths::SNAPSHOTS_KEPT`] startup snapshot folders, and separately the newest
/// [`paths::SNAPSHOTS_KEPT`] of all other snapshot folders.
pub fn prune_snapshots_in(backups: &Path) {
    let (startup, other): (Vec<PathBuf>, Vec<PathBuf>) =
        sorted_snapshot_dirs(backups).into_iter().partition(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(is_startup_snapshot)
        });
    for path in startup
        .into_iter()
        .skip(paths::SNAPSHOTS_KEPT)
        .chain(other.into_iter().skip(paths::SNAPSHOTS_KEPT))
    {
        let _ = std::fs::remove_dir_all(path);
    }
}

/// Keeps the newest [`paths::SNAPSHOTS_KEPT`] startup snapshot folders and separately the newest
/// [`paths::SNAPSHOTS_KEPT`] of all other snapshot folders.
pub fn prune_snapshots() {
    prune_snapshots_in(&paths::backups_dir());
}

/// The arrangement an untouched whole-zone light carries.
///
/// `Arrangement` has no `Default` in the spine: the app derives it from the zone's kind
/// (`Arrangement::default_for`), and a device the daemon never drives is never discovered,
/// so its kind is unknown here. The leftover the app made for OpenRGB's copy of the
/// keyboard carries the arrangement of a linear zone (OpenRGB reports that board's zone
/// as one), and that is the arrangement an untouched leftover has. A light with any other
/// arrangement was changed by the owner, so it stays.
const LEFTOVER_ARRANGEMENT: Arrangement = Arrangement::Strip;

/// True when this light is provably the app's own leftover: a light the app itself made
/// for a device the daemon never drives, and which the owner has not touched since.
///
/// The daemon drives the ROYUAN MonsGeek keyboard through the native `royuan` adapter,
/// whose id is `royuan:3151:4015`. OpenRGB's copy of the same board carries the HID path
/// in its id and is never driven (`crate::is_never_driven`), so a light on that copy can never
/// be lit by anything. The app made that light itself: its id is the zone light id the app
/// generates for that device and zone (`zone_light_id`). An entry on the same device with
/// any other id is the owner's own, and it is left alone.
///
/// A light the owner has changed is the owner's too, whatever its id: see
/// [`is_untouched`]. The removal deletes from the owner's file, so it may only take what
/// the app made and nobody has touched.
fn is_own_leftover(light: &Light) -> bool {
    crate::is_never_driven(&light.device_id)
        && light.id == zone_light_id(&light.device_id, light.zone_index)
        && is_untouched(light)
}

/// True when the owner has not changed the light: every owner field is at its default.
///
/// The fields the owner can change are every field in the light edit route's patch
/// (`canvas_proto::api::LightPatch`: `name`, `arrangement`, `reversed`, `kind` and `first_led`).
/// `leds` and `copies` are app-set: the app gives `leds` to a light of its own (a chain part, a
/// placed slice) and never sets `copies` on a whole-zone light, so a light carrying either was
/// not left as the app made it. The destructuring of [`Light`] has no `..`, so a new field fails
/// to compile here until it is treated as an owner change or listed as app-set.
fn is_untouched_with(light: &Light, default_arrangement: Arrangement) -> bool {
    let Light {
        id: _,
        device_id: _,
        zone_index: _,
        leds,
        name,
        arrangement,
        reversed,
        kind,
        copies,
        first_led,
        extra: _,
    } = light;
    name.is_none()
        && *arrangement == default_arrangement
        && !*reversed
        && kind.is_none()
        // An owner-chosen first LED is a change; a stored 0 is LED 0, the way every light began.
        && matches!(*first_led, None | Some(0))
        && leds.is_none()
        && copies.is_none()
}

/// [`is_untouched_with`] for a leftover whose device is never discovered, so its zone kind is
/// unknown and the app's linear-zone arrangement is the one an untouched leftover has.
fn is_untouched(light: &Light) -> bool {
    is_untouched_with(light, LEFTOVER_ARRANGEMENT)
}

/// Everything the daemon keeps, loaded once and written back individually.
#[derive(Debug, Clone)]
pub struct Store {
    pub config: ConfigFile,
    /// The hardware map (`lights.json`): one light per zone, or per run of one. Scenes (0.14.0).
    pub lights: LightsFile,
    /// The scenes (`scenes.json`): named sets of groups, one active. Migrated from `layouts.json`
    /// once, when this file is absent; the layouts are only read for that migration.
    pub scenes: ScenesFile,
    /// Set while the scenes are held in memory only: `scenes.json` was absent (or quarantined),
    /// so the first device list migrates the layouts (or makes the first-run scene) with the real
    /// devices and writes both files ([`Store::finish_scenes`]). Nothing is written before that.
    pub scenes_pending: Option<PendingScenes>,
    /// `lights.json` exists but could not be read at load. It is never written over.
    pub lights_blocked: bool,
    /// When `lights.json` was damaged and quarantined (or rebuilt from the devices after that,
    /// #1113), the bare `.corrupt` copy name beside it. Written to [`LIGHTS_REBUILT_FILE`] when
    /// `save_lights` replaces the damaged file, so later starts keep unknown scene members and
    /// re-raise the set-aside note until every member is known again or removed.
    pub lights_rebuilt_from: Option<String>,
    /// `scenes.json` (or the `layouts.json` it would migrate from) exists but could not be read at
    /// load. It is never written over.
    pub scenes_blocked: bool,
    /// The other files (`config.toml`, `zones.json`, `effects.json`, `displays.json`,
    /// `peripherals.json`, `fans.last.toml`) that exist but could not be read at load. Each one's
    /// save refuses rather than write a default over it (#626). The block is set only at load, so
    /// it stays until the daemon restarts.
    pub blocked: BTreeSet<&'static str>,
    /// Set when a chain rollback put `lights.json`, `scenes.json` and `zones.json` back but the
    /// store could not be reloaded from them: memory still holds the interrupted commit's copies
    /// and no save may write them over. Cleared when a later reload works; a fresh start loads
    /// the restored files, so it is false then.
    pub recovery_stale: bool,
    /// A failed save of `lights.json` after new lights were found is logged once (while the
    /// migration is pending every list would otherwise repeat it); a success clears it.
    pub lights_save_warned: bool,
    pub zones: ZonesFile,
    pub effects: EffectsFile,
    /// The numeric display configs (`displays.json`). A display is driven only while it has one.
    pub displays: DisplaysFile,
    /// What the daemon may do with each peripheral (`peripherals.json`). A peripheral is
    /// touched only while it has an entry here.
    pub peripherals: PeripheralsFile,
    /// Where the files live. The daemon uses the user's home; the tests use a temp
    /// directory so they never touch the user's real config.
    pub home: PathBuf,
}

/// How long a held migration waits, after the first non-empty device list, for every device the
/// layouts place to show up. A keyboard whose HID discover fails is left out of the first list
/// (`composite.rs`), and a zone of an absent device can only be guessed from the layout; the wait
/// gives it a chance to arrive first. After it, the migration runs with the devices present.
pub const SCENES_DEVICE_WAIT: Duration = Duration::from_secs(60);

/// The clock the held scenes migration measures its wait on. It is tokio's, so a test can pause
/// and advance it; outside a paused runtime it is the system clock.
pub fn clock() -> Instant {
    tokio::time::Instant::now().into_std()
}

/// A scenes migration waiting for the first device list.
#[derive(Debug, Clone)]
pub struct PendingScenes {
    /// The saved layouts to migrate (Poison already renamed), or `None` for a first run.
    pub layouts: Option<LayoutsFile>,
    /// The lights `lights.json` held at load (empty when it was absent): they keep their
    /// settings through the migration. The in-memory placeholder lights are not these.
    pub held_lights: LightsFile,
    /// The `before-scenes` snapshot is taken once, however many lists it takes to write.
    pub snapshotted: bool,
    /// When the first non-empty device list arrived: the wait for the placed devices runs from it.
    pub first_list_at: Option<Instant>,
    /// The wait for a placed device is logged once, not on every list.
    pub logged_waiting: bool,
    /// A timer to settle the wait has been started. The supervisor sends a list only when the
    /// devices change, so a device that stays absent sends none: without the timer the wait would
    /// never end.
    pub deadline_armed: bool,
}

impl PendingScenes {
    /// The ids of the devices the layouts place, in first-seen order.
    fn placed_devices(&self) -> Vec<&canvas_proto::DeviceId> {
        let mut ids: Vec<&canvas_proto::DeviceId> = Vec::new();
        for layout in self.layouts.iter().flat_map(|l| &l.layouts) {
            for placed in &layout.zones {
                if !ids.contains(&&placed.device_id) {
                    ids.push(&placed.device_id);
                }
            }
        }
        ids
    }
}

/// What [`Store::prepare_finish_scenes`] built, for the log the write's caller keeps (#681).
#[derive(Debug, Clone, Copy)]
pub(crate) struct PreparedScenes {
    /// How many layouts the migration came from (0 for the first-run scene).
    pub(crate) from_layouts: usize,
    /// How many lights and scenes it made.
    pub(crate) lights: usize,
    pub(crate) scenes: usize,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            config: ConfigFile::default(),
            lights: crate::scenes::empty_lights(),
            scenes: crate::scenes::default_scenes(&crate::scenes::empty_lights()),
            scenes_pending: None,
            lights_blocked: false,
            lights_rebuilt_from: None,
            scenes_blocked: false,
            blocked: BTreeSet::new(),
            recovery_stale: false,
            lights_save_warned: false,
            zones: ZonesFile { schema_version: ZONES_SCHEMA, sizes: BTreeMap::new(), extra: Default::default() },
            effects: EffectsFile { schema_version: EFFECTS_SCHEMA, ..Default::default() },
            displays: DisplaysFile::default(),
            peripherals: PeripheralsFile::default(),
            home: paths::home(),
        }
    }
}

/// A store that lives in a directory of its own, for the tests and for dev runs.
impl Store {
    /// A store rooted at `home`, with the defaults.
    pub fn at(home: impl Into<PathBuf>) -> Self {
        Self { home: home.into(), ..Store::default() }
    }
}

/// The layouts a fresh install starts from: one empty layout called "Default".
///
/// Used by the tests that need a 0.13-era `layouts.json` or bundle to migrate from; the daemon
/// never makes one.
#[cfg(test)]
pub fn default_layouts() -> LayoutsFile {
    LayoutsFile {
        schema_version: LAYOUTS_SCHEMA,
        active: "default".into(),
        layouts: vec![canvas_proto::layout::Layout {
            id: "default".into(),
            name: "Default".into(),
            render_scale: Default::default(),
            sampling: Default::default(),
            zones: Vec::new(),
            effect: None,
            case_form: canvas_proto::layout::CaseForm::None,
            landmarks: Vec::new(),
        }],
    }
}

impl Store {
    /// Loads every file from the user's home.
    pub fn load() -> Self {
        Self::load_from(paths::home())
    }

    /// Loads every file from `home`. Missing or broken files fall back to the defaults.
    pub fn load_from(home: impl Into<PathBuf>) -> Self {
        let home = home.into();
        let config = home.join(CONFIG_FILE);
        let layouts = home.join(LAYOUTS_FILE);
        let zones = home.join(ZONES_FILE);
        let effects = home.join(EFFECTS_FILE);
        let displays = home.join(DISPLAYS_FILE);
        let peripherals = home.join(PERIPHERALS_FILE);
        let _ = std::fs::create_dir_all(&home);

        let mut blocked = BTreeSet::new();
        let config_value: Option<ConfigFile> =
            read_or_block(&config, CONFIG_SCHEMA, CONFIG_FILE, &mut blocked).map(
                |mut c: ConfigFile| {
                    clamp_settings(&mut c.settings);
                    c.drop_port_keys_from_extra();
                    c
                },
            );
        if config_value.is_some() {
            warn_ignored_config_ports(&config);
        }
        let layouts_value: Option<LayoutsFile> = read_layouts_read_only(&layouts);
        let zones_value: Option<ZonesFile> =
            read_or_block(&zones, ZONES_SCHEMA, ZONES_FILE, &mut blocked);
        let mut effects_value: Option<EffectsFile> =
            read_or_block(&effects, EFFECTS_SCHEMA, EFFECTS_FILE, &mut blocked);
        // #912 A-300: a preset copied inside the file (the same name twice) and a favorite
        // listed twice load once, the first copies, with the file as it was kept beside it
        // before a later save erases the second copies. Two presets whose names differ only in
        // case are two entries, kept as they are: a saved file may hold them, and the editor
        // lets the owner delete one while editing the other.
        if let Some(effects_file) = &mut effects_value {
            let copied_presets: Vec<String> = effects_file
                .presets
                .iter()
                .flat_map(|(effect, presets)| {
                    duplicate_keys(presets, |p| p.name.clone())
                        .into_iter()
                        .map(move |name| format!("{effect}:{name}"))
                })
                .collect();
            let copied_favorites = duplicate_keys(&effects_file.favorites, |f| f.clone());
            if (!copied_presets.is_empty() || !copied_favorites.is_empty()) && copied_aside(&effects) {
                for presets in effects_file.presets.values_mut() {
                    dedupe_first_by(presets, |p| p.name.clone());
                }
                dedupe_first_by(&mut effects_file.favorites, |f| f.clone());
                tracing::warn!(
                    presets = ?copied_presets, favorites = ?copied_favorites,
                    "effects.json held an entry twice; the first copy loads and the file as it was is kept beside it"
                );
            }
        }
        let mut displays_value: Option<DisplaysFile> =
            read_or_block(&displays, DISPLAYS_SCHEMA, DISPLAYS_FILE, &mut blocked);
        // #912 A-300: a display config copied inside the file loads once, the first copy, with
        // the file as it was kept beside it.
        if let Some(displays_file) = &mut displays_value {
            let copied = duplicate_keys(&displays_file.displays, |d| d.device.0.clone());
            if !copied.is_empty() && copied_aside(&displays) {
                dedupe_first_by(&mut displays_file.displays, |d| d.device.0.clone());
                tracing::warn!(
                    displays = ?copied,
                    "displays.json held an entry twice; the first copy loads and the file as it was is kept beside it"
                );
            }
        }
        let peripherals_value: Option<PeripheralsFile> =
            read_or_block(&peripherals, PERIPHERALS_SCHEMA, PERIPHERALS_FILE, &mut blocked);
        // The fan config is the daemon's copy of what the service holds. It is read lazily by the
        // settings export, but its readability is decided here, so the daemon never writes a
        // default over it until the next start (#626).
        let _: Option<FansFile> = read_or_block(
            &home.join(FANS_LAST_FILE),
            canvas_proto::config::FANS_SCHEMA,
            FANS_LAST_FILE,
            &mut blocked,
        );

        let lights_value: Loaded<LightsFile> = load_checked(&home.join(LIGHTS_FILE), LIGHTS_SCHEMA, LIGHTS_FILE);
        let scenes_value: Loaded<ScenesFile> = load_checked(&home.join(SCENES_FILE), SCENES_SCHEMA, SCENES_FILE);

        let mut store = Store {
            config: config_value.unwrap_or_default(),
            lights: crate::scenes::empty_lights(),
            scenes: Store::default().scenes,
            scenes_pending: None,
            lights_blocked: false,
            lights_rebuilt_from: None,
            scenes_blocked: false,
            blocked,
            recovery_stale: false,
            lights_save_warned: false,
            zones: zones_value.unwrap_or_else(|| Store::default().zones),
            effects: effects_value.unwrap_or_else(|| Store::default().effects),
            displays: displays_value.unwrap_or_default(),
            peripherals: peripherals_value.unwrap_or_default(),
            home,
        };
        // A config from a newer schema is not silently downgraded.
        if store.config.schema_version != CONFIG_SCHEMA {
            store.config.schema_version = CONFIG_SCHEMA;
        }
        store.load_scenes(lights_value, scenes_value, layouts_value.as_ref());
        store
    }

    /// Settles `lights` and `scenes` after the files are read. Writes at most a repair of a
    /// `scenes.json` that read fine; never `layouts.json`.
    ///
    /// - `scenes.json` or `lights.json` exists but could not be read is not absent: it is left
    ///   alone, the store runs on an in-memory default, and nothing is written to it (see
    ///   `lights_blocked`, `scenes_blocked`).
    /// - `scenes.json` read fine: it is repaired (see [`crate::scenes::repair`]) and the repair is
    ///   saved.
    /// - `scenes.json` is absent: nothing is written here. The migration is held
    ///   in memory ([`PendingScenes`]: from `layouts.json` when it could be read, else the
    ///   first-run scene) and runs on the first device list, so the real devices decide
    ///   arrangements and zero-LED zones ([`Store::finish_scenes`]).
    /// - `layouts.json` could not be used: it is left exactly as it is (bytes and mtime
    ///   untouched), the log names it, and the migration is the first-run one. It does not block
    ///   the scenes: a file the owner has to move by hand is worse than starting from the devices.
    fn load_scenes(
        &mut self,
        lights: Loaded<LightsFile>,
        scenes: Loaded<ScenesFile>,
        layouts: Option<&LayoutsFile>,
    ) {
        // A light on a device the daemon never drives (`crate::is_never_driven`) is a leftover of a
        // migration from before that device was dropped from discovery: it has no device behind
        // it, so it shows as a nameless "not connected" entry (#393). Only the app's own
        // leftover is removed: a light whose id is the zone light id the app generates for that
        // device and zone, and which the owner has not touched. Anything else on that device is
        // the owner's, and it stays.
        let mut orphans: Vec<String> = Vec::new();
        let mut scenes_repaired = false;
        match lights {
            Loaded::Parsed(mut lights) => {
                // #912 A-300: a light (or a header's chain record) copied inside the file loads
                // once, the first copy, with the file as it was kept beside it before a later
                // save erases the second copies.
                let copied_lights = duplicate_keys(&lights.lights, |l| l.id.clone());
                let copied_chains = duplicate_keys(&lights.chains, |c| {
                    format!("{} zone {}", c.device_id.0, c.zone_index)
                });
                if (!copied_lights.is_empty() || !copied_chains.is_empty())
                    && copied_aside(&self.home.join(LIGHTS_FILE))
                {
                    dedupe_first_by(&mut lights.lights, |l| l.id.clone());
                    dedupe_first_by(&mut lights.chains, |c| {
                        format!("{} zone {}", c.device_id.0, c.zone_index)
                    });
                    tracing::warn!(
                        lights = ?copied_lights, chains = ?copied_chains,
                        "lights.json held an entry twice; the first copy loads and the file as it was is kept beside it"
                    );
                }
                orphans = lights
                    .lights
                    .iter()
                    .filter(|l| is_own_leftover(l))
                    .map(|l| l.id.clone())
                    .collect();
                self.lights = lights;
            }
            Loaded::Unreadable => self.lights_blocked = true,
            Loaded::Quarantined => {
                // Record the `.corrupt` copy name so saving rebuilt whole-zone lights marks
                // `lights.json` as rebuilt after damage (#1113).
                self.lights_rebuilt_from = set_aside_in(&self.home)
                    .into_iter()
                    .find(|entry| entry.file == LIGHTS_FILE && !entry.copy.is_empty())
                    .map(|entry| entry.copy);
            }
            Loaded::Absent | Loaded::Empty => {}
        }
        // The snapshot, taken BEFORE anything is removed and before any write. The folder holds
        // the owner's `lights.json` and `scenes.json` as they are, with the scene still naming
        // the light that is about to go: that copy is what makes the removal recoverable.
        //
        // It is taken whenever a leftover is about to go, whatever the scenes file is. With no
        // scenes file the cleaned lights are written later, when the first device list arrives,
        // and that path goes on without its own snapshot when it cannot take one: so the copy
        // is made here, or nothing is removed.
        let writes_lights = !orphans.is_empty() && !self.lights_blocked;
        let recoverable = if writes_lights {
            match snapshot_required(&self.home, "before-removing-leftover-lights", &[LIGHTS_FILE, SCENES_FILE]) {
                Ok(_) => true,
                Err(e) => {
                    // Nothing is removed and nothing is written: the owner's files stay byte for
                    // byte, and the lights stay in memory as they are. The next start tries again.
                    tracing::error!(
                        error = %e,
                        "the snapshot before the leftovers were removed could not be taken; \
                         nothing is removed and nothing is written"
                    );
                    false
                }
            }
        } else {
            true
        };
        // The lights without the leftovers. The repair below runs against these, so a member
        // that names a removed light goes with it.
        let removed = !orphans.is_empty() && recoverable;
        if removed {
            self.lights.lights.retain(|l| !orphans.contains(&l.id));
            tracing::warn!(lights = ?orphans, "the app's own leftovers of devices the daemon never drives were removed");
        }
        match scenes {
            // The lights are unknown under a newer lights file, so no scene save is allowed: the
            // scenes would be saved as this run sees them, without the lights they name (#1103).
            Loaded::Parsed(_) if newer_at_load(&self.home, LIGHTS_FILE) => {
                self.scenes_blocked = true;
                self.scenes = crate::scenes::default_scenes(&self.lights);
            }
            Loaded::Parsed(mut scenes) => {
                // A group that loses its only member is dropped by the repair's empty-group rule.
                let mut orphaned = false;
                if removed {
                    for group in scenes.scenes.iter_mut().flat_map(|s| s.groups.iter_mut()) {
                        let before = group.members.len();
                        group.members.retain(|m| !orphans.contains(m));
                        orphaned |= group.members.len() != before;
                    }
                }
                let keep_unknown = if !self.lights.lights.is_empty() {
                    let known: std::collections::HashSet<&str> =
                        self.lights.lights.iter().map(|l| l.id.as_str()).collect();
                    let has_unknown = scenes.scenes.iter().any(|scene| {
                        scene.groups.iter().any(|group| {
                            group.members.iter().any(|member| !known.contains(member.as_str()))
                        })
                    });
                    match read_rebuilt_marker(&self.home) {
                        RebuiltMarker::Absent => false,
                        RebuiltMarker::Found(copy) if has_unknown => {
                            tracing::warn!(
                                copy = %copy,
                                "lights.json was rebuilt after damage; keeping unknown lights in scenes.json"
                            );
                            record_set_aside(&self.home.join(LIGHTS_FILE), &copy);
                            self.lights_rebuilt_from = Some(copy);
                            true
                        }
                        RebuiltMarker::Found(_) => {
                            clear_rebuilt_marker(&self.home);
                            self.lights_rebuilt_from = None;
                            false
                        }
                        RebuiltMarker::Unreadable if has_unknown => true,
                        RebuiltMarker::Unreadable => false,
                    }
                } else {
                    false
                };
                let mut changes =
                    crate::scenes::repair_keeping_unknown(&mut scenes, &self.lights, keep_unknown);
                if orphaned && changes.is_empty() {
                    changes.push("removed lights on devices the daemon never drives".into());
                }
                for change in &changes {
                    tracing::warn!("scenes.json was repaired: {change}");
                }
                self.scenes = scenes;
                scenes_repaired = !changes.is_empty();
            }
            Loaded::Unreadable => {
                self.scenes_blocked = true;
                self.scenes = crate::scenes::default_scenes(&self.lights);
            }
            // A lights file that could not be read is left alone, and the scenes wait: every
            // light they would name comes from it.
            Loaded::Absent | Loaded::Empty | Loaded::Quarantined if self.lights_blocked => {
                self.scenes_blocked = true;
                self.scenes = crate::scenes::default_scenes(&self.lights);
            }
            Loaded::Absent | Loaded::Empty | Loaded::Quarantined => {
                // A layouts file that could not be used is not a source, and it must not leave the
                // machine unable to edit a scene until the owner moves it by hand: it is left byte
                // for byte as it is (no rename, no rewrite — the reader logged it) and the
                // migration is the first-run one, from the devices the first list reports.
                // A layouts file from before Poison became a user effect names it `poison`; the
                // scenes are built from the ids the daemon uses today. The effects half of the
                // rename runs on the store's own `effects.json` at start (`migration`).
                let layouts = layouts.map(|l| {
                    let mut l = l.clone();
                    crate::migration::migrate_poison(&mut l, &mut EffectsFile::default());
                    l
                });
                let held_lights = self.lights.clone();
                let (lights, scenes) = Self::build_scenes(&held_lights, layouts.as_ref(), &[]);
                self.lights = lights;
                self.scenes = scenes;
                self.scenes_pending = Some(PendingScenes {
                    layouts,
                    held_lights,
                    snapshotted: false,
                    first_list_at: None,
                    logged_waiting: false,
                    deadline_armed: false,
                });
            }
        }
        // The cleaned `lights.json` is written once the scenes are settled and only when the file
        // may be written at all (not blocked, no migration pending, which writes both files itself).
        // It is written only when the snapshot is there: without it nothing is taken away. The
        // repaired scenes and the cleaned lights are one set: a failure leaves both as they were.
        let write_lights =
            removed && !self.lights_blocked && !self.scenes_blocked && self.scenes_pending.is_none();
        if write_lights || scenes_repaired {
            let written = (|| -> std::io::Result<()> {
                let mut files = Vec::new();
                if scenes_repaired {
                    files.push((self.home.join(SCENES_FILE), json_bytes(SCENES_FILE, &self.scenes)?));
                }
                if write_lights {
                    files.push((self.home.join(LIGHTS_FILE), json_bytes(LIGHTS_FILE, &self.lights)?));
                }
                write_set(&files)
            })();
            crate::logging::warn_if_err(
                "the repaired scenes.json and the cleaned lights.json could not be saved as one set",
                written,
            );
        }
    }

    /// The lights and scenes a migration makes: the lights already held, plus the ones the
    /// layouts (or, on a first run, the devices) bring.
    ///
    /// A held light keeps its own settings (#909 A-030): with no layouts file it is always kept
    /// and only missing lights are added, so a damaged `scenes.json` never resets a light's name,
    /// shape or direction. With an old layouts file a migrated light replaces a held one of the
    /// same id only when the held light is an untouched placeholder (`sync_lights` left it with
    /// no label and no owner change); a light the owner named or changed stays.
    ///
    /// An import with lights and no scenes also comes through here (bundle → migration): the
    /// bundle's lights are what it holds, so a split light's label, slice and `reversed` flag are
    /// not lost to a migration that can only re-derive whole-zone lights.
    pub(crate) fn build_scenes(
        held: &LightsFile,
        layouts: Option<&LayoutsFile>,
        devices: &[DeviceInfo],
    ) -> (LightsFile, ScenesFile) {
        let (migrated, scenes) = crate::scene_migration::migrate(layouts, devices);
        let mut lights = held.clone();
        let default_arrangement = |light: &Light| {
            devices
                .iter()
                .find(|device| device.id == light.device_id)
                .and_then(|device| {
                    device
                        .zones
                        .iter()
                        .find(|zone| zone.index == light.zone_index)
                        .map(|zone| crate::scenes::default_arrangement(device, zone))
                })
                .unwrap_or(LEFTOVER_ARRANGEMENT)
        };
        let placeholder = |light: &Light| is_untouched_with(light, default_arrangement(light));
        for mut light in migrated.lights {
            match lights.lights.iter_mut().find(|l| l.id == light.id) {
                Some(held) => {
                    if layouts.is_some() && placeholder(held) {
                        // The replacement carries the held light's kept fields over (#913):
                        // the placeholder being replaced is untouched in every field this
                        // build knows, but a newer build's fields on it are the owner's.
                        let mut carried = std::mem::take(&mut held.extra);
                        for (key, value) in std::mem::take(&mut light.extra) {
                            carried.entry(key).or_insert(value);
                        }
                        // The slice the replacement keeps carries the held slice's kept
                        // fields over the same way (#913 nested).
                        if let (Some(held_slice), Some(new_slice)) =
                            (&mut held.leds, &mut light.leds)
                        {
                            let mut carried_slice = std::mem::take(&mut held_slice.extra);
                            for (key, value) in std::mem::take(&mut new_slice.extra) {
                                carried_slice.entry(key).or_insert(value);
                            }
                            new_slice.extra = carried_slice;
                        }
                        *held = light;
                        held.extra = carried;
                    }
                }
                None => lights.lights.push(light),
            }
        }
        let scenes = match layouts {
            Some(_) => scenes,
            // The first-run scene holds every light, the ones already held included.
            None => crate::scenes::default_scenes(&lights),
        };
        (lights, scenes)
    }

    /// Runs the held scenes migration with the first device list: migrates with the real devices,
    /// takes the `before-scenes` snapshot, writes `lights.json` and `scenes.json`, and clears
    /// `scenes_pending`. Returns true when the files were written. Never writes `layouts.json`.
    ///
    /// An empty list waits for the next one: with no devices there are no lights to group, and a
    /// first-run `Everything` made now would hold none. A failed write keeps the migration
    /// pending: the next list tries again, and so does the wait's timer (`device_sync`), every
    /// 30 s, when no new list comes.
    ///
    /// It also waits until every device the layouts place has appeared in a list, or until
    /// [`SCENES_DEVICE_WAIT`] has passed since the first non-empty list (the clock is the `now` of
    /// [`Store::finish_scenes_at`]). After the wait it migrates with the devices present, and a zone
    /// of an absent device becomes a light from the layout's own data: its label, its shape (as
    /// `arrangement_of`: a ring stays a ring, a grid shape is a grid, a point is a single, anything
    /// else a strip), `reversed` and slice. It has LEDs unless the layout gives it a slice of no
    /// LEDs: the layouts only place a zone that had LEDs when it was placed (`first_run.rs`
    /// skips `led_count == 0`), so a whole-zone placement is the evidence that it has some. The
    /// layout does not record a zone's kind, so an absent device's matrix or single zone placed
    /// `Auto` becomes a strip; the light keeps it until the owner changes it in Devices (a single
    /// LED reads the same point either way).
    ///
    /// Refuses while `lights.json` or `scenes.json` is blocked (could not be read at load).
    pub fn finish_scenes(&mut self, devices: &[DeviceInfo]) -> bool {
        self.finish_scenes_at(devices, clock())
    }

    /// While the migration waits for a placed device, the time left on that wait, once: the caller
    /// starts one timer that runs [`Store::finish_scenes`] again when it ends. `None` when nothing
    /// waits (no migration held, no list yet) or the timer is already running.
    pub fn scenes_deadline_to_arm(&mut self, now: Instant) -> Option<Duration> {
        let pending = self.scenes_pending.as_mut()?;
        let first = pending.first_list_at?;
        if pending.deadline_armed {
            return None;
        }
        pending.deadline_armed = true;
        Some(SCENES_DEVICE_WAIT.saturating_sub(now.saturating_duration_since(first)))
    }

    /// Builds what [`Store::finish_scenes_at`] writes, without writing it, and puts the built
    /// lights and scenes on the store (#681).
    ///
    /// The first run lands them with the zone sizes it saved as one set, and clears
    /// `scenes_pending` only once that set landed. `None` means there is nothing to migrate yet:
    /// no held migration, a blocked file, an empty list, or the wait for the devices the layouts
    /// place still running. The same refusals and the same wait as [`Store::finish_scenes_at`]
    /// apply.
    pub(crate) fn prepare_finish_scenes(&mut self, devices: &[DeviceInfo]) -> Option<PreparedScenes> {
        self.prepare_finish_scenes_at(devices, clock())
    }

    /// The build half of [`Store::finish_scenes_at`]: the migration's lights and scenes are put
    /// on the store, and what they hold is returned for the log the write's caller keeps.
    fn prepare_finish_scenes_at(
        &mut self,
        devices: &[DeviceInfo],
        now: Instant,
    ) -> Option<PreparedScenes> {
        if self.lights_blocked || self.scenes_blocked || devices.is_empty() {
            return None;
        }
        let pending = self.scenes_pending.as_mut()?;
        let first_list_at = *pending.first_list_at.get_or_insert(now);
        let absent: Vec<String> = pending
            .placed_devices()
            .into_iter()
            .filter(|id| !devices.iter().any(|d| &d.id == *id))
            .map(|id| id.0.clone())
            .collect();
        if !absent.is_empty() {
            let waited = now.saturating_duration_since(first_list_at);
            if waited < SCENES_DEVICE_WAIT {
                if !pending.logged_waiting {
                    pending.logged_waiting = true;
                    tracing::info!(
                        absent = ?absent,
                        wait_secs = SCENES_DEVICE_WAIT.as_secs(),
                        "the scenes wait for the devices the layouts place before they migrate"
                    );
                }
                return None;
            }
            tracing::warn!(
                absent = ?absent,
                "these devices never showed up; their zones are migrated from the layouts alone"
            );
        }
        if !pending.snapshotted {
            pending.snapshotted = true;
            crate::logging::warn_if_err(
                "the snapshot before the scenes migration could not be taken; it goes on without one",
                snapshot_required(&self.home, "before-scenes", &[LIGHTS_FILE, SCENES_FILE]),
            );
        }
        let layouts = pending.layouts.clone();
        let (lights, scenes) = Self::build_scenes(&pending.held_lights, layouts.as_ref(), devices);
        let prepared = PreparedScenes {
            from_layouts: layouts.as_ref().map_or(0, |l| l.layouts.len()),
            lights: lights.lights.len(),
            scenes: scenes.scenes.len(),
        };
        self.lights = lights;
        self.scenes = scenes;
        Some(prepared)
    }

    /// [`Store::finish_scenes`] with the clock passed in, so a test drives the wait.
    pub fn finish_scenes_at(&mut self, devices: &[DeviceInfo], now: Instant) -> bool {
        let Some(prepared) = self.prepare_finish_scenes_at(devices, now) else {
            return false;
        };
        let written = json_bytes(LIGHTS_FILE, &self.lights).and_then(|lights_bytes| {
            let scenes_bytes = json_bytes(SCENES_FILE, &self.scenes)?;
            write_set(&[
                (self.home.join(LIGHTS_FILE), lights_bytes),
                (self.home.join(SCENES_FILE), scenes_bytes),
            ])
        });
        let wrote = crate::logging::warn_if_err(
            "lights.json and scenes.json could not be written as one set",
            written,
        );
        tracing::info!(
            from_layouts = prepared.from_layouts,
            lights = prepared.lights,
            scenes = prepared.scenes,
            "the scenes were made from the first device list"
        );
        if wrote.is_some() {
            self.scenes_pending = None;
            self.lights_rebuilt_from = None;
            clear_rebuilt_marker(&self.home);
            true
        } else {
            false
        }
    }

    /// Makes sure there is always an active layout to write scale and sampling into.
    /// Makes the first-run scene hold every light again.
    ///
    /// The first run sizes the JARGB headers: the zones it sized are lights now, and the scene
    /// the migration made holds the lights it knew then. The first-run scene is one scene with
    /// one group holding every light, so it is made again with the lights there are now: the
    /// owner just installed the app, and every light plays. A scene the owner made is left
    /// alone: its groups are theirs.
    ///
    /// Returns true when the scene was changed.
    pub fn refresh_first_run_scene(&mut self) -> bool {
        let default = crate::scenes::default_scenes(&self.lights);
        let first_run =
            self.scenes.scenes.len() == 1 && self.scenes.scenes[0].id == default.scenes[0].id;
        if !first_run {
            return false;
        }
        let members: Vec<canvas_proto::scene::LightId> =
            self.lights.lights.iter().map(|light| light.id.clone()).collect();
        let mut groups = self.scenes.scenes[0].groups.clone();
        if groups.is_empty() {
            // The scene was made when there was no light at all, so it has no group. The group
            // that holds every light is made now.
            groups = default.scenes[0].groups.clone();
            if groups.is_empty() {
                return false;
            }
        } else if groups[0].members == members {
            return false;
        } else {
            groups[0].members = members;
        }
        self.scenes.scenes[0].groups = groups;
        true
    }

    /// Adds a light for every zone with LEDs that has none, and saves when any was added. A save
    /// that fails (the migration is pending, or a file is blocked) is logged once, not on every
    /// device list.
    pub fn sync_lights_from(&mut self, devices: &[DeviceInfo]) -> usize {
        let new_lights = crate::scenes::sync_lights(&mut self.lights, devices);
        if !new_lights.is_empty() {
            tracing::info!(added = new_lights.len(), "new lights were added");
            match self.save_lights() {
                Ok(()) => self.lights_save_warned = false,
                Err(e) if !self.lights_save_warned => {
                    self.lights_save_warned = true;
                    tracing::warn!(error = %e, "could not save the lights (said once until a save works)");
                }
                Err(_) => {}
            }
        }
        new_lights.len()
    }

    /// Refuses a file that could not be read at load: its in-memory value is a default, and
    /// writing it would replace data that is still on disk. Also refuses while a chain rollback
    /// left memory stale. `pub(crate)` so a route that writes a store file itself (a zone resize,
    /// the first run's sizing) checks here first.
    pub(crate) fn ensure_writable(&self, name: &str) -> std::io::Result<()> {
        if self.blocked.contains(name) {
            if newer_at_load(&self.home, name) {
                return Err(std::io::Error::other(newer_words(name)));
            }
            return Err(std::io::Error::other(format!(
                "{name} exists but could not be read at start, so it is not written over"
            )));
        }
        self.refuse_recovery_stale(name)
    }

    /// Refuses every save while a chain rollback has put the files back but the store could not
    /// be reloaded from them: memory still holds the interrupted commit's copies, and writing it
    /// would put them over the restored files (#909 review r969-980 point 6).
    fn refuse_recovery_stale(&self, name: &str) -> std::io::Result<()> {
        if self.recovery_stale {
            return Err(std::io::Error::other(format!(
                "{name} was put back after an unfinished chain setup, but canvas-rgb could not reload it yet, so it is not written over"
            )));
        }
        Ok(())
    }

    pub fn save_config(&self) -> std::io::Result<()> {
        self.ensure_writable(CONFIG_FILE)?;
        write_toml(&self.home.join(CONFIG_FILE), &self.config)
    }

    /// Refuses while the file could not be read at load, or while the scenes are only in memory
    /// ([`Store::finish_scenes`] writes them first).
    ///
    /// Also refuses while `scenes.json` is blocked: a session that cannot read the scenes holds
    /// whole-zone lights only, and writing them would drop split members on the next load.
    pub fn save_lights(&self) -> std::io::Result<()> {
        self.may_write_scenes_files(LIGHTS_FILE, self.lights_blocked || self.scenes_blocked)?;
        if let Some(copy) = &self.lights_rebuilt_from {
            let marker = RebuiltLights { copy: copy.clone() };
            return write_set(&[
                (self.home.join(LIGHTS_REBUILT_FILE), json_bytes(LIGHTS_REBUILT_FILE, &marker)?),
                (self.home.join(LIGHTS_FILE), json_bytes(LIGHTS_FILE, &self.lights)?),
            ]);
        }
        write_json(&self.home.join(LIGHTS_FILE), &self.lights)
    }

    /// Refuses while the file could not be read at load, or while the scenes are only in memory
    /// ([`Store::finish_scenes`] writes them first).
    pub fn save_scenes(&self) -> std::io::Result<()> {
        self.scenes_writable()?;
        write_json(&self.home.join(SCENES_FILE), &self.scenes)
    }

    /// Writes `lights.json` and `scenes.json` as one set (#681): a reported error leaves both as
    /// they were, so no scene or group names a light that is gone while the file that holds it
    /// is new.
    ///
    /// The same refusals as [`Store::save_lights`] and [`Store::save_scenes`] apply.
    pub fn save_lights_and_scenes(&self) -> std::io::Result<()> {
        self.may_write_scenes_files(LIGHTS_FILE, self.lights_blocked || self.scenes_blocked)?;
        self.scenes_writable()?;
        write_set(&[
            (self.home.join(LIGHTS_FILE), json_bytes(LIGHTS_FILE, &self.lights)?),
            (self.home.join(SCENES_FILE), json_bytes(SCENES_FILE, &self.scenes)?),
        ])
    }

    /// Whether `scenes.json` may be written now: what [`Store::save_scenes`] asks before it
    /// writes, so a dry run can refuse what the real save would refuse (#377).
    pub fn scenes_writable(&self) -> std::io::Result<()> {
        self.may_write_scenes_files(SCENES_FILE, self.scenes_blocked)
    }

    /// The guard [`Store::save_lights`], [`Store::save_scenes`] and [`Store::save_lights_and_scenes`]
    /// use: a file the store could not read at load (or the file it belongs with) is never written
    /// over, and neither is written while the held migration has not landed (#626). `pub(crate)`
    /// so the first run, which lands the files in a set of its own (#681), applies the same guard
    /// instead of its own copy.
    pub(crate) fn may_write_scenes_files(&self, name: &str, blocked: bool) -> std::io::Result<()> {
        if blocked {
            if newer_at_load(&self.home, name) {
                return Err(std::io::Error::other(newer_words(name)));
            }
            return Err(std::io::Error::other(format!(
                "{name} (or the scenes it belongs with) could not be read at start, so it is not written"
            )));
        }
        self.refuse_recovery_stale(name)?;
        if self.scenes_pending.is_some() {
            return Err(std::io::Error::other(format!(
                "{name} waits for the first device list before it is written"
            )));
        }
        Ok(())
    }

    /// Writes a chain plan's `scenes.json`, `lights.json` and then `zones.json` as one set, and
    /// keeps the in-memory copies with what landed on disk (#338).
    ///
    /// `zone` is the header the plan is for, with its final length; it is written to `zones.json`
    /// only when the other two files landed. `None` writes no `zones.json` at all (the empty-header
    /// plan keeps the header's length as it is).
    ///
    /// The same refusals as [`Store::save_scenes`] and [`Store::save_lights`] apply: a file that
    /// could not be read at start, or scenes that only live in memory, are not written, and the
    /// answer is that error (the route says 503). A failed write puts memory back, and the three
    /// files are written through [`write_set`], so a failure leaves all three as they were: a
    /// refusal cannot leave the three files disagreeing about which lights exist or how long a
    /// header is. The caller's snapshot and rollback (Task 7b) put back what a crash mid-write
    /// leaves.
    pub fn apply_chain_plan(
        &mut self,
        plan: &crate::chain_plan::CommitPlan,
        zone: Option<(&canvas_proto::DeviceId, u32, u32)>,
    ) -> std::io::Result<()> {
        self.scenes_writable()?;
        self.may_write_scenes_files(LIGHTS_FILE, self.lights_blocked || self.scenes_blocked)?;
        if zone.is_some() {
            self.ensure_writable(ZONES_FILE)?;
        }
        let before_lights = self.lights.clone();
        let before_scenes = self.scenes.clone();
        let before_zones = self.zones.clone();
        self.lights = plan.lights.clone();
        self.scenes = plan.scenes.clone();
        if let Some((device, index, leds)) = zone {
            self.zones.sizes.entry(device.0.clone()).or_default().insert(index, leds);
        }
        let written = (|| {
            let mut files = vec![
                (self.home.join(SCENES_FILE), json_bytes(SCENES_FILE, &self.scenes)?),
                (self.home.join(LIGHTS_FILE), json_bytes(LIGHTS_FILE, &self.lights)?),
            ];
            if zone.is_some() {
                files.push((self.home.join(ZONES_FILE), json_bytes(ZONES_FILE, &self.zones)?));
            }
            write_set(&files)
        })();
        if let Err(e) = written {
            self.lights = before_lights;
            self.scenes = before_scenes;
            self.zones = before_zones;
            return Err(e);
        }
        Ok(())
    }

    pub fn save_zones(&self) -> std::io::Result<()> {
        self.ensure_writable(ZONES_FILE)?;
        write_json(&self.home.join(ZONES_FILE), &self.zones)
    }

    pub fn save_displays(&self) -> std::io::Result<()> {
        self.ensure_writable(DISPLAYS_FILE)?;
        crate::displays::save(&self.home, &self.displays)
    }

    pub fn save_peripherals(&self) -> std::io::Result<()> {
        self.ensure_writable(PERIPHERALS_FILE)?;
        crate::peripherals::save(&self.home, &self.peripherals)
    }

    pub fn save_effects(&self) -> std::io::Result<()> {
        self.ensure_writable(EFFECTS_FILE)?;
        write_json(&self.home.join(EFFECTS_FILE), &self.effects)
    }

    /// The bytes [`Store::save_effects`] writes, after the same refusal, for a set write that
    /// lands the effects beside another file (#681).
    pub fn effects_set_bytes(&self) -> std::io::Result<Vec<u8>> {
        self.ensure_writable(EFFECTS_FILE)?;
        json_bytes(EFFECTS_FILE, &self.effects)
    }

    /// The five files `save_all` writes, with the bytes of this store's current values.
    fn all_files(&self) -> std::io::Result<Vec<(PathBuf, Vec<u8>)>> {
        for name in [CONFIG_FILE, ZONES_FILE, EFFECTS_FILE, DISPLAYS_FILE, PERIPHERALS_FILE] {
            self.ensure_writable(name)?;
        }
        Ok(vec![
            (self.home.join(CONFIG_FILE), toml_bytes(CONFIG_FILE, &self.config)?),
            (self.home.join(ZONES_FILE), json_bytes(ZONES_FILE, &self.zones)?),
            (self.home.join(EFFECTS_FILE), json_bytes(EFFECTS_FILE, &self.effects)?),
            (self.home.join(DISPLAYS_FILE), json_bytes(DISPLAYS_FILE, &self.displays)?),
            (self.home.join(PERIPHERALS_FILE), json_bytes(PERIPHERALS_FILE, &self.peripherals)?),
        ])
    }

    pub fn save_all(&self) -> std::io::Result<()> {
        write_set(&self.all_files()?)
    }
}

/// The last fan config the daemon pushed to the service, for export while it is down.
///
/// `blocked` is whether this file exists but could not be read at load (`Store::blocked`): the
/// daemon's copy is a mirror of the service's config, so a refusal leaves the file alone and the
/// fan change itself still reaches the service (#626).
pub fn save_fans_last(home: &Path, fans: &FansFile, blocked: bool) -> std::io::Result<()> {
    if blocked {
        return Err(std::io::Error::other(format!(
            "{FANS_LAST_FILE} exists but could not be read at start, so it is not written over"
        )));
    }
    write_toml(&home.join(FANS_LAST_FILE), fans)
}

/// Reads the daemon's copy of the last fan config. A file that exists but cannot be read is an
/// error, never an empty copy: the caller must not save over it (#626).
pub fn load_fans_last(home: &Path) -> Result<Option<FansFile>, StorageError> {
    read_parsed(&home.join(FANS_LAST_FILE), canvas_proto::config::FANS_SCHEMA, FANS_LAST_FILE)
}

/// Builds the export bundle (G10). `fans` comes from the service when it is up, or from
/// the last config the daemon pushed.
pub fn export_bundle(home: &Path, fans: FansFile) -> ExportBundle {
    let store = Store::load_from(home);
    let (lights, scenes) = scenes_for_export(&store);
    ExportBundle {
        patterns: Vec::new(),
        schema_version: EXPORT_SCHEMA,
        exported_at: chrono_like_timestamp(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        settings: store.config.settings.clone(),
        layouts: LayoutsFile { schema_version: LAYOUTS_SCHEMA, active: String::new(), layouts: Vec::new() },
        zones: store.zones.clone(),
        effects: store.effects.clone(),
        fans,
        displays: store.displays.displays.clone(),
        stacks: crate::stacks::read_file(home).stacks,
        lights,
        scenes,
    }
}

/// The lights and scenes a bundle carries: only what the store really holds.
///
/// - A file that could not be read at load (`lights_blocked`, `scenes_blocked`) is left out. The
///   in-memory value beside it is a default (an empty lights file, a one-`Everything` scenes file),
///   and an import would write that default over the target's real data: a fabricated scene or
///   whole-zone-only lights are never exported. The other file still goes in where it is real.
/// - While the migration is pending, `scenes.json` does not exist, so no scenes are exported. The
///   lights do: `lights.json` as it was held at load, which the importing machine holds through its
///   own migration (a first run with no file yet exports neither).
/// - Otherwise both are the store's own.
pub fn scenes_for_export(store: &Store) -> (Option<LightsFile>, Option<ScenesFile>) {
    let lights = if store.lights_blocked {
        None
    } else if let Some(pending) = &store.scenes_pending {
        (!pending.held_lights.lights.is_empty()).then(|| pending.held_lights.clone())
    } else if store.lights.lights.is_empty() {
        // An empty in-memory file is the default made when `lights.json` was absent: exporting it
        // would replace the target's real lights with nothing.
        None
    } else {
        Some(store.lights.clone())
    };
    let scenes = if store.scenes_blocked || store.scenes_pending.is_some() {
        None
    } else {
        Some(store.scenes.clone())
    };
    (lights, scenes)
}

/// Why an import was refused.
#[derive(Debug, thiserror::Error)]
pub enum ImportError {
    #[error("not a canvas-rgb export: {0}")]
    NotAnExport(String),
    #[error("unsupported export schema {found}, expected {expected}")]
    Schema { found: u32, expected: u32 },
    #[error("fan values are not allowed: {0}")]
    Fans(#[from] FanValidationError),
    #[error("hot limits are not allowed: {0}")]
    HotLimits(#[from] HotLimitError),
    #[error("display config refused: {0}")]
    Displays(String),
    #[error("settings refused: {0}")]
    Settings(String),
    #[error("scenes refused: {0}")]
    Scenes(String),
    #[error("a file the import would replace could not be read: {0}")]
    Blocked(String),
    #[error("the pre-import snapshot could not be written, so nothing was imported: {0}")]
    Snapshot(String),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

/// Holds settings read from disk to the ranges [`validate_settings`] checks (#50): a
/// hand-edited `config.toml` with `warmth = 100` would otherwise report one thing and apply
/// another, and every whole-object settings PUT from the editor's snapshot would then be
/// refused. Each value out of range is logged and moved to the nearest end.
pub fn clamp_settings(settings: &mut canvas_proto::config::Settings) {
    use canvas_proto::consts::{FPS_MAX, FPS_MIN, WARMTH_MIN, WARMTH_OFF};
    let fps = settings.fps.clamp(FPS_MIN, FPS_MAX);
    let brightness = settings.brightness.min(100);
    let warmth = settings.warmth.clamp(WARMTH_MIN, WARMTH_OFF);
    if (fps, brightness, warmth) != (settings.fps, settings.brightness, settings.warmth) {
        tracing::warn!(
            fps = settings.fps, brightness = settings.brightness, warmth = settings.warmth,
            "config.toml held settings out of range; they were moved into range"
        );
    }
    settings.fps = fps;
    settings.brightness = brightness;
    settings.warmth = warmth;
}

/// The `rev` a document saved over an existing one takes (#473): the newer of the two, plus one,
/// so a window that read the old document is refused on its next save instead of overwriting it.
/// A document nothing was saved under keeps the rev it came with (a bundle's), and a brand-new one
/// saves at 1 through [`canvas_proto::rev::check_rev`].
pub fn bumped_rev(existing: Option<u64>, incoming: u64) -> u64 {
    existing.map_or(incoming, |now| now.max(incoming).saturating_add(1))
}

/// The ranges `PUT /api/v1/settings` and a config import hold `Settings` to, so what is
/// stored is what the engine applies.
pub fn validate_settings(settings: &canvas_proto::config::Settings) -> Result<(), String> {
    use canvas_proto::consts::{FPS_MAX, FPS_MIN, WARMTH_MIN, WARMTH_OFF};
    if !(FPS_MIN..=FPS_MAX).contains(&settings.fps) {
        return Err(format!("fps must be {FPS_MIN}..={FPS_MAX}, got {}", settings.fps));
    }
    if settings.brightness > 100 {
        return Err(format!("brightness must be 0..100, got {}", settings.brightness));
    }
    if !(WARMTH_MIN..=WARMTH_OFF).contains(&settings.warmth) {
        return Err(format!("warmth must be {WARMTH_MIN}..={WARMTH_OFF} K, got {}", settings.warmth));
    }
    Ok(())
}

/// Issue #912: an export an older version wrote can carry curve temperatures a save would
/// refuse (0.24.0 saved curves with no temperature check), so an import repairs each such
/// curve with the one pure repair ([`repaired_fan_mode`], the same one the fan service runs at
/// load) before it validates or writes: the export still imports and cools at least as much,
/// while saves from the editor, the API and the command line stay refused. Repairing an
/// already-repaired file changes nothing.
pub fn repaired_fans_file(fans: &FansFile) -> FansFile {
    let mut fans = fans.clone();
    for profile in &mut fans.profiles {
        for mode in profile.headers.values_mut() {
            if let Some(repaired) = repaired_fan_mode(mode) {
                *mode = repaired;
            }
        }
    }
    fans
}

/// Validates an export bundle. Fan values below the floors are refused.
pub fn validate_bundle(bundle: &ExportBundle) -> Result<(), ImportError> {
    validate_bundle_rated(bundle, &[], None, None)
}

/// Validates an export bundle, with the rated maxima the service last reported
/// (issue #130: the hot limits are checked against the real parts' ceilings when
/// the daemon knows them, exactly as `put_fan_hot` does). With no status known,
/// the spine's fallback ceilings apply and the service validates again with the
/// real ones on receipt.
pub fn validate_bundle_rated(
    bundle: &ExportBundle,
    devices: &[DeviceInfo],
    rated_cpu_max_c: Option<f32>,
    rated_gpu_max_c: Option<f32>,
) -> Result<(), ImportError> {
    if bundle.schema_version != EXPORT_SCHEMA {
        return Err(ImportError::Schema { found: bundle.schema_version, expected: EXPORT_SCHEMA });
    }
    validate_settings(&bundle.settings).map_err(ImportError::Settings)?;
    // The repaired copy is validated (#912): a 0.24.0 export with an out-of-range curve
    // temperature imports repaired, never refused for the temperature alone.
    let fans = repaired_fans_file(&bundle.fans);
    for profile in &fans.profiles {
        validate_profile(profile, fans.floor_percent).map_err(ImportError::Fans)?;
    }
    validate_hot_limits(&bundle.fans.hot_limits, rated_cpu_max_c, rated_gpu_max_c).map_err(ImportError::HotLimits)?;
    // The same checks as a PUT to the display route, and one config per device.
    for (i, display) in bundle.displays.iter().enumerate() {
        crate::displays::validate(&display.device.0, display).map_err(ImportError::Displays)?;
        if bundle.displays[..i].iter().any(|d| d.device == display.device) {
            return Err(ImportError::Displays(format!("two configs for {}", display.device.0)));
        }
    }
    validate_bundle_scenes(bundle, devices)?;
    Ok(())
}

/// Refuses a bundle whose scenes cannot be made valid. The bundle's scenes are repaired on the
/// way in (a light in two groups, an empty group, an `active` that names nothing), and what the
/// repair cannot fix is a validation error here, before anything is written.
///
/// There is no check on `active` here: [`crate::scenes::repair`] always leaves it naming a scene
/// (it makes the default scene when there is none), so only the repair's own guarantee holds it.
fn validate_bundle_scenes(bundle: &ExportBundle, devices: &[DeviceInfo]) -> Result<(), ImportError> {
    let Some(scenes) = &bundle.scenes else {
        return Ok(());
    };
    let before = scenes;
    // #912 A-136: a blank scene or group name is not a refusal here. The repair gives it a
    // plain name (see `crate::scenes::repair`), for every bundle version: a file 0.24.0 wrote
    // can hold a blank, and a newer daemon that loaded such a file exports it under its own
    // stamp, so refusing by stamp would refuse the owner's own backup.
    let (lights, scenes, _) = prepared_scenes(bundle.lights.as_ref(), scenes, devices);
    // A member the repair had to drop on a device that IS known (a split light of a bundle exported
    // without its lights file) would be lost without a word: refuse and name it instead, so the owner
    // can export again with the lights. A member naming no known device is debris; repair drops it.
    let known_devices: std::collections::HashSet<&str> =
        lights.lights.iter().map(|l| l.device_id.0.as_str()).collect();
    let kept: std::collections::HashSet<&str> = scenes
        .scenes
        .iter()
        .flat_map(|s| s.groups.iter().flat_map(|g| g.members.iter().map(String::as_str)))
        .collect();
    let mut lost: Vec<&str> = before
        .scenes
        .iter()
        .flat_map(|s| s.groups.iter().flat_map(|g| g.members.iter().map(String::as_str)))
        .filter(|m| !kept.contains(m))
        .filter(|m| m.split_once('#').is_some_and(|(device, _)| known_devices.contains(device)))
        .collect();
    lost.sort_unstable();
    lost.dedup();
    if !lost.is_empty() {
        return Err(ImportError::Scenes(format!(
            "the bundle's scenes name lights of known devices that it does not carry and this machine does not have: {}",
            lost.join(", ")
        )));
    }
    for scene in &scenes.scenes {
        canvas_proto::scene::validate_scene(scene, &lights.lights)
            .map_err(|e| ImportError::Scenes(format!("scene {}: {e}", scene.id)))?;
    }
    Ok(())
}

/// The lights and scenes a bundle's `scenes` half is written as: the bundle's own, with the schema
/// versions this daemon writes, repaired (see [`crate::scenes::repair`]) so every scene passes
/// [`canvas_proto::scene::validate_scene`]. Returns what the repair changed, for the log.
///
/// A bundle with scenes and no (or an empty) lights file is one exported while its `lights.json`
/// was missing: the lights are rebuilt from `devices` with [`crate::scenes::sync_lights`] first, so
/// the scenes' whole-zone members are known lights again and the repair does not drop them. A
/// member the devices do not bring back is still dropped, and the scenes are refused only if that
/// leaves one invalid.
///
/// A light (or a header's chain record) the bundle carries twice is kept once, the first copy
/// (#912 A-300), as at a normal load. A blank scene or group name becomes a plain one in the
/// repair (#912 A-136), as at a normal load.
fn prepared_scenes(
    lights: Option<&LightsFile>,
    scenes: &ScenesFile,
    devices: &[DeviceInfo],
) -> (LightsFile, ScenesFile, Vec<String>) {
    let mut changes = Vec::new();
    let mut lights = lights.cloned().unwrap_or_else(crate::scenes::empty_lights);
    let copied_lights = dedupe_first_by(&mut lights.lights, |l| l.id.clone());
    if !copied_lights.is_empty() {
        changes.push(format!(
            "the bundle carried {} twice; the first copy is kept",
            copied_lights.join(", ")
        ));
    }
    let copied_chains = dedupe_first_by(&mut lights.chains, |c| {
        format!("{} zone {}", c.device_id.0, c.zone_index)
    });
    if !copied_chains.is_empty() {
        changes.push(format!(
            "the bundle carried a chain record twice ({}); the first copy is kept",
            copied_chains.join(", ")
        ));
    }
    if lights.lights.is_empty() && !devices.is_empty() {
        crate::scenes::sync_lights(&mut lights, devices);
    }
    lights.schema_version = LIGHTS_SCHEMA;
    let mut scenes = scenes.clone();
    scenes.schema_version = SCENES_SCHEMA;
    changes.extend(crate::scenes::repair(&mut scenes, &lights));
    (lights, scenes, changes)
}

/// The refusal for a file the import could not read. The OS error goes to the log; another program
/// is named only for the two codes that mean one holds the file (#801).
fn unreadable_for_import(name: &str, error: std::io::Error) -> ImportError {
    // ERROR_SHARING_VIOLATION and ERROR_LOCK_VIOLATION.
    const HELD: [i32; 2] = [32, 33];
    tracing::warn!(file = name, %error, "the import could not read a file");
    let next = if error.raw_os_error().is_some_and(|code| HELD.contains(&code)) {
        "Close any program that has it open, then import again"
    } else {
        "Restart canvas-rgb, then import again. If it keeps failing, report the problem"
    };
    ImportError::Blocked(format!("{name} could not be read. {next}"))
}

/// Refuses an import while a file it would write exists but cannot be read.
///
/// That is exactly the state [`Store::load_from`] holds as blocked (`lights_blocked`,
/// `scenes_blocked`, `blocked`): the store promises never to write over such a file, and the
/// import writes them all. The check reads nothing and moves nothing; it only asks whether each
/// file can be read.
fn refuse_unreadable_files(home: &Path, names: &[&str]) -> Result<(), ImportError> {
    for name in names {
        let path = home.join(*name);
        match paths::read_checked(&path) {
            Err(e) => return Err(unreadable_for_import(name, e)),
            // A file from a newer version is never written over (#1103).
            Ok(Some(bytes)) if schema_of(name).is_some_and(|v| is_newer_schema(&path, &bytes, v)) => {
                return Err(ImportError::Blocked(newer_words(name)));
            }
            // A file that is there but does not parse is one the load could not move aside
            // (`Loaded::Unreadable`): the store holds it as blocked, so the import must not write
            // over it either. One whose copy is already beside it as `*.corrupt` was handled by
            // the load (defaults in use, damaged bytes kept), so the import may replace it.
            Ok(Some(text)) if *name == LIGHTS_FILE || *name == SCENES_FILE => {
                let body = without_bom(&text);
                // An empty file (or one holding only a byte-order mark or whitespace) is not
                // damaged: the load starts from defaults without moving anything aside, so the
                // import may replace it like a missing file.
                if is_blank(body) {
                    continue;
                }
                let parses = if *name == LIGHTS_FILE {
                    serde_json::from_slice::<LightsFile>(body).is_ok()
                } else {
                    serde_json::from_slice::<ScenesFile>(body).is_ok()
                };
                if !parses && !has_copy_aside(&home.join(*name), &text) {
                    return Err(ImportError::Blocked(format!("{name} is there but could not be read as a {name}")));
                }
            }
            Ok(Some(_)) | Ok(None) => {}
        }
    }
    Ok(())
}

/// Writes a validated bundle over the daemon's own files. `devices` is the daemon's current
/// device list, which a 0.13 bundle's layouts are migrated with.
pub fn import_bundle(
    home: &Path,
    bundle: &ExportBundle,
    devices: &[DeviceInfo],
) -> Result<(), ImportError> {
    import_bundle_rated(home, bundle, devices, None, None)
}

/// Like [`import_bundle`], with the rated maxima the service last reported for the
/// hot-limit check. The import route passes them from the last fans status when known.
///
/// A 0.13 bundle (no scenes) replaces the machine's own scenes, as it replaces the layouts they
/// came from: they are migrated from the bundle's layouts with the device list in hand and both
/// files are written here, so a restart right after the import loads the bundle's scenes and not
/// this machine's. The bundle's layouts are never written to `layouts.json` (0.14.0 keeps that
/// file read-only), and nothing reads it back for the import.
pub fn import_bundle_rated(
    home: &Path,
    bundle: &ExportBundle,
    devices: &[DeviceInfo],
    rated_cpu_max_c: Option<f32>,
    rated_gpu_max_c: Option<f32>,
) -> Result<(), ImportError> {
    import_bundle_with_saved(
        home,
        bundle,
        devices,
        rated_cpu_max_c,
        rated_gpu_max_c,
        &bundle.stacks,
        &bundle.patterns,
    )
}

/// Whether a bundle says anything about how the fans run. An export made before 0.23.0 lists the
/// profiles by name with no headers (#835), and one made without the fan service holds the empty
/// defaults: restoring either would wipe the profiles and put every header on BIOS (#862).
pub fn carries_fan_settings(fans: &FansFile) -> bool {
    fans.profiles.iter().any(|p| !p.headers.is_empty())
}

/// Drops the `null` values an unknown field carries, nested ones included, from a kept-field
/// map on its way into a file written as TOML (#913): JSON has a null and TOML has no way to
/// write one, so one kept `null` would fail the whole file's write — and the whole import with
/// it. A null inside a kept array goes the same way; the entries around it stay.
fn drop_unknown_nulls(map: &mut serde_json::Map<String, serde_json::Value>) {
    map.retain(|_, value| !value.is_null());
    for value in map.values_mut() {
        drop_unknown_nulls_in(value);
    }
}

fn drop_unknown_nulls_in(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => drop_unknown_nulls(map),
        serde_json::Value::Array(items) => {
            items.retain(|item| !item.is_null());
            for item in items {
                drop_unknown_nulls_in(item);
            }
        }
        _ => {}
    }
}

/// The whole import: the store files and the stacks and patterns the caller validated, written
/// as one set. The route passes its canonicalised stacks and rev-bumped patterns here; a direct
/// caller passes the bundle's own.
pub fn import_bundle_with_saved(
    home: &Path,
    bundle: &ExportBundle,
    devices: &[DeviceInfo],
    rated_cpu_max_c: Option<f32>,
    rated_gpu_max_c: Option<f32>,
    stacks: &[canvas_proto::stack::Stack],
    patterns: &[canvas_proto::pattern::Pattern],
) -> Result<(), ImportError> {
    // A bundle carries no hardware map or scenes when both of its files could not be read on the
    // exporting machine: this machine's lights and scenes are then left alone (#909 A-199). A
    // 0.13 bundle with layouts, or one with lights or scenes, writes them as before.
    let leaves_hardware_alone =
        bundle.lights.is_none() && bundle.scenes.is_none() && bundle.layouts.layouts.is_empty();
    let required: Vec<&str> = IMPORT_FILES
        .iter()
        .copied()
        .filter(|name| {
            !leaves_hardware_alone || (*name != LIGHTS_FILE && *name != SCENES_FILE)
        })
        .collect();
    refuse_unreadable_files(home, &required)?;
    validate_bundle_rated(bundle, devices, rated_cpu_max_c, rated_gpu_max_c)?;
    // The snapshot is required: without a complete copy of what is there now, an import that goes
    // wrong could not be recovered, so it refuses before writing anything (G10, #632).
    snapshot_for_import(home, &required).map_err(|e| {
        tracing::warn!(error = %e, "the pre-import snapshot could not be written");
        // The answer names the file, and leaves its path and the OS error to the log (#801).
        let text = e.to_string();
        let file = IMPORT_FILES.iter().find(|name| text.contains(*name));
        ImportError::Snapshot(file.map_or("your current files", |name| *name).to_string())
    })?;

    // A bundle carries the settings and nothing else of `config.toml`, so everything else stays this
    // machine's: the audio source, whose endpoint ids are its own (#166), the white balance of its
    // LEDs (#50), its ports, and what its owner already finished or dismissed (#864).
    let mut current = read_parsed::<ConfigFile>(&home.join(CONFIG_FILE), CONFIG_SCHEMA, "config.toml")
        .map_err(|e| unreadable_for_import(CONFIG_FILE, e.into()))?
        .unwrap_or_default();
    current.drop_port_keys_from_extra();

    // The import is a save over the settings that are already there, so their `rev` goes up by one
    // (#473): a window that had the old settings is refused on its next save instead of putting
    // the old values back over the imported ones.
    let mut settings = bundle.settings.clone();
    // `config.toml` is written as TOML, which has no null: a kept field a newer version wrote
    // as JSON `null` is dropped here instead of failing the whole import (#913).
    drop_unknown_nulls(&mut settings.extra);
    drop_unknown_nulls(&mut current.extra);
    // The same guard for this machine's white-balance entries, whose kept fields also
    // reach `config.toml` (#913 nested): they arrive only from this machine's own TOML,
    // which has no null, so this is a belt over the route's braces.
    for balance in current.white_balance.values_mut() {
        drop_unknown_nulls(&mut balance.extra);
    }
    settings.rev = current.settings.rev.saturating_add(1);

    let config = ConfigFile { schema_version: CONFIG_SCHEMA, settings, ..current };

    let mut layouts = bundle.layouts.clone();
    layouts.schema_version = LAYOUTS_SCHEMA;

    let mut zones = bundle.zones.clone();
    zones.schema_version = ZONES_SCHEMA;

    let mut effects = bundle.effects.clone();
    effects.schema_version = EFFECTS_SCHEMA;

    // A bundle from before Poison became a user effect names it `poison`; the ids move
    // to the user effect, as they do on a normal start.
    crate::migration::migrate_poison(&mut layouts, &mut effects);

    // The scenes (0.14.0). A bundle that carries them replaces `lights.json` and `scenes.json`,
    // repaired so every scene passes `validate_scene`; a 0.13 bundle carries layouts only and is
    // migrated here, with THIS machine's current devices, so a matrix zone placed `Auto` becomes a
    // Grid here and a Strip on a machine that cannot see the keyboard. A bundle with lights and no
    // scenes still has its own hardware map: those lights are held through the migration, as the
    // pending migration holds `lights.json` (labels, slices and `reversed` survive). Nothing here
    // writes `layouts.json`: 0.14.0 leaves that file as it found it, and nothing reads it back
    // for this import either.
    //
    // An import writes `scenes.json` and `lights.json` itself, whatever the device list holds: a
    // restart right after it loads what it wrote. Holding the migration for the first device list
    // would leave this machine's own `layouts.json` as the only source a restart could find, and
    // that is not the bundle's.
    let (lights, scenes, repairs) = match &bundle.scenes {
        Some(scenes) => prepared_scenes(bundle.lights.as_ref(), scenes, devices),
        None => {
            let held = bundle.lights.clone().unwrap_or_else(crate::scenes::empty_lights);
            let (lights, scenes) = Store::build_scenes(&held, Some(&layouts), devices);
            (lights, scenes, Vec::new())
        }
    };
    for change in &repairs {
        tracing::warn!("the imported scenes.json was repaired: {change}");
    }

    // The fan profiles are saved over the ones the daemon already had, so each one's `rev` goes up
    // (#473): a Fans page that read the old profile is refused on its next save.
    let previous_fans = load_fans_last(home)
        .map_err(|e| unreadable_for_import(FANS_LAST_FILE, e.into()))?;
    // A bundle with no fan settings in it leaves the daemon's copy as it is (#862).
    let fans = match previous_fans {
        Some(previous) if !carries_fan_settings(&bundle.fans) => previous,
        previous => {
            let mut fans = repaired_fans_file(&bundle.fans);
            fans.schema_version = canvas_proto::config::FANS_SCHEMA;
            for profile in &mut fans.profiles {
                let saved = previous.iter().flat_map(|f| &f.profiles).find(|p| p.name == profile.name);
                profile.rev = bumped_rev(saved.map(|p| p.rev), profile.rev);
            }
            fans
        }
    };

    // Replaces displays.json like the other files. A bundle from before displays has no list and
    // reads as an empty one, so it clears the saved display configs, as it clears the rest.
    // Each one is saved over the config that was there, so its `rev` goes up (#473): a Displays page
    // that read the old one is refused on its next save.
    let mut displays = DisplaysFile { schema_version: DISPLAYS_SCHEMA, displays: bundle.displays.clone(), extra: Default::default() };
    let saved_displays = read_parsed::<DisplaysFile>(&home.join(DISPLAYS_FILE), DISPLAYS_SCHEMA, DISPLAYS_FILE)
        .map_err(|e| unreadable_for_import(DISPLAYS_FILE, e.into()))?
        .unwrap_or_default();
    for config in &mut displays.displays {
        let saved = saved_displays.displays.iter().find(|c| c.device == config.device);
        config.rev = bumped_rev(saved.map(|c| c.rev), config.rev);
    }

    // The whole import is one set (#632): the store files, the stacks and the patterns all land,
    // or a reported error leaves every one of them as it was. With no lights or scenes in the
    // bundle, this machine's lights and scenes files are left as they are (#909 A-199).
    let mut files = import_files(
        home, &config, &zones, &effects, &displays, &lights, &scenes, stacks, patterns, &fans,
    )?;
    if leaves_hardware_alone {
        files.retain(|(path, _)| {
            path != &home.join(LIGHTS_FILE) && path != &home.join(SCENES_FILE)
        });
    }
    write_set(&files)?;
    Ok(())
}

/// The files a config import writes, with their bytes, as the one set [`write_set`] lands (#632).
///
/// The names are the same nine as [`IMPORT_FILES`], the files the import's snapshot must capture;
/// a test compares the two lists, so a file added to one cannot drift from the other (#681).
// One parameter per file of the set: a struct here would only rename the same nine values.
#[allow(clippy::too_many_arguments)]
fn import_files(
    home: &Path,
    config: &ConfigFile,
    zones: &ZonesFile,
    effects: &EffectsFile,
    displays: &DisplaysFile,
    lights: &LightsFile,
    scenes: &ScenesFile,
    stacks: &[canvas_proto::stack::Stack],
    patterns: &[canvas_proto::pattern::Pattern],
    fans: &FansFile,
) -> std::io::Result<Vec<(PathBuf, Vec<u8>)>> {
    Ok(vec![
        (home.join(CONFIG_FILE), toml_bytes(CONFIG_FILE, config)?),
        (home.join(ZONES_FILE), json_bytes(ZONES_FILE, zones)?),
        (home.join(EFFECTS_FILE), json_bytes(EFFECTS_FILE, effects)?),
        (home.join(DISPLAYS_FILE), json_bytes(DISPLAYS_FILE, displays)?),
        // The bundle's own hardware map, when it has one, or the lights the migration made from
        // its layouts: what the next start loads is what this import wrote.
        (home.join(LIGHTS_FILE), json_bytes(LIGHTS_FILE, lights)?),
        (home.join(SCENES_FILE), json_bytes(SCENES_FILE, scenes)?),
        // The stacks replace the saved ones like the other files; a bundle from before stacks has
        // none and leaves none behind. The route validates them before it gets here.
        (home.join(canvas_proto::stack::STACKS_FILE), crate::stacks::file_bytes(stacks)?),
        // The patterns too: a bundle from before patterns has none and replaces the saved ones
        // with none, as it does the stacks.
        (home.join(canvas_proto::pattern::PATTERNS_FILE), crate::patterns::file_bytes(patterns)?),
        // The daemon keeps its own copy so an export while the service is down still works.
        (home.join(FANS_LAST_FILE), toml_bytes(FANS_LAST_FILE, fans)?),
    ])
}

/// An ISO-8601-ish timestamp for the export bundle.
pub fn export_timestamp() -> String {
    chrono_like_timestamp()
}

/// An ISO-8601-ish timestamp for the export bundle.
fn chrono_like_timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (h, mi, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

/// Reads a bundle from a JSON file.
pub fn read_bundle(path: &Path) -> Result<ExportBundle, ImportError> {
    let bytes = std::fs::read(path)?;
    let mut bundle: ExportBundle = serde_json::from_slice(without_bom(&bytes))
        .map_err(|e| ImportError::NotAnExport(e.to_string()))?;
    bundle.fans = repaired_fans_file(&bundle.fans);
    validate_bundle(&bundle)?;
    Ok(bundle)
}

/// A storage failure.
#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("parse: {0}")]
    Parse(String),
    /// The file is from a newer format; the text is [`newer_words`].
    #[error("{0}")]
    Newer(String),
}

impl From<StorageError> for std::io::Error {
    fn from(e: StorageError) -> Self {
        match e {
            StorageError::Io(e) => e,
            StorageError::Parse(m) => std::io::Error::new(std::io::ErrorKind::InvalidData, m),
            StorageError::Newer(m) => std::io::Error::new(std::io::ErrorKind::Unsupported, m),
        }
    }
}

/// The default settings a fresh install starts from.
pub fn default_settings() -> Settings {
    Settings::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_fill_leaves_no_temp_file() {
        use std::io::Write as _;
        let tmp = std::env::temp_dir().join(format!("canvas-rgb-fill-{}.tmp", std::process::id()));
        let error = fill_temp(&tmp, |f| {
            f.write_all(b"half")?;
            Err(std::io::Error::other("disk full"))
        })
        .expect_err("the fill failed");
        assert_eq!(error.to_string(), "disk full");
        assert!(!tmp.exists(), "the part-written file stayed");
    }

    #[test]
    fn only_a_held_file_is_blamed_on_another_program() {
        for code in [32, 33] {
            let text = unreadable_for_import("config.toml", std::io::Error::from_raw_os_error(code)).to_string();
            assert!(text.contains("Close any program that has it open"), "{code}: {text}");
        }
        for error in [std::io::Error::from_raw_os_error(5), std::io::Error::other("over the cap")] {
            let text = unreadable_for_import("config.toml", error).to_string();
            assert!(!text.contains("program") && text.contains("Restart canvas-rgb"), "{text}");
        }
    }

    #[test]
    fn atomic_write_replaces_content() {
        let dir = std::env::temp_dir().join(format!("canvas-rgb-storage-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.json");
        write_atomic(&path, b"one").unwrap();
        write_atomic(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        // No temp file is left behind.
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_file_is_quarantined_and_defaults_are_used() {
        let dir = std::env::temp_dir().join(format!("canvas-rgb-corrupt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        std::fs::write(&path, b"this is not toml {{{").unwrap();
        let value: Option<ConfigFile> = read_parsed(&path, CONFIG_SCHEMA, "config.toml").unwrap();
        assert!(value.is_none());
        assert_eq!(
            std::fs::read(&path).unwrap(),
            b"this is not toml {{{",
            "the damaged file stays where it is until a save replaces it (#909 A-027)"
        );
        let quarantined: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".corrupt"))
            .collect();
        assert_eq!(quarantined.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn timestamp_is_sortable_and_well_formed() {
        let ts = timestamp();
        assert_eq!(ts.len(), 15, "{ts}");
        assert!(ts.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
    }

    /// #166: `ConfigFile.audio_source` round-trips through TOML, both ways.
    #[test]
    fn config_file_audio_source_round_trips_through_toml() {
        use canvas_proto::audio::{AudioFlow, AudioSource};
        // FollowDefault.
        let mut config = ConfigFile::default();
        let text = toml::to_string_pretty(&config).unwrap();
        let mut back: ConfigFile = toml::from_str(&text).unwrap();
        back.drop_port_keys_from_extra();
        assert_eq!(back.audio_source, AudioSource::FollowDefault);
        assert_eq!(back, config);
        // A pinned endpoint.
        config.audio_source = AudioSource::Endpoint {
            id: "{0.0.0.00000000}.{abc}".into(),
            flow: AudioFlow::Capture,
            name_hint: "Microphone".into(),
        };
        let text = toml::to_string_pretty(&config).unwrap();
        let mut back: ConfigFile = toml::from_str(&text).unwrap();
        back.drop_port_keys_from_extra();
        assert_eq!(back.audio_source, config.audio_source);
        assert_eq!(back, config);
    }

    /// #166: a config saved before `audio_source` existed loads as FollowDefault.
    #[test]
    fn an_old_config_without_audio_source_loads_as_follow_default() {
        use canvas_proto::audio::AudioSource;
        let text = r#"
schema_version = 1
first_run_done = false
zone_panel_dismissed = false

[settings]
fps = 30
black_on_lock = false
on_quit = "black"
brightness = 100
power = "running"
"#;
        let config: ConfigFile = toml::from_str(text).unwrap();
        assert_eq!(config.audio_source, AudioSource::FollowDefault);
        // #50: nor the warmth or the white balance: off and empty.
        assert_eq!(config.settings.warmth, canvas_proto::consts::WARMTH_OFF);
        assert!(config.white_balance.is_empty());
    }

    /// #952: a config naming other ports still loads, keeps everything else, logs one line
    /// naming the ignored ports, and saves the fixed ones, which an older version needs in the file.
    #[test]
    fn a_config_with_other_ports_loads_logs_once_and_saves_the_fixed_ones() {
        let dir = temp_home("other-ports");
        std::fs::write(
            dir.join(CONFIG_FILE),
            "schema_version = 1\napi_port = 9500\nopenrgb_port = 6799\nfirst_run_done = true\nzone_panel_dismissed = true\nonboarding_complete = true\n\n[settings]\nfps = 30\nblack_on_lock = false\non_quit = \"black\"\nbrightness = 42\npower = \"running\"\n",
        )
        .unwrap();
        let (store, logs) = crate::test_logs::captured(|| Store::load_from(&dir));
        assert_eq!(store.config.settings.brightness, 42, "everything else in the file is kept");
        assert!(store.config.first_run_done, "everything else in the file is kept");
        let port_lines: Vec<&str> =
            logs.lines().filter(|l| l.contains("9500") || l.contains("6799")).collect();
        assert_eq!(port_lines.len(), 1, "one plain log line names the ignored ports:\n{logs}");
        assert!(port_lines[0].contains("9500") && port_lines[0].contains("6799"), "{logs}");
        store.save_config().unwrap();
        let saved = std::fs::read_to_string(dir.join(CONFIG_FILE)).unwrap();
        assert!(saved.contains("api_port = 9430\nopenrgb_port = 6742\n"), "{saved}");
        assert!(saved.contains("brightness = 42"), "a save keeps the rest:\n{saved}");
        let reloaded = Store::load_from(&dir);
        assert_eq!(reloaded.config.settings.brightness, 42, "the saved file loads again");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #166: `PUT /settings` replaces only `Settings`, so it can never undo a
    /// pick: the store's audio_source survives a whole-object settings write.
    #[test]
    fn a_settings_write_leaves_the_audio_source_alone() {
        use canvas_proto::audio::{AudioFlow, AudioSource};
        let mut config = ConfigFile {
            audio_source: AudioSource::Endpoint {
                id: "pinned-id".into(),
                flow: AudioFlow::Render,
                name_hint: "Speakers".into(),
            },
            ..ConfigFile::default()
        };
        // This is what `PUT /settings` does: it replaces config.settings only.
        let mut next_settings = config.settings.clone();
        next_settings.brightness = 42;
        config.settings = next_settings;
        assert_eq!(
            config.audio_source,
            AudioSource::Endpoint { id: "pinned-id".into(), flow: AudioFlow::Render, name_hint: "Speakers".into() }
        );
        // And `Settings` itself carries no audio_source field to write.
        let settings_json = serde_json::to_string(&config.settings).unwrap();
        assert!(!settings_json.contains("audio_source"), "{settings_json}");
    }

    /// #50: settings read from a hand-edited config.toml are moved into range, and a restart
    /// keeps the warmth and the white balance.
    #[test]
    fn a_config_is_loaded_into_range_and_keeps_warmth_and_balance() {
        let dir = std::env::temp_dir().join(format!("canvas-rgb-load-range-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut config = ConfigFile::default();
        config.settings.warmth = 2700;
        config.white_balance.insert(
            canvas_proto::device::DeviceId("openrgb:kb".into()),
            canvas_proto::color::WhiteBalance { red: 0.8, green: 1.0, blue: 1.0, extra: Default::default() },
        );
        write_toml(&dir.join(CONFIG_FILE), &config).unwrap();
        let loaded = Store::load_from(&dir);
        assert_eq!(loaded.config.settings.warmth, 2700, "a restart keeps the warmth");
        assert_eq!(loaded.config.white_balance, config.white_balance, "a restart keeps the balance");

        config.settings.warmth = 100;
        config.settings.brightness = 250;
        config.settings.fps = 500;
        write_toml(&dir.join(CONFIG_FILE), &config).unwrap();
        let loaded = Store::load_from(&dir);
        assert_eq!(loaded.config.settings.warmth, canvas_proto::consts::WARMTH_MIN);
        assert_eq!(loaded.config.settings.brightness, 100);
        assert_eq!(loaded.config.settings.fps, canvas_proto::consts::FPS_MAX);
        assert!(validate_settings(&loaded.config.settings).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #50: an import holds the bundle's settings to the same ranges as `PUT /settings`.
    #[test]
    fn an_import_with_out_of_range_settings_is_refused() {
        let bundle = |settings: Settings| ExportBundle {
            patterns: Vec::new(),
            schema_version: EXPORT_SCHEMA,
            exported_at: "2026-11-08T00:00:00Z".into(),
            app_version: "0.0.0".into(),
            settings,
            layouts: default_layouts(),
            zones: ZonesFile { schema_version: ZONES_SCHEMA, sizes: BTreeMap::new(), extra: Default::default() },
            effects: EffectsFile { schema_version: EFFECTS_SCHEMA, ..Default::default() },
            fans: canvas_proto::config::FansFile::default(),
            displays: Vec::new(),
            stacks: Vec::new(),
            lights: None,
            scenes: None,
        };
        assert!(validate_bundle(&bundle(Settings::default())).is_ok());
        for bad in [
            Settings { warmth: 100, ..Settings::default() },
            Settings { brightness: 200, ..Settings::default() },
            Settings { fps: 500, ..Settings::default() },
        ] {
            assert!(matches!(validate_bundle(&bundle(bad.clone())), Err(ImportError::Settings(_))), "{bad:?}");
        }
    }

    /// #166, #864: a config import replaces the settings and keeps the rest of this machine's config.
    #[test]
    fn a_config_import_keeps_this_machines_audio_source() {
        use canvas_proto::audio::{AudioFlow, AudioSource};
        let dir = std::env::temp_dir().join(format!("canvas-rgb-import-audio-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // This machine's current pick.
        let current = ConfigFile {
            audio_source: AudioSource::Endpoint {
                id: "this-machines-id".into(),
                flow: AudioFlow::Render,
                name_hint: "This machine".into(),
            },
            // #50: this machine's white balance, by its own devices.
            white_balance: [(
                canvas_proto::device::DeviceId("royuan:KB".into()),
                canvas_proto::color::WhiteBalance { red: 0.7, green: 1.0, blue: 1.0, extra: Default::default() },
            )]
            .into_iter()
            .collect(),
            schema_version: CONFIG_SCHEMA,
            api_port: canvas_proto::consts::API_PORT,
            openrgb_port: canvas_proto::consts::OPENRGB_PORT,
            first_run_done: true,
            zone_panel_dismissed: true,
            onboarding_complete: true,
            dismissed_faults: vec!["a-note".into()],
            settings: Settings::default(),
            extra: Default::default(),
        };
        write_toml(&dir.join(CONFIG_FILE), &current).unwrap();
        // A bundle from another machine (its settings, no audio_source at all).
        let bundle = ExportBundle {
            patterns: Vec::new(),
            schema_version: EXPORT_SCHEMA,
            exported_at: "2026-11-05T00:00:00Z".into(),
            app_version: "0.0.0".into(),
            settings: Settings { brightness: 7, ..Settings::default() },
            layouts: default_layouts(),
            zones: ZonesFile { schema_version: ZONES_SCHEMA, sizes: BTreeMap::new(), extra: Default::default() },
            effects: EffectsFile { schema_version: EFFECTS_SCHEMA, ..Default::default() },
            fans: canvas_proto::config::FansFile::default(),
            displays: Vec::new(),
            stacks: Vec::new(),
            lights: None,
            scenes: None,
        };
        import_bundle(&dir, &bundle, &[]).unwrap();
        let loaded = Store::load_from(&dir);
        assert_eq!(loaded.config.settings.brightness, 7, "the import's settings land");
        assert_eq!(
            loaded.config.settings.rev, 1,
            "an import is a save over the settings that were there, so the rev goes up (#473)"
        );
        let expected = ConfigFile { settings: loaded.config.settings.clone(), ..current.clone() };
        assert_eq!(loaded.config, expected, "everything else in config.toml stays as it was");
        assert_eq!(
            loaded.config.audio_source,
            AudioSource::Endpoint { id: "this-machines-id".into(), flow: AudioFlow::Render, name_hint: "This machine".into() },
            "the import keeps this machine's pick"
        );
        assert_eq!(loaded.config.white_balance, current.white_balance, "the import keeps this machine's white balance");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_import_hot_limit_is_checked_against_the_known_rated_maximum() {
        use canvas_proto::config::EXPORT_SCHEMA;
        // A 9800X3D's 95 °C maximum allows a 85 °C CPU limit (max settable 88 °C);
        // the 89 °C fallback ceiling (max settable 82 °C) refuses it.
        let fans = canvas_proto::config::FansFile {
            hot_limits: canvas_proto::fans::HotLimits { cpu_c: Some(85.0), gpu_c: None, board_c: None },
            ..Default::default()
        };
        let export = export_bundle(
            &std::env::temp_dir().join(format!("canvas-rgb-import-{}", std::process::id())),
            fans,
        );
        let bundle = ExportBundle { schema_version: EXPORT_SCHEMA, fans: export.fans, ..export };
        assert!(
            validate_bundle_rated(&bundle, &[], Some(95.0), None).is_ok(),
            "85 °C is inside the 95 °C part's settable range"
        );
        assert!(
            validate_bundle_rated(&bundle, &[], None, None).is_err(),
            "85 °C is past the fallback 89 °C ceiling gap"
        );
        assert!(
            validate_bundle(&bundle).is_err(),
            "the fallback path refuses 85 °C"
        );
    }

    #[test]
    fn an_export_with_an_out_of_range_curve_temperature_imports_repaired() {
        use canvas_proto::fans::{CurvePoint, FanMode, FanProfile, TempSource};
        // A curve 0.24.0 could save (it had no temperature check, #912): -50 and 200 °C.
        let mut headers = BTreeMap::new();
        headers.insert(
            "cpu_fan".to_string(),
            FanMode::Curve {
                source: TempSource::Cpu,
                points: vec![CurvePoint { temp_c: -50.0, percent: 30 }, CurvePoint { temp_c: 200.0, percent: 80 }],
            },
        );
        let fans = canvas_proto::config::FansFile {
            profiles: vec![FanProfile { rev: 0, name: "Default".into(), headers }],
            ..Default::default()
        };
        let dir = temp_home("old-curve-temps");
        let export = export_bundle(&dir, fans);
        let bundle = ExportBundle { schema_version: EXPORT_SCHEMA, fans: export.fans, ..export };
        assert!(validate_bundle(&bundle).is_ok(), "the repaired curve validates");
        import_bundle(&dir, &bundle, &[]).unwrap();
        let landed = load_fans_last(&dir).unwrap().expect("the import wrote the fans copy");
        let mode = landed.profiles[0].headers.get("cpu_fan").expect("the header landed");
        assert_eq!(
            *mode,
            FanMode::Curve {
                source: TempSource::Cpu,
                points: vec![CurvePoint { temp_c: -40.0, percent: 32 }, CurvePoint { temp_c: 150.0, percent: 80 }],
            },
            "the landed curve is the repaired one, never slower"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A bundle whose lights and one scene are valid, stamped with `app_version`.
    fn valid_scenes_bundle(app_version: &str) -> ExportBundle {
        let mut lights = crate::scenes::empty_lights();
        crate::scenes::sync_lights(&mut lights, &[bundle_board()]);
        let scenes = crate::scenes::default_scenes(&lights);
        let mut bundle = bundle_of(default_layouts(), Some(lights), Some(scenes));
        bundle.app_version = app_version.into();
        bundle
    }

    /// #912 A-136: a blank scene or group name imports with a plain name whatever version
    /// stamped the bundle. A file 0.24.0 wrote can hold a blank name, and a newer daemon that
    /// loaded such a file exports it under its own version — refusing that stamp would refuse
    /// the owner's own backup. The repair heals it instead (see `scenes::repair`).
    #[test]
    fn a_bundle_with_blank_names_imports_with_plain_names_whatever_its_version() {
        for stamp in ["0.24.0", "9.9.9"] {
            let mut bundle = valid_scenes_bundle(stamp);
            {
                let scene = &mut bundle.scenes.as_mut().expect("the bundle has scenes").scenes[0];
                scene.name = "  ".into();
                scene.groups[0].name.clear();
            }
            let dir = temp_home(&format!("blank-names-{stamp}"));
            import_bundle(&dir, &bundle, &[]).unwrap_or_else(|e| panic!("a {stamp} bundle with blank names imports: {e}"));
            let scenes = read_scenes(&dir);
            assert_eq!(scenes.scenes[0].name, "Unnamed scene", "stamp {stamp}");
            assert_eq!(scenes.scenes[0].groups[0].name, "Unnamed group", "stamp {stamp}");
            let lights = read_lights(&dir);
            canvas_proto::scene::validate_scene(&scenes.scenes[0], &lights.lights).expect("the imported scene is valid");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// #912 A-136: a `scenes.json` holding a blank name (written by a 0.24.0 import) loads
    /// healed, and the healed scene then saves.
    #[test]
    fn a_scenes_file_with_blank_names_loads_healed_and_the_repaired_scene_saves() {
        let dir = temp_home("blank-names-load");
        let mut lights = crate::scenes::empty_lights();
        crate::scenes::sync_lights(&mut lights, &[bundle_board()]);
        let mut scenes = crate::scenes::default_scenes(&lights);
        scenes.scenes[0].name.clear();
        scenes.scenes[0].groups[0].name = "  ".into();
        std::fs::write(dir.join(LIGHTS_FILE), serde_json::to_vec(&lights).unwrap()).unwrap();
        std::fs::write(dir.join(SCENES_FILE), serde_json::to_vec(&scenes).unwrap()).unwrap();

        let store = Store::load_from(&dir);
        assert_eq!(store.scenes.scenes[0].name, "Unnamed scene", "the scene name is healed at load");
        assert_eq!(store.scenes.scenes[0].groups[0].name, "Unnamed group", "the group name is healed at load");
        store.save_scenes().expect("the repaired scene saves");
        let saved = read_scenes(&dir);
        assert_eq!(saved.scenes[0].name, "Unnamed scene");
        assert_eq!(saved.scenes[0].groups[0].name, "Unnamed group");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #912 A-300: an entry copied inside `lights.json` (a light, and a chain record for one
    /// header) loads once, the first copy, with the file as it was kept beside it.
    #[test]
    fn a_lights_file_with_a_copied_entry_loads_the_first_once_and_keeps_a_copy_aside() {
        use canvas_proto::device::DeviceId;
        use canvas_proto::scene::{ChainRecord, ChainState};
        let dir = temp_home("duplicate-light");
        let mut lights = crate::scenes::empty_lights();
        crate::scenes::sync_lights(&mut lights, &[bundle_board()]);
        lights.lights[0].name = Some("First".into());
        let mut copied = lights.lights[0].clone();
        copied.name = Some("Second".into());
        lights.lights.push(copied);
        let device = DeviceId("openrgb:board".into());
        lights.chains.push(ChainRecord { device_id: device.clone(), zone_index: 0, state: ChainState::Empty, extra: Default::default() });
        lights.chains.push(ChainRecord { device_id: device, zone_index: 0, state: ChainState::SetUp, extra: Default::default() });
        let bytes = serde_json::to_vec(&lights).unwrap();
        std::fs::write(dir.join(LIGHTS_FILE), &bytes).unwrap();

        let store = Store::load_from(&dir);
        assert_eq!(store.lights.lights.len(), 2, "each light loads once: {:?}", store.lights.lights.iter().map(|l| &l.id).collect::<Vec<_>>());
        assert_eq!(store.lights.lights[0].name.as_deref(), Some("First"), "the first copy is the one kept");
        assert_eq!(store.lights.chains.len(), 1, "each header's record loads once");
        assert_eq!(store.lights.chains[0].state, ChainState::Empty, "the first record is the one kept");
        let kept = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .find(|name| name.starts_with(LIGHTS_FILE) && name.ends_with(".corrupt"))
            .expect("the file as it loaded is kept aside");
        assert_eq!(std::fs::read(dir.join(&kept)).unwrap(), bytes, "the copy holds both entries");
        assert!(set_aside_in(&dir).is_empty(), "a copied entry raises no set-aside note: the file was read fine");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #912 A-300: a display config copied inside `displays.json` loads once, the first copy,
    /// with the file as it was kept beside it.
    #[test]
    fn a_displays_file_with_a_copied_entry_loads_the_first_once_and_keeps_a_copy_aside() {
        use canvas_proto::device::DeviceId;
        use canvas_proto::display::{DisplayConfig, DisplaySource, DisplayUnit};
        let dir = temp_home("duplicate-display");
        let config = |decimals| DisplayConfig {
            rev: 0,
            device: DeviceId("chione:1".into()),
            source: DisplaySource::CpuTemp,
            unit: DisplayUnit::Celsius,
            decimals,
            blink_above: None,
            extra: Default::default(),
        };
        let file = DisplaysFile { schema_version: DISPLAYS_SCHEMA, displays: vec![config(1), config(2)], extra: Default::default() };
        let bytes = serde_json::to_vec(&file).unwrap();
        std::fs::write(dir.join(DISPLAYS_FILE), &bytes).unwrap();

        let store = Store::load_from(&dir);
        assert_eq!(store.displays.displays.len(), 1, "the display loads once");
        assert_eq!(store.displays.displays[0].decimals, 1, "the first copy is the one kept");
        let kept = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .find(|name| name.starts_with(DISPLAYS_FILE) && name.ends_with(".corrupt"))
            .expect("the file as it loaded is kept aside");
        assert_eq!(std::fs::read(dir.join(&kept)).unwrap(), bytes, "the copy holds both entries");
        assert!(set_aside_in(&dir).is_empty(), "a copied entry raises no set-aside note: the file was read fine");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #912 A-300: a preset copied inside `effects.json` (the same name twice) and a favorite
    /// listed twice load once, the first copies, with the file as it was kept beside it.
    #[test]
    fn an_effects_file_with_a_copied_entry_loads_the_first_once_and_keeps_a_copy_aside() {
        use canvas_proto::props::{Preset, PropValue};
        let dir = temp_home("duplicate-preset");
        let mut effects = EffectsFile { schema_version: EFFECTS_SCHEMA, ..Default::default() };
        let second = Preset {
            name: "Warm".into(),
            props: BTreeMap::from([("speed".to_string(), PropValue::Number(2.0))]),
            extra: Default::default(),
        };
        effects.presets.insert(
            "solid".into(),
            vec![Preset { name: "Warm".into(), props: Default::default(), extra: Default::default() }, second],
        );
        effects.favorites = vec!["aurora".into(), "aurora".into()];
        let bytes = serde_json::to_vec(&effects).unwrap();
        std::fs::write(dir.join(EFFECTS_FILE), &bytes).unwrap();

        let store = Store::load_from(&dir);
        let presets = &store.effects.presets["solid"];
        assert_eq!(presets.len(), 1, "the preset loads once");
        assert_eq!(presets[0].name, "Warm", "the first copy is the one kept");
        assert!(presets[0].props.is_empty(), "the kept preset is the first copy, not the copied entry's values");
        assert_eq!(store.effects.favorites, vec!["aurora".to_string()], "the favorite loads once");
        let kept = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .find(|name| name.starts_with(EFFECTS_FILE) && name.ends_with(".corrupt"))
            .expect("the file as it loaded is kept aside");
        assert_eq!(std::fs::read(dir.join(&kept)).unwrap(), bytes, "the copy holds both entries");
        assert!(set_aside_in(&dir).is_empty(), "a copied entry raises no set-aside note: the file was read fine");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A temp home of its own for the bundle tests.
    fn temp_home(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("canvas-rgb-bundle-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn bundle_zone(index: u32, leds: u32) -> canvas_proto::device::ZoneInfo {
        canvas_proto::device::ZoneInfo {
            index,
            name: format!("Zone {index}"),
            kind: canvas_proto::device::ZoneKind::Linear,
            led_count: leds,
            min_leds: 0,
            max_leds: 64,
            resizable: false,
        }
    }

    fn bundle_device(id: &str, zones: Vec<canvas_proto::device::ZoneInfo>) -> DeviceInfo {
        DeviceInfo {
            id: canvas_proto::DeviceId(id.into()),
            name: id.into(),
            vendor: "v".into(),
            kind: canvas_proto::device::DeviceKind::Other,
            adapter: "openrgb".into(),
            adapter_index: 0,
            serial: String::new(),
            location: String::new(),
            zones,
            connected: true,
        }
    }

    /// #913: the scenes migration replacing an untouched held light with the migrated one
    /// carries the held light's kept fields over, instead of dropping them with the
    /// placeholder it replaces.
    #[test]
    fn build_scenes_carries_a_replaced_lights_kept_fields_over() {
        let mut held = crate::scenes::empty_lights();
        crate::scenes::sync_lights(&mut held, &[bundle_board()]);
        let light_id = held.lights[0].id.clone();
        held.lights[0].extra.insert("future_light".to_string(), serde_json::json!(1));
        let mut layouts = default_layouts();
        layouts.layouts[0].zones = vec![bundle_placed("openrgb:board", 0)];

        let (lights, _) = Store::build_scenes(&held, Some(&layouts), &[bundle_board()]);
        let replaced = lights
            .lights
            .iter()
            .find(|l| l.id == light_id)
            .expect("the migrated light is held");
        assert_eq!(
            replaced.extra.get("future_light"),
            Some(&serde_json::json!(1)),
            "the kept field survives the replacement"
        );
    }

    /// A board with a 30-LED strip and a 20-LED strip.
    fn bundle_board() -> DeviceInfo {
        bundle_device("openrgb:board", vec![bundle_zone(0, 30), bundle_zone(1, 20)])
    }

    /// A keyboard with one 2-LED matrix zone.
    fn bundle_kb() -> DeviceInfo {
        let mut kb = bundle_device(
            "openrgb:kb",
            vec![canvas_proto::device::ZoneInfo {
                kind: canvas_proto::device::ZoneKind::Matrix {
                    width: 2,
                    height: 1,
                    map: vec![Some(0), Some(1)],
                },
                ..bundle_zone(0, 2)
            }],
        );
        kb.adapter_index = 1;
        kb
    }

    fn bundle_placed(device: &str, zone: u32) -> canvas_proto::layout::PlacedZone {
        canvas_proto::layout::PlacedZone {
            device_id: canvas_proto::DeviceId(device.into()),
            zone_index: zone,
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
            rotation_deg: 0.0,
            reversed: false,
            visible: true,
            shape: canvas_proto::layout::ZoneShape::Auto,
            label: None,
            leds: None,
            part: None,
            locked: false,
        }
    }

    fn bundle_layout(id: &str, name: &str, zones: Vec<canvas_proto::layout::PlacedZone>) -> canvas_proto::layout::Layout {
        canvas_proto::layout::Layout {
            id: id.into(),
            name: name.into(),
            render_scale: Default::default(),
            sampling: Default::default(),
            zones,
            effect: None,
            case_form: canvas_proto::layout::CaseForm::None,
            landmarks: Vec::new(),
        }
    }

    fn bundle_of(
        layouts: LayoutsFile,
        lights: Option<LightsFile>,
        scenes: Option<ScenesFile>,
    ) -> ExportBundle {
        ExportBundle {
            patterns: Vec::new(),
            schema_version: EXPORT_SCHEMA,
            exported_at: "2026-11-12T00:00:00Z".into(),
            app_version: "0.13.0".into(),
            settings: Settings::default(),
            layouts,
            zones: ZonesFile { schema_version: ZONES_SCHEMA, sizes: BTreeMap::new(), extra: Default::default() },
            effects: EffectsFile { schema_version: EFFECTS_SCHEMA, ..Default::default() },
            fans: canvas_proto::config::FansFile::default(),
            displays: Vec::new(),
            stacks: Vec::new(),
            lights,
            scenes,
        }
    }

    fn read_lights(home: &Path) -> LightsFile {
        serde_json::from_slice(&std::fs::read(home.join(LIGHTS_FILE)).expect("lights.json is written")).unwrap()
    }

    /// `layouts.json` is read for the 0.14.0 migration and for nothing else: the daemon's own save
    /// helpers, the held migration and an import all leave its bytes and its mtime alone, and
    /// nothing renames it (#316 B3, Task 12).
    #[test]
    fn no_daemon_path_writes_or_renames_layouts_json() {
        let dir = temp_home("layouts-read-only");
        let layouts = default_layouts();
        std::fs::write(dir.join(LAYOUTS_FILE), serde_json::to_vec(&layouts).unwrap()).unwrap();
        let path = dir.join(LAYOUTS_FILE);
        let before = (
            std::fs::read(&path).unwrap(),
            std::fs::metadata(&path).unwrap().modified().unwrap(),
        );
        // The clock has to be able to move: a writer that puts the same bytes back leaves the
        // mtime different, and the assert at the end is what sees it.
        std::thread::sleep(std::time::Duration::from_millis(30));

        // The load reads it for the migration.
        let mut store = Store::load_from(&dir);
        assert_eq!(store.scenes.scenes[0].name, "Default", "the migration read the layout");
        // The writers a settings change, a save-all and the first device list go through.
        store.save_all().unwrap();
        assert!(store.finish_scenes(&[bundle_board()]), "the first device list writes the scenes");
        // An export reads the store, and an import (a 0.14 bundle with scenes) writes its files.
        let bundle = export_bundle(&dir, FansFile::default());
        let _ = bundle;
        import_bundle(&dir, &bundle_of(default_layouts(), None, None), &[bundle_board()]).unwrap();

        let after = (
            std::fs::read(&path).unwrap(),
            std::fs::metadata(&path).unwrap().modified().unwrap(),
        );
        assert_eq!(after, before, "layouts.json is untouched: the same bytes and the same mtime");
        let renamed = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with("layouts.json."))
            .count();
        assert_eq!(renamed, 0, "nothing renamed layouts.json");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Review of #337: a `layouts.json` that cannot be read used to block every scene write on
    /// every start until the owner moved the file by hand. It is not a source any more: the
    /// migration is the first-run one, from the devices the first list reports, and the file is
    /// left byte for byte as it was found.
    #[test]
    fn a_corrupt_layouts_file_falls_back_to_the_devices_and_is_left_alone() {
        let dir = temp_home("corrupt-layouts-fallback");
        std::fs::write(dir.join(LAYOUTS_FILE), b"{ not json").unwrap();
        let path = dir.join(LAYOUTS_FILE);
        let before = (
            std::fs::read(&path).unwrap(),
            std::fs::metadata(&path).unwrap().modified().unwrap(),
        );

        let mut store = Store::load_from(&dir);
        assert!(!store.scenes_blocked, "a layouts file that does not parse does not block the scenes");
        assert!(store.scenes_pending.is_some(), "the migration is the first-run one, held for the devices");
        assert!(store.finish_scenes(&[bundle_board()]), "the first device list writes the files");
        assert!(!store.scenes_blocked, "the files are written, so nothing blocks them");

        let lights = read_lights(&dir);
        assert!(lights.lights.iter().any(|l| l.id == "openrgb:board#z0"), "the devices are the lights");
        let scenes = read_scenes(&dir);
        assert_eq!(scenes.scenes.len(), 1, "the first-run scene holds every light");
        assert_eq!(scenes.scenes[0].name, "Everything");
        assert!(scenes.scenes[0].groups[0].members.iter().any(|m| m == "openrgb:board#z0"));

        assert_eq!(std::fs::read(&path).unwrap(), before.0, "layouts.json keeps its bytes");
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            before.1,
            "layouts.json keeps its mtime"
        );
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).filter(|e| e.file_name().to_string_lossy().starts_with("layouts.json.")).count(),
            0,
            "nothing renamed it"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The other half: when `scenes.json` is there, a `layouts.json` that does not parse changes
    /// nothing at all.
    #[test]
    fn a_corrupt_layouts_file_leaves_the_scenes_it_finds_alone() {
        let dir = temp_home("corrupt-layouts-with-scenes");
        let mut lights = crate::scenes::empty_lights();
        crate::scenes::sync_lights(&mut lights, &[bundle_board()]);
        let scenes = crate::scenes::default_scenes(&lights);
        write_json(&dir.join(LIGHTS_FILE), &lights).unwrap();
        write_json(&dir.join(SCENES_FILE), &scenes).unwrap();
        std::fs::write(dir.join(LAYOUTS_FILE), b"{ not json").unwrap();
        let scenes_path = dir.join(SCENES_FILE);
        let before = (
            std::fs::read(&scenes_path).unwrap(),
            std::fs::metadata(&scenes_path).unwrap().modified().unwrap(),
        );

        let store = Store::load_from(&dir);

        assert_eq!(store.scenes, scenes, "the scenes.json it found is the scenes it holds");
        assert!(!store.scenes_blocked);
        assert!(store.scenes_pending.is_none(), "nothing waits: the scenes are on disk");
        assert_eq!(
            (
                std::fs::read(&scenes_path).unwrap(),
                std::fs::metadata(&scenes_path).unwrap().modified().unwrap(),
            ),
            before,
            "scenes.json is not written"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn read_scenes(home: &Path) -> ScenesFile {
        serde_json::from_slice(&std::fs::read(home.join(SCENES_FILE)).expect("scenes.json is written")).unwrap()
    }

    fn bundle_group(id: &str, members: &[&str]) -> canvas_proto::scene::Group {
        canvas_proto::scene::Group {
            id: id.into(),
            name: id.into(),
            members: members.iter().map(|m| m.to_string()).collect(),
            plays: canvas_proto::scene::Plays::Off,
            mode: canvas_proto::scene::GroupMode::FlowAcross,
            brightness: 100,
            sequence: None,
            extra: Default::default(),
        }
    }

    /// A 0.13 bundle carries only layouts. The import makes lights and scenes from them, and still
    /// writes `layouts.json` the way the old layout import does (Task 12 removes that).
    #[test]
    fn a_0_13_bundle_imports_as_scenes() {
        let dir = temp_home("import-0-13");
        let layouts = LayoutsFile {
            schema_version: LAYOUTS_SCHEMA,
            active: "a".into(),
            layouts: vec![
                bundle_layout("a", "Gaming", vec![bundle_placed("openrgb:board", 0), bundle_placed("openrgb:board", 1)]),
                bundle_layout("b", "Quiet", vec![bundle_placed("openrgb:board", 1)]),
            ],
        };
        let bundle = bundle_of(layouts, None, None);
        let json = serde_json::to_string(&bundle).unwrap();
        assert!(!json.contains("\"scenes\""), "a 0.13 bundle carries no scenes: {json}");

        import_bundle(&dir, &bundle, &[bundle_board()]).unwrap();

        let lights = read_lights(&dir);
        let scenes = read_scenes(&dir);
        assert_eq!(lights.lights.len(), 2);
        let names: Vec<&str> = scenes.scenes.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, vec!["Gaming", "Quiet"]);
        assert_eq!(scenes.active, "a", "the active layout is the active scene");
        for scene in &scenes.scenes {
            canvas_proto::scene::validate_scene(scene, &lights.lights).expect("every imported scene is valid");
        }
        // Nothing writes `layouts.json` any more (Task 12): the bundle's layouts were read for
        // the migration and no file was created or renamed.
        assert!(!dir.join(LAYOUTS_FILE).exists(), "no layouts.json is written");
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).filter(|e| e.file_name().to_string_lossy().starts_with("layouts.json")).count(),
            0,
            "no layouts.json and no rename of one"
        );
        // What the daemon loads next is exactly what the import wrote.
        let store = Store::load_from(&dir);
        assert_eq!(store.lights, lights);
        assert_eq!(store.scenes, scenes);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A 0.14 bundle carries both files: export takes them from the store and import writes them
    /// back unchanged, groups, modes, brightnesses and revisions included.
    #[test]
    fn a_0_14_bundle_round_trips_lights_and_scenes() {
        use canvas_proto::scene::{Group, GroupMode, Plays, Scene, ScenesFile, SCENES_SCHEMA};

        let from = temp_home("round-trip-from");
        let mut lights = crate::scenes::empty_lights();
        crate::scenes::sync_lights(&mut lights, &[bundle_board()]);
        let scenes = ScenesFile {
            schema_version: SCENES_SCHEMA,
            active: "evening".into(),
            scenes: vec![Scene {
                id: "evening".into(),
                name: "Evening".into(),
                rev: 4,
                groups: vec![
                    Group {
                        id: "intake".into(),
                        name: "Intake".into(),
                        members: vec!["openrgb:board#z0".into()],
                        plays: Plays::Off,
                        mode: GroupMode::EachItsOwn,
                        brightness: 60,
                        sequence: None,
                        extra: Default::default(),
                    },
                    Group {
                        id: "exhaust".into(),
                        name: "Exhaust".into(),
                        members: vec!["openrgb:board#z1".into()],
                        plays: Plays::Effect { effect: "aurora".into(), props: Default::default() },
                        mode: GroupMode::FlowAcross,
                        brightness: 100,
                        sequence: None,
                        extra: Default::default(),
                    },
                ],
                extra: Default::default(),
            }],
            extra: Default::default(),
        };
        write_json(&from.join(LIGHTS_FILE), &lights).unwrap();
        write_json(&from.join(SCENES_FILE), &scenes).unwrap();
        // No layouts.json: the store is settled and exports the scenes as they are.
        let bundle = export_bundle(&from, canvas_proto::config::FansFile::default());
        assert_eq!(bundle.lights.as_ref(), Some(&lights), "the export carries lights.json");
        assert_eq!(bundle.scenes.as_ref(), Some(&scenes), "the export carries scenes.json");

        let to = temp_home("round-trip-to");
        import_bundle(&to, &bundle, &[]).unwrap();
        let loaded = Store::load_from(&to);
        assert_eq!(loaded.lights, lights);
        assert_eq!(loaded.scenes, scenes);
        let _ = std::fs::remove_dir_all(&from);
        let _ = std::fs::remove_dir_all(&to);
    }

    /// A bundle whose scenes are damaged is repaired on the way in, and the repairs are logged.
    /// One that cannot be made valid is refused as a validation error, and nothing is written.
    #[test]
    fn an_import_with_a_broken_scene_is_repaired_or_refused() {
        use canvas_proto::scene::{Group, Plays, Scene, ScenesFile, SCENES_SCHEMA};

        let dir = temp_home("broken-scene");
        let mut lights = crate::scenes::empty_lights();
        crate::scenes::sync_lights(&mut lights, &[bundle_board()]);
        let damage = ScenesFile {
            schema_version: SCENES_SCHEMA,
            active: "gone".into(),
            scenes: vec![Scene {
                id: "s".into(),
                name: "S".into(),
                rev: 2,
                groups: vec![
                    bundle_group("a", &["openrgb:board#z0"]),
                    // The same light again, and one that names no light.
                    bundle_group("b", &["openrgb:board#z0", "nowhere#z0"]),
                    // No members at all.
                    bundle_group("empty", &[]),
                ],
                extra: Default::default(),
            }],
            extra: Default::default(),
        };
        let bundle = bundle_of(default_layouts(), Some(lights.clone()), Some(damage));

        let (result, text) = crate::test_logs::captured(|| import_bundle(&dir, &bundle, &[]));
        result.expect("a repairable scene imports");
        let scenes = read_scenes(&dir);
        assert_eq!(scenes.active, "s", "the active scene that named nothing now names the scene");
        assert_eq!(scenes.scenes[0].groups.len(), 1, "{scenes:?}");
        assert_eq!(scenes.scenes[0].groups[0].id, "a", "the first group keeps the light");
        assert_eq!(scenes.scenes[0].groups[0].members, vec!["openrgb:board#z0".to_string()]);
        assert_eq!(scenes.scenes[0].rev, 2, "a repair keeps the revision");
        canvas_proto::scene::validate_scene(&scenes.scenes[0], &read_lights(&dir).lights).unwrap();
        assert!(text.contains("repaired"), "the import logs the repair: {text}");

        // A scene whose members name no light, in a bundle with no lights file, cannot be made
        // valid: it is a validation error, and nothing is written.
        let refused_home = temp_home("broken-scene-refused");
        let nameless = ScenesFile {
            schema_version: SCENES_SCHEMA,
            active: "s".into(),
            scenes: vec![Scene {
                id: "s".into(),
                name: "S".into(),
                rev: 1,
                groups: vec![Group {
                    plays: Plays::Off,
                    ..bundle_group("a", &["nowhere#z0"])
                }],
                extra: Default::default(),
            }],
            extra: Default::default(),
        };
        let refused = bundle_of(default_layouts(), None, Some(nameless));
        assert!(
            matches!(validate_bundle(&refused), Err(ImportError::Scenes(_))),
            "a scene that names no light is refused before anything is written"
        );
        assert!(import_bundle(&refused_home, &refused, &[]).is_err());
        assert!(!refused_home.join(SCENES_FILE).exists(), "a refused import writes no scenes.json");
        assert!(!refused_home.join(LIGHTS_FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&refused_home);
    }

    /// The migration of a 0.13 bundle runs with the daemon's CURRENT devices: a matrix zone placed
    /// `Auto` becomes a Grid light here and a Strip one on a machine without the keyboard.
    #[test]
    fn a_0_13_bundle_migrates_with_the_current_devices() {
        use canvas_proto::scene::Arrangement;

        let layouts = LayoutsFile {
            schema_version: LAYOUTS_SCHEMA,
            active: "a".into(),
            layouts: vec![bundle_layout("a", "A", vec![bundle_placed("openrgb:kb", 0)])],
        };
        let bundle = bundle_of(layouts, None, None);

        let with_keyboard = temp_home("migrate-with-kb");
        import_bundle(&with_keyboard, &bundle, &[bundle_board(), bundle_kb()]).unwrap();
        let lights = read_lights(&with_keyboard);
        let kb = lights.lights.iter().find(|l| l.id == "openrgb:kb#z0").expect("the keyboard's zone is a light");
        assert_eq!(kb.arrangement, Arrangement::Grid, "the current device list says it is a matrix");

        let without = temp_home("migrate-without-kb");
        import_bundle(&without, &bundle, &[bundle_board()]).unwrap();
        let lights = read_lights(&without);
        let kb = lights.lights.iter().find(|l| l.id == "openrgb:kb#z0").expect("the placed zone is still a light");
        assert_eq!(kb.arrangement, Arrangement::Strip, "with no device list there is nothing that says matrix");
        let _ = std::fs::remove_dir_all(&with_keyboard);
        let _ = std::fs::remove_dir_all(&without);
    }

    /// Blocker 1 (review 323): the snapshot taken before an import carries every file the import
    /// writes over, `lights.json` and `scenes.json` included. A bundle whose lights lack a split
    /// light loses it on the import; the snapshot is the only way back.
    #[test]
    fn the_pre_import_snapshot_keeps_the_lights_and_scenes() {
        let dir = temp_home("snapshot-scenes");
        let mut lights = crate::scenes::empty_lights();
        crate::scenes::sync_lights(&mut lights, &[bundle_board()]);
        write_json(&dir.join(LIGHTS_FILE), &lights).unwrap();
        write_json(&dir.join(SCENES_FILE), &crate::scenes::default_scenes(&lights)).unwrap();

        let snap = snapshot(&dir, "before-import").expect("the snapshot is taken");

        assert!(snap.join(LIGHTS_FILE).exists(), "the snapshot keeps lights.json");
        assert!(snap.join(SCENES_FILE).exists(), "the snapshot keeps scenes.json");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Blocker 1 (review 323): an import never writes over a scenes file the store holds as
    /// blocked (it exists but cannot be read), and it refuses before writing anything at all.
    #[test]
    fn an_import_refuses_a_scenes_file_it_could_not_read() {
        for name in [SCENES_FILE, LIGHTS_FILE] {
            let dir = temp_home("blocked-import");
            // A directory where the file belongs: it exists, and no read returns a file.
            std::fs::create_dir_all(dir.join(name)).unwrap();
            let bundle = bundle_of(default_layouts(), None, None);

            let err = import_bundle(&dir, &bundle, &[bundle_board()]).expect_err("the import is refused");

            let text = err.to_string();
            assert!(
                text.contains(name) && text.contains("could not be read"),
                "the refusal names {name} and says it could not be read: {text}"
            );
            assert!(!dir.join(LAYOUTS_FILE).exists(), "nothing was written before the refusal");
            assert!(!dir.join(ZONES_FILE).exists(), "nothing was written before the refusal");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Should-fix 1 (review 323): a bundle with lights and no scenes migrates its layouts with the
    /// bundle's own lights held, as `Store::build_scenes` does. Re-deriving the lights from the
    /// layouts alone loses a split light's label, its slice and its `reversed` flag.
    #[test]
    fn a_bundle_with_lights_and_no_scenes_keeps_its_lights_through_the_migration() {
        use canvas_proto::layout::LedSlice;
        use canvas_proto::scene::{Arrangement, Light};

        let held = LightsFile {
            chains: Vec::new(),
            schema_version: LIGHTS_SCHEMA,
            lights: vec![
                Light {
                    id: "openrgb:board#z0p1".into(),
                    device_id: canvas_proto::DeviceId("openrgb:board".into()),
                    zone_index: 0,
                    leds: Some(LedSlice { start: 0, count: 10, extra: Default::default() }),
                    name: Some("Intake".into()),
                    arrangement: Arrangement::Ring,
                    reversed: true,
                    kind: None,
                    copies: None,
                    first_led: None,
                    extra: Default::default(),
                },
                Light {
                    id: "openrgb:board#z0p2".into(),
                    device_id: canvas_proto::DeviceId("openrgb:board".into()),
                    zone_index: 0,
                    leds: Some(LedSlice { start: 10, count: 20, extra: Default::default() }),
                    name: Some("Exhaust".into()),
                    arrangement: Arrangement::Strip,
                    reversed: false,
                    kind: None,
                    copies: None,
                    first_led: None,
                    extra: Default::default(),
                },
            ],
            extra: Default::default(),
        };
        // The layouts place the whole zone, as a 0.13 bundle does: the migration can only make a
        // whole-zone light, so the two split lights are the bundle's own data.
        let layouts = LayoutsFile {
            schema_version: LAYOUTS_SCHEMA,
            active: "a".into(),
            layouts: vec![bundle_layout("a", "Gaming", vec![bundle_placed("openrgb:board", 0)])],
        };
        let dir = temp_home("held-lights");
        import_bundle(&dir, &bundle_of(layouts, Some(held), None), &[bundle_board()]).unwrap();

        let lights = read_lights(&dir);
        let intake = lights.lights.iter().find(|l| l.id == "openrgb:board#z0p1").expect(
            "the bundle's split light survives the migration",
        );
        assert_eq!(intake.name.as_deref(), Some("Intake"), "its label survives");
        assert_eq!(intake.leds, Some(LedSlice { start: 0, count: 10, extra: Default::default() }), "its slice survives");
        assert_eq!(intake.arrangement, Arrangement::Ring, "its arrangement survives");
        assert!(intake.reversed, "its reversed flag survives");
        assert!(lights.lights.iter().any(|l| l.id == "openrgb:board#z0p2"), "the second slice survives too");
        assert!(lights.lights.iter().any(|l| l.id == "openrgb:board#z0"), "the layout's own light is there");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Should-fix 2 (review 323): a bundle with scenes and no lights file (or an empty one) is
    /// importable. Its lights are rebuilt from the current devices before the repair, so the
    /// members name real lights; a bundle exported while `lights.json` was missing comes back.
    /// It is refused only when the devices do not cover the members either.
    #[test]
    fn a_bundle_with_scenes_and_no_lights_is_rebuilt_from_the_devices() {
        use canvas_proto::scene::Scene;

        let scenes = ScenesFile {
            schema_version: SCENES_SCHEMA,
            active: "s".into(),
            scenes: vec![Scene {
                id: "s".into(),
                name: "S".into(),
                rev: 1,
                groups: vec![bundle_group("a", &["openrgb:board#z0"])],
                extra: Default::default(),
            }],
            extra: Default::default(),
        };
        let bundle = bundle_of(default_layouts(), None, Some(scenes.clone()));

        let dir = temp_home("scenes-no-lights");
        import_bundle(&dir, &bundle, &[bundle_board()]).expect("the devices bring the lights back");
        let lights = read_lights(&dir);
        assert!(
            lights.lights.iter().any(|l| l.id == "openrgb:board#z0"),
            "the member's light was rebuilt from the device"
        );
        assert_eq!(read_scenes(&dir), scenes, "the scene is imported as it was");
        let _ = std::fs::remove_dir_all(&dir);

        // The same bundle on a machine with no devices still names no light: refused, and
        // nothing is written.
        let refused = temp_home("scenes-no-lights-refused");
        assert!(import_bundle(&refused, &bundle, &[]).is_err());
        assert!(!refused.join(SCENES_FILE).exists());
        let _ = std::fs::remove_dir_all(&refused);
    }

    /// Should-fix 3 (review 323): an export never carries the in-memory default. `lights.json` or
    /// `scenes.json` that could not be read is left out of the bundle, and the scenes the store
    /// holds only in memory are not exported either: the file is on disk, the bundle names the
    /// real one or none.
    #[test]
    fn the_export_omits_a_file_the_store_could_not_read() {
        let mut lights = crate::scenes::empty_lights();
        crate::scenes::sync_lights(&mut lights, &[bundle_board()]);
        let scenes = crate::scenes::default_scenes(&lights);

        // scenes.json exists but cannot be read: the scenes stay out of the bundle, and the
        // real lights go in. A default scene would replace the target's scenes on import.
        let dir = temp_home("export-scenes-blocked");
        write_json(&dir.join(LIGHTS_FILE), &lights).unwrap();
        std::fs::create_dir_all(dir.join(SCENES_FILE)).unwrap();
        let store = Store::load_from(&dir);
        assert!(store.scenes_blocked, "the store holds the file as blocked");
        let bundle = export_bundle(&dir, canvas_proto::config::FansFile::default());
        assert_eq!(bundle.scenes, None, "a blocked scenes file is not exported as a made-up default");
        assert_eq!(bundle.lights, Some(lights.clone()), "the real lights are exported");
        let _ = std::fs::remove_dir_all(&dir);

        // lights.json exists but cannot be read: the lights stay out (the bundle's scenes are
        // rebuilt from the importing machine's devices), and the real scenes go in.
        let dir = temp_home("export-lights-blocked");
        write_json(&dir.join(SCENES_FILE), &scenes).unwrap();
        std::fs::create_dir_all(dir.join(LIGHTS_FILE)).unwrap();
        let store = Store::load_from(&dir);
        assert!(store.lights_blocked, "the store holds the file as blocked");
        let bundle = export_bundle(&dir, canvas_proto::config::FansFile::default());
        assert_eq!(bundle.lights, None, "a blocked lights file is not exported as an empty one");
        assert_eq!(bundle.scenes, Some(scenes.clone()), "the real scenes are exported");

        // While the migration is pending, the lights on disk are what the store holds, and no
        // scenes exist yet: the bundle carries the lights and no scenes, so the import migrates
        // its layouts with them held.
        let dir = temp_home("export-pending");
        write_json(&dir.join(LAYOUTS_FILE), &default_layouts()).unwrap();
        write_json(&dir.join(LIGHTS_FILE), &lights).unwrap();
        let store = Store::load_from(&dir);
        assert!(store.scenes_pending.is_some(), "the migration is held");
        let bundle = export_bundle(&dir, canvas_proto::config::FansFile::default());
        assert_eq!(bundle.lights, Some(lights), "the lights.json held on disk is exported");
        assert_eq!(bundle.scenes, None, "there is no scenes.json to export");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Verify round (review 323): a scenes file that is there but does not parse is one the load
    /// could not move aside; the store holds it as blocked, so the import refuses it too.
    /// #909 A-199: a bundle with neither lights nor scenes (an export from a machine where both
    /// files could not be read) leaves this machine's lights and scenes alone instead of writing
    /// an empty lights file and a default scene over them.
    #[test]
    fn an_import_with_no_lights_or_scenes_leaves_this_machines_files_alone() {
        let dir = temp_home("import-no-hardware");
        let mut lights = crate::scenes::empty_lights();
        crate::scenes::sync_lights(&mut lights, &[bundle_board()]);
        let mut scenes = crate::scenes::default_scenes(&lights);
        scenes.scenes[0].name = "Mine".into();
        write_json(&dir.join(LIGHTS_FILE), &lights).unwrap();
        write_json(&dir.join(SCENES_FILE), &scenes).unwrap();
        let lights_before = std::fs::read(dir.join(LIGHTS_FILE)).unwrap();
        let scenes_before = std::fs::read(dir.join(SCENES_FILE)).unwrap();

        let bundle = ExportBundle {
            schema_version: EXPORT_SCHEMA,
            exported_at: "2026-11-05T00:00:00Z".into(),
            app_version: "0.24.0".into(),
            settings: Settings { brightness: 7, ..Settings::default() },
            layouts: LayoutsFile { schema_version: LAYOUTS_SCHEMA, active: String::new(), layouts: Vec::new() },
            zones: ZonesFile { schema_version: ZONES_SCHEMA, sizes: BTreeMap::new(), extra: Default::default() },
            effects: EffectsFile { schema_version: EFFECTS_SCHEMA, ..Default::default() },
            fans: canvas_proto::config::FansFile::default(),
            displays: Vec::new(),
            stacks: Vec::new(),
            patterns: Vec::new(),
            lights: None,
            scenes: None,
        };
        import_bundle(&dir, &bundle, &[bundle_board()]).unwrap();
        assert_eq!(std::fs::read(dir.join(LIGHTS_FILE)).unwrap(), lights_before, "lights.json is left alone");
        assert_eq!(std::fs::read(dir.join(SCENES_FILE)).unwrap(), scenes_before, "scenes.json is left alone");
        assert_eq!(Store::load_from(&dir).config.settings.brightness, 7, "the rest imported");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_import_refuses_a_scenes_file_that_does_not_parse() {
        for name in [SCENES_FILE, LIGHTS_FILE] {
            let dir = temp_home("unparsed-import");
            std::fs::write(dir.join(name), b"{ not json").unwrap();
            let bundle = bundle_of(default_layouts(), None, None);
            let err = import_bundle(&dir, &bundle, &[bundle_board()]).expect_err("the import is refused");
            assert!(err.to_string().contains(name), "the refusal names {name}: {err}");
            assert_eq!(std::fs::read(dir.join(name)).unwrap(), b"{ not json", "the file is untouched");
            assert!(!dir.join(LAYOUTS_FILE).exists(), "nothing was written before the refusal");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// r969-980 point 1: an empty or byte-order-mark-only lights.json or scenes.json is not
    /// damaged, so a config import replaces it as it did when main moved it aside first.
    #[test]
    fn an_empty_or_bom_only_lights_or_scenes_file_does_not_block_an_import() {
        let bom = [0xEFu8, 0xBB, 0xBF];
        for name in [SCENES_FILE, LIGHTS_FILE] {
            let cases: [(&str, &[u8]); 3] =
                [("empty", b""), ("bom", &bom), ("blank", b" \t\r\n  \n")];
            for (tag, bytes) in cases {
                let dir = temp_home(&format!("import-{tag}-{name}"));
                std::fs::write(dir.join(name), bytes).unwrap();
                let bundle = bundle_of(default_layouts(), None, None);
                import_bundle(&dir, &bundle, &[bundle_board()])
                    .unwrap_or_else(|e| panic!("{name} ({tag}) blocks the import: {e}"));
                let store = Store::load_from(&dir);
                assert!(
                    !store.lights_blocked && !store.scenes_blocked,
                    "{name} ({tag}): the import wrote files the store can read"
                );
                assert_ne!(
                    std::fs::read(dir.join(name)).unwrap(),
                    bytes,
                    "{name} ({tag}) is replaced by the import"
                );
                let _ = std::fs::remove_dir_all(&dir);
            }
        }
    }

    /// Verify round (review 323): with no lights.json the store holds an empty default; the export
    /// leaves it out instead of carrying an empty lights file over the target's real one.
    #[test]
    fn the_export_never_carries_the_empty_default_lights() {
        let dir = temp_home("export-no-lights-file");
        std::fs::create_dir_all(dir.join(SCENES_FILE)).unwrap();
        let store = Store::load_from(&dir);
        assert!(store.lights.lights.is_empty() && !store.lights_blocked, "the default, not a blocked file");
        let bundle = export_bundle(&dir, canvas_proto::config::FansFile::default());
        assert_eq!(bundle.lights, None, "an empty default is not exported");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Verify round (review 323): a bundle whose scenes name a light neither the bundle nor this
    /// machine has is refused with the light named, never imported with the member dropped.
    #[test]
    fn an_import_that_would_drop_a_member_is_refused_and_names_it() {
        use canvas_proto::scene::Scene;
        let scenes = ScenesFile {
            schema_version: SCENES_SCHEMA,
            active: "s".into(),
            scenes: vec![Scene {
                id: "s".into(),
                name: "S".into(),
                rev: 1,
                groups: vec![bundle_group("a", &["openrgb:board#z0", "openrgb:board#z0p2"])],
                extra: Default::default(),
            }],
            extra: Default::default(),
        };
        let bundle = bundle_of(default_layouts(), None, Some(scenes));
        let dir = temp_home("drop-member");
        let err = import_bundle(&dir, &bundle, &[bundle_board()]).expect_err("refused");
        assert!(err.to_string().contains("openrgb:board#z0p2"), "the lost light is named: {err}");
        assert!(!dir.join(SCENES_FILE).exists(), "nothing was written");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Review of #337: an import writes what it migrated. With no device list in hand the
    /// arrangements it guesses are the ones that stay (a matrix zone is a Strip here), and a
    /// restart right after loads them. It used to remove `scenes.json` and leave the migration to
    /// the next start, which read this machine's own `layouts.json` and dropped the bundle's
    /// layouts entirely.
    #[test]
    fn a_0_13_import_with_no_devices_writes_the_scenes_and_a_restart_keeps_them() {
        use canvas_proto::scene::Arrangement;

        let layouts = LayoutsFile {
            schema_version: LAYOUTS_SCHEMA,
            active: "a".into(),
            layouts: vec![bundle_layout("a", "Gaming", vec![bundle_placed("openrgb:kb", 0)])],
        };
        let dir = temp_home("import-no-devices");
        // The machine's own old layouts: what the next start used to migrate from.
        let mine = LayoutsFile {
            schema_version: LAYOUTS_SCHEMA,
            active: "mine".into(),
            layouts: vec![bundle_layout("mine", "Mine", vec![bundle_placed("openrgb:board", 0)])],
        };
        write_json(&dir.join(LAYOUTS_FILE), &mine).unwrap();
        let mine_bytes = std::fs::read(dir.join(LAYOUTS_FILE)).unwrap();

        import_bundle(&dir, &bundle_of(layouts, None, None), &[]).unwrap();

        let scenes = read_scenes(&dir);
        assert_eq!(scenes.scenes.len(), 1);
        assert_eq!(scenes.scenes[0].name, "Gaming", "the bundle's layout is the scene the import wrote");
        let lights = read_lights(&dir);
        let kb = lights.lights.iter().find(|l| l.id == "openrgb:kb#z0").expect("the placed zone is a light");
        assert_eq!(kb.arrangement, Arrangement::Strip, "with no devices, a matrix zone is the guess it keeps");
        assert!(!lights.lights.iter().any(|l| l.id.starts_with("openrgb:board")), "the machine's own layouts are not the source");
        assert_eq!(std::fs::read(dir.join(LAYOUTS_FILE)).unwrap(), mine_bytes, "layouts.json is not written");

        // A restart: the scenes on disk are the import's, and nothing waits for a list.
        let store = Store::load_from(&dir);
        assert_eq!(store.scenes, scenes, "a restart right after the import keeps the imported scenes");
        assert!(store.scenes_pending.is_none(), "nothing is held");
        assert!(!store.scenes_blocked);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A 0.13 bundle naming `poison` is migrated as it comes in (`migrate_poison` runs on the
    /// bundle's layouts before the scenes are made): the scenes it writes play `html:poison`.
    #[test]
    fn a_0_13_import_renames_poison_in_the_scenes_it_writes() {
        use canvas_proto::scene::Plays;

        let mut layout = bundle_layout("a", "Gaming", vec![bundle_placed("openrgb:board", 0)]);
        layout.effect = Some(canvas_proto::layout::ActiveEffect {
            id: crate::migration::LEGACY_POISON_ID.into(),
            props: Default::default(),
        });
        let layouts = LayoutsFile { schema_version: LAYOUTS_SCHEMA, active: "a".into(), layouts: vec![layout] };
        let dir = temp_home("import-poison");
        import_bundle(&dir, &bundle_of(layouts, None, None), &[bundle_board()]).unwrap();

        let scenes = read_scenes(&dir);
        match &scenes.scenes[0].groups[0].plays {
            Plays::Effect { effect, .. } => assert_eq!(effect, "html:poison", "the id the daemon uses today"),
            other => panic!("the scene plays the migrated effect: {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Nit (review 323): a 0.13 import over an existing `scenes.json` replaces the owner's scenes,
    /// as it replaces the layouts they were migrated from. The pre-import snapshot holds the old
    /// ones.
    #[test]
    fn a_0_13_import_replaces_the_existing_scenes() {
        use canvas_proto::scene::Scene;

        let dir = temp_home("replace-scenes");
        let mut lights = crate::scenes::empty_lights();
        crate::scenes::sync_lights(&mut lights, &[bundle_board()]);
        let mine = ScenesFile {
            schema_version: SCENES_SCHEMA,
            active: "mine".into(),
            scenes: vec![Scene {
                id: "mine".into(),
                name: "Mine".into(),
                rev: 5,
                groups: vec![bundle_group("g", &["openrgb:board#z0"])],
                extra: Default::default(),
            }],
            extra: Default::default(),
        };
        write_json(&dir.join(LIGHTS_FILE), &lights).unwrap();
        write_json(&dir.join(SCENES_FILE), &mine).unwrap();

        let layouts = LayoutsFile {
            schema_version: LAYOUTS_SCHEMA,
            active: "a".into(),
            layouts: vec![bundle_layout("a", "Imported", vec![bundle_placed("openrgb:board", 1)])],
        };
        import_bundle(&dir, &bundle_of(layouts, None, None), &[bundle_board()]).unwrap();

        let scenes = read_scenes(&dir);
        assert_eq!(scenes.scenes.len(), 1);
        assert_eq!(scenes.scenes[0].name, "Imported", "the bundle's layout is the scene now");
        assert_eq!(scenes.active, "a", "and it is the active one");
        // The layout's zone is a light, and the old scene file is not what the store loads next.
        let lights = read_lights(&dir);
        assert!(lights.lights.iter().any(|l| l.id == "openrgb:board#z1"), "the layout's light is added");
        let loaded = Store::load_from(&dir);
        assert_eq!(loaded.scenes, scenes, "no migration is held: the scenes are on disk");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A `lights.json` and `scenes.json` that hold the app's own leftover of a device the
    /// daemon never drives, with the scene naming it (#393).
    ///
    /// The bytes of both files are returned, so a test can say the file is byte for byte what
    /// it was. `change` touches the leftover, for the test of a light the owner has changed.
    fn owner_files_with_a_leftover(
        tag: &str,
        change: impl FnOnce(&mut Light),
    ) -> (PathBuf, String, Vec<u8>, Vec<u8>, Vec<String>) {
        const RAW: &str = "openrgb:HID: hid#VID_3151&PID_4015&MI_02#7&abc";
        let dir = temp_home(tag);
        let mut lights = crate::scenes::empty_lights();
        crate::scenes::sync_lights(&mut lights, &[bundle_board()]);
        let orphan = crate::scenes::tests::device(RAW, 1, vec![crate::scenes::tests::zone(0, canvas_proto::device::ZoneKind::Linear, 4)]);
        // `sync_lights` skips it now, so the old file is made by hand.
        let mut orphan_light = lights.lights[0].clone();
        orphan_light.id = canvas_proto::scene::zone_light_id(&orphan.id, 0);
        orphan_light.device_id = orphan.id.clone();
        change(&mut orphan_light);
        lights.lights.push(orphan_light.clone());
        let mut scenes = crate::scenes::default_scenes(&lights);
        // A second scene whose only group holds just the orphan: the group goes, the scene stays.
        let mut lone = crate::scenes::default_scene(&lights.lights[..1]);
        lone.id = "lone".into();
        lone.name = "Lone".into();
        lone.groups[0].members = vec![orphan_light.id.clone()];
        scenes.scenes.push(lone);
        write_json(&dir.join(LIGHTS_FILE), &lights).unwrap();
        write_json(&dir.join(SCENES_FILE), &scenes).unwrap();
        let kept: Vec<String> = lights.lights[..2].iter().map(|l| l.id.clone()).collect();
        let lights_bytes = std::fs::read(dir.join(LIGHTS_FILE)).unwrap();
        let scenes_bytes = std::fs::read(dir.join(SCENES_FILE)).unwrap();
        (dir, orphan_light.id, lights_bytes, scenes_bytes, kept)
    }

    /// The snapshot folders in the home's backups folder.
    fn snapshot_folders(home: &Path) -> Vec<PathBuf> {
        let backups = paths::backups_dir_in(home);
        std::fs::read_dir(&backups)
            .map(|entries| {
                entries
                    .filter_map(|e| e.ok())
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect()
            })
            .unwrap_or_default()
    }

    /// A `lights.json` and `scenes.json` holding the light of a device the daemon never drives
    /// (#393) load without it, keep the group's other members, and save the cleaned `lights.json`.
    #[test]
    fn a_light_on_a_device_the_daemon_never_drives_is_removed_at_start() {
        const RAW: &str = "openrgb:HID: hid#VID_3151&PID_4015&MI_02#7&abc";
        let dir = temp_home("orphan-light");
        let mut lights = crate::scenes::empty_lights();
        crate::scenes::sync_lights(&mut lights, &[bundle_board()]);
        let orphan = crate::scenes::tests::device(RAW, 1, vec![crate::scenes::tests::zone(0, canvas_proto::device::ZoneKind::Linear, 4)]);
        // `sync_lights` skips it now, so the old file is made by hand.
        let mut orphan_light = lights.lights[0].clone();
        orphan_light.id = canvas_proto::scene::zone_light_id(&orphan.id, 0);
        orphan_light.device_id = orphan.id.clone();
        lights.lights.push(orphan_light.clone());
        let mut scenes = crate::scenes::default_scenes(&lights);
        // A second scene whose only group holds just the orphan: the group goes, the scene stays.
        let mut lone = crate::scenes::default_scene(&lights.lights[..1]);
        lone.id = "lone".into();
        lone.name = "Lone".into();
        lone.groups[0].members = vec![orphan_light.id.clone()];
        scenes.scenes.push(lone);
        let kept: Vec<String> = lights.lights[..2].iter().map(|l| l.id.clone()).collect();
        assert!(scenes.scenes[0].groups[0].members.contains(&orphan_light.id));
        write_json(&dir.join(LIGHTS_FILE), &lights).unwrap();
        write_json(&dir.join(SCENES_FILE), &scenes).unwrap();

        let store = Store::load_from(&dir);

        let ids: Vec<&str> = store.lights.lights.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(ids, kept.iter().map(String::as_str).collect::<Vec<_>>(), "only the orphan left");
        let everything = &store.scenes.scenes[0].groups[0];
        assert_eq!(everything.members, kept, "the group keeps its other members");
        let lone = store.scenes.scenes.iter().find(|s| s.id == "lone").expect("the scene stays");
        assert!(lone.groups.is_empty(), "a group left empty follows the repair rule");
        let on_disk: LightsFile = serde_json::from_slice(&std::fs::read(dir.join(LIGHTS_FILE)).unwrap()).unwrap();
        assert_eq!(on_disk.lights.len(), 2, "lights.json was saved without the orphan");
        // The owner's file is kept: the snapshot holds the lights.json as it was (#393).
        let snapshots = snapshot_folders(&dir);
        assert_eq!(snapshots.len(), 1, "one snapshot folder: {snapshots:?}");
        let saved: LightsFile =
            serde_json::from_slice(&std::fs::read(snapshots[0].join(LIGHTS_FILE)).unwrap()).unwrap();
        assert_eq!(saved.lights.len(), 3, "the snapshot holds the lights as they were");
        // The snapshot holds the scenes as they were too: the scene still names the light that
        // is about to go, so the member id is in the owner's copy (#393).
        let saved_scenes: ScenesFile =
            serde_json::from_slice(&std::fs::read(snapshots[0].join(SCENES_FILE)).unwrap()).unwrap();
        let members: Vec<&str> = saved_scenes
            .scenes
            .iter()
            .flat_map(|s| s.groups.iter())
            .flat_map(|g| g.members.iter().map(String::as_str))
            .collect();
        assert!(members.contains(&orphan_light.id.as_str()), "the snapshot holds the scene that named the light: {members:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A snapshot that cannot be taken stops everything: both files stay byte for byte, and the
    /// lights stay in memory (#393).
    ///
    /// The removal deletes from the owner's `lights.json`, so without a copy of it nothing may
    /// be taken away.
    #[test]
    fn a_snapshot_that_cannot_be_taken_leaves_both_files_as_they_are() {
        let (dir, orphan_id, lights_before, scenes_before, _kept) =
            owner_files_with_a_leftover("orphan-no-snapshot", |_| {});
        // A plain file where the backups folder must be: the snapshot cannot be made.
        std::fs::write(paths::backups_dir_in(&dir), b"not a folder").unwrap();

        let store = Store::load_from(&dir);

        assert_eq!(
            std::fs::read(dir.join(LIGHTS_FILE)).unwrap(),
            lights_before,
            "lights.json is byte for byte what it was"
        );
        assert_eq!(
            std::fs::read(dir.join(SCENES_FILE)).unwrap(),
            scenes_before,
            "scenes.json is byte for byte what it was"
        );
        assert!(
            store.lights.lights.iter().any(|l| l.id == orphan_id),
            "the lights are kept in memory"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// With no `scenes.json` the cleaned lights are written later, by the first device list. The
    /// leftover still goes only with a snapshot: when none can be taken it stays in memory, so
    /// that later write keeps it, and the file is not touched at load (#393).
    #[test]
    fn with_no_scenes_file_a_leftover_goes_only_with_a_snapshot() {
        let (dir, orphan_id, lights_before, _scenes_before, _kept) =
            owner_files_with_a_leftover("orphan-no-scenes-no-snapshot", |_| {});
        std::fs::remove_file(dir.join(SCENES_FILE)).unwrap();
        std::fs::write(paths::backups_dir_in(&dir), b"not a folder").unwrap();

        let store = Store::load_from(&dir);

        assert_eq!(
            std::fs::read(dir.join(LIGHTS_FILE)).unwrap(),
            lights_before,
            "lights.json is byte for byte what it was"
        );
        assert!(
            store.lights.lights.iter().any(|l| l.id == orphan_id),
            "with no snapshot the leftover is kept in memory"
        );
        let _ = std::fs::remove_dir_all(&dir);

        // With a backups folder that works, the copy exists before anything is written.
        let (dir, orphan_id, lights_before, _scenes_before, _kept) =
            owner_files_with_a_leftover("orphan-no-scenes-snapshot", |_| {});
        std::fs::remove_file(dir.join(SCENES_FILE)).unwrap();

        let store = Store::load_from(&dir);

        assert!(
            !store.lights.lights.iter().any(|l| l.id == orphan_id),
            "with a snapshot the leftover is gone from memory"
        );
        let copies: Vec<_> = std::fs::read_dir(paths::backups_dir_in(&dir))
            .expect("the backups folder exists")
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains("before-removing-leftover-lights"))
            .collect();
        assert_eq!(copies.len(), 1, "one snapshot was taken");
        assert_eq!(
            std::fs::read(copies[0].path().join(LIGHTS_FILE)).unwrap(),
            lights_before,
            "the snapshot holds the owner's lights.json"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A light the owner has changed is the owner's, not the app's leftover: it stays, and
    /// neither file is rewritten (#393).
    ///
    /// Every owner field, one at a time: the rename, a slice, a kind, the direction, another
    /// arrangement, a copy count and a first LED. A light that carries any of them is the owner's.
    #[test]
    fn a_light_the_owner_touched_is_kept_and_no_file_is_rewritten() {
        type Touch = Box<dyn Fn(&mut Light)>;
        let cases: Vec<(&str, Touch)> = vec![
            ("name", Box::new(|l: &mut Light| l.name = Some("My keyboard".into()))),
            (
                "leds",
                Box::new(|l: &mut Light| l.leds = Some(canvas_proto::layout::LedSlice { start: 0, count: 4, extra: Default::default() })),
            ),
            (
                "kind",
                Box::new(|l: &mut Light| l.kind = Some(canvas_proto::scene::ChainPartKind::Strip)),
            ),
            ("reversed", Box::new(|l: &mut Light| l.reversed = true)),
            ("arrangement", Box::new(|l: &mut Light| l.arrangement = Arrangement::Ring)),
            ("copies", Box::new(|l: &mut Light| l.copies = Some(2))),
            ("first_led", Box::new(|l: &mut Light| l.first_led = Some(3))),
        ];
        for (what, change) in cases {
            let (dir, orphan_id, lights_before, scenes_before, _kept) =
                owner_files_with_a_leftover(&format!("orphan-touched-{what}"), change);

            let store = Store::load_from(&dir);

            assert!(
                store.lights.lights.iter().any(|l| l.id == orphan_id),
                "the light the owner changed ({what}) is kept"
            );
            assert_eq!(
                std::fs::read(dir.join(LIGHTS_FILE)).unwrap(),
                lights_before,
                "lights.json is not rewritten ({what})"
            );
            assert_eq!(
                std::fs::read(dir.join(SCENES_FILE)).unwrap(),
                scenes_before,
                "scenes.json is not rewritten ({what})"
            );
            assert!(snapshot_folders(&dir).is_empty(), "no snapshot is taken ({what})");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// A second start with nothing left to remove takes no snapshot and writes nothing (#393).
    #[test]
    fn a_second_start_with_nothing_to_remove_takes_no_snapshot_and_writes_nothing() {
        let (dir, orphan_id, _lights_before, _scenes_before, _kept) =
            owner_files_with_a_leftover("orphan-second-start", |_| {});

        let first = Store::load_from(&dir);
        assert!(first.lights.lights.iter().all(|l| l.id != orphan_id), "the first start took the leftover away");
        let lights_after_first = std::fs::read(dir.join(LIGHTS_FILE)).unwrap();
        let scenes_after_first = std::fs::read(dir.join(SCENES_FILE)).unwrap();
        assert_eq!(snapshot_folders(&dir).len(), 1, "the first start took one snapshot");

        let second = Store::load_from(&dir);

        assert_eq!(snapshot_folders(&dir).len(), 1, "the second start takes no snapshot");
        assert_eq!(
            std::fs::read(dir.join(LIGHTS_FILE)).unwrap(),
            lights_after_first,
            "lights.json is not written again"
        );
        assert_eq!(
            std::fs::read(dir.join(SCENES_FILE)).unwrap(),
            scenes_after_first,
            "scenes.json is not written again"
        );
        assert_eq!(second.lights.lights.len(), first.lights.lights.len(), "the lights are the same");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A guard: an entry of the owner's own on a device the daemon never drives is left alone.
    ///
    /// Only the app's own leftover (the zone light id the app generates) is the app's to remove
    /// (#393). This one passes before the fix as well: nothing removed lights then.
    #[test]
    fn a_hand_made_entry_on_a_device_the_daemon_never_drives_is_left_alone() {
        const RAW: &str = "openrgb:HID: hid#VID_3151&PID_4015&MI_02#7&abc";
        let dir = temp_home("orphan-own");
        let mut lights = crate::scenes::empty_lights();
        crate::scenes::sync_lights(&mut lights, &[bundle_board()]);
        let orphan = crate::scenes::tests::device(RAW, 1, vec![crate::scenes::tests::zone(0, canvas_proto::device::ZoneKind::Linear, 4)]);
        // An entry with an id the app did not generate: the owner's own.
        let mut own = lights.lights[0].clone();
        own.id = "my own entry".into();
        own.device_id = orphan.id.clone();
        lights.lights.push(own.clone());
        write_json(&dir.join(LIGHTS_FILE), &lights).unwrap();

        let store = Store::load_from(&dir);

        let ids: Vec<&str> = store.lights.lights.iter().map(|l| l.id.as_str()).collect();
        assert!(ids.contains(&own.id.as_str()), "the owner's entry is kept: {ids:?}");
        let on_disk: LightsFile = serde_json::from_slice(&std::fs::read(dir.join(LIGHTS_FILE)).unwrap()).unwrap();
        assert_eq!(on_disk.lights.len(), 3, "lights.json still holds the owner's entry");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A guard: an unreadable `scenes.json` is left alone, and then `lights.json` is not
    /// rewritten either: the orphan member id is still in the owner's file (#393).
    ///
    /// This one passes before the fix as well: nothing removed lights then.
    #[test]
    fn an_unreadable_scenes_json_leaves_the_orphan_member_id_alone() {
        const RAW: &str = "openrgb:HID: hid#VID_3151&PID_4015&MI_02#7&abc";
        let dir = temp_home("orphan-scenes");
        let mut lights = crate::scenes::empty_lights();
        crate::scenes::sync_lights(&mut lights, &[bundle_board()]);
        let orphan = crate::scenes::tests::device(RAW, 1, vec![crate::scenes::tests::zone(0, canvas_proto::device::ZoneKind::Linear, 4)]);
        let mut orphan_light = lights.lights[0].clone();
        orphan_light.id = canvas_proto::scene::zone_light_id(&orphan.id, 0);
        orphan_light.device_id = orphan.id.clone();
        lights.lights.push(orphan_light.clone());
        let scenes = crate::scenes::default_scenes(&lights);
        assert!(scenes.scenes[0].groups[0].members.contains(&orphan_light.id));
        write_json(&dir.join(LIGHTS_FILE), &lights).unwrap();
        // A `scenes.json` that cannot be read: a directory where the file should be.
        std::fs::create_dir_all(dir.join(SCENES_FILE)).unwrap();

        let store = Store::load_from(&dir);

        assert!(store.scenes_blocked, "the unreadable scenes file blocks the scenes");
        // The orphan is out of the lights the app shows, but the owner's file is untouched.
        let on_disk: LightsFile = serde_json::from_slice(&std::fs::read(dir.join(LIGHTS_FILE)).unwrap()).unwrap();
        assert_eq!(on_disk.lights.len(), 3, "lights.json was not rewritten: the orphan is still in it");
        assert!(
            dir.join(SCENES_FILE).is_dir(),
            "the unreadable scenes file was left exactly as it is"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Holds `path` open with every share mode off, so any other open of it fails on Windows.
    #[cfg(windows)]
    fn hold_exclusively(path: &Path) -> std::fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(path)
            .expect("the file is held")
    }

    /// #626: a store file that exists but cannot be read is not treated as missing. The store
    /// holds it as blocked, the save refuses naming it, and its bytes are unchanged.
    #[cfg(windows)]
    #[test]
    fn an_unreadable_file_is_left_alone_and_its_save_refuses() {
        let dir = temp_home("unreadable-store");
        write_toml(&dir.join(CONFIG_FILE), &ConfigFile::default()).unwrap();
        write_json(&dir.join(ZONES_FILE), &Store::default().zones).unwrap();
        write_json(&dir.join(EFFECTS_FILE), &Store::default().effects).unwrap();
        write_json(&dir.join(DISPLAYS_FILE), &DisplaysFile::default()).unwrap();
        write_json(&dir.join(PERIPHERALS_FILE), &PeripheralsFile::default()).unwrap();

        for name in [CONFIG_FILE, ZONES_FILE, EFFECTS_FILE, DISPLAYS_FILE, PERIPHERALS_FILE] {
            let path = dir.join(name);
            let before = std::fs::read(&path).unwrap();
            let held = hold_exclusively(&path);

            let store = Store::load_from(&dir);
            assert!(store.blocked.contains(name), "{name} is held as blocked");

            let saved = match name {
                CONFIG_FILE => store.save_config(),
                ZONES_FILE => store.save_zones(),
                EFFECTS_FILE => store.save_effects(),
                DISPLAYS_FILE => store.save_displays(),
                _ => store.save_peripherals(),
            };
            let error = saved.expect_err("the save refuses an unreadable file");
            assert!(error.to_string().contains(name), "the refusal names {name}: {error}");

            drop(held);
            assert_eq!(
                std::fs::read(&path).unwrap(),
                before,
                "{name} is byte for byte what it was"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #909 A-198: a snapshot needs only the files the action writes, and the startup snapshot is
    /// best effort: a locked file the action never touches is skipped and recorded, not a refusal.
    #[cfg(windows)]
    #[test]
    fn a_snapshot_needs_only_the_files_the_action_writes_and_startup_is_best_effort() {
        let dir = temp_home("snapshot-needed");
        std::fs::write(dir.join(LIGHTS_FILE), br#"{"schema_version":1,"lights":[]}"#).unwrap();
        std::fs::write(dir.join(SCENES_FILE), br#"{"schema_version":1,"active":"s","scenes":[]}"#).unwrap();
        std::fs::write(dir.join("layouts.json"), br#"{"schema_version":1}"#).unwrap();
        let layouts = hold_exclusively(&dir.join("layouts.json"));

        let snap = snapshot_required(&dir, "before-removing-a-light", &[LIGHTS_FILE, SCENES_FILE])
            .expect("a locked layouts.json is not needed by a light delete");
        assert!(snap.join(LIGHTS_FILE).exists());
        assert!(snap.join(SCENES_FILE).exists());
        assert!(!snap.join("layouts.json").exists());
        let skips: BTreeMap<String, String> =
            serde_json::from_slice(&std::fs::read(snap.join(SNAPSHOT_SKIPS_FILE)).unwrap()).unwrap();
        assert!(skips.contains_key("layouts.json"), "{skips:?}");

        let startup = snapshot(&dir, "startup").expect("the startup snapshot is best effort");
        assert!(startup.join(LIGHTS_FILE).exists());
        assert!(!startup.join("layouts.json").exists(), "the locked file is skipped");
        let skips: BTreeMap<String, String> =
            serde_json::from_slice(&std::fs::read(startup.join(SNAPSHOT_SKIPS_FILE)).unwrap()).unwrap();
        assert!(skips.contains_key("layouts.json"), "{skips:?}");
        drop(layouts);

        // A file the action does write is required: when it cannot be read, the snapshot fails and
        // leaves no folder behind.
        let lights = hold_exclusively(&dir.join(LIGHTS_FILE));
        let backups = paths::backups_dir_in(&dir);
        let before = std::fs::read_dir(&backups).unwrap().count();
        let refused = snapshot_required(&dir, "refused", &[LIGHTS_FILE, SCENES_FILE])
            .expect_err("a locked lights.json is required");
        assert!(refused.to_string().contains(LIGHTS_FILE), "{refused}");
        assert_eq!(std::fs::read_dir(&backups).unwrap().count(), before, "no folder is left behind");
        drop(lights);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #635: a daemon file over the size cap is never read. The store starts on the defaults,
    /// holds the file as blocked so its save refuses, leaves the file's bytes where they are, and
    /// the log names the file and the cap.
    ///
    /// The file is held with every share mode off while the store loads: a read would fail with
    /// a sharing violation. The refusal must instead name the cap, which is only possible when
    /// the length was checked before any read was attempted.
    #[cfg(windows)]
    #[test]
    fn an_oversized_config_file_is_not_read_and_its_save_refuses() {
        let dir = temp_home("oversized-config");
        let path = dir.join(CONFIG_FILE);
        // Sparse: the length is over the cap while almost no bytes are on disk.
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(crate::paths::MAX_CONFIG_BYTES + 1).unwrap();
        drop(file);
        let length = std::fs::metadata(&path).unwrap().len();

        let held = hold_exclusively(&path);
        // The read itself names the file and the cap...
        let refused = crate::paths::read_checked(&path).expect_err("a file over the cap is not read");
        let (store, logs) = crate::test_logs::captured(|| Store::load_from(&dir));
        drop(held);

        assert!(refused.to_string().contains(CONFIG_FILE), "the refusal names the file: {refused}");
        assert!(
            refused.to_string().contains(&crate::paths::MAX_CONFIG_BYTES.to_string()),
            "the refusal names the cap: {refused}"
        );
        assert!(store.blocked.contains(CONFIG_FILE), "the store holds the file as blocked");
        assert_eq!(store.config, ConfigFile::default(), "the store starts on the defaults");
        let saved = store.save_config().expect_err("the save refuses a file over the cap");
        assert!(saved.to_string().contains(CONFIG_FILE), "the save refusal names the file: {saved}");
        assert!(logs.contains(CONFIG_FILE), "the log names the file: {logs}");
        assert!(
            logs.contains(&crate::paths::MAX_CONFIG_BYTES.to_string()),
            "the log names the cap, so no read failed first: {logs}"
        );
        assert_eq!(
            std::fs::metadata(&path).unwrap().len(),
            length,
            "the file is left where it is, at the same length"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `sync_lights_from` makes no light for a device the daemon never drives either.
    #[test]
    fn sync_lights_from_skips_a_device_the_daemon_never_drives() {
        const RAW: &str = "openrgb:HID: hid#VID_3151&PID_4015&MI_02#7&abc";
        let dir = temp_home("orphan-sync");
        let mut store = Store::load_from(&dir);
        store.scenes_pending = None;
        let raw = crate::scenes::tests::device(RAW, 1, vec![crate::scenes::tests::zone(0, canvas_proto::device::ZoneKind::Linear, 4)]);
        let added = store.sync_lights_from(&[bundle_board(), raw]);
        assert_eq!(added, 2, "the board's two zones, not the raw copy");
        assert!(store.lights.lights.iter().all(|l| !l.id.to_lowercase().contains("vid_3151")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The five files `save_all` writes, in the order it writes them.
    const SAVE_ALL_SET: [&str; 5] =
        [CONFIG_FILE, ZONES_FILE, EFFECTS_FILE, DISPLAYS_FILE, PERIPHERALS_FILE];

    /// The bytes of `names` under `home`, captured before a write that may fail.
    fn bytes_of(home: &Path, names: &[&str]) -> Vec<(String, Vec<u8>)> {
        names
            .iter()
            .map(|name| {
                let bytes = std::fs::read(home.join(name))
                    .unwrap_or_else(|e| panic!("{name} should be on disk before the write: {e}"));
                ((*name).to_string(), bytes)
            })
            .collect()
    }

    /// Every file of a set still holds the bytes it had before the failed write.
    fn assert_all_old(home: &Path, before: &[(String, Vec<u8>)], context: &str) {
        for (name, bytes) in before {
            let now = std::fs::read(home.join(name))
                .unwrap_or_else(|e| panic!("{name} should still be on disk ({context}): {e}"));
            assert_eq!(&now, bytes, "{name} is still the old file after a failed write ({context})");
        }
    }

    /// The temp names a failed set write leaves in `home`; a set that cleans up after itself
    /// leaves none.
    fn set_temp_leftovers(home: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(home)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect();
        names.sort();
        names
    }

    /// A home whose five `save_all` files are on disk, with the store that wrote them.
    fn store_with_all_files_saved(tag: &str) -> (PathBuf, Store) {
        let dir = temp_home(tag);
        let store = Store::load_from(&dir);
        store.save_all().unwrap();
        (dir, store)
    }

    /// Changes every value `save_all` writes, so a file written from the new value is visibly new.
    fn make_every_saved_file_new(store: &mut Store) {
        store.config.settings.fps = 45;
        store
            .zones
            .sizes
            .insert("openrgb:board".into(), BTreeMap::from([(0u32, 30u32)]));
        store.effects.favorites.push("aurora".into());
        store.displays.displays.push(crate::displays::default_config(
            canvas_proto::DeviceId("openrgb:board".into()),
        ));
        store.peripherals.set(
            &canvas_proto::DeviceId("fake:pad".into()),
            canvas_proto::peripheral::PeripheralAccess { reads: true, writes: false, extra: Default::default() },
        );
    }

    /// #632: a save is one set. The third of the five files fails, and every file keeps its old
    /// bytes: no `config.toml` of the new save beside an old `effects.json`.
    #[test]
    fn a_save_that_fails_on_its_third_file_leaves_every_file_as_it_was() {
        let (dir, mut store) = store_with_all_files_saved("set-third");
        let before = bytes_of(&dir, &SAVE_ALL_SET);
        make_every_saved_file_new(&mut store);

        let gate = write_gate_in(&dir);
        gate.fail_write_of(dir.join(EFFECTS_FILE));
        let error = store.save_all().expect_err("the third file write fails");

        assert_all_old(&dir, &before, "the third file failed");
        let text = error.to_string();
        assert!(text.contains(EFFECTS_FILE), "the error names the file that failed: {text}");
        assert_eq!(set_temp_leftovers(&dir), Vec::<String>::new(), "no temp files are left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #632: the same set with the failure on its first file.
    #[test]
    fn a_save_that_fails_on_its_first_file_changes_nothing() {
        let (dir, mut store) = store_with_all_files_saved("set-first");
        let before = bytes_of(&dir, &SAVE_ALL_SET);
        make_every_saved_file_new(&mut store);

        let gate = write_gate_in(&dir);
        gate.fail_write_of(dir.join(CONFIG_FILE));
        let error = store.save_all().expect_err("the first file write fails");

        assert_all_old(&dir, &before, "the first file failed");
        let text = error.to_string();
        assert!(text.contains(CONFIG_FILE), "the error names the file that failed: {text}");
        assert_eq!(set_temp_leftovers(&dir), Vec::<String>::new(), "no temp files are left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #632: the same set with the failure on its last file.
    #[test]
    fn a_save_that_fails_on_its_last_file_changes_nothing() {
        let (dir, mut store) = store_with_all_files_saved("set-last");
        let before = bytes_of(&dir, &SAVE_ALL_SET);
        make_every_saved_file_new(&mut store);

        let gate = write_gate_in(&dir);
        gate.fail_write_of(dir.join(PERIPHERALS_FILE));
        let error = store.save_all().expect_err("the last file write fails");

        assert_all_old(&dir, &before, "the last file failed");
        let text = error.to_string();
        assert!(text.contains(PERIPHERALS_FILE), "the error names the file that failed: {text}");
        assert_eq!(set_temp_leftovers(&dir), Vec::<String>::new(), "no temp files are left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #632, phase two: every temp wrote, then the rename of `zones.json` fails. The file already
    /// renamed (`config.toml`) goes back to its old bytes, and the error says so.
    #[test]
    fn a_save_puts_every_file_back_when_a_rename_fails() {
        let (dir, mut store) = store_with_all_files_saved("set-rename");
        let before = bytes_of(&dir, &SAVE_ALL_SET);
        make_every_saved_file_new(&mut store);

        let gate = write_gate_in(&dir);
        gate.fail_rename_of(dir.join(ZONES_FILE));
        let error = store.save_all().expect_err("the second rename fails");

        let text = error.to_string();
        assert!(text.contains(ZONES_FILE), "the error names the rename that failed: {text}");
        assert!(
            text.contains("as it was") || text.contains("put back"),
            "the error says the files were put back: {text}"
        );
        assert_all_old(&dir, &before, "a rename failed");
        assert_eq!(set_temp_leftovers(&dir), Vec::<String>::new(), "no temp files are left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #632, the double fault: a rename fails, and putting the already renamed `config.toml`
    /// back fails too. Nothing is silently lost: the error names the failed rename and the file
    /// that still holds the new bytes.
    #[test]
    fn a_save_names_the_files_that_stay_new_when_putting_them_back_fails() {
        let (dir, mut store) = store_with_all_files_saved("set-rollback-fails");
        let before = bytes_of(&dir, &SAVE_ALL_SET);
        make_every_saved_file_new(&mut store);
        let new_config = toml::to_string_pretty(&store.config).unwrap().into_bytes();
        assert_ne!(new_config, before[0].1, "the test's config is a new one");

        let gate = write_gate_in(&dir);
        gate.fail_rename_of(dir.join(ZONES_FILE));
        // The five temp writes, then the rollback's write of `config.toml`.
        gate.fail_write_at(6);
        let error = store.save_all().expect_err("the rename fails and so does the rollback");

        let text = error.to_string();
        assert!(text.contains(ZONES_FILE), "the error names the rename that failed: {text}");
        assert!(text.contains(CONFIG_FILE), "the error names the file that stays new: {text}");
        assert_eq!(
            std::fs::read(dir.join(CONFIG_FILE)).unwrap(),
            new_config,
            "config.toml holds the new bytes, as the error says"
        );
        assert_all_old(&dir, &before[1..], "the files after the failed rename are old");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #632, review: a single-file save can land after a set renamed one file and before the set
    /// rolls back. The rollback must not put the old bytes over the newer save; it leaves the file
    /// alone and names it.
    #[test]
    fn a_rollback_leaves_a_file_another_save_changed_alone() {
        let (dir, mut store) = store_with_all_files_saved("set-changed-by-another-save");
        let before = bytes_of(&dir, &SAVE_ALL_SET);
        make_every_saved_file_new(&mut store);
        let newer = b"a newer save from another writer".to_vec();
        let config = dir.join(CONFIG_FILE);
        let newer_for_hook = newer.clone();
        let files = store.all_files().expect("the save's files");

        let gate = write_gate_in(&dir);
        gate.fail_rename_of(dir.join(EFFECTS_FILE));
        let error = write_set_with(&files, &mut |index| {
            // Stands in for another program writing `config.toml` after this set renamed it.
            if index == 0 {
                std::fs::write(&config, &newer_for_hook).expect("the newer save is written");
            }
        })
        .expect_err("the third rename fails");

        assert_eq!(
            std::fs::read(&config).expect("config.toml is still there"),
            newer,
            "the newer save is not overwritten by the rollback"
        );
        let text = error.to_string();
        assert!(text.contains(CONFIG_FILE), "the error names the file it left alone: {text}");
        assert!(
            text.contains("changed by another save, left as is"),
            "the error says why the file was left alone: {text}"
        );
        assert_all_old(&dir, &before[1..], "the other files are old");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #632, the first-run migration: `lights.json` and `scenes.json` are one set. A failure on
    /// `scenes.json` leaves no new `lights.json` beside it, and the migration stays pending.
    #[test]
    fn the_first_device_list_writes_lights_and_scenes_as_a_set() {
        let dir = temp_home("set-finish-scenes");
        let mut store = Store::load_from(&dir);
        assert!(store.scenes_pending.is_some(), "an empty home holds the first-run migration");

        let gate = write_gate_in(&dir);
        gate.fail_write_of(dir.join(SCENES_FILE));
        assert!(!store.finish_scenes(&[bundle_board()]), "the set did not land");

        assert!(!dir.join(LIGHTS_FILE).exists(), "lights.json is not left on disk alone");
        assert!(!dir.join(SCENES_FILE).exists(), "scenes.json did not land either");
        assert!(store.scenes_pending.is_some(), "the migration is still pending");
        assert_eq!(set_temp_leftovers(&dir), Vec::<String>::new(), "no temp files are left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #632, a chain commit: `scenes.json`, `lights.json` and `zones.json` are one set. A failure
    /// on `zones.json` leaves the other two old, even when the save that used to put them back
    /// would fail too.
    #[test]
    fn a_chain_plan_writes_scenes_lights_and_zones_as_a_set() {
        let dir = temp_home("set-chain-plan");
        {
            let mut seed = Store::load_from(&dir);
            assert!(seed.finish_scenes(&[bundle_board()]), "the home starts with the two files");
            seed.save_zones().unwrap();
        }
        let mut store = Store::load_from(&dir);
        let names = [SCENES_FILE, LIGHTS_FILE, ZONES_FILE];
        let before = bytes_of(&dir, &names);

        let mut plan = crate::chain_plan::CommitPlan {
            lights: store.lights.clone(),
            scenes: store.scenes.clone(),
            final_leds: 30,
        };
        plan.lights.lights[0].name = Some("Chain part".into());
        plan.scenes.scenes[0].name = "Chain scene".into();

        let device = canvas_proto::DeviceId("openrgb:board".into());
        let gate = write_gate_in(&dir);
        gate.fail_write_of(dir.join(ZONES_FILE));
        // The old rollback rewrote `scenes.json` after the zones failure; this fails it too.
        gate.fail_write_at(4);
        let error = store
            .apply_chain_plan(&plan, Some((&device, 0, 30)))
            .expect_err("the third file write fails");

        assert_all_old(&dir, &before, "the chain plan's set failed");
        let text = error.to_string();
        assert!(text.contains(ZONES_FILE), "the error names the file that failed: {text}");
        assert_eq!(set_temp_leftovers(&dir), Vec::<String>::new(), "no temp files are left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every file the config import writes, in the order the set writer takes them.
    const IMPORT_SET: [&str; 9] = [
        CONFIG_FILE,
        ZONES_FILE,
        EFFECTS_FILE,
        DISPLAYS_FILE,
        LIGHTS_FILE,
        SCENES_FILE,
        canvas_proto::stack::STACKS_FILE,
        canvas_proto::pattern::PATTERNS_FILE,
        FANS_LAST_FILE,
    ];

    /// A home with every file an import writes, and the store loaded from it.
    fn import_home(tag: &str) -> (PathBuf, Store) {
        let dir = temp_home(tag);
        let mut store = Store::load_from(&dir);
        assert!(store.finish_scenes(&[bundle_board()]), "the home starts with lights and scenes");
        store.save_all().unwrap();
        store.save_zones().unwrap();
        crate::stacks::write_file(
            &dir,
            &[canvas_proto::stack::Stack {
                id: "stack:Old".into(),
                rev: 0,
                layers: Vec::new(),
                extra: Default::default(),
            }],
        )
        .unwrap();
        // A valid patterns file with an extra field, so the empty file an import with no patterns
        // writes is visibly different.
        let old_patterns = canvas_proto::pattern::PatternsFile {
            schema_version: canvas_proto::pattern::PATTERNS_SCHEMA,
            patterns: Vec::new(),
            extra: serde_json::Map::from_iter([("note".to_string(), serde_json::json!("old"))]),
        };
        write_json(&dir.join(canvas_proto::pattern::PATTERNS_FILE), &old_patterns).unwrap();
        save_fans_last(&dir, &canvas_proto::config::FansFile::default(), false).unwrap();
        let store = Store::load_from(&dir);
        (dir, store)
    }

    /// A bundle whose every file differs from [`import_home`]'s, so a file that landed before a
    /// failure is visibly new.
    fn import_bundle_for_test() -> ExportBundle {
        let mut lights = crate::scenes::empty_lights();
        crate::scenes::sync_lights(&mut lights, &[bundle_board(), bundle_kb()]);
        let scenes = crate::scenes::default_scenes(&lights);
        let mut bundle = bundle_of(default_layouts(), Some(lights), Some(scenes));
        bundle.settings.fps = 45;
        bundle
            .zones
            .sizes
            .insert("openrgb:board".into(), BTreeMap::from([(0u32, 12u32)]));
        bundle.effects.favorites.push("aurora".into());
        bundle.displays.push(crate::displays::default_config(
            canvas_proto::DeviceId("openrgb:board".into()),
        ));
        bundle.stacks = vec![canvas_proto::stack::Stack {
            id: "stack:Imported".into(),
            rev: 0,
            layers: Vec::new(),
            extra: Default::default(),
        }];
        bundle
    }

    fn import_into(
        home: &Path,
        bundle: &ExportBundle,
    ) -> Result<(), ImportError> {
        import_bundle_with_saved(
            home,
            bundle,
            &[bundle_board(), bundle_kb()],
            None,
            None,
            &bundle.stacks,
            &bundle.patterns,
        )
    }

    /// The store's own files still equal a fresh load from disk: a failed import left memory and
    /// disk agreeing.
    fn assert_store_matches_disk(home: &Path, before: &Store) {
        let after = Store::load_from(home);
        assert_eq!(after.config, before.config, "config.toml and the store disagree");
        assert_eq!(after.lights, before.lights, "lights.json and the store disagree");
        assert_eq!(after.scenes, before.scenes, "scenes.json and the store disagree");
        assert_eq!(after.zones, before.zones, "zones.json and the store disagree");
        assert_eq!(after.effects, before.effects, "effects.json and the store disagree");
        assert_eq!(after.displays, before.displays, "displays.json and the store disagree");
        assert_eq!(after.peripherals, before.peripherals, "peripherals.json and the store disagree");
    }

    /// #681: the files the config import hands to `write_set` and `IMPORT_FILES`, the files its
    /// snapshot must capture, are the same nine: a file added to one list cannot drift from the
    /// other.
    #[test]
    fn the_import_set_and_import_files_name_the_same_files() {
        let dir = temp_home("import-names");
        let files = import_files(
            &dir,
            &ConfigFile::default(),
            &ZonesFile::default(),
            &EffectsFile::default(),
            &DisplaysFile::default(),
            &crate::scenes::empty_lights(),
            &ScenesFile {
                schema_version: SCENES_SCHEMA,
                active: String::new(),
                scenes: Vec::new(),
                extra: Default::default(),
            },
            &[],
            &[],
            &FansFile::default(),
        )
        .expect("the import's files");

        let mut written: Vec<String> = files.iter().map(|(path, _)| file_name(path)).collect();
        let mut declared: Vec<String> = IMPORT_FILES.iter().map(|name| name.to_string()).collect();
        written.sort();
        declared.sort();
        assert_eq!(written, declared, "the import writes exactly the files its snapshot captures");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #632: the config import is one set of nine files. A failure on the third leaves every one
    /// of them as it was, the error names the file, and a reload from disk equals the store.
    #[test]
    fn an_import_that_fails_on_its_third_file_leaves_every_file_as_it_was() {
        let (dir, before_store) = import_home("import-third");
        let before = bytes_of(&dir, &IMPORT_SET);
        let bundle = import_bundle_for_test();

        let gate = write_gate_in(&dir);
        gate.fail_write_of(dir.join(EFFECTS_FILE));
        let error = import_into(&dir, &bundle).expect_err("the third import file fails");

        assert_all_old(&dir, &before, "the third import file failed");
        let text = error.to_string();
        assert!(text.contains(EFFECTS_FILE), "the error names the file that failed: {text}");
        assert_eq!(set_temp_leftovers(&dir), Vec::<String>::new(), "no temp files are left behind");
        assert_store_matches_disk(&dir, &before_store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #632: the same import with the failure on its first file.
    #[test]
    fn an_import_that_fails_on_its_first_file_changes_nothing() {
        let (dir, _) = import_home("import-first");
        let before = bytes_of(&dir, &IMPORT_SET);
        let bundle = import_bundle_for_test();

        let gate = write_gate_in(&dir);
        gate.fail_write_of(dir.join(CONFIG_FILE));
        let error = import_into(&dir, &bundle).expect_err("the first import file fails");

        assert_all_old(&dir, &before, "the first import file failed");
        let text = error.to_string();
        assert!(text.contains(CONFIG_FILE), "the error names the file that failed: {text}");
        assert_eq!(set_temp_leftovers(&dir), Vec::<String>::new(), "no temp files are left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #632: a failure on the last file leaves the stacks and patterns old too: they are part of
    /// the same set, not writes after it.
    #[test]
    fn an_import_that_fails_on_its_last_file_leaves_the_stacks_and_patterns_old() {
        let (dir, _) = import_home("import-last");
        let before = bytes_of(&dir, &IMPORT_SET);
        let bundle = import_bundle_for_test();

        let gate = write_gate_in(&dir);
        gate.fail_write_of(dir.join(FANS_LAST_FILE));
        let error = import_into(&dir, &bundle).expect_err("the last import file fails");

        assert_all_old(&dir, &before, "the last import file failed");
        let text = error.to_string();
        assert!(text.contains(FANS_LAST_FILE), "the error names the file that failed: {text}");
        assert_eq!(set_temp_leftovers(&dir), Vec::<String>::new(), "no temp files are left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #632, phase two: a rename fails in the middle of the import, and the files already renamed
    /// go back to their old bytes.
    #[test]
    fn an_import_puts_every_file_back_when_a_rename_fails() {
        let (dir, _) = import_home("import-rename");
        let before = bytes_of(&dir, &IMPORT_SET);
        let bundle = import_bundle_for_test();

        let gate = write_gate_in(&dir);
        gate.fail_rename_of(dir.join(SCENES_FILE));
        let error = import_into(&dir, &bundle).expect_err("the import's second rename fails");

        assert_all_old(&dir, &before, "an import rename failed");
        let text = error.to_string();
        assert!(text.contains(SCENES_FILE), "the error names the rename that failed: {text}");
        assert!(
            text.contains("as it was") || text.contains("put back"),
            "the error says the files were put back: {text}"
        );
        assert_eq!(set_temp_leftovers(&dir), Vec::<String>::new(), "no temp files are left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #632: the pre-import snapshot is required. A snapshot that cannot be written refuses the
    /// import before any file changes, removes its partial folder, and says so.
    #[test]
    fn an_import_refuses_before_writing_when_the_snapshot_cannot_be_written() {
        let (dir, _) = import_home("import-snapshot");
        let before = bytes_of(&dir, &IMPORT_SET);
        let snapshots_before = snapshot_folders(&dir);
        let bundle = import_bundle_for_test();

        let gate = write_gate_in(&dir);
        gate.fail_next();
        let error = import_into(&dir, &bundle).expect_err("the snapshot write fails");

        assert_all_old(&dir, &before, "the snapshot failed");
        let text = error.to_string();
        assert!(
            text.contains("snapshot") && text.contains("nothing was imported"),
            "the error says the snapshot refused the import: {text}"
        );
        assert_eq!(
            snapshot_folders(&dir).len(),
            snapshots_before.len(),
            "the partial snapshot folder is removed"
        );
        assert_eq!(set_temp_leftovers(&dir), Vec::<String>::new(), "no temp files are left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #632 review: a file the import writes that cannot be snapshotted refuses before writing;
    /// the snapshot copies, the nine temps and the rollback of `config.toml` are the writes. When
    /// the rollback itself fails, the error names the failed rename and the file that stays new.
    #[test]
    fn an_import_names_the_files_that_stay_new_when_putting_them_back_fails() {
        let (dir, _) = import_home("import-rollback-fails");
        let before = bytes_of(&dir, &IMPORT_SET);
        let bundle = import_bundle_for_test();
        let keep = [
            CONFIG_FILE,
            LAYOUTS_FILE,
            ZONES_FILE,
            EFFECTS_FILE,
            LIGHTS_FILE,
            SCENES_FILE,
            canvas_proto::stack::STACKS_FILE,
            canvas_proto::pattern::PATTERNS_FILE,
            DISPLAYS_FILE,
            PERIPHERALS_FILE,
            FANS_LAST_FILE,
        ];
        let snapshot_writes = keep.iter().filter(|name| dir.join(name).exists()).count();

        let gate = write_gate_in(&dir);
        gate.fail_rename_of(dir.join(ZONES_FILE));
        // The snapshot copies, then the nine temp writes, then `config.toml`'s rollback.
        gate.fail_write_at(snapshot_writes + 10);
        let error = import_into(&dir, &bundle).expect_err("the rename fails and so does the rollback");

        let text = error.to_string();
        assert!(text.contains(ZONES_FILE), "the error names the rename that failed: {text}");
        assert!(text.contains(CONFIG_FILE), "the error names the file that stays new: {text}");
        assert!(text.contains("hold the new bytes"), "the error says the file is new: {text}");
        assert_ne!(
            std::fs::read(dir.join(CONFIG_FILE)).unwrap(),
            before[0].1,
            "config.toml holds the imported bytes, as the error says"
        );
        assert_all_old(&dir, &before[1..], "the files after the failed rename are old");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #632 review: two snapshots in the same second must not reuse or remove each other's folder.
    #[test]
    fn a_snapshot_at_the_same_second_uses_a_new_folder_and_leaves_the_first_alone() {
        let dir = temp_home("snapshot-same-second");
        std::fs::write(dir.join(CONFIG_FILE), b"old config").unwrap();

        let first = snapshot_at(&dir, "pre-import", "20260101T120000", &IMPORT_FILES).unwrap();
        std::fs::write(first.join(CONFIG_FILE), b"first snapshot").unwrap();
        let second = snapshot_at(&dir, "pre-import", "20260101T120000", &IMPORT_FILES).unwrap();

        assert_ne!(first, second, "the second snapshot is a folder of its own");
        assert_eq!(
            std::fs::read(first.join(CONFIG_FILE)).unwrap(),
            b"first snapshot",
            "the first folder is neither reused nor removed"
        );
        assert_eq!(
            std::fs::read(second.join(CONFIG_FILE)).unwrap(),
            b"old config",
            "the second folder holds its own copy"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1086: unchanged restarts reuse the latest startup backup instead of filling the folder.
    #[test]
    fn a_restart_loop_adds_no_backup_and_keeps_the_older_ones() {
        let dir = temp_home("restart-loop");
        std::fs::write(dir.join(CONFIG_FILE), b"before the update").unwrap();
        let old = snapshot_at(&dir, "startup", "20260101-120000", &[]).unwrap();
        std::fs::write(dir.join(CONFIG_FILE), b"after the update").unwrap();
        let first = snapshot_at(&dir, "startup", "20260101-120100", &[]).unwrap();
        for n in 0..30 {
            let again = snapshot_at(&dir, "startup", &format!("20260101-13{n:02}00"), &[]).unwrap();
            assert_eq!(again, first, "an unchanged restart reuses the last backup");
        }
        assert_eq!(std::fs::read(old.join(CONFIG_FILE)).unwrap(), b"before the update");
        assert_eq!(snapshot_folders(&dir).len(), 2, "only the two distinct startup backups remain");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1086: startup backups are counted separately, so they never push out other backups.
    #[test]
    fn startup_backups_never_push_out_the_others() {
        let dir = temp_home("startup-keeps-others");
        std::fs::write(dir.join(CONFIG_FILE), b"before setup").unwrap();
        let chain = snapshot_at(&dir, "before-chain-setup", "20260101-120000", &[]).unwrap();
        let import = snapshot_at(&dir, "pre-import", "20260101-120001", &[]).unwrap();
        for n in 0..15 {
            std::fs::write(dir.join(CONFIG_FILE), format!("start {n}")).unwrap();
            snapshot_at(&dir, "startup", &format!("20260101-13{n:02}00"), &[]).unwrap();
        }
        assert!(chain.is_dir(), "the before-chain-setup backup survives");
        assert!(import.is_dir(), "the pre-import backup survives");
        let folders = snapshot_folders(&dir);
        let startup_count = folders
            .iter()
            .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.contains("-startup")))
            .count();
        assert_eq!(startup_count, paths::SNAPSHOTS_KEPT, "exactly the newest 10 startup backups stay");
        assert_eq!(folders.len(), paths::SNAPSHOTS_KEPT + 2, "both other backups stay beside them");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1086: non-startup backups keep their own newest 10 and leave startup backups alone.
    #[test]
    fn other_backups_keep_their_own_newest_ten() {
        let dir = temp_home("other-keeps-ten");
        std::fs::write(dir.join(CONFIG_FILE), b"startup state").unwrap();
        let startup = snapshot_at(&dir, "startup", "20260101-120000", &[]).unwrap();
        let mut imports = Vec::new();
        for n in 0..12 {
            std::fs::write(dir.join(CONFIG_FILE), format!("import {n}")).unwrap();
            imports.push(snapshot_at(&dir, "pre-import", &format!("20260101-13{n:02}00"), &[]).unwrap());
        }
        assert!(startup.is_dir(), "the older startup backup survives");
        let kept_imports = imports.iter().filter(|p| p.is_dir()).count();
        assert_eq!(kept_imports, paths::SNAPSHOTS_KEPT, "only the newest 10 pre-import backups stay");
        assert!(imports[0].is_dir().eq(&false), "the oldest pre-import backup is pruned");
        assert!(imports[1].is_dir().eq(&false), "the second oldest pre-import backup is pruned");
        assert!(imports[2].is_dir(), "the tenth newest pre-import backup stays");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1086: a startup backup where a file was skipped is kept, even if repeated with the same
    /// file locked, because the skipped file's contents are unknown.
    #[cfg(windows)]
    #[test]
    fn a_startup_backup_with_a_locked_file_is_kept() {
        let dir = temp_home("startup-locked");
        std::fs::write(dir.join(CONFIG_FILE), b"config").unwrap();
        std::fs::write(dir.join("layouts.json"), br#"{"schema_version":1}"#).unwrap();
        let clean = snapshot_at(&dir, "startup", "20260101-120000", &[]).unwrap();

        let layouts = hold_exclusively(&dir.join("layouts.json"));
        let locked_first = snapshot_at(&dir, "startup", "20260101-120100", &[]).unwrap();
        let locked_second = snapshot_at(&dir, "startup", "20260101-120200", &[]).unwrap();
        drop(layouts);

        assert!(clean.is_dir());
        assert_ne!(locked_first, clean, "a backup with a skipped file differs from the clean one");
        assert!(locked_first.is_dir());
        assert!(locked_first.join(SNAPSHOT_SKIPS_FILE).is_file());
        assert_ne!(
            locked_second, locked_first,
            "a second backup with a skipped file is kept because the skipped bytes are unknown"
        );
        assert!(locked_second.is_dir());
        assert!(locked_second.join(SNAPSHOT_SKIPS_FILE).is_file());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1086: deduplication applies only to startup backups; repeated pre-import backups stay.
    #[test]
    fn a_repeated_pre_import_backup_is_still_taken() {
        let dir = temp_home("repeated-import");
        std::fs::write(dir.join(CONFIG_FILE), b"same config").unwrap();
        let first = snapshot_at(&dir, "pre-import", "20260101-120000", &[]).unwrap();
        let second = snapshot_at(&dir, "pre-import", "20260101-120100", &[]).unwrap();
        assert_ne!(first, second);
        assert!(first.is_dir() && second.is_dir());
        assert_eq!(snapshot_folders(&dir).len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1086: changing A -> B -> A keeps all three startup backups (we only compare against the
    /// newest other startup backup).
    #[test]
    fn a_startup_backup_change_then_revert_keeps_all_three() {
        let dir = temp_home("startup-revert");
        std::fs::write(dir.join(CONFIG_FILE), b"A").unwrap();
        let first = snapshot_at(&dir, "startup", "20260101-120000", &[]).unwrap();
        std::fs::write(dir.join(CONFIG_FILE), b"B").unwrap();
        let second = snapshot_at(&dir, "startup", "20260101-120100", &[]).unwrap();
        std::fs::write(dir.join(CONFIG_FILE), b"A").unwrap();
        let third = snapshot_at(&dir, "startup", "20260101-120200", &[]).unwrap();
        assert_ne!(first, second);
        assert_ne!(second, third);
        assert_ne!(first, third);
        assert_eq!(snapshot_folders(&dir).len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1086: any doubt while comparing (extra file, subfolder, read error) means "different, keep both".
    #[cfg(windows)]
    #[test]
    fn a_startup_backup_keeps_both_on_extra_file_subfolder_or_read_error() {
        let dir = temp_home("startup-doubt");
        std::fs::write(dir.join(CONFIG_FILE), b"config").unwrap();

        let with_extra = snapshot_at(&dir, "startup", "20260101-120000", &[]).unwrap();
        std::fs::write(with_extra.join("notes.txt"), b"keep me").unwrap();
        let after_extra = snapshot_at(&dir, "startup", "20260101-120100", &[]).unwrap();
        assert_ne!(after_extra, with_extra, "an extra file in the previous folder means different");
        assert!(with_extra.is_dir() && after_extra.is_dir());

        std::fs::create_dir(after_extra.join("nested")).unwrap();
        let after_dir = snapshot_at(&dir, "startup", "20260101-120200", &[]).unwrap();
        assert_ne!(after_dir, after_extra, "a subfolder in the previous folder means different");
        assert!(after_extra.is_dir() && after_dir.is_dir());

        let locked = hold_exclusively(&after_dir.join(CONFIG_FILE));
        let after_lock = snapshot_at(&dir, "startup", "20260101-120300", &[]).unwrap();
        drop(locked);
        assert_ne!(after_lock, after_dir, "a read error in the previous folder means different");
        assert!(after_dir.is_dir() && after_lock.is_dir());

        std::fs::remove_file(after_lock.join(CONFIG_FILE)).unwrap();
        let after_missing = snapshot_at(&dir, "startup", "20260101-120400", &[]).unwrap();
        assert_ne!(after_missing, after_lock, "a missing file in the previous folder means different");
        assert!(after_lock.is_dir() && after_missing.is_dir());

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1086: only `<stamp>-startup` and `<stamp>-startup-<n>` count as startup backups.
    #[test]
    fn is_startup_snapshot_matches_only_startup_labels() {
        assert!(is_startup_snapshot("20260101-120000-startup"));
        assert!(is_startup_snapshot("20260101-120000-startup-1"));
        assert!(is_startup_snapshot("20260101-120000-startup-12"));
        assert!(is_startup_snapshot("20260101T120000-startup"));
        assert!(is_startup_snapshot("20260101T120000-startup-2"));

        assert!(!is_startup_snapshot("20260101-120000-before-chain-setup"));
        assert!(!is_startup_snapshot("20260101-120000-pre-import"));
        assert!(!is_startup_snapshot("20260101-120000-startup-custom"));
        assert!(!is_startup_snapshot("20260101-120000-pre-import-startup"));
        assert!(!is_startup_snapshot("20260101-120000-startup-"));
        assert!(!is_startup_snapshot("not-a-stamp-startup"));
    }

    /// Issue #1103: every saved file from a newer format stays byte for byte, whatever is saved.
    #[test]
    fn a_file_saved_by_a_newer_version_is_left_as_it_is_and_its_save_refuses() {
        let dir = temp_home("newer-all");
        let files = [
            (CONFIG_FILE, "schema_version = 2\nfuture = \"x\"\n"),
            (ZONES_FILE, r#"{"schema_version":2,"sizes":"a new shape"}"#),
            (EFFECTS_FILE, r#"{"schema_version":2}"#),
            (DISPLAYS_FILE, r#"{"schema_version":2}"#),
            (PERIPHERALS_FILE, r#"{"schema_version":2}"#),
            (FANS_LAST_FILE, "schema_version = 2\n"),
            (LIGHTS_FILE, r#"{"schema_version":2,"lights":[]}"#),
            (SCENES_FILE, r#"{"schema_version":2,"active":"s","scenes":[]}"#),
            (canvas_proto::stack::STACKS_FILE, r#"{"schema_version":2,"stacks":[]}"#),
            (canvas_proto::pattern::PATTERNS_FILE, r#"{"schema_version":2,"patterns":[]}"#),
        ];
        for (name, text) in files {
            std::fs::write(dir.join(name), text).unwrap();
        }

        let mut store = Store::load_from(&dir);
        store.scenes_pending = None;
        assert!(store.scenes_blocked && store.lights_blocked, "the scenes files are held");
        assert!(store.save_config().is_err(), "config.toml");
        assert!(store.save_zones().is_err(), "zones.json");
        assert!(store.save_effects().is_err(), "effects.json");
        assert!(store.save_displays().is_err(), "displays.json");
        assert!(store.save_peripherals().is_err(), "peripherals.json");
        assert!(store.save_scenes().is_err(), "scenes.json");
        assert!(store.save_lights().is_err(), "lights.json");
        let blocked = store.blocked.contains(FANS_LAST_FILE);
        assert!(save_fans_last(&dir, &FansFile::default(), blocked).is_err(), "fans.last.toml");
        let error = store.save_config().unwrap_err().to_string();
        assert!(error.contains("config.toml was saved by a newer canvas-rgb"), "{error}");

        let stacks = crate::stacks::Stacks::new(&dir);
        stacks.reload_with(&Default::default());
        assert!(stacks.save().is_err(), "stacks.json");
        let patterns = crate::patterns::Patterns::new(&dir);
        patterns.reload();
        assert!(patterns.unreadable(), "patterns.json is held");

        for (name, text) in files {
            assert_eq!(std::fs::read_to_string(dir.join(name)).unwrap(), text, "{name} is as it was");
        }
        let notes = crate::faults::build_with_files(
            canvas_proto::api::LinkState::Connected,
            None,
            &set_aside_in(&dir),
            &[],
        );
        let note = notes
            .iter()
            .find(|n| n.affected == "scenes.json was saved by a newer canvas-rgb.")
            .unwrap_or_else(|| panic!("the person is told: {notes:?}"));
        assert_eq!(note.fix, format!("It is left as it is, and changes to it are not saved. {NEWER_HELP}"));
        assert_eq!(notes.len(), files.len(), "one note a file: {notes:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Schema 0 is not from a newer version: it is still copied aside and replaced.
    #[test]
    fn a_file_with_an_older_schema_number_is_still_copied_aside_and_replaced() {
        let dir = temp_home("older-schema");
        std::fs::write(dir.join(EFFECTS_FILE), r#"{"schema_version":0}"#).unwrap();
        let store = Store::load_from(&dir);
        store.save_effects().expect("the save goes through");
        assert_eq!(set_aside_in(&dir).len(), 1);
        assert!(!set_aside_in(&dir)[0].copy.is_empty(), "a copy was kept");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A newer lights.json must not get the older scenes.json that names its lights emptied.
    #[test]
    fn a_newer_lights_file_leaves_scenes_json_alone() {
        let dir = temp_home("newer-lights");
        let mut lights = crate::scenes::empty_lights();
        crate::scenes::sync_lights(&mut lights, &[bundle_board()]);
        let scenes = serde_json::to_string(&crate::scenes::default_scenes(&lights)).unwrap();
        assert!(scenes.contains("openrgb:board"), "the scene names the lights: {scenes}");
        std::fs::write(dir.join(LIGHTS_FILE), r#"{"schema_version":2,"lights":[]}"#).unwrap();
        std::fs::write(dir.join(SCENES_FILE), &scenes).unwrap();
        let store = Store::load_from(&dir);
        assert!(store.save_scenes().is_err());
        assert_eq!(std::fs::read_to_string(dir.join(SCENES_FILE)).unwrap(), scenes);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An import writes the whole set, so one newer file refuses all of it.
    #[test]
    fn an_import_is_refused_over_a_file_from_a_newer_version() {
        for (name, text) in [
            (EFFECTS_FILE, r#"{"schema_version":2}"#),
            (SCENES_FILE, r#"{"schema_version":2,"active":"s","scenes":[]}"#),
            (canvas_proto::pattern::PATTERNS_FILE, r#"{"schema_version":2,"patterns":[]}"#),
        ] {
            let dir = temp_home("newer-import");
            std::fs::write(dir.join(name), text).unwrap();
            let mut bundle = export_bundle(&temp_home("newer-import-source"), FansFile::default());
            // A bundle with a hardware map, so the import would write the scenes files.
            bundle.lights = Some(crate::scenes::empty_lights());
            let refused = import_bundle(&dir, &bundle, &[]).expect_err(name);
            assert!(refused.to_string().contains("saved by a newer canvas-rgb"), "{refused}");
            assert_eq!(std::fs::read_to_string(dir.join(name)).unwrap(), text);
            assert!(!dir.join(CONFIG_FILE).exists(), "nothing else was written");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// An unfinished chain setup's rollback does not put an older snapshot over a newer file.
    #[test]
    fn a_chain_rollback_is_refused_over_a_file_from_a_newer_version() {
        let dir = temp_home("newer-rollback");
        std::fs::write(dir.join(ZONES_FILE), r#"{"schema_version":1,"sizes":{}}"#).unwrap();
        std::fs::write(dir.join(LIGHTS_FILE), r#"{"schema_version":1,"lights":[]}"#).unwrap();
        let folder = snapshot(&dir, "before-chain-commit").unwrap();
        let name = folder.file_name().unwrap().to_str().unwrap();
        let newer = r#"{"schema_version":2,"lights":[]}"#;
        std::fs::write(dir.join(LIGHTS_FILE), newer).unwrap();
        crate::chain_records::restore_files_from_snapshot(&dir, name).expect_err("refused");
        assert_eq!(std::fs::read_to_string(dir.join(LIGHTS_FILE)).unwrap(), newer);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1113: while `lights-rebuilt.json` names the `.corrupt` copy and scenes hold unknown
    /// lights, repair keeps those lights, does not rewrite `scenes.json`, and re-raises the
    /// set-aside note. Once every member is known again, the marker clears.
    #[test]
    fn a_rebuilt_lights_file_keeps_unknown_members_and_re_raises_the_note_until_resolved() {
        use canvas_proto::layout::LedSlice;
        use canvas_proto::scene::part_light_id;
        use canvas_proto::DeviceId;
        let dir = temp_home("rebuilt-lights-keeps-scenes");
        let split = part_light_id(&DeviceId("openrgb:board".into()), 0, 1);
        let mut whole = crate::scenes::empty_lights();
        crate::scenes::sync_lights(&mut whole, &[bundle_board()]);
        let scenes = ScenesFile {
            schema_version: SCENES_SCHEMA,
            active: "desk".into(),
            scenes: vec![canvas_proto::scene::Scene {
                id: "desk".into(),
                name: "Desk".into(),
                rev: 1,
                groups: vec![bundle_group("splits", &[split.as_str()])],
                extra: Default::default(),
            }],
            extra: Default::default(),
        };
        let scenes_bytes = serde_json::to_vec_pretty(&scenes).unwrap();
        let copy = "lights.json.20261228-010000.corrupt";
        std::fs::write(dir.join(LIGHTS_FILE), b"{ damaged").unwrap();
        std::fs::write(dir.join(SCENES_FILE), &scenes_bytes).unwrap();

        // First start: damaged lights.json is quarantined and lights_rebuilt_from records the copy.
        let mut first = Store::load_from(&dir);
        let recorded = first.lights_rebuilt_from.clone().expect("quarantined lights sets marker");
        assert!(recorded.ends_with(".corrupt"), "{recorded}");
        first.sync_lights_from(&[bundle_board()]);
        assert!(dir.join(LIGHTS_REBUILT_FILE).exists(), "save_lights writes the marker");

        // Replace the marker copy name with a known value to assert the second start re-raises it.
        std::fs::write(
            dir.join(LIGHTS_REBUILT_FILE),
            serde_json::to_vec(&RebuiltLights { copy: copy.into() }).unwrap(),
        )
        .unwrap();

        // Second start: unknown split light stays in memory and on disk, and the note is raised.
        let second = Store::load_from(&dir);
        assert_eq!(second.scenes.scenes[0].groups[0].members, vec![split.clone()]);
        assert_eq!(std::fs::read(dir.join(SCENES_FILE)).unwrap(), scenes_bytes);
        assert!(
            set_aside_in(&dir).iter().any(|entry| entry.file == LIGHTS_FILE && entry.copy == copy),
            "set-aside note is raised on the second start too: {:?}",
            set_aside_in(&dir)
        );
        assert!(dir.join(LIGHTS_REBUILT_FILE).exists(), "marker stays while unknown lights remain");

        // Restoring lights.json with the split light clears the marker on the next start.
        let mut restored = whole;
        restored.lights.push(Light {
            id: split.clone(),
            device_id: DeviceId("openrgb:board".into()),
            zone_index: 0,
            leds: Some(LedSlice { start: 0, count: 6, extra: Default::default() }),
            name: None,
            arrangement: Arrangement::Strip,
            reversed: false,
            kind: None,
            copies: None,
            first_led: None,
            extra: Default::default(),
        });
        write_json(&dir.join(LIGHTS_FILE), &restored).unwrap();
        let third = Store::load_from(&dir);
        assert_eq!(third.scenes.scenes[0].groups[0].members, vec![split]);
        assert!(!dir.join(LIGHTS_REBUILT_FILE).exists(), "marker clears once every member is known");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1113: an unreadable `lights-rebuilt.json` never causes scene repair to drop unknown lights.
    #[test]
    fn an_unreadable_rebuilt_marker_keeps_unknown_members() {
        let dir = temp_home("unreadable-rebuilt-marker");
        let mut whole = crate::scenes::empty_lights();
        crate::scenes::sync_lights(&mut whole, &[bundle_board()]);
        let scenes = ScenesFile {
            schema_version: SCENES_SCHEMA,
            active: "desk".into(),
            scenes: vec![canvas_proto::scene::Scene {
                id: "desk".into(),
                name: "Desk".into(),
                rev: 1,
                groups: vec![bundle_group("splits", &["openrgb:board#z0p1"])],
                extra: Default::default(),
            }],
            extra: Default::default(),
        };
        write_json(&dir.join(LIGHTS_FILE), &whole).unwrap();
        write_json(&dir.join(SCENES_FILE), &scenes).unwrap();
        std::fs::write(dir.join(LIGHTS_REBUILT_FILE), b"{ bad").unwrap();

        let store = Store::load_from(&dir);
        assert_eq!(store.scenes.scenes[0].groups[0].members, vec!["openrgb:board#z0p1"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1113: without a rebuilt marker, normal repair still drops unknown members.
    #[test]
    fn normal_repair_without_rebuilt_marker_still_drops_unknown_members() {
        let dir = temp_home("normal-repair-drops-unknown");
        let mut whole = crate::scenes::empty_lights();
        crate::scenes::sync_lights(&mut whole, &[bundle_board()]);
        let scenes = ScenesFile {
            schema_version: SCENES_SCHEMA,
            active: "desk".into(),
            scenes: vec![canvas_proto::scene::Scene {
                id: "desk".into(),
                name: "Desk".into(),
                rev: 1,
                groups: vec![bundle_group("mix", &["openrgb:board#z0", "openrgb:board#z0p1"])],
                extra: Default::default(),
            }],
            extra: Default::default(),
        };
        write_json(&dir.join(LIGHTS_FILE), &whole).unwrap();
        write_json(&dir.join(SCENES_FILE), &scenes).unwrap();

        let store = Store::load_from(&dir);
        assert_eq!(store.scenes.scenes[0].groups[0].members, vec!["openrgb:board#z0"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
