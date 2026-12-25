"use client";

import { useState } from "react";
import { ErrorState } from "@/components/ErrorState";
import { KeepFocus } from "@/components/KeepFocus";
import { useSnap } from "@/lib/store";
import s from "./ErrorState.module.css";

/**
 * The note that what a page shows may be old (#576, K1): the last read failed and the page keeps
 * what it had. The row is there with or without the note. `everyMs` is the beat the store reads
 * this area on.
 */
export function StaleNotice({
  message,
  error,
  everyMs,
  area,
  className,
  onRetry,
  direct = false,
}: {
  message: string;
  /** The failed read, or null while the page is up to date. */
  error: string | null;
  everyMs: number;
  /** The store's name for the read, so the line shows its Try again running. */
  area: "devices" | "displays" | "effects" | "fans" | "lights" | "settings";
  className?: string;
  onRetry: () => void;
  /** The line carries its own Try again, beside Details. */
  direct?: boolean;
}) {
  // While canvas-rgb itself is not answering the polls back off, so no beat is promised.
  const away = useSnap((s) => s.statusError !== null);
  const beat = everyMs === 1000 ? "every second" : `every ${everyMs / 1000} s`;
  const busy = useSnap((s) => s.pending.includes(area));
  // A Try again that ended with the read still failed says so: the line would else read as before.
  const [was, setWas] = useState(busy);
  const [failedAgain, setFailedAgain] = useState(false);
  if (was !== busy) {
    setWas(busy);
    setFailedAgain(!busy);
  }
  if (failedAgain && error === null) setFailedAgain(false);
  const coming = away ? "Retrying when canvas-rgb answers." : `Retrying ${beat}.`;
  return (
    <div className={className ? `${s.slot} ${className}` : s.slot} data-slot="stale-notice">
      {error !== null ? (
        <KeepFocus>
        <ErrorState
          compact
          details
          lineRetry={direct}
          message={message}
          error={error}
          next={busy ? "Trying again…" : failedAgain ? `Tried again, and it failed. ${coming}` : coming}
          busy={busy}
          onRetry={onRetry}
        />
        </KeepFocus>
      ) : null}
    </div>
  );
}
