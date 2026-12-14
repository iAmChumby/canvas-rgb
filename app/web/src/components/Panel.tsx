"use client";

import type { CSSProperties, ReactNode, Ref } from "react";
import { Check, CircleDashed, Minus, Warning, XCircle } from "@phosphor-icons/react";
import s from "./Panel.module.css";

export function Panel({
  title,
  actions,
  children,
  className,
  id,
  ref,
}: {
  title?: string;
  actions?: ReactNode;
  children: ReactNode;
  className?: string;
  /** An anchor a link from another page can land on. */
  id?: string;
  /** The panel's own element, for a panel that scrolls and has to be measured. */
  ref?: Ref<HTMLElement>;
}) {
  return (
    <section ref={ref} id={id} className={className ? `panel ${className}` : "panel"}>
      {(title || actions) && (
        <div className="panel-head">
          {title && <h2 className="panel-title">{title}</h2>}
          {actions}
        </div>
      )}
      {children}
    </section>
  );
}

/** One setting: its name on the left, its control on the right. */
export function Field({
  label,
  hint,
  children,
}: {
  label: string;
  hint?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className="field">
      <div className="field-label">
        <span>{label}</span>
        {hint && <span className="field-hint">{hint}</span>}
      </div>
      <div className="field-control">{children}</div>
    </div>
  );
}

export type DotTone = "ok" | "work" | "warn" | "down" | "mute";

/**
 * A status mark with its words beside it. Each tone is its own glyph (#728): a tick for a
 * good state, a dashed circle while work is under way, a warning triangle, a crossed circle
 * for a failure, a dash when muted - so no state is colour alone. The words carry the
 * meaning; the glyph and the colour agree with them.
 */
export function StateDot({ tone, children }: { tone: DotTone; children: ReactNode }) {
  const color = tone === "mute" ? "var(--mute)" : `var(--${tone})`;
  const Icon = tone === "ok" ? Check : tone === "work" ? CircleDashed : tone === "warn" ? Warning : tone === "down" ? XCircle : Minus;
  return (
    <span className="state" style={{ "--tone": color } as CSSProperties}>
      <span className={s.mark} data-tone={tone} aria-hidden="true">
        <Icon size={16} weight="bold" />
      </span>
      {children}
    </span>
  );
}
