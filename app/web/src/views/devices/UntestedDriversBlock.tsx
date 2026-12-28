"use client";

import { useState } from "react";
import { Keyboard } from "@phosphor-icons/react";
import { Button } from "@/components/Button";
import { ErrorState } from "@/components/ErrorState";
import { StateDot } from "@/components/Panel";
import { api } from "@/lib/endpoints";
import { caught, type Failure } from "@/lib/errors";
import type { DeviceInfo } from "@/proto/DeviceInfo";
import type { UntestedDriverInfo } from "@/proto/UntestedDriverInfo";
import s from "@/views/devices/devices.module.css";

function hex4(n: number): string {
  return n.toString(16).toUpperCase().padStart(4, "0");
}

/** True when `driver` corresponds to the device row `device`. */
export function driverMatchesDevice(driver: UntestedDriverInfo, device: DeviceInfo): boolean {
  const id = device.id;
  if (id === `untested:${driver.id}` || id.startsWith(`untested:${driver.id}:`)) return true;
  const pat = `VID_${hex4(driver.vid)}&PID_${hex4(driver.pid)}`;
  return (
    id.toUpperCase().includes(pat) ||
    device.location.toUpperCase().includes(pat)
  );
}

/**
 * Compact block shown inside a device row (or as its own row when OpenRGB does not list the
 * device) for an untested driver (#1168). Renders nothing when no driver matches.
 */
export function UntestedDriverBlock({
  driver,
  embedded = false,
  onChanged,
}: {
  driver: UntestedDriverInfo;
  /** True when nested inside an existing device card on Devices. */
  embedded?: boolean;
  onChanged: (next: UntestedDriverInfo) => void;
}) {
  const [busy, setBusy] = useState(false);
  const [toggleError, setToggleError] = useState<Failure | null>(null);

  const switchTo = async (on: boolean) => {
    setBusy(true);
    setToggleError(null);
    try {
      const updated = await api.setDriver(driver.id, on);
      onChanged(updated);
    } catch (e) {
      setToggleError(caught(e));
    } finally {
      setBusy(false);
    }
  };

  const blocked = !driver.on && driver.blocked_reason !== null && driver.blocked_reason !== undefined;
  const changed = !driver.on && driver.changed_from_release !== null && driver.changed_from_release !== undefined;

  const stateDot = driver.on ? (
    <StateDot tone="ok">On</StateDot>
  ) : driver.waiting ? (
    <StateDot tone="work">Waiting</StateDot>
  ) : blocked ? (
    <StateDot tone="warn">Blocked</StateDot>
  ) : changed ? (
    <StateDot tone="warn">Off</StateDot>
  ) : (
    <StateDot tone="mute">Off</StateDot>
  );

  const copy = driver.on
    ? "On. Only changes forgotten when you unplug it are allowed. Close the maker's app while using this."
    : changed
      ? `The firmware updated (was 0x${hex4(driver.changed_from_release ?? 0)}, now 0x${hex4(driver.release)}), so this turned off. Close the maker's app first to turn it back on.`
      : "Nobody has tested this yet. It only sends changes forgotten when you unplug it. It could still misbehave. Close the maker's app first.";

  return (
    <div
      className={embedded ? s.untestedEmbedded : s.untestedStandalone}
      data-testid="untested-driver-block"
      data-driver-id={driver.id}
    >
      <div className={s.untestedHead}>
        <span className={s.untestedTitle}>
          <Keyboard size={16} aria-hidden="true" />
          <strong>{driver.name}</strong>
          <span className={`fig ${s.untestedMeta}`}>
            {hex4(driver.vid)}:{hex4(driver.pid)} · v{hex4(driver.release)}
          </span>
        </span>
        <span className={s.untestedActions}>
          {stateDot}
          {/* A driver that waits comes back by itself, so its key turns it off too. */}
          {driver.on || driver.waiting ? (
            <Button
              size="sm"
              busy={busy}
              aria-label={`Turn off ${driver.name}`}
              onClick={() => void switchTo(false)}
            >
              Turn off
            </Button>
          ) : (
            <Button
              size="sm"
              variant="primary"
              busy={busy}
              disabled={blocked}
              aria-label={`Try it: ${driver.name}`}
              onClick={() => void switchTo(true)}
            >
              Try it
            </Button>
          )}
        </span>
      </div>
      <p className={s.facts}>{blocked ? driver.blocked_reason : copy}</p>
      {toggleError ? (
        <ErrorState
          compact
          error={toggleError}
          context="Could not update this driver:"
          next="Close the maker's app, then try again."
        />
      ) : driver.last_error ? (
        <ErrorState
          compact
          message={driver.last_error}
          context="Could not update this driver:"
          next="Close the maker's app, then try again."
        />
      ) : null}
    </div>
  );
}
