//! Auto-update (#21). The tray checks the release feed, downloads the installer, checks its
//! signature and hands it over. The plugin (`tauri-plugin-updater`) is used verify-only: `check()`
//! and `download()` (which returns the bytes only after the signature passed). `install()` and
//! `download_and_install()` are never called; our Inno installer runs instead, after a second
//! signature check on the file we are about to hand over.
//!
//! The hand-over asks the service first (`service`, #43): it checks the file against the release
//! key again and runs setup as SYSTEM, so no permission prompt appears and the tray comes back as
//! the user. With no service to ask, the tray starts setup itself, non-elevated, and setup raises
//! its own permission prompt (`launch`). A service that refuses the file ends the update.
//!
//! The editor never touches the network or the file system here. It reads [`UpdateState`] and sends
//! the person's choices through the commands at the bottom.

mod go_back;
mod launch;
pub mod rules;
pub(crate) mod service;
pub(crate) mod state;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use canvas_proto::tauri::{
    CheckFailReason, GoBackStep, PreviousVersion, RollbackSettings, TrayPrefs, UpdateInfo, UpdatePhase, UpdateState,
    AFTER_UPDATE_ARG, EVT_UPDATE_STATE,
};

use semver::Version;
use serde::Deserialize;
use tauri::{AppHandle, Emitter, Manager, Runtime};
use tauri_plugin_updater::{Update, Updater, UpdaterExt};
use time::OffsetDateTime;
use url::Url;

use crate::log;
use rules::DownloadPolicy;
use service::{ServiceAnswer, ServiceAsker};
use canvas_client::rollback::FetchError;
use go_back::GoBack;
use state::Stored;

/// The file the installer writes into its install folder when it ran with `/UPDATE`.
pub const RESULT_FILE: &str = "update-result.json";

const PROGRESS_EVERY: Duration = Duration::from_millis(100);
/// How long a service-driven install may run before the tray stops waiting for its result file.
pub const SERVICE_FOLLOW_BOUND: Duration = Duration::from_secs(30 * 60);
/// How often the tray looks for that result file while it waits.
const SERVICE_POLL_EVERY: Duration = Duration::from_secs(5);
/// One download may take this long in all.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// True when the arguments hold `--after-update` (the installer's `/UPDATE` relaunch).
pub fn has_after_update_arg<S: AsRef<str>>(args: &[S]) -> bool {
    args.iter().any(|a| a.as_ref() == AFTER_UPDATE_ARG)
}

/// Where everything lives. Production values from [`Settings::production`]; the tests point it at
/// a temp folder and a fake release server.
#[derive(Debug, Clone)]
pub struct Settings {
    pub endpoint: Url,
    pub pubkey: String,
    pub policy: DownloadPolicy,
    pub updates_dir: PathBuf,
    pub state_path: PathBuf,
    /// `%LOCALAPPDATA%\canvas-rgb\tray\prefs.json`, beside `update.json`.
    pub prefs_path: PathBuf,
    /// `<install folder>\update-result.json`, written by the installer.
    pub result_path: PathBuf,
    /// `%LOCALAPPDATA%\canvas-rgb`: nothing from here down to a folder the tray writes in may be a
    /// junction or symlink.
    pub guard_root: PathBuf,
    /// How often download progress is sent (the tests send every chunk).
    pub progress_every: Duration,
    /// How long the download may take. The production value is generous; the tests set a short
    /// one, so a server that never finishes the answer fails the test instead of hanging it for
    /// the production's fifteen minutes (#242).
    pub download_timeout: Duration,
}

impl Settings {
    pub fn production() -> Self {
        let tray = crate::onboard::tray_data_dir();
        let install_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_default();
        Settings {
            endpoint: rules::ENDPOINT.parse().expect("the endpoint constant is a URL"),
            pubkey: rules::PUBKEY.to_string(),
            policy: DownloadPolicy::production(),
            updates_dir: tray.join("updates"),
            state_path: tray.join("update.json"),
            prefs_path: tray.join(canvas_proto::tauri::TRAY_PREFS_FILE),
            result_path: install_dir.join(RESULT_FILE),
            guard_root: tray.parent().map(Path::to_path_buf).unwrap_or(tray),
            progress_every: PROGRESS_EVERY,
            download_timeout: DOWNLOAD_TIMEOUT,
        }
    }
}

/// What the installer left behind (see `canvas-rgb.iss`, `/UPDATE`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct InstallResult {
    pub version: String,
    pub ok: bool,
    #[serde(default)]
    pub message: String,
}

fn read_result(path: &Path) -> Option<InstallResult> {
    // Lenient: the installer writes UTF-8 without a BOM, but a BOM or a stray byte must not hide its report.
    let bytes = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let bom = char::from_u32(0xFEFF).unwrap_or(' ');
    serde_json::from_str(text.trim_start_matches(bom)).ok()
}

/// The result file, only when it belongs to the run that started at `since`: written at or after
/// that moment. Inno deletes an old file only in PrepareToInstall, which never runs when Setup's own
/// permission prompt is declined, so a file from the previous update can still be there (#28).
fn read_fresh_result(path: &Path, since: SystemTime) -> Option<InstallResult> {
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    if modified < since {
        return None;
    }
    read_result(path)
}

/// When setup last wrote the result file, in milliseconds since the Unix epoch.
fn result_modified_ms(path: &Path) -> Option<u64> {
    std::fs::metadata(path).ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok().map(|d| d.as_millis() as u64)
}

/// The result file with the moment setup wrote it: together they name one report, so the same
/// file shown once is not news again, and a later attempt at the same version (a new file) is.
fn read_marked_result(path: &Path) -> Option<(InstallResult, u64)> {
    Some((read_result(path)?, result_modified_ms(path)?))
}

/// True when a report version is this tray's own or newer. A failure for a newer version is news
/// even though this tray still runs the old one: setup can fail before copying anything, leaving
/// the old tray to be started with the report. A failure for an older version is a stale file
/// from an update this tray has long passed.
fn failed_report_applies(version: &str, current: &Version) -> bool {
    match version.parse::<Version>() {
        Ok(v) => (v.major, v.minor, v.patch) >= (current.major, current.minor, current.patch),
        Err(_) => version == current.to_string(),
    }
}

fn since_of(ms: Option<u64>) -> Option<SystemTime> {
    ms.map(|ms| UNIX_EPOCH + Duration::from_millis(ms))
}

/// How a start with a `pending` version ends. Only the running version and the installer's own
/// report decide this; "pending" alone proves nothing.
#[derive(Debug, PartialEq, Eq)]
pub enum Settled {
    Updated,
    Failed(String),
}

pub fn settle(pending: &str, running: &str, result: Option<&InstallResult>) -> Settled {
    match result.filter(|r| r.version == pending) {
        Some(r) if !r.ok => Settled::Failed(if r.message.is_empty() {
            "The installer reported a failure.".to_string()
        } else {
            r.message.clone()
        }),
        Some(_) if running != pending => {
            Settled::Failed("Installed, but the old canvas-rgb is still running. Quit it and start it again.".into())
        }
        _ if running == pending => Settled::Updated,
        _ => Settled::Failed("The installer ended without finishing.".into()),
    }
}

/// The version the tray menu and tooltip offer: an available release the person has not skipped.
pub fn tray_version(state: &UpdateState) -> Option<String> {
    let available = state.available.as_ref()?;
    (state.skipped_version.as_deref() != Some(available.version.as_str())).then(|| available.version.clone())
}

/// What the tray says about a check that has no update to offer: what it is doing, or how it
/// ended. `None` while an update is on offer (its own row and tooltip line say it) and when no
/// check has run.
pub fn check_note_for(state: &UpdateState) -> Option<String> {
    if tray_version(state).is_some() {
        return None;
    }
    match &state.phase {
        UpdatePhase::Checking => Some("Checking for updates…".to_string()),
        UpdatePhase::UpToDate => Some("Up to date — checked just now".to_string()),
        UpdatePhase::CheckFailed { reason } => Some(match reason {
            CheckFailReason::Offline => "Couldn't reach the update server".to_string(),
            CheckFailReason::RateLimited => "The update server is busy; try again later".to_string(),
            CheckFailReason::Other => "Couldn't check for updates".to_string(),
        }),
        _ => None,
    }
}

/// What the tray shows about updates: the offer and the check note. A change in either one
/// rebuilds the menu and the tooltip.
fn tray_marks(state: &UpdateState) -> (Option<String>, Option<String>) {
    (tray_version(state), check_note_for(state))
}

