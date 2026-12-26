"use client";

import { useId, useState, type KeyboardEvent } from "react";
import { clamp } from "@/lib/format";
import { ErrorState } from "@/components/ErrorState";
import { useCounter } from "@/components/Motion";
import { SpinnerGap } from "@phosphor-icons/react";
import { useLoadDelay } from "@/lib/loadDelay";
import { useTypedPending } from "@/lib/typedPending";

/**
 * A mono number entry. The value is clamped to [min, max] when it is committed (Enter or blur),
 * so a value below a floor cannot be entered — but never quietly: while the draft sits outside
 * the range the field says the valid range under it, as FigureField does, instead of only a red
 * border. Arrow keys step it. Escape puts the value back and
 * the key stops at the field, as FigureField's and NameField's do: a number typed into a flow's
 * overlay is never the thing that closes the overlay (#408 review, finding 1).
 */
export function NumberField({
  value,
  min,
  max,
  step = 1,
  decimals = 0,
  label,
  unit,
  placeholder,
  disabled,
  busy,
  onCommit,
}: {
  /** Null when there is no single number to show: the field is empty and reads `placeholder`. */
  value: number | null;
  min: number;
  max: number;
  step?: number;
  decimals?: number;
  label: string;
  unit?: string;
  placeholder?: string;
  disabled?: boolean;
  /**
   * A request sent from this entry is in flight. The entry stays focusable and keeps its look
   * (`aria-busy`, `aria-disabled`, read-only, so a press of an arrow key cannot send a second
   * one), and the unit gets a small spinner over it after the load delay. An entry that passes
   * `busy` at all (even false) wraps its unit in the room the spinner uses, so the row never
   * changes width when the wait starts.
   */
  busy?: boolean;
  /**
   * A number was committed. Return false when the value is refused by a limit the field does
   * not know (the step's own check): the text stays in the field, still editable, marked
   * invalid, beside the reason the owner's screen shows (CT-60). A void return is accepted.
   */
  onCommit: (v: number) => boolean | void | Promise<void>;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  const [focused, setFocused] = useState(false);
  useTypedPending(draft !== null);
  /** The owner's screen refused the last commit: the draft stays and reads as invalid. */
  const [rejected, setRejected] = useState(false);
  // Out of focus the text counts to a new value; in focus it is exactly what the user typed or
  // the value as it is, never a tween under the cursor.
  const counted = useCounter(value ?? min, decimals).shown;
  const shown = draft ?? (value === null ? "" : focused ? value.toFixed(decimals) : counted.toFixed(decimals));
  const blank = draft !== null && draft.trim() === "";
  const parsed = draft === null || blank ? null : Number(draft);
  const rangeInvalid = parsed !== null && (Number.isNaN(parsed) || parsed < min || parsed > max);
  const invalid = rejected || rangeInvalid;
  const hintId = useId();
  const range = `${min.toFixed(decimals)} to ${max.toFixed(decimals)}`;

  const commit = () => {
    if (draft === null) return;
    if (busy) {
      setDraft(null);
      return;
    }
    // A blank field cancels: Number("") is 0, which would commit the minimum.
    if (blank) {
      setDraft(null);
      return;
    }
    const n = Number(draft);
    if (Number.isNaN(n)) return;
    // Committing clamps, as callers settle on (a duration past the spine's cap is held at it):
    // the range sentence has already stood under the field while the draft was out of range.
    const accepted = onCommit(Number(clamp(n, min, max).toFixed(decimals)));
    if (accepted === false) {
      // The text is kept, with the caret available: the owner can fix a digit instead of
      // retyping the whole number.
      setRejected(true);
      return;
    }
    setRejected(false);
    setDraft(null);
  };

  const onKey = (e: KeyboardEvent<HTMLInputElement>) => {
    if (e.key === "Enter") {
      e.currentTarget.blur();
      return;
    }
    if (e.key === "Escape") {
      // The field's own key: the draft goes back to the value and the key stops here. Focus stays,
      // so the owner can type again; the field is always open, so there is nothing to close.
      e.preventDefault();
      e.stopPropagation();
      setRejected(false);
      setDraft(null);
      return;
    }
    if (e.key === "ArrowUp" || e.key === "ArrowDown") {
      e.preventDefault();
      if (busy) return;
      const dir = e.key === "ArrowUp" ? 1 : -1;
      const next = clamp(Number(((value ?? min) + dir * step).toFixed(decimals)), min, max);
      setRejected(false);
      setDraft(null);
      onCommit(next);
    }
  };

  return (
    <span style={rangeInvalid ? { display: "flex", flexDirection: "column", gap: "var(--s15)" } : undefined}>
      <span className="row-wrap" style={{ gap: "var(--s15)" }}>
      <input
        type="text"
        inputMode="decimal"
        aria-label={label}
        aria-invalid={invalid}
        aria-describedby={rangeInvalid ? hintId : undefined}
        className={invalid ? "num num-invalid" : "num"}
        value={shown}
        placeholder={placeholder}
        disabled={disabled}
        readOnly={busy || undefined}
        aria-busy={busy || undefined}
        aria-disabled={busy || undefined}
        onChange={(e) => {
          if (!busy) {
            setRejected(false);
            setDraft(e.target.value);
          }
        }}
        onBlur={() => {
          setFocused(false);
          commit();
        }}
        onKeyDown={onKey}
        onFocus={(e) => {
          setFocused(true);
          e.currentTarget.select();
        }}
      />
      {unit &&
        (busy === undefined ? <span className="unit">{unit}</span> : <UnitSlot unit={unit} busy={busy} />)}
      </span>
      {rangeInvalid && (
        <ErrorState compact id={hintId} message={`${label} takes a number from ${range}.`} />
      )}
    </span>
  );
}

/** The unit of an entry that can be busy: the spinner lies over the unit's own box, so no width moves. */
function UnitSlot({ unit, busy }: { unit: string; busy: boolean }) {
  const spinning = useLoadDelay(busy);
  return (
    <span className="unit-slot" data-spinning={spinning ? "true" : "false"}>
      <span className="unit">{unit}</span>
      {spinning && <SpinnerGap className="spin unit-spinner" size={12} weight="bold" aria-hidden="true" />}
    </span>
  );
}

/** A single-line text entry, committed on Enter or blur. */
export function TextField({
  value,
  label,
  placeholder,
  allowEmpty,
  maxLength,
  onCommit,
}: {
  value: string;
  label: string;
  placeholder?: string;
  /** Committing an empty entry is a change (it clears the value) instead of being ignored. */
  allowEmpty?: boolean;
  maxLength?: number;
  onCommit: (v: string) => void;
}) {
  const [draft, setDraft] = useState<string | null>(null);
  const commit = () => {
    if (draft === null) return;
    const v = draft.trim();
    setDraft(null);
    if ((allowEmpty || v.length > 0) && v !== value) onCommit(v);
  };
  return (
    <input
      type="text"
      aria-label={label}
      placeholder={placeholder}
      maxLength={maxLength}
      className="text-in"
      value={draft ?? value}
      onChange={(e) => setDraft(e.target.value)}
      onBlur={commit}
      onKeyDown={(e) => {
        if (e.key === "Enter") e.currentTarget.blur();
      }}
    />
  );
}
