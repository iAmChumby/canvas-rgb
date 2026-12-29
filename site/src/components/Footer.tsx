import anticheatData from "../../content/anticheat.json";
import { hasAnticheatEntries } from "../lib/anticheat.mjs";

const REPO = "https://github.com/iAmChumby/canvas-rgb";
const BASE = process.env.NEXT_PUBLIC_BASE_PATH ?? "";
const DOCS = `${BASE}/docs`;
const SHOW_ANTICHEAT = hasAnticheatEntries(anticheatData);

export function Footer() {
  return (
    <footer className="site-footer">
      <div className="site-footer-inner">
        <p>
          Canvas RGB is Apache-2.0.{" "}
          <a href={`${REPO}/blob/main/NOTICE`}>NOTICE</a> lists the code and research it builds
          on.
        </p>
        <p>canvas-rgb is not affiliated with or endorsed by SignalRGB.</p>
        <p>
          <a href={`${BASE}/code-signing`}>Code signing policy</a> ·{" "}
          {SHOW_ANTICHEAT && (
            <>
              <a href={`${BASE}/anticheat`}>Anticheat checks</a> ·{" "}
            </>
          )}
          <a href={`${BASE}/guides`}>Guides</a> ·{" "}
          <a href={DOCS}>Developer docs</a> · Built by Luke.
        </p>
      </div>
    </footer>
  );
}
