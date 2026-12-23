//! Closing the editor window without losing unsaved work (#889).
//!
//! A destroyed WebView2 does not run the page's `beforeunload`, so the shell holds the close,
//! asks the page and waits for one of two answers: "nothing to lose, close" (also what Save and
//! Discard end in) or "my question is up". Keep editing sends nothing: the window just stays.
//!
//! A page that answers neither within [`ANSWER_TIMEOUT`] is closed: it is crashed, still loading
//! or showing an error, and the person must never be trapped in a window that will not close.
//! Two seconds is far above an answer from a healthy page (one event and one command) and short
//! enough that a dead window does not feel stuck.

use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime, WebviewWindow};

use crate::{editor, log, tray};

pub const EVT_CLOSE_ASK: &str = "canvas://close-ask";
pub const ANSWER_TIMEOUT: Duration = Duration::from_secs(2);
/// A leaving page sends its last calls (a light put back) as it lets go. The window is hidden at
/// once and destroyed this much later, so they are not cut off with its WebView2.
const LAST_CALLS: Duration = Duration::from_millis(300);

/// What happens once the page lets go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Then {
    /// X, Alt+F4: the window closes and the tray stays.
    Close,
    /// Quit from the tray menu.
    Quit,
}

#[derive(Serialize, Clone)]
struct CloseAsk {
    ask: u64,
}

/// The questions put to the page. At most one waits for an answer; at most one is held by the
/// page's own prompt.
#[derive(Default)]
struct Asks {
    last: u64,
    waiting: Option<(u64, Then)>,
    held: Option<(u64, Then)>,
}

impl Asks {
    /// A new question, or `None` while one still waits: a held-down Alt+F4 must not push the
    /// deadline away for ever. A Quit asked meanwhile is what the waiting question ends in.
    fn ask(&mut self, then: Then) -> Option<u64> {
        if let Some((_, waiting)) = &mut self.waiting {
            if then == Then::Quit {
                *waiting = then;
            }
            return None;
        }
        self.last += 1;
        self.waiting = Some((self.last, then));
        Some(self.last)
    }

    /// A second press over a question already up (`again`, the page's word) keeps its Quit. The
    /// page says so only while that question stands: after Keep editing the Quit is gone.
    fn keep_quit(&mut self, again: bool) {
        if again && self.held.is_some_and(|(_, then)| then == Then::Quit) {
            if let Some((_, waiting)) = &mut self.waiting {
                *waiting = Then::Quit;
            }
        }
    }

    /// The page's prompt is up for `ask`: no deadline any more. False for a stale answer.
    fn hold(&mut self, ask: u64, again: bool) -> bool {
        if self.waiting.is_some_and(|(id, _)| id == ask) {
            self.keep_quit(again);
            self.held = self.waiting.take();
            return true;
        }
        false
    }

    /// The page lets go of `ask`, at once or after its prompt's Save or Discard.
    fn leave(&mut self, ask: u64, again: bool) -> Option<Then> {
        if self.waiting.is_some_and(|(id, _)| id == ask) {
            self.keep_quit(again);
        }
        let then = [self.waiting, self.held].into_iter().flatten().find(|(id, _)| *id == ask)?.1;
        self.waiting = None;
        self.held = None;
        Some(then)
    }

    /// The deadline of `ask` passed with no answer.
    fn expire(&mut self, ask: u64) -> Option<Then> {
        if self.waiting.is_some_and(|(id, _)| id == ask) {
            self.held = None;
            return self.waiting.take().map(|(_, then)| then);
        }
        None
    }

    /// A new window: nothing asked of the old one counts. The numbers go on, so an old timer or
    /// answer can never match a new question.
    fn reset(&mut self) {
        self.waiting = None;
        self.held = None;
    }
}

static ASKS: Mutex<Asks> = Mutex::new(Asks { last: 0, waiting: None, held: None });

fn asks() -> MutexGuard<'static, Asks> {
    ASKS.lock().unwrap_or_else(|p| p.into_inner())
}

/// Called when an editor window is created.
pub fn reset() {
    asks().reset();
}

/// Asks the open editor whether it may go. The caller has already held the close. With no
/// editor window there is nothing to lose.
pub fn request<R: Runtime>(app: &AppHandle<R>, then: Then) {
    let Some(window) = app.get_webview_window(editor::EDITOR_LABEL) else {
        finish(app, then);
        return;
    };
    let Some(ask) = asks().ask(then) else {
        return;
    };
    if let Err(e) = window.emit(EVT_CLOSE_ASK, CloseAsk { ask }) {
        log::append(&format!("could not ask the editor before closing it: {e}"));
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(ANSWER_TIMEOUT);
        let expired = asks().expire(ask);
        if let Some(then) = expired {
            log::append(&format!(
                "the editor did not answer within {} s; closing it",
                ANSWER_TIMEOUT.as_secs()
            ));
            finish(&app, then);
        }
    });
}

fn finish<R: Runtime>(app: &AppHandle<R>, then: Then) {
    match then {
        Then::Quit => tray::quit(app),
        Then::Close => {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || close_window(&handle));
        }
    }
}

/// Hides the window now and destroys it [`LAST_CALLS`] later, unless it was opened again.
fn close_window<R: Runtime>(app: &AppHandle<R>) {
    let Some(window) = app.get_webview_window(editor::EDITOR_LABEL) else {
        return;
    };
    // The place may have changed while the question was up, so it is saved again.
    editor::save_place_now(app);
    if let Err(e) = window.hide() {
        log::append(&format!("could not hide the editor window: {e}"));
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(LAST_CALLS);
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            let Some(window) = handle.get_webview_window(editor::EDITOR_LABEL) else {
                return;
            };
            if window.is_visible().unwrap_or(false) {
                return;
            }
            // `destroy` closes without another close request.
            if let Err(e) = window.destroy() {
                log::append(&format!("could not close the editor window: {e}"));
            }
        });
    });
}

