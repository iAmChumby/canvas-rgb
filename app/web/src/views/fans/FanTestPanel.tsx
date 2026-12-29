"use client";

import { Button } from "@/components/Button";
import { ErrorState } from "@/components/ErrorState";
import { FixLink } from "@/components/FixLink";
import { Panel, StateDot, type DotTone } from "@/components/Panel";
import type { Failure } from "@/lib/errors";
import type { FanTestAnswer } from "@/proto/FanTestAnswer";
import type { FanTestPhase } from "@/proto/FanTestPhase";
import type { FanTestResult } from "@/proto/FanTestResult";
import type { FanTestStatus } from "@/proto/FanTestStatus";
import type { FanTestStop } from "@/proto/FanTestStop";
import s from "./FanTestPanel.module.css";

export const FAN_TEST_INTRO_BODY =
  "canvas-rgb speeds up one fan at a time to full speed for up to 10 seconds, and you say which one you heard. It never slows a fan. Close other fan programs first. Windows will ask for permission. This board has not been tested by us.";

export const FAN_TEST_BLIND_MESSAGE =
  "The answers did not line up, so nothing was saved. You can try again.";

export const FAN_TEST_NO_RETURN_MESSAGE =
  "A fan did not return to its old speed. Restart your PC, and please report this.";

export const FAN_TEST_SILENT_MESSAGE =
  "The background service stopped answering. A fan may stay at full speed until it restarts. If one stays loud, restart your PC.";

export const FAN_TEST_INELIGIBLE_MESSAGE =
  "Another program is controlling a fan. Close it and try again.";

export const FAN_TEST_RESTART_HINT = "If a fan is silent or has stopped, restart your PC.";

export const FAN_TEST_BIOS_AND_RESTART =
  "Your BIOS controls your fans again. If one is silent or has stopped, restart your PC.";

export const FAN_TEST_FINAL_WATCH_MESSAGE = "Checking that every fan is back";

const ANSWER_KEYS: ReadonlyArray<{ label: string; answer: FanTestAnswer }> = [
  { label: "CPU cooler", answer: "cpu_cooler" },
  { label: "Case fan", answer: "case_fan" },
  { label: "Pump or radiator", answer: "pump_or_radiator" },
  { label: "Nothing", answer: "nothing" },
  { label: "Not sure", answer: "not_sure" },
  { label: "A fan slowed or stopped", answer: "something_slowed" },
];

/** The phases in which fan speeds would give the answer away: a pass needs the person's own (#1146).
 * Measuring counts too: before the second pulse, the graph still holds the first one. */
export const JUDGING: ReadonlySet<FanTestPhase> = new Set(["measuring", "spinning", "restoring", "asking"]);

export function isFanTestJudging(test: FanTestStatus | null | undefined): boolean {
  return !!test && JUDGING.has(test.phase);
}

export function isFanTestActive(test: FanTestStatus | null | undefined): boolean {
  return !!test && test.phase !== "done" && test.phase !== "stopped";
}

export function fanTestDismissKey(test: FanTestStatus | null | undefined): string | null {
  if (!test || isFanTestActive(test)) return null;
  return `${test.phase}:${test.step}:${test.steps}:${test.message ?? ""}:${test.stop ?? ""}:${test.results.length}`;
}

function resultLabel(result: FanTestResult): { text: string; tone: DotTone } {
  switch (result.kind) {
    case "passed":
      return { text: "Passed", tone: "ok" };
    case "no_rise":
      return { text: "No rise", tone: "mute" };
    case "mismatch":
      return { text: "Did not match", tone: "warn" };
    case "near_full_speed":
      return { text: "Near full speed", tone: "mute" };
    case "duty_unreadable":
      return { text: "Not readable", tone: "mute" };
    case "could_not_tell":
      return { text: "Could not tell", tone: "warn" };
    case "moved_together":
      return { text: `Moved with ${result.other}`, tone: "warn" };
  }
}

