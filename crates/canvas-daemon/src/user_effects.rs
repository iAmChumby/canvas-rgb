//! User HTML effects: every `*.html` file in `%APPDATA%\canvas-rgb\effects\` is an effect
//! with the id `html:<file stem>`.
//!
//! Each file is parsed once to read its schema. The source text is kept, so activation
//! builds a fresh instance from it. The folder is rescanned on a fixed interval; only
//! files whose size, modified time or content changed are parsed again. The content hash in
//! the stamp catches a same-length edit that lands inside one tick of the file system's clock
//! (issue #75). A file that fails to parse is logged with its error and left out of the list
//! until it changes.
//!
//! A file whose *load* ran out of time is another case: it says how busy the machine was,
//! not what the file is, so it is parsed again after a wait (30 s, then twice as long each
//! time, up to [`crate::thumbnail::TIMEOUT_RETRY_AFTER`]) instead of being left out for
//! good. The failure stays in the report while the file waits, so the editor still says
//! what went wrong.
//!
//! This module also holds the rules an imported file name must follow
//! ([`check_file_name`]) and the atomic write that puts a file in the folder
//! ([`write_atomic`]).

use canvas_proto::props::{Props, PropertySchema};
use canvas_proto::traits::Effect;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};
use std::time::{Duration, SystemTime};

/// The id prefix every user HTML effect carries.
pub const USER_EFFECT_PREFIX: &str = "html:";

/// A short, stable hash of an effect's source: the preview's `source_hash` and the id of a
/// draft (`draft:` + the hash, see [`crate::draft`]) both come from it.
///
/// FNV-1a over the bytes: the same text hashes the same in this process and in the next, so a
/// stale label the editor kept survives a daemon restart, and two drafts of the same file share
/// one id.
pub fn source_hash(source: &str) -> String {
    format!("{:016x}", fnv1a(source.as_bytes()))
}

/// FNV-1a over raw bytes: the change-detection stamp hashes a file's bytes, so a same-length
/// edit inside one tick of the file system's clock is still seen (issue #75).
pub(crate) fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The largest effect file the daemon reads from the effects folder: 8 MiB.
///
/// [`canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES`] is the import's own limit and stays 1 MiB:
/// only a file imported through the API is held to it. A file placed in the folder by hand, or
/// edited in place past 1 MiB, is not an import, and refusing it at 1 MiB would take away an
/// effect that plays today. The read cap is the daemon's cap for a file it holds whole
/// ([`crate::paths::MAX_CONFIG_BYTES`]): 8 MiB is nearly 600 times the largest effect that ships
/// (the 14 KiB `wet-smear.html`), so every real effect still plays while a file grown to a
/// gigabyte is refused before its bytes reach memory (#656).
pub const EFFECT_READ_MAX_BYTES: u64 = crate::paths::MAX_CONFIG_BYTES;

/// Why an effect file could not be read.
#[derive(Debug)]
pub enum EffectReadError {
    /// The file's length is over the cap. Its bytes were never read.
    TooLarge { length: u64, limit: u64 },
    /// The file could not be read.
    Io(std::io::Error),
}

impl std::fmt::Display for EffectReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge { length, limit } => {
                // A file that grew between the check and the read can be one byte over the
                // cap, whose words round to the cap's own. Say the exact bytes then, so the
                // sentence cannot read "8 MiB; the limit is 8 MiB".
                let shown = size_words(*length);
                let limit_words = size_words(*limit);
                if shown == limit_words {
                    write!(f, "this effect file is {length} bytes; the limit is {limit_words}")
                } else {
                    write!(f, "this effect file is {shown}; the limit is {limit_words}")
                }
            }
            Self::Io(e) => write!(f, "could not read the file: {e}"),
        }
    }
}

impl std::error::Error for EffectReadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::TooLarge { .. } => None,
        }
    }
}

/// A byte count in the words the editor shows: `512 bytes`, `1.5 KiB`, `8 MiB`, `1.0 GiB`.
fn size_words(bytes: u64) -> String {
    const KIB: u64 = 1024;
    const MIB: u64 = 1024 * KIB;
    const GIB: u64 = 1024 * MIB;
    let (value, unit, keep_decimal) = if bytes >= GIB {
        (bytes as f64 / GIB as f64, "GiB", true)
    } else if bytes >= MIB {
        (bytes as f64 / MIB as f64, "MiB", false)
    } else if bytes >= KIB {
        (bytes as f64 / KIB as f64, "KiB", false)
    } else {
        return format!("{bytes} bytes");
    };
    let mut text = format!("{value:.1}");
    if !keep_decimal {
        if let Some(whole) = text.strip_suffix(".0") {
            text = whole.to_string();
        }
    }
    format!("{text} {unit}")
}

/// Reads one effect file whole, after checking its length from its metadata.
///
/// This is the one read path for an effect file: the rescan's load, the listing's content
/// hash, the editor's source route and the CLI's check and import all go through it. The
/// length comes from the directory entry before the file is opened, so a file over
/// [`EFFECT_READ_MAX_BYTES`] is refused without its bytes ever reaching memory, and the read
/// stops one byte over the cap so a file that grows after the check is caught too. The same
/// approach as [`crate::paths::read_checked`] (#635), at the effect read cap rather than the
/// daemon's config cap.
pub fn read_effect_file(path: &Path) -> Result<Vec<u8>, EffectReadError> {
    read_effect_file_at_most(path, EFFECT_READ_MAX_BYTES)
}

/// Reads a file that is being installed as an effect, at the import's cap.
///
/// An import stays limited to [`canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES`] (1 MiB), so
/// the CLI refuses a file the daemon's import route would refuse, and with its own sentence.
pub fn read_effect_file_for_import(path: &Path) -> Result<Vec<u8>, EffectReadError> {
    read_effect_file_at_most(path, canvas_proto::consts::EFFECT_IMPORT_MAX_BYTES as u64)
}

/// [`read_effect_file`] and [`read_effect_file_for_import`] with the cap passed in.
fn read_effect_file_at_most(path: &Path, cap: u64) -> Result<Vec<u8>, EffectReadError> {
    use std::io::Read as _;
    let length = std::fs::metadata(path).map_err(EffectReadError::Io)?.len();
    if length > cap {
        return Err(EffectReadError::TooLarge { length, limit: cap });
    }
    let file = std::fs::File::open(path).map_err(EffectReadError::Io)?;
    let mut bytes = Vec::with_capacity(length as usize);
    file.take(cap + 1).read_to_end(&mut bytes).map_err(EffectReadError::Io)?;
    if bytes.len() as u64 > cap {
        return Err(EffectReadError::TooLarge { length: bytes.len() as u64, limit: cap });
    }
    Ok(bytes)
}

/// The runtime's position in a draft, from its own message: the `eval_script:<line>:<col>` (or
/// `eval_script:<line>`) a thrown script puts in its stack. `(None, None)` when it gave none.
///
/// QuickJS writes `at draw (eval_script:7:5)` for a callback and `at eval_script:4:5` for a
/// syntax error; the editor's gutter reads the numbers, never the text.
pub fn error_position(error: &str) -> (Option<u32>, Option<u32>) {
    let Some(at) = error.find("eval_script:") else {
        return (None, None);
    };
    let rest = &error[at + "eval_script:".len()..];
    let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    let Ok(line) = rest[..end].parse::<u32>() else {
        return (None, None);
    };
    let column = rest[end..].strip_prefix(':').and_then(|after| {
        let end = after.find(|c: char| !c.is_ascii_digit()).unwrap_or(after.len());
        after[..end].parse::<u32>().ok()
    });
    (Some(line), column)
}

/// The sentence a draft that failed to build gets in an API answer.
///
/// A load that ran out of time says how busy the machine was, not what the draft is, so it is
/// said in words a person can read instead of the runtime's `timeout: ` prefix. Any other
/// error is the runtime's own text, which names the script and, where it has one, the line.
pub fn load_error_sentence_for(subject: &str, error: &str) -> String {
    if error.starts_with("timeout: ") {
        format!(
            "the {subject} took too long to load and was stopped: {}",
            error.trim_start_matches("timeout: ")
        )
    } else {
        error.to_string()
    }
}

pub fn load_error_sentence(error: &str) -> String {
    load_error_sentence_for("draft", error)
}

/// How often the effects folder is rescanned.
pub const RESCAN_INTERVAL: Duration = Duration::from_secs(5);

/// The first wait after a load ran out of time: 30 s.
///
/// A load that ran out of time says the machine was busy, not that the effect is broken, so
/// the file is tried again soon. Each consecutive timeout waits twice as long, up to
/// [`crate::thumbnail::TIMEOUT_RETRY_AFTER`], so a script that is always too slow does not
/// cost a core on every rescan.
pub const FIRST_RETRY_AFTER: Duration = Duration::from_secs(30);

/// The wait after the `attempts`-th load timeout in a row: 30 s, 60 s, 120 s, and so on,
/// capped at `cap`.
fn back_off(attempts: u32, cap: Duration) -> Duration {
    // The shift is capped so a long run of timeouts cannot overflow the multiplication.
    let steps = attempts.saturating_sub(1).min(20);
    let seconds = FIRST_RETRY_AFTER.as_secs().saturating_mul(1u64 << steps);
    Duration::from_secs(seconds.min(cap.as_secs()))
}

/// The clock the retry back-off is measured against: a monotonic time since the effects
/// were loaded. The tests inject a clock they move by hand, so a back-off is tested
/// without waiting.
pub type Clock = Arc<dyn Fn() -> Duration + Send + Sync>;

/// The clock the daemon uses: the time since the effects were loaded. It never goes
/// backwards, so a back-off cannot be shortened by the clock being set.
fn monotonic_clock() -> Clock {
    let started = std::time::Instant::now();
    Arc::new(move || started.elapsed())
}

/// Turns an effect id and its HTML source into a runnable effect.
///
/// The daemon uses [`html_builder`]; the tests inject fakes.
pub type Builder = Arc<dyn Fn(&str, &str) -> Result<Box<dyn Effect>, String> + Send + Sync>;

/// The builder a library tile is rendered with. It says whether the load ran past its budget as
/// data on its error ([`crate::thumbnail::BuildError`]), set where the HTML runtime's
/// [`canvas_html::HtmlError`] is converted, so rewording the message cannot change the tile's
/// retry verdict (#58).
pub type TileBuilder =
    Arc<dyn Fn(&str, &str) -> Result<Box<dyn Effect>, crate::thumbnail::BuildError> + Send + Sync>;

/// A tile builder from one that reports text: the load question is read from the runtime's
/// `timeout: ` prefix. The daemon passes [`html_builder_seeded`], which carries it as data; this
/// keeps a caller that supplies one text builder (a test) working.
fn tile_builder_from_text(builder: Builder) -> TileBuilder {
    Arc::new(move |id: &str, source: &str| {
        builder(id, source).map_err(crate::thumbnail::BuildError::from_text)
    })
}

/// Builds a user effect's HTML with the runtime the daemon runs, without boxing it: the
/// editor's preview reads the concrete instance's schema, errors and warnings after the render.
///
/// [`html_builder`] is this, boxed; the two never build a file differently.
pub fn html_effect(id: &str, source: &str) -> Result<canvas_html::HtmlEffect, String> {
    canvas_html::HtmlEffect::from_source(id, source, &Props::new()).map_err(|e| e.to_string())
}

/// The builder that runs real SignalRGB-format HTML effects through `canvas-html`.
pub fn html_builder() -> Builder {
    Arc::new(|id: &str, source: &str| {
        boxed_html_effect(id, canvas_html::HtmlEffect::from_source(id, source, &Props::new()))
    })
}

/// The time an import's one longer load may take, in milliseconds.
///
/// [`canvas_html::LOAD_BUDGET_MS`] is the budget every load gets. Two seconds is a thousand
/// times what an ordinary effect's setup costs, so it exists to stop a script that never
/// returns, and it is also short enough that a machine busy with a game load or a build can
/// push a perfectly good effect past it — that is why a timed-out file is retried rather than
/// refused. An import is a person waiting for an answer, so a file the normal budget timed out
/// on gets one load at ten seconds, five times the normal budget, before the import decides;
/// that is still inside the editor's 60 s import deadline (`app/web/src/lib/api.ts`). Ten
/// seconds is long enough that a script still running at the end of it did not finish loading,
/// so saving it would only buy the same load again on every retry.
pub const IMPORT_LOAD_BUDGET_MS: u64 = 10_000;

/// The builder an import runs when the normal load ran out of time: the same load, held to
/// [`IMPORT_LOAD_BUDGET_MS`] instead of [`canvas_html::LOAD_BUDGET_MS`].
pub fn html_builder_with_import_load() -> Builder {
    Arc::new(|id: &str, source: &str| {
        boxed_html_effect(
            id,
            canvas_html::HtmlEffect::from_source_with_load_budget(
                id,
                source,
                &Props::new(),
                IMPORT_LOAD_BUDGET_MS,
            ),
        )
    })
}

/// Logs the parts of a file that were ignored, and boxes the effect for the library.
fn boxed_html_effect(
    id: &str,
    effect: Result<canvas_html::HtmlEffect, canvas_html::HtmlError>,
) -> Result<Box<dyn Effect>, String> {
    let effect = effect.map_err(|e| e.to_string())?;
    for warning in effect.warnings() {
        tracing::warn!(id, %warning, "a user effect loaded with a part of its file ignored");
    }
    Ok(Box::new(effect) as Box<dyn Effect>)
}

