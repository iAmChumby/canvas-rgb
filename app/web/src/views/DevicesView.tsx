"use client";

import { Fragment, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type MouseEvent, type ReactNode } from "react";
import {
  ArrowClockwise,
  ArrowUUpLeft,
  CaretDown,
  Cpu,
  Fan,
  GraphicsCard,
  Keyboard,
  Lightbulb,
  Memory,
  Microphone,
  Mouse,
  Plugs,
} from "@phosphor-icons/react";
import type { Icon } from "@phosphor-icons/react";
import { Button } from "@/components/Button";
import { DismissFault, FaultNote } from "@/components/FaultNote";
import { notify } from "@/components/Notify";
import { MissingDeviceKey } from "@/components/MissingDeviceKey";
import { KeepFocus } from "@/components/KeepFocus";
import { useMediaQuery } from "@/components/MediaQuery";
import { identifyLed, noBlinkReason } from "@/lib/ledOrder";
import { motionOffNow, readCssMs } from "@/lib/motion";
import { effectiveFirstLed } from "@/lib/ledOrder";
import { historyOf, record as recordStep, redo as redoStep, undo as undoStep, type History } from "@/lib/draftHistory";
import { Panel, StateDot } from "@/components/Panel";
import { InlineSkeleton } from "@/components/Skeleton";
import { ErrorPanel, LoadFrame } from "@/components/Loading";
import { DeviceListShape } from "@/components/LoadShapes";
import { api } from "@/lib/endpoints";
import { DINPUT_CANNOT_SAVE, NO_PROFILE_PROBLEM } from "@/lib/peripherals";
import { ROW_STATUS, deviceRows, holdOrder, inOrder, type DeviceRow } from "@/lib/deviceRows";
import { useInlinePlace } from "@/lib/useInlinePlace";
import { caught, type Failure, toastText } from "@/lib/errors";
import { ledWord } from "@/lib/format";
import { SLOW_POLL_MS, refreshChains, refreshLights, refreshStatus, retryDevices, retryLights, useSnap, getSnap } from "@/lib/store";
import type { DeviceInfo } from "@/proto/DeviceInfo";
import type { DeviceKind } from "@/proto/DeviceKind";
import type { IdentifyRequest } from "@/proto/IdentifyRequest";
import type { LightPatch } from "@/proto/LightPatch";
import type { LightView } from "@/proto/LightView";
import type { WhiteBalance } from "@/proto/WhiteBalance";
import type { WhiteBalances } from "@/proto/WhiteBalances";
import type { ZoneInfo } from "@/proto/ZoneInfo";
import type { UntestedDriverInfo } from "@/proto/UntestedDriverInfo";
import { AnimatedNumber } from "@/components/AnimatedNumber";
import { ChainOverlay } from "@/views/chain/ChainOverlay";
import { PART_COLOURS } from "@/views/chain/partColours";
import { LampWindow } from "@/views/devices/LampWindow";
import { LightDetails } from "@/views/devices/LightDetails";
import { UntestedDriverBlock, driverMatchesDevice } from "@/views/devices/UntestedDriversBlock";
import { NEUTRAL, WhiteBalanceBlock, swatchOf, type UndoStep } from "@/views/devices/WhiteBalanceBlock";
import { PageActions, PageTitle } from "@/shell/PageHeader";
import { ErrorState } from "@/components/ErrorState";
import { StaleNotice } from "@/components/StaleNotice";
import s from "@/views/devices/devices.module.css";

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

/** A colour per kind of device, on its mark and its lamps. */
const KIND_TONE: Record<DeviceKind, string> = {
  motherboard: "--a2",
  dram: "--a4",
  gpu: "--a5",
  other: "--a3",
  led_strip: "--a1",
  keyboard: "--a5",
  mouse: "--a5",
  microphone: "--a5",
  headset: "--a5",
};

/** How long a Blink shows: the daemon's identify watchdog, which ends it (`identify.rs`). */
const BLINK_MS = 4000;

/** The count cell, in the same place on every row. */
function RowCount({ row }: { row: DeviceRow }) {
  return (
    <span className={s.count}>
      {row.leds === null ? (
        row.count
      ) : (
        <>
          <AnimatedNumber value={row.leds} /> {ledWord(row.leds)}
        </>
      )}
    </span>
  );
}

/** The one status a row shows. */
function RowState({ row }: { row: DeviceRow }) {
  if (!row.status) return null;
  const { words, tone } = ROW_STATUS[row.status];
  return (
    <span key={row.status} className={s.fade}>
      <StateDot tone={tone}>{words}</StateDot>
    </span>
  );
}

