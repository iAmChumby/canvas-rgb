// What's new with more than one release (#595): each release under its own version and date,
// newest first, inside the one card.

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { WhatsNewHistory, WhatsNewPanel } from "@/views/updates/ReleaseNotes";
import type { WhatsNewRelease } from "@/lib/releaseHistory";

afterEach(cleanup);

const TWO: WhatsNewRelease[] = [
  { version: "0.21.1", date: "2026-11-28", notes: "### Fixed\n\n- Editor: one fix. (#593)" },
  { version: "0.21.0", date: "2026-11-28", notes: "### Added\n\n- First run leads to a checklist. (#579)" },
];

describe("What's new across several releases", () => {
  it("gives each release its own version heading and date, newest first", () => {
    const { container } = render(<WhatsNewHistory releases={TWO} />);
    const versions = screen.getAllByRole("heading", { level: 3 }).map((h) => h.textContent);
    expect(versions).toEqual(["0.21.1", "0.21.0"]);
    const dates = [...container.querySelectorAll(".notes-date")].map((t) => t.getAttribute("datetime"));
    expect(dates).toEqual(["2026-11-28", "2026-11-28"]);
    // One card, with a rule between the releases and none before the first.
    expect(screen.getAllByText("What's new")).toHaveLength(1);
    expect(container.querySelectorAll(".notes-history-release")).toHaveLength(2);
  });

  it("draws each release's own sections under it", () => {
    render(<WhatsNewHistory releases={TWO} />);
    const sections = screen.getAllByRole("heading", { level: 4 }).map((h) => h.textContent);
    expect(sections).toEqual(["Fixed", "Added"]);
  });

  it("draws one release exactly as the single-release panel", () => {
    const one = TWO[0] as WhatsNewRelease;
    const single = render(<WhatsNewPanel version={one.version} date={one.date} notes={one.notes} />);
    const singleText = single.container.textContent;
    const singleSections = single.container.querySelectorAll(".notes-sec").length;
    single.unmount();
    const history = render(<WhatsNewHistory releases={[one]} />);
    expect(history.container.textContent).toBe(singleText);
    expect(history.container.querySelectorAll(".notes-sec").length).toBe(singleSections);
  });

  it("draws nothing when there is no history, so the page keeps its old view", () => {
    const { container } = render(<WhatsNewHistory releases={[]} />);
    expect(container.textContent).toBe("");
  });
});
