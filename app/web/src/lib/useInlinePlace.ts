"use client";

import { useCallback, useEffect, useRef } from "react";
import { notify } from "@/components/Notify";
import { toastText } from "@/lib/errors";

/**
 * Where a failure that arrives late is said (#798). `inline` shows it beside its control; when the
 * control's surface has closed while the request ran (the page left, `there` says no), it is a
 * toast, so it is never lost.
 */
export function useInlinePlace() {
  const alive = useRef(true);
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
    };
  }, []);
  return useCallback((lead: string | undefined, e: unknown, inline: () => void, there?: () => boolean) => {
    if (alive.current && (there?.() ?? true)) inline();
    else notify(toastText(e, lead), "down");
  }, []);
}
