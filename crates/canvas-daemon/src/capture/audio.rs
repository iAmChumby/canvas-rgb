//! Audio Spectrum input: WASAPI loopback on the default render endpoint, an FFT, and
//! ~32 log-spaced bands between 30 Hz and 16 kHz.
//!
//! The band mapping is pure and unit-tested: a synthetic 1 kHz sine must make the band
//! whose centre is nearest 1 kHz the largest.

use canvas_proto::traits::AudioSpectrum;
use rustfft::num_complex::Complex;
use rustfft::FftPlanner;
use std::sync::Arc;

/// The lowest band centre.
pub const BAND_MIN_HZ: f32 = 30.0;
/// The highest band centre.
pub const BAND_MAX_HZ: f32 = 16_000.0;
/// How many bands the spectrum has.
pub const BAND_COUNT: usize = 32;
/// The capture sample rate. 48 kHz is what every render endpoint uses.
pub const SAMPLE_RATE: u32 = 48_000;
/// The FFT size. 2048 bins at 48 kHz gives ~23 Hz per bin.
pub const FFT_SIZE: usize = 2048;
/// The dB floor a band level is mapped from. Spectrum visualisers work on a
/// logarithmic (dB) scale with a floor around -60 dBFS so that typical music
/// at about -20 dBFS lands at two thirds of the bar instead of a tenth.
pub const DB_FLOOR: f32 = -60.0;
/// The dB ceiling a band level is mapped to: full scale.
pub const DB_CEILING: f32 = 0.0;
/// Bytes of WAVEFORMATEXTENSIBLE beyond WAVEFORMATEX (40 - 18). The mix
/// format's `cbSize` counts these bytes, so an extensible mix reports 22,
/// not the 40 bytes of the whole struct.
pub const EXTENSIBLE_EXTRA_BYTES: u16 = 22;

/// Whether a mix format with this `cbSize` carries the extensible extension.
pub fn extensible_has_extension(cb_size: u16) -> bool {
    cb_size >= EXTENSIBLE_EXTRA_BYTES
}

/// Maps a linear band magnitude (1.0 is full scale) onto 0..1 on a dB scale
/// between [`DB_FLOOR`] and [`DB_CEILING`]: -20 dBFS is 2/3, -30 dBFS is 1/2,
/// a full-scale sine is 1.0, and silence (or anything at or below the floor)
/// is 0.0. A value that is not a finite positive number (NaN, negative) is 0.0 too, so one bad
/// sample can never publish a NaN that freezes a bar.
pub fn db_mapped(linear: f32) -> f32 {
    if linear.is_nan() || linear <= 0.0 {
        return 0.0;
    }
    if linear.is_infinite() {
        return 1.0;
    }
    let db = 20.0 * linear.log10();
    ((db - DB_FLOOR) / (DB_CEILING - DB_FLOOR)).clamp(0.0, 1.0)
}

/// The band centre frequencies, log-spaced from 30 Hz to 16 kHz.
pub fn band_centers() -> Vec<f32> {
    let mut centers = Vec::with_capacity(BAND_COUNT);
    let log_min = BAND_MIN_HZ.ln();
    let log_max = BAND_MAX_HZ.ln();
    for i in 0..BAND_COUNT {
        let t = i as f32 / (BAND_COUNT - 1) as f32;
        centers.push((log_min + t * (log_max - log_min)).exp());
    }
    centers
}

/// Which band a frequency falls in: the nearest centre.
pub fn nearest_band(centers: &[f32], hz: f32) -> usize {
    let mut best = 0usize;
    let mut best_distance = f32::INFINITY;
    for (i, c) in centers.iter().enumerate() {
        let d = (c - hz).abs();
        if d < best_distance {
            best_distance = d;
            best = i;
        }
    }
    best
}

/// Turns a block of mono samples into band levels in 0..1 on a dB scale.
///
/// `samples` is the most recent FFT window. The window is Hann-windowed to cut the
/// leakage that would otherwise smear a tone across neighbouring bands.
///
/// Each band owns the bins between the midpoints to its neighbours, so a tone lands in
/// exactly one band and that band is the largest. The FFT peak is normalised so a
/// full-scale sine reads 1.0 linear, then mapped through [`db_mapped`]: linear
/// magnitudes are unusable as bar heights because typical music peaks around
/// -20 dBFS (0.1 linear), which would fill only a tenth of the canvas and light
/// just the bottom rows. See #188.
pub fn magnitudes(samples: &[f32], centers: &[f32]) -> Vec<f32> {
    magnitudes_with_rate(samples, centers, SAMPLE_RATE)
}

/// Turns a block of mono samples into band levels, at the mix format's own sample rate.
///
/// The band edges move with the rate: the bin width is `sample_rate / size`, so a
/// 44.1 kHz mix and a 48 kHz mix put the same tone in the same band only when the
/// rate is the one the samples actually came in at.
pub fn magnitudes_with_rate(samples: &[f32], centers: &[f32], sample_rate: u32) -> Vec<f32> {
    if samples.is_empty() || centers.is_empty() {
        return vec![0.0; centers.len()];
    }
    let size = samples.len().next_power_of_two().max(64);

    // Cache the standard 2048-point FFT plan so the 30 Hz publish loop does not
    // rebuild an `FftPlanner` on every call.
    static FFT_PLAN_2048: std::sync::OnceLock<Arc<dyn rustfft::Fft<f32>>> =
        std::sync::OnceLock::new();
    let fft = if size == FFT_SIZE {
        Arc::clone(FFT_PLAN_2048.get_or_init(|| FftPlanner::<f32>::new().plan_fft_forward(FFT_SIZE)))
    } else {
        FftPlanner::<f32>::new().plan_fft_forward(size)
    };
    let mut buffer: Vec<Complex<f32>> = samples
        .iter()
        .take(size)
        .map(|s| Complex::new(*s, 0.0))
        .collect();
    buffer.resize(size, Complex::new(0.0, 0.0));

    // Hann window.
    for (i, c) in buffer.iter_mut().enumerate() {
        let w = 0.5 * (1.0 - (2.0 * std::f32::consts::PI * i as f32 / size as f32).cos());
        c.re *= w;
        c.im *= 0.0;
    }

    fft.process(&mut buffer);

    let bin_hz = sample_rate.max(1) as f32 / size as f32;
    let half = size / 2;
    // A Hann-windowed full-scale sine peaks at `size / 4` in one bin.
    let gain = size as f32 * 0.25;

    // The band edges: the midpoint between two neighbouring centres.
    let mut edges = Vec::with_capacity(centers.len() + 1);
    edges.push(0.0f32);
    for pair in centers.windows(2) {
        edges.push((pair[0] + pair[1]) / 2.0);
    }
    edges.push(f32::INFINITY);

    let mut mags = Vec::with_capacity(centers.len());
    for index in 0..centers.len() {
        let low = edges[index];
        let high = edges[index + 1];
        let mut peak = 0.0f32;
        for (bin, value) in buffer.iter().enumerate().take(half).skip(1) {
            let hz = bin as f32 * bin_hz;
            if hz >= low && hz < high {
                peak = peak.max(value.norm());
            }
        }
        mags.push(db_mapped(peak / gain));
    }
    mags
}

/// Builds a spectrum from raw samples.
pub fn spectrum_from_samples(samples: &[f32]) -> AudioSpectrum {
    let centers = band_centers();
    let magnitudes = magnitudes(samples, &centers);
    AudioSpectrum { centers_hz: centers, magnitudes }
}

/// The endpoint the capture listens to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EndpointInfo {
    /// The endpoint's friendly name, as Windows shows it ("Speakers (Realtek Audio)").
    pub name: String,
    /// The endpoint's id, as Windows names it.
    pub id: String,
}

/// What the samples in the mix are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleFormat {
    /// Integer samples.
    Pcm,
    /// 32-bit float samples.
    Float,
    /// Something else: the format tag names it.
    Other,
}

impl SampleFormat {
    /// The name the log uses.
    pub fn name(&self) -> &'static str {
        match self {
            SampleFormat::Pcm => "PCM",
            SampleFormat::Float => "IEEE float",
            SampleFormat::Other => "unknown",
        }
    }
}

/// The mix format the endpoint gave the client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MixFormat {
    /// Frames a second.
    pub sample_rate: u32,
    /// Channels in the mix.
    pub channels: u16,
    /// Bits a sample occupies in the buffer (the container width).
    pub bits_per_sample: u16,
    /// Valid bits within the container (S6): 24 valid bits in a 32-bit
    /// container for 24-in-32 extensible feeds. Equals `bits_per_sample`
    /// for packed formats.
    pub valid_bits_per_sample: u16,
    /// The format tag (`1` is PCM, `3` is IEEE float, `0xFFFE` is extensible).
    pub format_tag: u16,
    /// What the samples are.
    pub sample_format: SampleFormat,
}

/// The line the daemon logs when it opens the audio endpoint.
///
/// The endpoint's name and its mix format are the two things a reader needs to know
/// which device the audio comes from and how its samples are shaped (#1).
pub fn mix_format_line(endpoint: &EndpointInfo, format: &MixFormat) -> String {
    format!(
        "the audio capture opened {name} ({id}): {rate} Hz, {channels} channels, {bits} bits ({valid} valid), {kind} (format tag {tag})",
        name = endpoint.name,
        id = endpoint.id,
        rate = format.sample_rate,
        channels = format.channels,
        bits = format.bits_per_sample,
        valid = format.valid_bits_per_sample,
        kind = format.sample_format.name(),
        tag = format.format_tag,
    )
}

/// How long the capture may hear nothing before it warns.
pub const SILENCE_WARN_AFTER: std::time::Duration = std::time::Duration::from_secs(10);

/// The warning the daemon logs when the capture heard no packet at all.
pub const NO_PACKET_WARNING: &str = "the audio capture has heard no packets";

/// The warning the daemon logs when the capture heard packets, but only silence.
pub const SILENT_WARNING: &str = "the audio capture has heard only silence";

/// The loudest sample that still counts as silence (-80 dBFS).
pub const SILENCE_FLOOR: f32 = 0.0001;

/// How long the last published spectrum is held when no sound arrives before it falls to
/// silence (#919 A-042). A pause shorter than this between two packets looks as it did
/// before: the last picture stays. Once the sound stops, or the audio device goes quiet or
/// away, the levels fall to zero magnitudes (a quiet passage, so effects that smooth levels
/// decay as they do in a quiet passage) and return when sound does.
pub const SPECTRUM_MAX_AGE: std::time::Duration = std::time::Duration::from_millis(200);

/// The interval between spectrum publications (about 30 a second).
pub const SPECTRUM_PUBLISH_EVERY: std::time::Duration = std::time::Duration::from_millis(33);

/// What the capture has heard, and whether it should warn that it has heard nothing.
///
/// The clock is handed in, so the warning is decided by the samples and not by the wall
/// clock, and a test can move it.
#[derive(Debug, Clone)]
pub struct SilenceWatch {
    /// When the quiet stretch started: the last sound, or the capture's own start.
    quiet_since: std::time::Instant,
    /// How many packets arrived since the quiet stretch started.
    quiet_packets: u64,
    /// When the last warning was logged.
    warned_at: Option<std::time::Instant>,
}

impl SilenceWatch {
    /// A watch for a capture that started at `now`.
    pub fn new(now: std::time::Instant) -> Self {
        Self {
            quiet_since: now,
            quiet_packets: 0,
            warned_at: None,
        }
    }

    /// A packet arrived at `now`; `peak` is the loudest sample in it.
    pub fn packet(&mut self, now: std::time::Instant, peak: f32) {
        if peak > SILENCE_FLOOR {
            // A sound: the quiet stretch starts again here.
            self.quiet_since = now;
            self.quiet_packets = 0;
        } else {
            self.quiet_packets += 1;
        }
    }

    /// The warning to log now, if one is due.
    ///
    /// It is rate limited: one warning per [`SILENCE_WARN_AFTER`], so a capture that
    /// hears nothing says so every ten seconds and not every frame.
    pub fn warning(&mut self, now: std::time::Instant) -> Option<&'static str> {
        let quiet = now.duration_since(self.quiet_since);
        if quiet < SILENCE_WARN_AFTER {
            return None;
        }
        if let Some(at) = self.warned_at {
            if now.duration_since(at) < SILENCE_WARN_AFTER {
                return None;
            }
        }
        let warning = if self.quiet_packets == 0 {
            NO_PACKET_WARNING
        } else {
            SILENT_WARNING
        };
        self.warned_at = Some(now);
        Some(warning)
    }
}

/// The capture's shared state: the latest spectrum and whether the capture runs.
///
/// This lives outside the Windows-only module so the daemon's state can be built on any
/// platform (the tests run there).
#[derive(Clone)]
pub struct Shared {
    inner: Arc<Inner>,
}

/// One spectrum as published: its time on the caller's clock, the spectrum, and the
/// zero-magnitude twin that stands in once it is stale or the capture has failed.
struct Published {
    at: std::time::Instant,
    spectrum: Arc<AudioSpectrum>,
    silent: Arc<AudioSpectrum>,
}

