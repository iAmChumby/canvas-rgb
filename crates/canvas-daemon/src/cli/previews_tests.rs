//! `canvas-rgb preview ...` against a WebSocket server on a loopback port 0.

use super::*;

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::Mutex;
use std::thread::JoinHandle;

use clap::Parser;
use serde_json::{json, Value};
use tungstenite::handshake::server::{Request, Response};
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::protocol::CloseFrame;
use tungstenite::{Message, WebSocket};

const TOKEN: &str = "0123456789abcdef0123456789abcdef";

/// The CLI's endpoint, pointed at a test server.
struct Fake {
    base: String,
    limit: Duration,
    scenes: Value,
    calls: Mutex<Vec<(String, String, Option<String>)>>,
}

impl Fake {
    fn at(base: &str) -> Self {
        Self {
            base: base.to_string(),
            limit: Duration::from_secs(20),
            scenes: json!({
                "active": "main",
                "scenes": [
                    { "id": "other", "name": "Other", "groups": [{ "id": "g9", "name": "Desk" }] },
                    { "id": "main", "name": "Main", "groups": [
                        { "id": "g1", "name": "Desk" },
                        { "id": "g2", "name": "Twin" },
                        { "id": "g3", "name": "twin" },
                    ] },
                ],
            }),
            calls: Mutex::new(Vec::new()),
        }
    }

    fn quick(base: &str) -> Self {
        Self { limit: Duration::from_millis(400), ..Self::at(base) }
    }
}

impl Api for Fake {
    fn call(&self, method: &str, path: &str, body: Option<&str>) -> Result<Value, CliError> {
        self.calls.lock().unwrap().push((method.into(), path.into(), body.map(str::to_string)));
        Ok(self.scenes.clone())
    }
}

impl PreviewEndpoint for Fake {
    fn endpoint(&self) -> Result<(&str, &str), CliError> {
        Ok((&self.base, TOKEN))
    }

    fn frame_limit(&self) -> Duration {
        self.limit
    }
}

fn listen() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    (listener, base)
}

/// A WebSocket server for one socket: `script` sends what it likes. The receiver answers the
/// path and query of the handshake.
fn server(
    script: impl FnOnce(&mut WebSocket<TcpStream>) + Send + 'static,
) -> (String, mpsc::Receiver<String>, JoinHandle<()>) {
    let (listener, base) = listen();
    let (tx, rx) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        #[allow(clippy::result_large_err)]
        let record = |request: &Request, response: Response| {
            tx.send(request.uri().to_string()).unwrap();
            Ok(response)
        };
        let mut socket = tungstenite::accept_hdr(stream, record).unwrap();
        script(&mut socket);
    });
    (base, rx, thread)
}

/// Reads until the client's close, and answers the code it sent.
fn closed_by_client(socket: &mut WebSocket<TcpStream>) -> u16 {
    loop {
        match socket.read() {
            Ok(Message::Close(Some(close))) => return close.code.into(),
            Ok(_) => {}
            Err(e) => panic!("the client did not close cleanly: {e}"),
        }
    }
}

/// A server that reads the request and writes `answer` in two halves, then holds the socket.
fn raw_server(answer: String) -> (String, JoinHandle<()>) {
    let (listener, base) = listen();
    let thread = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte).unwrap();
            head.push(byte[0]);
        }
        let (first, rest) = answer.as_bytes().split_at(answer.len() * 3 / 4);
        stream.write_all(first).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        let _ = stream.write_all(rest);
        // Held until the client goes away.
        let _ = stream.read(&mut byte);
    });
    (base, thread)
}

fn refusal_answer(status: &str, code: &str, message: &str) -> String {
    let body = json!({ "error": code, "message": message }).to_string();
    format!("HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}", body.len())
}

fn picture_message(width: u16, height: u16, shade: u8) -> Message {
    let mut bytes = width.to_le_bytes().to_vec();
    bytes.extend(height.to_le_bytes());
    bytes.extend(std::iter::repeat_n(shade, usize::from(width) * usize::from(height) * 3));
    Message::binary(bytes)
}

/// A temporary folder, removed when it is dropped.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("canvas-rgb-preview-cli-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        Self(path)
    }

    fn arg(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn effect(frames: u32, out: &str, stack: bool) -> PreviewEffectArgs {
    PreviewEffectArgs { frames, out: out.into(), stack }
}

fn read_png(path: &std::path::Path) -> (u32, u32, Vec<u8>) {
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()));
    let mut reader = decoder.read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut pixels).unwrap();
    pixels.truncate(info.buffer_size());
    (info.width, info.height, pixels)
}

fn text_of(output: Output) -> String {
    match output {
        Output::Text(text) => text,
        other => panic!("not text: {other:?}"),
    }
}

