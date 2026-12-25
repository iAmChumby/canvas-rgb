//! `canvas-rgbd.exe`: the canvas-rgb daemon.
//!
//! It runs as the logged-on user, non-elevated, at logon. It owns the API on 127.0.0.1:9430, the
//! render engine, the OpenRGB client (and in milestone 1 the OpenRGB server itself),
//! the screen and audio capture, the storage, the logs, the first run, the sleep
//! handling, the SignalRGB conflict check and the pipe client to the service.

// A release build is a windows-subsystem program: whoever starts it (the service, a shell, Explorer,
// an old Run key), Windows gives it no console window (#6). Closing a console used to end the daemon.
// With no console, stdout and stderr have no handle and Rust's `eprintln!` skips silently, so a
// message that matters goes to the log file, never only to stderr. Debug builds keep the console
// for `cargo run` and the tests.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use canvas_daemon::exit_log::StopReason;
use canvas_daemon::state::App;
use canvas_proto::api::LinkState;
use canvas_proto::traits::EngineSettings;
use std::sync::atomic::Ordering;
use std::sync::Arc;

fn main() -> std::process::ExitCode {
    // The daemon never runs elevated. This comes before the log: the logger creates and prunes
    // files in a user-writable folder, and an elevated process must not touch one. A refused
    // start is reported on stderr (a console-started admin run has one; the release build has none,
    // and the tray's own dialog tells the person).
    if let Err(e) = canvas_daemon::elevated::ElevatedError::check() {
        eprintln!("error: {e}");
        return std::process::ExitCode::from(1);
    }

    // Fakes mode (#199, debug builds only). Parsed and validated before the
    // log, the token and every other touchpoint: a release build rejects the
    // flag, and a fakes run with the real data folder refuses to start.
    let args: Vec<String> = std::env::args().collect();
    let fakes = match canvas_daemon::fakes::parse_fakes_mode(&args) {
        Ok(fakes) => fakes,
        Err(e) => {
            eprintln!("error: {e}");
            return std::process::ExitCode::from(1);
        }
    };
    if fakes {
        if let Err(e) = canvas_daemon::fakes::validate_process_home() {
            eprintln!("error: {e}");
            return std::process::ExitCode::from(1);
        }
        if let Err(e) = canvas_daemon::fakes::validate_test_port(canvas_proto::consts::debug_test_port()) {
            eprintln!("error: {e}");
            return std::process::ExitCode::from(1);
        }
    }

    // The logs go to a rolling daily file (G8). They start before anything else can fail, so
    // every later refused start leaves a line (#19).
    if let Err(e) = canvas_daemon::logging::init("canvas-rgbd") {
        eprintln!("warning: could not open the log file: {e}");
    }
    canvas_daemon::exit_log::install_panic_hook();

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            eprintln!("error: could not start the tokio runtime: {e}");
            return finish(Exit::new(1, format!("could not start the tokio runtime: {e}")));
        }
    };

    let exit = runtime.block_on(daemon_main(fakes));
    // A task still blocked must not hold the daemon up (G3): the runtime gets a short
    // grace, then it is dropped without waiting for blocked workers.
    runtime.shutdown_timeout(RUNTIME_GRACE);
    finish(exit)
}

/// Why `main` is ending the process and with which code. Every path out of `main` builds one,
/// and [`finish`] writes it to the log (#19).
struct Exit {
    code: i32,
    reason: String,
}

impl Exit {
    fn new(code: i32, reason: impl Into<String>) -> Self {
        Self { code, reason: reason.into() }
    }
}

/// Logs the exit, flushes the log file, and ends the process.
fn finish(exit: Exit) -> std::process::ExitCode {
    canvas_daemon::exit_log::log_exit(&exit.reason, exit.code);
    canvas_daemon::logging::close();
    std::process::exit(exit.code)
}

