//! The troubleshooting checks (#1125): the usual reasons something does not work, each answered in
//! plain words as found, looks fine, or could not tell.
//!
//! One copy for the command line, the API and the tray, so they give the same answer, also while
//! canvas-rgb is not answering. Every check only reads, needs no administrator, and runs on a thread
//! of its own with a deadline, so one that hangs costs its own answer and no other. A read that
//! fails is "could not tell", never "looks fine". Every read goes through [`Machine`], so each
//! answer is tested on a fake PC.
//!
//! Nothing private is put in a result: the words are fixed, and the only names in them are apps from
//! [`crate::system::KNOWN_APPS`] and canvas-rgb's own file names.
//! The scrubber has the last word anyway.

use std::path::{Path, PathBuf};
use std::collections::HashMap;
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant};

use canvas_proto::api::{
    CheckId, CheckResult, CheckVerdict, DiagReport, FixAction, LastExit, LinkState, ProblemKind, SafeStartMode,
    SafeStartReason,
};
use canvas_proto::config::{FansFile, FANS_SCHEMA};
use canvas_proto::consts;
use canvas_proto::fans::{ChipProblem, FanMode, TempSource, GPU_FAN_HEADER_PREFIX};

use crate::scrub::Scrubber;
use crate::service_logs::{LogFs, RealLogFs};
use crate::system::{self, Processes, Registry, Running, Unreadable};

/// How long one check may take before it answers "could not tell".
pub const CHECK_LIMIT: Duration = Duration::from_secs(4);

/// The runtime files the background programs import. The same list as `$script:VcRuntimeDlls` in
/// `installer/lib.ps1`; a test keeps the two equal.
pub const VC_RUNTIME_DLLS: [&str; 6] = [
    "vcruntime140.dll",
    "vcruntime140_1.dll",
    "msvcp140.dll",
    "msvcp140_1.dll",
    "msvcp140_2.dll",
    "msvcp140_codecvt_ids.dll",
];

const PAWNIO_LIB: &str = "PawnIOLib.dll";
const PAWNIO_MODULES: [&str; 2] = ["LpcIO.bin", "AMDFamily17.bin"];
const PAWNIO_KEY: &str = r"SYSTEM\CurrentControlSet\Services\PawnIO";
const SIGNALRGB: &str = "SignalRGB";
/// The board the fan service has a verified header table for, as `canvas-svc`'s `board.rs` spells
/// it; a test keeps the two equal.
const SUPPORTED_BOARD: &str = "pro b850-p wifi (ms-7e56)";

/// What the service manager says about one Windows service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceState {
    Running,
    Stopped,
    /// Starting, stopping or paused.
    Changing,
    Missing,
}

/// Who listens on the API port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortHolder {
    Nobody,
    /// canvas-rgb's own program, running as this user.
    CanvasRgb,
    /// Anything else, by its program name when Windows gives it.
    Other(Option<String>),
}

/// Every read a check makes of the PC.
pub trait Machine: Send + Sync {
    fn service(&self, name: &str) -> Result<ServiceState, Unreadable>;
    fn api_holder(&self) -> Result<PortHolder, Unreadable>;
    /// Whether any program listens on `port` on this PC.
    fn listening(&self, port: u16) -> Result<bool, Unreadable>;
    fn registry(&self) -> &dyn Registry;
    fn processes(&self) -> &dyn Processes;
    /// canvas-rgb's own OpenRGB copies ([`system::own_openrgb_paths`]).
    fn own_openrgb(&self) -> Vec<String>;
    /// The service's `safe-start.json`; `Ok(None)` when there is none.
    fn safe_start(&self) -> Result<Option<String>, Unreadable>;
    fn file_exists(&self, path: &Path) -> Result<bool, Unreadable>;
    /// The fan service's files it found something wrong in and kept a copy of.
    fn service_reset(&self) -> Result<ServiceFiles, Unreadable>;
    /// The service's `chip.toml`; `Ok(None)` when there is none.
    fn chip_file(&self) -> Result<Option<String>, Unreadable>;
    /// The service's `fans.toml`; `Ok(None)` when there is none.
    fn fans_file(&self) -> Result<Option<String>, Unreadable>;
    fn pawnio_home(&self) -> PathBuf;
    fn system_dir(&self) -> PathBuf;
}

/// What became of the fan service's files, by bare file name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServiceFiles {
    /// Could not be read, so defaults were used.
    pub reset: Vec<String>,
    /// Read, with a value the service corrected.
    pub repaired: Vec<String>,
}

/// What only the running canvas-rgb knows. `None` in [`run_checks`] means it did not answer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DaemonFacts {
    /// `None` reads as still connecting.
    pub openrgb: Option<LinkState>,
    pub devices_connected: u32,
    pub devices_total: u32,
    /// Saved files that could not be read and were reset, by bare file name.
    pub reset_files: Vec<String>,
    /// Saved files from a newer version, left as they are (#1103).
    pub newer_files: Vec<String>,
    /// The background service stopped answering canvas-rgb.
    pub service_down: bool,
    /// The background service's files were read too.
    pub service_files_checked: bool,
    /// What the fan service said about the fans; `None` when it was not read.
    pub fans: Option<FanFacts>,
}

/// The fan service's answer about the fans.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FanFacts {
    pub chip_checked: bool,
    pub has_chip: bool,
    pub chip_problem: Option<ChipProblem>,
    /// The service drives none of these fans (nobody confirmed the board's fan layout).
    pub read_only: bool,
    /// Fans that were given a speed or curve and are on the motherboard's control instead.
    pub handed_back: usize,
    pub graphics_fans: bool,
    pub gpu_fans_without_board: bool,
}

/// The problem named as the API and the command line spell it, e.g. `service_down`.
pub fn parse_problem(name: &str) -> Option<ProblemKind> {
    serde_json::from_value(serde_json::Value::String(name.to_string())).ok()
}

/// A PC nothing can be read from: what a daemon on fakes checks, so it touches nothing real.
pub struct NoPc;

