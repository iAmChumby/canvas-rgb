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

use std::sync::Arc;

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

/// `PBT_APMSUSPEND`: the system is suspending.
pub const PBT_APMSUSPEND: u32 = 0x4;
/// `PBT_APMRESUMESUSPEND`: resumed by user input (sent after the automatic one).
pub const PBT_APMRESUMESUSPEND: u32 = 0x7;
/// `PBT_APMRESUMEAUTOMATIC`: sent on every resume.
pub const PBT_APMRESUMEAUTOMATIC: u32 = 0x12;

/// `PBT_POWERSETTINGCHANGE`: a registered power setting changed.
pub const PBT_POWERSETTINGCHANGE: u32 = 0x8013;
/// `GUID_CONSOLE_DISPLAY_STATE`: its data is a `DWORD`, 0 off, 1 on, 2 dimmed.
pub const CONSOLE_DISPLAY_STATE: u128 = 0x6fe69556_704a_47a0_8f24_c28d936fda47;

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

/// The Windows side of the watcher: a hidden message-only window that receives the
/// power, session and display notifications.
///
/// The window lives on its own thread, because a message loop must run on the thread
/// that created the window.
#[cfg(windows)]
pub mod windows_watcher {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::Sender;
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
        RegisterClassW, SetPropW, TranslateMessage, DEVICE_NOTIFY_CALLBACK, HWND_MESSAGE,
        WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_ENDSESSION, WM_QUERYENDSESSION,
        WM_WTSSESSION_CHANGE, WNDCLASSW,
    };

    /// The window class name.
    const CLASS_NAME: PCWSTR = w!("CanvasRgbPowerWatcher");

    /// `ENDSESSION_LOGOFF` in the `lParam` of `WM_ENDSESSION`: the user is logging off.
    const ENDSESSION_LOGOFF: u32 = 0x8000_0000;

    /// The message the hidden window posts to itself when the display state changes.
    const WM_DISPLAY_STATE: u32 = WM_APP + 1;
    /// The message the hidden window posts to itself when the session changes.
    const WM_SESSION_CHANGE: u32 = WM_APP + 2;

    /// Starts the watcher thread. Every event is sent on the channel.
    pub fn start(events: Sender<PowerEvent>) -> std::io::Result<()> {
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
    fn run(events: Sender<PowerEvent>) -> Result<(), String> {
        unsafe {
            let instance = windows::Win32::System::LibraryLoader::GetModuleHandleW(None)
                .unwrap_or_default();
            let class = WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance.into(),
                lpszClassName: CLASS_NAME,
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err("could not register the power watcher window class".into());
            }
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                CLASS_NAME,
                w!(""),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance.into()),
                None,
            )
            .map_err(|e| e.to_string())?;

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

            // The pointer to the sender, so the window procedure can use it.
            let sender = Box::new(events);
            let sender_ptr = Box::into_raw(sender);
            let _ = SetPropW(
                hwnd,
                w!("canvas-rgb-events"),
                Some(windows::Win32::Foundation::HANDLE(sender_ptr as *mut core::ffi::c_void)),
            );

            let mut message = windows::Win32::UI::WindowsAndMessaging::MSG::default();
            while GetMessageW(&mut message, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }

            PostQuitMessage(0);
            Ok(())
        }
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
    /// accept `DEVICE_NOTIFY_CALLBACK` with a `DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS`, the form for a
    /// process that has no top-level window. The registrations live as long as the process, so
    /// they are never unregistered. Every result is logged.
    fn register_power_notifications(events: Sender<PowerEvent>) {
        // The sender and the parameters live as long as the process.
        let context: &'static Sender<PowerEvent> = Box::leak(Box::new(events));
        let params: &'static mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS =
            Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
                Callback: Some(power_callback),
                Context: context as *const Sender<PowerEvent> as *mut core::ffi::c_void,
            }));
        let recipient = HANDLE(params as *mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS as *mut core::ffi::c_void);
        unsafe {
            match RegisterSuspendResumeNotification(recipient, DEVICE_NOTIFY_CALLBACK) {
                Ok(handle) => tracing::info!(registration_null = handle.0 == 0, "registered for suspend and resume notifications"),
                Err(e) => tracing::warn!(error = %e, "RegisterSuspendResumeNotification failed; sleep and wake will not reach the daemon"),
            }
            let guid = windows::core::GUID::from_u128(CONSOLE_DISPLAY_STATE);
            match RegisterPowerSettingNotification(recipient, &guid, DEVICE_NOTIFY_CALLBACK) {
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
            let sender = &*(context as *const Sender<PowerEvent>);
            if sender.send(event).is_err() {
                tracing::warn!(?event, "the power event could not be delivered; the handler is gone");
            }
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
    unsafe fn sender(hwnd: HWND) -> Option<&'static Sender<PowerEvent>> {
        let ptr = GetPropW(hwnd, w!("canvas-rgb-events"));
        if ptr.0.is_null() {
            return None;
        }
        Some(&*(ptr.0 as *const Sender<PowerEvent>))
    }

    /// The window procedure.
    unsafe extern "system" fn window_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            WM_QUERYENDSESSION => {
                tracing::warn!(logoff = lparam.0 as u32 & ENDSESSION_LOGOFF != 0, "WM_QUERYENDSESSION: Windows asks whether the session may end");
                if let Some(sender) = sender(hwnd) {
                    let _ = sender.send(PowerEvent::Shutdown);
                }
                LRESULT(1)
            }
            WM_ENDSESSION => {
                tracing::warn!(
                    session_ending = wparam.0 != 0,
                    logoff = lparam.0 as u32 & ENDSESSION_LOGOFF != 0,
                    "WM_ENDSESSION received"
                );
                if let Some(sender) = sender(hwnd) {
                    let _ = sender.send(PowerEvent::Shutdown);
                }
                // wParam is TRUE when the session really ends (FALSE: it was cancelled). Windows
                // ends this process once the handler returns, so the closing line is written and
                // flushed now (#19).
                if wparam.0 != 0 {
                    crate::exit_log::end_session_exit(lparam.0 as u32 & ENDSESSION_LOGOFF != 0);
                }
                LRESULT(0)
            }
            WM_WTSSESSION_CHANGE => {
                match wparam.0 as u32 {
                    0x7 => {
                        // WTS_SESSION_LOCK
                        if let Some(sender) = sender(hwnd) {
                            let _ = sender.send(PowerEvent::Lock);
                        }
                    }
                    0x8 => {
                        // WTS_SESSION_UNLOCK
                        if let Some(sender) = sender(hwnd) {
                            let _ = sender.send(PowerEvent::Unlock);
                        }
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_DISPLAY_STATE | WM_SESSION_CHANGE => {
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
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

    /// A wrong GUID registers without an error and never notifies (#875).
    #[cfg(windows)]
    #[test]
    fn the_display_state_guid_is_windows_own() {
        use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
        assert_eq!(CONSOLE_DISPLAY_STATE, GUID_CONSOLE_DISPLAY_STATE.to_u128());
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
