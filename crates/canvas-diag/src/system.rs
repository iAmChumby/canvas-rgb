//! The system facts a bug report and the start-up log carry (#1079): Windows edition and build,
//! motherboard maker and model, graphics card names, and which of a FIXED list of RGB apps are
//! installed or running.
//!
//! Read-only and no administrator needed: the registry and a process snapshot, nothing spawned
//! (no PowerShell, no WMI). Both reads go through the [`Registry`] and [`Processes`] seams so
//! every case (found, not found, unreadable) runs on fakes in the tests.
//!
//! Privacy (docs/privacy.md, row 7): only the facts above. Installed software outside
//! [`KNOWN_APPS`] is never listed; no serial, device id, path, user name or machine name is
//! kept. A path is read only to tell canvas-rgb's own OpenRGB from another copy, and is never
//! stored in the output. A failed read says "could not be read", never "not installed".
//!
//! The reads block: call them off async threads (`spawn_blocking`).

use crate::scrub::Scrubber;

/// Which registry hive a read targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Hive {
    Machine,
    User,
}

/// A read that could not be done (access refused, API failure). A missing key or value is NOT
/// an error: it is `Ok(None)` / an empty list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unreadable;

/// The registry seam.
pub trait Registry {
    /// A string value, `Ok(None)` when the key or value does not exist.
    fn string(&self, hive: Hive, key: &str, value: &str) -> Result<Option<String>, Unreadable>;
    /// The names of a key's subkeys; empty when the key does not exist.
    fn subkeys(&self, hive: Hive, key: &str) -> Result<Vec<String>, Unreadable>;
}

/// One running process: its file name and, only for OpenRGB, its full path when Windows
/// would give it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Proc {
    pub name: String,
    pub path: Option<String>,
    pub pid: u32,
    /// The id of the process that started this one. Windows reuses ids, so it may name a later,
    /// unrelated process.
    pub parent: u32,
    /// When it started, as Windows file time; read only where a parent has to be proven.
    pub created: Option<u64>,
}

/// The process-list seam.
pub trait Processes {
    fn running(&self) -> Result<Vec<Proc>, Unreadable>;
    /// The process id the service manager gives for the running canvas-rgb service.
    fn service_pid(&self) -> Option<u32> {
        None
    }
}

/// One app of the fixed list.
pub struct KnownApp {
    pub name: &'static str,
    /// Process file names, matched whole and case-insensitively.
    pub processes: &'static [&'static str],
    /// Lower-case fragments of the Add/Remove Programs `DisplayName`.
    pub display_names: &'static [&'static str],
}

/// The fixed list. Process names come from the sources in `.build/reports/system-facts.md`;
/// an app with no process name there is detected as installed only (DisplayName match), and the
/// text says it could not check whether that app is running.
pub const KNOWN_APPS: &[KnownApp] = &[
    KnownApp { name: "SignalRGB", processes: &["SignalRgb.exe"], display_names: &["signalrgb"] },
    KnownApp { name: "OpenRGB", processes: &["OpenRGB.exe"], display_names: &["openrgb"] },
    KnownApp { name: "iCUE", processes: &["iCUE.exe", "Corsair.Service.exe"], display_names: &["icue"] },
    KnownApp {
        name: "Armoury Crate / Aura",
        processes: &["LightingService.exe", "ArmouryCrate.UserSessionHelper.exe"],
        display_names: &["armoury crate", "asus aura"],
    },
    KnownApp {
        name: "MSI Center / Mystic Light",
        processes: &["MSI.CentralServer.exe"],
        display_names: &["msi center", "mystic light"],
    },
    KnownApp {
        name: "Gigabyte Control Center / RGB Fusion",
        processes: &[],
        display_names: &["gigabyte control center", "rgb fusion"],
    },
    KnownApp { name: "ASRock Polychrome", processes: &[], display_names: &["polychrome"] },
    KnownApp {
        name: "Razer Synapse",
        processes: &["Razer Synapse Service.exe", "Razer Synapse 3.exe", "RazerAppEngine.exe"],
        display_names: &["razer synapse"],
    },
    KnownApp {
        name: "Logitech G HUB",
        processes: &["lghub.exe", "lghub_agent.exe"],
        display_names: &["logitech g hub"],
    },
    KnownApp {
        name: "SteelSeries GG",
        processes: &["SteelSeriesGG.exe", "SteelSeriesEngine.exe"],
        display_names: &["steelseries gg"],
    },
    KnownApp {
        name: "NZXT CAM",
        processes: &["NZXT CAM.exe"],
        display_names: &["nzxt cam"],
    },
    KnownApp { name: "L-Connect", processes: &["L-Connect 3.exe"], display_names: &["l-connect"] },
    KnownApp { name: "HyperX NGENUITY", processes: &[], display_names: &["hyperx ngenuity"] },
];

const BIOS_KEY: &str = r"HARDWARE\DESCRIPTION\System\BIOS";
const DISPLAY_CLASS_KEY: &str =
    r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
const UNINSTALL_64: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
const UNINSTALL_32: &str = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";
const UNINSTALL_USER: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const NT_KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";

/// What one app looked like.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppState {
    pub name: &'static str,
    pub running: Running,
    pub installed: bool,
}

