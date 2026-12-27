//! Daemon supervision (grill G3). The daemon runs in the user's session, so the service starts it
//! there through [`SessionLauncher`]. A missed heartbeat for 5 s or an exit counts as a crash.
//! The service restarts a crashed daemon at most `DAEMON_RESTART_LIMIT` times in
//! `DAEMON_RESTART_WINDOW_S`, then writes black through OpenRGB and stops restarting it.
//! A daemon that sent `DaemonQuitting` is not restarted.
//!
//! A daemon that was just launched has 30 s to send its first heartbeat (#163): a slow start (a
//! busy logon, a cold disk) is not a crash, so it must not cost the daemon its life. After that
//! first beat the 5 s budget applies again, and a grace that runs out is a crash like any other.
//! The grace belongs to that decision only: a daemon that has not beaten yet is not connected
//! ([`DaemonSupervisor::is_connected`]), so the OpenRGB supervisor paints the boot color while
//! it starts instead of leaving the lights dark.
//!
//! A daemon that ended with its session (its user logged off, Windows tore the session down) is
//! not a crash (#6). Those exits count against a separate budget of [`SESSION_END_LIMIT`] per
//! console session, and the relaunch is held until the session is gone, the console id changes
//! or [`SESSION_END_HOLD`] passes. A hold is not armed when the console has already settled on
//! another session: the daemon starts in that session at once (#173). Past that budget they
//! count as crashes again. A new console session (a logon) clears the crash stop and both
//! budgets, so a crash stop does not strand the user until the service restarts. A new session
//! is one that has settled: a console id that changed, or a token that came back after a logoff,
//! must hold for [`SESSION_SETTLE`] and have a user in it, so a flickering console id or a token
//! query that failed once does not clear the crash limit. A new session also ends a quit: the
//! daemon that quit belonged to the session that is gone, and the next user gets a daemon of
//! their own.

use crate::process::ChildProcess;
use crate::safe_start::{self, Beat, Book, EndCause};
use canvas_proto::api::{LastExit, SafeStartMode};
use canvas_proto::consts::{DAEMON_RESTART_LIMIT, DAEMON_RESTART_WINDOW_S};
use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// A missed-heartbeat run this long counts as a crash.
pub const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a daemon that was just launched has to send its first heartbeat (#163). A slow start
/// (a busy logon, a cold disk, a slow OpenRGB enumeration) is not a crash, so the daemon must not
/// be killed for missing its first beat: until that beat arrives the longer budget applies, and
/// a grace that runs out counts as a crash like any other.
pub const FIRST_HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(30);

/// Which heartbeat budget a running daemon is on (#163): the first heartbeat of a launch has the
/// longer grace, every beat after it the short budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BeatBudget {
    /// The daemon has not said it is up yet.
    First,
    /// The daemon has said it is up.
    Steady,
}

impl BeatBudget {
    /// Whether a daemon whose last beat is `elapsed` old has missed its budget.
    fn expired(self, elapsed: Duration) -> bool {
        match self {
            // The grace is a window: a beat that arrives at the 30 s mark still counts, and the
            // kill lands on the tick after it.
            Self::First => elapsed > FIRST_HEARTBEAT_TIMEOUT,
            // The steady budget is a deadline: 5 s after the last beat is a crash.
            Self::Steady => elapsed >= HEARTBEAT_TIMEOUT,
        }
    }

    /// The reason in the kill line, which completes "terminating the daemon (pid N): ...". It
    /// names the budget the daemon was on, so the log says which one ran out.
    fn kill_reason(self) -> String {
        match self {
            Self::First => format!(
                "it missed its first heartbeat for {} s",
                FIRST_HEARTBEAT_TIMEOUT.as_secs()
            ),
            Self::Steady => format!("it missed heartbeats for {} s", HEARTBEAT_TIMEOUT.as_secs()),
        }
    }

    /// The reason in the crash line ("daemon crashed; restarting it").
    fn crash_reason(self) -> String {
        match self {
            Self::First => format!(
                "missed its first heartbeat for {} s",
                FIRST_HEARTBEAT_TIMEOUT.as_secs()
            ),
            Self::Steady => format!("missed heartbeats for {} s", HEARTBEAT_TIMEOUT.as_secs()),
        }
    }
}

/// How many exits that mean "the daemon ended with its session" one console session gets before
/// they count as crashes again (#6).
pub const SESSION_END_LIMIT: u32 = 3;

/// How long the relaunch is held after such an exit (#6). The hold ends earlier when the session
/// is gone or the console id changes; this is the bound for a session that stays alive.
pub const SESSION_END_HOLD: Duration = Duration::from_secs(60);

/// The exit codes that mean the daemon ended with its session, not with a crash (#6):
/// `0x40010004` (`DBG_TERMINATE_PROCESS`: the session was torn down) and `0xC000026B`
/// (`STATUS_DLL_INIT_FAILED_LOGOFF`: the window station is shutting down).
fn is_session_end_code(code: i32) -> bool {
    matches!(code as u32, 0x4001_0004 | 0xC000_026B)
}

/// How many launches [`START_WINDOW`] allows before the next relaunch waits (#577), the way
/// systemd's `StartLimitBurst` and `StartLimitIntervalSec` do it. It covers every kind of exit,
/// also the ones that do not count as a crash.
pub const START_BURST: usize = 5;
pub const START_WINDOW: Duration = Duration::from_secs(10);
/// The longest delay between relaunches. A run that lasted this long starts the count again.
pub const START_BACKOFF_CAP: Duration = Duration::from_secs(60);

/// The relaunch held after an exit that ended with the session (#6).
#[derive(Debug, Clone, Copy)]
struct SessionHold {
    /// When the hold started.
    since: Instant,
    /// The session the daemon ended in.
    session: Option<u32>,
    /// The console session id when the hold started.
    console: Option<u32>,
}

/// Starts the daemon in the active user session.
pub trait SessionLauncher: Send {
    /// Starts the daemon. An error of kind [`io::ErrorKind::NotConnected`] means no user is logged
    /// on yet (no console session, or `WTSQueryUserToken` found no token: os error 1008); the
    /// supervisor waits for a session on that and does not count it as a crash.
    fn launch(&mut self, exe: &Path) -> io::Result<Box<dyn ChildProcess>>;

    /// Every `canvas-rgbd.exe` process running right now, with its image path and session.
    /// The default finds none (the fakes override it).
    fn running_daemons(&mut self) -> Vec<RunningDaemon> {
        Vec::new()
    }

    /// The active console session, or `None` when there is none. `None` is also what a switch in
    /// progress reports for a moment, so the supervisor treats it as "unknown", never as a move.
    fn console_session(&mut self) -> Option<u32> {
        None
    }

    /// Whether a user is still logged on in `session`. A logoff leaves the console session id as it
    /// was, so this (not the id) tells the supervisor the daemon's session has ended. Unknown counts
    /// as logged on.
    fn session_alive(&mut self, _session: u32) -> bool {
        true
    }
}

/// A `canvas-rgbd.exe` process that is already running, found before the service launches its own.
pub struct RunningDaemon {
    /// The full path of the process's image.
    pub image: PathBuf,
    /// The session the process runs in.
    pub session: u32,
    pub process: Box<dyn ChildProcess>,
}

/// The kind of the error a launch gives while Windows cannot prepare the user's environment.
pub const NO_USER_ENVIRONMENT: io::ErrorKind = io::ErrorKind::ResourceBusy;

/// How long the service waits for a stale daemon to exit after ending it.
const STALE_EXIT_WAIT: Duration = Duration::from_secs(5);

/// A different console session must stay the active one this long before the daemon is moved to it.
/// A console that flips back and forth every second (or reports no session for a moment during a
/// switch) must not cost a kill and a launch per flip: moves bypass the crash budget, so this settle
/// time is their bound, one move per `SESSION_SETTLE` at most.
pub const SESSION_SETTLE: Duration = Duration::from_secs(3);

/// Ends a daemon process, and says why first. Every kill of a daemon goes through here, so a
/// line naming the pid and the reason is logged before the process is ended, on every path
/// (class `cause:timing-test`, #45 and #55: a test asserts the line on each path).
///
/// `reason` completes "terminating the daemon (pid N): ...". A stop that worked is routine, so
/// the line is an INFO one; only the failure is a warning. A failed kill is logged too, and
/// returned for a caller that has to stop on it.
fn terminate_daemon(process: &mut dyn ChildProcess, reason: &str) -> io::Result<()> {
    let pid = process.id();
    tracing::info!(pid, reason, "terminating the daemon (pid {pid}): {reason}");
    let ended = process.kill();
    if let Err(e) = &ended {
        tracing::warn!(pid, reason, error = %e, "could not end the daemon");
    }
    ended
}

/// Ends `child` (already told to die) and waits up to `STALE_EXIT_WAIT` for it to go, so the next
/// launch does not start while the old daemon still holds the API port (it would lose the bind and
/// count as a crash).
fn wait_for_exit(child: &mut dyn ChildProcess, pid: u32) {
    let deadline = Instant::now() + STALE_EXIT_WAIT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                tracing::warn!(pid, "the old daemon did not exit within 5 s");
                break;
            }
            Err(e) => {
                tracing::warn!(pid, error = %e, "could not wait for the old daemon");
                break;
            }
        }
    }
}

/// What the service knew about the daemon at the moment it ended OpenRGB, for the log line of that
/// stop (#81): a stick that went dark after an update needs the order and the gap between the two
/// kills to be on record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaemonBeforeStop {
    /// The service ended the daemon `at`; it did not wait for the daemon to exit.
    Stopped { pid: u32, at: Instant },
    /// The daemon runs and was not told: it keeps sending frames.
    Running { pid: u32 },
    /// The daemon had already exited when the question was asked (#86).
    Exited { pid: u32, code: i32 },
    /// The service tried to end the daemon and the kill failed: it may still be running.
    NotEnded { pid: u32 },
    /// No daemon process.
    NotRunning,
}

impl DaemonBeforeStop {
    /// The sentence part of the OpenRGB stop line: what became of the daemon, and how long before.
    pub fn describe(&self, now: Instant) -> String {
        match *self {
            Self::Stopped { pid, at } => {
                let gap_ms = now.saturating_duration_since(at).as_secs_f64() * 1000.0;
                // The kill asks the daemon to die; it is not waited on, so the daemon exits
                // later than this moment and the gap is an upper bound (#86).
                format!(
                    "the daemon (pid {pid}) was told to stop {gap_ms:.3} ms earlier (its exit was not waited on)"
                )
            }
            Self::Running { pid } => format!("the daemon (pid {pid}) is still running and was not told; it keeps sending frames"),
            Self::Exited { pid, code } => format!(
                "the daemon (pid {pid}) had already exited ({})",
                crate::process::describe_exit_code(code)
            ),
            Self::NotEnded { pid } => {
                format!("the daemon (pid {pid}) could not be ended; it may still be running")
            }
            Self::NotRunning => "no daemon is running".to_string(),
        }
    }
}

/// Compares two Windows paths without regard to case or a verbatim (`\\?\`) prefix.
fn same_image(a: &Path, b: &Path) -> bool {
    fn norm(p: &Path) -> String {
        let s = p.to_string_lossy().replace('/', "\\").to_lowercase();
        s.strip_prefix("\\\\?\\").map(str::to_owned).unwrap_or(s)
    }
    norm(a) == norm(b)
}

/// The log reason for a daemon that exited: the code in hex with its NTSTATUS name (#19).
fn exited_reason(code: i32) -> String {
    format!("exited with code {}", crate::process::describe_exit_code(code))
}

/// What the caller must do after a supervision pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DaemonAction {
    None,
    /// The restart limit was hit: write black through OpenRGB, once.
    WriteBlack,
}

/// Shared with the pipe server: the heartbeat clock the supervisor watches, and the pid it
/// belongs to. The pipe stamps this on arrival so a fan write that holds the core lock cannot
/// age a heartbeat (#129), and only for beats from the launched daemon's pid, so a stale
/// daemon's queued beats after a restart cannot stamp the new daemon's clock.
#[derive(Default)]
pub struct HeartbeatClock {
    /// When the launched daemon's last heartbeat arrived; cleared when a daemon is killed or stopped.
    at: Option<Instant>,
    /// The pid of the daemon the supervisor launched; `None` while no daemon runs (or after a stop).
    pid: Option<u32>,
    /// True once the supervisor is stopped; beats are ignored from then on.
    stopped: bool,
    /// When the daemon was launched (#163): its first heartbeat is measured from here.
    launched: Option<Instant>,
    /// True once the daemon has sent its first heartbeat since the launch (#163). Until then it
    /// has the longer grace.
    first_beat_seen: bool,
}

/// What the pipe server does with one heartbeat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stamp {
    /// The launched daemon's beat, freshly stamped.
    Stamped,
    /// A beat from a pid that is not the launched daemon; ignored.
    Foreign,
    /// The supervisor is stopped; the beat is ignored.
    Stopped,
}

impl HeartbeatClock {
    /// The pid of the daemon the supervisor launched, while one runs.
    pub(crate) fn daemon_pid(&self) -> Option<u32> {
        self.pid
    }

    /// Stamps a beat from `pid`; reports what was done with it.
    pub(crate) fn stamp(&mut self, pid: u32, now: Instant) -> Stamp {
        if self.stopped {
            return Stamp::Stopped;
        }
        if self.pid == Some(pid) {
            self.record_beat(pid, now);
            return Stamp::Stamped;
        }
        Stamp::Foreign
    }

    /// Records a beat from the launched daemon. The first one of a launch is measured (#163): the
    /// line says how long the daemon took to say it is up.
    fn record_beat(&mut self, pid: u32, now: Instant) {
        self.at = Some(now);
        if self.first_beat_seen {
            return;
        }
        self.first_beat_seen = true;
        let Some(launched) = self.launched else {
            return;
        };
        let ms = now.saturating_duration_since(launched).as_millis() as u64;
        tracing::info!(
            pid,
            ms,
            "the daemon's first heartbeat arrived {ms} ms after launch"
        );
    }

    /// The machine woke: the clock starts again from here (#163).
    ///
    /// A resume is not a heartbeat. The daemon has not said it is up, so nothing is measured and
    /// `first_beat_seen` stays as it is; only the beat time moves, so the budget the daemon is on
    /// is counted from the wake.
    fn refresh(&mut self, now: Instant) {
        self.at = Some(now);
    }

    /// The clock's current beat time, for tests.
    #[cfg(test)]
    pub(crate) fn at(&self) -> Option<Instant> {
        self.at
    }

    /// No daemon runs (or it was killed/expected to exit): beats from any pid are ignored.
    fn clear(&mut self) {
        self.at = None;
        self.pid = None;
        self.launched = None;
        self.first_beat_seen = false;
    }

    /// The supervisor is stopped: beats are ignored from then on, and the clock is cleared.
    fn mark_stopped(&mut self) {
        self.stopped = true;
        self.at = None;
        self.pid = None;
        self.launched = None;
        self.first_beat_seen = false;
    }

    /// The supervisor starts again (a new console session cleared the crash stop): beats count
    /// again (#6).
    fn unmark_stopped(&mut self) {
        self.stopped = false;
    }
}

