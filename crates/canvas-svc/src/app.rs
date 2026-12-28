//! Assembles the service and runs it.
//!
//! Order (each step only after the previous one):
//! 1. `secure_boot`: the machine home gets its protected owner and DACL. Nothing else touches it first.
//! 2. `build_core`: reads config and opens the chip only when the home is secured; launches
//!    OpenRGB only when secured and when the exe is inside this install directory.
//! 3. `run`: claims the pipe, starts the 1 Hz loop, and restores BIOS on stop.
//!
//! `Boot` can only be made by `secure_boot`, so a caller cannot reach `build_core` without the
//! secure step having run.

use crate::board::{map_for, BoardProbe, RealBoardProbe};
use crate::chip::{FanChip, RegisterMap, MSI_ALT1_MAP};
use canvas_proto::fan_boards::{board_class, normalize_board};
use crate::daemon::{DaemonSupervisor, SessionLauncher};
use crate::fans::FanController;
use crate::hardware;
use crate::openrgb::{AdapterFactory, OpenRgbSupervisor};
use crate::paths;
use crate::pipe_server;
use crate::process::{ProcessSpawner, StdSpawner};
use crate::safe_start::{self, Book};
use crate::secure::{windows_acl, SecureDir};
use crate::service::{Core, PowerEvent};
use crate::store::{self, ChipState};
use crate::update_install::{Finish, UpdateInstaller};
use canvas_adapters::openrgb::OpenRgbAdapter;
use canvas_proto::config::FansFile;
use canvas_proto::consts::{DAEMON_EXE, OPENRGB_HOST, OPENRGB_PORT};
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::windows::named_pipe::NamedPipeServer;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::Mutex as AsyncMutex;

/// The result of securing the machine home. Only [`secure_boot`] makes one. It keeps the
/// [`SecureDir`] so that every file read later can be checked for its owner.
pub struct Boot {
    home: PathBuf,
    secure_error: Option<String>,
    trust: Arc<Mutex<Box<dyn SecureDir>>>,
}

impl Boot {
    pub fn home(&self) -> &Path {
        &self.home
    }

    pub fn secured(&self) -> bool {
        self.secure_error.is_none()
    }

    pub fn secure_error(&self) -> Option<&str> {
        self.secure_error.as_deref()
    }

    /// True when `path` may be read: the home is secured and the path's owner is SYSTEM or
    /// Administrators, and it is not a reparse point.
    pub fn trusted(&self, path: &Path) -> bool {
        self.secured() && self.trust.lock().unwrap_or_else(|p| p.into_inner()).trusted(path)
    }

    /// The same owner check, for a caller that outlives the boot (safe start's writes).
    pub fn trust_check(&self) -> impl Fn(&Path) -> bool + Send + 'static {
        let secured = self.secured();
        let trust = Arc::clone(&self.trust);
        move |path: &Path| secured && trust.lock().unwrap_or_else(|p| p.into_inner()).trusted(path)
    }
}

/// Step 1: secures the machine home. A failure is recorded, not panicked on.
pub fn secure_boot(home: &Path, mut secure: Box<dyn SecureDir>) -> Boot {
    let secure_error = secure.secure(home).err().map(|e| format!("{}: {e}", home.display()));
    Boot { home: home.to_path_buf(), secure_error, trust: Arc::new(Mutex::new(secure)) }
}

/// Reads permission for one file: `false` (treated as missing) when it is not trusted.
fn trusted_file(boot: &Boot, path: &Path) -> bool {
    if boot.trusted(path) {
        return true;
    }
    if path.exists() {
        tracing::error!(path = %path.display(), "file is not owned by SYSTEM or Administrators, or is a reparse point; treating it as missing");
    }
    false
}

