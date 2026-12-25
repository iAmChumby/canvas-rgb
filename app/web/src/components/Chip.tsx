"use client";

import type { DragEvent, KeyboardEvent, PointerEvent, ReactNode, Ref } from "react";

/** A small label that is also a toggle when `onClick` is given. */
export function Chip({
  children,
  icon,
  pressed,
  html,
  marked,
  pending,
  disabled,
  className,
  onClick,
  onPointerDown,
  onKeyDown,
  onDragStart,
  label,
  title,
  dataScene,
  describedBy,
  testId,
  ref,
}: {
  children: ReactNode;
  icon?: ReactNode;
  pressed?: boolean;
  html?: boolean;
  /** The values on the lights differ from what this chip names: its LED turns amber. */
  marked?: boolean;
  /** The change this chip stands for is on its way to the daemon: it is held, not pressable. */
  pending?: boolean;
  /** The chip cannot be pressed: a key the daemon refuses, or one that is not ready yet. */
  disabled?: boolean;
  className?: string;
  onClick?: () => void;
  /** The pointer pressed the chip: a drag starts here (#371). */
  onPointerDown?: (event: PointerEvent<HTMLButtonElement>) => void;
  /** A key was pressed on the chip. */
  onKeyDown?: (event: KeyboardEvent<HTMLButtonElement>) => void;
  /** The browser tried to drag the chip away: a chip is a control, not a picture. */
  onDragStart?: (event: DragEvent<HTMLButtonElement>) => void;
  label?: string;
  /** The tooltip. It explains the chip without changing its name. */
  title?: string;
  /** What this chip stands for, in the page's own words (the scene key's id). */
  dataScene?: string;
  /** The id of the element that describes this chip: the move step's outcome line. */
  describedBy?: string;
  /** The name the tests find this chip by. */
  testId?: string;
  ref?: Ref<HTMLButtonElement>;
}) {
  const cls = ["chip", html && "chip-html", pressed && "chip-on", marked && "chip-marked", pending && "chip-pending", className]
    .filter(Boolean)
    .join(" ");
  if (onClick) {
    return (
      <button
        type="button"
        ref={ref}
        className={cls}
        aria-pressed={pressed ?? false}
        aria-busy={pending || undefined}
        aria-describedby={describedBy}
        // Pending never disables: a disabled button drops keyboard focus to the page top.
        // The press is refused through aria-disabled and the guards below instead.
        disabled={disabled}
        aria-disabled={pending || undefined}
        aria-label={label}
        data-tip={title}
        aria-description={title !== label ? title : undefined}
        data-scene={dataScene}
        data-testid={testId}
        onClick={() => {
          if (!pending) onClick();
        }}
        onPointerDown={
          pending
            ? undefined
            : onPointerDown
        }
        // Keys are not presses: a pending chip still hears its own keys (the scene strip's
        // Ctrl+Arrow reorder), while activation stays refused through the guarded click above.
        onKeyDown={onKeyDown}
        onDragStart={onDragStart}
      >
        {icon}
        {children}
      </button>
    );
  }
  return (
    <span className={cls} data-scene={dataScene}>
      {icon}
      {children}
    </span>
  );
}

/** A full-width list row that selects an item. */
export function RowButton({
  current,
  label,
  onSelect,
  children,
}: {
  current: boolean;
  label: string;
  onSelect: () => void;
  children: ReactNode;
}) {
  return (
    <button type="button" className="row-button" aria-current={current} aria-label={label} onClick={onSelect}>
      {children}
    </button>
  );
}
