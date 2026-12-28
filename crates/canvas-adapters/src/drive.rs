//! The drive rule: which devices the app drives itself, and which every writer must leave alone.
//!
//! The app drives some devices through a native adapter of its own, and OpenRGB also detects the
//! same hardware as a second device. Frames through OpenRGB's driver for these break the device,
//! so the copy is never written to: no frame from the daemon, no light for it, and no boot colour
//! or black paint from the service. Every place that writes to a device asks this one question
//! (#393, #413). It lives here, beside the adapters, because both `canvas-daemon` and `canvas-svc`
//! reach this crate and the answer must be the same for both.

use canvas_proto::DeviceId;
use std::collections::BTreeSet;
use std::sync::{OnceLock, RwLock};

/// Devices the app never writes to, matched on the HID path inside the device id.
/// OpenRGB's driver for each of these breaks the device when it is streamed to:
///
/// - `VID_3151&PID_4015`, the ROYUAN MonsGeek keyboard: frames through OpenRGB blank its
///   lights and stop it typing (lighting session 2, 2026-10-26). OpenRGB's detector for it
///   cannot be turned off in its config, so the app drops OpenRGB's copy and drives the
///   keyboard through the native `royuan` adapter instead (see the daemon's `composite`).
pub const NOT_DRIVEN: &[&str] = &["VID_3151&PID_4015"];

/// Formats the uppercase Windows HID pattern for a USB `(vid, pid)` pair.
pub fn vid_pid_pattern(vid: u16, pid: u16) -> String {
    format!("VID_{vid:04X}&PID_{pid:04X}")
}

fn runtime_suppressed() -> &'static RwLock<BTreeSet<String>> {
    static SET: OnceLock<RwLock<BTreeSet<String>>> = OnceLock::new();
    SET.get_or_init(|| RwLock::new(BTreeSet::new()))
}

/// Suppresses OpenRGB frames for `vid:pid` while an untested native driver owns it (#1168).
pub fn suppress_vid_pid(vid: u16, pid: u16) {
    let mut set = runtime_suppressed().write().unwrap_or_else(|e| e.into_inner());
    set.insert(vid_pid_pattern(vid, pid));
}

/// Re-allows OpenRGB frames for `vid:pid` after an untested native driver is switched off (#1168).
pub fn allow_vid_pid(vid: u16, pid: u16) {
    let mut set = runtime_suppressed().write().unwrap_or_else(|e| e.into_inner());
    set.remove(&vid_pid_pattern(vid, pid));
}

/// Suppresses one OpenRGB device by its whole id, for a copy whose id does not carry VID:PID
/// (a device with a serial number).
pub fn suppress_id(id: &DeviceId) {
    let mut set = runtime_suppressed().write().unwrap_or_else(|e| e.into_inner());
    set.insert(id.0.to_ascii_uppercase());
}

/// Undoes [`suppress_id`].
pub fn allow_id(id: &DeviceId) {
    let mut set = runtime_suppressed().write().unwrap_or_else(|e| e.into_inner());
    set.remove(&id.0.to_ascii_uppercase());
}

/// A whole id matches itself only; a `VID_..&PID_..` token matches every path that carries it.
fn suppresses(entry: &str, upper_id: &str) -> bool {
    if entry.starts_with("OPENRGB:") {
        entry == upper_id
    } else {
        upper_id.contains(entry)
    }
}

/// True for a device on the fixed [`NOT_DRIVEN`] list. Ask this, not [`is_driven`], to decide
/// what is saved or deleted: every other suppression ends when its driver is turned off.
pub fn is_never_driven(id: &DeviceId) -> bool {
    let upper = id.0.to_ascii_uppercase();
    NOT_DRIVEN.iter().any(|path| upper.contains(path))
}

/// True when the app may send frames to this device, checking [`NOT_DRIVEN`] plus an explicit
/// caller-owned suppression set (keeps parallel tests free of process-wide state).
pub fn is_driven_with(id: &DeviceId, extra_suppressed: &BTreeSet<String>) -> bool {
    let upper = id.0.to_ascii_uppercase();
    !is_never_driven(id)
        && !extra_suppressed.iter().any(|entry| suppresses(entry, &upper))
}

/// True when the app may send frames to this device.
pub fn is_driven(id: &DeviceId) -> bool {
    let upper = id.0.to_ascii_uppercase();
    if is_never_driven(id) {
        return false;
    }
    let set = runtime_suppressed().read().unwrap_or_else(|e| e.into_inner());
    !set.iter().any(|entry| suppresses(entry, &upper))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rule the daemon has always applied (#393): the keyboard's OpenRGB copy is never
    /// driven, its native `royuan` id is, and any other device is.
    #[test]
    fn the_monsgeek_keyboard_is_never_driven_and_the_rest_are() {
        let keyboard = DeviceId(
            r"openrgb:HID: \\?\HID#VID_3151&PID_4015&MI_02#9&298b2e71&0&0000#{4d1e55b2}".into(),
        );
        let mic = DeviceId(r"openrgb:HID: \\?\HID#VID_03F0&PID_028C&MI_00#a&eb32b1c".into());
        assert!(!super::is_driven(&keyboard));
        assert!(!super::is_driven(&DeviceId(keyboard.0.to_lowercase())));
        assert!(super::is_driven(&mic));
        assert!(super::is_driven(&DeviceId("openrgb:A1B2C3D4E5F6".into())));
        // The native adapter's id does not carry the HID path, so the keyboard it drives stays.
        assert!(super::is_driven(&DeviceId("royuan:3151:4015".into())));
    }

    #[test]
    fn runtime_suppression_blocks_and_restores_openrgb_copy() {
        let copy = DeviceId(r"openrgb:HID: \\?\HID#VID_CAFE&PID_1234&MI_02#9&test".into());
        let mut extra = BTreeSet::new();
        assert!(is_driven_with(&copy, &extra));
        extra.insert(vid_pid_pattern(0xCAFE, 0x1234));
        assert!(!is_driven_with(&copy, &extra));
        assert!(!is_driven_with(&DeviceId(copy.0.to_lowercase()), &extra));
        assert!(is_driven_with(&DeviceId("untested:fake-kb".into()), &extra));

        suppress_vid_pid(0xCAFE, 0x5678);
        let global_copy = DeviceId(r"openrgb:HID: \\?\HID#VID_CAFE&PID_5678&MI_00#9&test".into());
        assert!(!is_driven(&global_copy));
        allow_vid_pid(0xCAFE, 0x5678);
        assert!(is_driven(&global_copy));
    }
}
