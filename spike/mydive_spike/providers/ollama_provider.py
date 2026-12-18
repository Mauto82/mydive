"""Local (or Ollama cloud) vision models. No native computer-use tool here: the model answers
with JSON constrained by a schema (Ollama structured outputs), using the same action names as
Claude's toolset so the executor is shared."""

from __future__ import annotations

import json
import time

import ollama

from ..screen import Shot
from ..types import Action, ActionResult, Decision, Usage
from .prompts import COMMON_RULES, verify_text

ACTION_NAMES = [
    "open_app", "left_click", "right_click", "double_click", "triple_click", "left_click_drag",
    "mouse_move", "scroll", "type", "key", "wait", "zoom",
]
ELEMENT_ACTIONS = ["click_element", "set_text"]

JSON_RETRIES = 2  # extra requests when a reply is not valid JSON
JSON_FIX = ("Your last reply was not valid JSON ({error}). Reply again with exactly one JSON object "
            "that matches the schema. Inside strings, escape double quotes as \\\" or use single "
            "quotes.")

def _schema(hybrid: bool) -> dict:
    s = json.loads(json.dumps(SCHEMA))
    item = s["properties"]["actions"]["items"]["properties"]
    if hybrid:
        item["name"]["enum"] = ACTION_NAMES + ELEMENT_ACTIONS
        item["element"] = {"type": "integer"}
    return s


SCHEMA = {
    "type": "object",
    "properties": {
        "observation": {"type": "string"},
        "actions": {
            "type": "array",
            "items": {
                "type": "object",
                "properties": {
                    "name": {"type": "string", "enum": ACTION_NAMES},
                    "coordinate": {"type": "array", "items": {"type": "integer"}},
                    "start_coordinate": {"type": "array", "items": {"type": "integer"}},
                    "region": {"type": "array", "items": {"type": "integer"}},
                    "text": {"type": "string"},
                    "app": {"type": "string"},
                    "scroll_direction": {"type": "string", "enum": ["up", "down", "left", "right"]},
                    "scroll_amount": {"type": "integer"},
                    "duration": {"type": "number"},
                },
                "required": ["name"],
            },
        },
        "done": {"type": "boolean"},
        "message": {"type": "string"},
    },
    "required": ["observation", "actions", "done", "message"],
}


HYBRID_RULES = """
Every screen also comes with a list of the UI elements of the frontmost window, read from the \
accessibility tree: the frontmost app and window, the focused element, then one line per element \
with an [id]. Use it:
- Check which app, window and field are active before typing: keystrokes go to the focused element.
- Prefer acting on elements over coordinates when the target is listed:
  {"name": "click_element", "element": 12} presses a button or clicks the element's center;
  {"name": "set_text", "element": 7, "text": "new-name.txt"} replaces the whole value of a text \
field (file names, search and address fields, form fields). Do not use set_text on a document's \
text area unless you mean to replace the whole document; to add text, click where it goes and type.
- Ids are valid only for the latest list.
- When an action opens or closes a window, dialog or sheet (cmd+n, cmd+o, cmd+s, open_app...), \
the rest of the batch is not run: put that action last and plan the next steps on the new screen.
- In a Save dialog: set_text on the name field ("Save As"), then click_element on the Save button.
- The list may be truncated; anything not listed is still visible in the screenshot.
"""


def _system(coords: str, w: int, h: int, hybrid: bool = False) -> str:
    if coords == "norm1000":
        space = "Coordinates are normalized: x and y from 0 to 1000 across the screenshot."
    else:
        space = f"Coordinates are pixels of the screenshot: x from 0 to {w - 1}, y from 0 to {h - 1}."
    return COMMON_RULES + f"""
You see one screenshot per turn and answer ONLY with JSON:
{{"observation": "<one sentence: what the screen shows and whether the last step worked>",
  "actions": [<0 to 5 actions>], "done": <true when the task is complete>,
  "message": "<when done: the answer or a one-sentence summary; else empty>"}}

Actions (only these fields):
- {{"name": "open_app", "app": "Calculator"}} (opens the app or brings it to the front)
- {{"name": "left_click" | "right_click" | "double_click" | "triple_click", "coordinate": [x, y]}}
- {{"name": "left_click_drag", "start_coordinate": [x, y], "coordinate": [x, y]}}
- {{"name": "mouse_move", "coordinate": [x, y]}}
- {{"name": "scroll", "coordinate": [x, y], "scroll_direction": "up|down|left|right", "scroll_amount": 3}}
- {{"name": "type", "text": "literal text"}}
- {{"name": "key", "text": "Return" | "cmd+space" | "cmd+s" | "Escape" | "Tab" ...}}
- {{"name": "wait", "duration": 1}}
- {{"name": "zoom", "region": [x0, y0, x1, y1]}} (returns a close-up of that area next turn)
{space}
After your actions run you get a new screenshot. Click the center of the element you target.
""" + (HYBRID_RULES if hybrid else "")


