//! The named-pipe server the daemon talks to (`\\.\pipe\canvas-rgb-svc`).
//!
//! Security (from the security review): the first instance is created with
//! `first_pipe_instance(true)`, so a squatter that created the name first makes the service
//! fail loudly. The DACL grants SYSTEM full control and the interactive user (S-1-5-4)
//! the rights a client needs to open, read, write and read the owner: generic read and
//! write without the create-pipe-instance right, so another signed-in user cannot create
//! a second instance of the pipe. Remote clients are rejected.
//!
//! Per connection, in order:
//! 1. The client must be in the active console session, and if the service launched a daemon,
//!    the client must be that daemon's process ID. Otherwise it gets `unauthorized` and the
//!    connection closes. See [`admit`]. The same check runs again for every request
//!    (the launched daemon's own `Hello` and `Heartbeat` are always taken), so a client that was
//!    admitted at connect time is not served after the console session moves, after the
//!    service launches a daemon that is not it, or after the daemon it was is replaced.
//! 2. The first message must be `Hello`. Anything else gets a validation error and the
//!    connection closes.
//! 3. Every rejection is logged with the client's PID and session, through [`RefusalLog`], so
//!    a client that is refused every second cannot fill the service log.
//!
//! At most [`MAX_CLIENTS`] connections are served at once; one over the cap is refused with
//! `service_unavailable` and closed. Every read is bounded (#629): the first frame must finish
//! within [`FIRST_FRAME_TIMEOUT`] of connect, each later frame within [`FRAME_TIMEOUT`] of its
//! first byte, and a later frame may wait at most [`IDLE_TIMEOUT`] for that first byte. A
//! connection that misses its bound is closed and logged with its PID and session.
//!
//! Two requests are stricter than the rest: `InstallUpdate` and `DaemonQuitting` are accepted
//! only from the daemon this service launched, and are refused while no daemon runs (see
//! [`admit_daemon`]). `DaemonQuitting` says the daemon is leaving on purpose, so the service
//! stops supervising it; a client that is not that daemon must not be able to say it (#6).
//!
//! Framing is `canvas_proto::pipe`: a u32 little-endian length, then JSON. One request gets
//! one response, in order. Frames over `MAX_FRAME` get an error and the connection closes.
//! The OS calls for step 1 sit behind [`PeerProbe`], so tests use a fake.

use crate::service::Core;
use crate::update_install::{win::ImpersonatingReader, ClientFileReader, RefusingReader};
use canvas_proto::api::error_codes;
use canvas_proto::pipe::{decode_body, decode_len, encode, PipeRequest, PipeResponse, PIPE_NAME};
use crate::daemon::{HeartbeatClock, Stamp};
use std::ffi::c_void;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
use tokio::sync::{Mutex, Semaphore};
use windows_sys::Win32::Foundation::{LocalFree, FALSE, HANDLE};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
use windows_sys::Win32::System::Pipes::{GetNamedPipeClientProcessId, GetNamedPipeClientSessionId};
use windows_sys::Win32::System::RemoteDesktop::WTSGetActiveConsoleSessionId;

/// Overrides the pipe name. Tests only; the service uses the spine name.
pub const PIPE_NAME_ENV: &str = "CANVAS_RGB_PIPE_NAME";
/// SYSTEM: full control. Interactive user (S-1-5-4): `0x0012019B`, generic read and write
/// (`0x0012019F`) without `FILE_CREATE_PIPE_INSTANCE` (`0x4`), so a client can open, read,
/// write and read the owner (that mask includes `READ_CONTROL`) but cannot create another
/// instance of the pipe.
pub const PIPE_SDDL: &str = "D:(A;;GA;;;SY)(A;;0x0012019B;;;S-1-5-4)";
const SDDL_REVISION_1: u32 = 1;

/// The most clients served at once (#629). The daemon keeps one heartbeat connection open
/// and opens one per fan poll or API request, so a handful are in use at any time; the rest
/// is headroom. A client over the cap is refused, never queued, so its pipe instance is
/// closed at once instead of piling up to the OS instance limit.
pub const MAX_CLIENTS: usize = 32;
/// From connect to the last byte of the first frame, which must be `Hello` (#629). A client
/// that sends nothing, or half a frame, is closed after this.
pub const FIRST_FRAME_TIMEOUT: Duration = Duration::from_secs(5);
/// From a frame's first byte to its last, after the first frame (#629). A local pipe moves a
/// whole `MAX_FRAME` well inside this.
pub const FRAME_TIMEOUT: Duration = Duration::from_secs(10);
/// Between frames, after the first (#629). The daemon's heartbeat connection sends one every
/// `HEARTBEAT_INTERVAL_MS` (1 s) and every other client opens a connection per request, so
/// this is sixty times the shortest real gap. A connection quiet for longer is closed.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(60);

pub fn pipe_name() -> String {
    std::env::var(PIPE_NAME_ENV).unwrap_or_else(|_| PIPE_NAME.to_string())
}

/// What the OS says about the client at the other end of one pipe connection. Real: [`WinPeer`].
/// Tests: a fake.
pub trait PeerProbe: Send {
    /// Session of the client end of the pipe.
    fn client_session_id(&self) -> io::Result<u32>;
    /// Process ID of the client end of the pipe.
    fn client_process_id(&self) -> io::Result<u32>;
    /// The session attached to the physical console (`0xFFFFFFFF` when none is attached).
    fn console_session_id(&self) -> u32;
    /// Reads files as this client (impersonating it). The default refuses every read.
    fn file_reader(&self) -> Box<dyn ClientFileReader> {
        Box::new(RefusingReader)
    }
}

/// A client that passed [`admit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Admitted {
    pub pid: u32,
    pub session: u32,
}

/// A client that failed [`admit`]. Whatever the OS could read is kept for the log line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rejected {
    pub pid: Option<u32>,
    pub session: Option<u32>,
    pub reason: String,
}

/// The admission rule. The client must be in the console session. If the service launched a
/// daemon, the client must be exactly that daemon's process. With no daemon launched, any client
/// in the console session is admitted, and the `Hello` decides what it may do next.
pub fn admit(peer: &dyn PeerProbe, launched_daemon: Option<u32>) -> Result<Admitted, Rejected> {
    let session = peer.client_session_id().map_err(|e| Rejected {
        pid: None,
        session: None,
        reason: format!("cannot read the client session: {e}"),
    })?;
    let pid = peer.client_process_id().map_err(|e| Rejected {
        pid: None,
        session: Some(session),
        reason: format!("cannot read the client process: {e}"),
    })?;
    let console = peer.console_session_id();
    if session != console {
        return Err(Rejected {
            pid: Some(pid),
            session: Some(session),
            reason: format!("client session {session} is not the console session {console}"),
        });
    }
    if let Some(daemon) = launched_daemon {
        if pid != daemon {
            return Err(Rejected {
                pid: Some(pid),
                session: Some(session),
                reason: format!("client pid {pid} is not the launched daemon pid {daemon}"),
            });
        }
    }
    Ok(Admitted { pid, session })
}

/// A request that only the daemon this service launched may make. The client is admitted as
/// usual first (it must be in the console session), and then it must be that daemon's process:
/// with no launched daemon, or with a client that is not it, the request is refused. `what`
/// names the request in the refusal, so the log says which one was refused.
pub fn admit_daemon(
    peer: &dyn PeerProbe,
    launched_daemon: Option<u32>,
    what: &str,
) -> Result<Admitted, Rejected> {
    let who = admit(peer, launched_daemon)?;
    match launched_daemon {
        Some(daemon) if daemon == who.pid => Ok(who),
        Some(daemon) => Err(Rejected {
            pid: Some(who.pid),
            session: Some(who.session),
            reason: format!("{what} is only accepted from the launched daemon (pid {daemon}), not pid {}", who.pid),
        }),
        None => Err(Rejected {
            pid: Some(who.pid),
            session: Some(who.session),
            reason: format!("{what} is only accepted from the daemon this service launched, and none is running"),
        }),
    }
}

/// `InstallUpdate` is stricter than every other operation: it skips the daemon's API token and the
/// 9430-owner check, so it is accepted only from the daemon this service launched. With no launched
/// daemon, or a client that is not that daemon's process, it is refused.
pub fn admit_install(peer: &dyn PeerProbe, launched_daemon: Option<u32>) -> Result<Admitted, Rejected> {
    admit_daemon(peer, launched_daemon, "InstallUpdate")
}

/// How long a refusal that repeats is counted before its next log line.
pub const REFUSAL_SUMMARY_INTERVAL: Duration = Duration::from_secs(600);
/// How many different refusals are told apart at once. Every further one is counted under one
/// shared entry, so a program that comes back with a new pid each time cannot fill the log.
const REFUSAL_KIND_CAP: usize = 16;
/// The text of that shared entry. Its lines also name the latest refusal counted there.
const REFUSAL_OTHERS: &str = "rejected more pipe clients than are listed one by one";

/// One refusal, told apart by its whole text: pid, session and reason.
struct Refusal {
    text: String,
    /// What the shared entry last counted; `None` for an entry of its own.
    latest: Option<String>,
    /// How often it came back since its last line.
    repeats: u64,
    line_at: Instant,
}

/// Rate-limits the log lines about refused clients. A refusal is logged the first time;
/// repeats are counted and written as one line per [`REFUSAL_SUMMARY_INTERVAL`], for each
/// refusal on its own, so two clients that take turns are counted like one that keeps coming.
/// One that stayed away for an interval is forgotten. That bounds the log to one line per
/// interval for each of the [`REFUSAL_KIND_CAP`] entries and the shared one, whatever
/// connects. The clock is passed in, so tests use their own.
#[derive(Default)]
pub struct RefusalLog {
    seen: std::sync::Mutex<Vec<Refusal>>,
}

impl RefusalLog {
    /// Notes one refusal and returns the lines to log for it.
    fn note(&self, now: Instant, pid: Option<u32>, session: Option<u32>, reason: &str) -> Vec<String> {
        let mut seen = self.seen.lock().unwrap_or_else(|p| p.into_inner());
        let due = |r: &Refusal| now.saturating_duration_since(r.line_at) >= REFUSAL_SUMMARY_INTERVAL;
        seen.retain(|r| r.repeats > 0 || !due(r));
        let mut lines = Vec::new();
        let mut text = format!("rejected a pipe client (pid={pid:?}, session={session:?}): {reason}");
        let mut latest = None;
        if seen.len() >= REFUSAL_KIND_CAP && !seen.iter().any(|r| r.text == text) {
            latest = Some(std::mem::replace(&mut text, REFUSAL_OTHERS.to_string()));
        }
        match seen.iter_mut().find(|r| r.text == text) {
            Some(known) => {
                known.repeats += 1;
                known.latest = latest;
            }
            None => {
                lines.push(match &latest {
                    Some(latest) => format!("{text}; the latest: {latest}"),
                    None => text.clone(),
                });
                seen.push(Refusal { text, latest, repeats: 0, line_at: now });
            }
        }
        for r in seen.iter_mut().filter(|r| due(r)) {
            let latest = r.latest.as_ref().map(|l| format!("; the latest: {l}")).unwrap_or_default();
            lines.push(format!("{}; repeated {} more time(s) since the last line{latest}", r.text, r.repeats));
            r.repeats = 0;
            r.line_at = now;
        }
        lines
    }

    /// Notes one refusal now and logs what [`Self::note`] returns for it.
    fn warn(&self, pid: Option<u32>, session: Option<u32>, reason: &str) {
        for line in self.note(Instant::now(), pid, session, reason) {
            tracing::warn!("{line}");
        }
    }
}

/// The production probe: the Win32 calls on one connected pipe instance.
pub struct WinPeer {
    /// The pipe handle as a number, so the probe is `Send`. Valid while the pipe instance lives,
    /// and the probe is only ever used inside `handle_client`, which owns that instance.
    pipe: usize,
}

impl WinPeer {
    pub fn of(pipe: &NamedPipeServer) -> Self {
        Self { pipe: pipe.as_raw_handle() as usize }
    }

    fn handle(&self) -> HANDLE {
        self.pipe as HANDLE
    }
}

