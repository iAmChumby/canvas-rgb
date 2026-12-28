//! Commands the editor invokes (G9).

use canvas_proto::api::{DiagBundle, DiagReport};
use canvas_proto::consts;
use canvas_proto::tauri::ApiConfig;
use std::path::PathBuf;
use tauri::{AppHandle, Runtime};
use tauri_plugin_opener::OpenerExt;

use crate::api;

/// Every error string that reaches the editor passes through the shared scrubber (R6). The
/// tray builds no error text of its own that carries a folder or a user name.
fn scrub_error(value: impl std::fmt::Display) -> String {
    canvas_diag::scrub::Scrubber::from_env().scrub(&value.to_string())
}

/// `get_api_config`: the token is read from the file at call time, so the editor never
/// bundles it. The token is returned to the WebView only; it is not logged.
///
/// The token is only handed out when the daemon really holds the port in `base_url`: it is
/// a bearer secret, and the editor sends it to whatever answers on that base. The base and
/// the token come from one value, so the checked port is the port the editor talks to.
#[tauri::command]
pub fn get_api_config() -> Result<ApiConfig, String> {
    let base_url = consts::api_base_url();
    let token = api::read_token_for_base(&base_url).map_err(scrub_error)?;
    Ok(ApiConfig { base_url, token })
}

/// `open_logs_folder`: opens `%LOCALAPPDATA%\canvas-rgb\logs` in Explorer (G8).
#[tauri::command]
pub fn open_logs_folder<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    open_logs(&app).map_err(scrub_error)
}

/// `allow_fan_test`: launches `canvas-rgb-svc.exe --allow-fan-test` elevated so Windows asks the
/// person for permission before the fan test starts (#1173).
#[tauri::command]
pub async fn allow_fan_test() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(|| {
        let exe = std::env::current_exe().map_err(|_| "Could not locate the app directory.".to_string())?;
        let svc_exe = exe.parent().unwrap_or(std::path::Path::new(".")).join("canvas-rgb-svc.exe");
        canvas_client::launch::run_allow_fan_test(&svc_exe).map_err(|e| match e {
            canvas_client::launch::RunError::Declined => "Permission was declined.".to_string(),
            canvas_client::launch::RunError::Failed(msg) => scrub_error(msg),
        })
    })
    .await
    .map_err(|_| "Could not ask Windows for permission.".to_string())?
}

/// The troubleshooting checks (#1126): the background service's answer when it gives one, the same
/// checks run here when it does not.
#[tauri::command]
pub async fn diag_check(problem: String) -> Result<DiagReport, String> {
    let kind = canvas_diag::diagnose::parse_problem(&problem)
        .ok_or_else(|| scrub_error(format!("unknown problem {problem}")))?;
    tauri::async_runtime::spawn_blocking(move || {
        let path = format!("{}?problem={problem}", canvas_proto::api::routes::DIAG_CHECK);
        canvas_diag::diagnose::or_checked_here(api::client().get(&path), kind, |p| {
            canvas_diag::diagnose::run_checks_real(p, None)
        })
    })
    .await
    .map_err(scrub_error)
}

#[cfg(test)]
mod check_tests {
    use super::*;
    use canvas_diag::diagnose::or_checked_here;
    use canvas_proto::api::ProblemKind;

    fn report(problem: ProblemKind) -> DiagReport {
        DiagReport { problem, checks: Vec::new() }
    }

    #[test]
    fn the_tray_checks_here_only_when_no_report_comes_back() {
        let asked: Result<DiagReport, api::ApiError> = Ok(report(ProblemKind::DeviceMissing));
        let got = or_checked_here(asked, ProblemKind::Other, |_| panic!("it answered"));
        assert_eq!(got.problem, ProblemKind::DeviceMissing);
        for error in [
            api::ApiError::Unreachable,
            api::ApiError::Lost("timed out".into()),
            api::ApiError::Http { status: 404, message: "x".into() },
        ] {
            let got = or_checked_here(Err(error), ProblemKind::ServiceDown, report);
            assert_eq!(got.problem, ProblemKind::ServiceDown);
        }
    }
}

