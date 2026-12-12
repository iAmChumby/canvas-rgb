//! `%LOCALAPPDATA%\canvas-rgb\tray\prefs.json`: what the tray remembers between runs about
//! which editor to open and which update feed to read (#202, #203). The file sits beside
//! `update.json`; the tray is its only writer.
//!
//! A missing file is the defaults. A damaged one is kept aside (`prefs.json.bad`) and the
//! defaults are used, so it never stops the tray and never hides the file from the person who
//! has to look at it. A file that exists but cannot be read is different (#638): it is left
//! exactly as it is, the defaults are used in memory, and nothing is written over it this run.

use std::path::Path;

use canvas_proto::tauri::TrayPrefs;

pub use crate::state_file::Loaded;

/// Reads the prefs. A missing file is the defaults; a file that cannot be read is logged, the
/// defaults are used in memory, and [`save`] refuses to write over it.
pub fn load(path: &Path) -> Loaded<TrayPrefs> {
    match std::fs::read_to_string(path) {
        Ok(text) => Loaded::new(serde_json::from_str(&text).unwrap_or_else(|e| {
            // Keep what was there (it may hold the channel the person chose) instead of
            // overwriting it later.
            let bad = path.with_extension("json.bad");
            let kept = match std::fs::rename(path, &bad) {
                Ok(()) => format!("kept as {}", bad.display()),
                Err(re) => format!("could not be kept ({re})"),
            };
            crate::log::append(&format!(
                "prefs: {} is unreadable ({e}), {kept}; using the defaults",
                path.display()
            ));
            TrayPrefs::default()
        })),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Loaded::default(),
        Err(e) => {
            crate::log::append(&format!(
                "prefs: {} could not be read ({e}); using the defaults and leaving it as it is",
                path.display()
            ));
            Loaded { value: TrayPrefs::default(), blocked: true }
        }
    }
}

/// Writes next to the file, then renames over it, so a crash never leaves half a file. Refused
/// when the file could not be read: its bytes stay.
pub fn save(path: &Path, prefs: &Loaded<TrayPrefs>) -> std::io::Result<()> {
    let prefs = prefs.writable(path)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    let text = serde_json::to_string_pretty(prefs).map_err(std::io::Error::other)?;
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_is_the_defaults() {
        let dir = std::env::temp_dir().join(format!("canvas-rgb-prefs-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("prefs.json");
        assert_eq!(load(&path).value, TrayPrefs::default());
        assert_eq!(
            load(&path).value,
            TrayPrefs { editor: canvas_proto::tauri::EditorChoice::React, channel: canvas_proto::tauri::UpdateChannel::Stable }
        );
    }

    #[test]
    fn a_damaged_file_is_the_defaults_and_is_kept_aside() {
        let dir = std::env::temp_dir().join(format!("canvas-rgb-prefs-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("prefs.json");
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(load(&path).value, TrayPrefs::default());
        assert_eq!(std::fs::read_to_string(dir.join("prefs.json.bad")).unwrap(), "{ not json");
        assert!(!path.exists(), "the damaged file is not left in place to be overwritten unseen");
    }

    #[test]
    fn a_file_without_a_field_takes_the_default_of_that_field() {
        let dir = std::env::temp_dir().join(format!("canvas-rgb-prefs-part-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("prefs.json");
        std::fs::write(&path, r#"{"channel":"experimental"}"#).unwrap();
        let loaded = load(&path);
        assert_eq!(loaded.channel, canvas_proto::tauri::UpdateChannel::Experimental);
        assert_eq!(loaded.editor, canvas_proto::tauri::EditorChoice::React);
    }

    /// #638: a file that exists but cannot be read is not a missing one. The load keeps the
    /// defaults in memory and the save refuses, so the file keeps its bytes.
    #[cfg(windows)]
    #[test]
    fn an_unreadable_prefs_file_is_left_alone_by_a_save_638() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = std::env::temp_dir().join(format!("canvas-rgb-prefs-blocked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("prefs.json");
        let original = r#"{"channel":"experimental"}"#;
        std::fs::write(&path, original).unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        let loaded = load(&path);
        drop(held);
        assert!(save(&path, &loaded).is_err(), "a save refuses a file it could not read");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original, "the file keeps its bytes");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saving_writes_next_to_the_file_and_leaves_no_temp_file() {
        let dir = std::env::temp_dir().join(format!("canvas-rgb-prefs-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("tray").join("prefs.json");
        let prefs = TrayPrefs {
            editor: canvas_proto::tauri::EditorChoice::React,
            channel: canvas_proto::tauri::UpdateChannel::Experimental,
        };
        save(&path, &Loaded::new(prefs.clone())).unwrap();
        assert_eq!(load(&path).value, prefs);
        assert!(!path.with_extension("json.tmp").exists(), "no temp file left behind");
    }
}
