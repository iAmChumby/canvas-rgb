// The stack builder's model (D95.5): the draft's layers, the values, the area's names and
// geometry, and the session's epoch/sequence. Everything here is pure, so the builder's rules
// are tested without a DOM (D95.6 tests 15–17).

import type { DeviceInfo } from "@/proto/DeviceInfo";
import type { LayerArea } from "@/proto/LayerArea";
import type { LayerMask } from "@/proto/LayerMask";
import { areaBox, areaOnCanvas, areaWords, type GroupCanvas } from "@/lib/groupCanvas";
import type { MaskSource } from "@/proto/MaskSource";
import type { PropKind } from "@/proto/PropKind";
import type { Props } from "@/proto/props";
import type { PropValue } from "@/proto/PropValue";
import type { PropertyDef } from "@/proto/PropertyDef";
import type { PropertySchema } from "@/proto/PropertySchema";
import type { StackLayer } from "@/proto/StackLayer";
import type { StackLayerState } from "@/proto/StackLayerState";

/** `STACK_MAX_LAYERS`, `STACK_HTML_MAX`, `STACK_NAME_MAX` and `LAYER_NAME_MAX` from the spine. */
export const MAX_LAYERS = 8;
export const MAX_HTML_LAYERS = 2;
export const MAX_STACK_NAME = 60;
export const MAX_LAYER_NAME = 40;
/** The canvas the engine composes over (`CANVAS_WIDTH` × `CANVAS_HEIGHT`). */
export const CANVAS_W = 320;
export const CANVAS_H = 200;

/**
 * The effects the mask picker leads with (#256): the ones whose pictures read as a shape rather
 * than a wash of colour. Every other effect follows under "More".
 */
export const MASK_LEAD_EFFECTS = ["fire", "rain", "spiral", "aurora", "breathing", "gradient"] as const;

export function isHtmlEffect(effect: string): boolean {
  return effect.startsWith("html:");
}

/** Known effect ids from a loaded list (lowercased), or undefined before the list loads. */
export function knownEffectIds(
  effects: ReadonlyArray<{ id: string }> | null | undefined,
): ReadonlySet<string> | undefined {
  if (!effects) return undefined;
  return new Set(effects.map((effect) => effect.id.toLowerCase()));
}

/** Whether an HTML mask id resolves against `knownIds` (assumed yes while `knownIds` is unloaded). */
function maskResolves(effect: string, knownIds?: ReadonlySet<string>): boolean {
  return isHtmlEffect(effect) && (knownIds === undefined || knownIds.has(effect.toLowerCase()));
}

/** The HTML slots one layer takes, matching the daemon's `html_slots` (`crates/canvas-daemon/src/stacks.rs`):
 *  one for its own HTML effect and one for its HTML mask when that mask's effect resolves. */
export function layerHtmlSlots(layer: StackLayer, knownIds?: ReadonlySet<string>): number {
  const mask = layer.mask !== undefined && maskResolves(layer.mask.effect, knownIds);
  return (isHtmlEffect(layer.effect) ? 1 : 0) + (mask ? 1 : 0);
}

/** The HTML slots a stack runs: the sum of `layerHtmlSlots` over every layer (#256). */
export function htmlLayers(layers: StackLayer[], knownIds?: ReadonlySet<string>): number {
  return layers.reduce((total, layer) => total + layerHtmlSlots(layer, knownIds), 0);
}

/** The next free layer id (`l1` … `l8`), or null when the stack is full. */
export function nextLayerId(layers: StackLayer[]): string | null {
  for (let n = 1; n <= MAX_LAYERS; n++) {
    const id = `l${n}`;
    if (!layers.some((layer) => layer.id === id)) return id;
  }
  return null;
}

/** Why a layer cannot be added, or null when one can. */
export function addLayerRefusal(
  layers: StackLayer[],
  effect?: string,
  knownIds?: ReadonlySet<string>,
): string | null {
  if (layers.length >= MAX_LAYERS) return `A stack holds ${MAX_LAYERS} layers`;
  if (effect && isHtmlEffect(effect) && htmlLayers(layers, knownIds) >= MAX_HTML_LAYERS) {
    return `A stack holds ${MAX_HTML_LAYERS} HTML layers`;
  }
  return null;
}

