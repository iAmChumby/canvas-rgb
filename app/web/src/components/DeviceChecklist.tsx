"use client";

import { useCallback, useEffect, useState, type ReactNode } from "react";
import { ArrowClockwise, Check, Question, Warning } from "@phosphor-icons/react";
import { Button, ButtonLink } from "@/components/Button";
import { ErrorState } from "@/components/ErrorState";
import { Panel } from "@/components/Panel";
import { UnknownDevicesPanel } from "@/components/UnknownDevicesPanel";
import { openExternal } from "@/lib/host";
import { getSnap, refreshAll, rescanForDevices, useSnap } from "@/lib/store";
import { signalRgbNames, signalRgbStep } from "@/lib/setup";
import { SUPPORTED_DEVICES } from "@/lib/supportedDevices";
import type { DeviceInfo } from "@/proto/DeviceInfo";
import type { FansStatus } from "@/proto/FansStatus";
import type { Status } from "@/proto/Status";

const DEVICE_SUPPORT =
  "https://github.com/iAmChumby/canvas-rgb/blob/main/.github/ISSUE_TEMPLATE/device_support.yml";
/** OpenRGB's own list of the hardware it has support for. */
const OPENRGB_DEVICES = "https://openrgb.org/devices.html";

type Verdict = "OK" | "Problem" | "Unknown";

interface Row {
  label: string;
  verdict: Verdict;
  words: ReactNode;
  next: string;
  /** The note's own "Ignore if" line, when there is one. */
  ignoreIf?: string;
  detail?: ReactNode;
}

function verdictIcon(verdict: Verdict) {
  if (verdict === "OK") return <Check size={15} weight="bold" aria-hidden="true" />;
  if (verdict === "Problem") return <Warning size={15} weight="fill" aria-hidden="true" />;
  return <Question size={15} aria-hidden="true" />;
}

/**
 * "Why isn't my device here?" (#580): a fixed checklist, read once on open and again only when
 * the person presses Try again. It never follows the status poll, so a row cannot change under a
 * reading finger. Every row says its verdict in words and gives exactly one next step.
 */
interface Snapshot {
  status: Status | null;
  devices: DeviceInfo[] | null;
  fans: FansStatus | null;
}

/** One read of the state, taken on open and on Try again, never on the status poll. */
function snapshot(): Snapshot {
  const snap = getSnap();
  return { status: snap.status, devices: snap.devices, fans: snap.fans };
}