impl Registry for NoPc {
    fn string(&self, _: system::Hive, _: &str, _: &str) -> Result<Option<String>, Unreadable> {
        Err(Unreadable)
    }
    fn subkeys(&self, _: system::Hive, _: &str) -> Result<Vec<String>, Unreadable> {
        Err(Unreadable)
    }
}

impl Processes for NoPc {
    fn running(&self) -> Result<Vec<system::Proc>, Unreadable> {
        Err(Unreadable)
    }
}

impl Machine for NoPc {
    fn service(&self, _: &str) -> Result<ServiceState, Unreadable> {
        Err(Unreadable)
    }
    fn api_holder(&self) -> Result<PortHolder, Unreadable> {
        Err(Unreadable)
    }
    fn listening(&self, _: u16) -> Result<bool, Unreadable> {
        Err(Unreadable)
    }
    fn registry(&self) -> &dyn Registry {
        self
    }
    fn processes(&self) -> &dyn Processes {
        self
    }
    fn own_openrgb(&self) -> Vec<String> {
        Vec::new()
    }
    fn safe_start(&self) -> Result<Option<String>, Unreadable> {
        Err(Unreadable)
    }
    fn file_exists(&self, _: &Path) -> Result<bool, Unreadable> {
        Err(Unreadable)
    }
    fn service_reset(&self) -> Result<ServiceFiles, Unreadable> {
        Err(Unreadable)
    }
    fn fans_file(&self) -> Result<Option<String>, Unreadable> {
        Err(Unreadable)
    }
    fn chip_file(&self) -> Result<Option<String>, Unreadable> {
        Err(Unreadable)
    }
    fn pawnio_home(&self) -> PathBuf {
        PathBuf::new()
    }
    fn system_dir(&self) -> PathBuf {
        PathBuf::new()
    }
}

/// The checks each problem runs, in the order they are shown.
pub fn checks_for(problem: ProblemKind) -> &'static [CheckId] {
    use CheckId::{DeviceMissing, Openrgb, OtherRgbApp, Pawnio, SavedFiles, Service};
    match problem {
        ProblemKind::ServiceDown => &[Service, OtherRgbApp, Openrgb],
        ProblemKind::LightsNotWorking => &[OtherRgbApp, Openrgb, Service, DeviceMissing, Pawnio, SavedFiles],
        ProblemKind::DeviceMissing => &[DeviceMissing, Openrgb, OtherRgbApp, Pawnio],
        ProblemKind::FansNotWorking => &[Pawnio, Service, SavedFiles],
        ProblemKind::Other => &[Service, OtherRgbApp, Openrgb, Pawnio, DeviceMissing, SavedFiles],
    }
}

/// What a check concluded, before it is named.
#[derive(Clone)]
struct Answer {
    verdict: CheckVerdict,
    summary: String,
    next: Option<String>,
    fixes: Vec<FixAction>,
}

impl Answer {
    fn new(verdict: CheckVerdict, summary: impl Into<String>) -> Self {
        Self { verdict, summary: summary.into(), next: None, fixes: Vec::new() }
    }
    fn found(summary: impl Into<String>) -> Self {
        Self::new(CheckVerdict::Found, summary)
    }
    fn ok(summary: impl Into<String>) -> Self {
        Self::new(CheckVerdict::Ok, summary)
    }
    fn unknown(summary: impl Into<String>) -> Self {
        Self::new(CheckVerdict::Unknown, summary)
    }
    fn next(mut self, text: impl Into<String>) -> Self {
        self.next = Some(text.into());
        self
    }
    fn fix(mut self, fix: FixAction) -> Self {
        self.fixes.push(fix);
        self
    }
}

fn title(id: CheckId) -> &'static str {
    match id {
        CheckId::Service => "Background service",
        CheckId::OtherRgbApp => "Other RGB programs",
        CheckId::Openrgb => "OpenRGB",
        CheckId::Pawnio => "Fans and PawnIO",
        CheckId::DeviceMissing => "Devices",
        CheckId::SavedFiles => "Saved settings",
    }
}

/// One running check: the answer, once there is one.
#[derive(Default)]
struct Slot {
    answer: Mutex<Option<Answer>>,
    done: Condvar,
}

/// A check by its kind, the PC it reads, and what it was asked about.
type Key = (CheckId, usize, About);
type InFlight = HashMap<Key, Arc<Slot>>;

/// What the PawnIO check is asked about. Only a person who says that the fans do not work has a
/// problem on every PC where canvas-rgb cannot drive them; under "something else" that is a fact.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum About {
    Lights,
    Fans,
    Anything,
}

fn about(problem: ProblemKind) -> About {
    match problem {
        ProblemKind::LightsNotWorking | ProblemKind::DeviceMissing => About::Lights,
        ProblemKind::FansNotWorking => About::Fans,
        ProblemKind::ServiceDown | ProblemKind::Other => About::Anything,
    }
}

/// The checks running now, by kind and PC. A read that hangs cannot be stopped, so it is not
/// started again beside itself: a later caller waits for the same one.
static RUNNING: LazyLock<Mutex<InFlight>> = LazyLock::new(Mutex::default);

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

fn finish(key: Key, slot: &Slot, answer: Answer) {
    lock(&RUNNING).remove(&key);
    *lock(&slot.answer) = Some(answer);
    slot.done.notify_all();
}

fn did_not_finish() -> Answer {
    Answer::unknown("This check did not finish in time.").fix(FixAction::Retry)
}

