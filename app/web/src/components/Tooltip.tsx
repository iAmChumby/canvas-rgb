"use client";

import { useEffect, useRef, useState, type ReactNode } from "react";
import { DRAG_THRESHOLD } from "@/lib/pressDrag";
import { boundsOf, placeTooltip, TIP_MARGIN, type TipAlign, type TipRect, type TipSide } from "@/lib/tooltipPlacement";

const SIDES: readonly TipSide[] = ["top", "bottom", "left", "right"];
const ALIGNS: readonly TipAlign[] = ["start", "center", "end"];

/**
 * A clip narrower than a readable line cannot hold a tooltip: the window is used instead, and
 * the bubble is left as it was. (A rail can clip its own links while their bubbles are meant to
 * reach over the page.) A bubble that such a clip still cuts is what `overflow-check.mjs
 * --hover-tips` reports.
 */
const MIN_TEXT_WIDTH = 120;

/** The window, cut down by every ancestor that clips the bubble. */
function boundsAround(bubble: HTMLElement): TipRect {
  const doc = document.documentElement;
  let box = boundsOf({ width: doc.clientWidth, height: doc.clientHeight });
  for (let el = bubble.parentElement; el && el !== document.body; el = el.parentElement) {
    const cs = getComputedStyle(el);
    if (cs.overflowX === "visible" && cs.overflowY === "visible") continue;
    const r = el.getBoundingClientRect();
    if (r.width === 0 || r.height === 0) continue;
    // A scroll container clips at its padding edge: inside its borders and short of its
    // scrollbar, which `clientWidth`/`clientHeight` already leave out.
    const left = r.left + (parseFloat(cs.borderLeftWidth) || 0);
    const top = r.top + (parseFloat(cs.borderTopWidth) || 0);
    const right = Math.min(box.left + box.width, left + el.clientWidth);
    const bottom = Math.min(box.top + box.height, top + el.clientHeight);
    box = { left: Math.max(box.left, left), top: Math.max(box.top, top), width: 0, height: 0 };
    box.width = Math.max(0, right - box.left);
    box.height = Math.max(0, bottom - box.top);
  }
  return box;
}

type Point = { clientX: number; clientY: number };
const travelled = (from: Point, to: Point) =>
  Math.hypot(to.clientX - from.clientX, to.clientY - from.clientY) > DRAG_THRESHOLD;
const controlAt = (target: EventTarget | Element | null) =>
  target instanceof Element ? target.closest("button, a, input, select, textarea, [tabindex]") : null;

/** Ends the last drop's hold, so two drags never leave two sets of listeners. */
let endDrop = () => {};

/**
 * After a drop the page has moved under the pointer: the dragged grip has the focus and another
 * grip may lie where it was let go. Every `holdOnPress` bubble stays away (a mark on the root,
 * read by app.css) until the pointer is on another control, a key moves focus or the item, or a
 * new press.
 */
function holdAfterDrop(drop: Point) {
  endDrop();
  const root = document.documentElement;
  let under = controlAt(document.elementFromPoint?.(drop.clientX, drop.clientY) ?? null);
  const move = (e: PointerEvent) => {
    if (!travelled(drop, e)) under = controlAt(e.target);
    else if (controlAt(e.target) !== under) end();
  };
  const key = (e: KeyboardEvent) => {
    if (e.key === "Tab" || e.key === "F6" || e.key.startsWith("Arrow")) end();
  };
  const end = () => {
    root.removeAttribute("data-tip-drop");
    window.removeEventListener("pointermove", move, true);
    window.removeEventListener("pointerdown", end, true);
    window.removeEventListener("keydown", key, true);
  };
  root.setAttribute("data-tip-drop", "");
  window.addEventListener("pointermove", move, true);
  window.addEventListener("pointerdown", end, true);
  window.addEventListener("keydown", key, true);
  endDrop = end;
}

