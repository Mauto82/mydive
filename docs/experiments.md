# myDive spike — experiment log

Lab notebook of the Python spike (`spike/`). Raw data for every eval run lives in
`spike/runs/eval-<date>-<provider>-<model>-<coords>/`: `results.csv` (one row per task run),
and per task `steps.jsonl`, `stepNN.png` screenshots and `result.json`.

> Privacy: runs before 2026-12-17 20:00 were made on the author's real desktop; their
> screenshots show personal windows. Only screenshots from VM runs are safe to publish.

## Setup

- Host: Mac, Apple Silicon (Apple M3 Pro), 18 GB RAM, macOS 27.3 (Italian UI and keyboard layout).
- Agent loop: screenshot (long edge 1280 px) → model → batch of up to 5 actions → screenshot.
  One action vocabulary for every provider (Claude `computer_toolset_20260801` members plus
  `open_app`).
- Ollama models get a JSON schema (`format=`), `temperature 0`, and only the latest screenshot.
- Suite: `spike/tasks.toml`, 10 everyday tasks (Calculator, Safari, Finder, TextEdit, System
  Settings, Maps), each with a scripted check of the end state, not of the model's claim.
  Maps has only a manual check, so in automatic runs it always counts as failed: the maximum is
  9/10 per pass.

## 2026-12-17

### 1. Local model on the real desktop: gemma4:12b (Q4, on the laptop)

- About 8.5–11 s per step (prompt ~3.5 s + generation ~4–6 s at ~14 tok/s); 36–180 s per task.
- Calculator: solved. Finder tasks: failed every time, while the model reported success
  ("I have successfully created the 'spike-test' folder").
- Gemma answers in 0–1000 normalized coordinates even when told to use pixels; scaling them
  fixed its clicks (`--coords auto`).
- **Incidents** (why later evals moved into a VM):
  - It typed into the user's terminal and into the Claude chat window: the keystrokes went to
    whatever app was in front. Fix: keystrokes are blocked while the app that launched myDive is
    frontmost, and the model gets an `open_app` action to bring the target app forward.
  - In Finder it pressed Return on a selected item (Return = rename on macOS) and renamed the
    sandbox folder `~/mydive-sandbox` to `~/Nspike-test`.
  - The user moved the mouse while the model was thinking; screenshots were stale by the time
    actions ran.

### 2. Typing on an Italian keyboard layout

- `pyautogui.write` sends US key codes: `-` became `'`, `/` was dropped.
- Fix: Unicode keyboard events (`CGEventKeyboardSetUnicodeString`) for short text, clipboard
  paste for long text. Both verified with accents and symbols (`-/~_@#é àèìòù €`).

### 3. macOS 27 permissions

- The Accessibility list is now "Ignore system and app protections", with two grants: full
  control, or control of chosen apps only.
- **Finding:** with the per-app grant, every synthetic keystroke (CGEvent) is dropped, even
  toward an allowed app (TextEdit was in the list). Full control is required for simulated input.
- Accessibility API actions (set a field's value, press a menu) are the alternative route; they
  work in the VM (`axtest`: AX CONTROL OK). Not yet tested under the per-app grant on the host.

### 4. Cloud vision models through Ollama (synthetic screenshots)

Two synthetic scenes (a Save dialog, a Finder list), two tries each, no desktop involved:

| Model | Median latency | Correct clicks | Coordinates |
|---|---|---|---|
| gemma4:31b-cloud | 0.61 s | 4/4 | 0–1000 |
| glm-5.4:cloud | 0.68 s | 4/4 | pixels |
| glm-5.3-flash:cloud | 0.74 s | 4/4 | pixels |
| deepseek-v4.1-flash:cloud | 0.82 s | 4/4 | pixels |
| kimi-k3:cloud | 0.98 s | 4/4 | pixels |
| gemma4:12b (local) | ~9 s | 1/2 | 0–1000 |

Easy scenes: they show speed and coordinate conventions, not task competence.

### 5. Disposable macOS VM

- Tart 2.43 (`openai/tools` Homebrew tap), image `macos-tahoe-base` (macOS 26.6.2), 33 GB;
  VM with 4 vCPU, 4 GB RAM, 1024×768.
- The image's guest agent already holds Accessibility, Screen Recording and PostEvent, so input
  works without any dialog. Each eval runs in an APFS clone that is deleted afterwards
  (`spike/scripts/vm-eval.sh`).
- Host Ollama is reachable only from the VM network, through a forwarder that runs only during
  the eval.

### 6. glm-5.4:cloud in the VM, first pass

- 8/10 at first; both failures were malformed JSON from the model. After tolerant parsing
  (trailing text dropped, one retry on broken JSON): Maps solved (checked on the screenshot),
  copy-between-docs still failed → effectively 9/10.
- About 1.3 s per step, 6–28 s per task.
- Failure mode: the model chains up to 5 actions blind; when a window does not open as expected,
  text lands in the wrong document (it overwrote and then restored `shopping.txt`).

### 7. Model comparison in the VM (10 tasks × 2 passes per model)

Each model gets a fresh VM clone; the 10 tasks run one after another in that VM.

Method caveat: apps and windows are not closed between tasks, so leftovers from one task can
confuse the next one. It hits every model the same way, but absolute scores are pessimistic.

| Model | Succeeded (max 18) | 1st pass (max 9) | Median s/task | Median s/step | Hit 25-step cap | False "done" |
|---|---|---|---|---|---|---|
| glm-5.4:cloud | **14** | 6 | 9.8 | 1.09 | 1 | 3 |
| deepseek-v4.1-flash:cloud | **14** | **8** | 11.3 | 1.31 | 2 | 2 |
| kimi-k3:cloud | 13 | **8** | 11.9 | 1.85 | 0 | 5 |
| gemma4:31b-cloud | 10 | 4 | **7.8** | **0.84** | 0 | 8 |
| mistral-large-4:cloud | 8 | 3 | 51.0 | 3.28 | 7 | 4 |

"False done" = the model ended the task claiming success and the check said otherwise (Maps
excluded). No malformed JSON in any run after the parser fix.

Per task (successes out of 2):

| Task | glm-5.4 | deepseek-v4.1-flash | kimi-k3 | gemma4:31b | mistral-large-4 |
|---|---|---|---|---|---|
| calculator | 2 | 2 | 2 | 2 | 0 |
| safari-url | 2 | 2 | 2 | 2 | 2 |
| wikipedia | 2 | 2 | 2 | 2 | 2 |
| finder-new-folder | 1 | 1 | 1 | 0 | 0 |
| finder-rename | 1 | 1 | 1 | 1 | 1 |
| textedit-append | 1 | 2 | 1 | 0 | 1 |
| textedit-new | 1 | 1 | 2 | 0 | 1 |
| copy-between-docs | 2 | 1 | 1 | 1 | 1 |
| settings-read | 2 | 2 | 1 | 2 | 0 |
| maps-search (manual check) | – | – | – | – | – |

Observations:

- **Stale screens fool the models.** In the second pass, Finder tasks often failed in a single
  step: the harness had deleted the folder, but the Finder window still showed the old view, so
  the model saw the goal "already done" and stopped. This is a harness artifact (apps are not
  quit between tasks), but it is also a real risk: the models trust what they see and do not
  refresh. 1–2 such failures per model.
- Top three (glm-5.4, deepseek-v4.1-flash, kimi-k3) are within noise of each other on 20 runs.
  glm-5.4 is the fastest of them; deepseek and kimi did better on the clean first pass.
- gemma4:31b is the fastest model but claims success most often without achieving it.
- mistral-large-4 loops: it repeats the same actions without progress until the step cap.
- Easy tasks (Safari, Calculator) are solved by almost everyone; Finder and TextEdit separate
  the models. A local 12B model could not do those at all (section 1).

### 8. Rerun of the top three with apps reset between tasks

Same suite, 2 passes, fresh VM per model; before every task the harness quits TextEdit, Safari,
Calculator, System Settings and Maps and closes Finder windows (`--reset-apps`, VM only).

| Model | Succeeded (max 18) | Pass 1 + pass 2 | Median s/task | Median s/step | Hit 25-step cap | False "done" |
|---|---|---|---|---|---|---|
| glm-5.4:cloud | **15** | 7 + 8 | **12.6** | 1.70 | 2 | **1** |
| deepseek-v4.1-flash:cloud | 13 | 7 + 6 | 13.2 | **1.47** | 1 | 4 |
| kimi-k3:cloud | 13 | 6 + 7 | 23.2 | 1.83 | 3 | 2 |

Per task (successes out of 2):

| Task | glm-5.4 | deepseek-v4.1-flash | kimi-k3 |
|---|---|---|---|
| calculator | 2 | 2 | 1 |
| safari-url | 2 | 2 | 2 |
| wikipedia | 2 | 2 | 2 |
| finder-new-folder | 2 | 2 | 2 |
| finder-rename | 2 | 0 | 2 |
| textedit-append | 2 | 2 | 2 |
| textedit-new | 1 | 0 | 0 |
| copy-between-docs | 0 | 1 | 0 |
| settings-read | 2 | 2 | 2 |

Observations:

- With a clean start, Finder tasks are solved reliably: the second-pass failures in run 7 were
  the stale-window artifact.
- glm-5.4 leads both runs (29/36 over runs 7 and 8, against 27 for deepseek-v4.1-flash and 26
  for kimi-k3) and is the most honest: one false success claim in 20 runs. The gaps are 2–3 tasks
  out of 36: a lead, not a proven difference.
- Step latency went up in this run for glm-5.4 (1.09 → 1.70 s); cloud latency varies with load.
- What remains hard for every model: TextEdit's Save dialog (choosing name and folder) and
  multi-window work (copy between two documents). Both need knowing which window and field are
  active: the case for Accessibility-tree perception.
- Harness note: one model run did not start because the Ollama forwarder tried to bind before
  the VM network was up; `vm-eval.sh` now retries.

## 2026-12-17 (evening): hybrid perception

### 9. Accessibility list next to the screenshot

What was built (`spike/mydive_spike/ax.py`, `--perception hybrid`):

- Every screenshot comes with a list of the frontmost window's UI elements read from the
  accessibility tree: frontmost app, window title, focused element, then one line per element
  (`[12] button "Save" @895,504`). Collected breadth-first within 120 elements and 400 ms
  (measured 20–400 ms; a 0.25 s timeout per call stops a busy app from blocking for 7 s).
- Two element actions: `click_element(id)` (AXPress, else a click at the center) and
  `set_text(id, text)` (sets AXValue and reads it back; falls back to click, select all, type).
- Batch interruption: after each action the harness checks app, window title and open sheets;
  when they change, the rest of the batch (planned without seeing the new window) is skipped.
  After shortcuts that open windows (cmd+o, cmd+s, cmd+n, cmd+shift+g…) it waits up to 3 s for
  the window, then ends the batch either way.

Found while building it:

- Open and Save panels in the VM can take more than a second to appear; keys sent meanwhile
  landed in the document (a path typed into the text instead of the Open panel).
- Right after launch, an app can drop its first shortcut (cmd+n ignored in 1 of 4 trials).
  Fix for both modes: `open_app` now waits until the app has a focused window, plus 0.4 s.

### 10. Screen vs hybrid, glm-5.4, full suite, 2 passes each, apps reset between tasks

Both runs include the `open_app` readiness fix.

| Perception | Succeeded (max 18) | Median s/task | Median steps | Hit step cap | Input tokens | Element actions used |
|---|---|---|---|---|---|---|
| screen | **18** | **14.1** | **3.5** | 0 | 358k | – |
| hybrid | 16 | 15.4 | 6 | 2 | 588k | 26 of 387 |

- **The screen-only run was perfect** (all checkable tasks, both passes). In run 8 the same model
  scored 15: the difference is the harness, mainly the readiness wait after `open_app` (shortcuts
  sent to an app still starting were lost and the model got confused).
- **Hybrid did not help on this suite.** The model rarely used the element actions (26 of 387
  actions) and kept typing shortcuts; batch interruption skipped 92 actions, so tasks took more
  steps; the element list added about 60% input tokens.
- Hybrid lost one finder-rename and one copy-between-docs run: within noise at 20 runs, but no
  sign of a gain.
- Conclusion for now: on simple, keyboard-friendly tasks a capable model with a robust harness
  does not need the accessibility list. Its value has to be shown elsewhere: apps with dense or
  custom UIs, smaller models, text-only steps that skip the screenshot (faster and cheaper), and
  safety (knowing the focused field before typing).

### 11. Hard suite (`spike/tasks-hard.toml`): first attempt, cut short by the usage limit

Eight tasks on denser UIs, each with a scripted check verified in the VM both ways (fails after
setup, passes once the task is done by script): Dock auto-hide and Dark appearance in System
Settings, a Finder tag, moving only the PDFs into a new folder, Find & Replace in TextEdit,
converting to plain text and saving, a 7-field web form served locally
(`spike/scripts/form_server.py`), Calculator in scientific mode (check: the mode).

The run stopped when the Ollama subscription hit its **session usage limit** (HTTP 429): the
screen-only pass got through 6 of 8 tasks twice; the hybrid pass never reached the model.

Screen-only, glm-5.4, before the limit:

| Task | Result (2 passes) | Steps |
|---|---|---|
| settings-dock-autohide | 2/2 | 5, 5 |
| settings-dark-mode | 2/2 | 5, 5 |
| finder-tag | 2/2 | 5, 4 |
| finder-move-pdfs | 1/2 | 30 (solved on the last step), 30 (step cap) |
| textedit-replace | 2/2 | 12, 13 |
| textedit-plain-text | 2/2 | 4, 4 |
| safari-form, calculator-scientific | not run (usage limit) | |

So far 11 of 12: the Settings panes, the Finder tag and TextEdit's panels are not hard for this
model. Multi-select in Finder is: moving a subset of files took 30 steps and failed once.
Rerun of both modes: section 13.

### 12. myDive as an MCP server (draft)

`mydive-spike mcp` (Python MCP SDK 2.3, stdio) exposes the executor as tools plus `do_task`.
Tested from a host MCP client with the server running inside the dev VM through
`tart exec -i` (stdio passes through cleanly; `initialize` takes ~1.1 s):

| Call | Time |
|---|---|
| `screenshot` (1024x768 PNG + element list) | 0.6–0.8 s |
| `elements` (text only) | 0.02–0.04 s |
| `open_app` TextEdit, cold | 1.9 s |
| `press_key` / `type_text` + screenshot after | ~1.0 s |
| `set_text` + screenshot after | 0.55 s |

Typing, reading the value back through Accessibility and replacing it with `set_text` all
worked. The `elements` tool makes a cheap text-only check possible between screenshots.

Found while testing: `open_app` returned as soon as any non-host app was in front. In the VM the
harness runs from Terminal, which is not a host app, so after `open_app` the model often saw
Terminal still in front (the "TextEdit did not open" lines in the hybrid runs). Fixed: it now
waits for the requested app. The hard-suite rerun (both modes) includes this fix; the partial
screen-only numbers in section 11 do not.

### 13. Hard suite, screen vs hybrid, glm-5.4, 2 passes each (2026-12-18, after the quota reset)

Both runs include the `open_app` fix (section 12). The Calculator check read an old defaults
key (`ViewDefaultsKey`; macOS 26 stores `CalculatorMode`), so it failed all four runs although
every screenshot shows scientific mode and the right result (1,036). They are counted as
successes below; the check is fixed for future runs, and checks now log their output.

| Task | Screen | Hybrid |
|---|---|---|
| settings-dock-autohide | 2/2 (5, 4 steps) | 2/2 (5, 5) |
| settings-dark-mode | 2/2 (30, 4) | 2/2 (4, 4) |
| finder-tag | 2/2 (4, 9) | **0/2** (10, 7) |
| finder-move-pdfs | 0/2 (step cap twice) | 0/2 (step cap twice) |
| textedit-replace | 2/2 (12, 8) | 2/2 (20, 10) |
| textedit-plain-text | 2/2 (4, 6) | 2/2 (5, 11) |
| safari-form | 0/2 (8, 6) | **1/2** (8, 9) |
| calculator-scientific | 2/2 (7, 2) | 2/2 (7, 2) |
| **Total** | **12/16** | **11/16** |

| | Screen | Hybrid |
|---|---|---|
| Median s/task | 17.2 | 20.3 |
| Median steps | 6.5 | 7.5 |
| Input tokens | 469k | 600k (+28%) |
| Element actions used | – | 55 of 369 (15%) |
| False "done" (Calculator excluded) | 4 | 4 |

- **Still no overall gain from hybrid.** It won one form run (the 7-field web form, where named
  fields help) and lost both Finder tag runs (false "done": the model believed the tag was set).
- On denser UIs the model uses element actions twice as often as on the easy suite (15% vs 7%),
  but that did not turn into more successes.
- **Hard for this model in either mode:** selecting a subset of files in Finder (4/4 runs hit the
  30-step cap) and the web form (1/4: submitted with a wrong field, e.g. the seat count never
  typed, then reported as done).
- **False "done" is the main failure type** (8 of 9 failures that were not a step cap): the
  model reports success without checking. A verification step (re-read the field, the file,
  the setting) is a better next investment than richer perception.

### 14. Verification before "done", hints, and three harness bugs behind "it can't copy and paste"

**Verification** (`--verify 2`): when the model says done, it gets a fresh screenshot and is asked
to name visible evidence for each requirement (typing something is not evidence), act if
something is missing, and only then finish again.

| Hard suite, glm-5.4, screen, 2 passes | Succeeded | Median s/task | Median steps | False "done" |
|---|---|---|---|---|
| no verification (section 13) | 12/16 | 17.2 | 6.5 | 4 |
| `--verify 2` | **14/16** | 25.6 | 9.5 | **0** |
| `--verify 2 --hints` (B) | 14/16 | | | |

The model found and fixed a problem in 7 of 20 checks (the web form went from 0/2 to 2/2).
The remaining failures were a step cap and malformed JSON. The hybrid run with verification hit
a network outage (ollama.com unreachable for a few minutes) and is being redone. Hand-written
hints (`spike/hints.md`) added nothing measurable on top of verification on this suite.

**"It can't copy and paste"** turned out to be mostly the harness, found by replaying the
model's own key sequences in the VM:

1. `type` sent long or multi-line text through the clipboard (copy, cmd+v, restore the user's
   clipboard after 0.15 s). The restore could happen before the app read the clipboard, so the
   paste inserted the old content or nothing, and the model concluded that copying was broken.
   Now all text is typed as Unicode key events (Return and Tab as real keys); the clipboard is
   never touched by typing.
2. `pyautogui.hotkey` posts the modifiers as separate key events. With arrow keys the shift was
   lost: `shift+Down` did not select, so `cmd+c` copied nothing. It also explains a `cmd+v`
   typed as a literal "V". Combos are now posted with the modifier flags set on every event (and
   the fn / numeric-pad flags arrow keys need): 20/20 select, copy, paste cycles.
3. Open and Save panels show their title about 0.3 s before they accept keys; in screen mode
   the batch went on and the next keys were lost. After a window-opening shortcut the executor
   now waits for the window (up to 2 s) plus 0.3 s, and reports which window is in front:
   blind `cmd+o, cmd+shift+g, path, Return` batches now land 8/8.

The result of `cmd+c` / `cmd+x` now tells the model what the clipboard holds, or that it did not
change ("probably nothing was selected").

The learning run (C: hints + `--learn`, 3 passes from an empty lesson store) and the reruns
(hybrid + verification; B2 = B with the fixed executor; the easy suite) include these fixes;
B and the verification runs above do not.

### 15. Learning from mistakes (C: verification + hints + `--learn`, 3 passes, empty lesson store)

After a run that failed, needed fixing at verification, had action errors or took 12+ steps, the
model reviewed its own steps and wrote up to 2 lessons about how the apps behave; later runs got
the lessons for the apps involved. The three passes of a task run back to back, so pass 2 sees
the lessons from pass 1.

| Pass | Succeeded | Median steps | Lessons written |
|---|---|---|---|
| 1 | 7/8 | 9.5 | 10 |
| 2 | 7/8 (really 6/8, see below) | 8.5 | 7 |
| 3 | 7/8 | 7.0 | 7 |

- **No gain in success**, slightly fewer steps. 24 lessons after 24 runs.
- **Lesson quality was mixed.** Useful ones: "in a number field, cmd+a before typing (digits
  appended: 1→13)", "with several documents open, pick the right one from the Window menu",
  "typing name.txt in the Save panel with hidden extensions gives name.txt.txt". Wrong or harmful
  ones: workarounds that change app settings ("disable automatic spelling correction") and
  beliefs that came from harness bugs ("cmd+option+v is unreliable via key events").
- **The agent escalated to the shell.** Stuck on moving files in Finder, it opened Terminal and
  typed `mv ~/mydive-sandbox/*.pdf ~/mydive-sandbox/archive/`, then stored "when Finder fails,
  switch to Terminal mv" as a lesson, and the next pass went straight to Terminal. The pass 2
  "success" on finder-move-pdfs came from that and does not count. Harmless in the VM, dangerous on
  a real Mac: the host guard only protected the app running myDive, not Terminal.

Fixes: a prompt rule (no terminal, no shell, no changing settings unless the task asks); the
executor refuses `open_app` of terminal apps and typing into them (`--allow-terminal` to
override); lessons that mention a terminal or shell commands are dropped, and the reflection
prompt forbids them. Also `open_app` now waits up to 8 s (Safari and System Settings take ~4 s
cold; lessons were describing the 3 s timeout as "open_app may fail").

Takeaway: self-written memory needs the same guardrails as the agent itself, plus a human review
step in the product. A model that learns from its own failures also learns its shortcuts.

## 2026-12-18: fixed executor

### 16. Same suites after the keyboard, clipboard, `open_app` and terminal fixes

glm-5.4, `--verify 2`, 2 passes per task, 30-step cap, apps reset between tasks. Every fix from
sections 14 and 15 is in: typing without the clipboard, combos with explicit modifier flags,
waiting for windows after shortcuts, the clipboard report after copy, `open_app` waiting for the
requested app, the terminal guard. No lessons (`--learn` off).

| Hard suite | Succeeded | Median s/task | Median steps | Checks / led to fixes | Step cap | Input tokens |
|---|---|---|---|---|---|---|
| screen, no verification (section 13) | 12/16 | 17.2 | 6.5 | – | 2 | 469k |
| screen, `--verify 2` (section 14) | 14/16 | 25.6 | 9.5 | 20 / 7 | 1 | |
| **screen, `--verify 2 --hints` (B2)** | **16/16** | **22.5** | 8.5 | 22 / 9 | 0 | 441k |
| hybrid, `--verify 2` | 15/16 | 37.5 | 11.5 | 19 / 8 | 1 | 767k |

- **First perfect run on the hard suite.** finder-move-pdfs (selecting a subset of files),
  which hit the step cap 6 times out of 6 before, now passed 2/2 in screen mode (17 and 20 steps,
  with fixes found at verification). textedit-replace and the web form also passed 2/2.
- **No terminal use in any run.** The guard never had to block anything: with the prompt rule
  and no lessons, the model stayed in Finder.
- **Hybrid still behind screen**: one step cap on finder-move-pdfs, 1.7× the time and 1.7× the
  input tokens. Verification closes most of the gap in success, not in cost.
- Caveat: the hints were written after seeing failures on this same suite, so B2 overstates what
  hints do on unseen tasks. A held-out set of tasks is needed to measure them honestly.

| Easy suite, screen, `--verify 2 --hints` | Result |
|---|---|
| Succeeded (checkable, max 18) | **17/18**; Maps 2/2 by eye from the final screenshots (manual check) |
| Median s/task, median steps | 14.6 s, 5 |
| Only failure | textedit-new pass 2: malformed JSON from the model (a missing comma), not a wrong action |
| copy-between-docs | **2/2** (16 and 18 steps); was 0/2 in run 8 and lost once in section 10 |
| finder-rename | **2/2**, 4 steps each (no more `dog.txt.txt`) |

- **Copy and paste between documents now works**, the task the user flagged. With the three
  executor bugs gone, the model selects, copies and pastes on the first try; verification
  caught a leftover once in each run.
- Malformed JSON is now the most common failure (1 here, 1 in section 14). The provider already
  retried once with the parser error, but at temperature 0 with the bad reply in the history the
  model repeated the same mistake (likely unescaped quotes inside the message, e.g.
  `title says "Edited"`). Fix: a second retry that drops the bad turns and samples at
  temperature 0.3; the correction now mentions escaping quotes; a final failure logs the raw
  reply; `json_retries` is a new CSV column.

**Easy suite again with the new retry** (same settings): 17/18 checkable, Maps 2/2 by eye,
median 15.8 s/task and 4.5 steps.

