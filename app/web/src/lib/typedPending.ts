// A number typed into a field and not committed yet (no Enter, no blur) is work too: Back and
// closing the window do neither, so a page that holds edits counts it (#473). The field says so
// here; the page's guard asks, its prompt takes the focus, and the blur commits the number.

import { useEffect, useSyncExternalStore } from "react";

let count = 0;
const listeners = new Set<() => void>();
const change = (by: number) => {
  count += by;
  for (const listener of listeners) listener();
};
const subscribe = (listener: () => void) => {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
};

/** A field's side: `pending` while it holds typed text it has not committed. */
export function useTypedPending(pending: boolean): void {
  useEffect(() => {
    if (!pending) return;
    change(1);
    return () => change(-1);
  }, [pending]);
}

/** A page's side: some field on it holds typed text. */
export function useAnyTyped(): boolean {
  return useSyncExternalStore(subscribe, () => count > 0, () => false);
}