/// The shared state.
pub struct Inner {
    published: std::sync::Mutex<Option<Published>>,
    pub running: std::sync::atomic::AtomicBool,
    /// Whether the capture thread died after `open` returned `Ok` (B3).
    pub failed: std::sync::atomic::AtomicBool,
    /// Whether the first packet of this capture has been logged.
    pub first_packet: std::sync::atomic::AtomicBool,
    /// The source the capture thread opened, until the daemon takes it (#880).
    switched: std::sync::Mutex<Option<canvas_proto::audio::ResolvedAudioSource>>,
}

impl Shared {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                published: std::sync::Mutex::new(None),
                running: std::sync::atomic::AtomicBool::new(false),
                failed: std::sync::atomic::AtomicBool::new(false),
                first_packet: std::sync::atomic::AtomicBool::new(false),
                switched: std::sync::Mutex::new(None),
            }),
        }
    }

    /// Whether the capture is running.
    pub fn running(&self) -> bool {
        self.inner.running.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// The capture thread says which source it opened: it chooses again by itself when a
    /// device goes, comes or stops being the default (#880).
    pub fn publish_switch(&self, resolved: canvas_proto::audio::ResolvedAudioSource) {
        *self.inner.switched.lock().unwrap_or_else(|e| e.into_inner()) = Some(resolved);
    }

    /// The source published since the last call.
    pub fn take_switch(&self) -> Option<canvas_proto::audio::ResolvedAudioSource> {
        self.inner.switched.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    /// Whether the capture thread died after `open` returned `Ok` (B3: the
    /// daemon must not believe a dead capture is running).
    pub fn mark_failed(&self) {
        self.inner.failed.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    /// Whether the capture thread died after `open` returned `Ok`.
    pub fn failed(&self) -> bool {
        self.inner.failed.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn stop(&self) {
        self.inner.running.store(false, std::sync::atomic::Ordering::SeqCst);
        self.inner.failed.store(false, std::sync::atomic::Ordering::SeqCst);
        // The next capture is a new run, so it says again that its first packet arrived.
        self.inner.first_packet.store(false, std::sync::atomic::Ordering::SeqCst);
        if let Ok(mut p) = self.inner.published.lock() {
            *p = None;
        }
    }

    /// Publishes a spectrum at `at`, with its zero-magnitude twin for when it goes stale.
    /// The time is passed in so tests can move it by hand.
    pub fn publish_at(&self, spectrum: Arc<AudioSpectrum>, at: std::time::Instant) {
        let silent = Arc::new(AudioSpectrum {
            centers_hz: spectrum.centers_hz.clone(),
            magnitudes: vec![0.0; spectrum.magnitudes.len()],
        });
        if let Ok(mut p) = self.inner.published.lock() {
            *p = Some(Published { at, spectrum, silent });
        }
    }

    /// Publishes a spectrum now.
    pub fn publish(&self, spectrum: Arc<AudioSpectrum>) {
        self.publish_at(spectrum, std::time::Instant::now());
    }

    /// The latest spectrum as of `now`, if any. Once the published spectrum is older than
    /// [`SPECTRUM_MAX_AGE`], or the capture has failed (the device went away), this is the
    /// zero-magnitude twin: levels fall to silence the way they do in a quiet passage.
    pub fn latest_at(&self, now: std::time::Instant) -> Option<Arc<AudioSpectrum>> {
        let published = self.inner.published.lock().ok()?;
        let p = published.as_ref()?;
        if self.failed()
            || now.saturating_duration_since(p.at) >= SPECTRUM_MAX_AGE
        {
            return Some(Arc::clone(&p.silent));
        }
        Some(Arc::clone(&p.spectrum))
    }

    /// The latest spectrum, if any.
    pub fn latest(&self) -> Option<Arc<AudioSpectrum>> {
        self.latest_at(std::time::Instant::now())
    }
}

impl Default for Shared {
    fn default() -> Self {
        Self::new()
    }
}

/// Builds a spectrum from raw samples, at the mix format's sample rate.
pub fn spectrum_from_samples_at(samples: &[f32], sample_rate: u32) -> AudioSpectrum {
    let centers = band_centers();
    let magnitudes = magnitudes_with_rate(samples, &centers, sample_rate);
    AudioSpectrum { centers_hz: centers, magnitudes }
}

/// `I16` PCM sample to `f32` in -1..=1.
pub fn pcm16_to_f32(sample: i16) -> f32 {
    sample as f32 / 32768.0
}

/// `I24` PCM sample (sign-extended to 32 bits) to `f32` in -1..=1.
pub fn pcm24_to_f32(sample: i32) -> f32 {
    sample as f32 / 8388608.0
}

/// `I32` PCM sample to `f32` in -1..=1.
pub fn pcm32_to_f32(sample: i32) -> f32 {
    sample as f32 / 2147483648.0
}

/// Decodes one interleaved block of integer-PCM bytes into mono `f32` samples.
///
/// `bits` is the container width (16, 24 or 32) and `valid_bits` the valid bits
/// within it (S6): WASAPI delivers valid bits left-justified in the container,
/// so a 24-in-32 feed is decoded by reading the 32-bit container and shifting
/// back. Anything else is not decoded: the caller reports `UnsupportedFormat`
/// for it. This is the #193 fix: a PCM mix used to be read as float32, so a
/// 16-bit endpoint's samples were garbage.
pub fn decode_pcm_mono(data: &[u8], bits: u16, channels: u16) -> Option<Vec<f32>> {
    decode_pcm_mono_valid(data, bits, bits, channels)
}

/// Decodes one interleaved block of integer-PCM bytes with `valid_bits` valid
/// bits left-justified in a `container_bits`-wide container (S6).
pub fn decode_pcm_mono_valid(
    data: &[u8],
    container_bits: u16,
    valid_bits: u16,
    channels: u16,
) -> Option<Vec<f32>> {
    let channels = channels.max(1) as usize;
    let bytes_per_sample = match container_bits {
        16 => 2,
        24 => 3,
        32 => 4,
        _ => return None,
    };
    if !(8..=32).contains(&valid_bits) || valid_bits > container_bits {
        return None;
    }
    let frame_bytes = bytes_per_sample * channels;
    if frame_bytes == 0 {
        return None;
    }
    let frames = data.len() / frame_bytes;
    let mut mono = Vec::with_capacity(frames);
    for frame in 0..frames {
        let base = frame * frame_bytes;
        let mut sum = 0.0f32;
        for ch in 0..channels {
            let off = base + ch * bytes_per_sample;
            let value = match container_bits {
                16 => pcm16_to_f32(i16::from_le_bytes([data[off], data[off + 1]])),
                24 => {
                    let raw = data[off] as i32 | ((data[off + 1] as i32) << 8) | ((data[off + 2] as i32) << 16);
                    let signed = if raw & 0x0080_0000 != 0 { raw | !0x00FF_FFFF } else { raw };
                    pcm24_to_f32(signed)
                }
                _ => {
                    let raw = i32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]]);
                    if valid_bits < 32 {
                        // Left-justified valid bits: shift the container back
                        // down to the valid width, then scale by that width.
                        let shift = 32 - valid_bits as u32;
                        let adjusted = raw >> shift;
                        adjusted as f32 / (1i64 << (valid_bits - 1)) as f32
                    } else {
                        pcm32_to_f32(raw)
                    }
                }
            };
            sum += value;
        }
        mono.push(sum / channels as f32);
    }
    Some(mono)
}

/// Decodes one interleaved block of bytes by the mix format: the one decode
/// path the capture loop uses (S7), so a test through here guards the wiring.
pub fn decode_bytes_mono(data: &[u8], format: &MixFormat) -> Option<Vec<f32>> {
    match format.sample_format {
        SampleFormat::Float => Some(decode_float_mono(data, format.channels)),
        SampleFormat::Pcm => decode_pcm_mono_valid(
            data,
            format.bits_per_sample,
            format.valid_bits_per_sample,
            format.channels,
        ),
        SampleFormat::Other => None,
    }
}

/// Bytes per sample the endpoint publishes for `format` (the container width).
pub fn container_bytes(format: &MixFormat) -> usize {
    match format.sample_format {
        SampleFormat::Float => 4,
        _ => (format.bits_per_sample as usize).div_ceil(8),
    }
}

/// Decodes one interleaved block of float32 bytes into mono `f32` samples (#166).
pub fn decode_float_mono(data: &[u8], channels: u16) -> Vec<f32> {
    let channels = channels.max(1) as usize;
    let frame_bytes = 4 * channels;
    if frame_bytes == 0 {
        return Vec::new();
    }
    let frames = data.len() / frame_bytes;
    let mut mono = Vec::with_capacity(frames);
    for frame in 0..frames {
        let base = frame * frame_bytes;
        let mut sum = 0.0f32;
        for ch in 0..channels {
            let off = base + ch * 4;
            sum += f32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]]);
        }
        mono.push(sum / channels as f32);
    }
    mono
}

/// The peak in dBFS, floored at `AUDIO_DB_FLOOR`; never NaN (#166).
pub fn peak_db(peak: Option<f32>) -> Option<f32> {
    peak.map(|p| {
        if !p.is_finite() || p <= 0.0 {
            canvas_proto::consts::AUDIO_DB_FLOOR
        } else {
            (20.0 * p.log10()).max(canvas_proto::consts::AUDIO_DB_FLOOR)
        }
    })
}

/// What one capture has heard, as the API reports it. One value, read by both
/// the log line and `GET /audio/test`, so the two cannot disagree (#166).
#[derive(Debug, Clone)]
pub struct CaptureSnapshot {
    pub status: canvas_proto::audio::AudioTestStatus,
    pub sample_rate: Option<u32>,
    pub channels: Option<u16>,
    pub bits_per_sample: Option<u16>,
    pub format_tag: Option<u16>,
    pub peak: Option<f32>,
    pub bands: Vec<f32>,
    pub packets: u64,
    pub silent_packets: u64,
}

impl Default for CaptureSnapshot {
    fn default() -> Self {
        Self {
            status: canvas_proto::audio::AudioTestStatus::Off,
            sample_rate: None,
            channels: None,
            bits_per_sample: None,
            format_tag: None,
            peak: None,
            bands: Vec::new(),
            packets: 0,
            silent_packets: 0,
        }
    }
}

/// Publishes the newest window of `samples` at `now`: an empty slice is silence and publishes
/// zero magnitudes. Updates the shared spectrum and the test snapshot's bands together.
fn publish_spectrum(
    shared: &Shared,
    snapshot: &std::sync::Mutex<CaptureSnapshot>,
    samples: &[f32],
    sample_rate: u32,
    now: std::time::Instant,
) -> Arc<AudioSpectrum> {
    let window: Vec<f32> = if samples.is_empty() {
        Vec::new()
    } else {
        samples.iter().rev().take(FFT_SIZE).rev().copied().collect()
    };
    let spectrum = Arc::new(spectrum_from_samples_at(&window, sample_rate));
    shared.publish_at(Arc::clone(&spectrum), now);
    let mut snap = snapshot.lock().unwrap_or_else(|e| e.into_inner());
    snap.bands = spectrum.magnitudes.clone();
    // No packets come once the last player has stopped, so nothing else would end "live".
    if samples.is_empty() && snap.status == canvas_proto::audio::AudioTestStatus::Live {
        snap.status = canvas_proto::audio::AudioTestStatus::Silent;
        snap.peak = Some(0.0);
    }
    spectrum
}

/// Whether a silence spectrum is due: a publish interval has passed since the last publish and
/// no sound has arrived for [`SPECTRUM_MAX_AGE`]. Both times are passed in, so tests move time
/// by hand and never wait on the clock.
fn silence_publish_due(
    last_publish: std::time::Instant,
    last_sound: std::time::Instant,
    now: std::time::Instant,
) -> bool {
    now.saturating_duration_since(last_publish) >= SPECTRUM_PUBLISH_EVERY
        && now.saturating_duration_since(last_sound) >= SPECTRUM_MAX_AGE
}

/// Why opening the resolved endpoint failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenError {
    /// `AUDCLNT_E_DEVICE_IN_USE`: another app holds the device exclusively.
    /// A 0.0 peak alone never sets this; only an Initialize/Start refusal does.
    HeldExclusive,
    /// There is no endpoint to open at all.
    NoDevice,
    /// The mix format cannot be decoded; the tag names it.
    UnsupportedFormat { tag: u16 },
    /// Any other open failure; the message carries the HRESULT.
    OpenFailed { message: String },
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenError::HeldExclusive => f.write_str("held exclusive by another app"),
            OpenError::NoDevice => f.write_str("no audio device"),
            OpenError::UnsupportedFormat { tag } => f.write_str(&format!("format not supported (tag {tag})")),
            OpenError::OpenFailed { message } => f.write_str(message),
        }
    }
}

