# Inspect effect

Method and path: POST /api/v1/effects/inspect.

Area: Effects.

## Request

**POST /api/v1/effects/inspect**

Checks an HTML effect without saving it, returning grouped findings with line numbers, a 5-frame smoke check and any name clash. One runs at a time; a second one gets 503 with Retry-After.

```sh
# Check who owns port 9430 first; see the Verify the listener before you send the token section of the getting-started page
curl -X POST -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" -d '{"file_name":"new-effect.html","html":"<head><title>Demo</title><meta description=\"A short demo.\" /></head><body><canvas id=\"stage\" width=\"320\" height=\"200\"></canvas></body><script>function draw(){ window.requestAnimationFrame(draw); } window.requestAnimationFrame(draw);</script>"}' "http://127.0.0.1:9430/api/v1/effects/inspect"
```

```js
const response = await fetch("http://127.0.0.1:9430/api/v1/effects/inspect", {
  method: "POST",
  headers: {
    Authorization: `Bearer ${token}`,
    "Content-Type": "application/json",
  },
  body: JSON.stringify({"file_name":"new-effect.html","html":"<head><title>Demo</title><meta description=\"A short demo.\" /></head><body><canvas id=\"stage\" width=\"320\" height=\"200\"></canvas></body><script>function draw(){ window.requestAnimationFrame(draw); } window.requestAnimationFrame(draw);</script>"}),
});
const data = await response.json();
```

## Types

**POST**

**Request body**: `EffectInspectRequest`.

| Field | Type | What it holds |
| --- | --- | --- |
| `file_name` | `string` | The HTML file name to check, used to look up any name clash. |
| `html` | `string` | The HTML effect file's contents, at most 1 MiB of bytes. |

**Answer body**: `EffectInspectResponse`.

| Field | Type | What it holds |
| --- | --- | --- |
| `ok` | `boolean` | False when the file failed to load, which blocks importing. Also true when the load outlasted the check (`slow_load`): the import decides then |
| `diagnostics` | `array of EffectDiagnostic` | Errors and warnings found by scanning and smoke-running the file, grouped into one entry per kind. |
| `omitted` | `number` | How many findings were omitted past the cap |
| `clash` | `EffectImportClash` | Whether importing under this file name would clash with an existing effect. Optional. |

## Route index

| Method / path | Body | Answer |
| --- | --- | --- |
| GET `/api/v1/effects` | none | EffectsResponse |
| GET `/api/v1/effects/{id}` | none | EffectDetail |
| PUT `/api/v1/effects/{id}` | EffectDetail | JSON object |
| DELETE `/api/v1/effects/{id}` | none | DeleteEffectResponse |
| POST `/api/v1/effects/{id}/activate` | ActivateEffect | JSON object |
| PATCH `/api/v1/effects/{id}/defaults` | Props | JSON object |
| PUT `/api/v1/effects/{id}/favorite` | SetFavorite | JSON object |
| POST `/api/v1/effects/{id}/presets` | PresetCreate | PresetsResponse |
| PUT `/api/v1/effects/{id}/presets/{name}` | PresetReplace | PresetsResponse |
| DELETE `/api/v1/effects/{id}/presets/{name}` | none | PresetsResponse |
| GET `/api/v1/effects/{id}/source` | none | EffectSource |
| GET `/api/v1/effects/{id}/thumbnail` | none | Binary thumbnail |
| GET `/api/v1/effects/draft` | none | DraftStatus |
| PUT `/api/v1/effects/draft` | DraftRequest | DraftStatus |
| DELETE `/api/v1/effects/draft` | none | DraftStatus |
| POST `/api/v1/effects/import` | ImportEffect | ImportEffectResponse |
| POST `/api/v1/effects/inspect` | EffectInspectRequest | EffectInspectResponse |
| POST `/api/v1/effects/preview` | EffectPreviewRequest | EffectPreviewResponse |

## Example

**POST**

Checks an HTML effect without saving it, returning grouped findings with line numbers, a 5-frame smoke check and any name clash. One runs at a time; a second one gets 503 with Retry-After.

```json
{
  "file_name": "new-effect.html",
  "html": "<head><title>Demo</title><meta description=\"A short demo.\" /></head><body><canvas id=\"stage\" width=\"320\" height=\"200\"></canvas></body><script>function draw(){ window.requestAnimationFrame(draw); } window.requestAnimationFrame(draw);</script>"
}
```
