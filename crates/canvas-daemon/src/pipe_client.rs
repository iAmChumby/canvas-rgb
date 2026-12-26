//! The daemon's client for the service's named pipe (`\\.\pipe\canvas-rgb-svc`).
//!
//! The service does not exist yet, so "pipe absent" is a normal state: the daemon keeps
//! running, `/status` reports `service: down` with `service_down_ms`, and the fans
//! endpoints answer 503 `service_unavailable`.
//!
//! Protocol: length-prefixed JSON, one request and one response in order
//! (`canvas_proto::pipe`).

use canvas_proto::pipe::{decode_len, encode, PipeRequest, PipeResponse, MAX_FRAME};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};

/// How long to wait between reconnect attempts while the service is down.
pub const RECONNECT_INTERVAL: Duration = Duration::from_secs(2);

/// The longest one pipe exchange may take before the daemon gives up on it (issue #628).
///
/// A healthy service answers in milliseconds. Its slowest ordinary answer is a fan write:
/// one header's readback may hold the core lock for `READBACK_SETTLE` (3 s,
/// `crates/canvas-svc/src/fans.rs`), and the service's test for #129 measures two stuck
/// headers holding it for 6 s. The fans writers already give up at 5 s
/// (`state::FANS_LOCK_PIPE_LIMIT`, #225), so 10 s clears that measured case with margin and
/// still ends a stalled service within one heartbeat. A timed-out connection is closed; the
/// caller's next pass reconnects.
pub const EXCHANGE_LIMIT: Duration = Duration::from_secs(10);

/// The longest an update install may take (issue #628). The service reads and stages the
/// installer, up to 256 MiB (`canvas-svc::update_install::MAX_INSTALLER_BYTES`), before it
/// answers; the tray gives the daemon's route 120 s
/// (`app/src-tauri/src/update/service.rs`), so the daemon answers before the tray gives up.
pub const INSTALL_EXCHANGE_LIMIT: Duration = Duration::from_secs(110);

/// The bound for one request: an update install stages a file; every other request is a fan
/// read or write, a sensor toggle, a safe-start switch or the quit notice.
pub fn limit_for(request: &PipeRequest) -> Duration {
    match request {
        PipeRequest::InstallUpdate { .. } => INSTALL_EXCHANGE_LIMIT,
        _ => EXCHANGE_LIMIT,
    }
}

/// The pipe name, from the spine.
pub const PIPE_NAME: &str = canvas_proto::pipe::PIPE_NAME;

/// The service reads an update installer as this client (`ImpersonateNamedPipeClient`, #43), so it
/// may impersonate, not only identify, the daemon. Tokio's default is `SECURITY_IDENTIFICATION`,
/// at which the service's impersonated open of the installer is refused.
pub const PIPE_QOS: u32 = windows::Win32::Storage::FileSystem::SECURITY_IMPERSONATION.0
    | windows::Win32::Storage::FileSystem::SECURITY_SQOS_PRESENT.0;

/// SYSTEM (`S-1-5-18`) and the Administrators group (`S-1-5-32-544`): the owners a real
/// service's pipe can have (a SYSTEM service's objects are owned by Administrators by
/// default).
const SYSTEM_SID: &str = "S-1-5-18";
const ADMINISTRATORS_SID: &str = "S-1-5-32-544";

/// Whether `owner_sid` may serve the pipe named `pipe_name`. On the real pipe name only
/// SYSTEM or Administrators may serve it. Any other name is a private (test) pipe, whose
/// current user is accepted — the pipe name is the injection the tests already have; no
/// environment variable a release build reads decides this.
pub fn owner_accepted(pipe_name: &str, owner_sid: &str, current_user_sid: &str) -> bool {
    owner_sid == SYSTEM_SID
        || owner_sid == ADMINISTRATORS_SID
        || (pipe_name != PIPE_NAME && owner_sid == current_user_sid)
}