/// The running check of this kind, or a new one.
fn start(id: CheckId, asked: About, daemon: &Arc<Option<DaemonFacts>>, machine: &Arc<dyn Machine>) -> Arc<Slot> {
    // The running thread holds `machine`, so its address is not reused while the entry is there.
    let asked = if id == CheckId::Pawnio { asked } else { About::Anything };
    let key = (id, Arc::as_ptr(machine).cast::<()>() as usize, asked);
    let mut running = lock(&RUNNING);
    if let Some(slot) = running.get(&key) {
        return Arc::clone(slot);
    }
    let slot = Arc::<Slot>::default();
    running.insert(key, Arc::clone(&slot));
    drop(running);
    let (theirs, machine, daemon) = (Arc::clone(&slot), Arc::clone(machine), Arc::clone(daemon));
    let spawned = std::thread::Builder::new().name("diag-check".into()).spawn(move || {
        // A check that panics still answers, so its entry does not stay for good.
        let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run_one(id, asked, daemon.as_ref().as_ref(), machine.as_ref())
        }));
        finish(key, &theirs, answer.unwrap_or_else(|_| did_not_finish()));
    });
    if spawned.is_err() {
        finish(key, &slot, did_not_finish());
    }
    slot
}

/// Runs the checks for `problem`, each on its own thread. One that does not answer within `limit`
/// says so; its thread is left behind, because a Windows call that hangs cannot be stopped.
pub fn run_checks(
    problem: ProblemKind,
    daemon: Option<DaemonFacts>,
    machine: Arc<dyn Machine>,
    scrubber: &Scrubber,
    limit: Duration,
) -> DiagReport {
    let daemon = Arc::new(daemon);
    let waiting: Vec<(CheckId, Arc<Slot>)> =
        checks_for(problem).iter().map(|&id| (id, start(id, about(problem), &daemon, &machine))).collect();
    let deadline = Instant::now() + limit;
    let checks = waiting
        .into_iter()
        .map(|(id, slot)| {
            let left = deadline.saturating_duration_since(Instant::now());
            let (answer, _) = slot
                .done
                .wait_timeout_while(lock(&slot.answer), left, |a| a.is_none())
                .unwrap_or_else(|e| e.into_inner());
            let answer = answer.clone().unwrap_or_else(did_not_finish);
            CheckResult {
                id,
                verdict: answer.verdict,
                title: title(id).to_string(),
                summary: scrubber.scrub(&answer.summary),
                next: answer.next.map(|n| scrubber.scrub(&n)),
                fixes: answer.fixes,
            }
        })
        .collect();
    DiagReport { problem, checks }
}

/// The report `asked` of the running canvas-rgb, or the checks run here when none came back. The
/// command line and the tray share this, so they fall back in the same cases: any failure, since
/// these are the times the checks are for.
pub fn or_checked_here<E>(
    asked: Result<DiagReport, E>,
    problem: ProblemKind,
    local: impl FnOnce(ProblemKind) -> DiagReport,
) -> DiagReport {
    asked.unwrap_or_else(|_| local(problem))
}

fn run_one(id: CheckId, asked: About, daemon: Option<&DaemonFacts>, machine: &dyn Machine) -> Answer {
    match id {
        CheckId::Service => service(daemon, machine),
        CheckId::OtherRgbApp => other_rgb_app(machine),
        CheckId::Openrgb => openrgb(daemon, machine),
        CheckId::Pawnio => pawnio(asked, daemon, machine),
        CheckId::DeviceMissing => devices(daemon),
        CheckId::SavedFiles => saved_files(daemon, machine),
    }
}

fn service(daemon: Option<&DaemonFacts>, machine: &dyn Machine) -> Answer {
    let state = machine.service(consts::SERVICE_NAME);
    // When canvas-rgb answered, the port is its own. Otherwise another program on it is the reason,
    // whatever the service is doing.
    let holder = if daemon.is_some() { Ok(PortHolder::CanvasRgb) } else { machine.api_holder() };
    if let Ok(PortHolder::Other(name)) = &holder {
        return port_taken(name.as_deref());
    }
    let down = |answer: Answer| with_history(answer, machine);
    // Windows still says "running" of a service that hangs; canvas-rgb knows that it does not answer.
    if daemon.is_some_and(|d| d.service_down) && matches!(state, Ok(ServiceState::Running) | Err(Unreadable)) {
        return Answer::found("canvas-rgb is running, but its background service is not answering.")
            .next("Wait a few seconds and try again. If it stays like this, restart the PC.")
            .fix(FixAction::Retry);
    }
    match state {
        Err(Unreadable) => Answer::unknown("Could not check the background service.").fix(FixAction::Retry),
        Ok(ServiceState::Missing) => Answer::found("The canvas-rgb background service is not installed.")
            .next("Run canvas-rgb setup again."),
        Ok(ServiceState::Stopped) => down(stopped(machine)),
        Ok(ServiceState::Changing) => Answer::unknown("The canvas-rgb background service is starting or stopping.")
            .next("Wait a few seconds and try again.")
            .fix(FixAction::Retry),
        Ok(ServiceState::Running) => match (daemon, holder) {
            (Some(_), _) => run_history(machine),
            (None, Ok(PortHolder::Nobody)) => down(
                Answer::found("The background service is running, and canvas-rgb is closed.")
                    .next(how_to_open(machine))
                    .fix(FixAction::Retry),
            ),
            (None, Ok(_)) => down(
                Answer::found("canvas-rgb is running, but this check got no report from it.")
                    .next("Wait a few seconds and try again. If it stays like this, restart the PC.")
                    .fix(FixAction::Retry),
            ),
            (None, Err(Unreadable)) => {
                Answer::unknown("Could not check whether canvas-rgb is running.").fix(FixAction::Retry)
            }
        },
    }
}

fn port_taken(name: Option<&str>) -> Answer {
    let port = consts::API_PORT;
    // Only programs on our own list are named: what else is installed goes in no report.
    let known = name.and_then(|name| {
        system::KNOWN_APPS.iter().find(|app| app.processes.iter().any(|p| p.eq_ignore_ascii_case(name)))
    });
    let summary = match (name, known) {
        (Some(name), _) if name.eq_ignore_ascii_case(consts::DAEMON_EXE) => format!(
            "Port {port} is held by a canvas-rgb this Windows account cannot use, for example one running for another user."
        ),
        (_, Some(app)) => format!("{} is using port {port}, which canvas-rgb needs.", app.name),
        _ => format!("Another program is using port {port}, which canvas-rgb needs."),
    };
    Answer::found(summary).next("Close that program, or sign the other user out, then try again.").fix(FixAction::Retry)
}

