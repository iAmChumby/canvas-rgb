// Demo scenarios the editor's own pages need. The demo backend reads this file; no view ever
// reads it, so the editor's pages cannot tell a scenario from a real answer.
//
// The daemon sends the same shapes the scenarios produce, so a view that renders a state needs
// no demo knowledge at all.
//
// To wire this in, the demo backend needs these lines (and the import):
//
//   import {
//     answerDelayMs, applyDeviceScenarios, applyFanScenarios,
//     applyStatusScenarios, daemonDown, saveError,
//   } from "@/lib/demoScenarios";
//
//   // in initialState():
//
//   // in statusNow():
//   openrgb: openRgbDown() ? "disconnected" : "connected",
//
//   // in demoRequest(), before the router:
//   await new Promise((resolve) => setTimeout(resolve, answerDelayMs()));
//   if (daemonDown()) fail(503, "service_unavailable", "the daemon is not answering");
//   if (method !== "GET" && saveError()) fail(500, "internal", "the daemon refused the change");
//
//   // in the fans route:
//   return applyFanScenarios(fansStatus());

import { storeLocal } from "@/lib/storage";
import type { DeviceInfo } from "@/proto/DeviceInfo";
import type { FansStatus } from "@/proto/FansStatus";
import type { FanTestStatus } from "@/proto/FanTestStatus";
import type { ChainView } from "@/proto/ChainView";
import type { Group } from "@/proto/Group";
import type { LightView } from "@/proto/LightView";
import type { Scene } from "@/proto/Scene";
import type { ScenesResponse } from "@/proto/ScenesResponse";
import type { Status } from "@/proto/Status";
import type { UnknownDevicesResponse } from "@/proto/UnknownDevicesResponse";
import type { HardwareReport } from "@/proto/HardwareReport";
import type { UntestedDriverInfo } from "@/proto/UntestedDriverInfo";
import { SEEN_LIGHTS_KEY } from "@/lib/seenLights";

/** Why a header was handed back: the chip's own safety, not a request. */
export const HANDBACK_REASON = "the daemon's safety handback: the chip was too hot to trust";

/** The scenario tokens this file understands, next to the demo's own ones. */
export const DAEMON_DOWN = "daemon-down";
/**
 * `?state=engine-down`: the daemon is up and its render engine is not answering (#241).
 *
 * The status route answers 503 with the daemon's own words, the way the daemon does,
 * and every other route answers as it always does: the daemon is running.
 */
export const ENGINE_DOWN = "engine-down";
/**
 * `?state=page-crash` and `?state=app-crash`: an answer no view can draw, so the editor's own crash
 * screens (#886) can be seen. The first breaks the Displays page, the second the frame around it.
 */
export const PAGE_CRASH = "page-crash";
export const APP_CRASH = "app-crash";
export const OPENRGB_DOWN = "openrgb-down";
export const DEVICE_EMPTY = "device-empty";
export const SLOW = "slow";
export const SLOW_FPS = "slow-fps";
export const SAVE_ERROR = "save-error";
export const LINKS_CONNECTING = "links-connecting";
export const FAN_CONNECTING = "fan-connecting";
/** The onboarding's own states, for the screenshots and the walk. */
export const OB_CONNECTING = "connecting"; // OpenRGB never finishes starting
export const OB_WAKING = "waking"; // OpenRGB is starting for the first 4 s
export const OB_NO_DEVICES = "no-devices"; // OpenRGB is up and sees nothing
export const OB_FOUND_ON_RESCAN = "found-on-rescan"; // ...until the owner asks again
export const OB_CONFLICT_CLEARS = "conflict-clears"; // SignalRGB quits 6 s after the page opens
export const OB_COMPLETE = "complete"; // the onboarding was finished already
/** `?state=chains`: one header is set up as seven fans, as a run through the flow leaves it. */
export const CHAINS_SET_UP = "chains";

/** The scenario tokens in the query string, the same way the demo reads them. */
function tokens(): string[] {
  if (typeof window === "undefined") return [];
  const raw = new URLSearchParams(window.location.search).get("state") ?? "";
  return raw
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean);
}

/** True when the token is one of the demo's scenarios. */
function has(name: string): boolean {
  return tokens().includes(name);
}

/** The daemon does not answer at all: the editor cannot reach it. */
export function daemonDown(): boolean {
  return has(DAEMON_DOWN);
}

/** The daemon is up and its render engine is not answering (#241). */
export function engineDown(): boolean {
  return has(ENGINE_DOWN);
}

/** The daemon is up, OpenRGB is not connected. */
export function openRgbDown(): boolean {
  return has(OPENRGB_DOWN);
}

/** There is no layout yet: nothing can run. */
export function deviceEmpty(): boolean {
  return has(DEVICE_EMPTY);
}

/** Every answer takes long enough for the editor to show its skeletons. */
export function slow(): boolean {
  return has(SLOW);
}

/** The lights are running, but not at the rate they were asked for. */
export function slowFps(): boolean {
  return has(SLOW_FPS);
}

/** Every write is refused. */
export function saveError(): boolean {
  return has(SAVE_ERROR);
}

/** The links are still coming up: the OpenRGB bridge and the fan service. */
export function linksConnecting(): boolean {
  return has(LINKS_CONNECTING);
}