fn json_of(output: Output) -> Value {
    match output {
        Output::Json(value) => value,
        other => panic!("not JSON: {other:?}"),
    }
}

fn parse(words: &str) -> Result<PreviewCommand, clap::Error> {
    let cli = Cli::try_parse_from(format!("canvas-rgb preview {words}").split(' '))?;
    match cli.command {
        Command::Preview(command) => Ok(command),
        other => panic!("not preview: {other:?}"),
    }
}

#[test]
fn the_three_commands_parse() {
    let Ok(PreviewCommand::Effect(args)) = parse("effect --out shots") else { panic!("effect") };
    assert_eq!((args.frames, args.out.as_str(), args.stack), (1, "shots", false));
    let Ok(PreviewCommand::Effect(args)) = parse("effect --frames 3 --out d --stack") else { panic!("stack") };
    assert_eq!((args.frames, args.stack), (3, true));
    let Ok(PreviewCommand::Lights(args)) = parse("lights") else { panic!("lights") };
    assert_eq!(args.frames, 1);
    let Ok(PreviewCommand::Group(args)) = parse("group Desk --frames 2 --out d") else { panic!("group") };
    assert_eq!((args.group.as_str(), args.frames, args.out.as_str()), ("Desk", 2, "d"));
    for wrong in ["effect", "group Desk", "group --out d", "lights --frames 0", "effect --out d --frames 0"] {
        assert!(parse(wrong).is_err(), "{wrong} must be refused");
    }
}

#[test]
fn the_help_of_preview_group_says_it_can_interrupt_the_apps() {
    let help = parse("group --help").unwrap_err().to_string();
    assert!(help.contains("can interrupt the one open in the app"), "{help}");
}

#[test]
fn effect_saves_each_picture_and_closes_the_socket() {
    let (tx, closed) = mpsc::channel();
    let (base, uri, server) = server(move |socket| {
        socket.send(Message::Ping(Vec::new().into())).unwrap();
        socket.send(picture_message(2, 1, 7)).unwrap();
        socket.send(picture_message(2, 1, 9)).unwrap();
        tx.send(closed_by_client(socket)).unwrap();
    });
    let out = Folder::new("effect");
    let text = text_of(preview_effect(&Fake::at(&base), &effect(2, &out.arg(), false), false).unwrap());
    server.join().unwrap();

    assert_eq!(uri.recv().unwrap(), format!("/api/v1/preview?token={TOKEN}"));
    assert_eq!(closed.recv().unwrap(), 1000);
    assert!(text.contains("frame_00000.png (2x1, ") && text.contains("frame_00001.png (2x1, "), "{text}");
    assert!(!text.contains(TOKEN));
    assert_eq!(read_png(&out.0.join("frame_00000.png")), (2, 1, vec![7; 6]));
    assert_eq!(read_png(&out.0.join("frame_00001.png")), (2, 1, vec![9; 6]));
}

#[test]
fn stack_is_asked_for_and_json_lists_the_files_with_their_sizes() {
    let (base, uri, server) = server(|socket| {
        socket.send(picture_message(4, 2, 1)).unwrap();
        closed_by_client(socket);
    });
    let out = Folder::new("stack");
    let answer = json_of(preview_effect(&Fake::at(&base), &effect(1, &out.arg(), true), true).unwrap());
    server.join().unwrap();

    assert_eq!(uri.recv().unwrap(), format!("/api/v1/preview?token={TOKEN}&stack=1"));
    let file = out.0.join("frame_00000.png");
    let size = std::fs::metadata(&file).unwrap().len();
    assert_eq!(
        answer,
        json!({ "files": [{ "file": file.to_string_lossy(), "width": 4, "height": 2, "bytes": size }] })
    );
}

#[test]
fn a_file_already_there_is_refused_before_anything_is_opened() {
    let out = Folder::new("taken");
    std::fs::create_dir_all(&out.0).unwrap();
    std::fs::write(out.0.join("frame_00001.png"), b"mine").unwrap();
    // Nothing listens there: a connect would answer "not running" instead.
    let fake = Fake::at("http://127.0.0.1:1");
    let error = preview_effect(&fake, &effect(2, &out.arg(), false), false).unwrap_err();
    assert!(error.to_string().contains("frame_00001.png already exists"), "{error}");
    assert_eq!(error.exit_code(), 1);
    assert_eq!(std::fs::read(out.0.join("frame_00001.png")).unwrap(), b"mine");
    assert!(!out.0.join("frame_00000.png").exists());
}

