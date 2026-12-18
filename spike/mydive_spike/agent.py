"""The loop: screenshot -> model -> actions -> screenshot ..., with timing for every phase."""

from __future__ import annotations

import json
import time
from dataclasses import asdict, dataclass, field
from pathlib import Path

import pyautogui

from .executor import Denied, Executor, UserTakeover
from .screen import Screen
from .types import ActionResult, Provider, Usage

PASSIVE = {"wait", "zoom", "screenshot", "cursor_position", "mouse_move"}
# Shortcuts that open or close a window, panel or sheet. Open/Save panels run in a separate
# process and can take over a second to appear: keys sent meanwhile land in the document.
WINDOW_KEYS = {"o", "s", "n", "w", "p", "g", "q", ","}  # "comma" is parsed to ","


def opens_window(a) -> bool:
    if a.name != "key":
        return False
    from .executor import parse_combo

    try:
        keys = parse_combo(a.params.get("text", ""))
    except ValueError:
        return False
    return "command" in keys and any(k in WINDOW_KEYS for k in keys)


def window_sig():
    from . import ax

    try:
        return ax.window_signature()
    except Exception:
        return None


def window_changed(base, polls: int = 3, every_s: float = 0.08) -> bool:
    """Did the window change? Polls briefly: sheets and dialogs take a moment to appear."""
    for k in range(polls):
        if k:
            time.sleep(every_s)
        sig = window_sig()
        if sig is not None and sig != base:
            return True
    return False


@dataclass
class RunResult:
    task: str
    provider: str
    status: str  # done | max_steps | takeover | denied | error | refusal | parse_error | max_tokens
    message: str
    steps: int = 0
    actions: int = 0
    wall_s: float = 0.0
    model_s: float = 0.0
    exec_s: float = 0.0
    capture_s: float = 0.0
    model_ms_per_step: list[float] = field(default_factory=list)
    usage: Usage = field(default_factory=Usage)
    cost_usd: float = 0.0
    log_dir: str = ""
    verify_rounds: int = 0  # times the model was asked to check its "done"
    verify_acted: int = 0  # of those, times it acted instead of confirming
    action_errors: int = 0
    json_retries: int = 0  # extra model requests after a reply that was not valid JSON


