/**
 * Effect runners for the front page.
 *
 * Palette Knife and Ink Drop run the exact HTML files shipped in
 * `crates/canvas-daemon/stock-effects/`, copied into `stock-effects.generated.ts` by
 * `site/scripts/copy-stock-effects.mjs`. They are loaded lazily on first demand so the initial
 * page chunk stays small. `new Function` is invoked strictly on those shipped files, never on
 * external or user-provided strings.
 */

import { hexToRgb, type Rgb } from "./light";

export const FX_W = 80;
export const FX_H = 50;
const TAU = Math.PI * 2;

export type EffectRunner = (dt: number, out: Float32Array) => void;

export type EffectDef = {
  id: string;
  name: string;
  stock?: "knife" | "ink";
  create: () => EffectRunner;
};

type StockMap = { readonly knife: string; readonly ink: string };

let stockCache: StockMap | null = null;
let stockLoading: Promise<StockMap> | null = null;

export const loadStockEffects = async (): Promise<StockMap> => {
  if (stockCache) return stockCache;
  if (!stockLoading) {
    stockLoading = import("../stock-effects.generated").then((m) => {
      stockCache = m.STOCK_EFFECTS;
      return stockCache;
    });
  }
  return stockLoading;
};

const fillField = (fn: (x: number, y: number) => Rgb, out: Float32Array) => {
  for (let y = 0; y < FX_H; y++) {
    for (let x = 0; x < FX_W; x++) {
      const rgb = fn(x * 4 + 2, y * 4 + 2);
      const i = (y * FX_W + x) * 3;
      out[i] = rgb[0];
      out[i + 1] = rgb[1];
      out[i + 2] = rgb[2];
    }
  }
};

function runStockHtmlEffect(src: string, overrides: Record<string, string | number>): EffectRunner {
  const cv = document.createElement("canvas");
  cv.width = FX_W;
  cv.height = FX_H;
  let next: FrameRequestCallback | null = null;

  const props = [
    ...src.matchAll(/<meta\s+property="(\w+)"[^>]*?type="(\w+)"[^>]*?default="([^"]*)"/g),
  ]
    .map(([, name, type, def]) => {
      if (!name) return "";
      const val =
        name in overrides
          ? overrides[name]
          : type === "number"
            ? Number(def)
            : (def ?? "");
      return `var ${name} = ${JSON.stringify(val)};`;
    })
    .join("");

  const code = [...src.matchAll(/<script[^>]*>([\s\S]*?)<\/script>/g)]
    .map((m) => m[1] ?? "")
    .join("\n");

  const doc = { getElementById: () => cv };
  const win = {
    requestAnimationFrame: (fn: FrameRequestCallback) => {
      next = fn;
      return 0;
    },
  };

  // Run only our own shipped stock effect source. Appending `props` after `code` overrides
  // the effect's top-level `var` defaults before the first animation frame callback runs.
  const factory = new Function("document", "window", `${props}${code};${props}`);
  factory(doc, win);

  const g = cv.getContext("2d", { willReadFrequently: true });
  let acc = 0;
  return (dt: number, out: Float32Array) => {
    if (!g) return;
    acc += dt;
    let n = 0;
    while (acc >= 1 / 60 && n < 3) {
      acc -= 1 / 60;
      n++;
      const f = next;
      next = null;
      if (f) f(0);
    }
    if (n === 3) acc = 0;
    if (!n) return;
    const d = g.getImageData(0, 0, FX_W, FX_H).data;
    for (let i = 0, o = 0; i < d.length; i += 4, o += 3) {
      out[o] = (d[i] ?? 0) / 255;
      out[o + 1] = (d[i + 1] ?? 0) / 255;
      out[o + 2] = (d[i + 2] ?? 0) / 255;
    }
  };
}

const STOCK_OVERRIDES: Record<"knife" | "ink", Record<string, string | number>> = {
  knife: {
    colour1: "#ff3d6e",
    colour2: "#2f6bff",
    colour3: "#ffb01f",
    colour4: "#8a3dff",
    speed: 14,
    slabs: 8,
    seed: 21,
  },
  ink: {
    water: "#10184a",
    ink1: "#38d0e6",
    ink2: "#7a5cff",
    ink3: "#4b8bff",
    speed: 30,
  },
};

