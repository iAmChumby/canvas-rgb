//! G2: sleep, shutdown, lock and monitors-off.
//!
//! - Suspend and shutdown: write black, then park. On resume the active effect comes
//!   back (the OpenRGB connection is made first).
//! - Lock and monitors-off: leave the lighting as it is, unless the
//!   "black on lock and monitors off" setting is on (it is off by default). Then the lights
//!   are held black until the unlock, or until the monitors are on again.
//!
//! The Windows notifications arrive on their own thread, because the message loop must
//! run on the thread that created the window.

use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::Arc;
use std::time::Duration;

use crate::api::output::Hold;
use crate::state::App;

/// What the daemon should do for a power event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerEvent {
    /// The machine is suspending.
    Suspend,
    /// The machine is resuming.
    Resume,
    /// The machine is shutting down or logging off.
    Shutdown,
    /// The shutdown or sign-out was canceled.
    ShutdownCanceled,
    /// The session was locked.
    Lock,
    /// The session was unlocked.
    Unlock,
    /// The monitors were turned off.
    MonitorsOff,
    /// The monitors were turned on.
    MonitorsOn,
}

/// What the daemon did about a power event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerAction {
    /// Nothing happened.
    None,
    /// The lighting went black and the render loop parked.
    BlackAndPark,
    /// The previous power state was restored.
    Restored,
}

/// How long a sleep or shutdown notification holds Windows back while the black frame goes out
/// (#947). Windows allows about two seconds for `PBT_APMSUSPEND` (Microsoft, "PBT_APMSUSPEND
/// event").
pub const GOODBYE_WAIT: Duration = Duration::from_secs(1);

/// One notification on its way to the daemon.
pub struct Notice {
    pub event: PowerEvent,
    /// Dropped once the event is handled and, for a goodbye, its frames are written.
    done: Option<SyncSender<()>>,
}

/// Hands `event` to the daemon. A sleep or a shutdown waits, at most [`GOODBYE_WAIT`], for the
/// black frame: Windows carries on as soon as the caller returns.
pub fn notify(events: &Sender<Notice>, event: PowerEvent) {
    let (done, handled) = match event {
        PowerEvent::Suspend | PowerEvent::Shutdown => {
            let (done, handled) = std::sync::mpsc::sync_channel(1);
            (Some(done), Some(handled))
        }
        _ => (None, None),
    };
    if events.send(Notice { event, done }).is_err() {
        tracing::warn!(?event, "the power event could not be delivered; the handler is gone");
        return;
    }
    if let Some(handled) = handled {
        if handled.recv_timeout(GOODBYE_WAIT) == Err(RecvTimeoutError::Timeout) {
            tracing::warn!(?event, "the black frame was not written in time; Windows goes on");
        }
    }
}

/// Handles the notices until their senders are gone. Runs on a blocking thread.
pub fn serve(app: Arc<App>, notices: Receiver<Notice>, handle: tokio::runtime::Handle) {
    let mut watcher = PowerWatcher::new();
    while let Ok(Notice { event, done }) = notices.recv() {
        let action = handle.block_on(crate::power::handle(&app, &mut watcher, event));
        tracing::info!(?event, ?action, "a power event was handled");
        if done.is_some() {
            let _ = handle.block_on(async { tokio::time::timeout(GOODBYE_WAIT, app.last_frame.written()).await });
        }
    }
}

/// Whether a session-end message only asks this application to close, from the flags in its
/// `lParam` (Microsoft, "WM_ENDSESSION message" and "Guidelines for Applications"):
///
/// - `ENDSESSION_CLOSEAPP` alone: the Restart Manager wants a file or a resource back. The session
///   goes on, and so does this process, so nothing is darkened and no closing line is written.
/// - with `ENDSESSION_LOGOFF`: "the user is logging off", which ends the process: a session end.
/// - with `ENDSESSION_CRITICAL`: "the application is forced to shut down": an end too.
/// - without `ENDSESSION_CLOSEAPP` (a shutdown, a restart, a logoff): a session end.
pub fn close_request(lparam: isize) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{ENDSESSION_CLOSEAPP, ENDSESSION_CRITICAL, ENDSESSION_LOGOFF};
    let flags = lparam as u32;
    flags & ENDSESSION_CLOSEAPP != 0 && flags & (ENDSESSION_LOGOFF | ENDSESSION_CRITICAL) == 0
}

