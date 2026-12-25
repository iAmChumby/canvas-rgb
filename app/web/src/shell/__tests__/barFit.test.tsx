// What leaves the status strip's row, and in what order (#586 B9, B10, B12). jsdom does no
// layout, so each part says its width, and a part the published attributes hide says none.

import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import type { CSSProperties } from "react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { BarOverflow } from "@/shell/PageHeader";
import { fitBar } from "@/shell/barFit";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let rowWidth = 0;

beforeEach(() => {
  globalThis.ResizeObserver = class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  window.matchMedia = ((query: string) => ({
    matches: false,
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  })) as unknown as typeof window.matchMedia;
  Object.defineProperty(HTMLElement.prototype, "offsetWidth", {
    configurable: true,
    get(this: HTMLElement) {
      const flags = document.documentElement.dataset;
      if (flags.barContext === "body" && this.classList.contains("rd-context")) return 0;
      if (flags.barSecondary === "menu" && this.classList.contains("rd-secondary")) return 0;
      if (flags.barProfiles === "dropdown" && this.classList.contains("rd-profile-segments")) return 0;
      if (flags.barProfiles !== "dropdown" && this.classList.contains("rd-profile-dropdown")) return 0;
      const own = this.getAttribute("data-w");
      if (own) return Number(own);
      return [...this.children].reduce((sum, el) => sum + (el as HTMLElement).offsetWidth, 0);
    },
  });
  Object.defineProperty(HTMLElement.prototype, "clientWidth", {
    configurable: true,
    get: () => rowWidth,
  });
});

afterEach(() => {
  cleanup();
  delete (HTMLElement.prototype as { offsetWidth?: number }).offsetWidth;
  delete (HTMLElement.prototype as { clientWidth?: number }).clientWidth;
  delete document.documentElement.dataset.barContext;
  delete document.documentElement.dataset.barSecondary;
  delete document.documentElement.dataset.barProfiles;
});

/** Title 100, context 300, secondary key 90, primary 80: 570 in all. `now` adds what is playing. */
function fit(width: number, wraps = false, phoneMenu = false, now = 0, pageActions = false, segments = 0, dropdown = 0) {
  rowWidth = width;
  const { container } = render(
    <div className="strip">
      <div className="strip-row" style={wraps ? ({ "--bar-wraps": "1" } as CSSProperties) : undefined}>
        <span className="strip-slot">
          <span className="rd-title">
            <h1 data-w="100">Fans</h1>
            <span className="rd-context" data-w="300" />
          </span>
        </span>
        {now > 0 && <span className="strip-now" data-w={now} />}
        <span className="strip-page-actions">
          <span className="rd-actions">
            {segments > 0 && <span className="rd-profile-segments" data-w={segments} />}
            {segments > 0 && <span className="rd-profile-dropdown" data-w={dropdown} />}
            <button className="rd-secondary" data-w="90" data-phone-menu={phoneMenu ? "" : undefined} />
            <button data-bar-primary="" data-w="80" />
          </span>
        </span>
      </div>
    </div>,
  );
  return fitBar(
    container.querySelector(".strip") as HTMLElement,
    container.querySelector(".strip-row") as HTMLElement,
    pageActions,
  );
}

describe("the strip's fit", () => {
  it("keeps everything that fits in the bar", () => {
    expect(fit(600)).toEqual({ context: "bar", secondary: "bar", rows: "1", now: "first" });
  });

  it("gives up the context before a key", () => {
    expect(fit(400)).toEqual({ context: "body", secondary: "bar", rows: "1", now: "first" });
  });

  it("moves the secondary key to the overflow only when it still does not fit", () => {
    expect(fit(200)).toEqual({ context: "body", secondary: "menu", rows: "1", now: "first" });
  });

  it("takes a second line only for a primary key that cannot fit, and asks both lines again", () => {
    expect(fit(175, true)).toEqual({ context: "body", secondary: "bar", rows: "2", now: "first" });
  });

  it("sends a phone-menu key to the overflow on the second line even where it fits", () => {
    expect(fit(175, true, true)).toEqual({ context: "body", secondary: "menu", rows: "2", now: "first" });
  });

  it("moves now playing to the keys' line when the first line cannot hold it", () => {
    expect(fit(200, true, false, 110)).toEqual({ context: "body", secondary: "menu", rows: "2", now: "second" });
  });

  it("keeps only the swatch when the name fits on neither line", () => {
    expect(fit(200, true, false, 150)).toEqual({ context: "body", secondary: "menu", rows: "2", now: "gone" });
  });

  it("never draws now playing over a neighbour on a one-line bar", () => {
    expect(fit(175, false, false, 100)).toEqual({ context: "body", secondary: "menu", rows: "1", now: "gone" });
    expect(document.querySelector<HTMLElement>(".strip")?.dataset.barNow).toBe("gone");
  });

  it("stays on one line where the stylesheet does not wrap the row", () => {
    expect(fit(175)).toEqual({ context: "body", secondary: "menu", rows: "1", now: "first" });
  });

  // #586 R7: a page with keys of its own holds two rows on a phone in every state, so its bar is
  // one height whatever the page is doing.
  it("holds two rows on a page with actions even where one row would fit", () => {
    expect(fit(600, true, false, 0, true)).toEqual({ context: "bar", secondary: "bar", rows: "2", now: "first" });
  });

  it("still gives up the context before anything else on those two rows", () => {
    // The first line is title 100 + context 300 + mark/controls 0; a 300 px row cannot hold 400.
    expect(fit(300, true, false, 0, true)).toEqual({ context: "body", secondary: "bar", rows: "2", now: "first" });
  });

  it("stays on one row on a page with actions where the stylesheet does not wrap", () => {
    expect(fit(600, false, false, 0, true)).toEqual({ context: "bar", secondary: "bar", rows: "1", now: "first" });
  });

  // A-050 (#933): many or long profile names grow the segmented switch past the row at any
  // window width; the switch becomes its dropdown (the active name stays visible) before the
  // title is cut or the row wraps.
  it("swaps the profile switch for its dropdown when the names do not fit (A-050)", () => {
    const answer = fit(500, false, false, 0, false, 380, 150);
    expect(answer.profiles).toBe("dropdown");
    expect(document.documentElement.dataset.barProfiles).toBe("dropdown");
    expect(answer.rows).toBe("1");
  });

  it("keeps the profile switch where the names fit", () => {
    const answer = fit(900, false, false, 0, false, 380, 150);
    expect(answer.profiles).toBeUndefined();
    expect(document.documentElement.dataset.barProfiles).toBe("segments");
  });
});

describe("the overflow menu", () => {
  it("holds the page's secondary keys once they do not fit the bar", async () => {
    render(
      <BarOverflow>
        <button type="button">Revert</button>
      </BarOverflow>,
    );
    await act(async () => {
      document.documentElement.dataset.barSecondary = "menu";
    });
    fireEvent.click(screen.getByRole("button", { name: "More page actions" }));
    const menu = screen.getByRole("dialog", { name: "More page actions" });
    expect(within(menu).getByRole("button", { name: "Revert" })).toBeTruthy();
  });
});
