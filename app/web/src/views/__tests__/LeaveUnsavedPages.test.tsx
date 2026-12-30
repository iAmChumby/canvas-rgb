import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { cleanupHistory } from "@/test/historyGuard";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "@/lib/errors";
import { dismissNotifications, NotifyHost } from "@/components/Notify";
import { continueNavigation, requestNavigation } from "@/lib/navigationGuard";
import type { DisplayStatus } from "@/proto/DisplayStatus";
import type { PeripheralDetail } from "@/proto/PeripheralDetail";
import { DisplaysView } from "@/views/DisplaysView";
import { PeripheralsView } from "@/views/PeripheralsView";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";

// Flow F8 of #473: Displays and Peripherals hold edits until Save, and leaving them dropped the
// edits without asking. `requestNavigation` is what a rail link and the palette call.

// The mock store can publish, as the real one does when a read lands: `onRefresh` is that read.
const world = vi.hoisted(() => ({
  state: {} as Record<string, unknown>,
  listeners: new Set<() => void>(),
  onRefresh: null as null | (() => void),
}));
const { api } = vi.hoisted(() => ({
  api: {
    putDisplay: vi.fn(),
    deleteDisplay: vi.fn(),
    peripherals: vi.fn(),
    peripheral: vi.fn(),
    patchPeripheral: vi.fn(),
    peripheralRead: vi.fn(),
  },
}));

vi.mock("@/lib/store", async () => {
  const { useEffect, useState } = await import("react");
  return {
  useSnap: (sel: (s: Record<string, unknown>) => unknown) => {
    const [, set] = useState(0);
    useEffect(() => {
      const again = () => set((n) => n + 1);
      world.listeners.add(again);
      return () => void world.listeners.delete(again);
    }, []);
    return sel(world.state);
  },
  refreshDisplays: vi.fn(async () => {
    world.onRefresh?.();
    for (const again of world.listeners) again();
    await new Promise((r) => setTimeout(r, 0));
  }),
  retryDisplays: vi.fn(),
  SLOW_POLL_MS: 30_000,
  };
});
vi.mock("@/lib/endpoints", () => ({ api }));
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => {}, replace: () => {} }),
  usePathname: () => "/displays/",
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
  Element.prototype.scrollTo = (() => {}) as typeof Element.prototype.scrollTo;
  Element.prototype.scrollIntoView = (() => {}) as typeof Element.prototype.scrollIntoView;
});

afterEach(async () => {
  cleanupHistory();
  act(() => dismissNotifications());
  // A guard entry taken back on the way out moves the history a tick later.
  await new Promise((r) => setTimeout(r, 20));
});

const row: DisplayStatus = {
  info: {
    id: "disp:one",
    name: "Pump head",
    digits: 4,
    max_decimals: 1,
    modes: ["temperature"],
    connected: true,
    blocked_by: null,
  },
  config: { device: "disp:one", source: { kind: "cpu_temp" }, unit: "celsius", decimals: 0, blink_above: null },
  shown: { value: 50, decimals: 0, unit: "celsius", mode: "temperature", blink: false },
};

const mouse = {
  id: "x6:one",
  name: "Test Mouse",
  vendor: "Attack Shark",
  kind: "mouse" as const,
  adapter: "attack-shark-x6",
  serial: "",
  location: "",
  connected: true,
  settings_rev: 0,
};

const held: PeripheralDetail = {
  info: mouse,
  schema: {
    device: mouse.id,
    kind: "mouse",
    sections: [
      {
        id: "s",
        title: "Sensor",
        properties: [
          { key: "rate", label: "Polling rate", kind: { type: "choice", options: ["500", "1000"], default: "500" } },
        ],
      },
    ],
    read_only: [],
    unreported: [],
  } as unknown as PeripheralDetail["schema"],
  values: { rate: { type: "choice", value: "500" } },
  access: { reads: true, writes: true },
  problem: null,
};