/// Issue #627: a file that exists but will not parse is copied aside before the service runs on
/// defaults, so the next save cannot be the only thing that keeps the user's bytes. The copy is
/// `*.corrupt` beside the file ([`store::set_aside`]). Returns the reason writes to the file must
/// be refused for the rest of the run when the copy could not be made.
fn set_aside_unreadable(path: &Path, what: &str) -> Option<String> {
    match store::set_aside(path) {
        Ok(copy) => {
            tracing::error!(
                path = %path.display(),
                copy = %copy.display(),
                "{what} is unreadable; its bytes were copied aside and defaults are used"
            );
            None
        }
        Err(e) => {
            let why = format!("{what} is unreadable and could not be copied aside ({e})");
            tracing::error!(
                path = %path.display(),
                error = %e,
                "{why}; it will not be overwritten for the rest of this run"
            );
            Some(why)
        }
    }
}

/// Why a file from a newer version is not written over: it is not damaged, so no copy is made
/// and the write is refused (#1103).
/// When the file was written, so that a note about it can tell one from the next.
fn stamp(path: &Path) -> String {
    let at = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let since = at.and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok());
    since.map_or_else(String::new, |since| since.as_nanos().to_string())
}

fn newer_file(what: &str) -> String {
    format!("{what} was saved by a newer canvas-rgb. Update canvas-rgb to change it")
}

/// Opens the hardware, reading the fan chip with the register table it is given.
pub type OpenHardware = Box<dyn FnOnce(RegisterMap) -> hardware::Hardware + Send>;

/// Injected process and session seams, plus where the install directory is.
pub struct Deps {
    pub spawner: Box<dyn ProcessSpawner>,
    pub launcher: Box<dyn SessionLauncher>,
    pub adapter: AdapterFactory,
    pub install_dir: PathBuf,
    /// The motherboard's name, read once before the chip is opened (#1130). Tests give a fake.
    pub board: Box<dyn BoardProbe>,
    /// Opens the fan chip, with the table [`table_to_open`] picked, and the temperature sensors.
    /// Tests give fakes.
    pub hardware: OpenHardware,
    /// The update installer. `None` builds the production one (when the home is secured).
    pub updates: Option<Arc<UpdateInstaller>>,
}

/// The production dependencies: real processes, the user session launcher, and the loopback
/// OpenRGB adapter. Install directory is the service exe's directory.
pub fn production_deps() -> Deps {
    Deps {
        spawner: Box::new(StdSpawner),
        launcher: Box::new(crate::daemon::WtsLauncher),
        adapter: Box::new(|| Box::new(OpenRgbAdapter::new(OPENRGB_HOST, OPENRGB_PORT))),
        install_dir: install_dir(),
        board: Box::new(RealBoardProbe),
        hardware: Box::new(hardware::open),
        updates: None,
    }
}

/// The directory the service exe lives in. The daemon and `openrgb\OpenRGB.exe` sit beside it.
pub fn install_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// The register table to open the chip with: the board's ([`map_for`]), unless `bios-state.json`
/// says motherboard headers may still be taken over. The standard table is never written, so
/// every header in that file was taken with `msi_alt1`, and goes back through it: this holds
/// when the board's name cannot be read, and across the update that gave each board its table.
/// A table that is not the board's own is for the handback only: [`build_core`] allows no writes.
pub fn table_to_open(home: &Path, product: Option<&str>) -> RegisterMap {
    let taken = match store::load_bios_state(&paths::bios_state_path(home)) {
        Ok(record) => record.headers.keys().any(|id| MSI_ALT1_MAP.channels.iter().any(|c| c.id == id)),
        Err(_) => true,
    };
    if taken {
        MSI_ALT1_MAP
    } else {
        map_for(product)
    }
}

/// The MS code at the end of a board's name, e.g. `ms-7e56`: the number of the board itself,
/// which a BIOS update that rewords the name keeps.
fn ms_code(board: &str) -> Option<String> {
    let board = normalize_board(board);
    let code = board.strip_suffix(')')?.rsplit_once('(')?.1;
    (code.starts_with("ms-") && code.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).then(|| code.to_string())
}

