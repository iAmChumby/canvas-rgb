//! The service's library-loader guard (#634, #659).
//!
//! The service runs as LocalSystem, so a DLL opened through the standard search path can come
//! from a user-writable folder and run code as SYSTEM. Two DLLs are opened at run time, each
//! through one seam that owns its load flags:
//!
//! - `nvml.dll` from System32 only, in `crates/canvas-svc/src/nvml_load.rs`; and
//! - `PawnIOLib.dll` from its admin-owned install folder, with its dependencies searched only in
//!   that folder and System32, in `crates/canvas-svc/src/pawnio_load.rs`.
//!
//! This file holds two scans:
//!
//! 1. Everywhere in the workspace (`crates/` and the tray), a Rust source that names NVML may
//!    not open a library itself, by any route (`Library::new`, `load_with_flags`,
//!    `LoadLibraryA/W`, `LoadLibraryExA/W`). That is the #634 rule.
//! 2. In the service crate (`crates/canvas-svc/src`), every library load must be inside one of
//!    the two seams, whatever DLL it names. This closes the hole the #657 review found: a load
//!    in a file that never names NVML passed scan 1.
//!
//! libloading's other names in the service (`libloading::Library`, `libloading::Symbol`) are
//! types and open nothing; its two entry points are caught by `Library::new` and
//! `load_with_flags`. Only comments are ignored: a DLL named in a comment is not a load. What
//! neither scan catches: a load written through another file's wrapper or an alias that never
//! names a loader call, and a non-Rust source. The sibling search in the #659 report lists
//! every other DLL load in the workspace.

use std::fs;
use std::path::{Path, PathBuf};

/// The one file allowed to open `nvml.dll`. The test beside it asserts the name and flags.
const SEAM: &str = "crates/canvas-svc/src/nvml_load.rs";
/// The one file allowed to open `PawnIOLib.dll`. The test beside it asserts the path and flags.
const PAWNIO_SEAM: &str = "crates/canvas-svc/src/pawnio_load.rs";
/// The service's two loaders: every other service source is scanned for loads.
const SERVICE_SEAMS: &[&str] = &[SEAM, PAWNIO_SEAM];
/// This scan names the patterns it looks for, in fixtures and messages, and loads nothing.
const THIS_FILE: &str = "crates/canvas-svc/tests/nvml_source.rs";

/// Calls that open a library: libloading's two entry points and the Win32 names.
const LOAD_CALLS: &[&str] =
    &["Library::new(", "load_with_flags(", "LoadLibraryA(", "LoadLibraryW(", "LoadLibraryExA(", "LoadLibraryExW("];

#[derive(Debug, PartialEq, Eq)]
struct Finding {
    file: String,
    line: usize,
    text: String,
}

/// The code part of a line: a trailing `// comment` is cut off.
fn code_of(line: &str) -> &str {
    match line.find("//") {
        Some(at) => &line[..at],
        None => line,
    }
}

/// Scans one file's text. `rel` is the repo-relative path with `/` separators.
fn scan_text(rel: &str, text: &str) -> Vec<Finding> {
    if rel == SEAM || rel == THIS_FILE {
        return Vec::new();
    }
    let lines: Vec<&str> = text.lines().collect();
    let code: Vec<&str> = lines.iter().map(|line| code_of(line)).collect();
    if !code.iter().any(|line| line.to_ascii_lowercase().contains("nvml")) {
        return Vec::new();
    }
    code.iter()
        .enumerate()
        .filter(|(_, line)| LOAD_CALLS.iter().any(|call| line.contains(call)))
        .map(|(i, _)| Finding { file: rel.to_string(), line: i + 1, text: lines[i].trim().to_string() })
        .collect()
}