pub struct DaemonSupervisor {
    exe: PathBuf,
    launcher: Box<dyn SessionLauncher>,
    child: Option<Box<dyn ChildProcess>>,
    started: bool,
    /// Shared with the pipe server (see [`HeartbeatClock`]).
    last_heartbeat: Arc<Mutex<HeartbeatClock>>,
    restarts: VecDeque<Instant>,
    /// The daemon announced a quit: the service does not supervise a daemon any more. A new
    /// console session ends it (#6): the daemon that quit belonged to the session that is gone.
    quitting: bool,
    /// The service is stopping: the daemon is not started again, and a new console session does
    /// not change that.
    service_stopped: bool,
    /// The crash limit tripped: the daemon is not started again until a new console session
    /// clears it (#6).
    crash_stopped: bool,
    /// The console session the supervisor last saw.
    console: Option<u32>,
    /// The last seen console session has no user in it: a logoff was seen.
    logged_off: bool,
    /// The token of the console session came back at this time. A logon is a new session only
    /// once the token has been there for `SESSION_SETTLE` (#6): one tick without a token is a
    /// query that failed, not a logoff.
    pending_logon: Option<Instant>,
    /// The exits that ended with the session, in the console session of `budget_session` (#6).
    session_ends: u32,
    /// The console session the session-end budget belongs to.
    budget_session: Option<u32>,
    /// The relaunch is held after an exit that ended with the session (#6).
    hold: Option<SessionHold>,
    /// The last launch found no user session. Not a crash: the next ticks launch again until a user
    /// is logged on (#6) and Windows can prepare their environment (#948).
    waiting_for_session: bool,
    /// The wait above is for the environment, not for a user.
    waiting_for_environment: bool,
    /// The console session the running daemon was launched into (`None` when the launcher cannot say).
    child_session: Option<u32>,
    /// A different console session seen while the daemon runs, and since when (see `SESSION_SETTLE`).
    pending_move: Option<(u32, Instant)>,
    /// A console session the console moved to, and since when. It is a new session only once it
    /// has held for `SESSION_SETTLE` and has a user in it (#6).
    pending_console: Option<(u32, Instant)>,
    /// The daemon `stop()` ended, and when (#81): the OpenRGB stop line reports the gap.
    stopped_daemon: Option<(u32, Instant)>,
    /// The daemon `stop()` could not end (#81): the OpenRGB stop line says that instead of
    /// claiming the daemon was terminated.
    unended_daemon: Option<u32>,
    /// The service-owned safe-start book (#577). `None` only in tests that build a supervisor
    /// without a machine home; the production core always sets one before the first launch.
    book: Option<Book>,
    /// The latest launches, oldest first, at most [`START_BURST`] of them (#577).
    recent_starts: VecDeque<Instant>,
    /// How many relaunches in a row have been delayed; zero while the rate is fine.
    backoff_level: u32,
    /// A delayed relaunch is due at this time. No daemon runs until then.
    retry_at: Option<Instant>,
}

impl DaemonSupervisor {
    pub fn new(exe: PathBuf, launcher: Box<dyn SessionLauncher>) -> Self {
        Self {
            exe,
            launcher,
            child: None,
            started: false,
            last_heartbeat: Arc::new(Mutex::new(HeartbeatClock::default())),
            restarts: VecDeque::new(),
            quitting: false,
            service_stopped: false,
            crash_stopped: false,
            console: None,
            logged_off: false,
            pending_logon: None,
            session_ends: 0,
            budget_session: None,
            hold: None,
            waiting_for_session: false,
            waiting_for_environment: false,
            child_session: None,
            pending_move: None,
            pending_console: None,
            stopped_daemon: None,
            unended_daemon: None,
            book: None,
            recent_starts: VecDeque::new(),
            backoff_level: 0,
            retry_at: None,
        }
    }

    /// Gives the supervisor the fail-closed state read at service start. Must be called before
    /// [`DaemonSupervisor::start`], so the first daemon's `Hello` carries the decision.
    pub fn set_book(&mut self, book: Book) {
        self.book = Some(book);
    }

    /// What the next daemon should start in, and how the last one ended (#577 section 5).
    pub fn start_decision(&self) -> (SafeStartMode, LastExit) {
        self.book
            .as_ref()
            .map_or((SafeStartMode::Normal, LastExit::Unknown), |b| (b.mode(), b.last_exit()))
    }

    /// The safe-start record the next `Hello` carries (#577).
    pub fn safe_record(&self) -> Option<canvas_proto::api::SafeStart> {
        self.book.as_ref().and_then(Book::record)
    }

    /// The service stopped cleanly: its run marker goes.
    pub fn mark_service_stopped(&self) {
        if let Some(book) = self.book.as_ref() {
            book.mark_stopped();
        }
    }

    /// The book, for the pipe server's Enter/Leave handling.
    pub fn book_mut(&mut self) -> Option<&mut Book> {
        self.book.as_mut()
    }

    /// The spec's name for the budget the running daemon is on (#577 section 1).
    fn safe_beat(&self) -> Beat {
        if self.beat_budget() == BeatBudget::First { Beat::BeforeFirst } else { Beat::AfterFirst }
    }

    /// Classes an end, updates the streak and the mode, and persists it before the next launch.
    fn record(&mut self, cause: EndCause, code: Option<i32>, beat: Beat) -> LastExit {
        let v = safe_start::verdict(cause, code, beat);
        if let Some(book) = self.book.as_mut() {
            // Neither is the end of a run this service watched, so neither decides the mode.
            if matches!(cause, EndCause::StaleAtStart | EndCause::LaunchFailure) {
                book.note_end(v);
            } else {
                book.record_end(v, &safe_start::stamp_now());
            }
        }
        v
    }

    /// "Start normally" / "Start in safe start": end this daemon with a planned kill and
    /// launch a new one. The daemon does not run `quit_sequence`, so no `DaemonQuitting`
    /// arrives to block the relaunch (#577 R15); the chain-restore record it left is replayed
    /// when the next daemon's device list arrives.
    pub fn restart_in_new_mode(&mut self, now: Instant) {
        if let Some(mut child) = self.child.take() {
            // The kill is the mode change itself, not an end of a daemon run: recording it as
            // Planned would let the streak re-decide the mode the owner just chose.
            let pid = child.id();
            let _ = terminate_daemon(child.as_mut(), "safe start mode change");
            wait_for_exit(child.as_mut(), pid);
            self.clear_heartbeat_clock();
        }
        // The owner asked for this start: it does not wait on the restarts before it.
        self.reset_start_limit();
        self.relaunch(now);
    }

    /// Relaunches after an end. Only an unclean end or a startup failure spends a restart; a
    /// clean exit 0 with no notice is relaunched just like today but does not count (#577 #1).
    fn restart(&mut self, now: Instant, v: LastExit, reason: &str) -> DaemonAction {
        if safe_start::counts_toward_restart(v) {
            return self.crashed(now, reason);
        }
        tracing::info!(reason, verdict = ?v, "the daemon ended; starting it again without spending a restart");
        self.relaunch(now);
        DaemonAction::None
    }

    /// The one way a daemon is launched, at a bounded rate: [`START_BURST`] attempts in
    /// [`START_WINDOW`], then 1 s, 2 s, 4 s and so on up to [`START_BACKOFF_CAP`] (#577). Only
    /// a delay that has been served calls [`DaemonSupervisor::launch`] directly.
    fn relaunch(&mut self, now: Instant) {
        let age = |at: &Instant| now.saturating_duration_since(*at);
        if self.recent_starts.back().is_some_and(|at| age(at) >= START_BACKOFF_CAP) {
            self.reset_start_limit();
        }
        let burst = self.recent_starts.iter().filter(|at| age(at) < START_WINDOW).count();
        if self.backoff_level == 0 && burst < START_BURST {
            self.launch(now);
            return;
        }
        let delay = Duration::from_secs(1u64 << self.backoff_level.min(6)).min(START_BACKOFF_CAP);
        self.backoff_level = self.backoff_level.saturating_add(1);
        self.retry_at = Some(now + delay);
        self.clear_heartbeat_clock();
        tracing::warn!(
            delay_s = delay.as_secs(),
            burst = START_BURST,
            window_s = START_WINDOW.as_secs(),
            "the daemon has been started too often; waiting before the next start"
        );
    }

    fn reset_start_limit(&mut self) {
        self.recent_starts.clear();
        self.backoff_level = 0;
        self.retry_at = None;
    }

    /// Starts the daemon for the first time (service start).
    pub fn start(&mut self, now: Instant) {
        self.started = true;
        self.end_stale_daemons();
        self.relaunch(now);
    }

    /// Ends a `canvas-rgbd` left over from a previous service instance. It holds the API port, so
    /// every daemon launched beside it would exit with code 1 and the restart limit would write
    /// black. Only a daemon whose image is this service's own `exe` and that runs in the active
    /// console session is ended; a `canvas-rgbd` from any other path is never touched.
    fn end_stale_daemons(&mut self) {
        let Some(console) = self.launcher.console_session() else {
            return;
        };
        for mut stale in self.launcher.running_daemons() {
            let pid = stale.process.id();
            if !same_image(&stale.image, &self.exe) || stale.session != console {
                tracing::info!(
                    pid,
                    image = %stale.image.display(),
                    session = stale.session,
                    "left a canvas-rgbd alone: not this install's daemon in the console session"
                );
                continue;
            }
            if terminate_daemon(stale.process.as_mut(), "a stale daemon from a previous service instance").is_err() {
                continue;
            }
            // A daemon left by another service instance is never evidence of a crash (#577 R16).
            self.record(EndCause::StaleAtStart, Some(1), Beat::BeforeFirst);
            let deadline = Instant::now() + STALE_EXIT_WAIT;
            loop {
                match stale.process.try_wait() {
                    Ok(Some(_)) => {
                        tracing::info!(pid, "the stale daemon has exited");
                        break;
                    }
                    Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
                    Ok(None) => {
                        tracing::warn!(pid, "the stale daemon did not exit within 5 s");
                        break;
                    }
                    Err(e) => {
                        tracing::warn!(pid, error = %e, "could not wait for the stale daemon");
                        break;
                    }
                }
            }
        }
    }

    /// The daemon that was launched into `was` has lost its session: its user logged off (the
    /// console id can stay the same) or a different session **with a user in it** holds the
    /// console. A console that reports no session is unknown, not a move. Used for a daemon
    /// that already exited. The new console being alive is required, as in
    /// [`DaemonSupervisor::session_changed`]: "Switch user" puts the logon screen (no user) on
    /// the console while the daemon's user stays logged on, and its crash is a crash (#948).
    fn session_ended(&mut self, was: Option<u32>) -> bool {
        let Some(was) = was else { return false };
        !self.launcher.session_alive(was)
            || self
                .launcher
                .console_session()
                .is_some_and(|c| c != was && self.launcher.session_alive(c))
    }

    /// The same question for a daemon that is still running: a logoff is immediate, a move to
    /// another console session only after it has held for `SESSION_SETTLE`, and only to a session
    /// with a user in it. "Switch user" puts the logon screen on the console (no user token there):
    /// the daemon stays with the user it runs for until someone logs on in the new session.
    fn session_changed(&mut self, now: Instant) -> bool {
        let Some(was) = self.child_session else {
            self.pending_move = None;
            return false;
        };
        if !self.launcher.session_alive(was) {
            return true;
        }
        match self.launcher.console_session() {
            Some(c) if c != was && self.launcher.session_alive(c) => match self.pending_move {
                Some((target, since)) if target == c => now.saturating_duration_since(since) >= SESSION_SETTLE,
                _ => {
                    self.pending_move = Some((c, now));
                    false
                }
            },
            _ => {
                self.pending_move = None;
                false
            }
        }
    }

    fn launch(&mut self, now: Instant) {
        self.retry_at = None;
        let session = self.launcher.console_session();
        match self.launcher.launch(&self.exe) {
            Ok(child) => {
                let pid = child.id();
                self.count_start(now);
                self.child = Some(child);
                self.child_session = session;
                self.waiting_for_session = false;
                // The records of the daemon before this one belong to that daemon: a new one
                // replaces them, or the OpenRGB line names a pid that is long gone (#87).
                self.stopped_daemon = None;
                self.unended_daemon = None;
                {
                    let mut hb = self.heartbeat_clock();
                    hb.at = Some(now);
                    hb.pid = Some(pid);
                    // The first heartbeat of this daemon is measured from the launch (#163), and
                    // the grace starts again for it.
                    hb.launched = Some(now);
                    hb.first_beat_seen = false;
                }
                tracing::info!(exe = %self.exe.display(), "daemon started in the user session");
            }
            Err(e) if matches!(e.kind(), io::ErrorKind::NotConnected | NO_USER_ENVIRONMENT) => {
                self.child = None;
                self.clear_heartbeat_clock();
                let environment = e.kind() == NO_USER_ENVIRONMENT;
                // Logged once; the ticks that follow retry without a line each.
                if !self.waiting_for_session || environment != self.waiting_for_environment {
                    if environment {
                        tracing::warn!(error = %e, "Windows cannot prepare the user's environment; the daemon starts once it can");
                    } else {
                        tracing::info!(error = %e, "no user is logged on yet; waiting for a session to start the daemon");
                    }
                }
                self.waiting_for_session = true;
                self.waiting_for_environment = environment;
            }
            Err(e) => {
                self.count_start(now);
                self.child = None;
                self.waiting_for_session = false;
                self.clear_heartbeat_clock();
                tracing::error!(error = %e, "could not start the daemon");
            }
        }
    }

    /// Counts a launch attempt against the start-rate limit, a failed one too. Waiting for a
    /// logon is no attempt: there is nobody to launch for, and a logon starts at once.
    fn count_start(&mut self, now: Instant) {
        self.recent_starts.push_back(now);
        if self.recent_starts.len() > START_BURST {
            self.recent_starts.pop_front();
        }
    }

    /// The shared heartbeat clock the pipe server stamps on every heartbeat message (#129).
    pub fn shared_heartbeats(&self) -> Arc<Mutex<HeartbeatClock>> {
        Arc::clone(&self.last_heartbeat)
    }

    fn heartbeat_clock(&self) -> MutexGuard<'_, HeartbeatClock> {
        self.last_heartbeat.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// No daemon is running: beats are ignored, and the clock is cleared.
    fn clear_heartbeat_clock(&self) {
        self.heartbeat_clock().clear();
    }

    fn last_heartbeat(&self) -> Option<Instant> {
        self.heartbeat_clock().at
    }

    pub fn on_heartbeat(&mut self, now: Instant) {
        let mut hb = self.heartbeat_clock();
        if !hb.stopped {
            match hb.pid {
                Some(pid) => hb.record_beat(pid, now),
                None => hb.at = Some(now),
            }
        }
    }

    /// When the launched daemon was last heard from (the fan test stops without it, #1146).
    pub fn last_beat(&self) -> Option<Instant> {
        self.heartbeat_clock().at
    }

    /// The machine woke: the daemon's clock starts again from here (#163).
    ///
    /// This is not a heartbeat. The daemon has not said it is up, so nothing is measured and the
    /// daemon keeps the grace it had; only the beat time moves, so the budget it is on is counted
    /// from the wake.
    pub fn refresh_heartbeat(&mut self, now: Instant) {
        let mut hb = self.heartbeat_clock();
        if !hb.stopped {
            hb.refresh(now);
        }
    }

