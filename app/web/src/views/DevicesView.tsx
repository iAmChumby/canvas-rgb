"use client";

import { Fragment, useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type ReactElement } from "react";
import {
  ArrowClockwise,
  ArrowUUpLeft,
  CaretDown,
  Cpu,
  GraphicsCard,
  Keyboard,
  Lightbulb,
  Memory,
  Microphone,
  Mouse,
  PencilSimple,
  Plugs,
  SlidersHorizontal,
} from "@phosphor-icons/react";
import type { Icon } from "@phosphor-icons/react";
import { Button, ButtonLink } from "@/components/Button";
import { EmptyState } from "@/components/EmptyState";
import { DismissFault, FaultNote } from "@/components/FaultNote";
import { notify } from "@/components/Notify";
import { NameField } from "@/components/NameField";
import { LedOrderControl } from "@/components/LedOrderControl";
import { MissingDeviceKey } from "@/components/MissingDeviceKey";
import { directionPatch, effectiveFirstLed, identifyLed } from "@/lib/ledOrder";
import { historyOf, record as recordStep, undo as undoStep, type History } from "@/lib/draftHistory";
import { Panel, StateDot } from "@/components/Panel";
import { ShapePicker, shapesFor } from "@/components/ShapePicker";
import { Toggle } from "@/components/Toggle";
import { InlineSkeleton } from "@/components/Skeleton";
import { Slider } from "@/components/Slider";
import { ErrorPanel, LoadFrame } from "@/components/Loading";
import { DeviceListShape } from "@/components/LoadShapes";
import { api } from "@/lib/endpoints";
import { ROW_STATUS, deviceRows, holdOrder, inOrder, type DeviceRow } from "@/lib/deviceRows";
import { useInlinePlace } from "@/lib/useInlinePlace";
import { caught, type Failure, toastText } from "@/lib/errors";
import { ledWord } from "@/lib/format";
import { SLOW_POLL_MS, refreshLights, refreshStatus, retryDevices, useSnap } from "@/lib/store";
import type { Arrangement } from "@/proto/Arrangement";
import type { LightPatch } from "@/proto/LightPatch";
import type { LightView } from "@/proto/LightView";
import type { DeviceInfo } from "@/proto/DeviceInfo";
import type { DeviceKind } from "@/proto/DeviceKind";
import type { WhiteBalance } from "@/proto/WhiteBalance";
import type { WhiteBalances } from "@/proto/WhiteBalances";
import type { ZoneInfo } from "@/proto/ZoneInfo";
import { AnimatedNumber } from "@/components/AnimatedNumber";
import { ChainRow } from "@/views/chain/ChainRow";
import { PageTitle } from "@/shell/PageHeader";
import { ErrorState } from "@/components/ErrorState";
import { StaleNotice } from "@/components/StaleNotice";
import s from "@/views/DevicesView.module.css";

const KIND_ICON: Record<DeviceKind, Icon> = {
  motherboard: Cpu,
  dram: Memory,
  keyboard: Keyboard,
  mouse: Mouse,
  microphone: Microphone,
  headset: Microphone,
  led_strip: Lightbulb,
  gpu: GraphicsCard,
  other: Plugs,
};

const ACCENTS = ["--a1", "--a2", "--a3", "--a4", "--a5"] as const;

/** The count cell, in the same place on every row. */
function RowCount({ row }: { row: DeviceRow }) {
  if (row.leds === null) return <span className="mute">{row.count}</span>;
  return (
    <>
      <AnimatedNumber value={row.leds} /> {ledWord(row.leds)}
    </>
  );
}

/** The one status a row shows. */
function RowState({ row }: { row: DeviceRow }) {
  if (!row.status) return <span aria-hidden="true" />;
  const { words, tone } = ROW_STATUS[row.status];
  return <StateDot tone={tone}>{words}</StateDot>;
}

/**
 * A zone drawn as its LEDs: a row of lamps for a short strip, a lit bar for a long one, and the
 * matrix grid with filled cells where the map has an LED. Coloured by the device's accent.
 */
