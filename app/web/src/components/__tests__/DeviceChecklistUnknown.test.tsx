import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { DeviceChecklist } from "@/components/DeviceChecklist";
import { patchSnap } from "@/lib/store";

// "Why isn't my device here?" should name a device the app holds
// but does not support. The fake daemon's `unknown-one` state holds one USB keyboard.

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: () => undefined, replace: () => undefined }),
  usePathname: () => "/help/",
}));
vi.mock("next/link", () => ({
  default: ({ href, children }: { href: string; children?: React.ReactNode }) => <a href={href}>{children}</a>,
}));

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;
beforeAll(() => {
  window.matchMedia = ((query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
});
afterEach(() => {
  cleanup();
  patchSnap({ status: null, devices: null, fans: null });
  window.history.replaceState({}, "", "/help/");
});

describe("the Help checklist and an unknown device", () => {
  it("names the unknown USB device the fake daemon holds", async () => {
    window.history.replaceState({}, "", "/help/?state=unknown-one");
    render(<DeviceChecklist />);
    expect(await screen.findByText("Keychron Q1 Pro RGB Keyboard")).toBeTruthy();
  });
});