/// Scans one service source for the service-wide rule: a load outside the two seams, whatever
/// DLL it names. `rel` is the repo-relative path with `/` separators.
fn scan_service_text(rel: &str, text: &str) -> Vec<Finding> {
    if SERVICE_SEAMS.contains(&rel) || rel == THIS_FILE {
        return Vec::new();
    }
    let lines: Vec<&str> = text.lines().collect();
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| LOAD_CALLS.iter().any(|call| code_of(line).contains(call)))
        .map(|(i, _)| Finding { file: rel.to_string(), line: i + 1, text: lines[i].trim().to_string() })
        .collect()
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn skipped_dir(name: &str) -> bool {
    matches!(name, "target" | "node_modules" | "examples" | ".git" | "out" | ".next" | "fixtures")
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if !skipped_dir(&name) {
                collect(&path, out);
            }
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

fn scan_repo() -> (usize, Vec<Finding>) {
    let root = repo_root();
    let mut files = Vec::new();
    collect(&root.join("crates"), &mut files);
    // The tray: the same rule in another area.
    collect(&root.join("app/src-tauri/src"), &mut files);
    let mut found = Vec::new();
    for path in &files {
        let rel = path
            .strip_prefix(&root)
            .unwrap_or(path)
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        let rel = rel.trim_start_matches("../").to_string();
        let text = String::from_utf8_lossy(&fs::read(path).expect("read a source file")).into_owned();
        found.extend(scan_text(&rel, &text));
    }
    (files.len(), found)
}

fn scan_service() -> (usize, Vec<Finding>) {
    let root = repo_root();
    let mut files = Vec::new();
    collect(&root.join("crates/canvas-svc/src"), &mut files);
    let mut found = Vec::new();
    for path in &files {
        let rel = path
            .strip_prefix(&root)
            .unwrap_or(path)
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        let rel = rel.trim_start_matches("../").to_string();
        let text = String::from_utf8_lossy(&fs::read(path).expect("read a source file")).into_owned();
        found.extend(scan_service_text(&rel, &text));
    }
    (files.len(), found)
}

#[test]
fn nvml_is_opened_only_through_the_system32_seam() {
    let (scanned, found) = scan_repo();
    assert!(scanned > 50, "the scan found only {scanned} files: the roots moved?");
    let report: Vec<String> = found
        .iter()
        .map(|f| {
            format!(
                "{}:{}: a library load in a file that names NVML; route it through {SEAM} and its System32 flag: {}",
                f.file, f.line, f.text
            )
        })
        .collect();
    assert!(report.is_empty(), "NVML load findings ({scanned} files scanned):\n{}", report.join("\n"));
}

#[test]
fn every_service_library_load_is_inside_one_of_the_two_seams() {
    let (scanned, found) = scan_service();
    assert!(scanned > 25, "the scan found only {scanned} files: the root moved?");
    let report: Vec<String> = found
        .iter()
        .map(|f| {
            format!(
                "{}:{}: a library load outside the two loader seams; route it through {SEAM} (System32 only) or {PAWNIO_SEAM} (the DLL's folder and System32): {}",
                f.file, f.line, f.text
            )
        })
        .collect();
    assert!(report.is_empty(), "service library load findings ({scanned} files scanned):\n{}", report.join("\n"));
}

/// The seam itself is small and fixed: its one load takes the pair the unit test asserts.
#[test]
fn the_seam_loads_with_the_asserted_pair_and_has_no_other_load() {
    let path = repo_root().join(SEAM);
    let text = fs::read_to_string(&path).expect("read the seam");
    let code = text.lines().map(code_of).collect::<Vec<_>>().join("\n");
    let code = code.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        code.contains("let (name, flags) = nvml_load_spec();"),
        "the seam must take the name and flags from nvml_load_spec(): {code}"
    );
    assert_eq!(code.matches("load_with_flags(").count(), 1, "the seam must have exactly one load: {code}");
    assert!(
        code.contains("load_with_flags(name, flags)"),
        "the seam's load must use the pair from nvml_load_spec(): {code}"
    );
    assert!(!code.contains("Library::new("), "the seam must not open by bare name through the search path: {code}");
    assert!(!code.contains("LoadLibrary"), "the seam must use libloading's flagged load only: {code}");
}

// ---- the scanner itself: each way to open NVML by hand is caught ----

