/// A limit with a fraction of a second is printed with it (#72): 2.5 s is not "2 s".
#[test]
fn a_limit_with_a_fraction_of_a_second_prints_the_fraction() {
    assert_eq!(limit_text(Some(Duration::from_millis(2500))), "2.5 s");
    assert_eq!(limit_text(Some(Duration::from_millis(1250))), "1.25 s");
    assert_eq!(limit_text(Some(Duration::from_secs(2))), "2 s");
    assert_eq!(limit_text(Some(Duration::from_millis(300))), "300 ms");
    assert_eq!(limit_text(Some(Duration::from_micros(2_999_600))), "2.999 s");
    assert_eq!(limit_text(None), "its limit");
}

use super::*;
use canvas_proto::props::PropKind;
use std::path::PathBuf;

#[test]
fn the_update_request_holds_an_absolute_path_and_the_trimmed_signature() {
    let dir = std::env::temp_dir().join(format!("canvas-rgb-update-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let installer = dir.join("setup.exe");
    let sig = dir.join("setup.exe.sig");
    std::fs::write(&installer, b"x").unwrap();
    std::fs::write(&sig, "c2ln\r\n").unwrap();
    let args = UpdateArgs {
        file: installer.to_string_lossy().into_owned(),
        sig: sig.to_string_lossy().into_owned(),
    };
    let request = args.request().unwrap();
    assert!(std::path::Path::new(&request.installer).is_absolute());
    assert_eq!(request.signature, "c2ln");

    let missing = UpdateArgs { file: installer.to_string_lossy().into_owned(), sig: "no-such.sig".into() };
    assert!(missing.request().is_err());
    let no_file = UpdateArgs { file: dir.join("none.exe").to_string_lossy().into_owned(), sig: args.sig.clone() };
    assert!(no_file.request().is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_update_command_parses() {
    let cli = Cli::try_parse_from(["canvas-rgb", "update", "--file", "a.exe", "--sig", "a.sig"]).unwrap();
    assert!(matches!(cli.command, Command::Update(_)));
    assert!(Cli::try_parse_from(["canvas-rgb", "update", "--file", "a.exe"]).is_err());
}

#[test]
fn colors_are_parsed() {
    let kind = PropKind::Color { default: canvas_proto::Rgb8::BLACK };
    let value = parse_prop_value(&kind, "#ff0000").unwrap();
    assert_eq!(value, canvas_proto::props::PropValue::Color(canvas_proto::Rgb8::new(255, 0, 0)));
    assert!(parse_prop_value(&kind, "ff0000").is_err());
}

#[test]
fn numbers_are_range_checked() {
    let kind = PropKind::Number { min: 0.0, max: 100.0, step: 1.0, default: 10.0 };
    assert!(parse_prop_value(&kind, "50").is_ok());
    assert!(parse_prop_value(&kind, "500").is_err());
    assert!(parse_prop_value(&kind, "abc").is_err());
    for bad in ["NaN", "inf", "-inf"] {
        let err = parse_prop_value(&kind, bad).unwrap_err();
        assert!(err.contains("is not a number"), "number {bad}: {err}");
    }
}

#[test]
fn booleans_and_choices_are_parsed() {
    let bool_kind = PropKind::Bool { default: false };
    assert_eq!(
        parse_prop_value(&bool_kind, "true").unwrap(),
        canvas_proto::props::PropValue::Bool(true)
    );
    let choice_kind = PropKind::Choice { options: vec!["a".into(), "b".into()], default: "a".into() };
    assert_eq!(
        parse_prop_value(&choice_kind, "B").unwrap(),
        canvas_proto::props::PropValue::Choice("b".into())
    );
    assert!(parse_prop_value(&choice_kind, "c").is_err());
}

#[test]
fn hues_are_range_checked() {
    let kind = PropKind::Hue { default: 0.0 };
    assert!(parse_prop_value(&kind, "180").is_ok());
    assert!(parse_prop_value(&kind, "400").is_err());
    for bad in ["NaN", "inf", "-inf"] {
        let err = parse_prop_value(&kind, bad).unwrap_err();
        assert!(err.contains("is not a number"), "hue {bad}: {err}");
    }
}

#[test]
fn angles_are_parsed() {
    let kind = PropKind::Angle { default: 90.0 };
    assert_eq!(
        parse_prop_value(&kind, "180").unwrap(),
        canvas_proto::props::PropValue::Angle(180.0)
    );
    assert!(parse_prop_value(&kind, "400").is_err());
    assert!(parse_prop_value(&kind, "abc").is_err());
    for bad in ["NaN", "inf", "-inf"] {
        let err = parse_prop_value(&kind, bad).unwrap_err();
        assert!(err.contains("is not a number"), "angle {bad}: {err}");
    }
}

#[test]
fn activate_props_are_pairs() {
    let args = vec!["--color".to_string(), "#ff0000".to_string(), "--speed".to_string(), "20".to_string()];
    let props = parse_activate_props(&args).unwrap();
    assert_eq!(props.get("color").map(String::as_str), Some("#ff0000"));
    assert_eq!(props.get("speed").map(String::as_str), Some("20"));
}

#[test]
fn a_repeated_activate_property_is_refused() {
    let args = vec![
        "--speed".to_string(),
        "10".to_string(),
        "--color".to_string(),
        "red".to_string(),
        "--speed".to_string(),
        "90".to_string(),
    ];
    let error = parse_activate_props(&args).unwrap_err();
    assert_eq!(error, "--speed is given twice; give each property once");
}

#[test]
fn a_missing_property_value_is_an_error() {
    let args = vec!["--color".to_string()];
    assert!(parse_activate_props(&args).is_err());
}

#[test]
fn prop_pairs_are_split_on_the_first_equals() {
    let (key, value) = parse_prop_pair("color=#ff0000").unwrap();
    assert_eq!(key, "color");
    assert_eq!(value, "#ff0000");
    assert!(parse_prop_pair("nope").is_err());
}

/// #328: a request that cannot reach the daemon, or is never answered, used to wait on
/// the operating system's own timeout (about 21 s for a dropped connect) or for ever.
/// The bounds are what end that wait, so they are pinned here.
#[test]
fn the_client_bounds_every_request_so_a_wedged_daemon_cannot_hang_it() {
    let timeouts = bounded_agent().config().timeouts();
    assert_eq!(timeouts.connect, Some(CONNECT_TIMEOUT));
    assert_eq!(timeouts.global, Some(REQUEST_LIMIT));
}

/// A client for the transport tests: the port is the subject, so the ownership check in
/// `Client::new` (which needs a listener named `canvas-rgbd.exe`) is not on the path.
fn client_for(port: u16, agent: ureq::Agent) -> Client {
    Client {
        base: format!("http://127.0.0.1:{port}"),
        token: "0123456789abcdef".to_string(),
        agent,
    }
}

/// A port nothing listens on, for a refused connect.
fn closed_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral port");
    let port = listener.local_addr().expect("the local address").port();
    drop(listener);
    port
}

/// A server thread from [`serve_once`]: it accepts until the test says to stop.
struct Served {
    handle: std::thread::JoinHandle<()>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Served {
    /// The request is over: stop accepting (a client that never connected leaves nothing
    /// blocked) and wait for the thread to end.
    fn finish(self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        self.handle.join().ok();
    }
}

/// Runs `answer` on the first connection to `listener`. It accepts until [`Served::finish`]
/// sets the stop flag, with no clock of its own: a client that is late (a busy machine, or a
/// stall injected by a test) still finds a listener, and a client that gives up before it
/// connects leaves the thread to end at the flag, not at a deadline (class `cause:timing-test`, #72).
fn serve_once(
    listener: std::net::TcpListener,
    answer: impl FnOnce(std::net::TcpStream) + Send + 'static,
) -> Served {
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stopped = std::sync::Arc::clone(&stop);
    let handle = std::thread::spawn(move || {
        listener.set_nonblocking(true).expect("the listener is non-blocking");
        while !stopped.load(std::sync::atomic::Ordering::SeqCst) {
            if let Ok((stream, _)) = listener.accept() {
                answer(stream);
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    Served { handle, stop }
}

/// Takes the connection and answers nothing: reads what the client sends until the client
/// closes the connection, so the daemon stays silent exactly as long as the client waits,
/// whatever its limit is. A hang guard ends a client that never closes.
fn stay_silent_until_the_client_drops(mut stream: std::net::TcpStream) {
    use std::io::Read;
    stream.set_nonblocking(false).expect("the connection blocks");
    stream.set_read_timeout(Some(Duration::from_secs(30))).expect("the hang guard is set");
    let mut sink = [0u8; 1024];
    while matches!(stream.read(&mut sink), Ok(read) if read > 0) {}
}

/// #328: nothing answered, so nothing was sent, and the message says that -- never that
/// the daemon timed out.
#[test]
fn a_refused_connect_says_the_daemon_is_not_running() {
    let port = closed_port();
    let error = client_for(port, bounded_agent())
        .request("GET", "/api/v1/status", None)
        .expect_err("nothing listens there");
    assert_eq!(
        error.to_string(),
        format!("the daemon is not running (nothing answers on http://127.0.0.1:{port})")
    );
    assert_eq!(error.exit_code(), 2);
}

/// #328: the OS spends about 21 s on a dropped connect before giving up. The CLI's own
/// connect limit is what ends that wait, and its failure is the "not running" one.
#[test]
fn a_connect_timeout_says_the_daemon_is_not_running() {
    let error = transport_error(
        ureq::Error::Timeout(ureq::Timeout::Connect),
        "http://127.0.0.1:9430",
        Some(REQUEST_LIMIT),
    );
    assert!(!matches!(error, CliError::NoAnswer(_)), "{error}");
    assert!(matches!(error, CliError::NotRunning(_)), "{error}");
    assert_eq!(
        error.to_string(),
        "the daemon is not running (nothing answers on http://127.0.0.1:9430)"
    );
}

/// #328: a daemon that took the connection and did not answer is a different fault from
/// one that is not running, and the message names the limit that ended the wait.
#[test]
fn a_silent_daemon_says_it_did_not_answer_within_the_limit() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral port");
    let port = listener.local_addr().expect("the local address").port();
    // Take the connection and answer nothing at all, until the client gives up.
    let server = serve_once(listener, stay_silent_until_the_client_drops);
    let agent = bounded_agent_with(CONNECT_TIMEOUT, Duration::from_millis(300));
    let error = client_for(port, agent)
        .request("GET", "/api/v1/status", None)
        .expect_err("the daemon never answered");
    assert!(
        error.to_string().contains("did not answer within 300 ms"),
        "{error}"
    );
    assert!(matches!(error, CliError::NoAnswer(_)), "{error}");
    assert_eq!(error.exit_code(), 2);
    server.finish();
}

/// #72: the silent daemon stays silent for as long as the client waits, not for a fixed 2 s.
/// A client whose limit is longer than that (a stalled machine stretches the wait the same way)
/// still sees "did not answer", not a connection closed by the server's own timer.
#[test]
fn a_silent_daemon_stays_silent_for_a_client_that_waits_longer_than_two_seconds() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral port");
    let port = listener.local_addr().expect("the local address").port();
    let server = serve_once(listener, stay_silent_until_the_client_drops);
    let agent = bounded_agent_with(CONNECT_TIMEOUT, Duration::from_millis(3_000));
    let error = client_for(port, agent)
        .request("GET", "/api/v1/status", None)
        .expect_err("the daemon never answered");
    server.finish();
    assert!(error.to_string().contains("did not answer within 3 s"), "{error}");
    assert!(matches!(error, CliError::NoAnswer(_)), "{error}");
}

/// #72: a client that reaches the listener late is still served. The helper had a 2 s wall
/// deadline on its accept loop, so a client stalled past it read "the daemon is not running"
/// from a listener that had already gone. The stall is injected: the client waits 3 s.
#[test]
fn a_client_that_arrives_late_is_still_served() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral port");
    let port = listener.local_addr().expect("the local address").port();
    let server = serve_once(listener, |mut stream| {
        stream.set_nonblocking(false).expect("the connection blocks");
        let mut request = [0u8; 1024];
        let _ = stream.read(&mut request);
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
    });
    std::thread::sleep(Duration::from_millis(3_000));
    let answered = client_for(port, bounded_agent()).request("GET", "/api/v1/status", None);
    server.finish();
    let answer = answered.unwrap_or_else(|error| panic!("a late client was refused: {error}"));
    assert_eq!(answer.to_string().trim(), "{}", "the body the server sent");
}

/// Every method a command uses goes out over a real socket, with a body and without one. A fake
/// `Api` takes any method, so it cannot see one the client refuses to send (#831: `DELETE` with a
/// body was refused, and `chains setup cancel` never reached the daemon).
#[test]
fn the_client_sends_every_method_with_a_body_and_without_one() {
    use std::io::{Read, Write};
    for method in ["GET", "POST", "PUT", "PATCH", "DELETE"] {
        for body in [None, Some(r#"{"session":"setup-1"}"#)] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral port");
            let port = listener.local_addr().expect("the local address").port();
            let (sent, received) = std::sync::mpsc::channel();
            let server = serve_once(listener, move |mut stream| {
                stream.set_nonblocking(false).expect("the connection blocks");
                stream.set_read_timeout(Some(Duration::from_secs(30))).expect("the hang guard is set");
                let mut request = Vec::new();
                let mut chunk = [0u8; 1024];
                let end = body.unwrap_or("\r\n\r\n").as_bytes();
                while !request.ends_with(end) {
                    match stream.read(&mut chunk) {
                        Ok(read) if read > 0 => request.extend_from_slice(&chunk[..read]),
                        _ => break,
                    }
                }
                let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
                let _ = sent.send(String::from_utf8_lossy(&request).into_owned());
            });
            let answered = client_for(port, bounded_agent()).request(method, "/api/v1/x", body);
            server.finish();
            answered.unwrap_or_else(|error| panic!("{method} with the body {body:?}: {error}"));
            let request = received.recv().expect("the server saw the request");
            assert!(request.starts_with(&format!("{method} /api/v1/x HTTP/1.1\r\n")), "{request}");
            if let Some(body) = body {
                assert!(request.ends_with(body), "{method} lost its body: {request}");
            }
        }
    }
}

/// #328: a body that cannot be read is a failed command, not an empty answer. The limit
/// makes a body cut short reachable, so it must not read as a 2xx with no content.
#[test]
fn a_body_that_cannot_be_read_fails_the_command() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral port");
    let port = listener.local_addr().expect("the local address").port();
    let server = serve_once(listener, |mut stream| {
        let mut request = [0u8; 1024];
        let _ = stream.read(&mut request);
        // Promise 100 bytes and send 5, then close.
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nshort");
    });
    let error = client_for(port, bounded_agent())
        .request("GET", "/api/v1/status", None)
        .expect_err("the body was cut short");
    assert_ne!(error.exit_code(), 0);
    assert!(
        !error.to_string().starts_with("the daemon is not running"),
        "the connection was made: {error}"
    );
    assert!(error.to_string().contains("io"), "the transport's own text: {error}");
    server.finish();
}

#[test]
fn no_client_is_built_for_a_port_nobody_listens_on() {
    // A port that was just freed: nothing listens there, so the token (which is
    // never read) would go nowhere.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind an ephemeral port");
    let port = listener.local_addr().expect("the local address").port();
    drop(listener);

    let error = match Client::new(Some(&format!("http://127.0.0.1:{port}"))) {
        Ok(_) => panic!("the client must not be built"),
        Err(e) => e,
    };
    assert!(matches!(error, CliError::NotTrusted(_)));
    assert_eq!(error.to_string(), "canvas-rgb daemon not running");
    assert_eq!(error.exit_code(), 2);
}

/// A temporary folder for one test, removed when the test ends.
struct TempFile(PathBuf);

impl TempFile {
    fn new(name: &str, contents: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "canvas-rgb-check-{}-{name}",
            std::process::id()
        ));
        std::fs::write(&path, contents).expect("the file is written");
        Self(path)
    }

    fn path(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// An effect that draws a moving block.
const MOVING: &str = r##"<head><title>Moving</title>
<meta property="speed" label="Speed" type="number" min="0" max="100" default="10" />
<meta property="tint" label="Tint" type="color" default="#ffcc00" />
</head><body><canvas id="c" width="320" height="200"></canvas></body>
<script>
  var c = document.getElementById("c");
  var ctx = c.getContext("2d");
  var x = 0;
  function draw() {
ctx.fillStyle = "#101020";
ctx.fillRect(0, 0, 320, 200);
ctx.fillStyle = tint;
ctx.fillRect(x, 40, 30, 30);
x = (x + 3) % 300;
window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;

/// The check works on the source itself, with no file involved (the editor's preview
/// renders a draft the same way the CLI checks one).
#[test]
fn check_source_checks_a_draft_with_no_file() {
    let report = check_source(MOVING, None).expect("the source loads");
    assert_eq!(report.name, "Moving");
    assert!(report.moves, "the picture moves");
    assert!(!report.flat, "the picture is not one flat colour");
    assert!(report.errors.is_empty(), "{:?}", report.errors);
}

#[test]
fn a_moving_effect_passes_the_check() {
    let file = TempFile::new("moving", MOVING);
    let report = check_effect(&file.path(), None).expect("the effect loads");
    assert_eq!(report.name, "Moving");
    assert_eq!(report.frames, 120);
    assert!(report.moves, "the picture moves");
    assert!(!report.flat, "the picture is not one flat colour");
    assert!(report.mean_frame_ms >= 0.0);
    assert!(report.max_frame_ms >= report.mean_frame_ms);
    // The properties are listed with their types and defaults.
    assert_eq!(report.properties.len(), 2);
    assert_eq!(report.properties[0].key, "speed");
    assert_eq!(report.properties[0].kind, "number");
    assert_eq!(report.properties[0].default, "10");
    assert_eq!(report.properties[1].key, "tint");
    assert_eq!(report.properties[1].kind, "color");
    assert_eq!(report.properties[1].default, "#ffcc00");
}

#[test]
fn a_file_that_does_not_parse_gives_the_parser_s_message() {
    let file = TempFile::new("broken", "<head><title>No script</title></head>");
    let error = check_effect(&file.path(), None).expect_err("the file must not load");
    assert!(error.contains("parse:"), "the parser's message is kept: {error}");
}

/// SHOULD-FIX 1 of the #75 review: `effects check` reported a load that ran out of time in
/// the runtime's raw `timeout: ...` words; it now says it in the plain sentence
/// `user_effects::load_error_sentence` gives. The daemon's failed list keeps its own
/// wording for a file that timed out ("it took too long to load just now ..."), because
/// the file is tried again.
#[test]
fn a_timed_out_check_is_reported_in_plain_words() {
    let runaway = r##"<head><title>Loop</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  while (true) {}
</script>"##;
    let error = check_source(runaway, None).expect_err("a runaway top-level script times out");
    assert!(!error.starts_with("timeout: "), "the runtime's prefix leaked: {error}");
    assert!(error.contains("the effect took too long to load"), "says the effect, not the draft: {error}");
    assert!(!error.contains("the draft"), "must not say the draft: {error}");
    assert!(error.contains("stopped"), "the sentence says the script was stopped: {error}");
}

/// The tile load is worded the same way (#75 review). `effects check` runs the tile check
/// after the source check, so a script that loads just inside the 2 s budget for one and
/// just outside it for the other used to print the runtime's raw `timeout: ...` text.
#[test]
fn a_timed_out_tile_check_is_reported_in_plain_words() {
    let runaway = r##"<head><title>Loop</title></head>
<body><canvas id="c" width="16" height="16"></canvas></body>
<script>
  while (true) {}
</script>"##;
    let file = TempFile::new("loop-tile", runaway);
    let error = check_tile(&file.path(), None).expect_err("a runaway top-level script times out");
    assert!(!error.contains("timeout:"), "the runtime's prefix leaked: {error}");
    assert!(error.contains("the effect took too long to load"), "says the effect, not the draft: {error}");
    assert!(!error.contains("the draft"), "must not say the draft: {error}");
    assert!(error.contains("stopped"), "the sentence says the script was stopped: {error}");
}

/// #927: a script that recurses into itself used to overflow the CLI main thread's
/// stack and abort the process with no report. The check runs on a spawned thread like
/// the daemon's render thread, so the engine stops the script and the check reports
/// its error: in a frame (recur_raf) and at the top level (toprecur).
#[test]
fn a_recursive_effect_is_reported_instead_of_crashing_the_check() {
    let recur_raf = r##"<head><title>Recur Raf</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
  function f(n) { return f(n + 1) + 1; }
  function draw() { ctx.fillStyle = '#ff0000'; ctx.fillRect(0, 0, 320, 200);
    f(0); window.requestAnimationFrame(draw); }
  window.requestAnimationFrame(draw);
</script>"##;
    let report = check_source(recur_raf, None).expect("the check reports the recursion");
    assert!(
        report.errors.iter().any(|e| e.contains("Maximum call stack")),
        "the call stack error is reported: {:?}",
        report.errors
    );

    let toprecur = r##"<head><title>Top Recur</title></head>
<body><canvas id='c' width='320' height='200'></canvas></body>
<script>function f(n){ return f(n+1)+1; } f(0); function d(){}</script>"##;
    let error = check_source(toprecur, None).expect_err("top-level recursion does not load");
    assert!(error.contains("Maximum call stack"), "the call stack error is reported: {error}");

    let file = TempFile::new("toprecur-tile", toprecur);
    let error = check_tile(&file.path(), None).expect_err("top-level recursion does not load as a tile");
    assert!(error.contains("Maximum call stack"), "the call stack error is reported: {error}");
}

/// SHOULD-FIX 4 of the #412 review: `effects check` reads a file given by path like an import
/// does, capped and with the same sentence, so a check never loads more than an import takes.
#[test]
fn a_check_file_over_the_cap_is_refused_with_the_one_cap_sentence() {
    let big = TempFile::new(
        "check-big",
        &"x".repeat(canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES + 1),
    );
    let said = format!(
        "is over {} bytes, more than an effect file may hold",
        canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES
    );
    let error = check_effect(&big.path(), None).expect_err("a file over the cap is refused");
    assert!(error.contains(&said), "the CLI's sentence is kept: {error}");
    let error = check_effect_with(&big.path(), None, &["speed=1".to_string()])
        .expect_err("a file over the cap is refused with --prop too");
    assert!(error.contains(&said), "{error}");
    let error = check_tile(&big.path(), None).expect_err("the tile is not drawn from it");
    assert!(error.contains(&said), "{error}");
    // One byte less is read: the cap itself is allowed. Whatever the check makes of the file,
    // it is not the cap's refusal.
    let fits = TempFile::new(
        "check-fits",
        &format!(
            "<head><title>Fits</title></head><body></body><script>void 0;</script>{}",
            " ".repeat(canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES - 100)
        ),
    );
    if let Err(error) = check_effect(&fits.path(), None) {
        assert!(!error.contains("is over"), "a file at the cap is read: {error}");
    }
}

#[test]
fn an_effect_that_draws_nothing_is_flat() {
    let file = TempFile::new(
        "flat",
        "<head><title>Flat</title></head><body><canvas id=\"c\"></canvas></body><script>\
         var c = document.getElementById('c'); var ctx = c.getContext('2d'); \
         function draw() { window.requestAnimationFrame(draw); } \
         window.requestAnimationFrame(draw);</script>",
    );
    let report = check_effect(&file.path(), None).expect("the effect loads");
    assert!(report.flat, "the picture is one flat colour");
    assert!(!report.moves, "the picture never changes");
}

#[test]
fn a_hanging_effect_is_reported_and_the_check_stops_there() {
    // The frame callback never ends. The runtime stops it at its budget, the error
    // is reported and the check stops instead of paying the budget on every frame.
    let file = TempFile::new(
        "hanging",
        "<head><title>Hanging</title></head><body><canvas id=\"c\"></canvas></body><script>\
         var c = document.getElementById('c'); var ctx = c.getContext('2d'); \
         function draw() { while (true) {} } \
         window.requestAnimationFrame(draw);</script>",
    );
    let started = std::time::Instant::now();
    let report = check_effect(&file.path(), None).expect("the effect loads");
    let elapsed = started.elapsed();
    assert!(
        elapsed.as_millis() < 5_000,
        "the check took {elapsed:?}, it must stop at the first failure"
    );
    assert_eq!(report.frames, 1, "the check stopped after the first frame");
    assert!(!report.errors.is_empty(), "the error is reported");
    assert!(
        report.errors[0].contains("ran longer than"),
        "the message names the budget: {:?}",
        report.errors
    );
}

/// A bright picture that comes back to where it began every 60 frames, with a tile
/// recipe that makes the 24-frame tile cover exactly one turn (1 s).
const BRIGHT_LOOP: &str = r##"<head>
  <title>Bright loop</title>
  <meta thumbnail warm_up="0" loop="1" />
</head>
<body><canvas id="stage" width="320" height="200"></canvas></body>
<script>
  var ctx = document.getElementById("stage").getContext("2d");
  var t = 0;
  function draw() {
t++;
var v = Math.round(170 + 60 * Math.sin(t * Math.PI * 2 / 60));
ctx.fillStyle = "rgb(" + v + "," + (255 - v) + ",200)";
ctx.fillRect(0, 0, 320, 200);
window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;

/// A near-black picture that pulses a little.
const DARK_PULSE: &str = r##"<head>
  <title>Dark pulse</title>
</head>
<body><canvas id="stage" width="320" height="200"></canvas></body>
<script>
  var ctx = document.getElementById("stage").getContext("2d");
  var t = 0;
  function draw() {
t++;
var v = 4 + (t % 6);
ctx.fillStyle = "rgb(" + v + "," + v + "," + v + ")";
ctx.fillRect(0, 0, 320, 200);
window.requestAnimationFrame(draw);
  }
  window.requestAnimationFrame(draw);
</script>"##;

#[test]
fn a_bright_looping_tile_passes_the_bar_and_writes_its_preview() {
    let file = TempFile::new("bright-tile", BRIGHT_LOOP);
    let dir = std::env::temp_dir().join(format!("canvas-rgb-tile-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let tile = check_tile(&file.path(), Some(&dir.to_string_lossy())).expect("the tile renders");
    assert!(tile.problems.is_empty(), "{:?}", tile.problems);
    assert_eq!(tile.score.rows_lit, crate::thumbnail::HEIGHT as usize);

    let gif = std::fs::read(tile.gif.as_ref().expect("a GIF path")).expect("the GIF is there");
    assert_eq!(&gif[..6], b"GIF89a");
    let sheet = std::fs::read(tile.sheet.as_ref().expect("a sheet path")).expect("the sheet is there");
    assert_eq!(&sheet[..8], &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_bad_thumbnail_tag_is_reported_and_the_effect_is_still_checked() {
    let bad = BRIGHT_LOOP.replace(r#"loop="1""#, r#"loop="1s""#);
    let file = TempFile::new("bad-tile-tag", &bad);
    // The effect itself still loads and runs.
    let report = check_effect(&file.path(), None).expect("the effect loads");
    assert!(report.moves);
    // The tile check names the ignored tag, and the tile is rendered with the defaults.
    let tile = check_tile(&file.path(), None).expect("the tile renders");
    assert!(tile.problems.iter().any(|p| p.contains("<meta thumbnail> tag was ignored")), "{:?}", tile.problems);
    assert!(tile.recipe.is_none());
    // The tile is a picture and not a blank frame.
    assert!(
        tile.score.lit_avg > 0.5,
        "the tile is blank: only {:.0} % of it is lit",
        tile.score.lit_avg * 100.0
    );
}

#[test]
fn a_dark_tile_fails_the_bar_and_writes_nothing_unasked() {
    let file = TempFile::new("dark-tile", DARK_PULSE);
    let tile = check_tile(&file.path(), None).expect("the tile renders");
    assert!(!tile.problems.is_empty(), "a near-black tile must fail the bar");
    assert!(tile.gif.is_none() && tile.sheet.is_none());
}

#[test]
fn a_png_can_be_written() {
    let file = TempFile::new("png", MOVING);
    let out = std::env::temp_dir().join(format!(
        "canvas-rgb-check-{}-frame.png",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&out);
    let report = check_effect(&file.path(), Some(&out.to_string_lossy())).expect("the effect loads");
    assert_eq!(report.png.as_deref(), Some(out.to_string_lossy().as_ref()));
    let bytes = std::fs::read(&out).expect("the PNG is there");
    // A PNG starts with the eight-byte signature.
    assert_eq!(&bytes[..8], &[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
    let _ = std::fs::remove_file(&out);
}

/// An API that answers every request with one fixed value.
struct FakeApi(serde_json::Value);

impl Api for FakeApi {
    fn call(
        &self,
        method: &str,
        path: &str,
        _body: Option<&str>,
    ) -> Result<serde_json::Value, CliError> {
        assert_eq!(method, "GET");
        assert_eq!(path, canvas_proto::api::routes::FANS);
        Ok(self.0.clone())
    }
}

/// An API that answers the scenes list and records the request that set a scene.
struct ScenesApi {
    answer: serde_json::Value,
    asked: std::sync::Mutex<Vec<(String, String, Option<String>)>>,
}

impl Api for ScenesApi {
    fn call(
        &self,
        method: &str,
        path: &str,
        body: Option<&str>,
    ) -> Result<serde_json::Value, CliError> {
        self.asked.lock().unwrap().push((method.to_string(), path.to_string(), body.map(str::to_string)));
        if path == canvas_proto::api::routes::SCENES {
            return Ok(self.answer.clone());
        }
        Ok(serde_json::json!({ "ok": true }))
    }
}

/// The scenes answer the CLI reads.
fn a_scenes_answer() -> serde_json::Value {
    serde_json::json!({
        "active": "gaming",
        "scenes": [
            { "id": "gaming", "name": "Gaming" },
            { "id": "movie", "name": "Movie" },
        ],
        "group_states": []
    })
}

/// The scene is set by its name, whatever the case: the owner types the name they see.
#[test]
fn scenes_set_matches_names_without_case() {
    let api = ScenesApi {
        answer: a_scenes_answer(),
        asked: std::sync::Mutex::new(Vec::new()),
    };
    for name in ["gaming", "GAMING", "GaMiNg"] {
        let output = super::scenes_set(&api, name, false).expect("the scene is set");
        match output {
            super::Output::Text(text) => assert!(text.contains("Gaming"), "{text}"),
            other => panic!("{other:?}"),
        }
        let asked = api.asked.lock().unwrap().clone();
        let last = asked.last().expect("the set was sent");
        assert_eq!(last.0, "PUT");
        assert_eq!(last.1, canvas_proto::api::routes::SCENE_ACTIVE);
        let body: serde_json::Value = serde_json::from_str(last.2.as_deref().expect("a body")).unwrap();
        assert_eq!(body["id"], "gaming", "the id of the scene whose name matched");
    }
}

/// A name that matches nothing prints the list and fails: the owner sees the names.
#[test]
fn scenes_set_with_no_match_prints_the_list_and_fails() {
    let api = ScenesApi {
        answer: a_scenes_answer(),
        asked: std::sync::Mutex::new(Vec::new()),
    };
    let error = super::scenes_set(&api, "nope", false).expect_err("no scene has that name");
    let message = error.to_string();
    assert!(message.contains("nope"), "{message}");
    assert!(message.contains("Gaming"), "the list is in the message: {message}");
    assert!(message.contains("Movie"), "the list is in the message: {message}");
    let asked = api.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1, "only the list was asked for");
}

/// The list marks the active scene.
#[test]
fn scenes_list_marks_the_active_one() {
    let api = ScenesApi {
        answer: a_scenes_answer(),
        asked: std::sync::Mutex::new(Vec::new()),
    };
    let output = super::scenes_list(&api, false).expect("the list");
    match output {
        super::Output::Text(text) => {
            let lines: Vec<&str> = text.lines().collect();
            assert_eq!(lines.len(), 2, "{text}");
            assert!(lines[0].starts_with('*'), "the active scene is marked: {text}");
            assert!(lines[0].contains("gaming") && lines[0].contains("Gaming"), "{text}");
            assert!(lines[1].starts_with(' '), "the other scene is not: {text}");
        }
        other => panic!("{other:?}"),
    }
}

/// A name that names two scenes is refused, and the matches are listed: scene names are
/// not unique, and picking one is the owner's call.
#[test]
fn scenes_set_refuses_an_ambiguous_name_and_lists_the_matches() {
    let api = ScenesApi {
        answer: serde_json::json!({
            "active": "one",
            "scenes": [
                { "id": "one", "name": "Gaming" },
                { "id": "two", "name": "GAMING" },
            ],
            "group_states": []
        }),
        asked: std::sync::Mutex::new(Vec::new()),
    };
    let error = super::scenes_set(&api, "gaming", false).expect_err("the name is ambiguous");
    let message = error.to_string();
    assert!(message.contains("gaming"), "{message}");
    assert!(message.contains("two"), "the matches are listed: {message}");
    assert!(message.contains("one"), "the matches are listed: {message}");
    let asked = api.asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1, "only the list was asked for");
}

/// The `--group` flag works before and after the properties: the properties are a trailing
/// list, so the flag is taken out of it.
#[test]
fn the_group_flag_works_before_and_after_the_properties() {
    let args = |rest: &[&str]| -> Vec<String> { rest.iter().map(|s| s.to_string()).collect() };
    let (groups, props) = super::split_groups(&args(&["--color", "#f00", "--group", "Intake"]));
    assert_eq!(groups, vec!["Intake".to_string()]);
    assert_eq!(props, args(&["--color", "#f00"]));

    let (groups, props) = super::split_groups(&args(&["--group", "Intake", "--color", "#f00"]));
    assert_eq!(groups, vec!["Intake".to_string()]);
    assert_eq!(props, args(&["--color", "#f00"]));

    // Two groups, and no properties.
    let (groups, props) =
        super::split_groups(&args(&["--group", "Intake", "--group", "Desk"]));
    assert_eq!(groups, vec!["Intake".to_string(), "Desk".to_string()]);
    assert!(props.is_empty());

    // No flag: the properties are the properties.
    let (groups, props) = super::split_groups(&args(&["--color", "#f00"]));
    assert!(groups.is_empty());
    assert_eq!(props, args(&["--color", "#f00"]));
}

/// The `--group` flag works through clap, before and after the properties, in both forms.
#[test]
fn the_group_flag_parses_through_clap() {
    for args in [
        vec!["canvas-rgb", "effects", "activate", "solid", "--group", "Intake", "--color", "red"],
        vec!["canvas-rgb", "effects", "activate", "solid", "--color", "red", "--group", "Intake"],
        vec!["canvas-rgb", "effects", "activate", "solid", "--group=Intake", "--color", "red"],
        vec!["canvas-rgb", "effects", "activate", "solid", "--color", "red", "--group=Intake"],
        vec!["canvas-rgb", "effects", "activate", "--group", "Intake", "solid", "--color", "red"],
    ] {
        let cli = Cli::try_parse_from(&args).unwrap_or_else(|e| panic!("{args:?}: {e}"));
        match cli.command {
            Command::Effects(EffectsCommand::Activate(activate)) => {
                let (from_props, prop_args) = super::split_groups(&activate.props);
                let mut groups = activate.groups.clone();
                groups.extend(from_props);
                assert_eq!(groups, vec!["Intake".to_string()], "{args:?}");
                assert_eq!(
                    prop_args,
                    vec!["--color".to_string(), "red".to_string()],
                    "{args:?}"
                );
            }
            other => panic!("{other:?}"),
        }
    }
}

/// An id names one scene, so it is accepted even when the names are ambiguous.
#[test]
fn scenes_set_accepts_an_id() {
    let api = ScenesApi {
        answer: serde_json::json!({
            "active": "one",
            "scenes": [
                { "id": "one", "name": "Gaming" },
                { "id": "two", "name": "GAMING" },
            ],
            "group_states": []
        }),
        asked: std::sync::Mutex::new(Vec::new()),
    };
    let output = super::scenes_set(&api, "two", false).expect("the id names one scene");
    match output {
        super::Output::Text(text) => assert!(text.contains("GAMING"), "{text}"),
        other => panic!("{other:?}"),
    }
    let asked = api.asked.lock().unwrap().clone();
    let last = asked.last().expect("the set was sent");
    let body: serde_json::Value = serde_json::from_str(last.2.as_deref().expect("a body")).unwrap();
    assert_eq!(body["id"], "two");
}

/// The commands parse: `scenes list`, `scenes set <name>`, and `--group` on the activate.
#[test]
fn the_scenes_commands_parse() {
    let cli = Cli::try_parse_from(["canvas-rgb", "scenes", "list"]).unwrap();
    assert!(matches!(cli.command, Command::Scenes(ScenesCommand::List)));
    let cli = Cli::try_parse_from(["canvas-rgb", "scenes", "set", "Gaming"]).unwrap();
    match cli.command {
        Command::Scenes(ScenesCommand::Set { name }) => assert_eq!(name, "Gaming"),
        other => panic!("{other:?}"),
    }
    let cli =
        Cli::try_parse_from(["canvas-rgb", "effects", "activate", "solid", "--group", "Intake"])
            .unwrap();
    match cli.command {
        Command::Effects(EffectsCommand::Activate(args)) => {
            assert_eq!(args.groups, vec!["Intake".to_string()]);
            assert_eq!(args.effect, "solid");
        }
        other => panic!("{other:?}"),
    }
}

/// An API that answers the scenes list with groups and revs and records every request. The
/// reply to a write is the one given (an answer, or an error status with its body).
struct OpsApi {
    reply: Result<serde_json::Value, (u16, serde_json::Value)>,
    asked: std::sync::Mutex<Vec<(String, String, Option<String>)>>,
}

impl OpsApi {
    fn answering(reply: serde_json::Value) -> Self {
        Self { reply: Ok(reply), asked: std::sync::Mutex::new(Vec::new()) }
    }

    fn failing(status: u16, body: serde_json::Value) -> Self {
        Self { reply: Err((status, body)), asked: std::sync::Mutex::new(Vec::new()) }
    }

    fn asked(&self) -> Vec<(String, String, Option<String>)> {
        self.asked.lock().unwrap().clone()
    }

    /// The one write the command sent, body parsed.
    fn write(&self) -> (String, String, serde_json::Value) {
        let asked = self.asked();
        assert_eq!(asked.len(), 2, "one read, one write: {asked:?}");
        let (method, path, body) = asked[1].clone();
        (method, path, serde_json::from_str(body.as_deref().expect("a body")).unwrap())
    }
}

impl Api for OpsApi {
    fn call(&self, method: &str, path: &str, body: Option<&str>) -> Result<serde_json::Value, CliError> {
        self.asked.lock().unwrap().push((method.to_string(), path.to_string(), body.map(str::to_string)));
        if method == "GET" && path == canvas_proto::api::routes::SCENES {
            return Ok(a_scenes_list_with_groups());
        }
        match &self.reply {
            Ok(value) => Ok(value.clone()),
            Err((status, body)) => Err(CliError::Api {
                status: *status,
                message: body.get("message").and_then(|m| m.as_str()).unwrap_or_default().to_string(),
                body: Some(body.clone()),
            }),
        }
    }
}

fn a_scenes_list_with_groups() -> serde_json::Value {
    serde_json::json!({
        "active": "gaming",
        "scenes": [
            { "id": "gaming", "name": "Gaming", "rev": 4, "groups": [
                { "id": "desk", "name": "Desk" }, { "id": "wall", "name": "Wall" } ] },
            { "id": "movie", "name": "Movie", "rev": 7, "groups": [ { "id": "lamp", "name": "Lamp" } ] },
            { "id": "sleep", "name": "Sleep", "rev": 2, "groups": [] },
        ],
        "group_states": []
    })
}

fn scene(id: &str, rev: u64) -> canvas_proto::scene::Scene {
    canvas_proto::scene::Scene { id: id.into(), name: id.into(), rev, groups: Vec::new() , extra: Default::default() }
}

/// What the daemon answers to a move that takes 2 devices from Everything and empties it.
fn a_moved_answer(saved: bool) -> serde_json::Value {
    serde_json::to_value(canvas_proto::api::GroupMoved {
        group_id: "desk".into(),
        saved,
        scenes: vec![scene("gaming", 5), scene("movie", 8)],
        before: vec![scene("gaming", 4), scene("movie", 7)],
        taken: vec![canvas_proto::api::GroupTaken {
            group_id: "all".into(),
            group_name: "Everything".into(),
            lights: vec!["a".into(), "b".into()],
        }],
        emptied: vec!["Everything".into()],
    })
    .unwrap()
}

fn move_args(group: &str, from: &str, to: &str, copy: bool, dry_run: bool) -> GroupMoveArgs {
    GroupMoveArgs { group: group.into(), from: from.into(), to: to.into(), copy, dry_run }
}

fn text_of(output: Output) -> String {
    match output {
        Output::Text(text) => text,
        other => panic!("{other:?}"),
    }
}

/// The command names are the spine's: the clap tree has a command at each spine path.
#[test]
fn the_new_commands_are_at_the_spines_names() {
    use clap::CommandFactory;
    let root = Cli::command();
    for path in [
        canvas_proto::cli::SCENES_ORDER,
        canvas_proto::cli::SCENES_GROUP_MOVE,
        canvas_proto::cli::LIGHTS_LIST,
        canvas_proto::cli::SCENES_CREATE,
        canvas_proto::cli::SCENES_EDIT,
        canvas_proto::cli::SCENES_DELETE,
    ] {
        let mut at = &root;
        for step in path {
            at = at.find_subcommand(step).unwrap_or_else(|| panic!("no command {step} on the path {path:?}"));
        }
    }
    let cli = Cli::try_parse_from(["canvas-rgb", "scenes", "order", "Sleep", "gaming", "--dry-run"]).unwrap();
    match cli.command {
        Command::Scenes(ScenesCommand::Order(args)) => {
            assert_eq!(args.scenes, ["Sleep", "gaming"]);
            assert!(args.dry_run);
        }
        other => panic!("{other:?}"),
    }
    let cli = Cli::try_parse_from([
        "canvas-rgb", "scenes", "group", "move", "Desk", "--from", "gaming", "--to", "movie", "--copy",
    ])
    .unwrap();
    match cli.command {
        Command::Scenes(ScenesCommand::Group(ScenesGroupCommand::Move(args))) => {
            assert_eq!((args.group.as_str(), args.from.as_str(), args.to.as_str()), ("Desk", "gaming", "movie"));
            assert!(args.copy && !args.dry_run);
        }
        other => panic!("{other:?}"),
    }
    assert!(Cli::try_parse_from(["canvas-rgb", "scenes", "order"]).is_err(), "an order names scenes");

    let cli = Cli::try_parse_from(["canvas-rgb", "lights", "list"]).unwrap();
    assert!(matches!(cli.command, Command::Lights(LightsCommand::List)));
    let cli = Cli::try_parse_from([
        "canvas-rgb", "scenes", "create", "Night", "--from", "groups.json", "--run", "agent-1", "--dry-run",
    ])
    .unwrap();
    match cli.command {
        Command::Scenes(ScenesCommand::Create(args)) => assert_eq!(
            (args.name.as_str(), args.from.as_deref(), args.run.as_deref(), args.dry_run),
            ("Night", Some("groups.json"), Some("agent-1"), true)
        ),
        other => panic!("{other:?}"),
    }
    let cli = Cli::try_parse_from([
        "canvas-rgb", "scenes", "edit", "movie", "--from", "groups.json", "--run", "agent-1",
    ])
    .unwrap();
    match cli.command {
        Command::Scenes(ScenesCommand::Edit(args)) => assert_eq!(
            (args.scene.as_str(), args.from.as_str(), args.run.as_str(), args.dry_run),
            ("movie", "groups.json", "agent-1", false)
        ),
        other => panic!("{other:?}"),
    }
    let cli = Cli::try_parse_from(["canvas-rgb", "scenes", "delete", "movie", "--run", "agent-1", "--force"])
        .unwrap();
    match cli.command {
        Command::Scenes(ScenesCommand::Delete(args)) => {
            assert_eq!((args.scene.as_str(), args.run.as_str()), ("movie", "agent-1"));
            assert!(args.force && !args.dry_run);
        }
        other => panic!("{other:?}"),
    }
    // --run is required on an edit and on a delete, and --from on an edit: a run's guard
    // cannot be left off by forgetting a flag.
    assert!(
        Cli::try_parse_from(["canvas-rgb", "scenes", "edit", "movie", "--from", "groups.json"]).is_err(),
        "an edit names the run"
    );
    assert!(
        Cli::try_parse_from(["canvas-rgb", "scenes", "delete", "movie"]).is_err(),
        "a delete names the run"
    );
    assert!(
        Cli::try_parse_from(["canvas-rgb", "scenes", "edit", "movie", "--run", "agent-1"]).is_err(),
        "an edit reads a groups file"
    );
}

#[test]
fn scenes_order_sends_the_order_and_the_order_it_read() {
    let api = OpsApi::answering(a_scenes_list_with_groups());
    let names = ["sleep".to_string(), "MOVIE".to_string(), "Gaming".to_string()];
    let text = text_of(scenes_order(&api, &names, false, false).unwrap());
    assert_eq!(text, "the scenes are in this order: Sleep, Movie, Gaming\n");
    let (method, path, body) = api.write();
    assert_eq!((method.as_str(), path.as_str()), ("PUT", canvas_proto::api::routes::SCENES));
    assert_eq!(body["order"], serde_json::json!(["sleep", "movie", "gaming"]));
    assert_eq!(body["expected_order"], serde_json::json!(["gaming", "movie", "sleep"]));
    assert!(body.get("scenes").is_none(), "an order write names no scene");
}

#[test]
fn scenes_order_dry_run_prints_the_order_and_sends_nothing() {
    let api = OpsApi::answering(serde_json::Value::Null);
    let names = ["sleep".to_string(), "movie".to_string(), "gaming".to_string()];
    let text = text_of(scenes_order(&api, &names, true, false).unwrap());
    assert_eq!(text, "would order: Sleep, Movie, Gaming\n");
    assert_eq!(api.asked().len(), 1, "only the read: {:?}", api.asked());
    match scenes_order(&api, &names, true, true).unwrap() {
        Output::Json(value) => assert_eq!(value, serde_json::json!({ "saved": false, "order": ["sleep", "movie", "gaming"] })),
        other => panic!("{other:?}"),
    }
}

#[test]
fn scenes_order_with_a_scene_left_out_or_repeated_refuses_and_prints_the_list() {
    let api = OpsApi::answering(serde_json::Value::Null);
    for names in [vec!["movie", "gaming"], vec!["movie", "gaming", "gaming", "sleep"]] {
        let names: Vec<String> = names.into_iter().map(String::from).collect();
        let error = scenes_order(&api, &names, false, false).expect_err("not every scene once");
        let message = error.to_string();
        assert!(message.contains("name every scene once"), "{message}");
        assert!(message.contains("gaming") && message.contains("Movie") && message.contains("sleep"), "{message}");
        assert_eq!(error.exit_code(), 1);
    }
    let unknown = scenes_order(&api, &["nope".to_string()], false, false).expect_err("no such scene");
    assert!(unknown.to_string().contains("no scene is named nope"), "{unknown}");
    assert!(api.asked().iter().all(|(method, _, _)| method == "GET"), "nothing was written: {:?}", api.asked());
}

#[test]
fn a_stale_order_is_a_409_with_the_current_order_in_the_error() {
    let body = serde_json::json!({ "error": "conflict", "message": "the scenes were put in another order", "order": ["movie", "gaming", "sleep"] });
    let api = OpsApi::failing(409, body.clone());
    let names = ["sleep".to_string(), "movie".to_string(), "gaming".to_string()];
    let error = scenes_order(&api, &names, false, false).expect_err("stale");
    assert_eq!(error.exit_code(), 1);
    let text = error.to_string();
    assert!(text.contains("409") && text.contains("the order is now: movie, gaming, sleep"), "{text}");
    assert_eq!(error.json_body(), Some(&body), "--json prints this body to stdout");
}

#[test]
fn group_move_sends_the_revs_it_read_and_says_what_moved() {
    let api = OpsApi::answering(a_moved_answer(true));
    let text = text_of(scenes_group_move(&api, &move_args("Desk", "Gaming", "movie", false, false), false).unwrap());
    assert_eq!(text, "moved Desk from Gaming to Movie: 2 devices taken from Everything; 1 group removed\n");
    let (method, path, body) = api.write();
    assert_eq!(method, "POST");
    assert_eq!(path, "/api/v1/scenes/gaming/groups/desk/move");
    assert_eq!(
        body,
        serde_json::json!({ "to": "movie", "copy": false, "expected_rev_from": 4, "expected_rev_to": 7 })
    );
}

#[test]
fn group_move_copy_and_dry_run_words() {
    let api = OpsApi::answering(a_moved_answer(true));
    let copied = text_of(scenes_group_move(&api, &move_args("desk", "gaming", "movie", true, false), false).unwrap());
    assert!(copied.starts_with("copied Desk from Gaming to Movie"), "{copied}");
    assert_eq!(api.write().2["copy"], true);

    let api = OpsApi::answering(a_moved_answer(false));
    let probe = text_of(scenes_group_move(&api, &move_args("desk", "gaming", "movie", false, true), false).unwrap());
    assert!(probe.starts_with("would move Desk from Gaming to Movie: "), "{probe}");
    assert_eq!(api.write().2["dry_run"], true, "the daemon is asked to save nothing");

    let api = OpsApi::answering(a_moved_answer(false));
    let probe = text_of(scenes_group_move(&api, &move_args("desk", "gaming", "movie", true, true), false).unwrap());
    assert!(probe.starts_with("would copy Desk"), "{probe}");
}

#[test]
fn group_move_with_nothing_taken_is_one_short_line() {
    let mut answer = a_moved_answer(true);
    answer["taken"] = serde_json::json!([]);
    answer["emptied"] = serde_json::json!([]);
    let api = OpsApi::answering(answer);
    let text = text_of(scenes_group_move(&api, &move_args("Wall", "gaming", "sleep", false, false), false).unwrap());
    assert_eq!(text, "moved Wall from Gaming to Sleep\n");
    let one = {
        let mut answer = a_moved_answer(true);
        answer["taken"][0]["lights"] = serde_json::json!(["a"]);
        OpsApi::answering(answer)
    };
    let text = text_of(scenes_group_move(&one, &move_args("Wall", "gaming", "sleep", false, false), false).unwrap());
    assert!(text.contains("1 device taken from Everything"), "singular: {text}");
}

#[test]
fn group_move_json_is_the_daemons_answer() {
    let api = OpsApi::answering(a_moved_answer(true));
    match scenes_group_move(&api, &move_args("desk", "gaming", "movie", false, false), true).unwrap() {
        Output::Json(value) => assert_eq!(value, a_moved_answer(true)),
        other => panic!("{other:?}"),
    }
}

#[test]
fn group_move_refuses_an_unknown_scene_group_or_an_ambiguous_one() {
    let api = OpsApi::answering(serde_json::Value::Null);
    let unknown_scene = scenes_group_move(&api, &move_args("desk", "gaming", "nowhere", false, false), false).unwrap_err();
    assert!(unknown_scene.to_string().contains("no scene is named nowhere"), "{unknown_scene}");
    let unknown_group = scenes_group_move(&api, &move_args("couch", "gaming", "movie", false, false), false).unwrap_err();
    let message = unknown_group.to_string();
    assert!(message.contains("Gaming has no group named couch") && message.contains("Desk, Wall"), "{message}");
    assert!(api.asked().iter().all(|(method, _, _)| method == "GET"), "nothing was sent: {:?}", api.asked());

    let twins = serde_json::json!({ "active": "a", "scenes": [
        { "id": "a", "name": "A", "rev": 1, "groups": [ { "id": "x", "name": "Same" }, { "id": "y", "name": "same" } ] },
        { "id": "b", "name": "B", "rev": 1, "groups": [] } ] });
    struct Twins(serde_json::Value);
    impl Api for Twins {
        fn call(&self, _: &str, _: &str, _: Option<&str>) -> Result<serde_json::Value, CliError> {
            Ok(self.0.clone())
        }
    }
    let error = scenes_group_move(&Twins(twins), &move_args("same", "a", "b", false, false), false).unwrap_err();
    assert!(error.to_string().contains("names 2 groups in A: x (Same), y (same)"), "{error}");
}

#[test]
fn group_move_422_exits_1_with_the_daemons_sentence() {
    let body = serde_json::json!({ "error": "validation", "message": "A group goes to another scene." });
    let api = OpsApi::failing(422, body);
    let error = scenes_group_move(&api, &move_args("desk", "gaming", "gaming", false, false), false).unwrap_err();
    assert_eq!(error.exit_code(), 1);
    assert_eq!(error.to_string(), "the API returned 422: A group goes to another scene.");
}

#[test]
fn a_409_keeps_the_body_and_prints_the_current_rev() {
    let body = serde_json::json!({
        "error": "conflict", "which": "to", "message": "this scene was changed in another window",
        "scene": { "id": "movie", "name": "Movie", "rev": 9, "groups": [] }
    });
    let api = OpsApi::failing(409, body.clone());
    let error = scenes_group_move(&api, &move_args("desk", "gaming", "movie", false, false), false).unwrap_err();
    assert_eq!(error.exit_code(), 1);
    let text = error.to_string();
    assert!(text.contains("409") && text.contains("scene movie is at rev 9 now"), "{text}");
    assert_eq!(error.json_body(), Some(&body));
    // An error without a body (the daemon is down, say) has none to print.
    assert_eq!(CliError::Other("x".into()).json_body(), None);
    assert_eq!(CliError::Api { status: 500, message: "boom".into(), body: None }.to_string(), "the API returned 500: boom");
}

/// A curve of four points, as the API sends a header's mode.
fn a_curve() -> serde_json::Value {
    serde_json::json!({
        "mode": "curve",
        "source": { "type": "cpu" },
        "points": [
            { "temp_c": 30.0, "percent": 30 },
            { "temp_c": 60.0, "percent": 50 },
            { "temp_c": 80.0, "percent": 70 },
            { "temp_c": 90.0, "percent": 100 }
        ]
    })
}

/// One fan header of a fans status answer.
fn a_header(
    id: &str,
    mode: serde_json::Value,
    on_bios: bool,
    available: bool,
) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "label": id,
        "rpm": 1200,
        "pwm_percent": 40,
        "mode": mode,
        "on_bios": on_bios,
        "override_reason": null,
        "available": available
    })
}

/// A fans status answer with the given headers.
fn a_fans_answer(headers: Vec<serde_json::Value>) -> serde_json::Value {
    serde_json::json!({
        "chip": "NCT6687D-R @ 0xA20",
        "active_profile": "quiet",
        "floor_percent": 20,
        "headers": headers,
        "temps": [{ "label": "CPU Tctl", "celsius": 42.0, "source": { "type": "cpu" } }],
        "profiles": ["quiet"]
    })
}

/// The MODE column of the row of one header.
fn the_mode_cell(text: &str, id: &str) -> String {
    let row = text
        .lines()
        .find(|line| line.split_whitespace().next() == Some(id))
        .unwrap_or_else(|| panic!("no row for {id} in:\n{text}"));
    row.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A header that is not on this board (issue #153): the chip has the channel, the
/// board has no connector for it. The service never writes it, so nothing was asked
/// of it and the BIOS is not refusing anything.
#[test]
fn a_header_that_is_not_on_this_board_says_so_and_asks_for_nothing() {
    let answer = a_fans_answer(vec![a_header("sys_fan5", a_curve(), true, false)]);
    let text = fans_status_text(&answer);
    assert_eq!(
        the_mode_cell(&text, "sys_fan5"),
        "sys_fan5 1200 40% not on this board"
    );
    assert!(
        !text.contains("asked"),
        "nothing was asked of a header that is not on this board:\n{text}"
    );
}

/// The JSON answer is the API's own, so it carries `available` as it is.
#[test]
fn the_json_answer_of_the_fans_is_the_api_s_own() {
    let answer = a_fans_answer(vec![a_header("sys_fan5", a_curve(), true, false)]);
    let output = fans_status(&FakeApi(answer.clone()), true).expect("the fans answer");
    match output {
        Output::Json(value) => {
            assert_eq!(value, answer);
            assert_eq!(value["headers"][0]["available"], serde_json::json!(false));
        }
        Output::Text(text) => panic!("the JSON answer is the API's own, not a table:\n{text}"),
    }
}

/// A header that is on the board reads as before: the BIOS on its own, the BIOS with
/// what was asked, and the asked mode when the chip is doing it.
#[test]
fn the_rows_of_the_headers_that_are_on_the_board_do_not_change() {
    let bios = a_header("cpu_fan", serde_json::json!({ "mode": "bios" }), true, true);
    let asked = a_header("sys_fan1", a_curve(), true, true);
    let curve = a_header("sys_fan2", a_curve(), false, true);
    let text = fans_status_text(&a_fans_answer(vec![bios, asked, curve]));
    assert_eq!(the_mode_cell(&text, "cpu_fan"), "cpu_fan 1200 40% BIOS");
    assert_eq!(
        the_mode_cell(&text, "sys_fan1"),
        "sys_fan1 1200 40% BIOS (asked curve (4 points))"
    );
    assert_eq!(
        the_mode_cell(&text, "sys_fan2"),
        "sys_fan2 1200 40% curve (4 points)"
    );
}

/// A header that is on the board and was asked for a fixed speed reads as that speed,
/// and a header that was handed back says why.
#[test]
fn a_fixed_mode_and_a_handback_read_as_before() {
    let fixed = a_header(
        "pump_fan",
        serde_json::json!({ "mode": "fixed", "percent": 55 }),
        false,
        true,
    );
    let mut handback = a_header("sys_fan3", a_curve(), true, true);
    handback["override_reason"] = serde_json::json!("the sensor was lost");
    let text = fans_status_text(&a_fans_answer(vec![fixed, handback]));
    assert_eq!(
        the_mode_cell(&text, "pump_fan"),
        "pump_fan 1200 40% fixed 55%"
    );
    assert_eq!(
        the_mode_cell(&text, "sys_fan3"),
        "sys_fan3 1200 40% BIOS (asked curve (4 points); the sensor was lost)"
    );
}

/// A header that was on the board before #128 and has no `available` field in the
/// answer is on the board: the field's default is `true`.
#[test]
fn a_header_without_an_availability_field_is_on_the_board() {
    let mut header = a_header("cpu_fan", serde_json::json!({ "mode": "bios" }), true, true);
    header
        .as_object_mut()
        .expect("an object")
        .remove("available");
    let text = fans_status_text(&a_fans_answer(vec![header]));
    assert_eq!(the_mode_cell(&text, "cpu_fan"), "cpu_fan 1200 40% BIOS");
}

/// The table's header and the chip, the profile and the floor are as they were.
#[test]
fn the_fans_status_text_still_leads_with_the_chip_and_the_profile() {
    let answer = a_fans_answer(vec![a_header(
        "cpu_fan",
        serde_json::json!({ "mode": "bios" }),
        true,
        true,
    )]);
    let text = fans_status_text(&answer);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "chip          NCT6687D-R @ 0xA20");
    assert_eq!(lines[1], "profile       quiet");
    assert_eq!(lines[2], "floor         20%");
    assert_eq!(lines[3], "HEADER         RPM        DUTY     MODE");
    assert_eq!(lines[5], "CPU Tctl       42.0 C");
}

/// An answer with no headers says so, as it did.
#[test]
fn an_answer_with_no_headers_says_so() {
    let text = fans_status_text(&a_fans_answer(Vec::new()));
    assert!(text.contains("no fan headers"), "{text}");
}

#[test]
fn fans_status_text_hides_rpm_and_duty_while_fan_test_is_judging() {
    for phase in ["measuring", "spinning", "restoring", "asking"] {
        let mut answer = a_fans_answer(vec![a_header(
            "cpu_fan",
            serde_json::json!({ "mode": "bios" }),
            true,
            true,
        )]);
        answer["test"] = serde_json::json!({
            "phase": phase,
            "step": 2,
            "steps": 8,
            "message": null,
            "results": []
        });
        let text = fans_status_text(&answer);
        assert_eq!(the_mode_cell(&text, "cpu_fan"), "cpu_fan - - BIOS", "phase={phase}: {text}");
    }
    let mut answer = a_fans_answer(vec![a_header(
        "cpu_fan",
        serde_json::json!({ "mode": "bios" }),
        true,
        true,
    )]);
    answer["test"] = serde_json::json!({
        "phase": "ready",
        "step": 2,
        "steps": 8,
        "message": null,
        "results": []
    });
    assert_eq!(the_mode_cell(&fans_status_text(&answer), "cpu_fan"), "cpu_fan 1200 40% BIOS");
}

// ------------------------------------------------ the scenes CLI and the run record (#377)

/// A scratch `CANVAS_RGB_HOME` for one test, removed when the test ends. The variable is
/// process-wide, so the tests that read a record take one at a time, and the value it had
/// before is put back.
pub(super) struct TempHome {
    dir: PathBuf,
    previous: Option<std::ffi::OsString>,
    _one_at_a_time: std::sync::MutexGuard<'static, ()>,
}

impl TempHome {
    pub(super) fn new(tag: &str) -> Self {
        let one_at_a_time = super::HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("canvas-rgb-runs-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the scratch home is made");
        let previous = std::env::var_os(crate::paths::HOME_ENV);
        std::env::set_var(crate::paths::HOME_ENV, &dir);
        Self { dir, previous, _one_at_a_time: one_at_a_time }
    }

    pub(super) fn path(&self) -> &std::path::Path {
        &self.dir
    }

    /// Writes a file under the home (making its folder) and answers its path.
    pub(super) fn write(&self, name: &str, text: &str) -> String {
        let path = self.dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("the folder is made");
        }
        std::fs::write(&path, text).expect("the file is written");
        path.to_string_lossy().into_owned()
    }

    /// Every file under the home, so a dry run can be shown to have written nothing.
    pub(super) fn files(&self) -> Vec<PathBuf> {
        fn walk(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
            let Ok(entries) = std::fs::read_dir(dir) else { return };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, out);
                } else {
                    out.push(path);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.dir, &mut out);
        out.sort();
        out
    }
}

impl Drop for TempHome {
    fn drop(&mut self) {
        match &self.previous {
            Some(value) => std::env::set_var(crate::paths::HOME_ENV, value),
            None => std::env::remove_var(crate::paths::HOME_ENV),
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// An API that answers the scenes list with one fixed answer and a write with another,
/// recording every request. Any other read (the lights, say) answers the write's reply.
struct RunApi {
    list: serde_json::Value,
    reply: Result<serde_json::Value, (u16, serde_json::Value)>,
    /// What `GET STATUS` answers: by default this command line's own version.
    status: serde_json::Value,
    /// Runs when a request other than a read arrives, before it is answered.
    on_write: Option<Box<dyn Fn()>>,
    /// When set, a request other than a read fails with this error, after `on_write` ran:
    /// the daemon saw the request, and the caller learns nothing of what it did.
    write_error: Option<Box<dyn Fn() -> CliError>>,
    asked: std::sync::Mutex<Vec<(String, String, Option<String>)>>,
    status_reads: std::sync::atomic::AtomicUsize,
    /// A second scenes list, answered from the second read on (#917): a scene changed
    /// between the command's first read and the one just before it acts.
    second_list: Option<serde_json::Value>,
    scenes_reads: std::sync::atomic::AtomicUsize,
}

impl RunApi {
    fn new(list: serde_json::Value, reply: Result<serde_json::Value, (u16, serde_json::Value)>) -> Self {
        Self {
            list,
            reply,
            status: serde_json::json!({ "version": env!("CARGO_PKG_VERSION") }),
            on_write: None,
            write_error: None,
            asked: std::sync::Mutex::new(Vec::new()),
            status_reads: std::sync::atomic::AtomicUsize::new(0),
            second_list: None,
            scenes_reads: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn answering(list: serde_json::Value, reply: serde_json::Value) -> Self {
        Self::new(list, Ok(reply))
    }

    fn failing(list: serde_json::Value, status: u16, body: serde_json::Value) -> Self {
        Self::new(list, Err((status, body)))
    }

    /// The daemon's answer to `GET STATUS`.
    fn with_status(mut self, status: serde_json::Value) -> Self {
        self.status = status;
        self
    }

    /// From the second scenes read on, answer `list` instead of the first one.
    fn then_answering(mut self, list: serde_json::Value) -> Self {
        self.second_list = Some(list);
        self
    }

    /// Something to do when a write arrives, before the daemon answers it.
    fn on_write(mut self, hook: impl Fn() + 'static) -> Self {
        self.on_write = Some(Box::new(hook));
        self
    }

    /// Makes every write fail with this error once the daemon has "seen" it.
    fn write_fails_with(mut self, make: impl Fn() -> CliError + 'static) -> Self {
        self.write_error = Some(Box::new(make));
        self
    }

    /// How many times the version was asked.
    fn status_reads(&self) -> usize {
        self.status_reads.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Every request except the version read, in order.
    fn asked(&self) -> Vec<(String, String, Option<String>)> {
        self.asked.lock().unwrap().clone()
    }

    /// The one write the command sent, after the one read it made.
    fn write(&self) -> (String, String, Option<String>) {
        let asked = self.asked();
        assert_eq!(asked.len(), 2, "one read, one write: {asked:?}");
        assert_eq!(asked[0].0, "GET", "the read comes first: {asked:?}");
        asked[1].clone()
    }
}

impl Api for RunApi {
    fn call(&self, method: &str, path: &str, body: Option<&str>) -> Result<serde_json::Value, CliError> {
        if method == "GET" && path == canvas_proto::api::routes::STATUS {
            self.status_reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            return Ok(self.status.clone());
        }
        self.asked
            .lock()
            .unwrap()
            .push((method.to_string(), path.to_string(), body.map(str::to_string)));
        if method == "GET" && path == canvas_proto::api::routes::SCENES {
            let reads = self.scenes_reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            if reads >= 2 {
                if let Some(second) = &self.second_list {
                    return Ok(second.clone());
                }
            }
            return Ok(self.list.clone());
        }
        if method != "GET" {
            if let Some(hook) = &self.on_write {
                hook();
            }
            if let Some(make) = &self.write_error {
                return Err(make());
            }
        }
        match &self.reply {
            Ok(value) => Ok(value.clone()),
            Err((status, body)) => Err(CliError::Api {
                status: *status,
                message: body.get("message").and_then(|m| m.as_str()).unwrap_or_default().to_string(),
                body: Some(body.clone()),
            }),
        }
    }
}

/// The scenes the run tests read: Gaming is active (rev 4), Movie is at rev 7 with one group,
/// Sleep has no groups. Each group is a whole `Group`, because an edit reads the scene whole.
fn run_scenes() -> serde_json::Value {
    serde_json::json!({
        "active": "gaming",
        "scenes": [
            { "id": "gaming", "name": "Gaming", "rev": 4, "groups": [
                { "id": "desk", "name": "Desk", "members": ["fake:a#z0"], "plays": { "type": "off" } } ] },
            { "id": "movie", "name": "Movie", "rev": 7, "groups": [
                { "id": "lamp", "name": "Lamp", "members": ["fake:b#z0"], "plays": { "type": "off" } } ] },
            { "id": "sleep", "name": "Sleep", "rev": 2, "groups": [] },
        ],
        "group_states": []
    })
}

/// The scene the daemon answers to a create or an edit.
fn a_saved_scene() -> serde_json::Value {
    serde_json::json!({
        "id": "night", "name": "Night", "rev": 1,
        "groups": [
            { "id": "fans", "name": "Fans", "members": ["fake:a#z0"], "plays": { "type": "off" } }
        ]
    })
}

/// Two lights, one connected and one not, as `GET LIGHTS` answers them.
fn a_lights_answer() -> serde_json::Value {
    serde_json::json!({ "lights": [
        { "light": { "id": "fake:a#z0" }, "led_count": 12, "connected": true, "label": "Desk strip" },
        { "light": { "id": "fake:b#z0" }, "led_count": 3, "connected": false, "label": "Case fan" },
    ]})
}

/// A groups file under the home: one group, named `Fans`, with a brightness of 70.
fn a_groups_file(home: &TempHome) -> String {
    home.write(
        "groups.json",
        r#"[{"name":"Fans","members":["fake:a#z0"],"plays":{"type":"off"},"brightness":70}]"#,
    )
}

/// The record an earlier create of run `agent-1` would have written.
fn a_record(scenes: serde_json::Value, prior_active: &str) -> String {
    serde_json::json!({
        "run": "agent-1",
        "prior_active": prior_active,
        "before": run_scenes(),
        "scenes": scenes,
    })
    .to_string()
}

/// The record's file under a home.
fn record_at(home: &TempHome) -> PathBuf {
    home.path().join("agent-runs").join("agent-1.json")
}

/// #656 sibling: a run record over the daemon's read cap is refused before it is read.
/// The record is sparse and held with every share mode off, so an open would fail with the
/// OS's sharing error; the refusal names the cap instead.
#[cfg(windows)]
#[test]
fn a_run_record_over_the_read_cap_is_refused_without_being_read() {
    use std::os::windows::fs::OpenOptionsExt;
    let home = TempHome::new("record-cap");
    let path = home.path().join("agent-runs").join("big.json");
    std::fs::create_dir_all(path.parent().expect("the run folder")).expect("the run folder is made");
    let file = std::fs::File::create(&path).expect("the sparse record is created");
    file.set_len(crate::paths::MAX_CONFIG_BYTES + 1).expect("the length is set");
    drop(file);
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .expect("the record is held with every share mode off");

    let refused = crate::agent_run::read("big").expect_err("a record over the cap is refused");
    drop(held);
    assert!(
        refused.contains(&crate::paths::MAX_CONFIG_BYTES.to_string()),
        "the refusal names the cap: {refused}"
    );
    assert!(!refused.contains("os error 32"), "the record was opened and read: {refused}");
}

/// A record with a pending write list, as a crashed run would leave it.
fn a_record_pending(scenes: serde_json::Value, prior_active: &str, pending: serde_json::Value) -> String {
    let mut record: serde_json::Value = serde_json::from_str(&a_record(scenes, prior_active)).unwrap();
    record["pending"] = pending;
    record.to_string()
}

/// The record on disk, parsed.
fn record_json(home: &TempHome) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(record_at(home)).expect("the record is there"))
        .expect("the record is JSON")
}

/// A hook that copies the record's text at the moment a write arrives.
fn record_seen_at_write(
    path: PathBuf,
    seen: std::sync::Arc<std::sync::Mutex<String>>,
) -> impl Fn() + 'static {
    move || *seen.lock().unwrap() = std::fs::read_to_string(&path).unwrap_or_default()
}

/// A hook that makes the record's path a folder holding a file, so the next record write fails.
fn break_the_record_at_write(path: PathBuf) -> impl Fn() + 'static {
    move || {
        let _ = std::fs::remove_file(&path);
        std::fs::create_dir_all(&path).expect("the folder is made");
        std::fs::write(path.join("keep"), "x").expect("the file is written");
    }
}

#[test]
fn scenes_create_sends_the_groups_and_writes_the_run_record() {
    let home = TempHome::new("create");
    let api = RunApi::answering(run_scenes(), a_saved_scene());
    let args = CreateArgs { copy_of: None,
        name: "Night".into(),
        from: Some(a_groups_file(&home)),
        run: Some("agent-1".into()),
        dry_run: false,
    };
    assert_eq!(text_of(scenes_create(&api, &args, false).unwrap()), "created night: 1 group\n");

    let (method, path, body) = api.write();
    assert_eq!((method.as_str(), path.as_str()), ("POST", canvas_proto::api::routes::SCENES));
    let body: serde_json::Value = serde_json::from_str(body.as_deref().expect("a body")).unwrap();
    assert_eq!(body["name"], "Night");
    assert_eq!(body["groups"][0]["name"], "Fans");
    assert_eq!(body["groups"][0]["members"], serde_json::json!(["fake:a#z0"]));
    assert_eq!(body["groups"][0]["brightness"], 70);
    assert!(body.get("dry_run").is_none(), "a real create sends no dry_run: {body}");

    let record: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(record_at(&home)).expect("the record is written")).unwrap();
    assert_eq!(record["run"], "agent-1");
    assert_eq!(record["prior_active"], "gaming", "the active scene before the run: {record}");
    assert_eq!(record["before"], run_scenes(), "the list at the run's first write: {record}");
    assert_eq!(
        record["scenes"],
        serde_json::json!([{ "id": "night", "name": "Night", "rev": 1, "fingerprint": "e170fdb2b163cc16baa776a3e181827fdf384128b642f3a6aa1d619109513688" }]),
        "{record}"
    );
    assert!(record.get("pending").is_none(), "the pending create is cleared: {record}");
}

#[test]
fn a_second_create_by_the_same_run_keeps_its_first_before() {
    let home = TempHome::new("create-twice");
    let first = a_record(serde_json::json!([{ "id": "night", "name": "Night", "rev": 3 }]), "movie");
    home.write("agent-runs/agent-1.json", &first);
    let api = RunApi::answering(run_scenes(), a_saved_scene());
    let args = CreateArgs { copy_of: None,
        name: "Night".into(),
        from: Some(a_groups_file(&home)),
        run: Some("agent-1".into()),
        dry_run: false,
    };
    scenes_create(&api, &args, false).unwrap();
    let record: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(record_at(&home)).unwrap()).unwrap();
    assert_eq!(record["prior_active"], "movie", "the record keeps the scene the run started from");
    assert_eq!(
        record["scenes"],
        serde_json::json!([{ "id": "night", "name": "Night", "rev": 1, "fingerprint": "e170fdb2b163cc16baa776a3e181827fdf384128b642f3a6aa1d619109513688" }]),
        "the scene is noted once, at its latest rev: {record}"
    );
}

#[test]
fn scenes_create_refuses_a_name_another_scene_has_whatever_its_case() {
    let home = TempHome::new("clash");
    let api = RunApi::answering(run_scenes(), a_saved_scene());
    let args =
        CreateArgs { copy_of: None, name: " GAMING ".into(), from: None, run: Some("agent-1".into()), dry_run: false };
    let error = scenes_create(&api, &args, false).expect_err("the name is taken");
    assert_eq!(
        error.to_string(),
        "a scene named \"GAMING\" already exists (id gaming); pick another name"
    );
    assert_eq!(error.exit_code(), 1);
    assert_eq!(api.asked().len(), 1, "only the list was read: {:?}", api.asked());
    assert!(home.files().is_empty(), "nothing was written: {:?}", home.files());
}

#[test]
fn a_dry_run_writes_no_record_and_no_scene_copy() {
    let home = TempHome::new("dry-run");
    let api =
        RunApi::answering(run_scenes(), serde_json::json!({ "saved": false, "scene": a_saved_scene() }));
    let args = CreateArgs { copy_of: None,
        name: "Night".into(),
        from: Some(a_groups_file(&home)),
        run: Some("agent-1".into()),
        dry_run: true,
    };
    assert_eq!(
        text_of(scenes_create(&api, &args, false).unwrap()),
        "would create night: 1 group (nothing saved)\n"
    );
    let (_, _, body) = api.write();
    let body: serde_json::Value = serde_json::from_str(body.as_deref().expect("a body")).unwrap();
    assert_eq!(body["dry_run"], true, "the daemon runs the checks and saves nothing");
    assert_eq!(
        home.files(),
        vec![home.path().join("groups.json")],
        "the only file is the one the test wrote: a dry run saves nothing"
    );
    match scenes_create(&api, &args, true).unwrap() {
        Output::Json(value) => {
            assert_eq!(value["saved"], false);
            assert_eq!(value["run"], "agent-1");
            assert_eq!(value["scene"]["id"], "night");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn scenes_create_without_a_run_writes_no_record() {
    let home = TempHome::new("no-run");
    let api = RunApi::answering(run_scenes(), a_saved_scene());
    let args = CreateArgs { copy_of: None, name: "Night".into(), from: None, run: None, dry_run: false };
    assert_eq!(text_of(scenes_create(&api, &args, false).unwrap()), "created night: 1 group\n");
    let (_, _, body) = api.write();
    let body: serde_json::Value = serde_json::from_str(body.as_deref().expect("a body")).unwrap();
    assert!(body.get("groups").is_none(), "no --from, no groups: {body}");
    assert!(home.files().is_empty(), "no --run, no record: {:?}", home.files());
}

#[test]
fn the_json_answer_of_a_create_is_one_document_with_the_run_and_the_scene() {
    let home = TempHome::new("create-json");
    let api = RunApi::answering(run_scenes(), a_saved_scene());
    let args = CreateArgs { copy_of: None, name: "Night".into(), from: None, run: Some("agent-1".into()), dry_run: false };
    match scenes_create(&api, &args, true).unwrap() {
        Output::Json(value) => {
            assert_eq!(value["saved"], true);
            assert_eq!(value["run"], "agent-1");
            assert_eq!(value["scene"]["id"], "night");
            assert_eq!(value["scene"]["rev"], 1);
            assert_eq!(value["scene"]["groups"][0]["id"], "fans");
            assert_eq!(value["scene"]["groups"][0]["plays"], serde_json::json!({ "type": "off" }));
        }
        other => panic!("{other:?}"),
    }
    assert!(record_at(&home).is_file(), "a real create writes the record");
}

#[test]
fn scenes_edit_sends_the_rev_it_read_and_updates_the_record() {
    let home = TempHome::new("edit");
    home.write(
        "agent-runs/agent-1.json",
        &a_record(serde_json::json!([{ "id": "movie", "name": "Movie", "rev": 7 }]), "gaming"),
    );
    let api = RunApi::answering(
        run_scenes(),
        serde_json::json!({
            "id": "movie", "name": "Movie", "rev": 8,
            "groups": [
                { "id": "lamp", "name": "Lamp", "members": ["fake:b#z0"], "plays": { "type": "off" } },
                { "id": "wall", "name": "Wall", "members": ["fake:c#z0"], "plays": { "type": "off" } },
            ]
        }),
    );
    let groups = home.write(
        "groups.json",
        r#"[{"name":"Lamp","members":["fake:b#z0"],"plays":{"type":"off"}},{"name":"Wall","members":["fake:c#z0"],"plays":{"type":"off"},"brightness":40}]"#,
    );
    let args = EditArgs { scene: "movie".into(), from: groups, run: "agent-1".into(), dry_run: false };
    assert_eq!(text_of(scenes_edit(&api, &args, false).unwrap()), "saved movie: 2 groups\n");

    let (method, path, body) = api.write();
    assert_eq!((method.as_str(), path.as_str()), ("PUT", "/api/v1/scenes/movie"));
    let body: serde_json::Value = serde_json::from_str(body.as_deref().expect("a body")).unwrap();
    assert_eq!(body["expected_rev"], 7, "the rev it read goes with the write: {body}");
    assert_eq!(body["scene"]["id"], "movie");
    assert_eq!(body["scene"]["groups"][0]["id"], "lamp", "a group of the same name keeps its id");
    assert_eq!(body["scene"]["groups"][1]["id"], "wall", "a new group gets its name's id");
    assert_eq!(body["scene"]["groups"][1]["brightness"], 40);

    // The scene as it was is copied first, so the edit can be undone.
    let copy = std::fs::read_to_string(home.path().join("agent-runs/agent-1/movie.rev7.json"))
        .expect("the copy is written before the call");
    assert!(copy.contains("\"Lamp\""), "the copy is the whole scene: {copy}");

    let record: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(record_at(&home)).unwrap()).unwrap();
    assert_eq!(
        record["scenes"],
        serde_json::json!([{ "id": "movie", "name": "Movie", "rev": 8, "fingerprint": "d27c02b9294e110c030ff1ad8aa682538d7faec9ca5ca5e36304d086038d974b" }]),
        "the record follows the scene's rev: {record}"
    );
}

/// #856 case 3, for a scene: deleted and made again at the same rev with other groups. The rev
/// matches what the run saved, so only the content tells the run's scene from the other one.
#[test]
fn a_scene_recreated_at_the_same_rev_with_other_groups_is_not_deleted() {
    let _home = TempHome::new("scene-recreated");
    let api = RunApi::answering(run_scenes(), a_saved_scene());
    let create = CreateArgs { name: "Night".into(), from: None, copy_of: None, run: Some("agent-1".into()), dry_run: false };
    scenes_create(&api, &create, false).unwrap();

    let mut list = run_scenes();
    let mut recreated = a_saved_scene();
    recreated["groups"][0]["brightness"] = serde_json::json!(40);
    list["scenes"].as_array_mut().expect("a list").push(recreated);
    let api = RunApi::answering(list, serde_json::json!({ "deleted": true }));
    let delete = DeleteArgs { scene: "night".into(), run: "agent-1".into(), force: false, dry_run: false };
    let error = scenes_delete(&api, &delete, false).unwrap_err();
    assert!(
        error.to_string().contains("changed since run agent-1 saved it"),
        "recreated at the same rev, the delete is refused: {error}"
    );

    // --force keeps its present meaning: it deletes the changed scene anyway.
    let mut list = run_scenes();
    let mut recreated = a_saved_scene();
    recreated["groups"][0]["brightness"] = serde_json::json!(40);
    list["scenes"].as_array_mut().expect("a list").push(recreated);
    let api = RunApi::answering(list, serde_json::json!({ "deleted": true }));
    let forced = DeleteArgs { force: true, ..delete };
    assert_eq!(text_of(scenes_delete(&api, &forced, false).unwrap()), "deleted night\n");
}

/// #856 case 4, for a scene: the person edits the run's scene, the run edits it again (an edit
/// always works), and from then on the run must never delete it, even though the scene is
/// exactly what the run last saved at the rev it saved it.
#[test]
fn a_scene_the_person_edited_and_the_run_edited_is_not_deleted_by_the_run_again() {
    let home = TempHome::new("scene-edit-over");
    let api = RunApi::answering(run_scenes(), a_saved_scene());
    let create = CreateArgs { name: "Night".into(), from: None, copy_of: None, run: Some("agent-1".into()), dry_run: false };
    scenes_create(&api, &create, false).unwrap();

    // The person edits Night in the app: rev 2, their own brightness.
    let mut list = run_scenes();
    let mut persons = a_saved_scene();
    persons["rev"] = serde_json::json!(2);
    persons["groups"][0]["brightness"] = serde_json::json!(30);
    list["scenes"].as_array_mut().expect("a list").push(persons);
    let mut saved = a_saved_scene();
    saved["rev"] = serde_json::json!(3);
    let api = RunApi::answering(list, saved);
    let groups = home.write(
        "groups.json",
        r#"[{"name":"Fans","members":["fake:a#z0"],"plays":{"type":"off"}}]"#,
    );
    let edit = EditArgs { scene: "night".into(), from: groups, run: "agent-1".into(), dry_run: false };
    scenes_edit(&api, &edit, false).unwrap();

    // The scene as the run left it, at the rev it left it: still not the run's to delete.
    let mut list = run_scenes();
    let mut now = a_saved_scene();
    now["rev"] = serde_json::json!(3);
    list["scenes"].as_array_mut().expect("a list").push(now);
    let api = RunApi::answering(list, serde_json::json!({ "deleted": true }));
    let delete = DeleteArgs { scene: "night".into(), run: "agent-1".into(), force: false, dry_run: false };
    let error = scenes_delete(&api, &delete, false).unwrap_err();
    assert!(
        error.to_string().contains("changed since run agent-1 saved it"),
        "the person's edit is in the scene's history, so the delete is refused at the same rev: {error}"
    );
}

#[test]
fn an_edit_keeps_a_group_shape_the_file_does_not_name() {
    // #510: a groups file that names no shape leaves each group's shape as the owner set it.
    // Without that, every CLI edit turned a ring or line group back into each light, silently.
    let home = TempHome::new("edit-sequence");
    home.write(
        "agent-runs/agent-1.json",
        &a_record(serde_json::json!([{ "id": "movie", "name": "Movie", "rev": 7 }]), "gaming"),
    );
    let mut list = run_scenes();
    list["scenes"][1]["groups"] = serde_json::json!([
        { "id": "lamp", "name": "Lamp", "members": ["fake:b#z0", "fake:c#z0"],
          "plays": { "type": "off" }, "sequence": "ring" },
        { "id": "wall", "name": "Wall", "members": ["fake:d#z0"], "plays": { "type": "off" },
          "sequence": "line" },
    ]);
    let api = RunApi::answering(list, a_saved_scene());
    let groups = home.write(
        "groups.json",
        r#"[{"name":"Lamp","members":["fake:b#z0","fake:c#z0"],"plays":{"type":"off"},"brightness":40},{"name":"Wall","members":["fake:d#z0"],"plays":{"type":"off"}},{"name":"Desk","members":["fake:e#z0"],"plays":{"type":"off"}}]"#,
    );
    let args = EditArgs { scene: "movie".into(), from: groups, run: "agent-1".into(), dry_run: false };
    scenes_edit(&api, &args, false).unwrap();

    let (_, _, body) = api.write();
    let body: serde_json::Value = serde_json::from_str(body.as_deref().expect("a body")).unwrap();
    assert_eq!(body["scene"]["groups"][0]["brightness"], 40, "the edit itself landed: {body}");
    // The daemon stores the body it is sent, so reading it back as a scene is the scene the
    // editor sees after the edit.
    let sent: canvas_proto::scene::Scene =
        serde_json::from_value(body["scene"].clone()).expect("the body is a scene");
    assert_eq!(
        sent.groups[0].sequence,
        Some(canvas_proto::scene::SequenceShape::Ring),
        "Lamp keeps its One ring: {body}"
    );
    assert_eq!(
        sent.groups[1].sequence,
        Some(canvas_proto::scene::SequenceShape::Line),
        "Wall keeps its One line: {body}"
    );
    assert_eq!(sent.groups[2].sequence, None, "a new group starts at each light: {body}");
}

#[test]
fn a_groups_file_names_a_shape_and_a_renamed_group_keeps_it() {
    // #504 item 3: the file's `sequence` is the shape the edit asks for, so a renamed group
    // keeps the one the file names, and `"each"` takes a group back to each light.
    let home = TempHome::new("edit-named-sequence");
    home.write(
        "agent-runs/agent-1.json",
        &a_record(serde_json::json!([{ "id": "movie", "name": "Movie", "rev": 7 }]), "gaming"),
    );
    let mut list = run_scenes();
    list["scenes"][1]["groups"] = serde_json::json!([
        { "id": "lamp", "name": "Lamp", "members": ["fake:b#z0"], "plays": { "type": "off" },
          "sequence": "ring" },
        { "id": "shelf", "name": "Shelf", "members": ["fake:c#z0"], "plays": { "type": "off" },
          "sequence": "ring" },
    ]);
    let api = RunApi::answering(list, a_saved_scene());
    let groups = home.write(
        "groups.json",
        r#"[{"name":"Lamp Desk","members":["fake:b#z0"],"plays":{"type":"off"},"sequence":"line"},{"name":"Shelf","members":["fake:c#z0"],"plays":{"type":"off"},"sequence":"each"},{"name":"Desk","members":["fake:d#z0"],"plays":{"type":"off"},"sequence":"ring"}]"#,
    );
    let args = EditArgs { scene: "movie".into(), from: groups, run: "agent-1".into(), dry_run: false };
    scenes_edit(&api, &args, false).unwrap();

    let (_, _, body) = api.write();
    let body: serde_json::Value = serde_json::from_str(body.as_deref().expect("a body")).unwrap();
    let sent: canvas_proto::scene::Scene =
        serde_json::from_value(body["scene"].clone()).expect("the body is a scene");
    assert_eq!(sent.groups[0].id, "lamp-desk", "the rename makes a new group: {body}");
    assert_eq!(
        sent.groups[0].sequence,
        Some(canvas_proto::scene::SequenceShape::Line),
        "the renamed group keeps the shape the file names: {body}"
    );
    assert_eq!(sent.groups[1].id, "shelf", "a group of the same name keeps its id: {body}");
    assert_eq!(sent.groups[1].sequence, None, "\"each\" takes it back to each light: {body}");
    assert_eq!(
        sent.groups[2].sequence,
        Some(canvas_proto::scene::SequenceShape::Ring),
        "a new group takes the file's shape: {body}"
    );
}

#[test]
fn a_groups_file_names_the_shape_a_create_asks_for() {
    // #504 item 3: a scene is made as a ring or a line in one request, and `"each"` is simply
    // no shape on the wire, as `NewGroup` reads an absent `sequence`.
    let home = TempHome::new("create-sequence");
    let api = RunApi::answering(run_scenes(), a_saved_scene());
    let groups = home.write(
        "groups.json",
        r#"[{"name":"Ring","members":["fake:a#z0"],"plays":{"type":"off"},"sequence":"ring"},{"name":"Each","members":["fake:b#z0"],"plays":{"type":"off"},"sequence":"each"},{"name":"Plain","members":["fake:c#z0"],"plays":{"type":"off"}}]"#,
    );
    let args = CreateArgs { copy_of: None,
        name: "Night".into(),
        from: Some(groups),
        run: Some("agent-1".into()),
        dry_run: false,
    };
    scenes_create(&api, &args, false).unwrap();

    let (_, _, body) = api.write();
    let body: serde_json::Value = serde_json::from_str(body.as_deref().expect("a body")).unwrap();
    assert_eq!(body["groups"][0]["sequence"], "ring", "{body}");
    assert!(body["groups"][1].get("sequence").is_none(), "\"each\" sends no shape: {body}");
    assert!(body["groups"][2].get("sequence").is_none(), "no shape sends none: {body}");
}

#[test]
fn a_dry_run_of_an_edit_sends_no_copy_and_writes_no_record() {
    let home = TempHome::new("edit-dry-run");
    let record = a_record(serde_json::json!([{ "id": "movie", "name": "Movie", "rev": 7 }]), "gaming");
    home.write("agent-runs/agent-1.json", &record);
    let api = RunApi::answering(
        run_scenes(),
        serde_json::json!({ "saved": false, "scene": {
            "id": "movie", "name": "Movie", "rev": 8, "groups": [] } }),
    );
    let groups = home.write("groups.json", r#"[{"name":"Lamp","members":["fake:b#z0"],"plays":{"type":"off"}}]"#);
    let args = EditArgs { scene: "movie".into(), from: groups, run: "agent-1".into(), dry_run: true };
    assert_eq!(text_of(scenes_edit(&api, &args, false).unwrap()), "would save movie: 0 groups (nothing saved)\n");
    let (method, path, body) = api.write();
    assert_eq!((method.as_str(), path.as_str()), ("PUT", "/api/v1/scenes/movie"));
    let body: serde_json::Value = serde_json::from_str(body.as_deref().expect("a body")).unwrap();
    assert_eq!(body["dry_run"], true, "the edit's dry run tells the daemon to save nothing: {body}");
    assert_eq!(
        std::fs::read_to_string(record_at(&home)).unwrap(),
        record,
        "a dry run leaves the record as it was"
    );
    assert!(
        !home.path().join("agent-runs/agent-1").exists(),
        "a dry run writes no copy: {:?}",
        home.files()
    );
}

#[test]
fn a_stale_rev_is_a_409_and_the_record_does_not_change() {
    let home = TempHome::new("stale");
    let record = a_record(serde_json::json!([{ "id": "movie", "name": "Movie", "rev": 7 }]), "gaming");
    home.write("agent-runs/agent-1.json", &record);
    let api = RunApi::failing(
        run_scenes(),
        409,
        serde_json::json!({
            "error": "conflict", "message": "this scene was changed in another window",
            "scene": { "id": "movie", "name": "Movie", "rev": 9, "groups": [] }
        }),
    );
    let groups = home.write("groups.json", r#"[{"name":"Lamp","members":["fake:b#z0"],"plays":{"type":"off"}}]"#);
    let args = EditArgs { scene: "movie".into(), from: groups, run: "agent-1".into(), dry_run: false };
    let error = scenes_edit(&api, &args, false).expect_err("the rev is stale");
    assert_eq!(error.exit_code(), 1);
    let text = error.to_string();
    assert!(text.contains("409"), "{text}");
    assert!(text.contains("scene movie is at rev 9 now"), "the current rev is shown: {text}");
    assert_eq!(
        record_json(&home),
        serde_json::from_str::<serde_json::Value>(&record).unwrap(),
        "the daemon refused the write, so the record is as it was and holds no pending entry"
    );
    assert!(
        home.path().join("agent-runs/agent-1/movie.rev7.json").is_file(),
        "the copy was taken before the write, so the scene as it was is kept"
    );
}

#[test]
fn an_edit_or_a_delete_of_a_scene_the_run_did_not_make_is_refused() {
    let home = TempHome::new("not-made");
    let record = a_record(serde_json::json!([{ "id": "movie", "name": "Movie", "rev": 7 }]), "gaming");
    home.write("agent-runs/agent-1.json", &record);
    let groups = home.write("groups.json", r#"[{"name":"Lamp","members":["fake:b#z0"],"plays":{"type":"off"}}]"#);
    let api = RunApi::answering(run_scenes(), serde_json::Value::Null);
    let edit = EditArgs { scene: "sleep".into(), from: groups, run: "agent-1".into(), dry_run: false };
    let error = scenes_edit(&api, &edit, false).expect_err("the run did not make sleep");
    assert_eq!(error.to_string(), "sleep was not made by run agent-1; nothing changed");
    assert_eq!(error.exit_code(), 1);
    let delete = DeleteArgs { scene: "sleep".into(), run: "agent-1".into(), force: true, dry_run: false };
    let error = scenes_delete(&api, &delete, false).expect_err("the run did not make sleep");
    assert_eq!(error.to_string(), "sleep was not made by run agent-1; nothing changed");
    assert!(
        api.asked().iter().all(|(method, _, _)| method == "GET"),
        "nothing was sent: {:?}",
        api.asked()
    );
    assert_eq!(std::fs::read_to_string(record_at(&home)).unwrap(), record);
}

#[test]
fn a_missing_or_unreadable_run_record_refuses_an_edit_and_a_delete() {
    let home = TempHome::new("no-record");
    let groups = home.write("groups.json", r#"[{"name":"Lamp","members":["fake:b#z0"],"plays":{"type":"off"}}]"#);
    let api = RunApi::answering(run_scenes(), serde_json::Value::Null);
    let edit = EditArgs { scene: "movie".into(), from: groups, run: "agent-9".into(), dry_run: false };
    assert_eq!(
        scenes_edit(&api, &edit, false).unwrap_err().to_string(),
        "no record of run agent-9; nothing changed"
    );
    let delete = DeleteArgs { scene: "movie".into(), run: "agent-9".into(), force: false, dry_run: false };
    assert_eq!(
        scenes_delete(&api, &delete, false).unwrap_err().to_string(),
        "no record of run agent-9; nothing changed"
    );
    assert!(api.asked().is_empty(), "nothing was read or sent: {:?}", api.asked());

    // A record that is there and cannot be read refuses the same way.
    home.write("agent-runs/agent-9.json", "{ this is not a record");
    assert_eq!(
        scenes_delete(&api, &delete, false).unwrap_err().to_string(),
        "no record of run agent-9; nothing changed"
    );
    assert!(api.asked().is_empty(), "still nothing was read or sent: {:?}", api.asked());
}

#[test]
fn a_delete_of_the_active_scene_names_the_one_to_switch_to_first() {
    let home = TempHome::new("active");
    home.write(
        "agent-runs/agent-1.json",
        &a_record(serde_json::json!([{ "id": "gaming", "name": "Gaming", "rev": 4 }]), "movie"),
    );
    let api = RunApi::answering(run_scenes(), serde_json::Value::Null);
    // --force skips only the rev check, never this one.
    let args = DeleteArgs { scene: "gaming".into(), run: "agent-1".into(), force: true, dry_run: false };
    let error = scenes_delete(&api, &args, false).expect_err("the active scene is refused");
    assert_eq!(
        error.to_string(),
        "Gaming is the active scene. Switch first: canvas-rgb scenes set \"movie\""
    );
    assert_eq!(error.exit_code(), 1);
    assert!(
        api.asked().iter().all(|(method, _, _)| method == "GET"),
        "nothing was sent: {:?}",
        api.asked()
    );
}

#[test]
fn a_scene_that_changed_since_the_run_made_it_needs_force() {
    let home = TempHome::new("changed");
    let record = a_record(serde_json::json!([{ "id": "movie", "name": "Movie", "rev": 3 }]), "gaming");
    home.write("agent-runs/agent-1.json", &record);

    let api = RunApi::answering(run_scenes(), serde_json::Value::Null);
    let args = DeleteArgs { scene: "movie".into(), run: "agent-1".into(), force: false, dry_run: false };
    let error = scenes_delete(&api, &args, false).expect_err("the rev changed");
    assert_eq!(
        error.to_string(),
        "Movie changed since run agent-1 made it (rev 7, was 3); nothing deleted. Use --force to delete it anyway."
    );
    assert_eq!(error.exit_code(), 1);
    assert_eq!(api.asked().len(), 1, "nothing was sent: {:?}", api.asked());
    assert_eq!(std::fs::read_to_string(record_at(&home)).unwrap(), record);

    let api = RunApi::answering(run_scenes(), serde_json::Value::Null);
    let args = DeleteArgs { scene: "movie".into(), run: "agent-1".into(), force: true, dry_run: false };
    assert_eq!(text_of(scenes_delete(&api, &args, false).unwrap()), "deleted movie\n");
    let (method, path, body) = api.asked().into_iter().last().expect("the delete was sent");
    assert_eq!((method.as_str(), path.as_str()), ("DELETE", "/api/v1/scenes/movie"));
    assert!(body.is_none(), "a delete sends no body");
    let copy = std::fs::read_to_string(home.path().join("agent-runs/agent-1/movie.rev7.json"))
        .expect("the copy is written before the delete");
    let copy: serde_json::Value = serde_json::from_str(&copy).unwrap();
    assert_eq!(copy["rev"], 7, "the copy is the scene it is deleting: {copy}");
    let record: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(record_at(&home)).unwrap()).unwrap();
    assert_eq!(record["scenes"], serde_json::json!([]), "the scene is not the run's any more: {record}");
}

/// #917: the person edits the scene between the delete's first read and the delete itself.
/// The re-read just before deleting refuses (nothing is sent, no copy is taken), and
/// `--force` still deletes, copying the scene as it now is.
#[test]
fn a_scene_edited_between_the_read_and_the_delete_is_not_deleted() {
    let home = TempHome::new("delete-edited");
    let record = a_record(serde_json::json!([{ "id": "movie", "name": "Movie", "rev": 7 }]), "gaming");
    home.write("agent-runs/agent-1.json", &record);
    let mut edited = run_scenes();
    edited["scenes"][1]["rev"] = serde_json::json!(8);
    edited["scenes"][1]["groups"][0]["brightness"] = serde_json::json!(40);
    let api = RunApi::answering(run_scenes(), serde_json::Value::Null).then_answering(edited.clone());
    let args = DeleteArgs { scene: "movie".into(), run: "agent-1".into(), force: false, dry_run: false };
    let error = scenes_delete(&api, &args, false).expect_err("the intervening edit refuses the delete");
    assert!(
        error.to_string().contains("changed"),
        "the refusal names the change: {error}"
    );
    assert!(
        api.asked().iter().all(|(method, _, _)| method == "GET"),
        "no DELETE was sent: {:?}",
        api.asked()
    );
    assert!(
        !home.path().join("agent-runs/agent-1/movie.rev7.json").exists(),
        "no copy of the stale read was taken"
    );
    assert_eq!(std::fs::read_to_string(record_at(&home)).unwrap(), record);

    let api = RunApi::answering(run_scenes(), serde_json::Value::Null).then_answering(edited);
    let forced = DeleteArgs { force: true, ..args };
    assert_eq!(text_of(scenes_delete(&api, &forced, false).unwrap()), "deleted movie\n");
    let copy = std::fs::read_to_string(home.path().join("agent-runs/agent-1/movie.rev8.json"))
        .expect("the copy is the scene as it now is");
    let copy: serde_json::Value = serde_json::from_str(&copy).unwrap();
    assert_eq!(copy["rev"], 8, "the edited scene was the one deleted: {copy}");
    assert_eq!(copy["groups"][0]["brightness"], serde_json::json!(40));
}

#[test]
fn a_delete_that_fails_still_leaves_the_copy_and_the_record() {
    let home = TempHome::new("delete-fails");
    let record = a_record(serde_json::json!([{ "id": "movie", "name": "Movie", "rev": 7 }]), "gaming");
    home.write("agent-runs/agent-1.json", &record);
    let api = RunApi::failing(run_scenes(), 500, serde_json::json!({ "error": "internal", "message": "the save failed" }));
    let args = DeleteArgs { scene: "movie".into(), run: "agent-1".into(), force: false, dry_run: false };
    let error = scenes_delete(&api, &args, false).expect_err("the daemon failed");
    assert_eq!(error.exit_code(), 1);
    let copy = std::fs::read_to_string(home.path().join("agent-runs/agent-1/movie.rev7.json"))
        .expect("the copy is written before the call");
    assert!(copy.contains("\"Movie\""), "the copy is the whole scene: {copy}");
    let after = record_json(&home);
    assert_eq!(
        after["scenes"],
        serde_json::json!([{ "id": "movie", "name": "Movie", "rev": 7 }]),
        "the record still lists the scene: {after}"
    );
    assert_eq!(
        after["pending"],
        serde_json::json!([{ "op": "delete", "scene": "movie" }]),
        "a 5xx leaves the outcome unknown, so the delete stays pending: {after}"
    );
    let _ = record;
}

#[test]
fn a_scene_copy_that_cannot_be_written_sends_nothing() {
    let home = TempHome::new("copy-fails");
    let record = a_record(serde_json::json!([{ "id": "movie", "name": "Movie", "rev": 7 }]), "gaming");
    home.write("agent-runs/agent-1.json", &record);
    // A file where the run's folder must be: the copy cannot be written.
    home.write("agent-runs/agent-1", "not a folder");
    let api = RunApi::answering(run_scenes(), a_saved_scene());
    let groups = home.write("groups.json", r#"[{"name":"Lamp","members":["fake:b#z0"],"plays":{"type":"off"}}]"#);
    let args = EditArgs { scene: "movie".into(), from: groups, run: "agent-1".into(), dry_run: false };
    let error = scenes_edit(&api, &args, false).expect_err("the copy cannot be written");
    assert!(error.to_string().contains("could not save the scene"), "{error}");
    assert_eq!(error.exit_code(), 1);
    assert_eq!(api.asked().len(), 1, "only the read: the daemon was never called: {:?}", api.asked());
    assert_eq!(std::fs::read_to_string(record_at(&home)).unwrap(), record);
}

/// #946 (A-211): the daemon slugs "Café lights" to `café-lights`, an id no run id allows.
/// A run could neither edit nor delete such a scene, because its safety copy was refused.
/// The copy now gets a hashed ASCII name and the edit goes through.
#[test]
fn a_run_edits_a_scene_whose_id_has_letters_outside_ascii() {
    let home = TempHome::new("scene-cafe-copy");
    let record = a_record(
        serde_json::json!([{ "id": "café-lights", "name": "Café lights", "rev": 7 }]),
        "gaming",
    );
    home.write("agent-runs/agent-1.json", &record);
    let list = serde_json::json!({
        "active": "gaming",
        "scenes": [
            { "id": "gaming", "name": "Gaming", "rev": 4, "groups": [
                { "id": "desk", "name": "Desk", "members": ["fake:a#z0"], "plays": { "type": "off" } } ] },
            { "id": "café-lights", "name": "Café lights", "rev": 7, "groups": [
                { "id": "lamp", "name": "Lamp", "members": ["fake:b#z0"], "plays": { "type": "off" } } ] },
        ],
        "group_states": []
    });
    let api = RunApi::answering(
        list,
        serde_json::json!({
            "id": "café-lights", "name": "Café lights", "rev": 8,
            "groups": [
                { "id": "lamp", "name": "Lamp", "members": ["fake:b#z0"], "plays": { "type": "off" } }
            ]
        }),
    );
    let groups = home.write(
        "groups.json",
        r#"[{"name":"Lamp","members":["fake:b#z0"],"plays":{"type":"off"}}]"#,
    );
    let args = EditArgs { scene: "Café lights".into(), from: groups, run: "agent-1".into(), dry_run: false };
    assert_eq!(text_of(scenes_edit(&api, &args, false).unwrap()), "saved café-lights: 1 group\n");

    let (method, path, _) = api.write();
    assert_eq!((method.as_str(), path.as_str()), ("PUT", "/api/v1/scenes/caf%C3%A9-lights"));

    // The copy is written first, under a name that works, holding the whole scene.
    let run_folder = home.path().join("agent-runs/agent-1");
    let copies: Vec<_> = std::fs::read_dir(&run_folder)
        .expect("the run folder exists")
        .map(|entry| entry.expect("a copy").path())
        .collect();
    assert_eq!(copies.len(), 1, "one copy: {copies:?}");
    let file = copies[0].file_name().unwrap().to_string_lossy().into_owned();
    assert!(file.is_ascii(), "the copy's name works: {file}");
    assert!(file.ends_with(".rev7.json"), "the copy keeps the rev: {file}");
    let copy = std::fs::read_to_string(&copies[0]).unwrap();
    assert!(copy.contains("Café lights"), "the copy is the whole scene: {copy}");
}

#[test]
fn a_bad_run_id_is_refused_before_anything_is_read_or_written() {
    let home = TempHome::new("bad-id");
    let too_long = "a".repeat(65);
    for run in [
        "../x", "", too_long.as_str(), ".", ".x", "x.", "con", "NUL", "com1", "lpt9.json",
        "com0", "LPT0", "conin$", "conout$",
    ] {
        let api = RunApi::answering(run_scenes(), a_saved_scene());
        let create = CreateArgs { copy_of: None, name: "Night".into(), from: None, run: Some(run.to_string()), dry_run: false };
        let error = scenes_create(&api, &create, false).expect_err("not a run id");
        assert!(error.to_string().contains("is not a run id"), "{run:?}: {error}");
        assert_eq!(error.exit_code(), 1);
        let edit = EditArgs { scene: "movie".into(), from: "groups.json".into(), run: run.to_string(), dry_run: false };
        assert!(
            scenes_edit(&api, &edit, false).unwrap_err().to_string().contains("is not a run id"),
            "{run:?} on an edit"
        );
        let delete = DeleteArgs { scene: "movie".into(), run: run.to_string(), force: false, dry_run: false };
        assert!(
            scenes_delete(&api, &delete, false).unwrap_err().to_string().contains("is not a run id"),
            "{run:?} on a delete"
        );
        assert!(api.asked().is_empty(), "{run:?}: nothing was sent: {:?}", api.asked());
    }
    assert!(home.files().is_empty(), "nothing was written: {:?}", home.files());
}

#[test]
fn an_older_daemon_is_sent_nothing_for_a_create_from_a_file_a_dry_run_or_an_edit() {
    let home = TempHome::new("old-daemon");
    let own = env!("CARGO_PKG_VERSION");
    let groups = a_groups_file(&home);
    let record = a_record(serde_json::json!([{ "id": "movie", "name": "Movie", "rev": 7 }]), "gaming");
    home.write("agent-runs/agent-1.json", &record);
    let files = home.files();
    for which in 0..4 {
        let api = RunApi::answering(run_scenes(), a_saved_scene())
            .with_status(serde_json::json!({ "version": "0.0.1" }));
        let create = |from: Option<String>, dry_run: bool| CreateArgs { copy_of: None,
            name: "Night".into(),
            from,
            run: Some("agent-1".into()),
            dry_run,
        };
        let edit = |dry_run: bool| EditArgs {
            scene: "movie".into(),
            from: groups.clone(),
            run: "agent-1".into(),
            dry_run,
        };
        let (what, result) = match which {
            0 => ("create --from", scenes_create(&api, &create(Some(groups.clone()), false), false)),
            1 => ("create --dry-run", scenes_create(&api, &create(None, true), false)),
            2 => ("edit", scenes_edit(&api, &edit(false), false)),
            _ => ("edit --dry-run", scenes_edit(&api, &edit(true), false)),
        };
        let error = result.expect_err(what);
        let text = error.to_string();
        assert!(text.contains("0.0.1") && text.contains(own), "{what}: both versions are named: {text}");
        assert!(text.contains("restart canvas-rgb"), "{what}: {text}");
        assert_eq!(error.exit_code(), 1, "{what}");
        assert!(api.asked().is_empty(), "{what}: no request but the version read: {:?}", api.asked());
        assert_eq!(api.status_reads(), 1, "{what}");
        assert_eq!(home.files(), files, "{what}: nothing was written");
    }
    assert_eq!(std::fs::read_to_string(record_at(&home)).unwrap(), record);
}

#[test]
fn a_plain_create_never_asks_the_version_and_a_newer_daemon_passes_the_gate() {
    let home = TempHome::new("gate-open");
    let api = RunApi::answering(run_scenes(), a_saved_scene())
        .with_status(serde_json::json!({ "version": "0.0.1" }));
    let args = CreateArgs { copy_of: None, name: "Night".into(), from: None, run: None, dry_run: false };
    scenes_create(&api, &args, false).unwrap();
    assert_eq!(api.status_reads(), 0, "a plain create sends nothing an old daemon misreads");

    let api = RunApi::answering(run_scenes(), a_saved_scene())
        .with_status(serde_json::json!({ "version": "99.0.0" }));
    let args = CreateArgs { copy_of: None, name: "Night".into(), from: Some(a_groups_file(&home)), run: None, dry_run: false };
    scenes_create(&api, &args, false).unwrap();
    assert_eq!(api.status_reads(), 1);
    api.write();
}

#[test]
fn versions_compare_by_their_three_numbers_and_an_unreadable_one_is_refused() {
    let ask = |reported: serde_json::Value, own: &str| {
        let api = RunApi::answering(run_scenes(), a_saved_scene()).with_status(reported);
        check_daemon_version(&api, own)
    };
    assert!(ask(serde_json::json!({ "version": "0.10.0" }), "0.9.0").is_ok(), "0.10.0 is newer than 0.9.0");
    assert!(ask(serde_json::json!({ "version": "0.9.0" }), "0.10.0").is_err(), "0.9.0 is older than 0.10.0");
    assert!(ask(serde_json::json!({ "version": "1.2.3" }), "1.2.3").is_ok());
    assert!(ask(serde_json::json!({ "version": "v1.2.3-beta+7" }), "1.2.3").is_ok());
    let error = ask(serde_json::json!({}), "1.2.3").unwrap_err().to_string();
    assert!(error.contains("no version") && error.contains("1.2.3") && error.contains("restart canvas-rgb"), "{error}");
    for bad in ["", "abc", "1.2", "1.2.3.4", "1.x.3"] {
        let error = ask(serde_json::json!({ "version": bad }), "1.2.3").unwrap_err().to_string();
        assert!(error.contains("cannot be read") && error.contains("1.2.3"), "{bad:?}: {error}");
    }
}

#[test]
fn a_dry_run_answer_without_saved_false_is_an_error_and_a_real_write_needs_no_saved_field() {
    let home = TempHome::new("saved-field");
    let groups = a_groups_file(&home);
    // A daemon that ignored dry_run answers the plain scene: it wrote.
    let api = RunApi::answering(run_scenes(), a_saved_scene());
    let create = CreateArgs { copy_of: None, name: "Night".into(), from: Some(groups.clone()), run: None, dry_run: true };
    let error = scenes_create(&api, &create, false).expect_err("a dry run needs saved: false");
    assert!(error.to_string().contains("the daemon did not say whether it saved"), "{error}");
    assert_eq!(error.exit_code(), 1);
    // A dry run that says it saved is an error too.
    let api = RunApi::answering(run_scenes(), serde_json::json!({ "saved": true, "scene": a_saved_scene() }));
    let error = scenes_create(&api, &create, false).expect_err("saved: true on a dry run");
    assert!(error.to_string().contains("the daemon says it saved the scene"), "{error}");
    // The same two for an edit's dry run.
    home.write(
        "agent-runs/agent-1.json",
        &a_record(serde_json::json!([{ "id": "movie", "name": "Movie", "rev": 7 }]), "gaming"),
    );
    let edit = EditArgs { scene: "movie".into(), from: groups, run: "agent-1".into(), dry_run: true };
    let api = RunApi::answering(run_scenes(), a_saved_scene());
    let error = scenes_edit(&api, &edit, false).expect_err("a dry run needs saved: false");
    assert!(error.to_string().contains("the daemon did not say whether it saved"), "{error}");
    let api = RunApi::answering(run_scenes(), serde_json::json!({ "saved": true, "scene": a_saved_scene() }));
    let error = scenes_edit(&api, &edit, false).expect_err("saved: true on a dry run");
    assert!(error.to_string().contains("the daemon says it saved the scene"), "{error}");
    // A real write answers the plain scene, as the spine says: that is the normal answer.
    let api = RunApi::answering(run_scenes(), a_saved_scene());
    let real = CreateArgs { copy_of: None, name: "Night".into(), from: None, run: None, dry_run: false };
    assert_eq!(text_of(scenes_create(&api, &real, false).unwrap()), "created night: 1 group\n");
}

#[test]
fn each_write_is_pending_in_the_record_while_its_request_is_on_the_way() {
    let home = TempHome::new("pending");
    let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let during = |seen: &std::sync::Arc<std::sync::Mutex<String>>| -> serde_json::Value {
        serde_json::from_str(&seen.lock().unwrap()).expect("the record is on disk when the request goes out")
    };

    // A create.
    let api = RunApi::answering(run_scenes(), a_saved_scene())
        .on_write(record_seen_at_write(record_at(&home), seen.clone()));
    let args = CreateArgs { copy_of: None, name: "Night".into(), from: None, run: Some("agent-1".into()), dry_run: false };
    scenes_create(&api, &args, false).unwrap();
    assert_eq!(during(&seen)["pending"], serde_json::json!([{ "op": "create", "scene": "Night" }]));
    assert!(record_json(&home).get("pending").is_none(), "cleared after the record's own update");

    // An edit.
    let groups = home.write("groups.json", r#"[{"name":"Lamp","members":["fake:b#z0"],"plays":{"type":"off"}}]"#);
    home.write(
        "agent-runs/agent-1.json",
        &a_record(serde_json::json!([{ "id": "movie", "name": "Movie", "rev": 7 }]), "gaming"),
    );
    let moved = serde_json::json!({ "id": "movie", "name": "Movie", "rev": 8, "groups": [] });
    let api = RunApi::answering(run_scenes(), moved)
        .on_write(record_seen_at_write(record_at(&home), seen.clone()));
    let edit = EditArgs { scene: "movie".into(), from: groups, run: "agent-1".into(), dry_run: false };
    scenes_edit(&api, &edit, false).unwrap();
    assert_eq!(during(&seen)["pending"], serde_json::json!([{ "op": "edit", "scene": "movie" }]));
    assert!(record_json(&home).get("pending").is_none());

    // A delete.
    home.write(
        "agent-runs/agent-1.json",
        &a_record(serde_json::json!([{ "id": "movie", "name": "Movie", "rev": 7 }]), "gaming"),
    );
    let api = RunApi::answering(run_scenes(), serde_json::Value::Null)
        .on_write(record_seen_at_write(record_at(&home), seen.clone()));
    let delete = DeleteArgs { scene: "movie".into(), run: "agent-1".into(), force: false, dry_run: false };
    scenes_delete(&api, &delete, false).unwrap();
    assert_eq!(during(&seen)["pending"], serde_json::json!([{ "op": "delete", "scene": "movie" }]));
    assert!(record_json(&home).get("pending").is_none());
}

#[test]
fn a_create_the_daemon_refused_leaves_no_pending_and_one_it_may_have_run_keeps_it() {
    let home = TempHome::new("pending-refused");
    let args = CreateArgs { copy_of: None, name: "Night".into(), from: None, run: Some("agent-1".into()), dry_run: false };
    let api = RunApi::failing(run_scenes(), 422, serde_json::json!({ "error": "validation", "message": "no" }));
    scenes_create(&api, &args, false).expect_err("refused");
    assert!(record_json(&home).get("pending").is_none(), "a 422 wrote nothing");
    let api = RunApi::failing(run_scenes(), 503, serde_json::json!({ "error": "unavailable", "message": "later" }));
    scenes_create(&api, &args, false).expect_err("unavailable");
    assert_eq!(
        record_json(&home)["pending"],
        serde_json::json!([{ "op": "create", "scene": "Night" }]),
        "a 5xx may have written: the record keeps the trace"
    );
}

#[test]
fn a_create_whose_pending_entry_cannot_be_saved_sends_nothing() {
    let home = TempHome::new("pending-fails");
    // A folder where the record's temporary file goes: the record cannot be written.
    home.write("agent-runs/.agent-1.json.tmp/keep", "x");
    let api = RunApi::answering(run_scenes(), a_saved_scene());
    let args = CreateArgs { copy_of: None, name: "Night".into(), from: None, run: Some("agent-1".into()), dry_run: false };
    let error = scenes_create(&api, &args, false).expect_err("the record cannot be written");
    assert!(error.to_string().ends_with("nothing was sent"), "{error}");
    assert_eq!(error.exit_code(), 1);
    assert!(
        api.asked().iter().all(|(method, _, _)| method == "GET"),
        "no write was sent: {:?}",
        api.asked()
    );
}

#[test]
fn a_record_that_cannot_be_written_after_the_daemon_wrote_says_the_scene_was_made() {
    let home = TempHome::new("record-fails-after");
    // The daemon's answer arrives, and the record's file has become a folder by then.
    let api = RunApi::answering(run_scenes(), a_saved_scene())
        .on_write(break_the_record_at_write(record_at(&home)));
    let args = CreateArgs { copy_of: None, name: "Night".into(), from: None, run: Some("agent-1".into()), dry_run: false };
    let error = scenes_create(&api, &args, false).expect_err("the record cannot be written");
    let text = error.to_string();
    assert!(text.starts_with("the scene night was created, but its run record could not be written"), "{text}");
    assert_eq!(error.exit_code(), 1);
    let create_cmd = Command::Scenes(ScenesCommand::Create(args));
    let doc = failure_document(&create_cmd, &error).expect("failure document for scenes create");
    assert_eq!(doc["saved"], true, "the daemon created the scene: {doc}");
    assert_eq!(doc["run"], "agent-1", "{doc}");
    api.write();
    drop(home);

    let home = TempHome::new("record-fails-after-edit");
    home.write(
        "agent-runs/agent-1.json",
        &a_record(serde_json::json!([{ "id": "movie", "name": "Movie", "rev": 7 }]), "gaming"),
    );
    let groups = home.write("groups.json", r#"[{"name":"Lamp","members":["fake:b#z0"],"plays":{"type":"off"}}]"#);
    let moved = serde_json::json!({ "id": "movie", "name": "Movie", "rev": 8, "groups": [] });
    let api = RunApi::answering(run_scenes(), moved).on_write(break_the_record_at_write(record_at(&home)));
    let edit = EditArgs { scene: "movie".into(), from: groups, run: "agent-1".into(), dry_run: false };
    let error = scenes_edit(&api, &edit, false).expect_err("the record cannot be written");
    let text = error.to_string();
    assert!(text.starts_with("the scene movie was saved, but its run record could not be written"), "{text}");
    let edit_cmd = Command::Scenes(ScenesCommand::Edit(edit));
    let doc = failure_document(&edit_cmd, &error).expect("failure document for scenes edit");
    assert_eq!(doc["saved"], true, "the daemon saved the scene: {doc}");
    assert_eq!(doc["run"], "agent-1", "{doc}");
}

#[test]
fn a_delete_dry_run_sends_no_delete_and_writes_no_copy() {
    let home = TempHome::new("delete-dry-run");
    let record = a_record(serde_json::json!([{ "id": "movie", "name": "Movie", "rev": 7 }]), "gaming");
    home.write("agent-runs/agent-1.json", &record);
    let files = home.files();
    let api = RunApi::answering(run_scenes(), serde_json::Value::Null);
    let args = DeleteArgs { scene: "movie".into(), run: "agent-1".into(), force: false, dry_run: true };
    assert_eq!(text_of(scenes_delete(&api, &args, false).unwrap()), "would delete movie\n");
    assert!(
        api.asked().iter().all(|(method, _, _)| method == "GET"),
        "no DELETE was sent: {:?}",
        api.asked()
    );
    assert_eq!(home.files(), files, "no copy was written");
    assert_eq!(std::fs::read_to_string(record_at(&home)).unwrap(), record, "the record is as it was");
    match scenes_delete(&api, &args, true).unwrap() {
        Output::Json(value) => assert_eq!(value["saved"], false),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_groups_file_that_is_missing_bad_or_too_big_gives_one_sentence_and_sends_nothing() {
    let home = TempHome::new("bad-from");
    home.write(
        "agent-runs/agent-1.json",
        &a_record(serde_json::json!([{ "id": "movie", "name": "Movie", "rev": 7 }]), "gaming"),
    );
    let missing = home.path().join("nope.json").to_string_lossy().into_owned();
    let not_groups = home.write("bad.json", "{ not json");
    let big = home.write("big.json", &" ".repeat(1024 * 1024 + 1));
    let at_the_limit = home.write("limit.json", &format!("[]{}", " ".repeat(1024 * 1024 - 2)));
    for (file, expect) in [
        (missing.clone(), "could not read"),
        (not_groups.clone(), "is not a list of groups"),
        (big.clone(), "over 1 MiB"),
    ] {
        let api = RunApi::answering(run_scenes(), a_saved_scene());
        let create = CreateArgs { copy_of: None,
            name: "Night".into(),
            from: Some(file.clone()),
            run: Some("agent-1".into()),
            dry_run: false,
        };
        let text = scenes_create(&api, &create, false).expect_err("a bad file").to_string();
        assert!(text.contains(&file) && text.contains(expect), "{text}");
        assert!(!text.contains('\n'), "one sentence: {text}");
        assert!(api.asked().is_empty() && api.status_reads() == 0, "create sent nothing: {:?}", api.asked());
        let edit = EditArgs { scene: "movie".into(), from: file.clone(), run: "agent-1".into(), dry_run: false };
        let text = scenes_edit(&api, &edit, false).expect_err("a bad file").to_string();
        assert!(text.contains(expect), "{text}");
        assert!(api.asked().is_empty() && api.status_reads() == 0, "edit sent nothing: {:?}", api.asked());
    }
    // A file of exactly 1 MiB is read.
    assert_eq!(read_groups(&at_the_limit).expect("1 MiB is allowed").len(), 0);
}

#[test]
fn a_scene_the_record_does_not_list_is_never_deleted_whatever_its_pending_create_says() {
    let home = TempHome::new("no-adoption");
    let mut list = run_scenes();
    list["scenes"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({ "id": "night", "name": "Night", "rev": 1, "groups": [] }));
    let night = DeleteArgs { scene: "night".into(), run: "agent-1".into(), force: false, dry_run: false };
    let refusal = "night was not recorded as made by run agent-1, and a create of \"Night\" by this run has no known outcome, so nothing was deleted; delete it in the app if it is the run's.";

    // A pending create of this name, the scene at rev 1, not in the first list: still refused.
    // `--force` does not change that, and neither does `--json`.
    let record = a_record_pending(
        serde_json::json!([]),
        "gaming",
        serde_json::json!([{ "op": "create", "scene": "Night" }]),
    );
    home.write("agent-runs/agent-1.json", &record);
    let files = home.files();
    for (force, json) in [(false, false), (true, false), (false, true)] {
        let api = RunApi::answering(list.clone(), serde_json::Value::Null);
        let args = DeleteArgs { scene: "night".into(), run: "agent-1".into(), force, dry_run: false };
        let error = scenes_delete(&api, &args, json).expect_err("a scene the record does not list");
        assert_eq!(error.to_string(), refusal, "force {force}, json {json}");
        assert!(!error.to_string().contains('\n'), "one sentence");
        assert!(
            api.asked().iter().all(|(method, _, _)| method == "GET"),
            "the fake got no delete request: {:?}",
            api.asked()
        );
        assert_eq!(std::fs::read_to_string(record_at(&home)).unwrap(), record, "the record is as it was");
        assert_eq!(home.files(), files, "no copy was written");
    }

    // The pending name matches without regard to case, and a changed rev makes no difference.
    let mut changed = list.clone();
    changed["scenes"][3]["rev"] = serde_json::json!(2);
    home.write(
        "agent-runs/agent-1.json",
        &a_record_pending(
            serde_json::json!([]),
            "gaming",
            serde_json::json!([{ "op": "create", "scene": "NIGHT" }]),
        ),
    );
    let api = RunApi::answering(changed, serde_json::Value::Null);
    assert_eq!(scenes_delete(&api, &night, false).unwrap_err().to_string(), refusal);
    assert!(api.asked().iter().all(|(method, _, _)| method == "GET"));

    // A pending create of another name: the plain refusal, with the pending write named.
    home.write(
        "agent-runs/agent-1.json",
        &a_record_pending(
            serde_json::json!([]),
            "gaming",
            serde_json::json!([{ "op": "create", "scene": "Other" }, { "op": "delete", "scene": "movie" }]),
        ),
    );
    let api = RunApi::answering(list.clone(), serde_json::Value::Null);
    assert_eq!(
        scenes_delete(&api, &night, false).unwrap_err().to_string(),
        "night was not made by run agent-1; nothing changed. Run agent-1 holds writes with no known outcome: create Other, delete movie."
    );
    assert!(api.asked().iter().all(|(method, _, _)| method == "GET"));

    // No pending write: the plain refusal, with nothing added.
    home.write("agent-runs/agent-1.json", &a_record(serde_json::json!([]), "gaming"));
    let api = RunApi::answering(list.clone(), serde_json::Value::Null);
    assert_eq!(
        scenes_delete(&api, &night, false).unwrap_err().to_string(),
        "night was not made by run agent-1; nothing changed"
    );
    assert!(api.asked().iter().all(|(method, _, _)| method == "GET"));
}

#[test]
fn an_edit_of_a_scene_the_run_did_not_make_names_the_writes_the_run_holds() {
    let home = TempHome::new("edit-names-pending");
    let groups = a_groups_file(&home);
    let edit = EditArgs { scene: "sleep".into(), from: groups, run: "agent-1".into(), dry_run: false };
    home.write(
        "agent-runs/agent-1.json",
        &a_record_pending(
            serde_json::json!([]),
            "gaming",
            serde_json::json!([{ "op": "create", "scene": "Night" }]),
        ),
    );
    let api = RunApi::answering(run_scenes(), a_saved_scene());
    assert_eq!(
        scenes_edit(&api, &edit, false).unwrap_err().to_string(),
        "sleep was not made by run agent-1; nothing changed. Run agent-1 holds writes with no known outcome: create Night."
    );
    assert!(api.asked().iter().all(|(method, _, _)| method == "GET"), "{:?}", api.asked());
    // With nothing pending, the sentence is as it was.
    home.write("agent-runs/agent-1.json", &a_record(serde_json::json!([]), "gaming"));
    let api = RunApi::answering(run_scenes(), a_saved_scene());
    assert_eq!(
        scenes_edit(&api, &edit, false).unwrap_err().to_string(),
        "sleep was not made by run agent-1; nothing changed"
    );
}

#[test]
fn a_failure_the_daemon_may_have_seen_keeps_the_pending_entry_and_a_certain_refusal_clears_it() {
    let home = TempHome::new("pending-other");
    let made = a_record(serde_json::json!([{ "id": "movie", "name": "Movie", "rev": 7 }]), "gaming");
    let groups = home.write("groups.json", r#"[{"name":"Lamp","members":["fake:b#z0"],"plays":{"type":"off"}}]"#);
    let create = CreateArgs { copy_of: None, name: "Night".into(), from: None, run: Some("agent-1".into()), dry_run: false };
    let edit = EditArgs { scene: "movie".into(), from: groups, run: "agent-1".into(), dry_run: false };
    let delete = DeleteArgs { scene: "movie".into(), run: "agent-1".into(), force: false, dry_run: false };

    // An error the transport raised after the request went out (a reset, say) is `Other`:
    // the write may have landed, so create, edit and delete all keep their entry.
    let reset = || CliError::Other("connection reset by peer".to_string());
    let api = RunApi::answering(run_scenes(), a_saved_scene()).write_fails_with(reset);
    scenes_create(&api, &create, false).expect_err("reset");
    assert_eq!(
        record_json(&home)["pending"],
        serde_json::json!([{ "op": "create", "scene": "Night" }]),
        "Other after the write arrived keeps the create pending"
    );
    home.write("agent-runs/agent-1.json", &made);
    let api = RunApi::answering(run_scenes(), a_saved_scene()).write_fails_with(reset);
    scenes_edit(&api, &edit, false).expect_err("reset");
    assert_eq!(record_json(&home)["pending"], serde_json::json!([{ "op": "edit", "scene": "movie" }]));
    home.write("agent-runs/agent-1.json", &made);
    let api = RunApi::answering(run_scenes(), serde_json::Value::Null).write_fails_with(reset);
    scenes_delete(&api, &delete, false).expect_err("reset");
    assert_eq!(record_json(&home)["pending"], serde_json::json!([{ "op": "delete", "scene": "movie" }]));

    // No answer in time keeps it too.
    home.write("agent-runs/agent-1.json", &made);
    let slow = || CliError::NoAnswer("slow".to_string());
    let api = RunApi::answering(run_scenes(), serde_json::Value::Null).write_fails_with(slow);
    scenes_delete(&api, &delete, false).expect_err("no answer");
    assert_eq!(record_json(&home)["pending"], serde_json::json!([{ "op": "delete", "scene": "movie" }]));

    // A definite refusal clears it: the daemon not running, not trusted, or a 4xx.
    for (label, make) in [
        ("not running", (|| CliError::NotRunning("port".to_string())) as fn() -> CliError),
        ("not trusted", || CliError::NotTrusted("someone else".to_string())),
    ] {
        home.write("agent-runs/agent-1.json", &made);
        let api = RunApi::answering(run_scenes(), serde_json::Value::Null).write_fails_with(make);
        scenes_delete(&api, &delete, false).expect_err(label);
        assert!(record_json(&home).get("pending").is_none(), "{label} clears the pending delete");
    }
    home.write("agent-runs/agent-1.json", &made);
    let api = RunApi::failing(run_scenes(), 499, serde_json::json!({ "message": "no" }));
    scenes_delete(&api, &delete, false).expect_err("499");
    assert!(record_json(&home).get("pending").is_none(), "a status under 500 clears it");
    home.write("agent-runs/agent-1.json", &made);
    let api = RunApi::failing(run_scenes(), 500, serde_json::json!({ "message": "no" }));
    scenes_delete(&api, &delete, false).expect_err("500");
    assert_eq!(record_json(&home)["pending"], serde_json::json!([{ "op": "delete", "scene": "movie" }]));
}

#[test]
fn a_real_write_answered_saved_false_clears_its_pending_entry() {
    let home = TempHome::new("saved-false");
    let not_saved = serde_json::json!({ "saved": false, "scene": a_saved_scene() });
    let create = CreateArgs { copy_of: None, name: "Night".into(), from: None, run: Some("agent-1".into()), dry_run: false };
    let api = RunApi::answering(run_scenes(), not_saved.clone());
    let error = scenes_create(&api, &create, false).expect_err("the daemon says it did not save");
    assert_eq!(error.to_string(), "the daemon says it did not save the scene");
    assert!(record_json(&home).get("pending").is_none(), "create: nothing was saved, so nothing is pending");

    let groups = home.write("groups.json", r#"[{"name":"Lamp","members":["fake:b#z0"],"plays":{"type":"off"}}]"#);
    home.write(
        "agent-runs/agent-1.json",
        &a_record(serde_json::json!([{ "id": "movie", "name": "Movie", "rev": 7 }]), "gaming"),
    );
    let edit = EditArgs { scene: "movie".into(), from: groups, run: "agent-1".into(), dry_run: false };
    let api = RunApi::answering(run_scenes(), not_saved);
    let error = scenes_edit(&api, &edit, false).expect_err("the daemon says it did not save");
    assert_eq!(error.to_string(), "the daemon says it did not save the scene");
    assert!(record_json(&home).get("pending").is_none(), "edit: nothing was saved, so nothing is pending");

    // An answer that is no scene says nothing about whether it saved: the entry stays.
    let api = RunApi::answering(run_scenes(), serde_json::json!({ "unexpected": 1 }));
    scenes_create(&api, &create, false).expect_err("not a scene");
    assert_eq!(
        record_json(&home)["pending"],
        serde_json::json!([{ "op": "create", "scene": "Night" }]),
        "only an explicit saved: false clears it"
    );
}

#[test]
fn under_json_every_failure_of_a_scene_write_is_one_document() {
    let create = Command::Scenes(ScenesCommand::Create(CreateArgs { copy_of: None,
        name: "Night".into(),
        from: None,
        run: Some("agent-1".into()),
        dry_run: false,
    }));
    let other = CliError::Other("a scene named \"Night\" already exists (id night); pick another name".into());
    assert_eq!(
        failure_document(&create, &other),
        Some(serde_json::json!({
            "saved": false,
            "run": "agent-1",
            "error": "a scene named \"Night\" already exists (id night); pick another name",
        }))
    );
    let api = CliError::Api {
        status: 409,
        message: "this scene was changed in another window".into(),
        body: Some(serde_json::json!({ "scene": { "id": "movie", "rev": 9 } })),
    };
    let edit = Command::Scenes(ScenesCommand::Edit(EditArgs {
        scene: "movie".into(),
        from: "g.json".into(),
        run: "agent-2".into(),
        dry_run: false,
    }));
    assert_eq!(
        failure_document(&edit, &api),
        Some(serde_json::json!({
            "saved": false,
            "run": "agent-2",
            "error": api.to_string(),
        }))
    );
    assert_eq!(api.exit_code(), 1);
    assert_eq!(other.exit_code(), 1);
    // No run named: null. A delete names one. Other commands keep their own output.
    let bare = Command::Scenes(ScenesCommand::Create(CreateArgs { copy_of: None,
        name: "x".into(),
        from: None,
        run: None,
        dry_run: false,
    }));
    assert_eq!(failure_document(&bare, &other).unwrap()["run"], serde_json::Value::Null);
    let delete = Command::Scenes(ScenesCommand::Delete(DeleteArgs {
        scene: "x".into(),
        run: "agent-3".into(),
        force: false,
        dry_run: false,
    }));
    assert_eq!(failure_document(&delete, &other).unwrap()["run"], "agent-3");
    assert_eq!(failure_document(&Command::Lights(LightsCommand::List), &other), None);
    assert_eq!(failure_document(&Command::Status, &other), None);
}

#[test]
fn lights_list_prints_the_id_the_label_the_leds_and_whether_it_is_connected() {
    let api = RunApi::answering(serde_json::Value::Null, a_lights_answer());
    let text = text_of(lights_list(&api, false).expect("the lights"));
    let lines: Vec<Vec<&str>> = text.lines().map(|line| line.split_whitespace().collect()).collect();
    assert_eq!(lines.len(), 3, "{text}");
    assert_eq!(lines[0], ["ID", "LABEL", "LEDS", "CONNECTED"], "{text}");
    assert_eq!(lines[1], ["fake:a#z0", "Desk", "strip", "12", "yes"], "{text}");
    assert_eq!(lines[2], ["fake:b#z0", "Case", "fan", "3", "no"], "{text}");
    match lights_list(&api, true).expect("the lights") {
        Output::Json(value) => assert_eq!(value, a_lights_answer()),
        other => panic!("{other:?}"),
    }
    assert_eq!(lights_list_text(&serde_json::json!({ "lights": [] })), "no lights\n");
}

// ---- effects and presets (#377 T3) ----

/// The effect most of these tests are about.
const INK: &str = "html:ink";

/// `html:ink` as `GET /effects/{id}` answers it: two properties, one built-in preset and one
/// of the user's.
fn ink_detail() -> serde_json::Value {
    serde_json::json!({
        "schema": {
            "id": "html:ink",
            "name": "Ink",
            "description": "",
            "needs": { "audio": false, "screen": false },
            "properties": [
                { "key": "speed", "label": "Speed",
                  "kind": { "type": "number", "min": 0.0, "max": 10.0, "step": 1.0, "default": 5.0 } },
                { "key": "tint", "label": "Tint", "kind": { "type": "color", "default": "#112233" } }
            ],
            "presets": [ { "name": "Calm", "props": { "speed": { "type": "number", "value": 2.0 } } } ]
        },
        "favorite": false,
        "user_presets": [ { "name": "Night", "props": { "speed": { "type": "number", "value": 7.0 } } } ],
        "props": {}
    })
}

/// A daemon for the effects commands: it answers each (method, path) it was told about, the
/// scenes list for the scenes route, and `404` for anything else, and records every request.
/// What a fake route answers: a value, or a status and a body.
type Reply = Result<serde_json::Value, (u16, serde_json::Value)>;

struct FxApi {
    scenes: serde_json::Value,
    routes: Vec<(String, String, Reply)>,
    /// Runs when a request other than a read arrives, before it is answered.
    on_write: Option<Box<dyn Fn()>>,
    /// When set, a request other than a read fails with this error, after `on_write` ran.
    write_error: Option<Box<dyn Fn() -> CliError>>,
    asked: std::sync::Mutex<Vec<(String, String, Option<String>)>>,
}

impl FxApi {
    fn new(scenes: serde_json::Value) -> Self {
        Self {
            scenes,
            routes: Vec::new(),
            on_write: None,
            write_error: None,
            asked: std::sync::Mutex::new(Vec::new()),
        }
    }

    fn route(mut self, method: &str, path: &str, answer: serde_json::Value) -> Self {
        self.routes.push((method.to_string(), path.to_string(), Ok(answer)));
        self
    }

    fn refuse(mut self, method: &str, path: &str, status: u16, message: &str) -> Self {
        self.routes.push((
            method.to_string(),
            path.to_string(),
            Err((status, serde_json::json!({ "message": message }))),
        ));
        self
    }

    fn on_write(mut self, hook: impl Fn() + 'static) -> Self {
        self.on_write = Some(Box::new(hook));
        self
    }

    fn write_fails_with(mut self, make: impl Fn() -> CliError + 'static) -> Self {
        self.write_error = Some(Box::new(make));
        self
    }

    fn asked(&self) -> Vec<(String, String, Option<String>)> {
        self.asked.lock().unwrap().clone()
    }

    /// Every request that is not a read.
    fn writes(&self) -> Vec<(String, String, Option<String>)> {
        self.asked().into_iter().filter(|(method, _, _)| method != "GET").collect()
    }

    /// How many times a path was read.
    fn reads(&self, path: &str) -> usize {
        self.asked().iter().filter(|(method, at, _)| method == "GET" && at == path).count()
    }
}

impl Api for FxApi {
    fn call(&self, method: &str, path: &str, body: Option<&str>) -> Result<serde_json::Value, CliError> {
        self.asked
            .lock()
            .unwrap()
            .push((method.to_string(), path.to_string(), body.map(str::to_string)));
        if method != "GET" {
            if let Some(hook) = &self.on_write {
                hook();
            }
            if let Some(make) = &self.write_error {
                return Err(make());
            }
        }
        if method == "GET" && path == canvas_proto::api::routes::SCENES {
            return Ok(self.scenes.clone());
        }
        for (at_method, at_path, answer) in &self.routes {
            if at_method == method && at_path == path {
                return match answer {
                    Ok(value) => Ok(value.clone()),
                    Err((status, body)) => Err(CliError::Api {
                        status: *status,
                        message: body.get("message").and_then(|m| m.as_str()).unwrap_or_default().to_string(),
                        body: Some(body.clone()),
                    }),
                };
            }
        }
        // No stacks unless a test routes some: the effects commands read the list to see
        // whether a saved stack layers or masks an effect.
        if method == "GET" && path == canvas_proto::api::routes::STACKS {
            return Ok(serde_json::json!({ "stacks": [] }));
        }
        Err(CliError::Api {
            status: 404,
            message: format!("the fake daemon has no route for {method} {path}"),
            body: None,
        })
    }
}

/// A failure after which the caller cannot tell whether the daemon acted.
fn unknown_outcome(label: &str) -> CliError {
    match label {
        "no answer" => CliError::NoAnswer("no answer".into()),
        _ => CliError::Other("connection reset".into()),
    }
}

fn ink_route() -> String {
    effect_route(canvas_proto::api::routes::EFFECT, INK)
}

fn ink_source_route() -> String {
    effect_route(canvas_proto::api::routes::EFFECT_SOURCE, INK)
}

fn ink_presets_route() -> String {
    effect_route(canvas_proto::api::routes::EFFECT_PRESETS, INK)
}

fn json_of(output: Output) -> serde_json::Value {
    match output {
        Output::Json(value) => value,
        other => panic!("{other:?}"),
    }
}

/// The record of run `agent-1` with extra top-level fields (`presets`, `effects`, `pending`).
fn run_record_with(extra: serde_json::Value) -> String {
    let mut record: serde_json::Value =
        serde_json::from_str(&a_record(serde_json::json!([]), "gaming")).expect("the record is JSON");
    for (key, value) in extra.as_object().expect("an object") {
        record[key.as_str()] = value.clone();
    }
    record.to_string()
}

/// The record of a run that saved `Night` of `html:ink` and imported `html:ink`.
fn record_with_ink_and_night() -> String {
    run_record_with(serde_json::json!({
        "presets": [{ "effect": "html:ink", "name": "Night" }],
        "effects": [{ "id": "html:ink" }],
    }))
}

/// Scenes where Gaming and Movie each play `effect`, and Sleep plays nothing.
fn scenes_playing(effect: &str) -> serde_json::Value {
    serde_json::json!({
        "active": "gaming",
        "scenes": [
            { "id": "gaming", "name": "Gaming", "rev": 4, "groups": [
                { "id": "desk", "name": "Desk", "members": ["fake:a#z0"],
                  "plays": { "type": "effect", "effect": effect, "props": {} } } ] },
            { "id": "movie", "name": "Movie", "rev": 7, "groups": [
                { "id": "lamp", "name": "Lamp", "members": ["fake:b#z0"],
                  "plays": { "type": "effect", "effect": effect, "props": {} } } ] },
            { "id": "sleep", "name": "Sleep", "rev": 2, "groups": [
                { "id": "bed", "name": "Bed", "members": [], "plays": { "type": "off" } } ] },
        ],
        "group_states": []
    })
}

fn save_args(props: &[&str], run: Option<&str>) -> PresetSaveArgs {
    PresetSaveArgs {
        effect: INK.into(),
        name: "Night".into(),
        props: props.iter().map(|p| p.to_string()).collect(),
        run: run.map(str::to_string),
    }
}

fn preset_delete_args(name: &str, run: &str, dry_run: bool) -> PresetDeleteArgs {
    PresetDeleteArgs { effect: INK.into(), name: name.into(), run: run.into(), dry_run }
}

fn effect_delete_args(run: &str, keep_presets: bool, dry_run: bool) -> EffectDeleteArgs {
    EffectDeleteArgs { effect: INK.into(), keep_presets, force: false, run: run.into(), dry_run }
}

fn import_args(file: &str, replace: bool, run: Option<&str>) -> ImportArgs {
    ImportArgs { file: file.into(), replace, name: None, run: run.map(str::to_string) }
}

/// The names of the files in a folder, sorted; empty when the folder is not there.
fn file_names_in(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|entries| entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    names.sort();
    names
}

/// What was on disk at the moment a write arrived: the record's text and the file names in
/// one folder of the run.
#[derive(Clone, Default)]
struct Seen {
    record: String,
    files: Vec<String>,
}

/// A hook that notes the record and the files of a folder when a write arrives.
fn seen_at_write(
    record: PathBuf,
    folder: PathBuf,
    seen: std::sync::Arc<std::sync::Mutex<Seen>>,
) -> impl Fn() + 'static {
    move || {
        *seen.lock().unwrap() = Seen {
            record: std::fs::read_to_string(&record).unwrap_or_default(),
            files: file_names_in(&folder),
        };
    }
}

fn seen_pending(seen: &Seen) -> serde_json::Value {
    serde_json::from_str::<serde_json::Value>(&seen.record)
        .map(|record| record["pending"].clone())
        .unwrap_or(serde_json::Value::Null)
}

fn run_folder(home: &TempHome, folder: &str) -> PathBuf {
    home.path().join("agent-runs").join("agent-1").join(folder)
}

#[test]
fn the_effects_commands_are_at_the_spines_names() {
    use clap::CommandFactory;
    let root = Cli::command();
    for path in [
        canvas_proto::cli::EFFECTS_SOURCE,
        canvas_proto::cli::EFFECTS_DELETE,
        canvas_proto::cli::EFFECTS_PRESET_LIST,
        canvas_proto::cli::EFFECTS_PRESET_SAVE,
        canvas_proto::cli::EFFECTS_PRESET_DELETE,
    ] {
        let mut at = &root;
        for step in path {
            at = at.find_subcommand(step).unwrap_or_else(|| panic!("no command {step} on the path {path:?}"));
        }
    }
    let cli = Cli::try_parse_from([
        "canvas-rgb", "effects", "preset", "save", INK, "Night", "--prop", "speed=7", "--prop",
        "tint=#ff0000", "--run", "agent-1",
    ])
    .unwrap();
    match cli.command {
        Command::Effects(EffectsCommand::Preset(PresetCommand::Save(args))) => {
            assert_eq!((args.effect.as_str(), args.name.as_str()), (INK, "Night"));
            assert_eq!(args.props, ["speed=7", "tint=#ff0000"], "--prop repeats");
            assert_eq!(args.run.as_deref(), Some("agent-1"));
        }
        other => panic!("{other:?}"),
    }
    let cli = Cli::try_parse_from(["canvas-rgb", "effects", "preset", "save", INK, "Night"]).unwrap();
    match cli.command {
        Command::Effects(EffectsCommand::Preset(PresetCommand::Save(args))) => {
            assert!(args.run.is_none() && args.props.is_empty(), "a save may leave --run and --prop off");
        }
        other => panic!("{other:?}"),
    }
    let cli = Cli::try_parse_from([
        "canvas-rgb", "effects", "delete", INK, "--keep-presets", "--force", "--run", "agent-1",
        "--dry-run",
    ])
    .unwrap();
    match cli.command {
        Command::Effects(EffectsCommand::Delete(args)) => {
            assert_eq!((args.effect.as_str(), args.run.as_str()), (INK, "agent-1"));
            assert!(args.keep_presets && args.force && args.dry_run);
        }
        other => panic!("{other:?}"),
    }
    let cli = Cli::try_parse_from(["canvas-rgb", "effects", "preset", "delete", INK, "Night", "--run", "agent-1"])
        .unwrap();
    match cli.command {
        Command::Effects(EffectsCommand::Preset(PresetCommand::Delete(args))) => {
            assert_eq!((args.name.as_str(), args.run.as_str(), args.dry_run), ("Night", "agent-1", false));
        }
        other => panic!("{other:?}"),
    }
    let cli = Cli::try_parse_from(["canvas-rgb", "effects", "preset", "list", INK]).unwrap();
    assert!(matches!(cli.command, Command::Effects(EffectsCommand::Preset(PresetCommand::List(_)))));
    let cli = Cli::try_parse_from(["canvas-rgb", "effects", "source", INK, "--out", "ink.html"]).unwrap();
    match cli.command {
        Command::Effects(EffectsCommand::Source(args)) => assert_eq!(args.out.as_deref(), Some("ink.html")),
        other => panic!("{other:?}"),
    }
    let cli = Cli::try_parse_from(["canvas-rgb", "effects", "import", "a.html", "--run", "agent-1"]).unwrap();
    match cli.command {
        Command::Effects(EffectsCommand::Import(args)) => {
            assert_eq!((args.run.as_deref(), args.replace), (Some("agent-1"), false));
        }
        other => panic!("{other:?}"),
    }
    let cli = Cli::try_parse_from(["canvas-rgb", "effects", "check", "a.html", "--prop", "a=1", "--prop", "b=2"])
        .unwrap();
    match cli.command {
        Command::Effects(EffectsCommand::Check(args)) => assert_eq!(args.props, ["a=1", "b=2"]),
        other => panic!("{other:?}"),
    }
    // --run is required on both deletes: a run's guard cannot be left off by forgetting a flag.
    assert!(
        Cli::try_parse_from(["canvas-rgb", "effects", "delete", INK]).is_err(),
        "an effect delete names the run"
    );
    assert!(
        Cli::try_parse_from(["canvas-rgb", "effects", "preset", "delete", INK, "Night"]).is_err(),
        "a preset delete names the run"
    );
}

#[test]
fn prop_arguments_split_at_the_first_equals_and_a_bad_one_is_one_plain_sentence() {
    let args = |list: &[&str]| list.iter().map(|a| a.to_string()).collect::<Vec<String>>();
    assert_eq!(
        parse_prop_args(&args(&["tint=#ff0000", "label=a=b"])).unwrap(),
        vec![("tint".to_string(), "#ff0000".to_string()), ("label".to_string(), "a=b".to_string())],
        "a value keeps its own ="
    );
    assert!(parse_prop_args(&[]).unwrap().is_empty());
    let missing = parse_prop_args(&args(&["speed"])).unwrap_err();
    assert!(missing.contains("is not a key=value pair"), "a missing = is refused: {missing}");
    let twice = parse_prop_args(&args(&["speed=1", "tint=#ffffff", "speed=2"])).unwrap_err();
    assert_eq!(twice, "--prop speed is given twice; give each property once", "a repeated key is refused");
    let nameless = parse_prop_args(&args(&["=5"])).unwrap_err();
    assert!(nameless.contains("no property name"), "{nameless}");
}

#[test]
fn a_path_segment_is_percent_encoded_so_a_name_cannot_change_the_route() {
    assert_eq!(path_segment("html:my effect"), "html%3Amy%20effect");
    assert_eq!(path_segment("Night / 2"), "Night%20%2F%202");
    assert_eq!(path_segment("a-b_c.d~e"), "a-b_c.d~e");
    assert_eq!(path_segment("é"), "%C3%A9", "each UTF-8 byte is encoded");
    assert_eq!(
        preset_route("html:ink", "Night / 2"),
        "/api/v1/effects/html%3Aink/presets/Night%20%2F%202"
    );
    assert_eq!(ink_presets_route(), "/api/v1/effects/html%3Aink/presets");
}

#[test]
fn a_wrong_property_is_refused_before_anything_is_read_or_written() {
    let home = TempHome::new("fx-badprop");
    let fresh = || FxApi::new(run_scenes()).route("GET", &ink_route(), ink_detail());

    let api = fresh();
    let error = preset_save(&api, &save_args(&["speed"], Some("agent-1")), false).unwrap_err();
    assert!(error.to_string().contains("is not a key=value pair"), "{error}");
    assert!(api.asked().is_empty(), "a pair with no = sends nothing, not even a read: {:?}", api.asked());

    let api = fresh();
    let error = preset_save(&api, &save_args(&["speed=1", "speed=2"], Some("agent-1")), false).unwrap_err();
    assert!(error.to_string().contains("--prop speed is given twice"), "{error}");
    assert!(api.asked().is_empty(), "a repeated key sends nothing: {:?}", api.asked());

    for (pair, needle) in [
        ("bogus=1", "bogus is not a property of this effect"),
        ("speed=99", "--prop speed"),
        ("tint=blue", "--prop tint"),
    ] {
        let api = fresh();
        let error = preset_save(&api, &save_args(&[pair], Some("agent-1")), false).unwrap_err();
        assert!(error.to_string().contains(needle), "{pair}: {error}");
        assert_eq!(
            api.asked(),
            vec![("GET".to_string(), ink_route(), None)],
            "{pair}: only the effect was read; nothing was written"
        );
    }
    assert!(home.files().is_empty(), "no record was started: {:?}", home.files());
}

/// NIT 9 of the #412 review: a schema kind this CLI cannot read is its own sentence, not "is
/// not a property of this effect".
#[test]
fn a_schema_kind_this_cli_cannot_read_is_not_reported_as_a_missing_property() {
    let home = TempHome::new("fx-badkind");
    let mut detail = ink_detail();
    detail["schema"]["properties"][0]["kind"] = serde_json::json!({ "type": "sparkle" });
    let api = FxApi::new(run_scenes()).route("GET", &ink_route(), detail);
    let error = preset_save(&api, &save_args(&["speed=2"], Some("agent-1")), false).unwrap_err();
    assert!(
        error.to_string().contains("carries a kind this command cannot read"),
        "the message names the schema, not the key: {error}"
    );
    assert!(!error.to_string().contains("is not a property"), "{error}");
    assert!(api.writes().is_empty(), "{:?}", api.asked());
    assert!(home.files().is_empty(), "nothing was written: {:?}", home.files());
}

#[test]
fn preset_save_posts_the_typed_props_and_the_record_holds_it_pending_while_the_request_is_on_the_way() {
    let home = TempHome::new("fx-save");
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Seen::default()));
    let api = FxApi::new(run_scenes())
        .route("GET", &ink_route(), ink_detail())
        .route("POST", &ink_presets_route(), serde_json::json!({ "user_presets": [] }))
        .on_write(seen_at_write(record_at(&home), run_folder(&home, "presets"), seen.clone()));
    let text = text_of(
        preset_save(&api, &save_args(&["speed=7", "tint=#ff0000"], Some("agent-1")), false).unwrap(),
    );
    assert_eq!(text, "saved preset \"Night\" of html:ink\n");

    let writes = api.writes();
    assert_eq!(writes.len(), 1, "one write: {writes:?}");
    assert_eq!((writes[0].0.as_str(), writes[0].1.as_str()), ("POST", ink_presets_route().as_str()));
    let body: serde_json::Value = serde_json::from_str(writes[0].2.as_deref().expect("a body")).unwrap();
    assert_eq!(body["name"], "Night");
    assert_eq!(body["props"]["speed"], serde_json::json!({ "type": "number", "value": 7.0 }));
    assert_eq!(body["props"]["tint"], serde_json::json!({ "type": "color", "value": "#ff0000" }));

    assert_eq!(
        seen_pending(&seen.lock().unwrap()),
        serde_json::json!([{ "op": "preset-save", "scene": "html:ink/Night" }]),
        "the record held the save as pending when the request went out"
    );
    let record = record_json(&home);
    assert_eq!(record["presets"], serde_json::json!([{ "effect": "html:ink", "name": "Night" }]), "{record}");
    assert!(record.get("pending").is_none(), "the pending save is cleared: {record}");
    assert_eq!(record["prior_active"], "gaming");
    assert_eq!(record["before"], run_scenes(), "the list at the run's first write");
}

#[test]
fn preset_save_without_a_run_writes_no_record_and_reads_no_scenes() {
    let home = TempHome::new("fx-save-norun");
    let api = FxApi::new(run_scenes())
        .route("GET", &ink_route(), ink_detail())
        .route("POST", &ink_presets_route(), serde_json::json!({ "user_presets": [] }));
    let document = json_of(preset_save(&api, &save_args(&["speed=7"], None), true).unwrap());
    assert_eq!(document["saved"], true);
    assert_eq!(document["run"], serde_json::Value::Null);
    assert_eq!((document["effect"].as_str(), document["preset"].as_str()), (Some("html:ink"), Some("Night")));
    assert_eq!(api.reads(canvas_proto::api::routes::SCENES), 0, "no run, no list of scenes");
    assert!(home.files().is_empty(), "no record, no copy: {:?}", home.files());
}

#[test]
fn a_bad_run_id_is_refused_by_every_effects_command_before_anything_is_read_or_sent() {
    let home = TempHome::new("fx-badrun");
    for bad in ["../x", "", "con", "a b"] {
        let api = FxApi::new(run_scenes());
        let errors = [
            preset_save(&api, &save_args(&["speed=1"], Some(bad)), false).unwrap_err(),
            preset_delete(&api, &preset_delete_args("Night", bad, false), false).unwrap_err(),
            effects_delete(&api, &effect_delete_args(bad, false, false), false).unwrap_err(),
            // A file that is not there: the run id is checked first, so the error is about the id.
            effects_import(&api, &import_args("missing.html", false, Some(bad)), false).unwrap_err(),
        ];
        for error in errors {
            assert!(error.to_string().contains("is not a run id"), "{bad:?}: {error}");
        }
        assert!(api.asked().is_empty(), "{bad:?}: the fake was never called: {:?}", api.asked());
    }
    assert!(home.files().is_empty(), "nothing was written: {:?}", home.files());
}

#[test]
fn a_preset_the_run_did_not_save_is_refused_and_nothing_is_sent_or_copied() {
    let home = TempHome::new("fx-pdel-notmine");
    home.write("agent-runs/agent-1.json", &run_record_with(serde_json::json!({})));
    let before = home.files();
    let api = FxApi::new(run_scenes()).route("GET", &ink_route(), ink_detail());
    let error = preset_delete(&api, &preset_delete_args("Night", "agent-1", false), false).unwrap_err();
    assert_eq!(
        error.to_string(),
        "the preset \"Night\" of html:ink was not made by run agent-1; nothing changed",
        "a preset the record does not list is refused"
    );
    assert!(api.writes().is_empty(), "no delete was sent: {:?}", api.asked());
    assert_eq!(home.files(), before, "no copy was taken");

    // The same refusal names the writes the run holds with no known outcome.
    home.write(
        "agent-runs/agent-1.json",
        &run_record_with(serde_json::json!({ "pending": [{ "op": "preset-save", "scene": "html:ink/Night" }] })),
    );
    let error = preset_delete(&api, &preset_delete_args("night", "agent-1", false), false).unwrap_err();
    assert_eq!(
        error.to_string(),
        "the preset \"Night\" of html:ink was not made by run agent-1; nothing changed. Run agent-1 holds writes with no known outcome: preset-save html:ink/Night."
    );
    assert!(api.writes().is_empty());

    // A preset that is not in the library at all is its own sentence.
    let error = preset_delete(&api, &preset_delete_args("Nope", "agent-1", false), false).unwrap_err();
    assert_eq!(error.to_string(), "html:ink has no preset of yours named \"Nope\"; nothing changed");
    // A missing record refuses the same way the scenes commands do.
    let error = preset_delete(&api, &preset_delete_args("Night", "agent-9", false), false).unwrap_err();
    assert_eq!(error.to_string(), "no record of run agent-9; nothing changed");
}

#[test]
fn a_preset_delete_copies_the_preset_whole_first_then_deletes_it_and_forgets_it() {
    let home = TempHome::new("fx-pdel");
    home.write("agent-runs/agent-1.json", &record_with_ink_and_night());
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Seen::default()));
    let api = FxApi::new(run_scenes())
        .route("GET", &ink_route(), ink_detail())
        .route("DELETE", &preset_route("html:ink", "Night"), serde_json::json!({ "user_presets": [] }))
        .on_write(seen_at_write(record_at(&home), run_folder(&home, "presets"), seen.clone()));
    // The name matches without regard to case, and the stored name goes in the route.
    let text = text_of(preset_delete(&api, &preset_delete_args("night", "agent-1", false), false).unwrap());
    assert_eq!(text, "deleted preset \"Night\" of html:ink\n");
    let writes = api.writes();
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert_eq!(
        (writes[0].0.as_str(), writes[0].1.as_str()),
        ("DELETE", "/api/v1/effects/html%3Aink/presets/Night")
    );

    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.files.len(), 1, "the copy was on disk when the delete went out: {:?}", seen.files);
    assert_eq!(
        seen_pending(&seen),
        serde_json::json!([{ "op": "preset-delete", "scene": "html:ink/Night" }]),
        "the record held the delete as pending when the request went out"
    );
    let copy: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(run_folder(&home, "presets").join(&seen.files[0])).expect("the copy is there"),
    )
    .unwrap();
    assert_eq!(copy["effect"], "html:ink");
    assert_eq!(copy["preset"], ink_detail()["user_presets"][0], "the whole preset, props and all");

    let record = record_json(&home);
    assert!(record.get("presets").is_none(), "the preset is forgotten: {record}");
    assert!(record.get("pending").is_none(), "{record}");
    assert_eq!(record["effects"], serde_json::json!([{ "id": "html:ink" }]), "the effect is untouched");
}

#[test]
fn a_preset_copy_that_cannot_be_written_sends_nothing() {
    let home = TempHome::new("fx-pdel-nocopy");
    home.write("agent-runs/agent-1.json", &record_with_ink_and_night());
    // A file where the copy's folder must be.
    home.write("agent-runs/agent-1/presets", "in the way");
    let record_before = std::fs::read_to_string(record_at(&home)).unwrap();
    let api = FxApi::new(run_scenes()).route("GET", &ink_route(), ink_detail());
    let error = preset_delete(&api, &preset_delete_args("Night", "agent-1", false), false).unwrap_err();
    assert!(error.to_string().contains("could not save the preset"), "{error}");
    assert!(api.writes().is_empty(), "a copy that cannot be written sends nothing: {:?}", api.asked());
    assert_eq!(std::fs::read_to_string(record_at(&home)).unwrap(), record_before, "no pending entry");
}

#[test]
fn a_dry_run_of_a_delete_writes_nothing_and_sends_no_write() {
    let home = TempHome::new("fx-dry");
    home.write("agent-runs/agent-1.json", &record_with_ink_and_night());
    let before = home.files();
    let record_before = std::fs::read_to_string(record_at(&home)).unwrap();

    let api = FxApi::new(run_scenes()).route("GET", &ink_route(), ink_detail());
    let text = text_of(preset_delete(&api, &preset_delete_args("Night", "agent-1", true), false).unwrap());
    assert_eq!(text, "would delete preset \"Night\" of html:ink\n");
    let document = json_of(preset_delete(&api, &preset_delete_args("Night", "agent-1", true), true).unwrap());
    assert_eq!(document["saved"], false);
    assert!(api.writes().is_empty(), "a dry run sends no write: {:?}", api.asked());

    let api = FxApi::new(run_scenes());
    let text = text_of(effects_delete(&api, &effect_delete_args("agent-1", false, true), false).unwrap());
    assert_eq!(text, "would delete html:ink\n");
    assert_eq!(
        api.asked(),
        vec![
            ("GET".to_string(), canvas_proto::api::routes::SCENES.to_string(), None),
            ("GET".to_string(), canvas_proto::api::routes::STACKS.to_string(), None),
        ],
        "a dry run only reads the scenes and the stacks: no source, no copy, no delete"
    );
    assert_eq!(home.files(), before, "no record rewrite, no copy: the whole home is as it was");
    assert_eq!(std::fs::read_to_string(record_at(&home)).unwrap(), record_before);
}

#[test]
fn an_effect_the_run_did_not_import_is_refused_without_asking_the_daemon_anything() {
    let home = TempHome::new("fx-edel-notmine");
    home.write("agent-runs/agent-1.json", &run_record_with(serde_json::json!({})));
    let before = home.files();
    let api = FxApi::new(run_scenes());
    for effect in ["html:ink", "waves"] {
        let args = EffectDeleteArgs { effect: effect.into(), keep_presets: false, force: false, run: "agent-1".into(), dry_run: false };
        let error = effects_delete(&api, &args, false).unwrap_err();
        assert_eq!(error.to_string(), format!("{effect} was not made by run agent-1; nothing changed"));
    }
    assert!(api.asked().is_empty(), "not made by the run: no request at all: {:?}", api.asked());
    assert_eq!(home.files(), before);
}

#[test]
fn an_effect_a_scene_plays_is_refused_until_force() {
    let home = TempHome::new("fx-edel-played");
    home.write("agent-runs/agent-1.json", &record_with_ink_and_night());
    let before = home.files();
    for keep_presets in [false, true] {
        let api = FxApi::new(scenes_playing("html:ink"));
        let error = effects_delete(&api, &effect_delete_args("agent-1", keep_presets, false), false).unwrap_err();
        assert_eq!(
            error.to_string(),
            "html:ink is played by the scenes \"Gaming\", \"Movie\"; nothing deleted. Use --force to delete it anyway.",
            "the refusal names the scenes and the way through"
        );
        assert_eq!(
            api.asked(),
            vec![("GET".to_string(), canvas_proto::api::routes::SCENES.to_string(), None)],
            "no source read, no delete"
        );
    }
    // The id matches without regard to case, and one scene is one scene.
    let one = serde_json::json!({ "active": "x", "scenes": [
        { "id": "x", "name": "Solo", "rev": 1, "groups": [
            { "id": "g", "name": "G", "members": [], "plays": { "type": "effect", "effect": "HTML:INK", "props": {} } } ] } ] });
    let api = FxApi::new(one);
    let error = effects_delete(&api, &effect_delete_args("agent-1", false, false), false).unwrap_err();
    assert!(error.to_string().contains("is played by the scene \"Solo\";"), "{error}");
    assert_eq!(home.files(), before, "no copy was taken");

    // --force is the way through: it sends the API's force flag and deletes.
    for (flags, query) in [
        (vec!["--force"], "?force=true"),
        (vec!["--keep-presets", "--force"], "?keep_presets=true&force=true"),
    ] {
        home.write("agent-runs/agent-1.json", &record_with_ink_and_night());
        let mut words = vec!["canvas-rgb", "effects", "delete", INK, "--run", "agent-1"];
        words.extend(flags.iter().copied());
        let cli = Cli::try_parse_from(&words).expect("--force is accepted");
        let Command::Effects(EffectsCommand::Delete(args)) = cli.command else {
            panic!("not effects delete: {words:?}");
        };
        let api = FxApi::new(scenes_playing("html:ink"))
            .route(
                "GET",
                &ink_source_route(),
                serde_json::json!({ "source": "<html>ink</html>", "file_name": "ink.html" }),
            )
            .route("GET", &ink_route(), ink_detail())
            .route(
                "DELETE",
                &format!("{}{query}", ink_route()),
                serde_json::json!({ "ok": true, "id": "html:ink", "presets_removed": 0 }),
            );
        let text = text_of(effects_delete(&api, &args, false).unwrap());
        assert_eq!(text, "deleted html:ink\n");
        assert_eq!(api.writes()[0].1, format!("{}{query}", ink_route()));
    }
}

/// SHOULD-FIX 2 of the #412 review: a saved stack that uses the effect as a layer, or only as
/// a layer's mask, blocks the delete too, and the stacks are named the way the scenes are.
#[test]
fn an_effect_a_stack_layers_or_masks_is_never_deleted_and_the_stacks_are_named() {
    let home = TempHome::new("fx-edel-stacked");
    home.write("agent-runs/agent-1.json", &record_with_ink_and_night());
    let before = home.files();
    let listed = || {
        serde_json::json!({ "stacks": [
            { "id": "stack:Sunset", "name": "Sunset", "layers": 1, "html_layers": 1, "missing": [] } ] })
    };
    let sunset = effect_route(canvas_proto::api::routes::STACK, "stack:Sunset");
    // One layer names the effect outright; one names it only as its mask, in another case.
    for detail in [
        serde_json::json!({ "stack": { "id": "stack:Sunset", "layers": [
            { "id": "l1", "name": "Ink", "effect": INK } ] }, "layers": [] }),
        serde_json::json!({ "stack": { "id": "stack:Sunset", "layers": [
            { "id": "l1", "name": "Heat", "effect": "fire",
              "mask": { "effect": "HTML:INK", "amount": 100 } } ] }, "layers": [] }),
    ] {
        let api = FxApi::new(run_scenes())
            .route("GET", canvas_proto::api::routes::STACKS, listed())
            .route("GET", &sunset, detail);
        let error = effects_delete(&api, &effect_delete_args("agent-1", false, false), false).unwrap_err();
        assert_eq!(
            error.to_string(),
            "html:ink is a layer or a mask of the stack \"Sunset\"; nothing deleted. Change those layers to another effect first.",
            "a stack that uses the effect is named, and no flag forces it"
        );
        assert!(api.writes().is_empty(), "no DELETE is sent: {:?}", api.asked());
        assert_eq!(api.reads(&ink_source_route()), 0, "the effect is not even copied");
        assert_eq!(home.files(), before, "no copy was taken");
    }
    // Two stacks, both naming it: the plural, and both names.
    let listed = || {
        serde_json::json!({ "stacks": [
            { "id": "stack:Sunset", "name": "Sunset", "layers": 1, "html_layers": 0, "missing": [] },
            { "id": "stack:Dusk", "name": "Dusk", "layers": 2, "html_layers": 1, "missing": [] } ] })
    };
    let api = FxApi::new(run_scenes())
        .route("GET", canvas_proto::api::routes::STACKS, listed())
        .route(
            "GET",
            &sunset,
            serde_json::json!({ "stack": { "id": "stack:Sunset", "layers": [
                { "id": "l1", "effect": INK } ] }, "layers": [] }),
        )
        .route(
            "GET",
            &effect_route(canvas_proto::api::routes::STACK, "stack:Dusk"),
            serde_json::json!({ "stack": { "id": "stack:Dusk", "layers": [
                { "id": "l2", "effect": "fire" },
                { "id": "l1", "effect": INK } ] }, "layers": [] }),
        );
    let error = effects_delete(&api, &effect_delete_args("agent-1", false, false), false).unwrap_err();
    assert_eq!(
        error.to_string(),
        "html:ink is a layer or a mask of the stacks \"Sunset\", \"Dusk\"; nothing deleted. Change those layers to another effect first."
    );
    assert!(api.writes().is_empty(), "{:?}", api.asked());
    // A stack that names another effect leaves the delete alone: it goes through to the copy.
    let api = FxApi::new(run_scenes())
        .route(
            "GET",
            canvas_proto::api::routes::STACKS,
            serde_json::json!({ "stacks": [
                { "id": "stack:Sunset", "name": "Sunset", "layers": 1, "html_layers": 0, "missing": [] } ] }),
        )
        .route(
            "GET",
            &sunset,
            serde_json::json!({ "stack": { "id": "stack:Sunset", "layers": [
                { "id": "l1", "effect": "fire" } ] }, "layers": [] }),
        )
        .route("GET", &ink_source_route(), serde_json::json!({ "source": "<html>ink</html>", "file_name": "ink.html" }))
        .route("GET", &ink_route(), ink_detail())
        .route("DELETE", &ink_route(), serde_json::json!({ "ok": true, "id": "html:ink", "presets_removed": 1 }));
    let text = text_of(effects_delete(&api, &effect_delete_args("agent-1", false, false), false).unwrap());
    assert_eq!(text, "deleted html:ink (1 preset removed)\n", "another effect's stack is not in the way");
}

#[test]
fn an_effect_delete_copies_the_source_and_the_presets_first_then_deletes_and_forgets_them() {
    let home = TempHome::new("fx-edel");
    home.write("agent-runs/agent-1.json", &record_with_ink_and_night());
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Seen::default()));
    let api = FxApi::new(run_scenes())
        .route("GET", &ink_source_route(), serde_json::json!({ "source": "<html>ink</html>", "file_name": "ink.html" }))
        .route("GET", &ink_route(), ink_detail())
        .route(
            "DELETE",
            &ink_route(),
            serde_json::json!({ "ok": true, "id": "html:ink", "presets_removed": 1 }),
        )
        .on_write(seen_at_write(record_at(&home), run_folder(&home, "effects"), seen.clone()));
    let text = text_of(effects_delete(&api, &effect_delete_args("agent-1", false, false), false).unwrap());
    assert_eq!(text, "deleted html:ink (1 preset removed)\n");
    let writes = api.writes();
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert_eq!((writes[0].0.as_str(), writes[0].1.as_str()), ("DELETE", "/api/v1/effects/html%3Aink"));

    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.files.len(), 1, "the copy was on disk when the delete went out: {:?}", seen.files);
    assert_eq!(
        seen_pending(&seen),
        serde_json::json!([{ "op": "effect-delete", "scene": "html:ink" }]),
        "the record held the delete as pending when the request went out"
    );
    let copy: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(run_folder(&home, "effects").join(&seen.files[0])).expect("the copy is there"),
    )
    .unwrap();
    assert_eq!(copy["id"], "html:ink");
    assert_eq!(copy["source"], "<html>ink</html>");
    assert_eq!(copy["file_name"], "ink.html");
    assert_eq!(copy["user_presets"], ink_detail()["user_presets"], "the presets go with the effect, so they are copied");

    let record = record_json(&home);
    assert!(record.get("effects").is_none(), "the effect is forgotten: {record}");
    assert!(record.get("presets").is_none(), "its presets went with it: {record}");
    assert!(record.get("pending").is_none(), "{record}");

    // --keep-presets: the query, and the record keeps the presets the library kept.
    home.write("agent-runs/agent-1.json", &record_with_ink_and_night());
    let api = FxApi::new(run_scenes())
        .route("GET", &ink_source_route(), serde_json::json!({ "source": "<html>ink</html>", "file_name": "ink.html" }))
        .route("GET", &ink_route(), ink_detail())
        .route(
            "DELETE",
            &format!("{}?keep_presets=true", ink_route()),
            serde_json::json!({ "ok": true, "id": "html:ink", "presets_removed": 0 }),
        );
    let text = text_of(effects_delete(&api, &effect_delete_args("agent-1", true, false), false).unwrap());
    assert_eq!(text, "deleted html:ink\n");
    assert_eq!(api.writes()[0].1, "/api/v1/effects/html%3Aink?keep_presets=true");
    let record = record_json(&home);
    assert_eq!(record["presets"], serde_json::json!([{ "effect": "html:ink", "name": "Night" }]), "{record}");
    home.write("agent-runs/agent-1.json", &record_with_ink_and_night());
    let document = json_of(effects_delete(&api, &effect_delete_args("agent-1", true, false), true).unwrap());
    assert_eq!(document["deleted"], "html:ink");
    assert_eq!((document["saved"].as_bool(), document["run"].as_str()), (Some(true), Some("agent-1")));
}

#[test]
fn an_effect_copy_that_cannot_be_written_or_has_no_source_sends_nothing() {
    let home = TempHome::new("fx-edel-nocopy");
    home.write("agent-runs/agent-1.json", &record_with_ink_and_night());
    home.write("agent-runs/agent-1/effects", "in the way");
    let record_before = std::fs::read_to_string(record_at(&home)).unwrap();
    let api = FxApi::new(run_scenes())
        .route("GET", &ink_source_route(), serde_json::json!({ "source": "<html>ink</html>", "file_name": "ink.html" }))
        .route("GET", &ink_route(), ink_detail());
    let error = effects_delete(&api, &effect_delete_args("agent-1", false, false), false).unwrap_err();
    assert!(error.to_string().contains("could not save the effect"), "{error}");
    assert!(api.writes().is_empty(), "a copy that cannot be written sends nothing: {:?}", api.asked());
    assert_eq!(std::fs::read_to_string(record_at(&home)).unwrap(), record_before, "no pending entry");

    // An answer with no source is no copy either.
    let api = FxApi::new(run_scenes()).route("GET", &ink_source_route(), serde_json::json!({ "file_name": "ink.html" }));
    let error = effects_delete(&api, &effect_delete_args("agent-1", false, false), false).unwrap_err();
    assert!(error.to_string().contains("the daemon sent no source for html:ink"), "{error}");
    assert!(api.writes().is_empty(), "{:?}", api.asked());
}

/// SHOULD-FIX 5 of the #412 review: a missing or non-array `user_presets` is a copy that is not
/// the effect's whole content, so it is an error and the delete never goes out.
#[test]
fn an_effect_answer_without_a_readable_preset_list_is_refused_and_nothing_is_deleted() {
    let home = TempHome::new("fx-edel-nopresets");
    home.write("agent-runs/agent-1.json", &record_with_ink_and_night());
    let record_before = std::fs::read_to_string(record_at(&home)).unwrap();
    let mut missing = ink_detail();
    missing.as_object_mut().expect("an object").remove("user_presets");
    for answer in [
        missing,
        serde_json::json!({ "user_presets": null }),
        serde_json::json!({ "user_presets": { "Night": 1 } }),
    ] {
        let api = FxApi::new(run_scenes())
            .route("GET", &ink_source_route(), serde_json::json!({ "source": "<html>ink</html>", "file_name": "ink.html" }))
            .route("GET", &ink_route(), answer.clone());
        let error = effects_delete(&api, &effect_delete_args("agent-1", false, false), false).unwrap_err();
        assert_eq!(
            error.to_string(),
            "could not read the effect's presets; nothing deleted",
            "a delete never drops presets it could not copy: {answer}"
        );
        assert!(api.writes().is_empty(), "the DELETE is never sent: {:?}", api.asked());
        assert_eq!(
            std::fs::read_to_string(record_at(&home)).unwrap(),
            record_before,
            "the record is untouched: no pending entry"
        );
        assert!(!run_folder(&home, "effects").exists(), "no half copy is left behind");
    }
    // The list command refuses the same answer instead of showing an effect with no presets.
    let api = FxApi::new(run_scenes()).route("GET", &ink_route(), serde_json::json!({ "schema": { "id": INK } }));
    let error = preset_list(&api, &PresetListArgs { effect: INK.into() }, false).unwrap_err();
    assert_eq!(error.to_string(), "could not read the effect's presets; nothing changed");
}

/// #856 case 5: the person edits the preset the run saved; the run's delete is refused, dry
/// run included. Changed back to what the run saved, it deletes again.
#[test]
fn a_preset_the_person_edited_since_the_run_saved_it_is_not_deleted() {
    let _home = TempHome::new("fx-pdel-changed");
    let saved = serde_json::json!({
        "user_presets": [{ "name": "Night", "props": { "speed": { "type": "number", "value": 7.0 } } }]
    });
    let api = FxApi::new(run_scenes())
        .route("GET", &ink_route(), ink_detail())
        .route("POST", &ink_presets_route(), saved);
    preset_save(&api, &save_args(&["speed=7"], Some("agent-1")), false).unwrap();

    let mut edited = ink_detail();
    edited["user_presets"][0]["props"]["speed"]["value"] = serde_json::json!(3.0);
    let api = FxApi::new(run_scenes())
        .route("GET", &ink_route(), edited)
        .route("DELETE", &preset_route(INK, "Night"), serde_json::json!({ "user_presets": [] }));
    for dry_run in [false, true] {
        let error = preset_delete(&api, &preset_delete_args("Night", "agent-1", dry_run), false).unwrap_err();
        assert!(
            error.to_string().contains("changed since run agent-1 saved it"),
            "dry_run={dry_run}: {error}"
        );
    }
    assert!(api.writes().is_empty(), "nothing was sent: {:?}", api.asked());

    // The person puts the values back: what is there is what the run saved, so it deletes.
    let api = FxApi::new(run_scenes())
        .route("GET", &ink_route(), ink_detail())
        .route("DELETE", &preset_route(INK, "Night"), serde_json::json!({ "user_presets": [] }));
    preset_delete(&api, &preset_delete_args("Night", "agent-1", false), false).unwrap();
    assert_eq!(api.writes().len(), 1, "the restored preset was deleted: {:?}", api.asked());
}

/// A preset the run saved and the person has since edited is not replaced over their edit either.
#[test]
fn a_preset_the_person_edited_since_the_run_saved_it_is_not_replaced_by_the_run() {
    let _home = TempHome::new("fx-prep-changed");
    let saved = serde_json::json!({
        "user_presets": [{ "name": "Night", "props": { "speed": { "type": "number", "value": 7.0 } } }]
    });
    let api = FxApi::new(run_scenes())
        .route("GET", &ink_route(), ink_detail())
        .route("POST", &ink_presets_route(), saved);
    preset_save(&api, &save_args(&["speed=7"], Some("agent-1")), false).unwrap();

    let mut edited = ink_detail();
    edited["user_presets"][0]["props"]["speed"]["value"] = serde_json::json!(2.0);
    let api = FxApi::new(run_scenes())
        .route("GET", &ink_route(), edited)
        .route("PUT", &preset_route(INK, "Night"), serde_json::json!({ "user_presets": [] }));
    let args = PresetReplaceArgs {
        effect: INK.into(),
        name: "Night".into(),
        rename_to: None,
        props: vec!["speed=9".into()],
        run: "agent-1".into(),
        dry_run: false,
    };
    let error = preset_replace(&api, &args, false).unwrap_err();
    assert!(error.to_string().contains("changed since run agent-1 saved it"), "{error}");
    assert!(api.writes().is_empty(), "nothing was sent: {:?}", api.asked());
}

/// #856 case 6: the person's own preset sits on the effect the run imported. Deleting the
/// effect would take it with no copy of theirs made, so the run is refused and the preset is
/// named; `--keep-presets` is the way through, and the preset survives.
#[test]
fn an_effect_with_the_persons_presets_on_it_is_not_deleted_by_the_run() {
    let home = TempHome::new("fx-edel-personpreset");
    let file = home.write("ink.html", "<html>ink</html>");
    let source = serde_json::json!({ "source": "<html>ink</html>", "file_name": "ink.html" });
    let api = FxApi::new(run_scenes())
        .route("GET", &ink_source_route(), source.clone())
        .route(
            "POST",
            canvas_proto::api::routes::EFFECTS_IMPORT,
            serde_json::json!({ "effect": { "id": "html:ink", "name": "Ink" }, "replaced": false }),
        );
    effects_import(&api, &import_args(&file, false, Some("agent-1")), false).unwrap();

    let mut with_persons = ink_detail();
    with_persons["user_presets"] =
        serde_json::json!([{ "name": "Mine", "props": { "speed": { "type": "number", "value": 1.0 } } }]);
    let api = FxApi::new(run_scenes())
        .route("GET", &ink_source_route(), source)
        .route("GET", &ink_route(), with_persons)
        .route("DELETE", &ink_route(), serde_json::json!({ "ok": true, "id": "html:ink", "presets_removed": 1 }))
        .route(
            "DELETE",
            &format!("{}?keep_presets=true", ink_route()),
            serde_json::json!({ "ok": true, "id": "html:ink", "presets_removed": 0 }),
        );
    for dry_run in [false, true] {
        let error = effects_delete(&api, &effect_delete_args("agent-1", false, dry_run), false).unwrap_err();
        assert!(error.to_string().contains("\"Mine\""), "dry_run={dry_run}: the person's preset is named: {error}");
        assert!(error.to_string().contains("nothing deleted"), "{error}");
    }
    assert!(api.writes().is_empty(), "nothing was sent: {:?}", api.asked());

    let text = text_of(effects_delete(&api, &effect_delete_args("agent-1", true, false), false).unwrap());
    assert_eq!(text, "deleted html:ink\n", "keeping the presets, the delete goes ahead");
}

/// The effect's source is not what the run imported any more: someone changed the file, so the
/// run's delete is refused.
#[test]
fn an_effect_whose_source_changed_since_the_import_is_not_deleted_by_the_run() {
    let home = TempHome::new("fx-edel-source-changed");
    let file = home.write("ink.html", "<html>ink</html>");
    let api = FxApi::new(run_scenes())
        .route(
            "GET",
            &ink_source_route(),
            serde_json::json!({ "source": "<html>ink</html>", "file_name": "ink.html" }),
        )
        .route(
            "POST",
            canvas_proto::api::routes::EFFECTS_IMPORT,
            serde_json::json!({ "effect": { "id": "html:ink", "name": "Ink" }, "replaced": false }),
        );
    effects_import(&api, &import_args(&file, false, Some("agent-1")), false).unwrap();

    let api = FxApi::new(run_scenes())
        .route(
            "GET",
            &ink_source_route(),
            serde_json::json!({ "source": "<html>person</html>", "file_name": "ink.html" }),
        )
        .route("GET", &ink_route(), ink_detail())
        .route("DELETE", &ink_route(), serde_json::json!({ "ok": true, "id": "html:ink", "presets_removed": 1 }));
    let error = effects_delete(&api, &effect_delete_args("agent-1", false, false), false).unwrap_err();
    assert!(error.to_string().contains("changed since run agent-1 saved it"), "{error}");
    assert!(api.writes().is_empty(), "nothing was sent: {:?}", api.asked());
}

/// An effect whose source the daemon cannot give is not known to be the run's any more: the delete
/// and the replace stop, and the person's preset check is never skipped.
#[test]
fn an_effect_whose_source_cannot_be_read_is_left_alone() {
    let home = TempHome::new("fx-source-unread");
    let file = home.write("ink.html", "<html>ink</html>");
    // The import itself never reads the source back, so a lost answer cannot weaken the record.
    let api = FxApi::new(run_scenes()).route(
        "POST",
        canvas_proto::api::routes::EFFECTS_IMPORT,
        serde_json::json!({ "effect": { "id": "html:ink", "name": "Ink" }, "replaced": false }),
    );
    effects_import(&api, &import_args(&file, false, Some("agent-1")), false).unwrap();

    for source in [None, Some(serde_json::json!({ "file_name": "ink.html" }))] {
        let mut api = FxApi::new(run_scenes())
            .route("GET", canvas_proto::api::routes::EFFECTS, serde_json::json!({ "effects": [{ "id": "html:ink" }] }))
            .route("GET", &ink_route(), ink_detail())
            .route("DELETE", &ink_route(), serde_json::json!({ "ok": true, "id": "html:ink", "presets_removed": 1 }));
        if let Some(answer) = source {
            api = api.route("GET", &ink_source_route(), answer);
        }
        assert!(effects_delete(&api, &effect_delete_args("agent-1", false, false), false).is_err());
        assert!(effects_import(&api, &import_args(&file, true, Some("agent-1")), false).is_err());
        assert!(api.writes().is_empty(), "nothing was sent: {:?}", api.asked());
    }
}

/// `rev` is left out of a document's fingerprint, and a preset's props are not a document: an
/// effect may have a property called `rev`.
#[test]
fn a_presets_property_called_rev_counts_as_content() {
    let props = |rev: f64| serde_json::json!({ "rev": { "type": "number", "value": rev } });
    assert_ne!(preset_fingerprint(&props(2.0)), preset_fingerprint(&props(5.0)));
}

#[test]
fn an_import_with_a_run_is_pending_while_it_is_sent_and_the_effect_is_noted() {
    let home = TempHome::new("fx-import");
    let file = home.write("ink.html", "<html>ink</html>");
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Seen::default()));
    let answer = serde_json::json!({ "effect": { "id": "html:ink", "name": "Ink" }, "replaced": false });
    let api = FxApi::new(run_scenes())
        .route("POST", canvas_proto::api::routes::EFFECTS_IMPORT, answer)
        .on_write(seen_at_write(record_at(&home), run_folder(&home, "effects"), seen.clone()));
    let text = text_of(effects_import(&api, &import_args(&file, false, Some("agent-1")), false).unwrap());
    assert_eq!(text, "imported html:ink (Ink)\n");
    let writes = api.writes();
    assert_eq!(writes.len(), 1, "{writes:?}");
    let body: serde_json::Value = serde_json::from_str(writes[0].2.as_deref().expect("a body")).unwrap();
    assert_eq!(body, serde_json::json!({ "file_name": "ink.html", "html": "<html>ink</html>", "replace": false }));
    assert_eq!(
        seen_pending(&seen.lock().unwrap()),
        serde_json::json!([{ "op": "import", "scene": "ink.html" }]),
        "the record held the import as pending when the request went out"
    );
    let record = record_json(&home);
    let sent = crate::agent_run::fingerprint_text("<html>ink</html>");
    assert_eq!(record["effects"], serde_json::json!([{ "id": "html:ink", "fingerprint": sent }]), "{record}");
    assert!(record.get("pending").is_none(), "{record}");
    assert_eq!(record["before"], run_scenes());
    assert!(seen.lock().unwrap().files.is_empty(), "a plain import copies nothing");
}

#[test]
fn an_import_without_a_run_writes_no_record_and_answers_one_document() {
    let home = TempHome::new("fx-import-norun");
    let file = home.write("ink.html", "<html>ink</html>");
    let before = home.files();
    let answer = serde_json::json!({ "effect": { "id": "html:ink", "name": "Ink" }, "replaced": true });
    let api = FxApi::new(run_scenes()).route("POST", canvas_proto::api::routes::EFFECTS_IMPORT, answer);
    let text = text_of(effects_import(&api, &import_args(&file, true, None), false).unwrap());
    assert_eq!(text, "imported html:ink (Ink); it replaced the file of the same name\n");
    let document = json_of(effects_import(&api, &import_args(&file, true, None), true).unwrap());
    assert_eq!(document["saved"], true);
    assert_eq!(document["run"], serde_json::Value::Null);
    assert_eq!(document["effect"]["id"], "html:ink");
    assert_eq!(document["replaced"], true);
    assert_eq!(api.reads(canvas_proto::api::routes::SCENES), 0, "no run, no list of scenes");
    assert_eq!(home.files(), before, "no record, no copy");
}

#[test]
fn an_import_file_over_the_cap_is_refused_in_one_sentence_before_any_request() {
    let home = TempHome::new("fx-import-big");
    let big = home.write("big.html", &"x".repeat(canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES + 1));
    let api = FxApi::new(run_scenes());
    let error = effects_import(&api, &import_args(&big, false, Some("agent-1")), false).unwrap_err();
    assert!(error.to_string().contains("is over"), "{error}");
    assert!(!error.to_string().contains('\n'), "one sentence: {error}");
    assert!(api.asked().is_empty(), "read before any request: {:?}", api.asked());
    let error = effects_import(&api, &import_args("/no/such/file.html", false, None), false).unwrap_err();
    assert!(error.to_string().contains("could not read"), "{error}");
    assert!(api.asked().is_empty());
    let exact = home.write("exact.html", &"x".repeat(canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES));
    let answer = serde_json::json!({ "effect": { "id": "html:exact", "name": "Exact" }, "replaced": false });
    let api = FxApi::new(run_scenes()).route("POST", canvas_proto::api::routes::EFFECTS_IMPORT, answer);
    effects_import(&api, &import_args(&exact, false, None), false).expect("a file at the cap is accepted");
}

#[test]
fn a_replace_with_a_run_overwrites_only_an_effect_the_run_imported_and_copies_it_first() {
    let home = TempHome::new("fx-replace");
    let file = home.write("ink.html", "<html>new</html>");
    let listed = serde_json::json!({ "effects": [{ "id": "html:ink", "name": "Ink" }], "active": null, "failed": [] });

    // The effect is in the library and the run did not import it: refused, nothing copied.
    home.write("agent-runs/agent-1.json", &run_record_with(serde_json::json!({})));
    let before = home.files();
    let api = FxApi::new(run_scenes()).route("GET", canvas_proto::api::routes::EFFECTS, listed.clone());
    let error = effects_import(&api, &import_args(&file, true, Some("agent-1")), false).unwrap_err();
    assert_eq!(error.to_string(), "html:ink was not made by run agent-1; nothing changed");
    assert!(api.writes().is_empty(), "{:?}", api.asked());
    assert_eq!(home.files(), before, "no copy");

    // A run with no record is refused too.
    let error = effects_import(&api, &import_args(&file, true, Some("agent-8")), false).unwrap_err();
    assert_eq!(error.to_string(), "html:ink was not made by run agent-8; nothing changed");
    assert!(api.writes().is_empty());

    // The run imported it: its source is copied first, then the import goes out with replace.
    home.write("agent-runs/agent-1.json", &record_with_ink_and_night());
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Seen::default()));
    let answer = serde_json::json!({ "effect": { "id": "html:ink", "name": "Ink" }, "replaced": true });
    let api = FxApi::new(run_scenes())
        .route("GET", canvas_proto::api::routes::EFFECTS, listed.clone())
        .route("GET", &ink_source_route(), serde_json::json!({ "source": "<html>old</html>", "file_name": "ink.html" }))
        .route("POST", canvas_proto::api::routes::EFFECTS_IMPORT, answer.clone())
        .on_write(seen_at_write(record_at(&home), run_folder(&home, "effects"), seen.clone()));
    effects_import(&api, &import_args(&file, true, Some("agent-1")), false).unwrap();
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.files.len(), 1, "the old source was on disk when the import went out: {:?}", seen.files);
    let copy: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(run_folder(&home, "effects").join(&seen.files[0])).unwrap(),
    )
    .unwrap();
    assert_eq!(copy["source"], "<html>old</html>");
    let body: serde_json::Value = serde_json::from_str(api.writes()[0].2.as_deref().unwrap()).unwrap();
    assert_eq!(body["replace"], true);

    // A copy that cannot be written sends nothing.
    home.write("agent-runs/agent-1.json", &record_with_ink_and_night());
    let api = FxApi::new(run_scenes())
        .route("GET", canvas_proto::api::routes::EFFECTS, listed)
        .route("GET", &ink_source_route(), serde_json::json!({ "source": "<html>old</html>", "file_name": "ink.html" }))
        .route("POST", canvas_proto::api::routes::EFFECTS_IMPORT, answer);
    std::fs::remove_dir_all(run_folder(&home, "effects")).unwrap();
    home.write("agent-runs/agent-1/effects", "in the way");
    let error = effects_import(&api, &import_args(&file, true, Some("agent-1")), false).unwrap_err();
    assert!(error.to_string().contains("could not save the effect"), "{error}");
    assert!(api.writes().is_empty(), "a copy that cannot be written sends nothing: {:?}", api.asked());
}

#[test]
fn a_replace_of_a_name_the_library_does_not_have_is_a_plain_create() {
    let home = TempHome::new("fx-replace-new");
    let file = home.write("fresh.html", "<html>fresh</html>");
    let answer = serde_json::json!({ "effect": { "id": "html:fresh", "name": "Fresh" }, "replaced": false });
    let api = FxApi::new(run_scenes())
        .route("GET", canvas_proto::api::routes::EFFECTS, serde_json::json!({ "effects": [], "active": null, "failed": [] }))
        .route("POST", canvas_proto::api::routes::EFFECTS_IMPORT, answer);
    effects_import(&api, &import_args(&file, true, Some("agent-1")), false).unwrap();
    assert_eq!(api.writes().len(), 1, "{:?}", api.asked());
    assert!(!run_folder(&home, "effects").exists(), "nothing existed, so nothing was copied");
    let sent = crate::agent_run::fingerprint_text("<html>fresh</html>");
    assert_eq!(record_json(&home)["effects"], serde_json::json!([{ "id": "html:fresh", "fingerprint": sent }]));
}

/// A file that does not load, or was added a moment ago, is in the folder and not in the list. The
/// run never made it, so its replace must reach the daemon as a plain import, which refuses.
#[test]
fn a_replace_never_overwrites_a_file_the_library_does_not_list() {
    let home = TempHome::new("fx-replace-unlisted");
    let file = home.write("wip.html", "<html>new</html>");
    let empty = serde_json::json!({ "effects": [], "active": null, "failed": [] });
    let api = FxApi::new(run_scenes())
        .route("GET", canvas_proto::api::routes::EFFECTS, empty)
        .refuse("POST", canvas_proto::api::routes::EFFECTS_IMPORT, 409, "wip.html is already installed");
    let error = effects_import(&api, &import_args(&file, true, Some("agent-1")), false).unwrap_err();
    assert!(
        error.to_string().contains("cannot be compared with what run agent-1 imported; nothing changed"),
        "the refusal says why: {error}"
    );
    let writes = api.writes();
    let body: serde_json::Value = serde_json::from_str(writes[0].2.as_deref().unwrap()).unwrap();
    assert_eq!(body["replace"], false, "the daemon is never told to overwrite: {body}");
    let record = record_json(&home);
    assert!(record.get("effects").is_none() && record.get("pending").is_none(), "nothing is recorded as made: {record}");
}

/// Starting values and the favourite mark go with the effect. An import starts with neither, so
/// a run's delete stops when one is there.
#[test]
fn an_effect_someone_set_up_since_the_import_is_not_deleted_by_the_run() {
    let home = TempHome::new("fx-edel-settings");
    let file = home.write("ink.html", "<html>ink</html>");
    let answer = serde_json::json!({ "effect": { "id": "html:ink", "name": "Ink" }, "replaced": false });
    let api = FxApi::new(run_scenes()).route("POST", canvas_proto::api::routes::EFFECTS_IMPORT, answer);
    effects_import(&api, &import_args(&file, false, Some("agent-1")), false).unwrap();

    let mut plain = ink_detail();
    plain["user_presets"] = serde_json::json!([]);
    // What the daemon answers when nothing was set: every property at its default.
    plain["props"] = serde_json::json!({
        "speed": { "type": "number", "value": 5.0 }, "tint": { "type": "color", "value": "#112233" }
    });
    let mut favourite = plain.clone();
    favourite["favorite"] = serde_json::json!(true);
    let mut values = plain.clone();
    values["props"]["speed"]["value"] = serde_json::json!(9.0);
    let with = |detail: &serde_json::Value| {
        FxApi::new(run_scenes())
            .route("GET", &ink_source_route(), serde_json::json!({ "source": "<html>ink</html>", "file_name": "ink.html" }))
            .route("GET", &ink_route(), detail.clone())
            .route("DELETE", &ink_route(), serde_json::json!({ "ok": true, "id": "html:ink", "presets_removed": 0 }))
    };
    for detail in [&favourite, &values] {
        for dry_run in [false, true] {
            let api = with(detail);
            let error = effects_delete(&api, &effect_delete_args("agent-1", false, dry_run), false).unwrap_err();
            assert!(error.to_string().contains("starting values or a favorite mark set since"), "{error}");
            assert!(api.writes().is_empty(), "nothing was sent: {:?}", api.asked());
        }
    }
    let api = with(&plain);
    assert_eq!(text_of(effects_delete(&api, &effect_delete_args("agent-1", false, false), false).unwrap()), "deleted html:ink\n");
}

/// Commands of one run at the same time: each reads the record, writes and saves it. They take
/// turns, so no command saves over another one's entry.
#[test]
fn commands_of_one_run_at_the_same_time_all_land_in_its_record() {
    let _home = TempHome::new("run-parallel");
    std::thread::scope(|scope| {
        for n in 0..6 {
            scope.spawn(move || {
                let mut record = crate::agent_run::read("agent-1")
                    .unwrap()
                    .unwrap_or_else(|| crate::agent_run::RunRecord::start("agent-1", &run_scenes()));
                std::thread::sleep(std::time::Duration::from_millis(20));
                record.note_effect(&format!("html:e{n}"), None);
                record.save().unwrap();
            });
        }
    });
    let record = crate::agent_run::load("AGENT-1").or_else(|_| crate::agent_run::load("agent-1")).unwrap();
    assert_eq!(record.effects.len(), 6, "every command's entry is there: {:?}", record.effects);
}

/// A dry run of a preset's rename refuses a name the daemon would refuse.
#[test]
fn a_dry_run_of_a_preset_rename_checks_the_new_name() {
    let home = TempHome::new("fx-prep-name");
    home.write("agent-runs/agent-1.json", &record_with_ink_and_night());
    let api = FxApi::new(run_scenes()).route("GET", &ink_route(), ink_detail());
    for (name, why) in [("n".repeat(60), "at most 40 characters"), ("  ".to_string(), "needs a name"), ("calm".to_string(), "already a preset")] {
        let args = PresetReplaceArgs {
            effect: INK.into(),
            name: "Night".into(),
            rename_to: Some(name),
            props: vec!["speed=9".into()],
            run: "agent-1".into(),
            dry_run: true,
        };
        let error = preset_replace(&api, &args, false).unwrap_err();
        assert!(error.to_string().contains(why), "{error}");
    }
}

#[test]
fn a_write_the_daemon_may_have_seen_keeps_its_pending_entry_and_a_certain_refusal_clears_it() {
    let home = TempHome::new("fx-pending");
    let file = home.write("ink.html", "<html>ink</html>");
    let ink_save = || save_args(&["speed=7"], Some("agent-1"));
    // An error the transport raised mid-request, and a request that got no answer: either way
    // the daemon may have acted.
    for label in ["other", "no answer"] {
        home.write("agent-runs/agent-1.json", &record_with_ink_and_night());

        let api = FxApi::new(run_scenes()).route("GET", &ink_route(), ink_detail()).write_fails_with(move || unknown_outcome(label));
        preset_save(&api, &ink_save(), false).unwrap_err();
        assert_eq!(
            record_json(&home)["pending"],
            serde_json::json!([{ "op": "preset-save", "scene": "html:ink/Night" }]),
            "{label}: a save that may have landed stays pending"
        );

        home.write("agent-runs/agent-1.json", &record_with_ink_and_night());
        let api = FxApi::new(run_scenes()).route("GET", &ink_route(), ink_detail()).write_fails_with(move || unknown_outcome(label));
        preset_delete(&api, &preset_delete_args("Night", "agent-1", false), false).unwrap_err();
        let record = record_json(&home);
        assert_eq!(
            record["pending"],
            serde_json::json!([{ "op": "preset-delete", "scene": "html:ink/Night" }]),
            "{label}: a delete that may have landed stays pending"
        );
        assert_eq!(record["presets"].as_array().map(|p| p.len()), Some(1), "{label}: the preset is still listed");

        home.write("agent-runs/agent-1.json", &record_with_ink_and_night());
        let api = FxApi::new(run_scenes())
            .route("GET", &ink_source_route(), serde_json::json!({ "source": "s", "file_name": "ink.html" }))
            .route("GET", &ink_route(), ink_detail())
            .write_fails_with(move || unknown_outcome(label));
        effects_delete(&api, &effect_delete_args("agent-1", false, false), false).unwrap_err();
        assert_eq!(
            record_json(&home)["pending"],
            serde_json::json!([{ "op": "effect-delete", "scene": "html:ink" }]),
            "{label}: an effect delete that may have landed stays pending"
        );

        home.write("agent-runs/agent-1.json", &record_with_ink_and_night());
        let api = FxApi::new(run_scenes()).write_fails_with(move || unknown_outcome(label));
        effects_import(&api, &import_args(&file, false, Some("agent-1")), false).unwrap_err();
        assert_eq!(
            record_json(&home)["pending"],
            serde_json::json!([{ "op": "import", "scene": "ink.html" }]),
            "{label}: an import that may have landed stays pending"
        );
    }

    // A refusal the daemon made, certainly, leaves nothing pending, and the lists stay as they were.
    home.write("agent-runs/agent-1.json", &record_with_ink_and_night());
    let api = FxApi::new(run_scenes())
        .route("GET", &ink_route(), ink_detail())
        .refuse("POST", &ink_presets_route(), 409, "a preset of that name exists");
    let error = preset_save(&api, &ink_save(), false).unwrap_err();
    assert!(error.to_string().contains("409"), "{error}");
    assert!(record_json(&home).get("pending").is_none(), "a 409 is a certain refusal");

    home.write("agent-runs/agent-1.json", &record_with_ink_and_night());
    let api = FxApi::new(run_scenes())
        .route("GET", &ink_route(), ink_detail())
        .refuse("DELETE", &preset_route("html:ink", "Night"), 404, "no such preset");
    preset_delete(&api, &preset_delete_args("Night", "agent-1", false), false).unwrap_err();
    let record = record_json(&home);
    assert!(record.get("pending").is_none(), "{record}");
    assert_eq!(record["presets"].as_array().map(|p| p.len()), Some(1));

    home.write("agent-runs/agent-1.json", &record_with_ink_and_night());
    let api = FxApi::new(run_scenes())
        .route("POST", canvas_proto::api::routes::EFFECTS_IMPORT, serde_json::json!({ "effect": {}, "replaced": false }));
    let error = effects_import(&api, &import_args(&file, false, Some("agent-1")), false).unwrap_err();
    assert!(error.to_string().contains("named no effect"), "{error}");
    assert_eq!(
        record_json(&home)["pending"],
        serde_json::json!([{ "op": "import", "scene": "ink.html" }]),
        "an answer with no id leaves the import pending"
    );
}

#[test]
fn config_export_refuses_an_existing_file_and_writes_a_new_one() {
    let home = TempHome::new("config-export");
    let export = serde_json::json!({ "schema_version": 1, "settings": { "fps": 30 } });
    let api = FxApi::new(run_scenes()).route("GET", canvas_proto::api::routes::CONFIG_EXPORT, export.clone());
    let existing = home.write("export.json", "keep me");
    let refused = config_export(&api, &existing, false).unwrap_err();
    assert_eq!(refused.to_string(), format!("{existing} already exists; pick another file name"));
    assert_eq!(std::fs::read_to_string(&existing).unwrap(), "keep me", "an existing export is not overwritten");

    let fresh = home.path().join("fresh.json").to_string_lossy().into_owned();
    assert_eq!(text_of(config_export(&api, &fresh, false).unwrap()), format!("wrote {fresh}\n"));
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&fresh).unwrap()).unwrap(),
        export
    );
    let again = home.path().join("again.json").to_string_lossy().into_owned();
    let document = json_of(config_export(&api, &again, true).unwrap());
    assert_eq!(document["file"].as_str(), Some(again.as_str()));
    assert_eq!(document["bytes"].as_u64(), Some(serde_json::to_string_pretty(&export).unwrap().len() as u64));
}

#[test]
fn effects_source_prints_the_source_or_writes_it_to_a_new_file_only() {
    let home = TempHome::new("fx-source");
    let answer = serde_json::json!({ "source": "<html>ink</html>", "file_name": "ink.html" });
    let api = FxApi::new(run_scenes()).route("GET", &ink_source_route(), answer.clone());
    let print = SourceArgs { effect: INK.into(), out: None };
    assert_eq!(text_of(effects_source(&api, &print, false).unwrap()), "<html>ink</html>");
    assert_eq!(json_of(effects_source(&api, &print, true).unwrap()), answer);

    let out = home.path().join("copy.html").to_string_lossy().into_owned();
    let write = SourceArgs { effect: INK.into(), out: Some(out.clone()) };
    assert_eq!(
        text_of(effects_source(&api, &write, false).unwrap()),
        format!("wrote 16 bytes of html:ink to {out}\n")
    );
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "<html>ink</html>");
    let error = effects_source(&api, &write, false).unwrap_err();
    assert!(error.to_string().contains("already exists"), "an existing file is not written over: {error}");
    assert_eq!(std::fs::read_to_string(&out).unwrap(), "<html>ink</html>");
    let document = json_of(
        effects_source(&api, &SourceArgs { effect: INK.into(), out: Some(format!("{out}.2")) }, true).unwrap(),
    );
    assert_eq!((document["id"].as_str(), document["bytes"].as_u64()), (Some("html:ink"), Some(16)));

    // A stock effect the daemon has no source for: its refusal passes through.
    let api = FxApi::new(run_scenes()).refuse("GET", &ink_source_route(), 404, "waves has no source");
    let error = effects_source(&api, &print, false).unwrap_err();
    assert!(error.to_string().contains("404"), "{error}");
}

