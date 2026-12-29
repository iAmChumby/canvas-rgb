// The demo backend: answers the same routes as the daemon, from in-memory state, when the page
// runs outside the Tauri host (a plain browser or the screenshot server). It mirrors the
// daemon's validation messages (crates/canvas-proto/src/fans.rs) so the inline 422 and 503 paths
// can be seen. `?state=conflict|service-down|first-run|html` changes what the status reports.
//
// The scenarios in `@/lib/demoScenarios` are wired in here too, so the editor's own states can
// be seen in a plain browser: `?state=daemon-down|engine-down|openrgb-down|device-empty|slow|
// save-error|handback:<header id>|chains|chain-error|chain-start-error`.

import { ApiFailure } from "@/lib/errors";
import { ledWord } from "@/lib/format";
import { driven } from "@/lib/drive";
import { previewActive } from "@/lib/previewMode";
import { storeLocal } from "@/lib/storage";
import { baseFloor } from "@/lib/fan-rules";
import { demoThumbnail, thumbnailBytes } from "@/lib/thumb-demo";
import {
  answerDelayMs,
  applyChainScenarios,
  applyDeviceScenarios,
  applyDisplayScenarios,
  applyFanScenarios,
  applyPatternScenarios,
  applySceneScenarios,
  applyStatusScenarios,
  applyStressDrivers,
  applyStressFanStatus,
  applyStressHardware,
  applyStressScenarios,
  applyStressUnknownDevices,
  longNames,
  many,
  PATTERN_FRONT_FANS,
  PATTERN_FITS,
  PATTERN_FLAGS,
  PATTERN_GONE,
  conflictClearsMs,
  daemonDown,
  emptyArea,
  engineDown,
  failsArea,
  fanTestSilent,
  holdMs,
  slowRead,
  unavailableHeaders,
  foundOnRescan,
  onboardingDone,
  openRgbConnecting,
  saveError,
  unknownDevicesScenario,
  untestedDriversScenario,
  hardwareScenario,
  wakingMs,
} from "@/lib/demoScenarios";
import {
  DEVICES,
  EFFECTS,
  FAN_HEADERS,
  FAN_PROFILES,
  INITIAL_SETTINGS,
  ONBOARD_EFFECTS,
  isHiddenEffect,
  DEMO_CHAINS,
  DEMO_LIGHTS,
  DEMO_SCENES,
  demoSceneProblem,
  CHIONE_DISPLAY,
  DISPLAY_DEFAULT,
  type DemoEffect,
  type DemoHeader,
  type Props,
} from "@/lib/fixtures";
import { demoHtmlEffects, demoSource, isStockEffectId, loadStockEffects, parseUserEffect } from "@/lib/demoEffects";
import { htmlLimitSentence, SCENE_HTML_MAX } from "@/lib/htmlLimit";
import { scriptBody } from "@/lib/effectSource";
import { slugOf, withTitle } from "@/views/effects/blankEffect";
import { PERIPHERALS, type DemoPeripheral } from "@/lib/peripheralFixtures";
import type { Status } from "@/proto/Status";
import type { SafeStartAnswer } from "@/proto/SafeStartAnswer";
import type { SafeStartMode } from "@/proto/SafeStartMode";
import type { Scene } from "@/proto/Scene";
import type { Group } from "@/proto/Group";
import type { GroupMove } from "@/proto/GroupMove";
import type { GroupMoved } from "@/proto/GroupMoved";
import type { GroupTaken } from "@/proto/GroupTaken";
import type { ScenesResponse } from "@/proto/ScenesResponse";
import type { ScenesWrite } from "@/proto/ScenesWrite";
import type { ScenePut } from "@/proto/ScenePut";
import type { SceneCreate } from "@/proto/SceneCreate";
import type { LightView } from "@/proto/LightView";
import type { LightPatch } from "@/proto/LightPatch";
import type { LightDeleted } from "@/proto/LightDeleted";
import type { EmptiedGroup } from "@/proto/EmptiedGroup";
import type { ChainView } from "@/proto/ChainView";
import type { SetupCommit } from "@/proto/SetupCommit";
import type { SetupCommitted } from "@/proto/SetupCommitted";
import type { SetupEmpty } from "@/proto/SetupEmpty";
import type { SetupLight } from "@/proto/SetupLight";
import type { SetupRun } from "@/proto/SetupRun";
import type { SetupStarted } from "@/proto/SetupStarted";
import type { FanMode } from "@/proto/FanMode";
import type { FanProfile } from "@/proto/FanProfile";
import type { FanHeaderStatus } from "@/proto/FanHeaderStatus";
import type { FansStatus } from "@/proto/FansStatus";
import type { FanTestAction } from "@/proto/FanTestAction";
import type { FanTestStatus } from "@/proto/FanTestStatus";
import type { HotLimitStatus } from "@/proto/HotLimitStatus";
import type { HotLimits } from "@/proto/HotLimits";
import type { TempReading } from "@/proto/TempReading";
import type { Settings } from "@/proto/Settings";
import type { ExportBundle } from "@/proto/ExportBundle";
import type { ConfigImported } from "@/proto/ConfigImported";
import type { DeviceInfo } from "@/proto/DeviceInfo";
import type { PropValue } from "@/proto/PropValue";
import type { Preset } from "@/proto/Preset";
import type { PresetCreate } from "@/proto/PresetCreate";
import type { PresetReplace } from "@/proto/PresetReplace";
import type { DisplayConfig } from "@/proto/DisplayConfig";
import type { DisplayInfo } from "@/proto/DisplayInfo";
import type { DisplayStatus } from "@/proto/DisplayStatus";
import type { DisplayUnit } from "@/proto/DisplayUnit";
import type { DisplayValue } from "@/proto/DisplayValue";
import type { PeripheralAccess } from "@/proto/PeripheralAccess";
import type { PeripheralDetail } from "@/proto/PeripheralDetail";
import type { ReadProgress } from "@/proto/ReadProgress";
import type { AudioSource } from "@/proto/AudioSource";
import type { AudioSources } from "@/proto/AudioSources";
import type { AudioTestState } from "@/proto/AudioTestState";
import type { ResolvedAudioSource } from "@/proto/ResolvedAudioSource";
import type { ImportEffect } from "@/proto/ImportEffect";
import type { ImportEffectResponse } from "@/proto/ImportEffectResponse";
import type { EffectInspectRequest } from "@/proto/EffectInspectRequest";
import type { EffectInspectResponse } from "@/proto/EffectInspectResponse";
import type { FailedEffect } from "@/proto/FailedEffect";
import type { EffectError } from "@/proto/EffectError";
import type { EffectPreviewRequest } from "@/proto/EffectPreviewRequest";
import type { EffectPreviewResponse } from "@/proto/EffectPreviewResponse";
import type { DraftRequest } from "@/proto/DraftRequest";
import type { DraftStatus } from "@/proto/DraftStatus";
import type { Stack } from "@/proto/Stack";
import type { Pattern } from "@/proto/Pattern";
import type { PatternsResponse } from "@/proto/PatternsResponse";
import type { DeletePatternResponse } from "@/proto/DeletePatternResponse";
import type { LightFit } from "@/proto/LightFit";
import { kindWords, lightFits } from "@/lib/patternFit";
import type { StackPreviewRequest } from "@/proto/StackPreviewRequest";
import type { StackPreviewResponse } from "@/proto/StackPreviewResponse";
import type { StackPack } from "@/proto/StackPack";
import type { StackPackImportRequest } from "@/proto/StackPackImportRequest";
import type { StackPackImportResponse } from "@/proto/StackPackImportResponse";
import type { StackSummary } from "@/proto/StackSummary";
import {
  seededStacks,
  stackAsEffect,
  stackDetail,
  stackEffectSummary,
  stackHtmlSlots,
  stackProps,
  stackSummary,
} from "@/lib/demoStacks";
import { stackThumbnailBytes } from "@/lib/stackFrame";
import { wholeLightsCanvas } from "@/lib/groupCanvas";

const BASE = "/api/v1";
const DEMO_ONBOARDED_KEY = "canvas-rgb.demo-onboarded";
const APP_VERSION = "0.27.2";
const SCHEMA_VERSION = 1;
/** `pattern:` + the name, as the spine writes it. */
const PATTERN_ID_PREFIX = "pattern:";
/** The id prefix of an HTML effect (`crates/canvas-proto/src/scene.rs`). */
const HTML_ID_PREFIX = "html:";

/**
 * The HTML runtimes a group starts (#370): one for an `html:` effect, and one for each HTML layer
 * or mask of a stack, by the daemon's own rule (`stackHtmlSlots`): a mask whose effect does not
 * resolve takes no slot. The scene's limit counts these, not groups (design Q5).
 */
function htmlRuntimesOf(s: DemoState, effect: string | null): number {
  if (effect === null) return 0;
  if (effect.startsWith(HTML_ID_PREFIX)) return 1;
  const stack = s.stacks[effect];
  return stack ? stackHtmlSlots(stack, s.effects) : 0;
}

/**
 * The HTML runtimes a scene starts, by the daemon's own count (`html_runtime_count` in
 * `crates/canvas-daemon/src/scenes.rs`): one for an `html:` group, and one for each HTML layer or
 * mask of a stack. The limit counts these, not groups.
 */
function sceneHtmlRuntimes(s: DemoState, scene: Scene): number {
  return scene.groups.reduce(
    (n, group) => n + htmlRuntimesOf(s, group.plays.type === "effect" ? group.plays.effect : null),
    0,
  );
}
/** The daemon's sentence when a pattern's kind has nothing plugged in (0.16.0). */
const NO_DEVICE_OF_KIND = "no device of this kind is connected";
/** The spine's limits (`canvas_proto::pattern`). */
const PATTERN_NAME_MAX = 60;
const PATTERN_LEDS_MAX = 4096;
const PATTERN_FRAMES_MAX = 256;

function scenario(): Set<string> {
  if (typeof window === "undefined") return new Set();
  const raw = new URLSearchParams(window.location.search).get("state") ?? "";
  return new Set(raw.split(",").map((s) => s.trim()).filter(Boolean));
}

interface DemoState {
  settings: Settings;
  devices: DeviceInfo[];
  effects: Record<string, DemoEffect>;
  /** The saved effect stacks, by `stack:` id. */
  stacks: Record<string, Stack>;
  /** The saved patterns, by `pattern:` id (0.16.0). */
  patterns: Record<string, Pattern>;
  favorites: Set<string>;
  saved: Record<string, Props>;
  /** The owner's presets per effect, in the order they were saved. */
  userPresets: Record<string, Preset[]>;
  activeEffect: string | null;
  /** The scenes (0.14.0), the id of the active one and the lights they group. */
  scenes: Scene[];
  activeScene: string;
  lights: LightView[];
  /** Every resizable header and what is plugged into it (0.15.0). */
  chains: ChainView[];
  /** The chain setup session open now: the daemon holds one at a time. */
  setup: { session: string; restore_to: number; runs: SetupRun[] } | null;
  setupCounter: number;
  fanModes: Record<string, FanMode>;
  fanFloor: number;
  fanHotLimits: HotLimits;
  /** The saved hot limits' rev (#473): every hot PUT bumps it, and the status carries it. */
  fanHotLimitsRev: number;
  fanProfiles: FanProfile[];
  activeProfile: string;
  /** Issue #146: the owner's word per header: `true` "show anyway", `false` "not on my board".
   *  A header with no word is the board table's business. */
  fanOverrides: Record<string, boolean>;
  zonePanel: boolean;
  /** The owner reached the end of the onboarding. */
  onboardingComplete: boolean;
  /** The devices a rescan finds (`?state=found-on-rescan`), held back until it is asked for. */
  held: DeviceInfo[];
  serviceUp: boolean;
  conflicts: Status["conflicts"];
  startedAt: number;
  /** The numeric display's saved config, and the value last PUT to its value route. */
  displayConfig: DisplayConfig | null;
  displayApiValue: number | null;
  /** The peripherals the adapters see, with what they hold. */
  peripherals: DemoPeripheral[];
  /** Untested drivers matching a demo scenario (#1168). Empty by default. */
  drivers: import("@/proto/UntestedDriverInfo").UntestedDriverInfo[];
  /** What the daemon may do with each peripheral. Nothing is on until the owner says so. */
  peripheralAccess: Record<string, PeripheralAccess>;
  /** Tracks whether a demo controller with `pad-no-profile` has had a profile created (#1172). */
  padProfileCreated: boolean;
  /** The user effect files that did not load (a parse error or a load timeout). */
  failedEffects: FailedEffect[];
  /** The draft on the lights, in memory only, as the daemon holds one. */
  draft: {
    html: string;
    props: Props;
    hash: string;
    leaseUntil: number;
    /** A stack draft carries the stack, its epoch and its sequence (D95.4.5). */
    stack?: Stack;
    /** A pattern draft carries the pattern, its epoch and its sequence (0.16.0). */
    pattern?: Pattern;
    epoch?: string;
    seq?: number;
  } | null;
  /** The preview requests answered, so a test can count them. */
  previews: number;
  /** The draft requests made, so a test can count them and read what they carried. */
  draftCalls: { method: string; at: number; props?: Props; htmlBytes?: number; pattern?: string; epoch?: string | null; seq?: number }[];
  /** The sentence the next draft ending carries (a prior that could not be restored). */
  draftNote: string | null;
  /** `?state=draft-running` has put its draft on the lights once. */
  draftSeeded: boolean;
  /** `?state=draft-stop-fail` has refused one Stop already. */
  draftStopFailed: boolean;
  /** The newest `(epoch, seq)` the stack preview accepted. */
  stackPreviewOwner: { epoch: string; seq: number } | null;
  /** The stack preview PUTs, so a test can count them and read their sequences. */
  stackPreviewCalls: { at: number; epoch: string; seq: number; applied: boolean }[];
  /** `?state=stack-dropped` has dropped one PUT already. */
  stackPreviewDropped: boolean;
  /** The audio-source pick, as saved on the daemon's config (#166). */
  audioSource: AudioSource;
  /** The live audio test leases, by id; a DELETE ends one at once. */
  audioLeases: Record<string, { listen: boolean }>;
  /** The next audio lease counter. */
  audioLeaseCounter: number;
  /** The per-device white balances (#50), by device id; a device not listed is neutral. */
  whiteBalances: Record<string, { red: number; green: number; blue: number }>;
  /** Sample data for ?state=many and ?state=long-names, in real shapes. */
  stressHeaders: DemoHeader[] | null;
  stressDisplays: DisplayInfo[] | null;
  stressTempLabels: string[] | null;
}

/**
 * `?state=presets`: Aurora has two presets of the owner's, and the one on the lights is
 * "Slow dusk" - so the strip opens with a key lit, as it does for a PC that has used presets.
 */
function seededPresets(): Record<string, Preset[]> {
  const aurora = EFFECTS.find((e) => e.schema.id === "aurora");
  if (!aurora) return {};
  const c = (value: string): PropValue => ({ type: "color", value });
  const n = (value: number): PropValue => ({ type: "number", value });
  return {
    aurora: [
      { name: "Slow dusk", props: { ...aurora.defaults, color1: c("#8fb4e8"), color2: c("#b49cf0"), color3: c("#5fd0c0"), speed: n(8), scale: n(3) } },
      { name: "Late shift", props: { ...aurora.defaults, color1: c("#ffb703"), color2: c("#e5484d"), color3: c("#3a0ca3"), speed: n(35) } },
    ],
    // The user effect of `?state=html`, so its delete asks what to do with the presets.
    "html:fixture-sample": [{ name: "Calm", props: { speed: n(12) } }],
  };
}

/** The stack presets the mockups show: values over its own merged map (D95.4.3). */
function seededStackPresets(
  stacks: Record<string, Stack>,
  effects: Record<string, DemoEffect>,
): Record<string, Preset[]> {
  const glow = stacks["stack:Sunset glow"];
  if (!glow) return {};
  const base = stackProps(glow, effects);
  const color = (value: string): PropValue => ({ type: "color", value });
  const number = (value: number): PropValue => ({ type: "number", value });
  const over = (values: Props): Preset["props"] => ({ ...base, ...values });
  return {
    "stack:Sunset glow": [
      { name: "Golden hour", props: over({ "l1.color1": color("#ffb703"), "l1.color2": color("#ff2d55"), "l2.intensity": number(72) }) },
      { name: "Embers", props: over({ "l1.color1": color("#8a0303"), "l1.color2": color("#ff5e00"), "l2.intensity": number(90) }) },
      { name: "Deep water", props: over({ "l1.color1": color("#0a0a4a"), "l1.color2": color("#1e6fd9"), "l3.drop_color": color("#00d8ff") }) },
    ],
  };
}

/**
 * `?state=patterns` (or any token that starts with `pattern`) turns the seeded patterns on, as
 * `?state=stack` turns the stacks on: two patterns the library and the editor can be seen on, a
 * ring of 12 with one LED marked and a strip of 30 with three. A page without the token has none,
 * so every other state of the editor looks as it did before patterns.
 */
function patternScenarios(scenario: Set<string>): boolean {
  for (const token of scenario) if (token.startsWith("pattern")) return true;
  if (typeof window === "undefined") return false;
  return new URLSearchParams(window.location.search).has("pattern");
}

/** A pattern's one frame, all off but the LEDs named: index to colour. */
function patternFrame(leds: number, marked: Record<number, string>): Pattern["frames"][number] {
  return {
    colors: Array.from({ length: leds }, (_, i) => marked[i] ?? "#000000"),
    hold: 0,
  };
}

function seededPatterns(scenario: Set<string>): Record<string, Pattern> {
  if (!patternScenarios(scenario)) return {};
  const intake: Pattern = {
    id: "pattern:Intake",
    built_on: { led_count: 12, arrangement: "ring" },
    // One LED marked: the first one, at the top of the ring.
    frames: [patternFrame(12, { 0: "#ff2d55" })],
    motion: { type: "none" },
  };
  const underglow: Pattern = {
    id: "pattern:Underglow",
    built_on: { led_count: 30, arrangement: "strip" },
    // Three LEDs marked: the two ends and the middle, so a stretch shows as a move of the ends.
    frames: [patternFrame(30, { 0: "#00d8ff", 15: "#0066ff", 29: "#a300ff" })],
    motion: { type: "none" },
  };
  // The fans' own pattern: a ring of 40, the demo case fans' count, so it fits them exactly. Only
  // the fan states ask it for: a plain `?state=patterns` keeps the demo's two.
  if (scenario.has(PATTERN_FITS) || scenario.has(PATTERN_FLAGS) || scenario.has(PATTERN_GONE)) {
    const frontFans: Pattern = {
      id: PATTERN_FRONT_FANS,
      built_on: { led_count: 40, arrangement: "ring" },
      frames: [patternFrame(40, { 0: "#00ff9c", 20: "#00d8ff" })],
      motion: { type: "none" },
    };
    return { [intake.id]: intake, [underglow.id]: underglow, [frontFans.id]: frontFans };
  }
  return { [intake.id]: intake, [underglow.id]: underglow };
}

