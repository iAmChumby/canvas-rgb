// The one pre-filled Report issue URL (#575, R7, P1). One string drives the preview, Copy report
// and the link; the link opens only on the person's click. The cap is on the WHOLE encoded URL,
// measured in encoded characters, because GitHub counts the address it receives.

import type { AboutReport } from "@/proto/AboutReport";
import type { UnknownDevice } from "@/proto/UnknownDevice";
import { scrubDeviceIds } from "@/lib/errors";

/** Total encoded URL budget, measured against GitHub's 414 boundary. */
export const REPORT_URL_MAX = 6000;

const ISSUE_NEW = "https://github.com/iAmChumby/canvas-rgb/issues/new";
const TEMPLATE = "bug_report.yml";
const DEVICE_REQUEST_TEMPLATE = "device_support.yml";

const SHORTENED_WORDS = {
  "other-rgb-apps": "the other RGB programs",
  "what-happened": "what happened",
  windows: "the Windows version",
  version: "the version",
};

export interface ReportPrefill {
  /** The exact address the button opens. */
  url: string;
  /** The exact `what-happened` text carried by that address, shown in the preview. */
  whatHappened: string;
  /** True when the hardware field was dropped to fit the budget. */
  droppedHardware: boolean;
  /** True when the check results were cut or left out to fit the budget. */
  shortenedChecks: boolean;
  /** Everything that was cut or left out, in words for the person. */
  shortened: string[];
  /** True when `what-happened` was cut to fit the budget. */
  truncated: boolean;
  /** The full text to copy when the URL could not carry all of it. */
  clipboardText: string;
}

/** A lone surrogate would make `encodeURIComponent` throw; replace it before measuring. */
function safeText(value: string): string {
  let out = "";
  for (const ch of value) {
    try {
      encodeURIComponent(ch);
      out += ch;
    } catch {
      out += "\uFFFD";
    }
  }
  return out;
}

/** Encoded length of one value as the URL will carry it. */
function encodedLength(value: string): number {
  return encodeURIComponent(value).length;
}

/** Cuts on code-point boundaries, not UTF-16 units, so an emoji is never split in half. */
function cutToEncoded(value: string, budget: number): string {
  let out = "";
  let used = 0;
  for (const ch of value) {
    const width = encodedLength(ch);
    if (used + width > budget) break;
    out += ch;
    used += width;
  }
  return out;
}

/**
 * Builds the pre-filled address. `errorTitle` must be a daemon or tray message that was scrubbed
 * before it reached the editor; a local `Error` detail is never passed here (R6). The builder
 * never throws and the returned address is never over `REPORT_URL_MAX` (P1).
 */
export function buildReportUrl(
  report: AboutReport,
  errorTitle?: string | null,
  checksText?: string | null,
): ReportPrefill {
  const checks = checksText ? safeText(scrubDeviceIds(checksText)) : "";
  const what = errorTitle ? `Error shown: ${safeText(scrubDeviceIds(errorTitle))}\n\n` : "";
  const fields: Record<string, string> = {
    template: TEMPLATE,
    version: safeText(report.version ?? ""),
    windows: safeText(report.windows ?? ""),
    hardware: safeText(report.hardware ?? ""),
    "other-rgb-apps": safeText(report.other_rgb_apps ?? ""),
    "what-happened": what,
    ...(checks ? { checks } : {}),
  };
  const fullClipboard = `${what}\n\nVersion: ${fields.version}\nWindows: ${fields.windows}\nHardware: ${fields.hardware}\nOther RGB apps: ${fields["other-rgb-apps"]}${checks ? `\n\nChecks run by canvas-rgb:\n${checks}` : ""}`;

  const assemble = (): string => {
    const query = Object.entries(fields)
      .map(([key, value]) => `${encodeURIComponent(key)}=${encodeURIComponent(value)}`)
      .join("&");
    return `${ISSUE_NEW}?${query}`;
  };

  let droppedHardware = false;
  let truncated = false;
  if (assemble().length > REPORT_URL_MAX) {
    delete fields.hardware;
    droppedHardware = true;
  }
  let shortenedChecks = false;
  const shortened = droppedHardware ? ["the hardware list (left out)"] : [];
  if (checks && assemble().length > REPORT_URL_MAX) {
    const marker = " (shortened)";
    const room = REPORT_URL_MAX - (assemble().length - encodedLength(checks)) - encodedLength(marker);
    if (room > 0) fields.checks = cutToEncoded(checks, room) + marker;
    else delete fields.checks;
    shortenedChecks = true;
    shortened.push("the check results");
  }
  // Cut the optional detail first, then the error text, then the two short facts if an unusual
  // daemon report still does not fit. Each cut is measured on the encoded address.
  for (const key of ["other-rgb-apps", "what-happened", "windows", "version"] as const) {
    if (assemble().length <= REPORT_URL_MAX) break;
    const current = fields[key] ?? "";
    const marker = key === "what-happened" ? " (truncated)" : "";
    const overhead = assemble().length - encodedLength(current);
    const room = Math.max(0, REPORT_URL_MAX - overhead - encodedLength(marker));
    fields[key] = cutToEncoded(current, room) + marker;
    if (key === "what-happened") truncated = true;
    shortened.push(SHORTENED_WORDS[key]);
  }

  return {
    url: assemble(),
    whatHappened: fields["what-happened"] ?? "",
    droppedHardware,
    shortenedChecks,
    shortened,
    truncated,
    clipboardText: fullClipboard,
  };
}

export interface DeviceRequestEdits {
  device?: string;
  vendor?: string;
  /** The single editable block holding VID:PID, OpenRGB status, LEDs/zones, and extra details. */
  details?: string;
}