/// A device notification, as the capture thread consumes it. Callbacks only
/// post these; they never reopen the capture themselves (#166).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendEvent {
    /// `OnDefaultDeviceChanged` for `eRender` + `eConsole` only.
    DefaultChanged,
    /// `OnDeviceAdded` / `OnDeviceRemoved` / `OnDeviceStateChanged` for the pinned id.
    PinnedDeviceChanged { id: String },
    /// The endpoint was invalidated mid-run.
    DeviceInvalidated { id: String },
}

/// The seam over Windows audio: endpoint enumeration, the peak meter and the
/// notification source. The WASAPI implementation talks to Windows; the fake
/// lets every state be tested without hardware (#166).
pub trait AudioBackend: Send + Sync {
    /// Every active endpoint, enumerated on demand (never on a timer).
    fn enumerate(&self) -> Vec<canvas_proto::audio::AudioEndpoint>;
    /// Resolves the owner's choice to the endpoint the capture will open.
    fn resolve(&self, requested: &canvas_proto::audio::AudioSource) -> canvas_proto::audio::ResolvedAudioSource;
    /// Drops any cached enumeration (S5/N1): the next `resolve` must not
    /// answer from a stale list. No-op for a backend with no cache.
    fn invalidate_cache(&self) {}

    /// A device notification arrived: drop the cached enumeration so the
    /// next resolve re-enumerates (default changes and pinned-device
    /// events, S5/N1).
    fn note_backend_event(&self, event: &BackendEvent) {
        match event {
            BackendEvent::DefaultChanged | BackendEvent::PinnedDeviceChanged { .. }
            | BackendEvent::DeviceInvalidated { .. } => self.invalidate_cache(),
        }
    }

    /// Opens the resolved endpoint and fills `snapshot` with what it delivers.
    fn open(
        &self,
        resolved: &canvas_proto::audio::ResolvedAudioSource,
        shared: &Shared,
        snapshot: &std::sync::Arc<std::sync::Mutex<CaptureSnapshot>>,
        stop: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<(), OpenError>;
    /// The device peak on the opened endpoint (`IAudioMeterInformation`), 0..1.
    /// `None` when there is no meter.
    fn peak(&self, resolved: &canvas_proto::audio::ResolvedAudioSource) -> Option<f32>;
}

/// Resolves the owner's choice to the endpoint the capture will open: one
/// implementation for the fake and for WASAPI (S4), so a pinned endpoint that
/// is enumerated but not `Active` falls back the same way on both.
pub fn resolve_from(
    endpoints: &[canvas_proto::audio::AudioEndpoint],
    requested: &canvas_proto::audio::AudioSource,
) -> canvas_proto::audio::ResolvedAudioSource {
    use canvas_proto::audio::{AudioFallback, AudioFlow, AudioSource, ResolvedAudioSource};
    let default_render = endpoints
        .iter()
        .find(|e| e.flow == AudioFlow::Render && e.is_default && e.state == canvas_proto::audio::AudioEndpointState::Active);
    match requested {
        AudioSource::FollowDefault => match default_render {
            Some(ep) => ResolvedAudioSource { requested: requested.clone(), endpoint_id: Some(ep.id.clone()), name: Some(ep.name.clone()), flow: Some(ep.flow), fallback: None },
            None => ResolvedAudioSource { requested: requested.clone(), endpoint_id: None, name: None, flow: None, fallback: None },
        },
        AudioSource::Endpoint { id, flow, .. } => {
            if let Some(ep) = endpoints.iter().find(|e| &e.id == id && e.state == canvas_proto::audio::AudioEndpointState::Active) {
                ResolvedAudioSource { requested: requested.clone(), endpoint_id: Some(ep.id.clone()), name: Some(ep.name.clone()), flow: Some(ep.flow), fallback: None }
            } else if let Some(ep) = default_render {
                ResolvedAudioSource { requested: requested.clone(), endpoint_id: Some(ep.id.clone()), name: Some(ep.name.clone()), flow: Some(ep.flow), fallback: Some(AudioFallback::PickedMissing) }
            } else {
                ResolvedAudioSource { requested: requested.clone(), endpoint_id: None, name: None, flow: Some(*flow), fallback: Some(AudioFallback::PickedMissing) }
            }
        }
    }
}

/// The words for a saved device whose name was never learned.
pub const UNNAMED_DEVICE: &str = "Saved device";

/// Whether a `name_hint` names nothing: absent, the raw id (#878), or our own placeholder.
fn is_unnamed(id: &str, name_hint: &str) -> bool {
    name_hint.trim().is_empty() || name_hint == id || name_hint == UNNAMED_DEVICE
}

/// Adds the saved device to the picker list when it is not among the active ones, so the pick
/// stays visible as not connected (#880). Only the saved one: other unplugged devices are not
/// listed.
pub fn list_saved_missing(
    endpoints: &mut Vec<canvas_proto::audio::AudioEndpoint>,
    requested: &canvas_proto::audio::AudioSource,
) {
    use canvas_proto::audio::{AudioEndpoint, AudioEndpointState, AudioSource};
    let AudioSource::Endpoint { id, flow, name_hint } = requested else { return };
    if endpoints.iter().any(|e| &e.id == id) {
        return;
    }
    let name = if is_unnamed(id, name_hint) { UNNAMED_DEVICE.to_string() } else { name_hint.clone() };
    endpoints.push(AudioEndpoint { id: id.clone(), flow: *flow, name, is_default: false, state: AudioEndpointState::NotConnected });
}

/// The saved pick with its `name_hint` repaired, or `None` when there is nothing to repair.
///
/// Before #878 an endpoint was named by its raw id, so that is what a pick saved then. The
/// name replaces it once the device is listed with one.
pub fn healed_pick(
    requested: &canvas_proto::audio::AudioSource,
    endpoints: &[canvas_proto::audio::AudioEndpoint],
) -> Option<canvas_proto::audio::AudioSource> {
    use canvas_proto::audio::AudioSource;
    let AudioSource::Endpoint { id, flow, name_hint } = requested else { return None };
    // A device whose own name is our placeholder has nothing to repair (N5).
    let ep = endpoints.iter().find(|e| &e.id == id && &e.name != id && &e.name != name_hint)?;
    is_unnamed(id, name_hint).then(|| AudioSource::Endpoint { id: id.clone(), flow: *flow, name_hint: ep.name.clone() })
}

/// The endpoint ids the notification callbacks watch for a resolved source
/// (N3): both the *requested* pick (so the pick's return posts an event and
/// the capture can switch back from a fallback) and the endpoint it actually
/// resolved to (so removing the fallback device posts an event instead of
/// the capture reading a dead endpoint in silence). `run_capture` rewrites
/// this from every re-resolve.
pub fn pinned_id_for_resolved(resolved: &canvas_proto::audio::ResolvedAudioSource) -> Option<String> {
    match &resolved.requested {
        canvas_proto::audio::AudioSource::Endpoint { id, .. } => Some(id.clone()),
        _ => None,
    }
}

/// The watched ids for a resolved source: the requested pick plus the
/// resolved endpoint (N3), deduplicated.
pub fn pinned_ids_for_resolved(resolved: &canvas_proto::audio::ResolvedAudioSource) -> Vec<String> {
    let mut ids = Vec::new();
    if let Some(id) = pinned_id_for_resolved(resolved) {
        ids.push(id);
    }
    if let Some(id) = &resolved.endpoint_id {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    ids
}

/// The fake backend: every `AudioTestStatus` is reachable through it, with no
/// audio device ever opened.
pub struct FakeBackend {
    script: std::sync::Mutex<FakeScript>,
    /// The enumeration cache, mirroring `WasapiInner.cached` (S5/N1): `resolve`
    /// answers from this, so a changed endpoint list is invisible until
    /// `enumerate` (a `GET /audio/sources`) or `invalidate_cache` (a device
    /// event) refreshes it. `None` means no cache yet.
    cached: std::sync::Mutex<Option<Vec<canvas_proto::audio::AudioEndpoint>>>,
    /// The handle of the last opened capture.
    opened: std::sync::Mutex<Option<Shared>>,
}

#[derive(Debug, Clone)]
struct FakeScript {
    endpoints: Vec<canvas_proto::audio::AudioEndpoint>,
    /// What `open` does: the status it leaves, or an error it returns.
    open: FakeOpen,
    format: MixFormat,
    peak: Option<f32>,
    packets: u64,
    silent_packets: u64,
    samples: Vec<f32>,
    /// When true, `open` leaves `Waiting` and produces nothing.
    pending: bool,
    /// When true, `open` returns `Ok` and the capture is already dead (B3).
    die_after_open: bool,
    /// The event sink the capture posts notifications to.
    events: Vec<BackendEvent>,
}

/// What the fake's `open` does: the status it leaves, or an error it returns.
#[derive(Debug, Clone, PartialEq)]
pub enum FakeOpen {
    Ok,
    HeldExclusive,
    UnsupportedFormat { tag: u16 },
    OpenFailed { message: String },
    NoDevice,
}

impl FakeBackend {
    pub fn new() -> Self {
        Self {
            cached: std::sync::Mutex::new(Some(Vec::new())),
            opened: std::sync::Mutex::new(None),
            script: std::sync::Mutex::new(FakeScript {
                endpoints: Vec::new(),
                open: FakeOpen::Ok,
                format: MixFormat { sample_rate: 48000, channels: 2, bits_per_sample: 32, valid_bits_per_sample: 32, format_tag: 3, sample_format: SampleFormat::Float },
                peak: Some(0.5),
                packets: 10,
                silent_packets: 0,
                samples: Vec::new(),
                pending: false,
                die_after_open: false,
                events: Vec::new(),
            }),
        }
    }

    pub fn with_endpoints(endpoints: Vec<canvas_proto::audio::AudioEndpoint>) -> Self {
        let backend = Self::new();
        backend.script.lock().unwrap_or_else(|e| e.into_inner()).endpoints = endpoints.clone();
        *backend.cached.lock().unwrap_or_else(|e| e.into_inner()) = Some(endpoints);
        backend
    }

    /// Changes the OS endpoint list. Like a real unplug, this does not touch
    /// the enumeration cache: `resolve` keeps answering from the cache until
    /// `enumerate` or `invalidate_cache` runs (S5/N1).
    pub fn set_endpoints(&self, endpoints: Vec<canvas_proto::audio::AudioEndpoint>) {
        self.script.lock().unwrap_or_else(|e| e.into_inner()).endpoints = endpoints;
    }
    /// The running capture moves to `resolved` on its own, as the real thread does.
    pub fn switch_to(&self, resolved: canvas_proto::audio::ResolvedAudioSource) {
        if let Some(shared) = self.opened.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            shared.publish_switch(resolved);
        }
    }
    pub fn set_open(&self, open: FakeOpen) { self.script.lock().unwrap_or_else(|e| e.into_inner()).open = open; }
    /// The open fails with `AUDCLNT_E_DEVICE_IN_USE`.
    pub fn open_held_exclusive() -> FakeOpen { FakeOpen::HeldExclusive }
    /// The mix format cannot be decoded; `tag` names it.
    pub fn open_unsupported(tag: u16) -> FakeOpen { FakeOpen::UnsupportedFormat { tag } }
    pub fn set_format(&self, format: MixFormat) { self.script.lock().unwrap_or_else(|e| e.into_inner()).format = format; }
    pub fn set_peak(&self, peak: Option<f32>) { self.script.lock().unwrap_or_else(|e| e.into_inner()).peak = peak; }
    pub fn set_packets(&self, packets: u64, silent_packets: u64) {
        let mut s = self.script.lock().unwrap_or_else(|e| e.into_inner());
        s.packets = packets;
        s.silent_packets = silent_packets;
    }
    pub fn set_pending(&self, pending: bool) { self.script.lock().unwrap_or_else(|e| e.into_inner()).pending = pending; }
    /// Simulates a capture thread that dies right after `open` returned `Ok` (B3).
    pub fn set_die_after_open(&self, die: bool) { self.script.lock().unwrap_or_else(|e| e.into_inner()).die_after_open = die; }
    pub fn set_samples(&self, samples: Vec<f32>) { self.script.lock().unwrap_or_else(|e| e.into_inner()).samples = samples; }
    /// The capture has published a block of samples at `at`: for a test that moves time by hand.
    pub fn deliver_at(&self, samples: &[f32], at: std::time::Instant) {
        let rate = self.script.lock().unwrap_or_else(|e| e.into_inner()).format.sample_rate;
        let spectrum = Arc::new(spectrum_from_samples_at(samples, rate));
        if let Some(shared) = self.opened.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            shared.publish_at(spectrum, at);
        }
    }
    /// The running capture thread has died or its device has gone away.
    pub fn fail_opened(&self) {
        if let Some(shared) = self.opened.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            shared.mark_failed();
        }
    }
    pub fn events(&self) -> Vec<BackendEvent> { self.script.lock().unwrap_or_else(|e| e.into_inner()).events.clone() }
    pub fn post_event(&self, event: BackendEvent) { self.script.lock().unwrap_or_else(|e| e.into_inner()).events.push(event); }
}

