"use client";

// New HTML effect: the "HTML effect" branch of New effect. Four editable starter templates
// sit beside copying an existing HTML effect and starting blank. A Rust built-in has no HTML
// source to copy (the route answers 404), so only `html:` effects are offered under Copy.
// Reading a copy's source has its own wait and its own error.

import { useRef } from "react";
import { Code, CopySimple, FilePlus } from "@phosphor-icons/react";
import { BusyIcon, Button } from "@/components/Button";
import { Chip } from "@/components/Chip";
import { Mnemonic } from "@/components/Mnemonic";
import { useAccessKeys } from "@/lib/useAccessKeys";
import { useAltHeld } from "@/lib/useAltHeld";
import { Panel } from "@/components/Panel";
import { Thumb } from "@/components/Thumb";
import type { EffectSummary } from "@/proto/EffectSummary";
import { ErrorState } from "@/components/ErrorState";
import { detailsOf, type Failure } from "@/lib/errors";
import { STARTER_EFFECTS, type StarterEffect } from "@/views/effects/blankEffect";

export function NewEffectChooser({
  effects,
  busy,
  error,
  onTemplate,
  onBlank,
  onCopy,
  onCancel,
}: {
  effects: EffectSummary[];
  /** The effect whose source is being read now. */
  busy: string | null;
  error: Failure | null;
  onTemplate: (template: StarterEffect) => void;
  onBlank: () => void;
  onCopy: (id: string) => void;
  onCancel: () => void;
}) {
  const html = effects.filter((effect) => effect.id.startsWith("html:"));
  // The chooser's own keys under Alt (#796, AK-25): B starts blank, C cancels, underlined only
  // while Alt is held. The copy and template rows carry no keys of their own, so no letter is
  // spent twice.
  const root = useRef<HTMLDivElement>(null);
  const alt = useAltHeld();
  useAccessKeys(root);
  const body = (
    <div className="eff-choose" data-testid="new-effect" ref={root}>
      <div className="eff-choose-head">
        <h2 className="effect-title">New HTML effect</h2>
        <span className="eff-choose-cancel">
          <Button size="sm" variant="ghost" data-access-key="c" aria-keyshortcuts="Alt+C" onClick={onCancel}>
            {alt ? <Mnemonic text="Cancel" letter="c" /> : "Cancel"}
          </Button>
        </span>
      </div>

      <div className="eff-choose-grid">
        <Panel title="Start from a template" className="eff-choose-panel eff-choose-templates">
          <p className="dim eff-choose-sub">
            Ready-to-edit starting files. Nothing is saved until you press Save.
          </p>
          <div className="eff-choose-list">
            {STARTER_EFFECTS.map((template) => (
              <button
                key={template.key}
                type="button"
                className="eff-choose-row eff-choose-tpl"
                disabled={busy !== null}
                onClick={() => onTemplate(template)}
              >
                <span className="eff-choose-thumb">
                  <span className="thumb thumb-sm" data-loaded={template.thumb ? "true" : "false"} aria-hidden="true">
                    {template.thumb ? (
                      <img src={template.thumb} alt="" width={64} height={40} />
                    ) : null}
                  </span>
                </span>
                <span className="eff-choose-tpl-text">
                  <span className="eff-choose-name">{template.title}</span>
                  <span className="dim eff-choose-summary">{template.summary}</span>
                </span>
                <span className="eff-choose-go">
                  <Code size={14} aria-hidden="true" /> Open
                </span>
              </button>
            ))}
          </div>
        </Panel>

        <Panel title="Copy an effect" className="eff-choose-panel eff-choose-copy">
          <p className="dim eff-choose-sub">
            An HTML effect from your library. Its author and license line stay at the top of the file.
          </p>
          {/* When there is nothing to copy, only the fact: the Blank effect key is in the next
              panel, so this must not name an action it cannot carry (EM4). */}
          {html.length === 0 ? (
            <p className="dim eff-choose-empty">No HTML effects to copy yet.</p>
          ) : (
            <div className="eff-choose-list">
              {html.map((effect) => (
                <button
                  key={effect.id}
                  type="button"
                  className="eff-choose-row"
                  aria-label={`Copy ${effect.name}`}
                  disabled={busy !== null}
                  aria-busy={busy === effect.id || undefined}
                  onClick={() => onCopy(effect.id)}
                >
                  <span className="eff-choose-thumb">
                    <Thumb id={effect.id} size="sm" label={effect.name} />
                  </span>
                  <span className="eff-choose-name">{effect.name}</span>
                  <Chip html>HTML</Chip>
                  <span className="eff-choose-go">
                    <BusyIcon icon={<CopySimple size={14} aria-hidden="true" />} busy={busy === effect.id} /> Copy
                  </span>
                </button>
              ))}
            </div>
          )}
          {error && (
            // The opened Details card hangs under this box. The raw error sits there (#794).
            <div style={{ position: "relative" }}>
              <ErrorState compact error={error} details={detailsOf(error) !== null} />
            </div>
          )}
        </Panel>

        <Panel title="Start blank" className="eff-choose-panel eff-choose-blank">
          <p className="dim eff-choose-sub">
            The minimal file from the docs: a canvas, a color and a draw loop that moves.
          </p>
          <Button
            variant="primary"
            size="sm"
            icon={<FilePlus size={15} />}
            disabled={busy !== null}
            data-access-key="b"
            aria-keyshortcuts="Alt+B"
            onClick={onBlank}
          >
            {alt ? <Mnemonic text="Blank effect" letter="b" /> : "Blank effect"}
          </Button>
        </Panel>
      </div>
    </div>
  );

  return body;
}
