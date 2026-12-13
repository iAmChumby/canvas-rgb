// The remembered previous version (#595): the tray names the version running and the one
// installed, never the one before, so the editor keeps it itself.

import { afterEach, describe, expect, it } from "vitest";
import { CAME_FROM_KEY, cameFromVersion, readSeenVersion, rememberVersion } from "@/lib/updateFrom";

afterEach(() => {
  window.localStorage.removeItem(CAME_FROM_KEY);
});

describe("the version the person came from", () => {
  it("is the remembered one when it is not the version running now", () => {
    expect(cameFromVersion("0.20.0", "0.21.1")).toBe("0.20.0");
  });

  it("is nothing when the remembered one is the running one, or there is none", () => {
    expect(cameFromVersion("0.21.1", "0.21.1")).toBeNull();
    expect(cameFromVersion(null, "0.21.1")).toBeNull();
    expect(cameFromVersion("0.20.0", null)).toBeNull();
  });

  it("is read back across a restart", () => {
    expect(readSeenVersion()).toBeNull();
    rememberVersion("0.21.1");
    expect(readSeenVersion()).toBe("0.21.1");
  });
});
