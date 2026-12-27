# Export stack

Method and path: GET /api/v1/stacks/{id}/export.

Area: Stacks and patterns.

## Request

**GET /api/v1/stacks/{id}/export**

Exports a stack and its referenced user HTML effects as a single `.canvas-stack.json` file, omitting device serials, ids, names and paths.

```sh
# Check who owns port 9430 first; see the Verify the listener before you send the token section of the getting-started page
curl -X GET -H "Authorization: Bearer $TOKEN" "http://127.0.0.1:9430/api/v1/stacks/<id>/export"
```

```js
const response = await fetch("http://127.0.0.1:9430/api/v1/stacks/<id>/export", {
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

**Answer body**: `StackPack`.

| Field | Type | What it holds |
| --- | --- | --- |
| `format` | `string` | File format identifier; always `canvas-rgb-stack`. |
| `format_version` | `number` | Format version number; this build reads and writes version 1. |
| `exported_at` | `string` | UTC timestamp when the stack file was exported. Optional. |
| `app_version` | `string` | Version of canvas-rgb that exported the stack file. Optional. |
| `stack` | `PackedStack` | The exported stack definition, with no device ids, revision numbers or unknown fields. |
| `effects` | `array of PackedEffect` | User HTML effects referenced by the stack's layers and masks. |
| `presets` | `an object keyed by text, with array of PackedPreset values` | User presets for the bundled user effects, keyed by `html:<stem>`. |

| Path | Type | What it holds |
| --- | --- | --- |
| `id` | `string` | The id of the item the route names. |

## Route index

| Method / path | Body | Answer |
| --- | --- | --- |
| GET `/api/v1/patterns` | none | PatternsResponse |
| GET `/api/v1/patterns/{id}` | none | Pattern |
| PUT `/api/v1/patterns/{id}` | Pattern | Pattern |
| DELETE `/api/v1/patterns/{id}` | none | DeletePatternResponse |
| GET `/api/v1/stacks` | none | StacksResponse |
| GET `/api/v1/stacks/{id}` | none | StackDetail |
| PUT `/api/v1/stacks/{id}` | Stack | Stack |
| DELETE `/api/v1/stacks/{id}` | none | DeleteStackResponse |
| GET `/api/v1/stacks/{id}/export` | none | StackPack |
| POST `/api/v1/stacks/import` | Bytes | StackPackImportResponse |
| PUT `/api/v1/stacks/preview` | StackPreviewRequest | StackPreviewResponse |
| DELETE `/api/v1/stacks/preview` | none | JSON object |

## Example

**GET**

Exports a stack and its referenced user HTML effects as a single `.canvas-stack.json` file, omitting device serials, ids, names and paths.

This route takes no request body.
