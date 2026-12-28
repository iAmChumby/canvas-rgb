"use client";

// The builder's global keys (#257 phase 4), moved out of StackBuilder.tsx unchanged: Ctrl+Z,
// Ctrl+Shift+Z and Ctrl+Y take a step back and again, and Ctrl+D copies the picked layer. A field,
// a select, a popover and any open surface keeps its own keys.

import { useEffect } from "react";
import { canTakeEditorKey } from "@/lib/browserGuard";

export function useBuilderKeys({
  draft,
  pickerFor,
  leaving,
  naming,
  maskFor,
  dragSource,
  pickedRef,
  undoNow,
  redoNow,
  duplicate,
}: {
  draft: unknown;
  pickerFor: string | null;
  leaving: boolean | string;
  naming: boolean;
  maskFor: string | null;
  dragSource: unknown;
  pickedRef: { current: string | null };
  undoNow: () => void;
  redoNow: () => void;
  duplicate: (id: string) => void;
}) {
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      // The shared guard keeps AltGr, text fields, selects, popovers and any key the stage or a
      // row already took out. The flags below are the surfaces this builder knows are open: the
      // mask picker, the area picker, the leave and name prompts, and a drag in progress.
      if (!canTakeEditorKey(event, Boolean(pickerFor || leaving || naming || maskFor || dragSource))) return;
      const key = event.key.toLowerCase();
      if (key === "z" && !event.shiftKey) {
        event.preventDefault();
        undoNow();
        return;
      }
      if ((key === "z" && event.shiftKey) || key === "y") {
        event.preventDefault();
        redoNow();
        return;
      }
      if (key === "d" && pickedRef.current !== null) {
        event.preventDefault();
        duplicate(pickedRef.current);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
    // `duplicate` reads the draft it was rendered with; the listener is re-registered with it.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [draft, pickerFor, leaving, naming, maskFor, dragSource]);
}