fn in_flight(phase: &UpdatePhase) -> bool {
    matches!(
        phase,
        UpdatePhase::Checking
            | UpdatePhase::Downloading { .. }
            | UpdatePhase::Verifying
            | UpdatePhase::WaitingForUac
            | UpdatePhase::Installing
            | UpdatePhase::GoingBack { .. }
    )
}

pub type Launcher = Arc<dyn Fn(&Path) -> Result<launch::Started, launch::RunError> + Send + Sync>;

struct Inner {
    stored: state::Loaded<Stored>,
    /// What the person chose in the tray's prefs (#203). The tray is the only writer.
    prefs: crate::prefs::Loaded<TrayPrefs>,
    phase: UpdatePhase,
    available: Option<UpdateInfo>,
    update: Option<Update>,
    /// The version whose install did not finish, shown in the tray while the phase says so.
    install_failed_for: Option<String>,
    /// The install task this tray started, so Cancel download can stop it. Taken by a cancel;
    /// cleared by the task itself when it ends on its own. The number is the task's own (from
    /// `install_seq`), so an older task that ends late never clears a newer task's handle.
    install_task: Option<(u64, tauri::async_runtime::JoinHandle<()>)>,
    /// Numbers the install tasks this tray spawns.
    install_seq: u64,
    /// Bumped by every install start. A download's callbacks carry the number they started
    /// with, so one from an older, cancelled download can never write over a newer one.
    install_gen: u64,
    /// Set by Cancel download while a download runs. The install task reads it under the same
    /// lock it changes the phase with, so a cancel can never land on a verify or a launch.
    cancel_requested: bool,
    /// Set by Later and Skip, cleared when a check begins: one pressed while Update now checks
    /// calls off the install that would follow (#902).
    put_off: bool,
    /// A check has finished in this run of the tray. The offer remembered from before the run is
    /// rediscovered once, at the first automatic check; this keeps that rediscovery (and a feed
    /// that is down) from being retried on every poll of the same run (A-004).
    checked_this_run: bool,
    /// What there is to go back to, as last read by [`Controller::refresh_previous`].
    previous: Option<PreviousVersion>,
    /// Cancel download while going back sets it; each run has its own.
    go_back_cancel: Arc<AtomicBool>,
    go_back_error: Option<String>,
}

pub struct Controller {
    settings: Settings,
    current: Version,
    inner: Mutex<Inner>,
    launcher: Launcher,
    go_back: Arc<dyn GoBack>,
    /// Asked before the launcher. The default has no service, so the launcher always runs.
    service: ServiceAsker,
    /// Milliseconds since the Unix epoch. The tests move it.
    clock: Box<dyn Fn() -> u64 + Send + Sync>,
    on_change: Box<dyn Fn(&UpdateState) + Send + Sync>,
}

