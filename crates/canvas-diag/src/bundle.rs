//! The diagnostics zip: one code path for the daemon route and the tray command (#575, R1/R3/R5).
//!
//! `GET` lists what the zip would hold, before the person saves; `POST` writes it and answers
//! with the path, the file list and how many names were replaced. Every device id and OpenRGB
//! location is replaced first with a per-bundle alias that is the same in every file and log,
//! so a device id holding a user name, MAC or email is replaced whole; then every text file is
//! scrubbed. The token file is never in the list. Machine logs are read only after the fail-closed
//! check in [`crate::service_logs`].

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use canvas_proto::api::{DiagBundle, DiagFile};

use crate::scrub::{self, Scrubber};
use crate::service_logs::{self, LogFs, RealLogFs};

/// The files the bundle contains, relative to the user directory. The token is not among them.
pub const CONFIG_FILES: &[&str] = &[
    "config.toml",
    "layouts.json",
    "lights.json",
    "scenes.json",
    "zones.json",
    "effects.json",
    "stacks.json",
    "patterns.json",
    "displays.json",
    "peripherals.json",
    "fans.last.toml",
];

/// The next free bundle path in the one fixed folder. A clash adds `-2`, `-3`, ...; an existing
/// file is never opened for writing (P2).
pub fn output_path(dir: &Path) -> Result<PathBuf, BundleError> {
    output_path_with_stamp(dir, &crate::paths::timestamp())
}

/// The same rule with an injected stamp so two writers can be made to want one name (H4).
fn output_path_with_stamp(dir: &Path, stamp: &str) -> Result<PathBuf, BundleError> {
    let first = dir.join(format!("canvas-rgb-diag-{stamp}.zip"));
    let free = |path: &Path| !path.exists() && !part_path(path).exists();
    if free(&first) {
        return Ok(first);
    }
    for n in 2..=99 {
        let candidate = dir.join(format!("canvas-rgb-diag-{stamp}-{n}.zip"));
        if free(&candidate) {
            return Ok(candidate);
        }
    }
    Err(BundleError::Io(std::io::Error::other(
        "no free diagnostics zip name in the folder",
    )))
}

/// The name a zip has while it is being written.
fn part_path(out: &Path) -> PathBuf {
    out.with_extension("zip.part")
}

