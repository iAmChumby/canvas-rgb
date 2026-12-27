//! A copy of the settings and effects on the first start of a different version, up or down
//! (#1104), and the restore that going back asks for.
//!
//! `version-backups\<stamp>-from-<version|earlier>\` holds every file a snapshot keeps, the effects
//! folder and `manifest.json`. It is built as `<name>.part` and renamed when it is whole, so a
//! start cut off halfway never leaves a folder that counts. It is apart from `backups\`, whose
//! pruning never touches it.
//!
//! `latest-<version>` names the copy made at the last change away from that version, and nothing
//! else is ever restored for it. It is removed before the next change away is copied, so a copy
//! that fails leaves no older one to be taken for it.
//!
//! `lock` is held for the whole start, so two starts at once cannot build in each other's folders.

use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

use crate::paths;
use crate::storage::{write_atomic, SNAPSHOT_KEEP};

/// What a copy folder says about itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// The version that wrote the copied files, when that is known for sure.
    pub from: Option<String>,
    /// The version that was starting.
    pub to: String,
    pub at: String,
    /// The order of the copies, which a clock that was set back cannot change.
    #[serde(default)]
    pub seq: u64,
    /// Every file in the copy, by its path from the settings folder.
    #[serde(default)]
    pub files: Vec<String>,
    /// Effects that are too big or could not be read, so the copy lacks them.
    #[serde(default)]
    pub left_out: Vec<String>,
}

/// The folder of copies, beside the settings.
const DIR: &str = "version-backups";
/// The version that last started with its copy made, as plain text.
const LAST_VERSION: &str = "last-version";
/// Left behind by a copy that failed: the app then ran over files nobody copied, so the next copy
/// does not know whose they are. A start of `last-version` makes them that version's again.
const MISSED: &str = "copy-missed";
const MANIFEST: &str = "manifest.json";
const LOCK: &str = "lock";
const NOT_PUT_BACK: &str = "Your settings from before the update were not put back.";
/// How long a second start waits for the first one's copy. With [`EFFECTS_TIME`] it stays under
/// the 30 s the service gives a start to send its first heartbeat.
#[cfg(not(test))]
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
#[cfg(test)]
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
const EFFECTS: &str = "effects";
/// What a rollback writes: `{"version":"0.25.2"}`, the version it goes back to.
pub const RESTORE_REQUEST: &str = "restore-request.json";
const KEEP: usize = 5;
/// The time the effects get in a copy. Those that do not fit are left out and named, so a slow
/// disk cannot keep the background service from ever starting.
const EFFECTS_TIME: std::time::Duration = std::time::Duration::from_secs(10);

#[derive(Serialize, Deserialize)]
struct RestoreRequest {
    version: String,
    /// The version that asked, so that an update installed since makes the request stale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    from: Option<String>,
    /// Added here when the newer version's files have been copied: the folder to restore, or an
    /// empty name when there is none. A request without it replaces nothing, because nothing ran
    /// since this version last did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    copy: Option<String>,
}

fn read_request(home: &Path) -> io::Result<Option<RestoreRequest>> {
    let bytes = paths::read_checked(&home.join(RESTORE_REQUEST))?;
    Ok(bytes.and_then(|bytes| serde_json::from_slice(&bytes).ok()))
}

/// Notes in a request for `version` which copy it means, now that today's files are safe. This is
/// written before `last-version`, so a start cut off between the two does both again.
fn mark_request(home: &Path, version: &str) -> io::Result<()> {
    let Some(mut request) = read_request(home)? else {
        return Ok(());
    };
    if request.version != version || request.copy.is_some() {
        return Ok(());
    }
    let source = latest_from(home, version);
    let name = source.as_deref().and_then(Path::file_name);
    request.copy = Some(name.map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
    let bytes = serde_json::to_vec(&request).map_err(io::Error::other)?;
    write_atomic(&home.join(RESTORE_REQUEST), &bytes)
}

/// One thing about the copies the person has to know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub affected: String,
    pub cause: String,
    pub fix: String,
    /// Different for every note, so dismissing one does not hide the next.
    pub id: String,
}

static NOTES: std::sync::Mutex<Vec<(PathBuf, Note)>> = std::sync::Mutex::new(Vec::new());

/// Says where the copies are, when there is one.
fn say(home: &Path, affected: &str, cause: String) {
    let fix = if folders(home).is_empty() {
        "Check your settings in canvas-rgb."
    } else {
        "The copies are in the version-backups folder in canvas-rgb's settings folder."
    };
    say_with(home, affected, cause, fix);
}

fn say_with(home: &Path, affected: &str, cause: String, fix: &str) {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let id = format!("{}-{n}", now.as_nanos());
    let note = Note { affected: affected.into(), cause, fix: fix.into(), id };
    NOTES.lock().unwrap_or_else(|e| e.into_inner()).push((home.to_path_buf(), note));
}

/// What this run has to tell the person about `home`'s copies. Bare file names only.
pub fn notes(home: &Path) -> Vec<Note> {
    let all = NOTES.lock().unwrap_or_else(|e| e.into_inner());
    all.iter().filter(|(dir, _)| dir == home).map(|(_, note)| note.clone()).collect()
}

/// Call before anything reads or writes the settings: copies them if this version differs from
/// the last one that started, then does the restore a rollback asked for. Returns the new copy.
///
/// An error never stops the start. A copy that failed restores nothing, because restoring would
/// write over files that have no copy.
pub fn on_start(home: &Path, version: &str) -> io::Result<Option<PathBuf>> {
    on_start_within(home, version, EFFECTS_TIME)
}

