//! Going back to the version before an update (#1108): that release's Setup is downloaded,
//! checked against the release key and run. Nothing here talks to the background service, so it
//! works when the service does not answer.

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Deserialize;

use crate::launch::{self, RunError, Started};
use crate::release::{self, DownloadPolicy};

/// What there is to go back to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rollback {
    /// The earlier version, like `0.25.2`.
    pub version: String,
    /// Whether the settings that version left were copied, so [`Settings::Before`] can be chosen.
    pub settings_copy: bool,
    home: PathBuf,
    running: String,
}

/// Which settings the earlier version should start with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settings {
    /// The settings from before the update.
    Before,
    /// The settings as they are now.
    Keep,
}

/// A downloaded Setup that passed the signature check, held so nobody can change it. Dropping it
/// deletes the download.
#[derive(Debug)]
pub struct Installer {
    version: String,
    running: String,
    home: PathBuf,
    path: PathBuf,
    held: Option<File>,
    /// The rollback lock, kept until the download is gone.
    _turn: File,
}

impl Drop for Installer {
    fn drop(&mut self) {
        self.held.take();
        remove_download(&self.path);
    }
}

impl Installer {
    pub fn version(&self) -> &str {
        &self.version
    }
}

/// Why there is no checked Setup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
    Offline,
    NoSuchRelease,
    RateLimited,
    /// The file is not that release's Setup: a wrong key, a changed file or another version.
    BadSignature(String),
    Cancelled,
    DiskFull,
    Other(String),
}

/// Why Setup did not go back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartError {
    /// An update or another rollback is under way; nothing was started.
    Busy(String),
    /// The person declined Windows' permission prompt; nothing changed.
    Declined,
    /// Setup ended before it changed anything; its own message says why.
    Stopped { code: u32 },
    /// Setup ended after it began to change files.
    Unfinished { code: Option<u32> },
    /// Nothing was started; the words say why.
    NotStarted(String),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Offline => "There is no internet connection, which going back needs.",
            Self::NoSuchRelease => "That release is not on GitHub.",
            Self::RateLimited => "GitHub is not taking more downloads from this address for now. Try again later.",
            Self::BadSignature(why) => return write!(f, "The download failed its signature check: {why}"),
            Self::Cancelled => "The download was canceled.",
            Self::DiskFull => "The disk is full, so the download could not be saved.",
            Self::Other(why) => why,
        })
    }
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy(why) | Self::NotStarted(why) => f.write_str(why),
            Self::Declined => f.write_str("Permission was declined. Nothing changed."),
            Self::Stopped { .. } => {
                f.write_str("Setup stopped before changing anything. Its own message says why.")
            }
            Self::Unfinished { code: Some(code) } => {
                write!(f, "Going back did not finish (setup code {code}). Run it again.")
            }
            Self::Unfinished { code: None } => {
                f.write_str("Setup was started, and whether it finished is not known.")
            }
        }
    }
}

impl std::error::Error for FetchError {}
impl std::error::Error for StartError {}

/// What there is to go back to from `running`, from the settings copies in `home`. Reads files
/// only. Never a version that is as new or newer, a pre-release, or one below
/// [`FIRST_WITH_ROLLBACK`]; and none at all after the last version change went down.
pub fn available(home: &Path, running: &str) -> Option<Rollback> {
    available_from(home, running, FIRST_WITH_ROLLBACK)
}

/// The first release that can be gone back to, and the first with going back: older ones lack the
/// security fixes of 0.25.0 and the settings copy this relies on.
pub const FIRST_WITH_ROLLBACK: &str = "0.26.0";

/// [`available`] with another floor, for tests with release numbers of their own.
pub fn available_from(home: &Path, running: &str, floor: &str) -> Option<Rollback> {
    let own = semver::Version::parse(running).ok()?;
    let floor = semver::Version::parse(floor).ok()?;
    let earlier = |text: &str| {
        semver::Version::parse(text).is_ok_and(|v| v.pre.is_empty() && v < own && v >= floor)
    };
    let backups = home.join(BACKUPS);
    // What last ran is newer than this: the last change went down, and going back twice is not
    // supported.
    let newer = |name| {
        let ran = std::fs::read_to_string(backups.join(name)).ok();
        ran.and_then(|ran| semver::Version::parse(ran.trim()).ok()).is_some_and(|ran| ran > own)
    };
    if newer("last-version") || newer("copy-missed") {
        return None;
    }
    let found = |version: String, settings_copy| Rollback {
        version,
        settings_copy,
        home: home.to_path_buf(),
        running: running.to_string(),
    };
    // An update whose background service never recorded a start: the version before it is the
    // last one that did, and nothing has touched its settings since.
    if let Ok(last) = std::fs::read_to_string(backups.join("last-version")) {
        let last = last.trim().to_string();
        if earlier(&last) {
            return Some(found(last, false));
        }
    }
    let version = std::fs::read_dir(&backups)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_none_or(|e| e != "part"))
        .filter_map(|path| read_manifest(&path))
        .filter(|manifest| manifest.to == running)
        .max_by_key(|manifest| manifest.seq)?
        .from
        .filter(|from| earlier(from))?;
    let settings_copy = has_settings_copy(home, &version);
    Some(found(version, settings_copy))
}

