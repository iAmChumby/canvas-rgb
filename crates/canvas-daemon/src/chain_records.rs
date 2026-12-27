//! The two records chain setup writes beside `lights.json`, so a crash cannot leave a header
//! raised for good: `chain-restore.json` holds the earlier length of a header an open setup is
//! holding raised, and `chain-intent.json` holds everything a commit needs to be undone.
//!
//! Both are written before the change they describe, and deleted once the change is settled (the
//! length is back, or the commit is done), so a start that finds one is looking at a crash. A
//! commit publishes the setup's restore record and its own intent as one set ([`write_records`]),
//! so a failed write leaves the record the setup wrote and no intent. An unreadable one is logged
//! with its path and left exactly where it is: it is the only copy of what the crash interrupted.

use std::io;
use std::path::Path;

use canvas_proto::config::{ZonesFile, ZONES_FILE, ZONES_SCHEMA};
use canvas_proto::scene::{CHAIN_INTENT_FILE, CHAIN_RESTORE_FILE, LIGHTS_FILE, SCENES_FILE};
use canvas_proto::DeviceId;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::paths;
use crate::storage;

/// The earlier length of a header an open setup is holding raised.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RestoreRecord {
    pub device_id: DeviceId,
    pub zone_index: u32,
    /// The header's length before the setup raised it.
    pub leds: u32,
}

/// Everything a commit needs to be undone. `snapshot` is the folder name `storage::snapshot`
/// returned. `files_restored` is set once the three files have been put back from the snapshot,
/// so a later start retries only the header resize and never restores the old files over newer
/// edits (#909 A-029). A record written before it existed reads as `false`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IntentRecord {
    pub device_id: DeviceId,
    pub zone_index: u32,
    /// The length the header had before the setup, which a rollback puts back.
    pub restore_leds: u32,
    /// The length the commit is about to write.
    pub final_leds: u32,
    /// The snapshot taken before the commit, by its folder name under `backups\`.
    pub snapshot: String,
    /// The three files are already back from the snapshot; only the header resize is left.
    #[serde(default)]
    pub files_restored: bool,
}

/// Writes `chain-restore.json` atomically: it must be on disk before the length is raised.
/// A file already there that cannot be read is refused, and a damaged one is copied aside first.
pub fn write_restore(home: &Path, r: &RestoreRecord) -> io::Result<()> {
    let path = home.join(CHAIN_RESTORE_FILE);
    storage::check_before_replace(&path, CHAIN_RESTORE_FILE, |body| {
        serde_json::from_slice::<RestoreRecord>(body).is_ok()
    })?;
    storage::write_json(&path, r)
}

/// The record of an open setup, if there is one. `None` when the file is absent or could not be
/// read: an unreadable one is logged with its path and left on disk.
pub fn read_restore(home: &Path) -> Option<RestoreRecord> {
    read_record(home, CHAIN_RESTORE_FILE)
}

/// Deletes `chain-restore.json`. A missing file is not an error.
pub fn delete_restore(home: &Path) {
    delete_file(home, CHAIN_RESTORE_FILE);
}

/// Writes `chain-intent.json` atomically: it must be on disk before the final resize.
/// A file already there that cannot be read is refused, and a damaged one is copied aside first.
pub fn write_intent(home: &Path, i: &IntentRecord) -> io::Result<()> {
    let path = home.join(CHAIN_INTENT_FILE);
    storage::check_before_replace(&path, CHAIN_INTENT_FILE, |body| {
        serde_json::from_slice::<IntentRecord>(body).is_ok()
    })?;
    storage::write_json(&path, i)
}

/// Writes the setup's restore record and the commit's intent as one set (#681).
///
/// The commit refreshes the restore record it read together with the intent, so the pair on disk
/// always names the same setup and a failed write leaves both as they were: the restore record
/// keeps the bytes the setup wrote, and a new intent is not left behind. The restore record is
/// already on disk before the header is raised ([`write_restore`]); this set publishes the same
/// bytes with the intent, never before the intent exists. A start that finds the intent rolls the
/// commit back as a whole (the files from its snapshot, the header to `restore_leds`); one that
/// finds only the restore record puts the header back for a setup that never committed.
pub fn write_records(home: &Path, r: &RestoreRecord, i: &IntentRecord) -> io::Result<()> {
    let restore_path = home.join(CHAIN_RESTORE_FILE);
    let intent_path = home.join(CHAIN_INTENT_FILE);
    storage::check_before_replace(&restore_path, CHAIN_RESTORE_FILE, |body| {
        serde_json::from_slice::<RestoreRecord>(body).is_ok()
    })?;
    storage::check_before_replace(&intent_path, CHAIN_INTENT_FILE, |body| {
        serde_json::from_slice::<IntentRecord>(body).is_ok()
    })?;
    let files = vec![
        (restore_path, storage::json_bytes(CHAIN_RESTORE_FILE, r)?),
        (intent_path, storage::json_bytes(CHAIN_INTENT_FILE, i)?),
    ];
    storage::write_set(&files)
}

