"use client";

// The guard an editor with unsaved work registers while it has changes (#474).
//
// Three things are the same for every one of them, and they live here:
//   - the shell asks the guard before it changes page (`lib/navigationGuard.ts`): a rail link, a
//     banner, the tray's own navigate,
//   - the browser's Back lands on an entry of the editor's own, so Back asks instead of
//     leaving, and that entry is taken back when there is nothing left to lose,
//   - the browser is warned when the window is closed.
//
// What the editor does with the answer is its own: the stack builder closes onto the effects page
// by rewriting the URL of the entry it lands on, and the pattern editor's Cancel replaces its page
// with the effects page. Both take the guard's entry back first (`strictEntry`) and leave nothing
// that reopens the editor.

import { useCallback, useEffect, useRef } from "react";
import { cancelNavigation, setNavigationGuard } from "@/lib/navigationGuard";

/** Said when a save that would leave or close stays, because more was changed while it ran. */
export const STAYED_OPEN = "Saved. You made more changes since, so this page is still open.";

/** Why the prompt opened: the Cancel key, an in-app page change, or the browser's Back. */
export type LeaveReason = "close" | "navigation" | "back";

/**
 * True when an entry of this app sits behind the current one: the editor was opened from another
 * page, so a Back past it lands in the app. False on a direct load or a reload of the first page,
 * where a Back past it would leave the document. Read it when the editor opens, before the guard
 * pushes its own entry.
 *
 * Only the Navigation API can say (it lists only the same-origin entries, so a page opened from
 * another site counts as a first page). `history.length` cannot: it counts every entry of the tab,
 * and is 2 on a fresh direct load of a page that has pushed one entry. A browser without the
 * Navigation API is therefore taken to have opened the editor on its own, and the leave goes to the
 * editor's host page instead of past it.
 */
export function cameFromApp(): boolean {
  if (typeof window === "undefined") return false;
  const navigation = (window as { navigation?: { canGoBack?: boolean } }).navigation;
  return navigation?.canGoBack === true;
}

export function useLeaveGuard({
  dirty,
  sentinel,
  onAsk,
  onDrop,
  isLeaving,
  strictEntry = false,
}: {
  /** True while the editor has work that leaving would lose. */
  dirty: boolean;
  /** The `history.state` key that marks the guard's own entry. */
  sentinel: string;
  /** The prompt opens. */
  onAsk: (reason: LeaveReason) => void;
  /** The guard's entry is taken back, because there is nothing left to lose. */
  onDrop?: () => void;
  /** True while a leave is under way: the guard's entry stays then. */
  isLeaving?: () => boolean;
  /**
   * The guard's entry never outlives the editor: a leave that is under way keeps it, so the leave
   * can drop it with `dropSentinel` before it navigates, and an editor that unmounts with it still
   * up (the panel's Save key closes the panel) takes it back. Off, the entry is forgotten when a
   * leave starts and left where it is when the editor goes: the history before #484.
   */
  strictEntry?: boolean;
}): {
  /**
   * Lets the guard's own listener ignore the next history move: call it before a move the
   * editor makes on its own, so the guard does not catch its own leave.
   */
  allowBack: () => void;
  /**
   * Takes the guard's entry off the history. `done` runs once the history has moved; without
   * it the entry is simply taken back.
   */
  dropSentinel: (done?: () => void) => void;
} {
  // The helpers are read through refs: only a change to `dirty` may register or drop the guard,
  // or the history entry would be pushed again on every render.
  const ask = useRef(onAsk);
  const drop = useRef(onDrop);
  const leaving = useRef(isLeaving);
  const strict = useRef(strictEntry);
  const key = useRef(sentinel);
  useEffect(() => {
    ask.current = onAsk;
    drop.current = onDrop;
    leaving.current = isLeaving;
    strict.current = strictEntry;
    key.current = sentinel;
  });

  /** The guard's entry is on the history. */
  const pushed = useRef(false);
  /** The editor is leaving on its own: the guard must not catch that move. */
  const free = useRef(false);

  const allowBack = useCallback(() => {
    free.current = true;
  }, []);

  const dropSentinel = useCallback((done?: () => void) => {
    if (!pushed.current) {
      done?.();
      return;
    }
    pushed.current = false;
    if (!done) {
      window.history.back();
      return;
    }
    const landed = () => {
      window.removeEventListener("popstate", landed);
      done();
    };
    window.addEventListener("popstate", landed);
    window.history.back();
  }, []);

  useEffect(() => {
    if (!dirty) {
      setNavigationGuard(null);
      if (pushed.current) {
        if (leaving.current?.() ?? false) {
          // A leave that is under way navigates itself; taking the entry back first would move
          // the history one extra time.
          if (!strict.current) pushed.current = false;
        } else if (drop.current) {
          drop.current();
          pushed.current = false;
        } else {
          dropSentinel();
        }
      }
      return;
    }
    // Armed again after a leave that ended on this page: the next Back is caught like the first.
    free.current = false;
    setNavigationGuard(() => {
      ask.current?.("navigation");
      return false;
    });
    const onPop = () => {
      if (free.current) return;
      // The Back landed on the entry before the guard's own: put the guard's entry back, so the
      // page stays where it is and the prompt can ask.
      window.history.pushState({ ...(window.history.state ?? {}), [sentinel]: true }, "", window.location.href);
      pushed.current = true;
      ask.current?.("back");
    };
    // An entry kept through a leave that stayed on this page may still be up (a second one would
    // take two Backs), or a Back may have taken it while nothing was guarded: ask the history.
    if (!pushed.current || window.history.state?.[sentinel] !== true) {
      window.history.pushState({ ...(window.history.state ?? {}), [sentinel]: true }, "", window.location.href);
    }
    pushed.current = true;
    window.addEventListener("popstate", onPop);
    return () => {
      window.removeEventListener("popstate", onPop);
      setNavigationGuard(null);
    };
  }, [dirty, sentinel, dropSentinel]);

  // The browser's own navigation: it asks in its words.
  useEffect(() => {
    if (!dirty) return;
    const warn = (event: BeforeUnloadEvent) => {
      event.preventDefault();
      event.returnValue = "";
    };
    window.addEventListener("beforeunload", warn);
    return () => window.removeEventListener("beforeunload", warn);
  }, [dirty]);

  // An editor that goes away without the prompt being answered leaves no held page change. A
  // leave that is under way carries the page change out itself, so it is not dropped here.
  useEffect(
    () => () => {
      setNavigationGuard(null);
      const going = leaving.current?.() ?? false;
      if (!going) cancelNavigation();
      // The editor goes with its entry still up and nobody leaving through it: the entry is taken
      // back, or the history keeps a copy of the page that the first Back lands on. Only while the
      // guard's entry is the one the document is on: a page change that went past the guard (Next
      // has pushed the new page's entry by now) is not undone by a Back.
      if (strict.current && pushed.current && !going) {
        pushed.current = false;
        const state = window.history.state as Record<string, unknown> | null;
        if (state !== null && typeof state === "object" && key.current in state) window.history.back();
      }
    },
    [],
  );

  return { allowBack, dropSentinel };
}
