// The editor's one shared snapshot: daemon status, fans, devices, effects, scenes and settings,
// plus the last 60 one-second RPM samples per fan header. Polling runs only while
// the document is visible (status and fans every 1 s; the rest every 4 s), and an
// `canvas://state-changed` event refetches everything.

import { useEffect, useRef, useSyncExternalStore } from "react";
import { api } from "@/lib/endpoints";
import { ApiFailure, daemonFault, messageOf, type DaemonFault } from "@/lib/errors";
import { canUpdate, getUpdateState, onStateChanged, onUpdateState } from "@/lib/host";
import { setDemoUpdateListener } from "@/lib/demoUpdate";
import type { Status } from "@/proto/Status";
import type { FansStatus } from "@/proto/FansStatus";
import type { DeviceInfo } from "@/proto/DeviceInfo";
import type { EffectSummary } from "@/proto/EffectSummary";
import type { FailedEffect } from "@/proto/FailedEffect";
import type { LightView } from "@/proto/LightView";
import type { ChainView } from "@/proto/ChainView";
import type { ScenesResponse } from "@/proto/ScenesResponse";
import type { Settings } from "@/proto/Settings";
import type { DisplayStatus } from "@/proto/DisplayStatus";
import type { UpdateState } from "@/proto/UpdateState";
import type { Pattern } from "@/proto/Pattern";

export const RPM_HISTORY = 60;

/**
 * How long the editor waits before it tries the daemon again after the daemon refused it.
 * A daemon that is down does not need to be asked every second.
 */
export const DOWN_RETRY_MS = 5000;
/** The beats of the sync loop: status and fans on the fast one, every other area on the slow one. */
export const FAST_POLL_MS = 1000;
export const SLOW_POLL_MS = 4000;

/** When the daemon last refused to answer, 0 when it is answering. */
let lastStatusFailureAt = 0;

/** When the last fans read landed, 0 before the first. The RPM history is one slot per poll
 * (#279), so a long absence (a hidden window, the daemon away) is drawn as the empty slots it
 * spans instead of joining old readings to new ones as if a minute apart (A-266). */
let lastFansAt = 0;

/** Failed status reads in a row. One blip keeps the last status on screen; a second one drops it. */
let statusFailures = 0;

/**
 * The daemon answered 404 for the scene routes: it is older than the scenes. Asking again
 * every four seconds would only get the same answer, so the poll stops until the daemon's
 * version changes (the daemon was replaced or updated) or it answers a status read again after
 * a failed one (it was restarted).
 */
let scenesUnsupported = false;

/** The daemon answered 404 for the light routes: it is older than the lights. Same rule. */
let lightsUnsupported = false;

/** The daemon answered 404 for the chain routes: it is older than the chains. Same rule. */
let chainsUnsupported = false;

/** The daemon's version the last time it answered. */
let daemonVersion = "";

/**
 * The frame count the daemon last reported. It counts frames since start and never goes back
 * within one process (it stops while parked), so a smaller count is a daemon that restarted.
 */
let lastFrames: number | null = null;

/**
 * When the daemon was last tried and when the next try is due. The daemon-down page shows it,
 * so the page can say something new instead of repeating its own heading.
 */
export function statusRetry(): { lastTryAt: number; nextTryInMs: number } {
  if (!lastStatusFailureAt) return { lastTryAt: 0, nextTryInMs: 0 };
  return {
    lastTryAt: lastStatusFailureAt,
    nextTryInMs: Math.max(0, lastStatusFailureAt + DOWN_RETRY_MS - Date.now()),
  };
}