/** Why changing a layer's effect to `effect` is refused, or null when it is allowed. */
export function layerEffectRefusal(
  layers: StackLayer[],
  id: string,
  effect: string,
  knownIds?: ReadonlySet<string>,
): string | null {
  const layer = layers.find((entry) => entry.id === id);
  const current = layer?.effect;
  if (
    isHtmlEffect(effect) &&
    !(current !== undefined && isHtmlEffect(current)) &&
    htmlLayers(layers, knownIds) >= MAX_HTML_LAYERS
  ) {
    return `A stack holds ${MAX_HTML_LAYERS} HTML layers`;
  }
  return null;
}

/** The value a property kind starts at. */
export function defaultValue(kind: PropKind): PropValue {
  switch (kind.type) {
    case "color":
      return { type: "color", value: kind.default };
    case "number":
      return { type: "number", value: kind.default };
    case "bool":
      return { type: "bool", value: kind.default };
    case "choice":
      return { type: "choice", value: kind.default };
    case "hue":
      return { type: "hue", value: kind.default };
    case "angle":
      return { type: "angle", value: kind.default };
  }
}

/** A layer's props over the schema's defaults: the map its controls show. */
export function layerValues(schema: PropertySchema | null | undefined, props: Props): Props {
  const values: Props = {};
  for (const def of schema?.properties ?? []) values[def.key] = defaultValue(def.kind);
  return { ...values, ...props };
}

/** A new layer, whole-canvas, Normal, 100 %, visible, with the effect's saved values or its defaults. */
export function makeLayer(
  effect: string,
  name: string,
  schema: PropertySchema | null | undefined,
  props: Props = {},
): StackLayer {
  return {
    id: "l1",
    name: name.slice(0, MAX_LAYER_NAME),
    effect,
    props: { ...layerValues(schema, props) },
    area: { kind: "canvas" },
    blend: "normal",
    opacity: 100,
    visible: true,
  };
}

// ---------------------------------------------------------------- masks (#256)

/** A new mask: the effect's own values, Brightness, not inverted, applied fully. */
export function makeMask(
  effect: string,
  schema: PropertySchema | null | undefined,
  props: Props = {},
): LayerMask {
  return {
    effect,
    props: { ...layerValues(schema, props) },
    source: "luma",
    invert: false,
    amount: 100,
  };
}

/** A layer's mask values over its schema's defaults: what the mask section's controls show. */
export function maskValues(schema: PropertySchema | null | undefined, mask: LayerMask): Props {
  return layerValues(schema, mask.props);
}

/** The layers with one layer's mask replaced (or removed). */
export function setLayerMask(layers: StackLayer[], id: string, mask: LayerMask | null): StackLayer[] {
  return layers.map((layer) => {
    if (layer.id !== id) return layer;
    const next: StackLayer = { ...layer };
    if (mask === null) delete next.mask;
    else next.mask = mask;
    return next;
  });
}

/** The layers with one layer's mask changed by `patch`. */
export function patchMask(layers: StackLayer[], id: string, patch: Partial<LayerMask>): StackLayer[] {
  return layers.map((layer) =>
    layer.id === id && layer.mask !== undefined ? { ...layer, mask: { ...layer.mask, ...patch } } : layer,
  );
}

/** True when `effect` may be a mask: never a stack (#256). */
export function maskEffectAllowed(effect: string): boolean {
  return !effect.startsWith("stack:");
}

/** Why `effect` cannot be a mask on `layers`, or null when it can: the HTML cap counts masks. */
export function maskRefusal(
  layers: StackLayer[],
  id: string,
  effect: string,
  knownIds?: ReadonlySet<string>,
): string | null {
  if (!maskEffectAllowed(effect)) return "A stack cannot be a mask";
  const layer = layers.find((entry) => entry.id === id);
  const current = layer?.mask?.effect;
  const currentTakesSlot = current !== undefined && maskResolves(current, knownIds);
  if (maskResolves(effect, knownIds) && !currentTakesSlot && htmlLayers(layers, knownIds) >= MAX_HTML_LAYERS) {
    return `A stack holds ${MAX_HTML_LAYERS} HTML layers`;
  }
  return null;
}

