// The words the update flow uses, in one place. They are the settled words of the update debate
// (.build/debate-update/CONSENSUS.md, "State words"); change them there first.

import type { DotTone } from "@/components/Panel";
import type { UpdateState } from "@/proto/UpdateState";

const MB = 1024 * 1024;

/**
 * What happens while Windows installs: the consequence first (the lights pause, the fans hand
 * back to the board), then the permission itself, then the choice. The state line names the wait
 * and does not repeat the permission sentence (settings-help-B/F2: each fact once on the card).
 */
export function uacLine(version: string): string {
  return `While it installs, canvas-rgb stops for a moment: the lights pause and the fans run on your motherboard's settings. Windows will ask for permission to install ${version}. Choosing No leaves everything as it is.`;
}

/** "09:14" for today, "Oct 28, 09:14" for another day. */
export function fmtChecked(iso: string | null): string {
  if (!iso) return "Never";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "Never";
  const time = d.toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
  if (d.toDateString() === new Date().toDateString()) return time;
  return `${d.toLocaleDateString("en-US", { month: "short", day: "numeric" })}, ${time}`;
}

function mb(bytes: number): string {
  return (bytes / MB).toFixed(1);
}

/** True while the tray is downloading, checking the download, waiting for Windows or installing. */
export function isInstalling(u: UpdateState): boolean {
  const k = u.phase.kind;
  return k === "downloading" || k === "verifying" || k === "waiting_for_uac" || k === "installing";
}

/** True while the tray downloads, checks or starts an earlier version. */
export function isGoingBack(u: UpdateState): boolean {
  return u.phase.kind === "going_back";
}

/** The label of the key that shows going back: an index of GO_BACK_LABELS. */
export const GO_BACK_LABELS = ["Downloading", "Checking download", "Waiting for Windows"];

export function goBackStep(u: UpdateState): number {
  const step = u.phase.kind === "going_back" ? u.phase.step.kind : "downloading";
  return step === "downloading" ? 0 : step === "checking" ? 1 : 2;
}

/** The notice after going back. `left` is the version that is now skipped. */
export function wentBackLine(to: string, left: string | null): string {
  const first = `Went back to canvas-rgb ${to}.`;
  return left ? `${first} ${left} is skipped until a newer release.` : first;
}

/** The same, or the check Update now makes first: it installs the newest release (#902). */
export function isWorking(u: UpdateState): boolean {
  return u.phase.kind === "checking" || isInstalling(u);
}

/** Which Swap label of the Update now key is showing: an index of KEY_LABELS. */
export function keyStep(u: UpdateState): number {
  switch (u.phase.kind) {
    case "checking":
      return 6;
    case "downloading":
      return 1;
    case "verifying":
      return 2;
    case "waiting_for_uac":
      return 3;
    case "installing":
      return 4;
    case "install_failed":
    case "verify_failed":
    case "check_failed":
      // A failure retries: the key says Try again, the same as the failed install (F13).
      return 5;
    default:
      return 0;
  }
}

export const KEY_LABELS = [
  "Update now",
  "Downloading",
  "Checking download",
  "Waiting for Windows",
  "Installing",
  "Try again",
  "Checking",
];

/**
 * The text of the Downloading label. The bar under the key carries the fraction, so the key
 * does not print a second number that can disagree with it (settings-help-B/F1); only an
 * unknown length, where the bar has no number at all, puts the megabytes here.
 */
export function downloadingLabel(u: UpdateState): string {
  const p = u.phase;
  if (p.kind !== "downloading") return KEY_LABELS[1] ?? "";
  if (p.total && p.total > 0) return "Downloading";
  return `Downloading ${mb(p.downloaded)} MB`;
}

/** How full the slot under the key is, 0 to 1, or null when the length is not known. */
export function slotFill(u: UpdateState): number | null {
  const p = u.phase.kind === "going_back" && u.phase.step.kind === "downloading" ? u.phase.step : u.phase;
  switch (p.kind) {
    case "going_back":
      return null;
    case "downloading":
      return p.total && p.total > 0 ? Math.min(1, p.downloaded / p.total) : null;
    case "checking":
    case "verifying":
    case "waiting_for_uac":
    case "installing":
      // These steps have no measure of their own: the bar goes indeterminate instead of
      // reading done while the tray is still working (settings-help-A/F9).
      return null;
    default:
      return 0;
  }
}

/**
 * What the installer said, when it said a sentence a person can read. An exit code, a hex code or
 * a bare word is not one, and gets the plain line instead.
 */
export function installerSentence(message: string): string {
  const m = message.trim();
  const raw = /exit(ed)?\s+(with\s+)?code|0x[0-9a-f]+|error\s*\d+|^\W*\d+\W*$/i.test(m);
  if (m === "" || raw || !/\s/.test(m)) return "The installer stopped before it finished.";
  const cap = m.charAt(0).toUpperCase() + m.slice(1);
  return /[.!?]$/.test(cap) ? cap : `${cap}.`;
}

/**
 * The sentence after an install that did not finish. The version is named only when it is not the
 * version the failed update was for: "canvas-rgb is still on 0.3.0" after an update *to* 0.3.0
 * reads as if the update never reached this PC (#60).
 */
