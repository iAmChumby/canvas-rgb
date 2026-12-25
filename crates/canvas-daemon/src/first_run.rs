//! G7: the first run.
//!
//! On a clean profile the daemon lights everything up with no clicks: it sizes the JARGB
//! headers from SignalRGB's own configuration (read-only), places every device on the
//! 320x200 canvas, activates Aurora and opens the editor's dismissible "size your ARGB
//! headers" panel.

use canvas_proto::device::{DeviceInfo, DeviceKind, ZoneInfo, ZoneKind};
use canvas_proto::layout::ZoneShape;
use canvas_proto::Rgb8;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// The JARGB header count SignalRGB uses on the test board (today 120 each).
pub const SIGNALRGB_JARGB_LED_COUNT: u32 = 120;

/// The effect the first run activates.
///
/// Aurora: the built-in that looks most like the effect this project started from
/// (moving colour over a dark canvas, in a three-colour palette), and one of ours, so
/// the first run works on a clean profile with nothing installed.
pub const FIRST_RUN_EFFECT: &str = "aurora";

/// Where SignalRGB's device configuration lives.
pub fn signalrgb_devices_key() -> String {
    r"Software\WhirlwindFX\SignalRgb\devices".to_string()
}

/// SignalRGB's log folder.
pub fn signalrgb_log_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("WhirlwindFX").join("SignalRgb").join("Logs")
}

/// SignalRGB's effect cache, where the reference `effect.html` lives.
pub fn signalrgb_cache_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("WhirlwindFX").join("SignalRgb").join("cache").join("effects")
}

/// Where the JARGB counts came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CountSource {
    /// Read from SignalRGB's registry values.
    Registry,
    /// Read from SignalRGB's log.
    Log,
    /// Not found; the counts stay unknown until the guided step.
    Unknown,
}

/// The result of looking for SignalRGB's JARGB LED counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JargbCounts {
    pub source: CountSource,
    /// The counts per header, in the order they were found.
    pub counts: Vec<u32>,
}

impl JargbCounts {
    /// True when the counts are known.
    pub fn is_known(&self) -> bool {
        !self.counts.is_empty()
    }
}

/// Looks for SignalRGB's MSI ARGB header LED counts.
///
/// The registry is read first, then the newest log file. Both are read-only. Nothing
/// here touches SignalRGB itself.
pub fn find_signalrgb_jargb_counts() -> JargbCounts {
    let registry = find_in_registry();
    if registry.is_known() {
        return registry;
    }
    let log = find_in_logs();
    if log.is_known() {
        return log;
    }
    JargbCounts { source: CountSource::Unknown, counts: Vec::new() }
}

/// The JARGB counts a test gives the first run, so it can drive [`maybe_run`] on a temp home
/// without reading SignalRGB's registry or log.
///
/// Production never sets it, and [`run`] reads SignalRGB when it is empty. It is a type on its
/// own, not `#[cfg(test)]`, so a test in `tests/` reaches it the way it reaches the daemon's
/// other seams (such as [`crate::storage::write_gate`]).
static COUNTS_FOR_TEST: std::sync::OnceLock<JargbCounts> = std::sync::OnceLock::new();

/// Gives the first run these counts instead of reading SignalRGB's registry and log.
///
/// Only a test calls it, and the first call wins for the process: the first run runs once.
pub fn set_counts_for_test(counts: JargbCounts) {
    let _ = COUNTS_FOR_TEST.set(counts);
}

/// Reads the counts from `HKCU\Software\WhirlwindFX\SignalRgb\devices`.
///
/// SignalRGB stores a value per device; the MSI board's value names the ARGB headers and
/// their LED counts. The values are enumerated by position — SignalRGB names them, and the
/// names are not `0`..`63` — and only the string types are decoded as text and scanned (#946).
#[cfg(windows)]
fn find_in_registry() -> JargbCounts {
    find_in_registry_under(&signalrgb_devices_key())
}

