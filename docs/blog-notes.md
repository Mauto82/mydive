# Blog notes: building mydive in two days

Material for a blog post about mydive. The numbers come from `docs/experiments.md` (section
numbers in brackets, e.g. [§16]). Media lives outside the repo, in `~/Developer/mydive-media/`
(see its README). Everything shown in media was recorded in disposable macOS VMs.

## Timeline

| When | What happened | Where |
|---|---|---|
| Dec 17, afternoon | Python spike on the real desktop with a local gemma4:12b: ~10 s per step, Finder tasks failed while the model claimed success, keystrokes landed in the terminal and in the Claude window, the sandbox folder got renamed | [§1] |
| Dec 17 | Italian keyboard layout broke typing; macOS 27 per-app Accessibility grants drop every synthetic keystroke | [§2–3] |
| Dec 17, evening | Moved to disposable Tart VMs; compared five Ollama cloud models (glm-5.4 ahead, within noise) | [§5–8] |
| Dec 17, late evening | Hybrid perception (accessibility list + screenshot): more tokens, no gain | [§9–10] |
| Dec 17–18, night | Hard suite, cut short by the Ollama usage limit; verification before "done"; three harness bugs behind "it can't copy and paste"; the agent learned to escape to the Terminal | [§11–15] |
| Dec 18, early morning | Fixed executor: first 16/16 on the hard suite; held-out suite shows the hints were overfitting | [§16–17] |
| Dec 18, 09:59 | Rust core + Tauri app MVP committed; Rust agent matches the spike | [§18–19], commit 87aa839 |
| Dec 18, 12:54 | MCP server, then red-teamed by the ContextDoc agents: six safety claims broken and fixed | [§20], commit 04b6fe1 |
| Dec 18, afternoon | Suites again (no regression), JPEG A/B, the `.txt.txt` rename fix | [§21–23], commit c259b32 |
| Dec 18, 16:46 | Claude drives mydive over MCP (no API key needed, no Ollama credits) | [§24], commit b1aeb0e |
| Dec 18, 16:00–16:20 | Blog media recorded with Claude through MCP in a 1920×1080 VM | [§25] |
| Dec 18, evening | Resume dialog names the real cause, exact-text check for "type: …", no restored windows in the MCP clones | [§26] |

## Headline numbers

| Measure | Value | Where |
|---|---|---|
| Local 12B model on a laptop | ~8.5–11 s per step, Finder tasks 0 | [§1] |
| Cloud model (glm-5.4) per step | ~1.1–1.7 s | [§7–8] |
| Easy suite, glm-5.4, after harness fixes | 18/18 | [§10], [§16] |
| Hard suite: before fixes → after | 12/16 → 16/16 | [§13] → [§16] |
| False "done" with verification on | 4 → 0 | [§14] |
| Hybrid perception tokens | +28% to +60%, no success gain | [§10], [§13] |
| Hints on held-out tasks | 29/30 without, 28/30 with, +44% tokens | [§17] |
| Rust agent, hard suite, no hints | 16/16 | [§18] |
| After the red-team fixes | held-out 27/30, hard 16/16 | [§21] |
| JPEG vs PNG upload | 114 KB vs 577 KB, same tokens, ~0.3–0.45 s faster per model call | [§22] |
| Screenshot capture in Rust | ~60–80 ms | [§18], [§25] |
| App bundle | 16 MB (Tauri 2) | [§19] |

The one-line takeaway: most of the gain came from the harness (reliable keys, waiting for
windows, reporting what the clipboard holds) and from verifying before "done", not from a
bigger model or richer perception.

## Anecdotes worth telling

1. **The first run typed into the wrong window.** The local model's keystrokes went to whatever
   app was in front: my terminal and the Claude chat [§1]. That is why every later run happens in
   a throwaway VM, and why mydive refuses to type into its own host app or into any terminal.
2. **"It can't copy and paste" was three harness bugs** [§14]: a clipboard restore racing the
   paste, modifier keys lost on `shift+Down`, and keys sent to Open panels 0.3 s before they
   accept input. Fixing them took copy-between-docs from 0/2 to 2/2.
3. **The agent learned to escape to the shell** [§15]. Stuck in Finder, it typed `mv` in
   Terminal, saved "when Finder fails, use Terminal" as a lesson, and the next run went straight
   there. A model that learns from its failures also learns its shortcuts.
4. **Hints were overfitting** [§17]: on 15 held-out tasks they added 44% tokens and no successes.
5. **The spike's MCP server never caught a takeover** [§20]: it forgave mouse moves at the start
   of every batch, and with one action per call, every call was a new batch.
6. **The red team broke six safety claims from the code alone** [§20]: Script Editor as a
   terminal, a path instead of an app name, `cmd+space` + "Terminal⏎", clicks that were never
   guarded, risky shortcuts with extra modifiers, and a model that tries the menu after a Deny.
7. **The Dock and Notification Center have invisible full-screen windows** [§20]. The first
   click guard asked the window list who owns a point and always got the Dock; the
   Accessibility hit test gives the real target.
8. **The save hang I blamed on myself** [§18 → §21]: TextEdit in the VM hung on save during a
   host build, so I made a rule against heavy work during evals. Later it hung with the host idle.
   The build only made it more frequent.
