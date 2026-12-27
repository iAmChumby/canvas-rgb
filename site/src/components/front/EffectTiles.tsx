"use client";

import { useEffect, useRef } from "react";
import { EFFECTS, FX_H, FX_W, drawEffectThumbnail } from "../../lib/front/effects";

export function EffectTiles({
  activeFx,
  onPick,
}: {
  activeFx: number | null;
  onPick: (index: number) => void;
}) {
  const wrapRef = useRef<HTMLDivElement>(null);
  const canvasRefs = useRef<Array<HTMLCanvasElement | null>>([]);
  const drawnRef = useRef(false);

  useEffect(() => {
    const el = wrapRef.current;
    if (!el || drawnRef.current) return;
    const drawAll = () => {
      if (drawnRef.current) return;
      drawnRef.current = true;
      EFFECTS.forEach((_, i) => {
        const cv = canvasRefs.current[i];
        if (cv) void drawEffectThumbnail(cv, i);
      });
    };
    const io = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) {
          io.disconnect();
          drawAll();
        }
      },
      { rootMargin: "200px 0px" },
    );
    io.observe(el);
    return () => io.disconnect();
  }, []);

  return (
    <div id="tiles" ref={wrapRef} className="fp-tiles">
      {EFFECTS.map((fx, i) => (
        <button
          key={fx.id}
          type="button"
          aria-pressed={activeFx === i}
          onClick={() => onPick(i)}
        >
          <canvas
            ref={(el) => {
              canvasRefs.current[i] = el;
            }}
            width={FX_W}
            height={FX_H}
            aria-hidden="true"
          />
          {fx.name}
        </button>
      ))}
    </div>
  );
}
