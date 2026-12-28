# Fan hot temperatures

Method and path: PUT /api/v1/fans/hot.

Area: Fans.

## Request

**PUT /api/v1/fans/hot**

Sets the temperatures at which fans are driven at full duty. The body must name all three limits (`cpu_c`, `gpu_c`, `board_c`, each a number or null for automatic); a partial body or an unknown field is refused with 422 naming the field. All three nulls puts every limit back to automatic. With `?expected_rev=N` naming the fans status's `hot_limits_rev`, a save made from an older revision is refused with 409 `stale` and the saved limits; without it the save always goes ahead.

```sh
# Check who owns port 9430 first; see the Verify the listener before you send the token section of the getting-started page
curl -X PUT -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" -d '{"cpu_c":75,"gpu_c":null,"board_c":null}' "http://127.0.0.1:9430/api/v1/fans/hot"
```

```js
const response = await fetch("http://127.0.0.1:9430/api/v1/fans/hot", {
  method: "PUT",
  headers: {
    Authorization: `Bearer ${token}`,
    "Content-Type": "application/json",
  },
  body: JSON.stringify({"cpu_c":75,"gpu_c":null,"board_c":null}),
});
const data = await response.json();
```

## Types

**PUT**

**Request body**: `HotLimits`.

| Field | Type | What it holds |
| --- | --- | --- |
| `cpu_c` | `number or null` | The CPU temperature for the hot limit, in degrees Celsius. |
| `gpu_c` | `number or null` | The GPU temperature for the hot limit, in degrees Celsius. |
| `board_c` | `number or null` | The board temperature for the hot limit, in degrees Celsius. |

**Answer body**: `FansStatus`.

| Field | Type | What it holds |
| --- | --- | --- |
| `chip` | `string or null` | The name of the fan chip, once the fan service has detected it. |
| `hardware_watchdog` | `boolean or null` | Whether the chip has a hardware fan watchdog reachable via PawnIO; null while that is still being settled. |
| `headers` | `array of FanHeaderStatus` | One entry per fan header, with its mode and state. |
| `temps` | `array of TempReading` | The temperature readings the fan service reports. |
| `active_profile` | `string` | The fan profile in force. |
| `profiles` | `array of string` | The names of the profiles the fan service knows. |
| `profile_revs` | `an object keyed by text, with number values` | Each saved profile's revision, by name, for the `expected_rev` of its next save. An older service sends none. Optional. |
| `floor_percent` | `number` | The lowest duty the fan service allows, in percent. |
| `hot` | `array of HotLimitStatus` | The hot line in force per kind of source, for the curve chart. Old payloads without it parse as empty. |
| `hot_limits_rev` | `number` | The saved hot limits' revision, for the `expected_rev` of their next save. An older service sends none and it reads 0. Optional. |
| `chip_problem` | `ChipProblem or null` | Why the fan chip could not be reached, when it could not. Optional. |
| `chip_checked` | `boolean` | True once the fan service tried to open the chip. An older service leaves it false. |
| `gpu_fans_without_board` | `boolean` | True when the graphics fans are set to be controlled with no motherboard fan chip. |
| `read_only` | `boolean` | True when canvas-rgb drives none of these fans, because the board's fan layout is not confirmed or only graphics fans are present and their setting is off. Optional. |
| `newer_files` | `an object keyed by text, with string values` | The service's saved files (fans.toml, chip.toml) that come from a newer canvas-rgb version and are left as they are, each with a stamp that changes when the file does. Absent from older services. Optional. |
| `test` | `FanTestStatus or null` | The running or most recent fan test, when there is one. An older service sends no field and reads `null` Optional. |
| `can_test` | `boolean` | Whether this board and fan chip may run the fan test. An older service sends no field and reads `false` Optional. |

| Query | Type | What it holds |
| --- | --- | --- |
| `expected_rev` | `number` | The rev the written document was made from, read from its last GET. A save from an older one answers 409 with the error stale and the document as it is now in current; leave it out to save anyway, as the command line does. |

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

Sets the temperatures at which fans are driven at full duty. The body must name all three limits (`cpu_c`, `gpu_c`, `board_c`, each a number or null for automatic); a partial body or an unknown field is refused with 422 naming the field. All three nulls puts every limit back to automatic. With `?expected_rev=N` naming the fans status's `hot_limits_rev`, a save made from an older revision is refused with 409 `stale` and the saved limits; without it the save always goes ahead.

```json
{
  "cpu_c": 75,
  "gpu_c": null,
  "board_c": null
}
```
