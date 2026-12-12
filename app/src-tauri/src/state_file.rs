//! What a load of one of the tray's state files found (#638): the value, and whether the file
//! may be written. A file that exists but cannot be read is not a missing one. The tray runs on
//! the default in memory and never writes over it, so data it never read is never replaced.

use std::ops::{Deref, DerefMut};
use std::path::Path;

/// A loaded state file. `blocked` is set when the file exists but could not be read: a save
/// must refuse while it is set.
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
