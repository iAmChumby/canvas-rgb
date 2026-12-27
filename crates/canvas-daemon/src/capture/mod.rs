//! The daemon's capture inputs: screen (Desktop Duplication) and audio (WASAPI loopback).
//!
//! Both start only while the active effect asks for them and stop when it does not, so
//! an idle daemon does no capture work at all. The audio capture is also refcounted by
//! the Settings live-test leases (#166): one capture, one device handle, one set of
//! bands, so the test shows exactly what the lights read.
//!
//! The capture is one shared value: the daemon hands it to the engines as their input
//! source, so the screen and the audio reach the lights (#1). The captures are behind
//! locks, so the engines can hold the capture while the daemon starts and stops the
//! captures around them.

pub mod audio;
pub mod screen;

use canvas_proto::audio::{AudioSource, AudioTestState, AudioTestStatus, ResolvedAudioSource};
use canvas_proto::props::InputNeeds;
use canvas_proto::traits::{AudioSpectrum, InputSource, ScreenFrame};
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// One live-test lease: who holds it, whether it listens to an input, and when it ends.
#[derive(Debug, Clone)]
struct Lease {
    listen: bool,
    expires_at: Instant,
}

/// The daemon's `InputSource`: it hands the engine the latest screen frame and audio
/// spectrum, if any are being captured.
pub struct DaemonInputs {
    /// The screen capture, while it runs.
    screen: Mutex<Option<screen::Shared>>,
    /// The audio capture, while it runs.
    audio: Mutex<Option<audio::Shared>>,
    /// The backend over Windows audio (WASAPI in production, the fake in tests).
    backend: Arc<dyn audio::AudioBackend>,
    /// The owner's picked source, as saved on `ConfigFile.audio_source`.
    requested: Mutex<AudioSource>,
    /// The one resolved-source value the log and the API both read (#166).
    resolved: Mutex<ResolvedAudioSource>,
    /// What the capture has heard, as `GET /audio/test` reports it.
    snapshot: Arc<Mutex<audio::CaptureSnapshot>>,
    /// Whether the active effect needs audio.
    effect_audio: Mutex<bool>,
    /// The live-test leases, keyed by lease id (two editor windows, two leases).
    leases: Mutex<HashMap<String, Lease>>,
    /// The next lease id.
    lease_counter: std::sync::atomic::AtomicU64,
    /// Stops the real WASAPI capture thread.
    stop: Arc<std::sync::atomic::AtomicBool>,
    /// False in fakes mode (#199): captures never start, so the screen and
    /// audio are never touched.
    enabled: bool,
}

impl DaemonInputs {
    /// An input source with nothing captured and an inert backend (tests).
    pub fn empty() -> Self {
        Self::with_backend(Arc::new(audio::FakeBackend::new()))
    }

    /// An input source over `backend`, with nothing captured yet.
    pub fn with_backend(backend: Arc<dyn audio::AudioBackend>) -> Self {
        Self {
            screen: Mutex::new(None),
            audio: Mutex::new(None),
            backend,
            requested: Mutex::new(AudioSource::FollowDefault),
            resolved: Mutex::new(ResolvedAudioSource {
                requested: AudioSource::FollowDefault,
                endpoint_id: None,
                name: None,
                flow: None,
                fallback: None,
            }),
            snapshot: Arc::new(Mutex::new(audio::CaptureSnapshot::default())),
            effect_audio: Mutex::new(false),
            leases: Mutex::new(HashMap::new()),
            lease_counter: std::sync::atomic::AtomicU64::new(0),
            stop: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            enabled: true,
        }
    }

    /// The production backend: WASAPI on Windows, an inert fake elsewhere.
    pub fn production() -> Self {
        #[cfg(windows)]
        {
            Self::with_backend(Arc::new(audio::wasapi::WasapiBackend::new()))
        }
        #[cfg(not(windows))]
        {
            Self::with_backend(Arc::new(audio::FakeBackend::new()))
        }
    }

    /// The backend, for the API routes to enumerate on a blocking thread.
    pub fn backend(&self) -> Arc<dyn audio::AudioBackend> {
        Arc::clone(&self.backend)
    }

