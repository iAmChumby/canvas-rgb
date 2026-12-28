import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { UnknownDevicesPanel } from "@/components/UnknownDevicesPanel";
import { api } from "@/lib/endpoints";
import { openExternal } from "@/lib/host";
import type { UnknownDevice } from "@/proto/UnknownDevice";

vi.mock("@/lib/endpoints", () => ({
  api: {
    unknownDevices: vi.fn(),
  },
}));
vi.mock("@/lib/host", async (original) => ({
  ...(await original<typeof import("@/lib/host")>()),
  openExternal: vi.fn(async () => undefined),
}));

const sample: UnknownDevice = {
  vid: 0x3434,
  pid: 0x0211,
  release: 0x0102,
  interfaces: [
    { interface: 0, usage_page: 0x0001, usage: 0x0006 },
    { interface: 1, usage_page: 0xff60, usage: 0x0061 },
  ],
  product: "Glow Board Pro",
  bus: "usb",
  in_openrgb: null,
};

const btSample: UnknownDevice = {
  vid: 0x4321,
  pid: 0x8765,
  release: 0x0100,
  interfaces: [{ interface: 0, usage_page: 0x000c, usage: 0x0001 }],
  product: "Anna's Desk Dial",
  bus: "bluetooth",
  in_openrgb: null,
};

beforeEach(() => {
  vi.mocked(api.unknownDevices).mockResolvedValue({ devices: [sample], other: [btSample] });
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("UnknownDevicesPanel (#1162)", () => {
  it("shows connection and id without interface count, and keeps Other devices folded shut", async () => {
    render(<UnknownDevicesPanel embedded />);
    expect(await screen.findByText("Not supported yet")).toBeTruthy();
    expect(screen.getByText("Glow Board Pro")).toBeTruthy();
    expect(screen.getByText("USB, 3434:0211")).toBeTruthy();
    expect(document.body.textContent).not.toMatch(/\binterfaces?\b/i);

    const summary = screen.getByText("Other devices");
    const fold = summary.closest("details");
    expect(fold).not.toBeNull();
    expect(fold?.hasAttribute("open")).toBe(false);
  });

  it("renders nothing when no unknown devices are found", async () => {
    vi.mocked(api.unknownDevices).mockResolvedValue({ devices: [], other: [] });
    const { container } = render(<UnknownDevicesPanel embedded />);
    await act(async () => {});
    expect(container.firstChild).toBeNull();
  });

  it("shows one editable details box, Maker label, no duplicate preview, and drops deleted words from the URL", async () => {
    render(<UnknownDevicesPanel embedded />);
    const mainList = await screen.findByRole("list", { name: "Not supported yet" });
    const sendBtn = within(mainList).getByRole("button", { name: "Send a request" });
    await act(async () => {
      fireEvent.click(sendBtn);
    });
    expect(openExternal).not.toHaveBeenCalled();
    expect(
      screen.getByText("This is what goes into the public request. Edit anything, then post it on GitHub."),
    ).toBeTruthy();
    expect(screen.queryByText("Vendor")).toBeNull();
    expect(screen.queryByLabelText("Request preview")).toBeNull();
    expect(screen.queryByText("Check the name: it may contain yours.")).toBeNull();

    const nameInput = screen.getByLabelText("Device name") as HTMLInputElement;
    fireEvent.change(nameInput, { target: { value: "Edited Glow Board" } });
    const makerInput = screen.getByLabelText("Maker") as HTMLInputElement;
    fireEvent.change(makerInput, { target: { value: "Acme" } });

    const detailsBox = screen.getByLabelText("Request details") as HTMLTextAreaElement;
    expect(detailsBox.value).not.toContain("support it?:");
    expect(detailsBox.value).toContain("Does OpenRGB support it? I have not checked");

    // Plant a word in the box, then delete it and the VID:PID line: neither may reach GitHub.
    const withWord = `${detailsBox.value}\nPLANTED-DELETE-ME`;
    fireEvent.change(detailsBox, { target: { value: withWord } });
    const stripped = withWord
      .split("\n")
      .filter((line) => !line.startsWith("USB VID:PID:"))
      .join("\n")
      .replace("PLANTED-DELETE-ME", "")
      .trim();
    fireEvent.change(detailsBox, { target: { value: stripped } });

    const openBtn = screen.getByRole("button", { name: /Open GitHub/i });
    await act(async () => {
      fireEvent.click(openBtn);
    });
    expect(openExternal).toHaveBeenCalledOnce();
    const opened = vi.mocked(openExternal).mock.calls[0]![0];
    expect(opened).not.toContain("PLANTED-DELETE-ME");
    const params = new URL(opened).searchParams;
    expect(params.get("template")).toBe("device_support.yml");
    expect(params.get("device")).toBe("Edited Glow Board");
    expect(params.get("vendor")).toBe("Acme");
    expect(params.has("vid-pid")).toBe(false);
    expect(params.get("leds-zones")).toBe("unknown");
  });

  it.each(["bluetooth", "unknown"] as const)("asks to check the name when the connection is %s", async (bus) => {
    vi.mocked(api.unknownDevices).mockResolvedValue({ devices: [{ ...btSample, bus }], other: [] });
    render(<UnknownDevicesPanel embedded />);
    const sendBtn = await screen.findByRole("button", { name: "Send a request" });
    await act(async () => {
      fireEvent.click(sendBtn);
    });
    expect(screen.getByText("Check the name: it may contain yours.")).toBeTruthy();
  });
});
