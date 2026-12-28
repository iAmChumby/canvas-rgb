//! Debug-build-only fakes mode (#199): a test daemon that talks only to fakes.
//!
//! With `--fakes` (debug builds only) the daemon:
//!
//! - binds the spine's test API port ([`canvas_proto::consts::api_port`], set by
//!   `CANVAS_RGB_TEST_API_PORT`), never a config port that could be 9430;
//! - requires `CANVAS_RGB_HOME` to point at a folder that is not the real
//!   `%APPDATA%\canvas-rgb` (and not the real `%ProgramData%\canvas-rgb`), and
//!   refuses to start otherwise;
//! - never opens the service pipe `\\.\pipe\canvas-rgb-svc`: fans come from an
//!   in-process [`FakePipeLink`] / [`fake_fans_status`];
//! - never launches or connects to the real OpenRGB on 6742: the adapter talks
//!   to the fake OpenRGB server on [`FAKE_OPENRGB_PORT`] (or
//!   `CANVAS_RGB_FAKE_OPENRGB_PORT`);
//! - never opens HID devices (mouse, controller, ROYUAN keyboard, CHIONE
//!   display): the peripheral and display adapters are in-memory fakes and the
//!   composite's keyboard is disabled;
//! - never captures the screen or audio, never runs the power watcher, the
//!   SignalRGB conflict check, or the first run's SignalRGB reads;
//! - touches no path outside its home: every path already follows
//!   `CANVAS_RGB_HOME` (see [`crate::paths`]), which this mode requires.
//!
//! NVML is never loaded by the daemon itself: it lives in `canvas-svc`
//! (`crates/canvas-svc/src/temps.rs`), reached only through the service pipe,
//! which fakes mode never opens. Gating the pipe gates NVML.
//!
//! A release build rejects `--fakes` (see [`parse_fakes_mode`]): the flag is
//! not known to a release daemon at all.

use std::path::{Path, PathBuf};

use canvas_proto::fans::{FanHeaderStatus, FanMode, FanProfile, FansStatus, HotKind, TempReading, TempSource};
use canvas_proto::pipe::{PipeRequest, PipeResponse};

/// The flag that turns fakes mode on. Debug builds only.
pub const FAKES_FLAG: &str = "--fakes";

/// The environment variable that names the fake OpenRGB port.
pub const FAKE_OPENRGB_PORT_ENV: &str = "CANVAS_RGB_FAKE_OPENRGB_PORT";

/// The default fake OpenRGB port: the real 6742 plus 10000, so it can never be
/// the real OpenRGB port.
pub const FAKE_OPENRGB_PORT: u16 = 16742;

/// Parses the fakes flag out of the process arguments.
///
/// Debug builds: `Ok(true)` when `--fakes` is present. Release builds: the
/// flag is unknown, so its presence is an error and the daemon must refuse to
/// start.
pub fn parse_fakes_mode(args: &[String]) -> Result<bool, String> {
    let requested = args.iter().any(|a| a == FAKES_FLAG);
    #[cfg(debug_assertions)]
    {
        Ok(requested)
    }
    #[cfg(not(debug_assertions))]
    {
        if requested {
            Err(format!("unknown argument {FAKES_FLAG}: fakes mode is a debug-build-only tool"))
        } else {
            Ok(false)
        }
    }
}

/// Whether fakes mode may run in this build at all.
pub fn fakes_supported() -> bool {
    cfg!(debug_assertions)
}

/// The environment variable that names the UI-capture server port (#200). The
/// capture tool serves `app/web/out` on 127.0.0.1 and the daemon accepts that
/// origin only in fakes mode on the debug test port (see
/// [`capture_origin_allowed`]).
pub const CAPTURE_PORT_ENV: &str = "CANVAS_RGB_CAPTURE_PORT";

/// The default capture port: the static server the Playwright capture runs on.
/// The real API port (9430), the test API port (19430), the real OpenRGB port
/// (6742) and the fake OpenRGB port (16742) are never accepted.
pub const CAPTURE_PORT_DEFAULT: u16 = 4310;

/// The default capture origin.
pub fn capture_origin_from(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}

/// The capture origin for this process.
pub fn capture_origin() -> String {
    capture_origin_from(capture_port())
}

/// The capture port from an environment value, or [`CAPTURE_PORT_DEFAULT`]
/// when it is missing/invalid. Pure, so both build kinds are testable. The
/// real ports are never accepted: a capture must never sit on a real port.
pub fn capture_port_from(value: Option<&str>) -> u16 {
    value
        .and_then(|v| v.trim().parse::<u16>().ok())
        .filter(|p| {
            *p != 0
                && *p != canvas_proto::consts::OPENRGB_PORT
                && *p != canvas_proto::consts::API_PORT
                && *p != 19430
                && *p != FAKE_OPENRGB_PORT
        })
        .unwrap_or(CAPTURE_PORT_DEFAULT)
}

/// The capture port for this process.
pub fn capture_port() -> u16 {
    capture_port_from(std::env::var(CAPTURE_PORT_ENV).ok().as_deref())
}

/// Whether `origin` is the capture server's origin, for the capture tool
/// (#200). True only when all of these hold:
///
/// - the build is debug (release builds never),
/// - the daemon runs in fakes mode,
/// - the daemon binds the debug test port, and
/// - `origin` is exactly the capture origin.
///
/// Pure over its inputs (`on_debug_test_port` and `is_debug_build` are
/// computed by [`capture_origin_allowed`]), so all three cases are unit
/// testable in both build kinds. Release builds and non-fakes debug runs are
/// unchanged: the spine's `API_ALLOWED_ORIGINS` list still applies and this
/// adds nothing for them.
pub fn capture_origin_allowed_with(
    fakes: bool,
    on_debug_test_port: bool,
    is_debug_build: bool,
    capture_port: u16,
    origin: &str,
) -> bool {
    if !(is_debug_build && fakes && on_debug_test_port) {
        return false;
    }
    capture_origin_from(capture_port).eq_ignore_ascii_case(origin)
}

/// [`capture_origin_allowed_with`] for this process: the test port and the
/// capture port come from the spine and the environment.
pub fn capture_origin_allowed(fakes: bool, origin: &str) -> bool {
    let on_debug_test_port = canvas_proto::consts::debug_test_port()
        == Some(canvas_proto::consts::api_port());
    capture_origin_allowed_with(fakes, on_debug_test_port, cfg!(debug_assertions), capture_port(), origin)
}

/// The OpenRGB port this daemon uses: the fixed one (#952). In fakes mode, and in a debug build
/// whose environment names a fake port (a test that runs the real binary), it is the fake port, so
/// neither ever reaches the OpenRGB that drives this machine's lights.
pub fn openrgb_port(fakes: bool) -> u16 {
    openrgb_port_with(fakes, cfg!(debug_assertions), std::env::var(FAKE_OPENRGB_PORT_ENV).ok().as_deref())
}

fn openrgb_port_with(fakes: bool, debug: bool, value: Option<&str>) -> u16 {
    if fakes || (debug && value.is_some()) {
        fake_openrgb_port_from(value)
    } else {
        canvas_proto::consts::OPENRGB_PORT
    }
}

