"use client";

import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties } from "react";
import { Popover } from "@/components/Popover";
import { ColorPicker, type ColorChangeMode, type ColorSwatch } from "@/components/ColorPicker";
import { motionOffNow, readCssMs } from "@/lib/motion";
import { BLACK_HEX, isHex, parseHex } from "@/lib/color";
import { notify } from "@/components/Notify";
import s from "./ColorField.module.css";

/**
 * A colour control: a swatch that opens the editor's own picker, with the hex value in mono
 * beside it.
 *
 * `onChange` runs while the colour is being chosen; `onCommit` runs when the picker closes,
 * with the colour that was chosen. Escape backs out instead: it commits nothing and puts the
 * colour back to the one the picker opened with (#719).
 */
export function ColorField({
  value,
  label,
  swatches,
  disabled,
  noneLabel,
  onChange,
  onCommit,
}: {
  value: string;
  label: string;
  /** Other colours of the same effect, offered as one-click choices inside the picker. */
  swatches?: ColorSwatch[];
  disabled?: boolean;
  /**
   * Shown when no colour is set (#745): the word beside a hatched swatch, so an unset
   * value never draws as black. Closing the picker without picking commits nothing, and
   * Escape after a pick goes back to unset (signalled with an empty `onChange`).
   */
  noneLabel?: string;
  onChange: (hex: string) => void;
  onCommit?: (hex: string) => void;
}) {
  const unset = noneLabel !== undefined && !isHex(value);
  const hex = isHex(value) ? value.toLowerCase() : BLACK_HEX;
  const [open, setOpen] = useState(false);
  const swatchRef = useRef<HTMLButtonElement>(null);
  const lastRef = useRef(hex);
  const escapedRef = useRef(false);
  // The colour when the picker opened: Escape puts it back (#719).
  const openedRef = useRef(hex);
  // Where the picker is: open, closed with its colour committed, or closed by Escape.
  const phaseRef = useRef<"open" | "committed" | "backed-out">("committed");
  // Whether this pick chose a colour at all: an unset field opened and closed untouched
  // must not commit the black it fell back to for the picker (#745).
  const pickedRef = useRef(false);
  // Whether the field was unset when this pick opened: Escape then goes back to unset,
  // never to the black fallback the picker opened with (#745 follow-up).
  const openedUnsetRef = useRef(false);

  // The wipe (issue #187, rule 9): `base` is the colour beneath the swatch, and a wipe overlay
  // carries the incoming colour over it. The reveal belongs to a change that lands once (#369):
  // it plays for a quick swatch or a hex typed and committed - the two choices the picker names -
  // and never while the colour is changing continuously. A drag in the picker, a held key, a
  // preset applied, a run of values from the daemon: the new colour simply shows. Reduced motion
  // never wipes at all. The decision for the picker's own changes is made in its callback; a
  // value from anywhere else is taken in while rendering (the Crossfade pattern, as in
  // Popover/Select), and only the promotion waits, in an effect.
  const [wipe, setWipe] = useState({ base: hex, target: hex, wiping: false, wipeId: 0, lastHex: hex });
  if (hex !== wipe.lastHex) {
    // The field did not make this change: a preset, a reset, a value read back, a feed from the
    // daemon. It cannot tell one of those from a run of them, and a pulse is worse than no
    // reveal, so the colour shows at once.
    setWipe({ base: hex, target: hex, wiping: false, wipeId: wipe.wipeId, lastHex: hex });
  }
  useEffect(() => {
    if (!wipe.wiping) return;
    const ms = motionOffNow() ? 0 : readCssMs("--dur", 180);
    const t = setTimeout(() => {
      setWipe((s) => (s.wiping ? { ...s, base: s.target, wiping: false } : s));
    }, ms);
    return () => clearTimeout(t);
  }, [wipe.wiping, wipe.target]);

  // The colour that is on screen now: what the picker commits when it closes.
  useEffect(() => {
    lastRef.current = hex;
  }, [hex]);

  // Escape is caught before the popover sees it, so the swatch can take the focus back.
  useLayoutEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") escapedRef.current = true;
    };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [open]);

  const close = () => {
    setOpen(false);
    if (escapedRef.current) {
      escapedRef.current = false;
      swatchRef.current?.focus();
      // Escape backs out (#719): nothing is committed, and the colour goes back to what it
      // was when the picker opened, so no caller keeps the half-picked one. Moving the focus
      // above blurs the hex field, which lands a typed hex as a change of its own, so the
      // colour is put back after it, through `change`, which keeps the swatch in step.
      // An unset field goes back to unset instead: putting the black fallback back would
      // show black as if it were set, and a later untouched close would save it (#745).
      if (openedUnsetRef.current) {
        // Any pick counts, even one that lands on the black the picker opened with.
        if (pickedRef.current || lastRef.current !== openedRef.current) {
          lastRef.current = openedRef.current;
          pickedRef.current = false;
          onChange("");
        }
      } else if (lastRef.current !== openedRef.current) {
        change(openedRef.current, "continuous");
      }
      // The picker still sends a drag value that was waiting for its frame when it goes away:
      // after a back-out that value is dropped, not handed to the caller.
      phaseRef.current = "backed-out";
      return;
    }
    // A hex that was typed but not entered lands when its field loses the focus. A press
    // outside closes the picker before the focus moves, so the field is blurred here first:
    // the commit below then carries what was typed. A short or wrong code cannot land, and
    // the picker's own error dies with the closing panel, so the refusal is said here, in a
    // notice that outlives the popover; the old color stays. Escape never reaches this far.
    const focused = document.activeElement;
    if (focused instanceof HTMLElement && focused.classList.contains("picker-hex")) {
      const typed = (focused as HTMLInputElement).value.trim();
      if (typed !== "" && parseHex(typed) === null) {
        notify(`${typed} is not a full color code. The color is still ${lastRef.current}.`, "warn");
      }
      focused.blur();
    }
    phaseRef.current = "committed";
    if (unset && !pickedRef.current) return;
    onCommit?.(lastRef.current);
  };

  // The picker says how each value was made. A change that lands once reveals; a value of a
  // stream shows at once and mounts no overlay, so nothing replays (#369).
  const change = (next: string, mode: ColorChangeMode) => {
    // A value that arrives after an Escape back-out belongs to the pick that was dropped.
    if (phaseRef.current === "backed-out") return;
    pickedRef.current = true;
    const target = next.toLowerCase();
    // Kept here as well as in the effect: a close in the same event must see this change.
    lastRef.current = target;
    setWipe((w) => {
      if (target === w.lastHex) return w;
      if (mode === "continuous" || motionOffNow() || target === w.base) {
        return { base: target, target, wiping: false, wipeId: w.wipeId, lastHex: target };
      }
      if (w.wiping) return { ...w, target, lastHex: target };
      return { ...w, target, wiping: true, wipeId: w.wipeId + 1, lastHex: target };
    });
    onChange(next);
    // A drag value that was still waiting for its frame when the picker closed lands after
    // the commit: it is the colour last chosen, so it is committed too.
    if (phaseRef.current === "committed") onCommit?.(target);
  };

  return (
    <span className="color">
      <button
        ref={swatchRef}
        type="button"
        className={unset ? `color-swatch ${s.noneSwatch}` : "color-swatch"}
        style={{ "--c": wipe.base } as CSSProperties}
        aria-label={unset ? `${label} (none set)` : label}
        aria-haspopup="dialog"
        aria-expanded={open}
        disabled={disabled}
        onClick={() => {
          if (open) {
            close();
          } else {
            openedRef.current = hex;
            openedUnsetRef.current = unset;
            pickedRef.current = false;
            escapedRef.current = false;
            phaseRef.current = "open";
            setOpen(true);
          }
        }}
      >
        {/* The new colour wipes in over the old one (issue #187, rule 9): the
            overlay is keyed by the wipe generation, so a change replays the
            mask reveal from the swatch's centre — the base beneath is the
            previous colour until the wipe ends. */}
        {wipe.wiping && <span key={wipe.wipeId} className="color-wipe" style={{ "--c": hex } as CSSProperties} data-hex={hex} aria-hidden="true" />}
      </button>
      <span className="color-hex">{unset ? noneLabel : hex}</span>
      <Popover anchor={swatchRef} open={open} onClose={close} label={label} className="picker-pop">
        <ColorPicker label={label} value={hex} swatches={swatches} onChange={change} />
      </Popover>
    </span>
  );
}
