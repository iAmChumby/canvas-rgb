// Picks the releases What's new should show (#595): every released version newer than the one
// the person came from, up to the one running, newest first. The released sections are bundled
// at build time from CHANGELOG.md (app/web/scripts/generate-release-history.mjs); this module
// only reads that data and orders it.
//
// Versions are semver, including the experimental feed's `X.Y.Z-dev.N`: a pre-release sorts
// before its release (`0.21.0-dev.2 < 0.21.0`) and numeric parts compare as numbers
// (`0.21.0-dev.2 < 0.21.0-dev.10`).

import bundled from "./releaseHistory.generated.json";

/** One released section of the changelog: the version, its date, and its Markdown body. */
export interface BundledRelease {
  version: string;
  date: string | null;
  body: string;
}

/** One release to draw in What's new, in the shape the panel reads. */
export interface WhatsNewRelease {
  version: string;
  date: string | null;
  notes: string;
}

/** Every released section, newest first as the changelog writes them. */
export const BUNDLED_RELEASES: BundledRelease[] = bundled;

/** A version split the way semver compares it. */
export interface Version {
  major: number;
  minor: number;
  patch: number;
  /** The dot-separated pre-release identifiers, or null for a release. */
  pre: string[] | null;
}

const VERSION = /^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?$/;

/** `X.Y.Z` or `X.Y.Z-pre.release` as parts, or null when the text is not a version. */
export function parseVersion(text: string): Version | null {
  const m = VERSION.exec(text.trim());
  if (!m) return null;
  return {
    major: Number(m[1]),
    minor: Number(m[2]),
    patch: Number(m[3]),
    pre: m[4] ? m[4].split(".") : null,
  };
}

/** Semver's pre-release order: numeric parts as numbers, a release after its pre-releases. */
function comparePre(a: string[] | null, b: string[] | null): number {
  if (a === null && b === null) return 0;
  if (a === null) return 1;
  if (b === null) return -1;
  for (let i = 0; i < Math.max(a.length, b.length); i++) {
    const x = a[i];
    const y = b[i];
    if (x === undefined) return -1;
    if (y === undefined) return 1;
    const nx = /^\d+$/.test(x);
    const ny = /^\d+$/.test(y);
    if (nx && ny) {
      const d = Number(x) - Number(y);
      if (d !== 0) return d;
    } else if (nx) {
      return -1;
    } else if (ny) {
      return 1;
    } else if (x !== y) {
      return x < y ? -1 : 1;
    }
  }
  return 0;
}

/** Negative when `a` is older, positive when newer, 0 when the same. */
export function compareVersions(a: Version, b: Version): number {
  const core = a.major - b.major || a.minor - b.minor || a.patch - b.patch;
  return core !== 0 ? core : comparePre(a.pre, b.pre);
}

/** The same order on two version strings, or null when either is not a version. */
export function compareVersionStrings(a: string, b: string): number | null {
  const x = parseVersion(a);
  const y = parseVersion(b);
  return x && y ? compareVersions(x, y) : null;
}

/**
 * The bundled releases newer than `from` and no newer than `to`, newest first. An unknown or
 * unreadable `from` (no remembered version, an old feed) gives none: the page then shows what it
 * always showed.
 */
export function releasesBetween(
  releases: BundledRelease[],
  from: string | null | undefined,
  to: string | null | undefined,
): BundledRelease[] {
  const low = from ? parseVersion(from) : null;
  const high = to ? parseVersion(to) : null;
  if (!low || !high) return [];
  const inRange = releases
    .map((release) => ({ release, version: parseVersion(release.version) }))
    .filter(
      (entry): entry is { release: BundledRelease; version: Version } =>
        entry.version !== null &&
        compareVersions(entry.version, low) > 0 &&
        compareVersions(entry.version, high) <= 0,
    )
    .sort((a, b) => compareVersions(b.version, a.version));
  const seen = new Set<string>();
  const out: BundledRelease[] = [];
  for (const { release } of inRange) {
    if (seen.has(release.version)) continue;
    seen.add(release.version);
    out.push(release);
  }
  return out;
}

/**
 * What's new for a move from `from` to `to`: the bundled releases in between, plus the feed's
 * notes for `to` itself when the bundled changelog does not have it (an update to a release this
 * build predates, or a dev build).
 */
export function whatsNewReleases(
  from: string | null | undefined,
  to: string | null | undefined,
  releases: BundledRelease[] = BUNDLED_RELEASES,
  feed?: WhatsNewRelease | null,
): WhatsNewRelease[] {
  const list: WhatsNewRelease[] = releasesBetween(releases, from, to).map((r) => ({
    version: r.version,
    date: r.date,
    notes: r.body,
  }));
  const low = from ? parseVersion(from) : null;
  const high = to ? parseVersion(to) : null;
  const feedVersion = feed ? parseVersion(feed.version) : null;
  if (
    feed &&
    feedVersion &&
    low &&
    high &&
    compareVersions(feedVersion, low) > 0 &&
    compareVersions(feedVersion, high) <= 0 &&
    !list.some((r) => r.version === feed.version)
  ) {
    list.push(feed);
    list.sort((a, b) => {
      const x = parseVersion(b.version);
      const y = parseVersion(a.version);
      return x && y ? compareVersions(x, y) : 0;
    });
  }
  return list;
}