impl Controller {
    pub fn new(
        settings: Settings,
        current: Version,
        launcher: Launcher,
        on_change: Box<dyn Fn(&UpdateState) + Send + Sync>,
    ) -> Self {
        let stored = state::load_guarded(&settings.guard_root, &settings.state_path);
        let prefs = crate::prefs::load_guarded(&settings.guard_root, &settings.prefs_path);
        Controller {
            settings,
            current,
            inner: Mutex::new(Inner {
                stored,
                prefs,
                phase: UpdatePhase::Idle,
                available: None,
                update: None,
                install_failed_for: None,
                install_task: None,
                install_seq: 0,
                install_gen: 0,
                cancel_requested: false,
                put_off: false,
                checked_this_run: false,
                previous: None,
                go_back_cancel: Arc::default(),
                go_back_error: None,
            }),
            launcher,
            go_back: Arc::new(go_back::Library::on_this_pc()),
            service: Arc::new(|_: &Path, _: &str| ServiceAnswer::Unavailable),
            clock: Box::new(|| SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)),
            on_change,
        }
    }

    /// Replaces the clock the wait for a service-driven install is measured on.
    #[cfg(test)]
    pub fn with_clock(mut self, clock: Box<dyn Fn() -> u64 + Send + Sync>) -> Self {
        self.clock = clock;
        self
    }

    /// True while a start stamped `since_ms` is younger than [`SERVICE_FOLLOW_BOUND`].
    fn within_follow_bound(&self, since_ms: Option<u64>) -> bool {
        since_ms.is_some_and(|t| (self.clock)().saturating_sub(t) < SERVICE_FOLLOW_BOUND.as_millis() as u64)
    }

    /// Replaces what reads, downloads and starts an earlier version.
    #[cfg(test)]
    pub fn with_go_back(mut self, go_back: Arc<dyn GoBack>) -> Self {
        self.go_back = go_back;
        self
    }

    /// Replaces the "ask the service" step.
    pub fn with_service(mut self, service: ServiceAsker) -> Self {
        self.service = service;
        self
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn build_state(&self, inner: &Inner) -> UpdateState {
        UpdateState {
            current_version: self.current.to_string(),
            auto_check: inner.stored.auto_check,
            last_check: inner.stored.last_check.clone(),
            phase: inner.phase.clone(),
            available: inner.available.clone(),
            skipped_version: inner.stored.skipped_version.clone(),
            snoozed: state::snoozed(&inner.stored, OffsetDateTime::now_utc()),
            updated_to: inner.stored.updated_to.clone(),
            previous: inner.previous.clone(),
            went_back_to: inner.stored.went_back_to.clone(),
            go_back_error: inner.go_back_error.clone(),
        }
    }

    /// The version whose install did not finish, while the phase says so (for the tray tooltip).
    pub fn failed_version(&self) -> Option<String> {
        let inner = self.lock();
        matches!(inner.phase, UpdatePhase::InstallFailed { .. })
            .then(|| inner.install_failed_for.clone())
            .flatten()
    }

    pub fn state(&self) -> UpdateState {
        self.build_state(&self.lock())
    }

    // ---- the tray's prefs (#203) ----

    /// What the tray remembers between runs.
    pub fn prefs(&self) -> TrayPrefs {
        self.lock().prefs.value.clone()
    }

    /// Runs `f` on the inner state, saves the stored part, and tells the listeners.
    fn change(&self, f: impl FnOnce(&mut Inner)) -> UpdateState {
        let state = {
            let mut inner = self.lock();
            let before = inner.stored.clone();
            f(&mut inner);
            if inner.stored != before {
                let saved = match state::refuse_reparse(&self.settings.guard_root, &self.settings.state_path) {
                    Ok(()) => state::save(&self.settings.state_path, &inner.stored).map_err(|e| e.to_string()),
                    Err(why) => Err(why),
                };
                if let Err(e) = saved {
                    log::append(&format!("update: could not save {}: {e}", self.settings.state_path.display()));
                }
            }
            self.build_state(&inner)
        };
        (self.on_change)(&state);
        state
    }

    fn set_phase(&self, phase: UpdatePhase) -> UpdateState {
        self.change(|i| i.phase = phase)
    }

    /// Starts an operation: refused while another one is in flight.
    fn begin(&self, phase: UpdatePhase) -> bool {
        let mut began = false;
        self.change(|i| {
            if !in_flight(&i.phase) {
                i.phase = phase;
                i.put_off = false;
                began = true;
            }
        });
        began
    }

    /// Settles a `pending` version from the running version and the installer's result file, then
    /// sweeps the downloaded installer away. Runs at start, and after an installer the tray
    /// outlived.
    pub fn reconcile_pending(&self) {
        self.reconcile(true);
    }

    /// Settles a `pending` version on a `--after-update` start. Whoever passes that argument has a
    /// report to show for a finished setup: setup writes its own before it relaunches the tray, and
    /// the service starts the tray after setup has ended. A missing report then really means setup
    /// ended without finishing, so there is nothing to wait for (A-162).
    pub fn reconcile_after_update(&self) {
        self.reconcile(false);
    }

    /// True while the setup that writes the report is still running: it holds `update-running.lock`
    /// beside it open with no sharing, and Windows drops that however setup ends. A report that is
    /// not ok says nothing until then: setup writes "did not finish" before it copies, and the
    /// service's resume starts this tray while a repair is still running (#950).
    fn setup_running(&self) -> bool {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        const ERROR_SHARING_VIOLATION: i32 = 32;
        let lock = self.settings.result_path.with_file_name("update-running.lock");
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(lock)
            .is_err_and(|e| e.raw_os_error() == Some(ERROR_SHARING_VIOLATION))
    }

    /// `wait_for_service`: a pending update without a report yet, started less than
    /// [`SERVICE_FOLLOW_BOUND`] ago, is kept as Installing. Off when the installer process this tray
    /// started has just ended: then no report really means it ended without finishing.
    fn reconcile(&self, wait_for_service: bool) {
        // The moment the installer was started is stored with `pending`, so a result file left by an
        // earlier run is ignored here too, also after the tray restarted.
        let since = since_of(self.lock().stored.pending_since_ms);
        let result = match since {
            None => read_result(&self.settings.result_path),
            Some(t) => read_fresh_result(&self.settings.result_path, t),
        };
        // A repair of the running version that wrote nothing: running that version proves nothing,
        // and the failed report it was to answer still stands (#950). Setup keeps it until it
        // writes a new one.
        let running = self.current.to_string();
        let unanswered = read_result(&self.settings.result_path).filter(|r| !r.ok && r.version == running);
        let since_ms = self.lock().stored.pending_since_ms;
        let within_bound = self.within_follow_bound(since_ms);
        // Looked at after the report was read: an ok one written before setup ended stays ok.
        let running_setup = !result.as_ref().is_some_and(|r| r.ok) && self.setup_running();
        // The mark a settled failure leaves behind names the report file itself (see
        // `read_marked_result`), shared with `settle_unrecorded_update`.
        let marked_ms = result_modified_ms(&self.settings.result_path).unwrap_or(0);
        let reported_version = result.as_ref().or(unanswered.as_ref()).map(|r| r.version.clone());
        self.change(|i| {
            // A service-driven install may still be running: setup has not written its report yet and
            // this tray was started beside it. That is waiting, not "ended without finishing".
            // A pending update older than the running version was superseded (by a command-line
            // install, say): it neither failed nor waits.
            if let (Some(p), Some(running)) = (i.stored.pending.as_ref(), Some(&self.current)) {
                if p.version.parse::<Version>().is_ok_and(|pv| (pv.major, pv.minor, pv.patch) < (running.major, running.minor, running.patch)) {
                    i.stored.pending = None;
                    i.stored.pending_since_ms = None;
                    return;
                }
            }
            if let Some(p) = i.stored.pending.as_ref() {
                if running_setup {
                    i.phase = UpdatePhase::Installing;
                    return;
                }
                let reported = result.as_ref().is_some_and(|r| r.version == p.version);
                if wait_for_service && within_bound && !reported && p.version != self.current.to_string() {
                    i.phase = UpdatePhase::Installing;
                    return;
                }
            }
            let Some(pending) = i.stored.pending.take() else { return };
            i.stored.pending_since_ms = None;
            match settle(&pending.version, &running, result.as_ref().or(unanswered.as_ref())) {
                Settled::Updated => {
                    i.stored.last_settled = Some(pending.version.clone());
                    i.stored.last_failed_settled = None;
                    i.stored.updated_to = Some(pending);
                    i.phase = UpdatePhase::Idle;
                }
                Settled::Failed(message) => {
                    i.stored.last_failed_settled = Some(state::FailedReport {
                        version: reported_version.clone().unwrap_or_else(|| pending.version.clone()),
                        modified_ms: marked_ms,
                    });
                    log::append(&format!("update: {} did not install: {message}", pending.version));
                    i.install_failed_for = Some(pending.version.clone());
                    // The editor's failed-install banner and the tooltip name this version; the
                    // plugin object is gone after a restart, so Try again checks first.
                    i.available = Some(pending);
                    i.phase = UpdatePhase::InstallFailed { message };
                }
            }
        });
        if !in_flight(&self.lock().phase) {
            match state::refuse_reparse(&self.settings.guard_root, &self.settings.updates_dir) {
                Ok(()) => clear_dir(&self.settings.updates_dir),
                Err(why) => log::append(&format!("update: not clearing the updates folder: {why}")),
            }
        }
    }

    /// One look at a service-driven install this tray is waiting on. Returns true while the caller
    /// should look again.
    /// - A report for the pending version written after the start: ok means setup is done and the
    ///   restart is next (stop looking); a failure is settled and shown with its message.
    /// - No report and the bound not reached: look again.
    /// - No report past the bound: keep `pending` (the install may still finish) and show the
    ///   "cannot follow" text.
    pub fn follow_service_install(&self) -> bool {
        if matches!(self.lock().phase, UpdatePhase::GoingBack { .. }) {
            return self.settle_rollback(true);
        }
        let (pending, since_ms) = {
            let inner = self.lock();
            (inner.stored.pending.as_ref().map(|p| p.version.clone()), inner.stored.pending_since_ms)
        };
        let Some(pending) = pending else {
            // No pending update of this tray's own: an unrecorded failure may be waiting on a
            // setup still running beside this tray. Look again while it runs; once it ends,
            // settle the report.
            return match self.unrecorded_failure_waiting() {
                Some(_) => true,
                None => {
                    self.settle_unrecorded_update();
                    false
                }
            };
        };
        let fresh = match since_of(since_ms) {
            Some(t) => read_fresh_result(&self.settings.result_path, t),
            None => None,
        }
        .filter(|r| r.version == pending);
        // While setup still runs, a report that is not ok counts as none: wait for it, no longer
        // than for any other.
        let fresh = fresh.filter(|r| r.ok || !self.setup_running());
        match fresh {
            Some(r) if r.ok => {
                // Already running that version (a repair): no restart is coming to settle it.
                if pending == self.current.to_string() {
                    self.reconcile_pending();
                } else {
                    self.set_phase(UpdatePhase::Installing);
                }
                false
            }
            Some(_) => {
                self.reconcile_pending();
                false
            }
            None if self.within_follow_bound(since_ms) => true,
            None => {
                log::append(&format!("update: no report for {pending} in time; cannot follow the install"));
                let message = "Windows started the installer, but canvas-rgb cannot follow it. If canvas-rgb does not restart on its own soon, run the update again.".to_string();
                self.change(|i| i.install_failed_for = Some(pending.clone()));
                self.set_phase(UpdatePhase::InstallFailed { message });
                false
            }
        }
    }

    /// True when a start is waiting on a service-driven install ([`follow_service_install`]), or
    /// on an unrecorded failure whose setup is still running beside this tray.
    pub fn is_following(&self) -> bool {
        let pending_installing = {
            let inner = self.lock();
            inner.stored.pending.is_some() && inner.phase == UpdatePhase::Installing
        };
        let going_back = matches!(self.lock().phase, UpdatePhase::GoingBack { step: GoBackStep::Starting, .. });
        pending_installing || going_back || self.unrecorded_failure_waiting().is_some()
    }

    /// A not-ok report from an update started elsewhere that this tray has not shown yet,
    /// because the setup that wrote it is still running: setup writes "did not finish" before it
    /// copies, so the report says nothing until setup ends (#950). Settled by
    /// [`follow_service_install`] once setup lets go of its lock, however long that takes: until
    /// then it can still finish.
    fn unrecorded_failure_waiting(&self) -> Option<(InstallResult, u64)> {
        let (report, modified_ms) = read_marked_result(&self.settings.result_path)?;
        if report.ok || !failed_report_applies(&report.version, &self.current) {
            return None;
        }
        let inner = self.lock();
        if inner.stored.last_failed_settled.as_ref().is_some_and(|m| m.version == report.version && m.modified_ms == modified_ms) {
            return None;
        }
        if inner.stored.pending.as_ref().is_some_and(|p| p.version == report.version) {
            return None;
        }
        drop(inner);
        if self.setup_running() {
            Some((report, modified_ms))
        } else {
            None
        }
    }

    /// Looks for the report every few seconds on a blocking thread until [`follow_service_install`]
    /// says stop.
    pub fn spawn_follow(self: &Arc<Self>) {
        let this = self.clone();
        tauri::async_runtime::spawn_blocking(move || {
            while this.follow_service_install() {
                std::thread::sleep(SERVICE_POLL_EVERY);
            }
        });
    }

    /// A start by the installer (`--after-update`) with no `pending`: the update was not started by
    /// this tray (the CLI, an agent or the service did it), so nothing was recorded. The installer's
    /// report is settled either way: an ok one for the running version is recorded as `updated_to`
    /// the way a tray-started update is, and a not ok one is shown as the failure it was, with its
    /// message, for the running version or a newer one (setup can fail before copying anything,
    /// leaving this old tray running) (A-160). A report already settled this way is not news again
    /// on a later start, and a failure is not settled while its setup still runs (#950).
    pub fn settle_unrecorded_update(&self) {
        let Some((report, modified_ms)) = read_marked_result(&self.settings.result_path) else { return };
        let running = self.current.to_string();
        let applies = if report.ok {
            report.version == running
        } else {
            failed_report_applies(&report.version, &self.current)
        };
        if !applies {
            return;
        }
        // While setup still runs, a not-ok report is its "did not finish" placeholder, not an
        // answer: the follow loop settles it when setup ends (see `unrecorded_failure_waiting`).
        if !report.ok && self.setup_running() {
            return;
        }
        let mark = state::FailedReport { version: report.version.clone(), modified_ms };
        self.change(|i| {
            // A report from before the pending update was started is the last update's: it neither
            // answers nor supersedes this one, which settles in `reconcile`.
            if i.stored.pending.is_some() && i.stored.pending_since_ms.is_some_and(|since| modified_ms < since) {
                return;
            }
            // A pending update for this very version settles in `reconcile_pending`, with its notes.
            if i.stored.pending.as_ref().is_some_and(|p| p.version == report.version) {
                return;
            }
            // Any other pending update is a stale one (an earlier attempt that ended unknown): this
            // install superseded it.
            if i.stored.pending.take().is_some() && i.phase == UpdatePhase::Installing {
                i.phase = UpdatePhase::Idle;
            }
            i.stored.pending_since_ms = None;
            if report.ok {
                i.install_failed_for = None;
                i.stored.last_failed_settled = None;
                if i.stored.last_settled.as_deref() == Some(running.as_str()) {
                    return;
                }
                i.stored.last_settled = Some(running.clone());
                i.stored.updated_to = Some(UpdateInfo { version: running, notes: String::new(), pub_date: None });
            } else {
                if i.stored.last_failed_settled.as_ref() == Some(&mark) {
                    return;
                }
                let message = if report.message.is_empty() {
                    "The installer reported a failure.".to_string()
                } else {
                    report.message.clone()
                };
                log::append(&format!("update: an update started elsewhere did not install: {message}"));
                i.stored.last_failed_settled = Some(mark);
                i.install_failed_for = Some(report.version.clone());
                i.available = Some(UpdateInfo { version: report.version.clone(), notes: String::new(), pub_date: None });
                i.phase = UpdatePhase::InstallFailed { message };
            }
        });
    }

    /// The installer process ended while this tray still runs. Setup raises its own permission
    /// prompt (#28), so a Setup that exits with "cancelled before install" and wrote no result file
    /// was declined at that prompt: nothing started, no pending version, the Declined phase. Any
    /// other end is settled from the result file as before.
    /// Only a result written after the tray started Setup counts (`pending_since_ms`), and only for
    /// the pending version: a stale `ok` from the previous update must not turn a decline into a
    /// failure.
    pub fn settle_after_installer(&self, exit_code: Option<u32>) {
        let (pending, since) = {
            let inner = self.lock();
            (inner.stored.pending.as_ref().map(|p| p.version.clone()), since_of(inner.stored.pending_since_ms))
        };
        let fresh = match since {
            Some(t) => read_fresh_result(&self.settings.result_path, t),
            None => read_result(&self.settings.result_path),
        }
        .filter(|r| pending.as_deref() == Some(r.version.as_str()));
        if exit_code == Some(launch::SETUP_CANCELLED_CODE) && fresh.is_none() {
            log::append("update: setup ended with code 2 and no result: the permission prompt was declined");
            self.change(|i| {
                i.stored.pending = None;
                i.stored.pending_since_ms = None;
                i.phase = UpdatePhase::Declined;
            });
            return;
        }
        self.reconcile(false);
    }

    // ---- the person's choices ----

    pub fn later(&self) -> UpdateState {
        self.change(|i| {
            i.put_off = true;
            i.stored.snoozed_at = Some(state::rfc3339(OffsetDateTime::now_utc()));
        })
    }

    pub fn skip(&self) -> UpdateState {
        self.change(|i| {
            if let Some(a) = &i.available {
                i.put_off = true;
                i.stored.skipped_version = Some(a.version.clone());
            }
        })
    }

    pub fn unskip(&self) -> UpdateState {
        self.change(|i| i.stored.skipped_version = None)
    }

    pub fn set_auto(&self, enabled: bool) -> UpdateState {
        self.change(|i| i.stored.auto_check = enabled)
    }

    pub fn dismiss_updated(&self) -> UpdateState {
        self.change(|i| {
            i.stored.updated_to = None;
            i.stored.went_back_to = None;
        })
    }

    // ---- going back (#1109) ----

    /// Records the running version at start. One lower than the last recorded one went back, by
    /// whatever way (the button, `canvas-rgb rollback`, an older setup run by hand): it says so, and
    /// skips the version it left until a newer release.
    pub fn note_version(&self) {
        let running = self.current.to_string();
        self.change(|i| {
            let Some(last) = i.stored.ran_version.replace(running.clone()).filter(|last| *last != running) else {
                return;
            };
            i.stored.went_back_to = None;
            if last.parse::<Version>().is_ok_and(|last| last > self.current) {
                i.stored.went_back_to = Some(running.clone());
                i.stored.skipped_version = Some(last);
                // Not an update: an installer's ok report for this version is not news.
                i.stored.updated_to = None;
                i.stored.last_settled = Some(running.clone());
                i.stored.pending = None;
                i.stored.pending_since_ms = None;
            }
        });
    }

    /// Reads what there is to go back to. Files only, but called off the UI thread.
    pub fn refresh_previous(&self) {
        let found = self.go_back.available(&self.current.to_string());
        if self.lock().previous != found {
            self.change(|i| i.previous = found);
        }
    }

    /// Takes the version to go back to and moves to `GoingBack`, so no check, install or second
    /// rollback can start. Returns it with this run's number. `None` while something else runs or
    /// with nothing to go back to.
    pub fn begin_rollback(&self) -> Option<(PreviousVersion, u64)> {
        let mut taken = None;
        self.change(|i| {
            if let Some(previous) = i.previous.clone().filter(|_| !in_flight(&i.phase)) {
                i.install_gen += 1;
                i.cancel_requested = false;
                i.go_back_cancel = Arc::default();
                i.phase = going_back(&previous.version, GoBackStep::Downloading { downloaded: 0, total: None });
                i.go_back_error = None;
                taken = Some((previous, i.install_gen));
            }
        });
        taken
    }

    /// Downloads, checks and starts the earlier version's Setup. Blocking. Setup ends this tray;
    /// the next start settles how it went ([`settle_rollback`](Self::settle_rollback)).
    pub fn run_rollback(&self, previous: &PreviousVersion, gen: u64, settings: RollbackSettings) {
        let version = previous.version.as_str();
        let current = || self.lock().install_gen == gen;
        let cancel = self.lock().go_back_cancel.clone();
        let mut last_sent: Option<Instant> = None;
        let fetched = self.go_back.fetch(
            &self.current.to_string(),
            &mut |step| {
                let due = !matches!(step, GoBackStep::Downloading { .. })
                    || last_sent.is_none_or(|at| at.elapsed() >= self.settings.progress_every);
                if due && current() {
                    last_sent = Some(Instant::now());
                    self.set_phase(going_back(version, step));
                }
            },
            &cancel,
        );
        let installer = match fetched {
            // Cancel already left its own phase.
            _ if !current() => return,
            Ok(installer) => installer,
            Err(FetchError::Cancelled) => return self.end_rollback(None),
            Err(e) => return self.end_rollback(Some(e.to_string())),
        };
        // Written before Setup runs: the tray dies during it, and the next start reads this.
        let now = SystemTime::now().duration_since(UNIX_EPOCH).ok().map_or(0, |d| d.as_millis() as u64);
        let mut started = false;
        self.change(|i| {
            if i.install_gen != gen {
                return;
            }
            started = true;
            i.stored.rollback = Some(state::PendingRollback {
                from: self.current.to_string(),
                to: version.to_string(),
                since_ms: now,
                skipped_before: i.stored.skipped_version.clone(),
            });
            // So the automatic check does not push the version just left.
            i.stored.skipped_version = Some(self.current.to_string());
            i.stored.pending = None;
            i.stored.pending_since_ms = None;
            i.phase = going_back(version, GoBackStep::Starting);
        });
        if !started {
            return;
        }
        match installer(settings) {
            Ok(()) => {
                // Setup normally ends this tray. If it does not, its report says how it went.
                while self.follow_service_install() {
                    std::thread::sleep(SERVICE_POLL_EVERY);
                }
            }
            Err(failure) => {
                // With files changed the record stays: the next start reads how it ended.
                if !failure.may_have_installed {
                    self.change(forget_rollback);
                }
                self.end_rollback(Some(failure.why));
            }
        }
    }

    /// Nothing was installed: back to what the page showed, with why when there is a why.
    fn end_rollback(&self, why: Option<String>) {
        if let Some(why) = &why {
            log::append(&format!("update: going back failed: {why}"));
        }
        self.change(|i| {
            i.go_back_error = why;
            i.phase = if i.available.is_some() { UpdatePhase::Available } else { UpdatePhase::Idle };
        });
        self.refresh_previous();
    }

    /// How a recorded rollback ended, from the running version and Setup's report, the same
    /// evidence as an update. Waits while Setup still runs; `wait_for_report` also waits for a
    /// Setup that has not written one yet, as [`reconcile`](Self::reconcile) does. True while
    /// there is something to look for again.
    pub fn settle_rollback(&self, wait_for_report: bool) -> bool {
        let Some(pending) = self.lock().stored.rollback.clone() else { return false };
        let fresh = read_fresh_result(&self.settings.result_path, UNIX_EPOCH + Duration::from_millis(pending.since_ms))
            .filter(|r| r.version == pending.to);
        let running = self.current.to_string();
        let unanswered = fresh.is_none() && running != pending.to;
        // An ok report with this tray still running: the restart is next, and settles it.
        if wait_for_report && running != pending.to && fresh.as_ref().is_some_and(|r| r.ok) {
            return false;
        }
        if (!fresh.as_ref().is_some_and(|r| r.ok) && self.setup_running())
            || (wait_for_report && unanswered && self.within_follow_bound(Some(pending.since_ms)))
        {
            self.set_phase(going_back(&pending.to, GoBackStep::Starting));
            return true;
        }
        let marked_ms = result_modified_ms(&self.settings.result_path);
        self.change(|i| {
            match settle(&pending.to, &running, fresh.as_ref()) {
                // `note_version` says it went back.
                Settled::Updated => i.stored.rollback = None,
                Settled::Failed(why) => {
                    log::append(&format!("update: going back to {} did not finish: {why}", pending.to));
                    if let (Some(r), Some(modified_ms)) = (fresh.as_ref(), marked_ms) {
                        i.stored.last_failed_settled = Some(state::FailedReport { version: r.version.clone(), modified_ms });
                    }
                    forget_rollback(i);
                    i.go_back_error = Some(why);
                }
            }
            if matches!(i.phase, UpdatePhase::GoingBack { .. }) {
                i.phase = UpdatePhase::Idle;
            }
        });
        false
    }

    // ---- the schedule ----

    /// True when the automatic check should run now: the daily schedule, or once per run when
    /// the last check before this run found an offer that is still an offer. The offer itself is in-memory only, so without this it would stay invisible
    /// until the daily check (A-004). Only from Idle: a start that settled an update shows how
    /// it ended, and that stays until the daily check or the person's own.
    pub fn auto_due(&self, now: OffsetDateTime) -> bool {
        let failed = self.failed_report();
        let inner = self.lock();
        if in_flight(&inner.phase) {
            return false;
        }
        if state::auto_check_due(&inner.stored, now) {
            return true;
        }
        if inner.checked_this_run || !inner.stored.auto_check || inner.phase != UpdatePhase::Idle {
            return false;
        }
        match &inner.stored.last_result {
            Some(state::LastResult::Available { version }) => {
                // Still an offer: strictly newer, or the repair of the
                // running version setup reported as not finished. An equal remembered version
                // on its own is neither.
                let Ok(release) = version.parse::<Version>() else { return false };
                rules::is_update(&self.current, &release) || rules::is_repair(&self.current, &release, failed.as_ref())
            }
            _ => false,
        }
    }

    /// Called by the tray's poll once the daemon has answered, or about a minute after start if
    /// it never does: runs the automatic check when due. Blocking, so call it off the UI thread.
    pub fn tick<R: Runtime>(&self, app: &AppHandle<R>) {
        if self.auto_due(OffsetDateTime::now_utc()) {
            tauri::async_runtime::block_on(self.check(app, false));
        }
    }

    // ---- the check ----

    fn build_updater<R: Runtime>(
        &self,
        app: &AppHandle<R>,
        endpoint: Url,
    ) -> tauri_plugin_updater::Result<Updater> {
        let policy = self.settings.policy.clone();
        let failed = self.failed_report();
        app.updater_builder()
            .pubkey(self.settings.pubkey.clone())
            .target(rules::TARGET)
            // A pre-release is never offered.
            .version_comparator(move |current, release| {
                rules::is_update(&current, &release.version)
                    || (release.version.pre.is_empty() && rules::is_repair(&current, &release.version, failed.as_ref()))
            })
            .timeout(CHECK_TIMEOUT)
            // A redirect may only go to a host the download itself could have come from.
            .configure_client(move |client| client.redirect(redirect_policy(policy.clone())))
            .endpoints(vec![endpoint])?
            .build()
    }

    /// The version whose setup reported that it did not finish, until a later setup reports
    /// otherwise. A half-copied update can leave the tray already at that version (#950).
    fn failed_report(&self) -> Option<Version> {
        if self.setup_running() {
            return None;
        }
        read_result(&self.settings.result_path).filter(|r| !r.ok).and_then(|r| r.version.parse().ok())
    }

    /// Reads the feed and offers the release that is strictly newer than the running one.
    async fn fetch_feed<R: Runtime>(
        &self,
        app: &AppHandle<R>,
    ) -> Result<Option<(Update, UpdateInfo)>, CheckFailReason> {
        let endpoint = &self.settings.endpoint;
        let updater = self.build_updater(app, endpoint.clone()).map_err(|e| {
            log::append(&format!("update: could not build the updater: {e}"));
            CheckFailReason::Other
        })?;
        match updater.check().await {
            Ok(None) => Ok(None),
            Ok(Some(mut update)) => {
                if let Err(why) = self.settings.policy.check(&update.download_url) {
                    log::append(&format!("update: {} refused: {why}", update.version));
                    return Err(CheckFailReason::Other);
                }
                update.timeout = Some(self.settings.download_timeout);
                let info = info_of(&update);
                Ok(Some((update, info)))
            }
            Err(e) => {
                log::append(&format!("update: check failed: {e}"));
                Err(classify(&e, endpoint).await)
            }
        }
    }

    /// Checks the feed. `manual` is Check now: it works with the automatic switch off. Refused
    /// (returns the current state) while another operation runs.
    pub async fn check<R: Runtime>(&self, app: &AppHandle<R>, manual: bool) -> UpdateState {
        if !self.begin(UpdatePhase::Checking) {
            return self.state();
        }
        self.run_check(app, manual).await
    }

    /// The check itself, once `begin` has moved to `Checking`.
    async fn run_check<R: Runtime>(&self, app: &AppHandle<R>, manual: bool) -> UpdateState {
        let outcome = self.fetch_feed(app).await;
        let checked_at = OffsetDateTime::now_utc();
        let now = state::rfc3339(checked_at);
        self.change(|i| {
            // The look for a remembered offer after a restart, before the day's check is due. The
            // person has seen that offer, so Later holds; a failure (no network yet at sign-in)
            // forgets nothing and leaves the day's check where it was.
            let early = !manual && !i.checked_this_run && !state::auto_check_due(&i.stored, checked_at);
            i.checked_this_run = true;
            match outcome {
                Ok(None) => {
                    i.stored.last_check = Some(now.clone());
                    i.stored.last_result = Some(state::LastResult::UpToDate);
                    if !manual {
                        i.stored.snoozed_at = None;
                    }
                    i.available = None;
                    i.update = None;
                    i.phase = UpdatePhase::UpToDate;
                }
                Ok(Some((update, info))) => {
                    let found = state::LastResult::Available { version: info.version.clone() };
                    let seen_before = early && i.stored.last_result.as_ref() == Some(&found);
                    i.stored.last_check = Some(now.clone());
                    i.stored.last_result = Some(found);
                    // The next automatic check ends Later; so does a Check now that finds a version.
                    // A Later pressed while this check ran stands.
                    if !i.put_off && !seen_before {
                        i.stored.snoozed_at = None;
                    }
                    i.available = Some(info);
                    i.update = Some(update);
                    i.phase = UpdatePhase::Available;
                }
                Err(reason) => {
                    // A failed check withdraws the offer: nothing stale stays installable.
                    i.available = None;
                    i.update = None;
                    if !early {
                        i.stored.last_result = Some(state::LastResult::Failed { reason });
                    }
                    // An automatic check that failed still counts for the day; Check now is not held back.
                    if !manual && !early {
                        i.stored.last_attempt = Some(now.clone());
                    }
                    i.phase = UpdatePhase::CheckFailed { reason };
                }
            }
        })
    }

    // ---- the install ----

    /// Takes the available release and moves to `Downloading`. `None` while another operation
    /// runs or when nothing is available.
    pub fn begin_install(&self) -> Option<Update> {
        let mut taken = None;
        self.change(|i| {
            if !in_flight(&i.phase) {
                if let (Some(u), Some(_)) = (i.update.clone(), i.available.as_ref()) {
                    // A new download: its own number, and no cancel from the last one left over.
                    i.install_gen += 1;
                    i.cancel_requested = false;
                    i.phase = UpdatePhase::Downloading { downloaded: 0, total: None };
                    taken = Some(u);
                }
            }
        });
        taken
    }

    /// Keeps the install task's handle, so [`cancel_download`](Self::cancel_download) can stop
    /// it. A task that is already over needs no handle.
    fn keep_install_task(&self, seq: u64, task: tauri::async_runtime::JoinHandle<()>) {
        if task.inner().is_finished() {
            return;
        }
        self.lock().install_task = Some((seq, task));
    }

    /// The next install task's number.
    fn next_install_seq(&self) -> u64 {
        let mut inner = self.lock();
        inner.install_seq += 1;
        inner.install_seq
    }

    /// The end of an install task: nothing left to cancel.
    fn finish_install_task(&self, seq: u64) {
        let mut inner = self.lock();
        if matches!(inner.install_task, Some((kept, _)) if kept == seq) {
            inner.install_task = None;
        }
    }

    /// Update now: starts the check and the install that follows it as the install task, with its
    /// handle kept, and returns the state it starts from (`Checking`). Does nothing while another
    /// operation runs.
    pub fn spawn_check_and_install<R: Runtime>(self: &Arc<Self>, app: &AppHandle<R>) -> UpdateState {
        let wanted = self.offered();
        if !self.begin(UpdatePhase::Checking) {
            return self.state();
        }
        let state = self.state();
        let (this, app) = (self.clone(), app.clone());
        let seq = self.next_install_seq();
        let task = tauri::async_runtime::spawn(async move {
            this.run_check_and_install(&app, wanted).await;
            this.finish_install_task(seq);
        });
        self.keep_install_task(seq, task);
        state
    }

    /// The version on offer now.
    fn offered(&self) -> Option<Version> {
        self.lock().available.as_ref().and_then(|a| a.version.parse().ok())
    }

    /// Cancel download: stops a running download and puts the version back on offer. The phase
    /// check, the flag and taking the task's handle are one step under the lock the task changes
    /// the phase with; the abort comes after. Any other phase (a verify, the permission prompt,
    /// an installer) is left exactly as it is.
    pub fn cancel_download(&self) -> UpdateState {
        let mut task = None;
        let state = self.change(|i| {
            if matches!(i.phase, UpdatePhase::GoingBack { step: GoBackStep::Downloading { .. }, .. }) {
                // The library stops at the flag; the worker sees its number is stale.
                i.go_back_cancel.store(true, Ordering::SeqCst);
                i.install_gen += 1;
                i.phase = if i.available.is_some() { UpdatePhase::Available } else { UpdatePhase::Idle };
            }
            if matches!(i.phase, UpdatePhase::Downloading { .. }) {
                i.cancel_requested = true;
                task = i.install_task.take().map(|(_, task)| task);
                i.phase = UpdatePhase::Available;
            }
        });
        if let Some(task) = task {
            task.abort();
        }
        state
    }

    /// True when the download that carried `gen` is no longer the current one, or was cancelled.
    fn download_stale(&self, gen: u64) -> bool {
        let inner = self.lock();
        inner.install_gen != gen || inner.cancel_requested
    }

    /// Download progress, while it is still the current download: a cancelled or replaced one
    /// never sets `Downloading` again.
    fn note_download_progress(&self, gen: u64, downloaded: u64, total: Option<u64>) {
        self.change(|i| {
            if i.install_gen == gen && !i.cancel_requested && matches!(i.phase, UpdatePhase::Downloading { .. }) {
                i.phase = UpdatePhase::Downloading { downloaded, total };
            }
        });
    }

    /// The last byte arrived: only a live download moves on to `Verifying`.
    fn note_download_finished(&self, gen: u64) {
        self.change(|i| {
            if i.install_gen == gen && !i.cancel_requested && matches!(i.phase, UpdatePhase::Downloading { .. }) {
                i.phase = UpdatePhase::Verifying;
            }
        });
    }

    /// Downloads, checks and starts the installer for an update from [`begin_install`]. Ends when
    /// the installer has been started (and, if this tray outlives it, when it has ended).
    pub async fn run_install(self: &Arc<Self>, update: &Update) -> UpdateState {
        let (state, started) = self.start_install(update).await;
        if let Some(handle) = started {
            // Normally the installer stops this tray. If it ends first, its result file says why.
            // The wait is unbounded, so it takes a blocking thread, not an async worker.
            let code = tauri::async_runtime::spawn_blocking(move || launch::wait_and_close(handle))
                .await
                .ok()
                .flatten();
            self.settle_after_installer(code);
            return self.state();
        }
        if state.phase == UpdatePhase::Installing {
            // The service took the install: no process of ours to wait on. Its report says how it went
            // if setup ends before it stops this tray.
            self.spawn_follow();
        }
        state
    }

    /// Everything up to the installer running. Returns the process to wait on, if any.
    pub async fn start_install(self: &Arc<Self>, update: &Update) -> (UpdateState, launch::Started) {
        match self.fetch(update).await {
            Ok(Some(path)) => {
                // ShellExecuteExW waits for the permission prompt: a blocking thread, not an async worker.
                let (this, update) = (self.clone(), update.clone());
                match tauri::async_runtime::spawn_blocking(move || this.launch_stage(&update, &path)).await {
                    Ok(out) => out,
                    Err(e) => {
                        log::append(&format!("update: the installer start panicked: {e}"));
                        let message = "canvas-rgb could not start the installer.".to_string();
                        (self.set_phase(UpdatePhase::InstallFailed { message }), None)
                    }
                }
            }
            // A cancelled download: the phase is the one Cancel set (Available, version kept).
            Ok(None) => (self.state(), None),
            Err(phase) => {
                // Name the version in the tray tooltip, as `launch_stage` does.
                let state = self.change(|i| {
                    if matches!(phase, UpdatePhase::InstallFailed { .. }) {
                        i.install_failed_for = Some(update.version.clone());
                    }
                    i.phase = phase;
                });
                (state, None)
            }
        }
    }

    /// Reads the feed, then installs what it offers: the offer on screen can be a day old, and a
    /// newer release may be out (#902). Installs only a release at least as new as `wanted`, the one
    /// that was on offer. A check that finds nothing or fails leaves its own honest phase; nothing
    /// is silently dropped. Skip or Later pressed while it checks calls the install off.
    async fn run_check_and_install<R: Runtime>(self: &Arc<Self>, app: &AppHandle<R>, wanted: Option<Version>) -> UpdateState {
        let state = self.run_check(app, true).await;
        if state.phase != UpdatePhase::Available {
            return state;
        }
        if self.lock().put_off {
            return state;
        }
        let found = state.available.as_ref().and_then(|a| a.version.parse::<Version>().ok());
        if matches!((&wanted, &found), (Some(w), Some(f)) if f < w) || found.is_none() {
            return state;
        }
        match self.begin_install() {
            Some(update) => self.run_install(&update).await,
            None => self.state(),
        }
    }

    /// [`spawn_check_and_install`](Self::spawn_check_and_install), waited for.
    #[cfg(test)]
    pub async fn check_and_install<R: Runtime>(self: &Arc<Self>, app: &AppHandle<R>) -> UpdateState {
        let wanted = self.offered();
        if !self.begin(UpdatePhase::Checking) {
            return self.state();
        }
        self.run_check_and_install(app, wanted).await
    }

    /// `begin_install` then `run_install`.
    #[cfg(test)]
    pub async fn install(self: &Arc<Self>) -> UpdateState {
        match self.begin_install() {
            Some(update) => self.start_install(&update).await.0,
            None => self.state(),
        }
    }

    /// Policy check, download (the plugin checks the signature before it returns the bytes), and
    /// the file on disk. `Err` is the phase to show; `Ok(None)` is a download that was cancelled
    /// just as it ended, with the phase Cancel left.
    async fn fetch(&self, update: &Update) -> Result<Option<PathBuf>, UpdatePhase> {
        if let Err(why) = self.settings.policy.check(&update.download_url) {
            log::append(&format!("update: {} refused: {why}", update.version));
            return Err(UpdatePhase::InstallFailed {
                message: "The download is not from an address canvas-rgb trusts, so it was not started.".into(),
            });
        }
        let version: Version = update.version.parse().map_err(|_| UpdatePhase::InstallFailed {
            message: "The release has no usable version.".into(),
        })?;

        // The download's own number: a cancel or a newer install makes its callbacks stale.
        let gen = self.lock().install_gen;
        let mut downloaded = 0u64;
        let mut last_sent = Instant::now();
        let outcome = update
            .download(
                |chunk, total| {
                    downloaded += chunk as u64;
                    if last_sent.elapsed() >= self.settings.progress_every {
                        last_sent = Instant::now();
                        self.note_download_progress(gen, downloaded, total);
                    }
                },
                || {
                    self.note_download_finished(gen);
                },
            )
            .await;

        // A cancel takes precedence over what the download did in the same instant: it never
        // leaves a verify or a launch behind, and never an error over the stopped state.
        if self.download_stale(gen) {
            return Ok(None);
        }
        let bytes = outcome.map_err(|e| {
            log::append(&format!("update: download of {} failed: {e}", update.version));
            download_failure(&e)
        })?;

        let dir = &self.settings.updates_dir;
        // Never write, delete or follow through a junction or symlink on the way to the folder.
        state::refuse_reparse(&self.settings.guard_root, dir).map_err(|why| {
            log::append(&format!("update: {why}"));
            UpdatePhase::InstallFailed {
                message: format!("The updates folder cannot be used: {why}. Remove it and try again."),
            }
        })?;
        let path = dir.join(rules::installer_file_name(&version));
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(dir)?;
            clear_dir(dir);
            std::fs::write(&path, &bytes)
        };
        write().map_err(|e| UpdatePhase::InstallFailed {
            message: format!("Could not save the installer: {e}"),
        })?;
        Ok(Some(path))
    }

    /// Opens the file denying write/delete, checks it once more, writes `pending` and starts it.
    pub fn launch_stage(&self, update: &Update, path: &Path) -> (UpdateState, launch::Started) {
        self.set_phase(UpdatePhase::Verifying);
        let pending = info_of(update);
        // Set when the service was asked and setup may be running as SYSTEM: there is no process of ours
        // to follow, and nothing may be launched beside it.
        let asked: std::cell::RefCell<Option<ServiceAnswer>> = std::cell::RefCell::new(None);
        let outcome = launch::run_locked(
            path,
            &|bytes| match update.verify(bytes) {
                Ok(()) => true,
                Err(e) => {
                    log::append(&format!("update: the saved installer failed its check: {e}"));
                    false
                }
            },
            &|p| {
                // Before the start: the tray dies during the install, and the next start reads this.
                self.change(|i| {
                    i.stored.pending = Some(pending.clone());
                    // Stamped before the start: the installer writes its result after this.
                    i.stored.pending_since_ms = SystemTime::now().duration_since(UNIX_EPOCH).ok().map(|d| d.as_millis() as u64);
                });
                // A repair of this very version: the service refuses it, so setup is started here.
                let answer = if pending.version == self.current.to_string() {
                    ServiceAnswer::Unavailable
                } else {
                    (self.service)(p, &update.signature)
                };
                match answer {
                    answer @ ServiceAnswer::Started => {
                        log::append(&format!("update: the service started the install of {}", pending.version));
                        *asked.borrow_mut() = Some(answer);
                        Ok(None)
                    }
                    ServiceAnswer::Unknown(why) => {
                        log::append(&format!("update: no answer about {} from the service ({why}); it may be installing", pending.version));
                        *asked.borrow_mut() = Some(ServiceAnswer::Unknown(why));
                        Ok(None)
                    }
                    ServiceAnswer::Refused(message) => {
                        log::append(&format!("update: the service refused {}: {message}", pending.version));
                        Err(launch::RunError::Failed(format!("The update was refused: {message}")))
                    }
                    ServiceAnswer::Unavailable => {
                        self.set_phase(UpdatePhase::WaitingForUac);
                        (self.launcher)(p)
                    }
                }
            },
        );
        match outcome {
            Ok(None) if matches!(*asked.borrow(), Some(ServiceAnswer::Started)) => (self.set_phase(UpdatePhase::Installing), None),
            Ok(None) if matches!(*asked.borrow(), Some(ServiceAnswer::Unknown(_))) => {
                // `pending` stays: if the service did install, the next start settles it.
                let message = "canvas-rgb may be installing the update; it restarts on its own.".to_string();
                self.change(|i| i.install_failed_for = Some(pending.version.clone()));
                (self.set_phase(UpdatePhase::InstallFailed { message }), None)
            }
            Ok(Some(handle)) => (self.set_phase(UpdatePhase::Installing), Some(handle)),
            Ok(None) => {
                // Started, but nothing to follow. `pending` stays: if the installer does finish, the
                // next start settles it. This run must not sit on Installing forever.
                let message = "Windows started the installer, but canvas-rgb cannot follow it. If canvas-rgb does not restart on its own soon, run the update again.".to_string();
                self.change(|i| i.install_failed_for = Some(pending.version.clone()));
                (self.set_phase(UpdatePhase::InstallFailed { message }), None)
            }
            Err(e) => {
                let phase = match e {
                    launch::LaunchError::VerifyFailed => UpdatePhase::VerifyFailed,
                    launch::LaunchError::Declined => UpdatePhase::Declined,
                    launch::LaunchError::Failed(message) => UpdatePhase::InstallFailed { message },
                };
                // Nothing started: no pending version.
                let state = self.change(|i| {
                    i.stored.pending = None;
                    i.stored.pending_since_ms = None;
                    if matches!(phase, UpdatePhase::InstallFailed { .. }) {
                        i.install_failed_for = Some(pending.version.clone());
                    }
                    i.phase = phase;
                });
                (state, None)
            }
        }
    }
}

