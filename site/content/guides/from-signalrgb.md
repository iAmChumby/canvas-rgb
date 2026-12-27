---
title: Coming from SignalRGB
summary: What moves over, and what works differently.
order: 5
---

canvas-rgb is not affiliated with or endorsed by SignalRGB.

## Let one program have the lights

Two programs that both set your lights will fight over the colors.

- Setup can stop SignalRGB from starting with Windows. Uninstalling canvas-rgb puts that back.
- If SignalRGB is running when canvas-rgb opens, you see "SignalRGB has your lights." Quit SignalRGB from its icon next to the clock, then press **Check again**.

## Your effect files

SignalRGB effects are `.html` files, and canvas-rgb can run many of them.

1. Open **Effects** and press **Import**, or drop the file onto the page.
2. If canvas-rgb cannot run the file, it tells you why.

Some effects use things canvas-rgb does not have yet:

- Text drawn on the effect does not show.
- Pictures, shadows and clipping are missing.
- Effects you add cannot hear sound, see your screen or read sensors.
- Effects cannot use the internet.

[Writing an effect](https://iamchumby.github.io/canvas-rgb/docs/effects) lists exactly what works.

## What you set up again

Make your groups and pick effects on the **Scenes** page. Your SignalRGB layouts and settings do not move over. There is no effect store inside canvas-rgb.

Start with your [first scene](https://iamchumby.github.io/canvas-rgb/guides/first-scene).
