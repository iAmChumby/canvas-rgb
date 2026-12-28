// Typed calls for every route the editor uses. Paths come from the spine's routes.ts and the
// shapes from the generated proto types; nothing here re-declares an API type.

import { apiConfig, request, requestBinary, type RequestOptions } from "@/lib/api";
import { isDemo } from "@/lib/host";
import { writeQuery } from "@/lib/staleWrite";
import { routes } from "@/proto/routes";
import type { Status } from "@/proto/Status";
import type { About } from "@/proto/About";
import type { AboutReport } from "@/proto/AboutReport";
import type { DiagBundle } from "@/proto/DiagBundle";
import type { SafeStartAnswer } from "@/proto/SafeStartAnswer";
import type { SafeStartMode } from "@/proto/SafeStartMode";
import type { OutputState } from "@/proto/OutputState";
import type { PatchOutput } from "@/proto/PatchOutput";
import type { DevicesResponse } from "@/proto/DevicesResponse";
import type { UnknownDevicesResponse } from "@/proto/UnknownDevicesResponse";
import type { HardwareReport } from "@/proto/HardwareReport";
import type { DriversResponse } from "@/proto/DriversResponse";
import type { UntestedDriverInfo } from "@/proto/UntestedDriverInfo";
import type { PatchZone } from "@/proto/PatchZone";
import type { IdentifyRequest } from "@/proto/IdentifyRequest";
import type { EffectsResponse } from "@/proto/EffectsResponse";
import type { EffectDetail } from "@/proto/EffectDetail";
import type { ActivateEffect } from "@/proto/ActivateEffect";
import type { PresetCreate } from "@/proto/PresetCreate";
import type { PresetReplace } from "@/proto/PresetReplace";
import type { PresetsResponse } from "@/proto/PresetsResponse";
import type { ImportEffect } from "@/proto/ImportEffect";
import type { ImportEffectResponse } from "@/proto/ImportEffectResponse";
import type { EffectInspectRequest } from "@/proto/EffectInspectRequest";
import type { EffectInspectResponse } from "@/proto/EffectInspectResponse";
import type { EffectSource } from "@/proto/EffectSource";
import type { EffectPreviewRequest } from "@/proto/EffectPreviewRequest";
import type { EffectPreviewResponse } from "@/proto/EffectPreviewResponse";
import type { DraftRequest } from "@/proto/DraftRequest";
import type { DraftStatus } from "@/proto/DraftStatus";
import type { SetFavorite } from "@/proto/SetFavorite";
import type { Props } from "@/proto/props";
import type { PeripheralDetail } from "@/proto/PeripheralDetail";
import type { PeripheralAccess } from "@/proto/PeripheralAccess";
import type { ReadProgress } from "@/proto/ReadProgress";
import type { CreateProfileRequest } from "@/proto/CreateProfileRequest";
import type { CreateProfileResponse } from "@/proto/CreateProfileResponse";
import type { PeripheralRow } from "@/lib/peripherals";
import type { ScenesResponse } from "@/proto/ScenesResponse";
import type { Scene } from "@/proto/Scene";
import type { SceneCreate } from "@/proto/SceneCreate";
import type { ScenePut } from "@/proto/ScenePut";
import type { SceneActivePut } from "@/proto/SceneActivePut";
import type { GroupBrightnessPut } from "@/proto/GroupBrightnessPut";
import type { GroupMove } from "@/proto/GroupMove";
import type { GroupMoved } from "@/proto/GroupMoved";
import type { ScenesWrite } from "@/proto/ScenesWrite";
import type { LightsResponse } from "@/proto/LightsResponse";
import type { LightView } from "@/proto/LightView";
import type { LightPatch } from "@/proto/LightPatch";
import type { LightDeleted } from "@/proto/LightDeleted";
import type { FlashRequest } from "@/proto/FlashRequest";
import type { ChainsResponse } from "@/proto/ChainsResponse";
import type { SetupStarted } from "@/proto/SetupStarted";
import type { SetupLight } from "@/proto/SetupLight";
import type { SetupEmpty } from "@/proto/SetupEmpty";
import type { SetupCommit } from "@/proto/SetupCommit";
import type { SetupCommitted } from "@/proto/SetupCommitted";
import type { FansStatus } from "@/proto/FansStatus";
import type { HotLimits } from "@/proto/HotLimits";
import type { FanMode } from "@/proto/FanMode";
import type { FanTestAction } from "@/proto/FanTestAction";
import type { PutFanHeaderAvailability } from "@/proto/PutFanHeaderAvailability";
import type { PutGpuFansWithoutBoard } from "@/proto/PutGpuFansWithoutBoard";
import type { FanProfile } from "@/proto/FanProfile";
import type { FanProfileName } from "@/proto/FanProfileName";
import type { WhiteBalance } from "@/proto/WhiteBalance";
import type { WhiteBalances } from "@/proto/WhiteBalances";
import type { Settings } from "@/proto/Settings";
import type { DisplayConfig } from "@/proto/DisplayConfig";
import type { DisplayStatus } from "@/proto/DisplayStatus";
import type { SetDisplayValue } from "@/proto/SetDisplayValue";
import type { ConfigImported } from "@/proto/ConfigImported";
import type { ExportBundle } from "@/proto/ExportBundle";
import type { Stack } from "@/proto/Stack";
import type { StackDetail } from "@/proto/StackDetail";
import type { StacksResponse } from "@/proto/StacksResponse";
import type { DeleteStackResponse } from "@/proto/DeleteStackResponse";
import type { StackPreviewRequest } from "@/proto/StackPreviewRequest";
import type { StackPreviewResponse } from "@/proto/StackPreviewResponse";
import type { StackPack } from "@/proto/StackPack";
import type { StackPackImportRequest } from "@/proto/StackPackImportRequest";
import type { StackPackImportResponse } from "@/proto/StackPackImportResponse";
import type { Pattern } from "@/proto/Pattern";
import type { PatternsResponse } from "@/proto/PatternsResponse";
import type { DeletePatternResponse } from "@/proto/DeletePatternResponse";
import type { AudioSource } from "@/proto/AudioSource";
import type { AudioSources } from "@/proto/AudioSources";
import type { ResolvedAudioSource } from "@/proto/ResolvedAudioSource";
import type { AudioTestLease } from "@/proto/AudioTestLease";
import type { AudioTestRequest } from "@/proto/AudioTestRequest";
import type { AudioTestState } from "@/proto/AudioTestState";