/// Drops the rollback record and puts the skipped version back: nothing was left.
fn forget_rollback(i: &mut Inner) {
    if let Some(r) = i.stored.rollback.take() {
        i.stored.skipped_version = r.skipped_before;
    }
}

fn going_back(version: &str, step: GoBackStep) -> UpdatePhase {
    UpdatePhase::GoingBack { version: version.to_string(), step }
}

fn info_of(update: &Update) -> UpdateInfo {
    UpdateInfo {
        version: update.version.clone(),
        notes: update.body.clone().unwrap_or_default(),
        pub_date: update.date.map(state::rfc3339),
    }
}

fn clear_dir(dir: &Path) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn redirect_policy(policy: DownloadPolicy) -> reqwest::redirect::Policy {
    reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= 5 {
            return attempt.error("too many redirects");
        }
        match policy.check(attempt.url()) {
            Ok(()) => attempt.follow(),
            Err(why) => attempt.error(why),
        }
    })
}

/// A failed download is a failed check of the file when the signature (or the version it was
/// signed for) is wrong; anything else is a download problem.
fn download_failure(e: &tauri_plugin_updater::Error) -> UpdatePhase {
    use tauri_plugin_updater::Error as E;
    match e {
        E::Minisign(_) | E::Base64(_) | E::SignatureUtf8(_) | E::SignedVersionMismatch { .. } | E::MissingSignedVersion => {
            UpdatePhase::VerifyFailed
        }
        E::Reqwest(r) if r.is_connect() => UpdatePhase::InstallFailed {
            message: "The download failed: no connection.".into(),
        },
        other => UpdatePhase::InstallFailed {
            message: format!("The download failed: {other}"),
        },
    }
}

