//! Audio Spectrum: one bar per audio band, colored by a gradient.

use crate::color::{mix, to_linear, Rgb, WHITE};
use crate::props_util as p;
use crate::schema::SchemaBuilder;
use canvas_proto::traits::AudioSpectrum as Spectrum;
use canvas_proto::{Canvas, Effect, Inputs, PropertySchema, Props, StripRead};

/// Current property key for Peak Hold (forward scale: 0 drops at once, 100 holds longest).
pub const PEAK_HOLD_KEY: &str = "peak_linger";

/// Legacy property key for Peak Hold (backward scale: 0 held forever, 100 dropped at once).
/// Kept readable so saved scenes, defaults, presets, and stacks look unchanged without a
/// migration of saved files.
pub const LEGACY_PEAK_HOLD_KEY: &str = "peak_hold";

/// Converts a legacy backward `peak_hold` value (0..100) to the forward `peak_linger` scale.
pub fn legacy_peak_hold_to_linger(old: f64) -> f64 {
    100.0 - old.clamp(0.0, 100.0)
}

/// Replaces a legacy `peak_hold` entry in `props` with `peak_linger` when `peak_linger` is not
/// already present. Leaves files on disk untouched.
pub fn normalize_legacy_props(props: &mut Props) {
    if let Some(old) = props.remove(LEGACY_PEAK_HOLD_KEY) {
        if !props.contains_key(PEAK_HOLD_KEY) {
            if let canvas_proto::PropValue::Number(v) = old {
                if v.is_finite() {
                    props.insert(
                        PEAK_HOLD_KEY.to_string(),
                        canvas_proto::PropValue::Number(legacy_peak_hold_to_linger(v)),
                    );
                }
            }
        }
    }
}

/// The Audio Spectrum effect.
pub struct AudioSpectrum {
    schema: PropertySchema,
    low: Rgb,
    high: Rgb,
    sensitivity: f32,
    decay: f32,
    /// How long the peak marker lingers, 0..1 (higher holds longer).
    peak_hold: f32,
    /// The smoothed magnitude of each band.
    levels: Vec<f32>,
    /// The highest level each band has reached, and how fast it falls.
    peaks: Vec<f32>,
}

impl AudioSpectrum {
    pub fn schema() -> PropertySchema {
        SchemaBuilder::new(
            "audio_spectrum",
            "Audio Spectrum",
            "One bar per audio band, colored by a gradient.",
        )
        .needs_audio()
        .color("color_low", "Low Color", "#6000fc")
        .color("color_high", "High Color", "#00ff9c")
        .number("sensitivity", "Sensitivity", 0.0, 500.0, 1.0, 100.0)
        .number("decay", "Decay", 0.0, 100.0, 1.0, 40.0)
        .number(PEAK_HOLD_KEY, "Peak Hold", 0.0, 100.0, 1.0, 70.0)
        .preset(
            "Neon",
            vec![
                ("color_low", color_kind("#ff00a0")),
                ("color_high", color_kind("#00fff0")),
            ],
        )
        .preset(
            "Warm",
            vec![
                ("color_low", color_kind("#ff5e00")),
                ("color_high", color_kind("#ffe600")),
            ],
        )
        .preset(
            "Punchy",
            vec![("sensitivity", number_kind(250.0)), ("decay", number_kind(15.0))],
        )
        // The tile feeds the effect a spectrum that moves once per loop. At the defaults the bars
        // clip; a higher sensitivity and a faster decay show them rise and fall.
        .thumbnail(crate::schema::recipe(2.0, 2.0, 6, vec![("sensitivity", crate::schema::num(250.0)), ("decay", crate::schema::num(30.0))]))
        .build()
    }

    pub fn new() -> Self {
        let schema = Self::schema();
        let mut e = Self {
            schema,
            low: [0.0; 3],
            high: [0.0; 3],
            sensitivity: 1.0,
            decay: 0.4,
            peak_hold: 0.7,
            levels: Vec::new(),
            peaks: Vec::new(),
        };
        e.init(&e.schema.defaults());
        e
    }
}

impl Default for AudioSpectrum {
    fn default() -> Self {
        Self::new()
    }
}

/// The factory the registry uses.
pub fn create() -> Box<dyn Effect> {
    Box::new(AudioSpectrum::new())
}

impl Effect for AudioSpectrum {
    fn schema(&self) -> PropertySchema {
        self.schema.clone()
    }