/// The stopped service, with the one cause the tray can still see: a missing Windows file (#1098).
fn stopped(machine: &dyn Machine) -> Answer {
    let dir = machine.system_dir();
    let missing: Vec<&str> = VC_RUNTIME_DLLS
        .iter()
        .copied()
        .filter(|name| machine.file_exists(&dir.join(name)) == Ok(false))
        .collect();
    let answer = if missing.is_empty() {
        Answer::found("The canvas-rgb background service is stopped.")
            .next("Restart the PC. If it is still stopped, run canvas-rgb setup again.")
    } else {
        Answer::found(format!(
            "The canvas-rgb background service is stopped, and Windows files it needs are missing: {}.",
            missing.join(", ")
        ))
        .next("Run canvas-rgb setup again.")
    };
    answer.fix(FixAction::Retry)
}

#[derive(serde::Deserialize)]
struct RunHistory {
    unclean_streak: u32,
    mode: SafeStartMode,
    #[serde(default)]
    reason: Option<SafeStartReason>,
    #[serde(default)]
    last_exit: LastExit,
}

fn history(machine: &dyn Machine) -> Result<Option<RunHistory>, Unreadable> {
    match machine.safe_start()? {
        None => Ok(None),
        Some(text) => serde_json::from_str(&text).map(Some).map_err(|_| Unreadable),
    }
}

/// How earlier runs ended, put before what is wrong now while canvas-rgb is down: the record on
/// disk is all there is then.
fn with_history(mut answer: Answer, machine: &dyn Machine) -> Answer {
    let before = match history(machine) {
        Err(Unreadable) => {
            answer.summary.push_str(" Its record of earlier runs could not be read.");
            return answer;
        }
        Ok(Some(h)) if h.mode == SafeStartMode::Safe => match (h.reason, h.unclean_streak) {
            (Some(SafeStartReason::UserChose), _) => "Safe start was chosen for canvas-rgb.".to_string(),
            (_, 0) => "canvas-rgb is set to start in safe start.".to_string(),
            (_, 1) => "canvas-rgb stopped unexpectedly and will start in safe start.".to_string(),
            (_, n) => format!("canvas-rgb stopped unexpectedly {n} times in a row and will start in safe start."),
        },
        Ok(Some(h)) if h.last_exit == LastExit::StartupFailure => {
            "canvas-rgb failed to start on its last try.".to_string()
        }
        Ok(_) => return answer,
    };
    answer.summary = format!("{before} {}", answer.summary);
    answer
}

/// After a crash stop the service refuses a start until the next sign-in (`canvas-svc`'s
/// `start_daemon_again`). The stop itself is not on disk; an end that counts toward the restart
/// limit is, so after one the Start menu is not promised.
fn how_to_open(machine: &dyn Machine) -> &'static str {
    match history(machine) {
        Err(Unreadable) => {
            "Open canvas-rgb from the Start menu. If it does not open, sign out of Windows and sign in again, or restart the PC."
        }
        Ok(Some(h)) if !matches!(h.last_exit, LastExit::Clean | LastExit::Planned) => {
            "Wait a few seconds and try again. If it stays closed, sign out of Windows and sign in again, or restart the PC."
        }
        Ok(_) => "Open canvas-rgb from the Start menu.",
    }
}