/// Whether an app's process was seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Running {
    /// The process list was read and none of the app's known process names was in it.
    No,
    /// The process list could not be read, or no process name is known for this app.
    NotChecked,
    Yes,
    /// OpenRGB whose path could not be read: it may be the copy canvas-rgb runs itself.
    MaybeOwn,
}

/// The finished facts. `None` / `Err` mean the read failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemFacts {
    pub windows: Option<String>,
    /// `Ok(None)`: the registry answered but holds no board name.
    pub motherboard: Result<Option<String>, Unreadable>,
    pub gpus: Result<Vec<String>, Unreadable>,
    pub apps: Vec<AppState>,
    /// The process list could not be read.
    pub processes_unreadable: bool,
    /// At least one Uninstall key could not be read.
    pub installed_unreadable: bool,
}

/// Collects everything. `include_user_hive` is false in the Windows service, which runs as
/// SYSTEM: its HKCU is not the person's, so per-user installs are left out and the text says so.
/// `own_openrgb` are the exact paths of canvas-rgb's own OpenRGB.
pub fn collect(
    registry: &dyn Registry,
    processes: &dyn Processes,
    include_user_hive: bool,
    own_openrgb: &[String],
) -> SystemFacts {
    let windows = windows_version(registry);
    let motherboard = motherboard(registry);
    let gpus = gpus(registry);

    let mut installed_unreadable = false;
    let mut display_names: Vec<String> = Vec::new();
    let mut roots: Vec<(Hive, &str)> = vec![(Hive::Machine, UNINSTALL_64), (Hive::Machine, UNINSTALL_32)];
    if include_user_hive {
        roots.push((Hive::User, UNINSTALL_USER));
    }
    for (hive, root) in roots {
        match registry.subkeys(hive, root) {
            Err(Unreadable) => installed_unreadable = true,
            Ok(subs) => {
                for sub in subs {
                    // One unreadable entry is skipped; the rest of the list still counts.
                    if let Ok(Some(name)) = registry.string(hive, &format!(r"{root}\{sub}"), "DisplayName") {
                        display_names.push(name.to_lowercase());
                    }
                }
            }
        }
    }

    let (procs, processes_unreadable) = match processes.running() {
        Ok(p) => (p, false),
        Err(Unreadable) => (Vec::new(), true),
    };

    let service_pid = processes.service_pid();
    let apps = KNOWN_APPS
        .iter()
        .map(|app| {
            let installed =
                display_names.iter().any(|n| app.display_names.iter().any(|d| n.contains(d)));
            let running = if processes_unreadable || app.processes.is_empty() {
                Running::NotChecked
            } else {
                running_state(app, &procs, own_openrgb, service_pid)
            };
            AppState { name: app.name, running, installed }
        })
        .collect();
    SystemFacts { windows, motherboard, gpus, apps, processes_unreadable, installed_unreadable }
}

fn norm_path(p: &str) -> String {
    p.replace('/', "\\").to_lowercase()
}

/// The Windows service's program file.
const SERVICE_EXE: &str = "canvas-rgb-svc.exe";

/// Whether the running canvas-rgb service started `child`. Windows shows a normal user no path for
/// the service's SYSTEM programs, but it does show who started them. A parent id is only an id: the
/// process holding it must be the service and must have started no later than the child.
fn started_by_service(child: &Proc, procs: &[Proc], service_pid: Option<u32>) -> bool {
    let Some(service) = service_pid.filter(|pid| *pid == child.parent) else { return false };
    procs.iter().any(|p| {
        p.pid == service
            && p.name.eq_ignore_ascii_case(SERVICE_EXE)
            && matches!((p.created, child.created), (Some(parent), Some(child)) if parent <= child)
    })
}

fn running_state(app: &KnownApp, procs: &[Proc], own_openrgb: &[String], service_pid: Option<u32>) -> Running {
    let own: Vec<String> = own_openrgb.iter().map(|p| norm_path(p)).collect();
    let mut state = Running::No;
    for p in procs {
        if !app.processes.iter().any(|n| n.eq_ignore_ascii_case(&p.name)) {
            continue;
        }
        if app.name == "OpenRGB" {
            match &p.path {
                Some(path) if own.contains(&norm_path(path)) => continue,
                Some(_) => return Running::Yes,
                None if started_by_service(p, procs, service_pid) => continue,
                None => state = Running::MaybeOwn,
            }
        } else {
            return Running::Yes;
        }
    }
    state
}

/// Windows edition and build, e.g. `Windows 11 Home 10.0.26300`.
pub fn windows_version(registry: &dyn Registry) -> Option<String> {
    let read = |name: &str| registry.string(Hive::Machine, NT_KEY, name).ok().flatten();
    let build = read("CurrentBuild")?;
    let build_number = build.parse::<u32>().unwrap_or(0);
    let label = os_label(read("ProductName"), build_number);
    // CurrentVersion is 6.3 on some Windows 10/11 installs; people know 10.0 (#574 R7).
    let version = read("CurrentVersion").filter(|v| v.starts_with("10.")).unwrap_or_else(|| "10.0".to_string());
    Some(format!("{label} {version}.{build}"))
}

/// The label people know, from the build number when ProductName is absent or stale. Build
/// 22000 is the first Windows 11 build; earlier builds are Windows 10.
pub fn os_label(product: Option<String>, build_number: u32) -> String {
    let mut label = match product {
        Some(name) if !name.trim().is_empty() => name,
        _ => {
            if build_number >= 22000 {
                "Windows 11".to_string()
            } else {
                "Windows 10".to_string()
            }
        }
    };
    if build_number >= 22000 && label.contains("Windows 10") {
        label = label.replacen("Windows 10", "Windows 11", 1);
    }
    label
}

