//! #19: every way the daemon ends leaves a line in its log.
//!
//! - [`install_panic_hook`] logs a panic's message and location through `tracing`.
//! - [`StopReason`] names why a quit signal fired (Ctrl+C, console close, logoff, shutdown, API).
//! - [`log_exit`] writes the one closing line, with the reason and the exit code, for every path
//!   out of `main`.
//!
//! What the daemon cannot log is a kill from outside (`TerminateProcess`, a crash in the loader).
//! The service names those by exit code (`canvas_svc::process::describe_exit_code`).

use std::panic::PanicHookInfo;

/// Why the daemon was asked to stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    CtrlC,
    CtrlBreak,
    /// `CTRL_CLOSE_EVENT`: the console window was closed.
    ConsoleClose,
    /// `CTRL_LOGOFF_EVENT`: the user is logging off.
    ConsoleLogoff,
    /// `CTRL_SHUTDOWN_EVENT`: the machine is shutting down.
    ConsoleShutdown,
    /// The API's quit route (the tray's Quit, or the CLI).
    Api,
    /// `WM_ENDSESSION`: Windows is ending the session and will end this process next.
    SessionEnding,
    /// The quit sequence did not finish inside its deadline; the watchdog ended the process.
    QuitDeadline,
}

/// The `dwCtrlType` values the system passes a console process (`SetConsoleCtrlHandler`).
pub const CTRL_C_EVENT: u32 = 0;
pub const CTRL_BREAK_EVENT: u32 = 1;
pub const CTRL_CLOSE_EVENT: u32 = 2;
pub const CTRL_LOGOFF_EVENT: u32 = 5;
pub const CTRL_SHUTDOWN_EVENT: u32 = 6;

impl StopReason {
    /// The reason for a console control event, by its Win32 `dwCtrlType`. `None` for a value
    /// the system does not send a console process.
    pub fn from_ctrl_type(ctrl_type: u32) -> Option<Self> {
        match ctrl_type {
            CTRL_C_EVENT => Some(Self::CtrlC),
            CTRL_BREAK_EVENT => Some(Self::CtrlBreak),
            CTRL_CLOSE_EVENT => Some(Self::ConsoleClose),
            CTRL_LOGOFF_EVENT => Some(Self::ConsoleLogoff),
            CTRL_SHUTDOWN_EVENT => Some(Self::ConsoleShutdown),
            _ => None,
        }
    }

    /// The short name logged in the `reason` field.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::CtrlC => "ctrl-c",
            Self::CtrlBreak => "ctrl-break",
            Self::ConsoleClose => "console-close",
            Self::ConsoleLogoff => "console-logoff",
            Self::ConsoleShutdown => "console-shutdown",
            Self::Api => "api",
            Self::SessionEnding => "session-ending",
            Self::QuitDeadline => "quit-deadline",
        }
    }

    /// The sentence logged when this reason stops the daemon.
    pub fn describe(self) -> &'static str {
        match self {
            Self::CtrlC => "Ctrl+C was pressed (CTRL_C_EVENT)",
            Self::CtrlBreak => "Ctrl+Break was pressed (CTRL_BREAK_EVENT)",
            Self::ConsoleClose => "the console was closed (CTRL_CLOSE_EVENT)",
            Self::ConsoleLogoff => "the user is logging off (CTRL_LOGOFF_EVENT)",
            Self::ConsoleShutdown => "the PC is shutting down (CTRL_SHUTDOWN_EVENT)",
            Self::Api => "the API's quit route was called",
            Self::SessionEnding => "Windows is ending the session (WM_ENDSESSION)",
            Self::QuitDeadline => "the quit deadline passed before the quit sequence finished",
        }
    }
}

/// Writes one ending line straight into today's log file, bypassing the daily
/// cap (#941 review): a full day's log must still take the lines that explain an
/// ending. The line is passed to the direct writer (at most once, bounded);
/// only when that write did not happen does `fallback` log it through tracing,
/// so no ending line is ever written twice.
fn write_ending_line(line: String, fallback: impl FnOnce()) {
    if !crate::logging::write_line_direct_within(PANIC_WRITE_LIMIT, line) {
        fallback();
    }
}