/// The page's answer. `held`: its prompt is up. Otherwise it lets the window go.
#[tauri::command]
pub fn editor_close_answer<R: Runtime>(window: WebviewWindow<R>, ask: u64, held: bool, again: bool) {
    if window.label() != editor::EDITOR_LABEL {
        return;
    }
    if held {
        if asks().hold(ask, again) {
            // The question comes forward, whether this was the first press or a later one.
            let _ = window.unminimize();
            let _ = window.show();
            let _ = window.set_focus();
        }
    } else {
        let then = asks().leave(ask, again);
        if let Some(then) = then {
            finish(window.app_handle(), then);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_with_nothing_to_lose_lets_the_window_go_at_once() {
        let mut asks = Asks::default();
        let id = asks.ask(Then::Close).unwrap();
        assert_eq!(asks.leave(id, false), Some(Then::Close));
        assert_eq!(asks.expire(id), None, "the deadline finds nothing left");
    }

    #[test]
    fn a_page_that_does_not_answer_is_closed() {
        let mut asks = Asks::default();
        let id = asks.ask(Then::Close).unwrap();
        assert_eq!(asks.expire(id), Some(Then::Close));
        assert_eq!(asks.leave(id, false), None, "a late answer does nothing");
    }

    #[test]
    fn a_page_holding_its_question_has_no_deadline_and_can_let_go_later() {
        let mut asks = Asks::default();
        let id = asks.ask(Then::Close).unwrap();
        assert!(asks.hold(id, false));
        assert_eq!(asks.expire(id), None);
        assert_eq!(asks.leave(id, false), Some(Then::Close));
    }

    #[test]
    fn a_held_down_close_neither_repeats_the_question_nor_moves_the_deadline() {
        let mut asks = Asks::default();
        let id = asks.ask(Then::Close).unwrap();
        for _ in 0..20 {
            assert_eq!(asks.ask(Then::Close), None);
        }
        assert_eq!(asks.expire(id), Some(Then::Close));
    }

    #[test]
    fn a_second_press_asks_again_so_a_page_that_died_with_its_question_up_still_closes() {
        let mut asks = Asks::default();
        let first = asks.ask(Then::Close).unwrap();
        asks.hold(first, false);
        let second = asks.ask(Then::Close).unwrap();
        assert_eq!(asks.expire(second), Some(Then::Close));
    }

    #[test]
    fn quit_stays_quit_and_keep_editing_does_not_carry_it_to_the_next_close() {
        let mut asks = Asks::default();
        let id = asks.ask(Then::Close).unwrap();
        assert_eq!(asks.ask(Then::Quit), None);
        assert_eq!(asks.leave(id, false), Some(Then::Quit));

        let quit = asks.ask(Then::Quit).unwrap();
        asks.hold(quit, false);
        // Keep editing sends nothing. The next X is its own question.
        let close = asks.ask(Then::Close).unwrap();
        asks.hold(close, false);
        assert_eq!(asks.leave(close, false), Some(Then::Close));
    }

    #[test]
    fn an_answer_meant_for_an_earlier_window_does_nothing() {
        let mut asks = Asks::default();
        let old = asks.ask(Then::Close).unwrap();
        asks.reset();
        let new = asks.ask(Then::Close).unwrap();
        assert_ne!(old, new);
        assert_eq!(asks.leave(old, false), None);
        assert!(!asks.hold(old, false));
    }

    #[test]
    fn a_second_press_over_a_quit_question_still_quits() {
        let mut asks = Asks::default();
        let quit = asks.ask(Then::Quit).unwrap();
        asks.hold(quit, false);
        let close = asks.ask(Then::Close).unwrap();
        asks.hold(close, true);
        let third = asks.ask(Then::Close).unwrap();
        // The page became clean with its question up: it lets go at once.
        assert_eq!(asks.leave(third, true), Some(Then::Quit));
    }

    #[test]
    fn the_names_are_the_ones_the_page_uses_and_the_shell_mounts_its_listener() {
        let page = include_str!("../../web/src/lib/windowClose.ts");
        assert!(page.contains(&format!("\"{EVT_CLOSE_ASK}\"")), "the event name drifted");
        assert!(page.contains("\"editor_close_answer\""), "the command name drifted");
        assert!(page.contains("{ ask, held, again }"), "the argument names drifted");
        assert!(include_str!("../../web/src/shell/Shell.tsx").contains("listenForWindowClose()"));
    }

    /// The close is worth holding only while every path goes through here: a source check, because
    /// the mock runtime does not deliver a real close request to a window's own listeners.
    #[test]
    fn the_close_event_and_the_tray_quit_both_ask_first() {
        let editor = include_str!("editor.rs");
        let close = &editor[editor.find("WindowEvent::CloseRequested").expect("close handler")..];
        let held = close.find("api.prevent_close()").expect("the close is no longer held");
        assert!(held < close.find("close::request(").expect("the page is no longer asked"));
        let tray = include_str!("tray.rs");
        assert!(tray.contains("\"quit\" => close::request(app, close::Then::Quit)"));
        assert!(include_str!("main.rs").contains("close::editor_close_answer"));
    }
}
