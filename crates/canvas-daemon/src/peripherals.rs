//! The peripherals: the mouse and the game controller canvas-rgb can read and configure.
//!
//! A peripheral is a device with settings and no lights of its own. The daemon never opens one
//! it was not told to: the vendor app may own it, and both would write the same device. What
//! the daemon may do with a device is saved per device id in `peripherals.json` (spine:
//! `routes::PERIPHERAL_ACCESS`):
//!
//! - `reads`: open the device and read its settings. A read may send the device a request that
//!   changes no setting.
//! - `writes`: send config writes. It needs `reads`: a write patches what the device last
//!   reported.
//!
//! Both are off until the owner turns them on. A device that is not in `peripherals.json` has
//! both off, so it is enumerated and never opened.
//!
//! The enumeration never opens anything: the adapters read the HID metadata of the machine and
//! do no I/O on the device itself. The list (`GET /peripherals`) opens one kind of device: one
//! with reads on that comes and goes by itself ([`Peripheral::reopens_when_listed`]). The hub
//! asks an adapter who owns a device with `describe`, which is metadata only too, so the device that is opened is always
//! the one the owner asked for.
//!
//! # Opening the view reads nothing (#127)
//!
//! A settings read holds a receiver's firmware in blocking HID calls for seconds, and the
//! pointer stalls while it does (issue #7: 200-250 ms gaps). So the daemon answers every plain
//! `GET /peripherals/{id}` from values it keeps, never from the device: the kept values are
//! loaded from `peripheral-values.json` on start, so also the first open after a restart reads
//! nothing. A device is read only:
//!
//! - through `?fresh=true`, the person's own **Read again** (the one stall they ask for);
//! - in the background, and only after Windows reports no keyboard or mouse input for
//!   [`PERIPHERAL_IDLE_READ_S`], when the kept values are missing or older than [`KEPT_STALE`].
//!   An adapter can opt out with [`Peripheral::background_reads`]: the Attack Shark X6 does, so
//!   it is read only by **Read again** (#567).
//!
//! A background read that fails waits (1 minute, doubling to 30) before the next try, so a
//! mouse that is off or held by its vendor app is not polled every second. The wait ends when a
//! read works or the person presses **Read again**.
//!
//! The idle question goes through [`InputIdle`], so a test drives it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use std::sync::{Arc, Mutex as StdMutex};

use canvas_adapters::attack_shark_x6::AttackSharkX6;
use canvas_adapters::ReadSink;
use canvas_proto::device::DeviceId;
use canvas_proto::peripheral::{
    ConnectionKind, PeripheralAccess, PeripheralInfo, PeripheralSchema, ReadProgress, ReadStage,
};
use canvas_proto::props::Props;
use canvas_proto::traits::{AdapterError, PeripheralAdapter};

use crate::state::App;

/// The file the access settings live in, next to `displays.json` and `layouts.json`.
pub const PERIPHERALS_FILE: &str = "peripherals.json";
/// The schema version of `peripherals.json`.
pub const PERIPHERALS_SCHEMA: u32 = 1;

/// The enumeration the routes report is cached this long, so a page that polls does not
/// enumerate on every request.
pub const DISCOVERY_CACHE: Duration = Duration::from_secs(5);

/// The file the kept values live in, next to `peripherals.json`. They survive a restart, so the
/// first open after one reads nothing (#127).
pub const KEPT_VALUES_FILE: &str = "peripheral-values.json";
/// The format of `peripheral-values.json`, stored in the file as `format`. It is a number of
/// its own, not the app version: an update keeps the values, and the number moves only when
/// the file's shape or the meaning of a stored value changes.
pub const KEPT_FORMAT: u32 = 1;
/// Kept values older than this are refreshed in the background, once the person is idle.
pub const KEPT_STALE: Duration = Duration::from_secs(30 * 60);
/// How long Windows must report no keyboard or mouse input before a background read (#127).
pub const PERIPHERAL_IDLE_READ_S: u64 = 10;
/// How long a device waits after its first failed background read. Each further failure doubles
/// it, up to [`BACKOFF_CAP_FACTOR`] times this (30 minutes).
pub const BACKOFF_BASE: Duration = Duration::from_secs(60);
/// The longest wait between background reads of a failing device, as a multiple of the base.
pub const BACKOFF_CAP_FACTOR: u32 = 30;

/// The message the detail carries when the values are missing because reads are off.
pub const READS_OFF: &str = "Reads are off for this device.";
/// The message the detail carries when reads are on but the device has not been read yet: no
/// read happens on a view open (#127).
pub const NOT_READ_YET: &str = "The device's settings have not been read yet.";

/// What Windows says about the person's keyboard and mouse.
///
/// The daemon reads a device only while this says the person is away, so a read's stall lands
/// on an idle mouse. It is a trait so the tests drive it instead of the real clock.
pub trait InputIdle: Send + Sync {
    /// How long it has been since the last keyboard or mouse input.
    fn idle_for(&self) -> Duration;
}

/// A closure is an [`InputIdle`] too, which the tests use to step the clock.
impl<F> InputIdle for F
where
    F: Fn() -> Duration + Send + Sync,
{
    fn idle_for(&self) -> Duration {
        self()
    }
}

/// How long Windows has reported no keyboard or mouse input, for a caller that wants a function
/// (the ring adapter's idle gate takes one).
pub fn windows_idle_for() -> Duration {
    WindowsInputIdle.idle_for()
}

/// The real input clock: `GetLastInputInfo` from user32.
#[derive(Debug, Default)]
pub struct WindowsInputIdle;

impl InputIdle for WindowsInputIdle {
    fn idle_for(&self) -> Duration {
        #[cfg(windows)]
        {
            use windows::Win32::System::SystemInformation::GetTickCount;
            use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
            let mut info = LASTINPUTINFO {
                cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
                dwTime: 0,
            };
            // SAFETY: `info` is a valid, writable LASTINPUTINFO whose cbSize is its own size.
            let ok = unsafe { GetLastInputInfo(&mut info) };
            if ok.as_bool() {
                // Both calls count milliseconds since boot in 32 bits: the wrapping difference
                // is the idle time and stays right across the 49-day tick wrap.
                let idle_ms = unsafe { GetTickCount() }.wrapping_sub(info.dwTime);
                return Duration::from_millis(u64::from(idle_ms));
            }
            // A failed call must never look like an idle person: zero forbids every read.
            Duration::ZERO
        }
        #[cfg(not(windows))]
        {
            Duration::ZERO
        }
    }
}

/// `peripheral-values.json`: the values the daemon keeps for each device, so a restart answers
/// the first open without touching the device (#127).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct KeptValuesFile {
    /// [`KEPT_FORMAT`] when the file was written. Another number means another shape.
    pub format: u32,
    /// The kept values per device id.
    #[serde(default)]
    pub devices: BTreeMap<String, KeptValues>,
}

/// One device's kept values.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct KeptValues {
    /// The adapter that owns the device, e.g. `attack-shark-x6`.
    pub adapter: String,
    /// Milliseconds since the Unix epoch when the device was last read. A write merged into
    /// the values leaves it alone: it says when the device was last read, not last touched.
    pub read_at_ms: u64,
    /// Which connection these values were read over (#1155). Absent in older files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_from: Option<ConnectionKind>,
    /// The mode the device was in when these values were read, for a device that has modes
    /// (#1205). Absent in older files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// The values, keyed by property key.
    pub values: Props,
}

/// The kept values file's path in `home`.
fn kept_values_path(home: &Path) -> PathBuf {
    home.join(KEPT_VALUES_FILE)
}

/// Milliseconds since the Unix epoch, or 0 when the wall clock is before it.
fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

/// How long to wait after a failed background read, given the wait before it (`None` for the
/// first failure of a streak): the base, then double each time, up to 30 times the base.
pub fn backoff_after(base: Duration, previous: Option<Duration>) -> Duration {
    match previous {
        None => base,
        Some(previous) => previous.saturating_mul(2).min(base.saturating_mul(BACKOFF_CAP_FACTOR)),
    }
}

/// A device whose background read failed: when it may be tried again, and the wait it was given.
struct Backoff {
    until: Instant,
    delay: Duration,
}

/// `peripherals.json`: what the daemon may do with each device.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PeripheralsFile {
    pub schema_version: u32,
    /// The access per device id. A device that is not in here has both off.
    #[serde(default)]
    pub peripherals: BTreeMap<String, PeripheralAccess>,
    /// Fields a later version wrote. Kept as they are (#913).
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl Default for PeripheralsFile {
    fn default() -> Self {
        Self { schema_version: PERIPHERALS_SCHEMA, peripherals: BTreeMap::new(), extra: Default::default() }
    }
}

impl PeripheralsFile {
    /// What the daemon may do with this device. An id that was never saved has both off.
    pub fn access(&self, id: &DeviceId) -> PeripheralAccess {
        self.peripherals.get(&id.0).cloned().unwrap_or_default()
    }

    /// Saves the access for one device. Both off is what a device that is not saved already is
    /// ([`PeripheralsFile::access`] answers both off for a missing id), so an access of both off
    /// removes the entry instead of storing one that means nothing. Nothing reads the difference:
    /// every reader takes a missing id as both off, and a both-off apply at start reaches no
    /// device. A person who turns a device back off therefore leaves no trace in the file, and a
    /// script cannot grow the file with entries that do nothing.
    pub fn set(&mut self, id: &DeviceId, mut access: PeripheralAccess) {
        if access.reads || access.writes {
            if let Some(old) = self.peripherals.get(&id.0) {
                for (key, value) in &old.extra {
                    access.extra.entry(key.clone()).or_insert_with(|| value.clone());
                }
            }
            self.peripherals.insert(id.0.clone(), access);
        } else {
            self.peripherals.remove(&id.0);
        }
    }
}

/// Writes `peripherals.json` in `home`, atomically.
pub fn save(home: &Path, file: &PeripheralsFile) -> std::io::Result<()> {
    crate::storage::write_json(&home.join(PERIPHERALS_FILE), file)
}

/// A peripheral adapter whose config writes can be turned on and off.
///
/// The spine's `PeripheralAdapter` has no gate, but both adapters have one (an inherent
/// `set_writes_enabled`). This trait is the daemon's bridge to it: the daemon turns the gate
/// with the saved access, so nothing ever reaches a device the owner did not allow.
///
/// It also needs `ResumeBehavior`: a peripheral the daemon is given has to say what it does when
/// the machine resumes from sleep, or it does not compile (`cause:sleep-state`).
#[async_trait::async_trait]
pub trait Peripheral: PeripheralAdapter + canvas_adapters::resume::ResumeBehavior {
    /// Turns config writes on or off. Nothing is written to the hardware while they are off.
    fn set_config_writes(&mut self, on: bool);

