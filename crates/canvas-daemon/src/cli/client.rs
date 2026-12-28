//! The client the commands use: who it trusts with the API token, how long it waits, and what
//! a failure says.

use super::*;

/// The most a request may take to reach the daemon. The tray's client uses the same 5 s
/// (`app/src-tauri/src/api.rs`): the API is on the loopback, so anything slower is down.
pub(super) const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// The most one request may take in all, so a daemon that accepts a connection and never
/// answers cannot hang the command (#328: an import sat for twenty minutes). An import is
/// parsed and installed by the daemon, so this is far more than a status read needs.
pub(super) const REQUEST_LIMIT: Duration = Duration::from_secs(120);

/// How often a request that could not reach the daemon is made, and the pause between the
/// attempts. Nothing was sent by a failed connect, so a repeat cannot act twice; the machine
/// drops loopback connects under load, and the operating system spends about 21 s on one
/// before giving up (#328). Three attempts of [`CONNECT_TIMEOUT`] each, plus the pauses, stay
/// under 20 s in all.
pub(super) const CONNECT_ATTEMPTS: u32 = 3;

pub(super) const CONNECT_RETRY_PAUSE: Duration = Duration::from_millis(250);

/// A CLI error.
#[derive(Debug, thiserror::Error)]
pub enum CliError {
    /// Nothing answered: the daemon is not running, or the port refused the connection.
    /// Nothing was sent, so the token is safe.
    #[error("the daemon is not running (nothing answers on {0})")]
    NotRunning(String),
    /// The daemon is not running, or the port is held by another program: the API token
    /// is not sent to it.
    #[error("{0}")]
    NotTrusted(String),
    /// The connection was made, and the daemon did not answer inside its request limit. The
    /// request may have reached it: whether it acted is not known (#328).
    #[error("{0}")]
    NoAnswer(String),
    #[error("{}", api_error_text(*.status, .message, .body))]
    Api {
        status: u16,
        message: String,
        /// The error body the API sent, whole: a `409` carries the current scene or order.
        body: Option<serde_json::Value>,
    },
    /// A command returned a structured answer that still means failure (such as a broken effect
    /// report or a draft clear with a mismatched epoch). `--json` prints `body` on stdout, once.
    #[error("{message}")]
    Refused {
        message: String,
        body: serde_json::Value,
    },
    /// The daemon applied the `--run` write, then the local run record could not be written.
    /// `--json` reports `saved: true` so scripts do not repeat a change that already landed.
    #[error("{0}")]
    SavedWithoutRecord(String),
    #[error("{0}")]
    Other(String),
    /// The command needs a choice it was not given: it says what it would do and starts nothing.
    #[error("{message}")]
    Choose {
        message: String,
        body: serde_json::Value,
    },
    /// The command requires a person at the terminal (e.g. `canvas-rgb fans test`, #1173).
    #[error("{0}")]
    NeedsPerson(String),
}

/// What an API error says: the status and the message, and for a `409` the current `rev` of
/// the scene or the current order the body carries, so the owner sees what changed.
pub(super) fn api_error_text(status: u16, message: &str, body: &Option<serde_json::Value>) -> String {
    let mut text = format!("the API returned {status}: {message}");
    let Some(body) = body else { return text };
    if let Some(scene) = body.get("scene") {
        let id = scene.get("id").and_then(|v| v.as_str()).unwrap_or("?");
        if let Some(rev) = scene.get("rev").and_then(|v| v.as_u64()) {
            text.push_str(&format!(" (scene {id} is at rev {rev} now)"));
        }
    }
    if let Some(order) = body.get("order").and_then(|v| v.as_array()) {
        let ids: Vec<&str> = order.iter().filter_map(|v| v.as_str()).collect();
        text.push_str(&format!(" (the order is now: {})", ids.join(", ")));
    }
    // A stale save of a whole document (a stack, a pattern, a fan profile, the settings): the body
    // is a `StaleWrite`, whose `current` is the document as it is now, or null when it was
    // removed. A fan profile has a name and no id, and the settings have neither.
    if body.get("error").and_then(|v| v.as_str()) == Some(canvas_proto::api::error_codes::STALE) {
        match body.get("current") {
            None => {}
            Some(serde_json::Value::Null) => {
                text.push_str(" (it was removed in another window)");
            }
            Some(current) => {
                let id = current.get("id").or_else(|| current.get("name")).and_then(|v| v.as_str()).unwrap_or("it");
                match current.get("rev").and_then(|v| v.as_u64()) {
                    Some(rev) => text.push_str(&format!(" ({id} is at rev {rev} now)")),
                    None => text.push_str(&format!(" ({id} changed in another window)")),
                }
            }
        }
    }
    text
}