/** The mark, the two lines, the lamps and the count: the left of every row. */
function RowCells({
  row,
  tone,
  Glyph,
  chip,
  lamps,
}: {
  row: DeviceRow;
  tone: string;
  Glyph: Icon;
  /** A device on a header: the colour setup lit it in, where a device has its kind mark. */
  chip?: string;
  lamps: ReactNode;
}) {
  return (
    <>
      {chip ? (
        <span className={s.chip} style={{ "--c": chip } as CSSProperties} aria-hidden="true" />
      ) : (
        <span className={s.mark} style={{ "--tone": `var(${tone})` } as CSSProperties} aria-hidden="true">
          <Glyph size={row.depth === 0 ? 18 : 16} />
        </span>
      )}
      <span className={s.who}>
        <span className={`rd-dev-name ${s.name}`}>{row.title}</span>
        <span className={s.subs}>
          <span className={`rd-dev-sub ${s.sub}`}>{row.sub}</span>
        </span>
      </span>
      <span className={s.lampCell} style={{ "--tone": `var(${tone})` } as CSSProperties}>
        {lamps}
      </span>
      <RowCount row={row} />
    </>
  );
}

/**
 * How far the list has to scroll, after a panel opened, to show all of it under its row - or as much
 * as fits with the row still at the top. 0 when it already fits.
 */
export function revealBy(row: { top: number }, foot: number, view: { top: number; bottom: number }): number {
  // A row already above the view's top comes down into it.
  return row.top < view.top ? row.top - view.top : Math.max(0, Math.min(foot - view.bottom, row.top - view.top));
}

/** What the Details panel says about the hardware itself. */
function factsOf(device: DeviceInfo, zone: ZoneInfo | null): string {
  const address = device.location.match(/0x[0-9a-fA-F]+/g)?.pop();
  const lit = device.adapter === "openrgb" ? "Lit through OpenRGB." : "Lit by canvas-rgb's own driver.";
  const size = !zone
    ? ""
    : zone.resizable
      ? ` This header takes up to ${zone.max_leds} LEDs.`
      : ` ${zone.led_count} ${ledWord(zone.led_count)}, fixed.`;
  const named = zone && zone.name && zone.name !== device.name ? `${device.name}, ${zone.name}` : device.name;
  return `${named}. Made by ${device.vendor}${address ? `, at ${address}` : ""}. ${lit}${size}`;
}

/** The nearest ancestor that scrolls, else the page. */
function scrollerOf(el: Element): Element {
  for (let at = el.parentElement; at; at = at.parentElement) {
    const { overflowY } = getComputedStyle(at);
    if ((overflowY === "auto" || overflowY === "scroll") && at.scrollHeight > at.clientHeight) return at;
  }
  return document.scrollingElement ?? document.documentElement;
}

/** The pad the stick rings are on (`crates/canvas-adapters/src/eightbitdo_ultimate2`). */
const RING_PAD_ID = "eightbitdo-ultimate-2:2dc8";

/**
 * Why the controller's stick rings cannot be set, when its pad has no saved profile (#1089). A
 * plain read of the peripheral: the pad itself is not asked.
 */
function NoProfileNote() {
  const [why, setWhy] = useState<string | null>(null);
  useEffect(() => {
    let gone = false;
    api.peripheral(RING_PAD_ID).then(
      (detail) => {
        const problem = detail.problem ?? "";
        // A pad in DInput mode takes no ring write either (#1205).
        if (!gone && (problem.startsWith(NO_PROFILE_PROBLEM) || problem.startsWith(DINPUT_CANNOT_SAVE))) setWhy(problem);
      },
      // Nothing to add when the peripheral cannot be asked: the row's own status stands.
      () => {},
    );
    return () => {
      gone = true;
    };
  }, []);
  return why && <p className={s.facts}>{why}</p>;
}

