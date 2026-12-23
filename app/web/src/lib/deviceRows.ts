// The Devices list as rows (#715): what each row is called, its second line, its LED count and the
// one status it shows. Pure, so every part of the screen draws from the same answer.

import { ledWord } from "@/lib/format";
import type { ChainPartKind } from "@/proto/ChainPartKind";
import type { ChainView } from "@/proto/ChainView";
import type { DeviceInfo } from "@/proto/DeviceInfo";
import type { DeviceKind } from "@/proto/DeviceKind";
import type { LightView } from "@/proto/LightView";
import type { ZoneInfo } from "@/proto/ZoneInfo";

export const KIND_LABEL: Record<DeviceKind, string> = {
  motherboard: "Motherboard",
  dram: "Memory",
  keyboard: "Keyboard",
  mouse: "Mouse",
  microphone: "Microphone",
  headset: "Headset",
  led_strip: "Light strip",
  gpu: "Graphics card",
  other: "Other",
};

const PART_LABEL: Record<ChainPartKind, string> = { fan: "Fan", strip: "Strip", other: "Other" };

export type RowStatus =
  | "not_answering"
  | "not_saved"
  | "blinking"
  | "not_set_up"
  | "nothing_plugged_in"
  | "no_lights"
  | "back"
  | "connected";

export const ROW_STATUS: Record<RowStatus, { words: string; tone: "ok" | "work" | "warn" | "down" | "mute" }> = {
  not_answering: { words: "Not answering", tone: "down" },
  not_saved: { words: "Not saved", tone: "down" },
  blinking: { words: "Blinking", tone: "work" },
  not_set_up: { words: "Not set up", tone: "warn" },
  nothing_plugged_in: { words: "Nothing plugged in", tone: "mute" },
  no_lights: { words: "No lights listed", tone: "warn" },
  back: { words: "Back just now", tone: "ok" },
  connected: { words: "Connected", tone: "ok" },
};

/**
 * `light` is a device or zone that is one light, `board` a device with several zones, `header` a
 * resizable ARGB header (on its own row, or in its device's row), `part` a device on a header.
 */
export type RowType = "light" | "board" | "header" | "part";

export interface DeviceRow {
  key: string;
  type: RowType;
  /** 0 a device, 1 a zone under it, 2 a device on a header. */
  depth: 0 | 1 | 2;
  deviceId: string;
  /** Null for the row of a device with several zones or none. */
  zoneIndex: number | null;
  /** Null when the row stands for no single light. */
  lightId: string | null;
  title: string;
  /** The title with the address when two rows cannot be told apart: the accessible name. */
  name: string;
  /** The second line. */
  sub: string;
  /** The second line the row reads in its other state (absent or here), so a row can keep room for
   *  both and never change height (#715). Null where the line never changes. */
  altSub: string | null;
  /** The count cell; null is a blank one. */
  count: string | null;
  /** The number inside `count` when it is a LED count. */
  leds: number | null;
  /** Null: a device on a header, whose header carries the status. */
  status: RowStatus | null;
}

export interface DeviceGroup {
  device: DeviceInfo;
  /** The device's own row first, then its zones and the devices on its headers in order. */
  rows: DeviceRow[];
}

export interface RowsInput {
  /** In the order they are to be listed (`holdOrder`). */
  devices: readonly DeviceInfo[];
  lights: readonly LightView[] | null;
  chains: readonly ChainView[] | null;
  /** Lights whose last edit failed. */
  notSaved?: ReadonlySet<string>;
  /** Devices whose last white-balance write failed. */
  notSavedDevices?: ReadonlySet<string>;
  /** Lights a Blink is running on. */
  blinking?: ReadonlySet<string>;
  /** Devices that answered again since the last read. */
  cameBack?: Readonly<Record<string, boolean>>;
}

/**
 * The order the list is in: the devices that are not there first, then by kind - the board first,
 * then the memory, the card, the fans, the strips and the peripherals.
 */
const KIND_RANK: Record<DeviceKind, number> = {
  motherboard: 0,
  dram: 1,
  gpu: 2,
  other: 3,
  led_strip: 4,
  keyboard: 5,
  mouse: 5,
  microphone: 5,
  headset: 5,
};

/**
 * The list's order, held while the page is open: ids keep their places, so a device that drops off
 * or reconnects changes its words where it stands. A device not seen before goes where today's
 * order puts it, without moving the others past each other. An id that is gone keeps its place for
 * when it returns. Returns `held` itself when there is nothing new.
 */