/// The event for one session-end message. `WM_QUERYENDSESSION` asks whether the session may end;
/// `WM_ENDSESSION` says whether it does (`wParam` FALSE: someone canceled). A [`close_request`]
/// is no event.
pub fn session_event(message: u32, wparam: usize, lparam: isize) -> Option<PowerEvent> {
    use windows::Win32::UI::WindowsAndMessaging::{WM_ENDSESSION, WM_QUERYENDSESSION};
    if close_request(lparam) {
        return None;
    }
    match message {
        WM_QUERYENDSESSION => Some(PowerEvent::Shutdown),
        WM_ENDSESSION if wparam == 0 => Some(PowerEvent::ShutdownCanceled),
        WM_ENDSESSION => Some(PowerEvent::Shutdown),
        _ => None,
    }
}

/// The state the daemon keeps across a power event.
pub struct PowerWatcher {
    /// Whether the daemon is handling a suspend right now.
    suspended: bool,
}

impl PowerWatcher {
    pub fn new() -> Self {
        Self { suspended: false }
    }

    /// Whether a suspend is in progress.
    pub fn suspended(&self) -> bool {
        self.suspended
    }
}

impl Default for PowerWatcher {
    fn default() -> Self {
        Self::new()
    }
}

/// What a resume resets outside the engine: the OpenRGB adapters forget which controllers are in
/// custom mode. Returns how many adapters were told.
pub fn on_resume() -> usize {
    canvas_adapters::note_resume()
}

// Windows' own numbers and ids (#878): a mistyped one registers without an error and never
// notifies (#875). `PBT_APMRESUMESUSPEND` follows the automatic resume when a user woke the PC.
pub use windows::Win32::UI::WindowsAndMessaging::{
    PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, PBT_APMSUSPEND, PBT_POWERSETTINGCHANGE,
};
/// `GUID_CONSOLE_DISPLAY_STATE`: its data is a `DWORD`, 0 off, 1 on, 2 dimmed.
pub const CONSOLE_DISPLAY_STATE: u128 =
    windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE.to_u128();

/// Turns the display-state notifications into events.
#[derive(Debug, Default)]
pub struct DisplayState {
    /// Whether the value Windows sends on registering has been taken.
    seen: bool,
}

impl DisplayState {
    pub const fn new() -> Self {
        Self { seen: false }
    }

    /// The event for one `PBT_POWERSETTINGCHANGE`. The first value is what the display was
    /// doing when the daemon started, not a change, so it is no event: a daemon that starts
    /// with the display off holds nothing. A dimmed display is on.
    pub fn event(&mut self, setting: u128, data: &[u8]) -> Option<PowerEvent> {
        if setting != CONSOLE_DISPLAY_STATE {
            return None;
        }
        let state = u32::from_le_bytes(data.try_into().ok()?);
        if !std::mem::replace(&mut self.seen, true) {
            return None;
        }
        match state {
            0 => Some(PowerEvent::MonitorsOff),
            1 | 2 => Some(PowerEvent::MonitorsOn),
            _ => None,
        }
    }
}

/// Turns one suspend or resume notification into the event the daemon acts on. Pure, so it is
/// tested on any platform.
///
/// Display-state changes carry data, so [`DisplayState`] reads them.
pub fn classify_power_notification(kind: u32) -> Option<PowerEvent> {
    match kind {
        PBT_APMSUSPEND => Some(PowerEvent::Suspend),
        PBT_APMRESUMESUSPEND | PBT_APMRESUMEAUTOMATIC => Some(PowerEvent::Resume),
        _ => None,
    }
}

