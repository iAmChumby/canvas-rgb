"use client";

// The focus one modal surface owns while it is open (#232, #722): it takes the keyboard when it
// opens, Tab and Shift+Tab cycle inside it, a Tab from a control behind it is pulled back in,
// Escape closes it, and closing it gives the keyboard back to the control that opened it. One
// implementation, two placements.
//
// Placement is the whole design. A topmost dialog runs at window capture and stops the keys
// before anything else on the page can act on them; that is what keeps a palette open over the
// phone layer sheet from fighting the sheet's own trap (the sheet never sees a Tab or an Escape
// the palette owns). A sheet keeps its legacy placement, bubble on document, behind the
// `capture: false` flag, so its behaviour over the page behind it is unchanged.

import { useLayoutEffect, useRef, type RefObject } from "react";

/** What Tab reaches inside a dialog, in document order. */
const FOCUSABLE =
  'button:not([disabled]):not([tabindex="-1"]), [href]:not([tabindex="-1"]), input:not([disabled]):not([tabindex="-1"]), select:not([disabled]):not([tabindex="-1"]), textarea:not([disabled]):not([tabindex="-1"]), [tabindex]:not([tabindex="-1"])';

/**
 * The open traps, oldest first. One trap acts on Tab and Escape: the newest capture trap if any is
 * open (the palette is over everything, whenever it opened), otherwise the newest bubble trap. So a
 * menu opened inside a sheet owns the next Escape even though the sheet's listener was registered
 * first on the same node (#722). The order is the order the surfaces opened in, not the order their
 * listeners were last re-registered, so a host re-rendering never jumps ahead of a menu inside it.
 */
const openTraps: { token: object; capture: boolean }[] = [];

function ownerOfKeys(): object | undefined {
  for (let i = openTraps.length - 1; i >= 0; i--) if (openTraps[i]!.capture) return openTraps[i]!.token;
  return openTraps[openTraps.length - 1]?.token;
}

/** The elements Tab reaches inside a surface, in document order. */
export function focusablesIn(root: HTMLElement | null): HTMLElement[] {
  if (!root) return [];
  return Array.from(root.querySelectorAll<HTMLElement>(FOCUSABLE));
}

export function useFocusTrap({
  panelRef,
  onEscape,
  capture = true,
  enabled = true,
  autoFocus = true,
  restoreFocus = true,
  initialFocus,
}: {
  panelRef: RefObject<HTMLElement | null>;
  onEscape: () => void;
  /**
   * Where the key listener sits. The default, true, is a window-capture listener: the palette's
   * trap, which has to preempt the phone sheet's document-bubble trap while it is over it.
   * False is a document-bubble listener: the phone sheet's own placement, unchanged.
   */
  capture?: boolean;
  /** False while the dialog is closed or stepped aside (a picker over the phone sheet): no trap. */
  enabled?: boolean;
  /** Move the keyboard into the surface when it opens. The default is on. */
  autoFocus?: boolean;
  /** Give the keyboard back to whatever had it when the surface closes. The default is on. */
  restoreFocus?: boolean;
  /**
   * Which control takes the keyboard on open, when the first focusable child is not the likely
   * next action. It is read once, when the surface opens.
   */
  initialFocus?: () => HTMLElement | null | undefined;
}) {
  // The two halves of the surface's life that Tab containment cannot do: taking the keyboard in
  // when it opens, and handing it back when it closes, so focus never falls to the page body.
  // A layout effect: it reads the opener before a child's own focus (a name field selecting
  // itself) has moved the keyboard, and it restores before the closing surface leaves the page.
  useLayoutEffect(() => {
    if (!enabled) return;
    const panel = panelRef.current;
    if (!panel) return;
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    let gaveTabIndex = false;
    if (autoFocus && !panel.contains(document.activeElement)) {
      const wanted = initialFocus?.();
      const first = wanted ?? focusablesIn(panel)[0];
      if (first) {
        first.focus();
      } else {
        // A panel that holds only text takes the focus itself, so Tab starts inside it.
        if (!panel.hasAttribute("tabindex")) {
          panel.tabIndex = -1;
          gaveTabIndex = true;
        }
        panel.focus();
      }
    }
    return () => {
      if (gaveTabIndex) panel.removeAttribute("tabindex");
      if (!restoreFocus || !opener || opener === document.body || !opener.isConnected) return;
      const active = document.activeElement;
      // Focus went somewhere else on purpose (a click on another control): leave it there. It
      // came back here only when it is still in the surface, or nowhere (the body).
      if (active && active !== document.body && active !== panel && !panel.contains(active)) return;
      opener.focus({ preventScroll: true });
    };
    // initialFocus is a fresh closure each render; a surface decides its first control once.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [enabled, panelRef, autoFocus, restoreFocus]);

  const token = useRef<object>({});
  useLayoutEffect(() => {
    if (!enabled) return;
    const mine = { token: token.current, capture };
    openTraps.push(mine);
    return () => {
      const at = openTraps.lastIndexOf(mine);
      if (at >= 0) openTraps.splice(at, 1);
    };
  }, [enabled, capture]);

  useLayoutEffect(() => {
    if (!enabled) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Tab" && event.key !== "Escape") return;
      // A surface opened over this one owns the key.
      if (ownerOfKeys() !== token.current) return;
      // A bubble trap follows the page: a control that already used the key (the code editor's
      // Tab indents) keeps it. A capture trap is ahead of everyone and cannot see that yet.
      if (!capture && event.defaultPrevented) return;
      // A key this dialog owns must not travel further: a trap behind it (the sheet's, for the
      // palette) would otherwise act on it even mid-panel, where no focus moved. The sheet (the
      // bubble listener) stops only its Escape, as it always did, so the page's own Tab
      // listeners still see Tab while it is open.
      if (capture || event.key === "Escape") event.stopPropagation();
      if (event.key === "Escape") {
        event.preventDefault();
        onEscape();
        return;
      }
      const panel = panelRef.current;
      if (!panel) return;
      const items = focusablesIn(panel);
      if (items.length === 0) {
        event.preventDefault();
        panel.focus();
        return;
      }
      const first = items[0]!;
      const last = items[items.length - 1]!;
      const active = document.activeElement;
      if (!panel.contains(active)) {
        event.preventDefault();
        (event.shiftKey ? last : first).focus();
        return;
      }
      if (event.shiftKey && (active === first || active === panel)) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && (active === last || active === panel)) {
        event.preventDefault();
        first.focus();
      }
      // Mid-panel, Tab is the browser's own; only the edges wrap.
    };
    if (capture) {
      window.addEventListener("keydown", onKey, true);
      return () => window.removeEventListener("keydown", onKey, true);
    }
    document.addEventListener("keydown", onKey, false);
    return () => document.removeEventListener("keydown", onKey, false);
  }, [panelRef, onEscape, capture, enabled]);
}