#[test]
fn preset_list_shows_the_built_in_presets_and_the_users_with_their_props() {
    let api = FxApi::new(run_scenes()).route("GET", &ink_route(), ink_detail());
    let args = PresetListArgs { effect: INK.into() };
    let text = text_of(preset_list(&api, &args, false).unwrap());
    let lines: Vec<Vec<&str>> = text.lines().map(|line| line.split_whitespace().collect()).collect();
    assert_eq!(lines, vec![vec!["built-in", "Calm", "speed=2"], vec!["yours", "Night", "speed=7"]], "{text}");
    let document = json_of(preset_list(&api, &args, true).unwrap());
    assert_eq!(document["effect"], "html:ink");
    assert_eq!(document["presets"], ink_detail()["schema"]["presets"]);
    assert_eq!(document["user_presets"], ink_detail()["user_presets"]);
    assert_eq!(preset_list_text(&serde_json::json!([]), &serde_json::json!([])), "no presets\n");
    assert!(api.writes().is_empty());
}

/// An image of the effect's frame 60 as bytes, drawn with these `--prop` arguments.
fn check_png(tag: &str, props: &[&str]) -> Result<Vec<u8>, String> {
    let file = TempFile::new(&format!("props-{tag}"), MOVING);
    let out = std::env::temp_dir().join(format!("canvas-rgb-check-{}-{tag}.png", std::process::id()));
    let args: Vec<String> = props.iter().map(|p| p.to_string()).collect();
    let result = check_effect_with(&file.path(), Some(&out.to_string_lossy()), &args);
    let bytes = std::fs::read(&out).unwrap_or_default();
    let _ = std::fs::remove_file(&out);
    result.map(|_| bytes)
}