export function DevicesView() {
  const devices = useSnap((s) => s.devices);
  const devicesError = useSnap((s) => s.devicesError);
  const lights = useSnap((s) => s.lights);
  const lightsError = useSnap((s) => s.lightsError);
  // Every resizable header and what is plugged into it (0.15.0). A header with several parts is
  // one of these, with a row for each device under it.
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
  // Untested drivers whose device is present (#1168). Empty until a shipped driver matches.
  const [untestedDrivers, setUntestedDrivers] = useState<UntestedDriverInfo[]>([]);
  const driversRead = useRef(0);
  const readDrivers = useCallback(() => {
    const n = ++driversRead.current;
    api
      .drivers()
      .then((res) => {
        if (driversRead.current === n) setUntestedDrivers(res.drivers);
      })
      .catch(() => {
        // Leave empty when an older daemon does not expose `/api/v1/drivers`.
      });
  }, []);
  // Read again when the list changes: a driver's device that was unplugged or came back (#1168).
  const deviceIds = (devices ?? []).map((d) => d.id).join("\n");
  useEffect(() => {
    const reads = driversRead;
    readDrivers();
    return () => {
      reads.current++;
    };
  }, [readDrivers, deviceIds]);
  const onDriverChanged = useCallback((updated: UntestedDriverInfo) => {
    setUntestedDrivers((cur) => cur.map((d) => (d.id === updated.id ? updated : d)));
    void retryDevices();
    readDrivers();
  }, [readDrivers]);
  // Every light's id: the set that goes white while a white-balance panel is comparing.
  const allLights = (lights ?? []).map((l) => l.light.id);
  const [wbDrafts, setWbDrafts] = useState<Record<string, WhiteBalance>>({});
  const [wbError, setWbError] = useState<Failure | null>(null);
  // Devices whose last white-balance write failed: their row says so until one lands.
  const [wbFailed, setWbFailed] = useState<Readonly<Record<string, Failure>>>({});
  const onWbFailed = useCallback((deviceId: string, failure: Failure | null) => {
    setWbFailed((cur) => {
      if (!failure && !(deviceId in cur)) return cur;
      const next = { ...cur };
      if (failure) next[deviceId] = failure;
      else delete next[deviceId];
      return next;
    });
  }, []);
  // The one row whose Details are open, if any.
  const [openKey, setOpenKey] = useState<string | null>(null);
  // The row whose Details are on their way out: they stay, inert, until the motion ends.
  const [closing, setClosing] = useState<string | null>(null);
  // Below this the top bar has no room for the page's keys, and they sit above the list.
  const narrow = useMediaQuery("(max-width: 1179px)");
  // A longer Undo label than this pushes the page's context out of the bar, and the list with it.
  const roomy = useMediaQuery("(min-width: 1440px)");
  const wide = useMediaQuery("(min-width: 1600px)");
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
    if (openKey === null) return;
    return cancelLive;
  }, [openKey, cancelLive]);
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
      onWbFailed(deviceId, null);
      return true;
    } catch (e) {
      // The control goes back to the value the daemon has: nothing fails silently.
      setWbDrafts((d) => {
        const next = { ...d };
        delete next[deviceId];
        return next;
      });
      onWbFailed(deviceId, caught(e));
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
      onWbFailed(deviceId, null);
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
      onWbFailed(deviceId, caught(e));
    }
  };

  // The last failed edit of each light: its row says Not saved, its Details say why.
  const [failed, setFailed] = useState<Readonly<Record<string, Failure>>>({});
  const onFailed = useCallback((lightId: string, failure: Failure | null) => {
    setFailed((cur) => {
      if (!failure && !(lightId in cur)) return cur;
      const next = { ...cur };
      if (failure) next[lightId] = failure;
      else delete next[lightId];
      return next;
    });
  }, []);
  // A device on a header is read from the chains as well as the lights.
  const reread = useCallback(async (lightId: string) => {
    const onHeader = getSnap().chains?.some((c) => c.parts.some((p) => p.light.id === lightId));
    await Promise.all(onHeader ? [refreshLights(), refreshChains()] : [refreshLights()]);
  }, []);
  const patchLight = useCallback(
    async (lightId: string, patch: LightPatch) => {
      onFailed(lightId, null);
      try {
        await api.lights.patch(lightId, patch);
        await reread(lightId);
        return true;
      } catch (e) {
        onFailed(lightId, caught(e));
        return false;
      }
    },
    [onFailed, reread],
  );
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
    // A write that failed took nothing back: its step returns, so it can be pressed again.
    const putBack = () =>
      setHistory((h) => (h.future.length > 0 ? redoStep(h) : recordStep(h, [...h.draft, step])));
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
          onFailed(step.lightId, caught(e));
          putBack();
          throw e;
        }
        onFailed(step.lightId, null);
        await reread(step.lightId);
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
      try {
        setWhiteBalances(await api.putWhiteBalance(step.deviceId, step.before));
      } catch (e) {
        onWbFailed(step.deviceId, caught(e));
        putBack();
        throw e;
      }
      onWbFailed(step.deviceId, null);
    } catch (e) {
      notify(toastText(e), "warn");
    } finally {
      undoing.current = false;
    }
  }, [history, lights, whiteBalances, devices, onFailed, onWbFailed, reread]);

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
  // A Blink: the whole light (or LED 1) in the room's only light, until the daemon's watchdog.
  const [blinking, setBlinking] = useState<string | null>(null);
  // Every press is numbered: only the newest one's answer counts, and white on the lights gives way.
  const [blinks, setBlinks] = useState(0);
  const press = useRef(0);
  const [blinkFailed, setBlinkFailed] = useState<{ key: string; error: Failure } | null>(null);
  const blinkTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(
    () => () => {
      if (blinkTimer.current !== null) clearTimeout(blinkTimer.current);
    },
    [],
  );
  const identify = useCallback((lightId: string, deviceId: string, request: IdentifyRequest) => {
    if (blinkTimer.current !== null) clearTimeout(blinkTimer.current);
    const mine = ++press.current;
    setBlinks(mine);
    setBlinkFailed(null);
    setBlinking(lightId);
    blinkTimer.current = setTimeout(() => setBlinking(null), BLINK_MS);
    void api.identify(deviceId, request).catch((e: unknown) => {
      // An older press that failed says nothing about the Blink running now.
      if (mine !== press.current) return;
      setBlinking(null);
      setBlinkFailed({ key: lightId, error: caught(e) });
    });
  }, []);
  const whiteTookOver = useCallback(() => {
    press.current += 1;
    setBlinking(null);
    setBlinkFailed(null);
  }, []);
  // Identify addresses a LED of the zone; a light's own count starts at its slice.
  const blink = (view: LightView) =>
    identify(view.light.id, view.light.device_id, {
      zone: view.light.zone_index,
      led: identifyLed(view.light.leds, 0),
      count: view.led_count,
      stop: false,
    });
  const blinkLed = (view: LightView, led: number) =>
    noBlinkReason(view.light.device_id) === null &&
    identify(view.light.id, view.light.device_id, {
      zone: view.light.zone_index,
      led: identifyLed(view.light.leds, led),
      count: 1,
      stop: false,
    });

  // The setup over the page, and the key that asked for it: closing gives the focus back.
  const [setup, setSetup] = useState<{ deviceId: string; zoneIndex: number; key: string } | null>(null);
  const opener = useRef<HTMLElement | null>(null);
  const openSetup = (deviceId: string, zoneIndex: number, key: string, from: HTMLElement) => {
    opener.current = from;
    setSetup({ deviceId, zoneIndex, key });
  };
  const asked = useRef<string | null>(null);
  useEffect(() => {
    if (setup) {
      asked.current = setup.key;
      return;
    }
    const key = asked.current;
    if (key === null) return;
    asked.current = null;
    if (opener.current?.isConnected) opener.current.focus();
    else document.querySelector<HTMLElement>(`[data-details="${CSS.escape(key)}"]`)?.focus();
  }, [setup]);
  const closeSetup = useCallback(() => setSetup(null), []);
  const setupChain = setup && chains?.find((c) => c.device_id === setup.deviceId && c.zone_index === setup.zoneIndex);
  // A header that left the list takes its setup with it: coming back, it must not reopen by
  // itself and take the lights.
  if (setup && chains && !setupChain) setSetup(null);

  // Opening one panel closes another; the pressed row stays where it was on screen.
  const anchor = useRef<{ el: Element; top: number } | null>(null);
  const show = useCallback(
    (next: string | null) => {
      setClosing(openKey !== null && openKey !== next && !motionOffNow() ? openKey : null);
      setOpenKey(next);
    },
    [openKey],
  );
  const toggle = (key: string, from: Element) => {
    const el = from.closest("[data-row]") ?? from;
    anchor.current = { el, top: el.getBoundingClientRect().top };
    show(openKey === key ? null : key);
  };
  useLayoutEffect(() => {
    const at = anchor.current;
    anchor.current = null;
    if (!at) return;
    const scroller = scrollerOf(at.el);
    const hold = () => {
      const moved = at.el.getBoundingClientRect().top - at.top;
      if (moved !== 0) scroller.scrollTop += moved;
    };
    hold();
    const still = motionOffNow();
    // A panel above that is closing takes its room away frame by frame: the row is held in each.
    let frame = 0;
    const until = performance.now() + readCssMs("--dur-enter", 200) + 100;
    const follow = () => {
      hold();
      if (performance.now() < until) frame = requestAnimationFrame(follow);
    };
    if (!still) frame = requestAnimationFrame(follow);
    const stop = () => cancelAnimationFrame(frame);
    if (openKey === null) return stop;
    const row = document.querySelector(`[data-row="${CSS.escape(openKey)}"]`);
    const panel = document.querySelector<HTMLElement>('.rd-dev-list [role="region"]');
    if (!row || !panel) return stop;
    const reveal = () => {
      const page = scroller === document.scrollingElement || scroller === document.documentElement;
      const rect = scroller.getBoundingClientRect();
      // On a phone the page scrolls, and the dock of views lies over its foot.
      const dock = document.querySelector("nav.rail")?.getBoundingClientRect().top ?? 0;
      const bottom = dock > window.innerHeight / 2 ? dock : window.innerHeight;
      // On a phone the top bar stays over the page's head.
      const bar = document.querySelector(".strip-inner")?.getBoundingClientRect().bottom ?? 0;
      const view = page ? { top: Math.max(0, bar), bottom } : { top: rect.top, bottom: rect.bottom };
      const by = revealBy(row.getBoundingClientRect(), panel.getBoundingClientRect().bottom, view);
      if (by !== 0) scroller.scrollBy({ top: by, behavior: still ? "auto" : "smooth" });
    };
    if (still) return reveal();
    // The panel grows as it opens: it has its foot, and the list its new length, once it is done.
    // An animation inside the panel ends on its own time.
    const ended = (event: Event) => {
      if (event.target !== panel) return;
      panel.removeEventListener("animationend", ended);
      stop();
      hold();
      reveal();
    };
    panel.addEventListener("animationend", ended);
    return () => {
      stop();
      panel.removeEventListener("animationend", ended);
    };
  }, [openKey]);
  const close = useCallback(() => {
    if (openKey === null) return;
    const key = document.querySelector<HTMLElement>(`[data-details="${CSS.escape(openKey)}"]`);
    show(null);
    key?.focus();
  }, [openKey, show]);
  useEffect(() => {
    if (openKey === null) return;
    const onKey = (event: KeyboardEvent) => {
      // A field that used Escape, or a window over the page, keeps the key for itself.
      if (event.key !== "Escape" || event.defaultPrevented || document.querySelector('[role="dialog"]')) return;
      event.preventDefault();
      close();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [openKey, close]);

  const groups = useMemo(
    () =>
      deviceRows({
        devices: inOrder(order, devices ?? []),
        lights,
        chains,
        notSaved: new Set(Object.keys(failed)),
        notSavedDevices: new Set(Object.keys(wbFailed)),
        blinking: new Set(blinking === null ? [] : [blinking]),
        cameBack,
      }),
    [order, devices, lights, chains, failed, wbFailed, blinking, cameBack],
  );

  // How many devices are there, and how many of them are lit: the strip says it in one line.
  const connectedCount = devices?.filter((d) => d.connected).length ?? 0;
  const litCount = (devices ?? [])
    .filter((d) => d.connected)
    .reduce((sum, d) => sum + d.zones.reduce((s, z) => s + z.led_count, 0), 0);

  const loadState =
    devices === null
      ? devicesError && !retrying
        ? "error"
        : "loading"
      : devices.length === 0
        ? // A rescan is running: the empty answer is the old one, so the frame waits.
          retrying
          ? "loading"
          : "empty"
        : "ready";
  // The page's two keys: in the top bar, or above the list where the bar has no room. An empty or
  // failed page has the checklist key in its middle, so it is nowhere else.
  // A retry from an empty or failed page keeps its frame where it was: the keys come with the list.
  const retryingBlank = loadState === "loading" && retrying;
  const pageKeys = (loadState === "ready" || (loadState === "loading" && !retryingBlank)) && (
    <>
      {lastStep && (
        <KeepFocus>
        <Button
          size="sm"
          variant="ghost"
          icon={<ArrowUUpLeft size={14} />}
          aria-label={`Undo ${lastStep.label}`}
          onClick={() => void takeBack()}
        >
          {!narrow && lastStep.label.length + 5 <= (wide ? 36 : roomy ? 24 : 0) ? `Undo ${lastStep.label}` : "Undo"}
        </Button>
        </KeepFocus>
      )}
      <MissingDeviceKey />
    </>
  );

  // The list is on screen but the last read failed: the rows stay and the page says they may be
  // old. Under 1180 the note stands at the screen's foot, so it takes no room while empty and
  // moves no row when it fills.
  // When only the lights list failed (#920 A-213), the same line says so, and why Blink is gone.
  const staleSlot = narrow ? s.staleFoot : undefined;
  const stale =
    lightsError !== null && !devicesError ? (
      <StaleNotice
        key="lights"
        className={staleSlot}
        area="lights"
        message={
          lights === null
            ? "The lights could not be read, so Blink may be missing."
            : "The lights may be out of date: the last read failed."
        }
        error={lightsError}
        everyMs={SLOW_POLL_MS}
        onRetry={() => void retryLights()}
        direct
      />
    ) : (
      <StaleNotice
        key="devices"
        className={staleSlot}
        area="devices"
        message="The list may be out of date: the last read failed."
        error={devices !== null ? devicesError : null}
        everyMs={SLOW_POLL_MS}
        onRetry={() => void retryDevices()}
        direct
      />
    );

  return (
    <div className="rd-page rd-devices">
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

      {pageKeys && (narrow ? <div className={s.pageKeys}>{pageKeys}</div> : <PageActions>{pageKeys}</PageActions>)}

      {!narrow && stale}
      {openrgb === "down" && openrgbFault && !openrgbFault.dismissed && (
        <FaultNote
          parts={openrgbFault}
          tone="down"
          action={<DismissFault busy={dismissing} onDismiss={() => void dismiss()} />}
        />
      )}
      {dismissError && (
        <ErrorState compact error={dismissError} context="The note was not dismissed:" next="Press Dismiss again." />
      )}
      {openrgb === "down" && !openrgbFault && (
        <p className="rule rule-warn">OpenRGB is not connected.</p>
      )}
      {openrgb === "connecting" && <p className="rule rule-warn">Connecting to OpenRGB…</p>}

      <LoadFrame
        className="load-list"
        state={loadState}
        shape={
          // A known zero is a known zero: a machine with no devices has none, so the
          // placeholder draws no card. Only a number that is not known at all falls through
          // to the next one.
          <DeviceListShape cards={retrying ? total || listed || counted || 3 : (total ?? listed ?? (counted > 0 ? counted : 3))} />
        }
        label="Looking for devices"
        error={
          <ErrorPanel
            title="The devices could not be read"
            summary="canvas-rgb could not read the devices. Try the read again."
            error={devicesError}
            onRetry={() => void retryDevices()}
            keys={<MissingDeviceKey />}
          />
        }
        empty={
          <Panel>
            <div className={s.center}>
              <span className={s.lamps} data-unlit="" aria-hidden="true">
                <span className={s.bar} />
              </span>
              <h2>No device found</h2>
              <p>
                {openrgb === "connected" ? "OpenRGB is running and reports no lights." : "There are no lights to show."} The
                checklist says what to fix; then try again.
              </p>
              <div className={s.keys}>
                <MissingDeviceKey variant="primary" />
                <Button size="sm" icon={<ArrowClockwise size={16} />} busy={retrying} onClick={() => void retryDevices()}>
                  Try again
                </Button>
              </div>
            </div>
          </Panel>
        }
      >
        <div className={`rd-dev-list panel ${s.list}`}>
          {untestedDrivers
            .filter((driver) => !(devices ?? []).some((d) => driverMatchesDevice(driver, d)))
            .map((driver) => (
              <section key={`untested:${driver.id}`} className="rd-dev" aria-label={driver.name}>
                <UntestedDriverBlock driver={driver} onChanged={onDriverChanged} />
              </section>
            ))}
          {groups.map(({ device: d, rows }) => {
            const head = rows[0]!;
            const only = d.zones.length === 1 ? d.zones[0]! : null;
            const chainOf = (zoneIndex: number) =>
              chains?.find((c) => c.device_id === d.id && c.zone_index === zoneIndex);
            const lightOf = (zoneIndex: number) =>
              lights?.find((l) => l.light.device_id === d.id && l.light.zone_index === zoneIndex);
            const wbShown = wbDrafts[d.id] ?? whiteBalances?.devices[d.id] ?? NEUTRAL;

            /** One row and its Details. `zone` is null for the row of a board or of no zones. */
            const rowOf = (row: DeviceRow, zone: ZoneInfo | null) => {
              const isPart = row.type === "part";
              // The header this row is, or the one its device is on.
              const chain = zone ? chainOf(zone.index) : undefined;
              const header = isPart ? undefined : chain;
              const at = isPart ? (chain?.parts.findIndex((p) => p.light.id === row.lightId) ?? -1) : -1;
              const view = isPart ? chain?.parts[at] : zone && !chain ? lightOf(zone.index) : undefined;
              const own = row.depth === 0;
              const open = openKey === row.key;
              const ring = view?.light.arrangement === "ring";
              // A whole device keeps its own icon at any layout (#936 A-303): the fan mark is for a
              // header part laid out as a ring, so a keyboard set to Ring still reads as a keyboard.
              const Glyph = !own && header ? Plugs : isPart && ring ? Fan : KIND_ICON[d.kind];
              const tone = isPart ? (ring ? "--a3" : "--a1") : !own && header ? "--a2" : KIND_TONE[d.kind];
              const drawn: ZoneInfo | null =
                isPart && view && zone
                  ? { ...zone, name: view.label, kind: { type: "linear" }, led_count: view.led_count }
                  : zone;
              const cells = (
                <RowCells
                  row={row}
                  tone={tone}
                  Glyph={Glyph}
                  chip={isPart ? PART_COLOURS[at % PART_COLOURS.length] : undefined}
                  lamps={
                    drawn && (
                      <LampWindow
                        zone={drawn}
                        leds={drawn.led_count}
                        ring={ring}
                        lit={d.connected}
                        empty={header?.state === "empty"}
                        pulse={row.status === "blinking"}
                      />
                    )
                  }
                />
              );
              const more = (
                <Button
                  size="sm"
                  variant="ghost"
                  className={s.more}
                  aria-expanded={open}
                  aria-label={`Details for ${row.name}`}
                  data-details={row.key}
                  onClick={(e) => toggle(row.key, e.currentTarget)}
                >
                  <span>Details</span>
                  <CaretDown size={14} weight="bold" className={s.chevron} aria-hidden="true" />
                </Button>
              );
              const rowProps = {
                className: `rd-dev-row ${s.row}`,
                "data-row": row.key,
                "data-depth": row.depth,
                "data-open": open,
                "data-lamps": zone ? "yes" : "none",
                "data-act": d.zones.length === 0 ? "look" : undefined,
                // The row body opens Details too, for a pointer; the key is the keyboard's way.
                onClick: (e: MouseEvent<HTMLElement>) => {
                  const hit = (e.target as Element).closest("button, input, a, [role=slider], [role=switch]");
                  if (!hit) toggle(row.key, e.currentTarget);
                },
              };
              const lit = d.connected && drawn !== null && drawn.led_count > 0;
              const blinkRow = (
                <Button
                  key="blink"
                  size="sm"
                  icon={<Lightbulb size={14} />}
                  aria-label={`Blink ${row.name}`}
                  disabled={!lit || noBlinkReason(d.id) !== null}
                  onClick={() => {
                    if (view) blink(view);
                    // A header: every LED on it.
                    else if (zone) identify(row.key, d.id, { zone: zone.index, led: 0, count: zone.led_count, stop: false });
                  }}
                >
                  Blink
                </Button>
              );
              const setUpKey = (words: string) =>
                header && (
                  <Button
                    key="setup"
                    size="sm"
                    aria-expanded={setup?.key === row.key}
                    aria-label={`${words} ${header.zone_name}`}
                    onClick={(e) => openSetup(d.id, header.zone_index, row.key, e.currentTarget)}
                  >
                    {words}
                  </Button>
                );
              const shut = !open && closing === row.key;
              const panel = (open || shut) && (
                <div
                  className={s.open}
                  style={{ "--tone": `var(${tone})` } as CSSProperties}
                  role={shut ? undefined : "region"}
                  aria-label={shut ? undefined : `Details for ${row.name}`}
                  aria-hidden={shut || undefined}
                  inert={shut}
                  data-closing={shut || undefined}
                  onAnimationEnd={(e) => {
                    if (shut && e.target === e.currentTarget) setClosing(null);
                  }}
                >
                  <div className={s.openClip}>
                  <div className={s.openInner}>
                    {!d.connected && (
                      <p className={s.facts}>
                        Not answering. Check it is plugged in; the app looks again every {SLOW_POLL_MS / 1000} seconds.
                      </p>
                    )}
                    {noBlinkReason(d.id) && <p className={s.facts}>{noBlinkReason(d.id)}</p>}
                    {d.id.startsWith("ring:") && <NoProfileNote />}
                    {d.zones.length === 0 && (
                      <p className={s.facts}>OpenRGB lists this device but no zones for it yet. Look again once it is lit.</p>
                    )}
                    <div className={s.grid}>
                      {view && zone && (
                        <LightDetails
                          view={view}
                          zone={zone}
                          part={isPart}
                          title={row.title}
                          error={failed[view.light.id] ?? null}
                          patch={patchLight}
                          onClose={close}
                          onBlinkFirst={(led) => blinkLed(view, led)}
                          onFirstLed={(led, before) => {
                            void patchLight(view.light.id, { first_led: led }).then((landed) => {
                              if (!landed) return;
                              // A press that moved nothing (Home at LED 1) is no step.
                              if (led !== before) {
                                onRecord({
                                  kind: "led",
                                  deviceId: d.id,
                                  lightId: view.light.id,
                                  name: row.name,
                                  label: `LED 1 on ${row.name}`,
                                  before,
                                  after: led,
                                });
                              }
                              blinkLed(view, led);
                            });
                          }}
                        />
                      )}
                      {header && header.state !== "empty" && (
                        <div className={s.block}>
                          <h3>ARGB header</h3>
                          {header.state === "set_up" ? (
                            <div className={s.keys}>{setUpKey("Set up again")}</div>
                          ) : (
                            <>
                              <p>Blink lights everything plugged into it.</p>
                              <div className={s.keys}>{blinkRow}</div>
                            </>
                          )}
                        </div>
                      )}
                      {own && (
                        <WhiteBalanceBlock
                          device={d}
                          name={head.name}
                          shown={wbShown}
                          saved={whiteBalances?.devices[d.id] ?? NEUTRAL}
                          known={whiteBalances !== null}
                          allLights={allLights}
                          onDraft={wbDraft}
                          onLive={wbLive}
                          onPut={wbPut}
                          onRecord={onRecord}
                          onReset={wbReset}
                          onRetry={retryWb}
                          blinks={blinks}
                          onWhite={whiteTookOver}
                          closing={shut}
                          error={wbFailed[d.id] ?? (whiteBalances === null ? wbError : null)}
                        />
                      )}
                    </div>
                    <p className={s.facts}>
                      {isPart && view && zone
                        ? `On ${zone.name}. ${view.led_count} ${ledWord(view.led_count)}.`
                        : factsOf(d, zone)}
                    </p>
                  </div>
                  </div>
                </div>
              );

              return (
                <>
                  <div {...rowProps}>
                    {cells}
                    <span className={s.status}>
                      <RowState row={row} />
                    </span>
                    <span className={s.act}>
                      {d.zones.length === 0 ? (
                        <Button
                          size="sm"
                          icon={<ArrowClockwise size={14} />}
                          busy={retrying}
                          onClick={() => void retryDevices()}
                        >
                          Look again
                        </Button>
                      ) : header && header.state !== "set_up" ? (
                        setUpKey("Set up")
                      ) : header || view ? (
                        blinkRow
                      ) : null}
                    </span>
                    {more}
                  </div>
                  {blinkFailed && blinkFailed.key === (view?.light.id ?? row.key) && (
                    <ErrorState compact error={blinkFailed.error} context="The light did not blink:" />
                  )}
                  {panel}
                </>
              );
            };

            /** A zone's row, and the devices on it when it is a set-up header. */
            const zoneOf = (row: DeviceRow, zone: ZoneInfo) => {
              const chain = chainOf(zone.index);
              if (!chain) return rowOf(row, zone);
              const parts = rows.filter((r) => r.type === "part" && r.zoneIndex === zone.index);
              return (
                <div
                  role="group"
                  aria-label={`${chain.device_name} ${chain.zone_name}`}
                  data-testid="chain-row"
                  data-state={chain.state}
                >
                  {rowOf(row, zone)}
                  {parts.length > 0 && (
                    <ul className={s.parts} aria-label={`Devices on ${chain.zone_name}`}>
                      {parts.map((part) => (
                        <li key={part.key} data-testid="chain-part">
                          {rowOf(part, zone)}
                        </li>
                      ))}
                    </ul>
                  )}
                </div>
              );
            };

            return (
              <section key={d.id} className="rd-dev" aria-label={head.name} data-testid="device-card">
                {only ? (
                  zoneOf(head, only)
                ) : (
                  <>
                    {rowOf(head, null)}
                    {d.zones.map((z) => (
                      <Fragment key={z.index}>
                        {zoneOf(rows.find((r) => r.depth === 1 && r.zoneIndex === z.index)!, z)}
                      </Fragment>
                    ))}
                  </>
                )}
                {untestedDrivers
                  .filter((driver) => driverMatchesDevice(driver, d))
                  .map((driver) => (
                    <UntestedDriverBlock
                      key={driver.id}
                      driver={driver}
                      embedded
                      onChanged={onDriverChanged}
                    />
                  ))}
              </section>
            );
          })}
        </div>
      </LoadFrame>
      {loadState === "empty" && untestedDrivers.length > 0 && (
        <div className={`panel ${s.list}`}>
          {untestedDrivers.map((driver) => (
            <UntestedDriverBlock key={driver.id} driver={driver} onChanged={onDriverChanged} />
          ))}
        </div>
      )}
      {narrow && stale}
      {setupChain && <ChainOverlay chain={setupChain} onClose={closeSetup} />}
    </div>
  );
}
