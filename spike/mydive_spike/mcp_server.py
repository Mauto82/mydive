"""mydive as an MCP server (stdio): lets Claude Code, Claude desktop or any MCP client drive
this Mac.

Two ways to use it, both on by default:
- eyes and hands: screenshot / elements / click / type_text / press_key ... The client's own
  model decides every step; mydive only perceives and acts.
- delegate: do_task("...") runs mydive's own agent loop with the configured provider (Ollama
  or Claude) and returns when the task is done. Cheaper for the client, which sees one call.

Coordinates are in screenshot space (the image the client last received), as in the agent.
Every call runs the same safety checks as the agent: the host app guard, risky-key
confirmation (off by default here: MCP clients ask the user before each tool call) and the
takeover check (moving the mouse while an action runs aborts it).

stdout is the protocol channel: everything the spike prints goes to stderr instead.
"""

from __future__ import annotations

import contextlib
import functools
import sys
import threading
import time
from datetime import datetime
from typing import Literal

from mcp.server.mcpserver import Image, MCPServer
from mcp.server.mcpserver.exceptions import ToolError

from .executor import Executor
from .screen import Screen, Shot
from .types import Action

INSTRUCTIONS = """Controls the Mac this server runs on (ideally a throwaway VM).
Start with `screenshot` (or `elements` for a cheaper text-only view of the frontmost window).
All x/y coordinates are pixels of the latest screenshot. Prefer keyboard shortcuts and
`open_app`; use `click_element` / `set_text` with ids from the latest element list when the
element you need is listed. After an action that opens a window or dialog, look again before
typing. For a whole task you do not need to supervise step by step, call `do_task`."""


def _quiet(fn):
    """Run one tool at a time, with stdout redirected to stderr."""

    @functools.wraps(fn)
    def wrapper(*a, **kw):
        with _LOCK, contextlib.redirect_stdout(sys.stderr):
            try:
                return fn(*a, **kw)
            except ToolError:
                raise
            except Exception as e:  # the client's model needs the reason to recover
                raise ToolError(f"{type(e).__name__}: {e}") from e

    return wrapper


_LOCK = threading.Lock()


