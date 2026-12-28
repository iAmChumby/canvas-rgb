//! Atomic file writes, `fans.toml` (the only config this service writes) and the
//! crash-restore record `bios-state.json`.

use canvas_proto::config::{FansFile, FANS_SCHEMA};
use canvas_proto::fan_boards::normalize_board;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("io on {path}: {source}")]
    Io { path: PathBuf, #[source] source: std::io::Error },
    #[error("cannot parse {path}: {message}")]
    Parse { path: PathBuf, message: String },
    #[error("{path} has schema_version {found}, expected {expected}")]
    Schema { path: PathBuf, found: u32, expected: u32 },
    #[error("cannot encode {0}: {1}")]
    Encode(&'static str, String),
    #[error("{path} is left as it is: {why}")]
    Refused { path: PathBuf, why: String },
}

fn io_err(path: &Path) -> impl FnOnce(std::io::Error) -> StoreError + '_ {
    move |source| StoreError::Io { path: path.to_path_buf(), source }
}

/// The schema a TOML file names when it is above `expected`. Read before the typed parse: a newer
/// file may hold shapes this build cannot parse, and it must not be treated as damaged (#1103).
fn newer_schema(text: &str, expected: u32) -> Option<u32> {
    let value = toml::from_str::<toml::Value>(text).ok()?;
    let found = value.get("schema_version")?.as_integer()?;
    (found > i64::from(expected)).then(|| u32::try_from(found).unwrap_or(u32::MAX))
}

/// Writes `bytes` to a temp file in the same directory, flushes it, then renames it over
/// `path`. A reader sees the old file or the new one, never a partial write.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), StoreError> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir).map_err(io_err(dir))?;
    let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = path.with_file_name(format!("{file_name}.tmp"));
    {
        let mut file = fs::File::create(&tmp).map_err(io_err(&tmp))?;
        file.write_all(bytes).map_err(io_err(&tmp))?;
        file.sync_all().map_err(io_err(&tmp))?;
    }
    fs::rename(&tmp, path).map_err(io_err(path))
}

/// Copies a file the service could not use beside itself, as `<name>.corrupt`, then
/// `<name>.corrupt.1`, `.2`, and so on. The first free name wins, so an earlier copy is never
/// overwritten. The original file is left exactly where it is: the service never deletes or
/// renames anything under its home (#627). The copy goes through [`write_atomic`], so the
/// service (SYSTEM) creates it inside the secured home with the same inherited ACL as its other
/// files.
pub fn set_aside(path: &Path) -> Result<PathBuf, StoreError> {
    let bytes = fs::read(path).map_err(io_err(path))?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "file".into());
    for copy in 0u32..100 {
        let target = path.with_file_name(if copy == 0 {
            format!("{name}.corrupt")
        } else {
            format!("{name}.corrupt.{copy}")
        });
        if target.exists() {
            // The same bytes were set aside before (a restart with the file still unfixed): that
            // copy already keeps them, so no new copy is made and restarts never use up the names.
            if fs::read(&target).is_ok_and(|kept| kept == bytes) {
                return Ok(target);
            }
            continue;
        }
        write_atomic(&target, &bytes)?;
        return Ok(target);
    }
    Err(StoreError::Refused {
        path: path.to_path_buf(),
        why: "no free .corrupt name beside it".into(),
    })
}

/// Reads `fans.toml`. `Ok(None)` when the file does not exist yet.
pub fn load_fans(path: &Path) -> Result<Option<FansFile>, StoreError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(StoreError::Io { path: path.to_path_buf(), source }),
    };
    if let Some(found) = newer_schema(&text, FANS_SCHEMA) {
        return Err(StoreError::Schema { path: path.to_path_buf(), found, expected: FANS_SCHEMA });
    }
    let file: FansFile = toml::from_str(&text)
        .map_err(|e| StoreError::Parse { path: path.to_path_buf(), message: e.to_string() })?;
    if file.schema_version != FANS_SCHEMA {
        return Err(StoreError::Schema {
            path: path.to_path_buf(),
            found: file.schema_version,
            expected: FANS_SCHEMA,
        });
    }
    Ok(Some(file))
}

pub fn save_fans(path: &Path, file: &FansFile) -> Result<(), StoreError> {
    let text = toml::to_string_pretty(file).map_err(|e| StoreError::Encode("fans.toml", e.to_string()))?;
    write_atomic(path, text.as_bytes())
}

pub const CHIP_SCHEMA: u32 = 1;

/// `chip.toml`: what this PC's owner and the fan test saved about the fan chip. Which headers
/// may be written follows the board's name and `tested` (#1145); `confirmed_map` is kept for
/// older versions and unlocks nothing here. Also carries the per-header overrides for issue #128.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChipState {
    pub schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmed_map: Option<String>,
    /// Per-header `available` overrides for issue #128: `true` says "show anyway" (the header
    /// is treated as present whatever the per-board table says), `false` says "not on my
    /// board" (the header is treated as absent). A header with no entry follows the table.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub header_overrides: BTreeMap<String, bool>,
    /// Issue #925: the owner turned on control of the graphics fans with no motherboard fan
    /// chip. Missing means off.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub gpu_fans_without_board: bool,
    /// Issue #1145: the headers that passed the fan test, and the board they passed on.
    /// `confirmed_map` unlocks nothing here, and this field is unknown to older versions, so
    /// going back to one unlocks nothing that the test found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tested: Option<TestedBoard>,
}

