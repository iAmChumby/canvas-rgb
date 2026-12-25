//! Patterns (0.16.0): a colour per LED, built on one kind of device, played identically by every
//! device of that kind in a group.
//!
//! A pattern is an effect whose id is [`PATTERN_ID_PREFIX`] + its name, so a group plays it
//! through the existing `Plays::Effect` and no new kind of `Plays` exists. The file
//! (`patterns.json`, [`PatternsFile`]) already has room for frames and motion: 0.16.0 writes one
//! frame and `{"type":"none"}`, and keeps every field it does not know, so a later version may add
//! fields and never has to change the meaning of one written here.

use crate::color::Rgb8;
use crate::scene::{Arrangement, LightId};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// The id prefix of a pattern, as `stack:` is for a stack.
pub const PATTERN_ID_PREFIX: &str = "pattern:";
/// The patterns file, beside the other config files.
pub const PATTERNS_FILE: &str = "patterns.json";
/// The `schema_version` of `patterns.json`. Fields are only ever added, so it stays 1.
pub const PATTERNS_SCHEMA: u32 = 1;
/// The longest a pattern's name may be, in characters, before the prefix.
pub const PATTERN_NAME_MAX: usize = 60;
/// The most LEDs a pattern may be built on (the largest zone the engine maps).
pub const PATTERN_LEDS_MAX: u32 = 4096;
/// The most frames a file may hold for one pattern. 0.16.0 writes one.
pub const PATTERN_FRAMES_MAX: usize = 256;

/// The fastest a pattern may spin, in turns per second, either direction (#468).
pub const SPIN_TURNS_MAX: f32 = 5.0;

/// A new pattern's spin speed when the owner turns Spin on: one lap every 4 seconds (#468).
pub const SPIN_TURNS_DEFAULT: f32 = 0.25;

/// The longest one frame may hold, in milliseconds (#468): ten minutes.
pub const PATTERN_HOLD_MS_MAX: u32 = 600_000;

/// The longest a transition between two frames may take, in milliseconds (#468).
pub const TRANSITION_MS_MAX: u32 = 60_000;

/// How a frame passes to the next (#468). An unknown kind reads as a cut.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum TransitionKind {
    /// The next frame replaces this one at the end of its hold.
    #[default]
    Cut,
    /// The colours blend (OKLab) from this frame into the next over the transition's `ms`.
    Fade,
}

/// The pace of a fade (#468), as After Effects' keyframe interpolation names them. An unknown
/// easing reads as linear.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum Easing {
    #[default]
    Linear,
    EaseInOut,
    EaseIn,
    EaseOut,
}

// A later version may add kinds and easings: an unknown word reads as the default (cut, linear)
// instead of failing the whole patterns file.
impl<'de> Deserialize<'de> for TransitionKind {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match String::deserialize(d)?.as_str() {
            "fade" => TransitionKind::Fade,
            _ => TransitionKind::Cut,
        })
    }
}

impl<'de> Deserialize<'de> for Easing {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match String::deserialize(d)?.as_str() {
            "ease_in_out" => Easing::EaseInOut,
            "ease_in" => Easing::EaseIn,
            "ease_out" => Easing::EaseOut,
            _ => Easing::Linear,
        })
    }
}

/// How a frame passes to the NEXT one (#468); for the last frame of a looping pattern, the next is
/// the first. `ms` is the time the passage takes, after the frame's `hold`; a cut ignores it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Transition {
    pub kind: TransitionKind,
    #[serde(default)]
    pub ms: u32,
    #[serde(default)]
    pub easing: Easing,
    /// Fields a later version wrote. Kept as they are (#913).
    #[serde(flatten)]
    #[ts(skip)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// How a pattern with more than one frame plays (#468). `None` on the pattern means loop. A pattern
/// whose [`Pattern::cycle_ms`] is 0 shows its first frame, still.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Playback {
    /// After the last frame, go back to the first (through the last frame's transition). When false,
    /// the last frame stays.
    #[serde(rename = "loop", default = "yes")]
    pub looping: bool,
    /// Fields a later version wrote. Kept as they are (#913).
    #[serde(flatten)]
    #[ts(skip)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

fn yes() -> bool {
    true
}

impl Default for Playback {
    fn default() -> Self {
        Self { looping: true, extra: Default::default() }
    }
}
/// The lit group of the editor's takeover.
pub const PATTERN_EDIT_GROUP: &str = "pattern-edit";
/// How bright the other lights are while the editor is open, in percent.
pub const PATTERN_EDIT_DIM_PERCENT: u8 = 20;