#[test]
fn a_check_with_props_draws_with_them_and_refuses_a_bad_one_before_reading_the_file() {
    let plain = check_png("plain", &[]).expect("the effect loads");
    let green = check_png("green", &["tint=#00ff00"]).expect("the effect loads with a prop");
    assert!(!plain.is_empty() && !green.is_empty(), "both drew a picture");
    assert_ne!(plain, green, "tint=#00ff00 changes the picture: the prop reached the effect");
    assert_eq!(plain, check_png("plain2", &[]).expect("loads"), "the same props draw the same picture");

    let unknown = check_png("unknown", &["bogus=1"]).unwrap_err();
    assert_eq!(unknown, "bogus is not a property of this effect");
    let range = check_png("range", &["speed=500"]).unwrap_err();
    assert!(range.contains("--prop speed"), "{range}");
    let twice = check_png("twice", &["speed=1", "speed=2"]).unwrap_err();
    assert!(twice.contains("--prop speed is given twice"), "{twice}");

    // The pairs are checked before the file is read: the error is not about the file.
    let error = check_effect_with("/no/such/file.html", None, &["speed".to_string()]).unwrap_err();
    assert!(error.contains("is not a key=value pair"), "{error}");
    let error = check_effect_with("/no/such/file.html", None, &[]).unwrap_err();
    assert!(error.contains("could not read"), "{error}");
}