/// The fake OpenRGB port from an environment value, or [`FAKE_OPENRGB_PORT`]
/// when it is missing/invalid. Pure, so both build kinds are testable. The
/// real OpenRGB port (6742), the real API port (9430) and the test API port
/// (19430) are never accepted: a fake must never sit on a real port.
pub fn fake_openrgb_port_from(value: Option<&str>) -> u16 {
    value
        .and_then(|v| v.trim().parse::<u16>().ok())
        .filter(|p| {
            *p != 0
                && *p != canvas_proto::consts::OPENRGB_PORT
                && *p != canvas_proto::consts::API_PORT
                && *p != 19430
        })
        .unwrap_or(FAKE_OPENRGB_PORT)
}

/// The fake OpenRGB port for this process.
pub fn fake_openrgb_port() -> u16 {
    fake_openrgb_port_from(std::env::var(FAKE_OPENRGB_PORT_ENV).ok().as_deref())
}

/// Normalises a path for comparison: absolute, with `.`/`..` collapsed
/// textually and a trailing slash removed. No filesystem access, so a missing
/// folder still compares.
pub fn normalize(path: &Path) -> PathBuf {
    use std::path::Component;
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join(path)
    };
    let mut out = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// The path as the filesystem sees it: junctions, symlinks and 8.3 short names resolved when it
/// exists, else [`normalize`]d text (a folder that does not exist cannot be a link).
fn resolve(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| normalize(path))
}

/// Comparable components: the drive as `c:` whether written `C:` or `\?\C:`, then each name
/// lower-cased (Windows paths are case-insensitive).
fn key(path: &Path) -> Vec<String> {
    use std::path::{Component, Prefix};
    path.components()
        .filter_map(|c| match c {
            Component::Prefix(p) => Some(match p.kind() {
                Prefix::Disk(d) | Prefix::VerbatimDisk(d) => format!("{}:", (d as char).to_ascii_lowercase()),
                _ => p.as_os_str().to_string_lossy().to_lowercase(),
            }),
            Component::RootDir | Component::CurDir => None,
            other => Some(other.as_os_str().to_string_lossy().to_lowercase()),
        })
        .collect()
}

/// True when one path is the other or sits inside it, after both are resolved.
fn overlaps(a: &Path, b: &Path) -> bool {
    let (a, b) = (key(&resolve(a)), key(&resolve(b)));
    a.starts_with(&b) || b.starts_with(&a)
}

/// True when the resolved path is on a local drive (`C:\...` or `\\?\C:\...`), not a UNC
/// share such as `\\localhost\C$`, which could name the real folder in another spelling.
fn on_local_drive(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    match resolve(path).components().next() {
        Some(Component::Prefix(p)) => matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)),
        _ => !cfg!(windows),
    }
}

/// True when `home` is, contains, or sits inside the real user data folder or the machine data
/// folder. Both sides are resolved on disk first, so a junction, a symlink, a `\\?\` prefix,
/// a different case or a short name cannot hide the real folder.
pub fn is_real_home(home: &Path, real_home: &Path, machine_home: &Path) -> bool {
    overlaps(home, real_home) || overlaps(home, machine_home)
}

/// Validates the home a fakes daemon runs with: `CANVAS_RGB_HOME` must be set to a folder on a
/// local drive that neither is, contains, nor sits inside the real user or machine data folder.
/// Returns the home to use.
pub fn validate_fakes_home(
    home_env: Option<&Path>,
    real_home: &Path,
    machine_home: &Path,
) -> Result<PathBuf, String> {
    let Some(home) = home_env else {
        return Err(
            "fakes mode requires CANVAS_RGB_HOME to be set to a test folder (not the real %APPDATA%\\canvas-rgb)".into(),
        );
    };
    if home.as_os_str().is_empty() {
        return Err("fakes mode requires CANVAS_RGB_HOME to be set to a test folder".into());
    }
    if !on_local_drive(home) {
        return Err(format!(
            "fakes mode needs CANVAS_RGB_HOME on a local drive, not {}",
            home.display()
        ));
    }
    if is_real_home(home, real_home, machine_home) {
        return Err(format!(
            "fakes mode refuses to run with {} (it is, holds, or sits inside a real data folder): set CANVAS_RGB_HOME to a separate test folder",
            home.display()
        ));
    }
    Ok(home.to_path_buf())
}

/// Validates the API port a fakes daemon binds: an explicit test port from
/// `CANVAS_RGB_TEST_API_PORT`, never the real API port, the real OpenRGB port or the fake
/// OpenRGB port. Without it a fakes daemon would take 9430 and lock the real daemon out.
pub fn validate_test_port(port: Option<u16>) -> Result<u16, String> {
    let env = canvas_proto::consts::TEST_API_PORT_ENV;
    match port {
        None => Err(format!("fakes mode requires {env} to be set to a test port (e.g. 19430)")),
        Some(p)
            if p == canvas_proto::consts::API_PORT
                || p == canvas_proto::consts::OPENRGB_PORT
                || p == fake_openrgb_port() =>
        {
            Err(format!("fakes mode refuses test port {p}: it is a real or fake service port"))
        }
        Some(p) => Ok(p),
    }
}

/// Validates this process's home for fakes mode, reading the real folders
/// from the spine.
pub fn validate_process_home() -> Result<PathBuf, String> {
    let home_env = std::env::var_os(crate::paths::HOME_ENV).map(PathBuf::from);
    validate_fakes_home(
        home_env.as_deref(),
        &canvas_proto::consts::user_config_dir(),
        &canvas_proto::consts::machine_data_dir(),
    )
}

// --- Fake numeric display ---------------------------------------------------

/// A numeric display that exists only in memory, shaped like the CHIONE, so the Displays view
/// has a display to show and drive in fakes mode (#200, #204). It opens no device: connect,
/// discover and every write succeed without touching anything.
#[derive(Default)]
pub struct FakeNumericDisplay {
    connected: bool,
}

/// The one display [`FakeNumericDisplay`] reports.
pub fn fake_display_info(connected: bool) -> canvas_proto::display::DisplayInfo {
    canvas_proto::display::DisplayInfo {
        id: canvas_proto::device::DeviceId("fake:chione".into()),
        name: "GAMDIAS CHIONE Digital Display (fake)".into(),
        digits: 4,
        max_decimals: 1,
        modes: vec![
            canvas_proto::display::DisplayMode::Temperature,
            canvas_proto::display::DisplayMode::FanRpm,
        ],
        connected,
        blocked_by: None,
    }
}

#[async_trait::async_trait]
impl canvas_proto::traits::NumericDisplayAdapter for FakeNumericDisplay {
    fn name(&self) -> &'static str {
        "fake-display"
    }

    async fn connect(&mut self) -> Result<(), canvas_proto::traits::AdapterError> {
        self.connected = true;
        Ok(())
    }

    async fn disconnect(&mut self) -> Result<(), canvas_proto::traits::AdapterError> {
        self.connected = false;
        Ok(())
    }

    fn is_connected(&self) -> bool {
        self.connected
    }

    async fn discover(
        &mut self,
    ) -> Result<Vec<canvas_proto::display::DisplayInfo>, canvas_proto::traits::AdapterError> {
        Ok(vec![fake_display_info(self.connected)])
    }

    async fn write_value(
        &mut self,
        _device: &canvas_proto::device::DeviceId,
        _value: &canvas_proto::display::DisplayValue,
    ) -> Result<(), canvas_proto::traits::AdapterError> {
        Ok(())
    }

    fn write_interval_ms(&self) -> u32 {
        250
    }
}

