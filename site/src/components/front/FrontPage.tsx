"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import {
  ORBS,
  createBodies,
  pourBalls,
  tickBalls,
  type HeldOrb,
  type OrbBody,
  type OrbDef,
} from "../../lib/front/balls";
import {
  EFFECTS,
  FX_H,
  FX_W,
  createEffectRunnerReady,
  type EffectRunner,
} from "../../lib/front/effects";
import {
  aimLight,
  clamp,
  createSkyRenderer,
  cssRgb,
  hueToRgb,
  kelvinToRgb,
  relativeLuminance,
  soft,
  type LightMode,
  type LightNow,
  type LightState,
  type Rgb,
  type SkyRenderer,
  type Spot,
} from "../../lib/front/light";
import { readStoryState } from "../../lib/front/story";
import { TUNING_MAX, TUNING_MIN } from "../../lib/front/tuning";
import { BallPit } from "./BallPit";
import { Dock } from "./Dock";
import { BrandWordmark, HeroWordmark } from "./EaselMark";
import { EffectTiles } from "./EffectTiles";
import { FanCurve } from "./FanCurve";
import { Story } from "./Story";
import { ThanksList } from "./ThanksList";
import { Tuning } from "./Tuning";

const BASE = process.env.NEXT_PUBLIC_BASE_PATH ?? "";
const REPO = "https://github.com/iAmChumby/canvas-rgb";
const DOCS = `${BASE}/docs`;
const THANKS_DOC = `${REPO}/blob/main/docs/thanks.md`;
const INITIAL_LIGHT: LightState = { m: "white", k: 4000, h: 58, fx: 0 };
const BASE_SWATCH = soft(kelvinToRgb(4000), 0.22);