function hex4(value: number): string {
  return (value & 0xffff).toString(16).toUpperCase().padStart(4, "0");
}

function openRgbAnswer(inOpenRgb?: boolean | null): string {
  if (inOpenRgb === true) return "Yes, but it is listed as partial or not working in OpenRGB";
  if (inOpenRgb === false) return "No, OpenRGB does not list it";
  return "I have not checked";
}

const VID_PID_PREFIX = "USB VID:PID:";
const OPENRGB_PREFIX = "Does OpenRGB support it?";
const LEDS_PREFIX = "LED count and zones:";

/**
 * Default editable request body built strictly from the non-identifying fields of an
 * `UnknownDevice`. Holds everything posted besides Device name and Maker, exactly as sent.
 * Never reads serial numbers, device paths, or container ids.
 */
export function defaultDeviceRequestDetails(device: UnknownDevice): string {
  const busLabel = { usb: "USB", bluetooth: "Bluetooth", unknown: "not known" }[device.bus];
  const vidPid = `VID_${hex4(device.vid)}&PID_${hex4(device.pid)}`;
  const ifaces = device.interfaces
    .map((i) => `if=${i.interface} usage_page=0x${hex4(i.usage_page)} usage=0x${hex4(i.usage)}`)
    .join(", ");
  return [
    `${VID_PID_PREFIX} ${vidPid}`,
    `${OPENRGB_PREFIX} ${openRgbAnswer(device.in_openrgb)}`,
    `${LEDS_PREFIX} unknown`,
    "",
    `Connection: ${busLabel}`,
    `Release: 0x${hex4(device.release)}`,
    `Interfaces: ${ifaces || "none"}`,
  ].join("\n");
}

function parseDeviceRequestDetails(details: string): {
  vidPid: string;
  openrgb: string;
  ledsZones: string;
  notes: string;
} {
  let vidPid = "";
  let openrgb = "";
  let ledsZones = "";
  const noteLines: string[] = [];

  for (const line of details.split(/\r?\n/)) {
    if (line.startsWith(VID_PID_PREFIX)) {
      vidPid = line.slice(VID_PID_PREFIX.length).trim();
    } else if (line.startsWith(OPENRGB_PREFIX)) {
      openrgb = line.slice(OPENRGB_PREFIX.length).trim();
    } else if (line.startsWith(LEDS_PREFIX)) {
      ledsZones = line.slice(LEDS_PREFIX.length).trim();
    } else {
      noteLines.push(line);
    }
  }

  return {
    vidPid,
    openrgb,
    ledsZones,
    notes: noteLines.join("\n").trim(),
  };
}

/**
 * Builds the pre-filled `device_support.yml` URL for one unsupported HID device (#1162).
 * Reuses the same `REPORT_URL_MAX` cap and encoding helpers as `buildReportUrl`.
 * Only the fields explicitly present in the inputs enter the address or clipboard text:
 * anything the person deletes from the editable details box is omitted.
 */
export function buildDeviceRequestUrl(
  device: UnknownDevice,
  edits?: DeviceRequestEdits,
): ReportPrefill {
  const product = safeText(scrubDeviceIds(edits?.device ?? device.product));
  const vendor = edits?.vendor ? safeText(scrubDeviceIds(edits.vendor.trim())) : "";
  const rawDetails = edits?.details ?? defaultDeviceRequestDetails(device);
  const parsed = parseDeviceRequestDetails(rawDetails);
  const vidPid = safeText(scrubDeviceIds(parsed.vidPid));
  const openrgb = safeText(scrubDeviceIds(parsed.openrgb));
  const ledsZones = safeText(scrubDeviceIds(parsed.ledsZones));
  const notes = safeText(scrubDeviceIds(parsed.notes));

  const fields: Record<string, string> = {
    template: DEVICE_REQUEST_TEMPLATE,
    ...(product ? { device: product } : {}),
    ...(vendor ? { vendor } : {}),
    ...(vidPid ? { "vid-pid": vidPid } : {}),
    ...(openrgb ? { openrgb } : {}),
    ...(ledsZones ? { "leds-zones": ledsZones } : {}),
    ...(notes ? { notes } : {}),
  };

  const detailsForClipboard = safeText(scrubDeviceIds(rawDetails));
  const fullClipboard = [
    ...(product ? [`Device name: ${product}`] : []),
    ...(vendor ? [`Maker: ${vendor}`] : []),
    ...(detailsForClipboard ? ["", detailsForClipboard] : []),
  ]
    .join("\n")
    .trim();

  const assemble = (): string => {
    const query = Object.entries(fields)
      .map(([key, value]) => `${encodeURIComponent(key)}=${encodeURIComponent(value)}`)
      .join("&");
    return `${ISSUE_NEW}?${query}`;
  };

  const shortened: string[] = [];
  let truncated = false;
  for (const key of ["notes", "device", "vendor", "vid-pid", "openrgb", "leds-zones"] as const) {
    if (assemble().length <= REPORT_URL_MAX) break;
    const current = fields[key];
    if (!current) continue;
    const marker = " (shortened)";
    const overhead = assemble().length - encodedLength(current);
    const room = Math.max(0, REPORT_URL_MAX - overhead - encodedLength(marker));
    fields[key] = cutToEncoded(current, room) + marker;
    shortened.push(
      key === "notes"
        ? "the request details"
        : key === "device"
          ? "the device name"
          : key === "vendor"
            ? "the maker"
            : key,
    );
    truncated = true;
  }

  return {
    url: assemble(),
    whatHappened: fields.notes ?? "",
    droppedHardware: false,
    shortenedChecks: false,
    shortened,
    truncated,
    clipboardText: fullClipboard,
  };
}
