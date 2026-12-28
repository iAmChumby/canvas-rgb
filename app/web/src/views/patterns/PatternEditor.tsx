"use client";

// The pattern editor: one device drawn large as its LEDs, the keys that paint it, the frame strip
// under it (#468), and the draft that puts every stroke on the real lights.
//
// The draft is the effect editor's own (`PUT /effects/draft` with a `pattern`): the page opens it
// with its own epoch and a rising sequence, renews it on the heartbeat, and deletes it when the
// editor goes away, which puts the active scene back. The editor never saves by itself: `onSave`
// hands the whole document up, with every field it does not know still in it.
//
// What the lights get is `draftDocument`'s (#481): the selected frame alone while the owner paints,
// the whole timeline while Play is on. The daemon starts a new document's clock when it lands, so
// the preview takes its own clock from the moment the PUT that started the lights was answered.
//
// The editor guards its page (#474), on a page of its own and in the effects view's panel alike:
// strokes that are not saved are never dropped without asking, on the Cancel key, on a rail link,
// on the panel's Back key on a phone, on the browser's Back and on a closed window. The prompt is
// the stack builder's own, with the same words.

import { useCallback, useEffect, useImperativeHandle, useMemo, useRef, useState, type Ref } from "react";
import { ArrowsLeftRight, Crosshair, FloppyDisk, X } from "@phosphor-icons/react";
import { Button, WaitMark } from "@/components/Button";
import { Chip } from "@/components/Chip";
import { LedOrderControl } from "@/components/LedOrderControl";
import { directionPatch, effectiveFirstLed, identifyLed, noBlinkReason } from "@/lib/ledOrder";
import { LeavePrompt } from "@/components/LeavePrompt";
import { Select } from "@/components/Select";
import { ShapePicker, type Shape } from "@/components/ShapePicker";
import { useFocusTrap } from "@/components/useFocusTrap";
import { BLACK_HEX, parseHex } from "@/lib/color";
import { api } from "@/lib/endpoints";
import { caught, type Failure } from "@/lib/errors";
import { cancelNavigation, continueNavigation, hasPendingNavigation } from "@/lib/navigationGuard";
import { motionOffNow } from "@/lib/motion";
import { kindWords } from "@/lib/patternFit";
import { draftDocument, timingKey } from "@/lib/patternDraft";
import { isStill, timelineOf } from "@/lib/patternPlay";
import { spinOf } from "@/lib/spin";
import { getSnap, useServiceReturn, useSnap } from "@/lib/store";
import { STAYED_OPEN, cameFromApp, useLeaveGuard, type LeaveReason } from "@/lib/useLeaveGuard";
import { notify } from "@/components/Notify";
import { DotCanvas } from "@/views/patterns/DotCanvas";
import { FrameStrip } from "@/views/patterns/FrameStrip";
import { GradientStops } from "@/views/patterns/GradientStops";
import { MotionControl } from "@/views/patterns/MotionControl";
import { PatternTools } from "@/views/patterns/PatternTools";
import { gridOfZone, choosableLights, shapesOf, zoneOf } from "@/views/patterns/shapeLight";
import { orderOf, useLightOrder } from "@/views/patterns/useLightOrder";
import { usePatternEditor, type LightFields, type LightStep } from "@/views/patterns/usePatternEditor";
import type { LightView } from "@/proto/LightView";
import type { Pattern } from "@/proto/Pattern";
import s from "@/views/patterns/patterns.module.css";
import { ErrorState } from "@/components/ErrorState";

/** The `history.state` key of the editor's guard entry; `PATTERN_ENTRY_SPENT` marks one the editor left. */
export const PATTERN_GUARD = "canvasRgbPatternGuard";
export const PATTERN_ENTRY_SPENT = "spent";
/** `PATTERN_ID_PREFIX` from the spine. */
const PATTERN_ID_PREFIX = "pattern:";
/** `DRAFT_HEARTBEAT` from the spine, for a daemon that has not answered yet. */
const HEARTBEAT_MS = 5_000;
/** Said when another window has taken the lights: this editor's strokes are not on them. */
const SUPERSEDED = "another window has the lights now; this editor's strokes are not on them";
/** What Tab reaches inside the prompt, in document order. */
const FOCUSABLE = 'button:not([disabled]), [href], input:not([disabled]), select:not([disabled])';

/** How a page reaches the editor's guarded Cancel: the name field's Escape asks it (#928). */
export type PatternEditorHandle = { requestLeave: () => void };