/// Whether a record taken under the name `taken_on` is about the board now called `product`.
fn same_board(taken_on: &str, product: &str) -> bool {
    normalize_board(taken_on) == normalize_board(product)
        || ms_code(taken_on).is_some_and(|code| ms_code(product) == Some(code))
}

/// The file-safe key a board's set-aside record is kept under.
fn board_key(board: &str) -> String {
    ms_code(board).unwrap_or_else(|| {
        normalize_board(board).chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).take(64).collect()
    })
}

/// Sorts the saved records before anything acts on one (#1145). A `bios-state.json` that names
/// another board (a disk moved to another PC) is set aside: nothing is written for it. It is taken
/// up again when a board of that MS code, or that name, runs this disk. A rewording of the same
/// board's name keeps its MS code, so a fan taken before a BIOS update still goes back. A record
/// without a board name, from an older version, or a board whose own name cannot be read, is
/// handed back as before.
fn sort_records(boot: &Boot, product: Option<&str>) {
    let Some(product) = product else { return };
    let path = paths::bios_state_path(boot.home());
    let mut current = None;
    if path.exists() {
        // An untrusted or damaged record stays where it is; nothing is merged over it.
        if !trusted_file(boot, &path) {
            return;
        }
        let Ok(record) = store::load_bios_state(&path) else { return };
        match record.board.clone() {
            Some(taken_on) if !same_board(&taken_on, product) => {
                tracing::warn!(record = %taken_on, board = %product, "bios-state.json is from another board: set aside, nothing written for it");
                set_record_aside(boot, &path, &taken_on, record);
            }
            _ => current = Some(record),
        }
    }
    let aside = paths::aside_bios_state_path(boot.home(), &board_key(product));
    if !aside.exists() || !trusted_file(boot, &aside) {
        return;
    }
    let Ok(kept) = store::load_bios_state(&aside) else { return };
    if !kept.board.as_deref().is_some_and(|taken_on| same_board(taken_on, product)) {
        return;
    }
    tracing::warn!(board = %product, "a record set aside for this board is taken up again");
    let mut merged = current.unwrap_or_default();
    merged.board.get_or_insert_with(|| product.to_string());
    for (id, entry) in kept.headers {
        merged.headers.entry(id).or_insert(entry);
    }
    if let Err(e) = store::save_bios_state(&path, &merged) {
        tracing::error!(error = %e, "could not take up the set-aside record; it is kept for the next start");
        return;
    }
    if let Err(e) = store::remove_bios_state(&aside) {
        tracing::error!(error = %e, "could not remove the set-aside record");
    }
}

/// Moves `record` out of `bios-state.json`. A rename needs no free space, so a full disk cannot
/// keep a foreign record in the way.
fn set_record_aside(boot: &Boot, path: &Path, taken_on: &str, mut record: store::BiosState) {
    let aside = paths::aside_bios_state_path(boot.home(), &board_key(taken_on));
    let older = aside.exists().then(|| store::load_bios_state(&aside).ok()).flatten();
    if let Some(older) = older {
        for (id, entry) in older.headers {
            record.headers.insert(id, entry);
        }
        if store::save_bios_state(&aside, &record).is_ok() {
            if let Err(e) = store::remove_bios_state(path) {
                tracing::error!(error = %e, "could not remove bios-state.json");
            }
            return;
        }
    }
    if let Err(e) = std::fs::rename(path, &aside) {
        tracing::error!(error = %e, "could not set bios-state.json aside");
    }
}

