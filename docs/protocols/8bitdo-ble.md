# 8BitDo Ultimate 2 Wireless over Bluetooth LE

Read-only study for #566. The script in `tools/ble-list.ps1` has not been run on a real controller yet.

## What is known so far

From the 2026-11-26 capture in #566 and `crates/canvas-adapters/src/eightbitdo_ultimate2/mod.rs`:

- Over Bluetooth, the pad pairs as a Bluetooth LE device and uses HID over GATT (`00001812-0000-1000-8000-00805f9b34fb`).
- It reports the DInput product id `2DC8:6012`. The adapter tells it apart from a cabled DInput pad by the HID-over-GATT service GUID in the Windows collection path (`is_bluetooth_path`).
- Windows exposes one HID gamepad collection (`usage page 0x0001`, `usage 0x0005`) and no vendor collection.
- Input report `0x01` is 34 bytes at about 120 Hz and carries the hat, sticks, triggers, buttons, battery level (byte 14, low 7 bits; charging bit 7 is from SDL's layout and was not seen set), and motion sensors (bytes 15-26). The HID report descriptor is 128 bytes.
- Output report `0x05` (page `0x0F`, usage `0x70`, 4 bytes) is the only host-to-device HID report in that descriptor; its exact meaning is not known yet (most likely rumble magnitude).
- The adapter does not read or change settings over Bluetooth (`BLUETOOTH_NO_SETTINGS`). Stick rings are listed only in the XInput personality (`2DC8:310B`).
- One non-standard GATT service appears in `docs/adapters.md`: `00010203-0405-0607-0809-0a0b0c0d1912`.
  - Vendor ownership of that UUID: **not known yet**.
  - Whether it carries settings, profiles, or firmware updates: **not known yet**.
  - One public device dump mentions a characteristic described as "OTA" under the same UUID, so a write there could brick the pad.

## What `tools/ble-list.ps1` reads

- Lists services, characteristics, properties, and descriptors for one paired Bluetooth LE device (default name: `8BitDo Ultimate 2 Wireless`).
- Reads a characteristic value only when the characteristic has the `Read` property.
- Never writes, never subscribes to notify or indicate (which writes the CCCD descriptor), and never pairs, unpairs, or changes any setting.
- Lists characteristics under `00010203-0405-0607-0809-0a0b0c0d1912` without reading their values unless `-ReadPrivate` is passed.
- Names `Serial Number String` (`0x2A25`) and `System ID` (`0x2A23`) and never reads their values.
- Reads descriptors (such as `0x2901` User Description, `0x2902` CCCD, `0x2908` Report Reference) once each with a timeout.
- Masks Bluetooth addresses, device ID paths, and any sensitive string as `[address]`.
- Uses no retry loops, enforces a per-read timeout (default 5 s) and a 60 s total limit, and exits with code `2` if the pad is not paired or is asleep / unreachable.

## How to run it

Wake the pad over Bluetooth (paired to this PC), then run in **Windows PowerShell 5.1** from the repository root:

```powershell
powershell -NoProfile -File tools/ble-list.ps1
```

To also read values of readable characteristics inside `00010203-0405-0607-0809-0a0b0c0d1912` (still strictly read-only):

```powershell
powershell -NoProfile -File tools/ble-list.ps1 -ReadPrivate
```

If the paired device uses a different display name in Windows Bluetooth settings, pass `-DeviceName "<name>"`.

## Results (not run yet)

Paste the sanitized output summary below after running with the owner at the PC. Keep `[address]` placeholders in place.

| Service UUID | Characteristic UUID | Name | Properties | Descriptors | Value / Note |
|---|---|---|---|---|---|
| | | | | | |

## Open questions

- Which services and characteristics does the real controller expose over GATT? **Not known yet.**
- Does `00010203-0405-0607-0809-0a0b0c0d1912` belong to 8BitDo or the BLE radio stack, and is it firmware update (OTA), config, or both? **Not known yet.**
- Can settings or profiles ever be read or changed over Bluetooth? **Not known yet.** Any write would be a separate decision after reviewing what the read-only listing finds.