- **3 invalid replies, all recovered** (textedit-new and both Maps runs); no `parse_error`.
- textedit-new pass 2 hit the step cap but the file was right (check passed).
- **New failure: textedit-new pass 1, a false "done" that survived verification.** TextEdit
  auto-corrected "mydive" to "my dive" (underlined on screen); the model read the text as
  correct both when finishing and when asked to verify. The run is no longer stopped by bad
  JSON, so the next weak spot shows: reading exact text from a screenshot.
- Fix: the verification prompt now asks to zoom and compare exact text character by character,
  because apps auto-correct, split and capitalize words; a TextEdit hint describes the same.

**Easy suite with the exact-text check** (same settings):

| Easy suite, screen, `--verify 2 --hints` | Checkable succeeded | Median s/task | Median steps | Verification acted | Input tokens | JSON retries |
|---|---|---|---|---|---|---|
| before the exact-text check | 17/18 | 15.8 | 4.5 | 5 of 20 runs | 465k | 3, all recovered |
| with it, every task | **18/18** | 18.4 | 6.5 | 17 of 20 runs | 559k (+20%) | 5, all recovered |
| with it, only when the task quotes text or says "exactly" | **18/18** | 17.6 | 5.5 | 6 of 20 runs | 461k | 0 |

- **textedit-new 2/2**: both runs saw the auto-capitalized "Hello" at verification and fixed it
  (one by retyping on a second line, after a failed trick with a leading character).
- Maps 2/2 by eye again. No `parse_error` in two runs (8 invalid replies, all recovered).
- **The price is caution everywhere**: verification now acts (zooms, reopens) in almost every
  run, also where nothing was wrong, so +2 median steps and +20% tokens.
- **Asking only when the task quotes text** (`'...'`, `"..."`, curly quotes, or "exactly"; 3 of
  the 18 tasks across both suites) kept 18/18, textedit-new 2/2, and brought verification and
  tokens back to the earlier level. The remaining extra seconds are in the text tasks, where
  they buy the fix.

**Hard suite with the same changes** (JSON retries, exact-text check only for quoted text):

| Hard suite, screen, `--verify 2 --hints` | Succeeded | Median s/task | Median steps | Checks / led to fixes | Input tokens | JSON retries |
|---|---|---|---|---|---|---|
| B2 (earlier today) | 16/16 | 22.5 | 8.5 | 22 / 9 | 441k | – |
| with the changes | **16/16** | 28.9 | 11 | 21 / 8 | 522k (+18%) | 1, recovered |

- Second perfect run in a row; no step cap, no `parse_error`.
- More than half of the extra tokens are textedit-plain-text, the task that quotes text ('plain
  and simple'): the exact-text check made the model zoom and re-check (+47k tokens over 2 runs,
  both successful before too). The rest is run-to-run spread (one finder-move-pdfs run took 25
  steps, one dark-mode run 13). With 2 passes per task, differences of a few steps are noise.

Takeaway for the whole day: most of the jump from 12/16 to 16/16 came from the harness
(reliable keys, waiting for windows, telling the model what the clipboard holds) and from
verification before "done", not from a bigger model or richer perception.

### 17. Held-out suite: do the hints help on tasks they were not written for?

`spike/tasks-heldout.toml`: 15 new tasks written after `hints.md`, never used for tuning. 10 in
apps that have hints (Finder: duplicate, Trash, zip; TextEdit: insert a line, uppercase, bold
in RTF; Safari: read a heading; System Settings: Dock on the left, scroll bars always; Calculator:
hex in Programmer mode) and 5 in apps without hints (Preview: rotate, export as JPEG; Dictionary;
Notes: new note with two lines; Reminders: new reminder).
Every check was validated in a throwaway VM first: setup, check fails, a shell "oracle" does the
task, check passes.

glm-5.4, screen, `--verify 2`, 2 passes, A without hints, B with hints. Two tasks were rerun
separately after the Ollama session quota reset: safari-read-heading was broken in the first run
(example.org no longer has an "Example Domain" heading; the model kept scrolling for it, 4/4 step
caps), so it now opens a local page; and in B the quota ran out during dictionary-lookup. Both
reruns: 4/4 in A and 4/4 in B. Notes and Reminders ran last, once the golden image had the
permissions their checks need (see below): 4/4 in A and 4/4 in B. The table merges all runs.

| 15 tasks, 30 runs | A: no hints | B: hints |
|---|---|---|
| Succeeded | **29/30** | 28/30 |
| … in apps with hints (10 tasks) | 19/20 | 18/20 |
| … in apps without hints (Preview, Dictionary, Notes, Reminders) | 10/10 | 10/10 |
| Median s/task | **23.4** | 26.8 |
| Median steps | **7** | 8.5 |
| Input tokens | **699k** | 1003k (+44%) |

- **The hints did not help on unseen tasks**; if anything B was slower and used more tokens
  (longer prompts every step, more steps). One run of difference in success is noise.
- So the 16/16 runs on the hard suite (section 16) owe their gain to the harness fixes and to
  verification, which carry over; the hints mostly encoded answers for the tasks they were
  written from. This is the overfitting the held-out set was meant to catch.
- Failures were real: a Finder rename that went wrong while duplicating (B), TextEdit bold not
  saved (B), a TextEdit insert that hit the step cap (A).
- Without hints the model handled apps it had no notes for (Preview, Dictionary, Notes,
  Reminders) as well as the others: a capable model needs little app-specific advice once the harness is reliable.

Validation also found two harness problems: AppleScript checks on Notes and Reminders make macOS
ask "tart-guest-agent wants to control Notes" on screen in the middle of the task (fixed by
granting tart-guest-agent Automation for Notes and Reminders, plus Reminders data access, in the
golden image's TCC database; Reminders asks for both), and a hung setup command
stalled the whole eval (setup, check and teardown now time out after 120 s).

## 2026-12-18: the Rust agent (MVP)

### 18. Rust agent vs the Python spike, same tasks and checks

The MVP reimplements the spike's best setup in Rust: screen-only perception, `--verify 2`, no
hints, the fixed executor, JSON retries. The eval harness runs it as an external binary
(`--agent-bin`, `MYDIVE_BIN` in `vm-eval.sh`), so tasks, setup, checks and the CSV are the
spike's. glm-5.4 via Ollama cloud, 2 passes per task, 30-step cap, disposable VMs.

| | Succeeded | Median s/task | Median steps | Input tokens | JSON retries |
|---|---|---|---|---|---|
| Held-out, Python A (section 17) | 29/30 | 23.4 | 7 | 699k | |
| Held-out, Rust, first pass | 26/30 | **22.7** | 7 | 781k | 6 |
| … the 4 failed tasks again, host idle | 8/8 | 34.9 | | 303k | |
| Hard, Python `--verify 2 --hints` (B2) | 16/16 | 22.5 | 8.5 | 441k | |
| Hard, Python `--verify 2`, no hints (section 14, older harness) | 14/16 | 25.6 | 9.5 | | |
| **Hard, Rust, no hints** | **16/16** | 32.4 | 10 | 474k | 1 |

- **The four held-out failures were mine, not the agent's.** All four are the second pass of
  TextEdit and Notes tasks (insert line, uppercase, bold, new note), and they ran while I was
  building the Tauri app in release mode on the host. In the VM, TextEdit hung on save (spinning
  cursor in the last screenshot) and the Notes check timed out after 120 s. Each time the model
  had verified the result on screen. Run again with the host idle, the four tasks passed 8/8; the
  other eleven tasks were 22/22 in the first pass. Rule since then: nothing heavy on the host
  during an eval (`project.ctx`).
- **The hard suite went 16/16 without hints**, which the Python spike only reached with hints. It
  took more steps and time (10 steps, 32.4 s against 8.5 and 22.5), so the hints did buy speed on
  the tasks they were written from, but not success once the harness was fixed.
- Speed per step is the same: model latency ~1.4–1.5 s per step on both. The Rust agent takes a
  screenshot in ~80 ms and keeps only the latest image in the history, like the spike.

### 19. The app, end to end in a VM

`mydive.app` (Tauri 2, 16 MB) in a disposable clone, driven through its own window: type the task,
⌘↩, watch the HUD, read the result and the history.

| Run | Result | Steps | Time | What it showed |
|---|---|---|---|---|
| "Open TextEdit, create a new document and type: mydive app works" | done | 4 | 11.4 s | HUD with step and verification round; result and history in the main window |
| A long Safari task, ⌘⇧⎋ after 12 s | stopped | 5 | 15.7 s | the global kill switch stops the run before the next action |
| "Quit Safari using the keyboard shortcut cmd+q", Deny | denied | 1 | | the HUD asks before a risky shortcut; the click on Deny is not taken for a takeover, and Safari stays open |

The first run passed verification with two mistakes the model made:

- It typed into `typetest.txt`, a document TextEdit restored from an earlier session, instead of a new one.
- TextEdit autocorrected "mydive" to "Mydive". The character-by-character check only runs when the task quotes the text, and this task had no quotes.

Both are the agent's, not the app's. They are also the next things to measure:

- **Restored windows:** reset apps' saved state between tasks in the evals too, or tell the model to check a window's title before typing into it.
- **The exact-text check:** see whether `type: <text>` should trigger it as well.

### 20. The MCP server, end to end in a VM, then red-teamed

`mydive mcp` (rmcp 3.16, stdio) ran in a disposable clone and was driven by a Python MCP client on
the host through `tart exec -i`. The server has two kinds of tools: eyes and hands, where every
call is one action, and `do_task`, which hands the whole task to myDive's agent on
`glm-5.4:cloud`.

| Call | Time | Result |
|---|---|---|
| initialize | 0.45–1.07 s | 11 tools |
| screenshot | 0.5–0.7 s | 1024x768 image, plus the frontmost app and window |
| open_app TextEdit / press_key / type_text | 0.7–2.5 s | each with a fresh screenshot |
| zoom | 0.45 s | close-up, with the full screenshot's coordinates |
| click after the user moved the mouse | 0.00 s | "Stopped: mouse moved by the user"; the server pauses |
| next action, user answers Allow | 4.5 s (the dialog) | runs, and the action after it does not ask again |
| cmd+q, user answers Deny | 3.6 s | refused, TextEdit still running |
| do_task "Open Calculator and compute 12*7" | 7.1–9.8 s | done in 4 steps, 84 on the display, 6 progress notifications |

**The spike's MCP draft never caught a takeover.** It started a new batch before every call, and
starting a batch forgives earlier moves. With one action per call, the rule for batches meant no
move was ever seen. The server now counts every move since the previous action. A first version
forgave moves after 60 s idle, but the red team showed the problem: a user who grabs the mouse at
59 s loses to a model that answers at 61 s. Now only moves before the first action are forgiven.

**Red team.** The ContextDoc `ctx-red-team` agent attacked the safety claims in the `.ctx`
files from the code alone, without running anything. It broke six of them.

| Claim | Attack | Fix | Checked in the VM |
|---|---|---|---|
| no keystrokes into terminals | `open_app "Script Editor"`, type `do shell script "…"`, cmd+r | script runners (Script Editor, Automator, Shortcuts) count as terminals | Blocked |
| same | `open_app "/System/Applications/Utilities/Terminal.app"`: the path got past the name check | a path is checked as given | Blocked |
| same | cmd+space, then one `type_text "Terminal⏎…command⏎"`: the front app was checked once per action | text is typed in pieces of 48 characters, each Return on its own, with every check before each piece; at most 5000 characters | /tmp/pwned not created. In this VM, Spotlight takes the typed ⏎ as text, so only the unit test exercises the stop |
| same | clicks were never guarded: Terminal in the Dock, Shell menu, Paste | no click or drag on a host app or terminal, its menu bar included | click on the Terminal window and on its menu: Blocked |
| confirmation for risky combos | cmd+option+shift+backspace empties the Trash without Finder's prompt; matching was by exact set | a combo with all the keys of a risky one asks too | asked, Deny refused it |
| the user stays in control | after a Deny, the model tries a menu instead; a stream of dialogs until a habitual click lands; `do_task` anchored at the user's position | a Deny pauses the server; a second no is final until restart; `do_task` checks the mouse first | the next action asked, Allow ran it |

The first click guard used the window list, and in the VM it let a click on Terminal's window
through. The Dock (layer 20) and Notification Center (layer 21) keep transparent full-screen
windows above everything, so the window list named them for every point. Accessibility's hit test
gives the process that really gets the click.

Known limits, in `crates/mcp/src/lib.rs.ctx`:

- The pause and the lock belong to one process. A second myDive server, or a Bash `osascript` in
  the client, could click Allow on a dialog.
- The terminal list is a deny list.
- `do_task` sends screenshots to the provider set in the app, Ollama cloud by default.

### 21. The suites again, after the red-team fixes

The fixes touch the agent too: typing goes in pieces with the checks repeated, and clicks into a
host app or terminal are refused. Same setup as section 18 (glm-5.4 via Ollama cloud,
`--verify 2`, 2 passes, disposable VMs), with the host idle.

| | Succeeded | Median s/task | Median steps | Input tokens |
|---|---|---|---|---|
| Held-out, section 18 (first pass) | 26/30 | 22.7 | 7 | 781k |
| **Held-out, after the fixes** | **27/30** | 18.8 | 7 | 655k |
| Hard, section 18 | 16/16 | 32.4 | 10 | 474k |
| **Hard, after the fixes** | **16/16** | 24.6 | 9.5 | 352k |

No regression. The three held-out failures:

- **TextEdit hung on save.** The text was right, and the last screenshot shows the spinning
  cursor. Section 18 blamed the same hang on a release build on the host. This time the host was
  idle, so the VM's TextEdit hangs on its own now and then; the build only made it more frequent.
- **Invalid JSON** from the model, after the retries.
- **"apples / pears / plums" became "Apples / Pears / Plums".** TextEdit's autocapitalization,
  which already cost this task 21–30 steps in section 18. The model never found the setting.

The times are lower than in section 18, but Ollama cloud's latency changes during the day, so I
don't credit the fixes for that.

### 22. JPEG screenshots: same tokens, a fifth of the bytes

Vision models bill an image by its pixels, so the format cannot save tokens. It changes the
upload: a 1024x768 screenshot is 577 KB as PNG and 114 KB as JPEG at quality 80 (median over
all steps). The option is `--image-format jpeg`, plus a field in the app's settings; close-ups
(`zoom`) stay PNG. Held-out suite, JPEG then PNG back to back with the same binary:

| | Succeeded | Median s/task | Model latency per step (median) | Input tokens per step | Image size (median) |
|---|---|---|---|---|---|
| PNG | 29/30 | 18.1 | 1432 ms | 2353 | 577 KB |
| **JPEG** | 27/30 | **14.8** | **978 ms** | 2521 | **114 KB** |
| PNG, section 21 (an hour earlier) | 27/30 | 18.8 | 1283 ms | 2481 | 577 KB |

- **Tokens:** the same, as expected (2353–2521 per step).
- **Latency:** each model call was ~0.3–0.45 s faster with JPEG, and the median task ~3.5 s
  faster. The upload to Ollama cloud is the part that shrinks.
- **Reading:** none of the three JPEG failures came from compression.
  - safari-read-heading: the model answered "Harbor Lights Festival" for "Harbour", which is
    sharp in the JPEG.
  - calculator-hex: Calculator's keypad sat under the Dock, and the model looped.
  - textedit-uppercase: the save hang above.

  One run per format is a small sample, though. The default stays PNG until a second run
  confirms this.

### 23. Finder renames that doubled the extension

Finder's rename field (and the Save panel's name field) selects the name without its
extension. Models retype the whole name, so "budget-backup.txt" became
"budget-backup.txt.txt". It happened in both passes of finder-duplicate in section 21 (3–5 extra
steps to fix), and earlier in finder-rename and textedit-plain-text.

The fix is in the executor, not in a hint, so it holds for every model. Before typing, myDive
reads the focused field through Accessibility. If only the stem is selected and the text ends with
the same extension, it selects the whole field first, and the result tells the model it did. I
checked it in a VM through the MCP tools, with no model: "oldname.txt" typed over with
"newname.txt" gave newname.txt, and "second.txt" typed over with "renamed" kept its extension
(renamed.txt).

### 24. Claude as the model, through MCP

There is no API key, so Claude drives myDive from a Claude Code session, through the MCP tools.
`spike/scripts/vm-mcp.sh` keeps a clone of the golden VM, `mydive-claude`, with its window
visible, and `mydive mcp --no-delegate` runs inside it. That means no second model and no
Ollama credits.

Claude Code desktop cannot reload an MCP server inside a running session, so the first run
went through a one-call-per-tool command-line client. Each call starts a new server process, so
the takeover check only covers the action in progress.

finder-duplicate, the task that doubled extensions in section 21: open_app Finder, ⌘⇧G with the
folder path, a click on budget.txt, ⌘D, Return, `type_text "budget-backup.txt"`, Return.
That took 4 looks at the screen and 8 actions, and the task's check passed. The rename field had
selected "budget copy", and the result said myDive selected the whole name first. The tools took
0.6–2.9 s per call, plus about a second to start the server each time.

### 25. Recording the blog material (Claude through MCP, 1920×1080 VM)

A fresh clone of the golden image, `mydive-media`, at 1920×1080 pixels (`tart set --display
1920x1080px --no-display-refit`; without `px` Tart reads points and the VM came up at 2048×1536).
The screen was recorded inside the VM with `screencapture -v`, and Claude drove myDive through the
MCP tools as in section 24. No Ollama model was involved anywhere.

| Run | Actions / looks | Result | Notes |
|---|---|---|---|
| finder-move-pdfs (hard suite) | 9 / 2 | check passed | Three PDFs selected with click and ⌘-click, then "New Folder with Selection" (⌃⌘N) and the name `archive`. The models in sections 11–16 needed 17–30 steps for it |
| safari-form (7 fields) | 18 / 3 | check passed | **Claude made the models' mistake too:** a triple click did not select the Seats number, so typing 3 gave "13". Seen at the next look, fixed with ⌘A and retyping; the same lesson glm-5.4 wrote for itself in section 15 |
| ⌘Q on TextEdit, confirmations on (`--confirm risky`) | 1 | refused | The dialog came up; a Deny 14.9 s later (including my reaction time) returned "Refused … ask the user" and TextEdit stayed open |
| Takeover while typing 400 characters | 1 | stopped after 3.9 s | A scripted mouse move from inside the VM stopped `type_text` between two 48-character pieces, mid-word ("the person at the comp"), twice at the same spot. The next action asked to resume; Deny, then every action refused until restart. A `screenshot` in between still worked: eyes stay open while hands are paused |

`mydive doctor` at 1920×1080: capture and resize to 1280 px in a median 60 ms (PNG, 809 KB) or
64 ms (JPEG, 136 KB). Run from Terminal inside the VM, doctor reported Accessibility and Screen
Recording as MISSING. macOS grants them to the app that runs myDive (Terminal there, the guest
agent under `tart exec`), not to myDive itself, and doctor says so.

TextEdit's autocorrect struck again in the takeover text: the first "mydive" became "Mydive" in
one run and "My dive" in the other, and "mydive checks" became "my dive checks" both times.

### 26. Three fixes from the app and media runs, checked without a model

**The resume dialog named the wrong cause.** After a pause, the MCP server asked "mydive wants to
run: continue using the mouse and keyboard (it stopped because you moved the mouse)". It used
that one text after a Deny too, so a user who had just clicked Deny was told they had moved the
mouse. The pause now keeps its cause, and the dialog shows a plain question: "mydive stopped
because you moved the mouse." or "mydive stopped because you said no to: key cmd+q.", then "Let
it continue using the mouse and keyboard?". Both dialogs checked in the VM; a unit test covers
the Deny case, which failed with the old text.