/// Step 2: builds the core. Reads and spawns happen only when the boot is secured.
pub fn build_core(boot: &Boot, deps: Deps) -> Core {
    let home = boot.home();
    let now = Instant::now();
    let mut chip_write_refused = None;
    let mut fans_write_refused = None;
    let mut newer_files = std::collections::BTreeMap::new();
    // #128, #1130: read the board name once, before the chip is opened: it picks the table.
    let product = deps.board.base_board_product();
    let bios_version = deps.board.bios_version();
    tracing::info!(class = ?board_class(product.as_deref()), "motherboard checked against the fan board list");
    let (chip, chip_error, temps, file, gpu_rated_max_c, chip_problem, chip_checked) = if boot.secured() {
        sort_records(boot, product.as_deref());
        let table = table_to_open(home, product.as_deref());
        let hardware = (deps.hardware)(table);
        // #580 R13: taken before the move below, so the controller knows an open was tried.
        let (chip_problem, chip_checked) = (hardware.chip_problem, hardware.chip_checked);
        let chip_path = paths::chip_path(home);
        // What the file holds is read below; here only a file that must not be written over.
        if trusted_file(boot, &chip_path) {
            match store::load_chip_state(&chip_path) {
                Ok(_) => {}
                Err(e @ store::StoreError::Schema { found, expected, .. }) if found > expected => {
                    tracing::error!(error = %e, "chip.toml is not read");
                    chip_write_refused = Some(newer_file("chip.toml"));
                    newer_files.insert("chip.toml".to_string(), stamp(&chip_path));
                }
                Err(e) => {
                    tracing::error!(error = %e, "chip.toml is unreadable; nothing the fan test saved is used");
                    chip_write_refused = set_aside_unreadable(&chip_path, "chip.toml");
                }
            }
        }
        let fans_path = paths::fans_path(home);
        let file = if trusted_file(boot, &fans_path) {
            match store::load_fans(&fans_path) {
                Ok(Some(file)) => file,
                Ok(None) => FansFile::default(),
                Err(e @ store::StoreError::Schema { found, expected, .. }) if found > expected => {
                    tracing::error!(error = %e, "fans.toml is not read; starting from defaults");
                    fans_write_refused = Some(newer_file("fans.toml"));
                    newer_files.insert("fans.toml".to_string(), stamp(&fans_path));
                    FansFile::default()
                }
                Err(e) => {
                    tracing::error!(error = %e, "fans.toml is unreadable; starting from defaults");
                    fans_write_refused = set_aside_unreadable(&fans_path, "fans.toml");
                    FansFile::default()
                }
            }
        } else {
            FansFile::default()
        };
        (hardware.chip, hardware.chip_error, hardware.temps, file, hardware.gpu_rated_max_c, chip_problem, chip_checked)
    } else {
        let reason = boot.secure_error().unwrap_or("unknown").to_string();
        tracing::error!(
            reason = %reason,
            "machine home could not be secured: no config read, no chip access, no OpenRGB; the fans are left as they are"
        );
        let chip: Option<Box<dyn FanChip>> = None;
        // No chip was opened here: unchecked, so no note and no dismissal is cleared (R13, R4).
        (chip, Some(format!("machine home not secured: {reason}")), std::collections::BTreeMap::new(), FansFile::default(), None, None, false)
    };

    let mut fans = FanController::new(home.to_path_buf(), chip, chip_error, temps, file);
    fans.set_chip_open(chip_problem, chip_checked);
    // Issue #627: the unreadable file could not be copied aside, so its write is refused for
    // this run. The chip keeps working from memory.
    fans.set_newer_files(newer_files);
    if let Some(why) = fans_write_refused {
        fans.refuse_fans_writes(why);
    }
    if let Some(why) = chip_write_refused {
        fans.refuse_chip_writes(why);
    }
    // Issue #130: the rated maxima the hot lines are measured from. The CPU one comes
    // from the CPUID brand string, the GPU one from NVML's slowdown threshold.
    fans.set_rated(crate::fans::cpu_brand_string().as_deref(), gpu_rated_max_c);
    // Issue #225: a hand-edited hot limit outside the settable range is corrected in memory
    // (below the minimum: the minimum; above the maximum: automatic). fans.toml is left as written.
    fans.correct_hot_limits();
    // Issue #912: a hand-edited curve temperature outside -40 to 150 °C (or not a number) is
    // repaired the same way, in memory and towards the faster fan, before any save can happen;
    // the file as written is copied aside first (see `correct_curve_temps`).
    fans.correct_curve_temps();
    // Issue #128: the board's absent headers, and the per-header overrides from chip.toml.
    fans.set_board_product(product);
    fans.set_bios_version(bios_version);
    // The one hands-on run of the fan test on the checked board (#1146). Not in a release build.
    #[cfg(debug_assertions)]
    if std::env::var_os("CANVAS_RGB_FAN_TEST_ON_OWNER_BOARD").is_some() {
        fans.allow_fan_test_on_owner_board();
    }
    if boot.secured() {
        let chip_path = paths::chip_path(home);
        if trusted_file(boot, &chip_path) {
            if let Ok(state) = store::load_chip_state(&chip_path) {
                fans.set_header_overrides(state.header_overrides);
                fans.set_saved_gpu_fans_without_board(state.gpu_fans_without_board);
                fans.set_tested_board(state.tested);
            }
        }
    }
    // #577: the mode is decided before fans.startup, so a safe start never applies a profile
    // and there is no window where a header is driven before the hold begins.
    let loaded = if boot.secured() {
        let l = safe_start::load(home, |p| boot.trusted(p));
        if l.untrusted_run {
            tracing::error!(path = %safe_start::svc_run_path(home).display(), "svc-run.json is not trusted; leaving it alone");
        }
        if l.untrusted_state {
            tracing::error!(path = %safe_start::safe_start_path(home).display(), "safe-start.json is not trusted; reading streak 0 and leaving it alone");
        }
        if l.blocked_state {
            tracing::error!(path = %safe_start::safe_start_path(home).display(), "safe-start.json could not be read; running from defaults in memory and leaving it alone");
        }
        if let Some(copy) = &l.parked_state {
            tracing::error!(path = %safe_start::safe_start_path(home).display(), copy = %copy.display(), "safe-start.json could not be used; copied it aside and running from defaults");
        }
        l
    } else {
        safe_start::Loaded::default()
    };
    let safe = loaded.persisted.mode == canvas_proto::api::SafeStartMode::Safe;
    if boot.secured() {
        // No file yet is trusted too: in a secured home only this service writes one (#1085).
        let record = paths::bios_state_path(home);
        fans.set_state_trusted(matches!(record.try_exists(), Ok(false)) || trusted_file(boot, &record));
        fans.startup_in_mode(now, safe);
    }

    let config_dir = paths::openrgb_config_dir(home);
    let mut openrgb = OpenRgbSupervisor::new(
        deps.install_dir.join("openrgb").join("OpenRGB.exe"),
        OPENRGB_PORT,
        config_dir.clone(),
        deps.install_dir.clone(),
        deps.spawner,
        deps.adapter,
    );
    if !boot.secured() {
        openrgb.disable("machine home not secured");
    } else if !boot.trusted(&config_dir) {
        openrgb.disable("the OpenRGB config directory is not owned by SYSTEM or Administrators");
    }

    let mut daemon = DaemonSupervisor::new(deps.install_dir.join(DAEMON_EXE), deps.launcher);
    if boot.secured() {
        let book = Book::open(home, loaded, boot.trust_check());
        book.mark_running();
        daemon.set_book(book);
    } else {
        daemon.set_book(Book::disabled(home));
    }
    daemon.start(now);
    let mut core = Core::new(fans, openrgb, daemon);
    if boot.secured() {
        core.updates = Some(deps.updates.unwrap_or_else(|| Arc::new(UpdateInstaller::production(home.to_path_buf(), deps.install_dir.clone()))));
        core.fan_test_ticket = Some(Arc::new(crate::fan_test_ticket::TicketStore::real(paths::fan_test_ticket_path(home))));
    }
    core
}

