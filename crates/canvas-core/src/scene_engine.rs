//! Scenes: the render thread's per-group work.
//!
//! A scene is a list of groups. Each group owns its effect, its props, its brightness, one
//! canvas and a plan (where its lights read that canvas, from [`crate::arrangement`]). One
//! frame is:
//!
//! 1. every group runs its effect on its own canvas, behind the guard that catches panics;
//! 2. every light of the group is sampled from that canvas and scaled by the group's
//!    brightness (these colours are what the editor's live LEDs show);
//! 3. every device's frame is built by writing each light's colours at its `frame_start`;
//!    LEDs no light wrote are black;
//! 4. the global stages (brightness, warmth, the device's white balance) run over the frame;
//! 5. a scene change that asked for a fade blends the frames last sent into this one.
//!
//! The work is split in two so no lock is held while an effect runs. [`SceneState`] lives in the
//! engine's state: the API threads edit it under the lock, and the render thread takes each
//! group's effect out of it for the frame ([`SceneState::take_input`]). [`SceneRunner`] is the
//! render thread's own: canvases, plans and buffers, and it runs the frame without the lock
//! ([`SceneRunner::render`]). The effects go back into the state when the frame is done.
//!
//! The frame's group buffers live in the runner and travel with the frame, so the hot path
//! allocates nothing per group.
//!
//! The engine stays one render thread: the groups run one after the other.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use canvas_proto::color::Rgb8;
use canvas_proto::device::{DeviceId, DeviceInfo};
use canvas_proto::layout::SamplingMode;
use canvas_proto::props::{InputNeeds, Props};
use canvas_proto::scene::{Arrangement, GroupMode, Light, LightId, SequenceShape, SCENE_FADE_MS};
use canvas_proto::traits::{
    AudioSpectrum, Canvas, Effect, InputSource, Inputs, LightFrame, LightLeds, ScreenFrame,
    StripRead,
};
use tracing::warn;

use crate::pattern_play::{self, Beat, Timeline};
use crate::pattern_spin::SpinSource;

use crate::arrangement::{apply_led_order, build_group_plan, GroupPlan};
use crate::engine::{guarded_call, panic_text, report_effect_panic};
use crate::pattern_fit::fit_colors;
use crate::sampling;

/// The render scale every group's canvas runs at in scene mode: 0.25 is an 80x50 canvas, the
/// size the stock HTML effects draw at. It is fixed, not a setting.
///
/// Why: an HTML group costs the same at every scale (5.4 to 6.7 ms a frame, the script and not
/// the picture), while 20 built-in groups fall from 10.1 ms p95 at 320x200 to 0.70 ms at 80x50,
/// so the smallest canvas buys the most headroom. See "Scenes: cost per group" in
/// `docs/benchmark.md`.
pub const SCENE_RENDER_SCALE: f32 = 0.25;

/// How a light's LEDs read their group's canvas in scene mode: the mean of the pixels the LED's
/// cell covers. It is fixed, not a setting. It is the mode the benchmarks timed, so the cost
/// numbers hold for it; what the other two modes cost is unmeasured.
pub const SCENE_SAMPLING: SamplingMode = SamplingMode::AreaAverage;

/// The light preview (the editor's live LEDs) never exceeds this rate.
const LIGHT_PREVIEW_MAX_FPS: u32 = canvas_proto::consts::PREVIEW_MAX_FPS;

/// The most a single frame advances a fade, as a share of the fade's length. A render thread
/// that stalls for a second still shows the fade over at least four frames instead of jumping
/// from the old scene to the new one.
const FADE_MAX_STEP_DIVISOR: f32 = 4.0;

// ---------------------------------------------------------------- the engine's state

/// One group of the running scene, as the engine's state holds it.
pub(crate) struct GroupSlot {
    pub id: String,
    pub members: Vec<LightId>,
    pub mode: GroupMode,
    /// How a pattern runs through the members (#468): `None` plays the whole pattern on each
    /// light, `Some` fits it once to the members' LEDs joined end to end. Read when the plans are
    /// rebuilt.
    pub sequence: Option<SequenceShape>,
    /// 0..=100.
    pub brightness: u8,
    /// `None`: the group is dark (set to Off), or the render thread has the effect for the
    /// frame in flight.
    pub effect: Option<Box<dyn Effect>>,
    /// What the effect asked for, read once when it was installed.
    pub needs: InputNeeds,
    /// How a strip light reads this effect's picture, read once when the effect was
    /// installed (#400): the engine never asks per frame.
    pub strip_read: StripRead,
    /// Unique for the engine's whole life. The render thread puts an effect back only when the
    /// slot still has the generation it took it at: a replaced effect is dropped instead.
    pub effect_generation: u64,
    /// When the effect was installed; `Inputs.time` counts from here. A pattern swapped for one with
    /// the same timing keeps it ([`PatternTiming`], #481).
    pub started: Instant,
    /// What decides when a pattern's picture moves: set when a pattern is installed, so the next
    /// install can tell a change of colours from a change of timing without the effect (the render
    /// thread may hold it).
    pub timing: Option<PatternTiming>,
    /// Props the effect has not been initialised with yet.
    pub pending_props: Option<Props>,
    /// Why the group is dark: the text of a panic. The effect is not called again until it is
    /// replaced.
    pub failed: Option<String>,
    /// Why the group's effect keeps failing right now (its script throws on every frame). This
    /// is a report only: the group still draws and the effect is still called each frame so it
    /// can recover; cleared when a frame finishes.
    pub runtime_failure: Option<String>,
}

/// What decides when a pattern's picture moves (#481): the pattern, its motion, how its frames play
/// and each frame's hold and transition. Not the colours. A pattern swapped for another with the
/// same timing is the same animation in new colours, so it keeps the clock it was running on: a
/// spinning ring painted stroke by stroke does not start over at angle 0 with every stroke.
#[derive(Clone, PartialEq)]
pub(crate) struct PatternTiming {
    id: String,
    motion: canvas_proto::pattern::Motion,
    playback: Option<canvas_proto::pattern::Playback>,
    frames: Vec<(u32, Option<canvas_proto::pattern::Transition>)>,
}

impl PatternTiming {
    /// The timing of `pattern`.
    pub(crate) fn of(pattern: &canvas_proto::pattern::Pattern) -> Self {
        Self {
            id: pattern.id.clone(),
            motion: pattern.motion.clone(),
            playback: pattern.playback.clone(),
            frames: pattern.frames.iter().map(|f| (f.hold, f.transition.clone())).collect(),
        }
    }

    /// The timing of the pattern `effect` carries, or `None` for any other effect.
    pub(crate) fn of_effect(effect: Option<&dyn Effect>) -> Option<Self> {
        effect.and_then(|e| e.as_pattern()).map(Self::of)
    }
}

/// A [`PatternTiming`]'s fields as plain data, for the shared vectors that tie the editor's
/// `timingKey` to this rule (#518).
///
/// The vectors are JSON, but this crate keeps JSON in its tests: the example that writes them
/// (`crates/canvas-core/examples/timing_key_vectors.rs`) asks here for the rule's own fields and
/// serialises them itself. A field added to [`PatternTiming`] belongs here too, or the editor's
/// test no longer covers it.
#[doc(hidden)]
#[derive(Clone, PartialEq)]
pub struct PatternTimingFields {
    pub id: String,
    pub motion: canvas_proto::pattern::Motion,
    pub playback: Option<canvas_proto::pattern::Playback>,
    pub frames: Vec<(u32, Option<canvas_proto::pattern::Transition>)>,
}

/// The engine's timing of `pattern`, as [`PatternTimingFields`] (#518). Not for the daemon: the
/// example that writes the editor's vectors is the one caller, so a timing change reaches the
/// editor's test instead of drifting past it.
#[doc(hidden)]
pub fn pattern_timing_fields(pattern: &canvas_proto::pattern::Pattern) -> PatternTimingFields {
    let PatternTiming { id, motion, playback, frames } = PatternTiming::of(pattern);
    PatternTimingFields { id, motion, playback, frames }
}

impl GroupSlot {
    /// Installs a freshly built effect in this slot: its needs and how a strip reads it
    /// (`strip_read`, #400) come from that build, read once by the caller, never per frame.
    /// The effect's clock restarts and its pending props are dropped, unless the effect is a
    /// pattern with the timing of the one it replaces (#481).
    ///
    /// Returns the effect it replaced, for the caller to drop outside the state lock.
    pub(crate) fn install(
        &mut self,
        effect: Option<Box<dyn Effect>>,
        needs: InputNeeds,
        strip_read: StripRead,
        failed: Option<String>,
        generation: u64,
    ) -> Option<Box<dyn Effect>> {
        let old = self.effect.take();
        self.effect = effect;
        self.needs = needs;
        self.strip_read = strip_read;
        self.effect_generation = generation;
        let timing = PatternTiming::of_effect(self.effect.as_deref());
        if timing.is_none() || timing != self.timing {
            self.started = Instant::now();
        }
        self.timing = timing;
        self.pending_props = None;
        self.failed = failed;
        self.runtime_failure = None;
        old
    }
}

/// The running scene, in the engine's state.
pub(crate) struct SceneState {
    /// Bumped on every `set_scene`; the render thread rebuilds its plans when it changes.
    pub generation: u64,
    pub lights: Vec<Light>,
    pub groups: Vec<GroupSlot>,
    /// Set by `set_scene(fade: true)`, cleared when the render thread takes it.
    pub fade_pending: bool,
}

/// What one group hands the render thread for one frame.
pub(crate) struct GroupWork {
    /// The group's place in the scene's group list. The effect comes back to that place,
    /// and the generation says whether the slot still holds the effect it took.
    pub index: usize,
    pub effect: Option<Box<dyn Effect>>,
    pub effect_generation: u64,
    pub needs: InputNeeds,
    /// How a strip light reads the effect's picture (#400), read when it was installed.
    pub strip_read: StripRead,
    pub started: Instant,
    pub brightness: u8,
    pub pending_props: Option<Props>,
    /// The group already failed: its effect is not called.
    pub failed: bool,
}

/// What the render thread needs to rebuild its plans: sent only when the scene changed.
pub(crate) struct Rebuild {
    lights: Vec<Light>,
    devices: Vec<DeviceInfo>,
    groups: Vec<(Vec<LightId>, GroupMode, Option<SequenceShape>)>,
}

/// Everything the render thread takes from the scene for one frame.
pub(crate) struct SceneInput {
    generation: u64,
    works: Vec<GroupWork>,
    rebuild: Option<Rebuild>,
    start_fade: bool,
}

impl SceneState {
    /// Takes each group's effect and pending props out for one frame. `seen_generation` is the
    /// scene generation the render thread has plans for.
    ///
    /// `works` is the render thread's buffer: it is refilled and handed back with the
    /// frame, so the hot path allocates nothing per group.
    pub fn take_input(
        &mut self,
        devices: &[DeviceInfo],
        seen_generation: u64,
        mut works: Vec<GroupWork>,
    ) -> SceneInput {
        let rebuild = (self.generation != seen_generation).then(|| Rebuild {
            lights: self.lights.clone(),
            devices: devices.to_vec(),
            groups: self.groups.iter().map(|g| (g.members.clone(), g.mode, g.sequence)).collect(),
        });
        works.clear();
        for (index, g) in self.groups.iter_mut().enumerate() {
            works.push(GroupWork {
                index,
                failed: g.failed.is_some(),
                // A failed group keeps its effect: it is not called, and nothing else needs it.
                effect: if g.failed.is_some() { None } else { g.effect.take() },
                effect_generation: g.effect_generation,
                needs: g.needs,
                strip_read: g.strip_read,
                started: g.started,
                brightness: g.brightness,
                pending_props: g.pending_props.take(),
            });
        }
        SceneInput {
            generation: self.generation,
            works,
            rebuild,
            start_fade: std::mem::take(&mut self.fade_pending),
        }
    }

    /// Puts the frame's effects back and records the failures. An effect whose slot was
    /// replaced during the frame (a newer generation, or the scene itself changed) comes back
    /// in the returned list: the caller drops it behind the guard, outside the lock.
    pub fn put_back(&mut self, done: &mut Vec<GroupDone>) -> Vec<Box<dyn Effect>> {
        let mut superseded = Vec::new();
        for item in done.drain(..) {
            // The slot is the group's place in the list, and the generation says whether it
            // still holds the effect this frame took: a replaced effect never goes back.
            let slot = self
                .groups
                .get_mut(item.index)
                .filter(|slot| slot.effect_generation == item.effect_generation);
            match slot {
                Some(slot) => {
                    if slot.effect.is_none() {
                        slot.effect = item.effect;
                    } else if let Some(e) = item.effect {
                        superseded.push(e);
                    }
                    if let Some(text) = item.failure {
                        slot.failed = Some(text);
                    }
                    slot.runtime_failure = item.runtime_failure;
                }
                None => {
                    if let Some(e) = item.effect {
                        superseded.push(e);
                    }
                }
            }
        }
        superseded
    }
}

/// One group's effect coming back from the frame.
pub(crate) struct GroupDone {
    /// The group's place in the scene's group list.
    pub(crate) index: usize,
    /// The effect coming back. The caller drops it behind the guard when it has nowhere
    /// to put it.
    pub(crate) effect: Option<Box<dyn Effect>>,
    effect_generation: u64,
    /// The text of a panic in this frame, if the effect panicked.
    failure: Option<String>,
    /// The effect's own report that it keeps failing, or `None` when it is running again.
    runtime_failure: Option<String>,
}

// ---------------------------------------------------------------- the render thread's side

/// A group's own canvas, plan and colours, on the render thread.
struct RunGroup {
    canvas: Canvas,
    /// In render pixels of `canvas`.
    plan: GroupPlan,
    /// One buffer per light of the plan: the light's colours after the group's brightness.
    colors: Vec<Vec<Rgb8>>,
    /// The LED count and arrangement of each light of the plan, in `plan.lights` order: what a
    /// pattern is fitted to.
    shapes: Vec<(u32, Arrangement)>,
    /// Whether each light of the plan is `reversed`, in `plan.lights` order. Applied after the
    /// light's `first_led`, so the two paths agree on which LED is first (#468).
    reversed: Vec<bool>,
    /// Which physical LED of each light of the plan is position 0, in `plan.lights` order (#468).
    first_led: Vec<Option<u32>>,
    /// The fitted colours of each light of the plan, in position order and before its LED order
    /// and the group's brightness. Filled when a pattern is fitted; empty for a canvas effect.
    fitted: Vec<Vec<Rgb8>>,
    /// A spinning pattern (#468): its speed and, per light of the plan, the fitted colours in
    /// position order (no `reversed` yet), turned every tick from the effect's clock. `None` for
    /// every pattern that does not spin, which keeps today's zero per-tick work.
    spin: Option<SpinPlay>,
    /// How a pattern runs through the plan's lights (#468). `None`: each light plays the whole
    /// pattern on its own. `Some`: one run through every light, in plan order.
    sequence: Option<SequenceShape>,
    /// Whether the fitted pattern is one run of every light's LEDs end to end (a sequence at play
    /// with a pattern): then `spin` and `frames` each hold ONE source of the run's length and
    /// `fitted` holds its slices, one per light.
    run: bool,
    /// Where each light of the plan starts in the run, in `plan.lights` order (the running sum of
    /// the lights' LED counts). Empty unless `sequence` is set.
    run_starts: Vec<usize>,
    /// The turned or blended run of this tick, kept so a tick allocates nothing.
    run_colors: Vec<Rgb8>,
    /// A pattern with more than one frame and a cycle of more than 0 ms (#468): every frame fitted
    /// to every light once, and the timeline that says which shows. `None` for a pattern that
    /// stands still, which keeps today's zero per-tick work.
    frames: Option<FramePlay>,
    /// How many lights have been turned this run. Tests only: a static pattern leaves it at 0.
    #[cfg(test)]
    spun: u64,
    /// How many lights have had a frame chosen or blended this run. Tests only.
    #[cfg(test)]
    framed: u64,
    /// How many times the pattern was fitted to the lights this run. Tests only: once per change.
    #[cfg(test)]
    fits: u64,
    /// The effect generation the canvas was last cleared for.
    seen_effect_generation: u64,
    /// What the group drew last frame, for the group preview (#378). Written by
    /// [`run_group`] every frame (one byte), read only while a group is selected.
    drawn: Drawn,
    /// The group's brightness as of last frame, 0.0..=1.0: the factor the LEDs got.
    factor: f32,
}

/// A light's LED count and arrangement: what a fitted frame set is keyed by (#481).
type FitShape = (u32, Arrangement);

/// A spinning pattern's per-light sources and its speed (#468).
struct SpinPlay {
    /// Laps a second; never 0 (a pattern that does not turn is not a `SpinPlay`).
    turns_per_s: f64,
    /// One per light of the plan, in `plan.lights` order, in position order.
    sources: Vec<SpinSource>,
}

/// A pattern of several frames at play (#468).
struct FramePlay {
    timeline: Timeline,
    /// Per light of the plan, in `plan.lights` order: every frame of the pattern fitted to the
    /// light, in position order (no `reversed` yet; that is applied after the blend and the turn).
    /// Lights of one LED count and arrangement read the same set, fitted once (#481): the fit is
    /// a function of the pattern and that shape, never of the light.
    frames: Vec<Arc<Vec<SpinSource>>>,
    /// Per light: the blended frame a fade turns into, kept so a tick allocates nothing.
    blended: Vec<SpinSource>,
}

/// What a group put on its canvas in the last frame: the choice the group preview needs to
/// decide between the canvas, black and no frame at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drawn {
    /// A canvas effect ran: the canvas is the picture.
    Canvas,
    /// No effect, or a failed one: the LEDs are black, and so is the picture. An Off group keeps
    /// its last pixels on the canvas, so the canvas must not be shown for it.
    Black,
    /// A pattern: its canvas is never drawn, so there is no picture to send.
    Pattern,
}

impl RunGroup {
    /// Fits the group's pattern to every light of its plan: once per change, never per frame.
    /// `fitted` stays in position order; the light's `first_led` and `reversed` are applied by
    /// [`apply_led_order`] once at play time, after any spin or fade, before the group's brightness.
    fn fit_group(&mut self, effect: Option<&dyn Effect>) {
        #[cfg(test)]
        {
            self.fits += 1;
        }
        self.spin = None;
        self.frames = None;
        self.run = false;
        let Some(pattern) = effect.and_then(|e| e.as_pattern()) else {
            // A canvas effect, or no effect: nothing is fitted.
            self.fitted.clear();
            return;
        };
        let Some(frame) = pattern.frames.first() else {
            // `validate_pattern` refuses a pattern with no frames; a group given one anyway is
            // black rather than a panic on the render thread.
            self.fitted.clear();
            return;
        };
        let source = &frame.colors;
        // Spin (#468): the colours are kept in position order for the per-tick turn, which then
        // applies `reversed`. A speed of 0, a missing one and a bad one play as no motion.
        let spin = pattern.motion.as_spin().filter(|speed| *speed != 0.0);
        // Frames (#468): a pattern that plays through its frames keeps every one of them, fitted
        // once here; a still one (one frame, or no time in the cycle) is exactly today's.
        let timeline = Timeline::of(pattern);
        let playing_frames = !timeline.is_still();
        if let Some(shape) = self.sequence {
            self.fit_run(pattern, shape, spin, timeline, playing_frames);
            return;
        }
        let mut sources = Vec::new();
        let mut frame_sets: Vec<Arc<Vec<SpinSource>>> = Vec::new();
        // The frame sets made so far, by the shape they were fitted to: a second light of that
        // shape takes the same set instead of fitting every frame again (#481).
        let mut made: Vec<(FitShape, Arc<Vec<SpinSource>>)> = Vec::new();
        let fitted: Vec<Vec<Rgb8>> = self
            .shapes
            .iter()
            .map(|(leds, arrangement)| {
                let colors = fit_colors(source, &pattern.built_on, *leds, *arrangement);
                if playing_frames {
                    let shape = (*leds, *arrangement);
                    let set = match made.iter().find(|(known, _)| *known == shape) {
                        Some((_, set)) => Arc::clone(set),
                        None => {
                            let set: Arc<Vec<SpinSource>> = Arc::new(
                                pattern
                                    .frames
                                    .iter()
                                    .map(|f| {
                                        SpinSource::new(fit_colors(&f.colors, &pattern.built_on, *leds, *arrangement))
                                    })
                                    .collect(),
                            );
                            made.push((shape, Arc::clone(&set)));
                            set
                        }
                    };
                    frame_sets.push(set);
                } else if spin.is_some() {
                    sources.push(SpinSource::new(colors.clone()));
                }
                // Fitted colours stay in position order. `first_led` and `reversed` are applied
                // once at play time by `run_group`, after the spin or fade, through the same
                // helper the canvas path uses (#468).
                colors
            })
            .collect();
        self.fitted = fitted;
        self.spin = spin.map(|speed| SpinPlay { turns_per_s: f64::from(speed), sources });
        self.frames = playing_frames.then(|| FramePlay {
            timeline,
            blended: frame_sets.iter().map(|_| SpinSource::new(Vec::new())).collect(),
            frames: frame_sets,
        });
    }

    /// A sequence (#468): every frame is fitted ONCE to the sum of the lights' LED counts, as one
    /// ring or one line, so a gradient wraps (or not) and Spin turns the whole run. `fitted` keeps
    /// the first frame's slice for each light (position order, before the light's own LED order),
    /// which is all a still pattern ever reads. A spin or a set of frames keeps one source of the
    /// run's length; each tick turns or blends the run and `run_group` cuts it per light.
    fn fit_run(
        &mut self,
        pattern: &canvas_proto::pattern::Pattern,
        shape: SequenceShape,
        spin: Option<f32>,
        timeline: Timeline,
        playing_frames: bool,
    ) {
        let total: usize = self.shapes.iter().map(|(leds, _)| *leds as usize).sum();
        let arrangement = match shape {
            SequenceShape::Ring => Arrangement::Ring,
            SequenceShape::Line => Arrangement::Strip,
        };
        let fit = |colors: &[Rgb8]| fit_colors(colors, &pattern.built_on, total as u32, arrangement);
        let run = fit(&pattern.frames[0].colors);
        self.fitted = self
            .run_starts
            .iter()
            .zip(&self.shapes)
            .map(|(start, (leds, _))| run[*start..*start + *leds as usize].to_vec())
            .collect();
        self.run = true;
        self.spin = spin.filter(|_| !playing_frames).map(|speed| SpinPlay {
            turns_per_s: f64::from(speed),
            sources: vec![SpinSource::new(run.clone())],
        });
        if playing_frames {
            let set: Arc<Vec<SpinSource>> =
                Arc::new(pattern.frames.iter().map(|f| SpinSource::new(fit(&f.colors))).collect());
            self.spin = spin.map(|speed| SpinPlay { turns_per_s: f64::from(speed), sources: Vec::new() });
            self.frames = Some(FramePlay {
                timeline,
                frames: vec![set],
                blended: vec![SpinSource::new(Vec::new())],
            });
        }
    }
}

/// One device's frame, being built.
struct DeviceBuf {
    id: DeviceId,
    led_count: usize,
    frame: Vec<Rgb8>,
}

/// A fade from the frames last sent into the new scene's.
struct Fade {
    from: HashMap<DeviceId, Vec<Rgb8>>,
    elapsed_ms: f32,
    /// False until the fade's first frame has been shown (it shows the old frames).
    running: bool,
}

