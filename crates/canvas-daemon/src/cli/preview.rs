//! `canvas-rgb preview ...`: the three live previews, read off their WebSockets (#831).
//!
//! The base URL and the token come from a [`Client`], so the port is checked and the token read
//! in one place. The preview routes take the token in the query only (`api/preview.rs`; a
//! browser cannot set a header on a handshake), so the URL is never printed or put in an error.

use super::*;

use std::cell::Cell;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::rc::Rc;
use std::time::Instant;

use canvas_proto::api::routes;
use tungstenite::client::IntoClientRequest as _;
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::protocol::{CloseFrame, WebSocketConfig};
use tungstenite::{Message, WebSocket};

/// The longest the daemon may take to answer the handshake, or to send the next frame.
pub const PREVIEW_FRAME_LIMIT: Duration = Duration::from_secs(10);

/// The longest the command waits for the daemon to answer its close.
const CLOSE_LIMIT: Duration = Duration::from_secs(1);

/// The largest picture: the whole 320x200 canvas behind its width and height.
const PICTURE_MAX_BYTES: usize = 4 + (canvas_proto::CANVAS_WIDTH * canvas_proto::CANVAS_HEIGHT * 3) as usize;

/// The largest message of the light feed: 1 MiB, far above the LEDs a PC carries.
const LIGHTS_MAX_BYTES: usize = 1 << 20;

/// The most of a refusal's body that is read.
const REFUSAL_MAX_BYTES: usize = 64 * 1024;

/// `canvas-rgb preview ...`
#[derive(Debug, Subcommand)]
pub enum PreviewCommand {
    /// Save pictures of the first group that plays something, or of the stack preview, as PNGs. A
    /// pattern has no picture.
    Effect(PreviewEffectArgs),
    /// Print the colour of every LED.
    Lights(PreviewLightsArgs),
    /// Save pictures of one group of the active scene. The daemon keeps one group preview open,
    /// so this can interrupt the one open in the app.
    Group(PreviewGroupArgs),
}

/// `canvas-rgb preview effect --out <dir> [--frames <n>] [--stack]`
#[derive(Debug, Args)]
pub struct PreviewEffectArgs {
    /// How many pictures to save before the command stops.
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=100_000))]
    pub frames: u32,
    /// The folder for the PNGs, made when it is missing. A file already there is not written over.
    #[arg(long, value_name = "DIR")]
    pub out: String,
    /// Read the stack preview engine, which no light shows, instead of the scene.
    #[arg(long)]
    pub stack: bool,
}

/// `canvas-rgb preview lights [--frames <n>]`
#[derive(Debug, Args)]
pub struct PreviewLightsArgs {
    /// How many frames of LED colours to read before the command stops.
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=100_000))]
    pub frames: u32,
}

/// `canvas-rgb preview group <group> --out <dir> [--frames <n>]`
#[derive(Debug, Args)]
pub struct PreviewGroupArgs {
    /// The group's id or name in the active scene.
    pub group: String,
    /// How many pictures of the group to save before the command stops.
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=100_000))]
    pub frames: u32,
    /// The folder for the group's PNGs, made when it is missing. A file already there is kept.
    #[arg(long, value_name = "DIR")]
    pub out: String,
}

/// An [`Api`] that can also say where its WebSockets go.
pub trait PreviewEndpoint: Api {
    /// The base URL and the token, both already checked: see [`Client::new`].
    fn endpoint(&self) -> Result<(&str, &str), CliError>;

    /// The longest to wait for the handshake and for each frame.
    fn frame_limit(&self) -> Duration {
        PREVIEW_FRAME_LIMIT
    }
}

impl PreviewEndpoint for Client {
    fn endpoint(&self) -> Result<(&str, &str), CliError> {
        Ok((&self.base, &self.token))
    }
}

impl PreviewEndpoint for LazyClient<'_> {
    fn endpoint(&self) -> Result<(&str, &str), CliError> {
        self.client()?.endpoint()
    }
}

/// The socket with a deadline over all its reads, so a daemon that sends a byte or a ping now
/// and then cannot keep the command waiting.
struct Timed {
    stream: TcpStream,
    deadline: Rc<Cell<Instant>>,
}

