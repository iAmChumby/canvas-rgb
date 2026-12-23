"use client";

// The builder's layer stack (#257 phase 4): the rows, their grips, masks and eye keys, moved out
// of StackBuilder.tsx unchanged. The list is drawn top first; the draft is bottom first.

import { Fragment, useRef, type KeyboardEvent as ReactKeyboardEvent, type PointerEvent as ReactPointerEvent } from "react";
import { ArrowDown, ArrowUp, CircleHalf, DotsSixVertical, Eye, EyeSlash, PencilSimple } from "@phosphor-icons/react";
import { Button, IconButton } from "@/components/Button";
import { useRovingList } from "@/lib/useRovingList";
import { MaskChip } from "@/views/effects/MaskChip";
import { NameField } from "@/components/NameField";
import { Thumb } from "@/components/Thumb";
import { blendOf, layerLabel } from "@/views/effects/layerText";
import { areaName, statusWords } from "@/views/effects/stackDraft";
import type { DragState } from "@/lib/dragSession";
import type { DeviceInfo } from "@/proto/DeviceInfo";
import type { EffectSummary } from "@/proto/EffectSummary";
import type { GroupCanvas } from "@/lib/groupCanvas";
import type { PropertySchema } from "@/proto/PropertySchema";
import type { StackLayer } from "@/proto/StackLayer";
import type { StackLayerStatus } from "@/proto/StackLayerStatus";
import { ErrorState } from "@/components/ErrorState";
import styles from "./LayerList.module.css";

