// Which pages draw keys of their own in the bar (#586 R7, R8). A page with actions holds the
// phone's second row in every state, so the map in pagePaths.ts has to name exactly the pages
// that render `PageActions`. This reads the views so a page that grows actions cannot quietly
// leave the map behind: the failure would be a phone bar that changes height between pages.

import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";
import { PAGE_ACTIONS, pageHasBarActions } from "@/shell/pagePaths";

const view = (file: string) => readFileSync(resolve(process.cwd(), "src/views", file), "utf8");
const usesActions = (file: string) => /<PageActions[\s>]/.test(view(file));

/** The views that put keys in the bar, and the route each one owns. */
const PAGES: { file: string; route: string }[] = [
  { file: "scenes/ScenesView.tsx", route: "/" },
  { file: "EffectsView.tsx", route: "/effects/" },
  { file: "effects/BuilderHeader.tsx", route: "/effects/" },
  { file: "FansView.tsx", route: "/fans/" },
  { file: "PeripheralsView.tsx", route: "/peripherals/" },
];

describe("the pages whose bar carries actions", () => {
  it("names exactly the pages that render PageActions", () => {
    for (const { file, route } of PAGES) {
      expect({ file, actions: usesActions(file), mapped: PAGE_ACTIONS[route] === true }).toEqual({
        file,
        actions: true,
        mapped: true,
      });
    }
  });

  it("does not hand a second row to a page with no actions", () => {
    for (const file of ["DisplaysView.tsx", "SettingsView.tsx", "HelpView.tsx", "UpdatesView.tsx", "CreditsView.tsx"]) {
      expect({ file, actions: usesActions(file) }).toEqual({ file, actions: false });
    }
    // Devices puts its keys in the bar only from 1180 px (#715); narrower they are in the page,
    // so the phone never holds a second row for it.
    expect(view("DevicesView.tsx")).toContain('useMediaQuery("(max-width: 1179px)")');
    expect(pageHasBarActions("/devices/")).toBe(false);
    expect(pageHasBarActions("/settings")).toBe(false);
    expect(pageHasBarActions("/")).toBe(true);
    expect(pageHasBarActions("/fans")).toBe(true);
  });
});
