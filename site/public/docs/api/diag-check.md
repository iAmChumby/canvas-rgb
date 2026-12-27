# Problem checks

Method and path: GET /api/v1/diag/check.

Area: Diagnostics.

## Request

**GET /api/v1/diag/check**

Runs the troubleshooting checks and answers each one as found, ok or unknown, in plain words. `problem` is `service_down`, `lights_not_working`, `device_missing`, `fans_not_working` or `other` (the default, every check); any other value answers 422. Nothing on the PC is changed and no administrator is needed.

```sh
# Check who owns port 9430 first; see the Verify the listener before you send the token section of the getting-started page
curl -X GET -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:9430/api/v1/diag/check"
```

```js
const response = await fetch("http://127.0.0.1:9430/api/v1/diag/check", {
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

**Answer body**: `DiagReport`.

| Field | Type | What it holds |
| --- | --- | --- |
| `problem` | `ProblemKind` | Which problem the checks were run for. |
| `checks` | `array of CheckResult` | One answer per check, in the order to show them. |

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

Runs the troubleshooting checks and answers each one as found, ok or unknown, in plain words. `problem` is `service_down`, `lights_not_working`, `device_missing`, `fans_not_working` or `other` (the default, every check); any other value answers 422. Nothing on the PC is changed and no administrator is needed.

This route takes no request body.