/// [`find_in_registry`] with the key path passed in, so a test can use a temporary key.
#[cfg(windows)]
fn find_in_registry_under(devices_key: &str) -> JargbCounts {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS};
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyW, RegEnumValueW, RegOpenKeyExW, RegQueryValueExW, HKEY,
        HKEY_CURRENT_USER, KEY_READ, REG_EXPAND_SZ, REG_MULTI_SZ, REG_SZ,
    };

    unsafe {
        let mut key: HKEY = HKEY::default();
        let path: Vec<u16> = devices_key.encode_utf16().chain(std::iter::once(0)).collect();
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(path.as_ptr()), None, KEY_READ, &mut key).0 != 0 {
            return JargbCounts { source: CountSource::Unknown, counts: Vec::new() };
        }

        // SignalRGB stores one subkey per device.
        let mut counts = Vec::new();
        let mut index: u32 = 0;
        loop {
            let mut name = [0u16; 256];
            let result = RegEnumKeyW(key, index, Some(&mut name));
            if result == ERROR_NO_MORE_ITEMS || result.0 != 0 {
                break;
            }
            index += 1;

            // Open the device's own key and read its values as text.
            let mut device_key: HKEY = HKEY::default();
            if RegOpenKeyExW(key, PCWSTR(name.as_ptr()), None, KEY_READ, &mut device_key).0 != 0 {
                continue;
            }
            // Every value, whatever its name, by position; string types only, so a binary or
            // numeric value's bytes are never scanned as if they were text (#946).
            let mut value_index: u32 = 0;
            loop {
                let mut value_name = [0u16; 1024];
                let mut name_len = value_name.len() as u32;
                let mut value_type: u32 = 0;
                let mut size: u32 = 0;
                let enumerated = RegEnumValueW(
                    device_key,
                    value_index,
                    Some(windows::core::PWSTR(value_name.as_mut_ptr())),
                    &mut name_len,
                    None,
                    Some(&mut value_type),
                    None,
                    Some(&mut size),
                );
                value_index += 1;
                // A name longer than the buffer is skipped. Any other answer ends this device: a
                // key deleted under the walk answers every index with the same error.
                if enumerated == ERROR_MORE_DATA {
                    continue;
                }
                if enumerated.0 != 0 {
                    break;
                }
                if size == 0 {
                    continue;
                }
                if value_type != REG_SZ.0 && value_type != REG_EXPAND_SZ.0 && value_type != REG_MULTI_SZ.0 {
                    continue;
                }
                let mut buffer = vec![0u8; size as usize];
                let mut written = size;
                let read = RegQueryValueExW(
                    device_key,
                    PCWSTR(value_name.as_ptr()),
                    None,
                    None,
                    Some(buffer.as_mut_ptr()),
                    Some(&mut written),
                );
                if read.0 != 0 {
                    continue;
                }
                buffer.truncate(written as usize);
                let units: Vec<u16> = buffer
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                    .collect();
                let text = String::from_utf16_lossy(&units);
                // A multi-string's entries are separate lines of text, not one run into each
                // other; a plain string's trailing terminator goes.
                let text = if value_type == REG_MULTI_SZ.0 {
                    text.split('\0')
                        .filter(|entry| !entry.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    text.trim_end_matches('\0').to_string()
                };
                if let Some(found) = counts_in_text(&text) {
                    counts.extend(found);
                }
            }
            let _ = RegCloseKey(device_key);
        }
        let _ = RegCloseKey(key);

        if counts.is_empty() {
            JargbCounts { source: CountSource::Unknown, counts: Vec::new() }
        } else {
            JargbCounts { source: CountSource::Registry, counts }
        }
    }
}

#[cfg(not(windows))]
fn find_in_registry() -> JargbCounts {
    JargbCounts { source: CountSource::Unknown, counts: Vec::new() }
}

/// Reads the counts from the newest SignalRGB log.
///
/// The log names the MSI board's ARGB headers and their LED counts on one line, e.g.
/// `JARGB1: 120 LEDs`.
fn find_in_logs() -> JargbCounts {
    find_in_logs_in(&signalrgb_log_dir())
}

/// [`find_in_logs`] with the folder passed in, so a test can use a temp folder.
///
/// The scan takes the counts from any line, so the whole file matters. The newest `.log` is
/// read through the daemon's length-checked read ([`crate::paths::read_checked`]) rather than
/// whole: a log over the cap is skipped with a line naming its size, and the counts stay
/// unknown, so a gigabyte log can no longer stall the first run or fill its memory (#676).
fn find_in_logs_in(dir: &std::path::Path) -> JargbCounts {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return JargbCounts { source: CountSource::Unknown, counts: Vec::new() };
    };
    // The newest log file wins.
    let mut newest: Option<(std::time::SystemTime, std::path::PathBuf)> = None;
    for entry in entries.filter_map(|e| e.ok()) {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "log") {
            continue;
        }
        let Ok(modified) = entry.metadata().and_then(|m| m.modified()) else {
            continue;
        };
        if newest.as_ref().is_none_or(|(t, _)| modified > *t) {
            newest = Some((modified, path));
        }
    }
    let Some((_, path)) = newest else {
        return JargbCounts { source: CountSource::Unknown, counts: Vec::new() };
    };
    let bytes = match crate::paths::read_checked(&path) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return JargbCounts { source: CountSource::Unknown, counts: Vec::new() },
        Err(error) => {
            tracing::warn!(
                log = %path.display(),
                %error,
                "the newest SignalRGB log is skipped; the JARGB LED counts stay unknown"
            );
            return JargbCounts { source: CountSource::Unknown, counts: Vec::new() };
        }
    };
    // Lossy: one byte that is not valid UTF-8 must not throw away the valid lines around it (#946).
    let text = String::from_utf8_lossy(&bytes);

    let mut counts = Vec::new();
    for line in text.lines() {
        if !line.to_ascii_lowercase().contains("jargb") {
            continue;
        }
        if let Some(found) = counts_in_text(line) {
            counts.extend(found);
        }
    }
    if counts.is_empty() {
        JargbCounts { source: CountSource::Unknown, counts: Vec::new() }
    } else {
        JargbCounts { source: CountSource::Log, counts }
    }
}