/// The builder that runs the same HTML effects for a library tile: a fixed seed, and no frame
/// dropped for being slow.
///
/// The lights get [`html_builder`], whose seed comes from the clock (every run of an effect
/// is a little different) and whose frames are dropped when they overrun the live deadline.
/// A tile is rendered again and again, on any machine and under any load, so it needs a seed
/// that does not move and frames that always finish. A frame that fails for any reason fails
/// the tile render ([`TileHtml`]), so a tile is never a quietly different picture.
pub fn html_builder_seeded(seed: u32) -> TileBuilder {
    Arc::new(move |id: &str, source: &str| {
        canvas_html::HtmlEffect::from_source_seeded(id, source, &Props::new(), seed)
            .map(|effect| {
                for warning in effect.warnings() {
                    tracing::warn!(id, %warning, "a user effect loaded with a part of its file ignored");
                }
                Box::new(TileHtml(effect.tile_mode())) as Box<dyn Effect>
            })
            .map_err(crate::thumbnail::BuildError::from)
    })
}

/// An HTML effect rendering a library tile. It runs as the lights would, except that a failed
/// frame ends the render: the tile path reads [`canvas_html::HtmlEffect::errors`] after every
/// step and stops with a [`crate::thumbnail::TileFailure`] when one appears.
///
/// `pub(crate)`: the class guard ([`crate::strip_read_guard`]) reaches it, because a wrapper
/// that holds another effect has to answer how a strip reads that effect (#407).
pub(crate) struct TileHtml(pub(crate) canvas_html::HtmlEffect);

impl TileHtml {
    fn fail_on_error(&self) {
        if let Some(error) = self.0.errors().first() {
            // `resume_unwind` does not run the panic hook, so a bad effect is not logged as a
            // daemon panic; the render catches the payload and reports it.
            // A frame stopped for running past its deadline is a timing outcome: the render is
            // given up for now and tried again later, not for good.
            std::panic::resume_unwind(Box::new(crate::thumbnail::TileFailure {
                reason: format!("the script failed while the tile was drawn: {error}"),
                load_dependent: self.0.timed_out(),
            }));
        }
    }
}

impl Effect for TileHtml {
    fn schema(&self) -> PropertySchema {
        self.0.schema()
    }

    fn init(&mut self, props: &Props) {
        self.0.init(props);
        self.fail_on_error();
    }

    fn update(&mut self, dt: f32, canvas: &mut canvas_proto::traits::Canvas, inputs: &canvas_proto::traits::Inputs) {
        // Every frame of this update is held to the time left in the render's budget.
        self.0.set_give_up_at(crate::thumbnail::give_up_at());
        self.0.update(dt, canvas, inputs);
        self.fail_on_error();
    }
}

/// The HTML effects that ship inside the daemon, as (file stem, source). Each one has the id
/// `html:<stem>`, exactly as if its file sat in the effects folder, but it needs no file: it
/// is in the library on a fresh install and survives the folder being emptied. A file in the
/// effects folder with the same id replaces the shipped one until it is deleted.
pub const STOCK_EFFECTS: &[(&str, &str)] = &[
    ("ink-drop", include_str!("../stock-effects/ink-drop.html")),
    ("wet-smear", include_str!("../stock-effects/wet-smear.html")),
    ("palette-knife", include_str!("../stock-effects/palette-knife.html")),
];

/// True when `stem` is the file name of a shipped effect, ignoring ASCII case.
pub fn is_stock_stem(stem: &str) -> bool {
    STOCK_EFFECTS.iter().any(|(shipped, _)| shipped.eq_ignore_ascii_case(stem))
}

/// Reduces an effect name or stem for comparing against ours: its letters and digits, lowercased.
/// Spaces of every kind, punctuation and characters that show as nothing do not count.
pub fn normalize_effect_name(name: &str) -> String {
    // The Hangul fillers are letters to Unicode and blank on the screen.
    name.chars()
        .filter(|c| c.is_alphanumeric() && !matches!(c, '\u{115f}' | '\u{1160}' | '\u{3164}' | '\u{ffa0}'))
        .flat_map(char::to_lowercase)
        .collect()
}

/// The id of the built-in or shipped effect whose id, file stem or shown name matches `text`
/// ignoring case, spaces, dashes and underscores.
pub fn our_effect_named(text: &str) -> Option<String> {
    static OURS: std::sync::OnceLock<Vec<(String, String)>> = std::sync::OnceLock::new();
    let needle = normalize_effect_name(text);
    if needle.is_empty() {
        return None;
    }
    let ours = OURS.get_or_init(|| {
        let mut names = Vec::new();
        for factory in canvas_effects::registry() {
            let schema = factory().schema();
            names.push((normalize_effect_name(&schema.id), schema.id.clone()));
            names.push((normalize_effect_name(&schema.name), schema.id));
        }
        for (stem, source) in STOCK_EFFECTS {
            let id = format!("{USER_EFFECT_PREFIX}{stem}");
            names.push((normalize_effect_name(stem), id.clone()));
            if let Some(title) = canvas_html::title(source) {
                names.push((normalize_effect_name(&title), id));
            }
        }
        names
    });
    ours.iter().find(|(name, _)| name == &needle).map(|(_, id)| id.clone())
}

/// The most effect files the folder is read for.
pub const MAX_EFFECT_FILES: usize = 500;

/// The longest name an import takes for an effect, in characters.
const MAX_EFFECT_NAME_CHARS: usize = 80;

/// The file name a typed effect name makes: `My Ink` is `my-ink.html`, as the editor names a
/// new effect.
pub fn file_name_for_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.chars().count() > MAX_EFFECT_NAME_CHARS {
        return Err(format!("the name is longer than {MAX_EFFECT_NAME_CHARS} characters"));
    }
    let lower = name.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    if words.is_empty() {
        return Err("the name needs at least one English letter or digit".to_string());
    }
    Ok(format!("{}.html", words.join("-")))
}

/// A file's identity for change detection: modified time, size and a hash of its content.
///
/// The hash is what catches a same-length edit that lands inside one tick of the file
/// system's clock, when the modified time and the size are both still the same (issue #75).
/// A file that cannot be read has a hash of zero; its modified time and size still decide.
type Stamp = (Option<SystemTime>, u64, u64);

#[derive(Clone)]
struct LoadedEffect {
    stamp: Stamp,
    schema: PropertySchema,
    source: Arc<str>,
}

#[derive(Clone)]
struct StockEffect {
    schema: PropertySchema,
    source: Arc<str>,
}

/// A file that did not parse.
struct Failure {
    /// The stamp the file failed at: a file that changes is parsed again at once.
    stamp: Stamp,
    /// The error, as the person using the app reads it.
    error: String,
    /// How many times in a row the load of this file ran out of time. Zero for a failure
    /// that does not depend on the load: those are not tried again.
    attempts: u32,
    /// When the file may be parsed again: `Some` when the failure came from the machine's
    /// load (the effect's script ran past its load budget), which says how busy the
    /// machine was and not what the effect is. `None` when the file fails the same way
    /// every time, and only a changed file is worth another try.
    retry_at: Option<Duration>,
}

impl Failure {
    /// True when the file may be parsed again: the failure came from the machine's load
    /// and the back-off has passed.
    fn may_retry(&self, now: Duration) -> bool {
        self.retry_at.is_some_and(|at| now >= at)
    }
}

/// A stock effect that did not build.
#[derive(Clone)]
struct StockFailure {
    /// The source it is built from, so it can be tried again.
    source: Arc<str>,
    /// How many times in a row its load ran out of time; see [`Failure::attempts`].
    attempts: u32,
    /// When it may be built again; see [`Failure::retry_at`].
    retry_at: Option<Duration>,
}

impl StockFailure {
    /// True when the effect may be built again; see [`Failure::may_retry`].
    fn may_retry(&self, now: Duration) -> bool {
        self.retry_at.is_some_and(|at| now >= at)
    }
}

/// A file that did not parse, and whether the load ran out of time.
struct ParseFailure {
    /// The error, as the person using the app reads it.
    error: String,
    /// True when the failure came from the machine's load: the effect's script ran past
    /// its load budget, so it says how busy the machine was and not what the effect is.
    /// The file is parsed again after a back-off.
    depends_on_load: bool,
}

impl ParseFailure {
    /// A failure of the file itself: it fails the same way every time.
    fn plain(error: String) -> Self {
        Self { error, depends_on_load: false }
    }

    /// A failure of the builder, told apart by what it says (see
    /// [`crate::thumbnail::build_error_depends_on_load`]).
    ///
    /// A load that ran out of time is written out in plain words: the runtime's own text
    /// starts with `timeout: `, which is not what a person needs to read, and the file is
    /// tried again, so the words say so.
    fn from_error(error: String) -> Self {
        if error == canvas_html::STUCK_REASON {
            Self { error, depends_on_load: true }
        } else if crate::thumbnail::build_error_depends_on_load(&error) {
            let detail = error.trim_start_matches("timeout: ");
            Self {
                error: format!(
                    "it took too long to load just now ({detail}); it will be tried again"
                ),
                depends_on_load: true,
            }
        } else {
            Self { error, depends_on_load: false }
        }
    }
}

/// The files given up during their load (#1150), in the daemon's folder: file name to
/// [`source_hash`]. Such a file is not loaded again until it changes or is imported again.
pub const GIVEN_UP_FILE: &str = "effects-given-up.json";
const GIVEN_UP_SCHEMA: u32 = 1;

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct GivenUpFile {
    schema_version: u32,
    files: BTreeMap<String, String>,
}

impl crate::storage::SchemaVersioned for GivenUpFile {
    fn schema_version(&self) -> u32 {
        self.schema_version
    }
}

#[derive(Default)]
struct GivenUp {
    /// Where the record is kept; `None` in memory only, also when the file could not be read,
    /// so that nothing is written over it.
    path: Option<PathBuf>,
    record: GivenUpFile,
}

impl GivenUp {
    /// Changes the record and writes it. A write that fails keeps the change in memory, so this
    /// run still skips the file; the next change writes the whole record again.
    fn change(&mut self, change: impl FnOnce(&mut BTreeMap<String, String>)) {
        change(&mut self.record.files);
        self.record.schema_version = GIVEN_UP_SCHEMA;
        let Some(path) = &self.path else { return };
        if let Err(error) = crate::storage::write_json(path, &self.record) {
            tracing::warn!(path = %path.display(), %error, "the list of effects that were turned off was not saved");
        }
    }
}

/// What an import's own load saw, before anything is written.
pub enum ImportCheck {
    /// The file loads: inside the normal budget, or inside the import's longer one.
    Loads,
    /// The normal load ran out of time and so did the import's longer one: the script did
    /// not finish loading within [`IMPORT_LOAD_BUDGET_MS`], so nothing is saved.
    NeverLoads(String),
    /// The file fails the same way every time, whatever the budget.
    Failed(String),
}

#[derive(Default)]
struct State {
    /// Files that parsed, by path.
    loaded: BTreeMap<PathBuf, LoadedEffect>,
    /// Files that failed to parse, by path, with the error and when they may be tried again.
    failed: BTreeMap<PathBuf, Failure>,
    /// The effects that ship inside the daemon, by id; see [`STOCK_EFFECTS`].
    stock: BTreeMap<String, StockEffect>,
    /// The stock effects that did not build, by id, with when they may be built again.
    stock_failed: BTreeMap<String, StockFailure>,
}

/// The user HTML effects found in the effects folder.
pub struct UserEffects {
    builder: Builder,
    /// The builder a library tile is rendered with: the same file, run with a fixed seed,
    /// so a tile is the same picture every time it is rendered.
    tile_builder: TileBuilder,
    /// The builder an import runs when its normal load ran out of time: the same file, held
    /// to [`IMPORT_LOAD_BUDGET_MS`], so a busy machine is told apart from a script that never
    /// ends before anything is written.
    import_builder: Builder,
    state: RwLock<State>,
    /// The files given up during their load.
    given_up: Mutex<GivenUp>,
    /// The longest a file whose load ran out of time waits before it is parsed again.
    max_retry_after: Duration,
    /// The clock that back-off is measured against.
    clock: Clock,
    /// Bumped whenever a rescan changes the set of user effects, so caches keyed on it
    /// (the thumbnails) know to drop their entries.
    generation: AtomicU64,
}

impl UserEffects {
    pub fn new(builder: Builder) -> Self {
        Self::with_stock(builder, &[])
    }

    /// Like [`UserEffects::new`], with effects that ship inside the daemon. A stock effect
    /// that does not build is logged and left out.
    ///
    /// The import's longer load is the same builder: a test that injects a builder models
    /// both budgets with it.
    pub fn with_stock(builder: Builder, stock: &[(&str, &str)]) -> Self {
        let tile_builder = tile_builder_from_text(builder.clone());
        Self::build(builder.clone(), tile_builder, builder, stock)
    }

    /// Like [`UserEffects::with_stock`], with a builder of its own for library tiles: the
    /// same file run with a fixed seed, so a tile is the same picture every time.
    pub fn with_stock_and_tiles(
        builder: Builder,
        tile_builder: TileBuilder,
        stock: &[(&str, &str)],
    ) -> Self {
        Self::build(builder.clone(), tile_builder, builder, stock)
    }

    /// Like [`UserEffects::with_stock_and_tiles`], with a builder of its own for an import's
    /// one longer load: the daemon gives it [`html_builder_with_import_load`]. A test that
    /// injects its own builders can say which budget a call is under.
    pub fn with_stock_tiles_and_import_load(
        builder: Builder,
        tile_builder: TileBuilder,
        import_builder: Builder,
        stock: &[(&str, &str)],
    ) -> Self {
        Self::build(builder, tile_builder, import_builder, stock)
    }

    /// Like [`UserEffects::with_stock`], with the longest wait a file whose load ran out of
    /// time waits before it is parsed again, and the clock that wait is measured against.
    ///
    /// The daemon uses [`crate::thumbnail::TIMEOUT_RETRY_AFTER`] and a monotonic clock; the
    /// tests shorten the wait and move the clock, so the waiting is tested without waiting.
    pub fn with_limits(
        builder: Builder,
        stock: &[(&str, &str)],
        max_retry_after: Duration,
        clock: Clock,
    ) -> Self {
        let tile_builder = tile_builder_from_text(builder.clone());
        Self::build_with_limits(
            builder.clone(),
            tile_builder,
            builder,
            stock,
            max_retry_after,
            clock,
        )
    }