/** The fan service alone is still coming up. */
export function fanConnecting(): boolean {
  return has(FAN_CONNECTING);
}

/** OpenRGB stays "connecting" for good. */
export function openRgbConnecting(): boolean {
  return has(OB_CONNECTING);
}

/** OpenRGB is "connecting" for this many ms after the page opened, then connected. 0 when off. */
export function wakingMs(): number {
  return has(OB_WAKING) ? 4000 : 0;
}

/** OpenRGB is up and no device is found. */
export function noDevices(): boolean {
  return has(OB_NO_DEVICES) || has(OB_FOUND_ON_RESCAN);
}

/** The devices appear once the owner has asked for a rescan. */
export function foundOnRescan(): boolean {
  return has(OB_FOUND_ON_RESCAN);
}

/** SignalRGB quits this many ms after the page opened. 0 when it stays. */
export function conflictClearsMs(): number {
  return has(OB_CONFLICT_CLEARS) ? 6000 : 0;
}

/** The onboarding was finished already. */
export function onboardingDone(): boolean {
  return has(OB_COMPLETE);
}

/**
 * The loading states, one per area: `hold:<area>[:<ms>]` makes the GETs of that area wait (60 s
 * when no time is given, which is "still loading" for a screenshot), `fail:<area>` makes them
 * answer 500, `empty:<area>` makes them answer with nothing in them. The areas are the first
 * path segment (`fans`, `layouts`, `settings`, `displays`, `devices`) and `effects`, `effect`,
 * `peripherals`, `peripheral` for the list and the detail of the last two, and `thumbnail` for the
 * effect pictures alone.
 */
export function holdMs(area: string): number {
  for (const t of tokens()) {
    const [kind, name, ms] = t.split(":");
    if (kind === "hold" && name === area) return ms ? Number(ms) || 0 : 60000;
  }
  return 0;
}

/** True when the GETs of this area are made to fail. */
export function failsArea(area: string): boolean {
  return has(`fail:${area}`);
}

/** True when the GETs of this area answer with nothing in them. */
export function emptyArea(area: string): boolean {
  return has(`empty:${area}`);
}

/** A peripheral read that takes long enough to see its stages: opening, waking, five reports. */
export const SLOW_READ = "slow-read";

/** True when reads of a peripheral run through their stages. */
export function slowRead(): boolean {
  return has(SLOW_READ);
}

/**
 * `?slow=1500`: every answer of the demo takes this many milliseconds (capped at 10 s), so a
 * screenshot or a walk catches each wait in the loading kit. Demo only: the real daemon host never
 * reads the query string. `?slow` with no number is 1500.
 */
export function slowQueryMs(): number | null {
  if (typeof window === "undefined") return null;
  const raw = new URLSearchParams(window.location.search).get("slow");
  if (raw === null) return null;
  const ms = raw === "" ? 1500 : Number(raw);
  return Number.isFinite(ms) && ms >= 0 ? Math.min(ms, 10_000) : null;
}

/** How long the demo waits before it answers. */
export function answerDelayMs(): number {
  return slowQueryMs() ?? (slow() ? 700 : 2);
}

/** The header ids the demo should report as handed back to BIOS: "handback:<header id>". */
export function handbackHeaders(): string[] {
  return tokens()
    .filter((t) => t.startsWith("handback:"))
    .map((t) => t.slice("handback:".length))
    .filter(Boolean);
}

/** The reason a handed-back header gives: "handback-reason:<text>" (the text has no comma). */
export function handbackReason(): string {
  const t = tokens().find((x) => x.startsWith("handback-reason:"));
  return t ? t.slice("handback-reason:".length) : HANDBACK_REASON;
}

/** The header ids the demo reports as not on this board: "unavailable:<header id>". */
export function unavailableHeaders(): string[] {
  return tokens()
    .filter((t) => t.startsWith("unavailable:"))
    .map((t) => t.slice("unavailable:".length))
    .filter(Boolean);
}

/** `?state=fan-unread`: the CPU fan's speed and duty come back with no reading (#279). */
export const FAN_UNREAD = "fan-unread";
/** `?state=fan-stopped`: the CPU fan is read at 0 RPM and 0% duty (#279). */
export const FAN_STOPPED = "fan-stopped";

/** `?state=fan-read-only`: a board whose fan layout nobody confirmed, which canvas-rgb only reads (#1085). */
export const FAN_READ_ONLY = "fan-read-only";

/** Fan test phase demo scenarios (#1173). */
export const FAN_TEST_LISTED = "fan-test-listed";
export const FAN_TEST_BASELINE = "fan-test-baseline";
export const FAN_TEST_READY = "fan-test-ready";
export const FAN_TEST_MEASURING = "fan-test-measuring";
export const FAN_TEST_SPINNING = "fan-test-spinning";
export const FAN_TEST_RESTORING = "fan-test-restoring";
export const FAN_TEST_FINAL_WATCH = "fan-test-final-watch";
export const FAN_TEST_ASKING = "fan-test-asking";
export const FAN_TEST_DONE = "fan-test-done";
export const FAN_TEST_DONE_NONE = "fan-test-done-none";
export const FAN_TEST_STOPPED = "fan-test-stopped";
export const FAN_TEST_BLIND = "fan-test-blind";
export const FAN_TEST_NO_RETURN = "fan-test-no-return";
export const FAN_TEST_INELIGIBLE = "fan-test-ineligible";
export const FAN_TEST_SILENT = "fan-test-silent";

