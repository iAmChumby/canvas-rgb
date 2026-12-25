"use client";

import { Fragment, useEffect, useId, useLayoutEffect, useRef, useState, type CSSProperties, type KeyboardEvent } from "react";
import { createPortal } from "react-dom";
import { CaretDown, Check } from "@phosphor-icons/react";
import { panelOriginSide } from "@/components/Popover";
import { useLoadDelay } from "@/lib/loadDelay";
import { motionOffNow, readCssMs } from "@/lib/motion";

export interface SelectOption {
  value: string;
  label: string;
}

export interface SelectGroup {
  label: string;
  options: SelectOption[];
}

/** The space between the trigger and the list, and the space kept to the window's edge. */
const GAP = 4;
const EDGE = 8;

/**
 * A select-only combobox (the WAI-ARIA pattern): a trigger that looks like a button and a list
 * that drops from it. Focus stays on the trigger; the active row is named by
 * aria-activedescendant. The list is drawn at the end of the document, as wide as the trigger at
 * least, under it when it fits and above it when it does not.
 */
export function Select({
  value,
  label,
  options,
  groups,
  onChange,
  disabled,
  loading = false,
  nameIncludesValue = false,
}: {
  value: string;
  label: string;
  /** The accessible name says the chosen value too, when the trigger wraps it out of sight (#586 R8). */
  nameIncludesValue?: boolean;
  options: SelectOption[];
  /** Grouped options (#166): when given, the list shows group headings and
   *  `options` is the same rows flattened. Headings are not selectable. */
  groups?: SelectGroup[];
  onChange: (v: string) => void;
  disabled?: boolean;
  /**
   * The options are still being read: the select is disabled, `aria-busy`, and shows an
   * `InlineSkeleton` (after the load delay) where its value goes. The trigger keeps the width of
   * the options it already knows.
   */
  loading?: boolean;
}) {
  const flat: SelectOption[] = groups ? groups.flatMap((g) => g.options) : options;
  const id = useId();
  // Index of each option in the flat list, for the group headings.
  const groupStarts = new Map<number, string>();
  const describedBy = new Map<number, string>();
  if (groups) {
    let at = 0;
    for (const [groupIndex, g] of groups.entries()) {
      if (g.label) {
        groupStarts.set(at, g.label);
        for (let i = 0; i < g.options.length; i++) describedBy.set(at + i, `${id}-group-${groupIndex}`);
      }
      at += g.options.length;
    }
  }
  const triggerRef = useRef<HTMLButtonElement>(null);
  const listRef = useRef<HTMLUListElement>(null);
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const [style, setStyle] = useState<CSSProperties | undefined>(undefined);
  // The exit (issue #187, rule 2): the list stays for --dur-exit under its
  // exit animation, closing back into the trigger, then goes. Render-phase
  // adjustment (the Crossfade pattern), so the list is placed as it mounts.
  // Reopening during the exit cancels it at once: `closing` drops and the
  // timer's cleanup clears it, so the same list node stays in the tree.
  const [rendered, setRendered] = useState(false);
  const [closing, setClosing] = useState(false);
  if (open && closing) {
    setClosing(false);
  } else if (open && !rendered) {
    setRendered(true);
    setClosing(false);
  } else if (!open && rendered && !closing) {
    setClosing(true);
  }
  useEffect(() => {
    if (!closing) return;
    const ms = motionOffNow() ? 0 : readCssMs("--dur-exit", 90);
    const t = setTimeout(() => {
      setRendered(false);
      setClosing(false);
    }, ms);
    return () => clearTimeout(t);
  }, [closing]);
  const typed = useRef({ text: "", at: 0 });
  // The skeleton replaces the value only once the load has lasted LOAD_DELAY_MS: a fast load never
  // blanks the value, and nothing flashes.
  const skeleton = useLoadDelay(loading);

  // -1 when the held value is not among the options (#920 A-072): nothing shows as chosen,
  // and the caller's value is kept until a row is picked on purpose.
  const chosen = flat.findIndex((o) => o.value === value);

  const show = (at = chosen >= 0 ? chosen : 0) => {
    if (disabled || loading) return;
    setActive(at);
    setOpen(true);
  };
  const pick = (at: number) => {
    // A list that is closing cannot act: a click on a row mid-exit changes
    // nothing (the value only changes from an open, fully interactive list).
    if (!open) return;
    const o = flat[at];
    setOpen(false);
    if (o && o.value !== value) onChange(o.value);
  };

  useLayoutEffect(() => {
    if (!open) return;
    const place = () => {
      const t = triggerRef.current;
      const list = listRef.current;
      if (!t || !list) return;
      const r = t.getBoundingClientRect();
      const vw = window.innerWidth;
      const vh = window.innerHeight;
      const width = Math.max(r.width, list.offsetWidth);
      const height = list.offsetHeight;
      const left = Math.max(EDGE, Math.min(r.left, vw - width - EDGE));
      const below = r.bottom + GAP;
      const up = below + height > vh - EDGE && r.top - GAP - height >= EDGE;
      // The origin (issue #187, rule 1): the list corner nearest the trigger.
      // The list hangs from the trigger's left edge (pulled inside the window
      // at its right edge), so which corner is nearest is read off the placed
      // geometry — an anchor left of the list's centre is nearest the left
      // corner, an anchor right of it nearest the right corner.
      const side = panelOriginSide(r.left, r.width, left, width, vw);
      setStyle({
        left: `${Math.round(left)}px`,
        top: `${Math.round(up ? r.top - GAP - height : below)}px`,
        minWidth: `${Math.round(r.width)}px`,
        transformOrigin: `${up ? "bottom" : "top"} ${side}`,
      });
    };
    place();
    window.addEventListener("resize", place);
    window.addEventListener("scroll", place, true);
    return () => {
      window.removeEventListener("resize", place);
      window.removeEventListener("scroll", place, true);
    };
  }, [open]);

  // A click anywhere else closes the list.
  useLayoutEffect(() => {
    if (!open) return;
    const onDown = (e: PointerEvent) => {
      const t = e.target as Node | null;
      if (t && (listRef.current?.contains(t) || triggerRef.current?.contains(t))) return;
      setOpen(false);
    };
    document.addEventListener("pointerdown", onDown);
    return () => document.removeEventListener("pointerdown", onDown);
  }, [open]);

  // The active row stays in view as the arrows move it.
  useEffect(() => {
    if (!open) return;
    listRef.current?.querySelector<HTMLElement>(`[data-i="${active}"]`)?.scrollIntoView({ block: "nearest" });
  }, [open, active]);

  const onKey = (e: KeyboardEvent<HTMLButtonElement>) => {
    const last = flat.length - 1;
    if (!open) {
      if (["ArrowDown", "ArrowUp", "Enter", " "].includes(e.key)) {
        e.preventDefault();
        show();
      }
      return;
    }
    if (e.key === "Escape" || e.key === "Tab") {
      if (e.key === "Escape") e.preventDefault();
      setOpen(false);
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      setActive((a) => Math.min(last, a + 1));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setActive((a) => Math.max(0, a - 1));
    } else if (e.key === "Home" || e.key === "End") {
      e.preventDefault();
      setActive(e.key === "Home" ? 0 : last);
    } else if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      pick(active);
    } else if (e.key.length === 1) {
      // Typing jumps to the first row that starts with what was typed in the last half second.
      const now = Date.now();
      const text = (now - typed.current.at < 500 ? typed.current.text : "") + e.key.toLowerCase();
      typed.current = { text, at: now };
      const hit = flat.findIndex((o) => o.label.toLowerCase().startsWith(text));
      if (hit >= 0) setActive(hit);
    }
  };

  return (
    <>
      <button
        ref={triggerRef}
        type="button"
        role="combobox"
        className="select-trigger"
        aria-label={nameIncludesValue && chosen >= 0 ? `${label}: ${flat[chosen]!.label}` : label}
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={`${id}-list`}
        aria-activedescendant={open && flat.length > 0 ? `${id}-${Math.min(active, flat.length - 1)}` : undefined}
        disabled={disabled || loading}
        aria-busy={loading || undefined}
        onClick={() => (open ? setOpen(false) : show())}
        onKeyDown={onKey}
      >
        <span className="select-value">
          {flat.map((o, i) => (
            <span key={o.value} className="one-line" data-on={i === chosen && !skeleton ? "true" : "false"} aria-hidden={i === chosen && !skeleton ? undefined : true}>
              {o.label}
            </span>
          ))}
          {skeleton && (
            <span className="select-loading" data-on="true">
              <span className="inline-skel" data-shown="true" style={{ width: "10ch" }} aria-hidden="true" />
            </span>
          )}
        </span>
        <CaretDown className="select-caret" size={14} weight="bold" aria-hidden="true" />
      </button>
      {rendered &&
        typeof document !== "undefined" &&
        createPortal(
          <ul
            ref={listRef}
            id={`${id}-list`}
            role="listbox"
            aria-label={label}
            className="listbox"
            // While closing the list cannot act and is out of the tab order:
            // inert takes it out, aria-hidden takes it from assistive tech;
            // the trigger already says aria-expanded=false and names no
            // active descendant.
            inert={closing || undefined}
            aria-hidden={closing || undefined}
            data-closing={closing ? "true" : undefined}
            style={style}
          >
            {flat.map((o, i) => (
              <Fragment key={o.value}>
                {groupStarts.has(i) && (
                  <li className="listbox-group" role="group" aria-label={groupStarts.get(i)}>
                    <span id={`${describedBy.get(i)}`}>{groupStarts.get(i)}</span>
                  </li>
                )}
                <li
                  id={`${id}-${i}`}
                  data-i={i}
                  role="option"
                  aria-selected={i === chosen}
                  aria-describedby={describedBy.get(i)}
                  data-active={i === active ? "true" : undefined}
                  className="listbox-opt"
                  onPointerMove={() => setActive(i)}
                  onPointerDown={(e) => e.preventDefault()}
                  onClick={() => pick(i)}
                >
                  <span className="one-line">{o.label}</span>
                  <Check className="listbox-check" size={14} weight="bold" aria-hidden="true" />
                </li>
              </Fragment>
            ))}
          </ul>,
          document.body,
        )}
    </>
  );
}
