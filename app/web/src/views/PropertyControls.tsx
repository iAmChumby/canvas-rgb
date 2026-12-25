"use client";

import type { CSSProperties } from "react";
import { AngleDial } from "@/components/AngleDial";
import { ColorField } from "@/components/ColorField";
import type { ColorSwatch } from "@/components/ColorPicker";
import { FigureField } from "@/components/FigureField";
import { HueRing } from "@/components/HueRing";
import { NumberField } from "@/components/NumberField";
import { Segmented } from "@/components/Segmented";
import { Select } from "@/components/Select";
import { Slider } from "@/components/Slider";
import { Toggle } from "@/components/Toggle";
import { UnreadValue } from "@/components/UnreadValue";
import { parseHex } from "@/lib/color";
import { known } from "@/lib/peripherals";
import type { PropertySchema } from "@/proto/PropertySchema";
import type { PropValue } from "@/proto/PropValue";
import type { PropKind } from "@/proto/PropKind";

export type Values = { [key: string]: PropValue };

/** Decimal places a step needs: 1 -> 0, 0.5 -> 1, 0.1 -> 1. */
function decimalsOf(step: number): number {
  const s = String(step);
  const dot = s.indexOf(".");
  return dot < 0 ? 0 : Math.min(2, s.length - dot - 1);
}

/**
 * Renders an effect's controls from its PropertySchema alone. There is no per-effect component
 * anywhere in the editor: a colour is a ColorField, a number a Slider plus NumberField, a bool a
 * Toggle, a choice a Segmented (up to four options) or Select, a hue a HueRing plus degrees.
 *
 * `readOnly` names the keys the device cannot be asked to change: they are shown as the values
 * they hold, not as controls. `disabled` holds every control back (the daemon may not write).
 *
 * `fromDevice` says the values are what a device reported (a peripheral), not what the user chose
 * (an effect, where an unset key rightly means its default). A key the read did not carry is then
 * drawn as not read, with no control, instead of as the schema's default (#276).
 */
export function PropertyControls({
  schema,
  values,
  onChange,
  readOnly,
  disabled,
  busy,
  optionLabel,
  fromDevice,
  readouts,
}: {
  schema: PropertySchema;
  values: Values;
  onChange: (key: string, value: PropValue) => void;
  readOnly?: string[];
  disabled?: boolean;
  /**
   * The controls are held for a moment, not refused for good (#918 A-122): presses and keys are
   * ignored and said through `aria-disabled`, but nothing is natively disabled on a control type
   * that can hold it through the `busy` path, so keyboard focus is never dropped by the hold.
   * The caller's change handler is the backstop for the control kinds that only take `disabled`.
   */
  busy?: boolean;
  /** The words for a Choice option's id, when the ids are not words (peripherals). */
  optionLabel?: (id: string) => string;
  fromDevice?: boolean;
  /** A number is drawn as the slider's readout, which opens its field on a click (#257). */
  readouts?: boolean;
}) {
  return (
    <div className="prop-list">
      {schema.properties.map((def) => {
        const held = fromDevice ? fits(def.kind, known(values, def.key)) : (values[def.key] ?? defaultFor(def.kind));
        const value = held ?? defaultFor(def.kind);
        const fixed = readOnly?.includes(def.key) ?? false;
        return (
          <div
            className="prop-item"
            data-kind={def.kind.type}
            data-key={def.key}
            data-read={held ? "true" : "false"}
            key={def.key}
          >
            <span className="field-label">
              <span>{def.label}</span>
            </span>
            <div className="prop-control">
              {!held ? (
                <UnreadValue label={def.label} />
              ) : fixed ? (
                <ReadOnlyValue value={value} optionLabel={optionLabel} />
              ) : (
                control(def.key, def.label, def.kind, value, schema, values, onChange, disabled, optionLabel, fromDevice, readouts, busy)
              )}
            </div>
          </div>
        );
      })}
    </div>
  );
}

/** A setting the adapter cannot write: the value it holds, as a value. */
function ReadOnlyValue({ value, optionLabel }: { value: PropValue; optionLabel?: (id: string) => string }) {
  if (value.type === "color") {
    return (
      <span className="read-only">
        <span className="read-only-dot" style={{ "--c": value.value } as CSSProperties} aria-hidden="true" />
        <span className="fig">{value.value}</span>
      </span>
    );
  }
  if (value.type === "bool") {
    return <span className="read-only fig">{value.value ? "on" : "off"}</span>;
  }
  if (value.type === "number") {
    return <span className="read-only fig">{value.value}</span>;
  }
  if (value.type === "choice" && optionLabel) {
    return <span className="read-only">{optionLabel(value.value)}</span>;
  }
  return <span className="read-only fig">{value.value}</span>;
}

/**
 * #276: a device value of the wrong type (a number where a switch goes) is as unread as a missing
 * one; drawing the kind's default in its place would show a made-up setting as read. A hue and an
 * angle are both degrees and stand in for each other.
 */
function fits(kind: PropKind, value: PropValue | undefined): PropValue | undefined {
  if (!value) return undefined;
  if (value.type === kind.type) return value;
  const degrees = (t: string) => t === "hue" || t === "angle";
  return degrees(value.type) && degrees(kind.type) ? value : undefined;
}

