"use client";

import { useState } from "react";
import { FolderOpen } from "@phosphor-icons/react";
import { Button } from "@/components/Button";
import { ErrorState } from "@/components/ErrorState";
import { Panel } from "@/components/Panel";
import { caught, type Failure } from "@/lib/errors";
import { isDemo, openLogsFolder, openServiceLogsFolder } from "@/lib/host";

const SERVICE_REFUSED = "The service log folder could not be opened. Open %ProgramData%\\canvas-rgb\\logs by hand.";

/**
 * The only way to the log folders from the app (#1119). The files in them are not scrubbed, so the
 * heading, the keys and a sentence all say so.
 */
export function RawLogsPanel() {
  const [refused, setRefused] = useState<Failure | null>(null);
  const tray = !isDemo();
  const open = (folder: () => Promise<void>, words?: string) => {
    setRefused(null);
    void folder().catch((e: unknown) => setRefused(words ?? caught(e)));
  };

  return (
    <Panel title="Raw logs (not scrubbed)">
      <p className="mute help-report-note">
        These folders hold raw logs with your names, paths, and device IDs. Do not post them publicly. Use Save
        diagnostics instead.
      </p>
      <div className="row-wrap" style={{ marginTop: "var(--s3)" }}>
        <Button size="sm" variant="ghost" icon={<FolderOpen size={15} />} disabled={!tray} onClick={() => open(openLogsFolder)}>
          Open logs folder (not scrubbed)
        </Button>
        <Button
          size="sm"
          variant="ghost"
          icon={<FolderOpen size={15} />}
          disabled={!tray}
          onClick={() => open(openServiceLogsFolder, SERVICE_REFUSED)}
        >
          Open service logs (not scrubbed)
        </Button>
        {!tray && <span className="mute help-report-note">Tray app only</span>}
      </div>
      {refused !== null && <ErrorState compact error={refused} />}
    </Panel>
  );
}