/** True when `?state=fan-test-silent` should fail fan polls after the first active reading. */
export function fanTestSilent(): boolean {
  return has(FAN_TEST_SILENT);
}

function fanTestScenario(): FanTestStatus | null {
  if (has(FAN_TEST_BASELINE)) return { phase: "ready", step: 0, steps: 0, message: null, results: [] };
  if (has(FAN_TEST_READY)) return { phase: "ready", step: 2, steps: 8, message: null, results: [] };
  if (has(FAN_TEST_MEASURING)) return { phase: "measuring", step: 2, steps: 8, message: null, results: [] };
  if (has(FAN_TEST_SPINNING) || has(FAN_TEST_SILENT)) {
    return { phase: "spinning", step: 2, steps: 8, message: null, results: [] };
  }
  if (has(FAN_TEST_RESTORING)) return { phase: "restoring", step: 2, steps: 8, message: null, results: [] };
  if (has(FAN_TEST_FINAL_WATCH)) {
    return { phase: "restoring", step: 8, steps: 8, message: "Checking that every fan is back", results: [] };
  }
  if (has(FAN_TEST_ASKING)) return { phase: "asking", step: 2, steps: 8, message: null, results: [] };
  if (has(FAN_TEST_DONE)) {
    return {
      phase: "done",
      step: 4,
      steps: 4,
      message: null,
      results: [
        { header: "cpu_fan", result: { kind: "passed" } },
        { header: "sys_fan1", result: { kind: "passed" } },
        { header: "sys_fan2", result: { kind: "passed" } },
        { header: "sys_fan3", result: { kind: "no_rise" } },
      ],
    };
  }
  if (has(FAN_TEST_DONE_NONE)) {
    return {
      phase: "done",
      step: 2,
      steps: 2,
      message: null,
      results: [
        { header: "cpu_fan", result: { kind: "no_rise" } },
        { header: "sys_fan1", result: { kind: "mismatch" } },
      ],
    };
  }
  if (has(FAN_TEST_STOPPED)) {
    return {
      phase: "stopped",
      step: 2,
      steps: 8,
      message: "The CPU got too hot.",
      results: [],
      stop: "after_write",
    };
  }
  if (has(FAN_TEST_BLIND)) {
    return {
      phase: "stopped",
      step: 3,
      steps: 8,
      message: "The answers did not line up, so nothing was saved. You can try again.",
      results: [],
      stop: "after_write",
    };
  }
  if (has(FAN_TEST_NO_RETURN)) {
    return {
      phase: "stopped",
      step: 2,
      steps: 8,
      message: "A fan did not return to its old speed. Restart your PC, and please report this.",
      results: [],
      stop: "fan_fault",
    };
  }
  if (has(FAN_TEST_INELIGIBLE)) {
    return {
      phase: "stopped",
      step: 0,
      steps: 0,
      message: "Another program is controlling a fan. Close it and try again.",
      results: [],
      stop: "before_write",
    };
  }
  return null;
}

/** The header the two fan-reading scenarios change. */
const SCENARIO_HEADER = "cpu_fan";

/** Applies the fan scenarios to a status. */
export function applyFanScenarios(status: FansStatus): FansStatus {
  const ids = handbackHeaders();
  const unavailable = unavailableHeaders();
  let next = status;
  if (ids.length > 0 || unavailable.length > 0) {
    next = {
      ...status,
      headers: status.headers.map((h) => {
        // Issue #146: the owner's word on a header wins over the table: a header the owner
        // marked "show anyway" is on the board, whatever the table says.
        if (unavailable.includes(h.id) && h.override_available === null) {
          // Issue #128: the read register stays 0 for an unrouted channel, rpm 0, on BIOS.
          return { ...h, available: false, on_bios: true, override_reason: null, rpm: 0, pwm_percent: 0 };
        }
        if (ids.includes(h.id)) {
          return { ...h, on_bios: true, override_reason: h.override_reason ?? handbackReason() };
        }
        return h;
      }),
    };
  }
  // Issue #279: a header the chip did not report comes back with no reading, and one that was
  // read at 0 comes back as 0. The two must stay apart all the way to the page.
  if (has(FAN_UNREAD) || has(FAN_STOPPED)) {
    next = {
      ...next,
      headers: next.headers.map((h) =>
        h.id === SCENARIO_HEADER
          ? { ...h, rpm: has(FAN_UNREAD) ? null : 0, pwm_percent: has(FAN_UNREAD) ? null : 0 }
          : h,
      ),
    };
  }
  if (has(FAN_READ_ONLY)) {
    const override_reason = "canvas-rgb can't control fans on this motherboard. Speeds and temperatures are shown.";
    next = { ...next, read_only: true, headers: next.headers.map((h) => ({ ...h, on_bios: true, override_reason })) };
  }
  const test = fanTestScenario();
  if (has(FAN_TEST_LISTED) || test !== null) {
    next = { ...next, can_test: true, test: test ?? next.test ?? null };
  }
  return next;
}

