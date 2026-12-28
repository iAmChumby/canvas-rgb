# Import stack

Method and path: POST /api/v1/stacks/import.

Area: Stacks and patterns.

## Request

**POST /api/v1/stacks/import**

Validates and previews (`?dry_run=true`) or imports a `.canvas-stack.json` stack file. Never plays the stack or touches lights, scenes, fans or settings.

```sh
# Check who owns port 9430 first; see the Verify the listener before you send the token section of the getting-started page
curl -X POST -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" -d '{"pack":{"format":"canvas-rgb-stack","format_version":1,"stack":{"id":"stack:example","layers":[]},"effects":[],"presets":{}},"replace_stack":false,"rename_effects":{},"replace_effects":false,"remap_missing_areas":false}' "http://127.0.0.1:9430/api/v1/stacks/import?dry_run=true"
```

```js
const response = await fetch("http://127.0.0.1:9430/api/v1/stacks/import?dry_run=true", {
  method: "POST",
  headers: {
    Authorization: `Bearer ${token}`,
    "Content-Type": "application/json",
  },
  body: JSON.stringify({"pack":{"format":"canvas-rgb-stack","format_version":1,"stack":{"id":"stack:example","layers":[]},"effects":[],"presets":{}},"replace_stack":false,"rename_effects":{},"replace_effects":false,"remap_missing_areas":false}),
});
const data = await response.json();
```

## Types

**POST**

**Request body**: `Bytes`.

A free-form JSON object.

**Answer body**: `StackPackImportResponse`.

| Field | Type | What it holds |
| --- | --- | --- |
| `stack_id` | `string` | The stack id that would be or was saved. |
| `stack_name` | `string` | The stack name that would be or was saved. |
| `layer_count` | `number` | How many layers the stack has. |
| `saved` | `boolean` | True when the import saved changes; false for a dry run. |
| `stack_clash` | `boolean` | True when a stack with this name already exists. |
| `suggested_stack_name` | `string` | A free stack name when the stack name is taken. Optional. |
| `imported_effects` | `array of string` | File names of effects that would be or were written. |
| `reused_effects` | `array of string` | File names of bundled effects already installed with identical content. |
| `replaced_effects` | `array of string` | File names of the person's effects that the import writes over (only with replace_effects). |
| `added_presets` | `array of StackPackPresetAdd` | Presets from the file that the import adds. The person's presets stay. |
| `renamed_effects` | `an object keyed by text, with string values` | Map of original bundled file names to the new file names chosen. |
| `effect_clashes` | `array of StackPackEffectClash` | Bundled effects whose name or title clashes with an existing, built-in or stock effect. |
| `missing_areas` | `array of StackPackMissingArea` | Layers targeting a device or zone that is not on this PC. |
| `warnings` | `array of string` | Non-fatal notes about the import. |

| Query | Type | What it holds |
| --- | --- | --- |
| `dry_run` | `boolean` | True validates the stack file and reports clashes and missing areas without writing anything. |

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

**POST**

Validates and previews (`?dry_run=true`) or imports a `.canvas-stack.json` stack file. Never plays the stack or touches lights, scenes, fans or settings.

```json
{
  "pack": {
    "format": "canvas-rgb-stack",
    "format_version": 1,
    "stack": {
      "id": "stack:example",
      "layers": []
    },
    "effects": [],
    "presets": {}
  },
  "replace_stack": false,
  "rename_effects": {},
  "replace_effects": false,
  "remap_missing_areas": false
}
```