impl CliError {
    /// The raw error behind the API's sentence (#794). It is never part of the sentence.
    pub fn details(&self) -> Option<&str> {
        self.json_body()?.get("details")?.as_str()
    }

    /// What stderr gets: the `error:` line, and the raw error on a line of its own.
    pub fn stderr_text(&self) -> String {
        printable(&match self.details() {
            Some(details) => format!("error: {self}\ndetails: {details}"),
            None => format!("error: {self}"),
        })
    }

    /// The error body to print on stdout with `--json`: the API's error body, or the structured
    /// refusal body when a command failed after reading one.
    pub fn json_body(&self) -> Option<&serde_json::Value> {
        match self {
            CliError::Api { body, .. } => body.as_ref(),
            CliError::Refused { body, .. } | CliError::Choose { body, .. } => Some(body),
            _ => None,
        }
    }

    /// True when the daemon already saved the change and only the local run record failed.
    pub fn is_saved(&self) -> bool {
        matches!(self, CliError::SavedWithoutRecord(_))
    }
}

/// `text` as it may be written to a terminal. Names, descriptions and messages come out of effect
/// files, and a control character there can restyle the window, retitle it or hide lines. Each
/// one is replaced, except a line break (also written `\r\n`) and a tab.
pub fn printable(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let kept = matches!(c, '\n' | '\t') || (c == '\r' && chars.peek() == Some(&'\n'));
        out.push(if c.is_control() && !kept { '\u{fffd}' } else { c });
    }
    out
}

/// [`printable`] for a value that must stay on its own line.
pub fn printable_line(text: &str) -> String {
    printable(&text.replace(['\r', '\n'], " "))
}

/// A JSON document with the control characters its own escaping leaves in (`DEL` and the C1
/// range) written as escapes. They can only be inside strings, so the document means the same.
pub fn printable_json(document: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(document.len());
    for c in document.chars() {
        if ('\u{7f}'..='\u{9f}').contains(&c) {
            let _ = write!(out, "\\u{:04x}", u32::from(c));
        } else {
            out.push(c);
        }
    }
    out
}

impl From<String> for CliError {
    fn from(message: String) -> Self {
        CliError::Other(message)
    }
}

impl From<std::io::Error> for CliError {
    fn from(error: std::io::Error) -> Self {
        CliError::Other(error.to_string())
    }
}

impl CliError {
    /// The exit code for this error.
    pub fn exit_code(&self) -> i32 {
        match self {
            CliError::NotRunning(_) | CliError::NotTrusted(_) | CliError::NoAnswer(_) => 2,
            CliError::Choose { .. } | CliError::NeedsPerson(_) => 2,
            CliError::Api { .. } | CliError::Refused { .. } | CliError::SavedWithoutRecord(_) => 1,
            CliError::Other(_) => 1,
        }
    }
}

/// What a single request ended with, before it is turned into a message.
pub(super) enum Attempt {
    /// The request never got an answer: nothing connected, or no reply inside the limit. The
    /// error is kept whole so a connect failure can be told from the rest and repeated.
    NoReply(ureq::Error),
    /// The daemon answered, and the answer is an error for the caller.
    Answer(CliError),
}

/// What a failed request means, and what the command says about it (#328).
///
/// Three cases, because they are three different things to a person:
///
/// - nothing answered (a refused connection, or no connection inside [`CONNECT_TIMEOUT`]):
///   the daemon is not running, and nothing was sent;
/// - the connection was made and the daemon did not answer inside `limit`: the daemon is
///   there but stuck, and whether it acted is not known;
/// - anything else keeps the transport's own text.
pub(super) fn transport_error(error: ureq::Error, base: &str, limit: Option<Duration>) -> CliError {
    if is_connect_failure(&error) {
        return CliError::NotRunning(base.to_string());
    }
    match error {
        // A phase timeout is the limit firing: the daemon took the connection and did not
        // answer inside it.
        ureq::Error::Timeout(_) => CliError::NoAnswer(format!(
            "the daemon did not answer within {} ({base})",
            limit_text(limit)
        )),
        other => CliError::Other(other.to_string()),
    }
}

