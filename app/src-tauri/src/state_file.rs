//! What a load of one of the tray's state files found (#638): the value, and whether the file
//! may be written. A file that exists but cannot be read is not a missing one: the tray runs on
//! the default in memory and never writes over it. A file that reads fine but does not parse is
//! damaged instead: it is copied aside as `<name>.corrupt`, and the tray runs on the defaults and
//! writes normally again, so the feature recovers and the bytes are never lost.

use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};

/// A loaded state file. `blocked` is set when the file exists but could not be read, or when a
/// damaged one could not be copied aside: a save must refuse while it is set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loaded<T> {
    pub value: T,
    pub blocked: bool,
}

impl<T> Loaded<T> {
    /// A value with no unreadable file behind it: a save may create or replace the file.
    pub fn new(value: T) -> Self {
        Self { value, blocked: false }
    }

    /// The value to save, or the refusal when the file could not be read. The refusal names
    /// the path.
    pub fn writable(&self, path: &Path) -> std::io::Result<&T> {
        if self.blocked {
            return Err(refused(path));
        }
        Ok(&self.value)
    }
}

impl<T: Default> Default for Loaded<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

impl<T> Deref for Loaded<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T> DerefMut for Loaded<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.value
    }
}

/// The error a save returns for a file that could not be read.
pub fn refused(path: &Path) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        format!("{} could not be read; leaving it as it is", path.display()),
    )
}

/// Copies a file that read fine but does not parse beside itself, as `<name>.corrupt`, then
/// `<name>.corrupt.1`, `.2`, and so on. The first free name wins, so an earlier copy is never
/// overwritten, and an identical copy already there is reused, so a restart with the same
/// damaged file never uses up the names. The original is left exactly where it is.
pub fn set_aside(path: &Path) -> std::io::Result<PathBuf> {
    let bytes = std::fs::read(path)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    for copy in 0u32..100 {
        let target = path.with_file_name(if copy == 0 {
            format!("{name}.corrupt")
        } else {
            format!("{name}.corrupt.{copy}")
        });
        if target.exists() {
            if std::fs::read(&target).is_ok_and(|kept| kept == bytes) {
                return Ok(target);
            }
            continue;
        }
        std::fs::write(&target, &bytes)?;
        return Ok(target);
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        format!("no free .corrupt name beside {}", path.display()),
    ))
}

/// Reads one JSON state file the one way every tray file is read (#909, A-210). The bytes are
/// read first, so the three cases stay apart: a missing file is the defaults, a file that
/// cannot be read (locked, no permission) is the defaults in memory with saves refused, and a
/// file that reads but is not text or does not parse is damaged — copied aside through
/// [`after_parse_error`], defaults used, saves allowed again. A leading byte-order mark is
/// stripped before parsing, so a file saved as UTF-8 with BOM reads fine.
pub fn load_json<T>(path: &Path, what: &str) -> Loaded<T>
where
    T: Default + serde::de::DeserializeOwned,
{
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Loaded::default(),
        Err(e) => {
            crate::log::append(&format!(
                "{what}: {} could not be read ({e}); using the defaults and leaving it as it is",
                path.display()
            ));
            return Loaded { value: T::default(), blocked: true };
        }
    };
    let text = match String::from_utf8(bytes) {
        Ok(text) => text.strip_prefix('\u{FEFF}').unwrap_or(&text).to_owned(),
        Err(e) => return after_parse_error(path, &format!("not valid text ({e})"), what),
    };
    match serde_json::from_str(&text) {
        Ok(value) => Loaded::new(value),
        Err(e) => after_parse_error(path, &e.to_string(), what),
    }
}

/// [`load_json`] behind the same reparse refusal the saves use: when any existing folder or file
/// from `root` down to `path` is a junction or a symlink, nothing is read through it, no damaged
/// copy is set aside through it, and the result behaves like a file that could not be read (the
/// defaults, saves refused). A path that is not there yet loads as missing, exactly as unguarded.
pub fn load_json_guarded<T>(root: &Path, path: &Path, what: &str) -> Loaded<T>
where
    T: Default + serde::de::DeserializeOwned,
{
    match crate::update::state::refuse_reparse(root, path) {
        Ok(()) => load_json(path, what),
        Err(why) => {
            crate::log::append(&format!(
                "{what}: {why}; using the defaults and leaving it as it is"
            ));
            Loaded { value: T::default(), blocked: true }
        }
    }
}

/// The result of a file that read fine but does not parse: its bytes are copied aside and the
/// defaults are used, and writes proceed. When the copy cannot be made, the file is kept and
/// writes are refused for the run instead.
pub fn after_parse_error<T: Default>(path: &Path, error: &str, what: &str) -> Loaded<T> {
    match set_aside(path) {
        Ok(copy) => {
            crate::log::append(&format!(
                "{what}: {} does not parse ({error}); kept as {}; using the defaults",
                path.display(),
                copy.display()
            ));
            Loaded::new(T::default())
        }
        Err(e) => {
            crate::log::append(&format!(
                "{what}: {} does not parse ({error}) and could not be kept ({e}); using the defaults and leaving it as it is",
                path.display()
            ));
            Loaded { value: T::default(), blocked: true }
        }
    }
}