impl PeerProbe for WinPeer {
    fn client_session_id(&self) -> io::Result<u32> {
        let mut session = 0u32;
        // SAFETY: the handle belongs to a live pipe instance owned by the calling task; `session` is a valid out-pointer.
        let ok = unsafe { GetNamedPipeClientSessionId(self.handle(), &mut session) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(session)
    }

    fn client_process_id(&self) -> io::Result<u32> {
        let mut pid = 0u32;
        // SAFETY: as above; `pid` is a valid out-pointer.
        let ok = unsafe { GetNamedPipeClientProcessId(self.handle(), &mut pid) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(pid)
    }

    fn console_session_id(&self) -> u32 {
        // SAFETY: takes no pointers and cannot fail in a way that matters: 0xFFFFFFFF means no console session.
        unsafe { WTSGetActiveConsoleSessionId() }
    }

    fn file_reader(&self) -> Box<dyn ClientFileReader> {
        Box::new(ImpersonatingReader::of(self.handle()))
    }
}

/// Builds the probe for each new connection.
pub type PeerFactory = Arc<dyn Fn(&NamedPipeServer) -> Box<dyn PeerProbe> + Send + Sync>;

/// The production factory: a [`WinPeer`] per connection.
pub fn win_peers() -> PeerFactory {
    Arc::new(|pipe: &NamedPipeServer| -> Box<dyn PeerProbe> { Box::new(WinPeer::of(pipe)) })
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// Creates one pipe instance with the SDDL ACL. The first instance also claims the name.
pub fn create_instance(name: &str, first: bool) -> io::Result<NamedPipeServer> {
    create_instance_with_sddl(name, first, PIPE_SDDL)
}

/// Creates one pipe instance with the given SDDL ACL. The tests pass their own ACL (the
/// interactive user who runs them must be able to create the follow-on instances a test
/// server needs; the service itself runs as SYSTEM, which the production ACL gives full
/// control). The first instance also claims the name.
pub fn create_instance_with_sddl(name: &str, first: bool, sddl_text: &str) -> io::Result<NamedPipeServer> {
    let sddl = wide(sddl_text);
    let mut descriptor: *mut c_void = std::ptr::null_mut();
    // SAFETY: `sddl` is NUL-terminated; `descriptor` receives a LocalAlloc'd buffer freed below.
    let ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: FALSE,
    };
    let mut options = ServerOptions::new();
    options.first_pipe_instance(first).reject_remote_clients(true);
    // SAFETY: `attributes` and the descriptor it points to are alive for the call, and the
    // kernel copies the descriptor when the instance is created.
    let server = unsafe {
        options.create_with_security_attributes_raw(name, &mut attributes as *mut SECURITY_ATTRIBUTES as *mut c_void)
    };
    // SAFETY: `descriptor` was allocated by ConvertStringSecurityDescriptor... and is freed once.
    unsafe { LocalFree(descriptor as _) };
    server
}

/// Serves requests forever on `first` and on new instances created after each connect.
/// `peers` builds the OS probe for each connection. At most [`MAX_CLIENTS`] connections are
/// served at once; each frame read is bounded (see [`FIRST_FRAME_TIMEOUT`], [`FRAME_TIMEOUT`]
/// and [`IDLE_TIMEOUT`]) so a client that goes quiet cannot hold an instance forever (#629).
pub async fn serve(core: Arc<Mutex<Core>>, name: String, first: NamedPipeServer, peers: PeerFactory) -> io::Result<()> {
    serve_with_sddl(core, name, first, peers, PIPE_SDDL).await
}

/// [`serve`] with the ACL for the follow-on instances: the tests pass their own (see
/// [`create_instance_with_sddl`]).
pub(crate) async fn serve_with_sddl(
    core: Arc<Mutex<Core>>,
    name: String,
    first: NamedPipeServer,
    peers: PeerFactory,
    sddl: &str,
) -> io::Result<()> {
    // Heartbeats are stamped on arrival, off the core lock, so a slow fan write (which holds
    // the lock) cannot age a heartbeat (#129). Grabbed once before anything can block.
    let heartbeats = core.lock().await.daemon.shared_heartbeats();
    // One permit per served connection, shared by every connection; a permit is held for
    // the connection's whole life and given back when `handle_client` returns (#629).
    let permits = Arc::new(Semaphore::new(MAX_CLIENTS));
    // Every rejection is logged through this one limiter, shared by every connection.
    let refusals = Arc::new(RefusalLog::default());
    let mut server = first;
    loop {
        server.connect().await?;
        let next = loop {
            match create_instance_with_sddl(&name, false, sddl) {
                Ok(instance) => break instance,
                Err(e) => {
                    tracing::error!(error = %e, "could not create the next pipe instance; retrying");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
        };
        let connected = std::mem::replace(&mut server, next);
        let peer = peers(&connected);
        tokio::spawn(handle_client(
            connected,
            Arc::clone(&core),
            peer,
            Arc::clone(&heartbeats),
            Arc::clone(&permits),
            Arc::clone(&refusals),
        ));
    }
}

fn error(code: &str, message: impl Into<String>) -> PipeResponse {
    PipeResponse::Error { code: code.into(), message: message.into() }
}

/// Bounded like a read: a client that takes no answers must not hold its slot for good.
async fn write_response(pipe: &mut NamedPipeServer, response: &PipeResponse) -> io::Result<()> {
    let frame = encode(response).map_err(|e| io::Error::other(e.to_string()))?;
    let write = async {
        pipe.write_all(&frame).await?;
        pipe.flush().await
    };
    tokio::time::timeout(FRAME_TIMEOUT, write)
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "the client did not take the answer"))?
}

/// `InstallUpdate`: the caller admitted the client again under the core lock (the console
/// session may have changed since it connected) and took the installer and the file reader
/// there too; this installs on a blocking thread. The core lock is never held while the
/// file is read or setup is started, and the reader is built before any impersonation, so
/// the probe and the reader stay in that order.
async fn install_update(
    updates: Option<Arc<crate::update_install::UpdateInstaller>>,
    who: Admitted,
    reader: Box<dyn ClientFileReader>,
    installer: String,
    signature: String,
) -> PipeResponse {
    let Some(updates) = updates else {
        tracing::warn!(pid = who.pid, session = who.session, "refused InstallUpdate: updates are not available (the machine home is not secured)");
        return error(error_codes::SERVICE_UNAVAILABLE, "the service cannot install updates: the machine home is not secured");
    };
    match tokio::task::spawn_blocking(move || updates.install(who, &installer, &signature, reader)).await {
        Ok(response) => response,
        Err(e) => {
            tracing::error!(pid = who.pid, session = who.session, error = %e, "the update install thread failed");
            error(error_codes::INTERNAL, "the update install thread failed")
        }
    }
}

/// Reads exactly `buf` from `pipe` before `deadline`. A read that would finish later is a
/// `TimedOut` error; the caller closes the connection.
async fn read_before(pipe: &mut NamedPipeServer, buf: &mut [u8], deadline: tokio::time::Instant) -> io::Result<()> {
    let left = deadline.saturating_duration_since(tokio::time::Instant::now());
    match tokio::time::timeout(left, pipe.read_exact(buf)).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => Err(e),
        Err(_) => Err(io::Error::new(io::ErrorKind::TimedOut, "the pipe frame did not finish within its bound")),
    }
}

/// Logs a frame read that ended before the frame did. A timeout is a rejection and names the
/// client; a broken pipe is the client leaving, which the read loop already handles.
fn log_frame_read(refusals: &RefusalLog, who: &Admitted, e: &io::Error) {
    if e.kind() == io::ErrorKind::TimedOut {
        refusals.warn(Some(who.pid), Some(who.session), "its frame did not finish in time; closing");
    }
}

/// Admits one client, then reads requests from it until it disconnects. The first message must
/// be `Hello`. `heartbeats` is the shared clock a heartbeat stamps on arrival, off the core
/// lock. `permits` caps the connections served at once (#629); the permit is held until this
/// returns, and a client that cannot get one is refused after it is admitted, so the log line
/// carries its pid and session like every other rejection. `refusals` rate-limits the log
/// lines of every rejection, shared by every connection of this server.
///
/// Admission is checked again for every frame, and for every request that acts on something once
/// more under the core lock that acts on it: a client admitted at connect time — in the console
/// session, and, while the service has launched a daemon, being that daemon — must still
/// pass when it asks. A refused request gets `unauthorized` and the connection closes.
pub async fn handle_client(
    mut pipe: NamedPipeServer,
    core: Arc<Mutex<Core>>,
    peer: Box<dyn PeerProbe>,
    heartbeats: Arc<std::sync::Mutex<HeartbeatClock>>,
    permits: Arc<Semaphore>,
    refusals: Arc<RefusalLog>,
) {
    // A daemon that quit and exited is reaped before admission (#949): its dead pid must
    // not make the pipe refuse the tray, which connects precisely to ask for a fresh start.
    let (launched, after_a_quit) = {
        let mut guard = core.lock().await;
        guard.daemon.reap_exited_quitting_daemon();
        (guard.daemon.daemon_pid(), guard.daemon.quit_and_gone())
    };
    let who = match admit(peer.as_ref(), launched) {
        Ok(who) => who,
        Err(rejected) => {
            refusals.warn(rejected.pid, rejected.session, &rejected.reason);
            let _ = write_response(&mut pipe, &error(error_codes::UNAUTHORIZED, rejected.reason)).await;
            return;
        }
    };
    // The cap is checked after admission so the refusal names the client, and the permit is
    // held for the whole connection (#629).
    // The daemon this service launched is served beyond the cap: other clients that hold every
    // slot must not keep its heartbeats out, or it would be ended as hung.
    let _permit = match permits.try_acquire() {
        Ok(permit) => Some(permit),
        Err(_) if launched == Some(who.pid) => None,
        Err(_) => {
            let reason = format!("the pipe server is at its client limit ({MAX_CLIENTS})");
            refusals.warn(Some(who.pid), Some(who.session), &reason);
            let _ = write_response(&mut pipe, &error(error_codes::SERVICE_UNAVAILABLE, reason)).await;
            return;
        }
    };
    tracing::debug!(pid = who.pid, session = who.session, "admitted a pipe client");
    let connected = tokio::time::Instant::now();
    let mut greeted = false;
    let mut logged_foreign_beat = false;
    loop {
        // Wait for a frame to start. The first frame has one bound from connect to its
        // last byte; later frames may wait up to IDLE_TIMEOUT for their first byte.
        let wait = if greeted {
            IDLE_TIMEOUT
        } else {
            FIRST_FRAME_TIMEOUT.saturating_sub(connected.elapsed())
        };
        let mut prefix = [0u8; 4];
        match tokio::time::timeout(wait, pipe.read_exact(&mut prefix[..1])).await {
            Ok(Ok(_)) => {}
            Ok(Err(_)) => return,
            Err(_) => {
                refusals.warn(Some(who.pid), Some(who.session), "no frame came in time; closing");
                return;
            }
        }
        // The rest of this frame: from its first byte to its last.
        let deadline = if greeted {
            tokio::time::Instant::now() + FRAME_TIMEOUT
        } else {
            connected + FIRST_FRAME_TIMEOUT
        };
        if let Err(e) = read_before(&mut pipe, &mut prefix[1..], deadline).await {
            log_frame_read(&refusals, &who, &e);
            return;
        }
        let len = match decode_len(prefix) {
            Ok(len) => len as usize,
            Err(e) => {
                refusals.warn(Some(who.pid), Some(who.session), "bad frame; closing");
                let _ = write_response(&mut pipe, &error(error_codes::VALIDATION, e.to_string())).await;
                return;
            }
        };
        let mut body = vec![0u8; len];
        if len > 0 {
            if let Err(e) = read_before(&mut pipe, &mut body, deadline).await {
                log_frame_read(&refusals, &who, &e);
                return;
            }
        }
        let request = decode_body::<PipeRequest>(&body);
        // A client admitted at connect time must still pass whenever it sends something, also
        // with a request nothing acts on, or it could hold its slot for good. The daemon this
        // service launched keeps its heartbeat connection while another user has the console.
        // The launched pid comes from the heartbeat clock, so this never waits for the core
        // lock (#129). `StartDaemon` has its own rule below (#949).
        let launched = heartbeats.lock().unwrap_or_else(|p| p.into_inner()).daemon_pid();
        if launched != Some(who.pid) && !matches!(request, Ok(PipeRequest::StartDaemon)) {
            if let Err(rejected) = admit(peer.as_ref(), launched) {
                refusals.warn(rejected.pid, rejected.session, &format!("no longer admitted; closing: {}", rejected.reason));
                let _ = write_response(&mut pipe, &error(error_codes::UNAUTHORIZED, rejected.reason)).await;
                return;
            }
        }
        if !greeted {
            if !matches!(request, Ok(PipeRequest::Hello { .. })) {
                refusals.warn(Some(who.pid), Some(who.session), "the first message was not Hello; closing");
                let _ = write_response(&mut pipe, &error(error_codes::VALIDATION, "the first message on the pipe must be Hello")).await;
                return;
            }
            greeted = true;
        }
        // After a quit no daemon runs, and the only client with something to ask is the tray, for a
        // fresh start (#949). That stays so for this connection once the daemon runs again.
        let asks_for_a_start = matches!(request, Ok(PipeRequest::Hello { .. } | PipeRequest::StartDaemon) | Err(_));
        if after_a_quit && !asks_for_a_start {
            let reason = "the daemon was quit; only a start is taken";
            refusals.warn(Some(who.pid), Some(who.session), reason);
            let _ = write_response(&mut pipe, &error(error_codes::UNAUTHORIZED, reason)).await;
            return;
        }
        let (response, close) = match request {
            Ok(PipeRequest::InstallUpdate { installer, signature }) => {
                // The check, the reader and the installer are all taken under the one lock
                // that acts; the install itself runs off the lock (a blocking file read must
                // not hold it), and the reader is built before any impersonation starts.
                // Everything that touches the probe happens before the first await: it is
                // not `Sync`.
                let (readmit, reader, updates) = {
                    let guard = core.lock().await;
                    let launched = guard.daemon.daemon_pid();
                    let readmit = admit_install(peer.as_ref(), launched);
                    let reader = peer.file_reader();
                    let updates = guard.updates.clone();
                    (readmit, reader, updates)
                };
                match readmit {
                    Ok(_) => (install_update(updates, who, reader, installer, signature).await, false),
                    Err(rejected) => {
                        refusals.warn(rejected.pid, rejected.session, &format!("refused InstallUpdate: {}", rejected.reason));
                        (error(error_codes::UNAUTHORIZED, rejected.reason), true)
                    }
                }
            }
            Ok(PipeRequest::Heartbeat) => {
                // Stamped on arrival and answered without the core lock: a slow fan write
                // holding it must not delay a heartbeat (#129). Only the launched daemon's
                // pid stamps the clock, so a stale daemon's queued beats after a restart
                // cannot revive it; foreign beats are answered but not counted.
                let outcome = heartbeats.lock().unwrap_or_else(|p| p.into_inner()).stamp(who.pid, Instant::now());
                if outcome == Stamp::Foreign && !logged_foreign_beat {
                    refusals.warn(Some(who.pid), Some(who.session), "ignored a heartbeat: the client is not the launched daemon");
                    logged_foreign_beat = true;
                }
                (PipeResponse::Ok, false)
            }
            Ok(PipeRequest::DaemonQuitting) => {
                // Only the daemon this service launched may say it is quitting (#6). While no
                // daemon runs (the relaunch is held after a session end), every client in the
                // console session is admitted, and one of them saying "it is quitting" would
                // stop the supervision for good.
                // One lock for the check and the act: no tick in between can swap the daemon.
                let mut guard = core.lock().await;
                let launched = guard.daemon.daemon_pid();
                let readmit = admit_daemon(peer.as_ref(), launched, "DaemonQuitting");
                match readmit {
                    Ok(_) => (guard.handle(PipeRequest::DaemonQuitting, Instant::now()), false),
                    Err(rejected) => {
                        refusals.warn(rejected.pid, rejected.session, &format!("refused DaemonQuitting: {}", rejected.reason));
                        (error(error_codes::UNAUTHORIZED, rejected.reason), true)
                    }
                }
            }
            Ok(PipeRequest::StartDaemon) => {
                // #949: the tray asks for a fresh daemon after a quit. Any client already
                // accepted in the console session may ask — the initial admission checked
                // exactly that, and this re-checks the session under the same lock that
                // acts, so a client from another session or user stays refused. It starts
                // something as the signed-in user only through the supervisor's own
                // launched-daemon path, never as the client directs.
                let mut guard = core.lock().await;
                guard.daemon.reap_exited_quitting_daemon();
                match admit(peer.as_ref(), None) {
                    Ok(_) => (guard.handle(PipeRequest::StartDaemon, Instant::now()), false),
                    Err(rejected) => {
                        refusals.warn(rejected.pid, rejected.session, &format!("refused StartDaemon: {}", rejected.reason));
                        (error(error_codes::UNAUTHORIZED, rejected.reason), true)
                    }
                }
            }
            Ok(PipeRequest::EnterSafeStart) | Ok(PipeRequest::LeaveSafeStart) => {
                // #577: only the daemon this service launched may change its own start mode.
                // The same pid check as `DaemonQuitting` (a daemon from another install, or a
                // console client while no daemon runs, must not be able to do it).
                let what = if matches!(request, Ok(PipeRequest::EnterSafeStart)) {
                    "EnterSafeStart"
                } else {
                    "LeaveSafeStart"
                };
                // One lock for the check and the change: the daemon the check admitted is
                // the one the change kills, with no tick in between.
                let mut guard = core.lock().await;
                let launched = guard.daemon.daemon_pid();
                let readmit = admit_daemon(peer.as_ref(), launched, what);
                match readmit {
                    Ok(_) => (guard.handle(request.unwrap(), Instant::now()), false),
                    Err(rejected) => {
                        refusals.warn(rejected.pid, rejected.session, &format!("refused a safe-start mode change: {}", rejected.reason));
                        (error(error_codes::UNAUTHORIZED, rejected.reason), true)
                    }
                }
            }
            Ok(PipeRequest::FanTest { .. }) => {
                // #1173: only the daemon this service launched may drive the fan test over the
                // pipe. `Start` also requires a single-use administrator ticket checked in `Core`.
                let mut guard = core.lock().await;
                let launched = guard.daemon.daemon_pid();
                let readmit = admit_daemon(peer.as_ref(), launched, "FanTest");
                match readmit {
                    Ok(_) => (guard.handle(request.unwrap(), Instant::now()), false),
                    Err(rejected) => {
                        refusals.warn(rejected.pid, rejected.session, &format!("refused FanTest: {}", rejected.reason));
                        (error(error_codes::UNAUTHORIZED, rejected.reason), true)
                    }
                }
            }
            // `Hello` changes nothing; every other ordinary request is checked again under the
            // lock that acts on it.
            Ok(request @ PipeRequest::Hello { .. }) => (core.lock().await.handle(request, Instant::now()), false),
            Ok(request) => {
                let mut guard = core.lock().await;
                let launched = guard.daemon.daemon_pid();
                match admit(peer.as_ref(), launched) {
                    Ok(_) => (guard.handle(request, Instant::now()), false),
                    Err(rejected) => {
                        refusals.warn(rejected.pid, rejected.session, &format!("refused a pipe request: {}", rejected.reason));
                        (error(error_codes::UNAUTHORIZED, rejected.reason), true)
                    }
                }
            }
            // A frame that did not decode is not a request: nothing acts on it, so it is
            // answered as before and the connection stays usable.
            Err(e) => (error(error_codes::VALIDATION, format!("invalid request: {e}")), false),
        };
        if write_response(&mut pipe, &response).await.is_err() {
            return;
        }
        if close {
            return;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::chip::MSI_ALT1_MAP;
    use crate::daemon::DaemonSupervisor;
    use crate::fakes::{FakeChip, FakeProcesses, FakeSpawner, FakeLauncher};
    use crate::fans::FanController;
    use crate::openrgb::OpenRgbSupervisor;
    use canvas_proto::config::FansFile;
    use canvas_proto::fans::{CurvePoint, FanMode, FanProfile, TempSource};
    use canvas_proto::pipe::PROTOCOL_VERSION;
    use canvas_proto::Rgb8;
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use tokio::net::windows::named_pipe::NamedPipeClient;

    /// The console session in every test.
    const CONSOLE: u32 = 1;

    /// A probe whose answers the test chooses. `None` makes that OS read fail.
    #[derive(Clone, Debug)]
    struct FakePeer {
        session: Option<u32>,
        pid: Option<u32>,
        console: u32,
    }

    impl PeerProbe for FakePeer {
        fn client_session_id(&self) -> io::Result<u32> {
            self.session.ok_or_else(|| io::Error::other("no session"))
        }
        fn client_process_id(&self) -> io::Result<u32> {
            self.pid.ok_or_else(|| io::Error::other("no pid"))
        }
        fn console_session_id(&self) -> u32 {
            self.console
        }
    }

    fn peer(session: u32, pid: u32) -> FakePeer {
        FakePeer { session: Some(session), pid: Some(pid), console: CONSOLE }
    }

    /// Every connection gets the same fake probe.
    fn peers(fake: FakePeer) -> PeerFactory {
        Arc::new(move |_: &NamedPipeServer| -> Box<dyn PeerProbe> { Box::new(fake.clone()) })
    }

    /// The current user's SID as a string, for the test DACL below.
    fn current_user_sid() -> String {
        use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
        use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
        let mut token: HANDLE = std::ptr::null_mut();
        // SAFETY: `token` receives the process token; queried and closed below.
        assert_ne!(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }, 0);
        let mut buffer = [0u64; 64];
        let mut returned = 0u32;
        // SAFETY: the buffer is large enough for a TOKEN_USER and its SID.
        let ok = unsafe {
            GetTokenInformation(token, TokenUser, buffer.as_mut_ptr() as *mut c_void, std::mem::size_of_val(&buffer) as u32, &mut returned)
        };
        assert_ne!(ok, 0, "{}", io::Error::last_os_error());
        // SAFETY: `token` was opened above and is closed once.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(token) };
        // SAFETY: the buffer holds a TOKEN_USER whose SID points into the same buffer.
        let sid = unsafe { (*(buffer.as_ptr() as *const TOKEN_USER)).User.Sid };
        let mut text: *mut u16 = std::ptr::null_mut();
        // SAFETY: `sid` is valid; `text` receives a LocalAlloc'd string freed below.
        assert_ne!(unsafe { ConvertSidToStringSidW(sid, &mut text) }, 0);
        let mut len = 0usize;
        // SAFETY: the converted string is NUL-terminated.
        let user = unsafe {
            while *text.add(len) != 0 {
                len += 1;
            }
            String::from_utf16_lossy(std::slice::from_raw_parts(text, len))
        };
        // SAFETY: `text` came from ConvertSidToStringSidW and is freed once.
        unsafe { LocalFree(text as *mut c_void) };
        user
    }

    /// The DACL the test servers use: the production entries plus full control for the user
    /// running the tests, who must be able to create the follow-on instances a test server
    /// needs (production creates them as SYSTEM, which the production ACL already covers).
    fn test_sddl() -> String {
        format!("{PIPE_SDDL}(A;;GA;;;{})", current_user_sid())
    }

    fn create_test_instance(name: &str, first: bool) -> io::Result<NamedPipeServer> {
        create_instance_with_sddl(name, first, &test_sddl())
    }

    async fn serve_test(core: Arc<Mutex<Core>>, name: String, first: NamedPipeServer, peers: PeerFactory) -> io::Result<()> {
        serve_with_sddl(core, name, first, peers, &test_sddl()).await
    }

    fn unique_name(tag: &str) -> String {
        format!(r"\\.\pipe\canvas-rgb-svc-test-{tag}-{}", std::process::id())
    }

    pub(crate) fn test_core(home: PathBuf) -> Core {
        test_core_with_processes(home).0
    }

    /// The core of [`test_core`], with the fakes of its daemon supervisor, so a test can make
    /// that daemon end with its session (#6).
    fn test_core_with_processes(home: PathBuf) -> (Core, FakeProcesses) {
        let chip = FakeChip::new(MSI_ALT1_MAP);
        let chip_box: Box<dyn crate::chip::FanChip> =
            Box::new(crate::chip::Nct6687::detect(chip, MSI_ALT1_MAP).unwrap());
        let mut fans = FanController::new(
            home.clone(),
            Some(chip_box),
            None,
            BTreeMap::new(),
            FansFile::default(),
        );
        fans.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
        fans.startup(Instant::now());
        let openrgb = OpenRgbSupervisor::new(
            PathBuf::from("OpenRGB.exe"),
            6742,
            PathBuf::from("cfg"),
            home,
            Box::new(FakeSpawner(FakeProcesses::new())),
            Box::new(|| Box::new(canvas_adapters::openrgb::OpenRgbAdapter::new("127.0.0.1", 1))),
        );
        let processes = FakeProcesses::new();
        let daemon = DaemonSupervisor::new(
            PathBuf::from("canvas-rgbd.exe"),
            Box::new(FakeLauncher(processes.clone())),
        );
        (Core::new(fans, openrgb, daemon), processes)
    }

    async fn round_trip(client: &mut NamedPipeClient, request: &PipeRequest) -> PipeResponse {
        let frame = encode(request).unwrap();
        client.write_all(&frame).await.unwrap();
        client.flush().await.unwrap();
        read_response(client).await
    }

    /// Reads one response. A regression that leaves the server silent fails after 10 s instead of hanging.
    async fn read_response(client: &mut NamedPipeClient) -> PipeResponse {
        tokio::time::timeout(Duration::from_secs(10), async {
            let mut prefix = [0u8; 4];
            client.read_exact(&mut prefix).await.unwrap();
            let mut body = vec![0u8; decode_len(prefix).unwrap() as usize];
            client.read_exact(&mut body).await.unwrap();
            decode_body(&body).unwrap()
        })
        .await
        .expect("no response from the pipe server within 10 s")
    }

    /// True when the server has closed its end (EOF or a broken pipe). A 5 s timeout counts as open.
    async fn closed(client: &mut NamedPipeClient) -> bool {
        let mut byte = [0u8; 1];
        match tokio::time::timeout(Duration::from_secs(5), client.read(&mut byte)).await {
            Ok(Ok(0)) | Ok(Err(_)) => true,
            Ok(Ok(_)) | Err(_) => false,
        }
    }

    /// True when the server closes `client` before `guard`. The guard is a hang guard, far above
    /// every production bound: the verdict is "the server closed it", never "it took this long".
    /// The clock is real because tokio's paused clock is process-wide, and a paused test beside
    /// any other test in this binary freezes theirs too.
    async fn closed_within(client: &mut NamedPipeClient, guard: Duration) -> bool {
        let mut byte = [0u8; 1];
        match tokio::time::timeout(guard, client.read(&mut byte)).await {
            Ok(Ok(0)) | Ok(Err(_)) => true,
            Ok(Ok(_)) | Err(_) => false,
        }
    }

    /// Opens a client on the pipe, retrying while the server is still coming up.
    async fn connect(name: &str) -> NamedPipeClient {
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            match tokio::net::windows::named_pipe::ClientOptions::new().open(name) {
                Ok(client) => return client,
                Err(e) => {
                    assert!(Instant::now() < end, "could not connect to {name} within 10 s: {e}");
                    tokio::time::sleep(Duration::from_millis(10)).await
                }
            }
        }
    }

    /// Sends `Hello` as the first message and checks that it is answered with a `Hello`.
    async fn greet(client: &mut NamedPipeClient) {
        let hello = PipeRequest::Hello { protocol: PROTOCOL_VERSION, daemon_pid: 1 };
        let response = round_trip(client, &hello).await;
        assert!(matches!(response, PipeResponse::Hello { .. }), "{response:?}");
    }

    // ---- admission rule (no pipe) ----

    #[test]
    fn a_client_in_another_session_is_rejected() {
        let err = admit(&peer(CONSOLE + 1, 500), None).unwrap_err();
        assert_eq!(err.session, Some(CONSOLE + 1));
        assert_eq!(err.pid, Some(500));
        assert!(err.reason.contains("is not the console session"), "{}", err.reason);
    }

    #[test]
    fn a_client_that_is_not_the_launched_daemon_is_rejected() {
        let err = admit(&peer(CONSOLE, 500), Some(400)).unwrap_err();
        assert_eq!(err.pid, Some(500));
        assert_eq!(err.session, Some(CONSOLE));
        assert!(err.reason.contains("is not the launched daemon pid 400"), "{}", err.reason);
    }

    #[test]
    fn the_launched_daemon_in_the_console_session_is_admitted() {
        let who = admit(&peer(CONSOLE, 400), Some(400)).unwrap();
        assert_eq!(who, Admitted { pid: 400, session: CONSOLE });
    }

    #[test]
    fn any_console_client_is_admitted_when_no_daemon_was_launched() {
        assert!(admit(&peer(CONSOLE, 999), None).is_ok());
    }

    #[test]
    fn an_unreadable_client_is_rejected_and_says_what_was_unreadable() {
        let no_session = FakePeer { session: None, pid: Some(5), console: CONSOLE };
        let err = admit(&no_session, None).unwrap_err();
        assert!(err.reason.contains("cannot read the client session"), "{}", err.reason);
        let no_pid = FakePeer { session: Some(CONSOLE), pid: None, console: CONSOLE };
        let err = admit(&no_pid, None).unwrap_err();
        assert!(err.reason.contains("cannot read the client process"), "{}", err.reason);
        assert_eq!(err.session, Some(CONSOLE));
    }

    #[test]
    fn no_console_session_rejects_every_client() {
        let nobody = FakePeer { session: Some(1), pid: Some(7), console: u32::MAX };
        assert!(admit(&nobody, None).is_err());
    }

    // ---- over a real pipe, with fake OS answers ----

    #[tokio::test(flavor = "multi_thread")]
    async fn the_pipe_round_trips_every_operation() {
        let dir = tempfile::tempdir().unwrap();
        let name = unique_name("every-op");
        let first = create_test_instance(&name, true).unwrap();
        let (mut core, _processes) = test_core_with_processes(dir.path().to_path_buf());
        // The service launched a daemon: only that daemon may say it is quitting.
        core.daemon.start(Instant::now());
        let daemon = core
            .daemon
            .daemon_pid()
            .expect("the launched daemon has a pid");
        let core = Arc::new(Mutex::new(core));
        tokio::spawn(serve_test(
            Arc::clone(&core),
            name.clone(),
            first,
            peers(peer(CONSOLE, daemon)),
        ));

        let mut client = connect(&name).await;
        let curve = FanMode::Curve {
            source: TempSource::Cpu,
            points: vec![CurvePoint { temp_c: 30.0, percent: 40 }, CurvePoint { temp_c: 70.0, percent: 100 }],
        };
        let requests = vec![
            PipeRequest::Hello { protocol: PROTOCOL_VERSION, daemon_pid: 1 },
            PipeRequest::Heartbeat,
            PipeRequest::FanStatus,
            PipeRequest::SetHeaderMode { header: "sys_fan1".into(), mode: FanMode::Fixed { percent: 45 } },
            PipeRequest::SetHeaderMode { header: "sys_fan1".into(), mode: curve.clone() },
            PipeRequest::PutProfile {
                profile: FanProfile { rev: 0, name: "Quiet".into(), headers: BTreeMap::from([("sys_fan2".into(), curve)]) },
            },
            PipeRequest::SetProfile { name: "Quiet".into() },
            PipeRequest::PutFanConfig { config: FansFile::default() },
            PipeRequest::OpenRgbState,
            PipeRequest::RestartOpenRgb,
            PipeRequest::SetBootColor { color: Rgb8::new(1, 2, 3) },
            PipeRequest::FailSensor { source: TempSource::Gpu, failed: true },
            PipeRequest::FailSensor { source: TempSource::Gpu, failed: false },
            PipeRequest::DaemonQuitting,
        ];
        let mut responses = Vec::new();
        for request in &requests {
            responses.push(round_trip(&mut client, request).await);
        }
        assert!(matches!(responses[0], PipeResponse::Hello { protocol: 1, .. }));
        assert_eq!(responses[1], PipeResponse::Ok);
        assert!(matches!(responses[2], PipeResponse::FanStatus { .. }));
        assert_eq!(responses[3], PipeResponse::Ok);
        assert_eq!(responses[4], PipeResponse::Ok);
        assert_eq!(responses[5], PipeResponse::Ok);
        assert_eq!(responses[6], PipeResponse::Ok);
        assert_eq!(responses[7], PipeResponse::Ok);
        assert!(matches!(responses[8], PipeResponse::OpenRgb { port: 6742, .. }));
        assert_eq!(responses[9], PipeResponse::Ok);
        assert_eq!(responses[10], PipeResponse::Ok);
        assert_eq!(responses[11], PipeResponse::Ok);
        assert_eq!(responses[12], PipeResponse::Ok);
        assert_eq!(responses[13], PipeResponse::Ok);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn validation_failures_come_back_as_validation_errors() {
        let dir = tempfile::tempdir().unwrap();
        let name = unique_name("validation");
        let first = create_test_instance(&name, true).unwrap();
        let core = Arc::new(Mutex::new(test_core(dir.path().to_path_buf())));
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), first, peers(peer(CONSOLE, 77))));
        let mut client = connect(&name).await;
        greet(&mut client).await;

