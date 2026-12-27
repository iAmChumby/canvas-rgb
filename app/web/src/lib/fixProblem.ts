// What "Fix a problem" (#1140) shares with the screens around it.

import { api } from "@/lib/endpoints";
import { reportPrefill } from "@/lib/host";
import type { AboutReport } from "@/proto/AboutReport";
import type { CheckVerdict } from "@/proto/CheckVerdict";
import type { DiagReport } from "@/proto/DiagReport";
import type { ProblemKind } from "@/proto/ProblemKind";

export const PROBLEM_WORDS: Record<ProblemKind, string> = {
  service_down: "canvas-rgb won't start or keeps stopping",
  lights_not_working: "My lights aren't working",
  device_missing: "A device isn't showing up",
  fans_not_working: "Fans aren't working",
  other: "Something else",
};

export const VERDICT_WORDS: Record<CheckVerdict, string> = { found: "Problem", unknown: "Could not tell", ok: "Fine" };

/** The findings as a report carries them: the checks' own words, nothing rewritten. */
export function findingsText(report: DiagReport): string {
  const lines = report.checks.flatMap((c) => [
    `[${VERDICT_WORDS[c.verdict]}] ${c.title}: ${c.summary}`,
    ...(c.next ? [`  Next: ${c.next}`] : []),
  ]);
  return [`Picked: ${PROBLEM_WORDS[report.problem]}`, ...lines].join("\n");
}

/**
 * The facts a report opens with: canvas-rgb's own when it answers, the tray's when it does not,
 * and `null` when neither can be asked. The report is still offered then.
 */
export async function loadReport(): Promise<AboutReport | null> {
  try {
    return await api.aboutReport();
  } catch {
    try {
      return { markdown: "", ...(await reportPrefill()) };
    } catch {
      return null;
    }
  }
}

// A "Fix a problem" link names the problem here. Help takes it at once when it is open, and
// otherwise as it opens; a problem is handed over once.
let asked: ProblemKind | null = null;
let taker: ((problem: ProblemKind) => void) | null = null;
export function askFix(problem: ProblemKind) {
  if (taker) taker(problem);
  else asked = problem;
}
export function takeFix(take: (problem: ProblemKind) => void): () => void {
  taker = take;
  const waiting = asked;
  asked = null;
  if (waiting) take(waiting);
  return () => {
    taker = null;
  };
}
