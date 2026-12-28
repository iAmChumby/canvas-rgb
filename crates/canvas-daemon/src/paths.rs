//! Every path the daemon reads or writes, in one place.
//!
//! `CANVAS_RGB_HOME` overrides the whole user tree (`%APPDATA%\canvas-rgb` by default)
//! so tests and dev runs never touch the user's real config. The OpenRGB config dir and the
//! machine-wide `%ProgramData%\canvas-rgb` follow the same override so a test run stays
//! self-contained.

use canvas_proto::config::{BACKUPS_DIR, BACKUPS_KEPT, CONFIG_FILE, EFFECTS_FILE, LAYOUTS_FILE, ZONES_FILE};
use canvas_proto::consts;
use std::path::{Path, PathBuf};

/// The environment variable that relocates every user file.
pub use canvas_proto::consts::HOME_ENV;

/// The keyboard's still bookkeeping (#312), under [`home`].
pub const ROYUAN_STILLS_FILE: &str = "royuan-stills.json";
/// The controller rings' still bookkeeping, next to the keyboard's (#376).
pub const RING_STILLS_FILE: &str = "ring-stills.json";
/// Which untested drivers the owner turned on, and at which firmware release (#1168).
pub const UNTESTED_DRIVERS_FILE: &str = "untested-drivers.json";

/// The daemon's user directory: `%APPDATA%\canvas-rgb`, or `$CANVAS_RGB_HOME`.
pub fn home() -> PathBuf {
    match std::env::var_os(HOME_ENV) {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => consts::user_config_dir(),
    }
}

/// `%LOCALAPPDATA%\canvas-rgb\logs`, or `$CANVAS_RGB_HOME/logs`.
pub fn log_dir() -> PathBuf {
    match std::env::var_os(HOME_ENV) {
        Some(v) if !v.is_empty() => PathBuf::from(v).join("logs"),
        _ => consts::user_log_dir(),
    }
}

/// The OpenRGB `--config` directory the daemon passes to the server it starts.
pub fn openrgb_config_dir() -> PathBuf {
    match std::env::var_os(HOME_ENV) {
        Some(v) if !v.is_empty() => PathBuf::from(v).join("openrgb"),
        _ => consts::openrgb_config_dir(),
    }
}

/// `%ProgramData%\canvas-rgb` — the service's tree. Overridden by the same env var so
/// tests never write to the real machine-wide directory.
pub fn machine_dir() -> PathBuf {
    match std::env::var_os(HOME_ENV) {
        Some(v) if !v.is_empty() => PathBuf::from(v).join("programdata"),
        _ => consts::machine_data_dir(),
    }
}

pub fn config_file() -> PathBuf {
    home().join(CONFIG_FILE)
}

pub fn layouts_file() -> PathBuf {
    home().join(LAYOUTS_FILE)
}

pub fn zones_file() -> PathBuf {
    home().join(ZONES_FILE)
}

pub fn effects_file() -> PathBuf {
    home().join(EFFECTS_FILE)
}

/// The user HTML effects folder: `effects\` under [`home`], so `CANVAS_RGB_HOME` moves it too.
pub fn effects_dir() -> PathBuf {
    home().join("effects")
}

/// The daemon's copy of the last fan config it pushed to the service (G10: exported
/// when the service is down).
pub fn fans_last_file() -> PathBuf {
    home().join("fans.last.toml")
}

/// The API token file. The spine's [`consts::token_path`] is the one rule every reader shares (#543).
pub fn token_file() -> PathBuf {
    consts::token_path()
}

pub fn backups_dir() -> PathBuf {
    home().join(BACKUPS_DIR)
}

/// The keyboard's still bookkeeping: the last day's upload attempts and the picture's hash
/// (#312). The daemon passes this path to the adapter; it is user data, never `%ProgramData%`.
pub fn royuan_stills_file() -> PathBuf {
    home().join(ROYUAN_STILLS_FILE)
}

/// The rings' still bookkeeping: the last day's write attempts and the hash of the colour set the
/// pad holds (#376). User data, like the keyboard's; never `%ProgramData%`.
pub fn ring_stills_file() -> PathBuf {
    home().join(RING_STILLS_FILE)
}

/// Which untested drivers are switched on, and for which firmware release (#1168).
pub fn untested_drivers_file() -> PathBuf {
    home().join(UNTESTED_DRIVERS_FILE)
}

/// The backups folder inside a given home directory.
pub fn backups_dir_in(home: &Path) -> PathBuf {
    home.join(BACKUPS_DIR)
}

/// Creates a directory and every missing parent. Returns the path for chaining.
pub fn ensure_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)
}

/// The most bytes any of the daemon's own files may hold and still be read whole: `config.toml`,
/// the zones, effects, displays, peripherals, stacks and patterns files, the lights and scenes,
/// `fans.last.toml`, the chain records and the API token.
///
/// 8 MiB is about 570 times the largest config the repository's fixtures and tests carry (a
/// 14 KiB stock effect) and far more than a real user's file holds (a few hundred lights, scenes
/// and presets). A file over it is refused before it is read, so one grown by a bug or a script
/// cannot stall the daemon or fill memory before the parse refuses it (#635).
pub const MAX_CONFIG_BYTES: u64 = 8 * 1024 * 1024;

/// The most bytes a config bundle may hold, read from a file by the command line or sent to
/// `POST /api/v1/config/import`. One bundle carries every file above, written with line breaks and
/// indentation, so it can be several times as large as one of them; anything the app exports must
/// import again (#912).
pub const MAX_BUNDLE_BYTES: u64 = 4 * MAX_CONFIG_BYTES;

/// Reads a file and tells "absent" from "could not read": `Ok(None)` when it does not exist,
/// `Err` for any other failure (a sharing violation, a permission denial, a disk error).
///
/// This is the only read path for the daemon's own files: a read error must never look like a
/// missing file, or the next save would write a default over data that is still there (#626).
/// A file over [`MAX_CONFIG_BYTES`] is the same unreadable case: its length is taken from the
/// directory entry before the file is opened, so it is never read whole (#635).
pub fn read_checked(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    read_checked_up_to(path, MAX_CONFIG_BYTES)
}

/// [`read_checked`] for a file with its own cap: a config bundle ([`MAX_BUNDLE_BYTES`]).
pub fn read_checked_up_to(path: &Path, cap: u64) -> std::io::Result<Option<Vec<u8>>> {
    // The length comes before any read: a file grown by a bug or a script is refused without its
    // bytes ever reaching memory, and a read that would fail (a sharing violation) cannot hide
    // why the file was refused.
    let length = match std::fs::metadata(path) {
        Ok(metadata) => metadata.len(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    if length > cap {
        return Err(over_the_cap(path, length, cap));
    }
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    // The file can grow between the check above and this read (a script appending in a loop), so
    // the read stops one byte over the cap and a file that grew is refused instead of read whole.
    use std::io::Read as _;
    let mut bytes = Vec::with_capacity(length as usize);
    file.take(cap + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > cap {
        return Err(over_the_cap(path, bytes.len() as u64, cap));
    }
    Ok(Some(bytes))
}

/// The refusal for a file over its cap: a read error, so every caller treats it as
/// unreadable (left where it is, its saves refused) rather than as a file to replace.
fn over_the_cap(path: &Path, length: u64, cap: u64) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        format!(
            "{} is {length} bytes, over the {cap} byte cap for a file the daemon reads; it is left as it is",
            path.display()
        ),
    )
}

/// Where snapshots live and how many are kept (G10).
pub const SNAPSHOTS_KEPT: usize = BACKUPS_KEPT;