function defaultFor(kind: PropKind): PropValue {
  switch (kind.type) {
    case "color":
      return { type: "color", value: kind.default };
    case "number":
      return { type: "number", value: kind.default };
    case "bool":
      return { type: "bool", value: kind.default };
    case "choice":
      return { type: "choice", value: kind.default };
    case "hue":
      return { type: "hue", value: kind.default };
    case "angle":
      return { type: "angle", value: kind.default };
  }
}

function control(
  key: string,
  label: string,
  kind: PropKind,
  value: PropValue,
  schema: PropertySchema,
  values: Values,
  onChange: (key: string, value: PropValue) => void,
  disabled?: boolean,
  optionLabel?: (id: string) => string,
  fromDevice?: boolean,
  readouts?: boolean,
  busy?: boolean,
) {
  // Held is not refused: kinds with a `busy` path keep focus and say `aria-disabled`; the rest
  // take the plain disabled state for the length of the hold.
  const off = disabled || busy;
  const word = (o: string) => (optionLabel ? optionLabel(o) : o);
  switch (kind.type) {
    case "color": {
      const hex = value.type === "color" ? value.value : kind.default;
      // The other colours of the same effect are one click away inside the picker. The list is
      // the same length for every colour (#369): a swatch that matched the colour in the field
      // used to be dropped, and the picker grew and shrank as the colour changed. The swatch that
      // matches is kept and marked as the current one instead.
      const quick: ColorSwatch[] = [];
      for (const other of schema.properties) {
        if (other.key === key || other.kind.type !== "color") continue;
        const held = fromDevice ? fits(other.kind, known(values, other.key)) : values[other.key];
        // A colour the device did not report is no quick swatch: it would offer a made-up one.
        if (fromDevice && !held) continue;
        const otherHex = held && held.type === "color" ? held.value : other.kind.default;
        const parsed = parseHex(otherHex);
        if (!parsed) continue;
        quick.push({ hex: parsed, label: other.label });
      }
      return (
        <ColorField
          label={label}
          value={hex}
          swatches={quick}
          disabled={off}
          onChange={(v) => onChange(key, { type: "color", value: v })}
        />
      );
    }
    case "number": {
      const n = value.type === "number" ? value.value : kind.default;
      const decimals = decimalsOf(kind.step);
      return (
        <>
          <Slider
            label={label}
            min={kind.min}
            max={kind.max}
            step={kind.step}
            value={n}
            disabled={disabled}
            busy={busy}
            onChange={(v) => onChange(key, { type: "number", value: v })}
          />
          {readouts ? (
            <FigureField
              label={label}
              min={kind.min}
              max={kind.max}
              step={kind.step}
              decimals={decimals}
              value={n}
              disabled={off}
              onCommit={(v) => onChange(key, { type: "number", value: v })}
            />
          ) : (
            <NumberField
              label={`${label} value`}
              min={kind.min}
              max={kind.max}
              step={kind.step}
              decimals={decimals}
              value={n}
              disabled={disabled}
              busy={busy}
              onCommit={(v) => onChange(key, { type: "number", value: v })}
            />
          )}
        </>
      );
    }
    case "bool": {
      const on = value.type === "bool" ? value.value : kind.default;
      return (
        <Toggle
          label={label}
          checked={on}
          disabled={off}
          onChange={(v) => onChange(key, { type: "bool", value: v })}
        />
      );
    }
    case "choice": {
      const current = value.type === "choice" ? value.value : kind.default;
      if (kind.options.length <= 4) {
        return (
          <Segmented<string>
            label={label}
            value={current}
            options={kind.options.map((o) => ({ value: o, label: word(o) }))}
            disabled={off}
            onChange={(v) => onChange(key, { type: "choice", value: v })}
          />
        );
      }
      return (
        <Select
          label={label}
          value={current}
          options={kind.options.map((o) => ({ value: o, label: word(o) }))}
          disabled={off}
          onChange={(v) => onChange(key, { type: "choice", value: v })}
        />
      );
    }
    case "hue": {
      const deg = value.type === "hue" ? value.value : kind.default;
      return (
        <div className="hue">
          <HueRing label={label} value={deg} disabled={off} onChange={(v) => onChange(key, { type: "hue", value: v })} />
          <NumberField
            label={`${label} degrees`}
            min={0}
            max={360}
            value={Math.round(deg)}
            unit="°"
            disabled={disabled}
            busy={busy}
            onCommit={(v) => onChange(key, { type: "hue", value: v })}
          />
        </div>
      );
    }
    case "angle": {
      // A saved hue or number for an angle (an effect saved before the kind existed) reads as
      // the same degrees; anything else takes the kind's default.
      const deg =
        value.type === "angle" || value.type === "hue"
          ? value.value
          : value.type === "number"
            ? Math.min(360, Math.max(0, value.value))
            : kind.default;
      return (
        <div className="angle">
          <AngleDial label={label} value={deg} disabled={off} onChange={(v) => onChange(key, { type: "angle", value: v })} />
          <NumberField
            label={`${label} degrees`}
            min={0}
            max={359}
            value={((Math.round(deg) % 360) + 360) % 360}
            unit="°"
            disabled={disabled}
            busy={busy}
            onCommit={(v) => onChange(key, { type: "angle", value: v })}
          />
        </div>
      );
    }
  }
}