export function installFailedSentence(message: string, current: string, failedFor?: string | null): string {
  const first = installerSentence(message);
  if (!current) return first;
  if (failedFor && sameVersion(failedFor, current)) return first;
  return `${first} canvas-rgb is still on ${current}.`;
}

/** "0.3.0" and "v0.3.0" are the same version. */
function sameVersion(a: string, b: string): boolean {
  const norm = (v: string) => v.trim().replace(/^v/i, "");
  return norm(a) === norm(b);
}

/** The state line of the updates page: what is happening, in the settled words. */
export function stateLine(u: UpdateState): string {
  const v = u.available?.version ?? "";
  const p = u.phase;
  switch (p.kind) {
    case "checking":
      return "Checking for updates";
    case "downloading":
      return p.total && p.total > 0
        ? `Downloading ${v}: ${mb(p.downloaded)} of ${mb(p.total)} MB.`
        : `Downloading ${v}: ${mb(p.downloaded)} MB.`;
    case "verifying":
      return "Checking the download against canvas-rgb's release key.";
    case "verify_failed":
      return "The download failed its check and was deleted. Nothing was installed. Try again starts a new download.";
    case "waiting_for_uac":
      return "Waiting for your permission.";
    case "declined":
      return "Permission declined. Nothing was changed.";
    case "installing":
      return `Installing ${v}.`;
    case "going_back":
      if (p.step.kind === "downloading") {
        const { downloaded, total } = p.step;
        return total && total > 0
          ? `Downloading ${p.version}: ${mb(downloaded)} of ${mb(total)} MB.`
          : `Downloading ${p.version}: ${mb(downloaded)} MB.`;
      }
      return p.step.kind === "checking"
        ? "Checking the download against canvas-rgb's release key."
        : `Going back to canvas-rgb ${p.version}. Windows will ask for permission.`;
    case "check_failed":
      return p.reason === "offline"
        ? "Could not check for updates: no connection. Check your connection, then try again."
        : p.reason === "rate_limited"
          ? "Could not check for updates: GitHub is limiting requests. Wait a few minutes, then try again."
          : "Could not check for updates. Try again in a few minutes.";
    case "install_failed":
      return installFailedSentence(p.message, u.current_version, u.available?.version);
    case "up_to_date":
    case "idle":
    case "available":
    default:
      if (u.available && u.snoozed)
        return `${u.available.version} is available. Snoozed until the next check, within a day.`;
      if (u.available) return `${u.available.version} available.`;
      if (u.updated_to) return `Updated to ${u.updated_to.version}.`;
      return "Up to date.";
  }
}

/**
 * The Updates card's title when no release is on offer. It names the real state, so a failed or
 * running check never reads "Up to date" (settings-help-A/F7).
 */
export function cardTitle(u: UpdateState): string {
  switch (u.phase.kind) {
    case "checking":
      return "Checking for updates";
    case "check_failed":
      return "Update check failed";
    case "verify_failed":
      return "Download check failed";
    case "install_failed":
      return "Install failed";
    case "declined":
      return "Install declined";
    case "downloading":
      return "Downloading";
    case "verifying":
      return "Checking the download";
    case "waiting_for_uac":
      return "Waiting for Windows";
    case "installing":
      return "Installing";
    case "going_back":
      return "Going back";
    default:
      return "Up to date";
  }
}

/** The tone of the dot beside the state line. */
export function stateTone(u: UpdateState): DotTone {
  switch (u.phase.kind) {
    case "check_failed":
    case "verify_failed":
    case "install_failed":
      return "down";
    case "declined":
      return "warn";
    case "checking":
    case "downloading":
    case "verifying":
    case "waiting_for_uac":
    case "installing":
    case "going_back":
      return "work";
    default:
      return u.available ? "work" : "ok";
  }
}

/** True when the available version is the one the person skipped. */
export function isSkipped(u: UpdateState): boolean {
  return u.available !== null && u.skipped_version === u.available.version;
}

/** The short status of the Settings panel: a tone and the words. */
export function settingsStatus(u: UpdateState): { tone: DotTone; text: string } {
  const p = u.phase;
  switch (p.kind) {
    case "checking":
      return { tone: "work", text: "Checking for updates" };
    case "downloading":
      return { tone: "work", text: `Downloading ${u.available?.version ?? ""}` };
    case "verifying":
      return { tone: "work", text: "Checking the download" };
    case "waiting_for_uac":
      return { tone: "work", text: "Waiting for Windows" };
    case "installing":
      return { tone: "work", text: `Installing ${u.available?.version ?? ""}` };
    case "going_back":
      return { tone: "work", text: `Going back to ${p.version}` };
    case "declined":
      return { tone: "warn", text: "Permission declined" };
    case "verify_failed":
      return { tone: "down", text: "The download failed its check" };
    case "install_failed":
      return { tone: "down", text: "The install failed" };
    case "check_failed":
      return {
        tone: "down",
        text:
          p.reason === "offline"
            ? "Check failed: offline"
            : p.reason === "rate_limited"
              ? "Check failed: GitHub rate limit"
              : "Check failed",
      };
    default:
      if (u.available && isSkipped(u)) return { tone: "warn", text: `${u.available.version} skipped` };
      if (u.available && u.snoozed)
        return { tone: "mute", text: `${u.available.version} snoozed until the next check` };
      if (u.available) return { tone: "work", text: `${u.available.version} available` };
      return { tone: "ok", text: "Up to date" };
  }
}