/// The global stages of a frame, snapshotted under the lock.
pub(crate) struct FrameParams {
    pub dt: f32,
    pub now: Instant,
    /// 0.0..=1.0.
    pub brightness: f32,
    pub warmth: [f32; 3],
    pub white_balance: Arc<HashMap<DeviceId, [f32; 3]>>,
    pub input_source: Option<Arc<dyn InputSource>>,
    /// Whether a light preview sink is set.
    pub want_light_preview: bool,
    /// The group preview's selection, resolved under the lock to the group's place in this
    /// frame's scene (#378). `None` while no group is selected, and the frame then does nothing
    /// extra: no copy, no allocation.
    pub group_preview: Option<GroupTap>,
    /// The main preview's selection (#837): the place of the first group that plays something,
    /// resolved under the lock the same way, with which `set_preview` call chose it. `None`
    /// while no main preview sink is set, and the frame then does nothing extra.
    pub preview: Option<GroupTap>,
}

/// The selected group of the group preview, as one frame sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GroupTap {
    /// The group's place in the scene's group list.
    pub index: usize,
    /// Which `set_group_preview` call chose it: the newest call has the biggest number.
    pub serial: u64,
}

/// One group's picture for the preview sink: the group's own canvas times its brightness, in
/// the wire format of the editor preview (`width`, `height`, `width*height*3` RGB bytes).
pub(crate) struct GroupFrame {
    /// The scene generation the frame was built under. A frame whose scene has been replaced is
    /// dropped at delivery, never sent.
    pub generation: u64,
    /// The selection the frame was built for; a frame for an older selection is dropped.
    pub serial: u64,
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

/// What a frame gives back besides the device frames.
pub(crate) struct FrameOutput {
    pub light_frame: Option<LightFrame>,
    /// The selected group's picture, at most [`LIGHT_PREVIEW_MAX_FPS`] a second.
    pub group_frame: Option<GroupFrame>,
    /// The main preview's picture (#837): the first playing group's, at most the same rate.
    pub preview_frame: Option<GroupFrame>,
    /// How many effect panics this frame caught.
    pub panics: u64,
}

/// The render thread's scene state. Built empty; the first frame after a `set_scene` fills it.
pub(crate) struct SceneRunner {
    generation: u64,
    groups: Vec<RunGroup>,
    devices: Vec<DeviceBuf>,
    device_index: HashMap<DeviceId, usize>,
    /// The frames last sent to a device's sink, whatever mode sent them. A fade starts
    /// from these.
    last_sent: HashMap<DeviceId, Vec<Rgb8>>,
    fade: Option<Fade>,
    light_preview_pace: PreviewPace,
    /// The group preview's rate limit: when the next picture is due, and for which selection
    /// (a new selection gets its first picture at once).
    group_frame_pace: PreviewPace,
    last_group_serial: Option<u64>,
    /// The main preview's rate limit (#837), kept exactly as the group preview's is.
    preview_frame_pace: PreviewPace,
    last_preview_serial: Option<u64>,
    /// How many tap pictures have been built, ever (either preview). The only place one is built
    /// bumps it, so a test reads "nothing is copied while no preview is asked for" off this number.
    group_frames_built: u64,
    /// The frame's groups, on their way to the state. The buffer is reused every frame.
    works: Vec<GroupWork>,
    /// The groups coming back from the frame. The buffer is reused every frame.
    done: Vec<GroupDone>,
    /// Whether a light's LEDs did not fit the device's frame and the write was dropped.
    /// The warning is logged once, not on every frame.
    warned_out_of_range: bool,
}

impl Default for SceneRunner {
    fn default() -> Self {
        Self::new()
    }
}

/// Rate limiter for preview outputs: at most [`LIGHT_PREVIEW_MAX_FPS`] a second.
///
/// Tracks the next deadline and advances it by one interval when a picture is built, with a
/// small early tolerance (one eighth of an interval, about 8 ms) so a wake-up a little early at
/// 15, 30 or 60 fps still lands on pace instead of slipping to the next tick. A picture more than
/// half an interval late restarts the pace from `now`, so a stalled loop never bursts to catch up.
#[derive(Default)]
struct PreviewPace {
    next_at: Option<Instant>,
}

impl PreviewPace {
    fn interval() -> Duration {
        Duration::from_nanos(1_000_000_000 / u64::from(LIGHT_PREVIEW_MAX_FPS))
    }

    fn due(&self, now: Instant) -> bool {
        let Some(next_at) = self.next_at else {
            return true;
        };
        let tolerance = Self::interval() / 8;
        next_at.checked_sub(tolerance).is_none_or(|at| now >= at)
    }

    fn mark(&mut self, now: Instant) {
        let interval = Self::interval();
        self.next_at = Some(match self.next_at.and_then(|at| at.checked_add(interval)) {
            Some(next) if now + interval / 2 <= next => next,
            _ => now + interval,
        });
    }

    fn reset(&mut self) {
        self.next_at = None;
    }
}

/// Whether a preview tap may build its next picture at `now`: at most
/// [`LIGHT_PREVIEW_MAX_FPS`] a second, and a new selection (a new serial: a takeover, another
/// group, a reconnected socket) gets its first picture at once. The caller marks the pace after
/// it builds, so a tap that builds nothing (a pattern, an absent group) is asked again next frame.
fn tap_due(
    pace: &mut PreviewPace,
    last_serial: &mut Option<u64>,
    serial: u64,
    now: Instant,
) -> bool {
    if *last_serial != Some(serial) {
        *last_serial = Some(serial);
        pace.reset();
    }
    pace.due(now)
}

impl SceneRunner {
    pub fn new() -> Self {
        Self {
            generation: u64::MAX,
            groups: Vec::new(),
            devices: Vec::new(),
            device_index: HashMap::new(),
            last_sent: HashMap::new(),
            fade: None,
            light_preview_pace: PreviewPace::default(),
            group_frame_pace: PreviewPace::default(),
            last_group_serial: None,
            preview_frame_pace: PreviewPace::default(),
            last_preview_serial: None,
            group_frames_built: 0,
            works: Vec::new(),
            done: Vec::new(),
            warned_out_of_range: false,
        }
    }

    /// The scene generation this runner has plans for.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Takes the frame's group buffer out, so the scene can fill it. [`SceneRunner::render`]
    /// puts it back when the frame is done.
    pub fn take_works(&mut self) -> Vec<GroupWork> {
        std::mem::take(&mut self.works)
    }

    /// The groups coming back from the frame. The caller drains it.
    pub fn done(&mut self) -> &mut Vec<GroupDone> {
        &mut self.done
    }

    /// Runs one frame: effects, sampling, merge, global stages, fade. The device frames wait in
    /// the runner for [`SceneRunner::take_frame`].
    pub fn render(&mut self, mut input: SceneInput, params: &FrameParams) -> FrameOutput {
        let generation = input.generation;
        if let Some(rebuild) = input.rebuild {
            self.rebuild(rebuild, input.generation);
            // A new scene replaces a fade that was still running; `start_fade` below starts a
            // new one when this scene asked for it.
            self.fade = None;
        }
        if input.start_fade {
            self.begin_fade();
        }

        // Capture data is read once per frame and handed to every group.
        let (screen, audio) = read_captures(&input.works, params.input_source.as_ref());

        // The frame's buffer comes back to the runner, so the next frame allocates nothing.
        let mut works = std::mem::take(&mut input.works);
        self.done.clear();
        let mut panics = 0;
        for (index, work) in works.drain(..).enumerate() {
            let Some(group) = self.groups.get_mut(index) else {
                // Cannot happen: the plans are rebuilt whenever the scene changes. Keep the
                // effect so it goes back to its slot.
                self.done.push(GroupDone {
                    index: work.index,
                    effect: work.effect,
                    effect_generation: work.effect_generation,
                    failure: None,
                    runtime_failure: None,
                });
                continue;
            };
            let (item, panicked) = run_group(group, work, params.dt, &screen, &audio);
            panics += u64::from(panicked);
            self.done.push(item);
        }

        // The frame's buffer goes back to the runner: the next frame allocates nothing.
        self.works = works;

        self.merge_devices();
        let light_frame = self.light_frame(params);
        let group_frame = self.group_frame(params, generation);
        let preview_frame = self.preview_frame(params, generation);
        self.apply_global_stages(params);
        self.apply_fade(params.dt);
        FrameOutput { light_frame, group_frame, preview_frame, panics }
    }

    /// Records a frame that was sent to a device's sink, whatever mode sent it.
    ///
    /// A fade blends from the frame the device was last sent, not from the frame the last
    /// scene produced: layout mode's frames go here too, so a fade that follows layout
    /// mode starts from what the strip is showing and not from a scene that ended long
    /// ago. The copy reuses its capacity, so the steady state allocates nothing.
    pub fn record_sent(&mut self, device: &DeviceId, frame: &[Rgb8]) {
        match self.last_sent.get_mut(device) {
            Some(saved) => {
                saved.clear();
                saved.extend_from_slice(frame);
            }
            None => {
                self.last_sent.insert(device.clone(), frame.to_vec());
            }
        }
    }

    /// Takes a device's finished frame for its sink. `None` when the runner has no frame for
    /// that device, or the frame's length is not the length the sink expects: a frame built
    /// for the old size of a zone that has since changed is dropped, never sent.
    pub fn take_frame(&mut self, device: &DeviceId, led_count: usize) -> Option<Vec<Rgb8>> {
        let buf = &mut self.devices[*self.device_index.get(device)?];
        let frame = std::mem::replace(&mut buf.frame, Vec::with_capacity(buf.led_count));
        (frame.len() == led_count).then_some(frame)
    }

    /// Whether the scene holds this device. A sink whose device the scene does not hold
    /// gets a black frame of its own length, like layout mode does, instead of nothing.
    pub fn knows_device(&self, device: &DeviceId) -> bool {
        self.device_index.contains_key(device)
    }

    fn rebuild(&mut self, rebuild: Rebuild, generation: u64) {
        self.generation = generation;
        // A new scene may have its own out-of-range write: it is logged once, for this
        // scene.
        self.warned_out_of_range = false;
        self.devices = rebuild
            .devices
            .iter()
            .filter(|d| d.led_count() > 0)
            .map(|d| DeviceBuf {
                id: d.id.clone(),
                led_count: d.led_count() as usize,
                frame: Vec::new(),
            })
            .collect();
        self.device_index =
            self.devices.iter().enumerate().map(|(i, d)| (d.id.clone(), i)).collect();
        self.groups = rebuild
            .groups
            .iter()
            .map(|(members, mode, sequence)| {
                let mut plan = build_group_plan(members, *mode, &rebuild.lights, &rebuild.devices);
                scale_plan(&mut plan, SCENE_RENDER_SCALE);
                let colors =
                    plan.lights.iter().map(|l| vec![Rgb8::BLACK; l.leds.len()]).collect();
                // What a pattern is fitted to, read from the lights the plan was built from.
                let mut shapes = Vec::with_capacity(plan.lights.len());
                let mut reversed = Vec::with_capacity(plan.lights.len());
                let mut first_led = Vec::with_capacity(plan.lights.len());
                for samples in &plan.lights {
                    let light = rebuild.lights.iter().find(|l| l.id == samples.light);
                    shapes.push((
                        samples.leds.len() as u32,
                        light.map(|l| l.arrangement).unwrap_or(Arrangement::Strip),
                    ));
                    reversed.push(light.is_some_and(|l| l.reversed));
                    first_led.push(light.and_then(|l| l.first_led));
                }
                // Where each light starts in a sequence's run: a light with no LEDs is not in the
                // plan, so it takes no place in the run (#468).
                let mut run_starts = Vec::new();
                if sequence.is_some() {
                    let mut start = 0usize;
                    for (leds, _) in &shapes {
                        run_starts.push(start);
                        start += *leds as usize;
                    }
                }
                RunGroup {
                    canvas: Canvas::with_scale(SCENE_RENDER_SCALE),
                    plan,
                    colors,
                    shapes,
                    reversed,
                    first_led,
                    fitted: Vec::new(),
                    spin: None,
                    sequence: *sequence,
                    run: false,
                    run_starts,
                    run_colors: Vec::new(),
                    frames: None,
                    #[cfg(test)]
                    spun: 0,
                    #[cfg(test)]
                    framed: 0,
                    #[cfg(test)]
                    fits: 0,
                    seen_effect_generation: u64::MAX,
                    drawn: Drawn::Black,
                    factor: 1.0,
                }
            })
            .collect();
    }

    fn begin_fade(&mut self) {
        // Nothing was sent yet (the first scene after a start, or after layout mode): cut.
        if self.last_sent.is_empty() {
            return;
        }
        self.fade = Some(Fade { from: self.last_sent.clone(), elapsed_ms: 0.0, running: false });
    }