beforeEach(() => {
  world.onRefresh = null;
  for (const fn of Object.values(api)) fn.mockReset();
  world.state = {
    displays: [row],
    displaysError: null,
    displaysUnsupported: false,
    fans: null,
    fansError: null,
    pending: [],
  };
  api.peripherals.mockResolvedValue({ peripherals: [mouse] });
  api.peripheral.mockResolvedValue(held);
  api.peripheralRead.mockResolvedValue({ stage: "idle", done: 0, total: 0 });
});

const pages = [
  {
    name: "Displays",
    view: <DisplaysView />,
    saved: "°C",
    edited: "°F",
    control: (label: string) => screen.findByRole("radio", { name: label }),
    write: () => api.putDisplay,
  },
  {
    name: "Peripherals",
    view: <PeripheralsView />,
    saved: "500",
    edited: "1000",
    control: (label: string) => screen.findByRole("radio", { name: label }),
    write: () => api.patchPeripheral,
  },
];

/** The page with the strip its own keys (Apply) are drawn into. */
const framed = (view: React.ReactNode) =>
  render(
    <StripSlotsProvider>
      <StripSlot kind="actions" />
      {view}
    </StripSlotsProvider>,
  );
const STAYED = "Saved. You made more changes since, so this page is still open.";
const prompt = () => screen.queryByRole("alertdialog", { name: "Unsaved changes" });
const key = (name: string) => within(prompt()!).getByRole("button", { name: new RegExp(`^${name}`) });
const warns = () => {
  const event = new Event("beforeunload", { cancelable: true });
  window.dispatchEvent(event);
  return event.defaultPrevented;
};

describe.each(pages)("$name with an edit that is not saved", ({ view, saved, edited, control, write }) => {
  const checked = async (label: string) => (await control(label)).getAttribute("aria-checked");
  const open = async (label: string) => {
    const target = await control(label);
    await act(async () => {
      fireEvent.click(target);
    });
  };
  const leave = () => {
    const go = vi.fn();
    act(() => {
      requestNavigation(go);
    });
    return go;
  };

  it("asks, and Stay keeps the edit", async () => {
    render(view);
    await open(edited);
    expect(warns()).toBe(true);
    const go = leave();
    expect(prompt()).toBeTruthy();
    await waitFor(() => expect(document.activeElement).toBe(key("Keep editing")));
    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(prompt()).toBeNull();
    expect(go).not.toHaveBeenCalled();
    expect(await checked(edited)).toBe("true");
  });

  it("saves, then leaves", async () => {
    write().mockResolvedValue({});
    render(view);
    await open(edited);
    const go = leave();
    fireEvent.click(key("Save"));
    await waitFor(() => expect(go).toHaveBeenCalledTimes(1));
    expect(write()).toHaveBeenCalledTimes(1);
    expect(JSON.stringify(write().mock.calls[0])).toContain(edited === "°F" ? "fahrenheit" : edited);
  });

  it("stays with the edit and the error when the save fails", async () => {
    write().mockRejectedValue(new ApiFailure(422, "invalid", "the device did not take it"));
    render(view);
    await open(edited);
    const go = leave();
    fireEvent.click(key("Save"));
    await screen.findAllByText(/the device did not take it/i);
    expect(go).not.toHaveBeenCalled();
    expect(await checked(edited)).toBe("true");
    // The guard is still up for the next try.
    leave();
    expect(prompt()).toBeTruthy();
  });

  it("drops the edit only on Discard", async () => {
    render(view);
    await open(edited);
    const go = leave();
    fireEvent.click(key("Discard"));
    await waitFor(() => expect(go).toHaveBeenCalledTimes(1));
    expect(await checked(saved)).toBe("true");
    expect(write()).not.toHaveBeenCalled();
  });

  it("asks on the browser's Back", async () => {
    render(view);
    await open(edited);
    act(() => window.history.back());
    await waitFor(() => expect(prompt()).toBeTruthy());
    fireEvent.click(key("Keep editing"));
    expect(await checked(edited)).toBe("true");
  });

  it("does not ask when the edit was set back to what is saved", async () => {
    render(view);
    await open(edited);
    await open(saved);
    expect(warns()).toBe(false);
    expect(leave()).toHaveBeenCalledTimes(1);
    expect(prompt()).toBeNull();
  });
});