const BACKUPS: &str = "version-backups";
/// The request the earlier version's background service reads on its first start (#1104).
const RESTORE_REQUEST: &str = "restore-request.json";
const DOWNLOADS: &str = "rollback-download";
/// The largest installer the updater takes (`canvas-svc`'s `MAX_INSTALLER_BYTES`).
const MAX_SETUP_BYTES: u64 = 256 * 1024 * 1024;
const MAX_SIGNATURE_BYTES: u64 = 4096;

#[derive(Deserialize)]
struct Manifest {
    from: Option<String>,
    to: String,
    #[serde(default)]
    seq: u64,
    #[serde(default)]
    files: Vec<String>,
}

fn read_manifest(copy: &Path) -> Option<Manifest> {
    serde_json::from_slice(&std::fs::read(copy.join("manifest.json")).ok()?).ok()
}

/// Whether the background service would put settings back for `version`: the copy its
/// `latest-<version>` names, with every file it lists.
fn has_settings_copy(home: &Path, version: &str) -> bool {
    let label: String = version
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' })
        .collect();
    let backups = home.join(BACKUPS);
    let Ok(name) = std::fs::read_to_string(backups.join(format!("latest-{label}"))) else {
        return false;
    };
    let copy = backups.join(name.trim());
    read_manifest(&copy).is_some_and(|m| {
        m.from.as_deref() == Some(version)
            && !m.files.is_empty()
            && m.files.iter().all(|file| copy.join(file).is_file())
    })
}

/// Downloads that release's Setup and checks it. Blocks; `progress` gets the bytes so far and
/// the total when known; set `cancel` to stop.
pub fn fetch(
    rollback: &Rollback,
    progress: &mut dyn FnMut(u64, Option<u64>),
    cancel: &AtomicBool,
) -> Result<Installer, FetchError> {
    fetch_from(&Source::production(), rollback, progress, cancel)
}

/// Starts the checked Setup and waits for it. Setup ends every canvas-rgb program, so a caller
/// says what it has to say first. `Ok` means Setup ran to its end.
pub fn start(installer: Installer, settings: Settings) -> Result<(), StartError> {
    start_with(installer, settings, &Runner::real(), &mut || {})
}

/// Where releases come from. Production is GitHub and the release key; tests use a server on
/// this PC and a key of their own.
#[derive(Debug, Clone)]
pub struct Source {
    /// The address releases are under, without a trailing slash.
    pub base: String,
    pub pubkey: String,
    pub policy: DownloadPolicy,
    /// The oldest version taken from here: [`FIRST_WITH_ROLLBACK`] in production.
    pub floor: String,
}

impl Source {
    pub fn production() -> Self {
        Self {
            base: "https://github.com/iAmChumby/canvas-rgb/releases/download".into(),
            pubkey: canvas_proto::consts::UPDATE_PUBKEY.into(),
            policy: DownloadPolicy::production(),
            floor: FIRST_WITH_ROLLBACK.into(),
        }
    }
}

/// The effects on this PC, apart from the file work, so a test never starts a program.
pub struct Runner<'a> {
    pub launch: &'a dyn Fn(&Path) -> Result<Started, RunError>,
    /// Blocks until the started Setup ends and gives its exit code.
    pub wait: &'a dyn Fn(Started) -> Option<u32>,
    /// Whether a canvas-rgb Setup is already running.
    pub setup_running: &'a dyn Fn() -> bool,
    /// The install folder, where a running update holds its lock.
    pub app_dir: PathBuf,
}

impl Runner<'static> {
    /// The real effects on this PC.
    pub fn real() -> Self {
        let exe = std::env::current_exe().unwrap_or_default();
        Self {
            launch: &|path| launch::start_non_elevated(path, launch::INSTALLER_ARGS),
            wait: &|started| started.and_then(launch::wait_and_close),
            setup_running: &setup_running,
            app_dir: exe.parent().map(PathBuf::from).unwrap_or_default(),
        }
    }
}

pub fn fetch_from(
    source: &Source,
    rollback: &Rollback,
    progress: &mut dyn FnMut(u64, Option<u64>),
    cancel: &AtomicBool,
) -> Result<Installer, FetchError> {
    let version = &rollback.version;
    let old_enough = semver::Version::parse(version)
        .ok()
        .zip(semver::Version::parse(&source.floor).ok())
        .is_some_and(|(version, floor)| version >= floor);
    if !old_enough {
        return Err(FetchError::Other(format!("canvas-rgb cannot go back to a version before {}.", source.floor)));
    }
    // One rollback at a time, from the download on: each clears what earlier ones left. Windows
    // drops the handle however this process ends.
    let turn = open_alone(&rollback.home.join("rollback.lock"), true).map_err(|e| match e.raw_os_error() {
        // ERROR_SHARING_VIOLATION.
        Some(32) => FetchError::Other(BUSY_ROLLBACK.into()),
        _ => local(&e),
    })?;
    let name = format!("canvas-rgb-setup-{version}.exe");
    let url = format!("{}/v{version}/{name}", source.base);

    let mut signature = Vec::new();
    download(source, &format!("{url}.sig"), MAX_SIGNATURE_BYTES, &mut signature, &mut |_, _| {}, cancel)?;

    let folder = new_folder(&rollback.home)?;
    let mut installer = Installer {
        version: version.clone(),
        running: rollback.running.clone(),
        home: rollback.home.clone(),
        path: folder.join(&name),
        held: None,
        _turn: turn,
    };
    let mut file = OpenOptions::new().write(true).create_new(true).open(&installer.path).map_err(|e| local(&e))?;
    download(source, &url, MAX_SETUP_BYTES, &mut file, progress, cancel)?;
    file.sync_all().map_err(|e| local(&e))?;
    drop(file);

    // Held from before the check, so what was checked is what runs.
    let mut held = read_only_hold(&installer.path).map_err(|e| local(&e))?;
    let mut bytes = Vec::new();
    held.read_to_end(&mut bytes).map_err(|e| local(&e))?;
    let signature = String::from_utf8_lossy(&signature);
    let signed = release::verified_version(&source.pubkey, &bytes, &signature)
        .map_err(|e| FetchError::BadSignature(format!("{e}.")))?;
    if signed != *version {
        return Err(FetchError::BadSignature(format!("it is signed as {signed}, and {version} was asked for.")));
    }
    installer.held = Some(held);
    Ok(installer)
}

