// One hidden browser at a time on this PC, at low priority: every picture and layout tool takes a
// turn before it opens Edge. The turn is a named pipe, so it frees itself when the holder ends,
// however it ends. GitHub's machines run one job each and skip it.
import net from "node:net";
import os from "node:os";

/** Waits for the turn; gives back what ends it early, for a tool that opens one browser after another. */
export async function browserTurn() {
  if (process.env.CI || process.platform !== "win32") return () => {};
  // Edge inherits this, so the person's own programs always come first.
  os.setPriority(os.constants.priority.PRIORITY_LOW);
  for (let said = false; ; said = true) {
    const got = await new Promise((resolve) => {
      const pipe = net.createServer();
      pipe.once("error", () => resolve(false));
      pipe.listen("\\\\.\\pipe\\canvas-rgb-browser-turn", () => { pipe.unref(); resolve(pipe); });
    });
    if (got) return () => got.close();
    if (!said) console.error("waiting for another browser run on this PC to finish...");
    await new Promise((resolve) => setTimeout(resolve, 500));
  }
}

/** Tabs open at once: few on a person's PC. */
export const TABS = process.env.CI ? Math.min(12, os.availableParallelism() * 2) : 3;
