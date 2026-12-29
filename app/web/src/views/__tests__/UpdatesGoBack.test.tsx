// Going back on the Updates page (#1109): the key is there only with something to go back to, the
// question names both versions, Cancel changes nothing, and the choice reaches the tray once.

import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { patchSnap } from "@/lib/store";
import { UpdatesView } from "@/views/UpdatesView";
import { fixtureState } from "@/lib/demoUpdate";

const invoke = vi.fn<(cmd: string, args?: unknown) => Promise<unknown>>(async () => null);

beforeEach(() => {
  invoke.mockClear();
  window.__TAURI__ = { core: { invoke }, event: { listen: vi.fn(async () => () => undefined) } };
});

afterEach(() => {
  cleanup();
  delete window.__TAURI__;
  patchSnap({ update: null });
});

async function show(name: string) {
  patchSnap({ update: fixtureState(name) });
  render(<UpdatesView />);
  await act(async () => {});
}

const sent = () => invoke.mock.calls.filter(([cmd]) => cmd === "update_rollback");
const key = () => screen.queryByRole("button", { name: "Go back to 0.1.0" }) as HTMLButtonElement | null;

describe("going back", () => {
  it("is not drawn with nothing to go back to", async () => {
    await show("up-to-date");
    expect(screen.queryByRole("button", { name: /Go back/ })).toBeNull();
  });

  it("asks which settings, naming both versions, and Cancel starts nothing", async () => {
    await show("go-back");
    fireEvent.click(key()!);
    const dialog = screen.getByRole("alertdialog", { name: "Go back to canvas-rgb 0.1.0?" });
    expect(dialog.textContent).toContain("You have 0.1.1 now.");
    expect(dialog.textContent).toContain("This needs an internet connection.");
    expect(document.activeElement).toBe(within(dialog).getByRole("button", { name: "Cancel" }));
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(sent()).toHaveLength(0);
  });

  it.each([
    ["Settings from before the update", "before"],
    ["My settings now", "keep"],
  ])("%s sends that choice once", async (name, settings) => {
    await show("go-back");
    fireEvent.click(key()!);
    fireEvent.click(screen.getByRole("button", { name }));
    await act(async () => {});
    expect(sent()).toEqual([["update_rollback", { settings }]]);
  });

  it("offers one Go back without a settings copy", async () => {
    await show("go-back-no-copy");
    fireEvent.click(key()!);
    expect(screen.queryByRole("button", { name: "My settings now" })).toBeNull();
    const goBack = screen.getByRole("button", { name: "Go back" });
    expect(goBack.className).not.toContain("btn-primary");
    fireEvent.click(goBack);
    await act(async () => {});
    expect(sent()).toEqual([["update_rollback", { settings: "keep" }]]);
  });

  it("holds the other keys while it runs and offers Cancel only during the download", async () => {
    await show("back-downloading");
    expect(key()).toBeNull();
    expect((screen.getByRole("button", { name: "Check now" }) as HTMLButtonElement).disabled).toBe(true);
    expect(screen.getByText("Check is off while going back.")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Cancel download" })).toBeTruthy();
    act(() => patchSnap({ update: fixtureState("back-starting") }));
    expect(screen.queryByRole("button", { name: "Cancel download" })).toBeNull();
    expect(screen.getByText("Going back to canvas-rgb 0.1.0. Windows will ask for permission.")).toBeTruthy();
  });

  it("says why it could not go back", async () => {
    await show("back-failed");
    expect(
      screen.getByText(/canvas-rgb could not go back\. Setup stopped before changing anything: Setup could not replace canvas-rgb\.exe/),
    ).toBeTruthy();
    expect(screen.getByText(/save diagnostics from Help/i)).toBeTruthy();
  });

  it("shows the notice, demotes the skipped release button, and dismisses once", async () => {
    await show("went-back");
    expect(screen.getByText("Went back to canvas-rgb 0.1.0. 0.1.1 is skipped until a newer release.")).toBeTruthy();
    const install = screen.getByRole("button", { name: /Install 0\.1\.1 anyway/ });
    expect(install.className).not.toContain("btn-primary");
    expect(invoke.mock.calls.filter(([cmd]) => cmd === "update_dismiss_updated")).toHaveLength(1);
  });
});