/** Applies the status scenarios: OpenRGB is not connected, or the lights run slow. */
export function applyStatusScenarios(status: Status): Status {
  let next = status;
  if (openRgbDown()) next = { ...next, openrgb: "down" };
  if (has(APP_CRASH)) next = { ...next, active_effects: {} as unknown as string[] };
  if (slowFps()) next = { ...next, fps_measured: 12 };
  if (linksConnecting()) next = { ...next, openrgb: "connecting", service: "connecting" };
  if (openRgbConnecting()) next = { ...next, openrgb: "connecting" };
  if (fanConnecting()) next = { ...next, service: "connecting" };
  // The lights are paused (#378): the engine sends nothing, so the stage says so.
  if (has(STAGE_PAUSED)) next = { ...next, power: "paused" };
  return next;
}

/** Applies the display scenarios. */
export function applyDisplayScenarios<T>(displays: T[]): T[] {
  return has(PAGE_CRASH) ? [null as T] : displays;
}

/** Applies the device scenarios: the first device reports no zones. */
export function applyDeviceScenarios(devices: DeviceInfo[]): DeviceInfo[] {
  if (noDevices()) return [];
  if (!deviceEmpty()) return devices;
  return devices.map((d, i) => (i === 0 ? { ...d, zones: [] } : d));
}

// ---- scenes (0.14.0) ----
//
// The Scenes page's states, one token each. The demo's own scenes already show four groups with
// an unassigned light (Gaming, the default), a group with a device that is not connected (its
// Memory group) and, in Evening, a group whose effect is gone.
//
//   scene:<id>    the active scene is that one (`scene:focus` is one group, `scene:evening` a failed one)
//   groups-0      the active scene has no group: every light is unassigned
//   groups-20     a 20-group scene "Stage" is active, on twenty-four more lights
//   long-names    the active scene and its first group carry 40-character names
//   new-light     a light appears that no group holds, and the page has not seen it before
//   heavy         with groups-20: every Stage light has 600 LEDs (the page's worst case for paint cost)

export const GROUPS_0 = "groups-0";
export const GROUPS_20 = "groups-20";
export const LONG_NAMES = "long-names";
export const NEW_LIGHT = "new-light";
/**
 * `?state=unused-light`: a named slice light (id ending p1, with `leds` and a `name`) left by an
 * older lights.json on the OpenRGB copy of the keyboard the daemon drives itself. No device
 * answers for it, so it reads "0 LEDs · not connected" (#414).
 */
export const UNUSED_LIGHT = "unused-light";
export const HEAVY = "heavy";
/**
 * `?state=html-groups`: the Focus scene runs two HTML effects already, so a third one cannot go
 * into it (#368). The Evening scene's own group plays an HTML effect, and it holds lights the
 * Focus scene does not, so the move takes nothing out and the limit is the scene's.
 */
export const HTML_GROUPS = "html-groups";
/** `?state=html-limit`: three groups play HTML effects, where a scene runs two (#370). */
export const HTML_LIMIT = "html-limit";

/** The id the scene token names, if any. */
function sceneToken(): string | null {
  const t = tokens().find((x) => x.startsWith("scene:"));
  return t ? t.slice("scene:".length) : null;
}

/** A light on a device of its own: a strip of `leds` LEDs, connected. */
function demoStrip(id: string, label: string, leds: number): LightView {
  return {
    light: { id: `${id}#z0`, device_id: id, zone_index: 0, arrangement: "strip", reversed: false },
    led_count: leds,
    connected: true,
    label,
  };
}

