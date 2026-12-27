---
title: Troubleshooting
summary: What to try first, and how to report a problem.
order: 6
---

## The app says canvas-rgb is not answering

The background service may still be starting. Wait a minute. If the message stays, restart your PC.

If it keeps coming back, save diagnostics and report it, as shown below.

## A light or device is missing

1. Open **Help and About**.
2. Read **Why isn't my device here?** and follow its fixes from the top.
3. Press **Rescan devices**.

Other light programs can hold on to a device. Quit them, then rescan.

## The lights are dark or stuck

- Press **Resume lights** if you paused them.
- Check the group's **Brightness** on the **Scenes** page.
- Open **Help and About** and press **Restart canvas-rgb in safe start**. Safe start keeps the lights off and leaves the fans with your motherboard. Press **Restart canvas-rgb normally** to come back.

## An update made things worse

1. Open **Help and About** and press **Release notes for this version**.
2. If the page offers a button that starts with **Go back to**, press it.

The app asks which settings to use. Both copies are kept.

## Report a problem

1. Open **Help and About**.
2. Press **Save diagnostics**. You get a zip file with names and device ids replaced.
3. Press **Report issue**. Your browser opens a new report with some facts filled in.
4. Drag the zip file into the report. Nothing is sent until you post it. You need a free GitHub account.

## For people who like typing

Open a new terminal window.

`canvas-rgb status` says what the app is doing.

`canvas-rgb diag bundle` saves the diagnostics zip, also when the background service is stopped. It tells you where the file went.
