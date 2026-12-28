"use client";

import { useRef, useState } from "react";
import { ArrowsClockwise, Check, EyeSlash } from "@phosphor-icons/react";
import { AnimatedNumber } from "@/components/AnimatedNumber";
import { Button } from "@/components/Button";
import { Mnemonic } from "@/components/Mnemonic";
import { useAccessKeys } from "@/lib/useAccessKeys";
import { useAltHeld } from "@/lib/useAltHeld";
import { ErrorState } from "@/components/ErrorState";
import { Figure } from "@/components/Readout";
import { FoundHardware } from "@/components/FoundHardware";
import { UnknownDevicesPanel } from "@/components/UnknownDevicesPanel";
import { api } from "@/lib/endpoints";
import { useInlinePlace } from "@/lib/useInlinePlace";
import { caught, type Failure } from "@/lib/errors";
import { doneCount, setupFinished, setupRows, type SetupRow } from "@/lib/setup";
import { getSnap, patchSnap, refreshStatus, useSnap } from "@/lib/store";
import { closeSetup, putOffAllSetup, welcomeBack } from "@/views/editor/flow";
import s from "@/views/setup/setup.module.css";

/** The rows as the latest answers have them. */
export function useSetupRows(): SetupRow[] {
  const status = useSnap((st) => st.status);
  const fans = useSnap((st) => st.fans);
  const fansError = useSnap((st) => st.fansError);
  const effects = useSnap((st) => st.effects);
  return setupRows({ status, fans, fansError, effects });
}

/** One lamp. The row's words say its state; the lamp agrees. */
export function Led({ state }: { state: SetupRow["state"] }) {
  return <span className={s.led} data-state={state} aria-hidden="true" />;
}

const STATE_WORDS: Record<SetupRow["state"], string> = {
  done: "Done",
  todo: "Not yet",
  unknown: "Cannot check",
  absent: "Not on this PC",
};

/** "2/4", counting. A dash until the daemon has answered. */
export function SetupCount({ rows }: { rows: SetupRow[] }) {
  const known = useSnap((st) => st.status !== null);
  return (
    <Figure>
      {known ? <AnimatedNumber value={doneCount(rows)} /> : "—"}/{rows.length}
    </Figure>
  );
}

function Row({
  row,
  onTroubleshoot,
  signalConflict = false,
}: {
  row: SetupRow;
  onTroubleshoot?: () => void;
  /** SignalRGB holds the lights: the row's key re-reads the status, as the onboarding card's does. */
  signalConflict?: boolean;
}) {
  const [checking, setChecking] = useState(false);
  // A re-read that did not reach the service says so in the row, so it never looks like a
  // re-read that found SignalRGB still running.
  const [checkMissed, setCheckMissed] = useState(false);
  const check = async () => {
    setChecking(true);
    try {
      await refreshStatus();
      setCheckMissed(getSnap().statusError !== null);
    } finally {
      setChecking(false);
    }
  };
  const showMissed = checkMissed && row.id === "lights" && row.state === "todo" && signalConflict;
  return (
    <li className={s.row} data-row={row.id} data-state={row.state}>
      <Led state={row.state} />
      <span className={s.name}>
        {row.name}
        <span className="sr-only">: {STATE_WORDS[row.state]}</span>
      </span>
      {row.id === "lights" && row.state === "todo" && signalConflict ? (
        <Button
          size="sm"
          variant="ghost"
          className={s.rowKey}
          icon={<ArrowsClockwise size={14} />}
          busy={checking}
          onClick={() => void check()}
        >
          Check again
        </Button>
      ) : (
        row.id === "lights" &&
        row.state === "todo" &&
        onTroubleshoot && (
          <Button size="sm" variant="ghost" className={s.rowKey} onClick={onTroubleshoot}>
            Fix
          </Button>
        )
      )}
      <span className={s.why} aria-live="polite">
        {showMissed ? "The check did not reach canvas-rgb. Press Check again." : row.why}
      </span>
      <span className={s.value}>{row.value}</span>
    </li>
  );
}