        // Below the 20 % default floor.
        let below = round_trip(
            &mut client,
            &PipeRequest::SetHeaderMode { header: "sys_fan1".into(), mode: FanMode::Fixed { percent: 19 } },
        )
        .await;
        assert!(matches!(&below, PipeResponse::Error { code, .. } if code == "validation"), "{below:?}");

        // CPU_FAN below 30 %.
        let cpu = round_trip(
            &mut client,
            &PipeRequest::SetHeaderMode { header: "cpu_fan".into(), mode: FanMode::Fixed { percent: 29 } },
        )
        .await;
        assert!(matches!(&cpu, PipeResponse::Error { code, .. } if code == "validation"), "{cpu:?}");

        // A one-point curve.
        let one = round_trip(
            &mut client,
            &PipeRequest::SetHeaderMode {
                header: "sys_fan1".into(),
                mode: FanMode::Curve { source: TempSource::Cpu, points: vec![CurvePoint { temp_c: 30.0, percent: 50 }] },
            },
        )
        .await;
        assert!(matches!(&one, PipeResponse::Error { code, .. } if code == "validation"), "{one:?}");

        // Unknown profile is not_found, not validation.
        let missing = round_trip(&mut client, &PipeRequest::SetProfile { name: "Nope".into() }).await;
        assert!(matches!(&missing, PipeResponse::Error { code, .. } if code == "not_found"), "{missing:?}");

