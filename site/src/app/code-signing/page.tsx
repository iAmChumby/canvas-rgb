import type { Metadata } from "next";
import { Header } from "../../components/Header";
import { Footer } from "../../components/Footer";

const REPO = "https://github.com/iAmChumby/canvas-rgb";
const BASE = process.env.NEXT_PUBLIC_BASE_PATH ?? "";
const OWNER = "https://github.com/iAmChumby";

export const metadata: Metadata = {
  title: "Code signing policy — canvas-rgb",
  description:
    "How canvas-rgb releases are built, verified, and approved, who holds each role, and what leaves the PC.",
};

const ROLES = [
  {
    role: "Authors",
    members: "iAmChumby",
    note: "Can change the source code in the repository.",
  },
  {
    role: "Reviewers",
    members: "iAmChumby",
    note: "Reviews every change proposed by someone else before it is merged.",
  },
  {
    role: "Approvers",
    members: "iAmChumby",
    note: "Once signing starts, approves each release by hand before it is signed.",
  },
];

export default function CodeSigningPage() {
  return (
    <>
      <Header home={false} />
      <main className="site-main site-doc-main">
        <section className="site-section">
          <div className="site-section-head">
            <h1 className="site-h1">Code signing policy</h1>
            <p className="site-sub">
              The setup file is not signed yet, so Windows warns about it. In &quot;Windows
              protected your PC&quot;, choose More info, then Run anyway. If Windows Smart App
              Control is on, it blocks unsigned apps and offers no way past. Check the SHA-256 on
              the{" "}
              <a className="site-readout-link" href={`${BASE}/#install`}>
                Install section
              </a>{" "}
              before you run the file.
            </p>
          </div>

          <div className="site-prose">
            <h2 className="site-h2">Current status</h2>
            <p>
              Release installers are not signed with a Windows code signing certificate yet. The
              site prints the 64-character SHA-256 hash read directly from each release&apos;s{" "}
              <code>.sha256</code> file so you can check your download with{" "}
              <code>Get-FileHash</code>.
            </p>
            <p>
              In-app updates are separately verified with the project&apos;s own update signature
              key so an installed copy refuses tampered or older update files.
            </p>

            <h2 className="site-h2">Roles</h2>
            <p>
              One person holds every role in the{" "}
              <a className="site-readout-link" href={REPO}>
                repository on GitHub
              </a>
              .
            </p>
            <div className="site-table-wrap">
              <table className="site-table site-table-stack">
                <thead>
                  <tr>
                    <th scope="col">Role</th>
                    <th scope="col">Members</th>
                    <th scope="col">Responsibility</th>
                  </tr>
                </thead>
                <tbody>
                  {ROLES.map((row) => (
                    <tr key={row.role}>
                      <th scope="row">{row.role}</th>
                      <td data-label="Members">
                        <a className="site-readout-link" href={OWNER}>
                          {row.members}
                        </a>
                      </td>
                      <td data-label="Responsibility">{row.note}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>

            <h2 className="site-h2">Build and release controls</h2>
            <ul className="site-list">
              <li>
                <strong>Source and builds:</strong> Releases are built from the public source code
                and workflow files on GitHub-hosted runners.
              </li>
              <li>
                <strong>System changes and uninstall:</strong> Setup asks for administrator
                permission and explains what it installs. The uninstaller hands fans back to BIOS
                control before removing files.
              </li>
            </ul>

            <h2 className="site-h2">Once signing starts</h2>
            <ul className="site-list">
              <li>
                <strong>Manual approval:</strong> A person approves each release before it is
                signed. No release is signed by a program alone.
              </li>
              <li>
                <strong>Two-factor login:</strong> Every account that can change the code or approve
                a signature uses it.
              </li>
              <li>
                <strong>Own code only:</strong> Only programs built from this repository are signed.
                OpenRGB, PawnIO and Windows components keep their own publishers.
              </li>
            </ul>

            <h2 className="site-h2">Privacy policy</h2>
            <p>
              canvas-rgb has no telemetry, analytics, usage reporting, or crash uploader. When
              automatic update checking is on (the default), it sends an unauthenticated request to{" "}
              <code>github.com</code> about once every 24 hours; you can turn that off in Settings
              &rarr; Updates. When you choose to install an update, it downloads the installer from
              GitHub and verifies the update signature.
            </p>
            <p>
              During setup, the installer downloads one pinned OpenRGB archive from{" "}
              <code>codeberg.org</code> and checks its SHA-256 before extracting it. Fan control
              uses{" "}
              <a className="site-readout-link" href="https://github.com/namazso/PawnIO">
                PawnIO
              </a>
              , which is not bundled and is downloaded separately by the user. Those upstream
              projects have their own repositories and policies.
            </p>
            <p>
              The full source-level audit lives in{" "}
              <a className="site-readout-link" href={`${REPO}/blob/main/docs/privacy.md`}>
                docs/privacy.md
              </a>
              .
            </p>

            <h2 className="site-h2">Reporting a security issue</h2>
            <p>
              Report security problems privately through GitHub&apos;s Security tab as described in{" "}
              <a className="site-readout-link" href={`${REPO}/blob/main/SECURITY.md`}>
                SECURITY.md
              </a>
              .
            </p>
          </div>
        </section>
      </main>
      <Footer />
    </>
  );
}
