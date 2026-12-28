//! The tray icon, its menu, tooltip and warning icon, and the poll that keeps them current.
//!
//! One background thread polls the daemon every `POLL_INTERVAL`, and every action calls
//! `refresh` too. A refresh rebuilds the menu only when the snapshot changed, so an open menu
//! is not replaced under the user's pointer by a timer.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::image::Image;
use tauri::menu::{CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_opener::OpenerExt;

use canvas_proto::api::{
    routes, ActivateEffect, Conflict, EffectsResponse, FanProfileName, PatchOutput, Power,
    SafeStartMode, SafeStartPut, Status,
};
use canvas_proto::fans::{FansStatus, PIPE_LOST_WARN_MS};
use canvas_proto::pipe::{PIPE_NAME, PROTOCOL_VERSION, PipeRequest, PipeResponse, decode_body, decode_len, encode};

use crate::{api, close, editor, log, onboard, update};

pub const TRAY_ID: &str = "main";
const POLL_INTERVAL: Duration = Duration::from_secs(5);

const TOOLTIP_OFFLINE: &str = "Lighting stopped: canvas-rgb's background service isn't running";
const TOOLTIP_FAN_SERVICE_DOWN: &str = "Fan control is unavailable: fans are on BIOS";
const TOOLTIP_SIGNALRGB: &str = "SignalRGB is running";

/// What the menu and tooltip show. Equal snapshots mean nothing visible changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    /// The daemon answered `GET /status`.
    pub daemon: bool,
    /// Lighting power is running (not paused).
    pub running: bool,
    /// The effects the active scene plays: a favorite any of them names is ticked.
    pub active_effects: Vec<String>,
    /// Favorite effects as `(id, name)`. `None` when the effects list could not be read.
    pub favorites: Option<Vec<(String, String)>>,
    /// The fan profile menu data. `None` when the fan service did not answer (503).
    pub fans: Option<FanMenu>,
    /// Safe start is on (#577): the menu offers "Start normally".
    pub safe_start: bool,
    /// The daemon has lost the fan service for at least `PIPE_LOST_WARN_MS` (G4).
    pub fan_service_down: bool,
    pub signalrgb: bool,
    /// G7: the editor should open once for the "size your ARGB headers" panel.
    pub show_zone_panel: bool,
    /// The user reached Done in the onboarding. Offline snapshots say `true`: no answer, no open.
    pub onboarding_complete: bool,
    /// A newer release the person has not skipped (#21). Set from the update state, not the poll.
    pub update: Option<String>,
    /// An update whose install did not finish (shown until the next check or install).
    pub update_failed: Option<String>,
    /// What the update check is doing, or how it ended, when no update is on offer.
    pub update_check: Option<String>,
    /// The last tray menu action that failed, shown until the next action succeeds (#927).
    pub action_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FanMenu {
    pub active: String,
    pub profiles: Vec<String>,
}

impl Snapshot {
    fn offline() -> Self {
        Snapshot {
            daemon: false,
            running: false,
            active_effects: Vec::new(),
            favorites: None,
            fans: None,
            safe_start: false,
            fan_service_down: false,
            signalrgb: false,
            show_zone_panel: false,
            onboarding_complete: true,
            update: None,
            update_failed: None,
            update_check: None,
            action_error: None,
        }
    }
}

/// Openings that failed before a window appeared are retried on later polls, up to this many
/// tries per tray run (#926).
const AUTO_OPEN_TRIES: u32 = 3;

/// What one automatic open did so far in this tray run. The once-flag is spent only when a
/// window exists afterwards; a window that never comes up is retried a bounded number of times.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Opening {
    spent: bool,
    attempts: u32,
    in_flight: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Start {
    Try,
    Idle,
    Busy,
    Spent,
    Exhausted,
}

impl Opening {
    fn start(&mut self, wants: bool) -> Start {
        if self.spent {
            return Start::Spent;
        }
        if !wants {
            return Start::Idle;
        }
        if self.in_flight {
            return Start::Busy;
        }
        if self.attempts >= AUTO_OPEN_TRIES {
            return Start::Exhausted;
        }
        self.attempts += 1;
        self.in_flight = true;
        Start::Try
    }

    fn finish(&mut self, opened: bool) {
        self.in_flight = false;
        if opened {
            self.spent = true;
        }
    }

    fn stay_quiet(&mut self) {
        self.spent = true;
    }

    fn is_spent(&self) -> bool {
        self.spent
    }

    fn gave_up(&self) -> bool {
        !self.spent && !self.in_flight && self.attempts >= AUTO_OPEN_TRIES
    }
}

#[derive(Default)]
struct AutoOpens {
    zone_panel: Opening,
    onboarding: Opening,
    damaged_counter_logged: bool,
}

/// Managed state: the last snapshot applied, automatic editor opens, and the last action error.
#[derive(Default)]
pub struct TrayState {
    last: Mutex<Option<Snapshot>>,
    auto: Mutex<AutoOpens>,
    /// The last tray menu action that failed, cleared when the next action succeeds (#927).
    action_error: Mutex<Option<String>>,
    start_ask: Mutex<StartAsk>,
    /// Wakes the poll before its next turn, for an open of the app.
    wake_poll: Mutex<Option<std::sync::mpsc::Sender<()>>>,
}

/// How long after an open the poll keeps asking the service to start the daemon (#949): a
/// quick reopen can meet a daemon still exiting, which answers no status any more while the
/// service still refuses the ask, so one refusal must not be the end of it.
const ASK_WINDOW: Duration = Duration::from_secs(60);

/// Whether the poll may ask the background service to start the daemon, and until when (#949).
/// The ask belongs to an *open* of the app — this process starting, or a second launch reaching
/// the running tray — never to a daemon that stops later: a Quit the person chose while the app
/// was already open stays ended. A poll the daemon answers, or a service that accepts the ask,
/// ends it; a refusal leaves it armed for the next poll until the window passes.
#[derive(Default)]
struct StartAsk {
    until: Option<Instant>,
}

impl StartAsk {
    /// The person opened the app: ask on the coming polls, for one window.
    fn opened(&mut self, now: Instant) {
        self.until = Some(now + ASK_WINDOW);
    }

    /// The daemon answered a poll: it is up, and this open needs no ask.
    fn daemon_answered(&mut self) {
        self.until = None;
    }

    /// The service accepted the ask and is starting the daemon.
    fn accepted(&mut self) {
        self.until = None;
    }

    fn should_ask(&self, now: Instant) -> bool {
        self.until.is_some_and(|until| now < until)
    }
}

/// Formats a failed tray action for the menu row and tooltip (no Tauri types, #927).
fn action_error_text(what: &str, error: &str) -> String {
    let reason = error.lines().next().unwrap_or_default().trim();
    if reason.is_empty() {
        format!("Couldn't {what}")
    } else {
        let mut text = format!("Couldn't {what}: {reason}");
        if text.chars().count() > 100 {
            text = text.chars().take(99).collect();
            text.push('…');
        }
        text
    }
}

/// Updates the held tray error after an action finishes: a failure replaces it and a success
/// clears it. Pure (no Tauri types) so unit tests cover it directly (#927).
fn apply_action_outcome(slot: &mut Option<String>, what: &str, outcome: Result<(), &str>) -> bool {
    let next = match outcome {
        Ok(()) => None,
        Err(error) => Some(action_error_text(what, error)),
    };
    if *slot == next {
        false
    } else {
        *slot = next;
        true
    }
}

/// The notice row the tray menu shows for `snap`, if a recent action failed (#927).
fn action_error_notice(snap: &Snapshot) -> Option<&str> {
    snap.action_error.as_deref()
}

/// Creates the tray icon. The daemon need not be running: the tray starts offline and
/// the poll fills it in.
pub fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    app.manage(TrayState::default());
    let menu = build_menu(app, &Snapshot::offline())?;
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon_for(&Snapshot::offline())?)
        // Windows 11 keeps the first tooltip as the icon's name for screen readers, so it says
        // nothing about the lights before the first poll has.
        .tooltip("canvas-rgb")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event: MenuEvent| on_menu_event(app, event.id.as_ref()))
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                editor::open(tray.app_handle(), None);
            }
        })
        .build(app)?;
    Ok(())
}

