# Untested drivers

Method and path: GET /api/v1/drivers.

Area: Other.

## Request

**GET /api/v1/drivers**

Lists untested drivers whose HID device is currently present in Windows' read-only HID enumeration. Off means unopened; empty when no shipped driver matches.

```sh
# Check who owns port 9430 first; see the Verify the listener before you send the token section of the getting-started page
curl -X GET -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:9430/api/v1/drivers"
```

```js
const response = await fetch("http://127.0.0.1:9430/api/v1/drivers", {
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

**Answer body**: `DriversResponse`.

| Field | Type | What it holds |
| --- | --- | --- |
| `drivers` | `array of UntestedDriverInfo` | Untested drivers whose HID device is currently present. |

## Route index

| Method / path | Body | Answer |
| --- | --- | --- |
| GET `/api/v1/drivers` | none | DriversResponse |

## Example

**GET**

Lists untested drivers whose HID device is currently present in Windows' read-only HID enumeration. Off means unopened; empty when no shipped driver matches.

This route takes no request body.
