"use client";

// The stack's presets (#257 phase 4): the chips under the picked layer, moved out of
// StackBuilder.tsx unchanged. A preset writes the merged values into the draft in one step;
// saving the current values is a write to the stack's own preset list.

import { Button } from "@/components/Button";
import { Chip } from "@/components/Chip";
import { InspectorSection } from "@/components/InspectorSection";
import { NameField } from "@/components/NameField";
import { Panel } from "@/components/Panel";
import type { Preset } from "@/proto/Preset";
import { ErrorState } from "@/components/ErrorState";
import { ApiFailure, type Failure } from "@/lib/errors";

export function PresetStrip({
  builtIn,
  user,
  appliedPreset,
  presetProblem,
  presetName,
  saveFailure = null,
  onApply,
  onStartSave,
  onName,
  onSave,
  onEscape,
}: {
  builtIn: Preset[];
  user: Preset[];
  appliedPreset: string | null;
  presetProblem: string | null;
  presetName: string | null;
  saveFailure?: Failure | null;
  onApply: (preset: Preset) => void;
  onStartSave: () => void;
  onName: (value: string) => void;
  onSave: () => void;
  onEscape: () => void;
}) {
  return (
    <Panel className="rd-presets">
      <InspectorSection title="Presets" summary={appliedPreset ?? "Custom values"}>
        <div className="preset-chips" role="group" aria-label="Presets">
        {builtIn.map((preset) => (
          <Chip
            key={`builtin:${preset.name}`}
            pressed={appliedPreset === preset.name}
            label={`Apply preset ${preset.name}`}
            onClick={() => onApply(preset)}
          >
            {preset.name}
          </Chip>
        ))}
        {user.map((preset) => (
          <Chip
            key={`user:${preset.name}`}
            // A user preset shadowed by a built-in of the same name never lights (#936 A-120).
            pressed={
              appliedPreset === preset.name &&
              !builtIn.some((b) => b.name.toLowerCase() === preset.name.toLowerCase())
            }
            label={`Apply preset ${preset.name}`}
            onClick={() => onApply(preset)}
          >
            {preset.name}
          </Chip>
        ))}
        <Chip
          pressed={false}
          label="Save the current values as a preset"
          onClick={onStartSave}
        >
          + Save current
        </Chip>
      </div>
      {presetProblem && (
        <ErrorState compact error={presetProblem} />
      )}
      {presetName !== null && (
        <div className="preset-save">
          {/* The label stays written while typing (#744), not only inside the box. */}
          <label className="layer-field">
            <span>Preset name</span>
            <NameField
              value={presetName}
              label="Preset name"
              maxLength={40}
              onChange={onName}
              onEnter={onSave}
              onEscape={onEscape}
            />
          </label>
          <Button size="sm" variant="primary" onClick={onSave}>
            Save
          </Button>
        </div>
      )}
      {presetName !== null && saveFailure && (
        <ErrorState
          compact
          error={saveFailure}
          context="The preset was not saved:"
          next={
            saveFailure instanceof ApiFailure && saveFailure.status === 409
              ? "Choose a different name."
              : "Press Save again."
          }
        />
      )}
      <div className="preset-line" data-mode="idle">
        <span className="preset-status">{appliedPreset ?? "Custom values"}</span>
      </div>
      </InspectorSection>
    </Panel>
  );
}
