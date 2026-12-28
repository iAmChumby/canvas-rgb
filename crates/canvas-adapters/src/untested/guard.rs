//! Guarded HID transport for untested drivers (#1168).
//!
//! Every write an untested driver makes — feature reports, output reports, and plain writes —
//! passes through [`Guarded`], which checks the report id, command prefix, and full packet length
//! against the driver's declared [`PacketShape`] table before forwarding anything to the device.
//!
//! This module is the only place under `untested/` allowed to touch `hidapi` or open a device
//! handle; the inner [`RawTransport`] is private to [`Guarded`] and never exposed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::{pick_unit, UntestedDriver};

/// How a packet travels to the device. A command that is volatile as one kind is not shown to be
/// volatile as another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PacketKind {
    Feature,
    Output,
    Write,
}

impl PacketKind {
    fn words(self) -> &'static str {
        match self {
            PacketKind::Feature => "feature report",
            PacketKind::Output => "output report",
            PacketKind::Write => "write",
        }
    }
}

/// One allowed volatile command packet shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PacketShape {
    /// The one transfer this command may use.
    pub kind: PacketKind,
    /// Byte 0 of the packet (HID report id).
    pub report_id: u8,
    /// Bytes immediately after the report id that identify the command.
    pub prefix: &'static [u8],
    /// Exact total packet length including the report id.
    pub len: usize,
    /// Why this command is volatile (forgotten when unplugged), citing its source.
    pub source: &'static str,
}

/// Low-level transport wrapped exclusively inside [`Guarded`].
pub trait RawTransport: Send + Sync {
    fn send_feature(&mut self, data: &[u8]) -> Result<(), String>;
    fn send_output(&mut self, data: &[u8]) -> Result<(), String>;
    fn write(&mut self, data: &[u8]) -> Result<(), String>;
    fn get_feature(&mut self, buf: &mut [u8]) -> Result<usize, String>;
    fn read_timeout(&mut self, buf: &mut [u8], timeout_ms: i32) -> Result<usize, String>;
}

/// Opens a device for an untested driver. Production uses [`RealDriverOpener`]; tests use a fake.
/// `release` is the firmware release the owner confirmed: another one is not opened.
pub trait DriverOpener: Send + Sync {
    fn open(&self, driver: &UntestedDriver, release: u16) -> Result<Box<dyn RawTransport>, String>;
}

/// The only transport an untested driver receives.
///
/// Its inner handle and shape table are private and cannot be extracted or bypassed.
pub struct Guarded {
    driver_id: &'static str,
    shapes: &'static [PacketShape],
    inner: Box<dyn RawTransport>,
    lost: Arc<AtomicBool>,
}

impl Guarded {
    pub(super) fn new(
        driver_id: &'static str,
        shapes: &'static [PacketShape],
        inner: Box<dyn RawTransport>,
    ) -> Self {
        Self { driver_id, shapes, inner, lost: Arc::default() }
    }

    /// Set when a send to the device failed, as it does once the device was unplugged.
    pub fn lost_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.lost)
    }

    fn noted(&self, sent: Result<(), String>) -> Result<(), String> {
        if sent.is_err() {
            self.lost.store(true, Ordering::SeqCst);
        }
        sent
    }

    fn check(&self, kind: PacketKind, data: &[u8]) -> Result<(), String> {
        let words = kind.words();
        if data.is_empty() {
            return Err(format!(
                "Blocked an empty {words} for {}; nothing was sent.",
                self.driver_id
            ));
        }
        let report_id = data[0];
        let payload = &data[1..];
        let allowed = self.shapes.iter().any(|shape| {
            shape.kind == kind
                && !shape.prefix.is_empty()
                && shape.len > 0
                && !shape.source.trim().is_empty()
                && shape.prefix.len() < shape.len
                && data.len() == shape.len
                && report_id == shape.report_id
                && payload.starts_with(shape.prefix)
        });
        if !allowed {
            return Err(format!(
                "Blocked an unexpected {words} for {} (report 0x{report_id:02X}, {} bytes); nothing was sent.",
                self.driver_id,
                data.len()
            ));
        }
        Ok(())
    }

    pub fn send_feature(&mut self, data: &[u8]) -> Result<(), String> {
        self.check(PacketKind::Feature, data)?;
        let sent = self.inner.send_feature(data);
        self.noted(sent)
    }

    pub fn send_output(&mut self, data: &[u8]) -> Result<(), String> {
        self.check(PacketKind::Output, data)?;
        let sent = self.inner.send_output(data);
        self.noted(sent)
    }

    pub fn write(&mut self, data: &[u8]) -> Result<(), String> {
        self.check(PacketKind::Write, data)?;
        let sent = self.inner.write(data);
        self.noted(sent)
    }

    pub fn get_feature(&mut self, buf: &mut [u8]) -> Result<usize, String> {
        if buf.is_empty() {
            return Err(format!(
                "Could not read a feature report for {}: buffer was empty.",
                self.driver_id
            ));
        }
        self.inner.get_feature(buf)
    }

    pub fn read_timeout(&mut self, buf: &mut [u8], timeout_ms: i32) -> Result<usize, String> {
        self.inner.read_timeout(buf, timeout_ms)
    }
}

