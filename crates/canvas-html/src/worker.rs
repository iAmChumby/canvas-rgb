//! Every effect runs on a thread of its own (#1150).
//!
//! The deadline asks a script to stop only between the engine's own steps, so one long step can
//! go on far past it. The caller therefore never runs a script itself: it hands each call to the
//! effect's thread and waits for the existing limit, and then until the thread has used
//! [`MARGIN_MS`] of processor time (see [`late_for`]). When that is over it gives the thread up: the effect is off for good, its last picture stays, and the thread runs
//! at the lowest priority until the engine next asks whether to stop. A thread is never ended
//! by force.

use std::collections::{HashMap, HashSet};
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use canvas_proto::{Canvas, Effect, Inputs, PropertySchema, Props};

use crate::{HtmlError, Script, TILE_FRAME_BUDGET_MS};

/// The processor time past a call's deadline that the thread gets before the caller gives it up.
const MARGIN_MS: u64 = 3_000;
/// The step Windows counts a thread's time in, rounded up.
const TIME_STEP: Duration = Duration::from_millis(16);
/// How often a waiting caller looks at the deadline.
const LOOK_EVERY: Duration = Duration::from_millis(50);
/// The name of every effect's thread. A panic there is caught, so the daemon's panic hook asks
/// for it.
pub const EFFECT_THREAD_NAME: &str = "html-effect";
/// The most files with a given-up thread still running. At this number no other effect starts.
const MAX_STUCK: usize = 2;

/// Why an effect that was given up is off.
pub const GIVEN_UP_REASON: &str = "this effect stopped answering, so it was turned off. Change the file or import it again to retry";
/// The same for an effect that ships with the app, which nobody can change or import.
pub const SHIPPED_GIVEN_UP_REASON: &str = "this effect stopped answering, so it was turned off. Restart the app to retry";
/// Why no other effect starts while [`MAX_STUCK`] files are still stuck.
pub const STUCK_REASON: &str = "two other effects are still stuck, so no more of your effects start. Restart the app to clear them";

/// Each file's given-up threads that are still running, by hash. A thread that ends takes itself
/// off its file's number with no lock: it may be running at the lowest priority.
type Stuck = HashMap<u64, Arc<AtomicUsize>>;
static STUCK: Mutex<Option<Stuck>> = Mutex::new(None);
/// The files given up in this process, by hash.
static GIVEN_UP: Mutex<Option<HashSet<u64>>> = Mutex::new(None);
/// The files that start however many threads are stuck: the ones that ship with the app.
static TRUSTED: Mutex<Option<HashSet<u64>>> = Mutex::new(None);

fn hash(source: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::hash::DefaultHasher::new();
    source.hash(&mut hasher);
    hasher.finish()
}

fn set_of(set: &'static Mutex<Option<HashSet<u64>>>, change: impl FnOnce(&mut HashSet<u64>) -> bool) -> bool {
    change(set.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_default())
}

fn stuck<T>(change: impl FnOnce(&mut Stuck) -> T) -> T {
    change(STUCK.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_default())
}

/// How many files have a given-up thread still running: one file takes one place, however many
/// of its copies are stuck.
fn taken(stuck: &Stuck) -> usize {
    stuck.values().filter(|threads| threads.load(Ordering::SeqCst) > 0).count()
}

/// How many files still have a given-up thread running.
pub fn stuck_files() -> usize {
    stuck(|stuck| taken(stuck))
}

/// Whether this file was given up in this process.
pub fn given_up(source: &str) -> bool {
    set_of(&GIVEN_UP, |set| set.contains(&hash(source)))
}

/// The person asks for this file again, so it may start.
pub fn forget_given_up(source: &str) {
    set_of(&GIVEN_UP, |set| set.remove(&hash(source)));
}

/// Marks a file that ships with the app: it starts however many threads are stuck.
pub fn trust(source: &str) {
    set_of(&TRUSTED, |set| set.insert(hash(source)));
}

/// Why this file is off, in the words for where it came from.
fn given_up_reason(source: u64) -> &'static str {
    if set_of(&TRUSTED, |set| set.contains(&source)) { SHIPPED_GIVEN_UP_REASON } else { GIVEN_UP_REASON }
}