/**
 * The safety hint after a stop, with "Restart your PC" said once. When the service's own reason
 * already asks for a restart (a fan did not return), the safety condition is folded into that one
 * request instead of repeating it in the next sentence.
 */
function faultReason(reason: string): string {
  if (/restart your pc/i.test(reason)) {
    return reason.replace(/Restart your PC/i, "Restart your PC if a fan is silent or has stopped");
  }
  return reason ? `${reason} ${FAN_TEST_RESTART_HINT}` : FAN_TEST_RESTART_HINT;
}

function stopMessage(
  message: string | null | undefined,
  stop: FanTestStop | null | undefined,
): { text: string; tone: DotTone; canRetry: boolean } {
  const reason = (message ?? "").trim();
  if (stop === "after_write") {
    return {
      text: reason
        ? `The test stopped and saved nothing. ${reason} ${FAN_TEST_BIOS_AND_RESTART}`
        : `The test stopped and saved nothing. ${FAN_TEST_BIOS_AND_RESTART}`,
      tone: "warn",
      canRetry: true,
    };
  }
  if (stop === "before_write") {
    return {
      text: reason ? `The test stopped and saved nothing. ${reason}` : "The test stopped and saved nothing.",
      tone: "warn",
      canRetry: true,
    };
  }
  // fan_fault, or an older service that sends no stop field: careful wording, no Try again.
  return {
    text: `The test stopped and saved nothing. ${faultReason(reason)}`,
    tone: "down",
    canRetry: false,
  };
}

