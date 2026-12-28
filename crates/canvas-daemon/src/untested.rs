//! Runtime manager for untested drivers (#1168).
//!
//! Keeps `untested-drivers.json` (fail-closed: unreadable or invalid means everything off),
//! checks presence via the read-only HID inventory (`App::hid_listing`), enforces firmware release
//! pinning, suppresses OpenRGB before opening a driver, and rolls back to off with OpenRGB playing
//! again if any step fails.
//!
//! A saved driver is switched on only once OpenRGB's list is known (or OpenRGB is known to be
//! down), every later list is screened again, and [`spawn_watch`] drops the handle of a device
//! that went away and opens it again when it returns.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use tokio::time::Instant;

use canvas_adapters::drive::{is_driven_with, vid_pid_pattern};
use canvas_adapters::inventory::HidSeen;
use canvas_adapters::untested::{
    driver_device_id, has_second_unit, open_guarded, openrgb_conflict, openrgb_copies,
    parse_state, present_release, second_unit_reason, DriverOpener, EnabledDriver,
    RealDriverOpener, UntestedDriver, UntestedState, STATE_FORMAT, UNTESTED,
};
use canvas_proto::device::{DeviceId, DeviceInfo, DriversResponse, UntestedDriverInfo};
use canvas_proto::traits::DeviceAdapter;

use crate::api::ApiFailure;
use crate::state::App;

/// Active untested driver adapters keyed by `untested:<driver_id>`.
pub type UntestedAdapterMap = Arc<tokio::sync::Mutex<BTreeMap<DeviceId, Box<dyn DeviceAdapter>>>>;

/// Failed connects in a row (about 13 s of the supervisor's backoff) before OpenRGB is known to
/// be down, so a saved driver no longer waits for its list.
const DOWN_BEFORE_RESTORE: u32 = 6;

/// Failed opens and failed sends of a driver, without [`STEADY`] of working between them,
/// before it is turned off.
const OPEN_TRIES: u8 = 5;

/// How long a driver has to stay open with no failed send before its failures are forgotten.
const STEADY: Duration = Duration::from_secs(60);

/// How often a running or waiting driver's device is looked for.
const WATCH_EVERY: Duration = Duration::from_secs(2);

/// What a saved driver's start waits for.
#[derive(Default)]
struct Restore {
    requested: bool,
    openrgb_known: bool,
    downs: u32,
}

/// Uppercase `VID_XXXX&PID_YYYY` tokens and whole OpenRGB ids currently suppressed from OpenRGB.
pub type SuppressedSet = Arc<RwLock<BTreeSet<String>>>;

/// Manages the lifecycle and state of untested drivers for one [`App`].
pub struct UntestedManager {
    drivers: &'static [UntestedDriver],
    opener: Arc<dyn DriverOpener>,
    adapters: UntestedAdapterMap,
    suppressed: SuppressedSet,
    sync_global_drive: bool,
    state_path: PathBuf,
    state: tokio::sync::Mutex<UntestedState>,
    last_errors: Mutex<BTreeMap<String, String>>,
    removed_openrgb: Mutex<BTreeMap<String, Vec<DeviceInfo>>>,
    toggle_lock: tokio::sync::Mutex<()>,
    restore: Mutex<Restore>,
    /// Saved drivers that are off only until their device can be opened.
    waiting: Mutex<BTreeSet<String>>,
    /// Failed opens and sends of each driver since it last worked for [`STEADY`].
    tries: Mutex<BTreeMap<String, u8>>,
    /// The suppressed OpenRGB ids of each driver.
    matched: Mutex<BTreeMap<String, BTreeSet<DeviceId>>>,
    /// Set by a driver's transport when a send to its device failed, and when it was opened.
    lost: Mutex<BTreeMap<String, (Arc<AtomicBool>, Instant)>>,
}

impl UntestedManager {
    /// Default empty manager for isolated tests and apps without global drive syncing.
    pub fn empty(state_path: PathBuf) -> Self {
        Self::with_table(UNTESTED, Arc::new(RealDriverOpener), state_path, false)
    }

    /// Production manager wired to the shipped [`UNTESTED`] table and global drive rule.
    pub fn new_global(state_path: PathBuf) -> Self {
        Self::with_table(UNTESTED, Arc::new(RealDriverOpener), state_path, true)
    }