/// How long to wait before running the automatic update check if the background service has not
/// answered yet (#1087). An automatic check that fails uses up the day's check, and the network
/// may still be coming up right after sign-in.
const CHECK_WITHOUT_DAEMON: Duration = Duration::from_secs(60);

/// Whether the poll may run the automatic update check now: at once once the daemon has
/// answered, or after [`CHECK_WITHOUT_DAEMON`] if it never does (#1087).
fn may_check_for_updates(daemon_answered: bool, since_start: Duration) -> bool {
    daemon_answered || since_start >= CHECK_WITHOUT_DAEMON
}

/// Starts the background poll. Call once, after `build`. This process starting is an open,
/// unless the installer's `--after-update` relaunch (`may_ask_service` false — an update must
/// not undo a Quit the person chose before updating): an open whose polls the daemon does not
/// answer asks the background service to start it, and keeps asking within the open's window
/// until the service accepts or the daemon answers (#949). A daemon that stops later — a Quit
/// while the app was already open — is never restarted by the poll: only a new open arms the ask.
pub fn start<R: Runtime>(app: AppHandle<R>, may_ask_service: bool) {
    if may_ask_service {
        person_opened(&app);
    }
    let (wake, woken) = std::sync::mpsc::channel();
    *app.state::<TrayState>().wake_poll.lock().unwrap_or_else(|p| p.into_inner()) = Some(wake);
    std::thread::spawn(move || {
        let started = Instant::now();
        let mut daemon_answered = false;
        loop {
            let answered = refresh(&app);
            let ask_now = {
                let state = app.state::<TrayState>();
                let mut ask = state.start_ask.lock().unwrap_or_else(|p| p.into_inner());
                if answered {
                    ask.daemon_answered();
                    false
                } else {
                    ask.should_ask(Instant::now())
                }
            };
            if ask_now && ask_service_to_start_daemon() {
                let state = app.state::<TrayState>();
                state.start_ask.lock().unwrap_or_else(|p| p.into_inner()).accepted();
            }
            daemon_answered |= answered;
            // The automatic update check starts after the first successful poll, or after
            // CHECK_WITHOUT_DAEMON if the daemon never answers, then runs when due.
            if may_check_for_updates(daemon_answered, started.elapsed()) {
                update::controller(&app).tick(&app);
            }
            let _ = woken.recv_timeout(POLL_INTERVAL);
        }
    });
}

/// The person opened the app while this tray was already running — a second launch, reaching
/// the running tray through the single-instance callback (#949). That open arms the same ask a
/// fresh process start arms, so opening the app starts the daemon after a Quit. The poll looks at
/// once: an ask left armed until the next one could undo a quit chosen in between.
pub fn person_opened<R: Runtime>(app: &AppHandle<R>) {
    if let Some(state) = app.try_state::<TrayState>() {
        state.start_ask.lock().unwrap_or_else(|p| p.into_inner()).opened(Instant::now());
        if let Some(wake) = state.wake_poll.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
            let _ = wake.send(());
        }
    }
}

/// Asks the background service, over its pipe, to start the daemon again (#949). The tray
/// has no async runtime of its own, so the blocking pipe exchange runs on a worker thread
/// and this waits for it with a bound: a service that never answers must not freeze the
/// poll. What happened is written to the tray log; the next polls show the daemon coming
/// up, or stay offline with the background service named in the tooltip. Returns whether
/// the service accepted and is starting the daemon: anything else (a refusal while the old
/// daemon is still exiting, no answer) leaves the ask armed for the next poll.
fn ask_service_to_start_daemon() -> bool {
    let (tx, rx) = std::sync::mpsc::channel::<Result<PipeResponse, String>>();
    std::thread::spawn(move || {
        let _ = tx.send(ask_over_pipe());
    });
    match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(PipeResponse::Ok)) => {
            log::append("start after quit: the background service is starting the daemon");
            true
        }
        Ok(Ok(other)) => {
            log::append(&format!("start after quit: the background service did not start the daemon: {other:?}"));
            false
        }
        Ok(Err(e)) => {
            log::append(&format!("start after quit: could not ask the background service: {e}"));
            false
        }
        Err(_) => {
            log::append("start after quit: the background service did not answer in time");
            false
        }
    }
}

/// One synchronous pipe conversation: `Hello` first, then the ask, as the service
/// requires. The service pipe is byte-mode, so plain file IO speaks it.
fn ask_over_pipe() -> Result<PipeResponse, String> {
    ask_over_pipe_named(PIPE_NAME, PIPE_NAME)
}

/// [`ask_over_pipe`] on a named pipe. Right after opening, and before a byte is sent, the
/// pipe's owner must be one a service's pipe can have (SYSTEM, or the Administrators
/// group: a SYSTEM service's objects are owned by Administrators by default) — another
/// signed-in user could otherwise serve the pipe and be asked instead of the service. A
/// refusal is logged once and reads exactly like the service being away. The owner must be one a
/// pipe named `rule` can have: a test asks for the real pipe's rule on a private name.
fn ask_over_pipe_named(name: &str, rule: &str) -> Result<PipeResponse, String> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::{SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT};
    let mut pipe = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .security_qos_flags(SECURITY_IDENTIFICATION.0 | SECURITY_SQOS_PRESENT.0)
        .open(name)
        .map_err(|e| format!("the pipe is not there: {e}"))?;
    check_pipe_owner(&pipe, rule)?;
    let hello = PipeRequest::Hello { protocol: PROTOCOL_VERSION, daemon_pid: std::process::id() };
    let _ = exchange(&mut pipe, &hello)?;
    exchange(&mut pipe, &PipeRequest::StartDaemon)
}

/// SYSTEM (`S-1-5-18`) and the Administrators group (`S-1-5-32-544`): the owners a real
/// service's pipe can have.
const PIPE_SYSTEM_SID: &str = "S-1-5-18";
const PIPE_ADMINISTRATORS_SID: &str = "S-1-5-32-544";

/// Whether `owner_sid` may serve the pipe named `pipe_name`. On the real pipe name only
/// SYSTEM or Administrators may serve it. Any other name is a private (test) pipe, whose
/// current user is accepted: the name is the injection, never an environment variable a
/// release build reads.
fn pipe_owner_accepted(pipe_name: &str, owner_sid: &str, current_user_sid: &str) -> bool {
    owner_sid == PIPE_SYSTEM_SID
        || owner_sid == PIPE_ADMINISTRATORS_SID
        || (pipe_name != PIPE_NAME && owner_sid == current_user_sid)
}

static PIPE_OWNER_REFUSAL_LOGGED: std::sync::Once = std::sync::Once::new();

