//! Blocking client for the daemon's loopback API. Only the tray's background thread and the
//! menu actions call it; nothing here runs on the UI thread for longer than a menu click.

use std::sync::OnceLock;
use std::time::Duration;

use canvas_proto::api::{routes, ApiError as ApiErrorBody, Status};
use canvas_proto::consts;
use serde::de::DeserializeOwned;
use serde::Serialize;

use canvas_client::token::TokenError;

/// The token read lives in `canvas-client`, shared by every client. It is re-exported
/// here so existing call sites keep working; its error converts into [`ApiError`] with
/// the same messages.
pub use canvas_client::token::read_token_for_base;

/// Connect and read budget. The daemon is on localhost: anything slower is down.
const TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug)]
pub enum ApiError {
    /// The token file is missing or empty.
    Token(String),
    /// The connection failed: the daemon is not running.
    Unreachable,
    /// The process holding the port is not the daemon (or runs as another user), so the
    /// token is not sent to it.
    NotTrusted(String),
    /// The daemon answered with an error status, e.g. 503 when the fan service is down.
    Http { status: u16, message: String },
    /// The response did not parse as the expected type.
    Decode(String),
    /// The request may have reached the daemon, but no usable answer came back (a timeout, a reset,
    /// a reply cut off). Whether the daemon acted is UNKNOWN.
    Lost(String),
}

impl From<TokenError> for ApiError {
    fn from(e: TokenError) -> Self {
        match e {
            TokenError::Token(message) => ApiError::Token(message),
            TokenError::NotTrusted(message) => ApiError::NotTrusted(message),
        }
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // A tray error can reach the editor as a command's `Err`. Scrub it here, the one
        // place every variant is printed (R6), so no profile path or user name gets through.
        let text = match self {
            ApiError::Token(e) => format!("API token unavailable: {e}"),
            ApiError::Unreachable => "daemon not reachable".to_string(),
            ApiError::NotTrusted(message) => message.clone(),
            ApiError::Http { status, message } => format!("HTTP {status}: {message}"),
            ApiError::Decode(e) => format!("unexpected response: {e}"),
            ApiError::Lost(why) => format!("no answer from the daemon: {why}"),
        };
        f.write_str(&canvas_diag::scrub::Scrubber::from_env().scrub(&text))
    }
}

#[derive(Clone, Copy)]
enum Method {
    Get,
    Post,
    Patch,
    Put,
}

pub struct Client {
    base: String,
    agent: ureq::Agent,
}

/// The one shared client (the agent keeps its connection pool and TLS config).
pub fn client() -> &'static Client {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    CLIENT.get_or_init(|| build_client(consts::api_base_url()))
}

fn build_client(base: String) -> Client {
    let config = ureq::Agent::config_builder()
        // Answer 4xx and 5xx with the response, so the API's own message can be shown.
        .http_status_as_error(false)
        // The daemon is on this PC. A proxy from HTTP_PROXY would get the API token, and the
        // check of who holds the port says nothing about it (#855).
        .proxy(None)
        .timeout_global(Some(TIMEOUT))
        .build();
    Client { base, agent: config.into() }
}

impl Client {
    /// The API base every request goes to. The token is read only when the listener on
    /// this same base passes the owner check, so the checked port and the connected port
    /// are one value (#633).
    pub fn base(&self) -> &str {
        &self.base
    }

    /// `GET /api/v1/status`: the one route that needs no token.
    pub fn status(&self) -> Result<Status, ApiError> {
        self.request(Method::Get, routes::STATUS, None, false, None)
    }

    /// Authenticated `GET`.
    pub fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, ApiError> {
        self.request(Method::Get, path, None, true, None)
    }

    /// Authenticated `POST` with a JSON body (`{}` when the route takes none).
    pub fn post<T: Serialize, R: DeserializeOwned>(&self, path: &str, body: &T) -> Result<R, ApiError> {
        self.request(Method::Post, path, Some(encode(body)?), true, None)
    }