export function holdOrder(held: readonly string[], devices: readonly DeviceInfo[]): readonly string[] {
  const known = new Set(held);
  const fresh = devices.filter((d) => !known.has(d.id));
  if (fresh.length === 0) return held;
  const byId = new Map(devices.map((d) => [d.id, d]));
  const before = (a: DeviceInfo, b: DeviceInfo) =>
    a.connected !== b.connected ? !a.connected : KIND_RANK[a.kind] < KIND_RANK[b.kind];
  const order = [...held];
  for (const d of fresh) {
    const at = order.findIndex((id) => {
      const other = byId.get(id);
      return other !== undefined && before(d, other);
    });
    order.splice(at < 0 ? order.length : at, 0, d.id);
  }
  return order;
}

/** The devices listed in the held order. */
export function inOrder(held: readonly string[], devices: readonly DeviceInfo[]): DeviceInfo[] {
  const at = new Map(held.map((id, i) => [id, i]));
  return [...devices].sort((a, b) => (at.get(a.id) ?? held.length) - (at.get(b.id) ?? held.length));
}

/** The address in a device's location (two ENE DRAM sticks differ only here), else its serial. */
function address(d: DeviceInfo): string | null {
  return d.location.match(/0x[0-9a-fA-F]+/g)?.pop() ?? (d.serial || null);
}

function countOf(leds: number): Pick<DeviceRow, "count" | "leds"> {
  return leds === 0 ? { count: "Size unknown", leds: null } : { count: `${leds} ${ledWord(leds)}`, leds };
}

const BLANK = { count: null, leds: null } as const;

function ownName(view: LightView | undefined): string | null {
  return view?.light.name?.trim() || null;
}

/**
 * The status of one row: the highest that applies wins. `header` is the chain of a resizable
 * header's own row.
 */
function statusOf(
  device: DeviceInfo,
  lightIds: readonly string[],
  header: ChainView | undefined,
  input: RowsInput,
): RowStatus {
  if (!device.connected) return "not_answering";
  if (input.notSavedDevices?.has(device.id) || lightIds.some((id) => input.notSaved?.has(id))) return "not_saved";
  if (lightIds.some((id) => input.blinking?.has(id))) return "blinking";
  if (header?.state === "not_set_up") return "not_set_up";
  if (header?.state === "empty") return "nothing_plugged_in";
  if (device.zones.length === 0) return "no_lights";
  if (input.cameBack?.[device.id]) return "back";
  return "connected";
}

/** The devices on a set-up header, as rows under it. */
function partRows(device: DeviceInfo, chain: ChainView, input: RowsInput): DeviceRow[] {
  if (chain.state !== "set_up") return [];
  return chain.parts.map((view) => {
    const id = view.light.id;
    const copies = view.light.copies ?? 1;
    const kind = view.light.kind ?? (view.light.arrangement === "ring" ? "fan" : "strip");
    return {
      key: id,
      type: "part",
      depth: 2,
      deviceId: device.id,
      zoneIndex: chain.zone_index,
      lightId: id,
      title: view.label,
      name: view.label,
      sub: copies > 1 ? `Shown ${copies} times` : PART_LABEL[kind],
      ...countOf(view.led_count),
      altSub: null,
      status: input.notSaved?.has(id) ? "not_saved" : input.blinking?.has(id) ? "blinking" : null,
    };
  });
}

/** "7 devices", or "8 alike devices" for one run the header shows 8 times. */
function onHeader(chain: ChainView): string | null {
  if (chain.state !== "set_up") return null;
  const copies = chain.parts.length === 1 ? (chain.parts[0]?.light.copies ?? 1) : 1;
  if (copies > 1) return `${copies} alike devices`;
  return `${chain.parts.length} ${chain.parts.length === 1 ? "device" : "devices"}`;
}