/// Refuses a pipe whose owner is not one a service's pipe can have. The refusal is logged
/// once; the caller sees the service as away and sends nothing.
fn check_pipe_owner(pipe: &std::fs::File, pipe_name: &str) -> Result<(), String> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HLOCAL, LocalFree};
    use windows::Win32::Security::Authorization::{ConvertSidToStringSidW, GetSecurityInfo, SE_OBJECT_TYPE};
    use windows::Win32::Security::{
        GetTokenInformation, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, TokenUser, TOKEN_QUERY,
        TOKEN_USER,
    };
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    use windows::core::PWSTR;

    fn sid_string(sid: *const std::ffi::c_void) -> Result<String, String> {
        unsafe {
            let mut text = PWSTR::null();
            ConvertSidToStringSidW(windows::Win32::Security::PSID(sid as *mut _), &mut text)
                .map_err(|e| e.to_string())?;
            let rendered = text.to_string().map_err(|e| e.to_string())?;
            let _ = LocalFree(Some(HLOCAL(text.0 as *mut _)));
            Ok(rendered)
        }
    }
    let refuse = |message: String| {
        PIPE_OWNER_REFUSAL_LOGGED.call_once(|| log::append(&message));
        Err(message)
    };
    // The pipe object's owner (`READ_CONTROL` comes with the generic read access above).
    let owner_sid = unsafe {
        let mut owner = PSID::default();
        // `owner` points into the descriptor, which Windows allocates and the caller frees
        // (the pattern `canvas-diag`'s log owner check uses); the SID itself is never freed.
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        let status = GetSecurityInfo(
            HANDLE(pipe.as_raw_handle()),
            // `SE_KERNEL_OBJECT`: the pipe is a kernel object.
            SE_OBJECT_TYPE(6),
            OWNER_SECURITY_INFORMATION,
            Some(&mut owner),
            None,
            None,
            None,
            Some(&mut descriptor),
        );
        if status.0 != 0 {
            return refuse(format!("could not read the owner of the pipe at {pipe_name}: {status:?}"));
        }
        let rendered = sid_string(owner.0 as *const std::ffi::c_void);
        let _ = LocalFree(Some(HLOCAL(descriptor.0 as *mut _)));
        match rendered {
            Ok(sid) => sid,
            Err(e) => return refuse(format!("could not read the owner of the pipe at {pipe_name}: {e}")),
        }
    };
    // The current user, for a private (test) pipe name.
    let current_sid = unsafe {
        let mut token = HANDLE::default();
        if let Err(e) = OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) {
            return refuse(format!("could not read the current user to check the pipe at {pipe_name}: {e}"));
        }
        struct TokenHandle(HANDLE);
        impl Drop for TokenHandle {
            fn drop(&mut self) {
                let _ = unsafe { CloseHandle(self.0) };
            }
        }
        let _guard = TokenHandle(token);
        // 8-byte aligned and far larger than a TOKEN_USER and its SID (the service's
        // update reader uses the same size): a fixed buffer, no size probe to misread.
        let mut buffer = [0u64; 64];
        let mut returned = 0u32;
        if let Err(e) = GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr() as *mut std::ffi::c_void),
            std::mem::size_of_val(&buffer) as u32,
            &mut returned,
        ) {
            return refuse(format!("could not read the current user to check the pipe at {pipe_name}: {e}"));
        }
        let user = &*(buffer.as_ptr() as *const TOKEN_USER);
        match sid_string(user.User.Sid.0 as *const std::ffi::c_void) {
            Ok(sid) => sid,
            Err(e) => return refuse(format!("could not read the current user to check the pipe at {pipe_name}: {e}")),
        }
    };
    if pipe_owner_accepted(pipe_name, &owner_sid, &current_sid) {
        Ok(())
    } else {
        refuse(format!(
            "the pipe at {pipe_name} is served by {owner_sid}, not by the background service; refusing to talk to it"
        ))
    }
}

/// Writes one framed request and reads its framed answer.
fn exchange(pipe: &mut std::fs::File, request: &PipeRequest) -> Result<PipeResponse, String> {
    use std::io::{Read, Write};
    let frame = encode(request).map_err(|e| e.to_string())?;
    pipe.write_all(&frame).map_err(|e| e.to_string())?;
    pipe.flush().map_err(|e| e.to_string())?;
    let mut prefix = [0u8; 4];
    pipe.read_exact(&mut prefix).map_err(|e| e.to_string())?;
    let len = decode_len(prefix).map_err(|e| e.to_string())? as usize;
    let mut body = vec![0u8; len];
    pipe.read_exact(&mut body).map_err(|e| e.to_string())?;
    decode_body(&body).map_err(|e| e.to_string())
}

/// `--after-update`: no window opens in this run, not even the poll's onboarding open.
pub fn stay_quiet<R: Runtime>(app: &AppHandle<R>) {
    let state = app.state::<TrayState>();
    let mut auto = state.auto.lock().unwrap_or_else(|p| p.into_inner());
    // The "size your ARGB headers" panel is the other automatic open; it stays shut too.
    auto.zone_panel.stay_quiet();
    auto.onboarding.stay_quiet();
}

/// True once when the poll should try to open the editor for the ARGB-header panel (G7), and
/// again after a failed try until the bounded attempts are spent (#926).
fn zone_panel_due(gate: &mut Opening, snap: &Snapshot) -> bool {
    gate.start(snap.show_zone_panel && snap.onboarding_complete) == Start::Try
}

/// Polls the daemon and applies the result to the tray if it changed. Blocking: call it off
/// the UI thread. Returns whether the daemon answered.
pub fn refresh<R: Runtime>(app: &AppHandle<R>) -> bool {
    let mut snap = poll();
    snap.update = update::offered_version(app);
    snap.update_failed = update::failed_version(app);
    snap.update_check = update::check_note(app);
    let state = app.state::<TrayState>();
    snap.action_error = state.action_error.lock().unwrap_or_else(|p| p.into_inner()).clone();
    let changed = {
        let mut last = state.last.lock().unwrap_or_else(|p| p.into_inner());
        if last.as_ref() == Some(&snap) {
            false
        } else {
            *last = Some(snap.clone());
            true
        }
    };
    if changed {
        let handle = app.clone();
        let snap_for_main = snap.clone();
        if let Err(e) = app.run_on_main_thread(move || apply(&handle, &snap_for_main)) {
            log::append(&format!("could not update the tray: {e}"));
        }
    }
    // The old "size your ARGB headers" panel stays off until the onboarding is done, so the
    // two never open the window twice.
    {
        let should_open = {
            let mut auto = state.auto.lock().unwrap_or_else(|p| p.into_inner());
            zone_panel_due(&mut auto.zone_panel, &snap)
        };
        if should_open {
            let opened = editor::open_confirmed(app, None);
            let mut auto = state.auto.lock().unwrap_or_else(|p| p.into_inner());
            auto.zone_panel.finish(opened);
            if !opened {
                log::append("the editor window for the ARGB panel did not open; it will be retried");
            } else if auto.zone_panel.attempts > 1 {
                log::append("onboarding: the ARGB panel opened after a retry");
            }
        }
    }
    auto_open_for_onboarding(app, &snap);
    snap.daemon
}

/// Opens the editor on Scenes for the onboarding, now. Used for `--onboard`, which does not
/// count toward the auto-open limit. It marks this run as opened, so the poll does not open
/// the window a second time.
pub fn open_onboarding<R: Runtime>(app: &AppHandle<R>) {
    {
        let state = app.state::<TrayState>();
        let mut auto = state.auto.lock().unwrap_or_else(|p| p.into_inner());
        auto.onboarding.stay_quiet();
    }
    editor::open(app, Some("scenes"));
}

/// One poll's decision for the automatic onboarding open. Pure: the gate stays unspent until a
/// window exists and the counter is checked before an attempt is made.
fn onboarding_auto_open(
    gate: &mut Opening,
    counter: onboard::Counter,
    daemon: bool,
    onboarding_complete: bool,
) -> bool {
    if !onboard::should_auto_open(daemon, onboarding_complete, gate.is_spent(), counter) {
        return false;
    }
    gate.start(true) == Start::Try
}