/// The service's 1 Hz ticker. Missed ticks are delayed, never burst: `Instant`
/// counts suspended time on Windows (`QueryPerformanceCounter` includes sleep),
/// so after a long sleep the default burst would run every missed 1 s tick back
/// to back through the fan, heartbeat and supervisor logic in one pass. `Delay`
/// runs the one late tick and schedules the next a second after it.
pub fn main_ticker() -> tokio::time::Interval {
    let mut ticker = tokio::time::interval(Duration::from_secs(1));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    ticker
}

/// Step 3: claims the pipe, then runs until `stop` completes, then restores BIOS. `power`
/// carries the SCM's suspend and resume notifications.
pub async fn run(
    boot: Boot,
    deps: Deps,
    stop: impl Future<Output = ()>,
    power: UnboundedReceiver<PowerEvent>,
) -> io::Result<()> {
    // The pipe is claimed before anything else, so a squatter fails the service loudly.
    let name = pipe_server::pipe_name();
    let first = pipe_server::create_instance(&name, true)?;
    let core = Arc::new(AsyncMutex::new(build_core(&boot, deps)));
    run_core(core, name, first, stop, power).await
}

/// Starts the thread that finishes a pending update (#43): the new service finishes an update once
/// setup has ended. On its own thread, so the service is up and answering while it waits. `None` when
/// the service has no installer (the home is not secured).
pub fn start_update_resume(updates: Option<Arc<UpdateInstaller>>) -> Option<std::thread::JoinHandle<Option<Finish>>> {
    let updates = updates?;
    match std::thread::Builder::new().name("update-resume".into()).spawn(move || updates.resume_pending()) {
        Ok(handle) => Some(handle),
        Err(e) => {
            tracing::error!(error = %e, "could not start the pending-update thread");
            None
        }
    }
}

