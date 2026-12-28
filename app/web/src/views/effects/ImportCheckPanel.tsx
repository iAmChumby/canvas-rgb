"use client";

// Inline check panel for importing an HTML effect (#1182).
// Sits inside `.import-note` where the name clash prompt lives, keeping findings,
// optional line-by-line fixes, and any name clash in one panel.
// Every string from the file renders strictly as React text (never HTML).

import { Warning } from "@phosphor-icons/react";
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
  onApplyFixes,
  onImportAnyway,
  onCancel,
}: {
  draft: ImportCheckDraft;
  busy: boolean;
  onRename: (name: string) => void;
  onApplyFixes: () => void;
  onImportAnyway: () => void;
  onCancel: () => void;
}) {
  const { inspect, clash } = draft;
  const hasFixes = inspect.ok && !!inspect.fixed_html && inspect.fixes.length > 0;
  const nameTaken = clash?.kind === "name_taken";
  const fileExists = clash?.kind === "file_exists";
  const canSubmit = inspect.ok && (!nameTaken || draft.rename.trim().length > 0);
  const importLabel = fileExists ? "Replace" : nameTaken ? "Import" : "Import anyway";
  const importKey = fileExists ? "r" : "i";
  const importShortcut = fileExists ? "Alt+R" : "Alt+I";

  return (
    <div
      className="import-check-panel"
      data-testid="import-check-panel"
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.preventDefault();
          e.stopPropagation();
          onCancel();
        }
      }}
    >
      <div className="import-check-head">
        <strong>Check before importing</strong>
        <span className="fig dim">{draft.fileName}</span>
      </div>

      {(inspect.diagnostics.length > 0 || inspect.omitted > 0 || inspect.fixes.length > 0) && (
        <div className="import-check-scroll" role="region" aria-label="Import findings" tabIndex={0}>
          {inspect.diagnostics.length > 0 && (
            <ul className="import-check-list">
              {inspect.diagnostics.map((d, i) => (
                <li
                  key={`${d.code}-${d.line ?? "x"}-${d.column ?? "x"}-${i}`}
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

          {inspect.fixes.length > 0 && (
            <div className="import-check-fixes">
              <p className="import-check-fixes-title">Safe fixes</p>
              {inspect.fixes.map((fix, i) => (
                <div key={`${fix.line}-${i}`} className="import-check-fix">
                  <span className="import-check-fix-label">
                    Line {fix.line}: {fix.label}
                  </span>
                  <div className="import-check-diff fig">
                    <span className="import-check-before">- {fix.before}</span>
                    <span className="import-check-after">+ {fix.after}</span>
                  </div>
                </div>
              ))}
            </div>
          )}
        </div>
      )}

      {draft.error && <ErrorState compact error={draft.error} />}

      {clash && (
        <div className="import-check-clash">
          <p className="import-check-clash-msg">{clash.message}</p>
          {nameTaken && inspect.ok && (
            <NameField
              label="Name for yours"
              caption="Name for yours"
              value={draft.rename}
              onChange={onRename}
              onEnter={() => {
                if (canSubmit && !busy) {
                  if (hasFixes) onApplyFixes();
                  else onImportAnyway();
                }
              }}
              onEscape={onCancel}
            />
          )}
        </div>
      )}

      <AccessKeyRow className="row-wrap">
        {hasFixes && (
          <Button
            variant="primary"
            size="sm"
            busy={busy}
            disabled={!canSubmit || busy}
            data-access-key="a"
            aria-keyshortcuts="Alt+A"
            onClick={onApplyFixes}
          >
            <KeyLabel text="Apply fixes and import" letter="a" />
          </Button>
        )}
        {inspect.ok && (
          <Button
            variant={hasFixes ? "ghost" : "primary"}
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
