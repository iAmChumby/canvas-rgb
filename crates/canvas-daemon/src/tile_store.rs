//! Finished thumbnails kept on disk (#716), so a daemon start renders only what changed.
//!
//! One file per effect, `thumbnails\<hash of the id>.tile` under the daemon's user directory:
//! a magic, the key the tile was rendered under, a checksum and the tile body. A file is used
//! only when all of it matches; anything else is a normal render, and the render replaces it.
//!
//! **What the key covers.** The caller's material (the effect's id, its whole schema and, for an
//! HTML effect, its source), the frame size and count, and the renderer: the program itself, by
//! its version, size and modification time. There is no renderer number to bump by hand: the
//! render code, the built-in effects and every library they draw with are compiled into that
//! file, so any change to them is a different key.
//!
//! Every failure here is a log line and nothing else.

use crate::thumbnail::{FRAMES, HEIGHT, WIDTH};
use crate::user_effects::source_hash;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The folder, under the daemon's user directory.
pub const DIR: &str = "thumbnails";
/// The most tiles kept. The oldest written go first. A tile is 184 KB, so this is 47 MB at most.
const KEEP: usize = 256;
const MAGIC: &[u8; 8] = b"CRGBTIL1";
const EXTENSION: &str = "tile";
/// The magic, the key and the body's checksum.
const HEADER_LEN: usize = 8 + 16 + 16;
const BODY_LEN: usize = 6 + WIDTH as usize * HEIGHT as usize * FRAMES as usize * 3;

/// True when an HTML effect's source may read the PC's clock, so two renders of it can differ
/// and its tile must not be kept.
///
/// The runtime moves `Date.now()` onto the effect's own clock, and nothing else: `new Date()`
/// and `Date()` answer the time of day. So any `Date` but `Date.now` counts, also in a comment
/// or inside a longer name: a false match only costs a render.
pub fn reads_the_wall_clock(source: &str) -> bool {
    source.match_indices("Date").any(|(at, word)| !source[at + word.len()..].starts_with(".now"))
}

/// The tiles of one folder, for one build of the renderer.
pub struct TileStore {
    dir: PathBuf,
    renderer: String,
}

impl TileStore {
    /// The store in `dir` for the running program. `None` when the program's own file cannot be
    /// read: without it a tile from another build could not be told apart.
    pub fn for_this_build(dir: PathBuf) -> Option<Self> {
        let stamp = std::env::current_exe().and_then(std::fs::metadata).and_then(|m| Ok((m.len(), m.modified()?)));
        match stamp {
            Ok((len, modified)) => {
                let modified = modified.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
                let renderer = format!("{} {len} {}", env!("CARGO_PKG_VERSION"), modified.as_nanos());
                Some(Self { dir, renderer })
            }
            Err(error) => {
                tracing::warn!(%error, "thumbnails are not kept: the program's own file cannot be read");
                None
            }
        }
    }

    /// The key of a tile whose effect is described by `material`.
    pub fn key(&self, material: &str) -> String {
        source_hash(&format!("{}\n{WIDTH}x{HEIGHT}x{FRAMES}\n{material}", self.renderer))
    }

