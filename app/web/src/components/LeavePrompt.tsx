"use client";

// The prompt that asks before unsaved work is dropped (#474). The stack builder and the pattern
// editor use the same one, with the same words: Save keeps the work and goes on, Discard throws
// it away and leaves, Keep editing stays.
//
// The row reads Save, Discard, Keep editing (#749): the affirmative key first, as a Windows
// commit row does, and every other dialog footer in the app agrees with it. The keyboard still
// opens on Keep editing, the safe answer, rather than on whichever button is first.

import { useEffect, useRef, type RefObject } from "react";
import { Button } from "@/components/Button";
import { Mnemonic } from "@/components/Mnemonic";
import { useAccessKeys } from "@/lib/useAccessKeys";
import { useAltHeld } from "@/lib/useAltHeld";

export function LeavePrompt({
  promptRef,
  saveState,
  subject = "stack",
  onKeepEditing,
  onDiscard,
  onSave,
}: {
  promptRef: RefObject<HTMLDivElement | null>;
  saveState: "idle" | "saving";
  /** What the work is: a stack, a pattern. The sentence names it. */
  subject?: string;
  onKeepEditing: () => void;
  onDiscard: () => void;
  onSave: () => void;
}) {
  const keepRef = useRef<HTMLButtonElement | null>(null);
  // Alt+letter reaches the row's keys (#723): S saves, D discards, K keeps editing. The letters
  // are underlined while Alt is held, and only this prompt's keys answer while it is open.
  const alt = useAltHeld();
  useAccessKeys(promptRef);

  // The editors that open this prompt focus the row's first button on open, which is now Save.
  // One microtask later — after their effect — the focus moves to Keep editing, so Enter or Space
  // never throws work away by accident (#749).
  useEffect(() => {
    let cancelled = false;
    queueMicrotask(() => {
      if (!cancelled) keepRef.current?.focus();
    });
    return () => {
      cancelled = true;
    };
  }, []);

  return (
    <div className="rd-scrim" role="presentation">
      <div
        className="rd-picker rd-confirm"
        role="alertdialog"
        aria-modal="true"
        aria-label="Unsaved changes"
        ref={promptRef}
      >
        <div className="rd-picker-head">
          <div>
            <h2>Save your changes?</h2>
            <p>The {subject} has changes that are not saved. Leaving now loses them.</p>
          </div>
        </div>
        <div className="rd-picker-foot">
          <Button
            size="sm"
            variant="primary"
            busy={saveState === "saving"}
            data-access-key="s"
            aria-keyshortcuts="Alt+S"
            onClick={onSave}
          >
            {alt ? <Mnemonic text="Save" letter="s" /> : "Save"}
          </Button>
          <Button
            size="sm"
            variant="danger"
            disabled={saveState === "saving"}
            data-access-key="d"
            aria-keyshortcuts="Alt+D"
            onClick={onDiscard}
          >
            {alt ? <Mnemonic text="Discard" letter="d" /> : "Discard"}
          </Button>
          <Button
            size="sm"
            variant="ghost"
            ref={keepRef}
            data-access-key="k"
            aria-keyshortcuts="Alt+K"
            onClick={onKeepEditing}
          >
            {alt ? <Mnemonic text="Keep editing" letter="k" /> : "Keep editing"}
          </Button>
        </div>
      </div>
    </div>
  );
}
