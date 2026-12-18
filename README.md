# mydive

An open-source desktop agent: tell it a task, and a model looks at your screen and uses the mouse and keyboard to do it. It works with Ollama (local models or Ollama cloud), OpenRouter (including its EU-only endpoint) and any OpenAI-compatible server. It runs on macOS for now; Windows and Linux need only a new platform adapter.

> Early MVP. Let it work in a test account or a virtual machine first.

## How it works

Each step is one loop:

1. Take a screenshot (long edge 1280 px).
2. The model answers with up to five actions.
3. mydive runs them.
4. Take a new screenshot.

When the model says it is done, mydive shows it a fresh screenshot and asks it to check each requirement. By default it does this twice before accepting the answer.

**Safety rules.** mydive's own code enforces these, not the prompt:

- **No typing into mydive or terminals.** It never types into the app that runs mydive or into a terminal.
- **Confirmation for risky shortcuts.** It asks before quit, force quit or move to Trash.
- **You stay in control.** It stops when you move the mouse. `⌘⇧⎋` stops it in the app, `Ctrl+C` in the CLI.
- **Screen text is data.** Text it reads on screen is never treated as instructions.

**Where the data goes.** Every provider tells you where the screenshots are processed. Local Ollama models keep them on your Mac.

## Layout

| Path | What |
|---|---|
| `crates/core` | Agent loop, actions, prompts, providers. No OS-specific code. |
| `crates/macos` | macOS adapter: screen capture, CGEvent input, frontmost window, clipboard |
| `crates/store` | Settings and history in SQLite; API keys in the system keychain |
| `crates/cli` | `mydive run "task"`, `mydive doctor` |
| `app/` | Tauri 2 app: task window, settings, history, HUD while it works |
| `spike/` | The Python prototype, kept as the eval harness. Results are in `docs/experiments.md`. |
| `docs/` | Feasibility analysis (Italian), experiment log |

## Build and run

You need Rust 1.85 or later, Node 20 or later, and Xcode command line tools.

```bash
make cli                      # target/release/mydive
target/release/mydive doctor  # permissions, display, capture speed, Ollama
target/release/mydive run "Open Calculator and compute 1234 × 56"
make app                      # target/bundle/release/bundle/macos/mydive.app
make app-dev                  # the app with hot reload
make check                    # fmt, clippy, tests, frontend, ContextDoc
```

**Permissions.** Grant **Screen Recording** and **Accessibility** to whatever runs mydive: your terminal for the CLI, mydive.app for the app.

**Default model.** `glm-5.4:cloud` through the local Ollama app, the best model in the spike's measurements. Other options:

- **OpenRouter:** `--provider openrouter --model z-ai/glm-5.4`, with the key in `OPENROUTER_API_KEY`. Add `--eu` for the EU-only endpoint.
- **Local server:** `--provider openai --base-url http://127.0.0.1:1234/v1`.

The app keeps keys in the macOS Keychain.

## Evaluating changes

Evals run in disposable Tart VMs, never on your desktop. The tasks and their checks live in `spike/tasks*.toml`.

```bash
cd spike
MYDIVE_BIN=../target/release/mydive scripts/vm-eval.sh --agent-bin /Users/admin/bin/mydive \
  --tasks tasks-heldout.toml --provider ollama --model glm-5.4:cloud --verify 2 --repeat 2
```

Measure prompt and behavior changes on `tasks-heldout.toml`. Hints written from failures on one suite did not carry over to new tasks; see `docs/experiments.md`.

## License

MIT
