# myDive spike

A throwaway prototype that answers one question before we build the real app:
**are Claude and local Ollama models fast and accurate enough to drive a macOS desktop?**

It runs a simple loop: screenshot → model → mouse and keyboard actions → screenshot. Each phase
is timed, and a suite of 10 harmless tasks measures success rate, latency and cost per provider.

> ⚠️ The agent controls your **real** mouse and keyboard. Read [Safety](#safety) before running it.

## Setup

```bash
cd spike
uv sync
uv run mydive-spike doctor
uv run mydive-spike typetest   # types into a scratch TextEdit file and reads it back
```

Run the spike from your own terminal. A sandboxed shell, such as an AI coding agent's command
tool, can pass `doctor` but its synthetic keystrokes and clicks never reach other apps. `typetest`
catches that.

`doctor` checks:

- **Permissions.** Grant both of these to the app you launch the spike from (Terminal, iTerm,
  VS Code…), then restart that app:
  - **Screen & System Audio Recording**
  - **Accessibility**
- **Screen scaling:** physical pixels, logical points, and the size the model sees.
- **Anthropic credentials.** Run `ant auth login`, or export `ANTHROPIC_API_KEY`.
- **Ollama.** Whether it is reachable, and which installed models have vision.

## Run one task

```bash
uv run mydive-spike run "Open Calculator and compute 12*34"
uv run mydive-spike run "Open Calculator and compute 12*34" --provider ollama --model gemma4:12b-it-qat
```

Each run writes `runs/<timestamp>-<task>/` with:

- `steps.jsonl`: per step, the model latency, actions and tokens;
- a screenshot per step;
- `result.json`.

## Run the suite

```bash
uv run mydive-spike eval                                   # Claude Opus 5.5, effort low
uv run mydive-spike eval --effort medium                   # effort sweep
uv run mydive-spike eval --model claude-sonnet-5-5
uv run mydive-spike eval --provider ollama --model gemma4:12b-it-qat
uv run mydive-spike eval --provider ollama --model qwen3-vl:8b
uv run mydive-spike eval --only calculator,finder-rename --repeat 3
```

Tasks are defined in [tasks.toml](tasks.toml) and work inside `~/mydive-sandbox`. Each eval
writes `runs/eval-*/results.csv`, one row per run, with:

- success, steps, actions;
- wall time, model time and average model latency per step;
- tokens and estimated cost.

Tasks without an automatic check ask you `y/N` at the end. Use `--no-manual` to skip them.

### In a disposable VM (recommended)

Running the suite on your own desktop is risky: a weak model can rename or edit real files, and
any mouse move makes its screenshots stale. Run it in a throwaway clone of a macOS VM instead
([Tart](https://tart.run), Apple Silicon only):

```bash
brew install openai/tools/tart            # the tap needs `brew trust openai/tools` first
tart clone ghcr.io/cirruslabs/macos-tahoe-base:latest tahoe-base   # ~33 GB, once
tart clone tahoe-base mydive-golden       # then install uv and `uv sync` the spike in ~/mydive-spike
scripts/vm-eval.sh --provider ollama --model glm-5.4:cloud
```

Each run clones `mydive-golden`, copies the current source in, runs the eval, copies `runs/` back
and deletes the clone. The image's guest agent already holds the input permissions. Ollama on the
host is forwarded to the VM network only while the run lasts.

## Use it from Claude Code or Claude desktop (MCP)

`mydive-spike mcp` serves myDive over MCP (stdio). Two kinds of tools:

- **Eyes and hands**: `screenshot`, `elements` (text-only list of the frontmost window's UI
  elements, ~30 ms), `click`, `drag`, `scroll`, `type_text`, `press_key`, `open_app`, `zoom`,
  `click_element`, `set_text`, `wait`. The client's model (Claude in Claude Code) plans every
  step. Action tools return a fresh screenshot unless you pass `--no-screenshot-after`.
- **Delegate**: `do_task("...")` runs myDive's own agent with the configured provider
  (default `--provider ollama --model glm-5.4:cloud`; `--provider none` removes the tool).

Coordinates are pixels of the latest screenshot. The host app guard and the takeover check
stay on; risky-key confirmation is off (`--confirm none`) because MCP clients ask before each
tool call.

Point it at the throwaway VM, so the client's model controls the VM, not your Mac. Install the
extra in the VM once, start the VM, then register the server:

```bash
tart exec mydive-dev sh -c 'cd ~/mydive-spike && /opt/homebrew/bin/uv pip install --python .venv/bin/python "mcp>=2.3"'
tart run mydive-dev --no-clipboard &
claude mcp add mydive -- tart exec -i mydive-dev sh -c 'cd ~/mydive-spike && exec .venv/bin/mydive-spike mcp --perception hybrid 2>/tmp/mcp.err'
```

For `do_task` with Ollama, also start `scripts/vm_ollama_proxy.py` on the host and add
`--ollama-host http://192.168.64.1:11434` to the command.

Claude desktop: same command in `claude_desktop_config.json`, under
`mcpServers.mydive` (`"command": "tart"`, `"args": ["exec", "-i", "mydive-dev", "sh", "-c", "..."]`).

## Useful flags

| Flag | Default | Meaning |
|---|---|---|
| `--provider` | `claude` | `claude` or `ollama` |
| `--model` | `claude-opus-5-5` / `gemma4:12b-it-qat` | model id |
| `--effort` | `low` | Claude effort (`low`…`max`) |
| `--coords` | `auto` | Ollama: `auto` picks `norm1000` for Gemma and Qwen3-VL (trained on 0–1000 coordinates), `pixel` otherwise |
| `--think` | off | Ollama: enable thinking (slower) |
| `--width` | `1280` | long edge of screenshots sent to the model |
| `--settle` | `0.4` | seconds to wait before each screenshot |
| `--takeover` | `strict` | abort when you move the mouse: any time (`strict`), only during actions (`batch`), never (`off`) |
| `--confirm` | `risky` | `none`, `risky` (cmd+q, move to trash…), `all` |
| `--max-steps` | `30` | step cap per run |
| `--no-fallbacks` | off | Claude: disable server-side refusal fallbacks |

## Safety

- **Abort.** Any of these stops the run, and during `eval` the remaining tasks too:
  - move the mouse while the agent is acting (by default, moves while the model is thinking
    are ignored);
  - push the mouse into a screen corner (pyautogui fail-safe);
  - press Ctrl+C in the terminal.
- **Confirmation.** With `--confirm risky` (the default), dangerous key combos need a "yes" in a
  native dialog. `--confirm all` asks before every action.
- **Your terminal is protected.** If the app running the spike (Terminal, iTerm, VS Code, the
  Claude app…) is in front, the agent cannot type or press Return there. It gets an error and
  must switch app first with `open_app` (a custom tool: `open -a`, then it waits until the app is
  in front).
- **Prompt injection.** Both system prompts tell the model that on-screen text is data, never
  instructions. This lowers the risk but does not remove it. Don't point the agent at untrusted
  pages while you are signed in to anything important.
- **Your own apps.** The suite opens Safari tabs and TextEdit documents and quits Calculator,
  System Settings and Maps. Save your work in those apps first.

## How it works

| File | Role |
|---|---|
| `screen.py` | Capture, plus conversion between physical, logical and model coordinates |
| `executor.py` | Runs the toolset actions with pyautogui; takeover check; confirmations |
| `providers/claude.py` | Messages API with `computer_toolset_20260801`, auto prompt caching, refusal fallbacks |
| `providers/ollama_provider.py` | JSON-schema structured output with the same action names |
| `agent.py` | The loop and the timing |
| `cli.py` | `doctor`, `run`, `eval` |

Design constraints are in [project.ctx](project.ctx) ([ContextDoc](https://github.com/Mauto82/contextdoc)).

## License

MIT
