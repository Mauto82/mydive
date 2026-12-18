"""Runs toolset actions on the real desktop with pyautogui (model-space coordinates in)."""

from __future__ import annotations

import math
import re
import subprocess
import time

import pyautogui

from .screen import Screen
from .types import Action, ActionResult

pyautogui.FAILSAFE = True  # slam the mouse into a screen corner to abort
pyautogui.PAUSE = 0.02

SCROLL_LINES_PER_CLICK = 3
MAX_WAIT_S = 10.0
TAKEOVER_PX = 15

KEY_ALIASES = {
    "return": "enter", "enter": "enter", "kp_enter": "enter",
    "escape": "esc", "esc": "esc",
    "backspace": "backspace", "delete": "delete", "del": "delete",
    "tab": "tab", "space": "space", "spacebar": "space",
    "up": "up", "down": "down", "left": "left", "right": "right",
    "home": "home", "end": "end",
    "page_up": "pageup", "pageup": "pageup", "prior": "pageup",
    "page_down": "pagedown", "pagedown": "pagedown", "next": "pagedown",
    "super": "command", "cmd": "command", "command": "command", "meta": "command", "win": "command",
    "ctrl": "ctrl", "control": "ctrl",
    "alt": "option", "option": "option", "opt": "option",
    "shift": "shift", "fn": "fn", "capslock": "capslock", "caps_lock": "capslock",
    "minus": "-", "plus": "+", "equal": "=", "comma": ",", "period": ".", "slash": "/",
}

# Combos that need a human yes in --confirm risky mode.
RISKY_COMBOS = {
    frozenset({"command", "q"}),
    frozenset({"command", "shift", "q"}),
    frozenset({"command", "ctrl", "q"}),
    frozenset({"command", "option", "esc"}),
    frozenset({"command", "backspace"}),
    frozenset({"command", "delete"}),
    frozenset({"command", "shift", "backspace"}),
    frozenset({"command", "shift", "delete"}),
    frozenset({"command", "option", "backspace"}),
}


# Terminal apps: typing there runs shell commands, which no GUI task needs. Blocked unless
# --allow-terminal (the model escalated to `mv` in Terminal when Finder got hard, and stored
# that as a lesson).
TERMINAL_APPS = {"terminal.app", "iterm.app", "iterm2.app", "warp.app", "ghostty.app", "kitty.app",
                 "alacritty.app", "wezterm.app", "hyper.app", "tabby.app", "rio.app"}
TERMINAL_BLOCKED = ("Blocked: mydive does not open or type into terminal apps. Do the task with the "
                    "apps it names, through their own windows and menus.")


class GuardBlocked(Exception):
    """Typing into mydive's own host app (the terminal or IDE running it) is refused."""


def host_bundles() -> set[str]:
    """Every .app bundle in our parent process chain: the terminal/IDE that launched us."""
    import os

    bundles, pid = set(), os.getpid()
    while pid > 1:
        out = subprocess.run(["ps", "-o", "ppid=,comm=", "-p", str(pid)], capture_output=True, text=True).stdout.strip()
        if not out:
            break
        ppid, comm = out.split(None, 1)
        if ".app/" in comm:
            bundles.add(comm.split(".app/")[0] + ".app")
        pid = int(ppid)
    return bundles


def front_bundle() -> str | None:
    """Bundle of the frontmost normal (layer 0) window. Panels such as Spotlight are above
    layer 0, so with Spotlight open this still names the app underneath."""
    try:
        import Quartz
        from AppKit import NSRunningApplication
    except ImportError:
        return None
    opts = Quartz.kCGWindowListOptionOnScreenOnly | Quartz.kCGWindowListExcludeDesktopElements
    for w in Quartz.CGWindowListCopyWindowInfo(opts, Quartz.kCGNullWindowID) or []:
        if w.get("kCGWindowLayer") == 0:
            app = NSRunningApplication.runningApplicationWithProcessIdentifier_(w["kCGWindowOwnerPID"])
            url = app.bundleURL() if app else None
            return url.path() if url else None
    return None


def _app_path(name: str) -> str | None:
    """Bundle path `open -a name` resolves to, or None when it cannot be told."""
    try:
        from AppKit import NSWorkspace
    except ImportError:
        return None
    path = NSWorkspace.sharedWorkspace().fullPathForApplication_(name)
    return str(path).rstrip("/") if path else None


