"use client";

import { ORBS, type OrbDef } from "../../lib/front/balls";
import type { LightState } from "../../lib/front/light";

export function BallPit({
  pitRef,
  light,
  hydrated,
  onSelect,
  onBindButton,
  onPointerDownOrb,
  onPointerMoveOrb,
  onPointerUpOrb,
  onPointerCancelOrb,
}: {
  pitRef: React.RefObject<HTMLDivElement | null>;
  light: LightState;
  hydrated: boolean;
  onSelect: (orb: OrbDef) => void;
  onBindButton: (index: number, el: HTMLButtonElement | null) => void;
  onPointerDownOrb: (index: number, e: React.PointerEvent<HTMLButtonElement>) => void;
  onPointerMoveOrb: (index: number, e: React.PointerEvent<HTMLButtonElement>) => void;
  onPointerUpOrb: (index: number) => void;
  onPointerCancelOrb: () => void;
}) {
  return (
    <section id="whites" className="fp-sec fp-whites">
      <div className="fp-pad">
        <h2>From candlelight to cool white</h2>
        <p className="fp-lead">
          Set the exact temperature, or use any color. Click one to try it on this page.
        </p>
      </div>
      <div
        id="pit"
        ref={pitRef}
        className={hydrated ? "fp-pit fp-pit-js" : "fp-pit"}
        role="group"
        aria-label="Whites and colors for the light on this page"
      >
        {ORBS.map((orb, index) => {
          const pressed =
            light.m === "white"
              ? orb.k !== undefined && orb.k === light.k
              : light.m === "color" && orb.h !== undefined && orb.h === light.h;
          return (
            <button
              key={orb.id}
              type="button"
              ref={(el) => onBindButton(index, el)}
              className={orb.label ? "fp-orb-white" : "fp-orb-color"}
              style={{ background: orb.css }}
              aria-label={orb.ariaLabel}
              aria-pressed={pressed}
              onPointerDown={(e) => onPointerDownOrb(index, e)}
              onPointerMove={(e) => onPointerMoveOrb(index, e)}
              onPointerUp={() => onPointerUpOrb(index)}
              onPointerCancel={onPointerCancelOrb}
              onClick={() => onSelect(orb)}
            >
              {orb.label ? (
                <>
                  {orb.label}
                  <small>{orb.k} K</small>
                </>
              ) : null}
            </button>
          );
        })}
      </div>
    </section>
  );
}
