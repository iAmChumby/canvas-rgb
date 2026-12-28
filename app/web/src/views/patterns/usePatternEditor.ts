"use client";

// The pattern editor's state: the colours of one frame, the tool in the hand, the colour field and
// the history. No DOM, no request: the editor is a colour array per LED, and every change is
// handed to `onDraft` as the whole document, at most once per animation frame.
//
// The document is never rebuilt. `withDoc` spreads the loaded pattern and replaces its frames, and
// every frame edit spreads the frame it changes, so a pattern a later version wrote keeps its
// motion and any key this editor has never heard of (the plan's
// `saving_keeps_fields_the_editor_does_not_know`).
//
// Frames (#468): the document is a list of frames, one of them selected. Painting edits the
// selected frame; adding, duplicating, deleting and reordering frames, a frame's hold, the
// transition after it, Loop and the fps shortcut edit the list. One history serves all of them: an
// entry is the frames (and Loop) as they were, plus the selection, so undo puts back whatever the
// last change was.
//
// The editor is mounted on one pattern. A different pattern is a different editor (the component
// that opens it gives it a key), so the loaded document is read once and kept.

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { BLACK_HEX, hexToHsv, hsvToHex, isHex, parseHex } from "@/lib/color";
import {
  gradientColours,
  MAX_STOPS,
  MIN_STOPS,
  seedStops,
  stopsFromColours,
  type GradientStop,
} from "@/lib/gradient";
import { draftDocument } from "@/lib/patternDraft";
import {
  addFrame as addFrameTo,
  applyFps as applyFpsTo,
  deleteFrame as deleteFrameFrom,
  docOf,
  duplicateFrame as duplicateFrameIn,
  fpsOf,
  moveFrame as moveFrameIn,
  selectedAfterMove,
  setHold as setHoldOf,
  setLoop as setLoopOf,
  setTransition as setTransitionOf,
  withDoc,
  type FrameDoc,
} from "@/lib/patternFrames";
import type { Shape } from "@/components/ShapePicker";
import type { Arrangement } from "@/proto/Arrangement";
import type { BuiltOn } from "@/proto/BuiltOn";
import type { Frame } from "@/proto/Frame";
import type { GridSize } from "@/proto/GridSize";
import type { Motion } from "@/proto/Motion";
import type { Pattern } from "@/proto/Pattern";
import type { Rgb8 } from "@/proto/Rgb8";
import type { Transition } from "@/proto/Transition";

/**
 * The tool in the hand. `fill` fills the whole device, from a key or from any dot. `gradient`
 * (#468) lays stops round the ring (or along the line) and writes the blend of them into the frame.
 */
export type Tool = "paint" | "off" | "pick" | "fill" | "gradient";

/** The Gradient tool's state: editor-only. The colours it writes are the truth, nothing here is saved. */
export interface GradientState {
  stops: GradientStop[];
  /** The stop the colour field is editing. */
  selected: number;
  /** The last stop meets the first across the seam: a ring's default, a line's off. */
  wrap: boolean;
}

/** How many strokes the history holds. */
export const HISTORY_DEPTH = 100;

/**
 * The fields of a light this editor wrote, and their values (#481, #740): the arrangement for a
 * shape change, the first LED and the direction for the LED-order keys. Every field is optional:
 * a step carries only what its own change wrote.
 */
export interface LightFields {
  arrangement?: Arrangement;
  first_led?: number;
  reversed?: boolean;
}

/**
 * A light write in the history: the light, and the values at both ends. Undo writes `from`, redo
 * writes `to`. The light's values live on the light, not in the pattern, so undoing the pattern's
 * shape or LED order means writing the light back too.
 */
export interface LightStep {
  light: string;
  from: LightFields;
  to: LightFields;
}

/** The colour a pattern starts with when every LED of it is off: white, from the colour model. */
const WHITE = hsvToHex({ h: 0, s: 0, v: 1 });