    fn init(&mut self, props: &Props) {
        self.low = to_linear(p::color(&self.schema, props, "color_low"));
        self.high = to_linear(p::color(&self.schema, props, "color_high"));
        self.sensitivity = p::number(&self.schema, props, "sensitivity") as f32 / 100.0;
        self.decay = p::number(&self.schema, props, "decay") as f32 / 100.0;
        let hold = if props.contains_key(PEAK_HOLD_KEY) {
            p::number(&self.schema, props, PEAK_HOLD_KEY)
        } else {
            match props.get(LEGACY_PEAK_HOLD_KEY) {
                Some(canvas_proto::PropValue::Number(old)) if old.is_finite() => {
                    legacy_peak_hold_to_linger(*old)
                }
                _ => p::number(&self.schema, props, PEAK_HOLD_KEY),
            }
        };
        self.peak_hold = hold as f32 / 100.0;
    }

    fn update(&mut self, dt: f32, canvas: &mut Canvas, inputs: &Inputs) {
        let spectrum: Option<std::sync::Arc<Spectrum>> = inputs.audio.clone();
        let Some(spectrum) = spectrum else {
            canvas.pixels.fill([0.0, 0.0, 0.0]);
            return;
        };
        let bands = spectrum.magnitudes.len().min(spectrum.centers_hz.len());
        if bands == 0 {
            canvas.pixels.fill([0.0, 0.0, 0.0]);
            return;
        }
        if self.levels.len() != bands {
            self.levels = vec![0.0; bands];
            self.peaks = vec![0.0; bands];
        }

        // Smooth the magnitudes: a fast attack, a slow decay.
        let fall = (1.0 - self.decay.clamp(0.0, 0.99)).powf(dt.max(0.0) * 60.0);
        // The peak marker lingers longer as Peak Hold rises: 0 drops at once (0.01),
        // 100 holds without falling (1.0). Default 70 matches the old default 30 (0.70).
        let peak_fall = self.peak_hold.clamp(0.01, 1.0).powf(dt.max(0.0) * 60.0);
        for i in 0..bands {
            let raw = (spectrum.magnitudes[i] * self.sensitivity).clamp(0.0, 1.0);
            let level = &mut self.levels[i];
            if raw >= *level {
                *level = raw;
            } else {
                *level *= fall.max(0.0);
            }
            let peak = &mut self.peaks[i];
            if *level > *peak {
                *peak = *level;
            } else {
                *peak *= peak_fall.max(0.0);
            }
        }

        // One vertical bar per band, spread across the full canvas width with no gaps or
        // overlap, on a cleared canvas: the engine hands the canvas back as the last frame
        // left it, so a bar that fell would otherwise stay painted.
        canvas.pixels.fill([0.0, 0.0, 0.0]);
        let n = canvas.width as usize;
        for b in 0..bands {
            let level = self.levels[b];
            let x0 = b * n / bands;
            let x1 = (b + 1) * n / bands;
            let color = mix(self.low, self.high, b as f32 / (bands.max(1) - 1).max(1) as f32);
            let h = (level * canvas.height as f32).round() as u32;
            for x in x0..x1 {
                for y in (canvas.height - h)..canvas.height {
                    let i = (y as usize) * n + x;
                    canvas.pixels[i] = color;
                }
            }
            // The peak marker, a brighter line at the top of the bar.
            let peak_y = (self.peaks[b] * canvas.height as f32).round() as u32;
            if peak_y > 0 && peak_y <= canvas.height {
                for x in x0..x1 {
                    let y = canvas.height - peak_y;
                    let i = (y as usize) * n + x;
                    canvas.pixels[i] = WHITE;
                }
            }
        }
    }

    /// A bar grows upward from the bottom, so a strip LED at mid-height reads black until the
    /// bar passes it (#400). The LED reads its whole column instead: the bar's height becomes
    /// the level it shows, and a quiet band is dim rather than dark.
    fn strip_read(&self) -> StripRead {
        StripRead::Column
    }
}

fn number_kind(n: f64) -> canvas_proto::PropKind {
    canvas_proto::PropKind::Number { min: 0.0, max: 500.0, step: 1.0, default: n }
}

