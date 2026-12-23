// The Details of one light (#715): its name, how it is laid out, which way it runs and where it
// starts. Every change goes straight to the lights route and the list is read back, so two windows
// never disagree about a light. The write itself is the page's, which keeps a failure after the
// panel closes.

import { useState } from "react";

import { ErrorState } from "@/components/ErrorState";
import { KindIcon } from "@/components/KindIcon";
import { LedOrderControl } from "@/components/LedOrderControl";
import { NameField } from "@/components/NameField";
import { ShapePicker, shapesFor } from "@/components/ShapePicker";
import { Segmented, type SegOption } from "@/components/Segmented";
import { Toggle } from "@/components/Toggle";
import type { Failure } from "@/lib/errors";
import { directionPatch, effectiveFirstLed, noBlinkReason } from "@/lib/ledOrder";
import type { Arrangement } from "@/proto/Arrangement";
import type { ChainPartKind } from "@/proto/ChainPartKind";
import type { LightPatch } from "@/proto/LightPatch";
import type { LightView } from "@/proto/LightView";
import type { ZoneInfo } from "@/proto/ZoneInfo";
import s from "@/views/devices/devices.module.css";

/** What a device on a header is, in the words on the key and the mark beside them. */
const KINDS: SegOption<ChainPartKind>[] = [
  { value: "fan", label: "Fan", icon: <KindIcon kind={null} fan size={14} aria-hidden="true" /> },
  { value: "strip", label: "Strip", icon: <KindIcon kind="led_strip" size={14} aria-hidden="true" /> },
  { value: "other", label: "Other" },
];

/** A light from before 0.15.0 has no kind: its own shape is the closest true answer. */
const SHAPES: SegOption<"strip" | "ring">[] = [
  { value: "strip", label: "Strip" },
  { value: "ring", label: "Ring" },
];

/** True when the write landed. */
export type PatchLight = (lightId: string, body: LightPatch) => Promise<boolean>;

export function LightDetails({
  view,
  zone,
  part = false,
  title,
  error,
  patch,
  onFirstLed,
  onBlinkFirst,
  onClose,
}: {
  view: LightView;
  zone: ZoneInfo;
  /** A device on a header: what it is stands where a light's layout does. */
  part?: boolean;
  /** The row's title: what the name field shows while the light has no name of its own. */
  title: string;
  /** The last failed edit of this light. */
  error: Failure | null;
  patch: PatchLight;
  /** LED 1 moved: the page writes it, records it for Undo and flashes it. */
  onFirstLed: (led: number, before: number) => void;
  onBlinkFirst: (led: number) => void;
  /** Escape in the name field, with nothing typed, closes the panel like anywhere else in it. */
  onClose: () => void;
}) {
  const light = view.light;
  const shownName = light.name ?? title;
  const [typed, setTyped] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // A key paints its pressed value at once, before the write and the list read that confirm it
  // (FB8): the echo holds until the answer lands, and a failed write puts the old value back.
  const [pressedTurn, setPressedTurn] = useState<boolean | null>(null);
  const [pressedShape, setPressedShape] = useState<Arrangement | null>(null);
  const reversed = pressedTurn ?? light.reversed;
  const first = effectiveFirstLed(light.first_led, reversed, view.led_count);
  const shapes = part ? [] : shapesFor(zone.kind.type);
  // One LED has no order to re-index and no direction to reverse: neither control has a job there.
  const orderable = view.led_count > 1 && zone.kind.type !== "single";
  const ring = light.arrangement === "ring";

  const write = async (body: LightPatch) => {
    setBusy(true);
    await patch(light.id, body);
    setBusy(false);
  };
  const commitName = () => {
    if (typed === null) return;
    const next = typed.trim();
    if (next === shownName) return setTyped(null);
    // The field keeps the typed name until the list has it; a failure puts the old one back.
    void write({ name: next || null }).then(() => setTyped(null));
  };

  return (
    <>
      <div className={s.block} data-testid="light-row" data-busy={busy ? "true" : undefined}>
        <div className={s.field}>
          <NameField
            value={typed ?? shownName}
            label={`Name for ${view.label}`}
            caption="Name"
            maxLength={40}
            autoFocus={false}
            disabled={busy}
            onChange={setTyped}
            onEnter={commitName}
            onBlur={commitName}
            onEscape={() => {
              if (typed === null) onClose();
              else setTyped(null);
            }}
          />
        </div>
        {shapes.length > 0 && (
          <div className={s.line} data-testid="light-shape">
            <span>Laid out as</span>
            <ShapePicker
              label={`What ${view.label} is`}
              value={pressedShape ?? light.arrangement}
              shapes={shapes}
              disabled={busy}
              onChange={(next) => {
                setPressedShape(next);
                void write({ arrangement: next }).finally(() => setPressedShape(null));
              }}
            />
          </div>
        )}
        {part && (
          <div className={s.line}>
            <span>What it is</span>
            {light.kind ? (
              <Segmented
                options={KINDS}
                value={light.kind}
                label={`What ${view.label} is`}
                disabled={busy}
                onChange={(kind) => void write({ kind })}
              />
            ) : (
              <Segmented
                options={SHAPES}
                value={ring ? "ring" : "strip"}
                label={`What ${view.label} is`}
                disabled={busy}
                onChange={(arrangement) => void write({ arrangement })}
              />
            )}
          </div>
        )}
        {(orderable || part) && (
          <div className={s.line}>
            <span>Runs the other way</span>
            <Toggle
              label={part ? `Runs the other way, ${view.label}` : "Runs the other way"}
              checked={reversed}
              disabled={busy}
              onChange={(next) => {
                setPressedTurn(next);
                void write(directionPatch(next, light.first_led, reversed, view.led_count)).finally(() =>
                  setPressedTurn(null),
                );
              }}
            />
          </div>
        )}
        {(light.copies ?? 1) > 1 && <p>They all show the same. You cannot set one on its own.</p>}
        {error && <ErrorState compact error={error} />}
      </div>

      {orderable && (
        <div className={s.block} data-testid="light-led-order">
          <h3>Where the light starts</h3>
          <LedOrderControl
            panel
            ledCount={view.led_count}
            firstLed={first}
            reversed={reversed}
            ring={ring}
            label={`LED order of ${view.label}`}
            onFirstLed={(led) => onFirstLed(led, first)}
            onIdentify={() => onBlinkFirst(first)}
            identifyOff={noBlinkReason(light.device_id) !== null}
          />
          <p>
            Drag the {ring ? "ring" : "marker"}, or use the arrows, until LED 1 is where the light should begin.
          </p>
        </div>
      )}
    </>
  );
}
