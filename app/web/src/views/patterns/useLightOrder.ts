"use client";

// The record of what the pattern editor wrote to each light, and the one restore every leave runs
// (#740). The shape, the first LED and the direction are light properties that take effect at
// once, so Cancel, Discard, Back and a closed window put them back where they were.
//
// A record is taken before the first write to a light and kept in browser storage until a restore
// or a save clears it. A field goes back only while the light still holds what this editor last
// wrote: a light changed from another window keeps that change, and the editor says so. Writes to
// one light run one at a time, and the restore waits for them, so a late write cannot land after
// it (#481, docs/bug-classes/react-lifecycle.md). A closed window cannot read the light before
// putting it back, so it sends nothing: the record stays in browser storage and the next open
// offers to finish it, or names the other window's change that stayed (#917).

import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "@/lib/endpoints";
import { caught, type Failure } from "@/lib/errors";
import { effectiveFirstLed } from "@/lib/ledOrder";
import { removeLocal, storeLocal } from "@/lib/storage";
import { refreshLights, useSnap } from "@/lib/store";
import type { Arrangement } from "@/proto/Arrangement";
import type { LightPatch } from "@/proto/LightPatch";
import type { LightView } from "@/proto/LightView";

/** Where a light's LED order stands: the shape, the first LED in force and the direction. */
export interface OrderValues {
  arrangement: Arrangement;
  first_led: number;
  reversed: boolean;
}

/** What one light held before this editor touched it, and what the editor last wrote. */
export interface LightRecord {
  original: OrderValues;
  last: OrderValues;
}

/** What a restore did. */
export interface RestoreResult {
  /** `clean`: every field was put back. `changed`: some field was someone else's and stayed. */
  outcome: "clean" | "changed" | "failed";
  /** The fields of other windows' changes that stayed, by light label ("Fan 1: LED order"). */
  changed: string[];
}

/** The key the record lives under, so a closed window's change is offered on the next open. */
export const ORDER_KEY = "canvas-rgb.pattern-led-order";

/**
 * A light's order as the person sees it. The first LED is the one in force: a light with none runs
 * from LED 0, or from its last LED backwards (`effectiveFirstLed`, the notch's own value). Stored
 * this way, the restore is one PATCH carrying every field, which the daemon applies or refuses as
 * one save (`crates/canvas-daemon/src/api/lights.rs`, `patch_light`).
 */
export function orderOf(view: LightView): OrderValues {
  return {
    arrangement: view.light.arrangement,
    first_led: effectiveFirstLed(view.light.first_led, view.light.reversed, view.led_count),
    reversed: view.light.reversed,
  };
}

function sameOrder(a: OrderValues, b: OrderValues): boolean {
  return (
    a.arrangement === b.arrangement && a.first_led === b.first_led && a.reversed === b.reversed
  );
}

/** What the light holds after `patch` landed, as the daemon keeps it (`patch_light` normalises). */
function applied(last: OrderValues, patch: LightPatch, count: number | undefined): OrderValues {
  const reversed = patch.reversed ?? last.reversed;
  // A first LED always travels with its direction from this editor (`directionPatch`), so the
  // effective value can be read from the patch itself.
  const first =
    patch.first_led === undefined
      ? last.first_led
      : count === undefined
        ? patch.first_led
        : effectiveFirstLed(patch.first_led, reversed, count);
  return {
    arrangement: patch.arrangement ?? last.arrangement,
    first_led: first,
    reversed,
  };
}

/**
 * The fields to put back, and the fields that are someone else's now. A field goes back only while
 * the light still holds what this editor last wrote; the first LED and the direction go together,
 * because the first LED in force is the pair's.
 */
function restorePlan(
  original: OrderValues,
  last: OrderValues,
  current: OrderValues,
): { patch: LightPatch | null; changed: string[] } {
  const patch: LightPatch = {};
  const changed: string[] = [];
  if (last.arrangement !== original.arrangement) {
    if (current.arrangement === last.arrangement) patch.arrangement = original.arrangement;
    else if (current.arrangement !== original.arrangement) changed.push("shape");
  }
  const pair =
    last.first_led !== original.first_led || last.reversed !== original.reversed;
  if (pair) {
    if (current.first_led === last.first_led && current.reversed === last.reversed) {
      patch.first_led = original.first_led;
      patch.reversed = original.reversed;
    } else if (
      current.first_led !== original.first_led ||
      current.reversed !== original.reversed
    ) {
      changed.push("LED order");
    }
  }
  return { patch: Object.keys(patch).length > 0 ? patch : null, changed };
}