pub(crate) async fn classify(e: &tauri_plugin_updater::Error, endpoint: &Url) -> CheckFailReason {
    use tauri_plugin_updater::Error as E;
    match e {
        // Only a failure to connect means offline; a timeout after connecting is something else.
        E::Reqwest(r) if r.is_connect() => CheckFailReason::Offline,
        // The plugin swallows a non-success status, so ask once more to learn which one it was.
        E::ReleaseNotFound => {
            let endpoint = endpoint.clone();
            tauri::async_runtime::spawn_blocking(move || probe(&endpoint, PROBE_TIMEOUT))
                .await
                .unwrap_or(CheckFailReason::Other)
        }
        _ => CheckFailReason::Other,
    }
}

fn unreachable(kind: std::io::ErrorKind) -> bool {
    use std::io::ErrorKind as K;
    matches!(
        kind,
        K::ConnectionRefused
            | K::ConnectionReset
            | K::ConnectionAborted
            | K::NotConnected
            | K::AddrNotAvailable
            | K::HostUnreachable
            | K::NetworkUnreachable
            | K::NetworkDown
    )
}

fn probe_agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(timeout))
        .build()
        .into()
}

/// One plain GET of the feed after the plugin found no manifest: 403/429 with
/// `x-ratelimit-remaining: 0` is the rate limit, no connection is offline, the rest is other.
fn probe(endpoint: &Url, timeout: Duration) -> CheckFailReason {
    let agent = probe_agent(timeout);
    match agent.get(endpoint.as_str()).call() {
        // As in `classify`: only a failure to reach the host is offline; a timeout is something else.
        Err(ureq::Error::ConnectionFailed | ureq::Error::HostNotFound) => CheckFailReason::Offline,
        Err(ureq::Error::Io(e)) if unreachable(e.kind()) => CheckFailReason::Offline,
        Err(_) => CheckFailReason::Other,
        Ok(resp) => {
            let status = resp.status().as_u16();
            let exhausted = resp
                .headers()
                .get("x-ratelimit-remaining")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.trim() == "0");
            if (status == 403 || status == 429) && exhausted {
                CheckFailReason::RateLimited
            } else {
                CheckFailReason::Other
            }
        }
    }
}

