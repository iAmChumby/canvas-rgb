<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/banner-dark.png">
  <img alt="canvas-rgb: RGB software shouldn't take a gigabyte of RAM." src="docs/assets/banner-light.png">
</picture>

[![CI](https://github.com/iAmChumby/canvas-rgb/actions/workflows/ci.yml/badge.svg)](https://github.com/iAmChumby/canvas-rgb/actions/workflows/ci.yml)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-3b9bff)](LICENSE)
![Platform: Windows 11](https://img.shields.io/badge/platform-Windows%2011-0e0f11)
![Rust](https://img.shields.io/badge/built%20with-Rust-b45cff?logo=rust)
![Tauri 2](https://img.shields.io/badge/Tauri-2-ffb02e?logo=tauri)

**RGB software shouldn't take a gigabyte of RAM.** That changes now. canvas-rgb runs your lights,
fans, mouse and controller in a fraction of the memory.

[Download the latest release](https://github.com/iAmChumby/canvas-rgb/releases/latest) ·
[Site](https://iamchumby.github.io/canvas-rgb/)

## 819 MB before. 55 MB now.

| Same PC (Ryzen 7 7800X3D, Windows 11), one app at a time, 60 s each | RAM | CPU | Disk |
|---|---|---|---|
| **canvas-rgb** 0.1.0: lights, fans, pump display, mouse, controller | **55 MB** | **0.5%** | **117 MB** |
| SignalRGB, ZEUS CAST and the Attack Shark X6 app | 819 MB | 2.6% | 2.4 GB |
| Signal alone, with its background service switched off | 643 MB | 0.7% | 1.8 GB |

Canvas was driving the fan curves the whole time it was measured. The 8BitDo app never made the
table, so the real gap is wider. The editor adds about 360 MB while its window is open and gives
it back when you close it. Method and caveats live in [docs/benchmark.md](docs/benchmark.md).

## Your Signal effects run here

Same HTML files, drawn in Rust by an embedded script engine with no browser underneath. Drop one
into `%APPDATA%\canvas-rgb\effects\` and the daemon loads it within five seconds. Or run
`canvas-rgb effects import my-effect.html`, which checks the file before it copies it in.
[docs/effects.md](docs/effects.md) lists exactly which calls work.

## Lighting

Every device is a light, and a scene's groups each play their own effect, so one group can flow
across the case while another breathes on the RAM. Fifteen effects ship built in. Twelve are the
classics, from solid color to screen ambience and audio spectrum. The other three paint the case:
Ink Drop unfurls ink through still water, Wet Smear drags thick pigment into streaks, and Palette
Knife lays color on in slabs.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="site/public/shots/layout-dark.webp">
  <img alt="The canvas-rgb editor: the Scenes page, with four groups of lights, each playing its own effect." src="site/public/shots/layout-light.webp">
</picture>

## Fans

Curves, fixed speeds or BIOS control on each header, saved as named profiles. If the service shuts
down, panics or loses a temperature sensor for too long, BIOS gets back every fan canvas-rgb had
taken over. It takes turns at the fan chip with monitoring programs such as HWiNFO and FanControl;
one that keeps the chip for over 3 seconds sends the fans back to BIOS until it lets go.

Which fans canvas-rgb can set depends on the motherboard. On the MSI PRO B850-P WIFI it can set
every one. On 34 other listed MSI boards it can set only the fans that passed its fan test on that
board, and drives a motherboard fan only while it can read the CPU temperature. On every other
board it only reads the fan chip, and writes to it only to hand back fans it took over, or may have
when its record of them cannot be trusted. No fan is ever driven below its floor. Fan control runs on the NCT6687D chip through the
[PawnIO](https://github.com/namazso/PawnIO) driver. Without that driver or chip, an advanced setting
(off by default) controls the graphics card's fans alone.

Curves and hot limits can follow the CPU temperature on AMD and Intel processors, read through the
same driver. Nobody has tried the Intel reading on an Intel PC with Windows yet.

## Mouse and controller

Canvas sets the Attack Shark X6's DPI, polling rate, key response time, lighting and sleep options
through its 2.4G receiver. For the 8BitDo Ultimate 2 Wireless, Canvas maps the active profile's
four paddles and sets stick and trigger ranges through the 2.4G receiver or a USB cable (when the
pad has a saved profile). Over Bluetooth you see its buttons, sticks, triggers and battery; change
its settings on the receiver or a cable. For those jobs the makers' apps can stay closed. Firmware
updates, the mouse's button map, and the controller's other buttons and motor strengths still need
the maker's app. A controller with no saved profile gets its first one from the Peripherals page, saved to
the store of the mode it is in (XInput or DirectInput). Keeping a DirectInput save through a power cycle
and using it over Bluetooth come from reading the controller's firmware and are not yet tried on a
controller. After a power cycle the app says if the controller did not keep the last change; that note
lasts until the app restarts.

## For developers

- A local API on `127.0.0.1:9430`. Every route except status needs the API token; the live preview
  sockets take it in the address.
- The `canvas-rgb` CLI has a command for every operation of that API: lights, scenes, effects,
  stacks, patterns, fans, displays, peripherals, audio, settings and the live previews. With
  `--json`, almost every command answers in JSON for a script to read. The
  [CLI reference](site/content/docs/cli.md) lists them all.
- New devices are adapters, a Rust module behind one of the three adapter traits in
  `crates/canvas-proto/src/traits.rs`. [docs/adapters.md](docs/adapters.md) walks through one.
- An effect is one HTML file. `canvas-rgb effects check my-effect.html` checks whether it loads,
  runs without errors, and draws more than black (add `--strict` for the shipped-effect bar). The repo ships an agent skill for
  writing them in `.agents/skills/canvas-rgb-effect`.
- An agent can build a scene for you with the skill in
  [`.agents/skills/canvas-rgb-scene/SKILL.md`](.agents/skills/canvas-rgb-scene/SKILL.md). It saves
  a new scene, leaves your lights on the scene they had, and can undo what it made. Setup puts both
  skills in the `skills` folder where Canvas is installed.

## Install

Grab `canvas-rgb-setup-<version>.exe` from the
[latest release](https://github.com/iAmChumby/canvas-rgb/releases/latest) and run it. The setup
file is not signed yet, so Windows warns about it. In "Windows protected your PC", choose More
info, then Run anyway. If Windows Smart App Control is on, it blocks unsigned apps and offers no
way past. Check the SHA-256 on the release page or the
[site](https://iamchumby.github.io/canvas-rgb/#install) before you run the file. See the
[Code signing policy](https://iamchumby.github.io/canvas-rgb/code-signing/). Windows 11 only.

Setup looks for Signal and PawnIO first and only asks about what it finds or misses. Its
uninstaller hands the fans back to BIOS before it removes a single file. For a silent install:

```powershell
canvas-rgb-setup-<version>.exe /SILENT /SIGNALRGB=Y /PAWNIO="C:\path\PawnIO_setup.exe"
```

Start it from a normal (not administrator) shell. Setup asks for permission itself.

### Developer build

You need Rust and Node.js. Install the editor's packages once, then run the plan first: it prints
every step and changes nothing.

```
npm --prefix app/web ci
installer\setup.cmd -WhatIf
installer\setup.cmd
```

One admin prompt. The script builds canvas-rgb, downloads OpenRGB and checks its SHA-256 before
anything runs. Fan control needs PawnIO, which isn't bundled: pass the installer you downloaded
with `-PawnIoInstaller`. `installer\uninstall.cmd` hands the fans it controls back to BIOS, then removes the
service, the install folder and the startup entries.

To build the setup wizard yourself, run `tools\build-installer.ps1`. It needs Inno Setup 6, the
editor's packages, and `cargo-about` (the version `.github/workflows/release.yml` installs).

## Hardware

Canvas is built and tested on an MSI B850 board with Mystic Light ARGB and an NCT6687D fan chip,
ENE RAM, a MonsGeek keyboard, a HyperX QuadCast S, a GAMDIAS CHIONE pump display, an Attack Shark
X6 and an 8BitDo Ultimate 2. The MonsGeek keyboard has its own adapter. Other lighting goes through
[OpenRGB](https://codeberg.org/OpenRGB/OpenRGB), so what OpenRGB supports should light up here too.

Something wrong on your rig?
[Open an issue](https://github.com/iAmChumby/canvas-rgb/issues/new/choose) with the steps, what you
expected and what you saw. Got an idea or a question?
[Start a discussion](https://github.com/iAmChumby/canvas-rgb/discussions).

Own a device or board Canvas lacks? Pull requests are open for hardware support
([CONTRIBUTING.md](CONTRIBUTING.md)).

## Why Canvas exists

Signal and ZEUS CAST ran every day on the PC this was built for, one for the lights and one for the
pump display, and between them they held most of a gigabyte. The 8BitDo and Attack Shark apps were
bad enough that they never got opened, so the paddles and the mouse settings sat out of reach.

A gaming PC should spend its memory on games. Canvas took over every one of those jobs and runs
them in 55 MB.

## Thanks

Most of this hardware never shipped with docs. OpenRGB, Hypercolor, PawnIO, ATKsoft, the 8BitDo
Linux project, SDL and others cracked it first, and Canvas builds on what they found.
[docs/thanks.md](docs/thanks.md) credits each one.

## License

Apache-2.0. [NOTICE](NOTICE) lists the code and research Canvas builds on.
