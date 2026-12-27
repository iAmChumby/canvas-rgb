//! Notes in `Status.faults` (#580, #909): the words the daemon sends, their dismissal keys, and
//! when a key is cleared. One place owns all three so the editor never has to guess which note a
//! key belongs to.
//!
//! A note is built only from a definite bad state (R3): OpenRGB `Down`, an NCT open that was tried
//! and returned a problem, or a saved file that could not be read at load and was copied aside
//! before defaults took its place. Connecting, unknown and unchecked states are silent. A
//! dismissed note stays in `Status.faults` (R14) so the strip still counts it; only the page notes
//! and the expanded popover details hide.

use canvas_proto::api::{Fault, FaultKind, LinkState};
use canvas_proto::fans::{ChipProblem, FansStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::state::App;

/// A 64-bit FNV-1a hash of some text: a stable key that does not depend on the build. Moved here
/// from `agent_run` (R7) so a note's key and a run's copy name use the same rule.
pub fn fnv1a(text: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// The wire code of a kind. Explicit, so a change in how the enum is printed cannot silently
/// rewrite every dismissal key.
fn kind_code(kind: FaultKind) -> &'static str {
    match kind {
        FaultKind::FanChip => "fan_chip",
        FaultKind::OpenRgbDown => "open_rgb_down",
        FaultKind::SavedFileSetAside => "saved_file_set_aside",
    }
}

/// The dismissal key: hex FNV-1a over (kind, device id, cause code), with NUL between the parts.
/// The device id goes into the hash and never into the stored text (R7). A new cause gets a new
/// key, so a dismissed note comes back when its cause changes; a version in the words does not.
pub fn key(kind: FaultKind, device: Option<&str>, cause_code: &str) -> String {
    let text = format!("{}\0{}\0{cause_code}", kind_code(kind), device.unwrap_or(""));
    format!("{:016x}", fnv1a(&text))
}

/// The plain words of one note, kept together so the builder stays readable.
struct NoteWords<'a> {
    affected: &'a str,
    cause: Option<&'a str>,
    fix: &'a str,
    ignore_if: Option<&'a str>,
}

fn note(
    kind: FaultKind,
    device: Option<String>,
    cause_code: &str,
    words: NoteWords<'_>,
    dismissed: &[String],
) -> Fault {
    let key = key(kind, device.as_deref(), cause_code);
    Fault {
        kind,
        key: key.clone(),
        device,
        affected: words.affected.into(),
        cause: words.cause.map(str::to_string),
        fix: words.fix.into(),
        ignore_if: words.ignore_if.map(str::to_string),
        dismissed: dismissed.iter().any(|k| k == &key),
    }
}

/// The fan note from the NCT half's typed answer (R1, R18). A missing field or an unchecked
/// service produces no note; a healthy read produces no note.
fn fan_note(fans: &FansStatus, dismissed: &[String]) -> Option<Fault> {
    if !fans.chip_checked {
        return None;
    }
    let problem = fans.chip_problem?;
    // Issue #925: what the graphics fans can do without the board chip, when there are any.
    let graphics = fans.headers.iter().any(|h| h.id.starts_with(canvas_proto::fans::GPU_FAN_HEADER_PREFIX));
    let (affected, graphics_fix) = match (graphics, fans.gpu_fans_without_board) {
        (false, _) => ("Fan headers can't be driven.", ""),
        (true, false) => (
            "Fan headers can't be driven; graphics fans stay on automatic.",
            " An advanced setting on the Fans page can control the graphics fans without it.",
        ),
        (true, true) => (
            "Motherboard fan headers can't be driven.",
            " Graphics fans are controlled by the advanced setting.",
        ),
    };
    let driver_fix = format!("Install PawnIO, then restart the PC.{graphics_fix}");
    let chip_fix = format!("Nothing to install: this board has no chip canvas-rgb supports.{graphics_fix}");
    Some(match problem {
        ChipProblem::PawnIoUnavailable => note(
            FaultKind::FanChip,
            None,
            "pawn_io_unavailable",
            NoteWords {
                affected,
                cause: Some("The PawnIO driver, which canvas-rgb needs to reach the fan chip, is missing or did not load."),
                fix: &driver_fix,
                ignore_if: Some("Your motherboard sets the fans and you do not need canvas-rgb to."),
            },
            dismissed,
        ),
        ChipProblem::ChipNotFound => note(
            FaultKind::FanChip,
            None,
            "chip_not_found",
            NoteWords {
                affected,
                cause: Some("canvas-rgb found no supported fan chip on this board."),
                fix: &chip_fix,
                ignore_if: Some("Your motherboard has no NCT6687D chip."),
            },
            dismissed,
        ),
    })
}