/**
 * The chain routes (`routes::CHAINS`, `routes::CHAIN_SETUP*`). `proto/routes.ts` mirrors the
 * spine by hand and does not carry them yet, so they are spelled here.
 */
/**
 * The Help & About routes (`routes::ABOUT` and `ABOUT_REPORT`). `proto/routes.ts` mirrors the
 * spine by hand and does not carry them yet, so they are spelled here, as the chains below are.
 */
const ABOUT = "/api/v1/about";
const ABOUT_REPORT = "/api/v1/about/report";
/** `PUT /api/v1/safe-start` (#577); the TS route mirror does not carry it yet. */
const SAFE_START = "/api/v1/safe-start";
const CHAINS = "/api/v1/chains";
/**
 * The pattern routes (`routes::PATTERNS`, `routes::PATTERN`, 0.16.0). `proto/routes.ts` mirrors the
 * spine by hand and does not carry them yet, so they are spelled here, as the chains above are.
 */
const PATTERNS = "/api/v1/patterns";
const patternPath = (id: string): string => `${PATTERNS}/${encodeURIComponent(id)}`;
/** `POST` starts a session on one header, `DELETE` cancels it. `{zone}` is the zone index. */
const chainSetup = (device: string, zone: number): string =>
  `${CHAINS}/${encodeURIComponent(device)}/${zone}/setup`;

/**
 * Sends one request the browser finishes even when the page is already going: closing the window
 * must still put a light or a header back. `keepalive` is a `fetch` option and the shared `request`
 * carries only the caller's abort signal, so this one path takes the address and the token from the
 * tray itself; the tray checks the listener when it hands them out, and `lib/api.ts` drops them on
 * a network failure or a 401. Nothing is read from the answer, and a failure is quiet: the page is
 * closing. Every close-time write goes through here, so there is one such client, not one per use.
 */
