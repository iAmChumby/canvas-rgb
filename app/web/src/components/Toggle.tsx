"use client";

import { useState } from "react";

import s from "./Toggle.module.css";

/**
 * An on/off switch with an accessible name. Its state is said twice over: the thumb's side and
 * the track's colour say it to the eye, and the word beside the switch says it in words, in a
 * fixed slot so nothing moves when it changes (CT-12). The word is hidden from assistive
 * technology: the switch's own `aria-checked` already carries the state.
 */
export function Toggle({
  checked,
  label,
  disabled,
  onChange,
}: {
  checked: boolean;
  label: string;
  disabled?: boolean;
  onChange: (next: boolean) => void;
}) {
  // The knob smears only once it has been touched: a page that loads does not animate.
  const [touched, setTouched] = useState(false);
  return (
    <span className={s.wrap}>
      <button
        type="button"
        role="switch"
        aria-checked={checked}
        aria-label={label}
        className="switch"
        data-touched={touched ? "true" : undefined}
        disabled={disabled}
        onClick={() => {
          setTouched(true);
          onChange(!checked);
        }}
      />
      <span className={s.word} data-on={checked ? "true" : "false"} aria-hidden="true">
        {checked ? "On" : "Off"}
      </span>
    </span>
  );
}