#[test]
fn under_json_every_failure_of_an_effects_command_is_one_document() {
    let other = CliError::Other("html:ink was not made by run agent-1; nothing changed".into());
    let commands = [
        (Command::Effects(EffectsCommand::Delete(effect_delete_args("agent-1", false, false))), Some("agent-1")),
        (
            Command::Effects(EffectsCommand::Preset(PresetCommand::Delete(preset_delete_args("N", "agent-2", false)))),
            Some("agent-2"),
        ),
        (Command::Effects(EffectsCommand::Preset(PresetCommand::Save(save_args(&[], Some("agent-3"))))), Some("agent-3")),
        (Command::Effects(EffectsCommand::Preset(PresetCommand::Save(save_args(&[], None)))), None),
        (Command::Effects(EffectsCommand::Import(import_args("a.html", false, Some("agent-4")))), Some("agent-4")),
        (Command::Effects(EffectsCommand::Import(import_args("a.html", false, None))), None),
        (Command::Effects(EffectsCommand::Preset(PresetCommand::List(PresetListArgs { effect: INK.into() }))), None),
        (Command::Effects(EffectsCommand::Source(SourceArgs { effect: INK.into(), out: None })), None),
        (
            Command::Effects(EffectsCommand::Check(CheckArgs {
                file: "a.html".into(),
                png: None,
                preview: None,
                props: vec![],
                strict: false,
            })),
            None,
        ),
    ];
    for (command, run) in &commands {
        assert_eq!(
            failure_document(command, &other),
            Some(serde_json::json!({ "saved": false, "run": run, "error": other.to_string() })),
            "{command:?}"
        );
    }
    // A daemon refusal reads the same way: one document, the status in its text.
    let refused = CliError::Api { status: 409, message: "a preset of that name exists".into(), body: None };
    let document = failure_document(&commands[2].0, &refused).unwrap();
    assert_eq!(document["error"], refused.to_string());
    assert_eq!(refused.exit_code(), 1);
    // Commands outside this set keep their own output.
    assert_eq!(failure_document(&Command::Effects(EffectsCommand::List), &other), None);
}

