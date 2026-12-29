// One hidden browser at a time on this PC, at low priority: every picture and layout tool takes a
// turn before it opens a browser. The turn is a named pipe, so it frees itself when the holder ends,
// however it ends. GitHub's machines run one job each and skip it.
import { execFileSync } from "node:child_process";
import net from "node:net";
import os from "node:os";

/**
 * Puts this process in a Windows job that holds everything it starts at Below Normal, so the person's
 * own programs come first. A low priority alone does not do it: Edge raises its own processes again
 * (measured: renderers at Normal, graphics at Above Normal). Windows ignores that inside the job, and
 * the job ends with its last process.
 */
function holdPriority() {
  const script = `
$t = Add-Type -PassThru -Namespace CanvasRgb -Name PriorityJob -MemberDefinition @'
[DllImport("kernel32.dll", SetLastError = true)] public static extern IntPtr CreateJobObjectW(IntPtr a, IntPtr n);
[DllImport("kernel32.dll", SetLastError = true)] public static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
[DllImport("kernel32.dll", SetLastError = true)] public static extern bool AssignProcessToJobObject(IntPtr job, IntPtr p);
[DllImport("kernel32.dll", SetLastError = true)] public static extern bool SetInformationJobObject(IntPtr job, int cls, byte[] info, int len);
'@
$info = New-Object byte[] 64                          # JOBOBJECT_BASIC_LIMIT_INFORMATION on 64-bit
[BitConverter]::GetBytes([uint32]0x20).CopyTo($info, 16)     # LimitFlags = PRIORITY_CLASS
[BitConverter]::GetBytes([uint32]0x4000).CopyTo($info, 56)   # PriorityClass = BELOW_NORMAL
$job = $t::CreateJobObjectW([IntPtr]::Zero, [IntPtr]::Zero)
if (-not $t::SetInformationJobObject($job, 2, $info, 64)) { throw "limit: $([Runtime.InteropServices.Marshal]::GetLastWin32Error())" }
$p = $t::OpenProcess(0x0101, $false, ${process.pid})         # SET_QUOTA | TERMINATE
if (-not $t::AssignProcessToJobObject($job, $p)) { throw "assign: $([Runtime.InteropServices.Marshal]::GetLastWin32Error())" }`;
  execFileSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-EncodedCommand", Buffer.from(`$ErrorActionPreference='Stop';$ProgressPreference='SilentlyContinue'\n${script}`, "utf16le").toString("base64")], { stdio: ["ignore", "ignore", "inherit"], windowsHide: true });
}

/** Waits for the turn; gives back what ends it early, for a tool that opens one browser after another. */
export async function browserTurn() {
  if (process.env.CI || process.platform !== "win32") return () => {};
  for (let said = false; ; said = true) {
    const got = await new Promise((resolve) => {
      const pipe = net.createServer();
      pipe.once("error", () => resolve(false));
      pipe.listen("\\\\.\\pipe\\canvas-rgb-browser-turn", () => { pipe.unref(); resolve(pipe); });
    });
    if (got) {
      holdPriority();
      return () => got.close();
    }
    if (!said) console.error("waiting for another browser run on this PC to finish...");
    await new Promise((resolve) => setTimeout(resolve, 500));
  }
}

/** Tabs open at once: few on a person's PC. */
export const TABS = process.env.CI ? Math.min(12, os.availableParallelism() * 2) : 3;