/// Opens a file so that nobody can write, rename or delete it while the handle lives.
fn read_only_hold(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ only.
        options.share_mode(1);
    }
    options.open(path)
}

fn remove_download(path: &Path) {
    let _ = std::fs::remove_file(path);
    if let Some(folder) = path.parent() {
        let _ = std::fs::remove_dir(folder);
    }
}

/// A folder of this download's own, after clearing what earlier ones left.
fn new_folder(home: &Path) -> Result<PathBuf, FetchError> {
    let root = home.join(DOWNLOADS);
    // Never write or delete through a link.
    if std::fs::symlink_metadata(&root).is_ok_and(|m| !m.is_dir() || is_link(&m)) {
        return Err(FetchError::Other(format!("{DOWNLOADS} in canvas-rgb's settings folder is not a folder.")));
    }
    std::fs::create_dir_all(&root).map_err(|e| local(&e))?;
    for entry in std::fs::read_dir(&root).map_err(|e| local(&e))?.flatten() {
        // One that a Setup still runs from stays for the next try.
        if entry.metadata().is_ok_and(|m| m.is_dir() && !is_link(&m)) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
    // A name no other program can have made or prepared: the standard library seeds its hasher
    // from the system's random numbers. `create_dir` refuses one that is already there.
    let random = || std::hash::BuildHasher::hash_one(&std::collections::hash_map::RandomState::new(), DOWNLOADS);
    let folder = root.join(format!("{:016x}{:016x}", random(), random()));
    std::fs::create_dir(&folder).map_err(|e| local(&e))?;
    Ok(folder)
}

fn is_link(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_REPARSE_POINT: a junction or a symlink.
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

/// A failure on this PC.
fn local(error: &std::io::Error) -> FetchError {
    // ERROR_DISK_FULL and ERROR_HANDLE_DISK_FULL.
    if error.kind() == std::io::ErrorKind::StorageFull || matches!(error.raw_os_error(), Some(112 | 39)) {
        FetchError::DiskFull
    } else {
        FetchError::Other(format!("The download could not be saved: {error}"))
    }
}

/// A failure to get an answer from the server.
fn network(error: ureq::Error) -> FetchError {
    use std::io::ErrorKind as K;
    let offline = match &error {
        ureq::Error::HostNotFound | ureq::Error::ConnectionFailed => true,
        ureq::Error::Io(e) => {
            matches!(
                e.kind(),
                K::ConnectionRefused | K::NotConnected | K::AddrNotAvailable | K::HostUnreachable | K::NetworkUnreachable | K::NetworkDown
            )
            // The name could not be looked up: WSAHOST_NOT_FOUND, WSATRY_AGAIN, WSANO_DATA.
            || matches!(e.raw_os_error(), Some(11001 | 11002 | 11004))
        }
        _ => false,
    };
    if offline {
        FetchError::Offline
    } else {
        FetchError::Other(format!("The download failed: {error}"))
    }
}

/// One GET into `sink`, under the updater's rules: every address, redirects too, is on the
/// host list, and no more than `limit` bytes are taken.
fn download(
    source: &Source,
    url: &str,
    limit: u64,
    sink: &mut dyn Write,
    progress: &mut dyn FnMut(u64, Option<u64>),
    cancel: &AtomicBool,
) -> Result<(), FetchError> {
    let cancelled = || cancel.load(Ordering::SeqCst).then_some(FetchError::Cancelled);
    let mut config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        // Followed here, so that each address is checked first.
        .max_redirects(0)
        .max_redirects_will_error(false)
        .timeout_connect(Some(Duration::from_secs(30)))
        .timeout_recv_response(Some(Duration::from_secs(60)))
        .timeout_recv_body(Some(Duration::from_secs(15 * 60)));
    if !source.policy.https_only {
        config = config.proxy(None);
    }
    let agent: ureq::Agent = config.build().into();
    let mut url = url::Url::parse(url).map_err(|e| FetchError::Other(format!("The release address is wrong: {e}")))?;
    let mut redirects = 0;
    let response = loop {
        if let Some(stop) = cancelled() {
            return Err(stop);
        }
        source.policy.check(&url).map_err(|why| FetchError::Other(format!("The download was refused: {why}.")))?;
        let response = agent.get(url.as_str()).call().map_err(network)?;
        let header = |name: &str| response.headers().get(name).and_then(|v| v.to_str().ok()).map(str::trim);
        match response.status().as_u16() {
            200 => break response,
            301 | 302 | 303 | 307 | 308 if redirects < 5 => {
                let next = header("location").and_then(|to| url.join(to).ok());
                url = next.ok_or_else(|| FetchError::Other("The download was sent nowhere.".into()))?;
                redirects += 1;
            }
            404 => return Err(FetchError::NoSuchRelease),
            429 => return Err(FetchError::RateLimited),
            403 if header("x-ratelimit-remaining") == Some("0") => return Err(FetchError::RateLimited),
            status => return Err(FetchError::Other(format!("GitHub answered {status}."))),
        }
    };
    let total = response.body().content_length();
    let too_big = || FetchError::Other("The download is bigger than any Setup of canvas-rgb.".into());
    if total.is_some_and(|total| total > limit) {
        return Err(too_big());
    }
    let cut_off = || FetchError::Other("The download was cut off. Try again.".into());
    let mut body = response.into_body().into_reader();
    let mut buffer = [0u8; 64 * 1024];
    let mut done = 0u64;
    loop {
        if let Some(stop) = cancelled() {
            return Err(stop);
        }
        let read = body.read(&mut buffer).map_err(|_| cut_off())?;
        if read == 0 {
            break;
        }
        done += read as u64;
        if done > limit {
            return Err(too_big());
        }
        sink.write_all(&buffer[..read]).map_err(|e| local(&e))?;
        progress(done, total);
    }
    if total.is_some_and(|total| done < total) {
        return Err(cut_off());
    }
    Ok(())
}

const BUSY_ROLLBACK: &str = "canvas-rgb is already going back to an earlier version.";
const BUSY_UPDATE: &str = "A canvas-rgb setup is already running. Wait for it to finish, then try again.";

pub fn start_with(
    installer: Installer,
    settings: Settings,
    runner: &Runner<'_>,
    on_running: &mut dyn FnMut(),
) -> Result<(), StartError> {
    let not_started = |why: String| StartError::NotStarted(why);
    let home = &installer.home;
    // A running update holds this from its first copied file to its end (#950).
    match open_alone(&runner.app_dir.join("update-running.lock"), false) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(StartError::Busy(BUSY_UPDATE.into())),
        _ => {}
    }
    if (runner.setup_running)() {
        return Err(StartError::Busy(BUSY_UPDATE.into()));
    }
    let request = home.join(RESTORE_REQUEST);
    match settings {
        Settings::Before => {
            if !has_settings_copy(home, &installer.version) {
                return Err(not_started("There is no settings copy from before the update.".into()));
            }
            write_request(&request, &installer.version, &installer.running)
                .map_err(|e| not_started(format!("Could not save the choice of settings, so nothing was started: {e}")))?;
        }
        Settings::Keep => remove_request(&request).map_err(|e| {
            not_started(format!("An earlier choice of settings could not be removed, so nothing was started: {e}"))
        })?,
    }
    // Nothing was installed: take the request away, and say so if that fails.
    let undone = |error: StartError| match remove_request(&request) {
        Ok(()) => error,
        Err(e) => not_started(format!("{error} Delete {RESTORE_REQUEST} in canvas-rgb's settings folder: {e}")),
    };
    let started = match (runner.launch)(&installer.path) {
        Ok(started) => started,
        Err(RunError::Declined) => return Err(undone(StartError::Declined)),
        Err(RunError::Failed(why)) => return Err(undone(not_started(why))),
    };
    on_running();
    match (runner.wait)(started) {
        Some(0) => Ok(()),
        Some(launch::SETUP_CANCELLED_CODE) => Err(undone(StartError::Declined)),
        // Inno Setup's code for a failure while copying, and ours for a failed step after the copy:
        // the earlier version may well be what starts next, so the request stays.
        Some(code @ (4 | 10 | 11)) => Err(StartError::Unfinished { code: Some(code) }),
        Some(code) => Err(undone(StartError::Stopped { code })),
        None => Err(StartError::Unfinished { code: None }),
    }
}

/// Opens a file that nobody else has open, and keeps it so.
fn open_alone(path: &Path, create: bool) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    if create {
        options.write(true).create(true).truncate(false);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(0);
    }
    options.open(path)
}