    fn build(
        builder: Builder,
        tile_builder: TileBuilder,
        import_builder: Builder,
        stock: &[(&str, &str)],
    ) -> Self {
        Self::build_with_limits(
            builder,
            tile_builder,
            import_builder,
            stock,
            crate::thumbnail::TIMEOUT_RETRY_AFTER,
            monotonic_clock(),
        )
    }

    fn build_with_limits(
        builder: Builder,
        tile_builder: TileBuilder,
        import_builder: Builder,
        stock: &[(&str, &str)],
        max_retry_after: Duration,
        clock: Clock,
    ) -> Self {
        let now = clock();
        let mut state = State::default();
        for (stem, source) in stock {
            // A shipped effect starts however many of the person's effects are stuck.
            canvas_html::trust(source);
            let id = format!("{USER_EFFECT_PREFIX}{stem}");
            match builder(&id, source) {
                Ok(effect) => {
                    let mut schema = effect.schema();
                    schema.id = id.clone();
                    state.stock.insert(id, StockEffect { schema, source: Arc::from(*source) });
                }
                Err(error) => {
                    tracing::error!(%id, %error, "a stock effect failed to build and was left out");
                    let depends_on_load = crate::thumbnail::build_error_depends_on_load(&error);
                    state.stock_failed.insert(
                        id,
                        StockFailure {
                            source: Arc::from(*source),
                            attempts: u32::from(depends_on_load),
                            retry_at: depends_on_load
                                .then(|| now + back_off(1, max_retry_after)),
                        },
                    );
                }
            }
        }
        Self {
            builder,
            tile_builder,
            import_builder,
            state: RwLock::new(state),
            given_up: Mutex::default(),
            max_retry_after,
            clock,
            generation: AtomicU64::new(0),
        }
    }

    /// Keeps the files given up during their load in `home`, and reads the ones kept there.
    /// Called before the first [`UserEffects::rescan`].
    pub fn remember_given_up_in(&self, home: &Path) {
        let path = home.join(GIVEN_UP_FILE);
        let read = crate::storage::read_parsed::<GivenUpFile>(&path, GIVEN_UP_SCHEMA, GIVEN_UP_FILE);
        let mut given_up = self.given_up();
        match read {
            Ok(record) => {
                given_up.record = record.unwrap_or_default();
                given_up.path = Some(path);
            }
            Err(error) => tracing::error!(%error, "{GIVEN_UP_FILE} could not be read; it is left as it is"),
        }
    }

    fn given_up(&self) -> MutexGuard<'_, GivenUp> {
        self.given_up.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The current generation. It changes exactly when a rescan changes the set.
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// The schemas of the loaded user effects, sorted by name (case-insensitive).
    pub fn schemas(&self) -> Vec<PropertySchema> {
        let state = read_lock(&self.state);
        let mut out: Vec<PropertySchema> =
            state.loaded.values().map(|e| e.schema.clone()).collect();
        // A file with a stock effect's id replaces the stock one.
        for stock in state.stock.values() {
            if !out.iter().any(|s| s.id == stock.schema.id) {
                out.push(stock.schema.clone());
            }
        }
        out.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        out
    }

    /// Builds a fresh instance of a loaded user effect. `None` when `id` is not a loaded
    /// user effect; the caller then tries the built-ins.
    pub fn create(&self, id: &str) -> Option<Result<Box<dyn Effect>, String>> {
        let source = self.source_of(id)?;
        Some((self.builder)(id, &source))
    }

    /// Builds a fresh instance of a user effect for a library tile: the same file, run
    /// with the tile builder's fixed seed, so the tile is the same picture every time it
    /// is rendered. `None` when `id` is not a loaded user effect.
    pub fn create_for_tile(
        &self,
        id: &str,
    ) -> Option<Result<Box<dyn Effect>, crate::thumbnail::BuildError>> {
        let source = self.source_of(id)?;
        Some((self.tile_builder)(id, &source))
    }

    /// The source of a loaded or stock user effect.
    fn source_of(&self, id: &str) -> Option<Arc<str>> {
        let state = read_lock(&self.state);
        state
            .loaded
            .values()
            .find(|e| e.schema.id == id)
            .map(|e| e.source.clone())
            .or_else(|| state.stock.get(id).map(|e| e.source.clone()))
    }

    /// The source of a loaded or stock user effect, and the file name Save would use: the
    /// file's own name (its case as it is on disk) for a user effect, `<stem>.html` for a
    /// stock one. `None` for an id that is not an `html:` effect: a Rust built-in has no
    /// source.
    pub fn source_and_file_name(&self, id: &str) -> Option<(Arc<str>, String)> {
        let state = read_lock(&self.state);
        // The library reports the canonical id, but a URL may carry another case; the
        // lookup is the same one `find_schema` does for activation.
        if let Some((path, effect)) = state
            .loaded
            .iter()
            .find(|(_, e)| e.schema.id.eq_ignore_ascii_case(id))
        {
            let file_name = path.file_name()?.to_string_lossy().into_owned();
            return Some((effect.source.clone(), file_name));
        }
        state
            .stock
            .iter()
            .find(|(stock_id, _)| stock_id.eq_ignore_ascii_case(id))
            .map(|(stock_id, effect)| {
                let stem = stock_id.strip_prefix(USER_EFFECT_PREFIX).unwrap_or(stock_id);
                (effect.source.clone(), format!("{stem}.html"))
            })
    }

    /// Runs the library's builder on a file that is about to be imported, so the import
    /// judges it the way the loader will.
    ///
    /// The normal budget is tried first. A load that ran out of time says either that the
    /// machine was busy or that the script does not return; one load at
    /// [`IMPORT_LOAD_BUDGET_MS`] tells the two apart before anything is written (#75).
    ///
    /// The longer load only decides whether the file is saved. Every load after the import —
    /// the rescan, the lights, a tile (`UserEffects::create`, `crate::thumbnail`) — keeps
    /// [`canvas_html::LOAD_BUDGET_MS`], so a file that needs longer than that is saved and
    /// then reported as failed and retried, exactly as it was before this change. Accepting it
    /// as loaded and installing it without that warning would leave an effect in the library
    /// that the lights cannot run, with its group dark.
    ///
    /// Tests that inject a builder inject it here too.
    pub fn check_import(&self, id: &str, html: &str) -> ImportCheck {
        // The person asks for this file again.
        canvas_html::forget_given_up(html);
        let check = self.check_load(id, html);
        if matches!(check, ImportCheck::Loads) {
            let hash = source_hash(html);
            let mut given_up = self.given_up();
            if given_up.record.files.values().any(|kept| *kept == hash) {
                given_up.change(|files| files.retain(|_, kept| *kept != hash));
            }
        }
        check
    }

    fn check_load(&self, id: &str, html: &str) -> ImportCheck {
        match (self.builder)(id, html) {
            Ok(_) => ImportCheck::Loads,
            Err(error) if crate::thumbnail::build_error_depends_on_load(&error) => {
                match (self.import_builder)(id, html) {
                    // The normal load only ran out of time: the machine was busy.
                    Ok(_) => ImportCheck::Loads,
                    Err(long) if crate::thumbnail::build_error_depends_on_load(&long) => {
                        ImportCheck::NeverLoads(long)
                    }
                    Err(other) => ImportCheck::Failed(other),
                }
            }
            Err(error) => ImportCheck::Failed(error),
        }
    }

    /// The files that failed to parse at their last scan, with the error.
    ///
    /// A file that is waiting to be parsed again (its load ran out of time) is in this list
    /// too: it did fail, and this says why.
    pub fn failures(&self) -> Vec<(PathBuf, String)> {
        let state = read_lock(&self.state);
        state
            .failed
            .iter()
            .map(|(path, failure)| (path.clone(), failure.error.clone()))
            .collect()
    }

    /// Brings the loaded list in line with `dir`. Returns true when anything changed.
    ///
    /// A missing folder is an empty folder. An unreadable folder keeps the last known
    /// list. Parsing happens outside the lock, so the API keeps answering while a file
    /// is read.
    ///
    /// A file whose load ran out of time is parsed again once the back-off has passed, so
    /// a busy machine does not lose an effect for good. A file that fails the same way
    /// every time is left out until it changes.
    pub fn rescan(&self, dir: &Path) -> bool {
        let now = (self.clock)();
        // A stock effect whose load ran out of time is built again after the back-off.
        let mut changed = self.retry_stock(now);
        let listing = match listing(dir) {
            Ok(listing) => listing,
            Err(error) => {
                tracing::warn!(dir = %dir.display(), %error, "could not read the user effects folder");
                if changed {
                    self.generation.fetch_add(1, Ordering::SeqCst);
                }
                return changed;
            }
        };

        // The files whose stamp differs from what is already known, and the files whose
        // load ran out of time and may be parsed again.
        let todo: Vec<(PathBuf, Stamp)> = {
            let state = read_lock(&self.state);
            listing
                .iter()
                .filter(|(path, stamp)| {
                    let known = state.loaded.get(*path).is_some_and(|e| e.stamp == **stamp);
                    let failed = state.failed.get(*path);
                    let known = known
                        || failed.is_some_and(|f| f.stamp == **stamp && !f.may_retry(now));
                    !known
                })
                .map(|(path, stamp)| (path.clone(), *stamp))
                .collect()
        };

        let parsed: Vec<(PathBuf, Stamp, Result<LoadedEffect, ParseFailure>)> = todo
            .into_iter()
            .map(|(path, stamp)| {
                let result = self.parse(&path, stamp);
                (path, stamp, result)
            })
            .collect();

        let mut state = write_lock(&self.state);
        let loaded_before = state.loaded.len();
        let failed_before = state.failed.len();

        for (path, stamp, result) in parsed {
            match result {
                Ok(effect) => {
                    let duplicate = state
                        .loaded
                        .iter()
                        .any(|(other, l)| other != &path && l.schema.id == effect.schema.id);
                    if duplicate {
                        let error = format!("duplicate effect id {}", effect.schema.id);
                        tracing::warn!(path = %path.display(), %error, "a user effect was skipped");
                        // The file was in the library before, so the set changed.
                        changed |= state.loaded.remove(&path).is_some();
                        state.failed.insert(
                            path,
                            Failure { stamp, error, attempts: 0, retry_at: None },
                        );
                    } else {
                        tracing::info!(path = %path.display(), id = %effect.schema.id, "a user effect was loaded");
                        // The file loads now, so the count of timeouts it had starts again.
                        state.failed.remove(&path);
                        state.loaded.insert(path, effect);
                        changed = true;
                    }
                }
                Err(failure) => {
                    tracing::warn!(path = %path.display(), error = %failure.error, "a user effect failed to parse and was skipped");
                    // A load that only ran out of time says nothing about the new version, so
                    // the last version that loaded keeps being served until a retry succeeds or
                    // a real error replaces it. A real parse error drops the file as before.
                    if !failure.depends_on_load {
                        // The file was in the library before, so the set changed.
                        changed |= state.loaded.remove(&path).is_some();
                    }
                    // A failure that came from the machine's load is tried again after the
                    // back-off; one that fails the same way every time is not. The same file,
                    // failing the same way, waits twice as long each time. A file that changed
                    // or that loads starts the count again.
                    let attempts = state
                        .failed
                        .get(&path)
                        .filter(|f| f.stamp == stamp && f.attempts > 0)
                        .map(|f| f.attempts.saturating_add(1))
                        .unwrap_or(1);
                    let attempts = if failure.depends_on_load { attempts } else { 0 };
                    let retry_at = failure
                        .depends_on_load
                        .then(|| now + back_off(attempts, self.max_retry_after));
                    state.failed.insert(
                        path,
                        Failure { stamp, error: failure.error, attempts, retry_at },
                    );
                }
            }
        }

        state.loaded.retain(|path, _| listing.contains_key(path));
        state.failed.retain(|path, _| listing.contains_key(path));
        // A file that came or went changes the set the editor sees, whether it loaded or not.
        if state.loaded.len() != loaded_before || state.failed.len() != failed_before {
            changed = true;
        }
        if changed {
            self.generation.fetch_add(1, Ordering::SeqCst);
        }
        changed
    }

    /// Builds the stock effects whose load ran out of time and may be built again.
    ///
    /// A stock effect that fails the same way every time is left out until the daemon
    /// starts again; one that only ran out of time says how busy the machine was, so it is
    /// built again after the back-off.
    fn retry_stock(&self, now: Duration) -> bool {
        let due: Vec<(String, Arc<str>, u32)> = {
            let state = read_lock(&self.state);
            state
                .stock_failed
                .iter()
                .filter(|(_, failure)| failure.may_retry(now))
                .map(|(id, failure)| (id.clone(), failure.source.clone(), failure.attempts))
                .collect()
        };
        if due.is_empty() {
            return false;
        }

        // The builds run outside the lock, so the API keeps answering while they do.
        let built: Vec<_> = due
            .into_iter()
            .map(|(id, source, attempts)| {
                let result = (self.builder)(&id, &source).map(|effect| {
                    let mut schema = effect.schema();
                    schema.id = id.clone();
                    StockEffect { schema, source: source.clone() }
                });
                (id, source, attempts, result)
            })
            .collect();

        let mut changed = false;
        let mut state = write_lock(&self.state);
        for (id, source, attempts, result) in built {
            match result {
                Ok(stock) => {
                    tracing::info!(%id, "a stock effect was loaded");
                    state.stock_failed.remove(&id);
                    state.stock.insert(id, stock);
                    changed = true;
                }
                Err(error) => {
                    tracing::error!(%id, %error, "a stock effect failed to build and was left out");
                    let depends_on_load = crate::thumbnail::build_error_depends_on_load(&error);
                    // The same effect, failing the same way, waits twice as long each time.
                    let attempts = if depends_on_load { attempts.saturating_add(1) } else { 0 };
                    state.stock_failed.insert(
                        id,
                        StockFailure {
                            source,
                            attempts,
                            retry_at: depends_on_load
                                .then(|| now + back_off(attempts, self.max_retry_after)),
                        },
                    );
                }
            }
        }
        changed
    }

