# Dismiss fault

Method and path: POST / DELETE /api/v1/faults/{key}/dismiss.

Area: Settings and update.

## Request

**POST /api/v1/faults/{key}/dismiss**

Hides one hardware note on every viewer. The note comes back when its cause clears and then returns.

```sh
# Check who owns port 9430 first; see the Verify the listener before you send the token section of the getting-started page
curl -X POST -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:9430/api/v1/faults/<key>/dismiss"
```

```js
const response = await fetch("http://127.0.0.1:9430/api/v1/faults/<key>/dismiss", {
  method: "POST",
  headers: {
    Authorization: `Bearer ${token}`,
  },
});
const data = await response.json();
```

**DELETE /api/v1/faults/{key}/dismiss**

Shows a hidden hardware note again while its condition is still active.

```sh
# Check who owns port 9430 first; see the Verify the listener before you send the token section of the getting-started page
curl -X DELETE -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:9430/api/v1/faults/<key>/dismiss"
```

```js
const response = await fetch("http://127.0.0.1:9430/api/v1/faults/<key>/dismiss", {
  method: "DELETE",
  headers: {
    Authorization: `Bearer ${token}`,
  },
});
const data = await response.json();
```

## Types

**POST**

**Request body**: `none`.

No field list is published for this body.

**Answer body**: `JSON object`.

The fields the daemon sends: the hardware note was hidden.

| Field | Type | What it holds |
| --- | --- | --- |
| `ok` | `boolean` | True when the note was hidden. |

**DELETE**

**Request body**: `none`.

No field list is published for this body.

**Answer body**: `JSON object`.

The fields the daemon sends: the hardware note was shown again.

| Field | Type | What it holds |
| --- | --- | --- |
| `ok` | `boolean` | True when the note was shown again. |

| Path | Type | What it holds |
| --- | --- | --- |
| `key` | `string` | The dismissal key of the note to hide, read from the status response. |

## Route index

| Method / path | Body | Answer |
| --- | --- | --- |
| GET `/api/v1/config/export` | none | ExportBundle |
| POST `/api/v1/config/import` | ExportBundle | ConfigImported |
| POST `/api/v1/faults/{key}/dismiss` | none | JSON object |
| DELETE `/api/v1/faults/{key}/dismiss` | none | JSON object |
| POST `/api/v1/first-run/dismiss-zone-panel` | none | JSON object |
| POST `/api/v1/onboarding/complete` | none | JSON object |
| GET `/api/v1/settings` | none | Settings |
| PUT `/api/v1/settings` | Settings | Settings |
| POST `/api/v1/update/install` | InstallUpdateRequest | InstallUpdateResponse |

## Example

**POST**

Hides one hardware note on every viewer. The note comes back when its cause clears and then returns.

This route takes no request body.

**DELETE**

Shows a hidden hardware note again while its condition is still active.

This route takes no request body.
