import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { PeripheralsView } from "@/views/PeripheralsView";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";
import { PERIPHERALS } from "@/lib/peripheralFixtures";
import type { PeripheralDetail } from "@/proto/PeripheralDetail";
import type { PeripheralRow } from "@/lib/peripherals";

// The peripheral keys are one Tab stop each (#723): the device keys at the page head
// and the keys on the pad plan. The arrows move the focus between keys and write
// nothing: no device is picked and no button is mapped until Enter, Space or a click.

const { api } = vi.hoisted(() => ({
  api: {
    peripherals: vi.fn(),
    peripheral: vi.fn(),
    patchPeripheral: vi.fn(),
    putPeripheralAccess: vi.fn(),
    peripheralRead: vi.fn(),
  },
}));

vi.mock("@/lib/endpoints", () => ({ api }));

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
  Object.defineProperty(navigator, "getGamepads", { configurable: true, value: () => [] });
});

afterEach(cleanup);

beforeEach(() => {
  for (const fn of Object.values(api)) fn.mockReset();
  api.peripheralRead.mockResolvedValue({ stage: "idle", done: 0, total: 0 });
});

function mouseInfo(id: string, name: string): PeripheralRow {
  return {
    id,
    name,
    vendor: "Beken",
    kind: "mouse",
    adapter: "attack-shark-x6",
    serial: "",
    location: `hid:${id}`,
    connected: true,
  } as unknown as PeripheralRow;
}

function mouseDetail(id: string, name: string): PeripheralDetail {
  return {
    info: mouseInfo(id, name),
    schema: {
      device: id,
      kind: "mouse",
      sections: [{ id: "light", title: "Lighting", properties: [] }],
      read_only: [],
      unreported: [],
    } as unknown as PeripheralDetail["schema"],
    values: {},
    access: { reads: true, writes: false },
    problem: null,
    read_at_ms: Date.now() as unknown as bigint,
  } as unknown as PeripheralDetail;
}

/** Puts the device keys in one column, as the wide page draws them. */
function oneColumn(keys: HTMLElement[]) {
  keys.forEach((el, i) => {
    const top = i * 52;
    el.getBoundingClientRect = () =>
      ({
        left: 0,
        right: 180,
        top,
        bottom: top + 44,
        width: 180,
        height: 44,
        x: 0,
        y: top,
        toJSON: () => ({}),
      }) as DOMRect;
  });
}

async function openDevices() {
  const rows = [mouseInfo("m1", "Mouse One"), mouseInfo("m2", "Mouse Two"), mouseInfo("m3", "Mouse Three")];
  api.peripherals.mockResolvedValue({ peripherals: rows });
  api.peripheral.mockImplementation((id: string) =>
    Promise.resolve(mouseDetail(id, rows.find((r) => r.id === id)?.name ?? "Mouse")),
  );
  const view = render(
    <StripSlotsProvider>
      <header>
        <StripSlot kind="title" />
        <StripSlot kind="actions" />
      </header>
      <PeripheralsView />
    </StripSlotsProvider>,
  );
  await screen.findByRole("button", { name: /Mouse One/ });
  const keys = [...view.container.querySelectorAll<HTMLButtonElement>(".rd-peri-keys .peripheral-row")];
  oneColumn(keys);
  return { ...view, keys };
}

describe("the device keys are one Tab stop (#723)", () => {
  it("gives the stop to the picked device's key alone", async () => {
    const { keys } = await openDevices();
    expect(keys).toHaveLength(3);
    expect(keys.filter((k) => k.tabIndex === 0)).toHaveLength(1);
    expect(keys.filter((k) => k.tabIndex === -1)).toHaveLength(2);
    expect(keys.find((k) => k.tabIndex === 0)?.getAttribute("aria-current")).toBe("true");
  });

  it("moves between the device keys with the arrows, and picks nothing", async () => {
    const { keys } = await openDevices();
    const stop = keys.findIndex((k) => k.tabIndex === 0);
    act(() => keys[stop]!.focus());
    fireEvent.keyDown(keys[stop]!, { key: "ArrowDown" });
    expect(document.activeElement).toBe(keys[stop + 1]);
    expect(keys[stop + 1]!.tabIndex).toBe(0);
    // The picked device did not change: the arrows only looked.
    expect(keys.find((k) => k.getAttribute("aria-current") === "true")).toBe(keys[stop]);
    fireEvent.keyDown(keys[stop + 1]!, { key: "ArrowUp" });
    expect(document.activeElement).toBe(keys[stop]);
  });
});

