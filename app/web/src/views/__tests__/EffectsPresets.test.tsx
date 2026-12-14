import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import { NotifyHost } from "@/components/Notify";
import { api } from "@/lib/endpoints";
import type { EffectDetail } from "@/proto/EffectDetail";
import { refreshAll } from "@/lib/store";
import { stackLayerNames } from "@/lib/stackLayers";
import { EffectsView } from "@/views/EffectsView";

// The Effects view against the demo backend (`?state=presets`: Aurora, with the owner's presets
// "Slow dusk", running, and "Late shift"). The tests share one backend state, so they run in order.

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

afterEach(cleanup);

async function mount() {
  await refreshAll();
  render(
    <>
      <NotifyHost />
      <EffectsView />
    </>,
  );
  // The strip appears when the effect's detail has loaded.
  await screen.findByRole("button", { name: /^Apply preset Slow dusk/ });
}

const key = (name: string) =>
  screen.getByRole("button", { name: new RegExp(`^Apply preset ${name}( \\(modified\\))?$`) });

async function menuOf(name: string) {
  fireEvent.click(screen.getByRole("button", { name: `Actions for ${name}` }));
  return screen.findByRole("dialog", { name: `Actions for ${name}` });
}

describe("the Effects view with presets", () => {
  it("lights the preset the effect is running as", async () => {
    await mount();
    expect(key("Slow dusk").getAttribute("aria-pressed")).toBe("true");
    expect(key("Late shift").getAttribute("aria-pressed")).toBe("false");
  });

  it("Duplicate numbers the copies Name 2, then Name 3", async () => {
    await mount();
    for (const copy of ["Late shift 2", "Late shift 3"]) {
      const menu = await menuOf("Late shift");
      fireEvent.click(within(menu).getByRole("button", { name: /Duplicate/ }));
      await screen.findByRole("button", { name: `Apply preset ${copy}` });
    }
  });

  it("deleting another preset keeps the running key lit, and Undo puts it back once", async () => {
    await mount();
    const menu = await menuOf("Late shift 3");
    // No question first: the delete goes out and the lane's Undo is the way back (ER2).
    fireEvent.click(within(menu).getByRole("button", { name: /^Delete/ }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Apply preset Late shift 3" })).toBeNull());
    expect(key("Slow dusk").getAttribute("aria-pressed")).toBe("true");
    // One way back, and one only: the notification lane's (#366). The strip used to print its own
    // "Deleted Late shift 3 / Undo" line beside the same toast, on its own 8 s timer.
    const undos = await screen.findAllByRole("button", { name: /Undo/ });
    expect(undos.length).toBe(1);
    // The strip's own line says what the lights run, never what was deleted.
    expect(document.querySelector(".preset-line")?.textContent ?? "").not.toContain("Deleted");
    fireEvent.click(undos[0] as HTMLElement);
    await screen.findByRole("button", { name: "Apply preset Late shift 3" });
    await waitFor(() => expect(screen.queryAllByRole("button", { name: /Undo/ }).length).toBe(0));
  });

  it("says another window changed the preset when Update finds a stale copy", async () => {
    await mount();
    // The sliders move off the preset.
    const speed = screen.getByLabelText("Speed value");
    fireEvent.focus(speed);
    fireEvent.change(speed, { target: { value: "55" } });
    fireEvent.blur(speed);
    await screen.findByText(/Changed from/, {}, { timeout: 3000 });
    // Another window overwrites the preset behind this one's back.
    const detail = await api.effect("aurora");
    const stored = detail.user_presets.find((p) => p.name === "Slow dusk");
    expect(stored).toBeTruthy();
    await api.replacePreset("aurora", "Slow dusk", {
      rename_to: null,
      props: { ...stored!.props, speed: { type: "number", value: 77 } },
      expected: stored!.props,
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: /Update/ }));
    });
    expect((await screen.findByText("Changed in another window")).textContent).toBe("Changed in another window");
  });

  it("says the preset was removed when another window deleted it", async () => {
    await mount();
    await api.deletePreset("aurora", "Late shift");
    await act(async () => {
      fireEvent.click(key("Late shift"));
    });
    expect(await screen.findByText("That preset was removed in another window")).toBeTruthy();
    // The list is read again: the key is gone.
    await waitFor(() => expect(screen.queryByRole("button", { name: /^Apply preset Late shift$/ })).toBeNull());
  });
});

describe("stackLayerNames", () => {
  const schema = (labels: string[], description = "") =>
    ({
      id: "stack:Test",
      name: "Test",
      description,
      needs: { audio: false, screen: false },
      properties: labels.map((label, index) => ({ key: `l${index + 1}.speed`, label })),
      presets: [],
      thumbnail: null,
    }) as unknown as EffectDetail["schema"];

  it("reads each layer's name from the part before the property label", () => {
    expect(stackLayerNames(schema(["Front fan · Speed", "Heat · Tint"]))).toEqual([
      "Front fan",
      "Heat",
    ]);
  });

  it("keeps a property label that holds the separator out of the layer name", () => {
    // The label is `Base · Speed · Fast`: the layer is "Base", the property is "Speed · Fast".
    expect(stackLayerNames(schema(["Base · Speed · Fast"]))).toEqual(["Base"]);
  });

  it("falls back to the description's names when no layer has a property", () => {
    expect(stackLayerNames(schema([], "2 layers: Gradient, Fire"))).toEqual(["Gradient", "Fire"]);
  });
});