/// One of the service's saved files is from a newer version (#1103). No copy of the person's
/// settings holds these files, so only an update helps.
fn newer_service_note(file: &str, stamp: &str, dismissed: &[String]) -> Fault {
    let affected = format!("{file} {}.", crate::storage::NEWER);
    let fix = if file == "chip.toml" {
        "It is left as it is, and canvas-rgb does not control the fans until it is updated."
    } else {
        "It is left as it is, and fan changes are not saved. Update canvas-rgb."
    };
    note(
        FaultKind::SavedFileSetAside,
        None,
        &format!("{file}\0\0{stamp}"),
        NoteWords { affected: &affected, cause: None, fix, ignore_if: None },
        dismissed,
    )
}

/// One note for a saved file that was copied aside in this run (#909 A-200). The key includes both
/// the file name and the copy name, so a different copy made later raises a new note even if an
/// older one was dismissed. Only bare file names enter the words, never a full path.
fn saved_file_note(entry: &crate::storage::SetAsideFile, dismissed: &[String]) -> Fault {
    let cause_code = if entry.copy.is_empty() {
        format!("{}\0\0{}", entry.file, entry.stamp)
    } else {
        format!("{}\0{}", entry.file, entry.copy)
    };
    // No copy name: the file is from a newer version and was left where it is (#1103).
    if entry.copy.is_empty() {
        let affected = format!("{} {}.", entry.file, crate::storage::NEWER);
        return note(
            FaultKind::SavedFileSetAside,
            None,
            &cause_code,
            NoteWords {
                affected: &affected,
                cause: None,
                fix: &format!("It is left as it is, and changes to it are not saved. {}", crate::storage::NEWER_HELP),
                ignore_if: None,
            },
            dismissed,
        );
    }
    let affected = format!("{} could not be read and was reset.", entry.file);
    let fix = format!(
        "The old file is kept as {} in the canvas-rgb settings folder. Check it there if you need your old settings back, or dismiss this note.",
        entry.copy
    );
    note(
        FaultKind::SavedFileSetAside,
        None,
        &cause_code,
        NoteWords {
            affected: &affected,
            cause: Some("It was damaged or written by a newer version of canvas-rgb, so defaults were used."),
            fix: &fix,
            ignore_if: Some("Everything you need is set up again."),
        },
        dismissed,
    )
}

/// A note about the settings copy a version change makes, or the restore from one (#1104).
pub fn version_note(entry: &crate::version_backup::Note, dismissed: &[String]) -> Fault {
    note(
        FaultKind::SavedFileSetAside,
        None,
        &format!("version-copy\0{}\0{}", entry.affected, entry.id),
        NoteWords {
            affected: &entry.affected,
            cause: Some(&entry.cause),
            fix: &entry.fix,
            ignore_if: None,
        },
        dismissed,
    )
}

/// Every note the current state proves. Order is stable: fans first, then OpenRGB.
pub fn build(openrgb: LinkState, fans: Option<&FansStatus>, dismissed: &[String]) -> Vec<Fault> {
    build_with_files(openrgb, fans, &[], dismissed)
}

/// [`build`], plus one note per saved file that was copied aside in this run (#909 A-200).
/// Order is stable: fans, OpenRGB, then set-aside files in file-name order.
pub fn build_with_files(
    openrgb: LinkState,
    fans: Option<&FansStatus>,
    set_aside: &[crate::storage::SetAsideFile],
    dismissed: &[String],
) -> Vec<Fault> {
    let mut out = Vec::new();
    if let Some(fans) = fans {
        for (file, stamp) in &fans.newer_files {
            // Only the two files the service keeps; the words never carry anything else.
            if matches!(file.as_str(), "fans.toml" | "chip.toml") {
                out.push(newer_service_note(file, stamp, dismissed));
            }
        }
        if let Some(fault) = fan_note(fans, dismissed) {
            out.push(fault);
        }
    }
    if openrgb == LinkState::Down {
        out.push(note(
            FaultKind::OpenRgbDown,
            None,
            "down",
            NoteWords {
                affected: "Lights reached through OpenRGB are not available.",
                cause: Some("OpenRGB is not running, or its port is busy or refused."),
                fix: "Start OpenRGB.",
                ignore_if: Some("You have no lights that need OpenRGB."),
            },
            dismissed,
        ));
    }
    for entry in set_aside {
        out.push(saved_file_note(entry, dismissed));
    }
    out
}

