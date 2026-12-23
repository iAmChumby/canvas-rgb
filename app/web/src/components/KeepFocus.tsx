"use client";

import { useRef, type ReactNode } from "react";
import { useKeepFocus } from "@/lib/useKeepFocus";

/** Wraps what can go away while focused: the focus moves to a neighbor, not to the body. */
export function KeepFocus({ children }: { children: ReactNode }) {
  const ref = useRef<HTMLSpanElement>(null);
  useKeepFocus(ref);
  return (
    <span ref={ref} style={{ display: "contents" }}>
      {children}
    </span>
  );
}
