from __future__ import annotations

from dataclasses import dataclass, field
from typing import TYPE_CHECKING, Protocol

# Not at run time: the eval of the Rust agent needs none of what screen.py imports.
if TYPE_CHECKING:
    from .screen import Shot

# The action vocabulary is the member list of Claude's computer_toolset_20260801.
# The Ollama provider asks local models for the same names, so one executor serves both.
MEMBERS = (
    "screenshot", "zoom", "left_click", "right_click", "middle_click", "double_click",
    "triple_click", "left_click_drag", "mouse_move", "left_mouse_down", "left_mouse_up",
    "cursor_position", "scroll", "type", "key", "hold_key", "wait",
)


@dataclass
class Action:
    id: str
    name: str
    params: dict


@dataclass
class ActionResult:
    action_id: str
    ok: bool = True
    text: str = "OK"
    image: Shot | None = None
    skipped: bool = False


@dataclass
class Usage:
    input_tokens: int = 0
    output_tokens: int = 0
    cache_read_tokens: int = 0
    cache_write_tokens: int = 0

    def add(self, other: "Usage") -> None:
        self.input_tokens += other.input_tokens
        self.output_tokens += other.output_tokens
        self.cache_read_tokens += other.cache_read_tokens
        self.cache_write_tokens += other.cache_write_tokens


@dataclass
class Decision:
    actions: list[Action]
    done: bool
    message: str
    model_ms: float
    usage: Usage = field(default_factory=Usage)
    note: str = ""  # e.g. stop_reason, refusal category, parse error
    timing: dict = field(default_factory=dict)  # provider breakdown, e.g. Ollama load/prompt/eval ms
    retries: int = 0  # extra requests the provider made for this decision (e.g. invalid JSON)


class Provider(Protocol):
    label: str

    def start(self, task: str, shot: Shot) -> Decision: ...

    def step(self, results: list[ActionResult], shot: Shot | None) -> Decision: ...

    def verify(self, task: str, shot: Shot) -> Decision: ...

    def cost_usd(self, usage: Usage) -> float: ...
