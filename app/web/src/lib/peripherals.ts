// The peripheral shapes the editor works with, and the words it uses for them.

import type { BatteryKind } from "@/proto/BatteryKind";
import type { ConnectionAbility } from "@/proto/ConnectionAbility";
import type { ConnectionKind } from "@/proto/ConnectionKind";
import type { PeripheralDetail } from "@/proto/PeripheralDetail";
import type { PeripheralInfo } from "@/proto/PeripheralInfo";
import type { ReadProgress } from "@/proto/ReadProgress";
import type { LoadStage } from "@/components/Loading";

/**
 * A peripheral as the list shows it. The battery comes from the daemon's `PeripheralInfo`
 * (#566) when an open device's input reports carry one; without it the editor shows no
 * battery. The two fields are repeated here so the shape reads in one place.
 */
export interface PeripheralRow extends PeripheralInfo {
  battery?: number | null;
  charging?: boolean;
}

/** The words the editor uses for a kind of peripheral. */
export function kindWord(kind: PeripheralInfo["kind"]): string {
  if (kind === "mouse") return "Mouse";
  if (kind === "game_controller") return "Game controller";
  return "Keyboard";
}

/**
 * The words for the ids a peripheral's Choice options carry. The id stays the value; these are
 * only what a person reads, in the Select, the Segmented and the read-only rows.
 */
const CHOICE_WORDS: Record<string, string> = {
  none: "None",
  start: "Start",
  select: "Select",
  menu: "Menu / Share",
  home: "Home",
  screenshot: "Screenshot",
  swap: "Swap",
  other: "Other",
  a: "A",
  b: "B",
  x: "X",
  y: "Y",
  "left-stick-click": "Left stick click",
  "right-stick-click": "Right stick click",
  "left-bumper": "Left bumper (LB)",
  "right-bumper": "Right bumper (RB)",
  "left-trigger": "Left trigger",
  "right-trigger": "Right trigger",
  "dpad-up": "D-pad up",
  "dpad-down": "D-pad down",
  "dpad-left": "D-pad left",
  "dpad-right": "D-pad right",
  "paddle-1": "Paddle 1 (P1)",
  "paddle-2": "Paddle 2 (P2)",
  "paddle-3": "Paddle 3 (P3)",
  "paddle-4": "Paddle 4 (P4)",
  "turbo-single": "Turbo (single)",
  "turbo-auto": "Turbo (auto)",
  "left-click": "Left click",
  "right-click": "Right click",
  "middle-click": "Middle click",
  "dpi-cycle": "DPI cycle",
  forward: "Forward",
  back: "Back",
  static: "Static",
  breathing: "Breathing",
  neon: "Neon",
  off: "Off",
  "color-breathing": "Color breathing",
  "static-dpi": "Static (DPI color)",
  "breathing-dpi": "Breathing (DPI color)",
};

/** What a person reads for a choice id: a known word, or the id with its hyphens opened. */
export function choiceWord(id: string): string {
  const known = CHOICE_WORDS[id];
  if (known) return known;
  if (/^[a-z]+(-[a-z]+)+$/.test(id)) {
    const text = id.replace(/-/g, " ");
    return text.charAt(0).toUpperCase() + text.slice(1);
  }
  return id;
}

/** What a peripheral is called in a sentence about reading it: "mouse", "controller". */
export function nounOf(kind: PeripheralInfo["kind"]): string {
  if (kind === "mouse") return "mouse";
  if (kind === "game_controller") return "controller";
  return "keyboard";
}

/**
 * The words for the stage of a device read ("Waking the mouse", "Reading settings · 3 of 5").
 * `idle` is a read that has not reported yet: it reads as the settings being read, which is what
 * the daemon is doing.
 */
export function readStage(progress: ReadProgress | null, noun: string): LoadStage {
  const stage = progress?.stage ?? "idle";
  if (stage === "opening") return { label: `Opening the ${noun}` };
  if (stage === "waking") return { label: `Waking the ${noun}` };
  if (stage === "reading" && progress && progress.total > 0) {
    return { label: "Reading settings", done: progress.done, total: progress.total };
  }
  return { label: "Reading settings" };
}

/** The daemon's words (`problem`) when reads are on and nothing has been read yet. */
export const NOT_READ_YET_PROBLEM = "The device's settings have not been read yet.";

/** The daemon's words (`problem`) while reads are off for a device (crates/canvas-daemon/src/peripherals.rs). */
export const READS_OFF_PROBLEM = "Reads are off for this device.";

/** Values read longer ago than this are shown as stale (the daemon refreshes them when idle). */
export const STALE_AFTER_MS = 30 * 60 * 1000;

/**
 * True when nothing has been read from the device yet (#127): reads are on, the daemon has no
 * read time for it and keeps no values. The page then shows a frame that says so instead of
 * controls with settings it made up.
 */
export function isUnread(detail: PeripheralDetail): boolean {
  return detail.access.reads && detail.read_at_ms == null && Object.keys(detail.values).length === 0;
}

/** How the daemon's `problem` starts for a controller with no saved profile (#1089). */
export const NO_PROFILE_PROBLEM = "This controller has no saved profile";