#[test]
fn lights_print_one_line_per_light_and_json_holds_every_frame() {
    fn script(socket: &mut WebSocket<TcpStream>) {
        socket.send(Message::text(r##"{"0":"a#z0","1":"b#z0"}"##)).unwrap();
        // b: two LEDs; a: one.
        socket.send(Message::binary(vec![1, 0, 2, 0, 255, 0, 0, 0, 255, 0, 0, 0, 1, 0, 1, 2, 3])).unwrap();
        // The index is sent again when the lights change.
        socket.send(Message::text(r##"{"0":"c#z0"}"##)).unwrap();
        socket.send(Message::binary(vec![0, 0, 1, 0, 16, 32, 48])).unwrap();
        closed_by_client(socket);
    }
    let args = PreviewLightsArgs { frames: 2 };

    let (base, uri, one) = server(script);
    let answer = json_of(preview_lights(&Fake::at(&base), &args, true).unwrap());
    one.join().unwrap();
    assert_eq!(uri.recv().unwrap(), format!("/api/v1/preview/lights?token={TOKEN}"));
    assert_eq!(
        answer,
        json!({ "frames": [
            { "lights": { "a#z0": ["#010203"], "b#z0": ["#ff0000", "#00ff00"] } },
            { "lights": { "c#z0": ["#102030"] } },
        ] })
    );

    let (base, _uri, two) = server(script);
    let text = text_of(preview_lights(&Fake::at(&base), &args, false).unwrap());
    two.join().unwrap();
    assert_eq!(text, "frame 1\na#z0  #010203\nb#z0  #ff0000 #00ff00\nframe 2\nc#z0  #102030\n");
}

#[test]
fn a_light_frame_that_is_cut_short_or_names_no_light_is_refused() {
    for bytes in [vec![0, 0, 2, 0, 1, 2, 3], vec![5, 0, 0, 0], vec![0, 0, 1]] {
        let (base, _uri, server) = server(move |socket| {
            socket.send(Message::text(r##"{"0":"a#z0"}"##)).unwrap();
            socket.send(Message::binary(bytes)).unwrap();
            let _ = socket.read();
        });
        let error = preview_lights(&Fake::at(&base), &PreviewLightsArgs { frames: 1 }, false).unwrap_err();
        server.join().unwrap();
        assert!(error.to_string().contains("cut short or names no light"), "{error}");
        assert_eq!(error.exit_code(), 1);
    }
}

#[test]
fn a_picture_that_is_too_short_or_the_wrong_size_is_refused() {
    for bytes in [vec![1, 0, 1], vec![2, 0, 1, 0, 9, 9, 9], vec![0, 0, 0, 0]] {
        let length = bytes.len();
        let (base, _uri, server) = server(move |socket| {
            socket.send(Message::binary(bytes)).unwrap();
            let _ = socket.read();
        });
        let out = Folder::new("short");
        let error = preview_effect(&Fake::at(&base), &effect(1, &out.arg(), false), false).unwrap_err();
        server.join().unwrap();
        assert_eq!(error.to_string(), format!("the preview sent a picture of the wrong size: {length} bytes"));
        assert!(!out.0.exists(), "nothing is made for a refused picture");
    }
}

#[test]
fn a_frame_over_the_formats_size_is_refused_by_the_socket() {
    let (base, _uri, server) = server(|socket| {
        // One byte more than 320x200 pixels and the header. The client stops at the length.
        let _ = socket.send(Message::binary(vec![0u8; 4 + 320 * 200 * 3 + 1]));
        let _ = socket.read();
    });
    let out = Folder::new("large");
    let error = preview_effect(&Fake::at(&base), &effect(1, &out.arg(), false), false).unwrap_err();
    assert!(error.to_string().contains("larger than the format allows"), "{error}");
    server.join().unwrap();
}

#[test]
fn a_server_that_never_answers_ends_at_the_limit() {
    let (listener, base) = listen();
    let out = Folder::new("mute");
    // Without the limit the command would never return: the message says which one ran out.
    let error = preview_effect(&Fake::quick(&base), &effect(1, &out.arg(), false), false).unwrap_err();
    assert_eq!(error.to_string(), format!("the daemon did not answer within 400 ms ({base})"));
    assert_eq!(error.exit_code(), 2);
    drop(listener);
}

#[test]
fn a_stream_that_goes_silent_ends_at_the_limit_even_when_it_pings() {
    for pings in [false, true] {
        let (base, _uri, server) = server(move |socket| {
            socket.send(picture_message(1, 1, 0)).unwrap();
            while pings && socket.send(Message::Ping(Vec::new().into())).is_ok() {
                std::thread::sleep(Duration::from_millis(50));
            }
            while socket.read().is_ok() {}
        });
        let out = Folder::new("silent");
        let error = preview_effect(&Fake::quick(&base), &effect(3, &out.arg(), true), false).unwrap_err();
        let text = error.to_string();
        assert!(text.contains("sent nothing within 400 ms (after 1 of 3 frames)"), "pings = {pings}: {text}");
        assert!(text.contains("no stack preview is playing"), "{text}");
        assert_eq!(error.exit_code(), 2);
        assert!(out.0.join("frame_00000.png").exists(), "the picture that arrived is kept");
        server.join().unwrap();
    }
}

#[test]
fn a_stream_the_daemon_closes_early_shows_its_reason() {
    let (base, _uri, one) = server(|socket| {
        let close = CloseFrame { code: CloseCode::Again, reason: "another group preview took over".into() };
        socket.close(Some(close)).unwrap();
        while socket.read().is_ok() {}
    });
    let out = Folder::new("closed");
    let args = PreviewGroupArgs { group: "g1".into(), frames: 2, out: out.arg() };
    let error = preview_group(&Fake::at(&base), &args, false).unwrap_err();
    one.join().unwrap();
    assert_eq!(
        error.to_string(),
        "the daemon closed the preview after 0 of 2 frames: 1013 another group preview took over"
    );
    assert_eq!(error.exit_code(), 1);

    // And a socket that is simply dropped.
    let (base, _uri, two) = server(|_| {});
    let error = preview_lights(&Fake::at(&base), &PreviewLightsArgs { frames: 1 }, false).unwrap_err();
    two.join().unwrap();
    assert!(error.to_string().starts_with("the preview ended after 0 of 1 frames: "), "{error}");
    assert_eq!(error.exit_code(), 1);
}

#[test]
fn a_refused_handshake_shows_the_daemons_answer_whole() {
    for (status, code, number, message) in [
        ("401 Unauthorized", "unauthorized", 401, "the API token is not valid"),
        ("404 Not Found", "not_found", 404, "the active scene has no group \"nowhere\""),
        ("503 Service Unavailable", "service_unavailable", 503, "4 editor windows already watch the lights; close one first"),
    ] {
        let (base, server) = raw_server(refusal_answer(status, code, message));
        let error = preview_lights(&Fake::at(&base), &PreviewLightsArgs { frames: 1 }, false).unwrap_err();
        server.join().unwrap();
        assert_eq!(error.to_string(), format!("the API returned {number}: {message}"));
        assert_eq!(error.json_body(), Some(&json!({ "error": code, "message": message })));
        assert_eq!(error.exit_code(), 1);
    }
}

#[test]
fn the_group_is_named_by_id_or_name_in_the_active_scene() {
    // By name whatever its case, by id, and a word that is neither goes to the daemon as it is.
    for (given, sent) in [("desk", "g1"), ("g2", "g2"), ("g9", "g9"), ("a b&c", "a%20b%26c")] {
        let (base, uri, server) = server(|socket| {
            socket.send(picture_message(1, 1, 3)).unwrap();
            closed_by_client(socket);
        });
        let fake = Fake::at(&base);
        let out = Folder::new("group");
        let args = PreviewGroupArgs { group: given.into(), frames: 1, out: out.arg() };
        preview_group(&fake, &args, false).unwrap();
        server.join().unwrap();
        assert_eq!(uri.recv().unwrap(), format!("/api/v1/preview/group?token={TOKEN}&group={sent}"));
        assert_eq!(*fake.calls.lock().unwrap(), [("GET".to_string(), "/api/v1/scenes".to_string(), None)]);
    }
}

#[test]
fn a_name_two_groups_share_is_refused_with_their_ids() {
    let out = Folder::new("twins");
    let args = PreviewGroupArgs { group: "TWIN".into(), frames: 1, out: out.arg() };
    let error = preview_group(&Fake::at("http://127.0.0.1:1"), &args, false).unwrap_err();
    assert_eq!(
        error.to_string(),
        "TWIN names 2 groups in the active scene: g2 (Twin), g3 (twin); name one of them by its id"
    );
}

#[test]
fn only_a_loopback_address_is_connected_to() {
    for base in ["http://192.0.2.1:9430", "http://example.invalid:9430", "https://127.0.0.1:9430"] {
        let error = preview_lights(&Fake::at(base), &PreviewLightsArgs { frames: 1 }, false).unwrap_err();
        assert!(matches!(error, CliError::NotTrusted(_)), "{base}: {error}");
        assert!(!error.to_string().contains(TOKEN));
    }
}

#[test]
fn a_port_the_daemon_does_not_hold_gets_no_connection_and_no_token() {
    // This test process holds the port, and it is not canvas-rgbd.exe.
    let (listener, base) = listen();
    listener.set_nonblocking(true).unwrap();
    let client = LazyClient::new(Some(&base));
    let error = preview_lights(&client, &PreviewLightsArgs { frames: 1 }, false).unwrap_err();
    assert!(matches!(error, CliError::NotTrusted(_)), "{error}");
    assert_eq!(error.exit_code(), 2);
    assert_eq!(listener.accept().unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
}