/// The quit path's bounds (G3). The whole path ends well inside `QUIT_DEADLINE`.
const QUIT_DEADLINE: std::time::Duration = std::time::Duration::from_secs(2);
const ON_QUIT_LIMIT: std::time::Duration = std::time::Duration::from_millis(500);
/// The chain setup's restore at quit: a resize, a re-read of the list and the scene back. A
/// restore cut off by this bound leaves `chain-restore.json` on disk, and the next start replays
/// it; the bound is what leaves the whole quit inside [`QUIT_DEADLINE`].
const SETUP_RESTORE_LIMIT: std::time::Duration = std::time::Duration::from_millis(400);
const BLACK_GRACE: std::time::Duration = std::time::Duration::from_millis(250);
const SERVICE_NOTICE_LIMIT: std::time::Duration = std::time::Duration::from_millis(300);
const ENGINE_STOP_LIMIT: std::time::Duration = std::time::Duration::from_millis(500);
const RUNTIME_GRACE: std::time::Duration = std::time::Duration::from_millis(200);
/// The daemon's main loop. Returns the process exit code.
///
/// `fakes` is the debug-only fakes mode (#199): every real touchpoint is
/// gated on it (see `canvas_daemon::fakes`); the non-fakes path is unchanged.
async fn daemon_main(fakes: bool) -> Exit {
    // A snapshot before anything is changed (G10).
    if let Err(e) = canvas_daemon::storage::snapshot(&canvas_daemon::paths::home(), "startup") {
        tracing::warn!(error = %e, "could not take the startup snapshot");
    }

    // The API token.
    let token = match canvas_daemon::token::load_or_create(&canvas_daemon::paths::token_file()) {
        Ok(token) => token,
        Err(e) => {
            tracing::error!(error = %e, "could not load the API token");
            return Exit::new(1, format!("could not load the API token: {e}; exiting"));
        }
    };

    let mut store = canvas_daemon::storage::Store::load();

    // Poison is not a built-in any more: it is a user HTML effect in
    // `%APPDATA%\canvas-rgb\effects\`. The saved ids in `effects.json` move to it, once, so the
    // saved setup comes back exactly as it was. (The saved layouts are not written: the scene
    // migration reads them, and their own `poison` ids are renamed in memory there.)
    if canvas_daemon::migration::migrate_effects(&mut store.effects) {
        tracing::info!("the saved effect ids were migrated: the old effect moved to its user file");
        if let Err(e) = store.save_effects() {
            tracing::warn!(error = %e, "could not save the migrated effects");
        }
    }

    let settings = store.config.settings.clone();

    // The engine.
    let engine = canvas_core::spawn(EngineSettings {
        fps: settings.fps,
        power: settings.power,
        brightness: settings.brightness,
        warmth: settings.warmth,
    });
    engine.set_white_balance(canvas_daemon::api::devices::white_balance_map(&store.config));

    // The controller's vendor channel, shared by the peripheral adapter (which opens it and reads
    // the settings) and, later, the ring adapter (which writes stills through it). Its idle clock
    // is the one the peripheral reads wait on, so the two wait for the same quiet (#376).
    let pad_handle = canvas_adapters::eightbitdo_ultimate2::VendorHandle::new();
    pad_handle.set_idle_source(std::sync::Arc::new(canvas_daemon::peripherals::windows_idle_for));

    // The OpenRGB adapter, on the fixed port, with the native adapters beside it (#952: the
    // port is not a setting). In fakes mode it talks to the fake OpenRGB server on the fake
    // port, and the composite's keyboard is disabled: no HID is ever touched.
    let openrgb_adapter = canvas_adapters::openrgb::OpenRgbAdapter::new(
        canvas_proto::consts::OPENRGB_HOST,
        canvas_daemon::fakes::openrgb_port(fakes),
    );
    let adapter = if fakes {
        canvas_daemon::composite::CompositeAdapter::openrgb_only(openrgb_adapter)
    } else {
        // The controller's rings take stills through the pad adapter's shared vendor channel. They
        // send nothing until the pad's access has reads and writes on and the person is away.
        let ring_store =
            canvas_adapters::royuan::FileStillStore::new(canvas_daemon::paths::ring_stills_file());
        canvas_daemon::composite::CompositeAdapter::new(openrgb_adapter).with_rings(
            canvas_adapters::eightbitdo_ultimate2::ring::RingLightAdapter::new(
                pad_handle.clone(),
                Box::new(ring_store),
            ),
        )
    };

    // The numeric display (the CHIONE pump head). It only enumerates until a display has a saved
    // config, so starting it opens nothing on a PC without one. Fakes mode has no display.
    let use_real_display = canvas_daemon::fakes::real_display_enabled(fakes);

    // The peripherals: the mouse and the controller. They are enumerated, never opened, until
    // the owner says so in `peripherals.json` (see `canvas_daemon::peripherals`). Fakes mode
    // wires in one fake of each (#243), shaped by the real adapters, so the Peripherals view has
    // something to show and drive without opening HID.
    let peripherals: Vec<Box<dyn canvas_daemon::peripherals::Peripheral>> =
        if canvas_daemon::fakes::real_peripherals_enabled(fakes) {
            vec![
                Box::new(canvas_adapters::attack_shark_x6::AttackSharkX6::new()),
                Box::new(canvas_adapters::eightbitdo_ultimate2::EightBitDoUltimate2::with_handle(
                    pad_handle.clone(),
                )),
            ]
        } else {
            canvas_daemon::fakes::fake_peripherals()
        };

    let (quit_tx, mut quit_rx) = tokio::sync::mpsc::unbounded_channel::<()>();

    // The frame writers write to OpenRGB through the adapter's own link, so a discovery that is
    // waiting on a reply does not hold the lights back (#233). The app takes the lane from the
    // adapter it is given.
    let mut app_inner = if use_real_display {
        App::with_displays(
            store,
            engine.clone(),
            Box::new(adapter),
            token,
            canvas_daemon::version(),
            quit_tx,
            Box::new(canvas_adapters::chione::ChioneDisplay::new()),
        )
        .with_peripherals(peripherals)
    } else {
        App::with_displays(
            store,
            engine.clone(),
            Box::new(adapter),
            token,
            canvas_daemon::version(),
            quit_tx,
            // Only fakes mode reaches this branch (the real display is used otherwise): an
            // in-memory display, so the Displays view has one to show (#200).
            Box::new(canvas_daemon::fakes::FakeNumericDisplay::default()),
        )
        .with_peripherals(peripherals)
    };
    if fakes {
        // In-process fake service pipe and a capture that never starts: the
        // real pipe, screen and audio are never touched.
        app_inner.pipe = Arc::new(canvas_daemon::fakes::FakePipeLink::default());
        // N7: the swap discards the persisted pick `App::with_displays`
        // applied, so re-apply it to the disabled inputs after the swap.
        let persisted_pick = app_inner.inputs.requested();
        app_inner.inputs = Arc::new(canvas_daemon::capture::DaemonInputs::disabled());
        app_inner.inputs.set_requested(persisted_pick);
        app_inner.fakes = true;
    }
    let app = Arc::new(app_inner);
    if fakes {
        *app.fans.write().await = Some(canvas_daemon::fakes::fake_fans_status());
        tracing::info!(
            api_port = canvas_proto::consts::api_port(),
            openrgb_port = canvas_daemon::fakes::fake_openrgb_port(),
            "fakes mode: talking only to fakes (no service pipe, no real OpenRGB, no HID, no capture)"
        );
    }

    // The capture reaches both engines: the lights' engine and the stack preview engine
    // read the screen and the audio through it. Without this the effects that need them
    // render black, because the capture threads ran but fed nobody (#1). It is done
    // before the saved effect is restored, so that effect reads the capture from its
    // first frame.
    app.set_input_source(Some(app.capture_source()));

    // #577: decide the mode from the service's first Hello before anything is restored or
    // played. The first-beat grace covers this wait, and a service that cannot answer gives
    // Normal - detection that cannot prove a crash must not turn the lights safe.
    let mode = canvas_daemon::pipe_client::read_start_decision(&app).await;
    let safe = mode == canvas_proto::api::SafeStartMode::Safe;

    // The peripherals the owner allowed are opened; the others stay closed. In fakes mode this
    // applies to the in-memory fakes, so a saved access is honoured there too (#243).
    // Safe start skips these: no saved file is read and no background read is started.
    if !safe {
        canvas_daemon::peripherals::apply_saved(&app).await;
        // The values a device has are read only while the person is away (#127): a view open never
        // triggers a read, so the refresh runs here in the background, gated on Windows' last-input
        // time. In fakes mode it reads the in-memory fakes.
        canvas_daemon::peripherals::start_idle_refresh(app.clone());
    }

    // The zone sizes from disk.
    {
        let zones = load_zone_sizes();
        let mut guard = app.zones.write().await;
        *guard = zones;
    }

    tracing::info!(version = %canvas_daemon::version(), "canvas-rgbd is starting");

    // Safe start runs no user HTML effect, no stack and no saved scene. Every apply, the first
    // device list's included, puts the in-memory Breathing scene on the lights instead.
    if !safe {
        // The user HTML effects are listed before the API answers; the watcher keeps them current.
        app.user_effects.rescan(&app.effects_dir);
        // The stacks are read again now the effects folder is known: a stack's name may not be a
        // user effect's name, and a layer may name one (D95.1.4).
        app.stacks.reload(&app.user_effects);

        // The active scene runs again, so a restart does not leave the lights black until
        // something plays an effect. Its groups' effects are built here; a group whose effect
        // is missing (a deleted HTML file) is dark and named in the log. The device list that
        // arrives next applies the scene to the real devices.
        canvas_daemon::scenes::restore_active(&app).await;
    }

    // The background tasks. Fakes mode gates off every task that touches a
    // real touchpoint (see `canvas_daemon::fakes`); the OpenRGB supervisor
    // still runs, but only against the fake server on the fake port.
    spawn_openrgb_supervisor(app.clone(), fakes);
    if canvas_daemon::fakes::real_pipe_enabled(fakes) {
        spawn_pipe_client(app.clone());
        spawn_fan_poller(app.clone());
    }
    if !safe && canvas_daemon::fakes::real_display_enabled(fakes) {
        spawn_display_task(app.clone());
    }
    if canvas_daemon::fakes::real_conflict_check_enabled(fakes) {
        spawn_conflict_check(app.clone());
    }
    if canvas_daemon::fakes::real_power_watcher_enabled(fakes) {
        spawn_power_watcher(app.clone());
    }
    if !safe && canvas_daemon::fakes::real_first_run_enabled(fakes) {
        spawn_first_run(app.clone());
    }
    if !safe {
        spawn_user_effects_watch(app.clone());
    }
    canvas_daemon::draft::spawn_sweeper(app.clone());
    canvas_daemon::api::audio::spawn_sweeper(app.clone());
    // The engine's numbers are kept fresh by the daemon's own threads, so a route never
    // waits for the render thread on a runtime worker (#241). The guard keeps them
    // running for as long as the daemon runs.
    let _engine_watch = canvas_daemon::state::watch_engine(app.clone());

    // The API. The port is fixed (#952): `api_port()` is the fixed port, or the debug test
    // port a test or fake-daemon run asked for through `CANVAS_RGB_TEST_API_PORT`.
    let api_port = canvas_proto::consts::api_port();
    let router = canvas_daemon::api::router(app.clone());
    let address = format!("{}:{}", canvas_proto::consts::API_HOST, api_port);
    let listener = match tokio::net::TcpListener::bind(&address).await {
        Ok(listener) => listener,
        Err(e) => {
            let holders = port_holders(api_port);
            tracing::error!(error = %e, address = %address, holders = %holders, "could not bind the API; exiting");
            return Exit::new(1, format!("could not bind the API on {address} ({e}); {holders}; exiting"));
        }
    };
    tracing::info!(address = %address, "the API is listening");

    let server = tokio::spawn(async move {
        canvas_daemon::api::serve::serve(listener, router).await;
    });

    // Wait for the quit signal: Ctrl+C, console close/logoff/shutdown, or the API's quit route.
    let reason = tokio::select! {
        reason = console_stop() => reason,
        Some(()) = quit_rx.recv() => StopReason::Api,
    };
    canvas_daemon::exit_log::log_stop_requested(reason);

    // The process ends within QUIT_DEADLINE of this point, whatever is still running: the
    // watchdog reserves `logging::FLUSH_LIMIT` of it for the final log flush.
    arm_exit_watchdog(QUIT_DEADLINE);

    quit_sequence(&app, fakes).await;
    server.abort();

    tracing::info!("canvas-rgbd has stopped");
    Exit::new(0, format!("stopped: {}", reason.describe()))
}


