"use client";

import { cutFocus } from "@/components/AppTooltip";
import { useEffect, useId, useRef, useState } from "react";
import {
  ArrowCounterClockwise,
  CopySimple,
  DotsThree,
  PencilSimple,
  Plus,
  Trash,
} from "@phosphor-icons/react";
import { Button, IconButton } from "@/components/Button";
import { Chip } from "@/components/Chip";
import { useSuccessPulse } from "@/components/Motion";
import { NameField } from "@/components/NameField";
import { Panel } from "@/components/Panel";
import { Popover } from "@/components/Popover";
import { presetFailure, type Doing, type Failure } from "@/lib/errors";
import { diffProps, nameTaken } from "@/lib/presetMatch";
import type { RunningPreset } from "@/lib/runningPreset";
import type { Preset } from "@/proto/Preset";
import type { PropertyDef } from "@/proto/PropertyDef";
import type { Props } from "@/proto/props";
import { ErrorState } from "@/components/ErrorState";
import s from "@/views/PresetStrip.module.css";

/** What the name field is for: a new preset from the live values, or a rename. */
type Naming = { kind: "save" } | { kind: "saveAs" } | { kind: "rename"; name: string };


/** How many changes the diff line spells out before it says "+N more". */
const DIFF_SHOWN = 2;

/**
 * The effect's presets as keys: the built-in ones, then the owner's, then "Save current".
 *
 * Under the keys sit two lines of fixed height, so no state moves the page. The first (36 px)
 * says what the lights are running ("Matches Storm", "Custom values"), or, when the live values
 * differ from the running preset, "Changed from Storm" with Update, Save as new and Reset, or
 * holds the name field while a name is typed, or a Save key that spins while it is sent. The second (22 px) prints the
 * change ("Speed 8 to 35") or, when something was refused, the reason.
 *
 * The strip owns only what it shows (the name field, the open menu). Every change goes out
 * through a callback that returns when the daemon has answered; a callback that throws leaves
 * the field open with the message under it. A preset that was deleted says so in the notification
 * lane, with its Undo key (#366): the strip holds no message of its own that comes and goes.
 */
