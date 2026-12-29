"use client";

// Every light the editor knows, with the group it is in.
//
// Pointing at a light flashes it on the hardware, so the owner can tell which device it is
// before moving it. Every light that is flashing is remembered, so each one stops when the
// pointer leaves it or it loses the focus, and all of them stop when the list closes.
//
// Picking is multi-select (#751): a row is a key that toggles, with a live count of what is
// picked. Nothing is written until the confirm key is pressed. Inside an existing group the
// list owns its picks and its confirm ("Add N devices"); on the one-page New group the caller
// owns the picks, so Create can read them beside the name and the effect.
//
// The list is a step of the open group, not a popover over it: the lights are many, and a step
// has room for all of them and for the headings that say where they are now.

import { useCallback, useEffect, useRef, useState } from "react";
import { Check, Plus, Trash } from "@phosphor-icons/react";
import { api } from "@/lib/endpoints";
import { useInlinePlace } from "@/lib/useInlinePlace";
import { AccessKeyRow, KeyLabel } from "@/components/AccessKeyRow";
import { Button, IconButton } from "@/components/Button";
import { notify } from "@/components/Notify";
import { ErrorState } from "@/components/ErrorState";
import { SkeletonLines } from "@/components/Skeleton";
import { caught, type Failure } from "@/lib/errors";
import { driven } from "@/lib/drive";
import { refreshLights, refreshScenes, useSnap } from "@/lib/store";
import { shownWords } from "@/views/chain/limits";
import { moveLight } from "@/views/scenes/groupEdit";
import type { LightView } from "@/proto/LightView";
import type { Scene } from "@/proto/Scene";
import type { UseScene } from "@/views/scenes/useScene";
import s from "@/views/scenes/scenes.module.css";
import n from "@/views/scenes/addDevices.module.css";

export interface AddDevicesProps {
  /** The group the light goes into, or "new" when the owner is making one. */
  groupId: string | "new";
  /** Every light the editor knows. */
  lights: LightView[];
  use: UseScene;
  /** The list closed, or its Cancel pressed: nothing picked is applied by closing. */
  onClose: () => void;
  /**
   * The caller's own picks, for a new group: the rows toggle through `onToggleLight` and the
   * caller confirms (its Create key), so this list draws no confirm row of its own.
   */
  selected?: string[];
  /** Toggles one pick: the caller owns the selection. Absent inside an existing group. */
  onToggleLight?: (lightId: string) => void;
  /** A group was left with no devices: the page says so and offers the Undo. */
  onEmptied?: (names: string[]) => void;
  /**
   * A flash the daemon refused, or null once a flash works again. When given, the caller shows
   * the message where it belongs (the New group sheet's own footer); otherwise this list shows it.
   */
  onFlashFailure?: (failure: Failure | null) => void;
}

/** The group a light is in, by name. */
export function groupOf(scene: Scene | null, lightId: string): { id: string; name: string } | null {
  if (!scene) return null;
  for (const g of scene.groups) {
    if (g.members.includes(lightId)) return { id: g.id, name: g.name };
  }
  return null;
}

/** Lights whose failed flash was already said: hovering fires again and again, so a refusal is
 *  told once per light until a flash of that light works again. */
const toldAboutFailedFlash = new Set<string>();