export function LayerList({
  layers,
  picked,
  statuses,
  schemas,
  effects,
  canvas,
  devices,
  drag,
  isLifted,
  insertAt,
  renaming,
  renameText,
  renameProblem,
  onPick,
  onGripDown,
  onGripKey,
  onReorder,
  onToggleVisible,
  onBeginRename,
  onRenameText,
  onRenameCommit,
  onRenameEscape,
  onRemoveMask,
  onOpenMaskPicker,
}: {
  layers: StackLayer[];
  picked: string | null;
  statuses: Record<string, StackLayerStatus>;
  schemas: Record<string, PropertySchema | null>;
  effects: EffectSummary[] | null;
  canvas: GroupCanvas | null;
  devices: DeviceInfo[] | null;
  drag: DragState;
  isLifted: () => boolean;
  insertAt: number | null;
  renaming: string | null;
  renameText: string;
  renameProblem: string | null;
  onPick: (id: string | null) => void;
  onGripDown: (layer: StackLayer, event: ReactPointerEvent<HTMLButtonElement>) => void;
  onGripKey: (layer: StackLayer, event: ReactKeyboardEvent<HTMLButtonElement>) => void;
  onReorder: (id: string, to: number) => void;
  onToggleVisible: (id: string) => void;
  onBeginRename: (layer: StackLayer) => void;
  onRenameText: (value: string) => void;
  onRenameCommit: () => void;
  onRenameEscape: () => void;
  onRemoveMask: (id: string) => void;
  onOpenMaskPicker: (id: string, anchor: HTMLElement) => void;
}) {
  const count = layers.length;
  const listRef = useRef<HTMLOListElement>(null);
  // The rows are one Tab stop (#723): the arrows move focus between them and write nothing.
  // The rows are drawn top first, so the picked layer's place is its place in that order.
  const drawn = [...layers].reverse();
  const pickedAt = drawn.findIndex((l) => l.id === picked);
  const roving = useRovingList({
    container: listRef,
    count,
    axis: "vertical",
    active: pickedAt < 0 ? 0 : pickedAt,
    item: "li[data-layer-id]",
  });
  if (count === 0) {
    return (
      <div className="rd-layers-empty">
        <p>No layers yet. Pick an effect from the library, or start with a stack: a set of effect layers that play together.</p>
      </div>
    );
  }
  return (
    <ol
      ref={listRef}
      className={`layer-list ${styles.list}`}
      aria-label="Layers, top first"
      onKeyDown={(event) => {
        // While a row is lifted for a keyboard drag the arrows belong to the drag.
        if (isLifted()) return;
        // A field inside a row keeps its arrows: they move the caret, not the focus.
        if ((event.target as HTMLElement).closest("input, textarea, select, [contenteditable='true']")) return;
        roving.onKeyDown(event);
      }}
    >
      {drawn.map((layer) => {
        const status = statuses[layer.id];
        const words = statusWords(status?.status, status?.last_ms);
        const index = layers.indexOf(layer);
        return (
          <Fragment key={layer.id}>
            {insertAt === index + 1 && <li className="rd-insert-line" aria-hidden="true" />}
            <li
              className={`layer-row ${styles.row}`}
              data-layer-id={layer.id}
              data-layer-index={index}
              data-selected={layer.id === picked ? "true" : "false"}
              data-hidden={layer.visible ? "false" : "true"}
              data-dragging={drag.source?.kind === "layer" && drag.source.id === layer.id ? "true" : "false"}
              data-mask-target={drag.target?.kind === "maskLayer" && drag.target.id === layer.id ? "true" : undefined}
              aria-current={layer.id === picked ? "true" : undefined}
              onClick={() => onPick(layer.id)}
              onKeyDown={(event) => {
                // A row is in the tab order so the picked layer can be changed from
                // the keyboard; the grip's own keys reorder it, and F2 renames it
                // (#724). No single key deletes a layer from its row (#737): the
                // inspector's Delete button is the way, and it offers Undo.
                if (event.target !== event.currentTarget) return;
                if (event.key === "Enter" || event.key === " ") {
                  event.preventDefault();
                  onPick(layer.id);
                  return;
                }
                if (event.key === "F2") {
                  event.preventDefault();
                  onBeginRename(layer);
                }
              }}
            >
              <button
                type="button"
                className="layer-grip"
                aria-label={`Reorder ${layer.name}`}
                data-tip="Drag to reorder, or press Space; Ctrl+↑/↓ on the keyboard"
                aria-description="Drag to reorder, or press Space; Ctrl+↑/↓ on the keyboard"
                onPointerDown={(event) => onGripDown(layer, event)}
                onKeyDown={(event) => {
                  if (isLifted()) return;
                  // Ctrl+Arrow is the grip's own key, with nothing else held: the plain arrows
                  // are the list's (they move the focus) and the other chords are the page's.
                  if (event.key !== "ArrowUp" && event.key !== "ArrowDown") {
                    onGripKey(layer, event);
                    return;
                  }
                  if (!event.ctrlKey || event.altKey || event.metaKey || event.shiftKey) {
                    onGripKey(layer, event);
                    return;
                  }
                  // At an end there is no write, but the key is still the grip's.
                  event.preventDefault();
                  const at = drawn.findIndex((l) => l.id === layer.id);
                  if (event.key === "ArrowUp" && index < count - 1) {
                    onReorder(layer.id, index + 1);
                    // The Tab stop goes with the row: Tab comes back to where it moved.
                    roving.stopAt(at - 1);
                  } else if (event.key === "ArrowDown" && index > 0) {
                    onReorder(layer.id, index - 1);
                    roving.stopAt(at + 1);
                  }
                }}
              >
                <DotsSixVertical size={16} aria-hidden="true" />
              </button>
              <span className="layer-thumbs">
                <Thumb
                  id={layer.effect}
                  size="sm"
                  label={layerLabel(schemas, effects, layer.effect) ?? "Effect"}
                />
                {layer.mask && (
                  <MaskChip
                    layerName={layer.name}
                    effect={layer.mask.effect}
                    label={layerLabel(schemas, effects, layer.mask.effect) ?? "Effect"}
                    onChange={(anchor) => {
                      onPick(layer.id);
                      onOpenMaskPicker(layer.id, anchor);
                    }}
                    onRemove={() => onRemoveMask(layer.id)}
                  />
                )}
              </span>
              <span className="layer-text">
                {renaming === layer.id ? (
                  <div onClick={(event) => event.stopPropagation()}>
                    <NameField
                      value={renameText}
                      label={`Rename ${layer.name}`}
                      commitOnBlur
                      maxLength={40}
                      invalid={renameProblem !== null}
                      describedBy="layer-name-error"
                      onChange={onRenameText}
                      onEnter={onRenameCommit}
                      onEscape={onRenameEscape}
                    />
                    {renameProblem && (
                      <ErrorState compact id="layer-name-error" error={renameProblem} />
                    )}
                  </div>
                ) : (
                  <span
                    className="layer-name"
                    data-tip="Double-click to rename"
                    onDoubleClick={(event) => {
                      event.stopPropagation();
                      onBeginRename(layer);
                    }}
                  >
                    {layer.name}
                  </span>
                )}
                <span className={`layer-meta${words ? " layer-warn" : ""}`}>
                  {words ?? `${blendOf(layer.blend)} ${layer.opacity}% · ${areaName(layer.area, canvas, devices)}`}
                </span>
              </span>
              {/* One group, so a narrow list wraps the keys under the name, never over it. */}
              <span className="layer-keys">
                {!layer.mask && (
                  <Button
                    size="sm"
                    variant="ghost"
                    icon={<CircleHalf size={15} />}
                    aria-label={`Add a mask to ${layer.name}`}
                    title={`Add a mask to ${layer.name}`}
                    onClick={(event) => {
                      event.stopPropagation();
                      onPick(layer.id);
                      onOpenMaskPicker(layer.id, event.currentTarget);
                    }}
                  >
                    <span className="rd-btn-text" data-short="Mask">Add mask</span>
                  </Button>
                )}
                <IconButton
                  label={`Rename layer ${layer.name}`}
                  size="sm"
                  icon={<PencilSimple size={14} />}
                  onClick={() => onBeginRename(layer)}
                />
                <IconButton
                  label={`Move ${layer.name} up`}
                  size="sm"
                  disabled={index >= count - 1}
                  icon={<ArrowUp size={14} />}
                  onClick={() => onReorder(layer.id, index + 1)}
                />
                <IconButton
                  label={`Move ${layer.name} down`}
                  size="sm"
                  disabled={index <= 0}
                  icon={<ArrowDown size={14} />}
                  onClick={() => onReorder(layer.id, index - 1)}
                />
                <IconButton
                  label={layer.visible ? `Hide ${layer.name}` : `Show ${layer.name}`}
                  icon={layer.visible ? <Eye size={16} /> : <EyeSlash size={16} />}
                  pressed={!layer.visible}
                  onClick={() => onToggleVisible(layer.id)}
                />
              </span>
            </li>
          </Fragment>
        );
      })}
      {insertAt === 0 && <li className="rd-insert-line" aria-hidden="true" />}
    </ol>
  );
}
