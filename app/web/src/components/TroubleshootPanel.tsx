"use client";

import { useCallback, useEffect, useRef, useState } from "react";
import {
  ArrowClockwise,
  ArrowSquareOut,
  Fan,
  Lightbulb,
  Plugs,
  Power,
  Question,
  SpinnerGap,
  type Icon,
} from "@phosphor-icons/react";
import { Button } from "@/components/Button";
import { ErrorState } from "@/components/ErrorState";
import { StateDot, type DotTone } from "@/components/Panel";
import { ReportIssue } from "@/components/ReportIssue";
import { InlineSkeleton } from "@/components/Skeleton";
import { caught, type Failure } from "@/lib/errors";
import { findingsText, loadReport, PROBLEM_WORDS, takeFix, VERDICT_WORDS } from "@/lib/fixProblem";
import { diagCheck, isDemo, openExternal } from "@/lib/host";
import { rescanForDevices } from "@/lib/store";
import type { AboutReport } from "@/proto/AboutReport";
import type { CheckResult } from "@/proto/CheckResult";
import type { CheckVerdict } from "@/proto/CheckVerdict";
import type { DiagReport } from "@/proto/DiagReport";
import type { FixAction } from "@/proto/FixAction";
import type { ProblemKind } from "@/proto/ProblemKind";
import s from "./TroubleshootPanel.module.css";

const PAWNIO_PAGE = "https://github.com/namazso/PawnIO";
const OPENRGB_DEVICES = "https://openrgb.org/devices.html";

const CHOICES: Array<[ProblemKind, Icon]> = [
  ["service_down", Power],
  ["lights_not_working", Lightbulb],
  ["device_missing", Plugs],
  ["fans_not_working", Fan],
  ["other", Question],
];

const TONE: Record<CheckVerdict, DotTone> = { found: "warn", unknown: "work", ok: "ok" };
const ORDER: CheckVerdict[] = ["found", "unknown", "ok"];

/** The answer, before any detail. */
function headlineOf(checks: CheckResult[]): string {
  const count = (v: CheckVerdict) => checks.filter((c) => c.verdict === v).length;
  const found = count("found");
  const unknown = count("unknown");
  if (found > 0) return found === 1 ? "1 problem found" : `${found} problems found`;
  if (unknown === 0) return "Nothing wrong found";
  if (unknown === checks.length) return "Could not tell what is wrong";
  return `No problem found, but ${unknown} ${unknown === 1 ? "check" : "checks"} could not tell`;
}

/**
 * "Fix a problem" (#1140): the person picks what is wrong and reads what the checks found. Nothing
 * runs before a pick (or a link that named one), and everything a check says is shown in its own
 * words. The picker stays put; answers arrive below it.
 */
