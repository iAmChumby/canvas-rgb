"use client";

// The Effects inspector in edit mode (issue #2, D2.2 to D2.5): the source of an `html:` effect
// beside the daemon's live preview of it, with Save through the import route, a draft on the
// real lights while the editor is open, and the property controls read from the preview's own
// schema. Nothing here writes an effect file except Save, and saving ends the draft.

import { cutFocus } from "@/components/AppTooltip";
import { useCallback, useEffect, useImperativeHandle, useMemo, useRef, useState, type Ref } from "react";
import {
  ArrowCounterClockwise,
  Code,
  FloppyDisk,
  Lightbulb,
  Pause,
  Play,
  Warning,
  X,
} from "@phosphor-icons/react";
import { Button, IconButton } from "@/components/Button";
import { Chip } from "@/components/Chip";
import { LoopPreview } from "@/components/LoopPreview";
import { Mnemonic } from "@/components/Mnemonic";
import { NameField } from "@/components/NameField";
import { Panel, StateDot } from "@/components/Panel";
import { useAccessKeys } from "@/lib/useAccessKeys";
import { useAltHeld } from "@/lib/useAltHeld";
import { useFocusTrap } from "@/components/useFocusTrap";
import { PropertyControls, type Values } from "@/views/PropertyControls";
import { EffectCode } from "@/views/effects/EffectCode";
import { StackSession, newEpoch } from "@/views/effects/stackDraft";
import { fileNameForName, fileStem, slugOf, titleOf, withTitle } from "@/views/effects/blankEffect";
import { api } from "@/lib/endpoints";
import { ApiFailure, caught, inContext, type Failure } from "@/lib/errors";
import { cancelNavigation, continueNavigation, setNavigationGuard } from "@/lib/navigationGuard";
import { STAYED_OPEN } from "@/lib/useLeaveGuard";
import { closeAfter } from "@/lib/windowClose";
import { notify } from "@/components/Notify";
import { removeLocal, removeSession, storeLocal, storeSession } from "@/lib/storage";
import { matchingPreset } from "@/lib/presetMatch";
import { issueWithFileLine, mapScriptError, scriptIndexOf, scriptLoadErrorOf, sourceLineOf } from "@/lib/effectSource";
import { refreshAll, useServiceReturn, useSnap } from "@/lib/store";
import styles from "./EffectEditor.module.css";
import { thumbFromBase64, type Thumb } from "@/lib/thumbs";
import type { DraftStatus } from "@/proto/DraftStatus";
import type { EffectError } from "@/proto/EffectError";
import type { EffectPreviewResponse } from "@/proto/EffectPreviewResponse";
import type { Preset } from "@/proto/Preset";
import type { PropKind } from "@/proto/PropKind";
import type { PropertySchema } from "@/proto/PropertySchema";
import type { Props } from "@/proto/props";
import type { PropValue } from "@/proto/PropValue";
import { ErrorState } from "@/components/ErrorState";

/** Sent this long after the last keystroke (D2.4). */
const PREVIEW_DEBOUNCE_MS = 400;

/**
 * The longest the editor waits for the daemon's own "try again later" before it tries again
 * (issue #97). The daemon's contract is one second, and a render takes at most thirty: a cap
 * that keeps the retry inside one render cycle. Without it a wrong, an abusive or a future
 * `Retry-After` header would leave the user in "busy" for an hour, and **Try again** already
 * offers a way out.
 */
const MAX_PREVIEW_RETRY_MS = 30_000;

/** Used when the daemon's own status leaves the timings out. */
const HEARTBEAT_FALLBACK_MS = 5_000;
const LEASE_FALLBACK_MS = 15_000;

/** How long after the last keystroke the editor keeps the draft, so a crash loses at most that. */
const DRAFT_KEEP_MS = 500;

/** The code kept from an earlier open, and the time it was kept. */
type KeptDraft = { source: string; at: number };

/** One stored draft per effect; a file never saved shares the key "new". */
function keptKey(id: string | null): string {
  return `canvas-rgb.effect-draft.${id ?? "new"}`;
}

/** The kept draft under a key, or null when there is none or it cannot be read. */
function readKept(key: string): KeptDraft | null {
  try {
    const raw = window.localStorage.getItem(key);
    if (!raw) return null;
    const kept = JSON.parse(raw) as Partial<KeptDraft>;
    if (typeof kept.source !== "string" || typeof kept.at !== "number") return null;
    return { source: kept.source, at: kept.at };
  } catch {
    return null;
  }
}

/** When the code an editor kept for `id` and never saved was written, "14:32"; null for none. */
export function unsavedCodeAt(id: string, saved: string): string | null {
  const kept = readKept(keptKey(id));
  return kept && kept.source !== saved ? clockOf(kept.at) : null;
}

