"use client";

import { cutFocus } from "@/components/AppTooltip";
import type { CSSProperties, DragEvent, KeyboardEvent, PointerEvent } from "react";
import { useRef, useState } from "react";
import { ArrowsHorizontal, CaretDown, CopySimple, DotsSixVertical, Moon, Sparkle, WarningCircle, X } from "@phosphor-icons/react";
import { AnimatedNumber } from "@/components/AnimatedNumber";
import { Button, IconButton } from "@/components/Button";
import { Chip } from "@/components/Chip";
import { Tooltip } from "@/components/Tooltip";
import { InlineSkeleton } from "@/components/Skeleton";
import { Popover } from "@/components/Popover";
import { Slider } from "@/components/Slider";
import { shownWords } from "@/views/chain/limits";
import { EffectPicker, isPatternEffect } from "@/views/scenes/EffectPicker";
import { LedRun, runLabel } from "@/views/scenes/LedRun";
import { groupAccent } from "@/views/scenes/groupAccent";
import type { Group } from "@/proto/Group";
import type { LightView } from "@/proto/LightView";
import type { UseScene } from "@/views/scenes/useScene";
import s from "@/views/scenes/scenes.module.css";

/** The mode in the owner's words (spec "Language"). */
export const MODE_WORDS = { flow_across: "flow across", each_its_own: "each its own" } as const;

/** Whether the daemon's list of lights has been read: a row cannot count what it has not seen. */
export type LightsState = "ready" | "loading" | "failed";

/** What a row says in place of its devices while the lights are unknown. */
export const FAILURE_GONE = "This effect is no longer installed.";

/** "3 devices" or the one device's own name; the LED total goes beside it. */
export function memberSummary(
  lights: LightView[],
): { who: string; leds: number; away: number; shown: string } {
  const leds = lights.reduce((n, l) => n + l.led_count, 0);
  const away = lights.filter((l) => !l.connected).length;
  const who =
    lights.length === 1 ? (lights[0]?.label ?? "1 device") : `${lights.length} devices`;
  // A header whose devices mirror each other is one light shown several times (#382).
  const shown = lights.length === 1 && lights[0] ? shownWords(lights[0]) : "";
  return { who, leds, away, shown };
}

/**
 * One line under a name: who is in the row, how many LEDs, and how many are away. While the
 * lights are being read, or could not be, it says that: never "0 devices".
 */
function Summary({ lights, state }: { lights: LightView[]; state: LightsState }) {
  if (state === "loading") {
    return (
      <span className={s.summary} aria-busy="true">
        <InlineSkeleton width="9ch" />
        <InlineSkeleton width="7ch" />
      </span>
    );
  }
  if (state === "failed") {
    return (
      <span className={s.summary}>
        <span className={s.away}>Devices not read</span>
      </span>
    );
  }
  const { who, leds, away, shown } = memberSummary(lights);
  return (
    <span className={s.summary}>
      <span ref={cutFocus} className="one-line" data-tip={who} data-tip-cut="">{who}</span>
      <span className={s.leds}>
        <AnimatedNumber value={leds} /> {leds === 1 ? "LED" : "LEDs"}
        {shown ? ` · ${shown}` : ""}
      </span>
      {away > 0 && <span className={s.away}>{away} not connected</span>}
    </span>
  );
}

