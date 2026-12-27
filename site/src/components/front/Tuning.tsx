"use client";

import { useEffect, useState } from "react";
import { TUNING_CHANNELS, TUNING_MAX, TUNING_MIN, TUNING_STEP } from "../../lib/front/tuning";

export function Tuning({
  tuneRef,
  trackRefs,
  fillRefs,
  haloRefs,
  knobRefs,
  outputRefs,
  inputRefs,
  gains,
  onChange,
  onReset,
}: {
  tuneRef: React.RefObject<HTMLDivElement | null>;
  trackRefs: React.RefObject<Array<HTMLSpanElement | null>>;
  fillRefs: React.RefObject<Array<HTMLElement | null>>;
  haloRefs: React.RefObject<Array<HTMLElement | null>>;
  knobRefs: React.RefObject<Array<HTMLElement | null>>;
  outputRefs: React.RefObject<Array<HTMLOutputElement | null>>;
  inputRefs: React.RefObject<Array<HTMLInputElement | null>>;
  gains: [number, number, number];
  onChange: (index: 0 | 1 | 2, value: number) => void;
  onReset: () => void;
}) {
  const [grabIndex, setGrabIndex] = useState(-1);
  const isDefault = gains.every((g) => g === TUNING_MAX);

  useEffect(() => {
    if (grabIndex < 0) return;
    const clear = () => setGrabIndex(-1);
    window.addEventListener("pointerup", clear);
    window.addEventListener("pointercancel", clear);
    return () => {
      window.removeEventListener("pointerup", clear);
      window.removeEventListener("pointercancel", clear);
    };
  }, [grabIndex]);

  return (
    <div id="tune" ref={tuneRef} className="fp-tune">
      <div className="fp-swatch" aria-hidden="true">
        <span>Before</span>
        <span>After</span>
      </div>
      {TUNING_CHANNELS.map(({ index, label, id, hue }) => (
        <label key={id} className="fp-sl" htmlFor={id}>
          <span>{label}</span>
          <span
            ref={(el) => {
              trackRefs.current[index] = el;
            }}
            className={grabIndex === index ? "fp-tr grab" : "fp-tr"}
            style={{ ["--h" as string]: hue }}
            onPointerDown={() => setGrabIndex(index)}
            onPointerUp={() => setGrabIndex(-1)}
            onPointerCancel={() => setGrabIndex(-1)}
          >
            <input
              ref={(el) => {
                inputRefs.current[index] = el;
              }}
              id={id}
              type="range"
              min={TUNING_MIN}
              max={TUNING_MAX}
              step={TUNING_STEP}
              value={gains[index]}
              aria-valuetext={`${Math.round(gains[index])}%`}
              onChange={(e) => onChange(index, Number(e.target.value))}
            />
            <i className="fp-bed" aria-hidden="true" />
            <i
              ref={(el) => {
                fillRefs.current[index] = el;
              }}
              className="fp-fill"
              style={{ width: "calc(100% - 14px)" }}
              aria-hidden="true"
            />
            <i
              ref={(el) => {
                haloRefs.current[index] = el;
              }}
              className="fp-halo"
              style={{ left: "calc(100% - 14px)" }}
              aria-hidden="true"
            />
            <i
              ref={(el) => {
                knobRefs.current[index] = el;
              }}
              className="fp-k"
              style={{ left: "calc(100% - 14px)" }}
              aria-hidden="true"
            />
          </span>
          <output
            ref={(el) => {
              outputRefs.current[index] = el;
            }}
            htmlFor={id}
          >
            {Math.round(gains[index])}%
          </output>
        </label>
      ))}
      <button
        type="button"
        id="same"
        className="fp-same"
        disabled={isDefault}
        onClick={onReset}
      >
        Reset
      </button>
    </div>
  );
}
