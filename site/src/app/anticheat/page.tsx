import type { Metadata } from "next";
import anticheatData from "../../../content/anticheat.json";
import { Header } from "../../components/Header";
import { Footer } from "../../components/Footer";
import { formatAnticheatRows, validateAnticheatEntries } from "../../lib/anticheat.mjs";

const REPO = "https://github.com/iAmChumby/canvas-rgb";

export const metadata: Metadata = {
  title: "Games checked for anticheat trouble — canvas-rgb",
  description:
    "A dated list of games checked with canvas-rgb running on one PC. A game not listed was not checked.",
};

export default function AnticheatPage() {
  const rows = formatAnticheatRows(validateAnticheatEntries(anticheatData));

  return (
    <>
      <Header home={false} />
      <main className="site-main site-doc-main">
        <section className="site-section">
          <div className="site-section-head">
            <h1 className="site-h1">Games checked for anticheat trouble</h1>
            <p className="site-sub">
              These games were played with canvas-rgb running on one PC, on the date shown. A game
              not listed was not checked. A later update to the game or its anticheat can change
              the result.
            </p>
            <p className="site-note site-lead-note">
              canvas-rgb uses the PawnIO driver for fans and some lights. It captures the screen or
              audio only while an effect needs it.
            </p>
          </div>

          {rows.length === 0 ? (
            <div className="site-empty">
              <p className="site-empty-title">No game has been checked yet.</p>
              <p className="site-note">
                Only games checked with exact versions and dates appear here.
              </p>
            </div>
          ) : (
            <div className="site-table-wrap">
              <table className="site-table site-table-stack">
                <thead>
                  <tr>
                    <th scope="col">Game</th>
                    <th scope="col">Anticheat</th>
                    <th scope="col">Checked</th>
                    <th scope="col">Versions</th>
                    <th scope="col">Running</th>
                    <th scope="col">Result</th>
                  </tr>
                </thead>
                <tbody>
                  {rows.map((row) => (
                    <tr key={row.game}>
                      <th scope="row">{row.game}</th>
                      <td data-label="Anticheat">{row.anticheat}</td>
                      <td data-label="Checked" className="fig site-date">
                        {row.checked}
                      </td>
                      <td data-label="Versions" className="fig">
                        canvas-rgb {row.canvas} · PawnIO {row.pawnio} · OpenRGB {row.openrgb}
                      </td>
                      <td data-label="Running">{row.running}</td>
                      <td data-label="Result">{row.result}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}

          <div className="site-prose site-prose-after">
            <h2 className="site-h2">How a game gets added</h2>
            <p>
              A game is added only after a normal online session with canvas-rgb and fan control
              active. The versions are the ones installed on that day. The result says up to which
              day the player had seen no warning, kick or ban. Reports from other PCs are not
              added. See{" "}
              <a className="site-readout-link" href={`${REPO}/blob/main/docs/releasing.md`}>
                docs/releasing.md
              </a>{" "}
              for the entry format.
            </p>
          </div>
        </section>
      </main>
      <Footer />
    </>
  );
}
