"use client";

import { useEffect, useRef } from "react";
import { DRAG_THRESHOLD } from "@/lib/pressDrag";
import { boundsOf, placeTooltip } from "@/lib/tooltipPlacement";

/**
 * The app's tooltip for anything that says `data-tip="words"`, in place of the DOM `title` that
 * Windows draws (#882). One bubble and one set of listeners serve the whole app, so a list adds
 * nothing per row and no control is wrapped: no row changes size. The bubble is fixed to the
 * window, so it never makes a pane scroll, and it takes no pointer events, so it swallows no press.
 *
 * - `data-tip-cut` (empty, or a selector inside the element): the words show only while that text
 *   is cut or not drawn. Focus or hover on the control around it finds it too. Inside a button that
 *   has words of its own, those win everywhere on it and the cut text is said above them.
 * - Nothing opens while a button is held, nor after a drop until the pointer is on another control.
 * - A tooltip is not an accessible name or description. Where the words say more than the control's
 *   name, give the element `aria-description` as well.
 *
 * `Tooltip.tsx` is the wrapper for icon keys; this is for everything else.
 */
export function TooltipLayer() {
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const bubble = ref.current!;
    let hovered: Element | null = null;
    let focused: Element | null = null;
    /** Pressed or closed with Escape: stays away until the pointer or the focus moves off. */
    let dismissed: Element | null = null;
    /** The last input was a press: the focus it gives opens nothing. */
    let byPointer = false;
    let open: Element | null = null;
    let pressAt: { x: number; y: number } | null = null;
    /** Where a drag was let go: what lies there is not asked for. */
    let droppedAt: { x: number; y: number } | null = null;
    const near = (a: { x: number; y: number }, e: PointerEvent) =>
      Math.hypot(e.clientX - a.x, e.clientY - a.y) <= DRAG_THRESHOLD;

    const place = () => {
      if (!open) return;
      const found = tipIn(open);
      if (!open.isConnected || !found) return hide();
      // Written only when it changes: the write is itself a change the watcher below hears.
      const words = wordsOf(found);
      if (bubble.textContent !== words) bubble.textContent = words;
      // Text that is not drawn has no box to hang from: the control around it has one.
      const trigger = (drawn(found) ? found : open).getBoundingClientRect();
      const size = bubble.getBoundingClientRect();
      const at = placeTooltip({
        trigger,
        bubble: { width: size.width, height: size.height },
        bounds: boundsOf({ width: document.documentElement.clientWidth, height: document.documentElement.clientHeight }),
        side: "top",
        align: "center",
        gap: 6,
      });
      bubble.style.left = `${at.left}px`;
      bubble.style.top = `${at.top}px`;
    };
    // While it is shown: its words or its element may change, and the page may move under it.
    const watcher = new MutationObserver(place);
    const hide = () => {
      if (!open) return;
      open = null;
      bubble.dataset.shown = "false";
      watcher.disconnect();
      window.removeEventListener("resize", place);
      window.removeEventListener("scroll", place, true);
    };
    const update = () => {
      const next = hovered ?? focused;
      if (next !== dismissed) dismissed = null;
      if (!next || next === dismissed) return hide();
      if (next === open) return;
      hide();
      open = next;
      bubble.dataset.shown = "true";
      watcher.observe(document.body, { subtree: true, childList: true, attributeFilter: ["data-tip"] });
      window.addEventListener("resize", place);
      window.addEventListener("scroll", place, true);
      place();
    };

    const over = (e: PointerEvent) => {
      // A finger has no hover: its press must not leave a bubble behind.
      // A held button is a press or a drag: capture moves the target to other marks (#384).
      if (e.pointerType === "touch" || e.buttons !== 0) return;
      hovered = e.target instanceof Element ? hostOf(e.target) : null;
      if (droppedAt && near(droppedAt, e)) dismissed = hovered;
      else droppedAt = null;
      update();
    };
    const out = (e: PointerEvent) => {
      if (e.relatedTarget) return;
      hovered = null;
      update();
    };
    const focusIn = (e: FocusEvent) => {
      focused = !byPointer && e.target instanceof Element ? hostOf(e.target) : null;
      update();
    };
    const focusOut = () => {
      focused = null;
      update();
    };
    const press = (e: PointerEvent) => {
      pressAt = { x: e.clientX, y: e.clientY };
      droppedAt = null;
      byPointer = true;
      dismissed = hovered;
      focused = null;
      update();
    };
    const release = (e: PointerEvent) => {
      if (pressAt && !near(pressAt, e)) droppedAt = { x: e.clientX, y: e.clientY };
      pressAt = null;
    };
    const key = (e: KeyboardEvent) => {
      byPointer = false;
      // The key goes on to whatever else listens for it.
      if (e.key !== "Escape" || !open) return;
      dismissed = open;
      hide();
    };

    const events = [
      ["pointerover", over],
      ["pointerout", out],
      ["focusin", focusIn],
      ["focusout", focusOut],
      ["pointerdown", press],
      ["pointerup", release],
      ["pointercancel", release],
      ["keydown", key],
    ] as [string, EventListener][];
    for (const [name, on] of events) document.addEventListener(name, on, true);
    return () => {
      for (const [name, on] of events) document.removeEventListener(name, on, true);
      hide();
    };
  }, []);

  return <div ref={ref} className="tip-bubble tip-layer" role="tooltip" data-shown="false" />;
}

