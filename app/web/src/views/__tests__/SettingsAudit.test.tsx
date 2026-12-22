// B20 audit fixes on the Settings page (#728, #733, #734, #736, #738, #740, #744, #745, #756).
// Each test asserts what a person sees: the words on screen, the control that is gone, and
// the card a save error lands in.
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { api } from "@/lib/endpoints";
import { ApiFailure } from "@/lib/errors";
import { INITIAL_SETTINGS } from "@/lib/fixtures";
import { patchSnap } from "@/lib/store";
import { ColorPicker } from "@/components/ColorPicker";
import { StateDot, type DotTone } from "@/components/Panel";
import { SettingsView } from "@/views/SettingsView";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => undefined, replace: () => undefined }),
  usePathname: () => "/",
}));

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
  if (!("PointerEvent" in window)) {
    class PE extends MouseEvent {
      pointerId: number;
      constructor(type: string, init: PointerEventInit = {}) {
        super(type, init);
        this.pointerId = init.pointerId ?? 1;
      }
    }
    (window as unknown as { PointerEvent: unknown }).PointerEvent = PE;
  }
  const captured = new Set<number>();
  HTMLElement.prototype.setPointerCapture = (id: number) => void captured.add(id);
  HTMLElement.prototype.releasePointerCapture = (id: number) => void captured.delete(id);
  HTMLElement.prototype.hasPointerCapture = (id: number) => captured.has(id);
});

afterEach(async () => {
  cleanup();
  vi.restoreAllMocks();
  patchSnap({ settings: null, settingsError: null });
});

describe("the hex field (#744, #745)", () => {
  it("keeps the colour in its accessible name, with the format as a visible, described hint", () => {
    render(<ColorPicker label="Colour" value="#00d8a0" onChange={() => undefined} />);
    // The accessible name says which colour the field edits (the Effects editor finds it
    // as "Ink hex value"); the visible label states the true accepted formats.
    const field = screen.getByLabelText("Colour hex value") as HTMLInputElement;
    expect(screen.getByText("Hex (#RGB or #RRGGBB)")).toBeTruthy();
    const describedIds = (field.getAttribute("aria-describedby") ?? "").split(" ").filter(Boolean);
    const hint = describedIds.map((id) => document.getElementById(id)?.textContent ?? "").join(" ");
    expect(hint).toContain("#RGB");
    expect(hint).toContain("#RRGGBB");
  });

  it("says what is wrong, and how to fix it, when the hex is malformed", () => {
    render(<ColorPicker label="Colour" value="#00d8a0" onChange={() => undefined} />);
    const field = screen.getByLabelText("Colour hex value") as HTMLInputElement;
    fireEvent.change(field, { target: { value: "redx" } });
    const message = screen.getByText("Enter 3 or 6 hex digits, for example #F80 or #FF8800");
    expect((field.getAttribute("aria-describedby") ?? "").split(" ")).toContain(message.id);
    expect(field.getAttribute("aria-invalid")).toBe("true");
  });
});

describe("status marks (#728)", () => {
  it("draws a different glyph for each tone, not one dot in five colours", () => {
    const tones: DotTone[] = ["ok", "work", "warn", "down", "mute"];
    const marks = tones.map((tone) => {
      const { container, unmount } = render(<StateDot tone={tone}>{tone}</StateDot>);
      const svg = container.querySelector("svg");
      const html = svg?.outerHTML;
      unmount();
      return html;
    });
    for (const mark of marks) expect(mark, "each tone carries an icon").toBeTruthy();
    expect(new Set(marks).size, "no two tones share a glyph").toBe(tones.length);
  });
});

describe("SettingsView (B20)", () => {
  it("says changes save automatically, and has no second Brightness slider", async () => {
    patchSnap({ settings: { ...INITIAL_SETTINGS, boot_color: null } });
    render(<SettingsView />);
    expect(screen.getByText("Changes save automatically")).toBeTruthy();
    expect(screen.queryByRole("slider", { name: "Brightness" })).toBeNull();
    expect(screen.getByRole("button", { name: "Export everything" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Import everything" })).toBeTruthy();
  });

  it("shows None for the boot colour when none is set, and says why Clear is off", () => {
    patchSnap({ settings: { ...INITIAL_SETTINGS, boot_color: null } });
    render(<SettingsView />);
    expect(screen.getByText("None")).toBeTruthy();
    expect(screen.getByText("No colour set")).toBeTruthy();
    const clear = screen.getByRole("button", { name: "Clear" }) as HTMLButtonElement;
    expect(clear.disabled).toBe(true);
  });

  it("flashes Saved in place when a setting saves", async () => {
    patchSnap({ settings: { ...INITIAL_SETTINGS } });
    render(<SettingsView />);
    fireEvent.click(screen.getByRole("switch", { name: "Black on lock and monitors off" }));
    expect(await screen.findByText("Saved", undefined, { timeout: 3000 })).toBeTruthy();
  });

  it("says an import replaced everything in the bundle", async () => {
    vi.spyOn(api, "configImport").mockResolvedValue({ ok: true, fans: { restored: true } });
    patchSnap({ settings: { ...INITIAL_SETTINGS } });
    const { container } = render(<SettingsView />);
    const input = container.querySelector('input[type="file"]') as HTMLInputElement;
    const file = new File(["{}"], "bundle.json", { type: "application/json" });
    fireEvent.change(input, { target: { files: [file] } });
    const note = await screen.findByText("Imported bundle.json. Everything in it replaced what was here, your fan profiles too.");
    expect(note.closest('[role="status"]')).toBeTruthy();
  });

  it("says when an import left the fans as they were, and why (#862)", async () => {
    const fans = { restored: false, reason: "the fan service is not reachable" };
    vi.spyOn(api, "configImport").mockResolvedValue({ ok: true, fans });
    patchSnap({ settings: { ...INITIAL_SETTINGS } });
    const { container } = render(<SettingsView />);
    const input = container.querySelector('input[type="file"]') as HTMLInputElement;
    const file = new File(["{}"], "bundle.json", { type: "application/json" });
    fireEvent.change(input, { target: { files: [file] } });
    expect(
      await screen.findByText("Imported bundle.json. Your fans stayed as they were: the fan service is not reachable."),
    ).toBeTruthy();
  });

  it("puts a frame-rate save error in the Rendering card, beside the control", async () => {
    vi.spyOn(api, "putSettings").mockRejectedValue(new ApiFailure(422, "refused", "The frame rate was refused."));
    patchSnap({ settings: { ...INITIAL_SETTINGS } });
    render(<SettingsView />);
    const slider = screen.getByRole("slider", { name: "Frame rate" });
    fireEvent.keyDown(slider, { key: "ArrowDown" });
    const message = await screen.findByText(/The frame rate was refused/);
    const rendering = screen.getByRole("heading", { name: "Rendering" }).closest("section");
    const setup = screen.getByRole("heading", { name: "Setup" }).closest("section");
    expect(rendering?.contains(message)).toBe(true);
    expect(setup?.contains(message)).toBe(false);
    expect(screen.queryByText("Saved")).toBeNull();
  });
});
