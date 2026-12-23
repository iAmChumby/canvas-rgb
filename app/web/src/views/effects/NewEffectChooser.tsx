"use client";

// New HTML effect: the "HTML effect" branch of New effect. A blank file is the second key, a copy
// of an existing HTML effect the first. A Rust built-in has no HTML source to copy (the route
// answers 404), so only `html:` effects are offered. Reading a copy's source has its own wait and
// its own error.

import { useRef } from "react";
import { CaretLeft, CopySimple, FilePlus } from "@phosphor-icons/react";
import { BusyIcon, Button, IconButton } from "@/components/Button";
import { Chip } from "@/components/Chip";
import { Mnemonic } from "@/components/Mnemonic";
import { useAccessKeys } from "@/lib/useAccessKeys";
import { useAltHeld } from "@/lib/useAltHeld";
import { Panel } from "@/components/Panel";
import { Thumb } from "@/components/Thumb";
import { useFocusTrap } from "@/components/useFocusTrap";
import type { EffectSummary } from "@/proto/EffectSummary";
import { ErrorState } from "@/components/ErrorState";
import { detailsOf, type Failure } from "@/lib/errors";

export function NewEffectChooser({
  effects,
  busy,
  error,
  narrow,
  onBlank,
  onCopy,
  onCancel,
}: {
  effects: EffectSummary[];
  /** The effect whose source is being read now. */
  busy: string | null;
  error: Failure | null;
  narrow: boolean;
  onBlank: () => void;
  onCopy: (id: string) => void;
  onCancel: () => void;
}) {
  const html = effects.filter((effect) => effect.id.startsWith("html:"));
  // The phone's code chooser is a dialog over the editor (#722): the keyboard goes into it when
  // it opens, Tab stays inside, Escape goes back, and it gives the keyboard back when it goes.
  const layer = useRef<HTMLDivElement>(null);
  useFocusTrap({ panelRef: layer, capture: false, enabled: narrow, onEscape: onCancel });
  // The chooser's own keys under Alt (#796, AK-25): B starts blank, C cancels, underlined only
  // while Alt is held. The copy rows carry no keys of their own, so no letter is spent twice.
  const root = useRef<HTMLDivElement>(null);
  const alt = useAltHeld();
  useAccessKeys(root);
  const body = (
    <div className="eff-choose" data-testid="new-effect" ref={root}>
      <div className="eff-choose-head">
        {narrow ? (
          <IconButton label="Back to the effects" icon={<CaretLeft size={18} />} onClick={onCancel} />
        ) : null}
        <h2 className="effect-title">New HTML effect</h2>
        {!narrow && (
          <span className="eff-choose-cancel">
            <Button size="sm" variant="ghost" data-access-key="c" aria-keyshortcuts="Alt+C" onClick={onCancel}>
              {alt ? <Mnemonic text="Cancel" letter="c" /> : "Cancel"}
            </Button>
          </span>
        )}
      </div>

      <Panel title="Copy an effect" className="eff-choose-panel">
        <p className="dim eff-choose-sub">
          An HTML effect from your library. Its author and licence line stay at the top of the file.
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

      <Panel title="Start blank" className="eff-choose-panel">
        <p className="dim eff-choose-sub">
          The minimal file from the docs: a canvas, a colour and a draw loop that moves.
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
  );

  if (!narrow) return body;
  return (
    <div className="eff-layer" role="dialog" aria-label="New HTML effect" ref={layer} tabIndex={-1}>
      <div className="eff-layer-body eff-layer-chooser">{body}</div>
    </div>
  );
}
