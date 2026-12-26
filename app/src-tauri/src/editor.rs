//! The editor window. Created on demand, destroyed on close (not hidden): a destroyed
//! window takes its WebView2 processes with it, so an idle tray costs no WebView.
//!
//! The React editor is the one the tray opens. The GPUI editor was removed on 2026-12-10; a
//! prefs file that still names it is ignored (#202).

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{AppHandle, Emitter, Manager, Runtime, WebviewUrl, WebviewWindowBuilder};
use url::Url;

use canvas_proto::tauri::{EditorChoice, NavigatePayload, EVT_NAVIGATE, EVT_STATE_CHANGED};

use crate::state_file::Loaded;
use crate::{close, log, state_file, update};

pub const EDITOR_LABEL: &str = "editor";

/// What the editor window does with an address it is asked to go to (#641).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowAction {
    /// The editor's own page: the window may go there.
    Stay,
    /// A web page outside the app: hand it to the default browser.
    OpenInBrowser,
    /// Every other scheme (files, scripts, data, and anything unknown): refuse it.
    Refuse,
}

/// The one rule for every address the editor window is asked to open (#641).
///
/// The editor's own page is the Tauri asset origin: `http(s)://tauri.localhost` on Windows and
/// `tauri://localhost` elsewhere. A web page anywhere else belongs in the person's browser.
/// Every other scheme is refused: a `file:`, `javascript:` or `data:` address in this window
/// would run with the editor's own capabilities.
pub fn window_action(url: &Url) -> WindowAction {
    if is_editor_origin(url) {
        return WindowAction::Stay;
    }
    match url.scheme() {
        "http" | "https" => WindowAction::OpenInBrowser,
        _ => WindowAction::Refuse,
    }
}

/// Whether `url` is on the origin the editor's assets are served from. A userinfo prefix or a
/// lookalike host (`tauri.localhost.example`) is not: only the exact host counts.
fn is_editor_origin(url: &Url) -> bool {
    match url.scheme() {
        "tauri" => url.host_str() == Some("localhost"),
        // No port: WebView2 serves the app only on the bare host. `tauri.localhost:9430` would be
        // a real loopback service (`*.localhost` resolves to 127.0.0.1), not the editor.
        "http" | "https" => url.host_str() == Some("tauri.localhost") && url.port().is_none(),
        _ => false,
    }
}

/// Hands an outside web page to the default browser, the same way the editor's own links do
/// (`plugin:opener|open_url`). A failure is logged: the window still refuses the address.
fn open_in_default_browser(url: &Url) {
    if let Err(e) = tauri_plugin_opener::open_url(url.as_str(), None::<&str>) {
        log::append(&format!("could not open {url} in the default browser: {e}"));
    }
}

/// Puts the window's one address rule on a builder, at both places WebView2 asks: a navigation
/// of this window and a request for a new one. A new window is always denied; an outside page
/// is opened in the browser instead. Returns the builder so the wiring reads in one place.
fn with_editor_policy<'a, R: Runtime>(
    builder: WebviewWindowBuilder<'a, R, AppHandle<R>>,
) -> WebviewWindowBuilder<'a, R, AppHandle<R>> {
    builder
        // WebView2's own zoom keys and its status bar are browser chrome; the editor has no use
        // for either. Release builds keep devtools off.
        .zoom_hotkeys_enabled(false)
        // WebView2's general autofill ("Suggestions") looks like browser chrome too: it may
        // offer earlier entries in name and search fields and does not honor autocomplete="off"
        // on Windows (#931 A-296).
        .general_autofill_enabled(false)
        // Tauri's own drop handler keeps file drops from the page on Windows, so an effect file
        // dropped on the Effects page did nothing (#937 A-025). With it off the page gets them,
        // and its browser guard (`browserGuard.ts`) refuses the ones no page takes.
        .disable_drag_drop_handler()
        .devtools(cfg!(debug_assertions))
        .on_navigation(move |url| match window_action(url) {
            WindowAction::Stay => true,
            WindowAction::OpenInBrowser => {
                open_in_default_browser(url);
                false
            }
            WindowAction::Refuse => false,
        })
        .on_new_window(move |url, _features| {
            // "Open link in new window", Ctrl/Shift/middle-click, `target=_blank` and
            // `window.open` all land here. The editor is the one window: an outside page goes to
            // the browser, an own-origin address is not a second editor, and the rest is refused.
            if window_action(&url) == WindowAction::OpenInBrowser {
                open_in_default_browser(&url);
            }
            NewWindowResponse::Deny
        })
}

/// Turns off the WebView2 chrome the settings interface reaches: the status bar, the zoom
/// control, and in release builds the browser's own accelerator keys: the switch Microsoft
/// documents for reload, find, print, zoom and devtools keys, set under the page guard (#697).
/// Whether it covers the first page load is unmeasured: `docs/bug-classes/platform-api.md`, #641. Debug
/// builds keep those keys because the same switch turns off F12 and Ctrl+Shift+C, and devtools
/// stay on in a debug build (#641). Context menus stay on at the webview level because the
/// guard in `browserGuard.ts` lets only text fields keep the native Cut/Copy/Paste menu; a
/// webview-wide switch would take that away with the rest.
#[cfg(windows)]
fn harden_webview<R: Runtime>(window: &tauri::WebviewWindow<R>) {
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings3;
    use windows::core::Interface;

    let result = window.with_webview(|webview| unsafe {
        let core = match webview.controller().CoreWebView2() {
            Ok(core) => core,
            Err(e) => {
                log::append(&format!("could not reach the editor's WebView2 core: {e}"));
                return;
            }
        };
        let settings = match core.Settings() {
            Ok(settings) => settings,
            Err(e) => {
                log::append(&format!("could not read the editor's WebView2 settings: {e}"));
                return;
            }
        };
        if let Err(e) = settings.SetIsStatusBarEnabled(false) {
            log::append(&format!("could not turn off the editor's WebView2 status bar: {e}"));
        }
        if let Err(e) = settings.SetIsZoomControlEnabled(false) {
            log::append(&format!("could not turn off the editor's WebView2 zoom: {e}"));
        }
        if !cfg!(debug_assertions) {
            match settings.cast::<ICoreWebView2Settings3>() {
                Ok(settings3) => {
                    if let Err(e) = settings3.SetAreBrowserAcceleratorKeysEnabled(false) {
                        log::append(&format!(
                            "could not turn off the editor's WebView2 browser keys: {e}"
                        ));
                    }
                }
                Err(e) => log::append(&format!(
                    "could not read the editor's WebView2 browser key settings: {e}"
                )),
            }
        }
    });
    if let Err(e) = result {
        log::append(&format!("could not reach the editor's WebView2 settings: {e}"));
    }
}