export function TroubleshootPanel({
  initialProblem = null,
  onFindings,
  compact = false,
  takesLinks = false,
}: {
  /** Help: a "Fix a problem" link, pressed anywhere, is answered here. */
  takesLinks?: boolean;
  /** The down screens: small keys in a row, so the answer is on screen in the smallest window. */
  compact?: boolean;
  /** Checked as soon as the panel opens: the person already said what is wrong. */
  initialProblem?: ProblemKind | null;
  /** The findings as report text, or `null` while there are none. */
  onFindings?: (text: string | null) => void;
}) {
  const [problem, setProblem] = useState<ProblemKind | null>(null);
  const [result, setResult] = useState<DiagReport | null>(null);
  const [checking, setChecking] = useState(false);
  const [rescanning, setRescanning] = useState(false);
  const [failure, setFailure] = useState<Failure | null>(null);
  const [fixFailure, setFixFailure] = useState<Failure | null>(null);
  // Open from the press on; `facts` is left out until they have been read.
  const [report, setReport] = useState<{ facts?: AboutReport | null } | null>(null);
  const latest = useRef(0);
  // Which question the panel is on. An answer that was asked for under an earlier one is dropped.
  const question = useRef(0);
  // The problem picked now, for what comes back after a wait.
  const picked = useRef<ProblemKind | null>(null);
  // A failed "Check again" removed that key: the keyboard goes back to the picked problem.
  const lostKey = useRef(false);
  const body = useRef<HTMLDivElement>(null);
  const readout = useRef<HTMLParagraphElement>(null);
  const tray = !isDemo();
  const found = useRef(onFindings);
  useEffect(() => {
    found.current = onFindings;
  });

  /** The old question and everything read for it, everywhere it was handed to. */
  const forget = useCallback(() => {
    question.current += 1;
    setResult(null);
    setReport(null);
    found.current?.(null);
  }, []);

  const run = useCallback(async (kind: ProblemKind, again = false) => {
    const mine = ++latest.current;
    picked.current = kind;
    lostKey.current = false;
    setProblem(kind);
    setFailure(null);
    setFixFailure(null);
    setChecking(true);
    // The same question keeps its old answer on screen while it is asked again; a new one does not.
    if (!again) forget();
    try {
      const answer = await diagCheck(kind);
      if (mine !== latest.current) return;
      setResult(answer);
      found.current?.(findingsText(answer));
    } catch (e) {
      if (mine !== latest.current) return;
      lostKey.current = again;
      forget();
      setFailure(caught(e));
    }
    setChecking(false);
  }, [forget]);

  const opened = useRef(false);
  useEffect(() => {
    if (opened.current || !initialProblem || !tray) return;
    opened.current = true;
    void run(initialProblem);
  }, [initialProblem, tray, run]);

  useEffect(() => {
    if (!takesLinks) return;
    return takeFix((kind) => {
      if (tray) void run(kind);
      (body.current?.closest("section") ?? body.current)?.scrollIntoView?.({ block: "start" });
    });
  }, [takesLinks, tray, run]);

  // A row that the next answer no longer has takes the keyboard with it: the answer gets it back.
  useEffect(() => {
    if (!checking && result && document.activeElement === document.body) readout.current?.focus();
  }, [checking, result]);
  useEffect(() => {
    if (checking || !failure || !lostKey.current || document.activeElement !== document.body) return;
    body.current?.querySelector<HTMLElement>('[aria-pressed="true"]')?.focus();
  }, [checking, failure]);

  const toggleReport = () => {
    if (report) return setReport(null);
    const asked = question.current;
    setReport({});
    void loadReport().then((facts) => {
      if (asked === question.current) setReport((open) => open && { facts });
    });
  };
  const reportView = (checksText: string | null) =>
    !report ? null : report.facts === undefined ? (
      <InlineSkeleton width="24ch" />
    ) : (
      <ReportIssue report={report.facts} checksText={checksText} compact />
    );

  const open = (href: string) => {
    setFixFailure(null);
    void openExternal(href).catch(() => setFixFailure("The link could not be opened in your browser."));
  };

  const rescan = async () => {
    setFixFailure(null);
    setRescanning(true);
    const asked = problem;
    try {
      const refused = await rescanForDevices();
      // Another problem picked meanwhile: this rescan's answer is no longer asked for.
      if (asked !== picked.current) return;
      if (refused) setFixFailure(refused);
      else if (asked) await run(asked, true);
    } finally {
      setRescanning(false);
    }
  };

  const fixKey = (fix: FixAction) =>
    fix === "rescan_devices" ? (
      <Button key={fix} size="sm" icon={<ArrowClockwise size={15} />} busy={rescanning} onClick={() => void rescan()}>
        Rescan devices
      </Button>
    ) : fix === "open_pawn_io_page" ? (
      <Button key={fix} size="sm" icon={<ArrowSquareOut size={15} />} onClick={() => open(PAWNIO_PAGE)}>
        Open the PawnIO download page
      </Button>
    ) : fix === "open_open_rgb_devices" ? (
      <Button key={fix} size="sm" variant="ghost" icon={<ArrowSquareOut size={15} />} onClick={() => open(OPENRGB_DEVICES)}>
        OpenRGB&apos;s device list
      </Button>
    ) : null;

  const findings = result?.checks ?? [];
  // Anything wrong, unsure or with something to do gets a row; the rest is one line of names.
  const rows = ORDER.flatMap((v) => findings.filter((c) => c.verdict === v && (v !== "ok" || c.next || c.fixes.length > 0)));
  const fine = findings.filter((c) => !rows.includes(c));
  const headline = checking ? (result ? "Checking again" : "Checking your PC") : result ? headlineOf(findings) : "";

  if (!tray) {
    return (
      <div className={s.body} ref={body}>
        <p className={s.lead}>Checks run in the tray app. Use canvas-rgb diag check from a terminal instead.</p>
        <div className={s.keys}>
          <Button size="sm" icon={<ArrowSquareOut size={15} />} aria-expanded={report !== null} onClick={toggleReport}>
            Report issue
          </Button>
        </div>
        {reportView(null)}
      </div>
    );
  }

  return (
    <div className={s.body} ref={body}>
      {compact ? null : <p className={s.lead}>What is wrong?</p>}
      <div className={compact ? s.chips : s.picks} role="group" aria-label="What is wrong?">
        {CHOICES.map(([kind, Glyph]) => (
          <Button
            key={kind}
            size={compact ? "sm" : "md"}
            className={compact ? s.chip : s.pick}
            aria-pressed={problem === kind}
            onClick={() => void run(kind)}
          >
            {compact ? null : <span className={s.led} aria-hidden="true" />}
            <Glyph size={compact ? 15 : 20} aria-hidden="true" />
            <span className={s.pickWords}>{PROBLEM_WORDS[kind]}</span>
          </Button>
        ))}
      </div>
      <div className={s.answer} data-on={headline !== "" || failure !== null || undefined}>
        {checking ? <SpinnerGap className="spin" size={18} weight="bold" aria-hidden="true" /> : null}
        <p className={s.headline} role="status" ref={readout} tabIndex={-1}>
          {headline}
        </p>
        {result && problem ? (
          <Button size="sm" variant="ghost" icon={<ArrowClockwise size={15} />} busy={checking} onClick={() => void run(problem, true)}>
            Check again
          </Button>
        ) : null}
      </div>
      {failure && problem ? (
        <ErrorState
          message="The checks could not run."
          error={failure}
          onRetry={() => void run(problem)}
          keys={
            <Button size="sm" icon={<ArrowSquareOut size={15} />} aria-expanded={report !== null} onClick={toggleReport}>
              Report issue
            </Button>
          }
        />
      ) : null}
      {rows.length > 0 ? (
        <ul className={s.findings} aria-label="What the checks found">
          {rows.map((c) => (
            <li key={c.id} data-verdict={c.verdict}>
              <div className={s.name}>
                <StateDot tone={TONE[c.verdict]}>{VERDICT_WORDS[c.verdict]}</StateDot>
                <h3>{c.title}</h3>
              </div>
              <p>{c.summary}</p>
              {c.next ? <p className={s.next}>{c.next}</p> : null}
              {c.fixes.some((f) => f !== "retry") ? <div className={s.keys}>{c.fixes.map(fixKey)}</div> : null}
            </li>
          ))}
        </ul>
      ) : null}
      {fine.length > 0 ? <p className={s.fine}>Fine: {fine.map((c) => c.title).join(", ")}</p> : null}
      {fixFailure ? <ErrorState compact error={fixFailure} /> : null}
      {result ? (
        <div className={s.hand}>
          <span>Still not working?</span>
          <Button
            size="sm"
            variant={findings.some((c) => c.verdict === "found") ? "default" : "primary"}
            icon={<ArrowSquareOut size={15} />}
            aria-expanded={report !== null}
            onClick={toggleReport}
          >
            Report with these findings
          </Button>
        </div>
      ) : null}
      {reportView(result ? findingsText(result) : null)}
    </div>
  );
}
