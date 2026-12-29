import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// The list of devices a group can take: every light with the group it is in, a flash on the
// hardware while the pointer is on it, and the move when one is chosen.

const { api, refreshLights, refreshScenes, notify, snap } = vi.hoisted(() => ({
  snap: { lights: [] as unknown[] | null, lightsError: null as string | null },
  api: { lights: { flash: vi.fn(), list: vi.fn(), patch: vi.fn(), remove: vi.fn() } },
  refreshLights: vi.fn(),
  refreshScenes: vi.fn(),
  notify: vi.fn(),
}));

vi.mock("@/lib/endpoints", () => ({ api }));
vi.mock("@/lib/store", () => ({ refreshLights, refreshScenes, useSnap: <T,>(pick: (s: typeof snap) => T) => pick(snap) }));
vi.mock("@/components/Notify", () => ({ notify }));

import { DEMO_LIGHTS } from "@/lib/fixtures";
import { driven } from "@/lib/drive";
import { AddDevices } from "@/views/scenes/AddDevices";
import type { Scene } from "@/proto/Scene";
import type { LightView } from "@/proto/LightView";
import type { UseScene } from "@/views/scenes/useScene";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const clone = <T,>(value: T): T => structuredClone(value);

const FIRST = DEMO_LIGHTS[0];
const SECOND = DEMO_LIGHTS[1];
const THIRD = DEMO_LIGHTS[2];
const FOURTH = DEMO_LIGHTS[3];

/**
 * The scene: one group with two devices, one with one, and one with one. A device that leaves a
 * group with two leaves the group alive; a device that leaves a group with one takes the group
 * with it.
 */
function scene(): Scene {
  return {
    id: "gaming",
    name: "Gaming",
    rev: 7,
    groups: [
      {
        id: "g-one",
        name: "Two devices",
        members: [FIRST?.light.id ?? "", THIRD?.light.id ?? ""],
        plays: { type: "off" },
        mode: "flow_across",
        brightness: 100,
      },
      {
        id: "g-two",
        name: "One device",
        members: [SECOND?.light.id ?? ""],
        plays: { type: "off" },
        mode: "flow_across",
        brightness: 100,
      },
      {
        id: "g-three",
        name: "Another one",
        members: [FOURTH?.light.id ?? ""],
        plays: { type: "off" },
        mode: "flow_across",
        brightness: 100,
      },
    ],
  };
}

function fake(): UseScene & { calls: Record<string, unknown[][]> } {
  const calls: Record<string, unknown[][]> = {};
  const spy =
    (name: string) =>
    (...args: unknown[]) => {
      (calls[name] ??= []).push(args);
    };
  const active = scene();
  const base: UseScene = {
    scene: active,
    scenes: [clone(active)],
    unassigned: [],
    states: active.groups.map((g) => ({ id: g.id, failed: null, fits: [] })),
    edit: (change: (draft: Scene) => void, label: string) => {
      const draft = clone(active);
      change(draft);
      (calls.edit ??= []).push([draft, label]);
    },
    setProps: spy("setProps"),
    setBrightness: spy("setBrightness"),
    setActive: spy("setActive"),
    create: spy("create") as unknown as UseScene["create"],
    remove: (...args: unknown[]) => {
      (calls.remove ??= []).push(args);
      return Promise.resolve(true);
    },
    renameScene: spy("renameScene"),
    dryRunMove: spy("dryRunMove") as unknown as UseScene["dryRunMove"],
    moveGroup: spy("moveGroup") as unknown as UseScene["moveGroup"],
    reorderScenes: spy("reorderScenes"),
    reorderGroups: spy("reorderGroups"),
    undo: spy("undo"),
    redo: spy("redo"),
    canUndo: false,
    canRedo: false,
    undoLabel: null,
    ownsHistory: true,
    undoStep: () => null,
    error: null,
  };
  return Object.assign({ ...base }, { calls });
}

