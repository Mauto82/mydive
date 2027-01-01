<p align="center"><img src="app/src-tauri/icons/icon.png" width="128" alt="The myDive orb"></p>

<h1 align="center">myDive</h1>

<p align="center">
  <a href="https://github.com/Mauto82/mydive/releases/latest"><img src="https://img.shields.io/github/v/release/Mauto82/mydive?color=46c8d8" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-46c8d8" alt="License: MIT"></a>
  <img src="https://img.shields.io/badge/platform-macOS-8a8af0?logo=apple&logoColor=white" alt="Platform: macOS">
  <img src="https://img.shields.io/badge/Rust-1.85%2B-f6894b?logo=rust&logoColor=white" alt="Rust 1.85 or later">
  <img src="https://img.shields.io/badge/Tauri-2-24c8db?logo=tauri&logoColor=white" alt="Tauri 2">
  <img src="https://img.shields.io/badge/MCP-server-ff4f8b" alt="MCP server">
  <img src="https://img.shields.io/badge/status-early%20MVP-f7c948" alt="Status: early MVP">
  <a href="https://github.com/Mauto82/mydive/commits/main"><img src="https://img.shields.io/github/last-commit/Mauto82/mydive/main?color=6f6488" alt="Last commit"></a>
</p>

<p align="center">
  <a href="https://github.com/Mauto82/mydive/releases/latest"><b>Download</b></a> ·
  <a href="docs/guide.md"><b>User guide</b></a> ·
  <a href="docs/experiments.md"><b>Experiment log</b></a> ·
  <a href="https://mautoblog.com/en/posts/mydive-open-source-desktop-agent-features-skydive-comparison-2026/"><b>What it does, on the blog</b></a> ·
  <a href="https://mautoblog.com/en/guide/mydive/"><b>How it was built (14 episodes)</b></a>
</p>

An open-source desktop agent: tell it a task, and a model looks at your screen and uses the mouse and keyboard to do it. Or ask it to guide you: it shows where to click, and you do it.

- **Models:** Ollama (local models or Ollama cloud), OpenRouter (including its EU-only endpoint), Anthropic (Claude, with an API key), Google Gemini and any OpenAI-compatible server. Or Claude through Claude Code or the Claude app, with no key.
- **Platforms:** macOS. Windows is **experimental and paused**: the command line and the app build from source and pass automated tests on throwaway test machines, but nobody has used them by hand, so try them only in a virtual machine. The command line sees the screen, reads and presses the controls, and asks before a button that deletes, sends or pays; a model has done 22 short tasks with it on Windows 11 in English ([section 69](docs/experiments.md)). In the app, tasks, guide mode, the emergency stop and Claude's connection work in those tests, with a scripted model ([section 72](docs/experiments.md)). There is no installer and no voice, and none is planned until somebody with a Windows PC can try the app. **Linux** is new and only for **X11** sessions, in a virtual machine or a container: the command line and the MCP server work there, the app does not exist ([Linux](#linux)).

> Early MVP. Let it work in a test account or a virtual machine first.
>
> **Not reliable in professional apps yet.** In Logic Pro, Blender and the like, and in setting up the system, the same task can go well once and badly the next time: on the developer's own Mac 4 of 20 such tasks were done, against 12 of 15 on the web ([section 47](docs/experiments.md)). There, work on a copy of the project and stay at the Mac.