def run_task(task: str, provider: Provider, screen: Screen, executor: Executor,
             max_steps: int = 30, log_dir: Path | None = None, verbose: bool = True,
             verify: int = 0, context: str = "") -> RunResult:
    """verify = how many times a "done" is sent back to the model for a check against a fresh
    screenshot before it is accepted (0 = accept the first one)."""
    res = RunResult(task=task, provider=provider.label, status="error", message="")
    log = None
    if log_dir:
        log_dir.mkdir(parents=True, exist_ok=True)
        res.log_dir = str(log_dir)
        log = (log_dir / "steps.jsonl").open("w")

    def save_shot(name: str, png: bytes) -> None:
        if log_dir:
            (log_dir / name).write_bytes(png)

    def say(msg: str) -> None:
        if verbose:
            print(msg, flush=True)

    t_start = time.perf_counter()
    try:
        shot = screen.capture()
        res.capture_s += shot.capture_ms / 1000
        save_shot("step00.png", shot.png)
        if log_dir and shot.ax is not None:
            (log_dir / "step00.ax.txt").write_text(
                f"# {shot.ax.ms:.0f} ms, {len(shot.ax.elements)} elements\n" + shot.ax.format())
        provider.context = context  # hints and lessons, shown before the task
        decision = provider.start(task, shot)
        checked = False

        for step in range(1, max_steps + 1):
            res.steps = step
            res.model_s += decision.model_ms / 1000
            res.model_ms_per_step.append(round(decision.model_ms))
            res.usage.add(decision.usage)
            res.json_retries += decision.retries
            names = ", ".join(f"{a.name}{a.params or ''}" for a in decision.actions)
            t = decision.timing
            tdesc = (f" (load {t['load_ms']} / prompt {t['prompt_ms']} / gen {t['gen_ms']})" if t else "")
            say(f"[{step:02d}] model {decision.model_ms:6.0f} ms{tdesc} | {names or '-'}"
                + (f" | {decision.message[:120]}" if decision.message else ""))

            if decision.note in ("refusal", "parse_error", "max_tokens"):
                res.status, res.message = decision.note, decision.message
                break
            # A done that answers a check is accepted; a done after more actions is checked again.
            if decision.done and res.verify_rounds < verify and not checked:
                res.verify_rounds += 1
                time.sleep(executor.settle_s)
                vshot = screen.capture()
                res.capture_s += vshot.capture_ms / 1000
                save_shot(f"step{step:02d}.verify.png", vshot.png)
                if log_dir and vshot.ax is not None:
                    (log_dir / f"step{step:02d}.verify.ax.txt").write_text(vshot.ax.format())
                if log:
                    log.write(json.dumps({"step": step, "model_ms": round(decision.model_ms),
                                          "usage": asdict(decision.usage), "message": decision.message,
                                          "verify": res.verify_rounds, "actions": [], "results": []}) + "\n")
                    log.flush()
                say(f"     verify {res.verify_rounds}/{verify}: asking the model to check its result")
                decision = provider.verify(task, vshot)
                checked = True
                if not decision.done:
                    res.verify_acted += 1
                continue
            checked = False
            if decision.done:
                res.status, res.message = "done", decision.message
                break

            moved = executor.start_batch()
            if moved > 15 and executor.takeover == "batch":
                say(f"     mouse moved {moved:.0f} px while the model was thinking: ignored "
                    "(only moves during actions abort; --takeover strict to change)")

            # Run the batch in order; stop at the first failure. In hybrid mode also stop when an
            # action changed the window (dialog, sheet, other app): the rest was planned blind.
            t_exec = time.perf_counter()
            results: list[ActionResult] = []
            failed = False
            skip_text = ""
            base = window_sig() if screen.ax_mode else None
            for i, a in enumerate(decision.actions):
                if failed:
                    results.append(ActionResult(a.id, ok=False, skipped=True, text=skip_text or "OK"))
                    continue
                try:
                    r = executor.execute(a)
                except (UserTakeover, Denied, pyautogui.FailSafeException):
                    raise
                except Exception as e:  # bad params, unknown key...
                    r = ActionResult(a.id, ok=False, text=f"{type(e).__name__}: {e}")
                    failed = True
                    res.action_errors += 1
                results.append(r)
                if r.image is not None:
                    res.capture_s += r.image.capture_ms / 1000
                if base is None or not r.ok or i == len(decision.actions) - 1 or a.name in PASSIVE:
                    continue
                if opens_window(a):
                    # Expected to open or close something: wait for it, then always end the batch.
                    changed = window_changed(base, polls=38)  # ~3 s
                    r.text += (" (the window changed" if changed else
                               " (no window, panel or sheet appeared within 3 s")
                    r.text += ": the remaining actions of this turn were not run)"
                    skip_text = ("Not executed: an earlier action in this turn was expected to open or "
                                 "close a window. Look at the new screen and plan again.")
                    failed = True
                elif window_changed(base):
                    r.text += " (the window changed: the remaining actions of this turn were not run)"
                    skip_text = ("Not executed: the frontmost window changed after an earlier action "
                                 "in this turn. Look at the new screen and plan again.")
                    failed = True
            res.actions += len(decision.actions)

            # Always hand the model a fresh view: if the batch did not end with an image, take one.
            obs = None
            if not results or results[-1].image is None:
                time.sleep(executor.settle_s)
                obs = screen.capture()
                res.capture_s += obs.capture_ms / 1000
            res.exec_s += time.perf_counter() - t_exec
            last = obs if obs else results[-1].image
            save_shot(f"step{step:02d}.png", last.png)
            if log_dir and last.ax is not None:
                (log_dir / f"step{step:02d}.ax.txt").write_text(
                    f"# {last.ax.ms:.0f} ms, {len(last.ax.elements)} elements\n" + last.ax.format())

            if log:
                log.write(json.dumps({
                    "step": step,
                    "model_ms": round(decision.model_ms),
                    "timing": decision.timing, "retries": decision.retries,
                    "usage": asdict(decision.usage),
                    "message": decision.message,
                    "actions": [{"name": a.name, "params": a.params} for a in decision.actions],
                    "results": [{"ok": r.ok, "skipped": r.skipped, "text": r.text if r.image is None else "<image>"}
                                for r in results],
                }) + "\n")
                log.flush()

            decision = provider.step(results, obs)
        else:
            res.status = "max_steps"
    except pyautogui.FailSafeException:
        res.status, res.message = "takeover", "fail-safe: mouse pushed into a screen corner"
    except UserTakeover as e:
        res.status, res.message = "takeover", str(e)
    except Denied as e:
        res.status, res.message = "denied", str(e)
    except KeyboardInterrupt:
        res.status, res.message = "interrupted", "interrupted (Ctrl+C)"
    except Exception as e:
        res.status, res.message = "error", f"{type(e).__name__}: {e}"
    finally:
        res.wall_s = time.perf_counter() - t_start
        res.cost_usd = provider.cost_usd(res.usage)
        if log:
            log.close()
        if log_dir:
            (log_dir / "result.json").write_text(json.dumps(asdict(res), indent=2))
    return res