/// The service runs and canvas-rgb answers; what is left is how earlier runs ended.
fn run_history(machine: &dyn Machine) -> Answer {
    const UP: &str = "The background service is running and canvas-rgb is answering";
    const NORMAL: &str = r#"Open Help and About and choose "Restart canvas-rgb normally"."#;
    match history(machine) {
        Err(Unreadable) => Answer::unknown(format!("{UP}, but its record of earlier runs could not be read.")),
        Ok(Some(h)) if h.mode == SafeStartMode::Safe => match (h.reason, h.unclean_streak) {
            (Some(SafeStartReason::UserChose), _) => {
                Answer::found("canvas-rgb is in safe start because it was chosen.").next(NORMAL)
            }
            (_, 0) => Answer::found("canvas-rgb is in safe start.").next(NORMAL),
            (_, 1) => Answer::found("canvas-rgb stopped unexpectedly and is in safe start.").next(NORMAL),
            (_, n) => Answer::found(format!(
                "canvas-rgb stopped unexpectedly {n} times in a row and is in safe start."
            ))
            .next(NORMAL),
        },
        Ok(Some(h)) if h.last_exit == LastExit::StartupFailure => {
            Answer::found("canvas-rgb is answering now, but it failed to start on an earlier try.")
                .next(r#"If this keeps happening, use "Save diagnostics" and report it."#)
        }
        Ok(_) => Answer::ok(format!("{UP}, and safe start is off.")),
    }
}

fn other_rgb_app(machine: &dyn Machine) -> Answer {
    let facts = system::collect(machine.registry(), machine.processes(), true, &machine.own_openrgb());
    let signalrgb = machine.service(consts::SIGNALRGB_SERVICE);
    let mut running: Vec<&str> =
        facts.apps.iter().filter(|a| a.running == Running::Yes).map(|a| a.name).collect();
    if signalrgb == Ok(ServiceState::Running) && !running.contains(&SIGNALRGB) {
        running.insert(0, SIGNALRGB);
    }
    if !running.is_empty() {
        let (verb, they, step) = if running.len() == 1 {
            ("Another RGB program is", "It", "Close it, or stop it in Task Manager, then try again.")
        } else {
            ("Other RGB programs are", "They", "Close them, or stop them in Task Manager, then try again.")
        };
        return Answer::found(format!(
            "{verb} running: {}. {they} can fight canvas-rgb for your lights.",
            running.join(", ")
        ))
        .next(step)
        .fix(FixAction::Retry);
    }
    if facts.processes_unreadable {
        return Answer::unknown("Could not read the list of running programs.").fix(FixAction::Retry);
    }
    if facts.apps.iter().any(|a| a.running == Running::MaybeOwn) {
        return Answer::unknown(
            "An OpenRGB program is running and Windows did not say where it is from. It may be canvas-rgb's own copy.",
        );
    }
    if signalrgb == Err(Unreadable) {
        return Answer::unknown("Could not check whether the SignalRGB service is running.").fix(FixAction::Retry);
    }
    // Some apps have no known program name: installed is all that can be seen of them.
    let unseen: Vec<&str> = facts
        .apps
        .iter()
        .filter(|a| a.installed && a.running == Running::NotChecked)
        .map(|a| a.name)
        .collect();
    if !unseen.is_empty() {
        return Answer::unknown(format!(
            "{} is installed, and canvas-rgb cannot tell whether it is running. No other known RGB program is running.",
            unseen.join(", ")
        ))
        .next("Close it if it is open.");
    }
    if facts.installed_unreadable {
        return Answer::unknown(
            "No known RGB program was seen running, but the list of installed programs could not be read.",
        );
    }
    Answer::ok("None of the known RGB programs are running.")
}

fn openrgb(daemon: Option<&DaemonFacts>, machine: &dyn Machine) -> Answer {
    let port = consts::OPENRGB_PORT;
    if let Some(daemon) = daemon {
        return match daemon.openrgb {
            Some(LinkState::Connected) => Answer::ok("canvas-rgb is connected to OpenRGB."),
            Some(LinkState::Down) => Answer::found(
                "canvas-rgb cannot reach OpenRGB. Lights that go through OpenRGB will not work.",
            )
            .next("Restart the PC if it stays like this.")
            .fix(FixAction::Retry),
            Some(LinkState::Connecting) | None => {
                Answer::unknown("canvas-rgb is still connecting to OpenRGB.").fix(FixAction::Retry)
            }
        };
    }
    match machine.listening(port) {
        Err(Unreadable) => Answer::unknown("Could not check whether OpenRGB is running.").fix(FixAction::Retry),
        Ok(false) => Answer::found(format!(
            "OpenRGB is not running: nothing answers on its port ({port}). Lights that go through OpenRGB will not work."
        ))
        .next("canvas-rgb starts OpenRGB itself. Restart the PC if it stays like this.")
        .fix(FixAction::Retry),
        Ok(true) => match machine.processes().running() {
            Err(Unreadable) => Answer::unknown(format!(
                "A program is listening on OpenRGB's port ({port}), but Windows could not say whether it is OpenRGB."
            )),
            Ok(procs) if procs.iter().any(|p| p.name.eq_ignore_ascii_case("OpenRGB.exe")) => {
                Answer::ok(format!("OpenRGB is running, and its port ({port}) is open."))
            }
            Ok(_) => Answer::unknown(format!(
                "A program is listening on OpenRGB's port ({port}), but no OpenRGB program was seen."
            )),
        },
    }
}

fn pawnio(asked: About, daemon: Option<&DaemonFacts>, machine: &dyn Machine) -> Answer {
    let cannot = || Answer::unknown("Could not check whether PawnIO is installed.").fix(FixAction::Retry);
    let driver = machine.registry().string(system::Hive::Machine, PAWNIO_KEY, "ImagePath").map(|v| v.is_some());
    let home = machine.pawnio_home();
    let library = machine.file_exists(&home.join(PAWNIO_LIB));
    let (Ok(driver), Ok(library)) = (driver, library) else { return cannot() };
    let what = match (driver, library) {
        (false, false) => "The PawnIO driver is not installed.".to_string(),
        (false, true) | (true, false) => "PawnIO is not installed completely.".to_string(),
        (true, true) => {
            let mut missing = Vec::new();
            for module in PAWNIO_MODULES {
                match machine.file_exists(&home.join("modules").join(module)) {
                    Ok(true) => {}
                    Ok(false) => missing.push(module),
                    Err(Unreadable) => return cannot(),
                }
            }
            if missing.is_empty() {
                return if asked == About::Lights { there_for_lights(daemon) } else { fans(asked, daemon, machine) };
            }
            let verb = if missing.len() == 1 { "this file is" } else { "these files are" };
            format!("PawnIO is installed, but {verb} missing: {}.", listed(&missing))
        }
    };
    without_pawnio(what, driver && library, asked, machine)
}

/// PawnIO, or a part of it, is missing. For fans that is a problem where it is needed: a board
/// canvas-rgb can drive, or saved settings that follow a temperature read through it. Anywhere else,
/// and for lights, nobody can say whether this PC needs it.
fn without_pawnio(what: String, installed: bool, asked: About, machine: &dyn Machine) -> Answer {
    const LOSS: &str = "Without it canvas-rgb cannot read or set motherboard fans or the CPU temperature.";
    let with_step = |answer: Answer| {
        if installed {
            answer.next("Add the missing files to PawnIO's modules folder, then restart the PC.")
        } else {
            answer.next("Install PawnIO, then restart the PC.").fix(FixAction::OpenPawnIoPage)
        }
    };
    if asked == About::Lights {
        // The words of the app's own checklist (`DeviceChecklist.tsx`).
        return with_step(Answer::unknown(format!(
            "{what} RAM, motherboard and graphics card lights can also need the PawnIO driver."
        )));
    }
    let board = supported_board(machine);
    let follows = follows_pawnio(machine);
    if board == Ok(true) {
        return with_step(Answer::found(format!("Fan control on this motherboard needs PawnIO. {what} {LOSS}")));
    }
    if follows == Ok(true) {
        return with_step(Answer::found(format!(
            "Saved fan settings follow a temperature that is read through PawnIO. {what} {LOSS}"
        )));
    }
    if asked == About::Fans {
        // Which fan chip this board has cannot be read without PawnIO, so nothing more is promised.
        return with_step(Answer::found(format!(
            "{what} {LOSS} Whether this motherboard is supported can be read once PawnIO works."
        )));
    }
    if board.is_err() || follows.is_err() {
        return with_step(Answer::unknown(format!("{what} Could not tell whether this PC needs it. {LOSS}"))).fix(FixAction::Retry);
    }
    // Nobody can say whether this PC needs it, so it is neither a problem nor fine.
    with_step(Answer::unknown(format!("{what} {LOSS} Whether this motherboard is supported can be read once PawnIO works.")))
}

/// A board canvas-rgb can drive: its fan layout was confirmed, or it is one the service knows.
/// Which fan chip any other board has cannot be read without PawnIO.
fn supported_board(machine: &dyn Machine) -> Result<bool, Unreadable> {
    #[derive(serde::Deserialize)]
    struct Chip {
        #[serde(default)]
        confirmed_map: Option<String>,
    }
    let confirmed = machine.chip_file().and_then(|text| match text {
        None => Ok(false),
        Some(text) => toml::from_str::<Chip>(&text).map(|c| c.confirmed_map.is_some()).map_err(|_| Unreadable),
    });
    if confirmed == Ok(true) {
        return Ok(true);
    }
    let product = machine.registry().string(
        system::Hive::Machine,
        r"HARDWARE\DESCRIPTION\System\BIOS",
        "BaseBoardProduct",
    )?;
    if product.is_some_and(|p| p.trim().eq_ignore_ascii_case(SUPPORTED_BOARD)) {
        return Ok(true);
    }
    confirmed
}

/// Whether `fans.toml` holds a graphics fan curve or a hot limit on a temperature that is read
/// through PawnIO: the CPU's or a board sensor's.
fn follows_pawnio(machine: &dyn Machine) -> Result<bool, Unreadable> {
    let Some(text) = machine.fans_file()? else { return Ok(false) };
    let file: FansFile = toml::from_str(&text).map_err(|_| Unreadable)?;
    let limit = file.hot_limits.cpu_c.is_some() || file.hot_limits.board_c.is_some();
    Ok(limit
        || file.profiles.iter().flat_map(|p| &p.headers).any(|(header, mode)| {
            header.starts_with(GPU_FAN_HEADER_PREFIX)
                && matches!(mode, FanMode::Curve { source: TempSource::Cpu | TempSource::Board(_), .. })
        }))
}

/// Under a lights problem the fans are another question: only a driver that did not open counts.
fn there_for_lights(daemon: Option<&DaemonFacts>) -> Answer {
    let problem = daemon.and_then(|d| d.fans.as_ref()).and_then(|f| f.chip_problem);
    if problem == Some(ChipProblem::PawnIoUnavailable) {
        return not_opened();
    }
    Answer::ok("PawnIO and its required files are installed.")
}

fn not_opened() -> Answer {
    Answer::found("PawnIO is installed, but the background service could not open it.").next("Restart the PC.")
}

/// PawnIO and its files are there; whether the fans are driven is the fan service's answer.
fn fans(asked: About, daemon: Option<&DaemonFacts>, machine: &dyn Machine) -> Answer {
    const THERE: &str = "PawnIO and its required files are installed";
    let Some(fans) = daemon.and_then(|d| d.fans.as_ref()) else {
        return Answer::unknown(format!("{THERE}. Whether the fans are driven cannot be checked right now."))
            .fix(FixAction::Retry);
    };
    let graphics = match (fans.graphics_fans, fans.gpu_fans_without_board) {
        (false, _) => None,
        (true, false) => Some("An advanced setting on the Fans page can control the graphics fans without it."),
        (true, true) => Some("The graphics fans are controlled by the advanced setting."),
    };
    match fans.chip_problem {
        Some(ChipProblem::PawnIoUnavailable) => return not_opened(),
        Some(ChipProblem::ChipNotFound) => {
            // Nothing is wrong with PawnIO: the board is one canvas-rgb does not drive. To a person
            // whose fans do not work, that is the answer.
            const NO_CHIP: &str = "canvas-rgb found no supported fan chip on this motherboard, so it cannot drive the motherboard fans.";
            if asked == About::Fans {
                // The service says this of a chip that did not answer, too: a board that is known
                // to work has one, so it is not called unsupported.
                if supported_board(machine) == Ok(true) {
                    return Answer::found(
                        "canvas-rgb supports this motherboard, but the background service could not read its fan chip.",
                    )
                    .next("Restart the PC.");
                }
                return Answer::found(NO_CHIP).next(graphics.unwrap_or("Set these fans in the motherboard's BIOS."));
            }
            let answer = Answer::ok(format!("{THERE}. {NO_CHIP}"));
            return match graphics {
                Some(next) => answer.next(next),
                None => answer,
            };
        }
        None => {}
    }
    if !fans.chip_checked || !fans.has_chip {
        return Answer::unknown(format!("{THERE}, but the background service did not reach the fan chip."))
            .fix(FixAction::Retry);
    }
    if fans.read_only {
        return Answer::found(
            "canvas-rgb only reads the fans on this motherboard, and that is on purpose: its fan layout has not been confirmed.",
        )
        .next("Set these fans in the motherboard's BIOS.");
    }
    if fans.handed_back > 0 {
        let (noun, verb) = if fans.handed_back == 1 { ("fan", "is") } else { ("fans", "are") };
        return Answer::found(format!(
            "{} {noun} {verb} on the motherboard's own control instead of what was asked.",
            fans.handed_back
        ))
        .next("The Fans page says why.");
    }
    Answer::ok(format!("{THERE}, and canvas-rgb can drive the fans."))
}

fn devices(daemon: Option<&DaemonFacts>) -> Answer {
    let Some(daemon) = daemon else {
        return Answer::unknown("Devices cannot be listed while canvas-rgb is not answering.")
            .fix(FixAction::OpenOpenRgbDevices);
    };
    const RESCAN: &str = r#"Check the cables, then press "Rescan devices"."#;
    let (up, total) = (daemon.devices_connected, daemon.devices_total.max(daemon.devices_connected));
    let answer = match daemon.openrgb {
        // Its devices are all marked gone then, or never listed: cables are not the reason.
        Some(LinkState::Down) => Answer::found(
            "canvas-rgb cannot reach OpenRGB, so devices that go through it are missing.",
        )
        .next("See the OpenRGB result, and fix that first."),
        Some(LinkState::Connecting) | None => {
            Answer::unknown("canvas-rgb is still looking for devices.").fix(FixAction::Retry)
        }
        Some(LinkState::Connected) if up == 0 => {
            Answer::found("No devices are showing up right now.").next(RESCAN)
        }
        Some(LinkState::Connected) if up < total => {
            let gone = total - up;
            let verb = if gone == 1 { "is" } else { "are" };
            Answer::found(format!("{gone} of {total} devices {verb} not connected.")).next(RESCAN)
        }
        Some(LinkState::Connected) => {
            let noun = if up == 1 { "device is" } else { "devices are" };
            Answer::ok(format!("{up} {noun} connected."))
                .next(r#"If one is missing from the list, press "Rescan devices"."#)
        }
    };
    answer.fix(FixAction::RescanDevices).fix(FixAction::OpenOpenRgbDevices)
}

/// `a`, `a and b`, `a, b and c`.
fn listed(names: &[impl AsRef<str>]) -> String {
    let names: Vec<&str> = names.iter().map(AsRef::as_ref).collect();
    match names.split_last() {
        None => String::new(),
        Some((last, [])) => (*last).to_string(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

fn saved_files(daemon: Option<&DaemonFacts>, machine: &dyn Machine) -> Answer {
    let theirs = machine.service_reset();
    let mut reset = daemon.map(|d| d.reset_files.clone()).unwrap_or_default();
    let service = theirs.clone().unwrap_or_default();
    reset.extend(service.reset);
    reset.sort_unstable();
    reset.dedup();
    let newer = daemon.map(|d| d.newer_files.clone()).unwrap_or_default();
    let repaired: Vec<String> = service.repaired.into_iter().filter(|name| !reset.contains(name)).collect();
    let mut said = Vec::new();
    if !repaired.is_empty() {
        said.push(format!(
            "{} had a fan curve temperature canvas-rgb cannot use. A copy was kept, and the curve was repaired toward a faster fan.",
            listed(&repaired)
        ));
    }
    if !reset.is_empty() {
        said.push(if reset.len() == 1 {
            format!("{} could not be read and was reset. A copy of the old file was kept beside it.", reset[0])
        } else {
            format!(
                "{} could not be read and were reset. Copies of the old files were kept beside them.",
                listed(&reset)
            )
        });
    }
    if !newer.is_empty() {
        said.push(if newer.len() == 1 {
            format!(
                "{} is from a newer version of canvas-rgb. It was left as it is, and changes to it are not saved.",
                newer[0]
            )
        } else {
            format!(
                "{} are from a newer version of canvas-rgb. They were left as they are, and changes to them are not saved.",
                listed(&newer)
            )
        });
    }
    if !said.is_empty() {
        let mut next = match (reset.is_empty(), newer.is_empty()) {
            (false, true) => "Set up again what is missing.",
            (true, false) => "Update canvas-rgb.",
            (false, false) => "Set up again what is missing, and update canvas-rgb.",
            (true, true) => "",
        }
        .to_string();
        if !repaired.is_empty() {
            next = format!("{next} Look at the Fans page.").trim_start().to_string();
        }
        return Answer::found(said.join(" ")).next(next);
    }
    let Some(daemon) = daemon else {
        return Answer::unknown("Saved settings cannot be checked while canvas-rgb is not answering.");
    };
    if !daemon.service_files_checked || theirs.is_err() {
        return Answer::unknown("Your settings files loaded, but the fan settings could not be checked.")
            .fix(FixAction::Retry);
    }
    Answer::ok("No saved settings file was reset or left for a newer version.")
}

/// Which of the fan service's files in `dir` it reset. The service copies a file it cannot read to
/// `<name>.corrupt` and leaves the original: the file is reset while it still holds those bytes, or
/// when the copy was made by the running service (`started` is when it started). Copies stay for
/// good, so an older one says nothing.
fn reset_in(fs: &dyn LogFs, dir: &Path, started: Option<std::time::SystemTime>) -> Result<ServiceFiles, Unreadable> {
    let there = |path: &Path| fs.exists(path).map_err(|_| Unreadable);
    if !there(dir)? {
        return Ok(ServiceFiles::default());
    }
    if fs.is_reparse(dir) != Ok(false) || !fs.owner(dir).is_ok_and(|owner| fs.trusts(&owner)) {
        return Err(Unreadable);
    }
    let entries = fs.files(dir).map_err(|_| Unreadable)?;
    // No link is followed, the owner and the size are checked, on the handle that is read.
    let read = |path: &Path| fs.open_checked(path).map_err(|_| Unreadable);
    let mut out = ServiceFiles::default();
    for file in ["fans.toml", "chip.toml"] {
        let prefix = format!("{file}.corrupt");
        let copies: Vec<_> = entries
            .iter()
            .filter(|path| {
                let name = path.file_name().map(|n| n.to_string_lossy()).unwrap_or_default();
                name.starts_with(&prefix) && !name.ends_with(".tmp")
            })
            .collect();
        if copies.is_empty() {
            continue;
        }
        let original = dir.join(file);
        let now = if there(&original)? { Some(read(&original)?) } else { None };
        let (mut reset, mut repaired) = (false, false);
        for copy in copies {
            let bytes = read(copy)?;
            let written =
                std::fs::symlink_metadata(copy).and_then(|m| m.modified()).map_err(|_| Unreadable)?;
            if now.as_ref() == Some(&bytes) || started.is_some_and(|at| written >= at) {
                // The service copies a file aside to reset it, or to repair a curve in one that loads.
                if file == "fans.toml" && loads_as_fans(&bytes) {
                    repaired = true;
                } else {
                    reset = true;
                }
            }
        }
        if reset {
            out.reset.push(file.to_string());
        } else if repaired {
            out.repaired.push(file.to_string());
        } else if started.is_none() {
            return Err(Unreadable);
        }
    }
    Ok(out)
}

/// The same test `canvas-svc`'s `store::load_fans` puts a file to.
fn loads_as_fans(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes)
        .ok()
        .and_then(|text| toml::from_str::<FansFile>(text).ok())
        .is_some_and(|file| file.schema_version == FANS_SCHEMA)
}

/// The report as the text the command line prints.
pub fn to_text(report: &DiagReport) -> String {
    let mut out = String::new();
    for check in &report.checks {
        let tag = match check.verdict {
            CheckVerdict::Found => "Problem",
            CheckVerdict::Ok => "OK",
            CheckVerdict::Unknown => "Could not tell",
        };
        out.push_str(&format!("[{tag}] {}: {}\n", check.title, check.summary));
        if let Some(next) = &check.next {
            out.push_str(&format!("  Next: {next}\n"));
        }
    }
    out
}

/// [`to_text`] for a bug report, scrubbed once more.
pub fn format_for_report(report: &DiagReport, scrubber: &Scrubber) -> String {
    scrubber.scrub(&to_text(report))
}

/// The real PC.
pub struct ThisPc;

/// The one handle on this PC, so that every caller in a process shares its running checks.
pub fn this_pc() -> Arc<dyn Machine> {
    static PC: LazyLock<Arc<ThisPc>> = LazyLock::new(|| Arc::new(ThisPc));
    PC.clone()
}

/// Runs the checks on this PC, scrubbed with this account's names.
pub fn run_checks_real(problem: ProblemKind, daemon: Option<DaemonFacts>) -> DiagReport {
    run_checks(problem, daemon, this_pc(), &Scrubber::from_env(), CHECK_LIMIT)
}

impl Machine for ThisPc {
    fn service(&self, name: &str) -> Result<ServiceState, Unreadable> {
        real_service(name)
    }
    fn api_holder(&self) -> Result<PortHolder, Unreadable> {
        real_api_holder()
    }
    fn listening(&self, port: u16) -> Result<bool, Unreadable> {
        real_listening(port)
    }
    fn registry(&self) -> &dyn Registry {
        &system::RealRegistry
    }
    fn processes(&self) -> &dyn Processes {
        &system::RealProcesses
    }
    fn own_openrgb(&self) -> Vec<String> {
        system::own_openrgb_paths()
    }
    fn safe_start(&self) -> Result<Option<String>, Unreadable> {
        service_file("safe-start.json")
    }
    fn chip_file(&self) -> Result<Option<String>, Unreadable> {
        service_file("chip.toml")
    }
    fn fans_file(&self) -> Result<Option<String>, Unreadable> {
        service_file("fans.toml")
    }
    fn service_reset(&self) -> Result<ServiceFiles, Unreadable> {
        reset_in(&RealLogFs::default(), &crate::paths::machine_dir(), system::service_started())
    }
    fn file_exists(&self, path: &Path) -> Result<bool, Unreadable> {
        match std::fs::metadata(path) {
            Ok(meta) => Ok(meta.is_file()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(_) => Err(Unreadable),
        }
    }
    fn pawnio_home(&self) -> PathBuf {
        // The same rule as `canvas-svc`'s `pawnio_home`.
        std::env::var_os("CANVAS_RGB_PAWNIO_HOME").map(PathBuf::from).unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("ProgramFiles").unwrap_or_else(|| r"C:\Program Files".into())).join("PawnIO")
        })
    }
    fn system_dir(&self) -> PathBuf {
        PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into())).join("System32")
    }
}

