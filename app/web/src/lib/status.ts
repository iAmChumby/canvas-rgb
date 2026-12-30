"use client";

import type { EffectSummary } from "@/proto/EffectSummary";
import type { FaultKind } from "@/proto/FaultKind";
import type { GroupState } from "@/proto/GroupState";
import type { LinkState } from "@/proto/LinkState";
import type { Status } from "@/proto/Status";
import type { DaemonFault } from "@/lib/errors";

/**
 * What the app knows about itself, in plain words, in one place.
 *
 * The status strip and the command palette both say what is playing and what each link is
 * doing, so the words come from here: one answer, and the two places that show it cannot
 * disagree.
 */

export type Tone = "ok" | "warn" | "down" | "work";

export interface Problem {
  tone: Tone;
  text: string;
  /**
   * The words for a phone, where the row has room for the link's name but not for the whole
   * sentence. The mark's icon says the rest.
   */
  short?: string;
  /** #580: this entry is a hardware note. The strip counts every one, dismissed or not. */
  fault?: boolean;
  /** The fault kind, so the popover shows the full words and Dismiss for notes with no page (#909). */
  kind?: FaultKind;
  /** Why, when the daemon supplied it. */
  cause?: string | null;
  /** What to do about it, when the daemon supplied it. */
  fix?: string;
  /** The note's key, so the strip can offer to dismiss or show a hidden note again. */
  key?: string;
  /** True when this note was hidden by the owner. */
  dismissed?: boolean;
  /** True when this entry counts devices that are not connected (#741). */
  devices?: boolean;
}

/** One link between the app and something else, and what it is doing. */
export interface Link {
  /** The link's own name: "OpenRGB", "Fan service", "Background service". */
  name: string;
  /** Its state, in the daemon's own words. */
  state: string;
  tone: Tone;
}

/** The state of a link, in one word and one colour. */
function linkTone(state: LinkState | "online" | "offline"): Tone {
  if (state === "connected" || state === "online") return "ok";
  if (state === "down" || state === "offline") return "down";
  return "work";
}

/**
 * The three links the app has: the daemon it talks to, the OpenRGB bridge and the fan
 * service. Each one is named, so "connecting" always says which link is still coming up.
 *
 * The daemon that answered and said its render engine is not answering (#241) is
 * online: it is the engine that is not answering, and the link says so.
 */
export function links(status: Status | null, fault: DaemonFault | null): Link[] {
  const daemon = status
    ? "online"
    : fault === "engine"
      ? "online"
      : fault === "down"
        ? "offline"
        : "connecting";
  // The daemon itself is not answering (#919 A-265): the two links behind it are unknown,
  // and "connecting" would say something is being attempted when nothing is. They read as
  // not answering, in the down tone, until the daemon answers and names them again.
  const behind = !status && fault === "down";
  const openrgb = status?.openrgb ?? (behind ? "not answering" : "connecting");
  const service = status?.service ?? (behind ? "not answering" : "connecting");
  return [
    {
      name: "Background service",
      state: daemon,
      tone: linkTone(daemon),
    },
    {
      name: "OpenRGB",
      state: openrgb,
      tone: behind ? "down" : linkTone(status?.openrgb ?? "connecting"),
    },
    {
      name: "Fan service",
      state: service,
      tone: behind ? "down" : linkTone(status?.service ?? "connecting"),
    },
  ];
}

/**
 * Whether a group's report of `failed` leaves it dark: its effect could not be built, panicked, or
 * an older daemon reported it (no `still_drawing`). A script that keeps failing still draws.
 */
export function groupIsDark(state: Pick<GroupState, "failed" | "still_drawing">): boolean {
  return state.failed !== null && state.still_drawing !== true;
}

/** What the scenes are doing wrong, for the status mark: groups that cannot light, and a read that failed. */
export interface SceneFaults {
  /** Groups of the active scene whose last write failed (a missing effect, a refused value). */
  dark: number;
  /** The scenes could not be read at all. */
  unread: boolean;
}

