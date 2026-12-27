/**
 * Color math, WebGL sky shader (with CSS radial-gradient fallback), and light placement for the
 * front page. Pure color helpers can be imported directly under Node 22.
 */

export type Rgb = [number, number, number];

export type LightMode = "white" | "color" | "fx";

export type LightState = {
  m: LightMode;
  k: number;
  h: number;
  fx: number;
  two?: boolean;
};

export type LightNow = {
  c: Rgb;
  c2: Rgb;
  k: number;
  k2: number;
  wild: number;
  w: number;
  x: number;
  y: number;
  x2: number;
  y2: number;
  r: number;
  g: Rgb;
};

export const clamp = (v: number, a: number, b: number): number => Math.min(b, Math.max(a, v));
export const mix = (a: number, b: number, t: number): number => a + (b - a) * t;

export const hexToRgb = (hex: string): Rgb => {
  const n = parseInt(hex.slice(1), 16);
  return [(n >> 16) / 255, ((n >> 8) & 255) / 255, (n & 255) / 255];
};

/** The app's own curve: `canvas_proto::color::kelvin_to_rgb`. */
export const kelvinToRgb = (kelvin: number): Rgb => {
  const k = Number.isFinite(kelvin) ? clamp(kelvin, 1800, 6500) : 1800;
  const t = k / 100;
  const g = clamp((99.4708025861 * Math.log(t) - 161.1195681661) / 255, 0, 1);
  const b =
    t <= 19
      ? 0
      : t >= 66
        ? 1
        : clamp((138.5177312231 * Math.log(t - 10) - 305.0447927307) / 255, 0, 1);
  return [1, g, Math.max(0.12, b)];
};

const HUE_STOPS: Array<[Rgb, number]> = [
  ["#ff5a4d", 0],
  ["#ffb43d", 16],
  ["#c9e04a", 28],
  ["#4fe08a", 42],
  ["#45d3ee", 54],
  ["#5b7cff", 68],
  ["#b06bff", 82],
  ["#ff5a9a", 100],
].map(([h, p]) => [hexToRgb(h as string), p as number]);

export const hueToRgb = (p: number): Rgb => {
  const clamped = clamp(p, 0, 100);
  let i = 0;
  while (i < HUE_STOPS.length - 2 && clamped > HUE_STOPS[i + 1]![1]) i++;
  const [a, x] = HUE_STOPS[i]!;
  const [b, y] = HUE_STOPS[i + 1]!;
  const t = (clamped - x) / (y - x);
  return [mix(a[0], b[0], t), mix(a[1], b[1], t), mix(a[2], b[2], t)];
};

export const soft = (c: Rgb, t: number): Rgb => [mix(c[0], 1, t), mix(c[1], 1, t), mix(c[2], 1, t)];

export const relativeLuminance = (c: Rgb): number => {
  const f = (v: number) => {
    const u = clamp(v, 0, 1);
    return u <= 0.03928 ? u / 12.92 : Math.pow((u + 0.055) / 1.055, 2.4);
  };
  return 0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2]);
};

/** Softens an accent color toward white just enough that `#000` text keeps >= minContrast. */
export const ensureContrastOnBlack = (c: Rgb, minContrast: number = 4.5): Rgb => {
  const needLum = minContrast * 0.05 - 0.05;
  if (relativeLuminance(c) >= needLum) return c;
  let lo = 0;
  let hi = 1;
  for (let step = 0; step < 12; step++) {
    const mid = (lo + hi) / 2;
    if (relativeLuminance(soft(c, mid)) >= needLum) hi = mid;
    else lo = mid;
  }
  return soft(c, hi);
};

export const effectAverageTint = (buf: Float32Array, gain: Rgb): Rgb => {
  let mr = 0;
  let mg = 0;
  let mb = 0;
  for (let o = 0; o < buf.length; o += 3) {
    const r = buf[o] ?? 0;
    const g = buf[o + 1] ?? 0;
    const b = buf[o + 2] ?? 0;
    const v = Math.max(r, g, b);
    mr += r * v;
    mg += g * v;
    mb += b * v;
  }
  const peak = Math.max(mr, mg, mb, 1e-4);
  return soft([(mr / peak) * gain[0], (mg / peak) * gain[1], (mb / peak) * gain[2]], 0.42);
};