    /// Every device's frame: black, then each light's colours at its `frame_start`.
    fn merge_devices(&mut self) {
        for device in &mut self.devices {
            device.frame.clear();
            device.frame.resize(device.led_count, Rgb8::BLACK);
        }
        for group in &self.groups {
            for (light, colors) in group.plan.lights.iter().zip(&group.colors) {
                let Some(&index) = self.device_index.get(&light.device_id) else { continue };
                let frame = &mut self.devices[index].frame;
                let start = light.frame_start as usize;
                for (offset, color) in colors.iter().enumerate() {
                    match frame.get_mut(start + offset) {
                        Some(slot) => *slot = *color,
                        None => {
                            // A light's LEDs do not fit the device's frame: the write is
                            // dropped. It is logged once, not on every frame.
                            if !self.warned_out_of_range {
                                self.warned_out_of_range = true;
                                warn!(
                                    device = %light.device_id,
                                    start,
                                    leds = colors.len(),
                                    frame = frame.len(),
                                    "a light's LEDs do not fit the device's frame; the writes past its end are dropped"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    /// The editor's live LEDs: each light's colours after the group's brightness and before the
    /// global stages, at most [`LIGHT_PREVIEW_MAX_FPS`] a second.
    fn light_frame(&mut self, params: &FrameParams) -> Option<LightFrame> {
        if !params.want_light_preview {
            return None;
        }
        if !self.light_preview_pace.due(params.now) {
            return None;
        }
        self.light_preview_pace.mark(params.now);
        let lights = self
            .groups
            .iter()
            .flat_map(|g| g.plan.lights.iter().zip(&g.colors))
            .map(|(light, colors)| (light.light.clone(), colors.clone()))
            .collect();
        Some(LightFrame { lights })
    }

    /// The group preview (#378): the selected group's own canvas times its brightness, at most
    /// [`LIGHT_PREVIEW_MAX_FPS`] a second.
    ///
    /// With no group selected this returns on its first line: nothing is read, copied or
    /// allocated. A group the scene does not hold, or one that plays a pattern, has no picture.
    /// An Off or failed group sends black, so the picture never shows pixels the lights no longer
    /// show.
    fn group_frame(&mut self, params: &FrameParams, generation: u64) -> Option<GroupFrame> {
        let tap = params.group_preview?;
        if !tap_due(
            &mut self.group_frame_pace,
            &mut self.last_group_serial,
            tap.serial,
            params.now,
        ) {
            return None;
        }
        let picture = Self::tap_picture(self.groups.get(tap.index)?, generation, tap.serial)?;
        self.group_frame_pace.mark(params.now);
        self.group_frames_built += 1;
        Some(picture)
    }

    /// The main preview (#837): the picture of the first group that plays something, at the
    /// same rate as the group preview and built by the same code. The engine resolves the tap
    /// over groups with an effect that has not failed, so an Off or failed group is never
    /// chosen; a group that drew black here panicked this frame, and gets no picture rather
    /// than the black the group preview sends for the group it watches.
    fn preview_frame(&mut self, params: &FrameParams, generation: u64) -> Option<GroupFrame> {
        let tap = params.preview?;
        let group = self.groups.get(tap.index)?;
        if group.drawn == Drawn::Black {
            return None;
        }
        if !tap_due(
            &mut self.preview_frame_pace,
            &mut self.last_preview_serial,
            tap.serial,
            params.now,
        ) {
            return None;
        }
        let picture = Self::tap_picture(group, generation, tap.serial)?;
        self.preview_frame_pace.mark(params.now);
        self.group_frames_built += 1;
        Some(picture)
    }

    /// One group's canvas times its brightness, in the preview wire format: the one rendering
    /// both preview taps share. A pattern group has no picture (its canvas is never drawn).
    fn tap_picture(group: &RunGroup, generation: u64, serial: u64) -> Option<GroupFrame> {
        let rgb = match group.drawn {
            Drawn::Pattern => return None,
            Drawn::Black => vec![0; group.canvas.pixels.len() * 3],
            Drawn::Canvas => {
                let mut rgb = Vec::with_capacity(group.canvas.pixels.len() * 3);
                for pixel in &group.canvas.pixels {
                    // The conversion and the brightness the LEDs got (`run_group`).
                    let c = scaled(Rgb8::from_f32(*pixel), group.factor);
                    rgb.extend_from_slice(&[c.r, c.g, c.b]);
                }
                rgb
            }
        };
        Some(GroupFrame {
            generation,
            serial,
            width: group.canvas.width,
            height: group.canvas.height,
            rgb,
        })
    }

    /// How many group pictures this runner has built.
    #[cfg(test)]
    pub fn group_frames_built(&self) -> u64 {
        self.group_frames_built
    }

    /// Global brightness, warmth and the device's white balance, as one gain per channel.
    fn apply_global_stages(&mut self, params: &FrameParams) {
        for device in &mut self.devices {
            let balance = params.white_balance.get(&device.id).copied().unwrap_or([1.0; 3]);
            let gain = [0, 1, 2].map(|i| params.brightness * params.warmth[i] * balance[i]);
            if gain.iter().any(|g| *g < 1.0) {
                for c in device.frame.iter_mut() {
                    let f = c.to_f32();
                    *c = Rgb8::from_f32([f[0] * gain[0], f[1] * gain[1], f[2] * gain[2]]);
                }
            }
        }
    }

    /// Blends the frames last sent into this scene's while a fade runs.
    fn apply_fade(&mut self, dt: f32) {
        let Some(fade) = self.fade.as_mut() else { return };
        let fade_ms = SCENE_FADE_MS as f32;
        if fade.running {
            fade.elapsed_ms += (dt * 1000.0).min(fade_ms / FADE_MAX_STEP_DIVISOR);
        } else {
            fade.running = true;
        }
        let t = fade.elapsed_ms / fade_ms;
        if t >= 1.0 {
            self.fade = None;
            return;
        }
        for device in &mut self.devices {
            // A device that was not there, or changed its LED count, has nothing to fade from.
            let Some(from) = fade.from.get(&device.id).filter(|f| f.len() == device.frame.len())
            else {
                continue;
            };
            for (to, from) in device.frame.iter_mut().zip(from) {
                *to = Rgb8::new(
                    lerp(from.r, to.r, t),
                    lerp(from.g, to.g, t),
                    lerp(from.b, to.b, t),
                );
            }
        }
    }
}

fn lerp(from: u8, to: u8, t: f32) -> u8 {
    let (a, b) = (f32::from(from), f32::from(to));
    (a + (b - a) * t).round().clamp(0.0, 255.0) as u8
}

/// The plan's samples are in the group's canvas units (320x200); the canvas is `scale` of that.
fn scale_plan(plan: &mut GroupPlan, scale: f32) {
    for light in &mut plan.lights {
        for led in &mut light.leds {
            led.center_x *= scale;
            led.center_y *= scale;
            led.bounds = led.bounds.map(|v| v * scale);
        }
    }
}

/// Reads the screen and audio once, when any live group asks for them.
fn read_captures(
    works: &[GroupWork],
    source: Option<&Arc<dyn InputSource>>,
) -> (Option<Arc<ScreenFrame>>, Option<Arc<AudioSpectrum>>) {
    let live = || works.iter().filter(|w| !w.failed && w.effect.is_some());
    let screen = live().any(|w| w.needs.screen).then(|| source?.screen()).flatten();
    let audio = live().any(|w| w.needs.audio).then(|| source?.audio()).flatten();
    (screen, audio)
}

/// One group's frame: its effect on its canvas, then its lights sampled and scaled. Returns the
/// effect going back to the state, and whether it panicked this frame.
fn run_group(
    group: &mut RunGroup,
    work: GroupWork,
    dt: f32,
    screen: &Option<Arc<ScreenFrame>>,
    audio: &Option<Arc<AudioSpectrum>>,
) -> (GroupDone, bool) {
    let mut effect = work.effect;
    let is_pattern = effect.as_deref().and_then(|e| e.as_pattern()).is_some();
    // A new effect never starts from the previous effect's frame. A pattern is fitted here too:
    // a new effect, a new plan and a resized zone all change the generation, and a frame never
    // does. A pattern never draws on its canvas, so the canvas is not cleared for one.
    if group.seen_effect_generation != work.effect_generation {
        group.seen_effect_generation = work.effect_generation;
        if !is_pattern {
            group.canvas.fill([0.0; 3]);
        }
        group.fit_group(effect.as_deref());
    }

    let mut failure: Option<String> = None;
    let mut runtime_failure: Option<String> = None;
    // A pattern is read, never drawn: `init` and `update` are not called for one.
    if !is_pattern {
        if let Some(e) = effect.as_mut() {
            if let Some(props) = work.pending_props.as_ref() {
                if let Err(payload) = guarded_call(|| e.init(props)) {
                    report_effect_panic(e.as_ref(), "init", &payload);
                    failure = Some(panic_text(&payload));
                }
            }
            if failure.is_none() {
                let inputs = Inputs {
                    time: work.started.elapsed().as_secs_f64(),
                    screen: screen.clone(),
                    audio: audio.clone(),
                };
                let canvas = &mut group.canvas;
                if let Err(payload) = guarded_call(|| e.update(dt, canvas, &inputs)) {
                    report_effect_panic(e.as_ref(), "update", &payload);
                    failure = Some(panic_text(&payload));
                } else {
                    // An effect that keeps failing its own frames reports it here; one that has
                    // recovered answers `None` and runs again.
                    runtime_failure = e.failure();
                }
            }
        }
    }

    // A group with no effect, or one that has failed, is black. A pattern group copies the
    // colours fitted for each light; a canvas group samples the canvas. A script that keeps
    // failing is only reported: the group still draws while its effect keeps being called.
    let live = !work.failed && failure.is_none() && effect.is_some();
    let factor = f32::from(work.brightness.min(100)) / 100.0;
    group.factor = factor;
    group.drawn = if !live {
        Drawn::Black
    } else if is_pattern {
        Drawn::Pattern
    } else {
        Drawn::Canvas
    };
    // The effect's clock: a spinning pattern is turned from it and a pattern of several frames
    // picks its frame from it; every other pattern never reads it.
    // A still pattern, a canvas effect and a group that is not live never read the clock here.
    let clocked = live && is_pattern && (group.spin.is_some() || group.frames.is_some());
    let secs = if clocked { work.started.elapsed().as_secs_f64() } else { 0.0 };
    let spin_clock = group.spin.as_ref().filter(|_| live && is_pattern).map(|spin| (spin.turns_per_s, secs));
    // Which frame shows, or which two blend, is the same for every light of the group.
    let beat = group
        .frames
        .as_ref()
        .filter(|_| live && is_pattern)
        .map(|play| play.timeline.at(secs * 1000.0));
    // A sequence (#468): the whole run (every light's LEDs end to end) is blended or turned ONCE
    // per tick into `run_colors`, and each light below takes its slice of it. A still run reads
    // `fitted`, which already holds each light's slice, so it does no per-tick work.
    let run_ready = group.run && live && is_pattern && {
        let RunGroup { frames, spin, run_colors, .. } = &mut *group;
        let played = match (beat, frames.as_mut()) {
            (Some(beat), Some(play)) => play_frames(play, 0, beat, spin_clock, run_colors),
            _ => match spin_clock
                .and_then(|(turns, t)| spin.as_ref().and_then(|s| s.sources.first()).map(|src| (turns, t, src)))
            {
                Some((turns, t, source)) => {
                    source.at(turns, t, run_colors);
                    true
                }
                None => false,
            },
        };
        #[cfg(test)]
        if played {
            if group.frames.is_some() {
                group.framed += 1;
            } else {
                group.spun += 1;
            }
        }
        played
    };
    for (index, (light, out)) in
        group.plan.lights.iter().zip(group.colors.iter_mut()).enumerate()
    {
        match group.fitted.get(index).map(Vec::as_slice) {
            Some(fitted) if live && !fitted.is_empty() => {
                let reversed = group.reversed.get(index).copied().unwrap_or(false);
                let first_led = group.first_led.get(index).copied().flatten();
                if group.run {
                    // This light's slice of the run, in position order; its own LED order next.
                    out.clear();
                    if run_ready {
                        let start = group.run_starts.get(index).copied().unwrap_or(0);
                        let end = (start + fitted.len()).min(group.run_colors.len());
                        out.extend_from_slice(group.run_colors.get(start..end).unwrap_or(&[]));
                    } else {
                        out.extend_from_slice(fitted);
                    }
                    apply_led_order(out, first_led, reversed);
                    scale_light(out, factor);
                    continue;
                }
                let framed = match (beat, group.frames.as_mut()) {
                    (Some(beat), Some(play)) => play_frames(play, index, beat, spin_clock, out),
                    _ => false,
                };
                if framed {
                    #[cfg(test)]
                    {
                        group.framed += 1;
                    }
                } else {
                    let spun = spin_clock
                        .and_then(|clock| group.spin.as_ref().map(|spin| (clock, &spin.sources)))
                        .and_then(|((turns, t), sources)| sources.get(index).map(|s| (turns, t, s)));
                    if let Some((turns, t, source)) = spun {
                        // Turn in position order; the light's LED order comes after.
                        source.at(turns, t, out);
                        #[cfg(test)]
                        {
                            group.spun += 1;
                        }
                    } else {
                        out.clear();
                        out.extend_from_slice(fitted);
                    }
                }
                // The one place the pattern path applies a light's LED order, after fit, spin and
                // frames and before brightness (#468). The canvas path uses the same helper.
                apply_led_order(out, first_led, reversed);
                scale_light(out, factor);
            }
            _ if live => {
                // #427: ask the effect for this light's own colours first. An effect that works
                // them out itself (a mixed stack) answers true with one colour per LED in `out`;
                // the canvas the stage shows is never touched. The default answers false and the
                // light is sampled from the canvas exactly as before.
                let arrangement = group
                    .shapes
                    .get(index)
                    .map(|(_, arrangement)| *arrangement)
                    .unwrap_or(Arrangement::Strip);
                let answered = effect.as_mut().is_some_and(|e| {
                    e.led_colours(
                        LightLeds { id: &light.light, arrangement, leds: &light.leds },
                        out,
                    )
                });
                // The contract is one colour per LED; keep the frame the right size even if an
                // effect answered true with a short or overlong vector.
                if answered {
                    out.resize(light.leds.len(), Rgb8::BLACK);
                }
                if !answered {
                    // #400: an effect whose meaning is how high its picture reaches asks for the
                    // column, and then a strip light reads the mean of its cell's x-range over the
                    // canvas's full height. A ring keeps the cell: its LEDs sit on a circle, so a
                    // column would give the top and the bottom LED one colour. Every other effect,
                    // and every grid and single light in any group, reads the cell as before.
                    let column = work.strip_read == StripRead::Column
                        && arrangement == Arrangement::Strip;
                    if column {
                        sampling::sample_led_columns(
                            &group.canvas.pixels,
                            group.canvas.width,
                            group.canvas.height,
                            &light.leds,
                            out,
                        );
                    } else {
                        sampling::sample_leds(
                            &group.canvas.pixels,
                            group.canvas.width,
                            group.canvas.height,
                            &light.leds,
                            SCENE_SAMPLING,
                            out,
                        );
                    }
                }
                scale_light(out, factor);
            }
            _ => {
                out.clear();
                out.resize(light.leds.len(), Rgb8::BLACK);
            }
        }
    }

    let panicked = failure.is_some();
    (
        GroupDone {
            index: work.index,
            effect,
            effect_generation: work.effect_generation,
            failure,
            runtime_failure,
        },
        panicked,
    )
}

/// One light of a pattern of several frames (#468): the frame the beat names, or the blend of two,
/// then the spin of it, all in position order. The light's `first_led` and `reversed` are applied
/// by the caller through [`apply_led_order`], after this returns. Returns false when the light has
/// no frames fitted (the caller then plays the first frame as a still one). Allocation-free once
/// the buffers have grown.
fn play_frames(
    play: &mut FramePlay,
    index: usize,
    beat: Beat,
    spin: Option<(f64, f64)>,
    out: &mut Vec<Rgb8>,
) -> bool {
    let FramePlay { frames, blended, .. } = play;
    let (Some(set), Some(scratch)) = (frames.get(index), blended.get_mut(index)) else {
        return false;
    };
    pattern_play::render(set.as_slice(), scratch, beat, spin, out)
}

/// Multiplies every colour of one light by the group's brightness (`factor` is 0.0..=1.0).
fn scale_light(colors: &mut [Rgb8], factor: f32) {
    if factor < 1.0 {
        for c in colors.iter_mut() {
            *c = scaled(*c, factor);
        }
    }
}

/// One colour times the group's brightness (`factor` is 0.0..=1.0). The one place the LEDs and
/// the group preview share the arithmetic, so the picture and the lights agree to the bit.
fn scaled(color: Rgb8, factor: f32) -> Rgb8 {
    if factor >= 1.0 {
        return color;
    }
    let f = color.to_f32();
    Rgb8::from_f32([f[0] * factor, f[1] * factor, f[2] * factor])
}

#[cfg(test)]
mod tests {
    use super::*;
    use canvas_proto::device::{DeviceKind, ZoneInfo, ZoneKind};
    use canvas_proto::layout::{CANVAS_HEIGHT, CANVAS_WIDTH};
    use canvas_proto::pattern::{BuiltOn, Frame as PatternFrame, Motion, Pattern};
    use canvas_proto::props::PropertySchema;
    use canvas_proto::scene::{zone_light_id, Arrangement};
    use std::sync::atomic::{AtomicU32, Ordering};

    use crate::geometry::LedSample;

    fn strip_device(id: &str, leds: u32) -> DeviceInfo {
        DeviceInfo {
            id: DeviceId(id.to_string()),
            name: id.to_string(),
            vendor: "test".into(),
            kind: DeviceKind::Other,
            adapter: "fake".into(),
            adapter_index: 0,
            serial: String::new(),
            location: String::new(),
            zones: vec![ZoneInfo {
                index: 0,
                name: "zone0".into(),
                kind: ZoneKind::Linear,
                led_count: leds,
                min_leds: leds,
                max_leds: leds,
                resizable: false,
            }],
            connected: true,
        }
    }

    fn light(id: &str) -> Light {
        let device_id = DeviceId(id.to_string());
        Light {
            id: zone_light_id(&device_id, 0),
            device_id,
            zone_index: 0,
            leds: None,
            name: None,
            arrangement: Arrangement::Strip,
            reversed: false,
            kind: None,
            copies: None,
            first_led: None,
            extra: Default::default(),
        }
    }

    fn state(group_members: &[&str], lights: Vec<Light>) -> SceneState {
        SceneState {
            generation: 1,
            lights,
            groups: vec![GroupSlot {
                id: "g".into(),
                members: group_members.iter().map(|m| m.to_string()).collect(),
                mode: GroupMode::FlowAcross,
                sequence: None,
                brightness: 100,
                effect: None,
                needs: InputNeeds::default(),
                strip_read: StripRead::Cell,
                effect_generation: 1,
                started: Instant::now(),
                timing: None,
                pending_props: None,
                failed: None,
                runtime_failure: None,
            }],
            fade_pending: false,
        }
    }

    fn params() -> FrameParams {
        FrameParams {
            dt: 1.0 / 30.0,
            now: Instant::now(),
            brightness: 1.0,
            warmth: [1.0; 3],
            white_balance: Arc::new(HashMap::new()),
            input_source: None,
            want_light_preview: false,
            group_preview: None,
            preview: None,
        }
    }

    /// One frame: the scene hands the runner its groups, the runner renders them, and the effects
    /// go back to the scene as the engine's loop puts them back.
    fn frame(scene: &mut SceneState, runner: &mut SceneRunner, devices: &[DeviceInfo]) {
        frame_with(scene, runner, devices, &params());
    }

    fn frame_with(
        scene: &mut SceneState,
        runner: &mut SceneRunner,
        devices: &[DeviceInfo],
        params: &FrameParams,
    ) {
        let generation = runner.generation();
        let works = runner.take_works();
        let input = scene.take_input(devices, generation, works);
        runner.render(input, params);
        let mut done = std::mem::take(runner.done());
        let superseded = scene.put_back(&mut done);
        assert!(superseded.is_empty(), "one frame supersedes no effect");
    }

    // ------------------------------------------------------------ patterns (0.16.0, #339)

    const RED: Rgb8 = Rgb8::new(255, 0, 0);
    const GREEN: Rgb8 = Rgb8::new(0, 255, 0);
    const BLUE: Rgb8 = Rgb8::new(0, 0, 255);

    /// `n` colours, no two alike and none of them off.
    fn ramp(n: usize) -> Vec<Rgb8> {
        (0..n).map(|i| Rgb8::new((i % 256) as u8, (i / 256) as u8, 1)).collect()
    }

    /// The whole of zone 0 of device `id`, as a ring.
    fn ring(id: &str) -> Light {
        let mut light = light(id);
        light.arrangement = Arrangement::Ring;
        light
    }

    /// A pattern of one frame, built on `leds` LEDs of `arrangement`.
    fn pattern_on(leds: u32, arrangement: Arrangement, colors: Vec<Rgb8>) -> Pattern {
        pattern_with(vec![PatternFrame { colors, hold: 0, transition: None, extra: Default::default() }], leds, arrangement)
    }

    fn pattern_with(frames: Vec<PatternFrame>, leds: u32, arrangement: Arrangement) -> Pattern {
        Pattern {
            rev: 0,
            id: "pattern:Test".into(),
            built_on: BuiltOn { led_count: leds, arrangement, grid: None , extra: Default::default() },
            frames,
            motion: Motion::none(),
            playback: None,
            extra: Default::default(),
        }
    }

    /// A pattern as an effect: the engine reads its colours and never calls `init` or `update`.
    struct PatternTestEffect {
        pattern: Pattern,
        inits: Arc<AtomicU32>,
        updates: Arc<AtomicU32>,
    }

    impl PatternTestEffect {
        fn new(pattern: Pattern) -> Self {
            Self { pattern, inits: Arc::new(AtomicU32::new(0)), updates: Arc::new(AtomicU32::new(0)) }
        }
    }

    impl Effect for PatternTestEffect {
        fn schema(&self) -> PropertySchema {
            PropertySchema {
                id: self.pattern.id.clone(),
                name: self.pattern.name().to_string(),
                description: "A test pattern.".into(),
                needs: InputNeeds::default(),
                properties: vec![],
                presets: vec![],
                thumbnail: None,
            }
        }

        fn init(&mut self, _props: &Props) {
            self.inits.fetch_add(1, Ordering::AcqRel);
        }

        fn update(&mut self, _dt: f32, _canvas: &mut Canvas, _inputs: &Inputs) {
            self.updates.fetch_add(1, Ordering::AcqRel);
        }

        fn as_pattern(&self) -> Option<&Pattern> {
            Some(&self.pattern)
        }
    }

    /// One group of `members`, playing `effect` at `brightness`.
    ///
    /// The strip read comes from the effect, read once here as the engine reads it when the
    /// effect is installed (#400).
    fn state_playing(
        members: &[&str],
        lights: Vec<Light>,
        effect: Option<Box<dyn Effect>>,
        brightness: u8,
    ) -> SceneState {
        let mut scene = state(members, lights);
        scene.groups[0].strip_read = effect.as_deref().map(|e| e.strip_read()).unwrap_or_default();
        scene.groups[0].effect = effect;
        scene.groups[0].brightness = brightness;
        scene
    }

    fn take(runner: &mut SceneRunner, id: &str, leds: u32) -> Vec<Rgb8> {
        runner.take_frame(&DeviceId(id.into()), leds as usize).expect("a frame of the right length")
    }

    #[test]
    fn a_pattern_group_writes_its_colours_by_led() {
        let mut colors = vec![Rgb8::BLACK; 12];
        colors[0] = RED;
        let effect = PatternTestEffect::new(pattern_on(12, Arrangement::Ring, colors));
        let (inits, updates) = (effect.inits.clone(), effect.updates.clone());
        let mut scene =
            state_playing(&["d1#z0"], vec![ring("d1")], Some(Box::new(effect)), 100);
        let mut runner = SceneRunner::new();
        let devices = vec![strip_device("d1", 12)];
        frame(&mut scene, &mut runner, &devices);
        let frame = take(&mut runner, "d1", 12);
        assert_eq!(frame[0], RED, "{frame:?}");
        assert!(frame[1..].iter().all(|c| *c == Rgb8::BLACK), "{frame:?}");
        assert_eq!(inits.load(Ordering::Acquire), 0, "a pattern is never initialised");
        assert_eq!(updates.load(Ordering::Acquire), 0, "a pattern never draws a canvas");
        let canvas = &runner.groups[0].canvas;
        assert!(
            canvas.pixels.iter().all(|p| *p == [0.0; 3]),
            "a pattern's canvas is never filled or sampled"
        );
    }

    #[test]
    fn a_pattern_plays_identically_on_every_light_of_its_kind() {
        let source = ramp(12);
        let effect = PatternTestEffect::new(pattern_on(12, Arrangement::Ring, source.clone()));
        let mut scene = state_playing(
            &["d1#z0", "d2#z0", "d3#z0"],
            vec![ring("d1"), ring("d2"), ring("d3")],
            Some(Box::new(effect)),
            100,
        );
        let mut runner = SceneRunner::new();
        let devices =
            vec![strip_device("d1", 12), strip_device("d2", 12), strip_device("d3", 12)];
        frame(&mut scene, &mut runner, &devices);
        for id in ["d1", "d2", "d3"] {
            let frame = take(&mut runner, id, 12);
            assert_eq!(frame, source, "{id} plays the pattern as built");
        }
    }

    #[test]
    fn off_leds_stay_black() {
        let mut colors = vec![Rgb8::BLACK; 16];
        colors[4] = GREEN;
        colors[9] = RED;
        let effect = PatternTestEffect::new(pattern_on(16, Arrangement::Strip, colors));
        let mut scene = state_playing(&["d1#z0"], vec![light("d1")], Some(Box::new(effect)), 100);
        let mut runner = SceneRunner::new();
        let devices = vec![strip_device("d1", 16)];
        frame(&mut scene, &mut runner, &devices);
        let frame = take(&mut runner, "d1", 16);
        for (i, color) in frame.iter().enumerate() {
            let want = match i {
                4 => GREEN,
                9 => RED,
                _ => Rgb8::BLACK,
            };
            assert_eq!(*color, want, "LED {i}: {frame:?}");
        }
    }

    #[test]
    fn group_brightness_and_global_stages_apply_after_the_pattern() {
        let source = vec![Rgb8::new(200, 200, 200); 12];
        let effect = PatternTestEffect::new(pattern_on(12, Arrangement::Ring, source));
        let mut scene =
            state_playing(&["d1#z0"], vec![ring("d1")], Some(Box::new(effect)), 50);
        let mut runner = SceneRunner::new();
        let devices = vec![strip_device("d1", 12)];
        let mut params = params();
        params.brightness = 0.5;
        params.warmth = [1.0, 0.5, 0.5];
        params.white_balance =
            Arc::new(HashMap::from([(DeviceId("d1".into()), [1.0, 1.0, 0.5])]));
        frame_with(&mut scene, &mut runner, &devices, &params);
        let frame = take(&mut runner, "d1", 12);
        // 200 at the group's 50% is 100; the global stages take it to 50 red, 25 green and
        // 200 x 0.125 = 25 (then the white balance's half) = 13 blue.
        for c in &frame {
            assert!((49..=51).contains(&c.r), "red at 50: {frame:?}");
            assert!((24..=26).contains(&c.g), "green at 25: {frame:?}");
            assert!((12..=14).contains(&c.b), "blue at 13: {frame:?}");
        }
    }

    #[test]
    fn a_stretched_light_gets_the_stretched_colours() {
        let source = ramp(12);
        let effect = PatternTestEffect::new(pattern_on(12, Arrangement::Ring, source.clone()));
        let mut scene =
            state_playing(&["d1#z0"], vec![ring("d1")], Some(Box::new(effect)), 100);
        let mut runner = SceneRunner::new();
        let devices = vec![strip_device("d1", 24)];
        frame(&mut scene, &mut runner, &devices);
        let frame = take(&mut runner, "d1", 24);
        assert_eq!(frame.len(), 24);
        assert_eq!(frame[0], source[0], "the top LED stays at the top");
        assert_eq!(frame[1], source[1]);
        assert_eq!(frame[12], source[6], "half way round stays half way round");
        // Round ties up, so the LED just short of the wrap reads the pattern's last colour.
        assert_eq!(frame[22], source[11]);
    }

    #[test]
    fn a_two_frame_pattern_with_no_time_in_it_plays_its_first_frame() {
        let first = ramp(12);
        let mut second = vec![BLUE; 12];
        second[0] = GREEN;
        let pattern = pattern_with(
            vec![
                PatternFrame { colors: first.clone(), hold: 0, transition: None, extra: Default::default() },
                PatternFrame { colors: second, hold: 0, transition: None, extra: Default::default() },
            ],
            12,
            Arrangement::Strip,
        );
        let effect = PatternTestEffect::new(pattern);
        let mut scene = state_playing(&["d1#z0"], vec![light("d1")], Some(Box::new(effect)), 100);
        let mut runner = SceneRunner::new();
        let devices = vec![strip_device("d1", 12)];
        for _ in 0..5 {
            frame(&mut scene, &mut runner, &devices);
            let frame = take(&mut runner, "d1", 12);
            assert_eq!(frame, first, "a pattern whose frames take no time stays on frame 0");
        }
    }

    #[test]
    fn a_reversed_light_shows_the_pattern_the_other_way_round() {
        let mut colors = vec![Rgb8::BLACK; 12];
        colors[0] = RED;
        let effect = PatternTestEffect::new(pattern_on(12, Arrangement::Strip, colors));
        let mut reversed = light("d2");
        reversed.reversed = true;
        let mut scene = state_playing(
            &["d1#z0", "d2#z0"],
            vec![light("d1"), reversed],
            Some(Box::new(effect)),
            100,
        );
        let mut runner = SceneRunner::new();
        let devices = vec![strip_device("d1", 12), strip_device("d2", 12)];
        frame(&mut scene, &mut runner, &devices);
        let plain = take(&mut runner, "d1", 12);
        let flipped = take(&mut runner, "d2", 12);
        assert_eq!(plain[0], RED, "the plain light shows LED 0 at the start: {plain:?}");
        assert_eq!(flipped[11], RED, "the reversed light shows it at the end: {flipped:?}");
        assert_eq!(flipped[0], Rgb8::BLACK);
        assert!(plain[1..].iter().all(|c| *c == Rgb8::BLACK));
        assert!(flipped[..11].iter().all(|c| *c == Rgb8::BLACK));
    }

    // ---------------------------------------------------------- first LED (#468, phase 3)

    /// The class test over both paths and both directions (#468): a pattern and a canvas effect on
    /// a light whose first LED is physical LED `FIRST` must agree on which LED is position 0 and
    /// which LED holds position `p`. Forward, position `p` is on LED `FIRST + p`; reversed, on
    /// LED `FIRST - p` (wrapping): the first LED stays first and `reversed` sets the way from it.
    #[test]
    fn a_pattern_and_a_canvas_effect_agree_which_led_is_first() {
        const FIRST: usize = 3;
        const N: u32 = 8;
        let n = N as usize;
        let device = strip_device("d1", N);
        let pattern = |first: Option<u32>, reversed: bool| {
            let mut light = light("d1");
            light.first_led = first;
            light.reversed = reversed;
            let effect =
                PatternTestEffect::new(pattern_on(N, Arrangement::Strip, ramp(N as usize)));
            let mut scene = state_playing(&["d1#z0"], vec![light], Some(Box::new(effect)), 100);
            let mut runner = SceneRunner::new();
            frame(&mut scene, &mut runner, std::slice::from_ref(&device));
            take(&mut runner, "d1", N)
        };
        let canvas = |first: Option<u32>, reversed: bool| {
            let mut light = light("d1");
            light.first_led = first;
            light.reversed = reversed;
            let mut scene =
                state_playing(&["d1#z0"], vec![light], Some(Box::new(HorizontalRamp)), 100);
            let mut runner = SceneRunner::new();
            frame(&mut scene, &mut runner, std::slice::from_ref(&device));
            take(&mut runner, "d1", N)
        };
        let pattern_plain = pattern(None, false);
        let canvas_plain = canvas(None, false);
        assert_ne!(pattern_plain[0], pattern_plain[FIRST], "a ramp tells the LEDs apart");

        for reversed in [false, true] {
            let pattern_first = pattern(Some(FIRST as u32), reversed);
            let canvas_first = canvas(Some(FIRST as u32), reversed);
            for p in 0..n {
                let led = if reversed { (FIRST + n - p) % n } else { (FIRST + p) % n };
                assert_eq!(
                    pattern_first[led], pattern_plain[p],
                    "pattern path, reversed={reversed}: position {p} is on LED {led}: {pattern_first:?}"
                );
                assert_eq!(
                    canvas_first[led], canvas_plain[p],
                    "canvas path, reversed={reversed}: position {p} is on LED {led}: {canvas_first:?}"
                );
            }
        }
    }

    /// `first_led` `None` leaves the byte stream exactly as it was before #468: a plain pattern
    /// copies its frame, and `reversed` still flips the whole run.
    #[test]
    fn first_led_none_is_byte_identical_to_the_plain_run() {
        let source = ramp(8);
        let run = |first: Option<u32>, reversed: bool| {
            let mut light = light("d1");
            light.first_led = first;
            light.reversed = reversed;
            let effect = PatternTestEffect::new(pattern_on(8, Arrangement::Strip, source.clone()));
            let mut scene = state_playing(&["d1#z0"], vec![light], Some(Box::new(effect)), 100);
            let mut runner = SceneRunner::new();
            frame(&mut scene, &mut runner, &[strip_device("d1", 8)]);
            take(&mut runner, "d1", 8)
        };
        assert_eq!(run(None, false), source, "None is the plain frame");
        let mut flipped = source.clone();
        flipped.reverse();
        assert_eq!(run(None, true), flipped, "None keeps the old full reversal");
        assert_eq!(run(Some(0), false), source, "an explicit 0 is the same as None");
    }

    /// The first LED stays first in both directions (#468): physical LED 3 is position 0 whether
    /// the run goes forward (positions 0..7 on LEDs 3,4,5,6,7,0,1,2) or back (on LEDs 3,2,1,0,7,6,5,4).
    #[test]
    fn reversed_runs_back_from_the_first_led() {
        let source = ramp(8);
        let run = |first: Option<u32>, reversed: bool| {
            let mut light = light("d1");
            light.first_led = first;
            light.reversed = reversed;
            let effect = PatternTestEffect::new(pattern_on(8, Arrangement::Strip, source.clone()));
            let mut scene = state_playing(&["d1#z0"], vec![light], Some(Box::new(effect)), 100);
            let mut runner = SceneRunner::new();
            frame(&mut scene, &mut runner, &[strip_device("d1", 8)]);
            take(&mut runner, "d1", 8)
        };
        // The colour on physical LED `led` is position `p` of the run; position 0 sits on LED 3.
        let back = run(Some(3), true);
        let forward = run(Some(3), false);
        assert_eq!(back[3], source[0], "reversed: LED 3 is position 0: {back:?}");
        assert_eq!(forward[3], source[0], "forward: LED 3 is position 0: {forward:?}");
        // Position p sits on LED (3 - p) mod 8 going back.
        let wanted: Vec<_> = [3usize, 2, 1, 0, 7, 6, 5, 4].iter().map(|led| back[*led]).collect();
        assert_eq!(wanted, source, "positions 0..8 of the reversed run read the pattern in order");
        // An explicit first LED of 0 on a reversed light starts at LED 0 and runs back from it.
        let zero = run(Some(0), true);
        assert_eq!(zero[0], source[0], "LED 0 first, running back: {zero:?}");
        assert_eq!(zero[7], source[1], "and LED 7 second: {zero:?}");
    }

    /// A first LED at or past the light's LED count no longer fits, so it is dropped: the run
    /// plays from LED 0 instead of wrapping back into the middle (#468).
    #[test]
    fn a_first_led_past_the_light_is_dropped() {
        let source = ramp(8);
        let mut light = light("d1");
        light.first_led = Some(12);
        let effect = PatternTestEffect::new(pattern_on(8, Arrangement::Strip, source.clone()));
        let mut scene = state_playing(&["d1#z0"], vec![light], Some(Box::new(effect)), 100);
        let mut runner = SceneRunner::new();
        frame(&mut scene, &mut runner, &[strip_device("d1", 8)]);
        assert_eq!(take(&mut runner, "d1", 8), source, "an out-of-range first LED plays plain");
    }

    /// A frame built for the old LED count of a zone is never handed to a sink that expects the
    /// new one (Review Focus 2), and the frame of the right length is.
    #[test]
    fn a_frame_of_the_old_length_is_dropped_not_sent() {
        let mut scene = state(&["d1#z0"], vec![light("d1")]);
        let mut runner = SceneRunner::new();
        let devices = vec![strip_device("d1", 12)];
        frame(&mut scene, &mut runner, &devices);
        let id = DeviceId("d1".into());
        // The zone grew to 20 LEDs after the frame was built: its sink now expects 20.
        assert_eq!(runner.take_frame(&id, 20), None, "a 12-LED frame for a 20-LED sink");

        frame(&mut scene, &mut runner, &devices);
        let frame = runner.take_frame(&id, 12).expect("a frame of the right length");
        assert_eq!(frame.len(), 12);
    }

    /// The plan is rebuilt when the scene is replaced with the zone's new size: the next frame
    /// has the new length.
    #[test]
    fn a_new_scene_rebuilds_the_frame_to_the_new_length() {
        let mut runner = SceneRunner::new();
        let mut scene = state(&["d1#z0"], vec![light("d1")]);
        frame(&mut scene, &mut runner, &[strip_device("d1", 12)]);
        let mut scene = state(&["d1#z0"], vec![light("d1")]);
        scene.generation = 2;
        frame(&mut scene, &mut runner, &[strip_device("d1", 20)]);
        let frame = runner.take_frame(&DeviceId("d1".into()), 20).expect("a 20-LED frame");
        assert_eq!(frame.len(), 20);
    }

    #[test]
    fn scale_plan_scales_centres_and_cells() {
        let mut plan = build_group_plan(
            &["d1#z0".to_string()],
            GroupMode::FlowAcross,
            &[light("d1")],
            &[strip_device("d1", 4)],
        );
        let before = plan.lights[0].leds[1];
        scale_plan(&mut plan, SCENE_RENDER_SCALE);
        let after = &plan.lights[0].leds[1];
        assert!((after.center_x - before.center_x * SCENE_RENDER_SCALE).abs() < 1e-4);
        assert!((after.bounds[2] - before.bounds[2] * SCENE_RENDER_SCALE).abs() < 1e-4);
    }

    #[test]
    fn the_scene_canvas_is_80_by_50() {
        let canvas = Canvas::with_scale(SCENE_RENDER_SCALE);
        assert_eq!((canvas.width, canvas.height), (80, 50));
    }

    // ------------------------------------------------ strip sampling (#372)

    /// Purple Rain, the scene that showed only the microphone moving: Density 252, Speed
    /// 247, drops #552b7b over #1b003c.
    fn purple_rain_props() -> Props {
        use canvas_proto::props::PropValue;
        Props::from([
            ("drop_color".to_string(), PropValue::Color(Rgb8::new(0x55, 0x2b, 0x7b))),
            ("background".to_string(), PropValue::Color(Rgb8::new(0x1b, 0x00, 0x3c))),
            ("density".to_string(), PropValue::Number(252.0)),
            ("speed".to_string(), PropValue::Number(247.0)),
        ])
    }

    /// Frames run before the ranges are counted: 4 s at 30 fps, past Rain's fill-in.
    const RAIN_WARMUP_FRAMES: usize = 120;

    /// A group of `ids` (each a strip), playing seeded Purple Rain in `mode`.
    fn rain_scene(ids: &[&str], mode: GroupMode) -> SceneState {
        let members: Vec<String> = ids.iter().map(|id| format!("{id}#z0")).collect();
        let member_refs: Vec<&str> = members.iter().map(String::as_str).collect();
        let mut scene = state_playing(
            &member_refs,
            ids.iter().map(|id| light(id)).collect(),
            Some(Box::new(canvas_effects::rain::Rain::with_seed(372))),
            100,
        );
        scene.groups[0].mode = mode;
        scene.groups[0].pending_props = Some(purple_rain_props());
        scene
    }

    /// Runs `frames` frames at 30 fps and returns, for each LED of each device in `ids`
    /// (id and LED count), the per channel (min, max) it showed.
    fn run_ranges(
        scene: &mut SceneState,
        runner: &mut SceneRunner,
        devices: &[DeviceInfo],
        ids: &[(&str, u32)],
        frames: usize,
    ) -> Vec<Vec<[(u8, u8); 3]>> {
        let mut ranges: Vec<Vec<[(u8, u8); 3]>> =
            ids.iter().map(|(_, leds)| vec![[(255u8, 0u8); 3]; *leds as usize]).collect();
        // Rain starts with its drops above the canvas and needs about three seconds to fill it;
        // those frames show the fill-in, not the steady rain, so they are run and not counted.
        for _ in 0..RAIN_WARMUP_FRAMES {
            frame(scene, runner, devices);
        }
        for _ in 0..frames {
            frame(scene, runner, devices);
            for ((id, leds), device) in ids.iter().zip(ranges.iter_mut()) {
                for (range, c) in device.iter_mut().zip(take(runner, id, *leds)) {
                    for (slot, v) in range.iter_mut().zip([c.r, c.g, c.b]) {
                        slot.0 = slot.0.min(v);
                        slot.1 = slot.1.max(v);
                    }
                }
            }
        }
        ranges
    }

    /// The largest per-channel range of each LED.
    fn widest(ranges: &[[(u8, u8); 3]]) -> Vec<u8> {
        ranges
            .iter()
            .map(|r| r.iter().map(|(lo, hi)| hi.saturating_sub(*lo)).max().unwrap_or(0))
            .collect()
    }

    /// The mean of a list of per-LED figures, 0.0 for an empty one.
    fn mean(values: &[f64]) -> f64 {
        if values.is_empty() {
            0.0
        } else {
            values.iter().sum::<f64>() / values.len() as f64
        }
    }

    /// Installs `effect` in the scene's one group the way the engine does when a group's effect
    /// changes (#400): initialised with `props`, its strip read asked once here, and the
    /// generation moved so the runner starts the new picture on a clear canvas.
    fn install_effect(scene: &mut SceneState, mut effect: Box<dyn Effect>, props: &Props) {
        effect.init(props);
        let read = effect.strip_read();
        let generation = scene.groups[0].effect_generation + 1;
        // `install` hands back the effect it replaced, for the caller to drop.
        drop(scene.groups[0].install(Some(effect), InputNeeds::default(), read, None, generation));
    }

    /// Replacing a group's effect changes how the strip reads it each time (#400): Rain asks
    /// for the cell, Fire for the column, and back to Rain.
    ///
    /// Rain's picture is blue on blue, so every LED reads blue however it is sampled. Fire's
    /// flame burns at the bottom of the canvas: a column read sees it, and the cell at
    /// mid-height reads black, so the orange is the proof that the new reading reached the
    /// strip. Rain again puts the blue back.
    #[test]
    fn replacing_a_groups_effect_changes_how_the_strip_reads_it() {
        let mut scene = rain_scene(&["d1"], GroupMode::EachItsOwn);
        let mut runner = SceneRunner::new();
        let devices = vec![strip_device("d1", 8)];

        for _ in 0..4 {
            frame(&mut scene, &mut runner, &devices);
        }
        let rain = take(&mut runner, "d1", 8);
        assert_eq!(scene.groups[0].strip_read, StripRead::Cell, "Rain reads the cell");
        assert!(rain.iter().all(|c| c.b > c.r), "Rain reads blue on every LED: {rain:?}");

        install_effect(
            &mut scene,
            Box::new(canvas_effects::fire::Fire::with_seed(372)),
            &Props::new(),
        );
        assert_eq!(scene.groups[0].strip_read, StripRead::Column, "Fire reads the column");
        for _ in 0..30 {
            frame(&mut scene, &mut runner, &devices);
        }
        let fire = take(&mut runner, "d1", 8);
        assert!(
            fire.iter().any(|c| c.r > c.b && c.r > 0),
            "the column reaches Fire's flame, which burns below mid-height: {fire:?}"
        );
        assert_ne!(fire, rain, "the reading changed when the effect did");

        install_effect(
            &mut scene,
            Box::new(canvas_effects::rain::Rain::with_seed(373)),
            &purple_rain_props(),
        );
        assert_eq!(scene.groups[0].strip_read, StripRead::Cell, "Rain reads the cell again");
        for _ in 0..4 {
            frame(&mut scene, &mut runner, &devices);
        }
        let rain_again = take(&mut runner, "d1", 8);
        assert!(
            rain_again.iter().all(|c| c.b > c.r),
            "the flame's orange is gone and Rain is back: {rain_again:?}"
        );
        assert_ne!(rain_again, fire, "the reading changed when the effect did");
    }

    /// R2 (#400): Fire's mean level on an 8-LED strip with its own column read is at least the
    /// old full-height band's, both read from the same canvas on the same frames.
    #[test]
    fn fire_reads_a_strip_at_least_as_bright_as_the_old_band() {
        let mut scene = state_playing(
            &["d1#z0"],
            vec![light("d1")],
            Some(Box::new(canvas_effects::fire::Fire::with_seed(372))),
            100,
        );
        scene.groups[0].mode = GroupMode::EachItsOwn;
        assert_eq!(scene.groups[0].strip_read, StripRead::Column, "Fire reads the column");
        let mut runner = SceneRunner::new();
        let devices = vec![strip_device("d1", 8)];
        let band = old_band_cells(8);
        let mut engine = Stats::new(8);
        let mut old = Stats::new(8);
        for index in 0..RAIN_WARMUP_FRAMES + 120 {
            frame(&mut scene, &mut runner, &devices);
            let now = take(&mut runner, "d1", 8);
            let group = &runner.groups[0];
            // The old band is read from the canvas this frame drew, not from another run.
            let before = sample_cells(
                &group.canvas.pixels,
                group.canvas.width,
                group.canvas.height,
                &band,
                Rule::Mean,
            );
            if index >= RAIN_WARMUP_FRAMES {
                engine.add(&now);
                old.add(&before);
            }
        }
        let engine_level = mean(&engine.levels());
        let old_level = mean(&old.levels());
        eprintln!(
            "#400 Fire on a strip: column read mean level {engine_level:.2}, old band {old_level:.2}"
        );
        assert!(
            engine_level >= old_level,
            "Fire reads {engine_level:.2} of 255 on the strip, below the old band's {old_level:.2}"
        );
    }

    /// R3 (#400): Audio Spectrum's level under the loud bands rises with the magnitude, and a
    /// quiet band is lit rather than black. The bars grow upward from the bottom, so only the
    /// column read sees a short bar at all.
    #[test]
    fn audio_spectrum_rises_across_its_bands_on_a_strip() {
        let mut levels = [0.0f64; 3];
        for (index, magnitude) in [0.2f32, 0.5, 1.0].into_iter().enumerate() {
            let mut scene = state_playing(
                &["d1#z0"],
                vec![light("d1")],
                Some(Box::new(canvas_effects::audio_spectrum::AudioSpectrum::new())),
                100,
            );
            scene.groups[0].mode = GroupMode::EachItsOwn;
            scene.groups[0].needs = InputNeeds { screen: false, audio: true };
            assert_eq!(scene.groups[0].strip_read, StripRead::Column, "the bars read the column");
            let mut runner = SceneRunner::new();
            let devices = vec![strip_device("d1", 8)];
            let mut frame_params = params();
            frame_params.input_source = Some(Arc::new(LoudBands { magnitude }));
            let mut stats = Stats::new(8);
            for index in 0..RAIN_WARMUP_FRAMES + 120 {
                frame_with(&mut scene, &mut runner, &devices, &frame_params);
                let now = take(&mut runner, "d1", 8);
                if index >= RAIN_WARMUP_FRAMES {
                    stats.add(&now);
                }
            }
            // The LEDs standing under the loud bands, read off the plan the runner samples.
            let under: Vec<f64> = runner.groups[0]
                .plan
                .lights
                .iter()
                .flat_map(|l| l.leds.iter().zip(stats.levels()))
                .filter(|(led, _)| led.center_x >= LOUD_X0 && led.center_x < LOUD_X1)
                .map(|(_, level)| level)
                .collect();
            assert!(!under.is_empty(), "no LED stands under the loud bands");
            levels[index] = under.iter().sum::<f64>() / under.len() as f64;
        }
        eprintln!(
            "#400 Audio Spectrum on a strip at 0.2 / 0.5 / 1.0: {:.2} / {:.2} / {:.2}",
            levels[0], levels[1], levels[2]
        );
        assert!(levels[0] > 0.0, "a band at 0.2 reads {:.2} of 255, not lit", levels[0]);
        assert!(
            levels[0] < levels[1] && levels[1] < levels[2],
            "the level must rise with the magnitude: {levels:?}"
        );
    }

    /// Every LED of an 8-LED strip in "each its own" must move with Rain's thin lines. Before
    /// the fix a strip LED averaged a full-height column holding about 19 streaks and its
    /// range was about 6 of 255.
    #[test]
    fn rain_animates_every_led_of_a_strip_in_each_its_own() {
        let mut scene = rain_scene(&["d1"], GroupMode::EachItsOwn);
        let mut runner = SceneRunner::new();
        let devices = vec![strip_device("d1", 8)];
        let ranges = run_ranges(&mut scene, &mut runner, &devices, &[("d1", 8)], 120).remove(0);
        for (led, r) in ranges.iter().enumerate() {
            eprintln!(
                "#372 each-its-own LED {led}: r {}..{} g {}..{} b {}..{}",
                r[0].0, r[0].1, r[1].0, r[1].1, r[2].0, r[2].1
            );
        }
        let widest = widest(&ranges);
        eprintln!("#372 each-its-own widest channel range per LED: {widest:?}");
        for (led, w) in widest.iter().enumerate() {
            assert!(*w >= 30, "LED {led} moved only {w} of 255 in 120 frames: {widest:?}");
        }
    }

    /// Flow across with two strips: each strip is half the canvas and still animates.
    #[test]
    fn rain_still_animates_two_strips_in_flow_across() {
        let mut scene = rain_scene(&["d1", "d2"], GroupMode::FlowAcross);
        let mut runner = SceneRunner::new();
        let devices = vec![strip_device("d1", 8), strip_device("d2", 8)];
        let ranges = run_ranges(&mut scene, &mut runner, &devices, &[("d1", 8), ("d2", 8)], 120);
        let all: Vec<u8> = ranges.iter().flat_map(|r| widest(r)).collect();
        eprintln!("#372 flow-across widest channel range per LED: {all:?}");
        for (led, w) in all.iter().enumerate() {
            assert!(*w >= 30, "LED {led} moved only {w} of 255 in 120 frames: {all:?}");
        }
    }

    /// An effect that paints a left-to-right ramp, the same on every row.
    struct HorizontalRamp;

    impl Effect for HorizontalRamp {
        fn schema(&self) -> PropertySchema {
            PropertySchema {
                id: "test-ramp".into(),
                name: "Ramp".into(),
                description: "A horizontal gradient.".into(),
                needs: InputNeeds::default(),
                properties: vec![],
                presets: vec![],
                thumbnail: None,
            }
        }

        fn init(&mut self, _props: &Props) {}

        fn update(&mut self, _dt: f32, canvas: &mut Canvas, _inputs: &Inputs) {
            for y in 0..canvas.height {
                for x in 0..canvas.width {
                    let t = x as f32 / (canvas.width - 1) as f32;
                    canvas.set(x, y, [t, 1.0 - t, 0.25 + 0.5 * t]);
                }
            }
        }
    }

    /// A gradient that runs top to bottom, the same on every column.
    struct VerticalRamp;

    impl Effect for VerticalRamp {
        fn schema(&self) -> PropertySchema {
            PropertySchema {
                id: "test-vertical-ramp".into(),
                name: "Vertical Ramp".into(),
                description: "A vertical gradient.".into(),
                needs: InputNeeds::default(),
                properties: vec![],
                presets: vec![],
                thumbnail: None,
            }
        }

        fn init(&mut self, _props: &Props) {}

        fn update(&mut self, _dt: f32, canvas: &mut Canvas, _inputs: &Inputs) {
            for y in 0..canvas.height {
                let t = y as f32 / (canvas.height - 1) as f32;
                for x in 0..canvas.width {
                    canvas.set(x, y, [t, 1.0 - t, 0.25 + 0.5 * t]);
                }
            }
        }
    }

    /// One flat colour over the whole canvas.
    struct FlatColour;

    impl Effect for FlatColour {
        fn schema(&self) -> PropertySchema {
            PropertySchema {
                id: "test-flat-colour".into(),
                name: "Flat Colour".into(),
                description: "One colour everywhere.".into(),
                needs: InputNeeds::default(),
                properties: vec![],
                presets: vec![],
                thumbnail: None,
            }
        }

        fn init(&mut self, _props: &Props) {}

        fn update(&mut self, _dt: f32, canvas: &mut Canvas, _inputs: &Inputs) {
            canvas.fill([0.2, 0.4, 0.6]);
        }
    }

    /// An effect that paints red on its canvas but answers its own LEDs with green (#427).
    struct LedAnswer {
        calls: Arc<AtomicU32>,
    }

    impl Effect for LedAnswer {
        fn schema(&self) -> PropertySchema {
            PropertySchema {
                id: "test-led-answer".into(),
                name: "LED Answer".into(),
                description: "Answers its own LEDs.".into(),
                needs: InputNeeds::default(),
                properties: vec![],
                presets: vec![],
                thumbnail: None,
            }
        }

        fn init(&mut self, _props: &Props) {}

        fn update(&mut self, _dt: f32, canvas: &mut Canvas, _inputs: &Inputs) {
            canvas.fill([1.0, 0.0, 0.0]);
        }

        fn led_colours(&mut self, light: LightLeds<'_>, out: &mut Vec<Rgb8>) -> bool {
            self.calls.fetch_add(1, Ordering::AcqRel);
            out.clear();
            out.resize(light.leds.len(), Rgb8::new(0, 255, 0));
            true
        }
    }

    /// #427: an effect that answers `led_colours` has its colours written instead of the canvas,
    /// asked once per light, and scaled by the group's brightness like a sampled colour.
    #[test]
    fn an_effect_that_answers_led_colours_writes_them_instead_of_sampling() {
        let answer = LedAnswer { calls: Arc::new(AtomicU32::new(0)) };
        let calls = answer.calls.clone();
        let mut scene =
            state_playing(&["d1#z0"], vec![light("d1")], Some(Box::new(answer)), 100);
        let mut runner = SceneRunner::new();
        let devices = vec![strip_device("d1", 8)];
        frame(&mut scene, &mut runner, &devices);
        assert_eq!(calls.load(Ordering::Acquire), 1, "asked once for the one light");
        let got = take(&mut runner, "d1", 8);
        for (led, colour) in got.iter().enumerate() {
            assert_eq!(*colour, Rgb8::new(0, 255, 0), "LED {led} took the answer, not the red canvas: {got:?}");
        }

        let answer = LedAnswer { calls: Arc::new(AtomicU32::new(0)) };
        let mut scene =
            state_playing(&["d1#z0"], vec![light("d1")], Some(Box::new(answer)), 50);
        let mut runner = SceneRunner::new();
        frame(&mut scene, &mut runner, &devices);
        let got = take(&mut runner, "d1", 8);
        let want = Rgb8::from_f32([0.0, 0.5, 0.0]);
        for (led, colour) in got.iter().enumerate() {
            assert_eq!(*colour, want, "LED {led} at half brightness: {got:?}");
        }
    }

    /// The value of the ramp at a position on the canvas, in 8-bit.
    ///
    /// The ramp paints pixel `p` with the value of `t = p / (length - 1)`, and a pixel's
    /// centre is at `p + 0.5`, so the gradient's value at a position `x` is the one of
    /// `t = (x - 0.5) / (length - 1)`.
    fn ramp_value_at(t: f32) -> [i32; 3] {
        [
            (t * 255.0 + 0.5).floor() as i32,
            ((1.0 - t) * 255.0 + 0.5).floor() as i32,
            ((0.25 + 0.5 * t) * 255.0 + 0.5).floor() as i32,
        ]
    }

    /// A horizontal linear gradient gives every LED the gradient's value at the LED's own
    /// centre, within 2/255 (#372).
    ///
    /// The cell is a small square at the LED, so the LED reads where it stands. The old
    /// full-height band gave the mean of the LED's share of the picture, which is a
    /// different number: that is the truth the cap changed, and this is what it is now.
    #[test]
    fn a_horizontal_gradient_gives_each_led_the_gradients_value_at_its_centre() {
        for mode in [GroupMode::EachItsOwn, GroupMode::FlowAcross] {
            let mut scene =
                state_playing(&["d1#z0"], vec![light("d1")], Some(Box::new(HorizontalRamp)), 100);
            scene.groups[0].mode = mode;
            let mut runner = SceneRunner::new();
            let devices = vec![strip_device("d1", 12)];
            frame(&mut scene, &mut runner, &devices);
            let (centres, width) = {
                let group = &runner.groups[0];
                let centres =
                    group.plan.lights[0].leds.iter().map(|led| led.center_x).collect::<Vec<f32>>();
                (centres, group.canvas.width as f32)
            };
            let now = take(&mut runner, "d1", 12);
            for (led, (centre, colour)) in centres.iter().zip(&now).enumerate() {
                let want = ramp_value_at((centre - 0.5) / (width - 1.0));
                for (got, expect) in [colour.r, colour.g, colour.b].into_iter().zip(want) {
                    assert!(
                        i32::from(got).abs_diff(expect) <= 2,
                        "{mode:?} LED {led}: {colour:?} against {expect} at x {centre}"
                    );
                }
            }
        }
    }

    /// A flat colour reads the same on every LED, whatever cell it has (#372).
    #[test]
    fn a_flat_colour_reads_the_same_on_every_led() {
        for mode in [GroupMode::EachItsOwn, GroupMode::FlowAcross] {
            let mut scene =
                state_playing(&["d1#z0"], vec![light("d1")], Some(Box::new(FlatColour)), 100);
            scene.groups[0].mode = mode;
            let mut runner = SceneRunner::new();
            let devices = vec![strip_device("d1", 8)];
            frame(&mut scene, &mut runner, &devices);
            let now = take(&mut runner, "d1", 8);
            let want = Rgb8::from_f32([0.2, 0.4, 0.6]);
            for (led, colour) in now.iter().enumerate() {
                assert_eq!(*colour, want, "{mode:?} LED {led}: {now:?}");
            }
        }
    }

    /// A test effect with another effect's picture and a chosen strip read (#400): how a
    /// reading behaves is the sampling step's question, whatever effect asked for it.
    struct ReadAs<E: Effect> {
        inner: E,
        read: StripRead,
    }

    impl<E: Effect> Effect for ReadAs<E> {
        fn schema(&self) -> PropertySchema {
            self.inner.schema()
        }

        fn init(&mut self, props: &Props) {
            self.inner.init(props);
        }

        fn update(&mut self, dt: f32, canvas: &mut Canvas, inputs: &Inputs) {
            self.inner.update(dt, canvas, inputs);
        }

        fn strip_read(&self) -> StripRead {
            self.read
        }
    }

    /// R4 (#400): both readings keep the picture where it is. A flat colour reads exactly, and
    /// a horizontal gradient gives each LED the gradient's value at its own centre within
    /// 3 of 255, in "each its own".
    #[test]
    fn both_readings_keep_a_flat_colour_and_a_horizontal_gradient() {
        let want = Rgb8::from_f32([0.2, 0.4, 0.6]);
        for read in [StripRead::Cell, StripRead::Column] {
            let mut scene = state_playing(
                &["d1#z0"],
                vec![light("d1")],
                Some(Box::new(ReadAs { inner: FlatColour, read })),
                100,
            );
            scene.groups[0].mode = GroupMode::EachItsOwn;
            let mut runner = SceneRunner::new();
            let devices = vec![strip_device("d1", 8)];
            frame(&mut scene, &mut runner, &devices);
            let flat = take(&mut runner, "d1", 8);
            for (led, colour) in flat.iter().enumerate() {
                assert_eq!(*colour, want, "{read:?} flat LED {led}: {flat:?}");
            }

            let mut scene = state_playing(
                &["d1#z0"],
                vec![light("d1")],
                Some(Box::new(ReadAs { inner: HorizontalRamp, read })),
                100,
            );
            scene.groups[0].mode = GroupMode::EachItsOwn;
            let mut runner = SceneRunner::new();
            frame(&mut scene, &mut runner, &devices);
            let (centres, width) = {
                let group = &runner.groups[0];
                let centres =
                    group.plan.lights[0].leds.iter().map(|led| led.center_x).collect::<Vec<f32>>();
                (centres, group.canvas.width as f32)
            };
            let now = take(&mut runner, "d1", 8);
            for (led, (centre, colour)) in centres.iter().zip(&now).enumerate() {
                let expect = ramp_value_at((centre - 0.5) / (width - 1.0));
                for (got, expect) in [colour.r, colour.g, colour.b].into_iter().zip(expect) {
                    assert!(
                        i32::from(got).abs_diff(expect) <= 3,
                        "{read:?} gradient LED {led}: {colour:?} against {expect} at x {centre}: {now:?}"
                    );
                }
            }
        }
    }

    /// A vertical linear gradient gives every LED the value at mid-height, within 2/255:
    /// a strip's LEDs all stand at mid-height (#372).
    #[test]
    fn a_vertical_gradient_gives_every_led_the_mid_height_value() {
        for mode in [GroupMode::EachItsOwn, GroupMode::FlowAcross] {
            let mut scene =
                state_playing(&["d1#z0"], vec![light("d1")], Some(Box::new(VerticalRamp)), 100);
            scene.groups[0].mode = mode;
            let mut runner = SceneRunner::new();
            let devices = vec![strip_device("d1", 12)];
            frame(&mut scene, &mut runner, &devices);
            let (centres, height) = {
                let group = &runner.groups[0];
                let centres =
                    group.plan.lights[0].leds.iter().map(|led| led.center_y).collect::<Vec<f32>>();
                (centres, group.canvas.height as f32)
            };
            let now = take(&mut runner, "d1", 12);
            for (led, (centre, colour)) in centres.iter().zip(&now).enumerate() {
                let want = ramp_value_at((centre - 0.5) / (height - 1.0));
                for (got, expect) in [colour.r, colour.g, colour.b].into_iter().zip(want) {
                    assert!(
                        i32::from(got).abs_diff(expect) <= 2,
                        "{mode:?} LED {led}: {colour:?} against {expect} at y {centre}"
                    );
                }
            }
        }
    }

    /// A 240-LED strip's cells are narrower than the cap already, so the cap changes
    /// nothing in width: the cell is still the LED's share of the slot. What changes is
    /// its height: the cell is the square of that share, not the whole height of the slot
    /// as the old band was (#372).
    #[test]
    fn a_240_led_strip_keeps_its_cell_width_and_loses_the_full_height() {
        let share = CANVAS_WIDTH as f32 / 240.0;
        for mode in [GroupMode::EachItsOwn, GroupMode::FlowAcross] {
            let plan = build_group_plan(
                &["d1#z0".to_string()],
                mode,
                &[light("d1")],
                &[strip_device("d1", 240)],
            );
            for led in &plan.lights[0].leds {
                let [x0, y0, x1, y1] = led.bounds;
                assert!(
                    (x1 - x0 - share).abs() < 0.05,
                    "{mode:?}: the cell is {} wide, not {share}",
                    x1 - x0
                );
                assert!(
                    (y1 - y0 - share).abs() < 0.05,
                    "{mode:?}: the cell is {} tall, not {share}",
                    y1 - y0
                );
                assert!(
                    y1 - y0 < CANVAS_HEIGHT as f32,
                    "{mode:?}: the cell is the whole height of the slot again"
                );
            }
        }
    }

    /// A 240-LED strip has cells narrower than one logical unit: every cell is still a real
    /// area inside the canvas, with finite numbers.
    #[test]
    fn a_240_led_strip_has_no_nan_no_stray_cell_and_no_empty_cell() {
        for mode in [GroupMode::EachItsOwn, GroupMode::FlowAcross] {
            for arrangement in [Arrangement::Strip, Arrangement::Ring] {
                let mut l = light("d1");
                l.arrangement = arrangement;
                let plan = build_group_plan(
                    &[l.id.clone()],
                    mode,
                    &[l],
                    &[strip_device("d1", 240)],
                );
                let leds = &plan.lights[0].leds;
                assert_eq!(leds.len(), 240);
                for (i, led) in leds.iter().enumerate() {
                    let [x0, y0, x1, y1] = led.bounds;
                    let what = format!("{mode:?} {arrangement:?} LED {i}: {led:?}");
                    assert!(
                        [led.center_x, led.center_y, x0, y0, x1, y1].iter().all(|v| v.is_finite()),
                        "{what}"
                    );
                    assert!(x0 >= 0.0 && y0 >= 0.0, "{what}");
                    assert!(x1 <= 320.0 && y1 <= 200.0, "{what}");
                    assert!(x1 - x0 > 0.0 && y1 - y0 > 0.0, "zero area: {what}");
                }
            }
        }
    }

    // ------------------------------- the candidate rules (#372, the review's blocker)

    /// How a strip's LED reads its column of the picture.
    ///
    /// The three candidates the review named, in the order of preference: the plain mean
    /// over the column, the mean of the column's brightest quarter of rows, and the
    /// column's brightest row.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Rule {
        /// The mean of every pixel in the cell.
        Mean,
        /// The mean of the brightest quarter of the cell's rows.
        BrightestQuarter,
        /// The mean colour of the cell's brightest row.
        BrightestRow,
    }

    impl Rule {
        /// The name the tables print.
        fn name(self) -> &'static str {
            match self {
                Rule::Mean => "mean",
                Rule::BrightestQuarter => "brightest quarter",
                Rule::BrightestRow => "brightest row",
            }
        }
    }

    /// The candidates, in the order of preference: the plain mean first, its widths
    /// swept, then the brightest quarter, then the brightest row.
    fn candidates() -> Vec<(Rule, f32)> {
        let mut out = Vec::new();
        for rule in [Rule::Mean, Rule::BrightestQuarter, Rule::BrightestRow] {
            for width in [7.0f32, 5.0, 3.0, 2.0] {
                out.push((rule, width));
            }
        }
        out
    }

    /// The shape of a strip's cell.
    ///
    /// `Column` is a full-height column of a given width, the shape every candidate reads.
    /// `Today` is the cell the branch ships now: a small square at mid-height.
    /// `Bottom` is today's square cell anchored at the bottom of the picture, where Fire
    /// burns and the audio bars grow. It is a diagnostic, not a candidate.
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Shape {
        /// A full-height column `width` units wide.
        Column(f32),
        /// Today's square cell at mid-height, at most `STRIP_CELL_MAX` units.
        Today,
        /// Today's square cell at the bottom of the picture.
        Bottom,
    }

    impl Shape {
        /// The name the tables print.
        fn name(self) -> String {
            match self {
                Shape::Column(width) => format!("column {width}"),
                Shape::Today => "today's square cell".to_string(),
                Shape::Bottom => "today's square cell at the bottom".to_string(),
            }
        }

        /// The cells of a strip of `n` LEDs in a slot.
        fn cells(self, slot_x: f32, slot_w: f32, n: usize) -> Vec<LedSample> {
            match self {
                Shape::Column(width) => column_cells(width, slot_x, slot_w, n),
                Shape::Today | Shape::Bottom => {
                    let share = slot_w / n as f32;
                    let side = share.min(CANVAS_HEIGHT as f32).min(7.0);
                    let y = match self {
                        Shape::Today => CANVAS_HEIGHT as f32 / 2.0,
                        Shape::Bottom => CANVAS_HEIGHT as f32 - side / 2.0,
                        Shape::Column(_) => unreachable!(),
                    };
                    let scale = SCENE_RENDER_SCALE;
                    let (y0, y1) = clamp_span(y - side / 2.0, y + side / 2.0, CANVAS_HEIGHT as f32);
                    (0..n)
                        .map(|j| {
                            let x = slot_x + share * (j as f32 + 0.5);
                            LedSample {
                                center_x: x * scale,
                                center_y: y * scale,
                                bounds: [
                                    (x - side / 2.0) * scale,
                                    y0 * scale,
                                    (x + side / 2.0) * scale,
                                    y1 * scale,
                                ],
                                sampled: true,
                            }
                        })
                        .collect()
                }
            }
        }
    }

    /// A strip's cells under a candidate: a column `width` units wide and the full
    /// height of the slot, centred on the LED.
    ///
    /// This is the old full-height band with a narrow column, which is candidate (a), and
    /// the cell candidates (b) and (c) read the same way.
    fn column_cells(width: f32, slot_x: f32, slot_w: f32, n: usize) -> Vec<LedSample> {
        let share = slot_w / n as f32;
        let scale = SCENE_RENDER_SCALE;
        (0..n)
            .map(|j| {
                let x = slot_x + share * (j as f32 + 0.5);
                let (x0, x1) = clamp_span(x - width / 2.0, x + width / 2.0, CANVAS_WIDTH as f32);
                LedSample {
                    center_x: x * scale,
                    center_y: CANVAS_HEIGHT as f32 / 2.0 * scale,
                    bounds: [x0 * scale, 0.0, x1 * scale, CANVAS_HEIGHT as f32 * scale],
                    sampled: true,
                }
            })
            .collect()
    }

    /// Clamps a span to the canvas and keeps it at least one logical unit wide.
    fn clamp_span(x0: f32, x1: f32, width: f32) -> (f32, f32) {
        let mut x0 = x0.clamp(0.0, width);
        let mut x1 = x1.clamp(0.0, width);
        if x1 - x0 < 1.0 {
            x1 = (x0 + 1.0).min(width);
            x0 = x1 - 1.0;
        }
        (x0, x1)
    }

    /// Reads one LED's cell out of the canvas under a rule.
    ///
    /// The pixel range is the one `sampling::sample_area` averages over: the pixels whose
    /// centres fall in the cell, one axis at a time, so a cell thinner than a pixel still
    /// reads the pixel it is over in the other axis.
    fn read_cell(
        canvas: &[[f32; 3]],
        width: u32,
        height: u32,
        led: &LedSample,
        rule: Rule,
    ) -> Rgb8 {
        let [bx0, by0, bx1, by1] = led.bounds;
        let max_x = width - 1;
        let max_y = height - 1;
        let x0 = ((bx0 - 0.5).ceil() as i64).clamp(0, i64::from(max_x)) as u32;
        let y0 = ((by0 - 0.5).ceil() as i64).clamp(0, i64::from(max_y)) as u32;
        let mut x1 = ((bx1 - 0.5).floor() as i64).clamp(0, i64::from(max_x)) as u32;
        let mut y1 = ((by1 - 0.5).floor() as i64).clamp(0, i64::from(max_y)) as u32;
        if x1 < x0 {
            x1 = x0;
        }
        if y1 < y0 {
            y1 = y0;
        }
        // Each row's mean colour across the cell's width.
        let mut rows: Vec<(f64, [f64; 3])> = Vec::new();
        for y in y0..=y1 {
            let mut sum = [0.0f64; 3];
            for x in x0..=x1 {
                let p = canvas[(y * width + x) as usize];
                sum[0] += f64::from(p[0]);
                sum[1] += f64::from(p[1]);
                sum[2] += f64::from(p[2]);
            }
            let n = f64::from(x1 - x0 + 1);
            let mean = [sum[0] / n, sum[1] / n, sum[2] / n];
            // Rec. 709 luminance of the row's mean colour.
            let lum = 0.2126 * mean[0] + 0.7152 * mean[1] + 0.0722 * mean[2];
            rows.push((lum, mean));
        }
        let keep = match rule {
            Rule::Mean => rows.len(),
            Rule::BrightestQuarter => rows.len().div_ceil(4),
            Rule::BrightestRow => 1,
        };
        // The brightest rows first, ties by row order: the earlier row comes first.
        let mut order: Vec<usize> = (0..rows.len()).collect();
        order.sort_by(|a, b| {
            rows[*b]
                .0
                .partial_cmp(&rows[*a].0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.cmp(b))
        });
        let mut sum = [0.0f64; 3];
        for index in order.iter().take(keep) {
            for channel in 0..3 {
                sum[channel] += rows[*index].1[channel];
            }
        }
        let n = keep.max(1) as f64;
        Rgb8::from_f32([
            (sum[0] / n) as f32,
            (sum[1] / n) as f32,
            (sum[2] / n) as f32,
        ])
    }

    /// Reads a strip's cells out of the canvas under a rule.
    fn sample_cells(
        canvas: &[[f32; 3]],
        width: u32,
        height: u32,
        cells: &[LedSample],
        rule: Rule,
    ) -> Vec<Rgb8> {
        cells.iter().map(|led| read_cell(canvas, width, height, led, rule)).collect()
    }

    /// Runs the scene and returns, for each strip, the per-channel (min, max) every LED
    /// showed under `rule` and the given cells.
    ///
    /// The cells are the candidate's, not the plan's: the runner samples the plan, so the
    /// candidate is measured on the same canvas the runner drew.
    fn run_ranges_over(
        scene: &mut SceneState,
        runner: &mut SceneRunner,
        devices: &[DeviceInfo],
        cells: &[Vec<LedSample>],
        rule: Rule,
        frames: usize,
    ) -> Vec<Vec<[(u8, u8); 3]>> {
        let mut ranges: Vec<Vec<[(u8, u8); 3]>> =
            cells.iter().map(|c| vec![[(255u8, 0u8); 3]; c.len()]).collect();
        for index in 0..RAIN_WARMUP_FRAMES + frames {
            frame(scene, runner, devices);
            if index < RAIN_WARMUP_FRAMES {
                continue;
            }
            let group = &runner.groups[0];
            for (slot, led_cells) in cells.iter().enumerate() {
                let colours = sample_cells(
                    &group.canvas.pixels,
                    group.canvas.width,
                    group.canvas.height,
                    led_cells,
                    rule,
                );
                for (range, colour) in ranges[slot].iter_mut().zip(colours) {
                    for (entry, v) in range.iter_mut().zip([colour.r, colour.g, colour.b]) {
                        entry.0 = entry.0.min(v);
                        entry.1 = entry.1.max(v);
                    }
                }
            }
        }
        ranges
    }

    /// Measures an effect on a strip with the candidate's cells: the stats of every LED.
    fn measure_cells(
        effect: Box<dyn Effect>,
        props: Option<Props>,
        magnitude: Option<f32>,
        cells: &[Vec<LedSample>],
        rule: Rule,
    ) -> Vec<Stats> {
        let mut scene = state_playing(&["d1#z0"], vec![light("d1")], Some(effect), 100);
        scene.groups[0].mode = GroupMode::EachItsOwn;
        scene.groups[0].needs = InputNeeds { screen: false, audio: magnitude.is_some() };
        if let Some(props) = props {
            scene.groups[0].pending_props = Some(props);
        }
        let mut runner = SceneRunner::new();
        let devices = vec![strip_device("d1", 8)];
        let mut stats: Vec<Stats> = cells.iter().map(|c| Stats::new(c.len())).collect();
        for index in 0..RAIN_WARMUP_FRAMES + 120 {
            let mut params = params();
            if let Some(magnitude) = magnitude {
                params.input_source = Some(Arc::new(LoudBands { magnitude }));
            }
            frame_with(&mut scene, &mut runner, &devices, &params);
            if index < RAIN_WARMUP_FRAMES {
                continue;
            }
            let group = &runner.groups[0];
            for (slot, led_cells) in cells.iter().enumerate() {
                let colours = sample_cells(
                    &group.canvas.pixels,
                    group.canvas.width,
                    group.canvas.height,
                    led_cells,
                    rule,
                );
                stats[slot].add(&colours);
            }
        }
        stats
    }

    /// A spectrum with a run of loud bands at a given magnitude.
    ///
    /// Bands 8 to 24 of 32 are loud. On the scene's 80 pixel canvas a band is two or three
    /// pixels wide, so the loud run covers the render pixels 20 to 62: the LEDs at 25, 35, 45
    /// and 55 of an 8-LED strip stand under it.
    struct LoudBands {
        magnitude: f32,
    }

    impl InputSource for LoudBands {
        fn screen(&self) -> Option<Arc<ScreenFrame>> {
            None
        }

        fn audio(&self) -> Option<Arc<AudioSpectrum>> {
            let centers: Vec<f32> = (0..32).map(|i| 60.0 * 2f32.powf(i as f32 / 4.0)).collect();
            let magnitudes: Vec<f32> =
                (0..32).map(|i| if (8..24).contains(&i) { self.magnitude } else { 0.0 }).collect();
            Some(Arc::new(AudioSpectrum { centers_hz: centers, magnitudes }))
        }
    }

    /// The render pixels the loud bands cover.
    const LOUD_X0: f32 = 16.0;
    /// The render pixels the loud bands cover.
    const LOUD_X1: f32 = 50.0;

    /// What one candidate measured: the numbers of the four checks.
    struct Verdict {
        /// Rain's widest channel range per LED, each its own.
        rain_own: Vec<u8>,
        /// Rain's widest channel range per LED, across two strips.
        rain_flow: Vec<u8>,
        /// Fire's mean level on the strip, and the old full-height band's.
        fire: f64,
        fire_old: f64,
        /// Audio Spectrum's mean level under the loud bands, at 0.2, 0.5 and 1.0.
        audio: [f64; 3],
        /// The flat colour the strip read.
        flat: Rgb8,
        /// The biggest error a horizontal gradient showed, of 255.
        gradient: u32,
    }

    impl Verdict {
        /// Whether the candidate passes all four checks.
        fn passes(&self) -> bool {
            self.r1() && self.r2() && self.r3() && self.r4()
        }

        /// R1: every LED of a strip moves with Rain's thin lines.
        fn r1(&self) -> bool {
            self.rain_own.iter().chain(self.rain_flow.iter()).all(|w| *w >= 30)
        }

        /// R2: Fire is no darker on a strip than the old full-height band gave it.
        fn r2(&self) -> bool {
            self.fire >= self.fire_old
        }

        /// R3: Audio Spectrum is lit at every magnitude and rises with it.
        fn r3(&self) -> bool {
            self.audio[0] > 0.0
                && self.audio[1] > 0.0
                && self.audio[2] > 0.0
                && self.audio[0] < self.audio[1]
                && self.audio[1] < self.audio[2]
        }

        /// R4: a flat colour reads exactly, a gradient reads the LED's own position.
        fn r4(&self) -> bool {
            self.flat == Rgb8::from_f32([0.2, 0.4, 0.6]) && self.gradient <= 3
        }
    }

    /// Measures one shape under one rule against the four checks.
    fn measure_shape(rule: Rule, shape: Shape) -> Verdict {
        // R1: Rain, each its own and across two strips.
        let mut rain_own = Vec::new();
        let mut rain_flow = Vec::new();
        for (own, slots) in [
            (true, vec![(0.0f32, 320.0f32)]),
            (false, vec![(0.0f32, 160.0f32), (160.0f32, 160.0f32)]),
        ] {
            let mode = if own { GroupMode::EachItsOwn } else { GroupMode::FlowAcross };
            let mut scene = rain_scene(&["d1", "d2"], mode);
            let mut runner = SceneRunner::new();
            let devices = vec![strip_device("d1", 8), strip_device("d2", 8)];
            let cells: Vec<Vec<LedSample>> =
                slots.iter().map(|(x, w)| shape.cells(*x, *w, 8)).collect();
            let ranges = run_ranges_over(&mut scene, &mut runner, &devices, &cells, rule, 120);
            let all: Vec<u8> = ranges.iter().flat_map(|r| widest(r)).collect();
            if own {
                rain_own = all;
            } else {
                rain_flow = all;
            }
        }

        let cells = shape.cells(0.0, 320.0, 8);

        // R2: Fire's level on the strip, against the old full-height band.
        let fire_stats =
            measure_cells(Box::new(canvas_effects::fire::Fire::with_seed(372)), None, None, std::slice::from_ref(&cells), rule);
        let fire = fire_stats[0].levels().iter().sum::<f64>() / 8.0;
        let old_stats = measure_cells(
            Box::new(canvas_effects::fire::Fire::with_seed(372)),
            None,
            None,
            &[old_band_cells(8)],
            Rule::Mean,
        );
        let fire_old = old_stats[0].levels().iter().sum::<f64>() / 8.0;

        // R3: Audio Spectrum at three magnitudes, on the LEDs under the loud bands.
        let mut audio = [0.0f64; 3];
        for (index, magnitude) in [0.2f32, 0.5, 1.0].iter().enumerate() {
            let stats = measure_cells(
                Box::new(canvas_effects::audio_spectrum::AudioSpectrum::new()),
                None,
                Some(*magnitude),
                std::slice::from_ref(&cells),
                rule,
            );
            let levels = stats[0].levels();
            let under: Vec<f64> = cells
                .iter()
                .zip(&levels)
                .filter(|(led, _)| led.center_x >= LOUD_X0 && led.center_x < LOUD_X1)
                .map(|(_, level)| *level)
                .collect();
            audio[index] = under.iter().sum::<f64>() / under.len().max(1) as f64;
        }

        // R4: a flat colour reads exactly, a horizontal gradient within 3 of 255.
        let mut scene =
            state_playing(&["d1#z0"], vec![light("d1")], Some(Box::new(FlatColour)), 100);
        scene.groups[0].mode = GroupMode::EachItsOwn;
        let mut runner = SceneRunner::new();
        let devices = vec![strip_device("d1", 8)];
        frame(&mut scene, &mut runner, &devices);
        let flat = {
            let group = &runner.groups[0];
            sample_cells(
                &group.canvas.pixels,
                group.canvas.width,
                group.canvas.height,
                &cells,
                rule,
            )[0]
        };

        let mut scene =
            state_playing(&["d1#z0"], vec![light("d1")], Some(Box::new(HorizontalRamp)), 100);
        scene.groups[0].mode = GroupMode::EachItsOwn;
        let mut runner = SceneRunner::new();
        frame(&mut scene, &mut runner, &devices);
        let gradient = {
            let group = &runner.groups[0];
            let now = sample_cells(
                &group.canvas.pixels,
                group.canvas.width,
                group.canvas.height,
                &cells,
                rule,
            );
            let mut worst = 0u32;
            for (led, colour) in cells.iter().zip(&now) {
                let centre = led.center_x / SCENE_RENDER_SCALE;
                let want = ramp_value_at((centre - 0.5) / (CANVAS_WIDTH as f32 - 1.0));
                for (got, expect) in [colour.r, colour.g, colour.b].into_iter().zip(want) {
                    worst = worst.max(i32::from(got).abs_diff(expect));
                }
            }
            worst
        };

        Verdict { rain_own, rain_flow, fire, fire_old, audio, flat, gradient }
    }

    // ------------------------------------------- what the cap costs each effect (#372)

    /// The cells of a strip for a given cell side, in the scaled canvas units.
    fn strip_cells(side: f32, slot_x: f32, slot_w: f32, n: usize) -> Vec<LedSample> {
        let share = slot_w / n as f32;
        let scale = SCENE_RENDER_SCALE;
        let mid = CANVAS_HEIGHT as f32 / 2.0;
        (0..n)
            .map(|j| {
                let x = slot_x + share * (j as f32 + 0.5);
                LedSample {
                    center_x: x * scale,
                    center_y: mid * scale,
                    bounds: [
                        (x - side / 2.0) * scale,
                        (mid - side / 2.0) * scale,
                        (x + side / 2.0) * scale,
                        (mid + side / 2.0) * scale,
                    ],
                    sampled: true,
                }
            })
            .collect()
    }

    /// Sweeps the cell side and prints the widest channel range every LED of an 8-LED
    /// strip shows under Rain, for the two group modes.
    ///
    /// Then it sweeps the candidate rules and prints R1 for each of them: the range every
    /// LED shows under Rain, each its own and across two strips. R1 wants 30 of 255 on
    /// every LED.
    #[test]
    #[ignore = "#372: a sweep of the cap, run by hand"]
    fn sweep_the_cap_for_rain() {
        for (mode, slots) in [
            (GroupMode::EachItsOwn, vec![(0.0f32, 320.0f32)]),
            (GroupMode::FlowAcross, vec![(0.0f32, 160.0f32), (160.0f32, 160.0f32)]),
        ] {
            let mut scene = rain_scene(&["d1", "d2"], mode);
            let mut runner = SceneRunner::new();
            let devices = vec![strip_device("d1", 8), strip_device("d2", 8)];
            let sides = [12.0f32, 10.0, 9.0, 8.0, 7.0, 6.0, 5.0, 4.0, 3.0, 2.0];
            let mut stats: Vec<Vec<Stats>> = sides
                .iter()
                .map(|_| slots.iter().map(|_| Stats::new(8)).collect())
                .collect();
            for index in 0..RAIN_WARMUP_FRAMES + 120 {
                frame(&mut scene, &mut runner, &devices);
                if index < RAIN_WARMUP_FRAMES {
                    continue;
                }
                let group = &runner.groups[0];
                for (side_index, side) in sides.iter().enumerate() {
                    for (slot_index, (slot_x, slot_w)) in slots.iter().enumerate() {
                        let cells = strip_cells(*side, *slot_x, *slot_w, 8);
                        let mut colours = Vec::new();
                        sampling::sample_leds(
                            &group.canvas.pixels,
                            group.canvas.width,
                            group.canvas.height,
                            &cells,
                            SCENE_SAMPLING,
                            &mut colours,
                        );
                        let entry = &mut stats[side_index][slot_index];
                        entry.add(&colours);
                    }
                }
            }
            for (side_index, side) in sides.iter().enumerate() {
                let mut all: Vec<u8> = Vec::new();
                for entry in &stats[side_index] {
                    all.extend(entry.widest());
                }
                println!(
                    "#372 sweep {mode:?} side {side}: min {} max {} all {all:?}",
                    all.iter().min().unwrap_or(&0),
                    all.iter().max().unwrap_or(&0)
                );
            }
        }

        // R1 for every candidate rule, and the cell the branch ships now as the
        // reference the candidates have to beat.
        println!("#372 R1: the widest channel range per LED under Rain, of 255");
        let today = measure_shape(Rule::Mean, Shape::Today);
        println!(
            "#372 R1 today's square cell: own {own:?} | flow {flow:?}",
            own = today.rain_own,
            flow = today.rain_flow,
        );
        for (rule, width) in candidates() {
            let verdict = measure_shape(rule, Shape::Column(width));
            println!(
                "#372 R1 {} width {width}: own {own:?} | flow {flow:?}",
                rule.name(),
                own = verdict.rain_own,
                flow = verdict.rain_flow,
            );
        }
    }

    /// What one sampling of one effect showed: for every LED the widest channel range it
    /// showed over the counted frames, the mean absolute frame-to-frame change it made
    /// (the flicker the cap can cost), and the mean level it showed.
    #[derive(Default)]
    struct Stats {
        /// The per-channel (min, max) every LED showed.
        ranges: Vec<[(u8, u8); 3]>,
        /// The sum of the frame-to-frame changes every LED made.
        changes: Vec<f64>,
        /// The sum of the mean channel level every LED showed.
        levels: Vec<f64>,
        /// The frames counted.
        counted: usize,
        /// The frame pairs counted.
        frames: usize,
        /// The last frame counted.
        last: Option<Vec<Rgb8>>,
    }

    impl Stats {
        /// The stats of a sampling of `leds` LEDs.
        fn new(leds: usize) -> Self {
            Stats {
                ranges: vec![[(255u8, 0u8); 3]; leds],
                changes: vec![0.0; leds],
                levels: vec![0.0; leds],
                counted: 0,
                frames: 0,
                last: None,
            }
        }

        /// Adds one frame's colours.
        fn add(&mut self, colours: &[Rgb8]) {
            for (index, (range, colour)) in self.ranges.iter_mut().zip(colours).enumerate() {
                for (slot, v) in range.iter_mut().zip([colour.r, colour.g, colour.b]) {
                    slot.0 = slot.0.min(v);
                    slot.1 = slot.1.max(v);
                }
                let level = (f64::from(colour.r) + f64::from(colour.g) + f64::from(colour.b)) / 3.0;
                self.levels[index] += level;
            }
            self.counted += 1;
            if let Some(previous) = self.last.replace(colours.to_vec()) {
                for (index, (a, b)) in previous.iter().zip(colours).enumerate() {
                    let change = (f64::from(a.r) - f64::from(b.r)).abs()
                        + (f64::from(a.g) - f64::from(b.g)).abs()
                        + (f64::from(a.b) - f64::from(b.b)).abs();
                    self.changes[index] += change / 3.0;
                }
                self.frames += 1;
            }
        }

        /// The widest channel range every LED showed.
        fn widest(&self) -> Vec<u8> {
            self.ranges
                .iter()
                .map(|r| r.iter().map(|(lo, hi)| hi.saturating_sub(*lo)).max().unwrap_or(0))
                .collect()
        }

        /// The mean absolute frame-to-frame change every LED made.
        fn mean_change(&self) -> Vec<f64> {
            let frames = self.frames.max(1) as f64;
            self.changes.iter().map(|c| c / frames).collect()
        }

        /// The mean level every LED showed, in 0..255.
        fn levels(&self) -> Vec<f64> {
            let counted = self.counted.max(1) as f64;
            self.levels.iter().map(|l| l / counted).collect()
        }

        /// The mean of the per-LED mean changes: the flicker of the whole strip.
        fn flicker(&self) -> f64 {
            let changes = self.mean_change();
            if changes.is_empty() {
                return 0.0;
            }
            changes.iter().sum::<f64>() / changes.len() as f64
        }
    }

    /// The old sampling of #372: a cell as wide as the LED's share of the slot and as
    /// tall as the whole slot, the full-height band.
    fn old_band_cells(n: usize) -> Vec<LedSample> {
        let share = CANVAS_WIDTH as f32 / n as f32;
        let scale = SCENE_RENDER_SCALE;
        (0..n)
            .map(|j| {
                let x = share * (j as f32 + 0.5);
                LedSample {
                    center_x: x * scale,
                    center_y: CANVAS_HEIGHT as f32 / 2.0 * scale,
                    bounds: [
                        (x - share / 2.0) * scale,
                        0.0,
                        (x + share / 2.0) * scale,
                        CANVAS_HEIGHT as f32 * scale,
                    ],
                    sampled: true,
                }
            })
            .collect()
    }

    /// Measures one effect on an 8-LED strip in "each its own", for the candidate's cells
    /// and for the old full-height band, over the same frames: the two samplings read the
    /// same canvas, so the difference is the sampling and nothing else.
    fn measure_effect(
        effect: Box<dyn Effect>,
        props: Option<Props>,
        audio: bool,
        cells: &[Vec<LedSample>],
        rule: Rule,
    ) -> (Vec<Stats>, Stats) {
        let mut scene = state_playing(&["d1#z0"], vec![light("d1")], Some(effect), 100);
        scene.groups[0].mode = GroupMode::EachItsOwn;
        scene.groups[0].needs = InputNeeds { screen: false, audio };
        if let Some(props) = props {
            scene.groups[0].pending_props = Some(props);
        }
        let mut runner = SceneRunner::new();
        let devices = vec![strip_device("d1", 8)];
        let band = old_band_cells(8);
        let mut candidate: Vec<Stats> = cells.iter().map(|c| Stats::new(c.len())).collect();
        let mut old = Stats::new(8);
        for index in 0..RAIN_WARMUP_FRAMES + 120 {
            let mut frame_params = params();
            if audio {
                frame_params.input_source = Some(Arc::new(LoudBands { magnitude: 1.0 }));
            }
            frame_with(&mut scene, &mut runner, &devices, &frame_params);
            // The old band reads the same canvas the candidate's cells read.
            let group = &runner.groups[0];
            let before = sample_cells(
                &group.canvas.pixels,
                group.canvas.width,
                group.canvas.height,
                &band,
                Rule::Mean,
            );
            if index >= RAIN_WARMUP_FRAMES {
                for (slot, led_cells) in cells.iter().enumerate() {
                    let now = sample_cells(
                        &group.canvas.pixels,
                        group.canvas.width,
                        group.canvas.height,
                        led_cells,
                        rule,
                    );
                    candidate[slot].add(&now);
                }
                old.add(&before);
            }
        }
        (candidate, old)
    }

    /// Measures every built-in effect on an 8-LED strip in "each its own" and prints the
    /// table: the widest channel range every LED shows over 120 frames after the warm-up,
    /// and the mean frame-to-frame change, for the effect's own strip read (#400: the
    /// column for Fire and Audio Spectrum, the cell for everything else) and for the old
    /// full-height band.
    ///
    /// This is a measurement, not a verdict, so it is ignored by the suite. Run it with:
    /// `cargo test -p canvas-core -- --ignored --nocapture --test-threads=1 measure_every_effect`
    /// One effect to measure: its name, the effect, the props it runs with, and whether
    /// it needs a spectrum.
    struct Measured {
        name: &'static str,
        effect: Box<dyn Effect>,
        props: Option<Props>,
        audio: bool,
    }

    #[test]
    #[ignore = "#372: a measurement of the cap's cost, run by hand"]
    fn measure_every_effect_on_a_strip() {
        // The candidates, in the order of preference, and the four checks each one has to
        // pass. The first that passes all four is the rule that ships.
        let today = measure_shape(Rule::Mean, Shape::Today);
        println!(
            "#372 candidate {}: R1 own {}..{} flow {}..{} | R2 {:.1} against the old band {:.1} | R3 {:.1} {:.1} {:.1} | R4 flat {:?} gradient {} | {}",
            Shape::Today.name(),
            today.rain_own.iter().copied().min().unwrap_or(0),
            today.rain_own.iter().copied().max().unwrap_or(0),
            today.rain_flow.iter().copied().min().unwrap_or(0),
            today.rain_flow.iter().copied().max().unwrap_or(0),
            today.fire,
            today.fire_old,
            today.audio[0],
            today.audio[1],
            today.audio[2],
            today.flat,
            today.gradient,
            if today.passes() { "PASSES" } else { "fails" },
        );
        let bottom = measure_shape(Rule::Mean, Shape::Bottom);
        println!(
            "#372 diagnostic {}: R1 own {}..{} flow {}..{} | R2 {:.1} against the old band {:.1} | R3 {:.1} {:.1} {:.1} | R4 flat {:?} gradient {} | {}",
            Shape::Bottom.name(),
            bottom.rain_own.iter().copied().min().unwrap_or(0),
            bottom.rain_own.iter().copied().max().unwrap_or(0),
            bottom.rain_flow.iter().copied().min().unwrap_or(0),
            bottom.rain_flow.iter().copied().max().unwrap_or(0),
            bottom.fire,
            bottom.fire_old,
            bottom.audio[0],
            bottom.audio[1],
            bottom.audio[2],
            bottom.flat,
            bottom.gradient,
            if bottom.passes() { "PASSES" } else { "fails" },
        );
        let mut winner: Option<(Rule, Shape)> = None;
        for (rule, width) in candidates() {
            let shape = Shape::Column(width);
            let verdict = measure_shape(rule, shape);
            println!(
                "#372 candidate {} {}: R1 own {}..{} flow {}..{} | R2 {:.1} against the old band {:.1} | R3 {:.1} {:.1} {:.1} | R4 flat {:?} gradient {} | {}",
                rule.name(),
                shape.name(),
                verdict.rain_own.iter().copied().min().unwrap_or(0),
                verdict.rain_own.iter().copied().max().unwrap_or(0),
                verdict.rain_flow.iter().copied().min().unwrap_or(0),
                verdict.rain_flow.iter().copied().max().unwrap_or(0),
                verdict.fire,
                verdict.fire_old,
                verdict.audio[0],
                verdict.audio[1],
                verdict.audio[2],
                verdict.flat,
                verdict.gradient,
                if verdict.passes() { "PASSES" } else { "fails" },
            );
            println!(
                "#372 candidate {} {}: R1 own {own:?} flow {flow:?}",
                rule.name(),
                shape.name(),
                own = verdict.rain_own,
                flow = verdict.rain_flow,
            );
            if verdict.passes() {
                winner = Some((rule, shape));
                break;
            }
        }
        match winner {
            Some((rule, shape)) => {
                println!("#372 the rule that ships: {} {}", rule.name(), shape.name());
            }
            None => {
                println!("#372 no single rule passes all four. #400 answers this per effect:");
                println!(
                    "#400 Fire and Audio Spectrum read the column; every other built-in reads the cell."
                );
            }
        }

        let effects: Vec<Measured> = vec![
            Measured {
                name: "Solid",
                effect: Box::new(canvas_effects::solid::Solid::new()),
                props: None,
                audio: false,
            },
            Measured {
                name: "Gradient",
                effect: Box::new(canvas_effects::gradient::Gradient::new()),
                props: None,
                audio: false,
            },
            Measured {
                name: "Gradient (scrolling, 20)",
                effect: Box::new(canvas_effects::gradient::Gradient::new()),
                props: Some(Props::from([(
                    "scroll_speed".to_string(),
                    canvas_proto::props::PropValue::Number(20.0),
                )])),
                audio: false,
            },
            Measured {
                name: "Rainbow Wave",
                effect: Box::new(canvas_effects::rainbow_wave::RainbowWave::new()),
                props: None,
                audio: false,
            },
            Measured {
                name: "Spiral",
                effect: Box::new(canvas_effects::spiral::Spiral::new()),
                props: None,
                audio: false,
            },
            Measured {
                name: "Breathing",
                effect: Box::new(canvas_effects::breathing::Breathing::new()),
                props: None,
                audio: false,
            },
            Measured {
                name: "Color Cycle",
                effect: Box::new(canvas_effects::color_cycle::ColorCycle::new()),
                props: None,
                audio: false,
            },
            Measured {
                name: "Aurora",
                effect: Box::new(canvas_effects::aurora::Aurora::new()),
                props: None,
                audio: false,
            },
            Measured {
                name: "Rain",
                effect: Box::new(canvas_effects::rain::Rain::with_seed(372)),
                props: Some(purple_rain_props()),
                audio: false,
            },
            Measured {
                name: "Fire",
                effect: Box::new(canvas_effects::fire::Fire::with_seed(372)),
                props: None,
                audio: false,
            },
            Measured {
                name: "Audio Spectrum",
                effect: Box::new(canvas_effects::audio_spectrum::AudioSpectrum::new()),
                props: None,
                audio: true,
            },
        ];
        // #400: the rule is per effect, so each row is measured with the read its own
        // `strip_read` asks for: the full-height column for Fire and Audio Spectrum, today's
        // cell for every other effect.
        println!(
            "#400 effect | read | range | old range | change | old change | level | old level"
        );
        for measured in effects {
            let read = measured.effect.strip_read();
            let cells = match read {
                StripRead::Column => {
                    column_cells(crate::arrangement::STRIP_CELL_MAX, 0.0, 320.0, 8)
                }
                StripRead::Cell => Shape::Today.cells(0.0, 320.0, 8),
            };
            let (candidate, old) = measure_effect(
                measured.effect,
                measured.props,
                measured.audio,
                std::slice::from_ref(&cells),
                Rule::Mean,
            );
            let candidate_range = candidate[0].widest();
            let old_range = old.widest();
            let candidate_change = candidate[0].flicker();
            let old_change = old.flicker();
            let candidate_level = candidate[0].levels();
            let old_level = old.levels();
            println!(
                "#400 {} | {read:?} | {}..{} | {}..{} | {candidate_change:.3} | {old_change:.3} | {}..{} | {}..{}",
                measured.name,
                candidate_range.iter().min().unwrap_or(&0),
                candidate_range.iter().max().unwrap_or(&0),
                old_range.iter().min().unwrap_or(&0),
                old_range.iter().max().unwrap_or(&0),
                candidate_level.iter().cloned().fold(f64::MAX, f64::min).round() as i64,
                candidate_level.iter().cloned().fold(f64::MIN, f64::max).round() as i64,
                old_level.iter().cloned().fold(f64::MAX, f64::min).round() as i64,
                old_level.iter().cloned().fold(f64::MIN, f64::max).round() as i64,
            );
            println!(
                "#400 {} per LED: read {read:?} {candidate_range:?} change {:?} level {:?} | old {old_range:?} change {:?} level {:?}",
                measured.name,
                candidate[0].mean_change(),
                candidate_level.iter().map(|l| l.round()).collect::<Vec<f64>>(),
                old.mean_change(),
                old_level.iter().map(|l| l.round()).collect::<Vec<f64>>(),
            );
        }
    }

    // ---------------------------------------------------------------- spin (#468)
    // spin-tests-begin

    /// A pattern as the 0.17.0 editor saves a spinning one: a frame, and `Motion::spin`.
    fn spinning(leds: u32, arrangement: Arrangement, colors: Vec<Rgb8>, turns: f32) -> Pattern {
        let mut pattern = pattern_on(leds, arrangement, colors);
        pattern.motion = Motion::spin(turns);
        pattern
    }

    /// One light of `leds` LEDs in `arrangement` (`ring()` and `light()` are 8-bit shapes of zone 0).
    fn shaped(id: &str, arrangement: Arrangement, reversed: bool) -> Light {
        let mut l = light(id);
        l.arrangement = arrangement;
        l.reversed = reversed;
        l
    }

    /// Plays `effect` on one light `leds` long that has been playing for `ms`, and takes its frame.
    fn played_for(
        ms: u64,
        leds: u32,
        light: Light,
        effect: PatternTestEffect,
        brightness: u8,
    ) -> Vec<Rgb8> {
        let id = light.device_id.0.clone();
        let mut scene = state_playing(&[&light.id.clone()], vec![light], Some(Box::new(effect)), brightness);
        scene.groups[0].started = Instant::now() - Duration::from_millis(ms);
        let mut runner = SceneRunner::new();
        let devices = vec![strip_device(&id, leds)];
        frame(&mut scene, &mut runner, &devices);
        take(&mut runner, &id, leds)
    }

    /// Each channel within `slack` levels: the clock is real, so a frame is a hair past `ms`.
    fn near(got: &[Rgb8], want: &[Rgb8], slack: u8) {
        assert_eq!(got.len(), want.len(), "{got:?} vs {want:?}");
        for (i, (g, w)) in got.iter().zip(want).enumerate() {
            let close = |a: u8, b: u8| a.abs_diff(b) <= slack;
            assert!(
                close(g.r, w.r) && close(g.g, w.g) && close(g.b, w.b),
                "LED {i}: got {g:?}, wanted {w:?} (±{slack}); frame {got:?}, wanted {want:?}"
            );
        }
    }

    fn rotated(source: &[Rgb8], by: usize) -> Vec<Rgb8> {
        let m = source.len();
        (0..m).map(|i| source[(i + m - by % m) % m]).collect()
    }

    /// The headline: a ring of 8 at 0.25 turns a second moves 2 LEDs every second.
    #[test]
    fn a_ring_of_eight_at_a_quarter_turn_a_second_shifts_two_leds_a_second() {
        let source: Vec<Rgb8> = (0..8).map(|i| Rgb8::new(20 + 25 * i as u8, 5, 9)).collect();
        for (ms, shift) in [(0u64, 0usize), (1000, 2), (2000, 4), (3000, 6), (4000, 0), (500, 1)] {
            let effect =
                PatternTestEffect::new(spinning(8, Arrangement::Ring, source.clone(), 0.25));
            let frame = played_for(ms, 8, ring("d1"), effect, 100);
            near(&frame, &rotated(&source, shift), 2);
        }
    }

    /// A spinning ring painted stroke by stroke keeps its angle (#481): a swap for the same pattern
    /// with other colours is the same animation, so the clock it runs on is carried over; a change
    /// of the motion (or of the frames' timing) starts it over.
    #[test]
    fn a_colour_only_swap_of_a_spinning_pattern_keeps_its_angle_and_a_motion_change_restarts_it() {
        let source: Vec<Rgb8> = (0..8).map(|i| Rgb8::new(20 + 25 * i as u8, 5, 9)).collect();
        let recoloured: Vec<Rgb8> = (0..8).map(|i| Rgb8::new(9, 5, 20 + 25 * i as u8)).collect();
        let install = |scene: &mut SceneState, pattern: Pattern| {
            let effect: Box<dyn Effect> = Box::new(PatternTestEffect::new(pattern));
            let generation = scene.groups[0].effect_generation + 1;
            let strip_read = effect.strip_read();
            scene.groups[0].install(Some(effect), InputNeeds::default(), strip_read, None, generation);
        };
        let shown = |scene: &mut SceneState| {
            let mut runner = SceneRunner::new();
            frame(scene, &mut runner, &[strip_device("d1", 8)]);
            take(&mut runner, "d1", 8)
        };
        let mut scene = state_playing(&["d1#z0"], vec![ring("d1")], None, 100);
        install(&mut scene, spinning(8, Arrangement::Ring, source.clone(), 0.25));
        // Two seconds in: half a lap, four LEDs.
        scene.groups[0].started = Instant::now() - Duration::from_millis(2000);
        near(&shown(&mut scene), &rotated(&source, 4), 2);

        // The same animation in other colours: still half a lap in, not back at angle 0.
        install(&mut scene, spinning(8, Arrangement::Ring, recoloured.clone(), 0.25));
        near(&shown(&mut scene), &rotated(&recoloured, 4), 2);

        // Another speed is another animation: it starts at angle 0.
        install(&mut scene, spinning(8, Arrangement::Ring, recoloured.clone(), 0.5));
        near(&shown(&mut scene), &recoloured, 2);

        // So does a change of the frames' timing: the clock of a pattern with another hold starts over.
        let backdated = Instant::now() - Duration::from_millis(2000);
        scene.groups[0].started = backdated;
        let mut timed = spinning(8, Arrangement::Ring, recoloured.clone(), 0.5);
        timed.frames[0].hold = 50;
        install(&mut scene, timed);
        assert!(scene.groups[0].started > backdated + Duration::from_millis(1000), "a new hold starts the clock over");
    }

    /// A line wraps too: its end feeds its start.
    #[test]
    fn a_line_wraps_as_a_ring_does() {
        let source: Vec<Rgb8> = (0..8).map(|i| Rgb8::new(20 + 25 * i as u8, 5, 9)).collect();
        let effect = PatternTestEffect::new(spinning(8, Arrangement::Strip, source.clone(), 0.25));
        let frame = played_for(1000, 8, light("d1"), effect, 100);
        near(&frame, &rotated(&source, 2), 2);
        assert_eq!(frame[0], source[6], "the last colours came round to the start");
    }

    /// Between two LEDs the colour is the OKLab blend of the neighbours, not an RGB average.
    #[test]
    fn a_fraction_of_a_step_blends_the_neighbours_in_oklab() {
        let mut source = vec![BLUE; 8];
        source[0] = RED;
        // 0.25 turns a second for 125 ms on 8 LEDs: a quarter of an LED.
        let effect = PatternTestEffect::new(spinning(8, Arrangement::Ring, source.clone(), 0.25));
        let frame = played_for(125, 8, ring("d1"), effect, 100);
        // LED 0 reads LED 0 and the one behind it; LED 1 reads LED 1 (blue) and LED 0 (red).
        let quarter = crate::pattern_spin::mix(BLUE, RED, 0.25);
        near(&frame[1..2], &[quarter], 3);
        assert_ne!(frame[1], Rgb8::new(64, 0, 191), "an RGB average would be (64, 0, 191)");
        // Half an LED: the exact OKLab midpoint of red and blue.
        let effect = PatternTestEffect::new(spinning(8, Arrangement::Ring, source.clone(), 0.25));
        let frame = played_for(250, 8, ring("d1"), effect, 100);
        near(&frame[1..2], &[crate::pattern_spin::mix(BLUE, RED, 0.5)], 3);
    }

    /// The light's own `reversed` is applied after the turn, and brightness after that.
    #[test]
    fn reversed_and_brightness_come_after_the_turn() {
        let source: Vec<Rgb8> = (0..8).map(|i| Rgb8::new(40 + 25 * i as u8, 0, 0)).collect();
        let mk = || PatternTestEffect::new(spinning(8, Arrangement::Ring, source.clone(), 0.25));
        let plain = played_for(1000, 8, shaped("d1", Arrangement::Ring, false), mk(), 100);
        let flipped = played_for(1000, 8, shaped("d1", Arrangement::Ring, true), mk(), 100);
        assert_ne!(plain, source, "the picture has turned");
        // Turn first, flip after: the flipped light shows the turned picture backwards.
        let mut want = plain.clone();
        want.reverse();
        near(&flipped, &want, 2);
        // Flip first, turn after would turn it the other way round: that is not what plays.
        let mut backwards = source.clone();
        backwards.reverse();
        assert_ne!(flipped, rotated(&backwards, 2), "a flipped light spins the way it is flipped");
        let dim = played_for(1000, 8, shaped("d1", Arrangement::Ring, false), mk(), 50);
        for (d, p) in dim.iter().zip(&plain) {
            assert!(d.r.abs_diff(p.r / 2) <= 3, "{d:?} is half of {p:?}");
        }
    }

    /// The speed is in laps: a ring of 8 and a ring of 40 are both a quarter round after a second.
    #[test]
    fn the_speed_is_the_same_on_any_led_count() {
        for leds in [8u32, 40, 12, 100] {
            let source: Vec<Rgb8> =
                (0..leds).map(|i| Rgb8::new((i % 200) as u8 + 30, (i / 200) as u8, 3)).collect();
            let effect =
                PatternTestEffect::new(spinning(leds, Arrangement::Ring, source.clone(), 0.25));
            let frame = played_for(1000, leds, ring("d1"), effect, 100);
            near(&frame[(leds / 4) as usize..][..1], &source[..1], 2);
        }
    }

    /// A pattern from a 0.16.0 file (two frames that hold 0, which 0.16.0 wrote as "unused", and a
    /// motion this version does not know, `rotate`) plays exactly the fitted colours of its first frame, at any time, as it did before
    /// Spin existed. The daemon's `a_0_16_0_pattern_file_plays_as_it_did` loads the file itself.
    #[test]
    fn a_pattern_with_an_unknown_motion_plays_its_first_frame_unchanged() {
        let first = vec![RED, GREEN, BLUE, Rgb8::new(255, 255, 255)];
        let second = vec![BLUE, Rgb8::new(255, 255, 255), Rgb8::BLACK, Rgb8::new(255, 0, 255)];
        let mut pattern = pattern_with(
            vec![
                PatternFrame { colors: first.clone(), hold: 0, transition: None, extra: Default::default() },
                PatternFrame { colors: second, hold: 0, transition: None, extra: Default::default() },
            ],
            4,
            Arrangement::Ring,
        );
        pattern.motion = Motion { kind: "rotate".into(), params: Default::default() };
        assert_eq!(pattern.motion.as_spin(), None);
        for ms in [0u64, 400, 2500, 90_000] {
            let frame = played_for(ms, 4, ring("d1"), PatternTestEffect::new(pattern.clone()), 100);
            assert_eq!(frame, first, "at {ms} ms");
        }
        // The light's direction still flips it, as it did.
        let frame = played_for(
            900,
            4,
            shaped("d1", Arrangement::Ring, true),
            PatternTestEffect::new(pattern),
            100,
        );
        let mut flipped = first;
        flipped.reverse();
        assert_eq!(frame, flipped);
    }

    /// A speed of zero is no motion: it plays as the static frame.
    #[test]
    fn a_spin_of_zero_plays_as_no_motion() {
        let source = ramp(8);
        let effect = PatternTestEffect::new(spinning(8, Arrangement::Ring, source.clone(), 0.0));
        assert_eq!(played_for(1234, 8, ring("d1"), effect, 100), source);
    }

    /// A pattern with no motion turns nothing per tick, however long it has played; a spinning
    /// one turns its light every tick.
    #[test]
    fn a_static_pattern_does_no_per_tick_work() {
        let run = |pattern: Pattern| {
            let effect = PatternTestEffect::new(pattern);
            let mut scene = state_playing(&["d1#z0"], vec![ring("d1")], Some(Box::new(effect)), 100);
            scene.groups[0].started = Instant::now() - Duration::from_secs(9);
            let mut runner = SceneRunner::new();
            let devices = vec![strip_device("d1", 8)];
            for _ in 0..10 {
                frame(&mut scene, &mut runner, &devices);
            }
            assert!(runner.groups[0].colors[0].len() == 8);
            (runner.groups[0].spun, runner.groups[0].spin.is_some())
        };
        assert_eq!(run(pattern_on(8, Arrangement::Ring, ramp(8))), (0, false));
        assert_eq!(run(spinning(8, Arrangement::Ring, ramp(8), 0.25)), (10, true));
    }
    // spin-tests-end

    // ---------------------------------------------------------------- sequence (#468 phase 4)
    // sequence-tests-begin

    /// Two fans of 8 (rings) and a strip of 10: the design's table row 4.
    fn seq_lights() -> Vec<Light> {
        vec![ring("f1"), ring("f2"), light("s")]
    }

    fn seq_devices() -> Vec<DeviceInfo> {
        vec![strip_device("f1", 8), strip_device("f2", 8), strip_device("s", 10)]
    }

    const SEQ_ORDER: [&str; 3] = ["f1#z0", "f2#z0", "s#z0"];

    /// The three devices' frames after one tick of `pattern` that has been playing for `ms`, as
    /// `(f1, f2, s)`, in a group of `members` with `sequence`.
    fn run_sequence(
        members: &[&str],
        lights: Vec<Light>,
        sequence: Option<SequenceShape>,
        pattern: Pattern,
        ms: u64,
    ) -> (Vec<Rgb8>, Vec<Rgb8>, Vec<Rgb8>) {
        let mut scene = state_playing(members, lights, Some(Box::new(PatternTestEffect::new(pattern))), 100);
        scene.groups[0].sequence = sequence;
        scene.groups[0].started = Instant::now() - Duration::from_millis(ms);
        let mut runner = SceneRunner::new();
        let devices = seq_devices();
        frame(&mut scene, &mut runner, &devices);
        (take(&mut runner, "f1", 8), take(&mut runner, "f2", 8), take(&mut runner, "s", 10))
    }

    /// Where each member sits in the run, by LED index: `(f1, f2, s)` slices of `run` for `order`.
    fn slices_of(run: &[Rgb8], order: &[&str]) -> (Vec<Rgb8>, Vec<Rgb8>, Vec<Rgb8>) {
        let mut at = 0;
        let mut out = std::collections::HashMap::new();
        for id in order {
            let len = if id.starts_with('s') { 10 } else { 8 };
            out.insert(*id, run[at..at + len].to_vec());
            at += len;
        }
        (out["f1#z0"].clone(), out["f2#z0"].clone(), out["s#z0"].clone())
    }

    /// The run is the members' LEDs end to end, in `members` order: with a pattern built on 26 the
    /// run is an exact copy, so each light shows its own slice, and a reordered group reorders it.
    #[test]
    fn a_sequence_runs_through_the_members_in_order() {
        let run = ramp(26);
        for shape in [SequenceShape::Ring, SequenceShape::Line] {
            let (f1, f2, s) = run_sequence(
                &SEQ_ORDER,
                seq_lights(),
                Some(shape),
                pattern_on(26, Arrangement::Ring, run.clone()),
                0,
            );
            let want = slices_of(&run, &SEQ_ORDER);
            assert_eq!((f1, f2, s), want, "{shape:?}: fan 1, fan 2, then the strip");
            // Reordered: the strip first, then fan 2, then fan 1.
            let order = ["s#z0", "f2#z0", "f1#z0"];
            let got = run_sequence(&order, seq_lights(), Some(shape), pattern_on(26, Arrangement::Ring, run.clone()), 0);
            assert_eq!(got, slices_of(&run, &order), "{shape:?}: the run reordered with the members");
        }
    }

    /// The pattern is fitted ONCE to N = 8 + 8 + 10 as a ring or as a line: a pattern built on 13
    /// stretches to 26 across the lights, not to each light.
    #[test]
    fn a_sequence_fits_the_pattern_once_to_the_sum_of_the_leds() {
        let built = ramp(13);
        let on = BuiltOn { led_count: 13, arrangement: Arrangement::Ring, grid: None , extra: Default::default() };
        for (shape, arrangement) in
            [(SequenceShape::Ring, Arrangement::Ring), (SequenceShape::Line, Arrangement::Strip)]
        {
            let want_run = fit_colors(&built, &on, 26, arrangement);
            let got = run_sequence(
                &SEQ_ORDER,
                seq_lights(),
                Some(shape),
                pattern_on(13, Arrangement::Ring, built.clone()),
                0,
            );
            assert_eq!(got, slices_of(&want_run, &SEQ_ORDER), "{shape:?} over 26 LEDs");
        }
        // A ring stretch and a line stretch of 13 to 26 differ, so the two shapes are two fits.
        assert_ne!(
            fit_colors(&built, &on, 26, Arrangement::Ring),
            fit_colors(&built, &on, 26, Arrangement::Strip)
        );
    }

    /// Each light applies its OWN `first_led` and `reversed` to its slice of the run.
    #[test]
    fn each_member_applies_its_own_first_led_and_reversed() {
        let run = ramp(26);
        let mut lights = seq_lights();
        lights[0].reversed = true; // fan 1: reversed, no first LED
        lights[1].first_led = Some(3); // fan 2: LED 3 first, forward
        lights[2].first_led = Some(2); // the strip: LED 2 first and reversed
        lights[2].reversed = true;
        let got = run_sequence(
            &SEQ_ORDER,
            lights.clone(),
            Some(SequenceShape::Ring),
            pattern_on(26, Arrangement::Ring, run.clone()),
            0,
        );
        let (mut f1, mut f2, mut s) = slices_of(&run, &SEQ_ORDER);
        apply_led_order(&mut f1, None, true);
        apply_led_order(&mut f2, Some(3), false);
        apply_led_order(&mut s, Some(2), true);
        assert_eq!(got, (f1.clone(), f2, s), "each light's own order, after the run is cut");
        // The reversed fan literally shows its slice backwards: LED 0 reads position 7.
        assert_eq!(got.0[0], run[7]);
        assert_eq!(got.0[7], run[0]);
    }

    /// One LED of a lit run at `position`, black elsewhere, in a ring of 26.
    fn lit_at(position: usize) -> Vec<Rgb8> {
        let mut v = vec![Rgb8::BLACK; 26];
        v[position] = RED;
        v
    }

    /// The (light, LED) that shows red in a frame of three devices, or a note of what lit.
    fn lit_led(frames: &(Vec<Rgb8>, Vec<Rgb8>, Vec<Rgb8>)) -> Option<(&'static str, usize)> {
        let mut found = Vec::new();
        for (name, f) in [("f1", &frames.0), ("f2", &frames.1), ("s", &frames.2)] {
            for (i, c) in f.iter().enumerate() {
                if c.r > 200 {
                    found.push((name, i));
                }
            }
        }
        (found.len() == 1).then(|| found[0])
    }

    /// Spin turns the whole run: a lit LED at the last position of fan 1 is on fan 2's first LED one
    /// LED of turn later, and the same across fan 2 to the strip, and off the strip's end back to
    /// fan 1's first LED (a ring wraps; so does a line: it chases off the end and back in).
    #[test]
    fn spin_crosses_each_join_of_the_run() {
        // One LED of 26 a second: 1/26 turns a second.
        let one_led_a_second = 1.0 / 26.0;
        for shape in [SequenceShape::Ring, SequenceShape::Line] {
            for (from, now_at) in [
                (7usize, ("f2", 0usize)),
                (15, ("s", 0)),
                (25, ("f1", 0)),
                (3, ("f1", 4)),
            ] {
                let mk = || {
                    let mut p = pattern_on(26, Arrangement::Ring, lit_at(from));
                    p.motion = Motion::spin(one_led_a_second);
                    p
                };
                let before = run_sequence(&SEQ_ORDER, seq_lights(), Some(shape), mk(), 0);
                let was = match from {
                    0..=7 => ("f1", from),
                    8..=15 => ("f2", from - 8),
                    _ => ("s", from - 16),
                };
                assert_eq!(lit_led(&before), Some(was), "{shape:?}: the lit LED at tick 0");
                // 1 s on: the colour has moved one LED along the run, across the join.
                let after = run_sequence(&SEQ_ORDER, seq_lights(), Some(shape), mk(), 1000);
                assert_eq!(lit_led(&after), Some(now_at), "{shape:?}: from run position {from}");
            }
        }
    }

    /// Frames blend across the whole run (one blend of N LEDs), then the run is cut per light.
    #[test]
    fn frames_blend_over_the_run() {
        use canvas_proto::pattern::Easing::Linear;
        let a = ramp(26);
        let mut b = a.clone();
        b.reverse();
        let frames = vec![
            PatternFrame { colors: a.clone(), hold: LONG, transition: fade_of(LONG, Linear), extra: Default::default() },
            PatternFrame { colors: b.clone(), hold: LONG, transition: None, extra: Default::default() },
        ];
        let at_mid = run_sequence(
            &SEQ_ORDER,
            seq_lights(),
            Some(SequenceShape::Line),
            pattern_with(frames.clone(), 26, Arrangement::Strip),
            150_000,
        );
        let mid: Vec<Rgb8> = (0..26).map(|i| crate::pattern_spin::mix(a[i], b[i], 0.5)).collect();
        let want = slices_of(&mid, &SEQ_ORDER);
        near(&at_mid.0, &want.0, 1);
        near(&at_mid.1, &want.1, 1);
        near(&at_mid.2, &want.2, 1);
        // During the hold, the run is frame 0 exactly.
        let held = run_sequence(&SEQ_ORDER, seq_lights(), Some(SequenceShape::Line), pattern_with(frames, 26, Arrangement::Strip), 50_000);
        assert_eq!(held, slices_of(&a, &SEQ_ORDER));
    }

    /// `None` is today's: every light fits the whole pattern to itself, in its own arrangement.
    #[test]
    fn no_sequence_fits_each_light_on_its_own() {
        let built = ramp(13);
        let on = BuiltOn { led_count: 13, arrangement: Arrangement::Ring, grid: None , extra: Default::default() };
        let (f1, f2, s) =
            run_sequence(&SEQ_ORDER, seq_lights(), None, pattern_on(13, Arrangement::Ring, built.clone()), 0);
        assert_eq!(f1, fit_colors(&built, &on, 8, Arrangement::Ring));
        assert_eq!(f2, fit_colors(&built, &on, 8, Arrangement::Ring));
        assert_eq!(s, fit_colors(&built, &on, 10, Arrangement::Strip));
    }

    /// A canvas effect ignores `sequence`: the frames are the same with and without it.
    #[test]
    fn a_canvas_effect_ignores_the_sequence() {
        let play = |sequence| {
            let mut scene = state_playing(&SEQ_ORDER, seq_lights(), Some(Box::new(HorizontalRamp)), 100);
            scene.groups[0].sequence = sequence;
            let mut runner = SceneRunner::new();
            let devices = seq_devices();
            frame(&mut scene, &mut runner, &devices);
            (take(&mut runner, "f1", 8), take(&mut runner, "f2", 8), take(&mut runner, "s", 10))
        };
        let plain = play(None);
        assert_eq!(play(Some(SequenceShape::Ring)), plain);
        assert_eq!(play(Some(SequenceShape::Line)), plain);
        assert!(plain.0.iter().any(|c| *c != Rgb8::BLACK), "the canvas effect drew something");
    }

    /// A member with no LEDs (its device is not there) takes no place in the run, and no panic.
    #[test]
    fn a_member_without_leds_is_skipped_in_the_run() {
        let run = ramp(16);
        let mut scene = state_playing(
            &["f1#z0", "ghost#z0", "f2#z0"],
            vec![ring("f1"), ring("ghost"), ring("f2")],
            Some(Box::new(PatternTestEffect::new(pattern_on(16, Arrangement::Ring, run.clone())))),
            100,
        );
        scene.groups[0].sequence = Some(SequenceShape::Ring);
        let mut runner = SceneRunner::new();
        let devices = vec![strip_device("f1", 8), strip_device("f2", 8)];
        frame(&mut scene, &mut runner, &devices);
        assert_eq!(take(&mut runner, "f1", 8), run[0..8].to_vec());
        assert_eq!(take(&mut runner, "f2", 8), run[8..16].to_vec(), "fan 2 follows fan 1: N is 16");
    }

    /// A still sequence keeps today's zero per-tick work, and fits once.
    #[test]
    fn a_still_sequence_does_no_per_tick_work_and_fits_once() {
        let mut scene = state_playing(
            &SEQ_ORDER,
            seq_lights(),
            Some(Box::new(PatternTestEffect::new(pattern_on(26, Arrangement::Ring, ramp(26))))),
            100,
        );
        scene.groups[0].sequence = Some(SequenceShape::Ring);
        scene.groups[0].started = Instant::now() - Duration::from_secs(9);
        let mut runner = SceneRunner::new();
        let devices = seq_devices();
        for _ in 0..10 {
            frame(&mut scene, &mut runner, &devices);
        }
        let g = &runner.groups[0];
        assert_eq!((g.spun, g.framed, g.fits, g.spin.is_some(), g.frames.is_some()), (0, 0, 1, false, false));
        // A spinning run turns once per tick, not once per light.
        let mut p = pattern_on(26, Arrangement::Ring, ramp(26));
        p.motion = Motion::spin(0.25);
        let mut scene = state_playing(&SEQ_ORDER, seq_lights(), Some(Box::new(PatternTestEffect::new(p))), 100);
        scene.groups[0].sequence = Some(SequenceShape::Ring);
        let mut runner = SceneRunner::new();
        for _ in 0..10 {
            frame(&mut scene, &mut runner, &devices);
        }
        assert_eq!((runner.groups[0].spun, runner.groups[0].fits), (10, 1), "one turn a tick for three lights");
    }

    /// The recorded run: one LED lit at the 7th LED of fan 1, spinning round the run one LED a
    /// second, one frame dumped per second from the fake devices. It prints the three devices as
    /// rows (`#` lit, `.` dark) so the crossing from fan 1 to fan 2 can be read, and asserts the
    /// path: fan 1 LED 6, LED 7, then fan 2 LED 0, 1, 2.
    #[test]
    fn a_recorded_run_crosses_from_fan_one_to_fan_two() {
        let one_led_a_second = 1.0 / 26.0;
        let mut path = Vec::new();
        println!("sequence run, ring of 8 + 8 + 10, spin 1 LED a second, one frame a second:");
        for second in 0..5u64 {
            let mut p = pattern_on(26, Arrangement::Ring, lit_at(6));
            p.motion = Motion::spin(one_led_a_second);
            let frames = run_sequence(&SEQ_ORDER, seq_lights(), Some(SequenceShape::Ring), p, second * 1000);
            let row = |f: &[Rgb8]| f.iter().map(|c| if c.r > 200 { '#' } else { '.' }).collect::<String>();
            println!("t={second}s  fan1 {}  fan2 {}  strip {}", row(&frames.0), row(&frames.1), row(&frames.2));
            path.push(lit_led(&frames).expect("exactly one lit LED"));
        }
        assert_eq!(path, [("f1", 6), ("f1", 7), ("f2", 0), ("f2", 1), ("f2", 2)]);
    }

    // sequence-tests-end

    // ---------------------------------------------------------------- frames (#468)
    // frames-tests-begin

    const LONG: u32 = 100_000;

    fn fade_of(ms: u32, easing: canvas_proto::pattern::Easing) -> Option<canvas_proto::pattern::Transition> {
        Some(canvas_proto::pattern::Transition { kind: canvas_proto::pattern::TransitionKind::Fade, ms, easing , extra: Default::default() })
    }

    fn solid(leds: usize, colour: Rgb8, hold: u32, transition: Option<canvas_proto::pattern::Transition>) -> PatternFrame {
        PatternFrame { colors: vec![colour; leds], hold, transition, extra: Default::default() }
    }

    /// Plays a frames pattern on one ring of 8, `ms` into its clock. The spans are 100 s, so the
    /// few milliseconds a real clock adds change no colour by a level.
    fn framed_at(ms: u64, frames: Vec<PatternFrame>, looping: bool) -> Vec<Rgb8> {
        let mut pattern = pattern_with(frames, 8, Arrangement::Ring);
        if !looping {
            pattern.playback = Some(canvas_proto::pattern::Playback { looping: false , extra: Default::default() });
        }
        played_for(ms, 8, ring("d1"), PatternTestEffect::new(pattern), 100)
    }

    fn abc() -> Vec<PatternFrame> {
        vec![solid(8, RED, LONG, None), solid(8, GREEN, LONG, None), solid(8, BLUE, LONG, None)]
    }

    /// Each frame holds its colour for its hold and the next replaces it at the end (a cut).
    #[test]
    fn frames_hold_and_cut_in_order_and_the_loop_comes_round() {
        for (ms, want) in [
            (50_000u64, RED),
            (150_000, GREEN),
            (250_000, BLUE),
            (350_000, RED), // looped: 300 s is one pass
            (450_000, GREEN),
        ] {
            assert_eq!(framed_at(ms, abc(), true), vec![want; 8], "at {ms} ms");
        }
    }

    /// Without Loop the last frame stays for ever.
    #[test]
    fn a_pattern_that_does_not_loop_stops_on_its_last_frame() {
        assert_eq!(framed_at(150_000, abc(), false), vec![GREEN; 8]);
        for ms in [300_500u64, 9_000_000, 90_000_000_000] {
            assert_eq!(framed_at(ms, abc(), false), vec![BLUE; 8], "at {ms} ms");
        }
    }

    /// A fade blends in OKLab: red into blue is the OKLab midpoint, never the RGB average.
    #[test]
    fn a_fade_midpoint_is_the_oklab_mix() {
        let frames = vec![
            solid(8, RED, LONG, fade_of(LONG, canvas_proto::pattern::Easing::Linear)),
            solid(8, BLUE, LONG, None),
        ];
        // Frame 0 holds to 100 s, then fades for 100 s: 150 s is halfway.
        let frame = framed_at(150_000, frames.clone(), true);
        near(&frame, &[crate::pattern_spin::mix(RED, BLUE, 0.5); 8], 1);
        assert_ne!(frame[0], Rgb8::new(128, 0, 128), "an RGB average would be (128, 0, 128)");
        // A quarter in; and the hold before the fade shows the frame solid.
        near(&framed_at(125_000, frames.clone(), true), &[crate::pattern_spin::mix(RED, BLUE, 0.25); 8], 1);
        assert_eq!(framed_at(60_000, frames.clone(), true), vec![RED; 8]);
        // After the fade, frame 1 holds solid, then the loop cuts to frame 0 (it has no fade out).
        assert_eq!(framed_at(250_000, frames, true), vec![BLUE; 8]);
    }

    /// Each easing paces the same fade differently: at the halfway point of the time, ease-in is a
    /// quarter of the way and ease-out three quarters.
    #[test]
    fn each_easing_paces_a_fade() {
        use canvas_proto::pattern::Easing::*;
        for (easing, u) in [(Linear, 0.5), (EaseIn, 0.25), (EaseOut, 0.75), (EaseInOut, 0.5)] {
            let frames = vec![solid(8, RED, LONG, fade_of(LONG, easing)), solid(8, BLUE, LONG, None)];
            near(&framed_at(150_000, frames, true), &[crate::pattern_spin::mix(RED, BLUE, u); 8], 1);
        }
    }

    /// The last frame fades back into the first when the pattern loops, and the cycle's end is frame
    /// 0: no jump across the seam.
    #[test]
    fn the_last_frame_fades_into_the_first_and_the_loop_has_no_seam() {
        use canvas_proto::pattern::Easing::Linear;
        let frames = vec![
            solid(8, RED, LONG, None),
            solid(8, BLUE, LONG, fade_of(LONG, Linear)), // 100 s hold, then 100 s back to red
        ];
        let cycle = 300_000u64;
        near(&framed_at(250_000, frames.clone(), true), &[crate::pattern_spin::mix(BLUE, RED, 0.5); 8], 1);
        // A few ms (the real clock) either side of the seam: both are red to within a level.
        near(&framed_at(cycle - 5, frames.clone(), true), &[RED; 8], 1);
        near(&framed_at(cycle + 5, frames.clone(), true), &[RED; 8], 1);
        // Not looping, that last fade is not played: the pattern ends holding blue.
        assert_eq!(framed_at(250_000, frames, false), vec![BLUE; 8]);
    }

    /// Spin turns the blended frame (after the blend), and `reversed` flips it after that.
    #[test]
    fn spin_rotates_the_blended_frame_and_reversed_comes_last() {
        use canvas_proto::pattern::Easing::Linear;
        let lit = |c: Rgb8| {
            let mut v = vec![Rgb8::BLACK; 8];
            v[0] = c;
            v
        };
        let frames = vec![
            PatternFrame { colors: lit(RED), hold: LONG, transition: fade_of(LONG, Linear), extra: Default::default() },
            PatternFrame { colors: lit(BLUE), hold: LONG, transition: None, extra: Default::default() },
        ];
        // 150 s in: the lit LED is the red-blue midpoint. A quarter lap by then (0.25 / 150 turns a
        // second) is two LEDs of eight, so the lit LED is at 2; the clock's few ms move it a
        // thousandth of an LED.
        let mk = || {
            let mut p = pattern_with(frames.clone(), 8, Arrangement::Ring);
            p.motion = Motion::spin(0.25 / 150.0);
            PatternTestEffect::new(p)
        };
        let plain = played_for(150_000, 8, shaped("d1", Arrangement::Ring, false), mk(), 100);
        let mid = crate::pattern_spin::mix(RED, BLUE, 0.5);
        let mut want = vec![Rgb8::BLACK; 8];
        want[2] = mid;
        near(&plain, &want, 1);
        let flipped = played_for(150_000, 8, shaped("d1", Arrangement::Ring, true), mk(), 100);
        let mut want = vec![Rgb8::BLACK; 8];
        want[5] = mid;
        near(&flipped, &want, 1);
    }

    /// A light's own `reversed` applies to a frame that is held and one that is fading.
    #[test]
    fn reversed_applies_to_every_frame() {
        use canvas_proto::pattern::Easing::Linear;
        let ramp8: Vec<Rgb8> = (0..8).map(|i| Rgb8::new(20 + 30 * i as u8, 0, 0)).collect();
        let mut flat = ramp8.clone();
        flat.reverse();
        let flat_copy = flat.clone();
        let frames = vec![
            PatternFrame { colors: ramp8.clone(), hold: LONG, transition: fade_of(LONG, Linear), extra: Default::default() },
            PatternFrame { colors: flat, hold: LONG, transition: None, extra: Default::default() },
        ];
        let play = |ms: u64, reversed: bool| {
            played_for(
                ms,
                8,
                shaped("d1", Arrangement::Ring, reversed),
                PatternTestEffect::new(pattern_with(frames.clone(), 8, Arrangement::Ring)),
                100,
            )
        };
        let held = play(50_000, true);
        let mut want = ramp8.clone();
        want.reverse();
        assert_eq!(held, want);
        let fading_plain = play(150_000, false);
        let blend: Vec<Rgb8> = (0..8).map(|i| crate::pattern_spin::mix(ramp8[i], flat_copy[i], 0.5)).collect();
        near(&fading_plain, &blend, 1);
        let mut fading_flipped = play(150_000, true);
        fading_flipped.reverse();
        near(&fading_flipped, &blend, 1);
    }

    /// One frame, or frames that take no time, play still: no per-tick work and no frame set. A
    /// pattern of frames does its work every tick, and fits every frame once per change.
    #[test]
    fn only_a_pattern_that_plays_does_per_tick_work_and_fitting_happens_once() {
        let run = |pattern: Pattern| {
            let effect = PatternTestEffect::new(pattern);
            let mut scene = state_playing(&["d1#z0"], vec![ring("d1")], Some(Box::new(effect)), 100);
            scene.groups[0].started = Instant::now() - Duration::from_secs(9);
            let mut runner = SceneRunner::new();
            let devices = vec![strip_device("d1", 8)];
            for _ in 0..10 {
                frame(&mut scene, &mut runner, &devices);
            }
            let g = &runner.groups[0];
            (g.framed, g.frames.is_some(), g.fits)
        };
        assert_eq!(run(pattern_on(8, Arrangement::Ring, ramp(8))), (0, false, 1), "one frame");
        let no_time = pattern_with(vec![solid(8, RED, 0, None), solid(8, BLUE, 0, None)], 8, Arrangement::Ring);
        assert_eq!(run(no_time), (0, false, 1), "frames that take no time");
        let playing = pattern_with(abc(), 8, Arrangement::Ring);
        assert_eq!(run(playing), (10, true, 1), "frames play every tick and are fitted once for ten ticks");
    }

    /// A frame is fitted to each light's own shape, like frame 0 always was: a ring pattern of 8
    /// on a light of 4 stretches every frame.
    #[test]
    fn every_frame_is_fitted_to_the_light() {
        let mut a = vec![Rgb8::BLACK; 8];
        a[0] = RED;
        let mut b = vec![Rgb8::BLACK; 8];
        b[0] = BLUE;
        let pattern = pattern_with(
            vec![
                PatternFrame { colors: a, hold: LONG, transition: None, extra: Default::default() },
                PatternFrame { colors: b, hold: LONG, transition: None, extra: Default::default() },
            ],
            8,
            Arrangement::Ring,
        );
        let first = played_for(50_000, 4, shaped("d1", Arrangement::Ring, false), PatternTestEffect::new(pattern.clone()), 100);
        let second = played_for(150_000, 4, shaped("d1", Arrangement::Ring, false), PatternTestEffect::new(pattern), 100);
        assert_eq!(first[0], RED);
        assert_eq!(second[0], BLUE);
        assert_eq!(first.len(), 4);
    }
    // frames-tests-end
}

/// The group preview's runner side (#378).
#[cfg(test)]
mod group_preview_tests {
    use super::*;
    use canvas_proto::device::{DeviceKind, ZoneInfo, ZoneKind};
    use canvas_proto::props::PropertySchema;
    use canvas_proto::scene::{zone_light_id, Arrangement};

    const RED: Rgb8 = Rgb8::new(255, 0, 0);
    const BLUE: Rgb8 = Rgb8::new(0, 0, 255);

    fn strip_device(id: &str, leds: u32) -> DeviceInfo {
        DeviceInfo {
            id: DeviceId(id.to_string()),
            name: id.to_string(),
            vendor: "test".into(),
            kind: DeviceKind::Other,
            adapter: "fake".into(),
            adapter_index: 0,
            serial: String::new(),
            location: String::new(),
            zones: vec![ZoneInfo {
                index: 0,
                name: "zone0".into(),
                kind: ZoneKind::Linear,
                led_count: leds,
                min_leds: leds,
                max_leds: leds,
                resizable: false,
            }],
            connected: true,
        }
    }

    fn light(id: &str) -> Light {
        let device_id = DeviceId(id.to_string());
        Light {
            id: zone_light_id(&device_id, 0),
            device_id,
            zone_index: 0,
            leds: None,
            name: None,
            arrangement: Arrangement::Strip,
            reversed: false,
            kind: None,
            copies: None,
            first_led: None,
            extra: Default::default(),
        }
    }

    /// Paints the left half of the canvas red and the right half blue; panics on `update` when
    /// told to.
    struct Halves {
        panic: bool,
    }

    impl Effect for Halves {
        fn schema(&self) -> PropertySchema {
            PropertySchema {
                id: "test_halves".into(),
                name: "Halves".into(),
                description: String::new(),
                needs: InputNeeds::default(),
                properties: vec![],
                presets: vec![],
                thumbnail: None,
            }
        }
        fn init(&mut self, _props: &Props) {}
        fn update(&mut self, _dt: f32, canvas: &mut Canvas, _inputs: &Inputs) {
            if self.panic {
                panic!("the effect broke");
            }
            let half = canvas.width / 2;
            for y in 0..canvas.height {
                for x in 0..canvas.width {
                    canvas.set(x, y, if x < half { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] });
                }
            }
        }
    }

    /// A scene of one group `id` over device `d1` (4 LEDs), playing `effect` at `brightness`.
    ///
    /// The strip read is the effect's own, read once here the way the engine reads it when the
    /// effect is installed (#400).
    fn scene_of(id: &str, effect: Option<Box<dyn Effect>>, brightness: u8) -> SceneState {
        let strip_read = effect.as_deref().map(|e| e.strip_read()).unwrap_or_default();
        SceneState {
            generation: 1,
            lights: vec![light("d1")],
            groups: vec![GroupSlot {
                id: id.into(),
                members: vec!["d1#z0".into()],
                mode: GroupMode::FlowAcross,
                sequence: None,
                brightness,
                effect,
                needs: InputNeeds::default(),
                strip_read,
                effect_generation: 1,
                started: Instant::now(),
                timing: None,
                pending_props: None,
                failed: None,
                runtime_failure: None,
            }],
            fade_pending: false,
        }
    }

    fn params(group_preview: Option<GroupTap>, now: Instant) -> FrameParams {
        FrameParams {
            dt: 1.0 / 30.0,
            now,
            brightness: 1.0,
            warmth: [1.0; 3],
            white_balance: Arc::new(HashMap::new()),
            input_source: None,
            want_light_preview: false,
            group_preview,
            preview: None,
        }
    }

    /// One frame, as the engine's loop runs it; the frame's output comes back.
    fn frame(scene: &mut SceneState, runner: &mut SceneRunner, params: &FrameParams) -> FrameOutput {
        let generation = runner.generation();
        let works = runner.take_works();
        let input = scene.take_input(&[strip_device("d1", 4)], generation, works);
        let output = runner.render(input, params);
        let mut done = std::mem::take(runner.done());
        let superseded = scene.put_back(&mut done);
        assert!(superseded.is_empty(), "one frame supersedes no effect");
        output
    }

    fn tap(index: usize, serial: u64) -> Option<GroupTap> {
        Some(GroupTap { index, serial })
    }

    fn pixel(frame: &GroupFrame, x: u32, y: u32) -> Rgb8 {
        let at = ((y * frame.width + x) * 3) as usize;
        Rgb8::new(frame.rgb[at], frame.rgb[at + 1], frame.rgb[at + 2])
    }

    #[test]
    fn nothing_is_built_while_no_group_is_selected() {
        let mut scene = scene_of("g", Some(Box::new(Halves { panic: false })), 100);
        let mut runner = SceneRunner::new();
        let start = Instant::now();
        for i in 0..90 {
            // A frame every 100 ms of fake time: far past the rate limit, so only the
            // selection can be what holds the picture back.
            let output = frame(&mut scene, &mut runner, &params(None, start + Duration::from_millis(100 * i)));
            assert!(output.group_frame.is_none(), "frame {i} built a picture nobody asked for");
        }
        assert_eq!(runner.group_frames_built(), 0, "no picture was ever built");
    }

    #[test]
    fn the_picture_is_the_groups_own_80_by_50_canvas() {
        let mut scene = scene_of("g", Some(Box::new(Halves { panic: false })), 100);
        let mut runner = SceneRunner::new();
        let output = frame(&mut scene, &mut runner, &params(tap(0, 1), Instant::now()));
        let picture = output.group_frame.expect("a picture");
        assert_eq!((picture.width, picture.height), (80, 50));
        assert_eq!(picture.rgb.len(), 80 * 50 * 3, "12,000 bytes");
        assert_eq!(pixel(&picture, 0, 0), RED);
        assert_eq!(pixel(&picture, 39, 49), RED);
        assert_eq!(pixel(&picture, 40, 0), BLUE);
        assert_eq!(pixel(&picture, 79, 49), BLUE);
        assert_eq!((picture.generation, picture.serial), (1, 1));
        assert_eq!(runner.group_frames_built(), 1);
    }

    #[test]
    fn the_groups_brightness_is_applied_and_matches_the_lights() {
        let mut scene = scene_of("g", Some(Box::new(Halves { panic: false })), 50);
        let mut runner = SceneRunner::new();
        let output = frame(&mut scene, &mut runner, &params(tap(0, 1), Instant::now()));
        let picture = output.group_frame.expect("a picture");
        let leds = runner.take_frame(&DeviceId("d1".into()), 4).expect("the device frame");
        // The device frame is 4 LEDs across the 80-pixel canvas: the first reads red pixels, the
        // last blue ones. The picture is what they were handed, to the bit.
        assert_eq!(leds[0], pixel(&picture, 0, 0), "the first LED and the picture's first pixel");
        assert_eq!(leds[3], pixel(&picture, 79, 0), "the last LED and the picture's last pixel");
        assert_eq!(pixel(&picture, 0, 0), Rgb8::new(128, 0, 0));
        assert_eq!(pixel(&picture, 79, 0), Rgb8::new(0, 0, 128));
    }

    #[test]
    fn an_off_group_sends_black_not_its_last_pixels() {
        let mut scene = scene_of("g", Some(Box::new(Halves { panic: false })), 100);
        let mut runner = SceneRunner::new();
        let now = Instant::now();
        let output = frame(&mut scene, &mut runner, &params(tap(0, 1), now));
        assert_eq!(pixel(&output.group_frame.expect("lit"), 0, 0), RED);
        // The group goes dark with its effect generation unchanged, so the runner does not clear
        // the canvas: it keeps the last pixels, the picture must not.
        scene.groups[0].effect = None;
        let output = frame(&mut scene, &mut runner, &params(tap(0, 1), now + Duration::from_secs(1)));
        let picture = output.group_frame.expect("black, not nothing");
        assert_eq!(picture.rgb.len(), 80 * 50 * 3);
        assert!(picture.rgb.iter().all(|b| *b == 0), "an Off group is black");
        assert!(
            runner.groups[0].canvas.pixels.iter().any(|p| *p != [0.0; 3]),
            "the canvas still holds the last pixels (why black must be sent)"
        );
    }

    #[test]
    fn a_failed_group_sends_black() {
        let mut scene = scene_of("g", Some(Box::new(Halves { panic: true })), 100);
        let mut runner = SceneRunner::new();
        let now = Instant::now();
        let output = frame(&mut scene, &mut runner, &params(tap(0, 1), now));
        let picture = output.group_frame.expect("black, not nothing");
        assert!(picture.rgb.iter().all(|b| *b == 0), "the panicking frame is black");
        let output = frame(&mut scene, &mut runner, &params(tap(0, 1), now + Duration::from_secs(1)));
        assert!(output.group_frame.expect("still black").rgb.iter().all(|b| *b == 0));
    }

    #[test]
    fn a_pattern_group_sends_no_picture() {
        use canvas_proto::pattern::{BuiltOn, Frame as PatternFrame, Motion, Pattern};
        struct Dots(Pattern);
        impl Effect for Dots {
            fn schema(&self) -> PropertySchema {
                PropertySchema {
                    id: "pattern:Test".into(),
                    name: "Test".into(),
                    description: String::new(),
                    needs: InputNeeds::default(),
                    properties: vec![],
                    presets: vec![],
                    thumbnail: None,
                }
            }
            fn init(&mut self, _props: &Props) {}
            fn update(&mut self, _dt: f32, _canvas: &mut Canvas, _inputs: &Inputs) {}
            fn as_pattern(&self) -> Option<&Pattern> {
                Some(&self.0)
            }
        }
        let pattern = Pattern {
            rev: 0,
            id: "pattern:Test".into(),
            built_on: BuiltOn { led_count: 4, arrangement: Arrangement::Strip, grid: None , extra: Default::default() },
            frames: vec![PatternFrame { colors: vec![RED; 4], hold: 0, transition: None, extra: Default::default() }],
            motion: Motion::none(),
            playback: None,
            extra: Default::default(),
        };
        let mut scene = scene_of("g", Some(Box::new(Dots(pattern))), 100);
        let mut runner = SceneRunner::new();
        let output = frame(&mut scene, &mut runner, &params(tap(0, 1), Instant::now()));
        assert!(output.group_frame.is_none());
        assert_eq!(runner.group_frames_built(), 0);
    }

    #[test]
    fn a_group_the_scene_does_not_hold_sends_nothing() {
        let mut scene = scene_of("g", Some(Box::new(Halves { panic: false })), 100);
        let mut runner = SceneRunner::new();
        let output = frame(&mut scene, &mut runner, &params(tap(7, 1), Instant::now()));
        assert!(output.group_frame.is_none(), "an index past the end is not a panic and not a picture");
        assert_eq!(runner.group_frames_built(), 0);
    }

    #[test]
    fn pictures_are_rate_limited_and_a_new_selection_is_not_kept_waiting() {
        let mut scene = scene_of("g", Some(Box::new(Halves { panic: false })), 100);
        let mut runner = SceneRunner::new();
        let t0 = Instant::now();
        assert!(frame(&mut scene, &mut runner, &params(tap(0, 1), t0)).group_frame.is_some());
        // 10 ms later: inside the 1/15 s interval.
        let soon = t0 + Duration::from_millis(10);
        assert!(frame(&mut scene, &mut runner, &params(tap(0, 1), soon)).group_frame.is_none());
        // A takeover (a new serial) is answered at once.
        assert!(frame(&mut scene, &mut runner, &params(tap(0, 2), soon)).group_frame.is_some());
        // Past the interval the same selection gets its next picture.
        let later = t0 + Duration::from_millis(100);
        assert!(frame(&mut scene, &mut runner, &params(tap(0, 2), later)).group_frame.is_some());
        assert_eq!(runner.group_frames_built(), 3);
    }

    #[test]
    fn a_rebuilt_scene_stamps_its_own_generation_on_the_picture() {
        let mut scene = scene_of("g", Some(Box::new(Halves { panic: false })), 100);
        let mut runner = SceneRunner::new();
        let t0 = Instant::now();
        let first = frame(&mut scene, &mut runner, &params(tap(0, 1), t0)).group_frame.expect("a picture");
        assert_eq!(first.generation, 1);
        // The engine replaced the scene: a new generation, and the picture says so, so the
        // engine can drop a picture that was built for the scene that is gone.
        let mut scene = scene_of("g", Some(Box::new(Halves { panic: false })), 100);
        scene.generation = 2;
        let second = frame(&mut scene, &mut runner, &params(tap(0, 1), t0 + Duration::from_secs(1)))
            .group_frame
            .expect("a picture");
        assert_eq!(second.generation, 2);
    }

    #[test]
    fn a_late_picture_is_never_followed_by_a_burst() {
        let interval = PreviewPace::interval();
        for late_ms in 0..200u64 {
            let mut pace = PreviewPace::default();
            let t0 = Instant::now();
            pace.mark(t0);
            let late = t0 + interval + Duration::from_millis(late_ms);
            assert!(pace.due(late));
            pace.mark(late);
            let next = (0..200u64).find(|ms| pace.due(late + Duration::from_millis(*ms)));
            assert!(next.is_some_and(|ms| ms >= 25), "{late_ms} ms late: the next picture came after {next:?} ms");
        }
    }

    #[test]
    fn preview_limiter_holds_15_fps_at_15_30_and_60_hz_with_jitter() {
        let seconds = 5u64;
        let expected = seconds * u64::from(LIGHT_PREVIEW_MAX_FPS);
        let jitters_ms: [i64; 8] = [0, -4, 3, -5, 4, -2, 5, -3];

        for source_fps in [15u64, 30, 60] {
            for with_jitter in [false, true] {
                let mut pace = PreviewPace::default();
                let mut last_serial = None;
                let t0 = Instant::now();
                let ticks = seconds * source_fps;
                let mut sent_after_start = 0u64;

                // Prime frame at t=0.
                assert!(tap_due(&mut pace, &mut last_serial, 1, t0));
                pace.mark(t0);

                for tick in 1..=ticks {
                    let base_ns = tick * 1_000_000_000 / source_fps;
                    let jitter_ns = if with_jitter {
                        jitters_ms[(tick as usize) % jitters_ms.len()] * 1_000_000
                    } else {
                        0
                    };
                    let offset_ns = (base_ns as i128 + jitter_ns as i128).max(0) as u64;
                    let now = t0 + Duration::from_nanos(offset_ns);
                    if tap_due(&mut pace, &mut last_serial, 1, now) {
                        pace.mark(now);
                        sent_after_start += 1;
                    }
                }
                assert!(
                    sent_after_start <= expected,
                    "source_fps={source_fps} jitter={with_jitter}: sent {sent_after_start} in {seconds}s, above cap {expected}"
                );
                assert_eq!(
                    sent_after_start, expected,
                    "source_fps={source_fps} jitter={with_jitter}: sent {sent_after_start} in {seconds}s, expected {expected} (15 fps)"
                );

                // After a 2-second pause, only one frame is emitted (no burst catch-up).
                let after_pause = t0 + Duration::from_secs(seconds + 2);
                assert!(tap_due(&mut pace, &mut last_serial, 1, after_pause));
                pace.mark(after_pause);
                assert!(!tap_due(
                    &mut pace,
                    &mut last_serial,
                    1,
                    after_pause + Duration::from_millis(16),
                ));
            }
        }
    }
}
