//! The editor window. Created on demand, destroyed on close (not hidden): a destroyed
//! window takes its WebView2 processes with it, so an idle tray costs no WebView.
//!
//! The React editor is the one the tray opens. The GPUI editor was removed on 2026-12-10; a
//! prefs file that still names it is ignored (#202).

use std::time::Duration;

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
        Ok(window) => harden_webview(&window),
        Err(e) => log::append(&format!("could not create the editor window: {e}")),
    }
}

/// The editor window's builder: its one size, its icon, its page request and the one address
/// policy every navigation and new-window request goes through (#641).
fn editor_builder<'a, R: Runtime>(
    app: &'a AppHandle<R>,
    page: Option<String>,
) -> Result<WebviewWindowBuilder<'a, R, AppHandle<R>>, String> {
    let mut builder = WebviewWindowBuilder::new(app, EDITOR_LABEL, WebviewUrl::App("index.html".into()))
        .title("canvas-rgb")
        .inner_size(1280.0, 860.0)
        .min_inner_size(900.0, 600.0)
        .center();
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
        let window = editor_builder(app.handle(), None).unwrap().build().unwrap();
        assert_eq!(window.label(), EDITOR_LABEL);
        assert_eq!(window_action(&window.url().unwrap()), WindowAction::Stay);
    }
}
