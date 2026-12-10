// The released sections of CHANGELOG.md, as plain data for the editor (#595).
//
// The update feed carries one version's section, so a person who skips a release never sees
// the ones in between. The editor's build reads the whole changelog instead and bundles every
// released section; the Updates page then picks the ones between the version you came from and
// the one running. This module is the reading half (used by generate-release-history.mjs and its
// test); app/web/src/lib/releaseHistory.ts is the picking half.
//
// A released section is the text under `## [X.Y.Z] - YYYY-MM-DD`, up to the next version
// heading. `## [Unreleased]` is skipped: it names no release. The compare links at the bottom of
// the file belong to no release and are left out, the way tools/make-update-manifest.ps1 reads
// the same tail. The body is kept as written (Markdown), so the page reads it with the same
// reader the feed's notes go through.

/** One released section: its version, its date, and the text under the heading. */
export function releasesFromChangelog(md) {
  const lines = String(md ?? "").replace(/\r\n?/g, "\n").split("\n");

  // The trailing run of link definitions and blank lines is the compare links, not a release.
  let tail = lines.length;
  while (tail > 0 && (lines[tail - 1].trim() === "" || /^ {0,3}\[[^\]]+\]:/.test(lines[tail - 1]))) tail--;

  const releases = [];
  let current = null;
  const finish = () => {
    if (!current) return;
    const body = current.lines.join("\n").trim();
    if (body) releases.push({ version: current.version, date: current.date, body });
    current = null;
  };

  for (let i = 0; i < tail; i++) {
    const line = lines[i];
    const heading = /^ {0,3}##\s+\[([^\]]+)\](?:\s+-\s+(\d{4}-\d{2}-\d{2}))?\s*$/.exec(line);
    if (heading) {
      finish();
      const version = heading[1];
      // Unreleased (and any other label that is not a version) starts no release.
      if (/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(version)) {
        current = { version, date: heading[2] ?? null, lines: [] };
      }
      continue;
    }
    if (current) current.lines.push(line);
  }
  finish();
  return releases;
}