    /// Reads and parses one file. The id comes from the file stem.
    fn parse(&self, path: &Path, stamp: Stamp) -> Result<LoadedEffect, ParseFailure> {
        let stem = path
            .file_stem()
            .ok_or_else(|| ParseFailure::plain("the file has no name".to_string()))?
            .to_string_lossy()
            .into_owned();
        let id = format!("{USER_EFFECT_PREFIX}{stem}");
        let source = read_effect_file(path).map_err(|e| match e {
            EffectReadError::TooLarge { .. } => ParseFailure::plain(e.to_string()),
            EffectReadError::Io(error) => {
                tracing::warn!(path = %path.display(), %error, "an effect file could not be read");
                ParseFailure::plain(
                    "The file could not be read. Close any program that has it open, then save \
                     it again."
                        .to_string(),
                )
            }
        })?;
        let source = String::from_utf8(source).map_err(|_| {
            tracing::warn!(path = %path.display(), "an effect file is not UTF-8 text");
            ParseFailure::plain(
                "The file is not plain text. Open it in a text editor and save it as plain text."
                    .to_string(),
            )
        })?;
        let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let hash = source_hash(&source);
        if self.given_up().record.files.get(&file_name) == Some(&hash) {
            return Err(ParseFailure::plain(canvas_html::GIVEN_UP_REASON.to_string()));
        }
        // Given up by an earlier call in this run, not by this load: nothing new to keep.
        let before = canvas_html::given_up(&source);
        let effect = (self.builder)(&id, &source).map_err(|error| {
            if !before && canvas_html::given_up(&source) {
                self.given_up().change(|files| {
                    files.insert(file_name, hash);
                });
            }
            ParseFailure::from_error(error)
        })?;
        let mut schema = effect.schema();
        // The id is the file's, whatever the effect reports.
        schema.id = id;
        Ok(LoadedEffect { stamp, schema, source: Arc::from(source) })
    }
}

/// The `.html` files in `dir`, with their stamps. A missing folder is empty.
fn listing(dir: &Path) -> Result<BTreeMap<PathBuf, Stamp>, String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(e) => return Err(e.to_string()),
    };
    let mut out = BTreeMap::new();
    let mut files: Vec<std::fs::DirEntry> = entries
        .flatten()
        .filter(|entry| {
            let path = entry.path();
            path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("html")) && path.is_file()
        })
        .collect();
    // By name, so the files past the cap are the same ones on every scan.
    files.sort_by_key(std::fs::DirEntry::file_name);
    if files.len() > MAX_EFFECT_FILES {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::warn!(
                "More than {MAX_EFFECT_FILES} HTML effect files are in the effects folder; extra files were skipped."
            )
        });
        // A personal copy of a shipped effect past the cap is still read, so the person keeps
        // their own effect instead of silently getting the shipped one.
        let mut seen_stock: Vec<&str> = Vec::new();
        let mut kept: Vec<std::fs::DirEntry> = Vec::with_capacity(MAX_EFFECT_FILES + STOCK_EFFECTS.len());
        let mut others = 0usize;
        for entry in files {
            let stock = entry
                .path()
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| STOCK_EFFECTS.iter().find(|(k, _)| k.eq_ignore_ascii_case(s)).map(|(k, _)| *k));
            if let Some(stem) = stock {
                if !seen_stock.contains(&stem) {
                    seen_stock.push(stem);
                    kept.push(entry);
                }
            } else if others < MAX_EFFECT_FILES {
                kept.push(entry);
                others += 1;
            }
        }
        files = kept;
    }
    for entry in files {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        // The length is checked before the bytes are read, so an over-cap file is never
        // opened here; the rescan's load names it as failed with the size and the limit.
        let hash = read_effect_file(&path).map(|bytes| fnv1a(&bytes)).unwrap_or(0);
        out.insert(path, (meta.modified().ok(), meta.len(), hash));
    }
    Ok(out)
}

/// The file names Windows reserves. A file with one of these names cannot be created,
/// so the import refuses it instead of failing at the write.
///
/// Windows reserves the name with any extension, and the part before the first dot is
/// what counts: `con.html`, `con.x.html` and `con.x.y.html` are all the name `con`.
const RESERVED_NAMES: &[&str] = &[
    "con", "prn", "aux", "nul", "com0", "com1", "com2", "com3", "com4", "com5", "com6",
    "com7", "com8", "com9", "lpt0", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7",
    "lpt8", "lpt9",
];

/// One file name component may hold this many UTF-16 units: NTFS stores a name in UTF-16,
/// and 255 units is the limit Windows enforces on one component whatever the file system.
const MAX_COMPONENT_UNITS: usize = 255;

/// The decimal digits `n` needs.
const fn decimal_digits(mut n: u64) -> usize {
    let mut digits = 1;
    while n >= 10 {
        n /= 10;
        digits += 1;
    }
    digits
}

/// What [`temp_path`] adds to a file name, in UTF-16 units: the `.` prefix, `.tmp`, the
/// process id (`u32`) and a `-` and the counter (`u64`). Taken from the types the format
/// prints, so it covers the longest name any process can make, not one process's.
const TEMP_NAME_OVERHEAD_UNITS: usize =
    1 + ".tmp".len() + decimal_digits(u32::MAX as u64) + 1 + decimal_digits(u64::MAX);

/// The longest file name a NEW effect may take, in UTF-16 units, the unit NTFS counts.
///
/// This is a rule for new names only: a file already in the folder may have a longer name
/// (up to the file system's component limit) and must still open, play and delete. The
/// write goes through a temp file named `.{name}.tmp{pid}-{counter}`, so the temp name is
/// the longest component a new write makes. This is [`MAX_COMPONENT_UNITS`] less
/// [`TEMP_NAME_OVERHEAD_UNITS`], so every accepted new name has a valid temp name for
/// every process id and counter. The final name is shorter than the temp name, so it fits
/// too. The full path can still be over Windows' 260-unit limit in a deep effects folder;
/// the import route answers that case with a validation error as well.
pub const MAX_FILE_NAME_UNITS: usize = MAX_COMPONENT_UNITS - TEMP_NAME_OVERHEAD_UNITS;

/// True when `base` is one of the names Windows reserves, ignoring ASCII case. The caller passes
/// the part of a name before its first dot.
///
/// A stack's name is a file-ish key too, so it keeps this rule (D95.1.4 rule 4) as well as a
/// file does.
pub fn is_reserved_name(base: &str) -> bool {
    RESERVED_NAMES.contains(&base.to_ascii_lowercase().as_str())
}

/// Checks that `name` only holds the ASCII characters allowed in effect, stack, and layer names.
/// On failure, names the real rule and the disallowed characters (#927).
pub(crate) fn check_ascii_name_chars(name: &str) -> Result<(), String> {
    let mut bad: Vec<char> = Vec::new();
    let mut more = false;
    for c in name.chars() {
        let allowed = c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.');
        if !allowed && !bad.contains(&c) {
            if bad.len() >= 8 {
                more = true;
            } else {
                bad.push(c);
            }
        }
    }
    if !bad.is_empty() {
        let mut chars = bad
            .iter()
            .map(|c| format!("{c:?}"))
            .collect::<Vec<_>>()
            .join(", ");
        if more {
            chars.push_str(", ...");
        }
        let noun = if bad.len() == 1 && !more { "character" } else { "characters" };
        return Err(format!(
            "{name:?} may only hold English letters (A-Z, a-z), digits (0-9), spaces, '-', '_' and '.' (not {noun} {chars})"
        ));
    }
    Ok(())
}

/// Checks a file name for an effect and returns the id the file carries.
///
/// This is the safety check every route uses, for a new name and for a file that is already
/// there: the name may hold English letters (A-Z, a-z), digits (0-9), spaces, `-`, `_` and `.`,
/// and it must end in `.html`. A folder, a `..`, a reserved Windows name and a name that would
/// carry a built-in effect's id are all refused. Length is not checked here: an existing file may
/// be longer than a new name may be, and it must still open, play and delete. Use
/// [`check_new_file_name`] where a name is created.
pub fn check_file_name(file_name: &str) -> Result<String, String> {
    let trimmed = file_name.trim();
    if trimmed.is_empty() {
        return Err("the file name is empty".to_string());
    }
    if trimmed != file_name {
        return Err(format!("{file_name:?} has a space at either end"));
    }
    check_ascii_name_chars(trimmed)?;
    if trimmed.contains("..") {
        return Err(format!("{file_name:?} must not hold '..'"));
    }
    if !trimmed.to_ascii_lowercase().ends_with(".html") {
        return Err(format!("{file_name:?} must end in .html"));
    }
    let stem = &trimmed[..trimmed.len() - ".html".len()];
    if stem.is_empty() {
        return Err(format!("{file_name:?} needs a name before .html"));
    }
    if stem.ends_with(' ') || stem.ends_with('.') {
        return Err(format!("{file_name:?} must not end in a space or a dot"));
    }
    // The part of the stem before the first dot is the name Windows reserves.
    let base = stem.split('.').next().unwrap_or(stem);
    if is_reserved_name(base) {
        return Err(format!("{base:?} is a name Windows reserves"));
    }
    if canvas_proto::EFFECT_IDS.iter().any(|id| id.eq_ignore_ascii_case(stem)) {
        return Err(format!(
            "{stem:?} is a built-in effect; give the file another name"
        ));
    }
    Ok(format!("{USER_EFFECT_PREFIX}{stem}"))
}

/// Checks a file name for an effect that does not exist yet, and returns the id it will carry.
///
/// This is the length rule a NEW name must keep, [`MAX_FILE_NAME_UNITS`] UTF-16 units measured
/// in the units the file system stores, plus [`check_file_name`]. The length is measured first,
/// so a name over the limit says so whatever characters it holds. Use it only where a name is
/// created (a first import, Save as, a rename or duplicate target). A route that addresses a
/// file already in the folder uses [`check_file_name`] alone, so an existing file with a longer
/// name still opens and deletes.
pub fn check_new_file_name(file_name: &str) -> Result<String, String> {
    let units = file_name.encode_utf16().count();
    if units > MAX_FILE_NAME_UNITS {
        return Err(format!(
            "the file name is too long: {units} UTF-16 units; the limit for a new effect is \
             {MAX_FILE_NAME_UNITS}. The file system allows {MAX_COMPONENT_UNITS} per file name, \
             and an import writes through a temporary name longer than the file's"
        ));
    }
    check_file_name(file_name)
}

/// How many effect files `dir` holds.
pub fn effect_file_count(dir: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .filter(|entry| {
            let path = entry.path();
            path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("html")) && path.is_file()
        })
        .count()
}

/// The file in `dir` whose name is `file_name`, compared without regard to case.
///
/// Two names that differ only in case are the same file on NTFS, so the clash check
/// must not rely on that accident: the folder is listed and the names are compared
/// case-insensitively, the same way on every file system.
pub fn existing_file(dir: &Path, file_name: &str) -> Option<PathBuf> {
    let wanted = file_name.to_ascii_lowercase();
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.to_ascii_lowercase() == wanted {
            return Some(entry.path());
        }
    }
    None
}

/// Counts the temp files, so two writes in the same process never share a name.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// The temp file a write goes through: in the same folder as the target, so the
/// rename that follows is on the same volume.
fn temp_path(path: &Path) -> std::io::Result<PathBuf> {
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("the path has no folder"))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "effect.html".to_string());
    Ok(dir.join(format!(
        ".{name}.tmp{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::SeqCst)
    )))
}

/// Writes `bytes` to `path` atomically: a temp file in the same folder first, then a
/// rename over the target. A reader never sees a half-written file, and a failed write
/// leaves the old file alone.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("the path has no folder"))?;
    std::fs::create_dir_all(dir)?;
    let temp = temp_path(path)?;
    {
        use std::io::Write as _;
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(bytes)?;
        // Data on disk before the rename commits, so a power loss cannot leave an empty target.
        file.sync_all()?;
    }
    match std::fs::rename(&temp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&temp);
            Err(e)
        }
    }
}

/// Writes `bytes` to `path`, but only when nothing is there.
///
/// The file is written to a temp file and then moved to its final name with a move that
/// fails when the name is taken, so a file that appears between the check and the write is
/// never overwritten. It was a hard link and a delete of the temp name before #853: Windows then
/// refused about one in forty of the later replaces of that file with "Access is denied".
pub fn write_atomic_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("the path has no folder"))?;
    std::fs::create_dir_all(dir)?;
    let temp = temp_path(path)?;
    let moved = std::fs::write(&temp, bytes).and_then(|()| move_new(&temp, path));
    if moved.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    moved
}

/// Moves `from` to `to`, and fails with `AlreadyExists` when `to` is taken. `std::fs::rename`
/// always replaces.
pub(crate) fn move_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH};
    let from = HSTRING::from(verbatim(from)?.as_os_str());
    let to = HSTRING::from(verbatim(to)?.as_os_str());
    // SAFETY: both strings are NUL-terminated and live across the call.
    unsafe { MoveFileExW(&from, &to, MOVEFILE_WRITE_THROUGH) }.map_err(|_| std::io::Error::last_os_error())
}

