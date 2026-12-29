"use client";

// The Effects page's play action, now "Play on …": the groups of the active scene are the places
// an effect can play. One group plays there directly; more offers the groups, with every group as
// one choice. A group that already plays the effect is marked and left as it is: playing the
// effect on a second group never changes the first. An HTML effect (or a stack with an HTML
// layer) plays on one group per press here, and the scene allows `SCENE_HTML_MAX` of them at a
// time (#370). A daemon without scenes has no groups: Play falls back to its legacy activation,
// which plays on everything.

import { useRef, useState, type Ref } from "react";
import { CaretDown, Play } from "@phosphor-icons/react";
import { Button } from "@/components/Button";
import { Checkbox } from "@/components/Checkbox";
import { Popover } from "@/components/Popover";
import { SCENE_HTML_MAX } from "@/lib/htmlLimit";
import type { Group } from "@/proto/Group";
import s from "@/views/effects/PlayOn.module.css";

/**
 * The key's action, and nothing else: how many groups play the effect now is its own text
 * (`playStatus`), so the action word is never the part that gets cut off (CT-130).
 */
export function playLabel(count: number, known: boolean, canPlay: boolean): string {
  if (!known || count === 0) return "Play";
  if (!canPlay) return count === 1 ? "Playing" : "Playing everywhere";
  return count > 1 ? "Play on …" : "Play";
}

/** The running state as its own line beside the key: how many groups play it now. */
export function playStatus(count: number, playing: number, known: boolean, canPlay: boolean): string | null {
  if (!known || !canPlay || count === 0 || playing === 0) return null;
  return `Playing on ${playing} of ${count} ${count === 1 ? "group" : "groups"}`;
}