    /// Builds a manager over an explicit driver table and opener (used by tests with fake drivers).
    pub fn with_table(
        drivers: &'static [UntestedDriver],
        opener: Arc<dyn DriverOpener>,
        state_path: PathBuf,
        sync_global_drive: bool,
    ) -> Self {
        let state = load_state_fail_closed(&state_path);
        Self {
            drivers,
            opener,
            adapters: Arc::new(tokio::sync::Mutex::new(BTreeMap::new())),
            suppressed: Arc::new(RwLock::new(BTreeSet::new())),
            sync_global_drive,
            state_path,
            state: tokio::sync::Mutex::new(state),
            last_errors: Mutex::new(BTreeMap::new()),
            removed_openrgb: Mutex::new(BTreeMap::new()),
            toggle_lock: tokio::sync::Mutex::new(()),
            restore: Mutex::default(),
            waiting: Mutex::default(),
            tries: Mutex::default(),
            matched: Mutex::default(),
            lost: Mutex::default(),
        }
    }

    /// Shared adapter map handed to [`crate::composite::CompositeAdapter`].
    pub fn adapters_slot(&self) -> UntestedAdapterMap {
        Arc::clone(&self.adapters)
    }

    /// Shared OpenRGB suppression set handed to [`crate::composite::CompositeAdapter`].
    pub fn suppressed_slot(&self) -> SuppressedSet {
        Arc::clone(&self.suppressed)
    }

    /// True when the daemon may drive `id` (checks static `NOT_DRIVEN` and active untested set).
    pub fn is_driven(&self, id: &DeviceId) -> bool {
        let set = self.suppressed.read().unwrap_or_else(|e| e.into_inner());
        is_driven_with(id, &set)
    }

    /// Records an error visible in [`DriversResponse`].
    pub fn record_error(&self, driver_id: &str, message: impl Into<String>) {
        self.last_errors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(driver_id.to_string(), message.into());
    }

    fn clear_error(&self, driver_id: &str) {
        self.last_errors.lock().unwrap_or_else(|e| e.into_inner()).remove(driver_id);
    }

    /// Takes `driver`'s device away from OpenRGB: its VID:PID, and each listed copy by id.
    fn suppress(&self, driver: &UntestedDriver, copies: &[DeviceId]) {
        let mut set = self.suppressed.write().unwrap_or_else(|e| e.into_inner());
        set.insert(vid_pid_pattern(driver.vid, driver.pid));
        if self.sync_global_drive {
            canvas_adapters::drive::suppress_vid_pid(driver.vid, driver.pid);
        }
        let mut matched = self.matched.lock().unwrap_or_else(|e| e.into_inner());
        let ids = matched.entry(driver.id.to_string()).or_default();
        for id in copies {
            set.insert(id.0.to_ascii_uppercase());
            if self.sync_global_drive {
                canvas_adapters::drive::suppress_id(id);
            }
            ids.insert(id.clone());
        }
    }

    fn allow(&self, driver: &UntestedDriver) {
        let ids = self
            .matched
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(driver.id)
            .unwrap_or_default();
        let mut set = self.suppressed.write().unwrap_or_else(|e| e.into_inner());
        set.remove(&vid_pid_pattern(driver.vid, driver.pid));
        for id in &ids {
            set.remove(&id.0.to_ascii_uppercase());
        }
        if self.sync_global_drive {
            canvas_adapters::drive::allow_vid_pid(driver.vid, driver.pid);
            ids.iter().for_each(canvas_adapters::drive::allow_id);
        }
    }

    /// Stops OpenRGB frames to these copies and returns them, removed from `devices`.
    async fn hand_over(
        &self,
        app: &Arc<App>,
        driver: &UntestedDriver,
        copies: &[DeviceId],
        devices: &mut Vec<DeviceInfo>,
    ) -> Vec<DeviceInfo> {
        self.suppress(driver, copies);
        let pattern = vid_pid_pattern(driver.vid, driver.pid);
        crate::device_sync::stop_sinks_matching(app, |id| {
            copies.contains(id) || id.0.to_ascii_uppercase().contains(&pattern)
        })
        .await;
        let (taken, kept): (Vec<_>, Vec<_>) =
            std::mem::take(devices).into_iter().partition(|d| copies.contains(&d.id));
        *devices = kept;
        taken
    }

