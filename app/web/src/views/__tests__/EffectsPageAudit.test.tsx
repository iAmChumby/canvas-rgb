import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { refreshAll } from "@/lib/store";
import { EffectsView } from "@/views/EffectsView";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";

// The Effects page's audit fixes: the empty library's import key, a filtered emptiness that
// names its inputs and offers the way back, the count's plural, the combined category chips,
// the menu caret and the delete question's object.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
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

const setState = (tokens: string) =>
  window.history.replaceState({}, "", `/effects/?state=${tokens}`);

const mount = async (tokens = "complete") => {
  setState(tokens);
  await act(async () => {
    await refreshAll();
  });
  return render(
    <>
      {/* The page's name lives in the status strip, so a page on its own needs a strip. */}
      <StripSlotsProvider>
        <StripSlot kind="title" />
        <StripSlot kind="actions" />
        <EffectsView />
      </StripSlotsProvider>
    </>,
  );
};

const count = () => screen.getByTestId("effect-count").textContent ?? "";
const search = () => screen.getByRole("textbox", { name: "Search effects" }) as HTMLInputElement;

describe("the empty library", () => {
  it("offers the import the sentence names, and its key opens the file picker", async () => {
    const view = await mount("empty:effects");
    expect(await view.findByText("No effects yet")).toBeTruthy();
    const click = vi.spyOn(HTMLInputElement.prototype, "click");
    const key = screen.getByRole("button", { name: "Import an effect" });
    fireEvent.click(key);
    // The hidden file input is the picker: the key opens it.
    expect(click).toHaveBeenCalled();
  });

  it("shows no inspector still loading an effect when the library is read and empty", async () => {
    const view = await mount("empty:effects");
    await view.findByText("No effects yet");
    expect(screen.queryByRole("region", { name: "Inspector" })).toBeNull();
    expect(view.container.querySelector(".rd-eff-body")?.getAttribute("data-empty")).toBe("true");
    // The New effect key still opens its chooser in the pane, so that path is not hidden away.
    fireEvent.click(screen.getByRole("button", { name: "New effect" }));
    fireEvent.click(await screen.findByRole("button", { name: "HTML effect" }));
    await screen.findByTestId("new-effect");
  });
});

describe("a search that matches nothing", () => {
  it("names the query, keeps the library's count and clears everything from one key", async () => {
    const view = await mount();
    await waitFor(() =>
      expect(view.container.querySelectorAll(".effect-card-open").length).toBeGreaterThan(1),
    );
    fireEvent.change(search(), { target: { value: "zzzzqq" } });
    expect(await screen.findByText("No effect found for “zzzzqq”.")).toBeTruthy();
    // The library still holds its effects: the title does not agree that it is empty.
    await waitFor(() => expect(count()).toBe("12 effects"));

    fireEvent.click(screen.getByRole("button", { name: "Clear the search and filters" }));
    expect(search().value).toBe("");
    // The key that was pressed is gone: the keyboard lands in the search field, not on the page.
    expect(document.activeElement).toBe(search());
    await waitFor(() =>
      expect(view.container.querySelectorAll(".effect-card-open").length).toBeGreaterThan(1),
    );
  });

  it("names a category that is on beside the query", async () => {
    await mount();
    fireEvent.click(screen.getByRole("button", { name: "Motion" }));
    fireEvent.change(search(), { target: { value: "zzzzqq" } });
    expect(await screen.findByText("No effect found for “zzzzqq” in Motion.")).toBeTruthy();
    // The category is still on: the message named it rather than clearing it.
    expect(screen.getByRole("button", { name: "Motion" }).getAttribute("aria-pressed")).toBe("true");
  });
});

describe("the search field", () => {
  it("clears from its own key and from Escape", async () => {
    await mount();
    fireEvent.change(search(), { target: { value: "solid" } });
    expect(search().value).toBe("solid");
    fireEvent.click(screen.getByRole("button", { name: "Clear the search" }));
    expect(search().value).toBe("");
    expect(document.activeElement).toBe(search());

    fireEvent.change(search(), { target: { value: "rain" } });
    fireEvent.keyDown(search(), { key: "Escape" });
    expect(search().value).toBe("");
  });
});

describe("the count", () => {
  it("says one effect, not one effects", async () => {
    await mount();
    fireEvent.change(search(), { target: { value: "aurora" } });
    await waitFor(() => expect(count()).toBe("1 effect"));
  });
});

describe("the category chips", () => {
  it("combine: a second press adds a category instead of replacing the first", async () => {
    await mount();
    fireEvent.click(screen.getByRole("button", { name: "Motion" }));
    fireEvent.click(screen.getByRole("button", { name: "Nature" }));
    const motion = screen.getByRole("button", { name: "Motion" });
    const nature = screen.getByRole("button", { name: "Nature" });
    expect(motion.getAttribute("aria-pressed")).toBe("true");
    expect(nature.getAttribute("aria-pressed")).toBe("true");
    // 3 motion effects and 3 nature effects.
    await waitFor(() => expect(count()).toBe("6 effects"));
    // A second press takes one away again.
    fireEvent.click(motion);
    expect(motion.getAttribute("aria-pressed")).toBe("false");
    await waitFor(() => expect(count()).toBe("3 effects"));
  });
});

describe("the New effect key", () => {
  it("draws the caret that says it opens a menu", async () => {
    await mount();
    const key = screen.getByRole("button", { name: "New effect" });
    expect(key.getAttribute("aria-haspopup")).toBe("menu");
    // The plus, and the caret after it.
    expect(key.querySelectorAll("svg")).toHaveLength(2);
  });
});
