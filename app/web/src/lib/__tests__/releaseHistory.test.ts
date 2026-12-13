// What's new across a skipped update (#595): the releases between the version you came from and
// the one running, newest first, compared as semver (dev builds included).

import { describe, expect, it } from "vitest";
import {
  compareVersionStrings,
  releasesBetween,
  whatsNewReleases,
  type BundledRelease,
} from "@/lib/releaseHistory";

const RELEASES: BundledRelease[] = [
  { version: "0.21.1", date: "2026-11-28", body: "### Fixed\n\n- Editor: one fix. (#593)" },
  { version: "0.21.0", date: "2026-11-28", body: "### Added\n\n- First run leads to a checklist. (#579)" },
  { version: "0.20.0", date: "2026-11-26", body: "### Fixed\n\n- Peripherals: one fix. (#572)" },
];

describe("the releases What's new lists", () => {
  it("came from 0.20.0 to 0.21.1: both skipped releases, newest first, each with version and date", () => {
    const shown = whatsNewReleases("0.20.0", "0.21.1", RELEASES);
    expect(shown.map((r) => r.version)).toEqual(["0.21.1", "0.21.0"]);
    expect(shown.map((r) => r.date)).toEqual(["2026-11-28", "2026-11-28"]);
    expect(shown[0]?.notes).toContain("one fix");
    // The version you came from is not shown as new.
    expect(shown.some((r) => r.version === "0.20.0")).toBe(false);
  });

  it("came from 0.21.0: only 0.21.1", () => {
    expect(releasesBetween(RELEASES, "0.21.0", "0.21.1").map((r) => r.version)).toEqual(["0.21.1"]);
  });

  it("came from unknown (old feed, first run): nothing, so the page keeps its old view", () => {
    expect(whatsNewReleases(null, "0.21.1", RELEASES)).toEqual([]);
    expect(whatsNewReleases(undefined, "0.21.1", RELEASES)).toEqual([]);
    expect(whatsNewReleases("", "0.21.1", RELEASES)).toEqual([]);
    expect(whatsNewReleases("not-a-version", "0.21.1", RELEASES)).toEqual([]);
  });

  it("already on the running version: nothing", () => {
    expect(releasesBetween(RELEASES, "0.21.1", "0.21.1")).toEqual([]);
  });

  it("keeps the feed's notes for the target when the bundled changelog does not have it", () => {
    const feed = { version: "0.22.0", date: "2026-12-02", notes: "### Fixed\n\n- A newer fix. (#600)" };
    const shown = whatsNewReleases("0.21.0", "0.22.0", RELEASES, feed);
    expect(shown.map((r) => r.version)).toEqual(["0.22.0", "0.21.1"]);
  });

  it("does not show the target twice when the changelog already has it", () => {
    const feed = { version: "0.21.1", date: null, notes: "### Fixed\n\n- Editor: one fix. (#593)" };
    expect(whatsNewReleases("0.20.0", "0.21.1", RELEASES, feed).map((r) => r.version)).toEqual(["0.21.1", "0.21.0"]);
  });

  it("leaves out feed notes outside the range", () => {
    const old = { version: "0.20.0", date: null, notes: "### Fixed\n\n- Old. (#572)" };
    expect(whatsNewReleases("0.20.0", "0.21.1", RELEASES, old).map((r) => r.version)).toEqual(["0.21.1", "0.21.0"]);
    const future = { version: "0.23.0", date: null, notes: "### Fixed\n\n- Later. (#700)" };
    expect(whatsNewReleases("0.20.0", "0.21.1", RELEASES, future).map((r) => r.version)).toEqual(["0.21.1", "0.21.0"]);
  });

  it("takes the running dev build as the target, not the release after it", () => {
    const releases: BundledRelease[] = [
      { version: "0.22.0", date: "2026-12-02", body: "- released after the dev build" },
      { version: "0.21.1", date: "2026-11-28", body: "- older" },
    ];
    expect(releasesBetween(releases, "0.21.1", "0.22.0-dev.3").map((r) => r.version)).toEqual([]);
    const dev = { version: "0.22.0-dev.3", date: null, notes: "### Added\n\n- Dev only. (#610)" };
    expect(whatsNewReleases("0.21.1", "0.22.0-dev.3", releases, dev).map((r) => r.version)).toEqual(["0.22.0-dev.3"]);
  });
});

describe("version order", () => {
  it("orders a dev build after the earlier ones and before its release", () => {
    expect(compareVersionStrings("0.21.0-dev.2", "0.21.0-dev.10")).toBeLessThan(0);
    expect(compareVersionStrings("0.21.0-dev.10", "0.21.0")).toBeLessThan(0);
    expect(compareVersionStrings("0.21.0", "0.21.1")).toBeLessThan(0);
    expect(compareVersionStrings("0.21.1", "0.21.1")).toBe(0);
    expect(compareVersionStrings("0.22.0", "0.21.9")).toBeGreaterThan(0);
  });

  it("says nothing (null) for text that is not a version", () => {
    expect(compareVersionStrings("0.21", "0.21.0")).toBeNull();
    expect(compareVersionStrings("v0.21.0", "0.21.0")).toBeNull();
  });
});
