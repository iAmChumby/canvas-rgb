"use client";

// The devices in one group, in the order the owner put them.
//
// A member is dragged by its grip to another place; the order previews under the pointer and is
// saved once, on release, as one undoable change. Escape calls the drag off. The up and down keys
// on each row (and the arrow keys on the grip) do the same with a click.
// Taking a device out sends it to Unassigned. Taking the last one out takes the group with it:
// a group with no devices is not a group, and the undo toast brings it back.

import { useCallback, useEffect, useMemo, useRef, useState, type PointerEvent as ReactPointerEvent } from "react";
import { ArrowDown, ArrowUp, DotsSixVertical, X } from "@phosphor-icons/react";
import { IconButton } from "@/components/Button";
import { Tooltip } from "@/components/Tooltip";
import { dismissNotification, notify } from "@/components/Notify";
import { cancelPress, DRAG_THRESHOLD, refuseDragStart } from "@/lib/pressDrag";
import { shownWords } from "@/views/chain/limits";
import { groupGoneMessage, takeLightOut } from "@/views/scenes/groupEdit";
import type { FitKind } from "@/proto/FitKind";
import type { LightView } from "@/proto/LightView";
import type { UseScene } from "@/views/scenes/useScene";
import s from "@/views/scenes/scenes.module.css";

/** How a pattern lands on one device, in the owner's words (spec "Fit"). */
const FIT_WORDS: Record<FitKind, string> = {
  exact: "Fits",
  stretched: "Stretched",
  other_shape: "Built for a different shape",
  one_led: "One LED shows the first color",
};

export interface MemberListProps {
  groupId: string;
  /** Every light the editor knows, so a member can be named. */
  lights: LightView[];
  use: UseScene;
}