#[cfg(not(windows))]
fn harden_webview<R: Runtime>(_window: &tauri::WebviewWindow<R>) {}

/// After the first page load, the navigate event waits this long so the editor's listener is
/// registered first. An event sent to a window with no listener is dropped.
const NAVIGATE_DELAY: Duration = Duration::from_millis(800);

/// What a page request or window event does next, kept without Tauri types so the whole sequence
/// can be tested on its own (#926).
#[derive(Debug, Clone, PartialEq, Eq)]
enum NavAction {
    None,
    Create { id: u64 },
    Schedule { id: u64 },
    Emit { id: u64, page: String },
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
enum NavState {
    #[default]
    Absent,
    /// The window exists and its page is still loading.
    Loading { id: u64, pending: Option<String> },
    /// The page finished loading and the listener delay is running.
    Settling { id: u64, pending: Option<String> },
    /// The page is listening: a page request is emitted now.
    Ready { id: u64 },
}

/// One editor window's load state and latest page request. A page asked for while the window is
/// loading waits for the listener delay; a later request replaces an earlier one; a delayed
/// delivery for a closed window never reaches the next window (#926).
#[derive(Debug, Clone, PartialEq, Eq)]
struct NavQueue {
    state: NavState,
    next_id: u64,
}

impl Default for NavQueue {
    fn default() -> Self {
        NavQueue { state: NavState::Absent, next_id: 1 }
    }
}

impl NavQueue {
    fn request(&mut self, page: Option<&str>) -> NavAction {
        let page = page.map(str::to_string);
        match &mut self.state {
            NavState::Absent => {
                let id = self.next_id;
                self.next_id += 1;
                self.state = NavState::Loading { id, pending: page };
                NavAction::Create { id }
            }
            NavState::Loading { pending, .. } | NavState::Settling { pending, .. } => {
                if page.is_some() {
                    *pending = page;
                }
                NavAction::None
            }
            NavState::Ready { id } => match page {
                Some(page) => NavAction::Emit { id: *id, page },
                None => NavAction::None,
            },
        }
    }

    fn loaded(&mut self, id: u64) -> NavAction {
        match &mut self.state {
            NavState::Loading { id: current, pending } if *current == id => {
                let pending = pending.clone();
                self.state = NavState::Settling { id, pending };
                NavAction::Schedule { id }
            }
            _ => NavAction::None,
        }
    }

    /// The listener delay passed: the window is ready and hands back the latest queued page.
    fn due(&mut self, id: u64) -> Option<String> {
        match &mut self.state {
            NavState::Settling { id: current, pending } if *current == id => {
                let page = pending.take();
                self.state = NavState::Ready { id: *current };
                page
            }
            _ => None,
        }
    }

    fn create_failed(&mut self, id: u64) {
        if matches!(self.state, NavState::Loading { id: current, .. } if current == id) {
            self.state = NavState::Absent;
        }
    }

    fn closed(&mut self, id: u64) {
        let current = match &self.state {
            NavState::Absent => None,
            NavState::Loading { id, .. }
            | NavState::Settling { id, .. }
            | NavState::Ready { id } => Some(*id),
        };
        if current == Some(id) {
            self.state = NavState::Absent;
        }
    }

    fn forget_missing(&mut self) {
        if !matches!(self.state, NavState::Absent) {
            self.state = NavState::Absent;
        }
    }
}

static NAV: Mutex<NavQueue> = Mutex::new(NavQueue { state: NavState::Absent, next_id: 1 });

/// Opens the editor, or focuses the open one. `page` (e.g. `"fans"`) is sent as
/// `canvas://navigate` once the editor has loaded. Safe to call from any thread.
///
/// The editor that opens comes back: always React.
pub fn open<R: Runtime>(app: &AppHandle<R>, page: Option<&str>) -> EditorChoice {
    let choice = opened_editor(stored_editor(app));
    open_react(app, page);
    choice
}

/// Opens the editor and reports whether a window exists after the main thread handled the
/// request. The tray poll uses this so a failed creation spends no automatic open (#926). It waits
/// as long as the main thread is busy: a request that was given up on would still open the window.
pub fn open_confirmed<R: Runtime>(app: &AppHandle<R>, page: Option<&str>) -> bool {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let handle = app.clone();
    let page = page.map(str::to_string);
    if let Err(e) = app.run_on_main_thread(move || {
        let opened = open_on_main(&handle, page);
        let _ = tx.try_send(opened);
    }) {
        log::append(&format!("could not schedule the editor window: {e}"));
        return false;
    }
    rx.recv().unwrap_or(false)
}

/// The editor the tray opens: always React, whatever the prefs say. A prefs file written by a
/// build that offered the GPUI editor may still hold `Gpui`; the tray ignores it.
fn opened_editor(_stored: EditorChoice) -> EditorChoice {
    EditorChoice::React
}

/// The editor named in the tray's prefs. React before the tray's update controller exists.
fn stored_editor<R: Runtime>(app: &AppHandle<R>) -> EditorChoice {
    update::try_controller(app)
        .map(|ctl| ctl.prefs().editor)
        .unwrap_or(EditorChoice::React)
}

/// Opens the React editor, or focuses the open one.
fn open_react<R: Runtime>(app: &AppHandle<R>, page: Option<&str>) {
    let handle = app.clone();
    let page = page.map(str::to_string);
    if let Err(e) = app.run_on_main_thread(move || {
        let _ = open_on_main(&handle, page);
    }) {
        log::append(&format!("could not schedule the editor window: {e}"));
    }
}

fn focus<R: Runtime>(window: &tauri::WebviewWindow<R>) {
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
}

/// Runs on the main thread. Returns whether an editor window exists afterwards.
fn open_on_main<R: Runtime>(app: &AppHandle<R>, page: Option<String>) -> bool {
    if app.get_webview_window(EDITOR_LABEL).is_none() {
        NAV.lock().unwrap_or_else(|p| p.into_inner()).forget_missing();
    }
    let action = {
        let mut nav = NAV.lock().unwrap_or_else(|p| p.into_inner());
        nav.request(page.as_deref())
    };
    match action {
        NavAction::Create { id } => create_editor_window(app, id),
        NavAction::Emit { id, page } => {
            let Some(window) = app.get_webview_window(EDITOR_LABEL) else {
                NAV.lock().unwrap_or_else(|p| p.into_inner()).closed(id);
                return false;
            };
            focus(&window);
            let _ = window.emit(EVT_NAVIGATE, NavigatePayload { page });
            true
        }
        NavAction::None => match app.get_webview_window(EDITOR_LABEL) {
            Some(window) => {
                focus(&window);
                true
            }
            None => false,
        },
        NavAction::Schedule { .. } => false,
    }
}

fn create_editor_window<R: Runtime>(app: &AppHandle<R>, id: u64) -> bool {
    let saved = load_window_state(&window_state_path());
    let at = saved.value.as_ref().and_then(|saved| place(saved, &monitor_rects(app)));
    let builder = match editor_builder_with(app, id, at.clone()) {
        Ok(builder) => builder,
        Err(e) => {
            log::append(&e);
            NAV.lock().unwrap_or_else(|p| p.into_inner()).create_failed(id);
            return false;
        }
    };
    match builder.build() {
        Ok(window) => {
            harden_webview(&window);
            remember_window_place(&window, id, at, saved.blocked);
            true
        }
        Err(e) => {
            log::append(&format!("could not create the editor window: {e}"));
            NAV.lock().unwrap_or_else(|p| p.into_inner()).create_failed(id);
            false
        }
    }
}

/// The page finished loading: wait the listener delay, then deliver the latest page requested.
fn page_finished<R: Runtime>(app: &AppHandle<R>, id: u64) {
    let action = {
        let mut nav = NAV.lock().unwrap_or_else(|p| p.into_inner());
        nav.loaded(id)
    };
    if let NavAction::Schedule { id } = action {
        let handle = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(NAVIGATE_DELAY);
            let on_main = handle.clone();
            if let Err(e) = handle.run_on_main_thread(move || deliver_navigate(&on_main, id)) {
                log::append(&format!("could not deliver the editor page: {e}"));
            }
        });
    }
}

