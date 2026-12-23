"use client";

// What a thumbnail says about itself while it has no picture (#716). Words carry the state, the
// mark beside them differs in shape, and neither depends on tone.

import { useSyncExternalStore } from "react";
import { Hourglass, ImageBroken, SpinnerGap } from "@phosphor-icons/react";
import { useLoadDelay } from "@/lib/loadDelay";
import { onThumbQueue, thumbQueued } from "@/lib/thumbs";
import s from "@/components/ThumbState.module.css";

/** After this long the words say the wait is a long one (the 10 s attention limit, ST-22). */
export const LONG_WAIT_MS = 10_000;

export type ThumbWaitWord = "Waiting" | "Loading" | "Still waiting" | "Still loading";

/**
 * The words for a wait. "Waiting" is a request the editor has not sent yet; "Loading" is one it
 * has. The editor cannot tell whether the daemon is drawing a sent one, so it never says so.
 */
export function useThumbWaitWord(id: string, pending: boolean): ThumbWaitWord {
  const queued = useSyncExternalStore(onThumbQueue, () => thumbQueued(id), () => false);
  const long = useLoadDelay(pending, LONG_WAIT_MS);
  if (queued) return long ? "Still waiting" : "Waiting";
  return long ? "Still loading" : "Loading";
}

/** The face of a pending tile: a turning mark and a sweep once sent, a still hourglass before. */
export function ThumbPending({ word }: { word: ThumbWaitWord }) {
  const queued = word.endsWith("aiting");
  return (
    <span className={s.face} aria-hidden="true">
      {!queued && <span className={s.sweep} />}
      <span className={s.body}>
        {queued ? <Hourglass size={16} /> : <SpinnerGap size={16} className="spin" />}
        <span className={s.word}>{word}</span>
      </span>
    </span>
  );
}

/** A picture that will not come. */
export function ThumbFailed() {
  return (
    <span className={`thumb-none ${s.face}`} aria-hidden="true">
      <span className={s.body}>
        <ImageBroken size={16} />
        <span className={s.word}>Could not load</span>
      </span>
    </span>
  );
}
