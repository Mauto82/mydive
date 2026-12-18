"""Claude through the Messages API and the computer use toolset (computer_toolset_20260801)."""

from __future__ import annotations

import base64
import time

import anthropic

from ..screen import Shot
from ..types import Action, ActionResult, Decision, Usage
from .prompts import CLAUDE_SYSTEM, verify_text

# USD per million tokens: input, output, cache read, cache write (5-minute). Estimates for the
# spike report only; check https://claude.com/pricing before quoting them.
PRICES = {
    "claude-opus-5-5": (4.00, 20.00, 0.20, 5.00),
    "claude-sonnet-5-5": (2.00, 10.00, 0.10, 2.50),
    "claude-haiku-5-5": (0.10, 0.50, 0.01, 0.125),
}

SKIPPED_TEXT = "Not executed: an earlier computer action in this turn failed."

OPEN_APP_TOOL = {
    "name": "open_app",
    "description": "Open a macOS app by name (or bring it to the front if already running) and "
                   "wait until it is the frontmost app. Faster and more reliable than Spotlight.",
    "input_schema": {
        "type": "object",
        "properties": {"name": {"type": "string", "description": "App name, e.g. 'Calculator'"}},
        "required": ["name"],
        "additionalProperties": False,
    },
    "strict": True,
}


CLICK_ELEMENT_TOOL = {
    "name": "click_element",
    "description": "Press a button or click the center of an element from the latest UI element "
                   "list (accessibility tree of the frontmost window), by its id.",
    "input_schema": {
        "type": "object",
        "properties": {"element": {"type": "integer", "description": "Element id, e.g. 12"}},
        "required": ["element"],
        "additionalProperties": False,
    },
    "strict": True,
}

SET_TEXT_TOOL = {
    "name": "set_text",
    "description": "Replace the whole value of a text field from the latest UI element list "
                   "(file names, search and address fields, form fields). Not for adding text to "
                   "a document: click where it goes and type instead.",
    "input_schema": {
        "type": "object",
        "properties": {"element": {"type": "integer"}, "text": {"type": "string"}},
        "required": ["element", "text"],
        "additionalProperties": False,
    },
    "strict": True,
}

HYBRID_NOTE = (
    "Each screenshot comes with a list of the UI elements of the frontmost window (accessibility "
    "tree): check the frontmost app and the focused element before typing, and prefer "
    "click_element / set_text on listed elements over coordinates. Ids are valid only for the "
    "latest list. When an action opens or closes a window, dialog or sheet, the rest of the turn's "
    "actions are not run: put that action last."
)


def _image_block(shot: Shot) -> dict:
    return {
        "type": "image",
        "source": {"type": "base64", "media_type": "image/png", "data": base64.b64encode(shot.png).decode()},
    }