#[test]
fn each_hand_written_nvml_load_is_caught_and_named_by_file_and_line() {
    let cases = [
        ("fn f() {\n    let _ = unsafe { libloading::Library::new(\"nvml.dll\") };\n}\n", 2),
        (
            "fn f() {\n    let _ = unsafe { libloading::os::windows::Library::load_with_flags(\"nvml.dll\", 0) };\n}\n",
            2,
        ),
        (
            "fn f() {\n    let name = \"nvml.dll\";\n    let wide: Vec<u16> = name.encode_utf16().collect();\n    unsafe { LoadLibraryW(wide.as_ptr()) };\n}\n",
            4,
        ),
        (
            "fn f() {\n    unsafe { LoadLibraryExW(wide.as_ptr(), 0, LOAD_WITH_ALTERED_SEARCH_PATH) };\n    let _ = \"nvml.dll\";\n}\n",
            2,
        ),
    ];
    for (source, line) in cases {
        let found = scan_text("crates/x/src/a.rs", source);
        assert_eq!(found.len(), 1, "{source}\n{found:?}");
        assert_eq!(found[0].line, line, "{source}\n{found:?}");
        assert_eq!(found[0].file, "crates/x/src/a.rs");
    }
}

#[test]
fn other_dlls_and_comments_pass() {
    for source in [
        "fn f() { let _ = unsafe { Library::new(\"PawnIOLib.dll\") }; }",
        "fn f() { let name = \"xinput1_4.dll\"; unsafe { LoadLibraryW(wide.as_ptr()) }; }",
        "// nvml.dll stays out of this file\nfn f() { let _ = unsafe { LoadLibraryW(wide.as_ptr()) }; }",
    ] {
        assert!(scan_text("crates/x/src/a.rs", source).is_empty(), "{source}");
    }
}

#[test]
fn the_seam_and_this_scan_are_the_only_exempt_files() {
    let seam = "fn load() { unsafe { Library::load_with_flags(\"nvml.dll\", 0) } }\n";
    assert!(scan_text(SEAM, seam).is_empty());
    assert!(scan_text(THIS_FILE, "let _ = \"Library::new(nvml.dll)\";\n").is_empty());
    assert_eq!(scan_text("crates/canvas-svc/src/temps.rs", "fn f() { unsafe { Library::new(\"nvml.dll\") } }\n").len(), 1);
}

#[test]
fn a_service_load_that_names_no_dll_is_caught_by_file_and_line() {
    let found = scan_service_text(
        "crates/canvas-svc/src/logging.rs",
        "fn f() {\n    let _ = unsafe { Library::new(\"anything.dll\") };\n}\n",
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].file, "crates/canvas-svc/src/logging.rs");
    assert_eq!(found[0].line, 2);
    assert!(found[0].text.contains("Library::new("), "{found:?}");
}

#[test]
fn the_service_scan_allows_the_two_seams_and_ignores_types_and_comments() {
    assert!(scan_service_text(SEAM, "fn f() { unsafe { Library::load_with_flags(\"nvml.dll\", flags) } }\n").is_empty());
    assert!(scan_service_text(PAWNIO_SEAM, "fn f() { unsafe { Library::load_with_flags(&path, flags) } }\n").is_empty());
    // The type mentions in the callers open nothing.
    assert!(scan_service_text("crates/canvas-svc/src/gpu_fans.rs", "struct S { _library: libloading::Library }\n").is_empty());
    // A DLL named only in a comment is not a load.
    assert!(scan_service_text("crates/canvas-svc/src/x.rs", "// Library::new(\"anything.dll\") in a note\n").is_empty());
    // Every Win32 entry point is caught, whatever the DLL name.
    for call in ["LoadLibraryA(", "LoadLibraryW(", "LoadLibraryExA(", "LoadLibraryExW("] {
        let source = format!("fn f() {{ unsafe {{ {call}name) }} }}\n");
        assert_eq!(scan_service_text("crates/canvas-svc/src/x.rs", &source).len(), 1, "{call}");
    }
}
