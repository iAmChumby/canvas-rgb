//! The daemon's one adapter: OpenRGB for most devices, plus native adapters for the
//! devices OpenRGB drives badly.
//!
//! Every caller (the supervisor, the frame sinks, readback, resize) goes through
//! `App::adapter`, so the native devices join the device list and get frames without any
//! caller knowing which adapter serves them. A device is routed by its id prefix.

use std::time::Instant;

use async_trait::async_trait;
use canvas_adapters::eightbitdo_ultimate2::ring::{RingLightAdapter, RING_PREFIX};
use canvas_adapters::openrgb::OpenRgbAdapter;
use canvas_adapters::royuan::{RetryPolicy, RoyuanAdapter};
use canvas_proto::device::AdapterCapabilities;
use canvas_proto::traits::{AdapterError, DeviceAdapter};
use canvas_proto::{DeviceId, DeviceInfo, Rgb8};

/// The id prefix of the ROYUAN MonsGeek keyboard's native adapter.
const ROYUAN_PREFIX: &str = "royuan:";

pub struct CompositeAdapter {
    openrgb: OpenRgbAdapter,
    royuan: RoyuanAdapter,
    /// Whether the keyboard may be enumerated/opened over HID. False in fakes
    /// mode (#199): the keyboard adapter is never touched at all.
    keyboard_enabled: bool,
    /// When the keyboard's wait between open attempts allows the next one, and how the wait
    /// grows when it keeps dropping (#312 review pass 3, S1c).
    royuan_retry: RetryPolicy,
    /// When the keyboard's current connection opened, while it is connected.
    royuan_up_since: Option<Instant>,
    /// The controller's two stick rings, a light that takes stills (#376). `None` until the
    /// daemon gives it the pad's shared vendor channel; fakes mode never does.
    rings: Option<RingLightAdapter>,
    /// Active untested drivers keyed by `untested:<driver_id>` (#1168).
    untested: Option<crate::untested::UntestedAdapterMap>,
    /// Uppercase `VID_XXXX&PID_YYYY` tokens currently owned by untested drivers (#1168).
    suppressed: Option<crate::untested::SuppressedSet>,
}

impl CompositeAdapter {
    /// The product's adapter: the OpenRGB controllers and the keyboard, whose still bookkeeping
    /// lives in the daemon's user directory so a restart cannot reset its counters (#312).
    pub fn new(openrgb: OpenRgbAdapter) -> Self {
        let store = canvas_adapters::royuan::FileStillStore::new(crate::paths::royuan_stills_file());
        Self::with_keyboard(openrgb, RoyuanAdapter::with_file_store(Box::new(store)))
    }

    /// OpenRGB only: the keyboard adapter is held but never enumerated,
    /// opened or written. This is the fakes-mode adapter (#199).
    pub fn openrgb_only(openrgb: OpenRgbAdapter) -> Self {
        Self {
            openrgb,
            royuan: RoyuanAdapter::new(),
            keyboard_enabled: false,
            royuan_retry: RetryPolicy::new(),
            royuan_up_since: None,
            rings: None,
            untested: None,
            suppressed: None,
        }
    }

    /// Adds the controller's rings, which route by the `ring:` id prefix. The ring adapter holds
    /// the pad's shared vendor channel and sends the pad nothing unless the peripheral write gate
    /// is on, so adding it opens and writes nothing by itself.
    pub fn with_rings(mut self, rings: RingLightAdapter) -> Self {
        self.rings = Some(rings);
        self
    }

    /// Wires active untested drivers and the OpenRGB suppression set shared with [`crate::untested::UntestedManager`].
    pub fn with_untested(
        mut self,
        untested: crate::untested::UntestedAdapterMap,
        suppressed: crate::untested::SuppressedSet,
    ) -> Self {
        self.untested = Some(untested);
        self.suppressed = Some(suppressed);
        self
    }

    /// Like [`new`](Self::new), with a keyboard adapter of the caller's.
    ///
    /// The daemon builds the real keyboard; the tests build one over a fake HID transport, so
    /// the resume guard can see the reports the keyboard sends (`crates/canvas-daemon/tests/
    /// resume_guard.rs`).
    pub fn with_keyboard(openrgb: OpenRgbAdapter, keyboard: RoyuanAdapter) -> Self {
        Self {
            openrgb,
            royuan: keyboard,
            keyboard_enabled: true,
            royuan_retry: RetryPolicy::new(),
            royuan_up_since: None,
            rings: None,
            untested: None,
            suppressed: None,
        }
    }

