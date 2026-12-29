use super::*;
use crate::system::{Hive, Proc};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};

const HOME: &str = r"C:\pawnio";
const SYS: &str = r"C:\sys32";

#[derive(Default)]
struct Reg {
    board: Option<&'static str>,
    pawnio: Option<Result<bool, Unreadable>>,
    apps: Vec<&'static str>,
    broken_uninstall: bool,
}

impl Registry for Reg {
    fn string(&self, _: Hive, key: &str, value: &str) -> Result<Option<String>, Unreadable> {
        if key == PAWNIO_KEY {
            return self.pawnio.clone().unwrap_or(Ok(true)).map(|there| there.then(|| "x.sys".to_string()));
        }
        if value == "BaseBoardProduct" {
            return Ok(self.board.map(str::to_string));
        }
        if value == "DisplayName" {
            let index: usize = key.rsplit('\\').next().and_then(|k| k.parse().ok()).unwrap_or(0);
            return Ok(self.apps.get(index).map(|s| s.to_string()));
        }
        Ok(None)
    }
    fn subkeys(&self, _: Hive, _: &str) -> Result<Vec<String>, Unreadable> {
        if self.broken_uninstall {
            return Err(Unreadable);
        }
        Ok((0..self.apps.len()).map(|i| i.to_string()).collect())
    }
}

struct Procs(Result<Vec<Proc>, Unreadable>, Option<u32>);
impl Processes for Procs {
    fn running(&self) -> Result<Vec<Proc>, Unreadable> {
        self.0.clone()
    }
    fn service_pid(&self) -> Option<u32> {
        self.1
    }
}

/// A healthy PC; each test breaks one thing.
struct Pc {
    services: HashMap<&'static str, Result<ServiceState, Unreadable>>,
    holder: Result<PortHolder, Unreadable>,
    openrgb_listening: Result<bool, Unreadable>,
    registry: Reg,
    processes: Procs,
    safe_start: Result<Option<String>, Unreadable>,
    files: HashMap<PathBuf, Result<bool, Unreadable>>,
    hang_on_port: bool,
    service_reset: Result<ServiceFiles, Unreadable>,
    fans_file: Result<Option<String>, Unreadable>,
    chip_file: Result<Option<String>, Unreadable>,
    port_calls: Arc<std::sync::atomic::AtomicUsize>,
    hang_over: Arc<AtomicBool>,
}

impl Default for Pc {
    fn default() -> Self {
        Self {
            services: HashMap::from([(consts::SERVICE_NAME, Ok(ServiceState::Running))]),
            holder: Ok(PortHolder::CanvasRgb),
            openrgb_listening: Ok(true),
            registry: Reg::default(),
            processes: Procs(Ok(vec![]), None),
            safe_start: Ok(None),
            files: HashMap::new(),
            hang_on_port: false,
            service_reset: Ok(ServiceFiles::default()),
            fans_file: Ok(None),
            chip_file: Ok(Some("schema_version = 1\nconfirmed_map = \"nct6687d\"\n".to_string())),
            port_calls: Arc::default(),
            hang_over: Arc::default(),
        }
    }
}

impl Pc {
    fn file(mut self, dir: &str, name: &str, answer: Result<bool, Unreadable>) -> Self {
        let dir = PathBuf::from(dir);
        let path = if PAWNIO_MODULES.contains(&name) { dir.join("modules").join(name) } else { dir.join(name) };
        self.files.insert(path, answer);
        self
    }
    fn running(mut self, names: &[&str]) -> Self {
        self.processes = Procs(Ok(names.iter().map(|n| Proc { name: n.to_string(), ..Proc::default() }).collect()), None);
        self
    }
    fn service(mut self, state: Result<ServiceState, Unreadable>) -> Self {
        self.services.insert(consts::SERVICE_NAME, state);
        self
    }
}

impl Machine for Pc {
    fn service(&self, name: &str) -> Result<ServiceState, Unreadable> {
        self.services.get(name).cloned().unwrap_or(Ok(ServiceState::Missing))
    }
    fn api_holder(&self) -> Result<PortHolder, Unreadable> {
        self.port_calls.fetch_add(1, Ordering::SeqCst);
        if self.hang_on_port {
            std::thread::sleep(Duration::from_secs(30));
            self.hang_over.store(true, Ordering::SeqCst);
        }
        self.holder.clone()
    }
    fn listening(&self, _: u16) -> Result<bool, Unreadable> {
        self.openrgb_listening.clone()
    }
    fn registry(&self) -> &dyn Registry {
        &self.registry
    }
    fn processes(&self) -> &dyn Processes {
        &self.processes
    }
    fn own_openrgb(&self) -> Vec<String> {
        vec![r"C:\app\openrgb\OpenRGB.exe".into()]
    }
    fn safe_start(&self) -> Result<Option<String>, Unreadable> {
        self.safe_start.clone()
    }
    fn file_exists(&self, path: &Path) -> Result<bool, Unreadable> {
        self.files.get(path).cloned().unwrap_or(Ok(true))
    }
    fn fans_file(&self) -> Result<Option<String>, Unreadable> {
        self.fans_file.clone()
    }
    fn service_reset(&self) -> Result<ServiceFiles, Unreadable> {
        self.service_reset.clone()
    }
    fn chip_file(&self) -> Result<Option<String>, Unreadable> {
        self.chip_file.clone()
    }
    fn pawnio_home(&self) -> PathBuf {
        HOME.into()
    }
    fn system_dir(&self) -> PathBuf {
        SYS.into()
    }
}

fn facts() -> DaemonFacts {
    DaemonFacts {
        openrgb: Some(LinkState::Connected),
        devices_connected: 3,
        devices_total: 3,
        service_files_checked: true,
        fans: Some(FanFacts { chip_checked: true, has_chip: true, ..FanFacts::default() }),
        ..DaemonFacts::default()
    }
}