/// A chain record that exists but could not be read at all. The file is named so an answer can
/// say which one it is, and the underlying error is kept for the log.
#[derive(Debug)]
pub struct UnreadableRecord {
    pub file: &'static str,
    pub error: io::Error,
}

impl std::fmt::Display for UnreadableRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} exists but could not be read at start, so it is not written over: {}",
            self.file, self.error
        )
    }
}

impl std::error::Error for UnreadableRecord {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.error)
    }
}

/// Refuses while either chain record exists but cannot be read at all: a new setup or commit
/// must not write over it. Damaged records are allowed here; their writes copy them aside first.
pub fn refuse_unreadable(home: &Path) -> Result<(), UnreadableRecord> {
    for name in [CHAIN_RESTORE_FILE, CHAIN_INTENT_FILE] {
        let path = home.join(name);
        if let Err(error) = paths::read_checked(&path) {
            tracing::error!(
                path = %path.display(), error = %error,
                "{name} exists but could not be read; it is left alone and nothing is written over it"
            );
            return Err(UnreadableRecord { file: name, error });
        }
    }
    Ok(())
}

/// The record of an unfinished commit, if there is one. `None` when the file is absent or could
/// not be read: an unreadable one is logged with its path and left on disk.
pub fn read_intent(home: &Path) -> Option<IntentRecord> {
    read_record(home, CHAIN_INTENT_FILE)
}

/// Deletes `chain-intent.json`. A missing file is not an error.
pub fn delete_intent(home: &Path) {
    delete_file(home, CHAIN_INTENT_FILE);
}

/// The LED count `zones.json` holds for this header, if the file reads and has one. The file is
/// read as it is: nothing is written or repaired.
pub fn live_zone_size(home: &Path, device: &DeviceId, zone: u32) -> Option<u32> {
    let path = home.join(ZONES_FILE);
    let bytes = match paths::read_checked(&path) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return None,
        Err(error) => {
            tracing::warn!(
                path = %path.display(), error = %error,
                "zones.json could not be read; no saved header length is used"
            );
            return None;
        }
    };
    let body = crate::storage::without_bom(&bytes);
    if body.is_empty() {
        return None;
    }
    let zones = match serde_json::from_slice::<ZonesFile>(body) {
        Ok(zones) if zones.schema_version == ZONES_SCHEMA => zones,
        Ok(zones) => {
            tracing::warn!(
                path = %path.display(), found = zones.schema_version,
                "zones.json has another schema; no saved header length is used"
            );
            return None;
        }
        Err(error) => {
            tracing::warn!(
                path = %path.display(), error = %error,
                "zones.json did not parse; no saved header length is used"
            );
            return None;
        }
    };
    zones.sizes.get(&device.0).and_then(|sizes| sizes.get(&zone)).copied()
}

/// The files a chain commit may change, and nothing besides.
const COMMITTED_FILES: &[&str] = &[LIGHTS_FILE, SCENES_FILE, ZONES_FILE];

/// The files a snapshot recorded that it could not capture. A restore leaves each one as it is:
/// the file is absent from the folder because it was unreadable, not because it was absent then.
fn snapshot_skips(from: &Path) -> io::Result<std::collections::BTreeSet<String>> {
    let Some(bytes) = paths::read_checked(&from.join(storage::SNAPSHOT_SKIPS_FILE))? else {
        return Ok(std::collections::BTreeSet::new());
    };
    let bytes = crate::storage::without_bom(&bytes);
    if crate::storage::is_blank(bytes) {
        tracing::warn!(
            file = storage::SNAPSHOT_SKIPS_FILE,
            "the snapshot's skip record is empty; no file is treated as skipped"
        );
        return Ok(std::collections::BTreeSet::new());
    }
    let record: std::collections::BTreeMap<String, String> = serde_json::from_slice(bytes)
        .map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} does not parse: {e}", storage::SNAPSHOT_SKIPS_FILE),
            )
        })?;
    Ok(record.into_keys().collect())
}

/// What a snapshot folder can give back for an unfinished chain commit (review round 2 #980).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SnapshotState {
    /// The folder holds at least one of the three committed files, or its valid skip record names
    /// one it could not capture when the snapshot was taken.
    Recoverable,
    /// The folder itself is gone.
    Missing,
    /// The folder is there but holds none of the three committed files, with no skip record
    /// naming one.
    Empty,
    /// `snapshot-skips.json` is there but damaged (it does not parse, or is over the read cap).
    SkipsUnreadable,
}