/// Who holds `port`, for the line logged when the API cannot bind it: "the port 9430 is held by
/// pid 4242 (canvas-rgbd.exe)", or why that could not be found out.
fn port_holders(port: u16) -> String {
    match canvas_daemon::peer::listener_pids(port) {
        Some(pids) if pids.is_empty() => format!("port {port} has no listener now (it was taken and released)"),
        Some(pids) => {
            let named: Vec<String> = pids
                .iter()
                .map(|pid| match canvas_daemon::peer::image_name(*pid) {
                    Some(image) => format!("pid {pid} ({image})"),
                    None => format!("pid {pid}"),
                })
                .collect();
            format!("port {port} is held by {}", named.join(", "))
        }
        None => format!("could not read who listens on port {port}"),
    }
}

/// The quit path (G3), in order. Each step has a bound, so no step holds the daemon up.
async fn quit_sequence(app: &Arc<App>, fakes: bool) {
    app.shutting_down.store(1, Ordering::SeqCst);
    // The service log has the moment it ended OpenRGB; this is the moment frames last went out (#81).
    app.last_frame.log("the daemon was told to stop");

    // 1. A chain setup holds a header raised: its earlier length goes back before anything is
    //    written to the lights (#338). The same restore a cancel runs; a restore the device
    //    refuses keeps the record, and the next start replays it.
    // Only for an open setup: a quit with none must not spend the deadline on a scene apply.
    let restore = async {
        if app.identify.setup_session().is_some() {
            canvas_daemon::api::chains::finish_setup(app).await.map(|_| ())
        } else {
            Ok(())
        }
    };
    match tokio::time::timeout(SETUP_RESTORE_LIMIT, restore).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => tracing::warn!(
            error = %e.message,
            "the chain setup's restore failed at quit; the restore record stays for the next start"
        ),
        Err(_) => tracing::warn!(
            "the chain setup's restore did not finish in time; the restore record stays for the next start"
        ),
    }

    // 2. `on_quit`: black, or the last frame left in place.
    if tokio::time::timeout(ON_QUIT_LIMIT, write_on_quit(app)).await.is_err() {
        tracing::warn!("the on-quit write did not finish in time");
    }

    // 3. Tell the service, if it is up. Fakes mode never opens the real pipe,
    // not even to say goodbye.
    if canvas_daemon::fakes::real_pipe_enabled(fakes) {
        let notice = canvas_daemon::pipe_client::notify_quitting(app);
        if tokio::time::timeout(SERVICE_NOTICE_LIMIT, notice).await.is_err() {
            tracing::warn!("the service was not told about the quit in time");
        }
    }

    // 4. Stop the render loop. Its thread is joined on a blocking thread, so a stuck
    // join cannot hold the daemon.
    let engine = app.engine.clone();
    let stop = tokio::task::spawn_blocking(move || engine.shutdown());
    if tokio::time::timeout(ENGINE_STOP_LIMIT, stop).await.is_err() {
        tracing::warn!("the render loop did not stop in time");
    }
    // The black frame of step 2 counts: this is the last frame the daemon sent before it ended (#81).
    app.last_frame.log("the daemon finished its quit sequence");

    // 5. The OpenRGB server the daemon started.
    kill_openrgb_server(app);
}

