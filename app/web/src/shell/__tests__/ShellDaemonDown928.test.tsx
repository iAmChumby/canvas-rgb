import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useEffect, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "@/lib/endpoints";
import { patchSnap, refreshStatus } from "@/lib/store";
import { Shell } from "@/shell/Shell";

// #928: when the background service stops answering for a few seconds, the page stays mounted
// under the down panel with its unsaved work in it — inert, deaf to shortcuts, sending
// nothing — and it is simply there again when the service answers.

const { startPreview, stopPreview } = vi.hoisted(() => ({
  startPreview: vi.fn(),
  stopPreview: vi.fn(),
}));

vi.mock("next/navigation", () => ({
  usePathname: () => "/",
  useRouter: () => ({ push: vi.fn(), replace: vi.fn(), prefetch: vi.fn() }),
}));

vi.mock("@/lib/preview", () => ({
  startHueTint: () => () => undefined,
  startPreview,
  stopPreview,
  onFrame: () => () => undefined,
}));

vi.mock("@/lib/liveInk", () => ({
  startLiveInk: () => () => undefined,
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

/** A page with work in it: a text field, a shortcut counter and a poll that counts successes. */
function KeptPage() {
  const [text, setText] = useState("");
  const [keys, setKeys] = useState(0);
  const [polls, setPolls] = useState(0);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "z") setKeys((n) => n + 1);
    };
    window.addEventListener("keydown", onKey);
    const timer = setInterval(() => {
      void api.effects().then(
        () => setPolls((n) => n + 1),
        () => undefined,
      );
    }, 25);
    return () => {
      window.removeEventListener("keydown", onKey);
      clearInterval(timer);
    };
  }, []);
  return (
    <div>
      <label>
        Kept work
        <input aria-label="Kept work" value={text} onChange={(e) => setText(e.target.value)} />
      </label>
      <span data-testid="keys">{keys}</span>
      <span data-testid="polls">{polls}</span>
    </div>
  );
}

const setScenario = (state: string) => window.history.replaceState({}, "", `/?state=${state}`);

beforeEach(() => {
  vi.spyOn(console, "error").mockImplementation(() => undefined);
});

afterEach(() => {
  cleanup();
  patchSnap({ status: null, statusError: null, statusFault: null });
  setScenario("html");
  startPreview.mockClear();
  stopPreview.mockClear();
  vi.restoreAllMocks();
});

describe("the page while the service is down (#928)", () => {
  it("keeps the page, work and preview; inert and sending nothing until it answers again", async () => {
    globalThis.ResizeObserver ??= class {
      observe() {}
      disconnect() {}
    } as unknown as typeof ResizeObserver;
    setScenario("html");
    render(
      <Shell>
        <KeptPage />
      </Shell>,
    );
    const field = await screen.findByLabelText("Kept work");
    fireEvent.change(field, { target: { value: "painted" } });
    await waitFor(() => expect(Number(screen.getByTestId("polls").textContent)).toBeGreaterThan(0));
    fireEvent.keyDown(document.body, { key: "z" });
    expect(screen.getByTestId("keys").textContent).toBe("1");
    const pollsUp = Number(screen.getByTestId("polls").textContent);
    expect(startPreview).toHaveBeenCalled();

    // The service stops answering: two failed status reads, as the poll loop sees them.
    setScenario("daemon-down");
    await act(async () => {
      await refreshStatus();
      await refreshStatus();
    });
    expect(await screen.findByRole("heading", { name: "canvas-rgb is not answering" })).toBeTruthy();

    // The page is still there, with the work in it, held inert and hidden under the panel.
    const kept = screen.getByLabelText("Kept work") as HTMLInputElement;
    expect(kept.value).toBe("painted");
    const held = kept.closest(".page-enter") as HTMLElement;
    expect(held).toBeTruthy();
    expect(held.hasAttribute("inert")).toBe(true);
    expect(held.getAttribute("aria-hidden")).toBe("true");
    expect(held.hidden).toBe(true);

    // Its shortcut does not fire, and its poll sends nothing that lands while it is down.
    fireEvent.keyDown(document.body, { key: "z" });
    expect(screen.getByTestId("keys").textContent).toBe("1");
    const pollsDown = Number(screen.getByTestId("polls").textContent);
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 150));
    });
    expect(Number(screen.getByTestId("polls").textContent)).toBe(pollsDown);
    expect(Number(screen.getByTestId("polls").textContent)).toBeGreaterThanOrEqual(pollsUp);
    // The preview was never stopped: it comes back on its own when the service does.
    expect(stopPreview).not.toHaveBeenCalled();

    // The service answers again: the same page, work intact, polling and shortcuts back.
    setScenario("html");
    await act(async () => {
      await refreshStatus();
    });
    await waitFor(() => expect(held.hidden).toBe(false));
    expect(held.hasAttribute("inert")).toBe(false);
    expect((screen.getByLabelText("Kept work") as HTMLInputElement).value).toBe("painted");
    expect(screen.queryByRole("heading", { name: "canvas-rgb is not answering" })).toBeNull();
    fireEvent.keyDown(document.body, { key: "z" });
    expect(screen.getByTestId("keys").textContent).toBe("2");
    await waitFor(() => expect(Number(screen.getByTestId("polls").textContent)).toBeGreaterThan(pollsDown));
  }, 30_000);

  it("a first start with the service down shows only the down panel, as today", async () => {
    globalThis.ResizeObserver ??= class {
      observe() {}
      disconnect() {}
    } as unknown as typeof ResizeObserver;
    setScenario("daemon-down");
    render(
      <Shell>
        <KeptPage />
      </Shell>,
    );
    expect(await screen.findByRole("heading", { name: "canvas-rgb is not answering" })).toBeTruthy();
    expect(screen.queryByLabelText("Kept work")).toBeNull();
  }, 30_000);
});