    /// Why the device's settings cannot be read or changed over its current connection, in words
    /// for the person; `None` when they can. Metadata only: it comes from the last enumeration.
    /// An adapter that answers here also describes a schema with no sections.
    fn settings_unavailable(&self) -> Option<&'static str> {
        None
    }

    /// The mode the last read on this connection found, for a device that has modes (#1205). It
    /// is kept with the values.
    fn read_mode(&self) -> Option<&'static str> {
        None
    }

    /// Why settings that are shown cannot be changed, when that is so (#1205): the schema marks
    /// them read-only, and this is the reason to say. `kept_mode` is the mode kept with the values
    /// on show, for a connection that has not read the device yet.
    fn changes_blocked(&self, _kept_mode: Option<&str>) -> Option<&'static str> {
        None
    }

    /// A note about the last change when a power cycle showed the device did not keep it (#1205).
    fn change_note(&self) -> Option<&'static str> {
        None
    }

    /// True when the reason above comes from the device's last read and not its connection, so
    /// **Read again** asks the device once more (#1089).
    fn settings_recheckable(&self) -> bool {
        false
    }

    /// The connection currently in use, when known (#1155).
    fn current_connection(&self) -> Option<ConnectionKind> {
        None
    }

    /// Metadata for a device this adapter owns when it is not connected (#1155).
    fn offline_info(&self, _device: &DeviceId) -> Option<PeripheralInfo> {
        None
    }

    /// The device's full settings schema regardless of the current connection, used to display
    /// kept values read earlier over another connection (#1155).
    async fn settings_schema(&mut self, device: &DeviceId) -> Result<PeripheralSchema, AdapterError> {
        self.describe(device).await
    }

    /// Where this adapter reports the stage of a read, for the adapters whose read takes long
    /// enough to be worth reporting. An adapter that reports nothing keeps this default, and its
    /// read shows as one stage.
    fn set_read_sink(&mut self, _sink: Option<ReadSink>) {}

    /// May the hub read this adapter's devices in the background, while the person is away
    /// (#127)? An adapter whose device can be harmed by a read it did not ask for says no, and
    /// its devices are read only when the person presses **Read again**.
    fn background_reads(&self) -> bool {
        true
    }

    /// True for a device that sleeps, drops its link and comes back by itself, so the list opens
    /// it whenever its reads are on and it is not open (#1088). The default is `false`.
    fn reopens_when_listed(&self) -> bool {
        false
    }

    /// The battery and whether it charges, from the device's own input reports, when the
    /// device is open (#566, #937). Passive: nothing is sent to the device. The outer `None`
    /// means no report is known; the inner `None` means a report is known but carries no
    /// trusted level (the mouse's ambiguous byte), so "Charging" can show with no number.
    /// The default is `None`: an adapter whose battery travels in no input report keeps it,
    /// so listing the devices never sends anything.
    async fn battery(&mut self) -> Option<(Option<u8>, bool)> {
        None
    }

    /// The active DPI stage the device's own button last reported, when it reports one in a
    /// status event (#937). Display only: the hub may put it in the kept values, but a write
    /// never puts it in a frame. The default is `None`.
    fn dpi_stage_from_event(&self) -> Option<u8> {
        None
    }

    /// Writes the settings and returns the values the device holds for them afterwards. An
    /// adapter whose device changes keys it was not asked to (a mode that forces a brightness,
    /// a count that turns stages off) overrides this and returns those too, so the hub can keep
    /// the values without reading the device again. The default holds that the device took
    /// exactly what was written.
    async fn write_effective(
        &mut self,
        device: &DeviceId,
        props: &Props,
    ) -> Result<Props, AdapterError> {
        self.write_settings(device, props).await?;
        Ok(props.clone())
    }

    /// Creates a first saved profile on a device whose fresh read shows a blank image (#1172).
    /// Returns the mode name the device reported.
    async fn create_profile(
        &mut self,
        _device: &DeviceId,
        _backup_path: &std::path::Path,
        _dry_run: bool,
    ) -> Result<String, AdapterError> {
        Err(AdapterError::Unsupported(
            "This device does not support creating a saved profile.",
        ))
    }
}

#[async_trait::async_trait]
impl Peripheral for canvas_adapters::attack_shark_x6::AttackSharkX6 {
    async fn write_effective(
        &mut self,
        device: &DeviceId,
        props: &Props,
    ) -> Result<Props, AdapterError> {
        // What the mouse holds after the write, with the keys that were written as the floor.
        let mut effective = props.clone();
        effective.extend(AttackSharkX6::write_effective(self, device, props).await?);
        Ok(effective)
    }

    fn set_config_writes(&mut self, on: bool) {
        self.set_writes_enabled(on);
    }

    fn set_read_sink(&mut self, sink: Option<ReadSink>) {
        AttackSharkX6::set_read_sink(self, sink);
    }

    /// The battery the mouse last reported in a status event (#937), read passively from the
    /// status collection exactly as the controller's is read from its reports: nothing is
    /// sent. A mouse that has reported no level shows none.
    async fn battery(&mut self) -> Option<(Option<u8>, bool)> {
        if !self.is_connected() {
            return None;
        }
        AttackSharkX6::battery(self, BATTERY_READ_MS).await
    }

    fn dpi_stage_from_event(&self) -> Option<u8> {
        AttackSharkX6::dpi_stage_from_event(self)
    }

    fn current_connection(&self) -> Option<ConnectionKind> {
        AttackSharkX6::connection(self)
    }

    fn offline_info(&self, device: &DeviceId) -> Option<PeripheralInfo> {
        (*device == self.device_id()).then(|| AttackSharkX6::offline_info(self))
    }

    /// No (#567). The background read lands on an idle mouse, and the person coming back can
    /// wake it in the middle of the burst of feature requests. On 2026-11-26 such a read got the
    /// previous report's frame back for each request, and the receiver was replugged 81 s later
    /// (whether every drop has this cause is UNKNOWN). The person's own **Read again** is the
    /// only read: they are at the mouse, so it is awake.
    fn background_reads(&self) -> bool {
        false
    }
}

#[async_trait::async_trait]
impl Peripheral for canvas_adapters::eightbitdo_ultimate2::EightBitDoUltimate2 {
    fn set_config_writes(&mut self, on: bool) {
        self.set_writes_enabled(on);
    }

    /// Bluetooth, and DInput with no vendor channel, carry no settings; nor does a pad with no
    /// saved profile.
    fn settings_unavailable(&self) -> Option<&'static str> {
        canvas_adapters::eightbitdo_ultimate2::EightBitDoUltimate2::settings_unavailable(self)
    }

    fn read_mode(&self) -> Option<&'static str> {
        canvas_adapters::eightbitdo_ultimate2::EightBitDoUltimate2::read_mode(self)
    }

    fn changes_blocked(&self, kept_mode: Option<&str>) -> Option<&'static str> {
        canvas_adapters::eightbitdo_ultimate2::EightBitDoUltimate2::changes_blocked(self, kept_mode)
    }

    fn change_note(&self) -> Option<&'static str> {
        canvas_adapters::eightbitdo_ultimate2::EightBitDoUltimate2::change_note(self)
    }

    fn settings_recheckable(&self) -> bool {
        self.no_saved_profile().is_some()
    }

    fn current_connection(&self) -> Option<ConnectionKind> {
        canvas_adapters::eightbitdo_ultimate2::EightBitDoUltimate2::connection(self)
    }

    fn offline_info(&self, device: &DeviceId) -> Option<PeripheralInfo> {
        (*device == self.device_id())
            .then(|| canvas_adapters::eightbitdo_ultimate2::EightBitDoUltimate2::offline_info(self))
    }

    async fn settings_schema(&mut self, device: &DeviceId) -> Result<PeripheralSchema, AdapterError> {
        if *device != self.device_id() {
            return Err(AdapterError::UnknownDevice(device.clone()));
        }
        Ok(self.full_schema())
    }

    async fn create_profile(
        &mut self,
        device: &DeviceId,
        backup_path: &std::path::Path,
        dry_run: bool,
    ) -> Result<String, AdapterError> {
        canvas_adapters::eightbitdo_ultimate2::EightBitDoUltimate2::create_profile(
            self,
            device,
            backup_path,
            dry_run,
        )
        .await
    }

    /// A pad found with no saved profile is not asked again while the person is away: only
    /// **Read again** or a new connection can find one (#1089).
    fn background_reads(&self) -> bool {
        self.no_saved_profile().is_none()
    }

    /// It sleeps after a few idle minutes, and it may be off when the app starts.
    fn reopens_when_listed(&self) -> bool {
        true
    }

    /// The battery byte of the gamepad report (DInput on a cable, and Bluetooth, #566). Over
    /// Bluetooth the pad sends that report on its own, about 120 times a second (the unfiltered
    /// 2026-11-25 run on #566: 3610 reports in 30 s), so one short read of an open collection
    /// finds it. Whether the cable sends it
    /// unprompted too is UNKNOWN: if it sends only on change, a list may show no battery. In the
    /// XInput personality there is no percent.
    async fn battery(&mut self) -> Option<(Option<u8>, bool)> {
        if !self.is_connected() {
            return None;
        }
        let events = self.read_events(BATTERY_READ_MS).await.ok()?;
        events.into_iter().rev().find_map(|event| match event {
            canvas_proto::peripheral::PeripheralEvent::Battery { level: Some(level), charging } => {
                Some((Some(level), charging))
            }
            _ => None,
        })
    }
}

/// How long the list waits for one gamepad report when it asks an open pad for its battery.
/// At 120 reports a second (Bluetooth) one arrives within about 8 ms.
pub const BATTERY_READ_MS: i32 = 30;

/// The shortest time between two tries of the list to open one device
/// ([`Peripheral::reopens_when_listed`]). An open can scan the machine's HID devices and wait on
/// a pad that is half asleep, and the Peripherals page asks for the list every 3 s.
pub const REOPEN_AFTER: Duration = Duration::from_secs(10);

/// The adapters the daemon has, and the last enumeration.
pub struct PeripheralHub {
    /// The adapters. Behind a lock: every call needs `&mut` on the adapter, and a read of a
    /// device can take a while.
    adapters: tokio::sync::Mutex<Vec<Box<dyn Peripheral>>>,
    /// True while a first profile is being created or waits for `adapters` (#1172).
    creating: std::sync::atomic::AtomicBool,
    /// The last enumeration, and when it was taken.
    discovery: tokio::sync::Mutex<Option<Discovery>>,
    /// Bumped whenever kept values are dropped, so the cached list never keeps a forgotten
    /// offline entry (#1155).
    discovery_gen: std::sync::atomic::AtomicU64,
    /// The values the daemon keeps for each device: its last good read, with every write since
    /// merged in. They stay until something makes them stale (a failed write or read, an
    /// access change, the device leaving the enumeration) or a caller asks for a fresh read,
    /// because a read stalls the pointer on the receiver's radio link (issue #7). The read path
    /// answers from them while the `adapters` lock is held, so concurrent reads of one device
    /// queue behind the first and find its answer here (single-flight).
    reads: std::sync::Mutex<BTreeMap<DeviceId, Kept>>,
    /// How many device reads have started. A read takes the next number when it starts; a fresh
    /// read that waited for the adapters' lock answers with another read's result only when
    /// that read started after the ask arrived, so **Read again** never returns a read that
    /// began before the click.
    read_seq: std::sync::atomic::AtomicU64,
    /// The devices whose background read failed, and when each may be tried again.
    backoff: std::sync::Mutex<BTreeMap<DeviceId, Backoff>>,
    /// The first wait after a failed background read ([`BACKOFF_BASE`]; a test shortens it).
    backoff_base: Duration,
    /// The `reads` last asked for on each device, also when the device could not be opened then:
    /// what the list goes by when it appears (#1088).
    reads_wanted: std::sync::Mutex<BTreeMap<DeviceId, bool>>,
    /// When the list last tried to open each device (#1088).
    reopen_tried: std::sync::Mutex<BTreeMap<DeviceId, Instant>>,
    /// The wait between those tries ([`REOPEN_AFTER`]; a test shortens it).
    reopen_after: Duration,
    /// The `reads` of the access each device was last given: only a change of it makes the kept
    /// values stale (the device is opened or closed); a repeat, or a change of `writes`, keeps them.
    reads_applied: std::sync::Mutex<BTreeMap<DeviceId, bool>>,
    /// The stage of the read that is running, per device id. A plain lock, never held across an
    /// await and never the adapters' lock: asking for it must answer while a read is still open.
    progress: Arc<StdMutex<BTreeMap<String, ReadProgress>>>,
    /// Where the kept values survive a restart. `None` in the unit tests that do not need it.
    kept_path: Option<PathBuf>,
    /// `peripheral-values.json` existed but could not be read at load, so no save may write over
    /// it: the hub keeps its values in memory and [`PeripheralHub::save_kept_now`] refuses.
    kept_unreadable: bool,
    /// Serialises the writes of the kept values file (#241): one at a time, each holding the values
    /// as they were when it took its turn, so the last write on disk is the newest.
    kept_writer: Arc<tokio::sync::Mutex<()>>,
    /// What Windows (or a test's fake) says about the person's keyboard and mouse.
    idle: Arc<dyn InputIdle>,
    /// The last battery each open device reported (#566), served while a device read holds the
    /// adapters so the list never waits.
    batteries: std::sync::Mutex<BTreeMap<DeviceId, (Option<u8>, bool)>>,
    /// Per device, bumped whenever its kept settings change (#937): served as
    /// `PeripheralInfo::settings_rev`, so an open page reloads the detail when they move.
    settings_revs: std::sync::Mutex<BTreeMap<DeviceId, u32>>,
}

