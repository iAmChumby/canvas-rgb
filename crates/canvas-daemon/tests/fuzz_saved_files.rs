//! Seeded, bounded fuzz tests for every saved file the daemon loads (#643).
//!
//! Two layers, because a file write costs about a millisecond on this machine and a fuzz run has
//! to finish in seconds:
//!
//! - every truncation, bit flip and byte value against the parser and the code that runs on a
//!   parsed document (the schema clamp, the scenes repair, the pattern rules), in memory;
//! - a sample of the same mutations, plus random bytes and hand-written text shapes, through the
//!   real loaders on a temporary home: `Store::load_from`, `Stacks::reload`, `Patterns::reload`
//!   and `read_bundle`.
//!
//! The property through the loaders: the load returns, never panics, and a file it could not use
//! is never written over — its bytes are still there, or a `.corrupt` copy exists. A file that
//! *did* parse may be repaired in place (scenes, lights); that is the only rewrite allowed.

use canvas_daemon::displays::{DisplaysFile, DISPLAYS_FILE, DISPLAYS_SCHEMA};
use canvas_daemon::patterns::Patterns;
use canvas_daemon::peripherals::{PeripheralsFile, PERIPHERALS_FILE, PERIPHERALS_SCHEMA};
use canvas_daemon::scenes::{default_scenes, empty_lights, repair};
use canvas_daemon::stacks::{KnownEffects, Stacks};
use canvas_daemon::storage::{clamp_settings, read_bundle, Store};
use canvas_proto::config::{
    ConfigFile, EffectsFile, ExportBundle, LayoutsFile, Settings, ZonesFile, CONFIG_FILE,
    CONFIG_SCHEMA, EFFECTS_FILE, EFFECTS_SCHEMA, EXPORT_SCHEMA, LAYOUTS_FILE, LAYOUTS_SCHEMA,
    ZONES_FILE, ZONES_SCHEMA,
};
use canvas_proto::pattern::{
    validate_pattern, BuiltOn, Frame, Motion, Pattern, PatternsFile, PATTERNS_FILE, PATTERNS_SCHEMA,
};
use canvas_proto::scene::{
    Arrangement, LightsFile, ScenesFile, LIGHTS_FILE, LIGHTS_SCHEMA, SCENES_FILE, SCENES_SCHEMA,
};
use canvas_proto::stack::{StackFile, STACKS_FILE, STACKS_SCHEMA};
use canvas_proto::Rgb8;
use std::cell::Cell;
use std::path::{Path, PathBuf};

// --------------------------------------------------------------------------------- the generator

const SEEDS: [u64; 4] = [0x0643_3001, 0x0643_3002, 0x0643_3003, 0x0643_3004];

struct Rng(u64);

impl Rng {
    const fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }

    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| (self.next_u64() & 0xFF) as u8).collect()
    }

    fn len(&mut self) -> usize {
        const BOUNDS: [usize; 13] = [0, 1, 2, 3, 4, 8, 16, 32, 64, 128, 256, 1024, 4096];
        if self.below(3) == 0 {
            return BOUNDS[self.below(BOUNDS.len())];
        }
        self.below(5000)
    }
}

fn probe(seed: u64, case: usize, input: &[u8], f: impl FnOnce(&[u8])) {
    if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(input))) {
        let message = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "a panic with no text".into());
        panic!(
            "fuzz case panicked: seed {seed:#x}, case {case}, {} bytes: {message}\ninput: {}",
            input.len(),
            hex(input)
        );
    }
}

/// Every truncation of `base`, every `flip_stride`-th byte's eight bit flips and its three
/// extreme byte values.
fn sampled(base: &[u8], trunc_stride: usize, flip_stride: usize, f: &mut impl FnMut(&[u8])) {
    f(base);
    for len in (0..base.len()).step_by(trunc_stride) {
        f(&base[..len]);
    }
    for at in (0..base.len()).step_by(flip_stride) {
        for bit in 0..8 {
            let mut v = base.to_vec();
            v[at] ^= 1 << bit;
            f(&v);
        }
        for byte in [0x00, 0x80, 0xff] {
            let mut v = base.to_vec();
            v[at] = byte;
            f(&v);
        }
    }
}

// ------------------------------------------------------------------------------- the temp home

struct Home(PathBuf);