fn write_request(path: &Path, version: &str, from: &str) -> std::io::Result<()> {
    let temp = path.with_extension("json.tmp");
    let mut file = File::create(&temp)?;
    file.write_all(serde_json::json!({ "version": version, "from": from }).to_string().as_bytes())?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&temp, path)
}

fn remove_request(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// A canvas-rgb Setup by its process name: the downloaded installer, the service's staged copy,
/// and the `.tmp` process Inno Setup runs itself as.
fn is_setup_process(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let Some(stem) = name.strip_suffix(".exe").or_else(|| name.strip_suffix(".tmp")) else {
        return false;
    };
    stem.starts_with("canvas-rgb") && stem.contains("setup")
}

#[cfg(windows)]
fn setup_running() -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    // SAFETY: a snapshot handle read with an entry of the size it names, and closed once.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return false;
        };
        let mut entry = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut found = false;
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more && !found {
            let length = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
            found = is_setup_process(&String::from_utf16_lossy(&entry.szExeFile[..length]));
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
        found
    }
}

#[cfg(not(windows))]
fn setup_running() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Mutex};

    const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../app/src-tauri/tests/fixtures/update/");

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{FIXTURES}{name}")).unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    fn text(name: &str) -> String {
        String::from_utf8(fixture(name)).unwrap().trim().to_string()
    }

    /// A settings folder of its own, removed when the test ends.
    struct Home(PathBuf);

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn home() -> Home {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("canvas-rgb-back-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("version-backups")).unwrap();
        Home(dir)
    }

    impl Home {
        fn last(&self, version: &str) {
            std::fs::write(self.0.join("version-backups").join("last-version"), version).unwrap();
        }

        /// A whole copy as the background service leaves one, with its `latest-` pointer.
        fn copy(&self, seq: u64, from: &str, to: &str) -> PathBuf {
            let name = format!("{seq}-from-{from}");
            let dir = self.0.join("version-backups").join(&name);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("config.toml"), "old").unwrap();
            let manifest = serde_json::json!({"from": from, "to": to, "at": "x", "seq": seq, "files": ["config.toml"]});
            std::fs::write(dir.join("manifest.json"), manifest.to_string()).unwrap();
            std::fs::write(self.0.join("version-backups").join(format!("latest-{from}")), name).unwrap();
            dir
        }

        fn request(&self) -> Option<serde_json::Value> {
            let bytes = std::fs::read(self.0.join("restore-request.json")).ok()?;
            Some(serde_json::from_slice(&bytes).unwrap())
        }
    }

    fn offered(home: &Home, running: &str) -> Option<(String, bool)> {
        available_from(&home.0, running, "0.1.0").map(|r| (r.version, r.settings_copy))
    }

    fn pick(version: &str, copy: bool) -> Option<(String, bool)> {
        Some((version.into(), copy))
    }

    // ---- which version ----

    #[test]
    fn the_version_left_at_the_last_update_is_offered() {
        let home = home();
        home.copy(1, "1.0.0", "1.1.0");
        home.last("1.1.0");
        assert_eq!(offered(&home, "1.1.0"), pick("1.0.0", true));
    }

    #[test]
    fn after_an_update_whose_service_never_started_it_is_the_one_that_last_ran() {
        let home = home();
        home.copy(1, "1.0.0", "1.1.0");
        home.last("1.1.0");
        // 1.2.0 is installed and never recorded a start.
        assert_eq!(offered(&home, "1.2.0"), pick("1.1.0", false), "its settings are today's");
    }

    #[test]
    fn after_going_back_there_is_nothing_newer_to_offer() {
        let home = home();
        home.copy(1, "1.0.0", "1.1.0");
        home.copy(2, "1.1.0", "1.0.0");
        home.last("1.0.0");
        assert_eq!(offered(&home, "1.0.0"), None);
    }

    #[test]
    fn installing_the_same_version_again_changes_nothing() {
        let home = home();
        home.copy(1, "0.9.0", "1.0.0");
        home.copy(2, "1.0.0", "1.1.0");
        home.last("1.1.0");
        assert_eq!(offered(&home, "1.1.0"), pick("1.0.0", true));
    }

    #[test]
    fn a_missing_or_damaged_manifest_is_no_version() {
        let home = home();
        let copy = home.copy(1, "1.0.0", "1.1.0");
        home.last("1.1.0");
        std::fs::write(copy.join("manifest.json"), "{ half").unwrap();
        assert_eq!(offered(&home, "1.1.0"), None);
        std::fs::remove_file(copy.join("manifest.json")).unwrap();
        assert_eq!(offered(&home, "1.1.0"), None);
        std::fs::remove_dir_all(home.0.join("version-backups")).unwrap();
        assert_eq!(offered(&home, "1.1.0"), None);
    }

    #[test]
    fn a_pre_release_an_unknown_and_a_newer_version_are_never_offered() {
        let home = home();
        home.copy(1, "1.0.0-dev.1", "1.1.0");
        home.copy(2, "2.0.0", "1.1.0");
        let dir = home.0.join("version-backups").join("3-from-earlier");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("manifest.json"), r#"{"from":null,"to":"1.1.0","at":"x","seq":3}"#).unwrap();
        home.last("1.1.0");
        assert_eq!(offered(&home, "1.1.0"), None);
    }

    #[test]
    fn a_copy_that_lost_a_file_is_not_offered_for_the_settings() {
        let home = home();
        let copy = home.copy(1, "1.0.0", "1.1.0");
        home.last("1.1.0");
        std::fs::remove_file(copy.join("config.toml")).unwrap();
        assert_eq!(offered(&home, "1.1.0"), pick("1.0.0", false));
    }

    #[test]
    fn nothing_older_than_the_first_release_with_rollback_is_offered_or_fetched() {
        let home = home();
        home.copy(1, "0.25.2", "0.26.0");
        home.last("0.26.0");
        assert_eq!(available(&home.0, "0.26.0"), None);
        let found = wanted(&home, "0.1.1");
        let server = Server::start();
        server.release("payload.bin.sig");
        let source = Source { floor: "0.1.2".into(), ..server.source() };
        let refused = fetch_from(&source, &found, &mut |_, _| {}, &AtomicBool::new(false));
        assert!(refused.is_err(), "{refused:?}");
        assert_eq!(Source::production().floor, "0.26.0");
    }

    #[test]
    fn after_a_step_down_nothing_is_offered_until_an_update() {
        let pc = home();
        pc.copy(1, "0.9.0", "1.0.0");
        pc.copy(2, "1.0.0", "1.1.0");
        pc.copy(3, "1.1.0", "1.0.0");
        pc.last("1.0.0");
        assert_eq!(offered(&pc, "1.0.0"), None, "not the one before that either");
        pc.copy(4, "1.0.0", "1.1.0");
        pc.last("1.1.0");
        assert_eq!(offered(&pc, "1.1.0"), pick("1.0.0", true));
        // Gone down with no copy made: what last ran is newer than this.
        let missed = home();
        missed.copy(1, "0.9.0", "1.0.0");
        missed.last("2.0.0");
        assert_eq!(offered(&missed, "1.0.0"), None);
    }

    // ---- the download ----

    #[derive(Clone)]
    struct Answer {
        status: u16,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        /// The length promised, when it is more than what is sent.
        promise: Option<usize>,
    }

    fn ok(body: impl Into<Vec<u8>>) -> Answer {
        Answer { status: 200, headers: vec![], body: body.into(), promise: None }
    }

    /// A release server on this PC. Unknown paths are 404.
    struct Server {
        port: u16,
        routes: Arc<Mutex<std::collections::HashMap<String, Answer>>>,
    }

    impl Server {
        fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            let routes: Arc<Mutex<std::collections::HashMap<String, Answer>>> = Arc::default();
            let served = routes.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let mut stream = stream;
                    let mut request = Vec::new();
                    let mut buf = [0u8; 4096];
                    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                        match stream.read(&mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => request.extend_from_slice(&buf[..n]),
                        }
                    }
                    let line = String::from_utf8_lossy(&request).to_string();
                    let path = line.split_whitespace().nth(1).unwrap_or("/");
                    let answer = served.lock().unwrap().get(path).cloned();
                    let answer = answer.unwrap_or(Answer { status: 404, ..ok(Vec::new()) });
                    let length = answer.promise.unwrap_or(answer.body.len());
                    let mut head = format!("HTTP/1.1 {} X\r\nContent-Length: {length}\r\nConnection: close\r\n", answer.status);
                    for (name, value) in &answer.headers {
                        head.push_str(&format!("{name}: {value}\r\n"));
                    }
                    let _ = stream.write_all(format!("{head}\r\n").as_bytes());
                    let _ = stream.write_all(&answer.body);
                }
            });
            Self { port, routes }
        }

        fn set(&self, path: &str, answer: Answer) {
            self.routes.lock().unwrap().insert(path.into(), answer);
        }

        const EXE: &'static str = "/v0.1.1/canvas-rgb-setup-0.1.1.exe";

        fn release(&self, signature: &str) {
            self.set(Self::EXE, ok(fixture("payload.bin")));
            self.set(&format!("{}.sig", Self::EXE), ok(fixture(signature)));
        }

        fn source(&self) -> Source {
            Source {
                base: format!("http://127.0.0.1:{}", self.port),
                pubkey: text("test.key.pub"),
                policy: DownloadPolicy { https_only: false, hosts: vec!["127.0.0.1".into()] },
                floor: "0.1.0".into(),
            }
        }
    }

    fn wanted(home: &Home, version: &str) -> Rollback {
        home.copy(1, version, "1.1.0");
        home.last("1.1.0");
        available_from(&home.0, "1.1.0", "0.1.0").expect("something to go back to")
    }

    fn get(home: &Home, source: &Source) -> Result<Installer, FetchError> {
        fetch_from(source, &wanted(home, "0.1.1"), &mut |_, _| {}, &AtomicBool::new(false))
    }

    fn downloads(home: &Home) -> usize {
        fn count(dir: &Path) -> usize {
            let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
            entries.flatten().map(|e| if e.path().is_dir() { count(&e.path()) } else { 1 }).sum()
        }
        count(&home.0.join("rollback-download"))
    }

    #[test]
    fn a_signed_release_is_downloaded_held_and_deleted_afterwards() {
        let (home, server) = (home(), Server::start());
        server.release("payload.bin.sig");
        let seen = Cell::new(0);
        let found = wanted(&home, "0.1.1");
        let installer = fetch_from(&server.source(), &found, &mut |n, _| seen.set(n), &AtomicBool::new(false)).unwrap();
        assert_eq!(installer.version(), "0.1.1");
        assert_eq!(seen.get(), fixture("payload.bin").len() as u64);
        #[cfg(windows)]
        {
            assert!(std::fs::write(&installer.path, "swapped").is_err(), "not writable");
            assert!(std::fs::remove_file(&installer.path).is_err(), "not removable");
        }
        drop(installer);
        assert_eq!(downloads(&home), 0);
    }

    #[test]
    fn a_redirect_to_a_listed_host_is_followed_and_one_elsewhere_is_not() {
        let (home, server) = (home(), Server::start());
        server.release("payload.bin.sig");
        server.set("/moved", ok(fixture("payload.bin")));
        let to = |url: String| Answer { status: 302, headers: vec![("Location".into(), url)], ..ok(Vec::new()) };
        server.set(Server::EXE, to(format!("http://127.0.0.1:{}/moved", server.port)));
        assert!(get(&home, &server.source()).is_ok());
        server.set(Server::EXE, to(format!("http://localhost:{}/moved", server.port)));
        let refused = get(&home, &server.source()).unwrap_err();
        assert!(refused.to_string().contains("not on the list"), "{refused}");
        assert_eq!(downloads(&home), 0);
    }

    #[test]
    fn a_file_signed_for_another_version_or_by_another_key_is_refused() {
        let (home, server) = (home(), Server::start());
        for signature in ["payload.v010.sig", "payload.nover.sig"] {
            server.release(signature);
            let refused = get(&home, &server.source());
            assert!(matches!(refused, Err(FetchError::BadSignature(_))), "{signature}: {refused:?}");
        }
        server.release("payload.bin.sig");
        let other = Source { pubkey: text("other.key.pub"), ..server.source() };
        assert!(matches!(get(&home, &other), Err(FetchError::BadSignature(_))));
        server.set(Server::EXE, ok("changed"));
        assert!(matches!(get(&home, &server.source()), Err(FetchError::BadSignature(_))));
        assert_eq!(downloads(&home), 0, "nothing refused is left behind");
    }

    #[test]
    fn a_cut_off_download_is_refused() {
        let (home, server) = (home(), Server::start());
        server.release("payload.bin.sig");
        let payload = fixture("payload.bin");
        server.set(Server::EXE, Answer { promise: Some(payload.len() + 100), ..ok(payload) });
        let refused = get(&home, &server.source()).unwrap_err();
        assert!(refused.to_string().contains("cut off"), "{refused}");
        assert_eq!(downloads(&home), 0);
    }

    #[test]
    fn each_way_of_having_no_file_is_told_apart() {
        let (home, server) = (home(), Server::start());
        assert_eq!(get(&home, &server.source()).unwrap_err(), FetchError::NoSuchRelease);
        let limited = Answer { status: 403, headers: vec![("x-ratelimit-remaining".into(), "0".into())], ..ok("") };
        server.set(&format!("{}.sig", Server::EXE), limited);
        assert_eq!(get(&home, &server.source()).unwrap_err(), FetchError::RateLimited);
        server.release("payload.bin.sig");
        let cancelled = fetch_from(&server.source(), &wanted(&home, "0.1.1"), &mut |_, _| {}, &AtomicBool::new(true));
        assert_eq!(cancelled.unwrap_err(), FetchError::Cancelled);
        // A port nothing listens on.
        let gone = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let offline = Source { base: format!("http://127.0.0.1:{gone}"), ..server.source() };
        assert_eq!(get(&home, &offline).unwrap_err(), FetchError::Offline);
        assert_eq!(local(&std::io::Error::from_raw_os_error(112)), FetchError::DiskFull);
    }

    #[test]
    fn a_name_that_cannot_be_looked_up_is_offline() {
        for code in [11001, 11002, 11004] {
            let error = ureq::Error::Io(std::io::Error::from_raw_os_error(code));
            assert_eq!(network(error), FetchError::Offline, "{code}");
        }
        // The same on the hop a redirect leads to.
        let (home, server) = (home(), Server::start());
        server.release("payload.bin.sig");
        let to = vec![("Location".into(), "http://nowhere.invalid/file".into())];
        server.set(Server::EXE, Answer { status: 302, headers: to, ..ok(Vec::new()) });
        let mut source = server.source();
        source.policy.hosts.push("nowhere.invalid".into());
        assert_eq!(get(&home, &source).unwrap_err(), FetchError::Offline);
    }

    #[cfg(windows)]
    #[test]
    fn a_second_download_leaves_the_first_ones_file() {
        let (home, server) = (home(), Server::start());
        server.release("payload.bin.sig");
        let found = wanted(&home, "0.1.1");
        let first = fetch_from(&server.source(), &found, &mut |_, _| {}, &AtomicBool::new(false)).unwrap();
        let second = fetch_from(&server.source(), &found, &mut |_, _| {}, &AtomicBool::new(false));
        assert_eq!(second.unwrap_err().to_string(), BUSY_ROLLBACK);
        assert!(first.path.is_file());
        drop(first);
        assert!(get(&home, &server.source()).is_ok(), "free again");
    }

    #[test]
    fn each_download_has_a_new_folder_nobody_can_name_beforehand() {
        let (home, server) = (home(), Server::start());
        server.release("payload.bin.sig");
        let name = || {
            let installer = get(&home, &server.source()).unwrap();
            let folder = installer.path.parent().unwrap().file_name().unwrap().to_str().unwrap().to_string();
            folder
        };
        let (first, second) = (name(), name());
        assert!(first.len() == 32 && first.chars().all(|c| c.is_ascii_hexdigit()), "{first}");
        assert_ne!(first, second);
    }

    #[test]
    fn setup_is_announced_only_once_it_runs() {
        for (launch, busy, said) in [
            (Ok(()), true, 0),
            (Err(RunError::Declined), false, 0),
            (Err(RunError::Failed("no".into())), false, 0),
            (Ok(()), false, 1),
        ] {
            let (home, server) = (home(), Server::start());
            server.release("payload.bin.sig");
            let installer = get(&home, &server.source()).unwrap();
            let announced = Cell::new(0);
            let _ = start_with(
                installer,
                Settings::Keep,
                &Runner {
                    launch: &|_| launch.clone().map(|()| None),
                    wait: &|_| Some(0),
                    setup_running: &|| busy,
                    app_dir: home.0.join("app"),
                },
                &mut || announced.set(announced.get() + 1),
            );
            assert_eq!(announced.get(), said, "{launch:?} busy {busy}");
        }
    }

    // ---- starting Setup ----

    struct Run {
        launched: bool,
        result: Result<(), StartError>,
    }

    fn run(home: &Home, settings: Settings, launch: Result<(), RunError>, code: Option<u32>, busy: bool) -> Run {
        let server = Server::start();
        server.release("payload.bin.sig");
        let installer = get(home, &server.source()).unwrap();
        let launched = Cell::new(false);
        let result = start_with(
            installer,
            settings,
            &Runner {
                launch: &|_| {
                    launched.set(true);
                    launch.clone().map(|()| None)
                },
                wait: &|_| code,
                setup_running: &|| busy,
                app_dir: home.0.join("app"),
            },
            &mut || {},
        );
        Run { launched: launched.get(), result }
    }

    #[test]
    fn before_asks_for_the_settings_and_keep_takes_an_old_request_away() {
        let home = home();
        let before = run(&home, Settings::Before, Ok(()), Some(0), false);
        assert_eq!(before.result, Ok(()));
        assert_eq!(home.request(), Some(serde_json::json!({"version": "0.1.1", "from": "1.1.0"})));
        run(&home, Settings::Keep, Ok(()), Some(0), false).result.unwrap();
        assert_eq!(home.request(), None);
        assert_eq!(downloads(&home), 0);
    }

    #[test]
    fn each_way_setup_can_end_says_what_is_known_and_keeps_only_a_useful_request() {
        for (launch, code, expected, kept) in [
            (Err(RunError::Declined), None, StartError::Declined, false),
            (Ok(()), Some(2), StartError::Declined, false),
            (Ok(()), Some(7), StartError::Stopped { code: 7 }, false),
            (Ok(()), Some(10), StartError::Unfinished { code: Some(10) }, true),
            (Ok(()), None, StartError::Unfinished { code: None }, true),
        ] {
            let home = home();
            let ran = run(&home, Settings::Before, launch, code, false);
            assert_eq!(ran.result, Err(expected));
            assert_eq!(home.request().is_some(), kept, "{code:?}");
        }
    }

    #[test]
    fn before_without_a_copy_and_a_busy_pc_start_nothing() {
        let home = home();
        let busy = run(&home, Settings::Before, Ok(()), Some(0), true);
        assert!(matches!(busy.result, Err(StartError::Busy(_))) && !busy.launched);
        assert_eq!(home.request(), None);

        let found = wanted(&home, "0.1.1");
        let server = Server::start();
        server.release("payload.bin.sig");
        let installer = fetch_from(&server.source(), &found, &mut |_, _| {}, &AtomicBool::new(false)).unwrap();
        std::fs::remove_file(home.0.join("version-backups").join("latest-0.1.1")).unwrap();
        let launched = RefCell::new(false);
        let refused = start_with(
            installer,
            Settings::Before,
            &Runner {
                launch: &|_| {
                    *launched.borrow_mut() = true;
                    Ok(None)
                },
                wait: &|_| Some(0),
                setup_running: &|| false,
                app_dir: home.0.join("app"),
            },
            &mut || {},
        );
        assert!(matches!(refused, Err(StartError::NotStarted(_))) && !*launched.borrow(), "{refused:?}");
    }

    #[cfg(windows)]
    #[test]
    fn nothing_starts_while_an_update_or_another_rollback_holds_its_lock() {
        use std::os::windows::fs::OpenOptionsExt;
        let hold = |path: PathBuf| {
            std::fs::OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).open(path).unwrap()
        };
        let home = home();
        std::fs::create_dir_all(home.0.join("app")).unwrap();
        let held = hold(home.0.join("app/update-running.lock"));
        let busy = run(&home, Settings::Keep, Ok(()), Some(0), false);
        assert!(matches!(busy.result, Err(StartError::Busy(_))) && !busy.launched);
        drop(held);
        // Another rollback: not even the download.
        let _held = hold(home.0.join("rollback.lock"));
        let server = Server::start();
        server.release("payload.bin.sig");
        assert_eq!(get(&home, &server.source()).unwrap_err().to_string(), BUSY_ROLLBACK);
    }

    #[test]
    fn a_setup_is_known_by_its_process_name() {
        for name in ["canvas-rgb-setup-0.26.0.exe", "canvas-rgb-setup-0.26.0.tmp", "canvas-rgb-setup-12.exe"] {
            assert!(is_setup_process(name), "{name}");
        }
        for name in ["canvas-rgb.exe", "canvas-rgb-cli.exe", "canvas-rgbd.exe", "setup.exe"] {
            assert!(!is_setup_process(name), "{name}");
        }
    }
}
