//! No hand-typed Windows GUIDs (#875, #878).
//!
//! A GUID or property key with one wrong digit compiles, and at run time finds nothing. The
//! `windows` crate has these as constants: use those. A GUID Windows has no constant for goes in
//! [`ALLOWED`], with a test beside it that pins what it is.

use std::fs;
use std::path::{Path, PathBuf};

/// Ways to build a GUID from typed digits.
const TYPED: &[&str] =
    &["GUID::from_u128(", "GUID::from_values(", "GUID::from(", "GUID::try_from(", "GUID {", "GUID{"];

/// `(file, how many)`. Empty: every id the workspace uses is one Windows has.
const ALLOWED: &[(&str, usize)] = &[];

const THIS_FILE: &str = "crates/canvas-svc/tests/guid_source.rs";

fn typed_guids(text: &str) -> usize {
    text.lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .map(|code| TYPED.iter().map(|t| code.matches(t).count()).sum::<usize>())
        .sum()
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("the folder reads") {
        let path = entry.expect("the entry reads").path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n != "target" && n != "node_modules") {
                rust_files(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn no_new_hand_typed_guid() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    rust_files(&root.join("crates"), &mut files);
    rust_files(&root.join("app/src-tauri"), &mut files);
    assert!(files.len() > 100, "the scan found only {} files", files.len());

    let mut wrong = Vec::new();
    for path in &files {
        let rel = path.strip_prefix(&root).expect("under the root").to_string_lossy().replace('\\', "/");
        if rel == THIS_FILE {
            continue;
        }
        let found = typed_guids(&fs::read_to_string(path).expect("the file reads"));
        let allowed = ALLOWED.iter().find(|(file, _)| *file == rel).map_or(0, |(_, n)| *n);
        if found > allowed {
            wrong.push(format!("{rel}: {found} hand-typed, {allowed} allowed"));
        }
    }
    assert!(wrong.is_empty(), "take the constant from the `windows` crate (#878):\n{}", wrong.join("\n"));
}

#[test]
fn the_scan_sees_a_typed_guid_and_skips_a_comment() {
    assert_eq!(typed_guids("let k = windows::core::GUID::from_u128(0x1);"), 1);
    assert_eq!(typed_guids("const G: GUID = GUID { data1: 1 };"), 1);
    assert_eq!(typed_guids("const G: GUID = GUID{ data1: 1 };"), 1);
    assert_eq!(typed_guids(r#"GUID::from("0"); GUID::try_from("0")"#), 2);
    assert_eq!(typed_guids("// GUID::from_u128(0x1)"), 0);
}
