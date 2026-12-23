// A light drawn as its LEDs in its well (#715): lamps for a short run, a segmented bar for a long
// one, a ring with its word, a grid for a matrix. Unlit when the app cannot light it.

import type { ReactElement } from "react";

import { ledWord } from "@/lib/format";
import type { ZoneInfo } from "@/proto/ZoneInfo";
import s from "@/views/devices/devices.module.css";

/** The longest run drawn one lamp per LED; a longer one is a bar. */
const LAMPS = 24;

function Ring() {
  const dots: ReactElement[] = [];
  for (let i = 0; i < 12; i++) {
    const a = (i / 12) * Math.PI * 2 - Math.PI / 2;
    dots.push(<circle key={i} cx={12 + Math.cos(a) * 9.8} cy={12 + Math.sin(a) * 9.8} r={2.2} fill="currentColor" />);
  }
  return (
    <svg width="24" height="24" viewBox="0 0 24 24" aria-hidden="true">
      {dots}
    </svg>
  );
}

function Matrix({ kind }: { kind: Extract<ZoneInfo["kind"], { type: "matrix" }> }) {
  const { width: cols, height: rows, map } = kind;
  const cells: ReactElement[] = [];
  for (let r = 0; r < rows; r++) {
    for (let c = 0; c < cols; c++) {
      const on = map[r * cols + c] !== null && map[r * cols + c] !== undefined;
      cells.push(
        <circle key={`${r}-${c}`} cx={c + 0.5} cy={r + 0.5} r={on ? 0.36 : 0.12} fill="currentColor" opacity={on ? 1 : 0.35} />,
      );
    }
  }
  return (
    <svg className={s.matrix} viewBox={`0 0 ${cols} ${rows}`} preserveAspectRatio="xMinYMid meet" aria-hidden="true">
      {cells}
    </svg>
  );
}

export function LampWindow({
  zone,
  leds,
  ring = false,
  lit = true,
  empty = false,
  pulse = false,
}: {
  zone: ZoneInfo;
  /** The LEDs the row counts; 0 is a size nobody knows yet. */
  leds: number;
  ring?: boolean;
  lit?: boolean;
  /** Nothing is plugged into the header. */
  empty?: boolean;
  /** A Blink is running. */
  pulse?: boolean;
}) {
  const on = lit && !empty && leds > 0;
  const shape =
    zone.kind.type === "matrix" && !empty ? "matrix" : ring && leds > 1 ? "ring" : leds > 0 && leds <= LAMPS && !empty ? "run" : "bar";
  const size = empty ? "nothing plugged in" : leds === 0 ? "size unknown" : `${leds} ${ledWord(leds)}`;
  return (
    <span
      className={s.lamps}
      data-unlit={!on || undefined}
      data-shape={shape}
      data-pulse={pulse || undefined}
      role="img"
      aria-label={`${zone.name}: ${size}${shape === "ring" ? ", ring" : ""}`}
    >
      {zone.kind.type === "matrix" && shape === "matrix" ? (
        <Matrix kind={zone.kind} />
      ) : shape === "ring" ? (
        <>
          <Ring />
          <span className={s.shapeWord}>ring</span>
        </>
      ) : shape === "bar" ? (
        <span className={s.bar} />
      ) : (
        <span className={s.run} style={{ maxWidth: leds * 18 }}>
          {Array.from({ length: leds }, (_, i) => (
            <i key={i} />
          ))}
        </span>
      )}
    </span>
  );
}