/**
 * The checklist: a heading, the count, four rows that never move or change height, and the ways
 * out. "Not now" shuts it, and the header takeover, for this launch. "Finish setup" ends the
 * onboarding for good; Help and About opens the checklist again, and the line under the keys says
 * both. The second key is never out of reach.
 */
export function SetupChecklist({
  onTroubleshoot,
  onLeave,
}: {
  /** Opens the hello's ladder of things to try, for a PC with no lights. */
  onTroubleshoot?: () => void;
  /** Called after either way out. */
  onLeave?: () => void;
}) {
  const status = useSnap((st) => st.status);
  const rows = useSetupRows();
  const signalConflict = (status?.conflicts?.length ?? 0) > 0;
  const [busy, setBusy] = useState(false);
  const [finishError, setFinishError] = useState<Failure | null>(null);
  const finishPlace = useInlinePlace();
  // The checklist's two ways out under Alt (#796, AK-25): N is Not now, F is Finish setup,
  // underlined only while Alt is held. The checklist is the surface SetupLayout shows, beside
  // the page or in its phone sheet, so its keys answer in either place.
  const root = useRef<HTMLDivElement>(null);
  const alt = useAltHeld();
  useAccessKeys(root);
  const finished = setupFinished(rows);
  const title = finished ? "Set up." : welcomeBack(status, rows) ? "Welcome back" : "Setup checklist";

  const complete = async () => {
    setBusy(true);
    setFinishError(null);
    try {
      await api.completeOnboarding();
      // The save landed: the checklist stays closed even if the status re-read fails or waits
      // (#926). The local status agrees until the next answer replaces it.
      const current = getSnap().status;
      if (current) patchSnap({ status: { ...current, onboarding_complete: true } });
      closeSetup();
      onLeave?.();
      void refreshStatus();
    } catch (e) {
      finishPlace("Setup was not finished:", e, () => setFinishError(caught(e)));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className={s.body} ref={root}>
      <div className={s.head}>
        <h2 className={s.title}>{title}</h2>
        <span className={s.count} data-testid="setup-count">
          <SetupCount rows={rows} />
        </span>
      </div>
      <div id="setup-unknown-devices" tabIndex={-1}>
        <UnknownDevicesPanel embedded compact />
      </div>
      <ol className={s.rows}>
        {rows.map((row) => (
          <Row key={row.id} row={row} onTroubleshoot={onTroubleshoot} signalConflict={signalConflict} />
        ))}
      </ol>
      {finished && (
        <FoundHardware
          embedded
          compact
          onRequestDevice={() => {
            const target = document.getElementById("setup-unknown-devices");
            if (target && target.childElementCount > 0) {
              target.scrollIntoView({ block: "nearest" });
              target.focus();
            } else {
              window.location.assign("/help/#checklist");
            }
          }}
        />
      )}
      {/* The key row wraps rather than clips in the narrow column, and the last key stays on the
          right. Each key names its lifetime; the line under them says where the way back is. */}
      <div className={s.keys}>
        <Button
          size="sm"
          variant="ghost"
          data-access-key="n"
          aria-keyshortcuts="Alt+N"
          onClick={() => {
            putOffAllSetup();
            onLeave?.();
          }}
        >
          {alt ? <Mnemonic text="Not now (returns next launch)" letter="n" /> : "Not now (returns next launch)"}
        </Button>
        <Button
          size="sm"
          variant={finished ? "primary" : "default"}
          busy={busy}
          icon={finished ? <Check size={14} weight="bold" /> : <EyeSlash size={14} />}
          data-access-key="f"
          aria-keyshortcuts="Alt+F"
          onClick={() => void complete()}
        >
          {alt ? <Mnemonic text="Finish setup" letter="f" /> : "Finish setup"}
        </Button>
      </div>
      {finishError && (
        <ErrorState compact error={finishError} context="Setup was not finished:" next="Press Finish setup again." />
      )}
      <p className={s.keysNote}>Finish setup ends the checklist; Help and About opens it again.</p>
    </div>
  );
}