/** Applies the scene scenarios to the demo's scenes and lights. */
export function applySceneScenarios(
  base: ScenesResponse,
  lights: LightView[],
): { scenes: Scene[]; active: string; lights: LightView[] } {
  const scenes = structuredClone(base.scenes);
  const all = structuredClone(lights);
  let active = base.active;
  const picked = sceneToken();
  if (picked && scenes.some((s) => s.id === picked)) active = picked;

  if (has(GROUPS_20)) {
    const effects = ["aurora", "rainbow_wave", "breathing", "spiral", "fire", "white"];
    const extra = Array.from({ length: 24 }, (_, i) =>
      demoStrip(`demo:stage-${i + 1}`, `Stage light ${i + 1}`, has(HEAVY) ? 600 : 8 + ((i * 5) % 29)),
    );
    all.push(...extra);
    const groups: Group[] = extra.slice(0, 20).map((l, i) => ({
      id: `g-stage-${i + 1}`,
      name: i === 0 ? "Key light" : `Stage group ${i + 1}`,
      members: [l.light.id],
      plays: { type: "effect", effect: effects[i % effects.length] ?? "aurora", props: {} },
      mode: i % 3 === 0 ? "each_its_own" : "flow_across",
      brightness: 100 - ((i * 7) % 60),
    }));
    scenes.push({ id: "stage", name: "Stage", rev: 1, groups });
    active = "stage";
  }

  if (has(HTML_LIMIT)) {
    // Three groups, each playing an HTML effect: the first two run and the third says why (#370).
    const wants = ["openrgb:fan-hub-1", "openrgb:fan-hub-2", "openrgb:strip-1"];
    const effects = ["html:ink-drop", "html:wet-smear", "html:ink-drop"];
    const names = ["Key light", "Fill", "Edge"];
    const groups: Group[] = wants.map((device, i) => {
      const light = lightOfDevice(all, device);
      return {
        id: `g-html-${i + 1}`,
        name: names[i] ?? `Group ${i + 1}`,
        members: light ? [light] : [],
        plays: { type: "effect", effect: effects[i] ?? "html:ink-drop", props: {} },
        mode: i === 1 ? "each_its_own" : "flow_across",
        brightness: 100 - i * 15,
      };
    });
    scenes.push({ id: "html-limit", name: "Three HTML", rev: 1, groups });
    active = "html-limit";
  }

  const current = scenes.find((s) => s.id === active);
  if (current && has(GROUPS_0)) current.groups = [];

  if (has(HTML_GROUPS)) {
    // The Focus scene runs two HTML effects: a third one cannot go into it. The lights are the
    // ones the Evening scene's Case group holds, so a move takes nothing out of the scene.
    const focus = scenes.find((s) => s.id === "focus");
    const evening = scenes.find((s) => s.id === "evening");
    const warm = evening?.groups.find((g) => g.id === "g-warm");
    if (focus && warm && warm.members.length >= 2) {
      focus.groups = [
        {
          id: "g-html-1",
          name: "Ink drop",
          members: [warm.members[0]!],
          plays: { type: "effect", effect: "html:ink-drop", props: {} },
          mode: "flow_across",
          brightness: 100,
        },
        {
          id: "g-html-2",
          name: "Wet smear",
          members: [warm.members[1]!],
          plays: { type: "effect", effect: "html:wet-smear", props: {} },
          mode: "flow_across",
          brightness: 100,
        },
      ];
    }
  }
  // The long names are 40 characters on the dot, the most the daemon keeps.
  if (current && has(LONG_NAMES)) {
    current.name = [..."Evening wind-down, the whole case on, low"].slice(0, 40).join("");
    const first = current.groups[0];
    if (first) first.name = [..."Front intake and the radiator fans, top!"].slice(0, 40).join("");
  }

  if (has(NEW_LIGHT)) {
    const lamp = demoStrip("demo:desk-lamp", "Desk lamp", 12);
    // The page has seen every other light, so only this one is announced.
    try {
      storeLocal(SEEN_LIGHTS_KEY, JSON.stringify(all.map((l) => l.light.id)));
    } catch {
      // The notice may not show: storage is not available here.
    }
    all.push(lamp);
  }

  if (has(UNUSED_LIGHT)) {
    // OpenRGB's copy of the MonsGeek keyboard: is_driven drops it, so no device stands behind the
    // slice and the daemon reports 0 LEDs. The owner's name is all that identifies it (#414).
    const raw = "openrgb:HID: hid#VID_3151&PID_4015&MI_02#7&abc";
    const unused: LightView = {
      light: {
        id: `${raw}#z0p1`,
        device_id: raw,
        zone_index: 0,
        leds: { start: 0, count: 8 },
        name: "Old keyboard strip",
        arrangement: "strip",
        reversed: false,
      },
      led_count: 0,
      connected: false,
      label: "Old keyboard strip",
    };
    all.push(unused);
  }
  return { scenes, active, lights: all };
}

/** The seven fans of the set-up chain: 96 LEDs, the daemon's even split of 96 into 7. */
const SET_UP_FAN_LEDS = [14, 14, 14, 14, 14, 13, 13];

/**
 * Applies the chain scenarios: `?state=chains` sets one header up as seven fans. The whole-zone
 * light is replaced by its parts, in the lights list and in every group that held it, as a commit
 * does; the parts keep their place in chain order.
 */
export function applyChainScenarios(
  chains: ChainView[],
  lights: LightView[],
  scenes: Scene[],
): { chains: ChainView[]; lights: LightView[]; scenes: Scene[] } {
  if (!has(CHAINS_SET_UP)) return { chains, lights, scenes };
  const at = chains.findIndex((chain) => chain.zone_name === "JARGB 1");
  const chain = chains[at];
  if (!chain) return { chains, lights, scenes };

  let start = 0;
  const parts: LightView[] = SET_UP_FAN_LEDS.map((leds, i) => {
    const id = `${chain.device_id}#z${chain.zone_index}p${i + 1}`;
    const view: LightView = {
      light: {
        id,
        device_id: chain.device_id,
        zone_index: chain.zone_index,
        leds: { start, count: leds },
        name: `Fan ${i + 1}`,
        arrangement: "ring",
        reversed: false,
        kind: "fan",
      },
      led_count: leds,
      connected: true,
      label: `Fan ${i + 1}`,
    };
    start += leds;
    return view;
  });
  const ids = parts.map((part) => part.light.id);
  const zoneLight = `${chain.device_id}#z${chain.zone_index}`;
  const set: ChainView = { ...chain, state: "set_up", leds: start, parts };

  return {
    chains: chains.map((c, i) => (i === at ? set : c)),
    lights: lights.flatMap((l) => (l.light.id === zoneLight ? parts : [l])),
    scenes: scenes.map((scene) => ({
      ...scene,
      groups: scene.groups.map((group) => ({
        ...group,
        members: group.members.flatMap((id) => (id === zoneLight ? ids : [id])),
      })),
    })),
  };
}