class UserTakeover(Exception):
    """The user moved the mouse while the agent was running."""


class Denied(Exception):
    """The user refused a confirmation."""


def parse_combo(text: str) -> list[str]:
    parts = [p for p in re.split(r"\+(?!$)", text.strip()) if p]
    keys = []
    for p in parts:
        low = p.lower()
        if low in KEY_ALIASES:
            keys.append(KEY_ALIASES[low])
        elif re.fullmatch(r"f\d{1,2}", low):
            keys.append(low)
        elif len(p) == 1:
            keys.append(low)
        else:
            raise ValueError(f"unknown key: {p!r}")
    return keys


class Executor:
    def __init__(self, screen: Screen, confirm: str = "risky", settle_s: float = 0.4,
                 takeover: str = "batch", allow_terminal: bool = False):
        assert confirm in ("none", "risky", "all")
        assert takeover in ("batch", "strict", "off")
        self.screen = screen
        self.confirm = confirm
        self.takeover = takeover
        self.allow_terminal = allow_terminal
        self.hosts = host_bundles()
        self.settle_s = settle_s
        self._expected_pos = pyautogui.position()

    # --- safety -----------------------------------------------------------
    def start_batch(self) -> float:
        """Called when the model's answer arrives. In batch mode, mouse moves made while the
        model was thinking are forgiven: returns how far the mouse moved, then re-anchors."""
        x, y = pyautogui.position()
        moved = math.hypot(x - self._expected_pos[0], y - self._expected_pos[1])
        if self.takeover != "strict":
            self._expected_pos = (x, y)
        return moved

    def check_takeover(self) -> None:
        if self.takeover == "off":
            return
        x, y = pyautogui.position()
        ex, ey = self._expected_pos
        if math.hypot(x - ex, y - ey) > TAKEOVER_PX:
            raise UserTakeover(f"mouse moved by user ({ex},{ey}) -> ({x},{y})")

    def _remember_pos(self) -> None:
        self._expected_pos = pyautogui.position()

    def needs_confirmation(self, a: Action) -> bool:
        if self.confirm == "all":
            return a.name not in ("screenshot", "zoom", "cursor_position", "wait")
        if self.confirm == "none":
            return False
        if a.name in ("key", "hold_key"):
            try:
                return frozenset(parse_combo(a.params.get("text", ""))) in RISKY_COMBOS
            except ValueError:
                return True
        return False

    def ask(self, a: Action) -> None:
        """Native dialog: works whatever app has focus. Raises Denied on refusal."""
        desc = f"{a.name} {a.params}".replace('"', "'")[:300]
        script = (
            f'display dialog "mydive wants to run:\\n\\n{desc}" with title "mydive spike" '
            'buttons {"Deny", "Allow"} default button "Deny" giving up after 60'
        )
        out = subprocess.run(["osascript", "-e", script], capture_output=True, text=True)
        if "button returned:Allow" not in out.stdout:
            raise Denied(f"user denied: {desc}")

    # --- execution --------------------------------------------------------
    def _terminal(self, bundle: str | None) -> bool:
        return (not self.allow_terminal and bool(bundle)
                and bundle.rstrip("/").rsplit("/", 1)[-1].lower() in TERMINAL_APPS)

    def guard_host(self, a: Action) -> None:
        """Refuse keystrokes that would land in the app running mydive (a stray Return there
        sends a chat message or runs a shell command). Only cmd shortcuts without Return pass,
        so the agent can still cmd+tab away; open_app is the reliable way out."""
        if a.name == "open_app":
            target = _app_path(a.params.get("name", "")) or (a.params.get("name", "") + ".app")
            if self._terminal(target):
                raise GuardBlocked(TERMINAL_BLOCKED)
            return
        if a.name in ("click_element", "set_text"):
            from . import ax

            el = self._element(a)
            bundle = ax.bundle_of_pid(ax.element_pid(el))
            if a.name == "set_text" and self._terminal(bundle):
                raise GuardBlocked(TERMINAL_BLOCKED)
            if not bundle or bundle in self.hosts:
                raise GuardBlocked(
                    f"Blocked: element [{el.id}] belongs to {bundle.rsplit('/', 1)[-1] or 'an unknown app'}, "
                    "the app running mydive. Use open_app to bring the target app to the front.")
            return
        if a.name not in ("type", "key", "hold_key"):
            return
        keys = parse_combo(a.params.get("text", "")) if a.name != "type" else []
        front = front_bundle()
        if self._terminal(front) and not ("command" in keys and "enter" not in keys and "v" not in keys):
            raise GuardBlocked(TERMINAL_BLOCKED)
        if "command" in keys and "enter" not in keys:
            return
        if front is None or front in self.hosts:
            who = front.rsplit("/", 1)[-1] if front else "an unknown app"
            raise GuardBlocked(
                f"Blocked: the frontmost window belongs to {who}, the app running mydive. "
                "Use open_app to bring the target app to the front, then take a screenshot.")

    def execute(self, a: Action) -> ActionResult:
        self.check_takeover()
        self.guard_host(a)
        if self.needs_confirmation(a):
            self.ask(a)
        try:
            res = self._dispatch(a)
        finally:
            self._remember_pos()
        return res

    def _element(self, a: Action):
        snap = self.screen.last_ax
        if snap is None:
            raise ValueError("no element list available: use coordinates")
        return snap.get(int(a.params["element"]))

    def _xy(self, p: dict, key: str = "coordinate") -> tuple[int, int] | None:
        c = p.get(key)
        if c is None:
            return None
        return self.screen.to_logical(c[0], c[1])

    def _with_modifiers(self, p: dict, fn) -> None:
        mods = parse_combo(p["text"]) if p.get("text") else []
        for m in mods:
            pyautogui.keyDown(m)
        try:
            fn()
        finally:
            for m in reversed(mods):
                pyautogui.keyUp(m)

    def _dispatch(self, a: Action) -> ActionResult:
        p, n = a.params, a.name
        ok = ActionResult(a.id)

        if n == "screenshot":
            time.sleep(self.settle_s)
            return ActionResult(a.id, image=self.screen.capture())
        if n == "zoom":
            time.sleep(self.settle_s)
            return ActionResult(a.id, image=self.screen.zoom(p["region"]))

        if n in ("left_click", "right_click", "middle_click", "double_click", "triple_click"):
            xy = self._xy(p)
            button = {"right_click": "right", "middle_click": "middle"}.get(n, "left")
            clicks = {"double_click": 2, "triple_click": 3}.get(n, 1)

            def click():
                if xy:
                    pyautogui.moveTo(*xy)
                pyautogui.click(button=button, clicks=clicks, interval=0.05)

            self._with_modifiers(p, click)
            return ok

        if n == "left_click_drag":
            start, end = self._xy(p, "start_coordinate"), self._xy(p)

            def drag():
                pyautogui.moveTo(*start)
                pyautogui.mouseDown()
                pyautogui.moveTo(*end, duration=0.3)
                pyautogui.mouseUp()

            self._with_modifiers(p, drag)
            return ok

        if n == "mouse_move":
            pyautogui.moveTo(*self._xy(p))
            return ok
        if n == "left_mouse_down":
            pyautogui.mouseDown()
            return ok
        if n == "left_mouse_up":
            pyautogui.mouseUp()
            return ok
        if n == "cursor_position":
            x, y = self.screen.to_model(*pyautogui.position())
            return ActionResult(a.id, text=f"[{x}, {y}]")

        if n == "scroll":
            xy = self._xy(p)
            amount = int(p.get("scroll_amount", 3)) * SCROLL_LINES_PER_CLICK
            direction = p["scroll_direction"]

            def scroll():
                if xy:
                    pyautogui.moveTo(*xy)
                if direction == "up":
                    pyautogui.scroll(amount)
                elif direction == "down":
                    pyautogui.scroll(-amount)
                elif direction == "left":
                    pyautogui.hscroll(-amount)
                else:
                    pyautogui.hscroll(amount)

            self._with_modifiers(p, scroll)
            return ok

        if n == "open_app":
            return self._open_app(a.id, p["name"])
        if n == "click_element":
            from . import ax

            el = self._element(a)
            if ax.press(el):
                return ActionResult(a.id, text=f"pressed [{el.id}] {el.role} \"{el.label}\"")
            pyautogui.click(*[round(v) for v in el.center])
            return ActionResult(a.id, text=f"clicked the center of [{el.id}] {el.role} \"{el.label}\"")
        if n == "set_text":
            from . import ax

            el = self._element(a)
            if ax.set_value(el, p["text"]):
                return ActionResult(a.id, text=f"set the value of [{el.id}] {el.role} \"{el.label}\"")
            # Not settable through Accessibility: focus it, select all, type.
            pyautogui.click(*[round(v) for v in el.center])
            pyautogui.hotkey("command", "a", interval=0.02)
            self._type(p["text"])
            return ActionResult(a.id, text=f"typed into [{el.id}] {el.role} \"{el.label}\" (clicked, selected all, typed)")
        if n == "type":
            self._type(p["text"])
            return ok
        if n == "key":
            keys = parse_combo(p["text"])
            copying = keys in (["command", "c"], ["command", "x"])
            base = _window_signature() if "command" in keys and any(k in WINDOW_KEYS for k in keys) else None
            before = _clipboard_count() if copying else None
            for _ in range(int(p.get("repeat", 1))):
                press_combo(keys)
            if copying:
                return ActionResult(a.id, text=_clipboard_report(before))
            if "command" in keys and any(k in WINDOW_KEYS for k in keys):
                return ActionResult(a.id, text=_await_window(base))
            return ok
        if n == "hold_key":
            keys = parse_combo(p["text"])
            for k in keys:
                pyautogui.keyDown(k)
            time.sleep(min(float(p.get("duration", 1)), MAX_WAIT_S))
            for k in reversed(keys):
                pyautogui.keyUp(k)
            return ok
        if n == "wait":
            time.sleep(min(float(p.get("duration", 1)), MAX_WAIT_S))
            return ok

        raise ValueError(f"unsupported action: {n}")

    def _open_app(self, action_id: str, name: str) -> ActionResult:
        out = subprocess.run(["open", "-a", name], capture_output=True, text=True)
        if out.returncode:
            raise ValueError(f"cannot open app {name!r}: {out.stderr.strip()}")
        target = _app_path(name)
        deadline = time.monotonic() + 8.0  # Safari and System Settings take ~4 s cold
        front = None
        while time.monotonic() < deadline:
            front = front_bundle()
            # Wait for the app we asked for, not just any non-host app: right after `open`
            # the previous app (e.g. Terminal in a VM) is still in front.
            # Compare bundle names: Safari resolves to a Cryptex path, but its window
            # reports /Applications/Safari.app.
            ready = (front and front.rsplit("/", 1)[-1] == target.rsplit("/", 1)[-1]) if target \
                else (front and front not in self.hosts)
            if ready:
                self._wait_ready()
                return ActionResult(action_id, text=f"{front.rsplit('/', 1)[-1]} is now frontmost")
            time.sleep(0.1)
        now = front.rsplit("/", 1)[-1] if front else "unknown"
        raise ValueError(f"opened {name!r} but it did not come to the front within 8 s (frontmost: {now})")

    @staticmethod
    def _wait_ready(timeout_s: float = 2.0) -> None:
        """A just-launched app can drop the first shortcut: wait until it has a focused window
        (or a timeout: some apps start with none), then a short grace period."""
        try:
            from . import ax
        except ImportError:
            time.sleep(0.5)
            return
        deadline = time.monotonic() + timeout_s
        while time.monotonic() < deadline:
            sig = ax.window_signature()
            if sig and sig[1]:
                break
            time.sleep(0.1)
        time.sleep(0.4)

    @staticmethod
    def _type(text: str) -> None:
        """Type text independently of the keyboard layout. pyautogui.write sends US key codes,
        so on an Italian layout '-' became "'" and '/' vanished. Quartz key events carrying the
        Unicode string avoid that. The clipboard is never used: pasting and then restoring the
        user's clipboard raced with the app reading it (an empty or old paste)."""
        _type_unicode(text)


