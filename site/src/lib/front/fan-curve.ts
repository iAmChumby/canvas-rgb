/**
 * Pure fan curve math matching the app: straight linear segments between points, 2 to 8 points,
 * fan speed clamped to 20..100%. No DOM or React imports so Node 22 tests it directly.
 */

export type CurvePoint = [number, number];

export const CURVE_POINTS_MIN = 2;
export const CURVE_POINTS_MAX = 8;
export const FAN_SPEED_MIN = 20;
export const FAN_SPEED_MAX = 100;
export const TEMP_MIN = 25;
export const TEMP_MAX = 95;
export const MIN_TEMP_GAP = 4;
export const CURVE_HEIGHT = 300;
export const CURVE_PAD_LEFT = 46;
export const CURVE_PAD_RIGHT = 16;

export const DEFAULT_CURVE: CurvePoint[] = [
  [32, 32],
  [48, 38],
  [62, 58],
  [76, 82],
  [88, 100],
];

const clamp = (v: number, a: number, b: number): number => Math.min(b, Math.max(a, v));
const mix = (a: number, b: number, t: number): number => a + (b - a) * t;

export const isValidCurve = (points: CurvePoint[]): boolean =>
  points.length >= CURVE_POINTS_MIN &&
  points.length <= CURVE_POINTS_MAX &&
  points.every(
    ([t, d], i) =>
      Number.isFinite(t) &&
      Number.isFinite(d) &&
      d >= FAN_SPEED_MIN &&
      d <= FAN_SPEED_MAX &&
      (i === 0 || (t > points[i - 1]![0] && d >= points[i - 1]![1])),
  );

export const xOfTemp = (temp: number, width: number): number =>
  CURVE_PAD_LEFT + ((temp - TEMP_MIN) / (TEMP_MAX - TEMP_MIN)) * (width - CURVE_PAD_LEFT - CURVE_PAD_RIGHT);

export const yOfDuty = (duty: number, height: number = CURVE_HEIGHT): number =>
  height - 34 - ((duty - FAN_SPEED_MIN) / (FAN_SPEED_MAX - FAN_SPEED_MIN)) * (height - 58);

export const tempOfX = (x: number, width: number): number =>
  TEMP_MIN + ((x - CURVE_PAD_LEFT) / (width - CURVE_PAD_LEFT - CURVE_PAD_RIGHT)) * (TEMP_MAX - TEMP_MIN);

export const dutyOfY = (y: number, height: number = CURVE_HEIGHT): number =>
  FAN_SPEED_MIN + ((height - 34 - y) / (height - 58)) * (FAN_SPEED_MAX - FAN_SPEED_MIN);

/** Flat before the first point, linear between points, flat after the last point. */
export const sampleSpeed = (points: CurvePoint[], temp: number): number => {
  if (points.length === 0) return FAN_SPEED_MIN;
  const first = points[0]!;
  if (temp <= first[0]) return first[1];
  for (let i = 1; i < points.length; i++) {
    const a = points[i - 1]!;
    const b = points[i]!;
    if (temp <= b[0]) {
      const span = b[0] - a[0];
      return span <= 0 ? b[1] : mix(a[1], b[1], (temp - a[0]) / span);
    }
  }
  return points[points.length - 1]![1];
};

/** Moves point `index` while keeping every point monotonic and inside bounds. */
export const movePoint = (
  points: CurvePoint[],
  index: number,
  temp: number,
  duty: number,
): CurvePoint[] => {
  const last = points.length - 1;
  const next: CurvePoint[] = points.map((p) => [p[0], p[1]]);
  if (index < 0 || index > last) return next;
  next[index] = [
    clamp(temp, TEMP_MIN + 2 + MIN_TEMP_GAP * index, TEMP_MAX - 1 - MIN_TEMP_GAP * (last - index)),
    clamp(duty, FAN_SPEED_MIN, FAN_SPEED_MAX),
  ];
  for (let j = index + 1; j <= last; j++) {
    next[j] = [
      Math.max(next[j]![0], next[j - 1]![0] + MIN_TEMP_GAP),
      Math.max(next[j]![1], next[j - 1]![1]),
    ];
  }
  for (let j = index - 1; j >= 0; j--) {
    next[j] = [
      Math.min(next[j]![0], next[j + 1]![0] - MIN_TEMP_GAP),
      Math.min(next[j]![1], next[j + 1]![1]),
    ];
  }
  return next;
};

/** Straight line segments matching the app's fan chart (no rounded curves). */
export const curvePath = (
  points: CurvePoint[],
  width: number,
  height: number = CURVE_HEIGHT,
): { line: string; area: string } => {
  if (points.length === 0) return { line: "", area: "" };
  const first = points[0]!;
  const last = points[points.length - 1]!;
  const coords: Array<[number, number]> = [
    [CURVE_PAD_LEFT, yOfDuty(first[1], height)],
    ...points.map(([t, d]): [number, number] => [xOfTemp(t, width), yOfDuty(d, height)]),
    [width, yOfDuty(last[1], height)],
  ];
  const line = coords
    .map(([x, y], i) => `${i === 0 ? "M" : "L"}${x.toFixed(1)},${y.toFixed(1)}`)
    .join(" ");
  const floorY = yOfDuty(FAN_SPEED_MIN, height).toFixed(1);
  return {
    line,
    area: `${line} V${floorY} H${CURVE_PAD_LEFT} Z`,
  };
};