impl Read for Timed {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let left = self.deadline.get().saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        self.stream.set_read_timeout(Some(left))?;
        // Windows says `TimedOut`, others `WouldBlock`, which tungstenite would take as "not yet".
        self.stream.read(buf).map_err(|e| match e.kind() {
            std::io::ErrorKind::WouldBlock => std::io::ErrorKind::TimedOut.into(),
            _ => e,
        })
    }
}

impl Write for Timed {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.stream.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.stream.flush()
    }
}

/// The loopback addresses `base` names, and its `host:port`. Nothing else is ever connected to.
fn loopback_addresses(base: &str) -> Result<(Vec<SocketAddr>, &str), CliError> {
    let refused =
        || CliError::NotTrusted(peer::Refusal::NotLoopback { base: base.to_string() }.message());
    let authority = base.strip_prefix("http://").ok_or_else(refused)?.split('/').next().unwrap_or_default();
    let (host, port) = authority.rsplit_once(':').ok_or_else(refused)?;
    let port: u16 = port.parse().map_err(|_| refused())?;
    let ips: Vec<IpAddr> = if host.eq_ignore_ascii_case("localhost") {
        vec![Ipv4Addr::LOCALHOST.into(), Ipv6Addr::LOCALHOST.into()]
    } else {
        let host = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host);
        vec![host.parse().map_err(|_| refused())?]
    };
    if !ips.iter().all(IpAddr::is_loopback) {
        return Err(refused());
    }
    Ok((ips.into_iter().map(|ip| SocketAddr::new(ip, port)).collect(), authority))
}

/// Connects as [`Client::request`] does: a failed connect sent nothing, so it is tried again.
fn connect(addresses: &[SocketAddr], base: &str) -> Result<TcpStream, CliError> {
    for attempt in 1..=CONNECT_ATTEMPTS {
        for address in addresses {
            if let Ok(stream) = TcpStream::connect_timeout(address, CONNECT_TIMEOUT) {
                return Ok(stream);
            }
        }
        if attempt < CONNECT_ATTEMPTS {
            std::thread::sleep(CONNECT_RETRY_PAUSE);
        }
    }
    Err(CliError::NotRunning(base.to_string()))
}

/// The refusal of a handshake, as the other commands report one: the status, and the body whole.
fn refusal(response: tungstenite::handshake::client::Response, rest: &mut Timed) -> CliError {
    let status = response.status().as_u16();
    let length: usize = response
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    // tungstenite hands over only what arrived with the head; the rest is still on the socket.
    let mut body = response.into_body().unwrap_or_default();
    let mut chunk = [0u8; 1024];
    while body.len() < length.min(REFUSAL_MAX_BYTES) {
        match rest.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => body.extend_from_slice(&chunk[..n]),
        }
    }
    let text = String::from_utf8_lossy(&body).into_owned();
    let body = serde_json::from_str::<serde_json::Value>(&text).ok();
    let message = body
        .as_ref()
        .and_then(|v| v.get("message").and_then(|m| m.as_str()).map(str::to_string))
        .unwrap_or(text);
    CliError::Api { status, message, body }
}

/// How one stream ends early, in words.
struct Stream<'a> {
    socket: WebSocket<&'a mut Timed>,
    deadline: Rc<Cell<Instant>>,
    limit: Duration,
    /// What a person can do when nothing arrives.
    idle: &'static str,
    wanted: u32,
    read: u32,
}