/// Removes what a crash or a Quit in the middle of a save left behind: our own temporary zips
/// that have not been written to for an hour. A save that is still running is far younger.
/// A file that cannot be removed waits for the next save or list.
fn remove_stale_parts(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let stale = entry.file_name().to_str().is_some_and(is_part_name)
            && entry.metadata().is_ok_and(|m| {
                m.is_file()
                    && m.modified()
                        .ok()
                        .and_then(|at| at.elapsed().ok())
                        .is_some_and(|age| age > Duration::from_secs(3600))
            });
        if stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// `canvas-rgb-diag-YYYYMMDD-HHMMSS[-N].zip.part`, and nothing else.
fn is_part_name(name: &str) -> bool {
    let Some(stamp) = name.strip_prefix("canvas-rgb-diag-").and_then(|n| n.strip_suffix(".zip.part")) else {
        return false;
    };
    let digits = |s: &str, len: usize| s.len() == len && s.bytes().all(|b| b.is_ascii_digit());
    let mut pieces = stamp.split('-');
    let (day, time, nth) = (pieces.next(), pieces.next(), pieces.next());
    pieces.next().is_none()
        && day.is_some_and(|d| digits(d, 8))
        && time.is_some_and(|t| digits(t, 6))
        && nth.is_none_or(|n| digits(n, 1) || digits(n, 2))
}

/// One piece of a bundle while it is being made. `bytes` are the original on-disk bytes; the
/// size in the preview comes from them, before scrubbing.
struct Source {
    name: String,
    bytes: Vec<u8>,
}

/// Everything the bundle will contain, plus the one service-log decision. A file that is not
/// text is left out and named in the file list with the reason (P5).
struct Sources {
    files: Vec<Source>,
    notices: Vec<DiagFile>,
    service_logs: Option<String>,
}

/// The bundle maker. `new` uses the live paths; tests supply their own directories and a fake
/// machine filesystem so no test reads a real `%ProgramData%`.
pub struct Bundle {
    home: PathBuf,
    logs: PathBuf,
    machine_logs: PathBuf,
    fs: Box<dyn LogFs>,
    /// Test seams: a fixed stamp makes two writers want one name, and the barrier is released
    /// immediately before the create, so the race is real rather than a reimplementation (H4).
    stamp: Option<String>,
    race_gate: Option<std::sync::Arc<std::sync::Barrier>>,
    /// Where `list` clears a crashed save's leftovers.
    out_dir: PathBuf,
    /// Test seam: the write fails after the files have gone into the zip, as a full disk would.
    #[cfg(test)]
    fail_write: bool,
}

impl Default for Bundle {
    fn default() -> Self {
        Self::new()
    }
}

impl Bundle {
    pub fn new() -> Self {
        Self {
            home: crate::paths::home(),
            logs: crate::paths::log_dir(),
            machine_logs: crate::paths::machine_log_dir(),
            fs: Box::new(RealLogFs::default()),
            out_dir: crate::paths::diagnostics_dir(),
            stamp: None,
            race_gate: None,
            #[cfg(test)]
            fail_write: false,
        }
    }

    /// Test seam: user files on disk, machine logs behind `fs`.
    pub fn with_dirs(home: PathBuf, logs: PathBuf, machine_logs: PathBuf, fs: Box<dyn LogFs>) -> Self {
        Self {
            out_dir: home.join("diagnostics"),
            home,
            logs,
            machine_logs,
            fs,
            stamp: None,
            race_gate: None,
            #[cfg(test)]
            fail_write: false,
        }
    }

    /// Reads every source once. The service logs are opened and checked exactly once; the reason
    /// for a refusal is kept beside the sources so `GET` and `POST` always agree (P3).
    fn sources(&self) -> Sources {
        let mut files = Vec::new();
        let mut notices = Vec::new();
        for name in CONFIG_FILES {
            let path = self.home.join(name);
            if let Ok(bytes) = std::fs::read(&path) {
                if std::str::from_utf8(&bytes).is_ok() {
                    files.push(Source { name: format!("config/{name}"), bytes });
                } else {
                    notices.push(DiagFile {
                        name: format!("config/{name} (not included: not a text file)"),
                        bytes: 0,
                    });
                }
            }
        }
        if let Ok(entries) = std::fs::read_dir(&self.logs) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() {
                    if let (Some(name), Ok(bytes)) =
                        (path.file_name().and_then(|n| n.to_str()), std::fs::read(&path))
                    {
                        if std::str::from_utf8(&bytes).is_ok() {
                            files.push(Source { name: format!("logs/{name}"), bytes });
                        } else {
                            notices.push(DiagFile {
                                name: format!("logs/{name} (not included: not a text file)"),
                                bytes: 0,
                            });
                        }
                    }
                }
            }
        }
        let service_logs = match service_logs::collect(self.fs.as_ref(), &self.machine_logs) {
            Ok(collected) => {
                for (name, bytes) in collected.logs {
                    files.push(Source { name, bytes });
                }
                // Each bad service log names itself in the file list; the other logs stay in.
                // When none went in, the status says why instead of "empty" (H1).
                for reason in collected.notices {
                    notices.push(DiagFile { name: reason, bytes: 0 });
                }
                collected.status
            }
            Err(reason) => Some(reason),
        };
        Sources { files, notices, service_logs }
    }

    /// `GET`: the list of files with their on-disk sizes, before anything is written.
    pub fn list(&self) -> DiagBundle {
        remove_stale_parts(&self.out_dir);
        let sources = self.sources();
        let files = sources
            .notices
            .into_iter()
            .chain(sources.files.into_iter().map(|s| DiagFile {
                name: s.name,
                bytes: s.bytes.len() as u64,
            }))
            .collect();
        DiagBundle { path: None, files, replaced: 0, service_logs: sources.service_logs }
    }

    /// `POST`: writes the zip into the one fixed folder, never over an existing file (P2). Every
    /// text file is scrubbed and every device id gets one alias per bundle.
    pub fn write(&self, scrubber: &Scrubber) -> Result<DiagBundle, BundleError> {
        self.write_to(&crate::paths::diagnostics_dir(), scrubber)
    }

    /// The real write path, with the destination and stamp injected for the race test (H4).
    fn write_to(&self, dir: &Path, scrubber: &Scrubber) -> Result<DiagBundle, BundleError> {
        std::fs::create_dir_all(dir)?;
        remove_stale_parts(dir);
        // Two writers in the same second can pick the same name; create-new is the arbiter and
        // the loser picks the next free suffix (F5).
        // The zip is written under a temporary name and renamed when it is whole, so a failed
        // write leaves no zip that looks like a report.
        let mut first_try = true;
        let (out, part, file) = loop {
            let candidate = match &self.stamp {
                Some(stamp) => output_path_with_stamp(dir, stamp)?,
                None => output_path(dir)?,
            };
            // Only the first attempt meets the gate: the writer that loses the race retries with
            // the next suffix alone, since the winner has already left this loop.
            if let (true, Some(gate)) = (first_try, &self.race_gate) {
                gate.wait();
            }
            first_try = false;
            let part = part_path(&candidate);
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&part) {
                // Another writer may have finished this name since it was found free, and a
                // rename would replace that zip.
                Ok(file) if candidate.exists() => {
                    drop(file);
                    std::fs::remove_file(&part)?;
                }
                Ok(file) => break (candidate, part, file),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.into()),
            }
        };
        let written = self.fill(file, scrubber).and_then(|mut bundle| {
            std::fs::rename(&part, &out)?;
            bundle.path = Some(out.to_string_lossy().into_owned());
            Ok(bundle)
        });
        if written.is_err() {
            // The write's own error is the one to report.
            let _ = std::fs::remove_file(&part);
        }
        written
    }

    /// The zip's contents, into `file`, which is closed on return.
    fn fill(&self, file: std::fs::File, scrubber: &Scrubber) -> Result<DiagBundle, BundleError> {
        let sources = self.sources();
        let texts: Vec<String> = sources.files.iter().map(|s| String::from_utf8_lossy(&s.bytes).into_owned()).collect();
        let aliases = aliases_for(&texts);
        let options: zip::write::FileOptions<'_, '_, ()> =
            zip::write::FileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let mut zip = zip::ZipWriter::new(std::io::BufWriter::new(file));
        let mut files = sources.notices;
        let mut replaced = 0u32;
        for (source, text) in sources.files.iter().zip(texts.iter()) {
            // Alias device ids before scrubbing: an id can hold a user name, MAC or email, and
            // scrubbing first would rewrite only that part and leave the rest unaliased.
            let (aliased, n) = apply_aliases(text, &aliases);
            replaced = replaced.saturating_add(n);
            let (scrubbed, n) = scrubber.scrub_count(&aliased);
            replaced = replaced.saturating_add(n);
            zip.start_file(source.name.clone(), options)?;
            zip.write_all(scrubbed.as_bytes())?;
            files.push(DiagFile { name: source.name.clone(), bytes: source.bytes.len() as u64 });
        }
        #[cfg(test)]
        if self.fail_write {
            return Err(std::io::Error::other("disk full").into());
        }
        zip.finish()?.flush()?;
        Ok(DiagBundle {
            path: None,
            files,
            replaced,
            service_logs: sources.service_logs,
        })
    }
}