export interface PatternEditorState {
  /** The document the draft and a save carry: the loaded pattern with this frame's colours, its shape and its motion. */
  pattern: Pattern;
  /** The document as it stands now, read from the refs: after an awaited write, the one the light has. */
  patternNow(): Pattern;
  /** What the pattern is built on now: the loaded shape until the owner picks another. */
  builtOn: BuiltOn;
  /** How the frames move now: the loaded motion until the owner changes it. */
  motion: Motion;
  /** Sets the motion (Spin, or none). The draft goes out like a stroke. */
  setMotion(motion: Motion): void;
  /** Lays the pattern out as another shape; a grid takes the cells the zone reports. `step` is the
   *  light the shape change wrote, so undoing it writes the light back too (#481). */
  setShape(shape: Shape, grid?: GridSize, step?: LightStep | null): void;
  /** A light change made outside the document (the LED order) enters the history as one step,
   *  so Undo and Redo write the light back (#740). */
  recordLight(step: LightStep, label: string): void;
  /** The Gradient tool's stops and wrap, or null until the tool has been picked. */
  gradient: GradientState | null;
  /** A slider press, key step or drag has begun: the motion changes until its end are one entry (#491). */
  beginMotionDrag(): void;
  endMotionDrag(canceled?: boolean): void;
  selectStop(index: number): void;
  /** Moves a stop to a position and writes the new blend. One drag is one history entry. */
  moveStop(index: number, at: number): void;
  addStop(): void;
  removeStop(index: number): void;
  setWrap(wrap: boolean): void;
  /** A stop's drag began / ended: the moves between are one history entry. */
  beginStopDrag(): void;
  endStopDrag(): void;
  /** Puts the document on the lights again, as it is drafted now: the owner pressed Play or Stop (#481). */
  refresh(): void;
  /** The frames, in play order. */
  frames: Frame[];
  /** The frame being painted. */
  selected: number;
  selectFrame(index: number): void;
  /** A new blank frame after the selected one; it becomes the selected one. */
  addFrame(): void;
  /** A copy of the selected frame right after it. */
  duplicateFrame(): void;
  /** The selected frame removed (a pattern keeps at least one). */
  deleteFrame(): void;
  /** Frame `from` moved to place `to`; the selection follows the frame it was on. */
  moveFrame(from: number, to: number): void;
  /** How long a frame holds, in ms. */
  setHold(index: number, ms: number): void;
  /** How a frame passes to the next (for the last, to the first). */
  setTransition(index: number, patch: Partial<Transition>): void;
  /** After the last frame, back to the first (the default) or stay on the last. */
  loop: boolean;
  setLoop(loop: boolean): void;
  /** Every frame holds `round(1000 / fps)` ms and every transition is a cut. */
  applyFps(fps: number): void;
  /** The fps the holds come to, or null when they differ (no fps is ever stored). */
  fps: number | null;
  /** The selected frame's colours, in LED order. */
  colours: Rgb8[];
  colour: string;
  tool: Tool;
  setColour(colour: string): void;
  /** The colour picker's drag committed: the ticks since it opened become one history entry
   *  (#916 A-190). A picker closed by Escape never commits, so it leaves no entry. */
  endColourDrag(): void;
  setTool(tool: Tool): void;
  /** Applies the current tool to those dots, as one part of a stroke. */
  stroke(indices: number[]): void;
  /** A pointer went down: the next change is the start of one history entry. */
  beginStroke(): void;
  /** The pointer went up: the next change starts a new entry. */
  endStroke(): void;
  fillAll(): void;
  undo(): void;
  redo(): void;
  /**
   * The document a save is about to send. `mark` counts that one as saved, not what is on screen
   * when the write lands; `changed` says the person has edited since (#473).
   */
  savePoint(): { document: Pattern; mark(): void; changed(): boolean };
  canUndo: boolean;
  canRedo: boolean;
  /** What the next Undo would take back ("colour stroke", "add frame"), or null with nothing to undo. */
  undoLabel: string | null;
  /** What the next Redo would put back, or null with nothing to redo. */
  redoLabel: string | null;
  /** The colours differ from the loaded (or last saved) ones. */
  dirty: boolean;
}