/// The cells of a grid pattern, for a later two-dimensional fit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GridSize {
    pub width: u32,
    pub height: u32,
    /// Fields a later version wrote. Kept as they are (#913).
    #[serde(flatten)]
    #[ts(skip)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// The kind of device a pattern was built on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct BuiltOn {
    pub led_count: u32,
    pub arrangement: Arrangement,
    /// The grid's size, for a grid pattern. `None` for every other arrangement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub grid: Option<GridSize>,
    /// Fields a later version wrote. Kept as they are (#913).
    #[serde(flatten)]
    #[ts(skip)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// One frame: a colour per LED, in position order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Frame {
    pub colors: Vec<Rgb8>,
    /// Milliseconds this frame holds. Unused in 0.16.0, which writes 0.
    #[serde(default)]
    pub hold: u32,
    /// How this frame passes to the next (#468). `None` is a cut, as every 0.16.0 frame reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub transition: Option<Transition>,
    /// Fields a later version wrote. Kept as they are.
    #[serde(flatten)]
    #[ts(skip)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// How the frames move. `{"type":"none"}` is the only value 0.16.0 writes; any other `type`, with
/// its fields, is kept and plays as none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Motion {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(flatten)]
    #[ts(skip)]
    pub params: serde_json::Map<String, serde_json::Value>,
}

impl Motion {
    /// No motion: the first frame stays.
    pub fn none() -> Self {
        Self { kind: "none".into(), params: serde_json::Map::new() }
    }

    pub fn is_none(&self) -> bool {
        self.kind == "none"
    }

    /// Spin (#468): the pattern turns along its LEDs at `turns_per_s` laps a second (negative turns
    /// the other way), written `{"type":"spin","turns_per_s":0.25}`. The speed is clamped to
    /// [`SPIN_TURNS_MAX`] either way; a speed that is not finite is 0. A daemon older than #468
    /// plays it as none, as it does any motion it does not know.
    pub fn spin(turns_per_s: f32) -> Self {
        let speed = if turns_per_s.is_finite() { turns_per_s.clamp(-SPIN_TURNS_MAX, SPIN_TURNS_MAX) } else { 0.0 };
        let mut params = serde_json::Map::new();
        params.insert("turns_per_s".into(), serde_json::Value::from(f64::from(speed)));
        Self { kind: "spin".into(), params }
    }

    /// The spin speed in turns per second, or `None` when this is not a spin or its speed is
    /// missing, not a number, not finite or past [`SPIN_TURNS_MAX`] (it then plays as none).
    pub fn as_spin(&self) -> Option<f32> {
        if self.kind != "spin" {
            return None;
        }
        let speed = self.params.get("turns_per_s")?.as_f64()? as f32;
        (speed.is_finite() && speed.abs() <= SPIN_TURNS_MAX).then_some(speed)
    }
}

impl Default for Motion {
    fn default() -> Self {
        Self::none()
    }
}

/// One pattern.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Pattern {
    /// [`PATTERN_ID_PREFIX`] + the name. A save never renames.
    pub id: String,
    /// Goes up by one with every saved change. A write names the `rev` it was made from as
    /// `expected_rev`, and a stale one is refused. The daemon sets it, so a `rev` in a written body
    /// is ignored; a document saved before revisions existed loads as `0` (see `crate::rev`).
    #[serde(default)]
    #[ts(as = "Option<u32>", optional)]
    pub rev: u64,
    pub built_on: BuiltOn,
    pub frames: Vec<Frame>,
    #[serde(default = "Motion::none")]
    pub motion: Motion,
    /// How the frames play (#468). `None` loops.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub playback: Option<Playback>,
    /// Fields a later version wrote. Kept as they are.
    #[serde(flatten)]
    #[ts(skip)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl Pattern {
    /// Whether the frames loop (#468): true unless `playback` says otherwise.
    pub fn looping(&self) -> bool {
        self.playback.as_ref().is_none_or(|p| p.looping)
    }

    /// One pass through the frames in milliseconds (#468): every hold, plus every fade's `ms`. The
    /// last frame's fade counts only when the pattern loops (it fades into the first). A cut takes no
    /// time. Saturates rather than overflowing.
    pub fn cycle_ms(&self) -> u64 {
        let n = self.frames.len();
        self.frames
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let fade = match &f.transition {
                    Some(Transition { kind: TransitionKind::Fade, ms, .. }) if i + 1 < n || self.looping() => *ms,
                    _ => 0,
                };
                u64::from(f.hold) + u64::from(fade)
            })
            .fold(0u64, u64::saturating_add)
    }
    /// The id without its prefix.
    pub fn name(&self) -> &str {
        self.id.strip_prefix(PATTERN_ID_PREFIX).unwrap_or(&self.id)
    }

    /// The frame 0.16.0 plays. [`validate_pattern`] guarantees there is one.
    ///
    /// # Panics
    /// On a pattern with no frames, which validation refuses.
    pub fn first_frame(&self) -> &Frame {
        &self.frames[0]
    }
}