/// Tells a snapshot that can be restored from one that cannot. A snapshot legitimately lacks a
/// file that did not exist when it was taken (#681), including a snapshot from 0.24.0 with no
/// `snapshot-skips.json`: it still holds at least one of the three files, or its valid skip record
/// accounts for one. A folder with none of them and no skip entry for them, or with an unreadable
/// skip record, is past retrying.
pub(crate) fn snapshot_state(home: &Path, snapshot: &str) -> SnapshotState {
    let from = paths::backups_dir_in(home).join(snapshot);
    if !from.is_dir() {
        return SnapshotState::Missing;
    }
    let skips = match snapshot_skips(&from) {
        Ok(skips) => skips,
        // Another program holding the file is no damage: the rollback then fails with that error
        // and both records stay for the next start.
        Err(error) if error.kind() != io::ErrorKind::InvalidData => return SnapshotState::Recoverable,
        Err(error) => {
            tracing::warn!(
                path = %from.join(storage::SNAPSHOT_SKIPS_FILE).display(),
                error = %error,
                "snapshot-skips.json could not be read; no file can be restored from this snapshot"
            );
            return SnapshotState::SkipsUnreadable;
        }
    };
    let has_copy = COMMITTED_FILES.iter().any(|name| from.join(name).exists());
    let has_skip = COMMITTED_FILES.iter().any(|name| skips.contains(*name));
    if has_copy || has_skip {
        SnapshotState::Recoverable
    } else {
        SnapshotState::Empty
    }
}

/// Copies `lights.json`, `scenes.json` and `zones.json` back from the snapshot folder; other
/// files are untouched. `snapshot` is the folder name [`storage::snapshot`] returned, and the
/// copies are read from under `backups\` in `home`, where it put them.
///
/// A file the snapshot does not hold is removed from `home` once the copies have landed: the
/// folder is the whole truth of those three files, so a file that appeared after the snapshot was
/// taken (for example a `zones.json` the interrupted commit had just written) goes, and `home`
/// ends as it was then. The set writer has no removal step, so the removal runs after the set: a
/// failed set never deletes a file it would not also have replaced, and a removal that fails is
/// reported by name with the restored set left in place. A file the snapshot recorded as skipped
/// is the exception: it is left exactly as it is, because the folder's lack of it means "could not
/// be read", not "was not there".
pub fn restore_files_from_snapshot(home: &Path, snapshot: &str) -> io::Result<()> {
    let from = paths::backups_dir_in(home).join(snapshot);
    if !from.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("the snapshot folder {snapshot} is missing; no file was changed"),
        ));
    }
    let skipped = snapshot_skips(&from)?;
    // None of the three goes back while one of them is from a newer version (#1103).
    for name in COMMITTED_FILES {
        if !skipped.contains(*name) && storage::is_newer_file(home, name) {
            return Err(io::Error::other(storage::newer_words(name)));
        }
    }
    let mut restores: Vec<(std::path::PathBuf, Vec<u8>)> = Vec::new();
    let mut removals: Vec<std::path::PathBuf> = Vec::new();
    for name in COMMITTED_FILES {
        if skipped.contains(*name) {
            tracing::warn!(
                file = name,
                "the snapshot did not capture it; it is left as it is"
            );
            continue;
        }
        let source = from.join(name);
        let target = home.join(name);
        if source.exists() {
            // The copies are daemon files: a snapshot one grown over the cap is refused like any
            // other read, instead of being read whole (#635).
            let bytes = paths::read_checked(&source)?.ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, format!("{} is gone", source.display()))
            })?;
            restores.push((target, bytes));
        } else if target.exists() {
            // A file the snapshot lacks was not there when it was taken: it goes once the
            // restores land, never before them (#681).
            removals.push(target);
        }
    }
    // The three files come back as one set (#681): a reported error leaves every one of them as
    // it was, never one or two of the three put back.
    storage::write_set(&restores)?;
    let mut not_removed: Vec<(std::path::PathBuf, io::Error)> = Vec::new();
    for target in removals {
        if let Err(error) = std::fs::remove_file(&target) {
            // A file another program removed first is already in the state the snapshot holds.
            if error.kind() != io::ErrorKind::NotFound {
                not_removed.push((target, error));
            }
        }
    }
    if not_removed.is_empty() {
        return Ok(());
    }
    let names: Vec<String> = not_removed
        .iter()
        .map(|(path, _)| path.display().to_string())
        .collect();
    let reasons: Vec<String> = not_removed
        .iter()
        .map(|(path, error)| format!("{}: {error}", path.display()))
        .collect();
    Err(io::Error::other(format!(
        "the files were put back, but {} could not be removed ({})",
        names.join(", "),
        reasons.join("; ")
    )))
}

/// The files half of undoing an interrupted commit: puts `lights.json`, `scenes.json` and
/// `zones.json` back as the intent's snapshot holds them, and touches nothing else. The store in
/// memory is the caller's to reload from the same files.
pub fn rollback_files(home: &Path, intent: &IntentRecord) -> io::Result<()> {
    restore_files_from_snapshot(home, &intent.snapshot)
}

// ---- async wrappers (#241) ----
//
// Every function above does synchronous file I/O (reads, a temp file and `sync_all`, renames,
// copies). The chain routes are async, so they call these wrappers, which run the same function on
// a blocking thread: a stalled disk then holds a blocking thread, never a runtime worker.

