// The takeover: while the onboarding is open it owns the whole window. The shell reads this to
// hide the rail, the strip and the banners; the onboarding sets it while it is on screen.
//
// It is a plain external store (the same shape as `useSnap`) so the shell does not have to
// import the Layout page to know whether the onboarding is open.

import { useSyncExternalStore } from "react";

let open = false;
const listeners = new Set<() => void>();

/** Says whether the onboarding is on screen. Called by the onboarding, on mount and unmount. */
export function setTakeover(on: boolean): void {
  if (open === on) return;
  open = on;
  for (const l of listeners) l();
}

function subscribe(l: () => void): () => void {
  listeners.add(l);
  return () => {
    listeners.delete(l);
  };
}

/** True while the onboarding has the window. */
export function useTakeover(): boolean {
  return useSyncExternalStore(
    subscribe,
    () => open,
    () => false,
  );
}

// The header takeover's own flag (#750): the setup checklist hides while it is up, so one setup
// surface is on screen at a time. It is written by the chain takeover alone, in a layout effect
// (before the paint), so the checklist is never drawn under it for a frame. A flow opened from a
// device's row is not the header takeover and does not set it.
let header = false;

/** Says whether the header takeover is on screen. Called by the chain takeover only. */
export function setHeaderTakeover(on: boolean): void {
  if (header === on) return;
  header = on;
  for (const l of listeners) l();
}

/** True while the header takeover has the window. */
export function useHeaderTakeover(): boolean {
  return useSyncExternalStore(
    subscribe,
    () => header,
    () => false,
  );
}
