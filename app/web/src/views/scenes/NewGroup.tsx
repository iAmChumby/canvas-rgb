"use client";

// Making a group, on one page (#751, settled design T5).
//
// Devices first (the list that flashes each light it points at), then the name, prefilled
// "Group N", then what the group will play, preselected to the effect that is playing. A
// summary line says what Create will do, and Create is the only key here that writes: picking
// devices, typing a name and choosing an effect all stay on this page until it is pressed.
// Cancel, the sheet's Close and Escape therefore leave nothing half-made behind them.
//
// Create stays enabled: with no device picked it answers "Choose at least one device" at the
// top of the Devices section and moves the focus to the list beside it, and the scene is
// untouched. The name field does not take the focus on open: it sits below the devices, and
// focusing it scrolled the page away from the list that comes first (#751 round 2).

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { DotsNine, Moon } from "@phosphor-icons/react";
import { Button, WaitMark } from "@/components/Button";
import { Chip } from "@/components/Chip";
import { ErrorState } from "@/components/ErrorState";
import { NameField } from "@/components/NameField";
import { Thumb } from "@/components/Thumb";
import { api } from "@/lib/endpoints";
import { caught, type Failure } from "@/lib/errors";
import { SCENE_HTML_MAX } from "@/lib/htmlLimit";
import { stackHtmlSlots, stackSlots } from "@/lib/stackHtml";
import { useSnap } from "@/lib/store";
import { PatternTile } from "@/views/effects/PatternTile";
import { AddDevices } from "@/views/scenes/AddDevices";
import {
  OFF,
  PICKER_SECTIONS,
  effectDetail,
  isHtmlEffect,
  isStackEffect,
  sectionOf,
} from "@/views/scenes/EffectPicker";
import type { EffectSummary } from "@/proto/EffectSummary";
import type { LightView } from "@/proto/LightView";
import type { Plays } from "@/proto/Plays";
import type { UseScene } from "@/views/scenes/useScene";
import s from "@/views/scenes/scenes.module.css";
import n from "@/views/scenes/newGroup.module.css";

/** The stacks route's answer, as the page holds it: still out, in, or failed. */
type StacksRead =
  | { state: "loading" }
  | { state: "ready"; slots: Map<string, number> }
  | { state: "failed"; error: unknown };

export interface NewGroupProps {
  /** Every light the editor knows. */
  lights: LightView[];
  use: UseScene;
  /** The name the field starts with: the next free "Group N". */
  defaultName: string;
  /** The effect playing now, preselected when the library holds it. */
  activeEffectId: string | null;
  /** Cancel: the page closes with nothing written. */
  onClose: () => void;
  /** Create pressed with a valid choice: the caller makes the group in one change. */
  onCreateGroup: (input: GroupInput) => void;
  /** What was entered before, when the group could not be saved: the page opens with it again. */
  kept?: GroupInput | null;
}

/** What the New group page was filled in with. */
export interface GroupInput {
  name: string;
  members: string[];
  plays: Plays;
}