/** Opens the page on one controller detail and waits for its plan. */
async function openPad(detail: PeripheralDetail) {
  api.peripherals.mockResolvedValue({ peripherals: [detail.info] });
  api.peripheral.mockResolvedValue(detail);
  const view = render(
    <StripSlotsProvider>
      <header>
        <StripSlot kind="title" />
        <StripSlot kind="actions" />
      </header>
      <PeripheralsView />
    </StripSlotsProvider>,
  );
  await screen.findByRole("button", { name: "Map A" });
  return view;
}

const padDetail = (fixture: (typeof PERIPHERALS)[number]): PeripheralDetail =>
  ({
    info: fixture.info,
    schema: fixture.schema,
    values: fixture.values,
    access: { reads: true, writes: true },
    problem: null,
  }) as PeripheralDetail;

/** Every controller fixture the demo holds: each one gets its own plan. */
const CONTROLLERS = PERIPHERALS.filter((p) => p.info.kind === "game_controller");

describe("the pad plan's keys are one Tab stop (#723)", () => {
  it("holds exactly one stop on each controller fixture's plan", async () => {
    // A fixture list with no controller would pass a loop over nothing.
    expect(CONTROLLERS.length).toBeGreaterThan(0);
    for (const fixture of CONTROLLERS) {
      const view = await openPad(padDetail(fixture));
      const targets = [...view.container.querySelectorAll<HTMLElement>("[data-pad-key]")];
      expect(targets.length).toBeGreaterThan(2);
      expect(targets.filter((t) => t.tabIndex === 0)).toHaveLength(1);
      cleanup();
    }
  });

  it("holds exactly one stop when a button row has no drawn key on the plan", async () => {
    const fixture = CONTROLLERS[0]!;
    const base = padDetail(fixture);
    const buttons = base.schema.sections.find((s) => s.id === "buttons")!;
    const spotless = {
      ...buttons,
      properties: [
        ...buttons.properties,
        { ...buttons.properties[0]!, key: "button-no-drawn-spot", label: "No drawn spot" },
      ],
    };
    const detail = {
      ...base,
      schema: {
        ...base.schema,
        sections: base.schema.sections.map((s) => (s.id === "buttons" ? spotless : s)),
      },
    } as PeripheralDetail;
    const view = await openPad(detail);
    // The spotless row is in the count the panel names but renders no target: the plan
    // must still hold exactly one stop, on a key that is drawn.
    expect(view.container.querySelector('[data-pad-key="button-no-drawn-spot"]')).toBeNull();
    const targets = [...view.container.querySelectorAll<HTMLElement>("[data-pad-key]")];
    expect(targets.filter((t) => t.tabIndex === 0)).toHaveLength(1);
  });

  it("gives the stop to one key alone, and the arrows move between keys without mapping", async () => {
    const fixture = CONTROLLERS[0]!;
    const view = await openPad(padDetail(fixture));
    const targets = [...view.container.querySelectorAll<HTMLElement>("[data-pad-key]")];
    expect(targets.length).toBeGreaterThan(2);
    const tabOf = (el: HTMLElement) => (el as HTMLElement).tabIndex;
    expect(targets.filter((t) => tabOf(t) === 0)).toHaveLength(1);
    expect(targets.filter((t) => tabOf(t) === -1)).toHaveLength(targets.length - 1);

    const stop = targets.find((t) => tabOf(t) === 0)!;
    const at = targets.indexOf(stop);
    act(() => stop.focus());
    fireEvent.keyDown(stop, { key: "ArrowRight" });
    await waitFor(() => expect(document.activeElement).toBe(targets[at + 1]));
    expect(tabOf(targets[at + 1]!)).toBe(0);
    // Nothing was mapped: no key on the plan or in the map rows is picked by the crossing alone.
    expect(view.container.querySelector('.pad-plan-wrap [data-on="true"], .pad-map-row[data-on="true"]')).toBeNull();
  });
});