export function usePatternEditor(
  initial: Pattern,
  opts: {
    onDraft(pattern: Pattern): void;
    /**
     * Writes a light's fields, for a shape or LED-order change's undo or redo (#481, #740), and
     * answers with the light the daemon returned — what the write left there (#916 round 2). One
     * that fails leaves the history where it was; the owner names the reason in its own row.
     */
    onLightWrite?(lightId: string, fields: LightFields): Promise<LightFields | void>;
    /**
     * The light's fields now, when the owner can read them. An undo or redo writes only while the
     * light still holds what the change left: a change made in Devices is not overwritten (#491).
     */
    getLight?(lightId: string): LightFields | undefined;
    /** The owner says why a write was skipped because the light had changed elsewhere (#491). */
    onLightSkipped?(expected: LightFields, current: LightFields): void;
    /**
     * True while the owner plays the frames in time. The draft carries the whole timeline then, and
     * the selected frame alone otherwise, so painting frame 2 never animates the lights (#481).
     */
    isPlaying?(): boolean;
  },
): PatternEditorState {
  // The loaded document: the frame's colours padded to the device's LED count, so a pattern that
  // is missing colours still draws every LED.
  const [base] = useState<Pattern>(initial);
  const [builtOn, setBuiltOnState] = useState<BuiltOn>(base.built_on);
  const builtOnRef = useRef<BuiltOn>(base.built_on);
  const [motion, setMotionState] = useState<Motion>(base.motion);
  const motionRef = useRef<Motion>(base.motion);
  /** The shape and motion as saved last, or loaded: what `dirty` measures against. */
  const [savedShape, setSavedShape] = useState<{ arrangement: BuiltOn["arrangement"]; motion: Motion }>({
    arrangement: base.built_on.arrangement,
    motion: base.motion,
  });
  const ledCount = Math.max(1, Math.floor(base.built_on.led_count));
  // The loaded frames, each padded to the device's LED count so a frame that is missing colours
  // still draws every LED. A pattern with no frames (validation refuses one) gets a blank one.
  const [loaded] = useState<FrameDoc>(() => loadedDoc(base, ledCount));
  const [doc, setDocState] = useState<FrameDoc>(loaded);
  const docRef = useRef<FrameDoc>(loaded);
  const [selected, setSelectedState] = useState(0);
  const selectedRef = useRef(0);
  /** The selected frame's colours: what the tools paint. */
  const coloursRef = useRef<Rgb8[]>(loaded.frames[0]?.colors ?? []);
  /** The frames as they were saved last, or loaded: what `dirty` measures against. */
  const [saved, setSaved] = useState<string>(() => docKey(loaded));
  const [colour, setColourState] = useState<string>(() => firstOn(loaded.frames[0]?.colors ?? []) ?? WHITE);
  const colourRef = useRef(colour);
  const [tool, setToolState] = useState<Tool>("paint");
  const toolRef = useRef<Tool>(tool);
  const [undoStack, setUndoStack] = useState<Snapshot[]>([]);
  const undoRef = useRef<Snapshot[]>([]);
  const [redoStack, setRedoStack] = useState<Snapshot[]>([]);
  const redoRef = useRef<Snapshot[]>([]);
  /** True between the first change of a pointer stroke and its pointer-up. */
  const inStroke = useRef(false);
  const [gradient, setGradientState] = useState<GradientState | null>(null);
  const gradientRef = useRef<GradientState | null>(null);
  /** True between a stop's first move and its release: one history entry. */
  const inStopDrag = useRef(false);
  /**
   * A gradient colour drag in flight (#916 A-190): the snapshot from before its first tick, held
   * until the picker commits, so a whole drag is one entry however many ticks it made. Escape
   * backs the colour out and commits nothing, so the snapshot is dropped instead of pushed.
   */
  const colourDrag = useRef<{
    doc: FrameDoc;
    selected: number;
    builtOn: BuiltOn;
    motion: Motion;
    gradientWrap: boolean | null;
    gradientStops: GradientStop[] | null;
    colours: Rgb8[];
    stopColour: string;
  } | null>(null);
  /** True between a motion slider's press and its release: many changes make one entry (#491). */
  const inMotionDrag = useRef(false);
  /** True once the first change of the open gesture has pushed its entry (#491). */
  const motionPushed = useRef(false);
  /** Undo and redo share one lane, in press order: N presses undo N steps (#491). */
  const historyPending = useRef<Array<() => void>>([]);
  const historyBusy = useRef(false);

  // The draft goes out on the animation frame, not on the pointer event: a drag is many events
  // and at most one request per frame. `pending` keeps the newest document, so a frame carries the
  // whole stroke so far and never an older colour array.
  const draft = useRef(opts.onDraft);
  const pending = useRef<Pattern | null>(null);
  const frame = useRef<number | null>(null);
  /** False after unmount: an async undo or shape write must not queue a draft for a closed editor. */
  const mounted = useRef(true);

  useEffect(() => {
    draft.current = opts.onDraft;
  }, [opts.onDraft]);

  /** The owner's writer for a light, kept current without re-making the history. */
  const lightWriter = useRef(opts.onLightWrite);
  useEffect(() => {
    lightWriter.current = opts.onLightWrite;
  }, [opts.onLightWrite]);

  /** The light's fields as the owner sees them, and the note for a write it must skip (#491). */
  const currentLight = useRef(opts.getLight);
  const skippedLight = useRef(opts.onLightSkipped);
  useEffect(() => {
    currentLight.current = opts.getLight;
  }, [opts.getLight]);
  useEffect(() => {
    skippedLight.current = opts.onLightSkipped;
  }, [opts.onLightSkipped]);

  /** Whether the lights play the whole timeline now, kept current without re-making the callbacks. */
  const playingNow = useRef(opts.isPlaying);
  useEffect(() => {
    playingNow.current = opts.isPlaying;
  }, [opts.isPlaying]);

  const flush = useCallback(() => {
    frame.current = null;
    const next = pending.current;
    pending.current = null;
    if (next) draft.current(next);
  }, []);

  /** Puts one entry on the history and drops the redo future (#481). */
  const pushEntry = useCallback((entry: Snapshot) => {
    const next = [...undoRef.current, entry];
    undoRef.current = next.length > HISTORY_DEPTH ? next.slice(next.length - HISTORY_DEPTH) : next;
    setUndoStack(undoRef.current);
    redoRef.current = [];
    setRedoStack(redoRef.current);
  }, []);

  /** Puts the document as it stands on the history, before a change to it (#481). `label` names
   *  the change, so Undo can say what it takes back (#737). */
  const pushUndo = useCallback(
    (label: string, lightStep: LightStep | null = null) => {
      pushEntry({
        doc: docRef.current,
        selected: selectedRef.current,
        builtOn: builtOnRef.current,
        motion: motionRef.current,
        label,
        lightStep,
        // The Gradient tool's wrap is part of the shape: undo puts it back with the shape (#491).
        gradientWrap: gradientRef.current?.wrap ?? null,
        gradientStops: gradientRef.current?.stops.map((s) => ({ ...s })) ?? null,
      });
    },
    [pushEntry],
  );

  /** The document as it stands: the loaded pattern with these frames, and the shape and motion in hand. */
  const compose = useCallback(
    (frames: FrameDoc): Pattern => ({
      ...withDoc(base, frames),
      built_on: builtOnRef.current,
      motion: motionRef.current,
    }),
    [base],
  );

  /** Queues the document for the lights: at most one request per animation frame, the newest wins. */
  const schedule = useCallback(
    (next: Pattern) => {
      // An undo's light write can land after the editor is gone. Nothing may reach the lights from
      // a closed editor: its draft was deleted on unmount and a later PUT would revive it (#491).
      if (!mounted.current) return;
      pending.current = next;
      if (frame.current !== null) return;
      if (typeof requestAnimationFrame !== "function") {
        flush();
        return;
      }
      frame.current = requestAnimationFrame(flush);
    },
    [flush],
  );

  /**
   * Queues what the lights get for these frames (#481): the selected frame as a still while the owner
   * paints, the whole timeline while the owner plays. Painting must not animate the lights, and a
   * pattern of one frame is fitted once instead of every frame again for every stroke.
   */
  const present = useCallback(
    (frames: FrameDoc) =>
      schedule(draftDocument(compose(frames), selectedRef.current, playingNow.current?.() ?? false)),
    [compose, schedule],
  );

  /** Makes these frames and this selection the document, and sends it to the lights. */
  const applyDoc = useCallback(
    (next: FrameDoc, at: number) => {
      const index = Math.min(Math.max(0, at), next.frames.length - 1);
      docRef.current = next;
      selectedRef.current = index;
      coloursRef.current = next.frames[index]?.colors ?? [];
      setDocState(next);
      setSelectedState(index);
      present(next);
    },
    [present],
  );

  /** The selected frame's colours replaced. */
  const commit = useCallback(
    (next: Rgb8[]) => {
      const here = docRef.current;
      const at = selectedRef.current;
      applyDoc({ ...here, frames: here.frames.map((f, i) => (i === at ? { ...f, colors: next } : f)) }, at);
    },
    [applyDoc],
  );

  const setMotion = useCallback(
    (next: Motion) => {
      if (sameMotion(motionRef.current, next)) return;
      // Inside a bracketed gesture (a slider drag or one key-down sequence) the first change pushes
      // one entry and the rest ride on it. A change with no bracket — the Spin/Off segmented control
      // — is discrete and pushes exactly one entry of its own (#491).
      if (inMotionDrag.current) {
        if (!motionPushed.current) {
          motionPushed.current = true;
          pushUndo(next.type === "spin" ? "spin" : "spin off");
        }
      } else {
        pushUndo(next.type === "spin" ? "spin" : "spin off");
      }
      motionRef.current = next;
      setMotionState(next);
      present(docRef.current);
    },
    [present, pushUndo],
  );

  const beginMotionDrag = useCallback(() => {
    inMotionDrag.current = true;
    motionPushed.current = false;
  }, []);
  const endMotionDrag = useCallback((canceled = false) => {
    // An interrupted drag put the motion back: its entry would be an undo that does nothing.
    if (canceled && motionPushed.current) {
      undoRef.current = undoRef.current.slice(0, -1);
      setUndoStack(undoRef.current);
    }
    inMotionDrag.current = false;
    motionPushed.current = false;
  }, []);

  const setGradient = useCallback((next: GradientState | null) => {
    gradientRef.current = next;
    setGradientState(next);
  }, []);

  /**
   * Writes the blend of `next`'s stops into the frame. `entry` starts a history entry for it;
   * `"silent"` leaves that to the caller (a shape change pushes its own entry first, #481).
   */
  const applyGradient = useCallback(
    (next: GradientState, entry: "new" | "drag" | "silent") => {
      const colours = gradientColours(next.stops, coloursRef.current.length, next.wrap);
      const changed = !sameColours(colours, coloursRef.current);
      // Push before `setGradient`, so the snapshot holds the wrap the user was looking at, not the
      // one being moved to. Push only for a change that reaches the frame (#491).
      if (changed && entry === "new") pushUndo("gradient");
      else if (changed && entry === "drag" && !inStopDrag.current) {
        inStopDrag.current = true;
        pushUndo("gradient");
      }
      setGradient(next);
      if (!changed) return;
      commit(colours);
    },
    [commit, pushUndo, setGradient],
  );

  // A queued frame is dropped with the editor: its draft is the draft's `DELETE`. Mark the hook gone
  // first, so an async write that lands after this cleanup cannot schedule a new frame (#491).
  // The effect body sets the flag back: StrictMode mounts, cleans up and mounts again on the same
  // instance, and a cleanup-only guard would stay false for the editor's life (#171, #491).
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      if (frame.current !== null) {
        if (typeof cancelAnimationFrame === "function") cancelAnimationFrame(frame.current);
        frame.current = null;
      }
      pending.current = null;
    };
  }, []);

  /** The colour in hand: with the Gradient tool, the selected stop's. */
  const setColour = useCallback(
    (next: string) => {
      colourRef.current = next;
      setColourState(next);
      const g = gradientRef.current;
      if (toolRef.current === "gradient" && g) {
        // A colour drag's ticks apply silently; the entry lands at the commit (#916 A-190). The
        // snapshot is taken before the first tick, and retaken when the frame is already back at
        // the held snapshot's colours (a backed-out drag, then a new one), so the step always
        // undoes to the colours the drag started from.
        const held = colourDrag.current;
        if (!held || sameColours(coloursRef.current, held.colours)) {
          colourDrag.current = {
            doc: docRef.current,
            selected: selectedRef.current,
            builtOn: builtOnRef.current,
            motion: motionRef.current,
            gradientWrap: g.wrap,
            gradientStops: g.stops.map((s) => ({ ...s })),
            colours: [...coloursRef.current],
            stopColour: g.stops[g.selected]?.colour ?? next,
          };
        }
        const stops = g.stops.map((stop, i) => (i === g.selected ? { ...stop, colour: next } : stop));
        applyGradient({ ...g, stops }, "silent");
        // Escape puts the opening colour back through this same path: the drag netted nothing,
        // so its snapshot goes and the next drag starts clean (#916 A-190).
        if (next.toLowerCase() === (colourDrag.current?.stopColour ?? "").toLowerCase()) {
          colourDrag.current = null;
        }
      }
    },
    [applyGradient],
  );

  /** The picker closed with its colour committed: the drag from its first tick is one entry. */
  const endColourDrag = useCallback(() => {
    const held = colourDrag.current;
    colourDrag.current = null;
    if (!held || sameColours(coloursRef.current, held.colours)) return;
    pushEntry({
      doc: held.doc,
      selected: held.selected,
      builtOn: held.builtOn,
      motion: held.motion,
      label: "gradient",
      lightStep: null,
      gradientWrap: held.gradientWrap,
      gradientStops: held.gradientStops,
    });
  }, [pushEntry]);

  const setTool = useCallback(
    (next: Tool) => {
      toolRef.current = next;
      setToolState(next);
      if (next !== "gradient") return;
      // The first pick seeds the stops. A pattern that already has colours painted on it keeps
      // them: the stops are read off those colours and no blend is written until the owner edits a
      // stop (#481). An all-off pattern has nothing to lose, so it still gets the hue wheel's new
      // gradient. Picking the tool again keeps the stops in place.
      const wrap = builtOnRef.current.arrangement === "ring";
      const painted = firstOn(coloursRef.current);
      const seeded = gradientRef.current ?? (painted
        ? { stops: stopsFromColours(coloursRef.current, wrap), selected: 0, wrap }
        : { stops: seedStops(hexToHsv(colourRef.current).h, wrap), selected: 0, wrap });
      setGradient(seeded);
      if (!painted) applyGradient(seeded, "new");
    },
    [applyGradient, setGradient],
  );

  const selectStop = useCallback(
    (index: number) => {
      const g = gradientRef.current;
      if (!g || index < 0 || index >= g.stops.length) return;
      setGradient({ ...g, selected: index });
    },
    [setGradient],
  );

  const moveStop = useCallback(
    (index: number, at: number) => {
      const g = gradientRef.current;
      const stop = g?.stops[index];
      if (!g || !stop) return;
      const bounded = g.wrap ? ((at % 1) + 1) % 1 : Math.min(1, Math.max(0, at));
      if (bounded === stop.at) return;
      const stops = g.stops.map((s, i) => (i === index ? { ...s, at: bounded } : s));
      applyGradient({ ...g, stops, selected: index }, "drag");
    },
    [applyGradient],
  );

  const addStop = useCallback(() => {
    const g = gradientRef.current;
    if (!g || g.stops.length >= MAX_STOPS) return;
    // The new stop goes in the middle of the widest gap, with the colour already there.
    const sorted = g.stops.map((s, i) => ({ ...s, i })).sort((a, b) => a.at - b.at);
    let best = { gap: -1, at: 0 };
    sorted.forEach((s, k) => {
      const nextAt = k + 1 < sorted.length ? (sorted[k + 1] as { at: number }).at : g.wrap ? (sorted[0] as { at: number }).at + 1 : s.at;
      const gap = nextAt - s.at;
      if (gap > best.gap) best = { gap, at: (s.at + gap / 2) % 1 };
    });
    const colours = gradientColours(g.stops, coloursRef.current.length, g.wrap);
    const led = Math.min(colours.length - 1, Math.max(0, Math.round(best.at * (g.wrap ? colours.length : colours.length - 1))));
    const stops = [...g.stops, { at: best.at, colour: colours[led] ?? BLACK_HEX }];
    applyGradient({ ...g, stops, selected: stops.length - 1 }, "new");
  }, [applyGradient]);

  const removeStop = useCallback(
    (index: number) => {
      const g = gradientRef.current;
      if (!g || g.stops.length <= MIN_STOPS) return;
      const stops = g.stops.filter((_, i) => i !== index);
      applyGradient({ ...g, stops, selected: Math.min(g.selected, stops.length - 1) }, "new");
    },
    [applyGradient],
  );

  const setWrap = useCallback(
    (wrap: boolean) => {
      const g = gradientRef.current;
      if (!g || g.wrap === wrap) return;
      applyGradient({ ...g, wrap }, "new");
    },
    [applyGradient],
  );

  const beginStopDrag = useCallback(() => {
    inStopDrag.current = false;
  }, []);
  const endStopDrag = useCallback(() => {
    inStopDrag.current = false;
  }, []);

  const setShape = useCallback(
    (shape: Shape, grid?: GridSize, step?: LightStep | null) => {
      const was = builtOnRef.current;
      const light = step ?? null;
      if (was.arrangement === shape && (shape !== "grid" || grid === undefined) && light === null) return;
      pushUndo("shape", light);
      const { grid: oldGrid, ...rest } = was;
      const cells = shape === "grid" ? (grid ?? oldGrid) : undefined;
      const next: BuiltOn = { ...rest, arrangement: shape, ...(cells ? { grid: cells } : {}) };
      builtOnRef.current = next;
      setBuiltOnState(next);
      // A ring wraps its gradient; a line does not: the stops are re-laid for the new shape.
      const g = gradientRef.current;
      if (g && g.wrap !== (shape === "ring")) applyGradient({ ...g, wrap: shape === "ring" }, "silent");
      else present(docRef.current);
    },
    [applyGradient, present, pushUndo],
  );

  /** A light change made outside the document enters the history as one step (#740). */
  const recordLight = useCallback(
    (step: LightStep, label: string) => {
      pushUndo(label, step);
    },
    [pushUndo],
  );

  const beginStroke = useCallback(() => {
    inStroke.current = false;
  }, []);

  const endStroke = useCallback(() => {
    inStroke.current = false;
  }, []);

  const fillAll = useCallback(() => {
    const current = coloursRef.current;
    const value = toolRef.current === "off" ? BLACK_HEX : colourRef.current;
    if (current.every((c) => c === value)) return;
    pushUndo("fill");
    commit(Array.from({ length: current.length }, () => value));
  }, [commit, pushUndo]);

  const stroke = useCallback(
    (indices: number[]) => {
      const current = coloursRef.current;
      const valid = indices.filter((i) => Number.isInteger(i) && i >= 0 && i < current.length);
      if (valid.length === 0) return;

      if (toolRef.current === "pick") {
        const from = valid.find((i) => isOn(current[i]));
        const picked = from === undefined ? null : current[from];
        if (picked !== null && picked !== undefined) setColour(picked);
        return;
      }
      if (toolRef.current === "fill") {
        fillAll();
        return;
      }
      // The Gradient tool is driven by its stops, not by a press on a dot.
      if (toolRef.current === "gradient") return;

      const value = toolRef.current === "off" ? BLACK_HEX : colourRef.current;
      const next = [...current];
      let changed = false;
      for (const i of valid) {
        if (next[i] !== value) {
          next[i] = value;
          changed = true;
        }
      }
      if (!changed) return;
      if (!inStroke.current) {
        inStroke.current = true;
        pushUndo("color stroke");
      }
      commit(next);
    },
    [commit, fillAll, pushUndo, setColour],
  );

  /** Restores everything a snapshot holds: the frames, the shape, the motion and the wrap (#481, #491). */
  const restore = useCallback(
    (snapshot: Snapshot) => {
      builtOnRef.current = snapshot.builtOn;
      setBuiltOnState(snapshot.builtOn);
      motionRef.current = snapshot.motion;
      setMotionState(snapshot.motion);
      // A ring↔strip change re-lays the stops silently (setShape). Undo must put the wrap back too,
      // or the next stop edit writes a wrapped blend into a line (#491). The frames already carry
      // the right colours, so restore only the editor's wrap, without applying the gradient again.
      const g = gradientRef.current;
      if (g && snapshot.gradientStops) {
        // The stops go back with the wrap (#916 review): a colour drag's undo restores the stops
        // it started from, or the next stop edit would blend the undone colour back in. The
        // selected stop is clamped to the restored stops (#916 round 2), or it points past them.
        const stops = snapshot.gradientStops.map((s) => ({ ...s }));
        setGradient({
          ...g,
          stops,
          selected: Math.max(0, Math.min(g.selected, stops.length - 1)),
          wrap: snapshot.gradientWrap ?? g.wrap,
        });
      } else if (g && snapshot.gradientWrap !== null && g.wrap !== snapshot.gradientWrap) {
        setGradient({ ...g, wrap: snapshot.gradientWrap });
      }
      applyDoc(snapshot.doc, snapshot.selected);
    },
    [applyDoc, setGradient],
  );

  /**
   * Writes one end of a light step. `target` is what to put on the light, `expected` what it must
   * still hold for the write to be ours to make. A light the owner changed in Devices is left
   * alone and named in the note row (#491). "ok" is the only result that lets a history step move:
   * a failed or skipped write leaves the light and the step where they were, so they never come
   * apart. A landed write answers with the fields the daemon returned (the ones `target` wrote)
   * and the light as it was rendered just before the write.
   *
   * A put-back passes `putBack`: `landed` is the answer the write before it returned (#916 round
   * 2), and the light now must still hold that — the newest known light decides. The one
   * exception is a rendered copy that has not moved since before that write (`before`): it is
   * still showing the old end a render later, so it cannot veto the put-back (#916 review).
   */
  const writeLightEnd = useCallback(
    async (
      step: LightStep,
      target: LightFields,
      expected: LightFields,
      putBack?: { landed: LightFields; before?: LightFields },
    ): Promise<{ status: "ok" | "failed" | "skipped"; answered?: LightFields; before?: LightFields }> => {
      const current = currentLight.current?.(step.light);
      const ours = putBack
        ? current === undefined ||
          fieldsMatch(current, putBack.landed) ||
          (putBack.before !== undefined && fieldsMatch(current, putBack.before))
        : current === undefined || fieldsMatch(current, expected);
      if (!ours) {
        skippedLight.current?.(putBack ? putBack.landed : expected, current!);
        return { status: "skipped" };
      }
      const write = lightWriter.current;
      if (!write) return { status: "ok", before: current };
      try {
        const answer = await write(step.light, target);
        return { status: "ok", answered: answer ? pickedFields(answer, target) : undefined, before: current };
      } catch {
        return { status: "failed" };
      }
    },
    [],
  );

  /** Undo writes `from` (a light must be at `to`); redo writes `to` (a light must be at `from`). */
  const writeLight = useCallback(
    (step: LightStep, end: "from" | "to") =>
      end === "from" ? writeLightEnd(step, step.from, step.to) : writeLightEnd(step, step.to, step.from),
    [writeLightEnd],
  );

  /**
   * History changes run one at a time, in the order the keys were pressed. Without a lane, two
   * quick undo presses both read the same top entry before either has popped it and undo one step
   * instead of two (#491). A new edit is not queued: it lands at once and is seen as a stale step.
   * Each step calls `done` when its own work and state updates are finished, so a step that needs
   * no light write finishes inside this call and the next press sees the lane free at once.
   */
  const drainHistory = useCallback(() => {
    if (historyBusy.current) return;
    while (historyPending.current.length > 0) {
      historyBusy.current = true;
      historyPending.current.shift()!();
      // A step waiting on a light write leaves the lane busy; its `done` frees it when the write
      // lands. A synchronous step has already freed it, so the loop picks up the next press.
      if (historyBusy.current) return;
    }
  }, []);

  const releaseHistory = useCallback(() => {
    historyBusy.current = false;
    drainHistory();
  }, [drainHistory]);

  const enqueueHistory = useCallback(
    (op: (done: () => void) => void) => {
      historyPending.current.push(() => {
        // A closed editor runs no queued step: a second Undo or Redo waiting behind a write
        // that lands after the unmount must not write the light (#491, review 5 B9).
        if (!mounted.current) {
          releaseHistory();
          return;
        }
        try {
          op(releaseHistory);
        } catch {
          // A step that throws still has to free the lane, or every later press is stuck behind it.
          releaseHistory();
        }
      });
      drainHistory();
    },
    [releaseHistory, drainHistory],
  );

  /** Moves a step between the two stacks and puts its document back. Called only for a live step. */
  const finishUndo = useCallback(
    (previous: Snapshot) => {
      undoRef.current = undoRef.current.slice(0, -1);
      setUndoStack(undoRef.current);
      redoRef.current = [
        ...redoRef.current,
        {
          doc: docRef.current,
          selected: selectedRef.current,
          builtOn: builtOnRef.current,
          motion: motionRef.current,
          // Redo puts back what this undo took away, so it carries the same name.
          label: previous.label,
          // The redo puts the light back to the values this step wrote.
          lightStep: previous.lightStep,
          gradientWrap: gradientRef.current?.wrap ?? null,
          gradientStops: gradientRef.current?.stops.map((s) => ({ ...s })) ?? null,
        },
      ];
      setRedoStack(redoRef.current);
      inStroke.current = false;
      restore(previous);
    },
    [restore],
  );

  const finishRedo = useCallback(
    (next: Snapshot) => {
      redoRef.current = redoRef.current.slice(0, -1);
      setRedoStack(redoRef.current);
      undoRef.current = [
        ...undoRef.current,
        {
          doc: docRef.current,
          selected: selectedRef.current,
          builtOn: builtOnRef.current,
          motion: motionRef.current,
          // Undo puts back what this redo changed, so it carries the same name.
          label: next.label,
          lightStep: next.lightStep,
          gradientWrap: gradientRef.current?.wrap ?? null,
          gradientStops: gradientRef.current?.stops.map((s) => ({ ...s })) ?? null,
        },
      ];
      setUndoStack(undoRef.current);
      inStroke.current = false;
      restore(next);
    },
    [restore],
  );

  const undo = useCallback(() => {
    enqueueHistory((done) => {
      const previous = undoRef.current[undoRef.current.length - 1];
      if (!previous) {
        done();
        return;
      }
      const step = previous.lightStep;
      if (!step) {
        finishUndo(previous);
        done();
        return;
      }
      void writeLight(step, "from").then((landed) => {
        // A closed editor has no state to move: no history pop, no setter, no draft (#491).
        if (landed.status !== "ok" || !mounted.current) {
          done();
          return;
        }
        if (undoRef.current[undoRef.current.length - 1] !== previous) {
          // An edit landed during the write. The step is abandoned, so the pattern keeps its shape
          // (#491); put the light back to the step's starting end too — its shape fields follow the
          // shape the pattern now shows — or the light stays at the undone end, and a later Undo of
          // this step is refused as changed elsewhere forever (#916 A-189). The write is still ours
          // only while the light holds what that write left: the fields the daemon answered
          // (`step.from` for a writer that answers nothing), unless the rendered copy has not
          // moved since before it (#916 round 2).
          const back: LightFields = { ...step.to };
          if (back.arrangement !== undefined) back.arrangement = builtOnRef.current.arrangement;
          void writeLightEnd(step, back, step.from, {
            landed: landed.answered ?? step.from,
            before: landed.before,
          }).then(() => done());
          return;
        }
        finishUndo(previous);
        done();
      });
    });
  }, [enqueueHistory, finishUndo, writeLight, writeLightEnd]);

  const redo = useCallback(() => {
    enqueueHistory((done) => {
      const next = redoRef.current[redoRef.current.length - 1];
      if (!next) {
        done();
        return;
      }
      const step = next.lightStep;
      if (!step) {
        finishRedo(next);
        done();
        return;
      }
      void writeLight(step, "to").then((landed) => {
        if (landed.status !== "ok" || !mounted.current) {
          done();
          return;
        }
        if (redoRef.current[redoRef.current.length - 1] !== next) {
          // Mirror of undo (#916 A-189): the light was written to `to`, but the pattern kept the
          // shape it shows, so put the light back to the step's starting end (its shape fields
          // follow the pattern's shape) while it still holds what that write left: the fields
          // the daemon answered (`step.to` for a writer that answers nothing), unless the
          // rendered copy has not moved since before it (#916 round 2).
          const back: LightFields = { ...step.from };
          if (back.arrangement !== undefined) back.arrangement = builtOnRef.current.arrangement;
          void writeLightEnd(step, back, step.to, {
            landed: landed.answered ?? step.to,
            before: landed.before,
          }).then(() => done());
          return;
        }
        finishRedo(next);
        done();
      });
    });
  }, [enqueueHistory, finishRedo, writeLight, writeLightEnd]);

  // ---- frames (#468). Each change is one history entry and goes to the lights at once.

  /** A frame edit: the history takes the document as it was, then the new one is the document. */
  const edit = useCallback(
    (next: FrameDoc | null, at: number, label: string) => {
      if (next === null || next === docRef.current) return;
      pushUndo(label);
      inStroke.current = false;
      applyDoc(next, at);
    },
    [applyDoc, pushUndo],
  );

  const selectFrame = useCallback(
    (index: number) => {
      if (index === selectedRef.current || index < 0 || index >= docRef.current.frames.length) return;
      // The Gradient tool's stops describe the frame they were laid on: another frame starts over.
      if (gradientRef.current !== null) {
        gradientRef.current = null;
        setGradientState(null);
        if (toolRef.current === "gradient") {
          toolRef.current = "paint";
          setToolState("paint");
        }
      }
      inStroke.current = false;
      selectedRef.current = index;
      coloursRef.current = docRef.current.frames[index]?.colors ?? [];
      setSelectedState(index);
      // The lights show the frame being painted (#481); while the frames play they play on.
      present(docRef.current);
    },
    [present],
  );

  const refresh = useCallback(() => present(docRef.current), [present]);

  const addFrame = useCallback(() => {
    const made = addFrameTo(docRef.current, selectedRef.current);
    if (made) edit(made.doc, made.selected, "add frame");
  }, [edit]);

  const duplicateFrame = useCallback(() => {
    const made = duplicateFrameIn(docRef.current, selectedRef.current);
    if (made) edit(made.doc, made.selected, "duplicate frame");
  }, [edit]);

  const deleteFrame = useCallback(() => {
    const made = deleteFrameFrom(docRef.current, selectedRef.current);
    if (made) edit(made.doc, made.selected, "delete frame");
  }, [edit]);

  const moveFrame = useCallback(
    (from: number, to: number) => {
      edit(moveFrameIn(docRef.current, from, to), selectedAfterMove(selectedRef.current, from, to), "move frame");
    },
    [edit],
  );

  const setHold = useCallback(
    (index: number, ms: number) => edit(setHoldOf(docRef.current, index, ms), selectedRef.current, "hold"),
    [edit],
  );

  const setTransition = useCallback(
    (index: number, patch: Partial<Transition>) =>
      edit(setTransitionOf(docRef.current, index, patch), selectedRef.current, "transition"),
    [edit],
  );

  const setLoop = useCallback(
    (loop: boolean) => edit(setLoopOf(docRef.current, loop), selectedRef.current, "loop"),
    [edit],
  );

  const applyFps = useCallback(
    (fps: number) => edit(applyFpsTo(docRef.current, fps), selectedRef.current, "fps"),
    [edit],
  );

  const pattern: Pattern = {
    ...withDoc(base, doc),
    built_on: builtOn,
    motion,
  };
  const patternNow = useCallback(() => compose(docRef.current), [compose]);

  const canUndo = undoStack.length > 0;
  const canRedo = redoStack.length > 0;
  /** What each history key would do, for the key's own name (#737). */
  const undoLabel = undoStack.length > 0 ? (undoStack[undoStack.length - 1]?.label ?? null) : null;
  const redoLabel = redoStack.length > 0 ? (redoStack[redoStack.length - 1]?.label ?? null) : null;

  const savePoint = useCallback(() => {
    const frames = docKey(docRef.current);
    const shape = { arrangement: builtOnRef.current.arrangement, motion: motionRef.current };
    return {
      document: patternNow(),
      mark: () => {
        setSaved(frames);
        setSavedShape(shape);
      },
      changed: () =>
        docKey(docRef.current) !== frames ||
        builtOnRef.current.arrangement !== shape.arrangement ||
        !sameMotion(motionRef.current, shape.motion),
    };
  }, [patternNow]);

  const colours = doc.frames[selected]?.colors ?? [];
  const key = useMemo(() => docKey(doc), [doc]);

  const shownColour =
    tool === "gradient" && gradient ? (gradient.stops[gradient.selected]?.colour ?? colour) : colour;

  return {
    pattern,
    patternNow,
    builtOn,
    motion,
    setMotion,
    setShape,
    recordLight,
    gradient,
    beginMotionDrag,
    endMotionDrag,
    selectStop,
    moveStop,
    addStop,
    removeStop,
    setWrap,
    beginStopDrag,
    endStopDrag,
    refresh,
    frames: doc.frames,
    selected,
    selectFrame,
    addFrame,
    duplicateFrame,
    deleteFrame,
    moveFrame,
    setHold,
    setTransition,
    loop: doc.playback?.loop !== false,
    setLoop,
    applyFps,
    fps: fpsOf(doc),
    colours,
    colour: shownColour,
    tool,
    setColour,
    endColourDrag,
    setTool,
    stroke,
    beginStroke,
    endStroke,
    fillAll,
    undo,
    redo,
    savePoint,
    canUndo,
    canRedo,
    undoLabel,
    redoLabel,
    dirty:
      key !== saved ||
      builtOn.arrangement !== savedShape.arrangement ||
      JSON.stringify(motion) !== JSON.stringify(savedShape.motion),
  };
}