class OllamaProvider:
    def __init__(self, model: str = "gemma4:12b-it-qat", coords: str = "pixel",
                 think: bool = False, num_ctx: int = 16384, host: str | None = None,
                 hybrid: bool = False):
        assert coords in ("pixel", "norm1000")
        self.hybrid = hybrid
        self._ax_msgs: list[tuple[int, str]] = []  # (message index, text without the element list)
        self.model = model
        self.coords = coords
        self.think = think
        self.num_ctx = num_ctx
        self.label = f"ollama:{model}:{coords}{':think' if think else ''}{':hybrid' if hybrid else ''}"
        self.client = ollama.Client(host=host) if host else ollama.Client()
        self.messages: list[dict] = []
        self._w = self._h = 0
        self._n = 0
        self.context = ""  # hints / lessons (knowledge.py)

    def cost_usd(self, usage: Usage) -> float:
        return 0.0

    def start(self, task: str, shot: Shot) -> Decision:
        self._w, self._h = shot.width, shot.height
        self._ax_msgs = []
        self.messages = [{"role": "system", "content": _system(self.coords, shot.width, shot.height, self.hybrid)}]
        ctx = f"{self.context}\n\n" if self.context else ""
        self._add_user(f"{ctx}Task: {task}\nCurrent screen:", shot)
        return self._call()

    def _add_user(self, text: str, shot: Shot | None) -> None:
        # Small context windows: keep only the latest image and the latest element list.
        for m in self.messages:
            m.pop("images", None)
        for idx, base in self._ax_msgs:
            self.messages[idx]["content"] = base + "\n(element list omitted: superseded)"
        self._ax_msgs = []
        msg = {"role": "user", "content": text}
        if shot is not None:
            msg["images"] = [shot.png]
            if self.hybrid and shot.ax is not None:
                msg["content"] = text + "\n" + shot.ax.format(self.coords)
                self._ax_msgs.append((len(self.messages), text))
        self.messages.append(msg)

    def step(self, results: list[ActionResult], shot: Shot | None) -> Decision:
        lines, image = [], shot
        for r in results:
            if r.skipped:
                reason = r.text if r.text != "OK" else "not executed (earlier action failed)"
                lines.append(f"- {r.action_id}: {reason}")
            elif not r.ok:
                lines.append(f"- {r.action_id}: ERROR {r.text}")
            elif r.image is not None:
                lines.append(f"- {r.action_id}: image attached")
                image = r.image if shot is None else shot
            else:
                lines.append(f"- {r.action_id}: {r.text}")
        self._add_user("Results:\n" + "\n".join(lines) + "\nCurrent screen:", image)
        return self._call()

    def verify(self, task: str, shot: Shot) -> Decision:
        """The model said done: show it the current screen and ask it to check every requirement."""
        self._add_user(verify_text(task) + "\nCurrent screen:", shot)
        return self._call()

    def complete_json(self, prompt: str, schema: dict) -> dict | None:
        """One text-only request outside the task conversation (reflection)."""
        resp = self.client.chat(model=self.model, messages=[{"role": "user", "content": prompt}],
                                format=schema, think=self.think,
                                options={"temperature": 0, "num_ctx": self.num_ctx})
        try:
            data, _ = json.JSONDecoder().raw_decode((resp.message.content or "").strip())
            return data if isinstance(data, dict) else None
        except json.JSONDecodeError:
            return None

    def _scale(self, c):
        if c is None or self.coords == "pixel":
            return c
        return [round(c[0] * self._w / 1000), round(c[1] * self._h / 1000)]

    def _call(self, attempt: int = 0) -> Decision:
        t0 = time.perf_counter()
        resp = self.client.chat(
            model=self.model,
            messages=self.messages,
            format=_schema(self.hybrid),
            think=self.think,
            # Temperature 0 repeats the same broken reply; the last retry samples a little.
            options={"temperature": 0.3 if attempt >= 2 else 0, "num_ctx": self.num_ctx},
        )
        model_ms = (time.perf_counter() - t0) * 1000
        content = resp.message.content or ""
        self.messages.append({"role": "assistant", "content": content})
        usage = Usage(input_tokens=resp.prompt_eval_count or 0, output_tokens=resp.eval_count or 0)
        ns = lambda v: round((v or 0) / 1e6)
        timing = {"load_ms": ns(resp.load_duration), "prompt_ms": ns(resp.prompt_eval_duration),
                  "gen_ms": ns(resp.eval_duration)}

        try:
            # raw_decode tolerates trailing text after the object (cloud models sometimes add it).
            data, _ = json.JSONDecoder().raw_decode(content.strip())
            if not isinstance(data, dict):
                raise json.JSONDecodeError("not an object", content, 0)
        except json.JSONDecodeError as e:
            if attempt < JSON_RETRIES:
                if attempt == 0:
                    # First retry: show the model its mistake (keep the bad reply in the history).
                    self.messages.append({"role": "user", "content": JSON_FIX.format(error=e)})
                else:
                    # Second retry: drop the bad replies and the correction, sample again.
                    del self.messages[-3:]
                again = self._call(attempt + 1)
                again.model_ms += model_ms
                again.usage.add(usage)
                again.retries += 1
                return again
            return Decision([], True, f"invalid JSON from model: {e}; reply was: {content[:400]!r}",
                            model_ms, usage, note="parse_error", timing=timing)

        actions = []
        for raw in (data.get("actions") or [])[:5]:
            name = raw.get("name")
            params = {k: v for k, v in raw.items() if k != "name" and v not in (None, "", [])}
            if name == "open_app":
                params = {"name": params.get("app") or params.get("text", "")}
            for key in ("coordinate", "start_coordinate"):
                if key in params:
                    params[key] = self._scale(params[key])
            if "region" in params and self.coords == "norm1000":
                r = params["region"]
                params["region"] = self._scale(r[:2]) + self._scale(r[2:])
            self._n += 1
            actions.append(Action(f"a{self._n}", name, params))

        done = bool(data.get("done")) and not actions
        message = data.get("message") or data.get("observation") or ""
        if data.get("done") and actions:
            # Model claimed done but also acted: run the actions, ask again.
            done = False
        return Decision(actions, done, message, model_ms, usage, note=data.get("observation", ""),
                        timing=timing)
