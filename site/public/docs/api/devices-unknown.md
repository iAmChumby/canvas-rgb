# Unsupported devices

Method and path: GET /api/v1/devices/unknown.

Area: Devices and lights.

## Request

**GET /api/v1/devices/unknown**

Lists unsupported HID devices via Windows HID enumeration (`hidapi` opens each interface with zero desired access — metadata only — queries attributes, caps and strings, and closes it; canvas-rgb drops serial numbers, device paths and manufacturer strings unread and sends no reports).

```sh
# Check who owns port 9430 first; see the Verify the listener before you send the token section of the getting-started page
curl -X GET -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:9430/api/v1/devices/unknown"
```

```js
const response = await fetch("http://127.0.0.1:9430/api/v1/devices/unknown", {
  method: "GET",
  headers: {
    Authorization: `Bearer ${token}`,
  },
});
const data = await response.json();
```

## Types

**GET**

**Request body**: `none`.

No field list is published for this body.

**Answer body**: `UnknownDevicesResponse`.

| Field | Type | What it holds |
| --- | --- | --- |
| `devices` | `array of UnknownDevice` | Unsupported HID devices that look like RGB candidates. |
| `other` | `array of UnknownDevice` | Ambiguous unsupported HID devices shown under Other devices. |

## Route index

| Method / path | Body | Answer |
| --- | --- | --- |
| GET `/api/v1/devices` | none | DevicesResponse |
| POST `/api/v1/devices/{id}/identify` | IdentifyRequest | JSON object |
| PUT `/api/v1/devices/{id}/white-balance` | WhiteBalance | WhiteBalances |
| DELETE `/api/v1/devices/{id}/white-balance` | none | WhiteBalances |
| PATCH `/api/v1/devices/{id}/zones/{zone}` | PatchZone | JSON object |
| GET `/api/v1/devices/unknown` | none | UnknownDevicesResponse |
| GET `/api/v1/hardware` | none | HardwareReport |
| GET `/api/v1/lights` | none | LightsResponse |
| PATCH `/api/v1/lights/{id}` | LightPatch | LightView |
| DELETE `/api/v1/lights/{id}` | none | LightDeleted |
| POST `/api/v1/lights/flash` | FlashRequest | JSON object |
| GET `/api/v1/white-balance` | none | WhiteBalances |

## Example

**GET**

Lists unsupported HID devices via Windows HID enumeration (`hidapi` opens each interface with zero desired access — metadata only — queries attributes, caps and strings, and closes it; canvas-rgb drops serial numbers, device paths and manufacturer strings unread and sends no reports).

This route takes no request body.