/** A seeded document's first revision (#473): a demo file that was saved once. */
const SEEDED_REV = 1;

/** Gives every seeded document a `rev`, as the daemon's files carry one. */
function revved<T extends { rev?: number }>(docs: Record<string, T>): Record<string, T> {
  return Object.fromEntries(
    Object.entries(docs).map(([id, doc]) => [id, { ...doc, rev: doc.rev ?? SEEDED_REV }]),
  );
}

function initialState(): DemoState {
  const s = scenario();
  const effects: Record<string, DemoEffect> = {};
  for (const e of EFFECTS) effects[e.schema.id] = e;
  for (const e of ONBOARD_EFFECTS) effects[e.schema.id] = e;
  if (s.has("html")) for (const e of demoHtmlEffects()) effects[e.schema.id] = e;
  // `?state=stock`: the three stock HTML effects a fresh install ships (the copy flow's
  // sources). The fixture sample stays out unless `html` is asked for too.
  if (s.has("stock")) {
    for (const e of demoHtmlEffects()) {
      if (e.schema.id !== "html:fixture-sample") effects[e.schema.id] = e;
    }
  }
  // `?state=shadowed`: a built-in preset takes a name the owner's own preset already has, as a
  // new build's preset table can. The user key is shown as shadowed (D2.2, A8).
  if (s.has("shadowed")) {
    const fixture = effects["html:fixture-sample"];
    if (fixture) fixture.schema.presets = [{ name: "Calm", props: { ...fixture.defaults } }];
  }
  const profile = FAN_PROFILES[0];
  const fanModes: Record<string, FanMode> = {};
  for (const h of FAN_HEADERS) fanModes[h.id] = profile?.headers[h.id] ?? { mode: "bios" };
  const favorites = new Set(EFFECTS.filter((e) => e.summary.favorite).map((e) => e.schema.id));
  // A preview (#579) shows the checklist at work, and remembers nothing.
  let onboarded = !previewActive() && onboardingDone();
  if (s.has("persist") && !previewActive()) {
    try {
      if (window.localStorage.getItem(DEMO_ONBOARDED_KEY) === "1") onboarded = true;
    } catch {
      // Not remembered.
    }
  }
  const sceneScenarios = applySceneScenarios(DEMO_SCENES, DEMO_LIGHTS);
  // `?state=presets`: the group that plays Aurora plays it with the first preset's values, so the
  // strip lights that key (0.14.0: a group's own values are what run, not the layout's effect).
  if (s.has("presets")) {
    const dusk = seededPresets().aurora?.[0];
    if (dusk) {
      for (const scene of sceneScenarios.scenes) {
        for (const group of scene.groups) {
          if (group.plays.type === "effect" && group.plays.effect === "aurora") {
            group.plays = { type: "effect", effect: "aurora", props: { ...dusk.props } };
          }
        }
      }
    }
  }
  const everyDevice = DEVICES.map((d) => ({ ...d, zones: d.zones.map((z) => ({ ...z })) }));
  const stacks = revved(seededStacks(s, effects));
  const patterns = revved(seededPatterns(s));
  const chainScenarios = applyChainScenarios(
    DEMO_CHAINS.map((chain) => structuredClone(chain)),
    sceneScenarios.lights,
    sceneScenarios.scenes,
  );
  // `?state=patterns`: the case fans play `pattern:Intake`, so a pattern is in the library, on the
  // lights and in a scene at once. The inspector opens on it, and deleting it is refused by the
  // scene's own name.
  if (patterns["pattern:Intake"]) {
    for (const scene of chainScenarios.scenes) {
      const group = scene.groups.find((g) => g.id === "g-case");
      if (group) group.plays = { type: "effect", effect: "pattern:Intake", props: {} };
    }
  }
  // `?state=pattern-fits` and its siblings: a scene whose groups play a pattern, so the picker's
  // marks and the group's flags can be seen (demoScenarios has the four states).
  const patternScenarios = applyPatternScenarios(
    { scenes: chainScenarios.scenes, active: sceneScenarios.active },
    chainScenarios.lights,
  );
  const built: DemoState = {
    settings: { ...INITIAL_SETTINGS, rev: SEEDED_REV },
    onboardingComplete: onboarded,
    held: foundOnRescan() ? everyDevice : [],
    devices: chainZoneLengths(
      applyDeviceScenarios(DEVICES.map((d) => ({ ...d, zones: d.zones.map((z) => ({ ...z })) }))),
      chainScenarios.chains,
    ),
    effects,
    stacks,
    patterns,
    favorites,
    saved: {},
    userPresets: { ...(s.has("presets") ? seededPresets() : {}), ...seededStackPresets(stacks, effects) },
    activeEffect: "aurora",
    scenes: patternScenarios.scenes,
    activeScene: patternScenarios.active,
    lights: chainScenarios.lights,
    chains: chainScenarios.chains,
    setup: null,
    setupCounter: 0,
    fanModes,
    fanFloor: 20,
    fanHotLimits: { cpu_c: null, gpu_c: null, board_c: null },
    fanHotLimitsRev: 0,
    fanProfiles: FAN_PROFILES.map((p) => ({ ...p, rev: p.rev ?? SEEDED_REV, headers: { ...p.headers } })),
    activeProfile: profile?.name ?? "Default",
    fanOverrides: {},
    zonePanel: s.has("first-run"),
    serviceUp: !s.has("service-down"),
    conflicts: s.has("conflict") || s.has("conflict-clears") ? [{ kind: "signal_rgb", process: true, service: false }] : [],
    startedAt: Date.now(),
    // No display has a saved source yet: the daemon leaves the pump head alone.
    // `?state=display-saved` (or `vendor-blocked`) starts with a source saved, as a configured PC has.
    displayConfig: s.has("display-saved") || s.has("vendor-blocked") ? { ...DISPLAY_DEFAULT } : null,
    displayApiValue: null,
    // The daemon never opens a device it was not told to: both start with reads off.
    peripherals: PERIPHERALS.map((p) => ({ ...p, values: { ...p.values } })),
    drivers: untestedDriversScenario(),
    // `?state=reads-on` starts with reads allowed for every device, as a configured PC has.
    peripheralAccess: s.has("writes-on")
      ? Object.fromEntries(PERIPHERALS.map((p) => [p.info.id, { reads: true, writes: true }]))
      : s.has("reads-on")
      ? Object.fromEntries(PERIPHERALS.map((p) => [p.info.id, { reads: true, writes: false }]))
      : {},
    padProfileCreated: false,
    // A user effect file that did not load: the author sees why.
    // `?state=no-failed` has none, as most PCs do.
    failedEffects: s.has("no-failed") ? [] : [
      {
        file: "neon-grid.html",
        error: "the effect does not parse: effect html:neon-grid has no script",
      },
    ],
    // `?state=draft-running`: a draft is already on the lights when the page opens, as a reload
    // during a draft finds it.
    draft: s.has("draft-running") ? seededDraft() : null,
    draftSeeded: s.has("draft-running"),
    // `?state=draft-note`: the prior effect cannot be put back, so an ending says so.
    draftNote: s.has("draft-note")
      ? "the effect the draft took over from could not be restored: its file is gone, so the lights are black"
      : null,
    previews: 0,
    draftCalls: [],
    draftStopFailed: false,
    stackPreviewOwner: null,
    stackPreviewCalls: [],
    stackPreviewDropped: false,
    audioSource: { kind: "follow_default" },
    audioLeases: {},
    audioLeaseCounter: 0,
    whiteBalances: {},
    stressHeaders: null,
    stressDisplays: null,
    stressTempLabels: null,
  };
  // The two layout stress states change only their own sample data; every other state stays as it was.
  const {
    active, displays, fanHeaders, tempLabels, ...stress
  } = applyStressScenarios({
    devices: built.devices,
    lights: built.lights,
    chains: built.chains,
    scenes: built.scenes,
    active: built.activeScene,
    fanHeaders: FAN_HEADERS.map((h) => ({ ...h })),
    fanModes: built.fanModes,
    fanProfiles: built.fanProfiles,
    activeProfile: built.activeProfile,
    effects: built.effects,
    userPresets: built.userPresets,
    favorites: built.favorites,
    stacks: built.stacks,
    patterns: built.patterns,
    displays: [{ ...CHIONE_DISPLAY }],
    peripherals: built.peripherals,
    tempLabels: ["CPU", "GPU", "Board SYSTIN"],
  });
  return {
    ...built,
    ...stress,
    activeScene: active,
    stressHeaders: longNames() || many() ? fanHeaders : null,
    stressDisplays: longNames() || many() ? displays : null,
    stressTempLabels: longNames() ? tempLabels : null,
  };
}

let state: DemoState | null = null;
function st(): DemoState {
  if (!state) state = initialState();
  return state;
}

function fail(status: number, code: string, message: string, retryAfterMs?: number): never {
  throw new ApiFailure(status, code, message, retryAfterMs);
}

/** The daemon's `source_hash`: FNV-1a over the bytes, 16 hex characters. */
export function demoHash(source: string): string {
  let hash = 0xcbf29ce484222325n;
  const prime = 0x100000001b3n;
  const mask = 0xffffffffffffffffn;
  for (let i = 0; i < source.length; i++) {
    hash ^= BigInt(source.charCodeAt(i));
    hash = (hash * prime) & mask;
  }
  return hash.toString(16).padStart(16, "0");
}

/** A binary loop as the base64 the preview route answers with. */
function base64Of(buf: ArrayBuffer): string {
  const bytes = new Uint8Array(buf);
  let text = "";
  for (let i = 0; i < bytes.length; i += 0x8000) {
    text += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  }
  return btoa(text);
}

/**
 * `?state=source-error`: the source the editor opens throws on its first drawn frame, so the
 * preview's error, its list and its gutter can be seen (and tested) without typing.
 */