    /// The heartbeat budget the running daemon is on (#163): the first heartbeat of a launch has
    /// the longer grace, every beat after it the short budget. It belongs to the stale-kill
    /// decision in [`DaemonSupervisor::tick`]; being on the grace does not make a daemon
    /// connected.
    fn beat_budget(&self) -> BeatBudget {
        if self.heartbeat_clock().first_beat_seen {
            BeatBudget::Steady
        } else {
            BeatBudget::First
        }
    }

    /// The service is stopping: the daemon it launched ends too and is not restarted.
    /// Without this a service restart leaves the old daemon holding the API port, so the new
    /// service's daemon cannot bind and crash-loops (lighting session 2).
    pub fn stop(&mut self) {
        // With no daemon running there is no run to end, and nothing to decide.
        if self.child.is_some() {
            let beat = self.safe_beat();
            self.record(EndCause::ServiceStop, None, beat);
        }
        self.service_stopped = true;
        self.heartbeat_clock().mark_stopped();
        if let Some(mut child) = self.child.take() {
            let pid = child.id();
            // The stop is recorded only when the daemon really ended. A kill that failed leaves
            // the daemon running, and the OpenRGB line must not say it was terminated (#81).
            if terminate_daemon(child.as_mut(), "the service is stopping").is_ok() {
                self.stopped_daemon = Some((pid, Instant::now()));
            } else {
                self.unended_daemon = Some(pid);
            }
        }
    }

    /// What the daemon's state is right now, for the line that logs an OpenRGB stop (#81).
    ///
    /// A daemon that has exited but has not been reaped is not running, so the process is asked
    /// (#86).
    pub fn before_openrgb_stop(&mut self) -> DaemonBeforeStop {
        if let Some(child) = self.child.as_mut() {
            match child.try_wait() {
                Ok(Some(code)) => {
                    let pid = child.id();
                    return DaemonBeforeStop::Exited { pid, code };
                }
                Ok(None) => return DaemonBeforeStop::Running { pid: child.id() },
                Err(e) => {
                    // The process could not be asked. The daemon was not told to stop, so the
                    // line says it runs, and the failure is logged.
                    tracing::warn!(pid = child.id(), error = %e, "could not query the daemon process");
                    return DaemonBeforeStop::Running { pid: child.id() };
                }
            }
        }
        if let Some(pid) = self.unended_daemon {
            return DaemonBeforeStop::NotEnded { pid };
        }
        match self.stopped_daemon {
            Some((pid, at)) => DaemonBeforeStop::Stopped { pid, at },
            None => DaemonBeforeStop::NotRunning,
        }
    }

    /// The daemon is quitting on purpose; its exit is not a crash. A new console session ends
    /// the quit (#6): the daemon that quit belonged to the session that is gone.
    pub fn on_quitting(&mut self) {
        let beat = self.safe_beat();
        self.record(EndCause::QuitNotice, None, beat);
        tracing::info!("daemon announced a quit; it will not be restarted");
        self.quitting = true;
    }

    /// The quitting daemon has exited: forget it (#949). A quit otherwise leaves the dead
    /// process in `child`, and `daemon_pid` would keep reporting it, so the pipe server
    /// would refuse every client but that pid — including the tray asking for a fresh start.
    /// Returns whether the daemon was reaped. A daemon still on its way out is left alone:
    /// [`DaemonSupervisor::forget_quitting_daemon`] ends it when a start supersedes the quit.
    pub fn reap_exited_quitting_daemon(&mut self) -> bool {
        if !self.quitting {
            return false;
        }
        let exited = matches!(self.child.as_mut().map(|c| c.try_wait()), Some(Ok(Some(_))));
        if exited {
            self.child = None;
            self.clear_heartbeat_clock();
            tracing::info!("the daemon that quit has exited");
            true
        } else {
            false
        }
    }

    /// Starts the daemon again because the person opened the app after quitting it (#949):
    /// opening the app means they want it running. Ends the quit and launches through the
    /// usual bounded relaunch, so a still-exiting daemon is ended first and the start rate
    /// limit still applies. Without a quit to end it is a no-op. A crash stop is *not*
    /// cleared: that decision belongs to a new console session, as today, so a tray ask
    /// cannot resurrect a daemon the crash limit stopped. A wake from sleep, a service
    /// restart and the start with Windows never call this, so a Quit still stays ended
    /// through all three, exactly as before.
    pub fn start_daemon_again(&mut self, now: Instant) -> Result<(), &'static str> {
        if self.service_stopped {
            return Err("the service is stopping");
        }
        if self.crash_stopped {
            return Err("the daemon stopped after too many crashes; it starts again at the next sign-in");
        }
        if !self.quitting {
            // It runs, or its start is already planned: after a crash, or once a session that
            // ended is settled. Those keep their own times.
            // Any client may ask this over and over: below the level the log keeps.
            tracing::debug!("nobody quit the daemon; the ask to start it changed nothing");
            return Ok(());
        }
        self.quitting = false;
        self.forget_quitting_daemon();
        tracing::info!("the app was opened after a quit; starting the daemon again");
        self.relaunch(now);
        Ok(())
    }

    /// Whether the person quit the daemon and it is gone. A client that connects then may ask for
    /// a start and nothing else (#949).
    pub fn quit_and_gone(&self) -> bool {
        self.quitting && self.child.is_none()
    }

    /// The PID of the daemon this service launched, while that process is running. `None` when
    /// no daemon is running, so the pipe server then admits any client in the console session.
    pub fn daemon_pid(&self) -> Option<u32> {
        self.child.as_ref().map(|c| c.id())
    }

    /// True while a daemon process is running and its heartbeat is fresh (#163).
    ///
    /// Connected means the daemon has beaten at least once in this launch and its last beat is
    /// inside [`HEARTBEAT_TIMEOUT`]. Before the first beat it is not connected: a daemon that is
    /// still starting up has said nothing, and the OpenRGB supervisor paints the boot color
    /// instead of leaving the lights dark. The 30 s grace belongs to the stale-kill decision, not
    /// to this.
    pub fn is_connected(&self, now: Instant) -> bool {
        if self.child.is_none() {
            return false;
        }
        let hb = self.heartbeat_clock();
        if !hb.first_beat_seen {
            return false;
        }
        hb.at.is_some_and(|at| now.saturating_duration_since(at) < HEARTBEAT_TIMEOUT)
    }

    /// Whether the restart limit has been reached and restarts have stopped.
    pub fn stopped(&self) -> bool {
        self.service_stopped || self.crash_stopped
    }

    /// A new console session (a logon) clears the crash stop and both budgets, so a crash stop
    /// does not strand the user until the service restarts (#6). It also ends a quit: the daemon
    /// that quit belonged to the session that is gone, and the new one gets a daemon of its own.
    fn on_new_session(&mut self, session: u32) {
        if self.crash_stopped {
            tracing::info!(
                session,
                "a new console session started; the daemon is started again"
            );
        }
        if self.quitting {
            tracing::info!(
                session,
                "a new console session started; the daemon that quit is replaced"
            );
            self.quitting = false;
            self.forget_quitting_daemon();
        }
        self.crash_stopped = false;
        self.heartbeat_clock().unmark_stopped();
        self.restarts.clear();
        self.session_ends = 0;
        self.budget_session = Some(session);
        self.hold = None;
        self.reset_start_limit();
    }

    /// The daemon that quit on purpose is on its way out, and the new session gets a daemon of
    /// its own. The old one is ended and waited for, the way a move does it, so the next daemon
    /// does not lose the API port to it. The quit is not a crash.
    fn forget_quitting_daemon(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        let pid = child.id();
        match child.try_wait() {
            // It is already gone: there is nothing to end.
            Ok(Some(_)) => {}
            // It is still running: end it, so the next daemon can bind the port. Its run
            // was already recorded by the quit notice.
            Ok(None) | Err(_) => {
                let _ = terminate_daemon(
                    child.as_mut(),
                    "the daemon quit and a new console session started",
                );
                wait_for_exit(child.as_mut(), pid);
            }
        }
        self.clear_heartbeat_clock();
    }

    /// Watches the console session for a new one. A logoff shows up as a session with no user in
    /// it; the logon after it as one with a user again. A different console id is a different
    /// session, but only once it has held for [`SESSION_SETTLE`] and has a user in it (#6). A
    /// logon in the same console session settles the same way: the token must be there for
    /// [`SESSION_SETTLE`] before it is a new session.
    /// Says whether a new console session was found.
    ///
    /// The first console session this supervisor sees is not a new one: it is the one the service
    /// started in.
    fn watch_for_new_session(&mut self, now: Instant) -> bool {
        let console = self.launcher.console_session();
        match (self.console, console) {
            (Some(seen), Some(current)) if seen != current => {
                // The console moved to another session. It is a new console session once it has
                // held for the settle time and has a user in it: a flip (1 -> 2 -> 1) and the
                // logon screen (a session with no token) must not clear the crash stop (#6).
                // The token of the session left behind says nothing about this one.
                self.pending_logon = None;
                if !self.launcher.session_alive(current) {
                    // The logon screen: no user in that session, so it is not a new one yet.
                    self.pending_console = None;
                    return false;
                }
                match self.pending_console {
                    Some((target, since)) if target == current => {
                        if now.saturating_duration_since(since) >= SESSION_SETTLE {
                            self.pending_console = None;
                            self.console = Some(current);
                            self.logged_off = false;
                            self.on_new_session(current);
                            true
                        } else {
                            false
                        }
                    }
                    _ => {
                        // The move starts now: it must hold for the settle time.
                        self.pending_console = Some((current, now));
                        false
                    }
                }
            }
            (Some(_), Some(current)) => {
                // The same session: its user comes and goes in it.
                self.pending_console = None;
                if !self.launcher.session_alive(current) {
                    // No user in the session: a logoff was seen.
                    self.logged_off = true;
                    self.pending_logon = None;
                    false
                } else if self.logged_off {
                    // The token is back. It must stay for `SESSION_SETTLE` before the logon
                    // counts as a new session (#6): a tick without a token is a query that
                    // failed, not a logoff, and must not clear the crash stop, the budgets or a
                    // quit. A token that goes away again starts the settle over.
                    match self.pending_logon {
                        Some(since) => {
                            if now.saturating_duration_since(since) >= SESSION_SETTLE {
                                self.pending_logon = None;
                                self.logged_off = false;
                                self.on_new_session(current);
                                true
                            } else {
                                false
                            }
                        }
                        None => {
                            // The settle starts now: the token must stay for the settle time.
                            self.pending_logon = Some(now);
                            false
                        }
                    }
                } else {
                    false
                }
            }
            (Some(_), None) => {
                // The console reports no session: unknown, not a move and not a logoff.
                self.pending_console = None;
                false
            }
            (None, Some(current)) => {
                self.console = Some(current);
                self.logged_off = !self.launcher.session_alive(current);
                false
            }
            (None, None) => false,
        }
    }

    /// One supervision pass per second.
    pub fn tick(&mut self, now: Instant) -> DaemonAction {
        if !self.started || self.service_stopped {
            return DaemonAction::None;
        }
        // A new console session (a logon) clears the crash stop and both budgets (#6), and ends a
        // quit. It is watched even while the supervisor is crash-stopped or quitting: neither
        // must strand the next user until the service restarts.
        if self.watch_for_new_session(now) && self.child.is_none() {
            // The daemon is started again in the new session.
            self.relaunch(now);
            return DaemonAction::None;
        }
        if self.quitting {
            // The daemon that quit is on its way out or gone: reap it once it has exited so
            // no dead pid is reported (#949). Starting it again stays the tray's ask or a
            // new console session's business, never this tick's.
            self.reap_exited_quitting_daemon();
            return DaemonAction::None;
        }
        if self.crash_stopped {
            return DaemonAction::None;
        }
        if let Some(child) = self.child.as_mut() {
            match child.try_wait() {
                Ok(Some(code)) => {
                    self.child = None;
                    // The budget belongs to the run that just ended: read it before the clock is
                    // cleared, or an exit after the first beat would read as a startup failure.
                    let beat = self.safe_beat();
                    self.clear_heartbeat_clock();
                    let was = self.child_session;
                    // Whether the session took it is settled before anything is recorded: a
                    // crash code during a logoff is a planned end and nothing else (#577).
                    let session_code = is_session_end_code(code);
                    let session_gone = !session_code && self.session_ended(was);
                    let cause = if session_code || session_gone { EndCause::SessionEnd } else { EndCause::Exited };
                    let v = self.record(cause, Some(code), beat);
                    if session_code {
                        return self.session_end(now, code, was);
                    }
                    if session_gone {
                        // Its session logged off or lost the console: the exit is not a crash.
                        tracing::info!(code, "the daemon ended with its session; starting one in the active session");
                        self.relaunch(now);
                        return DaemonAction::None;
                    }
                    return self.restart(now, v, &exited_reason(code));
                }
                Ok(None) => {}
                Err(e) => tracing::warn!(error = %e, "could not query the daemon process"),
            }
            if self.session_changed(now) {
                self.pending_move = None;
                if let Some(mut child) = self.child.take() {
                    let beat = self.safe_beat();
                    self.record(EndCause::ServiceKill, Some(1), beat);
                    let _ = terminate_daemon(child.as_mut(), "the active console session changed");
                    let pid = child.id();
                    wait_for_exit(child.as_mut(), pid);
                    self.clear_heartbeat_clock();
                }
                self.relaunch(now);
                return DaemonAction::None;
            }
            // A daemon that has not said it is up yet has the grace (#163); after its first beat
            // the 5 s budget applies again.
            let budget = self.beat_budget();
            let stale = self
                .last_heartbeat()
                .is_some_and(|hb| budget.expired(now.saturating_duration_since(hb)));
            if stale {
                if let Some(mut child) = self.child.take() {
                    let phase = if budget == BeatBudget::First { Beat::BeforeFirst } else { Beat::AfterFirst };
                    let v = self.record(EndCause::MissedHeartbeat, None, phase);
                    let _ = terminate_daemon(child.as_mut(), &budget.kill_reason());
                    let pid = child.id();
                    wait_for_exit(child.as_mut(), pid);
                    self.clear_heartbeat_clock();
                    return self.restart(now, v, &budget.crash_reason());
                }
            }
            return DaemonAction::None;
        }
        // A delayed relaunch (#577): nothing ran, so nothing is recorded while it waits.
        if let Some(at) = self.retry_at {
            if now >= at {
                self.launch(now);
            }
            return DaemonAction::None;
        }
        // No process: the relaunch is held after an exit that ended with the session (#6).
        if let Some(hold) = self.hold {
            let gone = hold
                .session
                .is_some_and(|s| !self.launcher.session_alive(s));
            let moved = self
                .launcher
                .console_session()
                .is_some_and(|c| Some(c) != hold.console);
            let timed_out = now.saturating_duration_since(hold.since) >= SESSION_END_HOLD;
            if !(gone || moved || timed_out) {
                // The session is on its way out: no daemon runs, and nothing is written black.
                return DaemonAction::None;
            }
            self.hold = None;
            tracing::info!("the session-end hold is over; starting the daemon again");
            self.relaunch(now);
            return DaemonAction::None;
        }
        // No process because no user was logged on: launch again, no crash counted (#6).
        if self.waiting_for_session {
            self.relaunch(now);
            return DaemonAction::None;
        }
        // No process: the last launch failed. That is a startup failure: it is reported and
        // spends a restart, and since no daemon ran it decides nothing about safe start.
        let v = self.record(EndCause::LaunchFailure, None, Beat::BeforeFirst);
        self.restart(now, v, "not running after a failed launch")
    }

    /// The daemon exited with a code that says its session ended. That is not a crash (#6): it
    /// counts against the session-end budget, and the relaunch is held until the session is
    /// gone, the console id changes, or the hold times out.
    fn session_end(&mut self, now: Instant, code: i32, was: Option<u32>) -> DaemonAction {
        let described = crate::process::describe_exit_code(code);
        let console = self.launcher.console_session();
        // The budget belongs to one console session: a new one starts a new budget. It is the
        // session that settled, not the id the console happens to report at this moment: an exit
        // while the console is flipping belongs to the session the daemon was running in (#6).
        let session = self.console.or(was);
        if session != self.budget_session {
            self.budget_session = session;
            self.session_ends = 0;
        }
        if self.session_ends >= SESSION_END_LIMIT {
            // The budget is used up: this exit counts as a crash again, so a daemon that keeps
            // ending with its session still trips the crash limit.
            tracing::warn!(
                code = %described,
                limit = SESSION_END_LIMIT,
                "the daemon ended with its session too often; counting it as a crash"
            );
            // The separate session-end budget is used up: from here these exits count as
            // crashes again, as they did before #577. The verdict still says Planned (#577
            // table); only the decision to stop restarting changes.
            return self.crashed(now, &exited_reason(code));
        }
        self.session_ends += 1;
        tracing::info!(code = %described, "the daemon ended with its session ({described}); not a crash");
        // The console settled on another session than the one the daemon ran in: that session is
        // over and the new one wants a daemon of its own. A hold would wait for a session that is
        // already gone, so the new user would sit without lights for the length of the hold
        // (#173).
        // The launch reads the live console, so start at once only while the live console is the
        // settled one; if it moved again in this tick, the hold below waits for it to settle.
        if let (Some(settled), Some(launched)) = (self.console, was) {
            if settled != launched && console == Some(settled) {
                tracing::info!(
                    daemon_session = launched,
                    console_session = settled,
                    "the console settled on another session; the daemon starts there at once"
                );
                self.relaunch(now);
                return DaemonAction::None;
            }
        }
        // The relaunch waits: the session is on its way out, and a daemon started into a dying
        // session ends with it again. While the hold is on, `daemon_pid()` is `None`, so the
        // pipe admits any client in the console session: the admission rule is unchanged, and
        // the pipe still wants a `Hello` first.
        self.hold = Some(SessionHold {
            since: now,
            session: was,
            console,
        });
        DaemonAction::None
    }

    fn crashed(&mut self, now: Instant, reason: &str) -> DaemonAction {
        let window = Duration::from_secs(DAEMON_RESTART_WINDOW_S);
        while let Some(front) = self.restarts.front() {
            if now.saturating_duration_since(*front) >= window {
                self.restarts.pop_front();
            } else {
                break;
            }
        }
        if self.restarts.len() as u32 >= DAEMON_RESTART_LIMIT {
            self.crash_stopped = true;
            self.heartbeat_clock().mark_stopped();
            tracing::error!(
                reason,
                limit = DAEMON_RESTART_LIMIT,
                window_s = DAEMON_RESTART_WINDOW_S,
                "daemon crashed too often; writing black through OpenRGB and stopping restarts"
            );
            return DaemonAction::WriteBlack;
        }
        self.restarts.push_back(now);
        tracing::warn!(reason, restart = self.restarts.len(), "daemon crashed; restarting it");
        self.relaunch(now);
        DaemonAction::None
    }
}

