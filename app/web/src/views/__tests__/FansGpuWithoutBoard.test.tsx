import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { api } from "@/lib/endpoints";
import { ApiFailure } from "@/lib/errors";
import { patchSnap, refreshFans } from "@/lib/store";
import { FansView } from "@/views/FansView";
import { StripSlotsProvider } from "@/shell/PageHeader";
import type { FansStatus } from "@/proto/FansStatus";

// Issue #925: the advanced switch is offered only when the graphics card's fans are the only
// ones read, and it sends the setting to the service.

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
  vi.restoreAllMocks();
  cleanup();
  patchSnap({ fans: null, fansError: null });
});

const NAME = "Control graphics fans without a motherboard fan chip";

async function page(ids: string[], on = false) {
  const demo = await api.fans();
  let status: FansStatus = {
    ...demo,
    gpu_fans_without_board: on,
    headers: ids.map((id) => ({ ...demo.headers[0]!, id, label: id })) as FansStatus["headers"],
  };
  vi.spyOn(api, "fans").mockImplementation(async () => status);
  const put = vi.spyOn(api, "putGpuFansWithoutBoard").mockImplementation(async ({ enabled }) => {
    status = { ...status, gpu_fans_without_board: enabled };
    return status;
  });
  await act(async () => {
    await refreshFans();
  });
  render(
    <StripSlotsProvider>
      <main className="content">
        <FansView />
      </main>
    </StripSlotsProvider>,
  );
  return put;
}

describe("graphics fans without a motherboard chip", () => {
  it("is off, and turning it on sends the setting", async () => {
    const put = await page(["gpu_fan1", "gpu_fan2"]);
    const toggle = await screen.findByRole("switch", { name: NAME });
    expect(toggle.getAttribute("aria-checked")).toBe("false");
    fireEvent.click(toggle);
    await waitFor(() => expect(put).toHaveBeenCalledWith({ enabled: true }));
    await waitFor(() => expect(toggle.getAttribute("aria-checked")).toBe("true"));
  });

  it("is not offered beside a motherboard chip", async () => {
    await page(["cpu_fan", "gpu_fan1"]);
    await screen.findByRole("table");
    expect(screen.queryByRole("switch", { name: NAME })).toBeNull();
  });

  it("shows and edits the GPU limit for a fixed graphics fan", async () => {
    const hot = vi.spyOn(api, "putFanHot");
    await page(["gpu_fan1"], true);
    fireEvent.click(await screen.findByRole("radio", { name: "Fixed %" }));
    await waitFor(() => expect(document.querySelector(".rule")?.textContent).toContain("bring GPU back under it"));
    const input = await screen.findByLabelText("Don't exceed temperature");
    fireEvent.change(input, { target: { value: "70" } });
    fireEvent.blur(input);
    await waitFor(() => expect(hot).toHaveBeenCalledWith({ cpu_c: null, gpu_c: 70, board_c: null }, expect.any(Number)));
  });

  it("says a refusal", async () => {
    const put = await page(["gpu_fan1"], true);
    put.mockRejectedValue(new ApiFailure(503, "service_unavailable", "a graphics fan did not confirm"));
    fireEvent.click(await screen.findByRole("switch", { name: NAME }));
    expect(await screen.findByText(/did not confirm/)).toBeTruthy();
  });
});
