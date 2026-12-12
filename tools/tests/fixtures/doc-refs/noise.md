# A fixture with references the checker must not judge

- versions: `X.Y.Z`, `1.2.3`, `<version>`, `<name>`
- globs: `tools/*.ps1`, `crates/*`
- generated output: `.build/report.md`, `target/debug/canvas-rgb-cli.exe`, `app/web/out/index.html`,
  `node_modules/some-package/index.js`, `tools/signer/node_modules/.bin/tauri.cmd`, `.next/cache`
- machine paths: `%ProgramData%\canvas-rgb\fans.toml`, `C:\Users\someone\canvas-rgb`, `~/canvas-rgb`
- URLs and sockets: `https://example.com/docs/thing.md`, `ws://127.0.0.1:9430/ws`
- API routes: `/api/v1/settings`, `GET /lights`
- path fragments, relative to a crate: `attack_shark_x6/mod.rs`, `src/views`, `api/scenes.rs`
- prose: `canvas-rgb` and `config.toml`
- real, and it exists: `crates/real/src/lib.rs:12-20` and [a link](docs/present.md)