/// The values kept for one device, and the adapter that read them.
struct Kept {
    /// The adapter that owns the device, so a failed enumeration of another adapter leaves
    /// these alone.
    adapter: String,
    props: Props,
    /// Milliseconds since the Unix epoch when the device was last read. Writes keep it.
    read_at_ms: u64,
    /// Which connection these values were read over (#1155).
    read_from: Option<ConnectionKind>,
    /// [`KeptValues::mode`].
    mode: Option<String>,
    /// The number the producing read took when it started (0 for values loaded from the file).
    started_seq: u64,
}

/// Clears the stage of a read when the read ends or its request is dropped, and stops a sink that
/// is still running on the blocking thread from writing it back.
struct ReadingGuard {
    id: String,
    live: Arc<std::sync::atomic::AtomicBool>,
    progress: Arc<StdMutex<BTreeMap<String, ReadProgress>>>,
}

impl Drop for ReadingGuard {
    fn drop(&mut self) {
        // One lock covers the flag and the clear, and the sink checks the flag under the same
        // lock, so a sink that passed its check cannot write after this clear.
        let mut progress = self.progress.lock().unwrap_or_else(|e| e.into_inner());
        self.live.store(false, std::sync::atomic::Ordering::SeqCst);
        progress.remove(&self.id);
    }
}

/// One enumeration and the moment it was taken.
struct Discovery {
    at: Instant,
    epoch: u64,
    found: Vec<PeripheralInfo>,
}

/// The hook the unit tests use to hold the sink between the check of the flag and the write of
/// the stage. It is only compiled into a test build, and it is the only way the race between
/// the two can be made to happen on purpose.
#[cfg(test)]
mod sink_hook {
    use std::sync::{Condvar, Mutex, OnceLock};
    use std::time::{Duration, Instant};

    #[derive(Default)]
    struct Gate {
        /// A sink is at the gate.
        reached: bool,
        /// The gate is open: the sink carries on.
        open: bool,
        /// The sink has written its stage.
        written: bool,
    }

    static GATE: OnceLock<(Mutex<Gate>, Condvar)> = OnceLock::new();

    fn gate() -> &'static (Mutex<Gate>, Condvar) {
        GATE.get_or_init(|| (Mutex::new(Gate::default()), Condvar::new()))
    }

    /// Opens the gate when it goes out of scope while it is armed.
    ///
    /// A wait that gives up (a panic) must not leave a worker blocked in `pause()`: the
    /// runtime cannot end while a blocking task is still waiting, so the binary would hang
    /// after the failure instead of ending with it. The guard opens the gate on the way out,
    /// so the sink is released and the binary can end.
    struct GateGuard {
        armed: bool,
    }

    impl GateGuard {
        fn armed() -> Self {
            Self { armed: true }
        }

        /// The wait ended the way it should: the gate stays as the test left it.
        fn disarm(&mut self) {
            self.armed = false;
        }
    }

    impl Drop for GateGuard {
        fn drop(&mut self) {
            if self.armed {
                open();
            }
        }
    }

    /// Waits at the gate, with the progress lock held. The test opens the gate.
    pub(crate) fn pause() {
        let (lock, cv) = gate();
        let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
        if g.open {
            return;
        }
        g.reached = true;
        cv.notify_all();
        while !g.open {
            g = cv.wait(g).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// The sink has written its stage.
    pub(crate) fn written() {
        let (lock, cv) = gate();
        let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
        g.written = true;
        cv.notify_all();
    }

    /// Opens the gate: the sink writes its stage and carries on.
    pub(crate) fn open() {
        let (lock, cv) = gate();
        let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
        g.open = true;
        cv.notify_all();
    }

    /// True when the sink has written its stage. The test uses it to see that the sink was
    /// still held at the gate: a gate that let the sink straight through would make the race
    /// impossible, and the test would pass without it.
    pub(crate) fn written_yet() -> bool {
        let (lock, _cv) = gate();
        let g = lock.lock().unwrap_or_else(|e| e.into_inner());
        g.written
    }

    /// True when the proof run asks for a gate that never opens.
    pub(crate) fn never_opens() -> bool {
        std::env::var("CANVAS_RGB_GATE_NEVER_OPENS").is_ok()
    }

    /// Waits until a sink is at the gate.
    pub(crate) fn wait_until_reached() {
        wait_for("the sink to reach the gate", |g| g.reached);
    }

    /// Waits until the sink has written its stage.
    pub(crate) fn wait_until_written() {
        wait_for("the sink to write its stage", |g| g.written);
    }

    /// How long a test waits for the sink before it gives up.
    const GATE_TIMEOUT: Duration = Duration::from_secs(10);

    /// Waits for one step of the test, with a deadline. A regression fails the test with the
    /// step it stopped at, instead of hanging the binary.
    fn wait_for(step: &str, done: fn(&Gate) -> bool) {
        // The gate is opened if this wait gives up: the worker that is blocked at it is
        // released, so the binary ends with the failure instead of hanging on it.
        let mut guard = GateGuard::armed();
        let (lock, cv) = gate();
        let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
        let deadline = Instant::now() + GATE_TIMEOUT;
        while !done(&g) {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                panic!("the test waited {GATE_TIMEOUT:?} for {step} and gave up");
            }
            let (next, waited) = cv.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner());
            g = next;
            if waited.timed_out() && !done(&g) {
                panic!("the test waited {GATE_TIMEOUT:?} for {step} and gave up");
            }
        }
        guard.disarm();
    }

    /// Puts the gate back, for the next test.
    pub(crate) fn reset() {
        let (lock, _cv) = gate();
        let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
        *g = Gate::default();
    }
}

impl PeripheralHub {
    /// The hub with these adapters, keeping its values in memory only. The unit tests use it;
    /// the daemon uses [`PeripheralHub::with_home`].
    pub fn new(adapters: Vec<Box<dyn Peripheral>>) -> Self {
        Self::build(adapters, None, Arc::new(WindowsInputIdle))
    }

    /// The hub the daemon runs: its kept values are loaded from and saved to `home`, so the
    /// first open after a restart reads nothing (#127).
    pub fn with_home(adapters: Vec<Box<dyn Peripheral>>, home: impl Into<PathBuf>) -> Self {
        Self::build(adapters, Some(kept_values_path(&home.into())), Arc::new(WindowsInputIdle))
    }

    /// A hub whose input clock the test drives.
    pub fn with_idle(adapters: Vec<Box<dyn Peripheral>>, idle: Arc<dyn InputIdle>) -> Self {
        Self::build(adapters, None, idle)
    }

    /// A hub whose kept values live in `home` and whose input clock the test drives.
    pub fn with_home_and_idle(
        adapters: Vec<Box<dyn Peripheral>>,
        home: impl Into<PathBuf>,
        idle: Arc<dyn InputIdle>,
    ) -> Self {
        Self::build(adapters, Some(kept_values_path(&home.into())), idle)
    }

    fn build(
        adapters: Vec<Box<dyn Peripheral>>,
        kept_path: Option<PathBuf>,
        idle: Arc<dyn InputIdle>,
    ) -> Self {
        // A file that does not parse, or has another format number, is copied aside to
        // `peripheral-values.json.corrupt`, logged and ignored. Never fatal (#127). A file that
        // exists but cannot be read is left alone and never written over (#626): the hub keeps
        // its values in memory and every save refuses until the next start.
        let (reads, kept_path, kept_unreadable) = match kept_path {
            Some(path) => match load_kept_values(&path) {
                Ok(reads) => (reads, Some(path), false),
                Err(error) => {
                    tracing::error!(
                        path = %path.display(),
                        error = %error,
                        "peripheral-values.json exists but could not be read; it is left alone and nothing is written over it"
                    );
                    (BTreeMap::new(), Some(path), true)
                }
            },
            None => (BTreeMap::new(), None, false),
        };
        Self {
            adapters: tokio::sync::Mutex::new(adapters),
            creating: std::sync::atomic::AtomicBool::new(false),
            discovery: tokio::sync::Mutex::new(None),
            discovery_gen: std::sync::atomic::AtomicU64::new(0),
            progress: Arc::new(StdMutex::new(BTreeMap::new())),
            reads: std::sync::Mutex::new(reads),
            read_seq: std::sync::atomic::AtomicU64::new(0),
            backoff: std::sync::Mutex::new(BTreeMap::new()),
            backoff_base: BACKOFF_BASE,
            reads_wanted: std::sync::Mutex::new(BTreeMap::new()),
            reopen_tried: std::sync::Mutex::new(BTreeMap::new()),
            reopen_after: REOPEN_AFTER,
            reads_applied: std::sync::Mutex::new(BTreeMap::new()),
            kept_path,
            kept_unreadable,
            kept_writer: Arc::new(tokio::sync::Mutex::new(())),
            idle,
            batteries: std::sync::Mutex::new(BTreeMap::new()),
            settings_revs: std::sync::Mutex::new(BTreeMap::new()),
        }
    }

    /// The same hub with another first wait after a failed background read. The tests use it
    /// so the doubling can be watched in milliseconds.
    pub fn with_backoff_base(mut self, base: Duration) -> Self {
        self.backoff_base = base;
        self
    }

    /// The same hub with another wait between the list's tries to open a device, for the tests.
    pub fn with_reopen_after(mut self, wait: Duration) -> Self {
        self.reopen_after = wait;
        self
    }

    /// The device's settings as the daemon keeps them, with every write since merged in.
    ///
    /// This never touches the device: opening the view is answered from here, or with
    /// [`NOT_READ_YET`](crate::peripherals::NOT_READ_YET) when nothing has been read (#127).
    pub fn kept(&self, device: &DeviceId) -> Option<Props> {
        self.kept_stamped(device).map(|(props, _)| props)
    }

    /// Like [`PeripheralHub::kept`], with the Unix milliseconds of the read the values come from.
    pub fn kept_stamped(&self, device: &DeviceId) -> Option<(Props, u64)> {
        self.reads
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(device)
            .map(|k| (k.props.clone(), k.read_at_ms))
    }

    /// Like [`PeripheralHub::kept_stamped`], also returning the connection the values came from (#1155).
    pub fn kept_record(&self, device: &DeviceId) -> Option<(Props, u64, Option<ConnectionKind>)> {
        self.reads
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(device)
            .map(|k| (k.props.clone(), k.read_at_ms, k.read_from))
    }

    /// The current `settings_rev` of this device (0 until its kept settings change).
    pub fn settings_rev(&self, device: &DeviceId) -> u32 {
        self.settings_revs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(device)
            .copied()
            .unwrap_or(0)
    }

    /// Bumps this device's `settings_rev` by one: its kept settings changed.
    fn bump_settings_rev(&self, device: &DeviceId) {
        let mut revs = self.settings_revs.lock().unwrap_or_else(|e| e.into_inner());
        let rev = revs.entry(device.clone()).or_insert(0);
        *rev = rev.wrapping_add(1);
    }

    /// Puts the DPI stage the button last reported into the kept values, for display only
    /// (#937): the kept `dpi-active-stage` moves and the rev bumps, so a plain GET then
    /// serves the stage from the event. A stage that already matches changes nothing, and
    /// a device with nothing kept stays that way. Returns true when kept values changed.
    fn note_dpi_stage_from_event(&self, device: &DeviceId, stage: Option<u8>) -> bool {
        let Some(stage) = stage else { return false };
        let value = canvas_proto::props::PropValue::Choice(stage.to_string());
        let changed = {
            let mut reads = self.reads.lock().unwrap_or_else(|e| e.into_inner());
            match reads.get_mut(device) {
                Some(kept) if kept.props.get("dpi-active-stage") == Some(&value) => false,
                Some(kept) => {
                    kept.props.insert("dpi-active-stage".to_string(), value);
                    true
                }
                None => false,
            }
        };
        if changed {
            self.bump_settings_rev(device);
        }
        changed
    }

