# UI capture: the React editor against the fake daemon

Screenshots the real React editor (static export in `app/web/out`) against the
fake daemon, with headless Chromium (Playwright, same engine as WebView2).

## Run

Two commands, in order:

```powershell
powershell -NoProfile -File tools/run-fake-daemon.ps1
node tools/ui-capture/capture-react.mjs
```

Stop the fake daemon afterwards (and confirm it exited):

```powershell
powershell -NoProfile -File tools/run-fake-daemon.ps1 -Stop
```

Playwright comes from `tools/poison-compare/js`. Install it once:

```powershell
npm --prefix tools/poison-compare/js ci
cd tools/poison-compare/js; npx playwright install chromium; cd ../../..
```

The static export must exist first (`app/web/out`):

```powershell
# if node_modules is missing, install it first:
# powershell -NoProfile -File tools/with-build-lock.ps1 npm --prefix app/web ci --ignore-scripts
powershell -NoProfile -File tools/with-build-lock.ps1 npm --prefix app/web run build
```

## What it writes

`.build/ui-capture/<view>-react-<w>x<h>-<theme>.png` for every view x viewport
x theme, plus `report.json` with page errors, console errors and failed API
requests per shot. The capture exits non-zero when any shot has a page error, an
API 4xx/5xx, a failed request to the daemon, a page that did not load, a view that
never showed the daemon's data (`data-live="on"`), or a console error, when the
daemon never answers the thumbnail prewarm, when `UI_CAPTURE_VIEWS` or
`UI_CAPTURE_VIEWPORTS` is empty or names an unknown entry, when
`UI_CAPTURE_SCROLL_TO` or `UI_CAPTURE_CLICK` matches no element, or when fewer
shots were saved than requested. `UI_CAPTURE_API_BASE` must be a
loopback URL, because the token is sent there. One exception is listed instead of failed: an effect thumbnail
that answers 503 because it went over the daemon's render budget (a debug build
can take over 30 s on the heavier stock effects). The editor shows no picture for
it, and those go in `slowThumbnails`.

Env: `UI_CAPTURE_PORT` (default 4310), `UI_CAPTURE_OUT` (default
`.build/ui-capture`), `UI_CAPTURE_API_BASE` (default
`http://127.0.0.1:19430`), `UI_CAPTURE_TOKEN_FILE` /
`FAKE_TOKEN_FILE` (default `.build/fake-home/api-token`),
`UI_CAPTURE_VIEWPORTS` (a JSON array of `{ "w": 1440, "h": 900 }`, defaulting
to the standard matrix) for a change that needs other sizes, and
`UI_CAPTURE_VIEWS` (a JSON array of `{ "name": "credits", "path": "/credits/" }`)
to capture only some pages.

## What it never touches

- The installed app's daemon on port **9430**: by default the capture talks only
  to the fake daemon on **19430**. `UI_CAPTURE_API_BASE` changes that, so never
  point it at 9430.
- The tray app: no Tray is launched and no Next dev server is started; the
  static export is served by a tiny Node static server on 127.0.0.1.
- The real service pipe, real OpenRGB (6742), any HID device, the screen/audio
  capture, NVML, or any folder outside the test home — the fake daemon
  already guarantees all of this.

