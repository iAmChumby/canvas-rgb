"use client";

import { useState } from "react";
import { compareInstallerHash } from "../../lib/front/hash-check";

export function CheckInstaller({
  command,
  sha256,
  signingNote,
  signingLink,
  copyButton,
}: {
  command: string;
  sha256: string;
  signingNote: string;
  signingLink: string;
  copyButton: React.ReactNode;
}) {
  const [pasted, setPasted] = useState("");
  const status = compareInstallerHash(pasted, sha256);

  return (
    <details className="fp-check">
      <summary>Check the installer</summary>
      <div className="fp-check-body">
        <p>
          {signingNote}{" "}
          <a href={signingLink}>Code signing policy</a>.
        </p>
        <div className="fp-check-cmd">
          <pre>
            <code>{command}</code>
          </pre>
          {copyButton}
        </div>
        <div className="fp-check-hash">
          <pre>
            <code>{sha256}</code>
          </pre>
        </div>
        <div>
          <label className="fp-check-label" htmlFor="paste-hash">
            Paste what it printed
          </label>
          <input
            id="paste-hash"
            className="fp-check-input"
            type="text"
            autoComplete="off"
            spellCheck={false}
            value={pasted}
            onChange={(e) => setPasted(e.target.value)}
            placeholder={sha256.slice(0, 12) + "..."}
          />
          {status !== "empty" && (
            <p
              className={
                status === "match"
                  ? "fp-check-result ok"
                  : "fp-check-result bad"
              }
              role="status"
            >
              {status === "match"
                ? "Matches."
                : status === "mismatch"
                  ? "Does not match."
                  : "Paste the 64-character hash PowerShell printed."}
            </p>
          )}
        </div>
      </div>
    </details>
  );
}
