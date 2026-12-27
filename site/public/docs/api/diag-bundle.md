# Diagnostics bundle

Method and path: GET / POST /api/v1/diag/bundle.

Area: Diagnostics.

## Request

**GET /api/v1/diag/bundle**

Lists the files and sizes a diagnostics zip would hold, before anything is written. Every file is scrubbed and every device id is given a per-bundle alias when the zip is written; `service_logs` says why the machine-wide logs are not included. Nothing is saved by this request.

```sh
# Check who owns port 9430 first; see the Verify the listener before you send the token section of the getting-started page
curl -X GET -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:9430/api/v1/diag/bundle"
```

```js
const response = await fetch("http://127.0.0.1:9430/api/v1/diag/bundle", {
  method: "GET",
  headers: {
    Authorization: `Bearer ${token}`,
  },
});
const data = await response.json();
```

**POST /api/v1/diag/bundle**

Writes the diagnostics zip to the app's one diagnostics folder and answers with its path, the file list, how many names and device ids were replaced and why the service logs were included or not. A destination cannot be chosen in the body: an existing zip is never overwritten. The API token is never in the zip, and the machine-wide log folder is only read: never written, deleted or adopted.

```sh
# Check who owns port 9430 first; see the Verify the listener before you send the token section of the getting-started page
curl -X POST -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:9430/api/v1/diag/bundle"
```

```js
const response = await fetch("http://127.0.0.1:9430/api/v1/diag/bundle", {
  method: "POST",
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

**Answer body**: `DiagBundle`.

| Field | Type | What it holds |
| --- | --- | --- |
| `path` | `string or null` | Where the zip was written. `null` for the `GET` preview Optional. |
| `files` | `array of DiagFile` | The files in the zip, with their names inside it and their sizes before scrubbing. The GET answer lists them without writing anything. |
| `replaced` | `number` | How many names, paths and device ids the scrub replaced. 0 for the `GET` preview |
| `service_logs` | `string or null` | Why the service logs are not included, when they are not (a refused folder, a reparse point, a read error). `null` when they are included Optional. |

**POST**

**Request body**: `none`.

No field list is published for this body.

**Answer body**: `DiagBundle`.

| Field | Type | What it holds |
| --- | --- | --- |
| `path` | `string or null` | Where the zip was written. `null` for the `GET` preview Optional. |
| `files` | `array of DiagFile` | The files in the zip, with their names inside it and their sizes before scrubbing. The GET answer lists them without writing anything. |
| `replaced` | `number` | How many names, paths and device ids the scrub replaced. 0 for the `GET` preview |
| `service_logs` | `string or null` | Why the service logs are not included, when they are not (a refused folder, a reparse point, a read error). `null` when they are included Optional. |

## Route index

| Method / path | Body | Answer |
| --- | --- | --- |
| GET `/api/v1/diag/bundle` | none | DiagBundle |
| POST `/api/v1/diag/bundle` | none | DiagBundle |
| GET `/api/v1/diag/check` | none | DiagReport |
| POST `/api/v1/diag/fail-sensor` | FailSensorRequest | JSON object |
| GET `/api/v1/diag/readback` | none | ReadbackResponse |

## Example

**GET**

Lists the files and sizes a diagnostics zip would hold, before anything is written. Every file is scrubbed and every device id is given a per-bundle alias when the zip is written; `service_logs` says why the machine-wide logs are not included. Nothing is saved by this request.

This route takes no request body.

**POST**

Writes the diagnostics zip to the app's one diagnostics folder and answers with its path, the file list, how many names and device ids were replaced and why the service logs were included or not. A destination cannot be chosen in the body: an existing zip is never overwritten. The API token is never in the zip, and the machine-wide log folder is only read: never written, deleted or adopted.

This route takes no request body.