/// One of the service's files, opened and owner-checked on one handle, as its logs are.
fn service_file(name: &str) -> Result<Option<String>, Unreadable> {
    let fs = RealLogFs::default();
    let path = crate::paths::machine_dir().join(name);
    if !fs.exists(&path).map_err(|_| Unreadable)? {
        return Ok(None);
    }
    let bytes = fs.open_checked(&path).map_err(|_| Unreadable)?;
    String::from_utf8(bytes).map(Some).map_err(|_| Unreadable)
}

#[cfg(windows)]
fn real_api_holder() -> Result<PortHolder, Unreadable> {
    use canvas_client::peer::{self, Refusal};
    // A table that cannot be read is unknown, not an empty port.
    if peer::listener_pids(consts::API_PORT).ok_or(Unreadable)?.is_empty() {
        return Ok(PortHolder::Nobody);
    }
    Ok(match peer::check(consts::API_PORT) {
        Ok(()) => PortHolder::CanvasRgb,
        Err(Refusal::HeldBy { name, .. }) => {
            PortHolder::Other((name != peer::UNKNOWN_PROCESS).then_some(name))
        }
        Err(Refusal::NothingListening) => PortHolder::Nobody,
        Err(Refusal::NotLoopback { .. }) => return Err(Unreadable),
    })
}

#[cfg(windows)]
fn real_listening(port: u16) -> Result<bool, Unreadable> {
    canvas_client::peer::listener_pids(port).map(|pids| !pids.is_empty()).ok_or(Unreadable)
}

#[cfg(windows)]
fn real_service(name: &str) -> Result<ServiceState, Unreadable> {
    use windows::Win32::System::Services::{SERVICE_RUNNING, SERVICE_STOPPED};
    Ok(match system::service_status(name)? {
        None => ServiceState::Missing,
        Some(status) if status.dwCurrentState == SERVICE_RUNNING => ServiceState::Running,
        Some(status) if status.dwCurrentState == SERVICE_STOPPED => ServiceState::Stopped,
        Some(_) => ServiceState::Changing,
    })
}

#[cfg(not(windows))]
fn real_api_holder() -> Result<PortHolder, Unreadable> {
    Err(Unreadable)
}

#[cfg(not(windows))]
fn real_listening(_: u16) -> Result<bool, Unreadable> {
    Err(Unreadable)
}

#[cfg(not(windows))]
fn real_service(_: &str) -> Result<ServiceState, Unreadable> {
    Err(Unreadable)
}

#[cfg(test)]
mod tests;