    /// Authenticated `POST` that may take longer than the usual budget (the update install: the
    /// service copies and checks a whole installer before it answers).
    pub fn post_slow<T: Serialize, R: DeserializeOwned>(&self, path: &str, body: &T, timeout: Duration) -> Result<R, ApiError> {
        self.request(Method::Post, path, Some(encode(body)?), true, Some(timeout))
    }

    /// Authenticated `PATCH` with a JSON body.
    pub fn patch<T: Serialize, R: DeserializeOwned>(&self, path: &str, body: &T) -> Result<R, ApiError> {
        self.request(Method::Patch, path, Some(encode(body)?), true, None)
    }

    /// Authenticated `PUT` with a JSON body (the safe-start mode, #577).
    pub fn put<T: Serialize, R: DeserializeOwned>(&self, path: &str, body: &T) -> Result<R, ApiError> {
        self.request(Method::Put, path, Some(encode(body)?), true, None)
    }

    fn request<R: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<String>,
        authenticated: bool,
        timeout: Option<Duration>,
    ) -> Result<R, ApiError> {
        let url = format!("{}{}", self.base, path);
        let auth = if authenticated {
            Some(format!("Bearer {}", read_token_for_base(&self.base)?))
        } else {
            None
        };
        let body = body.unwrap_or_default();

        let response = match method {
            Method::Get => {
                let mut req = self.agent.get(&url);
                if let Some(auth) = &auth {
                    req = req.header("Authorization", auth);
                }
                req.call()
            }
            Method::Post | Method::Patch | Method::Put => {
                let mut req = match method {
                    Method::Post => self.agent.post(&url),
                    Method::Put => self.agent.put(&url),
                    _ => self.agent.patch(&url),
                };
                if let Some(auth) = &auth {
                    req = req.header("Authorization", auth);
                }
                if let Some(timeout) = timeout {
                    req = req.config().timeout_global(Some(timeout)).build();
                }
                req.content_type("application/json").send(body.as_bytes())
            }
        };

        let mut response = response.map_err(|e| match e {
            // Nothing was sent: the connection never opened.
            ureq::Error::ConnectionFailed | ureq::Error::HostNotFound => ApiError::Unreachable,
            ureq::Error::Timeout(ureq::Timeout::Resolve | ureq::Timeout::Connect) => ApiError::Unreachable,
            ureq::Error::Io(ref io) if io.kind() == std::io::ErrorKind::ConnectionRefused => ApiError::Unreachable,
            // Anything else may have happened after the request went out.
            other => ApiError::Lost(other.to_string()),
        })?;
        let status = response.status().as_u16();
        let text = response.body_mut().read_to_string().unwrap_or_default();
        if status >= 400 {
            let message = serde_json::from_str::<ApiErrorBody>(&text)
                .map(|e| e.message)
                .unwrap_or(text);
            return Err(ApiError::Http { status, message });
        }
        let text = if text.trim().is_empty() { "null".to_string() } else { text };
        serde_json::from_str(&text).map_err(|e| ApiError::Decode(e.to_string()))
    }
}

fn encode<T: Serialize>(body: &T) -> Result<String, ApiError> {
    serde_json::to_string(body).map_err(|e| ApiError::Decode(e.to_string()))
}

/// A port on the loopback that nothing listens on, and that no other socket can take.
///
/// A test that picks a port and drops the listener gives the port up: another socket (another
/// test's fake server, an outgoing connection) can take it in the gap, and the client then talks
/// to a stranger instead of to a closed port. The verdict would depend on what else the machine
/// was doing (#242; the rule #328 set for the daemon's tests). The listener is bound and kept, so
/// the port stays ours while the test runs, and the client uses `127.0.0.2`, which the holder on
/// `127.0.0.1` does not answer: the connection is refused.
#[cfg(test)]
pub(crate) struct ClosedPort {
    /// The port the holder keeps.
    pub port: u16,
    /// The listener that holds the port. Dropped with the struct.
    _hold: std::net::TcpListener,
}

#[cfg(test)]
impl ClosedPort {
    /// The address the client uses: nothing listens on it.
    pub fn addr(&self) -> &'static str {
        "127.0.0.2"
    }

    /// The address with the port, for a URL.
    pub fn host_port(&self) -> String {
        format!("{}:{}", self.addr(), self.port)
    }
}

