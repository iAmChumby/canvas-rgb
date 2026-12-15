"use client";

import { useEffect, type RefObject } from "react";

/**
 * Alt+letter runs a control inside one surface (#723, AK-25). The page owns the chord: the
 * controls carry `data-access-key` (and `aria-keyshortcuts` for what a reader says), never a
 * native `accessKey`, so the browser cannot fire one behind an open prompt and the hook cannot
 * double-fire with it.
 *
 * Only the surface that is open answers: a surface passes `enabled: false` while a prompt over
 * it is up. When the open surface has the letter the chord is `preventDefault()`ed; when it
 * has not, nothing happens. Two surfaces may share a letter, because only one is enabled.
 */
export function useAccessKeys(
  rootRef: RefObject<HTMLElement | null>,
  { enabled = true }: { enabled?: boolean } = {},
): void {
  useEffect(() => {
    if (!enabled) return;
    const onKey = (event: KeyboardEvent) => {
      if (!event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
      if (event.key.length !== 1) return;
      // A press typed into a field is the field's (#796): it inserts nothing and steals
      // nothing, so the surface's keys wait until the keyboard is on a control. A range or
      // button-like input holds no typed text, so its presses still count.
      const pressed = event.target as HTMLElement | null;
      const field = pressed?.closest?.("input, textarea, select, [contenteditable='true']");
      if (
        field &&
        !(
          field instanceof HTMLInputElement &&
          ["button", "checkbox", "file", "radio", "range", "reset", "submit"].includes(field.type)
        )
      ) {
        return;
      }
      const root = rootRef.current;
      if (!root) return;
      const letter = event.key.toLowerCase();
      const target = Array.from(root.querySelectorAll<HTMLElement>("[data-access-key]")).find(
        (el) =>
          el.getAttribute("data-access-key")?.toLowerCase() === letter &&
          !(el as HTMLButtonElement).disabled,
      );
      if (!target) return;
      event.preventDefault();
      target.click();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [enabled, rootRef]);
}