    /// The stage of the read of this device that is running now, [`ReadProgress::IDLE`] when none
    /// is. Never waits on a device: it answers while a read is open.
    pub fn read_progress(&self, device: &DeviceId) -> ReadProgress {
        self.progress
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&device.0)
            .copied()
            .unwrap_or(ReadProgress::IDLE)
    }

    /// Records the stage of a read of this device.
    fn set_progress(&self, device: &DeviceId, stage: ReadProgress) {
        self.progress.lock().unwrap_or_else(|e| e.into_inner()).insert(device.0.clone(), stage);
    }

    /// Every peripheral the adapters see, cached for [`DISCOVERY_CACHE`].
    ///
    /// The enumeration never opens a device (see the module doc), so a listed peripheral is
    /// not a peripheral the daemon may touch: only the ones the owner turned reads on for are
    /// ever opened.
    pub async fn discover(&self) -> Vec<PeripheralInfo> {
        let mut cache = self.discovery.lock().await;
        let epoch = self.discovery_gen.load(std::sync::atomic::Ordering::SeqCst);
        if let Some(cached) = cache.as_ref() {
            if cached.epoch == epoch && cached.at.elapsed() < DISCOVERY_CACHE {
                return cached.found.clone();
            }
        }
        let epoch = self.discovery_gen.load(std::sync::atomic::Ordering::SeqCst);
        let found = self.enumerate().await;
        *cache = Some(Discovery { at: Instant::now(), epoch, found: found.clone() });
        found
    }

    /// A fresh enumeration, ignoring the cache. Used when a device was not in the last one.
    pub async fn discover_now(&self) -> Vec<PeripheralInfo> {
        let epoch = self.discovery_gen.load(std::sync::atomic::Ordering::SeqCst);
        let found = self.enumerate().await;
        let mut cache = self.discovery.lock().await;
        *cache = Some(Discovery { at: Instant::now(), epoch, found: found.clone() });
        found
    }

    /// Runs every adapter's enumeration. One that fails does not stop the others.
    async fn enumerate(&self) -> Vec<PeripheralInfo> {
        let mut adapters = self.adapters.lock().await;
        let mut found = Vec::new();
        let mut failed: Vec<&'static str> = Vec::new();
        for adapter in adapters.iter_mut() {
            let name = adapter.name();
            match adapter.discover().await {
                Ok(list) => found.extend(list),
                Err(error) => {
                    failed.push(name);
                    tracing::warn!(adapter = name, error = %error, "could not enumerate the peripherals");
                }
            }
        }
        // Kept values survive unplugging, sleep, connection switches and restarts (#1155):
        // only turning reading off drops them. Devices that are missing from the live listing
        // stay listed as not connected so the person can still inspect their kept values.
        let _ = failed;
        let kept_ids: Vec<DeviceId> = self
            .reads
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .cloned()
            .collect();
        for id in kept_ids {
            if found.iter().any(|info| info.id == id) {
                continue;
            }
            for adapter in adapters.iter() {
                if let Some(mut info) = adapter.offline_info(&id) {
                    info.connected = false;
                    info.connection = None;
                    info.battery = None;
                    info.charging = None;
                    info.settings_rev = self.settings_rev(&id);
                    found.push(info);
                    break;
                }
            }
        }
        found
    }

    /// The listed devices with their battery, for the ones that are open and whose adapter reads
    /// it from the device's own input reports ([`Peripheral::battery`], #566). Nothing is sent.
    /// The one kind of device opened here comes and goes by itself
    /// ([`Peripheral::reopens_when_listed`]): with its reads on it is tried at most once every
    /// [`REOPEN_AFTER`] (#1088). Any other device that is not open keeps no battery.
    ///
    /// The list never waits for a device: while a read or a write holds the adapters, the list
    /// is answered at once with each device's last battery reading.
    pub async fn with_batteries(&self, mut found: Vec<PeripheralInfo>) -> Vec<PeripheralInfo> {
        let Ok(mut adapters) = self.adapters.try_lock() else {
            for info in found.iter_mut() {
                info.settings_rev = self.settings_rev(&info.id);
            }
            let last = self.batteries.lock().unwrap_or_else(|e| e.into_inner());
            for info in found.iter_mut() {
                if let Some(&(level, charging)) = last.get(&info.id) {
                    info.battery = level;
                    info.charging = Some(charging);
                }
            }
            return found;
        };
        let mut dpi_changed = false;
        for info in found.iter_mut() {
            info.settings_rev = self.settings_rev(&info.id);
            if let Ok((index, _)) = owner_of(&mut adapters, &info.id).await {
                // The adapter's own state, not the cached list's: the list is up to
                // `DISCOVERY_CACHE` old.
                let reopens = adapters[index].reopens_when_listed();
                if reopens && !adapters[index].is_connected() && self.may_reopen(&info.id) {
                    if let Err(error) = adapters[index].connect().await {
                        // Quiet: a pad that stays away is tried again and again.
                        tracing::debug!(device = %info.id, error = %error, "the listed device did not open");
                    }
                }
                if !adapters[index].is_connected() {
                    if reopens {
                        info.connected = false;
                    }
                    self.batteries.lock().unwrap_or_else(|e| e.into_inner()).remove(&info.id);
                    continue;
                }
                // `battery()` consumes the status events, so the DPI stage it just saw is
                // readable only afterwards.
                let reading = adapters[index].battery().await;
                if reopens {
                    // The read may have found the handle dead and closed it.
                    info.connected = adapters[index].is_connected();
                }
                let stage = adapters[index].dpi_stage_from_event();
                {
                    let mut last = self.batteries.lock().unwrap_or_else(|e| e.into_inner());
                    match reading {
                        Some((level, charging)) => {
                            info.battery = level;
                            info.charging = Some(charging);
                            last.insert(info.id.clone(), (level, charging));
                        }
                        None => {
                            last.remove(&info.id);
                        }
                    }
                }
                if self.note_dpi_stage_from_event(&info.id, stage) {
                    dpi_changed = true;
                    info.settings_rev = self.settings_rev(&info.id);
                }
            }
        }
        if dpi_changed {
            self.save_kept().await;
        }
        found
    }

    /// True when the access last asked for on this device has its reads on and the list has not
    /// tried to open it within the wait. Asking counts as the try.
    fn may_reopen(&self, device: &DeviceId) -> bool {
        if self.reads_wanted.lock().unwrap_or_else(|e| e.into_inner()).get(device) != Some(&true) {
            return false;
        }
        let mut tried = self.reopen_tried.lock().unwrap_or_else(|e| e.into_inner());
        if tried.get(device).is_some_and(|at| at.elapsed() < self.reopen_after) {
            return false;
        }
        tried.insert(device.clone(), Instant::now());
        true
    }

    /// What the device has: its sections, its properties and their ranges.
    ///
    /// `describe` is metadata only, so no device is opened here.
    pub async fn describe(&self, device: &DeviceId) -> Result<PeripheralSchema, AdapterError> {
        let mut adapters = self.adapters.lock().await;
        let (_, schema) = owner_of(&mut adapters, device).await?;
        Ok(schema)
    }

    /// What the device has, as [`PeripheralHub::describe`] answers, and why its settings cannot
    /// be reached over its connection when they cannot ([`Peripheral::settings_unavailable`]).
    /// The last answer is true when a fresh read may end that reason
    /// ([`Peripheral::settings_recheckable`]). All come from one hold of the adapters, so they
    /// agree. No device is opened.
    pub async fn describe_reach(
        &self,
        device: &DeviceId,
    ) -> Result<(PeripheralSchema, Option<&'static str>, bool), AdapterError> {
        let mut adapters = self.adapters.lock().await;
        let (index, schema) = owner_of(&mut adapters, device).await?;
        let adapter = &adapters[index];
        Ok((schema, adapter.settings_unavailable(), adapter.settings_recheckable()))
    }

    /// Why this device's settings can be read and shown, and not changed (#1205).
    pub async fn changes_blocked(&self, device: &DeviceId) -> Option<&'static str> {
        let mut adapters = self.adapters.lock().await;
        let (index, _) = owner_of(&mut adapters, device).await.ok()?;
        let adapter = &adapters[index];
        let kept = self
            .reads
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(device)
            .map(|kept| kept.mode.clone());
        // Nothing read, now or earlier: there is nothing on show to block.
        if adapter.read_mode().is_none() && kept.is_none() {
            return None;
        }
        adapter.changes_blocked(kept.flatten().as_deref())
    }

    /// A note about the last change when a power cycle showed the device did not keep it (#1205).
    pub async fn change_note(&self, device: &DeviceId) -> Option<&'static str> {
        let mut adapters = self.adapters.lock().await;
        let (index, _) = owner_of(&mut adapters, device).await.ok()?;
        adapters[index].change_note()
    }

    /// Like [`PeripheralHub::describe_reach`], also returning the full settings schema when
    /// kept values exist so an offline or no-settings connection can still show them disabled (#1155).
    pub async fn describe_reach_with_kept(
        &self,
        device: &DeviceId,
    ) -> Result<(PeripheralSchema, PeripheralSchema, Option<&'static str>, bool), AdapterError> {
        let mut adapters = self.adapters.lock().await;
        let (index, schema) = owner_of(&mut adapters, device).await?;
        let adapter = &mut adapters[index];
        let full = adapter.settings_schema(device).await.unwrap_or_else(|_| schema.clone());
        Ok((schema, full, adapter.settings_unavailable(), adapter.settings_recheckable()))
    }

    /// The device's settings, read from the device now. This is the only path that touches a
    /// device: the person's **Read again** (`?fresh=true`) and the idle background refresh.
    ///
    /// The device is opened first if it is not open. A failed read keeps nothing. A read that
    /// fails because the device is gone closes it, so the next read opens it again.
    ///
    /// This is the person's ask, so it also ends the device's background backoff: they tried
    /// again by hand, and the next background pass may try as well.
    pub async fn read_fresh(&self, device: &DeviceId) -> Result<Props, AdapterError> {
        self.read_fresh_stamped(device).await.map(|(props, _)| props)
    }

    /// [`PeripheralHub::read_fresh`], with the Unix milliseconds the read finished.
    pub async fn read_fresh_stamped(&self, device: &DeviceId) -> Result<(Props, u64), AdapterError> {
        self.clear_backoff(device);
        self.read_device(device).await
    }

    /// One device read: the body of both the person's ask and the background pass.
    async fn read_device(&self, device: &DeviceId) -> Result<(Props, u64), AdapterError> {
        // How many reads had started when this ask arrived: only a read that starts after it
        // may answer it.
        let seq_on_arrival = self.read_seq.load(std::sync::atomic::Ordering::SeqCst);
        // One lock for all adapters. A blocking open inside an adapter holds it, so a slow open
        // of one device queues the reads of the others behind it (the adapters' own HID caches
        // are per adapter and do not share this).
        let mut adapters = self.adapters.lock().await;
        let (index, _) = owner_of(&mut adapters, device).await?;
        let adapter = adapters[index].as_mut();
        // The stage the editor shows while this read is open. The guard clears it however the
        // read ends, also when the request is dropped.
        let live = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let _guard = ReadingGuard {
            id: device.0.clone(),
            live: live.clone(),
            progress: self.progress.clone(),
        };
        // A read that waited behind other reads takes the result of one that STARTED after this
        // ask arrived (two clicks queued behind one read are one read). A read that was already
        // running when the ask arrived began before the click and answers nothing: the person
        // asked for the device as it is now.
        if adapter.is_connected() {
            if let Some(answer) = self.kept_started_after(device, seq_on_arrival) {
                return Ok(answer);
            }
        }
        let seq = self.read_seq.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        if !adapter.is_connected() {
            self.set_progress(device, ReadProgress::at(ReadStage::Opening));
            adapter.connect().await?;
        }
        // An adapter that reports nothing is in one stage: reading, with no count.
        self.set_progress(device, ReadProgress::at(ReadStage::Reading));
        let sink: ReadSink = {
            let progress = self.progress.clone();
            let id = device.0.clone();
            Arc::new(move |p: ReadProgress| {
                let mut progress = progress.lock().unwrap_or_else(|e| e.into_inner());
                if live.load(std::sync::atomic::Ordering::SeqCst) {
                    // The hook pauses here, between the check of the flag and the write of the
                    // stage, with the lock held. The old order checked the flag outside the lock,
                    // so the clear could slip in between and the stage came back; the test that
                    // uses this hook fails on that order every run.
                    #[cfg(test)]
                    sink_hook::pause();
                    progress.insert(id.clone(), p);
                    #[cfg(test)]
                    sink_hook::written();
                }
            })
        };
        adapter.set_read_sink(Some(sink));
        let result = adapter.read_settings(device).await;
        adapter.set_read_sink(None);
        match result {
            Ok(props) => {
                let read_at_ms = now_unix_ms();
                let read_from = adapter.current_connection();
                self.reads.lock().unwrap_or_else(|e| e.into_inner()).insert(
                    device.clone(),
                    Kept {
                        adapter: adapter.name().to_string(),
                        props: props.clone(),
                        read_at_ms,
                        read_from,
                        mode: adapter.read_mode().map(str::to_string),
                        started_seq: seq,
                    },
                );
                self.bump_settings_rev(device);
                self.clear_backoff(device);
                // The values survive a restart now (#127).
                self.save_kept().await;
                Ok((props, read_at_ms))
            }
            Err(error) => {
                // Keep previously read values across sleep, unplugging or connection switches
                // (#1155): a failed read wrote nothing, so the last good read remains valid to show
                // with its original timestamp and connection.
                if device_failure(&error) {
                    let _ = adapter.disconnect().await;
                }
                Err(error)
            }
        }
    }

    /// The kept values, when the read they come from started after read number `seq`.
    fn kept_started_after(&self, device: &DeviceId, seq: u64) -> Option<(Props, u64)> {
        self.reads
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(device)
            .filter(|kept| kept.started_seq > seq)
            .map(|kept| (kept.props.clone(), kept.read_at_ms))
    }

    /// True while this device's last background read failed and its wait is not over.
    pub fn backed_off(&self, device: &DeviceId) -> bool {
        self.backoff
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(device)
            .is_some_and(|b| b.until > Instant::now())
    }

    /// Ends the backoff of this device: a read worked, or the person asked again by hand.
    fn clear_backoff(&self, device: &DeviceId) {
        self.backoff.lock().unwrap_or_else(|e| e.into_inner()).remove(device);
    }

    /// A background read of this device failed: it waits, longer each time in a row. The first
    /// failure of a streak logs a warning; the ones after it stay quiet until a read works.
    fn note_background_failure(&self, device: &DeviceId, error: &AdapterError) {
        let (first, delay) = {
            let mut backoff = self.backoff.lock().unwrap_or_else(|e| e.into_inner());
            let previous = backoff.get(device).map(|b| b.delay);
            let delay = backoff_after(self.backoff_base, previous);
            backoff.insert(device.clone(), Backoff { until: Instant::now() + delay, delay });
            (previous.is_none(), delay)
        };
        if first {
            tracing::warn!(
                device = %device,
                error = %error,
                retry_in_s = delay.as_secs_f32(),
                "the peripheral's idle read failed; it is tried again later, with a longer wait each time"
            );
        } else {
            tracing::debug!(device = %device, error = %error, retry_in_s = delay.as_secs_f32(), "the peripheral's idle read failed again");
        }
    }

    /// Forgets the kept values of this device: they are stale (or the person turned reads off).
    pub async fn forget_read(&self, device: &DeviceId) {
        let removed = self.reads.lock().unwrap_or_else(|e| e.into_inner()).remove(device).is_some();
        if removed {
            self.bump_settings_rev(device);
            self.discovery_gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.save_kept().await;
        }
    }

    /// True when this device's kept values are missing or older than [`KEPT_STALE`].
    pub fn needs_refresh(&self, device: &DeviceId) -> bool {
        let reads = self.reads.lock().unwrap_or_else(|e| e.into_inner());
        match reads.get(device) {
            None => true,
            Some(kept) => {
                now_unix_ms().saturating_sub(kept.read_at_ms) > KEPT_STALE.as_millis() as u64
            }
        }
    }

    /// True when a background pass may read this device now: its values are missing or stale,
    /// and its last background read did not fail a moment ago.
    pub fn due_for_background_read(&self, device: &DeviceId) -> bool {
        self.needs_refresh(device) && !self.backed_off(device)
    }

    /// One background pass (#127): reads each device whose values are missing or stale, and only
    /// once the person has left the keyboard and mouse alone for [`PERIPHERAL_IDLE_READ_S`].
    ///
    /// It returns how many devices were read. A read is abandoned before it starts when input
    /// arrived while an earlier device was being read. Nothing on the view-open path calls this.
    pub async fn refresh_idle(&self, devices: &[DeviceId]) -> usize {
        let due: Vec<DeviceId> = devices
            .iter()
            .filter(|device| self.due_for_background_read(device))
            .cloned()
            .collect();
        let needed = self.background_readable(due).await;
        if needed.is_empty() {
            return 0;
        }
        let enough = Duration::from_secs(PERIPHERAL_IDLE_READ_S);
        if self.idle.idle_for() < enough {
            return 0;
        }
        let mut read = 0;
        for device in needed {
            // The person came back: the read that has not started is abandoned.
            if self.idle.idle_for() < enough {
                break;
            }
            if !self.due_for_background_read(&device) {
                continue;
            }
            // Not `read_fresh`: that is the person's ask and ends the backoff.
            match self.read_device(&device).await {
                Ok(_) => read += 1,
                // A device that is not here is not a failure: it is read when it comes back.
                Err(AdapterError::UnknownDevice(_) | AdapterError::NotConnected) => {}
                Err(error) => {
                    // A read that ends its own background reads (#1089) is an answer, not a
                    // failure to warn about and try again.
                    if !self.background_readable(vec![device.clone()]).await.is_empty() {
                        self.note_background_failure(&device, &error);
                    }
                }
            }
        }
        read
    }

    /// The devices among these whose adapter allows background reads
    /// ([`Peripheral::background_reads`]). A device no adapter owns is dropped too. Metadata
    /// only: `describe` opens nothing.
    pub async fn background_readable(&self, devices: Vec<DeviceId>) -> Vec<DeviceId> {
        if devices.is_empty() {
            return devices;
        }
        let mut adapters = self.adapters.lock().await;
        let mut readable = Vec::with_capacity(devices.len());
        for device in devices {
            if let Ok((index, _)) = owner_of(&mut adapters, &device).await {
                if adapters[index].background_reads() {
                    readable.push(device);
                }
            }
        }
        readable
    }

    /// Writes the kept values to their file now, as a device read or write does. A hub started
    /// without a home keeps its values in memory only and answers `Ok`; one whose file could not
    /// be read at start refuses, because it is never written over (#626).
    pub async fn save_kept_now(&self) -> std::io::Result<()> {
        if self.kept_unreadable {
            return Err(std::io::Error::other(
                "peripheral-values.json exists but could not be read at start, so it is not written over",
            ));
        }
        let Some(path) = self.kept_path.clone() else {
            return Ok(());
        };
        let writer = Arc::clone(&self.kept_writer).lock_owned().await;
        let devices: BTreeMap<String, KeptValues> = {
            let reads = self.reads.lock().unwrap_or_else(|e| e.into_inner());
            reads
                .iter()
                .map(|(id, kept)| {
                    (
                        id.0.clone(),
                        KeptValues {
                            adapter: kept.adapter.clone(),
                            read_at_ms: kept.read_at_ms,
                            read_from: kept.read_from,
                            mode: kept.mode.clone(),
                            values: kept.props.clone(),
                        },
                    )
                })
                .collect()
        };
        let file = KeptValuesFile { format: KEPT_FORMAT, devices };
        let target = path.clone();
        let task = tokio::spawn(async move {
            let _writer = writer;
            tokio::task::spawn_blocking(move || crate::storage::write_json(&target, &file))
                .await
                .unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())))
        });
        task.await.unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())))
    }

    /// Writes the kept values to their file, when the hub has one. A failed save is a warning:
    /// the daemon keeps answering from memory. The write syncs to disk, so it runs on a blocking
    /// thread (#241): a stalled disk holds that thread, not a runtime worker.
    ///
    /// Three things hold. The writer mutex is taken first and the snapshot of the values is built
    /// after it, so the last write on disk holds the newest values. The write runs in a spawned
    /// task that owns the guard, so a caller that is dropped mid-write cannot free the mutex while
    /// the blocking thread is still on the disk. And two writes never overlap, so they never share
    /// the temp file name.
    async fn save_kept(&self) {
        if self.kept_unreadable {
            return;
        }
        let Some(path) = self.kept_path.clone() else {
            return;
        };
        if let Err(error) = self.save_kept_now().await {
            tracing::warn!(
                path = %path.display(),
                error = %error,
                "the kept peripheral values could not be saved"
            );
        }
    }

    /// Creates a first saved profile on a controller with a blank image (#1172).
    ///
    /// A second press (or the CLI at the same time) is refused at once instead of queueing behind
    /// the first write. Anything else that holds the adapters, such as a background read, is waited
    /// for. Returns `(mode, backup_filename)`.
    pub async fn create_profile(
        &self,
        device: &DeviceId,
        dry_run: bool,
    ) -> Result<(String, Option<String>), AdapterError> {
        struct Creating<'a>(&'a std::sync::atomic::AtomicBool);
        impl Drop for Creating<'_> {
            fn drop(&mut self) {
                self.0.store(false, std::sync::atomic::Ordering::SeqCst);
            }
        }
        if self.creating.swap(true, std::sync::atomic::Ordering::SeqCst) {
            return Err(AdapterError::Unsupported(
                canvas_adapters::eightbitdo_ultimate2::CREATE_IN_PROGRESS,
            ));
        }
        let _creating = Creating(&self.creating);
        let mut adapters = self.adapters.lock().await;
        let (index, _) = owner_of(&mut adapters, device).await?;
        let adapter = adapters[index].as_mut();
        if !adapter.is_connected() {
            adapter.connect().await?;
        }
        let backup_name = format!("8bitdo-ultimate-2-profile-{}.txt", now_unix_ms());
        let backup_path = match self.kept_path.as_ref().and_then(|p| p.parent()) {
            Some(home) => home.join("peripheral-backups").join(&backup_name),
            None if dry_run => PathBuf::from(&backup_name),
            None => {
                return Err(AdapterError::Protocol(
                    "No backup folder is configured, so nothing was written.".to_string(),
                ));
            }
        };
        let mode = adapter.create_profile(device, &backup_path, dry_run).await?;
        if dry_run {
            return Ok((mode, None));
        }
        // Populate kept values from the newly created profile when the read succeeds.
        if let Ok(props) = adapter.read_settings(device).await {
            let read_at_ms = now_unix_ms();
            let read_from = adapter.current_connection();
            let seq = self.read_seq.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            self.reads.lock().unwrap_or_else(|e| e.into_inner()).insert(
                device.clone(),
                Kept {
                    adapter: adapter.name().to_string(),
                    props,
                    read_at_ms,
                    read_from,
                    mode: adapter.read_mode().map(str::to_string),
                    started_seq: seq,
                },
            );
            self.bump_settings_rev(device);
            self.clear_backoff(device);
            drop(adapters);
            self.save_kept().await;
        }
        Ok((mode, Some(backup_name)))
    }

    /// Writes the given settings to the device. Only the keys present are written.
    ///
    /// Nothing reaches the hardware while the adapter's write gate is off: the gate follows
    /// the saved access.
    pub async fn write(&self, device: &DeviceId, props: &Props) -> Result<(), AdapterError> {
        let mut adapters = self.adapters.lock().await;
        let (index, _) = owner_of(&mut adapters, device).await?;
        let adapter = adapters[index].as_mut();
        if let Some(why) = adapter.settings_unavailable() {
            return Err(AdapterError::Protocol(why.to_string()));
        }
        if !adapter.is_connected() {
            // Do not drop kept values before connecting (#1155): if the device is unplugged or
            // asleep, nothing was sent.
            adapter.connect().await?;
        }
        let result = adapter.write_effective(device, props).await;
        match &result {
            Ok(effective) => {
                // The device holds what it reports back now, including keys it changed itself:
                // merge them into the kept values, so the next open needs no trip to the
                // device. Nothing kept means the values wait for the idle background read.
                let merged = {
                    let mut reads = self.reads.lock().unwrap_or_else(|e| e.into_inner());
                    match reads.get_mut(device) {
                        Some(kept) => {
                            for (key, value) in effective {
                                kept.props.insert(key.clone(), value.clone());
                            }
                            true
                        }
                        None => false,
                    }
                };
                if merged {
                    self.bump_settings_rev(device);
                    self.save_kept().await;
                }
            }
            Err(error) => {
                // Only an I/O failure mid-write may have changed part of the device (#1155).
                if matches!(error, AdapterError::Io(_)) {
                    self.forget_read(device).await;
                    let _ = adapter.disconnect().await;
                }
            }
        }
        result.map(|_| ())
    }

    /// Closes every device an access was applied to in this run, without touching the saved
    /// access. A run that applied none reaches no adapter: safe start at boot (#577).
    pub async fn close_applied(&self) {
        let applied: Vec<DeviceId> =
            self.reads_applied.lock().unwrap_or_else(|e| e.into_inner()).keys().cloned().collect();
        for device in applied {
            if let Err(error) = self.apply(&device, PeripheralAccess::default()).await {
                tracing::debug!(device = %device, error = %error, "safe start could not close a peripheral");
            }
        }
    }

    /// Applies the access to a device: opens it when reads are on, closes it when they are
    /// off, and follows the access with the adapter's write gate.
    ///
    /// Turning reads off closes the device, so the vendor app can take it back. Turning writes
    /// off turns the gate off, so nothing reaches the hardware afterwards.
    pub async fn apply(&self, device: &DeviceId, access: PeripheralAccess) -> Result<(), AdapterError> {
        let mut adapters = self.adapters.lock().await;
        let (index, _) = owner_of(&mut adapters, device).await?;
        let adapter = adapters[index].as_mut();
        // The gate follows the saved access, whether or not the device answers: a device that
        // could not be opened now is opened by a later read or write. Writes need reads, so an
        // access that says otherwise keeps the writes off.
        adapter.set_config_writes(access.writes && access.reads);
        self.reads_wanted.lock().unwrap_or_else(|e| e.into_inner()).insert(device.clone(), access.reads);
        // A read may have opened the device since, so closing one always counts as a change.
        let closing = !access.reads && adapter.is_connected();
        let moved = match (access.reads, adapter.is_connected()) {
            (true, false) => adapter.connect().await,
            (false, true) => adapter.disconnect().await,
            _ => Ok(()),
        };
        if let Err(error) = moved {
            // The device did not open or close: the kept readings stay, and the change still
            // counts as one when it is made again (#915).
            self.reads_applied
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .entry(device.clone())
                .or_insert(access.reads);
            return Err(error);
        }
        // Only a change of `reads` makes the kept values stale: the device is opened or closed.
        // A repeat of the same access, or a change of `writes` alone, keeps them. The first
        // apply after a start is not a change: it is what opens the device the values in the
        // file came from (#127).
        let previous = self
            .reads_applied
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(device.clone(), access.reads);
        if closing || previous.is_some_and(|reads| reads != access.reads) {
            self.forget_read(device).await;
            self.clear_backoff(device);
        }
        Ok(())
    }
}