/** The source a mask reads, said as a control's label. */
export function maskSourceWords(source: MaskSource): string {
  return source === "alpha" ? "Alpha" : "Brightness";
}

/** The layer list with a new layer on top (the last one painted). */
export function addLayer(layers: StackLayer[], layer: StackLayer): StackLayer[] {
  return [...layers, layer];
}

/** The layer list with a new layer inserted at a bottom-first slot (0 under everything, `at` on top). */
export function insertLayerAt(layers: StackLayer[], layer: StackLayer, at: number): StackLayer[] {
  const place = Math.max(0, Math.min(layers.length, Math.round(at)));
  const next = [...layers];
  next.splice(place, 0, layer);
  return next;
}

export function removeLayer(layers: StackLayer[], id: string): StackLayer[] {
  return layers.filter((layer) => layer.id !== id);
}

/** Moves a layer to a bottom-first index; the others keep their order. */
export function moveLayer(layers: StackLayer[], id: string, to: number): StackLayer[] {
  const from = layers.findIndex((layer) => layer.id === id);
  if (from < 0) return layers;
  const target = Math.max(0, Math.min(layers.length - 1, to));
  if (target === from) return layers;
  const next = [...layers];
  const [moved] = next.splice(from, 1);
  if (!moved) return layers;
  next.splice(target, 0, moved);
  return next;
}

/** A copy with the layer's values and a fresh id, placed directly above it. */
export function duplicateLayer(
  layers: StackLayer[],
  id: string,
  knownIds?: ReadonlySet<string>,
): { layers: StackLayer[]; id: string | null } {
  const from = layers.findIndex((layer) => layer.id === id);
  const source = layers[from];
  if (!source) return { layers, id: null };
  const fresh = nextLayerId(layers);
  if (!fresh) return { layers, id: null };
  const added = layerHtmlSlots(source, knownIds);
  if (added > 0 && htmlLayers(layers, knownIds) + added > MAX_HTML_LAYERS) {
    return { layers, id: null };
  }
  const copy: StackLayer = {
    ...source,
    id: fresh,
    name: `${source.name} copy`.slice(0, MAX_LAYER_NAME),
    props: { ...source.props },
    area: { ...source.area },
    ...(source.mask
      ? { mask: { ...source.mask, props: { ...source.mask.props } } }
      : {}),
  };
  const next = [...layers];
  next.splice(from + 1, 0, copy);
  return { layers: next, id: fresh };
}

export function patchLayer(
  layers: StackLayer[],
  id: string,
  patch: Partial<StackLayer>,
): StackLayer[] {
  return layers.map((layer) => (layer.id === id ? { ...layer, ...patch } : layer));
}

export function toggleLayer(layers: StackLayer[], id: string): StackLayer[] {
  return layers.map((layer) =>
    layer.id === id ? { ...layer, visible: !layer.visible } : layer,
  );
}

/** Every layer's values, namespaced `{layer.id}.{key}`: what a stack preset stores (D95.1.7). */
export function mergedProps(
  layers: StackLayer[],
  schemas: Record<string, PropertySchema | null | undefined>,
): Props {
  const merged: Props = {};
  for (const layer of layers) {
    const values = layerValues(schemas[layer.effect], layer.props);
    for (const [key, value] of Object.entries(values)) {
      merged[`${layer.id}.${key}`] = value;
    }
  }
  return merged;
}

/**
 * A merged map put back into the layers: each layer takes its own keys, and a key its effect
 * does not have is dropped, as the daemon's activate drops one (D95.4.3).
 */
export function applyMergedProps(
  layers: StackLayer[],
  merged: Props,
  schemas: Record<string, PropertySchema | null | undefined>,
): StackLayer[] {
  return layers.map((layer) => {
    const prefix = `${layer.id}.`;
    const known = new Set((schemas[layer.effect]?.properties ?? []).map((def) => def.key));
    const props: Props = { ...layer.props };
    for (const [key, value] of Object.entries(merged)) {
      if (!key.startsWith(prefix)) continue;
      const own = key.slice(prefix.length);
      // Only the keys the effect has. A schema that is not here yet is not a licence to write
      // any key: the layer keeps its own values until the schema says what it takes.
      if (!known.has(own)) continue;
      props[own] = value;
    }
    return { ...layer, props };
  });
}

