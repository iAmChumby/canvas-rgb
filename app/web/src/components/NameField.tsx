"use client";

import { useEffect, useId, useRef } from "react";

import s from "./NameField.module.css";

/**
 * A name entry for a thing the owner is about to create or rename. It is controlled: Enter asks
 * the parent to commit, Escape asks it to cancel, and it takes the focus (with the text
 * selected) when it appears. `commitOnBlur` makes leaving the field commit too, for an in-place
 * rename where a typed name that stays on screen must be the name that was saved (ST-17). It is
 * off by default: many callers wire Enter to a full save, and a blur must never save what the
 * person did not confirm. Escape always abandons the entry.
 *
 * `caption` draws a permanent label for the field (CT-57, LA14). It is a real `<label>`, and it
 * is also the field's accessible name, so what voice control reads on screen is what it can say.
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
  commitOnBlur = false,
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
  /** Commit the name when the focus leaves, for an in-place rename (Escape still cancels). */
  commitOnBlur?: boolean;
  onChange: (v: string) => void;
  onEnter: () => void;
  onEscape: () => void;
  /** The focus left the field: an inline rename finishes with what was typed (Escape cancels). */
  onBlur?: () => void;
}) {
  const ref = useRef<HTMLInputElement>(null);
  const id = useId();
  /** The name the field answers to: the visible caption when there is one, else the caller's label. */
  const name = caption ?? label;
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
      {caption ? (
        <label htmlFor={id} className={s.caption}>
          {caption}
        </label>
      ) : null}
      <input
        ref={ref}
        id={id}
        type="text"
        className="text-in name-field"
        aria-label={name}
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
          if (next !== null && next !== e.currentTarget && next.getAttribute("aria-label") === name) return;
          if (onBlur) {
            settled.current = true;
            onBlur();
          } else if (commitOnBlur) {
            settled.current = true;
            onEnter();
          }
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
