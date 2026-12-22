# Changelog fragments

A change people using canvas-rgb can notice adds one new file here, in the same commit, and leaves
`CHANGELOG.md` alone. Two pull requests then never edit the same line.

- **Name:** `<issue or short slug>.<kind>.md`, for example `694.fixed.md` or `816-scene-name.changed.md`.
  The kinds are `added`, `changed`, `fixed`, `removed` and `security`.
- **Text:** the changelog line as it will be published, starting with `- ` and ending with the issue:
  `- The RAM keeps the effect after the PC wakes from sleep. (#5)`. A file may hold several lines.

`tools/set-version.ps1` folds the files into `CHANGELOG.md` when a release is cut, and deletes them.
`powershell -NoProfile -File tools/changelog.ps1 -Print` shows what is waiting.
