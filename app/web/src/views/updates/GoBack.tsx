"use client";

// Going back to the version before the last update (#1109): a quiet key beside the card's other
// keys, the question it asks, and the progress it shows.

import { useRef, useState } from "react";
import { Button, Swap } from "@/components/Button";
import { ErrorState } from "@/components/ErrorState";
import { Mnemonic } from "@/components/Mnemonic";
import { useFocusTrap } from "@/components/useFocusTrap";
import { useAccessKeys } from "@/lib/useAccessKeys";
import { useAltHeld } from "@/lib/useAltHeld";
import type { Failure } from "@/lib/errors";
import { canUpdate, updateCancel, updateRollback } from "@/lib/host";
import { sendUpdate } from "@/lib/updateActions";
import { GO_BACK_LABELS, goBackStep, isGoingBack, isWorking, slotFill } from "@/lib/updateWords";
import type { RollbackSettings } from "@/proto/RollbackSettings";
import type { UpdateState } from "@/proto/UpdateState";

/** The key that asks. It is not drawn with nothing to go back to, or while going back. */
export function GoBack({ u }: { u: UpdateState }) {
  const [asking, setAsking] = useState(false);
  const [err, setErr] = useState<Failure | null>(null);
  const previous = u.previous;
  if (isGoingBack(u)) return null;
  const choose = (settings: RollbackSettings) => {
    setAsking(false);
    setErr(null);
    void sendUpdate(() => updateRollback(settings)).then(setErr);
  };
  return (
    <>
      {previous && (
        <Button size="sm" variant="ghost" disabled={isWorking(u) || !canUpdate()} onClick={() => setAsking(true)}>
          Go back to {previous.version}
        </Button>
      )}
      {asking && previous && (
        <GoBackPrompt
          from={u.current_version}
          to={previous.version}
          hasSettings={previous.has_settings}
          onChoose={choose}
          onCancel={() => setAsking(false)}
        />
      )}
      {u.go_back_error && (
        <ErrorState
          compact
          className="upd-back-line"
          message={`canvas-rgb could not go back. ${u.go_back_error}`}
          next="Try again, or save diagnostics from Help if it keeps happening."
        />
      )}
      {err && <ErrorState compact className="upd-back-line" error={err} />}
    </>
  );
}

/** The download, the check and the start: the same key, slot and Cancel as Update now. */
export function GoingBack({ u }: { u: UpdateState }) {
  const [err, setErr] = useState<Failure | null>(null);
  if (u.phase.kind !== "going_back") return null;
  const step = goBackStep(u);
  const fill = slotFill(u);
  return (
    <>
      <div className="upd-key upd-back-key">
        <div className="row-wrap">
          <Button busy>
            <Swap labels={GO_BACK_LABELS} at={step} />
          </Button>
          {u.phase.step.kind === "downloading" && (
            <Button variant="ghost" size="sm" onClick={() => void sendUpdate(updateCancel).then(setErr)}>
              Cancel download
            </Button>
          )}
        </div>
        <div
          className="upd-slot"
          role="progressbar"
          aria-label="Going back progress"
          aria-valuemin={0}
          aria-valuemax={100}
          aria-valuenow={fill === null ? undefined : Math.round(fill * 100)}
        >
          <div
            className="upd-slot-fill"
            data-unknown={fill === null ? "true" : undefined}
            style={{ "--p": fill ?? 1 } as React.CSSProperties}
          />
        </div>
      </div>
      {err && <ErrorState compact error={err} />}
    </>
  );
}

/** The question. The keyboard opens on Cancel, so Enter never starts anything by accident. */
function GoBackPrompt({
  from,
  to,
  hasSettings,
  onChoose,
  onCancel,
}: {
  from: string;
  to: string;
  hasSettings: boolean;
  onChoose: (settings: RollbackSettings) => void;
  onCancel: () => void;
}) {
  const panelRef = useRef<HTMLDivElement | null>(null);
  const cancelRef = useRef<HTMLButtonElement | null>(null);
  const alt = useAltHeld();
  useFocusTrap({ panelRef, onEscape: onCancel, initialFocus: () => cancelRef.current });
  useAccessKeys(panelRef);
  const key = (label: string, letter: string) => (alt ? <Mnemonic text={label} letter={letter} /> : label);
  return (
    <div className="rd-scrim" role="presentation">
      <div
        className="rd-picker upd-back"
        role="alertdialog"
        aria-modal="true"
        aria-label={`Go back to canvas-rgb ${to}?`}
        ref={panelRef}
      >
        <div className="rd-picker-head">
          <div>
            <h2>Go back to canvas-rgb {to}?</h2>
            <p>
              You have {from} now.{" "}
              {hasSettings
                ? "Which settings should it use? Both copies are kept."
                : "There is no settings copy from before the update, so your settings stay as they are."}
            </p>
            <p>Windows asks for permission. This needs an internet connection.</p>
          </div>
        </div>
        <div className="rd-picker-foot">
          {hasSettings ? (
            <>
              <Button size="sm" data-access-key="b" aria-keyshortcuts="Alt+B" onClick={() => onChoose("before")}>
                {key("Settings from before the update", "b")}
              </Button>
              <Button size="sm" data-access-key="m" aria-keyshortcuts="Alt+M" onClick={() => onChoose("keep")}>
                {key("My settings now", "m")}
              </Button>
            </>
          ) : (
            <Button size="sm" data-access-key="g" aria-keyshortcuts="Alt+G" onClick={() => onChoose("keep")}>
              {key("Go back", "g")}
            </Button>
          )}
          <Button size="sm" variant="ghost" ref={cancelRef} data-access-key="c" aria-keyshortcuts="Alt+C" onClick={onCancel}>
            {key("Cancel", "c")}
          </Button>
        </div>
      </div>
    </div>
  );
}
