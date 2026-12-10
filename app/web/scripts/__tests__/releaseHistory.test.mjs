// The editor's bundled release history (#595): every released CHANGELOG.md section, and only
// those. A fixture file stands for the changelog so the test does not move with a release.

import { describe, expect, it } from "vitest";
import { releasesFromChangelog } from "../release-history.mjs";

const CHANGELOG = [
  "# Changelog",
  "",
  "## [Unreleased]",
  "",
  "### Added",
  "",
  "- Something that is not released yet. (#700)",
  "",
  "## [0.21.1] - 2026-11-28",
  "",
  "### Fixed",
  "",
  "- Editor: the notes scroll in their column. (#593)",
  "",
  "## [0.21.0] - 2026-11-28",
  "",
  "### Added",
  "",
  "- First run leads to a setup checklist. (#579)",
  "- A line that wrapped in the changelog",
  "  is one item, not two. (#580)",
  "",
  "### Changed",
  "",
  "- The page bar follows one priority order. (#586)",
  "",
  "## [0.20.0] - 2026-11-26",
  "",
  "### Fixed",
  "",
  "- Peripherals: the pad on Bluetooth says why. (#572)",
  "",
  "[0.21.1]: https://github.com/iAmChumby/canvas-rgb/compare/v0.21.0...v0.21.1",
  "[0.21.0]: https://github.com/iAmChumby/canvas-rgb/compare/v0.20.0...v0.21.0",
  "[0.20.0]: https://github.com/iAmChumby/canvas-rgb/compare/v0.19.0...v0.20.0",
  "",
].join("\n");

describe("releasesFromChangelog", () => {
  it("gives every released section its version, date and body, newest first", () => {
    const releases = releasesFromChangelog(CHANGELOG);
    expect(releases.map((r) => [r.version, r.date])).toEqual([
      ["0.21.1", "2026-11-28"],
      ["0.21.0", "2026-11-28"],
      ["0.20.0", "2026-11-26"],
    ]);
    expect(releases[0].body).toBe("### Fixed\n\n- Editor: the notes scroll in their column. (#593)");
  });

  it("skips Unreleased: it names no release", () => {
    const versions = releasesFromChangelog(CHANGELOG).map((r) => r.version);
    expect(versions).not.toContain("Unreleased");
    expect(releasesFromChangelog(CHANGELOG)[0].body).not.toContain("not released yet");
  });

  it("keeps a section's items whole and leaves the compare links out", () => {
    const section = releasesFromChangelog(CHANGELOG).find((r) => r.version === "0.21.0");
    expect(section?.body).toContain("A line that wrapped in the changelog\n  is one item, not two. (#580)");
    expect(section?.body).not.toContain("github.com");
    const last = releasesFromChangelog(CHANGELOG).at(-1);
    expect(last?.body).not.toContain("[0.20.0]:");
    expect(last?.body.endsWith("(#572)")).toBe(true);
  });

  it("reads a Windows changelog the same as its Unix line endings", () => {
    expect(releasesFromChangelog(CHANGELOG.replace(/\n/g, "\r\n"))).toEqual(releasesFromChangelog(CHANGELOG));
  });

  it("reads a pre-release heading as a release, by its own label", () => {
    const releases = releasesFromChangelog("## [0.22.0-dev.3] - 2026-12-01\n\n### Added\n\n- A dev build. (#1)\n");
    expect(releases).toEqual([{ version: "0.22.0-dev.3", date: "2026-12-01", body: "### Added\n\n- A dev build. (#1)" }]);
  });

  it("drops a section with no body", () => {
    expect(releasesFromChangelog("## [1.0.0] - 2026-01-01\n\n## [0.9.0] - 2025-12-01\n\n- Kept. (#2)\n")).toEqual([
      { version: "0.9.0", date: "2025-12-01", body: "- Kept. (#2)" },
    ]);
  });
});