/// Logs that the daemon was asked to stop, and why. Written straight into the
/// log file (see [`write_ending_line`]), with the tracing line as the fallback.
pub fn log_stop_requested(reason: StopReason) {
    let line = format!(
        "{} INFO canvas_daemon::exit_log: the daemon was asked to stop: {} reason={}",
        crate::storage::export_timestamp(),
        reason.describe(),
        reason.as_str()
    );
    write_ending_line(line, || {
        tracing::info!(target: crate::logging::ENDING_TARGET, reason = reason.as_str(), "the daemon was asked to stop: {}", reason.describe());
    });
}

/// The closing line: why `main` is about to end the process, and with which code. Code 0 is
/// INFO; anything else is ERROR so a failed exit stands out. Written straight
/// into the log file (see [`write_ending_line`]), with the tracing line as the
/// fallback, so the closing line lands even when the day is at its cap.
pub fn log_exit(reason: &str, code: i32) {
    let level = if code == 0 { "INFO" } else { "ERROR" };
    let line = format!(
        "{} {level} canvas_daemon::exit_log: canvas-rgbd is exiting reason=\"{reason}\" code={code}",
        crate::storage::export_timestamp()
    );
    write_ending_line(line, || {
        if code == 0 {
            tracing::info!(target: crate::logging::ENDING_TARGET, reason, code, "canvas-rgbd is exiting");
        } else {
            tracing::error!(target: crate::logging::ENDING_TARGET, reason, code, "canvas-rgbd is exiting");
        }
    });
}

/// The closing line for an exit that follows a stop reason: "stopped: <what happened>", with
/// the explicit exit `code`.
pub fn log_stop_exit(reason: StopReason, code: i32) {
    log_exit(&format!("stopped: {}", reason.describe()), code);
}

/// `WM_ENDSESSION` with the session ending: Windows ends this process as soon as the handler
/// returns, so the closing line is written and flushed here, on the window's thread. `logoff` is
/// the `ENDSESSION_LOGOFF` bit.
pub fn end_session_exit(logoff: bool) {
    let line = format!(
        "{} INFO canvas_daemon::exit_log: the daemon was asked to stop: {} reason={} logoff={logoff}",
        crate::storage::export_timestamp(),
        StopReason::SessionEnding.describe(),
        StopReason::SessionEnding.as_str()
    );
    write_ending_line(line, || {
        tracing::info!(
            target: crate::logging::ENDING_TARGET,
            reason = StopReason::SessionEnding.as_str(),
            logoff,
            "the daemon was asked to stop: {}",
            StopReason::SessionEnding.describe()
        );
    });
    log_stop_exit(StopReason::SessionEnding, 0);
    crate::logging::close();
}

/// A panic's payload as text. `panic!("x")` carries a `&str`, `panic!("{x}")` a `String`.
pub fn panic_message(info: &PanicHookInfo<'_>) -> String {
    let payload = info.payload();
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "a panic with a payload that is not text".to_string()
    }
}

/// The longest the panic line waits to be written straight into the log file.
const PANIC_WRITE_LIMIT: std::time::Duration = std::time::Duration::from_millis(250);

/// The longest a panic that ends the process waits for its own line. The process has nothing left
/// to do, so this is a hang guard and not a budget: the wait ends when the write does, in
/// milliseconds on a healthy disk. With [`PANIC_WRITE_LIMIT`] here, a busy PC ended the process
/// before the line was in the file.
const FATAL_WRITE_LIMIT: std::time::Duration = std::time::Duration::from_secs(5);

/// How the panic hook handles one panic.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PanicHandling {
    /// A caught effect panic: log at WARN and leave logging open.
    CaughtEffectPanic,
    /// A main-thread panic that ends the process: write the line, then close logging.
    FatalMainThread,
    /// A panic on any other thread, uncaught: log it and carry on.
    OtherThread,
}