/// The text of a stale save names what changed: by id, by name when it has no id (a fan profile),
/// and as "it" when it has neither (the settings).
#[test]
fn a_stale_save_says_what_is_there_now() {
    let said = |body: serde_json::Value| api_error_text(409, "changed", &Some(body));
    for (current, end) in [
        (serde_json::json!({ "id": "stack:Night", "rev": 4 }), " (stack:Night is at rev 4 now)"),
        (serde_json::json!({ "name": "Quiet", "rev": 7, "headers": {} }), " (Quiet is at rev 7 now)"),
        (serde_json::json!({ "rev": 9, "fps": 60 }), " (it is at rev 9 now)"),
        (serde_json::Value::Null, " (it was removed in another window)"),
    ] {
        let text = said(serde_json::json!({ "error": "stale", "message": "changed", "current": current }));
        assert_eq!(text, format!("the API returned 409: changed{end}"));
    }
    // No `current` in the answer: nothing is known, so nothing is added.
    let text = said(serde_json::json!({ "error": "stale", "message": "changed" }));
    assert_eq!(text, "the API returned 409: changed");
}

/// The API token never goes through a proxy (#855). ureq reads the proxy from the environment, so
/// the test runs itself again in a process that has one set.
#[test]
fn the_client_ignores_the_environments_proxy() {
    const CHILD: &str = "CANVAS_RGB_TEST_PROXY_CHILD";
    if std::env::var_os(CHILD).is_some() {
        assert!(ureq::Agent::new_with_defaults().config().proxy().is_some(), "the environment's proxy is read");
        assert!(bounded_agent().config().proxy().is_none());
        return;
    }
    // token: the test's own, this test program runs itself again.
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["cli::tests::the_client_ignores_the_environments_proxy", "--exact", "--nocapture"])
        .env(CHILD, "1")
        .env("HTTP_PROXY", "http://127.0.0.1:1")
        .env("ALL_PROXY", "http://127.0.0.1:1")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&child.stdout).into_owned() + &String::from_utf8_lossy(&child.stderr);
    assert!(child.status.success() && said.contains("1 passed"), "{said}");
}

