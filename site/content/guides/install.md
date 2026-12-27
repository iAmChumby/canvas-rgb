---
title: Install
summary: Get canvas-rgb onto a Windows 11 PC.
order: 1
---

## Before you start

- You need Windows 11. Setup stops on Windows 10 and changes nothing.
- Stay connected to the internet. Setup downloads a few parts it needs.
- You need to be able to say yes when Windows asks for administrator permission.

## Download and run Setup

1. Open the [latest release page](https://github.com/iAmChumby/canvas-rgb/releases/latest).
2. Download the file whose name starts with `canvas-rgb-setup` and ends in `.exe`.
3. Open the file.

## The Windows warning

The setup file is not signed yet. Windows cannot tell who made it, so it warns you.

1. You see a blue box that says "Windows protected your PC".
2. Press **More info**.
3. Press **Run anyway**.

If a Windows feature called Smart App Control is on, it blocks the file. It gives no way past.

Only run a file from the release page. The release page shows a fingerprint called SHA-256. The [code signing page](https://iamchumby.github.io/canvas-rgb/code-signing/) says how to compare it with your file.

## Answer Setup's questions

Setup asks only about things it finds or misses on your PC.

- You agree to the license and pick a folder.
- If SignalRGB is on your PC, Setup asks about it. Both programs control the same lights. Tick the box to stop SignalRGB from starting with Windows.
- Setup may ask about fan control. It needs a small free driver called PawnIO. You can choose **Skip fan control for now** and add it later by running Setup again.
- Press **Install**, then **Finish**. Leave **Launch canvas-rgb** ticked.

## What you now have

- The canvas-rgb app, with an icon next to the clock.
- A background service that runs your lights and fans. It starts with Windows.
- OpenRGB, a free program that talks to many light controllers.
- A `canvas-rgb` command for people who like typing commands.

## The first time it opens

The app greets you and looks for your lights.

1. Press **Continue to setup**, or **Set up later**.
2. If your lights are missing, press **Nothing lit up?** and follow the steps.

Next, make your [first scene](https://iamchumby.github.io/canvas-rgb/guides/first-scene).
