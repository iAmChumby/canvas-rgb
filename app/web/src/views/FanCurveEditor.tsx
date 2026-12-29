"use client";

import { useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import type { CurvePoint } from "@/proto/CurvePoint";
import type { HotLimitStatus } from "@/proto/HotLimitStatus";
import { HOT_TEMP_C, hotFloor } from "@/lib/fan-rules";
import { clamp } from "@/lib/format";
import { dragThresholdPx } from "@/lib/hitTest";
import { cancelPress } from "@/lib/pressDrag";

type NativeKeyboardEvent = globalThis.KeyboardEvent;

const TEMP_MIN = 20;
const TEMP_MAX = 100;
const MARGIN = { left: 48, right: 14, top: 14, bottom: 46 };
/** The curve's height as a share of its width. The default fills the column; a short window flattens it. */
const DEFAULT_ASPECT = 0.62;

/**
 * A 2 to 8 point curve on a temperature × percent grid. The shaded band at the bottom is the
 * floor. From the source's hot limit (issue #130: the user's "don't exceed" line, drawn here
 * and draggable) a manual header is raised to its hot floor and, since issue #255, speeds up
 * further until the source is back under the line: that band is the speed-up zone. Past the
 * fixed safety ceiling a hatched band says every manual header runs at full speed. Points drag,
 * or take the arrow keys. The coordinates are read from the points list beside it.
 */
export function FanCurveEditor({
  header,
  points,
  floor,
  currentTemp,
  currentDuty,
  hot,
  onChange,
  onCommit,
  onHotCommit,
  aspect = DEFAULT_ASPECT,
  disabled = false,
}: {
  header: string;
  points: CurvePoint[];
  floor: number;
  currentTemp: number | null;
  currentDuty: number | null;
  /** The hot line in force for this curve's source kind, or null when it is not known. */
  hot?: HotLimitStatus | null;
  onChange: (points: CurvePoint[]) => void;
  onCommit: (points: CurvePoint[]) => void;
  /** The hot line moved: drag end, arrow key, or the typed control beside the chart.
   * Resolves true when the service accepted it, false when the PUT failed (422). */
  onHotCommit?: (value: number) => Promise<boolean>;
  /** Height as a share of width; a short window passes a flatter ratio. Defaults to 0.62. */
  aspect?: number;
  /** A read-only board: the chart shows the saved curve and takes no edits. */
  disabled?: boolean;
}) {
  const wrapRef = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(360);
  const drag = useRef<number | null>(null);
  /** The hot line while it is being dragged; null means the line in force from the status. */
  const [hotDrag, setHotDrag] = useState<number | null>(null);
  const hotDragRef = useRef(false);
  const hotPress = useRef<{ x: number; y: number; moved: boolean; touch: boolean; id: number } | null>(null);
  /** Where the press landed, and whether it has travelled far enough to be a drag. */
  const press = useRef<{ x: number; y: number; moved: boolean; touch: boolean; start: CurvePoint[]; id: number } | null>(null);
  /** Removes the Escape listener installed for a live point drag (#724); null when no drag owns the key. */
  const escCleanup = useRef<(() => void) | null>(null);
  const hotEscCleanup = useRef<(() => void) | null>(null);
  /** The sorted index of the point nearest the pointer, so its larger pad is drawn last (#725). */
  const [nearPoint, setNearPoint] = useState<number | null>(null);

  useEffect(
    () => () => {
      escCleanup.current?.();
      hotEscCleanup.current?.();
    },
    [],
  );

  useEffect(() => {
    const el = wrapRef.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setWidth(Math.max(260, el.clientWidth)));
    ro.observe(el);
    setWidth(Math.max(260, el.clientWidth));
    return () => ro.disconnect();
  }, []);

  // A usable minimum height (#933 A-055): a narrow column or a short window must not squash the
  // plot to a strip where points cannot be told apart; the page pane scrolls instead.
  const height = Math.max(Math.round(width * aspect), 240);
  const plotW = width - MARGIN.left - MARGIN.right;
  const plotH = height - MARGIN.top - MARGIN.bottom;

  const xOf = (t: number) => MARGIN.left + ((t - TEMP_MIN) / (TEMP_MAX - TEMP_MIN)) * plotW;
  const yOf = (p: number) => MARGIN.top + (1 - p / 100) * plotH;
  const tempOfX = (x: number) => TEMP_MIN + ((x - MARGIN.left) / plotW) * (TEMP_MAX - TEMP_MIN);
  const pctOfY = (y: number) => (1 - (y - MARGIN.top) / plotH) * 100;

  const toData = (e: PointerEvent<Element>) => {
    const box = wrapRef.current?.getBoundingClientRect();
    if (!box) return null;
    const x = e.clientX - box.left;
    const y = e.clientY - box.top;
    return { t: clamp(tempOfX(x), TEMP_MIN, TEMP_MAX), p: clamp(pctOfY(y), floor, 100) };
  };

  // Points, sorted by temperature, drawn as a flat-then-linear line, as the daemon evaluates it.
  const sorted = [...points].sort((a, b) => a.temp_c - b.temp_c);
  const line = sorted.map((p) => `${xOf(p.temp_c).toFixed(1)},${yOf(p.percent).toFixed(1)}`).join(" ");

  // During a drag the array keeps its order, so the dragged index stays valid. The bounds keep
  // every point between its neighbours; the sort happens on commit only.
  const update = (i: number, next: Partial<CurvePoint>, commit: boolean) => {
    const copy = points.map((p, j) => (j === i ? { ...p, ...next } : p));
    if (commit) onCommit([...copy].sort((a, b) => a.temp_c - b.temp_c));
    else onChange(copy);
  };

  const boundsFor = (i: number): { lo: number; hi: number } => {
    const me = points[i];
    let lo = TEMP_MIN;
    let hi = TEMP_MAX;
    points.forEach((p, j) => {
      if (j === i || !me) return;
      if (p.temp_c < me.temp_c) lo = Math.max(lo, p.temp_c + 1);
      else if (p.temp_c > me.temp_c) hi = Math.min(hi, p.temp_c - 1);
    });
    // A point on the same temperature is neither neighbour, so a duplicate can be typed, keyed
    // or dragged away; still, no edit moves a point past a strict neighbour. When the strict
    // neighbours already squeeze lo past hi, collapse to the point's own temperature so it
    // stays put (A-149, as written, even outside the scale).
    if (lo > hi && me) return { lo: me.temp_c, hi: me.temp_c };
    return { lo, hi };
  };

  /** The sorted index of the point nearest a client position, in chart pixels (#725). */
  const nearestPoint = (clientX: number, clientY: number): number | null => {
    const box = wrapRef.current?.getBoundingClientRect();
    if (!box) return null;
    const x = clientX - box.left;
    const y = clientY - box.top;
    let best: number | null = null;
    let bestD = Infinity;
    sorted.forEach((p, si) => {
      const d = Math.hypot(x - xOf(p.temp_c), y - yOf(p.percent));
      if (d < bestD) {
        bestD = d;
        best = si;
      }
    });
    return best;
  };

  const onDown = (i: number, e: PointerEvent<SVGCircleElement>) => {
    if (disabled) return;
    // A press never starts a native drag or a text selection (#105); a second finger never
    // takes a point that is already held.
    cancelPress(e);
    if (drag.current !== null) return;
    // Overlapping pads resolve in favour of the point nearest the pointer (#725): at the
    // press itself the nearest point wins, whichever pad happened to be on top.
    const nearSi = nearestPoint(e.clientX, e.clientY);
    const nearIdx = nearSi !== null ? points.indexOf(sorted[nearSi] as CurvePoint) : -1;
    drag.current = nearIdx >= 0 ? nearIdx : i;
    press.current = { x: e.clientX, y: e.clientY, moved: false, touch: e.pointerType === "touch", start: points.map((p) => ({ ...p })), id: e.pointerId };
    e.currentTarget.setPointerCapture(e.pointerId);
    // Escape abandons the drag mid-flight (#724): the curve goes back to how it was at the
    // press, the drag is dead, and the release that follows commits nothing.
    const start = press.current.start;
    // Window blur abandons the drag the same way Escape does: focus has left, the drag is no
    // longer happening, and a later Escape must not act on it.
    const abandon = () => {
      escCleanup.current?.();
      escCleanup.current = null;
      drag.current = null;
      press.current = null;
      onChange(start);
    };
    const onEsc = (ev: NativeKeyboardEvent) => {
      if (ev.key !== "Escape" || drag.current === null) return;
      ev.preventDefault();
      ev.stopPropagation();
      abandon();
    };
    const onBlur = () => {
      if (drag.current !== null) abandon();
    };
    document.addEventListener("keydown", onEsc, true);
    window.addEventListener("blur", onBlur);
    escCleanup.current = () => {
      document.removeEventListener("keydown", onEsc, true);
      window.removeEventListener("blur", onBlur);
    };
  };

  const onMove = (e: PointerEvent<SVGCircleElement>) => {
    const i = drag.current;
    if (i === null) {
      // No drag live: remember which point the pointer is nearest, so its pad draws last (#725).
      const si = nearestPoint(e.clientX, e.clientY);
      if (si !== null) setNearPoint((cur) => (cur === si ? cur : si));
      return;
    }
    if (press.current && e.pointerId !== press.current.id) return;
    // A press that has not travelled a few pixels is a click: it does not nudge the point.
    const pr = press.current;
    if (pr && !pr.moved) {
      if (Math.hypot(e.clientX - pr.x, e.clientY - pr.y) < dragThresholdPx(pr.touch ? "touch" : "mouse")) return;
      pr.moved = true;
    }
    const d = toData(e);
    if (!d) return;
    const { lo, hi } = boundsFor(i);
    update(i, { temp_c: clamp(Math.round(d.t), lo, Math.max(lo, hi)), percent: Math.round(d.p) }, false);
  };

  const onUp = (e: PointerEvent<SVGCircleElement>) => {
    const i = drag.current;
    if (i === null) return;
    if (press.current && e.pointerId !== press.current.id) return;
    escCleanup.current?.();
    escCleanup.current = null;
    drag.current = null;
    const moved = press.current?.moved ?? true;
    press.current = null;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
    // A click that never became a drag leaves the curve as it was: nothing to commit.
    if (!moved) return;
    const d = toData(e);
    if (!d) return;
    const { lo, hi } = boundsFor(i);
    update(i, { temp_c: clamp(Math.round(d.t), lo, Math.max(lo, hi)), percent: Math.round(d.p) }, true);
  };

  /** The browser took the pointer (a cancel): the drag is over and the curve goes back to how it was. */
  const onCancel = (e: PointerEvent<SVGCircleElement>) => {
    const pr = press.current;
    if (drag.current === null) return;
    if (press.current && e.pointerId !== press.current.id) return;

    escCleanup.current?.();
    escCleanup.current = null;
    drag.current = null;
    press.current = null;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
    if (pr?.moved) onChange(pr.start);
  };

  const onKey = (i: number, e: KeyboardEvent<SVGCircleElement>) => {
    if (disabled) return;
    const p = points[i];
    if (!p) return;
    const big = e.shiftKey ? 5 : 1;
    let next: Partial<CurvePoint> | null = null;
    if (e.key === "ArrowUp") next = { percent: clamp(p.percent + big, floor, 100) };
    if (e.key === "ArrowDown") next = { percent: clamp(p.percent - big, floor, 100) };
    if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
      // The arrow keys stop next to the neighbouring point, as a drag does (A-149).
      const { lo, hi } = boundsFor(i);
      next = { temp_c: clamp(p.temp_c + (e.key === "ArrowRight" ? big : -big), lo, hi) };
    }
    if (!next) return;
    e.preventDefault();
    update(i, next, true);
  };

  // Issue #130: the "don't exceed" line. It moves by dragging or by the arrow keys,
  // clamped to what the user may set (40 °C up to the ceiling minus the gap). With no
  // hot line in force the handle is disabled instead of allowing up to 100 °C.
  const HOT_MIN = 40;
  const hotDisabled = !hot;
  const hotMax = hot ? hot.max_settable_c : HOT_MIN;
  const hotValue = hotDrag ?? hot?.limit_c ?? HOT_TEMP_C;
  const commitHot = async (v: number) => {
    const c = clamp(Math.round(v), HOT_MIN, hotMax);
    setHotDrag(c);
    // Whatever the PUT answers, the drag ends here so the line follows the status from now
    // on (a failed PUT snaps back to the status in force).
    await onHotCommit?.(c);
    setHotDrag((v) => (v === c ? null : v));
  };

  const onHotDown = (e: PointerEvent<SVGRectElement>) => {
    if (disabled) return;
    if (hotDisabled) return;
    cancelPress(e);
    if (hotDragRef.current) return;
    hotDragRef.current = true;
    hotPress.current = { x: e.clientX, y: e.clientY, moved: false, touch: e.pointerType === "touch", id: e.pointerId };
    e.currentTarget.setPointerCapture(e.pointerId);
    // Escape abandons the hot-line drag the same way it abandons a point drag (#724):
    // the line goes back to the value in force and the release commits nothing.
    const abandon = () => {
      hotEscCleanup.current?.();
      hotEscCleanup.current = null;
      hotDragRef.current = false;
      hotPress.current = null;
      setHotDrag(null);
    };
    const onEsc = (ev: NativeKeyboardEvent) => {
      if (ev.key !== "Escape" || !hotDragRef.current) return;
      ev.preventDefault();
      ev.stopPropagation();
      abandon();
    };
    const onBlur = () => {
      if (hotDragRef.current) abandon();
    };
    document.addEventListener("keydown", onEsc, true);
    window.addEventListener("blur", onBlur);
    hotEscCleanup.current = () => {
      document.removeEventListener("keydown", onEsc, true);
      window.removeEventListener("blur", onBlur);
    };
  };

  const onHotMove = (e: PointerEvent<SVGRectElement>) => {
    if (!hotDragRef.current) return;
    if (hotPress.current && e.pointerId !== hotPress.current.id) return;
    const pr = hotPress.current;
    if (pr && !pr.moved) {
      if (Math.hypot(e.clientX - pr.x, e.clientY - pr.y) < dragThresholdPx(pr.touch ? "touch" : "mouse")) return;
      pr.moved = true;
    }
    const d = toData(e);
    if (!d) return;
    setHotDrag(clamp(Math.round(d.t), HOT_MIN, hotMax));
  };

  const onHotUp = (e: PointerEvent<SVGRectElement>) => {
    if (!hotDragRef.current) return;
    if (hotPress.current && e.pointerId !== hotPress.current.id) return;
    hotEscCleanup.current?.();
    hotEscCleanup.current = null;
    hotDragRef.current = false;
    const moved = hotPress.current?.moved ?? true;
    hotPress.current = null;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
    if (!moved) {
      setHotDrag(null);
      return;
    }
    const d = toData(e);
    if (!d) {
      setHotDrag(null);
      return;
    }
    commitHot(d.t);
  };

  const onHotCancel = (e: PointerEvent<SVGRectElement>) => {
    if (!hotDragRef.current) return;
    if (hotPress.current && e.pointerId !== hotPress.current.id) return;
    hotEscCleanup.current?.();
    hotEscCleanup.current = null;
    hotDragRef.current = false;
    hotPress.current = null;
    if (e.currentTarget.hasPointerCapture(e.pointerId)) e.currentTarget.releasePointerCapture(e.pointerId);
    setHotDrag(null);
  };

  const onHotKey = (e: KeyboardEvent<SVGRectElement>) => {
    if (disabled) return;
    if (hotDisabled) return;
    const big = e.shiftKey ? 5 : 1;
    let next: number | null = null;
    if (e.key === "ArrowRight" || e.key === "ArrowUp") next = hotValue + big;
    if (e.key === "ArrowLeft" || e.key === "ArrowDown") next = hotValue - big;
    if (next === null) return;
    e.preventDefault();
    commitHot(next);
  };

  const hotLeft = xOf(hotValue);
  // Issue #255 review: the flat hot floor (50 % CPU_FAN, 35 % others) still applies inside the
  // speed-up zone, so it is drawn as a dashed level from the line to the ceiling.
  const hotFloorY = yOf(hotFloor(header, floor));
  const hotLabel = `Don't exceed ${hotValue} °C${hot ? (hot.user_set ? " · set by you" : " · default") : ""}`;
  // The chart shows the figure only; the full words are on the handle (aria-valuetext) and in
  // the controls above the chart. The label sits at the top beside its line, on whichever side
  // the curve itself leaves clear (#933 A-045): a rising curve ends near the top, so neither
  // side is assumed clear. A spot is clear when no drawn point (the point with its halo) and
  // no part of the line runs through the figure's box; the spots tried are left of the line,
  // right of it, then a row lower, and the last resort is against the plot's right edge.
  const hotShort = `${hotValue} °C`;
  const plotRight = MARGIN.left + plotW;
  const CHAR_W = 8.5; // 14 px var(--fm), a monospace face: about 0.6 em a character
  const hotLabelW = hotShort.length * CHAR_W;
  const labelBox = (x: number, anchor: "start" | "end", y: number) => ({
    x0: anchor === "end" ? x - hotLabelW : x,
    x1: anchor === "end" ? x : x + hotLabelW,
    y0: y - 13,
    y1: y + 3,
  });
  /** Whether the segment (ax, ay)-(bx, by) meets the box (Liang-Barsky clipping). */
  const segmentHitsBox = (ax: number, ay: number, bx: number, by: number, b: ReturnType<typeof labelBox>) => {
    let t0 = 0;
    let t1 = 1;
    const clip = (p: number, q: number) => {
      if (p === 0) return q >= 0;
      const r = q / p;
      if (p < 0) { if (r > t1) return false; if (r > t0) t0 = r; }
      else { if (r < t0) return false; if (r < t1) t1 = r; }
      return true;
    };
    const dx = bx - ax;
    const dy = by - ay;
    return (
      clip(-dx, ax - (b.x0 - 2)) && clip(dx, b.x1 + 2 - ax) &&
      clip(-dy, ay - (b.y0 - 2)) && clip(dy, b.y1 + 2 - ay) && t0 <= t1
    );
  };
  const labelHitsCurve = (b: ReturnType<typeof labelBox>) => {
    if (sorted.some((p) => {
      const cx = xOf(p.temp_c);
      const cy = yOf(p.percent);
      return cx >= b.x0 - 9 && cx <= b.x1 + 9 && cy >= b.y0 - 9 && cy <= b.y1 + 9;
    })) return true;
    for (let i = 1; i < sorted.length; i++) {
      const a = sorted[i - 1] as CurvePoint;
      const c = sorted[i] as CurvePoint;
      if (segmentHitsBox(xOf(a.temp_c), yOf(a.percent), xOf(c.temp_c), yOf(c.percent), b)) return true;
    }
    return false;
  };
  const hotTop = MARGIN.top + 16;
  const labelSpots: { x: number; anchor: "start" | "end"; y: number }[] = [
    ...(hotLeft - 6 - hotLabelW >= MARGIN.left ? [{ x: hotLeft - 6, anchor: "end" as const, y: hotTop }] : []),
    ...(hotLeft + 6 + hotLabelW <= plotRight ? [{ x: hotLeft + 6, anchor: "start" as const, y: hotTop }] : []),
    ...(hotLeft - 6 - hotLabelW >= MARGIN.left ? [{ x: hotLeft - 6, anchor: "end" as const, y: hotTop + 20 }] : []),
    ...(hotLeft + 6 + hotLabelW <= plotRight ? [{ x: hotLeft + 6, anchor: "start" as const, y: hotTop + 20 }] : []),
    { x: plotRight, anchor: "end" as const, y: hotTop },
  ];
  const hotPlace = labelSpots.find((s) => !labelHitsCurve(labelBox(s.x, s.anchor, s.y))) ?? labelSpots[labelSpots.length - 1]!;
  const ceilX = hot ? xOf(clamp(hot.ceiling_c, TEMP_MIN, TEMP_MAX)) : 0;
  // The ceiling's words read up its line, inside the hatch, so they fit at every chart width.
  const ceilLabelX = ceilX + 16 <= plotRight ? ceilX + 16 : ceilX - 6;
  const floorTop = yOf(floor);
  const grid = [20, 40, 60, 80, 100];
  const pctGrid = [0, 20, 40, 60, 80, 100];
  // The pads' draw order (#725): farthest first, the point nearest the pointer last, so an
  // overlap between two 28 px pads resolves for the point the pointer is actually over.
  const padOrder = sorted
    .map((_, si) => si)
    .sort((a, b) => {
      if (nearPoint === null) return a - b;
      const np = sorted[nearPoint];
      const near = sorted[a];
      const other = sorted[b];
      if (!np || !near || !other) return a - b;
      const d = (p: CurvePoint) => Math.hypot(xOf(p.temp_c) - xOf(np.temp_c), yOf(p.percent) - yOf(np.percent));
      return d(near) - d(other);
    });

  return (
    <div ref={wrapRef} className="curve" style={{ height }} data-disabled={disabled ? "true" : undefined} inert={disabled || undefined}>
      <svg width={width} height={height} viewBox={`0 0 ${width} ${height}`} role="group" aria-label="Fan curve">
        <defs>
          <pattern id="ceiling-hatch" width="8" height="8" patternUnits="userSpaceOnUse" patternTransform="rotate(45)">
            <line x1="0" y1="0" x2="0" y2="8" stroke="var(--down)" strokeWidth="1.5" opacity="0.45" />
          </pattern>
          <pattern id="speedup-hatch" width="8" height="8" patternUnits="userSpaceOnUse" patternTransform="rotate(45)">
            <line x1="0" y1="0" x2="0" y2="8" stroke="var(--warn)" strokeWidth="1.5" opacity="0.5" />
          </pattern>
        </defs>
        {pctGrid.map((p) => (
          <g key={`p${p}`}>
            <line x1={MARGIN.left} x2={width - MARGIN.right} y1={yOf(p)} y2={yOf(p)} stroke="var(--line)" />
            <text x={MARGIN.left - 8} y={yOf(p) + 5} textAnchor="end" fill="var(--mute)" style={{ fontSize: "var(--t14)" }} fontFamily="var(--fm)">
              {p}%
            </text>
          </g>
        ))}
        {grid.map((t) => (
          <g key={`t${t}`}>
            <line x1={xOf(t)} x2={xOf(t)} y1={MARGIN.top} y2={MARGIN.top + plotH} stroke="var(--line)" />
            <text x={xOf(t)} y={MARGIN.top + plotH + 20} textAnchor="middle" fill="var(--mute)" style={{ fontSize: "var(--t14)" }} fontFamily="var(--fm)">
              {t}
            </text>
          </g>
        ))}
        <text x={MARGIN.left + plotW} y={height - 6} textAnchor="end" fill="var(--mute)" style={{ fontSize: "var(--t14)" }}>
          temperature °C
        </text>

        {/* Floor: shaded from 0% up to the floor, across the whole plot. */}
        <rect
          x={MARGIN.left}
          y={floorTop}
          width={plotW}
          height={MARGIN.top + plotH - floorTop}
          fill="color-mix(in srgb, var(--down) 18%, transparent)"
        />
        {/* Safety ceiling (issue #130): fixed, never draggable. From the ceiling to the
            right edge every manual header on this source runs at full speed. */}
        {hot && (
          <>
            <rect
              x={xOf(clamp(hot.ceiling_c, TEMP_MIN, TEMP_MAX))}
              y={MARGIN.top}
              width={MARGIN.left + plotW - xOf(clamp(hot.ceiling_c, TEMP_MIN, TEMP_MAX))}
              height={plotH}
              fill="url(#ceiling-hatch)"
            />
            <line
              x1={xOf(clamp(hot.ceiling_c, TEMP_MIN, TEMP_MAX))}
              x2={xOf(clamp(hot.ceiling_c, TEMP_MIN, TEMP_MAX))}
              y1={MARGIN.top}
              y2={MARGIN.top + plotH}
              stroke="var(--down)"
              strokeDasharray="2 3"
            />
            <text
              x={ceilLabelX}
              y={MARGIN.top + plotH - 8}
              transform={`rotate(-90 ${ceilLabelX} ${MARGIN.top + plotH - 8})`}
              textAnchor="start"
              fill="var(--down)"
              stroke="var(--panel)"
              strokeWidth={4}
              paintOrder="stroke"
              style={{ fontSize: "var(--t14)" }}
              fontFamily="var(--fm)"
            >
              Full speed
            </text>
          </>
        )}
        {/* Issue #255 review: from the hot line to the ceiling is the speed-up zone. The flat
            floor (G4) still applies inside it, and the closed loop raises the header further
            until the source is back under the line. */}
        {hot && ceilX > hotLeft && (
          <g>
            <title>{`${header} speeds up above the don't exceed line`}</title>
            <rect x={hotLeft} y={MARGIN.top} width={ceilX - hotLeft} height={plotH} fill="url(#speedup-hatch)" />
            <line x1={hotLeft} x2={ceilX} y1={hotFloorY} y2={hotFloorY} stroke="var(--warn)" strokeDasharray="2 4" />
            <text
              x={hotLeft + 14}
              y={MARGIN.top + plotH - 8}
              transform={`rotate(-90 ${hotLeft + 14} ${MARGIN.top + plotH - 8})`}
              textAnchor="start"
              fill="var(--warn)"
              stroke="var(--panel)"
              strokeWidth={4}
              paintOrder="stroke"
              style={{ fontSize: "var(--t14)" }}
              fontFamily="var(--fm)"
            >
              speeds up
            </text>
          </g>
        )}
        <line x1={hotLeft} x2={hotLeft} y1={MARGIN.top} y2={MARGIN.top + plotH} stroke="var(--warn)" strokeDasharray="4 4" />
        {/* The hot line's handle: drag it, or use the arrow keys. */}
        <rect
          x={hotLeft - 14}
          y={MARGIN.top}
          width={28}
          height={plotH}
          fill="transparent"
          className="curve-hot-handle"
          tabIndex={hotDisabled ? -1 : 0}
          role="slider"
          aria-label="Don't exceed temperature line"
          aria-disabled={hotDisabled || undefined}
          aria-valuemin={HOT_MIN}
          aria-valuemax={hotMax}
          aria-valuenow={hotValue}
          aria-valuetext={`${hotLabel}`}
          onPointerDown={onHotDown}
          onPointerMove={onHotMove}
          onPointerUp={onHotUp}
          onPointerCancel={onHotCancel}
          onLostPointerCapture={onHotCancel}
          onKeyDown={onHotKey}
        />

        {currentTemp !== null && (
          <line
            x1={xOf(clamp(currentTemp, TEMP_MIN, TEMP_MAX))}
            x2={xOf(clamp(currentTemp, TEMP_MIN, TEMP_MAX))}
            y1={MARGIN.top}
            y2={MARGIN.top + plotH}
            stroke="var(--ink)"
            strokeDasharray="2 3"
          />
        )}

        {/* Where the curve sits right now: the temperature on the left, the duty on the curve. */}
        {currentTemp !== null && currentDuty !== null && (
          <g className="curve-now">
            <circle
              cx={xOf(clamp(currentTemp, TEMP_MIN, TEMP_MAX))}
              cy={yOf(clamp(currentDuty, 0, 100))}
              r={6}
              fill="var(--live)"
              stroke="var(--panel)"
              strokeWidth={2}
            />
            <circle
              cx={xOf(clamp(currentTemp, TEMP_MIN, TEMP_MAX))}
              cy={yOf(clamp(currentDuty, 0, 100))}
              r={10}
              fill="none"
              stroke="var(--live)"
              strokeWidth={1.5}
              opacity={0.5}
            />
          </g>
        )}

        <polyline points={line} fill="none" stroke="var(--a2)" strokeWidth={2.5} strokeLinejoin="round" />
        {/* The grab pads (#725): invisible 28 px circles carrying the drag, under the drawn
            points (which never take the pointer). The nearest point's pad is drawn last. */}
        {padOrder.map((si) => {
          const p = sorted[si] as CurvePoint;
          const idx = points.indexOf(p);
          return (
            <circle
              key={`pad-${idx}`}
              cx={xOf(p.temp_c)}
              cy={yOf(p.percent)}
              r={14}
              fill="transparent"
              className="curve-point-pad"
              aria-hidden="true"
              onPointerDown={(e) => onDown(idx, e)}
              onPointerMove={onMove}
              onPointerUp={onUp}
              onPointerCancel={onCancel}
              onLostPointerCapture={onCancel}
            />
          );
        })}
        {sorted.map((p, i) => {
          const idx = points.indexOf(p);
          return (
            <circle
              // The key is the point's place in the array, not its numbers: a point that moves must
              // keep its node, or every step of a drag would destroy and rebuild the circle.
              key={idx}
              cx={xOf(p.temp_c)}
              cy={yOf(p.percent)}
              r={7}
              fill="var(--a2)"
              stroke="var(--panel)"
              strokeWidth={2}
              tabIndex={0}
              role="slider"
              aria-label={`Point ${i + 1}: ${p.temp_c} °C`}
              aria-valuetext={`${p.temp_c} °C, ${p.percent}%`}
              className="curve-point"
              pointerEvents="none"
              onPointerDown={(e) => onDown(idx, e)}
              onPointerMove={onMove}
              onPointerUp={onUp}
              onPointerCancel={onCancel}
              onLostPointerCapture={onCancel}
              onKeyDown={(e) => onKey(idx, e)}
            />
          );
        })}
        {/* Drawn last, over the curve, with a halo; it never takes the pointer. */}
        <text
          x={hotPlace.x}
          y={hotPlace.y}
          textAnchor={hotPlace.anchor}
          fill="var(--warn)"
          stroke="var(--panel)"
          strokeWidth={4}
          paintOrder="stroke"
          style={{ fontSize: "var(--t14)" }}
          fontFamily="var(--fm)"
          pointerEvents="none"
        >
          {hotShort}
        </text>
      </svg>
    </div>
  );
}