/// #862: the import says what became of the fans, and a daemon that says nothing about them (0.23.0
/// and older) gets no line made up for it.
#[test]
fn a_config_import_says_whether_the_fan_profiles_were_restored() {
    let file = std::env::temp_dir().join(format!("canvas-rgb-import-fans-{}.json", std::process::id()));
    std::fs::write(&file, "{}").unwrap();
    let name = file.to_string_lossy().into_owned();
    let said = |answer: serde_json::Value| match config::config_import(&OpsApi::answering(answer), &name, false) {
        Ok(Output::Text(text)) => text,
        other => panic!("expected text, got {other:?}"),
    };
    let restored = said(serde_json::json!({ "ok": true, "fans": { "restored": true } }));
    let kept = said(serde_json::json!({ "ok": true, "fans": { "restored": false, "reason": "the service is down" } }));
    let old = said(serde_json::json!({ "ok": true }));
    std::fs::remove_file(&file).unwrap();
    assert_eq!(restored, format!("imported {name}\nthe fan profiles were restored\n"));
    assert_eq!(kept, format!("imported {name}\nthe fan profiles were not restored: the service is down\n"));
    assert_eq!(old, format!("imported {name}\n"));
}

/// #794: a failing write under `--json` keeps `error` the sentence alone. The raw error is in
/// `details`, and on a line of its own on stderr.
#[test]
fn a_failing_write_keeps_the_sentence_and_the_raw_error_apart() {
    let api = |body: serde_json::Value| CliError::Api { status: 500, message: "Couldn't save.".into(), body: Some(body) };
    let command = Command::Scenes(ScenesCommand::Delete(DeleteArgs { scene: "s".into(), run: "r".into(), force: false, dry_run: false }));
    let failed = api(serde_json::json!({ "error": "internal", "message": "Couldn't save.", "details": "os error 5" }));
    let document = failure_document(&command, &failed).unwrap();
    assert_eq!(document["error"], "the API returned 500: Couldn't save.");
    assert_eq!(document["details"], "os error 5");
    assert_eq!(failed.stderr_text(), "error: the API returned 500: Couldn't save.\ndetails: os error 5");
    let plain = api(serde_json::json!({ "error": "internal", "message": "Couldn't save." }));
    assert!(failure_document(&command, &plain).unwrap().get("details").is_none());
    assert_eq!(plain.stderr_text(), "error: the API returned 500: Couldn't save.");
}