impl canvas_adapters::resume::ResumeBehavior for FakeNumericDisplay {
    fn on_resume(&self) -> canvas_adapters::resume::OnResume {
        // In memory: a sleep resets nothing.
        canvas_adapters::resume::OnResume::NothingToRestore
    }
}

// --- Fake peripherals -------------------------------------------------------

/// A fake peripheral: the shape of a real adapter (`info` and `schema` come from the adapter
/// itself), with its settings held in memory (#243).
///
/// The transport is fake; the shape is not. The daemon's own `AttackSharkX6` and
/// `EightBitDoUltimate2` build the metadata and the property list, so the Peripherals view shows
/// the same sections, ranges and read-only keys as the real devices, and cannot drift from them.
/// A read answers with the values the fake holds and a write changes them: nothing is opened and
/// no HID report is sent.
///
/// A write is checked against the schema as the real adapters check it: a known key, a writable
/// key, and a value of the right kind inside its range, step or option list. The fake does not
/// model the device's own order rules or side effects (the X6 refusing a DPI write before a read,
/// a stage past the stage count, brightness off a static LED mode, the stage-count side effect;
/// the 8BitDo refusing paddle keys of an inactive profile), so a write the fake accepts can still
/// be refused by the real device. Modelling those would be a second copy of the device.
pub struct FakePeripheral {
    /// The adapter name the hub logs (`fake-attack-shark-x6`, ...).
    name: &'static str,
    info: canvas_proto::peripheral::PeripheralInfo,
    schema: canvas_proto::peripheral::PeripheralSchema,
    values: canvas_proto::props::Props,
    connected: bool,
    writes_enabled: bool,
    /// What the real adapter answers to `background_reads`, so fakes mode reads the fake mouse
    /// exactly when the daemon would read the real one (#567).
    background_reads: bool,
    /// The battery the fake last reported, as the real mouse's status events carry it (#937).
    /// The fake mouse holds one so the page can show it; the fake controller holds none.
    battery: Option<(Option<u8>, bool)>,
}

impl FakePeripheral {
    /// Builds the fake from a real adapter's own metadata and schema, with every property at the
    /// default its kind declares.
    fn from_adapter(
        name: &'static str,
        mut info: canvas_proto::peripheral::PeripheralInfo,
        schema: canvas_proto::peripheral::PeripheralSchema,
    ) -> Self {
        // Marked like the fake display, so a screenshot is never mistaken for the real device.
        info.name = format!("{} (fake)", info.name);
        let values = schema.properties().map(|def| (def.key.clone(), def.kind.default_value())).collect();
        Self {
            name,
            info,
            schema,
            values,
            connected: false,
            writes_enabled: false,
            background_reads: true,
            battery: None,
        }
    }

    /// The fake mouse, shaped like the Attack Shark X6.
    pub fn mouse() -> Self {
        let adapter = canvas_adapters::attack_shark_x6::AttackSharkX6::new();
        let mut fake = Self::from_adapter("fake-attack-shark-x6", adapter.info(), adapter.schema());
        fake.background_reads = crate::peripherals::Peripheral::background_reads(&adapter);
        fake.battery = Some((Some(83), false));
        fake
    }

    /// The fake controller, shaped like the 8BitDo Ultimate 2.
    pub fn controller() -> Self {
        let adapter = canvas_adapters::eightbitdo_ultimate2::EightBitDoUltimate2::new();
        let mut fake = Self::from_adapter("fake-eightbitdo-ultimate-2", adapter.info(), adapter.schema());
        fake.background_reads = crate::peripherals::Peripheral::background_reads(&adapter);
        fake
    }

    fn check_id(&self, device: &canvas_proto::device::DeviceId) -> Result<(), canvas_proto::traits::AdapterError> {
        if *device == self.info.id {
            Ok(())
        } else {
            Err(canvas_proto::traits::AdapterError::UnknownDevice(device.clone()))
        }
    }
}

/// The peripherals a fakes-mode daemon wires in (#243): one mouse with DPI stages and one
/// controller with its profiles, both held in memory.
pub fn fake_peripherals() -> Vec<Box<dyn crate::peripherals::Peripheral>> {
    vec![Box::new(FakePeripheral::mouse()), Box::new(FakePeripheral::controller())]
}

/// Checks one value against its kind, as the real adapters do: the right shape, inside the range,
/// on the step, or in the option list.
fn check_fake_value(
    def: &canvas_proto::props::PropertyDef,
    value: &canvas_proto::props::PropValue,
) -> Result<(), canvas_proto::traits::AdapterError> {
    use canvas_proto::props::{PropKind, PropValue};
    use canvas_proto::traits::AdapterError;
    let wrong = || {
        AdapterError::Protocol(format!(
            "{} does not take that kind of value. Pick another value.",
            def.label
        ))
    };
    match (&def.kind, value) {
        (PropKind::Number { min, max, step, .. }, PropValue::Number(number)) => {
            if *number < *min || *number > *max {
                return Err(AdapterError::Protocol(format!(
                    "{} is {number}; it takes {min} to {max}.",
                    def.label
                )));
            }
            if *step > 0.0 && ((*number - *min) / *step).fract() != 0.0 {
                return Err(AdapterError::Protocol(format!(
                    "{} is {number}; it takes steps of {step}.",
                    def.label
                )));
            }
            Ok(())
        }
        (PropKind::Number { .. }, _) => Err(wrong()),
        (PropKind::Bool { .. }, PropValue::Bool(_)) => Ok(()),
        (PropKind::Bool { .. }, _) => Err(wrong()),
        (PropKind::Choice { options, .. }, PropValue::Choice(choice)) => {
            if options.iter().any(|option| option == choice) {
                Ok(())
            } else {
                Err(AdapterError::Protocol(format!(
                    "{} does not offer that option. Pick one the page offers.",
                    def.label
                )))
            }
        }
        (PropKind::Choice { .. }, _) => Err(wrong()),
        (PropKind::Color { .. }, PropValue::Color(_)) => Ok(()),
        (PropKind::Color { .. }, _) => Err(wrong()),
        // The real adapters put no bounds on a hue or an angle, so neither does the fake.
        (PropKind::Hue { .. }, PropValue::Hue(_)) | (PropKind::Angle { .. }, PropValue::Angle(_)) => Ok(()),
        (PropKind::Hue { .. }, _) | (PropKind::Angle { .. }, _) => Err(wrong()),
    }
}