export interface Snap {
  status: Status | null;
  statusError: string | null;
  /**
   * Why the last status read failed: canvas-rgb not answering at all, or canvas-rgb
   * answering and saying its render engine is not answering (#241). `null` when the
   * last read worked. The page says the one it is, and shows the daemon's own words.
   */
  statusFault: DaemonFault | null;
  fans: FansStatus | null;
  fansError: string | null;
  devices: DeviceInfo[] | null;
  devicesError: string | null;
  /** How many devices the daemon listed the last time it answered, connected or not. The status
   * route knows only the connected ones, so this is the total the placeholder draws. */
  devicesTotal: number | null;
  effects: EffectSummary[] | null;
  effectsError: string | null;
  /** The user effect files that did not load (a parse error or a load timeout). */
  effectsFailed: FailedEffect[];
  /** Every saved pattern, whole: the editor draws one from its colours (0.16.0). */
  patterns: Pattern[] | null;
  patternsError: string | null;
  /** Every scene, the active one's id and how its groups are doing (0.14.0). */
  scenes: ScenesResponse | null;
  scenesError: string | null;
  /** Every light the daemon keeps, with what the editor shows beside it. */
  lights: LightView[] | null;
  lightsError: string | null;
  /** Every resizable header and what is plugged into it (0.15.0). Null until the daemon answers. */
  chains: ChainView[] | null;
  chainsError: string | null;
  settings: Settings | null;
  settingsError: string | null;
  displays: DisplayStatus[] | null;
  displaysError: string | null;
  displaysUnsupported: boolean;
  /** Per header, one slot per poll: the RPM, or null where the chip gave no reading. */
  rpm: Record<string, (number | null)[]>;
  /** The tray's update state. Null until the tray has answered, and in a browser with no fixture. */
  update: UpdateState | null;
  /** The areas with a load in flight after a Try again: the frame shows its placeholder while one
   * is asked for, and the button cannot be pressed twice. */
  pending: readonly string[];
}

let snap: Snap = {
  status: null,
  statusError: null,
  statusFault: null,
  fans: null,
  fansError: null,
  devices: null,
  devicesError: null,
  devicesTotal: null,
  effects: null,
  effectsError: null,
  effectsFailed: [],
  patterns: null,
  patternsError: null,
  scenes: null,
  scenesError: null,
  lights: null,
  lightsError: null,
  chains: null,
  chainsError: null,
  settings: null,
  settingsError: null,
  displays: null,
  displaysError: null,
  displaysUnsupported: false,
  rpm: {},
  update: null,
  pending: [],
};

const listeners = new Set<() => void>();

export function getSnap(): Snap {
  return snap;
}

/**
 * True when the daemon has stopped answering: the status read failed and no status is held.
 * One missed poll sets `statusError` but keeps the last status (see `refreshStatus`), so a
 * single miss is not this: the values on screen hold until the second miss drops the status.
 * Every reading that would otherwise look current is blanked from this one answer (#919).
 */