// ---- wiring ----

/// Creates the controller (managed state) and settles a pending update. `args` are the tray's own.
pub fn init<R: Runtime>(app: &AppHandle<R>, args: &[String]) {
    let current = app.package_info().version.clone();
    let emitter = app.clone();
    let last_tray: Mutex<(Option<String>, Option<String>)> = Mutex::new((None, None));
    let on_change = Box::new(move |state: &UpdateState| {
        let _ = emitter.emit(EVT_UPDATE_STATE, state.clone());
        let now = tray_marks(state);
        let changed = {
            let mut last = last_tray.lock().unwrap_or_else(|p| p.into_inner());
            let changed = *last != now;
            *last = now;
            changed
        };
        if changed {
            // The menu and tooltip rebuild from a refresh; it polls the daemon, so not on this thread.
            let handle = emitter.clone();
            std::thread::spawn(move || {
                crate::tray::refresh(&handle);
            });
        }
    });
    let launcher: Launcher = Arc::new(|path| launch::start_non_elevated(path, launch::INSTALLER_ARGS));
    let controller = Arc::new(
        Controller::new(Settings::production(), current, launcher, on_change).with_service(Arc::new(service::ask_daemon)),
    );
    app.manage(controller.clone());
    // First: a rollback's report names an older version, which the update rules below ignore.
    controller.settle_rollback(false);
    // After the rollback's report, which may undo its skip; before the update rules below.
    controller.note_version();
    let reader = controller.clone();
    tauri::async_runtime::spawn_blocking(move || reader.refresh_previous());
    if has_after_update_arg(args) {
        log::append("update: started by the installer (--after-update)");
        controller.settle_unrecorded_update();
        controller.reconcile_after_update();
    } else {
        controller.reconcile_pending();
    }
    if controller.is_following() {
        controller.spawn_follow();
    }
}