/// Applies a power event to the daemon.
///
/// Returns what the daemon did, so the caller can log it.
pub async fn handle(app: &Arc<App>, watcher: &mut PowerWatcher, event: PowerEvent) -> PowerAction {
    match event {
        PowerEvent::Suspend | PowerEvent::Shutdown => {
            watcher.suspended = true;
            crate::api::output::park(app, Hold::Suspend);
            tracing::info!(reason = ?event, "wrote black and parked");
            PowerAction::BlackAndPark
        }
        PowerEvent::Resume => {
            watcher.suspended = false;
            // The OpenRGB connection is made first, then the effect comes back.
            tracing::info!(reason = "resume", "restoring the output");
            // A sleep cuts power to some controllers (the ENE DRAM sticks fall back to their
            // built-in rainbow), so each one is switched to custom mode again on its next frame (#5).
            let adapters = on_resume();
            tracing::info!(adapters, "the OpenRGB controllers will re-enter custom mode");
            end(app, event, Hold::Suspend).await
        }
        PowerEvent::Lock | PowerEvent::MonitorsOff => {
            // Held across the park, so a save that turns the setting off cannot land between.
            let store = app.store.read().await;
            if store.config.settings.black_on_lock {
                let hold = if event == PowerEvent::Lock { Hold::Lock } else { Hold::MonitorsOff };
                crate::api::output::park(app, hold);
                tracing::info!(reason = ?event, "holding the lights black because the setting is on");
                PowerAction::BlackAndPark
            } else {
                tracing::info!(reason = ?event, "left the lighting as it is");
                PowerAction::None
            }
        }
        PowerEvent::ShutdownCanceled => {
            watcher.suspended = false;
            end(app, event, Hold::Suspend).await
        }
        PowerEvent::Unlock => end(app, event, Hold::Lock).await,
        PowerEvent::MonitorsOn => end(app, event, Hold::MonitorsOff).await,
    }
}

/// Ends one hold on the lights.
async fn end(app: &Arc<App>, event: PowerEvent, hold: Hold) -> PowerAction {
    let stored = app.effective_output(&app.store.read().await.config.settings).0;
    if crate::api::output::unpark(app, hold, stored) {
        PowerAction::Restored
    } else {
        tracing::info!(reason = ?event, "nothing to restore, or another reason still holds the lights");
        PowerAction::None
    }
}