function ZoneStrip({ zone, unlit = false }: { zone: ZoneInfo; unlit?: boolean }) {
  // Nothing is plugged in: the bar's empty track, with no light in it.
  if (unlit) {
    return (
      <svg className={`zone-strip-svg ${s.strip}`} viewBox="0 0 200 22" preserveAspectRatio="xMidYMid meet" role="img" aria-label={`${zone.name}: nothing plugged in`} data-unlit="true">
        <rect x="0" y="4" width="200" height="14" rx="5" fill="currentColor" opacity="0.16" />
      </svg>
    );
  }
  if (zone.kind.type === "matrix") {
    const { width: cols, height: rows, map } = zone.kind;
    const cells: ReactElement[] = [];
    for (let r = 0; r < rows; r++) {
      for (let c = 0; c < cols; c++) {
        const lit = map[r * cols + c] !== null && map[r * cols + c] !== undefined;
        cells.push(
          <circle key={`${r}-${c}`} cx={c + 0.5} cy={r + 0.5} r={lit ? 0.36 : 0.12} fill="currentColor" opacity={lit ? 1 : 0.35} />,
        );
      }
    }
    return (
      <svg className={`zone-strip-svg ${s.strip}`} viewBox={`0 0 ${cols} ${rows}`} preserveAspectRatio="xMidYMid meet" role="img" aria-label={`${zone.name}: ${cols} by ${rows} matrix`}>
        {cells}
      </svg>
    );
  }
  // A single LED has no strip to draw: its one dot would sit alone in the middle of the row and read
  // as a stray mark. The count beside it says it is one LED.
  if (zone.kind.type === "single") {
    return <span className="zone-strip-svg" aria-hidden="true" />;
  }
  const n = Math.max(0, Math.min(zone.led_count, 240));
  if (n === 0) {
    return (
      <svg className={`zone-strip-svg ${s.strip}`} viewBox="0 0 200 22" preserveAspectRatio="xMidYMid meet" role="img" aria-label={`${zone.name}: no LEDs yet`}>
        <line x1="40" y1="11" x2="160" y2="11" stroke="currentColor" strokeWidth="1.5" strokeDasharray="4 4" opacity="0.45" />
      </svg>
    );
  }
  const step = 200 / n;
  // A short strip: one lamp per LED. A long one: the lamps run into each other, so the strip is
  // drawn as the lit bar it is, the way it looks on the desk.
  if (n > 24) {
    return (
      <svg className={`zone-strip-svg ${s.strip}`} viewBox="0 0 200 22" preserveAspectRatio="xMidYMid meet" role="img" aria-label={`${zone.name}: ${zone.led_count} ${ledWord(zone.led_count)}`}>
        <rect x="0" y="4" width="200" height="14" rx="5" fill="currentColor" opacity="0.16" />
        <rect x="0" y="6.5" width="200" height="9" rx="4.5" fill="currentColor" opacity="0.5" />
        <rect x="0" y="9.5" width="200" height="3" rx="1.5" fill="currentColor" />
      </svg>
    );
  }
  const r = Math.min(4, Math.max(1.8, step * 0.3));
  const dots: ReactElement[] = [];
  for (let i = 0; i < n; i++) {
    dots.push(<circle key={i} cx={(i + 0.5) * step} cy={11} r={r} fill="currentColor" />);
  }
  return (
    <svg className={`zone-strip-svg ${s.strip}`} viewBox="0 0 200 22" preserveAspectRatio="xMidYMid meet" role="img" aria-label={`${zone.name}: ${zone.led_count} ${ledWord(zone.led_count)}`}>
      <rect x="0" y="4" width="200" height="14" rx="5" fill="currentColor" opacity="0.16" />
      {dots}
    </svg>
  );
}

const NEUTRAL: WhiteBalance = { red: 1, green: 1, blue: 1 };

/**
 * One change the Devices page can take back (#715): the LED 1 index of a light, or a device's
 * white balance. `before` is what undo writes back and `after` is what the change wrote, so a
 * step applies only while the light still holds it.
 */
type UndoStep =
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
function swatchOf(wb: WhiteBalance): string {
  return `rgb(${Math.round(255 * wb.red)}, ${Math.round(255 * wb.green)}, ${Math.round(255 * wb.blue)})`;
}

function isNeutral(wb: WhiteBalance): boolean {
  return wb.red === 1 && wb.green === 1 && wb.blue === 1;
}

/**
 * One device's white balance (#50), opened under its row from the row's White balance key: one
 * gain per LED channel, shown as 0..100 %. Reset is there only while the device is not neutral.
 *
 * The tracks write while they are dragged (the page throttles them) and again when they settle;
 * the key only closes. White on the lights is offered here, so the instruction is carried out
 * from the panel that gives it, and it is turned off again when the panel closes.
 */