/** A write that answers when the test says. */
function slow(fn: ReturnType<typeof vi.fn>) {
  let ok!: (v: unknown) => void;
  let refuse!: (e: unknown) => void;
  fn.mockImplementation(
    () =>
      new Promise((resolve, reject) => {
        ok = resolve;
        refuse = reject;
      }),
  );
  return {
    land: () => act(async () => ok({})),
    fail: () => act(async () => refuse(new ApiFailure(422, "invalid", "the device did not take it"))),
  };
}

const click = async (target: HTMLElement | Promise<HTMLElement>) => {
  const found = await target;
  await act(async () => {
    fireEvent.click(found);
  });
};
const radio = (name: string) => screen.findByRole("radio", { name });
const checked = async (name: string) => (await radio(name)).getAttribute("aria-checked");
const ask = () => {
  const go = vi.fn();
  act(() => {
    requestNavigation(go);
  });
  return go;
};
/** The history moves a tick later than the call. */
const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 30)));

describe.each(pages)("$name: the Save of the leave prompt is slow", ({ view, saved, edited, write }) => {
  const start = async () => {
    const answer = slow(write());
    const page = render(view);
    await click(radio(edited));
    const go = ask();
    await click(key("Save"));
    return { answer, page, go };
  };

  it("keeps the prompt up and busy until the write answers", async () => {
    const { answer, go } = await start();
    expect(prompt()).toBeTruthy();
    expect((key("Discard") as HTMLButtonElement).disabled).toBe(true);
    expect(go).not.toHaveBeenCalled();
    await answer.land();
    await waitFor(() => expect(go).toHaveBeenCalledTimes(1));
    expect(prompt()).toBeNull();
  });

  it("does not leave over an edit made while the write was out", async () => {
    const { answer, go } = await start();
    await click(radio(saved));
    await answer.land();
    await settle();
    expect(go).not.toHaveBeenCalled();
    expect(await checked(saved)).toBe("true");
  });

  it("says why it stayed", async () => {
    const answer = slow(write());
    render(
      <>
        <NotifyHost />
        {view}
      </>,
    );
    await click(radio(edited));
    ask();
    await click(key("Save"));
    await click(radio(saved));
    await answer.land();
    expect(await screen.findByText(STAYED)).toBeTruthy();
  });

  it("asks once and follows the page change asked for last", async () => {
    const { answer, go } = await start();
    const later = ask();
    expect(screen.getAllByRole("alertdialog")).toHaveLength(1);
    await answer.land();
    await waitFor(() => expect(later).toHaveBeenCalledTimes(1));
    await settle();
    expect(go).not.toHaveBeenCalled();
    expect(prompt()).toBeNull();
  });

  it("does not go back after a page was chosen over the Back", async () => {
    const answer = slow(write());
    render(view);
    await click(radio(edited));
    act(() => window.history.back());
    await waitFor(() => expect(prompt()).toBeTruthy());
    await click(key("Save"));
    const later = ask();
    const back = vi.spyOn(window.history, "back");
    await answer.land();
    await waitFor(() => expect(later).toHaveBeenCalledTimes(1));
    await settle();
    // One move: the guard's own entry is taken back, and nothing moves the person further.
    expect(back).toHaveBeenCalledTimes(1);
    back.mockRestore();
  });

  it("drops the held page change when the page goes away", async () => {
    const { answer, page, go } = await start();
    page.unmount();
    await answer.land();
    await settle();
    continueNavigation();
    expect(go).not.toHaveBeenCalled();
  });

  it("stays when Keep editing is pressed while the write is out", async () => {
    const { answer, go } = await start();
    await click(key("Keep editing"));
    await answer.land();
    await settle();
    expect(go).not.toHaveBeenCalled();
    expect(prompt()).toBeNull();
  });

  it("does not send the edit a second time when the page's own key is still writing", async () => {
    const answer = slow(write());
    framed(view);
    await click(radio(edited));
    await click(screen.findByRole("button", { name: view.type === DisplaysView ? "Save" : "Apply" }));
    const go = ask();
    await click(key("Save"));
    expect(write()).toHaveBeenCalledTimes(1);
    await answer.land();
    await waitFor(() => expect(go).toHaveBeenCalledTimes(1));
    expect(write()).toHaveBeenCalledTimes(1);
  });
});