/// `on_quit`: black, or the last frame left in place. Black is queued to the device
/// tasks, which write it on their own; the grace gives them time to take it before the
/// process ends.
async fn write_on_quit(app: &Arc<App>) {
    let on_quit = app.store.read().await.config.settings.on_quit;
    match on_quit {
        canvas_proto::config::OnQuit::Black => {
            app.identify.stop();
            // The engine skips a sink with no LEDs, so only the devices it writes are counted.
            let targets = canvas_daemon::solid_write_targets(&app.devices.read().await);
            app.identify.paint_solid(app.engine.as_ref(), canvas_proto::Rgb8::BLACK);
            canvas_daemon::logging::log_device_write("queued black for", targets);
            tokio::time::sleep(BLACK_GRACE).await;
        }
        canvas_proto::config::OnQuit::LeaveLastFrame => {
            tracing::info!(reason = "quit", "leaving the last frame on the devices");
        }
    }
}

/// Stops the OpenRGB server the daemon started (milestone 1). Nothing is stopped when the
/// service owns the server or something else already answered the port.
fn kill_openrgb_server(app: &App) {
    let mut slot = app.openrgb_child.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(mut server) = slot.take() {
        server.kill();
        tracing::info!(reason = "quit", "stopped the OpenRGB server the daemon started");
    }
}

