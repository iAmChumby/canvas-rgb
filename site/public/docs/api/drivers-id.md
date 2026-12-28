# Switch untested driver

Method and path: PUT /api/v1/drivers/{id}.

Area: Other.

## Request

**PUT /api/v1/drivers/{id}**

Switches an untested driver on or off for the device's current firmware release. Refuses with 409 when OpenRGB has a device of the same maker that cannot be told apart.

```sh
# Check who owns port 9430 first; see the Verify the listener before you send the token section of the getting-started page
curl -X PUT -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" -d '{"on":true}' "http://127.0.0.1:9430/api/v1/drivers/<id>"
```

```js
const response = await fetch("http://127.0.0.1:9430/api/v1/drivers/<id>", {
  method: "PUT",
  headers: {
    Authorization: `Bearer ${token}`,
    "Content-Type": "application/json",
  },
  body: JSON.stringify({"on":true}),
});
const data = await response.json();
```

## Types

**PUT**

**Request body**: `SetDriverRequest`.

| Field | Type | What it holds |
| --- | --- | --- |
| `on` | `boolean` | True to switch the driver on for the current firmware release, false to switch it off. |

**Answer body**: `UntestedDriverInfo`.

| Field | Type | What it holds |
| --- | --- | --- |
| `id` | `string` | Stable id of the untested driver. |
| `name` | `string` | Human-readable name of the device. |
| `vendor` | `string` | Maker name used to detect unmatched OpenRGB devices. |
| `vid` | `number` | The USB vendor id. |
| `pid` | `number` | The USB product id. |
| `release` | `number` | Current firmware release number reported by Windows HID enumeration |
| `on` | `boolean` | True only when this driver is switched on for this exact firmware release |
| `waiting` | `boolean` | True while it is off but saved as on, for the release that is present or while the device is unplugged: it comes on by itself, or at the next start. Turning it off ends that |
| `changed_from_release` | `number or null` | Previous saved firmware release when the device's release changed since it was turned on Optional. |
| `tested` | `boolean` | True when this release is listed as tested by a user |
| `blocked_reason` | `string or null` | Why turning on is currently refused (for example an unmatched OpenRGB device of the same maker) Optional. |
| `last_error` | `string or null` | Last error from opening the driver, sending a packet, or saving state Optional. |

| Path | Type | What it holds |
| --- | --- | --- |
| `id` | `string` | The id of the item the route names. |

## Route index

| Method / path | Body | Answer |
| --- | --- | --- |
| PUT `/api/v1/drivers/{id}` | SetDriverRequest | UntestedDriverInfo |

## Example

**PUT**

Switches an untested driver on or off for the device's current firmware release. Refuses with 409 when OpenRGB has a device of the same maker that cannot be told apart.

```json
{
  "on": true
}
```