impl Stream<'_> {
    /// The next text or binary message. Every way the stream can end first is an error.
    fn next(&mut self) -> Result<Message, CliError> {
        use tungstenite::Error;
        let after = format!("after {} of {} frames", self.read, self.wanted);
        loop {
            return Err(match self.socket.read() {
                Ok(message @ (Message::Binary(_) | Message::Text(_))) => return Ok(message),
                Ok(Message::Close(Some(close))) => CliError::Other(format!(
                    "the daemon closed the preview {after}: {} {}",
                    u16::from(close.code),
                    close.reason.as_str()
                )),
                Ok(Message::Close(None)) => CliError::Other(format!("the daemon closed the preview {after}")),
                Ok(_) => continue,
                Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::TimedOut => CliError::NoAnswer(format!(
                    "the preview sent nothing within {} ({after}): {}",
                    limit_text(Some(self.limit)),
                    self.idle
                )),
                Err(Error::Capacity(e)) => {
                    CliError::Other(format!("the preview sent a frame larger than the format allows: {e}"))
                }
                Err(e) => CliError::Other(format!("the preview ended {after}: {e}")),
            });
        }
    }

    /// One frame is done: the next one gets the whole limit again.
    fn counted(&mut self) {
        self.read += 1;
        self.deadline.set(Instant::now() + self.limit);
    }

    /// Says goodbye, and gives the daemon a moment to say it back.
    fn close(mut self) {
        self.deadline.set(Instant::now() + CLOSE_LIMIT);
        if self.socket.close(Some(CloseFrame { code: CloseCode::Normal, reason: "".into() })).is_ok() {
            while self.socket.read().is_ok() {}
        }
    }
}

/// Opens one preview socket, hands it to `read`, and closes it after its frames.
fn stream<T>(
    api: &dyn PreviewEndpoint,
    path_and_query: (&str, &str),
    max_bytes: usize,
    idle: &'static str,
    frames: u32,
    read: impl FnOnce(&mut Stream) -> Result<T, CliError>,
) -> Result<T, CliError> {
    let (base, token) = api.endpoint()?;
    let limit = api.frame_limit();
    let (addresses, authority) = loopback_addresses(base)?;
    let (path, query) = path_and_query;
    let request = format!(
        "ws://{authority}{path}?{}={}{query}",
        canvas_proto::consts::PREVIEW_TOKEN_QUERY,
        path_segment(token)
    )
    .into_client_request()
    .map_err(|_| CliError::Other(format!("the preview address of {base} is not valid")))?;

    let tcp = connect(&addresses, base)?;
    tcp.set_write_timeout(Some(limit))?;
    let deadline = Rc::new(Cell::new(Instant::now() + limit));
    let mut timed = Timed { stream: tcp, deadline: Rc::clone(&deadline) };
    let config =
        WebSocketConfig::default().max_message_size(Some(max_bytes)).max_frame_size(Some(max_bytes));
    let socket = match tungstenite::client::client_with_config(request, &mut timed, Some(config)) {
        Ok((socket, _)) => Ok(socket),
        Err(tungstenite::HandshakeError::Failure(e)) => Err(Some(e)),
        Err(tungstenite::HandshakeError::Interrupted(_)) => Err(None),
    };
    let socket = match socket {
        Ok(socket) => socket,
        Err(Some(tungstenite::Error::Http(response))) => return Err(refusal(*response, &mut timed)),
        Err(Some(tungstenite::Error::Io(e))) if e.kind() == std::io::ErrorKind::TimedOut => {
            return Err(CliError::NoAnswer(format!(
                "the daemon did not answer within {} ({base})",
                limit_text(Some(limit))
            )))
        }
        Err(Some(e)) => return Err(CliError::Other(format!("could not open the preview: {e}"))),
        Err(None) => return Err(CliError::Other("could not open the preview".to_string())),
    };
    let mut stream = Stream { socket, deadline, limit, idle, wanted: frames, read: 0 };
    let result = read(&mut stream)?;
    // Only a stream that ended well is closed: after a refused frame tungstenite must not read
    // again (0.29 asserts), and every other failure has no daemon left to say goodbye to.
    stream.close();
    Ok(result)
}

/// The file the picture `index` goes to.
fn frame_path(out: &str, index: u32) -> String {
    std::path::Path::new(out).join(format!("frame_{index:05}.png")).to_string_lossy().into_owned()
}