/// The current user's SID as a string.
pub fn current_user_sid() -> std::io::Result<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token = windows::Win32::Foundation::HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)?;
        struct TokenHandle(windows::Win32::Foundation::HANDLE);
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
        GetTokenInformation(
            token,
            TokenUser,
            Some(buffer.as_mut_ptr() as *mut std::ffi::c_void),
            std::mem::size_of_val(&buffer) as u32,
            &mut returned,
        )?;
        let user = &*(buffer.as_ptr() as *const TOKEN_USER);
        sid_string(user.User.Sid.0 as *const std::ffi::c_void)
    }
}

fn sid_string(sid: *const std::ffi::c_void) -> std::io::Result<String> {
    use windows::Win32::Foundation::LocalFree;
    use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows::core::PWSTR;
    unsafe {
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(windows::Win32::Security::PSID(sid as *mut _), &mut text)
            .map_err(std::io::Error::other)?;
        let rendered = text.to_string().map_err(std::io::Error::other)?;
        let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(text.0 as *mut _)));
        Ok(rendered)
    }
}

/// The SID of `handle`'s owner, through `GetSecurityInfo` with
/// `OWNER_SECURITY_INFORMATION` (the caller holds `READ_CONTROL`, which both pipe clients
/// get from their generic read access).
fn pipe_owner_sid<T: std::os::windows::io::AsRawHandle>(pipe: &T) -> std::io::Result<String> {
    use windows::Win32::Foundation::{HANDLE, HLOCAL, LocalFree};
    use windows::Win32::Security::{OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID};
    use windows::Win32::Security::Authorization::{GetSecurityInfo, SE_OBJECT_TYPE};
    unsafe {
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
            return Err(std::io::Error::from_raw_os_error(status.0 as i32));
        }
        let rendered = sid_string(owner.0 as *const std::ffi::c_void);
        let _ = LocalFree(Some(HLOCAL(descriptor.0 as *mut _)));
        rendered
    }
}

static OWNER_REFUSAL_LOGGED: std::sync::Once = std::sync::Once::new();

/// Refuses a pipe whose owner is not one a service's pipe can have (see
/// [`owner_accepted`]). The refusal is logged once per process; the caller treats it as
/// the service being away and sends nothing.
pub fn check_pipe_owner<T: std::os::windows::io::AsRawHandle>(pipe: &T, pipe_name: &str) -> std::io::Result<()> {
    let refusal = |message: String| {
        OWNER_REFUSAL_LOGGED.call_once(|| {
            tracing::warn!("{message}");
        });
        std::io::Error::new(std::io::ErrorKind::PermissionDenied, message)
    };
    let owner = match pipe_owner_sid(pipe) {
        Ok(owner) => owner,
        Err(e) => return Err(refusal(format!("could not read the owner of the pipe at {pipe_name}: {e}"))),
    };
    let me = match current_user_sid() {
        Ok(me) => me,
        Err(e) => return Err(refusal(format!("could not read the current user to check the pipe at {pipe_name}: {e}"))),
    };
    if owner_accepted(pipe_name, &owner, &me) {
        Ok(())
    } else {
        Err(refusal(format!(
            "the pipe at {pipe_name} is served by {owner}, not by the background service; refusing to talk to it"
        )))
    }
}

/// A connected pipe client.
pub struct PipeClient {
    /// The open connection, or `None` once a timeout has closed it. A closed client is never
    /// reused: a late answer to the timed-out request would be read as the next response.
    pipe: Option<NamedPipeClient>,
}

impl PipeClient {
    /// Opens the pipe. Fails when the service is not listening.
    pub async fn connect() -> std::io::Result<Self> {
        Self::connect_named(PIPE_NAME).await
    }

    /// Opens the pipe with `name`. `connect` uses the spine's name; the tests give a private
    /// name to their in-process fake service.
    pub async fn connect_named(name: &str) -> std::io::Result<Self> {
        Self::connect_as(name, name).await
    }

    /// [`Self::connect_named`], with the owner a pipe named `rule` must have: a test asks for the
    /// real pipe's rule on a private name.
    async fn connect_as(name: &str, rule: &str) -> std::io::Result<Self> {
        let pipe = ClientOptions::new().security_qos_flags(PIPE_QOS).open(name)?;
        // Before a byte is sent, the pipe's owner must be one a service's pipe can have:
        // another signed-in user could otherwise create the pipe first (or a second
        // instance) and be talked to instead of the service. On a failure the pipe is
        // closed here and the caller sees the service as away.
        check_pipe_owner(&pipe, rule)?;
        Ok(Self { pipe: Some(pipe) })
    }