/**
 * The daemon's words for a controller in DInput mode, where nothing is written (#1205)
 * (`DINPUT_CANNOT_SAVE`, crates/canvas-adapters/src/eightbitdo_ultimate2/mod.rs; a daemon test
 * holds the two equal). A blank pad's `problem` starts with it too.
 */
export const DINPUT_CANNOT_SAVE = "This controller is in DirectInput mode. canvas-rgb cannot save to it safely yet.";

/** What is said after a first profile was created (#1205): only a restart shows that it was kept. */
export const PROFILE_CREATED = "Saved. Turn the controller off and on to check that it kept it.";

const NO_PROFILE_MODE_RE = /^This controller has no saved profile for the mode it is in \(([^)]+)\),/;

/** The mode name reported in a controller's no-profile sentence, or null when unknown (#1172). */
export function noProfileMode(problem: string | null | undefined): string | null {
  if (!problem) return null;
  return NO_PROFILE_MODE_RE.exec(problem)?.[1] ?? null;
}

/** The confirmation sentence shown before creating a first saved profile (#1172). */
export function createProfilePrompt(mode: string): string {
  return `This saves a default profile to the controller for the mode it is in (${mode}). canvas-rgb keeps a copy of what was there first.`;
}

/** The words for a setting the device did not report: a tooltip and the screen reader's text (#276). */
export const NOT_READ_WORDS = "not read from the device";

/**
 * The same words as a sentence, for the tooltip that explains the dash (#374): a tooltip on the
 * page is a sentence, so it starts with a capital and ends with a full stop. `NOT_READ_WORDS`
 * stays the fragment, because it is read inside a longer name ("LED colour: not read from the
 * device").
 */
export const NOT_READ_TIP = "Not read from the device.";

/**
 * The value the device reported for a key, or `undefined` when the read did not carry it. This is
 * the one way a peripheral page asks "what does the device hold?" (#276): the answer is never a
 * schema default, a `?? 0` or a `?? "1"`. A caller that gets `undefined` draws the setting as not
 * read (`UnreadValue`) and offers no control for it, so nothing is written back that the device
 * never had. Own keys only, so `constructor` or `toString` is never "read".
 */
export function known<V>(values: Readonly<Record<string, V | undefined>>, key: string): V | undefined {
  return Object.prototype.hasOwnProperty.call(values, key) ? values[key] : undefined;
}

/** Plain words for a connection kind (#1155). */
export function connectionLabel(kind: ConnectionKind): string {
  switch (kind) {
    case "receiver_or_cable":
      return "2.4G receiver or cable";
    case "receiver":
      return "2.4G receiver";
    case "bluetooth":
      return "Bluetooth";
    case "cable":
      return "USB cable";
    case "dinput":
      return "DirectInput mode";
  }
}

/** What the head says about how the device is connected (#1155). */
export function connectionStateText(info: Pick<PeripheralInfo, "connected" | "connection">): string {
  if (!info.connected) return "Not connected";
  if (info.connection) return `Connected over ${connectionLabel(info.connection)}`;
  return "Connected";
}

/** Plain words for how accurately a connection reports the battery (#1155). */
export function batteryAbilityWord(kind: BatteryKind): string {
  switch (kind) {
    case "exact":
      return "Exact";
    case "coarse":
      return "Rough level";
    case "none":
      return "No";
  }
}

/** The capability entry matching the device's current connection, when known (#1155). */
export function currentConnectionAbility(
  info: Pick<PeripheralInfo, "connected" | "connection" | "connections">,
): ConnectionAbility | null {
  if (!info.connected || !info.connection || !info.connections?.length) return null;
  return info.connections.find((c) => c.kind === info.connection) ?? null;
}

/** True when the current connection is known not to carry settings (#1155). */
export function connectionLacksSettings(
  info: Pick<PeripheralInfo, "connected" | "connection" | "connections">,
): boolean {
  const ability = currentConnectionAbility(info);
  return ability !== null && (!ability.read_settings || !ability.change_settings);
}

/**
 * "Read 3 min ago": when the values on the page were read, from the daemon's `read_at_ms` (Unix
 * ms) and the clock. `stale` is true past `STALE_AFTER_MS`.
 */
export function readAgo(readAtMs: number, nowMs: number): { text: string; stale: boolean } {
  const age = Math.max(0, nowMs - readAtMs);
  const minutes = Math.floor(age / 60_000);
  let text: string;
  if (age < 45_000) text = "Read just now";
  else if (minutes < 60) text = `Read ${Math.max(1, minutes)} min ago`;
  else if (minutes < 24 * 60) text = `Read ${Math.floor(minutes / 60)} h ago`;
  else text = `Read ${Math.floor(minutes / (24 * 60))} d ago`;
  return { text, stale: age > STALE_AFTER_MS };
}

/** Like `readAgo`, naming the connection the values came from when known (#1155). */
export function readAgoWithConnection(
  readAtMs: number,
  nowMs: number,
  readFrom?: ConnectionKind | null,
): { text: string; stale: boolean } {
  const base = readAgo(readAtMs, nowMs);
  if (!readFrom) return base;
  return { text: `${base.text}, over ${connectionLabel(readFrom)}`, stale: base.stale };
}
