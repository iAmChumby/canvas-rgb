"use client";

// The builder's draft on the lights (#257 phase 4): Try sends the whole stack to the daemon's
// draft engine and keeps it alive with a heartbeat; Stop restores the previous effect; a lost
// lease is watched down to zero. Moved out of StackBuilder.tsx unchanged.

import { useEffect, useRef, useState } from "react";
import { api } from "@/lib/endpoints";
import { caught, type Failure } from "@/lib/errors";
import { useServiceReturn } from "@/lib/store";
import type { StackSession } from "@/views/effects/stackDraft";
import type { DraftStatus } from "@/proto/DraftStatus";
import type { Stack } from "@/proto/Stack";

export type DraftState = "off" | "starting" | "running" | "expiring" | "restoring" | "restore-error";

const HEARTBEAT_FALLBACK_MS = 5_000;
const LEASE_FALLBACK_MS = 15_000;

export function useDraftOnLights({
  count,
  session,
  mounted,
  stackForServer,
}: {
  count: number;
  session: { current: StackSession | null };
  mounted: { current: boolean };
  stackForServer: () => Stack;
}) {
  const [draftState, setDraftState] = useState<DraftState>("off");
  const [draftError, setDraftError] = useState<Failure | null>(null);
  const [draftNote, setDraftNote] = useState<string | null>(null);
  const [expiresIn, setExpiresIn] = useState(0);
  const draftOn = useRef(false);
  const heartbeatMs = useRef(HEARTBEAT_FALLBACK_MS);
  const leaseMs = useRef(LEASE_FALLBACK_MS);
  const lastBeatAt = useRef(0);
  const restoreStarted = useRef(false);
  /** The restore poll's next ask, and the run it belongs to: a beat that lands again, a Stop or
   *  leaving ends the run, so a leftover ask cannot report a recovered draft as stuck (A-116). */
  const restoreTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const restoreGen = useRef(0);

  /** Stops the restore poll and re-arms it: the next lease expiry may poll again (A-116). */
  function cancelRestorePolling() {
    restoreGen.current += 1;
    restoreStarted.current = false;
    if (restoreTimer.current) {
      clearTimeout(restoreTimer.current);
      restoreTimer.current = null;
    }
  }

  function applyStatus(answer: DraftStatus) {
    heartbeatMs.current = answer.heartbeat_ms || HEARTBEAT_FALLBACK_MS;
    leaseMs.current = answer.lease_ms || LEASE_FALLBACK_MS;
    lastBeatAt.current = Date.now();
    cancelRestorePolling();
  }

  async function beat() {
    const current = session.current;
    if (!draftOn.current || !current) return;
    const { epoch, seq } = current.next();
    try {
      const answer = await api.putDraft({ html: "", stack: stackForServer(), epoch, seq, props: {} });
      if (!mounted.current || !draftOn.current) return;
      current.observe(answer);
      if (!answer.active) {
        draftOn.current = false;
        cancelRestorePolling();
        setDraftState("off");
        return;
      }
      applyStatus(answer);
      setDraftState("running");
      setDraftError(null);
    } catch (e) {
      if (!mounted.current || !draftOn.current) return;
      setDraftError(caught(e));
      setDraftState("expiring");
    }
  }

  // The service answering again beats at once (#928): a draft whose lease ran out in the outage
  // goes back on the lights instead of staying in its restoring or restore-error state.
  useServiceReturn(() => {
    if (draftOn.current) void beat();
  });

  // The 5 s beat while a draft runs (D95.4.5). The interval reads the answer's own timing and
  // the draft from refs, so a render never resets the beat.
  useEffect(() => {
    if (draftState !== "running" && draftState !== "expiring") return;
    const timer = setInterval(() => void beat(), heartbeatMs.current);
    return () => clearInterval(timer);
    // `beat` reads the draft, the session and the engine from refs.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [draftState]);

  const startDraft = async () => {
    if (count === 0) return;
    setDraftState("starting");
    setDraftError(null);
    setDraftNote(null);
    restoreStarted.current = false;
    const current = session.current;
    if (!current) return;
    const { epoch, seq } = current.next();
    try {
      const answer = await api.putDraft({ html: "", stack: stackForServer(), epoch, seq, props: {} });
      if (!mounted.current) return;
      current.observe(answer);
      if (!answer.active) {
        setDraftState("off");
        return;
      }
      draftOn.current = true;
      applyStatus(answer);
      setDraftState("running");
    } catch (e) {
      if (!mounted.current) return;
      setDraftState("off");
      setDraftError(caught(e));
    }
  };

  /** Puts back what played before the draft. True when the lights are free of it. */
  const stopDraft = async (): Promise<boolean> => {
    draftOn.current = false;
    cancelRestorePolling();
    setDraftState("restoring");
    setDraftError(null);
    setDraftNote(null);
    const epoch = session.current?.epoch;
    try {
      const answer = await api.deleteDraft(epoch);
      if (!mounted.current) return true;
      setDraftState("off");
      if (answer.applied === false) {
        // Another page owns the lights now: this Stop ended nothing, and saying it did would be
        // a lie (D95.4.4, item 4).
        setDraftNote("Another window has the lights now; this window's Stop ended nothing.");
      } else if (answer.note) setDraftNote(answer.note);
      return true;
    } catch (e) {
      if (!mounted.current) return false;
      setDraftState("restore-error");
      setDraftError(caught(e));
      return false;
    }
  };

  /** A save ends the draft without restoring the old effect: the activation replaces it. */
  const endDraft = () => {
    draftOn.current = false;
    cancelRestorePolling();
    setDraftState("off");
  };

  // Leaving the builder stops the draft: nothing is left on the lights without a page to stop it.
  // The page's epoch goes with it, so a builder that lost the lights leaves the newer page's
  // draft alone.
  useEffect(
    () => () => {
      cancelRestorePolling();
      if (draftOn.current) {
        draftOn.current = false;
        void api.deleteDraft(session.current?.epoch).catch(() => undefined);
      }
    },
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [],
  );

  // Closing the window ends the draft at once: `pagehide` fires as the page goes away, and a
  // keepalive request still finishes after it, where an ordinary one would be dropped. Without
  // this the draft waited out its lease with nobody left to stop it.
  useEffect(() => {
    const onHide = () => {
      if (!draftOn.current) return;
      draftOn.current = false;
      cancelRestorePolling();
      // For a window that is shown again before it is destroyed: the draft is off, and says so.
      setDraftState("off");
      void api.deleteDraft(session.current?.epoch, { keepalive: true }).catch(() => undefined);
    };
    window.addEventListener("pagehide", onHide);
    return () => window.removeEventListener("pagehide", onHide);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // The lease countdown, as #2's editor counts it (D95.5.8).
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
          const answer = await api.draft();
          if (!mounted.current || gen !== restoreGen.current || !draftOn.current) return;
          if (!answer.active) {
            draftOn.current = false;
            restoreStarted.current = false;
            setDraftState("off");
            if (answer.note) setDraftNote(answer.note);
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
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [draftState]);

  return { draftState, draftError, draftNote, expiresIn, startDraft, stopDraft, endDraft };
}