// ---- patterns (0.16.0) ----
//
// The picker's fit marks and a group's flags, one token each. The demo's own scenes play canvas
// effects, so a pattern state is its own scene, "Patterns", on the demo's lights: two 40-LED
// fans, a 16-LED fan, a 60-LED strip and a one-LED mouse.
//
//   pattern-fits     the two 40-LED fans play a ring of 40: every device fits ("Fits")
//   pattern-stretch  the same fans play a ring of 12: both would be stretched
//   pattern-flags    one group with every flag: exact, stretched, another shape and one LED
//   pattern-gone     a group whose pattern was deleted: dark, and its row says why

export const PATTERN_FITS = "pattern-fits";
export const PATTERN_STRETCH = "pattern-stretch";
export const PATTERN_FLAGS = "pattern-flags";
export const PATTERN_GONE = "pattern-gone";

/** The stage's own states (#378). The demo's group preview answers like the daemon, so the
 *  stage's states can be seen and shot:
 *
 *   stage-connecting   the preview is open and has said nothing yet
 *   stage-stopped      the preview was refused: another group preview took over
 *   stage-paused       the lights are paused, so the engine sends nothing
 */
export const STAGE_CONNECTING = "stage-connecting";
export const STAGE_STOPPED = "stage-stopped";
export const STAGE_PAUSED = "stage-paused";

/** What the demo's group preview does: it sends the group's picture, it opens and says nothing
 *  yet, or it is refused the way a socket the daemon closes is. */
export type DemoGroupPreviewMode = "live" | "connecting" | "stopped";

export function demoGroupPreviewMode(): DemoGroupPreviewMode {
  if (has(STAGE_STOPPED)) return "stopped";
  if (has(STAGE_CONNECTING)) return "connecting";
  return "live";
}

/** The pattern the fit states play: a ring of 40, seeded by the demo. */
export const PATTERN_FRONT_FANS = "pattern:Front fans";
/** The pattern the stretch state plays: a ring of 12, seeded by the demo. */
export const PATTERN_INTAKE = "pattern:Intake";
/** The pattern the gone state played: nothing ever seeds it. */
export const PATTERN_REMOVED = "pattern:Removed";

/** The id of a device's light in the lights list, or null when the device is not there. */
function lightOfDevice(lights: LightView[], device: string): string | null {
  return lights.find((l) => l.light.device_id === device)?.light.id ?? null;
}

/** A group playing one pattern, as the page reads it. */
function patternGroup(id: string, name: string, members: (string | null)[], effect: string): Group {
  return {
    id,
    name,
    members: members.filter((m): m is string => m !== null),
    plays: { type: "effect", effect, props: {} },
    mode: "flow_across",
    brightness: 100,
  };
}

/**
 * Applies the pattern scenarios: the active scene becomes "Patterns", whose groups play a pattern
 * so the picker's marks and the group's flags can be seen. Nothing is added without a token, so
 * every other state looks as it did before patterns.
 */
export function applyPatternScenarios(
  base: { scenes: Scene[]; active: string },
  lights: LightView[],
): { scenes: Scene[]; active: string } {
  const wanted = [PATTERN_FITS, PATTERN_STRETCH, PATTERN_FLAGS, PATTERN_GONE].filter(has);
  if (wanted.length === 0) return base;
  const fan1 = lightOfDevice(lights, "openrgb:fan-hub-1");
  const fan2 = lightOfDevice(lights, "openrgb:fan-hub-2");
  const fan3 = lightOfDevice(lights, "openrgb:fan-hub-3");
  const strip = lightOfDevice(lights, "openrgb:strip-1");
  const mouse = lightOfDevice(lights, "openrgb:mouse-1");

  const groups: Group[] = [];
  if (has(PATTERN_FITS)) {
    groups.push(patternGroup("g-pat-fit", "Front fans", [fan1, fan2], PATTERN_FRONT_FANS));
  }
  if (has(PATTERN_STRETCH)) {
    groups.push(patternGroup("g-pat-stretch", "Intake fans", [fan1, fan2], PATTERN_INTAKE));
  }
  if (has(PATTERN_FLAGS)) {
    // One device of each landing: 40-LED ring, 16-LED ring, 60-LED strip, one LED.
    groups.push(
      patternGroup("g-pat-flags", "Every flag", [fan1, fan3, strip, mouse], PATTERN_FRONT_FANS),
    );
  }
  if (has(PATTERN_GONE)) {
    groups.push(patternGroup("g-pat-gone", "Removed pattern", [fan2, fan3], PATTERN_REMOVED));
  }
  if (groups.length === 0) return base;

  const scenes = structuredClone(base.scenes);
  scenes.push({ id: "patterns", name: "Patterns", rev: 1, groups });
  return { scenes, active: "patterns" };
}

/**
 * Unsupported HID device scenarios (#1162) for screenshots and manual review:
 * default is empty; `?state=unknown-one` returns one device; `?state=unknown-eight`
 * returns eight devices with long names plus two uncertain entries under "Other devices".
 */