/// The adapter that owns this device, and its schema.
///
/// The owner is found with `describe`, which is metadata only: no device is opened while the
/// adapters are asked who owns what. An adapter that does not know the id is skipped.
async fn owner_of(
    adapters: &mut [Box<dyn Peripheral>],
    device: &DeviceId,
) -> Result<(usize, PeripheralSchema), AdapterError> {
    for (index, adapter) in adapters.iter_mut().enumerate() {
        match adapter.describe(device).await {
            Ok(schema) => return Ok((index, schema)),
            Err(AdapterError::UnknownDevice(_)) => continue,
            Err(error) => return Err(error),
        }
    }
    Err(AdapterError::UnknownDevice(device.clone()))
}

/// One sentence for a device the adapters no longer see, on the read path as on the write
/// path. The caller that knows the display name passes it in; otherwise the generic name is
/// used, so the two paths cannot disagree (#572).
pub fn no_longer_there(name: &str) -> String {
    format!("{name} is no longer there. Connect it again, then pick it from the list.")
}

/// What a person is told when a device fails them: what happened and what they can do. An
/// adapter's refusal is already written for them; the technical text of a link failure goes to
/// the log, where the caller puts it.
pub fn user_words(error: &AdapterError) -> String {
    user_words_with(error, &canvas_diag::scrub::Scrubber::from_env())
}