/// The installer's relaunch reached this running tray through the single-instance plugin: setup
/// ended before it stopped this tray, so look at what it reported.
pub fn forwarded_after_update<R: Runtime>(app: &AppHandle<R>) {
    let Some(controller) = app.try_state::<Arc<Controller>>().map(|c| c.inner().clone()) else { return };
    controller.settle_rollback(false);
    controller.settle_unrecorded_update();
    controller.reconcile_after_update();
    if controller.is_following() {
        controller.spawn_follow();
    }
}

/// The controller. Panics before `init`, like any missing managed state.
pub fn controller<R: Runtime>(app: &AppHandle<R>) -> Arc<Controller> {
    app.state::<Arc<Controller>>().inner().clone()
}

/// The controller, when the tray has one. `None` before `init`.
pub fn try_controller<R: Runtime>(app: &AppHandle<R>) -> Option<Arc<Controller>> {
    app.try_state::<Arc<Controller>>().map(|c| c.inner().clone())
}

/// The tray's "Check for updates": a Check now on a worker thread. No window opens; the check's
/// own menu row and tooltip note report it, and an offer replaces them, through the usual refresh.
pub fn check_in_background<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    std::thread::spawn(move || {
        tauri::async_runtime::block_on(controller(&app).check(&app, true));
    });
}