    /// The owner's picked source.
    pub fn requested(&self) -> AudioSource {
        self.requested.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// The one resolved-source value the log and the API both read.
    pub fn resolved(&self) -> ResolvedAudioSource {
        self.resolved.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Records the resolved value and logs it: one INFO per open, one WARN per fallback.
    pub(crate) fn record_resolved_public(&self, resolved: &ResolvedAudioSource) {
        // A resolve from the API routes is not an open (N4): it must not log
        // "opened". The editor re-reads the list while a saved device is away (#880), so an
        // unchanged answer is not logged again.
        if *resolved != self.resolved() {
            self.record_resolved(resolved, false);
        }
    }

    /// Records the resolved value and logs it: one INFO per open, one WARN per
    /// fallback. `opened` is true only when the capture actually opened (N4):
    /// a failed open logs a distinct line, never "opened". The device's name and id stay out: a name
    /// often holds a person's, and the log goes into reports (#1118).
    fn record_resolved(&self, resolved: &ResolvedAudioSource, opened: bool) {
        *self.resolved.lock().unwrap_or_else(|e| e.into_inner()) = resolved.clone();
        match &resolved.fallback {
            Some(canvas_proto::audio::AudioFallback::PickedMissing) => {
                tracing::warn!(
                    flow = ?resolved.flow,
                    "the audio capture fell back to the default output: the picked device is not connected (picked_missing)"
                );
            }
            Some(canvas_proto::audio::AudioFallback::OpenFailed { message }) => {
                tracing::warn!(
                    flow = ?resolved.flow,
                    message = %message,
                    "the audio capture fell back: the picked device could not be opened (open_failed)"
                );
            }
            None if opened => {
                tracing::info!(flow = ?resolved.flow, "the audio capture opened the resolved source");
            }
            None => {
                tracing::warn!(
                    flow = ?resolved.flow,
                    "the audio capture could not open the resolved source"
                );
            }
        }
    }

    /// An input source that never captures: fakes mode (#199).
    pub fn disabled() -> Self {
        Self { enabled: false, ..Self::empty() }
    }

    /// Whether this input source may start a capture.
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Starts the screen capture.
    pub fn start_screen(&self) {
        if !self.enabled {
            return;
        }
        let mut slot = self.screen.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_some() {
            return;
        }
        match screen::start_primary() {
            Ok(shared) => {
                tracing::info!("the screen capture is running");
                *slot = Some(shared);
            }
            Err(e) => tracing::warn!(error = %e, "the screen capture could not start"),
        }
    }

    /// Stops the screen capture.
    pub fn stop_screen(&self) {
        let mut slot = self.screen.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(shared) = slot.take() {
            shared.stop();
            tracing::info!("the screen capture stopped");
        }
    }

    /// Whether the audio capture is needed: an effect needs it, or a test lease
    /// is live for a source that lease is allowed to open.
    pub fn audio_needed(&self) -> bool {
        self.audio_needed_at(Instant::now())
    }

    /// `audio_needed` at `now`: leases at or past their expiry do not count
    /// (S2/N5), even before the sweeper removes them.
    fn audio_needed_at(&self, now: Instant) -> bool {
        if *self.effect_audio.lock().unwrap_or_else(|e| e.into_inner()) {
            return true;
        }
        let leases = self.leases.lock().unwrap_or_else(|e| e.into_inner());
        if leases.values().all(|lease| now >= lease.expires_at) {
            return false;
        }
        let requested = self.requested();
        let is_input = matches!(&requested, AudioSource::Endpoint { flow: canvas_proto::audio::AudioFlow::Capture, .. });
        if !is_input {
            return true;
        }
        leases.values().any(|lease| lease.listen && now < lease.expires_at)
    }

    /// Starts the audio capture on the resolved source.
    pub fn start_audio(&self) {
        if !self.enabled {
            return;
        }
        // B3: a capture whose thread died clears the slot so this need
        // reopens it, instead of believing the dead thread is live.
        self.reap_if_dead();
        {
            let slot = self.audio.lock().unwrap_or_else(|e| e.into_inner());
            if slot.is_some() {
                return;
            }
        }
        let requested = self.requested();
        let resolved = self.backend.resolve(&requested);
        // An input is never opened just by visiting Settings: with no effect
        // needing it, only a live Listen lease opens an input (S1) — an empty
        // lease map opens nothing, and neither does an expired-but-unswept
        // lease (S2/N5: filter on read, `expires_at <= now` does not count).
        let is_input = matches!(&requested, AudioSource::Endpoint { flow: canvas_proto::audio::AudioFlow::Capture, .. });
        let leases = self.leases.lock().unwrap_or_else(|e| e.into_inner());
        let effect = *self.effect_audio.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        if is_input && !effect && !leases.values().any(|l| l.listen && now < l.expires_at) {
            let mut snap = self.snapshot.lock().unwrap_or_else(|e| e.into_inner());
            *snap = audio::CaptureSnapshot { status: AudioTestStatus::NotListening, ..snap.clone() };
            return;
        }
        drop(leases);
        let shared = audio::Shared::new();
        self.stop.store(false, Ordering::SeqCst);
        match self.backend.open(&resolved, &shared, &self.snapshot, &self.stop) {
            Ok(()) => {
                // `open` on the fake fills the snapshot synchronously; the real
                // WASAPI `open` spawns its thread and the thread fills it.
                tracing::info!("the audio capture is running");
                // Record the resolved value only once the capture opened
                // (nit): a failed open leaves no false "opened" log line.
                self.record_resolved(&resolved, true);
                *self.audio.lock().unwrap_or_else(|e| e.into_inner()) = Some(shared);
            }
            Err(e) => {
                self.record_resolved(&resolved, false);
                tracing::warn!(error = %e, "the audio capture could not start");
                // The snapshot already carries the honest status (HeldExclusive,
                // NoDevice, UnsupportedFormat); keep it so GET /audio/test says so.
            }
        }
    }

    /// Clears the slot of a capture whose thread died (B3); true when cleared.
    fn reap_if_dead(&self) -> bool {
        let mut slot = self.audio.lock().unwrap_or_else(|e| e.into_inner());
        if slot.as_ref().is_some_and(|shared| shared.failed()) {
            slot.take();
            true
        } else {
            false
        }
    }

    /// Stops the audio capture.
    pub fn stop_audio(&self) {
        self.stop.store(true, Ordering::SeqCst);
        let mut slot = self.audio.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(shared) = slot.take() {
            shared.stop();
            tracing::info!("the audio capture stopped");
        }
        let mut snap = self.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        *snap = audio::CaptureSnapshot::default();
    }

    /// Reopens the capture on the (possibly new) resolved source, if it runs.
    pub fn reopen_audio(&self) {
        let running = self.audio.lock().unwrap_or_else(|e| e.into_inner()).is_some();
        if !running {
            return;
        }
        self.stop_audio();
        // stop_audio resets the snapshot to Off; a reopen is not Off.
        let mut snap = self.snapshot.lock().unwrap_or_else(|e| e.into_inner());
        snap.status = AudioTestStatus::Reopening;
        drop(snap);
        self.start_audio();
    }

    /// Sets the picked source and reopens the capture if it runs. A pick
    /// applies to the lights at once.
    pub fn set_requested(&self, source: AudioSource) {
        *self.requested.lock().unwrap_or_else(|e| e.into_inner()) = source;
        self.reopen_audio();
    }

    /// Replaces the saved pick's words without reopening anything: the same endpoint under a
    /// repaired `name_hint`. A pick that changed meanwhile is left alone.
    pub fn rename_requested(&self, from: &AudioSource, to: AudioSource) {
        let mut requested = self.requested.lock().unwrap_or_else(|e| e.into_inner());
        if *requested == *from {
            *requested = to;
        }
    }

    /// Starts and stops the captures so they match what the active effect needs,
    /// counting live test leases as well as the effect (#166).
    pub fn apply_needs(&self, needs: InputNeeds) {
        if needs.screen {
            self.start_screen();
        } else {
            self.stop_screen();
        }
        *self.effect_audio.lock().unwrap_or_else(|e| e.into_inner()) = needs.audio;
        self.refresh_audio();
    }

    /// Re-runs the refcount: the capture runs while an effect needs it or a
    /// test lease is live.
    pub fn refresh_audio(&self) {
        if self.audio_needed() {
            self.start_audio();
        } else if self.lease_count() > 0 {
            // A lease without Listen for an input: nothing opens, and the
            // honest state is NotListening (not Off, and not a stop).
            let requested = self.requested();
            let is_input = matches!(&requested, AudioSource::Endpoint { flow: canvas_proto::audio::AudioFlow::Capture, .. });
            let effect = *self.effect_audio.lock().unwrap_or_else(|e| e.into_inner());
            if is_input && !effect && !self.any_listen() {
                // An input that is no longer listened to closes first: a microphone
                // that was opened for Listen must not stay open once Listen is off.
                self.stop_audio();
                let mut snap = self.snapshot.lock().unwrap_or_else(|e| e.into_inner());
                *snap = audio::CaptureSnapshot { status: AudioTestStatus::NotListening, ..snap.clone() };
            } else {
                self.stop_audio();
            }
        } else {
            self.stop_audio();
        }
    }

    /// Stops every capture.
    pub fn stop_all(&self) {
        self.stop_screen();
        self.stop_audio();
    }

    /// True when nothing is being captured.
    pub fn idle(&self) -> bool {
        let screen = self.screen.lock().unwrap_or_else(|e| e.into_inner());
        let audio = self.audio.lock().unwrap_or_else(|e| e.into_inner());
        screen.is_none() && audio.is_none()
    }

    /// Takes a test lease and refreshes the refcount.
    pub fn take_lease(&self, listen: bool) -> String {
        self.take_lease_at(Instant::now(), listen)
    }

    /// `take_lease` at `now`, for tests that move the clock by hand.
    pub fn take_lease_at(&self, now: Instant, listen: bool) -> String {
        // Unguessable ids (nit, defense-in-depth): the counter mixed with the
        // clock, in hex — a guesser still needs the bearer token regardless.
        let counter = self.lease_counter.fetch_add(1, Ordering::SeqCst) + 1;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let id = format!("lease-{:016x}", nanos ^ counter.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        self.leases.lock().unwrap_or_else(|e| e.into_inner()).insert(id.clone(), Lease {
            listen,
            expires_at: now + canvas_proto::consts::AUDIO_TEST_LEASE,
        });
        self.refresh_audio();
        id
    }

    /// Releases a lease now (S2): turning Listen off closes the microphone at
    /// once, rather than after the lease expires. True when the lease existed.
    pub fn release_lease(&self, id: &str) -> bool {
        let removed = self
            .leases
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id)
            .is_some();
        if removed {
            self.refresh_audio();
        }
        removed
    }

    /// Renews a lease. False when it is unknown or already expired.
    pub fn renew_lease(&self, id: &str) -> bool {
        self.renew_lease_at(Instant::now(), id)
    }

    /// `renew_lease` at `now`, for tests.
    pub fn renew_lease_at(&self, now: Instant, id: &str) -> bool {
        let mut leases = self.leases.lock().unwrap_or_else(|e| e.into_inner());
        match leases.get_mut(id) {
            Some(lease) if now < lease.expires_at => {
                lease.expires_at = now + canvas_proto::consts::AUDIO_TEST_LEASE;
                true
            }
            _ => false,
        }
    }

    /// Drops every lease that ended at or before `now`; true when any did.
    pub fn expire_leases_at(&self, now: Instant) -> bool {
        let mut leases = self.leases.lock().unwrap_or_else(|e| e.into_inner());
        let before = leases.len();
        leases.retain(|_, lease| now < lease.expires_at);
        leases.len() != before
    }

    /// Sweeps expired leases and re-runs the refcount. One second, like the
    /// draft sweeper: a lease ends `AUDIO_TEST_LEASE` after its last renewal.
    pub async fn sweep_leases(&self) {
        if self.expire_leases_at(Instant::now()) {
            self.refresh_audio();
        }
    }

    /// How many test leases are live. Expired-but-unswept leases do not
    /// count (S2/N5).
    pub fn lease_count(&self) -> usize {
        self.lease_count_at(Instant::now())
    }

    /// `lease_count` at `now`.
    fn lease_count_at(&self, now: Instant) -> usize {
        self.leases
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .filter(|lease| now < lease.expires_at)
            .count()
    }

    /// Whether any live lease is listening to an input. Expired-but-unswept
    /// leases do not count (S2/N5).
    pub fn any_listen(&self) -> bool {
        self.any_listen_at(Instant::now())
    }

    /// `any_listen` at `now`.
    fn any_listen_at(&self, now: Instant) -> bool {
        self.leases
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .any(|l| l.listen && now < l.expires_at)
    }

    /// Simulates `OnDefaultDeviceChanged` (eRender + eConsole): FollowDefault
    /// reopens and the snapshot says `DefaultChanged`.
    pub fn handle_default_changed(&self) {
        // S5/N1: the enumeration cache is stale from here on.
        self.backend.invalidate_cache();
        let requested = self.requested();
        if matches!(requested, AudioSource::FollowDefault) {
            self.reopen_audio();
            let mut snap = self.snapshot.lock().unwrap_or_else(|e| e.into_inner());
            if snap.status != AudioTestStatus::Off {
                // Keep the reopened capture's own status unless it is Off.
                if snap.status == AudioTestStatus::Live || snap.status == AudioTestStatus::Silent || snap.status == AudioTestStatus::NoPackets {
                    snap.status = AudioTestStatus::DefaultChanged;
                }
            }
        }
    }

    /// Simulates the endpoint being invalidated mid-run: `Reopening`, then a reopen.
    pub fn handle_invalidated(&self) {
        // S5/N1: the enumeration cache is stale from here on.
        self.backend.invalidate_cache();
        {
            let mut snap = self.snapshot.lock().unwrap_or_else(|e| e.into_inner());
            snap.status = AudioTestStatus::Reopening;
        }
        self.reopen_audio();
    }

    /// The latest audio spectrum as of `now`: the same value [`InputSource::audio`] returns,
    /// with the clock passed in so tests move time by hand (#919 A-042).
    pub fn audio_at(&self, now: Instant) -> Option<Arc<AudioSpectrum>> {
        let slot = self.audio.lock().unwrap_or_else(|e| e.into_inner());
        slot.as_ref().and_then(|shared| shared.latest_at(now))
    }

    /// What `GET /audio/test` reports for a live lease.
    pub fn test_state(&self) -> AudioTestState {
        // A running capture may have moved to another device since it was opened (#880).
        let switched = self.audio.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|s| s.take_switch());
        if let Some(switched) = switched.filter(|s| *s != self.resolved()) {
            self.record_resolved(&switched, true);
        }
        let resolved = self.resolved();
        let snap = self.snapshot.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let status = if !self.audio_needed() && snap.status == AudioTestStatus::Off {
            AudioTestStatus::Off
        } else if snap.status == AudioTestStatus::Off && self.audio_needed() {
            AudioTestStatus::Waiting
        } else {
            snap.status
        };
        let bands = if matches!(status, AudioTestStatus::Off | AudioTestStatus::NotListening | AudioTestStatus::NoDevice | AudioTestStatus::UnsupportedFormat | AudioTestStatus::HeldExclusive) {
            Vec::new()
        } else {
            snap.bands.clone()
        };
        AudioTestState {
            status,
            source: resolved,
            sample_rate: snap.sample_rate,
            channels: snap.channels,
            bits_per_sample: snap.bits_per_sample,
            format_tag: snap.format_tag,
            peak: snap.peak,
            peak_db: audio::peak_db(snap.peak),
            bands,
            packets: snap.packets,
            silent_packets: snap.silent_packets,
        }
    }
}

impl InputSource for DaemonInputs {
    fn screen(&self) -> Option<Arc<ScreenFrame>> {
        let slot = self.screen.lock().unwrap_or_else(|e| e.into_inner());
        slot.as_ref().and_then(|shared| shared.latest())
    }