fn on_start_within(
    home: &Path,
    version: &str,
    effects: std::time::Duration,
) -> io::Result<Option<PathBuf>> {
    let _lock = match lock(home) {
        Ok(Some(lock)) => Some(lock),
        // This version now runs over files it did not copy, like after a copy that failed.
        Ok(None) => {
            missed(home, version);
            say_with(
                home,
                "Your settings were not copied before this version started.",
                "Another program holds the version-backups folder, or an earlier start is still copying.".into(),
                "canvas-rgb tries the copy again the next time it starts.",
            );
            return Ok(None);
        }
        // The folder itself cannot be used: the copy fails below and says so.
        Err(error) => {
            tracing::warn!(%error, "the settings copies could not be locked");
            None
        }
    };
    drop_stale_request(home);
    let result = match copy_if_changed(home, version, std::time::Instant::now() + effects) {
        Ok(copied) => restore_if_asked(home, version).map(|()| copied),
        Err(e) => {
            say_with(
                home,
                "The copy of your settings was not finished before this version started.",
                "A file could not be read or written. The disk may be full, or another program may hold a file."
                    .into(),
                "canvas-rgb tries the copy again the next time it starts.",
            );
            if home.join(RESTORE_REQUEST).exists() && !waits(home, version) {
                drop_request(home);
                say(home, NOT_PUT_BACK, "Today's settings could not be copied first, so they were left as they are.".into());
            }
            Err(e)
        }
    };
    prune(home);
    result
}

