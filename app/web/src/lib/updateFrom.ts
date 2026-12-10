// The version the editor last ran at (#595). The tray's update state names the version running
// and the one being installed, never the one before it, so after an install the editor remembers
// what it saw last time: the first Updates page on the new build can then list every release the
// person skipped. A missing or refused memory only means What's new stays as it was.

import { storeLocal } from "@/lib/storage";

export const CAME_FROM_KEY = "canvas-rgb.update-from";

/** The version stored from the last visit, if one is and storage can be read. */
export function readSeenVersion(): string | null {
  if (typeof window === "undefined") return null;
  try {
    return window.localStorage.getItem(CAME_FROM_KEY);
  } catch {
    return null;
  }
}

/** The version the person came from: the one last seen, when it is not the one running now. */
export function cameFromVersion(seen: string | null, current: string | null | undefined): string | null {
  if (!seen || !current || seen === current) return null;
  return seen;
}

/** Stores the running version for the next visit. A refused write loses only the memory. */
export function rememberVersion(current: string): void {
  try {
    storeLocal(CAME_FROM_KEY, current);
  } catch {
    // Storage can be refused (private mode, a full disk): the page works without it.
  }
}
