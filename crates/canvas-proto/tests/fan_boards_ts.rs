//! Issue #1152: the site's fan board list (`app/web/src/lib/fanBoards.ts`) is the same list as
//! `canvas_proto::fan_boards::FAN_BOARDS` and `OWNER_BOARD`. Any added, removed, renamed or
//! re-coded board fails this test, so the site cannot drift from the app.

use canvas_proto::fan_boards::{normalize_board, FAN_BOARDS, OWNER_BOARD};
use std::path::PathBuf;

fn parse_entry(line: &str) -> Option<(String, String)> {
    let start = line.find("{ name: \"")?;
    let rest = &line[start + "{ name: \"".len()..];
    let (name, rest) = rest.split_once("\", code: \"")?;
    let (code, _) = rest.split_once("\" }")?;
    Some((name.to_string(), code.to_string()))
}

#[test]
fn the_editor_fan_board_list_matches_fan_boards() {
    let expected: Vec<(String, String)> = FAN_BOARDS
        .iter()
        .map(|(name, code)| ((*name).to_string(), (*code).to_string()))
        .collect();

    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../app/web/src/lib/fanBoards.ts");
    let source = std::fs::read_to_string(&file)
        .unwrap_or_else(|e| panic!("could not read {}: {e}", file.display()));

    let mut owner = None;
    let mut editor = Vec::new();
    let mut in_list = false;
    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("export const OWNER_FAN_BOARD") {
            owner = parse_entry(trimmed);
            continue;
        }
        if trimmed.starts_with("export const FAN_BOARDS") {
            in_list = true;
            continue;
        }
        if in_list && trimmed.starts_with("];") {
            in_list = false;
            continue;
        }
        if in_list {
            if let Some(entry) = parse_entry(trimmed) {
                editor.push(entry);
            }
        }
    }

    let (owner_name, owner_code) =
        owner.expect("OWNER_FAN_BOARD could not be read from app/web/src/lib/fanBoards.ts");
    assert_eq!(
        normalize_board(&format!("{owner_name} ({owner_code})")),
        OWNER_BOARD,
        "OWNER_FAN_BOARD drifted from canvas_proto::fan_boards::OWNER_BOARD"
    );
    assert!(!editor.is_empty(), "FAN_BOARDS could not be read from app/web/src/lib/fanBoards.ts");
    assert_eq!(
        editor, expected,
        "app/web/src/lib/fanBoards.ts drifted from canvas_proto::fan_boards::FAN_BOARDS"
    );
}