fn color_kind(s: &str) -> canvas_proto::PropKind {
    canvas_proto::PropKind::Color {
        default: s.parse().unwrap_or(canvas_proto::Rgb8::BLACK),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// A spectrum with one band peaking at 1 kHz.
    ///
    /// The centers are log-spaced from 60 Hz to 16 kHz over 32 bands, the usual audio
    /// layout. The band whose centre is closest to 1 kHz is the loud one.
    fn spectrum_peaking_at_1khz() -> Arc<Spectrum> {
        let centers: Vec<f32> = (0..32).map(|i| 60.0 * 2f32.powf(i as f32 / 4.0)).collect();
        let loudest = centers
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                (*a - 1000.0)
                    .abs()
                    .partial_cmp(&(*b - 1000.0).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|(i, _)| i)
            .unwrap_or(0);
        let magnitudes: Vec<f32> = (0..32)
            .map(|i| if i == loudest { 1.0 } else { 0.02 })
            .collect();
        Arc::new(Spectrum { centers_hz: centers, magnitudes })
    }

    #[test]
    fn the_schema_asks_for_the_audio() {
        assert!(AudioSpectrum::schema().needs.audio);
        assert!(!AudioSpectrum::schema().needs.screen);
    }

    /// The band index whose centre is closest to 1 kHz.
    fn band_at_1khz() -> usize {
        let centers: Vec<f32> = (0..32).map(|i| 60.0 * 2f32.powf(i as f32 / 4.0)).collect();
        centers
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                (*a - 1000.0)
                    .abs()
                    .partial_cmp(&(*b - 1000.0).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|(i, _)| i)
            .unwrap_or(0)
    }

    #[test]
    fn the_tallest_bar_is_the_loudest_band() {
        let mut e = AudioSpectrum::new();
        let mut canvas = Canvas::new(160, 100);
        let inputs = Inputs {
            audio: Some(spectrum_peaking_at_1khz()),
            ..Inputs::default()
        };
        // Several frames so the smoothing settles.
        for _ in 0..10 {
            e.update(1.0 / 30.0, &mut canvas, &inputs);
        }
        // Find the tallest column. The bars grow upwards from the bottom of the
        // canvas, so the bar's height is the number of lit pixels at the bottom of
        // the column.
        let mut best_x = 0;
        let mut best_h = 0u32;
        for x in 0..canvas.width {
            let h = (0..canvas.height)
                .rev()
                .take_while(|y| canvas.get(x, *y).iter().any(|v| *v > 0.01))
                .count() as u32;
            if h > best_h {
                best_h = h;
                best_x = x;
            }
        }
        assert!(best_h > 50, "no bar was drawn: best_h={best_h} at x={best_x} of {}x{}", canvas.width, canvas.height);
        // The tallest bar must be the 1 kHz band.
        let band = best_x / (canvas.width / 32).max(1);
        assert_eq!(
            band, band_at_1khz() as u32,
            "the tallest bar is in band {band}, not the 1 kHz band"
        );
    }

    #[test]
    fn no_audio_gives_black() {
        let mut e = AudioSpectrum::new();
        let mut canvas = Canvas::new(32, 32);
        canvas.pixels.fill([1.0, 1.0, 1.0]);
        e.update(1.0 / 30.0, &mut canvas, &Inputs::default());
        assert!(canvas.pixels.iter().all(|p| p == &[0.0, 0.0, 0.0]));
    }

    #[test]
    fn the_peak_marker_lingers_above_the_bar() {
        let mut e = AudioSpectrum::new();
        let mut canvas = Canvas::new(160, 100);
        let inputs = Inputs {
            audio: Some(spectrum_peaking_at_1khz()),
            ..Inputs::default()
        };
        for _ in 0..10 {
            e.update(1.0 / 30.0, &mut canvas, &inputs);
        }
        // The peak marker is a white line at the top of the loudest bar.
        let mut white_rows = 0;
        for y in 0..canvas.height {
            if canvas.get(85, y).iter().all(|v| *v > 0.9) {
                white_rows += 1;
            }
        }
        assert!(white_rows >= 1, "no peak marker was drawn");
    }

    #[test]
    fn output_stays_in_range() {
        let mut e = AudioSpectrum::new();
        let mut canvas = Canvas::new(64, 40);
        let inputs = Inputs {
            audio: Some(spectrum_peaking_at_1khz()),
            ..Inputs::default()
        };
        for _ in 0..120 {
            e.update(1.0 / 30.0, &mut canvas, &inputs);
        }
        for p in canvas.pixels.iter() {
            for v in p {
                assert!((0.0..=1.0).contains(v), "{p:?}");
            }
        }
    }

    fn peak_row(canvas: &Canvas, x: u32) -> u32 {
        (0..canvas.height)
            .rev()
            .take_while(|y| canvas.get(x, *y).iter().any(|v| *v > 0.01))
            .count() as u32
    }

    fn peak_height_after_drop(peak_key: &str, value: f64, frames_silent: usize) -> u32 {
        let mut e = AudioSpectrum::new();
        let mut props = e.schema().defaults();
        props.insert(peak_key.to_string(), canvas_proto::PropValue::Number(value));
        e.init(&props);

        let loud = Arc::new(Spectrum {
            centers_hz: (0..32).map(|i| 60.0 * 2f32.powf(i as f32 / 4.0)).collect(),
            magnitudes: vec![1.0; 32],
        });
        let quiet = Arc::new(Spectrum {
            centers_hz: (0..32).map(|i| 60.0 * 2f32.powf(i as f32 / 4.0)).collect(),
            magnitudes: vec![0.0; 32],
        });
        let mut canvas = Canvas::new(160, 100);
        e.update(1.0 / 30.0, &mut canvas, &Inputs { audio: Some(loud), ..Inputs::default() });
        for _ in 0..frames_silent {
            e.update(
                1.0 / 30.0,
                &mut canvas,
                &Inputs { audio: Some(quiet.clone()), ..Inputs::default() },
            );
        }
        // The peak marker is a white pixel drawn at `canvas.height - peak_y`.
        (0..canvas.height)
            .find(|y| canvas.get(2, *y).iter().all(|v| *v > 0.9))
            .map(|y| canvas.height - y)
            .unwrap_or(0)
    }

    #[test]
    fn bars_cover_the_full_width_without_gaps_or_overlap() {
        let bands = 32usize;
        let centers: Vec<f32> = (0..bands).map(|i| 60.0 * 2f32.powf(i as f32 / 4.0)).collect();
        let all_loud = Inputs {
            audio: Some(Arc::new(Spectrum { centers_hz: centers.clone(), magnitudes: vec![1.0; bands] })),
            ..Inputs::default()
        };
        for width in [1u32, 10, 31, 32, 33, 63, 80, 100, 160] {
            let mut e = AudioSpectrum::new();
            let mut canvas = Canvas::new(width, 20);
            e.update(1.0 / 30.0, &mut canvas, &all_loud);
            let dark_cols: Vec<u32> = (0..width)
                .filter(|x| peak_row(&canvas, *x) == 0)
                .collect();
            assert!(
                dark_cols.is_empty(),
                "width={width}: columns stayed dark: {dark_cols:?}"
            );
            assert!(
                peak_row(&canvas, width - 1) > 0,
                "width={width}: last column was dark"
            );

            // Check no overlap and no gap across bands: each column is painted by exactly one band.
            let mut painted_by = vec![0usize; width as usize];
            for b in 0..bands {
                let mut e = AudioSpectrum::new();
                let mut magnitudes = vec![0.0; bands];
                magnitudes[b] = 1.0;
                let mut canvas = Canvas::new(width, 20);
                let inputs = Inputs {
                    audio: Some(Arc::new(Spectrum { centers_hz: centers.clone(), magnitudes })),
                    ..Inputs::default()
                };
                e.update(1.0 / 30.0, &mut canvas, &inputs);
                for x in 0..width {
                    if peak_row(&canvas, x) > 0 {
                        painted_by[x as usize] += 1;
                    }
                }
            }
            assert!(
                painted_by.iter().all(|c| *c == 1),
                "width={width}: expected every column painted by exactly 1 band, got {painted_by:?}"
            );
        }
    }

    #[test]
    fn higher_peak_hold_keeps_the_peak_longer() {
        let p0 = peak_height_after_drop(PEAK_HOLD_KEY, 0.0, 1);
        let p30 = peak_height_after_drop(PEAK_HOLD_KEY, 30.0, 1);
        let p70 = peak_height_after_drop(PEAK_HOLD_KEY, 70.0, 1);
        let p100 = peak_height_after_drop(PEAK_HOLD_KEY, 100.0, 1);
        assert!(
            p0 < p30 && p30 < p70 && p70 < p100,
            "higher peak hold must linger longer: p0={p0}, p30={p30}, p70={p70}, p100={p100}"
        );
        assert_eq!(p0, 0, "peak_linger=0 drops right away");
        assert_eq!(
            peak_height_after_drop(PEAK_HOLD_KEY, 100.0, 6),
            100,
            "peak_linger=100 holds at the top"
        );
    }

    #[test]
    fn legacy_peak_hold_matches_old_scale_and_default_is_unchanged() {
        let loud = Arc::new(Spectrum {
            centers_hz: (0..32).map(|i| 60.0 * 2f32.powf(i as f32 / 4.0)).collect(),
            magnitudes: vec![1.0; 32],
        });
        let quiet = Arc::new(Spectrum {
            centers_hz: (0..32).map(|i| 60.0 * 2f32.powf(i as f32 / 4.0)).collect(),
            magnitudes: vec![0.0; 32],
        });
        // Every old integer value matches the inverted new value, and default 70 matches old 30.
        for old_val in [0.0, 1.0, 30.0, 50.0, 70.0, 99.0, 100.0] {
            let new_val = 100.0 - old_val;
            let mut legacy = AudioSpectrum::new();
            let mut legacy_props = Props::new();
            legacy_props.insert(LEGACY_PEAK_HOLD_KEY.into(), canvas_proto::PropValue::Number(old_val));
            legacy.init(&legacy_props);

            let mut current = AudioSpectrum::new();
            let mut current_props = current.schema().defaults();
            current_props.insert(PEAK_HOLD_KEY.into(), canvas_proto::PropValue::Number(new_val));
            current.init(&current_props);

            let mut c_legacy = Canvas::new(160, 100);
            let mut c_current = Canvas::new(160, 100);
            for frame in 0..60 {
                let src = if frame % 20 < 5 { loud.clone() } else { quiet.clone() };
                let inputs = Inputs { audio: Some(src), ..Inputs::default() };
                legacy.update(1.0 / 30.0, &mut c_legacy, &inputs);
                current.update(1.0 / 30.0, &mut c_current, &inputs);
                assert_eq!(
                    c_legacy.pixels, c_current.pixels,
                    "old {old_val} vs new {new_val} differed at frame {frame}"
                );
            }
        }

        // The default (70) matches the pre-fix default (legacy 30) bit-for-bit on every frame.
        let mut old_default = AudioSpectrum::new();
        let mut old_props = Props::new();
        old_props.insert(LEGACY_PEAK_HOLD_KEY.into(), canvas_proto::PropValue::Number(30.0));
        old_default.init(&old_props);

        let mut new_default = AudioSpectrum::new();
        let mut c_old = Canvas::new(160, 100);
        let mut c_new = Canvas::new(160, 100);
        for frame in 0..60 {
            let src = if frame % 20 < 5 { loud.clone() } else { quiet.clone() };
            let inputs = Inputs { audio: Some(src), ..Inputs::default() };
            old_default.update(1.0 / 30.0, &mut c_old, &inputs);
            new_default.update(1.0 / 30.0, &mut c_new, &inputs);
            assert_eq!(c_old.pixels, c_new.pixels, "default differed at frame {frame}");
        }
    }

    #[test]
    fn peak_linger_wins_over_legacy_peak_hold() {
        let mut props = Props::new();
        props.insert(LEGACY_PEAK_HOLD_KEY.into(), canvas_proto::PropValue::Number(0.0)); // would hold at 100
        props.insert(PEAK_HOLD_KEY.into(), canvas_proto::PropValue::Number(0.0)); // drops at once
        let mut e = AudioSpectrum::new();
        e.init(&props);
        let loud = Arc::new(Spectrum {
            centers_hz: (0..32).map(|i| 60.0 * 2f32.powf(i as f32 / 4.0)).collect(),
            magnitudes: vec![1.0; 32],
        });
        let quiet = Arc::new(Spectrum {
            centers_hz: (0..32).map(|i| 60.0 * 2f32.powf(i as f32 / 4.0)).collect(),
            magnitudes: vec![0.0; 32],
        });
        let mut canvas = Canvas::new(160, 100);
        e.update(1.0 / 30.0, &mut canvas, &Inputs { audio: Some(loud), ..Inputs::default() });
        for _ in 0..6 {
            e.update(1.0 / 30.0, &mut canvas, &Inputs { audio: Some(quiet.clone()), ..Inputs::default() });
        }
        let peak = (0..canvas.height)
            .find(|y| canvas.get(2, *y).iter().all(|v| *v > 0.9))
            .map(|y| canvas.height - y)
            .unwrap_or(0);
        assert_eq!(peak, 0, "peak_linger must win over legacy peak_hold");
    }

    #[test]
    fn normalize_legacy_props_converts_only_when_new_key_is_absent() {
        let mut p = Props::new();
        p.insert(LEGACY_PEAK_HOLD_KEY.into(), canvas_proto::PropValue::Number(30.0));
        normalize_legacy_props(&mut p);
        assert_eq!(p.get(LEGACY_PEAK_HOLD_KEY), None);
        assert_eq!(p.get(PEAK_HOLD_KEY), Some(&canvas_proto::PropValue::Number(70.0)));

        let mut both = Props::new();
        both.insert(LEGACY_PEAK_HOLD_KEY.into(), canvas_proto::PropValue::Number(10.0));
        both.insert(PEAK_HOLD_KEY.into(), canvas_proto::PropValue::Number(25.0));
        normalize_legacy_props(&mut both);
        assert_eq!(both.get(LEGACY_PEAK_HOLD_KEY), None);
        assert_eq!(both.get(PEAK_HOLD_KEY), Some(&canvas_proto::PropValue::Number(25.0)));
    }
}