/// Runs `work` on a blocking thread. `None` when the thread itself died (a panic).
async fn on_a_blocking_thread<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    match tokio::task::spawn_blocking(work).await {
        Ok(value) => Some(value),
        Err(e) => {
            tracing::warn!(error = %e, "a chain record's file work did not finish");
            None
        }
    }
}

fn did_not_finish() -> io::Error {
    io::Error::other("the file work did not finish")
}

/// [`write_restore`] on a blocking thread.
pub async fn write_restore_async(home: &Path, r: &RestoreRecord) -> io::Result<()> {
    let (home, r) = (home.to_path_buf(), r.clone());
    on_a_blocking_thread(move || write_restore(&home, &r)).await.unwrap_or_else(|| Err(did_not_finish()))
}

/// [`read_restore`] on a blocking thread. `None` also when the thread died.
pub async fn read_restore_async(home: &Path) -> Option<RestoreRecord> {
    let home = home.to_path_buf();
    on_a_blocking_thread(move || read_restore(&home)).await.flatten()
}

/// [`delete_restore`] on a blocking thread.
pub async fn delete_restore_async(home: &Path) {
    let home = home.to_path_buf();
    on_a_blocking_thread(move || delete_restore(&home)).await;
}

/// [`write_intent`] on a blocking thread.
pub async fn write_intent_async(home: &Path, i: &IntentRecord) -> io::Result<()> {
    let (home, i) = (home.to_path_buf(), i.clone());
    on_a_blocking_thread(move || write_intent(&home, &i)).await.unwrap_or_else(|| Err(did_not_finish()))
}

/// [`write_records`] on a blocking thread.
pub async fn write_records_async(
    home: &Path,
    r: &RestoreRecord,
    i: &IntentRecord,
) -> io::Result<()> {
    let (home, r, i) = (home.to_path_buf(), r.clone(), i.clone());
    on_a_blocking_thread(move || write_records(&home, &r, &i))
        .await
        .unwrap_or_else(|| Err(did_not_finish()))
}

/// [`read_intent`] on a blocking thread. `None` also when the thread died.
pub async fn read_intent_async(home: &Path) -> Option<IntentRecord> {
    let home = home.to_path_buf();
    on_a_blocking_thread(move || read_intent(&home)).await.flatten()
}

/// [`delete_intent`] on a blocking thread.
pub async fn delete_intent_async(home: &Path) {
    let home = home.to_path_buf();
    on_a_blocking_thread(move || delete_intent(&home)).await;
}

/// [`rollback_files`] on a blocking thread.
pub async fn rollback_files_async(home: &Path, intent: &IntentRecord) -> io::Result<()> {
    let (home, intent) = (home.to_path_buf(), intent.clone());
    on_a_blocking_thread(move || rollback_files(&home, &intent))
        .await
        .unwrap_or_else(|| Err(did_not_finish()))
}

/// Reads one of the two records. A file that is there but does not parse is left exactly as it
/// is: it is the only copy of what a crash interrupted, and a rewrite would lose it.
fn read_record<T: DeserializeOwned>(home: &Path, name: &str) -> Option<T> {
    let path = home.join(name);
    let bytes = match paths::read_checked(&path) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return None,
        Err(e) => {
            tracing::warn!(
                path = %path.display(), error = %e,
                "{name} could not be read; it is left on disk and nothing is treated as held"
            );
            return None;
        }
    };
    let bytes = crate::storage::without_bom(&bytes);
    if crate::storage::is_blank(bytes) {
        tracing::warn!(
            path = %path.display(),
            "{name} is empty; it is left on disk and nothing is treated as held"
        );
        return None;
    }
    match serde_json::from_slice(bytes) {
        Ok(value) => Some(value),
        Err(e) => {
            tracing::warn!(
                path = %path.display(), error = %e,
                "{name} did not parse; it is left on disk and nothing is treated as held"
            );
            None
        }
    }
}