export const NO_FAULTS: SceneFaults = { dark: 0, unread: false };

/**
 * What is not working, worst first. An empty list means everything is fine.
 *
 * A link that is still connecting is not a fault, but it is not "all connected" either, so it
 * is said in words too - in the link's own name, so the reader knows which one is still
 * coming up. The words are short on purpose: the strip has one line, and a phone has one
 * line's worth of room.
 */
export function problems(
  status: Status | null,
  fault: DaemonFault | null,
  scenes: SceneFaults = NO_FAULTS,
): Problem[] {
  const out: Problem[] = [];
  if (fault === "engine") {
    // The daemon is up and its render engine is not answering (#241): it is the engine
    // that is not answering, and not the daemon.
    out.push({ tone: "warn", text: "Engine not answering", short: "Engine" });
    return out;
  }
  if (fault === "down" && !status) {
    out.push({ tone: "down", text: "Background service not running", short: "Background service" });
    return out;
  }
  if (!status) {
    out.push({ tone: "work", text: "Background service starting", short: "Background service" });
    return out;
  }
  // #577: safe start is first: it changes what the app is doing to every light and fan.
  if (status.safe_start?.active) out.push({ tone: "warn", text: "Safe start", short: "Safe" });
  // #580 (R2, R15, C4): a fault entry for OpenRGB replaces the plain "OpenRGB down" line so it is
  // never said twice. An empty or unrelated fault list must not hide that OpenRGB is down.
  // "Fan control off" always stays: it means the service is down, which is a different thing.
  // Dismissed faults stay here too.
  const faults = Array.isArray(status.faults) ? status.faults : null;
  let hasOpenRgbFault = false;
  if (faults) {
    for (const fault of faults) {
      if (fault.kind === "open_rgb_down") hasOpenRgbFault = true;
      out.push({
        tone: fault.kind === "open_rgb_down" ? "down" : "warn",
        text: fault.affected,
        short:
          fault.kind === "open_rgb_down"
            ? "OpenRGB"
            : fault.kind === "saved_file_set_aside"
              ? "Saved file"
              : "Fan chip",
        fault: true,
        kind: fault.kind,
        cause: fault.cause,
        fix: fault.fix,
        key: fault.key,
        dismissed: fault.dismissed,
      });
    }
  }
  if (status.openrgb === "down" && !hasOpenRgbFault) {
    out.push({ tone: "down", text: "OpenRGB down", short: "OpenRGB" });
  }
  if (status.service === "down") out.push({ tone: "down", text: "Fan control off", short: "Fans" });
  // #741: a device the daemon knows about but is not connected is a fault of this screen,
  // not only of the Devices page's own count. A total of none (an older daemon) says nothing.
  const away = (status.devices_total ?? 0) - (status.devices_connected ?? 0);
  if (away > 0) {
    out.push({
      tone: "warn",
      text: away === 1 ? "1 device not connected" : `${away} devices not connected`,
      short: away === 1 ? "1 device away" : `${away} devices away`,
      devices: true,
    });
  }
  if (scenes.dark > 0) {
    // A group whose effect cannot run is dark: the lights it holds sit unlit, so it is said in words.
    out.push({
      tone: "warn",
      text: scenes.dark === 1 ? "1 group dark" : `${scenes.dark} groups dark`,
      short: scenes.dark === 1 ? "Dark" : `${scenes.dark} dark`,
    });
  }
  if (scenes.unread) out.push({ tone: "warn", text: "Scenes not read", short: "Not read" });
  // The lights are running, but not at the rate they were asked for.
  if (status.power === "running" && !status.parked && status.fps_measured < status.fps_target - 1) {
    out.push({ tone: "warn", text: "Running slow" });
  }
  // Still coming up: the link is named, so "connecting" is never hidden behind an away device.
  if (status.openrgb === "connecting") {
    out.push({ tone: "work", text: "OpenRGB connecting", short: "OpenRGB" });
  }
  if (status.service === "connecting") {
    out.push({ tone: "work", text: "Fan service connecting", short: "Fan service" });
  }
  return out;
}