function readStored(): Record<string, LightRecord> {
  if (typeof window === "undefined") return {};
  try {
    const raw = window.localStorage.getItem(ORDER_KEY);
    if (!raw) return {};
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null) return {};
    const out: Record<string, LightRecord> = {};
    for (const [id, value] of Object.entries(parsed as Record<string, unknown>)) {
      const record = value as Partial<LightRecord> | null;
      const original = record?.original;
      const last = record?.last;
      if (
        original &&
        last &&
        typeof original.arrangement === "string" &&
        typeof original.first_led === "number" &&
        typeof original.reversed === "boolean" &&
        typeof last.arrangement === "string" &&
        typeof last.first_led === "number" &&
        typeof last.reversed === "boolean"
      ) {
        out[id] = { original, last };
      }
    }
    return out;
  } catch {
    return {};
  }
}

function writeStored(records: Map<string, LightRecord>): void {
  try {
    if (records.size === 0) removeLocal(ORDER_KEY);
    else storeLocal(ORDER_KEY, JSON.stringify(Object.fromEntries(records)));
  } catch {
    // A refused write costs only the next open's offer: this session still restores.
  }
}

/**
 * The record of this editor's light writes. `write` puts one PATCH on a light's queue and keeps
 * the record; `restore` waits for the queue and puts back what is still this editor's; `clear`
 * keeps a saved layout. `offer` is a record a closed window left behind, for the note row.
 */