class ClaudeProvider:
    def __init__(self, model: str = "claude-opus-5-5", effort: str = "low", fallbacks: bool = True,
                 hybrid: bool = False):
        self.hybrid = hybrid
        self.model = model
        self.effort = effort
        self.fallbacks = fallbacks
        self.label = f"claude:{model}:{effort}{':hybrid' if hybrid else ''}"
        self.client = anthropic.Anthropic()
        self.messages: list[dict] = []
        self._custom_ids: set[str] = set()  # tool_use ids of our own tools (no toolset_name)
        self.context = ""  # hints / lessons (knowledge.py)

    def cost_usd(self, u: Usage) -> float:
        pi, po, pr, pw = PRICES.get(self.model, PRICES["claude-opus-5-5"])
        return (u.input_tokens * pi + u.output_tokens * po + u.cache_read_tokens * pr
                + u.cache_write_tokens * pw) / 1_000_000

    # --- protocol ---------------------------------------------------------
    def start(self, task: str, shot: Shot) -> Decision:
        # Instruction text before the screenshot improves click accuracy (computer use docs).
        # Sending the first screenshot up front saves one round trip.
        self.messages = [{
            "role": "user",
            "content": [
                *([{"type": "text", "text": self.context}] if self.context else []),
                {"type": "text", "text": f"Task: {task}\n\nCurrent screen ({shot.width}x{shot.height}):"},
                _image_block(shot),
                *self._ax_blocks(shot),
            ],
        }]
        return self._call()

    def step(self, results: list[ActionResult], shot: Shot | None) -> Decision:
        blocks = []
        for i, r in enumerate(results):
            content: list[dict] = []
            if r.image is not None:
                content.append(_image_block(r.image))
                if i == len(results) - 1 and shot is None:
                    content.extend(self._ax_blocks(r.image))
            else:
                content.append({"type": "text", "text": r.text})
            # The toolset lets the client attach a screenshot to the last result of a batch
            # that did not end with one: saves the model a round trip.
            if shot is not None and i == len(results) - 1:
                content.append(_image_block(shot))
                content.extend(self._ax_blocks(shot))
            block = {"type": "tool_result", "tool_use_id": r.action_id, "content": content}
            if r.action_id not in self._custom_ids:
                block["toolset_name"] = "computer"
            if not r.ok:
                block["is_error"] = True
                if r.skipped and r.text != "OK":
                    block["content"] = r.text
                else:
                    block["content"] = (SKIPPED_TEXT if r.action_id not in self._custom_ids
                                        else "Not executed: an earlier action in this turn failed.") if r.skipped else r.text
            blocks.append(block)
        self.messages.append({"role": "user", "content": blocks})
        return self._call()

    def verify(self, task: str, shot: Shot) -> Decision:
        """The model said done (an assistant turn with no tool call): ask it to check every
        requirement against the current screen."""
        self.messages.append({"role": "user", "content": [
            {"type": "text", "text": verify_text(task) + f"\n\nCurrent screen ({shot.width}x{shot.height}):"},
            _image_block(shot),
            *self._ax_blocks(shot),
        ]})
        return self._call()

    def complete_json(self, prompt: str, schema: dict) -> dict | None:
        """One text-only request outside the task conversation (reflection). The prompt asks for
        JSON; the first object in the reply is parsed."""
        import json

        resp = self.client.messages.create(model=self.model, max_tokens=4000,
                                           output_config={"effort": "low"},
                                           messages=[{"role": "user", "content": prompt}])
        text = "".join(b.text for b in resp.content if b.type == "text")
        start = text.find("{")
        try:
            data, _ = json.JSONDecoder().raw_decode(text[start:]) if start >= 0 else (None, 0)
            return data if isinstance(data, dict) else None
        except json.JSONDecodeError:
            return None

    def _ax_blocks(self, shot: Shot) -> list[dict]:
        if not self.hybrid or shot.ax is None:
            return []
        return [{"type": "text", "text": shot.ax.format("pixel")}]

    # --- API --------------------------------------------------------------
    def _call(self) -> Decision:
        kwargs = dict(
            model=self.model,
            max_tokens=16000,
            system=CLAUDE_SYSTEM + (HYBRID_NOTE if self.hybrid else ""),
            tools=[{"type": "computer_toolset_20260801"}, OPEN_APP_TOOL,
                   *([CLICK_ELEMENT_TOOL, SET_TEXT_TOOL] if self.hybrid else [])],
            messages=self.messages,
            output_config={"effort": self.effort},
            # Auto-caching: the conversation grows by a screenshot per turn, the prefix is reused.
            cache_control={"type": "ephemeral"},
        )
        t0 = time.perf_counter()
        if self.fallbacks:
            resp = self.client.beta.messages.create(
                betas=["server-side-fallback-2026-07-01"], fallbacks="default", **kwargs
            )
        else:
            resp = self.client.messages.create(**kwargs)
        model_ms = (time.perf_counter() - t0) * 1000

        # Pass the content back unchanged: thinking blocks must survive across turns.
        self.messages.append({"role": "assistant", "content": resp.content})

        u = resp.usage
        usage = Usage(
            input_tokens=u.input_tokens or 0,
            output_tokens=u.output_tokens or 0,
            cache_read_tokens=getattr(u, "cache_read_input_tokens", 0) or 0,
            cache_write_tokens=getattr(u, "cache_creation_input_tokens", 0) or 0,
        )

        if resp.stop_reason == "refusal":
            details = getattr(resp, "stop_details", None)
            cat = getattr(details, "category", None) if details else None
            return Decision([], True, f"Refused ({cat})", model_ms, usage, note="refusal")

        actions, texts = [], []
        for b in resp.content:
            if b.type == "tool_use" and getattr(b, "toolset_name", None) == "computer":
                actions.append(Action(b.id, b.name, dict(b.input or {})))
            elif b.type == "tool_use" and b.name in ("open_app", "click_element", "set_text"):
                self._custom_ids.add(b.id)
                actions.append(Action(b.id, b.name, dict(b.input or {})))
            elif b.type == "text" and b.text.strip():
                texts.append(b.text.strip())
        done = not actions
        note = str(resp.stop_reason)
        if resp.stop_reason == "max_tokens":
            done, note = True, "max_tokens"
        return Decision(actions, done, " ".join(texts), model_ms, usage, note=note)
