"use client";

import { useEffect, useRef, useState } from "react";
import { ArrowRight, ArrowsClockwise, Check, Circle } from "@phosphor-icons/react";
import { AnimatedNumber } from "@/components/AnimatedNumber";
import { useMotionOff } from "@/components/Motion";
import { InlineSkeleton } from "@/components/Skeleton";
import { Greeting } from "@/views/editor/Greeting";
import { Fold, StepFrame } from "@/views/editor/OnboardStep";
import { HELLO_EFFECT } from "@/views/editor/onboardEffects";
import { getSnap, rescanForDevices, refreshStatus, useSnap } from "@/lib/store";
import { signalRgbStep } from "@/lib/setup";
import s from "@/views/editor/onboarding.module.css";
import { ErrorState } from "@/components/ErrorState";
import type { Failure } from "@/lib/errors";

/**
 * The first screen. It is several screens in one, chosen by what is true right now:
 *
 *  - SignalRGB is running: the gate. It looks again every 5 s and goes by itself.
 *  - OpenRGB is still starting, or the list of devices has not answered: "Waking up your
 *    lights" / "Finding your lights". The count is a dash, never a zero.
 *  - No lights (once the list has answered), or "Nothing lit up?", or a list that failed to
 *    read: the ladder of things to try.
 *  - Otherwise the greeting, with the count, the one button and the quiet ones.
 */
export function HelloStep({
  onStart,
  onLater,
  play,
}: {
  onStart: () => void;
  onLater: () => void;
  play: (id: string) => Promise<void>;
}) {
  const status = useSnap((st) => st.status);
  const devices = useSnap((st) => st.devices);
  const devicesError = useSnap((st) => st.devicesError);
  const [ladder, setLadder] = useState(false);

  const conflict = status?.conflicts.find((c) => c.kind === "signal_rgb") ?? null;
  const waking = status?.openrgb === "connecting";
  // The list of devices is a second request: a null list is "not answered yet", never zero.
  // The ladder is entered only from a finished read (zero connected) or from its own failure.
  const listUnknown = devices === null && devicesError === null;
  const found = (devices ?? []).filter((d) => d.connected).length;
  const listFailed = devicesError !== null && found === 0;
  const mode: "gate" | "waking" | "ladder" | "happy" = conflict
    ? "gate"
    : waking || listUnknown
      ? "waking"
      : found === 0 || ladder
        ? "ladder"
        : "happy";

  // The real lights do one slow wave together, mirrored on the drawing by the live preview.
  const waved = useRef(false);
  useEffect(() => {
    if (mode !== "happy" || waved.current) return;
    waved.current = true;
    void play(HELLO_EFFECT);
  }, [mode, play]);

  if (mode === "gate") {
    return (
      <Gate
        onLater={onLater}
        onStart={onStart}
        process={conflict?.process ?? false}
        service={conflict?.service ?? false}
      />
    );
  }
  if (mode === "waking") return <Waking onLater={onLater} reading={!waking} />;
  if (mode === "ladder") {
    return (
      <Ladder
        volunteer={found > 0}
        listFailed={listFailed}
        onBack={found > 0 ? () => setLadder(false) : null}
        onStart={onStart}
        onLater={onLater}
      />
    );
  }
  return (
    <StepFrame
      center
      title={<Greeting />}
      primary={{ label: "Continue to setup", icon: <ArrowRight size={16} weight="bold" />, onClick: onStart }}
      secondary={{ label: "Set up later", onClick: onLater }}
      tertiary={{ label: "Nothing lit up?", onClick: () => setLadder(true) }}
    >
      <Count value={found} />
    </StepFrame>
  );
}

/** "11 devices found", in mono. A dash while the count is not known. */
function Count({ value }: { value: number | null }) {
  return (
    <p className={s.count} aria-live="polite" aria-busy={value === null || undefined}>
      <span className={s.countNumber} data-known={value !== null}>
        {value === null ? <InlineSkeleton width="2ch" /> : <AnimatedNumber value={value} />}
      </span>
      <span className={s.countWord}>{value === 1 ? "device found" : "devices found"}</span>
    </p>
  );
}

/** A pulse of LED dots: something is going on and nothing is wrong. */
function Waiting() {
  const off = useMotionOff();
  return (
    <span className={s.waiting} data-still={off} aria-hidden="true">
      <i />
      <i />
      <i />
      <i />
      <i />
    </span>
  );
}