function withThrow(source: string): string {
  return source.replace(/(function draw\(\) \{\n)/, '$1    throw new Error("the ink ran out");\n');
}

/**
 * What the demo answers a preview with. The schema comes from the draft itself; an error is
 * reported where the source writes `throw` (the demo has no JavaScript engine, so a real
 * runtime's line is simulated there); the check's "never moves" warning is read from the
 * source; and the loop is the demo's generic one, as the daemon renders a draft.
 */
function previewAnswer(req: EffectPreviewRequest, s: DemoState): EffectPreviewResponse {
  s.previews += 1;
  (globalThis as { __preview?: unknown[] }).__preview?.push({
    at: Date.now(),
    html: req.html,
    props: req.props,
  });
  if (scenario().has("preview-busy")) {
    fail(503, "service_unavailable", "the daemon is already rendering 2 previews; try again shortly", 400);
  }
  const hash = demoHash(req.html);
  const id = `draft:${hash}`;
  const effect = parseUserEffect(id, req.html);
  const errors: EffectError[] = [];
  // `?state=preview-late-error`: the first draft draws, every later one fails the way a frame
  // callback that runs past its deadline does. The last good loop is what the editor keeps.
  if (scenario().has("preview-late-error") && s.previews > 1) {
    errors.push({
      message: "Error: the frame callback ran past its deadline and was stopped",
      line: 4,
      column: 1,
    });
  }
  const script = scriptBody(req.html);
  if (script) {
    script.body.split(/\r?\n/).forEach((text, i) => {
      if (!/^\s*throw\b/.test(text)) return;
      errors.push({
        message: "Error: the effect threw where the runtime stopped",
        line: i + 1,
        column: text.indexOf("throw") + 1,
      });
    });
  }
  const warnings: string[] = [];
  if (script && !/requestAnimationFrame/.test(script.body)) {
    warnings.push("the picture never moves: the effect asks for no more frames");
  }
  return {
    schema: { ...effect.schema, id },
    source_hash: hash,
    errors,
    warnings,
    thumbnail: base64Of(thumbnailBytes(id)),
  };
}

/** The draft `?state=draft-running` finds on the lights: the sample's source, no props. */
function seededDraft(): NonNullable<DemoState["draft"]> {
  const html = demoSource("html:fixture-sample")?.source ?? "";
  return { html, props: {}, hash: demoHash(html), leaseUntil: Date.now() + 15_000 };
}

/** The draft on the lights, as the daemon answers `GET`/`PUT`/`DELETE /effects/draft`. */
function draftStatus(s: DemoState): DraftStatus {
  if (s.draft && s.draft.leaseUntil <= Date.now()) s.draft = null;
  const draft = s.draft;
  // `?state=fast-draft`: the same beats, a few times quicker, so the states can be watched (and
  // tested) without waiting out a 5 s heartbeat and a 15 s lease. `?state=slow-draft` is a
  // second interval, so a test can tell that the beat follows the answer and not a constant.
  const fast = scenario().has("fast-draft");
  const slow = scenario().has("slow-draft");
  const heartbeat = fast ? 300 : slow ? 600 : 5000;
  const stack = draft?.stack;
  // A pattern draft's slot id is `draft:` + the pattern's id, as the daemon's is.
  const pattern = draft?.pattern;
  const id = stack ? stack.id : pattern ? `draft:${pattern.id}` : draft ? `draft:${draft.hash}` : "";
  return {
    active: draft !== null,
    ...(draft ? { id, source_hash: draft.hash } : {}),
    props: draft ? { ...draft.props } : {},
    lease_remaining_ms: draft ? Math.max(0, draft.leaseUntil - Date.now()) : 0,
    heartbeat_ms: heartbeat,
    lease_ms: fast ? 900 : 15000,
    ...(draft?.epoch !== undefined ? { epoch: draft.epoch, seq: draft.seq } : {}),
  };
}

/** Ends the draft and answers with the note the ending carries, when it has one. */
function endDraft(s: DemoState): DraftStatus {
  const note = s.draftNote ?? undefined;
  s.draftNote = null;
  s.draft = null;
  return {
    active: false,
    props: {},
    lease_remaining_ms: 0,
    heartbeat_ms: scenario().has("fast-draft") ? 300 : 5000,
    lease_ms: scenario().has("fast-draft") ? 900 : 15000,
    ...(note ? { note } : {}),
  };
}

/** What the demo answers for the white balances (#50): a copy, so a caller cannot mutate the state. */
function whiteBalancesAnswer(s: DemoState) {
  return {
    devices: Object.fromEntries(
      Object.entries(s.whiteBalances).map(([id, wb]) => [id, { ...wb }]),
    ),
  };
}

/** The daemon's own validation for one device's white balance (#50): every gain a finite 0..1. */
function checkWhiteBalance(wb: { red: number; green: number; blue: number }): void {
  for (const channel of ["red", "green", "blue"] as const) {
    const gain = (wb as Record<string, unknown>)[channel];
    if (typeof gain !== "number" || !Number.isFinite(gain) || gain < 0 || gain > 1) {
      fail(422, "validation", `${channel} gain must be 0..1, got ${String(gain)}`);
    }
  }
}

/** The daemon's caps (`crates/canvas-daemon/src/api/devices.rs`). */
const WHITE_BALANCE_MAX_DEVICES = 128;
const WHITE_BALANCE_MAX_ID_LEN = 256;

// ---- a slow device read (`?state=slow-read`) ----

/** When each open read started. */
const readStartedAt = new Map<string, number>();
/**
 * The devices the demo daemon keeps values for, with when each was read (Unix ms), like the
 * daemon's `peripheral-values.json` does (#127). A plain GET answers from them and never reads.
 */
const keptReads = new Map<string, number>();
/** True once the kept values were seeded, so a reload of the page does not seed them twice. */
let keptSeeded = false;
/** How long ago the seeded values were read: a daemon that read them a little while back. */
const SEEDED_AGE_MS = 3 * 60 * 1000;

/**
 * `?peripherals=unread` starts with nothing read, as a first run does: the page shows "Not read
 * yet" until Read again reads.
 */
function startsUnread(): boolean {
  if (typeof window === "undefined") return false;
  return new URLSearchParams(window.location.search).get("peripherals") === "unread";
}

/**
 * `?state=partial-read`: a read that comes back without some keys (the X6's third DPI stage and its
 * LED colour), as a device that answered only part of its report does (#276). The page must show
 * those two as not read, never as a default. `?state=partial-read:<key>+<key>` leaves out the keys named.
 */
const PARTIAL_READ_MISSING = ["dpi-stage-3", "led-colour"];

/** The values a read reports: all of them, or all but the keys `?state=partial-read` leaves out. */
function reportedValues(values: Props): Props {
  const out = { ...values };
  for (const name of scenario()) {
    if (name === "partial-read") for (const key of PARTIAL_READ_MISSING) delete out[key];
    // `partial-read:dpi-stage-count+active-profile` leaves out the keys it names.
    if (name.startsWith("partial-read:")) for (const key of name.slice("partial-read:".length).split("+")) delete out[key];
  }
  return out;
}

/** Seeds the kept values the first time a peripheral is asked about. */
function seedKeptReads(devices: DemoPeripheral[]): void {
  if (keptSeeded) return;
  keptSeeded = true;
  if (startsUnread()) return;
  const asleep = scenario().has("asleep");
  for (const device of devices) {
    // A mouse that is asleep has not been read: it answers only a Read again, with the adapter's words.
    if (asleep && device.info.kind === "mouse") continue;
    keptReads.set(device.info.id, Date.now() - SEEDED_AGE_MS);
  }
}
/** Opening, waking, then five reports a little under a second apart. */
const OPEN_MS = 700;
const WAKE_MS = 1500;
const REPORT_MS = 900;
const REPORTS = 5;
const SLOW_READ_TOTAL_MS = OPEN_MS + WAKE_MS + REPORT_MS * REPORTS;

/** What the daemon's read route would say for this device now. */
function readProgressNow(id: string): ReadProgress {
  const started = readStartedAt.get(id);
  if (started === undefined) return { stage: "idle", done: 0, total: 0 };
  const t = Date.now() - started;
  if (t < OPEN_MS) return { stage: "opening", done: 0, total: 0 };
  if (t < OPEN_MS + WAKE_MS) return { stage: "waking", done: 0, total: 0 };
  const done = Math.min(REPORTS, Math.floor((t - OPEN_MS - WAKE_MS) / REPORT_MS));
  return { stage: "reading", done, total: REPORTS };
}

// ---- simulated sensors and fans ----

function temps(): { cpu: number; gpu: number; board: number; t: number } {
  const t = (Date.now() - st().startedAt) / 1000;
  return {
    cpu: 47 + 7 * (0.5 + 0.5 * Math.sin(t / 9)),
    gpu: 40 + 3 * Math.sin(t / 13),
    board: 34 + 1.4 * Math.sin(t / 17),
    t,
  };
}

function tempFor(source: { type: string; name?: string }): number {
  const r = temps();
  if (source.type === "cpu") return r.cpu;
  if (source.type === "gpu") return r.gpu;
  return r.board;
}

function interpolate(points: { temp_c: number; percent: number }[], temp: number): number {
  const first = points[0];
  const last = points[points.length - 1];
  if (!first || !last) return 0;
  if (temp <= first.temp_c) return first.percent;
  if (temp >= last.temp_c) return last.percent;
  for (let i = 1; i < points.length; i++) {
    const a = points[i - 1];
    const b = points[i];
    if (a && b && temp <= b.temp_c) {
      const f = (temp - a.temp_c) / (b.temp_c - a.temp_c);
      return a.percent + f * (b.percent - a.percent);
    }
  }
  return last.percent;
}

function validateMode(header: string, mode: FanMode, configured: number): void {
  // One floor rule for the editor and the demo backend: fan-rules.ts is tied to the spine's
  // constants by shared vectors, so the demo cannot drift from the daemon (#507).
  const floor = baseFloor(header, configured);
  if (mode.mode === "fixed") {
    if (mode.percent > 100) fail(422, "validation", `${header}: ${mode.percent}% is above 100%`);
    if (mode.percent < floor) {
      fail(422, "validation", `${header}: ${mode.percent}% is below the floor of ${floor}%`);
    }
  }
  if (mode.mode === "curve") {
    const n = mode.points.length;
    if (n < 2 || n > 8) fail(422, "validation", `${header}: a curve needs 2 to 8 points, got ${n}`);
    for (let i = 1; i < n; i++) {
      const a = mode.points[i - 1];
      const b = mode.points[i];
      if (a && b && b.temp_c <= a.temp_c) {
        fail(422, "validation", `${header}: curve points must be sorted by temperature with no repeats`);
      }
    }
    for (const p of mode.points) {
      if (p.percent < floor) {
        fail(422, "validation", `${header}: ${p.percent}% is below the floor of ${floor}%`);
      }
      if (p.percent > 100) fail(422, "validation", `${header}: ${p.percent}% is above 100%`);
    }
  }
}

/** Headers the chip reads and cannot drive: no duty, and the daemon refuses every mode but BIOS for them. */
const TACH_ONLY = ["pump_fan2"];

function fansStatus(): FansStatus {
  const s = st();
  const r = temps();
  const jitter = (i: number) => Math.sin(r.t * 1.7 + i * 2.1) * 9;
  // Issue #146: the owner's word on a header wins over the board table. With no word the
  // table decides, and the demo's table is the `unavailable:<id>` scenario.
  const table = unavailableHeaders();
  const headers: FanHeaderStatus[] = (s.stressHeaders ?? FAN_HEADERS).map((h, i) => {
    const mode = s.fanModes[h.id] ?? { mode: "bios" as const };
    let percent: number;
    if (mode.mode === "fixed") percent = mode.percent;
    else if (mode.mode === "curve") percent = interpolate(mode.points, tempFor(mode.source));
    else percent = 34 + (i % 3) * 4;
    const rpm = mode.mode === "bios" ? 980 + i * 60 + Math.round(jitter(i) * 4) : Math.round(percent * 17.5 + jitter(i));
    const override = s.fanOverrides[h.id];
    const available = override ?? !table.includes(h.id);
    return {
      id: h.id,
      label: h.label,
      rpm: available ? rpm : 0,
      pwm_percent: available ? Math.round(percent) : 0,
      mode,
      on_bios: available ? mode.mode === "bios" : true,
      override_reason: null,
      available,
      override_available: override ?? null,
    };
  }).map((h) => (TACH_ONLY.includes(h.id) ? { ...h, pwm_percent: null } : h));
  const labels = s.stressTempLabels ?? ["CPU", "GPU", "Board SYSTIN"];
  const temperatures: TempReading[] = [
    { source: { type: "cpu" }, label: labels[0] ?? "CPU", celsius: Math.round(r.cpu * 10) / 10 },
    { source: { type: "gpu" }, label: labels[1] ?? "GPU", celsius: Math.round(r.gpu * 10) / 10 },
    { source: { type: "board", name: "SYSTIN" }, label: labels[2] ?? "Board SYSTIN", celsius: Math.round(r.board * 10) / 10 },
  ];
  // Issue #130: the demo answers with the spine's defaults (7800X3D rated 89 °C,
  // GPU on the 88 °C fallback, board at 50 °C) and whatever the user set.
  const hotRow = (
    kind: HotLimitStatus["kind"],
    auto: number,
    rated: number | null,
    ceiling: number,
    user: number | null,
  ): HotLimitStatus => ({
    kind,
    limit_c: user ?? auto,
    user_set: user !== null,
    auto_c: auto,
    rated_max_c: rated,
    ceiling_c: ceiling,
    max_settable_c: ceiling - 2,
  });
  return applyStressFanStatus({
    chip: "NCT6687D-R @ 0xA20",
    chip_checked: true,
    chip_problem: null,
    gpu_fans_without_board: false,
    hardware_watchdog: null,
    headers,
    temps: temperatures,
    active_profile: s.activeProfile,
    profiles: s.fanProfiles.map((p) => p.name),
    profile_revs: Object.fromEntries(s.fanProfiles.map((p) => [p.name, p.rev ?? 0])),
    floor_percent: s.fanFloor,
    hot_limits_rev: s.fanHotLimitsRev,
    hot: [
      hotRow("cpu", 74, 89, 84, s.fanHotLimits.cpu_c),
      hotRow("gpu", 73, null, 83, s.fanHotLimits.gpu_c),
      hotRow("board", 50, null, 90, s.fanHotLimits.board_c),
    ],
  });
}

// ---- status ----

function statusNow(): Status {
  const s = st();
  const elapsedMs = Date.now() - s.startedAt;
  const waking = openRgbConnecting() || elapsedMs < wakingMs();
  const connected = waking ? 0 : s.devices.filter((d) => d.connected).length;
  // Every device the daemon knows about, connected or not: the editor draws one card per device
  // while the list is on its way.
  const total = waking ? 0 : s.devices.length;
  const down = !s.serviceUp;
  const fps = s.settings.fps;
  const jitter = Math.sin(Date.now() / 1700) * 0.12;
  const elapsed = (Date.now() - s.startedAt) / 1000;
  return applyStatusScenarios({
    version: APP_VERSION,
    power: s.settings.power,
    brightness: s.settings.brightness,
    fps_target: fps,
    fps_measured: Math.round((fps - Math.abs(jitter)) * 10) / 10,
    frame_time_ms: Math.round((1000 / fps) * 100) / 100,
    frames_rendered: Math.round((elapsed / 1000) * fps),
    parked: false,
    // An emptied device list is a machine with none: the status says so too.
    devices_connected: emptyArea("devices") ? 0 : connected,
    devices_total: emptyArea("devices") ? 0 : total,
    preview_subscribers: 1,
    active_scene: activeSceneOf(s) ? { id: s.activeScene, name: activeSceneOf(s)?.name ?? "" } : null,
    active_effects: activeSceneOf(s)
      ? sceneEffects(activeSceneOf(s) as Scene)
      : s.activeEffect
        ? [s.activeEffect]
        : [],
    openrgb: waking ? "connecting" : "connected",
    service: down ? "down" : "connected",
    service_down_ms: down ? 14000 + elapsed : null,
    conflicts: conflictClearsMs() > 0 && elapsed * 1000 > conflictClearsMs() ? [] : s.conflicts,
    show_zone_panel: s.zonePanel,
    onboarding_complete: s.onboardingComplete,
    faults: [],
  });
}

// ---- scenes ----

function activeSceneOf(s: DemoState): Scene | undefined {
  return s.scenes.find((scene) => scene.id === s.activeScene);
}

/** The effect ids a scene's groups play, in group order, without repeats. */
function sceneEffects(scene: Scene): string[] {
  const out: string[] = [];
  for (const group of scene.groups) {
    if (group.plays.type === "effect" && !out.includes(group.plays.effect)) out.push(group.plays.effect);
  }
  return out;
}

/** What `GET /scenes` answers: a group whose effect is gone is dark and says why, and a group
 *  past the scene's HTML limit is dark and says why (#370). */
function scenesAnswer(s: DemoState): ScenesResponse {
  const active = activeSceneOf(s);
  const effectOf = (g: Group) => (g.plays.type === "effect" ? g.plays.effect : null);
  const total = (active?.groups ?? []).reduce((n, g) => n + htmlRuntimesOf(s, effectOf(g)), 0);
  // The first SCENE_HTML_MAX runtimes run, in scene order; the rest say why they do not.
  let running = 0;
  return {
    active: s.activeScene,
    scenes: s.scenes,
    group_states: (active?.groups ?? []).map((g) => {
      const effect = effectOf(g);
      const pattern = effect !== null ? s.patterns[effect] : undefined;
      let failed: string | null = null;
      if (effect !== null && !s.effects[effect] && !s.stacks[effect] && !pattern) {
        failed = effect.startsWith(PATTERN_ID_PREFIX)
          ? `the pattern ${effect} is gone`
          : `the effect ${effect} is not installed`;
      } else {
        const runtimes = htmlRuntimesOf(s, effect);
        if (running + runtimes > SCENE_HTML_MAX) failed = htmlLimitSentence(total);
        else running += runtimes;
      }
      return {
        id: g.id,
        failed,
        // The fit flags of a group that plays a pattern (0.16.0); none for a canvas effect.
        fits: pattern ? patternFits(s, g) : [],
      };
    }),
  };
}

function sceneOrNotFound(s: DemoState, id: string): Scene {
  const scene = s.scenes.find((x) => x.id === id);
  if (!scene) fail(404, "not_found", `no scene ${id}`);
  return scene;
}

/** The rules the daemon's `validate_scene` keeps, answered as a 422. */
function checkScene(s: DemoState, scene: Scene): void {
  if ([...scene.name].length > 40) fail(422, "validation", `the name of scene ${scene.id} is over 40 characters`);
  const known = new Set(s.lights.map((l) => l.light.id));
  for (const group of scene.groups) {
    if ([...group.name].length > 40) fail(422, "validation", `the name of group ${group.id} is over 40 characters`);
    if (group.brightness > 100) fail(422, "validation", `the brightness of group ${group.id} is over 100`);
    for (const light of group.members) {
      if (!known.has(light)) fail(422, "validation", `group ${group.name} holds ${light}, which is not a light`);
    }
  }
  const problem = demoSceneProblem(scene);
  if (problem) fail(422, "validation", problem);
}

let demoSceneCounter = 0;

/**
 * A group id base from a group's name, as the daemon's `slug` makes it: every letter and digit
 * kept and lowered, every other run of characters one dash, and `scene` when nothing is left.
 */
function groupSlug(name: string): string {
  let out = "";
  for (const c of name) {
    if (/[\p{L}\p{N}]/u.test(c)) out += c.toLowerCase();
    else if (out !== "" && !out.endsWith("-")) out += "-";
  }
  out = out.replace(/-+$/, "");
  return out === "" ? "scene" : out;
}

/**
 * An id no group of `taken` holds: the base when it is free, else the base with a number on the
 * end (`fresh_id` in the daemon).
 */
function freshGroupId(base: string, taken: string[]): string {
  const held = new Set(taken);
  if (!held.has(base)) return base;
  for (let n = 2; ; n += 1) {
    const id = `${base}-${n}`;
    if (!held.has(id)) return id;
  }
}

/**
 * The daemon's move route in the demo (#368): the same rules and the same answer. The group's
 * lights are taken out of the target's other groups, a group left with no light goes, the group
 * lands at the end of the target, and a copy always gets a fresh id. A dry run answers the same
 * way and saves nothing.
 */
function moveGroupRoute(s: DemoState, fromId: string, groupId: string, body: GroupMove): GroupMoved {
  const from = sceneOrNotFound(s, fromId);
  const to = sceneOrNotFound(s, body.to);
  if (from.id === to.id) fail(422, "validation", "A group goes to another scene.");
  if (from.rev !== body.expected_rev_from) {
    fail(409, "conflict", `scene ${from.name} changed in another window (it is at revision ${from.rev})`);
  }
  if (to.rev !== body.expected_rev_to) {
    fail(409, "conflict", `scene ${to.name} changed in another window (it is at revision ${to.rev})`);
  }
  const moving = from.groups.find((g) => g.id === groupId);
  if (!moving) fail(404, "not_found", `no group ${groupId} in scene ${from.name}`);

  const taken: GroupTaken[] = [];
  const emptied: string[] = [];
  const kept: Group[] = [];
  for (const other of to.groups) {
    const gone = other.members.filter((m) => moving.members.includes(m));
    if (gone.length === 0) {
      kept.push(structuredClone(other));
      continue;
    }
    taken.push({ group_id: other.id, group_name: other.name, lights: gone });
    const left = other.members.filter((m) => !moving.members.includes(m));
    if (left.length === 0) emptied.push(other.name);
    else kept.push({ ...structuredClone(other), members: left });
  }
  // The id: a move keeps its own when the target is free of it; a copy always mints one that
  // neither scene holds.
  const held = body.copy
    ? [...kept.map((g) => g.id), ...from.groups.map((g) => g.id)]
    : kept.map((g) => g.id);
  const id = freshGroupId(moving.id, held);
  kept.push({ ...structuredClone(moving), id });

  const toAfter: Scene = { ...structuredClone(to), rev: to.rev + 1, groups: kept };
  const fromAfter: Scene = body.copy
    ? structuredClone(from)
    : {
        ...structuredClone(from),
        rev: from.rev + 1,
        groups: from.groups.filter((g) => g.id !== groupId).map((g) => structuredClone(g)),
      };
  const answer: GroupMoved = {
    group_id: id,
    saved: !body.dry_run,
    scenes: [fromAfter, toAfter],
    before: [structuredClone(from), structuredClone(to)],
    taken,
    emptied,
  };
  // Every scene that would be written passes the daemon's own checks before anything is
  // written, a dry run included: the HTML limit is the daemon's check (`check_html_limit` in
  // `crates/canvas-daemon/src/scenes.rs`), and its sentence is what the page shows on the row it
  // refuses. The daemon's sentence names no scene here: `check_saveable` gives it plain.
  if (!body.copy) {
    const count = sceneHtmlRuntimes(s, fromAfter);
    if (count > SCENE_HTML_MAX) fail(422, "validation", htmlLimitSentence(count));
  }
  const toCount = sceneHtmlRuntimes(s, toAfter);
  if (toCount > SCENE_HTML_MAX) fail(422, "validation", htmlLimitSentence(toCount));
  if (body.dry_run) return answer;
  // The write: both scenes land, as the daemon's one save does.
  s.scenes[s.scenes.indexOf(from)] = fromAfter;
  s.scenes[s.scenes.indexOf(to)] = toAfter;
  return answer;
}

/**
 * The daemon's whole-list write in the demo (#368 undo, #371 order): the order of the scene bar
 * and/or whole scenes, all checked before anything is written.
 */
function writeScenesRoute(s: DemoState, body: ScenesWrite): ScenesResponse {
  const ids = s.scenes.map((x) => x.id);
  // The shape first: every scene named once, and an order that names every scene once.
  const seen = new Set<string>();
  for (const item of body.scenes ?? []) {
    if (!ids.includes(item.scene.id)) {
      fail(422, "validation", `there is no scene with the id ${item.scene.id}`);
    }
    if (seen.has(item.scene.id)) fail(422, "validation", `the scene ${item.scene.id} is named twice`);
    seen.add(item.scene.id);
  }
  if (body.order) {
    const named = [...body.order].sort().join("|");
    if (named !== [...ids].sort().join("|")) {
      fail(422, "validation", "The order must name every scene once.");
    }
  }
  // Then the staleness of every revision and of the order.
  for (const item of body.scenes ?? []) {
    const now = s.scenes.find((x) => x.id === item.scene.id);
    if (now && now.rev !== item.expected_rev) {
      fail(409, "conflict", `scene ${now.name} changed in another window (it is at revision ${now.rev})`);
    }
  }
  if (body.expected_order && body.expected_order.join("|") !== ids.join("|")) {
    fail(409, "conflict", "the scenes were put in another order in another window");
  }
  // The write: the scenes land at the rev they are made from plus one.
  for (const item of body.scenes ?? []) {
    const at = s.scenes.findIndex((x) => x.id === item.scene.id);
    const saved: Scene = { ...structuredClone(item.scene), rev: s.scenes[at]!.rev + 1 };
    checkScene(s, saved);
    s.scenes[at] = saved;
  }
  if (body.order && body.order.join("|") !== ids.join("|")) {
    s.scenes = body.order
      .map((id) => s.scenes.find((x) => x.id === id))
      .filter((x): x is Scene => x !== undefined);
  }
  return scenesAnswer(s);
}

function createScene(s: DemoState, body: SceneCreate): Scene {
  const name = (body.name ?? "").trim();
  if (!name) fail(422, "validation", "a scene needs a name");
  demoSceneCounter += 1;
  const copy = body.copy_of ? sceneOrNotFound(s, body.copy_of) : null;
  // The groups a create asks for, as the daemon mints them: an id from each name, free of every
  // group id the scenes hold, and the shape it names (#504).
  const taken = s.scenes.flatMap((x) => x.groups.map((g) => g.id));
  const asked = copy ? [] : (body.groups ?? []);
  const scene: Scene = {
    id: `scene-${demoSceneCounter}`,
    name,
    rev: 1,
    groups: copy
      ? copy.groups.map((g, i) => ({ ...structuredClone(g), id: `g${demoSceneCounter}-${i + 1}` }))
      : asked.length > 0
        ? asked.map((g) => {
            const id = freshGroupId(groupSlug(g.name), taken);
            taken.push(id);
            const group: Group = {
              id,
              name: g.name,
              members: [...g.members],
              plays: structuredClone(g.plays),
              mode: g.mode ?? "flow_across",
              brightness: g.brightness ?? 100,
            };
            if (g.sequence) group.sequence = g.sequence;
            return group;
          })
        : [
            {
              id: `g${demoSceneCounter}-1`,
              name: "Everything",
              members: s.lights.map((l) => l.light.id),
              plays: { type: "off" },
              mode: "flow_across",
              brightness: 100,
            },
          ],
  };
  // The daemon's rules hold for a new scene too: a name over 40 characters is refused.
  checkScene(s, scene);
  s.scenes.push(scene);
  return scene;
}

function scenesRoute(s: DemoState, method: string, seg: string[], body: unknown): unknown {
  const bad = (): never => fail(404, "not_found", `no route ${method} /${seg.join("/")}`);
  if (seg.length === 1) {
    if (method === "GET") return scenesAnswer(s);
    if (method === "POST") return createScene(s, body as SceneCreate);
    if (method === "PUT") return writeScenesRoute(s, body as ScenesWrite);
    return bad();
  }
  if (seg[1] === "active") {
    if (method !== "PUT") return bad();
    const id = (body as { id: string }).id;
    sceneOrNotFound(s, id);
    s.activeScene = id;
    return scenesAnswer(s);
  }
  const id = seg[1] ?? "";
  const scene = sceneOrNotFound(s, id);
  if (seg.length === 2) {
    if (method === "PUT") {
      const put = body as ScenePut;
      if (put.scene.id !== id) fail(422, "validation", "the scene id in the body does not match the path");
      if (put.expected_rev !== scene.rev) {
        fail(409, "conflict", `scene ${scene.name} changed in another window (it is at revision ${scene.rev})`);
      }
      checkScene(s, put.scene);
      const saved: Scene = { ...structuredClone(put.scene), rev: scene.rev + 1 };
      s.scenes[s.scenes.indexOf(scene)] = saved;
      return saved;
    }
    if (method === "DELETE") {
      if (s.scenes.length === 1) fail(409, "conflict", "the last scene cannot be deleted");
      s.scenes = s.scenes.filter((x) => x.id !== id);
      if (s.activeScene === id) s.activeScene = s.scenes[0]?.id ?? "";
      return { ok: true };
    }
    return bad();
  }
  if (seg[2] === "groups" && seg.length === 5) {
    const group = scene.groups.find((g) => g.id === seg[3]);
    if (!group) fail(404, "not_found", `no group ${seg[3]} in scene ${scene.name}`);
    if (seg[4] === "move" && method === "POST") {
      return moveGroupRoute(s, id, seg[3]!, body as GroupMove);
    }
    if (seg[4] === "props" && method === "PATCH") {
      if (group.plays.type !== "effect") fail(422, "validation", `group ${group.name} plays nothing`);
      group.plays = { ...group.plays, props: { ...group.plays.props, ...(body as Props) } };
      // The daemon saves the write, bumps the scene's rev and answers the whole scene.
      scene.rev += 1;
      return structuredClone(scene);
    }
    if (seg[4] === "brightness" && method === "PUT") {
      const brightness = (body as { brightness: number }).brightness;
      if (!(brightness >= 0 && brightness <= 100)) fail(422, "validation", "brightness must be 0..=100");
      group.brightness = Math.round(brightness);
      // The daemon saves the write, bumps the scene's rev and answers the whole scene.
      scene.rev += 1;
      return structuredClone(scene);
    }
  }
  return bad();
}

/**
 * `?state=pattern-unplugged`: the DRAM sticks are out of the machine, so one kind of device has
 * no light connected at all - the device step still offers it and says so. The state itself is
 * untouched: this is how the lights read, not a change to them.
 */
function unpluggedLights(lights: LightView[]): LightView[] {
  if (!scenario().has("pattern-unplugged")) return lights;
  return lights.map((view) =>
    view.led_count === 8 && view.light.arrangement === "strip" ? { ...view, connected: false } : view,
  );
}

function lightsRoute(s: DemoState, method: string, seg: string[], body: unknown): unknown {
  if (seg.length === 1 && method === "GET") return { lights: unpluggedLights(s.lights) };
  if (seg[1] === "flash" && method === "POST") return { ok: true };
  if (seg.length === 2 && method === "DELETE") {
    const id = seg[1] ?? "";
    const view = s.lights.find((l) => l.light.id === id);
    if (!view) fail(404, "not_found", `no light ${id}`);
    if (driven(view.light.device_id)) {
      fail(409, "conflict", `the light ${id} is on a device the daemon drives; remove it through chain setup`);
    }
    const emptied: EmptiedGroup[] = [];
    s.lights.splice(s.lights.indexOf(view), 1);
    for (const scene of s.scenes) {
      for (const group of scene.groups) {
        if (!group.members.includes(id)) continue;
        group.members = group.members.filter((member) => member !== id);
        if (group.members.length === 0) {
          emptied.push({ scene_id: scene.id, group_id: group.id, name: group.name });
        }
      }
      // The scenes repair drops a group the light left empty.
      scene.groups = scene.groups.filter((group) => group.members.length > 0);
    }
    const answer: LightDeleted = { ok: true, id, emptied_groups: emptied };
    return answer;
  }
  if (seg.length === 2 && method === "PATCH") {
    const view = s.lights.find((l) => l.light.id === seg[1]);
    if (!view) fail(404, "not_found", `no light ${seg[1]}`);
    const patch = body as LightPatch;
    if ("name" in patch) {
      const name = (patch.name ?? "").trim();
      if (name) view.light.name = name;
      else delete view.light.name;
      const device = s.devices.find((d) => d.id === view.light.device_id);
      const zone = device?.zones.find((z) => z.index === view.light.zone_index);
      view.label = name || (device && zone ? `${device.name} · ${zone.name}` : view.label);
    }
    // A kind brings its shape, unless the patch names one too, as in the daemon (#845).
    if (patch.kind) {
      view.light.kind = patch.kind;
      view.light.arrangement = patch.kind === "fan" ? "ring" : "strip";
    }
    if (patch.arrangement) view.light.arrangement = patch.arrangement;
    if (typeof patch.reversed === "boolean") view.light.reversed = patch.reversed;
    // 0 resets to None, as the daemon's lights PATCH does, unless the light runs back: a
    // reversed light with no first LED starts on its last LED, so LED 0 has to be stored (#468).
    if (typeof patch.first_led === "number") {
      view.light.first_led =
        patch.first_led === 0 && !view.light.reversed ? undefined : patch.first_led;
    }
    return view;
  }
  return fail(404, "not_found", `no route ${method} /${seg.join("/")}`);
}

// ---- chains (0.15.0) ----

/** The zone's lights as the daemon lists them: the whole-zone light, or its parts. */
function zoneLights(s: DemoState, chain: ChainView): LightView[] {
  return s.lights.filter(
    (l) => l.light.device_id === chain.device_id && l.light.zone_index === chain.zone_index,
  );
}

/**
 * Puts the zone's lights in the lights list and in every group of every scene the way a commit
 * does: the parts in chain order stand where the zone's light stood, and each part takes the place
 * of the part at its position. A part that no longer exists leaves its group.
 */
/** A commit resizes the header to its parts' LEDs, so the device list reports that length too. */
function setZoneLeds(devices: DeviceInfo[], chain: ChainView, leds: number): void {
  const zone = devices.find((d) => d.id === chain.device_id)?.zones.find((z) => z.index === chain.zone_index);
  if (zone) zone.led_count = leds;
}

/** A set-up chain's zone has the parts' length (`?state=chains` seeds one as a commit leaves it). */
function chainZoneLengths(devices: DeviceInfo[], chains: ChainView[]): DeviceInfo[] {
  for (const chain of chains) if (chain.state === "set_up") setZoneLeds(devices, chain, chain.leds);
  return devices;
}

function replaceZoneLights(s: DemoState, chain: ChainView, parts: LightView[]): void {
  const before = zoneLights(s, chain);
  const oldIds = before.map((l) => l.light.id);
  const anchor = oldIds[0] ?? `${chain.device_id}#z${chain.zone_index}`;
  const ids = parts.map((part) => part.light.id);
  s.lights = s.lights.flatMap((l) => {
    if (!oldIds.includes(l.light.id)) return [l];
    return l.light.id === anchor ? parts : [];
  });
  for (const scene of s.scenes) {
    for (const group of scene.groups) {
      group.members = group.members.flatMap((id) => {
        if (id === anchor) return ids;
        const at = oldIds.indexOf(id);
        if (at < 0) return [id];
        const next = ids[at];
        return next ? [next] : [];
      });
    }
  }
}

/** The session a light or an ending names, or a 409: the daemon ends one that has gone stale. */
function checkSession(s: DemoState, body: { session: string }): void {
  if (!body || typeof body.session !== "string") fail(422, "validation", "a setup request names its session");
  if (!s.setup || s.setup.session !== body.session) {
    fail(409, "conflict", "the setup session has ended; open the header again");
  }
}

function chainsRoute(s: DemoState, method: string, seg: string[], body: unknown): unknown {
  const bad = (): never => fail(404, "not_found", `no route ${method} /${seg.join("/")}`);
  if (seg.length === 1 && method === "GET") return { chains: s.chains };

  const chain = s.chains.find(
    (c) => c.device_id === seg[1] && c.zone_index === Number(seg[2] ?? NaN),
  );
  if (!chain) fail(404, "not_found", `no resizable header ${seg[1] ?? ""} zone ${seg[2] ?? ""}`);
  if (seg[3] !== "setup") return bad();

  if (seg.length === 4) {
    if (method === "POST") {
      // One session at a time, as the daemon: another header's setup must be left first.
      if (s.setup) fail(409, "conflict", "another header is being set up; finish or leave it first");
      // `?state=chain-start-error`: the header does not answer the start, in the device's own words.
      if (scenario().has("chain-start-error")) {
        fail(503, "unavailable", "the header is busy: another lighting app holds it");
      }
      s.setupCounter += 1;
      const session = `demo-setup-${s.setupCounter}`;
      s.setup = { session, restore_to: chain.leds, runs: [] };
      const answer: SetupStarted = {
        session,
        restore_to: chain.leds,
        raised_to: chain.max_leds,
      };
      return answer;
    }
    if (method === "DELETE") {
      checkSession(s, body as SetupEmpty);
      s.setup = null;
      return { ok: true };
    }
    return bad();
  }

  const step = seg[4];
  if (step === "light" && method === "POST") {
    const light = body as SetupLight;
    checkSession(s, light);
    if (s.setup) s.setup.runs = light.runs;
    // A test page can read the runs the flow asked for: `window.__chainLight = []` before it.
    (globalThis as { __chainLight?: unknown[] }).__chainLight?.push({ at: Date.now(), runs: light.runs });
    return { ok: true };
  }

  if (step === "commit" && method === "POST") {
    const commit = body as SetupCommit;
    checkSession(s, commit);
    if (commit.parts.length === 0) fail(422, "validation", "a chain needs at least one part");
    let total = 0;
    // `copies` is a count and nothing more: 0 and above 32 are refused, 2 or more only for the
    // header's only part, and the LEDs are counted once (the daemon's `plan_commit`).
    commit.parts.forEach((part, i) => {
      if (part.copies === 0) fail(422, "validation", `part ${i + 1} is shown 0 times; count at least one orange light`);
      if (part.copies !== undefined && part.copies > 32) {
        fail(422, "validation", `part ${i + 1} is shown ${part.copies} times, and the app counts up to 32; count again`);
      }
    });
    if (commit.parts.length > 1 && commit.parts.some((part) => (part.copies ?? 1) > 1)) {
      fail(422, "validation", "a run that the header repeats has to be the only part on that header");
    }
    commit.parts.forEach((part, i) => {
      if (part.leds < 1) fail(422, "validation", `part ${i + 1} has no LEDs`);
      if ([...part.name].length > 40) {
        fail(422, "validation", `the name of part ${i + 1} is over 40 characters`);
      }
      total += part.leds;
    });
    if (total > chain.max_leds) {
      fail(422, "validation", `${total} ${ledWord(total)} is above the ${chain.max_leds} this header drives`);
    }
    // `?state=chain-error`: the resize the daemon would make fails, in the device's own words.
    if (scenario().has("chain-error")) {
      fail(500, "internal", "the header could not be resized: OpenRGB did not answer");
    }
    let start = 0;
    const parts: LightView[] = commit.parts.map((part, i) => {
      const view: LightView = {
        light: {
          id: `${chain.device_id}#z${chain.zone_index}p${i + 1}`,
          device_id: chain.device_id,
          zone_index: chain.zone_index,
          leds: { start, count: part.leds },
          name: part.name,
          arrangement: part.kind === "fan" ? "ring" : "strip",
          reversed: false,
          kind: part.kind,
          ...((part.copies ?? 1) > 1 ? { copies: part.copies } : {}),
        },
        led_count: part.leds,
        connected: true,
        label: part.name,
      };
      start += part.leds;
      return view;
    });
    replaceZoneLights(s, chain, parts);
    setZoneLeds(s.devices, chain, total);
    chain.state = "set_up";
    chain.leds = total;
    chain.parts = parts;
    s.setup = null;
    const answer: SetupCommitted = { lights: parts, final_leds: total };
    return answer;
  }

  if (step === "empty" && method === "POST") {
    const empty = body as SetupEmpty;
    checkSession(s, empty);
    const restore = s.setup?.restore_to ?? chain.leds;
    // An empty header is not a light: it goes back to its length and its LEDs are removed.
    replaceZoneLights(s, chain, []);
    chain.state = "empty";
    chain.leds = restore;
    chain.parts = [];
    s.setup = null;
    return { ok: true };
  }

  return bad();
}

// ---- effects ----

function effectOrNotFound(id: string): DemoEffect {
  const s = st();
  const stack = s.stacks[id];
  if (stack) return stackAsEffect(stack, s.effects);
  const pattern = patternOrNone(id);
  if (pattern) return patternAsEffect(pattern);
  const e = s.effects[id];
  if (!e) fail(404, "not_found", `no effect with id ${id}`);
  return e;
}

/** A stack by its id or its name, ignoring case, as the daemon's store finds it. */
function stackOrNotFound(id: string): Stack {
  const wanted = id.trim();
  const found = Object.values(st().stacks).find(
    (stack) =>
      stack.id.toLowerCase() === wanted.toLowerCase() ||
      stack.id.slice("stack:".length).toLowerCase() === wanted.toLowerCase(),
  );
  if (!found) fail(404, "not_found", `no stack with the id or name ${id}`);
  return found;
}

/** A pattern by its id or its name, ignoring case, as the daemon's store finds it. */
function patternOrNotFound(id: string): Pattern {
  const found = patternOrNone(id);
  if (!found) fail(404, "not_found", `no pattern with the id or name ${id}`);
  return found;
}

function patternOrNone(id: string): Pattern | null {
  const wanted = id.trim().toLowerCase();
  const name = (p: Pattern): string => p.id.slice(PATTERN_ID_PREFIX.length);
  return (
    Object.values(st().patterns).find(
      (p) => p.id.toLowerCase() === wanted || name(p).toLowerCase() === wanted,
    ) ?? null
  );
}

/**
 * The rules `validate_pattern` keeps, with the daemon's own sentences: the prefix and a name of 1
 * to 60 characters, 1 to 4096 LEDs, 1 to 256 frames, and exactly `built_on.led_count` colours in
 * every frame. A broken pattern is a 422 and leaves a running draft alone.
 */
function checkPattern(p: Pattern): void {
  if (!p.id.startsWith(PATTERN_ID_PREFIX)) {
    fail(422, "validation", `a pattern's id starts with "${PATTERN_ID_PREFIX}"`);
  }
  const name = p.id.slice(PATTERN_ID_PREFIX.length);
  if (name.trim().length === 0) fail(422, "validation", "a pattern needs a name");
  if ([...name].length > PATTERN_NAME_MAX) {
    fail(422, "validation", `a pattern's name is at most ${PATTERN_NAME_MAX} characters`);
  }
  const count = p.built_on.led_count;
  if (count < 1 || count > PATTERN_LEDS_MAX) {
    fail(422, "validation", `a pattern is built on 1 to ${PATTERN_LEDS_MAX} LEDs, not ${count}`);
  }
  if (p.frames.length === 0) fail(422, "validation", "a pattern needs a frame");
  if (p.frames.length > PATTERN_FRAMES_MAX) {
    fail(
      422,
      "validation",
      `a pattern holds at most ${PATTERN_FRAMES_MAX} frames, not ${p.frames.length}`,
    );
  }
  p.frames.forEach((frame, i) => {
    if (frame.colors.length !== count) {
      fail(
        422,
        "validation",
        `frame ${i + 1} has ${frame.colors.length} colours; the device it was built on has ${count} ${ledWord(count)}`,
      );
    }
  });
}

/** The library's `EffectSummary` for a pattern: a pattern has no settings, and says its kind. */
function patternEffectSummary(pattern: Pattern) {
  return {
    id: pattern.id,
    name: pattern.id.slice(PATTERN_ID_PREFIX.length),
    description: `Pattern, ${kindWords(pattern.built_on)}`,
    needs: { screen: false, audio: false },
    favorite: false,
    kind: "pattern" as const,
    built_on: { ...pattern.built_on },
  };
}

/**
 * The pattern as one `DemoEffect`, so the effect routes (detail, favourite, activate) serve it.
 * It has no properties: 0.16.0 gives a pattern no settings and no presets.
 */
function patternAsEffect(pattern: Pattern): DemoEffect {
  const summary = patternEffectSummary(pattern);
  return {
    schema: {
      id: pattern.id,
      name: summary.name,
      description: summary.description,
      needs: summary.needs,
      properties: [],
      presets: [],
    },
    defaults: {},
    summary,
  };
}

/** What `GET /scenes` says of a group that plays a pattern: one fit per member light. */
function patternFits(s: DemoState, group: Group): LightFit[] {
  const id = group.plays.type === "effect" ? group.plays.effect : undefined;
  const pattern = id ? s.patterns[id] : undefined;
  if (!pattern) return [];
  // The members the pattern lands on, in the group's order: `lightFits` leaves a light with no
  // LEDs out, because the daemon's `member_fits` leaves it out. A light whose device is unplugged
  // keeps its place and its LEDs in the run, as the daemon keeps them (#504).
  const members = group.members.flatMap((member) => {
    const light = s.lights.find((l) => l.light.id === member);
    return light ? [light] : [];
  });
  // A group with a sequence (#468) fits the pattern once to every member's LEDs joined end to
  // end, so every light reports the fit of that whole run, as the daemon does (`member_fits` in
  // crates/canvas-daemon/src/scenes.rs). Before #504 this was per light, and "One ring" on two
  // 40-LED fans said "Fits" where the daemon said "Stretched".
  return lightFits(pattern.built_on, members, group.sequence);
}

function currentProps(e: DemoEffect): Props {
  // The group that plays the effect has its own values (0.14.0); otherwise the saved ones sit on
  // the schema's defaults.
  const s = st();
  const scene = activeSceneOf(s);
  const group = scene?.groups.find(
    (g) => g.plays.type === "effect" && g.plays.effect === e.schema.id,
  );
  if (group && group.plays.type === "effect") return { ...group.plays.props };
  return { ...e.defaults, ...(s.saved[e.schema.id] ?? {}) };
}

function mergeProps(base: Props, over: Props): Props {
  const merged: Props = { ...base };
  for (const [k, v] of Object.entries(over)) {
    if (k in base) merged[k] = v as PropValue;
  }
  return merged;
}

function setActiveProps(over: Props): void {
  // A test can see that the editor never patches the active effect while a draft runs.
  (globalThis as { __patches?: unknown[] }).__patches?.push({ at: Date.now(), props: over });
  const s = st();
  if (!s.activeEffect) fail(422, "validation", "no effect is active");
  const e = effectOrNotFound(s.activeEffect);
  const next = mergeProps(currentProps(e), over);
  // The groups that play the effect carry the new values (0.14.0): the layout's one effect is
  // not what plays.
  const scene = activeSceneOf(s);
  for (const group of scene?.groups ?? []) {
    if (group.plays.type === "effect" && group.plays.effect === e.schema.id) {
      group.plays = { type: "effect", effect: e.schema.id, props: { ...next } };
    }
  }
  s.saved[e.schema.id] = next;
}

// ---- numeric displays ----

/** The display the CHIONE adapter finds: the pump head, four digits. */
function displayInfo(): DisplayInfo {
  // `?state=vendor-blocked`: ZEUS CAST holds the display, as the daemon's poll loop reports it.
  if (scenario().has("vendor-blocked")) return { ...CHIONE_DISPLAY, connected: false, blocked_by: "ZEUS CAST" };
  return { ...CHIONE_DISPLAY };
}

/** The value a display's source reads now, in the display's own unit. */
function displayReads(s: DemoState, config: DisplayConfig): { value: number | null; rpm: boolean } {
  const source = config.source;
  if (source.kind === "fixed") return { value: source.value, rpm: false };
  if (source.kind === "api") return { value: s.displayApiValue, rpm: false };
  if (source.kind === "cpu_temp") return { value: temps().cpu, rpm: false };
  if (source.kind === "gpu_temp") return { value: temps().gpu, rpm: false };
  if (source.kind === "board_temp") {
    const reading = fansStatus().temps.find(
      (t) => t.source.type === "board" && t.source.name === source.sensor,
    );
    return { value: reading?.celsius ?? null, rpm: false };
  }
  const header = fansStatus().headers.find((h) => h.id === source.header);
  // Issue #279: a header with no reading sends no value, as the daemon's own display does.
  return { value: header?.rpm ?? null, rpm: true };
}

/** What the display shows now: the value in its unit, rounded the way the adapter rounds it. */
function displayShown(s: DemoState, config: DisplayConfig): DisplayValue {
  const { value, rpm } = displayReads(s, config);
  const unit: DisplayUnit = config.unit;
  let out = value;
  // Only a sensor temperature is converted, as the daemon converts it: a fan speed is a count,
  // and a fixed or externally set number is shown as given.
  const fromSensor =
    config.source.kind === "cpu_temp" ||
    config.source.kind === "gpu_temp" ||
    config.source.kind === "board_temp";
  if (out !== null && fromSensor && unit === "fahrenheit") out = out * 9 / 5 + 32;
  if (out !== null) {
    const scale = rpm ? 1 : 10 ** config.decimals;
    out = Math.round(out * scale) / scale;
  }
  return {
    value: out,
    decimals: rpm ? 0 : config.decimals,
    unit,
    mode: rpm ? "fan_rpm" : "temperature",
    blink: config.blink_above !== null && out !== null && out >= config.blink_above,
  };
}

/** The displays the daemon would report. */
function displayList(): DisplayStatus[] {
  const s = st();
  const config = s.displayConfig ?? { ...DISPLAY_DEFAULT };
  const infos = s.stressDisplays ?? [displayInfo()];
  return infos.map((info, i) => {
    const own = i === 0 ? config : { ...config, device: info.id };
    return {
      info,
      config: own,
      // Nothing is written to a display before a source is saved for it.
      shown: i === 0 && s.displayConfig ? displayShown(s, own) : null,
      saved: i === 0 && s.displayConfig != null,
    };
  });
}

/** The daemon's own validation (crates/canvas-daemon/src/displays.rs). */
function validateDisplay(pathId: string, config: DisplayConfig): void {
  if (config.device !== pathId) {
    fail(422, "validation", `the device in the body (${config.device}) does not match the path (${pathId})`);
  }
  if (config.decimals > 1) {
    fail(422, "validation", `decimals must be 0 or 1, got ${config.decimals}`);
  }
  if (config.source.kind === "fan_rpm") {
    if (config.decimals !== 0) fail(422, "validation", "a fan RPM is shown with 0 decimals");
    if (!config.source.header.trim()) fail(422, "validation", "the fan header name is empty");
  }
  if (config.source.kind === "board_temp" && !config.source.sensor.trim()) {
    fail(422, "validation", "the board sensor name is empty");
  }
  if (config.source.kind === "fixed" && !Number.isFinite(config.source.value)) {
    fail(422, "validation", "the fixed value must be a finite number");
  }
  if (config.blink_above !== null && !Number.isFinite(config.blink_above)) {
    fail(422, "validation", "blink_above must be a finite number");
  }
}

// ---- peripherals ----

/** The daemon's own words when a peripheral's access is asked for. */
const READS_OFF = "Reads are off for this device.";
/** The daemon's words when reads are on and nothing has been read yet. */
const NOT_READ_YET = "The device's settings have not been read yet.";

/**
 * Checks one value against the property's kind, the way the adapter does: the key must be
 * one the device has, it must be writable, and the value must be inside its range.
 */
export function checkPeripheralValue(device: DemoPeripheral, key: string, value: PropValue): void {
  const def = device.schema.sections.flatMap((s) => s.properties).find((p) => p.key === key);
  if (!def) fail(422, "validation", "This device has no setting with that name. Pick one the page offers.");
  if (device.schema.read_only.includes(key)) {
    fail(422, "validation", `${def.label} cannot be changed.`);
  }
  const kind = def.kind;
  if (kind.type === "number" && value.type === "number") {
    if (value.value < kind.min || value.value > kind.max) {
      fail(422, "validation", `${def.label} is ${value.value}; it takes ${kind.min} to ${kind.max}.`);
    }
    if (kind.step > 0 && ((value.value - kind.min) / kind.step) % 1 !== 0) {
      fail(422, "validation", `${def.label} is ${value.value}; it takes steps of ${kind.step}.`);
    }
    return;
  }
  if (kind.type === "choice" && value.type === "choice") {
    if (!kind.options.includes(value.value)) {
      fail(422, "validation", `${def.label} does not offer that option. Pick one the page offers.`);
    }
    return;
  }
  if (kind.type === "color" && value.type === "color") return;
  if (kind.type === "bool" && value.type === "bool") return;
  if (kind.type === "hue" && value.type === "hue") return;
  // An angle takes its own value, or the hue a preset saved before the kind existed carries:
  // the same degrees read on, the lift the daemon's preset fitter gives a saved preset. The
  // peripheral adapters are stricter — their check refuses a hue on an angle — so this arm is
  // the demo's own preset-shaped leniency, not something a device would take.
  if (kind.type === "angle" && (value.type === "angle" || value.type === "hue")) return;
  // A saved number for an angle reads as the same degrees (clamped to 0..360, as the old
  // number reader did).
  if (kind.type === "angle" && value.type === "number" && Number.isFinite(value.value)) return;
  fail(422, "validation", `${def.label} does not take that kind of value. Pick another value.`);
}

// ---- effect import ----

/** The daemon's own limit on an imported effect. */
const IMPORT_MAX_BYTES = 1024 * 1024;

/** The names Windows reserves, as the daemon's file name check lists them. */
const RESERVED_NAMES = [
  "con",
  "prn",
  "aux",
  "nul",
  "com1",
  "com2",
  "com3",
  "com4",
  "com5",
  "com6",
  "com7",
  "com8",
  "com9",
  "lpt1",
  "lpt2",
  "lpt3",
  "lpt4",
  "lpt5",
  "lpt6",
  "lpt7",
  "lpt8",
  "lpt9",
];

/**
 * The file name check the daemon runs before it writes anything: letters, digits, spaces,
 * `-`, `_` and `.`, ending in `.html`, and no folder and no reserved name.
 */
function checkFileName(fileName: string): string {
  const trimmed = fileName.trim();
  if (trimmed.length === 0) fail(422, "validation", "the file name is empty");
  if (trimmed !== fileName) fail(422, "validation", `"${fileName}" has a space at either end`);
  for (const ch of trimmed) {
    const ok = /[a-zA-Z0-9]/.test(ch) || ch === " " || ch === "-" || ch === "_" || ch === ".";
    if (!ok) {
      fail(422, "validation", `"${fileName}" may only hold letters, digits, spaces, '-', '_' and '.'`);
    }
  }
  if (trimmed.includes("..")) fail(422, "validation", `"${fileName}" must not hold '..'`);
  if (!trimmed.toLowerCase().endsWith(".html")) {
    fail(422, "validation", `"${fileName}" must end in .html`);
  }
  const stem = trimmed.slice(0, trimmed.length - ".html".length);
  if (stem.length === 0) fail(422, "validation", `"${fileName}" needs a name before .html`);
  if (stem.endsWith(" ") || stem.endsWith(".")) {
    fail(422, "validation", `"${fileName}" must not end in a space or a dot`);
  }
  const base = stem.split(".")[0] ?? stem;
  if (RESERVED_NAMES.includes(base.toLowerCase())) {
    fail(422, "validation", `"${fileName}" is a name Windows keeps for itself`);
  }
  return trimmed;
}

// ---- the audio source (#166): the picker list, the pick, and the live test ----
//
// The demo answers the three routes from the pick in state: an endpoint list
// (Speakers, Voicemeeter Input as the default output, a Microphone input), a
// resolved current source, and a live test state with a moving peak and bands,
// so the panel can be seen and screenshotted outside the host.

const DEMO_AUDIO_ENDPOINTS = [
  { id: "demo-speakers", flow: "render" as const, name: "Speakers (Realtek Audio)", is_default: false, state: "active" as const },
  { id: "demo-voicemeeter", flow: "render" as const, name: "Voicemeeter Input", is_default: true, state: "active" as const },
  { id: "demo-mic", flow: "capture" as const, name: "Microphone", is_default: true, state: "active" as const },
];

function demoResolvedSource(source: AudioSource): ResolvedAudioSource {
  if (source.kind === "endpoint") {
    const ep = DEMO_AUDIO_ENDPOINTS.find((e) => e.id === source.id);
    const def = DEMO_AUDIO_ENDPOINTS.find((e) => e.flow === "render" && e.is_default);
    if (ep) return { requested: source, endpoint_id: ep.id, name: ep.name, flow: ep.flow, fallback: null };
    return {
      requested: source,
      endpoint_id: def?.id ?? null,
      name: def?.name ?? null,
      flow: def?.flow ?? source.flow,
      fallback: def ? { reason: "picked_missing" } : null,
    };
  }
  const def = DEMO_AUDIO_ENDPOINTS.find((e) => e.flow === "render" && e.is_default);
  return {
    requested: source,
    endpoint_id: def?.id ?? null,
    name: def?.name ?? null,
    flow: def?.flow ?? null,
    fallback: null,
  };
}

function demoAudioSources(s: DemoState): AudioSources {
  const endpoints: AudioSources["endpoints"] = DEMO_AUDIO_ENDPOINTS.map((e) => ({ ...e }));
  // Like the daemon, the saved device is listed while it is away (#880).
  const saved = s.audioSource;
  if (saved.kind === "endpoint" && !endpoints.some((e) => e.id === saved.id)) {
    endpoints.push({ id: saved.id, flow: saved.flow, name: saved.name_hint || "Saved device", is_default: false, state: "not_connected" });
  }
  return { endpoints, current: demoResolvedSource(s.audioSource) };
}

/** A moving peak and bands, so the meter visibly moves between polls. */
function demoAudioTestState(s: DemoState, lease: { listen: boolean }): AudioTestState {
  const current = demoResolvedSource(s.audioSource);
  const t = Date.now() / 400;
  const peak = 0.35 + 0.3 * Math.sin(t);
  const bands = Array.from({ length: 32 }, (_, i) => {
    const base = 0.15 + 0.45 * Math.max(0, Math.sin(t + i * 0.35));
    return Math.min(1, base * (1 + 0.2 * Math.sin(t * 1.7 + i * 0.11)));
  });
  const isInput = current.requested.kind === "endpoint" && current.requested.flow === "capture";
  const status = isInput && !lease.listen ? "not_listening" : "live";
  return {
    status,
    source: current,
    sample_rate: 48000,
    channels: 2,
    bits_per_sample: 32,
    format_tag: 3,
    peak: status === "live" ? peak : null,
    peak_db: status === "live" ? 20 * Math.log10(Math.max(peak, 1e-6)) : null,
    bands: status === "live" ? bands : [],
    packets: 10n,
    silent_packets: 0n,
  };
}

// ---- router ----

export async function demoRequest(method: string, path: string, body: unknown): Promise<unknown> {
  // Yield once, as a network call would, so callers see the same async behaviour. The `slow`
  // scenario makes every answer take long enough for the editor's skeletons to show.
  await new Promise((resolve) => setTimeout(resolve, answerDelayMs()));
  // The daemon does not answer at all: the call fails, as a call to a daemon that is not
  // running fails.
  if (daemonDown()) fail(0, "unreachable", "canvas-rgb did not answer. It may be stopped, or the browser was not allowed to read its reply.");
  // Every write is refused.
  if (method !== "GET" && saveError()) {
    fail(
      500,
      "internal",
      "Couldn't save. Windows would not let canvas-rgb write its settings file. Try again. If it keeps failing, report the problem.",
    );
  }

  const url = new URL(path, "http://demo.invalid");
  const pathname = decodeURIComponent(url.pathname);
  if (!pathname.startsWith(BASE)) fail(404, "not_found", `no route ${method} ${pathname}`);
  const seg = pathname.slice(BASE.length).split("/").filter(Boolean);
  // The shipped stock effects ride in their own chunk (#929): load them only when this page's
  // scenario seeds them or the request names one, and before the state is first built, so
  // `initialState` seeds the real three. A normal page load never fetches them.
  if (scenario().has("html") || scenario().has("stock") || seg.some((part) => isStockEffectId(part))) {
    await loadStockEffects();
  }
  const s = st();
  const bad = (): never => fail(404, "not_found", `no route ${method} ${pathname}`);

  const head = seg[0];
  // The loading states: an area's GETs can be held, made to fail or made to come back empty,
  // so the editor's placeholder, error and empty states can be seen (see demoScenarios).
  if (method === "GET" && head && head !== "status") {
    const area =
      head === "effects" && seg.length === 2 && seg[1] !== "active"
        ? "effect"
        : head === "peripherals" && seg.length === 2
          ? "peripheral"
          : // A thumbnail is held on its own (`hold:thumbnail:<ms>`), so a picture can be late
            // while the effect list and the detail around it have arrived.
            head === "effects" && seg.length === 3 && seg[2] === "thumbnail"
            ? "thumbnail"
            : head;
    // A thumbnail is also an effects read: `hold:effects` and `fail:effects` still reach it, as
    // they did before it had its own flag.
    const wait = area === "thumbnail" ? Math.max(holdMs("thumbnail"), holdMs("effects")) : holdMs(area);
    if (wait > 0) await new Promise((resolve) => setTimeout(resolve, wait));
    // The daemon's own words: the route that failed and why, the way the service says it.
    if (failsArea(area) || (area === "thumbnail" && failsArea("effects"))) fail(500, "internal", `Could not read the ${area}: the request came back with an error.`);
    if (emptyArea(area)) {
      if (area === "peripherals") return { peripherals: [] };
      if (area === "devices") return { devices: [] };
      if (area === "displays") return [];
      if (area === "effects") return { effects: [], active: null, failed: [] };
    }
  }
  // The daemon is up and its render engine is not answering (#241): the status route is
  // the one that says so, the way the daemon does.
  if (head === "status") {
    if (engineDown()) fail(503, "service_unavailable", "the render engine is not answering");
    return method === "GET" ? statusNow() : bad();
  }

  if (head === "output") {
    const out = () => ({ power: s.settings.power, brightness: s.settings.brightness, warmth: s.settings.warmth });
    if (method === "GET") return out();
    if (method === "PATCH") {
      const b = body as { power?: "running" | "paused" | null; brightness?: number | null; warmth?: number | null };
      if (typeof b.warmth === "number" && (b.warmth < 1800 || b.warmth > 6500)) {
        fail(422, "validation", `warmth must be 1800..=6500 K, got ${b.warmth}`);
      }
      if (b.power) s.settings.power = b.power;
      if (typeof b.brightness === "number") s.settings.brightness = Math.max(0, Math.min(100, b.brightness));
      if (typeof b.warmth === "number") s.settings.warmth = b.warmth;
      // The daemon saves an output change in the settings, so their revision moves with it (#473).
      s.settings.rev = (s.settings.rev ?? 0) + 1;
      return out();
    }
    return bad();
  }


  if (head === "hardware") {
    if (seg.length === 1 && method === "GET") {
      return applyStressHardware(hardwareScenario());
    }
    return bad();
  }

  if (head === "drivers") {
    if (seg.length === 1 && method === "GET") {
      return { drivers: applyStressDrivers(s.drivers.map((d) => ({ ...d }))) };
    }
    if (seg.length === 2 && method === "PUT") {
      const id = seg[1] ?? "";
      const driver = s.drivers.find((d) => d.id === id);
      if (!driver) fail(404, "not_found", `no untested driver with the id ${id}`);
      const on = Boolean((body as { on?: boolean }).on);
      if (on && driver.blocked_reason) fail(409, "conflict", driver.blocked_reason);
      driver.on = on;
      driver.waiting = false;
      driver.changed_from_release = null;
      driver.last_error = null;
      return applyStressDrivers([{ ...driver }])[0]!;
    }
    return bad();
  }

  if (head === "devices") {
    if (seg.length === 2 && seg[1] === "unknown" && method === "GET") {
      return applyStressUnknownDevices(unknownDevicesScenario());
    }
    if (seg.length === 1 && method === "GET") {
      // A rescan (the onboarding's "Rescan" asks with ?rescan=1) finds what was held back.
      if (url.searchParams.get("rescan") === "1" && s.held.length > 0) {
        s.devices = s.held;
        s.held = [];
      }
      const waking = openRgbConnecting() || Date.now() - s.startedAt < wakingMs();
      return { devices: waking ? [] : s.devices };
    }
    if (seg.length === 5 && seg[2] === "zones" && method === "PATCH") {
      const id = seg[1] ?? "";
      const zoneIndex = Number(seg[3]);
      const device = s.devices.find((d) => d.id === id);
      const zone = device?.zones.find((z) => z.index === zoneIndex);
      if (!device || !zone) fail(404, "not_found", `no zone ${zoneIndex} on ${id}`);
      const count = (body as { led_count: number }).led_count;
      if (!zone.resizable) fail(422, "validation", `${zone.name} is not resizable`);
      if (count < zone.min_leds || count > zone.max_leds) {
        fail(422, "validation", `${zone.name}: ${count} ${ledWord(count)} is outside ${zone.min_leds} to ${zone.max_leds}`);
      }
      zone.led_count = count;
      return { ok: true };
    }
    if (seg.length === 3 && seg[2] === "identify" && method === "POST") {
      const id = seg[1] ?? "";
      const device = s.devices.find((d) => d.id === id);
      if (!device) fail(404, "not_found", `no device ${id}`);
      if (!device.connected) fail(503, "service_unavailable", `${device.name} is not connected`);
      // A test page can collect the requests: `window.__identify = []` before the walk.
      (globalThis as { __identify?: unknown[] }).__identify?.push({ id, at: Date.now(), ...(body as object) });
      return { ok: true };
    }
    if (seg.length === 3 && seg[2] === "white-balance") {
      // As the daemon: the device need not be connected or known, the gains are kept by id.
      const id = seg[1] ?? "";
      if (id.length === 0 || new TextEncoder().encode(id).length > WHITE_BALANCE_MAX_ID_LEN) {
        fail(422, "validation", `a device id is 1..=${WHITE_BALANCE_MAX_ID_LEN} bytes`);
      }
      if (method === "PUT") {
        const wb = body as { red: number; green: number; blue: number };
        checkWhiteBalance(wb);
        if (wb.red === 1 && wb.green === 1 && wb.blue === 1) {
          // Neutral is stored as no entry.
          delete s.whiteBalances[id];
          return whiteBalancesAnswer(s);
        }
        if (!(id in s.whiteBalances) && Object.keys(s.whiteBalances).length >= WHITE_BALANCE_MAX_DEVICES) {
          fail(422, "validation", `at most ${WHITE_BALANCE_MAX_DEVICES} devices can carry a white balance`);
        }
        s.whiteBalances[id] = { red: wb.red, green: wb.green, blue: wb.blue };
        return whiteBalancesAnswer(s);
      }
      if (method === "DELETE") {
        delete s.whiteBalances[id];
        return whiteBalancesAnswer(s);
      }
      return bad();
    }
    return bad();
  }

  if (head === "white-balance") {
    if (seg.length === 1 && method === "GET") return whiteBalancesAnswer(s);
    return bad();
  }

  if (head === "effects") {
    if (seg.length === 1 && method === "GET") {
      const list = Object.values(s.effects)
        .filter((e) => !isHiddenEffect(e.schema.id))
        .map((e) => ({ ...e.summary, favorite: s.favorites.has(e.schema.id) }));
      // A saved stack is in the library after the user effects (D95.4.2).
      for (const stack of Object.values(s.stacks)) {
        list.push({
          ...stackEffectSummary(stack, s.effects),
          favorite: s.favorites.has(stack.id),
          // A stack is drawn on the canvas: it is a canvas effect, as the daemon says.
          kind: "canvas",
        });
      }
      // A pattern is an effect too (0.16.0): it says its kind and what it was built on.
      for (const pattern of Object.values(s.patterns)) {
        list.push({ ...patternEffectSummary(pattern), favorite: s.favorites.has(pattern.id) });
      }
      return { effects: list, active: s.activeEffect, failed: s.failedEffects };
    }
    if (seg[1] === "inspect" && method === "POST") {
      const sc = scenario();
      // `?state=import-refused`: `full.html` passes the check and its import is refused.
      if (sc.has("import-refused") && (body as EffectInspectRequest).file_name === "full.html") {
        const answer: EffectInspectResponse = { ok: true, diagnostics: [], omitted: 0 };
        return answer;
      }
      if (sc.has("import-findings")) {
        const answer: EffectInspectResponse = {
          ok: true,
          diagnostics: [
            { severity: "warning", lines: [12, 20, 31], more_lines: 0, column: 3, code: "text", kind: "missing_api", message: "Text is not drawn (lines 12, 20 and 31)." },
            { severity: "warning", lines: [18], more_lines: 0, column: 3, code: "ctx_filter", kind: "missing_api", message: "Canvas filters (such as blur) are ignored; the rest still draws (line 18)." },
            { severity: "warning", lines: [22], more_lines: 0, column: 3, code: "fetch", kind: "missing_api", message: "Network requests (fetch) are not available (line 22)." },
          ],
          omitted: 0,
        };
        return answer;
      }
      if (sc.has("import-findings-clash")) {
        const answer: EffectInspectResponse = {
          ok: true,
          diagnostics: [
            { severity: "warning", lines: [12, 16], more_lines: 0, column: 3, code: "text", kind: "missing_api", message: "Text is not drawn (lines 12 and 16)." },
            { severity: "warning", lines: [19], more_lines: 0, column: 3, code: "local_storage", kind: "missing_api", message: "Saved browser storage (localStorage) is not available (line 19)." },
          ],
          omitted: 0,
          clash: { kind: "name_taken", message: "An effect is already called Ink Drop." },
        };
        return answer;
      }
      if (sc.has("import-findings-many")) {
        const answer: EffectInspectResponse = {
          ok: true,
          diagnostics: [
            { severity: "error", lines: [8], more_lines: 0, column: 3, code: "runtime_error", kind: "runtime", message: "line 8, col 3: ReferenceError: missingHelper is not defined" },
            { severity: "warning", lines: [3], more_lines: 0, column: 1, code: "external_script", kind: "missing_api", message: "Scripts loaded from outside this file are skipped (line 3)." },
            { severity: "warning", lines: [4], more_lines: 0, column: 1, code: "module_script", kind: "missing_api", message: "Module scripts run as ordinary scripts, so import and export do not work (line 4)." },
            { severity: "warning", lines: [6, 12, 15], more_lines: 0, column: 3, code: "text", kind: "missing_api", message: "Text is not drawn, and measureText is not available (lines 6, 12 and 15)." },
            { severity: "warning", lines: [10], more_lines: 0, column: 3, code: "ctx_filter", kind: "missing_api", message: "Canvas filters (such as blur) are ignored; the rest still draws (line 10)." },
            { severity: "warning", lines: [14], more_lines: 0, column: 3, code: "ctx_round_rect", kind: "missing_api", message: "roundRect is not available (line 14)." },
            { severity: "warning", lines: [17], more_lines: 0, column: 3, code: "ctx_arc_to", kind: "missing_api", message: "arcTo is not available (line 17)." },
            { severity: "warning", lines: [19], more_lines: 0, column: 3, code: "ctx_is_point_in_path", kind: "missing_api", message: "isPointInPath is not available (line 19)." },
            { severity: "warning", lines: [21], more_lines: 0, column: 3, code: "ctx_create_pattern", kind: "missing_api", message: "Repeating image patterns (createPattern) are not available (line 21)." },
            { severity: "warning", lines: [24, 28, 30], more_lines: 41, column: 3, code: "local_storage", kind: "missing_api", message: "Saved browser storage (localStorage) is not available (lines 24, 28, 30 and 41 more)." },
            { severity: "warning", lines: [33], more_lines: 0, column: 3, code: "fetch", kind: "missing_api", message: "Network requests (fetch) are not available (line 33)." },
            { severity: "warning", lines: [36], more_lines: 0, column: 3, code: "xml_http_request", kind: "missing_api", message: "Network requests (XMLHttpRequest) are not available (line 36)." },
            { severity: "warning", lines: [39], more_lines: 0, column: 3, code: "web_socket", kind: "missing_api", message: "Live network connections (WebSocket) are not available (line 39)." },
            { severity: "warning", lines: [42], more_lines: 0, column: 3, code: "engine_zone", kind: "missing_api", message: "Device zone controls (engine.zone) are not available (line 42)." },
            { severity: "warning", lines: [45], more_lines: 0, column: 3, code: "meter", kind: "missing_api", message: "SignalRGB meters (Meter) are not available (line 45)." },
          ],
          omitted: 0,
        };
        return answer;
      }
      if (sc.has("import-name-taken")) {
        const answer: EffectInspectResponse = {
          ok: true,
          diagnostics: [],
          omitted: 0,
          clash: { kind: "name_taken", message: "An effect is already called Ink Drop." },
        };
        return answer;
      }
      const answer: EffectInspectResponse = { ok: true, diagnostics: [], omitted: 0 };
      return answer;
    }
    if (seg[1] === "import" && method === "POST") {
      const req = body as ImportEffect;
      // A `name` of the person's makes the file name and the title, as the daemon does.
      const fileName = checkFileName(req.name === undefined ? req.file_name : `${slugOf(req.name)}.html`);
      const html = req.name === undefined ? req.html : withTitle(req.html, req.name);
      (globalThis as { __imports?: unknown[] }).__imports?.push({
        file_name: fileName,
        replace: req.replace,
        at: Date.now(),
      });
      if (req.html.length > IMPORT_MAX_BYTES) {
        fail(422, "validation", `the effect is ${req.html.length} bytes; the limit is ${IMPORT_MAX_BYTES}`);
      }
      if (scenario().has("import-refused") && req.file_name === "full.html") {
        fail(422, "validation", "the effects folder already holds 500 files; delete one first");
      }
      const id = `html:${fileName.slice(0, fileName.length - ".html".length)}`;
      const existing = s.effects[id];
      const stem = fileName.slice(0, fileName.length - ".html".length);
      const shipped = isStockEffectId(`html:${stem.toLowerCase()}`);
      const taken = req.name === undefined ? shipped && !req.over_shipped : !!existing;
      // `?state=import-name-taken`: the file's name is one an effect already has.
      if (taken || (req.name === undefined && scenario().has("import-name-taken"))) {
        fail(409, "name_taken", `An effect is already called ${existing?.summary.name ?? "Ink Drop"}.`);
      }
      // `?state=import-clash`: another window saved the file between this window's read of the
      // list and its Save, so the route refuses a write that did not ask to replace.
      if (!req.replace && (existing || scenario().has("import-clash"))) {
        fail(409, "conflict", `${req.file_name} is already installed; ask for a replace to overwrite it`);
      }
      const effect = parseUserEffect(id, html);
      s.effects[id] = effect;
      s.saved[id] = { ...effect.defaults };
      const answer: ImportEffectResponse = { effect: { ...effect.summary }, replaced: !!existing };
      return answer;
    }
    if (seg[1] === "active" && seg[2] === "props" && method === "PATCH") {
      if (s.activeEffect?.startsWith("stack:")) {
        fail(409, "conflict", `${s.activeEffect} is a stack; change its values in the stack builder, not with this route`);
      }
      setActiveProps(body as Props);
      return { ok: true };
    }
    if (seg[1] === "preview" && seg.length === 2 && method === "POST") {
      return previewAnswer(body as EffectPreviewRequest, s);
    }
    if (seg[1] === "draft" && seg.length === 2) {
      if (method === "GET") {
        // A reload during a draft finds the slot still there. The scenario seeds it once, so a
        // Stop is not undone by the next read.
        if (scenario().has("draft-running") && !s.draftSeeded) {
          s.draftSeeded = true;
          s.draft = seededDraft();
        }
        return draftStatus(s);
      }
      if (method === "PUT") {
        const req = body as DraftRequest;
        const call = {
          method,
          at: Date.now(),
          props: { ...req.props },
          htmlBytes: req.html.length,
          stack: req.stack,
          pattern: req.pattern?.id,
          epoch: req.epoch,
          seq: req.seq,
        };
        s.draftCalls.push(call);
        (globalThis as { __draft?: unknown[] }).__draft?.push(call);
        // A stack draft (D95.4.5): the same epoch/seq rule as the preview, and a dropped PUT
        // answers 200 `applied: false`.
        if (req.stack) {
          const lease = scenario().has("fast-draft") ? 900 : 15_000;
          const epoch = req.epoch ?? "";
          const seq = req.seq ?? 0;
          // `?state=stack-beat-fail`: the first beat starts the draft, the rest fail, so the
          // expiring banner and its countdown can be seen on a stack (D95.5.8).
          if (scenario().has("stack-beat-fail") && s.draft !== null) {
            fail(503, "service_unavailable", "the draft could not be renewed");
          }
          let applied = true;
          if (s.draft?.stack && s.draft.epoch === epoch && seq <= (s.draft.seq ?? 0)) applied = false;
          if (applied) {
            if (s.draft === null) s.draftStopFailed = false;
            s.draft = {
              html: "",
              props: {},
              hash: demoHash(`${req.stack.id}|${JSON.stringify(req.stack.layers.map((layer) => [layer.id, layer.effect]))}`),
              leaseUntil: Date.now() + lease,
              stack: req.stack,
              epoch,
              seq,
            };
          }
          return { ...draftStatus(s), applied };
        }
        if (req.html.length > IMPORT_MAX_BYTES) {
          fail(422, "validation", `the draft is ${req.html.length} bytes; the limit is ${IMPORT_MAX_BYTES}`);
        }
        // A pattern draft (0.16.0): the same epoch/seq rule as a stack's, and the pattern's own
        // colours go on the lights of its kind. Exactly one of html, stack and pattern is set.
        if (req.pattern) {
          if (req.html.length > 0) {
            fail(422, "validation", "a draft carries exactly one of html, stack and pattern");
          }
          checkPattern(req.pattern);
          const lease = scenario().has("fast-draft") ? 900 : 15_000;
          const epoch = req.epoch ?? "";
          const seq = req.seq ?? 0;
          let applied = true;
          if (s.draft?.pattern && s.draft.epoch === epoch && seq <= (s.draft.seq ?? 0)) applied = false;
          if (applied) {
            if (s.draft === null) s.draftStopFailed = false;
            s.draft = {
              html: "",
              props: {},
              hash: demoHash(
                `${req.pattern.id}|${JSON.stringify(req.pattern.frames[0]?.colors ?? [])}`,
              ),
              leaseUntil: Date.now() + lease,
              pattern: structuredClone(req.pattern),
              epoch,
              seq,
            };
          }
          // The daemon's own note when no device of the pattern's kind is plugged in: the editor
          // still opens on it, and says why the lights it would paint are dark.
          const document = req.pattern;
          const plugged = unpluggedLights(s.lights).some(
            (view) =>
              view.connected &&
              view.led_count === document.built_on.led_count &&
              view.light.arrangement === document.built_on.arrangement,
          );
          return {
            ...draftStatus(s),
            applied,
            ...(plugged ? {} : { note: NO_DEVICE_OF_KIND }),
          };
        }
        // `?state=draft-beat-fail`: the first beat starts the draft, the rest fail, so the
        // expiring banner and the daemon's own restore can be seen.
        if (scenario().has("draft-beat-fail") && s.draft !== null) {
          fail(503, "service_unavailable", "the draft could not be renewed");
        }
        const hash = demoHash(req.html);
        // A draft that does not parse leaves a running draft alone, as the daemon's does.
        parseUserEffect(`draft:${hash}`, req.html);
        const lease = scenario().has("fast-draft") ? 900 : 15_000;
        // An HTML draft orders by its epoch and sequence as a stack's does (#917): a dropped
        // PUT answers 200 `applied: false` and leaves the running draft alone. A caller that
        // sends no epoch keeps the old unconditional behavior.
        const epoch = req.epoch ?? "";
        const seq = req.seq ?? 0;
        let applied = true;
        if (req.epoch !== undefined && s.draft?.epoch === epoch && seq <= (s.draft.seq ?? 0)) applied = false;
        if (applied) {
          // A new draft gets its own one refused Stop (`?state=draft-stop-fail`).
          if (s.draft === null) s.draftStopFailed = false;
          s.draft = {
            html: req.html,
            props: { ...req.props },
            hash,
            leaseUntil: Date.now() + lease,
            ...(req.epoch !== undefined ? { epoch, seq } : {}),
          };
        }
        return { ...draftStatus(s), applied };
      }
      if (method === "DELETE") {
        const call = { method, at: Date.now(), epoch: url.searchParams.get("epoch") };
        s.draftCalls.push(call);
        (globalThis as { __draft?: unknown[] }).__draft?.push(call);
        // `?state=draft-stop-fail`: the first Stop cannot restore the prior effect, so the
        // restore-error state and its Retry can be seen. The next Stop goes through.
        if (scenario().has("draft-stop-fail") && !s.draftStopFailed) {
          s.draftStopFailed = true;
          fail(503, "service_unavailable", "the previous effect could not be restored; try again");
        }
        // A Stop from a page that does not own the draft ends nothing, as the daemon's does.
        const epoch = url.searchParams.get("epoch");
        if (epoch !== null && s.draft !== null && s.draft.epoch !== epoch) {
          return { ...draftStatus(s), applied: false };
        }
        return epoch === null ? endDraft(s) : { ...endDraft(s), applied: true };
      }
      return bad();
    }
    const id = seg[1] ?? "";
    if (seg.length === 3 && seg[2] === "source" && method === "GET") {
      const found = demoSource(id);
      // `?state=source-fail`: the file cannot be read, as a locked or moved file answers.
      if (scenario().has("source-fail")) {
        const name = found ? found.file_name.replace(/\.html$/, "") : "this effect";
        fail(
          500,
          "internal",
          `The file for ${name} could not be read: another program may be using it, or this app is not allowed to open it. Close any program that has the file open, then try again.`,
        );
      }
      if (!found) {
        fail(404, "not_found", `${id} is a built-in effect written in Rust; it has no HTML source to edit`);
      }
      const source = scenario().has("source-error") ? withThrow(found.source) : found.source;
      return { source, file_name: found.file_name };
    }
    if (seg.length === 2 && method === "GET") {
      const e = effectOrNotFound(id);
      return {
        schema: e.schema,
        favorite: s.favorites.has(id),
        user_presets: (s.userPresets[id] ?? []).map((p) => ({ ...p, props: { ...p.props } })),
        props: currentProps(e),
      };
    }
    if (seg.length >= 3 && seg[2] === "presets") {
      const e = effectOrNotFound(id);
      const list = (s.userPresets[id] ??= []);
      const taken = (name: string, except?: string) =>
        [...e.schema.presets, ...list].some(
          (p) => p.name.toLowerCase() === name.toLowerCase() && p.name.toLowerCase() !== except?.toLowerCase(),
        );
      const clean = (raw: string): string => {
        const name = raw.trim();
        if (name.length === 0) fail(422, "validation", "a preset needs a name");
        if ([...name].length > 40) fail(422, "validation", "a preset name is at most 40 characters");
        return name;
      };
      const answer = () => ({ user_presets: list.map((p) => ({ ...p, props: { ...p.props } })) });
      if (seg.length === 3 && method === "POST") {
        const req = body as PresetCreate;
        const name = clean(req.name);
        if (taken(name)) fail(409, "conflict", `${name} is already a preset of this effect`);
        list.push({ name, props: { ...req.props } });
        return answer();
      }
      const name = seg[3] ?? "";
      const at = list.findIndex((p) => p.name === name);
      if (seg.length === 4 && method === "PUT") {
        const req = body as PresetReplace;
        const rename = req.rename_to == null ? null : clean(req.rename_to);
        const found = list[at];
        if (!found) fail(404, "not_found", `no preset named ${name}`);
        if (JSON.stringify(found.props) !== JSON.stringify(req.expected)) {
          fail(409, "conflict", `${name} was changed in another window`);
        }
        if (rename && taken(rename, name)) fail(409, "conflict", `${rename} is already a preset of this effect`);
        found.props = { ...req.props };
        if (rename) found.name = rename;
        return answer();
      }
      if (seg.length === 4 && method === "DELETE") {
        if (at < 0) fail(404, "not_found", `no preset named ${name}`);
        list.splice(at, 1);
        return answer();
      }
      return bad();
    }
    if (seg.length === 3 && seg[2] === "thumbnail" && method === "GET") {
      const stack = s.stacks[id];
      if (stack) return stackThumbnailBytes(stack, wholeLightsCanvas(s.lights, s.devices));
      effectOrNotFound(id);
      return demoThumbnail(id);
    }
    if (seg.length === 3 && seg[2] === "defaults" && method === "PATCH") {
      // The effect's starting values: what the next group to play it starts from. A group that
      // already plays it keeps its own values; no scene changes.
      const e = effectOrNotFound(id);
      if (id.startsWith("stack:")) fail(409, "conflict", `${id} is a stack; its values live in the stack builder`);
      const props = body as Props;
      s.saved[id] = { ...(s.saved[id] ?? {}), ...props };
      return { ok: true, id, props: { ...e.defaults, ...s.saved[id] } };
    }
    if (seg.length === 3 && seg[2] === "activate" && method === "POST") {
      const e = effectOrNotFound(id);
      // `?state=activate-fail`: the file saved but the effect would not start, the one failure
      // that must not leave a draft on the lights while the editor says it is saved.
      if (scenario().has("activate-fail")) {
        fail(503, "service_unavailable", "the effect could not start: the engine is busy");
      }
      const req = body as { props?: Props; preset?: string | null; groups?: string[] };
      const isStack = id.startsWith("stack:");
      // A stack's values are its layers' own (D95.4.3): there is no `effects.saved` entry.
      let base: Props = isStack ? { ...e.defaults } : { ...e.defaults, ...(s.saved[id] ?? {}) };
      if (req.preset) {
        const want = req.preset.toLowerCase();
        const preset = [...e.schema.presets, ...(s.userPresets[id] ?? [])].find((p) => p.name.toLowerCase() === want);
        if (!preset) fail(404, "not_found", `no preset named ${req.preset}`);
        // A preset sits on the defaults, never on the saved values.
        base = { ...e.defaults, ...preset.props };
      }
      // An activate ends a running draft without putting the old effect back.
      s.draft = null;
      const next = mergeProps(base, req.props ?? {});
      s.activeEffect = id;
      // Scenes: the effect plays on the groups asked for (every group when none is named). The
      // starting values are written by PATCH /effects/{id}/defaults and nothing else.
      const scene = activeSceneOf(s);
      if (scene) {
        const at =
          req.groups && req.groups.length > 0
            ? req.groups.map((name) => {
                const found = scene.groups.find(
                  (g) => g.name.toLowerCase() === name.toLowerCase() || g.id === name,
                );
                if (!found) fail(404, "not_found", `scene ${scene.name} has no group named ${name}`);
                return found;
              })
            : scene.groups;
        for (const group of at) group.plays = { type: "effect", effect: id, props: next };
        const html = scene.groups.reduce(
          (n, group) => n + htmlRuntimesOf(s, group.plays.type === "effect" ? group.plays.effect : null),
          0,
        );
        if (html > SCENE_HTML_MAX) {
          fail(422, "validation", htmlLimitSentence(html));
        }
      }
      return { ok: true };
    }
    if (seg.length === 3 && seg[2] === "favorite" && method === "PUT") {
      effectOrNotFound(id);
      const fav = (body as { favorite: boolean }).favorite;
      if (fav) s.favorites.add(id);
      else s.favorites.delete(id);
      return { ok: true };
    }
    if (seg.length === 2 && method === "DELETE") {
      if (id.startsWith("stack:")) {
        fail(409, "conflict", `${id} is a stack; delete it with DELETE /api/v1/stacks/${encodeURIComponent(id.slice("stack:".length))}`);
      }
      if (!id.startsWith("html:")) {
        fail(422, "validation", `${id} is not a user effect; only html: effects can be deleted`);
      }
      const e = s.effects[id];
      if (!e) fail(404, "not_found", `no user effect with the id ${id}`);
      delete s.effects[id];
      delete s.saved[id];
      // The presets go with the effect unless the query keeps them.
      if (url.searchParams.get("keep_presets") !== "true") delete s.userPresets[id];
      s.favorites.delete(id);
      if (s.activeEffect === id) s.activeEffect = null;
      return { ok: true };
    }
    return bad();
  }

  if (head === "peripherals") {
    const flags = scenario();
    const padFirst =
      flags.has("pad-receiver") ||
      flags.has("pad-bluetooth") ||
      flags.has("pad-offline") ||
      flags.has("pad-no-profile");
    const infoFor = (p: DemoPeripheral) => {
      if (p.info.kind !== "game_controller") return { ...p.info };
      if (flags.has("pad-bluetooth")) {
        return { ...p.info, connection: "bluetooth" as const, location: "ble:2dc8:6012", connected: true, battery: 90, charging: false };
      }
      if (flags.has("pad-offline")) {
        return { ...p.info, connection: null, location: "hid:2dc8", connected: false, battery: null, charging: false };
      }
      return { ...p.info };
    };
    const ordered = padFirst
      ? [...s.peripherals].sort((a, b) => (a.info.kind === "game_controller" ? -1 : b.info.kind === "game_controller" ? 1 : 0))
      : s.peripherals;
    if (seg.length === 1 && method === "GET") {
      return { peripherals: ordered.map(infoFor) };
    }
    const id = seg[1] ?? "";
    const device = s.peripherals.find((p) => p.info.id === id);
    if (!device) {
      fail(404, "not_found", "The device is no longer there. Connect it again, then pick it from the list.");
    }
    const shownInfo = infoFor(device);
    const access = s.peripheralAccess[id] ?? { reads: false, writes: false };
    const isPadBt = device.info.kind === "game_controller" && flags.has("pad-bluetooth");
    const isPadOffline = device.info.kind === "game_controller" && flags.has("pad-offline");
    const isPadNoProfile =
      device.info.kind === "game_controller" && flags.has("pad-no-profile") && !s.padProfileCreated;
    // The stage of the read that is open: answers at once, like the daemon's route.
    if (seg.length === 3 && seg[2] === "read" && method === "GET") return readProgressNow(id);
    if (seg.length === 3 && seg[2] === "profile" && method === "POST") {
      const req = (body ?? {}) as { dry_run?: boolean };
      if (!access.writes) {
        fail(422, "validation", `Changes are off for ${device.info.name}. Turn on Change first.`);
      }
      if (!access.reads) {
        fail(422, "validation", `Changes need reads for ${device.info.name}. Turn on Read first.`);
      }
      if (!isPadNoProfile) {
        fail(422, "validation", "This controller already has saved profile data, so nothing was written.");
      }
      if (!req.dry_run) {
        s.padProfileCreated = true;
        keptReads.set(id, Date.now());
      }
      return {
        created: !req.dry_run,
        mode: "DInput",
        backup: req.dry_run ? undefined : "8bitdo-ultimate-2-profile-demo.txt",
        message: req.dry_run
          ? "Ready to save a default profile for the mode the controller is in (DInput). Nothing was written."
          : "Saved. Turn the controller off and on to check that it kept it. The old image was saved to peripheral-backups/8bitdo-ultimate-2-profile-demo.txt.",
      };
    }
    if (seg.length === 2 && method === "GET") {
      const detail: PeripheralDetail = {
        info: shownInfo,
        schema: isPadNoProfile ? { ...device.schema, sections: [], read_only: [], unreported: [] } : device.schema,
        values: {},
        access,
        problem: READS_OFF,
      };
      seedKeptReads(s.peripherals);
      // A plain GET never reads the device (#127): it answers from what is kept, or says nothing
      // has been read. Only `?fresh=true` (Read again) reads.
      const readsDevice = access.reads && url.searchParams.get("fresh") === "true" && !isPadBt && !isPadOffline;
      // `?state=slow-read`: the read goes through its stages, as a mouse that has to wake does.
      if (readsDevice && slowRead()) {
        readStartedAt.set(id, Date.now());
        await new Promise((resolve) => setTimeout(resolve, SLOW_READ_TOTAL_MS));
        readStartedAt.delete(id);
      }
      if (isPadNoProfile) {
        detail.problem =
          "This controller has no saved profile for the mode it is in (DInput), so there are no settings to show and its ring lights cannot be set.";
        return detail;
      }
      if (isPadBt) {
        const readAt = keptReads.get(id) ?? Date.now() - SEEDED_AGE_MS;
        detail.problem =
          "Over Bluetooth the pad sends its buttons, sticks, triggers and battery only. Its profiles, button map and stick ranges can be read and changed through the 2.4G receiver or a USB cable.";
        if (access.reads) {
          detail.values = reportedValues(device.values);
          detail.read_at_ms = readAt as unknown as bigint;
          detail.read_from = "receiver_or_cable";
        }
        return detail;
      }
      if (access.reads) {
        if (readsDevice) {
          // A mouse that is asleep answers nothing: the adapter says so.
          if (flags.has("asleep") && device.info.kind === "mouse") {
            detail.problem = "The mouse is asleep. Move it, then try again.";
          } else {
            detail.values = reportedValues(device.values);
            keptReads.set(id, Date.now());
            detail.problem = null;
          }
        } else if (keptReads.has(id)) {
          detail.values = reportedValues(device.values);
          detail.problem = null;
        } else {
          detail.problem = NOT_READ_YET;
        }
        // The daemon sends a number; the generated type says bigint for a u64.
        const readAt = keptReads.get(id);
        if (readAt !== undefined && detail.problem === null) {
          detail.read_at_ms = readAt as unknown as bigint;
          detail.read_from = device.info.connection ?? undefined;
        }
      }
      return detail;
    }
    if (seg.length === 2 && method === "PATCH") {
      if (!access.writes) {
        fail(422, "validation", `Changes are off for ${device.info.name}. Turn on Change first.`);
      }
      if (!access.reads) {
        fail(422, "validation", `Changes need reads for ${device.info.name}. Turn on Read first.`);
      }
      const props = body as Props;
      for (const [key, value] of Object.entries(props)) {
        checkPeripheralValue(device, key, value);
      }
      Object.assign(device.values, props);
      return props;
    }
    if (seg.length === 3 && seg[2] === "access" && method === "PUT") {
      const next = body as PeripheralAccess;
      if (next.writes && !next.reads) {
        fail(422, "validation", "Changes need reads as well. Turn on Read first.");
      }
      // Only a change of `reads` forgets the kept values; the first access after a start is not a
      // change, and a change of `writes` keeps them (as the daemon's `apply` does).
      const before = s.peripheralAccess[id];
      if (before && before.reads !== !!next.reads) keptReads.delete(id);
      s.peripheralAccess[id] = { reads: !!next.reads, writes: !!next.writes };
      return s.peripheralAccess[id];
    }
    return bad();
  }

  if (head === "patterns") {
    if (seg.length === 1 && method === "GET") {
      const answer: PatternsResponse = {
        patterns: Object.values(s.patterns)
          .slice()
          .sort((a, b) => a.id.localeCompare(b.id)),
      };
      return answer;
    }
    const id = seg[1] ?? "";
    if (seg.length === 2 && method === "GET") {
      return structuredClone(patternOrNotFound(id));
    }
    if (seg.length === 2 && method === "PUT") {
      const next = body as Pattern;
      // A save never renames: the path is the id, and the body has to agree with it.
      const name = id.startsWith(PATTERN_ID_PREFIX) ? id.slice(PATTERN_ID_PREFIX.length) : id;
      const pathId = `${PATTERN_ID_PREFIX}${name}`;
      if (next.id !== pathId) {
        fail(
          422,
          "validation",
          `the id in the body is ${next.id}; the path is ${pathId}, and a save never renames`,
        );
      }
      checkPattern(next);
      const clash = Object.values(s.patterns).find(
        (p) =>
          p.id !== next.id &&
          p.id.slice(PATTERN_ID_PREFIX.length).toLowerCase() === name.toLowerCase(),
      );
      if (clash) fail(409, "conflict", `${name} is already another pattern's name, ignoring case`);
      // The whole document is kept: a second frame, a motion other than none and any later field
      // go back out as they came in, as the daemon's file keeps them.
      // The demo's documents carry a revision, as the daemon's do (#473). The query is not
      // checked here: the demo answers like a daemon older than #473, so preview mode never
      // refuses a save, and a page that names a revision still gets the next one back.
      s.patterns[next.id] = structuredClone({
        ...next,
        rev: (s.patterns[next.id]?.rev ?? 0) + 1,
      });
      return structuredClone(s.patterns[next.id]);
    }
    if (seg.length === 2 && method === "DELETE") {
      const pattern = patternOrNotFound(id);
      const playing = s.scenes.filter((scene) =>
        scene.groups.some((g) => g.plays.type === "effect" && g.plays.effect === pattern.id),
      );
      if (playing.length > 0 && url.searchParams.get("force") !== "true") {
        const names = playing.map((scene) => scene.name).join(", ");
        fail(
          409,
          "conflict",
          `${pattern.id.replace(/^pattern:/, "")} plays in ${names}. Delete it anyway and the groups that play it go dark.`,
        );
      }
      delete s.patterns[pattern.id];
      const favorite_removed = s.favorites.delete(pattern.id);
      delete s.userPresets[pattern.id];
      if (s.activeEffect === pattern.id) s.activeEffect = null;
      // A draft of the deleted pattern ends first, as the daemon's does.
      if (s.draft?.pattern?.id === pattern.id) s.draft = null;
      const answer: DeletePatternResponse = { ok: true, id: pattern.id, favorite_removed };
      return answer;
    }
    return bad();
  }

  if (head === "stacks") {
    // `PUT/DELETE /stacks/preview` first: it is a static route beside `{id}` (PR B).
    if (seg[1] === "preview" && seg.length === 2) {
      if (method === "PUT") {
        const req = body as StackPreviewRequest;
        const call = { at: Date.now(), epoch: req.epoch, seq: req.seq, applied: true };
        s.stackPreviewCalls.push(call);
        (globalThis as { __stackPreview?: unknown[] }).__stackPreview?.push({ ...call, stack: req.stack });
        if (scenario().has("stack-preview-busy")) {
          fail(503, "service_unavailable", "the daemon is already rendering 2 previews; try again shortly", 400);
        }
        let applied = true;
        if (scenario().has("stack-dropped") && !s.stackPreviewDropped) {
          s.stackPreviewDropped = true;
          applied = false;
          s.stackPreviewOwner = { epoch: req.epoch, seq: req.seq + 1 };
        } else if (
          s.stackPreviewOwner &&
          s.stackPreviewOwner.epoch === req.epoch &&
          req.seq <= s.stackPreviewOwner.seq
        ) {
          applied = false;
        } else {
          s.stackPreviewOwner = { epoch: req.epoch, seq: req.seq };
        }
        call.applied = applied;
        const detail = stackDetail(req.stack, scenario(), s.effects);
        const answer: StackPreviewResponse = {
          applied,
          epoch: s.stackPreviewOwner?.epoch ?? req.epoch,
          seq: s.stackPreviewOwner?.seq ?? req.seq,
          layers: detail.layers.map((layer) => ({
            id: layer.id,
            status: layer.status,
            ...(layer.status === "missing_effect" ? { error: `no effect with the id ${req.stack.layers.find((entry) => entry.id === layer.id)?.effect ?? ""}` } : {}),
          })),
          running: applied,
        };
        return answer;
      }
      if (method === "DELETE") {
        const epoch = url.searchParams.get("epoch");
        // A page that does not own the preview drops nothing, as the daemon's does.
        if (epoch !== null && s.stackPreviewOwner !== null && s.stackPreviewOwner.epoch !== epoch) {
          return { ok: true, running: false, applied: false };
        }
        s.stackPreviewOwner = null;
        return { ok: true, running: false, applied: true };
      }
      return bad();
    }

    if (seg.length === 1 && method === "GET") {
      const stacks: StackSummary[] = Object.values(s.stacks)
        .map((stack) => stackSummary(stack, s.effects))
        .sort((a, b) => a.name.localeCompare(b.name));
      return { stacks };
    }

    if (seg.length === 2 && seg[1] === "import" && method === "POST") {
      const req = body as StackPackImportRequest;
      const dryRun = url.searchParams.get("dry_run") === "true";
      if (scenario().has("stack-pack-refused")) {
        fail(
          422,
          "validation",
          "This stack file was saved by a newer version of canvas-rgb (format 2); update canvas-rgb to open it.",
        );
      }
      if (req.pack.format !== "canvas-rgb-stack") {
        fail(422, "validation", "This file is not a canvas-rgb stack file.");
      }
      if (req.pack.format_version > 1) {
        fail(
          422,
          "validation",
          `This stack file was saved by a newer version of canvas-rgb (format ${req.pack.format_version}); update canvas-rgb to open it.`,
        );
      }
      const stackName = (req.rename_to ?? req.pack.stack.id.replace(/^stack:/, "")).trim();
      const takenScenario = scenario().has("stack-pack-taken");
      const missingScenario = scenario().has("stack-pack-missing-area");
      const stackClash =
        takenScenario ||
        Object.values(s.stacks).some(
          (st) => st.id.slice("stack:".length).toLowerCase() === stackName.toLowerCase(),
        );
      const effectClashes = req.pack.effects
        .filter((eff) => takenScenario || !!s.effects[`html:${eff.file_name.replace(/\.html$/i, "")}`])
        .map((eff) => ({
          file_name: eff.file_name,
          title: eff.file_name.replace(/\.html$/i, ""),
          reason: `An effect is already called ${eff.file_name.replace(/\.html$/i, "")}.`,
          suggested_name: `${eff.file_name.replace(/\.html$/i, "")} 2`,
          can_replace: true,
        }));
      const missingAreas = req.pack.stack.layers
        .filter((layer) => missingScenario || layer.area.kind === "device" || layer.area.kind === "zone")
        .map((layer) => ({
          layer_id: layer.id,
          layer_name: layer.name,
          area_kind: layer.area.kind === "zone" ? "zone" : "device",
          device_kind: layer.area.kind === "device" || layer.area.kind === "zone" ? layer.area.device_kind : "keyboard",
        }));
      if (!dryRun && stackClash && !req.replace_stack) {
        fail(409, "name_taken", `A stack is already called ${stackName}.`);
      }
      const response: StackPackImportResponse = {
        stack_id: `stack:${stackName}`,
        stack_name: stackName,
        layer_count: req.pack.stack.layers.length,
        saved: !dryRun,
        stack_clash: stackClash,
        ...(stackClash ? { suggested_stack_name: `${stackName} 2` } : {}),
        imported_effects: req.pack.effects.map((e) => e.file_name),
        reused_effects: [],
        replaced_effects: [],
        added_presets: Object.entries(req.pack.presets ?? {}).flatMap(([id, list]) =>
          (list ?? []).map((p) => ({ file_name: `${id.slice("html:".length)}.html`, name: p.name, saved_as: p.name })),
        ),
        renamed_effects: req.rename_effects,
        effect_clashes: dryRun ? effectClashes : [],
        missing_areas: missingAreas,
        warnings: [],
      };
      if (!dryRun) {
        s.stacks[response.stack_id] = {
          id: response.stack_id,
          rev: (s.stacks[response.stack_id]?.rev ?? 0) + 1,
          layers: req.pack.stack.layers.map((layer) => ({
            id: layer.id,
            name: layer.name,
            effect: layer.effect,
            props: { ...layer.props },
            area: layer.area.kind === "rect" ? layer.area : { kind: "canvas" },
            blend: layer.blend,
            opacity: layer.opacity,
            visible: layer.visible,
          })),
        };
      }
      return response;
    }

    const id = seg[1] ?? "";
    if (seg.length === 3 && seg[2] === "export" && method === "GET") {
      const stack = stackOrNotFound(id);
      const pack: StackPack = {
        format: "canvas-rgb-stack",
        format_version: 1,
        exported_at: "2026-12-27T12:00:00Z",
        app_version: "0.25.3-demo",
        stack: {
          id: stack.id,
          layers: stack.layers.map((layer) => ({
            id: layer.id,
            name: layer.name,
            effect: layer.effect,
            props: { ...layer.props },
            area:
              layer.area.kind === "device"
                ? { kind: "device", device_kind: "keyboard" }
                : layer.area.kind === "zone"
                  ? { kind: "zone", device_kind: "motherboard", zone: layer.area.zone }
                  : layer.area,
            blend: layer.blend,
            opacity: layer.opacity,
            visible: layer.visible,
          })),
        },
        effects: [],
        presets: {},
      };
      return pack;
    }
    if (seg.length === 2 && method === "GET") {
      return stackDetail(stackOrNotFound(id), scenario(), s.effects);
    }
    if (seg.length === 2 && method === "PUT") {
      const next = body as Stack;
      // `?state=stack-save-error`: the write fails as a locked file does (D95.5.8).
      if (scenario().has("stack-save-error")) {
        fail(500, "internal", "Couldn't save the stack. The file could not be written. Close any program that has canvas-rgb's files open, then try again. If it keeps failing, restart canvas-rgb.");
      }
      const name = next.id.startsWith("stack:") ? next.id.slice("stack:".length) : next.id;
      if (next.id !== `stack:${name}`) fail(422, "validation", "a stack's id is stack: and its name");
      if (name.trim().length === 0) fail(422, "validation", "a stack needs a name");
      if (name.trim() !== name) fail(422, "validation", `"${name}" has a space at either end`);
      if (!/^[A-Za-z0-9 ._-]+$/.test(name) || name.includes("..")) {
        fail(422, "validation", `"${name}" may only hold letters, digits, spaces, '-', '_' and '.'`);
      }
      if (name.toLowerCase() === "preview") fail(422, "validation", `"${name}" is reserved for the stack preview route`);
      if (next.layers.length > 8) fail(422, "validation", `a stack holds at most 8 layers, and this one has ${next.layers.length}`);
      const html = stackHtmlSlots(next, s.effects);
      if (html > 2) fail(422, "validation", `a stack holds at most 2 HTML layers, and this one has ${html}`);
      const ids: string[] = [];
      for (const layer of next.layers) {
        if (!/^l\d{1,2}$/.test(layer.id)) fail(422, "validation", `layer ${layer.id}: an id is l and one or two digits`);
        if (ids.includes(layer.id)) fail(422, "validation", `layer ${layer.id}: two layers share this id`);
        ids.push(layer.id);
        if (layer.effect.startsWith("stack:")) fail(422, "validation", `${layer.effect} is a stack, and a stack cannot contain a stack`);
        if (layer.opacity > 100) fail(422, "validation", `layer ${layer.id}: opacity must be 0..=100`);
        if (layer.area.kind === "rect") {
          const { x, y, width, height } = layer.area;
          if (![x, y, width, height].every(Number.isFinite)) {
            fail(422, "validation", `layer ${layer.id}: a rectangle's numbers must be finite`);
          }
          if (width < 0 || height < 0 || width > 320 || height > 200) {
            fail(422, "validation", `layer ${layer.id}: a rectangle is at most 320 wide and 200 tall`);
          }
        }
      }
      const clash = Object.values(s.stacks).find(
        (stack) => stack.id !== next.id && stack.id.slice("stack:".length).toLowerCase() === name.toLowerCase(),
      );
      if (clash) fail(409, "conflict", `${name} is already another stack's name, ignoring case`);
      s.stacks[next.id] = {
        id: next.id,
        rev: (s.stacks[next.id]?.rev ?? 0) + 1,
        layers: next.layers.map((layer) => ({ ...layer, props: { ...layer.props } })),
      };
      (globalThis as { __stackSaves?: unknown[] }).__stackSaves?.push({ at: Date.now(), id: next.id, layers: next.layers.length, areas: next.layers.map((layer) => layer.area) });
      return s.stacks[next.id];
    }
    if (seg.length === 2 && method === "DELETE") {
      const stack = stackOrNotFound(id);
      if (s.activeEffect === stack.id && url.searchParams.get("force") !== "true") {
        fail(409, "conflict", `${stack.id.replace(/^stack:/, "")} is on the lights. Delete it anyway and the lights go dark.`);
      }
      delete s.stacks[stack.id];
      delete s.userPresets[stack.id];
      s.favorites.delete(stack.id);
      if (s.activeEffect === stack.id) s.activeEffect = null;
      return { ok: true, id: stack.id, presets_removed: 0, favorite_removed: false };
    }
    return bad();
  }

  if (head === "scenes") return scenesRoute(s, method, seg, body);
  if (head === "lights") return lightsRoute(s, method, seg, body);
  if (head === "chains") return chainsRoute(s, method, seg, body);


  if (head === "fans") {
    if (seg.length === 1 && method === "GET") {
      if (!s.serviceUp) fail(503, "service_unavailable", "the fan service is not reachable");
      if (fanTestSilent()) {
        const g = globalThis as { __fanTestSilentServed?: boolean };
        if (g.__fanTestSilentServed) fail(503, "service_unavailable", "the fan service is not reachable");
        g.__fanTestSilentServed = true;
      }
      return applyFanScenarios(fansStatus());
    }
    if (seg[1] === "test" && method === "POST") {
      if (!s.serviceUp) fail(503, "service_unavailable", "the fan service is not reachable");
      const req = body as FanTestAction;
      const base = applyFanScenarios(fansStatus());
      const cur: FanTestStatus | null = base.test ?? null;
      let nextTest: FanTestStatus;
      if (req.action === "start") {
        nextTest = { phase: "ready", step: 1, steps: 4, message: null, results: [] };
      } else if (req.action === "run_next") {
        nextTest = { phase: "asking", step: cur?.step ?? 1, steps: cur?.steps ?? 4, message: null, results: cur?.results ?? [] };
      } else if (req.action === "answer") {
        const step = (cur?.step ?? 1) + 1;
        const steps = cur?.steps ?? 4;
        nextTest = req.answer === "something_slowed"
          ? { phase: "stopped", step: cur?.step ?? 1, steps, message: "You said a fan slowed or stopped.", results: [], stop: "fan_fault" }
          : step > steps
            ? { phase: "done", step: steps, steps, message: null, results: [] }
            : { phase: "ready", step, steps, message: null, results: cur?.results ?? [] };
      } else {
        nextTest = {
          phase: "stopped",
          step: cur?.step ?? 0,
          steps: cur?.steps ?? 0,
          message: "You stopped the test.",
          results: [],
          stop: (cur?.step ?? 0) > 0 ? "after_write" : "before_write",
        };
      }
      return { ...base, can_test: true, test: nextTest };
    }
    if (seg[1] === "headers" && seg[3] === "availability" && method === "PUT") {
      if (!s.serviceUp) fail(503, "service_unavailable", "the fan service is not reachable");
      const header = seg[2] ?? "";
      if (!FAN_HEADERS.some((h) => h.id === header)) fail(422, "validation", `unknown header ${header}`);
      // The real API refuses a body without `available`; only `null` takes the word off.
      if (body === null || typeof body !== "object" || !("available" in body)) {
        fail(422, "validation", "the body must carry available: true, false, or null");
      }
      const available = (body as { available: boolean | null }).available;
      if (available === null) delete s.fanOverrides[header];
      else s.fanOverrides[header] = available;
      return applyFanScenarios(fansStatus());
    }
    if (seg[1] === "headers" && method === "PATCH") {
      if (!s.serviceUp) fail(503, "service_unavailable", "the fan service is not reachable");
      const header = seg[2] ?? "";
      if (!FAN_HEADERS.some((h) => h.id === header)) fail(404, "not_found", `no header ${header}`);
      const mode = body as FanMode;
      if (TACH_ONLY.includes(header) && mode.mode !== "bios") fail(422, "validation", `${header} is tach-only and cannot take a mode`);
      // Issue #128: a header the board does not route answers 503, like the service's Unavailable.
      // Issue #146: the owner's word wins over the board table, so a header the owner showed
      // anyway takes a mode like any other.
      const onBoard = s.fanOverrides[header] ?? !unavailableHeaders().includes(header);
      if (!onBoard && mode.mode !== "bios") {
        fail(503, "service_unavailable", `${header} is not on this board: the chip has the channel, the board has no connector`);
      }
      validateMode(header, mode, s.fanFloor);
      s.fanModes[header] = mode;
      return { ok: true, header, mode };
    }
    if (seg[1] === "hot" && method === "PUT") {
      if (!s.serviceUp) fail(503, "service_unavailable", "the fan service is not reachable");
      const limits = body as HotLimits;
      // The spine's ranges for the demo's rated maxima, in the spine's words.
      const maxes: Array<[string, number | null, number]> = [
        ["cpu", limits.cpu_c, 82],
        ["gpu", limits.gpu_c, 81],
        ["board", limits.board_c, 88],
      ];
      for (const [kind, v, max] of maxes) {
        if (v !== null && (Number.isNaN(v) || v < 40 || v > max)) {
          fail(422, "validation", `the ${kind} hot limit of ${v} °C is outside 40 to ${max} °C`);
        }
      }
      s.fanHotLimits = { cpu_c: limits.cpu_c, gpu_c: limits.gpu_c, board_c: limits.board_c };
      s.fanHotLimitsRev += 1;
      return fansStatus();
    }
    if (seg[1] === "profile" && method === "GET") {
      return { name: s.activeProfile };
    }
    if (seg[1] === "profile" && method === "PATCH") {
      if (!s.serviceUp) fail(503, "service_unavailable", "the fan service is not reachable");
      const name = (body as { name: string }).name;
      const profile = s.fanProfiles.find((p) => p.name === name);
      if (!profile) fail(404, "not_found", `no fan profile named ${name}`);
      s.activeProfile = name;
      for (const h of s.stressHeaders ?? FAN_HEADERS) s.fanModes[h.id] = profile.headers[h.id] ?? { mode: "bios" };
      return { name };
    }
    if (seg[1] === "profiles" && method === "GET") {
      const name = seg[2] ?? "";
      const saved = s.fanProfiles.find((p) => p.name === name);
      if (!saved) fail(404, "not_found", `no fan profile named ${name}`);
      return saved;
    }
    if (seg[1] === "profiles" && seg[3] === "rename" && method === "PUT") {
      if (!s.serviceUp) fail(503, "service_unavailable", "the fan service is not reachable");
      const old = seg[2] ?? "";
      const next = ((body as { name?: string } | null)?.name ?? "").trim();
      if (!next) fail(422, "validation", "the new fan profile name is empty");
      const idx = s.fanProfiles.findIndex((p) => p.name === old);
      if (idx < 0) fail(404, "not_found", `no fan profile named ${old}`);
      if (s.fanProfiles.some((p) => p.name === next)) fail(409, "conflict", `a fan profile named ${next} already exists`);
      const existing = s.fanProfiles.find((p) => p.name === old) as FanProfile;
      const saved: FanProfile = { name: next, rev: (existing.rev ?? 0) + 1, headers: existing.headers ?? {} };
      s.fanProfiles[idx] = saved;
      if (s.activeProfile === old) s.activeProfile = next;
      return saved;
    }
    if (seg[1] === "profiles" && method === "DELETE") {
      if (!s.serviceUp) fail(503, "service_unavailable", "the fan service is not reachable");
      const name = seg[2] ?? "";
      if (!s.fanProfiles.some((p) => p.name === name)) fail(404, "not_found", `no fan profile named ${name}`);
      if (name === s.activeProfile) {
        fail(409, "conflict", `${name} is the active profile; switch to another profile before deleting it`);
      }
      if (s.fanProfiles.length <= 1) fail(409, "conflict", "the last profile cannot be deleted");
      s.fanProfiles = s.fanProfiles.filter((p) => p.name !== name);
      return { ok: true };
    }
    if (seg[1] === "profiles" && method === "PUT") {
      if (!s.serviceUp) fail(503, "service_unavailable", "the fan service is not reachable");
      const name = seg[2] ?? "";
      const profile = body as FanProfile;
      if (profile.name !== name) {
        fail(422, "validation", `the profile name in the body (${profile.name}) does not match the path (${name})`);
      }
      for (const [header, mode] of Object.entries(profile.headers)) validateMode(header, mode, s.fanFloor);
      const idx = s.fanProfiles.findIndex((p) => p.name === name);
      const saved: FanProfile = { ...profile, rev: (idx < 0 ? 0 : (s.fanProfiles[idx]?.rev ?? 0)) + 1 };
      if (idx < 0) s.fanProfiles.push(saved);
      else s.fanProfiles[idx] = saved;
      return saved;
    }
    if (seg[1] === "gpu-without-board" && seg.length === 2 && method === "PUT") {
      const enabled = Boolean((body as { enabled?: boolean } | null)?.enabled);
      return { ...applyFanScenarios(fansStatus()), gpu_fans_without_board: enabled };
    }
    return bad();
  }

  if (head === "audio") {
    if (seg[1] === "sources" && method === "GET") return demoAudioSources(s);
    if (seg[1] === "source" && method === "PUT") {
      s.audioSource = body as AudioSource;
      return demoResolvedSource(s.audioSource);
    }
    if (seg[1] === "test") {
      if (method === "PUT") {
        s.audioLeaseCounter += 1;
        const lease_id = `demo-lease-${s.audioLeaseCounter}`;
        s.audioLeases[lease_id] = { listen: (body as { listen?: boolean }).listen === true };
        return { lease_id };
      }
      const lease_id = url.searchParams.get("lease") ?? "";
      const lease = s.audioLeases[lease_id];
      if (!lease) fail(410, "gone", "the audio test lease is unknown or expired; take a new one");
      if (method === "GET") return demoAudioTestState(s, lease);
      if (method === "DELETE") {
        delete s.audioLeases[lease_id];
        return { ok: true };
      }
    }
    return bad();
  }

  if (head === "settings") {
    if (method === "GET") return { ...s.settings };
    if (method === "PUT") {
      const next = { ...(body as Settings) };
      if (next.fps < 10 || next.fps > 60) fail(422, "validation", `fps must be 10 to 60, got ${next.fps}`);
      // As the daemon (#50): a body without warmth keeps the stored warmth.
      if (typeof next.warmth !== "number") next.warmth = s.settings.warmth;
      if (next.warmth < 1800 || next.warmth > 6500) {
        fail(422, "validation", `warmth must be 1800..=6500 K, got ${next.warmth}`);
      }
      s.settings = { ...next, rev: (s.settings.rev ?? 0) + 1 };
      return { ...s.settings };
    }
    return bad();
  }

  if (head === "onboarding" && seg[1] === "session" && method === "POST") {
    // A test page can collect the heartbeats: `window.__session = []` before the walk.
    (globalThis as { __session?: unknown[] }).__session?.push({ at: Date.now(), ...(body as object) });
    return { ok: true };
  }

  if (head === "onboarding" && seg[1] === "complete" && method === "POST") {
    s.onboardingComplete = true;
    try {
      storeLocal(DEMO_ONBOARDED_KEY, "1");
    } catch {
      // Not remembered across a reload.
    }
    return { ok: true };
  }

  if (head === "first-run" && seg[1] === "dismiss-zone-panel" && method === "POST") {
    s.zonePanel = false;
    return { ok: true };
  }

  if (head === "displays") {
    if (seg.length === 1 && method === "GET") return applyDisplayScenarios(displayList());
    const id = seg[1] ?? "";
    if (seg.length === 2 && method === "PUT") {
      const config = body as DisplayConfig;
      validateDisplay(id, config);
      // The daemon sets the rev (#473): a save lands one past the saved config's rev.
      const rev = (s.displayConfig?.rev ?? 0) + 1;
      s.displayConfig = { ...config, source: { ...config.source }, rev };
      return s.displayConfig;
    }
    if (seg.length === 2 && method === "DELETE") {
      // The daemon answers 404 when there is no saved config; the demo lets the editor stop a
      // display that was never saved, which is the same end state.
      s.displayConfig = null;
      s.displayApiValue = null;
      return { ok: true, device_id: id };
    }
    if (seg.length === 3 && seg[2] === "value" && method === "PUT") {
      const b = body as { value: number | null };
      if (b.value !== null && !Number.isFinite(b.value)) {
        fail(422, "validation", "the value must be a finite number");
      }
      if (s.displayConfig && s.displayConfig.source.kind !== "api") {
        fail(422, "validation", `display ${id} is not set to the api source, so a value does not show`);
      }
      s.displayApiValue = b.value;
      return b;
    }
    return bad();
  }

  if (head === "config") {
    if (seg[1] === "export" && method === "GET") {
      const bundle: ExportBundle = {
        schema_version: SCHEMA_VERSION,
        exported_at: new Date().toISOString(),
        app_version: APP_VERSION,
        settings: { ...s.settings },
        layouts: { schema_version: SCHEMA_VERSION, active: "", layouts: [] },
        zones: {
          schema_version: SCHEMA_VERSION,
          sizes: Object.fromEntries(
            s.devices.map((d) => [d.id, Object.fromEntries(d.zones.filter((z) => z.resizable).map((z) => [z.index, z.led_count]))]),
          ),
        },
        effects: {
          schema_version: SCHEMA_VERSION,
          saved: s.saved,
          presets: s.userPresets,
          favorites: [...s.favorites],
        },
        fans: {
          schema_version: SCHEMA_VERSION,
          floor_percent: s.fanFloor,
          active_profile: s.activeProfile,
          profiles: s.fanProfiles,
          boot_color: s.settings.boot_color,
          hot_limits: s.fanHotLimits,
          hot_limits_rev: s.fanHotLimitsRev,
        },
        displays: s.displayConfig ? [{ ...s.displayConfig }] : [],
        stacks: [],
        patterns: Object.values(s.patterns).map((p) => structuredClone(p)),
      };
      return bundle;
    }
    if (seg[1] === "import" && method === "POST") {
      const bundle = body as ExportBundle;
      if (bundle.schema_version !== SCHEMA_VERSION) {
        fail(422, "validation", `unsupported config version ${bundle.schema_version}; this build reads version ${SCHEMA_VERSION}`);
      }
      s.settings = { ...bundle.settings, rev: (s.settings.rev ?? 0) + 1 };
      // The real daemon answers ConfigImported (#929): the editor reads `fans.restored`, and
      // the demo's fans are simply there, restored like its settings.
      const answer: ConfigImported = { ok: true, fans: { restored: true } };
      return answer;
    }
    return bad();
  }

  if (head === "safe-start" && seg.length === 1 && method === "PUT") {
    const mode = ((body as { mode?: SafeStartMode } | null)?.mode ?? "normal") as SafeStartMode;
    const answer: SafeStartAnswer = { mode, restarting: false };
    return answer;
  }

  if (head === "faults" && seg.length === 3 && seg[2] === "dismiss" && (method === "POST" || method === "DELETE")) {
    return { ok: true };
  }

  return bad();
}
