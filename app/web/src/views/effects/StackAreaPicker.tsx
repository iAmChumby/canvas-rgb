"use client";

// The area picker (D95.5.6): a modal on the palette's scrim, the desk drawn at 320 × 200, the
// four ways to say where a layer paints, and the rectangle drawn by dragging. The desk zooms
// with the wheel and pans with the right button (or Alt drag) through the same view transform
// the Layout page uses (D95.2.6), so a small part can be drawn on precisely.

import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { Check, X } from "@phosphor-icons/react";
import { Button, IconButton } from "@/components/Button";
import { Mnemonic } from "@/components/Mnemonic";
import { useAccessKeys } from "@/lib/useAccessKeys";
import { useAltHeld } from "@/lib/useAltHeld";
import { NumberField } from "@/components/NumberField";
import { Segmented } from "@/components/Segmented";
import { Select } from "@/components/Select";
import type { DeviceInfo } from "@/proto/DeviceInfo";
import type { LayerArea } from "@/proto/LayerArea";
import { canvasDevices, type GroupCanvas } from "@/lib/groupCanvas";
import type { StackLayer } from "@/proto/StackLayer";
import { cancelPress } from "@/lib/pressDrag";
import { NEW_RECT } from "@/lib/dropTargets";
import {
  dragThresholdPx,
  hitTest,
  type HandleDef,
  type HitPart,
  type PartRef,
  type PointerKind,
} from "@/lib/hitTest";
import {
  areaAsRect,
  areaIsOnCanvas,
  areaReadout,
  CANVAS_H,
  CANVAS_W,
  moveBounds,
  pointerToCanvas,
  rectFromDrag,
  resizeBounds,
  type Bounds,
  type PickerView,
} from "@/views/effects/stackDraft";

type Mode = "canvas" | "device" | "zone" | "rect";

/** What Tab reaches inside the picker, in document order. */
const FOCUSABLE =
  'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

const MODES: { value: Mode; label: string }[] = [
  { value: "canvas", label: "Whole canvas" },
  { value: "device", label: "Device" },
  { value: "rect", label: "Rectangle" },
];

/**
 * A saved zone area keeps its zone. A new area is a canvas, a device or a rectangle; Zone is
 * offered only while the layer already names one, so choosing an area never silently widens a
 * zone to its whole device.
 */
const ZONE_MODE: { value: Mode; label: string } = { value: "zone", label: "Zone" };

/** The rectangle's own ref for the desk hit-test, as the stage names its picked frame. */
const RECT_REF: PartRef = { kind: "zone", index: 0 };

/** The pointer a resize handle wears, as the stage's frame does. */
const HANDLE_CURSOR: Record<HandleDef["id"], string> = {
  nw: "nwse-resize",
  n: "ns-resize",
  ne: "nesw-resize",
  e: "ew-resize",
  se: "nwse-resize",
  s: "ns-resize",
  sw: "nesw-resize",
  w: "ew-resize",
};

/** A press on the desk, by what it can still become: a draw that has not moved yet is a click.
 *  Every variant keeps what it started from, so Escape can put it back (DM14). */
type DeskDrag =
  | { kind: "draw"; from: { x: number; y: number }; started: boolean; clientX: number; clientY: number; before: Bounds | null }
  | { kind: "move"; from: { x: number; y: number }; start: Bounds }
  | { kind: "resize"; from: { x: number; y: number }; start: Bounds; handle: HandleDef }
  | { kind: "pan"; clientX: number; clientY: number; panX: number; panY: number };

function modeOf(area: LayerArea): Mode {
  if (area.kind === "rect") return "rect";
  if (area.kind === "canvas") return "canvas";
  if (area.kind === "zone") return "zone";
  return "device";
}