/// What the fan test found on one board (#1145).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestedBoard {
    /// The board's name, as [`canvas_proto::fan_boards::normalize_board`] writes it.
    pub board: String,
    /// The header ids that passed. Empty when none did.
    pub headers: BTreeSet<String>,
    /// The BIOS the test ran on. A result stands for that one only.
    #[serde(default)]
    pub bios_version: String,
    /// Version of the header-to-register table the test ran with. Another version asks for a new
    /// test; `app_version` is kept for information only and never compared.
    #[serde(default)]
    pub map_version: u32,
    pub app_version: String,
    pub at_ms: u64,
}

impl TestedBoard {
    /// Whether this result is about the board, BIOS and register-table version named here.
    pub fn stands_for(&self, board: Option<&str>, bios_version: Option<&str>, map_version: u32) -> bool {
        board.is_some_and(|board| normalize_board(&self.board) == normalize_board(board))
            && !self.bios_version.is_empty()
            && bios_version == Some(self.bios_version.as_str())
            && map_version != 0
            && self.map_version == map_version
    }
}

impl ChipState {
    pub fn unconfirmed() -> Self {
        Self { schema_version: CHIP_SCHEMA, confirmed_map: None, header_overrides: BTreeMap::new(), gpu_fans_without_board: false, tested: None }
    }

    pub fn confirmed(map: &str) -> Self {
        Self { schema_version: CHIP_SCHEMA, confirmed_map: Some(map.to_string()), header_overrides: BTreeMap::new(), gpu_fans_without_board: false, tested: None }
    }
}

/// Reads `chip.toml`. A missing file is unconfirmed.
pub fn load_chip_state(path: &Path) -> Result<ChipState, StoreError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(ChipState::unconfirmed()),
        Err(source) => return Err(StoreError::Io { path: path.to_path_buf(), source }),
    };
    if let Some(found) = newer_schema(&text, CHIP_SCHEMA) {
        return Err(StoreError::Schema { path: path.to_path_buf(), found, expected: CHIP_SCHEMA });
    }
    let state: ChipState = toml::from_str(&text)
        .map_err(|e| StoreError::Parse { path: path.to_path_buf(), message: e.to_string() })?;
    if state.schema_version != CHIP_SCHEMA {
        return Err(StoreError::Schema {
            path: path.to_path_buf(),
            found: state.schema_version,
            expected: CHIP_SCHEMA,
        });
    }
    Ok(state)
}

pub fn save_chip_state(path: &Path, state: &ChipState) -> Result<(), StoreError> {
    let text = toml::to_string_pretty(state).map_err(|e| StoreError::Encode("chip.toml", e.to_string()))?;
    write_atomic(path, text.as_bytes())
}

/// One header's state before this service first took it off BIOS control.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedHeader {
    /// The chip's manual-mode bit before the first manual write.
    pub manual: bool,
    /// Duty the chip reported then, if it could be read.
    pub duty_percent: Option<u8>,
}

/// `bios-state.json`: written before any manual write, so a restarted service knows which
/// headers it had taken over. Removed once every header is back on BIOS.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BiosState {
    /// The board's name when the headers were taken. Absent in a record from an older version.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<String>,
    pub headers: BTreeMap<String, SavedHeader>,
}

pub fn load_bios_state(path: &Path) -> Result<BiosState, StoreError> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|e| StoreError::Parse { path: path.to_path_buf(), message: e.to_string() }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BiosState::default()),
        Err(source) => Err(StoreError::Io { path: path.to_path_buf(), source }),
    }
}

pub fn save_bios_state(path: &Path, state: &BiosState) -> Result<(), StoreError> {
    let bytes = serde_json::to_vec_pretty(state).map_err(|e| StoreError::Encode("bios-state.json", e.to_string()))?;
    write_atomic(path, &bytes)
}

pub fn remove_bios_state(path: &Path) -> Result<(), StoreError> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(StoreError::Io { path: path.to_path_buf(), source }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_copy_does_not_overwrite_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fans.toml");
        fs::write(&path, b"first").unwrap();
        let first = set_aside(&path).unwrap();
        assert_eq!(fs::read(&first).unwrap(), b"first");
        fs::write(&path, b"second").unwrap();
        let second = set_aside(&path).unwrap();
        assert_eq!(first.file_name().unwrap(), "fans.toml.corrupt");
        assert_eq!(second.file_name().unwrap(), "fans.toml.corrupt.1");
        assert_eq!(fs::read(&second).unwrap(), b"second");
        assert_eq!(fs::read(&first).unwrap(), b"first", "the earlier copy is kept");
        assert_eq!(fs::read(&path).unwrap(), b"second", "the original is left where it is");
    }

    #[test]
    fn restarts_with_the_same_bytes_make_no_new_copies() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fans.toml");
        fs::write(&path, b"broken").unwrap();
        for _ in 0..150 {
            let copy = set_aside(&path).expect("the same bytes reuse their copy, so the names never run out");
            assert_eq!(copy.file_name().unwrap(), "fans.toml.corrupt");
        }
        assert!(!dir.path().join("fans.toml.corrupt.1").exists(), "no second copy of the same bytes");
    }
}