fn deliver_navigate<R: Runtime>(app: &AppHandle<R>, id: u64) {
    let page = {
        let mut nav = NAV.lock().unwrap_or_else(|p| p.into_inner());
        nav.due(id)
    };
    let Some(window) = app.get_webview_window(EDITOR_LABEL) else {
        NAV.lock().unwrap_or_else(|p| p.into_inner()).closed(id);
        return;
    };
    if let Some(page) = page {
        let _ = window.emit(EVT_NAVIGATE, NavigatePayload { page });
    }
}

/// Where the editor window was and how big it was the last time it closed (#753). Kept in the
/// tray's own folder, beside its preferences.
const WINDOW_STATE_FILE: &str = "window.json";
/// A place is a handful of numbers. Anything larger is not one: it is never read into memory and
/// never replaced.
const WINDOW_STATE_MAX: u64 = 64 * 1024;

/// The saved place, in **logical** pixels. The window builder takes logical ones, so the scale
/// factor is applied exactly once, on the way in and out, and the monitor work areas are turned
/// into the same unit before they are compared.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct WindowState {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    maximized: bool,
    /// The monitor it was on, when the system names one. Tried first on the next open.
    #[serde(default)]
    monitor: Option<String>,
}

/// The logical rectangle of a physical position and size at `scale`. This is the one conversion
/// both the saved place and the monitor work areas go through.
fn logical_rect(
    position: tauri::PhysicalPosition<i32>,
    size: tauri::PhysicalSize<u32>,
    scale: f64,
) -> (i32, i32, u32, u32) {
    let position = position.to_logical::<i32>(scale);
    let size = size.to_logical::<u32>(scale);
    (position.x, position.y, size.width, size.height)
}

/// A screen rectangle in logical pixels: a window or a monitor's work area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rect {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

impl Rect {
    fn right(self) -> i32 {
        self.x.saturating_add(self.width as i32)
    }

    fn bottom(self) -> i32 {
        self.y.saturating_add(self.height as i32)
    }

    /// The part of `self` inside `area`, as (width, height).
    fn overlap(self, area: Rect) -> (i32, i32) {
        let width = (self.right().min(area.right()) - self.x.max(area.x)).max(0);
        let height = (self.bottom().min(area.bottom()) - self.y.max(area.y)).max(0);
        (width, height)
    }

    /// `(x, y)` moved inside this rectangle for a window of `size`, toward its upper-left.
    fn clamp_point(self, x: i32, y: i32, size: (u32, u32)) -> (i32, i32) {
        let max_x = (self.right() - size.0 as i32).max(self.x);
        let max_y = (self.bottom() - size.1 as i32).max(self.y);
        (x.clamp(self.x, max_x), y.clamp(self.y, max_y))
    }
}

/// One monitor's work area and name.
#[derive(Debug, Clone, PartialEq, Eq)]
struct MonitorRect {
    name: Option<String>,
    area: Rect,
}

/// How much of a window must be on a monitor to count as reachable: a title bar's worth.
const REACHABLE: (i32, i32) = (160, 40);

/// Fits a saved window onto `monitor`: no larger than it, and no further off it than its size.
fn fit(monitor: &MonitorRect, saved: &WindowState) -> WindowState {
    let width = saved.width.min(monitor.area.width);
    let height = saved.height.min(monitor.area.height);
    let (x, y) = monitor.area.clamp_point(saved.x, saved.y, (width, height));
    WindowState { x, y, width, height, maximized: saved.maximized, monitor: monitor.name.clone() }
}

/// Where the editor window opens, from what was saved (#753, PW52/PW53).
///
/// The saved monitor is tried first. When it is gone, the size is shrunk to the first monitor
/// (the primary), then the window is moved toward its upper-left corner. `None` only when no
/// monitor is known: then the builder's own default (1280×860, centred) runs.
fn place(saved: &WindowState, monitors: &[MonitorRect]) -> Option<WindowState> {
    let window = Rect { x: saved.x, y: saved.y, width: saved.width, height: saved.height };
    let named = saved
        .monitor
        .as_deref()
        .and_then(|name| monitors.iter().find(|m| m.name.as_deref() == Some(name)));
    if let Some(monitor) = named {
        return Some(fit(monitor, saved));
    }
    // The named monitor is gone, but the window may still be reachable on another one.
    let reachable = monitors.iter().find(|m| {
        let (width, height) = window.overlap(m.area);
        width >= REACHABLE.0 && height >= REACHABLE.1
    });
    if let Some(monitor) = reachable {
        return Some(fit(monitor, saved));
    }
    monitors.first().map(|monitor| fit(monitor, saved))
}

