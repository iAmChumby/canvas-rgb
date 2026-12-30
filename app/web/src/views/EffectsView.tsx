"use client";
import { cutFocus } from "@/components/AppTooltip";
import { scrollFocus } from "@/lib/scrollFocus";
import { ErrorState } from "@/components/ErrorState";
import { StaleNotice } from "@/components/StaleNotice";

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowUUpLeft,
  CaretDown,
  CaretLeft,
  DownloadSimple,
  FileHtml,
  MagnifyingGlass,
  MonitorPlay,
  PencilSimple,
  Plus,
  SquaresFour,
  Star,
  Trash,
  UploadSimple,
  Warning,
  Waveform,
  X,
} from "@phosphor-icons/react";
import { AccessKeyRow, KeyLabel } from "@/components/AccessKeyRow";
import { Button, ButtonLink, FileButton, IconButton, WaitMark } from "@/components/Button";
import { Chip } from "@/components/Chip";
import { Thumb } from "@/components/Thumb";
import { Panel } from "@/components/Panel";
import { Segmented } from "@/components/Segmented";
import { StateDot } from "@/components/Panel";
import { EffectPreview } from "@/components/EffectPreview";
import { EmptyState } from "@/components/EmptyState";
import { NameField } from "@/components/NameField";
import { Enter, useSuccessPulse } from "@/components/Motion";
import { Highlighted, matchEffect } from "@/components/Search";
import { ErrorPanel, LoadFrame, type LoadState } from "@/components/Loading";
import { EffectDetailShape, EffectGalleryShape } from "@/components/LoadShapes";
import { notify } from "@/components/Notify";
import { PropertyControls, type Values } from "@/views/PropertyControls";
import { PresetStrip } from "@/views/PresetStrip";
import { EffectEditor, unsavedCodeAt, type EffectEditorHandle, type EditorTarget, type SavedEffect } from "@/views/effects/EffectEditor";
import { NewEffectChooser } from "@/views/effects/NewEffectChooser";
import { ImportCheckPanel, type ImportCheckDraft } from "@/views/effects/ImportCheckPanel";
import { NewEffectMenu } from "@/views/effects/NewEffectMenu";
import { BuildOnStep } from "@/views/effects/BuildOnStep";
import { PatternNew } from "@/views/effects/PatternNew";
import { PatternTile, emptyPattern } from "@/views/effects/PatternTile";
import { StackBuilder } from "@/views/effects/StackBuilder";
import { StackPackPanel, type StackPackDraft } from "@/views/effects/StackPackPanel";
import {
  checkStackPackSize,
  isStackPackFileName,
  parseStackPackText,
  stackExportedSentence,
  stackExportFileName,
} from "@/lib/stackPack";
import { PlayOn } from "@/views/effects/PlayOn";
import { useStackParam } from "@/lib/stackRoute";
import { BLANK_EFFECT, blankFileName, copyFileName, fileNameForName, fileStem, freeName, titleOf, withTitle, type StarterEffect } from "@/views/effects/blankEffect";
import { downloadTextFile } from "@/lib/download";
import { api } from "@/lib/endpoints";
import { useInlinePlace } from "@/lib/useInlinePlace";
import { ApiFailure, caught, isEffectFileFault, toastText, type Failure } from "@/lib/errors";
import { stillGone } from "@/lib/undoDelete";
import { EFFECT_CATEGORIES, categoryOf, type EffectCategory } from "@/lib/effectCategories";
import { SLOW_POLL_MS, getSnap, refreshAll, retryEffects, useSnap } from "@/lib/store";
import { BarContextMirror, BarOverflow, PageActions, PageTitle } from "@/shell/PageHeader";
import { Popover } from "@/components/Popover";
import { diffProps, fillDefaults, nextFreeName } from "@/lib/presetMatch";
import { stackLayerNames } from "@/lib/stackLayers";
import { kindWords } from "@/lib/patternFit";
import { appliedName, runningOf, setApplied, setShown } from "@/lib/runningPreset";
import { previewingEffect } from "@/lib/status";
import { useRovingList } from "@/lib/useRovingList";
import s from "@/views/EffectsSearch.module.css";
import type { BuiltOn } from "@/proto/BuiltOn";
import type { EffectDetail } from "@/proto/EffectDetail";
import type { EffectImportClash } from "@/proto/EffectImportClash";
import type { EffectInspectResponse } from "@/proto/EffectInspectResponse";
import type { Stack } from "@/proto/Stack";
import type { Pattern } from "@/proto/Pattern";
import type { PropValue } from "@/proto/PropValue";
import type { PropertyDef } from "@/proto/PropertyDef";
import type { Props } from "@/proto/props";
import type { Plays } from "@/proto/Plays";
import { AnimatedNumber } from "@/components/AnimatedNumber";
import styles from "./EffectsView.module.css";

/** Live edits are sent this long after the last change (ms). */
const PATCH_DEBOUNCE_MS = 60;

/** How long a deleted preset can still be put back: the notification's own life, not a timer here. */
const UNDO_MS = 8000;

/** `PATTERN_ID_PREFIX` from the spine: a pattern's id is its name. */
const PATTERN_ID_PREFIX = "pattern:";

/** A pattern being built or edited: the device step first, then the page on one document. */
type PatternStep =
  | { kind: "choose" }
  | { kind: "open"; pattern: Pattern; fresh: boolean };

/**
 * What the groups of the playing scene run for the effect whose starting values are being
 * edited (#741). The controls below write the effect's starting values, and a group that
 * already plays it keeps its own: each line names a group and only the properties where it
 * differs, so an edit that changes nothing on the lights says so.
 *
 * Only the playing scene's groups are on this page, so the block names that scene and no other.
 */
function AppliedValues({
  defs,
  starting,
  groups,
  groupsKnown,
  scenePlaying,
}: {
  defs: PropertyDef[];
  starting: Values;
  groups: { id: string; name: string; props: Props }[];
  groupsKnown: boolean;
  scenePlaying: boolean;
}) {
  return (
    <div className={styles.applied}>
      <p className={styles.appliedScope}>Playing scene</p>
      <div className={styles.appliedLines}>
        {!groupsKnown ? (
          <p className={styles.appliedLine}>
            <WaitMark busy label="Reading the groups" /> Reading the groups
          </p>
        ) : !scenePlaying ? (
          <p className={styles.appliedLine}>No scene is playing.</p>
        ) : groups.length === 0 ? (
          <p className={styles.appliedLine}>No group plays this effect.</p>
        ) : (
          groups.map((g) => {
            const changes = diffProps(defs, starting, g.props);
            return (
              <p className={styles.appliedLine} key={g.id}>
                <span className={styles.appliedGroup}>{g.name}</span>
                {changes.length === 0
                  ? ": same as the starting values"
                  : `: ${changes.map((change) => `${change.label} ${change.to}`).join(", ")}`}
              </p>
            );
          })
        )}
      </div>
    </div>
  );
}

/** The names of the saved stacks that use the effect, as a layer or as a layer's mask. */
async function stacksUsing(effect: string): Promise<string[]> {
  const id = effect.toLowerCase();
  const { stacks } = await api.stacks();
  const details = await Promise.all(stacks.map((stack) => api.stack(stack.id)));
  return details.flatMap(({ stack }) =>
    stack.layers.some((layer) => layer.effect.toLowerCase() === id || layer.mask?.effect.toLowerCase() === id)
      ? [stack.id.replace(/^stack:/, "")]
      : [],
  );
}