export function useLightOrder(): {
  /** Writes one light patch and answers with the light the daemon returned; `after` runs inside the same queued step once it landed. */
  write(lightId: string, patch: LightPatch, after?: () => void): Promise<LightView>;
  /** Waits until every queued light write has settled, without touching the lights. */
  settle(): Promise<void>;
  restore(opts?: { quiet?: boolean }): Promise<RestoreResult>;
  /** Forgets what the saved document now holds; keeps a record it does not describe. */
  clear(savedArrangement: Arrangement): Promise<void>;
  dirty: boolean;
  /** A restore is putting the light back: the LED-order keys are disabled while it runs. */
  restoring: boolean;
  problem: Failure | null;
  offer: { light: string; label: string }[];
  elsewhere: string[];
  putBack(): Promise<void>;
  keep(): void;
  /** Takes a failed restore's reason off the row, once the person has moved on. */
  dismiss(): void;
} {
  const lights = useSnap((state) => state.lights);
  const lightsRef = useRef(lights);
  useEffect(() => {
    lightsRef.current = lights;
  }, [lights]);

  const records = useRef<Map<string, LightRecord> | null>(null);
  if (records.current === null) records.current = new Map(Object.entries(readStored()));
  const queues = useRef<Map<string, Promise<unknown>>>(new Map());
  const mounted = useRef(true);
  const restoring = useRef<Promise<RestoreResult> | null>(null);
  const [dirty, setDirty] = useState(false);
  const [restoringNow, setRestoringNow] = useState(false);
  const [problem, setProblem] = useState<Failure | null>(null);
  const [offer, setOffer] = useState<{ light: string; label: string }[]>([]);
  const offerRef = useRef<{ light: string; label: string }[]>([]);
  useEffect(() => {
    offerRef.current = offer;
  }, [offer]);
  const [elsewhere, setElsewhere] = useState<string[]>([]);
  const looked = useRef(false);

  /** Runs one write for a light after every write queued before it. */
  const enqueue = useCallback(<T,>(lightId: string, work: () => Promise<T>): Promise<T> => {
    const previous = queues.current.get(lightId) ?? Promise.resolve();
    const next = previous.catch(() => undefined).then(work);
    queues.current.set(
      lightId,
      next.catch(() => undefined),
    );
    return next;
  }, []);

  /** Waits until no write is queued for any light, including ones queued while waiting. */
  const drain = useCallback(async () => {
    for (;;) {
      const waiting = [...queues.current.entries()];
      if (waiting.length === 0) return;
      await Promise.allSettled(waiting.map(([, write]) => write));
      const now = [...queues.current.entries()];
      if (now.length === waiting.length && now.every(([id, write], i) => id === waiting[i]?.[0] && write === waiting[i]?.[1])) {
        return;
      }
    }
  }, []);

  const write = useCallback(
    (lightId: string, patch: LightPatch, after?: () => void): Promise<LightView> => {
      // While the restore owns the lights, a write could land after it and leave the light
      // changed with no record of what it was: the keys are disabled for this, and the history's
      // own writes are refused too.
      if (restoring.current) {
        return Promise.reject(new Error("the light is being put back; try again in a moment"));
      }
      // The light is changing from this press on, even before the answer: a leave during the
      // write must ask like any other unsaved change (#740).
      if (mounted.current) setDirty(true);
      const queued = enqueue(lightId, async () => {
        const view = lightsRef.current?.find((light) => light.light.id === lightId);
        let record = records.current?.get(lightId);
        // A write on a light whose last session's change is still on offer keeps that change:
        // the offer was answered by editing, so this session starts from what the light shows.
        if (record && offerRef.current.some((entry) => entry.light === lightId) && view) {
          record.original = orderOf(view);
          setOffer((current) => current.filter((entry) => entry.light !== lightId));
        }
        // The first write to a light records what it held: the shape, the first LED in force and
        // the direction, before anything of this editor's touched it.
        if (!record && view) {
          const now = orderOf(view);
          record = { original: now, last: now };
          records.current?.set(lightId, record);
          writeStored(records.current ?? new Map());
        }
        // The intended value is in the record before the PATCH is sent (#917 round 2): a window
        // closed between the PATCH landing and its answer reopens to its own change offered,
        // not named as another window's. A refused PATCH takes the record back.
        const previousLast = record?.last;
        if (record) {
          record.last = applied(record.last, patch, view?.led_count);
          writeStored(records.current ?? new Map());
        }
        let answered: LightView;
        try {
          answered = await api.lights.patch(lightId, patch);
        } catch (error) {
          if (record && previousLast) {
            record.last = previousLast;
            writeStored(records.current ?? new Map());
          }
          throw error;
        }
        if (record) {
          // Everything back where it started (an undo): nothing is left to restore or to offer.
          if (sameOrder(record.last, record.original)) records.current?.delete(lightId);
          writeStored(records.current ?? new Map());
        }
        // The change is on the light: the caller's own follow-up (the pattern's shape) runs here,
        // inside the queued step, so a save that drains the queue sees it too.
        after?.();
        await refreshLights();
        if (mounted.current) {
          setDirty((records.current?.size ?? 0) > 0);
          setProblem(null);
        }
        // The light the daemon answered is what this write left (#916 round 2): after the
        // refresh above, a caller deciding a put-back compares the newest known light with it.
        return answered;
      });
      return queued.catch((error: unknown) => {
        // The press changed nothing after all: the mark goes back to what the records hold.
        if (mounted.current) setDirty((records.current?.size ?? 0) > 0);
        throw error;
      });
    },
    [enqueue],
  );

  const restore = useCallback(
    (opts?: { quiet?: boolean }): Promise<RestoreResult> => {
      if (restoring.current) return restoring.current;
      if (!opts?.quiet && mounted.current) setRestoringNow(true);
      const run = (async (): Promise<RestoreResult> => {
        await drain();
        if ((records.current?.size ?? 0) === 0) return { outcome: "clean", changed: [] };
        const changed: string[] = [];
        try {
          for (const id of [...(records.current ?? new Map()).keys()]) {
            // One queued step per light, and the plan is made inside it: a write pressed while
            // the restore was starting has landed by now, and `record.last` holds its value, so
            // the restore covers it rather than being overwritten by it.
            await enqueue(id, async () => {
              const record = records.current?.get(id);
              if (!record) return;
              const now = (await api.lights.list()).lights.find((light) => light.light.id === id);
              // A light that is gone has nothing to put back.
              if (!now) {
                records.current?.delete(id);
                writeStored(records.current ?? new Map());
                return;
              }
              // The plan from the light as it is now, field by field, only what is still ours.
              const plan = restorePlan(record.original, record.last, orderOf(now));
              for (const field of plan.changed) changed.push(`${now.label}: ${field}`);
              if (plan.patch) await api.lights.patch(id, plan.patch);
              // Only after this light's write: a record is never dropped while a write it does
              // not cover is still pending (the queue runs them one at a time).
              records.current?.delete(id);
              writeStored(records.current ?? new Map());
            });
          }
          await refreshLights();
          if (mounted.current && !opts?.quiet) {
            setProblem(null);
            setDirty((records.current?.size ?? 0) > 0);
          }
          return { outcome: changed.length > 0 ? "changed" : "clean", changed };
        } catch (error) {
          if (mounted.current && !opts?.quiet) setProblem(caught(error));
          return { outcome: "failed", changed };
        }
      })();
      restoring.current = run.finally(() => {
        restoring.current = null;
        if (!opts?.quiet && mounted.current) setRestoringNow(false);
      });
      return restoring.current;
    },
    [drain, enqueue],
  );

  const clear = useCallback(async (savedArrangement: Arrangement): Promise<void> => {
    // The queue first: a write in flight at Save is either on the light the saved document has,
    // or stays in the record for a later restore.
    await drain();
    for (const [id, record] of [...(records.current ?? new Map())]) {
      // The saved document carries the arrangement only. Matching it settles that field; the
      // first LED and direction are light properties the document does not hold, so a record
      // that changed them stays, and the editor stays unsaved.
      if (record.last.arrangement === savedArrangement) record.original.arrangement = record.last.arrangement;
      if (sameOrder(record.last, record.original)) records.current?.delete(id);
    }
    writeStored(records.current ?? new Map());
    setDirty((records.current?.size ?? 0) > 0);
    setProblem(null);
    setOffer((current) => current.filter((entry) => records.current?.has(entry.light)));
  }, [drain]);

  /** Waits until every queued light write has settled, without touching the lights. */
  const settle = useCallback(() => drain(), [drain]);

  /** Reads a record a closed window left: put back what is still ours, name what is not. */
  useEffect(() => {
    if (looked.current || !lights) return;
    looked.current = true;
    const put: { light: string; label: string }[] = [];
    const other: string[] = [];
    let kept = 0;
    for (const [id, record] of records.current ?? new Map()) {
      const view = lights.find((light) => light.light.id === id);
      if (!view) continue;
      const now = orderOf(view);
      // Decided per field (#917 round 2): a field still holding what the closed window wrote
      // is offered for put-back; a field changed elsewhere stays and is named. A record whose
      // fields are all back where they started offers and names nothing.
      const plan = restorePlan(record.original, record.last, now);
      for (const field of plan.changed) other.push(`${view.label}: ${field}`);
      if (plan.patch) {
        put.push({ light: id, label: view.label });
        kept += 1;
      }
    }
    records.current = new Map(
      [...(records.current ?? new Map())].filter(([id]) => put.some((entry) => entry.light === id)),
    );
    writeStored(records.current);
    setOffer(put);
    setElsewhere(other);
    setDirty(kept > 0);
  }, [lights]);

  const putBack = useCallback(async () => {
    await restore();
    setOffer([]);
  }, [restore]);

  const keep = useCallback(() => {
    for (const entry of offer) records.current?.delete(entry.light);
    writeStored(records.current ?? new Map());
    setOffer([]);
    setDirty((records.current?.size ?? 0) > 0);
  }, [offer]);

  const dismiss = useCallback(() => setProblem(null), []);

  // No pagehide write (#917): a closing window cannot read the light first, so a blind patch of
  // the original values could overwrite another window's change. The records are already in
  // browser storage (`writeStored` on every write); the next open offers to put them back, or
  // names the change that is someone else's now.

  // The editor went away without a leave of its own (the panel closed, the page changed): put
  // the light back, quietly, since there is no row left to say anything in.
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      void restore({ quiet: true });
    };
  }, [restore]);

  return { write, settle, restore, clear, dirty, restoring: restoringNow, problem, offer, elsewhere, putBack, keep, dismiss };
}