#[async_trait::async_trait]
impl canvas_proto::traits::PeripheralAdapter for FakePeripheral {
    fn name(&self) -> &'static str {
        self.name
    }

    async fn connect(&mut self) -> Result<(), canvas_proto::traits::AdapterError> {
        self.connected = true;
        Ok(())
    }

    async fn disconnect(&mut self) -> Result<(), canvas_proto::traits::AdapterError> {
        self.connected = false;
        Ok(())
    }

    fn is_connected(&self) -> bool {
        self.connected
    }

    async fn discover(
        &mut self,
    ) -> Result<Vec<canvas_proto::peripheral::PeripheralInfo>, canvas_proto::traits::AdapterError> {
        let mut info = self.info.clone();
        info.connected = self.connected;
        Ok(vec![info])
    }

    async fn describe(
        &mut self,
        device: &canvas_proto::device::DeviceId,
    ) -> Result<canvas_proto::peripheral::PeripheralSchema, canvas_proto::traits::AdapterError> {
        self.check_id(device)?;
        Ok(self.schema.clone())
    }

    async fn read_settings(
        &mut self,
        device: &canvas_proto::device::DeviceId,
    ) -> Result<canvas_proto::props::Props, canvas_proto::traits::AdapterError> {
        self.check_id(device)?;
        if !self.connected {
            return Err(canvas_proto::traits::AdapterError::NotConnected);
        }
        Ok(self.values.clone())
    }

    async fn write_settings(
        &mut self,
        device: &canvas_proto::device::DeviceId,
        props: &canvas_proto::props::Props,
    ) -> Result<(), canvas_proto::traits::AdapterError> {
        use canvas_proto::traits::AdapterError;
        self.check_id(device)?;
        if !self.connected {
            return Err(AdapterError::NotConnected);
        }
        if !self.writes_enabled {
            return Err(AdapterError::Unsupported(
                "Changes are off for this device. Turn on Change first.",
            ));
        }
        // Every key is checked before anything changes: a refused write changes nothing.
        for (key, value) in props {
            let Some(def) = self.schema.property(key) else {
                return Err(AdapterError::Protocol(
                    "This device has no setting with that name. Pick one the page offers.".to_string(),
                ));
            };
            if !self.schema.is_writable(key) {
                return Err(AdapterError::Protocol(format!(
                    "{} cannot be changed.",
                    def.label
                )));
            }
            check_fake_value(def, value)?;
        }
        for (key, value) in props {
            self.values.insert(key.clone(), value.clone());
        }
        Ok(())
    }

    fn writes_enabled(&self) -> bool {
        self.writes_enabled
    }
}

#[async_trait::async_trait]
impl crate::peripherals::Peripheral for FakePeripheral {
    fn set_config_writes(&mut self, on: bool) {
        self.writes_enabled = on;
    }

    fn background_reads(&self) -> bool {
        self.background_reads
    }

    /// The battery the fake holds, while it is connected: what the real mouse answers once
    /// its status events have reported one (#937). A closed fake is never asked.
    async fn battery(&mut self) -> Option<(Option<u8>, bool)> {
        if !self.connected {
            return None;
        }
        self.battery
    }
}

impl canvas_adapters::resume::ResumeBehavior for FakePeripheral {
    fn on_resume(&self) -> canvas_adapters::resume::OnResume {
        // Nothing to restore, like the real X6 and 8BitDo: neither device sets a mode when it
        // connects, and both store what the app writes. The fake does the same and holds its
        // values in memory, so a wake leaves them as they were and nothing is sent again.
        canvas_adapters::resume::OnResume::NothingToRestore
    }
}

// --- Gates -----------------------------------------------------------------
//
// Each predicate answers "may fakes mode touch the real thing?". Every one is
// `false` in fakes mode and `true` otherwise, so a unit test proves the gate
// and `main.rs` has no other place to decide.

/// May the daemon open the real service pipe?
pub fn real_pipe_enabled(fakes: bool) -> bool {
    !fakes
}

/// May the daemon launch the real OpenRGB server (or ask the service whether
/// it owns it)?
pub fn real_openrgb_launch_enabled(fakes: bool) -> bool {
    !fakes
}

/// May the daemon enumerate or open HID peripherals (mouse, controller)?
pub fn real_peripherals_enabled(fakes: bool) -> bool {
    !fakes
}

/// May the composite open the ROYUAN keyboard over HID?
pub fn real_keyboard_enabled(fakes: bool) -> bool {
    !fakes
}

/// May the daemon enumerate or open the CHIONE numeric display over HID?
pub fn real_display_enabled(fakes: bool) -> bool {
    !fakes
}

/// May the daemon capture the screen (Desktop Duplication) or audio (WASAPI)?
pub fn real_capture_enabled(fakes: bool) -> bool {
    !fakes
}

/// May the daemon run the power watcher (window, session/display notifications)?
pub fn real_power_watcher_enabled(fakes: bool) -> bool {
    !fakes
}

/// May the daemon run the SignalRGB conflict check (process/service snapshots)?
pub fn real_conflict_check_enabled(fakes: bool) -> bool {
    !fakes
}

/// May the first run read SignalRGB's registry and logs?
pub fn real_first_run_enabled(fakes: bool) -> bool {
    !fakes
}

// --- Fake fans --------------------------------------------------------------

/// The fake fan status: a fake NCT6687D-R with two headers and CPU/GPU/board
/// temperatures, so the Fans view shows curves and readings. The GPU
/// temperature is a fixed fake value, never an NVML read.
pub fn fake_fans_status() -> FansStatus {
    let header = |id: &str, label: &str, rpm: u32, pwm: u8, mode: FanMode| FanHeaderStatus {
        id: id.to_string(),
        label: label.to_string(),
        rpm: Some(rpm),
        pwm_percent: Some(pwm),
        mode,
        on_bios: false,
        override_reason: None,
        available: true,
        override_available: None,
    };
    FansStatus {
        hot_limits_rev: 0,
        profile_revs: Default::default(),
        chip_problem: None,
        chip_checked: true,
        gpu_fans_without_board: false,
        read_only: false,
        newer_files: Default::default(),
        test: None,
        can_test: false,
        chip: Some("NCT6687D-R @ 0xA20 (fake)".into()),
        hardware_watchdog: Some(false),
        headers: vec![
            header(
                "cpu_fan",
                "CPU fan",
                1200,
                40,
                FanMode::Curve {
                    source: TempSource::Cpu,
                    points: vec![
                        canvas_proto::fans::CurvePoint { temp_c: 30.0, percent: 30 },
                        canvas_proto::fans::CurvePoint { temp_c: 70.0, percent: 100 },
                    ],
                },
            ),
            header("sys_fan1", "System fan 1", 900, 50, FanMode::Bios),
        ],
        temps: vec![
            TempReading { source: TempSource::Cpu, label: "CPU (fake)".into(), celsius: Some(42.5) },
            TempReading { source: TempSource::Gpu, label: "GPU (fake)".into(), celsius: Some(55.0) },
            TempReading {
                source: TempSource::Board("board_temp1".into()),
                label: "Board (fake)".into(),
                celsius: Some(33.0),
            },
        ],
        active_profile: "Default".into(),
        profiles: vec!["Default".into(), "Quiet".into()],
        floor_percent: canvas_proto::fans::DEFAULT_FLOOR_PERCENT,
        // The automatic limits a 7800X3D would get (#130), so the editor draws its hot line.
        hot: [HotKind::Cpu, HotKind::Gpu, HotKind::Board]
            .into_iter()
            .map(|k| {
                let rated = (k == HotKind::Cpu).then_some(89.0);
                canvas_proto::fans::hot_limit_status(k, &canvas_proto::fans::HotLimits::default(), rated)
            })
            .collect(),
    }
}

