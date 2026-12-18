"""Accessibility (AX) perception: a compact list of the UI elements of the frontmost window.

Hybrid perception = screenshot + this list. The list tells the model which app, window and field
are active (what screenshots get wrong most often) and gives every element an id, so the model can
act on it (click_element, set_text) instead of guessing pixels.

Elements are collected breadth-first from the focused window of the frontmost app, within a time
and size budget: web pages and big lists can hold thousands of nodes.
"""

from __future__ import annotations

import time
from dataclasses import dataclass, field

from AppKit import NSRunningApplication
from ApplicationServices import (
    AXUIElementCopyAttributeValue,
    AXUIElementCopyActionNames,
    AXUIElementCreateApplication,
    AXUIElementGetPid,
    AXUIElementPerformAction,
    AXUIElementSetAttributeValue,
    AXUIElementSetMessagingTimeout,
    AXValueGetValue,
    kAXValueCGPointType,
    kAXValueCGSizeType,
)

# Roles worth showing. Containers (groups, scroll areas, splitters) are walked but not listed.
INTERACTIVE = {
    "AXButton": "button", "AXTextField": "text field", "AXTextArea": "text area",
    "AXSearchField": "search field", "AXCheckBox": "checkbox", "AXRadioButton": "radio",
    "AXPopUpButton": "popup", "AXMenuButton": "menu button", "AXComboBox": "combo box",
    "AXLink": "link", "AXMenuItem": "menu item", "AXSlider": "slider", "AXTab": "tab",
    "AXDisclosureTriangle": "disclosure", "AXIncrementor": "stepper", "AXCell": "cell",
    "AXRow": "row", "AXSegmentedControl": "segmented",
}
TEXTUAL = {"AXStaticText": "text", "AXHeading": "heading", "AXImage": "image"}
SKIP_CHILDREN = {"AXMenuBar"}
# Window buttons carry no title; their subrole says what they do.
SUBROLE_LABELS = {
    "AXCloseButton": "close window", "AXMinimizeButton": "minimize window",
    "AXZoomButton": "zoom window", "AXFullScreenButton": "full screen",
    "AXToolbarButton": "toolbar button",
}  # menus are reachable by shortcuts; their tree is huge

ERR_INVALID = -25202  # kAXErrorInvalidUIElement


def _attr(el, key):
    err, val = AXUIElementCopyAttributeValue(el, key, None)
    return val if err == 0 else None


def _point(v):
    ok, p = AXValueGetValue(v, kAXValueCGPointType, None) if v is not None else (False, None)
    return (p.x, p.y) if ok else None


def _size(v):
    ok, s = AXValueGetValue(v, kAXValueCGSizeType, None) if v is not None else (False, None)
    return (s.width, s.height) if ok else None


def _short(v, n: int = 60) -> str:
    s = " ".join(str(v).split()) if v is not None else ""
    return s if len(s) <= n else s[: n - 1] + "…"


def _inner_text(el, depth: int = 3) -> str:
    """First text found below a row or cell (Finder rows keep the file name in a child)."""
    for child in _attr(el, "AXChildren") or []:
        role = _attr(child, "AXRole") or ""
        if role in ("AXTextField", "AXStaticText"):
            v = _attr(child, "AXValue") or _attr(child, "AXTitle")
            if v:
                return str(v)
        if depth > 1:
            t = _inner_text(child, depth - 1)
            if t:
                return t
    return ""


@dataclass
class AxElement:
    id: int
    role: str          # friendly name, e.g. "button"
    label: str
    value: str
    frame: tuple[float, float, float, float]  # logical points: x, y, w, h
    ref: object = field(repr=False)
    focused: bool = False
    pressable: bool = False

    @property
    def center(self) -> tuple[float, float]:
        x, y, w, h = self.frame
        return (x + w / 2, y + h / 2)