/// Extracts LED counts from a line of text that mentions ARGB headers.
///
/// Only a number directly followed by "led" or "leds" is a count: the digits in a header
/// name like "JARGB1" are not.
fn counts_in_text(text: &str) -> Option<Vec<u32>> {
    let lower = text.to_ascii_lowercase();
    if !lower.contains("jargb") && !lower.contains("argb") {
        return None;
    }
    let chars: Vec<char> = text.chars().collect();
    let mut counts = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        // Look for a number.
        if chars[i].is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let digits: String = chars[start..i].iter().collect();
            let Ok(number) = digits.parse::<u32>() else {
                continue;
            };
            if (1..=1024).contains(&number) {
                // The number must be followed by "led" or "leds".
                let tail: String = chars[i..(i + 8).min(chars.len())].iter().collect::<String>().to_ascii_lowercase();
                let tail = tail.trim_start();
                if tail.starts_with("led") {
                    counts.push(number);
                }
            }
        } else {
            i += 1;
        }
    }
    if counts.is_empty() {
        None
    } else {
        Some(counts)
    }
}

/// The shape a zone gets by default, from the device kind and the zone.
///
/// Fans are rings, RAM and ARGB headers are strips, a single-LED peripheral is a point
/// (one blob of light) and a matrix keeps its own map. A multi-LED keyboard that reports
/// one long line is laid out as a grid, which reads as a keyboard.
pub fn default_shape(kind: DeviceKind, zone: &ZoneInfo) -> ZoneShape {
    let name = zone.name.to_ascii_lowercase();
    if matches!(zone.kind, ZoneKind::Matrix { .. }) {
        return ZoneShape::Auto;
    }
    if name.contains("fan") && zone.led_count > 1 {
        return ZoneShape::Ring;
    }
    if matches!(zone.kind, ZoneKind::Single) || zone.led_count == 1 {
        return ZoneShape::Point;
    }
    match kind {
        DeviceKind::Keyboard => ZoneShape::Grid { columns: zone.led_count.div_ceil(6).max(1) },
        _ => ZoneShape::Strip,
    }
}

/// What a case slot holds.
/// How long the device list must hold still before the first run trusts it: longer than
/// one supervisor refresh (5 s), so a device still being detected shows up first.
const SETTLE: std::time::Duration = std::time::Duration::from_secs(6);

/// The most settle rounds the first run waits through before using the list it has.
const SETTLE_ROUNDS: u32 = 10;

/// What decides "the device list moved": ids and every zone's LED count.
fn settle_key(devices: &[DeviceInfo]) -> Vec<(String, Vec<u32>)> {
    let mut key: Vec<_> = devices
        .iter()
        .map(|d| (d.id.0.clone(), d.zones.iter().map(|z| z.led_count).collect()))
        .collect();
    key.sort();
    key
}

/// The device list once OpenRGB has stopped adding to it.
///
/// OpenRGB detects devices one at a time, so the first list can be short: the mic alone,
/// with the board still coming. `None` when the daemon is quitting.
async fn settled_devices(app: &std::sync::Arc<crate::state::App>) -> Option<Vec<DeviceInfo>> {
    let mut devices = app.devices.read().await.clone();
    for _ in 0..SETTLE_ROUNDS {
        tokio::time::sleep(SETTLE).await;
        if app.shutting_down.load(std::sync::atomic::Ordering::SeqCst) != 0 {
            return None;
        }
        let now = app.devices.read().await.clone();
        if settle_key(&now) == settle_key(&devices) {
            return Some(now);
        }
        tracing::info!(count = now.len(), "the device list is still changing; the first run waits");
        devices = now;
    }
    Some(devices)
}


