// A device's white balance (#50), inside the Details of its row (#715).

import { useCallback, useEffect, useRef, useState } from "react";

import { Button } from "@/components/Button";
import { ErrorState } from "@/components/ErrorState";
import { InlineSkeleton } from "@/components/Skeleton";
import { Slider } from "@/components/Slider";
import { api } from "@/lib/endpoints";
import type { Failure } from "@/lib/errors";
import type { DeviceInfo } from "@/proto/DeviceInfo";
import type { WhiteBalance } from "@/proto/WhiteBalance";
import s from "@/views/devices/devices.module.css";

export const NEUTRAL: WhiteBalance = { red: 1, green: 1, blue: 1 };

/**
 * One change the Devices page can take back (#715): the LED 1 index of a light, or a device's
 * white balance. `before` is what undo writes back and `after` is what the change wrote, so a
 * step applies only while the light still holds it.
 */
export type UndoStep =
  | { kind: "led"; deviceId: string; lightId: string; name: string; label: string; before: number; after: number }
  | { kind: "wb"; deviceId: string; name: string; label: string; before: WhiteBalance; after: WhiteBalance };

/** How often the white-on-the-lights flash is renewed: the daemon's identify watchdog is 4 s. */
const WHITE_RENEW_MS = 2000;

const CHANNELS = [
  { key: "red", label: "Red" },
  { key: "green", label: "Green" },
  { key: "blue", label: "Blue" },
] as const;

type Channel = (typeof CHANNELS)[number]["key"];

/** What pure white becomes on a device with these gains. */
export function swatchOf(wb: WhiteBalance): string {
  return `rgb(${Math.round(255 * wb.red)}, ${Math.round(255 * wb.green)}, ${Math.round(255 * wb.blue)})`;
}

function isNeutral(wb: WhiteBalance): boolean {
  return wb.red === 1 && wb.green === 1 && wb.blue === 1;
}

/**
 * One device's white balance (#50), a block of its row's Details: one gain per LED channel, shown as 0..100 %. Reset is there only while the device is not neutral.
 *
 * The tracks write while they are dragged (the page throttles them) and again when they settle.
 * White on the lights is offered here, so the instruction is carried out where it is given, and it
 * is turned off again when the panel closes.
 */
