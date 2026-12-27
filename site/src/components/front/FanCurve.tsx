"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import {
  CURVE_HEIGHT,
  CURVE_PAD_LEFT,
  DEFAULT_CURVE,
  FAN_SPEED_MAX,
  FAN_SPEED_MIN,
  TEMP_MAX,
  TEMP_MIN,
  curvePath,
  dutyOfY,
  movePoint,
  sampleSpeed,
  tempOfX,
  xOfTemp,
  yOfDuty,
  type CurvePoint,
} from "../../lib/front/fan-curve";

const GRID_DUTIES = [20, 40, 60, 80, 100];
const GRID_TEMPS = [40, 60, 80];
const DEFAULT_WIDTH = 560;

export function FanCurve() {
  const svgRef = useRef<SVGSVGElement>(null);
  const knobRefs = useRef<Array<SVGGElement | null>>([]);
  const [size, setSize] = useState({ width: DEFAULT_WIDTH, height: CURVE_HEIGHT });
  const [pts, setPts] = useState<CurvePoint[]>(() => DEFAULT_CURVE.map((p) => [p[0], p[1]]));
  const [at, setAt] = useState(58);
  const [near, setNear] = useState(-1);
  const [grabIndex, setGrabIndex] = useState(-1);
  const grabRef = useRef<{
    index: number;
    dx: number;
    dy: number;
    touch: boolean;
    pointerId: number;
  } | null>(null);

  useEffect(() => {
    const el = svgRef.current;
    if (!el) return;
    const measure = () => {
      const width = Math.max(240, Math.round(el.clientWidth || DEFAULT_WIDTH));
      const height = Math.max(240, Math.round(el.clientHeight || CURVE_HEIGHT));
      setSize((prev) =>
        prev.width === width && prev.height === height ? prev : { width, height },
      );
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const { width, height } = size;

  const spot = (e: React.PointerEvent<SVGSVGElement>): [number, number] => {
    const box = svgRef.current!.getBoundingClientRect();
    return [e.clientX - box.left, e.clientY - box.top];
  };

  const closest = useCallback(
    ([x, y]: [number, number]): [number, number] => {
      let best = 0;
      let dist = Infinity;
      pts.forEach((p, i) => {
        const d = Math.hypot(xOfTemp(p[0], width) - x, (yOfDuty(p[1], height) - y) * 0.6);
        if (d < dist) {
          dist = d;
          best = i;
        }
      });
      return [best, dist];
    },
    [pts, width, height],
  );

  const onPointerDown = (e: React.PointerEvent<SVGSVGElement>) => {
    if (e.button !== 0) return;
    const p = spot(e);
    const [i, d] = closest(p);
    const threshold = e.pointerType === "touch" ? 44 : 70;
    if (d > threshold) return;
    const touch = e.pointerType === "touch";
    if (!touch) {
      e.preventDefault();
      knobRefs.current[i]?.focus({ preventScroll: true });
      e.currentTarget.setPointerCapture(e.pointerId);
    }
    grabRef.current = {
      index: i,
      dx: xOfTemp(pts[i]![0], width) - p[0],
      dy: yOfDuty(pts[i]![1], height) - p[1],
      touch,
      pointerId: e.pointerId,
    };
    setGrabIndex(i);
    setNear(i);
  };

  const onPointerMove = (e: React.PointerEvent<SVGSVGElement>) => {
    const p = spot(e);
    const grab = grabRef.current;
    if (grab) {
      if (grab.touch && !e.currentTarget.hasPointerCapture(grab.pointerId)) {
        try {
          e.currentTarget.setPointerCapture(grab.pointerId);
        } catch {
          // Browser may already have taken the touch for scrolling.
        }
      }
      const t = tempOfX(p[0] + grab.dx, width);
      const d = dutyOfY(p[1] + grab.dy, height);
      setPts((prev) => {
        const next = movePoint(prev, grab.index, t, d);
        setAt(next[grab.index]![0]);
        return next;
      });
      return;
    }
    const [i, d] = closest(p);
    setNear(d < 70 ? i : -1);
    setAt(Math.min(TEMP_MAX, Math.max(TEMP_MIN, tempOfX(p[0], width))));
  };

  const endGrab = () => {
    grabRef.current = null;
    setGrabIndex(-1);
  };

  const onKeyDown = (e: React.KeyboardEvent<SVGGElement>, index: number) => {
    const step = e.shiftKey ? 5 : 1;
    const deltas: Record<string, [number, number]> = {
      ArrowUp: [0, step],
      ArrowDown: [0, -step],
      ArrowLeft: [-step, 0],
      ArrowRight: [step, 0],
    };
    const delta = deltas[e.key];
    if (!delta) return;
    e.preventDefault();
    setPts((prev) => {
      const cur = prev[index]!;
      const next = movePoint(prev, index, cur[0] + delta[0], cur[1] + delta[1]);
      setAt(next[index]![0]);
      return next;
    });
  };

  const { line, area } = curvePath(pts, width, height);
  const currentDuty = sampleSpeed(pts, at);
  const atX = xOfTemp(at, width);
  const atY = yOfDuty(currentDuty, height);
  const floorY = yOfDuty(FAN_SPEED_MIN, height);

  return (
    <div id="fan">
      <output id="read" className="fp-fan-read" aria-live="off">
        <span>
          <b>{Math.round(at)}°</b> CPU
        </span>
        <span>
          <b>{Math.round(currentDuty)}%</b> fan speed
        </span>
      </output>
      <svg
        id="curve"
        ref={svgRef}
        className={grabIndex >= 0 ? "fp-curve held" : "fp-curve"}
        role="group"
        aria-label="Fan curve"
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={endGrab}
        onPointerCancel={endGrab}
        onPointerLeave={() => {
          if (!grabRef.current) setNear(-1);
        }}
      >
        <defs>
          <linearGradient id="fp-under" x1="0" y1="0" x2="0" y2="1">
            <stop stopColor="#fff" stopOpacity="0.2" />
            <stop offset="1" stopColor="#fff" stopOpacity="0" />
          </linearGradient>
        </defs>
        {GRID_DUTIES.map((d) => {
          const y = yOfDuty(d, height);
          return (
            <g key={d}>
              <line x1={CURVE_PAD_LEFT} x2={width} y1={y} y2={y} />
              <text x={0} y={y + 5}>
                {d}%
              </text>
            </g>
          );
        })}
        {GRID_TEMPS.map((t) => (
          <text key={t} x={xOfTemp(t, width)} y={height - 6} textAnchor="middle">
            {t} °C
          </text>
        ))}
        <path className="ar" d={area} />
        <line className="at" x1={atX} x2={atX} y1={atY} y2={floorY} />
        <path className="ln" d={line} />
        <circle className="dot" cx={atX} cy={atY} r={6} />
        {pts.map(([t, d], i) => {
          const cls =
            grabIndex === i ? "grab near" : near === i ? "near" : undefined;
          return (
            <g
              key={i}
              ref={(el) => {
                knobRefs.current[i] = el;
              }}
              tabIndex={0}
              role="slider"
              className={cls}
              aria-valuemin={FAN_SPEED_MIN}
              aria-valuemax={FAN_SPEED_MAX}
              aria-valuenow={Math.round(d)}
              aria-label={`Fan speed at ${Math.round(t)} °C`}
              aria-valuetext={`${Math.round(d)}%`}
              transform={`translate(${xOfTemp(t, width)} ${yOfDuty(d, height)})`}
              onKeyDown={(e) => onKeyDown(e, i)}
            >
              <circle className="halo" r={12} />
              <circle className="k" r={8} />
            </g>
          );
        })}
      </svg>
    </div>
  );
}
