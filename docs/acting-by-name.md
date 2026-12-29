# Acting on controls by name

How myDive reads a Mac app's controls through Accessibility and acts on them by number or menu path,
when it goes back to pixels, and what is still open. The numbers are in
[experiments.md](experiments.md); this page says how the parts fit together and why.

## The problem

A model that only sees a screenshot has to turn "the Continue button" into a point. That fails on
small targets, on grids of icons and when the page moves while it thinks. On the developer's Mac
(section 47) web tasks mostly worked (12 of 15) and professional apps and system setup mostly did
not (4 of 20).

## What the model gets

With every screenshot, read right after it so that both describe the same moment:

```
Controls of TextEdit — Untitled (press or set_value them by number; menus by path):
e101 button "Bold" [checked] @ (412,88)
e102 text field "Font size" = "12" [focused] @ (350,88)
...
(+40 more controls not listed)
Menus: TextEdit, File, Edit, Format, View, Window, Help
```

| Choice | Why |
|---|---|
| The list goes with the screenshot, it does not replace it | A canvas or a web page shows little to Accessibility |
| Role, label, value, state, centre; no nested tree | One line costs few tokens, and the model needs a target, not a structure |
| Numbers start at 101 and hold for one screenshot | Models counted lines and pressed the control next to the right one; an old number is refused, never guessed |
| At most 150 controls, 60 characters each, 25 rows of a table | A window can hold thousands of rows, and the list is paid for at every step |
| The focused window and up to 4 floating panels of the same app | Freeform's colour panel is a window of its own |
| Only the latest list stays in the history | Old numbers are dead |
| Reading stops at 1.5 s or 4000 elements | An app that does not answer must not stall a step |

## What the model can do

| Action | Effect |
|---|---|
| `press e101` | Accessibility press; a row is selected; a checkbox is read back |
| `set_value e102 "14"` | Sets the value, confirms it as Return would, reads it back |
| `menu Format > Font > Bold` | Chooses a menu item; a wrong title answers with the titles at that level |

The MCP server offers the same as `controls`, `press`, `set_value` and `menu`.

The safety rules are the executor's, as for clicks and keys. A control of the app running myDive or
of a terminal is refused, and in risky mode a button or menu item that deletes, sends or pays asks
first. Nothing here is a way around them.

## Going back to pixels

Clicks, drags and keys are always on offer, and nothing switches mode:

- **Few controls** (fewer than 5 with a label): the list says so and points to the screenshot.
- **No list** (the app does not answer, or it is kept out of the screenshots): the model gets the
  screenshot alone. `menu` still works if the app has a menu bar.
- **A canvas inside a normal app** (Freeform's board): the panels and menus go by name, the drawing by
  drags.

Blender draws its whole interface itself, so the expectation is an empty list. Logic Pro is a native
app, so its menus and part of its controls should be readable, and its tracks area may not be.
**Neither has been checked:** they are not in the test VM.

## The switch

The list is on by default since pull request 32. `mydive run --no-controls` turns it off.

Until this change that flag hid the list but still offered `press`, `set_value` and `menu`, and the
model used `menu`. So the "no list" runs of section 53 were not a pixels-only agent. Now the three
actions leave the prompt and the schema too, and a reply that uses one anyway gets `unknown action`.
With the list on, the prompt is unchanged to the byte, so earlier measurements still hold.

## What it is worth

Three suites, 32 tasks, 3 passes, glm-5.4, the list against pixels alone (section 71):

| | List | Pixels |
|---|---|---|
| Succeeded | 95/96 | 95/96 |
| Clicks and drags aimed at a point | 118 | 534 |
| Steps, all runs | 661 | 767 |
| Steps, hard suite only | 195 | 264 |
| Input tokens | 2173k | 2270k |

It does not make more tasks succeed on these suites, because both arms are at the ceiling. It takes
the model off pixels and tends to save steps on dense interfaces, and it costs some on easy ones. So
it stays on by default. The step difference is a direction (p = 0.05 over all tasks), not proof.

## Open

- **Two costs seen in the runs.** The prompt prefers `press` to typing even for a sum in Calculator,
  and 15 of 52 `menu` actions named a title the model had guessed.
- **The real desktop.** The suites run on a clean VM with Apple's own apps, where the pixel agent was
  already good. What failed in section 47 was Logic Pro, Blender and an iPad as a display. That
  needs runs on those apps with run logs on.
- **Saying what changed.** After `press` the model gets a new screenshot and a whole new list. A short
  "these controls changed" would let it notice a press that did nothing (section 52, axline).
- **Other ways in, for apps with little to read.** AppleScript where an app has a dictionary, and
  files or launch arguments. Both run code, so each needs a design of its own for what is allowed and
  what asks first. Scripts in Blender's own editor have one since section 77: the user's yes, once per
  task.