    /// Sends one request and reads one response, bounded by [`limit_for`] (issue #628).
    ///
    /// On a timeout the connection is dropped, so the caller's next pass reconnects and a late
    /// answer can never be read as the answer to another request. Every caller goes through
    /// this method; the raw exchange below is crate-visible only for the guard, and the source
    /// scan in `tests/pipe_timeouts.rs` fails with `file:line` when anything else calls it.
    pub async fn request(&mut self, request: &PipeRequest) -> Result<PipeResponse, PipeError> {
        let limit = limit_for(request);
        if self.pipe.is_none() {
            return Err(PipeError::Timeout(limit));
        }
        match tokio::time::timeout(limit, exchange_unbounded(self, request)).await {
            Ok(answer) => answer,
            Err(_) => {
                self.pipe = None;
                tracing::debug!(limit = ?limit, "the service did not answer in time; the connection was closed");
                Err(PipeError::Timeout(limit))
            }
        }
    }
}

/// One frame out and one frame back.
///
/// Unbounded on purpose: [`PipeClient::request`] is its only caller and applies the bound.
/// A source scan in `tests/pipe_timeouts.rs` fails with `file:line` when daemon code calls this
/// directly or makes it `pub` (rather than `pub(crate)`).
pub(crate) async fn exchange_unbounded(
    client: &mut PipeClient,
    request: &PipeRequest,
) -> Result<PipeResponse, PipeError> {
    let Some(pipe) = client.pipe.as_mut() else {
        return Err(PipeError::Io(std::io::Error::new(
            std::io::ErrorKind::NotConnected,
            "the pipe client is closed",
        )));
    };
    let frame = encode(request).map_err(PipeError::Frame)?;
    if frame.len() as u32 > MAX_FRAME {
        return Err(PipeError::Frame(canvas_proto::pipe::FrameError::TooLarge(frame.len() as u32)));
    }
    pipe.write_all(&frame).await.map_err(PipeError::Io)?;
    pipe.flush().await.map_err(PipeError::Io)?;

    let mut prefix = [0u8; 4];
    pipe.read_exact(&mut prefix).await.map_err(PipeError::Io)?;
    let len = decode_len(prefix).map_err(PipeError::Frame)? as usize;
    let mut body = vec![0u8; len];
    if len > 0 {
        pipe.read_exact(&mut body).await.map_err(PipeError::Io)?;
    }
    serde_json::from_slice(&body).map_err(PipeError::Json)
}

/// Why a pipe exchange failed.
#[derive(Debug, thiserror::Error)]
pub enum PipeError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("frame: {0}")]
    Frame(#[from] canvas_proto::pipe::FrameError),
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
    /// The service did not answer within the bound, and the connection was closed.
    #[error("the service did not answer within {0:?}")]
    Timeout(Duration),
    /// The pipe could not be opened, so nothing was sent (A-177).
    #[error("connect: {0}")]
    Connect(std::io::Error),
    /// The service refused the greeting, so nothing after `Hello` was sent. Carries the
    /// service's own code and reason (A-177).
    #[error("the service refused ({code}): {message}")]
    Refused { code: String, message: String },
}

/// Reads the answer to a `Hello`: only a greeting at [`PROTOCOL_VERSION`] lets the
/// exchange continue (A-177).
///
/// An `Error` answer is the service refusing this client (admission, the client limit,
/// a protocol mismatch), a greeting at another version is a version skew, and anything
/// else is not an answer to `Hello` at all. Each is a [`PipeError::Refused`] carrying
/// the service's reason, and the caller sends nothing more on that connection.
pub fn check_hello(answer: &PipeResponse) -> Result<(), PipeError> {
    use canvas_proto::api::error_codes;
    match answer {
        PipeResponse::Hello { protocol, .. } if *protocol == canvas_proto::pipe::PROTOCOL_VERSION => Ok(()),
        PipeResponse::Hello { protocol, .. } => Err(PipeError::Refused {
            code: error_codes::VALIDATION.into(),
            message: format!(
                "protocol {protocol} is not supported; the service speaks {}",
                canvas_proto::pipe::PROTOCOL_VERSION
            ),
        }),
        PipeResponse::Error { code, message } => Err(PipeError::Refused { code: code.clone(), message: message.clone() }),
        other => Err(PipeError::Refused {
            code: error_codes::VALIDATION.into(),
            message: format!("the service answered Hello with {other:?}"),
        }),
    }
}

