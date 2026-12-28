import { act, cleanup, fireEvent, render, renderHook, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { dismissNotifications, NotifyHost } from "@/components/Notify";
import { api } from "@/lib/endpoints";
import { ApiFailure } from "@/lib/errors";
import { isDemo, openExternal } from "@/lib/host";
import { patchSnap, refreshDevices, refreshFans } from "@/lib/store";
import { DevicesView } from "@/views/DevicesView";
import { FansView } from "@/views/FansView";
import { HelpView } from "@/views/HelpView";
import { PresetStrip } from "@/views/effects/PresetStrip";
import { usePresets } from "@/views/effects/usePresets";
import type { Status } from "@/proto/Status";

// #798: a failure stands beside the control that failed, and is not also said in the corner.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => undefined, replace: () => undefined }),
  usePathname: () => "/help/",
}));
vi.mock("@/lib/host", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/lib/host")>()),
  isDemo: vi.fn(() => true),
  openExternal: vi.fn(async () => undefined),
}));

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
});

afterEach(() => {
  cleanup();
  patchSnap({ status: null, fans: null, devices: null });
  vi.mocked(isDemo).mockReturnValue(true);
  vi.restoreAllMocks();
  act(() => dismissNotifications());
});

const faulted = (kind: string) =>
  ({
    openrgb: "down",
    faults: [{ kind, key: "k", affected: "A note", fix: "Restart it.", dismissed: false }],
    devices_connected: 1,
    conflicts: [],
  }) as unknown as Status;

const dismissKey = () =>
  waitFor(() => {
    const key = document.querySelector<HTMLElement>(".fault-note button");
    expect(key?.textContent).toContain("Dismiss");
    return key!;
  });

const noToast = () => expect(document.querySelector(".notify-body")).toBeNull();

describe.each([
  ["Devices", "open_rgb_down", refreshDevices, DevicesView],
  ["Fans", "fan_chip", refreshFans, FansView],
])("a fault note on %s that cannot be dismissed", (_page, kind, read, View) => {
  it("says so under the note", async () => {
    await act(async () => {
      await read();
    });
    patchSnap({ status: faulted(kind) });
    vi.spyOn(api, "dismissFault").mockRejectedValueOnce(new Error("the daemon is busy"));
    render(<NotifyHost />);
    render(<View />);
    fireEvent.click(await screen.findByRole("button", { name: "Dismiss" }));
    const line = await screen.findByText("The note was not dismissed: the daemon is busy");
    expect(line.closest("[role='alert']")?.textContent).toContain("Press Dismiss again.");
    noToast();
  });
});

describe("Help and About", () => {
  it("says a refused link under the links, and a refused copy by the report", async () => {
    vi.mocked(isDemo).mockReturnValue(false);
    vi.spyOn(api, "about").mockResolvedValue({ version: "1" } as never);
    vi.spyOn(api, "aboutReport").mockResolvedValue({ markdown: "report" } as never);
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: { writeText: async () => Promise.reject(new Error("no")) },
    });
    vi.mocked(openExternal).mockRejectedValueOnce(new Error("no"));
    render(<NotifyHost />);
    render(<HelpView />);
    await screen.findByTestId("receipt-text");
    fireEvent.click(screen.getByRole("link", { name: /^Privacy:/ }));
    await screen.findByText("The link could not be opened in your browser. Press it again.");
    fireEvent.click(screen.getByRole("button", { name: "Copy" }));
    await screen.findByText(/The report could not be copied/);
    noToast();
  });
});

describe("a preset that cannot be saved", () => {
  it("says so under the Save key, keeps the name, and typing clears it", async () => {
    vi.spyOn(api, "createPreset").mockRejectedValueOnce(new Error("the disk is full"));
    const hook = renderHook(() =>
      usePresets({
        layers: [],
        schemas: {},
        base: { id: "stack:one" } as never,
        presets: { builtIn: [], user: [] },
        setPresets: () => undefined,
        setDraft: () => undefined,
        schemasRef: { current: {} },
      } as never),
    );
    const strip = () => {
      const p = hook.result.current;
      return (
        <PresetStrip
          builtIn={[]}
          user={[]}
          appliedPreset={null}
          presetProblem={p.presetProblem}
          presetName={p.presetName}
          saveFailure={p.saveFailure}
          onApply={() => undefined}
          onStartSave={() => undefined}
          onName={p.setPresetName}
          onSave={() => void p.savePreset()}
          onEscape={() => undefined}
        />
      );
    };
    act(() => hook.result.current.setPresetName("Mine"));
    render(<NotifyHost />);
    await act(async () => hook.result.current.savePreset());
    const view = render(strip());
    const line = screen.getByText("The preset was not saved: the disk is full");
    const save = screen.getByRole("button", { name: "Save" });
    expect(save.compareDocumentPosition(line) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    noToast();
    act(() => hook.result.current.setPresetName("Mine 2"));
    view.rerender(strip());
    await waitFor(() => expect(screen.queryByText(/The preset was not saved/)).toBeNull());
  });

  it("tells the person to choose a different name instead of pressing Save again on a 409 preset clash (#927)", async () => {
    render(
      <PresetStrip
        builtIn={[]}
        user={[]}
        appliedPreset={null}
        presetProblem={null}
        presetName="A"
        saveFailure={new ApiFailure(409, "conflict", "A is already a preset of this effect")}
        onApply={() => undefined}
        onStartSave={() => undefined}
        onName={() => undefined}
        onSave={() => undefined}
        onEscape={() => undefined}
      />,
    );
    const alert = screen.getByRole("alert");
    expect(alert.textContent).toContain("A is already a preset of this effect");
    expect(alert.textContent).not.toContain("Press Save again");
    expect(alert.textContent).toContain("Choose a different name");
  });
});

describe("a failure that arrives after its place is gone", () => {
  it("is a toast, and a later fault shows no old line", async () => {
    await act(async () => {
      await refreshDevices();
    });
    patchSnap({ status: faulted("open_rgb_down") });
    let reject!: (e: Error) => void;
    const dismiss = vi.spyOn(api, "dismissFault").mockImplementationOnce(() => new Promise((_r, no) => (reject = no)));
    render(<NotifyHost />);
    const page = render(<DevicesView />);
    fireEvent.click(await dismissKey());
    page.unmount();
    await act(async () => reject(new Error("the daemon is busy")));
    await waitFor(() =>
      expect(document.querySelector(".notify-body")?.textContent).toContain("The note was not dismissed"),
    );

    dismiss.mockRejectedValueOnce(new Error("still busy"));
    render(<DevicesView />);
    fireEvent.click(await dismissKey());
    await screen.findByText("The note was not dismissed: still busy");
    act(() => patchSnap({ status: { ...faulted("open_rgb_down"), faults: [] } as Status }));
    act(() => patchSnap({ status: faulted("open_rgb_down") }));
    expect(screen.queryByText(/still busy/)).toBeNull();
  });
});