export interface GroupRowProps {
  group: Group;
  /** The group's lights, in member order. A member the daemon no longer lists is left out. */
  lights: LightView[];
  /** The name of the effect it plays, or "Off". Never the effect's raw id. */
  effectName: string;
  /** The effect's id, for the key's tooltip only. */
  effectId?: string;
  /** The effect is no longer installed: the failure line says so in words. */
  missing?: boolean;
  /** Whether the lights are read: `lights` is only meaningful when it is "ready". */
  lightsState?: LightsState;
  /** Why the group is dark, from the daemon; null while it runs. Kept whole in the tooltip. */
  failed: string | null;
  /** The same reason in words a person reads; a missing effect's raw id is never shown. */
  failedWords?: string | null;
  open?: boolean;
  /** The scene's data: the row's own changes go through it. */
  use: UseScene;
  onOpen: (groupId: string) => void;
  onBrightness: (groupId: string, n: number) => void;
  /** A press on the row's handle: the pointer drags the row. */
  onGripDown: (group: Group, event: PointerEvent<HTMLButtonElement>) => void;
  /** The browser tried to drag the row away: the handle is a control, not a picture. */
  onGripDrag: (event: DragEvent<HTMLButtonElement>) => void;
  /** A key on the row's handle: the arrows that move the group one place. */
  onGripKey: (group: Group, event: KeyboardEvent<HTMLButtonElement>) => void;
}

/**
 * One group: its live LEDs, the largest thing in the row, then what it plays, how its lights
 * share it, and its brightness. From 1180 px the row is one line (name, LEDs, effect, mode,
 * fader); below that it is two (name and LEDs, then effect and controls). A failed group says so
 * on a line of its own under the row. The effect's name opens the picker: it is the way to
 * change what the group plays.
 */