#[cfg(windows)]
pub use windows_launcher::{launch_as_console_user, WtsLauncher};

#[cfg(windows)]
mod windows_launcher {
    use super::{RunningDaemon, SessionLauncher, NO_USER_ENVIRONMENT};
    use crate::process::ChildProcess;
    use std::ffi::c_void;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use windows_sys::Win32::Foundation::{CloseHandle, FALSE, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    use windows_sys::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
    use windows_sys::Win32::System::RemoteDesktop::{WTSGetActiveConsoleSessionId, WTSQueryUserToken};
    use windows_sys::Win32::System::Threading::{
        CreateProcessAsUserW, GetExitCodeProcess, OpenProcess, QueryFullProcessImageNameW, TerminateProcess,
        WaitForSingleObject, CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, STARTUPINFOW,
    };

    /// Starts the daemon in the active console session with the user's token
    /// (`WTSQueryUserToken` then `CreateProcessAsUserW`). Runs only as the service.
    pub struct WtsLauncher;

    impl SessionLauncher for WtsLauncher {
        fn console_session(&mut self) -> Option<u32> {
            // SAFETY: a plain query with no arguments.
            let session = unsafe { WTSGetActiveConsoleSessionId() };
            (session != u32::MAX).then_some(session)
        }

        fn session_alive(&mut self, session: u32) -> bool {
            // SAFETY: a plain query; the token handle, when there is one, is closed here.
            unsafe {
                let mut token: HANDLE = std::ptr::null_mut();
                if WTSQueryUserToken(session, &mut token) != 0 {
                    CloseHandle(token);
                    return true;
                }
                // ERROR_NO_TOKEN (1008): nobody is logged on in that session any more. Any other
                // error is unknown, which counts as alive.
                io::Error::last_os_error().raw_os_error() != Some(1008)
            }
        }

        fn running_daemons(&mut self) -> Vec<RunningDaemon> {
            let mut found = Vec::new();
            // SAFETY: the snapshot handle is closed on every path; each process handle is either
            // handed to a `WinChild` (which closes it) or closed here.
            unsafe {
                let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
                if snapshot == INVALID_HANDLE_VALUE {
                    return found;
                }
                let mut entry: PROCESSENTRY32W = std::mem::zeroed();
                entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
                let mut more = Process32FirstW(snapshot, &mut entry) != 0;
                while more {
                    let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
                    let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                    if name.eq_ignore_ascii_case("canvas-rgbd.exe") {
                        let pid = entry.th32ProcessID;
                        let process = OpenProcess(
                            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | SYNCHRONIZE,
                            FALSE,
                            pid,
                        );
                        if !process.is_null() {
                            let mut buf = [0u16; 1024];
                            let mut size = buf.len() as u32;
                            let mut session = 0u32;
                            if QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut size) != 0
                                && ProcessIdToSessionId(pid, &mut session) != 0
                            {
                                found.push(RunningDaemon {
                                    image: PathBuf::from(String::from_utf16_lossy(&buf[..size as usize])),
                                    session,
                                    process: Box::new(WinChild { process, pid }),
                                });
                            } else {
                                CloseHandle(process);
                            }
                        }
                    }
                    more = Process32NextW(snapshot, &mut entry) != 0;
                }
                CloseHandle(snapshot);
            }
            found
        }

        fn launch(&mut self, exe: &Path) -> io::Result<Box<dyn ChildProcess>> {
            launch_as_console_user(&format!("\"{}\"", exe.display()), exe.parent())
        }
    }

    /// Starts `command_line` (the exe, quoted, then its arguments) in the active console session with
    /// the logged-on user's own token: `WTSQueryUserToken` then `CreateProcessAsUserW`, non-elevated,
    /// never the service's. The daemon launch uses it, and so do the update steps that must run as
    /// the user (#43). `dir` is the working directory. An error of kind [`io::ErrorKind::NotConnected`]
    /// means no user is logged on in the console session. A failed `CreateEnvironmentBlock` is an
    /// error of kind [`NO_USER_ENVIRONMENT`] and nothing starts (#948): without the block the
    /// child would inherit the service's own environment and look for the person's settings under
    /// SYSTEM's profile.
    pub fn launch_as_console_user(command_line: &str, dir: Option<&Path>) -> io::Result<Box<dyn ChildProcess>> {
        // SAFETY: each Win32 call gets pointers into buffers that live until the call returns,
        // and every handle is closed on every path.
        unsafe {
            let session = WTSGetActiveConsoleSessionId();
            if session == u32::MAX {
                return Err(io::Error::new(io::ErrorKind::NotConnected, "no active console session"));
            }
            let mut token: HANDLE = std::ptr::null_mut();
            if WTSQueryUserToken(session, &mut token) == 0 {
                let error = io::Error::last_os_error();
                // ERROR_NO_TOKEN (1008): the console session has no logged-on user yet.
                if error.raw_os_error() == Some(1008) {
                    return Err(io::Error::new(io::ErrorKind::NotConnected, error));
                }
                return Err(error);
            }
            let mut env: *mut c_void = std::ptr::null_mut();
            if CreateEnvironmentBlock(&mut env, token, FALSE) == 0 {
                let error = io::Error::last_os_error();
                CloseHandle(token);
                return Err(io::Error::new(NO_USER_ENVIRONMENT, format!("cannot build the user's environment block: {error}")));
            }
            let mut command: Vec<u16> = command_line.encode_utf16().chain(Some(0)).collect();
            let mut desktop: Vec<u16> = "winsta0\\default".encode_utf16().chain(Some(0)).collect();
            let dir: Vec<u16> = dir
                .map(|p| p.as_os_str().encode_wide().chain(Some(0)).collect())
                .unwrap_or_else(|| vec![0]);
            let mut startup: STARTUPINFOW = std::mem::zeroed();
            startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
            startup.lpDesktop = desktop.as_mut_ptr();
            let mut info: PROCESS_INFORMATION = std::mem::zeroed();
            // token: the logged-on user's own (WTSQueryUserToken above), non-elevated; never the service's.
            let created = CreateProcessAsUserW(
                token,
                std::ptr::null(),
                command.as_mut_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                FALSE,
                // A release canvas-rgbd is a windows-subsystem program (#6), so no launcher gives it
                // a console; CREATE_NO_WINDOW keeps a debug build from putting a terminal window on
                // the owner's desktop, where closing that window would end the daemon.
                CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW,
                env,
                dir.as_ptr(),
                &startup,
                &mut info,
            );
            let error = io::Error::last_os_error();
            DestroyEnvironmentBlock(env);
            CloseHandle(token);
            if created == 0 {
                return Err(error);
            }
            CloseHandle(info.hThread);
            Ok(Box::new(WinChild { process: info.hProcess, pid: info.dwProcessId }))
        }
    }

    struct WinChild {
        process: HANDLE,
        pid: u32,
    }

    // SAFETY: the process handle is only used by the supervising thread that owns this child.
    unsafe impl Send for WinChild {}

    impl ChildProcess for WinChild {
        fn try_wait(&mut self) -> io::Result<Option<i32>> {
            // SAFETY: `process` is a process handle opened by CreateProcessAsUserW and not yet closed.
            unsafe {
                match WaitForSingleObject(self.process, 0) {
                    WAIT_OBJECT_0 => {
                        let mut code: u32 = 0;
                        if GetExitCodeProcess(self.process, &mut code) == 0 {
                            return Err(io::Error::last_os_error());
                        }
                        Ok(Some(code as i32))
                    }
                    0x102 => Ok(None),
                    _ => Err(io::Error::last_os_error()),
                }
            }
        }

        fn kill(&mut self) -> io::Result<()> {
            // SAFETY: as above; exit code 1 is the supervisor's kill code.
            if unsafe { TerminateProcess(self.process, 1) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }

        fn id(&self) -> u32 {
            self.pid
        }
    }

    impl Drop for WinChild {
        fn drop(&mut self) {
            // SAFETY: closes the process handle exactly once.
            unsafe { CloseHandle(self.process) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fakes::{FakeLauncher, FakeProcesses};

    fn supervisor() -> (DaemonSupervisor, FakeProcesses) {
        let processes = FakeProcesses::new();
        let sup = DaemonSupervisor::new(
            PathBuf::from(r"C:\svc\canvas-rgbd.exe"),
            Box::new(FakeLauncher(processes.clone())),
        );
        (sup, processes)
    }

    #[test]
    fn stopping_the_service_ends_its_daemon_and_never_restarts_it() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        assert!(sup.daemon_pid().is_some());
        sup.stop();
        assert_eq!(sup.daemon_pid(), None);
        assert!(sup.stopped());
        assert_eq!(sup.tick(t0 + Duration::from_secs(10)), DaemonAction::None);
        assert_eq!(processes.spawns().len(), 1);
    }

    /// Ticks once a second for `secs`, ending the running daemon with `exit` (if any) before
    /// each tick, and answers how many daemons were started in all.
    fn spawns_over(
        sup: &mut DaemonSupervisor,
        processes: &FakeProcesses,
        t0: Instant,
        secs: u64,
        exit: Option<i32>,
    ) -> usize {
        for s in 1..=secs {
            let now = t0 + Duration::from_secs(s);
            match exit {
                Some(code) if sup.daemon_pid().is_some() => processes.exit_last_with(code),
                _ => sup.on_heartbeat(now),
            }
            sup.tick(now);
        }
        processes.spawns().len()
    }

    #[test]
    fn r1_crashes_startup_failures_and_failed_launches_stay_bounded() {
        // A crash code, and an exit 1 before the first beat (a startup failure).
        for code in [0xC000_0005u32 as i32, 1] {
            let (mut sup, processes) = supervisor();
            let t0 = Instant::now();
            sup.start(t0);
            assert_eq!(spawns_over(&mut sup, &processes, t0, 600, Some(code)), 4, "code {code:#x}");
            assert!(sup.stopped());
        }
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.fail_spawns(1000);
        sup.start(t0);
        assert_eq!(spawns_over(&mut sup, &processes, t0, 600, None), 0);
        assert!(sup.stopped(), "a launch that keeps failing reaches the crash stop");
    }

    /// The liveness query for the daemon's session keeps failing while launches work: every tick
    /// finds that session gone, with no settle time in between.
    #[test]
    fn r1_a_session_that_keeps_ending_does_not_launch_every_second() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        processes.report_dead(1);
        let started = spawns_over(&mut sup, &processes, t0, 120, None);
        assert!(started <= 15, "{started} daemons started in 120 s");
        assert!(started >= 5, "the burst is still allowed: {started}");
    }

    #[test]
    fn r1_a_failed_launch_counts_toward_the_start_limit() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.fail_spawns(3);
        sup.start(t0);
        // Three failed launches, then the fourth attempt makes a daemon.
        assert_eq!(spawns_over(&mut sup, &processes, t0, 3, None), 1);
        // Two clean exits, a second apart: attempt five is allowed, the sixth waits.
        for s in 4..=5 {
            processes.exit_last_with(0);
            sup.tick(t0 + Duration::from_secs(s));
        }
        assert_eq!(processes.spawns().len(), 2, "five attempts in 10 s, failed ones included");
    }

    #[test]
    fn r2_repeated_unknown_exits_after_the_first_beat_crash_stop() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        let mut action = DaemonAction::None;
        for s in 1..=4 {
            let now = t0 + Duration::from_secs(s * 20);
            sup.on_heartbeat(now);
            processes.exit_last_with(2);
            action = sup.tick(now);
        }
        assert_eq!(action, DaemonAction::WriteBlack);
        assert!(sup.stopped());
        assert_eq!(processes.spawns().len(), 4);
    }

