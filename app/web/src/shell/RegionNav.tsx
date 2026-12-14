"use client";

// F6 / Shift+F6 region cycling and the first-stop skip link (#723, AK-32).
//
// The rail, the page's own panes and the inspector are regions, in the order the page
// shows them. F6 moves the keyboard to the next one, Shift+F6 to the one before, and
// both wrap. A page names its panes with `data-f6-region`; a page with none is the
// workspace itself, so every screen has at least the rail and its work. One mount in
// the shell serves every page.

import { useEffect } from "react";
import s from "./RegionNav.module.css";

/** The attribute a page puts on each pane F6 stops at. */
export const REGION = "[data-f6-region]";

/** The workspace's id: what the skip link reaches. */
export const WORKSPACE_ID = "workspace";

/** On screen, and not behind an inert layer (the pushed sheet's gallery). */
function usable(el: HTMLElement): boolean {
  if (el.closest("[inert]") || el.hidden) return false;
  const style = getComputedStyle(el);
  return style.display !== "none" && style.visibility !== "hidden";
}

/** The regions of the page, in document order: the rail first, then the page's panes. */
export function regionsOnPage(root: ParentNode = document): HTMLElement[] {
  const rail = root.querySelector<HTMLElement>("nav.rail");
  const panes = Array.from(root.querySelectorAll<HTMLElement>(REGION));
  const regions = [...(rail ? [rail] : []), ...panes].filter(usable);
  if (panes.length === 0) {
    const workspace = root.querySelector<HTMLElement>(`#${WORKSPACE_ID}`);
    if (workspace && usable(workspace)) regions.push(workspace);
  }
  return regions;
}

/** Puts the keyboard on a region: the pane itself, so its name is said, then Tab goes in. */
export function focusRegion(region: HTMLElement): void {
  if (!region.hasAttribute("tabindex")) region.tabIndex = -1;
  region.focus();
}

/** F6 moves to the next region, Shift+F6 to the previous one, wrapping at both ends. */
export function useRegionCycle(): void {
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "F6" || event.altKey || event.ctrlKey || event.metaKey) return;
      // A modal dialog owns the keyboard while it is open (#722): F6 does not travel behind it,
      // wherever the focus happens to be, so any open aria-modal stops the cycle.
      if (document.querySelector('[aria-modal="true"]') !== null) return;
      const regions = regionsOnPage();
      if (regions.length === 0) return;
      event.preventDefault();
      const at = regions.findIndex((region) => region.contains(document.activeElement));
      const step = event.shiftKey ? -1 : 1;
      const next =
        at === -1
          ? event.shiftKey
            ? regions.length - 1
            : 0
          : (at + step + regions.length) % regions.length;
      focusRegion(regions[next]!);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
}

/** The first focusable thing on every page: past the rail, to the page's own work. */
export function SkipLink() {
  return (
    <a
      className={s.skip}
      href={`#${WORKSPACE_ID}`}
      onClick={(event) => {
        // The workspace is focusable but not a Tab stop: move the keyboard there now, and keep
        // the address clean rather than adding a fragment to the route.
        event.preventDefault();
        document.getElementById(WORKSPACE_ID)?.focus();
      }}
    >
      Skip to workspace
    </a>
  );
}

/** The skip link and the F6 listener. The shell mounts this once, before the rail. */
export function RegionNav() {
  useRegionCycle();
  return <SkipLink />;
}
