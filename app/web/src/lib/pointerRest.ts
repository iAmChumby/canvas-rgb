// Pointing is a movement. A menu that closes over a control, or a list that scrolls, puts that
// control under a pointer that rested: the browser says it entered, and nothing should change for
// it. The place the pointer last moved to is the window's, not a component's: the picker that asks
// is often made new by the very press that uncovered it.

let at: { x: number; y: number } | null = null;

if (typeof window !== "undefined") {
  window.addEventListener(
    "pointermove",
    (e) => {
      at = { x: e.clientX, y: e.clientY };
    },
    { capture: true, passive: true },
  );
}

/** Whether an enter event came to a pointer that did not move. */
export const pointerRested = (e: { clientX: number; clientY: number }): boolean =>
  at !== null && Math.abs(at.x - e.clientX) < 1 && Math.abs(at.y - e.clientY) < 1;