export function PlayOn({
  effect,
  groups,
  playing,
  groupsKnown,
  html,
  busy,
  disabled,
  variant = "primary",
  size = "md",
  pulseRef,
  onPlay,
}: {
  /** The effect's id, for the button's name when two effects share a label. */
  effect: string;
  groups: Group[];
  /** The ids of the groups that already play this effect. Two groups can carry one name. */
  playing: string[];
  /** The scene routes answered: false while the scene is still being read. */
  groupsKnown: boolean;
  /** An HTML effect, or a stack with an HTML layer: one group at a time. */
  html: boolean;
  busy: boolean;
  disabled?: boolean;
  variant?: "default" | "primary";
  size?: "sm" | "md";
  pulseRef?: Ref<HTMLButtonElement>;
  /** The ids of the groups to play it on. */
  onPlay: (groups: string[]) => void;
}) {
  const [open, setOpen] = useState(false);
  const anchor = useRef<HTMLSpanElement>(null);
  const [every, setEvery] = useState(true);
  const [chosen, setChosen] = useState<string[]>([]);

  const playingSet = new Set(playing);
  const addable = groups.filter((g) => !playingSet.has(g.id));
  const allPlay = groups.length > 0 && addable.length === 0;
  const canPlay = groupsKnown && (groups.length === 0 || !allPlay);
  const label = playLabel(groups.length, groupsKnown, canPlay);
  const status = playStatus(groups.length, playing.length, groupsKnown, canPlay);
  const single = groups.length <= 1;

  const start = (ids: string[]) => {
    setOpen(false);
    onPlay(ids);
  };

  // Each opening starts with no group ticked for a canvas effect: a person picks the groups
  // they mean instead of playing on every one by pressing Play, and "Every group" is one press.
  // An HTML effect, which plays one group at a time, starts on the first it can play on.
  const toggleOpen = () => {
    if (open) {
      setOpen(false);
      return;
    }
    setEvery(false);
    setChosen(html && addable[0] ? [addable[0].id] : []);
    setOpen(true);
  };

  if (!groupsKnown) {
    return (
      <Button
        ref={pulseRef}
        variant="default"
        size={size}
        busy
        disabled
        title="Reading the scene"
        icon={<Play size={14} weight="fill" />}
      >
        <span className="play-on-label">{label}</span>
      </Button>
    );
  }

  if (single) {
    const alone = groups[0];
    const plays = alone !== undefined && playingSet.has(alone.id);
    return (
      <Button
        ref={pulseRef}
        variant={plays ? "default" : variant}
        size={size}
        busy={busy}
        disabled={disabled || plays}
        title={groups.length === 0 ? "No scene: this plays on every light" : undefined}
        onClick={() => start(alone ? [alone.id] : [])}
        icon={<Play size={14} weight="fill" />}
      >
        <span className="play-on-label">{label}</span>
      </Button>
    );
  }

  // Only groups that can still be added to are submitted: while the popover was open another
  // window may have deleted a ticked group, or started this effect on it (#918 A-286).
  const addableIds = new Set(addable.map((g) => g.id));
  const picked = every ? addable.map((g) => g.id) : chosen.filter((id) => addableIds.has(id));
  const toggleGroup = (id: string) => {
    // A group that already plays it keeps its own values: it cannot be unticked here.
    if (playingSet.has(id)) return;
    if (html) {
      setChosen([id]);
      return;
    }
    if (every) {
      // "Every group" is a shortcut for all of them, not a mode: clearing one tick clears
      // that one and leaves the rest, instead of narrowing to the one that was pressed.
      setEvery(false);
      setChosen(addable.filter((g) => g.id !== id).map((g) => g.id));
      return;
    }
    setChosen((cur) => (cur.includes(id) ? cur.filter((other) => other !== id) : [...cur, id]));
  };

  return (
    <>
      <span ref={anchor} className="play-on-anchor">
        <Button
          ref={pulseRef}
          variant={allPlay ? "default" : variant}
          size={size}
          busy={busy}
          disabled={disabled || !canPlay}
          aria-expanded={open}
          aria-haspopup="dialog"
          onClick={toggleOpen}
          icon={<Play size={14} weight="fill" />}
        >
          <span className="play-on-label">{label}</span>
          {canPlay && <CaretDown size={12} aria-hidden="true" />}
        </Button>
      </span>
      {status && <span className={s.status}>{status}</span>}
      <Popover anchor={anchor} open={open} onClose={() => setOpen(false)} label="Play on">
        <div className="stack play-on" data-effect={effect}>
          <h2 className="play-on-head">Play on</h2>
          {html && (
            <p className="play-on-note" role="note">
              A scene runs {SCENE_HTML_MAX} HTML effects at a time
            </p>
          )}
          {playing.length > 0 && (
            <p className="play-on-note" role="note">
              {playing.length === 1
                ? `${playing[0]} already plays it and keeps its own values.`
                : `${playing.length} groups already play it and keep their own values.`}
            </p>
          )}
          <div className="play-on-list" role="group" aria-label="Groups">
            {!html && (
              <div className="play-on-row">
                <Checkbox
                  checked={every}
                  label="Every group"
                  onToggle={() => {
                    // A second press takes the shortcut back: no group is chosen.
                    setEvery(!every);
                    setChosen([]);
                  }}
                />
                <span>Every group</span>
                <span className="mute play-on-count">{addable.length}</span>
              </div>
            )}
            {groups.map((g) => {
              const plays = playingSet.has(g.id);
              return (
                <div className="play-on-row" key={g.id}>
                  <Checkbox
                    checked={plays || every || chosen.includes(g.id)}
                    blocked={plays}
                    label={g.name}
                    title={plays ? "Already playing it here; it keeps its own values" : undefined}
                    onToggle={() => toggleGroup(g.id)}
                  />
                  <span className="one-line">{g.name}</span>
                  {plays && <span className="play-on-playing">Playing</span>}
                  <span className="mute play-on-count">{g.members.length}</span>
                </div>
              );
            })}
          </div>
          {/* A dialog's commit key sits at its right edge, where Windows users look for it. */}
          <div className={s.footer}>
            <Button variant="primary" size="sm" disabled={picked.length === 0} onClick={() => start(picked)}>
              Play
            </Button>
          </div>
        </div>
      </Popover>
    </>
  );
}