    async fn is_active(&self, driver_id: &str) -> bool {
        let key = driver_device_id(driver_id);
        self.adapters.lock().await.contains_key(&key)
    }

    fn find_driver(&self, id: &str) -> Option<&'static UntestedDriver> {
        self.drivers.iter().find(|d| d.id == id)
    }

    async fn saved(&self, driver_id: &str) -> Option<EnabledDriver> {
        self.state.lock().await.on.iter().find(|e| e.id == driver_id).cloned()
    }

    fn waiting(&self) -> std::sync::MutexGuard<'_, BTreeSet<String>> {
        self.waiting.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn tries(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, u8>> {
        self.tries.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Counts one failed open or send. True when the driver has used up its tries.
    fn count_failure(&self, driver_id: &str) -> bool {
        let mut tries = self.tries();
        let count = tries.entry(driver_id.to_string()).or_default();
        *count = count.saturating_add(1);
        *count >= OPEN_TRIES
    }

    /// Turns a driver that keeps failing off, saved too, so the row, the file and the next start
    /// say the same.
    async fn give_up(&self, app: &Arc<App>, driver: &'static UntestedDriver) {
        let reason = match self.turn_off_inner(app, driver).await {
            Ok(()) => format!("{} failed {OPEN_TRIES} times, so canvas-rgb turned it off.", driver.name),
            Err(e) => {
                tracing::warn!(driver = driver.id, error = %e.message, "could not save off");
                format!(
                    "{} failed {OPEN_TRIES} times, and turning it off could not be saved, so it is tried again at the next start.",
                    driver.name
                )
            }
        };
        self.record_error(driver.id, reason);
    }

    /// Asks for every saved driver to be switched on. It happens at once when OpenRGB's list is
    /// already known, and otherwise with its first list, or once OpenRGB is known to be down.
    ///
    /// Drivers that are not saved, or whose firmware release changed, are never opened.
    pub async fn apply_saved(&self, app: &Arc<App>) {
        self.restore.lock().unwrap_or_else(|e| e.into_inner()).requested = true;
        self.restore_if_due(app).await;
    }

    /// The supervisor could not reach OpenRGB.
    pub async fn on_openrgb_down(&self, app: &Arc<App>) {
        {
            let mut restore = self.restore.lock().unwrap_or_else(|e| e.into_inner());
            restore.downs = restore.downs.saturating_add(1);
            restore.openrgb_known |= restore.downs >= DOWN_BEFORE_RESTORE;
        }
        self.restore_if_due(app).await;
    }

    /// Runs the asked-for restore, once, when OpenRGB's state is known.
    pub async fn restore_if_due(&self, app: &Arc<App>) {
        let _guard = self.toggle_lock.lock().await;
        {
            let mut restore = self.restore.lock().unwrap_or_else(|e| e.into_inner());
            if !(restore.requested && restore.openrgb_known) {
                return;
            }
            restore.requested = false;
        }
        if self.drivers.is_empty() {
            return;
        }
        let saved: Vec<EnabledDriver> = self.state.lock().await.on.clone();
        for entry in saved {
            if self.find_driver(&entry.id).is_some() && !self.is_active(&entry.id).await {
                self.waiting().insert(entry.id);
            }
        }
        match list_hid(app).await {
            Ok(listed) => self.open_waiting(app, &listed).await,
            Err(e) => {
                tracing::warn!(error = %e, "could not list HID devices to restore untested drivers")
            }
        }
    }

    /// Screens one OpenRGB device list before anything uses it: OpenRGB's copy of a running
    /// driver's device is taken out, and a device that cannot be told apart switches the driver
    /// off.
    pub async fn screen(&self, app: &Arc<App>, devices: &mut Vec<DeviceInfo>) {
        let _guard = self.toggle_lock.lock().await;
        self.restore.lock().unwrap_or_else(|e| e.into_inner()).openrgb_known = true;
        for driver in self.drivers {
            if !self.is_active(driver.id).await {
                continue;
            }
            let key = driver_device_id(driver.id);
            let prefix = format!("{}:", key.0);
            let own = |d: &DeviceInfo| d.id == key || d.id.0.starts_with(&prefix);
            if let Some(reason) = openrgb_conflict(driver, devices) {
                if let Err(e) = self.turn_off_inner(app, driver).await {
                    tracing::warn!(driver = driver.id, error = %e.message, "could not save off");
                }
                self.record_error(driver.id, reason);
                devices.retain(|d| !own(d));
                continue;
            }
            let copies = openrgb_copies(driver, devices);
            let taken = self.hand_over(app, driver, &copies, devices).await;
            if !taken.is_empty() {
                let mut removed = self.removed_openrgb.lock().unwrap_or_else(|e| e.into_inner());
                let held = removed.entry(driver.id.to_string()).or_default();
                held.retain(|h| !taken.iter().any(|t| t.id == h.id));
                held.extend(taken);
            }
            // A list read before the driver came on must not drop its row.
            if !devices.iter().any(own) {
                devices.extend(app.devices.read().await.iter().filter(|d| own(d)).cloned());
            }
        }
    }

    /// One look at the running and waiting drivers' devices: drops the handle of a device that
    /// went away, and opens a driver whose device is back.
    pub async fn poll(&self, app: &Arc<App>) {
        let _guard = self.toggle_lock.lock().await;
        let active: Vec<&'static UntestedDriver> = {
            let adapters = self.adapters.lock().await;
            self.drivers.iter().filter(|d| adapters.contains_key(&driver_device_id(d.id))).collect()
        };
        if active.is_empty() && self.waiting().is_empty() {
            return;
        }
        let listed = match list_hid(app).await {
            Ok(listed) => listed,
            Err(e) => {
                tracing::debug!(error = %e, "could not list HID devices");
                return;
            }
        };
        for driver in active {
            let release = present_release(&listed, driver);
            let saved = self.saved(driver.id).await.map(|e| e.release);
            let link = self
                .lost
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(driver.id)
                .map(|(flag, since)| (flag.load(Ordering::SeqCst), since.elapsed()));
            let failed = link.is_some_and(|(failed, _)| failed);
            if release.is_some()
                && release == saved
                && !failed
                && !has_second_unit(&listed, driver)
            {
                if link.is_some_and(|(_, up)| up >= STEADY) {
                    self.tries().remove(driver.id);
                }
                continue;
            }
            tracing::info!(driver = driver.id, "the device of an untested driver was lost");
            // A send that failed on a device that is still there counts against the driver.
            if failed && release.is_some() && release == saved && self.count_failure(driver.id) {
                self.give_up(app, driver).await;
                continue;
            }
            self.stop_driver(app, driver, release.is_some()).await;
            self.waiting().insert(driver.id.to_string());
        }
        self.open_waiting(app, &listed).await;
    }

    async fn open_waiting(&self, app: &Arc<App>, listed: &[HidSeen]) {
        let waiting: Vec<String> = self.waiting().iter().cloned().collect();
        for id in waiting {
            let (Some(driver), Some(entry)) = (self.find_driver(&id), self.saved(&id).await) else {
                self.waiting().remove(&id);
                continue;
            };
            // Absent, or another release: it stays off until the saved unit is back.
            if present_release(listed, driver) != Some(entry.release) {
                continue;
            }
            if has_second_unit(listed, driver) {
                self.record_error(driver.id, second_unit_reason(driver));
                continue;
            }
            let conflict = openrgb_conflict(driver, &app.devices.read().await);
            if let Some(reason) = conflict {
                if let Err(e) = self.turn_off_inner(app, driver).await {
                    tracing::warn!(driver = driver.id, error = %e.message, "could not save off");
                }
                self.record_error(driver.id, reason);
                continue;
            }
            match self.turn_on_inner(app, driver, entry.release, false).await {
                Ok(()) => {
                    self.waiting().remove(&id);
                }
                Err(e) => {
                    tracing::warn!(driver = driver.id, error = %e.message, "could not open untested driver");
                    if self.count_failure(&id) {
                        self.give_up(app, driver).await;
                    }
                }
            }
        }
    }

    /// Lists every untested driver whose HID device is present, or is awaited after it went away.
    ///
    /// Uses only the read-only HID listing; never opens any device.
    pub async fn list(&self, app: &Arc<App>) -> Result<DriversResponse, String> {
        if self.drivers.is_empty() {
            return Ok(DriversResponse { drivers: Vec::new() });
        }
        let listed = list_hid(app).await?;
        let mut drivers = Vec::new();
        for driver in self.drivers {
            if let Some(info) = self.info(app, driver, &listed).await {
                drivers.push(info);
            }
        }
        Ok(DriversResponse { drivers })
    }

    /// The row of one driver, or `None` when its device is absent and nothing waits for it.
    async fn info(
        &self,
        app: &Arc<App>,
        driver: &UntestedDriver,
        listed: &[HidSeen],
    ) -> Option<UntestedDriverInfo> {
        let saved = self.saved(driver.id).await;
        let present = present_release(listed, driver);
        let release = match (present, &saved) {
            (Some(release), _) => release,
            (None, Some(entry)) if self.waiting().contains(driver.id) => entry.release,
            (None, _) => return None,
        };
        let on = present.is_some()
            && saved.as_ref().is_some_and(|e| e.release == release)
            && self.is_active(driver.id).await;
        let blocked_reason = if on {
            None
        } else if present.is_none() {
            Some(format!(
                "{} is unplugged. It turns on again by itself when you plug it back in.",
                driver.name
            ))
        } else if has_second_unit(listed, driver) {
            Some(second_unit_reason(driver))
        } else {
            openrgb_conflict(driver, &app.devices.read().await)
        };
        let last_error = self
            .last_errors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(driver.id)
            .filter(|error| blocked_reason.as_ref() != Some(*error))
            .cloned();
        Some(UntestedDriverInfo {
            id: driver.id.to_string(),
            name: driver.name.to_string(),
            vendor: driver.vendor.to_string(),
            vid: driver.vid,
            pid: driver.pid,
            release,
            on,
            // Saved for another release than the one present: only the person can turn it on.
            waiting: !on && saved.as_ref().is_some_and(|e| present.is_none() || present == Some(e.release)),
            changed_from_release: saved.map(|e| e.release).filter(|r| *r != release),
            tested: driver.tested_releases.contains(&release),
            blocked_reason,
            last_error,
        })
    }

    /// Switches one untested driver on or off for its device's current firmware release.
    pub async fn set_driver(
        &self,
        app: &Arc<App>,
        id: &str,
        on: bool,
    ) -> Result<UntestedDriverInfo, ApiFailure> {
        let _guard = self.toggle_lock.lock().await;
        let Some(driver) = self.find_driver(id) else {
            return Err(ApiFailure::not_found(format!("no untested driver with the id {id}")));
        };
        let listed = list_hid(app)
            .await
            .map_err(|e| ApiFailure::service_unavailable("could not list HID devices").logged(e))?;
        // The person's own switch starts the count again.
        self.tries().remove(driver.id);
        if on {
            let Some(release) = present_release(&listed, driver) else {
                return Err(ApiFailure::not_found(format!("{} is not connected", driver.name)));
            };
            if has_second_unit(&listed, driver) {
                let reason = second_unit_reason(driver);
                self.record_error(driver.id, reason.clone());
                return Err(ApiFailure::conflict(reason));
            }
            let active = self.is_active(driver.id).await;
            if !active || self.saved(driver.id).await.map(|e| e.release) != Some(release) {
                if active {
                    self.stop_driver(app, driver, true).await;
                }
                self.turn_on_inner(app, driver, release, true).await?;
            }
            self.waiting().remove(driver.id);
        } else {
            self.turn_off_inner(app, driver).await?;
        }
        Ok(match self.info(app, driver, &listed).await {
            Some(info) => info,
            None => UntestedDriverInfo {
                id: driver.id.to_string(),
                name: driver.name.to_string(),
                vendor: driver.vendor.to_string(),
                vid: driver.vid,
                pid: driver.pid,
                release: 0,
                on: false,
                waiting: false,
                changed_from_release: None,
                tested: false,
                blocked_reason: None,
                last_error: None,
            },
        })
    }

    async fn turn_on_inner(
        &self,
        app: &Arc<App>,
        driver: &'static UntestedDriver,
        release: u16,
        persist: bool,
    ) -> Result<(), ApiFailure> {
        // 1. Refuse before suppressing or opening if OpenRGB has an unmatched same-maker device.
        let openrgb_devices = app.devices.read().await.clone();
        if let Some(reason) = openrgb_conflict(driver, &openrgb_devices) {
            self.record_error(driver.id, reason.clone());
            return Err(ApiFailure::conflict(reason));
        }

        // 2. Suppress OpenRGB for this device and stop any in-flight OpenRGB frames FIRST.
        let copies = openrgb_copies(driver, &openrgb_devices);
        let mut live = app.devices.read().await.clone();
        let removed = self.hand_over(app, driver, &copies, &mut live).await;
        app.devices.write().await.retain(|d| !copies.contains(&d.id));

        // 3. Open the device through Guarded only.
        let opener = Arc::clone(&self.opener);
        let opened =
            tokio::task::spawn_blocking(move || open_guarded(opener.as_ref(), driver, release))
                .await
                .map_err(|e| format!("could not open {}: {e}", driver.name))
                .and_then(|res| res);
        let guarded = match opened {
            Ok(g) => g,
            Err(e) => {
                self.rollback_to_off(app, driver, removed).await;
                let msg = format!("Could not turn on {}: {e}", driver.name);
                self.record_error(driver.id, msg.clone());
                return Err(ApiFailure::service_unavailable(msg));
            }
        };

        let lost = guarded.lost_flag();
        let mut adapter = (driver.build)(guarded);
        if let Err(e) = adapter.connect().await {
            drop(adapter);
            self.rollback_to_off(app, driver, removed).await;
            let msg = format!("Could not connect to {}: {e}", driver.name);
            self.record_error(driver.id, msg.clone());
            return Err(ApiFailure::service_unavailable(msg));
        }

        let discovered = match adapter.discover().await {
            Ok(found) => found,
            Err(e) => {
                let _ = adapter.disconnect().await;
                drop(adapter);
                self.rollback_to_off(app, driver, removed).await;
                let msg = format!("Could not read {} after opening it: {e}", driver.name);
                self.record_error(driver.id, msg.clone());
                return Err(ApiFailure::service_unavailable(msg));
            }
        };

        // 4. Persist state before activating frame delivery. If saving fails, roll back cleanly.
        if persist {
            let mut next = self.state.lock().await.clone();
            next.format = STATE_FORMAT;
            next.on.retain(|e| e.id != driver.id);
            next.on.push(EnabledDriver { id: driver.id.to_string(), release });
            if let Err(e) = save_state(&self.state_path, &next).await {
                let _ = adapter.disconnect().await;
                drop(adapter);
                self.rollback_to_off(app, driver, removed).await;
                let msg = crate::api::unwritten(&format!("save {}", driver.name));
                self.record_error(driver.id, msg.clone());
                return Err(ApiFailure::internal(msg).logged(e));
            }
            *self.state.lock().await = next;
        }

        // 5. Register the adapter and start frame delivery to it.
        if !removed.is_empty() {
            self.removed_openrgb
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(driver.id.to_string(), removed);
        }
        self.lost
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(driver.id.to_string(), (lost, Instant::now()));
        let key = driver_device_id(driver.id);
        self.adapters.lock().await.insert(key, adapter);
        let devices = {
            let mut devices = app.devices.write().await;
            devices.retain(|d| !discovered.iter().any(|new| new.id == d.id));
            devices.extend(discovered);
            devices.clone()
        };
        crate::device_sync::sync_device_sinks(app, &devices).await;
        // The device is lit now, not with OpenRGB's next list, which may never come.
        crate::device_sync::light_new_devices(app, devices).await;
        self.clear_error(driver.id);
        Ok(())
    }

    /// Saves the choice first, then stops the driver. The driver stops also when the save fails;
    /// the choice in memory then stays as the file has it, so the next Off saves again.
    async fn turn_off_inner(
        &self,
        app: &Arc<App>,
        driver: &'static UntestedDriver,
    ) -> Result<(), ApiFailure> {
        self.waiting().remove(driver.id);
        let mut next = self.state.lock().await.clone();
        next.format = STATE_FORMAT;
        let before_len = next.on.len();
        next.on.retain(|e| e.id != driver.id);
        let mut unsaved = None;
        if next.on.len() != before_len {
            match save_state(&self.state_path, &next).await {
                Ok(()) => *self.state.lock().await = next,
                Err(e) => unsaved = Some(e),
            }
        }
        self.stop_driver(app, driver, true).await;
        if let Some(e) = unsaved {
            let msg = crate::api::unwritten(&format!("save {}", driver.name));
            self.record_error(driver.id, msg.clone());
            return Err(ApiFailure::internal(msg).logged(e));
        }
        self.clear_error(driver.id);
        Ok(())
    }

    /// Closes the driver's device and gives it back to OpenRGB; the saved choice stays.
    /// `present` is false when the device is gone, so its old OpenRGB entry is not put back.
    async fn stop_driver(&self, app: &Arc<App>, driver: &'static UntestedDriver, present: bool) {
        // 1. Stop frames to the untested driver FIRST.
        let key = driver_device_id(driver.id);
        let key_prefix = format!("{}:", key.0);
        crate::device_sync::stop_sinks_matching(app, |id| {
            id == &key || id.0.starts_with(&key_prefix)
        })
        .await;

        // 2. Disconnect and drop the adapter (closes its handle).
        if let Some(mut adapter) = self.adapters.lock().await.remove(&key) {
            let _ = adapter.disconnect().await;
            drop(adapter);
        }
        self.lost.lock().unwrap_or_else(|e| e.into_inner()).remove(driver.id);

        // 3. Remove the untested device entry from the live list.
        app.devices.write().await.retain(|d| d.id != key && !d.id.0.starts_with(&key_prefix));

        // 4. Re-allow OpenRGB and restore its devices/sinks.
        self.allow(driver);
        let saved_openrgb = self
            .removed_openrgb
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(driver.id)
            .unwrap_or_default();
        self.restore_openrgb_devices(app, if present { saved_openrgb } else { Vec::new() }).await;
    }

    async fn rollback_to_off(
        &self,
        app: &Arc<App>,
        driver: &'static UntestedDriver,
        removed_openrgb: Vec<DeviceInfo>,
    ) {
        let key = driver_device_id(driver.id);
        self.adapters.lock().await.remove(&key);
        self.allow(driver);
        self.restore_openrgb_devices(app, removed_openrgb).await;
    }

    async fn restore_openrgb_devices(&self, app: &Arc<App>, fallback: Vec<DeviceInfo>) {
        let discovered = app.adapter.lock().await.discover().await.ok();
        let devices = {
            let mut held = app.devices.write().await;
            if let Some(found) = discovered {
                for dev in found {
                    if !held.iter().any(|h| h.id == dev.id) {
                        held.push(dev);
                    }
                }
            }
            for dev in fallback {
                if !held.iter().any(|h| h.id == dev.id) {
                    held.push(dev);
                }
            }
            held.clone()
        };
        crate::device_sync::sync_device_sinks(app, &devices).await;
    }
}