export function unknownDevicesScenario(): UnknownDevicesResponse {
  if (has("unknown-eight")) {
    const products = [
      "Glorious GMMK Pro 75% Modular Mechanical Keyboard with Side Diffusers",
      "Corsair iCUE Commander Core XT Smart RGB Lighting & Fan Speed Controller",
      "Razer Huntsman V3 Pro Analog Optical Esports Gaming Keyboard",
      "SteelSeries Apex Pro TKL Wireless Mechanical Gaming Keyboard (2024)",
      "HyperX QuadCast S RGB Condenser USB Streaming Microphone",
      "Lian Li Uni Fan SL-Infinity Wireless Controller Hub (4-Channel ARGB)",
      "Wooting 60HE+ Rapid Trigger Hall-Effect Mechanical Gaming Keyboard",
      "NZXT RGB & Fan Controller V2 Six-Channel Internal USB Lighting Hub",
    ];
    return {
      devices: products.map((product, i) => ({
        vid: 0x1000 + i,
        pid: 0x2000 + i * 17,
        release: 0x0100 + i,
        interfaces: [
          { interface: 0, usage_page: 0x0001, usage: i % 2 === 0 ? 0x0006 : 0x0002 },
          { interface: 1, usage_page: 0xff00, usage: 0x0001 },
        ],
        product,
        bus: i === 3 ? "bluetooth" : "usb",
        in_openrgb: i === 1 ? true : null,
      })),
      other: [
        {
          vid: 0x4321,
          pid: 0x0011,
          release: 0x0100,
          interfaces: [{ interface: 0, usage_page: 0x000c, usage: 0x0001 }],
          product: "Programmable USB Rotary Volume Dial & Macro Control Surface",
          bus: "usb",
          in_openrgb: null,
        },
        {
          vid: 0x4321,
          pid: 0x0022,
          release: 0x0210,
          interfaces: [{ interface: 0, usage_page: 0x0001, usage: 0x0001 }],
          product: "Generic USB HID Pointer Interface Adapter",
          bus: "bluetooth",
          in_openrgb: false,
        },
      ],
    };
  }
  if (has("unknown-bt")) {
    return {
      devices: [
        {
          vid: 0x3434,
          pid: 0x0211,
          release: 0x0104,
          interfaces: [
            { interface: 0, usage_page: 0x0001, usage: 0x0006 },
          ],
          product: "Anna's Wireless Keyboard",
          bus: "bluetooth",
          in_openrgb: null,
        },
      ],
      other: [],
    };
  }
  if (has("unknown-one")) {
    return {
      devices: [
        {
          vid: 0x3434,
          pid: 0x0211,
          release: 0x0104,
          interfaces: [
            { interface: 0, usage_page: 0x0001, usage: 0x0006 },
            { interface: 1, usage_page: 0xff60, usage: 0x0061 },
          ],
          product: "Keychron Q1 Pro RGB Keyboard",
          bus: "usb",
          in_openrgb: null,
        },
      ],
      other: [],
    };
  }
  return { devices: [], other: [] };
}

/** Demo untested drivers for `?state=untested-*` (#1168). Empty by default. */
export function untestedDriversScenario(): UntestedDriverInfo[] {
  const base: UntestedDriverInfo = {
    id: "example-kb",
    name: "Example Mechanical Keyboard",
    vendor: "ExampleCorp",
    vid: 0xcafe,
    pid: 0x1234,
    release: 0x0200,
    on: false,
    waiting: false,
    changed_from_release: null,
    tested: false,
    blocked_reason: null,
    last_error: null,
  };
  if (has("untested-on")) {
    return [{ ...base, on: true }];
  }
  if (has("untested-blocked")) {
    return [
      {
        ...base,
        blocked_reason:
          "OpenRGB also lists an ExampleCorp device (Example Board) that canvas-rgb cannot tell apart from this one, so it stayed off to avoid both sending commands at once.",
      },
    ];
  }
  if (has("untested-unplugged")) {
    return [
      {
        ...base,
        waiting: true,
        blocked_reason:
          "Example Mechanical Keyboard is unplugged. It turns on again by itself when you plug it back in.",
      },
    ];
  }
  if (has("untested-second")) {
    return [
      {
        ...base,
        blocked_reason:
          "More than one Example Mechanical Keyboard is connected and canvas-rgb cannot tell them apart, so it stayed off. Unplug all but one.",
      },
    ];
  }
  if (has("untested-changed")) {
    return [{ ...base, changed_from_release: 0x0100 }];
  }
  if (has("untested-error")) {
    return [{ ...base, last_error: "Blocked an unexpected feature report for example-kb (report 0x00, 9 bytes); nothing was sent." }];
  }
  if (has("untested-off")) {
    return [base];
  }
  return [];
}

/**
 * Hardware report scenarios (#1186) for Help and the finished setup checklist:
 * - default / `?state=hardware-typical`: owner board, working lights/fans/temps, mouse & pad
 * - `?state=hardware-stranger`: stranger's PC where little works (listed untested board, no CPU
 *   temp, pad over Bluetooth, untested driver off, vendor-blocked display)
 * - `?state=hardware-many`: many devices with long names to exercise the scrolling pane and
 *   single-line (1440) / two-line (900) truncation rules
 */
