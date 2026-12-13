// Writes the editor's bundled release history (#595): every released section of CHANGELOG.md as
// JSON, read by app/web/src/lib/releaseHistory.ts. Run by the web package's prebuild, pretest and
// pretypecheck hooks; the output is a build product and is never committed (like the notices).

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { releasesFromChangelog } from "./release-history.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "../../..");
const changelog = path.join(repo, "CHANGELOG.md");
const output = path.join(here, "..", "src", "lib", "releaseHistory.generated.json");

const releases = releasesFromChangelog(fs.readFileSync(changelog, "utf8"));
if (releases.length === 0) {
  throw new Error(`${changelog} has no released section`);
}
fs.writeFileSync(output, JSON.stringify(releases, null, 2) + "\n");
console.log(`release history: ${releases.length} releases, ${releases[0].version} newest -> ${output}`);