    #[test]
    fn a_crash_restarts_the_daemon_three_times_then_stops() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        let mut now = t0;
        for expected_stop in [false, false, false, true] {
            processes.exit_last();
            now += Duration::from_secs(10);
            let action = sup.tick(now);
            assert_eq!(sup.stopped(), expected_stop);
            if expected_stop {
                assert_eq!(action, DaemonAction::WriteBlack);
            }
        }
        // First launch plus three restarts; after the limit no fourth restart.
        assert_eq!(processes.spawns().len(), 4);
        // Once stopped, further ticks do nothing.
        assert_eq!(sup.tick(now + Duration::from_secs(10)), DaemonAction::None);
        assert_eq!(processes.spawns().len(), 4);
    }

    #[test]
    fn the_window_forgets_old_crashes() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        let mut now = t0;
        for _ in 0..3 {
            processes.exit_last();
            now += Duration::from_secs(10);
            sup.tick(now);
        }
        // Six minutes later the three old crashes have aged out of the 5 min window.
        now += Duration::from_secs(360);
        processes.exit_last();
        sup.tick(now);
        assert!(!sup.stopped());
        assert_eq!(processes.spawns().len(), 5);
    }

    #[test]
    fn missed_heartbeats_for_five_seconds_are_a_crash() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        sup.on_heartbeat(t0 + Duration::from_secs(1));
        assert_eq!(sup.tick(t0 + Duration::from_secs(5)), DaemonAction::None);
        // 5 s after the last heartbeat, with the process still alive, is a crash.
        sup.tick(t0 + Duration::from_secs(6));
        assert_eq!(processes.spawns().len(), 2);
    }

    /// A daemon that was just launched has 30 s to send its first heartbeat (#163): a slow start
    /// (a busy logon, a cold disk) is not a crash.
    #[test]
    fn a_first_beat_at_6s_after_launch_is_not_a_crash() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        let pid = sup.daemon_pid().expect("a daemon is running");
        // Six seconds without a beat: the grace holds.
        let mut now = t0;
        for _ in 0..6 {
            now += Duration::from_secs(1);
            assert_eq!(sup.tick(now), DaemonAction::None);
            assert_eq!(
                processes.spawns().len(),
                1,
                "the daemon was killed inside the grace"
            );
            assert_eq!(
                sup.daemon_pid(),
                Some(pid),
                "the daemon was killed inside the grace"
            );
        }
        // The first beat arrives, and the daemon keeps running.
        sup.on_heartbeat(now);
        assert_eq!(sup.tick(now + Duration::from_secs(1)), DaemonAction::None);
        assert_eq!(
            processes.spawns().len(),
            1,
            "the daemon was killed after its first beat"
        );
    }

    /// The same, close to the end of the grace (#163).
    #[test]
    fn a_first_beat_at_29s_after_launch_is_not_a_crash() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        let pid = sup.daemon_pid().expect("a daemon is running");
        // 29 s without a beat: the grace still holds.
        let mut now = t0;
        for _ in 0..29 {
            now += Duration::from_secs(1);
            assert_eq!(sup.tick(now), DaemonAction::None);
            assert_eq!(
                processes.spawns().len(),
                1,
                "the daemon was killed inside the grace"
            );
            assert_eq!(
                sup.daemon_pid(),
                Some(pid),
                "the daemon was killed inside the grace"
            );
        }
        // The first beat arrives, and the daemon keeps running.
        sup.on_heartbeat(now);
        assert_eq!(sup.tick(now + Duration::from_secs(1)), DaemonAction::None);
        assert_eq!(
            processes.spawns().len(),
            1,
            "the daemon was killed after its first beat"
        );
    }

    /// A daemon that never says it is up is killed when the grace is over, and that counts as a
    /// crash like any other (#163).
    #[test]
    fn a_missing_first_beat_after_30s_is_a_crash() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        let pid = sup.daemon_pid().expect("a daemon is running");
        // 30 s: the grace is still open.
        let mut now = t0 + Duration::from_secs(30);
        assert_eq!(sup.tick(now), DaemonAction::None);
        assert_eq!(
            processes.spawns().len(),
            1,
            "the daemon was killed inside the grace"
        );
        assert_eq!(
            sup.daemon_pid(),
            Some(pid),
            "the daemon was killed inside the grace"
        );
        // The grace is over: the daemon is killed, and the miss counts as a crash.
        now += Duration::from_secs(1);
        let text = logged(|| {
            sup.tick(now);
        });
        assert!(
            announces_kill(&text, pid, "it missed its first heartbeat for 30 s"),
            "{text}"
        );
        assert!(
            text.contains("daemon crashed"),
            "the miss did not count as a crash: {text}"
        );
        assert_eq!(processes.spawns().len(), 2, "the daemon was not restarted");
    }

    /// Four daemons that never say they are up trip the crash limit (#163): the grace changes
    /// when the kill happens, not how it is counted.
    #[test]
    fn four_missing_first_beats_stop_the_supervisor() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        let mut now = t0;
        let mut action = DaemonAction::None;
        for round in 1..=DAEMON_RESTART_LIMIT as usize + 1 {
            // 31 s without a first beat: the grace ends and the daemon is killed.
            for _ in 0..31 {
                now += Duration::from_secs(1);
                action = sup.tick(now);
            }
            if round <= DAEMON_RESTART_LIMIT as usize {
                assert_eq!(action, DaemonAction::None, "round {round}");
                assert_eq!(processes.spawns().len(), round + 1, "round {round}");
            }
        }
        assert_eq!(action, DaemonAction::WriteBlack);
        assert!(sup.stopped());
        assert_eq!(
            processes.spawns().len(),
            DAEMON_RESTART_LIMIT as usize + 1,
            "the daemon was started again after the crash stop"
        );
    }

    /// The grace is for the first beat only: after it the 5 s budget applies again (#163).
    #[test]
    fn after_the_first_beat_the_5s_budget_applies_again() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        let pid = sup.daemon_pid().expect("a daemon is running");
        // Six seconds without a beat: the grace holds.
        let mut now = t0;
        for _ in 0..6 {
            now += Duration::from_secs(1);
            assert_eq!(sup.tick(now), DaemonAction::None);
        }
        assert_eq!(processes.spawns().len(), 1);
        // The first beat.
        sup.on_heartbeat(now);
        // Four seconds later the daemon is still fresh.
        assert_eq!(sup.tick(now + Duration::from_secs(4)), DaemonAction::None);
        assert_eq!(
            sup.daemon_pid(),
            Some(pid),
            "the daemon was killed inside the 5 s budget"
        );
        assert_eq!(processes.spawns().len(), 1);
        // Five seconds after the beat the short budget is over.
        assert_eq!(sup.tick(now + Duration::from_secs(5)), DaemonAction::None);
        assert_eq!(
            processes.spawns().len(),
            2,
            "the 5 s budget did not apply after the first beat"
        );
    }

    /// Connected means the daemon has beaten at least once in this launch and its last beat is
    /// inside the 5 s budget (#163). The 30 s grace belongs to the stale-kill decision, not to
    /// this: a daemon that has not said it is up yet is not connected, so the OpenRGB supervisor
    /// paints the boot color while it starts.
    #[test]
    fn is_connected_means_the_daemon_has_beaten_and_its_beat_is_fresh() {
        let (mut sup, _processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        // No beat yet: the daemon has said nothing, so it is not connected.
        assert!(!sup.is_connected(t0), "a daemon that has not beaten is not connected");
        assert!(
            !sup.is_connected(t0 + Duration::from_secs(10)),
            "the grace made a daemon that has not beaten connected"
        );
        assert!(
            !sup.is_connected(t0 + Duration::from_secs(29)),
            "the grace made a daemon that has not beaten connected"
        );
        // The first beat.
        sup.on_heartbeat(t0 + Duration::from_secs(10));
        // The 5 s budget applies from then on.
        assert!(sup.is_connected(t0 + Duration::from_secs(14)));
        assert!(
            !sup.is_connected(t0 + Duration::from_secs(15)),
            "the 5 s budget did not apply after the first beat"
        );
        assert!(!sup.is_connected(t0 + Duration::from_secs(16)));
    }

    /// A resume is not a heartbeat (#163): it refreshes the clock without claiming the daemon has
    /// beaten, and the grace the daemon is on is counted from the wake.
    #[test]
    fn a_resume_is_not_a_first_heartbeat() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        let pid = sup.daemon_pid().expect("a daemon is running");
        // The machine slept and woke: the service refreshes the daemon's clock.
        let text = logged(|| sup.refresh_heartbeat(t0 + Duration::from_secs(10)));
        assert!(
            !text.contains("first heartbeat arrived"),
            "the resume logged a first-heartbeat measurement: {text}"
        );
        assert!(
            !sup.is_connected(t0 + Duration::from_secs(10)),
            "the resume claimed the daemon has beaten"
        );
        // The grace is counted from the wake, so the daemon survives the deadline it had at launch.
        assert_eq!(sup.tick(t0 + Duration::from_secs(31)), DaemonAction::None);
        assert_eq!(sup.daemon_pid(), Some(pid), "the daemon was killed after the resume");
        assert_eq!(processes.spawns().len(), 1);
        // The grace that counts from the wake runs out 30 s later.
        assert_eq!(sup.tick(t0 + Duration::from_secs(41)), DaemonAction::None);
        assert_eq!(
            processes.spawns().len(),
            2,
            "the grace counted from the wake did not run out"
        );
    }

    /// The first real beat after a resume is measured once, from the launch (#163).
    #[test]
    fn the_first_beat_after_a_resume_is_measured_once() {
        let (mut sup, _processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        sup.refresh_heartbeat(t0 + Duration::from_secs(10));
        let text = logged(|| sup.on_heartbeat(t0 + Duration::from_secs(12)));
        assert!(
            text.contains("the daemon's first heartbeat arrived 12000 ms after launch"),
            "{text}"
        );
        // The next beat says nothing more: the line is logged once.
        let text = logged(|| sup.on_heartbeat(t0 + Duration::from_secs(13)));
        assert!(!text.contains("first heartbeat arrived"), "{text}");
    }

    /// The first heartbeat is measured and logged once per launch (#163): the line says how
    /// long the daemon took to say it is up.
    #[test]
    fn the_first_heartbeat_is_measured_and_logged_once_per_launch() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        let pid = sup.daemon_pid().expect("a daemon is running");
        // The daemon's beat over the pipe: the path the daemon really uses.
        let text = logged(|| {
            let mut hb = sup.heartbeat_clock();
            assert_eq!(hb.stamp(pid, t0 + Duration::from_secs(3)), Stamp::Stamped);
        });
        assert!(
            text.contains("the daemon's first heartbeat arrived 3000 ms after launch"),
            "{text}"
        );
        assert!(
            text.contains(&format!("pid={pid}")),
            "the line names the daemon: {text}"
        );
        // The next beat says nothing more: the line is logged once.
        let text = logged(|| {
            let mut hb = sup.heartbeat_clock();
            assert_eq!(hb.stamp(pid, t0 + Duration::from_secs(4)), Stamp::Stamped);
        });
        assert!(!text.contains("first heartbeat arrived"), "{text}");
        // A new daemon measures its own first heartbeat.
        processes.exit_last();
        let now = t0 + Duration::from_secs(10);
        logged(|| {
            sup.tick(now);
        });
        let pid = sup.daemon_pid().expect("the daemon started again");
        let text = logged(|| {
            let mut hb = sup.heartbeat_clock();
            assert_eq!(hb.stamp(pid, now + Duration::from_secs(2)), Stamp::Stamped);
        });
        assert!(
            text.contains("the daemon's first heartbeat arrived 2000 ms after launch"),
            "{text}"
        );
    }

    #[test]
    fn a_daemon_that_announced_quitting_is_not_restarted() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        sup.on_quitting();
        processes.exit_last();
        assert_eq!(sup.tick(t0 + Duration::from_secs(1)), DaemonAction::None);
        assert_eq!(processes.spawns().len(), 1);
    }

    /// After a quit the exited daemon is reaped on the next tick (#949): the supervisor no
    /// longer reports the dead pid as its daemon, so the pipe has no launched daemon and a
    /// console client (the tray, reopened) is admitted to ask for a fresh start.
    #[test]
    fn an_exited_quitting_daemon_is_reaped_by_the_next_tick() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        assert!(sup.daemon_pid().is_some());
        sup.on_quitting();
        processes.exit_last();
        assert_eq!(sup.tick(t0 + Duration::from_secs(1)), DaemonAction::None);
        assert_eq!(sup.daemon_pid(), None, "the dead pid is still reported as the daemon");
        assert_eq!(processes.spawns().len(), 1, "reaping a quit starts nothing");
    }

    /// The person opens the app after quitting it: the ask starts the daemon again (#949),
    /// and the new daemon is supervised normally — a crash of it restarts it, so the quit
    /// really ended.
    #[test]
    fn an_ask_after_a_quit_starts_the_daemon_again_and_supervises_it() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        sup.on_quitting();
        processes.exit_last();
        let now = t0 + Duration::from_secs(1);
        assert_eq!(sup.tick(now), DaemonAction::None);
        assert_eq!(sup.daemon_pid(), None);
        let text = logged(|| {
            sup.start_daemon_again(now).expect("the ask is accepted");
        });
        assert!(text.contains("starting the daemon again"), "{text}");
        assert_eq!(processes.spawns().len(), 2, "the ask did not start a daemon");
        assert!(sup.daemon_pid().is_some());
        // Supervised normally: a crash of the new daemon restarts it.
        processes.exit_last_with(5);
        assert_eq!(sup.tick(now + Duration::from_secs(1)), DaemonAction::None);
        assert_eq!(processes.spawns().len(), 3, "a crash after the ask was not restarted");
    }

    /// The ask while the daemon runs changes nothing (#949): opening the app while it runs
    /// is the ordinary path and must not spawn a second daemon.
    #[test]
    fn an_ask_while_the_daemon_runs_starts_nothing() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        sup.start_daemon_again(t0).expect("the ask is accepted");
        assert_eq!(processes.spawns().len(), 1);
        assert!(sup.daemon_pid().is_some());
    }

    /// The ask while a start is already waiting its turn changes nothing (#949): opening the app
    /// must not push that start further out.
    #[test]
    fn an_ask_during_a_start_wait_does_not_delay_the_start() {
        let (mut sup, processes) = supervisor();
        let mut now = Instant::now();
        sup.start(now);
        // Quit and opened until the start has to wait.
        for _ in 0..START_BURST {
            sup.on_quitting();
            processes.exit_last_with(0);
            now += Duration::from_secs(1);
            sup.start_daemon_again(now).expect("the ask is accepted");
        }
        assert!(sup.retry_at.is_some(), "the start did not have to wait");
        now += Duration::from_millis(500);
        let (planned, level, spawned) = (sup.retry_at, sup.backoff_level, processes.spawns().len());
        sup.start_daemon_again(now).expect("the ask is accepted");
        assert_eq!((sup.retry_at, sup.backoff_level), (planned, level), "the ask moved the planned start");
        assert_eq!(processes.spawns().len(), spawned);
    }

    /// The ask does not clear a crash stop (#949): the daemon that crashed too often stays
    /// stopped until a new console session, as today. The tray opening must not resurrect it.
    #[test]
    fn an_ask_does_not_clear_a_crash_stop() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.fail_spawns(100);
        sup.start(t0);
        let mut now = t0;
        for _ in 0..4 {
            now += Duration::from_secs(1);
            sup.tick(now);
        }
        assert!(sup.stopped(), "the crash limit stopped the supervisor");
        let refused = sup.start_daemon_again(now).expect_err("the ask must be refused");
        assert!(refused.contains("too many crashes"), "{refused}");
        assert!(processes.spawns().is_empty(), "the refused ask started something");
    }

    #[test]
    fn a_failed_launch_counts_against_the_limit() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.fail_spawns(100);
        sup.start(t0);
        assert!(!sup.is_connected(t0));
        let mut now = t0;
        let mut action = DaemonAction::None;
        for _ in 0..4 {
            now += Duration::from_secs(1);
            action = sup.tick(now);
        }
        assert_eq!(action, DaemonAction::WriteBlack);
        assert!(sup.stopped());
    }

    #[test]
    fn no_user_session_yet_is_waiting_not_a_crash_and_the_daemon_starts_at_logon() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_no_session(true);
        let text = logged(|| sup.start(t0));
        assert!(text.contains("waiting for a session"), "{text}");
        // Far more ticks than DAEMON_RESTART_LIMIT: none counts, none stops the supervisor.
        let mut now = t0;
        let mut ticks_text = String::new();
        for _ in 0..(DAEMON_RESTART_LIMIT + 10) {
            now += Duration::from_secs(1);
            ticks_text.push_str(&logged(|| assert_eq!(sup.tick(now), DaemonAction::None)));
        }
        assert!(!sup.stopped(), "waiting for a session never stops restarts");
        assert!(!ticks_text.contains("waiting for a session"), "the wait is logged once: {ticks_text}");
        assert!(processes.spawns().is_empty());
        // A user logs on: the next tick starts the daemon.
        processes.set_no_session(false);
        now += Duration::from_secs(1);
        sup.tick(now);
        assert_eq!(processes.spawns().len(), 1);
        assert!(sup.daemon_pid().is_some());
        // And a real crash afterwards still counts.
        processes.exit_last();
        now += Duration::from_secs(1);
        sup.tick(now);
        assert_eq!(processes.spawns().len(), 2);
    }

    /// Ticks once a second for `secs` seconds from `from`; returns the time reached.
    fn run_ticks(sup: &mut DaemonSupervisor, from: Instant, secs: u64) -> Instant {
        let mut now = from;
        for _ in 0..secs {
            now += Duration::from_secs(1);
            sup.on_heartbeat(now);
            assert_eq!(sup.tick(now), DaemonAction::None);
            assert!(!sup.stopped());
        }
        now
    }

    #[test]
    fn a_console_session_change_moves_the_daemon_once_it_has_settled() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        processes.set_console(2);
        // Inside the settle time nothing moves.
        let now = run_ticks(&mut sup, t0, 3);
        assert_eq!(processes.spawns().len(), 1);
        let text = logged(|| {
            let _ = run_ticks(&mut sup, now, 2);
        });
        assert!(text.contains("the active console session changed"), "{text}");
        assert_eq!(processes.spawns().len(), 2);
        // Moves are not crashes: six more, far past the restart limit.
        let mut now = now + Duration::from_secs(2);
        for session in [1, 2, 1, 2, 1, 2] {
            processes.set_console(session);
            now = run_ticks(&mut sup, now, 5);
        }
        assert_eq!(processes.spawns().len(), 8);
        assert!(!sup.stopped());
    }

    /// "Switch user": the logon screen takes the console (a session with no user). The daemon of
    /// the user who is still logged on keeps running; it moves once someone logs on there.
    #[test]
    fn a_console_on_the_logon_screen_does_not_take_the_daemon_away() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        let pid = sup.daemon_pid().expect("the daemon runs in session 1");
        processes.log_off(2);
        processes.set_console(2);
        let now = run_ticks(&mut sup, t0, 10);
        assert_eq!(sup.daemon_pid(), Some(pid), "the healthy daemon of session 1 is not killed");
        assert_eq!(processes.spawns().len(), 1);
        processes.log_on(2);
        let _ = run_ticks(&mut sup, now, 5);
        assert_eq!(processes.spawns().len(), 2, "a user logged on in session 2: the daemon moves");
        assert!(!sup.stopped());
    }

    /// "Switch user" then a real crash: the logon screen (session 2, no user) holds the console
    /// while the daemon of session 1 exits with a crash code. That is a crash of session 1's
    /// daemon, not a planned end of it: it is counted as a crash, nothing is started in the
    /// logon screen's session (a daemon there could never heartbeat through the pipe), and the
    /// first tick after that user is back at the console starts one in their session (#948).
    #[test]
    fn a_crash_behind_the_logon_screen_counts_as_a_crash_and_waits_for_a_user() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        assert_eq!(processes.spawns().len(), 1);
        processes.log_off(2);
        processes.set_console(2);
        processes.exit_last_with(STATUS_ACCESS_VIOLATION);
        let text = logged(|| { sup.tick(t0 + Duration::from_secs(20)); });
        assert!(text.contains("daemon crashed; restarting it"), "not counted as a crash: {text}");
        assert!(!text.contains("ended with its session"), "recorded as a session end: {text}");
        assert_eq!(processes.spawns().len(), 1, "no process is started in the logon screen's session");
        assert_eq!(sup.daemon_pid(), None);
        assert!(sup.waiting_for_session);
        let _ = run_ticks(&mut sup, t0 + Duration::from_secs(20), 5);
        assert_eq!(processes.spawns().len(), 1, "still waiting while the logon screen holds the console");
        processes.set_console(1);
        sup.tick(t0 + Duration::from_secs(26));
        assert_eq!(processes.spawns().len(), 2, "the first tick after the user returns starts the daemon");
        assert!(sup.daemon_pid().is_some());
        assert_eq!(sup.child_session, Some(1), "started in the returning user's session");
        assert!(!sup.stopped());
    }

    /// While Windows cannot prepare the user's environment, the daemon is not started, no crash is
    /// counted however long it takes, one line says why, and it starts as soon as it can (#948).
    #[test]
    fn a_launch_without_the_users_environment_waits_and_spends_no_restart() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.refuse_environment(true);
        let mut now = t0;
        let text = logged(|| {
            sup.start(t0);
            now = run_ticks(&mut sup, t0, 30);
        });
        assert!(processes.spawns().is_empty());
        assert!(!sup.stopped(), "the wait is not a crash");
        assert_eq!(text.matches("cannot prepare the user's environment").count(), 1, "{text}");
        processes.refuse_environment(false);
        sup.tick(now + Duration::from_secs(1));
        assert_eq!(processes.spawns().len(), 1);
        assert!(sup.daemon_pid().is_some());
    }

    /// Such crashes spend the crash limit like any other: four of them behind the logon screen
    /// trip it, each one waiting for a user instead of starting a daemon there (#948).
    #[test]
    fn crashes_behind_the_logon_screen_still_trip_the_crash_limit() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        let mut now = t0;
        let mut action = DaemonAction::None;
        for crash in 1..=4 {
            processes.log_off(2);
            processes.set_console(2);
            processes.exit_last_with(STATUS_ACCESS_VIOLATION);
            now += Duration::from_secs(20);
            let text = logged(|| action = sup.tick(now));
            assert!(
                text.contains("daemon crashed; restarting it") || text.contains("daemon crashed too often"),
                "crash {crash} not counted as a crash: {text}"
            );
            assert_eq!(processes.spawns().len(), crash, "crash {crash} started a daemon behind the logon screen");
            assert_eq!(sup.stopped(), crash == 4, "crash {crash}");
            if crash == 4 {
                assert_eq!(action, DaemonAction::WriteBlack, "the crash limit still works");
            } else {
                // The user comes back so the next crash has a daemon to take.
                processes.set_console(1);
                now += Duration::from_secs(1);
                sup.tick(now);
                assert!(sup.daemon_pid().is_some(), "crash {crash}: no daemon after the user returned");
            }
        }
        assert_eq!(processes.spawns().len(), 4, "first launch plus three restarts");
    }

    /// Another user signing in while the supervisor waits behind the logon screen gets the
    /// daemon: their session holds the console, so the waiting launch starts there (#948).
    #[test]
    fn another_user_signing_in_while_the_supervisor_waits_gets_the_daemon() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        processes.log_off(2);
        processes.set_console(2);
        processes.exit_last_with(STATUS_ACCESS_VIOLATION);
        sup.tick(t0 + Duration::from_secs(20));
        assert_eq!(processes.spawns().len(), 1, "waiting behind the logon screen");
        processes.log_on(2);
        sup.tick(t0 + Duration::from_secs(21));
        assert_eq!(processes.spawns().len(), 2, "the signing-in user gets a daemon");
        assert!(sup.daemon_pid().is_some());
        assert_eq!(sup.child_session, Some(2), "started in the new user's session");
        assert!(!sup.stopped());
    }

    /// A planned sign-out stays planned when the logon screen already holds the console: an
    /// exit whose code says the session ended is a session end, held and not counted (#948).
    #[test]
    fn a_session_end_exit_while_the_logon_screen_has_the_console_stays_planned() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        processes.log_off(2);
        processes.set_console(2);
        processes.exit_last_with(STATUS_DLL_INIT_FAILED_LOGOFF);
        let text = logged(|| { sup.tick(t0 + Duration::from_secs(1)); });
        assert!(text.contains("not a crash"), "{text}");
        assert_eq!(sup.session_ends, 1);
        assert_eq!(processes.spawns().len(), 1, "the relaunch is held, as for any session end");
        assert!(!sup.stopped());
    }

    /// A console that flips every second, or two other sessions alternating, never settles, so the
    /// daemon is never killed (moves bypass the crash budget; the settle time is their bound).
    #[test]
    fn a_console_that_flips_every_second_never_moves_the_daemon() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        let mut now = t0;
        for i in 0..30 {
            processes.set_console(if i % 2 == 0 { 2 } else { 1 });
            now = run_ticks(&mut sup, now, 1);
        }
        for i in 0..30 {
            processes.set_console(if i % 2 == 0 { 2 } else { 3 });
            now = run_ticks(&mut sup, now, 1);
        }
        assert_eq!(processes.spawns().len(), 1, "no kill and no launch");
        assert!(sup.daemon_pid().is_some());
        // Held on one other session for the settle time, it moves exactly once.
        processes.set_console(3);
        run_ticks(&mut sup, now, 5);
        assert_eq!(processes.spawns().len(), 2);
    }

    /// The console id reads "none" for a moment during a switch: the running daemon stays.
    #[test]
    fn no_console_session_for_a_moment_does_not_kill_a_healthy_daemon() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        processes.clear_console();
        let now = run_ticks(&mut sup, t0, 20);
        assert_eq!(processes.spawns().len(), 1);
        assert!(sup.daemon_pid().is_some());
        // The same session comes back: still the same daemon.
        processes.set_console(1);
        run_ticks(&mut sup, now, 5);
        assert_eq!(processes.spawns().len(), 1);
    }

    /// A logoff leaves the console session id as it was; only the session's user going away shows it.
    #[test]
    fn a_logoff_with_the_same_console_id_is_not_a_crash() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        let mut now = t0;
        // Four logoffs inside the 300 s window would stop restarts if each counted.
        for round in 1..=4 {
            processes.exit_last();
            processes.log_off(1);
            now = run_ticks(&mut sup, now, 2);
            assert_eq!(processes.spawns().len(), round, "waiting for a user, nothing launched");
            processes.log_on(1);
            now = run_ticks(&mut sup, now, 2);
            assert_eq!(processes.spawns().len(), round + 1);
        }
        // A daemon still running when its user logs off is replaced too (it is told to end first).
        processes.log_off(1);
        now = run_ticks(&mut sup, now, 2);
        assert!(sup.daemon_pid().is_none());
        processes.log_on(1);
        run_ticks(&mut sup, now, 2);
        assert!(sup.daemon_pid().is_some());
        assert!(!sup.stopped());
    }

    /// The old daemon must be gone before the new one starts, or the new one loses port 9430 and
    /// counts as a crash.
    #[test]
    fn the_old_daemon_has_exited_before_the_new_one_launches() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        processes.set_slow_kill(3);
        sup.start(t0);
        processes.set_console(2);
        run_ticks(&mut sup, t0, 6);
        assert_eq!(processes.spawns().len(), 2);
        assert_eq!(processes.overlaps(), 0, "a launch started while the old daemon still ran");
    }

    #[test]
    fn a_fresh_heartbeat_means_connected() {
        let (mut sup, _processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        sup.on_heartbeat(t0 + Duration::from_secs(1));
        assert!(sup.is_connected(t0 + Duration::from_secs(2)));
        assert!(!sup.is_connected(t0 + Duration::from_secs(6)));
    }

    #[test]
    fn the_service_ends_a_stale_daemon_of_its_own_install_before_launching() {
        let (mut sup, processes) = supervisor();
        processes.set_console(1);
        // Same install (different case), console session: ended. Another path: left alone.
        // Same path in another session: left alone.
        processes.add_running(9001, r"c:\SVC\canvas-rgbd.exe", 1);
        processes.add_running(9002, r"C:\other\canvas-rgbd.exe", 1);
        processes.add_running(9003, r"C:\svc\canvas-rgbd.exe", 2);
        sup.start(Instant::now());
        assert!(processes.running_ended(9001));
        assert!(!processes.running_ended(9002));
        assert!(!processes.running_ended(9003));
        // The service's own daemon still launched.
        assert_eq!(processes.spawns().len(), 1);
        assert!(sup.daemon_pid().is_some());
    }

    #[test]
    fn with_no_console_session_no_stale_daemon_is_touched() {
        let (mut sup, processes) = supervisor();
        processes.clear_console();
        processes.add_running(9001, r"C:\svc\canvas-rgbd.exe", 1);
        sup.start(Instant::now());
        assert!(!processes.running_ended(9001));
    }

    /// Runs `run` under a subscriber that collects its lines (the shared test helper).
    fn logged(run: impl FnOnce()) -> String {
        crate::test_logs::captured(run).1
    }

    /// Whether `text` has a line that announces the end of daemon `pid` for `reason`.
    fn announces_kill(text: &str, pid: u32, reason: &str) -> bool {
        let announcement = format!("terminating the daemon (pid {pid}): {reason}");
        text.lines().any(|line| line.contains(&announcement))
    }

    /// Every place the service ends the daemon says why, with the pid, in the line before the kill.
    ///
    /// Each path asserts the log line itself: a fake's kill record alone would pass with the line
    /// removed. The reason is matched as the full announcement for that pid, so the crash line
    /// that follows a missed heartbeat ("daemon crashed", reason "missed heartbeats for 5 s")
    /// cannot satisfy it by accident (class `cause:timing-test`, #45 and #55). A missed heartbeat
    /// names the budget the daemon was on: the 5 s one after its first beat, the 30 s grace while
    /// it is still starting up (#163).
    #[test]
    fn every_daemon_kill_is_preceded_by_a_line_naming_the_reason() {
        // 1. Missed heartbeats: the 5 s budget, after the daemon's first beat.
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        let pid = sup.daemon_pid().expect("a daemon is running");
        sup.on_heartbeat(t0 + Duration::from_secs(1));
        let text = logged(|| {
            sup.tick(t0 + Duration::from_secs(6));
        });
        assert!(announces_kill(&text, pid, "it missed heartbeats for 5 s"), "{text}");
        let announced = text.find("terminating the daemon").expect("announced");
        let crashed = text
            .find("daemon crashed")
            .unwrap_or_else(|| panic!("the crash is logged after the kill: {text}"));
        assert!(announced < crashed, "the reason comes before the crash line: {text}");
        assert_eq!(processes.spawns().len(), 2);

        // 1b. The first heartbeat never came: the 30 s grace, named as such.
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        let pid = sup.daemon_pid().expect("a daemon is running");
        let text = logged(|| {
            sup.tick(t0 + Duration::from_secs(31));
        });
        assert!(
            announces_kill(&text, pid, "it missed its first heartbeat for 30 s"),
            "{text}"
        );
        assert_eq!(processes.spawns().len(), 2);

        // 2. The service stops.
        let (mut sup, _processes) = supervisor();
        sup.start(Instant::now());
        let pid = sup.daemon_pid().expect("a daemon is running");
        let text = logged(|| sup.stop());
        assert!(announces_kill(&text, pid, "the service is stopping"), "{text}");

        // 3. A stale daemon from a previous service instance.
        let (mut sup, processes) = supervisor();
        processes.set_console(1);
        processes.add_running(9001, r"C:\svc\canvas-rgbd.exe", 1);
        let text = logged(|| sup.start(Instant::now()));
        assert!(announces_kill(&text, 9001, "a stale daemon from a previous service instance"), "{text}");
        assert!(processes.running_ended(9001));

        // 4. The active console session changed.
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        let pid = sup.daemon_pid().expect("a daemon is running");
        processes.set_console(2);
        let text = logged(|| {
            let _ = run_ticks(&mut sup, t0, 6);
        });
        assert!(announces_kill(&text, pid, "the active console session changed"), "{text}");
        assert_eq!(processes.spawns().len(), 2);

        // 5. The daemon quit and a new console session started.
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        let pid = sup.daemon_pid().expect("a daemon is running");
        sup.on_quitting();
        // The user logs off and a new one logs on: the daemon that quit is ended.
        processes.log_off(1);
        logged(|| {
            sup.tick(t0 + Duration::from_secs(1));
        });
        processes.log_on(1);
        // The logon settles first: the daemon that quit is ended once it has.
        logged(|| {
            sup.tick(t0 + Duration::from_secs(2));
        });
        let text = logged(|| {
            sup.tick(t0 + Duration::from_secs(2) + SESSION_SETTLE);
        });
        assert!(
            announces_kill(
                &text,
                pid,
                "the daemon quit and a new console session started"
            ),
            "{text}"
        );
        assert_eq!(processes.spawns().len(), 2, "the new session got no daemon");
    }

    #[test]
    fn a_daemon_exit_reason_is_hex_with_the_status_name() {
        assert_eq!(exited_reason(-1_073_741_502), "exited with code 0xC0000142 STATUS_DLL_INIT_FAILED");
        assert_eq!(exited_reason(1), "exited with code 0x00000001");
    }

    /// A kill that failed did not stop the daemon, so the service must not record it as stopped:
    /// the OpenRGB line would then say the daemon was terminated when it was not (#81).
    #[test]
    fn a_daemon_the_service_could_not_end_is_not_recorded_as_stopped() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        let pid = sup.daemon_pid().expect("a daemon is running");
        processes.fail_kills(1);

        sup.stop();

        assert_eq!(sup.before_openrgb_stop(), DaemonBeforeStop::NotEnded { pid });
        let text = sup.before_openrgb_stop().describe(t0);
        assert!(!text.contains("terminated"), "the daemon was not terminated: {text}");
        assert!(!text.contains("ms earlier"), "there is no gap to report: {text}");
    }

    /// A kill that worked is recorded, and the OpenRGB line says how long before. The kill is a
    /// request, not the exit: the line says the daemon was told to stop (#86).
    #[test]
    fn a_daemon_the_service_ended_is_recorded_as_stopped() {
        let (mut sup, _processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        let pid = sup.daemon_pid().expect("a daemon is running");

        sup.stop();

        assert!(matches!(sup.before_openrgb_stop(), DaemonBeforeStop::Stopped { pid: p, .. } if p == pid));
        let text = sup.before_openrgb_stop().describe(t0);
        assert!(text.contains("was told to stop"), "{text}");
        assert!(!text.contains("was terminated"), "the exit was not waited on: {text}");
    }

    /// A daemon that exited but has not been reaped is not running (#86): the line must not say it
    /// is still running and was not told.
    #[test]
    fn a_daemon_that_had_already_exited_is_not_logged_as_running() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        let pid = sup.daemon_pid().expect("a daemon is running");
        // The daemon is gone, but the service has not asked about it yet.
        processes.exit_last();

        match sup.before_openrgb_stop() {
            DaemonBeforeStop::Exited { pid: exited, .. } => assert_eq!(exited, pid),
            other => panic!("the daemon had exited: {other:?}"),
        }
        let text = sup.before_openrgb_stop().describe(t0);
        let running = text.contains("is still running");
        assert!(!running, "the daemon had exited: {text}");
        assert!(text.contains("had already exited"), "{text}");
    }

    /// The record of a daemon the service could not end belongs to that daemon (#87): a new one
    /// replaces it, or the OpenRGB line names a pid that is long gone.
    #[test]
    fn a_new_daemon_clears_the_record_of_the_one_that_could_not_be_ended() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        sup.start(t0);
        let pid = sup.daemon_pid().expect("a daemon is running");
        processes.fail_kills(1);

        sup.stop();

        assert_eq!(sup.unended_daemon, Some(pid), "the record is there");

        // A new daemon replaces the one that could not be ended.
        sup.launch(t0);

        assert_eq!(sup.unended_daemon, None, "the record is gone");
        let before = sup.before_openrgb_stop();
        assert_ne!(before, DaemonBeforeStop::NotEnded { pid });
    }

    /// The exit codes of the shutdown of 2026-11-01 (#6), as the service saw them.
    const DBG_TERMINATE_PROCESS: i32 = 0x4001_0004u32 as i32;
    const STATUS_DLL_INIT_FAILED_LOGOFF: i32 = 0xC000_026Bu32 as i32;
    const STATUS_ACCESS_VIOLATION: i32 = 0xC000_0005u32 as i32;

    /// The shutdown of 2026-11-01: the daemon exited with `0x40010004`, the service restarted
    /// it, and the next two exits were `0xC000026B`. The third hit the crash limit, wrote black
    /// and stopped the daemon (#6). The session was alive for all of them (the token query kept
    /// working), so none of them is a crash.
    #[test]
    fn the_shutdown_sequence_of_2026_11_01_never_reaches_the_crash_limit() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        let mut now = t0;
        let mut text = String::new();
        for code in [
            DBG_TERMINATE_PROCESS,
            STATUS_DLL_INIT_FAILED_LOGOFF,
            STATUS_DLL_INIT_FAILED_LOGOFF,
        ] {
            processes.exit_last_with(code);
            now += Duration::from_secs(1);
            text.push_str(&logged(|| assert_eq!(sup.tick(now), DaemonAction::None)));
            // The relaunch is held: no daemon is started while the session is on its way out.
            for _ in 0..5 {
                now += Duration::from_secs(1);
                text.push_str(&logged(|| assert_eq!(sup.tick(now), DaemonAction::None)));
            }
            assert!(!sup.stopped(), "the crash limit was reached: {text}");
            // The hold ends when its 60 s are up: the daemon starts again.
            now += Duration::from_secs(SESSION_END_HOLD.as_secs());
            text.push_str(&logged(|| assert_eq!(sup.tick(now), DaemonAction::None)));
            assert!(!sup.stopped(), "the crash limit was reached: {text}");
        }
        assert_eq!(
            processes.spawns().len(),
            4,
            "one start and one after each hold"
        );
        assert!(
            !text.contains("writing black"),
            "nothing was written black: {text}"
        );
        assert!(
            !text.contains("daemon crashed"),
            "no exit was counted as a crash: {text}"
        );
    }

    /// The session-end budget is three per console session. The fourth exit counts as a crash
    /// again, so a daemon that keeps ending with its session still trips the crash limit.
    #[test]
    fn a_fourth_session_end_exit_in_one_session_counts_as_a_crash() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        let mut now = t0;
        // Three session ends fit in the budget.
        for round in 1..=SESSION_END_LIMIT {
            processes.exit_last_with(STATUS_DLL_INIT_FAILED_LOGOFF);
            now += Duration::from_secs(1);
            assert_eq!(sup.tick(now), DaemonAction::None);
            now += Duration::from_secs(SESSION_END_HOLD.as_secs());
            assert_eq!(sup.tick(now), DaemonAction::None);
            assert_eq!(
                processes.spawns().len(),
                round as usize + 1,
                "the daemon started again after the hold"
            );
            assert!(!sup.stopped());
        }
        // The fourth is a crash: it takes the crash budget, and the daemon starts again at once.
        processes.exit_last_with(STATUS_DLL_INIT_FAILED_LOGOFF);
        now += Duration::from_secs(1);
        let text = logged(|| assert_eq!(sup.tick(now), DaemonAction::None));
        assert!(text.contains("counting it as a crash"), "{text}");
        // Three more, and the crash limit trips: a session end that keeps happening is a crash.
        let mut action = DaemonAction::None;
        for _ in 0..3 {
            processes.exit_last_with(STATUS_DLL_INIT_FAILED_LOGOFF);
            now += Duration::from_secs(1);
            action = sup.tick(now);
        }
        assert_eq!(action, DaemonAction::WriteBlack);
        assert!(sup.stopped());
    }

    /// A real crash still trips the limit: the session-end codes do not make the supervisor
    /// lenient with a daemon that crashes (#6).
    #[test]
    fn four_access_violations_still_trip_the_crash_limit() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        let mut now = t0;
        let mut action = DaemonAction::None;
        for _ in 0..4 {
            processes.exit_last_with(STATUS_ACCESS_VIOLATION);
            now += Duration::from_secs(1);
            action = sup.tick(now);
        }
        assert_eq!(action, DaemonAction::WriteBlack);
        assert!(sup.stopped());
        assert_eq!(processes.spawns().len(), 4);
    }

    /// A crash stop does not strand the user until the service restarts: the next console
    /// session (a logon) clears it (#6).
    #[test]
    fn a_logon_after_a_crash_stop_starts_the_daemon_again() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        let mut now = t0;
        // Four crashes: the limit trips, and the daemon stays off.
        for _ in 0..4 {
            processes.exit_last_with(STATUS_ACCESS_VIOLATION);
            now += Duration::from_secs(1);
            sup.tick(now);
        }
        assert!(sup.stopped());
        assert_eq!(processes.spawns().len(), 4);
        // The user logs off: no daemon starts while there is no session.
        processes.log_off(1);
        now += Duration::from_secs(1);
        assert_eq!(sup.tick(now), DaemonAction::None);
        assert_eq!(processes.spawns().len(), 4);
        // The user logs on again: the token must be there for the settle time before the logon
        // counts as a new session (#6).
        processes.log_on(1);
        now += Duration::from_secs(1);
        assert_eq!(sup.tick(now), DaemonAction::None);
        assert!(
            sup.stopped(),
            "the crash stop ended before the logon settled"
        );
        assert_eq!(processes.spawns().len(), 4, "the daemon was started again");
        now += SESSION_SETTLE;
        assert_eq!(sup.tick(now), DaemonAction::None);
        assert!(!sup.stopped(), "the crash stop did not end at the logon");
        assert_eq!(processes.spawns().len(), 5);
        assert!(sup.daemon_pid().is_some());
    }

    /// One tick without a token is a query that failed, not a logoff: it must not clear the
    /// crash stop, the budgets or the crash limit (#6).
    #[test]
    fn a_one_tick_token_blip_clears_nothing() {
        let (mut sup, processes, mut now) = crashed_supervisor_with_a_used_budget();
        let spawns = processes.spawns().len();
        // One tick without a token, then the token is there again.
        processes.log_off(1);
        now += Duration::from_secs(1);
        sup.tick(now);
        processes.log_on(1);
        now += Duration::from_secs(1);
        sup.tick(now);
        assert!(sup.stopped(), "the blip cleared the crash stop");
        assert_eq!(
            sup.restarts.len(),
            DAEMON_RESTART_LIMIT as usize,
            "the blip cleared the crash budget"
        );
        assert_eq!(
            sup.session_ends, SESSION_END_LIMIT,
            "the blip cleared the session-end budget"
        );
        assert_eq!(
            processes.spawns().len(),
            spawns,
            "the daemon was started again"
        );
    }

    /// The hold ends when its 60 s are up, even with the session still alive (#6).
    #[test]
    fn the_hold_after_a_session_end_ends_after_sixty_seconds() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        processes.exit_last_with(STATUS_DLL_INIT_FAILED_LOGOFF);
        let exited = t0 + Duration::from_secs(1);
        assert_eq!(sup.tick(exited), DaemonAction::None);
        // While the hold is on, no daemon runs and nothing is written black.
        let hold_end = exited + SESSION_END_HOLD;
        let mut now = exited;
        while now + Duration::from_secs(1) < hold_end {
            now += Duration::from_secs(1);
            assert_eq!(sup.tick(now), DaemonAction::None);
            assert_eq!(processes.spawns().len(), 1, "the relaunch is held");
            assert_eq!(sup.daemon_pid(), None);
        }
        // 60 s after the exit the hold is over: the daemon starts again.
        assert_eq!(sup.tick(hold_end), DaemonAction::None);
        assert_eq!(
            processes.spawns().len(),
            2,
            "the hold ended and the daemon started"
        );
        assert!(sup.daemon_pid().is_some());
    }

    /// A supervisor whose crash limit tripped: the daemon is off and the crash stop is on.
    fn crashed_supervisor() -> (DaemonSupervisor, FakeProcesses, Instant) {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        let mut now = t0;
        for _ in 0..4 {
            processes.exit_last_with(STATUS_ACCESS_VIOLATION);
            now += Duration::from_secs(1);
            sup.tick(now);
        }
        assert!(sup.stopped(), "the crash limit tripped");
        assert_eq!(
            processes.spawns().len(),
            4,
            "the daemon is off after the crash stop"
        );
        (sup, processes, now)
    }

    /// A supervisor whose crash limit tripped and whose session-end budget is spent: the daemon
    /// is off, the crash stop is on, and both budgets are used up.
    fn crashed_supervisor_with_a_used_budget() -> (DaemonSupervisor, FakeProcesses, Instant) {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        let mut now = t0;
        // Three session ends: the session-end budget is spent and no crash is counted.
        for _ in 0..SESSION_END_LIMIT {
            processes.exit_last_with(STATUS_DLL_INIT_FAILED_LOGOFF);
            now += Duration::from_secs(1);
            sup.tick(now);
            now += Duration::from_secs(SESSION_END_HOLD.as_secs());
            sup.tick(now);
        }
        assert_eq!(
            sup.session_ends, SESSION_END_LIMIT,
            "the session-end budget is not spent"
        );
        // Four crashes: the crash limit trips and the daemon stays off.
        for _ in 0..4 {
            processes.exit_last_with(STATUS_ACCESS_VIOLATION);
            now += Duration::from_secs(1);
            sup.tick(now);
        }
        assert!(sup.stopped(), "the crash limit tripped");
        (sup, processes, now)
    }

    /// A console id that flips (1 -> 2 -> 1) inside the settle time is not a new session: the
    /// crash stop stays, or a flickering console would clear the limit on every flip (#6).
    #[test]
    fn a_console_that_flips_does_not_clear_the_crash_stop() {
        let (mut sup, processes, mut now) = crashed_supervisor();
        processes.set_console(2);
        now += Duration::from_secs(1);
        sup.tick(now);
        processes.set_console(1);
        now += Duration::from_secs(1);
        sup.tick(now);
        assert!(sup.stopped(), "the flap cleared the crash stop");
        assert_eq!(processes.spawns().len(), 4, "the daemon was started again");
    }

    /// The logon screen: the console is on a session with no user in it. That is not a new
    /// session, so the crash stop stays (#6).
    #[test]
    fn a_move_to_a_session_with_no_user_does_not_clear_the_crash_stop() {
        let (mut sup, processes, mut now) = crashed_supervisor();
        processes.log_off(2);
        processes.set_console(2);
        // Well past the settle time: the session still has no user in it.
        for _ in 0..5 {
            now += Duration::from_secs(1);
            sup.tick(now);
        }
        assert!(
            sup.stopped(),
            "the move to a session with no user cleared the crash stop"
        );
        assert_eq!(processes.spawns().len(), 4, "the daemon was started again");
    }

    /// A console session that has settled and has a user in it is a new session: the crash stop
    /// ends and the daemon starts again (#6).
    #[test]
    fn a_settled_move_to_a_live_session_clears_the_crash_stop() {
        let (mut sup, processes, mut now) = crashed_supervisor();
        processes.set_console(2);
        // Inside the settle time: nothing yet.
        now += Duration::from_secs(1);
        sup.tick(now);
        assert!(
            sup.stopped(),
            "the crash stop ended before the session settled"
        );
        // After the settle time: the new session starts the daemon again.
        now += SESSION_SETTLE;
        sup.tick(now);
        assert!(
            !sup.stopped(),
            "the settled move did not end the crash stop"
        );
        assert_eq!(
            processes.spawns().len(),
            5,
            "the daemon was not started again"
        );
        assert!(sup.daemon_pid().is_some());
    }

    /// A daemon that quit on purpose stops the supervision, but the next user is not stranded by
    /// it: a new console session gets a daemon of its own (#6).
    #[test]
    fn a_new_session_after_a_quit_starts_the_daemon_again() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        sup.on_quitting();
        processes.exit_last();
        let mut now = t0;
        // The daemon that quit is not replaced.
        now += Duration::from_secs(1);
        sup.tick(now);
        assert_eq!(
            processes.spawns().len(),
            1,
            "the daemon that quit was started again"
        );
        // The user logs off: still no daemon.
        processes.log_off(1);
        now += Duration::from_secs(1);
        sup.tick(now);
        assert_eq!(
            processes.spawns().len(),
            1,
            "a daemon was started with no user logged on"
        );
        // A new user logs on: the logon must settle before it counts as a new session, and only
        // then does the new session get a daemon.
        processes.log_on(1);
        now += Duration::from_secs(1);
        sup.tick(now);
        assert_eq!(
            processes.spawns().len(),
            1,
            "the daemon that quit was started again before the logon settled"
        );
        now += SESSION_SETTLE;
        sup.tick(now);
        assert_eq!(processes.spawns().len(), 2, "the new session got no daemon");
        assert!(sup.daemon_pid().is_some());
    }

    /// The line that says the daemon ended with its session names the code (#6).
    #[test]
    fn the_session_end_line_names_the_code() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        processes.exit_last_with(STATUS_DLL_INIT_FAILED_LOGOFF);
        let text = logged(|| {
            sup.tick(t0 + Duration::from_secs(1));
        });
        assert!(
            text.contains("the daemon ended with its session (0xC000026B STATUS_DLL_INIT_FAILED_LOGOFF); not a crash"),
            "{text}"
        );

        let (mut sup, processes) = supervisor();
        processes.set_console(1);
        sup.start(t0);
        processes.exit_last_with(DBG_TERMINATE_PROCESS);
        let text = logged(|| {
            sup.tick(t0 + Duration::from_secs(1));
        });
        assert!(
            text.contains(
                "the daemon ended with its session (0x40010004 DBG_TERMINATE_PROCESS); not a crash"
            ),
            "{text}"
        );
    }

    /// The session-end budget belongs to the console session that settled, not to the id the
    /// console happens to report at the moment of the exit: an exit while the console is
    /// flipping must not hand the daemon a fresh budget (#6).
    #[test]
    fn a_session_end_during_a_console_flip_keeps_the_budget() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        // One session end: the budget of session 1 is used.
        processes.exit_last_with(STATUS_DLL_INIT_FAILED_LOGOFF);
        let mut now = t0 + Duration::from_secs(1);
        sup.tick(now);
        assert_eq!(sup.session_ends, 1, "the session end did not count");
        assert_eq!(sup.budget_session, Some(1), "the budget is not session 1");
        // The hold ends and the daemon starts again.
        now += Duration::from_secs(SESSION_END_HOLD.as_secs());
        sup.tick(now);
        assert_eq!(
            processes.spawns().len(),
            2,
            "the daemon did not start again"
        );
        // The console flips to another session. The move has not settled, so the session the
        // supervisor settled on is still 1, and the exit belongs to that session.
        processes.set_console(2);
        processes.exit_last_with(STATUS_DLL_INIT_FAILED_LOGOFF);
        now += Duration::from_secs(1);
        sup.tick(now);
        assert_eq!(
            sup.budget_session,
            Some(1),
            "the budget moved to the session that was flipping"
        );
        assert_eq!(sup.session_ends, 2, "the budget was reset by the flip");
    }

    /// The hold after a session end ends when the session is gone, long before its 60 s are up
    /// (#6).
    #[test]
    fn the_hold_ends_when_the_session_is_gone() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        processes.exit_last_with(STATUS_DLL_INIT_FAILED_LOGOFF);
        let exited = t0 + Duration::from_secs(1);
        assert_eq!(sup.tick(exited), DaemonAction::None);
        assert_eq!(sup.daemon_pid(), None, "the relaunch is held");
        // The user logs off: the session is gone, so the hold is over.
        processes.log_off(1);
        let text = logged(|| {
            sup.tick(exited + Duration::from_secs(2));
        });
        assert!(text.contains("the session-end hold is over"), "{text}");
        // Nobody is logged on, so there is no daemon yet.
        assert_eq!(
            sup.daemon_pid(),
            None,
            "a daemon ran with no user logged on"
        );
        assert_eq!(
            processes.spawns().len(),
            1,
            "a daemon was started with no user logged on"
        );
        // The next user logs on: the daemon starts.
        processes.log_on(1);
        sup.tick(exited + Duration::from_secs(3));
        assert!(
            sup.daemon_pid().is_some(),
            "the daemon did not start at the logon"
        );
    }

    /// A session-end exit in the same tick as the console settle must not hold the relaunch
    /// (#173). The console settled on another session and the daemon of the old session ended
    /// with its session in that same tick: the hold would wait for a session that is already
    /// gone, so the new user would sit without lights for up to a minute.
    /// The immediate start reads the live console: when it has already moved off the settled
    /// session, the daemon must not start there; the exit holds like any other session end
    /// (review of PR #179).
    #[test]
    fn a_session_end_while_the_live_console_left_the_settled_session_holds() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        let spawned = processes.spawns().len();
        // The console settled on session 2, but at the moment of the exit it reads 3.
        sup.console = Some(2);
        processes.set_console(3);
        let action = sup.session_end(t0 + Duration::from_secs(1), 0x4001_0004u32 as i32, Some(1));
        assert_eq!(action, DaemonAction::None);
        assert_eq!(processes.spawns().len(), spawned, "a daemon started in a session that is not the settled one");
        assert!(sup.hold.is_some(), "the exit did not hold");
    }

    #[test]
    fn a_session_end_on_the_settle_tick_starts_the_daemon_at_once() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        // The supervisor sees console session 1 first.
        let mut now = t0 + Duration::from_secs(1);
        sup.on_heartbeat(now);
        assert_eq!(sup.tick(now), DaemonAction::None);
        assert_eq!(sup.console, Some(1), "the console session was not seen");
        // The console moves to another session, where a user is logged on.
        processes.set_console(2);
        now += Duration::from_secs(1);
        sup.on_heartbeat(now);
        assert_eq!(sup.tick(now), DaemonAction::None);
        assert_eq!(sup.console, Some(1), "the console moved before it settled");
        // The settle time is up. In this tick the new session settles and the daemon of session 1
        // ends with its session.
        processes.exit_last_with(STATUS_DLL_INIT_FAILED_LOGOFF);
        now += SESSION_SETTLE;
        sup.on_heartbeat(now);
        let text = logged(|| assert_eq!(sup.tick(now), DaemonAction::None));
        assert_eq!(sup.console, Some(2), "the new session did not settle");
        assert!(
            text.contains("the daemon ended with its session"),
            "the session end was not logged: {text}"
        );
        assert_eq!(sup.session_ends, 1, "the session end was not counted");
        assert_eq!(
            processes.spawns().len(),
            2,
            "the daemon was not started in the new session"
        );
        assert_eq!(
            sup.child_session,
            Some(2),
            "the daemon did not start in the new session"
        );
        assert!(sup.daemon_pid().is_some(), "no daemon is running");
        // The daemon runs in the new session: no second launch, and the exit was no crash.
        for _ in 0..5 {
            now += Duration::from_secs(1);
            sup.on_heartbeat(now);
            assert_eq!(sup.tick(now), DaemonAction::None);
        }
        assert_eq!(processes.spawns().len(), 2, "the daemon was started again");
        assert!(!sup.stopped(), "the session end was counted as a crash");
    }

    /// A token that keeps flapping (the query succeeds, then fails, then succeeds again) never
    /// settles: a logon that does not stay for the settle time is not a new session (#6). The
    /// supervisor keeps waiting: the crash stop, the budgets and the daemon all stay as they were.
    #[test]
    fn a_token_that_keeps_flapping_never_settles() {
        let (mut sup, processes, mut now) = crashed_supervisor_with_a_used_budget();
        let spawns = processes.spawns().len();
        // The token flaps every second: it is never there for the settle time.
        for _ in 0..6 {
            processes.log_off(1);
            now += Duration::from_secs(1);
            sup.tick(now);
            processes.log_on(1);
            now += Duration::from_secs(1);
            sup.tick(now);
        }
        assert!(
            sup.stopped(),
            "the flapping token settled and cleared the crash stop"
        );
        assert_eq!(
            sup.restarts.len(),
            DAEMON_RESTART_LIMIT as usize,
            "the flapping token cleared the crash budget"
        );
        assert_eq!(
            sup.session_ends, SESSION_END_LIMIT,
            "the flapping token cleared the session-end budget"
        );
        assert_eq!(
            processes.spawns().len(),
            spawns,
            "the flapping token started the daemon again"
        );
        assert_eq!(
            sup.console,
            Some(1),
            "the flapping token changed the session"
        );
        // The token stays now: the logon settles, the crash stop ends and the daemon starts.
        now += SESSION_SETTLE;
        sup.tick(now);
        assert!(
            !sup.stopped(),
            "the settled logon did not end the crash stop"
        );
        assert_eq!(
            processes.spawns().len(),
            spawns + 1,
            "the settled logon did not start the daemon"
        );
    }

    /// The hold after a session end ends when the console moves to another session (#6).
    #[test]
    fn the_hold_ends_when_the_console_moves() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        processes.exit_last_with(STATUS_DLL_INIT_FAILED_LOGOFF);
        let exited = t0 + Duration::from_secs(1);
        assert_eq!(sup.tick(exited), DaemonAction::None);
        assert_eq!(sup.daemon_pid(), None, "the relaunch is held");
        // The console moves to another session: the hold is over and the daemon starts there.
        processes.set_console(2);
        let text = logged(|| {
            sup.tick(exited + Duration::from_secs(2));
        });
        assert!(text.contains("the session-end hold is over"), "{text}");
        assert!(
            sup.daemon_pid().is_some(),
            "the daemon did not start in the new session"
        );
        assert_eq!(processes.spawns().len(), 2, "the new session got no daemon");
    }

    /// A new console session starts a new session-end budget (#6).
    #[test]
    fn a_new_console_session_resets_the_session_end_budget() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        sup.start(t0);
        let mut now = t0;
        // The budget of session 1 is spent: three session ends and no crash.
        for _ in 0..SESSION_END_LIMIT {
            processes.exit_last_with(STATUS_DLL_INIT_FAILED_LOGOFF);
            now += Duration::from_secs(1);
            sup.tick(now);
            now += Duration::from_secs(SESSION_END_HOLD.as_secs());
            sup.tick(now);
        }
        assert_eq!(
            sup.session_ends, SESSION_END_LIMIT,
            "the budget of session 1 is not spent"
        );
        // The console moves to another session and settles: the new session starts a new budget.
        processes.set_console(2);
        now += Duration::from_secs(1);
        sup.tick(now);
        now += SESSION_SETTLE;
        sup.tick(now);
        assert_eq!(sup.session_ends, 0, "the new session kept the old budget");
        assert_eq!(
            sup.budget_session,
            Some(2),
            "the budget still belongs to the old session"
        );
        assert_eq!(
            sup.child_session,
            Some(2),
            "the daemon did not move to the new session"
        );
        // The next session end is inside the fresh budget of the new session.
        processes.exit_last_with(STATUS_DLL_INIT_FAILED_LOGOFF);
        now += Duration::from_secs(1);
        let text = logged(|| {
            sup.tick(now);
        });
        assert!(
            !text.contains("counting it as a crash"),
            "the new session had no fresh budget: {text}"
        );
        assert_eq!(
            sup.session_ends, 1,
            "the session end did not count in the new session"
        );
    }

    /// The daemon that quit does not go away: the wait for it is bounded, and the new session
    /// still gets a daemon (#6).
    #[test]
    fn a_quitting_daemon_that_never_exits_does_not_stall_the_new_session() {
        let (mut sup, processes) = supervisor();
        let t0 = Instant::now();
        processes.set_console(1);
        // The daemon never ends: the kill leaves it running, so the wait has to give up.
        processes.set_slow_kill(u32::MAX);
        sup.start(t0);
        let pid = sup.daemon_pid().expect("a daemon is running");
        sup.on_quitting();
        // The user logs off and a new one logs on: the daemon that quit is ended and waited for.
        processes.log_off(1);
        let mut text = logged(|| {
            sup.tick(t0 + Duration::from_secs(1));
        });
        processes.log_on(1);
        text.push_str(&logged(|| {
            sup.tick(t0 + Duration::from_secs(2));
        }));
        text.push_str(&logged(|| {
            sup.tick(t0 + Duration::from_secs(2) + SESSION_SETTLE);
        }));
        assert!(
            announces_kill(
                &text,
                pid,
                "the daemon quit and a new console session started"
            ),
            "{text}"
        );
        // The wait was bounded: it gave up instead of polling forever.
        assert!(
            text.contains("the old daemon did not exit within 5 s"),
            "the wait did not give up: {text}"
        );
        assert!(processes.polls() > 0, "the wait did not poll at all");
        assert!(
            processes.polls() <= 1000,
            "the wait polled {} times",
            processes.polls()
        );
        // The new session got a daemon anyway, and nothing panicked on the way.
        assert_eq!(processes.spawns().len(), 2, "the new session got no daemon");
        assert!(sup.daemon_pid().is_some());
    }
}
