"use client";

import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent as ReactKeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { ArrowClockwise, ArrowCounterClockwise, ArrowLeft, ArrowRight, CopySimple, DotsThree, PencilSimple, Plus, SquaresFour, Trash } from "@phosphor-icons/react";
import { Button, IconButton } from "@/components/Button";
import { Chip } from "@/components/Chip";
import { writeListeners } from "@/lib/api";
import { canTakeEditorKey } from "@/lib/browserGuard";
import { EmptyState } from "@/components/EmptyState";
import { ErrorPanel, LoadFrame } from "@/components/Loading";
import { Skeleton, InlineSkeleton } from "@/components/Skeleton";
import { dismissNotification, notify } from "@/components/Notify";
import { NameField } from "@/components/NameField";
import { Popover } from "@/components/Popover";
import { PageActions, PageTitle, useBarFlag, useContextInBody } from "@/shell/PageHeader";
import { effectMissing, effectNameOf, missingEffectWords } from "@/lib/status";
import { ledWord } from "@/lib/format";
import { getSnap, retryScenes, useSnap } from "@/lib/store";
import { NewGroup, type GroupInput } from "@/views/scenes/NewGroup";
import { GroupRow, UnassignedRow, type LightsState } from "@/views/scenes/GroupRow";
import { GroupSheet, Sheet } from "@/views/scenes/GroupSheet";
import { LightFeedContext } from "@/views/scenes/LedRun";
import { NewLightNotice } from "@/views/scenes/NewLightNotice";
import { SceneStrip } from "@/views/scenes/SceneStrip";
import { groupGoneMessage, groupOrderMoved, moveLight } from "@/views/scenes/groupEdit";
import { useNewLights } from "@/views/scenes/newLights";
import { useLightFeed } from "@/views/scenes/useLightFeed";
import { useGroupReorder } from "@/views/scenes/useGroupReorder";
import { useScene } from "@/views/scenes/useScene";
import type { Group } from "@/proto/Group";
import type { Scene } from "@/proto/Scene";
import { Onboarding } from "@/views/editor/Onboarding";
import { ChainTakeover } from "@/views/chain/ChainTakeover";
import { chainKey } from "@/views/chain/offered";
import { requestChainSetup } from "@/views/chain/request";
import { shouldOpen } from "@/views/editor/flow";
import { SetupLayout } from "@/views/setup/SetupLayout";
import type { LightView } from "@/proto/LightView";
import s from "@/views/scenes/scenes.module.css";
import r from "@/views/scenes/groupReorder.module.css";
import { toastText } from "@/lib/errors";
import { nameTaken, nextFreeName } from "@/lib/presetMatch";

/** The room the list holds while the scenes are read: the strip's rows, drawn as placeholders. */
const SKEL_NAMES = ["52%", "38%", "46%"] as const;

/** The most characters a scene's name may hold: the daemon's own cap (`SCENE_NAME_MAX`). */
const SCENE_NAME_MAX = 40;

/**
 * A name no other scene has: the one asked for, or the next free numbered form ("Focus 2"), as
 * New scene names a copy. A name already at the cap is shortened to make room for the number.
 * Scenes that already share a name elsewhere stay valid: only a new clash is numbered.
 */
export function freeSceneName(name: string, taken: Pick<Scene, "name">[][], except?: string): string {
  const asked = name.trim();
  if (!nameTaken(asked, taken, except)) return asked;
  const stem = asked.replace(/\s+\d+$/, "");
  for (let i = 2; i < 1000; i += 1) {
    const suffix = ` ${i}`;
    const room = Math.max(1, SCENE_NAME_MAX - suffix.length);
    const capped = [...stem].slice(0, room).join("").trimEnd();
    const candidate = `${capped}${suffix}`;
    if (!nameTaken(candidate, taken, except)) return candidate;
  }
  return nextFreeName(asked, taken);
}

function ScenesShape({ rows }: { rows: number }) {
  return (
    <div className={s.list}>
      {Array.from({ length: rows }, (_, i) => (
        <div className={s.row} key={i} aria-hidden="true">
          {/* The handle's own column: the placeholder keeps the place of the real row. */}
          <span className={s.gripSpace} data-testid="grip-space" />
          <div className={s.who}>
            <Skeleton width={SKEL_NAMES[i % SKEL_NAMES.length]} height={16} />
            <Skeleton width="68%" height={14} />
          </div>
          <div className={s.runWell}>
            <Skeleton className={s.skelRun} height="100%" radius={8} />
          </div>
          <Skeleton className={s.skelKey} height={32} radius={10} />
        </div>
      ))}
    </div>
  );
}

