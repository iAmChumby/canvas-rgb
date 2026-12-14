"use client";

import { useEffect, type RefObject } from "react";

/**
 * Alt+letter runs a control inside one surface (#723, AK-25). The browser does the same for an
 * `accessKey` of its own, but its own menus may take the chord first (Alt+F, Alt+D), and a test
 * cannot press a browser's key. This answers the chord for the surface's own controls, so the
 * desktop app, the browser demo and the tests behave the same, and two surfaces may share a
 * letter: only the open surface's root is searched.
 */
export function useAccessKeys(rootRef: RefObject<HTMLElement | null>): void {
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (!event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
      if (event.key.length !== 1) return;
      const root = rootRef.current;
      if (!root) return;
      const letter = event.key.toLowerCase();
      const target = Array.from(root.querySelectorAll<HTMLElement>("[accesskey]")).find(
        (el) =>
          el.getAttribute("accesskey")?.toLowerCase() === letter &&
          !(el as HTMLButtonElement).disabled,
      );
      if (!target) return;
      event.preventDefault();
      target.click();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [rootRef]);
}