/// What the caller and the effect's thread share: the deadline of the call in progress, and
/// whether the caller has given the thread up. Atomics only, so neither side can block the other.
#[derive(Debug)]
pub(crate) struct Watch {
    /// The deadlines are counted from here.
    pub(crate) base: Instant,
    /// The deadline of the call in progress, in milliseconds since `base`; `u64::MAX` between calls.
    pub(crate) at_ms: AtomicU64,
    pub(crate) abandoned: AtomicBool,
}

impl Default for Watch {
    fn default() -> Self {
        Self { base: Instant::now(), at_ms: AtomicU64::new(u64::MAX), abandoned: AtomicBool::new(false) }
    }
}

impl Watch {
    pub(crate) fn elapsed_ms(&self) -> u64 {
        self.base.elapsed().as_millis() as u64
    }

    pub(crate) fn abandoned(&self) -> bool {
        self.abandoned.load(Ordering::Relaxed)
    }

    /// Whether the call in progress is past its deadline.
    fn late(&self) -> bool {
        self.elapsed_ms() >= self.at_ms.load(Ordering::Relaxed)
    }
}

/// What counts against a late call, after one more look at it that came `gap` after the last and
/// found the thread had `ran` that long on a processor in between.
///
/// A thread is given up for the time it used itself, not because the PC was busy or asleep. A
/// gap counts for at most two waits. A thread that got no time still counts a tenth of the gap,
/// so one that is blocked for good is given up too.
fn late_for(so_far: Duration, gap: Duration, ran: Duration, late: bool) -> Duration {
    if !late {
        return Duration::ZERO;
    }
    let gap = gap.min(LOOK_EVERY * 2);
    so_far + ran.min(gap + TIME_STEP).max(gap / 10)
}