/// The version whose install did not finish, for the tray tooltip.
pub fn failed_version<R: Runtime>(app: &AppHandle<R>) -> Option<String> {
    controller(app).failed_version()
}

/// The version the tray offers right now (see [`tray_version`]).
pub fn offered_version<R: Runtime>(app: &AppHandle<R>) -> Option<String> {
    tray_version(&controller(app).state())
}

/// The update check's note for the tray right now (see [`check_note_for`]).
pub fn check_note<R: Runtime>(app: &AppHandle<R>) -> Option<String> {
    check_note_for(&controller(app).state())
}

// ---- commands (names in canvas_proto::tauri) ----

#[tauri::command]
pub fn update_state<R: Runtime>(app: AppHandle<R>) -> UpdateState {
    let c = controller(&app);
    // The kept Setup can change under a running tray; a change arrives as the state event.
    let reader = c.clone();
    tauri::async_runtime::spawn_blocking(move || reader.refresh_previous());
    c.state()
}

#[tauri::command]
pub async fn update_check_now<R: Runtime>(app: AppHandle<R>) -> UpdateState {
    controller(&app).check(&app, true).await
}

/// Reads the feed, installs the newest release it offers, and returns at once; progress arrives as
/// `canvas://update-state`. Refused (returns the current state) while a check or an install runs.
#[tauri::command]
pub fn update_install<R: Runtime>(app: AppHandle<R>) -> UpdateState {
    controller(&app).spawn_check_and_install(&app)
}

/// Cancel download: stops a download in progress. The version stays on offer; Install starts it
/// again from the beginning. Any other phase is left as it is.
/// `invoke("update_rollback", { settings })`. Returns at once; Setup runs on a blocking thread.
#[tauri::command]
pub fn update_rollback<R: Runtime>(app: AppHandle<R>, settings: RollbackSettings) -> UpdateState {
    let c = controller(&app);
    if let Some((previous, gen)) = c.begin_rollback() {
        let worker = c.clone();
        tauri::async_runtime::spawn_blocking(move || worker.run_rollback(&previous, gen, settings));
    }
    c.state()
}

#[tauri::command]
pub fn update_cancel<R: Runtime>(app: AppHandle<R>) -> UpdateState {
    controller(&app).cancel_download()
}

#[tauri::command]
pub fn update_later<R: Runtime>(app: AppHandle<R>) -> UpdateState {
    controller(&app).later()
}

#[tauri::command]
pub fn update_skip<R: Runtime>(app: AppHandle<R>) -> UpdateState {
    controller(&app).skip()
}

#[tauri::command]
pub fn update_unskip<R: Runtime>(app: AppHandle<R>) -> UpdateState {
    controller(&app).unskip()
}

/// `invoke("update_set_auto", { enabled })`.
#[tauri::command]
pub fn update_set_auto<R: Runtime>(app: AppHandle<R>, enabled: bool) -> UpdateState {
    controller(&app).set_auto(enabled)
}

#[tauri::command]
pub fn update_dismiss_updated<R: Runtime>(app: AppHandle<R>) -> UpdateState {
    controller(&app).dismiss_updated()
}