function createLazyStockRunner(key: "knife" | "ink"): EffectRunner {
  let runner: EffectRunner | null = stockCache
    ? runStockHtmlEffect(stockCache[key], STOCK_OVERRIDES[key])
    : null;
  if (!runner) {
    void loadStockEffects().then((map) => {
      runner = runStockHtmlEffect(map[key], STOCK_OVERRIDES[key]);
    });
  }
  return (dt, out) => {
    if (runner) runner(dt, out);
  };
}

export const EFFECTS: EffectDef[] = [
  {
    id: "aurora",
    name: "Aurora",
    create: () => {
      let ph = 3;
      const pal = ["#00d8a0", "#0088ff", "#0047ff", "#00d8a0"].map(hexToRgb);
      return (dt, out) => {
        ph += dt * 1.1;
        fillField((x, y) => {
          const xn = (x / 40) * 0.75;
          const row = (y / 40) * 0.75;
          const u =
            Math.sin(xn * 0.7 + ph) * 0.75 +
            (Math.sin(row * 1.3 - ph * 0.6) * 0.15 + 0.5) * 3 +
            Math.sin(xn * 0.45 + row * 0.45 + ph * 1.7) * 0.3;
          const t3 = Math.max(0, u - (u | 0)) * 3;
          const i = Math.min(2, t3 | 0);
          const l = t3 - i;
          const s = 1 - Math.abs(l * 2 - 1);
          const lv = 0.25 + 0.75 * s * s;
          const a = pal[i]!;
          const b = pal[i + 1]!;
          return [
            (a[0] + (b[0] - a[0]) * l) * lv,
            (a[1] + (b[1] - a[1]) * l) * lv,
            (a[2] + (b[2] - a[2]) * l) * lv,
          ];
        }, out);
      };
    },
  },
  {
    id: "palette-knife",
    name: "Palette Knife",
    stock: "knife",
    create: () => createLazyStockRunner("knife"),
  },
  {
    id: "ink-drop",
    name: "Ink Drop",
    stock: "ink",
    create: () => createLazyStockRunner("ink"),
  },
  {
    id: "gradient",
    name: "Gradient",
    create: () => {
      let off = 0;
      const a = hexToRgb("#ff8a12");
      const z = hexToRgb("#ff1f5a");
      return (dt, out) => {
        off += dt * 0.09;
        fillField((x) => {
          const u = ((x / 320) * 0.9 + off) % 2;
          const t = u < 1 ? u : 2 - u;
          return [
            a[0] + (z[0] - a[0]) * t,
            a[1] + (z[1] - a[1]) * t,
            a[2] + (z[2] - a[2]) * t,
          ];
        }, out);
      };
    },
  },
  {
    id: "breathing",
    name: "Breathing",
    create: () => {
      let p = 0.25;
      const c = hexToRgb("#6a2cff");
      return (dt, out) => {
        p += dt / 6;
        const l = 0.35 + 0.65 * (Math.sin(p * TAU) * 0.5 + 0.5);
        fillField(() => [c[0] * l, c[1] * l, c[2] * l], out);
      };
    },
  },
];

export const createEffectRunnerReady = async (index: number): Promise<EffectRunner> => {
  const def = EFFECTS[(index + EFFECTS.length) % EFFECTS.length]!;
  if (def.stock) {
    const map = await loadStockEffects();
    return runStockHtmlEffect(map[def.stock], STOCK_OVERRIDES[def.stock]);
  }
  return def.create();
};

export const drawEffectThumbnail = async (
  canvas: HTMLCanvasElement,
  index: number,
): Promise<void> => {
  const g = canvas.getContext("2d");
  if (!g) return;
  const runner = await createEffectRunnerReady(index);
  const buf = new Float32Array(FX_W * FX_H * 3);
  for (let k = 0; k < 90; k++) runner(1 / 20, buf);
  const img = g.createImageData(FX_W, FX_H);
  const data = img.data;
  for (let a = 0, o = 0; o < buf.length; a += 4, o += 3) {
    data[a] = (buf[o] ?? 0) * 255;
    data[a + 1] = (buf[o + 1] ?? 0) * 255;
    data[a + 2] = (buf[o + 2] ?? 0) * 255;
    data[a + 3] = 255;
  }
  g.putImageData(img, 0, 0);
};