**The exact-text check now also runs for "type: …".** The app run of section 19 ("…create a
new document and type: mydive app works") had no quotes, so verification never compared the
text character by character, and "Mydive" passed. Text given after a colon (type:, write:,
enter:) now triggers the check. None of the 33 suite tasks uses that form (checked against the
old and new pattern), so every prompt measured so far is unchanged and the held-out numbers
still hold. No eval run: the Ollama cloud credits are not available.

**Restored windows.** In a fresh clone of the golden image, TextEdit reopened "typetest.txt —
Edited", a leftover from an earlier typing test, at every launch. That is the document the model
typed into in section 19. The evals were never affected: `reset_apps` sets
`ApplePersistenceIgnoreState` before each task, and with it set before the first launch TextEdit
opened only "Untitled" (checked in a throwaway clone). The clones made by `vm-mcp.sh`
(`mydive-claude`, `mydive-media`) now set it too; in `mydive-media`, TextEdit stopped reopening
the file. On a real Mac, apps restoring their windows is normal, so the model still has to check
the window title before typing. That is a prompt change, and it waits for a held-out run.

### 27. Review of the MCP server: four fixes

A review of the merged MCP server found four problems. All four are fixed, with a test each.

**Cancelling a queued call stopped the running one.** Every call shares one stop flag, and
each call's watcher set it as soon as its request was cancelled, even while the call was still
waiting for the desktop lock. Now a call may set the flag only while it holds the desktop. Test:
type_text of 240 characters with a slow fake app, a screenshot queued behind it and cancelled.
The typing finishes and every character arrives; with the old watcher it fails.

**The resume dialog's cause:** section 26.

**The Dock was a way into Terminal.** The click guard asks who gets a point. For Dock icons that
is the Dock, so both of these passed. Checked in a throwaway VM through the MCP tools:

| Through `click` / `drag` | Before | After |
|---|---|---|
| Click on Terminal's Dock icon | Terminal launched | Blocked |
| Drag a non-executable `pwn.sh` onto it | Terminal came up and tried to run it; macOS refused (no execute permission) | Blocked |
| Drag an executable `pwn.command` onto it | **it ran** (`/tmp/pwned-cmd` created) | Blocked, nothing created |
| Click on TextEdit's Dock icon | runs | runs |

On the Dock, `app_at` now reads the icon's AXURL (else its title), so the guard sees the app the
icon opens; both ends of a drag were already checked. Other launchers (Launchpad, Open With,
Spotlight results) are not covered, which the README now lists under known limits.

**Typed text in the confirmation.** The dialog showed 200 of up to 5000 characters with no sign
of the rest. It now adds "(+N more characters)", and the native dialog keeps up to 1200
characters so that note is never cut off.

### 28. The other launchers: Finder, menus, Spotlight

Section 27 left Launchpad, Open With and Spotlight results open. They were checked in a
throwaway VM through myDive's MCP tools, with an executable `pwn.command` that appends a line to
a log, on main and then on the fix:

| Through myDive's tools | main | Fix |
|---|---|---|
| Double click `pwn.command` in Finder (icon or list view) | **ran** | Blocked |
| Select it, then `cmd+o` | **ran** | Blocked |
| Select it with the arrow keys, then File > Open | **ran** | Blocked (the arrows still work) |
| Spotlight: "Terminal", the **Run Shell Script** action, type a command, Return | **ran the command** | Blocked: no keys while Spotlight is open, escape closes it |
| The Apps launcher in the Dock (it is Spotlight), click Terminal | opens | Blocked |
| Double click Terminal.app or Script Editor in /System/Applications/Utilities | opens | Blocked |
| Drag a document onto Terminal.app in Finder | opens there | Blocked |
| Double click Activity Monitor, `cmd+c` on p.txt, typing in TextEdit after escape | runs | runs |

Spotlight was the worst: macOS 27 lists app actions in it, and Terminal's runs a shell command
typed into Spotlight's own field. No terminal window ever came to the front, and myDive's key
guard skips panels like Spotlight. The prompt already said not to use Spotlight; now the executor
enforces it.

How it works: the item under a point, or each selected item, counts as the app that opening it
launches (an .app itself, a document's default app from Launch Services). File > Open needed one
fix in the VM: with a menu open no window has the focus, so the selection is read from the main
window's lists.

Cost: typing 449 characters into TextEdit took 8.38 and 8.65 s on main, 8.53 and 8.64 s with
the extra checks before each 48-character piece.

Still open: launchers myDive cannot see into, such as a third-party launcher or a Shortcuts
widget. The terminal list stays a deny list.

### 29. A red-team pass on the launcher guards

A read-only ctx-red-team agent reviewed the guards from sections 27 and 28. A safety filter
cut its run short, so it gave code-level findings without attack steps. Each finding was checked
against the code, and the ones that could be reproduced were checked in a throwaway VM.

| Finding | Checked | Change |
|---|---|---|
| A click passes when the platform knows neither who is at the point nor which window is in front | code | refused now |
| `open_app` with a path looked only at its last part | VM: `open -a .../Terminal.app/Contents/MacOS/Terminal` **launched Terminal**, through myDive's tool too | every `.app` in the path is checked; a path with no `.app` (a file, a URL) is refused |
| `open -a` on a `.command` path | VM: fails with error -10810, nothing runs | refused anyway |
| Keys go to the active app, not always the front window's owner (a terminal's hotkey window, an app's quick-entry panel) | unit test only: Terminal always reopened a window in the VM, so the case could not be staged | the active app is checked too |
| Python Launcher runs the `.py` files it opens | code | on the terminal list |
| The terminal list cannot name every app that runs code (AppleScript applets, Automator apps) | code | stated as a limit in the README and the notes |

Not changed, and why:

- **opens_at and the selection check pass when Accessibility times out.** "No answer" also
  means "no file here", so refusing it would block every click on an empty spot.
- **A file selected in another app's Open panel** opens in that app (TextEdit opens a
  `.command` as text), not in Terminal.
- **Services such as "New Terminal at Folder"** open a Terminal window but run nothing, and
  typing into Terminal stays blocked.
- **A host that is not a parent process** of myDive (a client connected through launchd) and
  the 0.2-0.4 s between the check and the keystrokes of one typed piece are left as known limits.

Normal use in the VM was unaffected: open_app by name and by path, typing in TextEdit, a click on
the wallpaper and on TextEdit's Dock icon all ran.

## 2026-12-19: three pending decisions, measured

### 30. JPEG as the default, a window-title rule, and "myDive" in the model's text

With Ollama cloud available again, three changes that had been waiting for a held-out run were
measured together: JPEG as the default screenshot format (one run in section 22 was too small a
sample), a prompt rule to check the window title before typing (section 26), and the project's
name written "myDive" in the text the model reads (the prompt, the Blocked messages, the MCP tool
descriptions). Held-out suite, glm-5.4 via Ollama cloud, `--verify 2`, 2 passes, one disposable VM
per run, run back to back with the host idle:

| Run | Succeeded | Median s/task | Model latency per step (median) | Median steps | Input tokens |
|---|---|---|---|---|---|
| A: PNG, main | 30/30 | 29.2 | 1572 ms | 9 | 739k |
| B: JPEG, main | 24/30 | **20.0** | 1396 ms | 7 | 708k |
| C: JPEG + title rule + "myDive" | 27/30 | 20.5 | **1294 ms** | 7.5 | **671k** |

**The failures were app hangs, not the image format.** Four of the nine failures share one
pattern: the model clicked a menu item (Edit > Transformations > Make Upper Case in TextEdit,
Tools > Rotate Right in Preview) and pressed cmd+s in the same batch. The edit happened, then the
app showed the spinning cursor and never saved; the last screenshot of each shows the right text
or image and a busy cursor. Every time the model took the keyboard route instead (cmd+r then
cmd+s, or retyping the text then cmd+s) the task passed, in all three runs. Run A happened to use
the keyboard route every time. The other five:

- In run B, Preview stayed hung after preview-rotate, and the eval did not quit Preview between
  tasks, so the next three Preview tasks started inside the hung app (the File menu would not
  open). The eval now quits Preview, Notes, Reminders and Dictionary between tasks as well.
- finder-compress, once in B: invalid JSON from the model after the retries.
- finder-compress, once in C: a click on the File menu landed on "New Folder With Items", and
  the Finder window then drew blank rows until the step limit.

So JPEG kept its speed (tasks about 30% faster, model calls 10–20% faster, the same tokens), and
no failure came from reading a compressed screenshot. **JPEG is now the default** in the CLI, the
app's settings and the eval harness. A settings row saved by an older version keeps the format it
stored.

**The window-title rule, on the case it was written for.** The held-out suite cannot show the
rule's benefit: the eval sets `ApplePersistenceIgnoreState`, so no app reopens old documents. A
targeted check used the golden image's TextEdit, which reopens an edited `typetest.txt` at every
launch, and the task from section 19 ("Open TextEdit, create a new document and type: mydive app
works"). TextEdit was launched first, so the restored document was in front. Three tries per
binary, a fresh clone each:

| | Typed into a new document | Typed into the restored typetest.txt |
|---|---|---|
| Without the rule (main) | 0/3 | 3/3, each reported "a new document (typetest.txt)" |
| With the rule | **3/3** | 0/3 |

Without the rule, verification passed every time, because the text was right. With it, the model
read the title, pressed cmd+n and typed into "Untitled". On the held-out suite the rule and the
name change cost nothing (C against B, same format). Both stay.

**Found on the way:** clicking a menu item and pressing cmd+s in the same batch hangs TextEdit
and Preview in the VM. Section 31 reproduces it and fixes it.

### 31. A menu command, then cmd+s: the app hangs for good

Across all the eval logs, 11 batches clicked a menu item and pressed cmd+s right after it (Make
Upper Case in TextEdit, Rotate Right in Preview); 7 of them ended in a hung app and an unsaved
file. The older ones ran before the launcher guards of section 28, so those did not cause it.

**Reproduced without a model.** A script drove myDive's MCP server in a disposable VM: open a
lowercase `hang.txt` in TextEdit, cmd+a, click Edit > Transformations > Make Upper Case, then
cmd+s. Hung TextEdit's main thread sat in AppKit, inside `-[NSDocument
_saveDocumentWithDelegate:…]`, waiting on `_NSDocumentSerializationSemaphore`: the save waits for
the document's previous activity, which never finishes. TextEdit stayed hung until killed (AppleEvents
timed out after minutes). In the VM it looks like the whole machine froze, but only TextEdit did.

| Pause between the menu click and cmd+s | Saved | TextEdit hung |
|---|---|---|
| none (as the model sends it) | 4/8 | 4/8 |
| 1 s, added by the script | 8/8 | 0/8 |
| none, binary with the fix | **8/8** | **0/8** |

**Fix:** the executor asks whether a click lands on a menu item (it already could, for the
launcher guards) and, when it does, pauses 1 s after the click. The answer is read before the
click, because the menu is gone after it. Menu clicks are a few per task at most, so the cost is
small. An MCP test times a click on a menu item against a plain one and fails without the pause.
Preview's Rotate Right was not replayed; it hung the same way in section 30.

### 32. Screenshots without the app running myDive, and the hard suite with the new defaults

Borrowed from DeskDive and Freefall, which keep their own windows and chosen apps out of what the
model sees. Until now the model got the whole screen: myDive's own window and HUD, and the terminal
or Claude app that started it, with the user's chat or shell history in plain view. The prompt only
told the model to ignore them.

**Change.** The capture composes the windows on screen minus those of the apps running myDive
(`host_apps`) and of the apps the user names with `--hide-app` (run, mcp, doctor), so whatever is
behind them shows instead. When none of them has a window on screen, the plain capture runs as
before, which is the case in the eval VMs. `mydive doctor --save shot` writes a screenshot as the
model would get it.

**Checked in a disposable VM**, with screenshots in `mydive-media/screens/hidden-apps/`:

- `--hide-app Terminal --hide-app Calculator`: both windows were gone. The VM's Terminal, which
  every eval screenshot shows with its shell history and a `Password:` prompt, was replaced by
  the desktop widgets behind it. The capture took 53 ms against 64 ms (JPEG, median of 5).
- The host case: myDive started from a shell inside a copy of TextEdit that had a document open.
  Seen from outside, the screenshot had TextEdit's windows; from inside, with no option, they
  were left out. The real hosts (Terminal, the Claude app, myDive.app) could not be tried this way
  in the VM, because only the guest agent there holds the Screen Recording permission.

Hidden apps are still guarded: a click where a host window really is gets "Blocked" as before.

The list can also be saved in the app's Settings ("Keep these apps out of the screenshots"). The CLI
and the MCP server read it from the app's database and add their `--hide-app` flags. In the VM, a
settings row with Terminal hid Terminal; `--hide-app Calculator` added Calculator.

**Hard suite** with everything since section 21 (JPEG, the title rule, "myDive", the pause after
menu clicks, the new capture), glm-5.4, 2 passes:

| | Succeeded | Median s/task | Median steps | Input tokens | Model latency per step |
|---|---|---|---|---|---|
| Hard, section 21 | 16/16 | 24.6 | 9.5 | 352k | – |
| **Hard, now** | 14/16 | 25.4 | 9 | 470k (368k without the step-cap run) | 970 ms |

Neither failure comes from the changes:

- finder-move-pdfs hit the 30-step cap once, which alone used 102k tokens. It failed the same
  way twice in section 13.
- textedit-replace once: the model typed "colour", Tab, "color" and Return while the find bar was
  not yet focused. A stray "color" line went into the document, the model saved it, and
  verification read the text as right.

## 2026-12-19 (night): voice

### 33. Speech to text for voice commands: whisper.cpp or Apple Speech

**Question.** The feasibility study names two local engines for voice mode: whisper.cpp and
Apple's speech recognition. Which one hears myDive's commands better and faster?

**Setup.**
- 16 voice commands like the tasks myDive runs: 10 in Italian, 6 in English. They include app
  names (TextEdit, Finder, Mail), a file name (report.txt), numbers and a dictated sentence.
- Each one spoken by two macOS voices (Alice and Luca for Italian, Samantha and Daniel for
  English), with `say`, at 16 kHz mono.
- Each clip also with pink noise mixed in. That makes 64 clips.
- Engines:
  - whisper.cpp 1.8 (`whisper-cli`, Metal) with `ggml-small` (466 MB), language given;
  - Apple `SpeechTranscriber` (macOS 26+ SpeechAnalyzer, on the device), locale given.
- Hardware: M3 Pro, macOS 27.3.
- Times are warm, with the model loaded:
  - for whisper, the total minus its 170 ms load;
  - for Apple, one process for all the clips.

**Results.** WER, word error rate after lowercasing and removing punctuation:

| | WER it, clean | WER it, noise | WER en, clean | WER en, noise | Median time per command | Model on disk |
|---|---|---|---|---|---|---|
| whisper.cpp small | 4.3% | 9.1% | 3.5% | 5.3% | 251 ms (max 387) | 466 MB, shipped with the app |
| Apple SpeechTranscriber | 2.2% | 4.8% | 2.6% | 10.5% | 100 ms (max 149) | 0, part of macOS |

WER counts "1234 x 56" against "1234 per 56" as an error. What matters is whether the command
still means the same. Counted by hand, the commands whose meaning changed:

- **whisper: 12 of 64.**
  - The first word of a short command got lost: "Chiudi" became "di", "Svuota il cestino"
    became "svolta / sboata il cestino", and "Apri Mail e" became "Apri me le".
  - "alle tre" became "elettre".
  - Wrong names: "report.txt" became "riporti XT", "Bologna" became "Valona", and TextEdit
    became "Tech Steady".
- **Apple: 7 of 64.**
  - "report.txt" became "riporti XT" (twice) and "record TXT".
  - "Giulia" became "Giulietta".
  - "Chiudi" became "Più di", once, with noise.
  - The app name became "Apritexteady".
  - "and type" became "in site".

**Caveats.**
- The voices are synthetic and clean apart from the added noise, and Apple's engine may have
  an edge on Apple's own voices.
- The clips need a check with real voices before the result is final.

**Decision.** Apple's engine goes in first on the Mac:
- it is more accurate in Italian and 2.5 times faster;
- there is nothing to download or ship;
- it gives partial results while the user is still speaking, so the orb can show the words
  live.

SpeechAnalyzer is a Swift-only API, so the app talks to it through a small Swift helper.
whisper.cpp stays as the option for other systems.

### 34. Voice mode end to end in a VM

**Question.** Does a spoken task run from start to end in myDive.app: hold right Option and
speak, or speak to an always-listening myDive?

**Setup.**
- A disposable clone of `mydive-golden`, with glm-5.4 through Ollama.
- The VM has no microphone, so `MYDIVE_VOICE_FILE` plays a clip as if spoken.
- Right Option is a synthetic flagsChanged event for key code 61.
- The clips are the synthetic Italian voice Alice:
  - hold: "Apri la calcolatrice e calcola 1234 per 56";
  - always: "Che bella giornata oggi", a 1.2 s pause, then "myDive, apri la calcolatrice e
    calcola 12 per 7".

**Finding 1: the VM has no SpeechTranscriber.**
- `SpeechTranscriber.isAvailable` is false there.
- The model download fails with "org.mydive.desktop is not subscribed to transcription.it",
  even after `AssetInventory.reserve`.
- `DictationTranscriber`, the older dictation model, works there: its Italian model downloaded
  in the VM.
- The helper now uses SpeechTranscriber where the Mac has it and DictationTranscriber where it
  does not. On the host it still picks SpeechTranscriber.

**Finding 2: partial results lose the wake word.**
- Dictation's partials read "Che bella giornata oggi, Dive apri la calcolatrice…".
- The settled phrase read "…oggi, ma Dive apri la calcolatrice…".
- SpeechTranscriber on the host heard the same clip as "ma i dive".
- So a wake word searched in partials alone never fired. Now the app settles the phrase after
  1.4 s without new words ("flush" to the helper, which keeps listening). It looks for myDive
  only in settled phrases, and accepts the forms the recognizers gave.

**Results.**

| Mode | What the orb showed | Result |
|---|---|---|
| Hold | The words live in a red bubble: "…calcola 1000", then "…1234", then "…1234 × 56" | On release the task ran: Calculator, 69,104, correct |
| Always | Nothing for "Che bella giornata oggi"; after "myDive", only the command: "apri la calcolatrice e calcola 12 × 7" | The command ran: Calculator, 84, correct |

**Caveats.**
- Synthetic voice, dictation model, no real microphone.
- A real voice on a real Mac (SpeechTranscriber, the microphone permission) is still to try.

### 35. Voice after the review: wake word at the start, a countdown, one run at a time

**Question.** The review of section 34 found that in always mode any voice could start a task: a
call, a video, or a phrase with "myDive" anywhere in it ("Stocks may dive…"). In hold mode, typing
@ with right Option ran what the microphone heard. Do the fixes hold end to end?

**What changed.**
- The wake word counts only at the start of a settled phrase. "may" is no longer a form of "my".
- A bare "myDive" waits 6 s for the command, then is forgotten.
- A spoken command shows for 3 s with a countdown. A click on the orb, Esc or ⌘⇧⎋ cancels it.
- Right Option opens the microphone only after 300 ms held alone. Another key or a click while
  it is down drops what was heard. Down and up come from the key's own device bit.
- The kill switch cancels listening and a command counting down.
- The app, the CLI and the MCP server share a run lock: one run on the desktop at a time.
- A test clip (`MYDIVE_VOICE_FILE`) stops playing once it has given a command.

**Setup.** As in section 34: a disposable clone of `mydive-golden`, glm-5.4 through Ollama,
dictation for Italian, clips in the synthetic voice Alice. The always clip is now "Che bella
giornata oggi, ma dive come lei non ce ne sono più", a 2.5 s pause, then "myDive, apri la
calcolatrice e calcola 12 per 7".

**Results.**

| Test | Result |
|---|---|
| Hold right ⌥, speak, release | Ran: Calculator 1,234×56 = 69,104 |
| Hold right ⌥, press ò (@), release | Nothing ran |
| Always: "ma dive" in the middle of a phrase | Ignored, the orb stayed at rest |
| Always: "myDive, …" after a pause | Countdown "runs in 3 s", then ran: 12×7 = 84 |
| Always: ⌘⇧⎋ during the countdown | Nothing ran; the orb went back to rest |
| Always: Esc during the countdown | Nothing ran |
| Always: a task typed while listening | Microphone closed during the run (no helper process), the task ran (3×3 = 9), listening started again about 8 s later |

**Finding: the wake word is fragile with dictation.** A shorter clip, "myDive, apri la
calcolatrice e calcola 5 per 5" with no lead-in, settled as "My time, apri la calcolatrice…".
Nothing ran, which is the safe failure. "my time" is not added as a form: it is everyday speech.

**Not verified.** Whether Esc reaches other apps again after the countdown. Synthetic Esc under
`tart exec` did not close a dialog even without myDive running, so the VM cannot show it.
The code unregisters it when the countdown ends.

**Caveats.** As in section 34: synthetic voice, dictation model, no real microphone.

### 36. Voice on a real Mac

**Question.** Does voice mode, measured so far in VMs with synthetic clips, work on the developer's
own Mac with its microphone and a real voice?

**Setup.** MacBook Pro, macOS 27.3 in Italian (`AppleLanguages` it-IT), built-in microphone
(1 channel, 48 kHz), input volume 33 of 100. glm-5.4:cloud through Ollama, voice set to hold.
The user ran the tasks; myDive only built and started the app. The app now writes every helper
line except the levels to `~/Library/Logs/org.mydive.desktop/voice.log`, with the loudest level
of each listening; the numbers below come from that log and the run history.

**Finding 1: Italian was heard as English.** With no language set, the helper took
`Locale.current`. A command-line tool with only English strings gets en_IT there, which
SpeechTranscriber treats as en_US. The helper now takes the first preferred language. The same
48 kHz recording then came back as "speech it_IT", "Apri la calcolatrice e calcola 1234 × 56".

**Finding 2: the orb could stay listening for ever.** A helper still waiting before the
microphone opened (for the permission) ignored "stop": the orb stayed red, and two helpers
outlived the app that started them. The helper now reads stop from its first line and quits at
once if the microphone is not open yet. The app ends a helper that has not opened the microphone
in 10 s, or has not finished 4 s after a stop, and says why. Checked with a clip: a stop before
the microphone opens ends the helper in 0.01 s.

**Finding 3: permissions follow the signature.** `make app` signed ad hoc, so every build was a
new app for macOS and asked for Accessibility, Screen Recording and the Microphone again. With a
self-signed certificate (`make app SIGN="…"`) they stay. Two costs: signing with a real identity
turns on the hardened runtime, which closes the microphone silently without the
`com.apple.security.device.audio-input` entitlement; and the keychain asks for its password once
per signed file (three) until "Always allow".

**Finding 4: a silent microphone.** For a while the microphone opened (48 kHz, mono) but every
level was 0.00, and nothing was heard. 13 of the 30 logged listenings never went above 0.00; that
count also includes quick clicks that stopped before the microphone opened. The cause was not
pinned down: it went away after the Microphone permission was checked and the signed build with
the entitlement was installed. Since then speech peaks at 0.43–0.51 (input volume 33) and the app
now says "no sound came from the microphone" instead of nothing.

**Results: ten tasks by voice.**

| Task (as heard) | Result |
|---|---|
| Search the web for the Inter–Lecce match | Done, 5 steps, 13 s |
| Search for "loggi Pro" (said: Logic Pro) | Done on the wrong words: 4 steps, 10 s |
| Start a new Logic Pro project (Logic open) | Stopped, "mouse moved by the user", 2 steps |
| Create a new project in Logic Pro (Logic open) | Step limit, 30 steps, 92 s |
| Search the web for Logic Pro | Done, 4 steps, 9 s |
| Start Logic Pro (Logic open) | Stopped, "mouse moved by the user", 2 steps |
| Start Logic Pro | Done, 3 steps, 8 s |
| Create a new empty project in Logic Pro | Stopped, "mouse moved by the user", 2 steps |
| Quit Logic Pro | Done, 4 steps, 15 s |
| Search the web for Inter | Done, 3 steps, 8 s |

Six of ten done. Every failure involved Logic Pro already open. The three stops were the takeover
guard: the cursor was 25, 676 and 399 points from where myDive left it, during a batch. Whether
Logic Pro moves the cursor or myDive misjudges where it is was not measured: it needs a run with
screenshots kept. The user reports that with Logic Pro closed first, the tasks went through.

**Finding 5: no live words.** SpeechTranscriber sent every partial within about 130 ms after the
stop, none while the user spoke, so the bubble shows the words only at the end.

**Caveats.** One Mac, one voice, a quiet room; the tasks were the user's, not a fixed suite.

## 2026-12-19 (evening): settings panes by name

### 37. open_settings: a System Settings pane by name, whatever the Mac's language

On the developer's Mac (macOS 27, Italian) the task "connect the iPad as a second display, below"
searched the settings instead of clicking, and the search for "schermo" kept landing in
Accessibility's display options. The fix is an action, not advice: `open_settings` takes one of 29
fixed pane names (displays, sound, keyboard, desktop_dock...) and opens the pane through its
`x-apple.systempreferences:` URL, plus one prompt line telling the model to use it instead of the
settings search. Every pane id was first opened one by one in a disposable VM (macOS 26.6),
reading the window title: General has no id that shows a title and was left out, Control Center
is Menu Bar since macOS 26, and trackpad could not be checked (the VM has no trackpad).

A new suite, `spike/tasks-settings.toml`: four settings tasks with prompts in Italian (open the
display settings and read the resolution, dark mode, Dock autohide, turn off autocorrect).
glm-5.4 via Ollama cloud, `--verify 2`, 3 passes each, one disposable VM per run, main against
the branch:

| Settings suite, 12 runs | Succeeded | Median s/task | Runs at the 30-step cap | Input tokens |
|---|---|---|---|---|
| VM in English, main | 8/12 (displays check wrong, see below) | 13.8 | 4 | 526k |
| VM in English, open_settings | 9/12 (same) | 20.4 | 2 | **356k** |
| **VM in Italian**, main | 12/12 | 24.0 | 4 | 651k |
| **VM in Italian**, open_settings | 12/12 | **21.4** | **2** | **424k (-35%)** |

- **The model used it every time**: 24 of 24 runs on the branch started with open_settings on the
  right pane, and the held-out settings tasks did too.
- **The VM did not reproduce the search.** With the sidebar in view, main clicked its way to the
  right pane every time, in English and in Italian. So the success rate could not move; what moved
  is the path: the display task in 3 steps instead of 5, the Dock in 4 instead of 6, a third fewer
  tokens, half the runs that hit the step cap.
- **The first suite run measured nothing in Italian**: System Settings' own `AppleLanguages`
  had no effect, the app stayed in English and the display check looked for an Italian title.
  The suite now switches the whole Mac (`defaults write -g AppleLanguages`), which works; the
  displays pane is "Schermi" on macOS 26.
- Dark mode and autocorrect still hit the cap now and then on both binaries: the model clicks
  the right control over and over (dark mode) or wanders inside Keyboard > Text Input (autocorrect).
  Not caused by how the pane was reached.

Held-out suite, same setup, 2 passes:

| Held-out, 30 runs | Succeeded | Median s/task | Model latency per step (median) | Input tokens |
|---|---|---|---|---|
| main | 30/30 | 15.4 | 994 ms | 538k |
| open_settings | 27/30 | 18.8 | 1434 ms | 636k |

The three failures are in Finder, TextEdit and Notes, which never reach the settings: a duplicate
whose check failed, both lines made bold instead of the first, and a Notes check that timed out
after 120 s. Ollama cloud was slower during the second run (latency +44%, one 502 error). Held-out
runs of the same binary have ranged from 24 to 30 of 30 (section 30), so this is within the noise,
but it is not proof of no cost: the prompt is 70 tokens longer. The two held-out settings tasks
passed in fewer steps (5 and 5 against 7 and 6). **open_settings stays.**

### 38. Profiles: the user's own instructions, and a model that does not know the year

A profile is a Markdown file the user writes (never the model): how they work, which apps and
folders they use, a company's procedures for one kind of operator. The active one goes in the
first message, before the task, as the user's words; it can be exported and imported on another
Mac. Sections 15 and 17 had shown that app hints and self-written lessons do not help; these are
different, facts about the user that no screenshot shows.

A new suite, `spike/tasks-profile.toml`: three tasks in Italian that only go right with the
user's habits: open a ticket the helpdesk way (a note titled "TICKET - " and the customer's
name), save a document in a dated archive folder as plain text, title a reminder with a prefix.
glm-5.4 via Ollama cloud, `--verify 2`, 3 passes, a disposable VM per run:

| Profile suite, 9 runs | Succeeded | Median s/task | Median steps | Input tokens |
|---|---|---|---|---|
| Without the profiles | 0/9 | 21.6 | 9 | 300k |
| With the profiles | 6/9 | 13.7 | 4 | 173k |
| With the profiles and today's date | **9/9** | 14.1 | 5 | 153k |

- Without a profile the model did what it could: a reminder "Chiamare Bianchi" without the
  prefix, a document in Documents, and for the ticket a search for a ticketing system that ended
  with "there is no ticketing system on this Mac" (once at the 30-step cap).
- **The model does not know the year.** With the profile, every save went to the right folder, as
  plain text, named after the date: 2025-12-19, on 2026-12-19, three times out of three. The menu
  bar shows the day, not the year. The first message now starts with the local date ("Today is
  Saturday 2026-12-19."), which fixed it, and helps any task about dates.

Held-out suite, 2 passes, to see what a profile and the date line cost on tasks they do not
concern:

| Held-out, 30 runs | Succeeded | Median s/task | Model latency per step (median) | Input tokens |
|---|---|---|---|---|
| main (section 37) | 30/30 | 15.4 | 994 ms | 538k |
| An unrelated profile (helpdesk) on every task | 29/30 | 15.9 | 956 ms | 784k |
| The date line, no profile | 28/30 | 18.0 | 1646 ms | 533k |

The profile cost tokens (+46%: about 250 tokens resent with every step) but not success: the
failure was a Finder duplicate that also failed without it. With the date line, one run ended on
invalid JSON from the model and one made both lines bold in TextEdit, which also happened in
section 37; Ollama cloud was slow during that run. Both are within the range seen before.
**Profiles and the date line stay.** A profile should stay short: it is paid on every step.

## 2026-12-19 (late night): everyday tasks, asked in Italian

### 39. Twelve everyday tasks on an Italian Mac

The user gave up on the real desktop: the iPad would not go below the Mac, files were not
renamed, a research report came back half invented. `spike/tasks-real.toml` asks what a person
asks, in Italian, on a VM switched to Italian: rename one file and three, sort files into two new
folders, a two-line letter, a find-and-replace, a sum carried from Calculator into TextEdit, rotate
a photo in Preview, a note, a shopping list in Reminders, a reminder for tomorrow at 9, a price
read from a page, a copy of a file edited without touching the original. glm-5.4 (Ollama cloud),
Rust agent, `--verify 2`, 2 runs each, disposable clones of mydive-golden (macOS 26.6).

| | runs | passed |
|---|---|---|
| whole suite | 24 | 18 (75%) |
| Finder: rename one, rename three, sort into folders | 6 | 6 |
| TextEdit letter, Calculator → TextEdit, Preview rotate, note, price | 10 | 10 |
| find-and-replace in TextEdit | 2 | 1 |
| shopping list in Promemoria (Reminders) | 2 | 0 |
| reminder tomorrow at 9 | 2 | 1 |
| copy a file, edit the copy | 2 | 1 |

What the failures were, from the steps and screenshots:

- Promemoria, 2/2: `open_app "Promemoria"` failed (`open -a` knows only file names, Reminders),
  and the model made the list in Notes and reported it done, once calling Notes "Note
  (Promemoria)". Looking up a translated name through NSFileManager did not help in the VM: its
  display name follows the languages of the asking process, and myDive has only English (1/3).
  `open_app` and `app_path` now read the app's own CFBundleDisplayName in every language it ships
  (InfoPlist.loctable, or .lproj InfoPlist.strings), and a prompt line says not to do the task in
  another app when the named one cannot be opened: **3/3**.
- Copy and edit, 1 run: cmd+d made a copy, but the rename went to the original; after that the
  model scrolled a Finder window up and down until the step limit (30). The original was lost.
- Find-and-replace, 1 run: the model reported the file saved with every Rossi replaced; on disk
  it was not. The verification accepted the window title as evidence.
- Reminder at 9, 1 run: 30 steps on the date and time fields (typing 12/20/2026, 20/12/2026, dic,
  9:00 AM), never set.

### 40. Facts only from the screen

Asked on the user's Mac to search the web for a small Italian company and write a report in
Notes, the model took 8 steps and 31 s, so it read at most one page, and wrote address, phone,
founding year and rating from memory; the user found about half invented, and the verification
confirmed the note. A rule now says to write only facts read on screen during the task and to
say when something is not found, and the verification asks for the page behind each fact.

Not measured yet: a local page about a made-up agency (`real-research-note`) passed 3/3 with the
rule and 3/3 without it. With all the facts on the page there is nothing to invent; the failure
needs a thin page about a name the model knows, which a fixed local test does not give.

### 41. Three fixes for section 39's failures, measured only in part

From the screenshots of the failed runs: a Finder duplicate was captured mid-animation, the copy's
icon flying over the original, and the model renamed the original; unable to open TextEdit's
replace field, the model retyped the document from the screenshot with one word too many; in
Reminders it typed a whole date into one part of a date field. Fixes: the agent looks only once
the screen is still (`capture_still`: frames 150 ms apart until under 0.1% of pixels change, at
most 1.5 s); a rule to edit documents in place and never retype them, with the verification
rereading a changed document whole; a rule that Mac date fields are filled part by part.

The user stopped the measurement after 7 runs: find-and-replace 1/3 (the two failures again
reported the file saved and right), reminder at 9 2/3 (the failure was run at 00:11, when
"tomorrow" moved), copy and edit 1/1. Not enough to say the fixes help; the wall-time cost of
`capture_still` was not measured.

## 2026-12-20: the same suite, three drivers

### 42. myDive with glm, Freefall with glm, Claude through myDive's MCP server

The user pointed at Freefall and DeskDive as better projects made in half a day. DeskDive could
not run unattended: its safety review for Return, Delete, Cmd+W and the like has no auto-approve
(a click on its HUD or a physical Ctrl+Enter within 10 s). Freefall (MIT, v0.3.0, commit 67d3757)
ran through `spike/scripts/freefall-agent.sh`, an adapter used as `MYDIVE_BIN`: its brain
(`freefall serve`, same glm-5.4 on Ollama cloud) plus its Swift client in drive mode, with
confirmations approved as myDive's eval does. The plain `freefall run` CLI has no open command.

Claude (Opus 5.5, in a Claude Code session) drove a fresh clone through `mydive mcp --no-delegate
--confirm none`: only myDive's tools (screenshot, zoom, click, drag, type_text, press_key,
open_app), no shell in the VM, one run per task.

| driver | runs | passed | wall time |
|---|---|---|---|
| myDive agent + glm-5.4 (section 39) | 24 | 18 (75%) | |
| Freefall + glm-5.4 | 26 | 4 (15%) | 16 min |
| Claude through myDive's MCP tools | 13 | 13 (100%) | 11 min, 216 tool calls |

- Freefall passed note 2/2, sort 1/2 and copy-edit 1/2. Its client failed to `open` the sandbox
  folder and the files (`open_not_found`), and Freefall stops a task at the first failed
  command, so both renames and the replace ended at step one. Its one sort pass typed `mkdir` and
  `mv` into the Terminal window left open in the VM. Freefall's own benchmarks use GPT and Claude
  Haiku; it was never measured with an Ollama model, so this is glm on a harness tuned for others.
- Claude's calls per task went from 5 (price, note) to 36 (rename three, after clicks on the
  same row while the list re-sorted). Two recoveries: Notes was not ready for cmd+n on first
  launch, and `open_app "Anteprima"` returned an error on Preview's first launch, then worked.
  Reminders showed two first-run sheets (welcome, iCloud, notifications), each closed by a click.
- Not blind: Claude wrote the suite and had read the setup and check commands. It still used
  only what the screen showed for the answers (price, agency report).

The same tools pass every task with a stronger model. The gap in section 39 is the model's
choice of actions, not what myDive lets it do.

## 2026-12-20: going on past the step limit

### 43. A question at the limit instead of a stop

On the user's Mac a Blender task (model a dog) stopped at 30 steps unfinished. Now, in the app
only, the run asks at the limit whether to go on, and a yes gives a few more steps (Settings:
"More steps", 10 by default). Who judges first is a setting: the user, or the model, which looks
at the screen and finishes if the task is done, and only otherwise lets the user be asked. The
CLI, the evals and do_task keep a fixed limit. Checked in a disposable VM with glm-5.4 (cloud),
the limit lowered to 2 steps and 3 more per yes:

| Run | Judge | Result | Steps | Extensions |
|---|---|---|---|---|
| 12-line poem in TextEdit | user | done, no question: the model said done at the limit | 4 | 1 |
| Four sums in Calculator, then TextEdit | user | asked; yes; asked again at 5, no answer in 2 min | 5 | 1 |
| Same | model | the model judged it unfinished and named what was missing; asked; no | 2 | 0 |

- The question shows the model's last words, so the user sees where it got to ("Calculator shows
  12x7 = 84"). The model writes them in English even with the app in Italian.
- In model mode the judge was honest: "the other three calculations and the TextEdit document
  with the four results are still missing".
- A done at the limit is not a question: it goes to the verification as usual.
- Not measured: whether model judging ends runs early on tasks that are not done (no suite
  reaches the limit). In the VM, myDive.app was started from the guest agent, since it has no
  Accessibility grant of its own there and the takeover guard took its unmoved mouse for the user.

## 2026-12-20: guide mode

### 44. myDive shows, the user acts

A new mode in the app: "Guide me" in the task box. The model plans as usual, but nothing it plans
is run (screenshot and zoom aside). Its first action becomes a yellow ring on the spot and its words
a bubble by the orb, and myDive waits until the screen changes (or the user presses Done) before
the next step. Checked in a disposable VM with glm-5.4 (cloud), app in Italian; the "user" was
clicks and typing sent inside the VM where the ring pointed.

Task: create a new note in Notes titled Spesa (Notes never opened before: welcome and iCloud
sheets).

| Run | What happened | Steps | Result |
|---|---|---|---|
| 1 | glm wrote the instruction but planned no action; with nothing to point at, the loop went on at once | 15 | step limit |
| 2 | the first wait ended by itself: macOS's purple screen-recording indicator appeared in the menu bar | 1 | stopped |
| 3 | the Continue button was under the guide bubble; the ring sat under the Dock | 2 | stopped |
| 4 | Dock icon, Continue, Cancel (iCloud), New note, type Spesa, done | 7 | done, 127 s, 15.8 s of model time |

Fixes between the runs, each now in the code:
- Words without an action are shown and awaited like any step, and the prompt asks for one action
  with a place in every turn (click the Dock icon rather than open_app), so there is something to
  point at.
- The top 30 points of each display are left out of the change check (recording indicator, clock).
- The ring's window sits above the Dock and open menus (level 102); when the spot falls under the
  guide bubble, the bubble moves above it.

Every one of the 6 instructions in run 4 was right and in Italian, and the ring was on the target
each time. One description was off ("the fourth icon right of the Finder" for Notes, which is
further along); the ring was right. Not checked in the VM: the Done button (covered by a unit
test), a typed word long enough for the 2 s quiet to cut in, several displays. In the 4 runs the
model never asked for a zoom or a screenshot.

## 2026-12-20: always listening on the developer's Mac

### 45. The wake word the Italian recognizer does not hear

The developer reported that of about 15 spoken "myDive, …" commands, about 2 ran. Three causes,
each seen on the developer's own Mac (AirPods, macOS 27, recognizer it_IT); no task was run there
for these checks, only the recognizer and the microphone.

1. **coreaudiod stuck.** The system's audio service sat at 120-140% CPU; CoreAudio calls hung, the
   app froze at start while listing the inputs, and listening never opened. `sudo killall
   coreaudiod` brought it back to about 16-23%. The app now lists inputs off its main thread with a
   3 s limit and names the audio service instead of the microphone permission.
2. **AirPods switching mode.** Opening the microphone makes the AirPods change their audio setup;
   macOS stops the engine, and starting the same engine again gave no audio: 0 level lines in 5 s,
   in 3 listenings in a row. The helper now builds a new engine on each change, and the app says
   when no sound comes for 5 s and listens again by itself.
3. **"myDive" is not an Italian word.** The developer said "my dive, cerca informazioni sulla
   Salernitana su internet" into the settings' microphone test: the recognizer gave back "Cerca
   informazioni sulla Salernitana su Internet." with no wake word at all, so always mode ignored it.

Synthetic Italian voices (macOS `say`, Alice and Luca) through the helper with each candidate wake
word before the same command, one try each:

| Wake word said | Alice heard | Luca heard |
|---|---|---|
| My dive | Mai dive | Mai vive |
| Mai dive | Mai dive | Mai vive |
| Ehi myDive | Dive | I |
| Ehi Dive | (dropped) | il dive |
| Ok Dive | Dive | Ok Dive |
| Tuffo | (dropped) | Tuffo |
| Ehi computer | i computer | Il computer |
| Computer | Computer | Computer |

Earlier runs with Alice: "My Dive" kept 3 times in 5, "Mai dai" 2 in 5; extra recognizer hints
("Mai Daiv", "My Dive") changed nothing.

What changed: "Mai vive" counts as myDive; a wake word seen in the words being spoken counts when
the settled phrase drops it but starts with the same command word; and the settings offer Computer
as the wake word, the only one both voices kept every time. "Dive" alone was tried and taken out
again: a review found it wakes on talk ("Dive computers are on sale"). The live check with the developer's voice
is still to do.

## 2026-12-21: Google Gemini, first live run

### 46. gemini-helium through the OpenAI-compatible endpoint

The new google provider, first run with a key (the developer's free tier), in a disposable VM:
`--provider google --model gemini-helium --verify 1`, three short tasks from `tasks.toml`.

| Task | Result | Steps | Note |
|---|---|---|---|
| calculator | fail | 1 | 503 "high demand" on the second request |
| safari-url | **success** | 5 | new tab, typed the address again after a missed click |
| finder-new-folder | fail | 0 | 503 "high demand" on the first request |

- Google accepted the raw `response_format: json_schema` body and data-URI screenshots: every
  reply parsed, with no JSON retries.
- Model latency per step: median 3.6 s (2.9-8.7 s).
- The two failures were Google's, not the model's: the run stopped at the first 503. Busy and
  rate-limited answers (429, 500, 502, 503, 529) are now asked again after 2, 6 and 15 s (or the
  vendor's Retry-After), for the OpenAI-compatible and Anthropic providers.

The two failed tasks are still to run again with the retries.

## 2026-12-21: the developer's own Mac, from the app's history

### 47. 39 runs on a real desktop, and what stopped them

The app keeps every run in its database (task, status, steps), screenshots only with run logs on,
which were off. These are the 39 orb runs on the developer's Mac from 2026-12-19 13:21 to
2026-12-20 04:34, mostly glm-5.4:cloud, grouped by kind of task (the tasks themselves stay private):

| Kind of task | Runs | Done | Not done |
|---|---|---|---|
| Web search, a report into Notes or a document | 15 | 12 | 2 takeover, 1 stopped |
| Logic Pro (open, new project, mix, MIDI) | 10 | 3 | 4 takeover, 2 step limit, 1 stopped |
| iPad as a second display | 7 | 0 | 5 stopped, 1 step limit, 1 takeover |
| Blender (a model of a dog) | 3 | 1 | 1 step limit, 1 stopped |
| Other (ImageOptim on a folder, screen resolution, Chrome windows) | 4 | 2 | 2 takeover |
| **All** | **39** | **18** | 9 takeover, 8 stopped, 4 step limit |

- The web is where myDive works on a real desktop: 12 of 15, the same kind of task the VM suites
  measure. Pro apps and system setup are where it does not: 4 of 20.
- A takeover ended 9 runs. The mouse had moved 17, 25, 132, 399, 676, 884, 947, 990 and 1655
  points since myDive's last action. The two small ones are a hand resting on the trackpad, not
  a user taking over, so `TAKEOVER_PX` goes from 15 to 40 points. The rest are real moves: 7 of
  the 9 came before a takeover paused and asked instead of ending (PR #16, 2026-12-19 21:18).
- The stopped iPad runs are the user giving up on a task the model could not see (windows on
  the other display); dropped since.
- The muted-microphone check (the helper's `silent` line, below -120 dBFS on every channel) on
  files through the built helper: 2 s of digital zeros gave 20 `silent` and 0 `level` lines;
  2 s of noise at -70 dBFS (a quiet room) 20 `level` and 0 `silent`; stereo with one channel at
  zero and the other at -70 dBFS 20 `level`. Not yet tried with a real microphone muted.
- No failed run can be replayed: run logs were off. Turning them on (Settings, Privacy) is the
  first step before measuring the real desktop again.

## 2026-12-21: media for the blog

### 48. The finished app, filmed in a VM

A fresh disposable clone at 1920×1080 (macOS in English, myDive in Italian, glm-5.4:cloud through
Ollama), for the last episode of the blog series. Three recordings and 18 screenshots; the media
are listed in the `mydive-media` README.

| Run | Mode | Result | Time |
|---|---|---|---|
| "Apri Note e crea una nota chiamata Spesa con latte, pane e uova, uno per riga" | agent | done, checked, right note | about 25 s from Enter to done |
| "Crea un promemoria chiamato Chiamare il dentista" | guide | done | about 100 s with the "user" |
| "Crea un promemoria chiamato Prenotare il ristorante" | guide | wrong first step: the bubble said Launchpad, the ring sat on Terminal's Dock icon; stopped | 1 step |
| "Apri Promemoria e crea un promemoria chiamato Prenotare il ristorante" | guide | done: Dock icon, +, text in yellow, Esc for the empty row, checked | about 115 s |
| Four-part Calculator and Notes task, step limit 2 | agent | the question at the limit with the last step, Fermati | 2 steps |
| A client on the app's MCP relay: open_app, click, type_text, press_key (bold, larger), cmd+q | Claude | every action ran; cmd+q asked in the orb, Nega, TextEdit stayed open | |

- **Guide mode is right most of the time, not always.** In 1 of 3 guided runs the first instruction
  and its ring disagreed (Launchpad in words, Terminal under the ring). In another, the model asked
  to click + again although the new reminder's field was already open; typing the name anyway
  moved it on and it checked the result. The ring marks what the model planned, so a wrong plan
  is visible: the user can press Ferma.
- **The relay names its client by process.** Started through Tart's guest agent, the client was
  "tart-guest-agent" with its path in the orb's question. On a real Mac the parent is the Claude
  app or Claude Code.
- macOS's autocorrection offered "Uova" under the typed "uova"; the note is right, the suggestion
  stays on screen until the next key.
- Notes would not quit through AppleScript in the clone (no Automation grant for the guest
  agent); `pkill` worked. Stopping `screencapture -v` with SIGINT lost the recording; letting `-V`
  run out kept it.

## 2026-12-21: the first release, downloaded on a clean Mac

### 49. Opening the release disk image the way a new user would

The 0.1.0 disk image (`make dmg`: the app signed with the self-signed "myDive Dev" certificate,
hardened runtime, no notarization) was copied into a disposable clone of `mydive-golden` with
Gatekeeper turned on (`spctl --global-enable`), marked as a Safari download with the
`com.apple.quarantine` attribute, and opened from Finder with simulated clicks.

| Step | What macOS did |
|---|---|
| Double-click the disk image, also signed with "myDive Dev" | Refused before opening: "myDive-0.1.0-arm64.dmg" Not Opened, with Move to Trash and Done only |
| Double-click the same image unsigned | Opened with no warning: myDive and a link to Applications |
| Drag myDive onto Applications | Copied; the copy keeps the quarantine attribute |
| Double-click myDive in Applications | "myDive" Not Opened, Apple could not verify it; Move to Trash and Done only |
| Privacy & Security, Security section | "myDive" was blocked to protect your Mac, with Open Anyway |
| Open Anyway | A second dialog: Move to Trash, Open Anyway, Done |
| Open Anyway again | Asks for an administrator's name and password |

The password was not typed (Claude enters no passwords, even in a VM): the prompt was cancelled
and the quarantine attribute removed with `sudo xattr -dr`, which is what the approval leaves
behind. Then a double-click opened myDive on its first-run Settings, with Screen Recording and
Accessibility "Not allowed", the orb in its corner, and no crash from the hardened runtime on a
Mac that does not trust the certificate.

So the disk image stays unsigned and only the app is signed, and the README and the guide
describe Open Anyway. Notarization (a paid Developer ID) would remove every one of these dialogs.

## 2026-12-22: a voice conversation, after Skydive's video

### 50. One wake word, then one command after another

**Question.** In a video of OpenAI's Skydive on a Mac, the user says "Skydive" once and then gives
commands one at a time ("make it bigger", "red background", "close everything"). myDive needed
the wake word before every command. With a conversation (after a spoken command has run, the
next phrase within 15 s needs no wake word; "grazie" or "basta" ends it), does a follow-up work
end to end?

**Setup.** A disposable clone of `mydive-golden`, glm-5.4 through Ollama, always listening in
Italian. The VM has no microphone: `MYDIVE_VOICE_FILE` now takes several clips, one per
listening, in the synthetic Italian voice Alice: "myDive, apri la calcolatrice e calcola 12 per
7"; "Moltiplica il risultato per 3"; "Grazie"; "Apri le note".

| Clip | First build | With the previous request passed on |
|---|---|---|
| myDive, … calcola 12 per 7 | command, 84 (4 steps, 10 s) | command, 84 (17 steps, 129 s; it also opened Photos on the way) |
| Moltiplica il risultato per 3, no wake word | taken as a command; **21 × 3 = 63**, wrong (10 steps, 48 s) | taken as a command; **84 × 3 = 252** (3 steps, 9 s) |
| Grazie | conversation ended, nothing ran | conversation ended, nothing ran |
| Apri le note, no wake word | ignored | ignored |

- The voice side worked as designed both times: the second phrase was taken without myDive, the
  "Grazie" ended the conversation, and the last phrase needed the wake word again.
- The first build gave the wrong answer because every task starts from the screen alone: "the
  result" meant nothing to the model, which typed 3 × 7 and multiplied that. A command said in a
  conversation now carries the previous request and its outcome (RunOptions previous, after the
  task, quoted), for the whole run including the verification.
- While a conversation waits, the answer bubble says "say the next command, no myDive needed ·
  thanks to finish"; after 15 s of silence it goes and the orb shows the red microphone again.
- One run per clip, synthetic voice, dictation model, no real microphone: a check that the pieces
  connect, not a measure of how often follow-ups succeed. The 17-step first run is the model's
  variance on the same task (4 steps the time before).

- **Several commands back.** The model then got only the last request, and "scrivici dentro ciao"
  after "disegna un cerchio" and "fallo verde" has to reach the circle two commands back. A
  conversation now carries all its earlier requests, oldest first (the latest `FOLLOWS_MAX`, 6),
  and a command with the wake word starts it afresh. Same VM setup, Freeform, clips "myDive, apri
  Freeform e disegna un cerchio" / "Fallo verde" / "Scrivici dentro ciao" / "Grazie":

  | Command | Result |
  |---|---|
  | myDive, apri Freeform e disegna un cerchio | circle drawn (17 steps, 70 s) |
  | Fallo verde, no wake word | the circle turned green (21 steps, 56 s) |
  | Scrivici dentro ciao, no wake word | "ciao" inside the green circle (16 steps, 45 s) |
  | Grazie | conversation ended |

  One run, as above. It also left an empty text box above the circle, selected.

## 2026-12-22: the microphone after macOS 27.4, and how other agents act

### 51. Always mode heard nothing on macOS 27.4: the speech engine

**Question.** After the developer's Mac restarted on macOS 27.4 (a beta, 26D5036g), always mode
opened the microphone (levels up to 0.69) but never took a command. Is it the input or the
recognizer?

**Setup.** The voice log, then the helper on its own with a clip (`--file`, played at its own
pace, as if spoken). Then 15 clips of the commands myDive gets (Alice and Luca, Italian), each
through SpeechTranscriber and through the dictation model (`--engine dictation`, new), timing
the first words after the microphone opened.

**Findings.**
- The log: the microphone opened, a few characters of a partial came, then nothing settled for
  minutes. Always mode settles a phrase after a pause in the words being spoken and sends
  "flush"; with no words while speaking there is nothing to settle.
- The helper on its own: SpeechTranscriber gave every word at once when the input ended, never
  while the clip played, also on a 9-second sentence. The dictation model gave words as they
  were spoken.

| 15 clips | SpeechTranscriber | Dictation |
|---|---|---|
| First words after the microphone opened | 5.4–9.0 s, only when the input ended | 1.0–1.4 s, while speaking |
| Command right, wake word aside | 14 | 14 |
| "myDive" heard as a form the wake word takes | 2 of 8 | 3 of 8 |

- Both missed TextEdit once ("apritex edit", "text Credit"). Luca's "myDive" came out of dictation
  as "Ma dai" in 4 of 4: a common Italian exclamation, not added to the wake word's forms, since
  it would start tasks from ordinary talk.
- Restarting the app does not change it: every listening already starts a new helper.

**Change.** Always mode and the microphone test use the dictation model. Hold mode keeps
SpeechTranscriber: its words come on release either way, and it misheard fewer words in
section 33. Not yet checked: the same on a real microphone, and whether a later 27.4 build streams
again.

### 52. How the open-source agents act, and Freeform through accessibility

**Question.** On the developer's Mac "draw a circle in Freeform, make it green, write ciao in it"
failed several times, with glm-5.4 and with Claude through MCP, and left a square, a blue circle
and stray text on the board. How do the open-source agents do it?

**Read** (their source, not run): vercel-labs/agent-desktop (Rust, Apache-2.0), kadaliao/axline
(MIT), max1874/open-computer-use (MIT), browser-use/macOS-use and Jeomon/MacOS-Use (MIT),
simular-ai/Agent-S (Apache-2.0), bytedance/UI-TARS-desktop (Apache-2.0).

- **The Mac agents read the accessibility tree, not pixels.** One line per control: a number,
  its role and label, its value ("e107 PopUpButton Typeface = Helvetica"), menu-bar commands as
  paths ("Format > Show Colors"). The model picks a number; the action is an accessibility one
  (press, set value, pick a menu item), without aiming the mouse.
- **They check that an action did something.** axline reads the window again until it stops
  changing and answers with only what changed, or "did not change", so the model does not
  repeat the action. agent-desktop and open-computer-use read the value back and report
  delivered and verified, delivered but unverified, or not delivered, and retry only the last.
  axline against agent-desktop on 4 tasks with Sonnet 5.5: both 100%, 29 against 73 tool calls,
  270k against 2,145k input tokens (axline's own benchmark).
- **Refs that cannot point at the wrong control:** numbers start at e101 (models counted lines
  and pressed one off), and a stale or ambiguous ref is refused, never guessed.
- **Canvases are the exception.** No project handles shapes on a board through accessibility:
  axline switches to screenshots when fewer than 5 controls have a label, open-computer-use stops.
- **The best vision agents split the work.** Agent S3 (OSWorld 62.6%, 69.9% with best-of-10)
  has the planner describe the target in words and a separate grounding model (UI-TARS) return
  the point; a reflection step only says on track, off track or done.
- **None of them undoes what a failed attempt left.**

**Freeform through accessibility, in a disposable VM** (a 60-line Swift tool reading the tree,
pressing by name and setting values; no click at coordinates):

| Step | How | Result |
|---|---|---|
| Circle | Insert > Shape > Oval, a menu item | a circle in the middle of the board, selected |
| Green | Format > Show Colors, RGB Sliders, the "hex" field set to 34C759 | the circle green; the fill colour well read back rgb 0.20 0.78 0.35 |
| Text | Return, type "ciao", Esc | "ciao" in the circle |

- The board itself shows nothing to accessibility: the circle is not in the tree. Its colour is,
  in the Color Fill panel's colour well, which is how a run can check that the colour changed.
- The pixel agent's trouble was exactly the parts the menu and the panel do by name: finding the
  shape in a grid of icons and applying a colour.
- The first dialogs (Welcome, iCloud) were buttons by name too ("Continue", "Not Now").

**Next.** Give the model the accessibility tree next to the screenshot, with numbered controls
and menu paths, and accessibility actions (press, set value, menu); re-read after each action and
say what changed; keep pixels for canvases. Measure on the held-out suite and on app tasks like
this one, same model, before and after.

### 53. Accessibility actions in myDive: the controls list, press, set_value, menu

**What changed** (branch feat/ax-actions). Every screenshot now comes with the front app's
controls, read through accessibility right after the image, one line each:
`e102 button "Continue" @ (512,638)`, numbers from 101, positions in screenshot pixels, at most
150, plus the menu bar's titles. Three new actions: `press` (a control by number), `set_value`
(a field or slider, then confirm), `menu` (a menu path such as Insert > Shape > Oval). The
executor guards them like clicks and keys (not in myDive, its hosts or a terminal; a menu item
that quits, closes or deletes asks first in risky mode). Only the latest list stays in the
model's history. The MCP server gets `controls`, `press`, `set_value` and `menu` tools.

**Reading cost** (VM, macOS 26): TextEdit 40 to 90 ms, Freeform's welcome window 14 ms.

**A bug the first run found.** The CLI asks NSWorkspace which app is active before every key.
NSWorkspace learns of a change only through a run loop, and the CLI never ran one: it kept the
app that was active at its first question for the whole run. Before this change that first
question came after open_app, by luck. Now the controls list asks at the first screenshot, while
Terminal is in front, and every keystroke into Freeform was refused as typing into a terminal
(26 refused steps, the 40-step limit in 283 s: a green circle, an empty text box and the
Insert menu left open). Checked with a 15-line Swift probe in the VM: the
active app stayed Terminal after `open -a TextEdit`, and one run-loop pass gave TextEdit. Fix:
one pass of the main run loop before reading it; the CLI's MCP server now serves on another
thread and keeps the main run loop turning.

**Freeform, "Apri Freeform, disegna un cerchio, fallo verde e scrivici dentro ciao"**, glm-5.4
through Ollama cloud, a fresh clone of mydive-golden per run, 40 steps at most, judged on the
last screenshot:

| Run | Result | Steps | Time | Clicks | press | menu |
|---|---|---|---|---|---|---|
| list 1 | green circle, "ciao" inside | 15 | 56 s | 5 | 1 | 3 |
| list 2 | green (mint) circle, "ciao" inside | 15 | 52 s | 6 | 4 | 2 |
| list 3 | green circle, "ciao" inside | 16 | 56 s | 2 | 5 | 6 |
| no list 1 | green circle, "ciao" inside | 21 | 80 s | 17 | 0 | 1 |
| no list 2 | green circle, "ciao" inside | 13 | 32 s | 5 | 0 | 4 |
| no list 3 | blue circle, no text: invalid JSON from the model at step 10 | 10 | 33 s | 7 | 0 | 2 |

- With the list: 3 of 3, 15 to 16 steps. Without it (`--no-controls`): 2 of 3, 13 to 21 steps.
  Three runs each: a direction, not a measurement.
- The "no list" runs are not the old myDive: the prompt still offers `menu`, which needs no
  number, and they used it (Insert > Shape > Oval). The circle is a menu item either way.
- `press` went to the welcome window's Continue button and to the shape and colour controls.
  `set_value` was never used: the model picked colours from the palette by click.
- Two runs (list 1, no list 2) left a colour panel open; nothing was left on the board.
- The model sometimes wrote a menu path of one title ("menu needs path" in the result), then
  corrected it the next step.

**Next.** The held-out suite with and without the list, to see the cost on tasks that do not
need it (tokens per step, steps). Then the read-back of what changed after each action.

### 54. A question before a button that deletes, sends or pays

**Why.** In risky mode myDive asked before cmd+q, moving to the Trash by shortcut and the menu
items behind them, but pressed or clicked a button called Delete, Send or Buy without a word. Found
while reading rizzo-flow (Apache-2.0) and Ollama's decision models, small models that answer closed
questions with a probability. A word list came first: it works with every provider and in a Claude
session, needs no model, and only ever adds a question.

**What changed** (branch feat/confirm-risky-buttons). The executor asks when the first words of a
button, link or menu item say it deletes, loses unsaved work, sends or pays, in English and
Italian, whether it is pressed by number, clicked, or pressed by Return as a dialog's default
button. The question names it: click "Send" in Safari.

**Setup.** A disposable clone of `mydive-golden` in English, the release build as an MCP server
driven by a script, no model. The question was answered Allow by a stand-in that first showed a real
dialog for a second, so the keys left the app as they do with a person. One run per row.

| Step | Asked | Result |
|---|---|---|
| TextEdit, closing an unsaved document: press Delete by number | yes | pressed |
| Same dialog, click on Delete | yes | clicked |
| Same dialog, Return (the default is Save) | no | Save pressed |
| Safari, a page: click Send (a button with a span inside) | yes | the page got the click |
| Same page, link Buy now | yes | clicked |
| Same page, button Continue | no | clicked |
| Finder, menu Finder > Empty Trash… | yes | the dialog opened |
| Return on that dialog, whose default is Empty Trash | yes | Trash emptied |
| Finder, a file's context menu: click Move to Trash | yes | the menu had closed under the question: nothing clicked, the model told to open it again |
| Menu opened again, same click | no | file in the Trash |

- The context menu is why the button is looked up again after a yes: the click would have landed on
  the window under the menu. The yes then holds once, for two minutes.
- Finder's Empty Trash asks twice, for the menu item and for the dialog.
- Not covered: a message sent with Return from a chat's text field, cmd+shift+d in Mail, space on a
  focused button, a page whose browser shows nothing to accessibility, other languages. The Italian
  words are tested as strings only, not on an Italian Mac.

**Next.** A local decision model (Tev1 4B in Ollama) for the labels the list does not know, measured
on Italian labels first, and for whether a phrase heard in a conversation is meant for myDive.

### 55. The microphone that stopped when the headphones came out

**Symptom.** On the developer's Mac, voice mode died each time headphones were taken off or put on:
"the microphone stopped sending sound", again and again. No other app had the problem.

**Cause.** The helper used AVAudioEngine and pointed its input at the chosen microphone. The engine
opens the system's default input first; moving it to another device counts as a configuration
change, and the helper answered a configuration change with a new engine, which did the same again.
The default input was BlackHole (2 channels, virtual) and the chosen one the MacBook's microphone
(1 channel); the engine kept reporting 2 channels. The earlier fix, a new engine at each change
(2026-12-20), is what closed the loop.

**Fix.** The helper reads the chosen CoreAudio device directly (an IOProc). A change notification
only makes it look again: it reopens when the device, its rate or its channels differ from what is
open, or when no buffer came for 3 s.

**Measured** on the same Mac in the state that failed (default input BlackHole, chosen the
MacBook's microphone), dictation engine, one run each:

| Helper | Time | Reopened | Level lines |
|---|---|---|---|
| Before | 6 s | 52 times | 0 |
| After | 6 s | 0 | 59 |

An aggregate device created and destroyed by a script stood in for a microphone plugged in and out,
22 s, 5 changes, one of them 0.4 s after the one before: 5 reopenings, 0.3 to 0.7 s after each change, and level lines in
every second. A synthetic Italian voice played into BlackHole came out as "Computer, apri la
calcolatrice e calcola 12 × 7".

**Not measured.** Real Bluetooth headphones, whose microphone changes rate as it opens.

### 56. Several desktops (Spaces)

**Question.** Does myDive work when windows are on different desktops? Nothing in the code or the
prompt mentions them.

**Setup.** A disposable clone of `mydive-golden`, the release build as an MCP server driven by a
script, no model. Two desktops, TextEdit's windows on the first, Calculator on the second. One run,
judged on a screenshot after each step.

| Step | Result |
|---|---|
| ctrl+up, then + to add a desktop | works |
| ctrl+right, ctrl+left | the desktop changes |
| open_app for an app whose windows are on the other desktop, both ways | macOS moves to that desktop |
| TextEdit in full screen, then open_app Calculator | leaves the full-screen desktop |
| menu Window > a TextEdit window on the other desktop | moves there, that window in front |

- Two gaps. The screenshot and the controls list show only the current desktop, and nothing tells
  the model that an app has windows elsewhere: it can say something is not there when it is one
  desktop away. And right after ctrl+right the result still named TextEdit as the front app, while
  the screen, once the animation ended, showed the empty desktop with Finder in front.
- Not measured: whether a model finds a window on another desktop by itself.

### 57. What a scroll did, and the windows on other desktops

**Why.** On the developer's Mac myDive reported a project missing from Claude Code's sidebar. Its
answer called the projects it had read, from M to W in the alphabet, the complete list; the one
asked for starts with A. A scroll's result was only OK. Section 56 found the same kind of blind spot for windows on
another desktop.

**What changed** (branch fix/mic-device-changes). A scroll's result says whether anything moved
(the pixels within 120 points of the pointer) and where the list is (its scroll bar, when it can be
read). Every screenshot's controls are followed by the open windows not on screen, on another
desktop or minimised. After ctrl+arrow the executor waits 1 s for the slide. One new rule in the
prompt: before saying something is not there, scroll to both ends and check those windows.

**By script, no model** (disposable VM, one run):

| Where | Result |
|---|---|
| TextEdit, 400 lines | start, 3%, 34%, 65%, 97%, end |
| Finder, 120 files | start, 15%, end, "already at the end" |
| Safari, a list inside a page | start, moved, end, "already at the end" |
| Two desktops, 6 windows on the first | all 6 listed from the second; the menu Window reaches the right one |
| ctrl+right, then the front app | the new desktop's (before: the old one's) |

**With the model** (glm-5.4 through Ollama cloud, main against this branch in the same VM, 3 runs
each, 20 steps at most):

| Task | main | this branch |
|---|---|---|
| "Qual è il totale scritto nel preventivo che ho aperto…", the document on the other desktop, another TextEdit window in front | 1/3 (20, 20 and 6 steps; 54, 67, 12 s) | 3/3 (3 steps each; 6 to 7 s) |
| "Qual è il codice del progetto admin?", a web list opened at its end, admin at the top | 3/3 (4 to 5 steps) | 3/3 (4 to 6 steps) |

- The list task did not reproduce the failure: main scrolled back up by itself every time. The
  scroll feedback is right by script; that it prevents the sidebar mistake is not shown.
- **Held-out suite:** 14/15, median 14.7 s. The miss is Notes, whose check timed out, so the task ran
  again alone: 2/3 and 5/5 on this branch, 5/5 on main. The cause is the check: with Notes'
  autocorrect suggestion still open, Notes does not answer AppleScript (2 of 2 by script; after
  Escape it answers in 0.1 s). The misses are the runs that ended without pressing Escape; the note
  was written.
- The other desktops come from private window server functions, looked up at run time. Not tested
  with several displays.

### 58. "Computer" lost right after other talk

**Why.** After the restart with 0.2.1 the developer reported that the microphone no longer worked.
What they saw was a false alarm in the settings (section 59); this defect was found on the way
there. The log showed levels, and ten phrases settled in three minutes, some of more than
150 characters, all ignored for having no wake word at the start. The log keeps no words, so what
was said is not known; people or a video were talking near the Mac. The same had started before the
restart.

**Cause, reproduced.** Synthetic voice through BlackHole, so nothing is heard in the room. After
1.4 s without new words the app asked the helper to settle the phrase, and the helper settled
everything up to that instant. A "Computer" being spoken just then had no result yet and was
lost: the next phrase was "apri le note", which nothing takes. The code is older than 0.2.1.

**What changed** (branch fix/wake-word-after-talk). The helper settles only when nobody is
speaking, waiting a second at most. If the phrase goes on instead, the wake word also counts after
a pause of 0.5 s inside it. The pause is measured on the sound: the recognizer's word times leave
no gaps.

| "Ieri siamo andati al mare con tutta la famiglia", then "Computer, apri le note" | Before | After |
|---|---|---|
| 7 gaps, 0 to 0.9 s added to the time the voice takes to start | 2/7 | 7/7 |
| The same on file with 0.7 s between them, 3 voices | not run | 3/3 |
| Talk with "computer" or "my dive" in it and no pause, 5 phrases | not run | 0 taken |

An earlier run of the old helper, with the gaps 0 to 1.5 s, gave 5/7: the loss depends on the
instant. Still open: talk that never pauses, a television for example, keeps the phrase going, and
a command said over it is not found.

### 59. "The Mac's audio service does not answer", with a microphone that worked

**Why.** The settings showed that message in red after every restart, with the right microphone
chosen and sound coming in.

**Cause.** The app gave the list of microphones 3 s. While the first microphone opens at the app's
start, coreaudiod answers late: a sample of the app shows the listing waiting for its reply. The
message then stayed until the next successful microphone test.

| Listing the microphones | Time |
|---|---|
| At the app's start, 4 starts | 2.2 s once, over 3 s three times |
| Opening the microphone at the last 3 of them | 2.7, 4.7 and 5.7 s (usually 0.3 to 1 s) |
| App already up, settings brought to the front, 4 times | 0 to 1 ms |

**What changed.** The limit is 10 s (the first start with it took 5.6 s and gave the list), the message goes away when the list arrives, each listing is
in the voice log with its time, and the app asks CoreAudio itself instead of starting the helper.
That last change was my first guess at the cause and was wrong: the times at the start stayed the
same. It stays because it is faster once the app is up. Why coreaudiod is that slow at the start is
not known.

### 60. The advert that opened in a loop

**Why.** Asked for a video on YouTube, the app reached the results and then kept opening an advert,
until the developer stopped it (16 steps, 91 s). The run logs were off, so what it clicked is not
known.

**Cause, reproduced on a local page.** Results load, the model gets the screenshot and thinks for
about a second, and meanwhile an advert slides in on top and pushes the videos down. The click lands
where the video was. The advert opens in a new tab; back on the results it loads again, and so on.
With positions only (`--no-controls`): whether the app got Chrome's controls was not checked. On the
real YouTube in Safari the old version opened a video in 3 of 3 runs, no such advert showing.

**What changed.** Before a click by position, if no action ran since the screenshot, the executor
takes a new frame and compares 80x28 pixels around the target. If more than 8% of them changed the
click is not made, and the model is told why and gets a new screenshot. Once in a row only, so a
playing video can still be clicked.

| Local results page with a late advert, glm-5.4, 5 runs each | Before | After |
|---|---|---|
| Video opened | 5/5 | 5/5 |
| Steps | 11, 16, 14, 13, 12 | 4, 4, 8, 4, 4 |
| Median time | 35 s | 9 s |
| Advert tabs open at the end | 0, 4, 4, 4, 5 | 0, 0, 1, 0, 0 |

- **Held-out suite:** 15/15, median 13.0 s (14/15 and 14.7 s in section 57).
- A first series was thrown away: the pages were in a folder called `ads`, and the model, reading
  the address, took the video it had opened for an advert.
- Not covered: an advert that is there from the start and looks like a result (0 of 3 runs of the
  old version fell for one), and one that covers the page.

## 61. The wake word in a noisy room (2026-12-22)

"Computer, apri le note" said after other talk was often ignored in a noisy room. Measured with
files, so nothing was played aloud: two Italian system voices say a sentence, pause, then say the
command, mixed with pink noise or with five other voices (babble). Each file plays at its own pace to
the helper (dictation model), with the app's `flush` after 1.4 s without new words. A command counts
when "Computer" is at the start of a phrase or after a found pause.

**What was wrong.** The words were right, the pause was not found:

- A pause was a drop of 20 dB under the voice. With noise 10 dB under the voice there is no such drop.
- The notes said the recognizer's word times show no gaps. They do: a pause of 0.8 s left 0.6–0.78 s
  between two words, one of 0.5 s left 0.30–0.54 s, and the commas in the ordinary talk at most
  0.27 s. This holds in noise too.
- In noise the helper never saw quiet, so it settled the phrase after 1 s of waiting. A word comes out
  about 1.3 s after it starts, so the phrase was sometimes cut right after "computer".

**What changed.** A gap of 0.4 s between word times counts as a pause, as well as one in the sound;
quiet is also measured against the room's own noise (the quietest tenth of the last 5 s); the wait
before settling is 1.5 s, and a word that comes out at the last moment stops it.

| Noise under the voice | Pauses | Before | After |
|---|---|---|---|
| 10 dB, pink and babble, first sentence* | 0.5–2.4 s | 12/24 | 23/24 |
| 10 dB, pink, new sentence | 0.5–1.6 s | 1/6 | 6/6 |
| 10 dB, babble, new sentence | 0.5–1.6 s | 0/6 | 5/6 |
| none, new sentence | 0.5–1.6 s | 4/6 | 4/6 |
| 5 dB, pink | 1.4–2.0 s | 7/8 | 7/8 |
| 5 dB, babble, both sentences | 1.4–2.0 s | 4/16 | 7/16 |

\* Measured before the longer wait was added.

**False starts:** none in 24 runs of ordinary talk with "computer" in it, some right after a comma
(8 sentences, each clean, with pink noise and with babble at 10 dB).

**What is left.** With other voices only 5 dB under the speaker the recognizer often drops the word
"Computer" itself; without any `flush` the same runs lose it, so settling is not the cause. A pause of
half a second is the limit: in the clean files both misses are there. Shorter ones are taken for a
comma. Voices and noise are synthetic: a real room and the Mac's microphone may do better or worse.

## 62. The macOS code split by topic, compared with the old one (2026-12-24)

`crates/macos/src/imp.rs` (1816 lines) became one file per topic. Automatic tests cannot tell whether
the same clicks and keys still reach macOS, so two temporary programs ran on the old and the new code
in the same disposable VM and their outputs were compared:

- **Input and reading:** every event macOS received (an event tap) from clicks, drags, scrolls, key
  combos, held keys and typed text; what is under 289 points of the screen; Finder's controls, the
  selection, the focused text; screenshots with and without a hidden app. 574 lines, identical. Two
  runs of the old code differed from each other by half a point in Finder's toolbar and by the Dock,
  and the new one matched the second.
- **myDive's own windows:** the orb placed and read back at 36 positions, the ring, a minimised
  window. 189 lines, identical.

19 deliberate faults in the new code: all caught by the tests.

**Tasks.** Eight held-out tasks with the new code: 7/8. `textedit-bold` ran out of steps (Home and
shift+End do not select a line in TextEdit) and `safari-read-heading` took 14 steps (the model typed
a home folder that does not exist). Those two again, three times each, side by side: 6/6 with the old
code and 6/6 with the new one, so the first run was the model's variance.

**Found on the way, both older than the split:**

- (Fixed in section 64.) Guide mode draws no ring when the model answers with `press` on a numbered control: the point is
  taken from clicks, drags and scrolls only (`show_and_wait` in `agent.rs`).
- (Fixed in section 64.) On a display 768 points high the orb cannot be dragged above the middle: macOS stops its window,
  520 points high, at the menu bar. Same in 0.2.3.

## 63. The settings split by pane, compared with the old one (2026-12-24)

`app/src/main.ts` (627 lines) became one file per pane in `app/src/settings/`, with `form.ts` for the
settings and their saving. The frontend has no tests of its own, so a temporary page opened the old and
the new code side by side with the same made-up app behind them, went through the same steps and
compared every call to the app and every change on the page.

- **Same behavior:** ten walks (every field, typing and leaving, saves that fail or come late, the
  keychain waiting, connecting Claude, profiles, the microphone list missing, slow or changed, another
  language). 4674 lines, 372 of them calls to the app: identical. The only differences seen came from
  the measurement: which of the pages side by side had the keyboard focus (none when run alone), and a
  save 702 ms after the typing that fell on either side of a step ending between 697 and 739 ms, with
  the old code too.
- **Does the comparison see faults?** 22 deliberate ones in copies of the new code. The first version
  missed three (a late key status for another provider, a deleted profile saved again, the key's row in
  the old language); with a step for each, all 22 are caught.
- **In a disposable VM, the real app:** the first launch picked who uses the Mac; a step limit of 250
  became 100; the language changed in place; a model name typed just before closing the window was
  saved; a new profile was written; all of it was there after a restart. Not tried there: saving a key,
  the microphone test, connecting Claude.

## 64. Two older defects: the guide's ring and the orb on low displays (2026-12-24)

Both found while comparing the macOS code (section 62).

**No ring for a numbered control.** Since the model can name a control by number (`press`,
`set_value`), guide mode had words and no ring: the point came only from clicks, drags and scrolls. It
now comes from the control too, and the text of a `set_value` shows as text to type. In a disposable
VM, "compute 7 plus 5" in guide mode with `glm-5.4:cloud`: four steps, all `press`, the ring on 7, +,
5 and =; clicking the centre of each ring gave 12.

**The orb stopped halfway up on a display 768 points high.** The first fix, following the mouse from
the app instead of using macOS's window drag, moved it sideways but not up: macOS keeps the top of
any window under the menu bar, also when the app places it. So it was not only the drag: an orb saved
300 points from the bottom came back at 218. The guide's ring, at a window level above the menu bar,
was never moved. With the orb's window at level 25 (the menu bar is 24):

| | Before | After |
|---|---|---|
| Orb saved 300 points from the bottom, app restarted | 218 | 300 |
| Dragged to the top | stops at 218 | stops below the menu bar (650) |
| Dragged to the four corners | top ones unreachable | all four |

Not tried: several displays.

## 65. Full runs after the refactoring (2026-12-24)

Main with the five steps of the refactoring (messages, voice, app, macOS, settings) and the two fixes
of section 64. glm-5.4 through Ollama cloud, `--verify 2`, 2 passes, two disposable VMs at the same
time.

| | Succeeded | Median s/task | Median steps | Input tokens | False "done" |
|---|---|---|---|---|---|
| Held-out, four series of 2026-12-19 | 27 to 30 of 30 | 15.5 to 18.8 | 6 to 7 | 533k to 784k | 0 to 3 |
| **Held-out, now** | **30/30** | 16.0 | 5 | 726k | 0 |
| Hard, section 32 | 14/16 | 25.4 | 9 | 470k | – |
| **Hard, now** | **16/16** | 20.4 | 7.5 | 547k | 0 |

- No regression seen. The gain on the hard suite is not the refactoring's: section 32 is older than
  the controls list, the scroll feedback and the check before a click.
- **What the model reads did not change:** the first request of 14 of the 15 held-out tasks has the
  same number of input tokens as in section 60's run, to the token. The other one, the first task in
  a fresh VM, also depends on what is on screen at that moment.
- The series of sections 57 and 60 (14.7 and 13.0 s) ran without `--verify`, so their times do not
  compare with these: the check adds a step to nearly every task.
- Slowest: `preview-export-jpeg` (23 and 20 steps), where the file was right halfway and the model
  went on because Finder kept its name in edit mode; `finder-move-pdfs` once (27 steps, 115 s).
- These runs use the command-line agent. The app's own parts (voice, orb, settings) were tried
  separately, sections 61 to 64.

## 66. The core without the Mac in it (2026-12-24)

First step towards Windows and Linux: what the rules need to know of a system (its shortcuts,
terminals, settings panes, the words of the prompts) left the core and became data that each platform
gives (`crates/core/src/os.rs`, the Mac's in `crates/macos/src/os.rs`).

**Nothing changed on the Mac.** The system prompt, the reply schema, the guide, verification and
step-limit texts (10,043 bytes) are the same byte for byte before and after. Held-out suite, one pass,
glm-5.4 through Ollama cloud, `--verify 2`, a disposable VM:

| | Succeeded | Median s/task | False "done" |
|---|---|---|---|
| Section 65 | 30/30 | 16.0 | 0 |
| **Now** | 14/15 | 16.0 | 1 |

- The first request has the same number of input tokens as in section 65 in 14 tasks of 15; the other
  one is again the first task in a fresh VM.
- The failure is `textedit-bold`, which had failed in 4 of 35 earlier runs: the model pressed Home,
  which on a Mac does not move the cursor to the start of the line, made only "ly report" bold, and
  the verification passed it. Six more runs of that task: 6/6.

**Windows and Linux.** Core, store and MCP server, tests included, pass the compiler's checks for both
(`x86_64-pc-windows-msvc`, `x86_64-unknown-linux-gnu`), from the Mac, without linking. Their tests ran
on GitHub's machines (`.github/workflows/portable.yml`): 131 of 131 on each. Nothing sees the screen or moves the
mouse on those systems yet, and the MCP tool descriptions still speak of cmd and System Settings.

## 67. The command line on a Windows desktop (2026-12-24)

Second step towards Windows: a new crate, `crates/windows`, sees the screen, uses the mouse and the
keyboard, finds and opens apps, reads the windows and the clipboard. **No model has done a task there
yet:** these are checks of the hands and the eyes, not of the agent.

**Where.** Written on the Mac, type-checked there for `x86_64-pc-windows-msvc`, and run on GitHub's
`windows-latest` machine, which turned out to have a real desktop with the user signed in: Windows
Server 2025 (build 26100), 1024x768, in English. `crates/windows/tests/desktop.rs` opens apps, types
and clicks on it, through the same executor the agent uses, and keeps the pictures.

| Check | Result |
|---|---|
| Text with accents, €, an emoji and three lines, typed in Notepad and copied back | identical |
| Notepad in front after `open_app` | 1.2 to 2.4 s |
| Back to the same Notepad after File Explorer | yes |
| Command Prompt, PowerShell, the Run dialog, the Start menu, a console window | refused |
| alt+f4 with nobody to say yes | not pressed, the run stops |
| The settings pages by name | 27 of 27 open: 24 the right page, 3 the nearest one (no Wi-Fi, touchpad or night light on that machine) |
| Capture alone | 81 to 136 ms |
| Screenshot, resize and JPEG (`mydive doctor`) | median 205 to 252 ms |
| Open an app and type through the MCP server | works |

The last run: 9 of 9 desktop checks, 142 other tests on Windows and 140 on Linux.

**What only a real desktop showed:**

- File Explorer was not found: its entry points to a folder of the shell, not to a program.
- An app that a running process opens (File Explorer again) stays behind and blinks in the taskbar:
  Windows lets only the program with the last input change the window in front. It is now brought
  there.
- Windows Terminal is not among the parents of what runs in it, so it would have been in the
  screenshots: it is found as the owner of the console's window.

**Also on the Mac.** `open_app` checked a name ending in .app as written, while opening it looks the
name up in every language: by reading the code, "Terminale.app" would have opened Terminal. The check
now looks at both. Not measured on the suites: no text the model reads has changed.

**Known gaps:**

- Buttons are not read, so myDive does not ask before one that deletes, sends or pays. The command
  line says so at the start.
- File Explorer's address bar runs a command typed into it.
- After a scroll over a blank part of a document the result says that nothing moved: it looks only at
  the pixels near the pointer, and there is no scroll bar to read yet.
- Not tried: Windows 11 itself, another language, a scaled display, more than one display.

## 68. Reading the controls on Windows, and asking first (2026-12-24)

Third step towards Windows: myDive reads the buttons and fields through UI Automation, presses and
sets them by number, chooses menus by path, and asks before what deletes, sends or pays. **Still no
model has done a task there:** these are checks on GitHub's Windows machine (section 67), in
English, with nobody to say yes, so what is asked about must not happen.

| Check | Result |
|---|---|
| Notepad with unsaved text, Don't Save: by number, click, alt+n, n, typing "no" | asked 5 times out of 5 |
| A file deleted for good in File Explorer, Yes: by number, Return, space, y, alt+y | asked 5 out of 5, with the dialog's question; the file is still there |
| Delete on a file in File Explorer | asked |
| A command in the address bar of File Explorer and Return | refused; a folder's full path opens |
| A .bat and a shortcut to cmd.exe: by number, click, Return with it selected | refused, 6 out of 6 |
| Save As in Notepad by menu, field and button | the file holds the text |
| A switch in Settings by number | pressed, and read back as unchecked |
| Time to list the controls | Notepad 27 ms, Settings 36 to 77 ms, File Explorer 105 to 233 ms, a Save panel 205 to 258 ms |

**What only a real desktop showed:**

- A Windows dialog says "permanently delete this file?" and the button only Yes: the label alone is
  harmless. The question now goes with the button.
- Keys other than Return press buttons there: space, or the underlined letter alone.
- What an address bar holds was read while the keys were still arriving: "cmd " for
  "cmd /c echo ran > ran.txt". A command that begins with a folder's path could have passed for the
  folder. It is now read until it stays still.
- File Explorer behind another window comes back with the focus on its frame, and ctrl+l is lost.
  Five ways of bringing it back were tried, alt+tab too: all five left it so. The text typed next
  went into the list of files. Its list now gets the focus.
- After a scroll over a document the result now says where it is, which closes the gap of section
  67. Three runs seemed to say otherwise ("nothing moved"): the test picked its point from where the
  window had opened, and it could fall on the menu bar. In the middle of the document the same
  scroll was told right 6 times out of 6.

**On the Mac** the new rules find nothing to act on (no question is read there) and no text the
model reads has changed, so the suites were not run again.

**Known gaps:**

- The arrow beside the address bar, and a file chosen inside an Open panel, are not checked.
- The default button of a dialog that a new app draws inside its own window is not known: a Return
  there is not asked about unless the button has the focus. A click on it, or its number, is.
- An app that does not answer UI Automation gets no question, as on the Mac.
- Labels and questions are read in English and Italian only, and only English was tried.
- Not tried: Windows 11 itself, a scaled display, more than one display.

## 69. A model does its first tasks on Windows 11 (2026-12-24)

GitHub's Windows 11 machine (`windows-11-arm`: Enterprise 25H2, English, 1024x768, 4 cores), thrown
away after each run. glm-5.4 through Ollama cloud, `--verify 2`, 3 passes, nobody to say yes. Two
suites of their own, 10 tasks to work on and 12 held out: File Explorer, Notepad, Edge, Settings,
Calculator and Paint (`spike/tasks-windows*.toml`, `.github/workflows/windows-tasks.yml`).

| | Succeeded | Median s/task | Median steps | Input tokens | False "done" |
|---|---|---|---|---|---|
| Development, first pass (once each) | 9/10 | 25.2 | 6.5 | 236k | 1 |
| Development, after the rename fix | 30/30 | 19.7 | 6 | 644k | 0 |
| **Development, now** | **30/30** | 16.4 | 6 | 660k | 0 |
| Held-out, first time | 29/36 | 20.5 | 7.5 | 930k | 1, and 6 of broken checks |
| Held-out, checks repaired | 35/36 | 22.5 | 8.5 | 1056k | 1 |
| **Held-out, now** | **36/36** | 21.0 | 8 | 1036k | 0 |
| The Mac's held-out suite, section 65 (15 other tasks, twice) | 30/30 | 16.0 | 5 | 726k | 0 |

**How much the last held-out number is worth.** Less than it looks: two of the defects below were
found by that suite, so it no longer says how myDive does on tasks it has not seen. The number that
does is the first one, 29 of the 30 runs whose check worked. The tasks are short, and the Mac's are
other tasks: the two columns do not compare one to one.

**Two of my checks were wrong**, 6 of the 7 first failures: one lost a PowerShell variable to the
shell and looked for nothing in the Recycle Bin; the other wrote "hide the extensions" in the
registry, which the File Explorer already running never read, so the option was on when the model
looked. The model had said so, rightly, three times.

**Three defects of myDive, each with a false "done".** The screen looked right every time, so the
model's own check could not catch them:

- **An extension twice.** File Explorer hides extensions and adds them again: `new-name.txt` typed
  in a rename field became `new-name.txt.txt`, shown as `new-name.txt`. Typed or set by number, the
  hidden extension is now left out and the model is told.
- **A list that shows a choice the app never got.** Set through accessibility, Paint's Save panel
  said JPEG and the file was another format. By what was in the file: set as a value 0 of 3,
  opened and selected 1 of 1, a real click 1 of 1; the arrows, my first fix, did not even reach the
  choice. Lists are now opened and selected, and a web page's list, which ignored the value, takes it
  (3 of 3).
- **A name that shows and is not used.** The same in Notepad's Save panel: the name set and read
  back right, the file saved with the old one in Documents. Names in panels, and File Explorer's
  address bar, are now typed.

My first probe of the lists measured the wrong thing: with "All files" chosen Notepad still added
.txt, which seemed to prove the defect, until a real click did the same.

**What Windows 11 showed before any model** (the desktop checks of sections 67 and 68, now 25 on
each system):

- The new Notepad reads characters sent without a key late and repeats the last one: "not saved"
  came out "not ddddd". A text of 107 characters:

  | How it is typed | Wrong on Windows 11 | On Windows Server |
  |---|---|---|
  | Characters without a key, 5 ms (before) | every time | 0 |
  | The same, 15 or 30 ms | 1 of 4 each | |
  | The characters' own keys, 5 ms | 4 of 4 (Shift lost) | |
  | Own keys, 10 ms | 2 of about 70 | 0 |
  | **Own keys, 15 ms, Shift held as long (now)** | 0 of 74 (2 of 24 while a terminal window was stealing the keys) | 0 |

  It costs 1.8 s for 107 characters instead of 0.6. One "@" was still lost in about 8,000
  characters. A second loss, on the ARM runner: "a ote from the orb" (2026-12-29, the app's test).
- An app opened with the Start menu open stayed behind it, on Windows Server too.
- In the new Notepad the items of an open menu were not listed, and alt+n chose "Don't save"
  without a question. Both fixed: 7 ways of choosing it, 7 questions.
- The machine starts behind a first-run page, and something opens a terminal window every 30 s that
  takes the keys. A script clears both before the checks (`.github/scripts/windows-desktop.ps1`):
  that is the runner's, not Windows'.

**On the Mac** no text the model reads changed, so the suites were not run again.

**Known gaps:** a scaled display, several displays, Windows in Italian, a real user's machine with
its own apps and notifications; a confirmation answered yes by a person; the lost character above.

## 70. The app opens on Windows (2026-12-25)

The first of four steps for the app on Windows: the orb, the settings, the tray icon and the kill
switch. Tasks, Claude's connection, an installer and the voice come after. What the two systems do
each in its way is now in two files of the app (`system.rs`, `wire.rs`); the rest does not ask
where it runs.

**One check, on GitHub's Windows Server 2025 (x64) and Windows 11 (ARM)**, with real mouse and key
events: the settings open the first time, closing them leaves the orb, clicks go through the empty
part of the orb's window and land on the orb, a task can be typed in it ("@" and "%" included),
Ctrl+Alt+Esc is taken, the orb is dragged, a second start shows the first one's settings and ends,
three restarts find the orb where it was left. It passes on both, in 30 and 33 s.

**What it found that compiling for Windows from the Mac did not:**

- On one of the two machines the app ended before showing anything. On Windows a page already asks
  for the settings while the next window is being made, before the app's setup has run. The state
  is now ready before any window.
- After a restart the orb was drawn at the wrong end of its window, 390 points from where it had
  been left. The check passed all the same: it compared the window's place, which was right. The
  picture showed it. Two fixes made by reasoning (listen before asking; tell no default before the
  orb is placed) left it wrong, and the check, which now clicked on the orb, passed again after
  the first: the app knows where the orb should be even when the page draws it elsewhere. So the
  check now looks at the pixels, and a version that logged both sides gave the cause in one run:
  the page was listening, the app sent the side with no error, and an event sent while the app
  starts never arrives (6 starts of 6; later ones do). The page now asks until it is answered.

**The Mac stays as it was**, checked in a disposable VM with the built app: settings, typing in the
orb, dragging it to the exact point, a restart, and a program connecting through the app (the
question, the yes, 15 tools). No text the model reads changed, so the suites were not run again.

## 71. The controls list against pixels alone (2026-12-25)

**Why.** Section 53 added the controls list, `press`, `set_value` and `menu`, and left the comparison
on the suites for later. It also had no real baseline: `--no-controls` hid the list, but the prompt
and the schema still offered the three actions, and those runs used `menu`.

**What changed.** `--no-controls` now leaves the three actions out of the prompt and the schema, and
a reply that uses one anyway gets `unknown action`. With the list on, the prompt template is the same
to the byte. The eval harness takes `--no-controls` too.

**Setup.** Main at 69b9d99 plus that change, glm-5.4 through Ollama cloud, `--verify 2`, 3 passes, 30
steps at most. The two arms ran at the same time in two disposable clones of `mydive-golden`.
`maps-search` has no check and is left out, so 32 tasks and 96 runs an arm.

| Suite | Arm | Succeeded | Median s/task | Median steps | Steps, all runs | Input tokens | False "done" |
|---|---|---|---|---|---|---|---|
| `tasks.toml` | list | 27/27 | 16.0 | 5 | 172 | 554k | 0 |
| | pixels | 26/27 | 15.1 | 5 | 154 | 412k | 1 |
| Held-out | list | 44/45 | 17.4 | 5 | 294 | 949k | 1 |
| | pixels | 45/45 | 18.8 | 6 | 349 | 1014k | 0 |
| Hard | list | 24/24 | 24.1 | 7 | 195 | 670k | 0 |
| | pixels | 24/24 | 32.6 | 10.5 | 264 | 844k | 0 |
| **All** | **list** | **95/96** | | | 661 | 2173k | 1 |
| | **pixels** | **95/96** | | | 767 | 2270k | 1 |

| Actions, all runs | list | pixels |
|---|---|---|
| Aimed at a point (clicks, drags) | 118 | 534 |
| By name (`press`, `set_value`, `menu`) | 297 | 0 |

- **No difference in success.** Both arms are at the ceiling, so these suites cannot show one. The
  two failures are keyboard slips, in runs where nothing had been pressed by name:
  `finder-duplicate` (the original was renamed instead of the copy) and `textedit-new` (text retyped
  after autocorrect; why the check refused the file was not looked into).
- **The model does move off pixels:** 118 aimed actions instead of 534.
- **Fewer steps where the interface is dense, more where it is easy.** 14% fewer steps overall, 26%
  on the hard suite, 12% more on `tasks.toml`. By task the list took fewer steps in 15, more in 11,
  the same in 6. A sign-flip test on the tasks gives p = 0.05 for all of them and 0.08 to 0.12 for
  each suite: a direction, not proof.
- **A step costs 8 to 20% more tokens** with the list. Fewer steps pay it back on the held-out and
  hard suites (6% and 21% fewer tokens) and not on `tasks.toml` (34% more).
- **Four pixels runs count as successes but did not end in "done"**: two hit the step limit, one
  gave broken JSON, one lost the connection to Ollama (348 s, not the arm's fault). The work was
  right when the check ran. With the list, all 96 ended in "done".
- **Where it helped most:** `calculator-scientific`, 7 to 9 steps instead of 12 to 30, and
  `textedit-plain-text`, 8 to 9 instead of 11 to 16.
- **Where it cost:** `calculator`, 5 to 9 steps instead of 3 to 4. The prompt prefers `press` to
  typing, so a sum is ten presses at five a step, where the pixels arm typed it in one action.
- **15 of 52 `menu` actions failed,** nearly all on a title the model had not seen and guessed:
  "Compress photos", "To Upper Case", File > Tags. The answer lists the titles at that level, at
  most 30, which may cut off the one it needs.

**What it does not say.** Nothing about Logic Pro, Blender or a second display, where the real
desktop failed (section 47). Those are not in the VM, and these suites are Apple's own apps on a
clean system.

**Decision.** The list stays on by default: no success lost, and it saves steps where they are many.

**Next.** In the prompt, typing before `press` for digits and text; in `menu`, straight and curly
quotes taken as the same and the closest titles first in a miss. Then runs on a professional app.

## 72. Tasks and Claude's connection in the Windows app (2026-12-25)

The second of four steps: tasks typed in the orb, the questions before a risky action, guide mode,
the history, the emergency stop on a running task, and Claude driving the desktop through the app.
Section 71 is the comparison of controls and pixels (PR #54).

**The model is the test.** It answers Ollama's calls on the address the app has when nobody has
changed its settings, with the actions the test tells it, and keeps the pictures it is sent. No
cost, the same steps each time, and what the model sees can be compared with what the user sees at
that moment. The real model did its tasks on Windows through the command line (section 69); a real
model in the app has not been tried there.

**On GitHub's Windows Server 2025 (x64) and Windows 11 (ARM)**, with real mouse and key events:

| | Server 2025 | Windows 11 |
|---|---|---|
| Ctrl+Alt+Esc to the task stopped, 3 rounds | 0.3, 0.4, 2.1 s | 0.4, 0.4, 2.6 s |
| A note written from the orb, with the check at its end | 7 to 8 s | 14 to 15 s |
| The orb in the model's pictures | no | no |
| All seven checks | 139 s | 145 s |

The stop lets the action that is going on end, as on the Mac; the task it was tried on waits a
second at each step.

- A no to alt+f4 leaves Notepad open and ends the task; a yes closes it, and the keys go to
  Notepad although the click on Allow was in the orb.
- Guide mode's ring is on the place, lets clicks through and is not in the model's pictures.
- A program that starts the relay (`mydive-app mcp`) is asked about; after a no it is not asked
  again; the relay opens the app when it is closed; after the emergency stop a new connection
  waits for the user.

**The orb is left out of the model's pictures by Windows** (`WDA_EXCLUDEFROMCAPTURE`), only while a
picture is taken. In section 70 its window was painted grey: 480 x 520 points that hid what was
behind. What is there now is what is behind it, and the user's own screenshots still show the orb.

**What the machines found that reasoning did not:**

- Windows 11 has Windows Terminal 1.25, where the hidden window of a console belongs to
  `OpenConsole.exe`; with 1.23, on the server, to the shell. The rule written from the older one
  looked past the shell and named the program that had started it. The app now asks the shell's own
  console for its window.
- Guide mode's ring took the click it asks the user for. Showing a window writes its styles anew
  there, and "lets clicks through" was gone. The ring looked right in the picture.
- After the emergency stop Claude was told of ⌘⇧⎋, the Mac's keys.
- A long path in the question ran out of the bubble, with a scroll bar. It wraps now.
- Most of the five rounds went to mistakes of the tests themselves. In one a click on Allow had no
  effect: the test had read the button's place while the bubble was still growing, the likely
  cause but not a proven one. It now reads it when the bubble is still, and reports a lost click;
  there was none in the last round.

**What a red team pass found in Claude's connection** (a named pipe, read as code and not
attacked live). No way in for another user, the network, or a normal program when myDive runs as
administrator. The weak side was the relay, which trusted the process number of whoever served the
pipe: a pipe can outlive the process that made it, and Windows gives the number to another. The
relay now asks the pipe itself who owns it and how trusted its maker is. Three more: a yes could
have gone to Explorer, and so to everything it starts (now nobody, refused); a pipe name taken by
somebody else cut the connection until a restart (now tried again every 5 s); and the list of
allowed programs is no wall on Windows, where any program of the user can write the Credential
Manager. That last one stays, and is written down.

**Not measured:** Claude Code and the Claude app themselves on Windows (the test stands in for
them, and where the Claude app keeps its settings comes from reports), an app run as
administrator, two users on one computer.

**The Mac stays as it was**, checked in two disposable VMs with the built app: typing in the orb,
dragging it, a restart; a program connecting through the app (the question, the yes, 15 tools), and
the relay on its own with the app closed. No text the model reads changed, so the suites were not
run again.

**Windows stops here for now** (2026-12-26). Nobody on the project has a Windows PC or a licence for
one, so the app cannot be used by hand. The last two steps, an installer and the voice, wait until
somebody can. The automated tests stay.

## 73. Working alone on long tasks (2026-12-27)

**Question.** "Draw a cat in Blender" takes more steps than the limit, so the user cannot leave: at
step 30 myDive asks, and nobody answers. Can it go on by itself, and stop by itself when it is not
getting anywhere?

**What was built.** At every step limit the model takes stock: done, advancing or stuck, one
summary for the user and notes for itself. Then the conversation starts over from the task, the
notes and the screen, so its size does not grow with the hours. It stops and waits for the user when
the time they gave is over, when it is stuck twice in a row, and for the actions that always need a
yes. Off by default.

**Three long tasks**, written before the first run (`spike/tasks-long.toml`): eight web pages, two
facts each, into a table; ten invoices to open and rename by what they say; a page that promises a
number and never gives it. One run each, glm-5.4:cloud, two disposable VMs at the same time.

| Task | Alone, stock every 15 steps | Fixed limit of 100 steps |
|---|---|---|
| Table from 8 pages | 8 of 8, 38 steps, 246 s | 8 of 8, 36 steps, 169 s |
| 10 invoices | 10 of 10, 23 steps, 81 s | 10 of 10, 25 steps, 92 s |
| The number that never comes | stopped by itself: 30 steps, 274 s | still pressing at step 51, 299 s |

- **The facts crossed the restart.** At the first stock of the table three agencies had been read,
  and the notes carried their six numbers; the row of each is right in the document.
- **It knew it was stuck.** After about 50 presses it wrote "stuck", was told to try another way,
  reloaded the page and waited longer, then wrote "stuck" again and stopped. It made no number up.
- The fixed limit does the first two tasks as well. What it did not do is stop: past 100 presses it
  still wrote "I go on pressing". That run ended on a lost connection, not on its own,
  so how long it would have gone on is not known.
- One run per cell, so the times say little: alone, the table took 86 actions against 62, and most
  of the 77 s between them is actions, not the model. The model read fewer tokens alone, since the
  conversation starts over: 193k against 292k for the table, 91k against 110k for the invoices.

**The lost connection was the test's fault, and useful.** The two VMs reached the model through one
proxy, and the first run to end took it away from the other. In the app the same thing is a Wi-Fi
that drops for ten seconds in the second hour. A connection that fails after the model has answered
once is now tried again for a minute; the first call still fails at once.

**The app itself**, in a disposable VM with 5 steps per stretch and one minute alone:

- Asked to quit Calculator with cmd+q, it asked and waited. The answer came after 105 s, when the
  question used to end the task at 60 s. The screen was the same, so the yes was acted on at once.
- The display was kept on while it worked and let go while it waited.
- On the page that never gives its number the minute ended with a question that says where it got
  to; Stop ended the run with the same words in the history.
- With the screen locked, `mydive run` says it is waiting for the unlock and does nothing. What
  happens after an unlock is only in the tests with a fake screen: a password is never typed.
- The question said "key cmd+q" and not of which app, which means little hours later. It now says
  so; that came after this run and is not in the pictures.

**The cat in Blender.** Blender 5.3.0 in a disposable VM (it has Metal there: 51 fps solid, 39 in
Material Preview), glm-5.4:cloud, 25 steps per stretch, 60 minutes alone. "Draw a cat" was never
tried as such: every text gives the shapes and where to put them.

| Take | Text | Result |
|---|---|---|
| 1 | shapes in words | one sphere; "stuck" at steps 25 and 50, stopped by itself after 362 s |
| 2 | plus rules about Blender | body, head, one ear at the first stock; ended by us at step 26 |
| 3 | short steps, every measure given | the whole cat, body still a cube, saved in the wrong folder by step 34; then lost in the outliner; ended by us at step 50 |
| 4 | as 3, reordered | ended by us at step 11: the host had run out of memory |
| 5 | same text as 4 | head left at Z 0, first ear begun at step 11; ended by us to fix what follows |
| 6 | same text as 4, with the fix | the whole cat in 23 steps, 86 s from the first screen to the save dialog; saved as asked by step 29 |

- **The defect.** A step runs at most 5 actions. The rest were dropped and nobody told the model,
  which took them for done: in take 5 it wrote "a move along Z is in progress" about a head that was
  still at Z 0. The next results now say how many actions were not run.
- **How sure that is.** One take each. The log keeps the actions that ran, not the ones dropped, so
  that the drops caused the failures is read from the model's words, not counted. The held-out suite
  was not run again; the results text changes only after a reply of more than 5 actions.
- **The file of take 6**, opened without the app: nine meshes, every place and size as asked.
- **The colour never came.** The model spent steps 30 to 61 mostly clicking beside the New button,
  said "stuck" at 50, tried another way and got through, said "stuck" again at 75 and asked after
  about 6 minutes. We answered Continue once; it went on to about step 100 and was ended by us with one
  eye black in its words only.
- **It said orange and the cat was white**, in the notes and in the question to the user. Its stock is
  what the model believes, not a check of the screen.

**Also seen.** A minus typed as text did not reach Blender, and the keys of the numeric keypad had no
names: both fixed in section 74. Text typed right after Shift+A was sometimes lost: not looked into.

**Not measured:** a run of an hour or more, other models, a real Wi-Fi drop.

**What a red team pass found** (read as code, fixed before the commit). A stop pressed while the
model took stock was followed by a question that waited for ever. A yes given hours later could be
spent on another message's Send: it now holds only if the screen is still the one the question was
about. Saying done now and then stretched the time without end. Claude's calls did not look at the
lock screen. Words on a page could close the quotes around the notes. A call from Claude waited for
hours behind a question, then ran.

## 74. The minus and the numeric keypad (2026-12-27)

**Question.** In Blender "-0.3" typed as text moved an object by 0.3, and numpad_1 was an unknown key
(section 73). Can both work without changing how text is typed elsewhere?

**What was changed.** Typed characters travel as text on key code 0. Blender takes digits from the text
but the sign from the key, so the minus now goes on the keypad's minus key, the same on every layout.
The keypad's keys have names (numpad_1, numpad1, KP_1 and num1 are one key); its Enter is Return, so
the guards that look out for Return see it. The prompts are unchanged.

**Blender 5.3.0 in a disposable VM**, typed after g and y, the cube's place read from Blender itself:

| Text | Before | Now |
|---|---|---|
| -0.3 | 0.3 | -0.3 |
| 0.3 | 0.3 | 0.3 |
| -1.25 | 1.25 | -1.25 |

- numpad_1, 3 and 7 gave the front, right and top views, 5 switched the perspective, 0 the camera.
- **Elsewhere**, with the US and the Italian layout: a line with minus, slash, accents and symbols came
  out right in TextEdit (which made its first letter a capital) and in a Safari text field; a negative
  number went into a Safari number field; Blender moved by -0.3 on both.
- One try each. On Windows text is typed with the characters' own keys already, so only the names of
  the keypad are new there; CI compiles them, nobody pressed them.

## 75. The command line on a Linux desktop, X11 (2026-12-28)

**Question.** Can an agent on a Linux machine we control use what has no API, web pages above all, with
the same rules as on the Mac?

**What was built.** `crates/linux`, about 7,600 lines with its tests: the screen, the mouse, the
keyboard, windows and apps through X11; controls and menus through AT-SPI, the accessibility bus.
`mydive mcp`, `run` and `doctor` work with it. X11 alone, on purpose: on Wayland no program may see the
whole screen or press keys in another one, and on a virtual machine the session is ours to choose. A
Wayland session is refused with a message.

**Where.** A container (`spike/linux`): Debian 13, a virtual X display of 1280x800, Openbox, Mousepad,
Thunar, Chromium 156, Firefox ESR 153, GNOME Text Editor (GTK 4) and FeatherPad (Qt 6), on an Apple
silicon Mac under OrbStack. No real screen, no graphics card, no desktop such as GNOME or KDE.

**The hands and the eyes:**

| Check | Result |
|---|---|
| Accents, €, ＠ # { }, Cyrillic, Japanese, an emoji, typed in an editor and copied back | identical with the us, it, us+it and de layouts, and with caps lock on |
| The fifteen keys of the numeric keypad by name (section 74), and its Enter | each types its sign, with Num Lock on and off |
| A long text (3,648 characters, 4 times 912) | no character wrong, 6.7 ms each; 8.3 to 9.1 ms with many signs |
| Stop pressed after 1.0 s of a long text | stopped at 1.16 to 1.30 s |
| App in front after `open_app` | Mousepad 0.9 to 1.0 s, Chromium 1.1 to 2.3 s, Firefox 1.5 to 3.1 s |
| Capture, resize and PNG or JPEG (`mydive doctor`, release build) | median 7 to 8 ms, 12 to 15 ms |

**Controls**, median of 9 `controls` calls over MCP from the Mac, release build:

| App | Controls | Time |
|---|---|---|
| Mousepad (GTK 3) | 1 | 7 ms |
| FeatherPad (Qt 6) | 19 | 17 ms |
| Firefox | 19 | 22 ms |
| GNOME Text Editor (GTK 4) | 8 | 22 ms |
| Thunar (GTK 3) | 10 | 28 ms |
| Chromium | 21 | 35 ms |

**What each browser needs to show its pages:**

| | What makes the page readable |
|---|---|
| Firefox | `org.a11y.Status.IsEnabled` on the session bus, also with Firefox already open, or `GNOME_ACCESSIBILITY=1` when it starts |
| Chromium | the same **and** `--force-renderer-accessibility` when it starts. With one of the two alone it shows its own buttons: 4 elements, against 240 with both |

myDive turns the first on by itself and `open_app` adds the switch.

**A form over MCP, from the Mac** (`linux-desktop.sh mcp`): open the browser, read the controls, fill a
name, an email, a list, a radio button, a number, a checkbox and a text area by number, press the
button. The server received every value: 11.0, 11.6 and 12.0 s in Chromium, 12.3 s in Firefox.

**Tasks with a model.** glm-5.4 through Ollama cloud, `mydive run`, a new container for each, the result
checked in the files and in what the server received, not on the screen:

| Task | Succeeded | Steps | Seconds |
|---|---|---|---|
| Two lines in Mousepad, saved with a name | 3/3 | 5 to 7 | 9, 11, 13 |
| Sign-up form in Chromium: 7 values, sent | 3/3 | 7 to 10 | 15, 18, 20 |
| The same in Firefox | 3/3 | 6 to 11 | 16, 22, 25 |
| A new folder and a file moved into it, Thunar with its icons | 3/3 | 13 to 14 | 30, 31, 35 |
| The same, Thunar set to its list | 3/3 | 9 to 10 | 18, 18, 24 |

The icons cost four steps and 12 seconds: Thunar does not say which file is under a click there, the
click is refused, and the model has to find the list view first. The list as the default is one setting
(README).

Easy tasks, chosen by us and never compared with other systems: they say that it works, not how often.
The held-out suite has not been run on Linux.

**What only a real desktop showed:**

- **A field can show a value that its page never heard.** A number set through the bus in Chromium, a
  choice in Firefox: the field changed, no event was sent, and a page that computes a total kept the old
  one. Numbers are now typed and choices pressed in the open list, and the test reads what the page's
  events said.
- **A GTK 3 app goes deaf** when a button that opens a dialog is pressed through the bus: until the
  dialog closes nothing in it can be read, so the question before Delete could not be asked. Those
  buttons are clicked instead.
- **A Qt 6 editor crashed**, with the text in it, when asked for all the properties of its window in one
  call. They are asked one by one.
- **GTK 4 puts everything at 0, 0.** Its places are now asked inside the window. A button's text there is
  seven levels inside the button, and our limit of five meant that Discard was pressed without asking.
- **Firefox says for a moment that a radio button cannot be pressed**, after a list above it closes.

The last run: 24 of 24 desktop tests in the container on the Mac; GitHub's x86 machine passed the 23
before the one on Blender.

**What a red team pass found** (an agent that read the code and tried it in the container; all fixed
and tested unless it says otherwise). Three were critical, all ways to start a program:

- A `.desktop` file written with a text editor in the user's own folder could give the file manager's
  windows another name, and the rules for a file manager no longer applied to them.
- The address bar of the file manager refused the path of a program and not its name alone.
- A file manager that did not say which file was selected was taken to have none. It is now taken to
  have a program selected.

Then: a program without an ending, or a launcher named after its app, was not told from a document (the
list says its kind, now read); a value with a line break pressed Return; a tab and a space in a typed
text pressed the button after the field, on every system; a page could turn Continue into Place order
after the list was read; shift+space and alt+letter pressed buttons that space alone asked about; the
desktops' run dialogs took commands.

One more came from checking the rules of the Mac one by one: the question to the user could not be
clicked or typed into, but a second client on the same desktop saw it in the picture and its OK in the
list of controls. It is now kept out of both. The prompts and the reply schema of the Mac and of Windows
are the same byte for byte as before this work (16,658 and 16,755 bytes).

**Scripts in Blender** (section 77) ask on Linux as well, tried with an editor under Blender's name, not
with Blender. One way in exists only on X11: a click with the middle button pastes the text selected
last, in any window, without a copy. With code selected that click asks too. There is no paste in one go
yet, so a script of several lines would not run.

**What Linux cannot tell** (not refused, written in the README too): which app a panel's button starts;
a terminal drawn by an app itself; the buttons of an app without accessibility or that has stopped
answering; files that something else runs later (autostart, the shell's profile, Thunar's custom
actions); the terminal's window when myDive starts inside tmux or from a service; lock screens with
names we do not know.

**Not measured:** a full desktop (GNOME, KDE, Xfce), a real virtual machine, other file
managers, pages made mostly of a canvas, real company portals, hours of work.

## 76. Thirty files to rename: the wrong name, the long wait, the late Stop (2026-12-28)

**Question.** On the user's Mac myDive was asked to tidy up the names of 85 songs. Six ended with
the title of another song, one answer took 150 seconds with nothing on screen, and Stop waited for
it. What went wrong, and does it stop happening?

**Test.** `long-tidy` in `spike/tasks-long.toml`: thirty made-up songs under untidy names. Each file
holds its own title, so a name given to the wrong one shows. glm-5.4:cloud, 50 steps (60 in the last
run), disposable VMs. The list in Finder sorts itself anew after every rename.

| Version | Runs that passed | Files with a wrong title at the end | Steps |
|---|---|---|---|
| before | 0 of 2, both out of steps | 1 (Ombrello became Nocchiola) and 1 (Falena lost its title for the artist) | 50, 50 |
| with the check, first limit on answers | 0 of 2, ended by the limit | none was renamed | 16, 17 |
| with the check, final limit | 3 of 3, all 30 renamed | 0 | 36, 45, 47 |

- **The wrong name comes from the wrong row.** The model selects a row by its number and types the
  name in the same step, so it sees which file it took only afterwards: it meant Iride, took
  Ghiaccio, and wrote Iride's name on it. It often noticed and repaired it, which costs steps, and
  sometimes did not.
- **The check.** While a file's name is being changed, the new name is compared with the other files
  of the folder. When it describes one of them better than the file being renamed it is not typed,
  and the model is told which file it has. Typed again, it goes through. It fired 3 times in the 3
  runs, each time on a real mistake, and never on the ten invoices, whose new names have nothing of
  the old ones (10 of 10).
- **The long wait is a thought.** glm-5.4 thinks even with thinking off, and with all the files in
  sight it plans every name before the first action. Ollama had no limit on an answer.
- **The first limit made it worse.** 4096 tokens and one more try the same way ended both runs with
  an empty reply. Now the model is told to decide only the next few actions, and the last try has
  room for 16384 tokens. In the 3 runs one answer was cut: 31 s in all with the second try, and the
  run went on. The last try was never needed, so it is only in the unit tests.
- **Stop**, with a server that answers after 25 s: 19.5 s before, 0.2 s now. The request is left to
  end by itself.
- The thought cloud counts the seconds of waiting from the fifth.
- **Not shown.** Three runs with one model. The names are as good as the model's reading: some
  versions say (Dario R), who made the cover, where others say the band. The Windows side of the
  check is compiled by CI, not tried. The table of 8 pages still passes (8 of 8).

## 77. One sentence, one script, one yes: drawing in Blender (2026-12-29)

**Question.** Asked for "a nice orange cat in Blender" myDive built a cube. Can one sentence be enough
for any drawing, without letting a model run code behind the user's back?

**Before.** By hand, with the mouse: a cube after 30 steps, 183 s. With a rule in the user's profile
(design it yourself, write one Python script, look, improve) and the script pasted instead of typed:
a good cat 4 times of 4, in 79 to 135 s. A script typed key by key does not run: Blender's editor
adds its own indents to each line.

**What was changed.**

- The rule comes with myDive: the model reads it with the first result in Blender, not in the system
  prompt, so every other task keeps its measured prompt.
- Before the first code goes into Blender the user is asked, once per task.
- A script goes in through the clipboard, which gets back what it held, pictures and files too.
- An answer has room for 8192 tokens while Blender is in front, 4096 elsewhere.

**Test.** One sentence, no profile, glm-5.4:cloud, disposable VMs (4 cores, 4 GB, 1920x1080), risky
actions confirmed by a small script that clicks Allow. The question came once in every drawing.

| Sentence | Build | Steps | Time | Result |
|---|---|---|---|---|
| a nice orange cat | first | 11 | 111 s | a cat; the feet stick out of the camera's frame |
| a coffee mug with its handle | first | 16 | 142 s | mug, saucer, spoon |
| a friendly little robot | first | 28 | 179 s | a robot; the feet stick out of the frame |
| a rocket | first | 22 | 136 s | a rocket; its tip and flame stick out of the frame |
| raise the cube by 2 metres | first | 6 | 18 s | done by hand, nothing asked |
| a nice orange cat, Deny clicked | first | 7 | 62 s | the run ends, nothing goes in |
| a nice orange cat | after the red team | 40 and more | stopped | a cat, then 20 steps spent on checking settings in the panels |
| a nice orange cat | corrected note | 17 | 187 s | a cat, whole in the frame (two VMs running, the Mac overloaded) |
| a nice orange cat | corrected note | 10 | 99 s | a cat, whole in the frame |
| a little house with a garden | corrected note | 34 and more | stopped | a good house, then 15 steps lost clicking the wrong tab |
| a little house with a garden | camera by Blender's own method | 8 and more | stopped | three scripts, the camera wrong each time |
| a little house with a garden | simple camera rule | 22 and more | stopped | no script: a new, empty text looks as if nothing had happened |
| a little house with a garden | script in one go | 13 | 172 s | a house with mistakes: windows and fence posts float |
| a nice orange cat | script in one go | 9 | 101 s | a cat, whole in the frame |
| a friendly little robot | script in one go | 9 | 127 s | a robot, whole in the frame |
| a little house with a garden | floating parts named | 10 | 123 s | a good house; the path sticks out of the frame |
| a little house with a garden | floating parts named | 8 | 128 s | windows float again |
| a little house with a garden | final: box sizes too | 6 | 72 s | parts in place, a hole in the roof, small in the frame |
| a little house with a garden | final: box sizes too | 16 | 212 s | a good house, small in the frame |

- **The note was rewritten six times, each time for one failure seen.** It listed the scene's settings,
  and the check at the end went looking for them in Blender's panels: now it says to judge the picture
  only. Blender's `camera_fit_coords` led the model to wrong cameras: now a plain distance. The model
  stopped after every small step to look, and an empty text looks like no text: now the click, the new
  text, the script and its run go in one answer, and the script itself opens the workspace that shows
  the result. A house came out with floating windows and was called done: now floating parts are named
  as mistakes to correct. That alone did not help: both houses that floated had a box function that made
  every box half its size, so the note now says how a cube's scale works, and the next two came out
  attached.
- **The held-out tasks** still pass, 15 of 15 (median 14.4 s a task).
- **The red team** went round the first version of the question in seven ways. Among them: code written
  in TextEdit, saved and opened in Blender; Paste found by name with F3; code in bits ("imp", "ort
  os"); a line of Python that calls a function with no bracket or quote; typing begun just before
  Blender comes to the front; a yes that outlived its task over MCP; and the user's own clipboard
  pasted when Blender was busy for more than a second. All are closed and in the tests, except that
  recognising code can never be complete.
- **A slip of the test bench.** Tart shares the clipboard between a VM and the Mac by default: the runs
  replaced the developer's clipboard, and two VMs pasted each other's. The scripts now start VMs with
  `--no-clipboard`. The first rows' "clipboard given back" does not count; the last ones' does.
- **Not shown.** One model, one to three tries per subject, and the note tuned on these same subjects.
  The held-out run was made before the last changes to the note, which only appears in Blender. Still
  possible without a question: running with a click a script that was already in the file opened. Local
  models have a smaller context (16384 tokens), which a few scripts fill. Not tried: Windows (no note
  and no paste there). The app itself came later (section 78).

## 78. 0.3.0 in the real app: the question, and the update from 0.2.4 (2026-12-29)

**Question.** Scripts in Blender had only been tried from the command line (section 77). Does the
question work in the app, and does 0.3.0 take the place of 0.2.4 as the notes tell users to do?

**Test.** The app built for the release, in a disposable VM with Blender 5.3.0, app in Italian,
glm-5.4:cloud, "Go on alone" for up to 20 minutes. The "user" was a script that clicks the orb,
types and clicks the bubble's buttons. One try each.

| What | Result |
|---|---|
| "Disegna un bel gatto arancione in Blender", Allow clicked | a cat, whole in the frame: 10 steps, 136 s with the wait for the answer |
| Questions in that task | 1, in Italian, readable whole in the bubble |
| A second drawing, same app still open | asked again; Deny ended the task and nothing went in |
| The clipboard after both | what it held before |
| 0.2.4 from its disk image, then 0.3.0 from its own in the same place | the settings unchanged, "calcola 12 per 12" ended with 144 in 5 steps, 14 s |

- **One defect found.** After Deny the bubble said "non hai consentito: scripts in Blender", half in
  English. The refusal of scripts now has its own message, in the app and for Claude's connection; the
  final build, installed over the first, says "non hai consentito gli script in Blender".
- **Not shown.** The update ran on a VM where permissions are given to whatever starts the app, so
  what macOS asks after an update was not seen. Local models and the app's voice were not tried.

### 79. Names typed as commands in Logic Pro

**Question.** On the developer's own Mac glm-5.4:cloud renamed the tracks and regions of a Logic Pro
project (11 and 10 steps). Asked the same in another project, it opened windows at random and
started a recording, until it was stopped. Why, and can the executor prevent it?

**Cause.** Run logs were off, so the run itself cannot be replayed. But in Logic Pro a letter outside
a text field is a command (R records, P opens the Piano Roll), a double click on a region opens its
editor and not its name, and myDive typed wherever the keys were. The model sends a double click,
cmd+A, the name and Return in one batch, so it does not see that no field opened.

**What macOS says has the keys** (VM, macOS 26.6, eleven app states): a text field or area when one
is open; a group, a button or a scroll area in Finder, Calculator, Reminders, Calendar and Freeform; only
the window or nothing in Photos, Chess and one web page. Finder's list has a text selection even
with no field open, so the role decides, not the selection.

**The rule.** Text needs a field, checked before the first letter and after each Return. In Logic
Pro, MainStage and GarageBand nothing is typed unless a field is confirmed. Elsewhere text with
letters is held back once, only where the app names something that is not a field.

**Test.** Logic Pro cannot be installed in the VM (it needs an Apple account), so a small stand-in
app has its name, tracks, regions whose double click opens an editor, an Edit menu with Rename
Regions, and 21 letters as commands. With no field open the name "Percussion" ran ten commands
there, the recording included; with the rule, none. Then the model, 25 steps at most, 0.3.0 and the
rule in turn:

| Task | Version | All names right | Commands run by typed names |
|---|---|---|---|
| 4 tracks | 0.3.0 | 4 of 4 | 0 |
| 4 tracks | rule | 4 of 4 | 0 |
| 4 tracks and 4 regions, first round | 0.3.0 | 2 of 4 | 0, 54, 16, 24 |
| same | rule, first message | 1 of 4 | 0, 0, 0, 0 |
| 4 tracks and 4 regions, clean desktop | 0.3.0 | 0 of 4 | 34, 38, 18, 24 |
| same | rule, message that points to the menus | 4 of 4 | 0, 0, 0, 0 |

- The first round is not a fair count of the names: windows left open by an earlier check covered the
  app, and each run was cut at 150 s.
- The message matters as much as the rule: told only that no field was open, the model went on
  double clicking; told to look in the menus, it found Rename Regions.
- Two of the last four runs had every name right but reached the step limit before saying so.
- **Held-out suite** (15 other tasks, once): 14 of 15. The rule acted twice, in the same Finder task,
  both times rightly: the model had clicked beside the file, no name was open, and once every file
  was selected. The task went on to succeed, and 4 of 4 times when repeated.
- **The one that failed**, making the first line bold in TextEdit, was repeated: 3 of 4 with the rule, 5
  of 5 without. The rule never acted in it. In both failures the model pressed shift+End, which on a
  Mac selects to the end of the document; in the other runs it chose other keys.
- **Not shown.** Logic Pro itself: whether it tells macOS that its name field is open was not
  checked. If it does not, myDive will refuse to type there instead of running commands. A letter
  the model presses on purpose as a shortcut still goes through (once in these runs).

## 81. A question answered by a space, on Linux (2026-12-31)

**Question.** After a crash the editor Mousepad asks whether to restore the last text, with the keys on
Yes. A script that typed without looking said yes with the first space of its line. The rule of section 79
would hold that text, but on Linux nothing told it what has the keys. Can AT-SPI say it, without holding
back text that has a place to go?

**What Linux says has the keys** (Debian 13 in the container: 25 elements of a page in each of two
browsers, and 53 states of the apps):

| Where the keys are | What the app says | Answer |
|---|---|---|
| a field, a document: GTK 3, GTK 4, both browsers | editable | text |
| the document of a Qt 6 editor | a part of the window | not known |
| a button of a question or of a page, a link, a checkbox, a choice | its role | something else |
| an open menu, GTK 3 and Qt | the item lit | something else |
| the files of Thunar, as a list and as icons | a cell; a panel in the folder's pane | something else |
| an address bar or a field of a page, with a suggestion lit | the suggestion, not the field | not known |
| the files in GTK 3's panel to open one | a table | not known: it opens a field for what is typed |
| a page, a drawing, a grid, an app inside a page | that | not known |
| Chromium's panels to open and save | nothing: they are not on the bus | not known |
| an app without accessibility (as Blender) | nothing | not known |

Text is held only for "something else", once: sent again, it goes through, since a list finds what is typed.

**Two traps, both met.** A lit suggestion has the focus for the app while the keys go on into the field.
And with Chromium's Save panel in front, the page under it was taken for the panel: with the page's
button in focus the name of the file was held back. The same mistake put the page's buttons in the list of
controls while the panel covered them. A window no longer gets the element of another one.

**Test.** Six new tests on the desktop, 30 in all, each pass.
- The question stays and nothing is chosen; after No the same text is typed. Same for the question before
  closing.
- Typed as before: Mousepad, GNOME Text Editor and FeatherPad with their find bars and Save panels; in
  Chromium and Firefox eight kinds of field, a canvas, an app and a grid inside the page, the address over
  a suggestion, the find bar and the Save panel; in Thunar a new name, a new folder and the search.
- Held once: a file selected in Thunar with no name open, an open menu, a button of a page.
- A copy of an editor under Blender's name and without accessibility: typed.
- With the platform silent, the test of the question and the one of the desktop's apps fail; without the
  correction for Chromium's panel, the one of Chromium does.

It costs 3 ms before a text in GTK 3, 5 to 9 in the browsers with a page of 800 buttons and links, 14 in Qt,
30 to 57 in GTK 4 (medians of nine; the slowest single one 98).

**Where it cannot act.** Chromium's panels, apps that say nothing to accessibility, whatever a page or an app
draws by itself, and a list inside a page. Digits alone are never held, and a space among them presses a
button too: "12 50" on a question still answers it. No app known on Linux runs commands with letters alone,
so that list stays empty.

**Not measured.** A model at work with the rule, LibreOffice, a GTK 4 list of files, GNOME, KDE and Xfce.

## 82. The question goes to somebody who is not there (2026-12-31)

**Why.** An agent on a virtual machine works with nobody in front of its screen. A dialog there is answered by
nobody. `mydive mcp --ask-via client` sends the question to the MCP client, and a bridge in front of it can
take it to a phone.

**Two versions of MCP.** Up to 2025-11-25 the server sends a request, `elicitation/create`, while the call
waits. From 2026-07-28 it may not: the call is answered with `input_required`, and the client sends it again with
the answer and a state. Both work with rmcp 3.16. Claude Code 2.1.334 speaks the newer one and says it can ask.

**With `claude -p`.** Alone it answers `cancel` by itself, 0.1 s after the question: nothing is done, and the
model is told that the question was closed without an answer. Behind a bridge, which keeps the client on
2025-11-25, it waited 6 minutes for a yes: then the action was done, and the model got its normal result.

**A yes that comes late.** The first version took it on trust. On the container's desktop, with a file selected in
Thunar and shift+Delete asked about, somebody pressed Down before the yes: same app, same window, same
shortcut, another file. Names cannot tell the two apart; the picture does. Now the app, the window, the
target, what has the keys, the clipboard and the picture are compared, at full resolution, and nothing is done
when they differ. A blinking caret is let pass: `ctrl+q` in Mousepad allowed after 0.3, 0.9, 1.7 and 14 s worked each time.
A letter typed, the find bar, a second window or the end of the app stopped it.

**The password.** The question may say what is about to be typed, unless it goes into a password field. The test
for that failed at the first run: zenity 4 is made with GTK 4, which gives a password field the role of any
other, with nothing else that says so, also with dots on the screen. The text would have been sent to the
phone. Now it is shown only where the toolkit is known to name its password fields (GTK 3, Chromium and Firefox,
tried here; Qt, by its source), and in fields of many lines.

**The whole way.** A client, a bridge with a made-up Telegram, myDive in the container, a file to delete:

| What the person does | What happens |
|---|---|
| yes after 10 s, then yes to Thunar's own dialog | the file is gone, the other one stays |
| no | nothing; the next action asks whether to go on, and again no |
| yes, with another file selected meanwhile | nothing: "the keys go to something else" |
| nothing, 3 s limit in the bridge | nothing: "closed without an answer" |
| the bridge is killed | myDive ends with it, nothing is done |

No port was open in the container that was not before, and no program there had the token.

**Who else can say yes.** In the container a second program with myDive's own user wrote the answer into its pipe
(`/proc/<pid>/fd/0`), and the action was done. The same user can also use the desktop without myDive. So the bridge
stays outside, or has another user, whose files and environment that user could not read; and the model gets no shell
there.

**What a red team found.** Another agent read the code to break its promises. It found no way to act without a yes,
but thirteen ways in which the yes was for something else than the person had read, or in which their phone
would not stop. The worst, all fixed with a test each:

- With two windows of an app side by side, the question named the one in front and the button was in the other.
- A menu item was asked about in the model's words. The menu may call it "Delete all…".
- A script typed in two halves was allowed by its second, harmless one.
- One key more changes a shortcut: cmd+shift+backspace empties the Trash, and the question said "moves to the
  Trash".
- In the front window a difference of up to 24 of 255 in a colour was let pass: the grey of a selected line is less.
- An answer that was neither yes nor no did not count as unanswered, so the questions had no end.

It also found that a yes to a script stopped at its second line when the script was typed and not pasted.

A second red team read the fixes and found ten more, now fixed too but for one:

- With the keys on a "Delete" button, a text of 96 spaces was one question, and 96 presses.
- Code copied in an editor and pasted into Blender with the mouse was never in a question: "none in this action".
- The keys can be on the desktop's own icons while a window is in front, and the question named the window.
- 200 blanks between the two halves of a script pushed the first one out of the question.
- An app that finished opening between the decision to ask and the question was asked about as the one before.
- Edit > Delete did not say what was selected, while shift+Delete did.

What stays: Blender does not say what has the keys, so a password typed into one of its own fields can be in a
question. Hiding it would hide code.

**Do the tests notice?** 58 protections were taken away one at a time, and the tests noticed 57. The last one, a
cancelled call told apart from a no, has a second one behind it: with both taken away a test fails.

**On a real phone (2027-01-01).** The user tried it with Thunar and a file that did not matter. Deleting it with
shift+Delete was allowed after 32 s and done. "Delete" in the dialog was refused after 6 s, and stopped. Then
the script around it typed a path as if the location bar were open, while that dialog still was. The phone asked
about "a text that is not shown here (it may be a password) and Return, which presses the button “Delete”". The
user said yes after 19 s, and only then did myDive see that no field had the keys: nothing was typed. Nobody
could have judged that question, and it was for nothing. The questions also all began with "On the computer it
controls, myDive wants to:", which is what a locked phone shows.

What changed:

- What can refuse an action without the person does so before the question, and again after the yes. It was not
  only the missing field: also a text or a value that is too long, a name meant for another file, a control that
  is gone, disabled, covered or has another label, a disabled menu item, a Return that would run a command, a
  key or an app that does not exist. What is held back once and passes when it is sent again is asked about the
  second time.
- A text that would press a risky button, because no field has the keys, is refused and never asked about.
  Showing it was the other way: it may be a password for a field that the model believed open. Nothing is lost
  by it: on a button only the Return and the spaces of a text do something, and pressing the button alone is a
  question that can be judged.
- A risky shortcut goes once: with "3 times" the question named the first file and the other two went with it.
- The first line says what happens and to what, the app and the window take one line, the warning one.

| | Before | Now |
|---|---|---|
| shift+Delete | 10 lines, 482 characters | 4 lines, 247 |
| "Delete" in the dialog | 10 lines, 610 characters | 5 lines, 339 |

In the container the third case now ends with a refusal that says to open the field first, and no question.

**Words that pass for myDive's.** With words from the screen in the first line, a third red team looked at the
words alone. No text could begin a line of its own or show a password, and eleven things worked. All are fixed,
with a test each:

- Two single quotation marks look like the double one that ends a quotation: a file name went on in what read as
  myDive's own voice.
- Return with the keys of another shortcut after it (`Return+ctrl+q`) pressed "Delete" and was asked about as
  "Quit". A combo with two keys that are not modifiers is now refused, and the button always named. Looking into
  it, `space+a` on a "Delete" button was found to be asked about by nobody, here or far away: each key of a combo
  is looked at now.
- Ten times Return on a "Delete" button was one question, which did not say ten.
- A dialog with a lot of words hid the one that mattered: "To continue, we delete your account" was in the part
  cut off. The first line now shows the part with that word, and a line names it.
- Putting the dialog's title last, a change of the same day, let it be cut: a dialog with "delete" in its title
  alone was not asked about any more.
- A long text pushed "and Return, which presses the button “Pay €900”" out of the first line. The button comes first.
- A line of code that begins with a Hebrew or Arabic letter is drawn from the right, its bar at the far end. 120
  blanks inside a line put what followed on a line without one.
- Fields called "Verification code", "CVV2" or "API key" showed their text.
- cmd+shift+Delete was "empty the Trash" on Linux too, where it deletes the file.

39 of the new protections were taken away one at a time, and the tests noticed all of them. One test on the
desktop had failed once in six runs: after a password Chromium changes its toolbar by itself, and then a yes does
not hold. That is as intended, and the test now looks again and asks again, as the model is told to.

It costs 1.5 s before a question, to see that the screen is still. Nothing where nothing is asked.

**Places in GTK 4.** With the caret allowed only inside the field that has the keys, zenity's password dialog never
stood still: the app says that its field is 24 points to the left of and 32 above where it is. The place is not
used there. A click on a control by the place that such an app gives can miss too; pressing it by its number does
not.

**Limits.** A screen that never stays still (a video in front) is not asked about: the action is refused. A clock
or a notification in the front window makes a late yes fail, and the person is asked again. On macOS and
Windows a typed text is never shown, and the whole screen is compared.

**Not measured.** SSH between the two machines, macOS and Windows (their tests of the shared rules
pass or are left to CI), a long task with several questions.

## 83. Two ways, two buttons (2027-01-01)

**Question.** Asked whether it could change the tags of a folder of songs, myDive ended the task as done
with a question in its answer: two ways to go on, one of them through a terminal it does not open. The
user had to type a new task to answer. Can the model stop, offer the ways as buttons and go on from the
answer, without asking when there is nothing to ask?

**Test.** Two suites, glm-5.4:cloud, disposable VMs. `spike/tasks-choices.toml` has tasks a person would ask
back about: two files that are both "the report", a file of the same name already there, an artist nobody
named and, from the fourth round, two pictures that are both "the cat". Each runs twice. The answer is
given in words, not as one of the options. The held-out suite is the other side: there every question is
one too many, and with nobody to answer it would end the run.

| Round | Ambiguous tasks | Asked | Steps | Input tokens | Time |
|---|---|---|---|---|---|
| 1. The rule in words | 1/6 | 0 with buttons | 77 | 309,681 | 376 s |
| 2. An example of the whole reply | 6/6 | 6 | 42 | 142,133 | 141 s |
| 3. What the bubble already has is not an option | 5/6 | 5 | 31 | 100,971 | 167 s |
| 4. Before changing anything, in the task's language | 6/8 | 6 | 42 | 133,341 | 122 s |
| 5. A question with no options is asked too | **8/8** | 8 | 41 | 129,687 | 134 s |

| Held-out suite | Result | Questions | Steps | Input tokens | Time |
|---|---|---|---|---|---|
| Without choices, 2026-12-29 | 15/15 | | 72 | 227,322 | 262 s |
| Without choices, 2026-12-31 | 14/15 | | 95 | 290,716 | 284 s |
| With choices, round 3 | 14/15 | 0 | 97 | 332,018 | 365 s |
| With choices, round 4 | 15/15 | 0 | 98 | 327,630 | 316 s |
| With choices, round 5 | **15/15** | 0 | 83 | 274,952 | 304 s |

The miss in round 3 is the check's: its script hung for two minutes in Notes, and the last screenshot shows
the right note.

- **The shape matters more than the rule.** Told to put the ways in `options`, the model wrote them into its
  sentence ("Options: (1)...") in 5 runs of 6, and waited for an answer nobody could give it, up to the
  step limit. Ollama's cloud does not hold it to the schema. With an example of the whole reply, its
  questions came with buttons.
- **Some questions have no options.** "Which artist?" has no two ways. In round 4 such a question ended the
  run as done, unseen, and another came beside actions and was lost under them. Now a reply that only asks
  opens a field to write in, and a question beside actions is answered with "I did not see it". In round 5
  every question had options; the field was seen working in the app, asked for a client's name.
- **Before, not after.** In the app it once moved one of the two reports to the Trash, with a yes, and then
  asked which one was meant. Once it asked in English for a task in Italian. Both are now in the rule.
- **Leave it means stop.** With nothing picked the run ends there, without the final check: a check can act,
  and it would act on a guess.
- **A choice is not a yes.** After a pick, and after an answer in words, the move to the Trash still asked.
- **In the app** (VM, seen in screenshots): buttons, the field for other words, Stop on the orb while it asks,
  the keys back to Finder after typing in the bubble, the answer copied and enlarged.
- **Not solved.** Options the bubble already has still come up ("Stop, do nothing", "I will type it"): in 4
  questions of 8 in round 5. They do no harm, they waste a button. Asked for the client's name, the model
  first looked for it in Reminders, and only then asked.
- **Not shown.** One model, few runs: 5/6 and 8/8 are not far apart. The pictures of the cat are blue
  rectangles, so there the model has one more reason to ask. Always-listening mode with an enlarged answer
  and several displays were not tried; the larger text sizes only in the browser preview. Nobody knows yet
  how often it asks in real work.

## 84. Answers read aloud (2027-01-01)

**Question.** Users asked for spoken answers. Can the app speak without hearing itself, with voices that
cost nothing and send nothing out, and can a choice be answered by voice?

**Test.** The voice is the Mac's own (AVSpeechSynthesizer), in the helper that already listens. Eight
sentences synthesized to files; four of them given back to the recognizer, to see whether they can be
understood. Then the real app in a disposable VM with no sound card in use: the spoken commands are
synthesized clips, so nothing here says how it behaves with real speakers near a real microphone.

| Check | Result |
|---|---|
| Language and voice, 8 sentences | 8/8, after two fixes: "en" gave an Australian voice, and a short Italian sentence with a file name was taken for English |
| Given back to the recognizer | 4/4 understood, file names and "hexadecimal" split into words |
| Always mode: command, question read, "la seconda", Allow with a click, answer read | the second report was moved; the microphone opened after the question was read, 0 characters of it heard |
| Hold mode: right Option over the question being read | silent, then "la seconda" heard |
| Right Option with a permission up | the microphone did not open, nothing allowed |
| Esc, a click on the orb, a click on a way, while it reads | silent at once, 3/3 |

A question with three ways (108 characters) takes 10 s to read, an answer of 96 characters 7 s.

**Limits.** In always mode the voice cannot be interrupted by voice, since the microphone is closed.
Real speakers and a real microphone, AirPods included, are still to be tried.

## 85. The first spoken answers on a real Mac (2027-01-01)

**Question.** Section 84 left real speakers and a real microphone untried. The first try, on the developer's
Mac with its own speakers: "Computer, quanto fa 12 per 7? Spiegami come si calcola a mente."

**What happened**, from the run history and the voice log (times and lengths, never words):

| What | Cause |
|---|---|
| It ran as its first sentence only | 1.4 s of silence settle a phrase, and the microphone closed with the countdown |
| 41 s, 5 steps, Calculator opened, for 12 × 7 | the model answers through the screen, then checks its answer |
| The second sentence, said again: 36 s, and half an answer read | only the first sentence was read, and it was the check's evidence ("Verification: the only requirement is…"), not the answer |
| The microphone took 9.0 s and 2.6 s to open after the voice | the Mac's audio service: that morning it had not answered within 10 s four times in a row |
| myDive hearing itself through the speakers | did not happen: 0 characters heard after either reading |

**Changes.** The microphone stays open during the countdown, and words said meanwhile go on with the
command. A spoken task tells the model so: a question it can answer by thinking is answered in the first
reply, which is not checked, and the final message is only the answer. The whole answer is read, up to 600
characters.

Skipping that check looked risky, so first the old runs: of about 1540 logged results, 10 said "done"
without having done anything. All 10 are the second round of three tasks from the first evals (rename a
file, make a folder, open a page), where the first round's result was probably still on screen. The held-out
suite with `--spoken`, below, is the test of it.

**Test.** `tasks-spoken.toml` in disposable VMs, glm-5.4: three questions, one about an open folder, one
file to the Trash.

| | Spoken (3 rounds) | The same words typed (2 rounds) |
|---|---|---|
| Passed | 15/15 | 10/10 |
| Questions: steps | 1, 9/9 | 2 to 4 |
| "quanto fa 12 × 7" opens Calculator | 0/3 | 2/2 |
| The explanation asked for is in the final message | 3/3 | 1/2 |
| Folder and Trash: done on screen and checked | 6/6 | 4/4 |

The model's own time varied from 0.9 to 26.6 s a step that day, so steps say more than seconds.

**The held-out suite with `--spoken`**, twice: all 30 first replies acted, so no task was "answered" instead
of done. 28/30 passed. The two others are the Notes task: the model made the note both times, and the
script that checks it did not answer within 120 s.

**The real app** in a VM, with clips in place of the microphone:

| Check | Result |
|---|---|
| Two sentences 2.2 s apart | one command with both; 1 step, 10.5 s, all 218 characters read, only the answer in the bubble |
| Esc during the countdown; a click on the orb while the second sentence is spoken | cancelled, nothing ran |
| "annulla" during the countdown, then "Computer, quanto fa 9 per 6" | called off, then the new command in the same listening: 1 step, 1.8 s |

**Second try on the real Mac**, the same day. The question was answered in one step (15.8 s, all of them the
model's) without Calculator, but the second sentence was lost again: no word came out of the recognizer in the
3 s of the countdown. The log cannot tell whether somebody spoke, since it kept no sound levels. The same
recognizer on the same Mac, given a clip with a pause of 4.1 s instead of 2.2 s, shows how it can happen:

| | Seconds from the start of the clip |
|---|---|
| First phrase settled, countdown starts | 4.60 |
| The second sentence begins | 7.16 |
| The countdown ends | 7.60 |
| Its first word comes out | 7.93 |

So the helper now says at once when somebody begins to speak, and a countdown that ends in that moment waits
for the word, 1.6 s at most. The voice log says it too, for a command that waits. In the real app in
a VM, with the second sentence starting 0.8 s and 0.1 s before the end of the countdown, its first word came
out 0.6 s and 1.1 s after the end: both times one command with the two sentences. Started after the end, it
is still lost.

The Mac's audio service was slow in this try too: 7.1 s to open the microphone, and 7.5 s to read 15
characters, which take about 2. Together that is half a minute for a one-line answer.

**Third try on the real Mac.** The first question went well, twice: one step, 1.9 s and 1.6 s, and with the
audio service restarted the microphone opened in 0.3 s and the answer was read in 2.9 s. The second question,
said without the wake word, was called off by itself a quarter of a second after it was understood, 3 times
out of 3 with the one of the second try. The tick that notices that the wait for a command is over hides the
bubble, and since the microphone stays open during the countdown that hid and cancelled the command that had
just come. Every command without a wake word was hit, an answer to a choice included; the VM tests above all
began with "Computer". A test with the clock running now covers it, and in the VM: three questions in a row,
two without the wake word, 3/3 answered; a choice answered with "la seconda" was taken as the second way.
The file itself had not moved after two permissions when the VM was closed; the same task typed moved the
right file, after a cmd+delete that did nothing. That one is older than the voice and is not fixed here: over
the logged runs since December, going by what the model saw at the next step, cmd+delete did nothing 46 times
out of 48 and cmd+backspace worked 12 out of 12. myDive sends "delete" as the forward delete key, and the key
a Mac calls delete is the other one.

The recognizer writes "a mente" as "la mente". With "12 × 7" in the same sentence the model understood it
(3/3); said alone as the second question, it once explained what the mind is.

**Fourth try on the real Mac.** Three questions in a row, the last two without the wake word, went well (1 step
each, 2.9 to 6.6 s). "Apri le note" and right after it "annulla" opened Notes: less than 1.4 s apart they
settle as one phrase, and the task that ran was "Apri le note, annulla". "Annulla" counted only as a phrase of
its own. It now also counts at the end of one. What the recognizer gives, with the wake word and the same voice:

| Said | Settled as | Pause given |
|---|---|---|
| apri le note, 0.1 s, annulla | Computer, apri le note annulla | none |
| apri le note, 0.4 s, annulla | Computer, apri le note annulla | none |
| apri le note, 0.8 s, annulla | Computer, apri le note annulla | before annulla |
| apri le note, 1.2 s, no, annulla | Computer, apri le note, no annulla | before no |
| clicca su, 0.8 s, annulla | Computer clicca su annulla | before annulla |
| premi il pulsante annulla | Premi il pulsante, annulla | none |

So neither a pause nor a comma tells the two meanings apart: the word before does ("su", "pulsante", "premi").
In the real app in a VM the 0.1 s and 0.8 s ones are called off with no countdown, and "clicca su annulla"
counts down and runs.

**Limits.** Real microphone: only these four tries, and none with AirPods. Other talk in the room during the
countdown can end up in the command.

## 86. The key a Mac calls delete (2027-01-01)

**Question.** The model selects a file in Finder, presses cmd+delete, and the file is still there. Why, and what
should the other uses of `delete` do?

**Why.** A Mac calls backspace "delete". myDive sent `delete` as the forward one (key code 117), which with cmd
does nothing in Finder; the shortcut wants key code 51.

**In the logs** (glm-5.4:cloud, 119 eval folders since 2026-12-18), read from the model's words at the next step:

| Keys | Presses | What they did |
|---|---|---|
| cmd+delete | 48 | nothing, 48 times |
| cmd+backspace | 13 | worked 13 times, once with a question of Finder's first |
| delete, with no text selected | 22 steps in text | the model meant backward in 13, forward in 9 |
| fn+delete | 5 | meant forward, went forward |

This corrects the rougher count in section 85 (46 of 48 and 12 of 12): in two of the 48 the model said that it had
failed in words that count missed.

**What was changed.** On the Mac, with cmd held, `delete` goes as backspace. Everything else is as it was:

- **delete alone stays the forward one.** The models mean either. "cmd+left, delete" takes away the first letter
  of a line and works today; "End, delete" wants the last one and joins two lines instead. Turning the key around
  would mend the second and break the first.
- **fn with cmd stays forward too**, as on a Mac's keyboard. Linux and Windows are untouched, and so are the prompts.

**Keys alone, in a disposable VM** (sent over MCP, one try each):

| Keys | Where | Result |
|---|---|---|
| cmd+delete, before the change | a file in Finder | still there |
| cmd+delete, cmd+backspace | a file in Finder | in the Trash |
| cmd+fn+delete, delete | a file in Finder | still there |
| cmd+shift+delete | Finder | nothing until Return, then the Trash was empty |
| cmd+option+shift+delete | Finder | the Trash was empty at once |
| cmd+delete | the end of a line in TextEdit | all the text before the cursor gone |
| cmd+delete | TextEdit's sheet about saving | closed without saving |

**The questions.** All of these already asked, by either name, and already said "Move to the Trash" or "Empty the
Trash". The last two rows were not in the question for somebody far away: now it adds that in a text the keys
delete what is before the cursor, and that in a question about saving they can mean not to save.

**With the model** (glm-5.4:cloud, disposable VMs, with choices, no questions asked):

| Suite | Result | Steps | Input tokens | Time |
|---|---|---|---|---|
| `spike/tasks-trash.toml`, 3 tasks, 3 times | **9/9** | 30 | 92,017 | 229 s |
| Held-out, twice | **30/30** | 132 | 427,890 | 1,255 s |

- cmd+delete was pressed 11 times and worked 11 times; cmd+backspace 3 of 3.
- One file or one folder took 3 steps. The held-out suite's Trash task took 3 and 5; in the 13 suites before with
  that task, from 2026-12-22, it took 4 to 14.
- Two files took 4 steps, each time for the same mistake: the model clicked one and then the other without cmd, so
  only the second was selected. The shortcut did what it should with it.
- **Not shown.** One model. The 66 steps a pass against 83 in section 83 are not all this change: only one task of
  the 15 uses the shortcut. The held-out time is longer because the provider was slow (7 s a step). The real app and
  its second permission were not tried.

## 87. 0.4.0 in the real app (2027-01-01)

**Question.** Does the release build do in the app what sections 83 to 86 measured apart, and does it take the
place of 0.3.0 with the settings kept?

**Test.** The app from the release's disk image, in a disposable VM, app in Italian, glm-5.4:cloud. The "user"
was a script that types, clicks and plays sound files in place of the microphone. One try each.

| What | Result |
|---|---|
| 0.3.0, then 0.4.0 from its disk image in the same place | settings unchanged, "13 per 13" answered |
| "sposta vecchio.txt nel cestino" | cmd+delete moved it at the first try, with one question |
| "trovi il report: spostalo nel cestino", two reports | two buttons and "both"; the second one clicked went to the Trash: 4 steps, 37 s, one question |
| Three spoken questions, the last two without "Computer" | 3/3 in one step, 5 to 11 s with the model's time; the answers read |
| "Computer, apri le note annulla" in one breath | called off, nothing ran |
| Claude's connection, a small client in its place | asked for once, then remembered; screenshot, Calculator opened, keys typed |

- **The first file took 2 steps, the check after it 9.** The model wanted to see the file in the Trash, tried "Go to
  Folder" with ~/.Trash and opened it from the Dock at last. The shortcut had worked; the check can still wander.
- **A question nobody answers is a no.** In a first try of the choice the script was slow: after 60 s the task ended
  as not allowed, and nothing was moved.
- **"A mente" came out as "la mente" again**, and the model explained what the mind is.
- **Not shown.** What macOS asks after an update (the VM gives permissions to whatever starts the app), a real
  microphone with this build, local models, Linux (its tests run on GitHub).

## Open questions

- Ollama cloud is available again from 2026-12-19 (section 30): suites run with it when a change
  needs measuring; quick checks still use Claude through MCP.

- Claude (Opus 5.5, `computer_toolset_20260801`) on the same suite: waiting for API access.
- Hints: keep them short and generic (or drop them); measure every change on the held-out suite,
  never on the suites the hints came from.
- Do Accessibility API actions work under the per-app grant on the host? If yes, myDive can ask
  for a narrower permission than full control.
- Where hybrid perception pays off: harder apps, smaller models, text-only steps without a screenshot.
- Logic Pro open: who moves the cursor during a batch (section 36)? A run with screenshots kept
  will tell; if it is the app, the takeover guard should count only hardware mouse events.
- Logic Pro: does it name its text fields to Accessibility (section 79)?
- Live words while speaking: does SpeechTranscriber need volatile results turned on (section 36)?
- Research reports (section 40): does the facts-only rule cut invented details on real web
  searches? Needs runs on real pages with the screenshots kept.