/// The part of [`run`] after the core is built: serves the pipe, resumes a pending update, runs the
/// 1 Hz loop, and restores BIOS on stop.
pub async fn run_core(
    core: Arc<AsyncMutex<Core>>,
    name: String,
    first: NamedPipeServer,
    stop: impl Future<Output = ()>,
    mut power: UnboundedReceiver<PowerEvent>,
) -> io::Result<()> {
    let pipe_core = Arc::clone(&core);
    tokio::spawn(async move {
        if let Err(e) = pipe_server::serve(pipe_core, name, first, pipe_server::win_peers()).await {
            tracing::error!(error = %e, "pipe server stopped");
        }
    });
    let updates = core.lock().await.updates.clone();
    start_update_resume(updates);
    let mut ticker = main_ticker();
    tokio::pin!(stop);
    loop {
        tokio::select! {
            _ = ticker.tick() => core.lock().await.tick(Instant::now()).await,
            Some(event) = power.recv() => {
                tracing::info!(?event, "power event");
                core.lock().await.on_power(event, Instant::now());
            }
            _ = &mut stop => break,
        }
    }
    core.lock().await.shutdown("service stop");
    tracing::info!("service stopped");
    Ok(())
}

static PENDING_BOOT: Mutex<Option<Boot>> = Mutex::new(None);

/// Hands the secured boot to the SCM entry point, which cannot take arguments.
pub fn stash_boot(boot: Boot) {
    *PENDING_BOOT.lock().unwrap_or_else(|p| p.into_inner()) = Some(boot);
}

pub fn take_boot() -> Option<Boot> {
    PENDING_BOOT.lock().unwrap_or_else(|p| p.into_inner()).take()
}

/// `--allow-fan-test`: elevated helper that writes the single-use fan test permission ticket (#1173).
pub fn allow_fan_test(boot: &Boot) -> Result<(), String> {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    crate::fan_test_ticket::issue_ticket(
        &paths::fan_test_ticket_path(boot.home()),
        boot.secured(),
        crate::fan_test_ticket::is_elevated(),
        &crate::fan_test_ticket::WinTicketFs,
        now_ms,
    )
}