export async function sendAndLeave(method: "DELETE" | "PATCH", path: string, body: unknown): Promise<void> {
  if (isDemo()) {
    await request<unknown>(method, path, body).catch(() => undefined);
    return;
  }
  try {
    const config = await apiConfig();
    await fetch(config.base_url + path, {
      method,
      headers: { Authorization: `Bearer ${config.token}`, "Content-Type": "application/json" },
      body: JSON.stringify(body),
      cache: "no-store",
      keepalive: true,
    });
  } catch {
    // The window is going; the daemon ends a session by its own timeout, and a light's LED order is
    // offered back on the next open.
  }
}

/** Cancels a session on the way out (the daemon also ends it by its own timeout). */
function cancelAndLeave(path: string, body: SetupEmpty): Promise<void> {
  return sendAndLeave("DELETE", path, body);
}

export const api = {
  status: () => request<Status>("GET", routes.status),

  /** The identity facts, once per visit to Help & About (#574). */
  about: () => request<About>("GET", ABOUT),
  /** The finished markdown and template fields; never rebuilt by the editor (#574 R1). */
  aboutReport: () => request<AboutReport>("GET", ABOUT_REPORT),
  /** #575: list, then write, the scrubbed diagnostics zip. */
  diagBundleList: () => request<DiagBundle>("GET", routes.diagBundle),
  diagBundleSave: () => request<DiagBundle>("POST", routes.diagBundle),
  /** Enter or leave safe start (#577). The daemon answers first, then the service relaunches it. */
  setSafeStart: (mode: SafeStartMode) => request<SafeStartAnswer>("PUT", SAFE_START, { mode }),

  output: () => request<OutputState>("GET", routes.output),
  patchOutput: (body: PatchOutput) => request<OutputState>("PATCH", routes.output, body),


  devices: () => request<DevicesResponse>("GET", routes.devices),
  /** Unsupported HID devices Windows already lists, without opening them (#1162). */
  unknownDevices: () => request<UnknownDevicesResponse>("GET", routes.devicesUnknown),
  /** What canvas-rgb found on this PC and what it can control (#1186). */
  hardware: () => request<HardwareReport>("GET", routes.hardware),
  /** Untested drivers whose device is present (#1168). Empty when none matches. */
  drivers: () => request<DriversResponse>("GET", routes.drivers),
  /** Switches one untested driver on or off for its current firmware release (#1168). */
  setDriver: (id: string, on: boolean) =>
    request<UntestedDriverInfo>("PUT", routes.driver(id), { on }),
  /** The same list, asked for again on purpose (the onboarding's "Rescan"). */
  rescanDevices: () => request<DevicesResponse>("GET", `${routes.devices}?rescan=1`),
  patchZone: (id: string, zone: number, body: PatchZone) =>
    request<unknown>("PATCH", routes.deviceZone(id, zone), body),
  identify: (id: string, body: IdentifyRequest) =>
    request<unknown>("POST", routes.deviceIdentify(id), body),

  /** Every device's white balance (#50): gains 0..1 per channel; a device not listed is neutral. */
  getWhiteBalance: () => request<WhiteBalances>("GET", routes.whiteBalance),
  /** Sets one device's white balance; 422 when any gain is outside 0..1. Answers WhiteBalances. */
  putWhiteBalance: (id: string, wb: WhiteBalance) =>
    request<WhiteBalances>("PUT", routes.deviceWhiteBalance(id), wb),
  /** Puts one device back to neutral. Answers WhiteBalances. */
  deleteWhiteBalance: (id: string) =>
    request<WhiteBalances>("DELETE", routes.deviceWhiteBalance(id)),

  effects: () => request<EffectsResponse>("GET", routes.effects),
  effect: (id: string) => request<EffectDetail>("GET", routes.effect(id)),
  /** Binary: u16 LE width, u16 LE height, u16 LE frame count, then frames x w x h x 3 RGB bytes. */
  effectThumbnail: (id: string) => requestBinary(routes.effectThumbnail(id)),
  activateEffect: (id: string, body: ActivateEffect) =>
    request<unknown>("POST", routes.effectActivate(id), body),
  /**
   * An effect's starting values: what the next group to play it starts from. A group that already
   * plays the effect keeps its own values; no scene changes.
   */
  patchEffectDefaults: (id: string, props: Props) =>
    request<unknown>("PATCH", routes.effectDefaults(id), props),
  setFavorite: (id: string, body: SetFavorite) =>
    request<unknown>("PUT", routes.effectFavorite(id), body),
  /** Saves the values as a user preset of the effect. */
  createPreset: (id: string, body: PresetCreate) =>
    request<PresetsResponse>("POST", routes.effectPresets(id), body),
  /** Overwrites and/or renames a user preset. `expected` is what the window last saw. */
  replacePreset: (id: string, name: string, body: PresetReplace) =>
    request<PresetsResponse>("PUT", routes.effectPreset(id, name), body),
  deletePreset: (id: string, name: string) =>
    request<PresetsResponse>("DELETE", routes.effectPreset(id, name)),
  /** Adds a user effect from an HTML file the reader chose. */
  importEffect: (body: ImportEffect) => request<ImportEffectResponse>("POST", routes.effectsImport, body),
  /** Removes a user effect. Only the `html:` ids can go. `force` is needed while a scene plays it. */
  deleteEffect: (id: string, keepPresets = false, force = false) => {
    const query = [keepPresets && "keep_presets=true", force && "force=true"].filter(Boolean).join("&");
    return request<unknown>("DELETE", `${routes.effect(id)}${query ? `?${query}` : ""}`);
  },

  /** The HTML the editor opens and the file name Save writes. A Rust built-in is a 404. */
  effectSource: (id: string) => request<EffectSource>("GET", routes.effectSource(id)),
  /** Inspects an HTML effect without saving it: returns findings, safe fixes, and any name clash (#1182). */
  inspectEffect: (body: EffectInspectRequest) =>
    request<EffectInspectResponse>("POST", routes.effectsInspect, body),
  /** Renders a draft headless: its schema, the runtime's errors and its loop.
   *  `opts.signal` ends the render when the editor no longer wants the answer. */
  previewEffect: (body: EffectPreviewRequest, opts?: RequestOptions) =>
    request<EffectPreviewResponse>("POST", routes.effectPreview, body, opts),
  /** The draft on the lights now, for the banner a reload opens with. */
  draft: () => request<DraftStatus>("GET", routes.effectsDraft),
  /** Starts the draft, or renews its lease with the current source and props. */
  putDraft: (body: DraftRequest) => request<DraftStatus>("PUT", routes.effectsDraft, body),
  /** Stops the draft: the effect it took over from comes back. The page's epoch goes with it, so
   *  a page that no longer owns the lights ends nothing and is answered `applied: false`. */
  deleteDraft: (epoch?: string, opts?: { keepalive?: boolean }) => {
    const path = epoch ? `${routes.effectsDraft}?epoch=${encodeURIComponent(epoch)}` : routes.effectsDraft;
    // `keepalive` finishes the request even when the page is already going (a closed window):
    // nobody reads the answer then, so the leave-path's quiet promise stands in for it.
    return opts?.keepalive
      ? sendAndLeave("DELETE", path, undefined).then(() => undefined as unknown as DraftStatus)
      : request<DraftStatus>("DELETE", path);
  },

  /** Every peripheral the adapters see. The list opens nothing. */
  peripherals: () => request<{ peripherals: PeripheralRow[] }>("GET", routes.peripherals),
  /**
   * What one peripheral is, what it has and what it holds now. The daemon answers with the
   * values it kept; `fresh` makes it read the device (a read is a series of short report
   * exchanges, and the device may stutter briefly while it reads).
   */
  peripheral: (id: string, opts?: { fresh?: boolean }) =>
    request<PeripheralDetail>("GET", routes.peripheral(id) + (opts?.fresh ? "?fresh=true" : "")),
  /** Writes the changed keys to the device. Only while writes are on. */
  patchPeripheral: (id: string, body: Props) => request<Props>("PATCH", routes.peripheral(id), body),
  /** What the daemon may do with one peripheral. */
  putPeripheralAccess: (id: string, body: PeripheralAccess) =>
    request<PeripheralAccess>("PUT", routes.peripheralAccess(id), body),
  /** The stage of the read of one peripheral that is open now. Answers at once, even mid-read. */
  peripheralRead: (id: string) => request<ReadProgress>("GET", routes.peripheralRead(id)),
  /** Creates a first saved profile on a controller with no saved profile (#1172). */
  createPeripheralProfile: (id: string, body: CreateProfileRequest = { dry_run: false }) =>
    request<CreateProfileResponse>("POST", routes.peripheralCreateProfile(id), body),

  /** Every saved stack, summarised. */
  stacks: () => request<StacksResponse>("GET", routes.stacks),
  /** One stack and what each of its layers is doing. */
  stack: (id: string) => request<StackDetail>("GET", routes.stack(id)),
  /**
   * The whole document in, the saved stack out (409 on a taken name, 422 on a broken value).
   * `expectedRev` is the `rev` the stack was read at: a stack another window changed is refused
   * with `409` `stale` and the stack as it is now (#473).
   */
  putStack: (id: string, body: Stack, expectedRev?: number) =>
    request<Stack>("PUT", writeQuery(routes.stack(id), expectedRev), body),
  /** Removes a stack and what points at it; `force` is needed while it runs. */
  deleteStack: (id: string, force = false) =>
    request<DeleteStackResponse>("DELETE", `${routes.stack(id)}${force ? "?force=true" : ""}`),
  /** Builds or updates the preview engine's stack; a superseded PUT answers `applied: false`. */
  putStackPreview: (body: StackPreviewRequest) =>
    request<StackPreviewResponse>("PUT", routes.stackPreview, body),
  /** Drops the preview and clears the sequence watermark. The page's epoch goes with it, so a
   *  page that no longer owns the preview drops nothing and is answered `applied: false`. */
  deleteStackPreview: (epoch?: string) =>
    request<{ ok: boolean; running: boolean; applied?: boolean }>(
      "DELETE",
      epoch ? `${routes.stackPreview}?epoch=${encodeURIComponent(epoch)}` : routes.stackPreview,
    ),
  /** Exports a stack and its user HTML effects as a StackPack JSON document. */
  exportStack: (id: string) => request<StackPack>("GET", routes.stackExport(id)),
  /** Validates/previews (`dryRun = true`) or imports a StackPack JSON document. */
  importStack: (body: StackPackImportRequest, dryRun = false) =>
    request<StackPackImportResponse>(
      "POST",
      `${routes.stacksImport}${dryRun ? "?dry_run=true" : ""}`,
      body,
    ),

  /**
   * Every saved pattern, whole (0.16.0). A pattern is a colour per LED of one device: the editor
   * draws its dots from these colours, so there is no summary shape and no thumbnail.
   */
  patterns: () => request<PatternsResponse>("GET", PATTERNS),
  /** One pattern, by its `pattern:` id or its bare name. */
  pattern: (id: string) => request<Pattern>("GET", patternPath(id)),
  /**
   * The whole document in, the saved pattern out (409 on a taken name, 422 on a broken frame).
   * `expectedRev` is the `rev` the pattern was read at: one another window changed is refused
   * with `409` `stale` and the pattern as it is now (#473).
   */
  putPattern: (id: string, body: Pattern, expectedRev?: number) =>
    request<Pattern>("PUT", writeQuery(patternPath(id), expectedRev), body),
  /** Removes a pattern and its favourite; `force` is needed while a scene still plays it. */
  deletePattern: (id: string, force = false) =>
    request<DeletePatternResponse>(
      "DELETE",
      `${patternPath(id)}${force ? "?force=true" : ""}`,
    ),
  /**
   * Puts a pattern on the lights as a draft, one stroke per PUT: the draft's own epoch and a rising
   * `seq`, so a stroke that arrives late never replaces a newer one. A pattern draft carries no
   * HTML and no props.
   */
  putPatternDraft: (body: { pattern: Pattern; epoch: string; seq: number }) =>
    request<DraftStatus>("PUT", routes.effectsDraft, {
      html: "",
      props: {},
      ...body,
    } satisfies DraftRequest),

  scenes: {
    /** Every scene, the active one's id and how its groups are doing. */
    list: () => request<ScenesResponse>("GET", routes.scenes),
    /** A new scene: a copy of `copy_of`, or one group of every light set to Off. */
    create: (body: SceneCreate) => request<Scene>("POST", routes.scenes, body),
    /** Replaces a scene whole. 409 (the current scene in the body) when `expected_rev` is stale. */
    put: (id: string, body: ScenePut) => request<Scene>("PUT", routes.scene(id), body),
    /** 409 for the last scene. */
    remove: (id: string) => request<unknown>("DELETE", routes.scene(id)),
    /** Sets a scene, with a fade. */
    setActive: (id: string) =>
      request<ScenesResponse>("PUT", routes.sceneActive, { id } satisfies SceneActivePut),
    /** New values for one group's effect, no rebuild. Saved; answers the scene with its new rev. */
    patchGroupProps: (sceneId: string, groupId: string, props: Props) =>
      request<Scene>("PATCH", routes.groupProps(sceneId, groupId), props),
    /** One group's brightness. Saved; answers the scene with its new rev. */
    putGroupBrightness: (sceneId: string, groupId: string, brightness: number) =>
      request<Scene>("PUT", routes.groupBrightness(sceneId, groupId), {
        brightness,
      } satisfies GroupBrightnessPut),
    /**
     * Moves or copies one group to another scene (#368). One route, one save: both scenes land
     * or neither. 409 with `which` ("from" or "to") and that scene when a rev is stale, 422 when
     * a scene rule is broken (the HTML-group limit is the daemon's own check).
     */
    moveGroup: (sceneId: string, groupId: string, body: GroupMove) =>
      request<GroupMoved>("POST", routes.groupMove(sceneId, groupId), body),
    /**
     * Writes several whole scenes and/or the order of the scene bar in one save (#368 undo,
     * #371 order). 409 with the scene or the order that is stale, 422 when a shape is broken.
     */
    write: (body: ScenesWrite) => request<ScenesResponse>("PUT", routes.scenes, body),
  },
  lights: {
    list: () => request<LightsResponse>("GET", routes.lights),
    patch: (id: string, body: LightPatch) => request<LightView>("PATCH", routes.light(id), body),
    /**
     * Removes a light on a device the daemon never drives (#414). 404 for an unknown id, 409 when
     * the device is driven, 503 when the snapshot or the save fails. The answer names any groups
     * the removal left empty and dropped.
     */
    remove: (id: string) => request<LightDeleted>("DELETE", routes.light(id)),
    /** The named lights white and every other LED black; `stop` ends it. */
    flash: (body: FlashRequest) => request<unknown>("POST", routes.lightsFlash, body),
  },
  chains: {
    /** Every resizable header and what is set up on it (a daemon without the routes answers 404). */
    list: () => request<ChainsResponse>("GET", CHAINS),
    /** Holds the lights, raises the header to its maximum and opens a session. */
    start: (device: string, zone: number) =>
      request<SetupStarted>("POST", chainSetup(device, zone)),
    /** The coloured runs to show. Also the heartbeat: a session ends 6 s after the last one. */
    light: (device: string, zone: number, body: SetupLight) =>
      request<unknown>("POST", `${chainSetup(device, zone)}/light`, body),
    /**
     * Ends the session and puts the length back. `keepalive` finishes the request even when the
     * page goes away with it, which is what a closed window is.
     */
    cancel: (device: string, zone: number, body: SetupEmpty, opts?: { keepalive?: boolean }) =>
      opts?.keepalive
        ? cancelAndLeave(chainSetup(device, zone), body)
        : request<unknown>("DELETE", chainSetup(device, zone), body),
    /** Nothing is plugged into this header: it is marked empty rather than set up. */
    empty: (device: string, zone: number, body: SetupEmpty) =>
      request<unknown>("POST", `${chainSetup(device, zone)}/empty`, body),
    /** Resizes to the parts' LEDs and saves them, all or nothing; answers the new lights. */
    commit: (device: string, zone: number, body: SetupCommit) =>
      request<SetupCommitted>("POST", `${chainSetup(device, zone)}/commit`, body),
  },

  fans: () => request<FansStatus>("GET", routes.fans),
  /** The user's "don't exceed" temperatures, one per kind of source (`null` = automatic). */
  putFanHot: (body: HotLimits, expectedRev?: number) =>
    request<FansStatus>("PUT", writeQuery(routes.fanHot, expectedRev), body),
  /** Control the graphics fans with no motherboard fan chip (#925). Answers the new fan status. */
  putGpuFansWithoutBoard: (body: PutGpuFansWithoutBoard) =>
    request<FansStatus>("PUT", routes.fanGpuWithoutBoard, body),
  /** Advance or cancel the fan test (#1173). Progress is in `GET /api/v1/fans`. */
  fanTest: (body: FanTestAction) => request<FansStatus>("POST", routes.fanTest, body),
  patchFanHeader: (header: string, mode: FanMode) =>
    request<unknown>("PATCH", routes.fanHeader(header), mode),
  /** The owner's word on whether a header is on this board (#146): `false` "Not on my board",
   *  `true` "Show anyway", `null` back to the board table. The answer is the new fan status. */
  putFanHeaderAvailability: (header: string, body: PutFanHeaderAvailability) =>
    request<FansStatus>("PUT", routes.fanHeaderAvailability(header), body),
  fanProfile: () => request<FanProfileName>("GET", routes.fanProfile),
  switchFanProfile: (name: string) =>
    request<FanProfileName>("PATCH", routes.fanProfile, { name }),
  /** One saved profile, with the entries of headers the chip does not report now (#910). */
  savedFanProfile: (name: string) => request<FanProfile>("GET", routes.fanProfiles(name)),
  putFanProfile: (name: string, profile: FanProfile, expectedRev?: number) =>
    request<FanProfile>("PUT", writeQuery(routes.fanProfiles(name), expectedRev), profile),
  deleteFanProfile: (name: string) => request<unknown>("DELETE", routes.fanProfiles(name)),
  /** Renames a profile whole or not at all (#473): one call, checked at the rev it was read at. */
  renameFanProfile: (name: string, newName: string, expectedRev?: number) =>
    request<FanProfile>("PUT", writeQuery(routes.fanProfileRename(name), expectedRev), { name: newName }),

  settings: () => request<Settings>("GET", routes.settings),
  /** The whole settings in, saved at the `rev` they were read at (#473). */
  putSettings: (body: Settings, expectedRev?: number) =>
    request<Settings>("PUT", writeQuery(routes.settings, expectedRev), body),

  /** The endpoints to pick from and what the current choice resolved to (#166). */
  audioSources: () => request<AudioSources>("GET", routes.audioSources),
  /** The only writer of the pick; answers what it resolved to. */
  putAudioSource: (body: AudioSource) => request<ResolvedAudioSource>("PUT", routes.audioSource, body),
  /** Takes a live-test lease; the readings poll renews it. */
  putAudioTest: (body: AudioTestRequest) => request<AudioTestLease>("PUT", routes.audioTest, body),
  /** Reads and renews a lease (410 when it is unknown or expired). */
  getAudioTest: (lease: string) =>
    request<AudioTestState>("GET", `${routes.audioTest}?lease=${encodeURIComponent(lease)}`),
  /** Ends a lease now, so turning Listen off closes the microphone at once. */
  releaseAudioTest: (lease: string) =>
    request<unknown>("DELETE", `${routes.audioTest}?lease=${encodeURIComponent(lease)}`),
  dismissZonePanel: () => request<unknown>("POST", routes.dismissZonePanel),
  /** Hides one hardware note on every viewer (#580). It comes back when its cause clears and returns. */
  dismissFault: (key: string) => request<unknown>("POST", routes.faultDismiss(key)),
  /** Puts a hidden hardware note back on its page while its condition is still active (#580 C2). */
  showFaultAgain: (key: string) => request<unknown>("DELETE", routes.faultDismiss(key)),
  /** The owner reached the end of the onboarding: the window stops opening by itself. */
  completeOnboarding: () => request<unknown>("POST", routes.onboardingComplete),

  /** Every numeric display with its config and the value it shows now. */
  displays: () => request<DisplayStatus[]>("GET", routes.displays),
  /** Saves a display's config. The daemon starts driving the display from it. */
  putDisplay: (id: string, body: DisplayConfig, expectedRev?: number) =>
    request<DisplayConfig>("PUT", writeQuery(routes.display(id), expectedRev), body),
  /** Removes the config: the daemon stops writing and closes the device. */
  deleteDisplay: (id: string) => request<unknown>("DELETE", routes.display(id)),
  /** The number a display with the `api` source shows. */
  putDisplayValue: (id: string, body: SetDisplayValue) => request<SetDisplayValue>("PUT", routes.displayValue(id), body),

  configExport: () => request<ExportBundle>("GET", routes.configExport),
  configImport: (bundle: ExportBundle) => request<ConfigImported>("POST", routes.configImport, bundle),
};
