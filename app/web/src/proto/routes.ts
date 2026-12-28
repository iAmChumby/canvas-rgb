// Mirrors crates/canvas-proto/src/api.rs `routes`. Spine file: edit only through the spine owner.
// Every request needs `Authorization: Bearer <token>` except GET STATUS (G9).
export const routes = {
  status: "/api/v1/status",
  output: "/api/v1/output",
  devices: "/api/v1/devices",
  devicesUnknown: "/api/v1/devices/unknown",
  hardware: "/api/v1/hardware",
  drivers: "/api/v1/drivers",
  driver: (id: string) => `/api/v1/drivers/${encodeURIComponent(id)}`,
  deviceZone: (id: string, zone: number) => `/api/v1/devices/${encodeURIComponent(id)}/zones/${zone}`,
  deviceIdentify: (id: string) => `/api/v1/devices/${encodeURIComponent(id)}/identify`,
  // GET every device's white balance (#50); PUT one device's; DELETE sets it back to neutral.
  whiteBalance: "/api/v1/white-balance",
  deviceWhiteBalance: (id: string) => `/api/v1/devices/${encodeURIComponent(id)}/white-balance`,
  effects: "/api/v1/effects",
  effect: (id: string) => `/api/v1/effects/${id}`,
  effectActivate: (id: string) => `/api/v1/effects/${id}/activate`,
  // POST a PresetCreate: saves a user preset (409 on a name taken by a built-in or user preset).
  effectPresets: (id: string) => `/api/v1/effects/${id}/presets`,
  // PUT a PresetReplace (overwrite and/or rename; 409 when `expected` is stale); DELETE removes it.
  effectPreset: (id: string, name: string) => `/api/v1/effects/${id}/presets/${encodeURIComponent(name)}`,
  // POST an ImportEffect: a SignalRGB-format HTML effect to add to the effects folder.
  // 409 when the name is taken and no replace is asked for; 422 when the file does not parse.
  effectsImport: "/api/v1/effects/import",
  // POST an EffectInspectRequest: dry-check an HTML effect without writing anything to disk (#1182).
  effectsInspect: "/api/v1/effects/inspect",
  // GET an EffectSource: the HTML of an `html:` effect (user or stock) and the file name Save
  // writes. A Rust built-in answers 404.
  effectSource: (id: string) => `/api/v1/effects/${id}/source`,
  // POST an EffectPreviewRequest: a draft's HTML and the editor's props, answered with the
  // schema, the runtime's errors (with their line and column) and its 64x40 loop. 503 with
  // Retry-After while two previews render.
  effectPreview: "/api/v1/effects/preview",
  // GET the draft on the lights (DraftStatus); PUT a DraftRequest starts or renews it; DELETE
  // stops it and restores the effect it took over from.
  effectsDraft: "/api/v1/effects/draft",
  // DELETE removes a user effect (an `html:` id).
  // GET every peripheral the adapters see; GET one peripheral's detail; PATCH writes the
  // changed keys to the device; PUT the access says what the daemon may do with it.
  peripherals: "/api/v1/peripherals",
  peripheral: (id: string) => `/api/v1/peripherals/${encodeURIComponent(id)}`,
  peripheralAccess: (id: string) => `/api/v1/peripherals/${encodeURIComponent(id)}/access`,
  // GET the stage of the read of one peripheral that is open now (ReadProgress); answers at once.
  peripheralRead: (id: string) => `/api/v1/peripherals/${encodeURIComponent(id)}/read`,
  // POST a CreateProfileRequest: creates a first saved profile on a blank controller (#1172).
  peripheralCreateProfile: (id: string) => `/api/v1/peripherals/${encodeURIComponent(id)}/profile`,
  // GET binary: u16 LE w, u16 LE h, u16 LE frames, then frames*w*h*3 RGB (64x40, 24 frames, 12 fps).
  effectThumbnail: (id: string) => `/api/v1/effects/${encodeURIComponent(id)}/thumbnail`,
  effectFavorite: (id: string) => `/api/v1/effects/${id}/favorite`,
  // GET every saved stack, summarised; the whole document in and out is `stack(id)`.
  stacks: "/api/v1/stacks",
  stack: (id: string) => `/api/v1/stacks/${encodeURIComponent(id)}`,
  // PUT a StackPreviewRequest (the draft, its epoch and seq); DELETE drops the preview.
  stackPreview: "/api/v1/stacks/preview",
  // GET a StackPack: the stack and its referenced user HTML effects, with no device ids or paths.
  stackExport: (id: string) => `/api/v1/stacks/${encodeURIComponent(id)}/export`,
  // POST a StackPackImportRequest (optional ?dry_run=true): preview or import a .canvas-stack.json file.
  stacksImport: "/api/v1/stacks/import",
  fans: "/api/v1/fans",
  // PUT a HotLimits: the user's "don't exceed" temperatures, one per kind of source.
  fanHot: "/api/v1/fans/hot",
  // PUT a PutGpuFansWithoutBoard: the advanced setting of #925.
  fanGpuWithoutBoard: "/api/v1/fans/gpu-without-board",
  // POST a FanTestAction (#1173). Progress is in GET /api/v1/fans.
  fanTest: "/api/v1/fans/test",
  fanHeader: (h: string) => `/api/v1/fans/headers/${h}`,
  fanHeaderAvailability: (h: string) => `/api/v1/fans/headers/${h}/availability`,
  fanProfile: "/api/v1/fans/profile",
  // PUT a FanProfile; DELETE removes it (409 for the active or last profile).
  fanProfiles: (name: string) => `/api/v1/fans/profiles/${encodeURIComponent(name)}`,
  // PUT a FanProfileName: renames a profile whole or not at all (#473).
  fanProfileRename: (name: string) => `/api/v1/fans/profiles/${encodeURIComponent(name)}/rename`,
  settings: "/api/v1/settings",
  audioSources: "/api/v1/audio/sources",
  audioSource: "/api/v1/audio/source",
  // PUT takes a lease; GET ?lease=<id> reads and renews it (410 when expired).
  audioTest: "/api/v1/audio/test",
  dismissZonePanel: "/api/v1/first-run/dismiss-zone-panel",
  // POST, no body: hide one hardware note (#580). The key is the fault's own dismissal key.
  faultDismiss: (key: string) => `/api/v1/faults/${encodeURIComponent(key)}/dismiss`,
  // POST, no body: the owner reached the end of the onboarding (Status.onboarding_complete).
  onboardingComplete: "/api/v1/onboarding/complete",
  // GET every numeric display with its config and the value it shows now; PUT a DisplayConfig
  // for one display; DELETE removes the config, stops writing and closes the device.
  displays: "/api/v1/displays",
  display: (id: string) => `/api/v1/displays/${encodeURIComponent(id)}`,
  displayValue: (id: string) => `/api/v1/displays/${encodeURIComponent(id)}/value`,
  configExport: "/api/v1/config/export",
  configImport: "/api/v1/config/import",
  quit: "/api/v1/quit",
  diagReadback: "/api/v1/diag/readback",
  // #575: GET lists the files a diagnostics zip would hold; POST writes it.
  diagBundle: "/api/v1/diag/bundle",
  // WebSocket; binary frames: u16 LE width, u16 LE height, width*height*3 RGB bytes.
  // Browsers cannot set headers on a WebSocket: pass the token as `?token=`.
  preview: "/api/v1/preview",
  // Scenes (0.14.0). GET ScenesResponse; POST SceneCreate.
  scenes: "/api/v1/scenes",
  // PUT ScenePut (409 with the current scene on a stale expected_rev, 422 on a broken rule); DELETE (409 for the last).
  scene: (id: string) => `/api/v1/scenes/${encodeURIComponent(id)}`,
  // PUT SceneActivePut: sets a scene, with a fade.
  sceneActive: "/api/v1/scenes/active",
  // PATCH Props: one group's effect values, no rebuild. Saved; the scene's rev goes up by one;
  // answers the whole Scene with its new rev.
  groupProps: (scene: string, group: string) =>
    `/api/v1/scenes/${encodeURIComponent(scene)}/groups/${encodeURIComponent(group)}/props`,
  // PUT GroupBrightnessPut. As groupProps: saved, rev + 1, answers the scene.
  groupBrightness: (scene: string, group: string) =>
    `/api/v1/scenes/${encodeURIComponent(scene)}/groups/${encodeURIComponent(group)}/brightness`,
  // POST GroupMove: moves or copies one group to another scene (#368). 409 with `which`
  // ("from" or "to") and that scene when a rev is stale, 422 when a scene rule is broken.
  groupMove: (scene: string, group: string) =>
    `/api/v1/scenes/${encodeURIComponent(scene)}/groups/${encodeURIComponent(group)}/move`,
  // GET LightsResponse.
  lights: "/api/v1/lights",
  // PATCH LightPatch; DELETE removes a light on a device the daemon never drives and answers a
  // LightDeleted (#414). Both use the same path; only the verb differs.
  light: (id: string) => `/api/v1/lights/${encodeURIComponent(id)}`,
  // POST FlashRequest.
  lightsFlash: "/api/v1/lights/flash",
  // WebSocket: a JSON index message, then binary frames (per light u16 LE index, u16 LE count, RGB).
  previewLights: "/api/v1/preview/lights",
  // WebSocket (#378): the picture ONE group draws, as the LEDs get it. The group id rides in the
  // query beside the token, like every preview socket: a browser cannot set headers on one.
  // Binary frames in the same format as `preview`: u16 LE width, u16 LE height, then
  // width*height*3 RGB bytes (always 80x50 here).
  previewGroup: "/api/v1/preview/group",
  // PATCH Props: an effect's starting values.
  effectDefaults: (id: string) => `/api/v1/effects/${encodeURIComponent(id)}/defaults`,
} as const;