/**
 * A hover and focus label for an icon control. The bubble's CSS says where it would like to sit;
 * while it is shown it is measured and moved to stay inside the window (#271), and it wraps
 * when the window has no room for one line of it. Reduced motion needs nothing here: the move
 * has no transition, and the stylesheet's reduced-motion block already drops the fade.
 *
 * The bubble is held back while its control is pressed, but only for a control that asks for it
 * (`holdOnPress`): a drag lifts a row over the rows under it (#384), and a bubble over the drag
 * covers what the owner is looking at. It comes back when the pointer has really left the
 * control: the row a drag moved may come to rest under the pointer, and that is not the pointer
 * leaving. A drop (a press that travelled) holds every such bubble, see `holdAfterDrop`; the
 * dragged control's own comes back when the pointer is on it again or a key moves. Every other bubble behaves as it did before: a press on a normal control does not
 * take its bubble away.
 */
export function Tooltip({
  label,
  children,
  className,
  holdOnPress = false,
}: {
  label: string;
  children: ReactNode;
  className?: string;
  /** The bubble is held back while the control is pressed: for a handle a drag lifts over the page. */
  holdOnPress?: boolean;
}) {
  const tip = useRef<HTMLSpanElement>(null);
  const bubble = useRef<HTMLSpanElement>(null);
  /** The bubble is held back: the control is pressed. */
  const [hold, setHold] = useState(false);

  useEffect(() => {
    const host = tip.current;
    const bub = bubble.current;
    if (!host || !bub) return;

    let over = false;
    let focused = false;
    let bound = false;
    /** The pointer is down on the control. */
    let pressed = false;
    /** Where this control was pressed. */
    let from: Point = { clientX: 0, clientY: 0 };
    /** This control was dragged and let go: leaving it is not enough to bring its bubble back. */
    let dropped = false;
    /** The bubble is held back. */
    let held = false;
    /** The window's pointer move is watched only while the bubble is held back. */
    let watching = false;

    const place = () => {
      const trigger = host.getBoundingClientRect();
      if (trigger.width === 0 || trigger.height === 0) return;
      const cs = getComputedStyle(bub);
      const wantedSide = cs.getPropertyValue("--tip-side").trim() as TipSide;
      const wantedAlign = cs.getPropertyValue("--tip-align").trim() as TipAlign;
      const gap = Number.parseFloat(cs.getPropertyValue("--tip-gap")) || 6;

      // A bubble wider than the room it has wraps instead of running off the window.
      bub.style.maxWidth = "";
      bub.style.whiteSpace = "";
      // A fixed bubble (the rail's, #467) is outside every ancestor's scroll box, so the window
      // is its bounds and it is placed in window coordinates. An absolute bubble is still placed
      // inside its trigger, which may sit in a scroll container that clips it sooner.
      const fixed = cs.position === "fixed";
      let bounds = fixed
        ? boundsOf({ width: document.documentElement.clientWidth, height: document.documentElement.clientHeight })
        : boundsAround(bub);
      let room = bounds.width - 2 * TIP_MARGIN;
      if (room < MIN_TEXT_WIDTH) {
        bounds = boundsOf({ width: document.documentElement.clientWidth, height: document.documentElement.clientHeight });
        room = bounds.width - 2 * TIP_MARGIN;
      }
      let size = { width: bub.getBoundingClientRect().width, height: bub.getBoundingClientRect().height };
      if (size.width === 0 || size.height === 0) return;
      if (size.width > room) {
        bub.style.whiteSpace = "normal";
        bub.style.maxWidth = `${room}px`;
        const wrapped = bub.getBoundingClientRect();
        size = { width: wrapped.width, height: wrapped.height };
      }

      const at = placeTooltip({
        trigger: { left: trigger.left, top: trigger.top, width: trigger.width, height: trigger.height },
        bubble: size,
        bounds,
        side: SIDES.includes(wantedSide) ? wantedSide : "top",
        align: ALIGNS.includes(wantedAlign) ? wantedAlign : "center",
        gap,
      });
      // An absolute bubble is positioned inside its `.tip`, which is the trigger; a fixed one
      // is positioned in the window, because its offsets are window coordinates (#467).
      bub.style.left = `${fixed ? at.left : at.left - trigger.left}px`;
      bub.style.top = `${fixed ? at.top : at.top - trigger.top}px`;
      bub.style.right = "auto";
      bub.style.bottom = "auto";
      bub.style.transform = "none";
    };

    // A scroll, a resize or the trigger changing size moves it again, once per frame however many
    // events arrive. The first placement on show runs at once, so no frame shows the old spot.
    let frame = 0;
    const schedule = () => {
      if (frame) return;
      frame = requestAnimationFrame(() => {
        frame = 0;
        place();
      });
    };
    const resized = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(schedule);
    const unbind = () => {
      if (!bound) return;
      window.removeEventListener("resize", schedule);
      window.removeEventListener("scroll", schedule, true);
      resized?.disconnect();
      if (frame) cancelAnimationFrame(frame);
      frame = 0;
      bound = false;
    };

    // The bubble shows on hover or on focus within, the same two states its CSS uses.
    const update = () => {
      if (!over && !focused) {
        unbind();
        return;
      }
      if (!bound) {
        window.addEventListener("resize", schedule);
        window.addEventListener("scroll", schedule, true);
        resized?.observe(host);
        bound = true;
      }
      place();
    };
    const enter = () => {
      over = true;
      update();
    };
    const leave = () => {
      over = false;
      update();
    };
    const focusIn = () => {
      focused = true;
      update();
    };
    const focusOut = (e: FocusEvent) => {
      if (e.relatedTarget instanceof Node && host.contains(e.relatedTarget)) return;
      focused = false;
      update();
    };

    /** The bubble comes back: the pointer has left the control for good. */
    const release = () => {
      if (!held) return;
      held = false;
      dropped = false;
      setHold(false);
      watch(false);
    };

    /**
     * The pointer has really left the control: it is outside the control's own box, and the
     * button is not down. The box is measured now, because a row a drag moved may have come to
     * rest under the pointer.
     */
    const move = (e: PointerEvent) => {
      if (pressed) return;
      const r = host.getBoundingClientRect();
      const outside =
        e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
      // A dragged control keeps the focus: leaving it would show that focus's bubble, so it
      // waits until the pointer is on it again, after the drop's own hold has ended.
      if (dropped ? !outside && !document.documentElement.hasAttribute("data-tip-drop") : outside) release();
    };

    /** The window's pointer move is watched only while the bubble is held back. */
    const watch = (on: boolean) => {
      if (on === watching) return;
      watching = on;
      if (on) window.addEventListener("pointermove", move);
      else window.removeEventListener("pointermove", move);
    };

    // The control is pressed: the bubble goes, and it waits for the pointer to leave the control
    // for good. A bubble over a drag covers the rows under it (#384). Only a control that asks
    // for it holds its bubble back.
    const press = (e: PointerEvent) => {
      pressed = true;
      if (!holdOnPress) return;
      from = e;
      dropped = false;
      held = true;
      setHold(true);
      watch(true);
    };
    const up = (e: PointerEvent) => {
      if (pressed && holdOnPress && e.type === "pointerup" && travelled(from, e)) {
        dropped = true;
        holdAfterDrop(e);
      }
      pressed = false;
    };
    // A key that moves the focus or the item brings a dragged control's bubble back.
    const moved = (e: KeyboardEvent) => {
      if (dropped && (e.key === "Tab" || e.key === "F6" || e.key.startsWith("Arrow"))) release();
    };

    host.addEventListener("pointerenter", enter);
    host.addEventListener("pointerleave", leave);
    host.addEventListener("focusin", focusIn);
    host.addEventListener("focusout", focusOut);
    host.addEventListener("pointerdown", press);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", up);
    if (holdOnPress) window.addEventListener("keydown", moved, true);
    // A control that already holds the focus when this binds (a sheet's Close key, focused as
    // it opens) never fires focusin here, so place its bubble now instead of at the CSS default.
    if (host.contains(document.activeElement)) {
      focused = true;
      update();
    }
    return () => {
      host.removeEventListener("pointerenter", enter);
      host.removeEventListener("pointerleave", leave);
      host.removeEventListener("focusin", focusIn);
      host.removeEventListener("focusout", focusOut);
      host.removeEventListener("pointerdown", press);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", up);
      window.removeEventListener("keydown", moved, true);
      watch(false);
      unbind();
    };
  }, [holdOnPress]);

  return (
    <span ref={tip} className={className ? `tip ${className}` : "tip"} data-hold={hold ? "true" : undefined} data-holds={holdOnPress ? "" : undefined}>
      {children}
      <span ref={bubble} className="tip-bubble" role="tooltip">
        {label}
      </span>
    </span>
  );
}
