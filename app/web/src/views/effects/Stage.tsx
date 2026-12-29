"use client";

// The builder's stage (#257 phase 1): the live picture with every visible layer's frame drawn on
// it. The picked layer's frame is the solid one with handles; every other frame is a faint
// outline, and a press on one picks its layer — the smallest area under the pointer wins, and a
// whole-canvas layer comes last (stackDraft.ts `layerAtPoint`). Tab and Shift+Tab walk the layers
// top first, Escape clears the pick, Ctrl+Delete removes the picked layer and Ctrl+D copies it.
//
// Only a rectangle is dragged or resized here (#104). A whole-canvas, device or zone area follows
// the layout, so turning one into a rectangle is the "Make rectangle" key's job, by name.
// Frames are drawn as DOM over a canvas that the 15 fps feed paints straight into, so a frame
// never re-renders the picture.

import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { Pause, Play } from "@phosphor-icons/react";
import { cancelPress, refuseDragStart } from "@/lib/pressDrag";
import { EDGE_HANDLE_MIN_PX, hitTest, type HandleDef, type HitPart, type PartRef, type PointerKind } from "@/lib/hitTest";
import type { DropTarget } from "@/lib/dropTargets";
import { Chip } from "@/components/Chip";
import { IconButton } from "@/components/Button";
import { Toggle } from "@/components/Toggle";
import { useCanvasWait } from "@/components/Skeleton";
import { useMotionOff } from "@/components/Motion";
import { FrameHandles } from "@/views/effects/Handles";
import { onStackFrame, setStackPreviewStack, startStackPreview, stopStackPreview } from "@/lib/stackPreview";
import type { Frame } from "@/lib/preview";
import { areaBox, type CanvasLight, type GroupCanvas } from "@/lib/groupCanvas";
import type { DeviceInfo } from "@/proto/DeviceInfo";
import type { LayerArea } from "@/proto/LayerArea";
import type { PropertySchema } from "@/proto/PropertySchema";
import type { PropValue } from "@/proto/PropValue";
import type { Stack } from "@/proto/Stack";
import type { StackLayer } from "@/proto/StackLayer";
import {
  areaAsRect,
  areaName,
  CANVAS_H,
  CANVAS_W,
  cycleLayer,
  layerAtPoint,
  moveBounds,
  partLabelPlan,
  pointerToStage,
  resizeBounds,
  stageFrames,
  type Bounds,
} from "@/views/effects/stackDraft";

const ledKey = (light: CanvasLight) => `${light.device_id}:${light.zone_index}:${light.id}`;

/** The one part the hit-test sees: the picked layer's rectangle. */
const AREA_REF: PartRef = { kind: "zone", index: 0 };
/** An arrow key nudges the area this many canvas units; with Shift, the big step. */
const NUDGE = 1;
const NUDGE_BIG = 10;
/** The picked layer's label sits above its frame, or below it when the frame is this close (canvas
 *  units) to the top; a frame that also reaches the bottom keeps it inside, at its top-left. */
const LABEL_ROOM_Y = 30;
type LabelBox = { x: number; y: number; width: number; height: number };
const labelInside = (b: LabelBox) => b.y < LABEL_ROOM_Y && b.y + b.height > CANVAS_H - LABEL_ROOM_Y;
/** Anchored to the frame's right edge when the frame ends past 60 % of the picture. */
const labelEnd = (b: LabelBox) => b.x + b.width > CANVAS_W * 0.6;
/** The label's widest, in px: the room left on the picture from its anchor, so it never clips. */
function labelRoom(b: LabelBox, stageW: number): number {
  if (stageW <= 0) return 260; // not measured yet: the cap alone
  const unit = stageW / CANVAS_W;
  const room = labelEnd(b) ? (b.x + b.width) * unit : (CANVAS_W - b.x) * unit;
  // A whole-canvas frame's label sits at the stage's top-left, under the Make rectangle key:
  // it stops before the key instead of running beneath it (a 390 stage is 340 px wide).
  const cap = labelInside(b) ? Math.max(80, stageW - 150) : 260;
  return Math.max(48, Math.min(cap, Math.floor(room - 4)));
}

/** A finger's reach from a handle's centre: half the 44px hit box (the knob stays 12px). */
const TOUCH_REACH_PX = 22;
/** The pill that names a drop target is about this tall, with its gap: it needs this much room. */
const PILL_ROOM_PX = 30;
/** The "Whole canvas" strip's height (app.css .rd-drop-strip): a label under it would be covered. */
const STRIP_PX = 24;