/// The motherboard product name (`BaseBoardProduct`) alone, for matching against board lists.
/// Cleaned with `canvas_proto::text::device_name` so control, invisible and right-to-left
/// characters are removed and long values are capped.
pub fn board_product(registry: &dyn Registry) -> Result<Option<String>, Unreadable> {
    Ok(registry
        .string(Hive::Machine, BIOS_KEY, "BaseBoardProduct")?
        .map(|s| canvas_proto::text::device_name(&s))
        .filter(|s| !s.is_empty()))
}

fn motherboard(registry: &dyn Registry) -> Result<Option<String>, Unreadable> {
    let maker = registry.string(Hive::Machine, BIOS_KEY, "BaseBoardManufacturer")?;
    let model = registry.string(Hive::Machine, BIOS_KEY, "BaseBoardProduct")?;
    let parts: Vec<String> = [maker, model]
        .into_iter()
        .flatten()
        .map(|s| clean_free_text(&s))
        .filter(|s| !s.is_empty())
        .collect();
    Ok((!parts.is_empty()).then(|| parts.join(" ")))
}

fn gpus(registry: &dyn Registry) -> Result<Vec<String>, Unreadable> {
    let subs = registry.subkeys(Hive::Machine, DISPLAY_CLASS_KEY)?;
    let mut names: Vec<String> = Vec::new();
    for sub in subs {
        // Only the numbered adapter keys (0000, 0001, ...); "Configuration" and "Properties" are not cards.
        if sub.len() != 4 || !sub.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let key = format!(r"{DISPLAY_CLASS_KEY}\{sub}");
        // Remote-desktop and headset apps register virtual displays here, and naming one would name
        // an installed app. Only an adapter on the PCI bus is a card. The id itself is not kept.
        let on_pci = matches!(registry.string(Hive::Machine, &key, "MatchingDeviceId"),
            Ok(Some(id)) if id.to_ascii_lowercase().starts_with(r"pci\"));
        if !on_pci {
            continue;
        }
        let Ok(Some(desc)) = registry.string(Hive::Machine, &key, "DriverDesc")
        else {
            continue; // unreadable subkey: skipped
        };
        let desc = clean_free_text(&desc);
        if !desc.is_empty() && !names.iter().any(|n| n.eq_ignore_ascii_case(&desc)) {
            names.push(desc);
        }
    }
    Ok(names)
}

/// Free text from a registry value or a vendor. A newline would add a row to the report's
/// table and a pipe would add a cell, so control characters become spaces and pipes are escaped.
/// Consecutive spaces collapse so the line stays compact.
pub fn clean_free_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for ch in text.chars() {
        if ch.is_control() {
            space = true;
        } else if ch == '|' {
            if space && !out.is_empty() {
                out.push(' ');
            }
            space = false;
            out.push_str("\\|");
        } else if ch.is_whitespace() {
            space = true;
        } else {
            if space && !out.is_empty() {
                out.push(' ');
            }
            space = false;
            out.push(ch);
        }
    }
    out
}

impl SystemFacts {
    /// The report's motherboard and graphics lines, scrubbed last.
    pub fn hardware_lines(&self, scrubber: &Scrubber) -> String {
        let board = match &self.motherboard {
            Ok(Some(b)) => b.clone(),
            Ok(None) => "none reported by this PC".to_string(),
            Err(Unreadable) => "could not be read".to_string(),
        };
        let gpu = match &self.gpus {
            Ok(g) if g.is_empty() => "none reported by this PC".to_string(),
            Ok(g) => g.join("; "),
            Err(Unreadable) => "could not be read".to_string(),
        };
        scrubber.scrub(&format!("- Motherboard: {board}\n- Graphics card: {gpu}"))
    }

    /// The "Other RGB apps" text, scrubbed last. `user_installs_left_out` adds the note the
    /// service log needs.
    pub fn other_rgb_text(&self, scrubber: &Scrubber, user_installs_left_out: bool) -> String {
        let mut lines: Vec<String> = Vec::new();
        for app in &self.apps {
            let words = match (app.running, app.installed) {
                (Running::Yes, true) => "running, installed",
                (Running::Yes, false) => "running",
                (Running::MaybeOwn, true) => "installed; a copy is running, may be canvas-rgb's own",
                (Running::MaybeOwn, false) => "running, may be canvas-rgb's own",
                (Running::No, true) => "installed, not seen running",
                (Running::NotChecked, true) => "installed, could not check if it is running",
                (Running::No | Running::NotChecked, false) => continue,
            };
            lines.push(format!("- {}: {words}", app.name));
        }
        let both_failed = self.processes_unreadable && self.installed_unreadable && lines.is_empty();
        let mut notes: Vec<&str> = Vec::new();
        if both_failed {
            // The one line below says it all.
        } else if self.processes_unreadable {
            notes.push("Which apps are running could not be read.");
        }
        if self.installed_unreadable && !both_failed {
            notes.push("The installed-apps list could not be fully read.");
        }
        if user_installs_left_out {
            notes.push("Apps installed for one user only are not checked here.");
        }
        if lines.is_empty() {
            let head = if both_failed {
                "Other RGB apps could not be read."
            } else if notes.is_empty() {
                "none of the known apps found"
            } else {
                "none of the known apps found in what could be read"
            };
            lines.push(head.to_string());
        }
        lines.extend(notes.into_iter().map(|n| format!("- {n}")));
        scrubber.scrub(&lines.join("\n"))
    }

    /// One log line for the daemon and the service start.
    pub fn log_line(&self, scrubber: &Scrubber, user_installs_left_out: bool) -> String {
        let windows = self.windows.clone().unwrap_or_else(|| "could not be read".into());
        let flat = |text: String| text.lines().map(|l| l.trim_start_matches("- ")).collect::<Vec<_>>().join("; ");
        let hardware = flat(self.hardware_lines(scrubber));
        let apps = flat(self.other_rgb_text(scrubber, user_installs_left_out));
        scrubber.scrub(&format!("Windows: {windows}; {hardware}; Other RGB apps: {apps}"))
    }
}

/// canvas-rgb's own OpenRGB: `CANVAS_RGB_OPENRGB`, and `openrgb\OpenRGB.exe` beside the
/// running program (the daemon, the tray and the service all live in one folder).
pub fn own_openrgb_paths() -> Vec<String> {
    let mut out = Vec::new();
    if let Some(p) = std::env::var_os("CANVAS_RGB_OPENRGB").filter(|p| !p.is_empty()) {
        out.push(p.to_string_lossy().into_owned());
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())) {
        out.push(dir.join("openrgb").join("OpenRGB.exe").to_string_lossy().into_owned());
    }
    out
}