/// Greets the service with `Hello` and reads the answer (A-177): a refusal, and any
/// failure of the greeting itself, means the request that follows was never sent, so
/// the caller stops here instead of writing down a pipe the service has closed.
async fn greet(client: &mut PipeClient) -> Result<PipeResponse, PipeError> {
    let hello = PipeRequest::Hello {
        protocol: canvas_proto::pipe::PROTOCOL_VERSION,
        daemon_pid: std::process::id(),
    };
    let answer = client.request(&hello).await.map_err(|e| PipeError::Refused {
        code: canvas_proto::api::error_codes::SERVICE_UNAVAILABLE.into(),
        message: format!("the service did not answer Hello ({e}); nothing was sent"),
    })?;
    check_hello(&answer)?;
    Ok(answer)
}

/// One request to the service and its answer. The daemon's [`App`] holds one of these, so
/// the tests can put a fake service behind the API.
///
/// [`App`]: crate::state::App
#[async_trait::async_trait]
pub trait PipeLink: Send + Sync {
    async fn exchange(&self, request: &PipeRequest) -> Result<PipeResponse, PipeError>;
}

/// The real service pipe: a fresh connection per request, greeted with `Hello`.
///
/// The name is the spine's pipe; `new` exists so a test can point it at its own fake
/// service instead of the real `\\.\pipe\canvas-rgb-svc`.
pub struct ServicePipe {
    pipe_name: String,
}

impl Default for ServicePipe {
    fn default() -> Self {
        Self { pipe_name: PIPE_NAME.into() }
    }
}

impl ServicePipe {
    pub fn new(pipe_name: impl Into<String>) -> Self {
        Self { pipe_name: pipe_name.into() }
    }
}

#[async_trait::async_trait]
impl PipeLink for ServicePipe {
    async fn exchange(&self, request: &PipeRequest) -> Result<PipeResponse, PipeError> {
        // A failed open sent nothing; a refused greeting sent nothing after Hello. A
        // failure from here on may mean the request landed (A-177).
        let mut client = PipeClient::connect_named(&self.pipe_name).await.map_err(PipeError::Connect)?;
        greet(&mut client).await?;
        client.request(request).await
    }
}

/// How long a start waits for the service's first `Hello`. Inside the 30 s first-heartbeat
/// grace; a start that gets no answer in time runs normally until one arrives (#577).
pub const FIRST_HELLO_LIMIT: Duration = Duration::from_secs(2);

/// Reads the mode the service chose for this run from its first `Hello`, before anything is
/// restored or played. A failed, late or different answer decides nothing: the run starts
/// normally, and the reconnect loop hands the next answer to [`apply_hello`].
pub async fn read_start_decision(
    app: &std::sync::Arc<crate::state::App>,
) -> canvas_proto::api::SafeStartMode {
    let hello = PipeRequest::Hello {
        protocol: canvas_proto::pipe::PROTOCOL_VERSION,
        daemon_pid: std::process::id(),
    };
    match tokio::time::timeout(FIRST_HELLO_LIMIT, app.pipe.exchange(&hello)).await {
        Ok(Ok(PipeResponse::Hello { protocol, start_mode, last_exit, safe_start, .. }))
            if protocol == canvas_proto::pipe::PROTOCOL_VERSION =>
        {
            apply_hello(app, start_mode, last_exit, safe_start).await;
        }
        Ok(other) => {
            tracing::debug!(response = ?other, "no start hello from the service; starting normally until it answers");
        }
        Err(_) => {
            tracing::info!("the service did not answer before the start hello timed out; starting normally until it does");
        }
    }
    // The latch, not this reply, is the mode: an earlier answer in the same run cannot be
    // overridden by a later one.
    app.start_mode()
}

