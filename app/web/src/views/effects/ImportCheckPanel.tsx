"use client";

// Inline check panel for importing an HTML effect (#1182).
// Sits inside `.import-note` where the name clash prompt lives, keeping grouped findings
// and any name clash in one panel. The file is always imported as it is.
// Every string from the file renders strictly as React text (never HTML).

import { Warning } from "@phosphor-icons/react";
import { useEffect, useRef } from "react";
import { AccessKeyRow, KeyLabel } from "@/components/AccessKeyRow";
import { Button } from "@/components/Button";
import { ErrorState } from "@/components/ErrorState";
import { NameField } from "@/components/NameField";
import type { Failure } from "@/lib/errors";
import type { EffectImportClash } from "@/proto/EffectImportClash";
import type { EffectInspectResponse } from "@/proto/EffectInspectResponse";

export interface ImportCheckDraft {
  file: File;
  fileName: string;
  html: string;
  inspect: EffectInspectResponse;
  rename: string;
  clash: EffectImportClash | null;
  error: Failure | null;
}

export function ImportCheckPanel({
  draft,
  busy,
  onRename,
  onImportAnyway,
  onCancel,
}: {
  draft: ImportCheckDraft;
  busy: boolean;
  onRename: (name: string) => void;
  onImportAnyway: () => void;
  onCancel: () => void;
}) {
  const { inspect, clash } = draft;
  const nameTaken = clash?.kind === "name_taken";
  const fileExists = clash?.kind === "file_exists";
  const canSubmit = inspect.ok && (!nameTaken || draft.rename.trim().length > 0);
  const importLabel = fileExists ? "Replace" : nameTaken ? "Import" : "Import anyway";
  const importKey = fileExists ? "r" : "i";
  const importShortcut = fileExists ? "Alt+R" : "Alt+I";

  // A drop leaves the focus on the page: the panel takes it, so Escape reaches it.
  const panel = useRef<HTMLDivElement>(null);
  useEffect(() => panel.current?.focus(), [draft.file]);

  return (
    <div
      ref={panel}
      tabIndex={-1}
      className="import-check-panel"
      data-testid="import-check-panel"
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.preventDefault();
          e.stopPropagation();
          // The file is on its way: nothing can take it back.
          if (!busy) onCancel();
        }
      }}
    >
      <div className="import-check-head">
        <strong>Check before importing</strong>
        <span className="fig dim">{draft.fileName}</span>
      </div>

      {(inspect.diagnostics.length > 0 || inspect.omitted > 0) && (
        <div className="import-check-scroll" role="region" aria-label="Import findings" tabIndex={0}>
          {inspect.diagnostics.length > 0 && (
            <ul className="import-check-list">
              {inspect.diagnostics.map((d, i) => (
                <li
                  key={`${d.code}-${d.lines[0] ?? "x"}-${i}`}
                  className="import-check-item"
                  data-severity={d.severity}
                >
                  <Warning
                    size={15}
                    aria-hidden="true"
                    className={d.severity === "error" ? "import-check-icon-err" : "import-check-icon-warn"}
                  />
                  <span>{d.message}</span>
                </li>
              ))}
            </ul>
          )}

          {inspect.omitted > 0 && (
            <p className="import-check-more dim">and {inspect.omitted} more</p>
          )}
        </div>
      )}

      {draft.error && <ErrorState compact error={draft.error} />}

      {clash && (
        <div className="import-check-clash">
          {clash.message && <p className="import-check-clash-msg">{clash.message}</p>}
          {nameTaken && inspect.ok && (
            <NameField
              label="Name for yours"
              caption="Name for yours"
              value={draft.rename}
              onChange={onRename}
              onEnter={() => {
                if (canSubmit && !busy) onImportAnyway();
              }}
              onEscape={() => {
                if (!busy) onCancel();
              }}
            />
          )}
        </div>
      )}

      <AccessKeyRow className="row-wrap">
        {inspect.ok && (
          <Button
            variant="primary"
            size="sm"
            busy={busy}
            disabled={!canSubmit || busy}
            data-access-key={importKey}
            aria-keyshortcuts={importShortcut}
            onClick={onImportAnyway}
          >
            <KeyLabel text={importLabel} letter={importKey} />
          </Button>
        )}
        <Button
          variant="ghost"
          size="sm"
          disabled={busy}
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
