"use client";

// The builder's save and its unsaved-changes guard (#257 phase 4): Save writes the stack and
// reloads it on the groups that already play it, a taken name asks to replace, Revert restores the loaded stack, and leaving with
// changes goes through the prompt and the history guard. Moved out of StackBuilder.tsx unchanged.

import { useCallback, useEffect, useLayoutEffect, useRef, useState, type RefObject } from "react";
import { notify } from "@/components/Notify";
import { api } from "@/lib/endpoints";
import { groupsPlayingNow } from "@/lib/groupsPlaying";
import { useInlinePlace } from "@/lib/useInlinePlace";
import { ApiFailure, caught, toastText, type Failure } from "@/lib/errors";
import { CONFLICT_MESSAGE, removedMessage, staleWriteOf } from "@/lib/staleWrite";
import {
  cancelNavigation,
  continueNavigation,
  hasPendingNavigation,
} from "@/lib/navigationGuard";
import { STAYED_OPEN, useLeaveGuard, type LeaveReason } from "@/lib/useLeaveGuard";
import { STACK_ENTRY_SPENT, STACK_GUARD } from "@/lib/stackRoute";
import { refreshAll } from "@/lib/store";
import { layersForServer, stackNameProblem } from "@/views/effects/stackDraft";
import { nameOf } from "@/views/effects/layerText";
import type { DraftState } from "@/views/effects/useDraftOnLights";
import type { Stack } from "@/proto/Stack";

const FOCUSABLE =
  'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

/** The id of the builder's save card. */
export const SAVE_ERROR_ID = "stack-save-error";