/// Clears one dismissal key after an observed healthy state, and writes `config.toml` only when
/// the key was actually stored (R4, R16). A connecting service, an empty fans cache and an
/// unchecked chip never call this, so a restart cannot revive a note the owner hid.
pub async fn clear_if_healthy(app: &Arc<App>, dismissed_key: &str) {
    // C6: a healthy poll that has no key to clear must not take the writer lock or clone the
    // store at all. This read is the whole cost of the common case.
    if !app.store.read().await.config.dismissed_faults.iter().any(|k| k == dismissed_key) {
        return;
    }
    let wrote = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&wrote);
    let key = dismissed_key.to_string();
    // Memory drops the key whether or not the write lands: the healthy state was observed, not
    // asked for. A key kept after a failed write would hide the fault when it comes back, and
    // every later healthy poll would write again (#473).
    let result = crate::store_io::store_save_rolled(
        app,
        move |store| {
            if store.config.dismissed_faults.iter().any(|k| k == &key) {
                store.config.dismissed_faults.retain(|k| k != &key);
                flag.store(true, Ordering::SeqCst);
            }
            Ok(((), ()))
        },
        move |store| if wrote.load(Ordering::SeqCst) { store.save_config() } else { Ok(()) },
        |(), _store, e, ()| crate::api::ApiFailure::internal(format!("could not save the config: {e}")),
    )
    .await;
    if let Err(e) = result {
        tracing::warn!(error = %e.message, "a dismissal key could not be cleared");
    }
}

/// A fan answer with a checked, healthy chip clears every fan note key. An older service
/// (`chip_checked: false`) and a still-bad chip clear nothing (R4, R13).
pub async fn clear_fan_if_healthy(app: &Arc<App>, status: &FansStatus) {
    if !status.chip_checked || status.chip_problem.is_some() {
        return;
    }
    for cause in ["pawn_io_unavailable", "chip_not_found"] {
        clear_if_healthy(app, &key(FaultKind::FanChip, None, cause)).await;
    }
}