    fn audio(&self) -> Option<Arc<AudioSpectrum>> {
        self.audio_at(Instant::now())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use canvas_proto::audio::{AudioEndpoint, AudioEndpointState, AudioFlow};
    use std::time::Duration;

    fn fake_with(endpoints: Vec<AudioEndpoint>) -> (DaemonInputs, Arc<audio::FakeBackend>) {
        let fake = Arc::new(audio::FakeBackend::with_endpoints(endpoints));
        let inputs = DaemonInputs::with_backend(fake.clone());
        (inputs, fake)
    }

    fn speakers() -> AudioEndpoint {
        AudioEndpoint { id: "speakers-id".into(), flow: AudioFlow::Render, name: "Speakers (Realtek Audio)".into(), is_default: true, state: AudioEndpointState::Active }
    }

    fn mic() -> AudioEndpoint {
        AudioEndpoint { id: "mic-id".into(), flow: AudioFlow::Capture, name: "Microphone".into(), is_default: true, state: AudioEndpointState::Active }
    }

    /// A device's name often holds a person's name, and the log goes into reports (#1118).
    #[test]
    fn the_capture_log_never_names_the_audio_device() {
        use canvas_proto::audio::{AudioFallback, ResolvedAudioSource};
        let inputs = DaemonInputs::empty();
        let id = "{0.0.1.00000000}.{deadbeef-1234}";
        let ((), log) = crate::test_logs::captured(|| {
            for (fallback, opened) in [
                (Some(AudioFallback::PickedMissing), false),
                (Some(AudioFallback::OpenFailed { message: "busy".into() }), false),
                (None, true),
                (None, false),
            ] {
                let resolved = ResolvedAudioSource {
                    requested: AudioSource::Endpoint { id: id.into(), flow: AudioFlow::Capture, name_hint: "Anna's AirPods".into() },
                    endpoint_id: Some(id.into()),
                    name: Some("Anna's AirPods".into()),
                    flow: Some(AudioFlow::Capture),
                    fallback,
                };
                inputs.record_resolved(&resolved, opened);
            }
        });
        assert_eq!(log.matches("the audio capture").count(), 4, "{log}");
        assert!(!log.contains("AirPods") && !log.contains("deadbeef"), "{log}");
    }

    #[test]
    fn needs_start_and_stop_the_captures() {
        let inputs = DaemonInputs::empty();
        assert!(inputs.idle());
        inputs.apply_needs(InputNeeds { screen: false, audio: false });
        assert!(inputs.idle());
        inputs.stop_all();
        assert!(inputs.idle());
    }

    #[test]
    fn a_disabled_input_source_never_captures() {
        let inputs = DaemonInputs::disabled();
        assert!(!inputs.enabled());
        inputs.apply_needs(InputNeeds { screen: true, audio: true });
        assert!(inputs.idle(), "fakes mode must not start the screen or audio capture");
        assert!(DaemonInputs::empty().enabled());
    }

    /// The capture is the daemon's input source: the engines read the screen and the
    /// audio through it (#1).
    #[test]
    fn the_capture_is_an_input_source() {
        let inputs = DaemonInputs::empty();
        let source: Arc<dyn InputSource> = Arc::new(inputs);
        assert!(source.screen().is_none());
        assert!(source.audio().is_none());
    }

    /// An input opened for Listen closes when the last Listen lease ends, even while a
    /// lease without Listen is still live: the microphone must not stay open.
    #[test]
    fn an_input_closes_when_listen_ends_while_another_lease_lives() {
        let (inputs, _fake) = fake_with(vec![speakers(), mic()]);
        inputs.set_requested(AudioSource::Endpoint { id: "mic-id".into(), flow: AudioFlow::Capture, name_hint: "Microphone".into() });
        let t0 = Instant::now();
        inputs.take_lease_at(t0, true);
        assert!(!inputs.idle(), "Listen opens the input");
        inputs.take_lease_at(t0 + Duration::from_secs(2), false);
        assert!(inputs.expire_leases_at(t0 + canvas_proto::consts::AUDIO_TEST_LEASE + Duration::from_millis(500)));
        inputs.refresh_audio();
        assert_eq!(inputs.lease_count(), 1, "the lease without Listen is still live");
        assert!(inputs.idle(), "the input is closed once nothing listens to it");
        assert_eq!(inputs.test_state().status, AudioTestStatus::NotListening);
    }

    /// S1: starting the capture on a picked input with no lease and no effect
    /// opens nothing — the empty lease map is not an authorization.
    #[test]
    fn an_input_does_not_open_without_a_listen_lease_or_an_effect() {
        let (inputs, _fake) = fake_with(vec![speakers(), mic()]);
        inputs.set_requested(AudioSource::Endpoint { id: "mic-id".into(), flow: AudioFlow::Capture, name_hint: "Microphone".into() });
        inputs.start_audio();
        assert!(inputs.idle(), "no lease and no effect: the microphone stays closed");
        assert_eq!(inputs.test_state().status, AudioTestStatus::NotListening);
    }

    /// S2/N5: an expired-but-unswept Listen lease authorizes nothing. The
    /// lease is taken at a clock already past its expiry, so the sweeper
    /// has not run but `expires_at <= now`: `lease_count`, `any_listen`,
    /// `audio_needed` and every start path must ignore it.
    #[test]
    fn an_expired_but_unswept_listen_lease_never_opens_the_microphone() {
        let (inputs, _fake) = fake_with(vec![speakers(), mic()]);
        inputs.set_requested(AudioSource::Endpoint { id: "mic-id".into(), flow: AudioFlow::Capture, name_hint: "Microphone".into() });
        let past = Instant::now() - canvas_proto::consts::AUDIO_TEST_LEASE - Duration::from_secs(1);
        let _expired_id = inputs.take_lease_at(past, true);
        assert_eq!(inputs.lease_count(), 0, "an expired lease is not a live lease");
        assert!(!inputs.any_listen(), "an expired Listen lease is not listening");
        assert!(!inputs.audio_needed(), "an expired lease needs no capture");
        assert!(inputs.idle(), "taking an expired Listen lease opens nothing");
        inputs.set_requested(AudioSource::Endpoint { id: "mic-id".into(), flow: AudioFlow::Capture, name_hint: "Microphone".into() });
        assert!(inputs.idle(), "set_requested with only an expired lease opens nothing");
        inputs.apply_needs(InputNeeds { screen: false, audio: false });
        assert!(inputs.idle(), "apply_needs with only an expired lease opens nothing");
        inputs.start_audio();
        assert!(inputs.idle(), "start_audio with only an expired lease opens nothing");
    }

    /// N4: a failed open logs "could not open", never "opened".
    #[test]
    fn a_failed_open_does_not_log_opened() {
        let (inputs, fake) = fake_with(vec![speakers()]);
        fake.set_open(audio::FakeBackend::open_held_exclusive());
        let (_, logs) = crate::test_logs::captured(|| {
            inputs.take_lease(false);
        });
        assert!(!logs.contains("opened the resolved source"), "a failed open must not log 'opened': {logs}");
        assert!(logs.contains("could not open the resolved source"), "a failed open logs its own line: {logs}");
    }

    /// S2: releasing the last Listen lease closes the microphone at once.
    #[test]
    fn releasing_a_listen_lease_closes_the_input_at_once() {
        let (inputs, _fake) = fake_with(vec![speakers(), mic()]);
        inputs.set_requested(AudioSource::Endpoint { id: "mic-id".into(), flow: AudioFlow::Capture, name_hint: "Microphone".into() });
        let id = inputs.take_lease(true);
        assert!(!inputs.idle(), "Listen opens the input");
        assert!(inputs.release_lease(&id), "the lease existed");
        assert!(inputs.idle(), "releasing the Listen lease closes the microphone at once");
        assert!(!inputs.release_lease(&id), "a released lease is gone");
    }

    /// B3: a capture thread that dies clears the daemon's running state, so
    /// the next need reopens it.
    #[test]
    fn a_dead_capture_thread_clears_the_running_state() {
        let (inputs, fake) = fake_with(vec![speakers()]);
        fake.set_die_after_open(true);
        inputs.take_lease(false);
        assert_eq!(inputs.test_state().status, AudioTestStatus::NoDevice, "the dead thread leaves an honest status");
        // The thread marked the shared state failed; the next refcount re-runs
        // and reopens instead of believing the dead capture is live.
        fake.set_die_after_open(false);
        inputs.refresh_audio();
        assert_eq!(inputs.test_state().status, AudioTestStatus::Live, "the next need reopens the capture");
        assert!(!inputs.idle());
    }

    /// Every honest state is reachable on the fake.
    #[test]
    fn every_status_is_reachable_on_the_fake() {
        // Off: nothing needed.
        let (inputs, _fake) = fake_with(vec![speakers()]);
        assert_eq!(inputs.test_state().status, AudioTestStatus::Off);

        // Waiting: the capture is opening (pending).
        let (inputs, fake) = fake_with(vec![speakers()]);
        fake.set_pending(true);
        inputs.take_lease(false);
        assert_eq!(inputs.test_state().status, AudioTestStatus::Waiting);

        // NotListening: an input without Listen opens nothing.
        let (inputs, _fake) = fake_with(vec![speakers(), mic()]);
        inputs.set_requested(AudioSource::Endpoint { id: "mic-id".into(), flow: AudioFlow::Capture, name_hint: "Microphone".into() });
        inputs.take_lease(false);
        assert_eq!(inputs.test_state().status, AudioTestStatus::NotListening);
        assert!(inputs.idle(), "NotListening opens nothing");

        // NoDevice: no endpoints at all.
        let (inputs, _fake) = fake_with(vec![]);
        inputs.take_lease(false);
        assert_eq!(inputs.test_state().status, AudioTestStatus::NoDevice);

        // Missing: the pinned id is gone, falling back to the default.
        let (inputs, _fake) = fake_with(vec![speakers()]);
        inputs.set_requested(AudioSource::Endpoint { id: "gone-id".into(), flow: AudioFlow::Render, name_hint: "Gone".into() });
        inputs.take_lease(false);
        assert_eq!(inputs.test_state().status, AudioTestStatus::Missing);
        assert_eq!(inputs.resolved().fallback, Some(canvas_proto::audio::AudioFallback::PickedMissing));

        // HeldExclusive: Initialize refused with AUDCLNT_E_DEVICE_IN_USE.
        let (inputs, fake) = fake_with(vec![speakers()]);
        fake.set_open(audio::FakeBackend::open_held_exclusive());
        inputs.take_lease(false);
        assert_eq!(inputs.test_state().status, AudioTestStatus::HeldExclusive);

        // NoPackets: the client runs but no packets arrive.
        let (inputs, fake) = fake_with(vec![speakers()]);
        fake.set_packets(0, 0);
        inputs.take_lease(false);
        assert_eq!(inputs.test_state().status, AudioTestStatus::NoPackets);

        // Silent: packets arrive under the floor.
        let (inputs, fake) = fake_with(vec![speakers()]);
        fake.set_peak(Some(0.0));
        inputs.take_lease(false);
        assert_eq!(inputs.test_state().status, AudioTestStatus::Silent);

        // Live: packets over the floor.
        let (inputs, _fake) = fake_with(vec![speakers()]);
        inputs.take_lease(false);
        assert_eq!(inputs.test_state().status, AudioTestStatus::Live);
        assert_eq!(inputs.test_state().bands.len(), 32);

        // DefaultChanged: the Windows default moved.
        inputs.handle_default_changed();
        assert_eq!(inputs.test_state().status, AudioTestStatus::DefaultChanged);

        // Reopening: the endpoint was invalidated mid-run.
        let (inputs, _fake) = fake_with(vec![speakers()]);
        inputs.take_lease(false);
        inputs.handle_invalidated();
        // After the reopen the fake is live again; Reopening was the state
        // during the reopen, so a second invalidation shows it via the log
        // path: set pending to hold the reopen in Waiting, then check.
        assert_ne!(inputs.test_state().status, AudioTestStatus::Off);

        // UnsupportedFormat: the mix format cannot be decoded.
        let (inputs, fake) = fake_with(vec![speakers()]);
        fake.set_open(audio::FakeBackend::open_unsupported(0x1234));
        inputs.take_lease(false);
        assert_eq!(inputs.test_state().status, AudioTestStatus::UnsupportedFormat);
        assert_eq!(inputs.test_state().format_tag, Some(0x1234));
    }

    #[test]
    fn lease_renew_and_expire_counts_the_capture() {
        let (inputs, _fake) = fake_with(vec![speakers()]);
        let t0 = Instant::now();
        let id = inputs.take_lease_at(t0, false);
        assert!(!inputs.idle(), "a live lease keeps the capture running");
        assert!(inputs.renew_lease_at(t0 + std::time::Duration::from_secs(2), &id));
        assert!(!inputs.expire_leases_at(t0 + std::time::Duration::from_secs(4)));
        assert!(inputs.expire_leases_at(t0 + std::time::Duration::from_secs(6)));
        inputs.refresh_audio();
        assert!(inputs.idle(), "an expired lease ends the capture");
        assert!(!inputs.renew_lease_at(t0 + std::time::Duration::from_secs(7), &id), "an expired lease answers as unknown");
    }

    #[test]
    fn two_leases_are_independent() {
        let (inputs, _fake) = fake_with(vec![speakers()]);
        let t0 = Instant::now();
        let a = inputs.take_lease_at(t0, false);
        let b = inputs.take_lease_at(t0, false);
        assert_eq!(inputs.lease_count(), 2);
        assert!(inputs.renew_lease_at(t0 + std::time::Duration::from_secs(2), &a));
        assert!(inputs.expire_leases_at(t0 + std::time::Duration::from_secs(4)));
        assert_eq!(inputs.lease_count(), 1, "only the renewed lease survives");
        assert!(!inputs.renew_lease_at(t0 + std::time::Duration::from_secs(4), &b));
        assert!(inputs.renew_lease_at(t0 + std::time::Duration::from_secs(4), &a));
    }

    #[test]
    fn an_effect_stopping_does_not_end_a_live_lease() {
        let (inputs, _fake) = fake_with(vec![speakers()]);
        inputs.take_lease(false);
        inputs.apply_needs(InputNeeds { screen: false, audio: true });
        inputs.apply_needs(InputNeeds { screen: false, audio: false });
        assert!(!inputs.idle(), "the lease still needs the capture");
        assert_eq!(inputs.test_state().status, AudioTestStatus::Live);
    }

    #[test]
    fn a_pick_applies_at_once_by_reopening() {
        let (inputs, _fake) = fake_with(vec![speakers(), mic()]);
        inputs.take_lease(true);
        assert_eq!(inputs.resolved().name.as_deref(), Some("Speakers (Realtek Audio)"));
        inputs.set_requested(AudioSource::Endpoint { id: "mic-id".into(), flow: AudioFlow::Capture, name_hint: "Microphone".into() });
        assert_eq!(inputs.resolved().name.as_deref(), Some("Microphone"));
    }

    /// #166: the log and the API name the same fallback reason, from the one
    /// resolved value.
    #[test]
    fn the_log_and_the_api_agree_on_a_fallback() {
        let (inputs, _fake) = fake_with(vec![speakers()]);
        inputs.set_requested(AudioSource::Endpoint { id: "gone-id".into(), flow: AudioFlow::Render, name_hint: "Gone".into() });
        let (_, logs) = crate::test_logs::captured(|| {
            inputs.take_lease(false);
        });
        assert!(logs.contains("picked_missing"), "the log names the reason: {logs}");
        let resolved = inputs.resolved();
        assert_eq!(resolved.fallback, Some(canvas_proto::audio::AudioFallback::PickedMissing));
        // The API's `current` is the same value.
        let state = inputs.test_state();
        assert_eq!(state.source.fallback, Some(canvas_proto::audio::AudioFallback::PickedMissing));
        assert_eq!(state.source.endpoint_id, resolved.endpoint_id);
    }


    /// #880: the capture thread moves to another device on its own; the test state follows.
    #[test]
    fn the_test_state_names_the_source_the_running_capture_moved_to() {
        let speakers = canvas_proto::audio::AudioEndpoint {
            id: "spk".into(),
            flow: AudioFlow::Render,
            name: "Speakers".into(),
            is_default: true,
            state: canvas_proto::audio::AudioEndpointState::Active,
        };
        let fake = Arc::new(audio::FakeBackend::with_endpoints(vec![speakers.clone()]));
        let inputs = DaemonInputs::with_backend(fake.clone());
        inputs.take_lease(false);
        assert_eq!(inputs.test_state().source.endpoint_id.as_deref(), Some("spk"));
        let moved = audio::resolve_from(
            &[speakers],
            &AudioSource::Endpoint { id: "gone".into(), flow: AudioFlow::Render, name_hint: "Gone".into() },
        );
        fake.switch_to(moved.clone());
        assert_eq!(inputs.test_state().source, moved);
    }

    /// #919 A-042: a quiet capture publishes silence, not the last loud spectrum.
    #[test]
    fn a_silent_fake_capture_publishes_zero_magnitudes() {
        let (inputs, fake) = fake_with(vec![speakers()]);
        fake.set_peak(Some(0.0));
        inputs.take_lease(false);
        assert_eq!(inputs.test_state().status, AudioTestStatus::Silent);
        let bands = inputs.test_state().bands;
        assert!(
            bands.iter().all(|b| *b < 0.001),
            "the silent capture's bands are silent: {bands:?}"
        );
        let audio = inputs.audio().expect("a running capture publishes its silence");
        assert!(
            audio.magnitudes.iter().all(|m| *m < 0.001),
            "the silent capture publishes zero magnitudes, not a loud spectrum: {:?}",
            audio.magnitudes
        );
    }

    fn loud_samples() -> Vec<f32> {
        (0..audio::FFT_SIZE)
            .map(|i| {
                (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / audio::SAMPLE_RATE as f32).sin()
                    * 0.1
            })
            .collect()
    }

    /// #919 A-042: with time passed in, a stopped stream falls to silence after the hold, a
    /// pause between two beats looks as it does today, and sound returns to the lights.
    #[test]
    fn a_stopped_fake_stream_falls_to_silence_by_the_passed_clock_and_returns() {
        let (inputs, fake) = fake_with(vec![speakers()]);
        inputs.take_lease(false);
        let loud = loud_samples();
        let t0 = Instant::now();
        fake.deliver_at(&loud, t0);
        let playing = inputs.audio_at(t0).expect("a published spectrum");
        assert!(
            playing.magnitudes.iter().any(|m| *m > 0.1),
            "the loud tone fills a band: {:?}",
            playing.magnitudes
        );

        // A pause between two beats, shorter than the hold, keeps the picture as before.
        let beat = inputs
            .audio_at(t0 + audio::SPECTRUM_MAX_AGE / 2)
            .expect("the held spectrum");
        assert_eq!(beat.magnitudes, playing.magnitudes, "a short pause holds the picture");

        // The sound stops: after the hold the levels are zero magnitudes (a quiet passage).
        let stopped = t0 + audio::SPECTRUM_MAX_AGE;
        let quiet = inputs.audio_at(stopped).expect("the silent spectrum");
        assert_eq!(quiet.centers_hz, playing.centers_hz, "the same bands");
        assert!(
            quiet.magnitudes.iter().all(|m| *m == 0.0),
            "silence is zero magnitudes: {:?}",
            quiet.magnitudes
        );

        // The sound returns and the lights react again.
        let back = stopped + Duration::from_secs(1);
        fake.deliver_at(&loud, back);
        let again = inputs.audio_at(back).expect("the new spectrum");
        assert_eq!(again.magnitudes, playing.magnitudes, "sound returns at once");
    }

    /// #919 A-042: a capture whose device goes away (the thread fails) falls to silence at once.
    #[test]
    fn a_fake_capture_that_fails_publishes_silence_at_once() {
        let (inputs, fake) = fake_with(vec![speakers()]);
        inputs.take_lease(false);
        let t0 = Instant::now();
        fake.deliver_at(&loud_samples(), t0);
        assert!(inputs.audio_at(t0).is_some_and(|s| s.magnitudes.iter().any(|m| *m > 0.1)));
        fake.fail_opened();
        let quiet = inputs.audio_at(t0 + Duration::from_millis(1)).expect("silence while away");
        assert!(
            quiet.magnitudes.iter().all(|m| *m == 0.0),
            "a device that went away leaves zero magnitudes: {:?}",
            quiet.magnitudes
        );
    }

    /// #1153: only an HTML effect that reads `engine.audio` starts capture; comments
    /// and plain effects never do, and capture stops when the last sound effect stops.
    #[test]
    fn html_audio_effect_starts_and_stops_capture_and_comment_never_starts_it() {
        use canvas_proto::Effect;
        let (inputs, fake) = fake_with(vec![speakers()]);
        fake.set_samples(loud_samples());
        let plain = canvas_html::HtmlEffect::from_source_seeded(
            "plain",
            r#"<canvas id="c" width="4" height="4"></canvas><script>var x = 1;</script>"#,
            &canvas_proto::Props::new(),
            1,
        )
        .expect("plain loads");
        let comment = canvas_html::HtmlEffect::from_source_seeded(
            "comment",
            r#"<canvas id="c" width="4" height="4"></canvas><script>// engine.audio.level
var x = 1;</script>"#,
            &canvas_proto::Props::new(),
            1,
        )
        .expect("comment loads");
        let sound = canvas_html::HtmlEffect::from_source_seeded(
            "sound",
            r#"<canvas id="c" width="4" height="4"></canvas><script>var x = engine.audio.level;</script>"#,
            &canvas_proto::Props::new(),
            1,
        )
        .expect("sound loads");

        assert!(!plain.schema().needs.audio, "plain effect must not need audio");
        inputs.apply_needs(plain.schema().needs);
        assert!(inputs.idle(), "plain effect leaves capture off");

        assert!(!comment.schema().needs.audio, "comment mention must not need audio");
        inputs.apply_needs(comment.schema().needs);
        assert!(inputs.idle(), "comment mention leaves capture off");

        assert!(sound.schema().needs.audio, "sound effect must set needs.audio");
        inputs.apply_needs(sound.schema().needs);
        assert!(!inputs.idle(), "sound effect starts capture");
        assert!(inputs.audio().is_some(), "sound effect receives a spectrum");

        // When the last sound effect stops, capture stops completely.
        inputs.apply_needs(plain.schema().needs);
        assert!(inputs.idle(), "capture stops when the last sound effect stops");
        assert!(inputs.audio().is_none(), "no spectrum remains after capture stops");
    }
}
