import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FanTestPanel } from "@/views/fans/FanTestPanel";
import type { FanTestStatus } from "@/proto/FanTestStatus";

afterEach(cleanup);

const INTRO_BODY =
  "canvas-rgb speeds up one fan at a time to full speed for up to 10 seconds, and you say which one you heard. It never slows a fan. Close other fan programs first. Windows will ask for permission. This board has not been tested by us.";

function renderPanel(overrides: Partial<Parameters<typeof FanTestPanel>[0]> = {}) {
  const onStart = vi.fn().mockResolvedValue(undefined);
  const onRunNext = vi.fn().mockResolvedValue(undefined);
  const onAnswer = vi.fn().mockResolvedValue(undefined);
  const onCancel = vi.fn().mockResolvedValue(undefined);
  const onClose = vi.fn();
  const result = render(
    <FanTestPanel
      test={null}
      silent={false}
      busy={false}
      error={null}
      onStart={onStart}
      onRunNext={onRunNext}
      onAnswer={onAnswer}
      onCancel={onCancel}
      onClose={onClose}
      {...overrides}
    />,
  );
  return { ...result, onStart, onRunNext, onAnswer, onCancel, onClose };
}

describe("FanTestPanel", () => {
  it("shows the exact intro words and starts or cancels", () => {
    const { onStart, onClose } = renderPanel();
    expect(screen.getByText("Test your fans")).toBeTruthy();
    expect(screen.getByText(INTRO_BODY)).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Start test" }));
    expect(onStart).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("shows the exact prompt before each round and never mentions blind", () => {
    const test: FanTestStatus = { phase: "ready", step: 2, steps: 8, message: null, results: [] };
    const { onRunNext, onCancel } = renderPanel({ test });
    expect(screen.getByText("Fan 2 of 8. Listen and look inside your PC.")).toBeTruthy();
    expect(document.body.textContent?.toLowerCase()).not.toContain("blind");
    fireEvent.click(screen.getByRole("button", { name: "Speed up" }));
    expect(onRunNext).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onCancel).toHaveBeenCalledTimes(1);
  });

  it("'A fan slowed or stopped' is an ordinary answer, not red (red is for delete only)", () => {
    const test: FanTestStatus = { phase: "asking", step: 2, steps: 8, message: null, results: [] };
    renderPanel({ test });
    const slowed = screen.getByRole("button", { name: "A fan slowed or stopped" });
    expect(slowed.className).not.toContain("btn-danger");
  });

  it("shows the exact question and all six answer keys", () => {
    const test: FanTestStatus = { phase: "asking", step: 2, steps: 8, message: null, results: [] };
    const { onAnswer } = renderPanel({ test });
    expect(screen.getByText("Which fan sped up?")).toBeTruthy();
    expect(document.body.textContent?.toLowerCase()).not.toContain("blind");
    const pairs: Array<[string, string]> = [
      ["CPU cooler", "cpu_cooler"],
      ["Case fan", "case_fan"],
      ["Pump or radiator", "pump_or_radiator"],
      ["Nothing", "nothing"],
      ["Not sure", "not_sure"],
      ["A fan slowed or stopped", "something_slowed"],
    ];
    for (const [label, expected] of pairs) {
      fireEvent.click(screen.getByRole("button", { name: label }));
      expect(onAnswer).toHaveBeenCalledWith(expected);
    }
  });

  it("shows the exact done messages for passing and zero passing fans", () => {
    const passed: FanTestStatus = {
      phase: "done",
      step: 4,
      steps: 4,
      message: null,
      results: [
        { header: "cpu_fan", result: { kind: "passed" } },
        { header: "sys_fan1", result: { kind: "passed" } },
        { header: "sys_fan2", result: { kind: "passed" } },
        { header: "sys_fan3", result: { kind: "no_rise" } },
      ],
    };
    const names: Record<string, string> = { cpu_fan: "CPU fan", sys_fan1: "System fan 1" };
    const { rerender, onClose } = renderPanel({ test: passed, nameOf: (id) => names[id] ?? id });
    expect(screen.getByText("CPU fan")).toBeTruthy();
    expect(screen.queryByText("cpu_fan")).toBeNull();
    expect(screen.getByText("3 fans can now be controlled. The rest stay with your BIOS.")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Done" }));
    expect(onClose).toHaveBeenCalledTimes(1);

    rerender(
      <FanTestPanel
        test={{ ...passed, results: [{ header: "sys_fan1", result: { kind: "no_rise" } }] }}
        silent={false}
        busy={false}
        error={null}
        onStart={vi.fn()}
        onRunNext={vi.fn()}
        onAnswer={vi.fn()}
        onCancel={vi.fn()}
        onClose={vi.fn()}
      />,
    );
    expect(screen.getByText("No fan passed. Your BIOS still controls them all.")).toBeTruthy();
  });

  it("uses stop kind for stop messages, tone, and Try again without guessing from text", () => {
    const cases: Array<{
      test: FanTestStatus;
      silent?: boolean;
      expected: string;
      canRetry?: boolean;
      tone?: string;
    }> = [
      {
        test: {
          phase: "stopped",
          step: 2,
          steps: 8,
          message: "The CPU got too hot.",
          results: [],
          stop: "after_write",
        },
        expected:
          "The test stopped and saved nothing. The CPU got too hot. Your BIOS controls your fans again. If one is silent or has stopped, restart your PC.",
        canRetry: true,
        tone: "warn",
      },
      {
        test: {
          phase: "stopped",
          step: 3,
          steps: 8,
          message: "The answers did not line up, so nothing was saved. You can try again.",
          results: [],
          stop: "after_write",
        },
        expected:
          "The test stopped and saved nothing. The answers did not line up, so nothing was saved. You can try again. Your BIOS controls your fans again. If one is silent or has stopped, restart your PC.",
        canRetry: true,
        tone: "warn",
      },
      {
        test: {
          phase: "stopped",
          step: 2,
          steps: 8,
          message: "A fan slowed down or stopped.",
          results: [],
          stop: "fan_fault",
        },
        expected:
          "The test stopped and saved nothing. A fan slowed down or stopped. If a fan is silent or has stopped, restart your PC.",
        canRetry: false,
        tone: "down",
      },
      {
        test: {
          phase: "stopped",
          step: 2,
          steps: 8,
          message: "A fan did not return to its old speed. Restart your PC, and please report this.",
          results: [],
          stop: "fan_fault",
        },
        expected:
          "The test stopped and saved nothing. A fan did not return to its old speed. Restart your PC if a fan is silent or has stopped, and please report this.",
        canRetry: false,
        tone: "down",
      },
      {
        // Older service with no `stop` field reads as careful wording, down tone, no Try again.
        test: {
          phase: "stopped",
          step: 2,
          steps: 8,
          message: "The CPU got too hot.",
          results: [],
        },
        expected:
          "The test stopped and saved nothing. The CPU got too hot. If a fan is silent or has stopped, restart your PC.",
        canRetry: false,
        tone: "down",
      },
      {
        test: {
          phase: "stopped",
          step: 0,
          steps: 0,
          message: "Another program is controlling a fan. Close it and try again.",
          results: [],
          stop: "before_write",
        },
        expected: "The test stopped and saved nothing. Another program is controlling a fan. Close it and try again.",
        canRetry: true,
        tone: "warn",
      },
      {
        test: { phase: "spinning", step: 2, steps: 8, message: null, results: [] },
        silent: true,
        expected:
          "The background service stopped answering. A fan may stay at full speed until it restarts. If one stays loud, restart your PC.",
      },
    ];
    for (const c of cases) {
      const { container, unmount } = renderPanel({ test: c.test, silent: c.silent ?? false });
      expect(screen.getByText(c.expected)).toBeTruthy();
      expect(c.expected.match(/restart your pc/gi)?.length ?? 0).toBeLessThanOrEqual(1);
      if (c.canRetry !== undefined) {
        const retry = screen.queryByRole("button", { name: "Try again" });
        expect(Boolean(retry)).toBe(c.canRetry);
      }
      if (c.tone !== undefined) {
        const dot = container.querySelector(`[data-tone="${c.tone}"]`);
        expect(dot?.closest(".state")?.textContent).toContain("Test stopped");
      }
      unmount();
    }
  });

  it("offers retry, Fix a problem, and a way back to Fans when the service is silent", () => {
    const onRetry = vi.fn().mockResolvedValue(undefined);
    const { onClose } = renderPanel({
      test: { phase: "spinning", step: 2, steps: 8, message: null, results: [] },
      silent: true,
      onRetry,
    });
    expect(screen.getByText("Service not answering")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(onRetry).toHaveBeenCalledTimes(1);
    const fix = screen.getByRole("link", { name: "Fix a problem" });
    expect(fix.getAttribute("href")).toMatch(/^\/help\/?$/);
    fireEvent.click(screen.getByRole("button", { name: "Back to Fans" }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("shows the final watch message and Cancel during restoring after the last round", () => {
    const { onCancel } = renderPanel({
      test: {
        phase: "restoring",
        step: 8,
        steps: 8,
        message: "Checking that every fan is back",
        results: [],
      },
    });
    expect(screen.getByText("Checking that every fan is back")).toBeTruthy();
    expect(document.body.textContent).not.toContain("Returning the fan to your BIOS.");
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onCancel).toHaveBeenCalledTimes(1);
  });
});