/// The exit code of the watchdog's forced exit: the quit was requested, so it is not a failure.
const WATCHDOG_EXIT_CODE: i32 = 0;

/// The backstop: after `after`, the process ends whatever is still running.
fn arm_exit_watchdog(after: std::time::Duration) {
    std::thread::spawn(move || {
        // The flush below may take up to FLUSH_LIMIT, so the sleep leaves that much of `after`.
        std::thread::sleep(after.saturating_sub(canvas_daemon::logging::FLUSH_LIMIT));
        tracing::warn!("the quit deadline passed; ending the process");
        canvas_daemon::exit_log::log_stop_exit(StopReason::QuitDeadline, WATCHDOG_EXIT_CODE);
        // Drain the log writer so the closing line is in the file before the process ends. The
        // drain is bounded: a stuck writer must not hold the exit past the deadline.
        canvas_daemon::logging::close_within_limit();
        std::process::exit(WATCHDOG_EXIT_CODE);
    });
}

/// Waits for Ctrl+C or a console control event and says which one: close, logoff or shutdown
/// (the three the system sends a console process before it ends it), or Ctrl+Break.
async fn console_stop() -> StopReason {
    #[cfg(windows)]
    {
        use tokio::signal::windows as sig;
        // A signal that cannot be registered never fires; the others still do.
        use canvas_daemon::exit_log::{
            CTRL_BREAK_EVENT, CTRL_CLOSE_EVENT, CTRL_LOGOFF_EVENT, CTRL_SHUTDOWN_EVENT,
        };
        // Each branch resolves to the reason its Win32 event type maps to.
        macro_rules! watch {
            ($register:expr, $name:literal, $ctrl_type:expr) => {
                async {
                    match $register {
                        Ok(mut signal) => {
                            signal.recv().await;
                            StopReason::from_ctrl_type($ctrl_type).unwrap_or(StopReason::CtrlC)
                        }
                        Err(e) => {
                            tracing::warn!(error = %e, event = $name, "a console control event cannot be watched");
                            std::future::pending::<StopReason>().await
                        }
                    }
                }
            };
        }
        tokio::select! {
            _ = tokio::signal::ctrl_c() => StopReason::from_ctrl_type(canvas_daemon::exit_log::CTRL_C_EVENT).unwrap_or(StopReason::CtrlC),
            reason = watch!(sig::ctrl_close(), "CTRL_CLOSE_EVENT", CTRL_CLOSE_EVENT) => reason,
            reason = watch!(sig::ctrl_logoff(), "CTRL_LOGOFF_EVENT", CTRL_LOGOFF_EVENT) => reason,
            reason = watch!(sig::ctrl_shutdown(), "CTRL_SHUTDOWN_EVENT", CTRL_SHUTDOWN_EVENT) => reason,
            reason = watch!(sig::ctrl_break(), "CTRL_BREAK_EVENT", CTRL_BREAK_EVENT) => reason,
        }
    }
    #[cfg(not(windows))]
    {
        let _ = tokio::signal::ctrl_c().await;
        StopReason::CtrlC
    }
}