/// An observed OpenRGB connection clears the down note's key. `Connecting` leaves it alone.
pub async fn clear_openrgb_if_healthy(app: &Arc<App>, link: LinkState) {
    if link != LinkState::Connected {
        return;
    }
    clear_if_healthy(app, &key(FaultKind::OpenRgbDown, None, "down")).await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_is_stable_and_changes_with_the_cause() {
        let first = key(FaultKind::OpenRgbDown, None, "down");
        assert_eq!(first, key(FaultKind::OpenRgbDown, None, "down"));
        assert_ne!(first, key(FaultKind::OpenRgbDown, None, "busy"));
        assert_ne!(first, key(FaultKind::FanChip, None, "down"));
        assert_ne!(first, key(FaultKind::OpenRgbDown, Some("a device"), "down"));
        assert_eq!(first.len(), 16);
        assert!(first.bytes().all(|b| b.is_ascii_hexdigit()));
    }

    #[test]
    fn a_fault_appears_only_on_a_definite_bad_state_r3() {
        let dismissed = Vec::new();
        // Connecting and the service being down are not OpenRGB faults.
        assert!(build(LinkState::Connecting, None, &dismissed).is_empty());
        assert!(build(LinkState::Down, None, &dismissed).len() == 1);
        // An unchecked or empty fans answer is silent, even with a problem value.
        let mut unchecked = crate::fakes::fake_fans_status();
        unchecked.chip_checked = false;
        unchecked.chip_problem = Some(ChipProblem::PawnIoUnavailable);
        assert!(build(LinkState::Connected, Some(&unchecked), &dismissed).is_empty());
        // A checked, healthy chip is silent.
        assert!(build(LinkState::Connected, Some(&crate::fakes::fake_fans_status()), &dismissed).is_empty());
        // Both bad states together give two notes, and the strip counts both.
        let mut bad = crate::fakes::fake_fans_status();
        bad.chip_problem = Some(ChipProblem::ChipNotFound);
        assert_eq!(build(LinkState::Down, Some(&bad), &dismissed).len(), 2);
    }

    #[test]
    fn the_fan_note_says_what_the_answer_proves_r18() {
        let mut bad = crate::fakes::fake_fans_status();
        bad.chip_problem = Some(ChipProblem::PawnIoUnavailable);
        let faults = build(LinkState::Connected, Some(&bad), &[]);
        assert_eq!(faults[0].kind, FaultKind::FanChip);
        assert!(faults[0].cause.as_deref().unwrap_or("").contains("is missing or did not load"));
        assert_eq!(faults[0].fix, "Install PawnIO, then restart the PC.");
        bad.chip_problem = Some(ChipProblem::ChipNotFound);
        let faults = build(LinkState::Connected, Some(&bad), &[]);
        assert_eq!(faults[0].affected, "Fan headers can't be driven.");
        assert!(faults[0].cause.as_deref().unwrap_or("").contains("no supported fan chip on this board"));
        assert!(faults[0].fix.starts_with("Nothing to install"));
    }

    /// Issue #925: with graphics fans present the note says whether the advanced setting drives them.
    #[test]
    fn the_fan_note_names_the_advanced_setting_for_graphics_fans() {
        let mut bad = crate::fakes::fake_fans_status();
        bad.headers[0].id = "gpu_fan1".into();
        for problem in [ChipProblem::PawnIoUnavailable, ChipProblem::ChipNotFound] {
            bad.chip_problem = Some(problem);
            bad.gpu_fans_without_board = false;
            let off = build(LinkState::Connected, Some(&bad), &[]).remove(0);
            assert!(off.affected.contains("graphics fans stay on automatic"), "{}", off.affected);
            assert!(off.fix.contains("advanced setting"), "{}", off.fix);
            bad.gpu_fans_without_board = true;
            let on = build(LinkState::Connected, Some(&bad), &[]).remove(0);
            assert!(on.fix.contains("Graphics fans are controlled"), "{}", on.fix);
        }
    }

    #[test]
    fn a_dismissed_fault_stays_in_the_list_r14() {
        let mut bad = crate::fakes::fake_fans_status();
        bad.chip_problem = Some(ChipProblem::PawnIoUnavailable);
        let first = build(LinkState::Down, Some(&bad), &[]);
        let keys: Vec<String> = first.iter().map(|f| f.key.clone()).collect();
        let again = build(LinkState::Down, Some(&bad), &keys);
        assert_eq!(again.len(), 2);
        assert!(again.iter().all(|f| f.dismissed));
    }

    #[test]
    fn saved_file_notes_key_on_file_and_copy_name() {
        let first = crate::storage::SetAsideFile {
            file: "config.toml".into(),
            copy: "config.toml.20261224-235000.corrupt".into(),
            stamp: String::new(),
        };
        let second = crate::storage::SetAsideFile {
            file: "config.toml".into(),
            copy: "config.toml.20261225-000100.corrupt".into(),
            stamp: String::new(),
        };
        let notes = build_with_files(LinkState::Connected, None, std::slice::from_ref(&first), &[]);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].kind, FaultKind::SavedFileSetAside);
        assert!(notes[0].affected.contains("config.toml"));
        assert!(notes[0].fix.contains("config.toml.20261224-235000.corrupt"));
        let again = build_with_files(LinkState::Connected, None, &[first], &[]);
        assert_eq!(notes[0].key, again[0].key);
        let newer = build_with_files(LinkState::Connected, None, &[second], std::slice::from_ref(&notes[0].key));
        assert_ne!(notes[0].key, newer[0].key);
        assert!(!newer[0].dismissed);
    }
}

#[cfg(test)]
mod newer_note_tests {
    /// #1103: dismissing the note for a newer file does not hide it for a later one.
    #[test]
    fn a_changed_newer_file_raises_a_new_note() {
        let dir = std::env::temp_dir().join(format!("canvas-rgb-newer-note-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(canvas_proto::config::CONFIG_FILE);
        let key = |seconds: u64| {
            std::fs::write(&path, "schema_version = 99\n").unwrap();
            let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
            file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds)).unwrap();
            drop(file);
            let _store = crate::storage::Store::load_from(&dir);
            let files = crate::storage::set_aside_in(&dir);
            super::build_with_files(canvas_proto::api::LinkState::Connected, None, &files, &[])[0].key.clone()
        };
        assert_ne!(key(1_000_000), key(2_000_000));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
