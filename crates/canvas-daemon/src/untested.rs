//! Runtime manager for untested drivers (#1168).
//!
//! Keeps `untested-drivers.json` (fail-closed: unreadable or invalid means everything off),
//! checks presence via the read-only HID inventory (`App::hid_listing`), enforces firmware release
//! pinning, suppresses OpenRGB before opening a driver, and rolls back to off with OpenRGB playing
//! again if any step fails.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use canvas_adapters::drive::{is_driven_with, vid_pid_pattern};
use canvas_adapters::untested::{
    driver_device_id, open_guarded, openrgb_conflict, parse_state, present_release, DriverOpener,
    EnabledDriver, RealDriverOpener, UntestedDriver, UntestedState, STATE_FORMAT, UNTESTED,
};
use canvas_proto::device::{DeviceId, DeviceInfo, DriversResponse, UntestedDriverInfo};
use canvas_proto::traits::DeviceAdapter;

use crate::api::ApiFailure;
use crate::state::App;

/// Active untested driver adapters keyed by `untested:<driver_id>`.
pub type UntestedAdapterMap = Arc<tokio::sync::Mutex<BTreeMap<DeviceId, Box<dyn DeviceAdapter>>>>;

/// Uppercase `VID_XXXX&PID_YYYY` tokens currently suppressed from OpenRGB.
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

    fn suppress(&self, vid: u16, pid: u16) {
        self.suppressed
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(vid_pid_pattern(vid, pid));
        if self.sync_global_drive {
            canvas_adapters::drive::suppress_vid_pid(vid, pid);
        }
    }

    fn allow(&self, vid: u16, pid: u16) {
        self.suppressed
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&vid_pid_pattern(vid, pid));
        if self.sync_global_drive {
            canvas_adapters::drive::allow_vid_pid(vid, pid);
        }
    }

    async fn is_active(&self, driver_id: &str) -> bool {
        let key = driver_device_id(driver_id);
        self.adapters.lock().await.contains_key(&key)
    }

    fn find_driver(&self, id: &str) -> Option<&'static UntestedDriver> {
        self.drivers.iter().find(|d| d.id == id)
    }

    /// Starts any saved untested driver whose exact `(id, release)` is present and conflict-free.
    ///
    /// Drivers that are not saved, or whose firmware release changed, are never opened.
    pub async fn apply_saved(&self, app: &Arc<App>) {
        let _guard = self.toggle_lock.lock().await;
        if self.drivers.is_empty() {
            return;
        }
        let saved: Vec<EnabledDriver> = self.state.lock().await.on.clone();
        if saved.is_empty() {
            return;
        }
        let listed = match list_hid(app).await {
            Ok(listed) => listed,
            Err(e) => {
                tracing::warn!(error = %e, "could not list HID devices to restore untested drivers");
                return;
            }
        };
        for entry in saved {
            let Some(driver) = self.find_driver(&entry.id) else {
                continue;
            };
            let Some(release) = present_release(&listed, driver) else {
                continue;
            };
            if release != entry.release {
                tracing::info!(
                    driver = driver.id,
                    saved_release = entry.release,
                    current_release = release,
                    "untested driver firmware release changed; leaving it off"
                );
                continue;
            }
            if let Err(e) = self.turn_on_inner(app, driver, release, false).await {
                tracing::warn!(
                    driver = driver.id,
                    error = %e.message,
                    "could not restore untested driver; leaving it off"
                );
            }
        }
    }

    /// Lists every untested driver whose HID device is currently present.
    ///
    /// Uses only the read-only HID listing; never opens any device.
    pub async fn list(&self, app: &Arc<App>) -> Result<DriversResponse, String> {
        if self.drivers.is_empty() {
            return Ok(DriversResponse { drivers: Vec::new() });
        }
        let listed = list_hid(app).await?;
        let openrgb_devices = app.devices.read().await.clone();
        let state = self.state.lock().await.clone();
        let active_keys: BTreeSet<DeviceId> = self.adapters.lock().await.keys().cloned().collect();
        let errors = self.last_errors.lock().unwrap_or_else(|e| e.into_inner()).clone();

        let mut drivers = Vec::new();
        for driver in self.drivers {
            let Some(release) = present_release(&listed, driver) else {
                continue;
            };
            let saved = state.on.iter().find(|e| e.id == driver.id);
            let on = saved.is_some_and(|e| e.release == release)
                && active_keys.contains(&driver_device_id(driver.id));
            let changed_from_release = saved.filter(|e| e.release != release).map(|e| e.release);
            let blocked_reason = if on { None } else { openrgb_conflict(driver, &openrgb_devices) };
            drivers.push(UntestedDriverInfo {
                id: driver.id.to_string(),
                name: driver.name.to_string(),
                vendor: driver.vendor.to_string(),
                vid: driver.vid,
                pid: driver.pid,
                release,
                on,
                changed_from_release,
                tested: driver.tested_releases.contains(&release),
                blocked_reason,
                last_error: errors.get(driver.id).cloned(),
            });
        }
        Ok(DriversResponse { drivers })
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
        let release = present_release(&listed, driver);
        if on {
            let Some(release) = release else {
                return Err(ApiFailure::not_found(format!(
                    "{} is not connected",
                    driver.name
                )));
            };
            if self.is_active(driver.id).await
                && self
                    .state
                    .lock()
                    .await
                    .on
                    .iter()
                    .any(|e| e.id == driver.id && e.release == release)
            {
                return self.info_for(app, driver, release).await;
            }
            self.turn_on_inner(app, driver, release, true).await?;
            self.info_for(app, driver, release).await
        } else {
            self.turn_off_inner(app, driver).await?;
            match release {
                Some(release) => self.info_for(app, driver, release).await,
                None => Ok(UntestedDriverInfo {
                    id: driver.id.to_string(),
                    name: driver.name.to_string(),
                    vendor: driver.vendor.to_string(),
                    vid: driver.vid,
                    pid: driver.pid,
                    release: 0,
                    on: false,
                    changed_from_release: None,
                    tested: false,
                    blocked_reason: None,
                    last_error: self
                        .last_errors
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .get(driver.id)
                        .cloned(),
                }),
            }
        }
    }

    async fn info_for(
        &self,
        app: &Arc<App>,
        driver: &UntestedDriver,
        release: u16,
    ) -> Result<UntestedDriverInfo, ApiFailure> {
        let openrgb_devices = app.devices.read().await.clone();
        let state = self.state.lock().await.clone();
        let saved = state.on.iter().find(|e| e.id == driver.id);
        let on = saved.is_some_and(|e| e.release == release) && self.is_active(driver.id).await;
        let changed_from_release = saved.filter(|e| e.release != release).map(|e| e.release);
        let blocked_reason = if on { None } else { openrgb_conflict(driver, &openrgb_devices) };
        let last_error = self
            .last_errors
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(driver.id)
            .cloned();
        Ok(UntestedDriverInfo {
            id: driver.id.to_string(),
            name: driver.name.to_string(),
            vendor: driver.vendor.to_string(),
            vid: driver.vid,
            pid: driver.pid,
            release,
            on,
            changed_from_release,
            tested: driver.tested_releases.contains(&release),
            blocked_reason,
            last_error,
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

        // 2. Suppress OpenRGB for this exact VID:PID and stop any in-flight OpenRGB frames FIRST.
        let pattern = vid_pid_pattern(driver.vid, driver.pid);
        self.suppress(driver.vid, driver.pid);
        crate::device_sync::stop_sinks_matching(app, |id| {
            id.0.to_ascii_uppercase().contains(&pattern)
        })
        .await;
        let removed = {
            let mut devices = app.devices.write().await;
            let mut kept = Vec::with_capacity(devices.len());
            let mut taken = Vec::new();
            for d in devices.drain(..) {
                if d.adapter == "openrgb" && d.id.0.to_ascii_uppercase().contains(&pattern) {
                    taken.push(d);
                } else {
                    kept.push(d);
                }
            }
            *devices = kept;
            taken
        };

        // 3. Open the device through Guarded only.
        let opener = Arc::clone(&self.opener);
        let opened = tokio::task::spawn_blocking(move || open_guarded(opener.as_ref(), driver))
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
        let key = driver_device_id(driver.id);
        self.adapters.lock().await.insert(key, adapter);
        let devices = {
            let mut devices = app.devices.write().await;
            devices.extend(discovered);
            devices.clone()
        };
        crate::device_sync::sync_device_sinks(app, &devices).await;
        self.clear_error(driver.id);
        Ok(())
    }

    async fn turn_off_inner(
        &self,
        app: &Arc<App>,
        driver: &'static UntestedDriver,
    ) -> Result<(), ApiFailure> {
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

        // 3. Remove the untested device entry from the live list.
        {
            let mut devices = app.devices.write().await;
            devices.retain(|d| d.id != key && !d.id.0.starts_with(&key_prefix));
        }

        // 4. Re-allow OpenRGB and restore its devices/sinks.
        self.allow(driver.vid, driver.pid);
        let saved_openrgb = self
            .removed_openrgb
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(driver.id)
            .unwrap_or_default();
        self.restore_openrgb_devices(app, saved_openrgb).await;

        // 5. Save the off state.
        let mut next = self.state.lock().await.clone();
        next.format = STATE_FORMAT;
        let before_len = next.on.len();
        next.on.retain(|e| e.id != driver.id);
        if next.on.len() != before_len {
            if let Err(e) = save_state(&self.state_path, &next).await {
                let msg = crate::api::unwritten(&format!("save {}", driver.name));
                self.record_error(driver.id, msg.clone());
                return Err(ApiFailure::internal(msg).logged(e));
            }
            *self.state.lock().await = next;
        }
        self.clear_error(driver.id);
        Ok(())
    }

    async fn rollback_to_off(
        &self,
        app: &Arc<App>,
        driver: &'static UntestedDriver,
        removed_openrgb: Vec<DeviceInfo>,
    ) {
        let key = driver_device_id(driver.id);
        self.adapters.lock().await.remove(&key);
        self.allow(driver.vid, driver.pid);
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
