# Using myDive

A guide to the myDive app on macOS: what it does, how to set it up, and what to do when something
does not work. For building from source, the CLI and the MCP server, see the [README](../README.md).

> myDive uses your real mouse and keyboard. Try it first in a test account or a virtual machine,
> and watch it while it works.

## What it is

myDive is an orb that stays on your screen. Give it a task ("open Calculator and compute 12 × 7",
"find the weather in Rome", "create a note called Shopping") and a model looks at the screen and
uses the mouse and keyboard to do it, step by step. Or ask it to **guide** you: it shows you where
to click, and you do it.

## Install and permissions

myDive runs on Macs with Apple silicon; it is tested on macOS 26 and 27.

1. Download `myDive-<version>-arm64.dmg` from the
   [releases page](https://github.com/Mauto82/mydive/releases/latest), open it and drag myDive
   onto **Applications**.
2. Open myDive from Applications. The first time, macOS says **"myDive" Not Opened**: Apple
   could not verify it, because myDive is signed but not notarized (notarizing needs a paid
   Apple Developer ID). Click **Done**.
3. Open **System Settings › Privacy & Security** and scroll to **Security**. Next to
   "myDive" was blocked to protect your Mac, click **Open Anyway**, then **Open Anyway** again,
   and enter your Mac password. It may ask again when you download a new version.
4. myDive opens. The orb appears in a corner of the screen, and a menu bar icon gives
   Settings and History.
5. Open **Settings › General**. It lists two permissions, each with an **Open…** button:
   - **Screen Recording**, to see the screen.
   - **Accessibility**, to use the mouse and keyboard. On macOS 27, choose to let myDive control
     the whole Mac ("Ignore system protections"), not chosen apps: with chosen apps, macOS drops
     every keystroke myDive sends.
6. Quit and reopen myDive after granting them.

## Choose who uses the Mac

**Settings › Model › Who uses the Mac** has two choices.

- **A model.** myDive's own agent plans each step with the model you set:
  - Ollama, local or Ollama cloud. The default is `glm-5.4:cloud`, the best in our measurements.
  - OpenRouter, with an EU-only option.
  - Anthropic: Claude with your own API key (`claude-opus-5-5` by default).
  - Google Gemini, with a key from Google AI Studio (`gemini-helium` by default).
  - Any OpenAI-compatible server.

  Keys are kept in the macOS Keychain. Under the model, myDive says where the screenshots go.
- **Claude.** You give the task in Claude Code or the Claude app, and Claude uses the Mac through
  myDive, with myDive's permissions and safety rules.
  - **Found on this Mac** shows which Claude apps are installed. **Connect** registers myDive in
    them.
  - Claude Code can also have a `mydive` of its own in a single project folder, and there it wins
    over the one for every project. If one of those runs another myDive (an old build, a VM), the
    settings list the folder and its command, and **Use this app** removes it. A project's
    `.mcp.json` is shared with whoever uses the project, so myDive only shows it: edit it yourself.
  - The first time a Claude client asks to use the Mac, the orb asks you. Approved clients are
    listed under **Allowed to use the Mac**, where you can remove them.

## Give a task

Click the orb, type what to do, press **Enter**. While it works, the orb's ring and its bubble
show what it is doing.

- **Stop:** press `⌘⇧⎋` at any time.
- **Take over:** move the mouse. myDive pauses and asks before going on. A small nudge (under about
  40 points, a hand resting on the trackpad) does not count.
- **Risky actions:** before quitting an app, moving something to the Trash, or pressing a button
  that deletes, sends or pays (in English or Italian), myDive asks in the orb's bubble. It goes by
  the button's name: a message sent with Return from a chat, or a button on a page the browser
  does not describe to macOS, is not asked about. Under **Settings › General › Ask before** you can make it ask before every action.
- **When there is more than one way:** if what you asked can be done in different ways, or not as you
  asked, myDive can stop once per task and offer two or three ways as buttons. Pick one,
  **Something else…** to say it in your own words, or **Leave it** to end the task. It goes on from
  there. Picking a way allows nothing: a risky action on it is still asked about. With no answer for
  10 minutes the task ends, and the bubble keeps the question. If it needs something only you know,
  such as a name, the bubble opens a field to write it in. When it works alone it decides by itself.
- **Professional apps:** do not rely on it there yet. In Logic Pro, Blender and the like the same task
  can go well once and badly the next time. Work on a copy of the project, stay at the Mac, and if it
  goes wrong press `⌘⇧⎋` and close the copy without saving. In Logic Pro, MainStage and GarageBand
  letters outside a text field are commands (R records), so myDive types only while macOS says a field
  is open; if it cannot tell, it does not type.
- **Drawing in Blender:** one sentence is enough ("draw a nice orange cat in Blender"). myDive
  writes Python scripts, runs them in Blender and looks at the picture. A script can do whatever you
  can on the Mac, and myDive does not check it, so it asks first, once per task: **Deny** ends the
  task. Your clipboard is given back after each script. It recognises code before it goes in, but a
  click that runs a script already inside a file you opened is not asked about: open only files you
  trust. Drawings are not always right: look before you use them.
- **Checking the result:** before saying it is done, myDive looks at a fresh screenshot and checks
  the result: twice by default (**Check the result before finishing**).
- **The step limit:** after the number of steps in **Step limit** (30 by default), myDive asks
  whether to go on for **More steps** (10 by default): **Continue** or **Stop here**. **At the step
  limit** chooses who decides: you, or first the model, which says whether the task is done, and
  then you, or nobody (**Go on alone**, below).
- **Long tasks, while you are away:** with **At the step limit** set to **Go on alone**, myDive
  does not ask: at each limit it takes stock, writes itself notes and goes on, for up to the time
  in **Alone for at most**. It stops and waits for you when that time is over, when it is stuck
  twice in a row, or when an action needs your yes (quitting, deleting, sending, paying, scripts in
  Blender): the question stays there until you are back. Leave the Mac unlocked and open: myDive keeps the
  display on while it works, and if the screen locks it waits for you to unlock it. Anybody near
  the Mac can use it meanwhile.

Every run is kept in **History**, from the menu bar icon.

## Guide me

In the task box, under the text, click **○ Guide me**. It turns yellow (**● Guide me**) and stays
on for the next tasks until you turn it off. Then type what you want to do.

Instead of acting, myDive shows you each step:

- a pulsing yellow ring on the spot to click (double for a double click, pink for a right click);
- a bubble by the orb with the instruction;
- the exact text to type, in yellow, when there is something to type;
- **Done** and **Stop** buttons.

Do the step yourself. myDive notices when the screen changes and has been still for 2 seconds,
then shows the next step. If a click changes nothing visible, press **Done**. Spoken commands follow
the same switch: with guide mode on, "myDive, …" shows the steps instead of doing them.

## Voice

Voice needs macOS 26 or later and is off by default. Speech is recognized on the Mac by macOS
itself, and nothing is recorded. Choose in **Settings › Voice**:

- **Click the orb or hold right ⌥.**
  - Click the orb, say the task, then click it again: it runs.
  - Or hold right ⌥ alone, speak, and let go.
  - **✕ Cancel** in the bubble drops what was heard. So does pressing another key while ⌥ is
    held down, for example typing @ or #.
- **Always listening.** Pause, then start with the wake word: "myDive, open Calculator".
  - The command shows in the bubble for 3 seconds before it runs. To cancel it, click the orb,
    press Esc, press `⌘⇧⎋` or say "cancel" (or "annulla").
  - You can go on speaking during those 3 seconds: what you say is added, and the 3 seconds start again.
  - **One command after another.** When a spoken task is done, say the next command within 15
    seconds without the wake word: "make it bigger", "now close everything". The bubble says so
    while it waits. Each command knows the ones before it in the conversation: "draw a circle",
    "make it green", "write hello inside it". Say "thanks" (or "grazie", "basta") to end the conversation; after 15
    seconds of silence the wake word is needed again.
  - Anyone the microphone hears can say the wake word, a call or a video included, and during
    those 15 seconds anyone can give the next command: keep an eye on the bubble.

**Answers read aloud.** Off by default. **Read answers aloud** has three choices: never, only if you
spoke the task, or always. It uses the Mac's own voices, and the text does not leave the Mac.

- It reads the whole answer, which stays in the bubble too. Of a very long one it reads about a minute
  and says that the rest is in the bubble.
- A question you speak ("what is 12 times 7?", "explain…") is answered at once, in a few sentences, without
  opening an app. What has to be looked up, or is on your Mac, it still reads on the screen.
- To stop it, click anywhere on the orb or its bubble, press Esc, or hold right ⌥ to speak. While it
  speaks the microphone is closed, or myDive would hear itself: always listening cannot be interrupted
  by voice, and starts again when it has finished.
- **A choice is read with its ways,** and you can say the answer: "the first", "two", the words on a
  button, "never mind", or anything else in your own words. With always listening, and if you spoke the
  task, just answer after the question: it shows for 3 seconds like a command, so you can cancel it.
  Otherwise start with the wake word. With hold to talk, hold right ⌥ and say it.
- **A permission is never given by voice:** myDive says that it needs you, and you click **Allow** or
  **Deny**.
- A better voice is picked by itself if you have downloaded one for your language in macOS.

**Wake word.** "myDive" is an English name, and the Italian recognizer sometimes drops it
altogether. If spoken commands are ignored, choose **Computer** as the wake word: in our tests it
was recognized every time. Leave a short pause after the wake word.

**Microphone.** Under **Microphone**:

- **Input** picks the microphone, or the system's.
- **Input volume** raises or lowers what myDive hears, without changing the Mac's own input
  volume.
- **Test** shows the level and the words heard, with ✓ when the wake word was recognized.
  Nothing runs during a test.

If the microphone stops sending sound (AirPods switching, sleep), the orb says so and always
listening starts again by itself. If it sends only silence (muted, or its input volume at zero),
the orb says that too, after 15 seconds, and the warning goes once sound comes back.

## Profiles

A profile holds your own instructions for the model: how you work, which apps and folders you
use, how your company does things. Write one in **Settings › Profile**, like a note to a new
colleague. Export it to carry it to another Mac or to hand it to colleagues, and import it there.

A profile is advice, not a lock: the rules that must hold are enforced by myDive itself.

## Privacy

- **Keep these apps out of the screenshots** (Settings › Privacy): the windows of the apps you
  list are left out of what the model sees. myDive's own windows are always left out.
- **Screenshots sent to the model:** JPEG (smaller) or PNG (sharpest).
- **Displays the model sees,** when you have an iPad or a second monitor.
- **Keep screenshots of each run:** off by default. Turn it on when something goes wrong and you
  want to see why: each run's screenshots and the model's answers stay in a folder on your Mac.
- The voice log (`~/Library/Logs/org.mydive.desktop/voice.log`) keeps how loud the input was and
  how many characters were heard or read aloud, never the words or the audio.

## The orb

The orb stays on every desktop and over full-screen apps. To move it, point at the orb: a small
disc with arrows appears on its rim, top right, or top left when the orb is on the left of the
screen. Drag the disc. A click on the orb itself still opens the task box. The orb remembers where
you put it and on which display, and its bubbles open toward the middle of the screen.

Under an answer, **Copy** puts it on the clipboard and **Enlarge** shows it wider, in larger type, until
you close it. **Settings › General › Text in the bubbles** makes the text of every bubble larger.

## When something does not work

| What you see | What to do |
|---|---|
| "myDive" Not Opened, Apple could not verify it | Normal the first time: System Settings › Privacy & Security › Open Anyway (see Install). |
| The bubble says Screen Recording or Accessibility is not allowed | Settings › General › Open…, allow myDive, then quit and reopen it. |
| It clicks but never types | Accessibility is set to chosen apps: allow the whole Mac. |
| Permissions are asked again after an update | The app was signed differently. Releases are all signed the same way; builds from source: see "Permissions" in the README. |
| Spoken commands are ignored | Settings › Voice › Test. With no ✓, the wake word was not recognized: choose Computer, or leave a pause after "myDive". |
| The level bar stays flat | Pick the right Input, or raise Input volume. |
| "the Mac's audio service (coreaudiod) does not answer", or myDive does not start | macOS's audio service is stuck. Restart the Mac, or run `sudo killall coreaudiod` in Terminal. |
| "the microphone stopped sending sound" | The input changed (AirPods, sleep). myDive listens again by itself. |
| "the microphone sends only silence" | The input is muted or its volume is at zero: check System Settings, Sound. The warning goes once sound comes back. |
| It stops at the step limit | Press **Continue**, or raise Step limit in Settings › General. |
| An online model (OpenRouter, Gemini, Anthropic) says it is busy (503, "high demand") or rate limited | myDive asks again three times, waiting a little longer each time. If it still fails, try later or pick another model. |
| Claude Code drives another myDive in one project | Settings › Model › Found on this Mac lists the folder: press **Use this app**. |
| You want to know why a run failed | Turn on **Keep screenshots of each run** (Settings › Privacy) and run it again. |