    fn is_royuan(id: &DeviceId) -> bool {
        id.0.starts_with(ROYUAN_PREFIX)
    }

    fn is_ring(id: &DeviceId) -> bool {
        id.0.starts_with(RING_PREFIX)
    }

    fn is_untested(id: &DeviceId) -> bool {
        id.0.starts_with(canvas_adapters::untested::UNTESTED_PREFIX)
    }

    fn is_openrgb_driven(&self, id: &DeviceId) -> bool {
        match &self.suppressed {
            Some(set) => {
                let guard = set.read().unwrap_or_else(|e| e.into_inner());
                canvas_adapters::drive::is_driven_with(id, &guard)
            }
            None => crate::is_driven(id),
        }
    }

    /// Whether the composite hands this device's frames to OpenRGB (every device it does not
    /// serve natively).
    pub fn is_openrgb_device(id: &DeviceId) -> bool {
        !Self::is_royuan(id) && !Self::is_ring(id) && !Self::is_untested(id)
    }

    /// Opens the keyboard if it is closed and the retry window has passed.
    ///
    /// A keyboard that drops again within 30 s of connecting waits twice as long each time, up
    /// to five minutes, and a keyboard that stayed up five minutes starts again from five
    /// seconds (#312 review pass 3, S1c): a USB endpoint that re-enumerates every few seconds
    /// must not send a mode report on every cycle.
    async fn ensure_royuan(&mut self) -> Result<(), AdapterError> {
        if !self.keyboard_enabled {
            return Err(AdapterError::NotConnected);
        }
        let now = Instant::now();
        if self.royuan.is_connected() {
            self.royuan_up_since.get_or_insert(now);
            return Ok(());
        }
        // Closed. If it was open a moment ago, that connection dropped: charge it once.
        if let Some(opened) = self.royuan_up_since.take() {
            self.royuan_retry.dropped(now, opened);
            tracing::info!(
                wait_ms = self.royuan_retry.delay().as_millis() as u64,
                up_ms = now.saturating_duration_since(opened).as_millis() as u64,
                "the ROYUAN keyboard dropped; the next open waits longer"
            );
        }
        if !self.royuan_retry.may_open(now) {
            return Err(AdapterError::NotConnected);
        }
        match self.royuan.connect().await {
            Ok(()) => {
                self.royuan_up_since = Some(now);
                Ok(())
            }
            Err(e) => {
                self.royuan_retry.failed(now);
                Err(e)
            }
        }
    }
}