/** What the delete question says about those stacks. */
function stackUse(names: string[] | null): string {
  if (names === null) return "Which stacks use it could not be checked. ";
  if (names.length === 0) return "";
  if (names.length === 1) return `The stack ${names[0]} uses it and will play without it. `;
  const list = `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
  return `The stacks ${list} use it and will play without it. `;
}


/** How often the check is asked while another one runs; the waits add up to about 15 s. */
const INSPECT_TRIES = 6;

/** The refusal of a file the check says does not load. */
function loadRefusal(inspect: EffectInspectResponse): Failure {
  const finding = inspect.diagnostics.find((d) => d.severity === "error");
  return new Error(finding ? finding.message : "The effect does not load.");
}

/** One Play on … press: the groups it changed and what each played before, so it can be put back. */
type PlayStep = { sceneId: string; effectId: string; groups: { id: string; name: string; plays: Plays }[] };

/** The newest way back for this effect in this scene, if any. */
function lastPlayStep(steps: PlayStep[], effectId: string, sceneId: string | null): PlayStep | null {
  for (let i = steps.length - 1; i >= 0; i -= 1) {
    const step = steps[i];
    if (step && step.effectId === effectId && (sceneId === null || step.sceneId === sceneId)) return step;
  }
  return null;
}

/** What an undo will put back, in words for its accessible name. */
function playBackWords(step: PlayStep, effects: { id: string; name: string }[] | null): string {
  return step.groups
    .map((g) => {
      const plays = g.plays;
      if (plays.type === "off") return `${g.name} back to off`;
      const name = effects?.find((e) => e.id === plays.effect)?.name ?? "what it played before";
      return `${g.name} back to ${name}`;
    })
    .join(", ");
}

export function EffectsView() {
  const effects = useSnap((s) => s.effects);
  const effectsError = useSnap((s) => s.effectsError);
  const failed = useSnap((s) => s.effectsFailed);
  // A pattern is a library entry of its own kind: the gallery draws it from these colours, so the
  // whole document is read, never a thumbnail (0.16.0).
  const patterns = useSnap((s) => s.patterns);
  // The device step lists the owner's own lights, and a light's zone is where a grid's cells are.
  const lights = useSnap((s) => s.lights);
  const devices = useSnap((s) => s.devices);
  const status = useSnap((s) => s.status);
  // With scenes every group plays its own effect, so "running" is any group of the active scene.
  const activeEffects = useMemo(
    () =>
      status?.active_effects ?? [],
    [status],
  );
  // The groups "Play on …" offers: the active scene's, in its order.
  const scenesAnswer = useSnap((s) => s.scenes);
  const scenesError = useSnap((s) => s.scenesError);
  const groupsKnown = scenesAnswer !== null || scenesError !== null;
  const activeScene = useMemo(
    () => scenesAnswer?.scenes.find((s) => s.id === scenesAnswer.active) ?? null,
    [scenesAnswer],
  );
  const groups = activeScene?.groups ?? [];
  const playedGroups = useMemo(
    () => groups.filter((g) => g.plays.type === "effect"),
    [groups],
  );
  const playingIds = useMemo(
    () => new Set(playedGroups.flatMap((g) => (g.plays.type === "effect" ? [g.plays.effect] : []))),
    [playedGroups],
  );
  // Why an effect is failing right now, if it is: the group's own state from the scenes answer,
  // and the status's list for any effect the scenes read has not caught up with yet (#919).
  const failedByEffect = useMemo(() => {
    const out = new Map<string, string>();
    const states = new Map((scenesAnswer?.group_states ?? []).map((s) => [s.id, s.failed]));
    for (const group of groups) {
      if (group.plays.type !== "effect") continue;
      const failed = states.get(group.id);
      if (failed) out.set(group.plays.effect, failed);
    }
    for (const failure of status?.failed_effects ?? []) {
      if (!out.has(failure.effect)) out.set(failure.effect, failure.reason);
    }
    return out;
  }, [groups, scenesAnswer, status]);
  const firstPlaying = playedGroups[0]?.plays.type === "effect" ? playedGroups[0].plays.effect : null;
  const activeId = firstPlaying ?? activeEffects[0] ?? null;
  // A load that is in flight after a Try again: the frame shows its placeholder until it ends.
  const retrying = useSnap((s) => s.pending.includes("effects"));
  const [filter, setFilter] = useState<"all" | "favorites">("all");
  // The categories combine: pressing Motion then Nature shows both (their chips are independent
  // toggles, and the filter reads the same way).
  const [categories, setCategories] = useState<EffectCategory[]>([]);
  const [query, setQuery] = useState("");
  // `?effect=<id>&group=<id>` is how an open group's "Edit effect" arrives: the effect opens,
  // and the way back to the Scenes page names the group.
  const [params] = useState(() =>
    typeof window === "undefined" ? new URLSearchParams() : new URLSearchParams(window.location.search),
  );
  const effectParam = params.get("effect");
  const groupParam = params.get("group");
  const groupName = groups.find((g) => g.id === groupParam)?.name ?? null;
  const groupHref = groupParam ? `/?group=${encodeURIComponent(groupParam)}` : null;
  const [picked, setPicked] = useState<string | null>(() =>
    effectParam && !effectParam.startsWith("stack:") ? effectParam : null,
  );
  // The running effect is the default; a click on the list overrides it. A running id the
  // loaded library no longer has does not count: a forced delete leaves the scene naming the
  // deleted id (its group is dark), and selecting that id again after the delete cleared the
  // pick would leave `selectedId` unchanged, so the load effect would never run for an effect
  // that exists and the panel would sit on its loading blocks.
  const inLibrary = (id: string) => effects !== null && effects.some((e) => e.id === id);
  const playingDefault = playedGroups
    .flatMap((g) => (g.plays.type === "effect" ? [g.plays.effect] : []))
    .find((id) => inLibrary(id));
  const defaultId =
    effects === null
      ? activeId
      : (playingDefault ?? activeEffects.find((id) => inLibrary(id)) ?? effects[0]?.id ?? null);
  // No effect is shown until the list is there: a list that failed or is still loading holds no
  // known selection, so the inspector shows its loading shape (or nothing after a failure) instead
  // of a made-up effect from the status.
  const selectedId = effects === null ? null : (picked ?? defaultId);
  const setSelectedId = setPicked;
  const [loaded, setLoaded] = useState<{ id: string; detail: EffectDetail } | null>(null);
  const [values, setValues] = useState<Values>({});
  const [exporting, setExporting] = useState(false);
  const [exportError, setExportError] = useState<{ id: string; error: Failure } | null>(null);
  const [leftOut, setLeftOut] = useState<{ id: string; text: string } | null>(null);
  // A stack that holds an HTML layer or an HTML mask starts the scene's HTML runtime (the daemon
  // counts a layer's effect and its mask): Play on then offers one group at a time. A mask whose
  // effect is gone is counted here and not by the daemon: the careful side, one group at a time.
  const [htmlStack, setHtmlStack] = useState<{ name: string; html: boolean } | null>(null);
  const stackName = selectedId?.startsWith("stack:") ? selectedId.slice("stack:".length) : null;
  const stackHtml = stackName !== null && htmlStack?.name === stackName ? htmlStack.html : false;
  useEffect(() => {
    if (!stackName) return;
    let stop = false;
    api
      .stack(stackName)
      .then((detail) => {
        if (stop) return;
        setHtmlStack({
          name: stackName,
          html: detail.stack.layers.some(
            (layer) =>
              layer.effect.startsWith("html:") ||
              (layer.mask !== undefined && layer.mask.effect.startsWith("html:")),
          ),
        });
      })
      .catch(() => {
        // The stack builder says why its own read failed; here the stack is played like one
        // effect and the daemon refuses a second HTML group if it must.
        if (!stop) setHtmlStack({ name: stackName, html: false });
      });
    return () => {
      stop = true;
    };
  }, [stackName]);
  // The detail read's error and a write's error are separate: a successful read clears
  // only the read error, so it cannot hide a failed write's message (#156).
  const [readError, setReadError] = useState<Failure | null>(null);
  // A failed write's error, with the effect it belongs to (`null`: a page action, a favourite
  // or a delete). An effect's message shows only on that effect. A read never clears one: the
  // next attempt at the same write, or an edit of that effect, does (#156).
  const [writeError, setWriteErrorState] = useState<{ id: string | null; error: Failure } | null>(null);
  /** One Play on … press: the changed groups and what each played before, so it can be put back. */
  const [playSteps, setPlaySteps] = useState<PlayStep[]>([]);
  const [undoingPlay, setUndoingPlay] = useState(false);
  const [undoPlayError, setUndoPlayError] = useState<{ effectId: string; error: Failure } | null>(null);
  const failWrite = useCallback(
    (id: string | null, e: unknown) => setWriteErrorState({ id, error: caught(e) }),
    [],
  );
  const clearWrite = useCallback(
    (id: string | null) => setWriteErrorState((w) => (w && w.id === id ? null : w)),
    [],
  );
  const shownWriteError =
    writeError && (writeError.id === null || writeError.id === selectedId) ? writeError.error : null;
  // Asks the detail to load again for the same effect: a preset was applied or changed, so the
  // sliders and the preset list are read back from the daemon.
  const [reloadTick, setReloadTick] = useState(0);
  const [favPop, setFavPop] = useState<string | null>(null);
  // The import: what is being sent, what the daemon said, and the file that is waiting for a
  // replace.
  const [importing, setImporting] = useState(false);
  // Refused imports, one per file. Each stays until it is closed or its file is picked again.
  const [refusals, setRefusals] = useState<{ fileName: string; why: Failure }[]>([]);
  const refuse = (fileName: string, why: Failure) =>
    setRefusals((list) => [...list.filter((r) => r.fileName !== fileName), { fileName, why }]);
  // Which pick last brought each file, so an older pick's late answer says nothing about it.
  const pickOf = useRef(new Map<string, number>());
  const refusePick = (pick: number, fileName: string, why: Failure) => {
    if (pickOf.current.get(fileName) === pick) refuse(fileName, why);
  };
  const [replaceWith, setReplaceWith] = useState<{ fileName: string; html: string; why: Failure } | null>(null);
  // Pre-import inspection panel (#1182): combines findings, safe fixes, and any name clash in one panel.
  const [checkDraft, setCheckDraft] = useState<ImportCheckDraft | null>(null);
  // A file is over the page: the drop overlay shows.
  // A file whose name an effect already has, waiting for another one. `why` is the refusal.
  const [renaming, setRenaming] = useState<{ file: File; name: string; why: Failure } | null>(null);
  const [stackPack, setStackPack] = useState<StackPackDraft | null>(null);
  const [stackExporting, setStackExporting] = useState(false);
  const [stackExportError, setStackExportError] = useState<{ id: string; error: Failure } | null>(null);
  const [dragging, setDragging] = useState(false);
  // The user effect that is about to be deleted.
  /** The effect whose delete is being asked about, and the stacks that use it (`null`: not known). */
  const [deleting, setDeleting] = useState<{ id: string; stacks: string[] | null } | null>(null);
  // The effect whose delete the daemon refused because a scene plays it, with its sentence.
  const [effectRefusal, setEffectRefusal] = useState<{ id: string; error: Failure; keepPresets: boolean } | null>(null);
  const [effectDeleting, setEffectDeleting] = useState(false);
  const [asking, setAsking] = useState<string | null>(null);
  // The starting-values autosave: what the last write is doing, shown beside the controls (#740).
  const [saveState, setSaveState] = useState<"idle" | "saving" | "saved" | "failed">("idle");
  // The write that failed, kept so "Try again" sends the same values (#740).
  const failedSave = useRef<{ id: string; batch: Values } | null>(null);
  // The failed files' list, folded away until it is asked for.
  const [showFailed, setShowFailed] = useState(false);
  // The editor: the effect whose code is open, the code being read, and the New from code
  // chooser. Only one of them is on screen at a time.
  const [editorTarget, setEditorTarget] = useState<EditorTarget | null>(null);
  const [editBusy, setEditBusy] = useState<string | null>(null);
  const [editError, setEditError] = useState<Failure | null>(null);
  // The effect whose source could not be read, so Try again retries that one and not whatever
  // the list happens to select later.
  const [editFailed, setEditFailed] = useState<{ id: string; name: string } | null>(null);
  const [newOpen, setNewOpen] = useState(false);
  const [newBusy, setNewBusy] = useState<string | null>(null);
  const [newError, setNewError] = useState<Failure | null>(null);
  // New effect's menu, hung under its key: a stack, a pattern or code (0.16.0).
  const [newMenu, setNewMenu] = useState(false);
  const newRef = useRef<HTMLSpanElement>(null);
  // The pattern being built or edited, in the inspector's room (the gallery becomes a strip).
  const [patternStep, setPatternStep] = useState<PatternStep | null>(null);
  // The pattern whose delete the daemon refused, with its sentence (it names the scenes).
  const [patternRefusal, setPatternRefusal] = useState<{ id: string; error: Failure } | null>(null);
  const [patternDeleting, setPatternDeleting] = useState(false);
  // The saved stack being asked about, and the one whose delete the daemon refused (#937 A-009):
  // the same question, Undo offer and refusal sentence an effect delete gives (#737).
  const [stackAsking, setStackAsking] = useState<string | null>(null);
  const [stackRefusal, setStackRefusal] = useState<{ id: string; error: Failure } | null>(null);
  const [stackDeleting, setStackDeleting] = useState(false);
  // Build mode is `?stack=<name>` on this route (D95.5.1).
  const [stackParam, goStack] = useStackParam();
  const openStack = (name: string) => goStack(name);
  // A group whose effect is a stack opens its builder, with the group it was tuned in.
  const openedFromGroup = useRef(false);
  useEffect(() => {
    if (openedFromGroup.current || !effectParam?.startsWith("stack:")) return;
    openedFromGroup.current = true;
    goStack(effectParam.slice("stack:".length));
    // The URL is read once at mount; `goStack` is the route's own setter.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [effectParam]);
  // The sheet's Back reaches the editor's unsaved prompt through this.
  const editorRef = useRef<EffectEditorHandle | null>(null);

  const pending = useRef<Values>({});
  /** The effect the waiting values were edited on. */
  const pendingFor = useRef<string | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const selectedRef = useRef<string | null>(null);
  const valuesRef = useRef<Values>({});
  // The values the daemon has: a failed edit goes back to these.
  const saved = useRef<Values>({});
  // The effect whose detail is on screen, for handlers defined above the detail state (#918).
  const loadedIdRef = useRef<string | null>(null);
  loadedIdRef.current = loaded?.id ?? null;
  useEffect(() => {
    selectedRef.current = selectedId;
  }, [selectedId]);
  useEffect(() => {
    valuesRef.current = values;
  }, [values]);

  // How many activations are on the wire: the Activate key and an edit to a stopped effect can each
  // send one, and the key stays busy until the last of them lands, not the first (#296 review).
  const [activations, setActivations] = useState(0);
  const activating = activations > 0;
  const startActivating = () => setActivations((n) => n + 1);
  const endActivating = () => setActivations((n) => Math.max(0, n - 1));

  // Writes already on their way — a debounced flush whose patch is out, a star toggle — and
  // their promises, so a delete can wait for them before capturing what is true at the delete
  // (#916 round 2): `flush` clears `pending` before its write answers, so awaiting nothing but
  // it would read the old values.
  const writesInFlight = useRef<Array<Promise<unknown>>>([]);
  const trackWrite = (write: Promise<unknown>): Promise<unknown> => {
    writesInFlight.current.push(write);
    void write.finally(() => {
      writesInFlight.current = writesInFlight.current.filter((w) => w !== write);
    });
    return write;
  };

  /** Waits until every write already on its way has settled. */
  const settleWrites = async () => {
    while (writesInFlight.current.length > 0) {
      await Promise.allSettled([...writesInFlight.current]);
    }
  };

  /** Sends the waiting values to the effect they were edited on, and to no other. */
  const flush = async () => {
    if (timer.current) clearTimeout(timer.current);
    timer.current = null;
    const id = pendingFor.current;
    const batch = pending.current;
    pending.current = {};
    pendingFor.current = null;
    if (!id || Object.keys(batch).length === 0) return;
    if (selectedRef.current === id) setSaveState("saving");
    const sending = trackWrite(
      (async () => {
        try {
          // The Effects page's controls are the effect's starting values: what the next group to
          // play it starts from. A group that already plays it keeps its own values.
          await api.patchEffectDefaults(id, batch);
          if (selectedRef.current === id) {
            saved.current = { ...saved.current, ...batch };
            // The write landed: the panel says so beside the values (#740).
            setSaveState("saved");
          }
          failedSave.current = null;
          clearWrite(id);
        } catch (e) {
          failWrite(id, e);
          // The control goes back to the value the daemon has: nothing fails silently. Only the
          // keys nobody edited again since this batch went out roll back (#918 A-114): an edit made
          // while the save was in flight is waiting in `pending` (or already on its way), and
          // resetting it would erase the person's newest change from the screen.
          if (selectedRef.current === id) {
            const waiting = pendingFor.current === id ? pending.current : {};
            const rolledBack: Values = {};
            const next = { ...valuesRef.current };
            for (const [key, value] of Object.entries(batch)) {
              const reedited =
                key in waiting || JSON.stringify(valuesRef.current[key]) !== JSON.stringify(value);
              if (reedited) continue;
              rolledBack[key] = value;
              const savedValue = saved.current[key];
              if (savedValue !== undefined) next[key] = savedValue;
              else delete next[key];
            }
            setValues(next);
            const hasWaiting = Object.keys(waiting).length > 0;
            setSaveState(hasWaiting ? "saving" : "failed");
            failedSave.current =
              Object.keys(rolledBack).length > 0 ? { id, batch: rolledBack } : null;
          }
        }
      })(),
    );
    await sending;
  };

  /** Sends the values of a failed write again, from the panel that made them (#740). */
  const retrySave = () => {
    const failed = failedSave.current;
    if (!failed) return;
    failedSave.current = null;
    // A newer edit for the same effect may already be waiting: the retry goes under it, so it
    // cannot be lost when the retry batch replaces `pending` (#918 A-114).
    pending.current =
      pendingFor.current === failed.id ? { ...failed.batch, ...pending.current } : failed.batch;
    pendingFor.current = failed.id;
    void flush();
  };

  // Load the detail (schema and current values) for the selected effect.
  useEffect(() => {
    if (!selectedId) return;
    let stop = false;
    api
      .effect(selectedId)
      .then((d) => {
        if (stop) return;
        setLoaded({ id: selectedId, detail: d });
        // A reload of the same effect (a preset landed, say) must not wipe an edit made while
        // the answer was out: keys edited since the last load keep the person's value, over
        // the answer's (#918). A different effect's values are never carried over.
        const sameEffect = loadedIdRef.current === selectedId;
        const carried: Values = {};
        if (sameEffect) {
          for (const [key, value] of Object.entries(valuesRef.current)) {
            if (JSON.stringify(value) !== JSON.stringify(saved.current[key])) carried[key] = value;
          }
          for (const [key, value] of Object.entries(
            pendingFor.current === selectedId ? pending.current : {},
          )) {
            carried[key] = value;
          }
        }
        setValues({ ...d.props, ...carried });
        saved.current = d.props;
        // A new effect's values: the last write's state was about another panel (#740).
        setSaveState("idle");
        failedSave.current = null;
        setReadError(null);
      })
      .catch((e: unknown) => {
        if (!stop) setReadError(caught(e));
      });
    return () => {
      stop = true;
      // A drag that is still waiting belongs to the effect it was made on: it goes there now,
      // before the next effect's values load.
      void flush();
    };
    // flush reads refs and stable setters only (failWrite/clearWrite are stable callbacks).
    // `activeId` is deliberately not a dependency (#918 A-113): when this window picked its own
    // effect, another window starting a different one must not reload this effect's values
    // under the person's hands. When nothing is picked, `selectedId` already follows it.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selectedId, reloadTick]);

  useEffect(
    () => () => {
      if (timer.current) clearTimeout(timer.current);
    },
    [],
  );

  const onChange = (key: string, value: PropValue) => {
    const id = selectedRef.current;
    // The panel still shows the previous effect while the next one loads (#918 A-122): an edit
    // made now belongs to neither and must not be sent to the effect whose name is not shown.
    if (loadedIdRef.current !== null && loadedIdRef.current !== id) return;
    // Values waiting for another effect go to it first; they never mix into this one's batch.
    if (pendingFor.current && pendingFor.current !== id) void flush();
    pendingFor.current = id;
    // An edit replaces what the failed write asked for: its message goes.
    clearWrite(id);
    setValues((prev) => ({ ...prev, [key]: value }));
    pending.current = { ...pending.current, [key]: value };
    // The change is waiting to be sent: the panel says so instead of the number alone (#740).
    setSaveState("saving");
    if (timer.current) clearTimeout(timer.current);
    timer.current = setTimeout(() => void flush(), PATCH_DEBOUNCE_MS);
  };

  // The saved file, byte for byte. Code an editor kept and never saved is not in it, so the
  // message names it (#1138).
  const exportEffect = async (id: string) => {
    setExporting(true);
    setExportError(null);
    setLeftOut(null);
    try {
      const { source, file_name } = await api.effectSource(id);
      downloadTextFile(file_name, source, "text/html;charset=utf-8");
      const unsaved = unsavedCodeAt(id, source);
      if (unsaved) {
        // A warning stands beside its control, not in the corner (#798).
        setLeftOut({
          id,
          text: `Exported ${file_name} without your unsaved code from ${unsaved}. To include it, open Edit code, recover it and save.`,
        });
      } else {
        notify(`Exported ${file_name}`);
      }
    } catch (e) {
      setExportError({ id, error: caught(e) });
    } finally {
      setExporting(false);
    }
  };

  // One pulse on each Activate button (desktop and sheet) once the effect is
  // on the lights (issue #187, rule 6).
  const { el: applyPulseEl, fire: pulseApply } = useSuccessPulse();
  const { el: applyPulseSheetEl, fire: pulseApplySheet } = useSuccessPulse();

  /**
   * Puts the books back after one Play on … press: only the groups whose plays this press
   * replaced are written, on the scene's newest revision, so later changes elsewhere stay.
   */
  const undoPlay = async (step: PlayStep) => {
    setUndoingPlay(true);
    setUndoPlayError(null);
    try {
      const answer = await api.scenes.list();
      const scene = answer.scenes.find((s) => s.id === step.sceneId);
      if (!scene) {
        // The scene is gone: nothing on it can be put back.
        setPlaySteps((cur) => cur.filter((s) => s !== step));
        return;
      }
      const back = new Map(step.groups.map((g) => [g.id, g]));
      const next = structuredClone(scene);
      let restored = 0;
      for (const g of next.groups) {
        const was = back.get(g.id);
        if (!was) continue;
        // A group another change has moved off this effect since is left as it is.
        if (!(g.plays.type === "effect" && g.plays.effect === step.effectId)) continue;
        g.plays = structuredClone(was.plays);
        restored += 1;
      }
      if (restored > 0) {
        await api.scenes.put(scene.id, { scene: next, expected_rev: scene.rev });
        setPlaySteps((cur) => cur.filter((s) => s !== step));
        await refreshAll();
      } else {
        setPlaySteps((cur) => cur.filter((s) => s !== step));
      }
    } catch (e) {
      setUndoPlayError({ effectId: step.effectId, error: caught(e) });
    } finally {
      setUndoingPlay(false);
    }
  };

  const activate = async (onGroups: string[] | null = null, preset: string | null = null) => {
    if (!selectedId) return;
    // Running is held while the next effect loads, for the same reason as the sliders (#918 A-122).
    if (loadedIdRef.current !== null && loadedIdRef.current !== selectedId) return;
    const id = selectedId;
    // What each group this press will change plays now: the way back after it lands.
    const before = activeScene;
    const targets =
      before && onGroups && onGroups.length > 0
        ? before.groups.filter((g) =>
            onGroups.some((name) => name.toLowerCase() === g.name.toLowerCase() || name === g.id),
          )
        : [];
    const step: PlayStep | null =
      before && targets.length > 0
        ? {
            sceneId: before.id,
            effectId: id,
            groups: targets
              .filter((g) => !(g.plays.type === "effect" && g.plays.effect === id))
              .map((g) => ({ id: g.id, name: g.name, plays: structuredClone(g.plays) })),
          }
        : null;
    clearWrite(id);
    startActivating();
    try {
      await api.activateEffect(id, {
        props: {},
        preset,
        // No group named is every group: a daemon from before scenes has no groups to name.
        // By id: two groups can carry the same name, and a name finds only the first.
        ...(onGroups && onGroups.length > 0 ? { groups: onGroups } : {}),
      });
      await refreshAll();
      if (step && step.groups.length > 0) {
        setPlaySteps((cur) => [...cur.slice(-19), step]);
        setUndoPlayError(null);
      }
      // One pulse once the effect is on the lights (issue #187, rule 6): it
      // fires only here, after the daemon confirmed — never from `running`,
      // so it cannot pulse on mount or when `activeId` changes.
      pulseApply();
      pulseApplySheet();
    } catch (e) {
      failWrite(id, e);
    } finally {
      endActivating();
    }
  };

  const detailRef = useRef<EffectDetail | null>(null);
  useEffect(() => {
    detailRef.current = loaded && loaded.id === selectedId ? loaded.detail : null;
  });

  /** Puts the daemon's answer to a preset change into the loaded detail. */
  const setUserPresets = (id: string, user_presets: EffectDetail["user_presets"]) => {
    setLoaded((l) => (l && l.id === id ? { ...l, detail: { ...l.detail, user_presets } } : l));
  };

  /** A preset another window removed or changed: say so and read the list again. */
  const gone = (message: string) => {
    notify(message, "warn");
    setReloadTick((t) => t + 1);
  };

  const applyPreset = async (name: string) => {
    const d = detailRef.current;
    if (!d) return;
    // A preset is a value of this effect, so it changes only the groups that already play it
    // (#1211). No group named is every group in the API, so never send that when the scene has
    // answered and none of its groups plays the effect. A daemon without scenes has no groups:
    // there the old call still plays on every light.
    const groups = playedGroups
      .filter((g) => g.plays.type === "effect" && g.plays.effect === d.schema.id)
      .map((g) => g.id);
    if (scenesAnswer !== null && groups.length === 0) {
      throw new Error("No group plays this effect. Play it on a group first.");
    }
    if (scenesAnswer === null && scenesError === null) {
      throw new Error("The scene is still being read. Try again in a moment.");
    }
    try {
      await api.activateEffect(d.schema.id, {
        props: {},
        preset: name,
        ...(groups.length > 0 ? { groups } : {}),
      });
    } catch (e) {
      if (e instanceof ApiFailure && e.status === 404) return gone("That preset was removed in another window");
      throw e;
    }
    setApplied(d.schema.id, name);
    // A preset that went on is a new attempt at the effect's values: its last failure goes.
    clearWrite(d.schema.id);
    await refreshAll();
    setReloadTick((t) => t + 1);
  };

  const savePreset = async (name: string) => {
    const d = detailRef.current;
    if (!d) return;
    const r = await api.createPreset(d.schema.id, {
      name,
      props: fillDefaults(d.schema.properties, valuesRef.current),
    });
    setUserPresets(d.schema.id, r.user_presets);
    setApplied(d.schema.id, name);
  };

  const updatePreset = async (name: string) => {
    const d = detailRef.current;
    const preset = d?.user_presets.find((p) => p.name === name);
    if (!d || !preset) return;
    try {
      const r = await api.replacePreset(d.schema.id, name, {
        rename_to: null,
        props: fillDefaults(d.schema.properties, valuesRef.current),
        expected: preset.props,
      });
      setUserPresets(d.schema.id, r.user_presets);
      setApplied(d.schema.id, name);
    } catch (e) {
      if (e instanceof ApiFailure && e.status === 404) return gone("That preset was removed in another window");
      if (e instanceof ApiFailure && e.status === 409) return gone("Changed in another window");
      throw e;
    }
  };

  const renamePreset = async (name: string, to: string) => {
    const d = detailRef.current;
    const preset = d?.user_presets.find((p) => p.name === name);
    if (!d || !preset) return;
    try {
      const r = await api.replacePreset(d.schema.id, name, {
        rename_to: to,
        props: preset.props,
        expected: preset.props,
      });
      setUserPresets(d.schema.id, r.user_presets);
      if (appliedName(d.schema.id) === name) setApplied(d.schema.id, to);
    } catch (e) {
      if (e instanceof ApiFailure && e.status === 404) return gone("That preset was removed in another window");
      throw e;
    }
  };

  const duplicatePreset = async (name: string) => {
    const d = detailRef.current;
    const preset = d?.user_presets.find((p) => p.name === name);
    if (!d || !preset) return;
    const copy = nextFreeName(name, [d.schema.presets, d.user_presets]);
    const r = await api.createPreset(d.schema.id, { name: copy, props: preset.props });
    setUserPresets(d.schema.id, r.user_presets);
  };

  const deletePreset = async (name: string) => {
    const d = detailRef.current;
    const preset = d?.user_presets.find((p) => p.name === name);
    if (!d || !preset) return;
    const id = d.schema.id;
    const wasApplied = appliedName(id) === name;
    try {
      const r = await api.deletePreset(id, name);
      setUserPresets(id, r.user_presets);
    } catch (e) {
      if (e instanceof ApiFailure && e.status === 404) return gone("That preset was removed in another window");
      throw e;
    }
    // The live values stay as they are; they just no longer belong to a preset.
    if (wasApplied) setApplied(id, null);
    // One way back, in the one place a message that comes and goes belongs: the notification
    // lane. It works once, and it is on screen for the eight seconds it always was (#366).
    let used = false;
    const putBack = async () => {
      if (used) return;
      used = true;
      try {
        const r = await api.createPreset(id, { name, props: preset.props });
        setUserPresets(id, r.user_presets);
        if (wasApplied) setApplied(id, name);
        // The store appends, so the preset comes back at the end of the list.
      } catch (e) {
        used = false;
        throw e;
      }
    };
    notify(`Deleted ${name}`, "info", {
      label: "Undo",
      onClick: () => void putBack().catch((e: unknown) => notify(toastText(e), "down")),
    }, { lifeMs: UNDO_MS });
  };

  const toggleFavorite = async (id: string, favorite: boolean) => {
    setFavPop(id);
    setTimeout(() => setFavPop(null), 260);
    clearWrite(null);
    // Tracked like a flush (#916 round 2): a delete right after the star must wait for it.
    const sending = trackWrite(
      (async () => {
        try {
          await api.setFavorite(id, { favorite });
          // The open effect holds its own copy of the star.
          setLoaded((l) => (l && l.id === id ? { ...l, detail: { ...l.detail, favorite } } : l));
          await refreshAll();
        } catch (e) {
          failWrite(null, e);
        }
      })(),
    );
    await sending;
  };

  const exportStack = async (id: string, name: string) => {
    setStackExporting(true);
    setStackExportError(null);
    try {
      const pack = await api.exportStack(id);
      const fileName = stackExportFileName(name);
      downloadTextFile(fileName, JSON.stringify(pack, null, 2), "application/json;charset=utf-8");
      notify(stackExportedSentence(fileName, pack));
    } catch (e) {
      setStackExportError({ id, error: caught(e) });
    } finally {
      setStackExporting(false);
    }
  };

  /** Counts the picks: an answer about an older one is dropped. */
  const importSeq = useRef(0);

  const previewStackPack = async (file: File) => {
    const seq = importSeq.current;
    setImporting(true);
    setStackPack(null);
    try {
      checkStackPackSize(file.name, file.size);
      const text = await file.text();
      const pack = parseStackPackText(file.name, text);
      const preview = await api.importStack(
        {
          pack,
          replace_stack: false,
          rename_effects: {},
          replace_effects: false,
          remap_missing_areas: false,
        },
        true,
      );
      if (seq !== importSeq.current) return;
      const effectRenames: Record<string, string> = {};
      for (const clash of preview.effect_clashes) {
        effectRenames[clash.file_name] = clash.suggested_name;
      }
      setStackPack({
        fileName: file.name,
        pack,
        preview,
        stackName: preview.suggested_stack_name ?? preview.stack_name,
        replaceStack: false,
        effectRenames,
        replaceEffects: false,
        remapMissingAreas: preview.missing_areas.length > 0,
        error: null,
      });
    } catch (e) {
      refusePick(seq, file.name, caught(e));
    } finally {
      if (seq === importSeq.current) setImporting(false);
    }
  };

  const confirmStackPack = async () => {
    if (!stackPack) return;
    const seq = importSeq.current;
    const stale = () => seq !== importSeq.current;
    setImporting(true);
    setStackPack({ ...stackPack, error: null });
    try {
      const renameEffects: Record<string, string> = {};
      for (const clash of stackPack.preview.effect_clashes) {
        if (stackPack.replaceEffects && clash.can_replace) continue;
        const nextName = (stackPack.effectRenames[clash.file_name] ?? "").trim();
        if (nextName) renameEffects[clash.file_name] = nextName;
      }
      const renameTo =
        stackPack.preview.stack_clash && !stackPack.replaceStack
          ? stackPack.stackName.trim()
          : undefined;
      const result = await api.importStack({
        pack: stackPack.pack,
        ...(renameTo ? { rename_to: renameTo } : {}),
        replace_stack: stackPack.replaceStack,
        rename_effects: renameEffects,
        replace_effects: stackPack.replaceEffects,
        remap_missing_areas: stackPack.remapMissingAreas,
      });
      await refreshAll();
      notify(`Imported stack "${result.stack_name}"`);
      if (stale()) return;
      setStackPack(null);
      setPicked(result.stack_id);
    } catch (e) {
      if (stale()) refusePick(seq, stackPack.fileName, caught(e));
      else setStackPack({ ...stackPack, error: caught(e) });
    } finally {
      if (!stale()) setImporting(false);
    }
  };

  /**
   * The check, asked again a few times while the service is checking another file; `null` when
   * another pick made the question moot.
   */
  const inspectWhenFree = async (body: { file_name: string; html: string }, stale: () => boolean) => {
    for (let tries = 1; ; tries += 1) {
      try {
        return await api.inspectEffect(body);
      } catch (e) {
        const busy = e instanceof ApiFailure && e.status === 503;
        if (!busy) throw e;
        if (stale()) return null;
        if (tries >= INSPECT_TRIES) throw e;
        await new Promise((resolve) => setTimeout(resolve, (e.retryAfterMs ?? 1000) * tries));
        if (stale()) return null;
      }
    }
  };

  /**
   * Checks a new HTML file with `POST /api/v1/effects/inspect` before importing (#1182).
   * Clean files import immediately with no extra click. Findings, load errors, or
   * name clashes open one inline panel where the name clash prompt lives.
   */
  const startImport = async (file: File) => {
    importSeq.current += 1;
    const seq = importSeq.current;
    const stale = () => seq !== importSeq.current;
    pickOf.current.set(file.name, seq);
    // A refusal on screen stays: it moves out of the question this pick takes away.
    if (renaming) refuse(renaming.file.name, renaming.why);
    if (replaceWith) refuse(replaceWith.fileName, replaceWith.why);
    if (checkDraft) {
      const failed = checkDraft.inspect.ok ? null : loadRefusal(checkDraft.inspect);
      const why = checkDraft.error ?? failed;
      if (why) refuse(checkDraft.fileName, why);
    }
    if (stackPack?.error) refuse(stackPack.fileName, stackPack.error);
    setRefusals((list) => list.filter((r) => r.fileName !== file.name));
    setRenaming(null);
    setReplaceWith(null);
    setCheckDraft(null);
    if (isStackPackFileName(file.name)) {
      await previewStackPack(file);
      return;
    }
    setStackPack(null);
    setImporting(true);
    try {
      const html = await file.text();
      const inspect = await inspectWhenFree({ file_name: file.name, html }, stale);
      if (!inspect) return;
      if (stale()) {
        // Another file was picked meanwhile; a file that does not load is still said.
        if (!inspect.ok) refusePick(seq, file.name, loadRefusal(inspect));
        return;
      }
      const needsReview =
        !inspect.ok ||
        inspect.diagnostics.length > 0 ||
        inspect.omitted > 0 ||
        !!inspect.clash;
      if (!needsReview) {
        await sendImport(file, false, undefined, html);
        return;
      }
      const clash = inspect.clash ?? null;
      const suggested =
        clash?.kind === "name_taken"
          ? freeName(titleOf(html) || fileStem(file.name), getSnap().effects ?? [])
          : "";
      setCheckDraft({ file, fileName: file.name, html, inspect, rename: suggested, clash, error: null });
    } catch (e) {
      refusePick(seq, file.name, caught(e));
    } finally {
      if (!stale()) setImporting(false);
    }
  };

  /**
   * Sends an HTML effect to the daemon. A clash with a file of the person's asks for a replace
   * first; a name another effect has asks for another one, which `name` then carries.
   */
  const sendImport = async (file: File, replace: boolean, name?: string, preReadHtml?: string, keepDraft?: ImportCheckDraft) => {
    const seq = importSeq.current;
    setImporting(true);
    try {
      const html = preReadHtml ?? (await file.text());
      const r = await api.importEffect({ file_name: file.name, html, replace, ...(name !== undefined && { name }) });
      await refreshAll();
      // When the load took too long the reply carries its own sentence (saved, will be
      // tried again) in place of the effect's description, so the library entry, if any, does
      // not match it. That sentence is in no list anywhere, so it is said; an effect that
      // did land is in the library on screen, and the list says it.
      const inLibrary = (getSnap().effects ?? []).some(
        (e) => e.id === r.effect.id && e.description === r.effect.description,
      );
      if (!inLibrary) notify(r.effect.description);
      // Another file was picked meanwhile: what is on screen is about that one.
      if (seq !== importSeq.current) return;
      setCheckDraft(null);
      setRenaming(null);
      setReplaceWith(null);
      setPicked(r.effect.id);
    } catch (e) {
      if (seq !== importSeq.current) {
        refusePick(seq, file.name, caught(e));
        return;
      }
      const taken = e instanceof ApiFailure && e.code === "name_taken";
      const html = preReadHtml ?? (await file.text());
      if (taken || (name !== undefined && e instanceof ApiFailure && e.status === 422 && !isEffectFileFault(e))) {
        // The field stays for as long as the name is the thing to change.
        const suggested =
          name ?? freeName(titleOf(html) || fileStem(file.name), getSnap().effects ?? []);
        if (keepDraft) {
          // The refusal itself is shown from `error`; the clash only says which keys to offer.
          const clash: EffectImportClash = { kind: "name_taken", message: "" };
          setCheckDraft({
            ...keepDraft,
            rename: suggested,
            clash: taken ? clash : keepDraft.clash,
            error: caught(e),
          });
          setRenaming(null);
          setReplaceWith(null);
          return;
        }
        setRenaming({ file, name: suggested, why: caught(e) });
        setReplaceWith(null);
        return;
      }
      if (e instanceof ApiFailure && e.status === 409) {
        if (keepDraft) {
          setCheckDraft({
            ...keepDraft,
            clash: { kind: "file_exists", message: "" },
            error: caught(e),
          });
          setRenaming(null);
          setReplaceWith(null);
          return;
        }
        setRenaming(null);
        setReplaceWith({ fileName: file.name, html, why: caught(e) });
      } else {
        setCheckDraft(null);
        setRenaming(null);
        setReplaceWith(null);
        refuse(file.name, caught(e));
      }
    } finally {
      if (seq === importSeq.current) setImporting(false);
    }
  };

  /** Opens the delete question, which names the stacks that will be drawn without the effect. */
  const askDelete = async (id: string) => {
    // Held while another effect's detail is still the one on screen (#918 A-122): the question
    // names the effect shown, so it must never open for the id selected behind it.
    if (loadedIdRef.current !== null && loadedIdRef.current !== id) return;
    setAsking(id);
    let stacks: string[] | null = null;
    try {
      stacks = await stacksUsing(id);
    } catch {
      // The question says the stacks could not be checked; the delete is still the person's.
    }
    setAsking(null);
    setDeleting({ id, stacks });
  };

  /**
   * Removes a user effect. The one that is playing asks first; one a scene plays is refused by
   * the daemon with its sentence, shown beside a key that sends the forced delete.
   */
  const deleteEffect = async (id: string, keepPresets = false, force = false) => {
    // The delete goes only to the effect whose detail is on screen (#918 A-122).
    if (loadedIdRef.current !== null && loadedIdRef.current !== id) return;
    setDeleting(null);
    setEffectRefusal(null);
    setEffectDeleting(true);
    clearWrite(null);
    // What is true at the delete is captured, not the detail as it loaded: edits since then may
    // still be in their debounce (flushed here first) and the star may have been toggled since,
    // so the loaded detail's values would reverse both on Undo (#916 review). A write already
    // on its way is waited for too (#916 round 2): flushing sends what is pending, but a patch
    // or a star whose debounce already fired is in flight and `pending` no longer holds it.
    await flush();
    await settleWrites();
    let fresh: EffectDetail | null = null;
    try {
      fresh = await api.effect(id);
    } catch {
      fresh = null;
    }
    const name = fresh?.schema.name ?? detailRef.current?.schema.name ?? id;
    // What the delete takes with the file — starting values, the star, the presets — is held
    // here so Undo can replay it onto the re-imported effect (#916). `props` is the saved values
    // over the schema defaults, which is what the defaults write expects. A detail that could
    // not be read leaves Undo to say which pieces it could not put back.
    const heldDetail = fresh
      ? {
          props: { ...fresh.props },
          favorite: fresh.favorite,
          user_presets: fresh.user_presets.map((p) => ({ name: p.name, props: { ...p.props } })),
        }
      : null;
    const detailLost = fresh === null;
    // The file's source is read before the delete, so the offer to Undo can put the effect
    // back exactly as it was (#737). Without a source the delete still goes, with no offer.
    let held: { file_name: string; source: string } | null = null;
    try {
      const read = await api.effectSource(id);
      held = { file_name: read.file_name, source: read.source };
    } catch {
      // A source that cannot be read is not a reason to keep a file the user asked to remove.
    }
    try {
      await api.deleteEffect(id, keepPresets, force);
      await refreshAll();
      // The panel follows the library: a detail for an id that is gone offers actions that can
      // only fail, and two regions of the screen would disagree about the delete (#737).
      if (selectedRef.current === id) {
        setPicked(null);
        setLoaded(null);
        setValues({});
      }
      const keep = held;
      if (keep) {
        // One way back, in the notification lane, for the life of the offer (#737).
        let used = false;
        const putBack = async () => {
          if (used) return;
          used = true;
          try {
            const r = await api.importEffect({
              file_name: keep.file_name,
              html: keep.source,
              replace: false,
              // The deleted file may have been the person's own copy of a shipped effect.
              over_shipped: true,
            });
            // The import brings the file back; its starting values, star and presets were
            // deleted with it, so they are replayed onto the new id (#916). A piece that
            // fails is named in a warning rather than failing the whole put-back.
            if (heldDetail) {
              const newId = r.effect.id;
              const missing: string[] = [];
              try {
                await api.patchEffectDefaults(newId, heldDetail.props);
              } catch {
                missing.push("starting values");
              }
              if (heldDetail.favorite) {
                try {
                  await api.setFavorite(newId, { favorite: true });
                } catch {
                  missing.push("star");
                }
              }
              if (!keepPresets) {
                for (const preset of heldDetail.user_presets) {
                  try {
                    await api.createPreset(newId, { name: preset.name, props: preset.props });
                  } catch {
                    missing.push(`preset “${preset.name}”`);
                  }
                }
              }
              if (missing.length > 0) {
                notify(`${name} is back, but its ${missing.join(", ")} could not be put back`, "warn");
              }
            } else if (detailLost) {
              // The detail could not be read before the delete, so nothing was captured to
              // replay: the file is back, and what went with it is named rather than silent.
              const missing = ["starting values", "star", ...(keepPresets ? [] : ["presets"])];
              notify(`${name} is back, but its ${missing.join(", ")} could not be put back`, "warn");
            }
            setPicked(r.effect.id);
            await refreshAll();
          } catch (e) {
            used = false;
            throw e;
          }
        };
        notify(`Deleted ${name}`, "info", {
          label: "Undo",
          onClick: () => void putBack().catch((e: unknown) => notify(toastText(e), "down")),
        }, { lifeMs: UNDO_MS });
      }
    } catch (e) {
      if (e instanceof ApiFailure && e.status === 409 && !force) {
        setEffectRefusal({ id, error: caught(e), keepPresets });
      } else {
        failWrite(null, e);
      }
    } finally {
      setEffectDeleting(false);
    }
  };

  /** The failed file whose delete is being asked about. */
  const [confirmFailed, setConfirmFailed] = useState<string | null>(null);
  const [fileError, setFileError] = useState<{ file: string; error: Failure } | null>(null);
  const filePlace = useInlinePlace();
  const failedOpen = useRef(showFailed);
  useEffect(() => {
    failedOpen.current = showFailed;
  }, [showFailed]);
  // The popover shut: its line goes with it.
  if (fileError && !showFailed) setFileError(null);
  /** Focus moves to the safe answer when the question opens, and back to Delete file when it is kept. */
  const keepFailedRef = useRef<HTMLButtonElement>(null);
  const keptFailed = useRef<string | null>(null);
  useEffect(() => {
    if (confirmFailed !== null) keepFailedRef.current?.focus();
    else if (keptFailed.current !== null) {
      const file = keptFailed.current;
      keptFailed.current = null;
      Array.from(document.querySelectorAll<HTMLElement>("[data-failed-delete]")).find((el) => el.dataset.failedDelete === file)?.focus();
    }
  }, [confirmFailed]);

  /** Removes a file that did not load, by the id its file name makes (#735). */
  const deleteFailedFile = async (file: string) => {
    const id = `html:${file.replace(/\.html$/i, "")}`;
    setFileError(null);
    try {
      await api.deleteEffect(id);
      await refreshAll();
      notify(`Deleted ${file}`);
    } catch (e) {
      filePlace(`${file} was not deleted:`, e, () => setFileError({ file, error: caught(e) }), () => failedOpen.current);
    }
  };

  /** The library's ids, so a new file's name can be checked before Save writes anything. */
  const libraryIds = (effects ?? []).map((e) => e.id);

  /**
   * Switches the inspector into the code editor for one effect (D2.2). The detail is optional:
   * Try again after a failed read asks for the effect itself, so it retries what failed even
   * when the list has moved on.
   */
  const startEdit = (id: string, detail?: EffectDetail) => {
    // A slider edit still waiting to be sent belongs to the saved effect; a draft would answer
    // its PATCH with a 404, so it is dropped here rather than fired into the editor.
    if (timer.current) clearTimeout(timer.current);
    timer.current = null;
    pending.current = {};
    pendingFor.current = null;
    // What Export said about unsaved code is about the code as it was (#1138).
    setLeftOut(null);
    setNewOpen(false);
    setEditError(null);
    setEditFailed({ id, name: detail?.schema.name ?? id });
    setEditBusy(id);
    Promise.resolve(detail ?? api.effect(id))
      .then((loaded) =>
        api.effectSource(id).then((source) => {
          setEditBusy(null);
          setEditFailed(null);
          setEditorTarget({
            id,
            name: loaded.schema.name,
            fileName: source.file_name,
            source: source.source,
            props: loaded.props,
            schema: loaded.schema,
            presets: loaded.schema.presets,
            userPresets: loaded.user_presets,
          });
        }),
      )
      .catch((e: unknown) => {
        setEditBusy(null);
        setEditError(caught(e));
      });
  };

  /** Try again on the panel: the same effect that failed, not the one selected now. */
  const retryEdit = () => {
    const failed = editFailed;
    setEditError(null);
    if (failed) startEdit(failed.id);
  };

  /** New HTML effect > Start from a template (#1161): opens the starter source without saving. */
  const startTemplate = (template: StarterEffect) => {
    setNewOpen(false);
    setNewError(null);
    setEditorTarget({
      id: null,
      name: template.title,
      fileName: fileNameForName(template.title, libraryIds),
      source: template.source,
      props: {},
      schema: null,
      presets: [],
      userPresets: [],
    });
  };

  /** New from code > Blank (D2.3): the minimal file the docs show. */
  const startBlank = () => {
    setNewOpen(false);
    setNewError(null);
    setEditorTarget({
      id: null,
      name: "My effect",
      fileName: blankFileName(libraryIds),
      source: BLANK_EFFECT,
      props: {},
      schema: null,
      presets: [],
      userPresets: [],
    });
  };

  /** New from code > Copy: the source from the route, licence line and all, under a new name. */
  const startCopy = (id: string) => {
    setNewBusy(id);
    setNewError(null);
    api
      .effectSource(id)
      .then((source) => {
        const name = `${titleOf(source.source) || "Effect"} copy`;
        setNewBusy(null);
        setNewOpen(false);
        setEditorTarget({
          id: null,
          name,
          fileName: copyFileName(source.file_name, libraryIds),
          source: withTitle(source.source, name),
          props: {},
          schema: null,
          presets: [],
          userPresets: [],
        });
      })
      .catch((e: unknown) => {
        setNewBusy(null);
        setNewError(caught(e));
      });
  };

  /** The editor is done: the page shows the saved effect. */
  const closeEditor = () => {
    setEditorTarget(null);
    setEditBusy(null);
    setEditError(null);
    setEditFailed(null);
    setNewOpen(false);
  };

  /** Save succeeded: the library reads again and the saved effect is the one on screen. */
  const finishSave = (saved: SavedEffect) => {
    setEditorTarget(null);
    setEditBusy(null);
    setEditError(null);
    setEditFailed(null);
    setPicked(saved.id);
    void refreshAll();
    if (saved.startError) {
      notify(toastText(saved.startError, `${saved.name} is saved, but it did not start:`), "warn");
    }
  };

  // The pane is not the inspector: a code editor, or a pattern being built or edited.
  const editing = editorTarget !== null || patternStep !== null;

  const q = query.trim();
  // The search is loose: the words may come in any order, one letter may be wrong, and a word
  // may match the description. The letters that matched are marked in the name.
  const list = (effects ?? [])
    .map((e, i) => ({ effect: e, match: matchEffect(q, e.name, e.description, i) }))
    .filter((row) => {
      if (row.match === null) return false;
      if (filter === "favorites" && !row.effect.favorite) return false;
      if (categories.length === 0) return true;
      const cat = categoryOf(row.effect.id);
      return cat !== null && categories.includes(cat);
    })
    .sort((a, b) => (b.match?.score ?? 0) - (a.match?.score ?? 0));
  // A filtered list that came out empty is not an empty library: the card names the inputs and
  // the title keeps the library's size instead of agreeing that there is nothing.
  const librarySize = effects?.length ?? 0;
  const countShown = list.length === 0 && librarySize > 0 ? librarySize : list.length;
  const effectWord = (n: number) => (n === 1 ? "effect" : "effects");
  const categoryLabels = categories.map(
    (c) => EFFECT_CATEGORIES.find((option) => option.value === c)?.label ?? c,
  );
  const filterSentence = [
    q ? `for “${q}”` : "",
    categoryLabels.length > 0 ? `in ${categoryLabels.join(" or ")}` : "",
    filter === "favorites" ? (categoryLabels.length > 0 ? "among Favorites" : "in Favorites") : "",
  ]
    .filter(Boolean)
    .join(" ");
  // A clear key disappears once it has done its job: the keyboard goes to the search field
  // instead of falling to the page.
  const searchRef = useRef<HTMLInputElement>(null);
  const clearQuery = () => {
    setQuery("");
    searchRef.current?.focus();
  };
  const clearFilters = () => {
    clearQuery();
    setCategories([]);
    setFilter("all");
  };
  /**
   * The gallery is one Tab stop (#723): arrows move focus across the tiles and write nothing. The
   * selected effect's tile holds the stop until the keyboard moves inside the grid.
   */
  const galleryRef = useRef<HTMLDivElement | null>(null);
  const selectedAt = list.findIndex((row) => row.effect.id === selectedId);
  const roving = useRovingList({
    container: galleryRef,
    count: list.length,
    axis: "grid",
    active: selectedAt < 0 ? 0 : selectedAt,
  });
  /**
   * The star is the pointer's shortcut (#723): the gallery is one Tab stop, so each star leaves
   * the Tab order. By keyboard the selected effect's star in the Inspector does the same job.
   * IconButton takes no tabIndex of its own, so the button is taken out here.
   */
  useEffect(() => {
    galleryRef.current?.querySelectorAll<HTMLElement>(".effect-card-fav").forEach((star) => {
      star.tabIndex = -1;
    });
  });
  // While the next effect's detail is in flight the previous one stays on screen, so the preview
  // is never blank; the Activate button waits for the real one.
  const detail = loaded ? loaded.detail : null;
  const stale = loaded !== null && loaded.id !== selectedId;
  // The hold on the panel's controls while the next effect loads (#918 A-122). It arrives after
  // a short delay, so a load that answers quickly never flashes it; when it does arrive it
  // holds through `busy`/`aria-disabled` and the guards above, never through `disabled` on a
  // control that holds the keyboard focus (the #993 rule).
  const [held, setHeld] = useState(false);
  useEffect(() => {
    if (!stale) {
      setHeld(false);
      return;
    }
    const timer = setTimeout(() => setHeld(true), 200);
    return () => clearTimeout(timer);
  }, [stale]);
  /** The groups of the active scene that play this effect, with their own values (#741). */
  const appliedGroups: { id: string; name: string; props: Props }[] =
    selectedId === null
      ? []
      : playedGroups.flatMap((g) =>
          g.plays.type === "effect" && g.plays.effect === selectedId
            ? [{ id: g.id, name: g.name, props: g.plays.props }]
            : [],
        );
  const playingHere = appliedGroups.map((g) => g.id);
  // A daemon without scenes has no groups to read: its one active effect is the running one.
  const running =
    selectedId !== null &&
    (playingHere.length > 0 ||
      (scenesAnswer === null && activeEffects.includes(selectedId)));
  const isPlaying = (id: string) =>
    playingIds.has(id) || (scenesAnswer === null && activeEffects.includes(id));
  const needsInput = detail ? detail.schema.needs.screen || detail.schema.needs.audio : false;
  // Nothing can run until there is a scene with a group to play on.
  const noScene = status !== null && !status.active_scene;
  // The lights are paused: an effect can still be assigned to a group, but no light is driven,
  // so the tiles and the detail say "paused" instead of "running" (#741).
  const outputPaused = status?.power === "paused";
  const selectedFailure = selectedId !== null ? (failedByEffect.get(selectedId) ?? null) : null;
  // The preview's caption: its live feed follows the effect the daemon's preview frames belong to
  // (a failing script still draws its own picture), and a paused output sends no frames (#741).
  const previewLive =
    detail !== null && previewingEffect(status) === detail.schema.id && !outputPaused;

  // Which preset the values on screen mean, and whether they have moved off it. The rail and the
  // strip read it from the same place.
  const runningPreset = useMemo(
    () => (detail && !stale ? runningOf(detail, { ...detail.props, ...values }) : null),
    // runningOf also reads the name applied last, which every handler above changes together
    // with the list or the values
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [detail, stale, values, reloadTick],
  );
  const runningKey = runningPreset ? `${runningPreset.name}|${runningPreset.modified}` : "";
  useEffect(() => {
    if (detail && !stale) {
      // Values that equal a preset are that preset from now on: moving a slider then marks it
      // modified instead of dropping its name.
      if (runningPreset && !runningPreset.modified) setApplied(detail.schema.id, runningPreset.name);
      setShown(detail.schema.id, runningPreset);
    }
    // runningKey stands for runningPreset
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [detail?.schema.id, stale, runningKey]);

  const pick = (id: string) => {
    setSelectedId(id);
    // A read that failed belongs to the effect it was for: picking anything else drops it.
    setEditError(null);
    setEditFailed(null);
    // A failed favourite or delete was said on the page the user has now moved on from.
    clearWrite(null);
  };

  /** A saved pattern, whole, by its id: the gallery tile and the inspector are drawn from it. */
  const patternDoc = (id: string | null): Pattern | null =>
    id === null ? null : (patterns ?? []).find((p) => p.id === id) ?? null;

  /** A pattern's tile opens its editor on it, as a stack's tile opens the builder. */
  const openPattern = (id: string) => {
    const document = patternDoc(id);
    // The document has not arrived yet (the list is still on its way): the inspector takes the id
    // and shows the pattern when it lands.
    if (document === null) {
      pick(id);
      return;
    }
    setNewOpen(false);
    setPatternStep({ kind: "open", pattern: document, fresh: false });
  };

  /** A pattern from the device step: all off, built on the kind that was chosen. */
  const startPattern = (builtOn: BuiltOn) => {
    setPatternStep({ kind: "open", pattern: emptyPattern(builtOn), fresh: true });
  };

  /**
   * Removes a pattern. The daemon refuses while a scene plays it and its sentence names the
   * scenes, so the refusal is shown beside a key that sends the forced delete. The document and
   * its star are held before the delete, so the message after it offers one Undo that puts both
   * back.
   */
  const deletePattern = async (id: string, force = false) => {
    // Held while the panel shows another effect than the one selected (#918 A-122).
    if (selectedRef.current !== id) return;
    setPatternDeleting(true);
    clearWrite(null);
    const before = detailRef.current?.schema.id === id ? detailRef.current : null;
    const name = before?.schema.name ?? id.replace(/^pattern:/, "");
    let starRemoved = before?.favorite ?? false;
    // The whole document, held before the delete, as an effect's source is (#737). Without it
    // the delete still goes, with a plain message and no offer.
    let held: Pattern | null = null;
    try {
      held = await api.pattern(id);
    } catch {
      held = patternDoc(id);
    }
    try {
      const removed = await api.deletePattern(id, force);
      starRemoved = starRemoved || removed.favorite_removed;
      setPatternRefusal(null);
      setPatternStep(null);
      // The selected pattern is gone: the inspector goes back to what the list has.
      setPicked(null);
      await refreshAll();
      const keep = held;
      if (keep) {
        // One way back, in the notification lane, for the life of the offer.
        let used = false;
        const putBack = async () => {
          if (used) return;
          used = true;
          try {
            await stillGone(() => api.pattern(id), name);
            await api.putPattern(id, keep);
            const missing: string[] = [];
            if (starRemoved) {
              try {
                await api.setFavorite(id, { favorite: true });
              } catch {
                missing.push("star");
              }
            }
            if (missing.length > 0) {
              notify(`${name} is back, but its ${missing.join(", ")} could not be put back`, "warn");
            }
            setPicked(id);
            await refreshAll();
          } catch (e) {
            used = false;
            throw e;
          }
        };
        notify(`Deleted ${name}`, "info", {
          label: "Undo",
          onClick: () => void putBack().catch((e: unknown) => notify(toastText(e), "down")),
        }, { lifeMs: UNDO_MS });
      } else {
        notify(`Deleted ${name}`);
      }
    } catch (e) {
      if (e instanceof ApiFailure && e.status === 409) setPatternRefusal({ id, error: caught(e) });
      else failWrite(null, e);
    } finally {
      setPatternDeleting(false);
    }
  };

  /**
   * Removes a saved stack, as an effect delete does (#937 A-009, #737): the whole document is
   * held before the delete so the Undo offer can put it back exactly, with its presets and its
   * star replayed onto the restored id. The daemon refuses while a scene plays the stack and
   * its sentence names the scenes, so the refusal is shown beside a key that forces it.
   */
  const deleteSavedStack = async (id: string, force = false) => {
    // Held while the panel shows another effect than the one selected (#918 A-122).
    if (selectedRef.current !== id) return;
    setStackDeleting(true);
    setStackAsking(null);
    clearWrite(null);
    // What is true at the delete is captured, not the detail as it loaded (#916): a star toggled
    // or a preset saved since would otherwise be reversed on Undo.
    let fresh: EffectDetail | null = null;
    try {
      fresh = await api.effect(id);
    } catch {
      fresh = null;
    }
    const name = fresh?.schema.name ?? detailRef.current?.schema.name ?? id;
    const heldDetail = fresh
      ? {
          favorite: fresh.favorite,
          user_presets: fresh.user_presets.map((p) => ({ name: p.name, props: { ...p.props } })),
        }
      : null;
    // The document itself, held before the delete, as an effect's source is (#737). Without it
    // the delete still goes, with no offer.
    let held: Stack | null = null;
    try {
      held = (await api.stack(id)).stack;
    } catch {
      // A stack that cannot be read is not a reason to keep one the user asked to remove.
    }
    try {
      const removed = await api.deleteStack(id, force);
      setStackRefusal(null);
      await refreshAll();
      // The panel follows the library, as after an effect delete (#737).
      if (selectedRef.current === id) {
        setPicked(null);
        setLoaded(null);
        setValues({});
      }
      if (removed.note) notify(removed.note, "warn");
      const keep = held;
      if (keep) {
        // One way back, in the notification lane, for the life of the offer (#737).
        let used = false;
        const putBack = async () => {
          if (used) return;
          used = true;
          try {
            await stillGone(() => api.stack(id), name);
            await api.putStack(id, keep);
            // The document is back; its presets and star left with the delete, so they are
            // replayed. A piece that fails is named rather than failing the whole put-back.
            const missing: string[] = [];
            if (heldDetail) {
              if (heldDetail.favorite) {
                try {
                  await api.setFavorite(id, { favorite: true });
                } catch {
                  missing.push("star");
                }
              }
              for (const preset of heldDetail.user_presets) {
                try {
                  await api.createPreset(id, { name: preset.name, props: { ...preset.props } });
                } catch {
                  missing.push(`preset “${preset.name}”`);
                }
              }
            } else {
              // The detail could not be read before the delete, so nothing was captured to
              // replay: named rather than silent, as an effect's Undo does (#916).
              missing.push("presets", "star");
            }
            if (missing.length > 0) {
              notify(`${name} is back, but its ${missing.join(", ")} could not be put back`, "warn");
            }
            setPicked(id);
            await refreshAll();
          } catch (e) {
            used = false;
            throw e;
          }
        };
        notify(`Deleted ${name}`, "info", {
          label: "Undo",
          onClick: () => void putBack().catch((e: unknown) => notify(toastText(e), "down")),
        }, { lifeMs: UNDO_MS });
      }
    } catch (e) {
      if (e instanceof ApiFailure && e.status === 409 && !force) {
        setStackRefusal({ id, error: caught(e) });
      } else {
        failWrite(null, e);
      }
    } finally {
      setStackDeleting(false);
    }
  };

  // The files that did not load: the key in the toolbar says how many, and the list is behind it.
  const failedRef = useRef<HTMLSpanElement>(null);

  // A refresh that failed after the list was read does not take the gallery away: the cards stay
  // and the page says they may be old. Only a list that was never read has an error frame.
  const listStale = effects !== null && effectsError !== null;
  const galleryState: LoadState =
    effects === null
      ? effectsError && !retrying
        ? "error"
        : "loading"
      : list.length === 0
        ? "empty"
        : "ready";
  const gallery = (
    <LoadFrame
      className="stack"
      state={galleryState}
      shape={<EffectGalleryShape />}
      label="Loading the effects"
      error={
        <ErrorPanel
          title="The effects could not be read"
          summary="canvas-rgb could not read the effect list. Nothing was changed."
          error={effectsError}
          onRetry={() => void retryEffects()}
        />
      }
      empty={
        <div className="stack">
          <Panel className="effect-empty">
            {effects !== null && effects.length === 0 ? (
              // There is no effect at all: the filter is not the reason. The import key is in
              // the panel too, so the sentence's action is beside it.
              <EmptyState
                icon={<Waveform size={22} />}
                title="No effects yet"
                action={
                  <FileButton
                    accept=".html,.json,text/html,application/json"
                    icon={<UploadSimple size={16} />}
                    variant="primary"
                    label="Import an effect"
                    onFile={(file) => void startImport(file)}
                  >
                    Import an effect
                  </FileButton>
                }
              >
                This machine has no effect to run. Import an HTML effect to add one.
              </EmptyState>
            ) : (
              // A filter emptied the list: the card repeats the inputs that are on and offers
              // the one action that clears them.
              <EmptyState
                icon={<MagnifyingGlass size={22} />}
                title="No effect matches that"
                action={
                  <Button size="sm" icon={<X size={14} />} onClick={clearFilters}>
                    Clear the search and filters
                  </Button>
                }
              >
                No effect found{filterSentence ? ` ${filterSentence}` : ""}.
              </EmptyState>
            )}
          </Panel>
        </div>
      }
    >
    <div
      className="effect-gallery"
      role="list"
      aria-label="Effects"
      ref={galleryRef}
      onKeyDown={roving.onKeyDown}
    >
      {list.map((row, i) => {
        const e = row.effect;
        const html = e.id.startsWith("html:");
        const stackEffect = e.id.startsWith("stack:");
        // A pattern is the third kind of library entry: its tile is its own dots (0.16.0).
        const patternEffect = e.kind === "pattern" || e.id.startsWith(PATTERN_ID_PREFIX);
        const patternBody = patternEffect ? patternDoc(e.id) : null;
        const selected = e.id === selectedId;
        return (
          <Enter key={e.id} delay={Math.min(i, 8) * 26}>
            <div className="effect-card" role="listitem" data-selected={selected ? "true" : "false"}>
              <button
                type="button"
                className="effect-card-open"
                // One stop for the whole grid; the arrows cross it (the hook sets the tabIndex).
                data-roving-item=""
                // The visible name comes first, so voice control can say what is on the tile
                // (#729).
                aria-label={
                  stackEffect
                    ? `${e.name}, edit stack`
                    : patternEffect
                      ? `${e.name}, edit pattern`
                      : e.name
                }
                aria-current={selected ? "true" : undefined}
                aria-disabled={editing ? "true" : undefined}
                data-tip={editing ? "Finish editing to open another effect" : undefined}
                aria-description={editing ? "Finish editing to open another effect" : undefined}
                onClick={() => {
                  // The gallery is a strip while the editor is open: it never steals the edit.
                  if (editing) return;
                  // A stack's tile opens its builder (D95.5.1); the inspector is for its summary.
                  if (stackEffect) {
                    openStack(e.id.slice("stack:".length));
                    return;
                  }
                  // A pattern's tile opens its editor, as a stack's opens the builder.
                  if (patternEffect) {
                    openPattern(e.id);
                    return;
                  }
                  pick(e.id);
                }}
              >
                <span className="effect-card-preview">
                  {patternEffect ? (
                    // The dots, in the pattern's own colours: its document, or its shape all off
                    // while the list is on its way. Never a thumbnail request.
                    <>
                      <PatternTile
                        pattern={patternBody ?? emptyPattern(e.built_on ?? { led_count: 1, arrangement: "strip" })}
                        size="md"
                      />
                      {/* What it was built on, on the picture: the footer stays one line, as a
                          canvas effect's does, so every card in a row is the same height. */}
                      <span className="effect-card-kind">
                        {kindWords((patternBody ?? e).built_on ?? { led_count: 1, arrangement: "strip" })}
                      </span>
                    </>
                  ) : (
                    <Thumb id={e.id} size="md" label={e.name} live={selected} />
                  )}
                </span>
                <span className="effect-card-meta">
                  <span className="effect-card-text">
                    <span className="effect-card-name">
                      <Highlighted text={e.name} ranges={row.match?.ranges ?? []} />
                    </span>
                    {row.match?.excerpt && (
                      <span className="effect-card-excerpt">
                        <Highlighted text={row.match.excerpt.text} ranges={row.match.excerpt.ranges} />
                      </span>
                    )}
                  </span>
                  {html && <Chip html>HTML</Chip>}
                  {stackEffect && <Chip className="chip-stack">Stack</Chip>}
                  {patternEffect && <Chip className="chip-pattern">Pattern</Chip>}
                  {isPlaying(e.id) && (
                    <span
                      className={`effect-card-badge ${styles.effectCardBadge}`}
                      data-paused={outputPaused ? "true" : "false"}
                      data-failed={failedByEffect.has(e.id) ? "true" : undefined}
                      data-tip={failedByEffect.get(e.id)}
                    >
                      <span className="effect-card-badge-dot" aria-hidden="true" />
                      {failedByEffect.has(e.id) ? "failed" : outputPaused ? "paused" : "running"}
                    </span>
                  )}
                </span>
              </button>
              <span className="effect-card-fav-wrap">
                <IconButton
                  label={e.favorite ? `Unfavorite ${e.name}` : `Favorite ${e.name}`}
                  pressed={e.favorite}
                  className={favPop === e.id ? "effect-card-fav pop" : "effect-card-fav"}
                  icon={<Star size={16} weight={e.favorite ? "fill" : "regular"} />}
                  onClick={() => void toggleFavorite(e.id, !e.favorite)}
                />
              </span>
            </div>
          </Enter>
        );
      })}
    </div>
    </LoadFrame>
  );

  const isStack = selectedId?.startsWith("stack:") ?? false;
  // A pattern is a library entry of its own kind (0.16.0): its own preview, and no property list.
  const isPattern = selectedId?.startsWith(PATTERN_ID_PREFIX) ?? false;
  const selectedPattern = isPattern ? patternDoc(selectedId) : null;
  /** The pattern's shape, from its document or from its library row while the document loads. */
  const patternShape: BuiltOn = selectedPattern?.built_on ??
    effects?.find((e) => e.id === selectedId)?.built_on ?? { led_count: 1, arrangement: "strip" };

  const playBack = detail ? lastPlayStep(playSteps, detail.schema.id, activeScene?.id ?? null) : null;

  const detailNormal = (
    <div className="stack">
      {noScene && (
        <EmptyState
          icon={<SquaresFour size={24} />}
          title="No scene to run on yet"
          action={
            <ButtonLink href="/" variant="primary" size="sm">
              Open Scenes
            </ButtonLink>
          }
        >
          The effects are still here, ready for one.
        </EmptyState>
      )}
      {!(noScene && !detail) && (
      <LoadFrame
        className="stack"
        state={detail ? "ready" : readError ? "error" : "loading"}
        shape={<EffectDetailShape />}
        label="Loading the effect"
        error={
          <ErrorPanel
            title="The effect could not be read"
            summary="canvas-rgb could not read that effect. The others are still here."
            error={readError}
            onRetry={() => {
              setReadError(null);
              setReloadTick((t) => t + 1);
            }}
          />
        }
      >
      {detail && (
        <>
          <Panel className="rd-eff-head">
            <div className="rd-eff-head-row">
              <div className="effect-live" data-stale={stale ? "true" : "false"}>
                {isPattern ? (
                  // A pattern has no picture: its dots are the preview, drawn from its colours.
                  <PatternTile pattern={selectedPattern ?? emptyPattern(patternShape)} size="lg" />
                ) : needsInput ? (
                  <Thumb id={detail.schema.id} size="lg" label={detail.schema.name} live />
                ) : (
                  <div className="effect-live-frame" key={detail.schema.id}>
                    <EffectPreview id={detail.schema.id} label={`Preview of ${detail.schema.name}`} note />
                  </div>
                )}
              </div>
              {/* The name gets its own row across the head (#933 A-278): beside the picture a very
                  long name was squeezed to about a word per line, pushing Play far down. */}
              <div className="rd-eff-name-row">
                <h2 className="effect-title">{detail.schema.name}</h2>
                <div className="row-wrap">
                  {detail.schema.needs.screen && <Chip icon={<MonitorPlay size={14} />}>Screen capture</Chip>}
                  {detail.schema.needs.audio && <Chip icon={<Waveform size={14} />}>Audio input</Chip>}
                  {selectedId?.startsWith("html:") && <Chip html>HTML effect</Chip>}
                  {isStack && <Chip className="chip-stack">Stack</Chip>}
                  {isPattern && <Chip className="chip-pattern">Pattern</Chip>}
                  <StateDot tone={selectedFailure ? "down" : running && !outputPaused ? "ok" : "mute"}>
                    {selectedFailure ? "Failed" : running ? (outputPaused ? "Paused" : "Running") : "Idle"}
                  </StateDot>
                </div>
              </div>
              <div className="rd-eff-head-text">
                <PlayOn
                  effect={detail.schema.id}
                  groups={groups}
                  playing={playingHere}
                  groupsKnown={groupsKnown}
                  html={(selectedId?.startsWith("html:") ?? false) || stackHtml}
                  busy={activating || held}
                  pulseRef={applyPulseEl}
                  onPlay={(names) => void activate(names)}
                />
                {playBack && (
                  <Button
                    size="sm"
                    variant="ghost"
                    icon={<ArrowUUpLeft size={14} />}
                    busy={undoingPlay}
                    disabled={held}
                    aria-label={`Undo play: put ${playBackWords(playBack, effects)}`}
                    title={`Undo play: put ${playBackWords(playBack, effects)}`}
                    onClick={() => void undoPlay(playBack)}
                  >
                    Undo
                  </Button>
                )}
                {undoPlayError?.effectId === detail.schema.id && (
                  <ErrorState
                    compact
                    context="Could not put the previous effect back:"
                    error={undoPlayError.error}
                  />
                )}
              </div>
              <Chip
                className="rd-eff-fav"
                pressed={detail.favorite}
                label={detail.favorite ? `Unfavorite ${detail.schema.name}` : `Favorite ${detail.schema.name}`}
                onClick={() => void toggleFavorite(detail.schema.id, !detail.favorite)}
              >
                <Star size={16} weight={detail.favorite ? "fill" : "regular"} aria-hidden="true" />
              </Chip>
            </div>
            {selectedFailure && (
              <ErrorState compact className={styles.effectFailure} message={`The effect is failing: ${selectedFailure}`} />
            )}
            {/* The description is one line: the whole sentence is in its tooltip. */}
            <div className="rd-eff-foot">
              <p
                ref={cutFocus}
                className="dim rd-eff-desc"
                data-tip={detail.schema.description ?? undefined}
                data-tip-cut=""
              >
                {detail.schema.description}
              </p>
              <p className={`effect-live-note ${styles.liveNote}`}>
                {isPattern ? "Dots" : needsInput ? "Live frame" : previewLive ? "Live" : "Not live"}
              </p>
            </div>
            {isPattern && (
              <div className="effect-delete">
                {patternRefusal?.id === selectedId ? (
                  <>
                    {/* The daemon's own sentence: it names the scenes that play it. */}
                    <ErrorState compact error={patternRefusal.error} />
                    <AccessKeyRow className="row-wrap">
                      <Button
                        variant="danger"
                        size="sm"
                        busy={patternDeleting || held}
                        data-access-key="d"
                        aria-keyshortcuts="Alt+D"
                        onClick={() => void deletePattern(detail.schema.id, true)}
                      >
                        <KeyLabel text="Delete anyway" letter="d" />
                      </Button>
                      <Button variant="ghost" size="sm" data-access-key="k" aria-keyshortcuts="Alt+K" onClick={() => setPatternRefusal(null)}>
                        <KeyLabel text="Keep it" letter="k" />
                      </Button>
                    </AccessKeyRow>
                  </>
                ) : (
                  <>
                    <div className="row-wrap effect-edit-row">
                      <Button
                        variant="ghost"
                        size="sm"
                        icon={<PencilSimple size={16} />}
                        busy={held}
                        onClick={() => openPattern(detail.schema.id)}
                      >
                        Edit pattern
                      </Button>
                    </div>
                    {/* The rare destructive key stands apart from the frequent one, in the
                        danger look, so a slip toward Edit pattern cannot land on it (#757). */}
                    <div className={`row-wrap ${styles.effectDeleteRow}`}>
                      <Button
                        variant="danger"
                        size="sm"
                        icon={<Trash size={16} />}
                        busy={patternDeleting || held}
                        onClick={() => void deletePattern(detail.schema.id)}
                      >
                        Delete pattern
                      </Button>
                    </div>
                  </>
                )}
              </div>
            )}
            {isStack && (
              <div className="effect-delete">
                {stackRefusal?.id === selectedId ? (
                  <>
                    {/* The daemon's own sentence: it names the scenes that play the stack. */}
                    <ErrorState compact error={stackRefusal.error} />
                    <AccessKeyRow className="row-wrap">
                      <Button
                        variant="danger"
                        size="sm"
                        busy={stackDeleting || held}
                        data-access-key="d"
                        aria-keyshortcuts="Alt+D"
                        onClick={() => void deleteSavedStack(detail.schema.id, true)}
                      >
                        <KeyLabel text="Delete anyway" letter="d" />
                      </Button>
                      <Button variant="ghost" size="sm" data-access-key="k" aria-keyshortcuts="Alt+K" onClick={() => setStackRefusal(null)}>
                        <KeyLabel text="Keep it" letter="k" />
                      </Button>
                    </AccessKeyRow>
                  </>
                ) : stackAsking === selectedId ? (
                  <>
                    <span>
                      {running ? `${detail.schema.name} is playing. ` : ""}
                      {`Delete ${detail.schema.name}? `}
                      {detail.user_presets.length > 0
                        ? `It has ${detail.user_presets.length} preset${detail.user_presets.length === 1 ? "" : "s"} of yours, and its favorite goes with it; the message after it offers Undo.`
                        : "Its presets and favorite go with it; the message after it offers Undo."}
                    </span>
                    <AccessKeyRow className="row-wrap">
                      <Button
                        variant="danger"
                        size="sm"
                        busy={stackDeleting || held}
                        data-access-key="d"
                        aria-keyshortcuts="Alt+D"
                        onClick={() => void deleteSavedStack(detail.schema.id)}
                      >
                        <KeyLabel text={`Delete ${detail.schema.name}`} letter="d" />
                      </Button>
                      <Button variant="ghost" size="sm" data-access-key="k" aria-keyshortcuts="Alt+K" onClick={() => setStackAsking(null)}>
                        <KeyLabel text="Keep it" letter="k" />
                      </Button>
                    </AccessKeyRow>
                  </>
                ) : (
                  /* The destructive key is its own group at the foot of the panel, in the
                      danger look: never a neighbour of Edit stack (#757, #937 A-009). */
                  <div className={`row-wrap ${styles.effectDeleteRow}`}>
                    <Button
                      variant="danger"
                      size="sm"
                      icon={<Trash size={16} />}
                      busy={stackDeleting || held}
                      onClick={() => setStackAsking(selectedId)}
                    >
                      Delete stack
                    </Button>
                  </div>
                )}
              </div>
            )}
            {selectedId?.startsWith("html:") && (
                <div className="effect-delete">
                  {effectRefusal?.id === selectedId ? (
                    <>
                      {/* The daemon's own sentence: it names the scenes that play it. */}
                      <ErrorState compact error={effectRefusal.error} />
                      <AccessKeyRow className="row-wrap">
                        <Button
                          variant="danger"
                          size="sm"
                          busy={effectDeleting || held}
                          data-access-key="d"
                          aria-keyshortcuts="Alt+D"
                          onClick={() => void deleteEffect(detail.schema.id, effectRefusal.keepPresets, true)}
                        >
                          <KeyLabel text="Delete anyway" letter="d" />
                        </Button>
                        <Button variant="ghost" size="sm" data-access-key="k" aria-keyshortcuts="Alt+K" onClick={() => setEffectRefusal(null)}>
                          <KeyLabel text="Keep it" letter="k" />
                        </Button>
                      </AccessKeyRow>
                    </>
                  ) : deleting?.id === selectedId ? (
                    <>
                      <span>
                        {running ? `${detail.schema.name} is playing. ` : ""}
                        {`Delete ${detail.schema.name}? ${stackUse(deleting.stacks)}`}
                        {detail.user_presets.length > 0
                          ? `It has ${detail.user_presets.length} preset${detail.user_presets.length === 1 ? "" : "s"} of yours, and its file is removed from the effects folder.`
                          : "Its file is removed from the effects folder; the message after it offers Undo."}
                      </span>
                      <AccessKeyRow className="row-wrap">
                        <Button
                          variant="danger"
                          size="sm"
                          busy={effectDeleting || held}
                          data-access-key="d"
                          aria-keyshortcuts="Alt+D"
                          onClick={() => void deleteEffect(selectedId, false, false)}
                        >
                          <KeyLabel
                            text={detail.user_presets.length > 0 ? "Delete with presets" : `Delete ${detail.schema.name}`}
                            letter="d"
                          />
                        </Button>
                        {detail.user_presets.length > 0 && (
                          <Button
                            size="sm"
                            busy={effectDeleting || held}
                            data-access-key="p"
                            aria-keyshortcuts="Alt+P"
                            onClick={() => void deleteEffect(selectedId, true, false)}
                          >
                            <KeyLabel text="Keep presets" letter="p" />
                          </Button>
                        )}
                        <Button variant="ghost" size="sm" data-access-key="k" aria-keyshortcuts="Alt+K" onClick={() => setDeleting(null)}>
                          <KeyLabel text="Keep it" letter="k" />
                        </Button>
                      </AccessKeyRow>
                    </>
                  ) : (
                    <>
                      <div className="row-wrap effect-edit-row">
                        <Button
                          variant="ghost"
                          size="sm"
                          icon={<PencilSimple size={16} />}
                          busy={held}
                          onClick={() => startEdit(selectedId, detail)}
                        >
                          Edit code
                        </Button>
                        <Button
                          variant="ghost"
                          size="sm"
                          icon={<DownloadSimple size={16} />}
                          busy={exporting}
                          onClick={() => void exportEffect(selectedId)}
                        >
                          Export
                        </Button>
                      </div>
                      {exportError?.id === selectedId && (
                        <ErrorState
                          compact
                          className="effect-export-note"
                          context="Could not export this effect."
                          error={exportError.error}
                        />
                      )}
                      {leftOut?.id === selectedId && (
                        <p className="effect-export-note" role="status">
                          {leftOut.text}
                        </p>
                      )}
                      {/* The destructive key is its own group at the foot of the panel, in the
                          danger look: never a neighbour of the key it is mistaken for (#757). */}
                      <div className={`row-wrap ${styles.effectDeleteRow}`}>
                        <Button
                          variant="danger"
                          size="sm"
                          icon={<Trash size={16} />}
                          busy={asking === selectedId || held}
                          onClick={() => void askDelete(selectedId)}
                        >
                          Delete effect
                        </Button>
                      </div>
                    </>
                  )}
                </div>
              )}
          </Panel>

          {/* A pattern has no settings in 0.16.0, and so no presets: the strip is not for it. */}
          {!isPattern && (
            <PresetStrip
              builtIn={detail.schema.presets}
              user={detail.user_presets}
              defs={detail.schema.properties}
              live={{ ...detail.props, ...values }}
              running={runningPreset}
              disabled={held}
              onApply={applyPreset}
              onSave={savePreset}
              onUpdate={updatePreset}
              onReset={applyPreset}
              onRename={renamePreset}
              onDuplicate={duplicatePreset}
              onDelete={deletePreset}
            />
          )}

          <Panel title={isPattern ? "Pattern" : isStack ? "Layers" : "Starting values"}>
            {isPattern ? (
              <div className="stack" style={{ gap: "var(--s2)" }}>
                <p className="dim" style={{ margin: 0 }}>
                  A color for every LED of one device. Every device of its kind plays it whole,
                  and one built for another count or shape is fitted and says so.
                </p>
                {/* Not clamped (#933 A-110): the sentence ends mid-word under the two-line class,
                    with no way to read the rest. Edit pattern is in the head, once. */}
                <p className="dim" style={{ margin: 0 }}>
                  Group brightness and the master controls apply as they do to any effect; there
                  are no settings of the pattern&apos;s own.
                </p>
              </div>
            ) : isStack ? (
              <div className="stack" style={{ gap: "var(--s2)" }}>
                {/* The layer list is shown once, here (#933 A-280): the head already carries the
                    description line, so printing it again above the chips named the layers twice. */}
                <div className="row-wrap">
                  {stackLayerNames(detail.schema).map((name) => (
                    <Chip key={name}>{name}</Chip>
                  ))}
                </div>
                <p className="dim" style={{ margin: 0 }}>
                  A stack keeps its layers, blends and areas in its own builder; the values have
                  no controls here.
                </p>
                <div className="row-wrap">
                  <Button
                    variant="primary"
                    size="sm"
                    busy={held}
                    onClick={() => openStack(detail.schema.id.slice("stack:".length))}
                    icon={<PencilSimple size={14} />}
                  >
                    Edit stack
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    icon={<DownloadSimple size={14} />}
                    busy={stackExporting}
                    disabled={held || stackExporting}
                    onClick={() => void exportStack(detail.schema.id, detail.schema.name)}
                  >
                    Export
                  </Button>
                  <PlayOn
                    effect={detail.schema.id}
                    groups={groups}
                    playing={playingHere}
                    groupsKnown={groupsKnown}
                    html={stackHtml}
                    busy={activating || held}
                    size="sm"
                    pulseRef={applyPulseSheetEl}
                    onPlay={(names) => void activate(names)}
                  />
                </div>
                {stackExportError?.id === detail.schema.id && (
                  <ErrorState
                    compact
                    className="effect-export-note"
                    context="Could not export this stack."
                    error={stackExportError.error}
                  />
                )}
              </div>
            ) : (
              <>
                <AppliedValues
                  defs={detail.schema.properties}
                  starting={values}
                  groups={appliedGroups}
                  groupsKnown={groupsKnown}
                  scenePlaying={activeScene !== null}
                />
                <PropertyControls
                  schema={detail.schema}
                  values={values}
                  onChange={onChange}
                  busy={held}
                />
              </>
            )}
            {!isStack && !isPattern && (
              <p className="mute eff-starting-values">
                Starting values. A group keeps its own.
                {saveState !== "idle" && (
                  <>
                    {" "}
                    <span className={styles.saveState} data-state={saveState} role="status">
                      {saveState === "saving" ? (
                        <>
                          <WaitMark busy label="Saving the starting values" /> Saving
                        </>
                      ) : saveState === "saved" ? (
                        "Saved"
                      ) : (
                        "Not saved"
                      )}
                    </span>
                  </>
                )}
                {saveState === "failed" && (
                  <>
                    {" "}
                    <Button size="sm" variant="ghost" onClick={retrySave}>
                      Try again
                    </Button>
                  </>
                )}
              </p>
            )}
            {(shownWriteError ?? readError) && (
              <ErrorState compact error={shownWriteError ?? readError} style={{ marginTop: "var(--s2)" }} />
            )}
          </Panel>
        </>
      )}
      </LoadFrame>
      )}
    </div>
  );

  // Edit mode (D2.2): the inspector becomes the editor, and nothing else about the page moves.
  const editorPane = (
    <div className="eff-pane">
      {patternStep ? (
        patternStep.kind === "choose" ? (
          <BuildOnStep
            lights={lights ?? []}
            devices={devices ?? undefined}
            onChoose={startPattern}
            onCancel={() => setPatternStep(null)}
          />
        ) : (
          <PatternNew
            // A saved pattern and a new one on the same shape are two pages, never one document.
            key={`${patternStep.pattern.id}:${patternStep.fresh ? "new" : "saved"}`}
            pattern={patternStep.pattern}
            fresh={patternStep.fresh}
            taken={(patterns ?? []).map((pattern) => pattern.id)}
            onClose={() => setPatternStep(null)}
            onSaved={(saved) => {
              setPatternStep(null);
              setPicked(saved.id);
            }}
          />
        )
      ) : editorTarget ? (
        <EffectEditor
          key={editorTarget.id ?? `new:${editorTarget.fileName}`}
          ref={editorRef}
          target={editorTarget}
          onClose={closeEditor}
          onSaved={finishSave}
        />
      ) : newOpen ? (
        <NewEffectChooser
          effects={effects ?? []}
          busy={newBusy}
          error={newError}
          onTemplate={startTemplate}
          onBlank={startBlank}
          onCopy={startCopy}
          onCancel={() => setNewOpen(false)}
        />
      ) : editError ? (
        <ErrorPanel
          title="The code could not be read"
          summary="canvas-rgb could not read that effect's file. Nothing was changed."
          error={editError}
          onRetry={retryEdit}
        />
      ) : (
        <LoadFrame className="stack" state="loading" shape={<EffectDetailShape />} label="Loading the code">
          <span />
        </LoadFrame>
      )}
    </div>
  );
  const detailPane =
    editorTarget || newOpen || patternStep || editBusy || editError ? editorPane : detailNormal;
  // A library that was not read (or was read and holds no effect) has nothing to inspect: no
  // effect is shown until the list is there, and a failed read shows nothing in its place.
  const hideInspector =
    (effects === null && effectsError !== null && !retrying) ||
    (effects !== null && effects.length === 0 && detailPane === detailNormal);

  // Build mode: the builder takes the whole page, and the strip carries its own title and keys.
  if (stackParam !== null) {
    return (
      <StackBuilder
        initialName={stackParam}
        groupHref={groupHref}
        groupName={groupName}
        onClose={() => goStack(null, { replace: true })}
        onName={(name) => goStack(name, { replace: true })}
        onWriteCode={() => {
          goStack(null, { replace: true });
          setNewOpen(true);
        }}
      />
    );
  }

  return (
    <div
      className="rd-page rd-effects"
      onDragOver={(e) => {
        e.preventDefault();
        // A drop would replace a file the editor is about to save.
        if (!editing) setDragging(true);
      }}
      onDragLeave={(e) => {
        if (e.currentTarget === e.target) setDragging(false);
      }}
      onDrop={(e) => {
        e.preventDefault();
        setDragging(false);
        if (editing) return;
        const file = e.dataTransfer.files?.[0];
        if (file) void startImport(file);
      }}
    >
      <PageTitle
        title="Effects"
        context={
          effects === null || listStale ? undefined : (
            <span className="fig" data-testid="effect-count">
              <AnimatedNumber value={countShown} /> {effectWord(countShown)}
            </span>
          )
        }
      />
      <BarContextMirror className="fig">
        {effects === null && !effectsError
          ? "Loading the effects"
          : effects === null || listStale
            ? "Effects could not be read"
            : `${countShown} ${effectWord(countShown)}`}
      </BarContextMirror>
      <PageActions>
        {groupHref && (
          <ButtonLink
            className="rd-secondary"
            href={groupHref}
            variant="ghost"
            size="sm"
            icon={<CaretLeft size={15} />}
            label={groupName ? `Back to ${groupName}` : "Back to the scene"}
          >
            <span className="rd-btn-text">{groupName ? `Back to ${groupName}` : "Back to the scene"}</span>
          </ButtonLink>
        )}
        <span ref={newRef} className="row-wrap">
          <Button
            data-bar-primary=""
            data-short="New"
            size="sm"
            variant="primary"
            icon={<Plus size={15} />}
            disabled={editing}
            aria-expanded={newMenu}
            aria-haspopup="menu"
            // The words hide on a phone; the name stays "New effect", not the tooltip.
            aria-label="New effect"
            title={editing ? "Finish editing first" : "A stack, a pattern, or an HTML effect"}
            onClick={() => setNewMenu((open) => !open)}
          >
            <span className="rd-btn-text" data-short="New">New effect</span>
            <CaretDown size={12} aria-hidden="true" />
          </Button>
        </span>
        <span className="rd-secondary">
        <FileButton
          accept=".html,.json,text/html,application/json"
          icon={<UploadSimple size={16} />}
          disabled={editing}
          busy={importing}
          label="Import"
          onFile={(file) => void startImport(file)}
        >
          <span className="rd-btn-text">Import</span>
        </FileButton>
        </span>
        {/* B10: the keys that do not fit the bar are in the one overflow menu. */}
        <BarOverflow>
          {groupHref && (
            <ButtonLink href={groupHref} variant="ghost" size="sm" icon={<CaretLeft size={15} />} label={groupName ? `Back to ${groupName}` : "Back to the scene"}>
              <span className="rd-btn-text">{groupName ? `Back to ${groupName}` : "Back to the scene"}</span>
            </ButtonLink>
          )}
          <FileButton accept=".html,.json,text/html,application/json" icon={<UploadSimple size={16} />} disabled={editing} busy={importing} label="Import" onFile={(file) => void startImport(file)}>
            <span className="rd-btn-text">Import</span>
          </FileButton>
        </BarOverflow>
      </PageActions>

      {/* New effect's three ways in. The menu is a popover, so opening it takes no room in the
          page and nothing under the pointer moves; code sits behind it rather than behind a
          second overflow menu, which would be a second name for the same place. */}
      <NewEffectMenu
        anchor={newRef}
        open={newMenu}
        disabled={editing}
        onClose={() => setNewMenu(false)}
        onStack={() => {
          setNewMenu(false);
          openStack("new");
        }}
        onPattern={() => {
          setNewMenu(false);
          setNewError(null);
          setNewOpen(false);
          setPatternStep({ kind: "choose" });
        }}
        onCode={() => {
          setNewMenu(false);
          setNewError(null);
          setNewOpen(true);
        }}
      />

      {dragging && (
        <div className="drop-overlay" aria-hidden="true">
          <div className="drop-card">
            <FileHtml size={26} />
            <span>Drop an .html effect or .canvas-stack.json stack to add it</span>
          </div>
        </div>
      )}

      <div className="effect-toolbar">
        <Segmented<"all" | "favorites">
          label="Filter effects"
          value={filter}
          options={[
            { value: "all", label: "All" },
            { value: "favorites", label: "Favorites" },
          ]}
          onChange={setFilter}
        />
        <span className="effect-categories" role="group" aria-label="Filter by category">
          {EFFECT_CATEGORIES.map((c) => (
            <Chip
              key={c.value}
              pressed={categories.includes(c.value)}
              title={c.hint}
              onClick={() =>
                setCategories((cur) =>
                  cur.includes(c.value) ? cur.filter((value) => value !== c.value) : [...cur, c.value],
                )
              }
            >
              {c.label}
            </Chip>
          ))}
        </span>
        {/* The field keeps its name on screen after a query is typed; the prompt is an example
            of what can be typed, not the label (LA14). */}
        <span className={s.searchField}>
          <span className={s.searchLabel} aria-hidden="true">
            Search effects
          </span>
          <span className="effect-search">
            <MagnifyingGlass className="effect-search-icon" size={14} aria-hidden="true" />
            <input
              ref={searchRef}
              className={styles.searchInput}
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => {
                // The field's own Escape clears it, as the clear key does (CT-69).
                if (e.key === "Escape" && query !== "") {
                  e.preventDefault();
                  setQuery("");
                }
              }}
              placeholder="Name or description"
              aria-label="Search effects"
            />
            {query !== "" && (
              <span className={styles.searchClear}>
                <IconButton
                  size="sm"
                  label="Clear the search"
                  icon={<X size={14} aria-hidden="true" />}
                  onClick={clearQuery}
                />
              </span>
            )}
          </span>
        </span>
        {/* The files that did not load: a key that says how many, and the list behind it. */}
        {failed.length > 0 && (
          <span ref={failedRef} className="rd-failed-anchor">
            <button
              type="button"
              className="chip rd-failed-chip"
              aria-expanded={showFailed}
              onClick={() => setShowFailed((v) => !v)}
            >
              <Warning size={14} aria-hidden="true" />
              {failed.length} file{failed.length === 1 ? "" : "s"} did not load
            </button>
          </span>
        )}
        <Popover
          anchor={failedRef}
          open={showFailed}
          onClose={() => {
            setShowFailed(false);
            setConfirmFailed(null);
          }}
          label="The files that did not load"
        >
          <div className="stack" style={{ gap: "var(--s2)" }}>
            {failed.map((f) => (
              <div key={f.file} className={styles.failedItem}>
                <p className="failed-line">
                  <span className="fig">{f.file}</span> did not load.
                  <ErrorState compact error={f.error} className="failed-error" />
                </p>
                {/* The row offers what can be done about the file, not only why it failed (#735). */}
                <div className="row-wrap">
                  <FileButton
                    accept=".html,text/html"
                    icon={<UploadSimple size={14} />}
                    label={`Replace ${f.file}`}
                    onFile={(file) => void sendImport(file, true)}
                  >
                    Replace file
                  </FileButton>
                  {confirmFailed === f.file ? null : (
                    <Button
                      variant="ghost"
                      size="sm"
                      icon={<Trash size={14} />}
                      data-failed-delete={f.file}
                      onClick={() => setConfirmFailed(f.file)}
                    >
                      Delete file
                    </Button>
                  )}
                </div>
                {/* A file that did not load cannot be read back, so its delete has no Undo: ask first. */}
                {confirmFailed === f.file && (
                  <div className="stack" style={{ gap: "var(--s15)" }}>
                    <span>Delete {f.file} from the effects folder? This cannot be undone.</span>
                    <div className="row-wrap">
                      <Button
                        variant="danger"
                        size="sm"
                        data-access-key="d"
                        aria-keyshortcuts="Alt+D"
                        onClick={() => {
                          setConfirmFailed(null);
                          void deleteFailedFile(f.file);
                        }}
                      >
                        <KeyLabel text={`Delete ${f.file}`} letter="d" />
                      </Button>
                      <Button
                        variant="ghost"
                        size="sm"
                        data-access-key="k"
                        aria-keyshortcuts="Alt+K"
                        ref={keepFailedRef}
                        onClick={() => {
                          keptFailed.current = f.file;
                          setConfirmFailed(null);
                        }}
                      >
                        <KeyLabel text="Keep it" letter="k" />
                      </Button>
                    </div>
                  </div>
                )}
                {/* Under the keys, so Delete file does not move from under the pointer (#798). */}
                {fileError?.file === f.file && (
                  <ErrorState
                    compact
                    error={fileError.error}
                    context={`${f.file} was not deleted:`}
                    next="Press Delete file again."
                  />
                )}
              </div>
            ))}
          </div>
        </Popover>
      </div>

      {refusals.length > 0 && (
        <div className="import-note" data-tone="down" data-refused="">
          {refusals.map((r) => (
            <div key={r.fileName} className="import-refusal">
              <span className="fig dim">{r.fileName}</span>
              <ErrorState compact error={r.why} />
              <Button
                variant="ghost"
                size="sm"
                onClick={() => setRefusals((list) => list.filter((other) => other !== r))}
              >
                Close
              </Button>
            </div>
          ))}
        </div>
      )}

      {(stackPack || checkDraft || renaming || replaceWith) && (
        <div
          className="import-note"
          data-tone={!stackPack && checkDraft && !checkDraft.inspect.ok ? "down" : "ask"}
          data-name={renaming ? "" : undefined}
          data-check={checkDraft ? "" : undefined}
          data-stack-pack={stackPack ? "" : undefined}
        >
          {stackPack ? (
            <StackPackPanel
              draft={stackPack}
              busy={importing}
              onChange={setStackPack}
              onConfirm={() => void confirmStackPack()}
              onCancel={() => setStackPack(null)}
            />
          ) : checkDraft ? (
            <ImportCheckPanel
              draft={checkDraft}
              busy={importing}
              onRename={(rename) => setCheckDraft({ ...checkDraft, rename })}
              onImportAnyway={() => {
                const replace = checkDraft.clash?.kind === "file_exists";
                const name = checkDraft.clash?.kind === "name_taken" ? checkDraft.rename : undefined;
                void sendImport(checkDraft.file, replace, name, checkDraft.html, checkDraft);
              }}
              onCancel={() => setCheckDraft(null)}
            />
          ) : renaming ? (
            <>
              <div id="import-taken">
                <ErrorState compact error={renaming.why} />
              </div>
              <AccessKeyRow className="row-wrap">
                <NameField
                  label="Name for yours"
                  caption="Name for yours"
                  describedBy="import-taken"
                  value={renaming.name}
                  onChange={(name) => setRenaming({ ...renaming, name })}
                  onEnter={() => {
                    if (!importing && renaming.name.trim()) void sendImport(renaming.file, false, renaming.name);
                  }}
                  onEscape={() => {
                    if (!importing) setRenaming(null);
                  }}
                />
                <Button
                  variant="primary"
                  size="sm"
                  busy={importing}
                  disabled={!renaming.name.trim()}
                  data-access-key="i"
                  aria-keyshortcuts="Alt+I"
                  onClick={() => void sendImport(renaming.file, false, renaming.name)}
                >
                  <KeyLabel text="Import" letter="i" />
                </Button>
                <Button variant="ghost" size="sm" disabled={importing} data-access-key="c" aria-keyshortcuts="Alt+C" onClick={() => setRenaming(null)}>
                  <KeyLabel text="Cancel" letter="c" />
                </Button>
              </AccessKeyRow>
            </>
          ) : replaceWith ? (
            <>
              <span>Replace {replaceWith.fileName}?</span>
              <AccessKeyRow className="row-wrap">
                <Button
                  variant="primary"
                  size="sm"
                  busy={importing}
                  data-access-key="r"
                  aria-keyshortcuts="Alt+R"
                  onClick={() => void sendImport(new File([replaceWith.html], replaceWith.fileName), true)}
                >
                  <KeyLabel text="Replace" letter="r" />
                </Button>
                <Button variant="ghost" size="sm" disabled={importing} data-access-key="c" aria-keyshortcuts="Alt+C" onClick={() => setReplaceWith(null)}>
                  <KeyLabel text="Cancel" letter="c" />
                </Button>
              </AccessKeyRow>
            </>
          ) : null}
        </div>
      )}

      {/* The list is on screen but the last refresh failed: the cards may be old, and the count
          is a dash until the list is read again. */}
      <StaleNotice
        area="effects"
        message="The effect list may be out of date."
        error={listStale ? effectsError : null}
        everyMs={SLOW_POLL_MS}
        onRetry={() => void retryEffects()}
      />

        <div
          className="rd-eff-body"
          data-editing={editing ? "true" : "false"}
          data-empty={hideInspector ? "true" : undefined}
        >
          <div
            className={`rd-eff-gallery ${styles.region}`}
            data-f6-region="gallery"
            role="region"
            aria-label="Effects gallery"
          >
            {gallery}
          </div>
          {!hideInspector && (
            <div
              className={`rd-eff-inspector ${styles.region}`}
              data-f6-region="inspector"
              ref={scrollFocus}
              role="region"
              aria-label="Inspector"
            >
              {detailPane}
            </div>
          )}
        </div>
    </div>
  );
}