fn scrubber() -> Scrubber {
    Scrubber::new(Some(r"C:\Users\alice".into()), Some("alice".into()), Some("ALICE-PC".into()))
}

fn check(id: CheckId, daemon: Option<DaemonFacts>, pc: Pc) -> CheckResult {
    run_checks(ProblemKind::Other, daemon, Arc::new(pc), &scrubber(), CHECK_LIMIT)
        .checks
        .into_iter()
        .find(|c| c.id == id)
        .expect("the check ran")
}

#[track_caller]
fn says(result: &CheckResult, verdict: CheckVerdict, words: &str) {
    assert_eq!(result.verdict, verdict, "{result:?}");
    let next = result.next.clone().unwrap_or_default();
    assert!(result.summary.contains(words) || next.contains(words), "{words:?} not in {result:?}");
}

use CheckVerdict::{Found, Ok as Fine, Unknown};

fn safe_start(mode: &str, reason: &str, streak: u32, last: &str) -> Result<Option<String>, Unreadable> {
    Ok(Some(format!(r#"{{"mode":"{mode}","reason":{reason},"unclean_streak":{streak},"last_exit":"{last}"}}"#)))
}

#[test]
fn service_running_clean_is_ok() {
    says(&check(CheckId::Service, Some(facts()), Pc::default()), Fine, "safe start is off");
    // One crash, then a clean run in safe start: the streak stays in the file, safe start is off.
    let pc = Pc { safe_start: safe_start("normal", "null", 1, "clean"), ..Pc::default() };
    says(&check(CheckId::Service, Some(facts()), pc), Fine, "safe start is off");
}

#[test]
fn service_stopped_is_found() {
    let got = check(CheckId::Service, None, Pc::default().service(Ok(ServiceState::Stopped)));
    says(&got, Found, "background service is stopped");
    assert!(!got.summary.contains("Windows files"), "{got:?}");
}

#[test]
fn service_stopped_without_the_windows_runtime_says_run_setup() {
    let pc = Pc::default().service(Ok(ServiceState::Stopped)).file(SYS, "msvcp140.dll", Ok(false));
    let got = check(CheckId::Service, None, pc);
    says(&got, Found, "msvcp140.dll");
    says(&got, Found, "Run canvas-rgb setup again");
}

#[test]
fn service_missing_is_found() {
    let pc = Pc::default().service(Ok(ServiceState::Missing));
    says(&check(CheckId::Service, None, pc), Found, "not installed");
}

#[test]
fn service_unreadable_or_changing_is_unknown() {
    says(&check(CheckId::Service, None, Pc::default().service(Err(Unreadable))), Unknown, "Could not check");
    let pc = Pc::default().service(Ok(ServiceState::Changing));
    says(&check(CheckId::Service, None, pc), Unknown, "starting or stopping");
    let pc = Pc { safe_start: Err(Unreadable), ..Pc::default() };
    says(&check(CheckId::Service, Some(facts()), pc), Unknown, "could not be read");
    let pc = Pc { safe_start: Ok(Some("{".into())), ..Pc::default() };
    says(&check(CheckId::Service, Some(facts()), pc), Unknown, "could not be read");
}

#[test]
fn service_safe_start_streak_reports_count() {
    let pc = Pc { safe_start: safe_start("safe", r#""crash_loop""#, 3, "unclean"), ..Pc::default() };
    says(&check(CheckId::Service, Some(facts()), pc), Found, "3 times in a row and is in safe start");
    let pc = Pc { safe_start: safe_start("safe", r#""unclean_once""#, 1, "unclean"), ..Pc::default() };
    says(&check(CheckId::Service, Some(facts()), pc), Found, "stopped unexpectedly and is in safe start");
    let pc = Pc { safe_start: safe_start("safe", r#""user_chose""#, 0, "clean"), ..Pc::default() };
    let got = check(CheckId::Service, Some(facts()), pc);
    says(&got, Found, "because it was chosen");
    assert!(!got.summary.contains("unexpectedly"), "{got:?}");
    let pc = Pc { safe_start: safe_start("normal", "null", 0, "startup_failure"), ..Pc::default() };
    says(&check(CheckId::Service, Some(facts()), pc), Found, "failed to start");
}

#[test]
fn service_running_but_not_answering_is_found() {
    says(&check(CheckId::Service, None, Pc::default()), Found, "got no report");
    let pc = Pc { holder: Ok(PortHolder::Nobody), ..Pc::default() };
    says(&check(CheckId::Service, None, pc), Found, "canvas-rgb is closed");
    let pc = Pc { holder: Err(Unreadable), ..Pc::default() };
    says(&check(CheckId::Service, None, pc), Unknown, "Could not check");
}

/// #1192: Windows says "running" of a service that hangs; only canvas-rgb knows that it does not answer.
#[test]
fn a_service_that_stopped_answering_canvas_rgb_is_found() {
    let hung = || Some(DaemonFacts { service_down: true, service_files_checked: false, fans: None, ..facts() });
    says(&check(CheckId::Service, hung(), Pc::default()), Found, "background service is not answering");
    says(&check(CheckId::Service, hung(), Pc::default()), Found, "restart the PC");
    says(&check(CheckId::Service, hung(), Pc::default().service(Err(Unreadable))), Found, "not answering");
    says(&check(CheckId::Service, hung(), Pc::default().service(Ok(ServiceState::Stopped))), Found, "is stopped");
}

#[test]
fn another_program_on_the_api_port_is_named_even_when_the_service_is_stopped() {
    for state in [ServiceState::Running, ServiceState::Stopped] {
        let pc = Pc { holder: Ok(PortHolder::Other(Some("node.exe".into()))), ..Pc::default() }.service(Ok(state));
        says(&check(CheckId::Service, None, pc), Found, "Another program is using port 9430");
    }
    let pc = Pc { holder: Ok(PortHolder::Other(Some("canvas-rgbd.exe".into()))), ..Pc::default() };
    says(&check(CheckId::Service, None, pc), Found, "another user");
}

#[test]
fn other_rgb_app_running_is_found_and_names_only_running() {
    let mut pc = Pc::default().running(&["iCUE.exe"]);
    pc.registry.apps = vec!["iCUE", "SteelSeries GG"];
    let got = check(CheckId::OtherRgbApp, Some(facts()), pc);
    says(&got, Found, "iCUE");
    assert!(!got.summary.contains("SteelSeries"), "{got:?}");
    let mut pc = Pc::default();
    pc.services.insert(consts::SIGNALRGB_SERVICE, Ok(ServiceState::Running));
    says(&check(CheckId::OtherRgbApp, None, pc), Found, "SignalRGB");
}

#[test]
fn other_rgb_app_maybe_own_openrgb_is_unknown() {
    let got = check(CheckId::OtherRgbApp, None, Pc::default().running(&["OpenRGB.exe"]));
    says(&got, Unknown, "may be canvas-rgb's own");
}

const SVC: u32 = 30004;

/// The service (pid [`SVC`]) and OpenRGB processes `(pid, parent, started, path)`; no path is how
/// Windows shows the service's SYSTEM child to a normal user.
fn under_service(service_started: Option<u64>, openrgb: &[(u32, u32, Option<u64>, Option<&str>)]) -> Pc {
    let service = Proc { name: "canvas-rgb-svc.exe".into(), pid: SVC, parent: 800, created: service_started, path: None };
    let mut all = vec![service];
    all.extend(openrgb.iter().map(|&(pid, parent, created, path)| Proc {
        name: "OpenRGB.exe".into(),
        path: path.map(str::to_string),
        pid,
        parent,
        created,
    }));
    Pc { processes: Procs(Ok(all), Some(SVC)), ..Pc::default() }
}

#[test]
fn the_services_own_openrgb_is_not_other_software() {
    let pc = under_service(Some(100), &[(2, SVC, Some(101), None)]);
    says(&check(CheckId::OtherRgbApp, None, pc), Fine, "None of the known RGB programs");
}

#[test]
fn a_second_openrgb_beside_the_services_own_is_not_hidden() {
    let other = r"D:\tools\OpenRGB.exe";
    let pc = under_service(Some(100), &[(2, SVC, Some(101), None), (3, 900, Some(102), Some(other))]);
    says(&check(CheckId::OtherRgbApp, None, pc), Found, "OpenRGB");
    let pc = under_service(Some(100), &[(2, SVC, Some(101), None), (3, 900, Some(102), None)]);
    says(&check(CheckId::OtherRgbApp, None, pc), Unknown, "may be canvas-rgb's own");
}

#[test]
fn one_and_two_rgb_programs_read_right() {
    let other = Some(r"D:\tools\OpenRGB.exe");
    let mut pc = under_service(Some(100), &[(3, 900, Some(102), other)]);
    let one = check(CheckId::OtherRgbApp, None, pc);
    says(&one, Found, "It can fight");
    assert!(one.next.as_deref().unwrap_or_default().starts_with("Close it,"), "{one:?}");
    pc = under_service(Some(100), &[(3, 900, Some(102), other)]);
    pc.services.insert(consts::SIGNALRGB_SERVICE, Ok(ServiceState::Running));
    let two = check(CheckId::OtherRgbApp, None, pc);
    says(&two, Found, "They can fight");
    assert!(two.next.as_deref().unwrap_or_default().starts_with("Close them,"), "{two:?}");
}

#[test]
fn a_parent_id_that_proves_nothing_is_could_not_tell() {
    // The id was reused: the "parent" started after the child. Then a start time that is missing.
    for (service, child) in [(Some(200), Some(101)), (None, Some(101)), (Some(100), None)] {
        let pc = under_service(service, &[(2, SVC, child, None)]);
        says(&check(CheckId::OtherRgbApp, None, pc), Unknown, "may be canvas-rgb's own");
    }
    // The service manager gives no process for the service.
    let mut pc = under_service(Some(100), &[(2, SVC, Some(101), None)]);
    pc.processes.1 = None;
    says(&check(CheckId::OtherRgbApp, None, pc), Unknown, "may be canvas-rgb's own");
}

#[test]
fn other_rgb_app_unreadable_is_unknown() {
    let pc = Pc { processes: Procs(Err(Unreadable), None), ..Pc::default() };
    says(&check(CheckId::OtherRgbApp, None, pc), Unknown, "Could not read the list of running programs");
    let mut pc = Pc::default();
    pc.registry.broken_uninstall = true;
    says(&check(CheckId::OtherRgbApp, None, pc), Unknown, "installed programs");
    let mut pc = Pc::default();
    pc.services.insert(consts::SIGNALRGB_SERVICE, Err(Unreadable));
    says(&check(CheckId::OtherRgbApp, None, pc), Unknown, "SignalRGB");
    let mut pc = Pc::default();
    pc.registry.apps = vec!["HyperX NGENUITY"];
    says(&check(CheckId::OtherRgbApp, None, pc), Unknown, "HyperX NGENUITY is installed");
}

#[test]
fn other_rgb_app_none_is_ok() {
    says(&check(CheckId::OtherRgbApp, None, Pc::default()), Fine, "None of the known RGB programs");
}

#[test]
fn openrgb_port_closed_is_found() {
    let pc = Pc { openrgb_listening: Ok(false), ..Pc::default() };
    says(&check(CheckId::Openrgb, None, pc), Found, "6742");
    let daemon = DaemonFacts { openrgb: Some(LinkState::Down), ..facts() };
    says(&check(CheckId::Openrgb, Some(daemon), Pc::default()), Found, "cannot reach OpenRGB");
}

#[test]
fn openrgb_port_open_is_ok() {
    says(&check(CheckId::Openrgb, None, Pc::default().running(&["OpenRGB.exe"])), Fine, "is running");
    says(&check(CheckId::Openrgb, Some(facts()), Pc::default()), Fine, "connected to OpenRGB");
}

#[test]
fn openrgb_probe_error_is_unknown() {
    let pc = Pc { openrgb_listening: Err(Unreadable), ..Pc::default() };
    says(&check(CheckId::Openrgb, None, pc), Unknown, "Could not check");
    // Something else holds the port.
    says(&check(CheckId::Openrgb, None, Pc::default()), Unknown, "no OpenRGB program");
    let pc = Pc { processes: Procs(Err(Unreadable), None), ..Pc::default() };
    says(&check(CheckId::Openrgb, None, pc), Unknown, "could not");
    let daemon = DaemonFacts { openrgb: Some(LinkState::Connecting), ..facts() };
    says(&check(CheckId::Openrgb, Some(daemon), Pc::default()), Unknown, "still connecting");
}

#[test]
fn pawnio_missing_is_found_with_link_fix() {
    let mut pc = Pc::default().file(HOME, PAWNIO_LIB, Ok(false));
    pc.registry.pawnio = Some(Ok(false));
    let got = check(CheckId::Pawnio, None, pc);
    says(&got, Found, "is not installed");
    assert_eq!(got.fixes, [FixAction::OpenPawnIoPage]);
    let mut pc = Pc::default();
    pc.registry.pawnio = Some(Ok(false));
    says(&check(CheckId::Pawnio, None, pc), Found, "not installed completely");
}

#[test]
fn pawnio_missing_modules_names_them() {
    let pc = Pc::default().file(HOME, "AMDFamily17.bin", Ok(false));
    let got = check(CheckId::Pawnio, None, pc);
    says(&got, Found, "AMDFamily17.bin");
    assert!(!got.summary.contains(HOME), "no paths: {got:?}");
}

#[test]
fn pawnio_ready_is_ok() {
    says(&check(CheckId::Pawnio, Some(facts()), Pc::default()), Fine, "are installed");
}

#[test]
fn pawnio_ready_but_the_chip_is_not_reached_is_found() {
    let fans = |problem| Some(FanFacts { chip_checked: true, chip_problem: Some(problem), ..FanFacts::default() });
    let daemon = DaemonFacts { fans: fans(ChipProblem::ChipNotFound), ..facts() };
    says(&check(CheckId::Pawnio, Some(daemon), Pc::default()), Fine, "no supported fan chip");
    let daemon = DaemonFacts { fans: fans(ChipProblem::PawnIoUnavailable), ..facts() };
    says(&check(CheckId::Pawnio, Some(daemon), Pc::default()), Found, "could not open it");
}

#[test]
fn pawnio_unreadable_is_unknown() {
    let mut pc = Pc::default();
    pc.registry.pawnio = Some(Err(Unreadable));
    says(&check(CheckId::Pawnio, None, pc), Unknown, "Could not check");
    let pc = Pc::default().file(HOME, "LpcIO.bin", Err(Unreadable));
    says(&check(CheckId::Pawnio, None, pc), Unknown, "Could not check");
}

#[test]
fn device_missing_empty_is_found_with_rescan() {
    let daemon = DaemonFacts { devices_connected: 0, devices_total: 0, ..facts() };
    let got = check(CheckId::DeviceMissing, Some(daemon), Pc::default());
    says(&got, Found, "No devices are showing up");
    assert!(got.fixes.contains(&FixAction::RescanDevices), "{got:?}");
    let daemon = DaemonFacts { devices_connected: 2, ..facts() };
    says(&check(CheckId::DeviceMissing, Some(daemon), Pc::default()), Found, "1 of 3 devices is not connected");
    says(&check(CheckId::DeviceMissing, Some(facts()), Pc::default()), Fine, "3 devices are connected");
    let daemon = DaemonFacts { openrgb: Some(LinkState::Connecting), devices_connected: 0, devices_total: 0, ..facts() };
    says(&check(CheckId::DeviceMissing, Some(daemon), Pc::default()), Unknown, "still looking");
}

#[test]
fn device_missing_daemon_down_is_unknown_without_rescan() {
    let got = check(CheckId::DeviceMissing, None, Pc::default());
    says(&got, Unknown, "cannot be listed");
    assert!(!got.fixes.contains(&FixAction::RescanDevices), "{got:?}");
}

#[test]
fn saved_files_set_aside_is_found() {
    let daemon = DaemonFacts { reset_files: vec!["scenes.json".into()], ..facts() };
    let got = check(CheckId::SavedFiles, Some(daemon), Pc::default());
    says(&got, Found, "scenes.json could not be read and was reset");
    says(&check(CheckId::SavedFiles, Some(facts()), Pc::default()), Fine, "No saved settings file");
    says(&check(CheckId::SavedFiles, None, Pc::default()), Unknown, "cannot be checked");
    let daemon = DaemonFacts { service_files_checked: false, ..facts() };
    says(&check(CheckId::SavedFiles, Some(daemon), Pc::default()), Unknown, "fan settings");
}

#[test]
fn saved_files_from_a_newer_version_are_not_called_reset() {
    let daemon = DaemonFacts { newer_files: vec!["config.toml".into()], ..facts() };
    let got = check(CheckId::SavedFiles, Some(daemon), Pc::default());
    says(&got, Found, "config.toml");
    says(&got, Found, "newer version");
    assert!(!got.summary.contains("reset"), "{got:?}");
}

#[test]
fn one_check_that_hangs_does_not_hold_the_others() {
    let pc = Pc { hang_on_port: true, ..Pc::default() };
    let hang_over = Arc::clone(&pc.hang_over);
    let report = run_checks(ProblemKind::Other, None, Arc::new(pc), &scrubber(), Duration::from_millis(300));
    assert!(!hang_over.load(Ordering::SeqCst), "the report waited for the check that hangs");
    says(&report.checks[0], Unknown, "did not finish in time");
    says(&report.checks[2], Unknown, "no OpenRGB program");
}

#[test]
fn format_for_report_scrubs_output_and_keeps_plain_words() {
    let pc = Pc { holder: Ok(PortHolder::Other(Some("alice-helper.exe".into()))), ..Pc::default() };
    let report = run_checks(ProblemKind::ServiceDown, None, Arc::new(pc), &scrubber(), CHECK_LIMIT);
    let text = format_for_report(&report, &scrubber());
    assert!(text.contains("[Problem] Background service: Another program"), "{text}");
    assert!(!text.to_lowercase().contains("alice"), "{text}");
    assert!(!serde_json::to_string(&report).unwrap().contains("alice"), "{report:?}");
}

#[test]
fn problem_kind_selects_expected_checks() {
    use CheckId::*;
    let ids = |p| {
        run_checks(p, None, Arc::new(Pc::default()), &scrubber(), CHECK_LIMIT)
            .checks
            .iter()
            .map(|c| c.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(ProblemKind::ServiceDown), [Service, OtherRgbApp, Openrgb]);
    assert_eq!(ids(ProblemKind::LightsNotWorking), [OtherRgbApp, Openrgb, Service, DeviceMissing, Pawnio, SavedFiles]);
    assert_eq!(ids(ProblemKind::DeviceMissing), [DeviceMissing, Openrgb, OtherRgbApp, Pawnio]);
    assert_eq!(ids(ProblemKind::FansNotWorking), [Pawnio, Service, SavedFiles]);
    assert_eq!(ids(ProblemKind::Other).len(), 6);
}

#[test]
fn no_answer_ever_says_daemon_and_the_words_are_never_empty() {
    for daemon in [None, Some(facts())] {
        let report = run_checks(ProblemKind::Other, daemon, Arc::new(Pc::default()), &scrubber(), CHECK_LIMIT);
        for c in report.checks {
            assert!(!c.summary.is_empty() && !c.summary.to_lowercase().contains("daemon"), "{c:?}");
        }
    }
}

#[test]
fn the_runtime_file_list_is_setups_list() {
    let lib = include_str!("../../../../installer/lib.ps1");
    let line = lib.lines().find(|l| l.starts_with("$script:VcRuntimeDlls")).expect("the list");
    let names: Vec<&str> = line.split('\'').skip(1).step_by(2).collect();
    assert_eq!(names, VC_RUNTIME_DLLS);
}

fn files(reset: &[&str], repaired: &[&str]) -> Result<ServiceFiles, Unreadable> {
    let names = |list: &[&str]| list.iter().map(|n| n.to_string()).collect();
    Ok(ServiceFiles { reset: names(reset), repaired: names(repaired) })
}

// The review's findings (checks-review.md), one test each.

/// 1: a file the fan service reset counts like one the app reset.
#[test]
fn a_file_the_fan_service_reset_is_found() {
    let pc = Pc { service_reset: files(&["fans.toml"], &[]), ..Pc::default() };
    says(&check(CheckId::SavedFiles, Some(facts()), pc), Found, "fans.toml could not be read and was reset");
    let pc = Pc { service_reset: files(&["chip.toml"], &[]), ..Pc::default() };
    says(&check(CheckId::SavedFiles, None, pc), Found, "chip.toml");
    let pc = Pc { service_reset: Err(Unreadable), ..Pc::default() };
    says(&check(CheckId::SavedFiles, Some(facts()), pc), Unknown, "fan settings");
}

/// 1: what the service leaves behind: a copy beside the file.
#[test]
fn the_services_reset_is_read_from_the_copy_it_leaves() {
    use std::time::{Duration, SystemTime};
    let dir = std::env::temp_dir().join(format!("canvas-rgb-diag-reset-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let fs = RealLogFs::with_owner_check(|_| true);
    assert_eq!(reset_in(&fs, &dir, None), files(&[], &[]));
    // Damaged and not written since: the copy equals the file.
    std::fs::write(dir.join("fans.toml"), "damaged").unwrap();
    std::fs::write(dir.join("fans.toml.corrupt"), "damaged").unwrap();
    assert_eq!(reset_in(&fs, &dir, None), files(&["fans.toml"], &[]));
    // Written since, in this run of the service.
    std::fs::write(dir.join("fans.toml"), "fresh defaults").unwrap();
    let before = SystemTime::now() - Duration::from_secs(3600);
    assert_eq!(reset_in(&fs, &dir, Some(before)), files(&["fans.toml"], &[]));
    // Written since, and the copy is from an earlier run.
    let after = SystemTime::now() + Duration::from_secs(3600);
    assert_eq!(reset_in(&fs, &dir, Some(after)), files(&[], &[]));
    // No start time to tell an old copy from a new one.
    assert_eq!(reset_in(&fs, &dir, None), Err(Unreadable));
    // Files that are not SYSTEM's or the Administrators' are not the service's: nothing is read.
    std::fs::write(dir.join("fans.toml"), "damaged").unwrap();
    assert_eq!(reset_in(&fs, &dir, None), files(&["fans.toml"], &[]));
    let strict = RealLogFs::with_owner_check(|_| false);
    assert_eq!(reset_in(&strict, &dir, None), Err(Unreadable));
    std::fs::remove_dir_all(&dir).unwrap();
}

/// 2: fans nothing drives are a finding, in plain words.
#[test]
fn fans_that_are_not_driven_are_found() {
    let with = |fans| DaemonFacts { fans: Some(fans), ..facts() };
    let base = FanFacts { chip_checked: true, has_chip: true, ..FanFacts::default() };
    let read_only = with(FanFacts { read_only: true, ..base.clone() });
    let got = check(CheckId::Pawnio, Some(read_only), Pc::default());
    says(&got, Found, "only reads the fans on this motherboard, and that is on purpose");
    let handed_back = with(FanFacts { handed_back: 2, ..base.clone() });
    says(&check(CheckId::Pawnio, Some(handed_back), Pc::default()), Found, "2 fans are on the motherboard's own control");
    let unasked = with(FanFacts::default());
    says(&check(CheckId::Pawnio, Some(unasked), Pc::default()), Unknown, "fan chip");
    says(&check(CheckId::Pawnio, None, Pc::default()), Unknown, "cannot be checked");
    let unread = DaemonFacts { fans: None, ..facts() };
    says(&check(CheckId::Pawnio, Some(unread), Pc::default()), Unknown, "cannot be checked");
}

/// 3: after Quit, waiting never starts it.
#[test]
fn after_quit_the_next_step_is_to_open_it() {
    let pc = Pc { holder: Ok(PortHolder::Nobody), ..Pc::default() };
    let got = check(CheckId::Service, None, pc);
    says(&got, Found, "Open canvas-rgb from the Start menu");
    assert!(!got.next.unwrap().contains("Wait"));
}

/// 4: the crash record is on disk, and it is read while canvas-rgb is down.
#[test]
fn crashes_are_told_while_canvas_rgb_is_down() {
    let crashed = safe_start("safe", r#""crash_loop""#, 3, "unclean");
    for (state, holder) in [
        (ServiceState::Stopped, PortHolder::Nobody),
        (ServiceState::Running, PortHolder::Nobody),
        (ServiceState::Running, PortHolder::CanvasRgb),
    ] {
        let pc = Pc { holder: Ok(holder), safe_start: crashed.clone(), ..Pc::default() }.service(Ok(state));
        says(&check(CheckId::Service, None, pc), Found, "stopped unexpectedly 3 times in a row");
    }
    let pc = Pc { safe_start: Err(Unreadable), ..Pc::default() }.service(Ok(ServiceState::Stopped));
    says(&check(CheckId::Service, None, pc), Found, "earlier runs could not be read");
}

/// 5: the words of the buttons, as the app shows them.
#[test]
fn the_next_steps_name_buttons_that_exist() {
    let help = include_str!("../../../../app/web/src/views/HelpView.tsx");
    let rail = include_str!("../../../../app/web/src/shell/Rail.tsx");
    let list = include_str!("../../../../app/web/src/components/DeviceChecklist.tsx");
    let pc = Pc { safe_start: safe_start("safe", r#""crash_loop""#, 2, "unclean"), ..Pc::default() };
    let got = check(CheckId::Service, Some(facts()), pc);
    says(&got, Found, r#"Open Help and About and choose "Restart canvas-rgb normally"."#);
    assert!(help.contains("\"Restart canvas-rgb normally\"") && rail.contains("label: \"Help and About\""));
    let daemon = DaemonFacts { devices_connected: 0, devices_total: 0, ..facts() };
    says(&check(CheckId::DeviceMissing, Some(daemon), Pc::default()), Found, r#""Rescan devices""#);
    assert!(list.contains("Rescan devices"));
}

/// 6: with OpenRGB down the cables are not the reason.
#[test]
fn devices_points_at_openrgb_when_openrgb_is_down() {
    for (connected, total) in [(1, 3), (1, 1), (0, 0)] {
        let daemon = DaemonFacts {
            openrgb: Some(LinkState::Down),
            devices_connected: connected,
            devices_total: total,
            ..facts()
        };
        let got = check(CheckId::DeviceMissing, Some(daemon), Pc::default());
        says(&got, Found, "OpenRGB");
        assert!(!format!("{got:?}").contains("cables"), "{got:?}");
    }
}

/// 8: PawnIO is a problem only where it is needed.
#[test]
fn pawnio_missing_where_nothing_needs_it_is_no_problem() {
    let missing = || {
        let mut pc = Pc::default().file(HOME, PAWNIO_LIB, Ok(false));
        pc.registry.pawnio = Some(Ok(false));
        pc
    };
    let pc = Pc { chip_file: Ok(None), ..missing() };
    let got = check(CheckId::Pawnio, Some(facts()), pc);
    // Missing is never "fine": the released 0.27.1 listed "Fans and PawnIO" under Fine here (#559).
    says(&got, Unknown, "Without it canvas-rgb cannot read or set motherboard fans");
    says(&got, Unknown, "Install PawnIO, then restart the PC.");
    let pc = Pc { chip_file: Err(Unreadable), ..missing() };
    let got = check(CheckId::Pawnio, Some(facts()), pc);
    says(&got, Unknown, "whether this PC needs it");
    assert_eq!(got.fixes, [FixAction::OpenPawnIoPage, FixAction::Retry]);
    let unsupported = DaemonFacts {
        fans: Some(FanFacts { chip_checked: true, chip_problem: Some(ChipProblem::ChipNotFound), ..FanFacts::default() }),
        ..facts()
    };
    let got = check(CheckId::Pawnio, Some(unsupported), Pc::default());
    says(&got, Fine, "no supported fan chip");
}

/// 9: one, two and three files read as sentences.
#[test]
fn saved_files_grammar_holds_for_any_number() {
    let reset = |names: &[&str]| DaemonFacts { reset_files: names.iter().map(|n| n.to_string()).collect(), ..facts() };
    let got = check(CheckId::SavedFiles, Some(reset(&["a.json", "b.json"])), Pc::default());
    says(&got, Found, "a.json and b.json could not be read and were reset. Copies of the old files were kept");
    let got = check(CheckId::SavedFiles, Some(reset(&["a.json", "b.json", "c.json"])), Pc::default());
    says(&got, Found, "a.json, b.json and c.json");
    let newer = DaemonFacts { newer_files: vec!["fans.toml".into(), "chip.toml".into()], ..facts() };
    let got = check(CheckId::SavedFiles, Some(newer), Pc::default());
    says(&got, Found, "fans.toml and chip.toml are from a newer version of canvas-rgb. They were left as they are");
    let both = DaemonFacts { newer_files: vec!["fans.toml".into()], ..reset(&["a.json"]) };
    let got = check(CheckId::SavedFiles, Some(both), Pc::default());
    says(&got, Found, "Set up again what is missing");
    says(&got, Found, "update canvas-rgb");
}

/// 11: a check that hangs is not started again beside itself.
#[test]
fn a_hung_check_is_run_once_however_often_it_is_asked() {
    let pc = Pc { hang_on_port: true, ..Pc::default() };
    let calls = Arc::clone(&pc.port_calls);
    let machine: Arc<dyn Machine> = Arc::new(pc);
    for _ in 0..3 {
        let report = run_checks(
            ProblemKind::ServiceDown,
            None,
            Arc::clone(&machine),
            &scrubber(),
            Duration::from_millis(200),
        );
        says(&report.checks[0], Unknown, "did not finish in time");
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

/// 12: only programs on our own list are named.
#[test]
fn a_program_outside_the_known_list_is_not_named() {
    let pc = Pc { holder: Ok(PortHolder::Other(Some("SecretTool.exe".into()))), ..Pc::default() };
    let got = check(CheckId::Service, None, pc);
    says(&got, Found, "Another program is using port 9430");
    assert!(!format!("{got:?}").contains("SecretTool"), "{got:?}");
    let pc = Pc { holder: Ok(PortHolder::Other(Some("icue.exe".into()))), ..Pc::default() };
    says(&check(CheckId::Service, None, pc), Found, "iCUE");
}

// The second look at the fixes (checks-review.md), and what was decided about it.

fn check_for(problem: ProblemKind, daemon: Option<DaemonFacts>, pc: Pc) -> CheckResult {
    run_checks(problem, daemon, Arc::new(pc), &scrubber(), CHECK_LIMIT)
        .checks
        .into_iter()
        .find(|c| c.id == CheckId::Pawnio)
        .expect("the PawnIO check ran")
}

fn no_pawnio() -> Pc {
    let mut pc = Pc { chip_file: Ok(None), ..Pc::default() }.file(HOME, PAWNIO_LIB, Ok(false));
    pc.registry.pawnio = Some(Ok(false));
    pc
}

const CURVE: &str = "schema_version = 1\nfloor_percent = 20\nactive_profile = \"Default\"\n\
[[profiles]]\nname = \"Default\"\n[profiles.headers.HEADER]\nmode = \"curve\"\n\
points = [{ temp_c = 40.0, percent = 30 }, { temp_c = TOP, percent = 90 }]\n\
[profiles.headers.HEADER.source]\ntype = \"SOURCE\"\n";

fn curve(header: &str, source: &str, top: &str) -> String {
    let name = if source == "board" { "name = \"board_temp0\"\n" } else { "" };
    CURVE.replace("HEADER", header).replace("SOURCE", source).replace("TOP", top) + name
}

#[test]
fn a_repaired_fan_curve_is_not_called_a_reset() {
    let dir = std::env::temp_dir().join(format!("canvas-rgb-diag-repair-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let fs = RealLogFs::with_owner_check(|_| true);
    // A temperature the service repairs: the file loads, and its copy does too.
    let written = curve("cpu_fan", "cpu", "500.0");
    std::fs::write(dir.join("fans.toml"), &written).unwrap();
    std::fs::write(dir.join("fans.toml.corrupt"), &written).unwrap();
    assert_eq!(reset_in(&fs, &dir, None), files(&[], &["fans.toml"]));
    std::fs::remove_dir_all(&dir).unwrap();

    let pc = Pc { service_reset: files(&[], &["fans.toml"]), ..Pc::default() };
    let got = check(CheckId::SavedFiles, Some(facts()), pc);
    says(&got, Found, "repaired");
    says(&got, Found, "Look at the Fans page");
    assert!(!format!("{got:?}").contains("reset"), "{got:?}");
}

#[test]
fn after_a_crash_stop_the_next_step_is_to_sign_in_again() {
    const AGAIN: &str = "sign out of Windows and sign in again, or restart the PC";
    let closed = |record: Result<Option<String>, Unreadable>| {
        let pc = Pc { holder: Ok(PortHolder::Nobody), safe_start: record, ..Pc::default() };
        check(CheckId::Service, None, pc).next.expect("a next step")
    };
    for last in ["unclean", "startup_failure", "unknown"] {
        let next = closed(safe_start("normal", "null", 0, last));
        assert!(next.contains(AGAIN), "{last}: {next}");
        assert!(!next.starts_with("Open canvas-rgb"), "{last}: {next}");
    }
    for record in [safe_start("normal", "null", 0, "clean"), safe_start("normal", "null", 0, "planned"), Ok(None)] {
        assert_eq!(closed(record), "Open canvas-rgb from the Start menu.");
    }
    let next = closed(Err(Unreadable));
    assert!(next.contains("Start menu") && next.contains(AGAIN), "{next}");
    // The service's own refusal, which these words answer.
    assert!(include_str!("../../../canvas-svc/src/daemon.rs").contains("it starts again at the next sign-in"));
}

/// The released 0.27.0 on a clean PC (#559): "Fans aren't working" said "Nothing wrong found" where
/// PawnIO was not installed.
#[test]
fn fans_that_canvas_rgb_cannot_drive_are_found_when_the_fans_are_the_problem() {
    let got = check_for(ProblemKind::FansNotWorking, None, no_pawnio());
    says(&got, Found, "The PawnIO driver is not installed.");
    says(&got, Found, "Install PawnIO, then restart the PC.");
    assert_eq!(got.fixes, [FixAction::OpenPawnIoPage]);
    let unsupported = |graphics_fans| DaemonFacts {
        fans: Some(FanFacts {
            chip_checked: true,
            chip_problem: Some(ChipProblem::ChipNotFound),
            graphics_fans,
            ..FanFacts::default()
        }),
        ..facts()
    };
    let other_board = || Pc { chip_file: Ok(None), ..Pc::default() };
    let got = check_for(ProblemKind::FansNotWorking, Some(unsupported(false)), other_board());
    says(&got, Found, "no supported fan chip");
    says(&got, Found, "BIOS");
    let got = check_for(ProblemKind::FansNotWorking, Some(unsupported(true)), other_board());
    says(&got, Found, "graphics fans");
    // A supported board whose chip did not answer: the service reports it the same way.
    let got = check_for(ProblemKind::FansNotWorking, Some(unsupported(false)), Pc::default());
    says(&got, Found, "could not read its fan chip");
    says(&got, Found, "Restart the PC.");
}

#[test]
fn a_supported_board_without_pawnio_is_a_problem_for_fans() {
    const NEEDS: &str = "Fan control on this motherboard needs PawnIO";
    // Confirmed, from the file as the service writes it (TOML).
    let pc = Pc { chip_file: Pc::default().chip_file, ..no_pawnio() };
    let got = check_for(ProblemKind::FansNotWorking, None, pc);
    says(&got, Found, NEEDS);
    assert_eq!(got.fixes, [FixAction::OpenPawnIoPage]);
    // Never confirmed, but a board canvas-rgb knows.
    let mut pc = no_pawnio();
    pc.registry.board = Some("PRO B850-P WIFI (MS-7E56)");
    let got = check_for(ProblemKind::FansNotWorking, None, pc);
    says(&got, Found, NEEDS);
    says(&got, Found, "Install PawnIO, then restart the PC.");
    let got = check_for(ProblemKind::Other, None, no_pawnio());
    says(&got, Unknown, "Without it canvas-rgb cannot read or set motherboard fans");
    assert_eq!(got.fixes, [FixAction::OpenPawnIoPage]);
    let table = include_str!("../../../canvas-svc/src/board.rs");
    assert!(table.contains(&format!("\"{SUPPORTED_BOARD}\"")));
}

/// Under "something else" a missing PawnIO is a problem only where this PC is known to need it.
#[test]
fn saved_settings_that_follow_a_pawnio_temperature_are_a_problem() {
    let with = |text: String| {
        let pc = Pc { fans_file: Ok(Some(text)), ..no_pawnio() };
        check_for(ProblemKind::Other, None, pc)
    };
    for source in ["cpu", "board"] {
        says(&with(curve("gpu_fan1", source, "80.0")), Found, "read through PawnIO");
    }
    assert_eq!(with(curve("gpu_fan1", "gpu", "80.0")).verdict, Unknown);
    let limit = curve("gpu_fan1", "gpu", "80.0") + "[hot_limits]\ncpu_c = 80.0\n";
    says(&with(limit), Found, "read through PawnIO");
    let pc = Pc { fans_file: Err(Unreadable), ..no_pawnio() };
    says(&check_for(ProblemKind::Other, None, pc), Unknown, "whether this PC needs it");
}

#[test]
fn without_pawnio_the_lights_answer_is_the_checklists() {
    let words = "RAM, motherboard and graphics card lights can also need the PawnIO driver.";
    assert!(include_str!("../../../../app/web/src/components/DeviceChecklist.tsx").contains(words));
    for problem in [ProblemKind::LightsNotWorking, ProblemKind::DeviceMissing] {
        let got = check_for(problem, None, no_pawnio());
        says(&got, Unknown, words);
        says(&got, Unknown, "Install PawnIO, then restart the PC.");
    }
}

#[test]
fn with_pawnio_the_fans_stay_out_of_the_lights_answer() {
    let fans = FanFacts { chip_checked: true, has_chip: true, read_only: true, ..FanFacts::default() };
    let daemon = DaemonFacts { fans: Some(fans), ..facts() };
    for problem in [ProblemKind::LightsNotWorking, ProblemKind::DeviceMissing] {
        let got = check_for(problem, Some(daemon.clone()), Pc::default());
        says(&got, Fine, "are installed");
    }
}

#[test]
fn every_problem_found_has_a_next_step() {
    let base = FanFacts { chip_checked: true, has_chip: true, ..FanFacts::default() };
    let mut daemons = vec![None, Some(facts())];
    for fans in [
        FanFacts { read_only: true, ..base.clone() },
        FanFacts { handed_back: 1, ..base.clone() },
        FanFacts { chip_problem: Some(ChipProblem::ChipNotFound), ..base.clone() },
        FanFacts { chip_problem: Some(ChipProblem::PawnIoUnavailable), ..base.clone() },
    ] {
        daemons.push(Some(DaemonFacts { fans: Some(fans), ..facts() }));
    }
    for openrgb in [Some(LinkState::Down), Some(LinkState::Connected)] {
        daemons.push(Some(DaemonFacts {
            openrgb,
            devices_connected: 0,
            devices_total: 2,
            reset_files: vec!["a.json".into()],
            newer_files: vec!["fans.toml".into()],
            ..facts()
        }));
    }
    let pcs: [fn() -> Pc; 9] = [
        Pc::default,
        no_pawnio,
        || Pc { chip_file: Pc::default().chip_file, ..no_pawnio() },
        || Pc::default().file(HOME, "LpcIO.bin", Ok(false)),
        || Pc { openrgb_listening: Ok(false), ..Pc::default() }.service(Ok(ServiceState::Stopped)),
        || Pc { holder: Ok(PortHolder::Nobody), ..Pc::default() }.service(Ok(ServiceState::Missing)),
        || Pc { holder: Ok(PortHolder::Other(None)), service_reset: files(&["chip.toml"], &[]), ..Pc::default() },
        || Pc { safe_start: safe_start("safe", "null", 1, "unclean"), ..Pc::default() }.running(&["iCUE.exe"]),
        || Pc { safe_start: safe_start("normal", "null", 0, "startup_failure"), ..Pc::default() },
    ];
    use ProblemKind::*;
    for problem in [ServiceDown, LightsNotWorking, DeviceMissing, FansNotWorking, Other] {
        for daemon in &daemons {
            for pc in pcs {
                let report = run_checks(problem, daemon.clone(), Arc::new(pc()), &scrubber(), CHECK_LIMIT);
                for c in report.checks {
                    assert!(c.verdict != Found || c.next.as_deref().is_some_and(|n| !n.is_empty()), "{problem:?} {c:?}");
                }
            }
        }
    }
}