export function DeviceChecklist() {
  // "Open" is the first status answer, which reaches the fake daemon a moment after mount. The
  // store subscription only waits for that answer; once it lands the row is frozen until Try
  // again, so a later 1 s poll cannot move a verdict under a reading finger.
  const liveStatus = useSnap((s) => s.status);
  const liveDevices = useSnap((s) => s.devices);
  const liveFans = useSnap((s) => s.fans);
  const [seen, setSeen] = useState<Snapshot | null>(() => {
    const first = snapshot();
    return first.status && first.devices ? first : null;
  });
  useEffect(() => {
    // The daemon answers a moment after mount. This is the delayed *open* of the checklist, not a
    // poll: the functional guard means it can happen once, and Try again is the only later read.
    // eslint-disable-next-line react-hooks/set-state-in-effect
    setSeen((current) =>
      current ?? (liveStatus && liveDevices ? { status: liveStatus, devices: liveDevices, fans: liveFans } : null),
    );
  }, [liveStatus, liveDevices, liveFans]);
  const { status, devices, fans } = seen ?? {
    status: liveStatus,
    devices: liveDevices,
    fans: liveFans,
  };
  const [checking, setChecking] = useState(false);
  const [checkedAt, setCheckedAt] = useState<number | null>(null);
  /** What the last rescan found; null when the last read was not a rescan. */
  const [rescanFound, setRescanFound] = useState<number | null>(null);

  // A press re-reads from the background service first: the cached snapshot alone can be a
  // few seconds old, so the rows would repaint unchanged and the press would look dead.
  const run = useCallback(async () => {
    setChecking(true);
    try {
      await refreshAll();
    } finally {
      setSeen(snapshot());
      setCheckedAt(Date.now());
      setRescanFound(null);
      setChecking(false);
    }
  }, []);

  // OpenRGB looks for hardware when it starts and when it is asked to; a plain re-read does not ask.
  const [rescanning, setRescanning] = useState(false);
  const [rescanError, setRescanError] = useState<string | null>(null);
  const rescan = useCallback(async () => {
    setRescanning(true);
    setRescanError(null);
    try {
      const outcome = await rescanForDevices();
      if (outcome !== undefined) setRescanError(outcome);
      if (outcome === null) {
        const after = snapshot();
        setSeen(after);
        setCheckedAt(Date.now());
        setRescanFound(connectedCount(after.devices));
      }
    } finally {
      setRescanning(false);
    }
  }, []);

  const [linkFailed, setLinkFailed] = useState(false);
  const openAway = (href: string) => {
    setLinkFailed(false);
    void openExternal(href).catch(() => setLinkFailed(true));
  };

  // A link from another page ("Why isn't my device here?" on Devices) lands on this panel by its hash.
  // The page is drawn by the time this runs, so the scroll is done here rather than by the
  // browser, which would have looked for the element before it existed.
  useEffect(() => {
    if (window.location.hash !== "#checklist") return;
    document.getElementById("checklist")?.scrollIntoView({ block: "start" });
  }, []);

  const rows: Row[] = [];
  const openrgb = status?.openrgb ?? null;
  const openRgbFault = status?.faults?.find((f) => f.kind === "open_rgb_down") ?? null;
  rows.push(
    openrgb === "connected"
      ? { label: "OpenRGB link", verdict: "OK", words: "OpenRGB is connected.", next: "Nothing needed here." }
      : openrgb === "down"
        ? {
            label: "OpenRGB link",
            verdict: "Problem",
            words: openRgbFault?.cause ?? "OpenRGB is not reachable, so its lights are missing.",
            next: openRgbFault?.fix ?? "Start OpenRGB, then try again.",
            ignoreIf: openRgbFault?.ignore_if ?? undefined,
          }
        : {
            label: "OpenRGB link",
            verdict: "Unknown",
            words: "The link has not said whether OpenRGB is up.",
            next: "Wait for the status to arrive, then try again.",
          },
  );

  const signal = status?.conflicts?.find((c) => c.kind === "signal_rgb");
  rows.push(
    status === null
      ? {
          label: "SignalRGB",
          verdict: "Unknown",
          words: "The status has not arrived, so SignalRGB has not been checked.",
          next: "Try again once the status arrives.",
        }
      : signal
        ? {
            label: "SignalRGB",
            verdict: "Problem",
            words: (
              <>
                SignalRGB is running as <span className="fig">{signalRgbNames(signal.process, signal.service)}</span>, and will fight canvas-rgb for devices.
              </>
            ),
            next: `${signalRgbStep(signal.process, signal.service)} Then try again.`,
          }
        : {
            label: "SignalRGB",
            verdict: "OK",
            words: "SignalRgb.exe and SignalRgb.Service were not seen.",
            next: "Nothing needed here.",
          },
  );

  const chipProblem = status?.faults?.find((f) => f.kind === "fan_chip") ?? null;
  rows.push(
    chipProblem
      ? {
          // The daemon only sends this fault after an observed bad chip, so it outranks a stale
          // or missing fans cache.
          label: "Fan chip and PawnIO",
          verdict: "Problem",
          words: chipProblem.cause ?? chipProblem.affected,
          next: chipProblem.fix,
          ignoreIf: chipProblem.ignore_if ?? undefined,
        }
      : !fans?.chip_checked
        ? {
            label: "Fan chip and PawnIO",
            verdict: "Unknown",
            words: "The service has not said whether it checked the chip.",
            next: "Try again once the service answers.",
          }
        : {
            label: "Fan chip and PawnIO",
            verdict: "OK",
            words: "The fan chip answered through PawnIO.",
            next: "Nothing needed here.",
          },
  );

  rows.push({
    label: "Devices canvas-rgb drives itself",
    verdict: connectedCount(devices) > 0 ? "OK" : "Unknown",
    words: "These adapters are built in; a connected one is marked below.",
    next: "Compare the names with the device you expected.",
    detail: (
      <ul className="help-check-devices">
        {SUPPORTED_DEVICES.map((device) => {
          const connected = Array.isArray(devices) && devices.some((d) =>
            d.id.toLowerCase().includes(`${device.vid.toLowerCase()}:${device.pid.toLowerCase()}`),
          );
          return (
            <li key={`${device.name}:${device.vid}:${device.pid}`} data-connected={connected ? "true" : "false"}>
              <span>{device.name}</span>
              <span className="fig">
                {device.vid}:{device.pid}
              </span>
              <span className="help-check-connected">{connected ? "connected" : "not connected"}</span>
            </li>
          );
        })}
      </ul>
    ),
  });

  rows.push({
    label: "Everything else comes through OpenRGB",
    verdict: "Unknown",
    words:
      "canvas-rgb lists what OpenRGB finds, and OpenRGB finds only hardware it has support for. RAM, motherboard and graphics card lights can also need the PawnIO driver.",
    next: "Connect the device, then rescan. Still missing: look for its model on OpenRGB's list, then send the support template with the system report from Help and About.",
    detail: (
      <>
        <div className="help-check-keys">
          <Button size="sm" icon={<ArrowClockwise size={14} />} busy={rescanning} onClick={() => void rescan()}>
            Rescan devices
          </Button>
          <ButtonLink href={OPENRGB_DEVICES} external size="sm" variant="ghost" onClick={() => openAway(OPENRGB_DEVICES)}>
            OpenRGB&apos;s device list
          </ButtonLink>
          <ButtonLink href={DEVICE_SUPPORT} external size="sm" variant="ghost" onClick={() => openAway(DEVICE_SUPPORT)}>
            Device support template
          </ButtonLink>
        </div>
        {rescanError !== null && (
          <ErrorState compact error={rescanError} context="Rescan failed:" next="Press Rescan devices again." />
        )}
        {linkFailed && <ErrorState compact message="The link did not open." next="Press it again." />}
      </>
    ),
  });

  return (
    <Panel id="checklist" title="Why isn't my device here?" className="help-checklist">
      <UnknownDevicesPanel embedded />
      <ol className="help-check">
        {rows.map((row) => (
          <li key={row.label} data-verdict={row.verdict}>
            <span className="help-check-icon" aria-hidden="true">
              {verdictIcon(row.verdict)}
            </span>
            <div className="help-check-body">
              <div className="help-check-head">
                <h3>{row.label}</h3>
                <span className="help-check-verdict">{row.verdict}</span>
              </div>
              <p>{row.words}</p>
              <p className="mute">
                <span className="help-check-label">Fix:</span> {row.next}
              </p>
              {row.ignoreIf && (
                <p className="mute">
                  <span className="help-check-label">Ignore if:</span> {row.ignoreIf}
                </p>
              )}
              {row.detail}
            </div>
          </li>
        ))}
      </ol>
      <div className="help-check-actions">
        <Button size="sm" icon={<ArrowClockwise size={14} />} busy={checking} onClick={() => void run()}>
          Try again
        </Button>
        <span className="mute" aria-live="polite">
          {checkedAt === null ? "" : checkedWords(checkedAt, rescanFound)}
        </span>
      </div>
    </Panel>
  );
}

/** The seconds are there so that a second press in the same minute visibly did something. */
function checkedWords(at: number, rescanFound: number | null): string {
  const time = new Date(at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
  return rescanFound === null ? `Checked at ${time}` : `${rescanFound} connected at ${time}`;
}

function connectedCount(devices: DeviceInfo[] | null): number {
  return Array.isArray(devices) ? devices.filter((d) => d.connected).length : 0;
}
