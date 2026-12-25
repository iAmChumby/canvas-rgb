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
        let pipe = ClientOptions::new().security_qos_flags(PIPE_QOS).open(name)?;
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
pub struct ServicePipe;

#[async_trait::async_trait]
impl PipeLink for ServicePipe {
    async fn exchange(&self, request: &PipeRequest) -> Result<PipeResponse, PipeError> {
        let mut client = PipeClient::connect().await?;
        let hello = PipeRequest::Hello {
            protocol: canvas_proto::pipe::PROTOCOL_VERSION,
            daemon_pid: std::process::id(),
        };
        client.request(&hello).await?;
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
        Ok(Ok(PipeResponse::Hello { start_mode, last_exit, safe_start, .. })) => {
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
                }) => {
                    tracing::info!(protocol, service_version, "the service is up");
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
                    // The heartbeat goes every second.
                    loop {
                        tokio::time::sleep(Duration::from_millis(
                            canvas_proto::consts::HEARTBEAT_INTERVAL_MS,
                        ))
                        .await;
                        if client.request(&PipeRequest::Heartbeat).await.is_err() {
                            break;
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
    let hello = PipeRequest::Hello {
        protocol: canvas_proto::pipe::PROTOCOL_VERSION,
        daemon_pid: std::process::id(),
    };
    client.request(&hello).await?;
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