/// The poll path: the first successful poll that reports `onboarding_complete == false` opens
/// the window once per tray run, while the tray's counter allows another open and the window
/// appears. The counter is bumped only after the window opened (#926).
fn auto_open_for_onboarding<R: Runtime>(app: &AppHandle<R>, snap: &Snapshot) {
    let state = app.state::<TrayState>();
    let dir = onboard::tray_data_dir();
    let should_try = {
        let mut auto = state.auto.lock().unwrap_or_else(|p| p.into_inner());
        if auto.onboarding.is_spent() || !snap.daemon || snap.onboarding_complete {
            return;
        }
        let counter = onboard::read_auto_open_count(&dir);
        if counter == onboard::Counter::Damaged {
            if !auto.damaged_counter_logged {
                auto.damaged_counter_logged = true;
                log::append(&format!(
                    "onboarding: {} cannot be read as a count; not opening the editor automatically. Open it from the tray menu to finish setup",
                    dir.join("onboard-auto-opens").display()
                ));
            }
            return;
        }
        let was_given_up = auto.onboarding.gave_up();
        let try_now =
            onboarding_auto_open(&mut auto.onboarding, counter, snap.daemon, snap.onboarding_complete);
        if try_now {
            true
        } else {
            if !was_given_up && auto.onboarding.gave_up() {
                log::append("onboarding: the editor window did not open after several tries; opening it from the tray menu still works");
            }
            false
        }
    };
    if !should_try {
        return;
    }
    let opened = editor::open_confirmed(app, Some("scenes"));
    {
        let mut auto = state.auto.lock().unwrap_or_else(|p| p.into_inner());
        auto.onboarding.finish(opened);
    }
    if !opened {
        log::append("onboarding: the editor window did not open; it will be retried");
        return;
    }
    match onboard::bump_auto_open_count(&dir) {
        Ok(onboard::Bumped::Count(n)) => log::append(&format!(
            "onboarding: the poll opened the window ({n} of {})",
            onboard::AUTO_OPEN_LIMIT
        )),
        // The counter could not be read or written; the window is open and the run is spent.
        Ok(onboard::Bumped::Unreadable) => {}
        Err(e) => log::append(&format!("onboarding: could not save the open counter: {e}")),
    }
}

fn poll() -> Snapshot {
    let client = api::client();
    // The status route needs no token, but its answer drives the menu and tooltip: only a
    // listener that passes the peer check (canvas-rgbd.exe, same user) may supply it. The
    // check is on the base the client talks to, which is the debug test port when one is set.
    if canvas_client::peer::check_base(client.base()).is_err() {
        return Snapshot::offline();
    }
    let status: Status = match client.status() {
        Ok(status) => status,
        Err(_) => return Snapshot::offline(),
    };

    let favorites = match client.get::<EffectsResponse>(routes::EFFECTS) {
        Ok(effects) => Some(
            effects
                .effects
                .into_iter()
                .filter(|e| e.favorite)
                .map(|e| (e.id, e.name))
                .collect(),
        ),
        Err(_) => None,
    };

    let profile = client.get::<FanProfileName>(routes::FAN_PROFILE);
    let fans_list = client.get::<FansStatus>(routes::FANS);
    let fans = match (profile, fans_list) {
        (Ok(profile), Ok(fans)) => Some(FanMenu {
            active: profile.name,
            profiles: fans.profiles,
        }),
        _ => None,
    };

    Snapshot {
        daemon: true,
        running: status.power == Power::Running,
        active_effects: status.active_effects.clone(),
        favorites,
        fans,
        safe_start: status.safe_start.as_ref().is_some_and(|s| s.active),
        fan_service_down: status.service_down_ms.is_some_and(|ms| ms >= PIPE_LOST_WARN_MS),
        signalrgb: status
            .conflicts
            .iter()
            .any(|c| matches!(c, Conflict::SignalRgb { process, service } if *process || *service)),
        show_zone_panel: status.show_zone_panel,
        onboarding_complete: status.onboarding_complete,
        update: None,
        update_failed: None,
        update_check: None,
        action_error: None,
    }
}

fn apply<R: Runtime>(app: &AppHandle<R>, snap: &Snapshot) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };
    match build_menu(app, snap) {
        Ok(menu) => {
            if let Err(e) = tray.set_menu(Some(menu)) {
                log::append(&format!("could not set the tray menu: {e}"));
            }
        }
        Err(e) => log::append(&format!("could not build the tray menu: {e}")),
    }
    if let Err(e) = tray.set_tooltip(Some(tooltip(snap))) {
        log::append(&format!("could not set the tray tooltip: {e}"));
    }
    match icon_for(snap) {
        Ok(icon) => {
            // The icon carries the lighting state, and the fan fault when there is one; a failed
            // set leaves the old state on show.
            if let Err(e) = tray.set_icon(Some(icon)) {
                log::append(&format!("could not set the tray icon: {e}"));
            }
        }
        Err(e) => log::append(&format!("could not load the tray icon: {e}")),
    }
}

fn tooltip(snap: &Snapshot) -> String {
    let mut line = tooltip_base(snap);
    // Warnings keep the front of the line; the update notes follow them.
    if let Some(version) = &snap.update_failed {
        line.push_str(&format!(" · update to {version} did not finish"));
    }
    // The check's own note, in the same words as its menu row. An offered update has its line.
    if snap.update.is_none() {
        if let Some(note) = &snap.update_check {
            line.push_str(&format!(" · {note}"));
        }
    }
    if let Some(version) = &snap.update {
        line.push_str(&format!(" · update {version} available"));
    }
    if let Some(note) = action_error_notice(snap) {
        line.push_str(&format!(" · {note}"));
    }
    line
}

fn tooltip_base(snap: &Snapshot) -> String {
    if !snap.daemon {
        return TOOLTIP_OFFLINE.to_string();
    }
    let mut warnings = Vec::new();
    if snap.fan_service_down {
        warnings.push(TOOLTIP_FAN_SERVICE_DOWN);
    }
    if snap.signalrgb {
        warnings.push(TOOLTIP_SIGNALRGB);
    }
    if warnings.is_empty() {
        if snap.running {
            "canvas-rgb: lights on".to_string()
        } else {
            "canvas-rgb: lights paused".to_string()
        }
    } else {
        warnings.join("; ")
    }
}

/// The four pictures the notification area can show. Each one is a different drawing, not one
/// drawing in another colour, so the state reads at 16 px and without colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrayIcon {
    /// The background service is running and the lights are on.
    Normal,
    /// The background service is running and the lights are paused.
    Paused,
    /// The background service is not running, so nothing is driving the lights.
    Offline,
    /// A fan fault or a SignalRGB conflict: something stands in the way. Takes precedence over
    /// the rest, because it is the state that needs the person.
    Warning,
}

fn icon_kind(snap: &Snapshot) -> TrayIcon {
    if snap.fan_service_down || snap.signalrgb {
        TrayIcon::Warning
    } else if !snap.daemon {
        TrayIcon::Offline
    } else if snap.running {
        TrayIcon::Normal
    } else {
        TrayIcon::Paused
    }
}

fn icon_bytes(kind: TrayIcon) -> &'static [u8] {
    match kind {
        TrayIcon::Normal => include_bytes!("../icons/tray-normal.png"),
        TrayIcon::Paused => include_bytes!("../icons/tray-paused.png"),
        TrayIcon::Offline => include_bytes!("../icons/tray-offline.png"),
        TrayIcon::Warning => include_bytes!("../icons/tray-warning.png"),
    }
}

fn icon_for(snap: &Snapshot) -> tauri::Result<Image<'static>> {
    Image::from_bytes(icon_bytes(icon_kind(snap)))
}