/// A port nothing listens on, held so no other socket can take it. See [`ClosedPort`].
#[cfg(test)]
pub(crate) fn closed_port() -> ClosedPort {
    let hold = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = hold.local_addr().unwrap().port();
    ClosedPort { port, _hold: hold }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The API token never goes through a proxy (#855). ureq reads the proxy from the environment,
    /// so the test runs itself again in a process that has one set.
    #[test]
    fn the_client_ignores_the_environments_proxy() {
        const CHILD: &str = "CANVAS_RGB_TEST_PROXY_CHILD";
        if std::env::var_os(CHILD).is_some() {
            assert!(ureq::Agent::new_with_defaults().config().proxy().is_some(), "the environment's proxy is read");
            assert!(build_client("http://127.0.0.1:1".into()).agent.config().proxy().is_none());
            return;
        }
        let name = "api::tests::the_client_ignores_the_environments_proxy";
        // token: the test's own, this test program runs itself again.
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name, "--exact", "--nocapture"])
            .env(CHILD, "1")
            .env("HTTP_PROXY", "http://127.0.0.1:1")
            .env("ALL_PROXY", "http://127.0.0.1:1")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&child.stdout).into_owned() + &String::from_utf8_lossy(&child.stderr);
        assert!(child.status.success() && said.contains("1 passed"), "{said}");
    }

    /// The update fallback rests on this: a daemon that is not listening must read as
    /// `Unreachable` (nothing was sent), never `Lost` (maybe sent), or the tray would not fall back.
    #[test]
    fn a_closed_port_is_unreachable_and_the_updater_falls_back() {
        let closed = closed_port();
        let client = build_client(format!("http://{}", closed.host_port()));
        let err = client
            .request::<serde_json::Value>(Method::Get, "/api/v1/status", None, false, None)
            .expect_err("nothing listens there");
        assert!(matches!(err, ApiError::Unreachable), "got {err:?}");
        assert_eq!(
            crate::update::service::answer_of(Err(err)),
            crate::update::service::ServiceAnswer::Unavailable
        );
    }

    /// #1087: a daemon that holds its port and never answers must not be asked to install; the
    /// updater starts setup itself. One that answers with an error is still asked.
    #[test]
    fn a_daemon_that_never_answers_is_silent_and_one_that_refuses_is_not() {
        let hung = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("a free port");
        let client = build_client(format!("http://{}", hung.local_addr().expect("its address")));
        assert!(crate::update::service::is_silent(&client.status()));
        assert!(!crate::update::service::is_silent(&Err(ApiError::Http { status: 503, message: String::new() })));
    }

    /// The port must stay closed while the test runs. Another socket that takes it (another test's
    /// fake server, an outgoing connection) answers for it, and the verdict would depend on what
    /// else the machine was doing (#242).
    #[test]
    fn the_closed_port_the_client_uses_cannot_be_taken_by_another_socket() {
        let closed = closed_port();
        assert!(
            std::net::TcpListener::bind(("127.0.0.1", closed.port)).is_err(),
            "the port is held, so no other socket can answer for it"
        );
    }

    /// #633: the listener-owner check must cover the port the client actually talks to. A debug
    /// tray run with `CANVAS_RGB_TEST_API_PORT` set builds its client for the test port, and the
    /// token must not leave the process unless that port's holder is our daemon. The holder here
    /// is this test process, so the check must refuse and name the client's own port; a check of
    /// the fixed API port refuses without naming it (or passes, and the request then reads a
    /// token it should not have read), and the assertion below fails.
    #[test]
    fn the_token_check_verifies_the_port_the_client_talks_to() {
        let closed = closed_port();
        let client = build_client(format!("http://{}", closed.host_port()));
        let err = client
            .request::<serde_json::Value>(Method::Get, "/api/v1/status", None, true, None)
            .expect_err("the token read must refuse the holder of the client's own port");
        match err {
            ApiError::NotTrusted(message) => assert!(
                message.contains(&format!("port {} is held by", closed.port)),
                "the check must name the port the client would send the token to: {message}"
            ),
            other => panic!("expected NotTrusted for the client's own port, got {other:?}"),
        }
    }
}
