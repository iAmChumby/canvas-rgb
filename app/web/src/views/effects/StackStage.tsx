"use client";

// The builder's stage panel (#257 phase 4): the picture, its tools, the foot that starts a draft
// or says what the preview is doing. Moved out of StackBuilder.tsx unchanged.

import { useState } from "react";
import { Lightbulb, Play, X } from "@phosphor-icons/react";
import { Button, IconButton } from "@/components/Button";
import { Panel } from "@/components/Panel";
import { Stage, StageTools } from "@/views/effects/Stage";
import type { DraftState } from "@/views/effects/useDraftOnLights";
import type { DragState } from "@/lib/dragSession";
import type { DeviceInfo } from "@/proto/DeviceInfo";
import type { GroupCanvas } from "@/lib/groupCanvas";
import type { LayerArea } from "@/proto/LayerArea";
import type { PropertySchema } from "@/proto/PropertySchema";
import type { PropValue } from "@/proto/PropValue";
import type { Stack } from "@/proto/Stack";
import type { StackLayer } from "@/proto/StackLayer";
import { ErrorState } from "@/components/ErrorState";
import type { Failure } from "@/lib/errors";

export function StackStage({
  draft,
  canvas,
  devices,
  pickedLayer,
  parts,
  onParts,
  onSelect,
  onAreaChange,
  onAreaChangeEnd,
  onAreaCancel,
  onDragActive,
  onDelete,
  onDuplicate,
  onMakeRect,
  drag,
  dragWords,
  schema,
  onPropChange,
  onPropChangeEnd,
  onHandleDragStart,
  onHandleCancel,
  previewError,
  draftError,
  feedProblem,
  previewTaken,
  previewApplied,
  onRetakePreview,
  onDismissPreviewTaken,
  onRetryPreview,
  count,
  fpsTarget,
  htmlBudget,
  html,
  draftState,
  expiresIn,
  startDraft,
  stopDraft,
  onLights,
}: {
  draft: Stack;
  canvas: GroupCanvas | null;
  devices: DeviceInfo[] | null;
  pickedLayer: StackLayer | null;
  parts: boolean;
  onParts: (next: boolean) => void;
  onSelect: (id: string | null) => void;
  onAreaChange: (area: LayerArea, run: string, hold: boolean) => void;
  onAreaChangeEnd: () => void;
  onAreaCancel?: () => void;
  onDragActive: (active: boolean) => void;
  onDelete: (id: string) => void;
  onDuplicate: (id: string) => void;
  onMakeRect: (id: string) => void;
  drag: DragState;
  dragWords: string | null;
  schema: PropertySchema | null;
  onPropChange: (id: string, key: string, value: PropValue, run: string, hold: boolean) => void;
  onPropChangeEnd: () => void;
  /** A frame-handle drag/scrub began: the builder snapshots so a cancel can restore it (#916). */
  onHandleDragStart?: () => void;
  /** A frame-handle drag was abandoned: the builder restores the snapshot, leaving no undo step. */
  onHandleCancel?: () => void;
  previewError: Failure | null;
  draftError: Failure | null;
  feedProblem: string | null;
  /** Another window took the preview: the picture no longer follows the edits. */
  previewTaken: boolean;
  /** How many preview answers have applied: a paused picture repaints on each (A-115). */
  previewApplied: number;
  onRetakePreview: () => void;
  onDismissPreviewTaken: () => void;
  onRetryPreview: () => void;
  count: number;
  fpsTarget: number;
  htmlBudget: number;
  html: number;
  draftState: DraftState;
  expiresIn: number;
  startDraft: () => void;
  stopDraft: () => void;
  /** The stack last saved and started on the lights: the foot says so instead of "preview only". */
  onLights: string | null;
}) {
  // AK-56: the picture loops at 15 fps beside the inspector and the code, so it always has a
  // visible stop. The state lives here; the frames are gated in Stage.
  const [paused, setPaused] = useState(false);
  return (
    <Panel
      className="rd-stack-stage"
      title={canvas && canvas.id !== "all" ? `Preview · ${canvas.name}` : "Preview"}
      actions={
        <StageTools
          parts={parts}
          onParts={onParts}
          paused={paused}
          onPause={() => setPaused((current) => !current)}
        />
      }
    >
      <Stage
        feedFailed={feedProblem !== null || previewError !== null}
        stack={draft}
        canvas={canvas}
        devices={devices}
        picked={pickedLayer}
        parts={parts}
        onSelect={onSelect}
        onAreaChange={onAreaChange}
        onAreaChangeEnd={onAreaChangeEnd}
        onAreaCancel={onAreaCancel}
        onDragActive={onDragActive}
        onDelete={onDelete}
        onDuplicate={onDuplicate}
        onMakeRect={onMakeRect}
        drop={
          drag.source?.kind === "effect" || (drag.source?.kind === "mask" && drag.target)
            ? { target: drag.target, words: dragWords }
            : null
        }
        dragging={drag.source !== null}
        schema={pickedLayer ? schema : null}
        onPropChange={onPropChange}
        onPropChangeEnd={onPropChangeEnd}
        onHandleDragStart={onHandleDragStart}
        onHandleCancel={onHandleCancel}
        paused={paused}
        repaintTick={previewApplied}
      />
      {draftState === "off" ? (
        <div className="rd-stage-foot">
          {previewError || draftError || feedProblem ? (
            <ErrorState
              compact
              context={
                previewError ? "The preview stopped:" : draftError ? "Try on the lights failed:" : "The preview is not showing:"
              }
              error={previewError ?? draftError ?? feedProblem}
              next={
                !previewError && !draftError && feedProblem
                  ? "Close the other window to see it again."
                  : undefined
              }
            />
          ) : (
            <span className="note">
              {count === 0
                ? "An empty stack runs nothing; the lights keep their effect."
                : onLights
                  ? `On the lights: ${onLights}.`
                  : "Preview only — nothing is on the lights."}
            </span>
          )}
          <span className="row-wrap">
            {fpsTarget > 50 && html > 0 && (
              <span className="rd-budget-note">
                At {fpsTarget} fps an HTML layer&apos;s budget is {htmlBudget.toFixed(1)} ms; a heavy one will be
                held.
              </span>
            )}
            {previewError && (
              <Button size="sm" variant="ghost" onClick={onRetryPreview}>
                Try the preview again
              </Button>
            )}
            <Button
              size="sm"
              icon={<Play size={15} />}
              aria-label="Try on the lights"
              disabled={count === 0}
              title={count === 0 ? "Add a layer first" : "Try on the lights"}
              onClick={startDraft}
            >
              <span className="rd-btn-text">Try on the lights</span>
            </Button>
          </span>
        </div>
      ) : (
        <div className="rd-stage-foot rd-draft-foot" data-state={draftState} role="status">
          <span className="eff-draft-mark" data-state={draftState} aria-hidden="true" />
          <span className="note">
            {draftState === "starting"
              ? "Trying on the lights"
              : draftState === "running"
                ? "On the lights"
                : draftState === "expiring"
                  ? `On the lights, expiring in ${expiresIn}s`
                  : draftState === "restoring"
                    ? "Restoring the previous effect"
                    : "The previous effect could not be restored."}
          </span>
          <span className="row-wrap">
            {draftState === "restore-error" ? (
              <Button size="sm" icon={<Lightbulb size={14} />} onClick={stopDraft}>
                Retry
              </Button>
            ) : (
              <Button size="sm" variant="ghost" busy={draftState === "restoring"} onClick={stopDraft}>
                Stop
              </Button>
            )}
          </span>
        </div>
      )}
      {previewTaken && (
        <div className="rd-preview-taken" role="status">
          <span className="eff-note">This preview stopped following your changes; another window has it.</span>
          <span className="row-wrap">
            <Button size="sm" variant="ghost" onClick={onRetakePreview}>
              Take the preview back
            </Button>
            <IconButton
              label="Dismiss the note"
              size="sm"
              icon={<X size={14} />}
              onClick={onDismissPreviewTaken}
            />
          </span>
        </div>
      )}
      {draftState === "restore-error" && draftError && (
        <ErrorState compact error={draftError} />
      )}
    </Panel>
  );
}
