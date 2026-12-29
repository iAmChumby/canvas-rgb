# 8BitDo Ultimate 2 Wireless over Bluetooth LE

Read-only study for #566. `tools/ble-list.ps1` was run on a real controller on 2026-12-28; the listing is below.

## What is known so far

From the 2026-11-26 capture in #566 and `crates/canvas-adapters/src/eightbitdo_ultimate2/mod.rs`:

- Over Bluetooth, the pad pairs as a Bluetooth LE device and uses HID over GATT (`00001812-0000-1000-8000-00805f9b34fb`).
- It reports the DInput product id `2DC8:6012`. The adapter tells it apart from a cabled DInput pad by the HID-over-GATT service GUID in the Windows collection path (`is_bluetooth_path`).
- Windows exposes one HID gamepad collection (`usage page 0x0001`, `usage 0x0005`) and no vendor collection.
- Input report `0x01` is 34 bytes at about 120 Hz and carries the hat, sticks, triggers, buttons, battery level (byte 14, low 7 bits; charging bit 7 is from SDL's layout and was not seen set), and motion sensors (bytes 15-26). The HID report descriptor is 128 bytes.
- Output report `0x05` (page `0x0F`, usage `0x70`, 4 bytes) is the only host-to-device HID report in that descriptor. The pad's firmware (1.10) takes it as vibration: byte 1 left, byte 2 right, two unused, and it runs until the next report. Not tried on a pad.
- The adapter does not read or change settings over Bluetooth (`BLUETOOTH_NO_SETTINGS`). Stick rings are listed only in the XInput personality (`2DC8:310B`).
- One non-standard GATT service appears in `docs/adapters.md`: `00010203-0405-0607-0809-0a0b0c0d1912`.
  - It is the radio chip maker's (Telink) firmware-update service. The same two ids, service `...1912` and characteristic `...2b12`, are in the pad's firmware 1.09 and 1.10; the ids 8BitDo's phone app uses to change settings on other pads (`...1910`, `...2b11`) are in neither.
  - Its write handler in firmware 1.10 takes update blocks and commands only, and nothing it calls reaches the settings. **Never write to it:** a wrong write can break the pad.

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

## Results (2026-12-28, one real controller, read-only)

Six services. The listing took 0.9 s.

| Service | Characteristic | Properties | Value / note |
|---|---|---|---|
| `1800` Generic Access | `2A00` Device Name | Read, Notify | `8BitDo Ultimate 2 Wireless` |
| | `2A01` Appearance | Read | `00 00` |
| | `2A04` Preferred Connection Parameters | Read | `14 00 28 00 00 00 E8 03` (25 to 50 ms interval, no latency, 10 s timeout) |
| `1801` Generic Attribute | `2A05` Service Changed | Indicate | not read: no Read property |
| `180A` Device Information | `2A50` PnP ID | Read | `12 C8 2D 12 60 01 00` (USB vendor `2DC8`, product `6012`, version 1; the first byte should be `01` or `02`, and is `12`) |
| `1812` Human Interface Device | | | Windows refuses to list it: `AccessDenied` (it holds the service for its own gamepad driver) |
| `180F` Battery | `2A19` Battery Level | Read, Notify | `62` (98 %) |
| `00010203-0405-0607-0809-0a0b0c0d1912` | | | `AccessDenied`: its characteristics cannot be listed this way |

The Device Information service has no firmware version, serial number or maker name.

## Open questions

- Why Windows answers `AccessDenied` when a program asks for the private service's characteristics: **not known**.
- Whether Windows lets a program send the vibration report (`0x05`) over Bluetooth: **not known**.
- Whether the stick and trigger ranges and the ring lights of the stored DInput profile count over Bluetooth: **not known**. Its button map, macros and vibration strengths do, by the firmware.

Settled from the firmware (1.10): settings and profiles cannot be read or changed over Bluetooth. No report and no service reaches them. They need the 2.4G receiver or a USB cable.
