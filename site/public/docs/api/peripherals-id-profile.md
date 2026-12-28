# Create peripheral profile

Method and path: POST /api/v1/peripherals/{id}/profile.

Area: Displays and peripherals.

## Request

**POST /api/v1/peripherals/{id}/profile**

Creates a first saved profile on a controller whose fresh read shows a blank image. Saves and verifies a copy of the old image first, writes the default profile, reads it back byte for byte, and restores the copy if anything does not match.

```sh
# Check who owns port 9430 first; see the Verify the listener before you send the token section of the getting-started page
curl -X POST -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" -d '{"dry_run":true}' "http://127.0.0.1:9430/api/v1/peripherals/<id>/profile"
```

```js
const response = await fetch("http://127.0.0.1:9430/api/v1/peripherals/<id>/profile", {
  method: "POST",
  headers: {
    Authorization: `Bearer ${token}`,
    "Content-Type": "application/json",
  },
  body: JSON.stringify({"dry_run":true}),
});
const data = await response.json();
```

## Types

**POST**

**Request body**: `Bytes`.

A free-form JSON object.

**Answer body**: `CreateProfileResponse`.

| Field | Type | What it holds |
| --- | --- | --- |
| `created` | `boolean` | True when the profile was written and read back byte for byte; false for a dry run |
| `mode` | `string` | The mode the controller reported and the new profile keeps (for example, `"DInput"`) |
| `backup` | `string` | The file name of the backup copy kept in `peripheral-backups/`, when one was saved Optional. |
| `message` | `string` | What happened, in plain words for the person |

| Path | Type | What it holds |
| --- | --- | --- |
| `id` | `string` | The id of the controller to create a first saved profile on. |

## Route index

| Method / path | Body | Answer |
| --- | --- | --- |
| GET `/api/v1/displays` | none | array of DisplayStatus |
| PUT `/api/v1/displays/{id}` | DisplayConfig | DisplayConfig |
| DELETE `/api/v1/displays/{id}` | none | JSON object |
| PUT `/api/v1/displays/{id}/value` | SetDisplayValue | SetDisplayValue |
| GET `/api/v1/peripherals` | none | PeripheralsResponse |
| GET `/api/v1/peripherals/{id}` | none | PeripheralDetail |
| PATCH `/api/v1/peripherals/{id}` | Props | Props |
| PUT `/api/v1/peripherals/{id}/access` | PeripheralAccess | PeripheralAccess |
| POST `/api/v1/peripherals/{id}/profile` | Bytes | CreateProfileResponse |
| GET `/api/v1/peripherals/{id}/read` | none | ReadProgress |

## Example

**POST**

Creates a first saved profile on a controller whose fresh read shows a blank image. Saves and verifies a copy of the old image first, writes the default profile, reads it back byte for byte, and restores the copy if anything does not match.

```json
{
  "dry_run": true
}
```