    fn path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{}.{EXTENSION}", source_hash(id)))
    }

    /// The tile of `id` rendered under `key`, if a whole one is on disk.
    pub fn load(&self, id: &str, key: &str) -> Option<Vec<u8>> {
        let path = self.path(id);
        let mut bytes = match crate::paths::read_checked(&path) {
            Ok(Some(bytes)) => bytes,
            Ok(None) => {
                tracing::debug!(effect = %id, "no kept thumbnail");
                return None;
            }
            Err(error) => {
                tracing::warn!(effect = %id, path = %path.display(), %error, "the kept thumbnail cannot be read; rendering it");
                return None;
            }
        };
        let whole = bytes.len() == HEADER_LEN + BODY_LEN
            && bytes.starts_with(MAGIC)
            && bytes[24..HEADER_LEN] == *checksum(&bytes[HEADER_LEN..]).as_bytes();
        if !whole {
            tracing::warn!(effect = %id, path = %path.display(), "the kept thumbnail is damaged; rendering it");
            return None;
        }
        if bytes[8..24] != *key.as_bytes() {
            tracing::debug!(effect = %id, "the kept thumbnail is of an older effect or program");
            return None;
        }
        Some(bytes.split_off(HEADER_LEN))
    }

    /// Keeps a finished tile, in place of the effect's older one.
    pub fn save(&self, id: &str, key: &str, body: &[u8]) {
        let path = self.path(id);
        let mut bytes = Vec::with_capacity(HEADER_LEN + body.len());
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(key.as_bytes());
        bytes.extend_from_slice(checksum(body).as_bytes());
        bytes.extend_from_slice(body);
        match crate::storage::write_atomic(&path, &bytes) {
            Ok(()) => prune(&self.dir, KEEP),
            Err(error) => {
                tracing::warn!(effect = %id, path = %path.display(), %error, "the thumbnail could not be kept");
            }
        }
    }
}

fn checksum(body: &[u8]) -> String {
    format!("{:016x}", crate::user_effects::fnv1a(body))
}

/// True for a name [`TileStore`] writes: 16 hex digits and the extension.
fn is_tile_name(name: &str) -> bool {
    name.split_once('.').is_some_and(|(stem, extension)| {
        extension == EXTENSION && stem.len() == 16 && stem.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

/// Deletes the oldest tiles past `keep`. Only plain files with a name this module writes.
fn prune(dir: &Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut tiles: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter(|entry| entry.file_name().to_str().is_some_and(is_tile_name))
        .filter_map(|entry| {
            let metadata = entry.metadata().ok()?;
            metadata.is_file().then(|| (metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH), entry.path()))
        })
        .collect();
    if tiles.len() <= keep {
        return;
    }
    tiles.sort();
    let extra = tiles.len() - keep;
    for (_, path) in tiles.into_iter().take(extra) {
        if let Err(error) = std::fs::remove_file(&path) {
            tracing::warn!(path = %path.display(), %error, "an old thumbnail could not be removed");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("canvas-rgb-tile-store-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the folder is created");
        dir
    }

    #[test]
    fn only_date_now_is_on_the_effects_clock() {
        for clock in ["new Date().getHours()", "Date()", "new Date;", "const D = Date; new D()"] {
            assert!(reads_the_wall_clock(clock), "{clock}");
        }
        for steady in ["Date.now() / 1000", "performance.now()", "update(dt)"] {
            assert!(!reads_the_wall_clock(steady), "{steady}");
        }
    }

    #[test]
    fn a_tile_from_another_renderer_is_not_used() {
        let dir = folder("renderer");
        let old = TileStore { dir: dir.clone(), renderer: "0.1.0 100 1".into() };
        let new = TileStore { dir: dir.clone(), renderer: "0.1.0 100 2".into() };
        let body = vec![7; BODY_LEN];
        old.save("solid", &old.key("m"), &body);
        assert_eq!(old.load("solid", &old.key("m")), Some(body));
        assert_eq!(new.load("solid", &new.key("m")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pruning_removes_the_oldest_tiles_and_nothing_else() {
        let dir = folder("prune");
        let others = ["notes.txt", "mine.tile", "0123456789abcdef.tile.bak"];
        for name in others {
            std::fs::write(dir.join(name), b"x").expect("written");
        }
        let at = |seconds| SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
        for n in 1..=4u64 {
            let path = dir.join(format!("{n:016x}.tile"));
            std::fs::write(&path, b"x").expect("written");
            let file = std::fs::File::options().write(true).open(&path).expect("opened");
            file.set_modified(at(n)).expect("dated");
        }
        prune(&dir, 2);
        let mut left: Vec<String> = std::fs::read_dir(&dir)
            .expect("read")
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        let mut expected: Vec<String> = others.iter().map(|s| s.to_string()).collect();
        expected.extend(["0000000000000003.tile".into(), "0000000000000004.tile".into()]);
        expected.sort();
        assert_eq!(left, expected);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