/// Takes one answered `Hello`. The first one decides the mode for the whole run, whenever it
/// arrives: a Safe one turns a run that started without an answer safe on the spot (#577).
pub async fn apply_hello(
    app: &std::sync::Arc<crate::state::App>,
    mode: canvas_proto::api::SafeStartMode,
    last_exit: canvas_proto::api::LastExit,
    record: Option<canvas_proto::api::SafeStart>,
) {
    if mode == canvas_proto::api::SafeStartMode::Safe {
        crate::scenes::enter_safe(app, last_exit, record).await;
    } else {
        app.latch_start_from(mode, last_exit, record);
    }
    // A (re)connection answered a Hello: the service may have missed the boot colour while
    // it was down, so sync it now, on its own task — the connection and its heartbeats do
    // not wait for the pipe exchange (#847).
    crate::api::fans::spawn_boot_color_sync(app);
}

/// The least time between two of the same line from the reconnect loop. It reconnects every few
/// seconds, so a service that keeps refusing would otherwise fill the log (#1057).
const REPEAT_LOG_INTERVAL: Duration = Duration::from_secs(60);

/// Whether a repeating line may be logged now, and if so notes the time.
fn log_is_due(last: &mut Option<tokio::time::Instant>) -> bool {
    let due = last.is_none_or(|at| at.elapsed() >= REPEAT_LOG_INTERVAL);
    if due {
        *last = Some(tokio::time::Instant::now());
    }
    due
}

