import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { NotifyHost, dismissNotifications } from "@/components/Notify";
import { api } from "@/lib/endpoints";
import { ApiFailure } from "@/lib/errors";
import { getSnap, patchSnap, refreshFans } from "@/lib/store";
import { FansView } from "@/views/FansView";
import { StripSlot, StripSlotsProvider } from "@/shell/PageHeader";
import type { FanMode } from "@/proto/FanMode";
import type { FanProfile } from "@/proto/FanProfile";

// Issue #910: the Fans page must not claim a save it did not make (no header reported, so Save
// is off) and renaming a profile onto another profile's name is refused with both kept.

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

beforeAll(() => {
  window.matchMedia = ((query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
  Object.defineProperty(HTMLElement.prototype, "clientWidth", {
    configurable: true,
    get(this: HTMLElement) {
      return this.classList.contains("content") ? 1100 : 0;
    },
  });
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
  patchSnap({ fans: null, fansError: null });
  vi.restoreAllMocks();
  act(() => dismissNotifications());
});

/** The page, with the strip its actions stand in. The demo answers: Default and Quiet. */
async function page() {
  window.history.replaceState({}, "", "/fans/");
  await act(async () => {
    await refreshFans();
  });
  render(
    <>
      <StripSlotsProvider>
        <header data-testid="strip">
          <StripSlot kind="title" />
          <StripSlot kind="actions" />
        </header>
        <main className="content">
          <FansView />
        </main>
        <NotifyHost />
      </StripSlotsProvider>
    </>,
  );
  await screen.findByRole("button", { name: "Save Default" });
}

describe("the Fans page with no header reported (#910)", () => {
  it("turns Save off and never says Saved for nothing sent", async () => {
    await page();
    const fans = getSnap().fans;
    expect(fans).not.toBeNull();
    await act(async () => {
      patchSnap({
        fans: {
          ...fans!,
          chip: null,
          chip_checked: true,
          chip_problem: "chip_not_found",
          headers: [],
        },
      });
    });
    const save = screen.getByRole("button", { name: "Save Default" }) as HTMLButtonElement;
    expect(save.disabled).toBe(true);
    const write = vi.spyOn(api, "putFanProfile");
    fireEvent.click(save);
    expect(write).not.toHaveBeenCalled();
    expect(screen.queryByText("Saved")).toBeNull();
    // A-054: one line in the Headers panel says so, with no empty table and no bulk bar.
    expect(screen.getByText("No fan headers are reported, so there is nothing to set here.")).toBeTruthy();
    expect(document.querySelector(".fan-table")).toBeNull();
    expect(document.querySelector(".fan-bulk")).toBeNull();
    expect(document.querySelector(".fan-cards")).toBeNull();
  });
});

describe("renaming a fan profile onto a name in use (#910)", () => {
  it("refuses it before any write, so both profiles stay", async () => {
    await page();
    const put = vi.spyOn(api, "putFanProfile").mockResolvedValue({ name: "Quiet", rev: 2, headers: {} } satisfies FanProfile);
    const rename = vi.spyOn(api, "renameFanProfile").mockResolvedValue({ name: "Quiet", rev: 2, headers: {} } satisfies FanProfile);
    const switchProfile = vi.spyOn(api, "switchFanProfile").mockResolvedValue({ name: "Quiet" });
    const remove = vi.spyOn(api, "deleteFanProfile").mockResolvedValue({});
    fireEvent.click(screen.getByRole("button", { name: "The fan profiles" }));
    const menu = await screen.findByRole("dialog", { name: "The fan profiles" });
    const field = screen.getByLabelText("New profile name");
    field.focus();
    fireEvent.change(field, { target: { value: "Quiet" } });
    fireEvent.keyDown(field, { key: "Enter" });

    expect(put).not.toHaveBeenCalled();
    expect(rename).not.toHaveBeenCalled();
    expect(switchProfile).not.toHaveBeenCalled();
    expect(remove).not.toHaveBeenCalled();
    expect(await screen.findByText("Quiet is already a fan profile. Pick another name.")).toBeTruthy();
    expect(menu.textContent).toContain("Quiet");
    expect(getSnap().fans?.profiles).toEqual(["Default", "Quiet"]);
    await waitFor(() => expect(screen.queryByText(/was saved/)).toBeNull());
  });

  it("still renames to a free name in one call, with no write, switch or delete beside it (#473 row 4)", async () => {
    await page();
    const calls: string[] = [];
    const put = vi.spyOn(api, "putFanProfile").mockImplementation(async (name) => {
      calls.push(`put ${name}`);
      return { name, rev: 2, headers: {} } satisfies FanProfile;
    });
    const rename = vi.spyOn(api, "renameFanProfile").mockImplementation(async (old, next) => {
      calls.push(`rename ${old}->${next}`);
      return { name: next, rev: 1, headers: {} } satisfies FanProfile;
    });
    const switchProfile = vi.spyOn(api, "switchFanProfile").mockImplementation(async (name) => {
      calls.push(`switch ${name}`);
      return { name };
    });
    const remove = vi.spyOn(api, "deleteFanProfile").mockImplementation(async (name) => {
      calls.push(`delete ${String(name)}`);
      return {};
    });
    fireEvent.click(screen.getByRole("button", { name: "The fan profiles" }));
    await screen.findByRole("dialog", { name: "The fan profiles" });
    const field = screen.getByLabelText("New profile name");
    field.focus();
    fireEvent.change(field, { target: { value: "Gaming" } });
    fireEvent.keyDown(field, { key: "Enter" });
    await waitFor(() => expect(calls).toEqual(["rename Default->Gaming"]));
    expect(rename.mock.calls[0]?.[0]).toBe("Default");
    expect(rename.mock.calls[0]?.[1]).toBe("Gaming");
    expect(put).not.toHaveBeenCalled();
    expect(switchProfile).not.toHaveBeenCalled();
    expect(remove).not.toHaveBeenCalled();
  });

  it("a refused rename sends nothing beside it, so the same rename can be tried again (#473 row 4)", async () => {
    await page();
    vi.spyOn(api, "renameFanProfile").mockRejectedValue(new Error("the fan service did not answer"));
    const put = vi.spyOn(api, "putFanProfile").mockResolvedValue({ name: "Gaming", rev: 1, headers: {} });
    const switchProfile = vi.spyOn(api, "switchFanProfile").mockResolvedValue({ name: "Gaming" });
    const remove = vi.spyOn(api, "deleteFanProfile").mockResolvedValue({});
    fireEvent.click(screen.getByRole("button", { name: "The fan profiles" }));
    await screen.findByRole("dialog", { name: "The fan profiles" });
    const field = screen.getByLabelText("New profile name");
    field.focus();
    fireEvent.change(field, { target: { value: "Gaming" } });
    fireEvent.keyDown(field, { key: "Enter" });
    expect(await screen.findByText(/the fan service did not answer/)).toBeTruthy();
    expect(put).not.toHaveBeenCalled();
    expect(switchProfile).not.toHaveBeenCalled();
    expect(remove).not.toHaveBeenCalled();
  });

  it("carries the saved curves of headers that are absent now into a duplicated profile, and renames in one call (#473 row 4)", async () => {
    await page();
    const absent: FanMode = { mode: "fixed", percent: 55 };
    const shown = Object.fromEntries(getSnap().fans!.headers.map((h) => [h.id, h.mode]));
    const saved = vi.spyOn(api, "savedFanProfile").mockResolvedValue({ name: "Default", rev: 4, headers: { old_fan: absent } });
    const put = vi.spyOn(api, "putFanProfile").mockImplementation(async (name) => ({ name, rev: 1, headers: {} }));
    const rename = vi.spyOn(api, "renameFanProfile").mockImplementation(async (_old, next) => ({ name: next, rev: 1, headers: {} }));
    expect(shown.old_fan).toBeUndefined();
    fireEvent.click(screen.getByRole("button", { name: "The fan profiles" }));
    await screen.findByRole("dialog", { name: "The fan profiles" });
    fireEvent.click(screen.getByRole("button", { name: "Duplicate" }));
    await waitFor(() => expect(put).toHaveBeenCalledTimes(1));
    expect(put.mock.calls[0]?.[1].headers).toEqual({ ...shown, old_fan: absent });
    // The rename sends no headers at all: the daemon renames the profile the service holds,
    // absent curves included (proven in the daemon tests).
    const savedCalls = saved.mock.calls.length;
    const field = screen.getByLabelText("New profile name");
    field.focus();
    fireEvent.change(field, { target: { value: "Gaming" } });
    fireEvent.keyDown(field, { key: "Enter" });
    await waitFor(() => expect(rename).toHaveBeenCalledTimes(1));
    expect(rename.mock.calls[0]?.[0]).toBe("Default");
    expect(rename.mock.calls[0]?.[1]).toBe("Gaming");
    expect(put).toHaveBeenCalledTimes(1);
    expect(saved.mock.calls.length).toBe(savedCalls);
  });
});

describe("deleting a fan profile (#473 row 3)", () => {
  it("a deleted fan profile can be put back with one undo", async () => {
    await page();
    const held: FanProfile = { name: "Quiet", rev: 3, headers: { cpu_fan: { mode: "fixed", percent: 44 } } };
    // Read before the delete; after it the daemon has none.
    vi.spyOn(api, "savedFanProfile")
      .mockResolvedValueOnce(held)
      .mockRejectedValue(new ApiFailure(404, "not_found", "no fan profile named Quiet"));
    const remove = vi.spyOn(api, "deleteFanProfile").mockResolvedValue({});
    const put = vi
      .spyOn(api, "putFanProfile")
      .mockImplementation(async (name, profile) => ({ name, rev: 1, headers: profile.headers }));

    fireEvent.click(screen.getByRole("button", { name: "The fan profiles" }));
    await screen.findByRole("dialog", { name: "The fan profiles" });
    fireEvent.click(screen.getByRole("button", { name: "Delete profile Quiet" }));
    fireEvent.click(screen.getByRole("button", { name: "Delete" }));

    await waitFor(() => expect(remove).toHaveBeenCalledWith("Quiet"));
    expect(await screen.findByText("Deleted Quiet")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));

    await waitFor(() => expect(put).toHaveBeenCalledTimes(1));
    expect(put.mock.calls[0]?.[0]).toBe("Quiet");
    expect(put.mock.calls[0]?.[1]).toEqual(held);
  });

  it("an undo leaves a new profile saved under the same name alone", async () => {
    await page();
    const held: FanProfile = { name: "Quiet", rev: 3, headers: { cpu_fan: { mode: "fixed", percent: 44 } } };
    // After the delete the command line saves a new one under that name.
    vi.spyOn(api, "savedFanProfile")
      .mockResolvedValueOnce(held)
      .mockResolvedValue({ name: "Quiet", rev: 1, headers: {} });
    const remove = vi.spyOn(api, "deleteFanProfile").mockResolvedValue({});
    const put = vi
      .spyOn(api, "putFanProfile")
      .mockImplementation(async (name, profile) => ({ name, rev: 1, headers: profile.headers }));

    fireEvent.click(screen.getByRole("button", { name: "The fan profiles" }));
    await screen.findByRole("dialog", { name: "The fan profiles" });
    fireEvent.click(screen.getByRole("button", { name: "Delete profile Quiet" }));
    fireEvent.click(screen.getByRole("button", { name: "Delete" }));

    await waitFor(() => expect(remove).toHaveBeenCalledWith("Quiet"));
    expect(await screen.findByText("Deleted Quiet")).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));

    expect(await screen.findByText(/There is a new Quiet now/)).toBeTruthy();
    expect(put).not.toHaveBeenCalled();
  });
});