/** One entry of the history: the frames (and Loop), the shape, the motion, the selected frame and,
 *  for a light change, the light it wrote (#481, #740). */
interface Snapshot {
  doc: FrameDoc;
  selected: number;
  builtOn: BuiltOn;
  motion: Motion;
  /** What the change was ("colour stroke", "add frame"): Undo and Redo name it (#737). */
  label: string;
  lightStep: LightStep | null;
  /** The Gradient tool's wrap at the time of the change, restored with the shape (#491). */
  gradientWrap: boolean | null;
  /** The Gradient tool's stops at the time of the change (#916 review): undo puts them back too. */
  gradientStops: GradientStop[] | null;
}

/** True when `current` holds every field `expected` names: the light has not been changed elsewhere. */
function fieldsMatch(current: LightFields, expected: LightFields): boolean {
  return (Object.keys(expected) as (keyof LightFields)[]).every((key) => current[key] === expected[key]);
}

/** The fields `target` wrote, as the daemon answered them: what a write left on the light. */
function pickedFields(answer: LightFields, target: LightFields): LightFields {
  const picked: LightFields = {};
  (Object.keys(target) as (keyof LightFields)[]).forEach((key) => {
    if (answer[key] !== undefined) picked[key] = answer[key] as never;
  });
  return picked;
}

