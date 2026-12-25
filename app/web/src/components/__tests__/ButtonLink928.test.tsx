import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { cancelNavigation, continueNavigation, setNavigationGuard } from "@/lib/navigationGuard";

// #928: a link's own action (offerSetupAgain on the checklist link) must run only after the
// unsaved-work question says the page may change, never before it. A modified click opens a
// new tab and is never held for the question.

const { push } = vi.hoisted(() => ({ push: vi.fn() }));

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push, replace: vi.fn(), prefetch: vi.fn() }),
}));

// The real Link needs the app router; this one plays its part: the click handler runs, and a
// click nobody prevented is a plain navigation the router records.
vi.mock("next/link", () => ({
  default: ({
    href,
    onClick,
    children,
  }: {
    href: string;
    onClick?: (e: React.MouseEvent) => void;
    children?: React.ReactNode;
  }) => (
    <a
      href={href}
      onClick={(e) => {
        onClick?.(e);
        if (e.defaultPrevented) return;
        // A modified click is the browser's new tab, as in the real Link.
        if (e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
        push(href);
      }}
    >
      {children}
    </a>
  ),
}));

import { ButtonLink } from "@/components/Button";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function mount(onAct: () => void) {
  render(<ButtonLink href="/" onClick={onAct}>Open the checklist</ButtonLink>);
  return screen.getByRole("link", { name: "Open the checklist" });
}

describe("a link button and the unsaved-work question (#928)", () => {
  beforeEach(() => {
    push.mockReset();
  });

  afterEach(() => {
    cleanup();
    setNavigationGuard(null);
    cancelNavigation();
  });

  it("runs its action only when the held leave is answered, not when the question opens", () => {
    const onAct = vi.fn();
    setNavigationGuard(() => false);
    const link = mount(onAct);
    fireEvent.click(link);
    expect(onAct).not.toHaveBeenCalled();
    expect(push).not.toHaveBeenCalled();
    continueNavigation();
    expect(onAct).toHaveBeenCalledTimes(1);
    expect(push).toHaveBeenCalledWith("/");
  });

  it("never runs its action when the person chooses to stay", () => {
    const onAct = vi.fn();
    setNavigationGuard(() => false);
    const link = mount(onAct);
    fireEvent.click(link);
    cancelNavigation();
    expect(onAct).not.toHaveBeenCalled();
    expect(push).not.toHaveBeenCalled();
  });

  it("runs its action and navigates at once with no guard", () => {
    const onAct = vi.fn();
    const link = mount(onAct);
    fireEvent.click(link);
    expect(onAct).toHaveBeenCalledTimes(1);
    expect(push).toHaveBeenCalledWith("/");
  });

  it("a Ctrl-click opens a new tab: no question, no held navigation", () => {
    const onAct = vi.fn();
    const guard = vi.fn(() => false);
    setNavigationGuard(guard);
    const link = mount(onAct);
    const event = new MouseEvent("click", { bubbles: true, cancelable: true, ctrlKey: true });
    link.dispatchEvent(event);
    expect(guard).not.toHaveBeenCalled();
    expect(event.defaultPrevented).toBe(false);
    expect(push).not.toHaveBeenCalled();
  });

  it("a middle click opens a new tab: no question, no held navigation", () => {
    const onAct = vi.fn();
    const guard = vi.fn(() => false);
    setNavigationGuard(guard);
    const link = mount(onAct);
    const event = new MouseEvent("click", { bubbles: true, cancelable: true, button: 1 });
    link.dispatchEvent(event);
    expect(guard).not.toHaveBeenCalled();
    expect(event.defaultPrevented).toBe(false);
    expect(push).not.toHaveBeenCalled();
  });
});