/// One picture message: `u16 LE width, u16 LE height, width*height*3 RGB bytes`.
fn picture(bytes: &[u8]) -> Result<(u32, u32, &[u8]), CliError> {
    let bad = || CliError::Other(format!("the preview sent a picture of the wrong size: {} bytes", bytes.len()));
    let [w0, w1, h0, h1, rgb @ ..] = bytes else { return Err(bad()) };
    let width = u32::from(u16::from_le_bytes([*w0, *w1]));
    let height = u32::from(u16::from_le_bytes([*h0, *h1]));
    if width == 0 || height == 0 || rgb.len() as u64 != u64::from(width) * u64::from(height) * 3 {
        return Err(bad());
    }
    Ok((width, height, rgb))
}

/// Reads `frames` pictures of one stream into PNGs in `out`, and says which files it wrote.
fn pictures(
    api: &dyn PreviewEndpoint,
    path_and_query: (&str, &str),
    idle: &'static str,
    frames: u32,
    out: &str,
    json: bool,
) -> Result<Output, CliError> {
    // Before the socket opens: a group preview would interrupt the app's only to fail here.
    if let Some(taken) = (0..frames).map(|i| frame_path(out, i)).find(|p| std::path::Path::new(p).exists()) {
        return Err(CliError::Other(format!("{taken} already exists; pick another folder")));
    }
    let files = stream(api, path_and_query, PICTURE_MAX_BYTES, idle, frames, |stream| {
        let mut files = Vec::new();
        for index in 0..frames {
            let Message::Binary(bytes) = stream.next()? else {
                return Err(CliError::Other("the preview sent text where a picture belongs".to_string()));
            };
            let (width, height, rgb) = picture(&bytes)?;
            std::fs::create_dir_all(out).map_err(|e| CliError::Other(format!("could not create {out}: {e}")))?;
            let path = frame_path(out, index);
            // The empty file claims the name, so a file that appeared meanwhile is not written over.
            write_new_file(&path, &[])?;
            write_png(&path, width, height, rgb)?;
            let size = std::fs::metadata(&path)?.len();
            files.push((path, width, height, size));
            stream.counted();
        }
        Ok(files)
    })?;
    Ok(if json {
        let files: Vec<serde_json::Value> = files
            .iter()
            .map(|(file, width, height, bytes)| {
                serde_json::json!({ "file": file, "width": width, "height": height, "bytes": bytes })
            })
            .collect();
        Output::Json(serde_json::json!({ "files": files }))
    } else {
        Output::Text(
            files.iter().map(|(f, w, h, b)| format!("wrote {f} ({w}x{h}, {b} bytes)\n")).collect(),
        )
    })
}

/// `canvas-rgb preview effect`.
pub fn preview_effect(api: &dyn PreviewEndpoint, args: &PreviewEffectArgs, json: bool) -> Result<Output, CliError> {
    let (query, idle) = if args.stack {
        ("&stack=1", "no stack preview is playing, or the lighting is paused (see `canvas-rgb status`)")
    } else {
        // The first group in the scene's order that plays something; a pattern has no picture.
        ("", "the lighting is paused, nothing plays, or the first group that plays has a pattern, which has no picture; `preview lights` shows every LED")
    };
    pictures(api, (routes::PREVIEW, query), idle, args.frames, &args.out, json)
}

/// `canvas-rgb preview group <group>`. The group resolves in the active scene by id and then by
/// name; a word that is neither goes to the daemon as it is, which refuses it.
pub fn preview_group(api: &dyn PreviewEndpoint, args: &PreviewGroupArgs, json: bool) -> Result<Output, CliError> {
    let list = api.call("GET", routes::SCENES, None)?;
    let active = list.get("active").and_then(|v| v.as_str()).unwrap_or_default();
    let groups = list
        .get("scenes")
        .and_then(|v| v.as_array())
        .and_then(|scenes| scenes.iter().find(|s| str_of(s, "id") == active))
        .and_then(|scene| scene.get("groups"))
        .and_then(|v| v.as_array())
        .map(Vec::as_slice)
        .unwrap_or_default();
    let named: Vec<&serde_json::Value> =
        groups.iter().filter(|g| str_of(g, "name").eq_ignore_ascii_case(&args.group)).collect();
    let id = match named.as_slice() {
        _ if groups.iter().any(|g| str_of(g, "id") == args.group) => args.group.as_str(),
        [one] => str_of(one, "id"),
        [] => args.group.as_str(),
        many => {
            let ids: Vec<String> =
                many.iter().map(|g| format!("{} ({})", str_of(g, "id"), str_of(g, "name"))).collect();
            return Err(CliError::Other(format!(
                "{} names {} groups in the active scene: {}; name one of them by its id",
                args.group,
                many.len(),
                ids.join(", ")
            )));
        }
    };
    let query = format!("&{}={}", canvas_proto::consts::GROUP_PREVIEW_QUERY, path_segment(id));
    let idle = "nothing is playing, or the lighting is paused (see `canvas-rgb status`)";
    pictures(api, (routes::PREVIEW_GROUP, &query), idle, args.frames, &args.out, json)
}