/** The row of one zone, without its collision address: the device's only row, or a zone under it. */
function zoneRow(device: DeviceInfo, zone: ZoneInfo, own: boolean, input: RowsInput): DeviceRow {
  const chain = input.chains?.find((c) => c.device_id === device.id && c.zone_index === zone.index);
  const lights = input.lights?.filter((l) => l.light.device_id === device.id && l.light.zone_index === zone.index) ?? [];
  const setUp = chain?.state === "set_up";
  // A set-up header's lights are its parts, which have rows of their own.
  const light = !setUp && lights.length === 1 ? lights[0] : undefined;
  const header = zone.resizable;
  const named = ownName(light);
  const devices = chain ? onHeader(chain) : null;
  const maker = `${KIND_LABEL[device.kind]} · ${device.vendor}`;

  let title: string;
  let sub: string;
  if (own) {
    // The zone's name is the title when it is what tells devices of one name apart.
    const twins = input.devices.filter((d) => d.name === device.name);
    const byZone =
      twins.length > 1 &&
      zone.name.trim() !== "" &&
      twins.filter((d) => d.zones.length === 1 && d.zones[0]?.name === zone.name).length === 1 &&
      twins.some((d) => d.zones[0]?.name !== zone.name);
    // A twin whose zone has no name is told apart by its place among them.
    const numbered = twins.length > 1 && zone.name.trim() === "" ? `${device.name} ${twins.indexOf(device) + 1}` : null;
    title = named ?? (byZone ? zone.name : (numbered ?? device.name));
    sub = byZone ? device.name : maker;
    if (devices) sub = `${sub} · ${devices}`;
  } else {
    title = named ?? (zone.name.trim() || `${device.name} ${zone.index + 1}`);
    sub = header ? (devices ? `ARGB header · ${devices}` : "ARGB header") : device.name;
  }

  const leds = chain?.state === "empty" ? null : zone.led_count;
  const key = own ? device.id : `${device.id}#${zone.index}`;
  const lightIds = setUp ? [] : lights.map((l) => l.light.id);
  // A header is blinked whole, under its row's own key, set up or not.
  if (chain && input.blinking?.has(key)) lightIds.push(key);
  return {
    key,
    type: header ? "header" : "light",
    depth: own ? 0 : 1,
    deviceId: device.id,
    zoneIndex: zone.index,
    lightId: light?.light.id ?? null,
    title,
    name: title,
    sub,
    ...(leds === null ? BLANK : countOf(leds)),
    altSub: null,
    // The white balance is the device's, so only the device's own row carries its failure.
    status: statusOf(device, lightIds, chain, own ? input : { ...input, notSavedDevices: undefined }),
  };
}

function groupOf(device: DeviceInfo, input: RowsInput): DeviceGroup {
  const chainAt = (zone: number) => input.chains?.find((c) => c.device_id === device.id && c.zone_index === zone);
  const under = (zone: ZoneInfo) => {
    const chain = chainAt(zone.index);
    return chain ? partRows(device, chain, input) : [];
  };
  const only = device.zones.length === 1 ? device.zones[0] : undefined;
  if (only) return { device, rows: [zoneRow(device, only, true, input), ...under(only)] };

  const n = device.zones.length;
  const headers = device.zones.every((z) => z.resizable);
  const board: DeviceRow = {
    key: device.id,
    type: "board",
    depth: 0,
    deviceId: device.id,
    zoneIndex: null,
    lightId: null,
    title: device.name,
    name: device.name,
    sub: `${KIND_LABEL[device.kind]} · ${device.vendor}`,
    count: n === 0 ? null : `${n} ${headers ? "headers" : "lights"}`,
    leds: null,
    altSub: null,
    status: statusOf(device, [], undefined, input),
  };
  return {
    device,
    rows: [board, ...device.zones.flatMap((z) => [zoneRow(device, z, false, input), ...under(z)])],
  };
}

/**
 * Adds the address where rows cannot be told apart, and the advice to the second line of a device
 * that is not answering. An absent device that shares its title keeps what identifies it in front
 * of the advice.
 */
function finish(groups: DeviceGroup[]): DeviceGroup[] {
  const heads = groups.map((g) => g.rows[0]!);
  return groups.map(({ device, rows }, i) => {
    const head = heads[i]!;
    const titled = heads.filter((h) => h.title === head.title);
    const twins = titled.filter((h) => h.sub === head.sub);
    const mark = twins.length > 1 ? (address(device) ?? `#${twins.indexOf(head) + 1}`) : null;
    const here = mark ? `${head.sub} · ${mark}` : head.sub;
    const who = titled.length < 2 ? null : mark ? `${KIND_LABEL[device.kind]} · ${mark}` : head.sub;
    const away = who ? `${who}. Check it is plugged in` : "Check it is plugged in";
    const sub = device.connected ? here : away;
    const altSub = device.connected ? away : here;
    let headName = mark ? `${head.title} ${mark}` : head.title;
    if (!device.connected && who && !mark) headName = `${head.title}, ${head.sub}`;
    return {
      device,
      rows: rows.map((row, at) =>
        at === 0 ? { ...row, name: headName, sub, altSub } : { ...row, name: mark ? `${row.title} ${mark}` : row.title },
      ),
    };
  });
}

export function deviceRows(input: RowsInput): DeviceGroup[] {
  return finish(input.devices.map((d) => groupOf(d, input)));
}