#[async_trait]
impl DeviceAdapter for CompositeAdapter {
    fn name(&self) -> &'static str {
        "composite"
    }

    fn capabilities(&self) -> AdapterCapabilities {
        self.openrgb.capabilities()
    }

    async fn connect(&mut self) -> Result<(), AdapterError> {
        // The keyboard is optional: its absence never fails the OpenRGB connection.
        let _ = self.ensure_royuan().await;
        self.openrgb.connect().await
    }

    async fn disconnect(&mut self) -> Result<(), AdapterError> {
        // Only OpenRGB is driven by the supervisor's reconnect/timeout path: tearing down a hung
        // OpenRGB link must not disconnect the independent ROYUAN keyboard or charge it a drop (#922).
        self.openrgb.disconnect().await
    }

    /// The link state is OpenRGB's: the supervisor reconnects OpenRGB, the keyboard
    /// reopens on its own.
    fn is_connected(&self) -> bool {
        self.openrgb.is_connected()
    }

    async fn rescan(&mut self) -> Result<(), AdapterError> {
        // Only OpenRGB re-detects hardware; the keyboard is a fixed HID device (#290).
        self.openrgb.rescan().await
    }

    async fn discover(&mut self) -> Result<Vec<DeviceInfo>, AdapterError> {
        // OpenRGB's copy of a natively driven device is dropped, so it is listed once.
        let mut devices: Vec<DeviceInfo> = self
            .openrgb
            .discover()
            .await?
            .into_iter()
            .filter(|d| self.is_openrgb_driven(&d.id))
            .collect();
        if let Some(untested) = self.untested.as_ref() {
            let mut map = untested.lock().await;
            for (key, adapter) in map.iter_mut() {
                match adapter.discover().await {
                    Ok(found) => devices.extend(found),
                    Err(e) => tracing::debug!(driver = %key, error = %e, "untested driver could not be listed"),
                }
            }
        }
        if let Some(rings) = self.rings.as_mut() {
            match rings.discover().await {
                Ok(found) => devices.extend(found),
                Err(e) => tracing::debug!(error = %e, "the controller rings could not be listed"),
            }
        }
        if !self.keyboard_enabled {
            return Ok(devices);
        }
        match self.royuan.discover().await {
            Ok(keyboard) if !keyboard.is_empty() => {
                if let Err(e) = self.ensure_royuan().await {
                    tracing::debug!(error = %e, "the ROYUAN keyboard could not be opened yet");
                }
                devices.extend(keyboard);
            }
            Ok(_) => {}
            Err(e) => tracing::debug!(error = %e, "the ROYUAN keyboard could not be listed"),
        }
        Ok(devices)
    }

    async fn write_frame(&mut self, device: &DeviceId, colors: &[Rgb8]) -> Result<(), AdapterError> {
        if Self::is_untested(device) {
            return match self.untested.as_ref() {
                Some(slot) => {
                    let mut map = slot.lock().await;
                    let key = find_untested_key(&map, device);
                    match key.and_then(|k| map.get_mut(&k)) {
                        Some(adapter) => adapter.write_frame(device, colors).await,
                        None => Err(AdapterError::NotConnected),
                    }
                }
                None => Err(AdapterError::NotConnected),
            };
        }
        if Self::is_ring(device) {
            return match self.rings.as_mut() {
                Some(rings) => rings.write_frame(device, colors).await,
                None => Err(AdapterError::NotConnected),
            };
        }
        if Self::is_royuan(device) {
            self.ensure_royuan().await?;
            return self.royuan.write_frame(device, colors).await;
        }
        if !self.is_openrgb_driven(device) {
            return Err(AdapterError::Unsupported("this device is driven natively"));
        }
        self.openrgb.write_frame(device, colors).await
    }

    async fn set_zone_size(&mut self, device: &DeviceId, zone: u32, leds: u32) -> Result<(), AdapterError> {
        if Self::is_untested(device) {
            return match self.untested.as_ref() {
                Some(slot) => {
                    let mut map = slot.lock().await;
                    let key = find_untested_key(&map, device);
                    match key.and_then(|k| map.get_mut(&k)) {
                        Some(adapter) => adapter.set_zone_size(device, zone, leds).await,
                        None => Err(AdapterError::NotConnected),
                    }
                }
                None => Err(AdapterError::NotConnected),
            };
        }
        if Self::is_ring(device) {
            return match self.rings.as_mut() {
                Some(rings) => rings.set_zone_size(device, zone, leds).await,
                None => Err(AdapterError::NotConnected),
            };
        }
        if Self::is_royuan(device) {
            if !self.keyboard_enabled {
                return Err(AdapterError::NotConnected);
            }
            return self.royuan.set_zone_size(device, zone, leds).await;
        }
        self.openrgb.set_zone_size(device, zone, leds).await
    }

    async fn identify(&mut self, device: &DeviceId, zone: u32, led: u32) -> Result<(), AdapterError> {
        if Self::is_untested(device) {
            return match self.untested.as_ref() {
                Some(slot) => {
                    let mut map = slot.lock().await;
                    let key = find_untested_key(&map, device);
                    match key.and_then(|k| map.get_mut(&k)) {
                        Some(adapter) => adapter.identify(device, zone, led).await,
                        None => Err(AdapterError::NotConnected),
                    }
                }
                None => Err(AdapterError::NotConnected),
            };
        }
        if Self::is_ring(device) {
            return match self.rings.as_mut() {
                Some(rings) => rings.identify(device, zone, led).await,
                None => Err(AdapterError::NotConnected),
            };
        }
        if Self::is_royuan(device) {
            self.ensure_royuan().await?;
            return self.royuan.identify(device, zone, led).await;
        }
        self.openrgb.identify(device, zone, led).await
    }

    async fn read_back(&mut self, device: &DeviceId) -> Result<Vec<Rgb8>, AdapterError> {
        if Self::is_untested(device) {
            return match self.untested.as_ref() {
                Some(slot) => {
                    let mut map = slot.lock().await;
                    let key = find_untested_key(&map, device);
                    match key.and_then(|k| map.get_mut(&k)) {
                        Some(adapter) => adapter.read_back(device).await,
                        None => Err(AdapterError::NotConnected),
                    }
                }
                None => Err(AdapterError::NotConnected),
            };
        }
        if Self::is_ring(device) {
            return match self.rings.as_mut() {
                Some(rings) => rings.read_back(device).await,
                None => Err(AdapterError::NotConnected),
            };
        }
        if Self::is_royuan(device) {
            if !self.keyboard_enabled {
                return Err(AdapterError::NotConnected);
            }
            return self.royuan.read_back(device).await;
        }
        self.openrgb.read_back(device).await
    }
}