describe("Peripherals: the refused device is not the one on screen", () => {
  const pad = { ...mouse, id: "pad:one", name: "Test Pad" };

  beforeEach(() => {
    api.peripherals.mockResolvedValue({ peripherals: [mouse, pad] });
    api.peripheral.mockImplementation(async (id: string) => (id === pad.id ? { ...held, info: pad } : held));
  });

  const pick = async (name: string) => {
    await click(screen.findByRole("button", { name: new RegExp(name) }));
    await screen.findByRole("heading", { level: 2, name });
  };

  const stillThere = async () => {
    await screen.findByRole("heading", { level: 2, name: mouse.name });
    await settle();
    expect(await checked("1000")).toBe("true");
    expect(screen.getAllByText(/the device did not take it/i).length).toBeGreaterThan(0);
    ask();
    expect(prompt()).toBeTruthy();
  };

  it("keeps the edit and its error on the way back to it, and asks again", async () => {
    api.patchPeripheral.mockRejectedValue(new ApiFailure(422, "invalid", "the device did not take it"));
    render(<PeripheralsView />);
    await click(radio("1000"));
    await pick(pad.name);
    ask();
    await click(key("Save"));
    await stillThere();
  });

  it("keeps it too when the refused write was the page's own Apply", async () => {
    const answer = slow(api.patchPeripheral);
    framed(<PeripheralsView />);
    await click(radio("1000"));
    await click(screen.findByRole("button", { name: "Apply" }));
    await pick(pad.name);
    ask();
    await click(key("Save"));
    await answer.fail();
    await stillThere();
  });
});

describe("Displays: a second edit while the card's Save is out", () => {
  it("drops the note about nothing to forget once the card is saved", async () => {
    world.state.displays = [{ ...row, shown: null }];
    api.deleteDisplay.mockRejectedValue(new ApiFailure(404, "not_found", "nothing saved"));
    api.putDisplay.mockResolvedValue({});
    const page = render(<DisplaysView />);
    await click(screen.findByRole("button", { name: "Stop driving" }));
    await click(screen.findByRole("button", { name: /Stop and forget/ }));
    expect(await screen.findByText(/nothing to forget/)).toBeTruthy();
    await click(radio("°F"));
    world.state.displays = [{ ...row, config: { ...row.config, unit: "fahrenheit" } }];
    await click(screen.findByRole("button", { name: "Save" }));
    page.rerender(<DisplaysView />);
    expect(screen.queryByText(/nothing to forget/)).toBeNull();
  });

  it("stays on screen, marked unsaved, when the saved config arrives", async () => {
    const answer = slow(api.putDisplay);
    const page = render(<DisplaysView />);
    await click(radio("°F"));
    await click(screen.findByRole("button", { name: "Save" }));
    await click(radio("1"));
    // The daemon now holds what was sent; the list read after the write brings it.
    world.state.displays = [{ ...row, config: { ...row.config, unit: "fahrenheit" } }];
    await answer.land();
    page.rerender(<DisplaysView />);
    expect(await checked("1")).toBe("true");
    expect(await checked("°F")).toBe("true");
    expect(warns()).toBe(true);
  });

  it("follows the daemon's config when nothing was edited since", async () => {
    const page = render(<DisplaysView />);
    await radio("°C");
    world.state.displays = [{ ...row, config: { ...row.config, unit: "fahrenheit" } }];
    page.rerender(<DisplaysView />);
    expect(await checked("°F")).toBe("true");
    expect(warns()).toBe(false);
  });
});