export function PresetStrip({
  builtIn,
  user,
  defs,
  live,
  running,
  disabled,
  onApply,
  onSave,
  onUpdate,
  onReset,
  onRename,
  onDuplicate,
  onDelete,
}: {
  builtIn: Preset[];
  user: Preset[];
  defs: PropertyDef[];
  /** The values on the lights now. */
  live: Props;
  running: RunningPreset | null;
  disabled?: boolean;
  onApply: (name: string) => Promise<void>;
  /** Saves the live values under a new name. */
  onSave: (name: string) => Promise<void>;
  /** Overwrites a user preset with the live values. */
  onUpdate: (name: string) => Promise<void>;
  onReset: (name: string) => Promise<void>;
  onRename: (name: string, to: string) => Promise<void>;
  onDuplicate: (name: string) => Promise<void>;
  onDelete: (name: string) => Promise<void>;
}) {
  const errorId = useId();
  const [naming, setNaming] = useState<Naming | null>(null);
  const [value, setValue] = useState("");
  const [working, setWorking] = useState<Doing | null>(null);
  const [error, setError] = useState<Failure | null>(null);
  // The name being saved, shown as a held key at the end of the owner's presets.
  const [saving, setSaving] = useState<string | null>(null);
  const [menu, setMenu] = useState<{ name: string } | null>(null);
  const menuAnchor = useRef<HTMLElement | null>(null);
  // One pulse on the Save chip when a preset lands (issue #187, rule 6).
  const { el: savePulseEl, fire: pulseSave } = useSuccessPulse();
  const scroller = useRef<HTMLDivElement>(null);
  const busy = working !== null;

  // The keys sit in one scrolling line when they overflow: the lit key is brought into view.
  useEffect(() => {
    const box = scroller.current;
    const lit = box?.querySelector<HTMLElement>('[aria-pressed="true"]');
    if (!box || !lit || box.scrollWidth <= box.clientWidth) return;
    const left = lit.offsetLeft - box.offsetLeft;
    const right = left + lit.offsetWidth;
    if (left < box.scrollLeft) box.scrollTo({ left: left - 8, behavior: "smooth" });
    else if (right > box.scrollLeft + box.clientWidth) {
      box.scrollTo({ left: right - box.clientWidth + 8, behavior: "smooth" });
    }
  }, [running?.name, user.length]);

  const everyName = [builtIn, user];
  // A built-in wins over a user preset of the same name, in any case (#936 A-120): the
  // daemon looks built-ins up first, so the shadowed user preset is never the running
  // one. It must not light, and Update must never be offered for it.
  const shadowedOf = (p: Preset) =>
    builtIn.some((b) => b.name.toLowerCase() === p.name.toLowerCase());
  const runningBuiltIn = running
    ? (builtIn.find((p) => p.name === running.name) ??
      builtIn.find((p) => p.name.toLowerCase() === running.name.toLowerCase()))
    : undefined;
  const runningUser =
    running && !runningBuiltIn ? user.find((p) => p.name === running.name) : undefined;
  const runningAny = runningBuiltIn ?? runningUser;
  const changes = running?.modified && runningAny ? diffProps(defs, runningAny.props, live) : [];
  const changeText = (() => {
    const shown = changes
      .slice(0, DIFF_SHOWN)
      .map((c) => `${c.label} ${c.from} to ${c.to}`)
      .join(", ");
    return changes.length > DIFF_SHOWN ? `${shown} +${changes.length - DIFF_SHOWN} more` : shown;
  })();

  const open = (n: Naming) => {
    setError(null);
    setMenu(null);
    setNaming(n);
    setValue(n.kind === "rename" ? n.name : "");
  };
  const close = () => {
    setNaming(null);
    setValue("");
    setError(null);
  };

  /** Runs one change. A refusal prints under the line; the field stays open to be fixed. */
  const attempt = async (doing: Doing, fn: () => Promise<void>, held?: string): Promise<boolean> => {
    setWorking(doing);
    setError(null);
    if (held) setSaving(held);
    try {
      await fn();
      return true;
    } catch (e) {
      setError(presetFailure(e, doing));
      return false;
    } finally {
      setWorking(null);
      setSaving(null);
    }
  };

  const submit = async () => {
    if (!naming || busy) return;
    const name = value.trim();
    if (name.length === 0) {
      setError("Give the preset a name.");
      return;
    }
    const except = naming.kind === "rename" ? naming.name : undefined;
    if (naming.kind === "rename" && name === naming.name) {
      close();
      return;
    }
    if (nameTaken(name, everyName, except)) {
      setError(`${name} is already a preset of this effect.`);
      return;
    }
    const ok =
      naming.kind === "rename"
        ? await attempt("rename", () => onRename(naming.name, name))
        : await attempt("save", () => onSave(name), name);
    // One pulse on the Save chip when a preset lands (issue #187, rule 6):
    // a rename is not a save, so it never pulses.
    // A save or a save-as pulses the Save chip; a rename does not.
    if (ok && naming.kind !== "rename") pulseSave();
    if (ok) close();
  };

  const doUpdate = async () => {
    if (running) await attempt("update", () => onUpdate(running.name));
  };
  const doReset = async () => {
    if (running) await attempt("apply", () => onReset(running.name));
  };

  const chipFor = (p: Preset, mine: boolean) => {
    // A built-in preset added under a name this owner's preset already uses wins: the daemon
    // looks up built-ins first, so the user's key cannot be reached until it is renamed.
    const shadowed = mine && shadowedOf(p);
    const lit = !shadowed && running?.name === p.name;
    const marked = lit && running.modified;
    const chip = (
      <Chip
        key={`${mine ? "user" : "builtin"}:${p.name}`}
        label={`Apply preset ${p.name}${marked ? " (modified)" : ""}${shadowed ? " (shadowed)" : ""}`}
        pressed={lit}
        marked={marked}
        title={shadowed ? "A built-in preset now has this name; the built-in wins" : undefined}
        onClick={() => {
          setError(null);
          void attempt("apply", () => onApply(p.name));
        }}
      >
        {p.name}
        {shadowed && <span className="preset-shadowed">shadowed</span>}
      </Chip>
    );
    if (!mine) return chip;
    return (
      <span className="preset-key" key={`user:${p.name}`} data-lit={lit ? "true" : "false"}>
        {chip}
        <span className="preset-more" onClickCapture={(e) => (menuAnchor.current = e.currentTarget)}>
          <IconButton
            size="sm"
            label={`Actions for ${p.name}`}
            icon={<DotsThree size={16} weight="bold" />}
            onClick={() => setMenu({ name: p.name })}
          />
        </span>
      </span>
    );
  };

  const saveWord = working === "save" || working === "update" || working === "rename";

  const changeList = changes.map((c) => `${c.label} ${c.from} to ${c.to}`).join("\n");

  // The line under the keys: naming, changes, or a plain statement. Always the same height.
  let line;
  if (naming) {
    const verb = naming.kind === "rename" ? "Rename" : "Save";
    line = (
      <>
        {/* The field keeps its name once something is typed: the prompt is only an example. */}
        <span className={s.naming}>
          <span className={s.namingLabel} aria-hidden="true">
            {naming.kind === "rename" ? "New name" : "Preset name"}
          </span>
          <NameField
            value={value}
            label={naming.kind === "rename" ? `New name for ${naming.name}` : "Preset name"}
            placeholder={naming.kind === "rename" ? "e.g. Slow dusk" : "e.g. Warm dusk"}
            disabled={busy}
            invalid={error !== null}
            describedBy={error ? errorId : undefined}
            onChange={(v) => {
              setValue(v);
              setError(null);
            }}
            onEnter={() => void submit()}
            onEscape={close}
          />
        </span>
        {/* The keys stay where they are while the save is sent: Save wears the busy spinner and
            Cancel waits, so nothing under the pointer is replaced by a word. */}
        <>
          <Button variant="primary" size="sm" busy={saveWord} onClick={() => void submit()}>
            {verb}
          </Button>
          <Button variant="ghost" size="sm" disabled={saveWord} onClick={close}>
            Cancel
          </Button>
        </>
      </>
    );
  } else if (running?.modified) {
    line = (
      <>
        <span ref={cutFocus} className="preset-diff" data-tip={`Changed from ${running.name}`} data-tip-cut="">
          <span className="preset-diff-led" aria-hidden="true" />
          <span className="preset-diff-words">
            <span className="preset-status preset-changed">
              Changed from <span className="preset-status-name">{running.name}</span>
            </span>
            {/* Inside the line's own height: a slider under this card moves the values, so a line
                that came and went here would move the slider under the pointer. */}
            {changes.length > 0 && (
              <span className="preset-note" data-tip={changeList} aria-description={changeList} tabIndex={0}>
                {changeText}
              </span>
            )}
          </span>
        </span>
        <span className="preset-actions">
          {runningUser && (
            <Button
              variant="primary"
              size="sm"
              busy={working === "update"}
              disabled={(busy && working !== "update") || disabled}
              aria-label={`Update ${running.name}`}
              onClick={() => void doUpdate()}
            >
              Update
            </Button>
          )}
          <IconButton
            label="Save as new preset"
            icon={<Plus size={16} />}
            disabled={busy}
            onClick={() => open({ kind: "saveAs" })}
          />
          <IconButton
            label={`Reset to ${running.name}`}
            icon={<ArrowCounterClockwise size={16} />}
            busy={working === "apply"}
            disabled={busy && working !== "apply"}
            onClick={() => void doReset()}
          />
        </span>
      </>
    );
  } else {
    line = (
      <span className="preset-status">
        {running ? (
          <>
            Matches <span className="preset-status-name">{running.name}</span>
          </>
        ) : (
          "Custom values"
        )}
      </span>
    );
  }

  const menuPreset = menu ? user.find((p) => p.name === menu.name) : undefined;

  return (
    <Panel title="Presets">
      <div className="preset-strip">
        <div className="preset-chips" role="group" aria-label="Presets" ref={scroller}>
          {builtIn.map((p) => chipFor(p, false))}
          {builtIn.length > 0 && user.length + (saving ? 1 : 0) > 0 && <span className="preset-rule" aria-hidden="true" />}
          {user.map((p) => chipFor(p, true))}
          {saving && !user.some((p) => p.name === saving) && (
            <Chip pending pressed label={`Saving ${saving}`} onClick={() => undefined}>
              {saving}
            </Chip>
          )}
          <Chip
            ref={savePulseEl}
            className="chip-add"
            icon={<Plus size={14} weight="bold" />}
            pressed={naming?.kind === "save"}
            label="Save current values as a preset"
            onClick={() => (naming?.kind === "save" ? close() : open({ kind: "save" }))}
          >
            Save current
          </Chip>
        </div>
        <div className="preset-line" data-mode={naming ? "naming" : running?.modified ? "modified" : "idle"}>
          {line}
        </div>
        {error !== null && <ErrorState compact className="preset-error" id={errorId} error={error} />}
      </div>

      <Popover
        anchor={menuAnchor}
        open={menu !== null && menuPreset !== undefined}
        onClose={() => setMenu(null)}
        label={menu ? `Actions for ${menu.name}` : undefined}
        className="preset-menu"
      >
        {menu && menuPreset && (
          <div className="preset-menu-list">
            <Button
              variant="ghost"
              size="sm"
              icon={<PencilSimple size={16} />}
              onClick={() => open({ kind: "rename", name: menu.name })}
            >
              Rename
            </Button>
            <Button
              variant="ghost"
              size="sm"
              icon={<CopySimple size={16} />}
              onClick={() => {
                const name = menu.name;
                setMenu(null);
                void attempt("duplicate", () => onDuplicate(name));
              }}
            >
              Duplicate
            </Button>
            {/* No question first: the delete is reversible for eight seconds in the
                notification lane, and the question would protect nothing it does not (ER2). */}
            <Button
              variant="ghost"
              size="sm"
              icon={<Trash size={16} />}
              onClick={() => {
                const name = menu.name;
                setMenu(null);
                void attempt("delete", () => onDelete(name));
              }}
            >
              Delete
            </Button>
          </div>
        )}
      </Popover>
    </Panel>
  );
}