/// Opens an untested driver's device and wraps it immediately in [`Guarded`].
pub fn open_guarded(
    opener: &dyn DriverOpener,
    driver: &UntestedDriver,
    release: u16,
) -> Result<Guarded, String> {
    validate_driver_table(std::slice::from_ref(driver))?;
    let raw = opener.open(driver, release)?;
    Ok(Guarded::new(driver.id, driver.shapes, raw))
}

/// Validates a table of untested drivers: non-empty metadata, unique ids, and every packet shape
/// having a positive length, a prefix that fits, and a non-empty `source` explaining why it is
/// volatile.
pub fn validate_driver_table(drivers: &[UntestedDriver]) -> Result<(), String> {
    let mut ids = std::collections::BTreeSet::new();
    for driver in drivers {
        if driver.id.trim().is_empty() {
            return Err("an untested driver has an empty id".into());
        }
        if !ids.insert(driver.id) {
            return Err(format!("duplicate untested driver id: {}", driver.id));
        }
        if driver.name.trim().is_empty() {
            return Err(format!("untested driver {} has an empty name", driver.id));
        }
        if driver.vendor.trim().is_empty() {
            return Err(format!("untested driver {} has an empty vendor", driver.id));
        }
        if driver.shapes.is_empty() {
            return Err(format!("untested driver {} declares no packet shapes", driver.id));
        }
        for (idx, shape) in driver.shapes.iter().enumerate() {
            if shape.prefix.is_empty() {
                return Err(format!(
                    "untested driver {} shape #{idx} has an empty prefix, which allows any command",
                    driver.id
                ));
            }
            if shape.len == 0 {
                return Err(format!("untested driver {} shape #{idx} has length 0", driver.id));
            }
            if shape.prefix.len() >= shape.len {
                return Err(format!(
                    "untested driver {} shape #{idx} prefix ({} bytes) does not fit in length {}",
                    driver.id,
                    shape.prefix.len(),
                    shape.len
                ));
            }
            if shape.source.trim().is_empty() {
                return Err(format!(
                    "untested driver {} shape #{idx} has an empty source explanation",
                    driver.id
                ));
            }
        }
    }
    Ok(())
}

struct RealRawTransport(std::sync::Mutex<hidapi::HidDevice>);

impl RawTransport for RealRawTransport {
    fn send_feature(&mut self, data: &[u8]) -> Result<(), String> {
        let dev = self.0.lock().unwrap_or_else(|e| e.into_inner());
        dev.send_feature_report(data).map_err(|e| format!("could not send feature report: {e}"))
    }

    fn send_output(&mut self, data: &[u8]) -> Result<(), String> {
        let dev = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let n = dev.write(data).map_err(|e| format!("could not send output report: {e}"))?;
        if n != data.len() {
            return Err(format!("short output report write ({n} of {} bytes)", data.len()));
        }
        Ok(())
    }

    fn write(&mut self, data: &[u8]) -> Result<(), String> {
        let dev = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let n = dev.write(data).map_err(|e| format!("could not write to device: {e}"))?;
        if n != data.len() {
            return Err(format!("short write ({n} of {} bytes)", data.len()));
        }
        Ok(())
    }

    fn get_feature(&mut self, buf: &mut [u8]) -> Result<usize, String> {
        let dev = self.0.lock().unwrap_or_else(|e| e.into_inner());
        dev.get_feature_report(buf).map_err(|e| format!("could not read feature report: {e}"))
    }

    fn read_timeout(&mut self, buf: &mut [u8], timeout_ms: i32) -> Result<usize, String> {
        let dev = self.0.lock().unwrap_or_else(|e| e.into_inner());
        dev.read_timeout(buf, timeout_ms).map_err(|e| format!("could not read from device: {e}"))
    }
}

/// Opens real Windows HID interfaces matching `(vid, pid, usage_page)`.
#[derive(Debug, Default, Clone, Copy)]
pub struct RealDriverOpener;

impl DriverOpener for RealDriverOpener {
    fn open(&self, driver: &UntestedDriver, release: u16) -> Result<Box<dyn RawTransport>, String> {
        let api = hidapi::HidApi::new().map_err(|e| format!("could not open HID: {e}"))?;
        let found: Vec<&hidapi::DeviceInfo> = api
            .device_list()
            .filter(|i| {
                i.vendor_id() == driver.vid
                    && i.product_id() == driver.pid
                    && i.usage_page() == driver.usage_page
            })
            .collect();
        let units: Vec<(u16, i32, u16)> =
            found.iter().map(|i| (i.release_number(), i.interface_number(), i.usage())).collect();
        let info = found[pick_unit(driver, &units, release)?];
        let dev = api
            .open_path(info.path())
            .map_err(|e| format!("could not open {}: {e}", driver.name))?;
        Ok(Box::new(RealRawTransport(std::sync::Mutex::new(dev))))
    }
}