MODIFIER_KEYS = {"command": (55, "Command"), "shift": (56, "Shift"), "option": (58, "Alternate"),
                 "ctrl": (59, "Control"), "fn": (63, "SecondaryFn")}
FN_KEYS = {"up", "down", "left", "right", "home", "end", "pageup", "pagedown", "delete"}  # need the fn flag
ARROWS = {"up", "down", "left", "right"}


def press_combo(keys: list[str]) -> None:
    """Press a combination with the modifier flags set on every event. pyautogui.hotkey posts
    the modifiers as separate key events and relies on the system to merge them: with arrow keys
    the shift was lost (shift+Down did not select) and cmd+v was sometimes typed as a plain v."""
    try:
        import Quartz
        from pyautogui._pyautogui_osx import keyboardMapping
    except ImportError:
        pyautogui.hotkey(*keys, interval=0.02)
        return
    mods = [k for k in keys if k in MODIFIER_KEYS]
    mains = [k for k in keys if k not in MODIFIER_KEYS] or mods[-1:]
    if mains == mods[-1:]:
        mods = mods[:-1]
    flags = 0

    def post(code: int, down: bool, f: int) -> None:
        ev = Quartz.CGEventCreateKeyboardEvent(None, code, down)
        Quartz.CGEventSetFlags(ev, f)
        Quartz.CGEventPost(Quartz.kCGHIDEventTap, ev)
        time.sleep(0.01)

    for m in mods:
        code, name = MODIFIER_KEYS[m]
        flags |= getattr(Quartz, f"kCGEventFlagMask{name}")
        post(code, True, flags)
    for k in mains:
        if k in MODIFIER_KEYS:
            code = MODIFIER_KEYS[k][0]
        elif k in keyboardMapping:
            code = keyboardMapping[k]
        else:
            raise ValueError(f"unknown key: {k!r}")
        f = flags
        if k in FN_KEYS:
            f |= Quartz.kCGEventFlagMaskSecondaryFn
        if k in ARROWS:
            f |= Quartz.kCGEventFlagMaskNumericPad
        post(code, True, f)
        post(code, False, f)
    for m in reversed(mods):
        code, name = MODIFIER_KEYS[m]
        flags &= ~getattr(Quartz, f"kCGEventFlagMask{name}")
        post(code, False, flags)