/// `--confirm-channel-map <name>`: records the confirmation in `chip.toml` when `name` is the
/// map that is detected now. Reads the chip only; writes no fan register.
pub fn confirm_channel_map(boot: &Boot, name: &str) -> Result<(), String> {
    if !boot.secured() {
        return Err(format!("refusing to write chip.toml: {}", boot.secure_error().unwrap_or("unsecured")));
    }
    let (chip, nct_error) =
        hardware::open_chip_with_nct_error(map_for(RealBoardProbe.base_board_product().as_deref()));
    let chip = chip?;
    check_confirmation_with_nct_error(chip.map_name(), name, nct_error.as_deref())?;
    let path = paths::chip_path(boot.home());
    let existing = load_chip_before_confirm(&path)?;
    let state = confirmed_state(existing, name);
    store::save_chip_state(&path, &state).map_err(|e| e.to_string())
}

/// Reads `chip.toml` before `--confirm-channel-map` replaces it. An unreadable file is copied
/// aside first, so the confirmation never destroys overrides it could not read (#627). An error
/// means the copy could not be made, so the write is refused.
pub(crate) fn load_chip_before_confirm(path: &Path) -> Result<Option<ChipState>, String> {
    match store::load_chip_state(path) {
        Ok(state) => Ok(Some(state)),
        Err(store::StoreError::Schema { found, expected, .. }) if found > expected => {
            Err(format!("refusing to write chip.toml: {}", newer_file("chip.toml")))
        }
        Err(e) => {
            tracing::error!(
                path = %path.display(),
                error = %e,
                "chip.toml is unreadable; its bytes are copied aside before the confirmation replaces it"
            );
            store::set_aside(path).map(|_| None).map_err(|e| {
                format!("refusing to write chip.toml: it is unreadable and could not be copied aside ({e})")
            })
        }
    }
}

/// The state `--confirm-channel-map` saves: the confirmation, keeping any per-header override
/// the user already chose (issue #128: re-confirming must not undo "not on my board").
pub fn confirmed_state(existing: Option<ChipState>, name: &str) -> ChipState {
    let mut state = ChipState::confirmed(name);
    if let Some(old) = existing {
        state.header_overrides = old.header_overrides;
        state.gpu_fans_without_board = old.gpu_fans_without_board;
        state.tested = old.tested;
    }
    state
}

/// The confirmation must name exactly the map that is detected.
pub fn check_confirmation(detected: &str, requested: &str) -> Result<(), String> {
    check_confirmation_with_nct_error(detected, requested, None)
}

/// Like [`check_confirmation`], surfacing the motherboard chip error instead of hiding it behind
/// `nvml-only` when only the GPU half opened (#923).
pub fn check_confirmation_with_nct_error(
    detected: &str,
    requested: &str,
    nct_error: Option<&str>,
) -> Result<(), String> {
    // Issue #925: with no motherboard chip only the advanced setting allows writes.
    if requested == crate::gpu_fans::NVML_ONLY_MAP {
        return Err(format!(
            "{requested} cannot be confirmed: with no motherboard fan chip the graphics fans are controlled only by the advanced setting (canvas-rgb fans gpu-without-board on); nothing saved"
        ));
    }
    if detected == requested {
        // #1130: the standard table only reads.
        if detected == crate::chip::DEFAULT_MAP.name {
            return Err(format!(
                "{requested} cannot be confirmed: canvas-rgb has not been checked on this motherboard, so it only reads the fans; nothing saved"
            ));
        }
        Ok(())
    } else if detected == crate::gpu_fans::NVML_ONLY_MAP {
        if let Some(err) = nct_error {
            return Err(format!("motherboard fan chip unavailable ({err}); nothing saved"));
        }
        Err(format!("detected channel map is {detected}, not {requested}; nothing saved"))
    } else {
        Err(format!("detected channel map is {detected}, not {requested}; nothing saved"))
    }
}