**Using the app:** see [the guide](docs/guide.md). **The story:** a [presentation of myDive and a comparison with Skydive](https://mautoblog.com/en/posts/mydive-open-source-desktop-agent-features-skydive-comparison-2026/) ([in Italian](https://mautoblog.com/posts/mydive-agente-desktop-open-source-funzioni-confronto-skydive-2026/)), and [how it was built, in 14 episodes](https://mautoblog.com/en/guide/mydive/) ([in Italian](https://mautoblog.com/guide/mydive/)). It covers permissions, tasks, guide mode, voice and the microphone, profiles, privacy, and what to do when something does not work.

## How it works

Each step is one loop:

1. Take a screenshot (long edge 1280 px).
2. The model answers with up to five actions.
3. myDive runs them.
4. Take a new screenshot.

When the model says it is done, myDive shows it a fresh screenshot and asks it to check each requirement. By default it does this twice before accepting the answer. At the step limit (30 by default) the app asks whether to go on for more steps, instead of stopping.

When there are really different ways to do what you asked, the app shows two or three as buttons, at most once per task, and goes on with the one you pick.

In **guide mode** nothing the model plans is run (screenshot and zoom aside). Its next action becomes a yellow ring on the spot, with the instruction in a bubble, and myDive waits for the screen to change before the next step.

**Safety rules.** myDive's own code enforces these, not the prompt:

- **No typing into myDive or terminals.** It never types into the app that runs myDive or into a terminal.
- **No text where letters are commands.** In Logic Pro, MainStage and GarageBand it types only while macOS says a text field is open: outside one, R records and P opens the Piano Roll. In other apps it is told once when no field seems open, on Linux too.
- **Confirmation for risky actions.** It asks before quit, force quit or move to Trash, and before a button that deletes, sends or pays (by its name, in English and Italian).
- **A choice is not a yes.** Picking one of the ways it offers says where to go. What is risky on that way is still asked about.
- **Scripts only with your yes.** In Blender myDive draws by writing and running Python scripts. A script can do whatever you can on the Mac, and myDive does not check what it does, so it asks first, once per task. It recognises code before it goes into Blender, but it cannot tell when a script that was already in the file you opened is run.
- **You stay in control.** It stops when you move the mouse. `⌘⇧⎋` stops it in the app, `Ctrl+C` in the CLI.
- **Screen text is data.** Text it reads on screen is never treated as instructions.

**Where the data goes.** Every provider tells you where the screenshots are processed. Local Ollama models keep them on your Mac.

**What the model sees.** The screenshots leave out the app running myDive: its own window, or the terminal or Claude app that started it. Your chat or shell is not sent to the model. To keep other apps out too, list them in the app's Settings ("Keep these apps out of the screenshots"); the CLI and the MCP server read that list as well. `--hide-app <App>` (repeatable, e.g. `--hide-app 1Password --hide-app Messages`) adds more for one run. `mydive doctor --save shot` writes a screenshot as the model would get it.

## Layout

| Path | What |
|---|---|
| `crates/core` | Agent loop, actions, prompts, providers. No OS-specific code. |
| `crates/macos` | macOS adapter: screen capture, CGEvent input, frontmost window, clipboard |
| `crates/windows` | Windows adapter (early): screen capture, input, controls and menus, apps, windows, clipboard, settings pages |
| `crates/linux` | Linux adapter (early, X11 only): the same, through XTEST, EWMH and AT-SPI |
| `crates/store` | Settings and history in SQLite; API keys in the system keychain |
| `crates/cli` | `mydive run "task"`, `mydive doctor` |
| `app/` | Tauri 2 app: an orb always on screen (click it, type a task, Enter), guide mode, voice, settings and history from the menu bar icon |
| `spike/` | The Python prototype, kept as the eval harness. Results are in `docs/experiments.md`. |
| `spike/linux/` | A throwaway Linux desktop in a container, for tests and trials |
| `docs/` | User guide, experiment log, [how controls are acted on by name](docs/acting-by-name.md), feasibility analysis (Italian) |

## Download

The app is on the [releases page](https://github.com/Mauto82/mydive/releases/latest): a disk
image for Macs with Apple silicon, tested on macOS 26 and 27. Open it and drag myDive into
Applications.

It is signed but not notarized by Apple (that needs a paid Developer ID), so the first time macOS
says "myDive" Not Opened. Click **Done**, then in **System Settings › Privacy & Security**, under
Security, click **Open Anyway** and enter your Mac password. The [guide](docs/guide.md#install-and-permissions)
has every step. The `.sha256` file next to the disk image lets you check the download
(`shasum -a 256 myDive-*.dmg`).

## Build and run

You need Rust 1.85 or later, Node 20 or later, and Xcode command line tools.

```bash
make cli                      # target/release/mydive
target/release/mydive doctor  # permissions, display, capture speed, Ollama
target/release/mydive run "Open Calculator and compute 1234 × 56"
make app                      # target/bundle/release/bundle/macos/myDive.app (needs Xcode 26+ for the icon)
make app-dev                  # the app with hot reload
make check                    # fmt, clippy, tests, frontend, ContextDoc
```

**Permissions.** Grant **Screen Recording** and **Accessibility** to whatever runs myDive: your terminal for the CLI, myDive.app for the app.

On macOS 27, Accessibility asks whether the app may control the whole Mac or chosen apps only.
myDive needs the whole Mac: with chosen apps, macOS drops every simulated keystroke.

macOS ties these permissions to the app's signature. `make app` signs ad hoc, which changes with
every build, so macOS asks again after each one. Sign with a certificate that lasts, even a
self-signed one: `make app SIGN="Your Cert"` (or set `MYDIVE_SIGN`). `make dmg` wraps the signed app
in a disk image for a release.

**Default model.** `glm-5.4:cloud` through the local Ollama app, the best model in the spike's measurements. Other options:

- **OpenRouter:** `--provider openrouter --model z-ai/glm-5.4`, with the key in `OPENROUTER_API_KEY`. Add `--eu` for the EU-only endpoint.
- **Anthropic:** `--provider anthropic` (`claude-opus-5-5` unless `--model` says otherwise), with the key in `ANTHROPIC_API_KEY`.
- **Google Gemini:** `--provider google` (`gemini-helium` unless `--model` says otherwise), with the key in `GEMINI_API_KEY`.
- **Local server:** `--provider openai --base-url http://127.0.0.1:1234/v1`.

The app keeps keys in the macOS Keychain.

**Voice** (macOS 26 or later, off by default). In the app's settings, pick one:

- **Click or hold to talk:** click the orb, say the task, and click it again: it runs. Or hold
  right ⌥ alone (or the orb), speak, and let go. ✕ Cancel in the bubble drops what was heard,
  and so does pressing another key while ⌥ is down (typing @ or #). The bubble's bar shows the
  microphone's level: if it stays flat, the microphone does not hear you.
- **Always listening:** pause, then start with the wake word, as in "myDive, open Calculator". The
  command shows in the orb's bubble for 3 seconds before it runs: click the orb, press Esc or
  ⌘⇧⎋ to cancel it. Anyone the microphone hears can say the wake word, including a call or a
  video, so keep an eye on the bubble or use hold to talk. The Italian recognizer often drops
  "myDive", an English name: the wake word can be **Computer** instead. Once a spoken task is
  done, the next command within 15 seconds needs no wake word, one after another, until a
  "thanks" or 15 seconds of silence.

**Answers read aloud** (off by default: never, only if you spoke, or always) use the Mac's own voices;
the answer stays in the bubble too. A spoken question is answered at once, without opening an app. A click, Esc or right ⌥ stops it. A choice is read with its
ways and can be answered by voice ("the first"); a permission still needs a click.

Settings › Voice › Microphone picks the input and myDive's own input volume, and its **Test**
shows the level and the words heard. A microphone that stops sending sound, or sends only
silence (muted), is said in the orb, and always listening starts again by itself.

Speech is recognized on the Mac by macOS itself, and nothing is recorded. myDive asks for
the microphone the first time. What the recognizer did goes to
`~/Library/Logs/org.mydive.desktop/voice.log` (how loud and how many characters, never the words
or the audio), to tell "it does not hear me" from "it does not understand me".

The app speaks English and Italian: it follows the Mac's language, or the one chosen in Settings, General. Each language is one file in `app/src/locales/`.

**Profiles** hold your own instructions for the model: how you work, which apps and folders you use, how your company does things. Write one in Settings, Profile; export it to carry it to another Mac or to hand it to colleagues, and import it there. A profile is advice, not a lock: rules that must hold are enforced by myDive itself, not by the profile. The CLI takes one with `--profile file.md`.

**The orb** stays on every desktop and over full-screen apps. Drag it by the small disc that shows
on its rim when the mouse is over it (top right, or top left when the orb is on the left of the
screen); it remembers where it was put, on which display, and comes back inside the screen if
that display goes. Its bubbles open toward the middle of the screen.

**Claude instead of a model.** Settings › Model › Who uses the Mac › Claude: give the task in
Claude Code or the Claude app, and Claude uses the Mac through the myDive app's MCP server, with
the app's permissions and guards. **Connect** registers it; the orb asks the first time a client
wants to use the Mac. A project folder where Claude Code runs another `mydive` of its own is
listed there, and **Use this app** removes its local entry.

## Linux

`mydive mcp`, `mydive run` and `mydive doctor` work on an **X11** session: early, and tried only in
the container of `spike/linux` ([section 75](docs/experiments.md)). A Wayland session is refused with
a message, since no program there may see the whole screen or press keys in another one. There is no
app, no orb and no voice.

To try it, with Docker and nothing else:

```bash
spike/scripts/linux-desktop.sh
```

It builds the command line and starts a throwaway desktop with a text editor, a file manager, Chromium
and Firefox. Then `spike/scripts/linux-desktop.sh shot screen.png` saves a picture of it, `exec mydive
doctor` checks it, `test` runs the desktop tests, and `stop` removes it. To drive it from Claude Code:

```bash
claude mcp add mydive-linux -- docker exec -i mydive-linux mydive mcp --no-delegate --confirm none
```

On a machine of your own, `cargo build --release -p mydive-cli` and then `mydive doctor`, which says
what is missing. It wants a window manager (EWMH), an accessibility bus (`at-spi2-core`) and, for its
questions, `zenity`.

**Browsers.** myDive reads a page's controls by number only if the browser shows them:

- **Firefox** does once accessibility is on, which myDive turns on when it starts, also with Firefox
  already open.
- **Chromium** needs the switch `--force-renderer-accessibility` when it starts. `open_app` adds it. If
  something else starts it, put the switch in its settings (`/etc/chromium.d/` on Debian). Without it the
  page can be read only as a picture.

**Blender.** myDive asks before code goes in, as on the Mac, but cannot draw with scripts there yet: it
types them line by line, and Blender's editor breaks the indents.

**What the rules cannot tell on Linux.** The guards are the same ones, but some things there say less
than on a Mac. None of this is refused:

- Buttons of a panel or a dock do not say which app they start: a click there can open a terminal,
  though nothing can be typed into it.
- A terminal drawn by an app itself (in Electron editors) does not say it is one.
- A click or a key is not asked about in an app without accessibility, or in one that has stopped
  answering.
- Text is held back once when an app says that a button, a menu or a file has the keys. Nothing is said by
  an app without accessibility, by Chromium's panels to open and save, or by what a page draws itself:
  text goes in there unchecked. Digits alone are never held back.
- Files that run later by themselves are ordinary files for a text editor: `~/.config/autostart`, the
  shell's profile, Thunar's custom actions. Make them read-only on a machine for an agent.
- Which program started myDive is found from its parent processes. Inside `tmux`, or started by a
  service, that is not the terminal's window; terminals are refused all the same.
- A lock screen is known when the system reports it (logind) or by its name, for the common ones.

Where myDive can see that it does not know, it refuses: a file manager that shows icons without names
(Thunar's icon view) cannot be clicked until it shows a list. Set the list as the default there, and
the same task takes a third fewer steps:

```bash
xfconf-query -c thunar -p /default-view -n -t string -s ThunarDetailsView
```

## Use it from Claude Code or the Claude app (MCP)

`mydive mcp` serves myDive over MCP on stdio. There are two ways to use it:

- **Eyes and hands.** The tools are `screenshot`, `zoom`, `click`, `drag`, `mouse_move`, `scroll`, `type_text`, `press_key`, `open_app` and `wait`. Your client's model plans every step, and every action returns a fresh screenshot plus the frontmost app and window.
- **Delegate.** `do_task("…")` runs myDive's own agent with the model chosen in the myDive app (by default `glm-5.4:cloud` through Ollama). It returns the verified outcome, so the client's context does not fill up with screenshots. Progress arrives as MCP progress notifications.

The same safety rules apply:

- **Guards:** no clicks or keystrokes into the client app, a terminal or a script runner. A Dock icon or a file counts as the app it opens, so no click on Terminal's icon, no file dropped on it, and no double click on a `.command` in Finder.
- **Risky shortcuts and buttons, scripts in Blender:** a dialog on that machine asks before them. A yes for scripts lasts until 10 minutes pass without an action.
- **Mouse takeover:** moving the mouse between two actions stops the agent, and the server stays paused until you allow it to go on. A no to that question, or to a risky action, is final until you restart the server.

Known limits:

- The dialogs run on that machine, so register myDive only once, and keep your client's shell tool on approval (a shell can click Allow too).
- The terminal list is a deny list, checked where myDive can see the target: windows, menu bars, Dock icons, files and apps in Finder (a `.command` cannot be clicked, and a selected one cannot be opened), and Spotlight, which takes no keys while it is open since its Run Shell Script action runs what is typed. Launchers myDive cannot see into (a third-party launcher, a Shortcuts widget) are not covered, and neither are apps that run code under another name (an AppleScript applet, an Automator app).
- `do_task` sends screenshots to the model set in the app.

Point it at a VM first, so the client's model controls the VM and not your Mac. `spike/scripts/vm-mcp.sh` clones `mydive-golden` into `mydive-claude` once, starts it with its window visible and copies the current release binary in:

```bash
spike/scripts/vm-mcp.sh
```

```bash
claude mcp add mydive -- tart exec -i mydive-claude sh -c 'exec ~/bin/mydive mcp --no-delegate --confirm none 2>/tmp/mcp.err'
```

`--no-delegate` leaves the planning to your client's model, with no second model and no cloud credits. Stop the VM with `spike/scripts/vm-mcp.sh stop`.

On your own Mac:

```bash
claude mcp add mydive -- /path/to/mydive mcp
```

The app that starts the server (your terminal, or the Claude app) needs the Screen Recording and Accessibility permissions. `mydive mcp --help` lists the options: another model for `do_task`, `--no-delegate`, `--no-screenshot-after`, `--log-dir`.

### When nobody is at that computer

Before a risky action myDive asks with a dialog on the screen it controls. On a virtual machine that nobody
looks at, `--ask-via client` sends the question to the MCP client instead, for a person who is somewhere
else:

```bash
mydive mcp --no-delegate --ask-via client
```

It is asked with MCP's elicitation, one yes or no box, in the version the client speaks: 2025-11-25 and
older, or 2026-07-28. Claude Code shows it to whoever is at the keyboard; run as `claude -p` there is
nobody, and it closes the question itself, which is a no. To answer from a phone, put a bridge between the client and
myDive: a program that starts `mydive mcp`, passes every line on, and answers `elicitation/create` with what
the person said.

- **What is asked:** what the dialog would ask: risky shortcuts and buttons, scripts, whether to go on after
  somebody moved the mouse, and the same inside `do_task`. The first line says what happens and to what
  (`Delete for good: the app says “'report.txt' | 2 bytes” (keys “shift+Delete”)`), the next ones the app, the
  window and what else there is to know. Words read on the screen are in “ ”: a page can write there too. A text
  is left out when it goes into a password field, or when myDive cannot tell (always on macOS and Windows for
  now, and in GTK 4 apps); code for Blender is always shown, so type no password there.
- **What is not asked:** what would not be done even with a yes (a disabled button, a text with no field to go
  into; on macOS and Windows a control that is gone or disabled is found out only after the yes), and what the
  question could not name truly: a risky button in a window behind the one in front, a text that would press a
  button. The model is told why, and nobody's phone rings.
- **A yes is for that action, once,** and only if the screen is still the same: app, window, button, what has
  the keys, clipboard and picture are compared again after the answer. Scripts are asked about one by one.
- **Everything else is a no:** no answer within `--ask-wait` minutes (20), a client that goes away or sends
  anything but a plain yes. After three questions in a row without a yes or a no it stops asking, and
  working, until it is restarted. With a client that cannot ask, only what needs a yes is refused. Give the
  bridge a shorter limit than myDive, so that it can tell the person. If it uses a chat app, have it send plain
  text with link previews off: an address in a window's title would put a stranger's picture and words under
  the question.

**Keep the bridge out of the agent's reach.** Questions and answers travel on the same pipe as the calls: no
port is opened, and myDive never sees the bridge's token. But a program with the same user as the bridge can
read that token, and one with the same user as myDive can write a yes into its pipe, or use the desktop without
asking it anything.

- The best place is another machine: the bridge there, myDive in the virtual machine, SSH between the two
  (`your-bridge -- ssh agent-vm mydive mcp --no-delegate --ask-via client`). Give that SSH key this one
  command, or whoever has it can start myDive with `--confirm none`: in the machine's
  `~/.ssh/authorized_keys`,
  `restrict,command="DISPLAY=:0 mydive mcp --no-delegate --ask-via client" ssh-ed25519 …`.
- In the same machine, give the bridge another user, who starts myDive as the user of the desktop.
- The model must have no shell and no file tools as either user (`claude -p --tools ""` leaves it the MCP tools
  alone).

## Evaluating changes

Evals run in disposable Tart VMs, never on your desktop. The tasks and their checks live in `spike/tasks*.toml`.

```bash
cd spike
MYDIVE_BIN=../target/release/mydive scripts/vm-eval.sh --agent-bin /Users/admin/bin/mydive \
  --tasks tasks-heldout.toml --provider ollama --model glm-5.4:cloud --verify 2 --repeat 2
```

For a provider with a key, `scripts/vm-eval-key.sh GEMINI_API_KEY …` (or `ANTHROPIC_API_KEY`, `OPENROUTER_API_KEY`) asks for the key without showing it and runs `vm-eval.sh` with it; the key reaches the VM on stdin only.

Measure prompt and behavior changes on `tasks-heldout.toml`. Hints written from failures on one suite did not carry over to new tasks; see `docs/experiments.md`.

## License

MIT
