"use client";

import { useLayoutEffect, type RefObject } from "react";

/**
 * Alt+letter runs a control inside one surface (#723, AK-25). The page owns the chord: the
 * controls carry `data-access-key` (and `aria-keyshortcuts` for what a reader says), never a
 * native `accessKey`, so the browser cannot fire one behind an open prompt and the hook cannot
 * double-fire with it.
 *
 * Only one surface answers a letter: a surface passes `enabled: false` while a prompt over it is
 * up, and when two live surfaces both have the letter, the newest one takes it. When a surface
 * answers, the chord is `preventDefault()`ed; when none has the letter, nothing happens.
 */
/** The surfaces whose keys are live, oldest first. */
const live: RefObject<HTMLElement | null>[] = [];

/** The enabled key of a surface that answers `letter`, if it has one. */
function keyIn(root: HTMLElement | null, letter: string): HTMLElement | undefined {
  if (!root) return undefined;
  return Array.from(root.querySelectorAll<HTMLElement>("[data-access-key]")).find(
    (el) => el.getAttribute("data-access-key")?.toLowerCase() === letter && !(el as HTMLButtonElement).disabled,
  );
}

export function useAccessKeys(
  rootRef: RefObject<HTMLElement | null>,
  { enabled = true }: { enabled?: boolean } = {},
): void {
  useLayoutEffect(() => {
    if (!enabled) return;
    live.push(rootRef);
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
      const letter = event.key.toLowerCase();
      // Two live surfaces may share a letter (an inline prompt beside an open editor): only the
      // newest one that has the letter answers, so one press never acts twice.
      const owner = [...live].reverse().find((ref) => keyIn(ref.current, letter) !== undefined);
      if (owner !== rootRef) return;
      const target = keyIn(rootRef.current, letter);
      if (!target) return;
      event.preventDefault();
      target.click();
    };
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("keydown", onKey);
      const at = live.lastIndexOf(rootRef);
      if (at >= 0) live.splice(at, 1);
    };
  }, [enabled, rootRef]);
}