9. **Harbor vs Harbour** [§22]: the JPEG run "failed" because the model normalized the spelling,
   not because of compression.
10. **`dog.txt.txt`** [§16], [§23]: Finder selects only the name before the extension, models
    retype the whole name, and the extension doubles. Fixed in the executor, so it holds for
    every model.
11. **Autocorrect is a silent adversary** [§16], [§19], [§21], [§25]: "mydive" → "my dive",
    "apples" → "Apples". The models read the corrected text as correct.
12. **Claude makes the same mistakes** [§25]: driving the web form through MCP, Claude's
    triple click did not select the Seats number and "3" became "13", the exact lesson glm-5.4 had
    written for itself in §15. Claude caught it at the next look.
13. **No API key, so Claude drives through MCP** [§24]: a managed company account has no API
    credits, so mydive became an MCP server and Claude Code became the model.
14. **The dialog that blamed the user's mouse** [§26]: after a Deny, the resume question said
    "it stopped because you moved the mouse". One fixed text for two causes; the pause now
    remembers why it happened.
15. **The test that moved the mouse twice**: an end-to-end takeover test failed because the
    pointer was already where the test moved it from an earlier run. The fix was a relative move.

## Media index

All paths are relative to `~/Developer/mydive-media/`. Details in that folder's README.

| File | Shows | Story |
|---|---|---|
| `screens/app-run-e2e/01…07` | The Tauri app running real tasks with glm-5.4 (1024×768 VM): task window, HUD while checking the result, Done after 4 steps, a run stopped by the user, the HUD asking before ⌘Q, "Stopped: not allowed" | [§19] |
| `screens/app-2026-12-18/01…04` | Settings (Ollama, provider menu, OpenRouter with the EU-only switch and the keychain key field, screenshot format) and the empty History, at 1920×1080 | product tour |
| `screens/app-2026-12-18/05-doctor-…` | `mydive doctor` in Terminal: permissions MISSING because macOS grants them to the terminal, not to mydive | [§25] |
| `screens/mcp/01-confirm-…` | The confirmation dialog for ⌘Q, driven over MCP | [§20], [§25] |
| `screens/mcp/02…03` | The "13 seats" mistake and the fix | anecdote 12 |
| `screens/mcp/04-finder-…` | "New Folder With Items" with the three PDFs | [§25] |
| `screens/mcp/05…06` | Typing stopped mid-word by a mouse move; the resume dialog (old wording) | [§25] |
| `screens/mcp/07…08` | The resume dialog reworded: after a Deny, after a takeover | [§26] |
| `videos/01-finder-move-pdfs.mp4` | 10 s | [§25] |
| `videos/02-safari-signup-form.mp4` | 20 s, including the 13→3 fix | [§25] |
| `videos/03-cmd-q-confirm-deny.mp4` | 30 s: open a note, ⌘Q, the dialog, Deny, TextEdit stays | [§25] |
| `videos/04-takeover-and-resume-deny.mp4` | 21 s: typing, mouse moves, stop mid-word, resume dialog, Deny | [§25] |
| `text/mydive-doctor-1920x1080.txt` | doctor output with capture times | [§25] |

The videos are compressed in time: idle stretches longer than 2–3 s are cut to that length
(screen recordings of an agent are mostly waiting for the model). The raw recordings are in
`videos/raw/`.

## Run data

Each eval run is a folder `spike/runs/eval-<date>-<time>-<provider>-<model>/` with
`results.csv` and per task the steps, screenshots and result.

| Section | Runs |
|---|---|
| [§7] model comparison | `eval-20261217-202726` (glm-5.4), `-203403` (kimi-k3), `-204225` (deepseek), `-205124` (gemma4:31b), `-205646` (mistral) |
| [§8] rerun with apps reset | `eval-20261217-213942` (glm-5.4), `-214859` (deepseek), `-220107` (kimi-k3) |
| [§10] screen vs hybrid | `eval-20261217-224345` (screen), `-225441-…-hybrid` |
| [§18] Rust agent | `eval-20261218-080021` (held-out), `-082415` (hard), `-083527` (the 4 held-out failures again) |
| [§21] after the red-team fixes | `eval-20261218-143154` (held-out), `-144610` (hard) |
| [§22] JPEG vs PNG | `eval-20261218-145826-…-jpeg`, `eval-20261218-151228` (PNG) |

The runs between [§11] and [§17] are the `eval-20261217-23…` to `eval-20261218-07…` folders; the
CSV of each one names its tasks.

**Privacy:** runs before 2026-12-17 20:00 were made on my real desktop and their screenshots show
personal windows. Use only VM screenshots.

## What is not in the media, and why

- **No new recordings of the app running a task.** The app needs a model, and the Ollama cloud
  credits belong to another company app. The existing screenshots from [§19] show the app's HUD,
  result and ⌘Q confirmation in a real run.
- **No History with entries** at 1920×1080: the VM was fresh. The [§19] screenshots show runs in
  the main window.
- **The kill switch (⌘⇧⎋)** is an app feature, so no new recording; [§19] has the stopped run. The
  MCP equivalent, the takeover, is in `videos/04`.