export function NewGroup({ lights, use, defaultName, activeEffectId, onClose, onCreateGroup, kept }: NewGroupProps) {
  const effects = useSnap((st) => st.effects);
  const patterns = useSnap((st) => st.patterns);
  const scene = use.scene;
  /** The devices picked for the new group, in the order they were picked. */
  const [selected, setSelected] = useState<string[]>(kept?.members ?? []);
  /** The group's name: prefilled, and the prefill stands when the field is left blank. */
  const [name, setName] = useState(kept?.name ?? defaultName);
  /** What the owner chose: null until they pick, so the active effect below stands. */
  const [chosenEffect, setChosenEffect] = useState<string | null>(kept ? (kept.plays.type === "effect" ? kept.plays.effect : OFF) : null);
  /** Why Create refused, in a reserved line: "" while Create has nothing to say. */
  const [refusalText, setRefusalText] = useState("");
  /** How many times Create has refused: the focus move keys off this, not the words alone. */
  const [refusals, setRefusals] = useState(0);
  /** Create is reading the chosen effect's starting values. */
  const [busy, setBusy] = useState(false);
  /** A light the daemon refused to flash: said in the sheet's own footer, never over its keys. */
  const [flashFailure, setFlashFailure] = useState<Failure | null>(null);
  /** The device list's landing place, for the refusal's focus move. */
  const listRef = useRef<HTMLDivElement>(null);
  /**
   * A create is running: set synchronously here, not in state, so a second Enter arriving
   * before the busy state renders still finds the guard up (#751 round 4).
   */
  const inFlight = useRef(false);
  /** The page was closed (Cancel, Escape or the sheet's own close): a pending read lands nowhere. */
  const closed = useRef(false);
  useEffect(
    () => () => {
      closed.current = true;
    },
    [],
  );

  /**
   * Picks are reconciled with the lights (#751 round 4): a light that leaves the list (removed
   * while not connected) leaves the picks with it, so the count, the summary and Create never
   * speak of a device that is gone. Adjusting during render, the React docs' pattern for
   * state that follows a prop change.
   */
  const [knownLights, setKnownLights] = useState(lights);
  if (knownLights !== lights) {
    setKnownLights(lights);
    const present = new Set(lights.map((l) => l.light.id));
    setSelected((cur) => cur.filter((id) => present.has(id)));
  }

  /** Cancel, and the same close by Escape: while a create is reading, this aborts it. */
  const cancel = useCallback(() => {
    closed.current = true;
    onClose();
  }, [onClose]);

  const chooseEffect = useCallback((id: string) => {
    setChosenEffect(id);
  }, []);

  const toggleLight = useCallback((id: string) => {
    setSelected((cur) => (cur.includes(id) ? cur.filter((x) => x !== id) : [...cur, id]));
    // A pick answers the refusal: it has said what was missing, and it is no longer missing.
    setRefusalText("");
  }, []);

  /**
   * The scene's HTML runtimes, counted exactly as the daemon counts them
   * (`html_runtime_count` in the daemon's scene validation: per group, summed — one for an
   * `html:` group, the stack's HTML layers and masks for a stack group, so the same HTML
   * effect in two groups is two). A stack is named by its id or its bare name, in any case, so
   * the map is keyed both ways (lib/stackHtml). A new group playing an effect that starts a
   * runtime takes that many more, and past the limit the daemon refuses the whole save.
   */
  const [stacks, setStacks] = useState<StacksRead>({ state: "loading" });
  /** Bumped by Try again: the same read, asked once more. */
  const [stacksAsked, setStacksAsked] = useState(0);
  useEffect(() => {
    let alive = true;
    void api
      .stacks()
      .then((answer) => {
        if (alive) setStacks({ state: "ready", slots: stackSlots(answer.stacks) });
      })
      .catch((error: unknown) => {
        // A failed read is not "no stacks": the stack rows stay blocked and the page says why.
        if (alive) setStacks({ state: "failed", error });
      });
    return () => {
      alive = false;
    };
  }, [stacksAsked]);
  /** Ask the stacks route again: the rows wait until it answers. */
  const retryStacks = () => {
    setStacks({ state: "loading" });
    setStacksAsked((n) => n + 1);
  };
  /** The HTML slots a saved stack starts: `null` until the stacks answer is in. */
  const stackSlotsOf = (id: string) =>
    stacks.state === "ready" ? stackHtmlSlots(stacks.slots, id) : null;
  /**
   * The scene holds an effect that may be a stack while the stacks are unread: its HTML total
   * is unknown, not 0. Any id that is not `html:` may be a stack, since a scene may name one by
   * its bare name.
   */
  const htmlUnknown = useMemo(
    () =>
      stacks.state !== "ready" &&
      (scene?.groups.some((g) => g.plays.type === "effect" && !isHtmlEffect(g.plays.effect)) ?? false),
    [stacks.state, scene],
  );
  /**
   * True when choosing `id` must wait: it bears HTML, and the scene's total (or its own slots)
   * is not known. A row that uses no HTML never waits.
   */
  const waitsForStacks = (id: string) => {
    const stack = isStackEffect(id);
    if (!isHtmlEffect(id) && !stack) return false;
    return htmlUnknown || (stack && stackSlotsOf(id) === null);
  };
  /**
   * The HTML runtimes one effect starts: 1 for an `html:` effect, a stack's HTML slots, 0 for a
   * canvas effect. A stack whose slots are not known counts as 0 for the scene's total: what is
   * known, never more. Its own row is the one that waits for the answer.
   */
  const runtimesOf = (id: string): number => (isHtmlEffect(id) ? 1 : (stackSlotsOf(id) ?? 0));
  const otherHtml = useMemo(() => {
    if (!scene) return 0;
    return scene.groups.reduce(
      (total, g) => (g.plays.type === "effect" ? total + runtimesOf(g.plays.effect) : total),
      0,
    );
    // eslint-disable-next-line react-hooks/exhaustive-deps -- runtimesOf reads stacks, listed here
  }, [scene, stacks]);
  /** True when playing `id` here would take the scene past its HTML runtime limit. */
  const htmlBlocked = (id: string) => {
    const slots = runtimesOf(id);
    return slots > 0 && otherHtml + slots > SCENE_HTML_MAX;
  };

  /** Why a row is blocked, in a whole sentence: the row's tooltip and description. */
  const blockedWhy = (waiting: boolean) =>
    !waiting
      ? `A scene runs ${SCENE_HTML_MAX} HTML effects at a time.`
      : stacks.state === "failed"
        ? "The HTML use could not be checked."
        : "Checking HTML use";

  const entries = useMemo(() => effects ?? [], [effects]);

  // What the group will play: the owner's choice, or the active effect while the library holds
  // it and it fits the HTML limit, or Off. A blocked active effect is never preselected
  // (#751 round 4); the summary names it instead. Derived, so the preselection lands (or
  // falls back) whenever the library or stack answers do.
  const activeHeld = !!activeEffectId && entries.some((e) => e.id === activeEffectId);
  /** The playing effect is HTML-bearing and its count is not in yet: it is skipped too. */
  const preselectWaits = !!activeEffectId && waitsForStacks(activeEffectId);
  const preselectBlocked =
    activeEffectId && activeHeld ? preselectWaits || htmlBlocked(activeEffectId) : false;
  const effectId =
    chosenEffect ?? (activeHeld && !preselectBlocked ? (activeEffectId as string) : OFF);
  const preselectName =
    preselectBlocked && activeEffectId
      ? (entries.find((e) => e.id === activeEffectId)?.name ?? null)
      : null;
  const bySection = useMemo(() => {
    const out: Record<string, EffectSummary[]> = { off: [], builtin: [], yours: [], stacks: [], patterns: [] };
    for (const effect of entries) out[sectionOf(effect)]?.push(effect);
    return out;
  }, [entries]);

  const effectName =
    effectId === OFF ? "Off" : (entries.find((e) => e.id === effectId)?.name ?? effectId);
  const shownName = name.trim() || defaultName;
  const countWords =
    selected.length === 0
      ? "no devices yet"
      : `${selected.length} ${selected.length === 1 ? "device" : "devices"}`;
  const summary =
    effectId === OFF
      ? `${shownName} · ${countWords} · plays nothing${
          preselectBlocked && preselectName && !chosenEffect
            ? preselectWaits
              ? ` · ${preselectName} is skipped, its HTML use is ${
                  stacks.state === "failed" ? "unknown" : "still being checked"
                }`
              : ` · ${preselectName} is skipped, the scene already runs ${otherHtml} HTML ${
                  otherHtml === 1 ? "effect" : "effects"
                }`
            : ""
        }`
      : `${shownName} · ${countWords} · starts playing ${effectName} on Create`;

  /**
   * The refusal's focus move, after the refusal renders (#751 round 3). Focusing in the click
   * handler scrolled the list's then-top into view before React inserted the refusal above it,
   * which left the refusal itself just above the visible pane, unseen.
   */
  useEffect(() => {
    if (refusalText) listRef.current?.focus();
  }, [refusalText, refusals]);

  /**
   * Create: the one key that writes. No device picked, or a choice the HTML limit refuses,
   * answers in words and focuses the refusal at the list's head. While a create is reading
   * the effect's starting values, a second press does nothing and a close aborts it (#751
   * round 4): the ref guard is up before any await, so a second Enter cannot slip through.
   */
  const create = useCallback(async () => {
    if (inFlight.current) return;
    if (selected.length === 0) {
      setRefusalText("Choose at least one device");
      setRefusals((n) => n + 1);
      return;
    }
    const slots = effectId === OFF ? 0 : runtimesOf(effectId);
    if (effectId !== OFF && waitsForStacks(effectId)) {
      setRefusalText(
        `${effectName} cannot be played here: ${
          stacks.state === "failed"
            ? "the HTML use of the scene could not be checked"
            : "the HTML use of the scene is still being checked"
        }. Choose another effect or Off.`,
      );
      setRefusals((n) => n + 1);
      return;
    }
    if (slots > 0 && otherHtml + slots > SCENE_HTML_MAX) {
      setRefusalText(
        `${effectName} cannot be played here: the scene already runs ${otherHtml} HTML ${
          otherHtml === 1 ? "effect" : "effects"
        }. Choose another effect or Off.`,
      );
      setRefusals((n) => n + 1);
      return;
    }
    setRefusalText("");
    inFlight.current = true;
    setBusy(true);
    try {
      const plays: Plays =
        effectId === OFF
          ? { type: "off" }
          : { type: "effect", effect: effectId, props: (await effectDetail(effectId))?.props ?? {} };
      if (closed.current) return;
      onCreateGroup({ name: shownName, members: [...selected], plays });
    } finally {
      inFlight.current = false;
      if (!closed.current) setBusy(false);
    }
    // runtimesOf reads stacks, listed here.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [effectId, effectName, stacks, onCreateGroup, otherHtml, selected, shownName]);

  return (
    <div className={n.page} data-testid="new-group-page">
      <section className={n.section} aria-label="Devices">
        {/* The refusal stands where the focus lands (#751 round 2): at the head of the list it
            sends the owner to, inside the piece that takes the focus, so both are in view. */}
        <div className={n.listFocus} ref={listRef} tabIndex={-1} data-testid="new-group-devices">
          {refusalText && (
            <p className={n.refusal} role="alert">
              {refusalText}
            </p>
          )}
          <div className={n.sectionHead}>
            <h3 className={s.pickerHeading}>Which devices go in it?</h3>
            <span className={n.count} aria-live="polite">
              {selected.length} selected
            </span>
          </div>
          <AddDevices
            groupId="new"
            lights={lights}
            use={use}
            onClose={cancel}
            selected={selected}
            onToggleLight={toggleLight}
            onFlashFailure={setFlashFailure}
          />
        </div>
      </section>

      <section className={n.section} aria-label="Name">
        <h3 className={s.pickerHeading}>Name</h3>
        <NameField
          value={name}
          label="The name of this group"
          caption="Group name"
          placeholder="Group name"
          autoFocus={false}
          onChange={(v) => {
            setName(v);
            if (refusalText) setRefusalText("");
          }}
          onEnter={() => void create()}
          onEscape={cancel}
        />
      </section>

      <section className={n.section} aria-label="What it plays">
        <h3 className={s.pickerHeading}>What it plays</h3>
        {stacks.state === "failed" && (
          // A failed read is shown, not swallowed: the stack rows stay blocked until it is retried.
          <div className={s.stackProblem}>
            <ErrorState compact context="The HTML use could not be checked:" error={stacks.error} />
            <Button size="sm" variant="ghost" onClick={retryStacks}>
              Try again
            </Button>
          </div>
        )}
        <div className={s.pickerRows} role="group" aria-label="What this group plays">
          {PICKER_SECTIONS.map((section) => {
            if (section.key === "off") {
              const held = effectId === OFF;
              return (
                <button
                  key="off"
                  type="button"
                  className={s.pickRow}
                  aria-pressed={held}
                  onClick={() => chooseEffect(OFF)}
                >
                  <span className={s.pickStrip} aria-hidden="true">
                    <Moon size={18} />
                  </span>
                  <span className={s.pickText}>
                    <span className={s.pickName}>Off</span>
                  </span>
                  <span className={s.pickLive}>{held ? "Chosen" : ""}</span>
                </button>
              );
            }
            const list = bySection[section.key] ?? [];
            if (list.length === 0) return null;
            return list.map((effect) => {
              const held = effectId === effect.id;
              // A stack row, or an HTML row of a scene whose total is unknown, waits for the
              // stacks answer: unknown is not zero.
              const waiting = waitsForStacks(effect.id);
              const blocked = waiting || htmlBlocked(effect.id);
              const builtOn = effect.kind === "pattern" ? effect.built_on : undefined;
              const doc = builtOn ? patterns?.find((p) => p.id === effect.id) : undefined;
              return (
                <button
                  key={effect.id}
                  type="button"
                  className={s.pickRow}
                  data-tip={blocked ? blockedWhy(waiting) : undefined}
                  aria-description={blocked ? blockedWhy(waiting) : undefined}
                  data-blocked={blocked || undefined}
                  aria-pressed={held}
                  aria-disabled={blocked || undefined}
                  onClick={() => {
                    if (!blocked) chooseEffect(effect.id);
                  }}
                >
                  <span className={s.pickStrip} aria-hidden="true">
                    {builtOn ? (
                      doc ? (
                        <PatternTile pattern={doc} size="sm" />
                      ) : (
                        <DotsNine size={18} />
                      )
                    ) : (
                      <Thumb id={effect.id} size="sm" label={effect.name} live={held} />
                    )}
                  </span>
                  <span className={s.pickText}>
                    <span className={s.pickName} data-tip={effect.name} data-tip-cut="">{effect.name}</span>
                    {blocked && (
                      <span className={s.pickNote}>
                        {waiting ? (
                          <>
                            {/* The words beside it are the label: the mark draws only the wait. */}
                            <WaitMark busy={stacks.state === "loading"} label="" />
                            {stacks.state === "failed" ? "HTML use unknown" : "Checking HTML use"}
                          </>
                        ) : (
                          `${otherHtml} HTML already`
                        )}
                      </span>
                    )}
                    {!blocked && isHtmlEffect(effect.id) && <Chip html>HTML</Chip>}
                  </span>
                  <span className={s.pickLive}>{held ? "Chosen" : ""}</span>
                </button>
              );
            });
          })}
        </div>
      </section>

      <div className={n.actions}>
        {flashFailure && (
          <ErrorState compact context="That light could not be flashed:" error={flashFailure} />
        )}
        <p className={n.summary}>{summary}</p>
        <div className={n.buttons}>
          <Button variant="ghost" size="sm" onClick={cancel}>
            Cancel
          </Button>
          <Button variant="primary" size="sm" busy={busy} onClick={() => void create()}>
            Create group
          </Button>
        </div>
      </div>
    </div>
  );
}
