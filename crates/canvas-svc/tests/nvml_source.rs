//! The NVML loader guard (#634).
//!
//! The service runs as LocalSystem, so `nvml.dll` is loaded from System32 only: a load
//! through the DLL search path from a user-writable PATH directory is code execution as
//! SYSTEM. The unit test in `crates/canvas-svc/src/nvml_load.rs` asserts the name and flags;
//! this scan fails when any other Rust source in the workspace opens NVML itself, by any
//! route (`Library::new`, `load_with_flags`, `LoadLibraryA/W`, `LoadLibraryExA/W`).
//!
//! A file that names NVML in code may not call a loader at all: the rule is per file, so an
//! indirect load (the name built on one line, the pointer passed on another) is caught too.
//! Only comments are ignored; a `nvml.dll` named in a comment is not a load.
//!
//! What it cannot catch: a load written through another file's wrapper or an alias that
//! never names NVML, and a non-Rust source. The sibling search in the #634 report lists
//! every DLL load in the workspace.

use std::fs;
use std::path::{Path, PathBuf};

/// The one file allowed to open `nvml.dll`. The test beside it asserts the name and flags.
const SEAM: &str = "crates/canvas-svc/src/nvml_load.rs";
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