/// Reads the real machine. The one call every caller makes, on a blocking thread.
pub fn collect_real(include_user_hive: bool) -> SystemFacts {
    collect(&RealRegistry, &RealProcesses, include_user_hive, &own_openrgb_paths())
}

/// The real registry.
pub struct RealRegistry;
/// The real process list.
pub struct RealProcesses;

#[cfg(windows)]
pub(crate) use real::{service_started, service_status};

#[cfg(not(windows))]
pub(crate) fn service_started() -> Option<std::time::SystemTime> {
    None
}

#[cfg(windows)]
mod real {
    use super::*;
    use std::time::Duration;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER,
        HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ, REG_EXPAND_SZ, REG_VALUE_TYPE,
    };
    use windows::Win32::Foundation::ERROR_SERVICE_DOES_NOT_EXIST;
    use windows::Win32::System::Services::{
        CloseServiceHandle, OpenSCManagerW, OpenServiceW, QueryServiceStatusEx, SC_MANAGER_CONNECT,
        SC_STATUS_PROCESS_INFO, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_STATUS_PROCESS,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    const NOT_FOUND: u32 = 2;
    const PATH_NOT_FOUND: u32 = 3;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn root(hive: Hive) -> HKEY {
        match hive {
            Hive::Machine => HKEY_LOCAL_MACHINE,
            Hive::User => HKEY_CURRENT_USER,
        }
    }

    /// Opens a key read-only. `Ok(None)` when it does not exist.
    unsafe fn open(hive: Hive, key: &str) -> Result<Option<HKEY>, Unreadable> {
        let path = wide(key);
        let mut handle = HKEY::default();
        let code = RegOpenKeyExW(root(hive), PCWSTR(path.as_ptr()), None, KEY_READ, &mut handle).0;
        match code {
            0 => Ok(Some(handle)),
            NOT_FOUND | PATH_NOT_FOUND => Ok(None),
            _ => Err(Unreadable),
        }
    }

    impl Registry for RealRegistry {
        fn string(&self, hive: Hive, key: &str, value: &str) -> Result<Option<String>, Unreadable> {
            unsafe {
                let Some(handle) = open(hive, key)? else { return Ok(None) };
                let name = wide(value);
                let mut kind = REG_VALUE_TYPE(0);
                let mut size: u32 = 0;
                let first = RegQueryValueExW(handle, PCWSTR(name.as_ptr()), None, Some(&mut kind), None, Some(&mut size)).0;
                let result = if first == NOT_FOUND {
                    Ok(None)
                } else if first != 0 || (kind != REG_SZ && kind != REG_EXPAND_SZ) {
                    Err(Unreadable)
                } else if size == 0 {
                    Ok(None)
                } else {
                    let mut buffer = vec![0u16; (size as usize / 2) + 1];
                    let mut written = size;
                    let code = RegQueryValueExW(
                        handle,
                        PCWSTR(name.as_ptr()),
                        None,
                        None,
                        Some(buffer.as_mut_ptr().cast::<u8>()),
                        Some(&mut written),
                    )
                    .0;
                    if code != 0 {
                        Err(Unreadable)
                    } else {
                        let text = String::from_utf16_lossy(&buffer).trim_matches('\0').trim().to_string();
                        Ok((!text.is_empty()).then_some(text))
                    }
                };
                let _ = RegCloseKey(handle);
                result
            }
        }

        fn subkeys(&self, hive: Hive, key: &str) -> Result<Vec<String>, Unreadable> {
            unsafe {
                let Some(handle) = open(hive, key)? else { return Ok(Vec::new()) };
                let mut out = Vec::new();
                let mut index = 0u32;
                let result = loop {
                    let mut name = [0u16; 256];
                    let mut len = name.len() as u32;
                    let code = RegEnumKeyExW(
                        handle,
                        index,
                        Some(windows::core::PWSTR(name.as_mut_ptr())),
                        &mut len,
                        None,
                        None,
                        None,
                        None,
                    )
                    .0;
                    match code {
                        0 => out.push(String::from_utf16_lossy(&name[..len as usize])),
                        259 => break Ok(out), // ERROR_NO_MORE_ITEMS
                        234 => {}             // ERROR_MORE_DATA: a name over 255 characters is no app key; skip it
                        _ => break Err(Unreadable),
                    }
                    index += 1;
                };
                let _ = RegCloseKey(handle);
                result
            }
        }
    }

    /// What the service manager says about one service: `Ok(None)` when it is not installed.
    pub(crate) fn service_status(name: &str) -> Result<Option<SERVICE_STATUS_PROCESS>, Unreadable> {
        let name = wide(name);
        // SAFETY: `name` is NUL-terminated, both handles are closed here, and the buffer is exactly
        // the structure `SC_STATUS_PROCESS_INFO` fills.
        unsafe {
            let manager = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT).map_err(|_| Unreadable)?;
            let answer = match OpenServiceW(manager, PCWSTR(name.as_ptr()), SERVICE_QUERY_STATUS) {
                Err(e) if e.code() == ERROR_SERVICE_DOES_NOT_EXIST.to_hresult() => Ok(None),
                Err(_) => Err(Unreadable),
                Ok(service) => {
                    let mut status = SERVICE_STATUS_PROCESS::default();
                    let mut needed = 0u32;
                    let buffer = std::slice::from_raw_parts_mut(
                        std::ptr::addr_of_mut!(status).cast::<u8>(),
                        std::mem::size_of::<SERVICE_STATUS_PROCESS>(),
                    );
                    let read = QueryServiceStatusEx(service, SC_STATUS_PROCESS_INFO, Some(buffer), &mut needed);
                    let _ = CloseServiceHandle(service);
                    read.map_err(|_| Unreadable).map(|()| Some(status))
                }
            };
            let _ = CloseServiceHandle(manager);
            answer
        }
    }

    #[link(name = "ntdll")]
    extern "system" {
        fn NtQuerySystemInformation(class: u32, info: *mut std::ffi::c_void, length: u32, needed: *mut u32) -> i32;
    }

    /// Every process's start time, by (id, parent id). The system process table, because a normal
    /// user may not open a SYSTEM process to ask it. Empty when the table cannot be read.
    fn start_times() -> std::collections::HashMap<(u32, u32), u64> {
        const PROCESS_TABLE: u32 = 5;
        const LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
        // Offsets in the 64-bit SYSTEM_PROCESS_INFORMATION.
        const CREATE_TIME: usize = 32;
        const PROCESS_ID: usize = 80;
        const PARENT_ID: usize = 88;
        let mut out = std::collections::HashMap::new();
        let mut buffer = vec![0u64; 64 * 1024];
        for _ in 0..4 {
            let mut needed = 0u32;
            let length = (buffer.len() * 8) as u32;
            // SAFETY: the buffer is `length` bytes and `needed` is a valid out-parameter.
            let status = unsafe { NtQuerySystemInformation(PROCESS_TABLE, buffer.as_mut_ptr().cast(), length, &mut needed) };
            if status == LENGTH_MISMATCH {
                buffer = vec![0u64; needed as usize / 8 + 8 * 1024];
                continue;
            }
            if status != 0 {
                break;
            }
            // SAFETY: the same memory as bytes.
            let bytes = unsafe { std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>(), length as usize) };
            let word = |at: usize| bytes.get(at..at + 8).and_then(|b| b.try_into().ok()).map(u64::from_le_bytes);
            let mut entry = 0usize;
            while let (Some(created), Some(pid), Some(parent)) =
                (word(entry + CREATE_TIME), word(entry + PROCESS_ID), word(entry + PARENT_ID))
            {
                out.insert((pid as u32, parent as u32), created);
                let next = bytes.get(entry..entry + 4).and_then(|b| b.try_into().ok()).map_or(0, u32::from_le_bytes);
                if next == 0 {
                    break;
                }
                entry += next as usize;
            }
            break;
        }
        out
    }

    /// When the running canvas-rgb service started.
    pub(crate) fn service_started() -> Option<std::time::SystemTime> {
        // Seconds between 1601, where Windows file time starts, and 1970.
        const TO_UNIX: u64 = 11_644_473_600;
        let pid = RealProcesses.service_pid()?;
        let started = start_times().into_iter().find(|((p, _), _)| *p == pid)?.1;
        let unix = Duration::from_nanos((started % 10_000_000) * 100)
            + Duration::from_secs((started / 10_000_000).checked_sub(TO_UNIX)?);
        Some(std::time::UNIX_EPOCH + unix)
    }

    impl Processes for RealProcesses {
        fn service_pid(&self) -> Option<u32> {
            let status = service_status(canvas_proto::consts::SERVICE_NAME).ok().flatten()?;
            (status.dwCurrentState == SERVICE_RUNNING && status.dwProcessId != 0).then_some(status.dwProcessId)
        }

        fn running(&self) -> Result<Vec<Proc>, Unreadable> {
            unsafe {
                let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).map_err(|_| Unreadable)?;
                let mut entry = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
                if Process32FirstW(snapshot, &mut entry).is_err() {
                    let _ = CloseHandle(snapshot);
                    return Err(Unreadable);
                }
                let mut out = Vec::new();
                loop {
                    let len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
                    let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                    // A path is asked for only when the name is OpenRGB's, to tell canvas-rgb's
                    // own copy from another one.
                    let path = if name.eq_ignore_ascii_case("OpenRGB.exe") { image_path(entry.th32ProcessID) } else { None };
                    out.push(Proc {
                        name,
                        path,
                        pid: entry.th32ProcessID,
                        parent: entry.th32ParentProcessID,
                        created: None,
                    });
                    if Process32NextW(snapshot, &mut entry).is_err() {
                        break;
                    }
                }
                let _ = CloseHandle(snapshot);
                // Start times are only needed to prove who started an OpenRGB with no path.
                if out.iter().any(|p| p.path.is_none() && p.name.eq_ignore_ascii_case("OpenRGB.exe")) {
                    let times = start_times();
                    for p in &mut out {
                        p.created = times.get(&(p.pid, p.parent)).copied();
                    }
                }
                Ok(out)
            }
        }
    }

    unsafe fn image_path(pid: u32) -> Option<String> {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, PROCESS_NAME_FORMAT(0), windows::core::PWSTR(buffer.as_mut_ptr()), &mut len);
        let _ = CloseHandle(handle);
        ok.ok()?;
        Some(String::from_utf16_lossy(&buffer[..len as usize]))
    }
}