impl AudioBackend for FakeBackend {
    fn enumerate(&self) -> Vec<canvas_proto::audio::AudioEndpoint> {
        let endpoints = self.script.lock().unwrap_or_else(|e| e.into_inner()).endpoints.clone();
        *self.cached.lock().unwrap_or_else(|e| e.into_inner()) = Some(endpoints.clone());
        endpoints
    }

    fn invalidate_cache(&self) {
        *self.cached.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    fn resolve(&self, requested: &canvas_proto::audio::AudioSource) -> canvas_proto::audio::ResolvedAudioSource {
        // Like WASAPI after the S5 fix: answer from the cache; a missing
        // cache is re-enumerated (the fake's enumeration is cheap — no COM,
        // no device — so this models the capture thread's fresh enumeration,
        // not a tokio worker doing COM).
        let cached = self.cached.lock().unwrap_or_else(|e| e.into_inner()).clone();
        match cached {
            Some(endpoints) => resolve_from(&endpoints, requested),
            None => resolve_from(&self.enumerate(), requested),
        }
    }

    fn open(
        &self,
        resolved: &canvas_proto::audio::ResolvedAudioSource,
        shared: &Shared,
        snapshot: &std::sync::Arc<std::sync::Mutex<CaptureSnapshot>>,
        _stop: &std::sync::Arc<std::sync::atomic::AtomicBool>,
    ) -> Result<(), OpenError> {
        use canvas_proto::audio::AudioTestStatus;
        let script = self.script.lock().unwrap_or_else(|e| e.into_inner()).clone();
        shared.inner.running.store(true, std::sync::atomic::Ordering::SeqCst);
        *self.opened.lock().unwrap_or_else(|e| e.into_inner()) = Some(shared.clone());
        let mut snap = snapshot.lock().unwrap_or_else(|e| e.into_inner());
        snap.sample_rate = Some(script.format.sample_rate);
        snap.channels = Some(script.format.channels);
        snap.bits_per_sample = Some(script.format.bits_per_sample);
        snap.format_tag = Some(script.format.format_tag);
        snap.packets = script.packets;
        snap.silent_packets = script.silent_packets;
        snap.peak = script.peak;
        if script.pending {
            snap.status = AudioTestStatus::Waiting;
            snap.bands = Vec::new();
            return Ok(());
        }
        if script.die_after_open {
            // The capture thread died after `open` returned `Ok`: the daemon
            // must stop believing the capture runs (B3). The thread leaves an
            // honest terminal status and marks the shared state failed.
            snap.status = AudioTestStatus::NoDevice;
            snap.peak = None;
            drop(snap);
            shared.inner.running.store(false, std::sync::atomic::Ordering::SeqCst);
            shared.mark_failed();
            return Ok(());
        }
        match &script.open {
            FakeOpen::HeldExclusive => { snap.status = AudioTestStatus::HeldExclusive; snap.peak = None; Err(OpenError::HeldExclusive) }
            FakeOpen::UnsupportedFormat { tag } => { snap.status = AudioTestStatus::UnsupportedFormat; snap.format_tag = Some(*tag); Err(OpenError::UnsupportedFormat { tag: *tag }) }
            FakeOpen::OpenFailed { message } => { snap.status = AudioTestStatus::NoDevice; Err(OpenError::OpenFailed { message: message.clone() }) }
            FakeOpen::NoDevice => { snap.status = AudioTestStatus::NoDevice; Err(OpenError::NoDevice) }
            FakeOpen::Ok => {
                if resolved.endpoint_id.is_none() {
                    snap.status = AudioTestStatus::NoDevice;
                    return Err(OpenError::NoDevice);
                }
                if resolved.fallback.is_some() {
                    snap.status = AudioTestStatus::Missing;
                } else if script.packets == 0 {
                    snap.status = AudioTestStatus::NoPackets;
                } else if script.peak.map(|p| p <= SILENCE_FLOOR).unwrap_or(true) {
                    snap.status = AudioTestStatus::Silent;
                } else {
                    snap.status = AudioTestStatus::Live;
                }
                let quiet = script.packets == 0 || script.peak.map(|p| p <= SILENCE_FLOOR).unwrap_or(true);
                let samples = if quiet {
                    Vec::new()
                } else if script.samples.is_empty() {
                    vec![0.5f32; FFT_SIZE]
                } else {
                    script.samples.clone()
                };
                let spectrum = spectrum_from_samples_at(&samples, script.format.sample_rate);
                snap.bands = spectrum.magnitudes.clone();
                shared.publish(Arc::new(spectrum));
                Ok(())
            }
        }
    }

    fn peak(&self, _resolved: &canvas_proto::audio::ResolvedAudioSource) -> Option<f32> {
        self.script.lock().unwrap_or_else(|e| e.into_inner()).peak
    }
}

impl Default for FakeBackend {
    fn default() -> Self { Self::new() }
}

/// The capture, running on its own task.
///
/// The WASAPI part is Windows-only; the band maths above is portable and tested.
#[cfg(windows)]
pub mod wasapi {
    use super::*;
    use std::sync::atomic::Ordering;
    use windows::Win32::Devices::FunctionDiscovery::{PKEY_Device_DeviceDesc, PKEY_Device_FriendlyName};
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::KernelStreaming::KSDATAFORMAT_SUBTYPE_PCM;
    use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Com::STGM_READ;
    use windows::Win32::System::Variant::{VT_BSTR, VT_LPWSTR};
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceEnumerator,
        AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
        WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED,
    };

    /// `WAVE_FORMAT_PCM`: integer samples.
    const WAVE_FORMAT_PCM: u16 = windows::Win32::Media::Audio::WAVE_FORMAT_PCM as u16;
    /// `WAVE_FORMAT_IEEE_FLOAT`: float samples.
    const WAVE_FORMAT_IEEE_FLOAT: u16 = windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT as u16;
    /// `WAVE_FORMAT_EXTENSIBLE`: the real format is in the extension.
    const WAVE_FORMAT_EXTENSIBLE: u16 = windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE as u16;

    /// The properties that name an endpoint, best first: the name Windows shows
    /// ("Speakers (Realtek Audio)"), then the bare description ("Speakers").
    const NAME_KEYS: [PROPERTYKEY; 2] = [PKEY_Device_FriendlyName, PKEY_Device_DeviceDesc];

    /// A property's text. A missing property reads as empty and a property of another type
    /// would stringify as something that is no name, so both give `None`.
    fn name_from_property(value: &PROPVARIANT) -> Option<String> {
        if value.vt() != VT_LPWSTR && value.vt() != VT_BSTR {
            return None;
        }
        Some(value.to_string()).filter(|name| !name.trim().is_empty())
    }

    /// The first of [`NAME_KEYS`] that `read` answers with a name.
    fn name_from_properties(read: impl Fn(&PROPERTYKEY) -> Option<PROPVARIANT>) -> Option<String> {
        NAME_KEYS.iter().find_map(|key| read(key).as_ref().and_then(name_from_property))
    }

    /// The endpoint's name from its property store, or its id when it has none.
    fn endpoint_name(device: &IMMDevice) -> String {
        // SAFETY: the property store is opened for reading only, and each value is read
        // before it is dropped.
        let store: Option<IPropertyStore> = unsafe { device.OpenPropertyStore(STGM_READ).ok() };
        store
            .and_then(|store| name_from_properties(|key| unsafe { store.GetValue(key).ok() }))
            .unwrap_or_else(|| device_id(device))
    }