#[test]
fn effects_check_failure_document_returns_its_report_when_built() {
    let command = Command::Effects(EffectsCommand::Check(CheckArgs {
        file: "flat.html".into(),
        png: None,
        preview: None,
        props: vec![],
        strict: false,
    }));
    let report = serde_json::json!({ "name": "Flat", "problems": ["the picture is one flat color"] });
    let refused = CliError::Refused {
        message: "the effect is likely broken".into(),
        body: report.clone(),
    };
    assert_eq!(failure_document(&command, &refused), Some(report));
    assert_eq!(refused.exit_code(), 1);
    // A failure before the report exists keeps the usual error envelope.
    let early = CliError::Other("no such file".into());
    assert_eq!(
        failure_document(&command, &early),
        Some(serde_json::json!({ "saved": false, "run": null, "error": "no such file" }))
    );
}

#[test]
fn a_saved_without_record_error_reports_saved_true_in_failure_document() {
    let error = CliError::SavedWithoutRecord("saved, but its run record could not be written".into());
    assert_eq!(error.exit_code(), 1);
    assert_eq!(error.json_body(), None);
    let command = Command::Effects(EffectsCommand::Import(import_args("a.html", false, Some("r1"))));
    assert_eq!(
        failure_document(&command, &error),
        Some(serde_json::json!({
            "saved": true,
            "run": "r1",
            "error": "saved, but its run record could not be written",
        }))
    );
}

