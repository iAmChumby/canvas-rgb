"use client";

import { useEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent } from "react";
import { cancelPress, refuseDragStart } from "@/lib/pressDrag";

/**
 * The cap's width in css pixels. The cap is the only thing that travels, and it travels
 * between the two ends of the slot, so the fill always ends under the cap.
 */
const CAP = 14;

/** How many decimals a step needs: 1 -> 0, 0.5 -> 1, 0.1 -> 1. */
function decimalsOf(step: number): number {
  const s = String(step);
  const dot = s.indexOf(".");
  return dot < 0 ? 0 : Math.min(4, s.length - dot - 1);
}

/**
 * A fader: a slot with a cap that travels in it, the part behind the cap filled with the live
 * colour. It is not a native range input - the cap is drawn, so the travel, the fill and the
 * keyboard all follow the editor's own hardware layer.
 *
 * `onChange` runs while dragging; `onCommit` runs on release (and on each key step), so a value
 * that reaches the daemon is committed once.
 * `floor` draws a shaded band from the minimum up to that value.
 *
 * Keyboard: arrows step, PageUp and PageDown step ten times, Home and End go to the ends.
 */
export function Slider({
  value,
  min,
  max,
  step = 1,
  label,
  floor,
  disabled: disabledProp,
  busy = false,
  onChange,
  onCommit,
  onBegin,
  onEnd,
}: {
  value: number;
  min: number;
  max: number;
  step?: number;
  label: string;
  floor?: number;
  disabled?: boolean;
  /**
   * A request sent from this slider is in flight: it ignores presses and keys like a disabled
   * one, but keeps keyboard focus and its look, and says `aria-busy` (the loading kit's rule).
   */
  busy?: boolean;
  onChange: (v: number) => void;
  onCommit?: (v: number) => void;
  /**
   * A gesture began: the `onChange` calls until `onEnd` are one edit. Callers that keep a history
   * bracket a pointer drag or a key step here, so one drag is one undo entry (#491). `canceled`
   * says the drag was interrupted and the value went back: it leaves no entry (#473).
   */
  onBegin?: () => void;
  onEnd?: (canceled?: boolean) => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const disabled = disabledProp || busy;
  const [dragging, setDragging] = useState(false);
  // While dragging, the cap and the fill follow the pointer itself, between steps; `value` (and
  // `onChange`) see only the snapped steps. Null when no drag is on: then `value` places the cap.
  const [dragFrac, setDragFrac] = useState<number | null>(null);
  // The last snapped value sent, so `onChange` runs once per step crossed, not once per move.
  const sent = useRef(value);
  // The one pointer that owns the drag: a second finger can neither move, end nor commit it.
  const owner = useRef<number | null>(null);
  // The value before the drag: a drag that cannot commit puts this back.
  const before = useRef(value);
  // The gesture (#491): the inputs that are down right now ("pointer", "key:ArrowUp", ...). The
  // gesture begins when the first input goes down and ends once, when the last one is up, the focus
  // leaves, or the slider unmounts, so one gesture is one `onBegin` and one `onEnd`, whatever mix of
  // pointer and keys made it. Another key's release, or a pointer drag's end, cannot close it early.
  const inputs = useRef(new Set<string>());
  const endRef = useRef(onEnd);
  useEffect(() => {
    endRef.current = onEnd;
  }, [onEnd]);
  const press = (input: string) => {
    if (inputs.current.has(input)) return;
    const first = inputs.current.size === 0;
    inputs.current.add(input);
    if (first) onBegin?.();
  };
  const release = (input: string, canceled = false) => {
    if (!inputs.current.delete(input)) return;
    if (inputs.current.size === 0) onEnd?.(canceled);
  };
  // A slider that goes away mid-gesture still ends it: the history must not be left inside one.
  useEffect(
    () => () => {
      if (inputs.current.size === 0) return;
      inputs.current.clear();
      endRef.current?.();
    },
    [],
  );
  const span = max - min || 1;
  const decimals = decimalsOf(step);
  const p = dragFrac ?? Math.min(1, Math.max(0, (value - min) / span));
  const f = floor === undefined ? 0 : Math.min(1, Math.max(0, (floor - min) / span));
  const style = { "--p": String(p), "--f": String(f) } as CSSProperties;

  /** A raw number put on the step grid and inside the range. */
  const quantise = (raw: number): number => {
    const stepped = min + Math.round((raw - min) / step) * step;
    return Number(Math.min(max, Math.max(min, stepped)).toFixed(decimals));
  };

  /** Where the pointer is along the travel, 0..1: the cap's centre is what follows the pointer. */
  const fracAt = (clientX: number): number | null => {
    const box = ref.current?.getBoundingClientRect();
    if (!box) return null;
    const travel = Math.max(0, box.width - CAP);
    return travel > 0 ? Math.min(1, Math.max(0, (clientX - box.left - CAP / 2) / travel)) : 0;
  };

  /** The cap follows the pointer; the snapped value goes out only when it changes. */
  const follow = (clientX: number): number => {
    const frac = fracAt(clientX);
    if (frac === null) return value;
    setDragFrac(frac);
    const next = quantise(min + frac * span);
    if (next !== sent.current) {
      sent.current = next;
      onChange(next);
    }
    return next;
  };

  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    // A disabled slider keeps the old press: a click on it must still blur (and so commit) a
    // field focused elsewhere, and that blur rides on the browser's own press behaviour.
    if (disabled) return;
    // A press never starts a native drag or a text selection (#105); the keyboard keeps working
    // after a mouse press, without claiming the keyboard's focus ring.
    cancelPress(e, { focus: true });
    if (owner.current !== null) return;
    owner.current = e.pointerId;
    e.currentTarget.setPointerCapture(e.pointerId);
    setDragging(true);
    sent.current = value;
    before.current = value;
    press("pointer");
    follow(e.clientX);
  };

  const onPointerMove = (e: PointerEvent<HTMLDivElement>) => {
    if (disabled || e.pointerId !== owner.current) return;
    if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
    follow(e.clientX);
  };

  // Release: the cap settles onto the committed step with the eased transition, because the
  // drag's own position is dropped in the same render that turns the transitions back on.
  /** Ends the drag whatever happened meanwhile, so the cap never stays frozen at the pointer. */
  const end = (e: PointerEvent<HTMLDivElement>) => {
    if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
    owner.current = null;
    setDragging(false);
    setDragFrac(null);
  };

  // A slider disabled mid-drag still ends the drag on release, but commits nothing: the value
  // it had before the drag goes back, so no parent is left holding a value it never committed.
  const onPointerUp = (e: PointerEvent<HTMLDivElement>) => {
    if (e.pointerId !== owner.current) return;
    const committed = disabled ? null : follow(e.clientX);
    end(e);
    if (committed !== null) onCommit?.(committed);
    else if (sent.current !== before.current) onChange(before.current);
    release("pointer");
  };

  // An interrupted drag (pointercancel or lost capture) goes back to the value before the
  // drag, commits nothing, and ends the gesture: one way however the browser ends it. A lost
  // capture after a normal release finds no owner and does nothing, so it cannot undo a save.
  const onPointerCancel = (e: PointerEvent<HTMLDivElement>) => {
    if (e.pointerId !== owner.current) return;
    end(e);
    if (sent.current !== before.current) onChange(before.current);
    release("pointer", true);
  };

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (disabled) return;
    let next: number | null = null;
    if (e.key === "ArrowRight" || e.key === "ArrowUp") next = quantise(value + step);
    else if (e.key === "ArrowLeft" || e.key === "ArrowDown") next = quantise(value - step);
    else if (e.key === "PageUp") next = quantise(value + step * 10);
    else if (e.key === "PageDown") next = quantise(value - step * 10);
    else if (e.key === "Home") next = quantise(min);
    else if (e.key === "End") next = quantise(max);
    if (next === null) return;
    e.preventDefault();
    // A held key's repeats ride on the first press's gesture: the key stays down until its own keyup.
    press(`key:${e.key}`);
    onChange(next);
    onCommit?.(next);
  };

  // Only the release of a key this slider acted on closes its part of the gesture (#491).
  const onKeyUp = (e: KeyboardEvent<HTMLDivElement>) => {
    release(`key:${e.key}`);
  };

  // A key held while the focus leaves never sends its keyup here: the focus leaving ends the keys.
  // A pointer drag keeps its capture through a blur and ends on its own pointer events.
  const onBlur = () => {
    const keys = [...inputs.current].filter((input) => input.startsWith("key:"));
    for (const key of keys) inputs.current.delete(key);
    if (keys.length > 0 && inputs.current.size === 0) onEnd?.();
  };

  return (
    <div
      ref={ref}
      className="slider"
      style={style}
      role="slider"
      tabIndex={disabledProp ? -1 : 0}
      aria-label={label}
      aria-orientation="horizontal"
      aria-valuemin={min}
      aria-valuemax={max}
      aria-valuenow={value}
      aria-disabled={disabled ? true : undefined}
      aria-busy={busy || undefined}
      data-dragging={dragging ? "true" : "false"}
      data-disabled={disabledProp ? "true" : undefined}
      draggable={false}
      onDragStart={refuseDragStart}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerCancel={onPointerCancel}
      onLostPointerCapture={onPointerCancel}
      onKeyDown={onKeyDown}
      onKeyUp={onKeyUp}
      onBlur={onBlur}
    >
      <div className="slider-track" />
      {floor !== undefined && <div className="slider-floor" />}
      <div className="slider-fill" />
      <div className="slider-cap" />
    </div>
  );
}