export const cssRgb = (c: Rgb): string =>
  `rgb(${Math.round(clamp(c[0], 0, 1) * 255)},${Math.round(clamp(c[1], 0, 1) * 255)},${Math.round(clamp(c[2], 0, 1) * 255)})`;

export const KELVIN_NAMES: Array<[number, string]> = [
  [2200, "Candle"],
  [3400, "Warm"],
  [4500, "Neutral"],
  [5700, "Daylight"],
  [9999, "Cool"],
];

export const kelvinName = (k: number): string =>
  KELVIN_NAMES.find(([limit]) => k < limit)?.[1] ?? "Cool";

type UniformMap = {
  S: WebGLUniformLocation | null;
  q: WebGLUniformLocation | null;
  A: WebGLUniformLocation | null;
  B: WebGLUniformLocation | null;
  a: WebGLUniformLocation | null;
  b: WebGLUniformLocation | null;
  w: WebGLUniformLocation | null;
};

export type SkyRenderer = {
  hasWebGL: boolean;
  resize: (width: number, height: number) => void;
  paint: (now: LightNow, mode: LightMode, buf: Float32Array, w: number, h: number) => void;
  dispose: () => void;
};

export const createSkyRenderer = (
  sky: HTMLCanvasElement,
  lamp: HTMLCanvasElement,
  fallbackEl: HTMLElement | null,
  fxW: number,
  fxH: number,
): SkyRenderer => {
  const lg = lamp.getContext("2d");
  const ld = lg ? lg.createImageData(fxW, fxH) : null;

  const gl = sky.getContext("webgl", { alpha: false, antialias: false });
  let uniforms: UniformMap | null = null;
  let program: WebGLProgram | null = null;
  let buffer: WebGLBuffer | null = null;
  let texture: WebGLTexture | null = null;
  let lost = false;

  const onLost = (e: Event) => {
    e.preventDefault();
    lost = true;
  };
  const onRestored = () => {
    lost = false;
  };

  if (gl) {
    const compile = (type: number, src: string) => {
      const sh = gl.createShader(type);
      if (!sh) return null;
      gl.shaderSource(sh, src);
      gl.compileShader(sh);
      return gl.getShaderParameter(sh, gl.COMPILE_STATUS) ? sh : null;
    };
    const vs = compile(
      gl.VERTEX_SHADER,
      "attribute vec2 a;void main(){gl_Position=vec4(a,0.,1.);}",
    );
    // Soft luminance ceiling keeps white, yellow, and Palette Knife luminous without dropping
    // foreground text contrast below 4.5:1 over the brightest pixel.
    const fs = compile(
      gl.FRAGMENT_SHADER,
      `precision highp float;uniform vec2 S;uniform float q;uniform vec4 A,B;uniform vec3 a,b;uniform float w;uniform sampler2D T;
      float f(vec2 p,vec4 l){vec2 d=(p-l.xy)/l.z;return l.w*pow(1./(1.+dot(d,d)*2.6),2.1);}
      vec3 tx(vec2 u){vec2 s=vec2(16.,10.);u=u*s+.5;vec2 i=floor(u),t=u-i;t=t*t*t*(t*(t*6.-15.)+10.);return texture2D(T,(i+t-.5)/s).rgb;}
      void main(){vec2 p=vec2(gl_FragCoord.x,S.y-gl_FragCoord.y)/q;vec2 u=p/(S/q);vec3 e=tx(u);
      float n=f(p,A);vec3 c=mix(a*n,e*(n*.95+.34),w)+b*f(p,B);c=c/(1.+c*.55);
      vec3 lin=pow(max(c,0.),vec3(2.2));float L=dot(lin,vec3(.2126,.7152,.0722));
      float cap=.082;if(L>.0001){float nL=cap*(1.-exp(-L/cap));c=pow(lin*(nL/L),vec3(1./2.2));}
      float h=fract(sin(dot(gl_FragCoord.xy,vec2(12.9898,78.233)))*43758.5453);gl_FragColor=vec4(c+(h-.5)/170.,1.);}`,
    );
    if (vs && fs) {
      program = gl.createProgram();
      if (program) {
        gl.attachShader(program, vs);
        gl.attachShader(program, fs);
        gl.bindAttribLocation(program, 0, "a");
        gl.linkProgram(program);
        if (gl.getProgramParameter(program, gl.LINK_STATUS)) {
          gl.useProgram(program);
          buffer = gl.createBuffer();
          gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
          gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
          gl.enableVertexAttribArray(0);
          gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
          texture = gl.createTexture();
          gl.bindTexture(gl.TEXTURE_2D, texture);
          for (const [k, v] of [
            [gl.TEXTURE_MIN_FILTER, gl.LINEAR],
            [gl.TEXTURE_MAG_FILTER, gl.LINEAR],
            [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE],
            [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE],
          ] as Array<[number, number]>) {
            gl.texParameteri(gl.TEXTURE_2D, k, v);
          }
          uniforms = {
            S: gl.getUniformLocation(program, "S"),
            q: gl.getUniformLocation(program, "q"),
            A: gl.getUniformLocation(program, "A"),
            B: gl.getUniformLocation(program, "B"),
            a: gl.getUniformLocation(program, "a"),
            b: gl.getUniformLocation(program, "b"),
            w: gl.getUniformLocation(program, "w"),
          };
          sky.addEventListener("webglcontextlost", onLost);
          sky.addEventListener("webglcontextrestored", onRestored);
          if (fallbackEl) fallbackEl.style.display = "none";
        }
      }
    }
  }

  const tiny = new Uint8Array(16 * 10 * 4);
  const scratch = new Uint8Array(16 * 10 * 4);

  return {
    hasWebGL: Boolean(gl && uniforms),
    resize(width: number, height: number) {
      sky.width = Math.max(1, Math.floor(width));
      sky.height = Math.max(1, Math.floor(height));
      if (gl && !lost) {
        gl.viewport(0, 0, sky.width, sky.height);
      }
    },
    paint(now: LightNow, mode: LightMode, buf: Float32Array, w: number, h: number) {
      const flatBase = soft(now.c, 0.22 * now.w);
      const flat: Rgb = [flatBase[0] * now.g[0], flatBase[1] * now.g[1], flatBase[2] * now.g[2]];
      const wallBase = soft(now.c, 0.5 * now.w);
      const wall: Rgb = [wallBase[0] * now.g[0], wallBase[1] * now.g[1], wallBase[2] * now.g[2]];

      if (lg && ld) {
        const data = ld.data;
        for (let i = 0, o = 0; o < buf.length; i += 4, o += 3) {
          data[i] = mix(flat[0], (buf[o] ?? 0) * now.g[0], now.wild) * 255;
          data[i + 1] = mix(flat[1], (buf[o + 1] ?? 0) * now.g[1], now.wild) * 255;
          data[i + 2] = mix(flat[2], (buf[o + 2] ?? 0) * now.g[2], now.wild) * 255;
          data[i + 3] = 255;
        }
        lg.putImageData(ld, 0, 0);
      }

      // Download button hover tint and chart dot follow the playing effect, softened so black
      // text on the button always clears 4.5:1 contrast.
      let tint: Rgb = flat;
      if (now.wild > 0.01) {
        const avg = effectAverageTint(buf, now.g);
        tint = [
          mix(flat[0], avg[0], now.wild),
          mix(flat[1], avg[1], now.wild),
          mix(flat[2], avg[2], now.wild),
        ];
      }
      const btnColor = ensureContrastOnBlack(soft(tint, mode === "white" ? 0 : 0.12), 4.5);
      const btnCss = cssRgb(btnColor);
      document.documentElement.style.setProperty("--fp-c", btnCss);
      const rootEl = document.querySelector<HTMLElement>(".front-root");
      if (rootEl) rootEl.style.setProperty("--fp-c", btnCss);

      if (!gl || !uniforms || lost) {
        if (fallbackEl) {
          fallbackEl.style.display = "block";
          const c = now.wild > 0.5 ? [buf[0] ?? 0.5, buf[1] ?? 0.5, buf[2] ?? 0.5] : flat;
          const glow: Rgb = [c[0]! * 0.34, c[1]! * 0.34, c[2]! * 0.34];
          fallbackEl.style.background = `radial-gradient(circle at ${Math.round(now.x)}px ${Math.round(now.y)}px, ${cssRgb(glow)}, #000 60%)`;
        }
        return;
      }

      if (now.wild > 0.01) {
        for (let y = 0, i = 0; y < 10; y++) {
          for (let x = 0; x < 16; x++, i += 4) {
            for (let c = 0; c < 3; c++) {
              let sum = 0;
              for (let j = 0; j < 5; j++) {
                for (let k = 0; k < 5; k++) {
                  sum += buf[((y * 5 + j) * w + x * 5 + k) * 3 + c] ?? 0;
                }
              }
              tiny[i + c] = clamp((sum / 25) * now.g[c]!, 0, 1) * 255;
            }
            tiny[i + 3] = 255;
          }
        }
        for (let n = 0; n < 2; n++) {
          scratch.set(tiny);
          for (let y = 0; y < 10; y++) {
            for (let x = 0; x < 16; x++) {
              for (let c = 0; c < 3; c++) {
                let sum = 0;
                for (let j = -1; j < 2; j++) {
                  for (let k = -1; k < 2; k++) {
                    const idx = (clamp(y + j, 0, 9) * 16 + clamp(x + k, 0, 15)) * 4 + c;
                    sum += (scratch[idx] ?? 0) * (2 - Math.abs(j)) * (2 - Math.abs(k));
                  }
                }
                tiny[(y * 16 + x) * 4 + c] = sum / 16;
              }
            }
          }
        }
      }

      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 16, 10, 0, gl.RGBA, gl.UNSIGNED_BYTE, tiny);
      const q = sky.width / Math.max(1, window.innerWidth);
      gl.uniform2f(uniforms.S, sky.width, sky.height);
      gl.uniform1f(uniforms.q, q);
      gl.uniform4f(uniforms.A, now.x, now.y, now.r, 0.74 * now.k);
      gl.uniform4f(uniforms.B, now.x2, now.y2, now.r * 0.8, 0.42 * now.k2);
      gl.uniform3f(uniforms.a, wall[0], wall[1], wall[2]);
      gl.uniform3f(
        uniforms.b,
        now.c2[0] * now.g[0],
        now.c2[1] * now.g[1],
        now.c2[2] * now.g[2],
      );
      gl.uniform1f(uniforms.w, now.wild);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
    },
    dispose() {
      if (gl) {
        sky.removeEventListener("webglcontextlost", onLost);
        sky.removeEventListener("webglcontextrestored", onRestored);
        if (texture) gl.deleteTexture(texture);
        if (buffer) gl.deleteBuffer(buffer);
        if (program) gl.deleteProgram(program);
      }
    },
  };
};