export function StackAreaPicker({
  layer,
  canvas,
  devices,
  onUse,
  onClose,
}: {
  layer: StackLayer;
  canvas: GroupCanvas | null;
  devices: DeviceInfo[] | null;
  onUse: (area: LayerArea) => void;
  onClose: () => void;
}) {
  const [mode, setMode] = useState<Mode>(modeOf(layer.area));
  const [view, setView] = useState<PickerView>({ zoom: 1, panX: 0, panY: 0 });
  const [rect, setRect] = useState<Bounds | null>(
    layer.area.kind === "rect" ? layer.area : null,
  );
  const initialDevice = layer.area.kind === "device" || layer.area.kind === "zone" ? layer.area.device : undefined;
  const [device, setDevice] = useState<string>(
    initialDevice ?? canvas?.deviceIds[0] ?? "",
  );
  const [zone, setZone] = useState<number>(
    layer.area.kind === "zone"
      ? layer.area.zone
      : (canvas?.lights.find((light) => light.device_id === initialDevice)?.zone_index ?? 0),
  );
  const modes = modeOf(layer.area) === "zone" ? [...MODES.slice(0, 2), ZONE_MODE, ...MODES.slice(2)] : MODES;
  const svgRef = useRef<SVGSVGElement>(null);
  const dialogRef = useRef<HTMLDivElement>(null);
  // The foot's keys under Alt (#796, AK-25): U uses this area, C cancels, underlined only while
  // Alt is held. A press typed into a rectangle number field is the field's, never these keys.
  const alt = useAltHeld();
  useAccessKeys(dialogRef);
  const drag = useRef<DeskDrag | null>(null);

  // The dialog takes focus once, when it opens, and keeps the keyboard inside it: Tab wraps from
  // the last control to the first, and comes back in when focus is outside. The effect depends on
  // nothing that changes while the picker is open, so a re-render of the builder (its status poll
  // is one a second) never takes focus back from a control inside it.
  const closeRef = useRef(onClose);
  useEffect(() => {
    closeRef.current = onClose;
  }, [onClose]);
  useLayoutEffect(() => {
    dialogRef.current?.focus();
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        // DM14: while the rectangle is being drawn, moved or resized, Escape abandons that
        // gesture and keeps the picker open, with the rectangle it had before the press.
        const state = drag.current;
        if (state?.kind === "draw") {
          setRect(state.before);
          drag.current = null;
          return;
        }
        if (state?.kind === "move" || state?.kind === "resize") {
          setRect(state.start);
          drag.current = null;
          return;
        }
        closeRef.current();
        return;
      }
      if (event.key !== "Tab") return;
      const dialog = dialogRef.current;
      if (!dialog) return;
      const items = Array.from(dialog.querySelectorAll<HTMLElement>(FOCUSABLE));
      if (items.length === 0) {
        event.preventDefault();
        dialog.focus();
        return;
      }
      const first = items[0]!;
      const last = items[items.length - 1]!;
      const active = document.activeElement;
      if (!dialog.contains(active)) {
        event.preventDefault();
        (event.shiftKey ? last : first).focus();
      } else if (event.shiftKey && (active === first || active === dialog)) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && (active === last || active === dialog)) {
        event.preventDefault();
        first.focus();
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);

  const deviceOptions = useMemo(() => canvasDevices(canvas, devices), [canvas, devices]);
  // The zones of the chosen device that are in the group; the saved zone is kept even when the
  // group no longer holds it, so the picker can say where it went rather than widen it.
  const zoneOptions = useMemo(() => {
    const found = (canvas?.lights ?? [])
      .filter((light) => light.device_id === device)
      .map((light) => ({ zone: light.zone_index, label: light.label }));
    if (layer.area.kind === "zone" && layer.area.device === device && !found.some((z) => z.zone === zone)) {
      found.push({ zone, label: `Zone ${zone + 1}` });
    }
    return found;
  }, [canvas, device, layer.area, zone]);

  useEffect(() => {
    const svg = svgRef.current;
    if (!svg) return;
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      const box = svg.getBoundingClientRect();
      const at = pointerToCanvas(event.clientX, event.clientY, box, view);
      const factor = event.deltaY < 0 ? 1.18 : 1 / 1.18;
      const zoom = Math.max(1, Math.min(8, view.zoom * factor));
      if (zoom === 1) {
        setView({ zoom: 1, panX: 0, panY: 0 });
        return;
      }
      const base = box.width / CANVAS_W;
      const leastX = -(CANVAS_W - CANVAS_W / zoom);
      const leastY = -(CANVAS_H - CANVAS_H / zoom);
      const panX = (event.clientX - box.left) / (base * zoom) - at.x;
      const panY = (event.clientY - box.top) / (base * zoom) - at.y;
      setView({
        zoom,
        panX: Math.min(0, Math.max(leastX, panX)),
        panY: Math.min(0, Math.max(leastY, panY)),
      });
    };
    svg.addEventListener("wheel", onWheel, { passive: false });
    return () => svg.removeEventListener("wheel", onWheel);
  }, [view]);

  const pan = (event: ReactPointerEvent<SVGSVGElement>): boolean => {
    if (event.button !== 1 && event.button !== 2 && !event.altKey) return false;
    drag.current = { kind: "pan", clientX: event.clientX, clientY: event.clientY, panX: view.panX, panY: view.panY };
    event.currentTarget.setPointerCapture(event.pointerId);
    return true;
  };

  /** Where a press lands on the drawn rectangle, by the Layout page's own hit-test (#742). */
  const hitRect = (event: ReactPointerEvent<SVGSVGElement>, point: { x: number; y: number }, box: DOMRect, area: Bounds) => {
    const part: HitPart = { ref: RECT_REF, ...area, rotation_deg: 0, isCase: false, locked: false };
    const pointer = (event.pointerType || "mouse") as PointerKind;
    return hitTest({
      point,
      parts: [part],
      selection: [RECT_REF],
      k: (box.width / CANVAS_W) * view.zoom,
      pointer,
      ...(pointer === "touch" ? { reachPx: 22 } : {}),
    });
  };

  /** The smallest light whose box holds the point: the device a plain click on the desk picks. */
  const lightAt = (point: { x: number; y: number }) =>
    (canvas?.lights ?? [])
      .filter(
        (light) =>
          point.x >= light.box.x &&
          point.x <= light.box.x + light.box.width &&
          point.y >= light.box.y &&
          point.y <= light.box.y + light.box.height,
      )
      .sort((a, b) => a.box.width * a.box.height - b.box.width * b.box.height)[0];

  const down = (event: ReactPointerEvent<SVGSVGElement>) => {
    // A press on the desk never starts a native drag or a text selection (#105).
    cancelPress(event);
    if (pan(event)) return;
    const box = event.currentTarget.getBoundingClientRect();
    const from = pointerToCanvas(event.clientX, event.clientY, box, view);
    // The rectangle already drawn is grabbed, not erased (#742): its inside moves it, its
    // handles resize it, and only a press outside it draws the next one.
    if (mode === "rect" && rect) {
      const hit = hitRect(event, from, box, rect);
      if (hit.kind === "handle" && hit.handle !== "rotate") {
        drag.current = { kind: "resize", from, start: rect, handle: hit.handle };
        event.currentTarget.setPointerCapture(event.pointerId);
        return;
      }
      if (hit.kind === "part") {
        drag.current = { kind: "move", from, start: rect };
        event.currentTarget.setPointerCapture(event.pointerId);
        return;
      }
    }
    // Otherwise the press may become a rectangle or stay a click on a device (#742): movement
    // past the drag threshold draws, in any mode, and switches to Rectangle as it does.
    drag.current = { kind: "draw", from, started: false, clientX: event.clientX, clientY: event.clientY, before: rect };
    event.currentTarget.setPointerCapture(event.pointerId);
  };

  const move = (event: ReactPointerEvent<SVGSVGElement>) => {
    const state = drag.current;
    const box = event.currentTarget.getBoundingClientRect();
    if (!state) {
      // No drag: the pointer wears the drawn rectangle's own cursor over it.
      if (mode === "rect" && rect) {
        const point = pointerToCanvas(event.clientX, event.clientY, box, view);
        const hit = hitRect(event, point, box, rect);
        event.currentTarget.style.cursor =
          hit.kind === "handle" && hit.handle !== "rotate" ? HANDLE_CURSOR[hit.handle.id] : hit.kind === "part" ? "move" : "";
      }
      return;
    }
    const point = pointerToCanvas(event.clientX, event.clientY, box, view);
    if (state.kind === "draw") {
      if (!state.started) {
        const travelled = Math.hypot(event.clientX - state.clientX, event.clientY - state.clientY);
        if (travelled < dragThresholdPx((event.pointerType || "mouse") as PointerKind)) return;
        state.started = true;
        setMode("rect");
      }
      setRect(rectFromDrag(state.from, point));
      return;
    }
    if (state.kind === "move") {
      setRect(moveBounds(state.start, point.x - state.from.x, point.y - state.from.y));
      return;
    }
    if (state.kind === "resize") {
      setRect(
        resizeBounds(state.start, state.handle.sx, state.handle.sy, point.x - state.from.x, point.y - state.from.y, event.shiftKey),
      );
      return;
    }
    const base = box.width / CANVAS_W;
    const k = base * view.zoom || 1;
    const leastX = -(CANVAS_W - CANVAS_W / view.zoom);
    const leastY = -(CANVAS_H - CANVAS_H / view.zoom);
    setView({
      zoom: view.zoom,
      panX: Math.min(0, Math.max(leastX, state.panX + (event.clientX - state.clientX) / k)),
      panY: Math.min(0, Math.max(leastY, state.panY + (event.clientY - state.clientY) / k)),
    });
  };

  const up = (event: ReactPointerEvent<SVGSVGElement>) => {
    const state = drag.current;
    drag.current = null;
    if (event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
    // A press that never became a drag was a click: on a device it picks that device, in any
    // mode but Zone, which keeps its zone and takes the clicked one (#742).
    if (!state || state.kind !== "draw" || state.started) return;
    const box = event.currentTarget.getBoundingClientRect();
    const light = lightAt(pointerToCanvas(event.clientX, event.clientY, box, view));
    if (!light) return;
    setDevice(light.device_id);
    setZone(light.zone_index);
    if (mode !== "zone") setMode("device");
  };

  /** The rectangle Rectangle mode starts from when none is drawn yet (#724): the area's own
   *  rectangle where it has one short of the whole canvas, else a centred desk-sized one. */
  const seedRect = (): Bounds => {
    const asRect = areaAsRect(layer.area, canvas);
    if (asRect && asRect.kind === "rect" && !(asRect.width >= CANVAS_W - 1 && asRect.height >= CANVAS_H - 1)) {
      return { x: asRect.x, y: asRect.y, width: asRect.width, height: asRect.height };
    }
    return {
      x: (CANVAS_W - NEW_RECT.width) / 2,
      y: (CANVAS_H - NEW_RECT.height) / 2,
      width: NEW_RECT.width,
      height: NEW_RECT.height,
    };
  };

  const changeMode = (next: Mode) => {
    setMode(next);
    if (next === "rect" && !rect) setRect(seedRect());
  };

  /** The desk's own keys (#724): arrows move the rectangle, Shift with an arrow resizes it. */
  const deskKey = (event: ReactKeyboardEvent<SVGSVGElement>) => {
    if (mode !== "rect" || !rect || !event.key.startsWith("Arrow")) return;
    event.preventDefault();
    if (event.shiftKey) {
      // Right and Down grow from the right and bottom edges; Left and Up shrink the same edges
      // (#916 A-129), so every Shift+Arrow has a way to make the rectangle smaller too.
      const sx = (event.key === "ArrowRight" || event.key === "ArrowLeft" ? 1 : 0) as -1 | 0 | 1;
      const sy = (event.key === "ArrowDown" || event.key === "ArrowUp" ? 1 : 0) as -1 | 0 | 1;
      const dx = event.key === "ArrowRight" ? 1 : event.key === "ArrowLeft" ? -1 : 0;
      const dy = event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
      setRect(resizeBounds(rect, sx, sy, dx, dy));
      return;
    }
    const dx = event.key === "ArrowRight" ? 1 : event.key === "ArrowLeft" ? -1 : 0;
    const dy = event.key === "ArrowDown" ? 1 : event.key === "ArrowUp" ? -1 : 0;
    setRect(moveBounds(rect, dx, dy));
  };

  const chosen: LayerArea | null = useMemo(() => {
    if (mode === "canvas") return { kind: "canvas" };
    if (mode === "device") return device ? { kind: "device", device } : null;
    if (mode === "zone") return device ? { kind: "zone", device, zone } : null;
    return rect ? { kind: "rect", ...rect } : null;
  }, [mode, device, zone, rect]);

  const readout = chosen ? areaReadout(chosen, canvas, devices) : null;
  const litDevice = mode === "device" || mode === "zone" ? device : null;
  const litZone = mode === "zone" ? zone : null;

  return (
    <div className="rd-scrim" role="presentation" onPointerDown={(event) => event.target === event.currentTarget && onClose()}>
      <div className="rd-picker" role="dialog" aria-modal="true" aria-label={`Area for ${layer.name}`} ref={dialogRef} tabIndex={-1}>
        <div className="rd-picker-head">
          <div>
            <h2>Area for {layer.name}</h2>
            <p>Drag on the canvas to draw a rectangle, or pick a device in the group.</p>
          </div>
          <IconButton label="Close the area picker" icon={<X size={16} />} onClick={onClose} />
        </div>

        <Segmented<Mode> label="Where the layer paints" value={mode} options={modes} onChange={changeMode} />

        {(mode === "device" || mode === "zone") && (
          <div className="rd-picker-choice">
            <div className="layer-field">
              <span>Device</span>
              <Select
                label="Device"
                value={device}
                options={
                  deviceOptions.length > 0
                    ? deviceOptions.map((option) => ({ value: option.id, label: option.name }))
                    : [{ value: "", label: "No device in this group" }]
                }
                onChange={(next) => {
                  setDevice(next);
                  const first = canvas?.lights.find((light) => light.device_id === next);
                  setZone(first?.zone_index ?? 0);
                }}
              />
            </div>
            {mode === "zone" && (
              <div className="layer-field">
                <span>Zone</span>
                <Select
                  label="Zone"
                  value={String(zone)}
                  options={
                    zoneOptions.length > 0
                      ? zoneOptions.map((option) => ({ value: String(option.zone), label: option.label }))
                      : [{ value: String(zone), label: `Zone ${zone + 1}` }]
                  }
                  onChange={(next) => setZone(Number(next))}
                />
              </div>
            )}
          </div>
        )}

        <svg
          ref={svgRef}
          className="rd-desk"
          viewBox={`0 0 ${CANVAS_W} ${CANVAS_H}`}
          role="img"
          aria-label="The desk"
          tabIndex={0}
          onKeyDown={deskKey}
          onPointerDown={down}
          onPointerMove={move}
          onPointerUp={up}
          onPointerCancel={up}
          // A right-button drag pans the picker, so its release must open no menu. The browser
          // guard covers the app window; this covers the browser demo, where no guard installs.
          onContextMenu={(event) => event.preventDefault()}
        >
          <g transform={`scale(${view.zoom}) translate(${view.panX} ${view.panY})`}>
            <line className="desk-line" x1={0} y1={190} x2={CANVAS_W} y2={190} />
            {(canvas?.lights ?? []).map((light) => {
              const lit =
                litDevice !== null &&
                light.device_id === litDevice &&
                (litZone === null || light.zone_index === litZone);
              const cx = light.box.x + light.box.width / 2;
              const cy = light.box.y + light.box.height / 2;
              const radius = Math.max(1, Math.min(light.box.width, light.box.height) / 2 - 1.5);
              return (
                <g key={light.id}>
                  <rect
                    className="part"
                    data-lit={lit ? "true" : "false"}
                    x={light.box.x}
                    y={light.box.y}
                    width={light.box.width}
                    height={light.box.height}
                    rx={2}
                  />
                  {light.arrangement === "ring" && (
                    <>
                      <circle className="part-line" cx={cx} cy={cy} r={radius * 0.82} />
                      <circle className="part-line" cx={cx} cy={cy} r={radius * 0.2} />
                    </>
                  )}
                  {light.arrangement === "strip" && (
                    <line className="part-line" x1={light.box.x + light.box.width * 0.15} y1={cy} x2={light.box.x + light.box.width * 0.85} y2={cy} />
                  )}
                  {light.leds.map((led, i) => (
                    <circle key={i} className="led-dot" cx={led.x} cy={led.y} r={0.9} />
                  ))}
                </g>
              );
            })}
            {mode === "rect" && rect && (
              <g>
                <rect className="marquee-tint" x={rect.x} y={rect.y} width={rect.width} height={rect.height} />
                <rect className="marquee" x={rect.x} y={rect.y} width={rect.width} height={rect.height} />
                {([
                  [rect.x, rect.y],
                  [rect.x + rect.width, rect.y],
                  [rect.x, rect.y + rect.height],
                  [rect.x + rect.width, rect.y + rect.height],
                ] as const).map(([x, y], i) => (
                  <rect key={i} className="marquee-handle" x={x - 2} y={y - 2} width={4} height={4} />
                ))}
                <g transform={`translate(${rect.x} ${Math.max(0, rect.y - 12)})`}>
                  <rect
                    className="size-tag"
                    width={Math.max(30, `${Math.round(rect.width)} × ${Math.round(rect.height)}`.length * 4.8 + 6)}
                    height={10}
                    rx={2}
                  />
                  <text className="size-text" x={4} y={7.4}>
                    {Math.round(rect.width)} × {Math.round(rect.height)}
                  </text>
                </g>
              </g>
            )}
          </g>
        </svg>

        {mode === "rect" && rect && (
          <>
            {/* The rectangle without drawing (#724): the same four numbers the drag sets. */}
            <div className="layer-fields">
              <div className="layer-field">
                <span>X</span>
                <NumberField
                  label="Rectangle X"
                  min={0}
                  max={CANVAS_W - 1}
                  value={Math.round(rect.x)}
                  onCommit={(x) => setRect({ ...rect, x: Math.min(x, CANVAS_W - rect.width) })}
                />
              </div>
              <div className="layer-field">
                <span>Y</span>
                <NumberField
                  label="Rectangle Y"
                  min={0}
                  max={CANVAS_H - 1}
                  value={Math.round(rect.y)}
                  onCommit={(y) => setRect({ ...rect, y: Math.min(y, CANVAS_H - rect.height) })}
                />
              </div>
              <div className="layer-field">
                <span>Width</span>
                <NumberField
                  label="Rectangle width"
                  min={1}
                  max={CANVAS_W - rect.x}
                  value={Math.round(rect.width)}
                  onCommit={(width) => setRect({ ...rect, width })}
                />
              </div>
              <div className="layer-field">
                <span>Height</span>
                <NumberField
                  label="Rectangle height"
                  min={1}
                  max={CANVAS_H - rect.y}
                  value={Math.round(rect.height)}
                  onCommit={(height) => setRect({ ...rect, height })}
                />
              </div>
            </div>
            <p className="mute">Arrow keys move the rectangle; Shift with an arrow key resizes it.</p>
          </>
        )}

        <div className="rd-picker-readout" aria-live="polite">
          {readout ? (
            <>
              <span>{readout.title}</span>
              {readout.detail && <span className="mute">{readout.detail}</span>}
            </>
          ) : (
            <span className="mute">
              {mode === "rect" ? "Drag on the canvas to draw a rectangle." : "Pick a device in the group."}
            </span>
          )}
        </div>

        <div className="rd-picker-foot">
          <Button
            variant="primary"
            icon={<Check size={15} />}
            disabled={!chosen || !areaIsOnCanvas(chosen, canvas)}
            data-access-key="u"
            aria-keyshortcuts="Alt+U"
            onClick={() => chosen && onUse(chosen)}
          >
            {alt ? <Mnemonic text="Use this area" letter="u" /> : "Use this area"}
          </Button>
          <Button variant="ghost" data-access-key="c" aria-keyshortcuts="Alt+C" onClick={onClose}>
            {alt ? <Mnemonic text="Cancel" letter="c" /> : "Cancel"}
          </Button>
        </div>
      </div>
    </div>
  );
}
