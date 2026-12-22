# Safe start

Method and path: PUT /api/v1/safe-start.

Area: Other.

## Request

**PUT /api/v1/safe-start**

Enters or leaves safe start. The daemon answers first, then the service restarts it in the asked mode; asking for the mode already in force changes nothing.

```sh
# Check who owns port 9430 first; see the Verify the listener before you send the token section of the getting-started page
curl -X PUT -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" -d '{"mode":"normal"}' "http://127.0.0.1:9430/api/v1/safe-start"
```

```js
const response = await fetch("http://127.0.0.1:9430/api/v1/safe-start", {
  method: "PUT",
  headers: {
    Authorization: `Bearer ${token}`,
    "Content-Type": "application/json",
  },
  body: JSON.stringify({"mode":"normal"}),
});
const data = await response.json();
```

## Types

**PUT**

**Request body**: `SafeStartPut`.

| Field | Type | What it holds |
| --- | --- | --- |
| `mode` | `SafeStartMode` | The mode to restart in: normal or safe. |

**Answer body**: `SafeStartAnswer`.

| Field | Type | What it holds |
| --- | --- | --- |
| `mode` | `SafeStartMode` | The mode that was asked for |
| `restarting` | `boolean` | True when the daemon is about to restart in that mode; false when it was already in force |

## Route index

| Method / path | Body | Answer |
| --- | --- | --- |
| PUT `/api/v1/safe-start` | SafeStartPut | SafeStartAnswer |

## Example

**PUT**

Enters or leaves safe start. The daemon answers first, then the service restarts it in the asked mode; asking for the mode already in force changes nothing.

```json
{
  "mode": "normal"
}
```