export function hardwareScenario(): HardwareReport {
  if (has("hardware-stranger")) {
    return {
      board: "MAG X870 TOMAHAWK WIFI (MS-7E51)",
      rows: [
        {
          kind: "lights",
          name: "OpenRGB lights",
          state: "unknown",
          can: "OpenRGB is not answering right now.",
          cannot: "Restart your PC if it stays like this.",
        },
        {
          kind: "lights",
          name: "Example Mechanical Keyboard",
          state: "not_controlled",
          can: "Found, switched off.",
          cannot: "Nobody has tested this driver yet. Turn it on in Devices to try it.",
        },
        {
          kind: "fans",
          name: "MAG X870 TOMAHAWK WIFI (MS-7E51)",
          state: "read_only",
          can: "Speeds shown. Run the fan test to control them.",
        },
        {
          kind: "temperatures",
          name: "Temperatures",
          state: "partly",
          can: "GPU shown.",
          cannot: "CPU temperature is not readable.",
        },
        {
          kind: "controller",
          name: "8BitDo Ultimate 2 Wireless",
          state: "partly",
          can: "Connected over Bluetooth: buttons and sticks and battery percent shown.",
          cannot: "Settings need the 2.4G receiver or a cable.",
        },
        {
          kind: "display",
          name: "GAMDIAS CHIONE Digital Display",
          state: "not_controlled",
          can: "Found.",
          cannot: "Close ZEUS CAST to control this display.",
        },
      ],
    };
  }
  if (has("hardware-many")) {
    return {
      board: "MAG X870E TOMAHAWK MAX WIFI PZ (MS-7E84)",
      rows: [
        {
          kind: "lights",
          name: "ARGB Motherboard Header 1 — Front Mesh Intake Ring Array",
          state: "works",
          can: "48 LEDs controlled.",
        },
        {
          kind: "lights",
          name: "ARGB Motherboard Header 2 — Top Radiator Exhaust Trio",
          state: "works",
          can: "36 LEDs controlled.",
        },
        {
          kind: "lights",
          name: "DDR5 Memory Kit Channel A and B Diffused Light Bars",
          state: "works",
          can: "16 LEDs controlled.",
        },
        {
          kind: "lights",
          name: "Graphics Card Side Shroud and Backplate Accent Strip",
          state: "works",
          can: "12 LEDs controlled.",
        },
        {
          kind: "keyboard",
          name: "ROYUAN MonsGeek M1 V5 HE Rapid Trigger RGB Mechanical Keyboard",
          state: "works",
          can: "128 LEDs controlled.",
        },
        {
          kind: "lights",
          name: "Desk Backlight Bias LED Strip Behind Ultrawide Monitor",
          state: "unknown",
          can: "Not connected right now.",
        },
        {
          kind: "lights",
          name: "Prototype USB Macro Pad With Sixteen Underglow LEDs",
          state: "not_controlled",
          can: "Found, switched off.",
          cannot: "Nobody has tested this driver yet. Turn it on in Devices to try it.",
        },
        {
          kind: "fans",
          name: "MAG X870E TOMAHAWK MAX WIFI PZ (MS-7E84)",
          state: "partly",
          can: "4 of 6 fans can be controlled.",
          cannot: "The rest stay with your BIOS.",
        },
        {
          kind: "fans",
          name: "Graphics fans",
          state: "read_only",
          can: "Speeds shown (NVIDIA only).",
          cannot: "Your graphics card controls these fans until a motherboard fan passes the test.",
        },
        {
          kind: "temperatures",
          name: "Temperatures",
          state: "works",
          can: "CPU, GPU and board shown.",
        },
        {
          kind: "mouse",
          name: "Attack Shark X6 Wireless Gaming Mouse",
          state: "read_only",
          can: "Connected over 2.4G receiver. Settings can be read.",
          cannot: "Turn on writes on the Mouse and Controller page to change settings.",
        },
        {
          kind: "controller",
          name: "8BitDo Ultimate 2 Wireless",
          state: "partly",
          can: "Connected over Bluetooth: buttons and sticks and battery percent shown.",
          cannot: "Settings need the 2.4G receiver or a cable.",
        },
        {
          kind: "display",
          name: "GAMDIAS CHIONE Digital Display",
          state: "works",
          can: "Showing its configured number.",
        },
      ],
    };
  }
  return {
    board: "PRO B850-P WIFI (MS-7E56)",
    rows: [
      {
        kind: "lights",
        name: "Case fans and ARGB strips",
        state: "works",
        can: "72 LEDs controlled.",
      },
      {
        kind: "keyboard",
        name: "ROYUAN MonsGeek Keyboard",
        state: "works",
        can: "128 LEDs controlled.",
      },
      {
        kind: "fans",
        name: "PRO B850-P WIFI (MS-7E56)",
        state: "works",
        can: "Speeds shown and fans can be controlled.",
      },
      {
        kind: "temperatures",
        name: "Temperatures",
        state: "works",
        can: "CPU, GPU and board shown.",
      },
      {
        kind: "mouse",
        name: "Attack Shark X6",
        state: "works",
        can: "Connected over 2.4G receiver. Settings can be read and changed.",
      },
      {
        kind: "controller",
        name: "8BitDo Ultimate 2 Wireless",
        state: "works",
        can: "Connected over 2.4G receiver or cable. Settings can be read and changed.",
      },
      {
        kind: "display",
        name: "GAMDIAS CHIONE Digital Display",
        state: "partly",
        can: "Found, not set up yet.",
        cannot: "Set a source on the Displays page.",
      },
    ],
  };
}