export function WhiteBalanceBlock({
  device,
  name,
  shown,
  saved,
  known,
  allLights,
  onDraft,
  onLive,
  onPut,
  onRecord,
  onReset,
  onRetry,
  error,
  blinks,
  onWhite,
  closing,
}: {
  device: DeviceInfo;
  name: string;
  shown: WhiteBalance;
  saved: WhiteBalance;
  /** The daemon has answered with this device's gains. False: they are being read, and the rows
   *  are placeholders, never the neutral values standing in for them. */
  known: boolean;
  /** Every light the editor knows: the set that goes white while the panel compares. */
  allLights: string[];
  onDraft: (deviceId: string, wb: WhiteBalance) => void;
  /** A track moved: the page writes it at most every 60 ms, quietly. */
  onLive: (deviceId: string, wb: WhiteBalance) => void;
  /** The released value. True when the daemon kept it, so it is worth an undo step. */
  onPut: (deviceId: string, wb: WhiteBalance) => Promise<boolean>;
  /** A change that landed, for the page's undo (#715). */
  onRecord: (step: UndoStep) => void;
  onReset: (deviceId: string) => Promise<void>;
  /** Reads the white balances again, when the first read failed. */
  onRetry: () => void;
  error: Failure | null;
  /** Counts the Blinks pressed on the page: a newer one takes the lights from white. */
  blinks: number;
  /** White was asked for: it takes the lights from a running Blink. */
  onWhite: () => void;
  /** The panel is on its way out: white on the lights ends now, not when the motion does. */
  closing: boolean;
}) {
  // The read failed and nothing is known: an error and a way to ask again, never a skeleton for ever.
  const readFailed = !known && error !== null;
  // White on the lights while the panel is open, so the channel is lowered against white and not
  // against whatever effect is playing. It is the reader's choice, and it ends with the panel.
  // The daemon's identify override stops itself after 4 seconds (its watchdog), so the flash is
  // renewed well inside that while the key is on, and stopped the moment it is off.
  const [white, setWhite] = useState(false);
  const lightIds = useRef(allLights);
  useEffect(() => {
    lightIds.current = allLights;
  });
  // Every flash request goes out after the one before it has landed: a renew still on its way
  // when the key goes off would otherwise reach the daemon after the stop and turn white back on.
  // With nothing on its way, a request goes out at once.
  const flashQueue = useRef<Promise<unknown> | null>(null);
  // A Blink replaced white on the lights, so white must not send the stop that would end it.
  const taken = useRef(false);
  const seen = useRef(blinks);
  useEffect(() => {
    if (seen.current === blinks) return;
    seen.current = blinks;
    taken.current = true;
    setWhite(false);
  }, [blinks]);
  // A closing panel turns its key off, so one opened again within the motion shows what the
  // lights do.
  if (closing && white) setWhite(false);
  const sendFlash = useCallback((stop: boolean) => {
    const send = () => api.lights.flash({ lights: lightIds.current, stop });
    const sent = flashQueue.current ? flashQueue.current.then(send) : send();
    const settled = sent.catch(() => undefined).then(() => {
      if (flashQueue.current === settled) flashQueue.current = null;
    });
    flashQueue.current = settled;
    return sent;
  }, []);
  useEffect(() => {
    if (!white) return;
    const every = setInterval(() => {
      void sendFlash(false).catch(() => undefined);
    }, WHITE_RENEW_MS);
    return () => {
      clearInterval(every);
      // Off, closed or unmounted: white ends here instead of with the watchdog.
      if (!taken.current) void sendFlash(true).catch(() => undefined);
    };
  }, [white, sendFlash]);
  const toggleWhite = () => {
    const next = !white;
    setWhite(next);
    if (next) {
      taken.current = false;
      onWhite();
      void sendFlash(false).catch(() => {
        // The lights did not change: the key goes back, and the tracks still work.
        setWhite(false);
      });
    }
  };
  const commit = (channel: Channel) => (pct: number) => {
    const before = saved;
    const after = { ...shown, [channel]: pct / 100 };
    // A release that changed nothing (a Home at the value already shown) is no step.
    const changed = before.red !== after.red || before.green !== after.green || before.blue !== after.blue;
    void onPut(device.id, after).then((kept) => {
      if (kept && changed) {
        onRecord({ kind: "wb", deviceId: device.id, name, label: `White balance on ${name}`, before, after });
      }
    });
  };
  const drag = (channel: Channel) => (pct: number) => {
    const next = { ...shown, [channel]: pct / 100 };
    onDraft(device.id, next);
    onLive(device.id, next);
  };

  return (
    <div className={s.block} role="group" aria-label={`White balance channels for ${name}`}>
      <h3>
        <span
          className={s.swatch}
          data-unknown={known ? undefined : readFailed ? "failed" : "true"}
          style={known ? { backgroundColor: swatchOf(shown) } : undefined}
          aria-hidden="true"
        />
        White balance
      </h3>
      <p>If white looks tinted here, lower the color there is too much of. Saved as you move.</p>
      <div className={s.channels} aria-busy={known || readFailed ? undefined : true}>
        {readFailed && (
          <ErrorState message="The white balance could not be read." error={error} onRetry={onRetry} />
        )}
        {CHANNELS.map(({ key, label }) => !known ? (
          readFailed ? null : (
            <div className={s.channel} key={key} data-channel={key}>
              <span>{label}</span>
              <InlineSkeleton width="100%" />
              <span className="fig">
                <InlineSkeleton width="3ch" />
              </span>
            </div>
          )
        ) : (
          <div className={s.channel} key={key} data-channel={key}>
            <span>{label}</span>
            <Slider
              label={`${label} gain for ${name}`}
              min={0}
              max={100}
              value={Math.round(shown[key] * 100)}
              onChange={drag(key)}
              onCommit={commit(key)}
            />
            <span className="fig">{Math.round(shown[key] * 100)}%</span>
          </div>
        ))}
      </div>
      <div className={s.keys}>
        <Button size="sm" aria-pressed={white} disabled={allLights.length === 0} onClick={toggleWhite}>
          Show white on all lights
        </Button>
        {known && !isNeutral(saved) && (
          <Button size="sm" variant="ghost" onClick={() => void onReset(device.id)}>
            Reset white balance
          </Button>
        )}
      </div>
      {error && !readFailed && <ErrorState error={error} />}
    </div>
  );
}
