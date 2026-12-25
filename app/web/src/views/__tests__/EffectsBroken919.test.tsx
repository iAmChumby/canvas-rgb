// #919 A-016/A-094: a failing effect says Failed with its reason instead of Running, and the
// preview belongs to the effect the daemon says it is showing, never another effect under this
// one's name.

import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { getSnap, patchSnap, refreshAll } from "@/lib/store";
import { previewingEffect } from "@/lib/status";
import { EffectsView } from "@/views/EffectsView";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";
import type { Group } from "@/proto/Group";
import type { ScenesResponse } from "@/proto/ScenesResponse";

const preview = vi.hoisted(() => ({ onFrame: vi.fn(() => () => undefined) }));

vi.mock("@/lib/preview", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/preview")>()),
  onFrame: preview.onFrame,
}));
vi.mock("@/lib/motion", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/motion")>()),
  useDocumentVisible: () => true,
}));
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => undefined, replace: () => undefined }),
  usePathname: () => "/effects/",
}));
vi.mock("next/link", () => ({
  default: ({ href, children }: { href: string; children?: React.ReactNode }) => <a href={href}>{children}</a>,
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const REASON = "script: Error: oops is not defined";

beforeAll(() => {
  Object.defineProperty(document, "visibilityState", { value: "visible", configurable: true });
  Object.defineProperty(HTMLCanvasElement.prototype, "getContext", {
    configurable: true,
    value: () => ({
      createImageData: (w: number, h: number) => ({ data: new Uint8ClampedArray(w * h * 4) }),
      putImageData: () => undefined,
    }),
  });
  window.history.replaceState({}, "", "/effects/?state=html,stack");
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
  preview.onFrame.mockClear();
});

function group(id: string, name: string, effect: string): Group {
  return {
    id,
    name,
    members: ["openrgb:strip-1#z0"],
    plays: { type: "effect", effect, props: {} },
    mode: "flow_across",
    brightness: 100,
  };
}

function brokenScenes(): ScenesResponse {
  const groups = [group("g-broken", "Broken", "aurora"), group("g-good", "Good", "white")];
  return {
    active: "s",
    scenes: [{ id: "s", name: "Scene", rev: 1, groups }],
    group_states: [
      { id: "g-broken", failed: REASON, fits: [] },
      { id: "g-good", failed: null, fits: [] },
    ],
  };
}

async function mountBroken() {
  await act(async () => {
    await refreshAll();
  });
  patchSnap({
    status: {
      ...getSnap().status!,
      active_scene: { id: "s", name: "Scene" },
      power: "running",
      active_effects: ["aurora", "white"],
      preview_effect: "white",
      failed_effects: [{ effect: "aurora", reason: REASON }],
    },
    scenes: brokenScenes(),
  });
  const view = render(
    <StripSlotsProvider>
      <StripSlot kind="title" />
      <StripSlot kind="actions" />
      <EffectsView />
    </StripSlotsProvider>,
  );
  fireEvent.click(await screen.findByRole("button", { name: /^Aurora/ }));
  await screen.findByRole("heading", { name: "Aurora" });
  return view;
}

describe("a failing effect (#919)", () => {
  it("shows Failed with the script error, and its tile does not read running", async () => {
    const view = await mountBroken();
    expect(await screen.findAllByText("Failed")).toBeTruthy();
    expect(screen.getByText(`The effect is failing: ${REASON}`)).toBeTruthy();
    const badge = view.container.querySelector('.effect-card-badge[data-failed="true"]');
    expect(badge?.textContent).toContain("failed");
    expect(badge?.getAttribute("data-tip")).toBe(REASON);
    await waitFor(() => expect(preview.onFrame).not.toHaveBeenCalled());
  });

  it("shows the working effect as the live one when the preview belongs to it", async () => {
    await mountBroken();
    fireEvent.click(await screen.findByRole("button", { name: /^White/ }));
    await screen.findByRole("heading", { name: "White" });
    expect(screen.queryByText(`The effect is failing: ${REASON}`)).toBeNull();
    expect(await screen.findByText("Running")).toBeTruthy();
    await screen.findByText("Live");
  });

  it("keeps the live picture of a failing effect that still draws", async () => {
    await mountBroken();
    // A runtime script failure is reported while the effect still draws, so the preview belongs
    // to it and stays live instead of hiding the picture.
    patchSnap({
      status: {
        ...getSnap().status!,
        preview_effect: "aurora",
        failed_effects: [{ effect: "aurora", reason: REASON }],
      },
    });
    await waitFor(() => expect(preview.onFrame).toHaveBeenCalled());
    expect(await screen.findByText("Failed")).toBeTruthy();
    expect(screen.getByText(`The effect is failing: ${REASON}`)).toBeTruthy();
    expect(await screen.findByText("Live")).toBeTruthy();
    expect(screen.queryByText("Not live")).toBeNull();
  });

  it("the preview component follows preview_effect, never another effect's frames", async () => {
    const { EffectPreview } = await import("@/components/EffectPreview");
    patchSnap({
      status: { ...getSnap().status!, preview_effect: "white", active_effects: ["aurora", "white"] },
    });
    const wrong = render(<EffectPreview id="aurora" />);
    await waitFor(() => expect(preview.onFrame).not.toHaveBeenCalled());
    wrong.unmount();

    const right = render(<EffectPreview id="white" />);
    await waitFor(() => expect(preview.onFrame).toHaveBeenCalled());
    right.unmount();
  });

  it("treats a reported null preview as no live effect, and only an older daemon falls back", () => {
    const base = getSnap().status!;
    expect(previewingEffect({ ...base, preview_effect: "white" })).toBe("white");
    expect(previewingEffect({ ...base, preview_effect: null })).toBeNull();
    const older = { ...base, preview_effect: undefined, active_effects: ["aurora"] };
    expect(previewingEffect(older)).toBe("aurora");
  });
});