/** The scene line: what is in the scene. The scene's name is the strip's and the rail's to say;
    an empty scene's one sentence is its empty state, so this says nothing. */
function SceneLine({ groups, leds }: { groups: number; leds: number | null }) {
  if (groups === 0) return null;
  return (
    <span className="rd-scenes-context">
      <span className="rd-scenes-counts">
        {groups} {groups === 1 ? "group" : "groups"}
        {leds === null ? "" : ` · ${leds} ${ledWord(leds)}`}
      </span>
    </span>
  );
}

/**
 * The Scenes page: the scene keys, then one row per group of the active scene with its live
 * LEDs, the lights no group holds, and under them the notice for a light that was just detected. Every
 * change reaches the lights at once (`useScene`); there is no Save.
 */
export function ScenesView() {
  const use = useScene();
  const live = useLightFeed();
  // Safe start (#577): the saved scene is shown and not played, so its rows show no colours.
  const safe = useSnap((st) => st.status?.safe_start?.active ?? false);
  const feed = useMemo<typeof live>(() => (safe ? () => null : live), [safe, live]);
  useEffect(() => {
    if (!safe) return;
    const heard = (_method: string, path: string) => {
      if (/^\/api\/v1\/(scenes|lights|chains)\b/.test(path)) notify("Saved. Applies when you start normally.", "ok");
    };
    writeListeners.add(heard);
    return () => {
      writeListeners.delete(heard);
    };
  }, [safe]);
  const effects = useSnap((st) => st.effects);
  /** What is playing now: the New group page preselects its first effect (#751). */
  const status = useSnap((st) => st.status);
  const lights = useSnap((st) => st.lights);
  const lightsError = useSnap((st) => st.lightsError);
  const answered = useSnap((st) => st.scenes);
  const scenesError = useSnap((st) => st.scenesError);
  const chains = useSnap((st) => st.chains);
  const retrying = useSnap((st) => st.pending.includes("scenes"));
  const [openId, setOpenId] = useState<string | null>(null);
  // The first run's hello (#310): the page behind it is Scenes, so the greeting lives here.
  const [hello, setHello] = useState(() => shouldOpen(getSnap().status));
  const [making, setMaking] = useState(false);
  /** A New group that could not be saved: its page opens again with what was entered. */
  const [keptGroup, setKeptGroup] = useState<GroupInput | null>(null);
  const [renaming, setRenaming] = useState(false);
  /** The scene the rename started on: a switch under the open field must not rename the new scene (#918 A-223). */
  const [renameId, setRenameId] = useState<string | null>(null);
  const [sceneName, setSceneName] = useState("");
  const [sceneMenu, setSceneMenu] = useState(false);
  /** The id of the scene this window's New made, once it succeeded: only it earns a rename box (#918 A-224). */
  const [madeSceneId, setMadeSceneId] = useState<string | null>(null);
  const noticeRef = useRef<HTMLDivElement>(null);
  const sceneMenuAnchor = useRef<HTMLButtonElement>(null);
  /** The last delete's toast: the undo step it belongs to, so it can go when that is not the top. */
  const deleteOffer = useRef<{ id: string; label: string } | null>(null);
  /** The label of the top undo step, for the toast's Undo to check when it is pressed. */
  const topStep = useRef<string | null>(null);
  /** The id a group made here gets. */
  const groupSeq = useRef(0);
  const { scene, unassigned, error, errorSeq, errorScene, errorLead, undo, redo } = use;
  /** The groups of the scene that plays, in the order they are in. */
  const groups = scene?.groups ?? [];
  /** The list the group rows are in: the drag's marker stands in the gaps of it. */
  const listRef = useRef<HTMLDivElement>(null);
  /** What the keyboard is told: where a group went, or that it is already at an end. */
  const [groupStatus, setGroupStatus] = useState("");

  const byId = useMemo(() => new Map((lights ?? []).map((l) => [l.light.id, l])), [lights]);
  const rowLights = useMemo(() => {
    const out = new Map<string, LightView[]>();
    for (const g of scene?.groups ?? []) {
      out.set(
        g.id,
        g.members.flatMap((id) => {
          const l = byId.get(id);
          return l ? [l] : [];
        }),
      );
    }
    return out;
  }, [scene, byId]);

  // A row cannot count lights it has not been told about: until the list arrives, or when it
  // failed, the rows say so instead of "0 devices".
  const lightsState: LightsState = lights ? "ready" : lightsError ? "failed" : "loading";

  const effectFor = useCallback(
    (g: Group) =>
      g.plays.type === "off"
        ? { name: "Off", id: undefined, missing: false }
        : {
            name: effectNameOf(effects, g.plays.effect),
            id: g.plays.effect,
            missing: effectMissing(effects, g.plays.effect),
          },
    [effects],
  );

  const { fresh, dismiss } = useNewLights(lights, unassigned);

  // The header a new light is on that is not set up: the notice offers its setup, so the owner can
  // tell the app what is plugged into it before the light joins a group (#380). One key only: a
  // notice is a line, and the other headers are on the Devices page.
  const freshHeader = useMemo(() => {
    const chain = fresh
      .map((l) => chains?.find((c) => c.device_id === l.light.device_id && c.zone_index === l.light.zone_index))
      .find((c) => c?.state === "not_set_up");
    return chain ? { key: chainKey(chain.device_id, chain.zone_index), label: chain.zone_name } : null;
  }, [fresh, chains]);

  // A refused write says so in the toast lane, which floats: the page does not move for it.
  // The message names the scene and says the change was not saved (#736): the bare failure
  // sentence ("Changed in another window") could not be tied to anything on the page.
  // Each failure carries its own number and the scene it happened on (A-225): a switch or a
  // rename since does not re-announce the old failure under the new name, and a second
  // identical conflict still announces.
  const announcedError = useRef<number | null>(null);
  useEffect(() => {
    if (!error) return;
    const seq = errorSeq ?? -1;
    if (announcedError.current === seq) return;
    announcedError.current = seq;
    // A failure whose scene is known names it (even after a switch or a deletion); one whose
    // scene is explicitly unknown (`null`) says "The scene" rather than blaming whichever
    // scene is active now. Only a source that carries no scene at all (`undefined`, a fake)
    // falls back to the active scene's name.
    const who = errorScene ?? (errorScene === undefined ? (scene?.name ?? "The scene") : "The scene");
    // A scene-level command (New scene, Duplicate, switch, order) names itself in `errorLead`
    // instead of blaming whichever scene is playing.
    const lead = errorLead ?? `${who} was not saved:`;
    notify(toastText(error, lead), "down");
  }, [error, errorSeq, errorScene, errorLead, scene?.name]);

  // Ctrl+Z and Ctrl+Shift+Z are the undo and redo of every change on this page. The shared guard
  // keeps AltGr, text fields, selects and open surfaces from being undone by the page.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (!canTakeEditorKey(event)) return;
      const key = event.key.toLowerCase();
      if (key === "z") {
        event.preventDefault();
        if (event.shiftKey) redo();
        else undo();
        return;
      }
      if (key === "y") {
        event.preventDefault();
        redo();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [redo, undo]);

  const addFresh = (groupId: string) => {
    const ids = fresh.map((l) => l.light.id);
    use.edit((draft) => {
      const group = draft.groups.find((g) => g.id === groupId);
      if (group) group.members.push(...ids.filter((id) => !group.members.includes(id)));
    }, "Add a new light to a group");
  };

  // The "N new" key in the strip: the notice is at the foot of the list, so scroll to it and move focus there.
  const jumpToNotice = () => {
    const el = noticeRef.current;
    if (!el) return;
    const calm = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches ?? false;
    el.scrollIntoView?.({ block: "nearest", behavior: calm ? "auto" : "smooth" });
    el.focus({ preventScroll: true });
  };

  /** A new scene from the menu or the "+" key, empty or a copy; it plays at once. */
  const newScene = (empty: boolean) => {
    if (!scene) return;
    // A scene's name is at most 40 characters; the copy keeps room for " copy". The first copy
    // is "X copy", and the next takes the free number ("X copy 2"), as saved presets do, with
    // room for that number too.
    const copyOf = (letters: number) => `${[...scene.name].slice(0, letters).join("").trimEnd()} copy`;
    const base = copyOf(35);
    const taken = [use.scenes.map((s) => ({ name: s.name }))];
    const made = empty
      ? use.create("New scene")
      : use.create(nameTaken(base, taken) ? nextFreeName(copyOf(32), taken) : base, scene.id);
    // Only a make the daemon accepted earns the rename box, and only for the scene it made
    // (#918 A-224): a refused make earns none, and a scene that becomes active while this
    // create is in flight is not ours.
    void Promise.resolve(made).then((id) => {
      if (id) setMadeSceneId(id);
    });
  };

  // The made scene's name goes into edit once it is the active one.
  const activeId = scene?.id ?? null;
  useEffect(() => {
    if (!madeSceneId || activeId !== madeSceneId) return;
    // A one-time decision when the made scene becomes active, so it is made in this effect.
    // eslint-disable-next-line react-hooks/set-state-in-effect
    setMadeSceneId(null);
    setSceneName(scene?.name ?? "");
    setRenameId(activeId);
    setRenaming(true);
  }, [activeId, madeSceneId, scene]);

  const commitSceneName = (name: string) => {
    const clean = name.trim();
    setRenaming(false);
    // The name goes to the scene the rename started on, even if another scene became active
    // while the field was open (#918 A-223).
    const targetId = renameId ?? scene?.id ?? null;
    const target = use.scenes.find((s) => s.id === targetId) ?? (scene?.id === targetId ? scene : undefined);
    setRenameId(null);
    if (!target || !clean || clean === target.name) return;
    // Two scenes with the same name would show two identical tabs: number the name, as New
    // scene does for a copy. A scene that already shares a name from an older file is left alone.
    use.renameScene(target.id, freeSceneName(clean, [use.scenes], target.name));
  };

  /**
   * Offers a delete back in the toast lane.
   *
   * An Undo takes the top step of the history back, so the offer is only honest while the delete
   * is that step (the contract in `useScene.ts`). The toast is taken away as soon as another
   * change comes, and the Undo checks once more when it is pressed, so a press that races the
   * change takes nothing back.
   */
  const offerDelete = useCallback(
    (text: string, label: string) => {
      if (deleteOffer.current) dismissNotification(deleteOffer.current.id);
      const id = notify(
        text,
        "warn",
        {
          label: "Undo",
          onClick: () => {
            if (topStep.current !== label) return;
            undo();
          },
        },
        {
          onClose: () => {
            if (deleteOffer.current?.id === id) deleteOffer.current = null;
          },
        },
      );
      deleteOffer.current = { id, label };
      // The delete just pushed its step: it is the top one until something else is.
      topStep.current = label;
    },
    [undo],
  );

  // Another change after a delete makes its toast's Undo dishonest: it would take that change
  // back instead. The toast goes, as the move toast does (`useScene.ts`).
  useEffect(() => {
    topStep.current = use.undoLabel;
    const offer = deleteOffer.current;
    if (!offer || use.undoLabel === offer.label) return;
    // #916 A-039: between scenes the label is null transiently; the toast stays.
    if (!use.ownsHistory) return;
    deleteOffer.current = null;
    dismissNotification(offer.id);
  }, [use.undoLabel, use.ownsHistory]);

  /**
   * Deletes the scene that plays. The daemon makes another scene play at once, so the toast says
   * which one, and offers the delete back (#737).
   */
  const deleteScene = async () => {
    if (!scene) return;
    const gone = scene.name;
    // The first scene left is the one the daemon makes play.
    const next = use.scenes.find((x) => x.id !== scene.id)?.name ?? null;
    // #916 A-235: no Undo is offered for a delete the daemon refused.
    const ok = await use.remove(scene.id);
    if (ok === false) return;
    offerDelete(next ? `${gone} deleted. ${next} is playing now.` : `${gone} deleted.`, "Delete the scene");
  };

  /** An id no group of the scene has. */
  const freshGroupId = (): string => {
    const taken = new Set((scene?.groups ?? []).map((g) => g.id));
    let id = "";
    do {
      groupSeq.current += 1;
      id = `g-new-${groupSeq.current}`;
    } while (taken.has(id));
    return id;
  };

  /**
   * The scenes in another order, with the one that plays moved one place (#371). This is the
   * phone's path, and the path for a finger: the strip scrolls sideways there.
   */
  const moveScene = (delta: number) => {
    const ids = use.scenes.map((s) => s.id);
    const at = ids.indexOf(scene?.id ?? "");
    if (at < 0) return;
    const to = at + delta;
    if (to < 0 || to >= ids.length) return;
    const order = [...ids];
    const [moved] = order.splice(at, 1);
    order.splice(to, 0, moved!);
    use.reorderScenes(order);
  };

  /** Where the scene that plays is in the order of the keys. */
  const sceneAt = use.scenes.findIndex((s) => s.id === scene?.id);

  /** What the next Undo takes back, in its own words (#737): the step's name, or the bare word. */
  const undoName = use.undoLabel ? `Undo ${use.undoLabel}` : "Undo";

  // The strip names what is playing, and so does the rail row: the header's line adds what
  // neither can show, the numbers (#756).
  const keysInMenu = useBarFlag("barSecondary", "menu");

  // The rename field stands where the scene line is. When the strip moves that line between the
  // bar and the body, the focus follows the copy that is on screen (#586 R3).
  const contextInBody = useContextInBody();
  useEffect(() => {
    if (!renaming) return;
    const fields = document.querySelectorAll<HTMLInputElement>('input[aria-label="Scene name"]');
    const shown = [...fields].find((field) => field.getClientRects().length > 0);
    if (!shown || document.activeElement === shown) return;
    shown.focus();
    shown.select();
  }, [renaming, contextInBody]);

  /**
   * The groups of the scene, in another order (#384).
   *
   * The rows are dragged by their handle, and Ctrl+Arrow on the handle moves a group one
   * place. The order shows at once and the whole scene goes to the daemon in one write.
   */
  const reorder = useGroupReorder(groups, listRef, (order) => use.reorderGroups(order));

  /**
   * A group one place up or down. The keyboard is told where it went, or that it is already at
   * that end.
   */
  const moveGroup = useCallback(
    (group: Group, delta: number) => {
      const ids = groups.map((g) => g.id);
      const at = ids.indexOf(group.id);
      const order = groupOrderMoved(ids, group.id, delta);
      if (!order) {
        setGroupStatus(delta < 0 ? `${group.name} is already first.` : `${group.name} is already last.`);
        return;
      }
      setGroupStatus(`${group.name}, position ${at + delta + 1} of ${ids.length}.`);
      use.reorderGroups(order);
    },
    [groups, use],
  );

  /** Ctrl+ArrowUp/Down on a row's handle: the bare arrows belong to the page (#723). */
  const onGripKey = useCallback(
    (group: Group, event: ReactKeyboardEvent<HTMLButtonElement>) => {
      if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
      if (!event.ctrlKey || event.altKey || event.metaKey || event.shiftKey) return;
      event.preventDefault();
      moveGroup(group, event.key === "ArrowUp" ? -1 : 1);
    },
    [moveGroup],
  );

  /** The next free "Group N": the New group page's prefilled name (#751). */
  const defaultGroupName = ((): string => {
    const names = new Set((scene?.groups ?? []).map((g) => g.name));
    let n = (scene?.groups.length ?? 0) + 1;
    while (names.has(`Group ${n}`)) n += 1;
    return `Group ${n}`;
  })();

  const closeNewGroup = () => {
    setMaking(false);
    setKeptGroup(null);
  };

  /**
   * Create was pressed on the one-page New group (#751): every picked device moves into the
   * new group in this one change, and the group plays what the page chose. Until this ran,
   * nothing was written, so Cancel and closing the sheet left the scene exactly as it was.
   */
  const onCreateGroup = (input: GroupInput) => {
    const id = freshGroupId();
    const emptied: string[] = [];
    const saving = use.edit((draft) => {
      // A light is in one group: the group it was in lets it go, and goes with it when it was
      // the last device.
      for (const lightId of input.members) emptied.push(...moveLight(draft, lightId, null));
      draft.groups.push({
        id,
        name: input.name,
        members: [...input.members],
        plays: input.plays,
        mode: "flow_across",
        brightness: 100,
      });
    }, "Make a group");
    const gone = [...new Set(emptied)];
    if (gone.length > 0) {
      // #916 A-238: the Undo is bound to this edit's step, like every delete offer.
      offerDelete(groupGoneMessage(gone), "Make a group");
    }
    setMaking(false);
    setKeptGroup(null);
    setOpenId(id);
    void Promise.resolve(saving).then((saved) => {
      if (saved !== false || getSnap().scenes?.scenes.some((x) => x.groups.some((g) => g.id === id))) return;
      setOpenId((now) => (now === id ? null : now));
      setKeptGroup(input);
      setMaking(true);
    });
  };

  // The scene on the page may be named in the URL: the builder's "Edit effect" links back with
  // the group it came from. An id no group has opens nothing.
  const [wantedGroup] = useState<string | null>(() =>
    typeof window === "undefined" ? null : new URLSearchParams(window.location.search).get("group"),
  );
  const wantedHandled = useRef(false);
  useEffect(() => {
    if (wantedHandled.current || !wantedGroup || !scene) return;
    if (!scene.groups.some((g) => g.id === wantedGroup)) return;
    wantedHandled.current = true;
    // A one-time decision when the scene first arrives, so it is made in this effect.
    // eslint-disable-next-line react-hooks/set-state-in-effect
    setOpenId(wantedGroup);
  }, [wantedGroup, scene]);

  const state = scene
    ? "ready"
    : answered === null && scenesError && !retrying
      ? "error"
      : "loading";

  const totalLeds = groups.reduce(
    (n, g) => n + (rowLights.get(g.id) ?? []).reduce((m, l) => m + l.led_count, 0),
    0,
  );

  // The first run's hello takes the whole window (#310): the page behind it is this one.
  if (hello) {
    return (
      <div className="onboarding-page">
        <Onboarding onDone={() => setHello(false)} />
      </div>
    );
  }

  // The header setup is offered once the hello is behind the owner: it is a takeover over this
  // page, so the lights and the groups are still the thing behind the question.
  return (
    <>
      <ChainTakeover />
      <SetupLayout onTroubleshoot={() => setHello(true)}>
      <div className={`rd-page rd-scenes ${s.page}`}>
      <PageTitle
        title="Scenes"
        contextBusy={state === "loading"}
        context={
          scene ? (
            renaming ? (
              // #816: the bar is one line high, so here the caption sits beside the field. The
              // body copy below keeps it above.
              <span className={s.barRename}>
                <NameField
                  value={sceneName}
                  label="The name of this scene"
                  caption="Scene name"
                  commitOnBlur
                  placeholder="Scene name"
                  onChange={setSceneName}
                  onEnter={() => commitSceneName(sceneName)}
                  onEscape={() => {
                    setRenaming(false);
                    setRenameId(null);
                  }}
                />
              </span>
            ) : (
              <SceneLine groups={groups.length} leds={lightsState === "ready" ? totalLeds : null} />
            )
          ) : state === "loading" ? (
            <span className="rd-scenes-context">
              <InlineSkeleton width="22ch" />
            </span>
          ) : (
            <span className="rd-scenes-context">
              <b>not read</b>
            </span>
          )
        }
      />
      {/* #586 R3: when the strip gives up the scene line, the name and its rename field move
          together to the head of the body. Both places use the same state, so rename works here
          too. CSS shows one copy, decided by the strip's own width. */}
      {scene && (
        <div className="bar-context-mirror scene-context-mirror">
          {renaming ? (
            <NameField
              value={sceneName}
              label="The name of this scene"
              caption="Scene name"
              commitOnBlur
              placeholder="Scene name"
              onChange={setSceneName}
              onEnter={() => commitSceneName(sceneName)}
              onEscape={() => {
                setRenaming(false);
                setRenameId(null);
              }}
            />
          ) : (
            <SceneLine groups={groups.length} leds={lightsState === "ready" ? totalLeds : null} />
          )}
        </div>
      )}
      <PageActions>
        <span className="rd-secondary">
          <IconButton
            label={undoName}
            shortcut="Ctrl+Z"
            icon={<ArrowCounterClockwise size={18} />}
            size="sm"
            disabled={!use.canUndo}
            onClick={undo}
          />
          <IconButton
            label="Redo"
            shortcut="Ctrl+Shift+Z"
            icon={<ArrowClockwise size={18} />}
            size="sm"
            disabled={!use.canRedo}
            onClick={redo}
          />
        </span>
        <Button
          ref={sceneMenuAnchor}
          className={s.iconKey}
          data-testid="scene-menu"
          aria-label="More about this scene"
          aria-haspopup="true"
          aria-expanded={sceneMenu}
          icon={<DotsThree size={18} weight="bold" />}
          onClick={() => setSceneMenu((v) => !v)}
        />
        <Popover
          anchor={sceneMenuAnchor}
          open={sceneMenu}
          onClose={() => setSceneMenu(false)}
          label="More about this scene"
          className={s.sheetMenu}
        >
          {keysInMenu && (
            <>
              <Button
                variant="ghost"
                size="sm"
                icon={<ArrowCounterClockwise size={16} />}
                disabled={!use.canUndo}
                onClick={() => {
                  setSceneMenu(false);
                  undo();
                }}
              >
                {undoName}
                <span className={`${s.menuHint} fig`}>Ctrl+Z</span>
              </Button>
              <Button
                variant="ghost"
                size="sm"
                icon={<ArrowClockwise size={16} />}
                disabled={!use.canRedo}
                onClick={() => {
                  setSceneMenu(false);
                  redo();
                }}
              >
                Redo
                <span className={`${s.menuHint} fig`}>Ctrl+Shift+Z</span>
              </Button>
            </>
          )}
          <Button
            variant="ghost"
            size="sm"
            icon={<PencilSimple size={16} />}
            disabled={!scene}
            onClick={() => {
              setSceneMenu(false);
              if (!scene) return;
              setSceneName(scene.name);
              setRenameId(scene.id);
              setRenaming(true);
            }}
          >
            Rename
          </Button>
          <Button
            variant="ghost"
            size="sm"
            icon={<CopySimple size={16} />}
            disabled={!scene}
            onClick={() => {
              setSceneMenu(false);
              newScene(false);
            }}
          >
            Duplicate
          </Button>
          <Button
            variant="ghost"
            size="sm"
            icon={<Plus size={16} />}
            disabled={!scene}
            onClick={() => {
              setSceneMenu(false);
              newScene(true);
            }}
          >
            New empty scene
          </Button>
          <Button
            variant="ghost"
            size="sm"
            icon={<ArrowLeft size={16} />}
            disabled={!scene || sceneAt <= 0}
            title={sceneAt <= 0 ? "It is already first." : undefined}
            onClick={() => {
              setSceneMenu(false);
              moveScene(-1);
            }}
          >
            Move earlier
          </Button>
          <Button
            variant="ghost"
            size="sm"
            icon={<ArrowRight size={16} />}
            disabled={!scene || sceneAt < 0 || sceneAt >= use.scenes.length - 1}
            title={sceneAt >= 0 && sceneAt >= use.scenes.length - 1 ? "It is already last." : undefined}
            onClick={() => {
              setSceneMenu(false);
              moveScene(1);
            }}
          >
            Move later
          </Button>
          <hr className={s.menuDivider} aria-hidden="true" />
          <Button
            variant="danger"
            size="sm"
            icon={<Trash size={16} />}
            disabled={!scene || use.scenes.length <= 1}
            title={use.scenes.length <= 1 ? "The last scene is kept." : undefined}
            onClick={() => {
              setSceneMenu(false);
              deleteScene();
            }}
          >
            Delete
          </Button>
        </Popover>
      </PageActions>

      <SceneStrip
        scenes={use.scenes}
        active={scene?.id ?? null}
        loading={state === "loading"}
        canNew={state === "ready"}
        fresh={scene ? fresh.length : 0}
        onSet={use.setActive}
        onNew={() => newScene(true)}
        onJumpToNew={jumpToNotice}
        onReorder={(order, options) => use.reorderScenes(order, options)}
        failure={error ? (errorSeq ?? error) : error}
        renaming={renaming}
      />

      {/* In the page and not in the status strip: a phone's strip has no room for it. */}
      {safe && scene && (
        <div className={s.safeOff}>
          <Chip testId="safe-off">Off in safe start</Chip>
        </div>
      )}

      <LightFeedContext.Provider value={feed}>
        <LoadFrame
          className={s.frame}
          state={state}
          shape={<ScenesShape rows={3} />}
          label="Reading the scenes"
          error={
            <ErrorPanel
              title="The scenes could not be read"
              summary="canvas-rgb could not read the scenes. Try the read again."
              error={scenesError}
              onRetry={() => void retryScenes()}
              busy={retrying}
            />
          }
        >
          <div className={s.list} ref={listRef} data-f6-region="groups" role="region" aria-label="Groups">
            {groups.length === 0 && (
              <EmptyState icon={<SquaresFour size={22} />} title="This scene has no groups yet">
                Press New group to light them.
              </EmptyState>
            )}
            {groups.map((g) => {
              const effect = effectFor(g);
              const failed = use.states.find((x) => x.id === g.id)?.failed ?? null;
              return (
                <GroupRow
                  key={g.id}
                  group={g}
                  lights={rowLights.get(g.id) ?? []}
                  lightsState={lightsState}
                  effectName={effect.name}
                  effectId={effect.id}
                  missing={effect.missing}
                  failed={failed}
                  failedWords={missingEffectWords(failed, effects)}
                  open={openId === g.id}
                  use={use}
                  onOpen={(id) => {
                    setOpenId((cur) => (cur === id ? null : id));
                  }}
                  onBrightness={use.setBrightness}
                  onGripDown={reorder.begin}
                  onGripDrag={reorder.refuse}
                  onGripKey={onGripKey}
                />
              );
            })}
            {/* With no list of lights there is nothing to say is unassigned. */}
            {lightsState === "ready" && unassigned.length > 0 && <UnassignedRow lights={unassigned} />}
            {/* The notice is at the foot, under the Unassigned row the new light is in: it arrives and
                leaves below every group row, so none of them moves. */}
            {fresh.length > 0 && scene && (
              <NewLightNotice
                noticeRef={noticeRef}
                fresh={fresh}
                groups={scene.groups}
                onAdd={addFresh}
                setup={freshHeader}
                onSetUp={(key) => requestChainSetup(key)}
                onDismiss={() => {
                  for (const l of fresh) dismiss(l.light.id);
                }}
              />
            )}
            <div className={s.newGroup}>
              <Button data-testid="new-group" icon={<Plus size={16} />} onClick={() => setMaking(true)}>
                New group
              </Button>
            </div>
            {/* The gap the lifted row would land in. It stands in the list's own box, so it stays
                in the gap when the page scrolls. */}
            {reorder.marker !== null && (
              <span
                className={r.marker}
                style={{ top: reorder.marker }}
                data-testid="group-marker"
                aria-hidden="true"
              />
            )}
          </div>
        </LoadFrame>

        {/* What the keyboard is told: where a group went. */}
        <span role="status" className="sr-only" data-testid="group-status">
          {groupStatus}
        </span>

        {/* The copy of the lifted row, drawn over the page: the list scrolls with the page and
            would clip it. */}
        {reorder.drag &&
          createPortal(
            <span
              className={r.copy}
              style={{
                left: reorder.drag.x - reorder.drag.grabX,
                top: reorder.drag.y - reorder.drag.grabY,
                minWidth: reorder.drag.width,
                "--tone": `var(${reorder.drag.tone})`,
              } as CSSProperties}
              data-testid="group-copy"
              aria-hidden="true"
            >
              <span className="one-line">{reorder.drag.label}</span>
            </span>,
            document.body,
          )}

        {openId && (
          <GroupSheet
            key={openId}
            groupId={openId}
            use={use}
            lights={lights ?? []}
            onClose={() => setOpenId(null)}
            onDeleted={(name) => offerDelete(`Deleted ${name}.`, "Delete the group")}
          />
        )}
        {making && (
          <Sheet title="New group" onClose={closeNewGroup}>
            <NewGroup
              lights={lights ?? []}
              use={use}
              defaultName={defaultGroupName}
              activeEffectId={status?.active_effects?.[0] ?? null}
              onClose={closeNewGroup}
              onCreateGroup={onCreateGroup}
              kept={keptGroup}
            />
          </Sheet>
        )}
      </LightFeedContext.Provider>
      </div>
      </SetupLayout>
    </>
  );
}