/** The stack's schema as the API derives it: every layer's properties, namespaced (D95.4.3). */
export function stackSchema(
  name: string,
  layers: StackLayer[],
  schemas: Record<string, PropertySchema | null | undefined>,
): PropertySchema {
  const properties: PropertyDef[] = [];
  const needs = { screen: false, audio: false };
  const names: string[] = [];
  for (const layer of layers) {
    const schema = schemas[layer.effect];
    // A mask's effect reads its own inputs too (#256).
    if (layer.mask) {
      const maskSchema = schemas[layer.mask.effect];
      if (maskSchema) {
        needs.screen ||= maskSchema.needs.screen;
        needs.audio ||= maskSchema.needs.audio;
      }
    }
    if (schema) {
      needs.screen ||= schema.needs.screen;
      needs.audio ||= schema.needs.audio;
      names.push(schema.name);
      for (const def of schema.properties) {
        properties.push({
          key: `${layer.id}.${def.key}`,
          label: `${layer.name} · ${def.label}`,
          kind: def.kind,
        });
      }
    } else {
      names.push(layer.effect);
    }
  }
  const count = names.length;
  return {
    id: `stack:${name}`,
    name,
    description: count === 0 ? "No layers yet" : `${count} ${count === 1 ? "layer" : "layers"}: ${names.join(", ")}`,
    needs,
    properties,
    presets: [],
  };
}

// ---------------------------------------------------------------- names

const RESERVED = new Set([
  "con", "prn", "aux", "nul",
  "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9",
  "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
]);

function nameProblem(name: string, max: number, what: string): string | null {
  const trimmed = name.trim();
  if (trimmed.length === 0) return `A ${what} needs a name`;
  if (trimmed !== name) return `"${name}" has a space at either end`;
  if (!/^[A-Za-z0-9 ._-]+$/.test(name)) {
    return `"${name}" may only hold letters, digits, spaces, '-', '_' and '.'`;
  }
  if (name.includes("..")) return `"${name}" must not hold '..'`;
  if (name.endsWith(" ") || name.endsWith(".")) return `"${name}" must not end in a space or a dot`;
  const base = name.split(".")[0] ?? name;
  if (RESERVED.has(base.toLowerCase())) return `"${base}" is a name Windows reserves`;
  if ([...name].length > max) return `A ${what} is at most ${max} characters`;
  return null;
}

/** What is wrong with a stack's name, or null. The daemon is the authority; this is the prompt. */
export function stackNameProblem(name: string, others: string[]): string | null {
  const basic = nameProblem(name, MAX_STACK_NAME, "stack name");
  if (basic) return basic;
  if (name.toLowerCase() === "preview") return `"${name}" is reserved for the stack preview route`;
  if (others.some((other) => other.toLowerCase() === name.toLowerCase())) {
    return `"${name}" is already another stack's name`;
  }
  return null;
}

export function layerNameProblem(name: string): string | null {
  return nameProblem(name, MAX_LAYER_NAME, "layer name");
}

// ---------------------------------------------------------------- the session