export function FanTestPanel({
  test,
  nameOf = (header) => header,
  silent,
  busy,
  error,
  onStart,
  onRunNext,
  onAnswer,
  onCancel,
  onRetry,
  onClose,
}: {
  test: FanTestStatus | null;
  /** The name the Fans page gives a header, so a result reads as the fan and never as the chip's id. */
  nameOf?: (header: string) => string;
  silent: boolean;
  busy: boolean;
  error: Failure | null;
  onStart: () => void | Promise<void>;
  onRunNext: () => void | Promise<void>;
  onAnswer: (answer: FanTestAnswer) => void | Promise<void>;
  onCancel: () => void | Promise<void>;
  onRetry?: () => void | Promise<void>;
  onClose: () => void;
}) {
  return (
    <div data-slot="fan-test-panel">
    <Panel title="Test your fans" className={s.panel}>
      {silent ? (
        <div className={s.panel} role="alert" data-slot="fan-test-silent">
          <StateDot tone="down">Service not answering</StateDot>
          <p className={s.body}>{FAN_TEST_SILENT_MESSAGE}</p>
          <div className={s.actions}>
            {onRetry && (
              <Button variant="primary" busy={busy} onClick={() => void onRetry()}>
                Try again
              </Button>
            )}
            <FixLink problem="fans_not_working" />
            <Button disabled={busy} onClick={onClose}>
              Back to Fans
            </Button>
          </div>
        </div>
      ) : test === null ? (
        <>
          <p className={s.body}>{FAN_TEST_INTRO_BODY}</p>
          <div className={s.actions}>
            <Button variant="primary" busy={busy} onClick={() => void onStart()}>
              Start test
            </Button>
            <Button disabled={busy} onClick={onClose}>
              Cancel
            </Button>
          </div>
        </>
      ) : test.phase === "ready" && test.step === 0 ? (
        <>
          <StateDot tone="work">Preparing</StateDot>
          <p className={s.body}>Reading your fans before starting.</p>
          <div className={s.actions}>
            <Button busy={busy} onClick={() => void onCancel()}>
              Cancel
            </Button>
          </div>
        </>
      ) : test.phase === "ready" ? (
        <>
          <p className={s.prompt}>{`Fan ${test.step} of ${test.steps}. Listen and look inside your PC.`}</p>
          {test.message && <p className={s.body}>{test.message}</p>}
          <div className={s.actions}>
            <Button variant="primary" busy={busy} onClick={() => void onRunNext()}>
              Speed up
            </Button>
            <Button disabled={busy} onClick={() => void onCancel()}>
              Cancel
            </Button>
          </div>
        </>
      ) : test.phase === "measuring" ? (
        <>
          <StateDot tone="work">Measuring</StateDot>
          <p className={s.prompt}>{`Fan ${test.step} of ${test.steps}. Checking current fan speeds.`}</p>
          <div className={s.actions}>
            <Button busy={busy} onClick={() => void onCancel()}>
              Cancel
            </Button>
          </div>
        </>
      ) : test.phase === "spinning" ? (
        <>
          <StateDot tone="work">Running</StateDot>
          <p className={s.prompt}>{`Fan ${test.step} of ${test.steps}. Listen and look inside your PC for up to 10 seconds.`}</p>
          <div className={s.actions}>
            <Button busy={busy} onClick={() => void onCancel()}>
              Cancel
            </Button>
          </div>
        </>
      ) : test.phase === "restoring" ? (
        test.message === FAN_TEST_FINAL_WATCH_MESSAGE ? (
          <>
            <StateDot tone="work">Checking</StateDot>
            <p className={s.prompt}>{FAN_TEST_FINAL_WATCH_MESSAGE}</p>
            <div className={s.actions}>
              <Button busy={busy} onClick={() => void onCancel()}>
                Cancel
              </Button>
            </div>
          </>
        ) : (
          <>
            <StateDot tone="work">Returning</StateDot>
            <p className={s.prompt}>{`Fan ${test.step} of ${test.steps}. Returning the fan to your BIOS.`}</p>
            <div className={s.actions}>
              <Button busy={busy} onClick={() => void onCancel()}>
                Cancel
              </Button>
            </div>
          </>
        )
      ) : test.phase === "asking" ? (
        <>
          <p className={s.prompt}>Which fan sped up?</p>
          <div className={s.actions}>
            {ANSWER_KEYS.map((item) => (
              <Button
                key={item.answer}
                variant="default"
                disabled={busy}
                onClick={() => void onAnswer(item.answer)}
              >
                {item.label}
              </Button>
            ))}
            <Button variant="ghost" disabled={busy} onClick={() => void onCancel()}>
              Cancel
            </Button>
          </div>
        </>
      ) : test.phase === "done" ? (
        (() => {
          const passed = test.results.filter((r) => r.result.kind === "passed").length;
          const summary =
            passed === 0
              ? "No fan passed. Your BIOS still controls them all."
              : `${passed} ${passed === 1 ? "fan" : "fans"} can now be controlled. The rest stay with your BIOS.`;
          return (
            <>
              <StateDot tone={passed > 0 ? "ok" : "warn"}>Test complete</StateDot>
              <p className={s.prompt}>{summary}</p>
              {test.results.length > 0 && (
                <ul className={s.results} aria-label="Fan test results">
                  {test.results.map((row) => {
                    const info = resultLabel(row.result);
                    return (
                      <li className={s.resultRow} key={row.header}>
                        <span>{nameOf(row.header)}</span>
                        <StateDot tone={info.tone}>{info.text}</StateDot>
                      </li>
                    );
                  })}
                </ul>
              )}
              <div className={s.actions}>
                <Button variant="primary" onClick={onClose}>
                  Done
                </Button>
              </div>
            </>
          );
        })()
      ) : (
        (() => {
          const stop = stopMessage(test.message, test.stop);
          return (
            <>
              <StateDot tone={stop.tone}>Test stopped</StateDot>
              <p className={s.body} role="alert">{stop.text}</p>
              <div className={s.actions}>
                {stop.canRetry && (
                  <Button variant="primary" busy={busy} onClick={() => void onStart()}>
                    Try again
                  </Button>
                )}
                <Button disabled={busy} onClick={onClose}>
                  Close
                </Button>
              </div>
            </>
          );
        })()
      )}
      {error && <ErrorState compact error={error} />}
    </Panel>
    </div>
  );
}