/// Why a bundle could not be written.
#[derive(Debug, thiserror::Error)]
pub enum BundleError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("zip: {0}")]
    Zip(#[from] zip::result::ZipError),
}

/// Every distinct device id and OpenRGB location in the bundle, sorted so one bundle always
/// gives the same device the same alias, regardless of directory order.
fn aliases_for(texts: &[String]) -> Vec<(String, String)> {
    let mut found = BTreeSet::new();
    for text in texts {
        // The config files are JSON: their keys and values are the authoritative device ids.
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(text) {
            visit_json(&value, &mut found);
        }
        // Logs carry ids in free text: `device=openrgb:ABC`, `[openrgb:ABC]`, `id="hid:…"`.
        // Match the prefix after any non-id character and take the whole id (F3).
        let mut at = 0;
        while at < text.len() {
            if let Some(end) = scrub::device_id_end(text, at) {
                found.insert(text[at..end].to_string());
                at = end;
            } else {
                at += text[at..].chars().next().unwrap().len_utf8();
            }
        }
        // OpenRGB logs the controller location separately from its device id.
        for token in text.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';' | '(' | ')' | '[' | ']')) {
            let token = token.trim_matches(|c: char| matches!(c, ':' | ',' | '.' | ')' | '(' | '"' | '\''));
            if looks_like_location(token) {
                found.insert(token.to_string());
            }
        }
    }
    // A light keeps its device's number: `openrgb:AB#z0` becomes `device-1#z0`, so a report
    // still shows which lights belong together (#1128).
    let mut sorted: Vec<String> = found.iter().map(|id| device_of_light(id).to_string()).collect();
    sorted.sort();
    sorted.dedup();
    // Longest first: `openrgb:AB` must not eat the start of `openrgb:ABC` (P4). Ties are
    // lexicographic so one bundle always assigns the same aliases.
    sorted.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    sorted
        .into_iter()
        .enumerate()
        .map(|(i, id)| (id, format!("device-{}", i + 1)))
        .collect()
}

/// The device a light id belongs to: the id without its `#z<zone>` or `#z<zone>p<piece>` end.
/// Any other id is returned whole.
fn device_of_light(id: &str) -> &str {
    let Some((device, light)) = id.rsplit_once("#z") else {
        return id;
    };
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let is_light = match light.split_once('p') {
        Some((zone, piece)) => digits(zone) && digits(piece),
        None => digits(light),
    };
    if is_light && !device.is_empty() {
        device
    } else {
        id
    }
}

/// Recursively collects every string in a JSON value that names a device.
fn visit_json(value: &serde_json::Value, found: &mut BTreeSet<String>) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, child) in map {
                if looks_like_device_id(key) {
                    found.insert(key.clone());
                }
                visit_json(child, found);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                visit_json(item, found);
            }
        }
        serde_json::Value::String(text)
            if looks_like_device_id(text) || looks_like_location(text) =>
        {
            found.insert(text.clone());
        }
        serde_json::Value::String(_) => {}
        _ => {}
    }
}

/// `<adapter>:<serial-or-location>`. The adapter prefix keeps timestamps and URLs out of it.
fn looks_like_device_id(text: &str) -> bool {
    let Some((prefix, rest)) = text.split_once(':') else {
        return false;
    };
    scrub::ADAPTER_PREFIXES.iter().any(|p| p.eq_ignore_ascii_case(prefix))
        && rest.len() >= 2
        && !rest.contains(' ')
        && !rest.contains('/')
}