/// Reads the zone sizes from `zones.json`.
fn load_zone_sizes() -> std::collections::BTreeMap<String, std::collections::BTreeMap<u32, u32>> {
    let path = canvas_daemon::paths::zones_file();
    match canvas_daemon::storage::read_parsed_recorded::<canvas_proto::config::ZonesFile>(
        &path,
        canvas_proto::config::ZONES_SCHEMA,
        "zones.json",
    ) {
        Ok(Some(file)) => file.sizes,
        Ok(None) => std::collections::BTreeMap::new(),
        Err(e) => {
            tracing::error!(error = %e, "could not read the zone sizes");
            std::collections::BTreeMap::new()
        }
    }
}

/// Keeps the OpenRGB connection alive and re-applies the zone sizes.
fn spawn_openrgb_supervisor(app: Arc<App>, fakes: bool) {
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let app_for_supervisor = app.clone();
    tokio::spawn(async move {
        // OpenRGB is starting: the UI shows "waking up", not "broken".
        *app_for_supervisor.openrgb.write().await = LinkState::Connecting;
        // Milestone 1: the daemon starts the OpenRGB server itself when the service does
        // not own it. The app keeps it, and the quit path stops it.
        // Fakes mode never launches the real OpenRGB and never asks the real
        // service: the fake server is started by the launcher instead.
        let port = canvas_daemon::fakes::openrgb_port(fakes);
        let launched = if canvas_daemon::fakes::real_openrgb_launch_enabled(fakes) {
            canvas_daemon::openrgb_supervisor::ensure_openrgb_running(port).await
        } else {
            None
        };
        let owned = launched.is_some();
        if let Some(server) = launched {
            *app_for_supervisor
                .openrgb_child
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(server);
        }
        // #921 (A-183): when the OpenRGB server the daemon itself started exits, start it
        // again within the restart budget. A server the daemon did not start (the service
        // owns it, or one already answered the port) is never started here, and nothing
        // starts while quitting or in safe start.
        let watch = app_for_supervisor.clone();
        let owned_server = owned;
        tokio::spawn(async move {
            let mut restart = canvas_daemon::openrgb_supervisor::ChildRestart::new(owned_server);
            let exe = canvas_daemon::openrgb_supervisor::openrgb_exe_path();
            let args = canvas_daemon::openrgb_supervisor::openrgb_args(port);
            // How long the service has answered "not up yet / not answering" in a row:
            // the same bounded wait `ensure_openrgb_running` gives it at first start
            // before falling back to starting our own server.
            let mut service_waited = std::time::Duration::ZERO;
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                if watch.shutting_down.load(Ordering::SeqCst) != 0 {
                    return;
                }
                // Only an exited or missing owned server needs to ask who looks after
                // OpenRGB now: while ours runs, the port answering is ours.
                let needs_restart = {
                    let mut slot = watch
                        .openrgb_child
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    match &mut *slot {
                        Some(server) => !server.is_running(),
                        None => true,
                    }
                };
                let decision = if owned_server && needs_restart {
                    use canvas_daemon::openrgb_supervisor::{OpenRgbOwner, RestartDecision};
                    let answer = canvas_daemon::openrgb_supervisor::service_openrgb_state(
                        canvas_proto::pipe::PIPE_NAME,
                    )
                    .await;
                    if matches!(
                        canvas_daemon::openrgb_supervisor::openrgb_owner(answer),
                        OpenRgbOwner::StartOwn
                    ) {
                        service_waited = std::time::Duration::ZERO;
                        // Bounded: a wedged listener must not stall the watchdog tick.
                        let port_open = tokio::time::timeout(
                            std::time::Duration::from_secs(2),
                            canvas_daemon::openrgb_supervisor::port_is_open(
                                canvas_proto::consts::OPENRGB_HOST,
                                port,
                            ),
                        )
                        .await
                        .unwrap_or(false);
                        canvas_daemon::openrgb_supervisor::restart_decision(answer, port_open)
                    } else {
                        match canvas_daemon::openrgb_supervisor::restart_decision(answer, false) {
                            RestartDecision::Wait => {
                                service_waited += std::time::Duration::from_secs(1);
                                if service_waited
                                    >= canvas_daemon::openrgb_supervisor::SERVICE_START_WAIT
                                {
                                    service_waited = std::time::Duration::ZERO;
                                    let port_open = tokio::time::timeout(
                                        std::time::Duration::from_secs(2),
                                        canvas_daemon::openrgb_supervisor::port_is_open(
                                            canvas_proto::consts::OPENRGB_HOST,
                                            port,
                                        ),
                                    )
                                    .await
                                    .unwrap_or(false);
                                    // The bounded wait is over: start our own, as
                                    // `ensure_openrgb_running` would, unless the port
                                    // already answers.
                                    if port_open {
                                        RestartDecision::Disown
                                    } else {
                                        RestartDecision::Start
                                    }
                                } else {
                                    RestartDecision::Wait
                                }
                            }
                            decision => {
                                service_waited = std::time::Duration::ZERO;
                                decision
                            }
                        }
                    }
                } else {
                    canvas_daemon::openrgb_supervisor::RestartDecision::Start
                };
                let blocked = watch.shutting_down.load(Ordering::SeqCst) != 0
                    || watch.safe_start_status().is_some();
                let outcome = {
                    let mut slot = watch
                        .openrgb_child
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    restart.tick(
                        &mut slot,
                        std::time::Instant::now(),
                        blocked,
                        decision,
                        || canvas_daemon::openrgb_supervisor::start_server(&exe, &args).ok(),
                    )
                };
                // Spent and Failed are not final: the window slides and a failed spawn
                // is retried, so the lights come back by themselves later.
                if outcome == canvas_daemon::openrgb_supervisor::RestartOutcome::NotOurs {
                    return;
                }
            }
        });

        // Every device list, the refresh and the owner's rescan alike, goes through the same
        // function (`device_sync::apply_devices`).
        canvas_daemon::device_sync::supervise_app(app_for_supervisor, stop_rx).await;
    });
    // The supervisor stops when the daemon quits.
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            if app.shutting_down.load(Ordering::SeqCst) != 0 {
                let _ = stop_tx.send(true);
                return;
            }
        }
    });
}