fn build_menu<R: Runtime>(app: &AppHandle<R>, snap: &Snapshot) -> tauri::Result<Menu<R>> {
    // The row keeps its verb only while it can act. With the background service gone it says
    // why it is disabled, in the row itself.
    let (power_id, power_text) = if !snap.daemon {
        ("power:paused", "Lighting not available — background service isn't running")
    } else if snap.running {
        ("power:paused", "Pause lights")
    } else {
        ("power:running", "Resume lights")
    };

    let mut items: Vec<Box<dyn IsMenuItem<R>>> = Vec::new();
    if let Some(note) = action_error_notice(snap) {
        items.push(Box::new(MenuItem::with_id(
            app,
            "action-error",
            note,
            false,
            None::<&str>,
        )?));
        items.push(Box::new(PredefinedMenuItem::separator(app)?));
    }
    if let Some(version) = &snap.update {
        items.push(Box::new(MenuItem::with_id(
            app,
            "update",
            format!("Update to {version}"),
            true,
            None::<&str>,
        )?));
    }
    items.extend::<Vec<Box<dyn IsMenuItem<R>>>>(vec![
        Box::new(MenuItem::with_id(app, power_id, power_text, snap.daemon, None::<&str>)?),
    ]);
    if snap.safe_start {
        items.push(Box::new(MenuItem::with_id(
            app,
            "safe-start-normal",
            "Start normally",
            snap.daemon,
            None::<&str>,
        )?));
    }
    items.extend::<Vec<Box<dyn IsMenuItem<R>>>>(vec![
        Box::new(effects_submenu(app, snap)?),
        Box::new(fans_submenu(app, snap)?),
        Box::new(MenuItem::with_id(app, "fans", "Fans", true, None::<&str>)?),
        Box::new(PredefinedMenuItem::separator(app)?),
    ]);
    items.push(Box::new(MenuItem::with_id(app, "editor", "Open editor", true, None::<&str>)?));
    // The check's own row: what it is doing, or how it ended. An offered update has its row
    // above instead, so the two never show at once.
    if snap.update.is_none() {
        if let Some(note) = &snap.update_check {
            items.push(Box::new(MenuItem::with_id(app, "update-check-status", note, false, None::<&str>)?));
        }
    }
    items.extend::<Vec<Box<dyn IsMenuItem<R>>>>(vec![
        // Needs neither the background service nor the app window (#1141).
        Box::new(MenuItem::with_id(app, "save-diagnostics", "Save diagnostics", true, None::<&str>)?),
        Box::new(MenuItem::with_id(app, "update-check", "Check for updates", true, None::<&str>)?),
        Box::new(PredefinedMenuItem::separator(app)?),
        Box::new(MenuItem::with_id(app, "quit", "Quit canvas-rgb", true, None::<&str>)?),
    ]);
    let refs: Vec<&dyn IsMenuItem<R>> = items.iter().map(|item| item.as_ref()).collect();
    Menu::with_items(app, &refs)
}

fn effects_submenu<R: Runtime>(app: &AppHandle<R>, snap: &Snapshot) -> tauri::Result<Submenu<R>> {
    // A disabled submenu cannot be opened, so its reason has to be in its own title, never in a
    // child the person cannot reach.
    let title = if snap.daemon { "Effects" } else { "Effects (background service isn't running)" };
    let mut items: Vec<Box<dyn IsMenuItem<R>>> = Vec::new();
    if snap.daemon {
        match &snap.favorites {
            None => items.push(Box::new(MenuItem::with_id(app, "noop", "Effects unavailable", false, None::<&str>)?)),
            Some(favorites) if favorites.is_empty() => items.push(Box::new(MenuItem::with_id(
                app,
                "noop",
                "No favorites yet (star one in the editor)",
                false,
                None::<&str>,
            )?)),
            Some(favorites) => {
                for (id, name) in favorites {
                    let checked = snap.active_effects.iter().any(|running| running == id);
                    items.push(Box::new(CheckMenuItem::with_id(
                        app,
                        format!("effect:{id}"),
                        name,
                        true,
                        checked,
                        None::<&str>,
                    )?));
                }
            }
        }
    }
    let refs: Vec<&dyn IsMenuItem<R>> = items.iter().map(|item| item.as_ref()).collect();
    Submenu::with_items(app, title, snap.daemon, &refs)
}

fn fans_submenu<R: Runtime>(app: &AppHandle<R>, snap: &Snapshot) -> tauri::Result<Submenu<R>> {
    let mut items: Vec<Box<dyn IsMenuItem<R>>> = Vec::new();
    // Same rule as the Effects submenu: the reason belongs in the title of a submenu that cannot
    // be opened. "Fan control" is the name the editor uses for the fan service.
    let title = if !snap.daemon {
        "Fan profile (background service isn't running)"
    } else if snap.fans.is_none() {
        "Fan profile (fan control is unavailable)"
    } else {
        "Fan profile"
    };
    match &snap.fans {
        Some(fans) if !fans.profiles.is_empty() => {
            for name in &fans.profiles {
                items.push(Box::new(CheckMenuItem::with_id(
                    app,
                    format!("profile:{name}"),
                    name,
                    true,
                    *name == fans.active,
                    None::<&str>,
                )?));
            }
        }
        Some(_) => items.push(Box::new(MenuItem::with_id(app, "noop", "No profiles", false, None::<&str>)?)),
        // The title already carries the reason when there is no fan answer.
        None => {}
    }
    let refs: Vec<&dyn IsMenuItem<R>> = items.iter().map(|item| item.as_ref()).collect();
    Submenu::with_items(app, title, snap.daemon && snap.fans.is_some(), &refs)
}