/// The Windows side of the watcher: a hidden window that receives the session notifications
/// (lock, unlock, sign-out, shutdown).
///
/// The window lives on its own thread, because a message loop must run on the thread
/// that created the window.
#[cfg(windows)]
pub mod windows_watcher {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::Power::{
        RegisterPowerSettingNotification, RegisterSuspendResumeNotification,
        DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, POWERBROADCAST_SETTING,
    };
    use windows::Win32::System::RemoteDesktop::WTSRegisterSessionNotification;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, GetPropW, PostQuitMessage,
        RegisterClassW, SetPropW, TranslateMessage, DEVICE_NOTIFY_CALLBACK, WINDOW_EX_STYLE,
        WINDOW_STYLE, ENDSESSION_LOGOFF, WM_CLOSE, WM_ENDSESSION, WM_QUERYENDSESSION,
        WM_WTSSESSION_CHANGE, WNDCLASSW,
    };

    /// The window class name.
    const CLASS_NAME: PCWSTR = w!("CanvasRgbPowerWatcher");

    /// Starts the watcher thread. Every event is sent on the channel.
    pub fn start(events: Sender<Notice>) -> std::io::Result<()> {
        std::thread::Builder::new()
            .name("canvas-rgb-power".into())
            .spawn(move || {
                if let Err(e) = run(events) {
                    tracing::warn!(error = %e, "the power watcher stopped");
                }
            })
            .map(|_| ())
    }

    /// The message loop.
    fn run(events: Sender<Notice>) -> Result<(), String> {
        unsafe {
            let hwnd = create_window()?;

            match WTSRegisterSessionNotification(
                hwnd,
                windows::Win32::System::RemoteDesktop::NOTIFY_FOR_THIS_SESSION,
            ) {
                Ok(()) => tracing::info!("registered for session notifications (lock, unlock)"),
                Err(e) => tracing::warn!(error = %e, "WTSRegisterSessionNotification failed; lock and unlock will not arrive"),
            }

            // Sleep, wake and display state do not come through this window (see
            // `register_power_notifications`).
            register_power_notifications(events.clone());

            set_sender(hwnd, events);

            let mut message = windows::Win32::UI::WindowsAndMessaging::MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }

            PostQuitMessage(0);
            Ok(())
        }
    }

    /// Creates the hidden window. It is top-level and never shown: Windows sends the session-end
    /// messages to top-level windows, and a message-only window "does not receive broadcast
    /// messages" (Microsoft, "Window Features").
    unsafe fn create_window() -> Result<HWND, String> {
        let instance = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).unwrap_or_default();
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: CLASS_NAME,
            ..Default::default()
        };
        // Zero when the class is already there; creating the window then says whether it is.
        let _ = RegisterClassW(&class);
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS_NAME,
            w!(""),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .map_err(|e| e.to_string())
    }

    /// Gives the window procedure the channel. It lives as long as the process.
    unsafe fn set_sender(hwnd: HWND, events: Sender<Notice>) {
        let sender_ptr = Box::into_raw(Box::new(events));
        let _ = SetPropW(hwnd, w!("canvas-rgb-events"), Some(HANDLE(sender_ptr as *mut core::ffi::c_void)));
    }

    /// Whether the first power notification has been logged.
    static FIRST_NOTIFICATION: AtomicBool = AtomicBool::new(false);

    /// What the display-state notifications have said so far.
    static DISPLAY: Mutex<DisplayState> = Mutex::new(DisplayState::new());

    /// Registers for sleep, wake and display-state notifications with
    /// `DEVICE_NOTIFY_CALLBACK`: Windows calls a function on one of its own threads, so no
    /// window is involved.
    ///
    /// Why not the message-only window (#5): Microsoft documents that a message-only window "does
    /// not receive broadcast messages" (Window Features, Message-Only Windows), and the daemon
    /// logged no suspend or resume across real sleeps while the same window did receive lock and
    /// unlock. `RegisterSuspendResumeNotification` and `RegisterPowerSettingNotification` both
    /// accept `DEVICE_NOTIFY_CALLBACK` with a `DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS`, the form that needs no
    /// window. The registrations live as long as the process, so
    /// they are never unregistered. Every result is logged.
    fn register_power_notifications(events: Sender<Notice>) {
        // The sender and the parameters live as long as the process.
        let context: &'static Sender<Notice> = Box::leak(Box::new(events));
        let params: &'static mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS =
            Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
                Callback: Some(power_callback),
                Context: context as *const Sender<Notice> as *mut core::ffi::c_void,
            }));
        let recipient = HANDLE(params as *mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS as *mut core::ffi::c_void);
        unsafe {
            match RegisterSuspendResumeNotification(recipient, DEVICE_NOTIFY_CALLBACK) {
                Ok(handle) => tracing::info!(registration_null = handle.0 == 0, "registered for suspend and resume notifications"),
                Err(e) => tracing::warn!(error = %e, "RegisterSuspendResumeNotification failed; sleep and wake will not reach the daemon"),
            }
            let guid = &windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
            match RegisterPowerSettingNotification(recipient, guid, DEVICE_NOTIFY_CALLBACK) {
                Ok(handle) => tracing::info!(registration_null = handle.0 == 0, "registered for the display state"),
                Err(e) => tracing::warn!(error = %e, "RegisterPowerSettingNotification failed; monitors off will not reach the daemon"),
            }
        }
    }

    /// The power callback (`DeviceNotifyCallbackRoutine`), called on a system thread.
    unsafe extern "system" fn power_callback(
        context: *const core::ffi::c_void,
        kind: u32,
        setting: *const core::ffi::c_void,
    ) -> u32 {
        if !FIRST_NOTIFICATION.swap(true, Ordering::SeqCst) {
            tracing::info!(kind, "the first power notification arrived");
        }
        let event = if kind == PBT_POWERSETTINGCHANGE {
            display_event(setting)
        } else {
            classify_power_notification(kind)
        };
        tracing::debug!(kind, ?event, "a power notification");
        if let (Some(event), false) = (event, context.is_null()) {
            notify(&*(context as *const Sender<Notice>), event);
        }
        0
    }

    /// Reads the `POWERBROADCAST_SETTING` of a `PBT_POWERSETTINGCHANGE`.
    unsafe fn display_event(setting: *const core::ffi::c_void) -> Option<PowerEvent> {
        if setting.is_null() {
            return None;
        }
        let setting = setting.cast::<POWERBROADCAST_SETTING>();
        let data = std::slice::from_raw_parts(
            std::ptr::addr_of!((*setting).Data).cast::<u8>(),
            (*setting).DataLength as usize,
        );
        let id = (*setting).PowerSetting.to_u128();
        tracing::info!(?data, "a display-state notification");
        DISPLAY.lock().unwrap_or_else(|e| e.into_inner()).event(id, data)
    }

    /// Reads the sender back out of the window's properties.
    unsafe fn sender(hwnd: HWND) -> Option<&'static Sender<Notice>> {
        let ptr = GetPropW(hwnd, w!("canvas-rgb-events"));
        if ptr.0.is_null() {
            return None;
        }
        Some(&*(ptr.0 as *const Sender<Notice>))
    }

    /// The window procedure.
    unsafe extern "system" fn window_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            WM_QUERYENDSESSION | WM_ENDSESSION => {
                let logoff = lparam.0 as u32 & ENDSESSION_LOGOFF != 0;
                if message == WM_QUERYENDSESSION {
                    tracing::warn!(logoff, "WM_QUERYENDSESSION: Windows asks whether the session may end");
                } else {
                    tracing::warn!(session_ending = wparam.0 != 0, logoff, "WM_ENDSESSION received");
                }
                if let (Some(event), Some(sender)) = (session_event(message, wparam.0, lparam.0), sender(hwnd)) {
                    notify(sender, event);
                }
                if message == WM_QUERYENDSESSION {
                    return LRESULT(1);
                }
                // wParam is TRUE when the session really ends. Windows ends this process once the
                // handler returns, so the closing line is written and flushed now (#19).
                if wparam.0 != 0 && !close_request(lparam.0) {
                    crate::exit_log::end_session_exit(logoff);
                }
                LRESULT(0)
            }
            // The window stays: nothing closes the daemon through it.
            WM_CLOSE => LRESULT(0),
            WM_WTSSESSION_CHANGE => {
                match wparam.0 as u32 {
                    0x7 => {
                        // WTS_SESSION_LOCK
                        if let Some(sender) = sender(hwnd) {
                            notify(sender, PowerEvent::Lock);
                        }
                    }
                    0x8 => {
                        // WTS_SESSION_UNLOCK
                        if let Some(sender) = sender(hwnd) {
                            notify(sender, PowerEvent::Unlock);
                        }
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows::core::BOOL;
        use windows::Win32::UI::WindowsAndMessaging::{
            DestroyWindow, EnumWindows, IsWindow, IsWindowVisible, SendMessageW, ENDSESSION_CRITICAL,
        };

        unsafe extern "system" fn find(hwnd: HWND, wanted: LPARAM) -> BOOL {
            BOOL::from(hwnd.0 as isize != wanted.0)
        }

        /// #947: Windows sends the session-end messages to top-level windows, the ones
        /// `EnumWindows` lists. A canceled end is not another shutdown.
        #[test]
        fn the_watcher_window_is_top_level_and_hears_a_canceled_shutdown() {
            unsafe {
                let hwnd = create_window().expect("the window");
                // `EnumWindows` fails when the callback stops it, which is when it found ours.
                assert!(EnumWindows(Some(find), LPARAM(hwnd.0 as isize)).is_err(), "not a top-level window");
                assert!(!IsWindowVisible(hwnd).as_bool());
                let (tx, rx) = std::sync::mpsc::channel();
                set_sender(hwnd, tx);
                // Nobody handles the notice here, so the sender's wait ends with its drop.
                let heard = std::thread::spawn(move || rx.iter().take(2).map(|n| n.event).collect::<Vec<_>>());
                assert_eq!(SendMessageW(hwnd, WM_QUERYENDSESSION, Some(WPARAM(0)), Some(LPARAM(0))).0, 1);
                SendMessageW(hwnd, WM_ENDSESSION, Some(WPARAM(0)), Some(LPARAM(0)));
                assert_eq!(heard.join().unwrap(), [PowerEvent::Shutdown, PowerEvent::ShutdownCanceled]);
                SendMessageW(hwnd, WM_CLOSE, Some(WPARAM(0)), Some(LPARAM(0)));
                assert!(IsWindow(Some(hwnd)).as_bool(), "a close destroyed the window");
                DestroyWindow(hwnd).expect("the window goes");
            }
        }

        #[derive(Clone, Default)]
        struct Log(std::sync::Arc<Mutex<Vec<u8>>>);

        impl std::io::Write for Log {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        /// #947: a Restart Manager close request ends no process by itself, so it blacks nothing and
        /// writes no closing line. With a logoff or a forced shutdown the process does end.
        #[test]
        fn a_restart_manager_close_request_is_not_the_end_of_the_session() {
        // The ending lines go straight to the log file while another test has one set up.
        let _serial = crate::exit_log::tests::real_hook_lock();
            const CLOSEAPP: isize = 0x1;
            let heard = |message: u32, wparam: usize, lparam: isize| unsafe {
                let hwnd = create_window().expect("the window");
                let (tx, rx) = std::sync::mpsc::channel();
                set_sender(hwnd, tx);
                // The lock after it marks the end of what the message sent.
                let events = std::thread::spawn(move || {
                    rx.iter().map(|n| n.event).take_while(|e| *e != PowerEvent::Lock).collect::<Vec<_>>()
                });
                let log = Log::default();
                let writer = log.clone();
                let subscriber = tracing_subscriber::fmt().with_writer(move || writer.clone()).finish();
                tracing::subscriber::with_default(subscriber, || {
                    SendMessageW(hwnd, message, Some(WPARAM(wparam)), Some(LPARAM(lparam)));
                });
                SendMessageW(hwnd, WM_WTSSESSION_CHANGE, Some(WPARAM(7)), Some(LPARAM(0)));
                let events = events.join().unwrap();
                DestroyWindow(hwnd).expect("the window goes");
                let closed = String::from_utf8_lossy(&log.0.lock().unwrap()).contains("asked to stop");
                (events, closed)
            };
            let logoff = ENDSESSION_LOGOFF as isize;
            let critical = ENDSESSION_CRITICAL as isize;
            assert_eq!(heard(WM_QUERYENDSESSION, 0, CLOSEAPP), (vec![], false), "query");
            assert_eq!(heard(WM_ENDSESSION, 1, CLOSEAPP), (vec![], false), "end");
            assert_eq!(heard(WM_ENDSESSION, 0, CLOSEAPP), (vec![], false), "canceled");
            for flags in [CLOSEAPP | logoff, CLOSEAPP | critical] {
                assert_eq!(heard(WM_QUERYENDSESSION, 0, flags), (vec![PowerEvent::Shutdown], false), "{flags:#x}");
                assert_eq!(heard(WM_ENDSESSION, 1, flags), (vec![PowerEvent::Shutdown], true), "{flags:#x}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_watcher_starts_running() {
        let watcher = PowerWatcher::new();
        assert!(!watcher.suspended());
    }

    #[test]
    fn suspend_and_both_resume_notifications_are_classified() {
        assert_eq!(classify_power_notification(PBT_APMSUSPEND), Some(PowerEvent::Suspend));
        assert_eq!(classify_power_notification(PBT_APMRESUMEAUTOMATIC), Some(PowerEvent::Resume));
        assert_eq!(classify_power_notification(PBT_APMRESUMESUSPEND), Some(PowerEvent::Resume));
        assert_eq!(classify_power_notification(0xA), None);
        assert_eq!(classify_power_notification(PBT_POWERSETTINGCHANGE), None);
    }

    #[test]
    fn display_state_changes_are_events_and_the_first_value_is_not() {
        let value = |v: u32| v.to_le_bytes();
        for first in [0, 1, 2] {
            let mut display = DisplayState::new();
            assert_eq!(display.event(CONSOLE_DISPLAY_STATE, &value(first)), None, "first value {first}");
            assert_eq!(display.event(CONSOLE_DISPLAY_STATE, &value(0)), Some(PowerEvent::MonitorsOff));
            assert_eq!(display.event(CONSOLE_DISPLAY_STATE, &value(2)), Some(PowerEvent::MonitorsOn), "dimmed is on");
            assert_eq!(display.event(CONSOLE_DISPLAY_STATE, &value(1)), Some(PowerEvent::MonitorsOn));
        }
        let mut display = DisplayState::new();
        assert_eq!(display.event(1, &value(0)), None, "another setting");
        assert_eq!(display.event(CONSOLE_DISPLAY_STATE, &[0]), None, "short data");
        assert_eq!(display.event(CONSOLE_DISPLAY_STATE, &value(1)), None, "neither counted as the first");
        assert_eq!(display.event(CONSOLE_DISPLAY_STATE, &value(9)), None);
    }
}