/// The processor time a thread has used, where the system says.
#[cfg(windows)]
fn time_of(thread: std::os::windows::io::RawHandle) -> Option<Duration> {
    unsafe extern "system" {
        fn GetThreadTimes(thread: *mut std::ffi::c_void, created: *mut u64, exited: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
    }
    let (mut created, mut exited, mut kernel, mut user) = (0u64, 0u64, 0u64, 0u64);
    // SAFETY: the handle is a live thread's, and each pointer is to a writable FILETIME's 8 bytes.
    let read = unsafe { GetThreadTimes(thread.cast(), &mut created, &mut exited, &mut kernel, &mut user) };
    // FILETIMEs count in 100 ns.
    (read != 0).then(|| Duration::from_nanos((kernel + user).saturating_mul(100)))
}

/// The processor time the calling thread has used; `None` where only the clock can say.
#[cfg(windows)]
pub(crate) fn own_time() -> Option<Duration> {
    unsafe extern "system" {
        fn GetCurrentThread() -> *mut std::ffi::c_void;
    }
    // SAFETY: returns a constant for the calling thread; nothing to close.
    time_of(unsafe { GetCurrentThread() }.cast())
}

#[cfg(not(windows))]
pub(crate) fn own_time() -> Option<Duration> {
    None
}

#[cfg(windows)]
fn thread_time(handle: &JoinHandle<()>) -> Option<Duration> {
    use std::os::windows::io::AsRawHandle;
    time_of(handle.as_raw_handle())
}

#[cfg(not(windows))]
fn thread_time(_: &JoinHandle<()>) -> Option<Duration> {
    None
}

const RUNNING: u8 = 0;
const ABANDONED: u8 = 1;
const EXITED: u8 = 2;

/// Takes a given-up thread off the count when it ends.
struct OnExit(Arc<AtomicU8>, Arc<AtomicUsize>);

impl Drop for OnExit {
    fn drop(&mut self) {
        if self.0.swap(EXITED, Ordering::SeqCst) == ABANDONED {
            self.1.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

type Job = Box<dyn FnOnce(&mut Script) + Send>;

/// What a load tells the caller.
struct Loaded {
    schema: PropertySchema,
    warnings: Vec<String>,
    warning_lines: Vec<u32>,
    size: (u32, u32),
    canvas_id: String,
    values: Props,
}

/// What may have changed in a call.
struct Seen {
    /// The whole list, when it has grown.
    errors: Option<Vec<String>>,
    failure: Option<String>,
    timed_out: bool,
}

/// The caller's end of the thread.
struct Thread {
    jobs: Option<Sender<Job>>,
    handle: Option<JoinHandle<()>>,
    watch: Arc<Watch>,
    state: Arc<AtomicU8>,
    /// Its file's number in [`STUCK`].
    stuck: Arc<AtomicUsize>,
}

impl Thread {
    /// Waits for an answer until the deadline is well past. `None` means the thread is given up.
    fn wait<T>(&mut self, answer: &Receiver<T>, source: u64) -> Option<T> {
        let (mut late, mut looked) = (Duration::ZERO, Instant::now());
        let mut used = self.handle.as_ref().and_then(thread_time);
        loop {
            match answer.recv_timeout(LOOK_EVERY) {
                Ok(answer) => return Some(answer),
                Err(RecvTimeoutError::Timeout) => {
                    let now = Instant::now();
                    let gap = now.saturating_duration_since(looked);
                    let using = self.handle.as_ref().and_then(thread_time);
                    // With no processor time to read, the clock stands in for it.
                    let ran = using.zip(used).map_or(gap, |(using, used)| using.saturating_sub(used));
                    late = late_for(late, gap, ran, self.watch.late());
                    (looked, used) = (now, using);
                    if late < Duration::from_millis(MARGIN_MS) {
                        continue;
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {}
            }
            self.abandon(source);
            return None;
        }
    }

    fn abandon(&mut self, source: u64) {
        set_of(&GIVEN_UP, |set| set.insert(source));
        // Counted before the thread can see that it was given up and take itself off.
        self.stuck.fetch_add(1, Ordering::SeqCst);
        if self.state.swap(ABANDONED, Ordering::SeqCst) == EXITED {
            self.stuck.fetch_sub(1, Ordering::SeqCst);
        }
        self.watch.abandoned.store(true, Ordering::Relaxed);
        self.jobs = None;
        if let Some(handle) = self.handle.take() {
            lower_priority(&handle);
        }
    }
}

impl Drop for Thread {
    fn drop(&mut self) {
        self.jobs = None;
        if let Some(handle) = self.handle.take() {
            // The thread is idle: it drops the effect and ends.
            let _ = handle.join();
        }
    }
}

#[cfg(windows)]
fn lower_priority(handle: &JoinHandle<()>) {
    use std::os::windows::io::AsRawHandle;
    const THREAD_PRIORITY_IDLE: i32 = -15;
    unsafe extern "system" {
        fn SetThreadPriority(thread: *mut std::ffi::c_void, priority: i32) -> i32;
    }
    // SAFETY: the handle is this live `JoinHandle`'s thread.
    unsafe { SetThreadPriority(handle.as_raw_handle().cast(), THREAD_PRIORITY_IDLE) };
}

#[cfg(not(windows))]
fn lower_priority(_: &JoinHandle<()>) {}

/// One HTML effect instance: its own thread, JS context and 2D canvas.
pub struct HtmlEffect {
    thread: Thread,
    /// The hash of the file.
    source: u64,
    loaded: Loaded,
    errors: Vec<String>,
    failure: Option<String>,
    timed_out: bool,
    give_up_at: Option<Instant>,
    /// The picture the next frame is drawn into; swapped with the engine's canvas.
    spare: Vec<[f32; 3]>,
    /// Set when the effect was given up: its script is never called again.
    off: bool,
}

impl HtmlEffect {
    /// `id` becomes `schema.id`; name/description/properties come from the file's
    /// `<title>` and `<meta>` tags. `default_overrides` replace the file's declared
    /// defaults for the keys given (keys are the file's `property` names, e.g. `speed`).
    pub fn from_source(id: &str, html: &str, default_overrides: &Props) -> Result<Self, HtmlError> {
        Self::from_source_seeded(id, html, default_overrides, crate::entropy_seed())
    }

    /// The same as [`HtmlEffect::from_source`], with the random seed given. Two instances
    /// built with the same seed draw the same random sequence, so their pictures match.
    pub fn from_source_seeded(
        id: &str,
        html: &str,
        default_overrides: &Props,
        seed: u32,
    ) -> Result<Self, HtmlError> {
        Self::start(id, html, default_overrides, seed, crate::LOAD_BUDGET_MS)
    }

    /// The same as [`HtmlEffect::from_source`], with the time the top-level scripts may take
    /// given in milliseconds instead of [`crate::LOAD_BUDGET_MS`].
    ///
    /// An import runs one load at a longer budget when the normal one ran out of time: a
    /// machine that is busy with a game or a build can push an ordinary effect past two
    /// seconds, and a script that really never returns needs the longer budget to be told
    /// apart from it (#75). Every other load — the rescan, the lights, a tile — keeps the
    /// normal budget.
    pub fn from_source_with_load_budget(
        id: &str,
        html: &str,
        default_overrides: &Props,
        load_budget_ms: u64,
    ) -> Result<Self, HtmlError> {
        Self::start(id, html, default_overrides, crate::entropy_seed(), load_budget_ms)
    }

    fn start(
        id: &str,
        html: &str,
        default_overrides: &Props,
        seed: u32,
        load_budget_ms: u64,
    ) -> Result<Self, HtmlError> {
        let source = hash(html);
        if given_up(html) {
            return Err(HtmlError::GivenUp(given_up_reason(source)));
        }
        if stuck_files() >= MAX_STUCK && !set_of(&TRUSTED, |set| set.contains(&source)) {
            return Err(HtmlError::Stuck);
        }
        let watch = Arc::new(Watch::default());
        let state = Arc::new(AtomicU8::new(RUNNING));
        let place = stuck(|stuck| stuck.entry(source).or_default().clone());
        let (jobs, inbox) = std::sync::mpsc::channel::<Job>();
        let (answer, loaded) = sync_channel(1);
        let (id, html, overrides) = (id.to_string(), html.to_string(), default_overrides.clone());
        let (shared, exit) = (watch.clone(), OnExit(state.clone(), place.clone()));
        // The caller's log subscriber is the thread's too.
        let log = tracing::dispatcher::get_default(Clone::clone);
        let handle = std::thread::Builder::new()
            .name(EFFECT_THREAD_NAME.to_string())
            .stack_size(4 * 1024 * 1024)
            .spawn(move || {
                // Declared first, so it runs after the effect is dropped.
                let _exit = exit;
                tracing::dispatcher::with_default(&log, || {
                    let built = catch_unwind(AssertUnwindSafe(|| {
                        Script::build(&id, &html, &overrides, seed, load_budget_ms, shared)
                    }));
                    let mut script = match built {
                        Ok(Ok(script)) => script,
                        Ok(Err(e)) => return drop(answer.send(Ok(Err(e)))),
                        Err(panic) => return drop(answer.send(Err(panic))),
                    };
                    let told = Loaded {
                        schema: script.schema(),
                        warnings: script.warnings.clone(),
                        warning_lines: script.warning_lines.clone(),
                        size: (script.width, script.height),
                        canvas_id: script.canvas_id.clone(),
                        values: script.values.clone(),
                    };
                    let seen = Seen::of(&script, 0);
                    if answer.send(Ok(Ok((told, seen)))).is_err() {
                        return;
                    }
                    for job in inbox {
                        job(&mut script);
                    }
                });
            })
            .map_err(|e| HtmlError::Script(format!("the effect could not start: {e}")))?;
        let mut thread = Thread { jobs: Some(jobs), handle: Some(handle), watch, state, stuck: place };
        let (loaded, seen) = match thread.wait(&loaded, source) {
            Some(Ok(built)) => built?,
            Some(Err(panic)) => resume_unwind(panic),
            None => return Err(HtmlError::GivenUp(given_up_reason(source))),
        };
        let mut effect = Self {
            thread,
            source,
            loaded,
            errors: Vec::new(),
            failure: None,
            timed_out: false,
            give_up_at: None,
            spare: Vec::new(),
            off: false,
        };
        effect.take(seen);
        Ok(effect)
    }

    fn take(&mut self, seen: Seen) {
        if let Some(errors) = seen.errors {
            self.errors = errors;
        }
        self.failure = seen.failure;
        self.timed_out = seen.timed_out;
    }

    /// Runs `job` on the effect's thread and waits for it. `None` when the effect is off.
    fn call<T: Send + 'static>(&mut self, job: impl FnOnce(&mut Script) -> T + Send + 'static) -> Option<T> {
        if self.off {
            return None;
        }
        // Another instance of the same file was given up: this one is off too.
        if set_of(&GIVEN_UP, |set| set.contains(&self.source)) {
            self.turn_off();
            return None;
        }
        let (answer, done) = sync_channel(1);
        let known = self.errors.len();
        let job: Job = Box::new(move |script| {
            let out = catch_unwind(AssertUnwindSafe(|| job(script)));
            let _ = answer.send((out, Seen::of(script, known)));
        });
        // A thread that is gone drops the job, and the answer's end with it.
        if let Some(jobs) = &self.thread.jobs {
            let _ = jobs.send(job);
        }
        match self.thread.wait(&done, self.source) {
            Some((out, seen)) => {
                self.take(seen);
                Some(out.unwrap_or_else(|panic| resume_unwind(panic)))
            }
            None => {
                self.turn_off();
                None
            }
        }
    }

    fn turn_off(&mut self) {
        self.off = true;
        let reason = given_up_reason(self.source);
        let message = HtmlError::GivenUp(reason).to_string();
        tracing::warn!("[effect {}] {message}", self.loaded.schema.id);
        self.errors.push(message);
        self.failure = Some(reason.to_string());
        // Not a busy PC: a tile of this effect is not tried again.
        self.timed_out = false;
    }

    /// Puts the instance in tile mode: no frame is dropped for being slow.
    ///
    /// On the lights a frame that overruns [`crate::FRAME_BUDGET_MS`] is dropped and the last
    /// good one stays, so the render loop keeps its rate. A library tile has no rate to keep and
    /// has to be the same picture on every machine, so a tile frame runs to its end and is
    /// held to [`TILE_FRAME_BUDGET_MS`] only. A frame that fails for any reason is still
    /// reported by [`HtmlEffect::errors`], and the tile render turns that into a failure.
    pub fn tile_mode(mut self) -> Self {
        self.call(|script| script.frame_budget_ms = TILE_FRAME_BUDGET_MS);
        self
    }

    /// When the tile render this instance is drawing must be over. `None` on the lights.
    pub fn set_give_up_at(&mut self, at: Option<Instant>) {
        self.give_up_at = at;
    }

    /// Whether a frame was stopped for running past its deadline. That says how busy the
    /// machine was, not what the script does.
    pub fn timed_out(&self) -> bool {
        self.timed_out
    }

    /// The canvas' logical size.
    pub fn size(&self) -> (u32, u32) {
        self.loaded.size
    }

    /// The canvas element's id.
    pub fn canvas_id(&self) -> &str {
        &self.loaded.canvas_id
    }

    /// The distinct errors this instance has reported so far. Empty means no script error
    /// has occurred since the instance was created.
    pub fn errors(&self) -> &[String] {
        &self.errors
    }

    /// The property values the effect is running with, after they were held to their ranges.
    pub fn values(&self) -> &Props {
        &self.loaded.values
    }

    /// What the loader ignored while the effect still loaded: a `<meta thumbnail>` tag that
    /// did not parse. The effect runs as if the tag were not there.
    pub fn warnings(&self) -> &[String] {
        &self.loaded.warnings
    }

    /// The file line of each entry of [`HtmlEffect::warnings`].
    pub fn warning_lines(&self) -> &[u32] {
        &self.loaded.warning_lines
    }
}

impl Seen {
    fn of(script: &Script, known: usize) -> Self {
        let errors = script.errors();
        Self {
            errors: (errors.len() != known).then(|| errors.to_vec()),
            failure: script.failure(),
            timed_out: script.timed_out,
        }
    }
}

impl Effect for HtmlEffect {
    fn schema(&self) -> PropertySchema {
        self.loaded.schema.clone()
    }

    fn init(&mut self, props: &Props) {
        let props = props.clone();
        if let Some(values) = self.call(move |script| {
            script.init(&props);
            script.values.clone()
        }) {
            self.loaded.values = values;
        }
    }

    fn update(&mut self, dt: f32, canvas: &mut Canvas, inputs: &Inputs) {
        let mut pixels = std::mem::take(&mut self.spare);
        pixels.resize(canvas.pixels.len(), [0.0; 3]);
        let mut target = Canvas { width: canvas.width, height: canvas.height, pixels };
        let (inputs, give_up_at) = (inputs.clone(), self.give_up_at);
        let drawn = self.call(move |script| {
            script.give_up_at = give_up_at;
            script.drawn = false;
            script.update(dt, &mut target, &inputs);
            (script.drawn, target)
        });
        // An effect that is off keeps the last picture: the canvas is left as it is.
        if let Some((drawn, mut target)) = drawn {
            if drawn {
                std::mem::swap(&mut canvas.pixels, &mut target.pixels);
            }
            self.spare = target.pixels;
        }
    }

    fn failure(&self) -> Option<String> {
        self.failure.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many looks, each `gap` after the last with `ran` of processor time in it, until the
    /// thread is given up.
    fn looks(gap: Duration, ran: Duration) -> u32 {
        let (mut late, mut looks) = (Duration::ZERO, 0);
        while late < Duration::from_millis(MARGIN_MS) {
            late = late_for(late, gap, ran, true);
            looks += 1;
        }
        looks
    }

    const MS: Duration = Duration::from_millis(1);

    /// A PC that sleeps in the middle of a frame wakes hours past the deadline, with no time run.
    #[test]
    fn a_sleep_in_the_middle_of_a_frame_does_not_turn_an_effect_off() {
        let woke = late_for(Duration::ZERO, Duration::from_secs(8 * 3600), Duration::ZERO, true);
        assert_eq!(woke, 10 * MS);
        assert_eq!(late_for(woke, LOOK_EVERY, LOOK_EVERY, false), Duration::ZERO, "the next call starts afresh");
    }

    /// A thread that spins is given up after the margin of its own time.
    #[test]
    fn a_thread_that_spins_is_given_up_after_the_margin() {
        assert_eq!(looks(50 * MS, 50 * MS), 60);
    }

    /// A blocked or wholly starved thread gets no time: a tenth of each look counts, so it is
    /// given up after ten margins.
    #[test]
    fn a_thread_that_gets_no_time_is_given_up_after_ten_margins() {
        assert_eq!(looks(50 * MS, Duration::ZERO), 600);
    }

    /// A busy PC: the thread gets half of the time, so it gets twice as long.
    #[test]
    fn a_half_starved_thread_gets_twice_as_long() {
        assert_eq!(looks(50 * MS, 25 * MS), 120);
    }

    /// Windows counts a thread's time in steps of about 16 ms, so a look may hold one step more
    /// than its gap, and no more.
    #[test]
    fn a_look_counts_the_time_the_thread_ran_and_at_most_one_step_more() {
        assert_eq!(late_for(Duration::ZERO, 50 * MS, 62 * MS, true), 62 * MS);
        assert_eq!(late_for(Duration::ZERO, 50 * MS, 9000 * MS, true), 66 * MS);
        assert_eq!(late_for(Duration::ZERO, 9000 * MS, 9000 * MS, true), 116 * MS);
    }

    /// The time read is this thread's and in the right unit: it moves while the thread works, and
    /// is never ahead of the clock by more than a step.
    #[cfg(windows)]
    #[test]
    fn the_time_read_is_the_threads_own() {
        let (started, before) = (Instant::now(), own_time().expect("read"));
        let mut used = Duration::ZERO;
        while used < 100 * MS {
            std::hint::black_box((0..10_000u64).sum::<u64>());
            used = own_time().expect("read") - before;
        }
        assert!(started.elapsed() + 2 * TIME_STEP >= used, "{used:?} in {:?}", started.elapsed());
    }
}
