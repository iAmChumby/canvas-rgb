"use client";

import { useState } from "react";
import { ErrorState } from "@/components/ErrorState";
import { ReportIssue } from "@/components/ReportIssue";
import { reportPrefill } from "@/lib/host";
import type { AboutReport } from "@/proto/AboutReport";
import s from "./CrashScreen.module.css";

/**
 * What the editor shows when drawing it threw (#886): `error.tsx` for a page, `global-error.tsx`
 * for the whole window. It asks nothing of the store or the daemon, which may be what broke.
 *
 * The lights and fans are run by the daemon and the service, so a crash here does not stop them.
 */
export function CrashScreen({ title, hint, error }: { title: string; hint: string; error: unknown }) {
  const [reporting, setReporting] = useState(false);
  const [report, setReport] = useState<AboutReport | null>(null);

  const openReport = () => {
    setReporting(true);
    void reportPrefill()
      .then((prefill) =>
        setReport({
          markdown: "",
          version: prefill.version,
          windows: prefill.windows,
          hardware: prefill.hardware,
          other_rgb_apps: prefill.other_rgb_apps,
        }),
      )
      // Without the tray there is nothing to fill in: the fields say "not collected".
      .catch(() => setReport(null));
  };

  return (
    <div className={s.screen}>
      <ErrorState
        message={title}
        hint={hint}
        error={error}
        collapseError
        onRetry={() => window.location.reload()}
        retryLabel="Reload"
        onReport={openReport}
      />
      {/* The report's title is our own sentence: the thrown words are local and unscrubbed. */}
      {reporting ? (
        <div className="recovery-panel">
          <ReportIssue report={report} errorTitle={title} compact />
        </div>
      ) : null}
    </div>
  );
}