/// True when the request never reached anything: no connection was made, so nothing was
/// sent. Only this failure is safe to try again, and only this one is "the daemon is not
/// running". A reset or a timeout while a request is in flight is a different thing: the
/// daemon may have acted, so it is not repeated.
pub(super) fn is_connect_failure(error: &ureq::Error) -> bool {
    match error {
        ureq::Error::Timeout(ureq::Timeout::Connect) => true,
        ureq::Error::ConnectionFailed => true,
        ureq::Error::Io(cause) => matches!(
            cause.kind(),
            std::io::ErrorKind::ConnectionRefused
                | std::io::ErrorKind::NotConnected
                | std::io::ErrorKind::AddrNotAvailable
                | std::io::ErrorKind::HostUnreachable
                | std::io::ErrorKind::NetworkUnreachable
        ),
        _ => false,
    }
}

/// A request limit as a message: "120 s", or "300 ms" for a test's short one.
pub(super) fn limit_text(limit: Option<Duration>) -> String {
    match limit {
        // Whole seconds print as "2 s"; a limit with a fraction prints it ("2.5 s"), never
        // rounded down to a shorter limit than the one that ran out.
        Some(limit) if limit.as_secs() > 0 && limit.subsec_millis() == 0 => format!("{} s", limit.as_secs()),
        Some(limit) if limit.as_secs() > 0 => {
            let millis = format!("{:03}", limit.subsec_millis());
            format!("{}.{} s", limit.as_secs(), millis.trim_end_matches('0'))
        }
        Some(limit) => format!("{} ms", limit.as_millis()),
        None => "its limit".to_string(),
    }
}

/// The HTTP agent every command uses. 4xx and 5xx come back as responses, so the API's own
/// message is shown; and every request is bounded, so one that cannot reach the daemon or is
/// never answered fails instead of waiting on the machine (#328).
pub(super) fn bounded_agent() -> ureq::Agent {
    bounded_agent_with(CONNECT_TIMEOUT, REQUEST_LIMIT)
}

/// As [`bounded_agent`], with the limits a test needs to reach them in a second.
pub(super) fn bounded_agent_with(connect: Duration, global: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        // The daemon is on this PC. A proxy from HTTP_PROXY would get the API token, and the
        // check of who holds the port says nothing about it (#855).
        .proxy(None)
        .timeout_connect(Some(connect))
        .timeout_global(Some(global))
        .build()
        .into()
}

/// The API client the commands use.
pub struct Client {
    pub(super) base: String,
    pub(super) token: String,
    /// The agent answers 4xx and 5xx with the response, so the API's own message can be
    /// shown instead of a bare status code.
    pub(super) agent: ureq::Agent,
}

impl Client {
    /// Builds a client from the token file and the base URL.
    ///
    /// The API token is a bearer secret, so the client is only built when the process
    /// holding the port really is the daemon, running as this user. Otherwise the token
    /// is never sent.
    pub fn new(base: Option<&str>) -> Result<Self, CliError> {
        let base = base
            .map(str::to_string)
            .unwrap_or_else(canvas_proto::consts::api_base_url);
        peer::check_base(&base).map_err(|refusal| CliError::NotTrusted(refusal.message()))?;
        let token_path = crate::paths::token_file();
        // Through the daemon's one read path, so a token file over the size cap is refused
        // instead of read whole (#635).
        let token = match crate::paths::read_checked(&token_path) {
            Ok(Some(bytes)) => match String::from_utf8(bytes) {
                Ok(text) => text.trim().to_string(),
                Err(_) => {
                    return Err(CliError::Other(format!(
                        "the API token at {} is not text",
                        token_path.display()
                    )))
                }
            },
            Ok(None) => {
                return Err(CliError::Other(format!(
                    "the API token at {} does not exist",
                    token_path.display()
                )))
            }
            Err(e) => {
                return Err(CliError::Other(format!(
                    "could not read the API token at {}: {e}",
                    token_path.display()
                )))
            }
        };
        if token.is_empty() {
            return Err(CliError::Other(format!(
                "the API token at {} is empty",
                token_path.display()
            )));
        }
        let agent = bounded_agent();
        Ok(Self { base, token, agent })
    }

