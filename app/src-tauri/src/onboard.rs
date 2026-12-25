//! When the tray opens the editor for the onboarding.
//!
//! Two paths open the window:
//!
//! - **`--onboard`** (the installer's launch, also through the single-instance callback): open
//!   at once, without waiting for a poll. It does not count toward the auto-open limit.
//! - **A poll** that reports `onboarding_complete == false`: open once per tray run, and only
//!   while the tray's own counter is below [`AUTO_OPEN_LIMIT`]. Each such open adds one to the
//!   counter, a small file in the tray's app-data folder.

use std::path::{Path, PathBuf};

/// The command-line flag the installer passes.
pub const ONBOARD_ARG: &str = "--onboard";

/// How many times the poll may open the window by itself, over all tray runs.
pub const AUTO_OPEN_LIMIT: u32 = 3;

/// True when the arguments hold `--onboard`.
pub fn has_onboard_arg<S: AsRef<str>>(args: &[S]) -> bool {
    args.iter().any(|a| a.as_ref() == ONBOARD_ARG)
}

/// `%LOCALAPPDATA%\canvas-rgb\tray\`: the tray's own folder.
pub fn tray_data_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(canvas_proto::consts::APP_NAME)
        .join("tray")
}

fn counter_path(dir: &Path) -> PathBuf {
    dir.join("onboard-auto-opens")
}

/// What the auto-open counter file says. A missing file means zero opens so far; one that cannot
/// be read or does not hold a number is damaged: its bytes are left alone and it does not count
/// as zero (#638, #909, #926).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Counter {
    Missing,
    Count(u32),
    Damaged,
}

impl Counter {
    /// Whether the poll may still open the editor by itself.
    pub fn allows_open(self) -> bool {
        match self {
            Counter::Missing => true,
            Counter::Count(n) => n < AUTO_OPEN_LIMIT,
            Counter::Damaged => false,
        }
    }
}

/// Reads the counter. A missing file is [`Counter::Missing`]; one that cannot be read, or holds
/// bytes that are not a number, is [`Counter::Damaged`] and keeps its bytes.
pub fn read_auto_open_count(dir: &Path) -> Counter {
    match std::fs::read(counter_path(dir)) {
        Ok(bytes) => match parse_count(&bytes) {
            Some(n) => Counter::Count(n),
            None => Counter::Damaged,
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Counter::Missing,
        Err(_) => Counter::Damaged,
    }
}

/// The count in a file that read fine. Bytes that are not a number are damage, not zero.
/// A byte-order mark in front of the number reads fine.
fn parse_count(bytes: &[u8]) -> Option<u32> {
    let text = String::from_utf8(bytes.to_vec()).ok()?;
    text.trim_start_matches('\u{FEFF}').trim().parse().ok()
}

/// How a bump of the auto-open counter ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bumped {
    /// The counter was readable and now holds this value.
    Count(u32),
    /// The counter exists but could not be read or does not hold a number: it was left as it is.
    Unreadable,
}

/// Adds one to the counter and returns the new value. A counter that exists but cannot be read or
/// parsed is not 0: its bytes are left as they are and the write is skipped (#638, #926).
pub fn bump_auto_open_count(dir: &Path) -> std::io::Result<Bumped> {
    let path = counter_path(dir);
    let current: u32 = match read_auto_open_count(dir) {
        Counter::Missing => 0,
        Counter::Count(n) => n,
        Counter::Damaged => {
            crate::log::append(&format!(
                "onboarding: {} could not be read as a number; not counting this open",
                path.display()
            ));
            return Ok(Bumped::Unreadable);
        }
    };
    let next = current.saturating_add(1);
    std::fs::create_dir_all(dir)?;
    std::fs::write(&path, next.to_string())?;
    Ok(Bumped::Count(next))
}

