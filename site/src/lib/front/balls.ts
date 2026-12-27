/**
 * Orb definitions and 2D ball-pit physics for the whites and colors section.
 */

import { clamp, cssRgb, hueToRgb, kelvinToRgb, type Rgb } from "./light";

export type OrbDef = {
  id: string;
  k?: number;
  h?: number;
  label: string;
  ariaLabel: string;
  scale: number;
  color: Rgb;
  css: string;
};

export type OrbBody = OrbDef & {
  x: number;
  y: number;
  vx: number;
  vy: number;
  px: number;
  py: number;
  a: number;
  w: number;
  r: number;
  threw?: boolean;
};

const WHITE_ORBS: Array<[number, string, number]> = [
  [1800, "Candle", 1],
  [2700, "Warm", 1.25],
  [4000, "Neutral", 1.35],
  [5000, "Daylight", 1.15],
  [6500, "Cool", 1.3],
  [3200, "", 0.62],
  [5700, "", 0.55],
  [2200, "", 0.5],
];

const COLOR_ORBS: Array<[number, number, string]> = [
  [3, 0.8, "Coral"],
  [15, 0.5, "Amber"],
  [42, 0.6, "Mint"],
  [54, 0.52, "Cyan"],
  [68, 0.78, "Blue"],
  [93, 0.62, "Pink"],
];

export const ORBS: OrbDef[] = [
  ...WHITE_ORBS.map(([k, name, scale]) => {
    const color = kelvinToRgb(k);
    return {
      id: `k-${k}`,
      k,
      label: name,
      ariaLabel: name ? `${name}, ${k} K` : `White, ${k} K`,
      scale,
      color,
      css: cssRgb(color),
    };
  }),
  ...COLOR_ORBS.map(([h, scale, name]) => {
    const color = hueToRgb(h);
    return {
      id: `h-${h}`,
      h,
      label: "",
      ariaLabel: `${name} color`,
      scale,
      color,
      css: cssRgb(color),
    };
  }),
];

export type HeldOrb = {
  orb: OrbBody;
  dx: number;
  dy: number;
  x: number;
  y: number;
  sx: number;
  sy: number;
  moved: number;
};

export const createBodies = (): OrbBody[] =>
  ORBS.map((def) => ({
    ...def,
    x: 0,
    y: 0,
    vx: 0,
    vy: 0,
    px: 0,
    py: 0,
    a: 0,
    w: 0,
    r: 40,
  }));

export function tickBalls(
  bodies: OrbBody[],
  width: number,
  height: number,
  dt: number,
  held: HeldOrb | null,
  calmCounter: { count: number },
): boolean {
  for (const o of bodies) {
    if (held && held.orb === o) {
      o.vx = clamp((held.x - o.x) * 16, -2600, 2600);
      o.vy = clamp((held.y - o.y) * 16, -2600, 2600);
    } else {
      o.vy += 1500 * dt;
      o.vx *= 1 - 0.5 * dt;
    }
    o.x += o.vx * dt;
    o.y += o.vy * dt;

    const low = o.y > height - o.r - 2;
    const roll = Math.abs(o.vx) > 30;
    if (low || (held && held.orb === o)) {
      o.w += (o.vx / o.r - o.w) * (1 - Math.exp(-dt * (roll ? 14 : 2)));
    }
    if (!roll) {
      o.w -= Math.sin(o.a) * 26 * dt;
      // Prevent a ball from balancing indefinitely at the unstable upside-down equilibrium (pi).
      if (o.label && Math.cos(o.a) < -0.5 && Math.abs(Math.sin(o.a)) < 0.25) {
        o.w += (Math.sin(o.a) >= 0 ? -1 : 1) * 6 * dt;
      }
      o.w *= Math.exp(-dt * 4.5);
    }
    o.w = clamp(o.w, -9, 9);
    o.a += o.w * dt;
  }

  for (let iter = 0; iter < 4; iter++) {
    for (let i = 0; i < bodies.length; i++) {
      for (let j = i + 1; j < bodies.length; j++) {
        const a = bodies[i]!;
        const b = bodies[j]!;
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        const d = Math.hypot(dx, dy) || 0.01;
        const overlap = a.r + b.r + 2 - d;
        if (overlap <= 0) continue;
        dx /= d;
        dy /= d;
        const ma = a.r * a.r;
        const mb = b.r * b.r;
        const total = ma + mb;
        a.x -= (dx * overlap * mb) / total;
        a.y -= (dy * overlap * mb) / total;
        b.x += (dx * overlap * ma) / total;
        b.y += (dy * overlap * ma) / total;
        const v = (b.vx - a.vx) * dx + (b.vy - a.vy) * dy;
        const spin = ((b.vx - a.vx) * -dy + (b.vy - a.vy) * dx) * 0.012;
        if (Math.abs(spin) > 2) {
          a.w += (spin * 8) / a.r;
          b.w += (spin * 8) / b.r;
        }
        if (v < 0) {
          const e = v < -90 ? 1.38 : 1;
          const q = (-e * v) / total;
          a.vx -= q * mb * dx;
          a.vy -= q * mb * dy;
          b.vx += q * ma * dx;
          b.vy += q * ma * dy;
        }
      }
    }
    for (const o of bodies) {
      if (o.x < o.r) {
        o.x = o.r;
        o.vx = Math.abs(o.vx) * 0.5;
      }
      if (o.x > width - o.r) {
        o.x = width - o.r;
        o.vx = -Math.abs(o.vx) * 0.5;
      }
      if (o.y > height - o.r) {
        o.y = height - o.r;
        if (o.vy > 0) o.vy = o.vy > 90 ? -o.vy * 0.42 : 0;
        o.vx *= 0.985;
      }
      if (o.y < -900) {
        o.y = -900;
        o.vy = 0;
      }
    }
  }

  if (++calmCounter.count < 30) return false;
  calmCounter.count = 0;
  let rest = !held;
  for (const o of bodies) {
    const moved = Math.hypot(o.x - o.px, o.y - o.py) > 1.6;
    const tilted = Boolean(o.label) && Math.abs(Math.sin(o.a / 2)) > 0.06;
    if (moved || tilted) {
      rest = false;
    }
    o.px = o.x;
    o.py = o.y;
  }
  return rest;
}

export function pourBalls(bodies: OrbBody[], width: number, height: number): void {
  const u = clamp(Math.min(width / 17, height / 4.6), 38, 130);
  bodies.forEach((o, i) => {
    o.r = Math.max(o.label ? 42 : 0, u * o.scale);
    o.x = ((i * 0.618 + 0.12) % 1) * Math.max(1, width - 2 * o.r) + o.r;
    o.y = -i * 70;
    o.vx = 0;
    o.vy = 0;
    o.px = o.x;
    o.py = o.y;
  });
  const calm = { count: 0 };
  for (let i = 0; i < 900; i++) {
    if (tickBalls(bodies, width, height, 1 / 90, null, calm) && i > 200) break;
  }
  for (const o of bodies) {
    o.a = 0;
    o.w = 0;
    o.vx = 0;
    o.vy = 0;
    o.px = o.x;
    o.py = o.y;
  }
}