/// Holds `lock` alone until dropped, which a crash also does. `None` when another start still
/// holds it after [`LOCK_WAIT`].
fn lock(home: &Path) -> io::Result<Option<std::fs::File>> {
    /// `ERROR_SHARING_VIOLATION`.
    const HELD: i32 = 32;
    let dir = home.join(DIR);
    std::fs::create_dir_all(&dir)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::share_mode(&mut options, 0);
    let deadline = std::time::Instant::now() + LOCK_WAIT;
    loop {
        match options.open(dir.join(LOCK)) {
            Ok(file) => return Ok(Some(file)),
            Err(e) if e.raw_os_error() == Some(HELD) => {}
            Err(e) => return Err(e),
        }
        if std::time::Instant::now() >= deadline {
            return Ok(None);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// A version as part of a file name.
fn label(version: &str) -> String {
    version
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' })
        .collect()
}

fn pointer(home: &Path, version: &str) -> PathBuf {
    home.join(DIR).join(format!("latest-{}", label(version)))
}

/// The copy made at the last change away from `version`, if it was made. Never an earlier one.
pub fn latest_from(home: &Path, version: &str) -> Option<PathBuf> {
    let name = paths::read_checked(&pointer(home, version)).ok()??;
    let path = home.join(DIR).join(String::from_utf8_lossy(&name).trim());
    (read_manifest(&path)?.from.as_deref() == Some(version)).then_some(path)
}

fn read_manifest(path: &Path) -> Option<Manifest> {
    serde_json::from_slice(&paths::read_checked(&path.join(MANIFEST)).ok()??).ok()
}

/// Every whole copy. A `.part` folder is a copy that was cut off.
fn folders(home: &Path) -> Vec<(Manifest, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(home.join(DIR)) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir() && !is_part(path))
        .filter_map(|path| Some((read_manifest(&path)?, path)))
        .collect()
}

fn is_part(path: &Path) -> bool {
    path.extension().is_some_and(|e| e == "part")
}

fn prune(home: &Path) {
    let mut all = folders(home);
    all.sort_by_key(|(manifest, _)| std::cmp::Reverse(manifest.seq));
    for (_, path) in all.into_iter().skip(KEEP) {
        if let Err(error) = std::fs::remove_dir_all(&path) {
            tracing::warn!(path = %path.display(), %error, "an old settings copy could not be removed");
        }
    }
}

/// Remembers a copy that was not made: the app is about to run over files nobody copied.
fn missed(home: &Path, version: &str) {
    let dir = home.join(DIR);
    // `version` runs over files nobody copied, so no earlier copy is what it last had; the same
    // goes for the version it took over from.
    for name in [Some(version.to_string()), read_name(&dir.join(LAST_VERSION))].into_iter().flatten() {
        let _ = std::fs::remove_file(pointer(home, &name));
    }
    if write_atomic(&dir.join(MISSED), version.as_bytes()).is_err() {
        // A full disk can still delete.
        if let Err(error) = std::fs::remove_file(dir.join(LAST_VERSION)) {
            tracing::warn!(%error, "the failed copy could not be recorded");
        }
    }
}

fn read_name(path: &Path) -> Option<String> {
    let bytes = paths::read_checked(path).ok()??;
    Some(String::from_utf8_lossy(&bytes).trim().to_string()).filter(|name| !name.is_empty())
}

fn copy_if_changed(home: &Path, version: &str, deadline: std::time::Instant) -> io::Result<Option<PathBuf>> {
    let dir = home.join(DIR);
    let last = paths::read_checked(&dir.join(LAST_VERSION))
        .map(|bytes| bytes.map(|b| String::from_utf8_lossy(&b).trim().to_string()).filter(|l| !l.is_empty()));
    match last {
        Ok(Some(last)) if last == version => match read_name(&dir.join(MISSED)) {
            // Another version started since and was not copied: the files are as it left them.
            Some(ran) if ran != version => copy(home, version, Some(last), deadline),
            _ => {
                let _ = std::fs::remove_file(dir.join(MISSED));
                Ok(None)
            }
        },
        Ok(last) => copy(home, version, last, deadline),
        Err(e) => {
            missed(home, version);
            Err(e)
        }
    }
}

fn copy(
    home: &Path,
    version: &str,
    last: Option<String>,
    deadline: std::time::Instant,
) -> io::Result<Option<PathBuf>> {
    let dir = home.join(DIR);
    std::fs::create_dir_all(&dir)?;
    // Under the lock, so a `.part` folder here is one that was cut off.
    for entry in std::fs::read_dir(&dir)?.flatten() {
        if is_part(&entry.path()) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
    let found = Found::read(home).inspect_err(|_| missed(home, version))?;
    // After a copy that was not made, the files are the ones the version that missed it left.
    // Its own retry cannot tell them from what it has changed since.
    let from = if dir.join(MISSED).exists() {
        read_name(&dir.join(MISSED)).filter(|ran| ran != version)
    } else {
        last.clone()
    };
    let newest = folders(home).into_iter().max_by_key(|(manifest, _)| manifest.seq);

    // This change has its copy already: recording it failed, or the start was cut off there. After
    // a missed copy the app has run since the newest one, so that one is not this change's.
    let missed_before = dir.join(MISSED).exists();
    if let Some((manifest, path)) = newest.as_ref().filter(|_| !missed_before) {
        if manifest.to == version && (from.is_none() || manifest.from == from) {
            if found.is_in(manifest, path) {
                record(home, version, manifest.from.as_deref(), path)?;
                return Ok(None);
            }
            // With `from` known, the files changed because this version ran since.
            if from.is_some() {
                record_version(home, version, from.as_deref())?;
                return Ok(None);
            }
        }
    }

    // Before the copy, so that one that fails leaves nothing older to restore.
    for left in [&last, &from].into_iter().flatten() {
        match std::fs::remove_file(pointer(home, left)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => {
                missed(home, version);
                return Err(e);
            }
            _ => {}
        }
    }

    let at = crate::storage::timestamp();
    let tag = from.as_deref().map(label).unwrap_or_else(|| "earlier".into());
    let name = (1u32..)
        .map(|n| match n {
            1 => format!("{at}-from-{tag}"),
            n => format!("{at}-from-{tag}-{n}"),
        })
        .find(|name| !dir.join(name).exists())
        .ok_or_else(|| io::Error::other("no free folder name"))?;
    let mut manifest = Manifest {
        from,
        to: version.to_string(),
        at,
        seq: newest.map_or(0, |(m, _)| m.seq) + 1,
        files: Vec::new(),
        left_out: Vec::new(),
    };
    let part = dir.join(format!("{name}.part"));
    let target = dir.join(&name);
    let copied = found
        .write_to(&part, &mut manifest, deadline)
        .and_then(|()| std::fs::rename(&part, &target));
    if let Err(e) = copied {
        let _ = std::fs::remove_dir_all(&part);
        missed(home, version);
        return Err(e);
    }
    // The miss is made good. Left behind, a failure to record this copy would have the next
    // start take another and call this version's files the older one's.
    let _ = std::fs::remove_file(dir.join(MISSED));
    record(home, version, manifest.from.as_deref(), &target)?;
    if !manifest.left_out.is_empty() {
        say(
            home,
            "Some effects were not copied before this version started.",
            format!("Too big, unreadable or too slow to copy: {}.", file_names(&manifest.left_out)),
        );
    }
    tracing::info!(copy = %name, "the settings were copied before this version uses them");
    Ok(Some(target))
}

/// Writes down that `copy` is what `from` left, and then that `version` has started.
fn record(home: &Path, version: &str, from: Option<&str>, copy: &Path) -> io::Result<()> {
    if let (Some(from), Some(name)) = (from, copy.file_name()) {
        write_atomic(&pointer(home, from), name.to_string_lossy().as_bytes())?;
    }
    mark_request(home, version)?;
    record_version(home, version, from)
}

/// A `last-version` that stays behind would have the next start take this version's files for
/// `from`'s, so it is removed; when even that fails, `from` keeps no copy to restore.
fn record_version(home: &Path, version: &str, from: Option<&str>) -> io::Result<()> {
    let dir = home.join(DIR);
    if let Err(e) = write_atomic(&dir.join(LAST_VERSION), version.as_bytes()) {
        if let (Err(_), Some(from)) = (std::fs::remove_file(dir.join(LAST_VERSION)), from) {
            let _ = std::fs::remove_file(pointer(home, from));
        }
        return Err(e);
    }
    let _ = std::fs::remove_file(dir.join(MISSED));
    Ok(())
}

fn file_names(paths: &[String]) -> String {
    const NAMED: usize = 10;
    let names: Vec<&str> = paths.iter().take(NAMED).map(|p| p.rsplit('/').next().unwrap_or(p)).collect();
    match paths.len().saturating_sub(NAMED) {
        0 => names.join(", "),
        more => format!("{} and {more} more", names.join(", ")),
    }
}

/// The settings as they are now, and where the effects are.
struct Found {
    files: Vec<(String, Vec<u8>)>,
    effects: Vec<(String, PathBuf)>,
    /// Effect folders that could not be listed.
    left_out: Vec<String>,
}

impl Found {
    /// A settings file that is there and cannot be read is an error: a copy with a hole in them
    /// must not count.
    fn read(root: &Path) -> io::Result<Self> {
        let mut files = Vec::new();
        for name in SNAPSHOT_KEEP {
            if let Some(bytes) = paths::read_checked(&root.join(name))? {
                files.push((name.to_string(), bytes));
            }
        }
        let mut effects = Vec::new();
        let mut left_out = Vec::new();
        let mut folders = vec![EFFECTS.to_string()];
        while let Some(folder) = folders.pop() {
            let entries = match std::fs::read_dir(root.join(&folder)) {
                Ok(entries) => entries,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(_) => {
                    left_out.push(folder);
                    continue;
                }
            };
            for entry in entries {
                let Ok(entry) = entry else {
                    left_out.push(folder.clone());
                    continue;
                };
                let relative = format!("{folder}/{}", entry.file_name().to_string_lossy());
                match entry.file_type() {
                    Ok(kind) if kind.is_dir() => folders.push(relative),
                    // A link is neither, and is not followed.
                    Ok(kind) if !kind.is_file() => {}
                    _ => effects.push((relative, entry.path())),
                }
            }
        }
        files.sort();
        effects.sort();
        Ok(Self { files, effects, left_out })
    }

    /// Writes the settings, then the effects until `deadline`. An effect that does not fit, is
    /// too big or cannot be read is left out and named.
    fn write_to(&self, part: &Path, manifest: &mut Manifest, deadline: std::time::Instant) -> io::Result<()> {
        std::fs::create_dir_all(part)?;
        let write = |relative: &str, bytes: &[u8]| {
            let target = part.join(relative);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
            write_atomic(&target, bytes)
        };
        for (relative, bytes) in &self.files {
            write(relative, bytes)?;
            manifest.files.push(relative.clone());
        }
        manifest.left_out = self.left_out.clone();
        for (relative, path) in &self.effects {
            if std::time::Instant::now() >= deadline {
                manifest.left_out.push(relative.clone());
                continue;
            }
            // `read_checked` refuses what is over the size every saved file is held to.
            match paths::read_checked(path) {
                Ok(Some(bytes)) => {
                    write(relative, &bytes)?;
                    manifest.files.push(relative.clone());
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(file = %relative, %error, "an effect is left out of the settings copy");
                    manifest.left_out.push(relative.clone());
                }
            }
        }
        manifest.left_out.sort();
        let bytes = serde_json::to_vec_pretty(manifest).map_err(io::Error::other)?;
        write_atomic(&part.join(MANIFEST), &bytes)
    }

    /// Whether `copy` holds what is here now.
    fn is_in(&self, manifest: &Manifest, copy: &Path) -> bool {
        let here: std::collections::BTreeMap<&str, Option<&PathBuf>> = self
            .files
            .iter()
            .map(|(name, _)| (name.as_str(), None))
            .chain(self.effects.iter().map(|(name, path)| (name.as_str(), Some(path))))
            .chain(self.left_out.iter().map(|name| (name.as_str(), None)))
            .collect();
        let held: std::collections::BTreeSet<&str> =
            manifest.files.iter().chain(&manifest.left_out).map(String::as_str).collect();
        here.len() == held.len()
            && here.keys().all(|name| held.contains(name))
            && manifest.files.iter().all(|name| {
                let now = match here.get(name.as_str()) {
                    Some(Some(path)) => std::fs::read(path).ok(),
                    _ => self.files.iter().find(|(n, _)| n == name).map(|(_, bytes)| bytes.clone()),
                };
                now.is_some() && std::fs::read(copy.join(name)).ok() == now
            })
    }
}

fn drop_request(home: &Path) {
    if let Err(error) = std::fs::remove_file(home.join(RESTORE_REQUEST)) {
        tracing::warn!(%error, "the restore request could not be removed");
    }
}

/// How long a request waits to be taken up.
const REQUEST_TIME: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Drops a request that nobody took up in time, whichever version is starting. One that already
/// names its copy was taken up: a restore that was cut off is finished.
fn drop_stale_request(home: &Path) {
    let Ok(written) = std::fs::metadata(home.join(RESTORE_REQUEST)).and_then(|m| m.modified()) else {
        return;
    };
    if matches!(read_request(home), Ok(Some(RestoreRequest { copy: Some(_), .. }))) {
        return;
    }
    // A clock that was set back must not keep a request for ever.
    let ahead = written.duration_since(std::time::SystemTime::now()).unwrap_or_default();
    if written.elapsed().is_ok_and(|age| age >= REQUEST_TIME) || ahead > std::time::Duration::from_secs(5 * 60) {
        drop_request(home);
        say(home, NOT_PUT_BACK, "The request to put them back was too old, or dated in the future.".into());
    }
}

/// Whether the request is for an older version than this one and is still on its way there: the
/// newer version may start again while Setup runs. It does not wait past an installed update.
fn waits(home: &Path, version: &str) -> bool {
    let Ok(Some(request)) = read_request(home) else {
        return false;
    };
    let older = match (semver::Version::parse(&request.version), semver::Version::parse(version)) {
        (Ok(asked), Ok(own)) => asked < own,
        _ => false,
    };
    older && request.from.is_none_or(|from| from == version)
}

/// The request goes only after the files have landed, so a start cut off halfway through does the
/// whole restore again. A restore that answers with an error drops it too: doing it on some later
/// start would write over whatever the person changed meanwhile. It is never dropped in silence.
fn restore_if_asked(home: &Path, version: &str) -> io::Result<()> {
    if !home.join(RESTORE_REQUEST).exists() || waits(home, version) {
        return Ok(());
    }
    let unreadable = "The request to put them back could not be read.";
    let done = match read_request(home) {
        Ok(Some(RestoreRequest { version: asked, copy, .. })) if asked == version => match copy {
            Some(copy) => restore(home, version, &copy),
            None => {
                let cause = "No other version of canvas-rgb has recorded a start since this one, so there was nothing to put back.";
                say(home, NOT_PUT_BACK, cause.into());
                Ok(())
            }
        },
        Ok(Some(request)) => {
            let cause = format!("They were meant for version {}, and this is {version}.", request.version);
            say(home, NOT_PUT_BACK, cause);
            Ok(())
        }
        Ok(None) => {
            say(home, NOT_PUT_BACK, unreadable.into());
            Ok(())
        }
        Err(e) => {
            say(home, NOT_PUT_BACK, unreadable.into());
            Err(e)
        }
    };
    drop_request(home);
    done
}

fn restore(home: &Path, version: &str, copy: &str) -> io::Result<()> {
    let source = home.join(DIR).join(copy);
    let manifest = read_manifest(&source).filter(|m| !copy.is_empty() && m.from.as_deref() == Some(version));
    let Some(manifest) = manifest else {
        say(home, NOT_PUT_BACK, "There is no copy of them.".into());
        return Ok(());
    };
    // Read all of it before anything is written.
    let read: io::Result<Vec<(PathBuf, Vec<u8>)>> = manifest
        .files
        .iter()
        .map(|name| Ok((home.join(name), std::fs::read(source.join(name))?)))
        .collect();
    let files = match read {
        Ok(files) if !files.is_empty() => files,
        _ => {
            say(home, NOT_PUT_BACK, "The copy of them is not complete.".into());
            return Ok(());
        }
    };
    // Only what differs: most effects did not change, and a long write could outlast the start.
    let files: Vec<(PathBuf, Vec<u8>)> = files
        .into_iter()
        .filter(|(target, bytes)| std::fs::read(target).ok().as_ref() != Some(bytes))
        .collect();
    let attempt = (|| -> io::Result<()> {
        for (target, _) in &files {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let before: Vec<Option<Vec<u8>>> =
            files.iter().map(|(target, _)| std::fs::read(target).ok()).collect();
        let written = crate::storage::write_set(&files);
        if written.is_err() {
            // The set writer puts back what it replaced. Name what it could not.
            let changed: Vec<String> = files
                .iter()
                .zip(&before)
                .filter(|((target, _), was)| std::fs::read(target).ok() != **was)
                .filter_map(|((target, _), _)| Some(target.file_name()?.to_string_lossy().into_owned()))
                .collect();
            if changed.is_empty() {
                say(home, NOT_PUT_BACK, "A file could not be written, so every file was left as it was.".into());
            } else {
                say(
                    home,
                    "Your settings are a mix of two versions.",
                    format!(
                        "Putting back the earlier settings stopped halfway. These are now the earlier ones: {}.",
                        changed.join(", ")
                    ),
                );
            }
        } else {
            tracing::info!("the settings from before the update are back");
            if !manifest.left_out.is_empty() {
                say(
                    home,
                    "Some effects were not put back.",
                    format!("The copy does not hold them: {}.", file_names(&manifest.left_out)),
                );
            }
        }
        written
    })();
    if let Err(e) = &attempt {
        tracing::error!(error = %e, "the earlier settings could not be put back");
        if !notes(home).iter().any(|n| n.affected.contains("put back") || n.affected.contains("mix")) {
            say(home, NOT_PUT_BACK, "Its folders could not be made.".into());
        }
    }
    attempt
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh settings folder of its own, removed when the test ends.
    struct Home(PathBuf);

    impl Home {
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn home() -> Home {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("canvas-rgb-version-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("effects")).unwrap();
        std::fs::write(dir.join("config.toml"), "v1").unwrap();
        std::fs::write(dir.join("effects").join("fire.html"), "fire").unwrap();
        Home(dir)
    }

    fn copies(home: &Path) -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(home.join("version-backups")) else { return Vec::new() };
        entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()
    }

    fn manifest(dir: &Path) -> Manifest {
        serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).unwrap()).unwrap()
    }

    fn read(path: PathBuf) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    fn ask_restore(home: &Path, version: &str) {
        std::fs::write(home.join("restore-request.json"), format!(r#"{{"version":"{version}"}}"#)).unwrap();
    }

    #[test]
    fn the_first_start_copies_once_and_restarts_copy_nothing() {
        let dir = home();
        let copy = on_start(dir.path(), "1.0.0").unwrap().expect("a copy");
        assert_eq!(manifest(&copy).from, None);
        assert_eq!(read(copy.join("config.toml")), "v1");
        assert_eq!(read(copy.join("effects").join("fire.html")), "fire");
        for _ in 0..30 {
            assert_eq!(on_start(dir.path(), "1.0.0").unwrap(), None);
        }
        assert_eq!(copies(dir.path()).len(), 1);
    }

    #[test]
    fn another_version_up_or_down_copies_what_the_last_one_wrote() {
        let dir = home();
        on_start(dir.path(), "1.0.0").unwrap();
        let up = on_start(dir.path(), "1.1.0").unwrap().expect("a copy");
        assert_eq!(manifest(&up).from.as_deref(), Some("1.0.0"));
        let down = on_start(dir.path(), "1.0.0").unwrap().expect("a copy");
        assert_eq!(manifest(&down).from.as_deref(), Some("1.1.0"));
        assert_eq!(latest_from(dir.path(), "1.0.0"), Some(up));
    }

    #[test]
    fn five_copies_are_kept_and_the_other_backups_are_not_touched() {
        let dir = home();
        std::fs::create_dir_all(dir.path().join("backups").join("20260101-000000-startup")).unwrap();
        for n in 0..7 {
            on_start(dir.path(), &format!("1.{n}.0")).unwrap();
        }
        assert_eq!(copies(dir.path()).len(), 5);
        assert!(latest_from(dir.path(), "1.0.0").is_none() && latest_from(dir.path(), "1.5.0").is_some());
        assert!(dir.path().join("backups").join("20260101-000000-startup").exists());
    }

    #[cfg(windows)]
    #[test]
    fn a_copy_that_fails_counts_for_nothing_and_is_never_called_the_old_versions() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = home();
        on_start(dir.path(), "1.0.0").unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(dir.path().join("config.toml"))
            .unwrap();
        on_start(dir.path(), "1.1.0").expect_err("a held file");
        assert_eq!(read(dir.path().join("version-backups").join("last-version")), "1.0.0");
        assert_eq!(copies(dir.path()).len(), 1, "no half copy is left");
        assert!(!notes(dir.path()).is_empty(), "the person is told");
        drop(held);
        // 1.1.0 ran without a copy, so what is here now is not known to be 1.0.0's.
        let later = on_start(dir.path(), "1.1.0").unwrap().expect("a copy");
        assert_eq!(manifest(&later).from, None);
        assert_eq!(latest_from(dir.path(), "1.0.0"), None);
    }

    #[test]
    fn a_copy_cut_off_halfway_never_counts() {
        let dir = home();
        let part = dir.path().join("version-backups").join("x-from-1.0.0.part");
        std::fs::create_dir_all(&part).unwrap();
        std::fs::write(part.join("manifest.json"), r#"{"from":"1.0.0","to":"1.1.0","at":"x"}"#).unwrap();
        assert_eq!(latest_from(dir.path(), "1.0.0"), None);
        on_start(dir.path(), "1.1.0").unwrap();
        assert!(!part.exists());
    }

    /// 1.0.0 ran, then 1.1.0 changed things, and now 1.0.0 is back with a restore request.
    fn gone_back() -> Home {
        let dir = home();
        on_start(dir.path(), "1.0.0").unwrap();
        on_start(dir.path(), "1.1.0").unwrap();
        std::fs::write(dir.path().join("config.toml"), "v2").unwrap();
        std::fs::write(dir.path().join("zones.json"), "new file").unwrap();
        std::fs::write(dir.path().join("effects").join("fire.html"), "fire 2").unwrap();
        std::fs::write(dir.path().join("effects").join("new.html"), "added").unwrap();
        ask_restore(dir.path(), "1.0.0");
        dir
    }

    #[test]
    fn going_back_puts_the_old_settings_back_and_keeps_both_copies() {
        let dir = gone_back();
        let copy = on_start(dir.path(), "1.0.0").unwrap().expect("a copy of 1.1.0's files");
        assert_eq!(read(dir.path().join("config.toml")), "v1");
        assert_eq!(read(dir.path().join("effects").join("fire.html")), "fire");
        assert_eq!(read(dir.path().join("effects").join("new.html")), "added");
        assert_eq!(read(dir.path().join("zones.json")), "new file", "a file the copy lacks stays");
        assert_eq!(read(copy.join("config.toml")), "v2");
        assert!(!dir.path().join("restore-request.json").exists());
    }

    #[test]
    fn a_request_for_another_version_is_dropped_and_changes_nothing() {
        let dir = gone_back();
        ask_restore(dir.path(), "2.0.0");
        on_start(dir.path(), "1.0.0").unwrap();
        assert_eq!(read(dir.path().join("config.toml")), "v2");
        assert!(!dir.path().join("restore-request.json").exists());
    }

    #[test]
    fn a_request_left_from_an_update_that_never_started_restores_nothing_old() {
        let dir = home();
        on_start(dir.path(), "1.0.0").unwrap();
        on_start(dir.path(), "1.1.0").unwrap();
        on_start(dir.path(), "1.0.0").unwrap();
        std::fs::write(dir.path().join("config.toml"), "today").unwrap();
        // 1.1.0 was installed again but never started, and the person went back once more.
        ask_restore(dir.path(), "1.0.0");
        on_start(dir.path(), "1.0.0").unwrap();
        assert_eq!(read(dir.path().join("config.toml")), "today");
        assert!(!dir.path().join("restore-request.json").exists());
    }

    #[test]
    fn a_restore_cut_off_halfway_is_finished_on_the_next_start() {
        let dir = gone_back();
        std::fs::remove_file(dir.path().join("restore-request.json")).unwrap();
        on_start(dir.path(), "1.0.0").unwrap();
        // A power cut after one rename: one file old, one new, and the marked request still there.
        let copy = latest_from(dir.path(), "1.0.0").unwrap();
        let copy = copy.file_name().unwrap().to_string_lossy();
        std::fs::write(dir.path().join("config.toml"), "v1").unwrap();
        let request = format!(r#"{{"version":"1.0.0","copy":"{copy}"}}"#);
        std::fs::write(dir.path().join("restore-request.json"), request).unwrap();
        on_start(dir.path(), "1.0.0").unwrap();
        assert_eq!(read(dir.path().join("effects").join("fire.html")), "fire");
    }

    #[cfg(windows)]
    #[test]
    fn a_restore_that_cannot_write_leaves_every_file_and_says_so() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = gone_back();
        // Readable, so it can be copied, but not replaceable.
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(dir.path().join("effects").join("fire.html"))
            .unwrap();
        on_start(dir.path(), "1.0.0").expect_err("the restore fails");
        drop(held);
        assert_eq!(read(dir.path().join("config.toml")), "v2");
        assert_eq!(read(dir.path().join("effects").join("fire.html")), "fire 2");
        let said = notes(dir.path());
        assert!(said.iter().any(|n| n.affected.contains("were not put back")), "{said:?}");
        assert!(!dir.path().join("restore-request.json").exists(), "it does not happen later by surprise");
    }

    // ---- the review's findings ----

    fn said(home: &Path, words: &str) -> bool {
        notes(home).iter().any(|n| format!("{} {}", n.affected, n.cause).contains(words))
    }

    const NOT_BACK: &str = "were not put back";

    #[cfg(windows)]
    fn hold(path: PathBuf, share: u32) -> std::fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new().read(true).share_mode(share).open(path).unwrap()
    }

    #[cfg(windows)]
    #[test]
    fn going_back_never_restores_a_copy_older_than_the_last_change_away() {
        let dir = home();
        on_start(dir.path(), "1.0.0").unwrap();
        on_start(dir.path(), "1.1.0").unwrap();
        on_start(dir.path(), "1.0.0").unwrap();
        std::fs::write(dir.path().join("config.toml"), "later work in 1.0.0").unwrap();
        let held = hold(dir.path().join("config.toml"), 0);
        on_start(dir.path(), "1.1.0").expect_err("a held settings file");
        drop(held);
        on_start(dir.path(), "1.1.0").unwrap();
        std::fs::write(dir.path().join("config.toml"), "today").unwrap();
        ask_restore(dir.path(), "1.0.0");
        on_start(dir.path(), "1.0.0").unwrap();
        assert_eq!(read(dir.path().join("config.toml")), "today");
        assert!(said(dir.path(), NOT_BACK), "{:?}", notes(dir.path()));
    }

    #[test]
    fn an_incomplete_copy_is_not_restored() {
        let dir = gone_back();
        std::fs::remove_file(dir.path().join("restore-request.json")).unwrap();
        let copy = latest_from(dir.path(), "1.0.0").unwrap();
        std::fs::remove_file(copy.join("effects").join("fire.html")).unwrap();
        ask_restore(dir.path(), "1.0.0");
        on_start(dir.path(), "1.0.0").unwrap();
        assert_eq!(read(dir.path().join("config.toml")), "v2");
        assert!(said(dir.path(), NOT_BACK), "{:?}", notes(dir.path()));
    }

    #[cfg(windows)]
    #[test]
    fn a_last_version_that_cannot_be_written_does_not_pile_up_copies() {
        let dir = home();
        on_start(dir.path(), "1.0.0").unwrap();
        // Readable, and neither writable nor removable.
        let held = hold(dir.path().join("version-backups").join("last-version"), 1);
        for n in 0..8 {
            let _ = on_start(dir.path(), "1.1.0");
            std::fs::write(dir.path().join("config.toml"), format!("run {n}")).unwrap();
        }
        drop(held);
        assert_eq!(copies(dir.path()).len(), 2);
        assert_eq!(latest_from(dir.path(), "1.0.0"), None, "nobody knows whose the files are");
    }

    #[cfg(windows)]
    #[test]
    fn one_effect_that_cannot_be_copied_is_left_out_and_named() {
        let dir = home();
        let big = dir.path().join("effects").join("big.html");
        std::fs::write(&big, vec![b'x'; 9 * 1024 * 1024]).unwrap();
        std::fs::write(dir.path().join("effects").join("held.html"), "held").unwrap();
        let held = hold(dir.path().join("effects").join("held.html"), 0);
        let copy = on_start(dir.path(), "1.0.0").unwrap().expect("a copy");
        drop(held);
        assert_eq!(read(copy.join("config.toml")), "v1");
        assert_eq!(read(copy.join("effects").join("fire.html")), "fire");
        let manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(copy.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["left_out"], serde_json::json!(["effects/big.html", "effects/held.html"]));
        assert!(said(dir.path(), "big.html") && said(dir.path(), "held.html"), "{:?}", notes(dir.path()));
    }

    #[test]
    fn a_dropped_restore_request_is_always_told() {
        for request in [r#"{"version":"2.0.0"}"#, "not json", r#"{"version":"1.0.0"}"#] {
            let dir = home();
            on_start(dir.path(), "1.0.0").unwrap();
            std::fs::write(dir.path().join("restore-request.json"), request).unwrap();
            on_start(dir.path(), "1.0.0").unwrap();
            assert!(said(dir.path(), NOT_BACK), "{request}: {:?}", notes(dir.path()));
            assert!(!dir.path().join("restore-request.json").exists());
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_new_failure_is_a_new_note_and_names_no_copy_that_was_not_made() {
        let dir = home();
        let held = hold(dir.path().join("config.toml"), 0);
        on_start(dir.path(), "1.0.0").expect_err("a held file");
        on_start(dir.path(), "1.0.0").expect_err("a held file");
        drop(held);
        let faults: Vec<_> = notes(dir.path()).iter().map(|n| crate::faults::version_note(n, &[])).collect();
        assert_eq!(faults.len(), 2);
        assert_ne!(faults[0].key, faults[1].key, "a dismissed note must not hide the next one");
        assert!(!faults[0].fix.contains("version-backups"), "{}", faults[0].fix);
    }

    #[cfg(windows)]
    #[test]
    fn a_second_start_leaves_a_copy_in_progress_alone() {
        let dir = home();
        let folder = dir.path().join("version-backups");
        let part = folder.join("x-from-earlier.part");
        std::fs::create_dir_all(&part).unwrap();
        std::fs::write(part.join("config.toml"), "half").unwrap();
        std::fs::write(folder.join("lock"), "").unwrap();
        let held = hold(folder.join("lock"), 0);
        assert_eq!(on_start(dir.path(), "1.0.0").unwrap(), None);
        assert_eq!(read(part.join("config.toml")), "half");
        assert_eq!(copies(dir.path()).len(), 1, "only the other start's folder");
        drop(held);
    }

    #[test]
    fn starts_at_the_same_moment_leave_only_whole_copies() {
        let dir = home();
        for n in 0..40 {
            std::fs::write(dir.path().join("effects").join(format!("{n}.html")), "effect").unwrap();
        }
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| on_start(dir.path(), "1.0.0"));
            }
        });
        for copy in copies(dir.path()) {
            assert_eq!(std::fs::read_dir(copy.join("effects")).unwrap().count(), 41, "{copy:?}");
        }
        assert_eq!(copies(dir.path()).len(), 1);
    }

    // ---- design point 7: a restart of the newer version while Setup runs ----

    /// 1.0.0 ran, 1.1.0 runs now, and it was asked to go back to 1.0.0.
    fn asked_to_go_back(request: &str) -> Home {
        let dir = home();
        on_start(dir.path(), "1.0.0").unwrap();
        on_start(dir.path(), "1.1.0").unwrap();
        std::fs::write(dir.path().join("config.toml"), "v2").unwrap();
        std::fs::write(dir.path().join("restore-request.json"), request).unwrap();
        dir
    }

    #[test]
    fn a_restart_of_the_newer_version_leaves_a_fresh_request_for_the_older_one() {
        for request in [r#"{"version":"1.0.0"}"#, r#"{"version":"1.0.0","from":"1.1.0"}"#] {
            let dir = asked_to_go_back(request);
            on_start(dir.path(), "1.1.0").unwrap();
            assert!(dir.path().join("restore-request.json").exists(), "{request}");
            assert!(notes(dir.path()).is_empty(), "{:?}", notes(dir.path()));
            on_start(dir.path(), "1.0.0").unwrap();
            assert_eq!(read(dir.path().join("config.toml")), "v1", "{request}");
        }
    }

    #[test]
    fn a_request_an_hour_old_is_dropped_and_told() {
        let dir = asked_to_go_back(r#"{"version":"1.0.0"}"#);
        let file = std::fs::OpenOptions::new().write(true).open(dir.path().join("restore-request.json")).unwrap();
        file.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(61 * 60)).unwrap();
        drop(file);
        on_start(dir.path(), "1.1.0").unwrap();
        assert!(!dir.path().join("restore-request.json").exists());
        assert!(said(dir.path(), NOT_BACK), "{:?}", notes(dir.path()));
    }

    #[test]
    fn an_installed_update_drops_the_request_and_tells() {
        let dir = asked_to_go_back(r#"{"version":"1.0.0","from":"1.1.0"}"#);
        on_start(dir.path(), "1.2.0").unwrap();
        assert!(!dir.path().join("restore-request.json").exists());
        assert!(said(dir.path(), NOT_BACK), "{:?}", notes(dir.path()));
    }

    // ---- the second review ----

    fn age_request(home: &Path, by: i64) {
        let file = std::fs::OpenOptions::new().write(true).open(home.join("restore-request.json")).unwrap();
        let now = std::time::SystemTime::now();
        let by_abs = std::time::Duration::from_secs(by.unsigned_abs());
        file.set_modified(if by < 0 { now - by_abs } else { now + by_abs }).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_failed_copy_leaves_no_older_one_to_restore() {
        let dir = home();
        on_start(dir.path(), "1.0.0").unwrap();
        on_start(dir.path(), "1.1.0").unwrap();
        let held = hold(dir.path().join("config.toml"), 0);
        on_start(dir.path(), "1.0.0").expect_err("a held settings file");
        drop(held);
        assert_eq!(latest_from(dir.path(), "1.0.0"), None, "1.0.0 runs over files nobody copied");
        std::fs::write(dir.path().join("config.toml"), "months of 1.0.0").unwrap();
        // The update reads as the same version, though 1.0.0 ran since.
        on_start(dir.path(), "1.1.0").unwrap();
        ask_restore(dir.path(), "1.0.0");
        on_start(dir.path(), "1.0.0").unwrap();
        assert_eq!(read(dir.path().join("config.toml")), "months of 1.0.0");
    }

    #[cfg(windows)]
    #[test]
    fn a_start_that_gives_up_on_the_lock_says_so_and_counts_as_a_missed_copy() {
        let dir = home();
        on_start(dir.path(), "1.0.0").unwrap();
        on_start(dir.path(), "1.1.0").unwrap();
        on_start(dir.path(), "1.0.0").unwrap();
        let held = hold(dir.path().join("version-backups").join("lock"), 0);
        assert_eq!(on_start(dir.path(), "1.1.0").unwrap(), None);
        drop(held);
        assert!(!notes(dir.path()).is_empty(), "the person is told");
        assert_eq!(latest_from(dir.path(), "1.0.0"), None, "the older copy is not the last change away");
        std::fs::write(dir.path().join("config.toml"), "changed by 1.1.0").unwrap();
        let copy = on_start(dir.path(), "1.1.0").unwrap().expect("a copy");
        assert_eq!(manifest(&copy).from, None, "it is not 1.0.0's");
    }

    #[cfg(windows)]
    #[test]
    fn an_update_after_a_missed_copy_going_down_takes_a_new_one() {
        let dir = home();
        on_start(dir.path(), "1.0.0").unwrap();
        on_start(dir.path(), "1.1.0").unwrap();
        let held = hold(dir.path().join("config.toml"), 0);
        on_start(dir.path(), "1.0.0").expect_err("a held file");
        drop(held);
        std::fs::write(dir.path().join("config.toml"), "1.0.0's work").unwrap();
        // 1.0.0 is not started again before the update.
        let copy = on_start(dir.path(), "1.1.0").unwrap().expect("a copy");
        assert_eq!(manifest(&copy).from.as_deref(), Some("1.0.0"));
        assert_eq!(read(copy.join("config.toml")), "1.0.0's work");
        assert_eq!(latest_from(dir.path(), "1.0.0"), Some(copy));
    }

    #[test]
    fn an_old_or_future_request_is_dropped_by_any_version_and_told() {
        for age in [-30 * 24 * 60 * 60, 60 * 60] {
            let dir = gone_back();
            age_request(dir.path(), age);
            on_start(dir.path(), "1.0.0").unwrap();
            assert_eq!(read(dir.path().join("config.toml")), "v2", "{age}");
            assert!(!dir.path().join("restore-request.json").exists());
            assert!(said(dir.path(), NOT_BACK), "{:?}", notes(dir.path()));
        }
    }

    #[test]
    fn effects_that_do_not_fit_the_time_are_left_out_and_named() {
        let dir = home();
        let copy = on_start_within(dir.path(), "1.0.0", std::time::Duration::ZERO).unwrap().expect("a copy");
        assert_eq!(read(copy.join("config.toml")), "v1", "the settings are always copied");
        assert_eq!(manifest(&copy).left_out, ["effects/fire.html"]);
        assert!(said(dir.path(), "fire.html"), "{:?}", notes(dir.path()));
    }
}