export function GroupRow({
  group,
  lights,
  effectName,
  effectId,
  missing = false,
  lightsState = "ready",
  failed,
  failedWords = null,
  open,
  use,
  onOpen,
  onBrightness,
  onGripDown,
  onGripDrag,
  onGripKey,
}: GroupRowProps) {
  const off = group.plays.type === "off";
  // A pattern plays the whole pattern on every device of the group, so the mode means nothing
  // for it: the words are kept for a screen reader's silence and the cell's own width.
  const pattern = effectId !== undefined && isPatternEffect(effectId);
  const modeWords = MODE_WORDS[group.mode];
  const ModeIcon = group.mode === "flow_across" ? ArrowsHorizontal : CopySimple;
  const [picking, setPicking] = useState(false);
  const pickerAnchor = useRef<HTMLButtonElement>(null);
  return (
    <article
      className={s.row}
      data-testid="group-row"
      data-group={group.id}
      data-failed={failed ? "true" : undefined}
      data-pattern={pattern ? "true" : undefined}
      data-off={off ? "true" : undefined}
      data-open={open ? "true" : undefined}
      style={{ "--tone": `var(${groupAccent(group.id)})` } as CSSProperties}
      aria-label={group.name}
    >
      {/* The handle: the pointer drags the row by it, and Ctrl+Arrow moves the group one place
          while it has the focus. It is a handle, not a key: no click does anything, so it has no
          click handler, and it keeps the grab cursor instead of a key's pressed look. Its bubble
          is held back while it is pressed: the dragged row passes over the rows under the
          pointer, and a bubble there covers them. */}
      <Tooltip label={`Move ${group.name}: drag, or press Ctrl+↑/↓`} holdOnPress>
        <button
          type="button"
          className={`${s.grip} ${s.handle}`}
          aria-label={`Move ${group.name}`}
          onPointerDown={(event) => onGripDown(group, event)}
          onDragStart={onGripDrag}
          onKeyDown={(event) => onGripKey(group, event)}
        >
          <DotsSixVertical size={16} aria-hidden="true" />
        </button>
      </Tooltip>
      <Button
        variant="ghost"
        className={s.who}
        data-testid="group-open"
        // The group's name comes first, so voice control can say what is on the row (#729).
        aria-label={`${group.name}, edit group`}
        onClick={() => onOpen(group.id)}
      >
        <span className={s.name} data-testid="group-name">
          {group.name}
        </span>
        <Summary lights={lights} state={lightsState} />
      </Button>
      <div className={s.runWell}>
        <LedRun lights={lights} label={runLabel(group.name, lights)} />
      </div>
      <div className={s.controls}>
        <Button
          ref={pickerAnchor}
          className={s.effect}
          icon={off ? <Moon size={16} /> : <Sparkle size={16} />}
          aria-label={`${group.name} plays ${effectName}`}
          aria-haspopup="true"
          aria-expanded={picking}
          title={effectId && !off ? `${effectName} (${effectId})` : undefined}
          onClick={() => setPicking((v) => !v)}
        >
          <span className="one-line">{effectName}</span>
          {pattern && <Chip>Pattern</Chip>}
          <CaretDown className={s.caret} size={14} aria-hidden="true" />
        </Button>
        <span
          className={`${s.mode} fig`}
          data-tip={pattern ? undefined : MODE_WORDS[group.mode]}
          aria-description={pattern ? undefined : MODE_WORDS[group.mode]}
          tabIndex={pattern ? undefined : 0}
          aria-hidden={pattern || undefined}
          data-hidden={pattern ? "true" : undefined}
        >
          <ModeIcon size={16} aria-hidden="true" />
          <span className={`one-line ${s.modeText}`}>{modeWords}</span>
        </span>
        <div className={s.fader}>
          <Slider
            label={`${group.name} brightness`}
            min={0}
            max={100}
            value={group.brightness}
            onChange={(n) => onBrightness(group.id, n)}
          />
          {/* The word and the figure stack in the slider's own cell, two 16 px lines, so the
              row is no taller. The slider's own name says it to a screen reader (#799). */}
          <span className={`${s.pct} fig`}>
            <span aria-hidden="true">Bright</span>
            <span>
              <AnimatedNumber value={group.brightness} />%
            </span>
          </span>
        </div>
      </div>
      <Popover
        anchor={pickerAnchor}
        open={picking}
        onClose={() => setPicking(false)}
        label={`What ${group.name} plays`}
        className={s.pickerPopover}
        // The wide two-column panel hangs from the key's own left edge so it grows into the page.
        align="start"
        // The picker is tall: without this it is clamped back over the anchor's row, covering
        // the mode cell on a short or narrow window (#469).
        keepClearOfAnchor
      >
        <div className={s.pickerHead}>
          <span className={s.pickerHeadText}>What this group plays</span>
          <IconButton
            label="Close"
            size="sm"
            icon={<X size={14} />}
            onClick={() => setPicking(false)}
          />
        </div>
        <EffectPicker groupId={group.id} use={use} onClose={() => setPicking(false)} />
      </Popover>
      {failed && (
        <p className={s.failure} role="alert">
          <WarningCircle size={16} weight="fill" aria-hidden="true" />
          {/* A missing effect is said in the owner's words; the daemon's own sentence, which can
              carry the effect's id, is the tooltip. */}
          <span
            ref={missing ? undefined : cutFocus}
            className={s.failureText}
            data-tip={failed}
            data-tip-cut={missing ? undefined : ""}
            aria-description={missing ? failed : undefined}
            tabIndex={missing ? 0 : undefined}
          >
            {missing ? FAILURE_GONE : (failedWords ?? failed)}
          </span>
        </p>
      )}
    </article>
  );
}

/** The lights no group holds: dark by definition, so the row has no effect and no controls. */
export function UnassignedRow({ lights, lightsState = "ready" }: { lights: LightView[]; lightsState?: LightsState }) {
  return (
    <article className={s.row} data-testid="unassigned-row" data-unassigned="true" aria-label="Unassigned">
      {/* The handle's own column: this row has no handle, but it keeps the room of the one the
          group rows have, so its name and its preview stand where they stand there. */}
      <span className={s.gripSpace} data-testid="grip-space" />
      <div className={`${s.who} ${s.whoStatic}`}>
        <span className={s.name}>Unassigned</span>
        <Summary lights={lights} state={lightsState} />
      </div>
      <div className={s.runWell}>
        <LedRun lights={lights} label={runLabel("Unassigned", lights)} />
      </div>
      <span className={`${s.dark} fig`}>
        <Moon size={16} aria-hidden="true" />
        dark
      </span>
    </article>
  );
}