/// Decides the hook's handling before it writes anything.
///
/// The marker comes first: a caught effect panic on the main thread (the startup
/// restore runs over `runtime.block_on` there) is not a fatal panic, and the hook must
/// neither print "the daemon panicked" nor close the log.
pub fn panic_handling(in_guarded_call: bool, is_main_thread: bool) -> PanicHandling {
    if in_guarded_call {
        PanicHandling::CaughtEffectPanic
    } else if is_main_thread {
        PanicHandling::FatalMainThread
    } else {
        PanicHandling::OtherThread
    }
}

/// Makes every panic leave a line (message, `file:line:col`, thread) before the default hook
/// runs.
///
/// A caught effect panic is logged at WARN and leaves the log open, even on the main
/// thread (#99, finding 1). A panic on the thread that installed the hook (the main
/// thread) is otherwise fatal: it ends the process, and the log guard is a `static`
/// that Rust never drops at exit, so the hook drains the log itself, bounded by
/// [`crate::logging::FLUSH_LIMIT`], before the default hook runs. A panic on any other
/// thread (a task) is logged and the daemon carries on: the hook leaves the log open
/// there, because closing it would silence every later line for everyone, and the
/// writer thread drains the line by itself.
pub fn install_panic_hook() {
    install_hook(std::sync::Arc::new(crate::logging::write_line_direct_within));
}

/// How the hook writes the panic line straight into the log file: gets the longest it may wait and
/// the line, returns `true`
/// when the line is in the file or is the writer's to finish (see `logging::write_once_within`),
/// `false` when the hook must log it through tracing instead. A test passes its own.
type DirectWrite = std::sync::Arc<dyn Fn(std::time::Duration, String) -> bool + Send + Sync>;