    /// The endpoint's id, as Windows names it.
    fn device_id(device: &IMMDevice) -> String {
        // SAFETY: `GetId` allocates the string for the caller, who copies it out and frees it.
        unsafe {
            match device.GetId() {
                Ok(id) => {
                    let text = id.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(id.0 as *const std::ffi::c_void));
                    text
                }
                Err(_) => String::new(),
            }
        }
    }

    /// The mix format the endpoint gave, read from the format it published.
    ///
    /// The extension is only there when the format is `WAVEFORMATEXTENSIBLE`, which is
    /// what most endpoints publish.
    fn mix_format_of(
        format: &WAVEFORMATEX,
        extensible: Option<&WAVEFORMATEXTENSIBLE>,
    ) -> MixFormat {
        let sample_format = match format.wFormatTag {
            WAVE_FORMAT_PCM => SampleFormat::Pcm,
            WAVE_FORMAT_IEEE_FLOAT => SampleFormat::Float,
            WAVE_FORMAT_EXTENSIBLE => match extensible.map(|e| e.SubFormat) {
                Some(sub) if sub == KSDATAFORMAT_SUBTYPE_PCM => SampleFormat::Pcm,
                Some(sub) if sub == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT => SampleFormat::Float,
                _ => SampleFormat::Other,
            },
            _ => SampleFormat::Other,
        };
        // S6: an extensible 24-in-32 feed publishes its valid bits in the
        // extension; fall back to the container width when it says none.
        let valid_bits = extensible
            .map(|e| unsafe { e.Samples.wValidBitsPerSample })
            .filter(|bits| *bits != 0 && *bits <= format.wBitsPerSample)
            .unwrap_or(format.wBitsPerSample);
        MixFormat {
            sample_rate: format.nSamplesPerSec,
            channels: format.nChannels,
            bits_per_sample: format.wBitsPerSample,
            valid_bits_per_sample: valid_bits,
            format_tag: format.wFormatTag,
            sample_format,
        }
    }

    /// The WASAPI backend: enumeration, the peak meter and the notification
    /// client over Windows audio (#166). COM is initialised on every thread
    /// that enumerates or captures. The state is shared behind an `Arc` so the
    /// capture thread owns it for its whole life.
    #[derive(Clone)]
    pub struct WasapiBackend {
        inner: std::sync::Arc<WasapiInner>,
    }

    /// The shared WASAPI state: the notification client registration, the
    /// posted events and the pinned endpoint id.
    pub struct WasapiInner {
        /// Events the notification callbacks posted, drained by the capture thread.
        events: std::sync::Mutex<Vec<BackendEvent>>,
        /// The endpoint ids the callbacks watch for (N3): the requested pick
        /// and the currently resolved endpoint.
        pinned: std::sync::Mutex<Vec<String>>,
        /// The last successful enumeration (S5): resolve reads this, so the
        /// lease/effect path does no COM work. `GET /audio/sources` refreshes it.
        cached: std::sync::Mutex<Vec<canvas_proto::audio::AudioEndpoint>>,
    }

    impl WasapiInner {
        fn post(&self, event: BackendEvent) {
            // S5/N1: a default or pinned-device change makes the cached
            // enumeration stale at once, so the next resolve (even on a
            // tokio worker, with no capture running) cannot answer from it.
            // Clearing a `Mutex<Vec>` is not a COM call, so this is safe on
            // the callback thread.
            match &event {
                BackendEvent::DefaultChanged
                | BackendEvent::PinnedDeviceChanged { .. }
                | BackendEvent::DeviceInvalidated { .. } => {
                    self.cached.lock().unwrap_or_else(|e| e.into_inner()).clear();
                }
            }
            self.events.lock().unwrap_or_else(|e| e.into_inner()).push(event);
        }

        fn drain_events(&self) -> Vec<BackendEvent> {
            std::mem::take(&mut *self.events.lock().unwrap_or_else(|e| e.into_inner()))
        }
    }

    impl Default for WasapiBackend {
        fn default() -> Self {
            Self::new()
        }
    }

    impl WasapiBackend {
        pub fn new() -> Self {
            Self {
                inner: std::sync::Arc::new(WasapiInner {
                    events: std::sync::Mutex::new(Vec::new()),
                    pinned: std::sync::Mutex::new(Vec::new()),
                    cached: std::sync::Mutex::new(Vec::new()),
                }),
            }
        }

        fn enumerator() -> Result<IMMDeviceEnumerator, String> {
            let _hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            unsafe {
                CoCreateInstance(
                    &windows::Win32::Media::Audio::MMDeviceEnumerator,
                    None,
                    CLSCTX_ALL,
                )
                .map_err(|e| format!("could not open the audio device enumerator: {e}"))
            }
        }
    }

    impl AudioBackend for WasapiBackend {
        fn enumerate(&self) -> Vec<canvas_proto::audio::AudioEndpoint> {
            use canvas_proto::audio::{AudioEndpoint, AudioEndpointState, AudioFlow};
            use windows::Win32::Media::Audio::{eCapture, DEVICE_STATE_ACTIVE};
            let enumerator = match Self::enumerator() { Ok(e) => e, Err(_) => return Vec::new() };
            let mut endpoints = Vec::new();
            for (flow_enum, flow) in [(eRender, AudioFlow::Render), (eCapture, AudioFlow::Capture)] {
                let collection = unsafe { enumerator.EnumAudioEndpoints(flow_enum, DEVICE_STATE_ACTIVE).ok() };
                let Some(collection) = collection else { continue };
                let default_id = unsafe { enumerator.GetDefaultAudioEndpoint(flow_enum, eConsole).ok() }.map(|d| device_id(&d));
                let count = unsafe { collection.GetCount().unwrap_or(0) };
                for i in 0..count {
                    let Ok(device) = (unsafe { collection.Item(i) }) else { continue };
                    let id = device_id(&device);
                    endpoints.push(AudioEndpoint { id: id.clone(), flow, name: endpoint_name(&device), is_default: default_id.as_deref() == Some(id.as_str()), state: AudioEndpointState::Active });
                }
            }
            *self.inner.cached.lock().unwrap_or_else(|e| e.into_inner()) = endpoints.clone();
            endpoints
        }

        fn invalidate_cache(&self) {
            self.inner.cached.lock().unwrap_or_else(|e| e.into_inner()).clear();
        }

        fn resolve(&self, requested: &canvas_proto::audio::AudioSource) -> canvas_proto::audio::ResolvedAudioSource {
            // S5/N1: resolve from the last successful enumeration only, so
            // the lease/effect path never runs COM on a tokio worker — not
            // even the first resolve with an empty cache. An empty/stale
            // cache resolves as "not found" here (a pinned pick falls back
            // to the default render in the cache, or to no endpoint); the
            // capture thread re-enumerates on its own thread before it
            // opens anything (see `run_capture` and `open`), and the API
            // routes enumerate inside `spawn_blocking`.
            let cached = self.inner.cached.lock().unwrap_or_else(|e| e.into_inner()).clone();
            resolve_from(&cached, requested)
        }

        fn open(
            &self,
            resolved: &canvas_proto::audio::ResolvedAudioSource,
            shared: &Shared,
            snapshot: &std::sync::Arc<std::sync::Mutex<CaptureSnapshot>>,
            stop: &std::sync::Arc<std::sync::atomic::AtomicBool>,
        ) -> Result<(), OpenError> {
            // S5/N1: the caller resolved from the cache only, so `endpoint_id`
            // may be `None` merely because the cache was empty/stale. The
            // capture thread re-enumerates on its own thread and re-resolves
            // before it opens anything, so spawn it anyway (it returns an
            // honest `NoDevice` when a fresh enumeration still finds none);
            // COM never runs on the caller's (tokio worker) thread here.
            let id = resolved.endpoint_id.clone().unwrap_or_default();
            let flow = resolved.flow.unwrap_or(canvas_proto::audio::AudioFlow::Render);
            // The capture runs on its own thread; COM is initialised there.
            // The inner state is Arc-shared, so it outlives the thread.
            let inner = std::sync::Arc::clone(&self.inner);
            let backend = self.clone();
            let shared = shared.clone();
            let snapshot = std::sync::Arc::clone(snapshot);
            let stop = std::sync::Arc::clone(stop);
            let resolved = resolved.clone();
            std::thread::Builder::new()
                .name("canvas-rgb-audio".into())
                .spawn(move || {
                    // B3: a capture thread that dies clears the daemon's
                    // "running" state, so the next need reopens the capture
                    // instead of believing a dead thread is live.
                    if let Err(error) = backend.run_capture(&inner, &resolved, &id, flow, &shared, &snapshot, &stop) {
                        shared.mark_failed();
                        let mut snap = snapshot.lock().unwrap_or_else(|e| e.into_inner());
                        snap.status = match &error {
                            OpenError::HeldExclusive => canvas_proto::audio::AudioTestStatus::HeldExclusive,
                            OpenError::UnsupportedFormat { .. } => canvas_proto::audio::AudioTestStatus::UnsupportedFormat,
                            OpenError::NoDevice | OpenError::OpenFailed { .. } => canvas_proto::audio::AudioTestStatus::NoDevice,
                        };
                        snap.peak = None;
                        tracing::warn!(error = %error, "the audio capture thread died");
                    }
                })
                .map_err(|e| OpenError::OpenFailed { message: e.to_string() })?;
            Ok(())
        }

        fn peak(&self, _resolved: &canvas_proto::audio::ResolvedAudioSource) -> Option<f32> { None }
    }

    impl WasapiBackend {
        /// Runs one capture until `stop` is set, looping — never recursing —
        /// when the device is invalidated or the default changes (B2): one
        /// notification registration, one client at a time, re-resolved.
        #[allow(clippy::too_many_arguments)]
        fn run_capture(
            &self,
            inner: &std::sync::Arc<WasapiInner>,
            resolved: &canvas_proto::audio::ResolvedAudioSource,
            id: &str,
            flow: canvas_proto::audio::AudioFlow,
            shared: &Shared,
            snapshot: &std::sync::Arc<std::sync::Mutex<CaptureSnapshot>>,
            stop: &std::sync::Arc<std::sync::atomic::AtomicBool>,
        ) -> Result<(), OpenError> {
            use canvas_proto::audio::AudioFlow;
            use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
            let _hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let enumerator = WasapiBackend::enumerator().map_err(|m| OpenError::OpenFailed { message: m })?;
            // Register the notification client once for this capture's life:
            // never re-registered inside a callback or a reopen, and the client
            // object (held in `_client`) lives as long as the capture thread.
            let _client: windows::Win32::Media::Audio::IMMNotificationClient = NotifyClient {
                shared: std::sync::Arc::clone(inner),
            }
            .into();
            if let Err(e) = unsafe { enumerator.RegisterEndpointNotificationCallback(&_client) } {
                tracing::warn!(error = %e, "the audio notification client could not be registered");
            }
            // N2: the notification client is unregistered (and COM
            // uninitialised) when this function returns, on every path —
            // including the early `Err` returns below. The guard's `Drop`
            // runs before the final `CoUninitialize` line is reached on the
            // normal path, because that line is removed in favour of the
            // guard (see the end of this function).
            struct UnregisterOnDrop<'a> {
                enumerator: &'a IMMDeviceEnumerator,
                client: &'a windows::Win32::Media::Audio::IMMNotificationClient,
            }
            impl Drop for UnregisterOnDrop<'_> {
                fn drop(&mut self) {
                    let _ = unsafe { self.enumerator.UnregisterEndpointNotificationCallback(self.client) };
                    unsafe { CoUninitialize() };
                }
            }
            let _teardown = UnregisterOnDrop { enumerator: &enumerator, client: &_client };
            *inner.pinned.lock().unwrap_or_else(|e| e.into_inner()) = pinned_ids_for_resolved(resolved);
            let _ = id;
            // S5/N1: the caller resolved from the cache only. Re-enumerate
            // here, on the capture thread, and re-resolve before opening
            // anything, so an unplugged pinned device falls back to the
            // default render without anyone calling `GET /audio/sources`,
            // and a first resolve with an empty cache still opens the
            // right device.
            let fresh = self.enumerate();
            let truth = resolve_from(&fresh, &resolved.requested);
            let Some(truth_id) = truth.endpoint_id.clone() else {
                return Err(OpenError::NoDevice);
            };
            let mut current_resolved = truth;
            let mut current_id = truth_id;
            let mut current_flow = current_resolved.flow.unwrap_or(flow);
            *inner.pinned.lock().unwrap_or_else(|e| e.into_inner()) =
                pinned_ids_for_resolved(&current_resolved);
            'open: loop {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                let id_hstring = windows::core::HSTRING::from(current_id.as_str());
                let device: IMMDevice = unsafe {
                    enumerator
                        .GetDevice(&id_hstring)
                        .map_err(|e| OpenError::OpenFailed { message: format!("could not open the endpoint: {e}") })?
                };
                let audio_client: IAudioClient = unsafe { device.Activate(CLSCTX_ALL, None).map_err(|e| OpenError::OpenFailed { message: e.to_string() })? };
                let meter: Option<IAudioMeterInformation> = unsafe { device.Activate(CLSCTX_ALL, None).ok() };
                let mix_format_ptr = unsafe { audio_client.GetMixFormat().map_err(|e| OpenError::OpenFailed { message: e.to_string() })? };
                if mix_format_ptr.is_null() { return Err(OpenError::NoDevice); }
                let mix_format: WAVEFORMATEX = unsafe { *mix_format_ptr };
                let extensible = if mix_format.wFormatTag == WAVE_FORMAT_EXTENSIBLE && extensible_has_extension(mix_format.cbSize) {
                    Some(unsafe { &*(mix_format_ptr as *const WAVEFORMATEXTENSIBLE) })
                } else { None };
                let mix = mix_format_of(&mix_format, extensible);
                let channels = mix.channels.max(1) as usize;
                match mix.sample_format {
                    SampleFormat::Float => {}
                    SampleFormat::Pcm if matches!(mix.bits_per_sample, 16 | 24 | 32) => {}
                    _ => {
                        let mut snap = snapshot.lock().unwrap_or_else(|e| e.into_inner());
                        snap.status = canvas_proto::audio::AudioTestStatus::UnsupportedFormat;
                        snap.format_tag = Some(mix.format_tag);
                        // N2: `GetMixFormat`'s block is ours to free when we
                        // return without `Initialize`.
                        unsafe { CoTaskMemFree(Some(mix_format_ptr as *mut std::ffi::c_void)) };
                        return Err(OpenError::UnsupportedFormat { tag: mix.format_tag });
                    }
                }
                // Render captures loopback; input captures use no flags (nit: a
                // plain 0, not a convoluted flag expression).
                let flags = if current_flow == AudioFlow::Render { AUDCLNT_STREAMFLAGS_LOOPBACK } else { 0 };
                let init = unsafe {
                    audio_client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 0, 0, mix_format_ptr, None)
                };
                // N2: `Initialize` copies the format; the `GetMixFormat`
                // block must be freed by the caller on every reopen,
                // success or failure, instead of leaking per iteration.
                unsafe { CoTaskMemFree(Some(mix_format_ptr as *mut std::ffi::c_void)) };
                if let Err(e) = init {
                    // AUDCLNT_E_DEVICE_IN_USE is 0x8888000A: another app holds it exclusively.
                    if e.code().0 as u32 == 0x8888_000A {
                        let mut snap = snapshot.lock().unwrap_or_else(|e| e.into_inner());
                        snap.status = canvas_proto::audio::AudioTestStatus::HeldExclusive;
                        snap.peak = None;
                        return Err(OpenError::HeldExclusive);
                    }
                    return Err(OpenError::OpenFailed { message: format!("could not initialize the audio client: {e}") });
                }
                if let Err(e) = unsafe { audio_client.Start() } {
                    if e.code().0 as u32 == 0x8888_000A {
                        let mut snap = snapshot.lock().unwrap_or_else(|e| e.into_inner());
                        snap.status = canvas_proto::audio::AudioTestStatus::HeldExclusive;
                        snap.peak = None;
                        return Err(OpenError::HeldExclusive);
                    }
                    return Err(OpenError::OpenFailed { message: format!("could not start the audio client: {e}") });
                }
                shared.inner.running.store(true, Ordering::SeqCst);
                shared.publish_switch(current_resolved.clone());
                {
                    let mut snap = snapshot.lock().unwrap_or_else(|e| e.into_inner());
                    snap.sample_rate = Some(mix.sample_rate);
                    snap.channels = Some(mix.channels);
                    snap.bits_per_sample = Some(mix.bits_per_sample);
                    snap.format_tag = Some(mix.format_tag);
                    snap.status = canvas_proto::audio::AudioTestStatus::Waiting;
                }
                tracing::info!("{}", mix_format_line(&EndpointInfo { name: current_resolved.name.clone().unwrap_or_default(), id: current_id.clone() }, &mix));
                let capture: IAudioCaptureClient = unsafe { audio_client.GetService().map_err(|e| OpenError::OpenFailed { message: e.to_string() })? };
                let mut samples: Vec<f32> = Vec::with_capacity(FFT_SIZE);
                let mut last_publish = std::time::Instant::now();
                let mut last_sound = std::time::Instant::now();
                let mut watch = SilenceWatch::new(std::time::Instant::now());
                loop {
                    if stop.load(Ordering::SeqCst) || !shared.inner.running.load(Ordering::SeqCst) {
                        break 'open;
                    }
                    if let Some(event) = inner.drain_events().into_iter().next() {
                        // Stop the current client before re-opening (B2): the
                        // old capture is finished before the new one starts.
                        let _ = unsafe { audio_client.Stop() };
                        // S5/N1: the event already cleared the cache in
                        // `post`; re-enumerate here, on the capture thread,
                        // and re-resolve from the fresh list, so an
                        // unplugged pinned device falls back without anyone
                        // calling `GET /audio/sources`.
                        self.invalidate_cache();
                        let fresh = self.enumerate();
                        let next = resolve_from(&fresh, &resolved.requested);
                        let (status, message) = match event {
                            BackendEvent::DefaultChanged => (canvas_proto::audio::AudioTestStatus::DefaultChanged, "the Windows default output changed; reopening the audio capture"),
                            BackendEvent::DeviceInvalidated { .. } | BackendEvent::PinnedDeviceChanged { .. } => (canvas_proto::audio::AudioTestStatus::Reopening, "the audio endpoint was invalidated; reopening the audio capture"),
                        };
                        {
                            let mut snap = snapshot.lock().unwrap_or_else(|e| e.into_inner());
                            snap.status = status;
                        }
                        tracing::info!("{message}");
                        // B2-C: a re-resolve with no endpoint is an honest
                        // terminal failure, never a stuck `Reopening`.
                        let Some(next_id) = next.endpoint_id.clone() else {
                            return Err(match next.fallback {
                                Some(canvas_proto::audio::AudioFallback::PickedMissing) => OpenError::NoDevice,
                                _ => OpenError::NoDevice,
                            });
                        };
                        current_resolved = next;
                        current_id = next_id;
                        current_flow = current_resolved.flow.unwrap_or(current_flow);
                        // N3: watch the new resolved source from here on, so
                        // removing the fallback device posts an event too.
                        *inner.pinned.lock().unwrap_or_else(|e| e.into_inner()) =
                            pinned_ids_for_resolved(&current_resolved);
                        continue 'open;
                    }
                    let available = match unsafe { capture.GetNextPacketSize() } {
                        Ok(n) => n,
                        Err(_) => {
                            let now = std::time::Instant::now();
                            if silence_publish_due(last_publish, last_sound, now) {
                                last_publish = now;
                                publish_spectrum(shared, snapshot, &[], mix.sample_rate, now);
                            }
                            std::thread::sleep(std::time::Duration::from_millis(10));
                            continue;
                        }
                    };
                    if available == 0 {
                        let now = std::time::Instant::now();
                        if silence_publish_due(last_publish, last_sound, now) {
                            last_publish = now;
                            publish_spectrum(shared, snapshot, &[], mix.sample_rate, now);
                        }
                        if let Some(warning) = watch.warning(now) { tracing::warn!("{warning}"); }
                        std::thread::sleep(std::time::Duration::from_millis(5));
                        continue;
                    }
                    let mut data: *mut u8 = std::ptr::null_mut();
                    let mut frames: u32 = 0;
                    let mut flags: u32 = 0;
                    if unsafe { capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None) }.is_err() { continue; }
                    let mut peak = 0.0f32;
                    if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                        samples.clear();
                    } else {
                        // Decode through the one shared path (S7) the tests guard.
                        let bytes_per_sample = container_bytes(&mix);
                        let byte_count = (frames as usize) * channels * bytes_per_sample;
                        let bytes = unsafe { std::slice::from_raw_parts(data, byte_count.min(1 << 24)) };
                        let mono = decode_bytes_mono(bytes, &mix).unwrap_or_default();
                        for value in &mono { peak = peak.max(value.abs()); }
                        samples.clear();
                        samples.extend_from_slice(&mono);
                    }
                    let _ = unsafe { capture.ReleaseBuffer(frames) };
                    let now = std::time::Instant::now();
                    if !samples.is_empty() && peak > SILENCE_FLOOR {
                        last_sound = now;
                    }
                    watch.packet(now, peak);
                    {
                        let mut snap = snapshot.lock().unwrap_or_else(|e| e.into_inner());
                        snap.packets += 1;
                        if peak <= SILENCE_FLOOR { snap.silent_packets += 1; }
                        if let Some(m) = &meter {
                            if let Ok(p) = unsafe { m.GetPeakValue() } { snap.peak = Some(p); }
                        } else { snap.peak = Some(peak); }
                        snap.status = if snap.packets == 0 { canvas_proto::audio::AudioTestStatus::NoPackets } else if peak <= SILENCE_FLOOR { canvas_proto::audio::AudioTestStatus::Silent } else { canvas_proto::audio::AudioTestStatus::Live };
                    }
                    // Publish every interval: a quiet PCM packet publishes zero magnitudes as
                    // before; a buffer flagged silent holds the last picture briefly, then
                    // publishes zero magnitudes once the sound has been gone for the hold time.
                    if now.saturating_duration_since(last_publish) >= SPECTRUM_PUBLISH_EVERY
                        && (!samples.is_empty()
                            || now.saturating_duration_since(last_sound) >= SPECTRUM_MAX_AGE)
                    {
                        last_publish = now;
                        publish_spectrum(shared, snapshot, &samples, mix.sample_rate, now);
                    }
                }
            }
            // `_teardown` unregisters the notification client and calls
            // `CoUninitialize` as it drops, on this path and every early
            // `Err` return above (N2).
            Ok(())
        }
    }

    /// The `IMMNotificationClient`: callbacks only post to the capture thread.
    #[windows::core::implement(windows::Win32::Media::Audio::IMMNotificationClient)]
    struct NotifyClient {
        shared: std::sync::Arc<WasapiInner>,
    }

    impl NotifyClient {
        fn pinned_matches(&self, id: &str) -> bool {
            self.shared.pinned.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|watched| watched == id)
        }
    }

    impl windows::Win32::Media::Audio::IMMNotificationClient_Impl for NotifyClient_Impl {
        fn OnDefaultDeviceChanged(
            &self,
            flow: windows::Win32::Media::Audio::EDataFlow,
            role: windows::Win32::Media::Audio::ERole,
            _newdefaultdevice: &windows::core::PCWSTR,
        ) -> windows::core::Result<()> {
            // Only the default output (eRender + eConsole) moves the capture.
            if flow == windows::Win32::Media::Audio::eRender && role == windows::Win32::Media::Audio::eConsole {
                self.this.shared.post(BackendEvent::DefaultChanged);
            }
            Ok(())
        }
        fn OnDeviceAdded(&self, pwstrdeviceid: &windows::core::PCWSTR) -> windows::core::Result<()> {
            let id = unsafe { pwstrdeviceid.to_string().unwrap_or_default() };
            if self.this.pinned_matches(&id) {
                self.this.shared.post(BackendEvent::PinnedDeviceChanged { id });
            }
            Ok(())
        }
        fn OnDeviceRemoved(&self, pwstrdeviceid: &windows::core::PCWSTR) -> windows::core::Result<()> {
            let id = unsafe { pwstrdeviceid.to_string().unwrap_or_default() };
            if self.this.pinned_matches(&id) {
                self.this.shared.post(BackendEvent::PinnedDeviceChanged { id });
            }
            Ok(())
        }
        fn OnDeviceStateChanged(&self, pwstrdeviceid: &windows::core::PCWSTR, _dwnewstate: windows::Win32::Media::Audio::DEVICE_STATE) -> windows::core::Result<()> {
            let id = unsafe { pwstrdeviceid.to_string().unwrap_or_default() };
            if self.this.pinned_matches(&id) {
                self.this.shared.post(BackendEvent::PinnedDeviceChanged { id });
            }
            Ok(())
        }
        fn OnPropertyValueChanged(&self, _pwstrdeviceid: &windows::core::PCWSTR, _key: &windows::Win32::Foundation::PROPERTYKEY) -> windows::core::Result<()> {
            Ok(())
        }
    }

    #[cfg(test)]
    mod name_tests {
        use super::*;

        fn store<'a>(props: &'a [(PROPERTYKEY, PROPVARIANT)]) -> impl Fn(&PROPERTYKEY) -> Option<PROPVARIANT> + 'a {
            // Like Windows, a key the store does not hold reads as an empty value.
            |key| Some(props.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone()).unwrap_or_default())
        }

        #[test]
        fn a_device_is_named_by_the_properties_windows_stores() {
            let both = [
                (PKEY_Device_DeviceDesc, PROPVARIANT::from("Speakers")),
                (PKEY_Device_FriendlyName, PROPVARIANT::from("Speakers (Some Audio)")),
            ];
            assert_eq!(name_from_properties(store(&both)).as_deref(), Some("Speakers (Some Audio)"));
            assert_eq!(name_from_properties(store(&both[..1])).as_deref(), Some("Speakers"));
            assert_eq!(name_from_properties(store(&[])), None);
        }

        #[test]
        fn an_empty_or_non_text_property_falls_through() {
            for unusable in [PROPVARIANT::from(""), PROPVARIANT::from("  "), PROPVARIANT::from(7u32), PROPVARIANT::default()] {
                let props = [
                    (PKEY_Device_FriendlyName, unusable),
                    (PKEY_Device_DeviceDesc, PROPVARIANT::from("Speakers")),
                ];
                assert_eq!(name_from_properties(store(&props)).as_deref(), Some("Speakers"));
                assert_eq!(name_from_properties(store(&props[..1])), None);
            }
        }

        /// The process's private bytes.
        fn private_bytes() -> usize {
            use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
            use windows::Win32::System::Threading::GetCurrentProcess;
            let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
            // SAFETY: the `_EX` struct starts with the plain one, and `cb` says how large it is.
            unsafe {
                GetProcessMemoryInfo(
                    GetCurrentProcess(),
                    (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(),
                    std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
                )
            }
            .expect("the process reads its own memory");
            counters.PrivateUsage
        }

        /// The editor lists every 2 s while a device is picked, so a listing must free what
        /// Windows gives it. Read-only, like the test below.
        #[test]
        #[ignore = "lists the real devices thousands of times; run by hand"]
        fn listing_devices_does_not_grow_the_process() {
            const LISTINGS: usize = 5000;
            let backend = WasapiBackend::new();
            for _ in 0..200 {
                backend.enumerate();
            }
            let before = private_bytes();
            for _ in 0..LISTINGS {
                backend.enumerate();
            }
            let after = private_bytes();
            let grown = after.saturating_sub(before);
            println!("{} endpoints, {LISTINGS} listings: private bytes {before} -> {after} (+{grown})", backend.enumerate().len());
            assert!(grown < 4 * 1024 * 1024, "grew by {grown} bytes");
        }

        /// Reads this PC's sound device list and nothing else: no capture, no change.
        #[test]
        #[ignore = "reads the real device list; run by hand"]
        fn every_device_on_this_pc_has_a_name() {
            let endpoints = WasapiBackend::new().enumerate();
            let raw = endpoints.iter().filter(|e| e.name == e.id || e.name.is_empty()).count();
            println!("{} endpoints, {raw} named by id", endpoints.len());
            assert!(!endpoints.is_empty());
            assert_eq!(raw, 0);
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_are_log_spaced_between_30hz_and_16khz() {
        let centers = band_centers();
        assert_eq!(centers.len(), BAND_COUNT);
        assert!((centers[0] - BAND_MIN_HZ).abs() < 0.01);
        assert!((centers[BAND_COUNT - 1] - BAND_MAX_HZ).abs() < 1.0);
        // Log spacing means the ratios between neighbours are constant.
        let ratio = centers[1] / centers[0];
        for i in 1..BAND_COUNT - 1 {
            let r = centers[i + 1] / centers[i];
            assert!((r - ratio).abs() < 0.02, "band {i} ratio {r} vs {ratio}");
        }
    }

    #[test]
    fn a_1khz_sine_makes_the_nearest_band_the_largest() {
        let centers = band_centers();
        let n = FFT_SIZE;
        let mut samples = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f32 / SAMPLE_RATE as f32;
            samples.push((2.0 * std::f32::consts::PI * 1000.0 * t).sin());
        }
        let mags = magnitudes(&samples, &centers);
        assert_eq!(mags.len(), centers.len());
        let expected = nearest_band(&centers, 1000.0);
        let largest = mags
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(i, _)| i)
            .unwrap();
        assert_eq!(largest, expected, "band {expected} should be the largest, got {largest}");
        assert!(mags[expected] > 0.5, "the band should be strong, got {}", mags[expected]);
    }

    #[test]
    fn silence_is_silent() {
        let centers = band_centers();
        let mags = magnitudes(&vec![0.0f32; FFT_SIZE], &centers);
        assert!(mags.iter().all(|m| *m < 0.001));
    }

    /// Typical music peaks around -20 dBFS (per-sample amplitude 0.1). A
    /// visualiser must show that as a clearly visible bar, not as a sliver at
    /// the bottom of the canvas: -20 dBFS is 2/3 of the way from a -60 dBFS
    /// floor to 0 dBFS, so the mapped level is at least half of full scale.
    #[test]
    fn a_minus_20dbfs_sine_is_a_clearly_visible_band_level() {
        let centers = band_centers();
        let samples: Vec<f32> = (0..FFT_SIZE)
            .map(|i| {
                let t = i as f32 / SAMPLE_RATE as f32;
                0.1 * (2.0 * std::f32::consts::PI * 1000.0 * t).sin()
            })
            .collect();
        let mags = magnitudes(&samples, &centers);
        let expected = nearest_band(&centers, 1000.0);
        assert!(
            mags[expected] >= 0.5,
            "a -20 dBFS sine should map to at least half of full scale, got {}",
            mags[expected]
        );
    }

    #[test]
    fn a_full_scale_sine_reaches_the_top() {
        let centers = band_centers();
        let samples: Vec<f32> = (0..FFT_SIZE)
            .map(|i| {
                let t = i as f32 / SAMPLE_RATE as f32;
                (2.0 * std::f32::consts::PI * 1000.0 * t).sin()
            })
            .collect();
        let mags = magnitudes(&samples, &centers);
        let expected = nearest_band(&centers, 1000.0);
        assert!(
            mags[expected] >= 0.8,
            "a full-scale sine should reach the top, got {}",
            mags[expected]
        );
    }

    #[test]
    fn a_440hz_tone_picks_the_440hz_band() {
        let centers = band_centers();
        let n = FFT_SIZE;
        let samples: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 / SAMPLE_RATE as f32;
                (2.0 * std::f32::consts::PI * 440.0 * t).sin()
            })
            .collect();
        let mags = magnitudes(&samples, &centers);
        let expected = nearest_band(&centers, 440.0);
        let largest = mags
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(i, _)| i)
            .unwrap();
        assert_eq!(largest, expected);
    }

    #[test]
    fn the_spectrum_carries_its_centres() {
        let spectrum = spectrum_from_samples(&vec![0.0; 128]);
        assert_eq!(spectrum.centers_hz.len(), BAND_COUNT);
        assert_eq!(spectrum.magnitudes.len(), BAND_COUNT);
    }

    #[test]
    fn the_mix_format_line_names_the_endpoint_and_its_format() {
        let endpoint = EndpointInfo {
            name: "Speakers (Realtek Audio)".into(),
            id: "{0.0.0.00000000}.{4d1e55b2}".into(),
        };
        let format = MixFormat {
            sample_rate: 48000,
            channels: 2,
            bits_per_sample: 32,
            valid_bits_per_sample: 32,
            format_tag: 3,
            sample_format: SampleFormat::Float,
        };
        assert_eq!(
            mix_format_line(&endpoint, &format),
            "the audio capture opened Speakers (Realtek Audio) ({0.0.0.00000000}.{4d1e55b2}): \
             48000 Hz, 2 channels, 32 bits (32 valid), IEEE float (format tag 3)"
        );
    }

    #[test]
    fn the_sample_formats_have_names() {
        assert_eq!(SampleFormat::Pcm.name(), "PCM");
        assert_eq!(SampleFormat::Float.name(), "IEEE float");
        assert_eq!(SampleFormat::Other.name(), "unknown");
    }

    #[test]
    fn an_extensible_mix_is_recognised_by_its_extra_bytes() {
        // WAVEFORMATEXTENSIBLE is 40 bytes total and WAVEFORMATEX is 18, so an
        // extensible mix reports cbSize 22. Asking for 40 (the whole struct)
        // rejected every extensible mix, so the log said "unknown" for them.
        assert!(extensible_has_extension(22));
        assert!(extensible_has_extension(40));
        assert!(!extensible_has_extension(0));
        assert!(!extensible_has_extension(21));
    }

    #[test]
    fn an_extensible_float_mix_is_named_by_its_sub_format() {
        let endpoint = EndpointInfo {
            name: "the default render endpoint".into(),
            id: String::new(),
        };
        let format = MixFormat {
            sample_rate: 48000,
            channels: 2,
            bits_per_sample: 32,
            valid_bits_per_sample: 32,
            format_tag: 65534,
            sample_format: SampleFormat::Float,
        };
        assert_eq!(
            mix_format_line(&endpoint, &format),
            "the audio capture opened the default render endpoint (): 48000 Hz, \
             2 channels, 32 bits (32 valid), IEEE float (format tag 65534)"
        );
    }

    #[test]
    fn db_mapping_is_never_nan() {
        assert_eq!(db_mapped(f32::NAN), 0.0);
        assert_eq!(db_mapped(-1.0), 0.0);
        assert_eq!(db_mapped(0.0), 0.0);
        assert_eq!(db_mapped(f32::INFINITY), 1.0);
    }

    #[test]
    fn db_mapping_puts_music_level_at_two_thirds() {
        assert_eq!(db_mapped(0.0), 0.0);
        assert_eq!(db_mapped(1.0), 1.0);
        // -20 dBFS.
        let at_music = db_mapped(0.1);
        assert!((at_music - 2.0 / 3.0).abs() < 0.02, "got {at_music}");
        // -30 dBFS is half of the -60..0 range.
        let at_half = db_mapped(10f32.powf(-30.0 / 20.0));
        assert!((at_half - 0.5).abs() < 0.02, "got {at_half}");
        // At and below the floor is dark.
        assert_eq!(db_mapped(10f32.powf(-70.0 / 20.0)), 0.0);
    }

    /// The time `seconds` after `start`.
    fn at(start: std::time::Instant, seconds: u64) -> std::time::Instant {
        start + std::time::Duration::from_secs(seconds)
    }

    /// #193: integer PCM 16/24/32 decodes to the right level, not as float32.
    #[test]
    fn integer_pcm_decodes_to_the_right_level() {
        assert!((pcm16_to_f32(16384) - 0.5).abs() < 0.001);
        assert!((pcm16_to_f32(-32768) + 1.0).abs() < 0.001);
        assert!((pcm24_to_f32(4194304) - 0.5).abs() < 0.001);
        assert!((pcm32_to_f32(1073741824) - 0.5).abs() < 0.001);
        // A 16-bit stereo frame: left full-scale, right silent -> mono half.
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&32767i16.to_le_bytes());
        bytes.extend_from_slice(&0i16.to_le_bytes());
        let mono = decode_pcm_mono(&bytes, 16, 2).unwrap();
        assert_eq!(mono.len(), 1);
        assert!((mono[0] - 0.5).abs() < 0.01, "got {}", mono[0]);
        // A 24-bit mono sample at half scale.
        let raw: i32 = 4194304;
        let bytes = raw.to_le_bytes()[..3].to_vec();
        let mono = decode_pcm_mono(&bytes, 24, 1).unwrap();
        assert!((mono[0] - 0.5).abs() < 0.001);
        // An unsupported width decodes to nothing (UnsupportedFormat upstream).
        assert!(decode_pcm_mono(&[0u8; 8], 8, 1).is_none());
        assert!(decode_pcm_mono(&[0u8; 8], 64, 1).is_none());
    }

    /// S7 (#193): the decode path the capture loop uses — bytes plus mix format
    /// into mono samples — decodes PCM16/24/32 and float to the right level.
    /// A wiring regression back to reading PCM as float fails here, because
    /// the fixtures are integer bytes, not floats.
    #[test]
    fn the_shared_decode_path_reads_pcm_as_pcm_not_as_float() {
        let format = |bits: u16, valid: u16, channels: u16, sample_format: SampleFormat| MixFormat {
            sample_rate: 48000,
            channels,
            bits_per_sample: bits,
            valid_bits_per_sample: valid,
            format_tag: 1,
            sample_format,
        };
        // PCM16 stereo: left full-scale, right silent -> mono ~1/2.
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&32767i16.to_le_bytes());
        bytes.extend_from_slice(&0i16.to_le_bytes());
        let mono = decode_bytes_mono(&bytes, &format(16, 16, 2, SampleFormat::Pcm)).unwrap();
        assert!((mono[0] - 0.5).abs() < 0.01, "PCM16 got {}", mono[0]);
        // PCM24 mono at half scale.
        let raw: i32 = 4194304;
        let mono = decode_bytes_mono(&raw.to_le_bytes()[..3], &format(24, 24, 1, SampleFormat::Pcm)).unwrap();
        assert!((mono[0] - 0.5).abs() < 0.001, "PCM24 got {}", mono[0]);
        // PCM32 mono at half scale.
        let mono = decode_bytes_mono(&1073741824i32.to_le_bytes(), &format(32, 32, 1, SampleFormat::Pcm)).unwrap();
        assert!((mono[0] - 0.5).abs() < 0.001, "PCM32 got {}", mono[0]);
        // Float stereo at half scale either way.
        let mono = decode_bytes_mono(&[0.5f32.to_le_bytes(), 0.5f32.to_le_bytes()].concat(), &format(32, 32, 2, SampleFormat::Float)).unwrap();
        assert!((mono[0] - 0.5).abs() < 0.001, "float got {}", mono[0]);
        // Unknown format decodes to nothing (UnsupportedFormat upstream).
        assert!(decode_bytes_mono(&[0u8; 8], &format(32, 32, 1, SampleFormat::Other)).is_none());
    }

    /// S6: a 24-in-32 container delivers its valid bits left-justified; the
    /// decode reads exactly that level, without the padding noise.
    /// #880: a device whose own name is the placeholder gives nothing to repair, so listing it
    /// saves nothing.
    #[test]
    fn a_device_really_named_like_the_placeholder_is_left_alone() {
        use canvas_proto::audio::{AudioEndpoint, AudioEndpointState, AudioFlow, AudioSource};
        let pick = |name_hint: &str| AudioSource::Endpoint { id: "a".into(), flow: AudioFlow::Render, name_hint: name_hint.into() };
        let listed = [AudioEndpoint {
            id: "a".into(),
            flow: AudioFlow::Render,
            name: UNNAMED_DEVICE.into(),
            is_default: false,
            state: AudioEndpointState::Active,
        }];
        assert_eq!(healed_pick(&pick(UNNAMED_DEVICE), &listed), None);
        assert_eq!(healed_pick(&pick("a"), &listed), Some(pick(UNNAMED_DEVICE)));
    }

    #[test]
    fn valid_bits_inside_the_container_are_read_at_their_alignment() {
        // 24 valid bits, value at +0.5 of full scale, left-justified in a
        // 32-bit container, low padding byte set: exact decode, not the
        // container read as a plain 32-bit sample.
        let container: i32 = (4194304i32 << 8) | 0xFF;
        let format = MixFormat { sample_rate: 48000, channels: 1, bits_per_sample: 32, valid_bits_per_sample: 24, format_tag: 65534, sample_format: SampleFormat::Pcm };
        let mono = decode_bytes_mono(&container.to_le_bytes(), &format).unwrap();
        assert!((mono[0] - 0.5).abs() < 1e-9, "24-in-32 got {}", mono[0]);
        // A zero valid-bits field reads as the container width.
        let packed = decode_pcm_mono_valid(&container.to_le_bytes(), 32, 32, 1).unwrap();
        assert!((packed[0] - 0.5).abs() < 0.001, "packed 32 got {}", packed[0]);
    }

    /// S4: resolve_from treats a non-Active pinned endpoint as missing, the
    /// same way the fake and WASAPI resolve now.
    #[test]
    fn a_pinned_endpoint_that_is_not_active_falls_back_to_the_default() {
        use canvas_proto::audio::{AudioEndpoint, AudioEndpointState, AudioFlow, AudioSource};
        let endpoints = vec![
            AudioEndpoint { id: "speakers-id".into(), flow: AudioFlow::Render, name: "Speakers".into(), is_default: true, state: AudioEndpointState::Active },
            AudioEndpoint { id: "mic-id".into(), flow: AudioFlow::Capture, name: "Microphone".into(), is_default: false, state: AudioEndpointState::NotConnected },
        ];
        let requested = AudioSource::Endpoint { id: "mic-id".into(), flow: AudioFlow::Capture, name_hint: "Microphone".into() };
        let resolved = resolve_from(&endpoints, &requested);
        assert_eq!(resolved.fallback, Some(canvas_proto::audio::AudioFallback::PickedMissing));
        assert_eq!(resolved.endpoint_id.as_deref(), Some("speakers-id"));
    }

    /// S5/N1 through the fake (which now models the WASAPI enumeration cache):
    /// an unplugged pinned device stays resolved from the stale cache until a
    /// device event invalidates it, after which the same resolve falls back
    /// to the default render — with no `GET /audio/sources` (no `enumerate`)
    /// in between.
    #[test]
    fn an_unplugged_pinned_device_falls_back_after_the_cache_is_invalidated() {
        use canvas_proto::audio::{AudioEndpoint, AudioEndpointState, AudioFlow, AudioSource};
        let speakers = AudioEndpoint { id: "speakers-id".into(), flow: AudioFlow::Render, name: "Speakers".into(), is_default: true, state: AudioEndpointState::Active };
        let mic = AudioEndpoint { id: "mic-id".into(), flow: AudioFlow::Capture, name: "Microphone".into(), is_default: false, state: AudioEndpointState::Active };
        let fake = FakeBackend::with_endpoints(vec![speakers.clone(), mic.clone()]);
        let requested = AudioSource::Endpoint { id: "mic-id".into(), flow: AudioFlow::Capture, name_hint: "Microphone".into() };
        // Prime the cache, as `GET /audio/sources` does.
        let listed = fake.enumerate();
        assert_eq!(listed.len(), 2);
        assert_eq!(fake.resolve(&requested).endpoint_id.as_deref(), Some("mic-id"));
        // The mic is unplugged: the OS list changes, the cache does not.
        fake.set_endpoints(vec![speakers.clone()]);
        let stale = fake.resolve(&requested);
        assert_eq!(stale.endpoint_id.as_deref(), Some("mic-id"), "before any event the stale cache still names the mic");
        assert_eq!(stale.fallback, None);
        // A pinned-device event invalidates the cache; the next resolve
        // re-enumerates (here: the fake's cheap enumeration, modelling the
        // capture thread) and falls back to the default render.
        fake.note_backend_event(&BackendEvent::PinnedDeviceChanged { id: "mic-id".into() });
        let fresh = fake.resolve(&requested);
        assert_eq!(fresh.endpoint_id.as_deref(), Some("speakers-id"), "after invalidation the pinned mic falls back to the default render");
        assert_eq!(fresh.fallback, Some(canvas_proto::audio::AudioFallback::PickedMissing));
    }

    /// N3: the watched ids are the requested pick *and* the resolved
    /// endpoint, so rewriting them from a fallback re-resolve makes the
    /// fallback device's removal visible (and the pick's return, too).
    /// With only the requested id watched, removing the fallback render
    /// would post no event and the capture would read a dead endpoint.
    #[test]
    fn the_pinned_id_is_the_requested_pick() {
        use canvas_proto::audio::{AudioSource, ResolvedAudioSource};
        let resolved = ResolvedAudioSource {
            requested: AudioSource::Endpoint { id: "mic-id".into(), flow: canvas_proto::audio::AudioFlow::Capture, name_hint: "Microphone".into() },
            endpoint_id: Some("speakers-id".into()),
            name: Some("Speakers".into()),
            flow: Some(canvas_proto::audio::AudioFlow::Render),
            fallback: Some(canvas_proto::audio::AudioFallback::PickedMissing),
        };
        assert_eq!(pinned_id_for_resolved(&resolved).as_deref(), Some("mic-id"));
        assert_eq!(pinned_ids_for_resolved(&resolved), vec!["mic-id".to_string(), "speakers-id".to_string()]);
        let follow = ResolvedAudioSource { requested: AudioSource::FollowDefault, ..resolved };
        assert_eq!(pinned_id_for_resolved(&follow), None);
        assert_eq!(pinned_ids_for_resolved(&follow), vec!["speakers-id".to_string()]);
    }

    /// The sample rate from the mix format moves the band edges.
    #[test]
    fn the_sample_rate_moves_the_band_edges() {
        let centers = band_centers();
        // A 440 Hz tone at 22.05 kHz must land in the 440 Hz band, and at
        // 48 kHz in the same band: the rate is what the samples came in at.
        for rate in [22050u32, 44100, 48000] {
            let n = FFT_SIZE;
            let samples: Vec<f32> = (0..n)
                .map(|i| {
                    let t = i as f32 / rate as f32;
                    (2.0 * std::f32::consts::PI * 440.0 * t).sin()
                })
                .collect();
            let mags = magnitudes_with_rate(&samples, &centers, rate);
            let expected = nearest_band(&centers, 440.0);
            let largest = mags
                .iter()
                .enumerate()
                .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
                .map(|(i, _)| i)
                .unwrap();
            assert_eq!(largest, expected, "at {rate} Hz band {expected} should be largest, got {largest}");
            assert!(mags[expected] > 0.5, "at {rate} Hz the band should be strong, got {}", mags[expected]);
        }
        // The edges themselves move: the same samples read at the wrong rate
        // put the tone in a different band (440 Hz at 22.05 kHz reads as
        // about 957 Hz at 48 kHz), so the rate has to be the mix format's own.
        let samples: Vec<f32> = (0..FFT_SIZE)
            .map(|i| {
                let t = i as f32 / 22050.0;
                (2.0 * std::f32::consts::PI * 440.0 * t).sin()
            })
            .collect();
        let at_own_rate = magnitudes_with_rate(&samples, &centers, 22050);
        let at_wrong_rate = magnitudes_with_rate(&samples, &centers, 48000);
        let own = at_own_rate.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal)).map(|(i, _)| i).unwrap();
        let wrong = at_wrong_rate.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal)).map(|(i, _)| i).unwrap();
        assert_eq!(own, nearest_band(&centers, 440.0));
        assert_ne!(wrong, own, "reading 22.05 kHz samples at 48 kHz must move the tone's band");
    }

    #[test]
    fn peak_db_is_floored_and_never_nan() {
        assert_eq!(peak_db(None), None);
        assert_eq!(peak_db(Some(0.0)), Some(canvas_proto::consts::AUDIO_DB_FLOOR));
        assert_eq!(peak_db(Some(f32::NAN)), Some(canvas_proto::consts::AUDIO_DB_FLOOR));
        assert_eq!(peak_db(Some(f32::INFINITY)), Some(canvas_proto::consts::AUDIO_DB_FLOOR));
        let db = peak_db(Some(0.5)).unwrap();
        assert!((db - (-6.02)).abs() < 0.1, "got {db}");
        assert_eq!(peak_db(Some(1e-9)), Some(canvas_proto::consts::AUDIO_DB_FLOOR));
    }


    #[test]
    fn the_watch_warns_when_no_packet_arrives() {
        let start = std::time::Instant::now();
        let mut watch = SilenceWatch::new(start);
        assert!(
            watch.warning(at(start, 9)).is_none(),
            "the warning waits for the full ten seconds"
        );
        assert_eq!(watch.warning(at(start, 10)), Some(NO_PACKET_WARNING));
    }

    #[test]
    fn the_watch_warns_when_only_silent_packets_arrive() {
        let start = std::time::Instant::now();
        let mut watch = SilenceWatch::new(start);
        // A silent packet every second: the capture hears something, but no sound.
        for second in 1..=5 {
            watch.packet(at(start, second), 0.0);
        }
        assert!(
            watch.warning(at(start, 5)).is_none(),
            "the packets are still arriving"
        );
        assert_eq!(watch.warning(at(start, 10)), Some(SILENT_WARNING));
    }

    #[test]
    fn the_watch_is_rate_limited() {
        let start = std::time::Instant::now();
        let mut watch = SilenceWatch::new(start);
        assert_eq!(watch.warning(at(start, 10)), Some(NO_PACKET_WARNING));
        assert!(
            watch.warning(at(start, 15)).is_none(),
            "the warning waits for the next window"
        );
        assert_eq!(watch.warning(at(start, 20)), Some(NO_PACKET_WARNING));
    }

    #[test]
    fn a_sound_starts_the_quiet_window_again() {
        let start = std::time::Instant::now();
        let mut watch = SilenceWatch::new(start);
        // Nine seconds of nothing: the warning is not due yet.
        assert!(watch.warning(at(start, 9)).is_none());
        // A sound at the ninth second: the quiet window starts again there.
        watch.packet(at(start, 9), 0.5);
        assert!(
            watch.warning(at(start, 18)).is_none(),
            "the sound reset the quiet window"
        );
        // Ten seconds after the sound the window is over again.
        assert_eq!(watch.warning(at(start, 19)), Some(NO_PACKET_WARNING));
    }

    #[test]
    fn a_published_spectrum_holds_for_a_short_pause_and_expires_to_zero_magnitudes() {
        use std::time::{Duration, Instant};
        let shared = Shared::new();
        let loud_samples: Vec<f32> = (0..FFT_SIZE)
            .map(|i| (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / SAMPLE_RATE as f32).sin() * 0.1)
            .collect();
        let spectrum = Arc::new(spectrum_from_samples_at(&loud_samples, SAMPLE_RATE));
        let t0 = Instant::now();
        shared.publish_at(Arc::clone(&spectrum), t0);
        assert_eq!(
            shared.latest_at(t0).expect("the published spectrum").magnitudes,
            spectrum.magnitudes,
            "sound is heard at once"
        );
        assert_eq!(
            shared.latest_at(t0 + SPECTRUM_MAX_AGE / 2).expect("held").magnitudes,
            spectrum.magnitudes,
            "a pause between two beats looks as it did before"
        );
        let quiet = shared.latest_at(t0 + SPECTRUM_MAX_AGE).expect("silence");
        assert_eq!(quiet.centers_hz, spectrum.centers_hz);
        assert!(
            quiet.magnitudes.iter().all(|m| *m == 0.0),
            "after the hold the levels are zero magnitudes: {:?}",
            quiet.magnitudes
        );
        // A new sound publishes again and wakes it up.
        let back = t0 + SPECTRUM_MAX_AGE + Duration::from_millis(500);
        shared.publish_at(Arc::clone(&spectrum), back);
        assert_eq!(shared.latest_at(back).expect("back").magnitudes, spectrum.magnitudes);
    }

    #[test]
    fn a_failed_capture_reports_silence_before_the_hold_expires() {
        use std::time::{Duration, Instant};
        let shared = Shared::new();
        let loud_samples: Vec<f32> = (0..FFT_SIZE)
            .map(|i| (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / SAMPLE_RATE as f32).sin() * 0.1)
            .collect();
        let spectrum = Arc::new(spectrum_from_samples_at(&loud_samples, SAMPLE_RATE));
        let t0 = Instant::now();
        shared.publish_at(spectrum, t0);
        shared.mark_failed();
        let quiet = shared.latest_at(t0 + Duration::from_millis(1)).expect("silence");
        assert!(
            quiet.magnitudes.iter().all(|m| *m == 0.0),
            "a device that went away leaves zero magnitudes: {:?}",
            quiet.magnitudes
        );
    }

    #[test]
    fn silence_is_published_on_the_interval_after_the_hold() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        assert!(!silence_publish_due(t0, t0, t0 + SPECTRUM_MAX_AGE / 2), "hold not over");
        let recent_publish = t0 + SPECTRUM_MAX_AGE - SPECTRUM_PUBLISH_EVERY / 2;
        assert!(
            !silence_publish_due(recent_publish, t0, t0 + SPECTRUM_MAX_AGE),
            "the publish interval has not passed yet"
        );
        assert!(silence_publish_due(t0, t0, t0 + SPECTRUM_MAX_AGE), "both passed");
        let published = t0 + Duration::from_millis(5);
        assert!(!silence_publish_due(published, t0, t0 + SPECTRUM_PUBLISH_EVERY), "just published");
    }

    #[test]
    fn publishing_silence_updates_both_the_shared_spectrum_and_the_bands() {
        use std::time::Instant;
        let shared = Shared::new();
        let snapshot = std::sync::Arc::new(std::sync::Mutex::new(CaptureSnapshot {
            status: canvas_proto::audio::AudioTestStatus::Live,
            peak: Some(0.5),
            ..CaptureSnapshot::default()
        }));
        let t0 = Instant::now();
        publish_spectrum(&shared, &snapshot, &[], SAMPLE_RATE, t0);
        let snap = snapshot.lock().unwrap().clone();
        assert_eq!(snap.status, canvas_proto::audio::AudioTestStatus::Silent, "the audio test says so");
        assert_eq!(snap.peak, Some(0.0), "the meter falls");
        let bands = snap.bands;
        assert_eq!(bands.len(), BAND_COUNT);
        assert!(bands.iter().all(|b| *b == 0.0), "silent bands: {bands:?}");
        let published = shared.latest_at(t0).expect("a silent spectrum is published");
        assert!(published.magnitudes.iter().all(|m| *m == 0.0));
    }

    #[test]
    fn cached_fft_matches_previous_magnitudes() {
        let centers = band_centers();
        let samples: Vec<f32> = (0..FFT_SIZE)
            .map(|i| {
                let t = i as f32 / SAMPLE_RATE as f32;
                0.6 * (2.0 * std::f32::consts::PI * 440.0 * t).sin()
                    + 0.3 * (2.0 * std::f32::consts::PI * 1000.0 * t).sin()
                    + 0.1 * (2.0 * std::f32::consts::PI * 4000.0 * t).sin()
            })
            .collect();

        // Reference computation matching the original uncached FftPlanner path.
        let size = samples.len().next_power_of_two().max(64);
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(size);
        let mut buffer: Vec<Complex<f32>> = samples.iter().map(|s| Complex::new(*s, 0.0)).collect();
        buffer.resize(size, Complex::new(0.0, 0.0));
        for (i, c) in buffer.iter_mut().enumerate() {
            let w = 0.5 * (1.0 - (2.0 * std::f32::consts::PI * i as f32 / size as f32).cos());
            c.re *= w;
            c.im *= 0.0;
        }
        fft.process(&mut buffer);
        let bin_hz = SAMPLE_RATE as f32 / size as f32;
        let half = size / 2;
        let gain = size as f32 * 0.25;
        let mut edges = Vec::with_capacity(centers.len() + 1);
        edges.push(0.0f32);
        for pair in centers.windows(2) {
            edges.push((pair[0] + pair[1]) / 2.0);
        }
        edges.push(f32::INFINITY);
        let reference: Vec<f32> = (0..centers.len())
            .map(|index| {
                let (low, high) = (edges[index], edges[index + 1]);
                let mut peak = 0.0f32;
                for (bin, value) in buffer.iter().enumerate().take(half).skip(1) {
                    let hz = bin as f32 * bin_hz;
                    if hz >= low && hz < high {
                        peak = peak.max(value.norm());
                    }
                }
                db_mapped(peak / gain)
            })
            .collect();

        let got = magnitudes_with_rate(&samples, &centers, SAMPLE_RATE);
        assert_eq!(got.len(), reference.len());
        for (i, (a, b)) in got.iter().zip(reference.iter()).enumerate() {
            assert!(
                (a - b).abs() < 1e-5,
                "band {i}: got {a}, expected {b} (diff {})",
                (a - b).abs()
            );
        }
    }
}