/** What a group's effect is called when the effects list does not hold it. */
export const MISSING_EFFECT = "Missing effect";

/** "html:glow-remo" as a reading name: the kind prefix off, words split, each capitalised. */
export function readableEffectId(id: string): string {
  const bare = id.replace(/^[a-z]+:/i, "").replace(/[-_]+/g, " ").trim();
  if (!bare) return MISSING_EFFECT;
  return bare
    .split(/\s+/)
    .map((word) => word.charAt(0).toUpperCase() + word.slice(1))
    .join(" ");
}

/**
 * An effect's name for a reader. The effects list names it; a list that has not arrived yet gives
 * a readable form of the id (so nothing flashes "missing" while it loads); a list that arrived
 * without it means the effect is gone, and the words say so. The raw id is never the answer: it
 * belongs in a tooltip.
 */
export function effectNameOf(effects: EffectSummary[] | null, id: string): string {
  const found = effects?.find((e) => e.id === id);
  if (found) return found.name;
  return effects === null ? readableEffectId(id) : MISSING_EFFECT;
}

/**
 * The effect whose frames the main preview feed is showing. A daemon that reports `preview_effect`
 * says exactly which effect its preview belongs to (the first playing group that is not failing);
 * an older daemon only lists the scene's effects, so its first one stands in. `undefined` is an
 * older daemon, `null` is no effect at all.
 */
export function previewingEffect(status: Status | null): string | null {
  if (!status) return null;
  if (status.preview_effect !== undefined) return status.preview_effect;
  return status.active_effects?.[0] ?? null;
}

/** The effects list has arrived and does not hold `id`: the effect is no longer installed. */
export function effectMissing(effects: EffectSummary[] | null, id: string): boolean {
  return effects !== null && !effects.some((e) => e.id === id);
}

/**
 * How the editor shows the daemon's "no effect with the id <id>" sentence (`create_effect`): the effect's
 * name when the library knows it, else plain words, never a raw id. Every other daemon sentence
 * passes through unchanged; the raw sentence stays in the tooltip for diagnosis.
 */
export function missingEffectWords(failed: string | null, effects: EffectSummary[] | null): string | null {
  if (failed === null) return null;
  // An id is a file's name, so it can hold spaces.
  const match = /^no (effect|pattern) with the id (.+)$/.exec(failed.trim());
  if (!match) return failed;
  if (match[1] === "pattern") return "This pattern no longer exists.";
  const name = effects?.find((e) => e.id === match[2])?.name;
  return name ? `${name} is no longer installed.` : "This effect is no longer installed.";
}

/**
 * What is playing, in words. Scenes are the only render path (#310), so it is the active
 * scene's name and how many devices are lit. This is the same words the strip shows.
 */
export function playing(
  status: Status | null,
  effects: EffectSummary[] | null,
): { name: string; detail: string; count: boolean } {
  if (!status) return { name: "—", detail: "", count: false };
  if (!status.active_scene) return { name: "No scene yet", detail: "", count: false };
  const scene = status.active_scene.name;
  const effectName = (status.active_effects ?? []).map((id) => effectNameOf(effects, id)).join(", ");
  // A scene is named even when every group of it is off.
  const name = scene;
  if (!name) return { name: "Nothing is running", detail: "", count: false };
  if (!effectName) return { name: scene, detail: "all off", count: false };
  if (status.power === "paused") return { name, detail: "paused", count: false };
  if (status.parked) return { name, detail: "idle", count: false };
  const n = status.devices_connected;
  return { name, detail: `on ${n} ${n === 1 ? "device" : "devices"}`, count: true };
}

/** The playing line as one sentence: "Spiral on 5 devices". */
export function playingLine(status: Status | null, effects: EffectSummary[] | null): string {
  const p = playing(status, effects);
  return p.detail ? `${p.name} ${p.detail}` : p.name;
}