@dataclass
class AxSnapshot:
    app: str
    bundle: str
    pid: int
    window: str
    elements: list[AxElement]
    truncated: bool
    ms: float
    to_model: object = field(default=None, repr=False)  # logical points -> screenshot pixels
    model_size: tuple[int, int] = (0, 0)

    def get(self, element_id: int) -> AxElement:
        for e in self.elements:
            if e.id == element_id:
                return e
        raise ValueError(f"no element [{element_id}] in the latest list; take a screenshot to get a fresh one")

    def format(self, coords: str = "pixel") -> str:
        """Text for the model, centers in the same space as the model's coordinates."""
        to_model = self.to_model or (lambda x, y: (round(x), round(y)))
        mw, mh = self.model_size
        focused = next((e for e in self.elements if e.focused), None)
        lines = [f'Frontmost app: {self.app} | window: "{self.window}"',
                 f"Focused element: [{focused.id}] {focused.role} \"{focused.label}\"" if focused
                 else "Focused element: none in this window"]
        lines.append("UI elements of this window (id, role, label, value, center in screenshot "
                     + ("coordinates 0-1000" if coords == "norm1000" else "pixels") + "):")
        for e in self.elements:
            cx, cy = to_model(*e.center)
            if coords == "norm1000" and mw and mh:
                cx, cy = round(cx * 1000 / mw), round(cy * 1000 / mh)
            val = f" value=\"{e.value}\"" if e.value and e.value != e.label else ""
            mark = " (focused)" if e.focused else ""
            lines.append(f"[{e.id}] {e.role} \"{e.label}\"{val} @{cx},{cy}{mark}")
        if self.truncated:
            lines.append("(list truncated: more elements exist; use the screenshot for the rest)")
        return "\n".join(lines)


def front_app() -> tuple[int, str, str] | None:
    """Owner of the frontmost normal window. NSWorkspace.frontmostApplication is not used: it
    only updates in a process with a run loop, so a CLI would see a stale value."""
    import Quartz

    opts = Quartz.kCGWindowListOptionOnScreenOnly | Quartz.kCGWindowListExcludeDesktopElements
    for w in Quartz.CGWindowListCopyWindowInfo(opts, Quartz.kCGNullWindowID) or []:
        if w.get("kCGWindowLayer") == 0:
            pid = int(w["kCGWindowOwnerPID"])
            app = NSRunningApplication.runningApplicationWithProcessIdentifier_(pid)
            url = app.bundleURL() if app else None
            name = str(app.localizedName()) if app else str(w.get("kCGWindowOwnerName", ""))
            return pid, name, str(url.path()) if url else ""
    return None


def bundle_of_pid(pid: int) -> str:
    app = NSRunningApplication.runningApplicationWithProcessIdentifier_(pid)
    url = app.bundleURL() if app else None
    return str(url.path()) if url else ""


