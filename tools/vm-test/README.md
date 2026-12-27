# The clean PC test (#559)

A fresh Windows 11 virtual PC that an agent can drive, to see what canvas-rgb's Setup does on a PC
that has never had it. It runs under QEMU on a Linux server, never on a developer's Windows PC.

## The server needs

- `ssh <server>` with key login, a user who may run Docker, and `/dev/kvm`.
- 70 GB free disk and 8 GB of available memory to build it. The image is about 25 GB after the
  install, the Windows ISO 8 GB.

Nothing is installed on the server itself. Everything is in `~/canvas-rgb-vm`, one Docker image and
one container, both named `canvas-rgb-vm`. The container gets `/dev/kvm` only, at most 3 CPUs and
6 GB, low CPU shares, no restart policy and no published ports.

## Build it

    bash tools/vm-test/new-vm.sh <server>

It downloads Microsoft's Windows 11 Enterprise evaluation (90 days, no key, no form), records its
SHA-256, makes a password in `~/canvas-rgb-vm/password`, and starts an unattended install: TPM 2.0
(swtpm), Secure Boot, a local administrator named `tester`, permission prompts left on, OpenSSH
server inside. It adds no Visual C++ runtime. On a 4-core i5-7400 it took about 45 minutes, more than half of it adding the OpenSSH server.

It is finished when this answers `Running`:

    bash tools/vm-test/run.sh <server> ps 'Get-Service sshd | % Status'

Then take the snapshot every test starts from:

    bash tools/vm-test/run.sh <server> stop
    bash tools/vm-test/run.sh <server> save clean

## Drive it

    r="bash tools/vm-test/run.sh <server>"
    $r start                      # about 90 s to the desktop, signed in
    $r shot name folder           # screenshot, 1280x800; open it and look
    $r click 640 638              # pixel position from the screenshot
    $r key meta_l-r               # QEMU key names, joined with -
    $r type 'notepad'             # a newline in the text presses Enter
    $r ps 'Get-Service canvas*'   # over SSH, elevated, not on the desktop
    $r get 'C:\first-logon.log' folder
    $r stop
    $r revert clean               # leaves it stopped

Anything a person would see or answer (wizard, permission prompt, error box) goes through `shot`,
`click` and `key`. The permission prompt takes `key alt-y`.

## The runs: one command each

    bash tools/vm-test/test.sh <server> <run> <setup file or https URL> <sha256>
    bash tools/vm-test/test.sh <server> b3 <setup file or URL> <sha256> --sig <file or URL>

Each starts from `clean`, leaves the virtual PC stopped at `clean`, and copies a folder of results to
`.build/vm-test/` (`--out <folder>` puts it elsewhere): `result.txt`, the pictures, the wizard's words,
and for each step the services, processes, install folder, ProgramData, user data, logs and error
events. Exit 0 is PASS, 1 FAIL, 3 UNKNOWN. A run that breaks is never a PASS. Open the pictures.

| Run | Does | PASS means |
|---|---|---|
| `b1` | The wizard with defaults | Runtime absent before; exit 0; service, daemon, tray and OpenRGB running; `status` answers the version; six runtime files; editor window; no error events; the last page says finished |
| `b2` | The same with `/SILENT` | As `b1`, without the pages |
| `b3` | Installs released 0.25.2 (with Microsoft's runtime put in first, because 0.25.2 cannot start without it), changes settings, updates with `update --file --sig` | No prompt; all running at the new version; settings and scene list the same; opening the app shows the editor |
| `b5` | Uninstall keeping data, install again, uninstall deleting data | Nothing left behind but what was asked for; each list is in `result.txt` |
| `c1` | No network at all | Exit 7, "could not download" and nothing installed or changed, no program folder, and a clean report |
| `c2` | Only Microsoft's runtime download unreachable | As `c1`, naming the Visual C++ runtime |
| `d1` | Installs released 0.25.3, changes settings, updates with `--sig` | As `b3`; the copy made for the version change matches the files from before; every program names canvas-rgb and the version; `rollback --dry-run` says there is nothing to go back to |
| `d2` | `/FAIL=` prepare, copy, elevated and user, with `--scale` 100, 125 or 150 | Exit 7, 5, 10, 11; a report with no user or PC name; the address holds only the form, version and code. Needs a Setup compiled with `/DTestFailures` |
| `d3` | A standard account, "Run as administrator" with another account's password, a file held | Setup says where the report is and opens nothing itself; nothing on a Desktop |
| `d4` | A file held, so the copy is canceled | Exit 5, a clean report, no service and no process |
| `e1` | Uninstall leaves no program folder (#1142): fresh, after 0.25.3, with a file of your own, with OpenRGB open | The folder is gone, or holds only your file |
| `e4` | The last case of `e1` alone | As `e1` |
| `ga`, `gb` | Setup run as administrator, by an administrator or from a standard account (#1166) | The box says to double-click instead; nothing installed or changed |
| `gc` | A standard account double-clicks and gives an administrator's password | Installs; start with Windows and settings belong to the standard account |
| `ge` | `/VERYSILENT` and `/SILENT /UPDATE` from an administrator console | Exit 0, installed, no refusal |
| `gf` | UAC off, double-click | Installs and opens |

`b1` and `b2` take `--with-runtime`, for a release from before Setup fetched the runtime.
`d1` needs `--sig`; `d2`, `d4`, `c1` and `d3` take `--scale`. At 150 % the virtual screen is 1920x1080.
Open the pictures of `d2`, `c1` and `d4`: only they show whether a page is readable and uncut.

Not tested: a scene of the user's own across an update. A PC with no lights saves no scene, so `b3`
compares only the default one.

How it drives: `drive.py` runs inside the container. It reads the wizard's words and buttons through
`observe.ps1`, which runs elevated on the virtual PC's desktop, clicks through QEMU, and answers the
permission prompt with alt-y. Every wait has a limit that ends in a picture and a FAIL.

A program that will not start: read its exit code (`0xC0000135` is a missing DLL), then start it from
the Run box so that Windows names the file. Windows names one missing DLL at a time, so also list the
runtime names each `.exe` and `.dll` imports. An error box from a program stays on the screen after
its process is killed; click OK.

## What a virtual PC cannot show

The fan chip, RGB over SMBus, GPU fans, real USB devices, the pump display, sleep and resume,
anticheat, and Windows 10.
