"use client";

// The builder's page strip (#257 phase 4), moved out of StackBuilder.tsx unchanged: the back key,
// the stack's name and layer count, Unsaved, Undo, Redo, Revert and Save.

import { ArrowClockwise, ArrowCounterClockwise, ArrowLeft, ArrowUUpLeft, DownloadSimple, FloppyDisk } from "@phosphor-icons/react";
import { Button, ButtonLink, IconButton } from "@/components/Button";
import { BarContextMirror, BarOverflow, PageActions, PageTitle, useContextInBody } from "@/shell/PageHeader";
import type { RefObject } from "react";

export function BuilderHeader({
  name,
  count,
  dirty,
  saveState,
  canSave,
  groupHref,
  groupName,
  backRef,
  onBack,
  playingOn,
  canUndo,
  canRedo,
  onUndo,
  onRedo,
  undoLabel,
  redoLabel,
  onRevert,
  onSave,
  onExport,
  exporting = false,
  canExport = false,
}: {
  name: string;
  count: number;
  dirty: boolean;
  saveState: "idle" | "saving";
  /** The groups that play this stack now, by name: a Save reloads it on them and on no other. */
  playingOn: string[];
  canSave: boolean;
  /** The Scenes page's open group, when the builder was opened from it. */
  groupHref?: string | null;
  groupName?: string | null;
  backRef: RefObject<HTMLSpanElement | null>;
  onBack: () => void;
  canUndo: boolean;
  canRedo: boolean;
  onUndo: () => void;
  onRedo: () => void;
  /** What the undo key would take back ("delete Sparkles"): the plain name when unknown. */
  undoLabel?: string;
  /** What the redo key would put back ("opacity of Heat"): the plain name when unknown. */
  redoLabel?: string;
  onRevert: () => void;
  onSave: () => void;
  onExport?: () => void;
  exporting?: boolean;
  canExport?: boolean;
}) {
  const contextInBody = useContextInBody();
  const saveWords = playingOn.length > 0 ? `Save the stack and reload it on ${playingOn.join(", ")}` : "Save the stack";
  return (
    <>
      <PageTitle
        title={name}
        userTitle
        context={
          <span
            className="rd-stacks-context"
            data-tip="A stack is a set of effect layers that play together."
            aria-description="A stack is a set of effect layers that play together."
            tabIndex={0}
          >
            Stack · {count} {count === 1 ? "layer" : "layers"}
          </span>
        }
        leading={
          <span ref={backRef} className="rd-stacks-leading">
            <IconButton label="Back to the effects" size="sm" icon={<ArrowLeft size={16} />} onClick={onBack} />
          </span>
        }
      />
      {contextInBody && (
        <BarContextMirror className="fig">Stack · {count} {count === 1 ? "layer" : "layers"}</BarContextMirror>
      )}
      <PageActions>
        {groupHref && (
          <ButtonLink
            className="rd-secondary"
            href={groupHref}
            variant="ghost"
            size="sm"
            icon={<ArrowLeft size={14} />}
            label={groupName ? `Back to ${groupName}` : "Back to the scene"}
          >
            <span className="rd-btn-text">{groupName ? `Back to ${groupName}` : "Back to the scene"}</span>
          </ButtonLink>
        )}
        {/* R7: Save is always in the bar and is disabled when there is nothing to save. R2: the
            Unsaved words become a dot on Save, with those words kept in its accessible name. */}
        {/* #797: never `rd-secondary`, so a phone keeps them in the bar. */}
        <IconButton
          label={undoLabel ? `Undo ${undoLabel}` : "Undo the last change"}
          shortcut="Ctrl+Z"
          size="sm"
          icon={<ArrowCounterClockwise size={16} />}
          disabled={!canUndo}
          onClick={onUndo}
        />
        <IconButton
          label={redoLabel ? `Redo ${redoLabel}` : "Redo the change that was undone"}
          shortcut="Ctrl+Shift+Z"
          size="sm"
          icon={<ArrowClockwise size={16} />}
          disabled={!canRedo}
          onClick={onRedo}
        />
        {onExport && (
          <Button
            className="rd-secondary"
            size="sm"
            variant="ghost"
            icon={<DownloadSimple size={14} />}
            busy={exporting}
            disabled={!canExport || exporting}
            title="Export the saved stack and its user HTML effects as one file"
            onClick={onExport}
          >
            <span className="rd-btn-text">Export</span>
          </Button>
        )}
        <Button
          className="rd-secondary"
          size="sm"
          variant="ghost"
          icon={<ArrowUUpLeft size={14} />}
          disabled={!dirty || saveState === "saving"}
          title="Discard every unsaved change. Undo brings them back."
          onClick={onRevert}
        >
          <span className="rd-btn-text">Revert</span>
        </Button>
        <Button
          className="rd-stack-strip-save"
          data-bar-primary=""
          data-dirty={dirty ? "true" : undefined}
          size="sm"
          variant="primary"
          icon={<FloppyDisk size={14} />}
          aria-label={dirty ? `${saveWords}, unsaved changes` : saveWords}
          title={saveWords}
          busy={saveState === "saving"}
          disabled={!canSave}
          onClick={onSave}
        >
          <span className="rd-btn-text" data-short="Save">Save</span>
          {dirty && <span className="sr-only">Unsaved</span>}
        </Button>
        {/* B10: the keys that do not fit the bar are in the one overflow menu. */}
        <BarOverflow>
          {groupHref && (
            <ButtonLink href={groupHref} variant="ghost" size="sm" icon={<ArrowLeft size={14} />} label={groupName ? `Back to ${groupName}` : "Back to the scene"}>
              <span className="rd-btn-text">{groupName ? `Back to ${groupName}` : "Back to the scene"}</span>
            </ButtonLink>
          )}
          {onExport && (
            <Button variant="ghost" size="sm" icon={<DownloadSimple size={14} />} busy={exporting} disabled={!canExport || exporting} title="Export the saved stack and its user HTML effects as one file" onClick={onExport}>
              <span className="rd-btn-text">Export</span>
            </Button>
          )}
          <Button variant="ghost" size="sm" icon={<ArrowUUpLeft size={14} />} disabled={!dirty || saveState === "saving"} title="Discard every unsaved change. Undo brings them back." onClick={onRevert}>
            <span className="rd-btn-text">Revert</span>
          </Button>
        </BarOverflow>
      </PageActions>
    </>
  );
}