/** Motion is a small JSON value; equality by value keeps a re-pick off the history. */
function sameMotion(a: Motion, b: Motion): boolean {
  return JSON.stringify(a) === JSON.stringify(b);
}

/** The loaded frames, each padded to the device's LED count; a pattern with none gets one blank frame. */
function loadedDoc(pattern: Pattern, ledCount: number): FrameDoc {
  const pad = (frame: Frame): Frame => {
    if (frame.colors.length === ledCount) return frame;
    return { ...frame, colors: Array.from({ length: ledCount }, (_, i) => frame.colors[i] ?? BLACK_HEX) };
  };
  const doc = docOf(pattern);
  const frames = doc.frames.length > 0 ? doc.frames.map(pad) : [{ colors: Array.from({ length: ledCount }, () => BLACK_HEX), hold: 0 }];
  return { ...doc, frames };
}

/** The frames and Loop as text: what `dirty` compares, by value, so a stroke painted back is no change. */
function docKey(doc: FrameDoc): string {
  return JSON.stringify([doc.frames, doc.playback ?? null]);
}

/** The first colour that is on, or null when every LED is off. */
function firstOn(colours: Rgb8[]): string | null {
  for (const c of colours) if (isOn(c) && isHex(c)) return c.toLowerCase();
  return null;
}

/** True when a colour is anything but off. A value that is not a colour reads as off. */
function isOn(colour: string | undefined): boolean {
  if (colour === undefined) return false;
  const hex = parseHex(colour);
  if (hex === null) return false;
  return hex !== BLACK_HEX;
}

function sameColours(a: Rgb8[], b: Rgb8[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
  return true;
}
