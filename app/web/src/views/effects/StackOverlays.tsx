"use client";

// The builder's overlays (#257 phase 4), moved out of StackBuilder.tsx: the name prompt, the two
// effect popovers, the drag ghost with its hint, and the live region. Their markup and classes
// are unchanged. The unsaved-changes prompt is shared with the pattern editor and lives in
// `components/LeavePrompt.tsx`.

import { useMemo, useRef, type KeyboardEvent as ReactKeyboardEvent, type RefObject } from "react";
import { DotsSixVertical, X } from "@phosphor-icons/react";
import { Button, IconButton } from "@/components/Button";
import { Chip } from "@/components/Chip";
import { NameField } from "@/components/NameField";
import { OptionRow } from "@/components/OptionRow";
import { Popover } from "@/components/Popover";
import { Highlighted, matchEffect } from "@/components/Search";
import { Thumb } from "@/components/Thumb";
import { useFocusTrap } from "@/components/useFocusTrap";
import { useAltHeld } from "@/lib/useAltHeld";
import { SkeletonLines } from "@/components/Skeleton";
import { retryEffects, useSnap } from "@/lib/store";
import { isHtmlEffect } from "@/views/effects/stackDraft";
import type { EffectSummary } from "@/proto/EffectSummary";
import type { StackLayer } from "@/proto/StackLayer";
import type { DragState } from "@/lib/dragSession";
import { ErrorState } from "@/components/ErrorState";

/**
 * A label's access-key letter, underlined while Alt is held (#723, AK-25). The letter is the
 * one the control's `accessKey` names; without Alt the label is plain.
 */
function Mnemonic({ text, letter }: { text: string; letter: string }) {
  const at = text.toLowerCase().indexOf(letter.toLowerCase());
  if (at < 0) return <>{text}</>;
  return (
    <>
      {text.slice(0, at)}
      <u>{text[at]}</u>
      {text.slice(at + 1)}
    </>
  );
}

export function NameStackDialog({
  nameDraft,
  namingError,
  onChange,
  onEnter,
  onEscape,
  onCancel,
}: {
  nameDraft: string;
  namingError: string | null;
  onChange: (value: string) => void;
  onEnter: () => void;
  onEscape: () => void;
  onCancel: () => void;
}) {
  const panel = useRef<HTMLDivElement>(null);
  // The access keys' letters show their underline only while Alt is held (#723).
  const alt = useAltHeld();
  // A modal dialog owns the keyboard while it is open (#722): the name field takes it (the
  // hook leaves a child's own focus alone), Tab stays inside, Escape closes from any control,
  // not only the field, and closing gives the keyboard back to Save.
  useFocusTrap({ panelRef: panel, onEscape });
  return (
    <div className="rd-scrim" role="presentation">
      <div
        ref={panel}
        className="rd-picker rd-naming"
        role="dialog"
        aria-modal="true"
        aria-label="Name the stack"
        tabIndex={-1}
        data-alt={alt ? "true" : "false"}
      >
        <div className="rd-picker-head">
          <div>
            <h2>Name this stack</h2>
            <p>
              Up to 60 characters: letters, digits, spaces, - _ and . Use a name no other effect or stack has.
            </p>
          </div>
          <IconButton label="Close" icon={<X size={16} />} onClick={onCancel} />
        </div>
        {/* The label stays written while typing (#744): the placeholder is only an example. */}
        <label className="layer-field">
          <span>Stack name</span>
          <NameField
            value={nameDraft}
            label="Stack name"
            placeholder="Sunset glow"
            maxLength={60}
            invalid={namingError !== null}
            describedBy="stack-name-error"
            onChange={onChange}
            onEnter={onEnter}
            onEscape={onEscape}
          />
        </label>
        {namingError && (
          <ErrorState compact id="stack-name-error" error={namingError} />
        )}
        <div className="rd-picker-foot">
          <Button variant="primary" accessKey="s" aria-keyshortcuts="Alt+S" onClick={onEnter}>
            {alt ? <Mnemonic text="Save" letter="s" /> : "Save"}
          </Button>
          <Button variant="ghost" accessKey="c" aria-keyshortcuts="Alt+C" onClick={onCancel}>
            {alt ? <Mnemonic text="Cancel" letter="c" /> : "Cancel"}
          </Button>
        </div>
      </div>
    </div>
  );
}