export function PatternEditor({
  pattern,
  note,
  onSave,
  unsaved = false,
  onCancel,
  ownsEntry = false,
  ref,
}: {
  /** The loaded pattern: the whole document, frames, motion and unknown fields included. */
  pattern: Pattern;
  /** A sentence to show beside the device, from the page that opened the editor. */
  note?: string | null;
  /** The document to save: the loaded pattern with this frame's colours replaced. */
  /**
   * Writes the document. It may answer with what follows a save that leaves nothing unsaved (the
   * panel closing): not run when the person has edited since the document was sent. False from it
   * says something outside the document is unsaved, so nothing closes.
   */
  /** The owner holds work of its own that leaving would lose. */
  unsaved?: boolean;
  onSave?: (pattern: Pattern) => void | (() => boolean | void) | Promise<void | (() => boolean | void)>;
  onCancel?: () => void;
  /**
   * True when the editor is a page of its own, so its history entry is the editor and nothing
   * else: a rail link replaces that entry, and one Back goes to the page before it. False for the
   * panel in the effects view, whose entry is the effects page itself and stays behind the link.
   */
  ownsEntry?: boolean;
  /** The owner's guarded way out, for a control outside the editor (the name field's Escape). */
  ref?: Ref<PatternEditorHandle>;
}) {
  // The draft's epoch, made once when the editor opens: 16 hex characters, as the daemon's own
  // pages make them.
  const [epoch] = useState(newEpoch);
  const seq = useRef(0);
  const alive = useRef(false);
  const heartbeat = useRef(HEARTBEAT_MS);
  const [daemonNote, setDaemonNote] = useState<string | null>(null);
  const [problem, setProblem] = useState<Failure | null>(null);
  /** A shape change or its undo that did not reach the light: the pattern keeps the shape it shows. */
  const [shapeProblem, setShapeProblem] = useState<Failure | null>(null);
  /** What a restore found changed somewhere else: the light keeps the other window's value (#740). */
  const [orderNote, setOrderNote] = useState<string | null>(null);
  /** A save that did not land: the document on the lights is not the saved one. */
  const [saveProblem, setSaveProblem] = useState<Failure | null>(null);
  /** How many answers in a row said this editor's stroke is not on the lights. */
  const notApplied = useRef(0);
  /** A save is in flight. */
  const [saving, setSaving] = useState(false);
  /** Why the prompt is open: the Cancel key, an in-app page change, or the browser's Back. */
  const [leaving, setLeaving] = useState<LeaveReason | false>(false);
  /** A Save that will leave the editor: the guard's entry stays while it lands. */
  const pendingLeave = useRef(false);
  /** True when this editor was opened from another page of the app: a Back past the guard's entry
   *  and the editor's own lands there. A direct load has no page behind it. */
  const openedInApp = useRef(cameFromApp());
  const promptRef = useRef<HTMLDivElement | null>(null);
  /** The control the prompt opened from: focus goes back there when it closes. */
  const opener = useRef<HTMLElement | null>(null);

  /**
   * When the lights' clock started, on the page's own clock (`performance.now()`), or null while the
   * PUT that started it has not been answered (#481). The daemon installs a new document, and so
   * starts its clock, when the PUT lands; the middle of the round trip is the best the page can know
   * of that moment without a field in the answer.
   */
  const [lightsClock, setLightsClock] = useState<number | null>(null);
  /** The newest sequence whose answer set the clock, and the one before which no answer may set it. */
  const clockSeq = useRef(0);
  const clockFloor = useRef(0);
  /**
   * The timing of the document the daemon is playing, as the answers have told the page, and the clock
   * it runs on. A PUT of that same document is skipped by the daemon, and a PUT with the same timing
   * keeps the clock (#481, `PatternTiming`), so neither moves the preview's clock.
   */
  const running = useRef<{ timing: string; clock: number } | null>(null);

  /**
   * Puts a stroke on the lights: the page's epoch and the next sequence. The heartbeat sends the
   * document already there, which the daemon keeps running: `running` tells that apart from a stroke
   * that starts the lights over.
   */
  const send = useCallback(
    async (document: Pattern) => {
      // An in-flight undo or shape write can land after the editor closed and its draft was deleted.
      // Never PUT again from an editor that is gone: the daemon would put the pattern back (#491).
      if (!alive.current) return;
      seq.current += 1;
      const at = seq.current;
      /**
       * True when the answer says the lights are another page's. A stroke the daemon answered
       * `applied: false` because a newer stroke of this same page went first is not another
       * window: the answer names the epoch that owns the draft, and only a different one is a
       * supersede. When it names none, two answers in a row are the only sign there is.
       */
      const anotherWindow = (answer: { applied?: boolean; active?: boolean; epoch?: string | null }): boolean => {
        if (answer.applied !== false && answer.active !== false) {
          notApplied.current = 0;
          return false;
        }
        notApplied.current += 1;
        if (answer.epoch !== undefined && answer.epoch !== null) return answer.epoch !== epoch;
        return notApplied.current >= 2;
      };
      const sentAt = performance.now();
      try {
        const answer = await api.putPatternDraft({ pattern: document, epoch, seq: at });
        if (!alive.current) return;
        if (answer.applied !== false && at > clockSeq.current && at > clockFloor.current) {
          clockSeq.current = at;
          const timing = timingKey(document);
          const was = running.current;
          // The same timing (the document again, or other colours): the lights' clock is the one
          // running. Anything else was installed on the lights when the PUT landed.
          const clock =
            was !== null && was.timing === timing ? was.clock : (sentAt + performance.now()) / 2;
          running.current = { timing, clock };
          setLightsClock(clock);
        }
        if (answer.heartbeat_ms > 0) heartbeat.current = answer.heartbeat_ms;
        if (anotherWindow(answer)) setDaemonNote(SUPERSEDED);
        else if (answer.note) setDaemonNote(answer.note);
        // A stroke that landed makes an earlier "another window has the lights" note stale.
        else if (answer.applied === true) setDaemonNote(null);
        setProblem(null);
      } catch (error) {
        if (!alive.current) return;
        setProblem(caught(error));
      }
    },
    [epoch],
  );

  /**
   * The newest document, for the heartbeat's own PUT: moved with every draft that goes out, so a
   * beat that lands between a stroke and its render sends that stroke and never the colours the
   * render began in.
   */
  const latest = useRef<Pattern>(draftDocument(pattern, 0, false));
  const draft = useCallback(
    (document: Pattern) => {
      latest.current = document;
      void send(document);
    },
    [send],
  );

  // The service answering again resends the current document at once (#928), instead of leaving
  // the failed heartbeat's error on screen until the next beat: the first success clears it.
  useServiceReturn(() => {
    void send(latest.current);
  });

  // The lights and devices the daemon lists: which light a shape or LED-order change writes, and
  // the state of that light before an undo tries to write it again (#491).
  const lights = useSnap((state) => state.lights);
  const devices = useSnap((state) => state.devices);
  // The record of what this editor wrote to each light, and the one restore every leave runs
  // (#740). It keeps browser storage so a closed window's change is offered on the next open.
  const order = useLightOrder();
  /** The record's writer, a stable function: the history keeps it without re-making itself. */
  const orderWrite = order.write;

  /**
   * Writes a light's fields through the lights route, for a shape or LED-order change and for its
   * undo or redo (#481, #740). A failure is named in the note row and thrown, so an undo leaves its
   * history step where it was instead of moving the light away from what the pattern shows.
   */
  const writeLight = useCallback(
    async (lightId: string, fields: LightFields, after?: () => void): Promise<LightFields> => {
      setShapeProblem(null);
      try {
        // The light the daemon answered, as fields (#916 round 2): what this write left there.
        const view = await orderWrite(lightId, fields, after);
        const now = orderOf(view);
        return { arrangement: now.arrangement, first_led: now.first_led, reversed: now.reversed };
      } catch (error) {
        // The note row is gone with the editor: no state update after the unmount (#491).
        if (alive.current) setShapeProblem(caught(error));
        throw error;
      }
    },
    [orderWrite],
  );

  /**
   * The light's fields as the daemon last listed it, read from the store itself so a refresh
   * that landed during a write is already seen (#916 round 2). An undo or redo reads this before
   * writing the light: a change made in Devices since is not overwritten (#491).
   */
  const getLight = useCallback(
    (lightId: string): LightFields | undefined => {
      const view = getSnap().lights?.find((l) => l.light.id === lightId);
      if (!view) return undefined;
      const now = orderOf(view);
      return { arrangement: now.arrangement, first_led: now.first_led, reversed: now.reversed };
    },
    [],
  );
  const onLightSkipped = useCallback((expected: LightFields, current: LightFields) => {
    if (!alive.current) return;
    setShapeProblem(
      `the light is ${describeFields(current)} now, not the ${describeFields(expected)} this change needs; it was changed elsewhere, so this change was not written`,
    );
  }, []);

  // Play (#468, #481): whether the lights play the whole timeline. Read by the editor when it
  // drafts, so a stroke made while it plays goes out as the whole timeline and one made otherwise as
  // the selected frame alone.
  const [playing, setPlaying] = useState(false);
  const playingNow = useRef(false);
  const isPlaying = useCallback(() => playingNow.current, []);

  const editor = usePatternEditor(pattern, {
    onDraft: draft,
    onLightWrite: writeLight,
    getLight,
    onLightSkipped,
    isPlaying,
  });

  // The preview (#468): Play runs the whole document on the dots with the daemon's own maths
  // (`lib/patternPlay.ts`); stopped, the dots show the frame being painted. The lights follow Play:
  // the whole timeline while it plays, the selected frame while it does not (#481).
  const playable = useMemo(
    () => !isStill(timelineOf({ frames: editor.frames, playback: editor.loop ? undefined : { loop: false } })),
    [editor.frames, editor.loop],
  );
  const reduced = motionOffNow();
  const cannotPlay = reduced
    ? "Reduced motion is on: the preview stays on the selected frame"
    : playable
      ? null
      : editor.frames.length < 2
        ? "Nothing to play yet: add a second frame"
        : "Nothing to play yet: give a frame a hold";
  const playingFrames = playing && cannotPlay === null;
  const play = useMemo(
    () => (playingFrames ? { frames: editor.frames, playback: editor.loop ? undefined : { loop: false } } : null),
    [playingFrames, editor.frames, editor.loop],
  );
  // Play or Stop changes what the lights are given: the whole timeline, or the selected frame. The
  // preview waits for the answer to the PUT that starts the lights before it runs, so the two start
  // together; an answer to a PUT sent before the key was pressed may not set its clock.
  const pressed = useRef(false);
  useEffect(() => {
    playingNow.current = playingFrames;
    if (!pressed.current) {
      pressed.current = true;
      return;
    }
    clockFloor.current = seq.current;
    setLightsClock(null);
    editor.refresh();
  }, [playingFrames, editor.refresh]);

  // The shape picker writes the arrangement of the light this pattern was built on (#468). When
  // more than one light is in the pattern's shape, the owner picks which one it writes to (#481);
  // a light of another arrangement is offered only when no light of this size matches the pattern's
  // shape, where the shape change is what brings it into step. The best match is the default, and
  // nothing is patched until a shape is chosen.
  const choosable = useMemo(() => choosableLights(editor.builtOn, lights, devices), [editor.builtOn, lights, devices]);
  const [chosenId, setChosenId] = useState<string | null>(null);
  const light = choosable.find((l) => l.light.id === chosenId) ?? choosable[0] ?? null;
  const zone = zoneOf(light, devices);
  const chooseShape = async (shape: Shape) => {
    edited();
    setShapeProblem(null);
    // The light keeps its own arrangement, so the step records both ends for the history (#481).
    const step: LightStep | null =
      light && light.light.arrangement !== shape
        ? { light: light.light.id, from: { arrangement: light.light.arrangement }, to: { arrangement: shape } }
        : null;
    if (step) {
      try {
        // The pattern takes the shape inside the light's queued step, so a save that drains the
        // queue afterwards carries the shape the light has, never an older one.
        await writeLight(step.light, step.to, () => {
          // The light PATCH can land after the editor closed. Do not change the pattern, or
          // schedule a draft, from an editor that is gone (#491).
          if (alive.current) editor.setShape(shape, gridOfZone(zone), step);
        });
      } catch {
        // The light did not change, so neither does the pattern's shape: the header says why.
      }
      return;
    }
    if (!alive.current) return;
    editor.setShape(shape, gridOfZone(zone), null);
  };

  // The LED order of the light this pattern plays on (#468). The notch writes `first_led` and the
  // arrow writes `reversed` through the same lights route as the shape. A set that lands identifies
  // the physical LED on the real device, so the owner can see which one is LED 1. These are light
  // properties, not pattern colours: they take effect at once (#740). What they changed is recorded
  // so a leave puts it back, and each change is one step of the same history as a stroke.
  // The light's own LED count is the run `first_led` counts in and the daemon checks it against.
  // `choosableLights` only returns lights whose count equals the pattern's, so the two cannot differ
  // while a light is found; the light's count is used so the notch never depends on the picture.
  const lightLeds = light?.led_count ?? Math.max(1, editor.builtOn.led_count);
  const reversed = light?.light.reversed ?? false;
  const firstLed = effectiveFirstLed(light?.light.first_led, reversed, lightLeds);
  // Identify addresses a LED of the zone; `first_led` counts inside the light's slice.
  const noFind = light ? noBlinkReason(light.light.device_id) : null;
  const identifyFirst = (led: number) => {
    if (!light || noFind) return;
    void api
      .identify(light.light.device_id, {
        zone: light.light.zone_index,
        led: identifyLed(light.light.leds, led),
        count: 1,
        stop: false,
      })
      .catch(() => undefined);
  };
  // A leave the light's restore stopped (it failed, or a light was changed elsewhere). Its two
  // keys, Try again and Leave anyway, belong to it and to nothing else (#889).
  const [stopped, setStoppedState] = useState<LeaveReason | null>(null);
  const stoppedRef = useRef<LeaveReason | null>(null);
  const setStopped = useCallback((reason: LeaveReason | null) => {
    stoppedRef.current = reason;
    setStoppedState(reason);
  }, []);
  /** How often the person has gone on editing: a restore that was out meanwhile stops nothing. */
  const edits = useRef(0);
  const dismissOrder = order.dismiss;
  /** Going on editing ends a stopped leave: the next way out asks again, so Leave anyway can only
   *  drop what the person already chose to discard. */
  const edited = useCallback(() => {
    edits.current += 1;
    if (stoppedRef.current === null) return;
    setStopped(null);
    setOrderNote(null);
    dismissOrder();
    cancelNavigation();
  }, [setStopped, dismissOrder]);
  useEffect(() => edited(), [editor.frames, editor.builtOn, editor.motion, editor.loop, edited]);

  /** One LED-order change: written at once, then one step of the history, so Undo writes it back. */
  const changeOrder = async (to: LightFields, label: string): Promise<boolean> => {
    if (!light || !alive.current) return false;
    edited();
    const from: LightFields = {};
    if (to.arrangement !== undefined) from.arrangement = light.light.arrangement;
    if (to.first_led !== undefined) from.first_led = firstLed;
    if (to.reversed !== undefined) from.reversed = reversed;
    try {
      await writeLight(light.light.id, to);
    } catch {
      return false;
    }
    if (!alive.current) return false;
    editor.recordLight({ light: light.light.id, from, to }, label);
    return true;
  };
  const setFirstLed = async (led: number) => {
    if (await changeOrder({ first_led: led }, "first LED")) identifyFirst(led);
  };
  const setReversed = async (next: boolean) => {
    if (!light) return;
    await changeOrder(directionPatch(next, light.light.first_led, reversed, lightLeds), "direction");
  };

  // The draft opens with the editor and closes with it. The heartbeat is the spine's own: a PUT
  // of the current document every `heartbeat_ms`, which is what keeps the lease alive while the
  // owner looks at the device.
  useEffect(() => {
    alive.current = true;
    void send(latest.current);
    let timer: ReturnType<typeof setTimeout> | null = null;
    const beat = () => {
      if (!alive.current) return;
      timer = setTimeout(() => {
        void send(latest.current);
        beat();
      }, Math.max(1_000, heartbeat.current));
    };
    beat();
    // A closing window runs no unmount (`lib/windowClose.ts`): the draft ends here instead, with a
    // request that outlives the page. A window shown again before it is destroyed goes on.
    let closed = false;
    const onHide = () => {
      if (closed) return;
      closed = true;
      if (timer !== null) clearTimeout(timer);
      void api.deleteDraft(epoch, { keepalive: true }).catch(() => undefined);
    };
    const onShow = () => {
      if (!closed || document.visibilityState === "hidden") return;
      closed = false;
      void send(latest.current);
      beat();
    };
    window.addEventListener("pagehide", onHide);
    window.addEventListener("focus", onShow);
    document.addEventListener("visibilitychange", onShow);
    return () => {
      window.removeEventListener("pagehide", onHide);
      window.removeEventListener("focus", onShow);
      document.removeEventListener("visibilitychange", onShow);
      alive.current = false;
      if (timer !== null) clearTimeout(timer);
      // Closing the editor ends its draft: the custom scene goes back on the lights. The epoch
      // travels with it, so an editor that lost the lights leaves a newer page's draft alone.
      void api.deleteDraft(epoch).catch(() => undefined);
    };
  }, [epoch, send]);

  const name = pattern.id.startsWith(PATTERN_ID_PREFIX) ? pattern.id.slice(PATTERN_ID_PREFIX.length) : pattern.id;
  const leds = editor.builtOn.led_count;
  const lit = editor.colours.filter((colour) => (parseHex(colour) ?? BLACK_HEX) !== BLACK_HEX).length;
  // An LED-order change is unsaved work too: the light changed, and a leave would put it back (#740).
  const dirty = editor.dirty || order.dirty || unsaved;
  // The LED-order keys are locked while a restore puts the light back or a save settles it: a
  // press then could land after the write that was meant to be the last.
  const orderLocked = saving || order.restoring;

  // Ctrl+Z and Ctrl+Shift+Z (and Ctrl+Y) are the undo and redo of every change in this editor,
  // as on the Scenes page: a key in a text field is the field's own, and the leave prompt and a
  // locked LED order keep the keys, like the Undo and Redo buttons (#916).
  const undoKey = editor.undo;
  const redoKey = editor.redo;
  const canUndoKey = editor.canUndo;
  const canRedoKey = editor.canRedo;
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (!event.ctrlKey && !event.metaKey) return;
      // Ctrl+Alt+Z is AltGr+Z on many layouts: a character the owner is typing, not an undo.
      if (event.altKey) return;
      if (orderLocked || leaving) return;
      const where = event.target as HTMLElement | null;
      if (where && (where.tagName === "INPUT" || where.tagName === "TEXTAREA" || where.isContentEditable)) {
        return;
      }
      const key = event.key.toLowerCase();
      if (key === "z") {
        // With nothing to undo or redo the key is left alone entirely (#916 round 2): no
        // `edited()`, so a stopped leave is not waved through by a key that did nothing.
        if (event.shiftKey) {
          if (!canRedoKey) return;
          event.preventDefault();
          edited();
          redoKey();
        } else {
          if (!canUndoKey) return;
          event.preventDefault();
          edited();
          undoKey();
        }
        return;
      }
      if (key === "y") {
        if (!canRedoKey) return;
        event.preventDefault();
        edited();
        redoKey();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [undoKey, redoKey, canUndoKey, canRedoKey, edited, leaving, orderLocked]);

  const failure = saveProblem ?? shapeProblem ?? order.problem ?? problem;
  const line = daemonNote ?? (note && note.length > 0 ? note : null);

  // The guard: the shell asks it before it changes page, the browser's Back lands on an entry
  // of the editor's own, and the browser is warned when the window closes. The editor asks
  // wherever it stands: on its own page and in the effects view's panel alike.
  const { allowBack, dropSentinel } = useLeaveGuard({
    dirty,
    sentinel: PATTERN_GUARD,
    onAsk: (reason) => setLeaving(reason),
    isLeaving: () => pendingLeave.current,
    strictEntry: true,
  });

  /**
   * Hands the document up and clears the unsaved mark only once the save lands: a save that fails
   * says why in the row the editor's other notes use, and leaves the strokes and the mark as they
   * are, so nothing painted is lost and Save can be pressed again. `then` runs after a save that
   * landed: the prompt's Save carries the leave out.
   */
  const save = async (then?: () => void) => {
    if (!onSave) return;
    edited();
    setSaving(true);
    let landed = false;
    try {
      // The light's writes land first: the document saved is the one the light shows.
      await order.settle();
      const sent = editor.savePoint();
      const after = await onSave(sent.document);
      setSaveProblem(null);
      sent.mark();
      // Only what the saved document holds is settled. The first LED and direction are light
      // properties it does not carry, so a record that changed them stays, and stays unsaved.
      await order.clear(sent.document.built_on.arrangement);
      // An edit made while the write was out stays here, unsaved, and nothing closes over it.
      landed = !sent.changed() && after?.() !== false;
      if (!landed) {
        pendingLeave.current = false;
        cancelNavigation();
        // Said only where the save would have left or closed something.
        if (after || then) notify(STAYED_OPEN);
      }
    } catch (error) {
      // The save failed, so the editor is not leaving after all.
      pendingLeave.current = false;
      // The prompt's Save failed: what it would have left for is dropped with the prompt.
      if (then) cancelNavigation();
      setSaveProblem(caught(error));
    }
    setSaving(false);
    if (landed) then?.();
  };

  /** A restore of the light is running: a second leave press must not start it twice. */
  const restoringLeave = useRef(false);

  /**
   * Carries out the leave the prompt was asked about, as it was asked: a Back the guard caught is
   * not the same leave as the Cancel key pressed afterwards.
   *
   * The guard's entry is a copy of the editor's on top of it. A leave takes it back first, then
   * closes or navigates from the editor's own entry:
   *   - a rail link's page change is a push, which drops the copy; from the editor's own page it
   *     replaces the editor's entry, so one Back goes to the page the person came from, and the
   *     copy stays ahead of the new page, inert;
   *   - a Cancel, or a Back with no page of the app behind, replaces the editor's entry with the
   *     effects page, and the copy stays ahead of it (a browser cannot delete a forward entry);
   *   - a Back with a page behind goes to that page, and both entries stay ahead of it: the copy,
   *     and the editor's own, which is marked on the way past.
   * Both leftovers carry the guard's state key, and `PatternEditorPage` opens no editor for an
   * entry that has it: a Forward onto one lands on the effects page.
   */
  const leaveNow = (reason: LeaveReason) => {
    setStopped(null);
    pendingLeave.current = true;
    allowBack();
    if (reason === "back" && openedInApp.current) {
      // Back goes past the guard's entry and past the page itself, one page in all. The editor's
      // own entry stays ahead of the page the person lands on, so it is marked spent on the way.
      dropSentinel(() => {
        window.history.replaceState(
          { ...(window.history.state ?? {}), [PATTERN_GUARD]: PATTERN_ENTRY_SPENT },
          "",
          window.location.href,
        );
        window.history.back();
      });
      return;
    }
    // A rail link the shell held is the page change that goes now. A Back with no page of the
    // app behind the editor closes onto the page the Cancel key goes to, not out of the document.
    if (reason !== "back" && hasPendingNavigation()) {
      dropSentinel(() => continueNavigation({ replace: ownsEntry }));
      return;
    }
    dropSentinel(() => onCancel?.());
  };

  /**
   * Puts the light back, then carries out the leave (#740). Cancel, Discard, Back and a rail link
   * all run this one restore; the editor going away runs the record's own. A restore that failed
   * keeps the editor open with its reason in the note row, a retry and a way to leave anyway
   * (#889: otherwise a window could not close while the daemon is down); a field another window
   * changed is named there too.
   */
  const goAfterLeave = (reason: LeaveReason) => {
    if (restoringLeave.current) return;
    restoringLeave.current = true;
    setStopped(null);
    setOrderNote(null);
    const chosenAt = edits.current;
    void order.restore().then((result) => {
      restoringLeave.current = false;
      if (result.outcome !== "failed" && result.changed.length === 0) {
        leaveNow(reason);
        return;
      }
      pendingLeave.current = false;
      if (result.changed.length > 0) {
        setOrderNote(
          `${result.changed.join("; ")} ${result.changed.length === 1 ? "was" : "were"} changed elsewhere, so ${
            result.changed.length === 1 ? "it was" : "they were"
          } left alone`,
        );
      }
      // Editing went on while the restore was out: the leave that was chosen is not stopped, it is
      // over.
      if (chosenAt !== edits.current) cancelNavigation();
      else setStopped(reason);
    });
  };

  /** The retry of a restore that failed: the same leave again. */
  const retryLeave = () => goAfterLeave(stoppedRef.current ?? "close");
  /** Leave with the light as it is: a field another window changed, or a restore that failed. */
  const leaveAnyway = () => leaveNow(stoppedRef.current ?? "close");

  /** Keep editing: the prompt closes, the held page change is dropped, and the strokes stay. */
  const keepEditing = () => {
    edited();
    setLeaving(false);
    cancelNavigation();
  };

  /** Discard: the strokes go, and the leave happens. */
  const discardLeave = () => {
    const reason = leaving || "close";
    setLeaving(false);
    // Discarded is discarded: an older failure does not stand in front of what happens now.
    setSaveProblem(null);
    setShapeProblem(null);
    setStopped(null);
    goAfterLeave(reason);
  };

  /** Save: the pattern is saved, and the leave happens once the save has landed. */
  const saveLeave = () => {
    const reason = leaving || "close";
    setLeaving(false);
    // Not an edit that ends the leave just asked for: `save` must not drop its page change.
    setStopped(null);
    pendingLeave.current = true;
    void save(() => goAfterLeave(reason));
  };

  /** The Cancel key: with strokes or a light change to lose, it asks first. */
  const cancel = () => {
    if (dirty) {
      setLeaving("close");
      return;
    }
    onCancel?.();
  };

  // The name field outside the editor reaches the same guarded Cancel, never the raw close:
  // its Escape stops propagation, so the editor would never hear it otherwise (#928).
  useImperativeHandle(
    ref,
    () => ({
      requestLeave: () => {
        if (dirty) setLeaving("close");
        else onCancel?.();
      },
    }),
    [dirty, onCancel],
  );

  // The prompt takes focus when it opens, keeps Tab inside it, and gives the focus back when it
  // closes.
  useEffect(() => {
    if (leaving) {
      const active = document.activeElement;
      opener.current = active instanceof HTMLElement && active !== document.body ? active : null;
      promptRef.current?.querySelector<HTMLElement>(FOCUSABLE)?.focus();
      return;
    }
    const back = opener.current;
    opener.current = null;
    if (back?.isConnected) back.focus();
  }, [leaving]);

  useFocusTrap({ panelRef: promptRef, onEscape: keepEditing, capture: false, enabled: leaving !== false });

  return (
    <>
    <section className={s.editor} aria-label={`${name}, a pattern`}>
      <header className={s.head}>
        <div className={s.who}>
          <h2 className={s.name}>{name}</h2>
          <span className={s.kind}>{kindWords(editor.builtOn)}</span>
        </div>
        <ShapePicker
          label={`What ${light ? light.label : name} is`}
          value={editor.builtOn.arrangement}
          shapes={shapesOf(editor.builtOn, zone)}
          disabled={orderLocked}
          onChange={(shape) => void chooseShape(shape)}
        />
        {choosable.length > 1 && (
          <Select
            label="Which light the shape change writes to"
            value={light?.light.id ?? ""}
            options={choosable.map((l) => ({ value: l.light.id, label: lightLabel(l, choosable) }))}
            disabled={orderLocked}
            onChange={setChosenId}
          />
        )}
        <div className={s.tally}>
          {/* As wide as the total's digits, so the count never resizes its own box. */}
          <span className={s.figure} style={{ minWidth: `${String(leds).length}ch` }}>
            {lit}
          </span>
          <span className={s.tallyWords}>
            of {leds} on
          </span>
          <span className={s.dirtyMark} data-on={dirty ? "true" : "false"} aria-hidden="true" />
          {/* The dot's LED, and beside it the word: a 5 px colour change alone is not a state a
              person can read (#741). The word keeps its room so the head never moves. */}
          <span className={s.dirtyWords}>
            {dirty ? (
              <>
                <span className={s.dirtyLong}>Unsaved changes</span>
              </>
            ) : null}
          </span>
          {!dirty && <span className="sr-only">No unsaved changes</span>}
        </div>
        <div className={s.headKeys}>
          {onCancel && (
            <Button variant="ghost" icon={<X size={14} weight="bold" aria-hidden="true" />} onClick={cancel}>
              Close
            </Button>
          )}
          {onSave && (
            <Button
              variant="primary"
              busy={saving}
              icon={<FloppyDisk size={14} weight="bold" aria-hidden="true" />}
              onClick={() => void save()}
            >
              Save
            </Button>
          )}
        </div>
      </header>

      {/* The daemon's own sentence (no device of this kind, another window has the lights), a
          save or restore that did not land, or why the preview cannot play. The row keeps its
          height either way, so the device never moves when a sentence arrives. */}
      <div className={s.noteRow} role="status">
        {failure !== null ? (
          <ErrorState compact className={s.problem} error={failure} />
        ) : (
          <>
            {line !== null && <span className={s.note}>{line}</span>}
            {/* The disabled Play key says why here too: a disabled key takes no hover, and a
                touch screen has none (#738). */}
            {cannotPlay !== null && <span className={s.note}>{cannotPlay}</span>}
            {/* The shape and LED-order keys write the light at once, unlike the colours beside
                them, which wait for Save (#740). While a leave puts the light back or a save
                settles it, they wait. */}
            {order.restoring ? (
              <span className={s.note}>
                <WaitMark busy label="Putting the light back" /> Putting the light back
              </span>
            ) : saving ? (
              <span className={s.note}>
                <WaitMark busy label="Saving the pattern" /> Saving the pattern
              </span>
            ) : (
              light !== null && <span className={s.note}>Shape and LED order change the light at once.</span>
            )}
          </>
        )}
        {(stopped !== null || order.problem !== null) && !order.restoring && (
          <Chip
            label="Try putting the light back again"
            testId="led-order-retry"
            // With no leave stopped it is Put it back that failed, and trying again leaves nothing.
            onClick={stopped !== null ? retryLeave : () => void order.putBack()}
          >
            <span className={s.keyWord}>Try again</span>
          </Chip>
        )}
        {stopped !== null && !order.restoring && (
          <Chip label="Leave anyway" testId="led-order-leave-anyway" onClick={leaveAnyway}>
            <span className={s.keyWord}>Leave anyway</span>
          </Chip>
        )}
        {order.offer.length > 0 && (
          <>
            <span className={s.note}>
              {order.offer.map((entry) => entry.label).join(", ")}{" "}
              {order.offer.length === 1 ? "has" : "have"} the LED order from before the window closed.
            </span>
            <Chip label="Put the LED order back" testId="led-order-put-back" onClick={() => void order.putBack()}>
              <span className={s.keyWord}>Put it back</span>
            </Chip>
            <Chip label="Keep the LED order" testId="led-order-keep" onClick={order.keep}>
              <span className={s.keyWord}>Keep it</span>
            </Chip>
          </>
        )}
        {order.elsewhere.length > 0 && (
          <span className={s.note}>
            {order.elsewhere.join(", ")} changed elsewhere, so it was left alone.
          </span>
        )}
        {orderNote !== null && <span className={s.note}>{orderNote}.</span>}
      </div>

      <div className={s.stage}>
        <DotCanvas
          builtOn={editor.builtOn}
          colours={editor.colours}
          spin={spinOf(editor.motion)}
          play={play}
          playClock={lightsClock}
          label={`${name}, ${kindWords(editor.builtOn)}`}
          onBegin={editor.beginStroke}
          onStroke={editor.stroke}
          onEnd={editor.endStroke}
          ledOrder={(dots, box) => (
            <div className={s.ledOrderOverlay}>
              <LedOrderControl
                ledCount={lightLeds}
                firstLed={firstLed}
                reversed={reversed}
                ring={editor.builtOn.arrangement === "ring"}
                label={name}
                width={Math.max(1, box.width)}
                height={Math.max(1, box.height)}
                dots={dots}
                disabled={orderLocked}
                onFirstLed={(led) => void setFirstLed(led)}
                barClassName={s.orderStepper}
                barLabel="LED order, applied to the light at once"
                barStart={
                  <>
                    {/* The two LED-order keys and the stepper, one group at the right end of the
                        stage's top band (`.orderStepper`): the notch says where the run starts,
                        these say which way it goes and light that LED on the device. They write
                        the light at once, as the note row says (#740). In the band above the
                        surface no key lies over a dot, and the thumb keeps clear of the keys —
                        inside the ring on a ring, on the surface beside its LED on a line. */}
                    <Chip
                      icon={<Crosshair size={14} weight="bold" aria-hidden="true" />}
                      label={`Find LED ${firstLed + 1}`}
                      title="Light the first LED on the device"
                      testId="led-order-identify"
                      disabled={orderLocked || noFind !== null}
                      onClick={() => identifyFirst(firstLed)}
                    >
                      <span className={s.keyWord}>Find LED {firstLed + 1}</span>
                    </Chip>
                    <Chip
                      icon={<ArrowsLeftRight size={14} weight="bold" aria-hidden="true" />}
                      label="Reverse"
                      title="Run the LEDs the other way round"
                      testId="led-order-direction"
                      pressed={reversed}
                      disabled={orderLocked}
                      onClick={() => void setReversed(!reversed)}
                    >
                      <span className={s.keyWord}>Reverse</span>
                    </Chip>
                    {noFind && <span className="mute">{noFind}</span>}
                  </>
                }
              />
            </div>
          )}
          overlay={
            editor.tool === "gradient" && editor.gradient ? (
              <GradientStops
                builtOn={editor.builtOn}
                state={editor.gradient}
                onSelect={editor.selectStop}
                onMove={editor.moveStop}
                onBegin={editor.beginStopDrag}
                onEnd={editor.endStopDrag}
              />
            ) : null
          }
        />
      </div>

      <MotionControl
        motion={editor.motion}
        onMotion={editor.setMotion}
        onBegin={editor.beginMotionDrag}
        onEnd={editor.endMotionDrag}
      />

      <FrameStrip
        builtOn={editor.builtOn}
        frames={editor.frames}
        selected={editor.selected}
        loop={editor.loop}
        fps={editor.fps}
        playing={playingFrames}
        cannotPlay={cannotPlay}
        onSelect={editor.selectFrame}
        onAdd={editor.addFrame}
        onDuplicate={editor.duplicateFrame}
        onDelete={editor.deleteFrame}
        onMove={editor.moveFrame}
        onHold={editor.setHold}
        onTransition={editor.setTransition}
        onLoop={editor.setLoop}
        onFps={editor.applyFps}
        onPlay={() => setPlaying((on) => !on)}
      />

      <PatternTools
        tool={editor.tool}
        colour={editor.colour}
        // Undo and Redo of a shape or LED-order step write the light: while a save or a restore
        // owns the lights, they wait like the LED-order keys (#740).
        canUndo={editor.canUndo && !orderLocked}
        canRedo={editor.canRedo && !orderLocked}
        undoLabel={editor.undoLabel}
        redoLabel={editor.redoLabel}
        gradient={editor.gradient}
        onTool={editor.setTool}
        onColour={editor.setColour}
        onColourCommit={editor.endColourDrag}
        onFillAll={editor.fillAll}
        onUndo={() => {
          edited();
          editor.undo();
        }}
        onRedo={() => {
          edited();
          editor.redo();
        }}
        onWrap={editor.setWrap}
        onAddStop={editor.addStop}
        onRemoveStop={() => editor.gradient && editor.removeStop(editor.gradient.selected)}
      />
    </section>

    {leaving && (
      <LeavePrompt
        promptRef={promptRef}
        saveState={saving ? "saving" : "idle"}
        subject="pattern"
        onKeepEditing={keepEditing}
        onDiscard={discardLeave}
        onSave={saveLeave}
      />
    )}
    </>
  );
}

/** A light's fields in words, for a note: "ring, first LED 4, backwards". */
function describeFields(fields: LightFields): string {
  const words: string[] = [];
  if (fields.arrangement !== undefined) words.push(fields.arrangement);
  if (fields.first_led !== undefined) words.push(`first LED ${fields.first_led + 1}`);
  if (fields.reversed !== undefined) words.push(fields.reversed ? "backwards" : "forwards");
  return words.join(", ");
}

/** A chooser row: two lights can share a label (two DRAM sticks), so number the duplicates. */function lightLabel(view: LightView, all: LightView[]): string {
  const base = view.label || view.light.id;
  const peers = all.filter((l) => (l.label || l.light.id) === base);
  return peers.length > 1 ? `${base} (${peers.indexOf(view) + 1})` : base;
}

/** 16 random hex characters, for one editor's draft epoch. */
function newEpoch(): string {
  const bytes = new Uint8Array(8);
  if (typeof globalThis.crypto?.getRandomValues === "function") globalThis.crypto.getRandomValues(bytes);
  else for (let i = 0; i < bytes.length; i++) bytes[i] = Math.floor(Math.random() * 256);
  return [...bytes].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}