    /// Sends a request and returns the body.
    ///
    /// A connect failure is tried again, up to [`CONNECT_ATTEMPTS`] times: nothing was sent, so
    /// a repeat cannot act twice, and the machine drops loopback connects under load (#328).
    /// Every other failure is reported at once.
    pub fn request(&self, method: &str, path: &str, body: Option<&str>) -> Result<serde_json::Value, CliError> {
        let bytes = self.send(method, path, body)?;
        let text = String::from_utf8(bytes)
            .map_err(|e| CliError::Other(format!("the daemon's answer was not text: {e}")))?;
        if text.trim().is_empty() {
            return Ok(serde_json::Value::Null);
        }
        serde_json::from_str(&text).or(Ok(serde_json::Value::String(text)))
    }

    /// Sends a GET and returns the body's bytes, for a binary route such as a thumbnail. The
    /// same trust, retry, limit and error handling as [`Client::request`].
    pub fn bytes(&self, path: &str) -> Result<Vec<u8>, CliError> {
        self.send("GET", path, None)
    }

    /// Sends a request with the retry and timeout rules shared by [`Client::request`] and
    /// [`Client::bytes`]: a connect failure is tried again, up to [`CONNECT_ATTEMPTS`] times,
    /// because nothing was sent and a repeat cannot act twice (#328). Every other failure is
    /// reported at once.
    fn send(&self, method: &str, path: &str, body: Option<&str>) -> Result<Vec<u8>, CliError> {
        let limit = self.agent.config().timeouts().global;
        let mut attempt = 1;
        loop {
            match self.attempt(method, path, body) {
                Ok(answer) => return Ok(answer),
                Err(Attempt::Answer(error)) => return Err(error),
                Err(Attempt::NoReply(error)) => {
                    if is_connect_failure(&error) && attempt < CONNECT_ATTEMPTS {
                        eprintln!(
                            "canvas-rgb: could not reach the daemon at {}; trying again (attempt {} of {})",
                            self.base, attempt, CONNECT_ATTEMPTS
                        );
                        attempt += 1;
                        std::thread::sleep(CONNECT_RETRY_PAUSE);
                        continue;
                    }
                    return Err(transport_error(error, &self.base, limit));
                }
            }
        }
    }

    /// One request, with no repeat: send it, read the whole body, and answer its bytes or the
    /// API's error. A transport failure comes back whole, so [`Client::send`] can tell a connect
    /// failure (safe to repeat: nothing was sent) from a reply that never came.
    fn attempt(&self, method: &str, path: &str, body: Option<&str>) -> Result<Vec<u8>, Attempt> {
        let url = format!("{}{}", self.base.trim_end_matches('/'), path);
        let auth = format!("Bearer {}", self.token);

        let response = match (method, body) {
            ("GET", None) => self.agent.get(&url).header("Authorization", &auth).call(),
            ("GET", Some(text)) => self
                .agent
                .get(&url)
                .header("Authorization", &auth)
                .force_send_body()
                .send(text.as_bytes()),
            ("POST", None) => {
                self.agent.post(&url).header("Authorization", &auth).send(&[] as &[u8])
            }
            ("POST", Some(text)) => self
                .agent
                .post(&url)
                .header("Authorization", &auth)
                .content_type("application/json")
                .send(text.as_bytes()),
            ("PUT", None) => self.agent.put(&url).header("Authorization", &auth).send(&[] as &[u8]),
            ("PUT", Some(text)) => self
                .agent
                .put(&url)
                .header("Authorization", &auth)
                .content_type("application/json")
                .send(text.as_bytes()),
            ("PATCH", None) => {
                self.agent.patch(&url).header("Authorization", &auth).send(&[] as &[u8])
            }
            ("PATCH", Some(text)) => self
                .agent
                .patch(&url)
                .header("Authorization", &auth)
                .content_type("application/json")
                .send(text.as_bytes()),
            ("DELETE", None) => self.agent.delete(&url).header("Authorization", &auth).call(),
            ("DELETE", Some(text)) => self
                .agent
                .delete(&url)
                .header("Authorization", &auth)
                .header("Content-Type", "application/json")
                .force_send_body()
                .send(text.as_bytes()),
            (other, _) => {
                return Err(Attempt::Answer(CliError::Other(format!(
                    "unsupported HTTP method {other}"
                ))));
            }
        };

        let mut response = response.map_err(Attempt::NoReply)?;

        let status = response.status().as_u16();
        // A body that cannot be read is a failed request, never an empty answer: half an answer
        // is not an answer (#328).
        let body_bytes = response.body_mut().read_to_vec().map_err(Attempt::NoReply)?;
        if status >= 400 {
            // The API answers with `{ "error": ..., "message": ... }`; the body is kept whole.
            let text = String::from_utf8_lossy(&body_bytes);
            let body = serde_json::from_str::<serde_json::Value>(&text).ok();
            let message = body
                .as_ref()
                .and_then(|v| v.get("message").and_then(|m| m.as_str()).map(str::to_string))
                .unwrap_or_else(|| text.into_owned());
            return Err(Attempt::Answer(CliError::Api { status, message, body }));
        }
        Ok(body_bytes)
    }
}