export function FrontPage({
  version,
  downloadUrl,
  installSlot,
}: {
  version: string;
  downloadUrl: string;
  installSlot: React.ReactNode;
}) {
  const [light, setLight] = useState<LightState>(INITIAL_LIGHT);
  const [storyStep, setStoryStep] = useState(0);
  const [headerOn, setHeaderOn] = useState(false);
  const [announce, setAnnounce] = useState(false);
  const [hydrated, setHydrated] = useState(false);
  const [gains, setGains] = useState<[number, number, number]>([100, 100, 100]);

  const skyRef = useRef<HTMLCanvasElement>(null);
  const skyCssRef = useRef<HTMLDivElement>(null);
  const lampRef = useRef<HTMLCanvasElement>(null);
  const pitRef = useRef<HTMLDivElement>(null);
  const storyRef = useRef<HTMLElement>(null);
  const openRef = useRef<HTMLElement>(null);
  const getRef = useRef<HTMLElement>(null);
  const orbButtonsRef = useRef<Array<HTMLButtonElement | null>>([]);

  // Tuning DOM refs so glide frames update without triggering React re-renders.
  const tuneRef = useRef<HTMLDivElement>(null);
  const trackRefs = useRef<Array<HTMLSpanElement | null>>([]);
  const fillRefs = useRef<Array<HTMLElement | null>>([]);
  const haloRefs = useRef<Array<HTMLElement | null>>([]);
  const knobRefs = useRef<Array<HTMLElement | null>>([]);
  const outputRefs = useRef<Array<HTMLOutputElement | null>>([]);
  const inputRefs = useRef<Array<HTMLInputElement | null>>([]);

  // Mutable engine refs kept outside React state so animation frames never trigger re-renders.
  const mineRef = useRef<LightState>({ ...INITIAL_LIGHT });
  const lightRef = useRef<LightState>(mineRef.current);
  const storyRefNum = useRef(-1); // -1 = free, -2 = user overrode while inside story, 0..3 = step
  const pickedRef = useRef<OrbBody | null>(null);
  const gainRef = useRef<[number, number, number]>([1, 1, 1]);
  const tuneCurRef = useRef<[number, number, number]>([100, 100, 100]);
  const mouseRef = useRef({ x: 0, y: 0, on: false });
  const nowRef = useRef<LightNow>({
    c: kelvinToRgb(4000),
    c2: kelvinToRgb(6500),
    k: 1,
    k2: 0,
    wild: 0,
    w: 1,
    x: 0,
    y: 0,
    x2: 0,
    y2: 0,
    r: 500,
    g: [1, 1, 1],
  });

  const bodiesRef = useRef<OrbBody[]>(createBodies());
  const heldRef = useRef<HeldOrb | null>(null);
  const pitSizeRef = useRef({ w: 0, h: 0 });
  const awakeRef = useRef(false);
  const calmRef = useRef({ count: 0 });

  const bufRef = useRef<Float32Array>(new Float32Array(FX_W * FX_H * 3));
  const targetRef = useRef<Float32Array>(new Float32Array(FX_W * FX_H * 3));
  const fxIndexRef = useRef(-1);
  const fxRunnerRef = useRef<EffectRunner | null>(null);
  const fxReqIdRef = useRef(0);

  const rendererRef = useRef<SkyRenderer | null>(null);
  const wakeRef = useRef<() => void>(() => {});
  const reducedRef = useRef(false);

  const drawTune = useCallback(() => {
    const cur = tuneCurRef.current;
    for (let i = 0; i < 3; i++) {
      const tr = trackRefs.current[i];
      const fill = fillRefs.current[i];
      const halo = haloRefs.current[i];
      const knob = knobRefs.current[i];
      const out = outputRefs.current[i];
      const w = tr?.clientWidth ?? 0;
      if (w > 0) {
        const x = 14 + ((cur[i]! - TUNING_MIN) / (TUNING_MAX - TUNING_MIN)) * (w - 28);
        const px = `${x.toFixed(2)}px`;
        if (fill) fill.style.width = px;
        if (knob) knob.style.left = px;
        if (halo) halo.style.left = px;
      }
      if (out) out.textContent = `${Math.round(cur[i]!)}%`;
    }
    const tuneEl = tuneRef.current;
    if (tuneEl) {
      const tuned: Rgb = [
        (BASE_SWATCH[0] * cur[0]!) / 100,
        (BASE_SWATCH[1] * cur[1]!) / 100,
        (BASE_SWATCH[2] * cur[2]!) / 100,
      ];
      tuneEl.style.setProperty("--tuned", cssRgb(tuned));
      tuneEl.style.setProperty("--tuned-ink", relativeLuminance(tuned) >= 0.18 ? "#000" : "#fff");
    }
  }, []);

  const placeOrbs = useCallback(() => {
    const bodies = bodiesRef.current;
    const btns = orbButtonsRef.current;
    for (let i = 0; i < bodies.length; i++) {
      const o = bodies[i]!;
      const el = btns[i];
      if (!el) continue;
      el.style.width = `${o.r * 2}px`;
      el.style.height = `${o.r * 2}px`;
      el.style.transform = `translate(${(o.x - o.r).toFixed(1)}px, ${(o.y - o.r).toFixed(1)}px) rotate(${o.a.toFixed(4)}rad)`;
    }
  }, []);

  const ensureFx = useCallback(async (index: number, snap: boolean) => {
    const norm = (index + EFFECTS.length) % EFFECTS.length;
    if (fxIndexRef.current === norm && fxRunnerRef.current) return;
    fxIndexRef.current = norm;
    fxRunnerRef.current = null;
    const reqId = ++fxReqIdRef.current;
    const runner = await createEffectRunnerReady(norm);
    if (fxReqIdRef.current !== reqId) return;
    fxRunnerRef.current = runner;
    for (let k = 0; k < 90; k++) runner(1 / 20, targetRef.current);
    if (snap || reducedRef.current) {
      bufRef.current.set(targetRef.current);
    }
    wakeRef.current();
  }, []);

  const applyLight = useCallback(
    (next: LightState, userTriggered: boolean) => {
      lightRef.current = next;
      setLight({ ...next });
      if (userTriggered) setAnnounce(true);
      else setAnnounce(false);
      if (next.m === "fx") {
        void ensureFx(next.fx, reducedRef.current);
      }
      wakeRef.current();
    },
    [ensureFx],
  );

  const setUserLight = useCallback(
    (patch: Partial<LightState>) => {
      const next = { ...mineRef.current, ...patch };
      mineRef.current = next;
      storyRefNum.current = -2;
      applyLight(next, true);
    },
    [applyLight],
  );

  useEffect(() => {
    const sky = skyRef.current;
    const lamp = lampRef.current;
    const pit = pitRef.current;
    const storyEl = storyRef.current;
    if (!sky || !lamp || !pit || !storyEl) return;

    setHydrated(true);
    const stillMq = window.matchMedia("(prefers-reduced-motion: reduce)");
    reducedRef.current = stillMq.matches;
    mouseRef.current = { x: window.innerWidth / 2, y: window.innerHeight / 2, on: false };

    const renderer = createSkyRenderer(sky, lamp, skyCssRef.current, FX_W, FX_H);
    rendererRef.current = renderer;

    const spots: Spot[] = [
      { el: pit, x: 0.5, y: 0.35, k: 0.8 },
      { el: storyEl, x: 0.82, y: 0.4, k: 1 },
      { el: openRef.current, x: 0.95, y: 0.3, k: 0.62 },
      { el: getRef.current, x: 0.5, y: 0.55, k: 0.9 },
    ];

    let raf = 0;
    let last = 0;
    let prevW = 0;
    let prevPitH = 0;

    const pourNow = () => {
      const w = pit.clientWidth;
      // Leave room at the bottom so a selected orb's outer focus/pressed ring is not clipped.
      const h = Math.max(120, pit.clientHeight - 8);
      pitSizeRef.current = { w, h };
      if (w <= 0 || h <= 0) return;
      pourBalls(bodiesRef.current, w, h);
      placeOrbs();
      awakeRef.current = false;
      calmRef.current.count = 0;
    };

    const glideTune = (rate: number): boolean => {
      const cur = tuneCurRef.current;
      const target = gainRef.current;
      let maxDelta = 0;
      for (let i = 0; i < 3; i++) {
        const d = target[i]! * 100 - cur[i]!;
        cur[i] = cur[i]! + d * rate;
        maxDelta = Math.max(maxDelta, Math.abs(d));
      }
      if (maxDelta > 0.02) {
        drawTune();
        return true;
      }
      return false;
    };

    const frame = (t: number) => {
      raf = 0;
      if (document.hidden) return;
      const dt = Math.min(0.04, Math.max(0, (t - last) / 1000));
      last = t;
      const snap = reducedRef.current;
      const k = (s: number) => (snap ? 1 : 1 - Math.exp(-dt * s));

      const l = lightRef.current;
      const now = nowRef.current;
      const a = aimLight(lamp, pit, spots, pickedRef.current, storyRefNum.current >= 0);
      const two = l.two ? 1 : 0;
      const wild = l.m === "fx" ? 1 : 0;
      const c = l.m === "white" ? kelvinToRgb(l.k) : l.m === "color" ? hueToRgb(l.h) : now.c;
      const lean = mouseRef.current.on && !snap ? a.lean : 0;
      const gx = a.x + (mouseRef.current.x - a.x) * lean;
      const gy = a.y + (mouseRef.current.y - a.y) * lean;

      let move = 0;
      const go = (key: "x" | "y" | "r" | "k" | "k2" | "wild" | "w", to: number, s: number) => {
        const d = to - now[key];
        now[key] += d * k(s);
        move = Math.max(move, Math.abs(d) / (Math.abs(to) + 1));
      };
      const followRate = pickedRef.current && l === mineRef.current ? 9 : 4.5;
      go("x", two ? window.innerWidth * 0.62 : gx, followRate);
      go("y", two ? window.innerHeight * 0.78 : gy, followRate);
      go("r", a.r, 3);
      go("k", a.k, 3);
      go("k2", two, 2.6);
      go("wild", wild, 2.6);
      go("w", l.m === "white" ? 1 : 0, 2.6);
      now.x2 = window.innerWidth * 0.9;
      now.y2 = window.innerHeight * 0.16;

      for (let i = 0; i < 3; i++) {
        const d = c[i]! - now.c[i]!;
        const e = gainRef.current[i]! - now.g[i]!;
        now.c[i] = now.c[i]! + d * k(3.4);
        now.g[i] = now.g[i]! + e * k(8);
        move = Math.max(move, Math.abs(d), Math.abs(e));
      }

      if (now.wild > 0.004 && fxRunnerRef.current) {
        if (!snap) {
          fxRunnerRef.current(dt, targetRef.current);
          const q = 1 - Math.exp(-dt * 5);
          const buf = bufRef.current;
          const tgt = targetRef.current;
          for (let i = 0; i < buf.length; i++) {
            buf[i] = buf[i]! + (tgt[i]! - buf[i]!) * q;
          }
        } else {
          bufRef.current.set(targetRef.current);
        }
      }

      if (awakeRef.current) {
        const done = tickBalls(
          bodiesRef.current,
          pitSizeRef.current.w,
          pitSizeRef.current.h,
          Math.min(dt, 1 / 60),
          heldRef.current,
          calmRef.current,
        );
        placeOrbs();
        if (done) {
          awakeRef.current = false;
          calmRef.current.count = 0;
          for (const o of bodiesRef.current) {
            o.vx = 0;
            o.vy = 0;
            o.w = 0;
          }
        }
      }

      renderer.paint(now, l.m, bufRef.current, FX_W, FX_H);
      const tuningGliding = glideTune(k(17));

      const keepRunning =
        tuningGliding ||
        awakeRef.current ||
        heldRef.current !== null ||
        move > 0.002 ||
        (now.wild > 0.004 && !snap);
      if (keepRunning && !document.hidden) {
        raf = requestAnimationFrame(frame);
      }
    };

    const wake = () => {
      if (document.hidden || raf) return;
      last = performance.now();
      raf = requestAnimationFrame(frame);
    };
    wakeRef.current = wake;

    const readScroll = () => {
      setHeaderOn(window.scrollY > window.innerHeight * 0.45);
      const rect = storyEl.getBoundingClientRect();
      const { step, inside } = readStoryState(rect, window.innerHeight);
      setStoryStep((prev) => {
        if (prev !== step && storyRefNum.current === -2) storyRefNum.current = -1;
        return step;
      });
      if (inside && storyRefNum.current !== -2 && storyRefNum.current !== step) {
        storyRefNum.current = step;
        const next = { m: "white", k: 2700, h: 0, fx: 0 } as LightState;
        if (step === 1) {
          next.two = true;
        } else if (step === 2) {
          next.m = "fx";
          next.fx = 4;
        } else if (step === 3) {
          next.m = "fx";
          next.fx = 1;
        }
        applyLight(next, false);
      } else if (!inside && storyRefNum.current !== -1) {
        storyRefNum.current = -1;
        applyLight(mineRef.current, false);
      }
      wake();
    };

    const onResize = () => {
      renderer.resize(window.innerWidth, window.innerHeight);
      const nextPitH = pit.clientHeight;
      if (window.innerWidth !== prevW || Math.abs(nextPitH - prevPitH) > 2) {
        prevW = window.innerWidth;
        prevPitH = nextPitH;
        pourNow();
        drawTune();
      }
      readScroll();
      wake();
    };

    const onPointerMove = (e: PointerEvent) => {
      if (e.pointerType !== "mouse") return;
      mouseRef.current.x = e.clientX;
      mouseRef.current.y = e.clientY;
      mouseRef.current.on = true;
      wake();
    };

    const onVisibility = () => {
      if (document.hidden) {
        if (raf) {
          cancelAnimationFrame(raf);
          raf = 0;
        }
      } else if (
        awakeRef.current ||
        heldRef.current !== null ||
        (nowRef.current.wild > 0.004 && !reducedRef.current)
      ) {
        wake();
      }
    };

    const onMotionChange = (e: MediaQueryListEvent) => {
      reducedRef.current = e.matches;
      wake();
    };

    // Initial layout and resting frame without triggering effects until picked or scrolled to.
    prevW = window.innerWidth;
    prevPitH = pit.clientHeight;
    renderer.resize(window.innerWidth, window.innerHeight);
    pourNow();
    drawTune();
    const initialAim = aimLight(lamp, pit, spots, null, false);
    Object.assign(nowRef.current, {
      x: initialAim.x,
      y: initialAim.y,
      r: initialAim.r,
      k: initialAim.k,
    });
    renderer.paint(nowRef.current, lightRef.current.m, bufRef.current, FX_W, FX_H);
    readScroll();

    // Toss the balls once when the pit first scrolls into view (skipped under reduced motion).
    const pitObserver = new IntersectionObserver(
      ([entry], ob) => {
        if (entry?.isIntersecting && !reducedRef.current) {
          ob.disconnect();
          for (const o of bodiesRef.current) {
            o.vy = -500 - 500 * (o.scale % 0.37);
            o.vx = (o.x / Math.max(1, pitSizeRef.current.w) - 0.5) * -260;
          }
          awakeRef.current = true;
          calmRef.current.count = 0;
          wake();
        }
      },
      { threshold: 0.45 },
    );
    pitObserver.observe(pit);

    window.addEventListener("pointermove", onPointerMove, { passive: true });
    document.addEventListener("visibilitychange", onVisibility);
    window.addEventListener("scroll", readScroll, { passive: true });
    window.addEventListener("resize", onResize);
    stillMq.addEventListener("change", onMotionChange);

    return () => {
      if (raf) cancelAnimationFrame(raf);
      pitObserver.disconnect();
      window.removeEventListener("pointermove", onPointerMove);
      document.removeEventListener("visibilitychange", onVisibility);
      window.removeEventListener("scroll", readScroll);
      window.removeEventListener("resize", onResize);
      stillMq.removeEventListener("change", onMotionChange);
      renderer.dispose();
      rendererRef.current = null;
    };
  }, [applyLight, drawTune, placeOrbs]);

  const handleBindOrb = useCallback((index: number, el: HTMLButtonElement | null) => {
    orbButtonsRef.current[index] = el;
  }, []);

  const handleOrbPointerDown = useCallback(
    (index: number, e: React.PointerEvent<HTMLButtonElement>) => {
      if (e.button !== 0 || reducedRef.current) return;
      const pit = pitRef.current;
      const orb = bodiesRef.current[index];
      if (!pit || !orb) return;
      const b = pit.getBoundingClientRect();
      heldRef.current = {
        orb,
        dx: e.clientX - b.left - orb.x,
        dy: e.clientY - b.top - orb.y,
        x: orb.x,
        y: orb.y,
        sx: e.clientX,
        sy: e.clientY,
        moved: 0,
      };
      if (e.pointerType !== "touch") {
        e.currentTarget.setPointerCapture(e.pointerId);
        awakeRef.current = true;
        calmRef.current.count = 0;
        wakeRef.current();
      }
    },
    [],
  );

  const handleOrbPointerMove = useCallback(
    (index: number, e: React.PointerEvent<HTMLButtonElement>) => {
      const held = heldRef.current;
      const pit = pitRef.current;
      const orb = bodiesRef.current[index];
      if (!held || !pit || held.orb !== orb) return;
      const dxTotal = Math.abs(e.clientX - held.sx);
      const dyTotal = Math.abs(e.clientY - held.sy);
      // Let vertical touch swipes scroll the page; capture only deliberate horizontal drags.
      if (e.pointerType === "touch" && !e.currentTarget.hasPointerCapture(e.pointerId)) {
        if (dxTotal > 8 && dxTotal > dyTotal * 1.2) {
          try {
            e.currentTarget.setPointerCapture(e.pointerId);
          } catch {
            heldRef.current = null;
            return;
          }
        } else {
          return;
        }
      }
      const b = pit.getBoundingClientRect();
      held.x = e.clientX - b.left - held.dx;
      held.y = e.clientY - b.top - held.dy;
      held.moved = Math.max(held.moved, Math.hypot(dxTotal, dyTotal));
      awakeRef.current = true;
      calmRef.current.count = 0;
      wakeRef.current();
    },
    [],
  );

  const handleOrbPointerUp = useCallback((index: number) => {
    const held = heldRef.current;
    const orb = bodiesRef.current[index];
    if (held && held.orb === orb) {
      orb.threw = held.moved > 6;
      heldRef.current = null;
    }
  }, []);

  const handleOrbPointerCancel = useCallback(() => {
    heldRef.current = null;
  }, []);

  const handleOrbSelect = useCallback(
    (orbDef: OrbDef) => {
      const idx = ORBS.findIndex((o) => o.id === orbDef.id);
      const body = bodiesRef.current[idx];
      if (body?.threw) {
        body.threw = false;
        return;
      }
      pickedRef.current = body ?? null;
      if (orbDef.k !== undefined) {
        setUserLight({ m: "white", k: orbDef.k });
      } else if (orbDef.h !== undefined) {
        setUserLight({ m: "color", h: orbDef.h });
      }
    },
    [setUserLight],
  );

  const handleTuning = useCallback((index: 0 | 1 | 2, value: number) => {
    const clamped = clamp(value, TUNING_MIN, TUNING_MAX);
    gainRef.current[index] = clamped / 100;
    setGains((prev) => {
      const next: [number, number, number] = [prev[0], prev[1], prev[2]];
      next[index] = clamped;
      return next;
    });
    wakeRef.current();
  }, []);

  const handleTuningReset = useCallback(() => {
    gainRef.current = [1, 1, 1];
    setGains([100, 100, 100]);
    inputRefs.current[0]?.focus({ preventScroll: true });
    wakeRef.current();
  }, []);

  const handleDockMode = useCallback(
    (mode: LightMode) => {
      pickedRef.current = null;
      setUserLight({ m: mode });
    },
    [setUserLight],
  );

  const handleDockKelvin = useCallback(
    (k: number) => {
      pickedRef.current = null;
      setUserLight({ k });
    },
    [setUserLight],
  );

  const handleDockHue = useCallback(
    (h: number) => {
      pickedRef.current = null;
      setUserLight({ h });
    },
    [setUserLight],
  );

  const handleDockFx = useCallback(
    (fx: number) => {
      setUserLight({ fx });
    },
    [setUserLight],
  );

  const handleTilePick = useCallback(
    (fx: number) => {
      setUserLight({ m: "fx", fx });
    },
    [setUserLight],
  );

  return (
    <div className="front-root">
      <div className="fp-sky-css" ref={skyCssRef} aria-hidden="true" />
      <canvas id="sky" className="fp-sky" ref={skyRef} aria-hidden="true" />

      <header className={headerOn ? "fp-header fp-pad on" : "fp-header fp-pad"}>
        <a className="fp-brand" href="#top" aria-label="canvas-rgb home">
          <BrandWordmark />
        </a>
        <nav className="fp-nav" aria-label="Main">
          <a href="#whites">Lights</a>
          <a href="#open">Features</a>
          <a href={DOCS}>Docs</a>
          <a href="#get">Download</a>
        </nav>
      </header>

      <main>
        <section id="top" className="fp-top fp-pad">
          <HeroWordmark lampRef={lampRef} />
          <div className="fp-below">
            <div>
              <h1>
                <span className="fp-vh">canvas-rgb. </span>Your lights, however you want them.
              </h1>
              <p>A free Windows 11 app for your PC&apos;s lights, fans, mouse and controller.</p>
            </div>
            <div className="fp-row">
              <a className="fp-btn go" href={downloadUrl}>
                {`Download ${version}`}
              </a>
              <a className="fp-btn" href={REPO}>
                Source
              </a>
            </div>
          </div>
        </section>

        <BallPit
          pitRef={pitRef}
          light={light}
          hydrated={hydrated}
          onSelect={handleOrbSelect}
          onBindButton={handleBindOrb}
          onPointerDownOrb={handleOrbPointerDown}
          onPointerMoveOrb={handleOrbPointerMove}
          onPointerUpOrb={handleOrbPointerUp}
          onPointerCancelOrb={handleOrbPointerCancel}
        />

        <Story storyRef={storyRef} activeStep={storyStep} />

        <section id="open" ref={openRef} className="fp-pad fp-sec">
          <h2>Everything is free</h2>
          <p className="fp-lead">No paid version, no account, no ads.</p>
          <div className="fp-free">
            <div>
              <div>
                <h3>Fan curves</h3>
                <p>
                  Up to eight points for each fan, saved as profiles. Fan control works on
                  motherboards with the NCT6687D chip so far.
                </p>
              </div>
              <FanCurve />
            </div>

            <div>
              <div>
                <h3>Color tuning</h3>
                <p>
                  Set red, green and blue for each device so their whites match. These sliders tune
                  the page.
                </p>
              </div>
              <Tuning
                tuneRef={tuneRef}
                trackRefs={trackRefs}
                fillRefs={fillRefs}
                haloRefs={haloRefs}
                knobRefs={knobRefs}
                outputRefs={outputRefs}
                inputRefs={inputRefs}
                gains={gains}
                onChange={handleTuning}
                onReset={handleTuningReset}
              />
            </div>

            <div>
              <div>
                <h3>API and command line</h3>
                <p>Anything you can do in the app, you can script.</p>
              </div>
              <pre>
                <i># every light it found</i>
                {"\n"}canvas-rgb devices list --json{"\n"}
                <i># check an effect you wrote, then keep it</i>
                {"\n"}canvas-rgb effects check mine.html{"\n"}canvas-rgb effects import mine.html
              </pre>
            </div>

            <div>
              <div>
                <h3>Custom effects</h3>
                <p>
                  An effect is one HTML file. Write one from scratch, or start from one of these.
                </p>
              </div>
              <EffectTiles activeFx={light.m === "fx" ? light.fx : null} onPick={handleTilePick} />
            </div>
          </div>
        </section>

        <section id="editor" className="fp-sec fp-top0 fp-editor">
          <div className="fp-pad">
            <h2>The editor</h2>
            <p className="fp-lead">Group your lights and pick an effect for each group.</p>
          </div>
          <div className="fp-shot">
            <img
              src={`${BASE}/shots/layout-dark.webp`}
              width={1440}
              height={900}
              alt="The canvas-rgb editor with a scene called Desk: four groups of lights, each with its own effect and brightness"
              loading="lazy"
              decoding="async"
            />
          </div>
        </section>

        <section className="fp-pad fp-sec fp-top0">
          <div className="fp-facts">
            <div>
              <div className="fp-n">55 MB</div>
              <p>
                of RAM with lights, fans, mouse and controller all running. The editor adds about
                360 MB while it&apos;s open. Measured on 0.1.0 with a Ryzen 7 7800X3D.
              </p>
            </div>
            <div>
              <h3>Attack Shark X6</h3>
              <p>DPI stages, polling rate, lighting and sleep.</p>
              <h3>8BitDo Ultimate 2</h3>
              <p className="fp-last">
                Paddles, sticks and triggers, over the receiver or a cable.
              </p>
            </div>
          </div>
        </section>

        <section id="get" ref={getRef} className="fp-pad fp-sec fp-top0 fp-get">
          <h2>Get canvas-rgb</h2>
          {installSlot}
        </section>

        <ThanksList />
      </main>

      <footer className="fp-footer fp-pad">
        <a className="fp-brand" href="#top" aria-label="Back to the top">
          <BrandWordmark />
        </a>
        <a href={DOCS}>Docs</a>
        <a href={`${BASE}/code-signing`}>Code signing policy</a>
        <a href={THANKS_DOC}>Thanks</a>
        <span>Built by Luke.</span>
      </footer>

      <Dock
        light={light}
        announce={announce}
        onMode={handleDockMode}
        onKelvin={handleDockKelvin}
        onHue={handleDockHue}
        onFx={handleDockFx}
      />
    </div>
  );
}