fn find_untested_key(
    map: &std::collections::BTreeMap<DeviceId, Box<dyn DeviceAdapter>>,
    device: &DeviceId,
) -> Option<DeviceId> {
    if map.contains_key(device) {
        return Some(device.clone());
    }
    map.keys()
        .find(|key| device.0.starts_with(&format!("{}:", key.0)))
        .cloned()
}

impl canvas_adapters::resume::ResumeBehavior for CompositeAdapter {
    fn on_resume(&self) -> canvas_adapters::resume::OnResume {
        // The composite drives two adapters that hold a mode: the OpenRGB controllers and the
        // ROYUAN keyboard. Both set their mode again after a resume (#5).
        canvas_adapters::resume::OnResume::SetsModeAgain
    }
}

impl canvas_adapters::frame_lane::FrameLane for CompositeAdapter {
    fn frame_lane(&self) -> Option<OpenRgbAdapter> {
        // The OpenRGB link, shared with the adapter: the frame writers write on it and never
        // wait for the adapter lock the supervisor holds while it waits on OpenRGB (#233).
        Some(self.openrgb.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use canvas_adapters::royuan::{Opener, Transport, PRODUCT_ID, VENDOR_ID};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    struct FakeKeyboard;
    impl Transport for FakeKeyboard {
        fn send_feature(&mut self, _report: &[u8]) -> Result<(), String> { Ok(()) }
        fn get_feature(&mut self, _buf: &mut [u8]) -> Result<usize, String> { Ok(0) }
    }

    struct CountingOpener(Arc<AtomicUsize>);
    impl Opener for CountingOpener {
        fn present(&self) -> bool { true }
        fn open(&self) -> Result<Option<Box<dyn Transport>>, String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(Some(Box::new(FakeKeyboard)))
        }
    }

    #[tokio::test]
    async fn issue922_a091_disconnect_leaves_royuan_connected_without_backoff() {
        let opens = Arc::new(AtomicUsize::new(0));
        let kb = RoyuanAdapter::with_opener(Box::new(CountingOpener(opens.clone())));
        let mut adapter = CompositeAdapter::with_keyboard(OpenRgbAdapter::new("127.0.0.1", 1), kb);
        let key_id = DeviceId(format!("royuan:{VENDOR_ID:04x}:{PRODUCT_ID:04x}"));

        // OpenRGB port 1 fails, but the independent keyboard connected cleanly.
        let _ = adapter.connect().await;
        assert!(adapter.royuan.is_connected(), "keyboard should be connected");
        assert_eq!(opens.load(Ordering::SeqCst), 1);

        // OpenRGB supervisor calls disconnect() when an OpenRGB attempt times out.
        let _ = adapter.disconnect().await;
        assert!(adapter.royuan.is_connected(), "disconnecting OpenRGB must leave the keyboard connected");
        adapter
            .write_frame(&key_id, &[Rgb8::new(255, 0, 0)])
            .await
            .expect("keyboard write must not hit drop backoff after OpenRGB disconnect");
        assert_eq!(opens.load(Ordering::SeqCst), 1, "keyboard must not have been torn down and reopened");
    }
}