// A number is committed on Enter or blur; Back and closing the window do neither.
describe("a typed number that is not committed yet", () => {
  const fixed = { ...row, config: { ...row.config, source: { kind: "fixed" as const, value: 5 } } };
  const sized = {
    ...held,
    schema: {
      ...held.schema,
      sections: [
        {
          id: "s",
          title: "Sensor",
          properties: [{ key: "dpi", label: "Sensitivity", kind: { type: "number", min: 100, max: 3200, step: 100, default: 800 } }],
        },
      ],
    } as unknown as PeripheralDetail["schema"],
    values: { dpi: { type: "number" as const, value: 800 } },
  };

  const cases = [
    {
      name: "Displays",
      view: <DisplaysView />,
      field: async () => (await screen.findByRole("textbox", { name: "The fixed number" })) as HTMLInputElement,
      write: () => api.putDisplay,
    },
    {
      name: "Peripherals",
      view: <PeripheralsView />,
      field: async () => {
        const readout = screen.queryByRole("button", { name: /^Edit Sensitivity/ });
        if (readout) fireEvent.click(readout);
        return (await screen.findByRole("textbox", { name: /^Sensitivity/ })) as HTMLInputElement;
      },
      write: () => api.patchPeripheral,
    },
  ];

  beforeEach(() => {
    world.state.displays = [fixed];
    api.peripheral.mockResolvedValue(sized);
  });

  const type = async (field: () => Promise<HTMLInputElement>) => {
    await screen.findByText(/Polling|Source|Sensor/);
    const input = await field();
    await act(async () => {
      input.focus();
      fireEvent.change(input, { target: { value: "900" } });
    });
  };

  it.each(cases)("$name: closing the window warns", async ({ view, field }) => {
    render(view);
    await type(field);
    expect(warns()).toBe(true);
  });

  it.each(cases)("$name: Back asks, and Save writes the number", async ({ view, field, write }) => {
    write().mockResolvedValue({});
    render(view);
    await type(field);
    act(() => window.history.back());
    await waitFor(() => expect(prompt()).toBeTruthy());
    await settle();
    await click(key("Save"));
    await waitFor(() => expect(write()).toHaveBeenCalledTimes(1));
    expect(JSON.stringify(write().mock.calls[0])).toContain("900");
  });
});

// The read after a write hands the page new objects: "did the person change something since" must
// not be answered by comparing objects (#473).
describe.each(pages)("$name: the Save of the leave prompt, with a fresh reply", ({ name, view, saved, edited, write }) => {
  const start = async (stored: (sent: Record<string, unknown>) => Record<string, unknown>) => {
    let answer!: () => void;
    write().mockImplementation(
      (_id: string, sent: Record<string, unknown>) =>
        new Promise((resolve) => {
          answer = () => {
            const kept = stored(structuredClone(sent));
            world.onRefresh = () => {
              if (name === "Displays") world.state = { ...world.state, displays: [{ ...row, config: kept }] };
            };
            api.peripheral.mockImplementation(async () => structuredClone(held));
            resolve({});
          };
        }),
    );
    render(
      <>
        <NotifyHost />
        {view}
      </>,
    );
    await click(radio(edited));
    const go = ask();
    await click(key("Save"));
    return { go, land: () => act(async () => answer()) };
  };

  it("leaves when nothing was edited since", async () => {
    const { go, land } = await start((sent) => sent);
    await land();
    await waitFor(() => expect(go).toHaveBeenCalledTimes(1));
    expect(screen.queryByText(STAYED)).toBeNull();
  });

  it("stays, and says so, when something was", async () => {
    const { go, land } = await start((sent) => sent);
    await click(radio(saved));
    await land();
    expect(await screen.findByText(STAYED)).toBeTruthy();
    expect(go).not.toHaveBeenCalled();
    expect(await checked(saved)).toBe("true");
  });

  it("leaves when the daemon stored a value of its own", async () => {
    const { go, land } = await start((sent) => ({ ...sent, blink_above: 61 }));
    await land();
    await waitFor(() => expect(go).toHaveBeenCalledTimes(1));
    expect(screen.queryByText(STAYED)).toBeNull();
  });
});
