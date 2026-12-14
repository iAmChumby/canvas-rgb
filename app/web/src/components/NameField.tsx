"use client";

import { useEffect, useRef } from "react";

import s from "./NameField.module.css";

/**
 * A name entry for a thing the owner is about to create or rename. It is controlled: Enter asks
 * the parent to commit, Escape asks it to cancel, and it takes the focus (with the text
 * selected) when it appears. Leaving the field commits too, as NumberField and TextField do:
 * a typed name that stays on screen must be the name that was saved (ST-17). Escape still
 * abandons it. `caption` draws a permanent label beside the field, for the places where the
 * placeholder or the pre-filled name is the only thing naming it (CT-57, LA14).
 */
export function NameField({
  value,
  label,
  caption,
  placeholder,
  maxLength = 40,
  disabled,
  invalid,
  describedBy,
  autoFocus = true,
  onChange,
  onEnter,
  onEscape,
  onBlur,
}: {
  value: string;
  label: string;
  /** A visible label for the field. Drawn as a block, so it sits above in a column and beside in a row. */
  caption?: string;
  placeholder?: string;
  maxLength?: number;
  disabled?: boolean;
  invalid?: boolean;
  /** The id of the line that says why the entry is refused. */
  describedBy?: string;
  /** False when the field sits beside a control that should keep the focus (the code editor). */
  autoFocus?: boolean;
  onChange: (v: string) => void;
  onEnter: () => void;
  onEscape: () => void;
  /** The focus left the field: an inline rename finishes with what was typed (Escape cancels). */
  onBlur?: () => void;
}) {
  const ref = useRef<HTMLInputElement>(null);
  /**
   * What the last key decided. Enter commits and Escape cancels; the blur that follows either
   * (or a blur from a parent that keeps the field mounted) must not send the same edit twice.
   * Typing again re-arms it.
   */
  const settled = useRef(false);
  useEffect(() => {
    if (!autoFocus) return;
    ref.current?.focus();
    ref.current?.select();
    // The field takes the focus once, when it appears.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  return (
    <>
      {caption ? <span className={s.caption}>{caption}</span> : null}
      <input
        ref={ref}
        type="text"
        className="text-in name-field"
        aria-label={label}
        aria-invalid={invalid || undefined}
        aria-describedby={describedBy}
        placeholder={placeholder}
        maxLength={maxLength}
        disabled={disabled}
        value={value}
        onChange={(e) => {
          settled.current = false;
          onChange(e.target.value);
        }}
        onBlur={(e) => {
          if (settled.current) return;
          // A mirrored copy of this same field (the bar and the body can draw one rename twice)
          // taking the focus is not the person leaving: the rename stays open.
          const next = e.relatedTarget as HTMLElement | null;
          if (next !== null && next !== e.currentTarget && next.getAttribute("aria-label") === label) return;
          settled.current = true;
          // A caller that handles the blur itself (an inline rename) keeps that behaviour; every
          // other field commits the typed name rather than leaving it on screen unsaved.
          if (onBlur) onBlur();
          else onEnter();
        }}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            settled.current = true;
            onEnter();
          } else if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            settled.current = true;
            onEscape();
          }
        }}
      />
    </>
  );
}
