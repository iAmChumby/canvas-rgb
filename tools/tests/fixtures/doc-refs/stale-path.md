# A fixture with a path and a tools/ script that do not exist

Run the ghost tool from `tools/ghost-check.ps1`, then open `crates/canvas-ghost/src/missing.rs`.

The same fault in a markdown link: [the ghost](crates/canvas-ghost/src/missing.rs).

Inside a command: `powershell -NoProfile -File tools/ghost-run.ps1 0.1.1`.

```powershell
pwsh -NoProfile -File tools/ghost-fenced.ps1 -Check
```