/// `text` as one path segment: everything but `A-Z a-z 0-9 - . _ ~` is percent-encoded. The
/// same rule the daemon's command line applies (`path_segment` in
/// `crates/canvas-daemon/src/cli/shared.rs`, which this crate cannot reach) and the editor
/// applies with `encodeURIComponent`, so a favorite id with a space or `#` reaches the daemon
/// instead of breaking the request URI (#946).
fn path_segment(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The activate route for one effect id, as one encoded path segment.
fn activate_path(effect: &str) -> String {
    routes::EFFECT_ACTIVATE.replace("{id}", &path_segment(effect))
}

fn on_menu_event<R: Runtime>(app: &AppHandle<R>, id: &str) {
    if let Some(power) = id.strip_prefix("power:") {
        let power = if power == "paused" { Power::Paused } else { Power::Running };
        act(app, "set lighting power", move |client| {
            client
                .patch::<_, serde_json::Value>(routes::OUTPUT, &PatchOutput { power: Some(power), ..PatchOutput::default() })
                .map(drop)
        });
    } else if let Some(effect) = id.strip_prefix("effect:") {
        let path = activate_path(effect);
        act(app, "activate effect", move |client| {
            client
                .post::<_, serde_json::Value>(&path, &ActivateEffect::default())
                .map(drop)
        });
    } else if let Some(name) = id.strip_prefix("profile:") {
        let body = FanProfileName { name: name.to_string() };
        act(app, "switch fan profile", move |client| {
            client
                .patch::<_, serde_json::Value>(routes::FAN_PROFILE, &body)
                .map(drop)
        });
    } else {
        match id {
            "editor" => {
                editor::open(app, None);
            }
            "fans" => {
                editor::open(app, Some("fans"));
            }
            "update" => {
                editor::open(app, Some("updates"));
            }
            "safe-start-normal" => {
                let body = SafeStartPut { mode: SafeStartMode::Normal };
                act(app, "start normally", move |client| {
                    client
                        .put::<_, serde_json::Value>(routes::SAFE_START, &body)
                        .map(drop)
                });
            }
            "update-check" => update::check_in_background(app),
            "save-diagnostics" => save_diagnostics(app),
            "quit" => close::request(app, close::Then::Quit),
            _ => {}
        }
    }
}

/// Records how a menu action ended, then refreshes the tray and tells the editor.
fn finish_action<R: Runtime>(app: &AppHandle<R>, what: &'static str, outcome: Result<(), String>) {
    if let Err(e) = &outcome {
        log::append(&format!("{what} failed: {e}"));
    }
    {
        let state = app.state::<TrayState>();
        let mut slot = state.action_error.lock().unwrap_or_else(|p| p.into_inner());
        apply_action_outcome(&mut slot, what, outcome.as_ref().map(|_| ()).map_err(String::as_str));
    }
    refresh(app);
    editor::notify_state_changed(app);
}

/// Runs a daemon call off the UI thread, then refreshes the tray and tells the editor.
fn act<R: Runtime, F>(app: &AppHandle<R>, what: &'static str, call: F)
where
    F: FnOnce(&api::Client) -> Result<(), api::ApiError> + Send + 'static,
{
    let app = app.clone();
    std::thread::spawn(move || {
        finish_action(&app, what, call(api::client()).map_err(|e| e.to_string()));
    });
}

/// "Quit": the daemon applies `on_quit`, tells the fan service it is quitting on purpose,
/// and exits. Then the tray exits, whether or not the daemon answered.
pub(crate) fn quit<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    std::thread::spawn(move || {
        let body = serde_json::json!({});
        if let Err(e) = api::client().post::<_, serde_json::Value>(routes::QUIT, &body) {
            log::append(&format!("quit: the daemon did not confirm the quit: {e}"));
        }
        let handle = app.clone();
        // Quit ends the event loop with no close event for the editor window, so save its place
        // here, on the thread that owns the window, before the exit.
        let _ = app.run_on_main_thread(move || {
            editor::save_place_now(&handle);
            handle.exit(0);
        });
    });
}

/// "Save diagnostics" from the menu: writes the zip and shows it in Explorer. A failure is
/// said in the menu, as any other menu action's is (#927).
fn save_diagnostics<R: Runtime>(app: &AppHandle<R>) {
    // A test stands here: the real save writes into the person's folder and opens Explorer.
    #[cfg(test)]
    if let Some(seam) = app.try_state::<SaveSeam>() {
        return (seam.0)();
    }
    let app = app.clone();
    std::thread::spawn(move || {
        let scrubber = canvas_diag::scrub::Scrubber::from_env();
        let outcome = saved_and_shown(
            || {
                canvas_diag::bundle::Bundle::new()
                    .write(&scrubber)
                    .map_err(|e| scrubber.scrub(&e.to_string()))
                    .map(|zip| zip.path.unwrap_or_default())
            },
            |path| app.opener().reveal_item_in_dir(path).map_err(|e| scrubber.scrub(&e.to_string())),
        );
        finish_action(&app, "save diagnostics", outcome);
    });
}

#[cfg(test)]
struct SaveSeam(Box<dyn Fn() + Send + Sync>);

/// The zip first, then its folder; a zip that was not written is not looked for.
fn saved_and_shown(
    write: impl FnOnce() -> Result<String, String>,
    reveal: impl FnOnce(&str) -> Result<(), String>,
) -> Result<(), String> {
    let path = write()?;
    reveal(&path).map_err(|e| format!("saved in the canvas-rgb diagnostics folder, which did not open: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap() -> Snapshot {
        Snapshot { daemon: true, running: true, onboarding_complete: true, ..Snapshot::offline() }
    }

    /// On the real pipe name only SYSTEM or the Administrators group may serve the pipe;
    /// a private (test) name accepts the current user.
    #[test]
    fn the_pipe_owner_must_be_system_or_administrators_on_the_real_name() {
        let me = "S-1-5-21-1-2-3-1001";
        assert!(pipe_owner_accepted(PIPE_NAME, "S-1-5-18", me), "SYSTEM serves");
        assert!(pipe_owner_accepted(PIPE_NAME, "S-1-5-32-544", me), "Administrators serves");
        assert!(!pipe_owner_accepted(PIPE_NAME, me, me), "the current user does not serve the real name");
        assert!(pipe_owner_accepted(r"\\.\pipe\canvas-rgb-test-private", me, me), "a private test pipe serves");
        assert!(!pipe_owner_accepted(r"\\.\pipe\canvas-rgb-test-private", "S-1-5-21-9-9-9-1002", me));
    }

    /// A pipe served by an ordinary user is refused before a byte is sent.
    #[test]
    fn a_pipe_another_user_serves_gets_nothing() {
        use std::io::Read;
        use std::os::windows::io::FromRawHandle;
        use windows::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
        use windows::Win32::System::Pipes::{CreateNamedPipeW, PIPE_TYPE_BYTE};
        use windows::core::HSTRING;
        let name = format!(r"\\.\pipe\canvas-rgb-tray-test-{}-owner", std::process::id());
        // SAFETY: a private name; the handle is owned by the File below.
        let handle = unsafe { CreateNamedPipeW(&HSTRING::from(&name), PIPE_ACCESS_DUPLEX, PIPE_TYPE_BYTE, 1, 4096, 4096, 0, None) };
        assert!(!handle.is_invalid());
        // SAFETY: `handle` was created above and nothing else closes it.
        let mut server = unsafe { std::fs::File::from_raw_handle(handle.0) };
        // An elevated run (CI) owns its pipes as Administrators, which the rule accepts.
        if check_pipe_owner(&server, PIPE_NAME).is_ok() {
            eprintln!("skipped: an elevated run owns its pipes as Administrators");
            return;
        }
        let refused = ask_over_pipe_named(&name, PIPE_NAME).expect_err("nobody answers on this pipe");
        assert!(refused.contains("refusing to talk to it"), "{refused}");
        let mut sent = Vec::new();
        let _ = server.read_to_end(&mut sent);
        assert!(sent.is_empty(), "the tray sent {} bytes", sent.len());
    }

    /// #946 (A-167): a favorite whose id has a space (or `#`, `%`, `?`, accents, Japanese)
    /// starts from the tray: its id goes into the route as one percent-encoded segment, the
    /// same rule the command line uses (`path_segment` in the daemon's CLI) and the editor
    /// (`encodeURIComponent`). A literal `%20` in the id has its `%` encoded, so it is not
    /// decoded into a space.
    #[test]
    fn an_effect_id_is_encoded_as_one_path_segment_for_the_tray() {
        let cases = [
            ("html:My Effect 2", "/api/v1/effects/html%3AMy%20Effect%202/activate"),
            ("html:NIGHT", "/api/v1/effects/html%3ANIGHT/activate"),
            ("html:Café Noir", "/api/v1/effects/html%3ACaf%C3%A9%20Noir/activate"),
            ("html:夜の光", "/api/v1/effects/html%3A%E5%A4%9C%E3%81%AE%E5%85%89/activate"),
            ("html:a#b", "/api/v1/effects/html%3Aa%23b/activate"),
            ("html:a%b", "/api/v1/effects/html%3Aa%25b/activate"),
            ("html:a?b", "/api/v1/effects/html%3Aa%3Fb/activate"),
            ("html:a%20b", "/api/v1/effects/html%3Aa%2520b/activate"),
            ("aurora", "/api/v1/effects/aurora/activate"),
        ];
        for (id, expected) in cases {
            assert_eq!(activate_path(id), expected, "{id}");
        }
    }

    #[test]
    fn the_update_note_follows_the_tooltip_and_the_warnings() {
        let mut s = snap();
        assert_eq!(tooltip(&s), "canvas-rgb: lights on");
        s.update = Some("0.1.1".into());
        assert_eq!(tooltip(&s), "canvas-rgb: lights on \u{b7} update 0.1.1 available");
        s.fan_service_down = true;
        assert_eq!(tooltip(&s), format!("{TOOLTIP_FAN_SERVICE_DOWN} \u{b7} update 0.1.1 available"));
        s.daemon = false;
        assert_eq!(tooltip(&s), format!("{TOOLTIP_OFFLINE} \u{b7} update 0.1.1 available"));
    }

    #[test]
    fn no_update_means_no_note() {
        let mut s = snap();
        s.signalrgb = true;
        assert_eq!(tooltip(&s), TOOLTIP_SIGNALRGB);
    }

    #[test]
    fn a_failed_install_shows_in_the_tooltip_after_the_warnings_and_before_the_offer() {
        let mut s = snap();
        s.update_failed = Some("0.1.1".into());
        assert_eq!(tooltip(&s), "canvas-rgb: lights on \u{b7} update to 0.1.1 did not finish");
        s.fan_service_down = true;
        s.update = Some("0.1.2".into());
        assert_eq!(
            tooltip(&s),
            format!("{TOOLTIP_FAN_SERVICE_DOWN} \u{b7} update to 0.1.1 did not finish \u{b7} update 0.1.2 available")
        );
    }

    #[test]
    fn a_failed_zone_panel_open_is_retried_but_bounded() {
        let panel = Snapshot { show_zone_panel: true, onboarding_complete: true, ..snap() };
        let mut gate = Opening::default();
        for try_number in 1..=AUTO_OPEN_TRIES {
            assert!(zone_panel_due(&mut gate, &panel), "try {try_number} after a failed open");
            gate.finish(false);
        }
        assert!(!zone_panel_due(&mut gate, &panel), "a window that never comes is not tried forever");
        // A successful open spends the gate at once.
        let mut opened = Opening::default();
        assert!(zone_panel_due(&mut opened, &panel));
        opened.finish(true);
        assert!(!zone_panel_due(&mut opened, &panel), "only once after a window appears");
    }

    #[test]
    fn the_onboarding_counter_is_spent_only_after_the_window_appears() {
        let mut gate = Opening::default();
        // Try 1 fails: the gate stays unspent and nothing is counted yet.
        assert!(onboarding_auto_open(&mut gate, onboard::Counter::Missing, true, false));
        gate.finish(false);
        assert!(!gate.is_spent());
        // Try 2 succeeds: spent.
        assert!(onboarding_auto_open(&mut gate, onboard::Counter::Missing, true, false));
        gate.finish(true);
        assert!(gate.is_spent());
        assert!(!onboarding_auto_open(&mut gate, onboard::Counter::Missing, true, false));
        // A gate that never sees a window stops after the bounded tries.
        let mut failing = Opening::default();
        for _ in 0..AUTO_OPEN_TRIES {
            assert!(onboarding_auto_open(&mut failing, onboard::Counter::Missing, true, false));
            failing.finish(false);
        }
        assert!(failing.gave_up());
        assert!(!onboarding_auto_open(&mut failing, onboard::Counter::Missing, true, false));
    }

    #[test]
    fn a_damaged_counter_keeps_the_manual_tray_menu_open() {
        assert!(!onboarding_auto_open(&mut Opening::default(), onboard::Counter::Damaged, true, false));
        let ids = menu_ids(&snap());
        assert!(ids.contains(&"editor".to_string()), "{ids:?}");
    }

    #[test]
    fn after_update_keeps_every_automatic_open_shut() {
        let panel = Snapshot { show_zone_panel: true, onboarding_complete: true, ..snap() };
        // Control: a normal start opens the editor for the ARGB panel, once.
        let mut normal = Opening::default();
        assert!(zone_panel_due(&mut normal, &panel));
        normal.finish(true);
        assert!(!zone_panel_due(&mut normal, &panel), "only once");
        // `--after-update`: never.
        let app = tauri::test::mock_app();
        app.manage(TrayState::default());
        stay_quiet(app.handle());
        let quiet = app.state::<TrayState>();
        let mut auto = quiet.auto.lock().unwrap_or_else(|p| p.into_inner());
        assert!(!zone_panel_due(&mut auto.zone_panel, &panel), "the ARGB panel stays shut");
        assert!(auto.onboarding.is_spent(), "the onboarding open is spent");
    }

    fn menu_ids(snap: &Snapshot) -> Vec<String> {
        let app = tauri::test::mock_app();
        let menu = build_menu(app.handle(), snap).unwrap();
        menu.items().unwrap().iter().map(|item| item.id().as_ref().to_string()).collect()
    }

    #[test]
    fn safe_start_offers_start_normally() {
        let plain = menu_ids(&snap());
        assert!(!plain.contains(&"safe-start-normal".to_string()), "{plain:?}");
        let safe = menu_ids(&Snapshot { safe_start: true, ..snap() });
        assert!(safe.contains(&"safe-start-normal".to_string()), "{safe:?}");
    }

    #[test]
    fn the_menu_offers_open_editor_and_no_editor_choice() {
        let ids = menu_ids(&snap());
        assert!(ids.contains(&"editor".to_string()), "{ids:?}");
        assert!(!ids.iter().any(|id| id == "editor-choice" || id.starts_with("editor:")), "{ids:?}");
    }

    #[test]
    fn the_menu_has_check_for_updates_and_the_update_row_only_when_offered() {
        let plain = menu_ids(&snap());
        assert!(plain.contains(&"update-check".to_string()), "{plain:?}");
        assert!(!plain.contains(&"update".to_string()), "{plain:?}");
        assert_eq!(plain.first().map(String::as_str), Some("power:paused"), "{plain:?}");
        let offered = menu_ids(&Snapshot { update: Some("0.1.1".into()), ..snap() });
        assert_eq!(offered.first().map(String::as_str), Some("update"), "the row sits on top: {offered:?}");
        assert!(offered.contains(&"update-check".to_string()));
        for id in ["editor", "quit"] {
            assert!(offered.contains(&id.to_string()), "{id} in {offered:?}");
        }
        // The raw logs are in Help only: they are not scrubbed (#1119).
        assert!(!offered.contains(&"logs".to_string()), "{offered:?}");
    }

    #[test]
    fn a_new_update_version_changes_the_snapshot_so_the_menu_rebuilds() {
        let b = Snapshot { update: Some("0.1.1".into()), ..snap() };
        assert_ne!(snap(), b);
    }

    /// The text of one top-level menu item, by its id.
    #[test]
    fn a_zip_that_was_not_saved_is_not_looked_for_and_the_menu_says_why() {
        let error = saved_and_shown(|| Err("the disk is full".into()), |_| panic!("nothing to show")).unwrap_err();
        let mut slot = None;
        apply_action_outcome(&mut slot, "save diagnostics", Err(&error));
        assert_eq!(slot.as_deref(), Some("Couldn't save diagnostics: the disk is full"));
        let mut shown = Vec::new();
        saved_and_shown(|| Ok("a.zip".into()), |p| {
            shown.push(p.to_string());
            Ok(())
        })
        .unwrap();
        assert_eq!(shown, ["a.zip"]);
    }

    /// #1141: the menu saves diagnostics also when the background service is down, for a PC
    /// whose app window will not open.
    #[test]
    fn the_menu_has_save_diagnostics_with_and_without_the_service() {
        assert!(menu_ids(&snap()).contains(&"save-diagnostics".to_string()));
        assert!(menu_ids(&Snapshot::offline()).contains(&"save-diagnostics".to_string()));
    }

    #[test]
    fn picking_save_diagnostics_in_the_menu_saves() {
        let app = tauri::test::mock_app();
        let saves = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = saves.clone();
        app.manage(SaveSeam(Box::new(move || {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        })));
        on_menu_event(app.handle(), "save-diagnostics");
        assert_eq!(saves.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    fn menu_item_text(snap: &Snapshot, id: &str) -> Option<String> {
        let app = tauri::test::mock_app();
        let menu = build_menu(app.handle(), snap).unwrap();
        for item in menu.items().unwrap() {
            if item.id().as_ref() != id {
                continue;
            }
            if let Some(i) = item.as_menuitem() {
                return Some(i.text().unwrap());
            }
            if let Some(i) = item.as_submenu() {
                return Some(i.text().unwrap());
            }
            if let Some(i) = item.as_check_menuitem() {
                return Some(i.text().unwrap());
            }
        }
        None
    }

    #[test]
    fn the_tray_icon_tells_the_lighting_states_apart() {
        let running = snap();
        let paused = Snapshot { running: false, ..snap() };
        let offline = Snapshot { daemon: false, ..Snapshot::offline() };
        assert_eq!(icon_kind(&running), TrayIcon::Normal);
        assert_eq!(icon_kind(&paused), TrayIcon::Paused);
        assert_eq!(icon_kind(&offline), TrayIcon::Offline);
        // The three used to be one picture; they are now three.
        assert_ne!(icon_kind(&running), icon_kind(&paused));
        assert_ne!(icon_kind(&paused), icon_kind(&offline));
    }

    #[test]
    fn a_fan_fault_has_its_own_shape_and_wins_over_the_lighting_state() {
        let fault = Snapshot { fan_service_down: true, ..snap() };
        assert_eq!(icon_kind(&fault), TrayIcon::Warning);
        let paused_fault = Snapshot { running: false, fan_service_down: true, ..snap() };
        assert_eq!(icon_kind(&paused_fault), TrayIcon::Warning);
    }

    #[test]
    fn a_signalrgb_conflict_shows_the_warning_icon() {
        let conflict = Snapshot { signalrgb: true, ..snap() };
        assert_eq!(icon_kind(&conflict), TrayIcon::Warning);
    }

    #[test]
    fn quitting_saves_the_editor_place_before_it_exits() {
        let source = include_str!("tray.rs");
        let production = source.split("#[cfg(test)]").next().unwrap();
        let quit = &production[production.find("fn quit<").expect("quit")..];
        let save = quit.find("editor::save_place_now(").expect("quit no longer saves the editor place");
        let exit = quit.find(".exit(0)").expect("quit no longer exits");
        assert!(save < exit, "the place is saved before the exit");
    }

    /// #949: opening the app again wakes the poll, so the ask is settled now and not up to
    /// [`POLL_INTERVAL`] later, when it could undo a quit chosen in between.
    #[test]
    fn opening_the_app_wakes_the_poll() {
        let app = tauri::test::mock_app();
        app.manage(TrayState::default());
        let (wake, woken) = std::sync::mpsc::channel();
        *app.state::<TrayState>().wake_poll.lock().unwrap() = Some(wake);
        person_opened(app.handle());
        woken.try_recv().expect("the poll sleeps on");
        assert!(app.state::<TrayState>().start_ask.lock().unwrap().should_ask(Instant::now()));
    }

    /// #949: the ask belongs to an open. A clock is passed in, so the window is arithmetic,
    /// never a sleep.
    #[test]
    fn the_start_ask_belongs_to_an_open_and_stops_when_answered_or_accepted() {
        let t0 = Instant::now();
        let mut ask = StartAsk::default();
        // No open (the `--after-update` relaunch never arms one): never asks.
        assert!(!ask.should_ask(t0), "after-update: no open, no ask");
        // Open with the daemon down: ask on the coming polls.
        ask.opened(t0);
        assert!(ask.should_ask(t0), "the open asks");
        // A refusal changes nothing: the next poll asks again.
        assert!(ask.should_ask(t0 + Duration::from_secs(5)), "refused: still asking");
        // The window passes: stop.
        assert!(!ask.should_ask(t0 + ASK_WINDOW), "the window has passed");
        assert!(!ask.should_ask(t0 + ASK_WINDOW + Duration::from_secs(5)));
        // Accepted: stop at once, inside the window.
        ask.opened(t0);
        ask.accepted();
        assert!(!ask.should_ask(t0 + Duration::from_secs(5)), "accepted: stops");
        // Daemon answered once and then goes away: never asks again for that open, so a Quit
        // while the app is open stays ended.
        ask.opened(t0);
        ask.daemon_answered();
        assert!(!ask.should_ask(t0 + Duration::from_secs(5)), "answered once: a later stop is not asked about");
        // A second open arms it again.
        ask.opened(t0 + Duration::from_secs(10));
        assert!(ask.should_ask(t0 + Duration::from_secs(10)), "second open: asks again");
        assert!(ask.should_ask(t0 + Duration::from_secs(10) + ASK_WINDOW - Duration::from_secs(1)));
        assert!(!ask.should_ask(t0 + Duration::from_secs(10) + ASK_WINDOW));
    }

    #[test]
    fn every_tray_icon_is_a_different_picture_that_loads() {
        let kinds = [TrayIcon::Normal, TrayIcon::Paused, TrayIcon::Offline, TrayIcon::Warning];
        for (i, a) in kinds.iter().enumerate() {
            for b in &kinds[i + 1..] {
                assert_ne!(icon_bytes(*a), icon_bytes(*b), "{a:?} and {b:?} are the same picture");
            }
            assert!(Image::from_bytes(icon_bytes(*a)).is_ok(), "{a:?} does not load");
        }
    }

    #[test]
    fn a_stopped_background_service_says_so_in_each_row_it_disables() {
        let offline = Snapshot { daemon: false, ..Snapshot::offline() };
        assert_eq!(tooltip(&offline), TOOLTIP_OFFLINE);
        assert_eq!(
            menu_item_text(&offline, "power:paused").as_deref(),
            Some("Lighting not available — background service isn't running")
        );

        let app = tauri::test::mock_app();
        let effects = effects_submenu(app.handle(), &offline).unwrap();
        assert_eq!(effects.text().unwrap(), "Effects (background service isn't running)");
        assert!(effects.items().unwrap().is_empty(), "no reason hidden in an unreachable child");

        let fans = fans_submenu(app.handle(), &offline).unwrap();
        assert_eq!(fans.text().unwrap(), "Fan profile (background service isn't running)");
        assert!(fans.items().unwrap().is_empty(), "no reason hidden in an unreachable child");
    }

    #[test]
    fn fan_control_has_one_name_and_says_when_it_is_unavailable() {
        let no_fans = Snapshot { fans: None, ..snap() };
        let app = tauri::test::mock_app();
        let fans = fans_submenu(app.handle(), &no_fans).unwrap();
        assert_eq!(fans.text().unwrap(), "Fan profile (fan control is unavailable)");
        assert!(fans.items().unwrap().is_empty());
        let down = Snapshot { fan_service_down: true, ..snap() };
        assert!(tooltip(&down).starts_with("Fan control is unavailable"), "{}", tooltip(&down));
    }

    #[test]
    fn the_tray_and_the_editor_use_the_same_words_for_the_lights() {
        assert_eq!(menu_item_text(&snap(), "power:paused").as_deref(), Some("Pause lights"));
        let paused = Snapshot { running: false, ..snap() };
        assert_eq!(menu_item_text(&paused, "power:running").as_deref(), Some("Resume lights"));
    }

    #[test]
    fn items_that_only_open_a_page_have_no_ellipsis() {
        let offered = Snapshot { update: Some("0.1.1".into()), ..snap() };
        assert_eq!(menu_item_text(&offered, "fans").as_deref(), Some("Fans"));
        assert_eq!(menu_item_text(&offered, "update").as_deref(), Some("Update to 0.1.1"));
        assert_eq!(menu_item_text(&offered, "editor").as_deref(), Some("Open editor"));
    }

    #[test]
    fn the_update_check_has_a_row_and_a_tooltip_note_until_an_update_is_offered() {
        let checking = Snapshot { update_check: Some("Checking for updates…".into()), ..snap() };
        assert_eq!(menu_item_text(&checking, "update-check-status").as_deref(), Some("Checking for updates…"));
        assert_eq!(tooltip(&checking), "canvas-rgb: lights on \u{b7} Checking for updates…");

        let up_to_date = Snapshot { update_check: Some("Up to date — checked just now".into()), ..snap() };
        assert_eq!(menu_item_text(&up_to_date, "update-check-status").as_deref(), Some("Up to date — checked just now"));

        // An offered update replaces the note with its own row and tooltip line.
        let offered = Snapshot {
            update: Some("0.1.1".into()),
            update_check: Some("Up to date — checked just now".into()),
            ..snap()
        };
        assert_eq!(menu_item_text(&offered, "update-check-status"), None);
        assert!(!tooltip(&offered).contains("Up to date"), "{}", tooltip(&offered));
    }

    #[test]
    fn the_update_check_stops_waiting_for_a_service_that_never_answers() {
        assert!(may_check_for_updates(true, Duration::ZERO), "an answer starts it at once, as before");
        assert!(!may_check_for_updates(false, Duration::from_secs(59)));
        assert!(may_check_for_updates(false, Duration::from_secs(60)));
    }

    #[test]
    fn failed_tray_actions_are_shown_until_the_next_action_succeeds() {
        let mut slot: Option<String> = None;
        assert!(apply_action_outcome(&mut slot, "switch fan profile", Err("the fan service is not reachable")));
        assert_eq!(slot.as_deref(), Some("Couldn't switch fan profile: the fan service is not reachable"));

        let failed = Snapshot { action_error: slot.clone(), ..snap() };
        assert_eq!(action_error_notice(&failed), slot.as_deref());
        assert_eq!(menu_item_text(&failed, "action-error").as_deref(), slot.as_deref());
        assert!(tooltip(&failed).contains("Couldn't switch fan profile"), "{}", tooltip(&failed));

        assert!(apply_action_outcome(&mut slot, "set lighting power", Ok(())));
        assert_eq!(slot, None);
        let recovered = Snapshot { action_error: slot, ..snap() };
        assert_eq!(menu_item_text(&recovered, "action-error"), None);
        assert!(!tooltip(&recovered).contains("Couldn't"), "{}", tooltip(&recovered));
    }
}
