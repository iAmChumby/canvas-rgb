import { ButtonLink } from "@editor/components/Button";
import anticheatData from "../../content/anticheat.json";
import { hasAnticheatEntries } from "../lib/anticheat.mjs";
import { CopyButton } from "./CopyButton";

const PAWNIO = "https://github.com/namazso/PawnIO";
const REPO = "https://github.com/iAmChumby/canvas-rgb";
const BASE = process.env.NEXT_PUBLIC_BASE_PATH ?? "";
const SHOW_ANTICHEAT = hasAnticheatEntries(anticheatData);
const SETUP = "canvas-rgb-setup-0.27.2.exe";
const VERSION = SETUP.slice("canvas-rgb-setup-".length, -".exe".length);
// Tie the Download button to the same release whose file name and SHA-256 sit beside it.
const DOWNLOAD = `${REPO}/releases/download/v${VERSION}/${SETUP}`;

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
const CHECK = `Get-FileHash .\\${SETUP}`;

// Building from source. A .cmd wrapper, so no PowerShell command line is shown or copied: that
// is the shape of a ClickFix attack, and ad blockers warn about it (#79).
const SOURCE = `git clone ${REPO}
cd canvas-rgb
npm --prefix app/web ci
installer\\setup.cmd -WhatIf
installer\\setup.cmd`;

export function Install() {
  return (
    <section className="site-section" id="install">
      <div className="site-section-head">
        <h2 className="site-h2">Install</h2>
      </div>
      <div className="site-install-download">
        <ButtonLink href={DOWNLOAD} variant="primary">
          Download
        </ButtonLink>
        <span className="site-install-file fig">{SETUP}</span>
      </div>

      <h3 className="site-install-sub">Check the file</h3>
      <div className="site-install">
        <div className="site-code">
          <pre>
            <code>{CHECK}</code>
          </pre>
          <div className="site-code-actions">
            <CopyButton text={CHECK} />
          </div>
          <p className="site-code-label">Expected SHA-256</p>
          <pre className="site-code-hash">
            <code>{SHA256}</code>
          </pre>
        </div>
        <div className="site-install-notes">
          <p className="site-note">
            Windows 11 only. The setup file is not signed yet, so Windows warns about it. In &quot;Windows
            protected your PC&quot;, choose More info, then Run anyway. If Windows Smart App
            Control is on, it blocks unsigned apps and offers no way past. Check the SHA-256
            on this page before you run the file.
          </p>
          <p className="site-note">
            All 64 characters have to match, whatever the case: Get-FileHash prints the hash
            in capitals.{" "}
            <a className="site-readout-link" href={`${BASE}/code-signing`}>
              Code signing policy
            </a>
            .
            {SHOW_ANTICHEAT && (
              <>
                {" "}
                <a className="site-readout-link" href={`${BASE}/anticheat`}>
                  Anticheat checks
                </a>
                .
              </>
            )}
          </p>
        </div>
      </div>

      <h3 className="site-install-sub">Build from source</h3>
      <div className="site-install">
        <div className="site-code">
          <pre>
            <code>{SOURCE}</code>
          </pre>
          <div className="site-code-actions">
            <CopyButton text={SOURCE} />
          </div>
        </div>
        <div className="site-install-notes">
          <p className="site-note">
            You need Rust and Node.js first. One admin prompt. OpenRGB gets downloaded and its SHA-256 checked before anything
            runs.
          </p>
          <p className="site-note">
            Fan control needs the{" "}
            <a className="site-readout-link" href={PAWNIO}>
              PawnIO
            </a>{" "}
            driver. Grab it separately.
          </p>
        </div>
      </div>
    </section>
  );
}