/// Seeded, bounded fuzz tests for the two TOML files this service decodes from disk (#643):
/// `fans.toml` and `chip.toml`. No dependency: a fixed SplitMix64 and four fixed seeds. The
/// property: a load answers `Ok` or `Err`, never panics, and never changes the file's bytes.
#[cfg(test)]
mod fuzz {
    use super::*;

    const SEEDS: [u64; 4] = [0x0643_7001, 0x0643_7002, 0x0643_7003, 0x0643_7004];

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
            const BOUNDS: [usize; 12] = [0, 1, 2, 3, 4, 8, 16, 64, 256, 1024, 4096, 65536];
            if self.below(3) == 0 {
                return BOUNDS[self.below(BOUNDS.len())];
            }
            self.below(3000)
        }
    }

    fn probe(seed: u64, input: &[u8], case: impl FnOnce()) {
        if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(case)) {
            let message = payload
                .downcast_ref::<&str>()
                .map(|s| (*s).to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "a panic with no text".into());
            let shown: Vec<String> = input.iter().take(200).map(|b| format!("{b:02x}")).collect();
            panic!("fuzz case panicked: seed {seed:#x}, {} bytes: {message}\ninput: {}", input.len(), shown.join(" "));
        }
    }

    /// Every truncation, every `stride`-th byte's eight flips and its three byte values.
    fn variants(base: &[u8], stride: usize, f: &mut impl FnMut(&[u8])) {
        f(base);
        for len in 0..base.len() {
            f(&base[..len]);
        }
        for at in (0..base.len()).step_by(stride) {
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

    /// The text a hand edit or a future version writes into either file.
    fn shapes(first_key: &str) -> Vec<Vec<u8>> {
        let mut out: Vec<Vec<u8>> = [
            String::new(),
            "\u{feff}schema_version = 1\n".into(),
            "schema_version = 0\n".into(),
            "schema_version = 2\n".into(),
            "schema_version = 4294967295\n".into(),
            "schema_version = -1\n".into(),
            "schema_version = 1\nschema_version = 1\n".into(),
            format!("schema_version = 1\n{first_key} = \"text\"\n"),
            format!("schema_version = 1\n{first_key} = 999999999999999999999\n"),
            format!("schema_version = 1\n{first_key} = -1\n"),
            format!("schema_version = 1\n{first_key} = 1e999\n"),
            format!("schema_version = 1\n{first_key} = nan\n"),
            "schema_version = 1\r\nunknown = [1, 2, 3]\r\n".into(),
            format!("schema_version = 1\nfuture = {}", "{a=".repeat(10_000) + "1" + &"}".repeat(10_000)),
            format!("schema_version = 1\nunknown = \"{}\"\n", "x".repeat(1_000_000)),
            "schema_version = 1\n[".into(),
        ]
        .into_iter()
        .map(String::into_bytes)
        .collect();
        out.push(vec![0xff, 0xfe, 0x7b, 0x7d]);
        out
    }

    fn run(path: &Path, load: &dyn Fn(&Path), base: &[u8], first_key: &str) {
        let mut check = |bytes: &[u8]| {
            fs::write(path, bytes).unwrap();
            probe(0x6430_7000, bytes, || load(path));
            assert_eq!(fs::read(path).unwrap(), bytes, "a load changed the file");
        };
        variants(base, 16, &mut check);
        for seed in SEEDS {
            let mut rng = Rng::new(seed);
            for _ in 0..10 {
                let len = rng.len();
                let bytes = rng.bytes(len);
                check(&bytes);
            }
        }
        for shape in shapes(first_key) {
            check(&shape);
        }
        println!(
            "{first_key}: {} cases ({} byte base)",
            1 + base.len() + base.len().div_ceil(16) * 11 + 4 * 10 + shapes(first_key).len(),
            base.len()
        );
    }

    #[test]
    fn fans_toml_load_never_panics_or_rewrites() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fans.toml");
        let base = toml::to_string_pretty(&FansFile::default()).unwrap().into_bytes();
        run(&path, &|path| {
            let _ = load_fans(path);
        }, &base, "floor_percent");
    }

    #[test]
    fn chip_toml_load_never_panics_or_rewrites() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chip.toml");
        let base = toml::to_string_pretty(&ChipState::unconfirmed()).unwrap().into_bytes();
        run(&path, &|path| {
            let _ = load_chip_state(path);
        }, &base, "confirmed_map");
    }
}