const HANDLE_CURSOR: Record<HandleDef["id"], string> = {
  nw: "nwse-resize",
  se: "nwse-resize",
  ne: "nesw-resize",
  sw: "nesw-resize",
  n: "ns-resize",
  s: "ns-resize",
  e: "ew-resize",
  w: "ew-resize",
};

type Drag =
  | { mode: "move"; id: number; from: { x: number; y: number }; start: Bounds; run: string }
  | { mode: "resize"; id: number; from: { x: number; y: number }; start: Bounds; handle: HandleDef; run: string };

/**
 * The stage's own keys, in its panel head (#257): the preview's pause, the Parts switch that
 * draws the desk's outlines under the frames, and the picture's own size and rate.
 */
export function StageTools({
  parts,
  onParts,
  paused,
  onPause,
}: {
  parts: boolean;
  onParts: (next: boolean) => void;
  /** The preview is stopped by hand: the key plays it again. */
  paused?: boolean;
  onPause?: () => void;
}) {
  return (
    <span className="rd-stage-meta">
      <span className="rd-stage-tools">
        {onPause && (
          <IconButton
            label={paused ? "Play preview" : "Pause preview"}
            size="sm"
            icon={paused ? <Play size={16} /> : <Pause size={16} />}
            onClick={onPause}
          />
        )}
      </span>
      <span className="rd-stage-parts">
        <span className="mute">LEDs</span>
        <Toggle label="Show each light's LEDs" checked={parts} onChange={onParts} />
      </span>
      <span className="fig mute">320 × 200 · 15 fps</span>
    </span>
  );
}