export function AddDevices({
  groupId,
  lights,
  use,
  onClose,
  selected: picked,
  onToggleLight,
  onEmptied,
  onFlashFailure,
}: AddDevicesProps) {
  const { edit } = use;
  const scene = use.scene;
  /** A refused flash stands in the list (or in the caller's sheet), never over the sheet's keys. */
  const [flashFailure, setFlashFailure] = useState<Failure | null>(null);
  const reportFlash = useRef(onFlashFailure);
  reportFlash.current = onFlashFailure;
  /** Flashes one light on the hardware, and stops it again. */
  const flash = useCallback((lightId: string, stop: boolean) => {
    void api.lights
      .flash({ lights: [lightId], stop })
      .then(() => {
        if (stop) return;
        toldAboutFailedFlash.delete(lightId);
        setFlashFailure(null);
        reportFlash.current?.(null);
      })
      .catch((e: unknown) => {
        // A refused flash is said, once per light (above): until then the hover gave no sign at
        // all that the light would not flash. Stopping a flash that never started stays quiet.
        if (stop || toldAboutFailedFlash.has(lightId)) return;
        toldAboutFailedFlash.add(lightId);
        const failure = caught(e);
        setFlashFailure(failure);
        reportFlash.current?.(failure);
      });
  }, []);
  // An empty list is an answer only once the lights were read (#920 A-218).
  const notRead = useSnap((st) => (st.lights !== null ? null : st.lightsError !== null ? "failed" : "loading"));
  /** The lights that are flashing now: each one stops on its own, and all of them on close. */
  const flashing = useRef(new Set<string>());

  // The list closes: every light that is flashing stops.
  useEffect(
    () => () => {
      for (const id of flashing.current) flash(id, true);
      flashing.current.clear();
    },
    [flash],
  );

  const onEnter = useCallback(
    (id: string) => {
      flashing.current.add(id);
      flash(id, false);
    },
    [flash],
  );

  const onLeave = useCallback(
    (id: string) => {
      if (!flashing.current.has(id)) return;
      flashing.current.delete(id);
      flash(id, true);
    },
    [flash],
  );

  /** The light whose removal is waiting for an inline confirm. */
  const [confirming, setConfirming] = useState<string | null>(null);
  /** The light whose delete request is in flight. */
  const [removing, setRemoving] = useState<string | null>(null);
  const [removeError, setRemoveError] = useState<{ id: string; error: Failure } | null>(null);
  const removePlace = useInlinePlace();
  const asked = useRef(confirming);
  useEffect(() => {
    asked.current = confirming;
  }, [confirming]);

  /**
   * Removes a light the daemon never drives (#414). The daemon takes a snapshot before it writes,
   * but the editor has no restore action, so the note says what happened and never promises an Undo.
   */
  const removeLight = useCallback(async (light: LightView) => {
    setRemoving(light.light.id);
    setRemoveError(null);
    try {
      const answer = await api.lights.remove(light.light.id);
      await Promise.all([refreshLights(), refreshScenes()]);
      let text = `${light.label} was removed.`;
      const emptied = answer.emptied_groups;
      const [only] = emptied;
      if (only && emptied.length === 1) {
        text += ` The group ${only.name} was left empty and removed too.`;
      } else if (emptied.length > 1) {
        text += ` The groups ${emptied.map((g) => g.name).join(", ")} were left empty and removed too.`;
      }
      notify(text);
      setConfirming(null);
    } catch (e) {
      removePlace(
        "The light was not removed:",
        e,
        () => setRemoveError({ id: light.light.id, error: caught(e) }),
        () => asked.current === light.light.id,
      );
    } finally {
      setRemoving(null);
    }
  }, [removePlace]);

  /**
   * The picks: the caller's when controlled (a new group), this list's own otherwise. A pick
   * writes nothing; only the confirm in an existing group, or the caller's Create, applies.
   */
  const [ownPicks, setOwnPicks] = useState<string[]>([]);
  /**
   * Picks reconciled with the lights (#751 round 4): a light that leaves the list leaves the
   * picks with it, so the count never speaks of a device that is gone. Adjusting during
   * render, the React docs' pattern for state that follows a prop change. (A caller's own
   * picks are reconciled by the caller the same way.)
   */
  const [knownLights, setKnownLights] = useState(lights);
  if (knownLights !== lights) {
    setKnownLights(lights);
    const present = new Set(lights.map((l) => l.light.id));
    setOwnPicks((cur) => cur.filter((id) => present.has(id)));
  }
  const selected = picked ?? ownPicks;

  /** Toggles one device in or out of the picks. */
  const toggle = useCallback(
    (id: string) => {
      if (onToggleLight) {
        onToggleLight(id);
        return;
      }
      setOwnPicks((cur) => (cur.includes(id) ? cur.filter((x) => x !== id) : [...cur, id]));
    },
    [onToggleLight],
  );

  /**
   * Every picked light goes into this group in one change; the group a light was in lets it go,
   * and goes if it is left empty. Nothing here runs until the confirm key is pressed (#751).
   */
  const confirm = useCallback(() => {
    if (groupId === "new" || selected.length === 0) return;
    const ids = [...selected];
    const emptied: string[] = [];
    edit((draft) => {
      for (const id of ids) emptied.push(...moveLight(draft, id, groupId));
      const g = draft.groups.find((x) => x.id === groupId);
      if (g) {
        for (const id of ids) {
          if (!g.members.includes(id)) g.members.push(id);
        }
      }
    }, ids.length === 1 ? "Move a device into the group" : "Move devices into the group");
    const gone = [...new Set(emptied)];
    if (gone.length > 0) onEmptied?.(gone);
    onClose();
  }, [edit, groupId, onClose, onEmptied, selected]);

  const mine = lights.filter((l) => groupOf(scene, l.light.id)?.id === groupId);
  const others = lights.filter((l) => {
    const where = groupOf(scene, l.light.id);
    return where !== null && where.id !== groupId;
  });
  const free = lights.filter((l) => groupOf(scene, l.light.id) === null);

  const row = (light: LightView, where: string, mineRow: boolean) => {
    const isPicked = !mineRow && selected.includes(light.light.id);
    // What the press will do, in words at rest (#751): a device in another group moves here, a
    // free one is simply added. The word the section heading already says ("In X") is kept as
    // the where line beside it.
    const action = isPicked ? "Added" : where === "Unassigned" ? "Add" : "Move here";
    return (
    <li className={s.addRow} key={light.light.id} data-mine={mineRow ? "true" : undefined}>
      <div className={s.addRowLine}>
        <div className={s.addPickWrap}>
          <button
            type="button"
            className={`${s.addPick} ${n.pick}`}
            data-light={light.light.id}
            disabled={mineRow}
            aria-pressed={mineRow ? undefined : isPicked}
            onPointerEnter={() => onEnter(light.light.id)}
            onPointerLeave={() => onLeave(light.light.id)}
            onFocus={() => onEnter(light.light.id)}
            onBlur={() => onLeave(light.light.id)}
            onClick={() => toggle(light.light.id)}
          >
            <span className={n.keyBox} aria-hidden="true">
              {mineRow || isPicked ? <Check size={15} weight="bold" /> : <Plus size={15} weight="bold" />}
            </span>
            <span className={s.addName}>
              <span className="one-line">{light.label}</span>
              <span className={`${s.addMeta} fig`}>
                {light.led_count} {light.led_count === 1 ? "LED" : "LEDs"}
                {shownWords(light) ? ` · ${shownWords(light)}` : ""}
                {light.connected ? "" : " · not connected"}
              </span>
            </span>
            <span className={n.rowEnd}>
              <span className={s.addWhere}>{where}</span>
              {!mineRow && <span className={n.action}>{action}</span>}
            </span>
          </button>
        </div>
        {/* The daemon deletes only lights on a device it never drives. A driven device that is
            just unplugged shows as not connected but its light cannot be removed (409), so no
            Remove is offered for it (#497). */}
        {!light.connected && !driven(light.light.device_id) && (
          <IconButton
            label={`Remove ${light.label}`}
            icon={<Trash size={16} />}
            size="sm"
            className={s.addRemove}
            busy={removing === light.light.id}
            onClick={() => {
              setRemoveError(null);
              setConfirming(light.light.id);
            }}
          />
        )}
      </div>
      {confirming === light.light.id && (
        <div className="confirm slide-in" role="alert" data-testid="remove-confirm">
          <span>
            Remove <span className="fig">{light.label}</span>? It leaves every group and the lights
            list.
          </span>
          <AccessKeyRow className={s.confirmActions}>
            <Button
              size="sm"
              variant="danger"
              busy={removing === light.light.id}
              data-access-key="r"
              aria-keyshortcuts="Alt+R"
              onClick={() => void removeLight(light)}
            >
              <KeyLabel text="Remove" letter="r" />
            </Button>
            <Button size="sm" variant="ghost" data-access-key="c" aria-keyshortcuts="Alt+C" onClick={() => setConfirming(null)}>
              <KeyLabel text="Cancel" letter="c" />
            </Button>
          </AccessKeyRow>
        </div>
      )}
      {confirming === light.light.id && removeError?.id === light.light.id && (
        <ErrorState
          compact
          error={removeError.error}
          context="The light was not removed:"
          next="Press Remove again."
        />
      )}
    </li>
    );
  };

  // The order a person placing a light wants (#751): the unassigned and newly plugged-in
  // devices first, then the ones another group holds, and this group's own devices last.
  const unread = lights.length === 0 ? notRead : null;
  const sections = unread === "loading" ? (
    <SkeletonLines rows={3} />
  ) : unread === "failed" ? (
    <ul className={s.addRows}>
      <li className={s.addEmpty}>The devices could not be read. Trying again.</li>
    </ul>
  ) : (
    <>
      <section className={s.addSection} aria-label="Unassigned devices">
        <h3 className={s.pickerHeading}>Unassigned devices</h3>
        <ul className={s.addRows}>
          {free.length === 0 ? (
            <li className={s.addEmpty}>{lights.length === 0 ? "No devices yet." : "Every device is in a group."}</li>
          ) : (
            free.map((l) => row(l, "Unassigned", false))
          )}
        </ul>
      </section>
      <section className={s.addSection} aria-label="In other groups">
        <h3 className={s.pickerHeading}>In other groups</h3>
        <ul className={s.addRows}>
          {others.length === 0 ? (
            <li className={s.addEmpty}>No other group holds a device.</li>
          ) : (
            others.map((l) => row(l, `In ${groupOf(scene, l.light.id)?.name ?? ""}`, false))
          )}
        </ul>
      </section>
      {groupId !== "new" && (
        <section className={s.addSection} aria-label="In this group">
          <h3 className={s.pickerHeading}>In this group</h3>
          <ul className={s.addRows}>
            {mine.length === 0 ? (
              <li className={s.addEmpty}>This group has no devices yet.</li>
            ) : (
              mine.map((l) => row(l, "In this group", true))
            )}
          </ul>
        </section>
      )}
    </>
  );
  return (
    <div className={s.addList} data-testid="add-devices" aria-busy={unread === "loading" || undefined}>
      {sections}
      {flashFailure && !onFlashFailure && (
        <ErrorState compact context="That light could not be flashed:" error={flashFailure} />
      )}
      {/* Inside an existing group this list confirms its own picks. On the New group page the
          caller owns the picks and its Create key confirms them, so no second confirm row. */}
      {!onToggleLight && (
        <div className={n.footer}>
          <span className={n.count} aria-live="polite">
            {selected.length === 0
              ? "No devices selected"
              : `${selected.length} selected`}
          </span>
          <Button variant="ghost" size="sm" onClick={onClose}>
            Cancel
          </Button>
          <Button
            variant="primary"
            size="sm"
            disabled={selected.length === 0}
            onClick={confirm}
          >
            {selected.length === 1 ? "Add 1 device" : `Add ${selected.length} devices`}
          </Button>
        </div>
      )}
    </div>
  );
}