fn monitor_rect(monitor: &tauri::Monitor) -> MonitorRect {
    let area = monitor.work_area();
    let (x, y, width, height) = logical_rect(area.position, area.size, monitor.scale_factor());
    MonitorRect { name: monitor.name().cloned(), area: Rect { x, y, width, height } }
}

/// Every monitor's work area, the primary first.
fn monitor_rects<R: Runtime>(app: &AppHandle<R>) -> Vec<MonitorRect> {
    let mut out: Vec<MonitorRect> = Vec::new();
    if let Ok(Some(primary)) = app.primary_monitor() {
        out.push(monitor_rect(&primary));
    }
    if let Ok(monitors) = app.available_monitors() {
        for monitor in &monitors {
            let rect = monitor_rect(monitor);
            if !out.contains(&rect) {
                out.push(rect);
            }
        }
    }
    out
}

fn window_state_path() -> PathBuf {
    crate::onboard::tray_data_dir().join(WINDOW_STATE_FILE)
}

/// Reads the place with a size cap. A missing file is `None`; one that cannot be read is kept and
/// blocks the save; a damaged one is copied aside first, the way `prefs.rs` does (#638).
fn load_window_state(path: &Path) -> Loaded<Option<WindowState>> {
    // The same refusal the save uses: a junction or symlink from the folder above the file down
    // to it means nothing is read through it and the save stays blocked.
    if let Some(dir) = path.parent() {
        if let Err(why) = update::state::refuse_reparse(dir, path) {
            log::append(&format!("editor window: {why}; leaving it as it is"));
            return Loaded { value: None, blocked: true };
        }
    }
    match std::fs::metadata(path) {
        Ok(meta) if meta.len() > WINDOW_STATE_MAX => {
            log::append(&format!(
                "editor window: {} is larger than {WINDOW_STATE_MAX} bytes; leaving it as it is",
                path.display()
            ));
            return Loaded { value: None, blocked: true };
        }
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Loaded::new(None),
        Err(e) => {
            log::append(&format!(
                "editor window: {} could not be read ({e}); leaving it as it is",
                path.display()
            ));
            return Loaded { value: None, blocked: true };
        }
    }
    state_file::load_json(path, "editor window")
}

/// Writes next to the file, then renames over it, so a crash never leaves half a file. Refuses
/// when the file could not be read: its bytes stay.
fn save_window_state(path: &Path, state: &WindowState, blocked: bool) {
    if blocked {
        log::append(&format!(
            "editor window: {} could not be read; leaving it as it is",
            path.display()
        ));
        return;
    }
    if let Some(dir) = path.parent() {
        if let Err(why) = update::state::refuse_reparse(dir, path) {
            log::append(&format!("editor window: not saving {}: {why}", path.display()));
            return;
        }
        if let Err(e) = std::fs::create_dir_all(dir) {
            log::append(&format!("editor window: could not create {}: {e}", dir.display()));
            return;
        }
    }
    let text = match serde_json::to_string_pretty(state) {
        Ok(text) => text,
        Err(e) => {
            log::append(&format!("editor window: could not write its place: {e}"));
            return;
        }
    };
    let tmp = path.with_extension("json.tmp");
    if let Err(e) = std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, path)) {
        log::append(&format!("editor window: could not save {}: {e}", path.display()));
    }
}

/// The shape to save as the window's normal one. A maximised window's rectangle is the screen,
/// not the shape the person chose, so it is never saved as normal; with none seen, nothing is
/// saved and the next open is the default.
fn place_to_save(
    normal: Option<(i32, i32, u32, u32)>,
    current: Option<(i32, i32, u32, u32)>,
    maximized: bool,
) -> Option<(i32, i32, u32, u32)> {
    normal.or(if maximized { None } else { current })
}

/// The last normal shape (logical pixels) and `Loaded::blocked` of the place file, in the same sense
/// `save_window_state` takes it. One editor window at a time, so one keeper serves both the window events and the quit path.
struct KeptPlace {
    normal: Option<(i32, i32, u32, u32)>,
    blocked: bool,
}

static KEPT: Mutex<KeptPlace> = Mutex::new(KeptPlace { normal: None, blocked: false });

fn current_rect<R: Runtime>(window: &tauri::WebviewWindow<R>) -> Option<(i32, i32, u32, u32)> {
    let scale = window.scale_factor().ok()?;
    let position = window.outer_position().ok()?;
    let size = window.inner_size().ok()?;
    Some(logical_rect(position, size, scale))
}

fn is_normal<R: Runtime>(window: &tauri::WebviewWindow<R>) -> bool {
    !window.is_maximized().unwrap_or(false) && !window.is_minimized().unwrap_or(false)
}

/// Saves the kept place for `window`, now. Used by the close event and by Quit, which ends the
/// event loop without one.
fn save_kept_place<R: Runtime>(window: &tauri::WebviewWindow<R>) {
    let maximized = window.is_maximized().unwrap_or(false);
    let current = is_normal(window).then(|| current_rect(window)).flatten();
    let monitor = window.current_monitor().ok().flatten().and_then(|m| m.name().cloned());
    let mut kept = KEPT.lock().unwrap_or_else(|p| p.into_inner());
    kept.save(&window_state_path(), current, maximized, monitor);
}

impl KeptPlace {
    /// Writes the place for a window that shows `current` now, unless the file could not be read.
    fn save(
        &mut self,
        path: &Path,
        current: Option<(i32, i32, u32, u32)>,
        maximized: bool,
        monitor: Option<String>,
    ) {
        if let Some(rect) = current {
            self.normal = Some(rect);
        }
        if let Some((x, y, width, height)) = place_to_save(self.normal, current, maximized) {
            let state = WindowState { x, y, width, height, maximized, monitor };
            save_window_state(path, &state, self.blocked);
        }
    }
}

