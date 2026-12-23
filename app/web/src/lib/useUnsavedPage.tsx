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
  /**
   * Saves every edit. True only when nothing is left unsaved: false keeps the person on the page,
   * after a refused write (the page shows why) or an edit made while the write was out.
   */
  save: () => Promise<boolean>;
  /** Puts every control back to what is saved. */
  discard: () => void;
}): ReactNode {
  const [leaving, setLeaving] = useState<LeaveReason | false>(false);
  const [saving, setSaving] = useState(false);
  const promptRef = useRef<HTMLDivElement | null>(null);
  const pendingLeave = useRef(false);
  // The way out asked for last: a rail link pressed over a Back is where the person is going.
  const asked = useRef<LeaveReason>("navigation");
  // Keep editing and a page that goes away both end the leave a save in flight was for.
  const attempt = useRef(0);
  useEffect(() => {
    if (dirty) pendingLeave.current = false;
  }, [dirty]);

  const { allowBack, dropSentinel } = useLeaveGuard({
    // Armed until the save settles, even once the page reads clean: a page change asked for
    // meanwhile is held for the prompt, not carried out under the write.
    dirty: dirty || saving,
    sentinel,
    onAsk: (reason) => {
      asked.current = reason;
      setLeaving(reason);
    },
    isLeaving: () => pendingLeave.current,
    strictEntry: true,
  });

  useEffect(
    () => () => {
      attempt.current += 1;
      cancelNavigation();
    },
    [],
  );

  /** The guard's entry goes first; then the page change that was asked for happens. */
  const leave = () => {
    const reason = asked.current;
    pendingLeave.current = true;
    allowBack();
    dropSentinel(() => (reason === "back" ? window.history.back() : continueNavigation()));
  };

  const keepEditing = useCallback(() => {
    attempt.current += 1;
    setSaving(false);
    setLeaving(false);
    cancelNavigation();
  }, []);

  const saveAndLeave = async () => {
    const mine = ++attempt.current;
    setSaving(true);
    const clean = await save();
    if (mine !== attempt.current) return;
    if (clean) leave();
    else cancelNavigation();
    setSaving(false);
    setLeaving(false);
  };

  useFocusTrap({ panelRef: promptRef, onEscape: keepEditing, capture: false, enabled: leaving !== false });

  if (leaving === false) return null;
  return (
    <LeavePrompt
      promptRef={promptRef}
      saveState={saving ? "saving" : "idle"}
      subject={subject}
      onKeepEditing={keepEditing}
      onDiscard={() => {
        setLeaving(false);
        discard();
        leave();
      }}
      onSave={() => {
        if (!saving) void saveAndLeave();
      }}
    />
  );
}