/// The graphics card's two fans, all a PC without a motherboard fan chip has.
fn fake_graphics_headers() -> Vec<FanHeaderStatus> {
    [("gpu_fan1", "GPU fan 1"), ("gpu_fan2", "GPU fan 2")]
        .into_iter()
        .map(|(id, label)| FanHeaderStatus {
            id: id.to_string(),
            label: label.to_string(),
            rpm: None,
            pwm_percent: Some(30),
            mode: FanMode::Bios,
            on_bios: true,
            override_reason: None,
            available: true,
            override_available: None,
        })
        .collect()
}

/// The fans config the fake service holds: the modes [`fake_fans_status`] reports, in the Default
/// profile, so a hot-limit PUT in fakes mode keeps them (issue #295).
pub fn fake_fans_file() -> canvas_proto::config::FansFile {
    let mut config = canvas_proto::config::FansFile::default();
    for header in fake_fans_status().headers {
        config.profiles[0].headers.insert(header.id, header.mode);
    }
    config
}

/// An in-process fake of the service pipe: answers `Hello`, `OpenRgbState` and `GetFanConfig` from
/// the fakes, and `Ok` for everything else. The fan writes change the config it holds, and
/// `FanStatus` is built from that config, as in the real service: the daemon reads the status
/// again after every fan write (#831), so a fixed answer would undo the change on screen. Never
/// opens `\\.\pipe\canvas-rgb-svc`.
pub struct FakePipeLink {
    config: std::sync::Mutex<canvas_proto::config::FansFile>,
    /// The owner's word per header (`SetHeaderAvailability`).
    availability: std::sync::Mutex<std::collections::BTreeMap<String, bool>>,
    /// Test-only: `CANVAS_RGB_FAKE_SAFE_START` makes this fake service answer the start
    /// `Hello` with Safe / Unclean, so a screenshot run can show the safe-start surfaces.
    /// It never reaches the real service or any hardware.
    safe: bool,
    /// Test-only: `CANVAS_RGB_FAKE_NO_BOARD_CHIP` makes this fake a PC whose only fans are the
    /// graphics card's (issue #925).
    no_board_chip: bool,
    gpu_fans_without_board: std::sync::atomic::AtomicBool,
}

impl Default for FakePipeLink {
    fn default() -> Self {
        Self {
            config: std::sync::Mutex::new(fake_fans_file()),
            availability: Default::default(),
            safe: std::env::var_os("CANVAS_RGB_FAKE_SAFE_START").is_some(),
            no_board_chip: std::env::var_os("CANVAS_RGB_FAKE_NO_BOARD_CHIP").is_some(),
            gpu_fans_without_board: Default::default(),
        }
    }
}

impl FakePipeLink {
    /// [`fake_fans_status`] with what the fan writes changed since.
    fn fans_shown(&self) -> FansStatus {
        let config = self.config.lock().unwrap();
        let availability = self.availability.lock().unwrap();
        let mut status = fake_fans_status();
        let on = self.gpu_fans_without_board.load(std::sync::atomic::Ordering::Relaxed);
        status.gpu_fans_without_board = on;
        if self.no_board_chip {
            status.chip = Some("NVML 2 fans (fake)".into());
            status.chip_problem = Some(canvas_proto::fans::ChipProblem::PawnIoUnavailable);
            status.headers = fake_graphics_headers();
            status.temps.retain(|t| t.source == TempSource::Gpu);
        }
        let active = config.profiles.iter().find(|p| p.name == config.active_profile);
        for header in &mut status.headers {
            header.mode = active.and_then(|p| p.headers.get(&header.id)).cloned().unwrap_or(FanMode::Bios);
            if let FanMode::Fixed { percent } = &header.mode {
                header.pwm_percent = Some(*percent);
            }
            header.override_available = availability.get(&header.id).copied();
            header.available = header.override_available.unwrap_or(true);
            if self.no_board_chip {
                if !on {
                    // The sentence the real service writes (`no_board_chip_reason`).
                    header.override_reason = Some("The fan driver (PawnIO) is missing or did not load, so graphics fans stay on automatic. An advanced setting can control them without it.".into());
                }
                header.on_bios = !on || header.mode == FanMode::Bios;
            }
        }
        status.active_profile = config.active_profile.clone();
        status.profiles = config.profiles.iter().map(|p| p.name.clone()).collect();
        status.profile_revs = config.profiles.iter().map(|p| (p.name.clone(), p.rev)).collect();
        for row in &mut status.hot {
            *row = canvas_proto::fans::hot_limit_status(row.kind, &config.hot_limits, row.rated_max_c);
        }
        status
    }