/** The element whose words a pointer or the focus on `target` asks for. */
function hostOf(target: Element): Element | null {
  const marked = target.closest("[data-tip]");
  if (marked) {
    const owner = marked.matches("[data-tip-cut]")
      ? marked.parentElement?.closest("button[data-tip]:not([data-tip-cut])")
      : null;
    if (owner) return owner;
    return tipIn(marked) ? marked : null;
  }
  // A tab stop of -1 is where a script puts focus (the page's main region, a dialog): it is not
  // a control, and pointing inside it must not open the tooltip of some cut text it happens to
  // hold (a sheet opening over Scenes opened the Graphics card's bubble by itself).
  const control = target.closest("a, button, [tabindex]:not([tabindex='-1']), [role=option], [role=checkbox]");
  return control && tipIn(control) ? control : null;
}

/** The marked element of a host that has something to say now. */
function tipIn(host: Element): HTMLElement | null {
  if (host.matches("[data-tip]")) return says(host as HTMLElement) ? (host as HTMLElement) : null;
  return [...host.querySelectorAll<HTMLElement>("[data-tip][data-tip-cut]")].find(says) ?? null;
}

/** An element's words, under those of any cut text it holds. */
function wordsOf(el: HTMLElement): string {
  const inside = el.matches("[data-tip-cut]") ? [] : [...el.querySelectorAll<HTMLElement>("[data-tip][data-tip-cut]")];
  return [...inside.filter(says), el].map((n) => n.dataset.tip).join("\n");
}

function says(el: HTMLElement): boolean {
  if (!el.dataset.tip) return false;
  const cut = el.dataset.tipCut;
  if (cut === undefined) return true;
  const text = cut ? el.querySelector(cut) : el;
  return text !== null && isCut(text);
}

function drawn(el: Element): boolean {
  const style = getComputedStyle(el);
  return style.display !== "none" && style.visibility !== "hidden";
}

/** Cut with an ellipsis or a line clamp, or not drawn at all. */
function isCut(el: Element): boolean {
  return !drawn(el) || cutBySize(el);
}

/**
 * The same by size alone: what the rail asks of a value it hides itself (`visibility: hidden`
 * keeps the box, so the answer can turn back).
 */
export function cutBySize(el: Element): boolean {
  if (getComputedStyle(el).display === "none") return true;
  return [el, ...el.querySelectorAll("*")].some((n) => {
    if (n.clientWidth === 0 || getComputedStyle(n).overflow === "visible") return false;
    return n.scrollWidth > n.clientWidth || n.scrollHeight > n.clientHeight + 1;
  });
}

let sizes: ResizeObserver | null = null;
let words: MutationObserver | null = null;
const stop = (el: HTMLElement) => {
  if (says(el)) el.tabIndex = 0;
  else el.removeAttribute("tabindex");
};

/**
 * A ref for cut text that no control holds: it is a Tab stop while it is cut, so the keyboard can
 * read the whole of it. One pair of observers serves every element that asks.
 */
export function cutFocus(el: HTMLElement | null) {
  if (!el || typeof ResizeObserver === "undefined") {
    if (el) stop(el);
    return;
  }
  sizes ??= new ResizeObserver((entries) => entries.forEach((e) => stop(e.target as HTMLElement)));
  words ??= new MutationObserver((records) => {
    for (const r of records) {
      const marked = (r.target instanceof Element ? r.target : r.target.parentElement)?.closest("[data-tip-cut]");
      if (marked) stop(marked as HTMLElement);
    }
  });
  sizes.observe(el);
  words.observe(el, { subtree: true, childList: true, characterData: true, attributeFilter: ["data-tip"] });
  stop(el);
  return () => sizes?.unobserve(el);
}
