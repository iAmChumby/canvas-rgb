"use client";

import { useEffect, useMemo, useRef, useState } from "react";
import { Check, Copy, ArrowSquareOut, DownloadSimple } from "@phosphor-icons/react";
import { Button } from "@/components/Button";
import { ErrorState } from "@/components/ErrorState";
import { InlineSkeleton } from "@/components/Skeleton";
import { COPY_REFUSED, useClipboardCopy } from "@/lib/clipboard";
import { caught, type Failure } from "@/lib/errors";
import { diagBundleList, diagBundleSave, isDemo, openExternal, revealDiagBundle } from "@/lib/host";
import { buildReportUrl } from "@/lib/reportUrl";
import type { AboutReport } from "@/proto/AboutReport";
import type { DiagBundle } from "@/proto/DiagBundle";
import s from "./ReportIssue.module.css";

/**
 * Report issue (#575, #1141). The preview shows the exact text the address will carry, and the
 * zip's files (a count, and the list behind a key), before anything happens. One press then saves the zip, opens its
 * folder and opens the filled-in form; a zip that could not be saved opens nothing. The plain
 * Open report and Copy report keys stay beside it. `errorTitle` must be a scrubbed daemon or
 * tray message, never a local `Error` detail (R6).
 */
export function ReportIssue({
  report,
  errorTitle = null,
  checksText = null,
  zip = "list",
  compact = false,
}: {
  report: AboutReport | null;
  errorTitle?: string | null;
  /** What "Fix a problem" found, for the form's checks field. */
  checksText?: string | null;
  /**
   * `list` shows the zip's files here; `none` has no zip key, for a place with no room to show
   * the files.
   */
  zip?: "list" | "none";
  compact?: boolean;
}) {
  const built = useMemo(
    () => buildReportUrl(report ?? emptyReport(), errorTitle, checksText),
    [report, errorTitle, checksText],
  );
  const clipboard = useClipboardCopy();
  const [openFailed, setOpenFailed] = useState(false);
  const [files, setFiles] = useState<DiagBundle | null>(null);
  const [listFailed, setListFailed] = useState<Failure | null>(null);
  const [busy, setBusy] = useState(false);
  const [saveFailed, setSaveFailed] = useState<Failure | null>(null);
  const [saved, setSaved] = useState<{ path: string; folderOpened: boolean } | null>(null);
  const [showFiles, setShowFiles] = useState(false);
  const zipKey = zip !== "none" && !isDemo();

  // The result has its room under the keys at every size the app allows (tools/ui-sizes.mjs), so
  // nothing moves under the pointer. A smaller window scrolls to it, and so does what went wrong:
  // on Help the keys can be at the window's edge, and a failure out of sight looks like nothing.
  const outcome = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const small = window.innerWidth < 900 || window.innerHeight < 600;
    const wrong = saveFailed !== null || openFailed || saved?.folderOpened === false;
    if (wrong || (small && saved)) outcome.current?.scrollIntoView?.({ block: "nearest" });
  }, [saved, saveFailed, openFailed]);

  useEffect(() => {
    if (!zipKey) return;
    let live = true;
    diagBundleList()
      .then((bundle) => live && setFiles(bundle))
      .catch((e: unknown) => live && setListFailed(caught(e)));
    return () => {
      live = false;
    };
  }, [zipKey]);

  const openIssue = () => {
    setOpenFailed(false);
    return openExternal(built.url).catch(() => setOpenFailed(true));
  };

  const saveAndReport = async () => {
    setBusy(true);
    setSaveFailed(null);
    setSaved(null);
    try {
      let path: string;
      try {
        path = (await diagBundleSave()).path ?? "";
      } catch (e) {
        setSaveFailed(caught(e));
        return;
      }
      // The folder is a help, not a condition: the zip is there either way.
      const folderOpened = await revealDiagBundle(path).then(
        () => true,
        () => false,
      );
      setSaved({ path, folderOpened });
      await openIssue();
    } finally {
      setBusy(false);
    }
  };

  const copy = () => {
    void clipboard.copy(built.clipboardText);
  };

  const filled = report ?? emptyReport();
  const fields: Array<[string, string]> = [
    ["version", filled.version || "not collected"],
    ["windows", filled.windows || "not collected"],
    ["hardware", built.droppedHardware ? "dropped to fit the address" : filled.hardware || "not collected"],
    ["other-rgb-apps", filled.other_rgb_apps || "not collected"],
    ["what-happened", built.whatHappened || "add your own words"],
  ];
  const checks = new URL(built.url).searchParams.get("checks");
  if (checks) fields.push(["checks", `\n${checks}`]);

  // Entries the zip names only to say they are left out are not files in it.
  const count = files?.files.filter((file) => !file.name.includes("(not included")).length ?? 0;

  return (
    <div className={s.body}>
      <p className={s.note}>Nothing is sent until you post the report on GitHub.</p>
      <pre className={compact ? `${s.preview} ${s.short}` : s.preview} aria-label="Report preview" tabIndex={0}>
        {/* A list starts on its own line, so its first row lines up with the rest. */}
        {fields
          .map(([name, value]) => `${name}:${value.startsWith("- ") ? "\n" : value.startsWith("\n") ? "" : " "}${value}`)
          .join("\n")}
      </pre>
      {built.shortened.length > 0 ? (
        <p className={s.warn}>Shortened to fit: {built.shortened.join(", ")}. Copy report has the full text.</p>
      ) : null}
      {!report ? (
        <p className={s.note}>Some facts could not be read, so they say not collected. Add what you know to the report.</p>
      ) : null}
      {zipKey && listFailed === null ? (
        <>
          <div className={s.zipLine}>
            {files === null ? (
              <p className={s.note} aria-busy="true">
                <InlineSkeleton width="28ch" />
              </p>
            ) : (
              <>
                <p className={s.note}>
                  In the zip: {count} {count === 1 ? "file" : "files"}, with personal details removed.
                </p>
                <Button size="sm" variant="ghost" aria-expanded={showFiles} onClick={() => setShowFiles(!showFiles)}>
                  {showFiles ? "Hide files" : "Show files"}
                </Button>
              </>
            )}
          </div>
          {showFiles && files ? (
            <ul className={s.files} aria-label="Files in the diagnostics zip" tabIndex={0}>
              {files.files.map((file) => (
                <li key={file.name}>{file.name}</li>
              ))}
            </ul>
          ) : null}
        </>
      ) : null}
      {listFailed !== null ? (
        <ErrorState compact context="The zip's files could not be listed:" error={listFailed} next="You can still report without it." />
      ) : null}
      <div className={s.keys}>
        {zipKey && listFailed === null ? (
          <Button
            variant="primary"
            icon={<DownloadSimple size={16} />}
            busy={busy}
            disabled={files === null}
            onClick={() => void saveAndReport()}
          >
            Save zip, open folder &amp; report
          </Button>
        ) : null}
        <Button icon={<ArrowSquareOut size={16} />} onClick={() => void openIssue()}>
          Open report
        </Button>
        <Button variant="ghost" icon={clipboard.copied ? <Check size={16} /> : <Copy size={16} />} onClick={copy}>
          {clipboard.copied ? "Copied" : "Copy report"}
        </Button>
      </div>
      {/* One place under the keys: the reminder, then what the press led to. */}
      <div ref={outcome} className={s.outcome} data-outcome={saved || saveFailed !== null || openFailed || undefined}>
        {saved === null && saveFailed === null ? (
          <p className={s.learn}>The zip is not attached by itself. Drag it into the report on GitHub.</p>
        ) : null}
        {/* Always in the page, so a screen reader hears what appears in it. */}
        <div role="status">
          {saved ? (
            <p className={s.done}>
              <Check size={15} weight="bold" aria-hidden="true" />
              <span>
                {saved.folderOpened
                  ? `Saved ${saved.path.split(/[\\/]/).pop()}. Drag it from the folder into the report on GitHub.`
                  : `Saved, but its folder would not open. Drag this file into the report on GitHub: ${saved.path}`}
              </span>
            </p>
          ) : null}
        </div>
        {saveFailed !== null ? (
          <ErrorState
            compact
            context="The zip could not be saved:"
            error={saveFailed}
            next="Press Open report to report without it."
          />
        ) : null}
        {openFailed ? (
          <p className={s.warn}>
            The report could not be opened in your browser. Press Copy report and paste it into a new report on GitHub.
          </p>
        ) : null}
      </div>
      {clipboard.refused ? <p className={s.warn}>{COPY_REFUSED}</p> : null}
    </div>
  );
}

function emptyReport(): AboutReport {
  return { markdown: "", version: "", windows: "", hardware: "", other_rgb_apps: "" };
}