function WhiteBalanceSection({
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
  onClose,
  onRetry,
  error,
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
  onClose: () => void;
  /** Reads the white balances again, when the first read failed. */
  onRetry: () => void;
  error: Failure | null;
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
      void sendFlash(true).catch(() => undefined);
    };
  }, [white, sendFlash]);
  const toggleWhite = () => {
    const next = !white;
    setWhite(next);
    if (next) {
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
    <div className="rd-wb" role="group" aria-label={`White balance channels for ${name}`}>
      <div className="rd-wb-head">
        <span
          className="wb-swatch"
          data-unknown={known ? undefined : readFailed ? "failed" : "true"}
          style={known ? { backgroundColor: swatchOf(shown) } : undefined}
          aria-hidden="true"
        />
        <span className="rd-wb-title">White balance</span>
        <span className="mute rd-wb-hint">
          If white looks tinted here, lower the color there is too much of. Saved as you move.
        </span>
        {known && !isNeutral(saved) && (
          <Button size="sm" variant="ghost" onClick={() => void onReset(device.id)}>
            Reset white balance
          </Button>
        )}
        <Button
          size="sm"
          variant="ghost"
          aria-pressed={white}
          disabled={allLights.length === 0}
          onClick={toggleWhite}
        >
          Show white on all lights
        </Button>
        <Button size="sm" onClick={onClose}>
          Close
        </Button>
      </div>
      <div className="rd-wb-rows" aria-busy={known || readFailed ? undefined : true}>
        {readFailed && (
          <ErrorState
            className="rd-wb-failed"
            message="The white balance could not be read."
            error={error}
            onRetry={onRetry}
          />
        )}
        {CHANNELS.map(({ key, label }) => !known ? (
          readFailed ? null : (
            <div className="rd-wb-row" key={key} data-channel={key}>
              <span className="rd-wb-label">{label}</span>
              <InlineSkeleton width="100%" />
              <span className="fig rd-wb-fig">
                <InlineSkeleton width="3ch" />
              </span>
            </div>
          )
        ) : (
          <div className="rd-wb-row" key={key} data-channel={key}>
            <span className="rd-wb-label">{label}</span>
            <Slider
              label={`${label} gain for ${name}`}
              min={0}
              max={100}
              value={Math.round(shown[key] * 100)}
              onChange={drag(key)}
              onCommit={commit(key)}
            />
            <span className="fig rd-wb-fig">{Math.round(shown[key] * 100)}%</span>
          </div>
        ))}
      </div>
      {error && !readFailed && <ErrorState error={error} />}
    </div>
  );
}

/**
 * One light's row: its name, its shape (a line or a ring, and a grid where the zone is one), and
 * whether it runs the other way. Every change goes straight to the lights route and the list is
 * read back, so two windows never disagree about a light.
 */
function LightControls({
  view,
  zone,
  onRecord,
  onFailed,
}: {
  view: LightView;
  zone: ZoneInfo;
  /** Whether the last edit to this light failed: its row says so. */
  onFailed: (lightId: string, failed: boolean) => void;
  /** A landed change, for the page's undo (#715). */
  onRecord: (step: UndoStep) => void;
}) {
  const light = view.light;
  const [editing, setEditing] = useState(false);
  const [name, setName] = useState(view.label);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<Failure | null>(null);
  // A key paints its pressed value at once, before the write and the list read that confirm it
  // (FB8): the echo holds until the answer lands, and a failed write puts the old value back.
  const [pressedTurn, setPressedTurn] = useState<boolean | null>(null);
  const [pressedShape, setPressedShape] = useState<Arrangement | null>(null);
  const reversed = pressedTurn ?? light.reversed;

  const patch = async (body: LightPatch) => {
    setBusy(true);
    setError(null);
    onFailed(light.id, false);
    try {
      await api.lights.patch(light.id, body);
      await refreshLights();
    } catch (e) {
      setError(caught(e));
      onFailed(light.id, true);
      throw e;
    } finally {
      setBusy(false);
    }
  };

  // The first LED in force (a reversed light with none starts on its last LED), the way the lights
  // read it. Identify addresses the zone, so the light's slice start is added to it.
  const first = effectiveFirstLed(light.first_led, reversed, view.led_count);
  const identifyFirst = (led: number) =>
    void api
      .identify(light.device_id, {
        zone: light.zone_index,
        led: identifyLed(light.leds, led),
        count: 1,
        stop: false,
      })
      .catch(() => undefined);
  const turn = (next: boolean) => {
    setPressedTurn(next);
    void patch(directionPatch(next, light.first_led, reversed, view.led_count))
      .catch(() => undefined)
      .finally(() => setPressedTurn(null));
  };

  const commitName = () => {
    const next = name.trim();
    setEditing(false);
    if (next === view.label) return;
    void patch({ name: next || null }).catch(() => setName(view.label));
  };

  // The shapes this zone may be laid out as (a line, a ring, and a grid where the zone is one).
  // A single-LED zone offers none, a matrix also offers Grid (#471 fix pass).
  const shapes = shapesFor(zone.kind.type);
  // One LED has no order to re-index and no direction to reverse: neither control has a job there.
  const orderable = view.led_count > 1 && zone.kind.type !== "single";

  return (
    <div className="rd-light-row" data-testid="light-row" data-busy={busy ? "true" : undefined}>
      {/* The label and the name share the name column; the shape (or an empty cell for a one-LED
          light) and the direction sit in their own columns, so they start at one x on every row. */}
      <span className="rd-light-who">
        <span className="mute rd-light-key">Light</span>
        {editing ? (
          <NameField
            value={name}
            label={`Name for ${view.label}`}
            maxLength={40}
            disabled={busy}
            onChange={setName}
            onEnter={commitName}
            onBlur={commitName}
            onEscape={() => {
              setName(view.label);
              setEditing(false);
            }}
          />
        ) : (
          <Button
            variant="ghost"
            size="sm"
            className="rd-light-name"
            aria-label={`Rename ${view.label}`}
            disabled={busy}
            onClick={() => {
              setName(view.label);
              setEditing(true);
            }}
          >
            <PencilSimple size={13} aria-hidden="true" />
            <span className="one-line">{view.label}</span>
          </Button>
        )}
      </span>
      <span className="rd-shape" data-testid="light-shape">
        <ShapePicker
          label={`What ${view.label} is`}
          value={pressedShape ?? light.arrangement}
          shapes={shapes}
          disabled={busy}
          onChange={(next) => {
            setPressedShape(next);
            void patch({ arrangement: next })
              .catch(() => undefined)
              .finally(() => setPressedShape(null));
          }}
        />
      </span>

      {orderable && (
        <span className="rd-led-order" data-testid="light-led-order">
          <LedOrderControl
            ledCount={view.led_count}
            firstLed={first}
            reversed={reversed}
            ring={light.arrangement === "ring"}
            label={`LED order of ${view.label}`}
            onFirstLed={(led) => {
              const before = first;
              void patch({ first_led: led })
                .then(() => {
                  // A press that moved nothing (Home at LED 1) is no step.
                  if (led !== before) {
                    onRecord({
                      kind: "led",
                      deviceId: light.device_id,
                      lightId: light.id,
                      name: view.label,
                      label: `LED 1 on ${view.label}`,
                      before,
                      after: led,
                    });
                  }
                  identifyFirst(led);
                })
                .catch(() => undefined);
            }}
            onIdentify={() => identifyFirst(first)}
          />
        </span>
      )}

      {orderable && (
        <span className="rd-light-turn">
          <span className="mute">Runs the other way</span>
          <Toggle
            label="Runs the other way"
            checked={reversed}
            disabled={busy}
            onChange={turn}
          />
        </span>
      )}
      {error && <ErrorState error={error} className="rd-light-error" />}
    </div>
  );
}

