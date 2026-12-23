"use client";

// A whole page that holds edits until its Save key (#473, flow F8): Displays and Peripherals.
// The guard (`useLeaveGuard`), the prompt (`LeavePrompt`) and its focus and Escape behaviour
// (`useFocusTrap`) are the editors' own; what this adds is how a page, which has no Close key and
// stays one history entry, carries out the leave it was asked about.

import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { LeavePrompt } from "@/components/LeavePrompt";
import { useFocusTrap } from "@/components/useFocusTrap";
import { cancelNavigation, continueNavigation } from "@/lib/navigationGuard";
import { useLeaveGuard, type LeaveReason } from "@/lib/useLeaveGuard";

export function useUnsavedPage({
  dirty,
  sentinel,
  subject,
  save,
  discard,
}: {
  /** True while the page holds an edit that leaving would lose. */
  dirty: boolean;
  /** The `history.state` key that marks the guard's own entry. */
  sentinel: string;
  /** What the work is, as the prompt's sentence names it. */
  subject: string;
  /** Saves every edit. False keeps the person on the page: the page shows why. */
  save: () => Promise<boolean>;
  /** Puts every control back to what is saved. */
  discard: () => void;
}): ReactNode {
  const [leaving, setLeaving] = useState<LeaveReason | false>(false);
  const promptRef = useRef<HTMLDivElement | null>(null);
  const pendingLeave = useRef(false);
  useEffect(() => {
    if (dirty) pendingLeave.current = false;
  }, [dirty]);

  const { allowBack, dropSentinel } = useLeaveGuard({
    dirty,
    sentinel,
    onAsk: setLeaving,
    isLeaving: () => pendingLeave.current,
    strictEntry: true,
  });

  /** The guard's entry goes first; then the page change that was asked for happens. */
  const leave = (reason: LeaveReason) => {
    pendingLeave.current = true;
    allowBack();
    dropSentinel(() => (reason === "back" ? window.history.back() : continueNavigation()));
  };

  const keepEditing = useCallback(() => {
    setLeaving(false);
    cancelNavigation();
  }, []);

  useFocusTrap({ panelRef: promptRef, onEscape: keepEditing, capture: false, enabled: leaving !== false });

  if (leaving === false) return null;
  return (
    <LeavePrompt
      promptRef={promptRef}
      saveState="idle"
      subject={subject}
      onKeepEditing={keepEditing}
      onDiscard={() => {
        setLeaving(false);
        discard();
        leave(leaving);
      }}
      onSave={() => {
        setLeaving(false);
        pendingLeave.current = true;
        void save().then((landed) => {
          if (landed) leave(leaving);
          else {
            pendingLeave.current = false;
            cancelNavigation();
          }
        });
      }}
    />
  );
}
