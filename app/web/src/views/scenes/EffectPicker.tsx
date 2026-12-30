"use client";

// The picker a group opens to choose what it plays.
//
// It is a list, not a wall of cards: every effect is a row with its picture as a wide strip and
// its whole name beside it, under the headings the library has (built-in, your effects, stacks).
// Pointing at a row previews the effect on the group's lights: the preview is an `edit` the page
// makes, not a change the owner made, so it is not on the undo stack and every way out of the
// picker puts the old effect back.
//
// An HTML effect is the engine's own runtime, and a scene may hold `SCENE_HTML_MAX` of them at a
// time (two, #370). A stack counts one for each of its HTML layers and masks. When the scene's
// runtimes are already spoken for by other groups, the HTML effects and the stacks that carry
// HTML are shown and say why they cannot be chosen; they are not offered.

import { useCallback, useEffect, useMemo, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { pointerRested } from "@/lib/pointerRest";
import { DotsNine, Moon } from "@phosphor-icons/react";
import { Button, WaitMark } from "@/components/Button";
import { Chip } from "@/components/Chip";
import { ErrorState } from "@/components/ErrorState";
import { Thumb } from "@/components/Thumb";
import { api } from "@/lib/endpoints";
import { htmlLimitSentence, SCENE_HTML_MAX } from "@/lib/htmlLimit";
import { groupFit, kindWords } from "@/lib/patternFit";
import { stackHtmlSlots, stackSlots } from "@/lib/stackHtml";
import { PatternTile } from "@/views/effects/PatternTile";
import { useSnap } from "@/lib/store";
import type { EffectDetail } from "@/proto/EffectDetail";
import type { EffectSummary } from "@/proto/EffectSummary";
import type { Plays } from "@/proto/Plays";
import type { Scene } from "@/proto/Scene";
import type { UseScene } from "@/views/scenes/useScene";
import s from "@/views/scenes/scenes.module.css";

/** The id prefix of an HTML effect (`crates/canvas-proto/src/scene.rs`). */
export const HTML_EFFECT_PREFIX = "html:";
/** The id prefix of a stack: a stack is in the library after the user's own effects. */
export const STACK_EFFECT_PREFIX = "stack:";
/** The id prefix of a pattern: `pattern:` + its name (`crates/canvas-proto/src/pattern.rs`). */
export const PATTERN_EFFECT_PREFIX = "pattern:";
/** The mark a pattern carries when it lands exactly on every device of the group. */
const FITS_MARK = "Fits";
/** The entry that plays nothing. */
export const OFF = "off";

/** How a pattern would land on a group, in the owner's words: "Fits", or how many would stretch. */
function fitMark(flagged: number): string {
  if (flagged === 0) return FITS_MARK;
  return `${flagged} ${flagged === 1 ? "device" : "devices"} would be stretched`;
}

/**
 * The effect details this window has read last, kept so a sheet can show them at once while a
 * fresh read is on its way. A completed read is never answered from here (#919 A-222): starting
 * values and presets change in the Effects page and in other windows, and answering from this
 * memory applied the old ones until the window reloaded. Only a read still on its way is shared.
 */
const details = new Map<string, EffectDetail>();
const waits = new Map<string, Promise<EffectDetail | null>>();
/** Bumped by `forgetEffectDetails`: a read asked before the forgetting must not refill the memory. */
let detailsEpoch = 0;

/** Drops every remembered detail. The picker calls this when it opens, so each visit reads anew. */
export function forgetEffectDetails(): void {
  details.clear();
  waits.clear();
  detailsEpoch += 1;
}

/** One effect's detail: its schema, its presets and its starting values, read from the daemon. */
export function effectDetail(id: string, fresh = false): Promise<EffectDetail | null> {
  const wait = fresh ? null : waits.get(id);
  if (wait) return wait;
  const epoch = detailsEpoch;
  const asked = api
    .effect(id)
    .then((detail) => {
      if (detailsEpoch === epoch) {
        details.set(id, detail);
        if (waits.get(id) === asked) waits.delete(id);
      }
      return detail;
    })
    .catch(() => {
      if (detailsEpoch === epoch && waits.get(id) === asked) waits.delete(id);
      return null;
    });
  waits.set(id, asked);
  return asked;
}

/**
 * The detail of one effect, as it arrives. Opening (mounting, or the id changing) always asks
 * again, and `reload` asks once more: the effect's starting values and presets change under the
 * sheet and in other windows (#919 A-222). The remembered detail shows meanwhile.
 */
export function useEffectDetail(id: string | null, reload = 0): EffectDetail | null {
  const [answer, setAnswer] = useState<{ id: string; detail: EffectDetail | null } | null>(null);
  useEffect(() => {
    if (!id) return;
    let alive = true;
    void effectDetail(id, true).then((detail) => {
      if (alive) setAnswer({ id, detail });
    });
    return () => {
      alive = false;
    };
  }, [id, reload]);
  if (!id) return null;
  if (answer && answer.id === id) return answer.detail;
  return details.get(id) ?? null;
}

/** Puts what a group plays into a copy of the scene. */
export function setPlays(draft: Scene, groupId: string, plays: Plays): void {
  const group = draft.groups.find((g) => g.id === groupId);
  if (group) group.plays = plays;
}

/** True when the effect is one of the engine's own HTML runtimes. */
export function isHtmlEffect(id: string): boolean {
  return id.startsWith(HTML_EFFECT_PREFIX);
}

/** True when the effect is a stack: a stack is in the library after the user's own effects. */
export function isStackEffect(id: string): boolean {
  return id.startsWith(STACK_EFFECT_PREFIX);
}

/** True when the effect is a pattern: a saved pattern's id is `pattern:` + its name. */
export function isPatternEffect(id: string): boolean {
  return id.startsWith(PATTERN_EFFECT_PREFIX);
}

/** The headings the library is read under, in the order they are drawn. */
export const PICKER_SECTIONS = [
  { key: "off", title: "Off" },
  { key: "builtin", title: "Built-in" },
  { key: "yours", title: "Your effects" },
  { key: "stacks", title: "Stacks" },
  { key: "patterns", title: "Patterns" },
] as const;

/** Which heading an effect belongs under. */
export function sectionOf(effect: EffectSummary): (typeof PICKER_SECTIONS)[number]["key"] {
  if (effect.kind === "pattern" || isPatternEffect(effect.id)) return "patterns";
  if (isStackEffect(effect.id)) return "stacks";
  if (isHtmlEffect(effect.id)) return "yours";
  return "builtin";
}

export interface EffectPickerProps {
  groupId: string;
  use: UseScene;
  /** The picker closed: the owner chose an effect, or the preview is over. */
  onClose: () => void;
}

/** The stacks route's answer, as the picker holds it: still out, in, or failed. */
type StacksRead =
  | { state: "loading" }
  | { state: "ready"; slots: Map<string, number> }
  | { state: "failed"; error: unknown };

/**
 * The list of what a group can play. It is drawn where it is needed: in a popover under the
 * row's effect key, or inside the open group. It takes no room in the page, so nothing under
 * the pointer moves when it opens.
 */
export function EffectPicker({ groupId, use, onClose }: EffectPickerProps) {
  const { edit } = use;
  const effects = useSnap((st) => st.effects);
  const entries = useMemo(() => effects ?? [], [effects]);
  const scene = use.scene;
  const group = useMemo(
    () => scene?.groups.find((g) => g.id === groupId) ?? null,
    [scene, groupId],
  );
  /** What the group played when the picker opened: the preview is put back when it closes. */
  const [original] = useState<Plays | null>(() =>
    group ? structuredClone(group.plays) : null,
  );
  /** The entry the pointer is on. */
  const [highlight, setHighlight] = useState<string | null>(null);
  const highlightRef = useRef<string | null>(null);
  /** The group's own play, read between renders: the preview and the choice both need it. */
  const playsRef = useRef<Plays | null>(group?.plays ?? null);
  useEffect(() => {
    playsRef.current = group?.plays ?? null;
  }, [group?.plays]);
  /** Whether a preview went out: only then is there something to put back. */
  const previewed = useRef(false);
  /**
   * Numbers every highlight. A detail that comes back after another highlight, or after the
   * picker closed, belongs to a preview nobody wants: it writes nothing.
   */
  const generation = useRef(0);
  /** Whether the owner chose an effect: then the preview is the choice and it stays. */
  const chosen = useRef(false);
  /** A choice waiting for the effect's detail before it writes; one at a time. */
  const choosing = useRef(false);
  /** The picker is still mounted: a detail that lands after it closes writes nothing. */
  const alive = useRef(true);
  /** The restore, kept where the way out of the picker can reach it. */
  const restoreRef = useRef<() => void>(() => undefined);
  // Opening the picker forgets the remembered details (#919 A-222): a preview or a choice made
  // in this visit reads the daemon's current starting values, never a previous visit's.
  useEffect(() => {
    forgetEffectDetails();
  }, []);

  /**
   * The scene's saved stacks and the HTML slots each takes: what a group playing one starts
   * (design Q5: runtimes, not groups). A layer's HTML effect and its HTML mask each count, which
   * is the number the daemon counts and the stacks route reports. A scene names a stack by its
   * id or by its bare name, in any case, so the map is keyed both ways (lib/stackHtml).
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
        // A failed read is not "no stacks": the stack rows stay blocked and the picker says why.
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
  const stackSlotsOf = useCallback(
    (id: string) => (stacks.state === "ready" ? stackHtmlSlots(stacks.slots, id) : null),
    [stacks],
  );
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
  const waitsForStacks = useCallback(
    (id: string) => {
      const stack = isStackEffect(id);
      if (!isHtmlEffect(id) && !stack) return false;
      return htmlUnknown || (stack && stackSlotsOf(id) === null);
    },
    [htmlUnknown, stackSlotsOf],
  );
  /**
   * The HTML runtimes one effect starts: 1 for an `html:` effect, a stack's HTML slots, 0 for a
   * canvas effect. A stack whose slots are not known counts as 0 for the scene's total: what is
   * known, never more. Its own row is the one that waits for the answer.
   */
  const runtimesOf = useCallback(
    (id: string | null) => (id === null ? 0 : isHtmlEffect(id) ? 1 : (stackSlotsOf(id) ?? 0)),
    [stackSlotsOf],
  );
  /** The HTML runtimes the scene's OTHER groups start: this group's own slot is the one asked for. */
  const otherHtml = useMemo(() => {
    if (!scene) return 0;
    return scene.groups.reduce(
      (total, other) =>
        other.id === groupId || other.plays.type !== "effect"
          ? total
          : total + runtimesOf(other.plays.effect),
      0,
    );
  }, [scene, groupId, runtimesOf]);
  /** The HTML runtimes this group already starts: the slot a swap replaces. */
  const ownSlots = group?.plays.type === "effect" ? runtimesOf(group.plays.effect) : 0;
  /**
   * The rule itself, per row: the scene's count with this choice, which is the other groups'
   * runtimes plus what this effect starts, against the limit. A stack takes what its HTML
   * layers and masks take, as the daemon counts them, so a two-runtime stack is two. A group
   * that already plays HTML swaps its own runtime, so a choice that keeps or lowers the count
   * stays open even in a scene already over the limit: the daemon's refusal on save is what
   * the owner sees then.
   */
  const htmlBlocked = (id: string) => {
    const slots = runtimesOf(id);
    if (slots === 0) return false;
    const next = otherHtml + slots;
    return next > SCENE_HTML_MAX && next > otherHtml + ownSlots;
  };
  /** What a blocked row itself says: short enough to be read whole beside the picture. */
  const blockedNote = `${otherHtml} HTML already`;
  /**
   * A blocked row is pointed at or focused: the line under the list says why, in full. It holds
   * that row's own sentence, so a stack's counts every slot it takes and an unread one says so.
   */
  // The row the owner points at or focuses while it is blocked. Its reason is worked out on every
  // render, so the hint follows the stacks answer instead of keeping the words it had.
  const [askedId, setAskedId] = useState<string | null>(null);
  /**
   * The keyboard previews on focus only when the owner asked for it (#723): Tabbing down the
   * list must never change the lights. A pointer still previews by hovering, which is what it
   * already meant.
   */
  const [follow, setFollow] = useState(false);

  /** Turns the keyboard's preview on or off: off puts the group's own effect back. */
  const showOnFocus = useCallback(
    (next: boolean) => {
      setFollow(next);
      if (next) return;
      // A detail still on its way belongs to the preview that was just turned off: it writes nothing.
      generation.current += 1;
      highlightRef.current = null;
      setHighlight(null);
      restoreRef.current();
    },
    [],
  );

  const preview = useCallback(
    (target: string, mine: number) => {
      if (target === OFF) {
        edit((d) => setPlays(d, groupId, { type: "off" }), "Preview Off", { transient: true });
        previewed.current = true;
        return;
      }
      void effectDetail(target).then((detail) => {
        // The pointer moved on, or the picker closed, while the detail was on its way: this
        // preview is not wanted and writes nothing.
        if (generation.current !== mine) return;
        const held = playsRef.current;
        const props =
          held && held.type === "effect" && held.effect === target ? held.props : (detail?.props ?? {});
        edit(
          (d) => setPlays(d, groupId, { type: "effect", effect: target, props }),
          `Preview ${detail?.schema.name ?? target}`,
          { transient: true },
        );
        previewed.current = true;
      });
    },
    [edit, groupId],
  );

  /** Puts the group's own effect back: the preview was never the owner's decision. */
  const restore = useCallback(() => {
    if (!previewed.current || !original) return;
    edit((d) => setPlays(d, groupId, structuredClone(original)), "Preview", { transient: true });
    previewed.current = false;
  }, [edit, groupId, original]);

  useEffect(() => {
    restoreRef.current = restore;
  }, [restore]);

  /**
   * Every way out of the picker puts the old effect back: the Close key, the Escape key, the
   * scrim, the way out of the group, and the popover's own outside click. The picker does it
   * when it goes, unless the owner chose an effect: then the preview is the choice and it stays.
   */
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
      // A detail that comes back now belongs to a preview nobody wants: it writes nothing.
      generation.current += 1;
      if (!chosen.current) restoreRef.current();
    };
  }, []);

  /**
   * The window going away runs no unmount: the shell destroys it, dispatching `pagehide` for
   * the page's last calls (`lib/windowClose.ts`), and hiding it to the tray is the same path
   * (the shell hides the window after that answer, then destroys it unless it is shown again).
   * A preview is a real saved write, so a window that goes while the pointer rests on another
   * effect would leave that preview as the group's effect. Put the group's own effect back on
   * `pagehide`, and on the page becoming hidden, unless the owner chose: the preview is then
   * the choice and it stays.
   */
  useEffect(() => {
    const leave = () => {
      // A detail still on its way belongs to the preview that is going: it writes nothing.
      generation.current += 1;
      if (!chosen.current) restoreRef.current();
    };
    const hidden = () => {
      if (document.visibilityState === "hidden") leave();
    };
    window.addEventListener("pagehide", leave);
    document.addEventListener("visibilitychange", hidden);
    return () => {
      window.removeEventListener("pagehide", leave);
      document.removeEventListener("visibilitychange", hidden);
    };
  }, []);

  /** The owner chose: the effect stays, and the change is an ordinary one. */
  const choose = useCallback(
    (target: string) => {
      // An HTML-bearing row that waits is never chosen: the scene's total may be over the limit.
      if (target !== OFF && waitsForStacks(target)) return;
      if (choosing.current) return;
      // A detail still on its way from a hover belongs to the preview: the choice writes its own.
      generation.current += 1;
      const pick = (props: EffectDetail["props"], label: string) => {
        chosen.current = true;
        restore();
        edit((d) => setPlays(d, groupId, { type: "effect", effect: target, props }), label);
        onClose();
      };
      if (target === OFF) {
        chosen.current = true;
        // The old effect goes back first, so the undo step the choice makes restores what was
        // there before the preview, and not the preview itself.
        restore();
        // Already playing nothing: nothing changed, so no undo step for it.
        if (original?.type !== "off") {
          edit((d) => setPlays(d, groupId, { type: "off" }), "Play nothing");
        }
        onClose();
        return;
      }
      // Picking the effect already playing keeps its tuned settings (#931 A-220), and
      // changes nothing: the restore above has put them back if a preview replaced them,
      // so there is no undo step either.
      const same = original?.type === "effect" && original.effect === target;
      if (same) {
        chosen.current = true;
        restore();
        onClose();
        return;
      }
      // The name comes from the effects list the picker already has, never from a raw id; the
      // starting values come from the detail, read before the choice is written.
      const listed = entries.find((e) => e.id === target)?.name;
      const loaded = details.get(target);
      if (loaded) {
        pick(loaded.props, `Play ${loaded.schema.name || listed || target}`);
        return;
      }
      choosing.current = true;
      restore();
      void effectDetail(target).then((detail) => {
        choosing.current = false;
        if (!alive.current) return;
        pick(detail?.props ?? {}, `Play ${detail?.schema.name ?? listed ?? target}`);
      });
    },
    [edit, entries, groupId, onClose, original, restore, waitsForStacks],
  );

  const onHighlight = useCallback(
    (target: string) => {
      generation.current += 1;
      const mine = generation.current;
      highlightRef.current = target;
      setHighlight(target);
      preview(target, mine);
    },
    [preview],
  );

  const current = group?.plays.type === "effect" ? group.plays.effect : OFF;
  /** The lights the group holds, in its order: what a pattern would land on. */
  const lights = useSnap((st) => st.lights);
  /** The saved patterns, so a pattern row draws its own dots in their colours. */
  const patterns = useSnap((st) => st.patterns);
  const groupLights = useMemo(() => {
    if (!group || !lights) return [];
    const byId = new Map(lights.map((l) => [l.light.id, l]));
    return group.members.flatMap((id) => {
      const l = byId.get(id);
      return l ? [l] : [];
    });
  }, [group, lights]);
  const bySection = useMemo(() => {
    const out: Record<string, EffectSummary[]> = {
      off: [],
      builtin: [],
      yours: [],
      stacks: [],
      patterns: [],
    };
    for (const effect of entries) {
      const key = sectionOf(effect);
      out[key]?.push(effect);
    }
    return out;
  }, [entries]);
  const shown = entries.find((e) => e.id === highlight);

  /**
   * A row that came under a resting pointer (a menu closed over it, the list scrolled) previews
   * nothing: the first real move on it does.
   */
  const rested = useRef<string | null>(null);
  const pointAt = (target: string, e: ReactPointerEvent) => {
    const still = pointerRested(e);
    rested.current = still ? target : null;
    if (!still) onHighlight(target);
  };
  const moveOn = (target: string) => {
    if (rested.current !== target) return;
    rested.current = null;
    onHighlight(target);
  };

  /** Why a row cannot be chosen right now: the stacks answer is out, or the HTML limit. */
  const whyBlocked = (id: string, waiting = waitsForStacks(id), slots = runtimesOf(id)): string =>
    waiting
      ? stacks.state === "failed"
        ? "The HTML use could not be checked."
        : "Checking HTML use"
      : htmlLimitSentence(otherHtml + slots);
  const asksWhy =
    askedId !== null && askedId !== OFF && (waitsForStacks(askedId) || htmlBlocked(askedId))
      ? whyBlocked(askedId)
      : null;

  return (
    <div className={s.picker} role="group" aria-label="What this group plays" data-testid="effect-picker">
      {/* The keyboard's own preview, off until it is asked for: moving focus writes nothing. */}
      <div className={s.pickerTools}>
        <Chip
          pressed={follow}
          title="Show each effect on the lights as the keyboard moves to it"
          onClick={() => showOnFocus(!follow)}
        >
          Preview as I move
        </Chip>
      </div>
      {stacks.state === "failed" && (
        // A failed read is shown, not swallowed: the stack rows stay blocked until it is retried.
        <div className={s.stackProblem}>
          <ErrorState compact context="The HTML use could not be checked:" error={stacks.error} />
          <Button size="sm" variant="ghost" onClick={retryStacks}>
            Try again
          </Button>
        </div>
      )}
      {PICKER_SECTIONS.map((section) => {
        if (section.key === "off") {
          return (
            <section className={s.pickerSection} key="off" aria-label="Off">
              <h3 className={s.pickerHeading}>Off</h3>
              <div className={s.pickerRows}>
                <button
                  type="button"
                  className={s.pickRow}
                  aria-pressed={current === OFF}
                  onPointerEnter={(e) => {
                    setAskedId(null);
                    pointAt(OFF, e);
                  }}
                  onPointerMove={() => moveOn(OFF)}
                  onFocus={() => {
                    // Focus alone writes nothing: the lights change on a pointer, a choice, or
                    // the keyboard preview the owner turned on (#723).
                    setAskedId(null);
                    if (follow) onHighlight(OFF);
                  }}
                  onClick={() => choose(OFF)}
                >
                  <span className={s.pickStrip} aria-hidden="true">
                    <Moon size={18} />
                  </span>
                  <span className={s.pickText}>
                    <span className={s.pickName}>Off</span>
                  </span>
                </button>
              </div>
            </section>
          );
        }
        const list = bySection[section.key] ?? [];
        if (list.length === 0) return null;
        return (
          <section className={s.pickerSection} key={section.key} aria-label={section.title}>
            <h3 className={s.pickerHeading}>{section.title}</h3>
            <div className={s.pickerRows}>
              {list.map((effect) => {
                const slots = runtimesOf(effect.id);
                // A stack row, or an HTML row of a scene whose total is unknown, waits for the
                // stacks answer: unknown is not zero.
                const waiting = waitsForStacks(effect.id);
                const blocked = waiting || htmlBlocked(effect.id);
                const held = current === effect.id;
                // A pattern says what it was built on and how it lands on this group; a canvas
                // effect says neither.
                const builtOn = effect.kind === "pattern" ? effect.built_on : undefined;
                const fit = builtOn ? groupFit(builtOn, groupLights, group?.sequence) : null;
                return (
                  <button
                    key={effect.id}
                    type="button"
                    className={s.pickRow}
                    data-blocked={blocked ? "true" : undefined}
                    aria-pressed={held}
                    aria-disabled={blocked || undefined}
                    onPointerEnter={(e) => {
                      setAskedId(blocked ? effect.id : null);
                      if (!blocked) pointAt(effect.id, e);
                    }}
                    onPointerMove={() => !blocked && moveOn(effect.id)}
                    onPointerLeave={() => setAskedId((at) => (at === effect.id ? null : at))}
                    onFocus={() => {
                      setAskedId(blocked ? effect.id : null);
                      // A blocked row is not previewed, and no row is previewed on focus alone.
                      if (!blocked && follow) onHighlight(effect.id);
                    }}
                    onBlur={() => setAskedId((at) => (at === effect.id ? null : at))}
                    onClick={() => !blocked && choose(effect.id)}
                  >
                    <span className={s.pickStrip} aria-hidden="true">
                      {/* A pattern has no canvas picture: the row draws its dots in their colours,
                          or the mark of a picture made of LEDs while the library loads. */}
                      {builtOn ? (
                        (() => {
                          const doc = patterns?.find((p) => p.id === effect.id);
                          return doc ? <PatternTile pattern={doc} size="sm" /> : <DotsNine size={18} />;
                        })()
                      ) : (
                        <Thumb id={effect.id} size="sm" label={effect.name} live={held} />
                      )}
                    </span>
                    <span className={s.pickText}>
                      <span className={s.pickName} data-tip={effect.name} data-tip-cut="">{effect.name}</span>
                      {blocked && (
                        // A few words that fit the row whole, so it keeps its height (#367). The
                        // daemon's sentence is in the line under the list while this row is
                        // pointed at or focused.
                        <span className={s.pickNote}>
                          {waiting ? (
                            <>
                              {/* The words below are the label: the mark draws only the wait. */}
                              <WaitMark busy={stacks.state === "loading"} label="" />
                              {stacks.state === "failed" ? "HTML use unknown" : "Checking HTML use"}
                            </>
                          ) : (
                            blockedNote
                          )}
                        </span>
                      )}
                      {!blocked && isHtmlEffect(effect.id) && <Chip html>HTML</Chip>}
                      {builtOn && fit && (
                        <span className={s.pickMeta}>
                          <span className={s.pickKind}>{kindWords(builtOn)}</span>
                          <span className={s.pickFit} data-fits={fit.flagged === 0 ? "true" : undefined}>
                            <span className={s.pickFitLed} aria-hidden="true" />
                            {fitMark(fit.flagged)}
                          </span>
                        </span>
                      )}
                    </span>
                    {held && <span className={s.pickLive}>playing</span>}
                  </button>
                );
              })}
            </div>
          </section>
        );
      })}
      <p className={s.pickerHint} data-why={asksWhy !== null || undefined}>
        {asksWhy !== null
          ? asksWhy
          : shown
          ? `The lights show ${shown.name}.`
          : highlight === OFF
            ? "The lights show nothing."
            : "Point at an effect to see it on the lights."}
      </p>
    </div>
  );
}
