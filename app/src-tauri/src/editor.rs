//! The editor window. Created on demand, destroyed on close (not hidden): a destroyed
//! window takes its WebView2 processes with it, so an idle tray costs no WebView.
//!
//! The React editor is the one the tray opens. The GPUI editor was removed on 2026-12-10; a
//! prefs file that still names it is ignored (#202).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{AppHandle, Emitter, Manager, Runtime, WebviewUrl, WebviewWindowBuilder};
use url::Url;

use canvas_proto::tauri::{EditorChoice, NavigatePayload, EVT_NAVIGATE, EVT_STATE_CHANGED};

use crate::{log, update};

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
/// Whether it covers the first page load is unmeasured: `docs/bug-classes.md`, #641. Debug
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

/// Opens the editor, or focuses the open one. `page` (e.g. `"fans"`) is sent as
/// `canvas://navigate` once the editor has loaded. Safe to call from any thread.
///
/// The editor that opens comes back: always React.
pub fn open<R: Runtime>(app: &AppHandle<R>, page: Option<&str>) -> EditorChoice {
    let choice = opened_editor(stored_editor(app));
    open_react(app, page);
    choice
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
    if let Err(e) = app.run_on_main_thread(move || open_on_main(&handle, page)) {
        log::append(&format!("could not schedule the editor window: {e}"));
    }
}

fn open_on_main<R: Runtime>(app: &AppHandle<R>, page: Option<String>) {
    if let Some(window) = app.get_webview_window(EDITOR_LABEL) {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        if let Some(page) = page {
            let _ = window.emit(EVT_NAVIGATE, NavigatePayload { page });
        }
        return;
    }

    let builder = match editor_builder(app, page) {
        Ok(builder) => builder,
        Err(e) => {
            log::append(&e);
            return;
        }
    };
    match builder.build() {
        Ok(window) => {
            harden_webview(&window);
            remember_window_place(&window);
        }
        Err(e) => log::append(&format!("could not create the editor window: {e}")),
    }
}

/// Where the editor window was and how big it was the last time it closed (#753). Kept in the
/// tray's own folder, beside its preferences.
const WINDOW_STATE_FILE: &str = "window.json";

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

/// A screen rectangle in physical pixels: a window or a monitor's work area.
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
    MonitorRect {
        name: monitor.name().cloned(),
        area: Rect { x: area.position.x, y: area.position.y, width: area.size.width, height: area.size.height },
    }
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

fn load_window_state(path: &Path) -> Option<WindowState> {
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str(&text) {
        Ok(state) => Some(state),
        Err(e) => {
            log::append(&format!(
                "editor window: {} does not parse ({e}); using the default place",
                path.display()
            ));
            None
        }
    }
}

/// Writes next to the file, then renames over it, so a crash never leaves half a file.
fn save_window_state(path: &Path, state: &WindowState) {
    if let Some(dir) = path.parent() {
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

/// The window's shape while it is neither maximised nor minimised: kept so a maximised close
/// still restores the shape the person built.
type NormalRect = Option<(i32, i32, u32, u32)>;

fn current_rect<R: Runtime>(window: &tauri::WebviewWindow<R>) -> Option<(i32, i32, u32, u32)> {
    let position = window.outer_position().ok()?;
    let size = window.inner_size().ok()?;
    Some((position.x, position.y, size.width, size.height))
}

fn is_normal<R: Runtime>(window: &tauri::WebviewWindow<R>) -> bool {
    !window.is_maximized().unwrap_or(false) && !window.is_minimized().unwrap_or(false)
}

/// Keeps the last normal shape as the window moves and resizes, and saves it (with the maximised
/// flag) when the window closes. The window is destroyed on close, so this is the only chance.
fn remember_window_place<R: Runtime>(window: &tauri::WebviewWindow<R>) {
    let app = window.app_handle().clone();
    let normal: Arc<Mutex<NormalRect>> =
        Arc::new(Mutex::new(if is_normal(window) { current_rect(window) } else { None }));
    window.on_window_event(move |event| {
        let Some(window) = app.get_webview_window(EDITOR_LABEL) else {
            return;
        };
        match event {
            tauri::WindowEvent::Moved(_) | tauri::WindowEvent::Resized(_) => {
                if is_normal(&window) {
                    if let Some(rect) = current_rect(&window) {
                        *normal.lock().unwrap_or_else(|p| p.into_inner()) = Some(rect);
                    }
                }
            }
            tauri::WindowEvent::CloseRequested { .. } => {
                let maximized = window.is_maximized().unwrap_or(false);
                let current = current_rect(&window);
                let mut normal = normal.lock().unwrap_or_else(|p| p.into_inner());
                if is_normal(&window) {
                    if let Some(rect) = current {
                        *normal = Some(rect);
                    }
                }
                if let Some((x, y, width, height)) = normal.or(current) {
                    let monitor = window.current_monitor().ok().flatten().and_then(|m| m.name().cloned());
                    save_window_state(
                        &window_state_path(),
                        &WindowState { x, y, width, height, maximized, monitor },
                    );
                }
            }
            _ => {}
        }
    });
}

/// The editor window's builder: its size and place (the last ones, or the default), its icon, its
/// page request and the one address policy every navigation and new-window request goes through
/// (#641, #753).
fn editor_builder<'a, R: Runtime>(
    app: &'a AppHandle<R>,
    page: Option<String>,
) -> Result<WebviewWindowBuilder<'a, R, AppHandle<R>>, String> {
    let saved = load_window_state(&window_state_path());
    editor_builder_with(app, page, saved)
}

/// [`editor_builder`] with the saved place given, so a test never reads the person's file.
fn editor_builder_with<'a, R: Runtime>(
    app: &'a AppHandle<R>,
    page: Option<String>,
    saved: Option<WindowState>,
) -> Result<WebviewWindowBuilder<'a, R, AppHandle<R>>, String> {
    let mut builder = WebviewWindowBuilder::new(app, EDITOR_LABEL, WebviewUrl::App("index.html".into()))
        .title("canvas-rgb")
        .min_inner_size(900.0, 600.0);
    match saved.and_then(|saved| place(&saved, &monitor_rects(app))) {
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

    if let Some(page) = page {
        let handle = app.clone();
        builder = builder.on_page_load(move |_window, payload| {
            if payload.event() != PageLoadEvent::Finished {
                return;
            }
            let handle = handle.clone();
            let page = page.clone();
            std::thread::spawn(move || {
                std::thread::sleep(NAVIGATE_DELAY);
                if let Some(window) = handle.get_webview_window(EDITOR_LABEL) {
                    let _ = window.emit(EVT_NAVIGATE, NavigatePayload { page });
                }
            });
        });
    }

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
        let window = editor_builder_with(app.handle(), None, None).unwrap().build().unwrap();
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
    fn the_window_place_survives_a_save_and_a_load() {
        let dir = std::env::temp_dir().join(format!("canvas-rgb-window-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("window.json");
        let saved = window(120, 90, 1024, 768, Some("DISPLAY1"));
        save_window_state(&path, &saved);
        assert_eq!(load_window_state(&path), Some(saved));
        assert!(!path.with_extension("json.tmp").exists(), "no temp file left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