export function DevicesView() {
  const devices = useSnap((s) => s.devices);
  const devicesError = useSnap((s) => s.devicesError);
  const lights = useSnap((s) => s.lights);
  // Every resizable header and what is plugged into it (0.15.0). A header with several parts is
  // one of these; its row is `ChainRow`, and the per-zone light controls are for the rest.
  const chains = useSnap((s) => s.chains);
  // How many lights the daemon has already counted: the placeholder draws as many cards.
  const counted = useSnap((s) => s.status?.devices_connected ?? 0);
  // How many devices the daemon has, connected or not. The status route knows the total, so the
  // placeholder draws as many cards as the list will show, from the very first load. A daemon
  // that does not report a total (an older one) leaves it out, and the number is null then.
  const total = useSnap((s) => s.status?.devices_total ?? null);
  // The length of the last list that came: the total for a daemon that does not report one.
  const listed = useSnap((s) => s.devicesTotal);
  // A load that is in flight after a Try again: the frame shows its placeholder until it ends.
  const retrying = useSnap((s) => s.pending.includes("devices"));
  const openrgb = useSnap((s) => s.status?.openrgb ?? "connected");
  // #580 R8: the daemon's note in plain words. An older daemon may send no fault, so the plain
  // line stays as a fallback; a dismissed note is hidden here but still counts in the strip.
  const openrgbFault = useSnap((s) => s.status?.faults?.find((f) => f.kind === "open_rgb_down") ?? null);
  const [dismissing, setDismissing] = useState(false);
  const [dismissError, setDismissError] = useState<Failure | null>(null);
  const inPlace = useInlinePlace();
  // The line belongs to the note it was pressed on: it never waits for a later fault.
  if (dismissError && (!openrgbFault || openrgbFault.dismissed)) setDismissError(null);
  const dismiss = async () => {
    if (!openrgbFault) return;
    setDismissing(true);
    setDismissError(null);
    try {
      await api.dismissFault(openrgbFault.key);
      await refreshStatus();
    } catch (e) {
      inPlace("The note was not dismissed:", e, () => setDismissError(caught(e)));
    } finally {
      setDismissing(false);
    }
  };

  // The white balances, read once when the view mounts (#50); a device not listed is neutral.
  const [whiteBalances, setWhiteBalances] = useState<WhiteBalances | null>(null);
  // Every light's id: the set that goes white while a white-balance panel is comparing.
  const allLights = (lights ?? []).map((l) => l.light.id);
  const [wbDrafts, setWbDrafts] = useState<Record<string, WhiteBalance>>({});
  const [wbError, setWbError] = useState<Failure | null>(null);
  // The one device whose white balance is open under its row, if any.
  const [wbOpen, setWbOpen] = useState<string | null>(null);
  // What this visit changed on the lights, for Undo (#715): LED 1 moves and white-balance commits,
  // newest last. The stack is the app's own history helper, so its 100-step cap applies here too.
  const [history, setHistory] = useState<History<UndoStep[]>>(() => historyOf<UndoStep[]>([]));
  const lastStep = history.draft[history.draft.length - 1];
  const onRecord = useCallback((step: UndoStep) => {
    setHistory((h) => recordStep(h, [...h.draft, step]));
  }, []);
  // Each read carries a number; only the newest read may answer (a retry supersedes a slow one).
  const wbRead = useRef(0);
  const readWb = useCallback(() => {
    const n = ++wbRead.current;
    api
      .getWhiteBalance()
      .then((wb) => {
        if (wbRead.current === n) setWhiteBalances(wb);
      })
      .catch((e: unknown) => {
        if (wbRead.current === n) setWbError(caught(e));
      });
  }, []);
  // "Try again" after a failed read: the error goes, the read is asked for again.
  const retryWb = () => {
    setWbError(null);
    readWb();
  };
  useEffect(() => {
    const reads = wbRead;
    readWb();
    return () => {
      reads.current++;
    };
  }, [readWb]);

  const wbDraft = (deviceId: string, wb: WhiteBalance) =>
    setWbDrafts((d) => ({ ...d, [deviceId]: wb }));

  // Live writes while a track is dragged: at most one every 60 ms (the pace the header setup
  // uses), always the newest value. A failed live write stays quiet: the release commits the
  // final value and reports a failure there.
  const live = useRef<{
    timer: ReturnType<typeof setTimeout> | null;
    next: { id: string; wb: WhiteBalance } | null;
    inflight: Promise<unknown> | null;
  }>({ timer: null, next: null, inflight: null });
  const cancelLive = useCallback(() => {
    if (live.current.timer !== null) {
      clearTimeout(live.current.timer);
      live.current.timer = null;
    }
    live.current.next = null;
  }, []);
  // The panel closed, or another device took its place: nothing throttled goes out for it.
  useEffect(() => {
    if (wbOpen === null) return;
    return cancelLive;
  }, [wbOpen, cancelLive]);
  const wbLive = (deviceId: string, wb: WhiteBalance) => {
    live.current.next = { id: deviceId, wb };
    if (live.current.timer !== null) return;
    live.current.timer = setTimeout(() => {
      live.current.timer = null;
      const next = live.current.next;
      live.current.next = null;
      if (!next) return;
      const sent = api.putWhiteBalance(next.id, next.wb).catch(() => undefined);
      live.current.inflight = sent;
      void sent.finally(() => {
        if (live.current.inflight === sent) live.current.inflight = null;
      });
    }, 60);
  };

  const wbPut = async (deviceId: string, wb: WhiteBalance) => {
    // The release is the last word: nothing throttled goes out after it, and a live write
    // already on its way finishes first, so the released value is the one the device keeps.
    cancelLive();
    if (live.current.inflight) await live.current.inflight;
    try {
      setWhiteBalances(await api.putWhiteBalance(deviceId, wb));
      // A drag that started while this PUT was out keeps its draft: only the draft this PUT
      // sent is cleared.
      setWbDrafts((d) => {
        const cur = d[deviceId];
        if (cur && (cur.red !== wb.red || cur.green !== wb.green || cur.blue !== wb.blue)) return d;
        const next = { ...d };
        delete next[deviceId];
        return next;
      });
      setWbError(null);
      return true;
    } catch (e) {
      // The control goes back to the value the daemon has: nothing fails silently.
      setWbDrafts((d) => {
        const next = { ...d };
        delete next[deviceId];
        return next;
      });
      setWbError(caught(e));
      return false;
    }
  };

  const wbReset = async (deviceId: string) => {
    try {
      setWhiteBalances(await api.deleteWhiteBalance(deviceId));
      setWbDrafts((d) => {
        const next = { ...d };
        delete next[deviceId];
        return next;
      });
      setWbError(null);
      // Reset is a wipe, not an undo of one value: that device's steps no longer describe the
      // light, so they go. Every other device's history stays. The stack is rebuilt from what is
      // kept rather than reset to it: a step left on top with an empty past could never be undone
      // (the Undo key would stay and the next press would skip it).
      setHistory((h) => {
        const kept = h.draft.filter((step) => step.deviceId !== deviceId);
        if (kept.length === h.draft.length) return h;
        return kept.reduce((acc, step) => recordStep(acc, [...acc.draft, step]), historyOf<UndoStep[]>([]));
      });
    } catch (e) {
      setWbError(caught(e));
    }
  };

  // Lights whose last edit failed.
  const [notSaved, setNotSaved] = useState<ReadonlySet<string>>(new Set());
  const onFailed = useCallback((lightId: string, failed: boolean) => {
    setNotSaved((cur) => {
      if (cur.has(lightId) === failed) return cur;
      const next = new Set(cur);
      if (failed) next.add(lightId);
      else next.delete(lightId);
      return next;
    });
  }, []);
  // One undo at a time: a held Ctrl+Z repeats faster than a write lands, and a second press must
  // not pop the next step while the first is still applying.
  const undoing = useRef(false);
  // Undo the newest step, if the light still holds what it wrote. A step whose light changed
  // elsewhere (another window, the direction switch) is skipped and named: undo never writes a
  // value over someone else's newer one.
  const takeBack = useCallback(async () => {
    if (undoing.current) return;
    const step = history.draft[history.draft.length - 1];
    if (!step) return;
    undoing.current = true;
    setHistory((h) => undoStep(h));
    try {
      if (step.kind === "led") {
        const view = lights?.find((l) => l.light.id === step.lightId);
        if (!view) {
          notify(`Undo skipped: ${step.name} is no longer on this page.`, "warn");
          return;
        }
        const now = effectiveFirstLed(view.light.first_led, view.light.reversed, view.led_count);
        if (now !== step.after) {
          notify(`Undo skipped: ${step.label} was changed elsewhere.`, "warn");
          return;
        }
        try {
          await api.lights.patch(step.lightId, { first_led: step.before });
        } catch (e) {
          onFailed(step.lightId, true);
          throw e;
        }
        onFailed(step.lightId, false);
        await refreshLights();
        return;
      }
      // A device the page no longer lists has nothing to write. The balances map cannot say
      // that: the daemon leaves a neutral device out of it, so absence there means neutral.
      if (!devices?.some((d) => d.id === step.deviceId)) {
        notify(`Undo skipped: ${step.name} is no longer on this page.`, "warn");
        return;
      }
      const now = whiteBalances?.devices[step.deviceId] ?? NEUTRAL;
      if (now.red !== step.after.red || now.green !== step.after.green || now.blue !== step.after.blue) {
        notify(`Undo skipped: ${step.label} was changed elsewhere.`, "warn");
        return;
      }
      setWhiteBalances(await api.putWhiteBalance(step.deviceId, step.before));
    } catch (e) {
      notify(toastText(e), "warn");
    } finally {
      undoing.current = false;
    }
  }, [history, lights, whiteBalances, devices, onFailed]);

  // Ctrl+Z on the page takes back the last step. A field that edits text or a number keeps its own
  // undo: the page yields while the event starts inside one.
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (!(event.ctrlKey || event.metaKey) || event.shiftKey || event.altKey) return;
      if (event.key.toLowerCase() !== "z") return;
      const target = event.target;
      if (
        target instanceof Element &&
        target.closest("input, textarea, select, [contenteditable='true'], [contenteditable='']")
      ) {
        return;
      }
      event.preventDefault();
      void takeBack();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [takeBack]);

  // A device that answered again after being away is marked for the one list read after it, so
  // the row says "Back just now" instead of turning from disconnected to connected in silence.
  const wasConnected = useRef<Record<string, boolean>>({});
  const [cameBack, setCameBack] = useState<Record<string, boolean>>({});
  useEffect(() => {
    if (!devices) return;
    const before = wasConnected.current;
    const after: Record<string, boolean> = {};
    const back: Record<string, boolean> = {};
    for (const d of devices) {
      after[d.id] = d.connected;
      if (before[d.id] === false && d.connected) back[d.id] = true;
    }
    wasConnected.current = after;
    // eslint-disable-next-line react-hooks/set-state-in-effect
    setCameBack((cur) => {
      const same = Object.keys(back).length === Object.keys(cur).length && Object.keys(back).every((id) => cur[id]);
      return same ? cur : back;
    });
  }, [devices]);

  // The order is held while the page is open (#715): a device that drops off or reconnects changes
  // its words where it stands.
  const [held, setHeld] = useState<readonly string[]>([]);
  const order = holdOrder(held, devices ?? []);
  if (order !== held) setHeld(order);
  const groups = useMemo(
    () => deviceRows({ devices: inOrder(order, devices ?? []), lights, chains, notSaved, cameBack }),
    [order, devices, lights, chains, notSaved, cameBack],
  );

  // How many devices are there, and how many of them are lit: the strip says it in one line.
  const connectedCount = devices?.filter((d) => d.connected).length ?? 0;
  const litCount = (devices ?? [])
    .filter((d) => d.connected)
    .reduce((sum, d) => sum + d.zones.reduce((s, z) => s + z.led_count, 0), 0);

  return (
    <div className={`rd-page rd-devices ${s.devices}`}>
      <PageTitle
        title="Devices"
        contextBusy={devices === null && !devicesError}
        context={
          devices === null ? (
            // Not read yet: "0/0 connected" would be a count of nothing drawn as a fact.
            devicesError ? undefined : <InlineSkeleton width="24ch" />
          ) : (
            <>
              <b>
                {connectedCount}/{devices.length}
              </b>{" "}
              connected · {litCount} {ledWord(litCount)}
            </>
          )
        }
      />
      {/* #586 R6: the connected count stays in the rail; the LED count belongs to the page. */}
      {devices && (
        <p className="bar-context-mirror fig">
          {litCount} {ledWord(litCount)}
        </p>
      )}

      {/* The list is on screen but the last read failed: the cards stay and the page says they
          may be old. */}
      <StaleNotice
        message="The device list may be out of date."
        error={devices !== null ? devicesError : null}
        everyMs={SLOW_POLL_MS}
        onRetry={() => void retryDevices()}
      />
      {openrgb === "down" && openrgbFault && !openrgbFault.dismissed && (
        <FaultNote
          parts={openrgbFault}
          tone="down"
          action={<DismissFault busy={dismissing} onDismiss={() => void dismiss()} />}
        >
          <ButtonLink href="/help/#checklist" size="sm" variant="ghost">
            Why isn&apos;t my device here?
          </ButtonLink>
        </FaultNote>
      )}
      {dismissError && (
        <ErrorState compact error={dismissError} context="The note was not dismissed:" next="Press Dismiss again." />
      )}
      {openrgb === "down" && !openrgbFault && (
        <p className="rule rule-warn">OpenRGB is not connected.</p>
      )}
      {openrgb === "connecting" && <p className="rule rule-warn">Connecting to OpenRGB…</p>}

      {/* The last change to a light, named, with the key that takes it back (Ctrl+Z does the same). */}
      {lastStep && (
        <div className="rd-undo-line">
          <Button size="sm" variant="ghost" icon={<ArrowUUpLeft size={14} />} onClick={() => void takeBack()}>
            Undo {lastStep.label}
          </Button>
        </div>
      )}

      <LoadFrame
        className="load-list"
        state={
          devices === null
            ? devicesError && !retrying
              ? "error"
              : "loading"
            : devices.length === 0
              ? // A rescan is running: the empty answer is the old one, so the frame waits.
                retrying
                ? "loading"
                : "empty"
              : "ready"
        }
        shape={
          // A known zero is a known zero: a machine with no devices has none, so the
          // placeholder draws no card. Only a number that is not known at all falls through
          // to the next one.
          <DeviceListShape cards={total ?? listed ?? (counted > 0 ? counted : 3)} />
        }
        label="Looking for devices"
        error={
          <ErrorPanel
            title="The devices could not be read"
            summary="canvas-rgb could not read the devices. Try the read again."
            error={devicesError}
            onRetry={() => void retryDevices()}
          />
        }
        empty={
          <Panel>
            <EmptyState
              icon={<Memory size={22} />}
              title="No device found"
              action={
                <Button size="sm" icon={<ArrowClockwise size={16} />} busy={retrying} onClick={() => void retryDevices()}>
                  Try again
                </Button>
              }
            >
              OpenRGB reports no lights.{" "}
              <ButtonLink href="/help/#checklist" size="sm" variant="ghost">
                Open the checklist
              </ButtonLink>{" "}
              Then try again.
            </EmptyState>
          </Panel>
        }
      >
        <div className={`rd-dev-list panel ${s.list}`}>
          {groups.map(({ device: d, rows }, index) => {
            const Glyph = KIND_ICON[d.kind];
            const accent = ACCENTS[index % ACCENTS.length];
            const head = rows[0]!;
            const partStatus = (lightId: string) => {
              const row = rows.find((r) => r.type === "part" && r.lightId === lightId);
              return row?.status ? <RowState row={row} /> : null;
            };
            // The zones of a device that has one are the device's own row; a device with
            // several gets a row of its own and a row for each of its zones.
            const one = d.zones.length === 1 ? d.zones[0] : null;
            const lightOf = (zoneIndex: number) =>
              lights?.find((l) => l.light.device_id === d.id && l.light.zone_index === zoneIndex);
            // A resizable header the daemon lists is drawn by its chain row, whatever state it is
            // in: a set-up header has one light per part, which the per-zone controls cannot say.
            const chainOf = (zoneIndex: number) =>
              chains?.find((c) => c.device_id === d.id && c.zone_index === zoneIndex);
            return (
              <section
                key={d.id}
                className="rd-dev"
                style={{ "--tone": `var(${accent})` } as CSSProperties}
                aria-label={head.name}
                data-testid="device-card"
              >
                {(() => {
                  // Every row on this page is built from the same seven columns: kind, name and
                  // sub-line, LED bar, count, balance key, state and action. A header's own row
                  // carries its state and its Set up key inline, so it is no longer drawn twice
                  // (a zone row followed by a separate "ARGB header" row) as it was before #471.
                  const wbKnown = whiteBalances !== null;
                  const wb = wbDrafts[d.id] ?? whiteBalances?.devices[d.id] ?? NEUTRAL;
                  const open = wbOpen === d.id;
                  const chainOne = one ? chainOf(one.index) : null;
                  const balance = (
                    <Button
                      size="sm"
                      className="wb-key"
                      variant={open ? "primary" : "default"}
                      aria-expanded={open}
                      aria-label={`White balance for ${head.name}${wbKnown && !isNeutral(wb) ? " (set)" : ""}`}
                      icon={
                        <span
                          className="wb-swatch"
                          data-unknown={wbKnown ? undefined : wbError ? "failed" : "true"}
                          style={wbKnown ? { backgroundColor: swatchOf(wb) } : undefined}
                          aria-hidden="true"
                        />
                      }
                      onClick={() => setWbOpen(open ? null : d.id)}
                    >
                      <span className="wb-key-text">White balance</span>
                      <SlidersHorizontal size={14} className="wb-key-glyph" aria-hidden="true" />
                      <CaretDown
                        size={12}
                        weight="bold"
                        className={s.chevron}
                        data-open={open ? "true" : "false"}
                        aria-hidden="true"
                      />
                    </Button>
                  );
                  const deviceLead = (
                    <>
                      <span className="device-kind" aria-hidden="true">
                        <Glyph size={18} />
                      </span>
                      <span className="rd-dev-who">
                        <span className="one-line rd-dev-name">{head.title}</span>
                        <span className="row-sub fig one-line rd-dev-sub" title={head.sub}>
                          {head.sub}
                        </span>
                      </span>
                      {one ? <ZoneStrip zone={one} unlit={chainOne?.state === "empty"} /> : <span aria-hidden="true" />}
                      {head.count !== null ? (
                        <span className="zone-strip-count">
                          <RowCount row={head} />
                        </span>
                      ) : (
                        <span aria-hidden="true" />
                      )}
                      {balance}
                    </>
                  );
                  const zoneLead = (z: ZoneInfo, row: DeviceRow) => (
                    <>
                      <span className="device-kind" aria-hidden="true">
                        <Plugs size={18} />
                      </span>
                      <span className="rd-dev-who">
                        <span className="one-line rd-dev-name">{row.title}</span>
                        <span className="mute one-line rd-dev-sub">{row.sub}</span>
                      </span>
                      <ZoneStrip zone={z} unlit={chainOf(z.index)?.state === "empty"} />
                      {row.count !== null ? (
                        <span className="zone-strip-count">
                          <RowCount row={row} />
                        </span>
                      ) : (
                        <span aria-hidden="true" />
                      )}
                      <span aria-hidden="true" />
                    </>
                  );
                  return (
                    <>
                      {one && chainOne ? (
                        <ChainRow
                          chain={chainOne}
                          lead={deviceLead}
                          status={<RowState row={head} />}
                          partStatus={partStatus}
                          onFailed={onFailed}
                        />
                      ) : (
                        <div className="rd-dev-row">
                          {deviceLead}
                          <RowState row={head} />
                          <span aria-hidden="true" />
                        </div>
                      )}

                      {one && !chainOne && lightOf(one.index) && (
                        <LightControls view={lightOf(one.index)!} zone={one} onRecord={onRecord} onFailed={onFailed} />
                      )}

                      {d.zones.length === 0 && (
                        <div className="zone-empty rd-zone-empty">
                          <EmptyState
                            icon={<Memory size={20} />}
                            title={`${head.title} reports no zones`}
                            action={
                              <Button size="sm" icon={<ArrowClockwise size={16} />} busy={retrying} onClick={() => void retryDevices()}>
                                Look again
                              </Button>
                            }
                          >
                            OpenRGB lists this device but no zones for it yet. Look again once it is lit.
                          </EmptyState>
                        </div>
                      )}

                      {d.zones.length > 1 &&
                        d.zones.map((z) => {
                          const row = rows.find((r) => r.depth === 1 && r.zoneIndex === z.index)!;
                          const chain = chainOf(z.index);
                          return (
                            <Fragment key={z.index}>
                              {chain ? (
                                <ChainRow
                                  chain={chain}
                                  lead={zoneLead(z, row)}
                                  status={<RowState row={row} />}
                                  partStatus={partStatus}
                                  onFailed={onFailed}
                                />
                              ) : (
                                <div className="rd-zone">
                                  {zoneLead(z, row)}
                                  <RowState row={row} />
                                  <span aria-hidden="true" />
                                </div>
                              )}
                              {!chain && lightOf(z.index) && (
                                <LightControls view={lightOf(z.index)!} zone={z} onRecord={onRecord} onFailed={onFailed} />
                              )}
                            </Fragment>
                          );
                        })}
                    </>
                  );
                })()}

                {wbOpen === d.id && (
                  <WhiteBalanceSection
                    device={d}
                    name={head.name}
                    shown={wbDrafts[d.id] ?? whiteBalances?.devices[d.id] ?? NEUTRAL}
                    saved={whiteBalances?.devices[d.id] ?? NEUTRAL}
                    known={whiteBalances !== null}
                    allLights={allLights}
                    onDraft={wbDraft}
                    onLive={wbLive}
                    onPut={wbPut}
                    onRecord={onRecord}
                    onReset={wbReset}
                    onClose={() => setWbOpen(null)}
                    onRetry={retryWb}
                    error={wbError}
                  />
                )}
              </section>
            );
          })}
        </div>
      </LoadFrame>
      {/* Under the list, so it moves no row. The fault note above carries the same key. */}
      {(devices?.length ?? 0) > 0 && !(openrgb === "down" && openrgbFault && !openrgbFault.dismissed) && (
        <MissingDeviceKey />
      )}
    </div>
  );
}
