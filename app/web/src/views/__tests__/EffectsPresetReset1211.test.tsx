// #1211: Reset on the preset strip is the same preset press and changes only the groups that
// already play the effect.

import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { NotifyHost } from "@/components/Notify";
import { api } from "@/lib/endpoints";
import { refreshAll } from "@/lib/store";
import { EffectsView } from "@/views/EffectsView";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  window.history.replaceState({}, "", "/effects/?state=presets");
  window.matchMedia = ((query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
  globalThis.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  globalThis.IntersectionObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
    takeRecords() {
      return [];
    }
  } as unknown as typeof IntersectionObserver;
  Element.prototype.scrollTo = (() => {}) as typeof Element.prototype.scrollTo;
  Element.prototype.scrollIntoView = (() => {}) as typeof Element.prototype.scrollIntoView;
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("Reset on the preset strip (#1211)", () => {
  it("changes only the groups that play the effect", async () => {
    await act(async () => {
      await refreshAll();
    });
    render(
      <>
        <NotifyHost />
        <EffectsView />
      </>,
    );
    await screen.findByRole("button", { name: /^Apply preset Slow dusk/ });
    // Move the speed off the preset so the strip offers Reset.
    const speed = screen.getByLabelText("Speed value");
    fireEvent.focus(speed);
    fireEvent.change(speed, { target: { value: "55" } });
    fireEvent.blur(speed);
    const reset = await screen.findByRole("button", { name: "Reset to Slow dusk" }, { timeout: 3000 });
    const activate = vi.spyOn(api, "activateEffect").mockResolvedValue({ ok: true });

    await act(async () => {
      fireEvent.click(reset);
    });

    await waitFor(() =>
      expect(activate).toHaveBeenCalledWith("aurora", {
        props: {},
        preset: "Slow dusk",
        groups: ["Case fans"],
      }),
    );
  });
});
