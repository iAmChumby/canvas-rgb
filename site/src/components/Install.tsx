import { CopyButton } from "./CopyButton";
import { CheckInstaller } from "./front/CheckInstaller";

const REPO = "https://github.com/iAmChumby/canvas-rgb";
const BASE = process.env.NEXT_PUBLIC_BASE_PATH ?? "";
// Keep this exact filename pattern: tools/set-version.ps1, next.config.ts and setup-sha.mjs read it.
export const SETUP = "canvas-rgb-setup-0.25.3.exe";
export const VERSION = SETUP.slice("canvas-rgb-setup-".length, -".exe".length);
// Tie the Download button to the same release whose file name and SHA-256 sit beside it.
export const DOWNLOAD = `${REPO}/releases/download/v${VERSION}/${SETUP}`;

// The installer's SHA-256, read from the release's own .sha256 asset when the site is built
// (site/scripts/setup-sha.mjs). It is not written here, so the page cannot show a hash the
// release does not carry.
const SHA256 = process.env.NEXT_PUBLIC_SETUP_SHA256;
if (!SHA256) {
  throw new Error("the installer's SHA-256 is missing: the site was built without setup-sha.");
}

// The check a visitor runs on the file they downloaded. The Copy button copies this line and
// nothing else: the hash is not a command, and pasting it after the command is an error in
// PowerShell.
export const CHECK = `Get-FileHash .\\${SETUP}`;

// Kept here so code-signing.test.mjs verifies the policy link and warning copy against the
// installer component directly.
export const SIGNING_NOTE =
  'The setup file is not signed yet, so Windows warns about it. In "Windows protected your PC", choose More info, then Run anyway. If Windows Smart App Control is on, it blocks unsigned apps and offers no way past. Check the SHA-256 on this page before you run the file.';
export const SIGNING_LINK = `${BASE}/code-signing`;

export function Install() {
  return (
    <>
      <div className="fp-below">
        <p>
          Free and open source, for Windows 11. The installer is unsigned, so Windows shows a warning
          the first time.
        </p>
        <div id="install" className="fp-row">
          <a className="fp-btn go" href={DOWNLOAD}>
            {`Download ${VERSION}`}
          </a>
          <a className="fp-btn" href={REPO}>
            Source
          </a>
        </div>
      </div>
      <CheckInstaller
        command={CHECK}
        sha256={SHA256!}
        signingNote={SIGNING_NOTE}
        signingLink={SIGNING_LINK}
        copyButton={<CopyButton text={CHECK} />}
      />
      {/* Code signing policy: /code-signing */}
    </>
  );
}