/// Keeps the pipe client connected.
fn spawn_pipe_client(app: Arc<App>) {
    tokio::spawn(async move {
        let mut down_since = std::time::Instant::now();
        loop {
            if let Ok(mut client) = canvas_daemon::pipe_client::PipeClient::connect().await {
                let hello = canvas_proto::pipe::PipeRequest::Hello {
                    protocol: canvas_proto::pipe::PROTOCOL_VERSION,
                    daemon_pid: std::process::id(),
                };
                match client.request(&hello).await {
                        Ok(canvas_proto::pipe::PipeResponse::Hello {
                            protocol,
                            service_version,
                            start_mode,
                            last_exit,
                            safe_start,
                        }) if protocol == canvas_proto::pipe::PROTOCOL_VERSION => {
                            tracing::info!(protocol, service_version, "the service is up");
                            // Help & About shows the service that answered, not a guess (#574 R6).
                            app.set_service_version(service_version.clone());
                            app.service_down_ms.store(0, Ordering::SeqCst);
                            down_since = std::time::Instant::now();
                            // A start that got no answer learns its mode here (#577). On its
                            // own task: the heartbeats do not wait for the lights.
                            let late = app.clone();
                            tokio::spawn(async move {
                                canvas_daemon::pipe_client::apply_hello(&late, start_mode, last_exit, safe_start).await;
                            });
                            // The heartbeat goes every second.
                            loop {
                                tokio::time::sleep(std::time::Duration::from_millis(
                                    canvas_proto::consts::HEARTBEAT_INTERVAL_MS,
                                ))
                                .await;
                                if client.request(&canvas_proto::pipe::PipeRequest::Heartbeat).await.is_err() {
                                    break;
                                }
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
            app.service_down_ms.store(down.max(1), Ordering::SeqCst);
            tokio::time::sleep(canvas_daemon::pipe_client::RECONNECT_INTERVAL).await;
        }
    });
}

/// Polls the fan status from the service, so `/fans` has something to show.
fn spawn_fan_poller(app: Arc<App>) {
    tokio::spawn(async move {
        loop {
            if app.shutting_down.load(Ordering::SeqCst) != 0 {
                return;
            }
            if let Ok(mut client) = canvas_daemon::pipe_client::PipeClient::connect().await {
                if let Ok(canvas_proto::pipe::PipeResponse::FanStatus { status }) =
                    canvas_daemon::pipe_client::fan_poll(&mut client).await
                {
                    // #580 R4: only a checked, healthy chip clears a fan dismissal. The
                    // service being up with no fans cache, or an older unchecked answer,
                    // leaves the key alone.
                    canvas_daemon::faults::clear_fan_if_healthy(&app, &status).await;
                    let mut fans = app.fans.write().await;
                    *fans = Some(status);
                }
            }
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
    });
}

/// Drives the numeric displays: writes each configured display's value at its own rate, and
/// backs off after an adapter error. Idle until a display has a saved config.
fn spawn_display_task(app: Arc<App>) {
    tokio::spawn(async move {
        loop {
            if app.shutting_down.load(Ordering::SeqCst) != 0 {
                return;
            }
            let wait = canvas_daemon::displays::tick(&app, std::time::Instant::now()).await;
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = app.displays.wake.notified() => {}
            }
        }
    });
}

/// Rescans the user effects folder every few seconds, so an added or edited HTML effect
/// shows up without a restart.
fn spawn_user_effects_watch(app: Arc<App>) {
    tokio::spawn(async move {
        let dir = app.effects_dir.clone();
        loop {
            tokio::time::sleep(canvas_daemon::user_effects::RESCAN_INTERVAL).await;
            // A run that turned safe late loads no more user effects (#577).
            if canvas_daemon::scenes::safe_mode(&app) {
                continue;
            }
            let user = app.user_effects.clone();
            let dir = dir.clone();
            // Parsing an effect can take a while; keep it off the async workers.
            let _ = tokio::task::spawn_blocking(move || user.rescan(&dir)).await;
        }
    });
}

/// Checks for SignalRGB every 5 s.
fn spawn_conflict_check(app: Arc<App>) {
    tokio::spawn(async move {
        let mut previous: Vec<canvas_proto::api::Conflict> = Vec::new();
        loop {
            let conflicts = canvas_daemon::conflict::detect();
            {
                let mut guard = app.conflicts.write().await;
                *guard = conflicts.clone();
            }
            for line in canvas_daemon::conflict::warn_lines(&previous, &conflicts) {
                tracing::warn!("{line}");
            }
            previous = conflicts;
            tokio::time::sleep(canvas_daemon::conflict::CHECK_INTERVAL).await;
        }
    });
}

/// Watches for sleep, shutdown, lock and monitors-off.
fn spawn_power_watcher(app: Arc<App>) {
    let (tx, rx) = std::sync::mpsc::channel();
    #[cfg(windows)]
    {
        if let Err(e) = canvas_daemon::power::windows_watcher::start(tx) {
            tracing::warn!(error = %e, "the power watcher could not start");
        }
    }
    #[cfg(not(windows))]
    {
        let _ = tx;
    }
    // The events come over a std channel that blocks in `recv`. It runs on a blocking
    // thread: a runtime worker parked in `recv` could never be released at quit.
    let handle = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || canvas_daemon::power::serve(app, rx, handle));
}

/// Runs the first run once the devices are there.
fn spawn_first_run(app: Arc<App>) {
    tokio::spawn(async move {
        // Give the OpenRGB supervisor a moment to discover the devices.
        for _ in 0..30 {
            if app.shutting_down.load(Ordering::SeqCst) != 0 {
                return;
            }
            if !app.devices.read().await.is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
        canvas_daemon::first_run::maybe_run(&app).await;
    });
}