/// Lists what a diagnostics bundle would hold, with the daemon down (#575). The tray does not
/// need the daemon: it reads the same files through `canvas-diag` as the API route does.
#[tauri::command]
pub async fn diag_bundle_list() -> Result<DiagBundle, String> {
    tauri::async_runtime::spawn_blocking(|| canvas_diag::bundle::Bundle::new().list())
        .await
        .map_err(scrub_error)
}

/// Writes a diagnostics bundle and answers with where it went. No daemon, no network.
#[tauri::command]
pub async fn diag_bundle_save() -> Result<DiagBundle, String> {
    // No destination argument: the zip always goes to the app's diagnostics folder and never
    // overwrites an existing file (P2).
    tauri::async_runtime::spawn_blocking(|| {
        let scrubber = canvas_diag::scrub::Scrubber::from_env();
        canvas_diag::bundle::Bundle::new().write(&scrubber).map_err(scrub_error)
    })
    .await
    .map_err(scrub_error)?
}

/// Only a `.zip` file directly inside the one diagnostics folder may be revealed (F6).
/// Canonicalizing resolves a junction to its target, so a linked file outside the folder is
/// refused. Kept as a plain function so the rule can be tested without a Tauri handle.
pub fn reveal_target_ok(diagnostics: &std::path::Path, candidate: &std::path::Path) -> bool {
    let Ok(root) = std::fs::canonicalize(diagnostics) else {
        return false;
    };
    let Ok(target) = std::fs::canonicalize(candidate) else {
        return false;
    };
    target.parent() == Some(root.as_path())
        && target.extension().and_then(|e| e.to_str()) == Some("zip")
        && target.is_file()
}

/// Reveals the saved zip in Explorer, with the file selected.
#[tauri::command]
pub fn reveal_diag_bundle<R: Runtime>(app: AppHandle<R>, path: String) -> Result<(), String> {
    let target = PathBuf::from(path);
    if !reveal_target_ok(&canvas_diag::paths::diagnostics_dir(), &target) {
        return Err(scrub_error("only a zip in the diagnostics folder can be revealed"));
    }
    app.opener().reveal_item_in_dir(target).map_err(scrub_error)
}

#[cfg(test)]
mod reveal_tests {
    use super::*;

    /// A plain command runs on the window's thread, which then stands still until it returns.
    #[test]
    fn listing_and_saving_do_not_run_on_the_windows_thread() {
        fn not_blocking<F: std::future::Future>(_: F) {}
        not_blocking(diag_bundle_list());
        not_blocking(diag_bundle_save());
    }

