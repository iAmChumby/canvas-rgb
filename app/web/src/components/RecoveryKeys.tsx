"use client";

import { useState } from "react";
import { ArrowCircleUp, Copy, DownloadSimple, ArrowSquareOut, Wrench } from "@phosphor-icons/react";
import { Button, ButtonLink } from "@/components/Button";
import { ErrorState, KeyRow } from "@/components/ErrorState";
import { DiagnosticsPanel } from "@/components/DiagnosticsPanel";
import { InlineSkeleton } from "@/components/Skeleton";
import { TroubleshootPanel } from "@/components/TroubleshootPanel";
import { loadReport } from "@/lib/fixProblem";
import type { ProblemKind } from "@/proto/ProblemKind";
import { ReportIssue } from "@/components/ReportIssue";
import { COPY_REFUSED, useClipboardCopy } from "@/lib/clipboard";
import { canUpdate, isDemo } from "@/lib/host";
import type { AboutReport } from "@/proto/AboutReport";

/**
 * The key row on DaemonDown and EngineDown (item 3, R4): what a person can do from here. The
 * panels stay collapsed until the key is pressed, so the page keeps its height and no error
 * lives only in a toast. The daemon is not needed for the tray's two panels.
 */
export function RecoveryKeys({
  title,
  detail,
  version = null,
  problem,
}: {
  /** What "Fix a problem" checks as it opens: what this screen says is wrong. */
  problem?: ProblemKind;
  title: string;
  detail?: string | null;
  version?: string | null;
}) {
  const [panel, setPanel] = useState<"none" | "fix" | "diag" | "report">("none");
  // Loaded once asked for; `null` inside means nothing could be read and the report says so.
  const [report, setReport] = useState<{ facts: AboutReport | null } | null>(null);
  // The checks stay, hidden, behind the other two panels, so their answers are not lost.
  const [fixOpened, setFixOpened] = useState(false);
  const [findings, setFindings] = useState<string | null>(null);
  const clipboard = useClipboardCopy();
  const tray = !isDemo();

  const showReport = () => {
    setPanel("report");
    if (!report) void loadReport().then((facts) => setReport({ facts }));
  };

  const copyDetails = () => {
    void clipboard.copy([title, detail, version].filter(Boolean).join("\n"));
  };

  return (
    <div className="recovery-keys">
      <div className="recovery-keys-row">
        <Button
          size="sm"
          variant="primary"
          icon={<Wrench size={15} />}
          aria-expanded={panel === "fix"}
          onClick={() => {
            setFixOpened(true);
            setPanel(panel === "fix" ? "none" : "fix");
          }}
        >
          Fix a problem
        </Button>
        {canUpdate() ? (
          <ButtonLink href="/updates/" size="sm" variant="ghost" icon={<ArrowCircleUp size={15} />}>
            Check for updates
          </ButtonLink>
        ) : null}
        <KeyRow icon={DownloadSimple} label="Save diagnostics" disabled={!tray} onClick={() => setPanel(panel === "diag" ? "none" : "diag")} />
        <KeyRow icon={ArrowSquareOut} label="Report issue" onClick={showReport} />
        <Button size="sm" variant="ghost" icon={<Copy size={15} />} onClick={copyDetails}>
          {clipboard.copied ? "Copied details" : "Copy details"}
        </Button>
      </div>
      {clipboard.refused ? <ErrorState compact error={COPY_REFUSED} /> : null}
      {fixOpened ? (
        <div className="recovery-panel" hidden={panel !== "fix"}>
          <TroubleshootPanel compact initialProblem={problem} onFindings={setFindings} />
        </div>
      ) : null}
      {panel === "diag" ? <DiagnosticsPanel compact /> : null}
      {panel === "report" ? (
        <div className="recovery-panel">
          {report === null ? (
            <p aria-busy="true"><InlineSkeleton width="24ch" /></p>
          ) : (
            <ReportIssue report={report.facts} errorTitle={detail ?? null} checksText={findings} compact />
          )}
        </div>
      ) : null}
    </div>
  );
}