/// The same words, with the scrubber supplied: a test can pass a fake profile (F4).
pub fn user_words_with(error: &AdapterError, scrubber: &canvas_diag::scrub::Scrubber) -> String {
    match error {
        // A `Protocol` error used to be printed verbatim. An adapter's refusal may be written
        // for a person, but a link failure carries raw technical text (#572). Keep the sentence
        // only when it is already plain; otherwise give the same next step as the other arms.
        AdapterError::Protocol(message) => {
            if plain_sentence(message) {
                // A device sentence can still name a profile path or a serial (F4).
                crate::api::scrub_errors::scrub_error_text(scrubber, message)
            } else {
                "The device did not answer as expected. Check that it is connected and press Read again."
                    .to_string()
            }
        }
        AdapterError::Unsupported(message) => (*message).to_string(),
        AdapterError::NotConnected => "The device is not connected. Check that it is switched on and \
            plugged in or paired, then press Read again."
            .to_string(),
        AdapterError::UnknownDevice(_) => no_longer_there("The device"),
        // A write carries its own sentence through the `Io` wrapper (see `write_failure`).
        // Other link and zone failures get the same plain words on a read as on a write.
        AdapterError::Io(_) | AdapterError::Zone { .. } => {
            canvas_adapters::write_failure::write_words(error).map(str::to_string).unwrap_or_else(|| {
                "The device stopped answering. Check that it is switched on and connected, then press Read again."
                    .to_string()
            })
        }
    }
}

/// True when a `Protocol` message is already a sentence a person can act on. A technical line
/// (`protocol:`, hex bytes, ids) goes only to the log; the caller gets the plain next step.
fn plain_sentence(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    if lower.starts_with("protocol:") || lower.starts_with("io:") {
        return false;
    }
    message.contains(' ') && message.ends_with(['.', '?', '!'])
}

/// True when the error means the device is gone or the link failed, not that the request was
/// wrong.
fn device_failure(error: &AdapterError) -> bool {
    matches!(error, AdapterError::Io(_) | AdapterError::NotConnected)
}

/// Keeps a copy of a kept values file the daemon cannot use beside it through the one
/// load-and-save rule (`storage::quarantine`): the original stays in place until the next save
/// replaces it. A failed copy is an error, so the hub has no path to save to and never writes
/// over the file (#909).
fn keep_unusable_copy(path: &Path) -> std::io::Result<()> {
    match crate::storage::quarantine(path) {
        Ok(Some(copy)) => {
            crate::storage::record_set_aside(path, &copy);
            Ok(())
        }
        Ok(None) => Ok(()),
        Err(error) => {
            tracing::warn!(
                path = %path.display(),
                error = %error,
                "could not keep a copy of the unusable kept peripheral values"
            );
            Err(error)
        }
    }
}

/// Reads the kept values file. A missing or empty file has nothing kept. One that does not
/// parse, or has another [`KEPT_FORMAT`], is copied aside, logged and ignored, never fatal
/// (#127); if the copy cannot be made it is an error, so the file is never written over.
/// The adapter version is not part of the check: an app update keeps the values.
fn load_kept_values(path: &Path) -> std::io::Result<BTreeMap<DeviceId, Kept>> {
    let Some(bytes) = crate::paths::read_checked(path)? else {
        return Ok(BTreeMap::new());
    };
    let bytes = crate::storage::without_bom(&bytes);
    if crate::storage::is_blank(bytes) {
        tracing::warn!(path = %path.display(), "peripheral-values.json is empty; nothing is kept");
        return Ok(BTreeMap::new());
    }
    // Looked at before the typed read: a newer format may have another shape (#1103).
    #[derive(serde::Deserialize)]
    struct Format {
        format: u64,
    }
    if serde_json::from_slice::<Format>(bytes).is_ok_and(|f| f.format > u64::from(KEPT_FORMAT)) {
        crate::storage::record_set_aside(path, "");
        return Err(std::io::Error::other(crate::storage::newer_words("peripheral-values.json")));
    }
    let file: KeptValuesFile = match serde_json::from_slice(bytes) {
        Ok(file) => file,
        Err(error) => {
            tracing::error!(
                path = %path.display(),
                error = %error,
                "peripheral-values.json did not parse; the kept peripheral values are ignored"
            );
            keep_unusable_copy(path)?;
            return Ok(BTreeMap::new());
        }
    };
    if file.format != KEPT_FORMAT {
        tracing::warn!(
            path = %path.display(),
            found = file.format,
            expected = KEPT_FORMAT,
            "peripheral-values.json has another format; its values are ignored"
        );
        keep_unusable_copy(path)?;
        return Ok(BTreeMap::new());
    }
    Ok(file
        .devices
        .into_iter()
        .map(|(id, values)| {
            (
                DeviceId(id),
                Kept {
                    adapter: values.adapter,
                    props: values.values,
                    read_at_ms: values.read_at_ms,
                    read_from: values.read_from,
                    mode: values.mode,
                    started_seq: 0,
                },
            )
        })
        .collect())
}

/// Starts the background refresh (#127): every second, it reads a device whose kept values are
/// missing or older than [`KEPT_STALE`], and only once Windows reports no keyboard or mouse
/// input for [`PERIPHERAL_IDLE_READ_S`]. Opening the view never triggers a read.
pub fn start_idle_refresh(app: Arc<App>) {
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(Duration::from_secs(1));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            if app.shutting_down.load(std::sync::atomic::Ordering::SeqCst) != 0 {
                return;
            }
            // A run that turned safe late reads nothing more (#577).
            if crate::scenes::safe_mode(&app) {
                continue;
            }
            let saved: Vec<DeviceId> = {
                let store = app.store.read().await;
                store
                    .peripherals
                    .peripherals
                    .iter()
                    .filter(|(_, access)| access.reads)
                    .map(|(id, _)| DeviceId(id.clone()))
                    .collect()
            };
            let due: Vec<DeviceId> =
                saved.into_iter().filter(|id| app.peripherals.due_for_background_read(id)).collect();
            // A device whose adapter opts out (the X6, #567) is never due: it is dropped here, so
            // the loop does not enumerate every pass for a device it will not read.
            let wanted = app.peripherals.background_readable(due).await;
            if wanted.is_empty() {
                continue;
            }
            // Only the devices the adapters can see: an unplugged device is not opened and does
            // not log a failure every pass. The enumeration is metadata only and cached.
            let found = app.peripherals.discover().await;
            let present: Vec<DeviceId> = wanted
                .into_iter()
                .filter(|id| found.iter().any(|info| &info.id == id))
                .collect();
            if present.is_empty() {
                continue;
            }
            app.peripherals.refresh_idle(&present).await;
        }
    });
}

