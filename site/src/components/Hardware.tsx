import { FAN_BOARDS, OWNER_FAN_BOARD, type FanBoard } from "@editor/lib/fanBoards";
import { SUPPORTED_DEVICES } from "@editor/lib/supportedDevices";

function baseNamesByVid(vid: string): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const device of SUPPORTED_DEVICES) {
    if (device.vid !== vid) continue;
    const base = device.name.replace(/\s*\([^)]*\)\s*$/, "");
    if (!seen.has(base)) {
      seen.add(base);
      out.push(base);
    }
  }
  return out;
}

function requiredNameByVid(vid: string): string {
  const name = baseNamesByVid(vid)[0];
  if (!name) {
    throw new Error(`No supported device found for VID ${vid} in SUPPORTED_DEVICES.`);
  }
  return name;
}

const KEYBOARD = requiredNameByVid("3151").replace(/^ROYUAN\s+/i, "");
const DISPLAY = requiredNameByVid("1B80");
const MOUSE = requiredNameByVid("1D57");
const CONTROLLER = requiredNameByVid("2DC8");

const OTHER_FAN_BOARDS: readonly FanBoard[] = [...FAN_BOARDS]
  .filter((b) => !(b.name === OWNER_FAN_BOARD.name && b.code === OWNER_FAN_BOARD.code))
  .sort((a, b) => a.name.localeCompare(b.name, "en") || a.code.localeCompare(b.code, "en"));

export function Hardware() {
  return (
    <section className="site-section" id="hardware">
      <div className="site-section-head">
        <h2 className="site-h2">What it works with</h2>
      </div>
      <div className="site-hardware">
        <p>
          <strong>Lights:</strong> what OpenRGB supports.
        </p>
        <p>
          <strong>Keyboard:</strong> {KEYBOARD}.
        </p>
        <p>
          <strong>Display:</strong> {DISPLAY}.
        </p>
        <p>
          <strong>Mouse:</strong> {MOUSE}, over its 2.4G receiver.
        </p>
        <p>
          <strong>Controller:</strong> {CONTROLLER}. Its settings need the receiver or a cable.
          Over Bluetooth you see its buttons and battery.
        </p>
        <p>
          <strong>Fan control:</strong> MSI {OWNER_FAN_BOARD.name}. {OTHER_FAN_BOARDS.length} more
          MSI boards after a test in the app.
        </p>
        <details className="site-hardware-details">
          <summary className="site-hardware-summary">
            See the {OTHER_FAN_BOARDS.length} boards
          </summary>
          <ul className="site-hardware-boards">
            {OTHER_FAN_BOARDS.map((board) => (
              <li key={`${board.name}-${board.code}`}>
                <span className="site-hardware-board-name">{board.name}</span>{" "}
                <span className="site-hardware-board-code">{board.code}</span>
              </li>
            ))}
          </ul>
        </details>
        <p>
          <strong>Other boards:</strong> speeds and temperatures where readable.
        </p>
        <p>
          <strong>Temperatures:</strong> AMD and Intel processors, NVIDIA graphics. Intel has not
          been tried on a Windows PC yet.
        </p>
        <p>Windows 11 only.</p>
      </div>
    </section>
  );
}