    #[test]
    fn only_a_zip_directly_in_the_diagnostics_folder_can_be_revealed() {
        let root = std::env::temp_dir().join(format!(
            "canvas-rgb-reveal-{}-{}",
            std::process::id(),
            canvas_diag::paths::timestamp()
        ));
        let inside = root.join("diagnostics");
        let other = root.join("elsewhere");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let zip = inside.join("canvas-rgb-diag.zip");
        std::fs::write(&zip, b"PK").unwrap();
        assert!(reveal_target_ok(&inside, &zip));
        assert!(!reveal_target_ok(&inside, &root.join("diagnostics/../elsewhere/x.zip")));
        assert!(!reveal_target_ok(&inside, &other.join("x.zip")));
        assert!(!reveal_target_ok(&inside, &inside.join("notes.txt")));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_to_a_zip_elsewhere_is_refused() {
        use std::os::windows::fs::symlink_file;
        let root = std::env::temp_dir().join(format!(
            "canvas-rgb-reveal-junction-{}-{}",
            std::process::id(),
            canvas_diag::paths::timestamp()
        ));
        let inside = root.join("diagnostics");
        let other = root.join("elsewhere");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let real = other.join("real.zip");
        std::fs::write(&real, b"PK").unwrap();
        let link = inside.join("link.zip");
        symlink_file(&real, &link).unwrap();
        assert!(!reveal_target_ok(&inside, &link));
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// Opens the service's own log folder by its fixed path. Never creates or writes to it; a
/// refused folder comes back with the plain reason from the fail-closed check (R5).
#[tauri::command]
pub fn open_service_logs_folder<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    let dir = canvas_diag::paths::machine_log_dir();
    if let Some(reason) = canvas_diag::service_logs::refusal(
        &canvas_diag::service_logs::RealLogFs::default(),
        &dir,
    ) {
        return Err(scrub_error(reason));
    }
    app.opener().open_path(dir.to_string_lossy().into_owned(), None::<&str>).map_err(scrub_error)
}

/// What the tray can put in a report without the daemon (#1079): its own version, the
/// Windows edition and build, and the motherboard, graphics card and known RGB apps it reads
/// itself. Lights and devices cannot be listed here, and the text says so. It does not say the
/// service is down: the editor's crash screen uses this too, and there the service may be fine.
#[derive(serde::Serialize)]
pub struct ReportPrefill {
    pub version: String,
    pub windows: String,
    pub hardware: String,
    pub other_rgb_apps: String,
}

/// Async, and the reads on a blocking thread: a sync command runs on the main thread, and the
/// registry and process list must not stall the window.
#[tauri::command]
pub async fn report_prefill<R: Runtime>(app: AppHandle<R>) -> Result<ReportPrefill, String> {
    let version = app.package_info().version.to_string();
    tauri::async_runtime::spawn_blocking(move || prefill_from(version, canvas_diag::system::collect_real(true)))
        .await
        .map_err(|_| "Could not read the system facts.".to_string())
}

/// Builds the prefill, scrubbed last like every report string.
fn prefill_from(version: String, facts: canvas_diag::system::SystemFacts) -> ReportPrefill {
    let scrubber = canvas_diag::scrub::Scrubber::from_env();
    let windows = facts.windows.clone().unwrap_or_else(|| "could not be read".to_string());
    let hardware = format!(
        "{}\n- Lights and devices: not collected (this report was made without the background service)",
        facts.hardware_lines(&scrubber)
    );
    ReportPrefill {
        version: scrubber.scrub(&version),
        windows: scrubber.scrub(&windows),
        hardware: scrubber.scrub(&hardware),
        other_rgb_apps: facts.other_rgb_text(&scrubber, false),
    }
}

fn open_logs<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    let dir = consts::user_log_dir();
    // No folder in the error: a refused create must not name a person's profile path (#576).
    std::fs::create_dir_all(&dir).map_err(|_| "Could not create the log folder.".to_string())?;
    app.opener()
        .open_path(dir.to_string_lossy().into_owned(), None::<&str>)
        .map_err(scrub_error)
}

#[cfg(test)]
mod prefill_tests {
    use super::*;
    use canvas_diag::system::{AppState, Running, SystemFacts};

    #[test]
    fn the_prefill_names_the_board_and_says_devices_were_not_collected() {
        let facts = SystemFacts {
            windows: Some("Windows 11 Home 10.0.26300".into()),
            motherboard: Ok(Some("ASUSTeK COMPUTER INC. ROG STRIX X670E-E".into())),
            gpus: Ok(vec!["NVIDIA GeForce RTX 4080".into()]),
            apps: vec![AppState { name: "SignalRGB", running: Running::Yes, installed: true }],
            processes_unreadable: false,
            installed_unreadable: false,
        };
        let p = prefill_from("0.25.0".into(), facts);
        assert_eq!(p.windows, "Windows 11 Home 10.0.26300");
        assert!(p.hardware.contains("- Motherboard: ASUSTeK COMPUTER INC. ROG STRIX X670E-E"), "{}", p.hardware);
        assert!(p.hardware.contains("- Graphics card: NVIDIA GeForce RTX 4080"), "{}", p.hardware);
        assert!(p.hardware.contains("not collected (this report was made without the background service)"), "{}", p.hardware);
        assert_eq!(p.other_rgb_apps, "- SignalRGB: running, installed");
    }

    #[test]
    fn an_unreadable_windows_version_says_so() {
        let facts = SystemFacts {
            windows: None,
            motherboard: Err(canvas_diag::system::Unreadable),
            gpus: Err(canvas_diag::system::Unreadable),
            apps: vec![],
            processes_unreadable: true,
            installed_unreadable: true,
        };
        let p = prefill_from("0.25.0".into(), facts);
        assert_eq!(p.windows, "could not be read");
        assert!(p.hardware.contains("Motherboard: could not be read"), "{}", p.hardware);
        assert_eq!(p.other_rgb_apps, "Other RGB apps could not be read.");
    }
}