export type Spot = { el: HTMLElement | null; x: number; y: number; k: number };

export const aimLight = (
  lamp: HTMLCanvasElement,
  pit: HTMLElement | null,
  spots: Spot[],
  picked: { x: number; y: number } | null,
  storyActive: boolean,
): { x: number; y: number; k: number; r: number; lean: number } => {
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const base = clamp(vw * 0.46, 300, 720);
  const e = lamp.getBoundingClientRect();
  if (e.bottom > -40) {
    return { x: e.left + e.width / 2, y: e.top + e.height / 2, k: 1, r: base, lean: 0.1 };
  }
  if (picked && !storyActive && pit) {
    const p = pit.getBoundingClientRect();
    if (p.bottom > vh * 0.3 && p.top < vh * 0.8) {
      return { x: p.left + picked.x, y: p.top + picked.y, k: 0.95, r: base * 0.8, lean: 0 };
    }
  }
  let best: Spot | null = null;
  let minD = Infinity;
  for (const s of spots) {
    if (!s.el) continue;
    const r = s.el.getBoundingClientRect();
    const d = Math.max(r.top - vh * 0.5, vh * 0.5 - r.bottom, 0);
    if (d < minD) {
      minD = d;
      best = s;
    }
  }
  if (!best) return { x: vw * 0.5, y: vh * 0.4, k: 0.8, r: base, lean: 0.06 };
  return { x: vw * best.x, y: vh * best.y, k: best.k, r: base * 1.05, lean: 0.06 };
};
