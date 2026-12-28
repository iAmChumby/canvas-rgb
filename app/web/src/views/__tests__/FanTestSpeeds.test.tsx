import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { demoRequest } from "@/lib/demo";
import { patchSnap } from "@/lib/store";
import type { FansStatus } from "@/proto/FansStatus";
import type { FanTestPhase } from "@/proto/FanTestPhase";
import { FansView } from "@/views/FansView";

// A pass needs an answer that matches the fan that sped up, so the speeds must not give it (#1146).

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => undefined, replace: () => undefined }),
  usePathname: () => "/fans/",
}));

beforeAll(() => {
  window.matchMedia = ((query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
  const observer = class {
    observe() {}
    unobserve() {}
    disconnect() {}
    takeRecords() {
      return [];
    }
  };
  globalThis.ResizeObserver = observer as unknown as typeof ResizeObserver;
  globalThis.IntersectionObserver = observer as unknown as typeof IntersectionObserver;
  Element.prototype.scrollTo = (() => {}) as typeof Element.prototype.scrollTo;
});

afterEach(() => {
  cleanup();
  patchSnap({ fans: null, fansError: null });
});

const cards = () => document.querySelector('[data-slot="fan-test-live-cards"]');

async function show(phase: FanTestPhase, message: string | null = null) {
  const fans = (await demoRequest("GET", "/api/v1/fans", undefined)) as FansStatus;
  patchSnap({ fans: { ...fans, test: { phase, step: 2, steps: 8, message, results: [] } }, fansError: null });
  render(<FansView />);
  await screen.findByText("Live fan speeds");
}

describe("the live speeds during a fan test", () => {
  it.each<FanTestPhase>(["measuring", "spinning", "restoring", "asking"])("are hidden while the person has to judge: %s", async (phase) => {
    await show(phase);
    expect(cards()).toBeNull();
    expect(screen.getByText(/^Hidden until you answer/)).toBeTruthy();
  });

  it("are there during the last watch, when no question is open", async () => {
    await show("restoring", "Checking that every fan is back");
    expect(cards()).not.toBeNull();
    expect(screen.queryByText(/^Hidden until you answer/)).toBeNull();
  });

  it.each<FanTestPhase>(["ready"])("are there otherwise: %s", async (phase) => {
    await show(phase);
    expect(cards()).not.toBeNull();
  });
});
