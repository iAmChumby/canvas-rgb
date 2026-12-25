"use client";

import { useEffect, useMemo, useRef, useState } from "react";
import { useDocumentVisible } from "@/lib/motion";
import { useMotionOff } from "@/components/Motion";
import { useCanvasWait } from "@/components/Skeleton";
import { useThumbWaitWord } from "@/components/ThumbState";
import { stillFrame, STILL_WORDS } from "@/lib/still";
import { onFrame } from "@/lib/preview";
import { useSnap } from "@/lib/store";
import { previewingEffect } from "@/lib/status";
import { loadThumb, blit, type Surface, type Thumb } from "@/lib/thumbs";
import type { PropValue } from "@/proto/PropValue";

/**
 * The preview of one effect, drawn from what the daemon renders and nothing else.
 *
 * - The running effect shows the daemon's live preview feed (the WebSocket frames), so a
 *   property change appears the moment the daemon applies it.
 * - Any other effect shows its daemon-rendered thumbnail: a loop at the effect's default
 *   properties, because the daemon renders only the running effect with live properties.
 *
 * It holds no per-effect code. Each effect declares its properties once; the daemon draws it.
 */

export type PreviewValues = { [key: string]: PropValue };

/** The loop the daemon's thumbnails run on. */
const THUMB_FPS = 12;

/**
 * The preview of one effect. `label` names the picture for a screen reader ("Preview of Aurora").
 * `note` draws a short visible note while the daemon's thumbnail is on its way, when it will not
 * come, and when the picture is dark or one colour: the detail pane, where the canvas has the
 * frame to itself and nothing else can say so.
 */
export function EffectPreview({ id, className, label = "Effect preview", note = false }: { id: string; className?: string; label?: string; note?: boolean }) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  // The daemon says which effect its preview frames belong to; never assume the first listed one
  // when that effect failed and the preview moved on to another group's effect.
  const activeId = useSnap((s) => previewingEffect(s.status));
  const live = activeId === id;
  const [thumb, setThumb] = useState<{ id: string; data: Thumb } | null>(null);
  // The id whose first live frame has been drawn, for a running effect whose thumbnail is late.
  const [framed, setFramed] = useState<string | null>(null);
  const motionOff = useMotionOff();
  const visible = useDocumentVisible();
  // The thumbnail fetch answered with nothing (`loadThumb` resolves null when it fails).
  const [missed, setMissed] = useState<string | null>(null);
  const loaded = (thumb !== null && thumb.id === id) || framed === id;
  const wait = useCanvasWait(loaded, !loaded && missed === id && !live);

  const waitWord = useThumbWaitWord(id, wait === "shown" || wait === "held");
  const still = useMemo(() => (thumb && thumb.id === id ? stillFrame(thumb.data) : null), [thumb, id]);
  const state =
    wait === "shown" ? waitWord : wait === "failed" ? "Could not load" : framed === id || !still ? null : STILL_WORDS[still.kind];

  // The thumbnail: fetched once per effect (loadThumb keeps the cache).
  useEffect(() => {
    let current = true;
    void loadThumb(id, { first: true }).then((t) => {
      if (!current) return;
      if (t) setThumb({ id, data: t });
      else setMissed(id);
    });
    return () => {
      current = false;
    };
  }, [id]);

  // Paint. The thumbnail loop runs until the first live frame arrives (or for good, when the
  // effect is not the running one); a live frame takes over and stops the loop.
  useEffect(() => {
    const canvas = canvasRef.current;
    const ctx = canvas?.getContext("2d");
    if (!canvas || !ctx) return;
    const surface: Surface = { ctx, canvas, img: null };
    let timer: ReturnType<typeof setInterval> | null = null;
    let off: (() => void) | null = null;
    let ended = false;

    const stopThumb = () => {
      if (timer) clearInterval(timer);
      timer = null;
    };
    const endLive = () => {
      ended = true;
      if (off) off();
      off = null;
    };

    if (thumb && thumb.id === id && still) {
      const t = thumb.data;
      const bytes = t.w * t.h * 3;
      let frame = still.frame;
      const draw = () => blit(surface, t.data, frame * bytes, t.w, t.h);
      draw();
      if (visible && !motionOff) {
        timer = setInterval(() => {
          frame = (frame + 1) % t.frames;
          draw();
        }, 1000 / THUMB_FPS);
      }
    }

    if (live && visible) {
      off = onFrame((f) => {
        if (ended) return;
        stopThumb();
        blit(surface, f.rgb, 0, f.width, f.height);
        setFramed(id);
        // Reduced motion: one live frame, then stillness.
        if (motionOff) queueMicrotask(endLive);
      });
      if (ended) off = null;
    }

    return () => {
      stopThumb();
      endLive();
    };
  }, [id, live, thumb, still, motionOff, visible]);

  return (
    <>
      <canvas
        ref={canvasRef}
        className={className ? `preview-canvas ${className}` : "preview-canvas"}
        data-wait={wait}
        role="img"
        aria-label={state ? `${label}, ${state.toLowerCase()}` : label}
        aria-busy={loaded || wait === "failed" ? undefined : true}
      />
      {note && state && (
        <span className="effect-preview-note" aria-hidden="true">
          {state}
        </span>
      )}
    </>
  );
}
