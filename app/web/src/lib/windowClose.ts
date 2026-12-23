// The shell's side of closing the installed app's window (#889). The shell holds the close and
// asks; this answers through the one question the shell already asks before a page change
// (`lib/navigationGuard.ts`): with nothing unsaved the answer goes at once, and otherwise the
// page's own Save / Discard / Keep editing prompt decides. Keep editing answers nothing more.
// The names are local, like the diagnostics commands': the tray owns them
// (app/src-tauri/src/close.rs).

import { tauriHost } from "@/lib/host";
import { requestNavigation } from "@/lib/navigationGuard";

const EVT_CLOSE_ASK = "canvas://close-ask";
const CMD_CLOSE_ANSWER = "editor_close_answer";

/** Listens for the shell's close question. Returns an unlisten function. */
export async function listenForWindowClose(): Promise<() => void> {
  const host = tauriHost();
  if (!host) return () => undefined;
  return host.event.listen(EVT_CLOSE_ASK, (e) => {
    const ask = (e.payload as { ask?: unknown } | null)?.ask;
    if (typeof ask !== "number") return;
    // A refused answer leaves the shell's deadline to close the window.
    const answer = (held: boolean) =>
      void host.core.invoke(CMD_CLOSE_ANSWER, { ask, held }).catch(() => undefined);
    const leave = () => {
      // The shell destroys the window, which runs neither `beforeunload` nor `pagehide`: the
      // page's own last calls (a light or a header put back) are made now.
      window.dispatchEvent(new Event("pagehide"));
      answer(false);
    };
    if (!requestNavigation(leave)) answer(true);
  });
}