/// The location strings Windows and OpenRGB print for a USB device.
fn looks_like_location(text: &str) -> bool {
    let upper = text.to_ascii_uppercase();
    (upper.contains("VID_") || upper.contains("PID_") || upper.contains("HID#") || upper.contains("USB\\"))
        && text.len() >= 8
        && !text.contains(' ')
}

/// Replaces the longest aliases first, so a short id cannot eat the start of a longer one.
/// Replacements are case sensitive: a device id is an exact fingerprint, not a name.
fn apply_aliases(text: &str, aliases: &[(String, String)]) -> (String, u32) {
    let mut out = text.to_string();
    let mut count = 0u32;
    for (id, alias) in aliases {
        if out.contains(id) {
            count += out.matches(id).count() as u32;
            out = out.replace(id, alias);
        }
    }
    (out, count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service_logs::LogFs;
    use crate::scrub::Scrubber;
    use std::cell::Cell;
    use std::collections::HashSet;
    use std::path::PathBuf;

    struct FakeMachine {
        owner: String,
        reparse: HashSet<PathBuf>,
        reads: Cell<usize>,
    }

    impl LogFs for FakeMachine {
        fn exists(&self, _p: &Path) -> Result<bool, String> {
            Ok(true)
        }
        fn is_reparse(&self, p: &Path) -> Result<bool, String> {
            Ok(self.reparse.contains(p))
        }
        fn owner(&self, _p: &Path) -> Result<String, String> {
            Ok(self.owner.clone())
        }
        fn files(&self, _p: &Path) -> Result<Vec<PathBuf>, String> {
            Ok(vec![PathBuf::from("svc.log")])
        }
        fn open_checked(&self, _p: &Path) -> Result<Vec<u8>, String> {
            self.reads.set(self.reads.get() + 1);
            // A fake serial and a fake USB location in the service log.
            Ok(b"controller openrgb:SERIAL-42 at HID#VID_1234 location".to_vec())
        }
    }

    /// One fake home for this test binary; setting the override once keeps parallel tests from
    /// racing on the environment and keeps every write off the real user folder.
    fn home() -> &'static PathBuf {
        static HOME: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        HOME.get_or_init(|| {
            let dir = std::env::temp_dir().join(format!(
                "canvas-diag-bundle-{}-{}",
                std::process::id(),
                crate::paths::timestamp()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::env::set_var(crate::paths::HOME_ENV, &dir);
            dir
        })
    }

    /// Each test gets its own folders under the one fake home: they run in parallel, and a shared
    /// config.toml rewritten by one test's setup reads back empty in another's.
    fn tree() -> (PathBuf, PathBuf, FakeMachine) {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let root = home().join(format!("t{n}"));
        let home = root.join("home");
        let logs = root.join("logs");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&logs).unwrap();
        // A fake profile path in a config file: it must not survive into the zip.
        let profile = concat!("C:\\", "Use", "rs\\Alice");
        std::fs::write(
            home.join("zones.json"),
            format!(r#"{{"openrgb:SERIAL-42":{{"path":"{profile}\\z.json","leds":4}},"hid:VID_1234":1}}"#),
        )
        .unwrap();
        std::fs::write(home.join("config.toml"), "brightness = 80\n").unwrap();
        // The real token file sits beside the config. It is never one of `CONFIG_FILES`.
        std::fs::write(home.join("api-token"), "SECRET").unwrap();
        (home, logs, FakeMachine { owner: "S-1-5-18".into(), reparse: HashSet::new(), reads: Cell::new(0) })
    }

    fn scrubber() -> Scrubber {
        Scrubber::new(
            Some(concat!("C:\\", "Use", "rs\\Alice").into()),
            Some("Alice".into()),
            Some("ALICE-PC".into()),
        )
    }

    #[test]
    fn a_fake_serial_and_location_are_aliased_the_same_way_everywhere() {
        let (home, logs, machine) = tree();
        let machine_logs = PathBuf::from("machine/logs");
        let bundle = Bundle::with_dirs(home.clone(), logs, machine_logs, Box::new(machine));
        let result = bundle.write(&scrubber()).unwrap();
        let zip = std::fs::read(result.path.clone().unwrap()).unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
        let mut texts = Vec::new();
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).unwrap();
            let mut text = String::new();
            std::io::Read::read_to_string(&mut entry, &mut text).unwrap();
            texts.push(text);
        }
        let joined = texts.join("\n");
        assert!(!joined.contains("SERIAL-42"), "{joined}");
        assert!(!joined.contains("VID_1234"), "{joined}");
        assert!(!joined.to_ascii_lowercase().contains("alice"), "{joined}");
        assert!(!joined.contains("SECRET"), "{joined}");
        let aliases: Vec<_> = joined.matches("device-").collect();
        assert!(aliases.len() >= 2, "one alias per device: {joined}");
        assert!(joined.contains("device-1"), "{joined}");
    }

    #[test]
    fn the_zip_goes_to_the_fixed_folder_and_never_overwrites() {
        let (home, logs, machine) = tree();
        let bundle = Bundle::with_dirs(home.clone(), logs, PathBuf::from("machine/logs"), Box::new(machine));
        let first = bundle.write(&scrubber()).unwrap();
        let first_path = PathBuf::from(first.path.unwrap());
        assert_eq!(first_path.parent().unwrap(), crate::paths::diagnostics_dir());
        // An existing file stays byte-for-byte; the next save gets a new name.
        std::fs::write(&first_path, b"keep me").unwrap();
        let second = bundle.write(&scrubber()).unwrap();
        let second_path = PathBuf::from(second.path.unwrap());
        assert_ne!(first_path, second_path);
        assert_eq!(std::fs::read(&first_path).unwrap(), b"keep me");
        assert!(second_path.exists());
    }

    #[test]
    fn a_config_file_is_never_a_zip_destination() {
        // A caller cannot pass a path any more: the writer has no path argument and always uses
        // the fixed folder. The config file beside it stays byte-for-byte.
        let (home, logs, machine) = tree();
        let config = home.join("config.toml");
        let before = std::fs::read(&config).unwrap();
        let bundle = Bundle::with_dirs(home.clone(), logs, PathBuf::from("machine/logs"), Box::new(machine));
        let answer = bundle.write(&scrubber()).unwrap();
        let path = PathBuf::from(answer.path.unwrap());
        assert_ne!(path, config);
        assert_eq!(std::fs::read(&config).unwrap(), before);
    }

    #[test]
    fn ids_inside_wire_shapes_get_one_alias_each() {
        let text = r#"{"device=openrgb:ABC":1,"note":"[openrgb:ABC] and id=\"hid:VID_1\" and royuan:3151:4015"}"#.to_string();
        let aliases = aliases_for(std::slice::from_ref(&text));
        assert!(aliases.iter().any(|(id, _)| id == "openrgb:ABC"), "{aliases:?}");
        assert!(aliases.iter().any(|(id, _)| id == "hid:VID_1"), "{aliases:?}");
        assert!(aliases.iter().any(|(id, _)| id == "royuan:3151:4015"), "{aliases:?}");
        let (out, _) = apply_aliases(&text, &aliases);
        assert!(!out.contains("ABC") && !out.contains("3151") && !out.contains("VID_1"), "{out}");
    }

    #[test]
    fn a_zip_name_never_clashes() {
        let dir = home().join("clash");
        std::fs::create_dir_all(&dir).unwrap();
        let first = output_path(&dir).unwrap();
        std::fs::write(&first, b"keep me").unwrap();
        let second = output_path(&dir).unwrap();
        assert_ne!(first, second);
        assert!(second.file_name().and_then(|n| n.to_str()).unwrap().ends_with("-2.zip"), "{:?}", second.file_name());
        assert_eq!(std::fs::read(&first).unwrap(), b"keep me");
        assert!(!second.exists());
    }

    #[test]
    fn only_old_leftovers_of_our_own_are_removed_by_a_list_and_by_a_save() {
        let (home, logs, _) = tree();
        let dir = home.join("diagnostics");
        std::fs::create_dir_all(&dir).unwrap();
        let ours = ["canvas-rgb-diag-20260101-101500.zip.part", "canvas-rgb-diag-20260101-101500-12.zip.part"];
        let kept = [
            "canvas-rgb-diag-20260101-101500.zip",
            "canvas-rgb-diag-mine.zip.part",
            "canvas-rgb-diag-20260101-101500-old.zip.part",
            "photos.zip.part",
        ];
        let lay = || {
            let old = std::time::SystemTime::now() - std::time::Duration::from_secs(2 * 3600);
            for name in ours.iter().chain(&kept) {
                std::fs::File::create(dir.join(name)).unwrap().set_modified(old).unwrap();
            }
            std::fs::write(dir.join("canvas-rgb-diag-20260101-111500.zip.part"), b"").unwrap();
        };
        let left = || {
            let mut names: Vec<String> = std::fs::read_dir(&dir)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        };
        let bundle = Bundle::with_dirs(
            home.clone(),
            logs,
            PathBuf::from("machine/logs"),
            Box::new(FakeMachine { owner: "S-1-5-18".into(), reparse: HashSet::new(), reads: Cell::new(0) }),
        );
        let mut expected: Vec<String> =
            kept.iter().chain(&["canvas-rgb-diag-20260101-111500.zip.part"]).map(|n| n.to_string()).collect();
        expected.sort();

        lay();
        bundle.list();
        assert_eq!(left(), expected, "after a list");

        lay();
        let saved = bundle.write_to(&dir, &scrubber()).unwrap().path.unwrap();
        expected.push(Path::new(&saved).file_name().unwrap().to_str().unwrap().to_string());
        expected.sort();
        assert_eq!(left(), expected, "after a save");
    }

    #[test]
    fn a_write_that_fails_leaves_nothing_in_the_folder() {
        let (home, logs, root) = tree();
        let mut bundle = Bundle::with_dirs(
            home.clone(),
            logs,
            PathBuf::from("machine/logs"),
            Box::new(FakeMachine { owner: "S-1-5-18".into(), reparse: HashSet::new(), reads: Cell::new(0) }),
        );
        bundle.fail_write = true;
        let _ = root;
        let dir = home.join("out");
        assert!(bundle.write_to(&dir, &scrubber()).is_err());
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert!(left.is_empty(), "left behind: {left:?}");
    }

    #[test]
    fn two_writers_on_one_stamp_get_distinct_files() {
        let (home, logs, _) = tree();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let (tx, rx) = std::sync::mpsc::channel();
        let handles: Vec<_> = (0..2)
            .map(|_| {
                let home = home.clone();
                let logs = logs.clone();
                let barrier = barrier.clone();
                let tx = tx.clone();
                let scrubber = scrubber();
                std::thread::spawn(move || {
                    // Built inside the thread: the filesystem box is not Send, but every input
                    // is, and the write below is the real Bundle::write path (H4).
                    let mut bundle = Bundle::with_dirs(
                        home,
                        logs,
                        PathBuf::from("machine/logs"),
                        Box::new(FakeMachine {
                            owner: "S-1-5-18".into(),
                            reparse: HashSet::new(),
                            reads: Cell::new(0),
                        }),
                    );
                    // Both writers want the same name; the barrier is released inside the real
                    // write path, immediately before create_new.
                    bundle.stamp = Some("race-two-writers".to_string());
                    bundle.race_gate = Some(barrier);
                    let answer = bundle
                        .write_to(&crate::paths::diagnostics_dir(), &scrubber)
                        .unwrap();
                    tx.send(answer.path.unwrap()).unwrap();
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
        let paths: Vec<_> = rx.iter().take(2).collect();
        assert_eq!(paths.len(), 2);
        assert_ne!(paths[0], paths[1], "two racing writers must not share a path");
        for path in paths {
            let bytes = std::fs::read(&path).unwrap();
            let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
            assert!(archive.len() >= 2, "a complete zip: {path:?}");
            for i in 0..archive.len() {
                let mut entry = archive.by_index(i).unwrap();
                let mut text = String::new();
                std::io::Read::read_to_string(&mut entry, &mut text).unwrap();
            }
        }
    }

    #[test]
    fn aliases_replace_the_longest_device_id_first() {
        let text = "openrgb:AB and openrgb:ABC and openrgb:ABCD".to_string();
        let aliases = aliases_for(std::slice::from_ref(&text));
        let (out, _) = apply_aliases(&text, &aliases);
        assert!(!out.contains("AB") && !out.contains("ABC") && !out.contains("ABCD"), "{out}");
        // A short id eating the start of a longer one leaves `device-1C`: no alias may have a
        // serial-like tail.
        let bytes = out.as_bytes();
        for i in 0..out.len().saturating_sub(8) {
            if out[i..].starts_with("device-")
                && bytes.get(i + 7).is_some_and(u8::is_ascii_digit)
                && bytes.get(i + 8).is_some_and(u8::is_ascii_alphanumeric)
            {
                panic!("a partial device alias survived: {out}");
            }
        }
        let names: Vec<_> = aliases.iter().map(|(_, a)| a.as_str()).collect();
        assert_eq!(names.len(), 3, "{aliases:?}");
    }

    #[test]
    fn a_binary_file_is_left_out_and_said_to_be() {
        let (home, logs, machine) = tree();
        std::fs::write(home.join("effects.json"), vec![0xff, 0xfe, 0x00, 0x01]).unwrap();
        let bundle = Bundle::with_dirs(home.clone(), logs, PathBuf::from("machine/logs"), Box::new(machine));
        let answer = bundle.list();
        assert!(answer.files.iter().any(|f| f.name.contains("not included: not a text file")), "{answer:?}");
        let result = bundle.write(&scrubber()).unwrap();
        let zip = std::fs::read(result.path.unwrap()).unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
        let names: Vec<_> = (0..archive.len())
            .map(|i| archive.by_index(i).unwrap().name().unwrap().to_string())
            .collect();
        assert!(!names.iter().any(|n| n == "config/effects.json"), "{names:?}");
    }

    /// A folder with one file that could not be read gets a reason in the file list and an
    /// honest status, never "empty" (H1).
    struct BadLogMachine;

    impl LogFs for BadLogMachine {
        fn exists(&self, _p: &Path) -> Result<bool, String> {
            Ok(true)
        }
        fn is_reparse(&self, _p: &Path) -> Result<bool, String> {
            Ok(false)
        }
        fn owner(&self, _p: &Path) -> Result<String, String> {
            Ok("S-1-5-18".to_string())
        }
        fn files(&self, _p: &Path) -> Result<Vec<PathBuf>, String> {
            Ok(vec![PathBuf::from("machine/logs/big.log")])
        }
        fn open_checked(&self, _p: &Path) -> Result<Vec<u8>, String> {
            Err("larger than 4 MiB".to_string())
        }
    }

    #[test]
    fn a_folder_of_only_bad_logs_says_why_instead_of_empty() {
        let (home, logs, _) = tree();
        let bundle = Bundle::with_dirs(
            home,
            logs,
            PathBuf::from("machine/logs"),
            Box::new(BadLogMachine),
        );
        let list = bundle.list();
        assert!(list.files.iter().any(|f| {
            f.name == "service-logs/big.log (not included: larger than 4 MiB)"
        }), "{list:?}");
        let status = list.service_logs.unwrap();
        assert!(status.contains("None of the 1 file could be read"), "{status}");
        assert!(status.contains("larger than 4 MiB"), "{status}");
    }

    #[test]
    fn a_refused_machine_tree_names_the_reason_and_is_never_read() {
        let (home, logs, mut machine) = tree();
        machine.reparse.insert(PathBuf::from("machine/logs"));
        let reason = crate::service_logs::refusal(&machine, Path::new("machine/logs")).unwrap();
        assert!(reason.contains("junction or symlink"), "{reason}");
        assert_eq!(machine.reads.get(), 0);
        let bundle = Bundle::with_dirs(home, logs, PathBuf::from("machine/logs"), Box::new(machine));
        assert!(bundle.list().service_logs.unwrap().contains("junction"));
    }

    #[test]
    fn the_token_is_never_in_the_file_list() {
        assert!(!CONFIG_FILES.contains(&"api-token"));
    }

    fn read_zip_entries(path: &str) -> std::collections::BTreeMap<String, String> {
        let zip = std::fs::read(path).unwrap();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
        let mut out = std::collections::BTreeMap::new();
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).unwrap();
            let mut text = String::new();
            std::io::Read::read_to_string(&mut entry, &mut text).unwrap();
            out.insert(entry.name().unwrap().to_string(), text);
        }
        out
    }

    #[test]
    fn the_zip_includes_lights_scenes_and_peripherals() {
        let (home, logs, machine) = tree();
        std::fs::write(home.join("lights.json"), r#"{"schema_version":1,"lights":[],"chains":[]}"#).unwrap();
        std::fs::write(home.join("scenes.json"), r#"{"schema_version":1,"active":"s1","scenes":[]}"#).unwrap();
        std::fs::write(home.join("peripherals.json"), r#"{"schema_version":1,"peripherals":{}}"#).unwrap();
        let bundle = Bundle::with_dirs(home, logs, PathBuf::from("machine/logs"), Box::new(machine));

        let listed = bundle.list();
        let list_names: Vec<_> = listed.files.iter().map(|f| f.name.as_str()).collect();
        for want in ["config/lights.json", "config/scenes.json", "config/peripherals.json"] {
            assert!(list_names.contains(&want), "list missing {want}: {list_names:?}");
        }
        assert!(!list_names.iter().any(|n| n.contains("api-token")), "{list_names:?}");

        let written = bundle.write(&scrubber()).unwrap();
        let entries = read_zip_entries(written.path.as_deref().unwrap());
        for want in ["config/lights.json", "config/scenes.json", "config/peripherals.json"] {
            assert!(entries.contains_key(want), "zip missing {want}: {:?}", entries.keys());
        }
        assert!(!entries.keys().any(|n| n.contains("api-token")), "{:?}", entries.keys());
    }

    #[test]
    fn a_device_id_holding_a_name_mac_or_email_is_aliased_whole_and_consistently() {
        let (home, logs, machine) = tree();
        let name_id = "openrgb:Alice-KB";
        let mac_id = "openrgb:AA:BB:CC:DD:EE:FF";
        let email_id = "attack-shark-x6:alice@example.invalid";
        std::fs::write(
            home.join("zones.json"),
            format!(r#"{{"schema_version":1,"sizes":{{"{name_id}":{{"0":10}},"{mac_id}":{{"0":5}}}}}}"#),
        )
        .unwrap();
        std::fs::write(
            home.join("lights.json"),
            format!(
                r#"{{"schema_version":1,"lights":[{{"id":"{name_id}#z0","device_id":"{name_id}","zone_index":0,"arrangement":"strip"}},{{"id":"{mac_id}#z0","device_id":"{mac_id}","zone_index":0,"arrangement":"strip"}}],"chains":[]}}"#
            ),
        )
        .unwrap();
        std::fs::write(
            home.join("scenes.json"),
            format!(
                r#"{{"schema_version":1,"active":"s1","scenes":[{{"id":"s1","name":"Cozy Desk","rev":1,"groups":[{{"id":"g1","name":"Desk","members":["{name_id}#z0","{mac_id}#z0"],"plays":{{"type":"off"}}}}]}}]}}"#
            ),
        )
        .unwrap();
        std::fs::write(
            home.join("peripherals.json"),
            format!(r#"{{"schema_version":1,"peripherals":{{"{email_id}":{{"reads":true,"writes":false}}}}}}"#),
        )
        .unwrap();
        std::fs::write(
            logs.join("canvas-rgbd.log"),
            format!("devices: {name_id} {mac_id} {email_id}\n"),
        )
        .unwrap();

        let bundle = Bundle::with_dirs(home, logs, PathBuf::from("machine/logs"), Box::new(machine));
        let written = bundle.write(&scrubber()).unwrap();
        let entries = read_zip_entries(written.path.as_deref().unwrap());
        let joined: String = entries.values().map(String::as_str).collect::<Vec<_>>().join("\n");

        for secret in ["alice", "-KB", "AA:BB:CC:DD:EE:FF", "example.invalid", "<user>", "<mac>", "<email>"] {
            assert!(!joined.to_ascii_lowercase().contains(&secret.to_ascii_lowercase()), "leaked {secret}: {joined}");
        }

        // Same device id must get the same device-N number across every file where it appears.
        let log_line = entries["logs/canvas-rgbd.log"].trim();
        let aliases: Vec<&str> = log_line.strip_prefix("devices: ").unwrap().split_whitespace().collect();
        assert_eq!(aliases.len(), 3, "{log_line}");
        let [name_alias, mac_alias, email_alias] = [aliases[0], aliases[1], aliases[2]];
        assert_ne!(name_alias, mac_alias);
        assert_ne!(name_alias, email_alias);
        assert_ne!(mac_alias, email_alias);

        let zones: serde_json::Value = serde_json::from_str(&entries["config/zones.json"]).unwrap();
        assert!(zones["sizes"][name_alias].is_object(), "zones missing {name_alias}: {zones}");
        assert!(zones["sizes"][mac_alias].is_object(), "zones missing {mac_alias}: {zones}");

        let lights: serde_json::Value = serde_json::from_str(&entries["config/lights.json"]).unwrap();
        assert_eq!(lights["lights"][0]["device_id"], name_alias, "{lights}");
        assert_eq!(lights["lights"][1]["device_id"], mac_alias, "{lights}");

        let peripherals: serde_json::Value = serde_json::from_str(&entries["config/peripherals.json"]).unwrap();
        assert!(peripherals["peripherals"][email_alias].is_object(), "peripherals missing {email_alias}: {peripherals}");
    }

    #[test]
    fn a_light_keeps_the_number_of_its_device() {
        let texts = [
            r#"{"id":"openrgb:Alice-KB#z0p12","device_id":"openrgb:Alice-KB"}"#.to_string(),
            r#"{"members":["openrgb:Alice-KB#z0p12","openrgb:Only-A-Light#z3"]}"#.to_string(),
            "wrote openrgb:Alice-KB#z0p12\n".to_string(),
        ];
        let aliases = aliases_for(&texts);
        assert_eq!(aliases.len(), 2, "{aliases:?}");
        let kb = &aliases.iter().find(|(id, _)| id == "openrgb:Alice-KB").unwrap().1;
        let other = &aliases.iter().find(|(id, _)| id == "openrgb:Only-A-Light").unwrap().1;
        assert_eq!(apply_aliases(&texts[0], &aliases).0, format!(r#"{{"id":"{kb}#z0p12","device_id":"{kb}"}}"#));
        assert_eq!(apply_aliases(&texts[1], &aliases).0, format!(r#"{{"members":["{kb}#z0p12","{other}#z3"]}}"#));
        assert_eq!(apply_aliases(&texts[2], &aliases).0, format!("wrote {kb}#z0p12\n"));

        // Only a light's own ending goes: these are ids of their own.
        for whole in ["hid:AB#zone", "hid:AB#z", "hid:AB#z1p", "hid:AB#z1x", "#z1"] {
            assert_eq!(device_of_light(whole), whole);
        }
    }

    #[test]
    fn user_typed_scene_and_effect_names_stay_visible() {
        let (home, logs, machine) = tree();
        std::fs::write(
            home.join("scenes.json"),
            r#"{"schema_version":1,"active":"s1","scenes":[{"id":"s1","name":"Cozy Desk","rev":1,"groups":[{"id":"g1","name":"Warm Glow","members":[],"plays":{"type":"effect","effect":"html:aurora-night","props":{}}}]}]}"#,
        )
        .unwrap();
        let bundle = Bundle::with_dirs(home, logs, PathBuf::from("machine/logs"), Box::new(machine));
        let written = bundle.write(&scrubber()).unwrap();
        let entries = read_zip_entries(written.path.as_deref().unwrap());
        let scenes = &entries["config/scenes.json"];
        assert!(scenes.contains("Cozy Desk"), "{scenes}");
        assert!(scenes.contains("Warm Glow"), "{scenes}");
        assert!(scenes.contains("aurora-night"), "{scenes}");
    }
}
