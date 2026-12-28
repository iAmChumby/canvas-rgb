# Found hardware

Method and path: GET /api/v1/hardware.

Area: Devices and lights.

## Request

**GET /api/v1/hardware**

Reports what canvas-rgb found on this PC and what it can control. Built from held state without opening devices, starting a scan or writing anything, with no serial numbers or Bluetooth addresses.

```sh
# Check who owns port 9430 first; see the Verify the listener before you send the token section of the getting-started page
curl -X GET -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:9430/api/v1/hardware"
```

```js
const response = await fetch("http://127.0.0.1:9430/api/v1/hardware", {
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

**Answer body**: `HardwareReport`.

| Field | Type | What it holds |
| --- | --- | --- |
| `board` | `string or null` | The motherboard product name reported by Windows, when readable. Optional. |
| `offline` | `boolean` | True when the command line fell back to Windows' listing because the background service did not answer. Optional. |
| `note` | `string or null` | A note qualifying the whole report, for example when only Windows' listing is shown. Optional. |
| `rows` | `array of HardwareRow` | One row per found hardware item or category, with what works and what does not. |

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

Reports what canvas-rgb found on this PC and what it can control. Built from held state without opening devices, starting a scan or writing anything, with no serial numbers or Bluetooth addresses.

This route takes no request body.