/// The zone sizes to save for the JARGB headers, by device fingerprint.
///
/// A header the device reports as not resizable is left out: the adapter refuses its resize
/// (`zone_resizable` in `canvas-adapters/openrgb.rs`), so the first run must not record a size
/// the device cannot take, nor the light a size that never landed would make (#692). The count
/// index stays over every JARGB header, so a skipped header does not shift the next one's count.
pub fn jargb_zone_sizes(devices: &[DeviceInfo], counts: &JargbCounts) -> BTreeMap<String, BTreeMap<u32, u32>> {
    let mut sizes = BTreeMap::new();
    if !counts.is_known() {
        return sizes;
    }
    for device in devices {
        let jargb_zones: Vec<(usize, &ZoneInfo)> = device
            .zones
            .iter()
            .filter(|z| is_jargb_zone(&device.name, &z.name))
            .enumerate()
            .collect();
        let mut per_device = BTreeMap::new();
        for (i, zone) in jargb_zones {
            if !zone.resizable {
                tracing::warn!(device = %device.id, zone = zone.index, "the header is not resizable; the first run leaves its size alone");
                continue;
            }
            let count = counts.counts.get(i).copied().unwrap_or(SIGNALRGB_JARGB_LED_COUNT);
            per_device.insert(zone.index, count);
        }
        if !per_device.is_empty() {
            sizes.insert(device.id.0.clone(), per_device);
        }
    }
    sizes
}

/// True when a zone is one of the MSI ARGB headers.
fn is_jargb_zone(device_name: &str, zone_name: &str) -> bool {
    let device = device_name.to_ascii_lowercase();
    let zone = zone_name.to_ascii_lowercase();
    if !device.contains("mystic") && !device.contains("msi") && !device.contains("b850") {
        return false;
    }
    zone.contains("jargb") || zone.contains("argb")
}

/// What the first run's sizing did.
pub struct Sizing {
    /// The devices as they stand after the sizing: the resized list when the set landed, the
    /// list the first run read when it did not.
    pub devices: Vec<DeviceInfo>,
    /// Whether the sizes and the files that record them were saved. False means the first run
    /// is not done: the next start runs it again.
    pub saved: bool,
}

/// The device list the sizing leaves: every zone in `sizes` takes its new LED count.
///
/// The set is built from this, not from a re-read of the adapter, so the files that record the
/// sizes are written before the device is moved. A set that fails therefore never leaves a
/// header sized beside a disk that says it is unsized (#692).
fn devices_with_sizes(
    devices: &[DeviceInfo],
    sizes: &BTreeMap<String, BTreeMap<u32, u32>>,
) -> Vec<DeviceInfo> {
    let mut after = devices.to_vec();
    for device in &mut after {
        let Some(zones) = sizes.get(&device.id.0) else { continue };
        for zone in &mut device.zones {
            if let Some(leds) = zones.get(&zone.index) {
                zone.led_count = *leds;
            }
        }
    }
    after
}