/// `patterns.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PatternsFile {
    pub schema_version: u32,
    #[serde(default)]
    pub patterns: Vec<Pattern>,
    /// Fields a later version wrote. Kept as they are.
    #[serde(flatten)]
    #[ts(skip)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

impl Default for PatternsFile {
    fn default() -> Self {
        Self { schema_version: PATTERNS_SCHEMA, patterns: Vec::new(), extra: serde_json::Map::new() }
    }
}

/// Why a pattern is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatternError {
    /// The id does not start with [`PATTERN_ID_PREFIX`].
    BadId,
    NameEmpty,
    NameTooLong,
    NoFrames,
    TooManyFrames { count: usize },
    /// `built_on.led_count` is 0 or above [`PATTERN_LEDS_MAX`].
    LedCount { count: u32 },
    /// A frame's colours do not match `built_on.led_count`.
    FrameLength { frame: usize, found: usize, expected: usize },
    /// A frame holds longer than [`PATTERN_HOLD_MS_MAX`].
    HoldTooLong { frame: usize, ms: u32 },
    /// A frame's transition takes longer than [`TRANSITION_MS_MAX`].
    TransitionTooLong { frame: usize, ms: u32 },
}

impl std::fmt::Display for PatternError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PatternError::BadId => write!(f, "a pattern's id starts with \"{PATTERN_ID_PREFIX}\""),
            PatternError::NameEmpty => write!(f, "a pattern needs a name"),
            PatternError::NameTooLong => {
                write!(f, "a pattern's name is at most {PATTERN_NAME_MAX} characters")
            }
            PatternError::NoFrames => write!(f, "a pattern needs a frame"),
            PatternError::TooManyFrames { count } => {
                write!(f, "a pattern holds at most {PATTERN_FRAMES_MAX} frames, not {count}")
            }
            PatternError::LedCount { count } => {
                write!(f, "a pattern is built on 1 to {PATTERN_LEDS_MAX} LEDs, not {count}")
            }
            PatternError::FrameLength { frame, found, expected } => write!(
                f,
                "frame {} has {found} colours; the device it was built on has {expected} LEDs",
                frame + 1
            ),
            PatternError::HoldTooLong { frame, ms } => write!(
                f,
                "frame {} holds {ms} ms; a frame holds at most {PATTERN_HOLD_MS_MAX} ms",
                frame + 1
            ),
            PatternError::TransitionTooLong { frame, ms } => write!(
                f,
                "frame {}'s transition takes {ms} ms; a transition takes at most {TRANSITION_MS_MAX} ms",
                frame + 1
            ),
        }
    }
}

impl std::error::Error for PatternError {}

/// Checks the rules every saved pattern keeps: the prefix and a name of 1 to
/// [`PATTERN_NAME_MAX`] characters, 1 to [`PATTERN_LEDS_MAX`] LEDs, 1 to [`PATTERN_FRAMES_MAX`]
/// frames, and exactly `built_on.led_count` colours in every frame.
pub fn validate_pattern(p: &Pattern) -> Result<(), PatternError> {
    let Some(name) = p.id.strip_prefix(PATTERN_ID_PREFIX) else {
        return Err(PatternError::BadId);
    };
    if name.trim().is_empty() {
        return Err(PatternError::NameEmpty);
    }
    if name.chars().count() > PATTERN_NAME_MAX {
        return Err(PatternError::NameTooLong);
    }
    let count = p.built_on.led_count;
    if count == 0 || count > PATTERN_LEDS_MAX {
        return Err(PatternError::LedCount { count });
    }
    if p.frames.is_empty() {
        return Err(PatternError::NoFrames);
    }
    if p.frames.len() > PATTERN_FRAMES_MAX {
        return Err(PatternError::TooManyFrames { count: p.frames.len() });
    }
    for (i, frame) in p.frames.iter().enumerate() {
        if frame.colors.len() != count as usize {
            return Err(PatternError::FrameLength {
                frame: i,
                found: frame.colors.len(),
                expected: count as usize,
            });
        }
        if frame.hold > PATTERN_HOLD_MS_MAX {
            return Err(PatternError::HoldTooLong { frame: i, ms: frame.hold });
        }
        if let Some(t) = &frame.transition {
            if t.ms > TRANSITION_MS_MAX {
                return Err(PatternError::TransitionTooLong { frame: i, ms: t.ms });
            }
        }
    }
    Ok(())
}