/** 16 random hex characters, made when the builder opens (D95.4.4). */
export function newEpoch(): string {
  const bytes = new Uint8Array(8);
  if (typeof globalThis.crypto?.getRandomValues === "function") {
    globalThis.crypto.getRandomValues(bytes);
  } else {
    for (let i = 0; i < bytes.length; i++) bytes[i] = Math.floor(Math.random() * 256);
  }
  return [...bytes].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

/**
 * A builder session's epoch and sequence. `next()` is the sequence for the next PUT; `observe()`
 * takes the daemon's answer, so a superseded PUT (`applied: false`) advances the sequence past
 * the one that owns the preview. A dropped PUT is never resent: only a new change sends again.
 */
export class StackSession {
  readonly epoch: string;
  seq: number;
  constructor(epoch: string = newEpoch()) {
    this.epoch = epoch;
    this.seq = 0;
  }

  next(): { epoch: string; seq: number } {
    this.seq += 1;
    return { epoch: this.epoch, seq: this.seq };
  }

  observe(answer: { epoch?: string; seq?: number }): void {
    if (answer.epoch !== undefined && answer.epoch === this.epoch && answer.seq !== undefined && answer.seq > this.seq) {
      this.seq = answer.seq;
    }
  }
}

// ---------------------------------------------------------------- areas

export interface Bounds {
  x: number;
  y: number;
  width: number;
  height: number;
}

/**
 * The layers as the daemon must receive them (#118): every rect area clamped to the canvas.
 * The daemon refuses an edge past the canvas, but a stack saved before that rule can still hold
 * one, and the editor sends stored areas back as they are. The compositor already draws such a
 * layer into its on-canvas box, so clamping to that box changes nothing on screen and lets the
 * stack save again. A rect wholly off the canvas becomes an empty one, which paints nothing,
 * as before.
 */
export function layersForServer(layers: StackLayer[]): StackLayer[] {
  return layers.map((layer) => {
    const area = layer.area;
    if (area.kind !== "rect") return layer;
    const x0 = Math.min(CANVAS_W, Math.max(0, area.x));
    const y0 = Math.min(CANVAS_H, Math.max(0, area.y));
    const x1 = Math.min(CANVAS_W, Math.max(x0, area.x + area.width));
    const y1 = Math.min(CANVAS_H, Math.max(y0, area.y + area.height));
    if (x0 === area.x && y0 === area.y && x1 - x0 === area.width && y1 - y0 === area.height) return layer;
    return { ...layer, area: { kind: "rect", x: x0, y: y0, width: x1 - x0, height: y1 - y0 } };
  });
}

/** JSON with every object's keys sorted: two documents with the same values read the same. */
export function stableJson(value: unknown): string {
  return JSON.stringify(value, (_, held: unknown) =>
    held !== null && typeof held === "object" && !Array.isArray(held)
      ? Object.fromEntries(Object.entries(held).sort(([a], [b]) => (a < b ? -1 : 1)))
      : held,
  );
}

/** Where an area paints on the group's canvas: a rect, the canvas, or the box of its lights. */
export function areaBounds(area: LayerArea, canvas: GroupCanvas | null): Bounds | null {
  const box = areaBox(canvas, area);
  return box ? { x: box.x, y: box.y, width: box.width, height: box.height } : null;
}

/** True when the area has a place on this group's canvas. */
export function areaIsOnCanvas(area: LayerArea, canvas: GroupCanvas | null): boolean {
  return areaOnCanvas(canvas, area);
}

/** What an area is called in a layer row and in the picked layer's area line. */
export function areaName(
  area: LayerArea,
  canvas: GroupCanvas | null,
  devices: DeviceInfo[] | null,
): string {
  return areaWords(canvas, area, devices);
}

/** A rectangle's position, said under its size. */
export function areaPosition(area: LayerArea): string | null {
  if (area.kind !== "rect") return null;
  return `x ${Math.round(area.x)}, y ${Math.round(area.y)}`;
}

export function roundRect(bounds: Bounds): Bounds {
  return {
    x: Math.round(bounds.x),
    y: Math.round(bounds.y),
    width: Math.round(bounds.width),
    height: Math.round(bounds.height),
  };
}

// ---------------------------------------------------------------- picker geometry

export interface PickerView {
  /** 1 is the whole desk in the stage. */
  zoom: number;
  panX: number;
  panY: number;
}

export interface StageBox {
  left: number;
  top: number;
  width: number;
  height: number;
}

/**
 * Pointer → canvas through the stage's view (D95.2.6): `base = stage.clientWidth / 320`,
 * `canvas_x = css_x / (base × zoom) − pan_x`. A point outside the desk clamps at its edge, so a
 * drag that starts beside the desk still draws from the edge.
 */
export function pointerToCanvas(
  clientX: number,
  clientY: number,
  box: StageBox,
  view: PickerView,
): { x: number; y: number } {
  const base = box.width / CANVAS_W;
  const k = base * view.zoom || 1;
  const x = (clientX - box.left) / k - view.panX;
  const y = (clientY - box.top) / k - view.panY;
  return {
    x: Math.min(CANVAS_W, Math.max(0, x)),
    y: Math.min(CANVAS_H, Math.max(0, y)),
  };
}

/**
 * Pointer → canvas for the builder's stage (#257), one scale per axis: the picture's box is
 * 320:200 by its CSS, but a box whose height is clamped (a short window) is not, and a scale taken
 * from the width alone would drift in y by the difference. A point outside the box clamps at its
 * edge.
 */
export function pointerToStage(clientX: number, clientY: number, box: StageBox): { x: number; y: number } {
  const kx = box.width > 0 ? box.width / CANVAS_W : 1;
  const ky = box.height > 0 ? box.height / CANVAS_H : kx;
  return {
    x: Math.min(CANVAS_W, Math.max(0, (clientX - box.left) / kx)),
    y: Math.min(CANVAS_H, Math.max(0, (clientY - box.top) / ky)),
  };
}

/** The rectangle two canvas points draw, whole pixels and at least one. */
export function rectFromDrag(a: { x: number; y: number }, b: { x: number; y: number }): Bounds {
  const x0 = Math.min(a.x, b.x);
  const y0 = Math.min(a.y, b.y);
  const x1 = Math.max(a.x, b.x);
  const y1 = Math.max(a.y, b.y);
  const x = Math.round(Math.min(CANVAS_W - 1, Math.max(0, x0)));
  const y = Math.round(Math.min(CANVAS_H - 1, Math.max(0, y0)));
  return {
    x,
    y,
    width: Math.max(1, Math.round(Math.min(CANVAS_W - x, x1 - x0))),
    height: Math.max(1, Math.round(Math.min(CANVAS_H - y, y1 - y0))),
  };
}

/** The smallest a dragged rectangle gets, in canvas units. */
export const MIN_AREA = 4;

/**
 * A rectangle from its four edges, each rounded to a whole unit on its own, so the right and
 * bottom edges never round past the canvas the way a rounded x plus a rounded width can
 * (219.5 + 100.5 is 220 + 101 = 321).
 */
export function boundsFromEdges(x0: number, y0: number, x1: number, y1: number): Bounds {
  const left = Math.round(x0);
  const top = Math.round(y0);
  return { x: left, y: top, width: Math.round(x1) - left, height: Math.round(y1) - top };
}

/** A rectangle moved by a canvas-unit delta, kept whole inside the canvas. */
export function moveBounds(start: Bounds, dx: number, dy: number): Bounds {
  const x = Math.min(CANVAS_W - start.width, Math.max(0, start.x + dx));
  const y = Math.min(CANVAS_H - start.height, Math.max(0, start.y + dy));
  return boundsFromEdges(x, y, x + start.width, y + start.height);
}

/**
 * A rectangle resized by dragging one handle by a canvas-unit delta. `sx` and `sy` are the
 * handle's direction (-1 the left or top edge, 1 the right or bottom, 0 an axis it leaves alone);
 * the opposite edge stays put. The result stays inside the canvas and at least `MIN_AREA` each
 * way. `keepAspect` (a corner with Shift) holds the starting ratio.
 */
export function resizeBounds(
  start: Bounds,
  sx: -1 | 0 | 1,
  sy: -1 | 0 | 1,
  dx: number,
  dy: number,
  keepAspect = false,
): Bounds {
  const right = start.x + start.width;
  const bottom = start.y + start.height;
  // The smallest a side gets is MIN_AREA, or the side's own length when it started shorter (the
  // picker draws one-unit rectangles): a resize never grows a small area and never leaves the canvas.
  const minW = Math.min(MIN_AREA, start.width);
  const minH = Math.min(MIN_AREA, start.height);
  let x0 = start.x;
  let x1 = right;
  let y0 = start.y;
  let y1 = bottom;
  if (sx < 0) x0 = Math.max(0, Math.min(right - minW, start.x + dx));
  if (sx > 0) x1 = Math.min(CANVAS_W, Math.max(start.x + minW, right + dx));
  if (sy < 0) y0 = Math.max(0, Math.min(bottom - minH, start.y + dy));
  if (sy > 0) y1 = Math.min(CANVAS_H, Math.max(start.y + minH, bottom + dy));
  if (keepAspect && sx !== 0 && sy !== 0) {
    const room = {
      w: sx > 0 ? CANVAS_W - start.x : right,
      h: sy > 0 ? CANVAS_H - start.y : bottom,
    };
    const most = Math.min(room.w / start.width, room.h / start.height);
    const least = Math.max(minW / start.width, minH / start.height);
    const want = Math.max((x1 - x0) / start.width, (y1 - y0) / start.height);
    const scale = Math.min(most, Math.max(least, want));
    const w = start.width * scale;
    const h = start.height * scale;
    if (sx < 0) x0 = right - w;
    else x1 = start.x + w;
    if (sy < 0) y0 = bottom - h;
    else y1 = start.y + h;
  }
  return boundsFromEdges(x0, y0, x1, y1);
}

export interface AreaReadout {
  /** The line's first part: "Rectangle 110 × 46", "Whole canvas", "Keyboard · Zone 1". */
  title: string;
  /** The muted second part: "x 16, y 150". */
  detail: string | null;
}

export function areaReadout(
  area: LayerArea,
  canvas: GroupCanvas | null,
  devices: DeviceInfo[] | null,
): AreaReadout {
  if (area.kind === "rect") {
    return {
      title: `Rectangle ${Math.round(area.width)} × ${Math.round(area.height)}`,
      detail: areaPosition(area),
    };
  }
  return { title: areaName(area, canvas, devices), detail: null };
}

// ---------------------------------------------------------------- the stage (#257)

/** One layer's frame on the stage: where its area paints, and how big that is. */
export interface StageFrame {
  id: string;
  bounds: Bounds;
  kind: LayerArea["kind"];
  /** Width × height in canvas units: the smallest area under a press wins. */
  area: number;
  /** The layer's place in the stack, bottom first: a tie goes to the one painted on top. */
  index: number;
}

/**
 * Every frame the stage draws, bottom first: a layer that is switched off paints nothing, so it
 * has no frame, and one whose device is not on the desk has nowhere to draw.
 *
 * A layer at opacity 0 keeps its frame on purpose: it paints nothing either, but it is still a
 * layer, and the frame is the only place on the picture where it can be found, picked and
 * brought back. Do not skip it here.
 */
export function stageFrames(layers: StackLayer[], canvas: GroupCanvas | null): StageFrame[] {
  const frames: StageFrame[] = [];
  layers.forEach((layer, index) => {
    if (!layer.visible) return;
    const bounds = areaBounds(layer.area, canvas);
    if (!bounds) return;
    const width = Math.max(0, bounds.width);
    const height = Math.max(0, bounds.height);
    frames.push({ id: layer.id, bounds, kind: layer.area.kind, area: width * height, index });
  });
  return frames;
}

/**
 * The frames in the order a press takes them: the smallest area under the point wins, a
 * whole-canvas layer comes last however big it is, and an equal area goes to the layer painted
 * on top. `layerAtPoint` then takes the first frame that holds the point.
 */
export function stageHitOrder(frames: StageFrame[]): StageFrame[] {
  const rank = (frame: StageFrame) => (frame.kind === "canvas" ? 1 : 0);
  return [...frames].sort(
    (a, b) => rank(a) - rank(b) || a.area - b.area || b.index - a.index,
  );
}

/** The layer a press at `point` picks, or null when nothing is under it. */
export function layerAtPoint(
  layers: StackLayer[],
  canvas: GroupCanvas | null,
  point: { x: number; y: number },
): string | null {
  const hit = stageHitOrder(stageFrames(layers, canvas)).find(
    (frame) =>
      point.x >= frame.bounds.x &&
      point.x <= frame.bounds.x + frame.bounds.width &&
      point.y >= frame.bounds.y &&
      point.y <= frame.bounds.y + frame.bounds.height,
  );
  return hit?.id ?? null;
}

/**
 * The top-most visible layer whose frame holds `point`, or null when none does (#257 phase 3).
 * A mask dropped on the picture takes this layer: the one painted last over the point, rather
 * than the smallest winner a press picks.
 */
export function layerOnTopAtPoint(
  layers: StackLayer[],
  canvas: GroupCanvas | null,
  point: { x: number; y: number },
): string | null {
  const frames = stageFrames(layers, canvas);
  for (let i = frames.length - 1; i >= 0; i--) {
    const frame = frames[i];
    if (!frame) continue;
    if (
      point.x >= frame.bounds.x &&
      point.x <= frame.bounds.x + frame.bounds.width &&
      point.y >= frame.bounds.y &&
      point.y <= frame.bounds.y + frame.bounds.height
    ) {
      return frame.id;
    }
  }
  return null;
}

/**
 * The layer Tab and Shift+Tab move to, top of the stack first: the list reads as the stage
 * paints it. A picked layer that is gone (or nothing picked) starts at the top.
 */
export function cycleLayer(layers: StackLayer[], picked: string | null, step: 1 | -1): string | null {
  if (layers.length === 0) return null;
  const top = [...layers].reverse();
  const at = picked === null ? -1 : top.findIndex((layer) => layer.id === picked);
  if (at < 0) return (step > 0 ? top[0] : top[top.length - 1])?.id ?? null;
  return top[(at + step + top.length) % top.length]?.id ?? null;
}

/**
 * An area said as the rectangle it covers on the stage (#257): the picked frame's own bounds,
 * rounded outward to whole units (so the rectangle covers every zone it came from and never
 * less) and then held inside the 320 × 200 canvas. Null when the area is not on the desk, or lies
 * wholly off the canvas, so the chip that offers this can say so by not being there.
 */
export function areaAsRect(area: LayerArea, canvas: GroupCanvas | null): LayerArea | null {
  if (area.kind === "rect") return area;
  const bounds = areaBounds(area, canvas);
  if (!bounds) return null;
  const x0 = Math.max(0, Math.floor(bounds.x));
  const y0 = Math.max(0, Math.floor(bounds.y));
  const x1 = Math.min(CANVAS_W, Math.ceil(bounds.x + bounds.width));
  const y1 = Math.min(CANVAS_H, Math.ceil(bounds.y + bounds.height));
  if (x1 <= x0 || y1 <= y0) return null;
  return { kind: "rect", x: x0, y: y0, width: x1 - x0, height: y1 - y0 };
}

/**
 * Which of the Parts outlines carry their name (#257). A name sits at its outline's top-left
 * corner; it is left off when the outline is too small to hold three characters or one line,
 * and when it would land on a name already placed. The larger outline is placed first, so a
 * device keeps its name over the zone inside it. `k` is css pixels per canvas unit; the sizes
 * are estimates of the mono label at 14px (a character is 0.6 em, plus the chip's padding),
 * which is what a collision test needs.
 */
export const PART_LABEL_CHAR_PX = 8.4;
export const PART_LABEL_PAD_PX = 8;
export const PART_LABEL_LINE_PX = 18;
export interface PartLabelBox {
  key: string;
  label: string;
  x: number;
  y: number;
  width: number;
  height: number;
}
export function partLabelPlan(parts: PartLabelBox[], k: number): Set<string> {
  const shown = new Set<string>();
  if (!(k > 0)) return shown;
  const placed: { x0: number; y0: number; x1: number; y1: number }[] = [];
  const bySize = [...parts].sort((a, b) => b.width * b.height - a.width * a.height);
  for (const part of bySize) {
    if (!part.label) continue;
    const boxW = part.width * k;
    const boxH = part.height * k;
    if (boxW < 3 * PART_LABEL_CHAR_PX + PART_LABEL_PAD_PX || boxH < PART_LABEL_LINE_PX) continue;
    // The chip is clipped to its own outline's width, as the CSS does.
    const w = Math.min(part.label.length * PART_LABEL_CHAR_PX + PART_LABEL_PAD_PX, boxW - 6);
    const x0 = part.x * k + 3;
    const y0 = part.y * k + 1;
    const rect = { x0, y0, x1: x0 + w, y1: y0 + PART_LABEL_LINE_PX };
    const hit = placed.some((p) => rect.x0 < p.x1 && rect.x1 > p.x0 && rect.y0 < p.y1 && rect.y1 > p.y0);
    if (hit) continue;
    placed.push(rect);
    shown.add(part.key);
  }
  return shown;
}

/** The tone a layer's status is drawn in: warn for a layer that is not running. */
export function statusWords(
  state: StackLayerState | undefined,
  lastMs: number | null | undefined,
): string | null {
  if (!state || state === "ok") return null;
  const ms = lastMs === null || lastMs === undefined ? "" : ` · ${Math.round(lastMs)} ms`;
  switch (state) {
    case "held":
      return `Held: too slow${ms}`;
    case "faulted":
      return `Faulted: too slow${ms}`;
    case "missing_effect":
      return "Missing";
    case "nested_stack":
      return "Nested stack";
    case "no_area":
      return "Not on the desk";
  }
}
