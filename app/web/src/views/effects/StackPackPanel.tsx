"use client";

// Inline preview panel for importing a `.canvas-stack.json` Stack Pack (#1165).
// Sits inside `.import-note` where single-effect import already asks for a name.
// Every string from the file renders strictly as React text (never HTML).

import { AccessKeyRow, KeyLabel } from "@/components/AccessKeyRow";
import { Button } from "@/components/Button";
import { ErrorState } from "@/components/ErrorState";
import { NameField } from "@/components/NameField";
import type { Failure } from "@/lib/errors";
import type { StackPack } from "@/proto/StackPack";
import type { StackPackImportResponse } from "@/proto/StackPackImportResponse";

export interface StackPackDraft {
  fileName: string;
  pack: StackPack;
  preview: StackPackImportResponse;
  stackName: string;
  replaceStack: boolean;
  effectRenames: Record<string, string>;
  replaceEffects: boolean;
  remapMissingAreas: boolean;
  error: Failure | null;
}

export function StackPackPanel({
  draft,
  busy,
  onChange,
  onConfirm,
  onCancel,
}: {
  draft: StackPackDraft;
  busy: boolean;
  onChange: (next: StackPackDraft) => void;
  onConfirm: () => void;
  onCancel: () => void;
}) {
  const { preview } = draft;
  const layerWord = preview.layer_count === 1 ? "layer" : "layers";
  const allEffectClashesReplaceable =
    preview.effect_clashes.length > 0 && preview.effect_clashes.every((c) => c.can_replace);
  const canConfirm =
    draft.stackName.trim().length > 0 &&
    preview.effect_clashes.every((clash) => {
      if (draft.replaceEffects && clash.can_replace) return true;
      return (draft.effectRenames[clash.file_name] ?? "").trim().length > 0;
    });

  return (
    <div className="stack-pack-panel" data-testid="stack-pack-preview">
      <div className="stack-pack-head">
        <strong>Import stack</strong>
        <span className="fig dim">
          {preview.stack_name} · {preview.layer_count} {layerWord}
          {preview.imported_effects.length > 0
            ? ` · ${preview.imported_effects.length} ${preview.imported_effects.length === 1 ? "effect" : "effects"}`
            : ""}
          {preview.reused_effects.length > 0
            ? ` · ${preview.reused_effects.length} already installed`
            : ""}
        </span>
      </div>

      {draft.error && <ErrorState compact error={draft.error} />}

      {preview.stack_clash && (
        <div className="stack-pack-row">
          <p className="stack-pack-line">A stack named &ldquo;{preview.stack_name}&rdquo; already exists.</p>
          <div className="row-wrap">
            {!draft.replaceStack && (
              <NameField
                label="Stack name"
                caption="Stack name"
                autoFocus={false}
                value={draft.stackName}
                onChange={(stackName) => onChange({ ...draft, stackName, error: null })}
                onEnter={() => {
                  if (canConfirm && !busy) onConfirm();
                }}
                onEscape={onCancel}
              />
            )}
            <Button
              variant={draft.replaceStack ? "primary" : "ghost"}
              size="sm"
              aria-pressed={draft.replaceStack}
              onClick={() => onChange({ ...draft, replaceStack: !draft.replaceStack, error: null })}
            >
              {draft.replaceStack ? "Replacing existing" : "Replace existing"}
            </Button>
          </div>
        </div>
      )}

      {preview.effect_clashes.map((clash) => (
        <div key={clash.file_name} className="stack-pack-row">
          <p className="stack-pack-line">
            <span className="fig">{clash.file_name}</span>: {clash.reason}
          </p>
          {!(draft.replaceEffects && clash.can_replace) && (
            <div className="row-wrap">
              <NameField
                label={`Name for ${clash.file_name}`}
                caption={`Name for ${clash.file_name}`}
                autoFocus={false}
                value={draft.effectRenames[clash.file_name] ?? clash.suggested_name}
                onChange={(val) =>
                  onChange({
                    ...draft,
                    effectRenames: { ...draft.effectRenames, [clash.file_name]: val },
                    error: null,
                  })
                }
                onEnter={() => {
                  if (canConfirm && !busy) onConfirm();
                }}
                onEscape={onCancel}
              />
            </div>
          )}
        </div>
      ))}

      {allEffectClashesReplaceable && (
        <div className="row-wrap">
          <Button
            variant={draft.replaceEffects ? "primary" : "ghost"}
            size="sm"
            aria-pressed={draft.replaceEffects}
            onClick={() => onChange({ ...draft, replaceEffects: !draft.replaceEffects, error: null })}
          >
            {draft.replaceEffects ? "Replacing existing effects" : "Replace existing effects"}
          </Button>
        </div>
      )}

      {(preview.added_presets ?? []).map((preset) => (
        <div key={`${preset.file_name}:${preset.name}`} className="stack-pack-row">
          <p className="stack-pack-line">
            Adds the preset {preset.saved_as} to <span className="fig">{preset.file_name}</span>.
            {preset.saved_as !== preset.name && ` Yours called ${preset.name} stays.`}
          </p>
        </div>
      ))}

      {(preview.stack_clash || preview.effect_clashes.some((c) => c.can_replace)) && (
        <p className="stack-pack-line dim">
          Replacing something that is playing changes the lights at once.
        </p>
      )}

      {preview.missing_areas.map((area) => (
        <div key={area.layer_id} className="stack-pack-row">
          <p className="stack-pack-line">
            {area.layer_name || area.layer_id} targets a {area.device_kind ?? "device"} that is not on this PC.
          </p>
        </div>
      ))}

      {preview.missing_areas.length > 0 && (
        <div className="row-wrap">
          <Button
            variant={draft.remapMissingAreas ? "primary" : "ghost"}
            size="sm"
            aria-pressed={draft.remapMissingAreas}
            onClick={() => onChange({ ...draft, remapMissingAreas: true })}
          >
            Use whole canvas
          </Button>
          <Button
            variant={!draft.remapMissingAreas ? "primary" : "ghost"}
            size="sm"
            aria-pressed={!draft.remapMissingAreas}
            onClick={() => onChange({ ...draft, remapMissingAreas: false })}
          >
            Keep unassigned
          </Button>
        </div>
      )}

      <AccessKeyRow className="row-wrap">
        <Button
          variant="primary"
          size="sm"
          busy={busy}
          disabled={!canConfirm || busy}
          data-access-key="i"
          aria-keyshortcuts="Alt+I"
          onClick={onConfirm}
        >
          <KeyLabel text="Import" letter="i" />
        </Button>
        <Button
          variant="ghost"
          size="sm"
          data-access-key="c"
          aria-keyshortcuts="Alt+C"
          onClick={onCancel}
        >
          <KeyLabel text="Cancel" letter="c" />
        </Button>
      </AccessKeyRow>
    </div>
  );
}
