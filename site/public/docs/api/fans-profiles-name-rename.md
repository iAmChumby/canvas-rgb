# Rename a fan profile

Method and path: PUT /api/v1/fans/profiles/{name}/rename.

Area: Fans.

## Request

**PUT /api/v1/fans/profiles/{name}/rename**

Renames a named fan profile in one step: the active profile stays active under its new name, and a taken name or an older revision leaves every profile as it was. Answers the renamed profile with its new revision.

```sh
# Check who owns port 9430 first; see the Verify the listener before you send the token section of the getting-started page
curl -X PUT -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" -d '{"name":"Gaming"}' "http://127.0.0.1:9430/api/v1/fans/profiles/<name>/rename"
```

```js
const response = await fetch("http://127.0.0.1:9430/api/v1/fans/profiles/<name>/rename", {
  method: "PUT",
  headers: {
    Authorization: `Bearer ${token}`,
    "Content-Type": "application/json",
  },
  body: JSON.stringify({"name":"Gaming"}),
});
const data = await response.json();
```

## Types

**PUT**

**Request body**: `FanProfileName`.

| Field | Type | What it holds |
| --- | --- | --- |
| `name` | `string` | The name of the fan profile. |

**Answer body**: `FanProfile`.

| Field | Type | What it holds |
| --- | --- | --- |
| `name` | `string` | The name of the fan profile. |
| `rev` | `number` | Goes up by one with every saved change. A write names the `rev` it was made from as `expected_rev`, and a stale one is refused Optional. |
| `headers` | `an object keyed by text, with FanMode values` | The mode of each fan header, by header id. Headers that are not listed stay on BIOS. |

| Query | Type | What it holds |
| --- | --- | --- |
| `expected_rev` | `number` | The rev the written document was made from, read from its last GET. A save from an older one answers 409 with the error stale and the document as it is now in current; leave it out to save anyway, as the command line does. |

| Path | Type | What it holds |
| --- | --- | --- |
| `name` | `string` | The name of the saved item the route names. |

## Route index

| Method / path | Body | Answer |
| --- | --- | --- |
| GET `/api/v1/fans` | none | FansStatus |
| PUT `/api/v1/fans/gpu-without-board` | PutGpuFansWithoutBoard | FansStatus |
| PATCH `/api/v1/fans/headers/{h}` | FanMode | JSON object |
| PUT `/api/v1/fans/headers/{h}/availability` | PutFanHeaderAvailability | JSON object |
| PUT `/api/v1/fans/hot` | HotLimits | FansStatus |
| GET `/api/v1/fans/profile` | none | FanProfileName |
| PATCH `/api/v1/fans/profile` | FanProfileName | FanProfileName |
| GET `/api/v1/fans/profiles/{name}` | none | FanProfile |
| PUT `/api/v1/fans/profiles/{name}` | FanProfile | FanProfile |
| DELETE `/api/v1/fans/profiles/{name}` | none | JSON object |
| PUT `/api/v1/fans/profiles/{name}/rename` | FanProfileName | FanProfile |
| POST `/api/v1/fans/test` | FanTestAction | JSON object |

## Example

**PUT**

Renames a named fan profile in one step: the active profile stays active under its new name, and a taken name or an older revision leaves every profile as it was. Answers the renamed profile with its new revision.

```json
{
  "name": "Gaming"
}
```