/// Deletes one of the two records. A file that is already gone is not an error; one that will
/// not go is logged, because the next start replays it.
fn delete_file(home: &Path, name: &str) {
    let path = home.join(name);
    match std::fs::remove_file(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => tracing::warn!(
            path = %path.display(), error = %e,
            "{name} could not be deleted; the next start replays it"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A temp home of its own for one test.
    fn temp_home(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("canvas-rgb-chain-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_restore_record_round_trips_and_deletes() {
        let home = temp_home("restore-round-trip");
        assert!(read_restore(&home).is_none(), "no file reads as no record");
        let record =
            RestoreRecord { device_id: DeviceId("openrgb:mb".into()), zone_index: 3, leds: 48 };
        write_restore(&home, &record).unwrap();
        assert_eq!(read_restore(&home), Some(record));
        delete_restore(&home);
        assert!(!home.join(CHAIN_RESTORE_FILE).exists());
        assert!(read_restore(&home).is_none());
        // Deleting what is not there is not an error either.
        delete_restore(&home);
    }

    #[test]
    fn an_unreadable_restore_record_reads_as_none_and_is_left_on_disk() {
        let home = temp_home("restore-unreadable");
        let path = home.join(CHAIN_RESTORE_FILE);
        let wrecked = b"{ this is not a restore record";
        std::fs::write(&path, wrecked).unwrap();
        assert!(read_restore(&home).is_none());
        assert_eq!(std::fs::read(&path).unwrap(), wrecked, "the file is left exactly as it was");
    }

    #[test]
    fn an_intent_record_round_trips() {
        let home = temp_home("intent-round-trip");
        assert!(read_intent(&home).is_none(), "no file reads as no record");
        let record = IntentRecord {
            device_id: DeviceId("openrgb:mb".into()),
            zone_index: 2,
            restore_leds: 48,
            final_leds: 16,
            snapshot: "20260101-120000-before-chain-commit".into(),
            files_restored: false,
        };
        write_intent(&home, &record).unwrap();
        assert_eq!(read_intent(&home), Some(record));
        delete_intent(&home);
        assert!(!home.join(CHAIN_INTENT_FILE).exists());
        assert!(read_intent(&home).is_none());
        delete_intent(&home);
    }

    /// #681: a commit writes the setup's restore record and its intent as one set. Failing the
    /// intent leaves the record the setup wrote and no new intent; failing the restore leaves
    /// both as they were too, and a successful set publishes both.
    #[test]
    fn the_commit_records_are_one_set() {
        let home = temp_home("records-set");
        let restore =
            RestoreRecord { device_id: DeviceId("openrgb:mb".into()), zone_index: 0, leds: 48 };
        write_restore(&home, &restore).unwrap();
        let before = std::fs::read(home.join(CHAIN_RESTORE_FILE)).unwrap();
        let intent = IntentRecord {
            device_id: DeviceId("openrgb:mb".into()),
            zone_index: 0,
            restore_leds: 48,
            final_leds: 16,
            snapshot: "20260101-120000-before-chain-commit".into(),
            files_restored: false,
        };
        let gate = storage::write_gate_in(&home);

        gate.fail_write_of(home.join(CHAIN_INTENT_FILE));
        let error = write_records(&home, &restore, &intent).expect_err("the intent write fails");
        assert!(
            error.to_string().contains(CHAIN_INTENT_FILE),
            "the error names the file that failed: {error}"
        );
        assert_eq!(
            std::fs::read(home.join(CHAIN_RESTORE_FILE)).unwrap(),
            before,
            "the restore record holds the bytes the setup wrote"
        );
        assert!(!home.join(CHAIN_INTENT_FILE).exists(), "no intent is left behind");

        gate.fail_write_of(home.join(CHAIN_RESTORE_FILE));
        let error = write_records(&home, &restore, &intent).expect_err("the restore write fails");
        assert!(
            error.to_string().contains(CHAIN_RESTORE_FILE),
            "the error names the file that failed: {error}"
        );
        assert_eq!(
            std::fs::read(home.join(CHAIN_RESTORE_FILE)).unwrap(),
            before,
            "the restore record is as it was after the first failure too"
        );
        assert!(!home.join(CHAIN_INTENT_FILE).exists(), "no intent is left behind either");

        write_records(&home, &restore, &intent).unwrap();
        assert_eq!(read_restore(&home), Some(restore.clone()));
        assert_eq!(read_intent(&home), Some(intent.clone()));
        delete_intent(&home);
        delete_restore(&home);
        assert!(!home.join(CHAIN_RESTORE_FILE).exists());
        assert!(!home.join(CHAIN_INTENT_FILE).exists());
    }

    /// #681: the rollback writes `lights.json`, `scenes.json` and `zones.json` as one set. A
    /// failure on `zones.json` used to leave the first two restored beside a zones file from the
    /// interrupted commit; it now leaves all three as they were.
    #[test]
    fn a_restore_that_fails_on_its_third_file_puts_none_of_them_back() {
        let home = temp_home("restore-set");
        let lights = br#"{"schema_version":1,"lights":[]}"#;
        let scenes = br#"{"schema_version":1,"active":"default","scenes":[]}"#;
        let zones = br#"{"schema_version":1,"sizes":{}}"#;
        std::fs::write(home.join(LIGHTS_FILE), lights).unwrap();
        std::fs::write(home.join(SCENES_FILE), scenes).unwrap();
        std::fs::write(home.join(ZONES_FILE), zones).unwrap();
        let dir = storage::snapshot(&home, "before-chain-commit").unwrap();
        let name = dir.file_name().unwrap().to_str().unwrap().to_string();

        // The interrupted commit changed all three.
        let changed_lights = br#"{"schema_version":1,"lights":[{"id":"chain"}]}"#;
        let changed_scenes = br#"{"schema_version":1,"active":"chain","scenes":[]}"#;
        let changed_zones = br#"{"schema_version":1,"sizes":{"openrgb:mb":{"0":30}}}"#;
        std::fs::write(home.join(LIGHTS_FILE), changed_lights).unwrap();
        std::fs::write(home.join(SCENES_FILE), changed_scenes).unwrap();
        std::fs::write(home.join(ZONES_FILE), changed_zones).unwrap();

        let gate = storage::write_gate_in(&home);
        gate.fail_write_of(home.join(ZONES_FILE));
        let error =
            restore_files_from_snapshot(&home, &name).expect_err("the third file write fails");

        assert_eq!(
            std::fs::read(home.join(LIGHTS_FILE)).unwrap(),
            changed_lights,
            "lights.json is not put back alone"
        );
        assert_eq!(
            std::fs::read(home.join(SCENES_FILE)).unwrap(),
            changed_scenes,
            "scenes.json is not put back alone"
        );
        assert_eq!(
            std::fs::read(home.join(ZONES_FILE)).unwrap(),
            changed_zones,
            "zones.json keeps the interrupted commit's bytes too"
        );
        assert!(error.to_string().contains(ZONES_FILE), "the error names the file: {error}");
    }

    /// #681 review: a file the snapshot lacks (the interrupted commit created it) is removed only
    /// after the restores land. A failed set used to remove it first and leave the mixed state
    /// this issue prevents. A file the snapshot recorded as skipped stays untouched.
    #[test]
    fn a_restore_that_fails_before_its_set_keeps_the_extra_file_and_a_skipped_file() {
        let home = temp_home("restore-set-removal");
        let lights = br#"{"schema_version":1,"lights":[]}"#;
        let scenes = br#"{"schema_version":1,"active":"default","scenes":[]}"#;
        std::fs::write(home.join(LIGHTS_FILE), lights).unwrap();
        std::fs::write(home.join(SCENES_FILE), scenes).unwrap();
        let dir = storage::snapshot(&home, "before-chain-commit").unwrap();
        let name = dir.file_name().unwrap().to_str().unwrap().to_string();
        // The snapshot could not capture scenes.json: it is a file a restore leaves alone.
        std::fs::remove_file(dir.join(SCENES_FILE)).unwrap();
        let skips =
            std::collections::BTreeMap::from([(SCENES_FILE.to_string(), "held".to_string())]);
        std::fs::write(
            dir.join(storage::SNAPSHOT_SKIPS_FILE),
            serde_json::to_vec(&skips).unwrap(),
        )
        .unwrap();

        // The interrupted commit: new lights and scenes, and a zones.json it created.
        let changed_lights = br#"{"schema_version":1,"lights":[{"id":"chain"}]}"#;
        let changed_scenes = br#"{"schema_version":1,"active":"chain","scenes":[]}"#;
        let changed_zones = br#"{"schema_version":1,"sizes":{"openrgb:mb":{"0":30}}}"#;
        std::fs::write(home.join(LIGHTS_FILE), changed_lights).unwrap();
        std::fs::write(home.join(SCENES_FILE), changed_scenes).unwrap();
        std::fs::write(home.join(ZONES_FILE), changed_zones).unwrap();

        let gate = storage::write_gate_in(&home);
        gate.fail_write_of(home.join(LIGHTS_FILE));
        let error =
            restore_files_from_snapshot(&home, &name).expect_err("the lights write fails");

        assert_eq!(
            std::fs::read(home.join(LIGHTS_FILE)).unwrap(),
            changed_lights,
            "lights.json keeps the interrupted commit's bytes"
        );
        assert_eq!(
            std::fs::read(home.join(SCENES_FILE)).unwrap(),
            changed_scenes,
            "the skipped file is left exactly as it is"
        );
        assert_eq!(
            std::fs::read(home.join(ZONES_FILE)).expect("zones.json still exists"),
            changed_zones,
            "a file the failed set never put back is not removed"
        );
        assert!(
            home.join(ZONES_FILE).exists(),
            "zones.json was not removed before the set write"
        );
        assert!(error.to_string().contains(LIGHTS_FILE), "the error names the file: {error}");
    }

    /// #681 review: when a removal fails after the restores landed, the error names the file and
    /// the restored set stays; the rollback is not undone.
    #[cfg(windows)]
    #[test]
    fn a_removal_that_fails_after_the_set_names_the_file_and_keeps_the_set() {
        use std::os::windows::fs::OpenOptionsExt;
        let home = temp_home("restore-set-removal-fails");
        let lights = br#"{"schema_version":1,"lights":[]}"#;
        let scenes = br#"{"schema_version":1,"active":"default","scenes":[]}"#;
        std::fs::write(home.join(LIGHTS_FILE), lights).unwrap();
        std::fs::write(home.join(SCENES_FILE), scenes).unwrap();
        let dir = storage::snapshot(&home, "before-chain-commit").unwrap();
        let name = dir.file_name().unwrap().to_str().unwrap().to_string();
        let changed_lights = br#"{"schema_version":1,"lights":[{"id":"chain"}]}"#;
        let changed_scenes = br#"{"schema_version":1,"active":"chain","scenes":[]}"#;
        let changed_zones = br#"{"schema_version":1,"sizes":{"openrgb:mb":{"0":30}}}"#;
        std::fs::write(home.join(LIGHTS_FILE), changed_lights).unwrap();
        std::fs::write(home.join(SCENES_FILE), changed_scenes).unwrap();
        let zones_path = home.join(ZONES_FILE);
        std::fs::write(&zones_path, changed_zones).unwrap();
        // A held file cannot be deleted.
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&zones_path)
            .expect("the file is held");

        let error = restore_files_from_snapshot(&home, &name)
            .expect_err("the removal of zones.json fails");
        let text = error.to_string();
        assert!(text.contains(ZONES_FILE), "the error names the file it could not remove: {text}");
        assert_eq!(
            std::fs::read(home.join(LIGHTS_FILE)).unwrap(),
            lights,
            "the set landed: lights.json is back"
        );
        assert_eq!(
            std::fs::read(home.join(SCENES_FILE)).unwrap(),
            scenes,
            "the set landed: scenes.json is back"
        );
        assert!(
            zones_path.exists(),
            "the file that could not be removed is still there"
        );
        drop(held);
        assert_eq!(
            std::fs::read(&zones_path).unwrap(),
            changed_zones,
            "the file that could not be removed keeps its bytes"
        );
    }

    #[test]
    fn restore_files_from_snapshot_puts_back_all_three_files() {
        let home = temp_home("restore-files");
        let lights = br#"{"schema_version":1,"lights":[]}"#;
        let scenes = br#"{"schema_version":1,"active":"default","scenes":[]}"#;
        let zones = br#"{"schema_version":1,"sizes":{}}"#;
        std::fs::write(home.join(LIGHTS_FILE), lights).unwrap();
        std::fs::write(home.join(SCENES_FILE), scenes).unwrap();
        std::fs::write(home.join(ZONES_FILE), zones).unwrap();
        std::fs::write(home.join("other.txt"), b"not a file a chain touches").unwrap();

        // The snapshot the commit takes, through the same call the commit makes.
        let dir = storage::snapshot(&home, "before-chain-commit").unwrap();
        let name = dir.file_name().unwrap().to_str().unwrap().to_string();

        // Every file changes after the snapshot.
        std::fs::write(home.join(LIGHTS_FILE), b"changed lights").unwrap();
        std::fs::write(home.join(SCENES_FILE), b"changed scenes").unwrap();
        std::fs::write(home.join(ZONES_FILE), b"changed zones").unwrap();
        std::fs::write(home.join("other.txt"), b"changed too, but no chain owns it").unwrap();

        restore_files_from_snapshot(&home, &name).unwrap();
        assert_eq!(std::fs::read(home.join(LIGHTS_FILE)).unwrap(), lights, "lights.json is back");
        assert_eq!(std::fs::read(home.join(SCENES_FILE)).unwrap(), scenes, "scenes.json is back");
        assert_eq!(std::fs::read(home.join(ZONES_FILE)).unwrap(), zones, "zones.json is back");
        assert_eq!(
            std::fs::read(home.join("other.txt")).unwrap(),
            b"changed too, but no chain owns it",
            "a file outside the three is not touched"
        );
    }

    #[test]
    fn a_file_the_snapshot_lacks_is_removed() {
        let home = temp_home("restore-lacks");
        let lights = br#"{"schema_version":1,"lights":[]}"#;
        std::fs::write(home.join(LIGHTS_FILE), lights).unwrap();
        let dir = storage::snapshot(&home, "before-chain-commit").unwrap();
        let name = dir.file_name().unwrap().to_str().unwrap().to_string();

        // A zones.json the snapshot never held: home must go back to having none.
        std::fs::write(home.join(ZONES_FILE), b"written after the snapshot").unwrap();
        restore_files_from_snapshot(&home, &name).unwrap();
        assert!(!home.join(ZONES_FILE).exists(), "the file is gone again, as it was");
        assert_eq!(std::fs::read(home.join(LIGHTS_FILE)).unwrap(), lights);
    }

    /// #632 review: a file the snapshot recorded as skipped (it could not be read) is left as it
    /// is by a restore, never deleted or replaced with an empty one.
    /// #909 A-028: a snapshot folder that is gone changes nothing: the three live files stay as
    /// they are instead of being read as "the snapshot did not have them" and removed.
    #[test]
    fn a_restore_with_no_snapshot_folder_changes_nothing() {
        let home = temp_home("restore-missing-folder");
        let lights = br#"{"schema_version":1,"lights":[{"id":"kept"}]}"#;
        let scenes = br#"{"schema_version":1,"active":"s","scenes":[{"id":"s","name":"S","rev":1}]}"#;
        let zones = br#"{"schema_version":1,"sizes":{"openrgb:board":{"0":48}}}"#;
        std::fs::write(home.join(LIGHTS_FILE), lights).unwrap();
        std::fs::write(home.join(SCENES_FILE), scenes).unwrap();
        std::fs::write(home.join(ZONES_FILE), zones).unwrap();

        let error = restore_files_from_snapshot(&home, "20260101T120000-before-chain-setup")
            .expect_err("a missing snapshot folder is an error");
        assert!(error.to_string().contains("missing"), "{error}");
        assert_eq!(std::fs::read(home.join(LIGHTS_FILE)).unwrap(), lights);
        assert_eq!(std::fs::read(home.join(SCENES_FILE)).unwrap(), scenes);
        assert_eq!(std::fs::read(home.join(ZONES_FILE)).unwrap(), zones);
    }

    #[test]
    fn a_file_the_snapshot_recorded_as_skipped_is_left_alone_by_a_restore() {
        let home = temp_home("restore-skipped");
        let lights = br#"{"schema_version":1,"lights":[]}"#;
        std::fs::write(home.join(LIGHTS_FILE), lights).unwrap();
        let dir = storage::snapshot(&home, "before-chain-commit").unwrap();
        let name = dir.file_name().unwrap().to_str().unwrap().to_string();

        // The snapshot says it could not capture lights.json, so the copy is not there.
        std::fs::remove_file(dir.join(LIGHTS_FILE)).unwrap();
        let skips = std::collections::BTreeMap::from([(LIGHTS_FILE.to_string(), "held".to_string())]);
        std::fs::write(dir.join(storage::SNAPSHOT_SKIPS_FILE), serde_json::to_vec(&skips).unwrap())
            .unwrap();

        // A newer save is on disk, and a zones.json appeared after the snapshot.
        let newer = br#"{"schema_version":1,"lights":[{"id":"newer"}]}"#;
        std::fs::write(home.join(LIGHTS_FILE), newer).unwrap();
        std::fs::write(home.join(ZONES_FILE), b"appeared after the snapshot").unwrap();

        restore_files_from_snapshot(&home, &name).unwrap();
        assert_eq!(
            std::fs::read(home.join(LIGHTS_FILE)).unwrap(),
            newer,
            "the skipped file is left exactly as it is"
        );
        assert!(
            !home.join(ZONES_FILE).exists(),
            "a file that was not skipped and is absent from the snapshot is still removed"
        );
    }

    /// Review round 2 #980: a snapshot can legitimately lack a file it never had (#681),
    /// including one taken by 0.24.0 with no skip record: it still holds one of the three files.
    /// A folder with none of them and no skip entry is empty (contents deleted by hand), and a
    /// damaged skip record cannot be trusted.
    #[test]
    fn a_snapshot_with_a_file_or_a_valid_skip_is_recoverable_and_an_empty_or_damaged_one_is_not() {
        let home = temp_home("snapshot-state");
        std::fs::write(home.join(LIGHTS_FILE), br#"{"schema_version":1,"lights":[]}"#).unwrap();
        let dir = storage::snapshot(&home, "before-chain-setup").unwrap();
        let name = dir.file_name().unwrap().to_str().unwrap().to_string();
        assert_eq!(
            snapshot_state(&home, &name),
            SnapshotState::Recoverable,
            "a 0.24.0 snapshot with only lights.json and no skip record restores"
        );
        assert_eq!(
            snapshot_state(&home, "20260101T120000-none"),
            SnapshotState::Missing
        );

        let empty = paths::backups_dir_in(&home).join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        assert_eq!(snapshot_state(&home, "empty"), SnapshotState::Empty);

        let other = paths::backups_dir_in(&home).join("other-only");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("config.toml"), b"x").unwrap();
        assert_eq!(
            snapshot_state(&home, "other-only"),
            SnapshotState::Empty,
            "a file outside the three does not make a snapshot restorable"
        );

        // A valid skip record accounts for a file it could not capture.
        std::fs::remove_file(dir.join(LIGHTS_FILE)).unwrap();
        let skips: std::collections::BTreeMap<String, String> =
            std::collections::BTreeMap::from([(LIGHTS_FILE.to_string(), "held".to_string())]);
        std::fs::write(
            dir.join(storage::SNAPSHOT_SKIPS_FILE),
            serde_json::to_vec(&skips).unwrap(),
        )
        .unwrap();
        assert_eq!(snapshot_state(&home, &name), SnapshotState::Recoverable);

        // One that another program holds for a moment is retried at the next start, not given up.
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let held = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(dir.join(storage::SNAPSHOT_SKIPS_FILE))
                .unwrap();
            assert_eq!(snapshot_state(&home, &name), SnapshotState::Recoverable);
            assert!(restore_files_from_snapshot(&home, &name).is_err(), "nothing is restored while it is held");
            drop(held);
        }

        // A damaged skip record is no good.
        std::fs::write(dir.join(storage::SNAPSHOT_SKIPS_FILE), b"{ not json").unwrap();
        assert_eq!(snapshot_state(&home, &name), SnapshotState::SkipsUnreadable);
        let _ = std::fs::remove_dir_all(&home);
    }
}