fn install_hook(write_direct: DirectWrite) {
    let main_thread = std::thread::current().id();
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let location = info
            .location()
            .map_or_else(|| "an unknown location".to_string(), |at| format!("{}:{}:{}", at.file(), at.line(), at.column()));
        let thread = std::thread::current();
        let message = panic_message(info);
        let thread_name = thread.name().unwrap_or("<unnamed>");
        // A panic on an effect's own thread is caught there too.
        let caught = canvas_core::effect_guard::in_guarded_call() || thread_name == canvas_html::EFFECT_THREAD_NAME;
        match panic_handling(caught, thread.id() == main_thread) {
            PanicHandling::CaughtEffectPanic => {
                // A caught effect panic: it never ends the process, so logging stays
                // open, and the engine logs its own error line too.
                tracing::warn!(message = %message, location = %location, thread = thread_name, "an effect panicked (caught)");
            }
            PanicHandling::FatalMainThread => {
            // This panic ends the process. Its line is written to the day's log file here, in one
            // bounded write: queued behind a backlog it could be lost to the 250 ms flush below
            // (#36). At most once: the tracing copy is the fallback, used only when the direct
            // write failed or had not begun when the limit passed. A write that has begun and is
            // slow owns the line, so the fallback is skipped and the line is never in the file
            // twice. Only a disk that stalls past FATAL_WRITE_LIMIT can still lose the line.
            let line = format!(
                "{} ERROR canvas_daemon::exit_log: the daemon panicked message=\"{message}\" location={location} thread={thread_name}",
                crate::storage::export_timestamp()
            );
            if !write_direct(FATAL_WRITE_LIMIT, line) {
                tracing::error!(target: crate::logging::ENDING_TARGET, message = %message, location = %location, thread = thread_name, "the daemon panicked");
            }
            crate::logging::close_within_limit();
            }
            PanicHandling::OtherThread => {
            // Written straight into the log file like the fatal one, so a day
            // at its cap still takes the panic line (#941 review). At most
            // once: the tracing copy is the fallback only, never a second copy.
            let line = format!(
                "{} ERROR canvas_daemon::exit_log: the daemon panicked message=\"{message}\" location={location} thread={thread_name}",
                crate::storage::export_timestamp()
            );
            if !write_direct(PANIC_WRITE_LIMIT, line) {
                tracing::error!(target: crate::logging::ENDING_TARGET, message = %message, location = %location, thread = thread_name, "the daemon panicked");
            }
            }
        }
        previous(info);
    }));
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Arc;

    /// Runs `run` under a subscriber that collects its lines: the crate's own helper, so that
    /// the callsite interest cache stays permissive (class `cause:timing-test`, #45).
    fn capture<R>(run: impl FnOnce() -> R) -> (R, String) {
        crate::test_logs::captured(run)
    }

    /// The hook and its DIRECT_TARGET are process-wide: only one test at a time may install the
    /// real hook, or one test's target would decide another's verdict.
    static REAL_HOOK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    /// The hook that was there before comes back at the end: hooks left behind would chain, and
    /// each one writes its own copy of the next test's panic line.
    pub(crate) fn real_hook_lock() -> RealHook {
        let lock = REAL_HOOK_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        RealHook { before: Some(std::panic::take_hook()), _lock: lock }
    }

    type PanicHook = Box<dyn Fn(&std::panic::PanicHookInfo<'_>) + Sync + Send + 'static>;

    pub(crate) struct RealHook {
        before: Option<PanicHook>,
        _lock: std::sync::MutexGuard<'static, ()>,
    }

    impl Drop for RealHook {
        fn drop(&mut self) {
            // Changing the hook while this thread unwinds from a failed assertion would abort.
            if let Some(before) = self.before.take().filter(|_| !std::thread::panicking()) {
                std::panic::set_hook(before);
            }
        }
    }

    /// Puts the direct writer's target back when the test ends, even on a failed assertion.
    struct RestoreDirectTarget;
    impl Drop for RestoreDirectTarget {
        fn drop(&mut self) {
            crate::logging::clear_direct_target_for_test();
        }
    }

    #[test]
    fn a_panic_leaves_its_message_and_location_in_the_log() {
        let _serial = real_hook_lock();
        let (caught, text) = capture(|| {
            install_panic_hook();
            std::panic::catch_unwind(|| {
                panic!("the render loop lost its sink {}", 7);
            })
        });
        assert!(caught.is_err());
        assert!(text.contains("ERROR"), "{text}");
        assert!(text.contains("the daemon panicked"), "{text}");
        assert!(text.contains("the render loop lost its sink 7"), "{text}");
        assert!(text.contains("exit_log.rs"), "the location names this file: {text}");
    }

    /// A writer that blocks every write until `release` is set: a backlog that cannot drain.
    struct StuckWriter(Arc<std::sync::atomic::AtomicBool>);

    impl std::io::Write for StuckWriter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            while !self.0.load(std::sync::atomic::Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    /// #36, through the real hook: the log queue is stuck (nothing queued reaches the file), the
    /// main thread panics, and the panic line is in the file exactly once. With the hook on the
    /// queue path (the old hook) the line is behind the backlog and the file holds nothing.
    ///
    /// The write is waited for by the helper's end, so the file is read after the line landed: a
    /// machine that is slow to start the helper thread must not decide the verdict (class
    /// `cause:timing-test`, #72).
    #[test]
    fn the_panic_hook_leaves_its_line_in_the_file_while_the_queue_is_stuck() {
        let _serial = real_hook_lock();
        let dir = std::env::temp_dir().join(format!("canvas-rgb-hook-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let release = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (stuck, stuck_guard) = tracing_appender::non_blocking(StuckWriter(release.clone()));
        let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(stuck).finish();
        let (d, n) = (dir.clone(), "canvas-rgbd".to_string());
        // The keeper first: this capture has a subscriber of its own, so the interest cache must
        // not answer `never` for a callsite another thread reached (class `cause:timing-test`).
        crate::test_logs::keep_the_interest_cache_permissive();
        let caught = tracing::subscriber::with_default(subscriber, || {
            install_hook(std::sync::Arc::new(move |_limit, line| {
                let (d, n) = (d.clone(), n.clone());
                crate::logging::write_once_waiting(
                    |finished| crate::logging::helper_finished(&finished, crate::logging::HANG_GUARD),
                    move || crate::logging::write_line_direct(&d, &n, &line),
                )
            }));
            for i in 0..100 {
                tracing::error!("queued behind the backlog {i}");
            }
            std::panic::catch_unwind(|| panic!("the main thread lost its sink behind a stuck queue"))
        });
        assert!(caught.is_err());

        let text: String = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| std::fs::read_to_string(e.path()).unwrap_or_default())
            .collect();
        release.store(true, std::sync::atomic::Ordering::SeqCst);
        drop(stuck_guard);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            text.matches("the main thread lost its sink behind a stuck queue").count(),
            1,
            "the panic line is in the file once, with the queue stuck: {text:?}"
        );
        assert!(!text.contains("queued behind the backlog"), "the stuck queue never reached the file: {text}");
    }

    /// #36, through the PRODUCTION hook: `install_panic_hook` installs
    /// `logging::write_line_direct_within`, which reads DIRECT_TARGET and writes today's file
    /// itself. The earlier test injects its own writer, so it passes even if the hook is put back
    /// on the queue. Here the log queue is stuck (nothing queued reaches the file), the main
    /// thread panics, and the panic line is in today's file exactly once. With the old queue-only
    /// hook the file holds nothing, so this test fails.
    ///
    /// The direct write waits for the helper's own end (`write_once_within`), so the file is read
    /// after the line landed: no clock decides the verdict (class `cause:timing-test`, #72).
    #[test]
    fn the_real_hook_writes_the_panic_line_to_todays_file_while_the_queue_is_stuck() {
        let _serial = real_hook_lock();
        let dir = std::env::temp_dir().join(format!("canvas-rgb-real-hook-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let name = "canvas-rgbd".to_string();
        crate::logging::set_direct_target_for_test(dir.clone(), name.clone());
        let _restore = RestoreDirectTarget;

        let release = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (stuck, stuck_guard) = tracing_appender::non_blocking(StuckWriter(release.clone()));
        let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(stuck).finish();
        // The keeper first: this capture has a subscriber of its own, so the interest cache must
        // not answer `never` for a callsite another thread reached (class `cause:timing-test`).
        crate::test_logs::keep_the_interest_cache_permissive();
        let caught = tracing::subscriber::with_default(subscriber, || {
            install_panic_hook();
            for i in 0..100 {
                tracing::error!("queued behind the backlog {i}");
            }
            std::panic::catch_unwind(|| panic!("the main thread lost its sink behind a stuck queue"))
        });
        assert!(caught.is_err());

        let text = std::fs::read_to_string(crate::logging::todays_log_file(&dir, &name)).unwrap_or_default();
        release.store(true, std::sync::atomic::Ordering::SeqCst);
        drop(stuck_guard);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            text.matches("the main thread lost its sink behind a stuck queue").count(),
            1,
            "the production hook put the panic line in today's file once: {text:?}"
        );
        assert!(!text.contains("queued behind the backlog"), "the stuck queue never reached the file: {text}");
    }

    /// A panic that ends the process waits for its line far longer than one the daemon survives:
    /// the short limit ended the process on a busy PC with the write still under way. The writer
    /// records the limit it is given, so no clock decides the verdict (class `cause:timing-test`).
    #[test]
    fn only_a_fatal_panic_waits_long_for_its_line() {
        let _serial = real_hook_lock();
        let limits = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = Arc::clone(&limits);
        install_hook(Arc::new(move |limit, _line| {
            seen.lock().unwrap().push(limit);
            true
        }));
        let _ = std::panic::catch_unwind(|| panic!("the main thread ends"));
        let _ = std::thread::spawn(|| panic!("a task ends")).join();
        assert_eq!(*limits.lock().unwrap(), [FATAL_WRITE_LIMIT, PANIC_WRITE_LIMIT]);
        assert!(FATAL_WRITE_LIMIT >= std::time::Duration::from_secs(5), "a hang guard, not a budget");
    }

    /// #941 review: today's file is already at its cap. The closing line, the
    /// stop-request line and a panic on another thread still reach the file
    /// (written straight in, once each); an ordinary line through the capped
    /// writer does not.
    #[test]
    fn ending_lines_reach_todays_file_even_at_the_cap() {
        let _serial = real_hook_lock();
        let dir = std::env::temp_dir().join(format!("canvas-rgb-at-cap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let name = "canvas-rgbd".to_string();
        let today = crate::logging::todays_log_file(&dir, &name);
        let cap = crate::logging::MAX_BYTES_PER_DAY;
        std::fs::write(&today, vec![b'x'; cap as usize]).unwrap();
        crate::logging::set_direct_target_for_test(dir.clone(), name.clone());
        let _restore = RestoreDirectTarget;

        install_panic_hook();
        // An ordinary line, through the capped writer seeded at the cap.
        {
            use std::io::Write;
            let file = std::fs::OpenOptions::new().append(true).open(&today).unwrap();
            let mut capped = crate::logging::CappedWriter::new(file, cap, Box::new(|| 0), Box::new(move |_| cap));
            capped.write_all(b"an ordinary line past the cap\n").unwrap();
            capped.flush().unwrap();
        }
        log_stop_requested(StopReason::Api);
        log_exit("stopped: the API's quit route was called", 0);
        let joined = std::thread::spawn(|| panic!("another thread lost its sink at the cap")).join();
        assert!(joined.is_err(), "the other thread panicked");

        let text = std::fs::read_to_string(&today).unwrap();
        assert!(!text.contains("an ordinary line past the cap"), "the ordinary line was written past the cap");
        assert_eq!(text.matches("canvas-rgbd is exiting").count(), 1, "the closing line landed once: …");
        assert_eq!(text.matches("the daemon was asked to stop").count(), 1, "the stop line landed once: …");
        assert_eq!(text.matches("another thread lost its sink at the cap").count(), 1, "the panic line landed once: …");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_static_str_panic_is_logged_too() {
        let _serial = real_hook_lock();
        let (_, text) = capture(|| {
            install_panic_hook();
            let _ = std::panic::catch_unwind(|| panic!("plain text"));
        });
        assert!(text.contains("plain text"), "{text}");
    }

    #[test]
    fn every_stop_reason_has_a_distinct_name_and_a_sentence() {
        let all = [
            StopReason::CtrlC,
            StopReason::CtrlBreak,
            StopReason::ConsoleClose,
            StopReason::ConsoleLogoff,
            StopReason::ConsoleShutdown,
            StopReason::Api,
            StopReason::SessionEnding,
            StopReason::QuitDeadline,
        ];
        let mut names: Vec<_> = all.iter().map(|r| r.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), all.len());
        assert!(StopReason::ConsoleLogoff.describe().contains("CTRL_LOGOFF_EVENT"));
        assert!(StopReason::ConsoleShutdown.describe().contains("CTRL_SHUTDOWN_EVENT"));
        assert!(StopReason::ConsoleClose.describe().contains("CTRL_CLOSE_EVENT"));
    }

    #[test]
    fn the_closing_line_has_the_reason_and_code_and_a_failure_is_an_error() {
        let _serial = real_hook_lock();
        let (_, text) = capture(|| {
            log_exit("the API port 9430 is taken by pid 4242", 1);
            log_exit("api", 0);
        });
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2, "{text}");
        assert!(lines[0].contains("ERROR") && lines[0].contains("taken by pid 4242") && lines[0].contains("code=1"), "{}", lines[0]);
        assert!(lines[1].contains("INFO") && lines[1].contains("reason=\"api\"") && lines[1].contains("code=0"), "{}", lines[1]);
    }

    /// The Win32 values are written as literals here, from the `SetConsoleCtrlHandler` docs, so
    /// a swapped arm in `from_ctrl_type` (or a wrong constant) fails.
    #[test]
    fn each_console_event_maps_to_its_own_reason() {
        assert_eq!(StopReason::from_ctrl_type(0), Some(StopReason::CtrlC));
        assert_eq!(StopReason::from_ctrl_type(1), Some(StopReason::CtrlBreak));
        assert_eq!(StopReason::from_ctrl_type(2), Some(StopReason::ConsoleClose));
        assert_eq!(StopReason::from_ctrl_type(5), Some(StopReason::ConsoleLogoff));
        assert_eq!(StopReason::from_ctrl_type(6), Some(StopReason::ConsoleShutdown));
        for unknown in [3, 4, 7, 100] {
            assert_eq!(StopReason::from_ctrl_type(unknown), None, "{unknown}");
        }
        assert_eq!(
            (CTRL_C_EVENT, CTRL_BREAK_EVENT, CTRL_CLOSE_EVENT, CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT),
            (0, 1, 2, 5, 6)
        );
    }

    #[test]
    fn a_session_end_leaves_a_closing_line_with_its_code() {
        let _serial = real_hook_lock();
        let (_, text) = capture(|| end_session_exit(true));
        assert!(text.contains("WM_ENDSESSION") && text.contains("session-ending"), "{text}");
        let closing = text.lines().find(|l| l.contains("canvas-rgbd is exiting")).expect("a closing line");
        assert!(closing.contains("code=0") && closing.contains("WM_ENDSESSION"), "{closing}");
    }

    #[test]
    fn the_watchdog_exit_names_the_deadline_and_its_code() {
        let _serial = real_hook_lock();
        let (_, text) = capture(|| log_stop_exit(StopReason::QuitDeadline, 0));
        assert!(text.contains("quit deadline passed") && text.contains("code=0"), "{text}");
    }

    #[test]
    fn a_stop_request_logs_the_reason() {
        let _serial = real_hook_lock();
        let (_, text) = capture(|| log_stop_requested(StopReason::ConsoleShutdown));
        assert!(text.contains("console-shutdown") && text.contains("CTRL_SHUTDOWN_EVENT"), "{text}");
    }

    /// #99, finding 1: a caught effect panic is never the fatal one, on any thread.
    #[test]
    fn the_hook_treats_a_guarded_panic_as_caught_on_every_thread() {
        assert_eq!(panic_handling(true, true), PanicHandling::CaughtEffectPanic);
        assert_eq!(panic_handling(true, false), PanicHandling::CaughtEffectPanic);
        assert_eq!(panic_handling(false, true), PanicHandling::FatalMainThread);
        assert_eq!(panic_handling(false, false), PanicHandling::OtherThread);
    }

    /// #1150: a panic on an effect's own thread is caught there, so it reads as a caught effect
    /// panic, not as the daemon's.
    #[test]
    fn a_panic_on_an_effects_thread_is_a_caught_effect_panic() {
        let _serial = real_hook_lock();
        let (joined, text) = capture(|| {
            install_panic_hook();
            let log = tracing::dispatcher::get_default(Clone::clone);
            std::thread::Builder::new()
                .name(canvas_html::EFFECT_THREAD_NAME.to_string())
                .spawn(move || tracing::dispatcher::with_default(&log, || panic!("a drawing call failed")))
                .expect("a thread")
                .join()
        });
        assert!(joined.is_err());
        assert!(text.contains("WARN") && text.contains("an effect panicked (caught)"), "{text}");
        assert!(!text.contains("the daemon panicked"), "{text}");
    }

    /// The marker the hook asks is set inside a guarded call, and cleared after.
    #[test]
    fn the_marker_is_set_inside_a_guarded_call() {
        use canvas_core::effect_guard::{in_guarded_call, run_guarded};
        assert!(!in_guarded_call());
        run_guarded(|| assert!(in_guarded_call(), "the marker is true inside the guard"));
        assert!(!in_guarded_call());
    }
}
