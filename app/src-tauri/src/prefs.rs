//! `%LOCALAPPDATA%\canvas-rgb\tray\prefs.json`: what the tray remembers between runs about
//! which editor to open (#202). The file sits beside
//! `update.json`. The tray reads it at start and writes nothing to it: the last choice it saved
//! was the Experimental builds switch (#1101).
//!
//! A missing file is the defaults. A damaged one is copied aside (`prefs.json.corrupt`) and the
//! defaults are used, so it never stops the tray and the bytes stay for the person who has to
//! look at them. A file that exists but cannot be read is different (#638): it is left exactly
//! as it is, the defaults are used in memory, and nothing is written over it this run.

use std::path::Path;

use canvas_proto::tauri::TrayPrefs;

pub use crate::state_file::Loaded;

/// Reads the prefs. A missing file is the defaults; a file that cannot be read is logged, the
/// defaults are used in memory, and [`save`] refuses to write over it. A damaged file is copied
/// aside first, and writes are allowed again.
#[cfg(test)]
pub fn load(path: &Path) -> Loaded<TrayPrefs> {
    crate::state_file::load_json(path, "prefs")
}

/// [`load`] behind the reparse refusal the saves use, with the same `root` they are checked
/// against: a junction or symlink from `root` down to the file means nothing is read through it
/// and saves stay refused.
pub fn load_guarded(root: &Path, path: &Path) -> Loaded<TrayPrefs> {
    crate::state_file::load_json_guarded(root, path, "prefs")
}

/// Writes next to the file, then renames over it, so a crash never leaves half a file. Refused
/// when the file could not be read: its bytes stay.
#[cfg(test)]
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
            TrayPrefs { editor: canvas_proto::tauri::EditorChoice::React }
        );
    }

    #[test]
    fn a_damaged_file_is_the_defaults_and_is_kept_aside() {
        let dir = std::env::temp_dir().join(format!("canvas-rgb-prefs-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("prefs.json");
        std::fs::write(&path, "{ not json").unwrap();
        let mut loaded = load(&path);
        assert_eq!(loaded.editor, canvas_proto::tauri::EditorChoice::React, "the defaults");
        assert_eq!(std::fs::read_to_string(dir.join("prefs.json.corrupt")).unwrap(), "{ not json");
        assert!(path.exists(), "the damaged file is not moved: its copy keeps the bytes");
        // The file is usable again: the person's next choice is saved and read back.
        loaded.editor = canvas_proto::tauri::EditorChoice::Gpui;
        save(&path, &loaded).unwrap();
        assert_eq!(load(&path).editor, canvas_proto::tauri::EditorChoice::Gpui);
    }

    /// #1101: a file from a version with the Experimental builds switch loads as it is: the
    /// other choice stays, and nothing is copied aside as damaged.
    #[test]
    fn a_file_with_the_old_channel_loads_with_nothing_lost_1101() {
        let dir = std::env::temp_dir().join(format!("canvas-rgb-prefs-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("prefs.json");
        std::fs::write(&path, r#"{"editor":"gpui","channel":"experimental"}"#).unwrap();
        let loaded = load(&path);
        assert!(!loaded.blocked);
        assert_eq!(loaded.editor, canvas_proto::tauri::EditorChoice::Gpui);
        assert!(!dir.join("prefs.json.corrupt").exists(), "not damaged");
        let _ = std::fs::remove_dir_all(&dir);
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
        let original = r#"{"editor":"gpui"}"#;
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
        let prefs = TrayPrefs { editor: canvas_proto::tauri::EditorChoice::Gpui };
        save(&path, &Loaded::new(prefs.clone())).unwrap();
        assert_eq!(load(&path).value, prefs);
        assert!(!path.with_extension("json.tmp").exists(), "no temp file left behind");
    }
}