#[cfg(not(windows))]
impl Registry for RealRegistry {
    fn string(&self, _: Hive, _: &str, _: &str) -> Result<Option<String>, Unreadable> {
        Err(Unreadable)
    }
    fn subkeys(&self, _: Hive, _: &str) -> Result<Vec<String>, Unreadable> {
        Err(Unreadable)
    }
}

#[cfg(not(windows))]
impl Processes for RealProcesses {
    fn running(&self) -> Result<Vec<Proc>, Unreadable> {
        Err(Unreadable)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct FakeRegistry {
        values: HashMap<(Hive, String, String), Result<Option<String>, Unreadable>>,
        subs: HashMap<(Hive, String), Result<Vec<String>, Unreadable>>,
    }
    impl FakeRegistry {
        fn value(mut self, hive: Hive, key: &str, name: &str, v: &str) -> Self {
            self.values.insert((hive, key.into(), name.into()), Ok(Some(v.into())));
            self
        }
        fn broken_value(mut self, hive: Hive, key: &str, name: &str) -> Self {
            self.values.insert((hive, key.into(), name.into()), Err(Unreadable));
            self
        }
        fn subs(mut self, hive: Hive, key: &str, names: &[&str]) -> Self {
            self.subs.insert((hive, key.into()), Ok(names.iter().map(|s| s.to_string()).collect()));
            self
        }
        fn broken_subs(mut self, hive: Hive, key: &str) -> Self {
            self.subs.insert((hive, key.into()), Err(Unreadable));
            self
        }
        fn gpu(self, sub: &str, id: &str, desc: &str) -> Self {
            let key = format!(r"{DISPLAY_CLASS_KEY}\{sub}");
            self.value(Hive::Machine, &key, "MatchingDeviceId", id).value(Hive::Machine, &key, "DriverDesc", desc)
        }
        fn app(self, hive: Hive, root: &str, id: &str, display: &str) -> Self {
            let key = format!(r"{root}\{id}");
            self.value(hive, &key, "DisplayName", display)
        }
    }
    impl Registry for FakeRegistry {
        fn string(&self, hive: Hive, key: &str, value: &str) -> Result<Option<String>, Unreadable> {
            self.values.get(&(hive, key.into(), value.into())).cloned().unwrap_or(Ok(None))
        }
        fn subkeys(&self, hive: Hive, key: &str) -> Result<Vec<String>, Unreadable> {
            self.subs.get(&(hive, key.into())).cloned().unwrap_or(Ok(Vec::new()))
        }
    }

    struct FakeProcs(Result<Vec<Proc>, Unreadable>);
    impl Processes for FakeProcs {
        fn running(&self) -> Result<Vec<Proc>, Unreadable> {
            self.0.clone()
        }
    }
    fn proc(name: &str) -> Proc {
        Proc { name: name.into(), ..Proc::default() }
    }
    fn scrubber() -> Scrubber {
        Scrubber::new(Some(r"C:\Users\alice".into()), Some("alice".into()), Some("ALICE-PC".into()))
    }
    const OWN: &str = r"C:\Program Files\canvas-rgb\openrgb\OpenRGB.exe";
    fn own() -> Vec<String> {
        vec![OWN.to_string()]
    }

    #[test]
    fn found_apps_are_named_running_and_installed() {
        let reg = FakeRegistry::default()
            .subs(Hive::Machine, UNINSTALL_64, &["a", "b"])
            .app(Hive::Machine, UNINSTALL_64, "a", "SignalRGB")
            .app(Hive::Machine, UNINSTALL_64, "b", "Microsoft Edge");
        let procs = FakeProcs(Ok(vec![proc("SignalRgb.exe"), proc("chrome.exe")]));
        let facts = collect(&reg, &procs, true, &own());
        let text = facts.other_rgb_text(&scrubber(), false);
        assert_eq!(text, "- SignalRGB: running, installed");
        assert!(!text.contains("Edge"), "software outside the list is never named: {text}");
    }

    #[test]
    fn nothing_found_says_so_only_when_the_check_worked() {
        let facts = collect(&FakeRegistry::default(), &FakeProcs(Ok(vec![])), true, &own());
        assert_eq!(facts.other_rgb_text(&scrubber(), false), "none of the known apps found");
    }

    #[test]
    fn unreadable_is_never_reported_as_none() {
        let reg = FakeRegistry::default()
            .broken_subs(Hive::Machine, UNINSTALL_64)
            .broken_subs(Hive::Machine, UNINSTALL_32)
            .broken_subs(Hive::User, UNINSTALL_USER);
        let facts = collect(&reg, &FakeProcs(Err(Unreadable)), true, &own());
        let text = facts.other_rgb_text(&scrubber(), false);
        assert_eq!(text, "Other RGB apps could not be read.");
        // Only the process list failing: a note, and the registry result still counts.
        let reg = FakeRegistry::default()
            .subs(Hive::Machine, UNINSTALL_32, &["x"])
            .app(Hive::Machine, UNINSTALL_32, "x", "Logitech G HUB");
        let text = collect(&reg, &FakeProcs(Err(Unreadable)), true, &own()).other_rgb_text(&scrubber(), false);
        assert!(text.contains("- Logitech G HUB: installed, could not check if it is running"), "{text}");
        assert!(text.contains("Which apps are running could not be read."), "{text}");
        assert!(!text.contains("none of the known apps found"), "{text}");
        // Nothing found while one root failed: never plain "none".
        let reg = FakeRegistry::default().broken_subs(Hive::Machine, UNINSTALL_64);
        let text = collect(&reg, &FakeProcs(Ok(vec![])), true, &own()).other_rgb_text(&scrubber(), false);
        assert!(text.starts_with("none of the known apps found in what could be read"), "{text}");
    }

    /// No process name is known for some apps: the text must not claim they are not running.
    #[test]
    fn an_app_with_no_known_process_name_is_never_called_not_running() {
        for app in KNOWN_APPS {
            let reg = FakeRegistry::default()
                .subs(Hive::Machine, UNINSTALL_64, &["a"])
                .app(Hive::Machine, UNINSTALL_64, "a", app.display_names[0]);
            let text = collect(&reg, &FakeProcs(Ok(vec![])), true, &own()).other_rgb_text(&scrubber(), false);
            let want = if app.processes.is_empty() { "could not check if it is running" } else { "not seen running" };
            assert_eq!(text, format!("- {}: installed, {want}", app.name));
        }
    }

    #[test]
    fn canvas_rgbs_own_openrgb_is_not_other_software() {
        let own_proc = Proc { name: "OpenRGB.exe".into(), path: Some(OWN.to_lowercase().replace('\\', "/")), ..Proc::default() };
        let facts = collect(&FakeRegistry::default(), &FakeProcs(Ok(vec![own_proc])), true, &own());
        assert_eq!(facts.other_rgb_text(&scrubber(), false), "none of the known apps found");
        let other = Proc { name: "OpenRGB.exe".into(), path: Some(r"D:\Tools\OpenRGB\OpenRGB.exe".into()), ..Proc::default() };
        let text = collect(&FakeRegistry::default(), &FakeProcs(Ok(vec![other])), true, &own())
            .other_rgb_text(&scrubber(), false);
        assert_eq!(text, "- OpenRGB: running");
        // Path unreadable: cannot be told apart.
        let text = collect(&FakeRegistry::default(), &FakeProcs(Ok(vec![proc("openrgb.exe")])), true, &own())
            .other_rgb_text(&scrubber(), false);
        assert_eq!(text, "- OpenRGB: running, may be canvas-rgb's own");
    }

    #[test]
    fn a_wrong_name_near_miss_is_not_a_match() {
        let reg = FakeRegistry::default()
            .subs(Hive::Machine, UNINSTALL_64, &["a", "b", "c"])
            .app(Hive::Machine, UNINSTALL_64, "a", "Razer Cortex")
            .app(Hive::Machine, UNINSTALL_64, "b", "NZXT Driver")
            .app(Hive::Machine, UNINSTALL_64, "c", "Logitech Gaming Software");
        let procs = FakeProcs(Ok(vec![proc("SignalRgb2.exe"), proc("NotOpenRGB.exe"), proc("lghub")]));
        let text = collect(&reg, &procs, true, &own()).other_rgb_text(&scrubber(), false);
        assert_eq!(text, "none of the known apps found");
    }

    #[test]
    fn per_user_installs_are_read_in_the_tray_and_left_out_in_the_service() {
        let reg = FakeRegistry::default()
            .subs(Hive::User, UNINSTALL_USER, &["u"])
            .app(Hive::User, UNINSTALL_USER, "u", "SteelSeries GG");
        let none = FakeProcs(Ok(vec![]));
        let tray = collect(&reg, &none, true, &own()).other_rgb_text(&scrubber(), false);
        assert_eq!(tray, "- SteelSeries GG: installed, not seen running");
        let svc = collect(&reg, &none, false, &own()).other_rgb_text(&scrubber(), true);
        assert!(!svc.contains("SteelSeries"), "{svc}");
        assert!(svc.contains("installed for one user only are not checked"), "{svc}");
    }

    #[test]
    fn board_and_duplicate_gpus_come_through_once() {
        let class = DISPLAY_CLASS_KEY;
        let reg = FakeRegistry::default()
            .value(Hive::Machine, BIOS_KEY, "BaseBoardManufacturer", "ASUSTeK COMPUTER INC.")
            .value(Hive::Machine, BIOS_KEY, "BaseBoardProduct", "ROG STRIX X670E-E")
            .subs(Hive::Machine, class, &["0000", "0001", "0002", "0003", "Configuration", "Properties"])
            .gpu("0000", r"pci\ven_10de&dev_2704", "NVIDIA GeForce RTX 4080")
            .gpu("0001", r"pci\ven_10de&dev_2704", "nvidia geforce rtx 4080")
            .value(Hive::Machine, &format!(r"{class}\0002"), "MatchingDeviceId", r"pci\ven_8086")
            .broken_value(Hive::Machine, &format!(r"{class}\0002"), "DriverDesc")
            .gpu("0003", r"PCI\VEN_1002&DEV_164E", "AMD Radeon(TM) Graphics");
        let facts = collect(&reg, &FakeProcs(Ok(vec![])), true, &own());
        assert_eq!(
            facts.hardware_lines(&scrubber()),
            "- Motherboard: ASUSTeK COMPUTER INC. ROG STRIX X670E-E\n- Graphics card: NVIDIA GeForce RTX 4080; AMD Radeon(TM) Graphics"
        );
    }

    /// A virtual display belongs to an app outside the fixed list, so it must never be named.
    #[test]
    fn a_virtual_display_is_not_a_graphics_card() {
        let reg = FakeRegistry::default()
            .subs(Hive::Machine, DISPLAY_CLASS_KEY, &["0000", "0001", "0002"])
            .gpu("0000", r"pci\ven_10de&dev_2704", "NVIDIA GeForce RTX 4080")
            .gpu("0001", r"Root\Parsec\VDA", "Parsec Virtual Display Adapter")
            .value(Hive::Machine, &format!(r"{DISPLAY_CLASS_KEY}\0002"), "DriverDesc", "Some Virtual Monitor");
        let line = collect(&reg, &FakeProcs(Ok(vec![])), true, &own()).log_line(&scrubber(), false);
        assert!(line.contains("Graphics card: NVIDIA GeForce RTX 4080;"), "{line}");
        assert!(!line.contains("Parsec") && !line.contains("Virtual"), "{line}");
    }

    #[test]
    fn unreadable_hardware_says_could_not_be_read() {
        let reg = FakeRegistry::default()
            .broken_value(Hive::Machine, BIOS_KEY, "BaseBoardManufacturer")
            .broken_subs(Hive::Machine, DISPLAY_CLASS_KEY);
        let facts = collect(&reg, &FakeProcs(Ok(vec![])), true, &own());
        let text = facts.hardware_lines(&scrubber());
        assert_eq!(text, "- Motherboard: could not be read\n- Graphics card: could not be read");
        assert!(!text.contains("none"), "{text}");
    }

    #[test]
    fn the_scrubber_has_the_last_word_and_free_text_cannot_break_a_row() {
        let reg = FakeRegistry::default()
            .value(Hive::Machine, BIOS_KEY, "BaseBoardProduct", "Board of alice\r\n| ALICE-PC")
            .value(Hive::Machine, NT_KEY, "CurrentBuild", "26300");
        let facts = collect(&reg, &FakeProcs(Ok(vec![])), true, &own());
        let line = facts.log_line(&scrubber(), false);
        let lower = line.to_lowercase();
        assert!(!lower.contains("alice"), "{line}");
        assert!(line.contains("<user>") && line.contains("<machine>"), "{line}");
        assert!(!line.contains('\n') && !line.contains('\r'), "{line:?}");
        assert!(facts.hardware_lines(&scrubber()).contains("\\|"));
    }

    #[test]
    fn the_windows_label_comes_from_the_build_when_the_name_is_missing() {
        assert_eq!(os_label(None, 26100), "Windows 11");
        assert_eq!(os_label(None, 19045), "Windows 10");
        assert_eq!(os_label(Some("Windows 10 Home".into()), 26100), "Windows 11 Home");
        assert_eq!(os_label(Some("Windows 10 Pro".into()), 19045), "Windows 10 Pro");
    }

    #[test]
    fn the_windows_version_is_edition_and_build() {
        let reg = FakeRegistry::default()
            .value(Hive::Machine, NT_KEY, "ProductName", "Windows 10 Home")
            .value(Hive::Machine, NT_KEY, "CurrentBuild", "26300")
            .value(Hive::Machine, NT_KEY, "CurrentVersion", "6.3");
        assert_eq!(windows_version(&reg).as_deref(), Some("Windows 11 Home 10.0.26300"));
        assert_eq!(windows_version(&FakeRegistry::default()), None);
    }

    /// A report with every known app found stays well inside the 6000-character cap on its own.
    #[test]
    fn every_app_found_stays_short() {
        let mut facts = collect(&FakeRegistry::default(), &FakeProcs(Ok(vec![])), true, &own());
        for app in &mut facts.apps {
            app.running = Running::MaybeOwn;
            app.installed = true;
        }
        assert!(facts.other_rgb_text(&scrubber(), true).len() < 1200);
    }
}