export function Stage({
  stack,
  canvas,
  devices,
  picked,
  parts,
  onSelect,
  onAreaChange,
  onAreaChangeEnd,
  onAreaCancel,
  schema,
  onPropChange,
  onPropChangeEnd,
  onHandleDragStart,
  onHandleCancel,
  onDragActive,
  onDelete,
  onDuplicate,
  onMakeRect,
  drop,
  dragging: libraryDrag,
  feedFailed = false,
  paused = false,
  repaintTick,
}: {
  stack: Stack;
  canvas: GroupCanvas | null;
  devices: DeviceInfo[] | null;
  picked: StackLayer | null;
  /** Show each light's slot and its LEDs under the frames (the LEDs switch). */
  parts: boolean;
  onSelect: (id: string | null) => void;
  /**
   * The picked layer's rectangle, dragged or nudged; `run` names the gesture for undo, and
   * `hold` says it lasts until `onAreaChangeEnd` however long it pauses.
   */
  onAreaChange?: (area: LayerArea, run: string, hold: boolean) => void;
  /** The gesture is over: the next change is a new undo step. */
  onAreaChangeEnd?: () => void;
  /** Escape during a stage drag: the draft goes back to how it was before the drag began. */
  onAreaCancel?: () => void;
  /** The picked effect's schema: its direction and speed handles are read from it. */
  schema?: PropertySchema | null;
  /** A prop changed by a handle: one gesture is one undo step (`run`). */
  onPropChange?: (layerId: string, key: string, value: PropValue, run: string, hold: boolean) => void;
  /** The handle's gesture is over: the next change is a new undo step. */
  onPropChangeEnd?: () => void;
  /** A handle drag/scrub began, before its first change: the caller snapshots for a possible cancel (#916). */
  onHandleDragStart?: () => void;
  /** A handle drag was abandoned (Escape, or the browser took the pointer): the caller restores its snapshot. */
  onHandleCancel?: () => void;
  /** A pointer drag or resize began (true) or ended (false): undo and redo wait for it. */
  onDragActive?: (active: boolean) => void;
  onDelete?: (id: string) => void;
  onDuplicate?: (id: string) => void;
  onMakeRect?: (id: string) => void;
  /** A library drag in progress (#257 phase 2): its target on the stage, and the words for it. */
  drop?: { target: DropTarget | null; words: string | null } | null;
  /** Some drag runs, whether or not it is over the picture (a mask over a row): the stage's own
   *  floating keys stand aside. */
  dragging?: boolean;
  /** The preview feed was refused (another window shows a stack preview): the canvas's wait ends
   *  as failed, so it is no longer busy and the stage's own note says why. */
  feedFailed?: boolean;
  /** The picture is stopped by hand: no new frames paint until it plays again. */
  paused?: boolean;
  /**
   * How many preview answers the builder has applied. When given, a stopped picture earns its
   * one repaint from this changing, not from the stack changing: the feed streams the old
   * picture through the preview's debounce, and a repaint spent on those frames leaves the
   * rendered one dropped (A-115). Without it, a stack change arms the repaint as before.
   */
  repaintTick?: number;
}) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const ledsRef = useRef<HTMLCanvasElement>(null);
  const stageRef = useRef<HTMLDivElement>(null);
  const drag = useRef<Drag | null>(null);
  /** One number per gesture, so a drag's changes all name the same undo run. */
  const runs = useRef(0);
  /** The arrow key being held down on the frame: its auto-repeats are one undo step. */
  const nudge = useRef<{ key: string; layer: string; run: string } | null>(null);
  /** A drag or resize is in progress: the desk's outlines show even with Parts off. */
  const [dragging, setDragging] = useState(false);
  /** The picture's width in css pixels (0 until measured): the labels and edge marks fit to it. */
  const [stageW, setStageW] = useState(0);
  /** The first frame from the stack preview feed: the canvas's wait is over once one lands. */
  const [framed, setFramed] = useState(false);
  // AK-53: the OS reduced-motion setting stops the loop. One frame of each stack state still
  // paints, so the picture is crisp and current, and it moves again on the next change.
  const motionOff = useMotionOff();
  const still = useRef(paused);
  const motionOffRef = useRef(motionOff);
  const repaintOnce = useRef(true);
  useEffect(() => {
    still.current = paused;
    motionOffRef.current = motionOff;
  }, [paused, motionOff]);
  // A change to the stack earns one repaint from the feed. With a repaint signal the preview's
  // own answer earns it instead (A-115): arming on the stack change lets the old frames still
  // streaming through the debounce spend it. A canvas change is different: the feed draws for
  // the new group/lights at once and no preview PUT follows it, so it always arms (and keeping
  // it behind the signal left a paused picture on the old canvas indefinitely).
  useEffect(() => {
    if (repaintTick === undefined) repaintOnce.current = true;
  }, [stack, repaintTick]);
  useEffect(() => {
    repaintOnce.current = true;
  }, [canvas]);
  useEffect(() => {
    repaintOnce.current = true;
  }, [repaintTick]);
  const empty = stack.layers.length === 0;
  // The wait before the first frame: the canvas stays dark, but it says it is waiting and, after
  // the delay, wears the skeleton tone like every other canvas in the editor.
  // No canvas while the stack is empty, so no wait runs: the delay starts when the first layer mounts it.
  const wait = useCanvasWait(framed || empty, feedFailed);
  // An emptied stack unmounts the canvas; the next one waits for its own first frame again. Set
  // during render when `empty` changes (React's pattern for state that follows a prop), not in an
  // effect, so no frame paints the stale state.
  const [wasEmpty, setWasEmpty] = useState(empty);
  if (wasEmpty !== empty) {
    setWasEmpty(empty);
    if (empty) setFramed(false);
  }

  useEffect(() => {
    const el = stageRef.current;
    if (!el) return;
    const read = () => setStageW(el.getBoundingClientRect().width);
    read();
    if (typeof ResizeObserver === "undefined") return;
    const observer = new ResizeObserver(read);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  useEffect(() => {
    startStackPreview();
    return () => stopStackPreview();
  }, []);

  useEffect(() => {
    setStackPreviewStack(empty ? null : stack, canvas);
  }, [stack, canvas, empty]);

  useEffect(
    () =>
      onStackFrame((frame: Frame) => {
        // The first frame is in: the wait is over, whatever the paint below does with it.
        setFramed(true);
        // A stopped picture (the Pause key) or reduced motion paints one frame per stack state
        // and holds it; a running one paints every frame (AK-53, AK-56).
        if (still.current || motionOffRef.current) {
          if (!repaintOnce.current) return;
          repaintOnce.current = false;
        }
        const canvas = canvasRef.current;
        if (!canvas) return;
        const ctx = canvas.getContext("2d");
        if (!ctx) return;
        if (canvas.width !== frame.width) canvas.width = frame.width;
        if (canvas.height !== frame.height) canvas.height = frame.height;
        // The feed is RGB; a canvas image is RGBA.
        const image = ctx.createImageData(frame.width, frame.height);
        const out = image.data;
        for (let i = 0, o = 0; i < frame.rgb.length; i += 3, o += 4) {
          out[o] = frame.rgb[i] ?? 0;
          out[o + 1] = frame.rgb[i + 1] ?? 0;
          out[o + 2] = frame.rgb[i + 2] ?? 0;
          out[o + 3] = 255;
        }
        ctx.putImageData(image, 0, 0);
      }),
    [],
  );

  const frames = useMemo(() => stageFrames(stack.layers, canvas), [stack.layers, canvas]);
  const groupLights = useMemo(() => canvas?.lights ?? [], [canvas]);
  // The LED points, painted on one canvas: a light can have thousands, and one element each would
  // make the stage heavy. The slot outlines stay DOM so their labels can be placed.
  useEffect(() => {
    const el = ledsRef.current;
    if (!el) return;
    const ctx = el.getContext("2d");
    if (!ctx) return;
    ctx.clearRect(0, 0, CANVAS_W, CANVAS_H);
    if (!(parts || dragging)) return;
    const ink = typeof window === "undefined"
      ? "#ffffff"
      : getComputedStyle(document.documentElement).getPropertyValue("--ink").trim() || "#ffffff";
    ctx.fillStyle = ink;
    ctx.globalAlpha = 0.5;
    for (const light of groupLights) {
      for (const led of light.leds) ctx.fillRect(led.x - 0.9, led.y - 0.9, 1.8, 1.8);
    }
    ctx.globalAlpha = 1;
  }, [groupLights, parts, dragging]);
  // Which outlines carry their name: none that would not fit or would land on another name.
  // Until the picture is measured every name shows.
  const labelPlan = useMemo(
    () =>
      stageW > 0
        ? partLabelPlan(
            groupLights.map((light) => ({
              key: ledKey(light),
              label: light.label,
              x: light.box.x,
              y: light.box.y,
              width: light.box.width,
              height: light.box.height,
            })),
            stageW / CANVAS_W,
          )
        : null,
    [groupLights, stageW],
  );
  const pxPerUnit = stageW > 0 ? stageW / CANVAS_W : 0;
  /** The box a device or a zone drop would take: every light of it in this group. */
  const dropBox = useMemo(() => {
    const target = drop?.target ?? null;
    if (!target || (target.kind !== "device" && target.kind !== "zone")) return null;
    const box = areaBox(canvas, target);
    if (!box) return null;
    return { x0: box.x, y0: box.y, x1: box.x + box.width, y1: box.y + box.height };
  }, [drop, canvas]);
  /**
   * Where the target's name sits: beside the box, inside the picture, over no control. Below it
   * when there is room, above it otherwise, inside its top edge when there is neither; across, it
   * is centred on the box and slid along its own width so it never leaves the picture.
   */
  const pillStyle = (() => {
    if (!dropBox) return undefined;
    const cx = ((dropBox.x0 + dropBox.x1) / 2 / CANVAS_W) * 100;
    const stageH = stageW > 0 ? (stageW * CANVAS_H) / CANVAS_W : 0;
    const roomBelow = stageH === 0 || stageH - dropBox.y1 * pxPerUnit >= PILL_ROOM_PX;
    const roomAbove = stageH > 0 && dropBox.y0 * pxPerUnit >= PILL_ROOM_PX + STRIP_PX;
    const base = { left: `${cx}%`, transform: `translateX(-${cx}%)` };
    if (roomBelow) return { ...base, top: `calc(${(dropBox.y1 / CANVAS_H) * 100}% + 6px)` };
    if (roomAbove) return { ...base, bottom: `calc(${100 - (dropBox.y0 / CANVAS_H) * 100}% + 6px)` };
    // No room either side (the box fills the picture): inside its top edge, but under the
    // Whole canvas strip rather than covered by it (A-104).
    return { ...base, top: `max(calc(${(dropBox.y0 / CANVAS_H) * 100}% + 6px), ${STRIP_PX + 6}px)` };
  })();

  /** Whether a side of `units` long has room for its bar (unmeasured: yes). */
  const markN = (units: number) => (pxPerUnit === 0 || units * pxPerUnit >= EDGE_HANDLE_MIN_PX ? "on" : "off");
  // Only a rectangle is dragged here. A whole-canvas, device or zone area follows the layout;
  // turning it into a rectangle is a choice the "Make rectangle" key asks for by name, so a
  // stray drag never does it.
  const editable = !!onAreaChange && picked?.area.kind === "rect";
  /** The rectangle the picked area covers, when the chip may offer to make it one. */
  const asRect = picked ? areaAsRect(picked.area, canvas) : null;

  /** Where a press lands on the picked rectangle, by the Layout page's own hit-test. */
  const hitAt = (e: PointerEvent<HTMLDivElement>, area: Bounds) => {
    const box = stageRef.current?.getBoundingClientRect();
    if (!box) return null;
    const point = pointerToStage(e.clientX, e.clientY, box);
    const part: HitPart = { ref: AREA_REF, ...area, rotation_deg: 0, isCase: false, locked: false };
    const pointer = (e.pointerType || "mouse") as PointerKind;
    const target = hitTest({
      point,
      parts: [part],
      selection: [AREA_REF],
      k: box.width / CANVAS_W,
      pointer,
      ...(pointer === "touch" ? { reachPx: TOUCH_REACH_PX } : {}),
    });
    return { box, point, target };
  };

  const emit = (area: Bounds, run: string, hold: boolean) => onAreaChange?.({ kind: "rect", ...area }, run, hold);

  // A stage that goes away mid-drag (a reload, a remount) still frees undo and redo.
  useEffect(
    () => () => {
      if (drag.current) onDragActive?.(false);
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [],
  );

  /** The drag is over, however it ended: the run closes and undo and redo are free again. */
  const finishDrag = () => {
    drag.current = null;
    setDragging(false);
    onDragActive?.(false);
    onAreaChangeEnd?.();
  };

  const onDown = (e: PointerEvent<HTMLDivElement>) => {
    if (!editable || !picked || picked.area.kind !== "rect" || e.button > 0) return;
    const start = { x: picked.area.x, y: picked.area.y, width: picked.area.width, height: picked.area.height };
    const hit = hitAt(e, start);
    if (!hit) return;
    const { target, point } = hit;
    const run = `area:${picked.id}:${++runs.current}`;
    let next: Drag | null = null;
    if (target.kind === "handle" && target.handle !== "rotate") {
      next = { mode: "resize", id: e.pointerId, from: point, start, handle: target.handle, run };
    } else if (target.kind === "part") {
      next = { mode: "move", id: e.pointerId, from: point, start, run };
    }
    if (!next) return;
    // The press is ours, and not a second pick made by the stage underneath: no native drag, text
    // selection or focus theft (lib/pressDrag.ts).
    e.stopPropagation();
    cancelPress(e, { focus: true });
    try {
      e.currentTarget.setPointerCapture(e.pointerId);
    } catch {
      // A pointer that is already gone has nothing to capture.
    }
    drag.current = next;
    setDragging(true);
    onDragActive?.(true);
  };

  const onMove = (e: PointerEvent<HTMLDivElement>) => {
    if (!editable || !picked || picked.area.kind !== "rect") return;
    const d = drag.current;
    if (!d) {
      const hit = hitAt(e, picked.area);
      const t = hit?.target;
      e.currentTarget.style.cursor =
        t?.kind === "handle" && t.handle !== "rotate"
          ? HANDLE_CURSOR[t.handle.id]
          : t?.kind === "part"
            ? "move"
            : "";
      return;
    }
    if (d.id !== e.pointerId) return;
    // A mouse that moves with no button down means the release was missed: the drag is over.
    if (e.pointerType === "mouse" && e.buttons === 0) {
      finishDrag();
      return;
    }
    const box = stageRef.current?.getBoundingClientRect();
    if (!box) return;
    const p = pointerToStage(e.clientX, e.clientY, box);
    const dx = p.x - d.from.x;
    const dy = p.y - d.from.y;
    emit(
      d.mode === "move"
        ? moveBounds(d.start, dx, dy)
        : resizeBounds(d.start, d.handle.sx, d.handle.sy, dx, dy, e.shiftKey),
      d.run,
      true,
    );
  };

  const onUp = (e: PointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    if (!d || d.id !== e.pointerId) return;
    // A cancelled press (a call, a system gesture) puts the area back where it started.
    if (e.type === "pointercancel") emit(d.start, d.run, true);
    finishDrag();
  };

  // Capture lost without a pointerup (the window lost focus, the element went away): the
  // area goes back where it started, as on pointercancel. A lost capture after a normal
  // release finds no drag and does nothing, so it cannot undo a saved move.
  const onLost = (e: PointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    if (!d || d.id !== e.pointerId) return;
    emit(d.start, d.run, true);
    finishDrag();
  };

  // DM14: Escape abandons a drag or resize in progress. The draft goes back to how it was before
  // the gesture, no step is left behind (the caller restores its own history snapshot), and the
  // key does not also clear the pick.
  const dragEnders = useRef({ onAreaCancel, onAreaChangeEnd, onDragActive });
  dragEnders.current = { onAreaCancel, onAreaChangeEnd, onDragActive };
  useEffect(() => {
    if (!dragging) return;
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.key !== "Escape" || !drag.current) return;
      event.preventDefault();
      event.stopPropagation();
      dragEnders.current.onAreaCancel?.();
      drag.current = null;
      setDragging(false);
      dragEnders.current.onDragActive?.(false);
      dragEnders.current.onAreaChangeEnd?.();
    };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [dragging]);

  /** A press on the picture itself: pick the smallest frame under it, or clear the pick. */
  const onStageDown = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button > 0) return;
    const box = stageRef.current?.getBoundingClientRect();
    if (!box) return;
    const point = pointerToStage(e.clientX, e.clientY, box);
    const hit = layerAtPoint(stack.layers, canvas, point);
    cancelPress(e, { focus: true });
    if (hit !== (picked?.id ?? null)) onSelect(hit);
  };

  const onKey = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Tab") {
      // Tab walks the layers while one is picked. Escape clears the pick, so Tab then leaves
      // the stage for the next control.
      if (!picked) return;
      e.preventDefault();
      onSelect(cycleLayer(stack.layers, picked.id, e.shiftKey ? -1 : 1));
      return;
    }
    if (e.key === "Escape") {
      if (!picked) return;
      e.preventDefault();
      onSelect(null);
      return;
    }
    // Removing a layer is destructive, so it takes two deliberate keys (Ctrl+Delete, or
    // Cmd+Delete on a Mac), never a bare Delete (#737): the inspector keeps the row's Remove key.
    if ((e.ctrlKey || e.metaKey) && (e.key === "Delete" || e.key === "Backspace") && picked) {
      e.preventDefault();
      onDelete?.(picked.id);
      return;
    }
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "d" && picked) {
      e.preventDefault();
      onDuplicate?.(picked.id);
    }
  };

  const onFrameKey = (e: KeyboardEvent<HTMLDivElement>) => {
    if (!editable || !picked || picked.area.kind !== "rect") return;
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    const step = e.shiftKey ? NUDGE_BIG : NUDGE;
    const dx = e.key === "ArrowLeft" ? -step : e.key === "ArrowRight" ? step : 0;
    const dy = e.key === "ArrowUp" ? -step : e.key === "ArrowDown" ? step : 0;
    if (dx === 0 && dy === 0) return;
    e.preventDefault();
    // Each press is a step of its own; the auto-repeats of one held key fold into that step. The
    // step stays open (held) until the key comes up, so a slow repeat rate cannot split it.
    const held = nudge.current;
    const again = e.repeat && held && held.key === e.key && held.layer === picked.id;
    const run = again ? held.run : `nudge:${picked.id}:${++runs.current}`;
    nudge.current = { key: e.key, layer: picked.id, run };
    emit(moveBounds(picked.area, dx, dy), run, true);
  };

  const onFrameKeyUp = (e: KeyboardEvent<HTMLDivElement>) => {
    if (nudge.current?.key !== e.key) return;
    nudge.current = null;
    onAreaChangeEnd?.();
  };

  const onFrameBlur = () => {
    if (!nudge.current) return;
    nudge.current = null;
    onAreaChangeEnd?.();
  };

  return (
    <div className="rd-canvas-wrap">
      <div
        className="rd-canvas"
        ref={stageRef}
        data-empty={empty ? "true" : "false"}
        data-drop={drop?.target?.kind === "canvas" ? "true" : undefined}
        data-dropping={drop ? "true" : undefined}
        tabIndex={0}
        role="group"
        aria-label="The stage. Tab and Shift+Tab pick a layer, Escape clears the pick, Ctrl+Delete removes the picked layer."
        onPointerDown={onStageDown}
        onKeyDown={onKey}
        onDragStart={refuseDragStart}
        draggable={false}
      >
        {drop && drop.target?.kind !== "maskLayer" && (
          <div className="rd-drop-strip" data-over={drop.target?.kind === "canvas" ? "true" : "false"}>
            Whole canvas
          </div>
        )}
        {!empty && (
          <canvas
            ref={canvasRef}
            width={CANVAS_W}
            height={CANVAS_H}
            role="img"
            aria-label="The stack's preview"
            aria-busy={framed || feedFailed ? undefined : true}
            data-wait={wait}
          />
        )}
        {!empty && (wait === "shown" || wait === "failed") && (
          <span className="effect-preview-note">{wait === "shown" ? "Loading" : "Could not load"}</span>
        )}
        {empty && (
          <div className="rd-canvas-empty">
            {/* The stage's own drop hint (#257 phase 4, spec §5): a faint outline that reads as a
                place an effect goes, so an empty builder is a stage rather than a prose list. */}
            <span className="rd-canvas-drop">Drag an effect here</span>
            <strong>Nothing to show yet</strong>
            <span>A stack is a set of effect layers that play together.</span>
            <span>Or start with a stack below.</span>
          </div>
        )}
        {!empty && (parts || dragging || (drop && drop.target?.kind !== "maskLayer")) && canvas && (
          <div className="rd-parts" aria-hidden="true">
            <canvas
              ref={ledsRef}
              className="rd-leds"
              width={CANVAS_W}
              height={CANVAS_H}
              data-shown={parts || dragging ? "true" : "false"}
            />
            {groupLights.map((light) => {
              const key = ledKey(light);
              const target = drop?.target ?? null;
              const lit =
                target !== null &&
                (target.kind === "device" || target.kind === "zone") &&
                target.device === light.device_id &&
                (target.kind === "device" || target.zone === light.zone_index);
              return (
                <span
                  key={key}
                  className="rd-part-outline"
                  data-drop={lit ? "true" : undefined}
                  style={{
                    left: `${(light.box.x / CANVAS_W) * 100}%`,
                    top: `${(light.box.y / CANVAS_H) * 100}%`,
                    width: `${(light.box.width / CANVAS_W) * 100}%`,
                    height: `${(light.box.height / CANVAS_H) * 100}%`,
                  }}
                >
                  {light.label &&
                    (!labelPlan || labelPlan.has(key)) &&
                    !(drop && stageW > 0 && light.box.y * pxPerUnit < STRIP_PX) && (
                      <em data-tip={light.label} data-tip-cut="">
                        {light.label}
                      </em>
                    )}
                </span>
              );
            })}
          </div>
        )}
        {!empty &&
          frames.map((frame) => {
            const layer = stack.layers[frame.index];
            if (!layer) return null;
            const selected = layer.id === picked?.id;
            const draggable = selected && editable;
            return (
              <div
                key={frame.id}
                className={selected ? "rd-layer-frame rd-area-frame" : "rd-layer-frame"}
                data-layer-id={frame.id}
                data-kind={frame.kind}
                data-selected={selected ? "true" : "false"}
                data-mask-target={drop?.target?.kind === "maskLayer" && drop.target.id === layer.id ? "true" : undefined}
                {...(selected ? { "data-editable": draggable ? "true" : "false" } : {})}
                {...(draggable
                  ? {
                      role: "group",
                      tabIndex: 0,
                      "aria-label": `Area of ${layer.name}. Drag to move, drag a corner to resize, arrow keys nudge.`,
                      onPointerDown: onDown,
                      onPointerMove: onMove,
                      onPointerUp: onUp,
                      onPointerCancel: onUp,
                      onLostPointerCapture: onLost,
                      onDragStart: refuseDragStart,
                      draggable: false,
                      onKeyDown: onFrameKey,
                      onKeyUp: onFrameKeyUp,
                      onBlur: onFrameBlur,
                    }
                  : {})}
                style={{
                  left: `${(frame.bounds.x / CANVAS_W) * 100}%`,
                  top: `${(frame.bounds.y / CANVAS_H) * 100}%`,
                  width: `${(frame.bounds.width / CANVAS_W) * 100}%`,
                  height: `${(frame.bounds.height / CANVAS_H) * 100}%`,
                }}
              >
                {selected && (
                  <span
                    className="rd-area-label"
                    data-below={frame.bounds.y < LABEL_ROOM_Y ? "true" : undefined}
                    data-end={labelEnd(frame.bounds) ? "true" : undefined}
                    data-inside={labelInside(frame.bounds) ? "true" : undefined}
                    style={{ maxWidth: `${labelRoom(frame.bounds, stageW)}px` }}
                  >
                    {layer.name} · {areaName(layer.area, canvas, devices)}
                  </span>
                )}
                {draggable && (
                  <>
                    <span className="handle nw" aria-hidden="true" />
                    <span className="handle ne" aria-hidden="true" />
                    <span className="handle sw" aria-hidden="true" />
                    <span className="handle se" aria-hidden="true" />
                    {/* The four sides: a small bar each, so a side resize can be found (spec §4:
                        eight handles). Each is also a hit span with the resize cursor, so the
                        outer half of the hit-test's reach lands too. The hit-test drops an edge
                        shorter than EDGE_HANDLE_MIN_PX, and the bar goes with it. */}
                    <span className="edge n" data-mark={markN(frame.bounds.width)} aria-hidden="true" />
                    <span className="edge e" data-mark={markN(frame.bounds.height)} aria-hidden="true" />
                    <span className="edge s" data-mark={markN(frame.bounds.width)} aria-hidden="true" />
                    <span className="edge w" data-mark={markN(frame.bounds.height)} aria-hidden="true" />
                  </>
                )}
                {/* The picked effect's own direction and speed (#257 phase 3), read from its
                    schema: nothing while a library drag runs, so the drag's targets stay clear. */}
                {selected && !drop && schema && (
                  <FrameHandles
                    layer={layer}
                    schema={schema}
                    centre={() => {
                      const box = stageRef.current?.getBoundingClientRect();
                      if (!box) return null;
                      const k = box.width / CANVAS_W;
                      return {
                        x: box.left + (frame.bounds.x + frame.bounds.width / 2) * k,
                        y: box.top + (frame.bounds.y + frame.bounds.height / 2) * k,
                      };
                    }}
                    stage={() => {
                      const box = stageRef.current?.getBoundingClientRect();
                      return box ? { left: box.left, top: box.top, right: box.right, bottom: box.bottom } : null;
                    }}
                    onChange={(key, value, run, hold) => onPropChange?.(layer.id, key, value, run, hold)}
                    onChangeEnd={onPropChangeEnd}
                    onDragStart={onHandleDragStart}
                    onDragCancel={onHandleCancel}
                  />
                )}
              </div>
            );
          })}
        {drop?.target?.kind === "rect" && (
          <span
            className="rd-drop-rect"
            aria-hidden="true"
            style={{
              left: `${(drop.target.x / CANVAS_W) * 100}%`,
              top: `${(drop.target.y / CANVAS_H) * 100}%`,
              width: `${(drop.target.width / CANVAS_W) * 100}%`,
              height: `${(drop.target.height / CANVAS_H) * 100}%`,
            }}
          >
            <em>New rectangle</em>
          </span>
        )}
        {dropBox && (
          <span
            className="rd-drop-rect"
            data-target={drop?.target?.kind}
            aria-hidden="true"
            style={{
              left: `${(dropBox.x0 / CANVAS_W) * 100}%`,
              top: `${(dropBox.y0 / CANVAS_H) * 100}%`,
              width: `${((dropBox.x1 - dropBox.x0) / CANVAS_W) * 100}%`,
              height: `${((dropBox.y1 - dropBox.y0) / CANVAS_H) * 100}%`,
            }}
          />
        )}
        {dropBox && drop?.words && (
          <span className="rd-drop-pill" aria-hidden="true" style={pillStyle}>
            {drop.words}
          </span>
        )}
      </div>
      {!empty && !drop && !libraryDrag && picked && asRect && picked.area.kind !== "rect" && (
        <span className="rd-stage-float">
          <Chip
            label={`Make ${picked.name} a rectangle`}
            title={`Make ${picked.name} a rectangle: its area becomes the box it covers now, and it can then be moved and resized.`}
            onClick={() => onMakeRect?.(picked.id)}
          >
            Make rectangle
          </Chip>
        </span>
      )}
    </div>
  );
}