beforeEach(() => {
  Object.assign(snap, { lights: [], lightsError: null });
  api.lights.flash.mockReset();
  api.lights.flash.mockResolvedValue({ ok: true });
  api.lights.remove.mockReset();
  refreshLights.mockReset();
  refreshLights.mockResolvedValue(undefined);
  refreshScenes.mockReset();
  refreshScenes.mockResolvedValue(undefined);
  notify.mockReset();
});

afterEach(() => {
  cleanup();
});

describe("the devices you can add", () => {
  const row = (id: string): HTMLElement => {
    const el = document.querySelector<HTMLElement>(`[data-light="${id}"]`);
    if (!el) throw new Error(`no row for ${id}`);
    return el;
  };

  it("adding a light that is in another group removes it there, once the picks are confirmed (#751)", () => {
    const use = fake();
    render(
      <AddDevices
        groupId="g-two"
        lights={clone(DEMO_LIGHTS)}
        use={use}
        onClose={() => {}}
      />,
    );
    const pick = row(FIRST?.light.id ?? "");
    expect(within(pick).getByText("In Two devices")).toBeTruthy();
    // A pick only chooses: nothing is written until the confirm key is pressed (#751 F2).
    fireEvent.click(pick);
    expect(use.calls.edit).toBeUndefined();
    expect(screen.getByText("1 selected")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Add 1 device" }));
    const edits = use.calls.edit ?? [];
    expect(edits).toHaveLength(1);
    const [draft] = edits[0] as [Scene];
    const one = draft.groups.find((g) => g.id === "g-one");
    const two = draft.groups.find((g) => g.id === "g-two");
    expect(two?.members).toContain(FIRST?.light.id);
    expect(one?.members).not.toContain(FIRST?.light.id);
    // The group it came from still has a device: it stays.
    expect(one?.members).toContain(THIRD?.light.id);
  });

  it("hovering a device flashes it and leaving stops", () => {
    const use = fake();
    render(
      <AddDevices
        groupId="g-one"
        lights={clone(DEMO_LIGHTS)}
        use={use}
        onClose={() => {}}
      />,
    );
    const id = FIRST?.light.id ?? "";
    const pick = row(id);
    fireEvent.pointerEnter(pick);
    expect(api.lights.flash).toHaveBeenCalledWith({ lights: [id], stop: false });
    fireEvent.pointerLeave(pick);
    expect(api.lights.flash).toHaveBeenCalledWith({ lights: [id], stop: true });
  });

  it("a refused flash says so once per light until a flash works again, and never as a success toast", async () => {
    const use = fake();
    const reported = vi.fn();
    render(
      <AddDevices
        groupId="g-one"
        lights={clone(DEMO_LIGHTS)}
        use={use}
        onClose={() => {}}
        onFlashFailure={reported}
      />,
    );
    const id = FIRST?.light.id ?? "";
    const pick = row(id);
    const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

    api.lights.flash.mockRejectedValue(new Error("the daemon refused the flash"));
    fireEvent.pointerEnter(pick);
    await waitFor(() => expect(reported).toHaveBeenCalledTimes(1));
    expect(reported.mock.calls[0]?.[0]).toBeTruthy();
    expect(notify).not.toHaveBeenCalled();
    // Hovering away and back flashes again, and fails again: still said only once.
    fireEvent.pointerLeave(pick);
    fireEvent.pointerEnter(pick);
    await tick();
    expect(reported).toHaveBeenCalledTimes(1);

    // A flash that works again earns the next failure a second telling.
    api.lights.flash.mockResolvedValue({ ok: true });
    fireEvent.pointerLeave(pick);
    fireEvent.pointerEnter(pick);
    await tick();
    fireEvent.pointerLeave(pick);
    api.lights.flash.mockRejectedValue(new Error("the daemon refused the flash"));
    fireEvent.pointerEnter(pick);
    await waitFor(() => expect(reported).toHaveBeenCalledTimes(2));
  });

  it("a failed flash stands in the list itself, never over the sheet's keys", async () => {
    const use = fake();
    render(
      <AddDevices
        groupId="g-one"
        lights={clone(DEMO_LIGHTS)}
        use={use}
        onClose={() => {}}
      />,
    );
    api.lights.flash.mockRejectedValue(new Error("the daemon refused the flash"));
    fireEvent.pointerEnter(row(SECOND?.light.id ?? ""));
    const line = await screen.findByText("That light could not be flashed: the daemon refused the flash");
    expect(line.closest("[role=alert]")).toBeTruthy();
    expect(notify).not.toHaveBeenCalled();
    // Clear the once-per-light mark for the tests that follow.
    api.lights.flash.mockResolvedValue({ ok: true });
    fireEvent.pointerLeave(row(SECOND?.light.id ?? ""));
    fireEvent.pointerEnter(row(SECOND?.light.id ?? ""));
    await waitFor(() =>
      expect(screen.queryByText("That light could not be flashed: the daemon refused the flash")).toBeNull(),
    );
  });

  it("every light that is flashing stops on its own, and all of them on close", () => {
    // The pointer is on one light and the focus is on another: both are flashing, and each one
    // stops when the pointer leaves it or it loses the focus. The list closing stops the rest.
    const use = fake();
    const view = render(
      <AddDevices
        groupId="g-one"
        lights={clone(DEMO_LIGHTS)}
        use={use}
        onClose={() => {}}
      />,
    );
    const a = FIRST?.light.id ?? "";
    const b = SECOND?.light.id ?? "";
    fireEvent.pointerEnter(row(b));
    fireEvent.focus(row(a));
    expect(api.lights.flash).toHaveBeenCalledWith({ lights: [b], stop: false });
    expect(api.lights.flash).toHaveBeenCalledWith({ lights: [a], stop: false });
    fireEvent.pointerLeave(row(b));
    expect(api.lights.flash).toHaveBeenCalledWith({ lights: [b], stop: true });
    // The light the focus is on is still flashing.
    expect(api.lights.flash).not.toHaveBeenCalledWith({ lights: [a], stop: true });
    view.unmount();
    expect(api.lights.flash).toHaveBeenCalledWith({ lights: [a], stop: true });
  });

  it("a not-connected light has a Remove action that confirms, deletes and reports emptied groups (#414)", async () => {
    // The light an older lights.json can leave behind: a named slice (id ends p1) on the OpenRGB
    // copy of the keyboard the daemon drives itself. No device answers for it, so it has 0 LEDs.
    const raw = "openrgb:HID: hid#VID_3151&PID_4015&MI_02#7&abc";
    const unused: LightView = {
      light: {
        id: `${raw}#z0p1`,
        device_id: raw,
        zone_index: 0,
        leds: { start: 0, count: 8 },
        name: "Old keyboard strip",
        arrangement: "strip",
        reversed: false,
      },
      led_count: 0,
      connected: false,
      label: "Old keyboard strip",
    };
    api.lights.remove.mockResolvedValue({
      ok: true,
      id: unused.light.id,
      emptied_groups: [
        { scene_id: "gaming", group_id: "g-old", name: "Old keyboard" },
      ],
    });
    const use = fake();
    render(
      <AddDevices
        groupId="g-one"
        lights={[...clone(DEMO_LIGHTS), unused]}
        use={use}
        onClose={() => {}}
      />,
    );
    // The owner's name and the honest "0 LEDs · not connected" line are still there.
    const pick = row(unused.light.id);
    expect(within(pick).getByText("Old keyboard strip")).toBeTruthy();
    expect(within(pick).getByText("0 LEDs · not connected")).toBeTruthy();

    // The row now carries a Remove action. A connected light has none.
    const removeAction = screen.getByLabelText(`Remove ${unused.label}`);
    expect(removeAction).toBeTruthy();
    const all = [...clone(DEMO_LIGHTS), unused];
    expect(screen.getAllByRole("button", { name: /^Remove / }).length).toBe(
      all.filter((l) => !l.connected && !driven(l.light.device_id)).length,
    );

    // Pressing it asks first: nothing is deleted until the inline confirm's Remove is pressed.
    fireEvent.click(removeAction);
    const confirm = await screen.findByTestId("remove-confirm");
    expect(confirm.textContent).toContain("leaves every group");
    expect(api.lights.remove).not.toHaveBeenCalled();
    fireEvent.click(within(confirm).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByTestId("remove-confirm")).toBeNull();
    expect(api.lights.remove).not.toHaveBeenCalled();

    // Confirming calls the endpoint, refreshes lights and scenes and says what happened, naming
    // the group that went. There is no Undo action: the editor offers no restore.
    fireEvent.click(removeAction);
    fireEvent.click(within(await screen.findByTestId("remove-confirm")).getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(api.lights.remove).toHaveBeenCalledWith(unused.light.id));
    expect(refreshLights).toHaveBeenCalled();
    expect(refreshScenes).toHaveBeenCalled();
    expect(notify).toHaveBeenCalledWith(expect.stringContaining("Old keyboard"));
    const note = (notify.mock.calls[0] as string[] | undefined)?.[0] ?? "";
    expect(note).toContain("Old keyboard strip was removed.");
    expect(note).toContain("left empty and removed too");
    expect(note).not.toMatch(/undo/i);
  });

  it("a light on a driven device that is only unplugged has no Remove action (#497)", () => {
    // ENE DRAM is a device the daemon drives. A stick taken out of the machine reads as "not
    // connected", but the daemon refuses to delete its light with 409, so the editor must not
    // offer a Remove that cannot work. The light view carries the device id, so no spine change
    // is needed to tell the two cases apart.
    const unplugged: LightView = {
      light: {
        id: "openrgb:I2C: PawnIO SMBus PIIX4 0, address 0x75#z0",
        device_id: "openrgb:I2C: PawnIO SMBus PIIX4 0, address 0x75",
        zone_index: 0,
        arrangement: "strip",
        reversed: false,
      },
      led_count: 0,
      connected: false,
      label: "ENE DRAM · DRAM",
    };
    const use = fake();
    render(
      <AddDevices
        groupId="g-one"
        lights={[...clone(DEMO_LIGHTS), unplugged]}
        use={use}
        onClose={() => {}}
      />,
    );
    // The row is still there and honest about being disconnected — just no Remove for it.
    expect(within(row(unplugged.light.id)).getByText(/not connected/)).toBeTruthy();
    expect(screen.queryByLabelText(`Remove ${unplugged.label}`)).toBeNull();
    const all = [...clone(DEMO_LIGHTS), unplugged];
    expect(screen.queryAllByRole("button", { name: /^Remove / }).length).toBe(
      all.filter((l) => !l.connected && !driven(l.light.device_id)).length,
    );
  });

  it("moving the only light out of a group takes that group with it", () => {
    // A group with one device and nowhere to put it: the group goes with the device, or the
    // daemon refuses the whole save.
    const use = fake();
    const emptied = vi.fn();
    render(
      <AddDevices
        groupId="g-two"
        lights={clone(DEMO_LIGHTS)}
        use={use}
        onClose={() => {}}
        onEmptied={emptied}
      />,
    );
    fireEvent.click(row(FOURTH?.light.id ?? ""));
    expect(use.calls.edit).toBeUndefined();
    fireEvent.click(screen.getByRole("button", { name: "Add 1 device" }));
    const edits = use.calls.edit ?? [];
    expect(edits).toHaveLength(1);
    const [draft] = edits[0] as [Scene];
    const two = draft.groups.find((g) => g.id === "g-two");
    const three = draft.groups.find((g) => g.id === "g-three");
    expect(two?.members).toContain(FOURTH?.light.id);
    // The group the light came from had only that light: it is gone.
    expect(three).toBeUndefined();
    // The page says which group went, so the Undo can bring it back.
    expect(emptied).toHaveBeenCalledWith(["Another one"]);
  });

  it("several picks go in together in one change, with a live count and nothing written before the confirm (#751)", () => {
    const use = fake();
    const emptied = vi.fn();
    render(
      <AddDevices
        groupId="g-two"
        lights={clone(DEMO_LIGHTS)}
        use={use}
        onClose={() => {}}
        onEmptied={emptied}
      />,
    );
    fireEvent.click(row(FIRST?.light.id ?? ""));
    fireEvent.click(row(FOURTH?.light.id ?? ""));
    // The count says what is picked, and the scene is untouched until the confirm.
    expect(screen.getByText("2 selected")).toBeTruthy();
    expect(use.calls.edit).toBeUndefined();
    fireEvent.click(screen.getByRole("button", { name: "Add 2 devices" }));
    const edits = use.calls.edit ?? [];
    expect(edits).toHaveLength(1);
    const [draft] = edits[0] as [Scene];
    const two = draft.groups.find((g) => g.id === "g-two");
    expect(two?.members).toContain(FIRST?.light.id);
    expect(two?.members).toContain(FOURTH?.light.id);
    expect(emptied).toHaveBeenCalledWith(["Another one"]);
  });

  it("a row reads as a choice at rest: it says Add or Move here, and Added once picked (#751)", () => {
    const use = fake();
    const freeLight: LightView = {
      light: {
        id: "openrgb:free-strip#z0",
        device_id: "openrgb:free-strip",
        zone_index: 0,
        arrangement: "strip",
        reversed: false,
      },
      led_count: 12,
      connected: true,
      label: "Free strip",
    };
    render(
      <AddDevices
        groupId="g-two"
        lights={[...clone(DEMO_LIGHTS), freeLight]}
        use={use}
        onClose={() => {}}
      />,
    );
    const grouped = row(FIRST?.light.id ?? "");
    expect(within(grouped).getByText("Move here")).toBeTruthy();
    expect(grouped.getAttribute("aria-pressed")).toBe("false");
    const free = row(freeLight.light.id);
    expect(within(free).getByText("Add")).toBeTruthy();
    fireEvent.click(grouped);
    expect(grouped.getAttribute("aria-pressed")).toBe("true");
    expect(within(grouped).getByText("Added")).toBeTruthy();
    // Pressing again unpicks it.
    fireEvent.click(grouped);
    expect(grouped.getAttribute("aria-pressed")).toBe("false");
    expect(within(grouped).getByText("Move here")).toBeTruthy();
  });

  it("a picked light that leaves the lights list is unpicked here too (#751 round 4)", () => {
    const use = fake();
    const view = render(
      <AddDevices
        groupId="g-two"
        lights={clone(DEMO_LIGHTS)}
        use={use}
        onClose={() => {}}
      />,
    );
    fireEvent.click(row(FIRST?.light.id ?? ""));
    expect(screen.getByText("1 selected")).toBeTruthy();
    view.rerender(
      <AddDevices
        groupId="g-two"
        lights={clone(DEMO_LIGHTS).filter((l) => l.light.id !== FIRST?.light.id)}
        use={use}
        onClose={() => {}}
      />,
    );
    expect(screen.getByText("No devices selected")).toBeTruthy();
    expect(screen.queryByText("1 selected")).toBeNull();
    expect((screen.getByRole("button", { name: "Add 0 devices" }) as HTMLButtonElement).disabled).toBe(true);
  });

  it("unassigned devices come before devices in other groups, and this group last (#751)", () => {
    const use = fake();
    render(
      <AddDevices
        groupId="g-two"
        lights={clone(DEMO_LIGHTS)}
        use={use}
        onClose={() => {}}
      />,
    );
    const [free, others, mine] = ["Unassigned devices", "In other groups", "In this group"].map((name) =>
      screen.getByRole("heading", { name }),
    );
    expect(free!.compareDocumentPosition(others as HTMLElement) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(others!.compareDocumentPosition(mine as HTMLElement) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });
});

describe("a light that could not be removed (#798)", () => {
  it("says so under its row, with no toast, and the next try clears it", async () => {
    const gone: LightView = { ...clone(DEMO_LIGHTS[0]!), connected: false, led_count: 0 };
    gone.light = { ...gone.light, id: "openrgb:HID: hid#VID_3151&PID_4015&MI_02#7&abc#z0", device_id: "openrgb:HID: hid#VID_3151&PID_4015&MI_02#7&abc" };
    gone.label = "Old strip";
    api.lights.remove.mockRejectedValueOnce(new Error("the file is locked"));
    render(<AddDevices groupId="g-one" lights={[...clone(DEMO_LIGHTS), gone]} use={fake()} onClose={() => {}} />);
    fireEvent.click(screen.getByLabelText("Remove Old strip"));
    const confirm = () => screen.getByTestId("remove-confirm");
    fireEvent.click(within(confirm()).getByRole("button", { name: "Remove" }));
    const line = await screen.findByText("The light was not removed: the file is locked");
    expect(line.closest("li")?.textContent).toContain("Old strip");
    expect(line.closest("li")?.textContent).toContain("Press Remove again.");
    expect(notify).not.toHaveBeenCalled();
    fireEvent.click(within(confirm()).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByText(/The light was not removed/)).toBeNull();
  });
});

describe("a removal that fails after its row's question closed (#798)", () => {
  it.each(["Cancel", "the list"])("is a toast when %s closed", async (how) => {
    const raw = "openrgb:HID: hid#VID_3151&PID_4015&MI_02#7&abc";
    const gone: LightView = { ...clone(DEMO_LIGHTS[0]!), connected: false, led_count: 0, label: "Old strip" };
    gone.light = { ...gone.light, id: `${raw}#z0`, device_id: raw };
    let reject!: (e: Error) => void;
    api.lights.remove.mockImplementationOnce(() => new Promise((_r, no) => (reject = no)));
    const view = render(
      <AddDevices groupId="g-one" lights={[...clone(DEMO_LIGHTS), gone]} use={fake()} onClose={() => {}} />,
    );
    fireEvent.click(screen.getByLabelText("Remove Old strip"));
    fireEvent.click(within(screen.getByTestId("remove-confirm")).getByRole("button", { name: "Remove" }));
    if (how === "Cancel") fireEvent.click(within(screen.getByTestId("remove-confirm")).getByRole("button", { name: "Cancel" }));
    else view.unmount();
    reject(new Error("the file is locked"));
    await waitFor(() =>
      expect(notify).toHaveBeenCalledWith("The light was not removed: the file is locked", "down"),
    );
  });
});

describe("the empty sections when there is nothing to add (#920 A-218)", () => {
  it("says the devices are being read, or could not be, before there is an answer", () => {
    const list = () => <AddDevices groupId="g-one" lights={[]} use={fake()} onClose={() => {}} />;
    snap.lights = null;
    const { rerender } = render(list());
    expect(screen.getByTestId("add-devices").getAttribute("aria-busy")).toBe("true");
    expect(screen.queryByText("No devices yet.")).toBeNull();
    snap.lightsError = "the lights could not be read";
    rerender(list());
    expect(screen.getByText(/The devices could not be read/)).toBeTruthy();
    expect(screen.queryByText("No other group holds a device.")).toBeNull();
    snap.lights = [];
    snap.lightsError = null;
    rerender(list());
    expect(screen.getByText("No devices yet.")).toBeTruthy();
  });

  it("with no lights at all, neither section claims every device is placed", () => {
    render(<AddDevices groupId="g-one" lights={[]} use={fake()} onClose={() => {}} />);
    const unassigned = screen.getByRole("region", { name: "Unassigned devices" });
    const others = screen.getByRole("region", { name: "In other groups" });
    expect(within(unassigned).getByText("No devices yet.")).toBeTruthy();
    expect(within(others).getByText("No other group holds a device.")).toBeTruthy();
    expect(screen.queryByText("Every device is in a group.")).toBeNull();
    expect(screen.queryByText("Every other device is unassigned.")).toBeNull();
  });

  it("with lights that are all in this group, both sections say where they are", () => {
    const mine = clone(DEMO_LIGHTS).filter(
      (l) => l.light.id === FIRST?.light.id || l.light.id === THIRD?.light.id,
    );
    render(<AddDevices groupId="g-one" lights={mine} use={fake()} onClose={() => {}} />);
    const unassigned = screen.getByRole("region", { name: "Unassigned devices" });
    const others = screen.getByRole("region", { name: "In other groups" });
    expect(within(unassigned).getByText("Every device is in a group.")).toBeTruthy();
    expect(within(others).getByText("No other group holds a device.")).toBeTruthy();
  });
});