/// Applies the saved access to every device that has one.
///
/// The devices the owner turned reads on are opened; the others are left closed. A device that
/// is not here is a warning, not an error: it comes back with the access it was given.
pub async fn apply_saved(app: &App) {
    let saved: Vec<(DeviceId, PeripheralAccess)> = {
        let store = app.store.read().await;
        store
            .peripherals
            .peripherals
            .iter()
            .map(|(id, access)| (DeviceId(id.clone()), access.clone()))
            .collect()
    };
    for (device, access) in saved {
        match app.peripherals.apply(&device, access.clone()).await {
            Ok(()) => tracing::info!(device = %device, reads = access.reads, writes = access.writes, "the saved peripheral access was applied"),
            Err(error) => tracing::warn!(device = %device, error = %error, "the saved peripheral access could not be applied"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use canvas_proto::peripheral::{PeripheralInfo, PeripheralKind, PeripheralSchema};

    #[test]
    fn a_plain_device_sentence_is_fully_scrubbed() {
        let scrubber = canvas_diag::scrub::Scrubber::new(
            Some(concat!("C:\\", "Use", "rs\\Alice").into()),
            Some("Alice".into()),
            None,
        );
        let error = AdapterError::Protocol(concat!(
            "could not read openrgb:SERIAL-42 from C:\\",
            "Use",
            "rs\\Alice\\device.json."
        ).to_string());
        let words = user_words_with(&error, &scrubber);
        assert!(!words.to_ascii_lowercase().contains("alice"), "{words}");
        assert!(!words.contains("SERIAL-42"), "{words}");
        assert_eq!(words.matches("the device").count(), 1, "{words}");
    }

    /// A peripheral that is never opened for real: it takes the sink the daemon gives it, calls
    /// it on a thread of its own and then keeps the read open, so the test can cancel the read
    /// while the sink is still at the hook.
    struct HeldPeripheral {
        id: DeviceId,
        connected: StdMutex<bool>,
        sink: StdMutex<Option<ReadSink>>,
        battery: Option<(Option<u8>, bool)>,
        dpi_stage: Option<u8>,
    }

    impl HeldPeripheral {
        fn new(id: DeviceId) -> Self {
            Self {
                id,
                connected: StdMutex::new(false),
                sink: StdMutex::new(None),
                battery: Some((Some(77), false)),
                dpi_stage: None,
            }
        }

        fn with_battery(mut self, battery: Option<(Option<u8>, bool)>) -> Self {
            self.battery = battery;
            self
        }

        fn with_dpi_stage(mut self, stage: Option<u8>) -> Self {
            self.dpi_stage = stage;
            self
        }
    }

    #[async_trait::async_trait]
    impl canvas_proto::traits::PeripheralAdapter for HeldPeripheral {
        fn name(&self) -> &'static str {
            "held"
        }

        async fn connect(&mut self) -> Result<(), AdapterError> {
            *self.connected.lock().unwrap() = true;
            Ok(())
        }

        async fn disconnect(&mut self) -> Result<(), AdapterError> {
            *self.connected.lock().unwrap() = false;
            Ok(())
        }

        fn is_connected(&self) -> bool {
            *self.connected.lock().unwrap()
        }

        async fn discover(&mut self) -> Result<Vec<PeripheralInfo>, AdapterError> {
            Ok(vec![PeripheralInfo {
                battery: None,
                charging: None,
                settings_rev: 0,
                id: self.id.clone(),
                name: "Held Mouse".into(),
                vendor: "fake".into(),
                kind: PeripheralKind::Mouse,
                adapter: "held".into(),
                serial: String::new(),
                location: String::new(),
                connected: true,
                connection: None,
                connections: Vec::new(),
            }])
        }

        async fn describe(&mut self, device: &DeviceId) -> Result<PeripheralSchema, AdapterError> {
            if &self.id != device {
                return Err(AdapterError::UnknownDevice(device.clone()));
            }
            Ok(PeripheralSchema {
                device: device.clone(),
                kind: PeripheralKind::Mouse,
                sections: Vec::new(),
                read_only: Vec::new(),
                unreported: Vec::new(),
            })
        }

        async fn read_settings(&mut self, _device: &DeviceId) -> Result<Props, AdapterError> {
            // The sink runs on a thread of its own: the hook holds it at the gate, and a read that
            // is held must not block the runtime.
            if let Some(sink) = self.sink.lock().unwrap().clone() {
                tokio::task::spawn_blocking(move || sink(ReadProgress::reading(1, 2)));
            }
            // The read stays open until the request is dropped.
            std::future::pending::<()>().await;
            Ok(Props::new())
        }

        async fn write_settings(
            &mut self,
            _device: &DeviceId,
            _props: &Props,
        ) -> Result<(), AdapterError> {
            Ok(())
        }

        fn writes_enabled(&self) -> bool {
            true
        }
    }

    impl canvas_adapters::resume::ResumeBehavior for HeldPeripheral {
        fn on_resume(&self) -> canvas_adapters::resume::OnResume {
            // A test fake: it holds no mode.
            canvas_adapters::resume::OnResume::NothingToRestore
        }
    }

    #[async_trait::async_trait]
    impl Peripheral for HeldPeripheral {
        fn set_config_writes(&mut self, _on: bool) {}

        fn set_read_sink(&mut self, sink: Option<ReadSink>) {
            *self.sink.lock().unwrap() = sink;
        }

        async fn battery(&mut self) -> Option<(Option<u8>, bool)> {
            self.battery
        }

        fn dpi_stage_from_event(&self) -> Option<u8> {
            self.dpi_stage
        }
    }

    /// #566: a list made while a device read holds the adapters does not wait for it, and it
    /// still shows the battery the device last reported.
    #[tokio::test]
    async fn a_list_during_a_device_read_answers_at_once_with_the_last_battery_566() {
        let id = DeviceId("held:battery".into());
        let hub = PeripheralHub::new(vec![Box::new(HeldPeripheral::new(id.clone()))]);
        hub.apply(&id, PeripheralAccess { reads: true, writes: false , extra: Default::default() }).await.unwrap();
        let found = hub.discover().await;
        assert_eq!(hub.with_batteries(found.clone()).await[0].battery, Some(77));

        let _read = hub.adapters.lock().await; // what a device read holds
        let during = tokio::time::timeout(Duration::from_secs(1), hub.with_batteries(found))
            .await
            .expect("the list does not wait for the device read");
        assert_eq!(during[0].battery, Some(77), "the last reading is served");
        assert_eq!(during[0].settings_rev, 0, "the rev is served on the fallback path too");
    }

    /// #937 F1: a DPI press the button reported moves the kept active stage (display only)
    /// and bumps `settings_rev` once, so a plain GET serves the new stage and an open page
    /// reloads. A second list with the same stage bumps nothing.
    #[tokio::test]
    async fn a_dpi_press_moves_the_kept_stage_and_bumps_the_rev_once() {
        let id = DeviceId("held:dpi".into());
        let fake = HeldPeripheral::new(id.clone()).with_dpi_stage(Some(4));
        let hub = PeripheralHub::new(vec![Box::new(fake)]);
        hub.apply(&id, PeripheralAccess { reads: true, writes: false , extra: Default::default() }).await.unwrap();
        let mut props = Props::new();
        props.insert(
            "dpi-active-stage".into(),
            canvas_proto::props::PropValue::Choice("2".into()),
        );
        hub.reads.lock().unwrap().insert(
            id.clone(),
            Kept { adapter: "held".into(), props, read_at_ms: 1, read_from: None, mode: None, started_seq: 0 },
        );
        let found = hub.discover().await;
        let rev_before = found[0].settings_rev;
        let out = hub.with_batteries(found).await;
        assert_eq!(
            hub.kept(&id).unwrap().get("dpi-active-stage"),
            Some(&canvas_proto::props::PropValue::Choice("4".into())),
            "the kept stage follows the button"
        );
        assert_eq!(out[0].settings_rev, rev_before + 1, "the rev bumps when kept values move");
        let again = hub.with_batteries(out.clone()).await;
        assert_eq!(again[0].settings_rev, rev_before + 1, "an unchanged stage bumps nothing");
    }

    /// #937 F2: a charging report with no trusted level serves `charging` with no level, on
    /// the live path and on the cached fallback path alike.
    #[tokio::test]
    async fn a_charging_report_with_no_level_is_served_without_a_number() {
        let id = DeviceId("held:charging".into());
        let fake = HeldPeripheral::new(id.clone()).with_battery(Some((None, true)));
        let hub = PeripheralHub::new(vec![Box::new(fake)]);
        hub.apply(&id, PeripheralAccess { reads: true, writes: false , extra: Default::default() }).await.unwrap();
        let found = hub.discover().await;
        let out = hub.with_batteries(found.clone()).await;
        assert_eq!(out[0].battery, None, "no trusted level is shown as a number");
        assert_eq!(out[0].charging, Some(true), "the charging state is kept");

        let _read = hub.adapters.lock().await;
        let during = hub.with_batteries(found).await;
        assert_eq!(during[0].battery, None);
        assert_eq!(during[0].charging, Some(true), "the cached reading keeps charging");
    }

    /// The check of the flag and the write of the stage are one step: a report that arrives after
    /// the read ended must not bring the stage back.
    ///
    /// The hook holds the sink between the check and the write, so the clear of the ended read
    /// lands exactly there. With the check and the write under one lock the clear waits for the
    /// sink and takes the stage away again. With the old order (the check outside the lock) the
    /// clear slips in between, the sink writes the stage afterwards and the stage comes back:
    /// this test fails on that order every run.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_report_that_arrives_after_the_read_ended_does_not_bring_the_stage_back() {
        sink_hook::reset();
        let id = DeviceId("held:one".into());
        let hub = Arc::new(PeripheralHub::new(
            vec![Box::new(HeldPeripheral::new(id.clone()))],
        ));

        let reader = {
            let hub = hub.clone();
            let id = id.clone();
            tokio::spawn(async move { hub.read_fresh(&id).await })
        };

        // The sink is at the gate: it has checked the flag and has not written the stage yet.
        sink_hook::wait_until_reached();
        // And it is still there: the gate holds it. A gate that let the sink straight through
        // would make this test pass without the race ever happening, so the sink is given a
        // moment to write its stage, and it must not have written it.
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(
            !sink_hook::written_yet(),
            "the sink was not held at the gate: the race was not tested"
        );

        // The reader goes away while the sink waits: the stage is cleared.
        reader.abort();
        // The clear takes the lock, and the sink holds it: on the fixed order the clear waits for
        // the gate, and on the old one it finishes right away. The test waits a moment to see
        // which happened, then lets the sink write.
        let mut reader = reader;
        let cleared = tokio::time::timeout(Duration::from_secs(1), &mut reader).await.is_ok();
        sink_hook::open();
        // The sink has written its stage.
        sink_hook::wait_until_written();
        if !cleared {
            // The clear was waiting for the lock: it runs now that the sink is done.
            let _ = tokio::time::timeout(Duration::from_secs(10), &mut reader).await;
        }

        assert_eq!(
            hub.read_progress(&id),
            ReadProgress::IDLE,
            "a report that arrived after the read ended brought the stage back"
        );
        sink_hook::reset();
    }

    /// The proof that a gate that never opens fails the test and does not hang the binary.
    ///
    /// It runs only when CANVAS_RGB_GATE_NEVER_OPENS is set: the other test opens the gate
    /// itself, so the "never opens" case has to be asked for. The wait gives up after
    /// GATE_TIMEOUT, the test fails, and the guard opens the gate on the way out: the worker
    /// that is blocked at the gate is released, so the binary ends with the failure instead of
    /// hanging on it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_gate_that_never_opens_fails_the_test_and_does_not_hang_the_binary() {
        if !sink_hook::never_opens() {
            eprintln!(
                "skipped: set CANVAS_RGB_GATE_NEVER_OPENS=1 to run the never-opening gate proof"
            );
            return;
        }
        sink_hook::reset();
        let id = DeviceId("held:never".into());
        let hub = Arc::new(PeripheralHub::new(
            vec![Box::new(HeldPeripheral::new(id.clone()))],
        ));
        let _reader = {
            let hub = hub.clone();
            let id = id.clone();
            tokio::spawn(async move { hub.read_fresh(&id).await })
        };
        // The sink is at the gate and nothing opens it: the wait gives up and the test fails.
        sink_hook::wait_until_reached();
        sink_hook::wait_until_written();
        // The wait above gives up and panics: this line is only reached if it does not.
        panic!("the wait for the sink to write its stage should have given up");
    }

    /// The never-opening gate, run in the default suite.
    ///
    /// The proof above needs CANVAS_RGB_GATE_NEVER_OPENS, so a plain `cargo test` skips it and a
    /// regression of the guard (a binary that hangs after the failure) would only show as a CI
    /// job that never ends. This test runs the proof as a child process of this same test binary
    /// under a hard deadline: the child must fail, with the wait's own message, before the
    /// deadline. A child that is still running at the deadline is killed and the test fails.
    #[test]
    fn a_gate_that_never_opens_ends_the_binary_with_a_failure_within_the_deadline() {
        use std::io::Read;
        use std::process::{Command, Stdio};

        /// Far over the 10 s the wait gives up after, far under what a hung job costs.
        const HARD_DEADLINE: Duration = Duration::from_secs(45);

        let exe = std::env::current_exe().expect("the path of this test binary");
        // `module_path!()` starts with the crate's name; the test harness names tests without it.
        let module = module_path!().split_once("::").map_or("", |(_, rest)| rest);
        let proof = format!("{module}::a_gate_that_never_opens_fails_the_test_and_does_not_hang_the_binary");

        // token: the test runner's own, non-elevated; the child is this same test binary.
        let mut child = Command::new(exe)
            .args([proof.as_str(), "--exact", "--test-threads=1", "--nocapture"])
            .env("CANVAS_RGB_GATE_NEVER_OPENS", "1")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the proof starts");
        // Drained on threads, so a child that writes a lot cannot block on a full pipe.
        let drain = |mut pipe: Box<dyn Read + Send>| {
            std::thread::spawn(move || {
                let mut text = String::new();
                let _ = pipe.read_to_string(&mut text);
                text
            })
        };
        let out = drain(Box::new(child.stdout.take().expect("piped")));
        let err = drain(Box::new(child.stderr.take().expect("piped")));

        let started = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().expect("the child can be polled") {
                break Some(status);
            }
            if started.elapsed() > HARD_DEADLINE {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let text = format!("{}{}", out.join().unwrap_or_default(), err.join().unwrap_or_default());

        let status = status.unwrap_or_else(|| {
            panic!("a gate that never opens hung the binary for {HARD_DEADLINE:?}; the guard no longer releases it
{text}")
        });
        assert!(!status.success(), "a gate that never opens must fail the test, not pass it
{text}");
        assert!(
            text.contains("gave up"),
            "the child failed, but not with the wait's own message
{text}"
        );
    }

    #[test]
    fn the_controller_write_gate_is_the_one_gate_for_the_pad_and_the_rings() {
        // The daemon turns the gate through the `Peripheral` trait; the ring adapter reads it from
        // the shared vendor handle. No hardware is touched: nothing connects.
        let handle = canvas_adapters::eightbitdo_ultimate2::VendorHandle::new();
        let mut pad =
            canvas_adapters::eightbitdo_ultimate2::EightBitDoUltimate2::with_handle(handle.clone());
        assert!(!handle.writes_enabled(), "off until the daemon says otherwise");
        Peripheral::set_config_writes(&mut pad, true);
        assert!(handle.writes_enabled());
        Peripheral::set_config_writes(&mut pad, false);
        assert!(!handle.writes_enabled());
    }

    #[test]
    fn an_unknown_device_has_both_off() {
        let file = PeripheralsFile::default();
        let access = file.access(&DeviceId("fake:one".into()));
        assert!(!access.reads);
        assert!(!access.writes);
    }

    #[test]
    fn the_access_is_saved_per_device_id() {
        let mut file = PeripheralsFile::default();
        let device = DeviceId("fake:one".into());
        file.set(&device, PeripheralAccess { reads: true, writes: true , extra: Default::default() });
        assert_eq!(file.access(&device), PeripheralAccess { reads: true, writes: true , extra: Default::default() });
        // Another device is untouched.
        assert_eq!(file.access(&DeviceId("fake:two".into())), PeripheralAccess::default());
    }

    /// A both-off access is what a device that is not in the file already has, so it stores no
    /// entry (#684).
    #[test]
    fn a_both_off_access_removes_the_entry_instead_of_storing_it() {
        let mut file = PeripheralsFile::default();
        let device = DeviceId("fake:one".into());
        file.set(&device, PeripheralAccess { reads: true, writes: false , extra: Default::default() });
        assert!(file.peripherals.contains_key(&device.0));
        file.set(&device, PeripheralAccess { reads: false, writes: false , extra: Default::default() });
        assert!(!file.peripherals.contains_key(&device.0), "a both-off set leaves no entry");
        assert_eq!(file.access(&device), PeripheralAccess::default());
    }

    #[test]
    fn the_file_round_trips_through_json() {
        let mut file = PeripheralsFile::default();
        file.set(
            &DeviceId("fake:one".into()),
            PeripheralAccess { reads: true, writes: false , extra: Default::default() },
        );
        let text = serde_json::to_string(&file).expect("serializes");
        let back: PeripheralsFile = serde_json::from_str(&text).expect("parses");
        assert_eq!(back, file);
        let empty: PeripheralsFile = serde_json::from_str(r#"{"schema_version":1}"#)
            .expect("a missing list is empty");
        assert!(empty.peripherals.is_empty());
    }

    #[test]
    fn the_wait_after_a_failed_background_read_doubles_up_to_thirty_minutes() {
        let mut wait = None;
        let mut seen = Vec::new();
        for _ in 0..8 {
            let next = backoff_after(BACKOFF_BASE, wait);
            seen.push(next.as_secs() / 60);
            wait = Some(next);
        }
        assert_eq!(seen, vec![1, 2, 4, 8, 16, 30, 30, 30], "minutes");
    }

    #[test]
    fn a_device_failure_is_not_a_refusal() {
        assert!(device_failure(&AdapterError::NotConnected));
        assert!(device_failure(&AdapterError::Io(std::io::Error::other("gone"))));
        assert!(!device_failure(&AdapterError::Protocol("no such setting".into())));
        assert!(!device_failure(&AdapterError::Unsupported("writes are off")));
    }
    /// #1172: another use of the adapters, such as a background read, is waited for. Only a second
    /// create is told that one is being created.
    #[tokio::test]
    async fn a_create_waits_for_a_read_and_refuses_only_a_second_create() {
        use canvas_adapters::eightbitdo_ultimate2::CREATE_IN_PROGRESS;
        let hub = Arc::new(PeripheralHub::new(Vec::new()));
        let id = DeviceId("eightbitdo-ultimate-2:2dc8".into());
        let reading = hub.adapters.lock().await;
        let first = tokio::spawn({
            let (hub, id) = (hub.clone(), id.clone());
            async move { hub.create_profile(&id, true).await }
        });
        while !hub.creating.load(std::sync::atomic::Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
        let second = hub.create_profile(&id, true).await.unwrap_err().to_string();
        assert!(second.contains(CREATE_IN_PROGRESS), "{second}");
        assert!(!first.is_finished(), "the first one waits for the read");
        drop(reading);
        // The hub has no device here, so the first one gets past the wait and says that.
        let first = first.await.unwrap().unwrap_err().to_string();
        assert!(!first.contains(CREATE_IN_PROGRESS), "{first}");
        let again = hub.create_profile(&id, true).await.unwrap_err().to_string();
        assert!(!again.contains(CREATE_IN_PROGRESS), "{again}");
    }

    /// A kept-values write parked on the disk, whose caller then goes away, still owns the file: a
    /// later save waits for it instead of writing beside it on the shared temp name, and the file
    /// that ends up on disk holds the newer values (#241).
    #[tokio::test]
    async fn a_kept_values_write_outlives_its_caller_and_the_next_one_waits_for_it() {
        let home = std::env::temp_dir()
            .join(format!("canvas-rgb-kept-writer-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).expect("the home is created");
        let hub = Arc::new(PeripheralHub::with_home(Vec::new(), home.clone()));
        let id = DeviceId("kept:mouse".into());
        let set = |value: f64| {
            let mut props = Props::new();
            props.insert("dpi".into(), canvas_proto::props::PropValue::Number(value));
            hub.reads.lock().unwrap().insert(
                id.clone(),
                Kept { adapter: "held".into(), props, read_at_ms: 1, read_from: None, mode: None, started_seq: 0 },
            );
        };

        // Lets every parked write go even when an assertion fails, so the runtime can shut down.
        struct Release(crate::storage::WriteGate);
        impl Drop for Release {
            fn drop(&mut self) {
                self.0.release();
            }
        }
        let gate = crate::storage::write_gate_in(&home);
        gate.hold();
        let _release = Release(gate.clone());
        set(800.0);
        let first = tokio::spawn({
            let hub = Arc::clone(&hub);
            async move { hub.save_kept().await }
        });
        let deadline = Instant::now() + Duration::from_secs(20);
        while gate.parked() == 0 {
            assert!(Instant::now() < deadline, "the first write never reached the disk");
            tokio::task::yield_now().await;
        }

        // The first caller goes away mid-write; a second save starts with newer values.
        first.abort();
        assert!(first.await.is_err(), "the first caller was cancelled");
        set(1600.0);
        let second = tokio::spawn({
            let hub = Arc::clone(&hub);
            async move { hub.save_kept().await }
        });
        // Two writes must never be on the disk at once. Wait (bounded) for a second one to show
        // up in the gate; with the writer held it never does.
        let until = Instant::now() + Duration::from_millis(500);
        while gate.parked() < 2 && Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(gate.parked(), 1, "a second write reached the disk beside the first");

        gate.release();
        tokio::time::timeout(Duration::from_secs(20), second)
            .await
            .expect("the second save finished")
            .expect("the second save did not panic");
        let bytes = std::fs::read(kept_values_path(&home)).expect("the kept values file exists");
        let file: KeptValuesFile = serde_json::from_slice(&bytes).expect("the file parses");
        let kept = file.devices.get("kept:mouse").expect("the device is in the file");
        assert_eq!(
            kept.values.get("dpi"),
            Some(&canvas_proto::props::PropValue::Number(1600.0)),
            "the file holds the newer values"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    /// #572: the one user-facing helper gives a whole sentence for a zone or link failure. The
    /// device id, the zone number and the adapter's reason stay in the log, where `adapter_failure`
    /// puts them.
    #[test]
    fn a_zone_failure_is_told_in_plain_words_by_the_shared_helper() {
        let words = user_words(&AdapterError::Zone {
            device: DeviceId("8bitdo-ultimate2:2dc8".into()),
            zone: 3,
            reason: "reply 0x81 failed crc".into(),
        });
        assert_eq!(
            words,
            "The device stopped answering. Check that it is switched on and connected, then press Read again."
        );
        assert!(!words.contains("2dc8") && !words.contains("0x81"), "{words}");
        assert!(words.starts_with(char::is_uppercase), "{words}");
    }

    /// #1103: values kept by a newer version are not copied aside and written over.
    #[test]
    fn a_newer_kept_values_file_is_left_alone() {
        for (n, text) in [r#"{"format":99,"devices":{}}"#, r#"{"format":99,"devices":"a new shape"}"#].iter().enumerate() {
            let dir = std::env::temp_dir().join(format!("canvas-rgb-kept-newer-{n}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("peripheral-values.json");
            std::fs::write(&path, text).unwrap();
            assert!(load_kept_values(&path).is_err(), "it must block the writes: {text}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), *text);
            assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no copy is made");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}
