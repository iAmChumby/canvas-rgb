// The editor is an application, not a browser (#641). WebView2 still offers its own browser
// behaviour inside the window: a context menu with "Open link in new window" and "Save link as",
// link and image drags, and the browser's keys and zoom. The window's own policy
// (`app/src-tauri/src/editor.rs`) turns an outside address into a default-browser open and
// refuses a new window; this guard covers what a page can still see.
//
// It is installed once, at the app's root, and only in the Tauri host: the browser demo keeps
// every browser behaviour it has, because there it is a page in a browser.
//
// Text fields keep the native menu (Cut, Copy, Paste): the guard steps aside for an input, a
// textarea or a contenteditable. Everything else — links, images, labels, empty space — gets no
// menu. The webview-level context-menu switch is deliberately left on: it would also take the
// native menu away from a text field, and a page cannot put it back.
//
// A file dropped on a page that takes none is refused too (#937 A-025): the browser's own answer
// is to open the file in place of the editor. The window hands file drops to the page
// (`with_editor_policy` in `app/src-tauri/src/editor.rs`), because the Effects page imports a
// dropped effect; its handlers run first, and this guard leaves a drag they took alone.

import { tauriHost } from "@/lib/host";

/** A field that owns the native Cut / Copy / Paste menu. */
const EDITABLE =
  'input, textarea, [contenteditable=""], [contenteditable="true"], [contenteditable="plaintext-only"]';

/** True when the event happened in a text field. */
export function isEditableTarget(target: EventTarget | null): boolean {
  return target instanceof Element && target.closest(EDITABLE) !== null;
}

/** A select or an open menu, listbox, popover or dialog owns the keyboard (#473 row 5). */
const KEY_OWNING_SURFACE =
  'select, [role="combobox"], [role="listbox"], [role="dialog"], [role="alertdialog"], [role="menu"]';
const OPEN_SURFACE = '.popover[role="dialog"]:not([inert]), [role="alertdialog"], [aria-modal="true"]';
/** An editor panel on the page's own undo stack (the Scenes group panel), not a modal. */
const PAGE_UNDO_DIALOG = '[role="dialog"][data-page-undo="true"]';

/** True when the target sits in a field, a select, a menu, a popover or a real modal. */
function ownsKeys(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) return false;
  if (isEditableTarget(target)) return true;
  for (let el: Element | null = target; el; el = el.parentElement) {
    // The group panel carries role="dialog" for its focus trap, but its changes are on the page's
    // undo stack: skip it and still catch any real surface nested inside it.
    if (el.matches(PAGE_UNDO_DIALOG)) continue;
    if (el.matches(KEY_OWNING_SURFACE)) return true;
  }
  return false;
}

/**
 * Whether a plain Ctrl/Cmd key may be claimed by the page's undo, redo or duplicate handler.
 * AltGr (Ctrl+Alt) is a character, never an undo, and a text field, select, popover, menu or
 * real modal keeps its own keys — as does a key another handler already took, or a surface the
 * calling editor knows is open.
 */
export function canTakeEditorKey(
  event: Pick<KeyboardEvent, "ctrlKey" | "metaKey" | "altKey" | "defaultPrevented" | "target">,
  blocked = false,
): boolean {
  if (blocked || !(event.ctrlKey || event.metaKey) || event.altKey || event.defaultPrevented) return false;
  if (ownsKeys(event.target)) return false;
  return typeof document === "undefined" || document.querySelector(OPEN_SURFACE) === null;
}

/** Ctrl (or Cmd) with one of these letters is a browser command, never an editor shortcut. */
const BROWSER_CTRL_KEYS = new Set(["r", "p", "f", "g", "u", "s"]);

/** Ctrl (or Cmd) with one of these keys changes the browser's zoom. */
const ZOOM_KEYS = new Set(["+", "=", "-", "_", "0"]);

/**
 * Whether a key is one the browser owns. The editor's own keys (Ctrl+K, Ctrl+Z, Ctrl+Shift+Z,
 * Ctrl+Y, Ctrl+D, Ctrl+A, the clipboard keys and every bare key) are not in these sets.
 */
export function isBrowserKey(event: Pick<KeyboardEvent, "key" | "ctrlKey" | "metaKey" | "altKey">): boolean {
  if (event.key === "F5") return true;
  if (event.altKey && !event.ctrlKey && !event.metaKey) {
    return event.key === "ArrowLeft" || event.key === "ArrowRight";
  }
  if (!(event.ctrlKey || event.metaKey) || event.altKey) return false;
  return BROWSER_CTRL_KEYS.has(event.key.toLowerCase()) || ZOOM_KEYS.has(event.key);
}

let remove: (() => void) | null = null;

/**
 * Installs the guard and returns the function that removes it. In a plain browser it installs
 * nothing and returns a no-op. Calling it again while it is installed returns the same remover.
 */
export function installBrowserGuard(): () => void {
  if (typeof window === "undefined" || tauriHost() === null) return () => undefined;
  if (remove) return remove;

  const onContextMenu = (event: MouseEvent) => {
    // A text field's menu is the native Cut / Copy / Paste; every other target gets none.
    if (!isEditableTarget(event.target)) event.preventDefault();
  };

  const onDragStart = (event: DragEvent) => {
    // A link dragged out of the window leaves a file or a shortcut behind; an image drag is the
    // browser's own "save image" gesture. The app's own drags are pointer drags, not HTML5 ones.
    if (event.target instanceof Element && event.target.closest("a[href], img")) event.preventDefault();
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (isBrowserKey(event)) event.preventDefault();
  };

  const onWheel = (event: WheelEvent) => {
    if (event.ctrlKey) event.preventDefault();
  };

  const onDragOverOrDrop = (event: DragEvent) => {
    // Only files: text dragged into a field stays the field's own business.
    if (event.defaultPrevented || !event.dataTransfer?.types.includes("Files")) return;
    event.preventDefault();
    // The pointer says that this place takes no file.
    event.dataTransfer.dropEffect = "none";
  };

  document.addEventListener("contextmenu", onContextMenu);
  document.addEventListener("dragstart", onDragStart);
  window.addEventListener("keydown", onKeyDown);
  // Not passive: a passive listener cannot stop the browser's Ctrl+wheel zoom.
  window.addEventListener("wheel", onWheel, { passive: false });
  window.addEventListener("dragover", onDragOverOrDrop);
  window.addEventListener("drop", onDragOverOrDrop);

  remove = () => {
    document.removeEventListener("contextmenu", onContextMenu);
    document.removeEventListener("dragstart", onDragStart);
    window.removeEventListener("keydown", onKeyDown);
    window.removeEventListener("wheel", onWheel);
    window.removeEventListener("dragover", onDragOverOrDrop);
    window.removeEventListener("drop", onDragOverOrDrop);
    remove = null;
  };
  return remove;
}