/// How a pattern lands on one light.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum FitKind {
    /// The same count and arrangement: a copy.
    Exact,
    /// The same arrangement, another count: stretched along it.
    Stretched,
    /// Another arrangement: laid along the LED order.
    OtherShape,
    /// A light of one LED: it takes the pattern's first colour that is on.
    OneLed,
}

/// Rules in this order: the same count and arrangement is [`FitKind::Exact`]; a target of one LED
/// is [`FitKind::OneLed`]; the same arrangement is [`FitKind::Stretched`]; anything else is
/// [`FitKind::OtherShape`].
pub fn fit_kind(built_on: &BuiltOn, target_leds: u32, target: Arrangement) -> FitKind {
    if built_on.led_count == target_leds && built_on.arrangement == target {
        FitKind::Exact
    } else if target_leds == 1 {
        FitKind::OneLed
    } else if built_on.arrangement == target {
        FitKind::Stretched
    } else {
        FitKind::OtherShape
    }
}

/// How the pattern lands on one light of a group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LightFit {
    pub light: LightId,
    pub fit: FitKind,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pattern(leds: u32, frames: usize) -> Pattern {
        Pattern {
            rev: 0,
            id: "pattern:Sunrise".into(),
            built_on: BuiltOn { led_count: leds, arrangement: Arrangement::Ring, grid: None , extra: Default::default() },
            frames: (0..frames)
                .map(|_| Frame {
                    colors: vec![Rgb8 { r: 255, g: 0, b: 0 }; leds as usize],
                    hold: 0,
                    transition: None,
                    extra: serde_json::Map::new(),
                })
                .collect(),
            motion: Motion::none(),
            playback: None,
            extra: serde_json::Map::new(),
        }
    }

    fn on(leds: u32, arrangement: Arrangement) -> BuiltOn {
        BuiltOn { led_count: leds, arrangement, grid: None , extra: Default::default() }
    }

    #[test]
    fn a_one_frame_pattern_round_trips() {
        let p = pattern(12, 1);
        let json = serde_json::to_string(&p).unwrap();
        assert!(json.contains(r#""motion":{"type":"none"}"#), "{json}");
        assert_eq!(serde_json::from_str::<Pattern>(&json).unwrap(), p);
        assert_eq!(p.name(), "Sunrise");
        assert_eq!(validate_pattern(&p), Ok(()));
    }

    #[test]
    fn a_file_with_two_frames_and_a_motion_loads_keeps_unknown_fields_and_plays_its_first_frame() {
        let text = r##"{
            "schema_version": 1,
            "future": {"anything": [1, 2]},
            "patterns": [{
                "id": "pattern:Spin",
                "built_on": {"led_count": 2, "arrangement": "ring"},
                "frames": [
                    {"colors": ["#ff0000", "#00ff00"], "hold": 250, "label": "first"},
                    {"colors": ["#0000ff", "#ffffff"], "hold": 250}
                ],
                "motion": {"type": "rotate", "speed": 2},
                "tags": ["warm"]
            }]
        }"##;
        let file: PatternsFile = serde_json::from_str(text).unwrap();
        let p = &file.patterns[0];
        assert_eq!(validate_pattern(p), Ok(()));
        assert_eq!(p.first_frame(), &p.frames[0]);
        assert_eq!(p.first_frame().colors[0], Rgb8 { r: 255, g: 0, b: 0 });
        assert!(!p.motion.is_none());
        let back = serde_json::to_string(&file).unwrap();
        assert_eq!(serde_json::from_str::<PatternsFile>(&back).unwrap(), file);
        for kept in ["label", "rotate", "speed", "tags", "future"] {
            assert!(back.contains(kept), "{kept} was dropped: {back}");
        }
    }

    #[test]
    fn a_missing_motion_reads_as_none() {
        let p: Pattern = serde_json::from_str(
            r##"{"id":"pattern:A","built_on":{"led_count":1,"arrangement":"single"},"frames":[{"colors":["#000000"]}]}"##,
        )
        .unwrap();
        assert!(p.motion.is_none());
        assert_eq!(p.frames[0].hold, 0);
        assert_eq!(p.built_on.grid, None);
    }

    #[test]
    fn validate_refuses_a_frame_with_the_wrong_number_of_colours() {
        let mut p = pattern(12, 2);
        p.frames[1].colors.pop();
        assert_eq!(validate_pattern(&p), Err(PatternError::FrameLength { frame: 1, found: 11, expected: 12 }));
    }

    #[test]
    fn validate_refuses_no_frames_zero_leds_and_more_than_the_cap() {
        assert_eq!(validate_pattern(&pattern(12, 0)), Err(PatternError::NoFrames));
        assert_eq!(validate_pattern(&pattern(0, 1)), Err(PatternError::LedCount { count: 0 }));
        let mut big = pattern(1, 1);
        big.built_on.led_count = PATTERN_LEDS_MAX + 1;
        assert_eq!(validate_pattern(&big), Err(PatternError::LedCount { count: PATTERN_LEDS_MAX + 1 }));
        let many = pattern(1, PATTERN_FRAMES_MAX + 1);
        assert_eq!(validate_pattern(&many), Err(PatternError::TooManyFrames { count: PATTERN_FRAMES_MAX + 1 }));
        assert_eq!(validate_pattern(&pattern(1, PATTERN_FRAMES_MAX)), Ok(()));
        assert_eq!(validate_pattern(&pattern(PATTERN_LEDS_MAX, 1)), Ok(()));
    }

    #[test]
    fn validate_refuses_an_id_without_the_prefix_and_an_empty_or_long_name() {
        let mut p = pattern(3, 1);
        p.id = "stack:Sunrise".into();
        assert_eq!(validate_pattern(&p), Err(PatternError::BadId));
        p.id = "pattern:  ".into();
        assert_eq!(validate_pattern(&p), Err(PatternError::NameEmpty));
        p.id = format!("pattern:{}", "é".repeat(PATTERN_NAME_MAX));
        assert_eq!(validate_pattern(&p), Ok(()));
        p.id = format!("pattern:{}", "é".repeat(PATTERN_NAME_MAX + 1));
        assert_eq!(validate_pattern(&p), Err(PatternError::NameTooLong));
    }

    #[test]
    fn fit_kind_follows_the_rule_order() {
        let ring12 = on(12, Arrangement::Ring);
        assert_eq!(fit_kind(&ring12, 12, Arrangement::Ring), FitKind::Exact);
        assert_eq!(fit_kind(&ring12, 24, Arrangement::Ring), FitKind::Stretched);
        assert_eq!(fit_kind(&ring12, 12, Arrangement::Strip), FitKind::OtherShape);
        assert_eq!(fit_kind(&ring12, 1, Arrangement::Single), FitKind::OneLed);
        assert_eq!(fit_kind(&on(1, Arrangement::Single), 1, Arrangement::Single), FitKind::Exact);
        assert_eq!(fit_kind(&ring12, 1, Arrangement::Ring), FitKind::OneLed);
    }

    #[test]
    fn spin_round_trips_and_reads_back_its_speed() {
        let m = Motion::spin(SPIN_TURNS_DEFAULT);
        let json = serde_json::to_string(&m).unwrap();
        assert_eq!(json, r#"{"type":"spin","turns_per_s":0.25}"#);
        let back: Motion = serde_json::from_str(&json).unwrap();
        assert_eq!(back.as_spin(), Some(0.25));
        assert!(!back.is_none());
    }

    #[test]
    fn spin_clamps_and_rejects_bad_speeds() {
        assert_eq!(Motion::spin(99.0).as_spin(), Some(SPIN_TURNS_MAX));
        assert_eq!(Motion::spin(-99.0).as_spin(), Some(-SPIN_TURNS_MAX));
        assert_eq!(Motion::spin(f32::NAN).as_spin(), Some(0.0));
        let hand: Motion = serde_json::from_str(r#"{"type":"spin","turns_per_s":"fast"}"#).unwrap();
        assert_eq!(hand.as_spin(), None);
        let too_fast: Motion = serde_json::from_str(r#"{"type":"spin","turns_per_s":6.0}"#).unwrap();
        assert_eq!(too_fast.as_spin(), None);
        assert_eq!(Motion::none().as_spin(), None);
    }

    #[test]
    fn a_0_16_0_frame_reads_as_a_cut_and_a_pattern_loops() {
        let frame: Frame = serde_json::from_str(r#"{"colors":[],"hold":0}"#).unwrap();
        assert_eq!(frame.transition, None);
        let json = serde_json::to_string(&frame).unwrap();
        assert!(!json.contains("transition"), "a cut frame writes as 0.16.0 did: {json}");
        let p = pattern_with_frames(vec![(250, None), (250, None)], None);
        assert!(p.looping());
        assert_eq!(p.cycle_ms(), 500);
    }

    #[test]
    fn transitions_and_playback_round_trip_and_unknown_kinds_read_safe() {
        let t = Transition { kind: TransitionKind::Fade, ms: 400, easing: Easing::EaseInOut , extra: Default::default() };
        let json = serde_json::to_string(&t).unwrap();
        assert_eq!(json, r#"{"kind":"fade","ms":400,"easing":"ease_in_out"}"#);
        assert_eq!(serde_json::from_str::<Transition>(&json).unwrap(), t);
        let odd: Transition = serde_json::from_str(r#"{"kind":"wipe","ms":5,"easing":"bounce"}"#).unwrap();
        assert_eq!((odd.kind, odd.easing), (TransitionKind::Cut, Easing::Linear));
        let pb: Playback = serde_json::from_str(r#"{"loop":false}"#).unwrap();
        assert!(!pb.looping);
        assert_eq!(serde_json::to_string(&Playback::default()).unwrap(), r#"{"loop":true}"#);
    }

    #[test]
    fn the_cycle_counts_the_last_fade_only_when_looping() {
        let fade = |ms| Some(Transition { kind: TransitionKind::Fade, ms, easing: Easing::Linear , extra: Default::default() });
        let mut p = pattern_with_frames(vec![(100, fade(50)), (200, fade(70))], None);
        assert_eq!(p.cycle_ms(), 100 + 50 + 200 + 70);
        p.playback = Some(Playback { looping: false , extra: Default::default() });
        assert_eq!(p.cycle_ms(), 100 + 50 + 200);
        let cut = Some(Transition { kind: TransitionKind::Cut, ms: 999, easing: Easing::Linear , extra: Default::default() });
        assert_eq!(pattern_with_frames(vec![(10, cut), (10, None)], None).cycle_ms(), 20);
    }

    #[test]
    fn validate_caps_holds_and_transitions() {
        let fade = |ms| Some(Transition { kind: TransitionKind::Fade, ms, easing: Easing::Linear , extra: Default::default() });
        assert_eq!(validate_pattern(&pattern_with_frames(vec![(PATTERN_HOLD_MS_MAX, None)], None)), Ok(()));
        assert_eq!(
            validate_pattern(&pattern_with_frames(vec![(PATTERN_HOLD_MS_MAX + 1, None)], None)),
            Err(PatternError::HoldTooLong { frame: 0, ms: PATTERN_HOLD_MS_MAX + 1 })
        );
        assert_eq!(
            validate_pattern(&pattern_with_frames(vec![(0, fade(TRANSITION_MS_MAX + 1)), (0, None)], None)),
            Err(PatternError::TransitionTooLong { frame: 0, ms: TRANSITION_MS_MAX + 1 })
        );
        // Frames that take no time are valid (a 0.16.0-era file may hold them): the cycle is 0 and
        // the engine shows the first frame, still, as 0.16.0 did.
        let timeless = pattern_with_frames(vec![(0, None), (0, None)], None);
        assert_eq!(validate_pattern(&timeless), Ok(()));
        assert_eq!(timeless.cycle_ms(), 0);
    }

    fn pattern_with_frames(frames: Vec<(u32, Option<Transition>)>, playback: Option<Playback>) -> Pattern {
        Pattern {
            rev: 0,
            id: "pattern:Frames".into(),
            built_on: BuiltOn { led_count: 1, arrangement: Arrangement::Single, grid: None , extra: Default::default() },
            frames: frames
                .into_iter()
                .map(|(hold, transition)| Frame { colors: vec![Rgb8::BLACK], hold, transition, extra: Default::default() })
                .collect(),
            motion: Motion::none(),
            playback,
            extra: Default::default(),
        }
    }
}
