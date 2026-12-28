# Fan test

Method and path: POST /api/v1/fans/test.

Area: Fans.

## Request

**POST /api/v1/fans/test**

Advances the fan test. Starting requires a single-use administrator ticket written by the elevated service helper; canceling stops a running test and saves nothing. Progress is reported under `test` in the fans status.

```sh
# Check who owns port 9430 first; see the Verify the listener before you send the token section of the getting-started page
curl -X POST -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" -d '{"action":"cancel"}' "http://127.0.0.1:9430/api/v1/fans/test"
```

```js
const response = await fetch("http://127.0.0.1:9430/api/v1/fans/test", {
  method: "POST",
  headers: {
    Authorization: `Bearer ${token}`,
    "Content-Type": "application/json",
  },
  body: JSON.stringify({"action":"cancel"}),
});
const data = await response.json();
```

## Types

**POST**

**Request body**: `FanTestAction`.

One of: "start", "run_next", "answer", "cancel".

| Field | Type | What it holds |
| --- | --- | --- |
| `action` | `"start" or "run_next" or "answer" or "cancel"` | Which fan test step to send. |
| `answer` | `FanTestAnswer` | What the person heard or saw during the round, required when action is answer. Optional. |

**Answer body**: `JSON object`.

The fields of `FansStatus`, the fan status after the action. When the status cannot be read again, the answer carries only `ok`.

| Field | Type | What it holds |
| --- | --- | --- |
| `chip` | `string or null` | The fan chip once it is detected. |
| `hardware_watchdog` | `boolean or null` | Whether a hardware watchdog is reachable; null while that is still being settled. |
| `headers` | `array of JSON objects` | One entry per fan header, with its mode and state. |
| `temps` | `array of JSON objects` | The temperature readings the service reports. |
| `active_profile` | `string` | The profile in force. |
| `profiles` | `array of strings` | The profiles the service knows. |
| `profile_revs` | `JSON object` | Each saved profile's revision, by name, for the `expected_rev` of its next save. |
| `floor_percent` | `number` | The lowest duty the service allows. |
| `hot` | `array of JSON objects` | The hot line in force for each source kind. |
| `hot_limits_rev` | `number` | The saved hot limits' revision, for the `expected_rev` of their next save. Absent from older services. |
| `chip_problem` | `string or null` | Why the fan chip could not be reached, when it could not. |
| `chip_checked` | `boolean` | True once the fan service tried to open the chip. An older service leaves it false. |
| `gpu_fans_without_board` | `boolean` | True when the graphics fans are set to be controlled with no motherboard fan chip. |
| `newer_files` | `object of string` | The service's saved files (fans.toml, chip.toml) that come from a newer canvas-rgb version and are left as they are, each with a stamp that changes when the file does. Absent from older services. |
| `read_only` | `boolean` | True when canvas-rgb drives none of these fans, because the board's fan layout is not confirmed or only graphics fans are present and their setting is off. |
| `test` | `JSON object or null` | The running or most recent fan test, when there is one. Absent from older services. |
| `can_test` | `boolean` | True when this motherboard and fan chip may run the fan test. Absent from older services. |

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

**POST**

Advances the fan test. Starting requires a single-use administrator ticket written by the elevated service helper; canceling stops a running test and saves nothing. Progress is reported under `test` in the fans status.

```json
{
  "action": "cancel"
}
```