/// Keeps the last normal shape as the window moves and resizes, and saves it (with the maximised
/// flag) when the window closes. The window is destroyed on close, so this is the only chance.
/// `restored` is the place it opened at, so an open that starts maximised still knows its normal
/// shape.
fn remember_window_place<R: Runtime>(
    window: &tauri::WebviewWindow<R>,
    id: u64,
    restored: Option<WindowState>,
    blocked: bool,
) {
    let app = window.app_handle().clone();
    {
        let mut kept = KEPT.lock().unwrap_or_else(|p| p.into_inner());
        close::reset();
        kept.blocked = blocked;
        kept.normal = if is_normal(window) {
            current_rect(window)
        } else if window.is_maximized().unwrap_or(false) {
            restored.filter(|r| r.maximized).map(|r| (r.x, r.y, r.width, r.height))
        } else {
            None
        };
    }
    window.on_window_event(move |event| {
        if let tauri::WindowEvent::Destroyed = event {
            NAV.lock().unwrap_or_else(|p| p.into_inner()).closed(id);
            return;
        }
        let Some(window) = app.get_webview_window(EDITOR_LABEL) else {
            return;
        };
        match event {
            tauri::WindowEvent::Moved(_) | tauri::WindowEvent::Resized(_) => {
                if is_normal(&window) {
                    if let Some(rect) = current_rect(&window) {
                        KEPT.lock().unwrap_or_else(|p| p.into_inner()).normal = Some(rect);
                    }
                }
            }
            tauri::WindowEvent::CloseRequested { api, .. } => {
                // Held until the page says nothing is lost (#889): destroying a WebView2 does not
                // run its `beforeunload`.
                api.prevent_close();
                save_kept_place(&window);
                close::request(&app, close::Then::Close);
            }
            _ => {}
        }
    });
}

/// Saves the editor's place now. Quit ends the event loop with no close event for the window, so
/// the tray calls this before it exits.
pub fn save_place_now<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window(EDITOR_LABEL) {
        save_kept_place(&window);
    }
}

/// The editor window's builder: its size and place (the last ones, or the default), its icon, and
/// the one address policy every navigation and new-window request goes through (#641, #753).
/// `at` is already placed in logical pixels; a test passes it directly, so it never reads the
/// person's file. `id` ties the page-load callback to this window (#926).
fn editor_builder_with<'a, R: Runtime>(
    app: &'a AppHandle<R>,
    id: u64,
    at: Option<WindowState>,
) -> Result<WebviewWindowBuilder<'a, R, AppHandle<R>>, String> {
    let mut builder = WebviewWindowBuilder::new(app, EDITOR_LABEL, WebviewUrl::App("index.html".into()))
        .title("canvas-rgb")
        .min_inner_size(900.0, 600.0);
    match at {
        Some(at) => {
            builder = builder
                .inner_size(at.width as f64, at.height as f64)
                .position(at.x as f64, at.y as f64)
                .maximized(at.maximized);
        }
        None => {
            builder = builder.inner_size(1280.0, 860.0).center();
        }
    }
    builder = with_editor_policy(builder);

    // The taskbar shows the window's own icon. Without one, Windows falls back to its icon cache
    // for the exe's path, which kept showing the old mark after the icon changed.
    match tauri::image::Image::from_bytes(include_bytes!("../icons/128x128@2x.png")) {
        Ok(icon) => match builder.icon(icon) {
            Ok(b) => builder = b,
            Err(e) => return Err(format!("could not set the editor window icon: {e}")),
        },
        Err(e) => log::append(&format!("could not load the editor window icon: {e}")),
    }

    let handle = app.clone();
    builder = builder.on_page_load(move |_window, payload| {
        if payload.event() != PageLoadEvent::Finished {
            return;
        }
        page_finished(&handle, id);
    });

    Ok(builder)
}

