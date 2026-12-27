"use client";

import { EFFECTS } from "../../lib/front/effects";
import { kelvinName, type LightMode, type LightState } from "../../lib/front/light";

const MODES: Array<{ mode: LightMode; label: string }> = [
  { mode: "white", label: "White" },
  { mode: "color", label: "Color" },
  { mode: "fx", label: "Effect" },
];

export function Dock({
  light,
  announce,
  onMode,
  onKelvin,
  onHue,
  onFx,
}: {
  light: LightState;
  announce: boolean;
  onMode: (mode: LightMode) => void;
  onKelvin: (kelvin: number) => void;
  onHue: (hue: number) => void;
  onFx: (index: number) => void;
}) {
  const modeIndex = Math.max(0, MODES.findIndex((m) => m.mode === light.m));
  const fxName = EFFECTS[light.fx]?.name ?? EFFECTS[0]!.name;

  return (
    <div id="dock" className="fp-dock" role="group" aria-label="The light on this page">
      <div
        id="seg"
        className="fp-seg"
        style={{ ["--i" as string]: modeIndex }}
      >
        <i aria-hidden="true" />
        {MODES.map(({ mode, label }) => (
          <button
            key={mode}
            type="button"
            data-m={mode}
            aria-pressed={light.m === mode}
            onClick={() => onMode(mode)}
          >
            {label}
          </button>
        ))}
      </div>
      <div className="fp-ctl">
        <input
          id="kel"
          className="fp-kel"
          type="range"
          min={1800}
          max={6500}
          step={50}
          value={light.k}
          aria-label="Kind of white"
          hidden={modeIndex !== 0}
          onChange={(e) => onKelvin(Number(e.target.value))}
        />
        <input
          id="hue"
          className="fp-hue"
          type="range"
          min={0}
          max={100}
          value={light.h}
          aria-label="Color"
          hidden={modeIndex !== 1}
          onChange={(e) => onHue(Number(e.target.value))}
        />
        <input
          id="fxs"
          type="range"
          min={0}
          max={EFFECTS.length - 1}
          value={light.fx}
          aria-label="Effect"
          hidden={modeIndex !== 2}
          onChange={(e) => onFx(Number(e.target.value))}
        />
        <output id="say" aria-live={announce ? "polite" : "off"}>
          {modeIndex === 0 ? (
            <>
              <b>{kelvinName(light.k)}</b> {light.k} K
            </>
          ) : modeIndex === 1 ? (
            <b>Color</b>
          ) : (
            <b>{fxName}</b>
          )}
        </output>
      </div>
    </div>
  );
}
