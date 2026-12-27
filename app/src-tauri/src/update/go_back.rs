//! What the tray asks of `canvas_client::rollback` (#1109): read what there is, download and check
//! its Setup, start it. A trait, so a test never downloads or starts anything.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use canvas_client::rollback::{self, FetchError, StartError};
use canvas_proto::tauri::{GoBackStep, PreviousVersion, RollbackSettings};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartFailure {
    /// The words for the person.
    pub why: String,
    /// Setup may have changed files, so the earlier version may be what starts next.
    pub may_have_installed: bool,
}

/// A downloaded and checked Setup: starts it with the chosen settings and waits for it.
pub type Installer = Box<dyn FnOnce(RollbackSettings) -> Result<(), StartFailure> + Send>;

pub trait GoBack: Send + Sync {
    /// Reads small files only.
    fn available(&self, running: &str) -> Option<PreviousVersion>;
    /// Blocking. `progress` hears the download and then the check; `cancel` stops it.
    fn fetch(
        &self,
        running: &str,
        progress: &mut dyn FnMut(GoBackStep),
        cancel: &AtomicBool,
    ) -> Result<Installer, FetchError>;
}

/// The real one.
pub struct Library {
    /// canvas-rgb's settings folder, where the copies of the settings are (#1104).
    pub home: PathBuf,
}

impl Library {
    pub fn on_this_pc() -> Self {
        let home = std::env::var_os(canvas_proto::consts::HOME_ENV)
            .filter(|v| !v.is_empty())
            .map_or_else(canvas_proto::consts::user_config_dir, PathBuf::from);
        Library { home }
    }
}

impl GoBack for Library {
    fn available(&self, running: &str) -> Option<PreviousVersion> {
        rollback::available(&self.home, running)
            .map(|r| PreviousVersion { version: r.version, has_settings: r.settings_copy })
    }

    fn fetch(
        &self,
        running: &str,
        progress: &mut dyn FnMut(GoBackStep),
        cancel: &AtomicBool,
    ) -> Result<Installer, FetchError> {
        let found = rollback::available(&self.home, running)
            .ok_or_else(|| FetchError::Other("There is no earlier version to go back to on this PC.".into()))?;
        let installer = rollback::fetch(
            &found,
            &mut |downloaded, total| {
                // The last byte is followed by the signature check.
                progress(if total == Some(downloaded) {
                    GoBackStep::Checking
                } else {
                    GoBackStep::Downloading { downloaded, total }
                });
            },
            cancel,
        )?;
        Ok(Box::new(move |settings| {
            let settings = match settings {
                RollbackSettings::Before => rollback::Settings::Before,
                RollbackSettings::Keep => rollback::Settings::Keep,
            };
            rollback::start(installer, settings).map_err(|e| StartFailure {
                may_have_installed: matches!(e, StartError::Unfinished { .. }),
                why: e.to_string(),
            })
        }))
    }
}