export function useSaveAndLeave({
  isNew,
  name,
  nameDraft,
  setNameDraft,
  nameRef,
  otherStacks,
  setOtherStacks,
  draftRef,
  base,
  setBase,
  resetDraft,
  setDraft,
  pick,
  count,
  dirty,
  onClose,
  onName,
  onWriteCode,
  endDraft,
  draftState,
  stopDraft,
  loadPresets,
  backRef,
  libraryRef,
  promptRef,
}: {
  isNew: boolean;
  name: string;
  nameDraft: string;
  setNameDraft: (value: string) => void;
  nameRef: { current: string };
  otherStacks: { id: string; name: string }[];
  setOtherStacks: (update: (current: { id: string; name: string }[]) => { id: string; name: string }[]) => void;
  draftRef: { current: Stack };
  base: Stack | null;
  setBase: (stack: Stack | null) => void;
  resetDraft: (next: Stack) => void;
  /** A draft change that keeps its step, so a Revert can be undone. */
  setDraft: (next: Stack, run?: string, hold?: boolean, label?: string) => void;
  pick: (id: string | null) => void;
  count: number;
  dirty: boolean;
  onClose: () => void;
  onName: (name: string) => void;
  onWriteCode?: () => void;
  endDraft: () => void;
  draftState: DraftState;
  /** Puts back what played before the draft; false when the draft is still on the lights. */
  stopDraft: () => Promise<boolean>;
  loadPresets: (id: string) => void;
  backRef: RefObject<HTMLSpanElement | null>;
  libraryRef: RefObject<HTMLDivElement | null>;
  promptRef: RefObject<HTMLDivElement | null>;
}) {
  const [saveState, setSaveState] = useState<"idle" | "saving">("idle");
  const [saveError, setSaveError] = useState<Failure | null>(null);
  const savePlace = useInlinePlace();
  // The card stands at the top of the builder; on a phone the Save key in the header is far from it.
  useEffect(() => {
    if (saveError) document.getElementById(SAVE_ERROR_ID)?.scrollIntoView?.({ block: "nearest" });
  }, [saveError]);
  /** The stack last saved and started on the lights: what the lights show now, named in the foot
   *  instead of "Preview only" (ST-45). */
  const [onLights, setOnLights] = useState<string | null>(null);
  /** The stack is saved but would not start: the id that was saved and the daemon's reason. Not a
   *  save error, so the banner says "Saved" and offers Start again, not a second write. */
  const [startFailure, setStartFailure] = useState<{ id: string; error: Failure } | null>(null);
  const [starting, setStarting] = useState(false);
  const [clash, setClash] = useState<string | null>(null);
  const [naming, setNaming] = useState(false);
  const [namingError, setNamingError] = useState<string | null>(null);
  const [leaving, setLeaving] = useState<LeaveReason | false>(false);
  /** A leave the unsaved prompt asked for, carried out once the new stack has a name. */
  const leaveAfterName = useRef<(() => void) | null>(null);
  /** The name a new stack was saved under: the guard entry the builder lands on takes it. */
  const pendingName = useRef<string | null>(null);
  /** The code flow was asked for from the library: it opens once a dirty builder has left. */
  const pendingCode = useRef(false);
  /** A Save or Discard that will leave the builder: the guard entry is not popped separately. */
  const pendingLeave = useRef(false);
  /** True when this builder was opened from another page, so there are two entries behind the
   *  prompt's own sentinel: the page and the guard. A direct load has none. */
  const openedInApp = useRef(
    typeof window !== "undefined" && window.history.state?.canvasRgbStack !== undefined,
  );

  /** The guard entry is a copy of the builder's. When the builder was saved under a new name, the
   *  entry behind it still reads the `new` sentinel: land on it and rewrite its URL (D95.5.1). */
  const dropGuardEntry = () => {
    const wanted = pendingName.current;
    pendingName.current = null;
    if (!wanted) {
      window.history.back();
      return;
    }
    const done = () => {
      window.removeEventListener("popstate", done);
      onName(wanted);
    };
    window.addEventListener("popstate", done);
    window.history.back();
  };

  // The guard itself: the shell asks it before it changes page, the browser's Back lands on an
  // entry of the builder's own, and the browser is warned when the window closes (#474).
  const { allowBack, dropSentinel } = useLeaveGuard({
    dirty,
    sentinel: STACK_GUARD,
    onAsk: (reason) => setLeaving(reason),
    onDrop: dropGuardEntry,
    isLeaving: () => pendingLeave.current,
    // A leave takes the guard's entry back itself, however it ends: a Save as well as a Discard.
    strictEntry: true,
  });

  /** The close key, and a Back with no page behind: the guard entry sits on top of the builder's own.
   *  Land on the builder's entry and rewrite it to the effects page, so one Back goes to the page the
   *  person came from and no entry the browser can reach reopens the builder (D95.5.8). */
  const closeDirect = () => {
    pendingLeave.current = true;
    allowBack();
    dropSentinel(onClose);
  };

  /**
   * Carries out the way out the prompt was asked about, as it was asked: a Back the guard
   * caught is not the same leave as the close key pressed afterwards.
   *
   * The guard's entry is a copy of the builder's on top of it. A leave takes it back first, then
   * closes or navigates from the builder's own entry, and replaces that entry, so one Back lands
   * where the person was before the builder:
   *   - a rail link's page change replaces the builder's entry;
   *   - the close key, or a Back with no page of the app behind, replaces it with the effects page;
   *   - a Back with a page behind goes to that page, and the builder's entry, marked spent, stays
   *     ahead of it.
   * The guard's copy stays ahead in each (a browser cannot delete a forward entry). Both leftovers
   * carry the guard's state key, and `useStackParam` opens no builder for an entry that has it.
   */
  const goAfterLeave = (reason: LeaveReason) => {
    pendingName.current = null;
    if (reason === "back") {
      allowBack();
      pendingLeave.current = true;
      if (openedInApp.current) {
        // Back goes past the guard entry and past the builder, one page in all.
        dropSentinel(() => {
          window.history.replaceState(
            { ...(window.history.state ?? {}), [STACK_GUARD]: STACK_ENTRY_SPENT },
            "",
            window.location.href,
          );
          window.history.back();
        });
      } else {
        // A direct load has no page behind it, so the builder closes onto the effects page instead.
        closeDirect();
      }
      return;
    }
    if (hasPendingNavigation()) {
      pendingLeave.current = true;
      allowBack();
      dropSentinel(() => continueNavigation({ replace: true }));
      return;
    }
    // The guard's own entry is on top of the builder's: land on the builder's entry and close.
    closeDirect();
    if (pendingCode.current) {
      pendingCode.current = false;
      onWriteCode?.();
    }
  };

  /** Keep editing: the leave prompt closes, and focus goes back where it was. */
  const keepEditing = useCallback(() => {
    pendingCode.current = false;
    setLeaving(false);
    cancelNavigation();
  }, []);

  const askLeave = () => {
    if (dirty) setLeaving("close");
    else onClose();
  };

  /** The library's "New HTML effect" tile: the code flow, once a dirty builder has left. */
  const writeCode = () => {
    if (dirty) {
      pendingCode.current = true;
      setLeaving("close");
      return;
    }
    onWriteCode?.();
  };

  // The leave prompt is a modal over the builder and over the sheet: it takes focus, Tab stays
  // inside it, and Escape is Keep editing. Focus goes back where it was when it closes.
  const leaveWasOpen = useRef(false);
  const leaveOpener = useRef<HTMLElement | null>(null);
  useEffect(() => {
    if (leaving) {
      leaveWasOpen.current = true;
      const active = document.activeElement;
      leaveOpener.current = active instanceof HTMLElement && active !== document.body ? active : null;
      // The row is Save, Discard, Keep editing: the first key takes focus here, and the shared
      // prompt moves it to Keep editing, the safe answer, one microtask later (#749).
      promptRef.current?.querySelector<HTMLElement>(FOCUSABLE)?.focus();
      return;
    }
    if (!leaveWasOpen.current) return;
    leaveWasOpen.current = false;
    const opener = leaveOpener.current;
    leaveOpener.current = null;
    const back = backRef.current?.querySelector<HTMLElement>("button");
    const library = libraryRef.current?.querySelector<HTMLElement>("[data-lib-tile]");
    const target = opener && opener.isConnected ? opener : (back ?? library);
    target?.focus();
  }, [leaving, backRef, libraryRef, promptRef]);

  useLayoutEffect(() => {
    if (!leaving) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        keepEditing();
        return;
      }
      if (event.key !== "Tab") return;
      const prompt = promptRef.current;
      if (!prompt) return;
      const items = Array.from(prompt.querySelectorAll<HTMLElement>(FOCUSABLE));
      if (items.length === 0) {
        event.preventDefault();
        prompt.focus();
        return;
      }
      const first = items[0]!;
      const last = items[items.length - 1]!;
      const active = document.activeElement;
      if (!prompt.contains(active)) {
        event.preventDefault();
        (event.shiftKey ? last : first).focus();
        return;
      }
      if (event.shiftKey && (active === first || active === prompt)) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && (active === last || active === prompt)) {
        event.preventDefault();
        first.focus();
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [leaving, keepEditing, promptRef]);

  const save = async (then?: () => void, replacing = false, replaceId?: string) => {
    if (saveState === "saving") return;
    if (count === 0) {
      setSaveError("Add a layer before saving.");
      return;
    }
    // A saved stack's name is the one it was opened with; a new stack takes the name the
    // prompt collected, which is in the ref because the state update has not rendered yet.
    const wanted = (isNew ? nameRef.current : name).trim();
    if (wanted.length === 0) {
      setNaming(true);
      setNamingError(null);
      return;
    }
    if (!replacing) {
      const problem = stackNameProblem(wanted, otherStacks.filter((entry) => !base || entry.id !== base.id).map((entry) => entry.name));
      if (problem) {
        setSaveError(problem);
        return;
      }
    }
    // A save that will leave the builder must not also pop its guard entry.
    pendingLeave.current = then !== undefined;
    setSaveState("saving");
    setSaveError(null);
    setStartFailure(null);
    // A replace writes under the other stack's own id: the daemon overwrites that stack and
    // nothing is deleted first, so a failed write leaves it exactly as it was.
    const id = replaceId ?? `stack:${wanted}`;
    const body: Stack = { id, layers: layersForServer(draftRef.current.layers) };
    // The rev this stack was read (or last saved) at (#473). A new stack, and a write that
    // replaces another stack under its own id, knows no rev and sends none: the daemon checks
    // nothing, as it always did.
    const expectedRev = base && base.id === id ? base.rev : undefined;
    // Only what is sent here counts as saved. An edit made while the write is out stays in the
    // draft, marked unsaved, and a leave that waited on this Save does not happen (#473).
    let stored: Stack | null = null;
    const edited = () => {
      const now = JSON.stringify(layersForServer(draftRef.current.layers));
      return now !== JSON.stringify(body.layers) && now !== JSON.stringify(stored && layersForServer(stored.layers));
    };
    let saved: Stack;
    try {
      saved = await api.putStack(id, body, expectedRev);
    } catch (e) {
      setSaveState("idle");
      // The save failed, so the builder is not leaving after all.
      pendingLeave.current = false;
      pendingCode.current = false;
      const stale = staleWriteOf<Stack>(e);
      if (stale) {
        // Another window saved this stack first. The draft is the person's work and stays on
        // screen; the daemon's stack becomes the base, so the next Save goes on top of the change
        // that won instead of over it. A stack removed in another window has no base left to
        // check against, so the next Save makes it again from the draft rather than stalling.
        setClash(null);
        setBase(stale.current);
        const said = stale.current
          ? `${CONFLICT_MESSAGE}. Press Try again to save yours over it.`
          : `${removedMessage("stack")}. Press Try again to make it again.`;
        savePlace("The stack was not saved:", said, () => setSaveError(said));
        return;
      }
      if (e instanceof ApiFailure && e.status === 409) {
        setClash(wanted);
        return;
      }
      setSaveError(caught(e));
      return;
    }
    setBase(saved);
    if (!edited()) {
      resetDraft({ id: saved.id, layers: saved.layers });
      stored = saved;
    }
    setOnLights(null);
    if (isNew) {
      // A replace keeps the other stack's own name, so the strip and the URL take the name
      // that was stored, not the spelling the prompt collected.
      const kept = nameOf(saved.id);
      setNameDraft(kept);
      // Not leaving: the guard entry is dropped and the entry the builder lands on takes the name
      // (D95.5.1). A leave rewrites the URL itself, below.
      if (!then) pendingName.current = kept;
    }
    setSaveState("idle");
    setClash(null);
    setNaming(false);
    setOtherStacks((current) =>
      current.some((entry) => entry.id === saved.id)
        ? current
        : [...current, { id: saved.id, name: nameOf(saved.id) }],
    );
    void refreshAll();
    loadPresets(saved.id);
    // The stack is saved, and started on the groups that play it. Nothing on screen says so on a phone (the
    // Unsaved mark is a desktop key), so the note is the confirmation there, and it names the
    // outcome the person cares about: whether the lights are running this stack now (ST-45).
    const savedName = nameOf(saved.id);
    // Save and leave, with edits made while it ran: the builder stays, and the one note says
    // both things, never a second note on top of the first.
    const stays = () => (then && edited() ? { detail: STAYED_OPEN.replace("Saved. ", "") } : undefined);
    const groups = groupsPlayingNow(saved.id);
    if (groups.length === 0) {
      // No group plays this stack: Save never puts it on one. A draft on the lights ends here and
      // gives them back; one that will not end keeps the builder open, which says so.
      if (draftState !== "off" && !(await stopDraft())) {
        pendingLeave.current = false;
        pendingCode.current = false;
        cancelNavigation();
        notify(`${savedName} is saved`);
        return;
      }
      notify(`${savedName} is saved. No group plays it yet.`, "ok", undefined, stays());
    } else try {
      // The activation ends the draft on the lights without putting the old effect back.
      endDraft();
      await api.activateEffect(saved.id, { props: {}, preset: null, groups: groups.map((g) => g.id) });
      await refreshAll();
      setOnLights(savedName);
      notify(`${savedName} is saved and running on ${groups.map((g) => g.name).join(", ")}`, "ok", undefined, stays());
    } catch (e) {
      setStartFailure({ id: saved.id, error: caught(e) });
      setOnLights(null);
      // Save and leave: the builder closes, and its banner with it, so the note says what the
      // banner would have said. It stays until it is dismissed.
      if (then) notify(toastText(e, `${savedName} is saved, but it did not start:`), "warn", undefined, stays());
      else notify(`${savedName} is saved`);
    }
    if (!then) return;
    if (edited()) {
      pendingLeave.current = false;
      pendingCode.current = false;
      if (isNew) pendingName.current = savedName;
      cancelNavigation();
      return;
    }
    // Leaving now: the URL is rewritten here, because no guard pop will follow.
    if (isNew) onName(savedName);
    then();
  };

  /** Start again: the stack is already saved, so only the activation is sent once more. */
  const startAgain = async () => {
    const failed = startFailure;
    // An unsaved edit: the saved stack is no longer what is on screen, so there is nothing to start.
    if (!failed || starting || dirty || failed.id !== base?.id) return;
    const groups = groupsPlayingNow(failed.id).map((g) => g.id);
    // The groups were moved to another effect since: there is nothing left to start.
    if (groups.length === 0) {
      setStartFailure(null);
      return;
    }
    setStarting(true);
    try {
      await api.activateEffect(failed.id, { props: {}, preset: null, groups });
      await refreshAll();
      setStartFailure(null);
      notify(`${nameOf(failed.id)} is running`);
    } catch (e) {
      setStartFailure({ id: failed.id, error: caught(e) });
    } finally {
      setStarting(false);
    }
  };

  /** A taken name: overwrite the other stack under its own id in one write. Nothing is deleted
   *  first, so a failed write leaves the other stack exactly as it was. */
  const replaceOther = async () => {
    const wanted = clash;
    if (!wanted) return;
    setClash(null);
    let existing = otherStacks.find((entry) => entry.name.toLowerCase() === wanted.toLowerCase());
    if (!existing) {
      // The clash came from another window; read the list again to find the id to replace.
      try {
        const answer = await api.stacks();
        const found = answer.stacks.find((entry) => entry.name.toLowerCase() === wanted.toLowerCase());
        if (found) existing = { id: found.id, name: found.name };
      } catch {
        // The PUT below answers the same clash again if it is still there.
      }
    }
    await save(undefined, true, existing?.id);
  };

  const nameTheStack = () => {
    const wanted = nameDraft.trim();
    const problem = stackNameProblem(wanted, otherStacks.filter((entry) => !base || entry.id !== base.id).map((entry) => entry.name));
    if (problem) {
      setNamingError(problem);
      return;
    }
    setNamingError(null);
    setNameDraft(wanted);
    nameRef.current = wanted;
    setNaming(false);
    const after = leaveAfterName.current;
    leaveAfterName.current = null;
    void save(after ?? undefined);
  };

  /** The Close and Cancel keys: the prompt closes without a name, and a leave that waited for one is dropped. */
  const cancelNaming = () => {
    leaveAfterName.current = null;
    setNaming(false);
  };

  /** Escape in the prompt only closes it, as it did before #257's move: an owed leave stays owed. */
  const escapeNaming = () => setNaming(false);

  const revert = () => {
    // ER4: a Revert throws away every unsaved change, so it is a step of its own that Undo brings
    // back, not a history reset.
    if (base) {
      setDraft({ id: base.id, layers: base.layers }, undefined, false, "revert to the saved stack");
      pick(base.layers[base.layers.length - 1]?.id ?? null);
    } else {
      setDraft({ id: "stack:", layers: [] }, undefined, false, "empty the stack");
      setNameDraft("");
      pick(null);
    }
    setSaveError(null);
    setStartFailure(null);
    setClash(null);
  };

  /** The leave prompt's "Discard": carry out the way out it was asked about. */
  const discardLeave = () => {
    const reason: LeaveReason = leaving || "close";
    setLeaving(false);
    goAfterLeave(reason);
  };

  /** The leave prompt's "Save": save, then carry out the way out it was asked about. */
  const saveLeave = () => {
    const reason: LeaveReason = leaving || "close";
    setLeaving(false);
    const wanted = (isNew ? nameRef.current : name).trim();
    if (wanted.length === 0) {
      // The name prompt comes first; saving it also carries out the leave.
      leaveAfterName.current = () => goAfterLeave(reason);
      setNaming(true);
      setNamingError(null);
      return;
    }
    void save(() => goAfterLeave(reason));
  };

  // The name of a saved stack is the entry the guard lands on: it is cleared once the guard's
  // own entry has been taken back, which the guard's effect does before this one runs.
  useEffect(() => {
    if (!dirty) pendingName.current = null;
  }, [dirty]);

  return {
    save,
    replaceOther,
    nameTheStack,
    cancelNaming,
    escapeNaming,
    revert,
    askLeave,
    writeCode,
    keepEditing,
    discardLeave,
    saveLeave,
    saveState,
    saveError,
    setSaveError,
    /** The stack running on the lights after a Save: the foot names it (ST-45). */
    onLights,
    // Hidden, not dropped, while the draft has unsaved edits: Start again would run the saved stack,
    // not what is on screen. Undo back to the saved stack and it is offered again; Save starts the edit.
    // And only for the stack it was about: the builder can load another stack while mounted.
    startFailure: dirty || startFailure?.id !== base?.id ? null : startFailure,
    starting,
    startAgain,
    clash,
    setClash,
    naming,
    namingError,
    setNamingError,
    setNameDraft,
    leaving,
    setLeaving,
    pendingName,
  };
}