/// Sends `canvas://state-changed` to the editor when it is open (no payload: the editor refetches).
pub fn notify_state_changed<R: Runtime>(app: &AppHandle<R>) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(window) = handle.get_webview_window(EDITOR_LABEL) {
            let _ = window.emit(EVT_STATE_CHANGED, ());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::test::{mock_builder, mock_context, noop_assets};

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn the_tray_opens_the_react_editor_whatever_the_prefs_say() {
        assert_eq!(opened_editor(EditorChoice::React), EditorChoice::React);
        // A prefs file written while the GPUI editor existed still says `gpui`; it is ignored.
        assert_eq!(opened_editor(EditorChoice::Gpui), EditorChoice::React);
    }

    #[test]
    fn the_editors_own_page_stays_in_the_window() {
        for url in [
            "http://tauri.localhost/",
            "http://tauri.localhost/index.html",
            "https://tauri.localhost/settings/",
            "tauri://localhost/index.html",
        ] {
            assert_eq!(window_action(&u(url)), WindowAction::Stay, "{url}");
        }
    }

    #[test]
    fn a_web_page_outside_the_editor_goes_to_the_default_browser() {
        for url in [
            "https://github.com/iAmChumby/canvas-rgb",
            "http://example.com/a?b=c",
            "https://tauri.localhost.evil.example/",
            "http://tauri.localhost:9430/",
            "https://tauri.localhost:8443/x",
            "https://user@tauri.localhost.example/",
        ] {
            assert_eq!(window_action(&u(url)), WindowAction::OpenInBrowser, "{url}");
        }
    }

    #[test]
    fn every_other_scheme_is_refused() {
        for url in [
            "file:///C:/Windows/System32/calc.exe",
            "javascript:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "mailto:someone@example.com",
            "about:blank",
        ] {
            assert_eq!(window_action(&u(url)), WindowAction::Refuse, "{url}");
        }
    }

    /// The policy is worth nothing if the window stops going through it (#641). The scan reads
    /// the production part of this file only, so the needles in this test cannot satisfy it.
    #[test]
    fn the_editor_builder_still_installs_the_policy() {
        let source = include_str!("editor.rs");
        let production = source.split("#[cfg(test)]").next().unwrap();
        for needle in [
            "with_editor_policy(builder)",
            ".on_navigation(",
            ".on_new_window(",
            ".zoom_hotkeys_enabled(false)",
            ".general_autofill_enabled(false)",
            ".devtools(",
            "harden_webview(",
            "SetAreBrowserAcceleratorKeysEnabled(false)",
        ] {
            assert!(production.contains(needle), "editor.rs no longer wires {needle}");
        }
    }

    #[test]
    fn the_editor_window_builds_with_the_policy_on_the_test_runtime() {
        let app = mock_builder().build(mock_context(noop_assets())).unwrap();
        let window = editor_builder_with(app.handle(), 1, None).unwrap().build().unwrap();
        assert_eq!(window.label(), EDITOR_LABEL);
        assert_eq!(window_action(&window.url().unwrap()), WindowAction::Stay);
    }

    fn monitor(name: Option<&str>, x: i32, y: i32, width: u32, height: u32) -> MonitorRect {
        MonitorRect { name: name.map(str::to_string), area: Rect { x, y, width, height } }
    }

    fn window(x: i32, y: i32, width: u32, height: u32, on: Option<&str>) -> WindowState {
        WindowState { x, y, width, height, maximized: false, monitor: on.map(str::to_string) }
    }

    #[test]
    fn a_saved_window_comes_back_where_it_was_left() {
        let saved = window(100, 80, 1000, 700, Some("DISPLAY1"));
        let monitors = [monitor(Some("DISPLAY1"), 0, 0, 1920, 1080)];
        assert_eq!(place(&saved, &monitors), Some(saved));
    }

    #[test]
    fn a_window_on_an_unplugged_monitor_is_resized_and_moved_back_on_screen() {
        // It was on a second monitor at x = 2600, wider than the one that is left.
        let saved = window(2600, 100, 2500, 900, Some("SECOND"));
        let monitors = [monitor(Some("PRIMARY"), 0, 0, 1920, 1080)];
        let at = place(&saved, &monitors).unwrap();
        assert_eq!((at.x, at.y), (0, 100), "moved toward the upper-left and clamped");
        assert_eq!((at.width, at.height), (1920, 900), "shrunk to the monitor");
        assert_eq!(at.monitor.as_deref(), Some("PRIMARY"), "the next open finds it by name");
    }

    #[test]
    fn a_window_still_reachable_on_another_monitor_keeps_its_place() {
        let saved = window(2000, 200, 800, 600, Some("GONE"));
        let monitors =
            [monitor(Some("PRIMARY"), 0, 0, 1920, 1080), monitor(Some("SECOND"), 1920, 0, 1920, 1080)];
        let at = place(&saved, &monitors).unwrap();
        assert_eq!((at.x, at.y, at.width, at.height), (2000, 200, 800, 600));
        assert_eq!(at.monitor.as_deref(), Some("SECOND"));
    }

    #[test]
    fn a_maximised_window_keeps_its_flag_when_it_is_brought_back() {
        let saved = WindowState { maximized: true, ..window(2600, 100, 1400, 900, Some("SECOND")) };
        let at = place(&saved, &[monitor(Some("PRIMARY"), 0, 0, 1920, 1080)]).unwrap();
        assert!(at.maximized);
    }

    #[test]
    fn no_monitor_means_the_builders_own_default() {
        assert_eq!(place(&window(10, 10, 800, 600, None), &[]), None);
    }

    #[test]
    fn the_saved_place_is_one_unit_at_every_scale() {
        // The builder multiplies a logical value by the scale factor. Saving divides by it once,
        // so the same window comes back at 100%, 125% and 150%.
        let logical = (120, 90, 960, 720);
        for scale in [1.0, 1.25, 1.5] {
            let position = tauri::LogicalPosition::new(logical.0, logical.1).to_physical::<i32>(scale);
            let size = tauri::LogicalSize::new(logical.2, logical.3).to_physical::<u32>(scale);
            assert_eq!(logical_rect(position, size, scale), logical, "scale {scale}");
            if scale == 1.5 {
                // The physical values the builder would really produce at 150%.
                assert_eq!((position.x, position.y, size.width, size.height), (180, 135, 1440, 1080));
            }
        }
    }

    #[test]
    fn the_work_area_clamp_runs_in_the_same_unit_as_the_saved_place() {
        // A 3840x2160 monitor at 150% is 2560x1440 logical, the unit the place is saved in.
        let monitors = [monitor(Some("PRIMARY"), 0, 0, 2560, 1440)];
        let saved = window(3000, 100, 3000, 1200, Some("GONE"));
        let at = place(&saved, &monitors).unwrap();
        assert_eq!((at.width, at.height), (2560, 1200), "shrunk to the logical work area");
        assert_eq!((at.x, at.y), (0, 100));
    }

    #[test]
    fn a_maximised_close_saves_the_last_normal_shape_not_the_screen() {
        let normal = Some((100, 80, 1000, 700));
        assert_eq!(place_to_save(normal, Some((0, 0, 1920, 1080)), true), normal);
    }

    #[test]
    fn a_maximised_close_with_no_normal_shape_saves_nothing() {
        assert_eq!(place_to_save(None, Some((0, 0, 1920, 1080)), true), None);
    }

    #[test]
    fn a_normal_or_minimised_close_keeps_the_last_normal_shape() {
        assert_eq!(place_to_save(None, Some((10, 20, 800, 600)), false), Some((10, 20, 800, 600)));
        assert_eq!(place_to_save(Some((1, 2, 900, 700)), None, false), Some((1, 2, 900, 700)));
    }

    fn temp_window_dir(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("canvas-rgb-window-{tag}-{}", std::process::id()))
    }

    #[test]
    fn the_window_place_survives_a_save_and_a_load() {
        let dir = temp_window_dir("state");
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("window.json");
        let saved = window(120, 90, 1024, 768, Some("DISPLAY1"));
        save_window_state(&path, &saved, false);
        assert_eq!(load_window_state(&path).value, Some(saved));
        assert!(!path.with_extension("json.tmp").exists(), "no temp file left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #1077: the close path passed "may save" where "blocked" was asked, so a first run never wrote
    /// the file. Goes from the load to the save the way an open and a close do.
    #[test]
    fn closing_the_window_saves_its_place_on_a_first_run() {
        let dir = temp_window_dir("first-run");
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("window.json");
        let loaded = load_window_state(&path);
        let mut kept = KeptPlace { normal: None, blocked: loaded.blocked };
        kept.save(&path, Some((120, 90, 1024, 768)), false, Some("DISPLAY1".into()));
        let saved = load_window_state(&path).value;
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(saved, Some(window(120, 90, 1024, 768, Some("DISPLAY1"))));
    }

    /// #1077, the other half: the same path must leave a file it could not read alone.
    #[test]
    fn closing_the_window_leaves_a_place_it_could_not_read() {
        let dir = temp_window_dir("kept-blocked");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("window.json");
        std::fs::write(&path, vec![b' '; (WINDOW_STATE_MAX + 1) as usize]).unwrap();
        let loaded = load_window_state(&path);
        let mut kept = KeptPlace { normal: None, blocked: loaded.blocked };
        kept.save(&path, Some((9, 9, 900, 700)), false, None);
        let len = std::fs::metadata(&path).unwrap().len();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(len, WINDOW_STATE_MAX + 1);
    }

    #[test]
    fn a_damaged_window_place_is_kept_aside_before_it_is_replaced() {
        let dir = temp_window_dir("damaged");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("window.json");
        std::fs::write(&path, "{ not json").unwrap();
        let loaded = load_window_state(&path);
        assert_eq!(loaded.value, None);
        assert!(!loaded.blocked, "a damaged file can be replaced once it is kept");
        assert_eq!(std::fs::read_to_string(dir.join("window.json.corrupt")).unwrap(), "{ not json");
        save_window_state(&path, &window(1, 2, 800, 600, None), loaded.blocked);
        assert_eq!(load_window_state(&path).value, Some(window(1, 2, 800, 600, None)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_oversized_window_place_is_not_read_or_replaced() {
        let dir = temp_window_dir("large");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("window.json");
        std::fs::write(&path, vec![b' '; (WINDOW_STATE_MAX + 1) as usize]).unwrap();
        let loaded = load_window_state(&path);
        assert!(loaded.blocked);
        save_window_state(&path, &window(1, 2, 800, 600, None), loaded.blocked);
        assert_eq!(std::fs::metadata(&path).unwrap().len(), WINDOW_STATE_MAX + 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A window place reached through a junction is refused on load: nothing is read through it,
    /// no damaged copy is set aside through it, and the file behind it keeps its bytes.
    #[cfg(windows)]
    #[test]
    fn a_window_place_behind_a_junction_is_not_read_or_copied_aside() {
        let dir = temp_window_dir("junction");
        let _ = std::fs::remove_dir_all(&dir);
        let real = dir.join("real");
        std::fs::create_dir_all(&real).unwrap();
        std::fs::write(real.join("window.json"), "{ not json").unwrap();
        let link = dir.join("tray");
        // token: this test's own, unelevated; mklink only, nothing else runs.
        let status = std::process::Command::new("cmd")
            .arg("/C").arg("mklink").arg("/J").arg(&link).arg(&real)
            .stdout(std::process::Stdio::null()).status().unwrap();
        assert!(status.success(), "mklink /J failed");
        let path = link.join("window.json");
        let loaded = load_window_state(&path);
        assert_eq!(loaded.value, None);
        assert!(loaded.blocked, "a junction on the load path blocks saves too");
        assert!(!real.join("window.json.corrupt").exists(), "nothing copied aside through the junction");
        assert_eq!(std::fs::read_to_string(real.join("window.json")).unwrap(), "{ not json");
        save_window_state(&path, &window(9, 9, 900, 700, None), loaded.blocked);
        assert_eq!(std::fs::read_to_string(real.join("window.json")).unwrap(), "{ not json");
        let _ = std::fs::remove_dir(&link);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #638: a file that exists but cannot be read is not a missing one.
    #[cfg(windows)]
    #[test]
    fn an_unreadable_window_place_is_left_alone() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = temp_window_dir("blocked");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("window.json");
        let original = r#"{"x":1,"y":2,"width":800,"height":600,"maximized":false}"#;
        std::fs::write(&path, original).unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        let loaded = load_window_state(&path);
        drop(held);
        assert!(loaded.blocked);
        save_window_state(&path, &window(9, 9, 900, 700, None), loaded.blocked);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #909 (A-210): every file the tray keeps through `state_file` — prefs, update state and
    /// the window place — behaves the same way: a damaged file and a file with non-text bytes
    /// are copied aside and the next save sticks, a byte-order mark reads fine, and a locked
    /// file is never written over.
    #[test]
    fn every_tray_state_file_recovers_from_damage_and_never_overwrites_a_locked_file_210() {
        use canvas_proto::tauri::{EditorChoice, TrayPrefs, UpdateChannel};

        let base = temp_window_dir("a210");
        let _ = std::fs::remove_dir_all(&base);
        let damaged: &[u8] = b"{ not json";
        let non_text: &[u8] = &[0xFF, 0xFE, 0x00, 0xFF];
        let corrupt_bytes = |dir: &Path, name: &str| -> Vec<u8> {
            std::fs::read(dir.join(format!("{name}.corrupt"))).unwrap_or_default()
        };

        for (tag, bytes) in [("damaged", damaged), ("nontext", non_text)] {
            // prefs.json
            let dir = base.join(tag).join("prefs");
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("prefs.json");
            std::fs::write(&path, bytes).unwrap();
            let mut loaded = crate::prefs::load(&path);
            assert!(!loaded.blocked, "prefs {tag}: a damaged file must not block saves forever");
            assert_eq!(loaded.value, TrayPrefs::default(), "prefs {tag}: the defaults");
            assert_eq!(corrupt_bytes(&dir, "prefs.json"), bytes, "prefs {tag}: kept aside");
            loaded.channel = UpdateChannel::Experimental;
            crate::prefs::save(&path, &loaded).unwrap();
            assert_eq!(
                crate::prefs::load(&path).channel,
                UpdateChannel::Experimental,
                "prefs {tag}: the choice sticks after a save"
            );

            // update.json
            let dir = base.join(tag).join("update");
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("update.json");
            std::fs::write(&path, bytes).unwrap();
            let mut loaded = crate::update::state::load(&path);
            assert!(!loaded.blocked, "update {tag}: a damaged file must not block saves forever");
            assert!(loaded.value.auto_check, "update {tag}: the defaults");
            assert_eq!(corrupt_bytes(&dir, "update.json"), bytes, "update {tag}: kept aside");
            loaded.value.auto_check = false;
            crate::update::state::save(&path, &loaded).unwrap();
            assert!(!crate::update::state::load(&path).value.auto_check, "update {tag}: the choice sticks");

            // window.json
            let dir = base.join(tag).join("window");
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("window.json");
            std::fs::write(&path, bytes).unwrap();
            let loaded = load_window_state(&path);
            assert!(!loaded.blocked, "window {tag}: a damaged file must not block saves forever");
            assert_eq!(loaded.value, None, "window {tag}: the defaults");
            assert_eq!(corrupt_bytes(&dir, "window.json"), bytes, "window {tag}: kept aside");
            save_window_state(&path, &window(3, 4, 800, 600, None), loaded.blocked);
            assert_eq!(
                load_window_state(&path).value,
                Some(window(3, 4, 800, 600, None)),
                "window {tag}: the place sticks after a save"
            );
        }

        // A leading byte-order mark reads fine, and saves over the file normally.
        let bom = |json: &str| -> Vec<u8> {
            let mut out = vec![0xEF, 0xBB, 0xBF];
            out.extend_from_slice(json.as_bytes());
            out
        };
        let dir = base.join("bom");
        std::fs::create_dir_all(&dir).unwrap();

        let path = dir.join("prefs.json");
        std::fs::write(&path, bom(r#"{"channel":"experimental"}"#)).unwrap();
        let loaded = crate::prefs::load(&path);
        assert!(!loaded.blocked, "prefs bom: not blocked");
        assert_eq!(loaded.channel, UpdateChannel::Experimental, "prefs bom: read");
        assert_eq!(loaded.editor, EditorChoice::React, "prefs bom: the other field defaults");
        crate::prefs::save(&path, &loaded).unwrap();
        assert_eq!(crate::prefs::load(&path).channel, UpdateChannel::Experimental, "prefs bom: still reads");

        let path = dir.join("update.json");
        std::fs::write(&path, bom(r#"{"auto_check":false}"#)).unwrap();
        let loaded = crate::update::state::load(&path);
        assert!(!loaded.blocked, "update bom: not blocked");
        assert!(!loaded.value.auto_check, "update bom: read");
        crate::update::state::save(&path, &loaded).unwrap();
        assert!(!crate::update::state::load(&path).value.auto_check, "update bom: still reads");

        let path = dir.join("window.json");
        std::fs::write(
            &path,
            bom(r#"{"x":1,"y":2,"width":800,"height":600,"maximized":false,"monitor":"DISPLAY1"}"#),
        )
        .unwrap();
        let loaded = load_window_state(&path);
        assert!(!loaded.blocked, "window bom: not blocked");
        assert_eq!(loaded.value, Some(window(1, 2, 800, 600, Some("DISPLAY1"))), "window bom: read");

        // A locked file is left exactly as it is, and no save writes over it. The lock is let go
        // before the save, so it is the refusal that keeps the bytes and not the lock.
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let dir = base.join("locked");
            std::fs::create_dir_all(&dir).unwrap();
            let cases: [(&str, &str); 3] = [
                ("prefs.json", r#"{"channel":"experimental"}"#),
                ("update.json", r#"{"auto_check":false}"#),
                ("window.json", r#"{"x":1,"y":2,"width":800,"height":600,"maximized":false}"#),
            ];
            for (name, original) in cases {
                let path = dir.join(name);
                std::fs::write(&path, original).unwrap();
                let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
                let blocked = match name {
                    "prefs.json" => {
                        let loaded = crate::prefs::load(&path);
                        drop(held);
                        let refused = crate::prefs::save(&path, &loaded).is_err();
                        loaded.blocked && refused
                    }
                    "update.json" => {
                        let loaded = crate::update::state::load(&path);
                        drop(held);
                        let refused = crate::update::state::save(&path, &loaded).is_err();
                        loaded.blocked && refused
                    }
                    _ => {
                        let loaded = load_window_state(&path);
                        drop(held);
                        save_window_state(&path, &window(9, 9, 900, 700, None), loaded.blocked);
                        loaded.blocked
                    }
                };
                assert!(blocked, "{name}: a locked file blocks its save");
                assert_eq!(std::fs::read_to_string(&path).unwrap(), original, "{name}: bytes kept");
            }
        }
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_page_asked_for_while_the_window_loads_arrives_once_it_listens() {
        let mut nav = NavQueue::default();
        assert_eq!(nav.request(Some("fans")), NavAction::Create { id: 1 });
        // Still loading: the page waits instead of being dropped.
        assert_eq!(nav.request(Some("updates")), NavAction::None);
        assert_eq!(nav.loaded(1), NavAction::Schedule { id: 1 });
        // The last page asked for wins.
        assert_eq!(nav.due(1), Some("updates".to_string()));
        // Once ready, a page goes out at once.
        assert_eq!(nav.request(Some("fans")), NavAction::Emit { id: 1, page: "fans".to_string() });
    }

    #[test]
    fn a_page_asked_for_during_the_listener_delay_is_queued_and_last_wins() {
        let mut nav = NavQueue::default();
        assert_eq!(nav.request(Some("fans")), NavAction::Create { id: 1 });
        assert_eq!(nav.loaded(1), NavAction::Schedule { id: 1 });
        assert_eq!(nav.request(Some("updates")), NavAction::None);
        assert_eq!(nav.request(Some("scenes")), NavAction::None);
        assert_eq!(nav.due(1), Some("scenes".to_string()));
    }

    #[test]
    fn a_page_queued_for_a_closed_window_never_reaches_the_next_one() {
        let mut nav = NavQueue::default();
        assert_eq!(nav.request(Some("fans")), NavAction::Create { id: 1 });
        nav.closed(1);
        assert_eq!(nav.request(Some("updates")), NavAction::Create { id: 2 });
        // The old window's load and delayed delivery do nothing.
        assert_eq!(nav.loaded(1), NavAction::None);
        assert_eq!(nav.due(1), None);
        // The new window gets only its own page.
        assert_eq!(nav.loaded(2), NavAction::Schedule { id: 2 });
        assert_eq!(nav.due(2), Some("updates".to_string()));
    }

    #[test]
    fn a_failed_creation_leaves_the_next_request_a_fresh_window() {
        let mut nav = NavQueue::default();
        assert_eq!(nav.request(Some("fans")), NavAction::Create { id: 1 });
        nav.create_failed(1);
        assert_eq!(nav.request(None), NavAction::Create { id: 2 });
        assert_eq!(nav.loaded(1), NavAction::None, "the failed window stays forgotten");
        assert_eq!(nav.loaded(2), NavAction::Schedule { id: 2 });
        assert_eq!(nav.due(2), None, "focus without a page sends nothing");
    }

    #[test]
    fn a_second_request_focuses_a_loading_window_without_dropping_the_page() {
        let mut nav = NavQueue::default();
        assert_eq!(nav.request(None), NavAction::Create { id: 1 });
        assert_eq!(nav.request(Some("fans")), NavAction::None);
        assert_eq!(nav.loaded(1), NavAction::Schedule { id: 1 });
        assert_eq!(nav.due(1), Some("fans".to_string()));
    }
}