def build_server(args) -> MCPServer:
    screen = Screen(max_long_edge=args.width, ax_mode=False)
    executor = Executor(screen, confirm=args.confirm, settle_s=args.settle, takeover=args.takeover,
                        allow_terminal=args.allow_terminal)
    after = args.screenshot_after
    hybrid = args.perception == "hybrid"
    mcp = MCPServer("mydive", instructions=INSTRUCTIONS, version="0.0.1")
    counter = iter(range(1, 1 << 30))

    def status() -> str:
        from . import ax

        fa = ax.front_app()
        sig = ax.window_signature()
        app = fa[1] if fa else "?"
        win = sig[1] if sig and sig[1] else "(no focused window)"
        sheets = f", {sig[2]} sheet(s) open" if sig and sig[2] else ""
        return f"Frontmost: {app} | {win}{sheets}"

    def snapshot_text() -> str:
        from . import ax

        snap = ax.snapshot((screen.logical_w, screen.logical_h))
        if snap is None:
            screen.last_ax = None
            return "No accessibility element list (no frontmost window found)."
        snap.to_model, snap.model_size = screen.to_model, (screen.model_w, screen.model_h)
        screen.last_ax = snap
        return snap.format("pixel")

    def shot_result(shot: Shot, text: str) -> list:
        return [Image(data=shot.png, format="png"), text]

    def act(action_name: str, **params) -> list | str:
        executor.start_batch()  # mouse moves between calls are the user's, not a takeover
        res = executor.execute(Action(f"mcp{next(counter)}", action_name, params))
        text = res.text
        if res.image is not None:
            return shot_result(res.image, text)
        if after:
            time.sleep(executor.settle_s)
            shot = screen.capture()
            extra = "\n" + snapshot_text() if hybrid else ""
            return shot_result(shot, f"{text}\n{status()}{extra}")
        return f"{text}\n{status()}"

    @mcp.tool(structured_output=False)
    @_quiet
    def screenshot() -> list:
        """Capture the screen. Returns the image and its size; with hybrid perception also the
        accessibility element list of the frontmost window."""
        time.sleep(executor.settle_s)
        shot = screen.capture()
        text = f"Screen {shot.width}x{shot.height} (use these pixel coordinates). {status()}"
        if hybrid:
            text += "\n" + snapshot_text()
        return shot_result(shot, text)

    @mcp.tool(structured_output=False)
    @_quiet
    def elements() -> str:
        """Text-only view of the frontmost window: app, window title, focused element and its
        buttons, fields, rows and links, each with an id and a center point in screenshot
        pixels. Much cheaper than a screenshot. Ids are valid until the next elements or
        screenshot call."""
        return snapshot_text()

    @mcp.tool(structured_output=False)
    @_quiet
    def zoom(x0: int, y0: int, x1: int, y1: int) -> list:
        """Full-resolution view of a screenshot region, to read small text."""
        return act("zoom", region=[x0, y0, x1, y1])

    @mcp.tool(structured_output=False)
    @_quiet
    def click(x: int, y: int, button: Literal["left", "right", "middle"] = "left",
              clicks: Literal[1, 2, 3] = 1, modifiers: str | None = None) -> list | str:
        """Click at screenshot pixel (x, y). clicks=2 double-clicks, 3 triple-clicks (selects a
        line). modifiers: e.g. "cmd" or "shift+cmd", held during the click."""
        if button == "left":
            name = {1: "left_click", 2: "double_click", 3: "triple_click"}[clicks]
        else:
            name = f"{button}_click"
        params = {"coordinate": [x, y]}
        if modifiers:
            params["text"] = modifiers
        return act(name, **params)

    @mcp.tool(structured_output=False)
    @_quiet
    def drag(from_x: int, from_y: int, to_x: int, to_y: int) -> list | str:
        """Press the left button at (from_x, from_y), move to (to_x, to_y), release."""
        return act("left_click_drag", start_coordinate=[from_x, from_y], coordinate=[to_x, to_y])

    @mcp.tool(structured_output=False)
    @_quiet
    def scroll(x: int, y: int, direction: Literal["up", "down", "left", "right"], amount: int = 3) -> list | str:
        """Scroll at (x, y) by `amount` wheel clicks."""
        return act("scroll", coordinate=[x, y], scroll_direction=direction, scroll_amount=amount)

    @mcp.tool(structured_output=False)
    @_quiet
    def type_text(text: str) -> list | str:
        """Type text into the focused field of the frontmost app. Check what is focused first:
        keystrokes go wherever the focus is."""
        return act("type", text=text)

    @mcp.tool(structured_output=False)
    @_quiet
    def press_key(keys: str, repeat: int = 1) -> list | str:
        """Press a key or a combination, xdotool style: "Return", "Escape", "cmd+s",
        "cmd+shift+g", "Down". Shortcuts that open a window (cmd+o, cmd+s, cmd+n) need a look
        at the screen before the next keystroke."""
        return act("key", text=keys, repeat=repeat)

    @mcp.tool(structured_output=False)
    @_quiet
    def open_app(name: str) -> list | str:
        """Launch or bring to the front an app by name (e.g. "TextEdit", "Safari")."""
        return act("open_app", name=name)

    @mcp.tool(structured_output=False)
    @_quiet
    def click_element(element: int) -> list | str:
        """Press the element with this id from the latest element list (AXPress, else a click
        at its center)."""
        return act("click_element", element=element)

    @mcp.tool(structured_output=False)
    @_quiet
    def set_text(element: int, text: str) -> list | str:
        """Replace the whole value of a text field from the latest element list. Not for
        adding text to a document: use type_text for that."""
        return act("set_text", element=element, text=text)

    @mcp.tool(structured_output=False)
    @_quiet
    def wait(seconds: float = 1.0) -> list | str:
        """Wait (max 10 s), e.g. for a page to load."""
        return act("wait", duration=seconds)

    if args.provider != "none":
        from .agent import run_task
        from .cli import RUNS, build, slug

        provider_holder: dict = {}

        @mcp.tool(structured_output=False)
        @_quiet
        def do_task(task: str, max_steps: int = 30) -> str:
            """Hand a whole task to mydive's own agent (model set when the server started) and
            wait until it finishes. Returns the outcome and the agent's final message. Use it
            for tasks you do not need to watch step by step."""
            if "p" not in provider_holder:
                provider_holder["p"] = build(args)[2]
            provider = provider_holder["p"]
            agent_screen = Screen(max_long_edge=args.width, ax_mode=hybrid)
            agent_exec = Executor(agent_screen, confirm=args.confirm, settle_s=args.settle, takeover=args.takeover,
                                   allow_terminal=args.allow_terminal)
            log_dir = RUNS / f"{datetime.now():%Y%m%d-%H%M%S}-mcp-{slug(task)}"
            from .cli import learn_after, prepare_knowledge

            context, apps, store = prepare_knowledge(args, task)
            res = run_task(task, provider, agent_screen, agent_exec, max_steps, log_dir, verify=args.verify,
                           context=context)
            learn_after(args, provider, store, res, apps)
            return (f"{res.status}: {res.message}\n"
                    f"steps {res.steps}, actions {res.actions}, {res.wall_s:.0f} s, model {provider.label}\n"
                    f"{status()}")

    return mcp


def serve(args) -> int:
    print(f"mydive MCP server on stdio (perception {args.perception}, delegate {args.provider}, "
          f"screenshot after actions: {args.screenshot_after})", file=sys.stderr)
    build_server(args).run("stdio")
    return 0
