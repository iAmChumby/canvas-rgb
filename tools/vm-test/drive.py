#!/usr/bin/env python3
"""One clean-PC run, from inside the container. The virtual PC is already started from `clean`.
Files to use are in /vm/share/job; the results go to /vm/share/job/result."""
import argparse
import base64
import datetime
import json
import os
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from qmp import Qmp, chord  # noqa: E402

JOB = "/vm/share/job"
OUT = JOB + "/result"
APP = r"C:\Program Files\canvas-rgb"
SSH = ["-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null", "-o", "LogLevel=ERROR",
       "-o", "ConnectTimeout=20", "-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=4"]


class Guest:
    def __init__(self):
        self.qmp = Qmp()
        self.shots = 0

    def ps(self, script, timeout=300):
        script = "$ProgressPreference='SilentlyContinue'; " + script
        encoded = base64.b64encode(script.encode("utf-16-le")).decode()
        # Output goes to a file, not a pipe: sshpass gives ssh its own session, so `timeout` cannot reach an
        # ssh that hangs while Windows boots, and it would hold a pipe open for ever.
        with tempfile.TemporaryFile() as out:
            done = subprocess.run(["timeout", "-k", "5", str(timeout), "sshpass", "-f", "/vm/password", "ssh", *SSH,
                                   "-p", "2222", "tester@127.0.0.1", "powershell", "-NoProfile", "-EncodedCommand",
                                   encoded], stdout=out, stderr=subprocess.DEVNULL, stdin=subprocess.DEVNULL)
            out.seek(0)
            return done.returncode, out.read().decode("utf-8", "replace")

    def copy(self, source, target):
        subprocess.run(["timeout", "-k", "5", "300", "sshpass", "-f", "/vm/password", "scp", *SSH, "-r", "-P", "2222", source, target],
                       check=True, stdin=subprocess.DEVNULL)

    def put(self, local, name):
        self.copy(local, f"tester@127.0.0.1:C:/vmtest/{name}")

    def shot(self, name):
        self.shots += 1
        file = f"{self.shots:02d}-{name}.png"
        self.qmp.run("screendump", filename=f"{OUT}/{file}", format="png")
        return file

    def key(self, *chords):
        for one in chords:
            self.qmp.press(one.split("-"))

    raised = None  # None: raised exactly when admin
    admin = False  # set for a standard account: start things "as administrator" and type the admin's password

    def type_line(self, text):
        for char in text + "\n":
            self.qmp.press(chord(char))

    field = 635  # the password box on Setup's prompt; a file name that fits one line moves it up

    def allow(self, field=None):
        """Answers the permission prompt: yes, or the administrator's password."""
        if self.admin:
            self.click(636, field or self.field)  # the password box, which may not have the keyboard
            time.sleep(1)
            with open("/vm/password") as file:
                self.type_line(file.read().strip())
        else:
            self.key("alt-y")

    def run_box(self, command):
        self.key("esc")
        self.key("meta_l-r")
        time.sleep(3)
        raised = self.admin if self.raised is None else self.raised
        if raised and not self.admin:
            for char in command:
                self.qmp.press(chord(char))
            self.key("ctrl-shift-ret")
        elif self.admin:  # Ctrl+Shift+Enter in the Run box is "Run as administrator"
            # On a new standard account the box opens without the keyboard; its field is bottom left (1280x800).
            self.click(230, 646)
            time.sleep(1)
            self.key("ctrl-a")  # the box still holds the last command, and the click lands inside it
            for char in command:
                self.qmp.press(chord(char))
            self.key("ctrl-shift-ret" if raised else "ret")
        else:
            self.type_line(command)

    def click(self, x, y):
        path = "/vm/run/size.png"
        self.qmp.run("screendump", filename=path, format="png")
        with open(path, "rb") as image:
            head = image.read(24)
        width, height = int.from_bytes(head[16:20], "big"), int.from_bytes(head[20:24], "big")
        self.qmp.run("input-send-event", events=[
            {"type": "abs", "data": {"axis": "x", "value": x * 32767 // width}},
            {"type": "abs", "data": {"axis": "y", "value": y * 32767 // height}}])
        time.sleep(0.3)
        for down in (True, False):
            self.qmp.run("input-send-event", events=[{"type": "btn", "data": {"down": down, "button": "left"}}])
            time.sleep(0.1)

    def state(self):
        code, text = self.ps("Get-Content C:\\vmtest\\state.json -Raw -Encoding UTF8 -EA 0", timeout=60)
        try:
            return json.loads(text.lstrip("\ufeff")) if code == 0 and text.strip() else None
        except ValueError:
            return None


def log(message):
    line = f"{datetime.datetime.now():%H:%M:%S} {message}"
    print(line, flush=True)
    with open(f"{OUT}/run.log", "a") as file:
        file.write(line + "\n")


def give_up(guest, result, name, why):
    """A wait that ran out: a picture, a FAIL, and the run stops."""
    check(result, name, False, f"{why}; picture {guest.shot('gave-up')}")
    raise TimeoutError(f"{name}: {why}")


def wait_for_desktop(guest, result):
    log("waiting for the desktop")
    deadline = time.time() + 300
    while time.time() < deadline:
        code, text = guest.ps("[bool](Get-Process explorer -EA 0)", timeout=30)
        if code == 0 and "True" in text:
            time.sleep(45)  # start-up work right after sign-in swallows keys
            return
        time.sleep(5)
    give_up(guest, result, "the virtual PC reaches the desktop", "not after 5 minutes")


def start_observer(guest, result):
    guest.ps("New-Item -ItemType Directory -Force C:\\vmtest | Out-Null")
    guest.put("/vm/bin/observe.ps1", "observe.ps1")
    guest.put("/vm/bin/collect.ps1", "collect.ps1")
    guest.ps("""
$a = New-ScheduledTaskAction -Execute conhost.exe -Argument '--headless powershell -NoProfile -ExecutionPolicy Bypass -File C:\\vmtest\\observe.ps1'
$p = New-ScheduledTaskPrincipal -UserId tester -LogonType Interactive -RunLevel Highest
Register-ScheduledTask -TaskName vmtest-observe -Action $a -Principal $p -Force | Out-Null
Start-ScheduledTask vmtest-observe""")
    deadline = time.time() + 180
    while time.time() < deadline:
        if guest.state() is not None:
            return
        time.sleep(3)
    give_up(guest, result, "the observer inside the virtual PC starts", "not after 3 minutes")


def label(item):
    return item["text"].replace("&", "").strip().lower()


def press_button(guest, window, *names):
    # Setup's own wizard controls show up as panes, a message box's as buttons.
    for item in window["items"]:
        if item["enabled"] and item["type"] in ("Button", "RadioButton", "Pane") and label(item) in names:
            log(f"click '{item['text'].strip()}'")
            guest.click(item["x"], item["y"])
            return True
    return False


def is_box(window):
    return any(label(i) in ("ok", "yes") for i in window["items"] if i["type"] in ("Button", "Pane"))


def answer(guest, window, keep_data, seen):
    """One action for one setup or uninstall window."""
    words = " ".join(i["text"] for i in window["items"]).lower()
    labels = [label(i) for i in window["items"]]
    # The uninstaller's last question is Windows' own, after the app's two.
    if "already exists" in words and "yes" in labels:  # "install to that folder anyway?"
        press_button(guest, window, "yes")
    elif "make a report you can post" in words:
        press_button(guest, window, "yes")
    elif "try again" in " ".join(labels):
        # Setup's own "a file could not be written" box: give up, which is a canceled copy.
        for item in window["items"]:
            if item["enabled"] and label(item).startswith(("cancel", "stop installation", "abort")):
                log(f"click '{item['text'].strip()}'")
                guest.click(item["x"], item["y"])
                break
    elif "remove canvas-rgb now" in words or "and all of its files" in words:
        press_button(guest, window, "yes")
    elif "also delete your canvas-rgb data" in words:
        press_button(guest, window, "no" if keep_data else "yes")
    elif "ok" in labels:
        press_button(guest, window, "ok")
    elif "exit setup" in words and "yes" in labels:
        press_button(guest, window, "yes")
    elif "setup cannot continue" in words or "nothing was changed" in words or "nothing was copied" in words:
        press_button(guest, window, "cancel")
    elif "i accept the agreement" in labels and "accepted" not in seen:
        if press_button(guest, window, "i accept the agreement"):
            seen.add("accepted")
    else:
        press_button(guest, window, "next", "install", "finish")


def drive(guest, result, since, label, command, keep_data=True):
    """Starts `command` from the Run box and answers what it shows until its processes are gone."""
    before = len((guest.state() or {}).get("ended", []))
    log(f"{label}: {command}")
    guest.run_box(command)
    seen, pages, started, quiet, last = set(), [], False, 0, None
    launched, again = time.time(), False
    deadline, changed = time.time() + 900, time.time()
    while True:
        # Five minutes with nothing new on screen, or fifteen in all: whatever is waiting, it is not going to move.
        if time.time() - changed > 300 or time.time() > deadline:
            picture = guest.shot(f"{label}-stuck")
            collect(guest, since, f"{label}-stuck")  # processes and logs as they are, before anything is touched
            check(result, f"{label}: finishes", False, f"nothing new for 5 minutes or over 15 in all; {picture}")
            raise TimeoutError(f"{label} did not finish")
        time.sleep(3)
        state = guest.state()
        if state is None:
            continue
        if state["consent"]:
            time.sleep(2)
            guest.shot(f"{label}-permission-prompt")
            result["prompts"].append(label)
            guest.allow()
            started, changed = True, time.time()
            time.sleep(4)
            continue
        started = started or bool(state["alive"])
        if not started and not again and time.time() - launched > 45:
            # Keys typed into the Run box are sometimes lost. Nothing has started, so typing again is safe.
            again = True
            picture = guest.shot(f"{label}-nothing-started")
            result["notes"].append(f"{label}: nothing started after 45 s ({picture}); the command was typed a second time")
            guest.run_box(command)
        words = [" | ".join(i["text"] for i in w["items"] if i["text"].strip()) for w in state["windows"]]
        fresh = bool(words) and words != last
        if fresh:
            last, changed = words, time.time()
            picture = guest.shot(label)
            for text in words:
                pages.append(f"[{picture}] {text}")
                log(f"page: {text[:300]}")
        if state["windows"]:
            # A message box sits above the wizard, and the wizard behind it takes no clicks.
            boxes = [w for w in state["windows"] if is_box(w)]
            target = boxes[0] if boxes else state["windows"][0]
            if boxes:
                result["boxes"].append(" ".join(i["text"] for i in target["items"]
                                                if i["type"] in ("Text", "Edit", "Document", "Pane")))
                if fresh:
                    guest.shot(f"{label}-box")
            answer(guest, target, keep_data, seen)
        quiet = quiet + 1 if started and not state["alive"] else 0
        if quiet >= 4:
            break
    state = guest.state() or {}
    ended = sorted(state.get("ended", [])[before:], key=lambda e: e["started"])
    with open(f"{OUT}/{label}-pages.txt", "w") as file:
        file.write("\n".join(pages) + "\n")
    code = ended[0]["exit"] if ended else None
    result["exit"][label] = code
    log(f"{label}: exit code {code}")
    return code


def collect(guest, since, label):
    guest.shot(f"{label}-after")
    code, text = guest.ps("Set-ExecutionPolicy -Scope Process Bypass -Force; "
                         f"try {{ & C:\\vmtest\\collect.ps1 -Since '{since}' }} catch {{ \"collect error: $_\" }}")
    start = text.find("{")
    if start < 0:
        sys.exit(f"collect failed ({code}): {text[-400:]}")
    facts = json.loads(text[start:])
    facts["windows"] = (guest.state() or {}).get("titles", [])
    os.makedirs(f"{OUT}/{label}", exist_ok=True)
    guest.copy("tester@127.0.0.1:C:/vmtest/out/*", f"{OUT}/{label}/")
    with open(f"{OUT}/{label}/facts.json", "w") as file:
        json.dump(facts, file, indent=1)
    return facts


def check(result, name, ok, detail=""):
    """ok is True, False or None (could not be settled)."""
    word = {True: "PASS", False: "FAIL", None: "UNKNOWN"}[ok]
    result["checks"].append((word, name, str(detail)))


def check_installed(result, label, facts, version, exit_code):
    check(result, f"{label}: setup exit code 0", None if exit_code is None else exit_code == 0, exit_code)
    service = [s["state"] for s in facts["services"] if s["name"] == "canvas-rgb-svc"]
    check(result, f"{label}: canvas-rgb-svc running", service == ["Running"], service or "not installed")
    running = [p.lower() for p in facts["processes"]]
    for process in ("canvas-rgbd", "canvas-rgb", "openrgb"):
        check(result, f"{label}: {process} running", process in running, facts["processes"])
    answered = facts["status_exit"] == 0 and f"canvas-rgb {version}" in facts["status"]
    check(result, f"{label}: status answers with {version}", answered, facts["status"].strip().split("\n")[0][:200])
    missing = [name for name, there in facts["runtime"].items() if not there]
    check(result, f"{label}: six runtime files present", not missing, f"missing: {missing}" if missing else "")
    editor = [w["title"] for w in facts["windows"] if w["process"] == "canvas-rgb" and w["title"] == "canvas-rgb"]
    check(result, f"{label}: editor window open", bool(editor), editor)
    check(result, f"{label}: no error events", not facts["events"], f"{len(facts['events'])} in events.txt")


def left_behind(facts):
    left = []
    if facts["install_folder"]:
        left.append(f"program folder ({len(facts['program_files'])} files: {facts['program_files'][:8]})")
    if facts["services"]:
        left.append(f"services {[s['name'] for s in facts['services']]}")
    if facts["processes"]:
        left.append(f"processes {facts['processes']}")
    for key in ("run_keys", "uninstall_entries", "path_entries"):
        if facts[key]:
            left.append(f"{key} {facts[key]}")
    if facts["programdata"]:
        left.append(f"ProgramData {facts['programdata_files']}")
    if facts["userdata"]:
        left.append(f"user data {facts['userdata']}")
    return left


def runtime_count(guest):
    _, text = guest.ps("@('vcruntime140','vcruntime140_1','msvcp140','msvcp140_1','msvcp140_2','msvcp140_codecvt_ids' | "
                       "Where-Object { Test-Path \"C:\\Windows\\System32\\$_.dll\" }).Count")
    return int(text.strip()) if text.strip().isdigit() else None


def install(guest, result, since, label, setup, version, silent=False):
    flags = " /SILENT" if silent else ""
    before = runtime_count(guest)
    result["notes"].append(f"{label}: runtime files present before Setup: {before} of 6")
    code = drive(guest, result, since, label, f"C:\\vmtest\\{setup}{flags} /LOG=C:\\vmtest\\{label}-inno.log")
    time.sleep(60)  # the tray, the daemon and OpenRGB start after Setup ends
    facts = collect(guest, since, label)
    check_installed(result, label, facts, version, code)
    if not silent:
        with open(f"{OUT}/{label}-pages.txt") as file:
            last = file.read().strip().split("\n[")[-1]
        bad = "did not finish" in last.lower() or "Finish" not in last
        check(result, f"{label}: final page says finished", not bad, " ".join(last.split())[:200])
    return facts


# Windows keeps the 1280x800 it was installed with even on a larger screen; only the signed-in user can change it.
FULL_HD = r"""Add-Type @"
using System; using System.Runtime.InteropServices;
public static class Screen {
  [StructLayout(LayoutKind.Sequential, CharSet=CharSet.Unicode)]
  public struct DEVMODE {
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst=32)] public string name;
    public short spec, driver, size, extra; public int fields, x, y, orientation, fixedOutput;
    public short color, duplex, yres, tt, collate;
    [MarshalAs(UnmanagedType.ByValTStr, SizeConst=32)] public string form;
    public short logPixels; public int bpp, width, height, flags, frequency, icmMethod, icmIntent, media, dither, r1, r2, panW, panH;
  }
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int ChangeDisplaySettings(ref DEVMODE mode, int flags);
  public static int Set(int w, int h) {
    var m = new DEVMODE(); m.size = (short)Marshal.SizeOf(typeof(DEVMODE));
    m.width = w; m.height = h; m.fields = 0x80000 | 0x100000;
    return ChangeDisplaySettings(ref m, 1);
  }
}
"@
"result $([Screen]::Set(1920, 1080))" | Set-Content C:\vmtest\res.txt
"""


def full_hd(guest, result):
    """150 % needs 1920x1080: at 1280x800 Setup's buttons are behind the taskbar. test.sh gives the screen."""
    # The first boot resumes the old screen mode; only a restart offers the new one.
    guest.ps("Remove-Item C:\\vmtest\\state.json -EA 0; shutdown /r /t 3")
    time.sleep(60)
    wait_for_desktop(guest, result)
    encoded = base64.b64encode(FULL_HD.encode("utf-8")).decode()
    _, text = guest.ps(f"""[IO.File]::WriteAllBytes('C:\\vmtest\\res.ps1', [Convert]::FromBase64String('{encoded}'))
$a = New-ScheduledTaskAction -Execute powershell.exe -Argument '-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File C:\\vmtest\\res.ps1'
$p = New-ScheduledTaskPrincipal -UserId tester -LogonType Interactive
Register-ScheduledTask vmtest-res -Action $a -Principal $p -Force | Out-Null
Start-ScheduledTask vmtest-res; Start-Sleep 25; Get-Content C:\\vmtest\\res.txt""")
    if "result 0" not in text:
        sys.exit(f"the screen could not be set to 1920x1080: {text}")


def set_scale(guest, result, percent):
    """Windows' display scaling for the test user; it takes a new sign-in, so reboot."""
    if percent >= 150:
        full_hd(guest, result)
    guest.ps(f"Set-ItemProperty 'HKCU:\\Control Panel\\Desktop' LogPixels {96 * percent // 100} -Type DWord; "
             "Set-ItemProperty 'HKCU:\\Control Panel\\Desktop' Win8DpiScaling 1 -Type DWord; "
             "Remove-Item C:\\vmtest\\state.json -EA 0; shutdown /r /t 3")
    time.sleep(60)
    wait_for_desktop(guest, result)
    guest.ps("Start-ScheduledTask vmtest-observe")
    result["notes"].append(f"display scaling set to {percent} %")


def lock_a_program_file(guest):
    """Holds one of the files Setup has to write, so that the copy fails the way a real one does."""
    guest.ps(r"""
New-Item -ItemType Directory -Force 'C:\Program Files\canvas-rgb' | Out-Null
Set-Content 'C:\Program Files\canvas-rgb\canvas-rgbd.exe' 'held by the test'
$a = New-ScheduledTaskAction -Execute powershell.exe -Argument '-NoProfile -Command "$f=[IO.File]::Open(''C:\Program Files\canvas-rgb\canvas-rgbd.exe'',''Open'',''Read'',''Read''); Start-Sleep 3600"'
Register-ScheduledTask vmtest-lock -Action $a -User SYSTEM -RunLevel Highest -Force | Out-Null
Start-ScheduledTask vmtest-lock""")


def report_facts(guest):
    """What a failed Setup left to post: the report file, the address it opened, the logs it names."""
    _, text = guest.ps(r"""
$files = @(Get-ChildItem 'C:\Users\*\Desktop\canvas-rgb setup report\setup-report.txt', 'C:\ProgramData\canvas-rgb\setup-report\canvas-rgb setup report\setup-report.txt' -EA 0)
$body = if ($files) { Get-Content $files[0].FullName -Raw } else { '' }
@{ report = @($files | ForEach-Object FullName)
   leaks = @([regex]::Matches($body, "(?i)tester|plainuser|$env:COMPUTERNAME|[A-Z]:\\Users\\(?!<name>)[^\\\s""']+") | ForEach-Object Value | Sort-Object -Unique)
   urls = @(Get-CimInstance Win32_Process | ForEach-Object { [regex]::Matches("$($_.CommandLine)", 'https://github\.com/[^\s"]*issues/new[^\s"]*') } | ForEach-Object Value | Sort-Object -Unique)
   setup_log = Test-Path 'C:\ProgramData\canvas-rgb\logs\setup\setup.log'
   report_folder_file = if ($files) { $files[0].FullName } else { '' } } | ConvertTo-Json -Compress""")
    return json.loads(text[text.find("{"):])


def check_report(guest, result, label, code):
    time.sleep(20)  # the folder and the browser open after Setup is gone
    guest.shot(f"{label}-report-opened")
    found = report_facts(guest)
    with open(f"{OUT}/{label}-report.json", "w") as file:
        json.dump(found, file, indent=1)
    check(result, f"{label}: the report file is made", bool(found["report"]), found["report"])
    if found["report"]:
        guest.copy(f"tester@127.0.0.1:{found['report_folder_file'].replace(chr(92), '/')}", f"{OUT}/{label}-setup-report.txt")
    check(result, f"{label}: the report holds no user name, PC name or user folder",
          not found["leaks"] if found["report"] else None, found["leaks"])
    boxes = " ".join(result["boxes"])
    urls = found["urls"] or [w.rstrip(".") for w in boxes.split() if w.startswith("https://github.com/")]
    clean = all(u.split("?", 1)[-1].startswith("template=setup_report.yml&version=") and f"code={code}" in u for u in urls)
    check(result, f"{label}: the address holds only the form, the version and code {code}", clean if urls else None, urls)
    check(result, f"{label}: the setup log is kept", found["setup_log"], "C:\\ProgramData\\canvas-rgb\\logs\\setup\\setup.log")


def last_page(label):
    with open(f"{OUT}/{label}-pages.txt") as file:
        return " ".join(file.read().strip().split("\n[")[-1].split())


def failed_setup(guest, result, since, label, command, code):
    before = len(result["boxes"])
    got = drive(guest, result, since, label, command)
    check(result, f"{label}: setup exit code {code}", None if got is None else got == code, got)
    result["notes"].append(f"{label}: last page: {last_page(label)[:400]}")
    result["notes"].append(f"{label}: boxes: {' || '.join(dict.fromkeys(result['boxes'][before:]))[:900]}")
    check_report(guest, result, label, code)
    # The browser and the report's folder would cover the next Setup; the shell restarts itself.
    guest.ps("Stop-Process -Name msedge, explorer, OneDrive -Force -EA 0")
    time.sleep(15)


def add_runtime(guest, result):
    guest.put(f"{JOB}/vc_redist.x64.exe", "vc_redist.x64.exe")
    code, text = guest.ps(r"""
$s = Get-AuthenticodeSignature C:\vmtest\vc_redist.x64.exe
"$($s.Status) $($s.SignerCertificate.Subject)"
if ($s.Status -eq 'Valid' -and $s.SignerCertificate.Subject -match 'O=Microsoft Corporation') {
    "exit=$((Start-Process C:\vmtest\vc_redist.x64.exe -ArgumentList '/install /quiet /norestart' -Wait -PassThru).ExitCode)" }""")
    log(f"runtime: {text.strip()}")
    if "exit=0" not in text:
        sys.exit("Microsoft's runtime did not install")
    result["notes"].append("Microsoft's Visual C++ runtime was put in by the test BEFORE Setup ran.")


def saved(guest):
    """The settings and scenes as the app answers them."""
    cli = f"& '{APP}\\canvas-rgb-cli.exe'"
    out = {}
    for name, command in (("settings", "settings show --json"), ("scenes", "scenes list --json")):
        code, text = guest.ps(f"{cli} {command} 2>&1 | Out-String; \"exit=$LASTEXITCODE\"")
        out[name] = json.loads(text[:text.rindex("exit=")]) if "exit=0" in text else None
    return out


HASHES = """Get-ChildItem "ROOT" -File -Recurse -EA 0 | Where-Object { $_.Extension -in '.toml', '.json' } |
    ForEach-Object { "$((Get-FileHash $_.FullName).Hash) $($_.Name)" }"""


def after_the_update(guest, result, args, files_before, facts):
    """D1's own checks (#1104 the version copy, #1110 file properties, going back below the floor)."""
    _, listing = guest.ps('Get-ChildItem "$env:APPDATA\\canvas-rgb\\version-backups" -Recurse -EA 0 | ForEach-Object FullName')
    # A release from before the feature recorded no version, so its copy is filed as "from-earlier" with no
    # latest-<version> file: look in every copy.
    _, text = guest.ps(HASHES.replace("ROOT", "$env:APPDATA\\canvas-rgb\\version-backups"))
    with open(f"{OUT}/version-backups.txt", "w") as file:
        file.write(listing + "\n" + text + "\nbefore the update:\n" + json.dumps(files_before, indent=1))
    copy = {l.split()[1]: l.split()[0] for l in text.splitlines() if len(l.split()) == 2}
    check(result, f"d1: a copy of the {args.base_version} settings is there", "config.toml" in copy, sorted(copy))
    both = sorted(set(copy) & set(files_before))
    differ = [n for n in both if copy[n] != files_before[n]]
    check(result, "d1: the copy matches the files as they were before the update", not differ if both else None,
          differ or f"{len(both)} files compared: {both}")
    ours = facts["binaries"]
    wrong = [b for b in ours if b["product"] != "canvas-rgb" or not str(b["version"]).startswith(args.version.split("-")[0])]
    check(result, "e: every installed .exe and .dll of ours shows canvas-rgb and the version", not wrong if ours else None,
          [(b["file"], b["product"], b["version"]) for b in ours])
    _, text = guest.ps(f"& '{APP}\\canvas-rgb-cli.exe' rollback --dry-run 2>&1 | Out-String; \"exit=$LASTEXITCODE\"")
    check(result, "f: rollback --dry-run says there is no earlier version", "There is no earlier version to go back to on this PC." in text,
          " ".join(text.split()))
    time.sleep(10)
    _, running = guest.ps("@(Get-Process canvas-rgb-setup*, previous, current -EA 0).Count")
    check(result, "f: and nothing was started", running.strip() == "0", running.strip())
    os.makedirs(f"{OUT}/payload", exist_ok=True)
    for name in [b["file"] for b in ours if b["file"].endswith(".exe")]:
        guest.copy(f"tester@127.0.0.1:C:/Program Files/canvas-rgb/{name}", f"{OUT}/payload/{name}")


def program_folder(guest):
    """None when C:\\Program Files\\canvas-rgb is gone, else what is in it."""
    _, text = guest.ps(r"""$d = 'C:\Program Files\canvas-rgb'
if (-not (Test-Path $d)) { 'GONE' } else { 'THERE'; Get-ChildItem $d -Recurse -Force | ForEach-Object { $_.FullName.Substring($d.Length + 1) } }""")
    lines = [line.strip() for line in text.split("\n") if line.strip()]
    return None if lines == ["GONE"] else lines[1:]


def uninstall(guest, result, since, label):
    code = drive(guest, result, since, label, f'"{APP}\\unins000.exe"', keep_data=True)
    check(result, f"{label}: uninstall exit code 0", None if code is None else code == 0, code)
    time.sleep(30)
    guest.shot(f"{label}-after")


def empty_folder(guest, args, result, since):
    """#1142: the uninstaller takes the program folder away, and only what is its own."""
    install(guest, result, since, "e1-install", args.setup, args.version)
    uninstall(guest, result, since, "e1-uninstall")
    left = program_folder(guest)
    check(result, "1: after a fresh install and uninstall the folder is gone", left is None, left)
    before = len(result["boxes"])
    install(guest, result, since, "e1-reinstall", args.setup, args.version)
    asked = [b for b in result["boxes"][before:] if "already exists" in b]
    check(result, "1: reinstalling asks nothing about the folder", not asked, asked)
    uninstall(guest, result, since, "e1-uninstall-2")

    drive(guest, result, since, "e2-old", f"C:\\vmtest\\{args.base}")
    check(result, "2: the released version installed", result["exit"]["e2-old"] == 0, result["exit"]["e2-old"])
    time.sleep(60)
    drive(guest, result, since, "e2-update", f"C:\\vmtest\\{args.setup} /SILENT /NORESTART /UPDATE")
    check(result, "2: Setup run over it finished", result["exit"]["e2-update"] == 0, result["exit"]["e2-update"])
    time.sleep(60)
    uninstall(guest, result, since, "e2-uninstall")
    left = program_folder(guest)
    check(result, f"2: after {args.base_version}, this Setup over it, and uninstall the folder is gone", left is None, left)

    install(guest, result, since, "e3-install", args.setup, args.version)
    guest.ps(f"Set-Content '{APP}\\my-own-file.txt' 'mine'")
    uninstall(guest, result, since, "e3-uninstall")
    left = program_folder(guest)
    check(result, "3: a file of the person's own stays, and nothing else does", left == ["my-own-file.txt"], left)
    guest.ps(f"Remove-Item '{APP}' -Recurse -Force")

    open_openrgb(guest, args, result, since)


def open_openrgb(guest, args, result, since):
    """#1142, last case: uninstall while the person has the bundled OpenRGB window open."""
    install(guest, result, since, "e4-install", args.setup, args.version)
    guest.run_box(f'"{APP}\\openrgb\\OpenRGB.exe"')
    time.sleep(20)
    guest.shot("e4-openrgb-window")
    _, text = guest.ps("Get-Process OpenRGB -EA 0 | ForEach-Object { \"$($_.Id) session=$($_.SessionId) title=$($_.MainWindowTitle)\" }")
    result["notes"].append(f"4: OpenRGB processes before the uninstall: {' | '.join(text.split(chr(10)))}")
    uninstall(guest, result, since, "e4-uninstall")
    left = program_folder(guest)
    kept = left is not None and "openrgb\\OpenRGB.exe" in left
    others = [f for f in left or [] if f != "openrgb" and not f.startswith("openrgb\\")]
    check(result, "4: with a bundled OpenRGB open its folder stays", kept, "folder gone" if left is None else left[:6] or "folder there, empty")
    check(result, "4: and nothing else stays", None if left is None else not others, others)


def sign_in_standard(guest, result):
    guest.ps(r"""
$p = "$(([guid]::NewGuid()).ToString('N'))Aa1-"
New-LocalUser plainuser -Password (ConvertTo-SecureString $p -AsPlainText -Force) -PasswordNeverExpires | Out-Null
Add-LocalGroupMember -Group Users -Member plainuser
$k = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon'
Set-ItemProperty $k DefaultUserName plainuser; Set-ItemProperty $k DefaultPassword $p; Set-ItemProperty $k AutoAdminLogon 1
Remove-Item C:\vmtest\state.json -EA 0
shutdown /r /t 3""")
    time.sleep(60)
    wait_for_desktop(guest, result)
    time.sleep(120)  # a first sign-in builds the profile
    # The first account's observer can write once more while Windows shuts down; that file must not count.
    guest.ps("Remove-Item C:\\vmtest\\state.json -EA 0")
    guest.shot("d3-signed-in-standard")
    guest.admin = True
    guest.run_box("powershell -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File C:\\vmtest\\observe.ps1")
    deadline = time.time() + 90  # the first prompt of a new account is slow, and typing early is lost
    while "True" not in guest.ps("[bool](Get-Process consent -EA 0)")[1]:
        if time.time() > deadline:
            give_up(guest, result, "d3: the permission prompt appears", "not after 90 s")
        time.sleep(3)
    time.sleep(5)
    guest.shot("d3-credential-prompt")
    guest.allow(field=610)  # PowerShell's prompt is a line shorter than Setup's
    deadline = time.time() + 120
    while guest.state() is None:
        if time.time() > deadline:
            give_up(guest, result, "d3: the observer starts from the standard account", "not after 2 minutes")
        time.sleep(5)
    _, who = guest.ps("(Get-CimInstance Win32_ComputerSystem).UserName")
    check(result, "d3: signed in as the standard account", who.strip().endswith("plainuser"), who.strip())


def standard_account(guest, args, result, since):
    """D3: a person with no admin rights starts Setup "as administrator" with someone else's password."""
    sign_in_standard(guest, result)
    lock_a_program_file(guest)  # after the restart: a restart lets go of the file
    failed_setup(guest, result, since, "d3", f"C:\\vmtest\\{args.setup}", 5)
    boxes = " ".join(result["boxes"])
    check(result, "d3: Setup shows where the report is and the address, and opens neither itself",
          "The report is in" in boxes and "open this address" in boxes, boxes[-500:])
    _, desktops = guest.ps("@(Get-ChildItem 'C:\\Users\\*\\Desktop\\canvas-rgb setup report' -EA 0).Count")
    check(result, "d3: nothing was written to a Desktop", desktops.strip() == "0", desktops.strip())


STARTED = "setup was started as an administrator"


def refused(guest, result, since, label, setup):
    """The new box, and nothing installed or changed."""
    before = len(result["boxes"])
    code = drive(guest, result, since, label, f"C:\\vmtest\\{setup} /LOG=C:\\vmtest\\{label}-inno.log")
    words = " ".join(result["boxes"][before:]).lower()
    check(result, f"{label}: the box says so", STARTED in words and "nothing was installed or changed" in words, words[:300])
    check(result, f"{label}: exit code is not 0", None if code is None else code != 0, code)
    time.sleep(20)
    guest.shot(f"{label}-after")
    facts = collect(guest, since, label)
    left = left_behind(facts)
    check(result, f"{label}: nothing installed or changed", not left, left)


def whose(guest, result, label):
    """Under which account the start-with-Windows entry and the settings are."""
    _, text = guest.ps(r"""foreach ($u in Get-LocalUser tester, plainuser -EA 0) {
  $run = Get-ItemProperty "Registry::HKEY_USERS\$($u.SID.Value)\Software\Microsoft\Windows\CurrentVersion\Run" -EA 0
  "$($u.Name): run=$(@($run.PSObject.Properties | Where-Object Name -match 'canvas' | ForEach-Object Name) -join ',') settings=$(Test-Path "C:\Users\$($u.Name)\AppData\Roaming\canvas-rgb")" }
Get-CimInstance Win32_Process -Filter "Name like 'canvas-rgb%'" | ForEach-Object { "process $($_.Name) $((Invoke-CimMethod $_ -MethodName GetOwner).User)" }""")
    result["notes"].append(f"{label}: accounts: {' | '.join(line.strip() for line in text.splitlines() if line.strip())}")


def raised_cases(guest, args, result, since):
    """#1166: who may start Setup raised."""
    if args.run == "ga":  # this administrator account, "Run as administrator"
        guest.raised = True
        refused(guest, result, since, "ga", args.setup)
    elif args.run == "gb":  # a standard account, another account's password, "Run as administrator"
        sign_in_standard(guest, result)
        refused(guest, result, since, "gb", args.setup)
    elif args.run == "gc":  # a standard account, double-click, the password at Setup's own prompt
        sign_in_standard(guest, result)
        guest.raised = False
        install(guest, result, since, "gc", args.setup, args.version)
        time.sleep(30)
        guest.shot("gc-after")
        whose(guest, result, "gc")
    elif args.run == "ge":  # silent runs from an administrator console
        guest.raised = True
        for label, flags in (("ge-verysilent", "/VERYSILENT"), ("ge-silent-update", "/SILENT /UPDATE")):
            before = len(result["boxes"])
            code = drive(guest, result, since, label, f'cmd /c start /wait "" C:\\vmtest\\{args.setup} {flags} /NORESTART /LOG=C:\\vmtest\\{label}-inno.log')
            time.sleep(60)
            guest.shot(f"{label}-after")
            facts = collect(guest, since, label)
            check(result, f"{label}: exit code 0", None if code is None else code == 0, code)
            check(result, f"{label}: installed", facts["install_folder"] and bool(facts["services"]), facts["services"])
            words = " ".join(result["boxes"][before:]).lower()
            check(result, f"{label}: no refusal", STARTED not in words, words[:200])
            result["notes"].append(f"{label}: windows after: {[w['title'] for w in (guest.state() or {}).get('titles', [])]}")
    elif args.run == "gf":  # UAC off
        guest.ps("Set-ItemProperty 'HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Policies\\System' EnableLUA 0; "
                 "Remove-Item C:\\vmtest\\state.json -EA 0; shutdown /r /t 3")
        time.sleep(60)
        wait_for_desktop(guest, result)
        guest.ps("Remove-Item C:\\vmtest\\state.json -EA 0; Start-ScheduledTask vmtest-observe")
        install(guest, result, since, "gf", args.setup, args.version)
        time.sleep(30)
        guest.shot("gf-after")
        whose(guest, result, "gf")


def run(guest, args, result, since):
    if len(args.setup) <= 30:  # a release's name fits one line of the permission prompt; a test build's takes two
        guest.field = 556
    if args.run in ("b1", "b2"):
        if args.with_runtime:
            add_runtime(guest, result)
        install(guest, result, since, args.run, args.setup, args.version, silent=args.run == "b2")
    elif args.run in ("b3", "d1"):
        if args.run == "b3":
            add_runtime(guest, result)  # 0.25.2 cannot start without it
        base = install(guest, result, since, "b3-base", args.base, args.base_version)
        if any(word != "PASS" and "error events" not in name for word, name, _ in result["checks"]):
            check(result, "b3: update to the given file", None, "the released version did not install cleanly")
            return
        # Change something first, so "the same afterwards" says more than "still the defaults".
        _, text = guest.ps(f"& '{APP}\\canvas-rgb-cli.exe' settings set brightness=60 fps=25 | Out-String; \"exit=$LASTEXITCODE\"")
        log(f"settings before the update: {' '.join(text.split())}")
        check(result, "b3: settings changed before the update", "exit=0" in text, text.strip()[-200:])
        # A PC with no lights refuses to save a scene, so a virtual PC can only compare the default one.
        result["notes"].append("b3: no scene of the user's own was made (a PC with no lights saves none); "
                               "that one survives an update is NOT tested here")
        guest.put(f"{JOB}/{args.setup}.sig", f"{args.setup}.sig")
        before = saved(guest)
        _, text = guest.ps(HASHES.replace("ROOT", "$env:APPDATA\\canvas-rgb"))
        files_before = {l.split()[1]: l.split()[0] for l in text.splitlines() if len(l.split()) == 2}
        with open(f"{OUT}/saved-before.json", "w") as file:
            json.dump(before, file, indent=1)
        code, text = guest.ps(f"& '{APP}\\canvas-rgb-cli.exe' update --file C:\\vmtest\\{args.setup} "
                              f"--sig C:\\vmtest\\{args.setup}.sig 2>&1 | Out-String; \"exit=$LASTEXITCODE\"")
        log(f"update: {text.strip()}")
        check(result, "b3: update accepted", "exit=0" in text, text.strip()[-300:])
        if "exit=0" in text:
            prompted, deadline = False, time.time() + 600
            while True:
                if time.time() > deadline:
                    give_up(guest, result, "b3: the update finishes", "status did not answer the new version in 10 minutes")
                time.sleep(10)
                prompted = prompted or bool((guest.state() or {}).get("consent"))
                _, answered = guest.ps(f"& '{APP}\\canvas-rgb-cli.exe' status 2>&1 | Out-String")
                if f"canvas-rgb {args.version}" in answered:
                    break
            time.sleep(60)
            facts = collect(guest, since, "b3-updated")
            check_installed(result, "b3-updated", facts, args.version, 0)
            # There is no setup exit code here, and the service's update starts the tray quietly, with no window.
            result["checks"] = [c for c in result["checks"] if c[1] not in
                                ("b3-updated: setup exit code 0", "b3-updated: editor window open")]
            guest.run_box(f'"{APP}\\canvas-rgb.exe"')
            time.sleep(30)
            guest.shot("b3-updated-app-opened")
            titles = (guest.state() or {}).get("titles", [])
            check(result, "b3: opening the app after the update shows the editor",
                  any(w["process"] == "canvas-rgb" and w["title"] == "canvas-rgb" for w in titles), titles)
            check(result, "b3: no permission prompt during the update", not prompted)
            after = saved(guest)
            with open(f"{OUT}/saved-after.json", "w") as file:
                json.dump(after, file, indent=1)
            for name in ("settings", "scenes"):
                same = None if before[name] is None or after[name] is None else before[name] == after[name]
                check(result, f"b3: {name if name == 'settings' else 'scene list'} the same after the update", same, "see saved-before.json and saved-after.json")
            if args.run == "d1":
                after_the_update(guest, result, args, files_before, facts)
    elif args.run == "e1":
        empty_folder(guest, args, result, since)
    elif args.run in ("ga", "gb", "gc", "ge", "gf"):
        raised_cases(guest, args, result, since)
    elif args.run == "e4":
        open_openrgb(guest, args, result, since)
    elif args.run == "d3":
        standard_account(guest, args, result, since)
    elif args.run == "d2":
        set_scale(guest, result, args.scale)
        for point, code in (("prepare", 7), ("copy", 5), ("elevated", 10), ("user", 11)):
            failed_setup(guest, result, since, f"d2-{point}-{args.scale}", f"C:\\vmtest\\{args.setup} /FAIL={point}", code)
            collect(guest, since, f"d2-{point}-{args.scale}")
    elif args.run == "d4":
        set_scale(guest, result, args.scale)
        lock_a_program_file(guest)
        failed_setup(guest, result, since, "d4", f"C:\\vmtest\\{args.setup}", 5)
        facts = collect(guest, since, "d4")
        result["notes"].append("d4: left behind (canvas-rgbd.exe is the test's own held file): " + "; ".join(left_behind(facts)))
        check(result, "d4: no service and no canvas-rgb process", not facts["services"] and not facts["processes"],
              (facts["services"], facts["processes"]))
    elif args.run == "b5":
        install(guest, result, since, "b5-install", args.setup, args.version)
        if not any(c[0] == "PASS" and c[1] == "b5-install: setup exit code 0" for c in result["checks"]):
            check(result, "b5: uninstall runs", None, "the install did not finish")
            return
        for label, keep in (("b5-keep", True), ("b5-reinstall", None), ("b5-delete", False)):
            if keep is None:
                install(guest, result, since, label, args.setup, args.version)
                continue
            code = drive(guest, result, since, label, f'"{APP}\\unins000.exe"', keep_data=keep)
            time.sleep(30)
            facts = collect(guest, since, label)
            left = left_behind(facts)
            result["notes"].append(f"{label}: left behind: " + ("; ".join(left) if left else "nothing"))
            check(result, f"{label}: uninstall exit code 0", None if code is None else code == 0, code)
            program = [i for i in left if not i.startswith(("ProgramData", "user data"))]
            check(result, f"{label}: program, service, processes and registry gone", not program, program)
            if keep:
                check(result, f"{label}: data kept", facts["programdata"] and bool(facts["userdata"]), facts["userdata"])
            else:
                data = [i for i in left if i.startswith(("ProgramData", "user data"))]
                check(result, f"{label}: data deleted", not data, data)
    elif args.run in ("c1", "c2"):
        if args.scale != 100:
            set_scale(guest, result, args.scale)
        # c1: no network at all. c2: only Microsoft's runtime download is unreachable.
        if args.run == "c2":
            guest.ps("Add-Content C:\\Windows\\System32\\drivers\\etc\\hosts \"`r`n127.0.0.1 aka.ms`r`n::1 aka.ms\"; ipconfig /flushdns")
        host = "github.com" if args.run == "c1" else "aka.ms"
        _, text = guest.ps(f"try {{ (New-Object Net.Sockets.TcpClient).Connect('{host}', 443); 'ONLINE' }} catch {{ 'OFFLINE' }}")
        if "OFFLINE" not in text:
            sys.exit(f"the virtual PC still reaches {host}; this would not be run {args.run}")
        code = drive(guest, result, since, args.run, f"C:\\vmtest\\{args.setup} /LOG=C:\\vmtest\\{args.run}-inno.log")
        facts = collect(guest, since, args.run)
        with open(f"{OUT}/{args.run}-pages.txt") as file:
            words = file.read() + " ".join(result["boxes"])
        check(result, f"{args.run}: setup exit code is not 0", None if code is None else code != 0, code)
        check(result, f"{args.run}: it says 'could not download' and 'Nothing was changed'", any(s in words.lower() for s in ("nothing was changed", "not installed or changed")) and "could not download" in words.lower(), "see the pages file")
        left = left_behind(facts)
        left = [i for i in left if not i.startswith("ProgramData")]
        kept = [f for f in facts["programdata_files"] if not f.startswith(("logs\\setup\\", "setup-report\\", "check\\"))]
        if kept:
            left.append(f"ProgramData beyond the setup logs and report: {kept}")
        check(result, f"{args.run}: the program folder is gone", not facts["install_folder"], facts["program_files"])
        check_report(guest, result, args.run, 7)
        check(result, f"{args.run}: nothing copied: no program files, ProgramData, service, process or registry entry",
              not left, left)
        if args.run == "c2":
            check(result, "c2: the message is about the Visual C++ runtime", "visual c++ runtime" in words.lower())
            check(result, "c2: the runtime is still absent", runtime_count(guest) == 0)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("run", choices=["b1", "b2", "b3", "b5", "c1", "c2", "d1", "d2", "d3", "d4", "e1", "e4", "ga", "gb", "gc", "ge", "gf"])
    parser.add_argument("--setup", required=True)
    parser.add_argument("--version", required=True)
    parser.add_argument("--base")
    parser.add_argument("--base-version")
    parser.add_argument("--with-runtime", action="store_true")
    parser.add_argument("--scale", type=int, default=100)
    args = parser.parse_args()
    os.makedirs(OUT, exist_ok=True)
    result = {"checks": [], "notes": [], "boxes": [], "prompts": [], "exit": {}}
    error = None
    try:
        guest = Guest()
        wait_for_desktop(guest, result)
        start_observer(guest, result)
        _, since = guest.ps("(Get-Date).ToString('s')")
        for name in (args.setup, args.base):
            if name:
                guest.put(f"{JOB}/{name}", name)
        run(guest, args, result, since.strip())
    except BaseException as caught:  # a run that broke is never a pass
        error = f"{type(caught).__name__}: {caught}"
        result["notes"].append(f"the run stopped early: {error}")
    words = [c[0] for c in result["checks"]]
    verdict = "FAIL" if "FAIL" in words else "UNKNOWN" if error or "UNKNOWN" in words or not words else "PASS"
    lines = [f"RUN {args.run.upper()} {args.version}: {verdict} "
             f"({words.count('PASS')} pass, {words.count('FAIL')} fail, {words.count('UNKNOWN')} unknown)"]
    lines += [f"{word:8}{name}  {detail}".rstrip() for word, name, detail in result["checks"]]
    lines += [f"NOTE    {note}" for note in result["notes"]]
    lines += [f"BOX     {box}" for box in dict.fromkeys(result["boxes"])]
    lines += [f"EXIT    {label}: {code}" for label, code in result["exit"].items()]
    lines.append(f"PROMPTS {result['prompts']}")
    with open(f"{OUT}/result.txt", "w") as file:
        file.write("\n".join(lines) + "\n")
    print("\n".join(lines))
    sys.exit({"PASS": 0, "FAIL": 1, "UNKNOWN": 3}[verdict])


if __name__ == "__main__":
    main()