def snapshot(screen_size: tuple[float, float], max_elements: int = 120,
             budget_ms: float = 400.0, max_depth: int = 40) -> AxSnapshot | None:
    """screen_size = logical screen size, to drop off-screen elements."""
    t0 = time.perf_counter()
    fa = front_app()
    if fa is None:
        return None
    pid, name, bundle = fa
    app = AXUIElementCreateApplication(pid)
    # A busy app blocks AX calls for up to 6 s by default; applies to all its elements.
    AXUIElementSetMessagingTimeout(app, 0.25)
    win = _attr(app, "AXFocusedWindow") or _attr(app, "AXMainWindow")
    roots = [win] if win is not None else (_attr(app, "AXWindows") or [])[:1]
    title = _short(_attr(win, "AXTitle"), 80) if win is not None else ""

    sw, sh = screen_size
    elements: list[AxElement] = []
    queue = [(r, 0) for r in roots]
    truncated = False
    while queue:
        if (time.perf_counter() - t0) * 1000 > budget_ms or len(elements) >= max_elements:
            truncated = True
            break
        el, depth = queue.pop(0)
        role = _attr(el, "AXRole") or ""
        pos, size = _point(_attr(el, "AXPosition")), _size(_attr(el, "AXSize"))
        visible = bool(pos and size and size[0] > 1 and size[1] > 1
                       and pos[0] < sw and pos[1] < sh and pos[0] + size[0] > 0 and pos[1] + size[1] > 0)
        friendly = INTERACTIVE.get(role) or TEXTUAL.get(role)
        if friendly and visible:
            label = _short(_attr(el, "AXTitle") or _attr(el, "AXDescription")
                           or (_attr(el, "AXValue") if role in TEXTUAL else None)
                           or _attr(el, "AXPlaceholderValue")
                           or SUBROLE_LABELS.get(_attr(el, "AXSubrole") or "")
                           or _attr(el, "AXHelp")
                           or (_inner_text(el) if role in ("AXRow", "AXCell") else None))
            value = _short(_attr(el, "AXValue")) if role in INTERACTIVE else ""
            # Unlabelled static text or images say nothing to the model.
            # A cell repeating its row (same text, inside the row) adds nothing.
            dup = any(o.label == label and label and o.frame[0] <= pos[0] + size[0] / 2 <= o.frame[0] + o.frame[2]
                      and o.frame[1] <= pos[1] + size[1] / 2 <= o.frame[1] + o.frame[3] for o in elements)
            if (role in INTERACTIVE or label) and not dup:
                err, acts = AXUIElementCopyActionNames(el, None)
                elements.append(AxElement(
                    id=len(elements) + 1, role=friendly, label=label, value=value,
                    frame=(pos[0], pos[1], size[0], size[1]), ref=el,
                    focused=bool(_attr(el, "AXFocused")),
                    pressable=err == 0 and acts is not None and "AXPress" in acts))
        if role in SKIP_CHILDREN or depth >= max_depth:
            continue
        # Do not descend into what is off screen (rows of a long list scrolled away).
        if pos and size and not visible and role not in ("AXWindow", "AXScrollArea"):
            continue
        for child in _attr(el, "AXChildren") or []:
            queue.append((child, depth + 1))

    return AxSnapshot(app=name, bundle=bundle, pid=pid, window=title, elements=elements,
                      truncated=truncated, ms=(time.perf_counter() - t0) * 1000)


def window_signature() -> tuple | None:
    """(app pid, focused window title, open sheets): changes when an action opens or closes a
    window, a dialog or a sheet such as Save. Cheap enough to check after every action."""
    fa = front_app()
    if fa is None:
        return None
    app = AXUIElementCreateApplication(fa[0])
    AXUIElementSetMessagingTimeout(app, 0.2)
    win = _attr(app, "AXFocusedWindow")
    if win is None:
        return (fa[0], "", 0)
    sheets = sum(1 for c in (_attr(win, "AXChildren") or []) if _attr(c, "AXRole") == "AXSheet")
    return (fa[0], str(_attr(win, "AXTitle") or ""), sheets)


# --- actions on elements ------------------------------------------------------

def element_pid(el: AxElement) -> int:
    err, pid = AXUIElementGetPid(el.ref, None)
    if err:
        raise ValueError(f"element [{el.id}] no longer exists; take a screenshot to get a fresh list")
    return pid


def press(el: AxElement) -> bool:
    """AXPress when the element supports it. False means: click its center instead."""
    if not el.pressable:
        return False
    err = AXUIElementPerformAction(el.ref, "AXPress")
    if err == ERR_INVALID:
        raise ValueError(f"element [{el.id}] no longer exists; take a screenshot to get a fresh list")
    return err == 0


def set_value(el: AxElement, text: str) -> bool:
    """Replace the element's value. True only if reading it back gives the new text."""
    AXUIElementSetAttributeValue(el.ref, "AXFocused", True)
    err = AXUIElementSetAttributeValue(el.ref, "AXValue", text)
    if err == ERR_INVALID:
        raise ValueError(f"element [{el.id}] no longer exists; take a screenshot to get a fresh list")
    if err:
        return False
    return str(_attr(el.ref, "AXValue") or "") == text