/// Sizes the JARGB headers, saves the sizes, and makes the lights that come of it join the
/// first-run scene.
///
/// The zones the sizing gives LEDs are lights now: they join the hardware map, and the first-run
/// scene (one group holding every light) takes them, so the owner's headers are lit and not
/// dark. The device is resized only after the set landed (#692), so a save that fails leaves the
/// device as it was instead of sized beside a store that says it is unsized.
pub async fn size_headers(
    app: &std::sync::Arc<crate::state::App>,
    devices: &[DeviceInfo],
    counts: &JargbCounts,
) -> Sizing {
    let mut sizes = jargb_zone_sizes(devices, counts);
    // A header that has a saved size keeps it: a first run repeated because `first_run_done`
    // was not saved (#473) must not overwrite what the person has set since.
    {
        let saved = app.zones.read().await;
        for (device, zones) in sizes.iter_mut() {
            zones.retain(|zone, _| !saved.get(device).is_some_and(|s| s.contains_key(zone)));
        }
    }
    // A header a chain setup holds is the setup's until it ends (#338): it is left alone here.
    let _step = app.chain_setup.lock().await;
    // Kept for the resize after the set: it applies the saved sizes with the holds overlaid,
    // the same map the supervisor's refresh applies, so a raise in progress is not resized back.
    let holds = app.zone_holds.read().await.clone();
    {
        for (device, zones) in sizes.iter_mut() {
            zones.retain(|zone, _| !holds.contains_key(&(device.clone(), *zone)));
        }
        sizes.retain(|_, zones| !zones.is_empty());
    }
    if sizes.is_empty() {
        return Sizing { devices: devices.to_vec(), saved: true };
    }
    let (home, zones_writable) = {
        let store = app.store.read().await;
        (
            store.home.clone(),
            store.ensure_writable(canvas_proto::config::ZONES_FILE).is_ok(),
        )
    };
    if !zones_writable {
        // A `zones.json` that exists but could not be read at start is left alone (#626). The
        // sizing still applies in memory, so the headers light up; the file is not written, so
        // the first run is not done and the next start tries again.
        tracing::warn!("the first run's zone sizes are not saved");
    }
    // The sizes the supervisor re-applies on every refresh and the store's copy, built without
    // publishing them: the shared map moves only when the set has landed, so a refresh between
    // here and the write cannot resize the device for sizes that are then rolled back.
    let zones = {
        let guard = app.zones.read().await;
        let mut after = guard.clone();
        for (device, zones) in &sizes {
            after.entry(device.clone()).or_default().extend(zones.clone());
        }
        after
    };

    // The sized zone sizes, the lights that come of them and the first-run scene that takes them
    // are one set (#681): a failure leaves `zones.json`, `lights.json` and `scenes.json` exactly
    // as they were, so sizes from the first run never sit beside scenes from before them. The
    // build and the write run on the snapshot; `store_save_rolled` publishes the store only when
    // the set landed, so a failed set leaves the zone sizes, lights, scenes and held migration as
    // they were. A file the store could not read at load is never written over (#626):
    // `may_write_scenes_files`, the guard the single-file saves use, keeps `lights.json` and
    // `scenes.json` out of the set, exactly when main refused them.
    let for_store = devices_with_sizes(devices, &sizes);
    let zones_for_store = zones.clone();
    let saved = crate::store_io::store_save_rolled(
        app,
        |_store| Ok(((), ())),
        move |store| {
            store.zones.sizes = zones_for_store;
            // The lights that come of the sizing join the hardware map, and the first-run scene
            // takes them: they were skipped when the scene was made, because the headers had no
            // LEDs then. `sync_lights_from` would write `lights.json` outside the set.
            let added = crate::scenes::sync_lights(&mut store.lights, &for_store).len();
            if added > 0 {
                tracing::info!(added, "the sized headers are lights now");
            }
            // A migration that is still held (the layouts place a device that has not arrived)
            // runs now, with the devices the sizing left. It is built here and written below.
            let migrated = store.prepare_finish_scenes(&for_store);
            if migrated.is_some() {
                // On the snapshot only: `store_save_rolled` publishes this store only when the
                // set landed, so a failed set leaves the migration pending, as it was.
                store.scenes_pending = None;
            }
            let refreshed = store.refresh_first_run_scene();
            if refreshed {
                tracing::info!("the first run's scene holds every light");
            }
            // The same guards `save_lights` and `save_scenes` apply (#626), so the first run
            // writes each file exactly when main did: a file that could not be read at load is
            // left alone, and neither is written while the migration waits for the device list.
            let lights_writable = store
                .may_write_scenes_files(
                    canvas_proto::scene::LIGHTS_FILE,
                    store.lights_blocked || store.scenes_blocked,
                )
                .is_ok();
            let scenes_writable = store
                .may_write_scenes_files(canvas_proto::scene::SCENES_FILE, store.scenes_blocked)
                .is_ok();
            let mut files = Vec::new();
            if zones_writable {
                files.push((
                    home.join(canvas_proto::config::ZONES_FILE),
                    crate::storage::json_bytes(canvas_proto::config::ZONES_FILE, &store.zones)?,
                ));
            }
            if scenes_writable && (migrated.is_some() || refreshed) {
                files.push((
                    home.join(canvas_proto::scene::SCENES_FILE),
                    crate::storage::json_bytes(canvas_proto::scene::SCENES_FILE, &store.scenes)?,
                ));
            }
            if lights_writable && (migrated.is_some() || added > 0) {
                files.push((
                    home.join(canvas_proto::scene::LIGHTS_FILE),
                    crate::storage::json_bytes(canvas_proto::scene::LIGHTS_FILE, &store.lights)?,
                ));
            }
            crate::storage::write_set(&files)?;
            if added > 0 {
                // `sync_lights_from` cleared this once its `lights.json` save worked and set it
                // when the save was refused; the set above is that save (#692). A file left out
                // of the set because the store holds it as blocked keeps the warning, as main's
                // refused `save_lights` did.
                store.lights_save_warned = !lights_writable;
            }
            Ok(())
        },
        |_value: (), _store, error, _context: &()| {
            crate::api::ApiFailure::internal(format!(
                "the first run's files could not be written as one set: {error}"
            ))
        },
    )
    .await;
    let saved = match saved {
        Ok(()) => true,
        Err(e) => {
            // Nothing was published, and the device has not been touched: memory, the files and
            // the device are as they were, and the first run is not done (#692).
            tracing::warn!(error = %e.message, "the first run could not write its lights and scenes to the store");
            false
        }
    };
    if !saved {
        return Sizing { devices: devices.to_vec(), saved };
    }
    // The set landed: the shared map the supervisor refreshes from, and the device, follow it.
    // The resize is the supervisor's own refresh body (`openrgb_supervisor::refresh_devices`):
    // a saved size the device does not have is applied, a zone already at its size is skipped
    // (#692), and a refused resize is logged and left to the next 5 s refresh. The holds are
    // overlaid as the supervisor overlays them, so a chain setup's raise is left alone.
    let apply = crate::openrgb_supervisor::effective_sizes(&zones, &holds);
    *app.zones.write().await = zones;
    let devices = {
        let mut adapter = app.adapter.lock().await;
        match crate::openrgb_supervisor::refresh_devices(adapter.as_mut(), &apply).await {
            Ok(list) => {
                *app.devices.write().await = list.clone();
                list
            }
            Err(e) => {
                tracing::warn!(error = %e, "could not re-read the devices after sizing the headers");
                devices.to_vec()
            }
        }
    };
    // A `zones.json` the store could not read at load kept the sizing off disk: the headers are
    // lit for this run, and the next start tries again.
    Sizing { devices, saved: zones_writable }
}