/// The light ids by the index the feed's binary messages use.
fn light_index(text: &str) -> Result<BTreeMap<u16, String>, CliError> {
    serde_json::from_str::<BTreeMap<String, String>>(text)
        .ok()
        .and_then(|map| map.into_iter().map(|(i, id)| Some((i.parse().ok()?, id))).collect())
        .ok_or_else(|| CliError::Other("the light preview sent an index that cannot be read".to_string()))
}

/// One frame of the light feed: per light a `u16 LE` index, a `u16 LE` LED count and the RGB
/// triples, as `#rrggbb` by light id.
fn light_frame(mut bytes: &[u8], index: &BTreeMap<u16, String>) -> Result<BTreeMap<String, Vec<String>>, CliError> {
    let bad = || CliError::Other("the light preview sent a frame that is cut short or names no light".to_string());
    let mut lights = BTreeMap::new();
    while !bytes.is_empty() {
        let [i0, i1, c0, c1, rest @ ..] = bytes else { return Err(bad()) };
        let id = index.get(&u16::from_le_bytes([*i0, *i1])).ok_or_else(bad)?;
        let length = usize::from(u16::from_le_bytes([*c0, *c1])) * 3;
        if rest.len() < length {
            return Err(bad());
        }
        let (colours, rest) = rest.split_at(length);
        let colours = colours.chunks(3).map(|c| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])).collect();
        lights.insert(id.clone(), colours);
        bytes = rest;
    }
    Ok(lights)
}

/// `canvas-rgb preview lights`.
pub fn preview_lights(api: &dyn PreviewEndpoint, args: &PreviewLightsArgs, json: bool) -> Result<Output, CliError> {
    let idle = "nothing is playing, or the lighting is paused (see `canvas-rgb status`)";
    let target = (routes::PREVIEW_LIGHTS, "");
    let frames = stream(api, target, LIGHTS_MAX_BYTES, idle, args.frames, |stream| {
        let mut index = BTreeMap::new();
        let mut frames = Vec::new();
        while frames.len() < args.frames as usize {
            match stream.next()? {
                Message::Text(text) => index = light_index(text.as_str())?,
                Message::Binary(bytes) => {
                    frames.push(light_frame(&bytes, &index)?);
                    stream.counted();
                }
                _ => {}
            }
        }
        Ok(frames)
    })?;
    if json {
        let frames: Vec<serde_json::Value> =
            frames.iter().map(|lights| serde_json::json!({ "lights": lights })).collect();
        return Ok(Output::Json(serde_json::json!({ "frames": frames })));
    }
    let mut text = String::new();
    for (n, lights) in frames.iter().enumerate() {
        if frames.len() > 1 {
            text.push_str(&format!("frame {}\n", n + 1));
        }
        for (id, colours) in lights {
            text.push_str(&format!("{id}  {}\n", colours.join(" ")));
        }
    }
    Ok(Output::Text(text))
}

/// Runs one `canvas-rgb preview` command.
pub fn run_previews(api: &dyn PreviewEndpoint, command: &PreviewCommand, json: bool) -> Result<Output, CliError> {
    match command {
        PreviewCommand::Effect(args) => preview_effect(api, args, json),
        PreviewCommand::Lights(args) => preview_lights(api, args, json),
        PreviewCommand::Group(args) => preview_group(api, args, json),
    }
}