/// `--restore-bios` and the panic hook. Secures the home first, then restores BIOS from the
/// saved state (see [`restore_bios_with`]). If securing fails, the restore still runs on every
/// header: it only writes the fan-mode register to auto, and never spawns or drives a fan.
pub fn restore_bios_now(home: &Path, secure: Box<dyn SecureDir>) -> io::Result<usize> {
    let boot = secure_boot(home, secure);
    if !boot.secured() {
        tracing::error!(error = ?boot.secure_error(), "restoring BIOS without a secured home (auto-only writes)");
    }
    let product = RealBoardProbe.base_board_product();
    let map = table_to_restore(&boot, product.as_deref());
    let mut chip = hardware::open_chip(map).map_err(io::Error::other)?;
    restore_bios_with(&boot, chip.as_mut(), product.as_deref())
}

/// The table `--restore-bios` and the panic hook open the chip with. An unsecured home may be a
/// junction, so no file there is looked at: every header is handed back through `msi_alt1`, the
/// only table ever written.
pub(crate) fn table_to_restore(boot: &Boot, product: Option<&str>) -> RegisterMap {
    if boot.secured() {
        sort_records(boot, product);
        table_to_open(boot.home(), product)
    } else {
        MSI_ALT1_MAP
    }
}

/// [`restore_bios_now`] on an open chip. A header goes back when this board may write it (its
/// name, and a trusted, readable `chip.toml`), when the saved state names it (#1085), and every
/// header does when `bios-state.json` is there and not trusted.
pub(crate) fn restore_bios_with(boot: &Boot, chip: &mut dyn FanChip, product: Option<&str>) -> io::Result<usize> {
    if !boot.secured() {
        // The home may be a junction: no file operation there, chip writes only.
        return FanController::restore_chip_only(chip);
    }
    let chip_path = paths::chip_path(boot.home());
    let state = Some(chip_path)
        .filter(|path| trusted_file(boot, path))
        .and_then(|path| store::load_chip_state(&path).map_err(|e| tracing::error!(error = %e, "chip.toml is unreadable; nothing the fan test saved is used")).ok())
        .unwrap_or_else(ChipState::unconfirmed);
    // A handback ignores the BIOS version: handing back more is the safe direction.
    let bios = state.tested.as_ref().map(|tested| tested.bios_version.as_str());
    let writable: Vec<bool> = (0..chip.channels().len())
        .map(|ch| crate::fans::header_writable(&*chip, ch, product, bios, state.tested.as_ref(), state.gpu_fans_without_board))
        .collect();
    let record = paths::bios_state_path(boot.home());
    let distrusted = !matches!(record.try_exists(), Ok(false)) && !trusted_file(boot, &record);
    FanController::restore_from_file(boot.home(), chip, |ch| distrusted || writable[ch])
}

/// Production restore, with the real ACL step.
pub fn restore_bios_production(home: &Path) -> io::Result<usize> {
    restore_bios_now(home, windows_acl())
}

/// Used by the console runner (`--console`).
pub async fn run_console(boot: Boot) -> io::Result<()> {
    // The console runner gets no power events; the sender stays alive until the run ends.
    let (_power_tx, power_rx) = tokio::sync::mpsc::unbounded_channel();
    run(
        boot,
        production_deps(),
        async {
            let _ = tokio::signal::ctrl_c().await;
        },
        power_rx,
    )
    .await
}

/// Used by the SCM entry point.
pub async fn run_scm(
    boot: Boot,
    stop: impl Future<Output = ()>,
    power: UnboundedReceiver<PowerEvent>,
) -> io::Result<()> {
    run(boot, production_deps(), stop, power).await
}