export function MemberList({ groupId, lights, use }: MemberListProps) {
  const { edit, undo } = use;
  const scene = use.scene;
  const group = scene?.groups.find((g) => g.id === groupId) ?? null;
  const listRef = useRef<HTMLUListElement>(null);
  /** The member the pointer is holding. */
  const [held, setHeld] = useState<string | null>(null);
  /**
   * The order the drag is showing, before it is saved: null when nothing is dragged. The list
   * follows it, so the rows preview the drag; the scene is written once, on release.
   */
  const [preview, setPreview] = useState<string[] | null>(null);
  const previewRef = useRef<string[] | null>(null);
  const drag = useRef<{ id: string; pointerId: number; x: number; y: number; moved: boolean } | null>(null);
  /** Takes the drag's listeners off the window: cleared when the drag ends or the list goes. */
  const stopListening = useRef<(() => void) | null>(null);
  /** What the keyboard is told: where a device went, as on the group rows. */
  const [status, setStatus] = useState("");

  const byId = useMemo(() => new Map(lights.map((l) => [l.light.id, l])), [lights]);
  const members = useMemo(() => group?.members ?? [], [group?.members]);
  /** What the list shows: the drag's preview while it lasts, the group's order otherwise. */
  const shown = preview ?? members;
  /**
   * How the group's pattern lands on each device, from the daemon (`group_states[].fits`). Empty
   * for a canvas effect, so a canvas group's devices carry no flag and no room for one.
   */
  const fits = useMemo(() => {
    const state = use.states.find((x) => x.id === groupId);
    return new Map((state?.fits ?? []).map((f) => [f.light, f.fit]));
  }, [use.states, groupId]);

  /**
   * Saves one order of the group's members: one change, one undo step.
   *
   * The order is the drag's, but the group can have changed while it lasted (another window adds
   * or removes a device). The draft is the current one, so the order is applied to the members
   * that are still there, in their own slots: a device that went stays gone, and one that
   * arrived keeps its place.
   */
  const saveOrder = useCallback(
    (order: string[]) => {
      edit((draft) => {
        const g = draft.groups.find((x) => x.id === groupId);
        if (!g) return;
        const kept = g.members.filter((m) => order.includes(m));
        const wished = order.filter((m) => kept.includes(m));
        let i = 0;
        g.members = g.members.map((m) => (order.includes(m) ? (wished[i++] ?? m) : m));
      }, "Move a device in its group");
    },
    [edit, groupId],
  );

  /** Moves one member one place: the path of the arrow keys and of the row's own keys. */
  const moveOne = useCallback(
    (id: string, delta: number) => {
      const from = members.indexOf(id);
      const to = from + delta;
      if (from < 0 || to < 0 || to >= members.length) return;
      const order = [...members];
      order.splice(from, 1);
      order.splice(to, 0, id);
      saveOrder(order);
      const name = byId.get(id)?.label ?? id;
      setStatus(`${name}, position ${to + 1} of ${members.length}.`);
    },
    [byId, members, saveOrder],
  );

  /**
   * The place the pointer is over, counted in the list without the member being held: the row
   * it is on, and whether the pointer is above or below that row's middle.
   */
  const indexAt = useCallback((y: number, id: string): number | null => {
    const list = listRef.current;
    if (!list) return null;
    const rows = [...list.querySelectorAll<HTMLElement>("[data-member]")].filter(
      (row) => row.getAttribute("data-member") !== id,
    );
    for (let i = 0; i < rows.length; i += 1) {
      const box = rows[i]?.getBoundingClientRect();
      if (!box) continue;
      if (y < box.top || y > box.bottom) continue;
      return y > box.top + box.height / 2 ? i + 1 : i;
    }
    return null;
  }, []);

  const onGripDown = useCallback(
    (id: string, event: ReactPointerEvent<HTMLButtonElement>) => {
      cancelPress(event);
      // One drag at a time: a second pointer (a second finger, a second button) neither takes
      // the held member nor ends the drag that is running.
      if (drag.current || event.button > 0) return;
      drag.current = { id, pointerId: event.pointerId, x: event.clientX, y: event.clientY, moved: false };
      setHeld(id);
      previewRef.current = [...members];
      setPreview(previewRef.current);

      /** Takes the drag's listeners off the window. */
      const off = () => {
        window.removeEventListener("pointermove", onMove);
        window.removeEventListener("pointerup", onUp);
        window.removeEventListener("pointercancel", onCancel);
        window.removeEventListener("keydown", onKey, true);
        window.removeEventListener("blur", onBlur);
        if (stopListening.current === off) stopListening.current = null;
      };
      stopListening.current = off;

      /** Ends the drag: the preview goes, and the order is saved only when it changed. */
      const finish = (save: boolean) => {
        const start = drag.current;
        drag.current = null;
        const order = previewRef.current;
        previewRef.current = null;
        setPreview(null);
        setHeld(null);
        off();
        if (!start || !save || !order) return;
        if (order.join("|") === members.join("|")) return;
        saveOrder(order);
      };
      const onMove = (e: PointerEvent) => {
        const start = drag.current;
        if (e.pointerId !== start?.pointerId) return;
        // The pointer is not down any more: the button was let go of outside the window, or the
        // drag was taken away. The drag ends here, without a write.
        if (e.buttons === 0) {
          finish(false);
          return;
        }
        // A press is not a drag: the pointer travels past the usual threshold before anything moves.
        // From then on it is one, also when it comes back to where it started.
        if (!start.moved && Math.hypot(e.clientX - start.x, e.clientY - start.y) < DRAG_THRESHOLD) return;
        start.moved = true;
        const at = indexAt(e.clientY, id);
        if (at === null) return;
        const current = previewRef.current;
        if (!current) return;
        const rest = current.filter((m) => m !== id);
        const target = Math.max(0, Math.min(rest.length, at));
        const next = [...rest.slice(0, target), id, ...rest.slice(target)];
        if (next.join("|") === current.join("|")) return;
        previewRef.current = next;
        setPreview(next);
      };
      // Only the pointer that began the drag ends it.
      const onUp = (e: PointerEvent) => {
        if (e.pointerId !== drag.current?.pointerId) return;
        finish(true);
      };
      const onCancel = (e: PointerEvent) => {
        if (e.pointerId !== drag.current?.pointerId) return;
        finish(false);
      };
      // Escape calls the drag off. It is heard in the capture phase, before the sheet's own
      // Escape, so the sheet stays open and only the drag is called off.
      const onKey = (e: KeyboardEvent) => {
        if (e.key !== "Escape") return;
        e.preventDefault();
        e.stopPropagation();
        finish(false);
      };
      const onBlur = () => finish(false);
      window.addEventListener("pointermove", onMove);
      window.addEventListener("pointerup", onUp);
      window.addEventListener("pointercancel", onCancel);
      window.addEventListener("keydown", onKey, true);
      window.addEventListener("blur", onBlur);
    },
    [indexAt, members, saveOrder],
  );

  // The list goes away while a drag lasts: its listeners come off the window with it.
  useEffect(() => () => stopListening.current?.(), []);

  /**
   * Puts the focus on a row's grip. A Move key at the end of the list is disabled after its press,
   * and a disabled key drops the focus to the page: the grip keeps the keyboard in the row.
   */
  const focusGrip = useCallback((id: string) => {
    const row = [...(listRef.current?.querySelectorAll<HTMLElement>("[data-member]") ?? [])].find(
      (r) => r.dataset.member === id,
    );
    row?.querySelector<HTMLElement>("button")?.focus();
  }, []);

  /** The toast this list last offered, with the step it belongs to (#916 A-238). */
  const goneToast = useRef<{ id: string; step: object | null } | null>(null);

  // The toast goes when its step is no longer the top one.
  useEffect(() => {
    const toast = goneToast.current;
    if (!toast) return;
    if (use.undoStep?.() === toast.step) return;
    goneToast.current = null;
    dismissNotification(toast.id);
  }, [use.undoLabel, use]);

  /** Takes a device out of the group. The last one out takes the group with it. */
  const remove = useCallback(
    (id: string) => {
      let gone: string[] = [];
      edit((draft) => {
        gone = takeLightOut(draft, groupId, id);
      }, "Take a device out of the group");
      if (gone.length > 0) {
        const step = use.undoStep?.() ?? null;
        if (goneToast.current) dismissNotification(goneToast.current.id);
        const id2 = notify(groupGoneMessage(gone), "warn", {
          label: "Undo",
          onClick: () => {
            if (use.undoStep?.() !== step) return;
            undo();
          },
        });
        goneToast.current = { id: id2, step };
      }
    },
    [edit, groupId, undo, use],
  );

  if (!group) return null;

  return (
    <div className={s.members}>
      <ul className={s.memberList} ref={listRef} aria-label="The devices in this group">
        {shown.map((id, at) => {
          const light = byId.get(id);
          const name = light?.label ?? id;
          const fit = fits.get(id);
          return (
            <li className={s.member} key={id} data-member={id} data-held={held === id ? "true" : undefined}>
              <Tooltip label={`Move ${name}: drag, or press Ctrl+↑/↓`} holdOnPress>
                <button
                  type="button"
                  className={`${s.grip} ${s.handle}`}
                  aria-label={`Move ${name}`}
                  onPointerDown={(event) => onGripDown(id, event)}
                  onDragStart={refuseDragStart}
                  onKeyDown={(event) => {
                    // Ctrl+Arrow moves the device one place, as on the group grip (#723); a bare
                    // arrow moves nothing, so looking around the list never reorders it.
                    if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
                    if (!event.ctrlKey || event.altKey || event.shiftKey || event.metaKey) return;
                    event.preventDefault();
                    moveOne(id, event.key === "ArrowUp" ? -1 : 1);
                  }}
                >
                  <DotsSixVertical size={16} aria-hidden="true" />
                </button>
              </Tooltip>
              <span className={s.memberName}>
                <span className="one-line">{name}</span>
                <span className={`${s.memberLeds} fig`}>
                  {light
                    ? `${light.led_count} ${light.led_count === 1 ? "LED" : "LEDs"}${shownWords(light) ? ` · ${shownWords(light)}` : ""}`
                    : "not read"}
                </span>
                {/* A device that is away stays in the list and says so here, in the same amber
                    the group row counts it in (#741): the row is the device the count means. */}
                {light && !light.connected && <span className={s.away}>not connected</span>}
                {/* A pattern group says what the pattern does to this device. Nothing is refused,
                    so every device of the group that the daemon flags says so. */}
                {fit && (
                  <span className={s.memberFit} data-fit={fit}>
                    {FIT_WORDS[fit]}
                  </span>
                )}
              </span>
              {/* The order without a drag (#724): the same move as the grip's Ctrl+Arrow, as one
                  press, for a finger or a pointer that does not drag. */}
              <span className={s.memberKeys}>
                <IconButton
                  label={`Move ${name} up`}
                  size="sm"
                  icon={<ArrowUp size={14} />}
                  disabled={preview !== null || at === 0}
                  onClick={() => {
                    // The key goes disabled when the row is first: the grip keeps the focus.
                    moveOne(id, -1);
                    if (at === 1) focusGrip(id);
                  }}
                />
                <IconButton
                  label={`Move ${name} down`}
                  size="sm"
                  icon={<ArrowDown size={14} />}
                  disabled={preview !== null || at === shown.length - 1}
                  onClick={() => {
                    // The key goes disabled when the row is last: the grip keeps the focus.
                    moveOne(id, 1);
                    if (at === shown.length - 2) focusGrip(id);
                  }}
                />
                <IconButton
                  label={`Take ${name} out of this group`}
                  icon={<X size={16} />}
                  onClick={() => remove(id)}
                />
              </span>
            </li>
          );
        })}
      </ul>
      {members.length === 0 && <p className={s.memberEmpty}>This group has no devices yet.</p>}
      {/* What the keyboard is told: where a device went. */}
      <span role="status" className="sr-only">
        {status}
      </span>
    </div>
  );
}
