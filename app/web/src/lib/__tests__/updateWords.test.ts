import { describe, expect, it } from "vitest";
import { downloadingLabel, installFailedSentence, slotFill, stateLine, uacLine } from "@/lib/updateWords";
import type { UpdateState } from "@/proto/UpdateState";

function state(over: Partial<UpdateState>): UpdateState {
  return {
    current_version: "0.3.0",
    auto_check: true,
    last_check: null,
    phase: { kind: "idle" },
    available: null,
    skipped_version: null,
    snoozed: false,
    updated_to: null,
    previous: null,
    went_back_to: null,
    go_back_error: null,
    ...over,
  };
}

const failed = (message: string) => ({ kind: "install_failed", message }) as const;

const offered = { version: "0.3.0", notes: "", pub_date: null };

describe("the sentence after a failed install", () => {
  it("says nothing about the version when the update that failed was for that version", () => {
    // The update was to 0.3.0 and 0.3.0 is what runs: "still on 0.3.0" reads as if the update
    // never reached this PC (#60).
    expect(installFailedSentence("Access to the path is denied.", "0.3.0", "0.3.0")).toBe(
      "Access to the path is denied.",
    );
  });

  it("names the version that is installed when it is another one", () => {
    expect(installFailedSentence("The installer stopped early.", "0.2.1", "0.3.0")).toBe(
      "The installer stopped early. canvas-rgb is still on 0.2.1.",
    );
  });

  it("treats a v-prefixed version as the same version", () => {
    expect(installFailedSentence("It did not finish.", "0.3.0", "v0.3.0")).toBe("It did not finish.");
  });

  it("names the version when nothing is known about the update that failed", () => {
    expect(installFailedSentence("It did not finish.", "0.2.1", null)).toBe(
      "It did not finish. canvas-rgb is still on 0.2.1.",
    );
  });

  it("keeps the plain sentence when the message is not one a person can read", () => {
    expect(installFailedSentence("exit code 10", "0.3.0", "0.3.0")).toBe(
      "The installer stopped before it finished.",
    );
  });
});

describe("the state line after a failed install", () => {
  it("does not say the failed version is still the one running", () => {
    const u = state({
      phase: failed("Access to the path 'hidapi-hotplug.dll' is denied."),
      available: { version: "0.3.0", notes: "", pub_date: null },
    });
    expect(stateLine(u)).toBe("Access to the path 'hidapi-hotplug.dll' is denied.");
  });

  it("says which version is installed when the failed update was for another one", () => {
    const u = state({
      current_version: "0.2.1",
      phase: failed("The installer stopped early."),
      available: { version: "0.3.0", notes: "", pub_date: null },
    });
    expect(stateLine(u)).toBe("The installer stopped early. canvas-rgb is still on 0.2.1.");
  });
});

describe("the state line on a failed check", () => {
  it("names the cause and the next step for each reason", () => {
    expect(stateLine(state({ phase: { kind: "check_failed", reason: "offline" } }))).toBe(
      "Could not check for updates: no connection. Check your connection, then try again.",
    );
    expect(stateLine(state({ phase: { kind: "check_failed", reason: "rate_limited" } }))).toBe(
      "Could not check for updates: GitHub is limiting requests. Wait a few minutes, then try again.",
    );
    expect(stateLine(state({ phase: { kind: "check_failed", reason: "other" } }))).toBe(
      "Could not check for updates. Try again in a few minutes.",
    );
  });

  it("says what to do after the download failed its check", () => {
    const u = state({ phase: { kind: "verify_failed" }, available: offered });
    expect(stateLine(u)).toBe(
      "The download failed its check and was deleted. Nothing was installed. Try again starts a new download.",
    );
  });
});

describe("a snoozed update", () => {
  it("says it is snoozed, and for how long, instead of reading as plainly available", () => {
    const u = state({ phase: { kind: "available" }, available: offered, snoozed: true });
    expect(stateLine(u)).toBe("0.3.0 is available. Snoozed until the next check, within a day.");
  });
});

describe("the Windows permission sentence", () => {
  it("is said once: the state line does not repeat what the paragraph under it says", () => {
    const line = stateLine(state({ phase: { kind: "waiting_for_uac" }, available: offered }));
    expect(line).toBe("Waiting for your permission.");
    expect(uacLine("0.3.0")).toContain("Windows will ask for permission to install 0.3.0.");
    expect(line).not.toContain("Windows will ask");
  });
});

describe("the bar under the key", () => {
  it("is indeterminate while the download is checked, Windows waits, or it installs", () => {
    for (const kind of ["verifying", "waiting_for_uac", "installing"] as const) {
      expect(slotFill(state({ phase: { kind } }))).toBeNull();
    }
  });

  it("is indeterminate when a download has no length, and a fraction when it has", () => {
    expect(slotFill(state({ phase: { kind: "downloading", downloaded: 4, total: 10 } }))).toBe(0.4);
    expect(slotFill(state({ phase: { kind: "downloading", downloaded: 4, total: null } }))).toBeNull();
  });
});

describe("the download key", () => {
  it("prints no percent: the bar under it carries the one number", () => {
    const u = state({ phase: { kind: "downloading", downloaded: 4, total: 10 } });
    expect(downloadingLabel(u)).toBe("Downloading");
    expect(slotFill(u)).toBe(0.4);
  });

  it("names the megabytes when the length is unknown, since the bar has no number then", () => {
    const u = state({ phase: { kind: "downloading", downloaded: 4.2 * 1024 * 1024, total: null } });
    expect(downloadingLabel(u)).toBe("Downloading 4.2 MB");
  });
});