        // The tach-only header cannot take a mode.
        let tach = round_trip(
            &mut client,
            &PipeRequest::SetHeaderMode { header: "pump_fan2".into(), mode: FanMode::Fixed { percent: 50 } },
        )
        .await;
        assert!(matches!(&tach, PipeResponse::Error { code, .. } if code == "validation"), "{tach:?}");

        // Nothing was written: the status shows no manual headers.
        let status = round_trip(&mut client, &PipeRequest::FanStatus).await;
        let PipeResponse::FanStatus { status } = status else { panic!("not a status") };
        assert!(status.headers.iter().all(|h| h.on_bios));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_second_squatter_on_the_name_fails_loudly() {
        let name = unique_name("squatter");
        let _first = create_test_instance(&name, true).unwrap();
        let err = create_test_instance(&name, true).err();
        assert!(err.is_some(), "a second first-instance must fail");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_oversized_frame_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let name = unique_name("oversize");
        let first = create_test_instance(&name, true).unwrap();
        let core = Arc::new(Mutex::new(test_core(dir.path().to_path_buf())));
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), first, peers(peer(CONSOLE, 77))));
        let mut client = connect(&name).await;
        greet(&mut client).await;
        let huge = (canvas_proto::pipe::MAX_FRAME + 1).to_le_bytes();
        client.write_all(&huge).await.unwrap();
        let response = read_response(&mut client).await;
        assert!(matches!(response, PipeResponse::Error { ref code, .. } if code == "validation"), "{response:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn invalid_json_gets_an_error_and_the_pipe_keeps_working() {
        let dir = tempfile::tempdir().unwrap();
        let name = unique_name("badjson");
        let first = create_test_instance(&name, true).unwrap();
        let core = Arc::new(Mutex::new(test_core(dir.path().to_path_buf())));
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), first, peers(peer(CONSOLE, 77))));
        let mut client = connect(&name).await;
        greet(&mut client).await;
        let junk = b"{not json";
        let mut frame = (junk.len() as u32).to_le_bytes().to_vec();
        frame.extend_from_slice(junk);
        client.write_all(&frame).await.unwrap();
        let response = read_response(&mut client).await;
        assert!(matches!(response, PipeResponse::Error { ref code, .. } if code == "validation"));
        // The connection stays usable after a bad body.
        let ok = round_trip(&mut client, &PipeRequest::Heartbeat).await;
        assert_eq!(ok, PipeResponse::Ok);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_wrong_session_client_gets_unauthorized_and_the_pipe_closes() {
        let dir = tempfile::tempdir().unwrap();
        let name = unique_name("wrong-session");
        let first = create_test_instance(&name, true).unwrap();
        let core = Arc::new(Mutex::new(test_core(dir.path().to_path_buf())));
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), first, peers(peer(CONSOLE + 1, 77))));
        let mut client = connect(&name).await;
        let response = read_response(&mut client).await;
        assert!(matches!(&response, PipeResponse::Error { code, .. } if code == error_codes::UNAUTHORIZED), "{response:?}");
        assert!(closed(&mut client).await, "the pipe closes after the rejection");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_wrong_pid_client_gets_unauthorized_when_a_daemon_was_launched() {
        let dir = tempfile::tempdir().unwrap();
        let name = unique_name("wrong-pid");
        let first = create_test_instance(&name, true).unwrap();
        let mut core = test_core(dir.path().to_path_buf());
        core.daemon.start(Instant::now());
        let daemon = core.daemon.daemon_pid().expect("the launched daemon has a pid");
        let core = Arc::new(Mutex::new(core));
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), first, peers(peer(CONSOLE, daemon + 1))));
        let mut client = connect(&name).await;
        let response = read_response(&mut client).await;
        assert!(matches!(&response, PipeResponse::Error { code, .. } if code == error_codes::UNAUTHORIZED), "{response:?}");
        assert!(closed(&mut client).await, "the pipe closes after the rejection");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_launched_daemon_is_admitted_and_its_hello_is_answered() {
        let dir = tempfile::tempdir().unwrap();
        let name = unique_name("daemon-ok");
        let first = create_test_instance(&name, true).unwrap();
        let mut core = test_core(dir.path().to_path_buf());
        core.daemon.start(Instant::now());
        let daemon = core.daemon.daemon_pid().expect("the launched daemon has a pid");
        let core = Arc::new(Mutex::new(core));
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), first, peers(peer(CONSOLE, daemon))));
        let mut client = connect(&name).await;
        let response = round_trip(&mut client, &PipeRequest::Hello { protocol: PROTOCOL_VERSION, daemon_pid: 1 }).await;
        assert!(matches!(response, PipeResponse::Hello { .. }), "{response:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_first_message_must_be_hello_or_the_pipe_closes() {
        let dir = tempfile::tempdir().unwrap();
        let name = unique_name("hello-first");
        let first = create_test_instance(&name, true).unwrap();
        let core = Arc::new(Mutex::new(test_core(dir.path().to_path_buf())));
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), first, peers(peer(CONSOLE, 77))));
        let mut client = connect(&name).await;
        let response = round_trip(
            &mut client,
            &PipeRequest::SetHeaderMode { header: "sys_fan1".into(), mode: FanMode::Fixed { percent: 45 } },
        )
        .await;
        assert!(matches!(&response, PipeResponse::Error { code, .. } if code == "validation"), "{response:?}");
        assert!(closed(&mut client).await, "the pipe closes when the first message is not Hello");
    }

    // ---- #629: a client that never finishes a frame, or too many clients ----

    /// The test's own hang guard, far above every production bound, so the verdict is "the
    /// server closed it" and never "the machine was slow".
    const GUARD: Duration = Duration::from_secs(60);

    /// #629: a client that connects and sends nothing must be closed, or it holds a pipe
    /// instance forever and the daemon, CLI and tray get "pipe busy".
    #[tokio::test(flavor = "multi_thread")]
    async fn a_client_that_sends_nothing_is_closed_at_the_first_frame_bound() {
        let dir = tempfile::tempdir().unwrap();
        let name = unique_name("idle-first");
        let first = create_test_instance(&name, true).unwrap();
        let core = Arc::new(Mutex::new(test_core(dir.path().to_path_buf())));
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), first, peers(peer(CONSOLE, 77))));
        let mut client = connect(&name).await;
        assert!(
            closed_within(&mut client, GUARD).await,
            "a client that sent nothing stayed connected past the first-frame bound"
        );
    }

    /// #629: a client that sends half a frame must be closed too.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_half_frame_is_closed_at_the_frame_bound() {
        let dir = tempfile::tempdir().unwrap();
        let name = unique_name("half-frame");
        let first = create_test_instance(&name, true).unwrap();
        let core = Arc::new(Mutex::new(test_core(dir.path().to_path_buf())));
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), first, peers(peer(CONSOLE, 77))));
        let mut client = connect(&name).await;
        // Two of the four length bytes: the frame has started and will never finish.
        client.write_all(&[0x40, 0x00]).await.unwrap();
        client.flush().await.unwrap();
        assert!(
            closed_within(&mut client, GUARD).await,
            "a half frame stayed connected past the frame bound"
        );
    }

    /// #629: with every client slot held, one more client is refused (not queued), and a
    /// client that holds a slot is still served.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_client_over_the_cap_is_refused_and_a_served_client_keeps_working() {
        let dir = tempfile::tempdir().unwrap();
        let name = unique_name("client-cap");
        let first = create_test_instance(&name, true).unwrap();
        let core = Arc::new(Mutex::new(test_core(dir.path().to_path_buf())));
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), first, peers(peer(CONSOLE, 77))));

        // Fill every slot with a greeted connection that then sits idle.
        let mut holders = Vec::new();
        for _ in 0..MAX_CLIENTS {
            let mut client = connect(&name).await;
            greet(&mut client).await;
            holders.push(client);
        }

        // One over the cap is refused before it sends anything.
        let mut refused = connect(&name).await;
        let response = read_response(&mut refused).await;
        assert!(
            matches!(&response, PipeResponse::Error { code, message } if code == error_codes::SERVICE_UNAVAILABLE && message.contains("client limit")),
            "{response:?}"
        );

        // A client that holds a slot is still served.
        assert_eq!(round_trip(&mut holders[0], &PipeRequest::Heartbeat).await, PipeResponse::Ok);
    }

    // ---- InstallUpdate over a real pipe, on the update fakes (#43) ----

    /// A probe whose console session the test can move after the client has connected, and whose
    /// file reads come from memory.
    #[derive(Clone)]
    struct UpdatePeer {
        session: u32,
        pid: u32,
        console: Arc<std::sync::atomic::AtomicU32>,
    }

    impl PeerProbe for UpdatePeer {
        fn client_session_id(&self) -> io::Result<u32> {
            Ok(self.session)
        }
        fn client_process_id(&self) -> io::Result<u32> {
            Ok(self.pid)
        }
        fn console_session_id(&self) -> u32 {
            self.console.load(std::sync::atomic::Ordering::SeqCst)
        }
        fn file_reader(&self) -> Box<dyn crate::update_install::ClientFileReader> {
            crate::update_install_tests::FakeReader::of(crate::update_install_tests::PAYLOAD)
        }
    }

    fn install_request() -> PipeRequest {
        PipeRequest::InstallUpdate {
            installer: crate::update_install_tests::SOURCE.into(),
            signature: crate::update_install_tests::SIG_011.into(),
        }
    }

    /// A pipe server whose core can install updates on a rig that has installed version 0.1.0. The
    /// service has launched a daemon, and the client is that daemon.
    async fn update_pipe(tag: &str, session: u32) -> (String, crate::update_install_tests::Rig, Arc<std::sync::atomic::AtomicU32>, tempfile::TempDir) {
        update_pipe_with(tag, session, true, 0).await
    }

    /// As [`update_pipe`], but `launched` says whether the service launched a daemon at all, and
    /// `pid_delta` moves the client's pid away from the daemon's.
    async fn update_pipe_with(
        tag: &str,
        session: u32,
        launched: bool,
        pid_delta: u32,
    ) -> (String, crate::update_install_tests::Rig, Arc<std::sync::atomic::AtomicU32>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let name = unique_name(tag);
        let first = create_test_instance(&name, true).unwrap();
        let rig = crate::update_install_tests::rig("0.1.0");
        let mut core = test_core(dir.path().to_path_buf());
        core.updates = Some(Arc::clone(&rig.installer));
        let pid = if launched {
            core.daemon.start(Instant::now());
            core.daemon.daemon_pid().expect("the launched daemon has a pid") + pid_delta
        } else {
            77
        };
        let console = Arc::new(std::sync::atomic::AtomicU32::new(CONSOLE));
        let factory_peer = UpdatePeer { session, pid, console: Arc::clone(&console) };
        let peers: PeerFactory = Arc::new(move |_: &NamedPipeServer| -> Box<dyn PeerProbe> { Box::new(factory_peer.clone()) });
        tokio::spawn(serve_test(Arc::new(Mutex::new(core)), name.clone(), first, peers));
        (name, rig, console, dir)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn install_update_is_refused_when_the_service_launched_no_daemon() {
        // Any console-user process is admitted for the other operations when no daemon is running.
        // InstallUpdate skips the daemon's token and port checks, so it is not.
        let (name, rig, _console, _dir) = update_pipe_with("install-no-daemon", CONSOLE, false, 0).await;
        let mut client = connect(&name).await;
        greet(&mut client).await;
        assert_eq!(round_trip(&mut client, &PipeRequest::Heartbeat).await, PipeResponse::Ok, "other operations are admitted as before");
        let response = round_trip(&mut client, &install_request()).await;
        assert!(matches!(&response, PipeResponse::Error { code, message } if code == error_codes::UNAUTHORIZED && message.contains("none is running")), "{response:?}");
        assert_eq!(rig.launches(), 0);
        assert!(rig.staged_files().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn install_update_is_refused_from_a_pid_that_is_not_the_launched_daemon() {
        // The pid check at connect time is skipped by the fake factory, so build a client whose pid
        // differs from the daemon's only at request time: connect as the daemon, then change pid.
        let (name, rig, _console, _dir) = update_pipe_with("install-wrong-pid", CONSOLE, true, 1).await;
        let mut client = connect(&name).await;
        // The wrong pid is already refused at connect time with the daemon check.
        let response = read_response(&mut client).await;
        assert!(matches!(&response, PipeResponse::Error { code, .. } if code == error_codes::UNAUTHORIZED), "{response:?}");
        assert_eq!(rig.launches(), 0);
    }

    #[test]
    fn admit_install_needs_the_launched_daemon_and_logs_nothing_it_does_not_return() {
        let none = admit_install(&peer(CONSOLE, 77), None).unwrap_err();
        assert_eq!((none.pid, none.session), (Some(77), Some(CONSOLE)), "the refusal carries pid and session for the log");
        assert!(none.reason.contains("none is running"), "{}", none.reason);
        let wrong = admit_install(&peer(CONSOLE, 77), Some(78)).unwrap_err();
        assert!(wrong.reason.contains("launched daemon"), "{}", wrong.reason);
        assert_eq!(admit_install(&peer(CONSOLE, 78), Some(78)).unwrap(), Admitted { pid: 78, session: CONSOLE });
        assert!(admit_install(&peer(CONSOLE + 1, 78), Some(78)).is_err(), "the console rule still applies");
    }

    // ---- DaemonQuitting over a real pipe (#6) ----

    /// The exit code that says the daemon ended with its session (#6).
    const SESSION_END_CODE: i32 = 0xC000_026Bu32 as i32;

    /// While no daemon runs (the relaunch is held after a session end), every client in the
    /// console session is admitted. Such a client must not be able to say the daemon is
    /// quitting: that would stop the supervision for good (#6).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_daemon_quitting_from_another_client_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (mut core, processes) = test_core_with_processes(dir.path().to_path_buf());
        core.daemon.start(Instant::now());
        // The daemon ends with its session: the relaunch is held, so no daemon is running.
        processes.exit_last_with(SESSION_END_CODE);
        core.daemon.tick(Instant::now());
        assert_eq!(
            core.daemon.daemon_pid(),
            None,
            "the daemon is gone and the relaunch is held"
        );
        let core = Arc::new(Mutex::new(core));
        let name = unique_name("quit-refused");
        let first = create_test_instance(&name, true).unwrap();
        tokio::spawn(serve_test(
            Arc::clone(&core),
            name.clone(),
            first,
            peers(peer(CONSOLE, 77)),
        ));
        let mut client = connect(&name).await;
        greet(&mut client).await;
        let response = round_trip(&mut client, &PipeRequest::DaemonQuitting).await;
        assert!(
            matches!(&response, PipeResponse::Error { code, .. } if code == error_codes::UNAUTHORIZED),
            "{response:?}"
        );
        // The supervision did not stop: after the hold the daemon starts again.
        core.lock()
            .await
            .daemon
            .tick(Instant::now() + Duration::from_secs(61));
        assert!(
            core.lock().await.daemon.daemon_pid().is_some(),
            "the supervision stopped for good"
        );
    }

    /// The daemon this service launched may say it is quitting: the service does not restart it.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_launched_daemon_may_say_it_is_quitting() {
        let dir = tempfile::tempdir().unwrap();
        let (mut core, processes) = test_core_with_processes(dir.path().to_path_buf());
        core.daemon.start(Instant::now());
        let daemon = core
            .daemon
            .daemon_pid()
            .expect("the launched daemon has a pid");
        let core = Arc::new(Mutex::new(core));
        let name = unique_name("quit-ok");
        let first = create_test_instance(&name, true).unwrap();
        tokio::spawn(serve_test(
            Arc::clone(&core),
            name.clone(),
            first,
            peers(peer(CONSOLE, daemon)),
        ));
        let mut client = connect(&name).await;
        greet(&mut client).await;
        let response = round_trip(&mut client, &PipeRequest::DaemonQuitting).await;
        assert_eq!(response, PipeResponse::Ok, "{response:?}");
        // The daemon that quit is not started again.
        processes.exit_last();
        core.lock()
            .await
            .daemon
            .tick(Instant::now() + Duration::from_secs(1));
        assert_eq!(
            processes.spawns().len(),
            1,
            "the daemon that quit was started again"
        );
    }

    // ---- StartDaemon over a real pipe (#949) ----

    /// After a quit and exit, a console-session client (the tray, reopened) is admitted —
    /// the dead daemon is reaped at admission, no tick needed — and its ask starts a fresh
    /// daemon. Asking again while it runs starts nothing more.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_console_client_may_ask_for_the_daemon_after_a_quit() {
        let dir = tempfile::tempdir().unwrap();
        let (mut core, processes) = test_core_with_processes(dir.path().to_path_buf());
        core.daemon.start(Instant::now());
        core.daemon.on_quitting();
        processes.exit_last();
        // No tick: the stale child is still there when the tray connects.
        let core = Arc::new(Mutex::new(core));
        let name = unique_name("start-after-quit");
        let first = create_test_instance(&name, true).unwrap();
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), first, peers(peer(CONSOLE, 77))));
        // Until then the pipe takes nothing else, as when the daemon that quit was still named.
        for request in [PipeRequest::FanStatus, PipeRequest::Heartbeat] {
            let mut other = connect(&name).await;
            greet(&mut other).await;
            let response = round_trip(&mut other, &request).await;
            assert!(
                matches!(&response, PipeResponse::Error { code, .. } if code == error_codes::UNAUTHORIZED),
                "{response:?}"
            );
            assert!(closed(&mut other).await, "a refused client keeps its slot");
        }
        let mut client = connect(&name).await;
        greet(&mut client).await;
        let response = round_trip(&mut client, &PipeRequest::StartDaemon).await;
        assert_eq!(response, PipeResponse::Ok, "{response:?}");
        assert_eq!(processes.spawns().len(), 2, "the ask did not start a daemon");
        assert!(core.lock().await.daemon.daemon_pid().is_some(), "no daemon is running after the ask");
        let response = round_trip(&mut client, &PipeRequest::StartDaemon).await;
        assert_eq!(response, PipeResponse::Ok, "{response:?}");
        assert_eq!(processes.spawns().len(), 2, "asking while running started a second daemon");
        // The start opens nothing else to this connection.
        let response = round_trip(&mut client, &PipeRequest::FanStatus).await;
        assert!(
            matches!(&response, PipeResponse::Error { code, .. } if code == error_codes::UNAUTHORIZED),
            "{response:?}"
        );
        assert!(closed(&mut client).await, "a daemon runs, and this client is not it");
    }

    /// A client outside the console session never gets admitted, so it cannot ask (#949):
    /// another user's session cannot start a daemon as the signed-in user.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_ask_from_another_session_is_refused_at_admission() {
        let dir = tempfile::tempdir().unwrap();
        let (mut core, processes) = test_core_with_processes(dir.path().to_path_buf());
        core.daemon.start(Instant::now());
        core.daemon.on_quitting();
        processes.exit_last();
        let core = Arc::new(Mutex::new(core));
        let name = unique_name("start-wrong-session");
        let first = create_test_instance(&name, true).unwrap();
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), first, peers(peer(CONSOLE + 1, 77))));
        let mut client = connect(&name).await;
        let response = read_response(&mut client).await;
        assert!(
            matches!(&response, PipeResponse::Error { code, .. } if code == error_codes::UNAUTHORIZED),
            "{response:?}"
        );
        assert_eq!(processes.spawns().len(), 1, "the refused client started a daemon");
    }

    // ---- safe-start mode changes over a real pipe (#577 section 6) ----

    /// While no daemon runs, any console client is admitted for ordinary requests. It must not
    /// be able to change the start mode: that would flip the fans of a daemon that is starting.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_safe_start_mode_change_from_another_client_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (mut core, processes) = test_core_with_processes(dir.path().to_path_buf());
        core.daemon.start(Instant::now());
        processes.exit_last_with(SESSION_END_CODE);
        core.daemon.tick(Instant::now());
        assert_eq!(core.daemon.daemon_pid(), None, "the relaunch is held after the session end");
        let core = Arc::new(Mutex::new(core));
        let name = unique_name("safe-refused");
        let first = create_test_instance(&name, true).unwrap();
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), first, peers(peer(CONSOLE, 77))));
        let mut client = connect(&name).await;
        greet(&mut client).await;
        let response = round_trip(&mut client, &PipeRequest::LeaveSafeStart).await;
        assert!(
            matches!(&response, PipeResponse::Error { code, .. } if code == error_codes::UNAUTHORIZED),
            "{response:?}"
        );
        assert_eq!(core.lock().await.daemon.start_decision().0, canvas_proto::api::SafeStartMode::Normal);
    }

    /// The launched daemon may leave safe start. The service kills it on purpose and relaunches
    /// it; no `DaemonQuitting` is sent, so the relaunch cannot be blocked by the quitting flag.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_launched_daemon_may_leave_safe_start_and_is_relaunched() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_path_buf();
        let (mut core, processes) = test_core_with_processes(home.clone());
        let state = crate::safe_start::Persisted {
            unclean_streak: 2,
            mode: canvas_proto::api::SafeStartMode::Safe,
            reason: Some(canvas_proto::api::SafeStartReason::CrashLoop),
            since: Some("t0".into()),
            ..Default::default()
        };
        crate::safe_start::save(&home, &state).unwrap();
        core.daemon.set_book(crate::safe_start::Book::open(&home, crate::safe_start::load(&home, |_| true), |_| true));
        core.daemon.start(Instant::now());
        let daemon = core.daemon.daemon_pid().unwrap();
        let core = Arc::new(Mutex::new(core));
        let name = unique_name("safe-leave");
        let first = create_test_instance(&name, true).unwrap();
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), first, peers(peer(CONSOLE, daemon))));
        let mut client = connect(&name).await;
        greet(&mut client).await;
        assert_eq!(round_trip(&mut client, &PipeRequest::LeaveSafeStart).await, PipeResponse::Ok);

        let guard = core.lock().await;
        assert_eq!(processes.spawns().len(), 2, "the daemon was relaunched once");
        assert_eq!(guard.daemon.start_decision().0, canvas_proto::api::SafeStartMode::Normal);
        let saved = crate::safe_start::load(&home, |_| true).persisted;
        assert_eq!(saved.unclean_streak, 0, "a leave resets the streak");
        assert_eq!(saved.mode, canvas_proto::api::SafeStartMode::Normal);
        drop(guard);

        // The new daemon is supervised normally: a crash relaunches it (no quitting block).
        processes.exit_last();
        core.lock().await.daemon.tick(Instant::now() + Duration::from_secs(1));
        assert_eq!(processes.spawns().len(), 3, "the relaunch was blocked by DaemonQuitting");
    }

    /// "Start in safe start" from Help & About arrives as `EnterSafeStart`: the same planned
    /// relaunch, but the persisted choice is `UserChose` and the streak is kept.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_launched_daemon_may_enter_safe_start_and_is_relaunched() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_path_buf();
        let (mut core, processes) = test_core_with_processes(home.clone());
        let state = crate::safe_start::Persisted {
            unclean_streak: 2,
            mode: canvas_proto::api::SafeStartMode::Normal,
            reason: None,
            since: None,
            ..Default::default()
        };
        crate::safe_start::save(&home, &state).unwrap();
        core.daemon.set_book(crate::safe_start::Book::open(&home, crate::safe_start::load(&home, |_| true), |_| true));
        core.daemon.start(Instant::now());
        let daemon = core.daemon.daemon_pid().unwrap();
        let core = Arc::new(Mutex::new(core));
        let name = unique_name("safe-enter");
        let first = create_test_instance(&name, true).unwrap();
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), first, peers(peer(CONSOLE, daemon))));
        let mut client = connect(&name).await;
        greet(&mut client).await;
        assert_eq!(round_trip(&mut client, &PipeRequest::EnterSafeStart).await, PipeResponse::Ok);

        let guard = core.lock().await;
        assert_eq!(processes.spawns().len(), 2, "the daemon was relaunched once");
        assert_eq!(guard.daemon.start_decision().0, canvas_proto::api::SafeStartMode::Safe);
        let saved = crate::safe_start::load(&home, |_| true).persisted;
        assert_eq!(saved.unclean_streak, 2, "an enter keeps the streak");
        assert_eq!(saved.reason, Some(canvas_proto::api::SafeStartReason::UserChose));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_non_daemon_client_cannot_send_fan_test() {
        let dir = tempfile::tempdir().unwrap();
        let (mut core, processes) = test_core_with_processes(dir.path().to_path_buf());
        core.daemon.start(Instant::now());
        processes.exit_last_with(SESSION_END_CODE);
        core.daemon.tick(Instant::now());
        assert_eq!(core.daemon.daemon_pid(), None);
        let core = Arc::new(Mutex::new(core));
        let name = unique_name("fan-test-refused");
        let first = create_test_instance(&name, true).unwrap();
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), first, peers(peer(CONSOLE, 77))));
        let mut client = connect(&name).await;
        greet(&mut client).await;
        let response = round_trip(
            &mut client,
            &PipeRequest::FanTest { action: canvas_proto::fans::FanTestAction::Start },
        )
        .await;
        assert!(
            matches!(&response, PipeResponse::Error { code, .. } if code == error_codes::UNAUTHORIZED),
            "{response:?}"
        );
        assert!(!core.lock().await.fans.test_active());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_launched_daemon_without_a_ticket_is_refused_fan_test_start() {
        let dir = tempfile::tempdir().unwrap();
        let (mut core, _processes) = test_core_with_processes(dir.path().to_path_buf());
        core.daemon.start(Instant::now());
        let daemon = core.daemon.daemon_pid().unwrap();
        let core = Arc::new(Mutex::new(core));
        let name = unique_name("fan-test-no-ticket");
        let first = create_test_instance(&name, true).unwrap();
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), first, peers(peer(CONSOLE, daemon))));
        let mut client = connect(&name).await;
        greet(&mut client).await;
        let response = round_trip(
            &mut client,
            &PipeRequest::FanTest { action: canvas_proto::fans::FanTestAction::Start },
        )
        .await;
        assert!(
            matches!(&response, PipeResponse::Error { code, .. } if code == error_codes::UNAUTHORIZED),
            "{response:?}"
        );
        assert!(!core.lock().await.fans.test_active());
    }

    #[test]
    fn admit_daemon_needs_the_launched_daemon_and_says_which_request_it_was() {
        let none = admit_daemon(&peer(CONSOLE, 77), None, "DaemonQuitting").unwrap_err();
        assert_eq!(
            (none.pid, none.session),
            (Some(77), Some(CONSOLE)),
            "the refusal carries pid and session for the log"
        );
        assert!(none.reason.contains("none is running"), "{}", none.reason);
        assert!(none.reason.contains("DaemonQuitting"), "{}", none.reason);
        let wrong = admit_daemon(&peer(CONSOLE, 77), Some(78), "DaemonQuitting").unwrap_err();
        assert!(wrong.reason.contains("launched daemon"), "{}", wrong.reason);
        assert_eq!(
            admit_daemon(&peer(CONSOLE, 78), Some(78), "DaemonQuitting").unwrap(),
            Admitted {
                pid: 78,
                session: CONSOLE
            }
        );
        assert!(
            admit_daemon(&peer(CONSOLE + 1, 78), Some(78), "DaemonQuitting").is_err(),
            "the console rule still applies"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn install_update_over_the_pipe_starts_setup_and_a_second_request_conflicts() {
        let (name, rig, _console, _dir) = update_pipe("install-ok", CONSOLE).await;
        let mut client = connect(&name).await;
        greet(&mut client).await;
        let first = round_trip(&mut client, &install_request()).await;
        assert_eq!(first, PipeResponse::UpdateStarted { version: "0.1.1".into() });
        assert_eq!(rig.launches(), 1);
        let second = round_trip(&mut client, &install_request()).await;
        assert!(matches!(&second, PipeResponse::Error { code, .. } if code == error_codes::CONFLICT), "{second:?}");
        assert_eq!(rig.launches(), 1, "the second request started nothing");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_non_console_client_cannot_install_an_update() {
        let (name, rig, _console, _dir) = update_pipe("install-wrong-session", CONSOLE + 1).await;
        let mut client = connect(&name).await;
        let response = read_response(&mut client).await;
        assert!(matches!(&response, PipeResponse::Error { code, .. } if code == error_codes::UNAUTHORIZED), "{response:?}");
        // The pipe is closed: even if the request is written it is never read.
        let _ = client.write_all(&encode(&install_request()).unwrap()).await;
        assert!(closed(&mut client).await);
        assert_eq!(rig.launches(), 0);
        assert!(rig.staged_files().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_client_whose_session_left_the_console_after_connecting_is_refused_at_the_request() {
        let (name, rig, console, _dir) = update_pipe("install-moved", CONSOLE).await;
        let mut client = connect(&name).await;
        greet(&mut client).await;
        console.store(CONSOLE + 1, std::sync::atomic::Ordering::SeqCst);
        let response = round_trip(&mut client, &install_request()).await;
        assert!(matches!(&response, PipeResponse::Error { code, .. } if code == error_codes::UNAUTHORIZED), "{response:?}");
        assert_eq!(rig.launches(), 0);
        assert!(rig.staged_files().is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn install_update_is_unavailable_when_the_service_has_no_installer() {
        let dir = tempfile::tempdir().unwrap();
        let name = unique_name("install-none");
        let first = create_test_instance(&name, true).unwrap();
        let mut core = test_core(dir.path().to_path_buf());
        core.daemon.start(Instant::now());
        let daemon = core.daemon.daemon_pid().expect("the launched daemon has a pid");
        let core = Arc::new(Mutex::new(core));
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), first, peers(peer(CONSOLE, daemon))));
        let mut client = connect(&name).await;
        greet(&mut client).await;
        let response = round_trip(&mut client, &install_request()).await;
        assert!(matches!(&response, PipeResponse::Error { code, .. } if code == error_codes::SERVICE_UNAVAILABLE), "{response:?}");
    }

    /// A core wired to a launched fake daemon, returning the chip so the test can arm a
    /// stuck duty (a header whose duty never reads back) after engaging it.
    fn blocking_core(home: PathBuf) -> (Core, FakeChip, FakeProcesses) {
        let chip = FakeChip::new(MSI_ALT1_MAP);
        let chip_box: Box<dyn crate::chip::FanChip> =
            Box::new(crate::chip::Nct6687::detect(chip.clone(), MSI_ALT1_MAP).unwrap());
        let mut fans = FanController::new(
            home.clone(),
            Some(chip_box),
            None,
            BTreeMap::new(),
            FansFile::default(),
        );
        fans.set_board_product(Some(canvas_proto::fan_boards::OWNER_BOARD.into()));
        fans.startup(Instant::now());
        let openrgb = OpenRgbSupervisor::new(
            PathBuf::from("OpenRGB.exe"),
            6742,
            PathBuf::from("cfg"),
            home,
            Box::new(FakeSpawner(FakeProcesses::new())),
            Box::new(|| Box::new(canvas_adapters::openrgb::OpenRgbAdapter::new("127.0.0.1", 1))),
        );
        let processes = FakeProcesses::new();
        let daemon = DaemonSupervisor::new(PathBuf::from("canvas-rgbd.exe"), Box::new(FakeLauncher(processes.clone())));
        (Core::new(fans, openrgb, daemon), chip, processes)
    }

    /// #129: two headers whose duty never reads back are written back to back, which holds the
    /// core's lock for two READBACK_SETTLE waits. A heartbeat arriving during the write must be
    /// answered without waiting for the write, and the daemon must not be ended for missed
    /// heartbeats.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_slow_fan_write_does_not_starve_the_daemon_heartbeat() {
        let dir = tempfile::tempdir().unwrap();
        let (core, chip, processes) = blocking_core(dir.path().to_path_buf());
        let mut core = core;
        core.daemon.start(Instant::now());
        let daemon_pid = core.daemon.daemon_pid().expect("the launched daemon has a pid");
        let core = Arc::new(Mutex::new(core));
        let name = unique_name("slow-fan-write");
        let first = create_test_instance(&name, true).unwrap();
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), first, peers(peer(CONSOLE, daemon_pid))));

        // Engage both headers while the chip behaves, so the blocking write comes after.
        let mut writer = connect(&name).await;
        greet(&mut writer).await;
        for header in ["sys_fan3", "sys_fan4"] {
            let response = round_trip(
                &mut writer,
                &PipeRequest::SetHeaderMode { header: header.into(), mode: FanMode::Fixed { percent: 45 } },
            )
            .await;
            assert_eq!(response, PipeResponse::Ok, "{header}");
        }
        // Both fans accept the write but never move: every readback stays at the BIOS
        // duty (the stuck-readback of issue #129).
        chip.set_stuck_duty(4, true);
        chip.set_stuck_duty(5, true);
        let writes_at_start = chip.writes();

        // The daemon's heartbeat connection, greeted before the write starts; it beats
        // every 50 ms, like the real daemon's 1 Hz loop.
        let mut beats = connect(&name).await;
        greet(&mut beats).await;
        let stop_beats = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let beats_count = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let beats_task = {
            let stop = Arc::clone(&stop_beats);
            let count = Arc::clone(&beats_count);
            tokio::spawn(async move {
                loop {
                    if stop.load(std::sync::atomic::Ordering::SeqCst) {
                        break;
                    }
                    if round_trip(&mut beats, &PipeRequest::Heartbeat).await != PipeResponse::Ok {
                        break;
                    }
                    count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            })
        };

        // The 1 Hz loop's fan pass, backgrounded: both headers are driven, each waiting the
        // full readback settle before it hands back to BIOS.
        let blocked = {
            let core = Arc::clone(&core);
            tokio::spawn(async move { core.lock().await.tick(Instant::now()).await })
        };
        // Wait until the fan pass has started writing (it runs under the core lock), so the
        // heartbeats below are guaranteed to arrive while the write is blocked.
        for _ in 0..500 {
            if chip.writes() > writes_at_start {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        blocked.await.unwrap();
        stop_beats.store(true, std::sync::atomic::Ordering::SeqCst);
        beats_task.await.unwrap();
        let beats = beats_count.load(std::sync::atomic::Ordering::SeqCst);
        assert!(beats >= 5, "the daemon did not keep beating through the write: {beats} heartbeats");
        // Supervision after the window: the daemon has not been ended for missed heartbeats.
        for _ in 0..3 {
            core.lock().await.tick(Instant::now()).await;
        }
        assert_eq!(processes.spawns().len(), 1, "the healthy daemon was ended for missed heartbeats");
        assert!(!core.lock().await.daemon.stopped());
    }

    /// A probe whose pid the test can move between connections, admitted per connection.
    struct AnyPidPeer {
        session: u32,
        console: u32,
        reported: Arc<std::sync::atomic::AtomicU32>,
    }

    impl PeerProbe for AnyPidPeer {
        fn client_session_id(&self) -> io::Result<u32> {
            Ok(self.session)
        }
        fn client_process_id(&self) -> io::Result<u32> {
            Ok(self.reported.load(std::sync::atomic::Ordering::SeqCst))
        }
        fn console_session_id(&self) -> u32 {
            self.console
        }
    }

    /// The shared heartbeat clock's stamp time, as the supervisor sees it.
    async fn clock_at(core: &Arc<Mutex<Core>>) -> Option<Instant> {
        core.lock().await.daemon.shared_heartbeats().lock().unwrap_or_else(|p| p.into_inner()).at()
    }

    /// The stale connection of a daemon the service has since restarted keeps beating; its
    /// beats must not stamp the new daemon's heartbeat clock.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_heartbeat_from_the_old_pid_after_a_restart_does_not_count() {
        let dir = tempfile::tempdir().unwrap();
        let (core, _chip, processes) = blocking_core(dir.path().to_path_buf());
        let mut core = core;
        core.daemon.start(Instant::now());
        let pid1 = core.daemon.daemon_pid().expect("the launched daemon has a pid");
        let core = Arc::new(Mutex::new(core));
        let name = unique_name("stale-beat");
        let first = create_test_instance(&name, true).unwrap();
        let reported = Arc::new(std::sync::atomic::AtomicU32::new(pid1));
        let factory_reported = Arc::clone(&reported);
        let peers: PeerFactory = Arc::new(move |_: &NamedPipeServer| -> Box<dyn PeerProbe> {
            Box::new(AnyPidPeer { session: CONSOLE, console: CONSOLE, reported: Arc::clone(&factory_reported) })
        });
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), first, peers));

        // The launched daemon's own connection, admitted before the restart.
        let mut stale = connect(&name).await;
        greet(&mut stale).await;
        assert_eq!(round_trip(&mut stale, &PipeRequest::Heartbeat).await, PipeResponse::Ok);

        // A crash ends the daemon; the service restarts it under a new pid.
        processes.exit_last();
        core.lock().await.tick(Instant::now()).await;
        let pid2 = core.lock().await.daemon.daemon_pid().expect("the daemon restarted");
        assert_ne!(pid1, pid2);
        let at_after_restart = clock_at(&core).await;

        // The stale connection keeps beating: refused, and the clock does not move.
        let response = round_trip(&mut stale, &PipeRequest::Heartbeat).await;
        assert!(matches!(&response, PipeResponse::Error { code, .. } if code == error_codes::UNAUTHORIZED), "{response:?}");
        assert_eq!(clock_at(&core).await, at_after_restart, "a beat from the old pid after the restart was counted");

        // The new daemon's own beat does count.
        reported.store(pid2, std::sync::atomic::Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(20)).await;
        let mut fresh = connect(&name).await;
        greet(&mut fresh).await;
        let fresh_response = round_trip(&mut fresh, &PipeRequest::Heartbeat).await;
        let at_fresh = clock_at(&core).await;
        assert_eq!(fresh_response, PipeResponse::Ok);
        assert!(at_fresh > at_after_restart, "the launched daemon's beat was not counted");
        assert!(core.lock().await.daemon.is_connected(Instant::now()));

        // Once the supervisor is stopped, even the launched daemon's beats are ignored.
        core.lock().await.daemon.stop();
        let at_stopped = clock_at(&core).await;
        assert_eq!(round_trip(&mut fresh, &PipeRequest::Heartbeat).await, PipeResponse::Ok);
        assert_eq!(clock_at(&core).await, at_stopped, "a beat after the supervisor stopped was counted");
    }

    // ---- per-request recheck, and the pipe DACL (G1) ----

    /// A probe whose answers the test can move after the client has connected.
    #[derive(Clone)]
    struct MutablePeer {
        session: Arc<std::sync::atomic::AtomicU32>,
        pid: Arc<std::sync::atomic::AtomicU32>,
        console: Arc<std::sync::atomic::AtomicU32>,
    }

    impl MutablePeer {
        fn new(session: u32, pid: u32, console: u32) -> Self {
            Self {
                session: Arc::new(std::sync::atomic::AtomicU32::new(session)),
                pid: Arc::new(std::sync::atomic::AtomicU32::new(pid)),
                console: Arc::new(std::sync::atomic::AtomicU32::new(console)),
            }
        }
    }

    impl PeerProbe for MutablePeer {
        fn client_session_id(&self) -> io::Result<u32> {
            Ok(self.session.load(std::sync::atomic::Ordering::SeqCst))
        }
        fn client_process_id(&self) -> io::Result<u32> {
            Ok(self.pid.load(std::sync::atomic::Ordering::SeqCst))
        }
        fn console_session_id(&self) -> u32 {
            self.console.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    fn peers_mutable(peer: MutablePeer) -> PeerFactory {
        Arc::new(move |_: &NamedPipeServer| -> Box<dyn PeerProbe> { Box::new(peer.clone()) })
    }

    /// G1 item 3: a client admitted in the console session at connect time must not keep being
    /// served after the console session moves (fast user switching): the next request is refused
    /// with `unauthorized` and the connection closes.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_request_after_the_console_session_moves_is_refused_and_the_pipe_closes() {
        let dir = tempfile::tempdir().unwrap();
        let name = unique_name("session-moved-generic");
        let first = create_test_instance(&name, true).unwrap();
        let core = Arc::new(Mutex::new(test_core(dir.path().to_path_buf())));
        let peer = MutablePeer::new(CONSOLE, 77, CONSOLE);
        let console = Arc::clone(&peer.console);
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), first, peers_mutable(peer)));
        let mut client = connect(&name).await;
        greet(&mut client).await;
        assert!(matches!(round_trip(&mut client, &PipeRequest::FanStatus).await, PipeResponse::FanStatus { .. }));
        console.store(CONSOLE + 1, std::sync::atomic::Ordering::SeqCst);
        let response = round_trip(&mut client, &PipeRequest::FanStatus).await;
        assert!(
            matches!(&response, PipeResponse::Error { code, .. } if code == error_codes::UNAUTHORIZED),
            "{response:?}"
        );
        assert!(closed(&mut client).await, "the pipe closes after a per-request refusal");
    }

    /// G1 item 3: a client that connected while no daemon ran is refused once the service has
    /// launched a daemon that is not it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_request_after_a_daemon_is_launched_is_refused_from_another_pid() {
        let dir = tempfile::tempdir().unwrap();
        let name = unique_name("daemon-launched-later");
        let first = create_test_instance(&name, true).unwrap();
        let core = Arc::new(Mutex::new(test_core(dir.path().to_path_buf())));
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), first, peers(peer(CONSOLE, 77))));
        let mut client = connect(&name).await;
        greet(&mut client).await;
        assert!(matches!(round_trip(&mut client, &PipeRequest::FanStatus).await, PipeResponse::FanStatus { .. }));
        let launched = {
            let mut guard = core.lock().await;
            guard.daemon.start(Instant::now());
            guard.daemon.daemon_pid().expect("the launched daemon has a pid")
        };
        assert_ne!(launched, 77);
        let response = round_trip(&mut client, &PipeRequest::FanStatus).await;
        assert!(
            matches!(&response, PipeResponse::Error { code, .. } if code == error_codes::UNAUTHORIZED),
            "{response:?}"
        );
        assert!(closed(&mut client).await, "the pipe closes after a per-request refusal");
    }

    /// The daemon this service launched keeps its heartbeat connection while another user has the
    /// console; any other client that connected earlier loses its connection, also when it only
    /// sends heartbeats, greetings or frames nothing can read.
    #[tokio::test(flavor = "multi_thread")]
    async fn only_the_launched_daemon_stays_connected_after_the_console_session_moves() {
        let dir = tempfile::tempdir().unwrap();
        let mut core = test_core(dir.path().to_path_buf());
        core.daemon.start(Instant::now());
        let daemon = core.daemon.daemon_pid().expect("the launched daemon has a pid");
        let core = Arc::new(Mutex::new(core));
        let name = unique_name("daemon-stays");
        let peer = MutablePeer::new(CONSOLE, daemon, CONSOLE);
        let console = Arc::clone(&peer.console);
        tokio::spawn(serve_test(core, name.clone(), create_test_instance(&name, true).unwrap(), peers_mutable(peer)));
        let mut client = connect(&name).await;
        greet(&mut client).await;
        console.store(CONSOLE + 1, std::sync::atomic::Ordering::SeqCst);
        let hello = round_trip(&mut client, &PipeRequest::Hello { protocol: PROTOCOL_VERSION, daemon_pid: daemon }).await;
        assert!(matches!(hello, PipeResponse::Hello { .. }), "{hello:?}");
        assert_eq!(round_trip(&mut client, &PipeRequest::Heartbeat).await, PipeResponse::Ok);

        let hello = canvas_proto::pipe::encode(&PipeRequest::Hello { protocol: PROTOCOL_VERSION, daemon_pid: 77 }).unwrap();
        let beat = canvas_proto::pipe::encode(&PipeRequest::Heartbeat).unwrap();
        for (tag, frame) in [("hello", hello), ("beat", beat), ("junk", b"\x01\0\0\0{".to_vec())] {
            let name = unique_name(&format!("other-{tag}"));
            let core = Arc::new(Mutex::new(test_core(dir.path().to_path_buf())));
            let peer = MutablePeer::new(CONSOLE, 77, CONSOLE);
            let console = Arc::clone(&peer.console);
            tokio::spawn(serve_test(core, name.clone(), create_test_instance(&name, true).unwrap(), peers_mutable(peer)));
            let mut client = connect(&name).await;
            greet(&mut client).await;
            assert_eq!(round_trip(&mut client, &PipeRequest::Heartbeat).await, PipeResponse::Ok);
            console.store(CONSOLE + 1, std::sync::atomic::Ordering::SeqCst);
            client.write_all(&frame).await.unwrap();
            let response = read_response(&mut client).await;
            assert!(matches!(&response, PipeResponse::Error { code, .. } if code == error_codes::UNAUTHORIZED), "{tag}: {response:?}");
            assert!(closed(&mut client).await, "{tag}: the connection stayed open");
        }
    }

    /// Clients that connected before the daemon was launched and hold every slot do not keep it out.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_launched_daemon_is_served_although_every_slot_is_taken() {
        let dir = tempfile::tempdir().unwrap();
        let name = unique_name("daemon-over-cap");
        let core = Arc::new(Mutex::new(test_core(dir.path().to_path_buf())));
        let pid = Arc::new(std::sync::atomic::AtomicU32::new(77));
        let peers: PeerFactory = {
            let pid = Arc::clone(&pid);
            Arc::new(move |_: &NamedPipeServer| -> Box<dyn PeerProbe> {
                Box::new(peer(CONSOLE, pid.load(std::sync::atomic::Ordering::SeqCst)))
            })
        };
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), create_test_instance(&name, true).unwrap(), peers));
        let mut holders = Vec::new();
        for _ in 0..MAX_CLIENTS {
            let mut client = connect(&name).await;
            greet(&mut client).await;
            holders.push(client);
        }
        let daemon = {
            let mut guard = core.lock().await;
            guard.daemon.start(Instant::now());
            guard.daemon.daemon_pid().expect("the launched daemon has a pid")
        };
        pid.store(daemon, std::sync::atomic::Ordering::SeqCst);
        let mut client = connect(&name).await;
        greet(&mut client).await;
        assert_eq!(round_trip(&mut client, &PipeRequest::Heartbeat).await, PipeResponse::Ok);
    }

    /// G1 item 3: a refused `DaemonQuitting` (not the launched daemon) closes the connection.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_refused_daemon_quitting_closes_the_connection() {
        let dir = tempfile::tempdir().unwrap();
        let name = unique_name("quit-refused-closes");
        let first = create_test_instance(&name, true).unwrap();
        let core = Arc::new(Mutex::new(test_core(dir.path().to_path_buf())));
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), first, peers(peer(CONSOLE, 77))));
        let mut client = connect(&name).await;
        greet(&mut client).await;
        let response = round_trip(&mut client, &PipeRequest::DaemonQuitting).await;
        assert!(
            matches!(&response, PipeResponse::Error { code, .. } if code == error_codes::UNAUTHORIZED),
            "{response:?}"
        );
        assert!(closed(&mut client).await, "the pipe closes after a per-request refusal");
    }

    /// G1 item 2a: both client shapes (tokio's and `std::fs::File`'s) still open, greet and
    /// exchange through the served pipe (the exact-entry DACL proof is the next test).
    #[tokio::test(flavor = "multi_thread")]
    async fn both_client_shapes_still_open_greet_and_exchange() {
        use std::io::{Read, Write};
        let dir = tempfile::tempdir().unwrap();
        let name = unique_name("second-instance");
        let first = create_test_instance(&name, true).unwrap();
        let core = Arc::new(Mutex::new(test_core(dir.path().to_path_buf())));
        tokio::spawn(serve_test(Arc::clone(&core), name.clone(), first, peers(peer(CONSOLE, 77))));

        // Tokio's client (the daemon's shape, impersonation QoS included).
        let mut client = connect(&name).await;
        greet(&mut client).await;
        assert_eq!(round_trip(&mut client, &PipeRequest::Heartbeat).await, PipeResponse::Ok);

        // `std::fs::File`'s client (the tray's shape, identification QoS).
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT};
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .security_qos_flags(SECURITY_IDENTIFICATION | SECURITY_SQOS_PRESENT)
            .open(&name)
            .expect("the std client opens");
        let exchange_file = |file: &mut std::fs::File, request: &PipeRequest| {
            let frame = encode(request).unwrap();
            file.write_all(&frame).unwrap();
            file.flush().unwrap();
            let mut prefix = [0u8; 4];
            file.read_exact(&mut prefix).unwrap();
            let mut body = vec![0u8; decode_len(prefix).unwrap() as usize];
            file.read_exact(&mut body).unwrap();
            decode_body(&body).unwrap()
        };
        let hello = exchange_file(&mut file, &PipeRequest::Hello { protocol: PROTOCOL_VERSION, daemon_pid: 77 });
        assert!(matches!(hello, PipeResponse::Hello { .. }), "{hello:?}");
        assert_eq!(exchange_file(&mut file, &PipeRequest::Heartbeat), PipeResponse::Ok);
    }

    /// G1 item 2a, the DACL itself: when the pipe's DACL has only the production entries, a
    /// second `CreateNamedPipe` by the same (interactive) user is refused, and both client
    /// shapes still open, greet and exchange, each on its own exact-entry pipe.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_second_instance_is_refused_when_the_dacl_has_only_the_client_entry() {
        use std::io::{Read, Write};
        let name = unique_name("exact-dacl");
        let server = create_instance_with_sddl(&name, true, PIPE_SDDL).unwrap();
        let second = create_instance_with_sddl(&name, false, PIPE_SDDL);
        assert!(second.is_err(), "a same-user second CreateNamedPipe was allowed: {second:?}");

        // One instance, served to one client: answer Hello with a greeting, the rest with Ok.
        async fn respond_once(mut server: NamedPipeServer) {
            server.connect().await.unwrap();
            loop {
                let mut prefix = [0u8; 4];
                if server.read_exact(&mut prefix).await.is_err() {
                    break;
                }
                let len = decode_len(prefix).unwrap() as usize;
                let mut body = vec![0u8; len];
                server.read_exact(&mut body).await.unwrap();
                let request: PipeRequest = decode_body(&body).unwrap();
                let response = match request {
                    PipeRequest::Hello { .. } => PipeResponse::Hello {
                        protocol: PROTOCOL_VERSION,
                        service_version: "test".into(),
                        start_mode: canvas_proto::api::SafeStartMode::Normal,
                        last_exit: canvas_proto::api::LastExit::Unknown,
                        safe_start: None,
                    },
                    _ => PipeResponse::Ok,
                };
                server.write_all(&encode(&response).unwrap()).await.unwrap();
                server.flush().await.unwrap();
            }
        }
        let responder = tokio::spawn(respond_once(server));

        // Tokio's client as the daemon opens it (impersonation QoS).
        let mut client = {
            let mut opened = None;
            for _ in 0..500 {
                match tokio::net::windows::named_pipe::ClientOptions::new()
                    .security_qos_flags(0x0002_0000 | 0x0010_0000)
                    .open(&name)
                {
                    Ok(client) => {
                        opened = Some(client);
                        break;
                    }
                    Err(_) => tokio::time::sleep(Duration::from_millis(10)).await,
                }
            }
            opened.expect("the tokio client opens on the exact-entry DACL")
        };
        greet(&mut client).await;
        assert_eq!(round_trip(&mut client, &PipeRequest::Heartbeat).await, PipeResponse::Ok);
        drop(client);
        tokio::time::timeout(Duration::from_secs(10), responder)
            .await
            .expect("the responder finished with the tokio client")
            .unwrap();

        // `std::fs::File`'s client as the tray opens it (identification QoS), on its own
        // exact-entry pipe.
        let name = unique_name("exact-dacl-std");
        let server = create_instance_with_sddl(&name, true, PIPE_SDDL).unwrap();
        let responder = tokio::spawn(respond_once(server));
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT};
        let mut file = {
            let mut opened = None;
            let mut last = String::new();
            for _ in 0..500 {
                match std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .security_qos_flags(SECURITY_IDENTIFICATION | SECURITY_SQOS_PRESENT)
                    .open(&name)
                {
                    Ok(file) => {
                        opened = Some(file);
                        break;
                    }
                    Err(e) => {
                        last = e.to_string();
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                }
            }
            opened.unwrap_or_else(|| panic!("the std client opens on the exact-entry DACL (last error: {last})"))
        };
        let exchange_file = |file: &mut std::fs::File, request: &PipeRequest| {
            let frame = encode(request).unwrap();
            file.write_all(&frame).unwrap();
            file.flush().unwrap();
            let mut prefix = [0u8; 4];
            file.read_exact(&mut prefix).unwrap();
            let mut body = vec![0u8; decode_len(prefix).unwrap() as usize];
            file.read_exact(&mut body).unwrap();
            decode_body(&body).unwrap()
        };
        let hello = exchange_file(&mut file, &PipeRequest::Hello { protocol: PROTOCOL_VERSION, daemon_pid: 77 });
        assert!(matches!(hello, PipeResponse::Hello { .. }), "{hello:?}");
        assert_eq!(exchange_file(&mut file, &PipeRequest::Heartbeat), PipeResponse::Ok);
        drop(file);

        tokio::time::timeout(Duration::from_secs(10), responder)
            .await
            .expect("the responder finished with the std client")
            .unwrap();
    }

    // ---- the refusal log is rate-limited ----

    #[test]
    fn a_refusal_is_logged_once_and_then_counted_per_interval() {
        let log = RefusalLog::default();
        let t0 = Instant::now();
        let at = |seconds| t0 + Duration::from_secs(seconds);
        let first = log.note(t0, Some(10), Some(2), "reason a");
        assert_eq!(first, ["rejected a pipe client (pid=Some(10), session=Some(2)): reason a"]);
        for second in 1..600 {
            assert!(log.note(at(second), Some(10), Some(2), "reason a").is_empty(), "second {second}");
        }
        let summary = log.note(at(600), Some(10), Some(2), "reason a");
        assert_eq!(summary.len(), 1, "{summary:?}");
        assert!(summary[0].contains("reason a; repeated 600 more"), "{}", summary[0]);
        // Another reason is logged at once.
        assert_eq!(log.note(at(601), Some(10), Some(2), "reason b").len(), 1);
        // One that stayed away for an interval is new again.
        assert_eq!(log.note(at(3000), Some(10), Some(2), "reason a").len(), 1);
    }

    /// The daemon and the tray of a user who was switched away both keep asking, each at its own
    /// pace: a day of that is a few hundred lines, however their refusals interleave.
    #[test]
    fn clients_that_take_turns_cannot_fill_the_log() {
        let log = RefusalLog::default();
        let t0 = Instant::now();
        let day = 24 * 60 * 60u64;
        let mut lines = 0;
        for second in 0..day {
            let now = t0 + Duration::from_secs(second);
            lines += log.note(now, Some(10), Some(2), "from the daemon").len();
            if second % 3 == 0 {
                lines += log.note(now, Some(11), Some(2), "from the tray").len();
            }
        }
        assert!((2..=2 * (day / 600) as usize + 2).contains(&lines), "{lines} lines in a day");
    }

    /// A program that restarts itself, or is refused for a new reason each time.
    #[test]
    fn a_restarting_program_cannot_fill_the_log_with_new_pids() {
        let log = RefusalLog::default();
        let t0 = Instant::now();
        let mut lines = 0;
        let mut named_the_latest = false;
        for second in 0..3600u32 {
            let now = t0 + Duration::from_secs(second.into());
            let new = log.note(now, Some(second), Some(2), &format!("reason {second}"));
            named_the_latest |= new.iter().any(|l| l.contains(&format!("the latest: rejected a pipe client (pid=Some({second}), session=Some(2))")));
            lines += new.len();
        }
        assert!(lines <= 7 * (REFUSAL_KIND_CAP + 1), "{lines} lines in an hour");
        assert!(named_the_latest, "the shared entry names nobody");
        // A quiet interval frees the entries.
        let later = log.note(t0 + Duration::from_secs(9000), Some(1), Some(3), "later");
        assert!(later.contains(&"rejected a pipe client (pid=Some(1), session=Some(3)): later".to_string()), "{later:?}");
    }

    /// Real Win32, no fake: a client in this process must show this process's PID and session.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_real_probe_reads_this_processes_pid_and_session() {
        use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
        let name = unique_name("real-probe");
        let server = create_test_instance(&name, true).unwrap();
        let client = connect(&name).await;
        server.connect().await.unwrap();
        let probe = WinPeer::of(&server);
        assert_eq!(probe.client_process_id().unwrap(), std::process::id(), "client pid");
        let mut session = u32::MAX;
        // SAFETY: `session` is a valid out-pointer for the call.
        assert_ne!(unsafe { ProcessIdToSessionId(std::process::id(), &mut session) }, 0);
        assert_eq!(probe.client_session_id().unwrap(), session, "client session");
        drop(client);
    }
}