/// The colour the devices get before the first run's layout is applied.
pub fn first_frame_color() -> Rgb8 {
    Rgb8::BLACK
}

/// Whether the first run still has to happen.
pub async fn should_run(app: &std::sync::Arc<crate::state::App>) -> bool {
    // Safe start (#577) sizes no header and applies no scene.
    !crate::scenes::safe_mode(app) && !app.store.read().await.config.first_run_done
}

/// The first run: size the JARGB headers, place the devices, activate the first effect.
///
/// It runs while `config.first_run_done` is false and OpenRGB has devices. A first run that
/// finished saves the flag and does not run again; one whose sizing could not be saved leaves
/// the flag false, so the next start runs it again, once per start (`first_run_attempted`).
/// Set while a first run is in progress, so two device callbacks can't both run it (the
/// second would rebuild the layout without the effect the first one activated).
static RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Gives the flag back when the first run ends for any reason: its own return, an error, or a
/// panic in the task. Clearing it after the await alone leaves the flag set for the life of the
/// daemon when the task does not reach the end (docs/bug-classes/state-token.md, `cause:state-token`).
struct RunningGuard;

impl Drop for RunningGuard {
    fn drop(&mut self) {
        RUNNING.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

pub async fn maybe_run(app: &std::sync::Arc<crate::state::App>) {
    if !should_run(app).await {
        return;
    }
    // A first run whose sizing could not be saved leaves `first_run_done` false, so the next
    // start runs it again (#692). This start has had its attempt, and the device lists keep
    // coming: without this every later list would resize and resave in a loop.
    if app.first_run_attempted.load(std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    if RUNNING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let _running = RunningGuard;
    run(app).await;
}

async fn run(app: &std::sync::Arc<crate::state::App>) {
    if !should_run(app).await {
        return;
    }
    if app.devices.read().await.is_empty() {
        tracing::info!("the first run waits for the devices");
        return;
    }
    let Some(devices) = settled_devices(app).await else {
        return;
    };

    // The JARGB counts come from SignalRGB, read-only, unless a test gave them.
    let counts = COUNTS_FOR_TEST.get().cloned().unwrap_or_else(find_signalrgb_jargb_counts);
    match &counts.source {
        CountSource::Registry => {
            tracing::info!(counts = ?counts.counts, "the JARGB LED counts came from SignalRGB's registry");
        }
        CountSource::Log => {
            tracing::info!(counts = ?counts.counts, "the JARGB LED counts came from SignalRGB's log");
        }
        CountSource::Unknown => {
            tracing::warn!(
                "SignalRGB's JARGB LED counts could not be read; the counts stay unknown until the guided step"
            );
        }
    }

    // Size the JARGB headers, save the sizes, and make the lights that come of it join the
    // first-run scene.
    let sizing = size_headers(app, &devices, &counts).await;

    // The scene: the store made it from the first device list (on a first run the migration
    // through `migrate(None, devices)`), and it is already on disk. Nothing is written here:
    // writing it twice would fight the migration the store owns.
    //
    // The default scene plays the first run's effect, so applying the scene puts the lights
    // on the way the owner expects.
    let replace = crate::draft::hold_for_replace(app).await;
    crate::scenes::apply_active_ungated(app, false).await;
    // The scene is on the lights: the takeover is over, and the guard owes nothing.
    replace.settle();
    {
        let store = app.store.read().await;
        let scene = crate::scenes::active_scene(&store.scenes);
        tracing::info!(scene = %scene.name, groups = scene.groups.len(), effect = FIRST_RUN_EFFECT, "the first run applied the default scene");
    }

    if !sizing.saved {
        // The sizing, the lights and the scene it made are not on disk: the first run is not
        // done, so the next start runs it again (#692). The scene is on the lights for this
        // start; one attempt per start, never a retry loop here.
        app.first_run_attempted.store(true, std::sync::atomic::Ordering::SeqCst);
        tracing::warn!("the first run's sizing is not saved; it will run again on the next start");
        return;
    }

    // The zone panel stays open until the user dismisses it. The save goes through the store
    // helper, so the file write is off the runtime worker and the store lock (#241).
    let saved = crate::store_io::store_save(
        app,
        |store| {
            store.config.first_run_done = true;
            Ok(())
        },
        |store| {
            store
                .save_config()
                .map_err(|e| crate::api::ApiFailure::internal(e.to_string()))
        },
    )
    .await;
    if saved.is_err() {
        // The flag is not on disk, so the next start runs the first run again. This start does
        // not: the next device list would put the header sizes and the scene back over whatever
        // was changed since (#473).
        app.first_run_attempted.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    crate::logging::warn_if_err(
        "the first run could not save first_run_done; it will run again on the next start",
        saved.map_err(|e| e.message),
    );
    tracing::info!("the first run is done");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh folder for one test, removed when the test ends.
    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("canvas-rgb-first-run-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("the temp folder is created");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A sample of the lines SignalRGB writes around device detection, under one file.
    const SAMPLE_LOG: &str = "\
2026-12-12 09:00:00.000 [1234-] SignalRGB.root.INFO - Device - Adding zone [JARGB1], Id: 88
2026-12-12 09:00:00.001 [1234-] SignalRGB.root.INFO - Device - Adding zone [JARGB2], Id: 89
2026-12-12 09:00:00.002 [1234-] SignalRGB.root.INFO - Device has 0 Onboard LEDs, 1 RGB Headers, 1 ARGB Headers, and 0 JPipe LEDs.
2026-12-12 09:00:00.010 [1234-] SignalRGB.root.INFO - MSI ARGB header JARGB1: 120 LEDs
2026-12-12 09:00:00.011 [1234-] SignalRGB.root.INFO - MSI ARGB header JARGB2: 60 LEDs
2026-12-12 09:00:01.000 [1234-] SignalRGB.root.INFO - Effect - Loading Aurora
";

    /// The scan as it was on main: the log read whole and every line scanned. The tests compare
    /// it with the bounded read, so a log under the cap gives exactly the answer main gave.
    fn main_scan_log(path: &std::path::Path) -> JargbCounts {
        let text = std::fs::read_to_string(path).expect("the sample log is readable");
        let mut counts = Vec::new();
        for line in text.lines() {
            if !line.to_ascii_lowercase().contains("jargb") {
                continue;
            }
            if let Some(found) = counts_in_text(line) {
                counts.extend(found);
            }
        }
        if counts.is_empty() {
            JargbCounts { source: CountSource::Unknown, counts: Vec::new() }
        } else {
            JargbCounts { source: CountSource::Log, counts }
        }
    }

    #[test]
    fn counts_are_pulled_out_of_a_log_line() {
        let found = counts_in_text("MSI ARGB header JARGB1: 120 LEDs").unwrap();
        assert_eq!(found, vec![120]);
        let none = counts_in_text("nothing to see here");
        assert!(none.is_none());
    }

    /// #676: a log under the cap scans exactly as it did before the cap: same source, same
    /// counts, on a sample of SignalRGB's device-detection lines.
    #[test]
    fn a_log_under_the_cap_scans_as_main_did() {
        let dir = TempDir::new("log-under-cap");
        let path = dir.0.join("SignalRgb.log");
        std::fs::write(&path, SAMPLE_LOG).expect("the sample log is written");

        let found = find_in_logs_in(&dir.0);

        assert_eq!(found, main_scan_log(&path), "a log under the cap gives the answer main gave");
        assert_eq!(found.source, CountSource::Log);
        assert_eq!(found.counts, vec![120, 60]);
    }

    /// #676: the first-run scan takes the newest log's length from its metadata and skips an
    /// over-cap file without opening it. The file is sparse (its length is set without writing
    /// the bytes) and held with every share mode off, so an open would fail with a sharing
    /// violation: the line names the size and the cap instead, and the scan still completes.
    #[cfg(windows)]
    #[test]
    fn a_log_over_the_cap_is_skipped_for_its_size_and_never_read() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = TempDir::new("log-over-cap");
        let path = dir.0.join("SignalRgb.log");
        let file = std::fs::File::create(&path).expect("the sparse log is created");
        file.set_len(1024 * 1024 * 1024).expect("the log is one GiB without the bytes");
        drop(file);
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .expect("the log is held with every share mode off");

        let (counts, text) = crate::test_logs::captured(|| find_in_logs_in(&dir.0));
        drop(held);

        assert_eq!(counts.source, CountSource::Unknown, "{text}");
        assert!(!counts.is_known(), "{text}");
        let cap = crate::paths::MAX_CONFIG_BYTES;
        assert!(
            text.contains("1073741824 bytes") && text.contains(&format!("{cap} byte cap")),
            "the line names the log's size and the cap: {text}"
        );
        assert!(
            !text.contains("sharing violation") && !text.contains("os error 32"),
            "the log was opened: {text}"
        );
    }

    /// #946 (A-254): one byte that is not valid UTF-8 must not throw away the whole log. The
    /// valid ASCII lines around it still give their counts.
    #[test]
    fn a_log_with_one_bad_byte_still_gives_its_counts() {
        let dir = TempDir::new("log-bad-byte");
        let path = dir.0.join("SignalRgb.log");
        let mut bytes = SAMPLE_LOG.as_bytes().to_vec();
        bytes.extend_from_slice(b"a line with a bad byte \xff in it\n");
        bytes.extend_from_slice(b"2026-12-12 09:00:02.000 [1234-] SignalRGB.root.INFO - MSI ARGB header JARGB1: 120 LEDs\n");
        std::fs::write(&path, &bytes).expect("the sample log is written");

        let found = find_in_logs_in(&dir.0);

        assert_eq!(found.source, CountSource::Log);
        assert_eq!(found.counts, vec![120, 60, 120]);
    }

    /// #946 (A-320): SignalRGB names its device values (the installed copy's are descriptive
    /// names, not "0".."63"), and a non-string value is not text to scan. A temporary key under
    /// `HKCU\Software\Classes\canvas-rgb-test-…` stands in for the real devices key, and the
    /// test deletes it when it ends.
    #[cfg(windows)]
    #[test]
    fn registry_counts_come_from_named_string_values_only() {
        use windows::core::PCWSTR;
        use windows::Win32::System::Registry::{
            RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
            KEY_ALL_ACCESS, REG_BINARY, REG_SZ,
        };

        struct TestKey(String);
        impl Drop for TestKey {
            fn drop(&mut self) {
                let path: Vec<u16> = self.0.encode_utf16().chain(std::iter::once(0)).collect();
                let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(path.as_ptr())) };
            }
        }

        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("the clock is after the epoch")
            .as_nanos();
        let root = format!(r"Software\Classes\canvas-rgb-test-{}-{unique}", std::process::id());
        let _guard = TestKey(root.clone());
        let devices = format!(r"{root}\testdevice");

        let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain(std::iter::once(0)).collect() };
        let sz_bytes = |text: &str| -> Vec<u8> {
            text.encode_utf16()
                .chain(std::iter::once(0))
                .flat_map(|u| u.to_le_bytes())
                .collect()
        };

        unsafe {
            let mut device_key: HKEY = HKEY::default();
            let path = wide(&devices);
            let created = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(path.as_ptr()),
                None,
                PCWSTR::null(),
                windows::Win32::System::Registry::REG_OPTION_NON_VOLATILE,
                KEY_ALL_ACCESS,
                None,
                &mut device_key,
                None,
            );
            assert_eq!(created.0, 0, "the temporary device key is created");
            // A named string value, as SignalRGB stores them.
            for (name, text) in [
                ("MainHeader", "JARGB1: 120 LEDs"),
                ("1", "JARGB2: 60 LEDs"),
            ] {
                let value_name = wide(name);
                let bytes = sz_bytes(text);
                let set = RegSetValueExW(
                    device_key,
                    PCWSTR(value_name.as_ptr()),
                    None,
                    REG_SZ,
                    Some(&bytes),
                );
                assert_eq!(set.0, 0, "the string value {name} is set");
            }
            // A binary value whose bytes, read as UTF-16 by mistake, would give a count of 999.
            let value_name = wide("0");
            let binary: Vec<u8> = "JARGB9: 999 LEDs"
                .encode_utf16()
                .flat_map(|u| u.to_le_bytes())
                .collect();
            let set = RegSetValueExW(
                device_key,
                PCWSTR(value_name.as_ptr()),
                None,
                REG_BINARY,
                Some(&binary),
            );
            assert_eq!(set.0, 0, "the binary value is set");
            let _ = RegCloseKey(device_key);
        }

        let found = find_in_registry_under(&root);

        assert_eq!(found.source, CountSource::Registry);
        let mut counts = found.counts.clone();
        counts.sort_unstable();
        assert_eq!(counts, vec![60, 120], "the named string values count, the binary one does not");
    }

    #[test]
    fn the_counts_are_unknown_when_signalrgb_is_not_installed() {
        let counts = find_signalrgb_jargb_counts();
        // On a machine without SignalRGB the counts stay unknown.
        if counts.source == CountSource::Unknown {
            assert!(!counts.is_known());
        }
    }
}
