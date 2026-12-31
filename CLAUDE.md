# myDive

Open-source alternative to OpenAI's Skydive: a model operates the desktop (screenshot → actions → screenshot). Read `project.ctx` first: it holds the project-wide constraints. Each non-obvious module has a `.ctx` next to it, and a PreToolUse hook reminds you before you edit one.

- **Language:** English for code, docs, commits and `.ctx` files. `docs/analisi-fattibilita.md` is the Italian feasibility study.
- **Decisions (December 2026):**
  - Rust core + Tauri 2 app.
  - Providers: Ollama, OpenRouter (EU endpoint option) and OpenAI-compatible; Claude once there is an API key.
  - Settings in SQLite, keys in the system keychain.
  - An MCP server comes next, as a third interface on the same core.
- **Measured, not guessed:** `docs/experiments.md` is the experiment log. It also feeds a blog post, so add new results there with their numbers.
- **Testing:** `make check` covers fmt, clippy `-D warnings`, tests, the frontend type check and ContextDoc. Runs on a real desktop only happen in disposable clones of the `mydive-golden` Tart VM (`spike/scripts/vm-eval.sh`, with `MYDIVE_BIN` for the Rust agent). The Linux adapter runs in a throwaway container instead (`spike/scripts/linux-desktop.sh test`). Never run tasks on the developer's own desktop.
- **Building:** build the app with `make app`. It uses its own target dir, so don't build it with plain `tauri build` (see the macOS 27 linker tension in `project.ctx`).