function Gate({
  onLater,
  onStart,
  process,
  service,
}: {
  onLater: () => void;
  onStart: () => void;
  /** SignalRGB's app is running: it has a tray icon. */
  process: boolean;
  /** SignalRGB's Windows service is running: it has no tray icon. */
  service: boolean;
}) {
  // The daemon is asked again every 5 s; the screen goes by itself when SignalRGB is gone.
  useEffect(() => {
    const t = setInterval(() => void refreshStatus(), 5000);
    return () => clearInterval(t);
  }, []);
  const [checking, setChecking] = useState(false);
  const [checked, setChecked] = useState(false);
  const [checkError, setCheckError] = useState<string | null>(null);
  const check = async () => {
    setChecking(true);
    setCheckError(null);
    setChecked(false);
    try {
      await refreshStatus();
      const snap = getSnap();
      if (snap.statusError !== null) {
        setCheckError(snap.statusError);
        return;
      }
      if (snap.status?.conflicts.some((c) => c.kind === "signal_rgb")) {
        setChecked(true);
      }
    } finally {
      setChecking(false);
    }
  };
  // One message per cause the service can tell apart: the process has a tray icon, the
  // service does not, so a service-only conflict is told where it can actually be stopped.
  const lead = signalRgbStep(process, service);
  return (
    <StepFrame
      kicker="SignalRGB"
      title="SignalRGB has your lights."
      lead={lead}
      primary={{ label: "Check again", icon: <ArrowsClockwise size={16} />, busy: checking, onClick: () => void check() }}
      secondary={{ label: "Set up later", onClick: onLater }}
      tertiary={{ label: "Continue with setup", onClick: onStart }}
    >
      <p className={s.watching}>
        <Waiting />
        Watching for it to quit
      </p>
      {checkError ? (
        <ErrorState
          compact
          context="Could not check whether SignalRGB is still running:"
          error={checkError}
          next="Press Check again."
        />
      ) : (
        <p className={`${s.hint} ${s.outcome}`} aria-live="polite">
          {checked ? "SignalRGB is still running." : ""}
        </p>
      )}
    </StepFrame>
  );
}

function Waking({ onLater, reading }: { onLater: () => void; reading: boolean }) {
  return (
    <StepFrame
      center
      title={reading ? "Finding your lights" : "Waking up your lights"}
      lead="This takes a moment."
      primary={{ label: "Continue", icon: <ArrowRight size={16} weight="bold" />, disabled: true }}
      secondary={{ label: "Set up later", onClick: onLater }}
    >
      <Waiting />
      <Count value={null} />
    </StepFrame>
  );
}

/** One rung of the ladder: a mark that is filled when it is settled, and the words. */
function Rung({ done, children, tag }: { done?: boolean; children: string; tag?: string }) {
  return (
    <li className={s.rung} data-done={done ? "true" : "false"}>
      <span className={s.rungMark} aria-hidden="true">
        {done ? <Check size={12} weight="bold" /> : <Circle size={8} weight="fill" />}
      </span>
      <span className={s.rungText}>{children}</span>
      {tag && <span className={s.rungTag}>{tag}</span>}
    </li>
  );
}

function Ladder({
  volunteer,
  listFailed,
  onBack,
  onStart,
  onLater,
}: {
  /** The owner opened it with "Nothing lit up?", so lights were found. */
  volunteer: boolean;
  /** The list of devices could not be read: the words are about the list, not the hardware. */
  listFailed: boolean;
  onBack: (() => void) | null;
  onStart: () => void;
  onLater: () => void;
}) {
  const status = useSnap((st) => st.status);
  const [busy, setBusy] = useState(false);
  const [asked, setAsked] = useState(false);
  const [failure, setFailure] = useState<Failure | null>(null);
  const noOtherApps = (status?.conflicts.length ?? 0) === 0;

  const rescan = async () => {
    setBusy(true);
    setFailure(null);
    try {
      // The store keeps the list and its total in step; this request's own failure (the daemon says
      // 503 when OpenRGB did not answer) is shown below, not swallowed.
      const outcome = await rescanForDevices();
      // A newer rescan took over: its outcome is the one to show, not an old error.
      if (outcome !== undefined) setFailure(outcome);
      await refreshStatus();
    } finally {
      setAsked(true);
      setBusy(false);
    }
  };

  return (
    <StepFrame
      title={
        volunteer
          ? "Nothing lit up?"
          : listFailed
            ? "canvas-rgb could not read the list of lights."
            : "No lights found."
      }
      lead={listFailed ? "Your lights may still be working. Try these, top to bottom." : "Try these, top to bottom."}
      onBack={onBack}
      primary={{
        label: "Rescan",
        icon: <ArrowsClockwise size={16} />,
        busy,
        onClick: () => void rescan(),
      }}
      secondary={onBack ? { label: "Continue with setup", onClick: onStart } : { label: "Set up later", onClick: onLater }}
      tertiary={onBack ? null : { label: "Continue with setup", onClick: onStart }}
    >
      <ol className={s.ladder}>
        <Rung done={noOtherApps} tag={noOtherApps ? "SignalRGB not seen" : undefined}>
          Quit other RGB apps.
        </Rung>
        <Rung>Replug it, or try another port.</Rung>
        <Rung>Turn off Fast Startup.</Rung>
      </ol>
      {failure && !busy && (
        <ErrorState
          compact
          context="Rescan failed:"
          error={failure}
          next="The background service did not answer. Quit canvas-rgb from its tray icon, open it again, then press Rescan."
        />
      )}
      {asked && !busy && !volunteer && !failure && <p className={s.hint}>Still no lights.</p>}
      <Fold label="Other RGB apps, USB ports, Windows">
        <p className={s.hint}>Close iCUE, Armoury Crate and Razer Synapse.</p>
        <p className={s.hint}>Plug USB lights straight into the PC.</p>
        <p className={s.hint}>Restart Windows, not just shut down.</p>
      </Fold>
    </StepFrame>
  );
}