#[test]
fn config_export_prints_json_when_asked() {
    let file = std::env::temp_dir().join(format!("canvas-rgb-export-json-{}.json", std::process::id()));
    let name = file.to_string_lossy().into_owned();
    let payload = serde_json::json!({ "app_version": "0.24.0" });
    let expected_bytes = serde_json::to_string_pretty(&payload).unwrap().len();
    let api = OpsApi::answering(payload);
    assert_eq!(
        config::config_export(&api, &name, true).unwrap(),
        Output::Json(serde_json::json!({ "file": name, "bytes": expected_bytes }))
    );
    std::fs::remove_file(&file).unwrap();
    assert_eq!(
        config::config_export(&api, &name, false).unwrap(),
        Output::Text(format!("wrote {name}\n"))
    );
    let _ = std::fs::remove_file(&file);
}

/// #1136: two scripts, so a position counted from the script's start is far from the file's.
/// The throw is on line 9 of the file and line 3 of the second script.
const SECOND_SCRIPT_THROWS: &str = r##"<head><title>Two</title></head>
<body><canvas id="c" width="320" height="200"></canvas></body>
<script>
  var ctx = document.getElementById("c").getContext("2d");
</script>
<p></p>
<script>
  function draw() {
    ctx.roundRect(0, 0, 4, 4);
  }
  requestAnimationFrame(draw);
</script>"##;

#[test]
fn a_frame_error_names_its_line_in_the_file() {
    let report = check_source(SECOND_SCRIPT_THROWS, None).expect("the source loads");
    assert!(report.errors[0].starts_with("line 9, col "), "{:?}", report.errors);
    let first = &report.diagnostics[0];
    assert_eq!((first.line, first.kind), (Some(9), "missing_api"));
}

#[test]
fn a_load_error_names_its_line_in_the_file() {
    let throws = "<head><title>T</title></head>\n<body><canvas id=\"c\"></canvas></body>\n<script>\n  var a = 1;\n  missing();\n</script>";
    let error = check_source(throws, None).expect_err("it does not load");
    assert!(error.starts_with("line 5, col ") && error.contains("missing"), "{error}");

    let syntax = "<title>S</title>\r\n\r\n<script>var a = 1;\r\nvar b = ;\r\n</script>";
    let error = check_source(syntax, None).expect_err("it does not load");
    assert!(error.starts_with("line 4, col ") && error.contains("SyntaxError"), "{error}");

    // On the tag's own line the column counts from the start of the line, not of the script.
    let inline = "<title>I</title>\n<script>missing();</script>";
    let error = check_source(inline, None).expect_err("it does not load");
    assert!(error.starts_with("line 2, col 9: "), "{error}");
}

/// The function that throws is in the first script and the frame that calls it in the second:
/// the line is the thrower's.
#[test]
fn an_error_from_an_earlier_script_s_function_names_that_script_s_line() {
    let source = "<title>X</title>\n<script>\nfunction boom() {\n  throw new Error('boom');\n}\n</script>\n<script>\nboom();\n</script>";
    let error = check_source(source, None).expect_err("it does not load");
    assert!(error.starts_with("line 4, col "), "{error}");
}

#[test]
fn an_ignored_part_and_an_oversized_canvas_name_their_lines() {
    let ignored = MOVING.replace("default=\"#ffcc00\"", "default=\"none\"");
    let file = TempFile::new("ignored-line", &ignored);
    let tile = check_tile(&file.path(), None).expect("the effect loads");
    assert!(tile.problems.iter().any(|p| p.starts_with("line 3: the <meta property=\"tint\">")), "{:?}", tile.problems);

    let huge = "<title>H</title>\n\n<canvas width=\"9000\" height=\"10\"></canvas>\n<script></script>";
    let error = check_source(huge, None).expect_err("it does not load");
    assert!(error.starts_with("line 3: parse:"), "{error}");
}

/// #1137: `effects import --name ... --run ...` records the fingerprint of the source the daemon
/// actually saved (with the rewritten title), so the run can delete and replace its own effect,
/// while a file edited by someone else afterwards is still refused.
#[test]
fn an_import_with_a_name_and_run_records_the_saved_fingerprint() {
    let home = TempHome::new("fx-name-run");
    let original = "<title>Ink Drop</title><script>var a = 1;</script>";
    let saved = "<title>My Ink</title><script>var a = 1;</script>";
    let tampered = "<title>My Ink</title><script>var a = 2;</script>";
    let file = home.write("ink-drop.html", original);
    let my_ink_id = "html:my-ink";
    let my_ink_route = effect_route(canvas_proto::api::routes::EFFECT, my_ink_id);
    let my_ink_source_route = effect_route(canvas_proto::api::routes::EFFECT_SOURCE, my_ink_id);
    let listed = serde_json::json!({ "effects": [{ "id": my_ink_id, "name": "My Ink" }], "active": null, "failed": [] });
    let mut detail = ink_detail();
    detail["schema"]["id"] = serde_json::json!(my_ink_id);
    detail["schema"]["name"] = serde_json::json!("My Ink");
    detail["user_presets"] = serde_json::json!([]);
    detail["props"] = serde_json::json!({
        "speed": { "type": "number", "value": 5.0 },
        "tint": { "type": "color", "value": "#112233" }
    });

    let api = FxApi::new(run_scenes())
        .route(
            "POST",
            canvas_proto::api::routes::EFFECTS_IMPORT,
            serde_json::json!({ "effect": { "id": my_ink_id, "name": "My Ink" }, "replaced": false }),
        )
        .route(
            "GET",
            &my_ink_source_route,
            serde_json::json!({ "source": saved, "file_name": "my-ink.html" }),
        );
    let args = ImportArgs {
        file: file.clone(),
        replace: false,
        name: Some("My Ink".into()),
        run: Some("agent-1".into()),
    };
    effects_import(&api, &args, false).unwrap();

    assert_eq!(
        record_json(&home)["effects"],
        serde_json::json!([{ "id": my_ink_id, "fingerprint": crate::agent_run::fingerprint_text(saved) }]),
        "must fingerprint what the daemon saved, not the original input"
    );

    // The run can delete its own imported effect.
    let del_api = FxApi::new(run_scenes())
        .route(
            "GET",
            &my_ink_source_route,
            serde_json::json!({ "source": saved, "file_name": "my-ink.html" }),
        )
        .route("GET", &my_ink_route, detail.clone())
        .route("DELETE", &my_ink_route, serde_json::json!({ "ok": true, "id": my_ink_id, "presets_removed": 0 }));
    let del_args = EffectDeleteArgs { effect: my_ink_id.into(), keep_presets: false, force: false, run: "agent-1".into(), dry_run: false };
    assert_eq!(text_of(effects_delete(&del_api, &del_args, false).unwrap()), "deleted html:my-ink\n");

    // Re-import with --name, then replace it by its saved file name under the same run.
    effects_import(&api, &args, false).unwrap();
    let replacement = home.write("my-ink.html", "<title>My Ink</title><script>var a = 9;</script>");
    let rep_api = FxApi::new(run_scenes())
        .route("GET", canvas_proto::api::routes::EFFECTS, listed.clone())
        .route(
            "GET",
            &my_ink_source_route,
            serde_json::json!({ "source": saved, "file_name": "my-ink.html" }),
        )
        .route(
            "POST",
            canvas_proto::api::routes::EFFECTS_IMPORT,
            serde_json::json!({ "effect": { "id": my_ink_id, "name": "My Ink" }, "replaced": true }),
        );
    effects_import(&rep_api, &import_args(&replacement, true, Some("agent-1")), false).unwrap();

    // If someone else edits the file afterwards, both delete and replace are refused.
    home.write("agent-runs/agent-1.json", &run_record_with(serde_json::json!({
        "effects": [{ "id": my_ink_id, "fingerprint": crate::agent_run::fingerprint_text(saved) }]
    })));
    let tampered_api = FxApi::new(run_scenes())
        .route("GET", canvas_proto::api::routes::EFFECTS, listed)
        .route(
            "GET",
            &my_ink_source_route,
            serde_json::json!({ "source": tampered, "file_name": "my-ink.html" }),
        )
        .route("GET", &my_ink_route, detail)
        .route("DELETE", &my_ink_route, serde_json::json!({ "ok": true, "id": my_ink_id, "presets_removed": 0 }))
        .route(
            "POST",
            canvas_proto::api::routes::EFFECTS_IMPORT,
            serde_json::json!({ "effect": { "id": my_ink_id, "name": "My Ink" }, "replaced": true }),
        );
    let del_err = effects_delete(&tampered_api, &del_args, false).unwrap_err();
    assert!(del_err.to_string().contains("changed since run agent-1 saved it"), "{del_err}");
    let rep_err = effects_import(&tampered_api, &import_args(&replacement, true, Some("agent-1")), false).unwrap_err();
    assert!(rep_err.to_string().contains("changed since run agent-1 saved it"), "{rep_err}");
    assert!(tampered_api.writes().is_empty());
}