impl Home {
    fn new(tag: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("canvas-rgb-fuzz-files-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A `.corrupt` copy of `file` whose bytes are exactly `bytes`, if one exists. The loader names
/// the copy `<file>.<stamp>.corrupt` (`storage.rs:420-429`), so a copy from an earlier case can
/// never stand in for this one.
fn copy_holding(home: &Path, file: &str, bytes: &[u8]) -> Option<String> {
    std::fs::read_dir(home).ok()?.flatten().find_map(|entry| {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !(name.starts_with(&format!("{file}.")) && name.ends_with(".corrupt")) {
            return None;
        }
        (std::fs::read(entry.path()).ok().as_deref() == Some(bytes)).then_some(name)
    })
}

/// Drops the `.corrupt` copies the last case made. Every case purges first, so the only copy a
/// check can see is one this case made; a stale copy is never proof.
fn purge_copies(home: &Path) {
    if let Ok(entries) = std::fs::read_dir(home) {
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy().contains(".corrupt") {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

/// The property every load keeps, checked by bytes: a file the loader could not parse holds
/// exactly its input bytes, or (only for the store's documented copy-aside rule:
/// `storage.rs:216-222`, docs/bug-classes/unchecked-state.md #626/#627/#637/#640) a `.corrupt` copy holds
/// exactly this case's bytes. A file that parsed may be repaired in place only where its loader
/// documents one (`may_repair`: scenes and lights).
fn check_file(home: &Path, file: &str, bytes: &[u8], may_repair: bool, case: usize) {
    let parsed = parses(file, bytes);
    if parsed && may_repair {
        return;
    }
    let path = home.join(file);
    let after = std::fs::read(&path).ok();
    if after.as_deref() == Some(bytes) {
        return;
    }
    if !parsed {
        if let Some(copy) = copy_holding(home, file, bytes) {
            let _ = copy;
            return;
        }
    }
    let listing: Vec<String> = std::fs::read_dir(home)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    panic!(
        "case {case}: {file}: a load changed or removed a file it could not parse ({} bytes{})\ninput: {}\nafter: {}\nlisting: {listing:?}",
        bytes.len(),
        if parsed { ", though the parser accepts it" } else { "" },
        hex(bytes),
        after.as_deref().map_or_else(|| "<absent>".to_string(), hex),
    );
}

fn json<T: serde::Serialize>(value: &T) -> Vec<u8> {
    serde_json::to_vec_pretty(value).unwrap()
}

fn valid_file(file: &str) -> Vec<u8> {
    let store = Store::default();
    let lights = empty_lights();
    match file {
        CONFIG_FILE => toml::to_string_pretty(&store.config).unwrap().into_bytes(),
        LAYOUTS_FILE => json(&LayoutsFile {
            schema_version: LAYOUTS_SCHEMA,
            active: "default".into(),
            layouts: Vec::new(),
        }),
        ZONES_FILE => json(&ZonesFile { schema_version: ZONES_SCHEMA, ..Default::default() }),
        EFFECTS_FILE => json(&EffectsFile { schema_version: EFFECTS_SCHEMA, ..Default::default() }),
        DISPLAYS_FILE => json(&DisplaysFile::default()),
        PERIPHERALS_FILE => json(&PeripheralsFile::default()),
        LIGHTS_FILE => json(&lights),
        SCENES_FILE => json(&default_scenes(&lights)),
        STACKS_FILE => json(&StackFile { schema_version: STACKS_SCHEMA, stacks: Vec::new() , extra: Default::default() }),
        PATTERNS_FILE => json(&PatternsFile::default()),
        other => panic!("no valid file for {other}"),
    }
}

/// Whether the daemon's own parser accepts these bytes for this file (schema included).
fn parses(file: &str, bytes: &[u8]) -> bool {
    let text = || std::str::from_utf8(bytes);
    match file {
        CONFIG_FILE => text()
            .ok()
            .and_then(|t| toml::from_str::<ConfigFile>(t).ok())
            .is_some_and(|v| v.schema_version == CONFIG_SCHEMA),
        LAYOUTS_FILE => serde_json::from_slice::<LayoutsFile>(bytes)
            .is_ok_and(|v| v.schema_version == LAYOUTS_SCHEMA),
        ZONES_FILE => serde_json::from_slice::<ZonesFile>(bytes)
            .is_ok_and(|v| v.schema_version == ZONES_SCHEMA),
        EFFECTS_FILE => serde_json::from_slice::<EffectsFile>(bytes)
            .is_ok_and(|v| v.schema_version == EFFECTS_SCHEMA),
        DISPLAYS_FILE => serde_json::from_slice::<DisplaysFile>(bytes)
            .is_ok_and(|v| v.schema_version == DISPLAYS_SCHEMA),
        PERIPHERALS_FILE => serde_json::from_slice::<PeripheralsFile>(bytes)
            .is_ok_and(|v| v.schema_version == PERIPHERALS_SCHEMA),
        LIGHTS_FILE => serde_json::from_slice::<LightsFile>(bytes)
            .is_ok_and(|v| v.schema_version == LIGHTS_SCHEMA),
        SCENES_FILE => serde_json::from_slice::<ScenesFile>(bytes)
            .is_ok_and(|v| v.schema_version == SCENES_SCHEMA),
        STACKS_FILE => serde_json::from_slice::<StackFile>(bytes)
            .is_ok_and(|v| v.schema_version == STACKS_SCHEMA),
        PATTERNS_FILE => serde_json::from_slice::<PatternsFile>(bytes)
            .is_ok_and(|v| v.schema_version == PATTERNS_SCHEMA),
        other => panic!("no parser for {other}"),
    }
}

// ------------------------------------------------------------------- the parse, in memory, whole

/// Every mutation of every file shape, parsed and then run through the code that acts on a
/// parsed document: the settings clamp, the scenes repair, the pattern rules.
#[test]
fn every_mutation_of_a_saved_file_parses_without_panicking() {
    let case = Cell::new(0usize);
    let lights = empty_lights();
    let run = |file: &str, bytes: &[u8]| {
        probe(0x6430_3F00, case.get(), bytes, |input| {
            let text = std::str::from_utf8(input).ok();
            match file {
                CONFIG_FILE => {
                    if let Some(mut config) = text.and_then(|t| toml::from_str::<ConfigFile>(t).ok()) {
                        clamp_settings(&mut config.settings);
                        let _ = &config.white_balance;
                    }
                }
                LAYOUTS_FILE => {
                    if let Ok(file) = serde_json::from_slice::<LayoutsFile>(input) {
                        if file.schema_version == LAYOUTS_SCHEMA {
                            let _ = &file.layouts;
                        }
                    }
                }
                ZONES_FILE => {
                    if let Ok(file) = serde_json::from_slice::<ZonesFile>(input) {
                        let _ = &file.sizes;
                    }
                }
                EFFECTS_FILE => {
                    if let Ok(file) = serde_json::from_slice::<EffectsFile>(input) {
                        let _ = &file;
                    }
                }
                DISPLAYS_FILE => {
                    if let Ok(file) = serde_json::from_slice::<DisplaysFile>(input) {
                        if file.schema_version == DISPLAYS_SCHEMA {
                            let _ = &file.displays;
                        }
                    }
                }
                PERIPHERALS_FILE => {
                    if let Ok(file) = serde_json::from_slice::<PeripheralsFile>(input) {
                        if file.schema_version == PERIPHERALS_SCHEMA {
                            let _ = &file.peripherals;
                        }
                    }
                }
                LIGHTS_FILE => {
                    if let Ok(file) = serde_json::from_slice::<LightsFile>(input) {
                        let _ = &file.lights;
                    }
                }
                SCENES_FILE => {
                    if let Ok(mut scenes) = serde_json::from_slice::<ScenesFile>(input) {
                        if scenes.schema_version == SCENES_SCHEMA {
                            let _ = repair(&mut scenes, &lights);
                        }
                    }
                }
                STACKS_FILE => {
                    if let Ok(file) = serde_json::from_slice::<StackFile>(input) {
                        let _ = &file.stacks;
                    }
                }
                PATTERNS_FILE => {
                    if let Ok(file) = serde_json::from_slice::<PatternsFile>(input) {
                        for pattern in &file.patterns {
                            let _ = validate_pattern(pattern);
                        }
                    }
                }
                other => panic!("no parser for {other}"),
            }
        });
        case.set(case.get() + 1);
    };

    for file in [
        CONFIG_FILE, LAYOUTS_FILE, ZONES_FILE, EFFECTS_FILE, DISPLAYS_FILE, PERIPHERALS_FILE,
        LIGHTS_FILE, SCENES_FILE, STACKS_FILE, PATTERNS_FILE,
    ] {
        let base = valid_file(file);
        // The whole mutation set: every truncation, every single-bit flip, every byte at three
        // extremes. In memory, so it is cheap.
        sampled(&base, 1, 1, &mut |input| run(file, input));
        for seed in SEEDS {
            let mut rng = Rng::new(seed);
            for _ in 0..100 {
                let len = rng.len();
                let bytes = rng.bytes(len);
                run(file, &bytes);
            }
        }
    }
    println!("parse cases: {}", case.get());
    assert!(case.get() > 10_000, "{} parse cases ran", case.get());
}

// ------------------------------------------------------------- the real loaders, on a temp home

/// Runs one file case through `Store::load_from`: write the bytes exactly, load, then assert the
/// file was not written over unless the loader could use it.
///
/// A shape that comes through a `Writer` is rewritten in place (seek, write, truncate): a fresh
/// `fs::write` of a new shape costs about a millisecond here, and the sampled cases still have to
/// fit in seconds. The file's length is the shape's exact length, never padded, so every check is
/// a byte comparison.
struct Cases {
    home: Home,
    cases: usize,
}

impl Cases {
    fn new(tag: &str) -> Self {
        Self { home: Home::new(tag), cases: 0 }
    }

    /// Purges the last case's copies, writes `bytes` exactly, and runs `load`, so every case
    /// starts from one file and no `.corrupt` copy.
    fn prepare(&mut self, file: &str, write: impl FnOnce(&Path)) {
        purge_copies(self.home.path());
        write(&self.home.path().join(file));
    }

    fn finish(&mut self, file: &str, bytes: &[u8], may_repair: bool) {
        check_file(self.home.path(), file, bytes, may_repair, self.cases);
        self.cases += 1;
    }

    fn check(&mut self, file: &str, bytes: &[u8], may_repair: bool) {
        self.prepare(file, |path| std::fs::write(path, bytes).unwrap());
        let case = self.cases;
        probe(0x6430_4000, case, bytes, |_| {
            let _ = Store::load_from(self.home.path());
        });
        self.finish(file, bytes, may_repair);
    }

    fn run_with(&mut self, file: &str, bytes: &[u8], writer: &mut Writer, may_repair: bool) {
        // A repair saves over the file through a temp file and a rename, and a quarantine moves
        // it out from under the handle: take the path again before every case.
        writer.reopen();
        self.prepare(file, |_| writer.put(bytes));
        let case = self.cases;
        probe(0x6430_4000, case, bytes, |_| {
            let _ = Store::load_from(self.home.path());
        });
        self.finish(file, bytes, may_repair);
    }

    /// The same exact-bytes case for a loader that is not the store (stacks, patterns).
    fn check_store(&mut self, file: &str, bytes: &[u8], writer: &mut Writer, load: impl FnOnce(&Path)) {
        writer.reopen();
        self.prepare(file, |_| writer.put(bytes));
        let case = self.cases;
        probe(0x6430_4001, case, bytes, |_| load(self.home.path()));
        self.finish(file, bytes, false);
    }
}

/// The input as hex, bounded so a long case does not print megabytes.
fn hex(bytes: &[u8]) -> String {
    let shown: Vec<String> = bytes.iter().take(200).map(|b| format!("{b:02x}")).collect();
    if bytes.len() > 200 {
        format!("{} ... ({} bytes)", shown.join(" "), bytes.len())
    } else {
        shown.join(" ")
    }
}

/// One file kept open and rewritten in place, at each case's exact length.
struct Writer {
    path: PathBuf,
    file: std::fs::File,
    cap: usize,
}

impl Writer {
    fn new(path: PathBuf, cap: usize) -> Self {
        let file = Self::open(&path);
        Self { path, file, cap: cap.max(1) }
    }

    fn open(path: &Path) -> std::fs::File {
        std::fs::OpenOptions::new().create(true).write(true).read(true).truncate(false).open(path).unwrap()
    }

    fn reopen(&mut self) {
        self.file = Self::open(&self.path);
    }

    fn put(&mut self, bytes: &[u8]) {
        use std::io::{Seek, SeekFrom, Write};
        assert!(bytes.len() <= self.cap, "a case grew past its cap");
        // A quarantined file moves out from under the handle; open the path again.
        if !self.path.exists() {
            self.file = Self::open(&self.path);
        }
        self.file.seek(SeekFrom::Start(0)).unwrap();
        self.file.write_all(bytes).unwrap();
        // The exact length: a shorter shape leaves no tail from the case before it.
        self.file.set_len(bytes.len() as u64).unwrap();
    }
}

/// All truncations of `base`, flips every `flip_stride`-th byte, and random bytes up to the
/// base's length, through the real loader. `may_repair` reads the file back (scenes, lights can
/// be rewritten by their repair during a load).
fn through_the_loader(cases: &mut Cases, file: &str, base: &[u8], may_repair: bool) {
    let cap = base.len().max(1);
    let mut writer = Writer::new(cases.home.path().join(file), cap);
    let mut run = |bytes: &[u8]| cases.run_with(file, bytes, &mut writer, may_repair);
    // Every third truncation, flips every 32nd byte and four random shapes per seed: the full set
    // (every truncation, every bit flip) runs in memory in the test above, and each loader case
    // costs a real write, so this sample keeps every test under two seconds.
    sampled(base, 3, 32, &mut run);
    for seed in SEEDS {
        let mut rng = Rng::new(seed);
        for _ in 0..4 {
            let len = rng.len().min(cap);
            let bytes = rng.bytes(len);
            run(&bytes);
        }
    }
}

/// `config.toml`: every truncation, sampled flips, random bytes, and the text shapes a hand edit
/// makes, through the real load.
#[test]
fn config_toml_load_never_panics_or_overwrites() {
    let mut cases = Cases::new("config");
    let base = valid_file(CONFIG_FILE);
    through_the_loader(&mut cases, CONFIG_FILE, &base, false);
    for shape in toml_shapes(&base) {
        cases.check(CONFIG_FILE, &shape, false);
    }
    println!("config load cases: {}", cases.cases);
    assert!(cases.cases > 200, "{} config cases ran", cases.cases);
}

/// `layouts.json`, `lights.json` and `scenes.json`: the files whose load does work beyond parsing
/// (the layouts migration, the scenes repair, the leftover-light removal).
#[test]
fn scenes_and_lights_load_never_panic_or_overwrite() {
    let mut cases = Cases::new("scenes");
    for (file, may_repair) in
        [(LAYOUTS_FILE, false), (LIGHTS_FILE, true), (SCENES_FILE, true)]
    {
        let base = valid_file(file);
        through_the_loader(&mut cases, file, &base, may_repair);
    }
    println!("scenes load cases: {}", cases.cases);
    assert!(cases.cases > 200, "{} scenes cases ran", cases.cases);
}

/// `zones.json`, `effects.json`, `displays.json` and `peripherals.json`: the small documents.
#[test]
fn simple_store_files_load_never_panic_or_overwrite() {
    let mut cases = Cases::new("simple");
    for file in [ZONES_FILE, EFFECTS_FILE, DISPLAYS_FILE, PERIPHERALS_FILE] {
        let base = valid_file(file);
        through_the_loader(&mut cases, file, &base, false);
    }
    println!("simple load cases: {}", cases.cases);
    assert!(cases.cases > 180, "{} simple cases ran", cases.cases);
}

/// The text shapes every JSON file can take: the schema at 0, 2 and both ends of u32, a BOM,
/// duplicate keys, the wrong type per key, unknown keys, nesting ten thousand deep, a one-megabyte
/// string, huge numbers and a NaN-like float.
#[test]
fn store_text_shapes_never_panic_or_overwrite() {
    let mut cases = Cases::new("shapes");
    for file in [
        LAYOUTS_FILE, ZONES_FILE, EFFECTS_FILE, DISPLAYS_FILE, PERIPHERALS_FILE, LIGHTS_FILE,
        SCENES_FILE,
    ] {
        let base = valid_file(file);
        for shape in json_shapes(&base) {
            // Only the scenes and lights loaders document a repair of a file that parsed.
            cases.check(file, &shape, matches!(file, LIGHTS_FILE | SCENES_FILE));
        }
    }
    cases.check(
        SCENES_FILE,
        br#"{"schema_version":1,"active":"nope","scenes":[]}"#,
        true,
    );
    cases.check(
        LIGHTS_FILE,
        br#"{"schema_version":1,"lights":[{"id":"openrgb:board#z0","device_id":"openrgb:board","zone_index":0,"arrangement":"strip"}],"chains":[]}"#,
        true,
    );
    println!("shape load cases: {}", cases.cases);
}

fn toml_shapes(base: &[u8]) -> Vec<Vec<u8>> {
    let _ = base;
    [
        String::new(),
        "\u{feff}schema_version = 1\n".into(),
        "schema_version = 0\n".into(),
        "schema_version = 1\nschema_version = 1\n".into(),
        "schema_version = 2\n".into(),
        "schema_version = 4294967295\n".into(),
        "schema_version = -1\n".into(),
        "schema_version = 1\nfps = \"thirty\"\n".into(),
        format!("schema_version = 1\nunknown = \"{}\"\n", "x".repeat(1_000_000)),
        format!("schema_version = 1\nfuture = {}", "{a=".repeat(10_000) + "1" + &"}".repeat(10_000)),
        "schema_version = 1\r\nsettings =\r\n { fps = 30 }\r\n".into(),
        "schema_version = 1\nwarmth = 1e999\n".into(),
        "schema_version = 1\nwarmth = nan\n".into(),
        "schema_version = 1\n[".into(),
    ]
    .into_iter()
    .map(String::into_bytes)
    .collect()
}

fn json_shapes(base: &[u8]) -> Vec<Vec<u8>> {
    let base_text = String::from_utf8_lossy(base).into_owned();
    let bump = |version: &str| base_text.replace("\"schema_version\": 1", &format!("\"schema_version\": {version}"));
    [
        String::new(),
        bump("0"),
        bump("2"),
        bump("4294967295"),
        bump("-1"),
        bump("1e999"),
        "\u{feff}".to_string() + &base_text,
        "{\"schema_version\":1,\"schema_version\":0}".into(),
        "{\"schema_version\":\"1\"}".into(),
        "{\"schema_version\":1,\"future\":null}".into(),
        format!("{{\"schema_version\":1,\"future\":\"{}\"}}", "x".repeat(1_000_000)),
        format!("{{\"schema_version\":1,\"future\":{}}}", "[".repeat(10_000) + &"]".repeat(10_000)),
        format!("{{\"schema_version\":1,\"future\":[{}]}}", "1,".repeat(500_000)),
        "{\"schema_version\":1}\r\n".into(),
        "{\"schema_version\":1,\"future\":1e999}".into(),
        "{\"schema_version\":1,\"future\":[NaN]}".into(),
        "{\"schema_version\":1".into(),
    ]
    .into_iter()
    .map(String::into_bytes)
    .collect()
}

// ------------------------------------------------------------------- stacks, patterns, bundles

/// The stack and pattern stores: reload never panics and never moves a file it did not quarantine.
#[test]
fn stack_and_pattern_reload_never_panic_or_overwrite() {
    let mut cases = Cases::new("stores");
    let stack = json(&StackFile { schema_version: STACKS_SCHEMA, stacks: Vec::new() , extra: Default::default() });
    let pattern = json(&PatternsFile {
        schema_version: PATTERNS_SCHEMA,
        patterns: vec![Pattern {
            id: "pattern:Solid".into(),
            rev: 0,
            built_on: BuiltOn { led_count: 4, arrangement: Arrangement::Ring, grid: None , extra: Default::default() },
            frames: vec![Frame {
                colors: vec![Rgb8 { r: 1, g: 2, b: 3 }; 4],
                hold: 0,
                transition: None,
                extra: Default::default(),
            }],
            motion: Motion::none(),
            playback: None,
            extra: Default::default(),
        }],
        extra: Default::default(),
    });
    for (file, base) in [(STACKS_FILE, stack), (PATTERNS_FILE, pattern)] {
        let cap = base.len().max(1);
        let mut writer = Writer::new(cases.home.path().join(file), cap);
        let mut run = |bytes: &[u8]| {
            cases.check_store(file, bytes, &mut writer, |home| match file {
                STACKS_FILE => Stacks::new(home).reload_with(&KnownEffects::default()),
                PATTERNS_FILE => Patterns::new(home).reload(),
                other => panic!("no store for {other}"),
            });
        };
        // Every third truncation, flips every 96th byte and two random shapes per seed: the full
        // set runs in memory in the test above, and this is the case set that must stay under two
        // seconds.
        sampled(&base, 3, 96, &mut run);
        for seed in SEEDS {
            let mut rng = Rng::new(seed);
            for _ in 0..2 {
                let len = rng.len().min(cap);
                let bytes = rng.bytes(len);
                run(&bytes);
            }
        }
    }
    println!("stack/pattern load cases: {}", cases.cases);
    assert!(cases.cases > 180, "{} store cases ran", cases.cases);
}

/// The config import reader: `read_bundle` parses a JSON file and validates every part.
#[test]
fn bundle_import_reader_never_panics() {
    let home = Home::new("bundle");
    let path = home.path().join("bundle.json");
    let base = serde_json::to_vec(&ExportBundle {
        schema_version: EXPORT_SCHEMA,
        exported_at: "2026-01-01T00:00:00Z".into(),
        app_version: "0.21.2".into(),
        settings: Settings::default(),
        layouts: LayoutsFile {
            schema_version: LAYOUTS_SCHEMA,
            active: "default".into(),
            layouts: Vec::new(),
        },
        zones: ZonesFile { schema_version: ZONES_SCHEMA, ..Default::default() },
        effects: EffectsFile { schema_version: EFFECTS_SCHEMA, ..Default::default() },
        fans: canvas_proto::config::FansFile::default(),
        displays: Vec::new(),
        stacks: Vec::new(),
        lights: None,
        scenes: None,
        patterns: Vec::new(),
    })
    .unwrap();
    let mut writer = Writer::new(path.clone(), base.len().max(4096));
    let cases = std::cell::Cell::new(0usize);
    let mut run = |bytes: &[u8]| {
        writer.put(bytes);
        let case = cases.get();
        probe(0x6430_4002, case, bytes, |_| {
            let _ = read_bundle(&path);
        });
        // The bundle reader only reads: its input file holds exactly the bytes it was given.
        assert_eq!(
            std::fs::read(&path).ok().as_deref(),
            Some(bytes),
            "case {case}: read_bundle changed its input"
        );
        cases.set(case + 1);
    };
    // Every fourth truncation, flips every 64th byte, random bytes: the component files are
    // fuzzed on their own, this is the reader over them.
    sampled(&base, 4, 64, &mut |input| run(input));
    for seed in SEEDS {
        let mut rng = Rng::new(seed);
        for _ in 0..10 {
            let len = rng.len().min(base.len());
            let bytes = rng.bytes(len);
            run(&bytes);
        }
    }
    // Every part at the wrong type, one at a time.
    let valid: serde_json::Value = serde_json::from_slice(&base).unwrap();
    for (key, value) in [
        ("schema_version", serde_json::json!(2)),
        ("settings", serde_json::json!(null)),
        ("fans", serde_json::json!([])),
        ("layouts", serde_json::json!("x")),
        ("zones", serde_json::json!({})),
        ("effects", serde_json::json!([])),
        ("lights", serde_json::json!({})),
        ("scenes", serde_json::json!({"schema_version":1,"active":"x","scenes":[]})),
        ("patterns", serde_json::json!({})),
        ("displays", serde_json::json!([1,2])),
        ("stacks", serde_json::json!([1])),
    ] {
        let mut changed = valid.clone();
        changed[key] = value;
        run(&serde_json::to_vec(&changed).unwrap());
    }
    // One-megabyte strings and layers of nesting in parts the reader validates.
    for shape in [
        format!("{{\"schema_version\":1,\"exported_at\":\"{}\"}}", "x".repeat(1_000_000)),
        format!("{{\"schema_version\":1,\"future\":{}}}", "[".repeat(10_000)),
    ] {
        std::fs::write(&path, &shape).unwrap();
        probe(0x6430_4003, cases.get(), shape.as_bytes(), |_| {
            let _ = read_bundle(&path);
        });
        assert_eq!(
            std::fs::read(&path).ok().as_deref(),
            Some(shape.as_bytes()),
            "read_bundle changed its input"
        );
        cases.set(cases.get() + 1);
    }
    println!("bundle cases: {}", cases.get());
}