/// The API the commands talk to.
///
/// [`Client`] is the real one. The trait exists so the commands can be tested without a
/// daemon: the tests answer with a fake and check what was asked for.
pub trait Api {
    /// Sends a request and returns the body.
    fn call(&self, method: &str, path: &str, body: Option<&str>) -> Result<serde_json::Value, CliError>;

    /// Sends a GET and returns the body's bytes, for a binary route such as an effect
    /// thumbnail. A fake that does not answer binary routes keeps compiling and refuses.
    fn bytes(&self, _path: &str) -> Result<Vec<u8>, CliError> {
        Err(CliError::Other("this API client cannot read a binary answer".to_string()))
    }
}

impl Api for Client {
    fn call(&self, method: &str, path: &str, body: Option<&str>) -> Result<serde_json::Value, CliError> {
        self.request(method, path, body)
    }

    fn bytes(&self, path: &str) -> Result<Vec<u8>, CliError> {
        Client::bytes(self, path)
    }
}

/// What a command prints.
#[derive(Debug, Clone, PartialEq)]
pub enum Output {
    /// The JSON answer, printed with `--json`.
    Json(serde_json::Value),
    /// The text the command prints.
    Text(String),
}

/// A client built on its first request, so a problem with a local file, a property or a run id
/// is reported before the daemon is looked for and before the API token is read.
pub struct LazyClient<'a> {
    base: Option<&'a str>,
    limit: Option<Duration>,
    client: std::cell::OnceCell<Client>,
}

impl<'a> LazyClient<'a> {
    /// A client for `base`, or for the default address. Nothing is read or connected yet.
    pub fn new(base: Option<&'a str>) -> Self {
        Self { base, limit: None, client: std::cell::OnceCell::new() }
    }

    /// Gives up on an answer after `limit`, for a command that has another way when there is none.
    pub fn with_limit(mut self, limit: Duration) -> Self {
        self.limit = Some(limit);
        self
    }
}

impl LazyClient<'_> {
    /// The client, built now when this is its first use.
    pub(super) fn client(&self) -> Result<&Client, CliError> {
        if self.client.get().is_none() {
            let mut built = Client::new(self.base)?;
            if let Some(limit) = self.limit {
                built.agent = bounded_agent_with(CONNECT_TIMEOUT, limit);
            }
            let _ = self.client.set(built);
        }
        self.client.get().ok_or_else(|| CliError::Other("the client could not be built".to_string()))
    }
}

impl Api for LazyClient<'_> {
    fn call(&self, method: &str, path: &str, body: Option<&str>) -> Result<serde_json::Value, CliError> {
        self.client()?.request(method, path, body)
    }

    fn bytes(&self, path: &str) -> Result<Vec<u8>, CliError> {
        if self.client.get().is_none() {
            let built = Client::new(self.base)?;
            let _ = self.client.set(built);
        }
        match self.client.get() {
            Some(client) => Client::bytes(client, path),
            None => Err(CliError::Other("the client could not be built".to_string())),
        }
    }
}
