---
title: Fans
summary: See your fan speeds, and what canvas-rgb will and will not change.
order: 4
---

## What you need

Fan control works through a small free driver called PawnIO and one kind of motherboard chip, the NCT6687D. Run Setup again to add PawnIO.

## Most motherboards are read only

Writing to the wrong spot on a motherboard could misbehave. So canvas-rgb changes fans only on a motherboard whose fan layout has been checked.

On any other motherboard the **Fans** page shows your speeds and temperatures and says **Read only**. Your fans stay with your motherboard's own settings. No button in the app checks a motherboard yet.

## If your motherboard is checked

A header is a fan plug on your motherboard. Click one and choose:

- **BIOS**: your motherboard decides the speed.
- **Fixed %**: one steady speed.
- **Curve**: the fan speeds up as your PC gets warmer.

A profile is a saved set of fan settings. Press **Save** to keep your changes in the chosen profile.

## Safety limits

- A fan that canvas-rgb controls never runs below 20% of full speed.
- When your PC runs hot, canvas-rgb raises the fans it controls.
- When canvas-rgb stops, it gives the fans back to your motherboard.

## Graphics card fans

If there are no motherboard fan readings, the page may show a switch: **Advanced: graphics fans without a motherboard chip**. It is off until you turn it on. It lets canvas-rgb set your graphics card's fans.
