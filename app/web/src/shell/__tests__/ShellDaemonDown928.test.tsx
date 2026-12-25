import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useEffect, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "@/lib/endpoints";
import { cancelNavigation, requestNavigation, setNavigationGuard } from "@/lib/navigationGuard";
import { patchSnap, refreshStatus } from "@/lib/store";
import { Shell } from "@/shell/Shell";

// #928 (redesigned after review): when the service stops answering, the Shell asks once whether
// the page holds unsaved work (the navigation guard). No guard: the down panel replaces the page,
// exactly as before. Guard: the page simply stays, visible and usable, under one standing notice,
// until the service answers or the person leaves; the decision is latched for the outage, so
// undoing the last stroke does not flip the page to the panel.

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

/** A page with work in it: a text field, a shortcut counter, and the navigation guard while dirty. */
function KeptPage() {
  const [text, setText] = useState("");
  const [keys, setKeys] = useState(0);
  const [leaving, setLeaving] = useState(false);
  const dirty = text !== "";
  useEffect(() => {
    if (!dirty) return;
    setNavigationGuard(() => {
      setLeaving(true);
      return false;
    });
    return () => setNavigationGuard(null);
  }, [dirty]);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "z") setKeys((n) => n + 1);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);
  return (
    <div>
      <label>
        Kept work
        <input aria-label="Kept work" value={text} onChange={(e) => setText(e.target.value)} />
      </label>
      <span data-testid="keys">{keys}</span>
      {leaving && (
        <div role="alertdialog" aria-label="Leave this page?">
          <span>Leave this page?</span>
          <button type="button" onClick={() => setLeaving(false)}>
            Keep editing
          </button>
        </div>
      )}
    </div>
  );
}

const setScenario = (state: string) => window.history.replaceState({}, "", `/?state=${state}`);

beforeEach(() => {
  vi.spyOn(console, "error").mockImplementation(() => undefined);
  globalThis.ResizeObserver ??= class {
    observe() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
});

afterEach(() => {
  cleanup();
  setNavigationGuard(null);
  cancelNavigation();
  patchSnap({ status: null, statusError: null, statusFault: null });
  setScenario("html");
  startPreview.mockClear();
  stopPreview.mockClear();
  vi.restoreAllMocks();
});

describe("the page while the service is down (#928)", () => {
  it("a guarded page stays visible and usable under the notice until the service answers", async () => {
    setScenario("html");
    render(
      <Shell>
        <KeptPage />
      </Shell>,
    );
    const field = await screen.findByLabelText("Kept work");
    fireEvent.change(field, { target: { value: "painted" } });
    fireEvent.keyDown(document.body, { key: "z" });
    expect(screen.getByTestId("keys").textContent).toBe("1");

    // The service stops answering: two failed status reads, as the poll loop sees them.
    setScenario("daemon-down");
    await act(async () => {
      await refreshStatus();
      await refreshStatus();
    });

    // No down panel: the page stays, with the notice above it.
    await waitFor(() => expect(screen.queryByRole("heading", { name: "canvas-rgb is not answering" })).toBeNull());
    expect(await screen.findByText(/Your unsaved work is still here/)).toBeTruthy();
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
    const kept = screen.getByLabelText("Kept work") as HTMLInputElement;
    expect(kept.value).toBe("painted");
    const wrapper = kept.closest(".page-enter") as HTMLElement;
    expect(wrapper.hasAttribute("inert")).toBe(false);
    expect(wrapper.hidden).toBe(false);

    // Usable as always: editing and its own shortcut both work while down.
    fireEvent.change(kept, { target: { value: "painted more" } });
    expect(kept.value).toBe("painted more");
    fireEvent.keyDown(document.body, { key: "z" });
    expect(screen.getByTestId("keys").textContent).toBe("2");

    // Leaving asks the normal question, inside the visible page.
    let went = false;
    requestNavigation(() => {
      went = true;
    });
    expect(went).toBe(false);
    expect(await screen.findByRole("alertdialog", { name: "Leave this page?" })).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Keep editing" }));

    // The decision latches: undoing the last stroke (the guard goes) does not flip to the panel.
    fireEvent.change(kept, { target: { value: "" } });
    expect(screen.queryByRole("heading", { name: "canvas-rgb is not answering" })).toBeNull();
    expect(screen.getByLabelText("Kept work")).toBeTruthy();
    expect(screen.getByText(/Your unsaved work is still here/)).toBeTruthy();

    // The service answers again: the notice goes, same page, work intact.
    fireEvent.change(kept, { target: { value: "again" } });
    setScenario("html");
    await act(async () => {
      await refreshStatus();
    });
    await waitFor(() => expect(screen.queryByText(/Your unsaved work is still here/)).toBeNull());
    expect((screen.getByLabelText("Kept work") as HTMLInputElement).value).toBe("again");
    fireEvent.keyDown(document.body, { key: "z" });
    expect(screen.getByTestId("keys").textContent).toBe("3");
  }, 30_000);

  it("a clean page is replaced by the down panel, exactly as today", async () => {
    setScenario("html");
    render(
      <Shell>
        <KeptPage />
      </Shell>,
    );
    await screen.findByLabelText("Kept work");

    setScenario("daemon-down");
    await act(async () => {
      await refreshStatus();
      await refreshStatus();
    });

    expect(await screen.findByRole("heading", { name: "canvas-rgb is not answering" })).toBeTruthy();
    expect(screen.queryByLabelText("Kept work")).toBeNull();
    expect(screen.queryByText(/Your unsaved work is still here/)).toBeNull();
  }, 30_000);

  it("a first start with the service down shows only the down panel, as today", async () => {
    setScenario("daemon-down");
    render(
      <Shell>
        <KeptPage />
      </Shell>,
    );
    expect(await screen.findByRole("heading", { name: "canvas-rgb is not answering" })).toBeTruthy();
    expect(screen.queryByLabelText("Kept work")).toBeNull();
  }, 30_000);

  it("engine down keeps a guarded page under its own notice words", async () => {
    setScenario("html");
    render(
      <Shell>
        <KeptPage />
      </Shell>,
    );
    const field = await screen.findByLabelText("Kept work");
    fireEvent.change(field, { target: { value: "painted" } });

    await act(async () => {
      patchSnap({ status: null, statusError: "the render engine did not answer", statusFault: "engine" });
    });

    expect(await screen.findByText(/rendering is stopped/)).toBeTruthy();
    expect(screen.getByText(/You can save it when the render engine is back/)).toBeTruthy();
    expect(screen.getByText(/the render engine did not answer/)).toBeTruthy();
    expect((screen.getByLabelText("Kept work") as HTMLInputElement).value).toBe("painted");
    expect(screen.queryByRole("heading", { name: "canvas-rgb is up, but rendering is stopped" })).toBeNull();

    // A request the page makes while down really goes out and fails; the work is kept.
    setScenario("daemon-down");
    await expect(api.effects()).rejects.toBeInstanceOf(Error);
    expect((screen.getByLabelText("Kept work") as HTMLInputElement).value).toBe("painted");

    setScenario("html");
    await act(async () => {
      await refreshStatus();
    });
    await waitFor(() => expect(screen.queryByText(/rendering is stopped/)).toBeNull());
    expect((screen.getByLabelText("Kept work") as HTMLInputElement).value).toBe("painted");
  }, 30_000);
});