export function serviceDown(s: Snap): boolean {
  return s.status === null && s.statusError !== null;
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export function patchSnap(partial: Partial<Snap>): void {
  snap = { ...snap, ...partial };
  for (const l of listeners) l();
}

/**
 * Runs `onReturn` once each time the service answers again after not answering: the status
 * error going from set to clear (#928). A preview or draft that failed while the service was
 * away sends again from here, by itself, instead of staying failed until the next edit.
 */
export function useServiceReturn(onReturn: () => void): void {
  const statusError = useSnap((s) => s.statusError);
  const wereDown = useRef(statusError !== null);
  const latest = useRef(onReturn);
  useEffect(() => {
    latest.current = onReturn;
  });
  useEffect(() => {
    if (wereDown.current && statusError === null) latest.current();
    wereDown.current = statusError !== null;
  }, [statusError]);
}

/** Reads one field of the snapshot. Selectors must return existing references, not new objects. */
export function useSnap<T>(select: (s: Snap) => T): T {
  return useSyncExternalStore(
    subscribe,
    () => select(snap),
    () => select(snap),
  );
}

// ---- refreshers ----

/**
 * The areas with a load in flight after a Try again. The frame shows its placeholder while one
 * runs, so the error panel (and its button) is gone and a second press cannot start a second
 * load.
 */
let pendingAreas: string[] = [];

/**
 * The request each pending area is waiting for. The area is free again when that request has
 * settled: a request that never answers would leave the area pending for good, with no error
 * and no way to try again.
 */
const pendingRequest = new Map<string, number>();

/**
 * The number of the last request per area. It numbers the requests, so the pending marker can
 * tell which one the area is waiting for.
 */
const requests = new Map<string, number>();

/**
 * The number of the last answer that landed per area. An answer is dropped only when a NEWER
 * one has already landed: an answer that is slower than the poll must still reach the page,
 * even when a newer request is already on its way.
 */
const answered = new Map<string, number>();

/** Starts a request for an area and returns its number. */
function beginRequest(area: string): number {
  const n = (requests.get(area) ?? 0) + 1;
  requests.set(area, n);
  return n;
}

/**
 * True when this answer is not older than the one that landed last. The newest request on its
 * way does not count: only an answer that has already landed does.
 */
function isNewest(area: string, n: number): boolean {
  const last = answered.get(area);
  return last === undefined || n >= last;
}

/** Records that an answer landed: an older answer that arrives after it is dropped. */
function markAnswered(area: string, n: number): void {
  const last = answered.get(area);
  if (last === undefined || n > last) answered.set(area, n);
}

/** Marks an area as in flight, or not. */
function markPending(area: string, on: boolean): void {
  pendingAreas = on
    ? pendingAreas.includes(area)
      ? pendingAreas
      : [...pendingAreas, area]
    : pendingAreas.filter((a) => a !== area);
  patchSnap({ pending: pendingAreas });
}

/**
 * Runs a load the reader asked for again. The area is marked as in flight while it runs, so the
 * frame goes back to its placeholder and the button cannot be pressed twice. The area is free
 * again when the request it asked for has settled.
 */
async function retryArea(area: string, work: (n: number) => Promise<void>): Promise<void> {
  if (pendingAreas.includes(area)) return;
  const n = beginRequest(area);
  pendingRequest.set(area, n);
  markPending(area, true);
  try {
    await work(n);
  } finally {
    // The newest request for the area has settled: the frame may show its content again, and
    // the button comes back with it.
    if (pendingRequest.get(area) === n) {
      pendingRequest.delete(area);
      markPending(area, false);
    }
  }
}

export async function refreshStatus(n?: number): Promise<void> {
  const req = n ?? beginRequest("status");
  try {
    const status = await api.status();
    if (!isNewest("status", req)) return;
    markAnswered("status", req);
    patchSnap({ status, statusError: null, statusFault: null });
    // A read that answers after a failed one is a daemon that came back. A rebuilt dev daemon keeps
    // its version, so the version alone would leave it dark until a Try again.
    const cameBack = statusFailures > 0;
    lastStatusFailureAt = 0;
    statusFailures = 0;
    // A daemon restarted inside one poll gap answers every read and keeps its version, so neither
    // the version nor a failed read shows it: its frame count starts again from zero.
    const frames = typeof status.frames_rendered === "number" ? status.frames_rendered : null;
    const restarted = frames !== null && lastFrames !== null && frames < lastFrames;
    if (frames !== null) lastFrames = frames;
    // A daemon that changed, came back or restarted is a daemon that may have the scene routes now.
    if (cameBack || restarted || status.version !== daemonVersion) {
      daemonVersion = status.version;
      scenesUnsupported = false;
      lightsUnsupported = false;
      chainsUnsupported = false;
    }
  } catch (e) {
    if (!isNewest("status", req)) return;
    markAnswered("status", req);
    statusFailures += 1;
    // The last status is old after the second miss in a row (about DOWN_RETRY_MS later). Clearing it
    // is what lets the strip and the daemon-down page say the daemon is gone.
    patchSnap(
      statusFailures >= 2
        ? { status: null, statusError: messageOf(e), statusFault: daemonFault(e) }
        : { statusError: messageOf(e), statusFault: daemonFault(e) },
    );
    lastStatusFailureAt = Date.now();
  }
}

export async function refreshFans(n?: number): Promise<void> {
  const req = n ?? beginRequest("fans");
  try {
    const fans = await api.fans();
    if (!isNewest("fans", req)) return;
    markAnswered("fans", req);
    const now = Date.now();
    // Empty slots for the polls that never landed. One slow poll (about two beats) adds none;
    // past that, each missed beat is a slot, capped at the history's length.
    const missed =
      lastFansAt > 0 ? Math.max(0, Math.floor((now - lastFansAt) / FAST_POLL_MS) - 2) : 0;
    lastFansAt = now;
    const rpm = { ...snap.rpm };
    for (const h of fans.headers) {
      const prev = rpm[h.id] ?? [];
      // Issue #279: a header with no reading adds an empty slot, never a made-up 0 (that would
      // draw a fan that stopped). The slot keeps the history true to time: one slot per poll,
      // and the sparkline breaks its line there instead of bridging the gap.
      const gap = prev.length > 0 ? Array(Math.min(missed, RPM_HISTORY - 1)).fill(null) : [];
      rpm[h.id] = [...prev, ...gap, h.rpm].slice(-RPM_HISTORY);
    }
    patchSnap({ fans, fansError: null, rpm });
  } catch (e) {
    if (!isNewest("fans", req)) return;
    markAnswered("fans", req);
    patchSnap({ fansError: messageOf(e) });
  }
}

/**
 * Reads the device list. `rescan` asks the daemon to read OpenRGB's device list again first
 * (`?rescan=1`, issue #233) instead of answering from the list it holds. The daemon re-reads what
 * OpenRGB reports; it does not make OpenRGB look at the hardware again (a real re-detect is
 * issue #290).
 */
/**
 * One device-list read, saying how it went: its error text, `null` when it landed, or
 * `undefined` when a newer answer already landed and this one was dropped. The snapshot only
 * ever holds the newest outcome either way.
 */
async function refreshDevicesOutcome(
  n?: number,
  opts?: { rescan?: boolean },
): Promise<string | null | undefined> {
  const req = n ?? beginRequest("devices");
  try {
    const devices = (await (opts?.rescan ? api.rescanDevices() : api.devices())).devices;
    if (!isNewest("devices", req)) return undefined;
    markAnswered("devices", req);
    patchSnap({ devices, devicesError: null, devicesTotal: devices.length });
    return null;
  } catch (e) {
    const message = messageOf(e);
    // A dropped failure still says its own text to whoever asked: a rescan press must report
    // its own failure even when a plain poll answered first (#918 A-075).
    if (!isNewest("devices", req)) return message;
    markAnswered("devices", req);
    patchSnap({ devicesError: message });
    return message;
  }
}

export async function refreshDevices(n?: number, opts?: { rescan?: boolean }): Promise<void> {
  await refreshDevicesOutcome(n, opts);
}

/**
 * Rescans the devices and says how THIS request went: its own failure text (even when a newer
 * plain read answered first), `null` when it worked and landed, or `undefined` when a newer
 * request answered first and this one worked. The snapshot then holds the newer outcome, and
 * a `devicesError` left by an earlier request is not this one's to report.
 */
export async function rescanForDevices(): Promise<string | null | undefined> {
  const n = beginRequest("devices");
  const own = await refreshDevicesOutcome(n, { rescan: true });
  if (own) return own;
  return isNewest("devices", n) ? getSnap().devicesError : undefined;
}

export async function refreshEffects(n?: number): Promise<void> {
  const req = n ?? beginRequest("effects");
  try {
    const r = await api.effects();
    if (!isNewest("effects", req)) return;
    markAnswered("effects", req);
    patchSnap({ effects: r.effects, effectsFailed: r.failed ?? [], effectsError: null });
  } catch (e) {
    if (!isNewest("effects", req)) return;
    markAnswered("effects", req);
    patchSnap({ effectsError: messageOf(e) });
  }
}

/**
 * Reads every saved pattern, whole. A pattern is small (a colour per LED of one device), and the
 * editor draws its dots from these colours: nothing asks for a thumbnail.
 */
export async function refreshPatterns(n?: number): Promise<void> {
  const req = n ?? beginRequest("patterns");
  try {
    const r = await api.patterns();
    if (!isNewest("patterns", req)) return;
    markAnswered("patterns", req);
    patchSnap({ patterns: r.patterns, patternsError: null });
  } catch (e) {
    if (!isNewest("patterns", req)) return;
    markAnswered("patterns", req);
    patchSnap({ patternsError: messageOf(e) });
  }
}

/**
 * The one sentence every page says when the daemon is older than the routes it needs: a 404
 * there is not a failure to read, and the raw route text helps nobody. Scenes, lights, chains
 * and displays all say it, with their own support named.
 */
function noRoutesMessage(kind: string): string {
  return `This service is older than the ${kind} support: it has no ${kind} routes. Update canvas-rgb and the tray app.`;
}

export async function refreshScenes(n?: number): Promise<void> {
  // A daemon without the scene routes is not asked again until its version changes. A Try
  // again brings its own number: the user asked for it, so it goes out.
  if (scenesUnsupported && n === undefined) return;
  const req = n ?? beginRequest("scenes");
  try {
    const scenes = await api.scenes.list();
    if (!isNewest("scenes", req)) return;
    markAnswered("scenes", req);
    patchSnap({ scenes, scenesError: null });
  } catch (e) {
    if (!isNewest("scenes", req)) return;
    markAnswered("scenes", req);
    const unsupported = e instanceof ApiFailure && e.status === 404;
    if (unsupported) scenesUnsupported = true;
    patchSnap({ scenesError: unsupported ? noRoutesMessage("scene") : messageOf(e) });
  }
}

export async function refreshLights(n?: number): Promise<void> {
  // A daemon without the light routes is not asked again until its version changes. A Try
  // again brings its own number: the user asked for it, so it goes out.
  if (lightsUnsupported && n === undefined) return;
  const req = n ?? beginRequest("lights");
  try {
    const lights = (await api.lights.list()).lights;
    if (!isNewest("lights", req)) return;
    markAnswered("lights", req);
    patchSnap({ lights, lightsError: null });
  } catch (e) {
    if (!isNewest("lights", req)) return;
    markAnswered("lights", req);
    const unsupported = e instanceof ApiFailure && e.status === 404;
    if (unsupported) lightsUnsupported = true;
    patchSnap({ lightsError: unsupported ? noRoutesMessage("light") : messageOf(e) });
  }
}

export async function refreshChains(n?: number): Promise<void> {
  // A daemon without the chain routes is not asked again until its version changes. A Try
  // again brings its own number: the user asked for it, so it goes out.
  if (chainsUnsupported && n === undefined) return;
  const req = n ?? beginRequest("chains");
  try {
    const chains = (await api.chains.list()).chains;
    if (!isNewest("chains", req)) return;
    markAnswered("chains", req);
    patchSnap({ chains, chainsError: null });
  } catch (e) {
    if (!isNewest("chains", req)) return;
    markAnswered("chains", req);
    const unsupported = e instanceof ApiFailure && e.status === 404;
    if (unsupported) chainsUnsupported = true;
    patchSnap({ chainsError: unsupported ? noRoutesMessage("chain") : messageOf(e) });
  }
}

export async function refreshSettings(n?: number): Promise<void> {
  const req = n ?? beginRequest("settings");
  try {
    const settings = await api.settings();
    if (!isNewest("settings", req)) return;
    markAnswered("settings", req);
    patchSnap({ settings, settingsError: null });
  } catch (e) {
    if (!isNewest("settings", req)) return;
    markAnswered("settings", req);
    patchSnap({ settingsError: messageOf(e) });
  }
}

/**
 * Re-reads the status and the settings after this window changed the output (a pause, a
 * brightness or a warmth): the daemon saves that change in the settings and moves their `rev`
 * (#473). The Settings page then holds the revision the daemon has, so its own save is never
 * refused as "changed in another window" for a change this window made.
 */
export async function refreshAfterOutput(): Promise<void> {
  await Promise.all([refreshStatus(), refreshSettings()]);
}

export async function refreshDisplays(n?: number): Promise<void> {
  const req = n ?? beginRequest("displays");
  try {
    const displays = await api.displays();
    if (!isNewest("displays", req)) return;
    markAnswered("displays", req);
    patchSnap({ displays, displaysError: null, displaysUnsupported: false });
  } catch (e) {
    if (!isNewest("displays", req)) return;
    markAnswered("displays", req);
    // A daemon that is older than the display routes answers 404. That is not a failure to read
    // the displays: the page says the daemon is old and what to do about it.
    const unsupported = e instanceof ApiFailure && e.status === 404;
    const message = unsupported ? noRoutesMessage("display") : messageOf(e);
    patchSnap({ displaysError: message, displaysUnsupported: unsupported });
  }
}

/** Asks for a load again, the way the Try again button does. */
export const retryFans = (): Promise<void> => retryArea("fans", refreshFans);
/** Try again on the Devices page: a rescan, with the placeholder while it runs (issue #230). */
export const retryDevices = (): Promise<void> =>
  retryArea("devices", (n) => refreshDevices(n, { rescan: true }));
export const retryEffects = (): Promise<void> => retryArea("effects", refreshEffects);
export const retryLights = (): Promise<void> => retryArea("lights", refreshLights);
export const retryScenes = (): Promise<void> =>
  retryArea("scenes", async (n) => {
    await Promise.all([refreshScenes(n), refreshLights(beginRequest("lights"))]);
  });
/** Try again on the Settings page. */
export const retrySettings = (): Promise<void> => retryArea("settings", refreshSettings);
export const retryDisplays = (): Promise<void> => retryArea("displays", refreshDisplays);

/**
 * Reads the update state from the tray. A plain browser has no tray: with no `?update=` fixture
 * the snapshot stays null, and the controls say "Tray app only".
 */
export async function refreshUpdate(): Promise<void> {
  if (!canUpdate()) return;
  const n = beginRequest("update");
  try {
    const state = await getUpdateState();
    // A tray that answers late must not overwrite a newer answer.
    if (!isNewest("update", n)) return;
    markAnswered("update", n);
    if (state) patchSnap({ update: state });
  } catch {
    // A tray without the update commands: the editor shows nothing about updates.
  }
}

export async function refreshAll(): Promise<void> {
  await Promise.all([
    refreshStatus(),
    refreshFans(),
    refreshDevices(),
    refreshEffects(),
    refreshPatterns(),
    refreshScenes(),
    refreshLights(),
    refreshChains(),
    refreshSettings(),
    refreshDisplays(),
  ]);
}

// ---- sync loop ----

function visible(): boolean {
  return typeof document === "undefined" || document.visibilityState === "visible";
}

/** Starts polling and event listening. Returns a stop function. */
export function startSync(): () => void {
  let fast: ReturnType<typeof setInterval> | null = null;
  let slow: ReturnType<typeof setInterval> | null = null;
  let unlisten: (() => void) | null = null;
  let updateUnlisten: (() => void) | null = null;
  let stopped = false;

  const tickFast = () => {
    if (!visible()) return;
    // A daemon that just refused is not asked again until its turn comes.
    if (lastStatusFailureAt && Date.now() < lastStatusFailureAt + DOWN_RETRY_MS) return;
    void refreshStatus();
    void refreshFans();
  };
  const tickSlow = () => {
    if (!visible()) return;
    if (lastStatusFailureAt && Date.now() < lastStatusFailureAt + DOWN_RETRY_MS) return;
    void refreshDevices();
    void refreshEffects();
    void refreshPatterns();
    void refreshScenes();
    void refreshLights();
    void refreshChains();
    void refreshSettings();
    void refreshDisplays();
  };
  const onVisibility = () => {
    if (visible()) void refreshAll();
  };

  void refreshAll();
  void refreshUpdate();
  // The tray pushes every change of the update state, so nothing polls it. The fixture pushes its own.
  setDemoUpdateListener((state) => patchSnap({ update: state }));
  void onUpdateState((state) => patchSnap({ update: state })).then((u) => {
    if (stopped) u();
    else updateUnlisten = u;
  });
  fast = setInterval(tickFast, FAST_POLL_MS);
  slow = setInterval(tickSlow, SLOW_POLL_MS);
  document.addEventListener("visibilitychange", onVisibility);
  void onStateChanged(() => {
    void refreshAll();
  }).then((u) => {
    if (stopped) u();
    else unlisten = u;
  });

  return () => {
    stopped = true;
    if (fast) clearInterval(fast);
    if (slow) clearInterval(slow);
    document.removeEventListener("visibilitychange", onVisibility);
    if (unlisten) unlisten();
    if (updateUnlisten) updateUnlisten();
    setDemoUpdateListener(null);
  };
}