/// Keeps one connection to the service alive: greets it, heartbeats it, clears the service
/// version when it stops answering, and reconnects after [`RECONNECT_INTERVAL`].
///
/// `connect` opens a fresh connection each pass: [`PipeClient::connect`] in the daemon, a
/// private named pipe in the tests.
pub async fn run_pipe_client<F, Fut>(app: std::sync::Arc<crate::state::App>, mut connect: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = std::io::Result<PipeClient>>,
{
    let mut down_since = tokio::time::Instant::now();
    let mut first_beat_logged = false;
    let mut last_warned: Option<tokio::time::Instant> = None;
    let mut last_up_logged: Option<tokio::time::Instant> = None;
    loop {
        if let Ok(mut client) = connect().await {
            let hello = PipeRequest::Hello {
                protocol: canvas_proto::pipe::PROTOCOL_VERSION,
                daemon_pid: std::process::id(),
            };
            match client.request(&hello).await {
                Ok(PipeResponse::Hello {
                    protocol,
                    service_version,
                    start_mode,
                    last_exit,
                    safe_start,
                }) if protocol == canvas_proto::pipe::PROTOCOL_VERSION => {
                    // Every reconnect gets here: a connection that keeps failing must not repeat it.
                    if log_is_due(&mut last_up_logged) {
                        tracing::info!(protocol, service_version, "the service is up");
                    }
                    // Help & About shows the service that answered, not a guess (#574 R6).
                    app.set_service_version(service_version.clone());
                    app.service_down_ms.store(0, std::sync::atomic::Ordering::SeqCst);
                    down_since = tokio::time::Instant::now();
                    // A start that got no answer learns its mode here (#577). On its
                    // own task: the heartbeats do not wait for the lights.
                    let late = app.clone();
                    tokio::spawn(async move {
                        apply_hello(&late, start_mode, last_exit, safe_start).await;
                    });
                    // The heartbeat goes every second. The service ends a daemon whose
                    // heartbeats stop, and the daemon's own log is the only place that shows
                    // from this side whether they were answered (#1057).
                    let said_hello = tokio::time::Instant::now();
                    let mut answered: u64 = 0;
                    loop {
                        tokio::time::sleep(Duration::from_millis(
                            canvas_proto::consts::HEARTBEAT_INTERVAL_MS,
                        ))
                        .await;
                        match client.request(&PipeRequest::Heartbeat).await {
                            Ok(PipeResponse::Ok) => {
                                answered += 1;
                                if !first_beat_logged {
                                    first_beat_logged = true;
                                    tracing::info!(
                                        ms = said_hello.elapsed().as_millis() as u64,
                                        "the service answered the first heartbeat"
                                    );
                                }
                            }
                            // The service answered, but not with "counted": it refused the
                            // beat, and a daemon whose beats are refused is ended as hung.
                            Ok(other) => {
                                if log_is_due(&mut last_warned) {
                                    tracing::warn!(
                                        response = ?other,
                                        answered,
                                        "the service did not take a heartbeat; reconnecting"
                                    );
                                }
                                break;
                            }
                            Err(e) => {
                                if log_is_due(&mut last_warned) {
                                    tracing::warn!(
                                        error = %e,
                                        answered,
                                        "a heartbeat got no answer from the service; reconnecting"
                                    );
                                }
                                break;
                            }
                        }
                        // The service answered: an outage that follows counts from this answer,
                        // not from the connection's start.
                        down_since = tokio::time::Instant::now();
                    }
                }
                Ok(other) => {
                    tracing::warn!(response = ?other, "the service answered the hello differently");
                }
                Err(e) => {
                    tracing::debug!(error = %e, "the service did not answer the hello");
                }
            }
        }

        // The service is down: the old `Hello` no longer describes what answers now, so
        // Help & About must not keep showing it (#574).
        app.clear_service_version();
        let down = down_since.elapsed().as_millis() as u64;
        app.service_down_ms.store(down.max(1), std::sync::atomic::Ordering::SeqCst);
        tokio::time::sleep(RECONNECT_INTERVAL).await;
    }
}

/// Sends one request through the app's [`PipeLink`], bounded by [`limit_for`] (issue #628).
///
/// The real link is [`ServicePipe`], whose own client is bounded as well; this outer bound also
/// covers a fake link and makes a whole route answer inside one bound, `Hello` included.
async fn exchange_within(
    app: &std::sync::Arc<crate::state::App>,
    request: &PipeRequest,
) -> Result<PipeResponse, PipeError> {
    let limit = limit_for(request);
    match tokio::time::timeout(limit, app.pipe.exchange(request)).await {
        Ok(answer) => answer,
        Err(_) => {
            tracing::warn!(limit = ?limit, "the service did not answer in time; the exchange was dropped");
            Err(PipeError::Timeout(limit))
        }
    }
}

/// Sends one request to the service through the app's pipe.
///
/// A missing pipe is reported as an error, which the API turns into 503
/// `service_unavailable`.
pub async fn send(
    app: &std::sync::Arc<crate::state::App>,
    request: &PipeRequest,
) -> Result<PipeResponse, PipeError> {
    let response = exchange_within(app, request).await?;
    // The pipe answered, so the service is up.
    app.service_down_ms.store(0, std::sync::atomic::Ordering::SeqCst);
    Ok(response)
}

/// Asks a freshly connected client for the fan status, as the fan poller does: greet the
/// service with `Hello`, then ask for `FanStatus`. Both frames are bounded by
/// [`PipeClient::request`]; on an error the caller drops the client and connects again.
pub async fn fan_poll(client: &mut PipeClient) -> Result<PipeResponse, PipeError> {
    greet(client).await?;
    client.request(&PipeRequest::FanStatus).await
}

/// Tells the service the daemon is quitting on purpose, so it does not restart it (G3).
///
/// The pipe being absent is normal: the service may not exist yet.
pub async fn notify_quitting(app: &std::sync::Arc<crate::state::App>) {
    // Through the app's pipe like every other request, never a direct connection: a fakes-mode
    // daemon has an in-process fake there and must never reach the real service (#199).
    if let Err(e) = exchange_within(app, &PipeRequest::DaemonQuitting).await {
        tracing::debug!(error = %e, "the service pipe is not up or did not acknowledge the quit; nothing to tell");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pipe_name_matches_the_spine() {
        assert_eq!(PIPE_NAME, r"\\.\pipe\canvas-rgb-svc");
    }

    fn hello_at(protocol: u32) -> PipeResponse {
        PipeResponse::Hello {
            protocol,
            service_version: "fake".into(),
            start_mode: canvas_proto::api::SafeStartMode::Normal,
            last_exit: canvas_proto::api::LastExit::Unknown,
            safe_start: None,
        }
    }

    /// The answer to `Hello` decides (A-177): our version continues, every refusal and
    /// everything else does not, and each carries the service's reason.
    #[test]
    fn the_hello_answer_decides_whether_anything_else_is_sent() {
        assert!(check_hello(&hello_at(canvas_proto::pipe::PROTOCOL_VERSION)).is_ok());

        for (answer, code) in [
            (
                PipeResponse::Error { code: "unauthorized".into(), message: "not the launched daemon".into() },
                "unauthorized",
            ),
            (
                PipeResponse::Error { code: "service_unavailable".into(), message: "client limit".into() },
                "service_unavailable",
            ),
            (
                PipeResponse::Error { code: "validation".into(), message: "protocol 99 is not supported".into() },
                "validation",
            ),
            (hello_at(99), "validation"),
            (PipeResponse::Ok, "validation"),
        ] {
            let error = check_hello(&answer).expect_err("not a greeting we continue on");
            match &error {
                PipeError::Refused { code: got, message } => {
                    assert_eq!(got, code, "{answer:?}");
                    assert!(!message.is_empty(), "{answer:?}");
                }
                other => panic!("expected a refusal for {answer:?}, got {other:?}"),
            }
        }
        let wrong_version = check_hello(&hello_at(99)).unwrap_err();
        assert!(wrong_version.to_string().contains("99"), "{wrong_version}");
    }

    /// G1 item 2b: on the real pipe name only SYSTEM or the Administrators group may serve it;
    /// on a private (test) name the current user is accepted instead.
    #[test]
    fn the_pipe_owner_must_be_system_or_administrators_on_the_real_name() {
        let me = current_user_sid().expect("the current user sid");
        assert!(me.starts_with("S-1-5-"), "{me}");
        assert!(owner_accepted(PIPE_NAME, "S-1-5-18", &me), "SYSTEM serves");
        assert!(owner_accepted(PIPE_NAME, "S-1-5-32-544", &me), "Administrators serves");
        assert!(!owner_accepted(PIPE_NAME, &me, &me), "the current user does not serve the real name");
        assert!(!owner_accepted(PIPE_NAME, "S-1-5-21-1-2-3-1001", &me), "another user does not serve");
        assert!(owner_accepted(r"\\.\pipe\canvas-rgb-test-private", &me, &me), "a private test pipe serves");
        assert!(!owner_accepted(r"\\.\pipe\canvas-rgb-test-private", "S-1-5-21-1-2-3-1001", &me));
    }

    /// A pipe served by an ordinary user is refused before a byte is sent.
    #[tokio::test]
    async fn a_pipe_another_user_serves_gets_nothing() {
        use tokio::io::AsyncReadExt;
        let name = format!(r"\\.\pipe\canvas-rgb-test-{}-owner", std::process::id());
        let mut server = tokio::net::windows::named_pipe::ServerOptions::new().first_pipe_instance(true).create(&name).unwrap();
        // This process may own what it creates as Administrators when it runs elevated (CI does).
        if owner_accepted(PIPE_NAME, &pipe_owner_sid(&server).unwrap(), "") {
            eprintln!("skipped: an elevated run owns its pipes as Administrators");
            return;
        }
        let refused = PipeClient::connect_as(&name, PIPE_NAME).await.err().expect("the owner is not the service");
        assert_eq!(refused.kind(), std::io::ErrorKind::PermissionDenied, "{refused}");
        let _ = server.connect().await;
        let mut sent = Vec::new();
        let _ = server.read_to_end(&mut sent).await;
        assert!(sent.is_empty(), "the client sent {} bytes", sent.len());
    }

    #[test]
    fn a_frame_round_trips() {
        let request = PipeRequest::Heartbeat;
        let frame = encode(&request).unwrap();
        let decoded: PipeRequest = canvas_proto::pipe::decode(&frame).unwrap();
        assert_eq!(decoded, request);
    }
}

#[cfg(test)]
mod qos_tests {
    /// The service impersonates the daemon to read an installer (#43); identification level fails that.
    #[test]
    fn the_pipe_client_allows_impersonation() {
        assert_eq!(super::PIPE_QOS, 0x0002_0000 | 0x0010_0000);
    }
}