/** The time of day a kept draft was written, "14:32". */
function clockOf(at: number): string {
  return new Date(at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
}

/** Where the show/hide-code choice is remembered. */
const CODE_KEY = "canvas-rgb.effect-editor.code.wide";

/** The remembered show/hide-code choice, or null when none is stored. */
function readCodeChoice(): boolean | null {
  try {
    const stored = window.localStorage.getItem(CODE_KEY);
    if (stored === "shown") return true;
    if (stored === "hidden") return false;
  } catch {
    // A refused read leaves the default.
  }
  return null;
}

/** What the preview is doing, in the order a keystroke takes it. */
type PreviewState = "idle" | "rendering" | "ok" | "error" | "busy";

/** What the draft on the lights is doing. */
type DraftState = "off" | "starting" | "running" | "expiring" | "restoring" | "restore-error";

export interface EditorTarget {
  /** The effect being edited, or null for a file that has never been saved. */
  id: string | null;
  name: string;
  fileName: string;
  source: string;
  /** The values the effect runs with now; a new file starts empty. */
  props: Props;
  /** The loaded schema, for the presets and the starting values. Null for a new file. */
  schema: PropertySchema | null;
  presets: Preset[];
  userPresets: Preset[];
}

/** The saving end: the saved effect, and why it did not start when that happened. */
export type SavedEffect = { id: string; name: string; startError: Failure | null };

export type EffectEditorHandle = { requestLeave: () => void };

/**
 * The effect editor. The page keeps the target (what is open) and swaps the inspector for this;
 * the draft, the preview, the save and the unsaved prompt all belong to the editor, because they
 * must end when the editor does. `ref.requestLeave` is how the sheet's Back reaches the prompt.
 */
export function EffectEditor({
  target,
  onClose,
  onSaved,
  ref,
}: {
  target: EditorTarget;
  onClose: () => void;
  onSaved: (saved: SavedEffect) => void;
  ref?: Ref<EffectEditorHandle>;
}) {
  const [source, setSource] = useState(target.source);
  const [savedSource, setSavedSource] = useState(target.source);
  const [fileName] = useState(target.fileName);
  // A new effect's one name as typed in its field (#731): the code's <title> is the field's
  // value while there is one, and this holds what was typed when the code has no title yet,
  // so Save can insert one from the field instead of losing the typing.
  const [typedName, setTypedName] = useState("");
  const [values, setValues] = useState<Values>(target.props);
  // The values the effect starts from on disk: a change in the panel is unsaved work too.
  const [savedValues, setSavedValues] = useState<Values>(target.props);
  // The draft this effect left behind, offered back when it differs from the file on disk.
  const draftKey = keptKey(target.id);
  const [recoverable, setRecoverable] = useState<KeptDraft | null>(() => {
    const kept = readKept(draftKey);
    return kept && kept.source !== target.source ? kept : null;
  });
  // The last show/hide-code choice; the stored choice, else shown, before any choice is made.
  const [codeChoice, setCodeChoice] = useState<boolean | null>(null);
  const showCode = codeChoice ?? (readCodeChoice() ?? true);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState<Failure | null>(null);
  // A new file whose name is taken: the same replace prompt the import uses, said as "file
  // exists" so it is not mistaken for the preset conflict.
  const [clash, setClash] = useState<string | null>(null);
  // The file name in the clash prompt, editable there (#731): another window may have taken
  // the derived name, so the prompt offers a different file name beside replacing.
  const [clashFileName, setClashFileName] = useState("");
  const [leaving, setLeaving] = useState(false);
  // The line an error row was asked to show, and the line a new error is brought into view on.
  const [focus, setFocus] = useState<{ line: number; nonce: number } | null>(null);
  const [reveal, setReveal] = useState<{ line: number; nonce: number } | null>(null);

  const [preview, setPreview] = useState<EffectPreviewResponse | null>(null);
  // The last render with no errors: its loop, the daemon's hash of the exact source, and the
  // source text itself, so a later failure can say whether the loop still matches the draft.
  const [lastGood, setLastGood] = useState<{ thumb: Thumb; hash: string; source: string } | null>(null);
  const [previewState, setPreviewState] = useState<PreviewState>("idle");
  /** The person stopped the preview loop: it keeps one frame and runs no timer. */
  const [previewPaused, setPreviewPaused] = useState(false);
  const [previewError, setPreviewError] = useState<Failure | null>(null);
  // A 422 load/syntax error from the preview route carries its script line/column (#927).
  const [loadError, setLoadError] = useState<EffectError | null>(null);

  const [draft, setDraft] = useState<DraftStatus | null>(null);
  const [draftState, setDraftState] = useState<DraftState>("off");
  const [draftError, setDraftError] = useState<Failure | null>(null);
  const [draftNote, setDraftNote] = useState<string | null>(null);
  const [expiresIn, setExpiresIn] = useState(0);

  // Saving writes both the code and the panel's values, so both are what "unsaved" means.
  const dirty = source !== savedSource || !sameValues(values, savedValues);
  const isNew = target.id === null;
  // One name for a new effect (#731): the field shows the code's <title>, and editing that
  // line in the code updates the field because the field reads it from the source. What was
  // typed in the field stands in while the code has no title yet.
  const codeTitle = titleOf(source);
  const shownName = codeTitle || typedName;
  const name = isNew ? shownName || (preview?.schema.name ?? target.name) : (preview?.schema.name ?? target.name);
  const schema = preview?.schema ?? target.schema;
  const defs = schema?.properties ?? [];

  // Saving never starts the effect on groups that do not play it: it reloads the saved file only
  // on the groups of the active scene that already play this effect. The line under the keys
  // names those groups, or says the file is written without starting it anywhere.
  const scenes = useSnap((s) => s.scenes);
  // The library this editor already holds, for the free file name a new effect derives (#731).
  const library = useSnap((s) => s.effects);
  const takenIds = (library ?? []).map((effect) => effect.id);
  // The file a new effect was written to, when the editor stayed open after its first Save.
  const [ownFile, setOwnFile] = useState<string | null>(null);
  const derivedFileName = isNew
    ? (ownFile ?? fileNameForName(shownName || fileStem(target.fileName), takenIds))
    : fileName;
  const activeScene = scenes?.scenes.find((scene) => scene.id === scenes.active) ?? null;
  const groupsPlaying = (id: string | null) =>
    id === null
      ? []
      : (activeScene?.groups ?? []).filter((g) => g.plays.type === "effect" && g.plays.effect === id);
  const playingNow = groupsPlaying(target.id).map((g) => g.name);
  const saveScope =
    playingNow.length > 0
      ? `Save writes the file and reloads it on ${playingNow.join(", ")}.`
      : "Save writes the file and does not start it on any group.";

  // Async work reads these, never the closed-over state.
  const sourceRef = useRef(source);
  const valuesRef = useRef(values);
  const mounted = useRef(true);
  const draftOn = useRef(false);
  // This window's draft session (#917): every beat carries its epoch and sequence, so the
  // daemon orders two windows by who wrote last. The session is the stack builder's own.
  const draftSession = useRef(new StackSession(newEpoch()));
  /** This window's epoch has been sent or adopted: a Stop carries it, so it ends nothing of another window's. */
  const draftEpochSent = useRef(false);
  /** The newest draft request sent by this window (#917 round 2): every PUT and Stop takes the
   * next number, and an answer carrying an older number is ignored outright, so a slow build
   * cannot speak over a Stop or a preset pressed after it. */
  const draftRequest = useRef(0);
  /** The effect this editor is editing, as the key its draft epoch is kept under in session storage. */
  const draftKeyRef = useRef(target.id ?? target.fileName);
  /** The person stopped this editor's draft before the opening read landed: adopt nothing after it. */
  const adoptCancelled = useRef(false);
  const beatTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const heartbeatMs = useRef(HEARTBEAT_FALLBACK_MS);
  const leaseMs = useRef(LEASE_FALLBACK_MS);
  const lastBeatAt = useRef(0);
  const previewTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const retryTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  // The preview that is out now, so a newer one can end it: a render nobody waits for any more
  // is work the daemon should not do (issue #97).
  const previewAbort = useRef<AbortController | null>(null);
  const requestSeq = useRef(0);
  const firstPreview = useRef(true);
  const restoreStarted = useRef(false);
  /** The restore poll's next ask, and the run it belongs to: a beat that lands again, a Stop or
   *  leaving ends the run, so a leftover ask cannot report a recovered draft as stuck (A-116). */
  const restoreTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const restoreGen = useRef(0);
  const revealedLine = useRef<number | null>(null);
  // The browser's Back/Forward and a held in-app page change are two different asks: the first
  // is answered by going back past the guard entry, the second by running the held navigation.
  const backAsked = useRef(false);
  const allowBack = useRef(false);
  const sentinelPushed = useRef(false);
  // A Save whose activate failed and whose draft could not be stopped: the result waits for
  // the Retry that ends the draft before the editor closes.
  const pendingSaved = useRef<SavedEffect | null>(null);
  // The clash prompt's Replace finishes the save that was asked for: it plays only if that one did.
  const clashPlay = useRef(true);
  // The file name this editor has already written. A retry of its own save replaces that file
  // without asking: the prompt is for somebody else's file.
  const written = useRef<string | null>(null);
  /** What the last Save sent. */
  const sent = useRef({ source: target.source, values: target.props });
  const previewRef = useRef<(retried?: boolean) => Promise<void>>(async () => {});
  // Alt+letter access keys (#723, AK-25): the letters underline while Alt is held. Each
  // surface owns its own keys, and only the open one answers: a prompt over the toolbar stops
  // the toolbar's keys.
  const alt = useAltHeld();
  const toolbarRef = useRef<HTMLDivElement>(null);
  const leaveRef = useRef<HTMLDivElement>(null);
  const clashRef = useRef<HTMLDivElement>(null);
  useAccessKeys(toolbarRef, { enabled: !leaving && clash === null });
  useAccessKeys(leaveRef, { enabled: leaving });
  useAccessKeys(clashRef, { enabled: clash !== null });

  const keepEditing = useCallback(() => {
    setLeaving(false);
    backAsked.current = false;
    cancelNavigation();
  }, []);
  // The save prompt is a modal on every width (#930 A-118): it takes the keyboard when it opens,
  // Tab stays inside it, Escape is Keep editing, and closing gives the keyboard back to whatever
  // opened it. Without the trap, Tab walked into the page behind and Escape did nothing.
  useFocusTrap({ panelRef: leaveRef, enabled: leaving, onEscape: keepEditing });

  useEffect(() => {
    sourceRef.current = source;
  }, [source]);
  useEffect(() => {
    valuesRef.current = values;
  }, [values]);
  useEffect(() => {
    draftKeyRef.current = target.id ?? target.fileName;
  }, [target.id, target.fileName]);

  const setCodeVisible = useCallback((next: boolean) => {
    setCodeChoice(next);
    try {
      storeLocal(CODE_KEY, next ? "shown" : "hidden");
    } catch {
      // A refused write keeps the choice for this open only.
    }
  }, []);

  // The code is kept as it is typed, so a crash, a kill or a power cut loses at most the last
  // few keystrokes instead of the whole draft (#740). It is cleared when it equals the file on
  // disk, which is the state Save and Revert leave, and when the person discards it. A kept
  // draft that is being offered back is not cleared before the person answers.
  useEffect(() => {
    if (source === savedSource) {
      if (!recoverable) removeLocal(draftKey);
      return;
    }
    const timer = setTimeout(() => {
      try {
        storeLocal(draftKey, JSON.stringify({ source, at: Date.now() } satisfies KeptDraft));
      } catch {
        // A refused write costs the crash protection, never the editing.
      }
    }, DRAFT_KEEP_MS);
    return () => clearTimeout(timer);
  }, [source, savedSource, draftKey, recoverable]);

  // Unsaved code is never dropped by an in-app page change: the shell asks this guard first,
  // and the same Save / Discard / Keep editing prompt answers it. Registered only while there
  // is something to lose.
  useEffect(() => {
    if (!dirty) {
      setNavigationGuard(null);
      // A guard entry that was never used is taken back, so one Back still leaves the page.
      // A leave that came from the browser's Back already holds that step: goAfterLeave goes
      // back past the guard entry, so taking it back here too lands one page too far (#928).
      if (sentinelPushed.current) {
        sentinelPushed.current = false;
        if (!backAsked.current) window.history.back();
      }
      return;
    }
    setNavigationGuard(() => {
      backAsked.current = false;
      setLeaving(true);
      return false;
    });
    // The browser's own Back and Forward belong to the router, not the shell. One extra history
    // entry at this page's own URL catches them: Back lands on the same page, this handler puts
    // the entry back, and the prompt asks. Discard then goes back twice: past the guard entry
    // and past the page itself.
    const onPop = () => {
      if (allowBack.current) return;
      window.history.pushState({ canvasRgbEditor: "guard" }, "", window.location.href);
      sentinelPushed.current = true;
      backAsked.current = true;
      setLeaving(true);
    };
    window.history.pushState({ canvasRgbEditor: "guard" }, "", window.location.href);
    sentinelPushed.current = true;
    window.addEventListener("popstate", onPop);
    return () => {
      window.removeEventListener("popstate", onPop);
      setNavigationGuard(null);
    };
  }, [dirty]);

  // Reloading or closing the window is the browser's own navigation: it asks in its words.
  useEffect(() => {
    if (!dirty) return;
    const warn = (event: BeforeUnloadEvent) => {
      event.preventDefault();
      event.returnValue = "";
    };
    window.addEventListener("beforeunload", warn);
    return () => window.removeEventListener("beforeunload", warn);
  }, [dirty]);

  // ---- preview (D2.4) ----------------------------------------------------------------

  const runPreview = useCallback(async (retried = false) => {
    // One retry waits at a time (issue #97): a run that starts now takes the place of the retry
    // that was waiting, instead of leaving it to fire as well.
    if (retryTimer.current) {
      clearTimeout(retryTimer.current);
      retryTimer.current = null;
    }
    // A preview that is still out when a new one starts is no longer wanted: it is let go of, so
    // the daemon stops rendering a draft nobody is waiting for.
    previewAbort.current?.abort();
    const ctl = new AbortController();
    previewAbort.current = ctl;
    const seq = ++requestSeq.current;
    setPreviewState("rendering");
    setPreviewError(null);
    setLoadError(null);
    const sent = sourceRef.current;
    try {
      const answer = await api.previewEffect(
        {
          html: sent,
          props: { ...valuesRef.current },
        },
        { signal: ctl.signal },
      );
      if (!mounted.current || seq !== requestSeq.current) return;
      setPreview(answer);
      setLoadError(null);
      if (answer.errors.length === 0) {
        const thumb = thumbFromBase64(answer.thumbnail);
        if (thumb) setLastGood({ thumb, hash: answer.source_hash, source: sent });
        setPreviewState("ok");
        revealedLine.current = null;
      } else {
        setPreviewState("error");
        // A new first error is brought into view, so the gutter mark is not a scroll away. The
        // same error on every beat never moves the view the typing is in.
        const first = answer.errors.find((error) => error.line !== undefined);
        if (first?.line !== undefined) {
          const line = sourceLineOf(sent, first.line, scriptIndexOf(first.message));
          if (line !== revealedLine.current) {
            revealedLine.current = line;
            setReveal((before) => ({ line, nonce: (before?.nonce ?? 0) + 1 }));
          }
        }
      }
    } catch (e) {
      if (!mounted.current || seq !== requestSeq.current) return;
      // An abort is not an error: the request was let go of on purpose, and nothing is wrong.
      if (ctl.signal.aborted || (e instanceof DOMException && e.name === "AbortError")) return;
      if (e instanceof ApiFailure && e.status === 503) {
        setPreviewState("busy");
        // The daemon is rendering two previews: wait what it asks for and try once. A second
        // busy answer leaves the state up with Try again; a busy daemon is never polled. The wait
        // has a ceiling, so a wrong header cannot strand the user in "busy" (issue #97).
        if (!retried) {
          retryTimer.current = setTimeout(
            () => void previewRef.current(true),
            Math.min(e.retryAfterMs ?? 1_000, MAX_PREVIEW_RETRY_MS),
          );
        }
        return;
      }
      const load = scriptLoadErrorOf(sent, e);
      if (load) {
        setPreviewState("error");
        setLoadError(load.issue);
        if (load.fileLine !== revealedLine.current) {
          revealedLine.current = load.fileLine;
          setReveal((before) => ({ line: load.fileLine, nonce: (before?.nonce ?? 0) + 1 }));
        }
        return;
      }
      setPreviewState("error");
      setPreviewError(caught(e));
    }
  }, []);

  useEffect(() => {
    previewRef.current = runPreview;
  }, [runPreview]);

  const valuesKey = useMemo(
    () => JSON.stringify(Object.keys(values).sort().map((k) => [k, values[k]])),
    [values],
  );

  useEffect(() => {
    if (previewTimer.current) clearTimeout(previewTimer.current);
    const delay = firstPreview.current ? 0 : PREVIEW_DEBOUNCE_MS;
    firstPreview.current = false;
    previewTimer.current = setTimeout(() => void runPreview(), delay);
    return () => {
      if (previewTimer.current) clearTimeout(previewTimer.current);
    };
  }, [source, valuesKey, runPreview]);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      if (previewTimer.current) clearTimeout(previewTimer.current);
      if (retryTimer.current) clearTimeout(retryTimer.current);
      // A preview that is out is let go of: the editor is gone, and nobody waits for the answer.
      previewAbort.current?.abort();
      // An editor that goes away without the prompt being answered leaves no held page change.
      setNavigationGuard(null);
      cancelNavigation();
    };
  }, []);

  const responseThumb = useMemo(
    () => (preview ? thumbFromBase64(preview.thumbnail) : null),
    [preview],
  );
  // A failure that is not about the current source leaves the old loop on screen. Its
  // source_hash is what says which draft it is (D2.4), so it is shown with the stale label.
  const errors = useMemo(
    () => (loadError ? [loadError] : (preview?.errors ?? [])),
    [loadError, preview],
  );
  const warnings = preview?.warnings ?? [];
  const stale = previewState === "error" && lastGood !== null && lastGood.source !== source;
  const thumb = stale ? lastGood?.thumb ?? null : responseThumb ?? lastGood?.thumb ?? null;
  const liveNote =
    previewState === "rendering"
      ? "Rendering"
      : previewState === "busy"
        ? "Busy: two other previews are being drawn. Try again in a moment."
        : stale
          ? "Stale: last good render"
          : previewState === "error"
            ? errors.length > 0
              ? "Preview stopped: the code has an error"
              : "Preview stopped: the app's background service did not answer."
            : "Preview";

  // What a screen reader hears about the preview. "Rendering" is the transient state of every
  // keystroke, so it is announced only when it lasts; a finished render, a stale one and a
  // failure are announced as they land (#729).
  const [announcedNote, setAnnouncedNote] = useState("");
  useEffect(() => {
    // The state is set from a timer, never straight in the effect body: a quick render
    // clears the timer and announces nothing.
    const timer = setTimeout(
      () => setAnnouncedNote(liveNote === "Preview" ? "Preview updated" : liveNote),
      liveNote === "Rendering" ? 700 : 0,
    );
    return () => clearTimeout(timer);
  }, [liveNote]);

  const codeErrors = useMemo(
    () => errors.map((issue) => mapScriptError(source, issue)),
    [errors, source],
  );
  // ---- draft on the lights (D2.5) ----------------------------------------------------

  const beatRef = useRef<() => Promise<void>>(async () => {});

  const scheduleBeat = useCallback((ms: number) => {
    if (beatTimer.current) clearTimeout(beatTimer.current);
    beatTimer.current = setTimeout(() => void beatRef.current(), ms);
  }, []);

  /** Stops the restore poll and re-arms it: the next lease expiry may poll again (#918). */
  const cancelRestorePolling = useCallback(() => {
    restoreGen.current += 1;
    restoreStarted.current = false;
    if (restoreTimer.current) {
      clearTimeout(restoreTimer.current);
      restoreTimer.current = null;
    }
  }, []);

  /** Where this tab's draft epoch for this effect is kept, so a reload can tell its own draft from another window's (#917 round 2). */
  const epochStorageKey = useCallback(() => `canvas-rgb.effect-draft-epoch:${draftKeyRef.current}`, []);

  const forgetDraftEpoch = useCallback(() => {
    try {
      removeSession(epochStorageKey());
    } catch {
      // A refused write costs only the next open's adoption: this session still ends.
    }
  }, [epochStorageKey]);

  const applyStatus = useCallback(
    (status: DraftStatus) => {
      draftSession.current.observe(status);
      setDraft(status);
      heartbeatMs.current = status.heartbeat_ms || HEARTBEAT_FALLBACK_MS;
      leaseMs.current = status.lease_ms || LEASE_FALLBACK_MS;
      lastBeatAt.current = Date.now();
      cancelRestorePolling();
      // This tab now owns an epoch for this effect: keep it, so an open after a reload adopts
      // this draft and no other window's (#917 round 2).
      if (status.active && status.applied !== false && status.epoch) {
        try {
          storeSession(epochStorageKey(), status.epoch);
        } catch {
          // A refused write costs only the next open's adoption.
        }
      }
    },
    [cancelRestorePolling, epochStorageKey],
  );

  const beatBody = useCallback((props: Props) => {
    const { epoch, seq } = draftSession.current.next();
    draftEpochSent.current = true;
    const id = ++draftRequest.current;
    return { id, body: { html: sourceRef.current, props, epoch, seq } };
  }, []);

  /** The epoch a Stop sends, when this window has one to send; otherwise the legacy unconditional Stop. */
  const stopEpoch = useCallback(
    () => (draftEpochSent.current ? draftSession.current.epoch : undefined),
    [],
  );

  /** A PUT the daemon dropped (`applied: false`): another window owns the lights now, and this window's say ends. */
  const superseded = useCallback(() => {
    draftOn.current = false;
    cancelRestorePolling();
    if (beatTimer.current) clearTimeout(beatTimer.current);
    beatTimer.current = null;
    // The lost session is over: the next Try is a new session with a new epoch (#917 round 2),
    // and this tab no longer claims the draft that is running.
    draftSession.current = new StackSession(newEpoch());
    draftEpochSent.current = false;
    forgetDraftEpoch();
    setDraft(null);
    setDraftState("off");
    setDraftNote("Another window has the lights now; this window's edit was not put on the lights.");
  }, [cancelRestorePolling, forgetDraftEpoch]);

  const beat = useCallback(async () => {
    if (!draftOn.current) return;
    const { id, body } = beatBody({ ...valuesRef.current });
    try {
      const status = await api.putDraft(body);
      // An answer older than the newest request (a Stop, a preset, a newer beat) is ignored
      // outright (#917 round 2): with one window open it must never say another window has
      // the lights.
      if (!mounted.current || !draftOn.current || id !== draftRequest.current) return;
      applyStatus(status);
      restoreStarted.current = false;
      if (status.applied === false) {
        superseded();
        return;
      }
      setDraftState("running");
      setDraftError(null);
      scheduleBeat(status.heartbeat_ms || HEARTBEAT_FALLBACK_MS);
    } catch (e) {
      if (!mounted.current || !draftOn.current || id !== draftRequest.current) return;
      // One missed beat is survivable: the lease has three. The banner counts what is left.
      setDraftError(caught(e));
      // While the restore is watched there is nothing left to count: the banner keeps what it says.
      setDraftState((now) => (now === "restoring" ? now : "expiring"));
      scheduleBeat(heartbeatMs.current);
    }
  }, [applyStatus, beatBody, scheduleBeat, superseded]);

  useEffect(() => {
    beatRef.current = beat;
  }, [beat]);

  // The service answering again resends what it missed while it was away (#928): a preview that
  // stopped with its error, and a draft beat whose lease ran out in the outage.
  useServiceReturn(() => {
    if ((previewState === "error" && previewError) || previewState === "busy") void runPreview();
    if (draftOn.current) void beat();
  });

  const startDraft = async () => {
    setDraftState("starting");
    setDraftError(null);
    setDraftNote(null);
    restoreStarted.current = false;
    // Every Try is a new session (#917 round 2): a window that lost the lights takes them back
    // with a fresh epoch, never by beating on the epoch that was superseded. Only beats and
    // presets reuse the session a Try (or an adoption) established.
    draftSession.current = new StackSession(newEpoch());
    draftEpochSent.current = false;
    forgetDraftEpoch();
    const { id, body } = beatBody({ ...valuesRef.current });
    try {
      const status = await api.putDraft(body);
      if (!mounted.current || id !== draftRequest.current) return;
      applyStatus(status);
      if (status.applied === false) {
        superseded();
        return;
      }
      draftOn.current = true;
      setDraftState("running");
      scheduleBeat(status.heartbeat_ms || HEARTBEAT_FALLBACK_MS);
    } catch (e) {
      if (!mounted.current || id !== draftRequest.current) return;
      setDraftState("off");
      setDraftError(caught(e));
    }
  };

  const stopDraft = async () => {
    // A Stop before the opening read lands ends the adopting of whatever that read finds.
    adoptCancelled.current = true;
    // A Stop is the newest request (#917 round 2): a PUT still building answers into the void,
    // never over this Stop's answer.
    draftRequest.current += 1;
    draftOn.current = false;
    cancelRestorePolling();
    if (beatTimer.current) clearTimeout(beatTimer.current);
    beatTimer.current = null;
    setDraftState("restoring");
    setDraftError(null);
    try {
      const status = await api.deleteDraft(stopEpoch());
      if (!mounted.current) return;
      setDraft(null);
      setDraftState("off");
      if (status.applied === false) {
        // Another page owns the lights now: this Stop ended nothing, and saying it did would
        // be a lie, as the stack builder's Stop says it (#917).
        setDraftNote("Another window has the lights now; this window's Stop ended nothing.");
      } else {
        // This tab's draft is gone: it claims no epoch on the next open (#917 round 2).
        forgetDraftEpoch();
        if (status.note) setDraftNote(status.note);
      }
      // A Save that was waiting for this stop may now finish and close.
      const saved = pendingSaved.current;
      if (saved) {
        pendingSaved.current = null;
        finish(saved);
      }
    } catch (e) {
      if (!mounted.current) return;
      setDraftState("restore-error");
      setDraftError(caught(e));
    }
  };

  // A reload during a draft opens with the banner: the daemon still holds the slot for a few
  // seconds, and this editor takes the lease over with its next beat.
  useEffect(() => {
    let stop = false;
    api
      .draft()
      .then((status) => {
        if (stop || !mounted.current || !status.active) return;
        // Only this tab's own draft for this effect may be adopted (#917 round 2): the epoch
        // this tab kept in session storage when its PUT was applied. A stack's, pattern's or
        // another window's HTML draft is left alone, whatever its kind; an epoch-less draft has
        // no owner this tab can claim. The HTML id check stays as a belt. A Stop already
        // pressed, or a Try already sending, also ends the say.
        if (!status.id || !/^draft:[0-9a-f]{16}$/.test(status.id)) return;
        if (adoptCancelled.current || draftOn.current || draftSession.current.seq > 0) return;
        let ownEpoch: string | null = null;
        try {
          ownEpoch = window.sessionStorage.getItem(epochStorageKey());
        } catch {
          ownEpoch = null;
        }
        if (!status.epoch || !ownEpoch || status.epoch !== ownEpoch) return;
        const adopted = new StackSession(status.epoch);
        adopted.seq = status.seq ?? 0;
        draftSession.current = adopted;
        draftEpochSent.current = true;
        draftOn.current = true;
        applyStatus(status);
        setDraftState("running");
        scheduleBeat(status.heartbeat_ms || HEARTBEAT_FALLBACK_MS);
      })
      .catch(() => {
        // The banner is a nicety: a read that fails leaves it off, and Try on the lights still
        // works. Nothing about the editor depends on it.
      });
    return () => {
      stop = true;
    };
  }, [applyStatus, epochStorageKey, scheduleBeat]);

  // Leaving the editor stops the draft, whether or not Save was pressed.
  useEffect(
    () => () => {
      cancelRestorePolling();
      if (draftOn.current) {
        draftOn.current = false;
        if (beatTimer.current) clearTimeout(beatTimer.current);
        void api.deleteDraft(stopEpoch()).catch(() => undefined);
      }
    },
    [stopEpoch, cancelRestorePolling],
  );

  // A closing window runs no unmount (`lib/windowClose.ts`): the draft ends on `pagehide`, with a
  // request that outlives the page. The banner goes too, for a window that is shown again.
  useEffect(() => {
    const onHide = () => {
      if (!draftOn.current) return;
      draftOn.current = false;
      if (beatTimer.current) clearTimeout(beatTimer.current);
      cancelRestorePolling();
      setDraft(null);
      setDraftState("off");
      void api.deleteDraft(stopEpoch(), { keepalive: true }).catch(() => undefined);
    };
    window.addEventListener("pagehide", onHide);
    return () => window.removeEventListener("pagehide", onHide);
  }, [stopEpoch, cancelRestorePolling]);

  // While the draft runs (or while its lease runs out), the banner counts the seconds left.
  // When the count runs out the daemon restores the previous effect by itself; the editor waits
  // for the slot to be gone and says so. The sweeper runs once a second.
  useEffect(() => {
    if (draftState !== "expiring") return;
    const tick = () => {
      const left = Math.max(0, lastBeatAt.current + leaseMs.current - Date.now());
      setExpiresIn(Math.ceil(left / 1000));
      if (left > 0 || restoreStarted.current) return;
      restoreStarted.current = true;
      setDraftState("restoring");
      const gen = restoreGen.current;
      let tries = 0;
      const ask = async () => {
        tries += 1;
        try {
          const status = await api.draft();
          if (!mounted.current || gen !== restoreGen.current || !draftOn.current) return;
          if (!status.active) {
            draftOn.current = false;
            restoreStarted.current = false;
            setDraft(null);
            setDraftState("off");
            if (status.note) setDraftNote(status.note);
            return;
          }
        } catch {
          // A read that fails is not an ending: the next one may say it is gone.
          if (!mounted.current || gen !== restoreGen.current || !draftOn.current) return;
        }
        if (tries >= 5) {
          setDraftState("restore-error");
          setDraftError("the draft is still on the lights; its ending could not be seen");
          restoreStarted.current = false;
          return;
        }
        restoreTimer.current = setTimeout(() => void ask(), 1_000);
      };
      void ask();
    };
    tick();
    const timer = setInterval(tick, 1_000);
    return () => clearInterval(timer);
  }, [draftState]);

  const tryPreset = (preset: Preset) => {
    const next: Values = {};
    for (const def of defs) next[def.key] = preset.props[def.key] ?? defaultOf(def.kind);
    setValues(next);
    // A chip inside the editor acts on the draft, never on the saved effect (D2.2).
    if (draftOn.current) {
      const { id, body } = beatBody(next);
      void api
        .putDraft(body)
        .then((status) => {
          // A Stop pressed while this PUT was out ended the draft: its late answer must not
          // put the banner back on a draft nothing is beating for (A-124). A newer request
          // (Stop, Save, a newer beat) likewise takes the say.
          if (!mounted.current || !draftOn.current || id !== draftRequest.current) return;
          applyStatus(status);
          if (status.applied === false) {
            superseded();
            return;
          }
          setDraftState("running");
          setDraftError(null);
          // The preset is a PUT like any other: beats continue from its answer (#917 round 2),
          // so the banner says running only while beats are scheduled.
          scheduleBeat(status.heartbeat_ms || HEARTBEAT_FALLBACK_MS);
        })
        .catch((e: unknown) => {
          if (!mounted.current || !draftOn.current || id !== draftRequest.current) return;
          setDraftError(caught(e));
          setDraftState((now) => (now === "restoring" ? now : "expiring"));
          // It replaced any beat still on its way, so the next beat is its own to schedule.
          scheduleBeat(heartbeatMs.current);
        });
    }
  };

  // ---- save, revert, leave -----------------------------------------------------------

  /**
   * Carries out the page change the prompt was holding, if any: a browser Back is answered by
   * going back past the guard entry and the page, an in-app link by the navigation it held.
   */
  const goAfterLeave = () => {
    if (backAsked.current) {
      backAsked.current = false;
      allowBack.current = true;
      window.history.go(-2);
    } else {
      continueNavigation();
    }
  };

  // A window close waits for the whole save: past the file write nothing is left to ask about,
  // but the effect may still be on its way to the lights (#889).
  const save = (replace = false, play = true, fileOverride?: string) => {
    const run = saveNow(replace, play, fileOverride);
    closeAfter(run);
    return run;
  };

  const saveNow = async (replace: boolean, play: boolean, fileOverride?: string) => {
    if (saving) return;
    setSaveError(null);
    // What is sent is the source as it stands (#731), with one exception: a new effect whose
    // code has no well-formed, non-empty title yet gets one written from the name it shows,
    // and that written source is what Save sends and the editor then holds. With no name at
    // all, or nowhere to write one, Save stops and says so instead of writing in silence.
    let toSave = source;
    let wanted = (fileOverride ?? derivedFileName).trim();
    if (isNew) {
      const effectiveName = (titleOf(source) || typedName).trim();
      if (!effectiveName) {
        setSaveError("Give this effect a name, then save again.");
        return;
      }
      const hasTitle = titleOf(source).trim().length > 0;
      if (!hasTitle) {
        const filled = withTitle(source, effectiveName);
        if (filled === source) {
          setSaveError("The code has no head section to hold the name. Add one, then save again.");
          return;
        }
        toSave = filled;
        setSource(filled);
        sourceRef.current = filled;
      }
      wanted = (fileOverride ?? ownFile ?? fileNameForName(effectiveName, takenIds)).trim();
    }
    // An effect that is already on disk is saved over itself. A new file is written without
    // asking to replace: the route answers a clash when another window got the name first,
    // and only then does the prompt ask, and the write retry with replace.
    const replaceOnDisk = !isNew || replace || written.current === wanted;
    // The values the Effect settings panel shows are the values the effect runs with: they are
    // written as its starting values, so a save keeps the tuning and not just the code.
    const tuned = { ...valuesRef.current };
    sent.current = { source: toSave, values: tuned };
    setSaving(true);
    let savedId: string | null = null;
    let savedName = name;
    try {
      const answer = await api.importEffect({
        file_name: wanted,
        html: toSave,
        replace: replaceOnDisk,
        // Saving changes to a shipped effect writes the person's copy under its name.
        ...(!isNew && { over_shipped: true }),
      });
      savedId = answer.effect.id;
      savedName = answer.effect.name;
    } catch (e) {
      setSaving(false);
      if (!replaceOnDisk && e instanceof ApiFailure && e.status === 409) {
        clashPlay.current = play;
        setClash(wanted);
        setClashFileName(wanted);
        return;
      }
      setSaveError(caught(e));
      setClash(null);
      return;
    }
    // The file is written: the code on disk is this code, whatever happens to the values next,
    // so Revert and Discard can no longer claim to take it back.
    written.current = wanted;
    if (isNew) setOwnFile(wanted);
    setSavedSource(toSave);
    // The file on disk is this code now: there is no draft left to recover, unless more was
    // typed while it was written.
    if (sourceRef.current === toSave) removeLocal(draftKey);
    // The values go with it. A failure here leaves the file saved with the old values, which
    // the line says, and the editor stays open so the save can be tried again.
    try {
      await api.patchEffectDefaults(savedId, tuned);
    } catch (e) {
      setSaving(false);
      setSaveError(inContext("Saved, but its values were not kept:", e));
      return;
    }
    // The values are on disk too now: nothing on this screen is unsaved any more.
    setSavedValues(tuned);
    await refreshAll();

    // Only the groups of the active scene that already play this effect are reloaded: a new
    // effect, or one playing elsewhere, is never put on every group by a Save.
    const ids = new Set<string>([savedId, target.id ?? ""]);
    const reloadOn = [
      ...new Set(
        (activeScene?.groups ?? [])
          .filter((g) => g.plays.type === "effect" && ids.has(g.plays.effect))
          .map((g) => g.name),
      ),
    ];
    if (!play || reloadOn.length === 0) {
      // Save without playing, or nothing plays the effect to reload: the file and its values are
      // kept, and the lights stay as they are. A draft this editor put on them ends here, putting
      // back what played before it; a draft whose stop failed before is tried again, never left
      // behind silently.
      if (draftOn.current || draftState === "restore-error") {
        draftOn.current = false;
        cancelRestorePolling();
        if (beatTimer.current) clearTimeout(beatTimer.current);
        beatTimer.current = null;
        setDraftState("restoring");
        try {
          const status = await api.deleteDraft(stopEpoch());
          if (mounted.current) {
            setDraft(null);
            setDraftState("off");
            if (status.applied === false) {
              setDraftNote("Another window has the lights now; this window's Stop ended nothing.");
            } else if (status.note) setDraftNote(status.note);
          }
        } catch (e) {
          if (mounted.current) {
            setDraftState("restore-error");
            setDraftError(caught(e));
            setSaving(false);
            setClash(null);
            return;
          }
        }
      }
      setSaving(false);
      setClash(null);
      finish({ id: savedId, name: savedName, startError: null });
      return;
    }

    // A Save whose activate fails must not leave a draft running behind a cleared banner.
    const replacingDraft = draftOn.current;
    // The activate ends the draft on the lights without putting the old effect back; the
    // draft's own end must not be sent again.
    draftOn.current = false;
    cancelRestorePolling();
    if (beatTimer.current) clearTimeout(beatTimer.current);
    setDraftState("off");
    let startError: Failure | null = null;
    try {
      await api.activateEffect(savedId, { props: {}, preset: null, groups: reloadOn });
      await refreshAll();
    } catch (e) {
      startError = caught(e);
      setSaveError(inContext("Saved, but it did not start:", e));
      // The saved file did not start, so the draft it would have replaced is stopped too: the
      // lights go back to what they were before it, and the screen says what happened. A stop
      // that fails leaves the banner in its restore-error state with Retry; the editor stays
      // open so the lights and the screen still agree.
      if (replacingDraft) {
        try {
          await api.deleteDraft(stopEpoch());
        } catch (stopError) {
          draftOn.current = true;
          setDraftState("restore-error");
          setDraftError(caught(stopError));
          pendingSaved.current = { id: savedId, name: savedName, startError };
          setSaving(false);
          setClash(null);
          return;
        }
      }
    }
    setSaving(false);
    setClash(null);
    finish({ id: savedId, name: savedName, startError });
  };

  /**
   * Closes the editor over a save, and lets a page change that waited on it go. Code or a value
   * edited while the write was out is not on disk: the editor stays open with it (#473).
   */
  const finish = (saved: SavedEffect) => {
    if (sourceRef.current !== sent.current.source || !sameValues(valuesRef.current, sent.current.values)) {
      setLeaving(false);
      backAsked.current = false;
      cancelNavigation();
      notify(STAYED_OPEN);
      return;
    }
    goAfterLeave();
    onSaved(saved);
  };

  const revert = () => {
    setSource(savedSource);
    setValues(savedValues);
    setSaveError(null);
  };

  const askLeave = () => {
    if (dirty) setLeaving(true);
    else onClose();
  };

  // The page reaches the prompt through a ref: the sheet's Back and the editor's Close ask the
  // same question, and neither leaves silently (D2.2).
  useImperativeHandle(
    ref,
    () => ({
      requestLeave: () => {
        if (dirty) setLeaving(true);
        else onClose();
      },
    }),
    [dirty, onClose],
  );

  const focusError = (line: number | undefined, index: number) => {
    setCodeVisible(true);
    setFocus({ line: line ?? 1, nonce: index + 1 + (focus?.nonce ?? 0) });
  };

  const lineCount = source.split("\n").length;
  const running = draftState === "running" || draftState === "expiring" || draftState === "starting";
  // A clean effect still has something to save while a draft runs: the draft's own ending.
  const canSave = !saving && (isNew || dirty || running);
  const presetPressed = (preset: Preset) => {
    if (defs.length === 0) return false;
    return matchingPreset(defs, [preset], { ...target.props, ...values }) !== null;
  };

  const codePane = (
    <div className="eff-code" data-testid="code-panel">
      <div className="eff-code-head" ref={toolbarRef}>
        <Code size={15} aria-hidden="true" />
        <span className="eff-code-title">Code</span>
        <span className="eff-code-count fig">{lineCount} lines</span>
        <div className="eff-code-actions">
          <Button
            size="sm"
            variant="ghost"
            icon={<ArrowCounterClockwise size={14} />}
            disabled={!dirty || saving}
            data-access-key="r"
            aria-keyshortcuts="Alt+R"
            onClick={revert}
          >
            {alt ? <Mnemonic text="Revert" letter="r" /> : "Revert"}
          </Button>
        </div>
      </div>
      <div className="eff-code-body">
        <EffectCode
          value={source}
          onChange={setSource}
          errors={codeErrors}
          focusLine={focus?.line}
          focusNonce={focus?.nonce}
          revealLine={reveal?.line}
          revealNonce={reveal?.nonce}
          label={`The code of ${name}`}
        />
      </div>
      {errors.length > 0 && (
        <ul className="eff-errors" aria-label="Errors in the effect">
          {errors.map((issue, i) => (
            <li key={`${issue.message}-${i}`}>
              <button
                type="button"
                className="eff-error-row"
                onClick={() => focusError(codeErrors[i]?.line, i)}
              >
                <Warning size={14} aria-hidden="true" />
                <span className="fig eff-error-line">
                  {codeErrors[i]?.line !== undefined ? `line ${codeErrors[i]?.line}` : "error"}
                </span>
                <ErrorState
                  compact
                  className="eff-error-text"
                  error={issueWithFileLine(source, issue)}
                />
              </button>
            </li>
          ))}
        </ul>
      )}
      {previewError && <ErrorState compact className="eff-preview-error" error={previewError} />}
    </div>
  );

  // The prompt sits with the actions.
  const leavePrompt = (
    <div className="eff-leave" role="alertdialog" aria-label="Unsaved changes" ref={leaveRef}>
      <span>Save your changes?</span>
      <div className={`row-wrap ${styles.leaveActions}`}>
        <Button
          size="sm"
          variant="primary"
          busy={saving}
          data-access-key="s"
          aria-keyshortcuts="Alt+S"
          onClick={() => void save()}
        >
          {alt ? <Mnemonic text="Save" letter="s" /> : "Save"}
        </Button>
        <Button
          size="sm"
          variant="danger"
          className={styles.discardKey}
          disabled={saving}
          data-access-key="d"
          aria-keyshortcuts="Alt+D"
          onClick={() => {
            // The draft is given up with the editor: no copy stays behind to offer back.
            removeLocal(draftKey);
            setLeaving(false);
            // A page change that waited on the prompt goes now.
            goAfterLeave();
            onClose();
          }}
        >
          {alt ? <Mnemonic text="Discard" letter="d" /> : "Discard"}
        </Button>
        <Button
          size="sm"
          variant="ghost"
          data-access-key="k"
          aria-keyshortcuts="Alt+K"
          onClick={keepEditing}
        >
          {alt ? <Mnemonic text="Keep editing" letter="k" /> : "Keep editing"}
        </Button>
      </div>
    </div>
  );

  return (
    <div
      className="eff-editor"
      data-testid="effect-editor"
      data-leaving={leaving ? "true" : "false"}
    >
      {recoverable && (
        <div className={styles.kept} role="region" aria-label="Unsaved draft">
          <span className={styles.keptText}>
            An unsaved draft from {clockOf(recoverable.at)} is here.
          </span>
          <div className={styles.keptActions}>
            <Button
              size="sm"
              variant="primary"
              onClick={() => {
                setSource(recoverable.source);
                setRecoverable(null);
              }}
            >
              Recover the unsaved draft from {clockOf(recoverable.at)}
            </Button>
            <Button
              size="sm"
              variant="ghost"
              onClick={() => {
                removeLocal(draftKey);
                setRecoverable(null);
              }}
            >
              Open the saved file
            </Button>
          </div>
        </div>
      )}
      {draftState !== "off" && (
        <div className="eff-draft" data-state={draftState} data-draft={draft?.id ?? ""} role="status">
          <span className="eff-draft-mark" data-state={draftState} aria-hidden="true" />
          <span className="eff-draft-text">
            {draftState === "starting"
              ? "Trying it on the lights"
              : draftState === "running"
                ? "Trying it on the lights."
                : draftState === "expiring"
                  ? `Trying it on the lights, expiring in ${expiresIn}s.`
                  : draftState === "restoring"
                    ? "Restoring the previous effect"
                    : "The previous effect could not be restored."}
          </span>
          <span className="row-wrap eff-draft-actions">
            {draftState === "restore-error" ? (
              <Button size="sm" icon={<Play size={14} />} onClick={() => void stopDraft()}>
                Retry
              </Button>
            ) : (
              <Button size="sm" variant="ghost" busy={draftState === "restoring"} onClick={() => void stopDraft()}>
                Stop
              </Button>
            )}
          </span>
        </div>
      )}
      {draftNote && (
        <p className="eff-note" role="status">
          <Warning size={14} aria-hidden="true" /> {draftNote}
        </p>
      )}
      {draftState === "restore-error" && draftError && (
        <ErrorState compact error={draftError} />
      )}

      <div className="eff-edit-main" data-code={showCode ? "true" : "false"}>
        <div className="eff-edit-side">
          <div className="eff-live" data-preview={previewState}>
            <div className="eff-live-frame">
              <LoopPreview
                thumb={thumb}
                label={`Preview of ${name}`}
                failed={previewState === "error" && thumb === null}
                paused={previewPaused}
              />
              {/* The loop runs until the person stops it: a moving picture beside code is
                  distraction for anyone who has not turned motion off (AK-56, #729). */}
              <IconButton
                className="eff-live-pause"
                size="sm"
                label={previewPaused ? "Play preview" : "Pause preview"}
                pressed={!previewPaused}
                icon={previewPaused ? <Play size={14} weight="fill" /> : <Pause size={14} weight="fill" />}
                onClick={() => setPreviewPaused((running) => !running)}
              />
            </div>
            <span
              className="eff-live-note"
              data-tone={previewState === "error" ? "warn" : undefined}
              data-source={stale ? lastGood?.hash : undefined}
              data-tip={stale && lastGood ? `The last good render is from source ${lastGood.hash}` : undefined}
              aria-description={stale && lastGood ? `The last good render is from source ${lastGood.hash}` : undefined}
              tabIndex={stale && lastGood ? 0 : undefined}
            >
              {liveNote}
            </span>
            <span className="sr-only" role="status" aria-live="polite" aria-atomic="true">
              {announcedNote}
            </span>
            {warnings.length > 0 && (
              <ul className="eff-live-warnings" aria-label="Warnings">
                {warnings.map((warning) => (
                  <li key={warning}>{warning}</li>
                ))}
              </ul>
            )}
            {(previewState === "busy" || (previewState === "error" && previewError)) && (
              <Button size="sm" variant="ghost" onClick={() => void runPreview()}>
                Try again
              </Button>
            )}
          </div>

          <div className="eff-edit-title">
            <div className="eff-name-row">
              <h2 ref={cutFocus} className="effect-title" data-tip={name} data-tip-cut="">
                {name}
              </h2>
              {isNew && <Chip html>New HTML effect</Chip>}
              {!isNew && (
                <StateDot tone={running ? "work" : "mute"}>
                  {running ? "On the lights (not saved)" : "Editing"}
                </StateDot>
              )}
            </div>
            {isNew ? (
              <>
                <label className={styles.nameLabel}>
                  Name
                  <NameField
                    value={shownName}
                    label="Name"
                    placeholder={slugOf(fileStem(target.fileName))}
                    maxLength={120}
                    autoFocus={false}
                    invalid={saveError !== null}
                    onChange={(v) => {
                      setTypedName(v);
                      setSaveError(null);
                      setClash(null);
                      const next = withTitle(source, v);
                      if (next !== source) setSource(next);
                    }}
                    onEnter={() => void save()}
                    onEscape={askLeave}
                  />
                </label>
                <span
                  className="fig eff-file"
                  data-tip={`Save writes ${derivedFileName}`}
                  role="note"
                  aria-label={`Save writes ${derivedFileName}`}
                  tabIndex={0}
                >
                  {derivedFileName}
                </span>
              </>
            ) : (
              <span
                className="fig eff-file"
                data-tip={`Save writes ${fileName}`}
                role="note"
                aria-label={`Save writes ${fileName}`}
                tabIndex={0}
              >
                {fileName}
              </span>
            )}
            <div className={styles.actionRows}>
              {/* What changes the view or the lights, on its own row. */}
              <div className={styles.group}>
                <div className={`row-wrap ${styles.keyRow}`} data-testid="editor-keys">
                  {(draftState === "off" || draftState === "starting") && (
                    <Button
                      size="sm"
                      icon={<Lightbulb size={15} />}
                      busy={draftState === "starting"}
                      onClick={() => void startDraft()}
                    >
                      Try on the lights
                    </Button>
                  )}
                  <Button
                    size="sm"
                    variant="ghost"
                    icon={<Code size={15} />}
                    aria-pressed={showCode}
                    onClick={() => setCodeVisible(!showCode)}
                  >
                    {showCode ? "Hide code" : "Show code"}
                  </Button>
                </div>
              </div>
              {/* The two ways to keep the work and the way out, together, with what the saves
                  do to the lights directly under them. */}
              <div className={styles.group}>
                <div className={`row-wrap ${styles.saveRow}`} data-testid="editor-saves">
                  <Button
                    size="sm"
                    className={styles.saveKey}
                    variant={leaving ? "default" : "primary"}
                    icon={<FloppyDisk size={15} />}
                    busy={saving}
                    disabled={!canSave && !saving}
                    onClick={() => void save()}
                  >
                    Save
                  </Button>
                  <Button
                    size="sm"
                    className={styles.saveKey}
                    variant="ghost"
                    busy={saving}
                    disabled={!canSave && !saving}
                    title="Writes the file and its values; the lights keep what they have"
                    onClick={() => void save(false, false)}
                  >
                    Save without playing
                  </Button>
                  <Button
                    size="sm"
                    className={styles.saveKey}
                    variant="ghost"
                    icon={<X size={15} />}
                    onClick={askLeave}
                  >
                    Close
                  </Button>
                </div>
              </div>
              <p className={styles.saveNote}>{saveScope}</p>
            </div>
            {draftState === "off" && draftError && (
              <ErrorState compact error={draftError} />
            )}
            {saveError && (
              <ErrorState compact error={saveError} />
            )}
            {clash && (
              <div className="import-note" data-tone="ask" role="alert" ref={clashRef}>
                <span>
                  <span className="eff-clash-tag">file exists</span> Replace <span className="fig">{clash}</span>?
                </span>
                <NameField
                  value={clashFileName}
                  label="File name"
                  placeholder="my-effect.html"
                  maxLength={120}
                  autoFocus={false}
                  onChange={(v) => setClashFileName(v)}
                  onEnter={() => void save(true, clashPlay.current, clashFileName)}
                  onEscape={() => setClash(null)}
                />
                <div className="row-wrap">
                  <Button
                    size="sm"
                    variant="primary"
                    busy={saving}
                    data-access-key="r"
                    aria-keyshortcuts="Alt+R"
                    onClick={() => void save(true, clashPlay.current, clashFileName)}
                  >
                    {alt ? <Mnemonic text="Replace" letter="r" /> : "Replace"}
                  </Button>
                  <Button
                    size="sm"
                    variant="ghost"
                    data-access-key="c"
                    aria-keyshortcuts="Alt+C"
                    onClick={() => setClash(null)}
                  >
                    {alt ? <Mnemonic text="Cancel" letter="c" /> : "Cancel"}
                  </Button>
                </div>
              </div>
            )}
            {leaving && leavePrompt}
          </div>

          <div className="eff-side-panels">
            {(target.presets.length > 0 || target.userPresets.length > 0) && (
              <Panel title="Presets" className="eff-presets">
                <div className="preset-chips" role="group" aria-label="Presets">
                  {target.presets.map((preset) => (
                    <Chip
                      key={`builtin:${preset.name}`}
                      pressed={presetPressed(preset)}
                      label={`Try ${preset.name} on the draft`}
                      onClick={() => tryPreset(preset)}
                    >
                      {preset.name}
                    </Chip>
                  ))}
                  {target.userPresets.map((preset) => {
                    const shadowed = target.presets.some(
                      (builtIn) => builtIn.name.toLowerCase() === preset.name.toLowerCase(),
                    );
                    return (
                      <Chip
                        key={`user:${preset.name}`}
                        pressed={!shadowed && presetPressed(preset)}
                        label={`Try ${preset.name} on the draft${shadowed ? " (shadowed)" : ""}`}
                        title={shadowed ? "A built-in preset now has this name; the built-in wins" : undefined}
                        onClick={() => tryPreset(preset)}
                      >
                        {preset.name}
                        {shadowed && <span className="preset-shadowed">shadowed</span>}
                      </Chip>
                    );
                  })}
                </div>
                <p className="eff-tools-note">A preset sets the values here; it never starts the saved effect.</p>
              </Panel>
            )}

            <Panel title="Effect settings" className="eff-props">
              {!schema || defs.length === 0 ? (
                <p className="dim eff-empty-props">
                  {previewState === "rendering" || previewState === "idle"
                    ? "The controls appear with the first preview."
                    : "This effect has no settings to change."}
                </p>
              ) : (
                <PropertyControls
                  schema={schema}
                  values={values}
                  onChange={(key: string, value: PropValue) => setValues((prev) => ({ ...prev, [key]: value }))}
                />
              )}
            </Panel>
          </div>
        </div>

        {showCode && codePane}
      </div>
    </div>
  );
}

/** Two value maps are the same: the same keys, each with the same value. */
function sameValues(a: Values, b: Values): boolean {
  const keys = Object.keys(a);
  if (keys.length !== Object.keys(b).length) return false;
  return keys.every((key) => JSON.stringify(a[key]) === JSON.stringify(b[key]));
}

/** The value a kind starts at, for a preset that leaves a key out. */
function defaultOf(kind: PropKind): PropValue {
  switch (kind.type) {
    case "color":
      return { type: "color", value: kind.default };
    case "number":
      return { type: "number", value: kind.default };
    case "bool":
      return { type: "bool", value: kind.default };
    case "choice":
      return { type: "choice", value: kind.default };
    case "hue":
      return { type: "hue", value: kind.default };
    case "angle":
      return { type: "angle", value: kind.default };
  }
}