export function ChooseEffectPopover({
  anchor,
  open,
  effects,
  pickedEffect,
  html,
  onChoose,
  onClose,
}: {
  anchor: RefObject<HTMLElement | null>;
  open: boolean;
  effects: EffectSummary[] | null;
  pickedEffect: string | null;
  html: number;
  onChoose: (effect: string) => void;
  onClose: () => void;
}) {
  const chooseList = useMemo(
    () =>
      (effects ?? [])
        .filter((effect) => !effect.id.startsWith("stack:"))
        .map((effect) => ({ effect, match: matchEffect("", effect.name, effect.description) }))
        .filter((row): row is { effect: EffectSummary; match: NonNullable<typeof row.match> } => row.match !== null),
    [effects],
  );
  // Loading, empty and failed are three different lines in the list's own room (#734): a null
  // list with the read's error standing is a failure with a Retry, without one it is a wait.
  const effectsError = useSnap((snap) => snap.effectsError);
  return (
    <Popover
      anchor={anchor}
      open={open}
      onClose={onClose}
      label="Choose effect"
      className="rd-add-layer rd-choose-effect"
    >
      <div className="stack rd-add-layer-body">
        {effects === null && effectsError !== null ? (
          <div className="rd-choose-state">
            <p className="dim">The effect list could not be read</p>
            <Button size="sm" onClick={() => void retryEffects()}>
              Retry
            </Button>
          </div>
        ) : effects === null ? (
          <div aria-busy="true">
            <SkeletonLines rows={3} />
            <span className="sr-only" role="status">
              Loading effects
            </span>
          </div>
        ) : chooseList.length === 0 ? (
          <p className="dim">No effects match</p>
        ) : (
        <ul className="rd-add-list" role="listbox" aria-label="Effects to choose">
          {chooseList.map((row) => {
            const full = html > 0 && !isHtmlEffect(pickedEffect ?? "") && isHtmlEffect(row.effect.id);
            return (
              <li key={row.effect.id}>
                <button
                  type="button"
                  className="rd-add-row"
                  role="option"
                  aria-selected={pickedEffect === row.effect.id}
                  onClick={() => {
                    onChoose(row.effect.id);
                    onClose();
                  }}
                >
                  <Thumb id={row.effect.id} size="sm" label={row.effect.name} />
                  <span className="rd-add-text">
                    <span className="rd-add-name">
                      <Highlighted text={row.effect.name} ranges={row.match.ranges} />
                    </span>
                    <span className="rd-add-desc">{full ? "HTML layers are full" : row.effect.description}</span>
                  </span>
                  {isHtmlEffect(row.effect.id) && <Chip html>HTML</Chip>}
                </button>
              </li>
            );
          })}
        </ul>
        )}
      </div>
    </Popover>
  );
}

export function MaskPickerPopover({
  anchor,
  open,
  layers,
  maskFor,
  leads,
  rest,
  active,
  listRef,
  refusalOf,
  onChoose,
  onClose,
  onKey,
}: {
  anchor: RefObject<HTMLElement | null>;
  open: boolean;
  layers: StackLayer[];
  maskFor: string | null;
  leads: EffectSummary[];
  rest: EffectSummary[];
  active: number;
  listRef: RefObject<HTMLUListElement | null>;
  refusalOf: (effect: EffectSummary) => string | null;
  onChoose: (effect: string) => void;
  onClose: () => void;
  onKey: (event: ReactKeyboardEvent<HTMLUListElement>) => void;
}) {
  const choices = [...leads, ...rest];
  const row = (effect: EffectSummary, index: number) => {
    const refusal = refusalOf(effect);
    const current = layers.find((layer) => layer.id === maskFor)?.mask?.effect === effect.id;
    return (
      <li key={effect.id}>
        <OptionRow
          id={`mask-option-${effect.id}`}
          active={index === active}
          selected={current}
          disabled={refusal !== null}
          title={refusal ?? undefined}
          onSelect={() => onChoose(effect.id)}
          leading={<Thumb id={effect.id} size="sm" label={effect.name} />}
          name={effect.name}
          description={refusal ?? effect.description}
          trailing={isHtmlEffect(effect.id) ? <Chip html>HTML</Chip> : undefined}
        />
      </li>
    );
  };
  return (
    <Popover
      anchor={anchor}
      open={open}
      onClose={onClose}
      label="Choose a mask"
      className="rd-add-layer rd-mask-picker"
    >
      <div className="stack rd-add-layer-body">
        <p className="rd-mask-picker-note">
          A mask&apos;s picture decides where the layer shows. These six read best as masks.
        </p>
        <ul
          ref={listRef}
          className="rd-add-list"
          role="listbox"
          aria-label="Effects to use as a mask"
          tabIndex={-1}
          aria-activedescendant={choices[active] ? `mask-option-${choices[active]!.id}` : undefined}
          onKeyDown={onKey}
        >
          <li className="rd-add-group" aria-hidden="true">
            Good as a mask
          </li>
          {leads.map((effect, index) => row(effect, index))}
          <li className="rd-add-group" aria-hidden="true">
            More
          </li>
          {rest.map((effect, index) => row(effect, leads.length + index))}
        </ul>
      </div>
    </Popover>
  );
}

export function DragGhost({ drag }: { drag: DragState }) {
  const source = drag.source;
  if (!source || !drag.point) return null;
  return (
    <div
      className="rd-drag-ghost"
      data-kind={source.kind}
      style={{ left: `${drag.point.x + 12}px`, top: `${drag.point.y + 12}px` }}
      aria-hidden="true"
    >
      {source.kind === "layer" ? (
        <span className="rd-drag-ghost-grip">
          <DotsSixVertical size={16} />
        </span>
      ) : (
        <Thumb id={source.effect} size="sm" label={source.name} live />
      )}
      <span className="rd-drag-ghost-name">{source.name}</span>
      {source.kind === "mask" && <span className="rd-drag-ghost-tag">Mask</span>}
    </div>
  );
}

export function DragHint({ drag }: { drag: DragState }) {
  if (!drag.source || !drag.point || !drag.hint) return null;
  // Why a mask cannot land here: the words follow the pointer, and the live region says them too.
  return (
    <p className="rd-drag-hint" style={{ left: `${drag.point.x + 12}px`, top: `${drag.point.y + 48}px` }} aria-hidden="true">
      {drag.hint}
    </p>
  );
}

export function LiveRegion({ announce }: { announce: string }) {
  return (
    <p className="sr-only rd-live" role="status" aria-live="polite" aria-atomic="true">
      {announce}
    </p>
  );
}
