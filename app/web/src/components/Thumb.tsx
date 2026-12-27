"use client";

import { useEffect, useMemo, useRef, useState } from "react";
import { loadThumb, type Thumb as ThumbData } from "@/lib/thumbs";
import { useLoadDelay } from "@/lib/loadDelay";
import { stillFrame, STILL_WORDS } from "@/lib/still";
import { useDocumentVisible } from "@/lib/motion";
import { useMotionOff } from "@/components/Motion";
import { CanvasSkeleton } from "@/components/Skeleton";
import { ThumbFailed, ThumbPending, useThumbWaitWord } from "@/components/ThumbState";
import { PatternTile } from "@/views/effects/PatternTile";
import { useSnap } from "@/lib/store";
import { DotsNine } from "@phosphor-icons/react";
import s from "@/components/ThumbState.module.css";

export type ThumbSize = "sm" | "md" | "lg";

/** The loop the daemon's thumbnails run on. */
const FPS = 12;

/**
 * A looping effect thumbnail, drawn on a small canvas and scaled up with pixelated rendering.
 *
 * It fetches its picture as soon as it is on the page: the gallery shows its whole library,
 * and a tile that scrolls into view already has its picture. (It used to wait for the tile to
 * scroll into view, which left the last row of the grid showing placeholders whenever the
 * row sat at the bottom edge of the window.)
 *
 * It runs the loop only while it is worth running: the pointer is on it, it has the keyboard
 * focus, or it is the effect that is selected (`live`). A gallery of twelve tiles therefore
 * runs one loop, not twelve, and the frame rate of the page is the frame rate of the page.
 *
 * Under reduced motion - the OS setting or the editor's own switch - it shows the still
 * frame (`stillFrame`) and stops.
 */
export function Thumb({
  id,
  size = "sm",
  label,
  live = false,
}: {
  id: string;
  size?: ThumbSize;
  label: string;
  /** The tile runs its loop all the time, whether or not the pointer is on it. */
  live?: boolean;
}) {
  const wrapRef = useRef<HTMLSpanElement>(null);
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [inView, setInView] = useState(false);
  // The fetch's answer, with the effect it belongs to: a tile reused for another effect reads as
  // still waiting until that effect's own answer arrives (derived, so no reset in an effect).
  const [answer, setAnswer] = useState<{ id: string; thumb: ThumbData | null } | null>(null);
  const thumb = answer?.id === id ? answer.thumb : null;
  // The fetch has answered (with a picture, or with null when it failed): the wait is over.
  const settled = answer?.id === id;
  // The pointer is on the tile, or it has the keyboard focus.
  const [awake, setAwake] = useState(false);
  const docVisible = useDocumentVisible();
  const reduced = useMotionOff();
  // A pattern has no canvas picture, so no site that hands Thumb a pattern id draws the failed
  // face (#936 A-010 sibling fix): the tile draws the pattern's own dots instead.
  const patterns = useSnap((st) => st.patterns);
  const animate = inView && docVisible && !reduced && thumb !== null && (awake || live);
  // The wait's own face appears on the same delay as every other placeholder in the editor:
  // a fast answer never flashes it.
  const waitShown = useLoadDelay(!settled);
  const waitWord = useThumbWaitWord(id, !settled);
  const still = useMemo(() => (thumb ? stillFrame(thumb) : null), [thumb]);
  const stillWord = still ? STILL_WORDS[still.kind] : null;
  // The picture's state is part of its name, so a reader hears it with the card it is on. No live
  // region: a gallery of tiles would otherwise announce every one of them.
  const state = !settled ? waitWord : thumb ? stillWord : "Could not load";

  // In view or not: observed once per tile.
  useEffect(() => {
    const el = wrapRef.current;
    if (!el) return;
    const io = new IntersectionObserver(
      (entries) => {
        for (const e of entries) setInView(e.isIntersecting);
      },
      { threshold: 0.01 },
    );
    io.observe(el);
    return () => io.disconnect();
  }, []);

  // Fetch the picture straight away. `loadThumb` keeps one request per effect, so a tile that
  // mounts again does not ask the daemon for a second render.
  useEffect(() => {
    let live = true;
    void loadThumb(id).then((t) => {
      if (!live) return;
      setAnswer({ id, thumb: t });
    });
    return () => {
      live = false;
    };
  }, [id]);

  // Paint: the still frame whenever idle, and the frame sequence while animating.
  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || !thumb || !still) return;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    canvas.width = thumb.w;
    canvas.height = thumb.h;
    const img = ctx.createImageData(thumb.w, thumb.h);
    const px = thumb.w * thumb.h;
    let frame = still.frame;
    const paint = () => {
      const base = frame * px * 3;
      const out = img.data;
      const src = thumb.data;
      for (let i = 0, o = 0; i < px; i++, o += 4) {
        const s = base + i * 3;
        out[o] = src[s] ?? 0;
        out[o + 1] = src[s + 1] ?? 0;
        out[o + 2] = src[s + 2] ?? 0;
        out[o + 3] = 255;
      }
      ctx.putImageData(img, 0, 0);
    };
    paint();
    if (!animate) return;
    const timer = setInterval(() => {
      frame = (frame + 1) % thumb.frames;
      paint();
    }, 1000 / FPS);
    return () => clearInterval(timer);
  }, [thumb, still, animate]);

  if (id.startsWith("pattern:")) {
    const doc = patterns?.find((p) => p.id === id);
    return doc ? (
      <PatternTile pattern={doc} size={size} />
    ) : (
      <span className={`thumb thumb-${size}`} data-pattern="" role="img" aria-label={label}>
        <DotsNine size={18} />
      </span>
    );
  }

  return (
    <span
      ref={wrapRef}
      className={`thumb thumb-${size}`}
      data-loaded={thumb ? "true" : "false"}
      data-failed={settled && !thumb ? "true" : undefined}
      aria-busy={thumb || settled ? undefined : true}
      data-running={animate ? "true" : "false"}
      role="img"
      aria-label={state ? `${label} preview, ${state.toLowerCase()}` : `${label} preview`}
      onPointerEnter={() => setAwake(true)}
      onPointerLeave={() => setAwake(false)}
      onFocus={() => setAwake(true)}
      onBlur={() => setAwake(false)}
    >
      {thumb ? (
        <>
          <canvas ref={canvasRef} aria-hidden="true" />
          {stillWord && (
            <span className={s.still} aria-hidden="true">
              <span className={s.tag}>{stillWord}</span>
            </span>
          )}
        </>
      ) : settled ? (
        // A fetch that failed ends the wait: a still tile that says so, not a skeleton for ever.
        <ThumbFailed />
      ) : (
        <>
          <CanvasSkeleton />
          {waitShown && <ThumbPending word={waitWord} />}
        </>
      )}
    </span>
  );
}
