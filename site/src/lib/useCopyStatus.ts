"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import { copyText } from "./clipboard.mjs";

export type CopyOutcome = "idle" | "copied" | "failed";

/**
 * The one label state for copy buttons on the site (#926): idle ("Copy"), copied, or failed.
 * The label returns to idle on its own after `resetMs`.
 */
export function useCopyStatus(resetMs: number) {
  const [state, setState] = useState<CopyOutcome>("idle");
  const timer = useRef<number | null>(null);
  useEffect(
    () => () => {
      if (timer.current !== null) window.clearTimeout(timer.current);
    },
    [],
  );
  const finish = useCallback(
    (ok: boolean) => {
      if (timer.current !== null) window.clearTimeout(timer.current);
      setState(ok ? "copied" : "failed");
      timer.current = window.setTimeout(() => {
        setState("idle");
        timer.current = null;
      }, resetMs);
    },
    [resetMs],
  );
  const copy = useCallback(
    async (text: string) => {
      const ok = await copyText(text);
      finish(ok);
      return ok;
    },
    [finish],
  );
  const at = state === "idle" ? 0 : state === "copied" ? 1 : 2;
  return { state, at, copy, finish };
}