/// The poll rule: the daemon answered, onboarding is not complete, this run has not opened
/// the window yet, and the counter allows another automatic open.
pub fn should_auto_open(
    daemon: bool,
    onboarding_complete: bool,
    opened_this_run: bool,
    counter: Counter,
) -> bool {
    daemon && !onboarding_complete && !opened_this_run && counter.allows_open()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("canvas-tray-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_flag_is_found_among_the_arguments() {
        assert!(has_onboard_arg(&["canvas-rgb.exe", "--onboard"]));
        assert!(!has_onboard_arg(&["canvas-rgb.exe"]));
        assert!(!has_onboard_arg(&["canvas-rgb.exe", "--onboarding"]));
    }

    #[test]
    fn the_counter_starts_at_zero_and_counts_up() {
        let dir = temp_dir("count");
        assert_eq!(read_auto_open_count(&dir), Counter::Missing);
        assert_eq!(bump_auto_open_count(&dir).unwrap(), Bumped::Count(1));
        assert_eq!(bump_auto_open_count(&dir).unwrap(), Bumped::Count(2));
        assert_eq!(read_auto_open_count(&dir), Counter::Count(2));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_or_garbled_counter_does_not_open_and_keeps_its_bytes() {
        let dir = temp_dir("garbled-open");
        std::fs::create_dir_all(&dir).unwrap();
        for damaged in [&b"not a number"[..], &[0xFF, 0xFE, 0x00][..]] {
            std::fs::write(counter_path(&dir), damaged).unwrap();
            assert_eq!(read_auto_open_count(&dir), Counter::Damaged);
            assert!(
                !should_auto_open(true, false, false, read_auto_open_count(&dir)),
                "a damaged counter must not open the editor"
            );
            assert_eq!(bump_auto_open_count(&dir).unwrap(), Bumped::Unreadable);
            assert_eq!(std::fs::read(counter_path(&dir)).unwrap(), damaged, "the bytes stay");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #909: a byte-order mark in front of the number reads fine; damaged bytes are not counted.
    #[test]
    fn a_byte_order_mark_reads_and_non_text_bytes_stay_damaged_909() {
        let dir = temp_dir("non-text-counter");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(counter_path(&dir), [0xFF, 0xFE, 0x00]).unwrap();
        assert_eq!(read_auto_open_count(&dir), Counter::Damaged);
        assert_eq!(bump_auto_open_count(&dir).unwrap(), Bumped::Unreadable);
        assert_eq!(std::fs::read(counter_path(&dir)).unwrap(), [0xFF, 0xFE, 0x00]);
        std::fs::write(counter_path(&dir), b"\xEF\xBB\xBF2").unwrap();
        assert_eq!(read_auto_open_count(&dir), Counter::Count(2));
        assert_eq!(bump_auto_open_count(&dir).unwrap(), Bumped::Count(3));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #638: a counter that exists but cannot be read is not 0: a bump must not write 1 over it.
    /// The file is held so that reads fail while a write still goes through (the share mode
    /// allows write only), which is the one way to show the overwrite on Windows.
    #[cfg(windows)]
    #[test]
    fn an_unreadable_counter_is_not_written_over_638() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_WRITE: u32 = 2;
        let dir = temp_dir("unreadable-counter");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(counter_path(&dir), "2").unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_WRITE)
            .open(counter_path(&dir))
            .unwrap();
        assert_eq!(read_auto_open_count(&dir), Counter::Damaged);
        assert!(!should_auto_open(true, false, false, read_auto_open_count(&dir)));
        let bumped = bump_auto_open_count(&dir);
        drop(held);
        assert_eq!(bumped.unwrap(), Bumped::Unreadable, "the run keeps the default count, with no write");
        assert_eq!(std::fs::read_to_string(counter_path(&dir)).unwrap(), "2", "the counter keeps its bytes");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_poll_opens_only_on_the_first_three_runs() {
        assert!(should_auto_open(true, false, false, Counter::Missing));
        assert!(should_auto_open(true, false, false, Counter::Count(2)));
        assert!(!should_auto_open(true, false, false, Counter::Count(3)), "the fourth run never opens");
        assert!(!should_auto_open(true, false, false, Counter::Damaged), "damage never opens");
    }

    #[test]
    fn the_poll_waits_for_the_daemon_and_respects_complete_and_once_per_run() {
        assert!(!should_auto_open(false, false, false, Counter::Missing), "no daemon answer yet");
        assert!(!should_auto_open(true, true, false, Counter::Missing), "onboarding is complete");
        assert!(!should_auto_open(true, false, true, Counter::Missing), "already opened this run");
    }
}