/// The path with the `\\?\` prefix, which has no 260-character limit. The standard library does
/// the same inside its own file calls. A path that has a prefix like it already stays as it is.
fn verbatim(path: &Path) -> std::io::Result<PathBuf> {
    use std::path::{Component, Prefix};
    let full = std::path::absolute(path)?;
    let start = match full.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(_) => std::ffi::OsString::from(r"\\?\"),
            Prefix::UNC(server, share) => {
                // `\\server\share\rest` is `\\?\UNC\server\share\rest`.
                let mut start = std::ffi::OsString::from(r"\\?\UNC\");
                start.push(server);
                start.push(r"\");
                start.push(share);
                let mut whole = PathBuf::from(start);
                whole.extend(full.components().skip(2));
                return Ok(whole);
            }
            _ => return Ok(full),
        },
        _ => return Ok(full),
    };
    let mut whole = start;
    whole.push(full.as_os_str());
    Ok(PathBuf::from(whole))
}

fn read_lock(lock: &RwLock<State>) -> RwLockReadGuard<'_, State> {
    lock.read().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn write_lock(lock: &RwLock<State>) -> RwLockWriteGuard<'_, State> {
    lock.write().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[cfg(test)]
mod tests {
    /// #1150: a shipped effect's name with other blanks or punctuation in it is still its name.
    #[test]
    fn a_look_alike_title_is_the_name_it_looks_like() {
        for title in ["Ink\u{a0}Drop", "Ink\tDrop", "ink.drop!", "Ink\u{200b}Drop", "Ink\u{3164}Drop", "INK \u{fe0f}DROP"] {
            assert_eq!(super::our_effect_named(title).as_deref(), Some("html:ink-drop"), "{title:?}");
        }
    }

    #[test]
    fn names_in_other_scripts_stay_different_and_emoji_alone_is_no_name() {
        let (sea, sky) = (super::normalize_effect_name("深海の潮"), super::normalize_effect_name("夜空の星"));
        assert!(!sea.is_empty() && !sky.is_empty() && sea != sky);
        assert_eq!(super::our_effect_named("深海の潮"), None);
        assert_eq!(super::normalize_effect_name("🔥✨"), "");
        assert_eq!(super::our_effect_named("🔥✨"), None);
    }

    use super::*;
    use canvas_proto::traits::{Canvas, Inputs};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A stand-in for an HTML effect: its name is the source's first line. A source that
    /// starts with `BROKEN` fails to parse.
    struct FakeHtml {
        schema: PropertySchema,
    }

    impl Effect for FakeHtml {
        fn schema(&self) -> PropertySchema {
            self.schema.clone()
        }

        fn init(&mut self, _props: &Props) {}

        fn update(&mut self, _dt: f32, _canvas: &mut Canvas, _inputs: &Inputs) {}
    }

    /// A builder that counts how many times it parses, so the tests can check that only
    /// changed files are parsed again.
    fn fake_builder(parses: Arc<AtomicUsize>) -> Builder {
        Arc::new(move |id: &str, source: &str| {
            parses.fetch_add(1, Ordering::SeqCst);
            if source.starts_with("BROKEN") {
                return Err("parse: no script".to_string());
            }
            Ok(Box::new(FakeHtml { schema: fake_schema(id, source) }) as Box<dyn Effect>)
        })
    }

    /// The schema the fake builds: its name is the source's first line.
    fn fake_schema(id: &str, source: &str) -> PropertySchema {
        PropertySchema {
            id: id.to_string(),
            name: source.lines().next().unwrap_or("").trim().to_string(),
            description: String::new(),
            needs: Default::default(),
            properties: Vec::new(),
            presets: Vec::new(),
            thumbnail: None,
        }
    }

    /// The error a load that ran out of time gives: the runtime's own text, which says
    /// how busy the machine was and not what the effect is.
    const LOAD_TIMEOUT: &str = "timeout: the effect's script ran longer than 2000 ms";

    /// A builder whose first `times_out` calls fail the way a load that ran out of time
    /// does, and that builds the effect after that.
    fn timing_out_builder(parses: Arc<AtomicUsize>, times_out: usize) -> Builder {
        Arc::new(move |id: &str, source: &str| {
            let count = parses.fetch_add(1, Ordering::SeqCst);
            if count < times_out {
                return Err(LOAD_TIMEOUT.to_string());
            }
            Ok(Box::new(FakeHtml { schema: fake_schema(id, source) }) as Box<dyn Effect>)
        })
    }

    /// A clock the test moves by hand: the back-off is tested without waiting.
    #[derive(Clone)]
    struct TestClock {
        now: Arc<std::sync::Mutex<Duration>>,
    }

    impl TestClock {
        fn new() -> Self {
            Self { now: Arc::new(std::sync::Mutex::new(Duration::ZERO)) }
        }

        /// The clock the effects read.
        fn clock(&self) -> Clock {
            let now = self.now.clone();
            Arc::new(move || *now.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
        }

        /// Moves the clock on.
        fn advance(&self, by: Duration) {
            let mut now = self.now.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            *now += by;
        }

        /// Moves the clock to an absolute time. The tests only move it forward.
        fn advance_to(&self, at: Duration) {
            let mut now = self.now.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            *now = at;
        }
    }

    /// A fresh folder for one test, removed when the test ends.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("canvas-rgb-user-effects-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("the temp folder is created");
            Self(path)
        }

        /// Writes the file and gives it a modified time later than any write before it, so a
        /// rescan always sees the change: two writes of the same length inside one tick of the
        /// file system's clock would otherwise share a stamp (class `cause:timing-test`).
        fn write(&self, file: &str, contents: &str) {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(1);
            let path = self.0.join(file);
            std::fs::write(&path, contents).expect("the file is written");
            let at = SystemTime::UNIX_EPOCH
                + Duration::from_secs(1_700_000_000 + NEXT.fetch_add(1, Ordering::SeqCst));
            std::fs::File::options()
                .write(true)
                .open(&path)
                .and_then(|f| f.set_modified(at))
                .expect("the modified time is set");
        }

        /// Writes with an exact modified time, so two edits of the same length can share a
        /// stamp as they do inside one tick of the file system's clock (issue #75).
        fn write_at(&self, file: &str, contents: &str, modified: SystemTime) {
            let path = self.0.join(file);
            std::fs::write(&path, contents).expect("the file is written");
            std::fs::File::options()
                .write(true)
                .open(&path)
                .and_then(|f| f.set_modified(modified))
                .expect("the modified time is set");
        }

        fn remove(&self, file: &str) {
            std::fs::remove_file(self.0.join(file)).expect("the file is removed");
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn names(effects: &UserEffects) -> Vec<(String, String)> {
        effects.schemas().into_iter().map(|s| (s.id, s.name)).collect()
    }

    #[test]
    fn html_files_load_as_prefixed_ids_sorted_by_name() {
        let dir = TempDir::new("sorted");
        dir.write("zeta.html", "Zeta\n<canvas></canvas>");
        dir.write("alpha.html", "alpha lower\n<canvas></canvas>");
        dir.write("notes.txt", "Not an effect");
        let parses = Arc::new(AtomicUsize::new(0));
        let effects = UserEffects::new(fake_builder(parses.clone()));

        assert!(effects.rescan(&dir.0));

        assert_eq!(
            names(&effects),
            vec![
                ("html:alpha".to_string(), "alpha lower".to_string()),
                ("html:zeta".to_string(), "Zeta".to_string()),
            ]
        );
        assert_eq!(parses.load(Ordering::SeqCst), 2);
    }

    /// Two edits of the same length that land inside one tick of the file system's clock share
    /// a modified time and a length. The content hash in the stamp still tells them apart, so
    /// the rescan parses the new version (issue #75).
    #[test]
    fn a_same_length_edit_within_one_clock_tick_is_detected() {
        let dir = TempDir::new("same-length-edit");
        let v1 = "Name one\n<canvas></canvas>";
        let v2 = "Name two\n<canvas></canvas>";
        assert_eq!(v1.len(), v2.len(), "the two versions must have the same length");
        // Both writes get the exact same modified time and length: only the content differs.
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        dir.write_at("slow.html", v1, at);

        let parses = Arc::new(AtomicUsize::new(0));
        let effects = UserEffects::new(fake_builder(parses.clone()));
        assert!(effects.rescan(&dir.0));
        assert_eq!(names(&effects), vec![("html:slow".to_string(), "Name one".to_string())]);
        assert_eq!(parses.load(Ordering::SeqCst), 1);

        dir.write_at("slow.html", v2, at);
        assert!(effects.rescan(&dir.0), "a rescan must see the changed content");
        assert_eq!(parses.load(Ordering::SeqCst), 2, "the edited file was not parsed again");
        assert_eq!(names(&effects), vec![("html:slow".to_string(), "Name two".to_string())]);
    }

    /// A load timeout that has already been retried `u32::MAX` times is unreachable in
    /// practice, but the attempt counter must not overflow on the next retry (issue #75).
    #[test]
    fn a_load_timeout_at_the_max_attempt_count_does_not_overflow() {
        let dir = TempDir::new("max-attempts");
        dir.write("slow.html", "Slow\n<canvas></canvas>");
        let parses = Arc::new(AtomicUsize::new(0));
        let clock = TestClock::new();
        let effects = UserEffects::with_limits(
            timing_out_builder(parses.clone(), usize::MAX),
            &[],
            crate::thumbnail::TIMEOUT_RETRY_AFTER,
            clock.clock(),
        );

        // Put a failure that is due for another retry at the maximum attempt count. On the
        // old code the `attempts + 1` below overflows and panics in a debug build.
        let stamp = *listing(&dir.0).expect("the folder is readable").get(&dir.0.join("slow.html")).expect("the file has a stamp");
        {
            let mut state = write_lock(&effects.state);
            state.failed.insert(
                dir.0.join("slow.html"),
                Failure {
                    stamp,
                    error: "it took too long".to_string(),
                    attempts: u32::MAX,
                    retry_at: Some(Duration::ZERO),
                },
            );
        }
        clock.advance_to(Duration::from_secs(1));

        effects.rescan(&dir.0);
        assert_eq!(effects.failures().len(), 1, "the file is still reported as waiting");
    }

    #[test]
    fn a_broken_file_is_skipped_and_reported() {
        let dir = TempDir::new("broken");
        dir.write("good.html", "Good\n<canvas></canvas>");
        dir.write("bad.html", "BROKEN");
        let effects = UserEffects::new(fake_builder(Arc::new(AtomicUsize::new(0))));

        effects.rescan(&dir.0);

        assert_eq!(names(&effects), vec![("html:good".to_string(), "Good".to_string())]);
        let failures = effects.failures();
        assert_eq!(failures.len(), 1);
        assert!(failures[0].0.ends_with("bad.html"));
        assert_eq!(failures[0].1, "parse: no script");
        assert!(effects.create("html:bad").is_none());
    }

    /// #656: a file over the read cap is never read or hashed, and the library names it as
    /// unusable with its size and the limit. The file is sparse (its length is set without
    /// writing the bytes) and held with every share mode off, so any attempt to open it fails
    /// with a sharing violation: the refusal names the cap instead, which is only possible when
    /// the length was checked before any read was tried.
    #[cfg(windows)]
    #[test]
    fn an_effect_file_over_the_read_cap_is_listed_unusable_and_never_read() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = TempDir::new("oversized-effect");
        dir.write("good.html", "Good\n<canvas></canvas>");
        let path = dir.0.join("big.html");
        let file = std::fs::File::create(&path).expect("the sparse file is created");
        file.set_len(1024 * 1024 * 1024).expect("the file is one GiB without the bytes");
        drop(file);
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .expect("the file is held with every share mode off");

        let parses = Arc::new(AtomicUsize::new(0));
        let effects = UserEffects::new(fake_builder(parses.clone()));
        assert!(effects.rescan(&dir.0), "the listing answers and reports the new file");
        let failures = effects.failures();
        drop(held);

        assert_eq!(failures.len(), 1, "{failures:?}");
        assert!(failures[0].0.ends_with("big.html"), "{failures:?}");
        assert!(
            failures[0].1.contains("1.0 GiB"),
            "the reason states the file's size: {:?}",
            failures[0].1
        );
        assert!(
            failures[0].1.contains("the limit is 8 MiB"),
            "the reason states the limit: {:?}",
            failures[0].1
        );
        assert!(
            !failures[0].1.contains("could not read"),
            "the file was opened and read: {:?}",
            failures[0].1
        );
        // Every other effect is unaffected: it lists and still plays.
        assert_eq!(names(&effects), vec![("html:good".to_string(), "Good".to_string())]);
        assert_eq!(parses.load(Ordering::SeqCst), 1, "only the good file was parsed");
        assert!(effects.create("html:good").is_some(), "the good effect still plays");
        assert!(effects.create("html:big").is_none(), "the oversized file never plays");
    }

    #[test]
    fn a_missing_folder_is_an_empty_folder() {
        let dir = TempDir::new("missing");
        let effects = UserEffects::new(fake_builder(Arc::new(AtomicUsize::new(0))));

        assert!(!effects.rescan(&dir.0.join("does-not-exist")));
        assert!(effects.schemas().is_empty());
    }

    /// The waits after each load timeout in a row: 30 s, then twice as long each time, up
    /// to the cap of ten minutes. The sixth wait is the cap (the uncapped one would be
    /// 960 s) and the seventh is the cap again.
    const WAITS: [Duration; 7] = [
        Duration::from_secs(30),
        Duration::from_secs(60),
        Duration::from_secs(120),
        Duration::from_secs(240),
        Duration::from_secs(480),
        Duration::from_secs(600),
        Duration::from_secs(600),
    ];

    /// A file whose load ran out of time is not left out of the library for good: a later
    /// scan parses it again, and it is in the library when it loads.
    #[test]
    fn a_file_whose_load_timed_out_is_in_the_library_after_a_later_scan() {
        let dir = TempDir::new("timeout-retry");
        dir.write("slow.html", "Slow\n<canvas></canvas>");
        let parses = Arc::new(AtomicUsize::new(0));
        let clock = TestClock::new();
        let effects = UserEffects::with_limits(
            timing_out_builder(parses.clone(), 1),
            &[],
            crate::thumbnail::TIMEOUT_RETRY_AFTER,
            clock.clock(),
        );

        // The first scan: the load runs out of time.
        effects.rescan(&dir.0);
        assert_eq!(parses.load(Ordering::SeqCst), 1);
        assert!(effects.schemas().is_empty(), "the effect is not in the library yet");
        // The failure is reported, and it says why in words a person can read.
        let failures = effects.failures();
        assert_eq!(failures.len(), 1);
        assert!(failures[0].0.ends_with("slow.html"), "{failures:?}");
        assert!(failures[0].1.contains("ran longer than"), "the reason is kept: {failures:?}");
        assert!(failures[0].1.contains("took too long to load"), "it says what happened: {failures:?}");
        assert!(failures[0].1.contains("tried again"), "it says it is tried again: {failures:?}");
        assert!(!failures[0].1.starts_with("timeout: "), "the runtime's prefix is not shown: {failures:?}");

        // Inside the wait the file is left alone.
        clock.advance_to(FIRST_RETRY_AFTER - Duration::from_secs(1));
        effects.rescan(&dir.0);
        assert_eq!(
            parses.load(Ordering::SeqCst),
            1,
            "the file was parsed again before the wait was over"
        );

        // After the wait it is parsed again, and now it loads.
        clock.advance_to(FIRST_RETRY_AFTER);
        effects.rescan(&dir.0);
        assert_eq!(
            parses.load(Ordering::SeqCst),
            2,
            "the file was not parsed again after the wait"
        );
        assert_eq!(names(&effects), vec![("html:slow".to_string(), "Slow".to_string())]);
        assert!(effects.failures().is_empty(), "the failure is gone: the file loads now");
    }

    /// A file that does not parse fails the same way every time: it is left out until it
    /// changes, however long the daemon has been running.
    #[test]
    fn a_real_parse_error_is_skipped_until_the_file_changes() {
        let dir = TempDir::new("parse-error");
        dir.write("bad.html", "BROKEN");
        let parses = Arc::new(AtomicUsize::new(0));
        let clock = TestClock::new();
        let effects = UserEffects::with_limits(
            fake_builder(parses.clone()),
            &[],
            crate::thumbnail::TIMEOUT_RETRY_AFTER,
            clock.clock(),
        );

        effects.rescan(&dir.0);
        assert_eq!(parses.load(Ordering::SeqCst), 1);
        assert_eq!(effects.failures().len(), 1);

        // A later scan does not parse it again, however far the clock has moved.
        clock.advance(crate::thumbnail::TIMEOUT_RETRY_AFTER * 10);
        effects.rescan(&dir.0);
        assert_eq!(
            parses.load(Ordering::SeqCst),
            1,
            "a file that does not parse was parsed again"
        );
        assert!(effects.schemas().is_empty());

        // The file changes: it is parsed again.
        dir.write("bad.html", "Fixed\n<canvas></canvas>");
        effects.rescan(&dir.0);
        assert_eq!(parses.load(Ordering::SeqCst), 2, "a changed file is parsed again");
        assert_eq!(names(&effects), vec![("html:bad".to_string(), "Fixed".to_string())]);
    }

    /// A script that is always too slow is not parsed on every scan: it waits 30 s after the
    /// first timeout, then twice as long each time, up to the cap. It stays in the report
    /// while it waits.
    #[test]
    fn a_file_that_always_times_out_waits_longer_each_time_and_stops_at_the_cap() {
        let dir = TempDir::new("always-slow");
        dir.write("slow.html", "Slow\n<canvas></canvas>");
        let parses = Arc::new(AtomicUsize::new(0));
        let clock = TestClock::new();
        let effects = UserEffects::with_limits(
            timing_out_builder(parses.clone(), usize::MAX),
            &[],
            crate::thumbnail::TIMEOUT_RETRY_AFTER,
            clock.clock(),
        );

        // The first scan: the load runs out of time.
        effects.rescan(&dir.0);
        assert_eq!(parses.load(Ordering::SeqCst), 1);

        let mut due = Duration::ZERO;
        for (round, wait) in WAITS.iter().enumerate() {
            // A scan a moment before the wait is over leaves the file alone.
            clock.advance_to(due + *wait - Duration::from_secs(1));
            effects.rescan(&dir.0);
            assert_eq!(
                parses.load(Ordering::SeqCst),
                round + 1,
                "the file was parsed again before the wait of {wait:?} was over"
            );
            // The wait is over: the file is parsed again, and the load times out again.
            clock.advance_to(due + *wait);
            effects.rescan(&dir.0);
            assert_eq!(
                parses.load(Ordering::SeqCst),
                round + 2,
                "the file was not parsed again after the wait of {wait:?}"
            );
            due += *wait;
        }

        // It is still reported as failed: it did fail, and why.
        let failures = effects.failures();
        assert_eq!(failures.len(), 1);
        assert!(failures[0].1.contains("took too long to load"), "{failures:?}");
        assert!(effects.schemas().is_empty());
    }

    /// A new version of an effect that is in the library, saved while its load runs out of
    /// time, does not take the working version away: it is served until the retry loads.
    #[test]
    fn a_busy_replace_keeps_the_loaded_version_until_the_retry_succeeds() {
        let dir = TempDir::new("busy-replace");
        dir.write("fx.html", "Version one
<canvas></canvas>");
        let parses = Arc::new(AtomicUsize::new(0));
        let clock = TestClock::new();
        // The first parse loads, the second runs out of time, the rest load.
        let builder: Builder = {
            let parses = parses.clone();
            Arc::new(move |id: &str, source: &str| {
                if parses.fetch_add(1, Ordering::SeqCst) == 1 {
                    return Err(LOAD_TIMEOUT.to_string());
                }
                Ok(Box::new(FakeHtml { schema: fake_schema(id, source) }) as Box<dyn Effect>)
            })
        };
        let effects = UserEffects::with_limits(builder, &[], crate::thumbnail::TIMEOUT_RETRY_AFTER, clock.clock());
        effects.rescan(&dir.0);
        assert_eq!(names(&effects), vec![("html:fx".to_string(), "Version one".to_string())]);

        // Version two is saved; its load runs out of time.
        dir.write("fx.html", "Version two
<canvas></canvas>");
        effects.rescan(&dir.0);
        assert_eq!(parses.load(Ordering::SeqCst), 2);
        assert_eq!(
            names(&effects),
            vec![("html:fx".to_string(), "Version one".to_string())],
            "the working version is still in the library"
        );
        assert!(effects.create("html:fx").is_some(), "and it still runs");
        assert_eq!(effects.failures().len(), 1, "the report says the new file is waiting");

        // Inside the wait nothing changes; after it the retry loads version two.
        clock.advance_to(FIRST_RETRY_AFTER - Duration::from_secs(1));
        effects.rescan(&dir.0);
        assert_eq!(names(&effects), vec![("html:fx".to_string(), "Version one".to_string())]);
        clock.advance_to(FIRST_RETRY_AFTER);
        effects.rescan(&dir.0);
        assert_eq!(names(&effects), vec![("html:fx".to_string(), "Version two".to_string())]);
        assert!(effects.failures().is_empty());
    }

    /// A file that is edited while it waits is parsed at once: the file changed, so the
    /// wait does not apply to it.
    #[test]
    fn a_file_edited_while_it_waits_is_parsed_at_once() {
        let dir = TempDir::new("edited-while-waiting");
        dir.write("slow.html", "Slow\n<canvas></canvas>");
        let parses = Arc::new(AtomicUsize::new(0));
        let clock = TestClock::new();
        let effects = UserEffects::with_limits(
            timing_out_builder(parses.clone(), 1),
            &[],
            crate::thumbnail::TIMEOUT_RETRY_AFTER,
            clock.clock(),
        );

        effects.rescan(&dir.0);
        assert_eq!(parses.load(Ordering::SeqCst), 1);

        // The file is edited while it waits: the next scan parses it at once.
        dir.write("slow.html", "Slow and fixed\n<canvas></canvas>");
        effects.rescan(&dir.0);
        assert_eq!(
            parses.load(Ordering::SeqCst),
            2,
            "an edited file was not parsed at once"
        );
        assert_eq!(names(&effects), vec![("html:slow".to_string(), "Slow and fixed".to_string())]);
    }

    /// A file that is deleted while it waits is gone from the report: there is nothing
    /// left to wait for.
    #[test]
    fn a_file_deleted_while_it_waits_is_dropped_from_the_failed_list() {
        let dir = TempDir::new("deleted-while-waiting");
        dir.write("slow.html", "Slow\n<canvas></canvas>");
        let parses = Arc::new(AtomicUsize::new(0));
        let clock = TestClock::new();
        let effects = UserEffects::with_limits(
            timing_out_builder(parses.clone(), 1),
            &[],
            crate::thumbnail::TIMEOUT_RETRY_AFTER,
            clock.clock(),
        );

        effects.rescan(&dir.0);
        assert_eq!(effects.failures().len(), 1);
        let generation_after_fail = effects.generation();

        dir.remove("slow.html");
        effects.rescan(&dir.0);
        assert!(
            effects.failures().is_empty(),
            "the deleted file is still in the report: {:?}",
            effects.failures()
        );
        assert_eq!(parses.load(Ordering::SeqCst), 1, "the deleted file was parsed again");
        assert_eq!(
            effects.generation(),
            generation_after_fail + 1,
            "deleting a waiting file must bump the generation so thumbnail caches drop it"
        );
    }

    /// A stock effect is built when the daemon starts; if its load runs out of time then,
    /// it is built again after the wait instead of being left out for good.
    #[test]
    fn a_stock_effect_whose_load_timed_out_is_built_after_the_wait() {
        let dir = TempDir::new("stock-timeout");
        let builds = Arc::new(AtomicUsize::new(0));
        let clock = TestClock::new();
        let effects = UserEffects::with_limits(
            timing_out_builder(builds.clone(), 1),
            &[("stock-one", "Stock One\n<canvas></canvas>")],
            crate::thumbnail::TIMEOUT_RETRY_AFTER,
            clock.clock(),
        );

        // The first build ran out of time: the effect is not in the library.
        assert_eq!(builds.load(Ordering::SeqCst), 1);
        assert!(effects.schemas().is_empty(), "the stock effect is not in the library yet");

        // Inside the wait it is not built again.
        clock.advance_to(FIRST_RETRY_AFTER - Duration::from_secs(1));
        effects.rescan(&dir.0);
        assert_eq!(
            builds.load(Ordering::SeqCst),
            1,
            "the stock effect was built again before the wait was over"
        );

        // After the wait it is built, and it is in the library.
        clock.advance_to(FIRST_RETRY_AFTER);
        effects.rescan(&dir.0);
        assert_eq!(
            builds.load(Ordering::SeqCst),
            2,
            "the stock effect was not built again after the wait"
        );
        assert_eq!(
            names(&effects),
            vec![("html:stock-one".to_string(), "Stock One".to_string())]
        );
    }

    /// A stock effect whose load times out again waits twice as long, like a file does.
    #[test]
    fn a_stock_effect_that_times_out_again_waits_longer() {
        let dir = TempDir::new("stock-timeout-again");
        let builds = Arc::new(AtomicUsize::new(0));
        let clock = TestClock::new();
        let effects = UserEffects::with_limits(
            timing_out_builder(builds.clone(), usize::MAX),
            &[("stock-one", "Stock One\n<canvas></canvas>")],
            crate::thumbnail::TIMEOUT_RETRY_AFTER,
            clock.clock(),
        );

        // The first build ran out of time.
        assert_eq!(builds.load(Ordering::SeqCst), 1);

        // The first wait is over: it is built again, and it times out again.
        clock.advance_to(FIRST_RETRY_AFTER);
        effects.rescan(&dir.0);
        assert_eq!(builds.load(Ordering::SeqCst), 2);

        // The next wait is twice as long: a scan just before it is over leaves it alone.
        clock.advance_to(FIRST_RETRY_AFTER + FIRST_RETRY_AFTER * 2 - Duration::from_secs(1));
        effects.rescan(&dir.0);
        assert_eq!(
            builds.load(Ordering::SeqCst),
            2,
            "the stock effect was built again before the longer wait was over"
        );

        // Just after it, it is built again.
        clock.advance_to(FIRST_RETRY_AFTER + FIRST_RETRY_AFTER * 2);
        effects.rescan(&dir.0);
        assert_eq!(
            builds.load(Ordering::SeqCst),
            3,
            "the stock effect was not built again after the longer wait"
        );
    }

    /// A stock effect that fails with a real error is left out for good: it fails the same
    /// way every time, so only a new daemon would try it again.
    #[test]
    fn a_stock_effect_that_fails_with_a_real_error_is_not_tried_again() {
        let dir = TempDir::new("stock-real-error");
        let builds = Arc::new(AtomicUsize::new(0));
        let clock = TestClock::new();
        // The first build runs out of time, the second one fails for good.
        let builder: Builder = {
            let builds = builds.clone();
            Arc::new(move |_id: &str, _source: &str| {
                let count = builds.fetch_add(1, Ordering::SeqCst);
                if count == 0 {
                    return Err(LOAD_TIMEOUT.to_string());
                }
                Err("parse: no script".to_string())
            })
        };
        let effects = UserEffects::with_limits(
            builder,
            &[("stock-one", "Stock One\n<canvas></canvas>")],
            crate::thumbnail::TIMEOUT_RETRY_AFTER,
            clock.clock(),
        );

        assert_eq!(builds.load(Ordering::SeqCst), 1);
        assert!(effects.schemas().is_empty());

        // The first wait is over: it is built again, and now it fails for good.
        clock.advance_to(FIRST_RETRY_AFTER);
        effects.rescan(&dir.0);
        assert_eq!(builds.load(Ordering::SeqCst), 2);

        // A real error is not tried again, however long the daemon runs.
        clock.advance(crate::thumbnail::TIMEOUT_RETRY_AFTER * 10);
        effects.rescan(&dir.0);
        assert_eq!(
            builds.load(Ordering::SeqCst),
            2,
            "a stock effect that fails for good was built again"
        );
        assert!(effects.schemas().is_empty());
    }

    /// A user effect's source comes with its file name, and the id matches without regard to
    /// case. A Rust built-in has no source in the library.
    #[test]
    fn the_source_of_a_user_effect_comes_with_the_file_name_save_would_use() {
        let dir = TempDir::new("source-of");
        let text = "My Effect\n<canvas></canvas>";
        dir.write("My Effect.html", text);
        let effects = UserEffects::new(fake_builder(Arc::new(AtomicUsize::new(0))));
        effects.rescan(&dir.0);

        let (source, file_name) =
            effects.source_and_file_name("html:My Effect").expect("the effect has a source");
        assert_eq!(&*source, text);
        assert_eq!(file_name, "My Effect.html", "the file's own name and case");
        // A URL may carry another case; the file name is still the file's.
        let (_, lower) =
            effects.source_and_file_name("HTML:my effect").expect("the id matches without case");
        assert_eq!(lower, "My Effect.html");
        // A Rust built-in has no source here.
        assert!(effects.source_and_file_name("solid").is_none());
        assert!(effects.source_and_file_name("html:not-there").is_none());
    }

    /// A stock effect ships inside the daemon: it has a source too, and the name Save would
    /// use is `<stem>.html`.
    #[test]
    fn a_stock_effect_has_a_source_and_the_name_save_would_use() {
        let text = "Stock One\n<canvas></canvas>";
        let effects = UserEffects::with_stock(
            fake_builder(Arc::new(AtomicUsize::new(0))),
            &[("stock-one", text)],
        );
        let (source, file_name) =
            effects.source_and_file_name("html:stock-one").expect("the stock effect has a source");
        assert_eq!(&*source, text);
        assert_eq!(file_name, "stock-one.html");
    }

    /// A user file with a stock effect's id replaces it, and its source is the file's.
    #[test]
    fn a_user_file_replaces_a_stock_source() {
        let dir = TempDir::new("stock-shadowed-source");
        dir.write("stock-one.html", "Mine\n<canvas></canvas>");
        let effects = UserEffects::with_stock(
            fake_builder(Arc::new(AtomicUsize::new(0))),
            &[("stock-one", "Shipped\n<canvas></canvas>")],
        );
        effects.rescan(&dir.0);
        let (source, file_name) =
            effects.source_and_file_name("html:stock-one").expect("a source");
        assert_eq!(&*source, "Mine\n<canvas></canvas>");
        assert_eq!(file_name, "stock-one.html");
    }

    /// The runtime's `eval_script:<line>:<col>` is read into numbers, and a message without
    /// one gives none.
    #[test]
    fn the_runtime_position_is_read_from_its_message() {
        assert_eq!(
            error_position("script: Error: boom at draw (eval_script:7:5)"),
            (Some(7), Some(5))
        );
        assert_eq!(error_position("script: SyntaxError at eval_script:4:5"), (Some(4), Some(5)));
        assert_eq!(error_position("at eval_script:12"), (Some(12), None));
        assert_eq!(error_position("parse: no script"), (None, None));
        assert_eq!(error_position("eval_script:"), (None, None));
    }

    /// The source hash is stable, changes with the text, and has one shape.
    #[test]
    fn the_source_hash_is_stable_and_changes_with_the_source() {
        assert_eq!(source_hash("abc"), source_hash("abc"));
        assert_ne!(source_hash("abc"), source_hash("abd"));
        assert_eq!(source_hash("").len(), 16);
        assert!(source_hash("abc").chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn only_changed_files_are_parsed_again() {        let dir = TempDir::new("changes");
        dir.write("a.html", "A\n<canvas></canvas>");
        let parses = Arc::new(AtomicUsize::new(0));
        let effects = UserEffects::new(fake_builder(parses.clone()));
        effects.rescan(&dir.0);
        assert_eq!(parses.load(Ordering::SeqCst), 1);

        // Nothing changed: no parse, no change reported.
        assert!(!effects.rescan(&dir.0));
        assert_eq!(parses.load(Ordering::SeqCst), 1);

        // Edited (the size differs): parsed again, and the new name is listed.
        dir.write("a.html", "Renamed A\n<canvas></canvas>");
        assert!(effects.rescan(&dir.0));
        assert_eq!(parses.load(Ordering::SeqCst), 2);
        assert_eq!(names(&effects), vec![("html:a".to_string(), "Renamed A".to_string())]);
    }

    #[test]
    fn a_removed_file_drops_out_of_the_list() {
        let dir = TempDir::new("removed");
        dir.write("gone.html", "Gone\n<canvas></canvas>");
        let effects = UserEffects::new(fake_builder(Arc::new(AtomicUsize::new(0))));
        effects.rescan(&dir.0);
        assert_eq!(effects.schemas().len(), 1);

        dir.remove("gone.html");
        assert!(effects.rescan(&dir.0));
        assert!(effects.schemas().is_empty());
        assert!(effects.create("html:gone").is_none());
    }

    #[test]
    fn create_builds_from_the_loaded_source_and_ignores_built_ins() {
        let dir = TempDir::new("create");
        dir.write("live.html", "Live\n<canvas></canvas>");
        let parses = Arc::new(AtomicUsize::new(0));
        let effects = UserEffects::new(fake_builder(parses.clone()));
        effects.rescan(&dir.0);

        let made = effects.create("html:live").expect("a loaded effect is found");
        let effect = made.expect("the fake builds");
        assert_eq!(effect.schema().id, "html:live");
        // One parse for the scan, one for the build.
        assert_eq!(parses.load(Ordering::SeqCst), 2);

        assert!(effects.create("solid").is_none());
    }

    #[test]
    fn a_good_file_name_carries_the_html_prefix() {
        assert_eq!(check_file_name("my-effect.html").unwrap(), "html:my-effect");
        assert_eq!(check_file_name("My Effect 2.html").unwrap(), "html:My Effect 2");
        assert_eq!(check_file_name("a.b.html").unwrap(), "html:a.b");
    }

    #[test]
    fn a_new_file_name_at_the_length_limit_is_accepted_and_one_more_is_refused() {
        // The write goes through `.{name}.tmp{pid}-{counter}`, so the temp name is the
        // longest component the write can make. The file system allows 255 UTF-16 units in
        // one name; the limit leaves room for the widest process id (`u32`) and counter
        // (`u64`).
        let overhead =
            1 + ".tmp".len() + decimal_digits(u32::MAX as u64) + 1 + decimal_digits(u64::MAX);
        assert_eq!(TEMP_NAME_OVERHEAD_UNITS, overhead);
        assert_eq!(MAX_FILE_NAME_UNITS, MAX_COMPONENT_UNITS - overhead);
        assert_eq!(MAX_FILE_NAME_UNITS, 219);
        let limit = MAX_FILE_NAME_UNITS;

        let longest = format!("{}.html", "a".repeat(limit - ".html".len()));
        assert_eq!(longest.encode_utf16().count(), limit);
        assert_eq!(
            check_new_file_name(&longest).unwrap(),
            format!("html:{}", &longest[..limit - ".html".len()])
        );

        let one_more = format!("{}.html", "a".repeat(limit - ".html".len() + 1));
        let error =
            check_new_file_name(&one_more).expect_err("one unit over the new-name limit is refused");
        assert!(error.contains("too long"), "the error says the name is too long: {error}");
        assert!(error.contains(&limit.to_string()), "the error states the limit: {error}");
        // The safety check every route uses still accepts it: an existing file with this
        // name must open and delete.
        assert!(check_file_name(&one_more).is_ok(), "the safety check has no length rule");
    }

    #[test]
    fn a_multi_byte_file_name_is_measured_in_utf16_units() {
        // NTFS stores at most 255 UTF-16 units in one name. 110 emoji are 110 chars and 440
        // bytes, but 220 UTF-16 units, so the new-name length rule, not the character rule,
        // refuses them: a limit counted in chars or bytes would judge this name wrong.
        let name = format!("{}.html", "\u{1f600}".repeat(110));
        assert_eq!(name.chars().count(), 115);
        assert_eq!(name.encode_utf16().count(), 225);
        let error = check_new_file_name(&name).expect_err("over the limit in UTF-16 units");
        assert!(error.contains("too long"), "the error says the name is too long: {error}");

        // 100 emoji are 205 UTF-16 units, inside the limit: the name is refused for its
        // characters alone, not for its length.
        let inside = format!("{}.html", "\u{1f600}".repeat(100));
        assert_eq!(inside.encode_utf16().count(), 205);
        let error = check_new_file_name(&inside).expect_err("only ASCII characters are allowed");
        assert!(!error.contains("too long"), "the length is not the reason: {error}");
    }

    #[test]
    fn the_bad_file_names_are_refused() {
        for name in [
            "",
            "   ",
            "my effect.html ",
            "sub/my-effect.html",
            "sub\\my-effect.html",
            "my-effect.txt",
            "my-effect",
            ".html",
            "..html",
            "..my-effect.html",
            "my..effect.html",
            "con.html",
            "NUL.html",
            "com1.html",
            "solid.html",
            "aurora.html",
            "my-effect.html.txt",
            "my:effect.html",
        ] {
            assert!(
                check_file_name(name).is_err(),
                "{name:?} must be refused"
            );
        }
    }

    #[test]
    fn a_reserved_name_is_refused_whatever_comes_after_the_first_dot() {
        // Windows reserves the name with any extension: the part before the first dot
        // is the name.
        for name in [
            "con.html",
            "con.x.html",
            "nul.a.html",
            "COM1.foo.html",
            "com0.html",
            "LPT9.html",
            "prn.anything.html",
            "aux.x.y.html",
        ] {
            assert!(check_file_name(name).is_err(), "{name:?} must be refused");
        }
        // A name that only holds a reserved word further along is fine.
        assert!(check_file_name("console.html").is_ok());
        assert!(check_file_name("com10.html").is_ok());
        assert!(check_file_name("nul.a.html.txt").is_err(), "it does not end in .html");
    }

    #[test]
    fn a_long_path_gets_the_verbatim_prefix_on_a_disk_and_on_a_share() {
        for (path, want) in [
            (r"C:\effects\ink.html", r"\\?\C:\effects\ink.html"),
            (r"\\nas\rgb\effects\ink.html", r"\\?\UNC\nas\rgb\effects\ink.html"),
            (r"\\?\C:\effects\ink.html", r"\\?\C:\effects\ink.html"),
            (r"\\?\UNC\nas\rgb\ink.html", r"\\?\UNC\nas\rgb\ink.html"),
        ] {
            assert_eq!(verbatim(Path::new(path)).unwrap(), Path::new(want), "{path}");
            assert_eq!(verbatim(Path::new(path)).unwrap().as_os_str(), want, "{path}: letter for letter");
        }
        let dir = TempDir::new("long-path");
        let deep = dir.0.join("d".repeat(120)).join("e".repeat(120)).join("ink.html");
        assert!(deep.as_os_str().len() > 260);
        write_atomic_new(&deep, b"deep").expect("a path over 260 characters is written");
        assert_eq!(std::fs::read_to_string(&deep).unwrap(), "deep");
    }

    /// #853: a file made by [`write_atomic_new`] can be replaced, every time. With the hard link
    /// it was made with before, about one replace in forty was refused, so this count of files
    /// fails on that code.
    #[test]
    fn a_new_file_can_be_replaced_every_time() {
        let dir = TempDir::new("replace-new");
        std::thread::scope(|scope| {
            for worker in 0..4 {
                let dir = &dir.0;
                scope.spawn(move || {
                    for n in 0..150 {
                        let path = dir.join(format!("effect-{worker}-{n}.html"));
                        write_atomic_new(&path, b"<script>1</script>").expect("the file is new");
                        std::fs::read(&path).expect("the library reads it");
                        write_atomic(&path, b"<script>2</script>")
                            .unwrap_or_else(|e| panic!("replace {n} of worker {worker}: {e}"));
                    }
                });
            }
        });
    }

    #[test]
    fn a_new_file_is_never_written_over_an_existing_one() {
        let dir = TempDir::new("create-new");
        let path = dir.0.join("effect.html");
        write_atomic(&path, b"first").expect("the file is written");

        // The second write must fail: the name is taken.
        let error = write_atomic_new(&path, b"second").expect_err("the write must fail");
        assert_eq!(error.kind(), std::io::ErrorKind::AlreadyExists);
        // The file that was there is untouched.
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "first");

        // A name that is free is written.
        let fresh = dir.0.join("other.html");
        write_atomic_new(&fresh, b"new").expect("the file is written");
        assert_eq!(std::fs::read_to_string(&fresh).unwrap(), "new");

        // No temp file is left behind.
        let leftovers: Vec<String> = std::fs::read_dir(&dir.0)
            .expect("the folder")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| !name.ends_with(".html"))
            .collect();
        assert!(leftovers.is_empty(), "the temp files are gone: {leftovers:?}");
    }

    #[test]
    fn a_file_is_found_without_regard_to_case() {
        let dir = TempDir::new("case");
        dir.write("Foo.html", "F");
        assert!(existing_file(&dir.0, "foo.html").is_some());
        assert!(existing_file(&dir.0, "FOO.HTML").is_some());
        assert!(existing_file(&dir.0, "Foo.html").is_some());
        assert!(existing_file(&dir.0, "bar.html").is_none());
    }

    #[test]
    fn the_file_is_written_atomically_and_the_old_one_survives_a_failure() {
        let dir = TempDir::new("atomic");
        let path = dir.0.join("effect.html");
        write_atomic(&path, b"first").expect("the file is written");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "first");

        // A second write replaces it.
        write_atomic(&path, b"second").expect("the file is written");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "second");

        // No temp file is left behind.
        let leftovers: Vec<String> = std::fs::read_dir(&dir.0)
            .expect("the folder")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name != "effect.html")
            .collect();
        assert!(leftovers.is_empty(), "the temp files are gone: {leftovers:?}");
    }
    /// An effect whose third frame throws.
    const THROWS_IN_FRAME_THREE: &str = r##"<head><title>Throws</title></head>
<body><canvas id="c" width="8" height="8"></canvas></body>
<script>
var n = 0;
function draw() {
  n++;
  if (n === 3) { throw new Error("boom in frame three"); }
  window.requestAnimationFrame(draw);
}
window.requestAnimationFrame(draw);
</script>"##;

    #[test]
    fn a_tile_frame_that_throws_fails_the_tile_and_the_lights_carry_on() {
        // The tile path: the render fails, and says why.
        let mut tile = html_builder_seeded(1)("html:throws", THROWS_IN_FRAME_THREE).expect("the effect loads");
        let error = crate::thumbnail::render(tile.as_mut(), &Props::new())
            .expect_err("a tile whose frame throws is not rendered");
        assert!(!error.depends_on_load(), "{error}");
        assert!(error.to_string().contains("boom in frame three"), "{error}");

        // The lights: the same frame is reported in the log and the effect carries on.
        let mut lights = html_builder()("html:throws", THROWS_IN_FRAME_THREE).expect("the effect loads");
        let mut canvas = canvas_proto::traits::Canvas::new(8, 8);
        for _ in 0..10 {
            lights.update(1.0 / 60.0, &mut canvas, &canvas_proto::traits::Inputs::default());
        }
    }

    /// An effect whose second frame is slow: a long loop, far over the 100 ms live budget on any
    /// machine. It paints red, then green when the slow frame finishes.
    const SLOW_SECOND_FRAME: &str = r##"<head><title>Slow</title></head>
<body><canvas id="c" width="8" height="8"></canvas></body>
<script>
var ctx = document.getElementById("c").getContext("2d");
var frames = 0;
function draw() {
  frames++;
  if (frames === 2) { var sum = 0; for (var i = 0; i < 20000000; i++) { sum += i % 7; } }
  ctx.fillStyle = frames >= 2 ? "#00ff00" : "#ff0000";
  ctx.fillRect(0, 0, 8, 8);
  window.requestAnimationFrame(draw);
}
window.requestAnimationFrame(draw);
</script>"##;

    #[test]
    fn a_library_tile_does_not_drop_a_slow_frame_and_the_lights_do() {
        let paint_after_two_frames = |mut effect: Box<dyn Effect>| {
            let mut canvas = Canvas::new(8, 8);
            for _ in 0..2 {
                effect.update(1.0 / 60.0, &mut canvas, &Inputs::default());
            }
            canvas.get(0, 0)
        };
        // The lights drop the slow frame (the live deadline) and keep the red one.
        let lights = paint_after_two_frames(html_builder()("html:slow", SLOW_SECOND_FRAME).expect("loads"));
        assert!(lights[0] > 0.9 && lights[1] < 0.1, "the lights kept the last good frame: {lights:?}");
        // A tile finishes every frame, whatever the machine's load: the slow frame is green.
        let tile = paint_after_two_frames(html_builder_seeded(1)("html:slow", SLOW_SECOND_FRAME).expect("loads"));
        assert!(tile[1] > 0.9 && tile[0] < 0.1, "the tile dropped a slow frame: {tile:?}");
    }

    /// An effect whose frame never returns.
    const NEVER_RETURNS: &str = r##"<head><title>Never</title></head>
<body><canvas id="c" width="8" height="8"></canvas></body>
<script>
function draw() { while (true) {} }
window.requestAnimationFrame(draw);
</script>"##;

    #[test]
    fn a_tile_frame_that_ran_out_of_time_is_over_budget_and_retried_not_failed_for_good() {
        let mut tile = html_builder_seeded(1)("html:never", NEVER_RETURNS).expect("the effect loads");
        let started = std::time::Instant::now();
        let error = crate::thumbnail::render_within(tile.as_mut(), &Props::new(), std::time::Duration::from_millis(400))
            .expect_err("a frame that never returns ends the render");
        let took = started.elapsed();
        assert!(error.depends_on_load(), "a timeout is a timing outcome, retried later: {error:?}");
        assert!(
            matches!(error, crate::thumbnail::RenderError::OverBudget(_)),
            "a timed-out tile frame is OverBudget, not Failed for good: {error:?}"
        );
        // The frame is held to the time the render has left, not to the 30 s frame budget.
        assert!(took < std::time::Duration::from_secs(5), "the render ran for {took:?} on a 400 ms budget");
    }

    /// An effect whose top-level script never returns: the load itself runs past its budget.
    const BUSY_AT_LOAD: &str = r##"<head><title>Busy</title></head>
<body><canvas id="c" width="8" height="8"></canvas></body>
<script>while (true) {}</script>"##;

    /// An effect whose top-level script throws: a failure of the effect, not of the clock.
    const THROWS_AT_LOAD: &str = r##"<head><title>Throws at load</title></head>
<body><canvas id="c" width="8" height="8"></canvas></body>
<script>throw new Error("boom at load");</script>"##;

    /// The error of a build a test expected to fail (`Effect` is not `Debug`, so
    /// `expect_err` cannot be used on the builder's answer).
    fn build_error(made: Result<Box<dyn Effect>, crate::thumbnail::BuildError>) -> crate::thumbnail::BuildError {
        match made {
            Ok(_) => panic!("the effect was expected not to build"),
            Err(error) => error,
        }
    }

    /// The real conversion carries the load question as data: a real top-level script that
    /// never returns is a timeout, and a real script error is not (#58). This is the only test
    /// that reads `BuildError::timed_out` off a real [`canvas_html::HtmlError`]: flipping the
    /// flag in `impl From<HtmlError> for BuildError` fails it.
    #[test]
    fn a_tile_build_carries_a_load_timeout_as_data_and_a_script_error_as_a_plain_failure() {
        let timeout = build_error(html_builder_seeded(1)("html:busy", BUSY_AT_LOAD));
        assert!(timeout.timed_out, "a load past its budget is a timeout: {timeout:?}");

        let script = build_error(html_builder_seeded(1)("html:throws", THROWS_AT_LOAD));
        assert!(!script.timed_out, "a script error fails the same way every time: {script:?}");
        assert!(script.reason.contains("boom at load"), "{script:?}");
    }

    /// An effect whose every frame burns `BURN` loop iterations.
    fn burning_frames(iterations: u64) -> String {
        format!(
            r##"<head><title>Burn</title></head>
<body><canvas id="c" width="8" height="8"></canvas></body>
<script>
function draw() {{ var s = 0; for (var i = 0; i < {iterations}; i++) {{ s += i % 7; }} window.requestAnimationFrame(draw); }}
window.requestAnimationFrame(draw);
</script>"##
        )
    }

    #[test]
    fn a_tile_render_does_not_hold_its_slot_much_past_its_budget() {
        // Calibrate: how long does one frame of a fixed loop take on this machine, right now?
        // A warm-up first (the first frame pays for the context and the caches) and the best
        // of three samples (a preempted sample only makes the frames slower): one noisy
        // sample must not decide how long the frames are (class `cause:timing-test`, #51).
        let probe = 200_000u64;
        let mut effect = html_builder_seeded(1)("html:burn", &burning_frames(probe)).expect("loads");
        let mut canvas = Canvas::new(8, 8);
        effect.update(1.0 / 60.0, &mut canvas, &Inputs::default());
        let mut best = f64::MAX;
        for _ in 0..3 {
            let started = std::time::Instant::now();
            effect.update(1.0 / 60.0, &mut canvas, &Inputs::default());
            best = best.min(started.elapsed().as_secs_f64());
        }
        let per_probe = best.max(1e-4);
        // Size the frames to about half a second on this machine so the render is still held to
        // the 700 ms budget. This is the TARGET for the work, not the slack: the slack is measured
        // from the effect that is actually rendered, below (#51).
        let target_frame_s = 0.5;
        let iterations = (probe as f64 * target_frame_s / per_probe) as u64;

        let budget = std::time::Duration::from_millis(700);
        let mut tile = html_builder_seeded(1)("html:burn", &burning_frames(iterations)).expect("loads");
        // Measure THIS effect's frame on THIS machine, now: the same warm-up and best of three
        // used for the calibration, so one preempted sample cannot make the frame look dearer.
        // The ceiling below follows the real frame cost; a constant half second did not (#51).
        let mut tile_canvas = Canvas::new(8, 8);
        tile.update(1.0 / 60.0, &mut tile_canvas, &Inputs::default());
        let mut frame_best = f64::MAX;
        for _ in 0..3 {
            let measure_started = std::time::Instant::now();
            tile.update(1.0 / 60.0, &mut tile_canvas, &Inputs::default());
            frame_best = frame_best.min(measure_started.elapsed().as_secs_f64());
        }
        let frame_est = frame_best.max(1e-4);
        let started = std::time::Instant::now();
        let error = crate::thumbnail::render_within(tile.as_mut(), &Props::new(), budget)
            .expect_err("frames of half a second cannot finish a render in 700 ms");
        let took = started.elapsed();
        assert!(error.depends_on_load(), "{error:?}");
        // Without a bound per frame, the render runs on to the end of the step it was in: four
        // frames, two seconds in all. With it, the frame in progress is stopped at the budget, so
        // the slot is held for the budget plus the interrupt latency. The ceiling is the budget
        // plus ONE frame, measured from the built effect rather than assumed (#51). A stall longer
        // than that fails the test.
        assert!(
            took < budget + std::time::Duration::from_secs_f64(frame_est),
            "the render held its slot for {took:?} on a {budget:?} budget (a frame is about {frame_est:.2} s)"
        );
    }

    #[test]
    fn a_library_tile_is_built_with_the_tile_builder() {
        // The lights get the builder that seeds from the clock; a tile gets the seeded one,
        // so a tile is the same picture every time it is rendered.
        let calls: Arc<std::sync::Mutex<Vec<&'static str>>> = Arc::new(std::sync::Mutex::new(Vec::new()));
        let make = |name: &'static str| {
            let calls = calls.clone();
            Arc::new(move |id: &str, _source: &str| {
                calls.lock().unwrap().push(name);
                Ok(Box::new(FakeHtml {
                    schema: PropertySchema {
                        id: id.to_string(),
                        name: id.to_string(),
                        description: String::new(),
                        needs: Default::default(),
                        properties: Vec::new(),
                        presets: Vec::new(),
                        thumbnail: None,
                    },
                }) as Box<dyn Effect>)
            }) as Builder
        };
        let make_tile = |name: &'static str| {
            let calls = calls.clone();
            Arc::new(move |id: &str, _source: &str| {
                calls.lock().unwrap().push(name);
                Ok(Box::new(FakeHtml {
                    schema: PropertySchema {
                        id: id.to_string(),
                        name: id.to_string(),
                        description: String::new(),
                        needs: Default::default(),
                        properties: Vec::new(),
                        presets: Vec::new(),
                        thumbnail: None,
                    },
                }) as Box<dyn Effect>)
            }) as TileBuilder
        };
        let dir = TempDir::new("tile-builder");
        dir.write("live.html", "Live\n<canvas></canvas>");
        let effects = UserEffects::with_stock_and_tiles(make("lights"), make_tile("tiles"), &[]);
        effects.rescan(&dir.0);
        effects.create("html:live").expect("a loaded effect").expect("the effect builds");
        effects.create_for_tile("html:live").expect("a loaded effect").expect("the effect builds");
        let calls = calls.lock().unwrap().clone();
        assert!(calls.contains(&"lights"), "the effect on the lights was not built: {calls:?}");
        assert!(calls.contains(&"tiles"), "the tile was not built with the tile builder: {calls:?}");
    }

    #[test]
    fn the_stock_effects_are_listed_and_build_with_the_real_engine() {
        let effects = UserEffects::with_stock(html_builder(), STOCK_EFFECTS);
        let ids: Vec<String> = effects.schemas().into_iter().map(|s| s.id).collect();
        for stem in ["ink-drop", "wet-smear", "palette-knife"] {
            let id = format!("html:{stem}");
            assert!(ids.contains(&id), "{id} is missing from {ids:?}");
            let built = effects.create(&id).expect("a stock id is known").expect("it builds");
            assert!(!built.schema().name.is_empty());
        }
        assert_eq!(ids.len(), STOCK_EFFECTS.len());
    }

    #[test]
    fn a_file_with_a_stock_id_replaces_it_until_the_file_is_deleted() {
        let dir = TempDir::new("stock-override");
        let parses = Arc::new(AtomicUsize::new(0));
        let effects = UserEffects::with_stock(
            fake_builder(parses),
            &[("ink-drop", "Stock Ink
<canvas></canvas>")],
        );
        assert_eq!(names(&effects), vec![("html:ink-drop".to_string(), "Stock Ink".to_string())]);

        dir.write("ink-drop.html", "My Ink
<canvas></canvas>");
        effects.rescan(&dir.0);
        assert_eq!(names(&effects), vec![("html:ink-drop".to_string(), "My Ink".to_string())]);

        dir.remove("ink-drop.html");
        effects.rescan(&dir.0);
        assert_eq!(names(&effects), vec![("html:ink-drop".to_string(), "Stock Ink".to_string())]);
        assert!(effects.create("html:ink-drop").is_some());
    }

    #[test]
    fn non_ascii_file_name_refusal_names_the_english_rule_and_bad_characters() {
        let err = check_file_name("ünï.html").unwrap_err();
        assert!(err.contains("English letters"), "{err}");
        assert!(err.contains("'ü'") && err.contains("'ï'"), "{err}");

        let err = check_file_name("café ✨.html").unwrap_err();
        assert!(err.contains("English letters"), "{err}");
        assert!(err.contains("'é'") && err.contains("'✨'"), "{err}");

        let err = check_file_name("a/b.html").unwrap_err();
        assert!(err.contains("English letters"), "{err}");
        assert!(err.contains("'/'"), "{err}");
    }

}
