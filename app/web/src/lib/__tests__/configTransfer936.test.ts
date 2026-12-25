import { describe, expect, it } from "vitest";
import { localDateStamp } from "@/lib/config-transfer";

// #936 A-267: the exported backup is named with the local date, not the universal one. The
// expectations near midnight are spelled out per zone, and this file is run once with
// TZ=America/New_York (behind UTC) and once with TZ=Pacific/Kiritimati (ahead of UTC, +14)
// to prove both sides; with neither set, the stamp is checked against Intl's own local date.

/** Intl's local YYYY-MM-DD for an instant: the independent shape of the same claim. */
function intlLocal(iso: string): string {
  return new Intl.DateTimeFormat("en-CA", { timeZone: process.env.TZ }).format(new Date(iso));
}

describe("the export filename's date (#936 A-267)", () => {
  it("pads the month and day", () => {
    expect(localDateStamp(new Date(2026, 0, 5, 12, 0))).toBe("2026-01-05");
  });

  it("is the local date near midnight, not the UTC date", () => {
    // 02:30 UTC on the 15th is still the 14th in New York; 16:30 on the 15th in Kiritimati.
    const early = "2026-01-15T02:30:00.000Z";
    // 11:30 UTC on the 15th is the 16th in Kiritimati; 06:30 on the 15th in New York.
    const late = "2026-01-15T11:30:00.000Z";
    const tz = process.env.TZ ?? "";
    if (tz === "America/New_York") {
      expect(localDateStamp(new Date(early))).toBe("2026-01-14");
      expect(localDateStamp(new Date(late))).toBe("2026-01-15");
    } else if (tz === "Pacific/Kiritimati") {
      expect(localDateStamp(new Date(early))).toBe("2026-01-15");
      expect(localDateStamp(new Date(late))).toBe("2026-01-16");
    } else {
      expect(localDateStamp(new Date(early))).toBe(intlLocal(early));
      expect(localDateStamp(new Date(late))).toBe(intlLocal(late));
    }
  });
});