    /// The fan writes, with the refusals and the revs of the real service (`FanController` in
    /// `crates/canvas-svc/src/fans.rs`).
    fn write_fans(&self, request: &PipeRequest) -> Result<(), (&'static str, String)> {
        use canvas_proto::api::error_codes::{CONFLICT, NOT_FOUND, VALIDATION};
        let ids = if self.no_board_chip { fake_graphics_headers() } else { fake_fans_status().headers };
        let known = |header: &String| match ids.iter().any(|h| h.id == *header) {
            true => Ok(()),
            false => Err((VALIDATION, format!("unknown header {header}"))),
        };
        let mut config = self.config.lock().unwrap();
        let config = &mut *config;
        match request {
            PipeRequest::SetGpuFansWithoutBoard { enabled } => {
                self.gpu_fans_without_board.store(*enabled, std::sync::atomic::Ordering::Relaxed);
            }
            PipeRequest::SetHeaderMode { header, mode } => {
                known(header)?;
                let active = &config.active_profile;
                if let Some(profile) = config.profiles.iter_mut().find(|p| p.name == *active) {
                    profile.headers.insert(header.clone(), mode.clone());
                    profile.rev = profile.rev.saturating_add(1);
                }
            }
            PipeRequest::SetHeaderAvailability { header, available } => {
                known(header)?;
                let mut availability = self.availability.lock().unwrap();
                match available {
                    Some(word) => availability.insert(header.clone(), *word),
                    None => availability.remove(header),
                };
            }
            PipeRequest::SetProfile { name } => {
                if !config.profiles.iter().any(|p| p.name == *name) {
                    return Err((NOT_FOUND, format!("no profile named {name}")));
                }
                config.active_profile = name.clone();
            }
            PipeRequest::PutProfile { profile } => {
                profile.headers.keys().try_for_each(known)?;
                match config.profiles.iter_mut().find(|p| p.name == profile.name) {
                    Some(saved) => *saved = FanProfile { rev: saved.rev.saturating_add(1), ..profile.clone() },
                    None => config.profiles.push(FanProfile { rev: 1, ..profile.clone() }),
                }
            }
            PipeRequest::DeleteProfile { name } => {
                if !config.profiles.iter().any(|p| p.name == *name) {
                    return Err((NOT_FOUND, format!("no fan profile named {name:?}")));
                }
                if *name == config.active_profile {
                    return Err((CONFLICT, format!("{name:?} is the active profile; switch to another one first")));
                }
                config.profiles.retain(|p| p.name != *name);
            }
            _ => {}
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl crate::pipe_client::PipeLink for FakePipeLink {
    async fn exchange(&self, request: &PipeRequest) -> Result<PipeResponse, crate::pipe_client::PipeError> {
        match request {
            PipeRequest::Hello { .. } => Ok(PipeResponse::Hello {
                protocol: canvas_proto::pipe::PROTOCOL_VERSION,
                service_version: "fake".into(),
                start_mode: if self.safe {
                    canvas_proto::api::SafeStartMode::Safe
                } else {
                    canvas_proto::api::SafeStartMode::Normal
                },
                last_exit: if self.safe {
                    canvas_proto::api::LastExit::Unclean
                } else {
                    canvas_proto::api::LastExit::Unknown
                },
                safe_start: None,
            }),
            PipeRequest::FanStatus => Ok(PipeResponse::FanStatus { status: self.fans_shown() }),
            PipeRequest::OpenRgbState => Ok(PipeResponse::OpenRgb {
                state: canvas_proto::pipe::OpenRgbServerState::Running,
                port: fake_openrgb_port(),
            }),
            PipeRequest::GetFanConfig => Ok(PipeResponse::FanConfig {
                config: self.config.lock().unwrap().clone(),
            }),
            PipeRequest::SetHeaderMode { .. }
            | PipeRequest::SetHeaderAvailability { .. }
            | PipeRequest::SetGpuFansWithoutBoard { .. }
            | PipeRequest::SetProfile { .. }
            | PipeRequest::PutProfile { .. }
            | PipeRequest::DeleteProfile { .. } => Ok(match self.write_fans(request) {
                Ok(()) => PipeResponse::Ok,
                Err((code, message)) => PipeResponse::Error { code: code.into(), message },
            }),
            PipeRequest::PutFanConfig { config } => {
                *self.config.lock().unwrap() = config.clone();
                Ok(PipeResponse::Ok)
            }
            _ => Ok(PipeResponse::Ok),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[tokio::test]
    async fn the_safe_fake_service_answers_the_start_hello_in_safe_mode() {
        use crate::pipe_client::PipeLink;
        let link = FakePipeLink { safe: true, ..FakePipeLink::default() };
        let reply = link.exchange(&PipeRequest::Hello { protocol: 1, daemon_pid: 1 }).await.unwrap();
        assert!(matches!(
            reply,
            PipeResponse::Hello { start_mode: canvas_proto::api::SafeStartMode::Safe,
                last_exit: canvas_proto::api::LastExit::Unclean, .. }
        ), "{reply:?}");
    }

    /// The daemon reads the status again after every fan write, so the fake has to show the write.
    #[tokio::test]
    async fn the_fake_status_shows_every_fan_write() {
        use crate::pipe_client::PipeLink;
        let link = FakePipeLink::default();
        assert_eq!(link.fans_shown().headers, fake_fans_status().headers, "nothing written: the plain fakes");
        let send = |request: PipeRequest| {
            let link = &link;
            async move { link.exchange(&request).await.unwrap() }
        };
        let fixed = FanMode::Fixed { percent: 60 };
        send(PipeRequest::SetHeaderMode { header: "sys_fan1".into(), mode: fixed.clone() }).await;
        send(PipeRequest::SetHeaderAvailability { header: "cpu_fan".into(), available: Some(false) }).await;
        let night = FanProfile { name: "Night".into(), rev: 4, headers: Default::default() };
        send(PipeRequest::PutProfile { profile: night }).await;
        let status = link.fans_shown();
        assert_eq!((&status.headers[1].mode, status.headers[1].pwm_percent), (&fixed, Some(60)));
        assert_eq!((status.headers[0].available, status.headers[0].override_available), (false, Some(false)));
        assert_eq!((status.profiles.last().unwrap().as_str(), status.profile_revs["Night"]), ("Night", 1), "the service sets the rev");
        assert_eq!(status.profile_revs["Default"], 1, "a header write is a change to the active profile");

        send(PipeRequest::SetProfile { name: "Night".into() }).await;
        assert_eq!(link.fans_shown().active_profile, "Night");
        let refused = send(PipeRequest::DeleteProfile { name: "Night".into() }).await;
        assert!(matches!(refused, PipeResponse::Error { .. }), "the active profile stays: {refused:?}");
        send(PipeRequest::SetProfile { name: "Default".into() }).await;
        assert_eq!(send(PipeRequest::DeleteProfile { name: "Night".into() }).await, PipeResponse::Ok);
        assert!(!link.fans_shown().profiles.contains(&"Night".to_string()));

        let before = link.fans_shown();
        for unknown in [
            PipeRequest::SetHeaderMode { header: "nope".into(), mode: FanMode::Bios },
            PipeRequest::SetHeaderAvailability { header: "nope".into(), available: Some(true) },
            PipeRequest::SetProfile { name: "Nope".into() },
            PipeRequest::DeleteProfile { name: "Nope".into() },
        ] {
            let answer = send(unknown.clone()).await;
            assert!(matches!(answer, PipeResponse::Error { .. }), "{unknown:?}: {answer:?}");
        }
        assert_eq!(link.fans_shown(), before, "a refused write changes nothing");
    }

    #[test]
    fn fakes_mode_skips_every_real_touchpoint() {
        // Each gate: fakes mode must not touch the real thing; normal mode must.
        assert!(!real_pipe_enabled(true), "fakes mode never opens the service pipe");
        assert!(real_pipe_enabled(false));
        assert!(!real_openrgb_launch_enabled(true), "fakes mode never launches the real OpenRGB");
        assert!(real_openrgb_launch_enabled(false));
        assert!(!real_peripherals_enabled(true), "fakes mode never opens HID peripherals");
        assert!(real_peripherals_enabled(false));
        assert!(!real_keyboard_enabled(true), "fakes mode never opens the ROYUAN keyboard");
        assert!(real_keyboard_enabled(false));
        assert!(!real_display_enabled(true), "fakes mode never opens the CHIONE display");
        assert!(real_display_enabled(false));
        assert!(!real_capture_enabled(true), "fakes mode never captures screen or audio");
        assert!(real_capture_enabled(false));
        assert!(!real_power_watcher_enabled(true), "fakes mode never runs the power watcher");
        assert!(real_power_watcher_enabled(false));
        assert!(!real_conflict_check_enabled(true), "fakes mode never checks for SignalRGB");
        assert!(real_conflict_check_enabled(false));
        assert!(!real_first_run_enabled(true), "fakes mode never reads SignalRGB's registry/logs");
        assert!(real_first_run_enabled(false));
    }

    #[test]
    fn the_fakes_flag_is_parsed_and_unknown_in_release() {
        let args = vec!["canvas-rgbd".to_string(), "--fakes".to_string()];
        let parsed = parse_fakes_mode(&args);
        #[cfg(debug_assertions)]
        assert_eq!(parsed, Ok(true));
        #[cfg(not(debug_assertions))]
        assert!(parsed.is_err(), "a release build must reject --fakes");
        assert_eq!(parse_fakes_mode(&["canvas-rgbd".to_string()]), Ok(false));
    }

    #[test]
    fn fakes_support_matches_the_build_kind() {
        assert_eq!(fakes_supported(), cfg!(debug_assertions));
    }

    #[test]
    fn only_fakes_mode_or_a_debug_test_leaves_the_fixed_openrgb_port() {
        let real = canvas_proto::consts::OPENRGB_PORT;
        assert_eq!(openrgb_port_with(false, true, None), real);
        assert_eq!(openrgb_port_with(false, false, Some("16800")), real, "a release build has no test port");
        assert_eq!(openrgb_port_with(false, true, Some("16800")), 16800);
        assert_eq!(openrgb_port_with(false, true, Some("6742")), FAKE_OPENRGB_PORT);
        assert_eq!(openrgb_port_with(true, true, None), FAKE_OPENRGB_PORT);
    }

    #[test]
    fn a_fake_openrgb_port_is_never_a_real_port() {
        assert_eq!(fake_openrgb_port_from(None), FAKE_OPENRGB_PORT);
        assert_eq!(fake_openrgb_port_from(Some("16742")), 16742);
        assert_eq!(fake_openrgb_port_from(Some("6742")), FAKE_OPENRGB_PORT, "never the real OpenRGB port");
        assert_eq!(fake_openrgb_port_from(Some("9430")), FAKE_OPENRGB_PORT, "never the real API port");
        assert_eq!(fake_openrgb_port_from(Some("19430")), FAKE_OPENRGB_PORT, "never the test API port");
        assert_eq!(fake_openrgb_port_from(Some("0")), FAKE_OPENRGB_PORT);
        assert_eq!(fake_openrgb_port_from(Some("abc")), FAKE_OPENRGB_PORT);
        assert_ne!(FAKE_OPENRGB_PORT, canvas_proto::consts::OPENRGB_PORT);
    }

    #[test]
    fn a_capture_port_is_never_a_real_port() {
        assert_eq!(capture_port_from(None), CAPTURE_PORT_DEFAULT);
        assert_eq!(capture_port_from(Some("4310")), 4310);
        assert_eq!(capture_port_from(Some("6742")), CAPTURE_PORT_DEFAULT, "never the real OpenRGB port");
        assert_eq!(capture_port_from(Some("9430")), CAPTURE_PORT_DEFAULT, "never the real API port");
        assert_eq!(capture_port_from(Some("19430")), CAPTURE_PORT_DEFAULT, "never the test API port");
        assert_eq!(capture_port_from(Some("16742")), CAPTURE_PORT_DEFAULT, "never the fake OpenRGB port");
        assert_eq!(capture_port_from(Some("0")), CAPTURE_PORT_DEFAULT);
        assert_eq!(capture_port_from(Some("abc")), CAPTURE_PORT_DEFAULT);
        assert_ne!(CAPTURE_PORT_DEFAULT, canvas_proto::consts::API_PORT);
        assert_ne!(CAPTURE_PORT_DEFAULT, canvas_proto::consts::OPENRGB_PORT);
    }

    #[test]
    fn the_capture_origin_is_the_loopback_capture_port() {
        assert_eq!(capture_origin_from(4310), "http://127.0.0.1:4310");
    }

    #[test]
    fn the_capture_origin_is_accepted_only_in_fakes_on_the_test_port_in_debug() {
        let origin = capture_origin_from(CAPTURE_PORT_DEFAULT);
        // The allowed case: fakes mode, debug build, on the debug test port.
        assert!(capture_origin_allowed_with(true, true, true, CAPTURE_PORT_DEFAULT, &origin));
        assert!(capture_origin_allowed_with(true, true, true, CAPTURE_PORT_DEFAULT, "HTTP://127.0.0.1:4310"));
        // Release builds: never (first of the three cases).
        assert!(!capture_origin_allowed_with(true, true, false, CAPTURE_PORT_DEFAULT, &origin), "a release build never accepts the capture origin");
        // Non-fakes debug runs: never (second case).
        assert!(!capture_origin_allowed_with(false, true, true, CAPTURE_PORT_DEFAULT, &origin), "a non-fakes debug run never accepts the capture origin");
        // Fakes mode off the test port: never (third case).
        assert!(!capture_origin_allowed_with(true, false, true, CAPTURE_PORT_DEFAULT, &origin), "off the debug test port the capture origin is refused");
        // A different origin or port: never.
        assert!(!capture_origin_allowed_with(true, true, true, CAPTURE_PORT_DEFAULT, "https://evil.example"));
        assert!(!capture_origin_allowed_with(true, true, true, CAPTURE_PORT_DEFAULT, "http://127.0.0.1:9999"));
        assert!(!capture_origin_allowed_with(true, true, true, CAPTURE_PORT_DEFAULT, "http://localhost:4310"));
        assert!(!capture_origin_allowed_with(true, true, true, CAPTURE_PORT_DEFAULT, ""));
    }

    #[test]
    fn the_real_home_is_refused_and_a_test_home_is_accepted() {
        let real = PathBuf::from(r"C:\test-user\AppData\Roaming\canvas-rgb");
        let machine = PathBuf::from(r"C:\ProgramData\canvas-rgb");
        assert!(validate_fakes_home(None, &real, &machine).is_err(), "no home env: refuse");
        assert!(validate_fakes_home(Some(Path::new("")), &real, &machine).is_err(), "empty home: refuse");
        assert!(validate_fakes_home(Some(&real), &real, &machine).is_err(), "the real home: refuse");
        assert!(
            validate_fakes_home(Some(Path::new(r"C:\test-user\AppData\Roaming\canvas-rgb\")), &real, &machine)
                .is_err(),
            "the real home with a trailing slash: refuse"
        );
        assert!(validate_fakes_home(Some(&machine), &real, &machine).is_err(), "the real machine dir: refuse");
        let test = PathBuf::from(r"C:\work\canvas-rgb\.build\fake-home");
        assert_eq!(validate_fakes_home(Some(&test), &real, &machine), Ok(test));
    }

    /// Fakes mode has one in-memory display to show and drive, shaped like the CHIONE.
    #[tokio::test]
    async fn the_fake_display_is_found_connects_and_takes_writes() {
        use canvas_proto::traits::NumericDisplayAdapter;
        let mut display = FakeNumericDisplay::default();
        assert!(!display.is_connected());
        let found = display.discover().await.expect("discover");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "GAMDIAS CHIONE Digital Display (fake)");
        assert!(found[0].name.contains("(fake)"), "never mistaken for the real device");
        display.connect().await.expect("connect");
        assert!(display.is_connected());
        let value = canvas_proto::display::DisplayValue {
            value: Some(42.5),
            decimals: 1,
            unit: canvas_proto::display::DisplayUnit::Celsius,
            mode: canvas_proto::display::DisplayMode::Temperature,
            blink: false,
        };
        display.write_value(&found[0].id, &value).await.expect("write");
        display.disconnect().await.expect("disconnect");
        assert!(!display.is_connected());
    }

    #[test]
    fn every_spelling_of_the_real_home_is_refused() {
        let real = PathBuf::from(r"C:\test-user\AppData\Roaming\canvas-rgb");
        let machine = PathBuf::from(r"C:\ProgramData\canvas-rgb");
        for (spelling, why) in [
            (r"c:\TEST-USER\appdata\roaming\CANVAS-RGB", "another case"),
            (r"\\?\C:\test-user\AppData\Roaming\canvas-rgb", "the verbatim prefix"),
            (r"C:\test-user\AppData\Roaming\canvas-rgb\effects", "a folder inside it"),
            (r"C:\test-user\AppData\Roaming", "a folder holding it"),
            (r"C:\ProgramData\canvas-rgb\logs", "a folder inside the machine folder"),
            (r"C:/test-user/AppData/Roaming/canvas-rgb", "forward slashes"),
        ] {
            assert!(
                validate_fakes_home(Some(Path::new(spelling)), &real, &machine).is_err(),
                "{why}: {spelling} must be refused"
            );
        }
        #[cfg(windows)]
        assert!(
            validate_fakes_home(Some(Path::new(r"\\localhost\C$\work\fake-home")), &real, &machine).is_err(),
            "a UNC share is refused"
        );
    }

    /// A junction pointing at the real folder is resolved and refused.
    #[cfg(windows)]
    #[test]
    fn a_junction_to_the_real_home_is_refused() {
        let base = std::env::temp_dir().join(format!("canvas-fakes-junction-{}", std::process::id()));
        let real = base.join("real-canvas-rgb");
        let link = base.join("looks-like-a-test-home");
        let machine = base.join("machine");
        std::fs::create_dir_all(&real).expect("make the stand-in real folder");
        // token: the test runner's own, non-elevated; mklink /J needs no elevation.
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&real)
            .output()
            .expect("run mklink");
        assert!(made.status.success(), "mklink /J failed: {}", String::from_utf8_lossy(&made.stderr));
        let refused = validate_fakes_home(Some(&link), &real, &machine);
        let _ = std::fs::remove_dir(&link);
        let _ = std::fs::remove_dir_all(&base);
        assert!(refused.is_err(), "a junction to the real home must be refused");
    }

    #[test]
    fn the_test_port_must_be_set_and_never_a_service_port() {
        assert!(validate_test_port(None).is_err(), "no test port: refuse, or 9430 would be taken");
        assert!(validate_test_port(Some(canvas_proto::consts::API_PORT)).is_err());
        assert!(validate_test_port(Some(canvas_proto::consts::OPENRGB_PORT)).is_err());
        assert!(validate_test_port(Some(fake_openrgb_port())).is_err());
        assert_eq!(validate_test_port(Some(19430)), Ok(19430));
    }

    #[test]
    fn path_normalisation_collapses_dots() {
        let a = normalize(Path::new(r"C:\a\b\..\c"));
        let b = normalize(Path::new(r"C:\a\c"));
        assert_eq!(a, b);
        assert!(is_real_home(Path::new(r"C:\a\c"), Path::new(r"C:\a\c"), Path::new(r"C:\m")));
        assert!(!is_real_home(Path::new(r"C:\a\c"), Path::new(r"C:\a\d"), Path::new(r"C:\m")));
    }

    #[test]
    fn the_fake_fans_show_curves_and_readings() {
        let status = fake_fans_status();
        assert!(status.chip.as_deref().unwrap().contains("fake"));
        assert!(!status.headers.is_empty());
        assert!(status.headers.iter().any(|h| matches!(h.mode, FanMode::Curve { .. })));
        assert!(status.headers.iter().all(|h| h.rpm.is_some()));
        assert!(status.temps.iter().all(|t| t.celsius.is_some()));
        assert_eq!(status.profiles, vec!["Default", "Quiet"]);
    }

    #[tokio::test]
    async fn the_fake_pipe_answers_without_touching_the_real_pipe() {
        use crate::pipe_client::PipeLink;
        let link = FakePipeLink::default();
        let hello = link
            .exchange(&PipeRequest::Hello { protocol: 1, daemon_pid: 1 })
            .await
            .expect("the fake pipe answers hello");
        assert!(matches!(hello, PipeResponse::Hello { .. }));
        let fans = link.exchange(&PipeRequest::FanStatus).await.expect("the fake pipe answers fans");
        match fans {
            PipeResponse::FanStatus { status } => assert!(!status.headers.is_empty()),
            other => panic!("expected fan status, got {other:?}"),
        }
        let openrgb = link.exchange(&PipeRequest::OpenRgbState).await.expect("the fake pipe answers openrgb");
        match openrgb {
            PipeResponse::OpenRgb { port, .. } => assert_eq!(port, fake_openrgb_port()),
            other => panic!("expected openrgb state, got {other:?}"),
        }
    }

    /// Issue #295: the fakes mode answers `GetFanConfig` from the config it holds, so a hot-limit
    /// PUT in fakes mode starts from the modes the fake service already has and keeps them.
    #[tokio::test]
    async fn the_fake_pipe_holds_a_fans_config_the_whole_config_push_starts_from() {
        use crate::pipe_client::PipeLink;
        let link = FakePipeLink::default();
        let curve = fake_fans_file().profiles[0].headers.get("cpu_fan").cloned();
        assert!(matches!(curve, Some(canvas_proto::fans::FanMode::Curve { .. })), "the fake service starts with a curve: {curve:?}");

        link.exchange(&PipeRequest::SetHeaderMode {
            header: "cpu_fan".into(),
            mode: canvas_proto::fans::FanMode::Fixed { percent: 55 },
        })
        .await
        .expect("the fake pipe takes a header mode");
        let mut next = match link.exchange(&PipeRequest::GetFanConfig).await.expect("the fake pipe answers its config") {
            PipeResponse::FanConfig { config } => config,
            other => panic!("expected a fan config, got {other:?}"),
        };
        assert_eq!(
            next.profiles[0].headers.get("cpu_fan"),
            Some(&canvas_proto::fans::FanMode::Fixed { percent: 55 }),
            "the mode set through SetHeaderMode is in the config the fake service holds"
        );

        next.hot_limits.cpu_c = Some(70.0);
        link.exchange(&PipeRequest::PutFanConfig { config: next.clone() })
            .await
            .expect("the fake pipe takes a whole config");
        match link.exchange(&PipeRequest::GetFanConfig).await.expect("the fake pipe answers its config") {
            PipeResponse::FanConfig { config } => {
                assert_eq!(config.hot_limits.cpu_c, Some(70.0), "a whole-config push replaces the fake's config");
                assert_eq!(
                    config.profiles[0].headers.get("cpu_fan"),
                    Some(&canvas_proto::fans::FanMode::Fixed { percent: 55 }),
                    "the push kept the mode the fake service had"
                );
            }
            other => panic!("expected a fan config, got {other:?}"),
        }
    }
}