/// Looks after running and waiting drivers for as long as the daemon runs.
pub fn spawn_watch(app: Arc<App>) {
    if app.untested.drivers.is_empty() {
        return;
    }
    tokio::spawn(async move {
        while app.shutting_down.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(WATCH_EVERY).await;
            app.untested.poll(&app).await;
        }
    });
}

async fn list_hid(app: &Arc<App>) -> Result<Vec<canvas_adapters::inventory::HidSeen>, String> {
    let listing = Arc::clone(&app.hid_listing);
    tokio::task::spawn_blocking(move || listing.list())
        .await
        .map_err(|e| format!("could not list HID devices: {e}"))?
}

fn load_state_fail_closed(path: &Path) -> UntestedState {
    match crate::paths::read_checked(path) {
        Ok(None) => UntestedState::default(),
        Ok(Some(bytes)) => match parse_state(&bytes) {
            Ok(state) => state,
            Err(e) => {
                tracing::warn!(error = %e, "untested-drivers.json could not be parsed; leaving all untested drivers off");
                UntestedState::default()
            }
        },
        Err(e) => {
            tracing::warn!(error = %e, "untested-drivers.json could not be read; leaving all untested drivers off");
            UntestedState::default()
        }
    }
}

async fn save_state(path: &Path, state: &UntestedState) -> std::io::Result<()> {
    let path = path.to_path_buf();
    let snapshot = state.clone();
    tokio::task::spawn_blocking(move || crate::storage::write_json(&path, &snapshot))
        .await
        .map_err(std::io::Error::other)?
}