# Shortcuts that may open or close a window, panel or sheet.
WINDOW_KEYS = {"o", "s", "n", "w", "p", "g", "q", ","}


def _window_signature():
    try:
        from . import ax
    except ImportError:
        return None
    return ax.window_signature()


def _await_window(base, timeout_s: float = 2.0) -> str:
    """After a shortcut that may open a window: wait for it, then a grace period. Open and Save
    panels show their title before they take keys (Escape sent at once was ignored), and in
    screen mode the batch goes on, so the next keys would be lost."""
    if base is None:
        time.sleep(0.3)
        return "OK"
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        sig = _window_signature()
        if sig != base:
            time.sleep(0.3)
            title = sig[1] if sig and sig[1] else "no focused window"
            sheet = ", with a sheet open" if sig and sig[2] else ""
            return f"OK (now in front: {title!r}{sheet})"
        time.sleep(0.05)
    return "OK (no window, panel or sheet opened or closed within 2 s)"


def _clipboard_count() -> int | None:
    try:
        from AppKit import NSPasteboard
    except ImportError:
        return None
    return int(NSPasteboard.generalPasteboard().changeCount())


def _clipboard_report(before: int | None) -> str:
    """After the model's own cmd+c / cmd+x: tell it whether the copy happened and what it holds,
    so it does not paste blind (models often copy with nothing selected)."""
    if before is None:
        return "OK"
    from AppKit import NSPasteboard, NSPasteboardTypeString

    pb = NSPasteboard.generalPasteboard()
    for _ in range(10):  # the app updates the pasteboard asynchronously
        if pb.changeCount() != before:
            break
        time.sleep(0.05)
    else:
        return "OK, but the clipboard did not change: probably nothing was selected"
    text = pb.stringForType_(NSPasteboardTypeString)
    if text is None:
        kinds = [str(t).rsplit(".", 1)[-1] for t in (pb.types() or [])][:3]
        return f"OK, the clipboard now holds non-text data ({', '.join(kinds) or 'unknown'})"
    text = str(text)
    shown = text if len(text) <= 80 else text[:77] + "..."
    return f"OK, the clipboard now holds {len(text)} characters: {shown!r}"


def _type_unicode(text: str) -> None:
    import Quartz

    special = {"\n": 36, "\r": 36, "\t": 48}  # Return, Tab: real keys, so apps act on them
    for ch in text:
        code = special.get(ch)
        units = len(ch.encode("utf-16-le")) // 2
        for down in (True, False):
            ev = Quartz.CGEventCreateKeyboardEvent(None, code or 0, down)
            Quartz.CGEventSetFlags(ev, 0)  # no stray modifiers
            if code is None:
                Quartz.CGEventKeyboardSetUnicodeString(ev, units, ch)
            Quartz.CGEventPost(Quartz.kCGHIDEventTap, ev)
        time.sleep(0.004)
