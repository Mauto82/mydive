"""mydive-spike: doctor | run | eval."""

from __future__ import annotations

import argparse
import csv
import os
import re
import shutil
import statistics
import subprocess
import sys
import time
import tomllib
from datetime import datetime
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RUNS = ROOT / "runs"


# --- shared -----------------------------------------------------------------
# Providers only the Rust agent has (`mydive run --provider ...`).
RUST_ONLY = ("openrouter", "anthropic", "google")

def add_model_args(p: argparse.ArgumentParser, extra_providers: tuple = ()) -> None:
    p.add_argument("--provider", choices=["claude", "ollama", *extra_providers], default="claude")
    p.add_argument("--model", help="default: claude-opus-5-5 / gemma4:12b-it-qat")
    p.add_argument("--effort", default="low", choices=["low", "medium", "high", "xhigh", "max"],
                   help="Claude only (default low: speed first)")
    p.add_argument("--no-fallbacks", action="store_true", help="Claude only: disable server-side refusal fallbacks")
    p.add_argument("--coords", default="auto", choices=["auto", "pixel", "norm1000"],
                   help="Ollama only: auto = norm1000 for Gemma and Qwen3-VL (trained on 0-1000), else pixel")
    p.add_argument("--think", action="store_true", help="Ollama only: enable model thinking")
    p.add_argument("--ollama-host", default=None)
    p.add_argument("--max-steps", type=int, default=30)
    p.add_argument("--allow-terminal", action="store_true",
                   help="let the agent open and type into terminal apps (blocked by default: shell commands)")
    p.add_argument("--hints", action="store_true", help="give the model the hints.md sections for the apps involved")
    p.add_argument("--learn", action="store_true",
                   help="give the model its lessons from earlier runs, and after a run that went wrong "
                        "or was slow ask it to write new ones")
    p.add_argument("--lessons", default=None, help="lesson store (default ~/.mydive/lessons.json)")
    p.add_argument("--verify", type=int, default=0, metavar="N",
                   help="before accepting done, ask the model up to N times to check the result "
                        "against a fresh screenshot (each check costs one model call)")
    p.add_argument("--confirm", default="risky", choices=["none", "risky", "all"])
    p.add_argument("--width", type=int, default=1280, help="long edge of screenshots sent to the model")
    p.add_argument("--image-format", default="jpeg", choices=["png", "jpeg"],
                   help="Rust agent only (--agent-bin): screenshot encoding")
    p.add_argument("--no-controls", action="store_true",
                   help="Rust agent only: pixels and keys, no controls list and no press, set_value or menu")
    p.add_argument("--perception", default="screen", choices=["screen", "hybrid"],
                   help="hybrid: also send the accessibility element list of the frontmost window "
                        "and allow click_element / set_text")
    p.add_argument("--settle", type=float, default=0.4, help="seconds to wait before a screenshot")
    p.add_argument("--countdown", type=int, default=3)
    p.add_argument("--takeover", default="strict", choices=["batch", "strict", "off"],
                   help="abort when you move the mouse: during actions only (batch), any time (strict), never")


def build(args):
    from .executor import Executor
    from .screen import Screen

    hybrid = args.perception == "hybrid"
    screen = Screen(max_long_edge=args.width, ax_mode=hybrid)
    executor = Executor(screen, confirm=args.confirm, settle_s=args.settle, takeover=args.takeover,
                        allow_terminal=args.allow_terminal)
    if args.provider == "claude":
        from .providers.claude import ClaudeProvider
        provider = ClaudeProvider(args.model or "claude-opus-5-5", args.effort, not args.no_fallbacks, hybrid)
    else:
        from .providers.ollama_provider import OllamaProvider
        model = args.model or "gemma4:12b-it-qat"
        coords = args.coords
        if coords == "auto":
            coords = "norm1000" if re.match(r"(gemma|qwen3-vl)", model) else "pixel"
        provider = OllamaProvider(model, coords, args.think, host=args.ollama_host, hybrid=hybrid)
    return screen, executor, provider


def countdown(n: int) -> None:
    if n <= 0:
        return
    print(f"Hands off mouse and keyboard. Starting in {n}s "
          "(abort: move the mouse, push it into a screen corner, or Ctrl+C)", flush=True)
    time.sleep(n)


def slug(s: str) -> str:
    return re.sub(r"[^a-z0-9]+", "-", s.lower()).strip("-")[:40]


WINDOWS = sys.platform == "win32"
# Git's, by its path: "bash" alone can be the one that starts WSL.
BASH = r"C:\Program Files\Git\bin\bash.exe" if WINDOWS else "bash"


def sh(cmd: str, timeout: float = 120) -> subprocess.CompletedProcess:
    """Run a task's setup / check / teardown. A hung command (an app stuck on a first-launch
    dialog under AppleScript) must not stall the whole eval: it counts as failed."""
    try:
        return subprocess.run([BASH, "-c", cmd], capture_output=True, text=True, timeout=timeout,
                              encoding="utf-8", errors="replace")
    except subprocess.TimeoutExpired:
        return subprocess.CompletedProcess(cmd, 124, "", f"timed out after {timeout:.0f} s")


# --- doctor -----------------------------------------------------------------
def cmd_doctor(args) -> int:
    ok = True
    print(f"python: {sys.executable}")
    print("macOS grants permissions to the app that launched this process (Terminal, iTerm, VS Code...).")
    try:
        import Quartz
        from ApplicationServices import AXIsProcessTrusted

        sr = bool(Quartz.CGPreflightScreenCaptureAccess())
        ax = bool(AXIsProcessTrusted())
        print(f"screen recording: {'OK' if sr else 'MISSING'}")
        print(f"accessibility:    {'OK' if ax else 'MISSING'}")
        if not sr:
            Quartz.CGRequestScreenCaptureAccess()
        if not (sr and ax):
            ok = False
            print("  -> System Settings > Privacy & Security > Screen & System Audio Recording / Accessibility:"
                  " enable your terminal app, then restart it.")
    except Exception as e:
        ok = False
        print(f"permission check failed: {e}")

    from .screen import Screen
    s = Screen(max_long_edge=args.width)
    phys = s._grab()
    print(f"screen: physical {phys.width}x{phys.height}, logical {s.logical_w}x{s.logical_h}, "
          f"model {s.model_w}x{s.model_h}")

    has_key = bool(os.environ.get("ANTHROPIC_API_KEY") or os.environ.get("ANTHROPIC_AUTH_TOKEN"))
    has_profile = (Path.home() / ".config" / "anthropic").exists()
    print(f"anthropic credentials: {'env var' if has_key else 'profile' if has_profile else 'MISSING'}")
    if not (has_key or has_profile):
        print("  -> `ant auth login`, or export ANTHROPIC_API_KEY")

    try:
        import ollama

        client = ollama.Client(host=args.ollama_host)
        models = [m.model for m in client.list().models]
    except Exception as e:
        print(f"ollama: not reachable ({e})")
        return 0 if ok else 1
    vision, broken = [], []
    for m in models:
        try:
            caps = getattr(client.show(m), "capabilities", None) or []
        except Exception:  # e.g. a retired :cloud model still listed locally
            broken.append(m)
            continue
        if "vision" in caps:
            vision.append(m)
    print(f"ollama: reachable, vision models: {', '.join(vision) or 'none'}")
    if broken:
        print(f"  unusable models (retired or failing `ollama show`): {', '.join(broken)}")
    return 0 if ok else 1


# --- typing self-test --------------------------------------------------------
def _textedit_text(name: str) -> str | None:
    """Text of the TextEdit window titled `name`, read through Accessibility. AppleScript is not
    used: it hangs while TextEdit shows an autocorrect bubble, and needs the Automation grant."""
    from AppKit import NSRunningApplication
    from ApplicationServices import AXUIElementCopyAttributeValue, AXUIElementCreateApplication

    def attr(el, key):
        err, val = AXUIElementCopyAttributeValue(el, key, None)
        return val if err == 0 else None

    def find_text(el, depth=0):
        if attr(el, "AXRole") == "AXTextArea":
            return el
        for child in (attr(el, "AXChildren") or []) if depth < 6 else []:
            hit = find_text(child, depth + 1)
            if hit is not None:
                return hit
        return None

    apps = NSRunningApplication.runningApplicationsWithBundleIdentifier_("com.apple.TextEdit")
    if not apps:
        print("  TextEdit is not running")
        return None
    app = AXUIElementCreateApplication(apps[0].processIdentifier())
    for win in attr(app, "AXWindows") or []:
        if str(attr(win, "AXTitle") or "").startswith(name):
            area = find_text(win)
            if area is not None:
                return str(attr(area, "AXValue") or "")
    print(f"  cannot read the TextEdit window {name!r} through Accessibility")
    return None


def _textedit_text_quiet(name: str) -> str | None:
    import contextlib
    import io

    with contextlib.redirect_stdout(io.StringIO()):
        return _textedit_text(name)


def cmd_typetest(args) -> int:
    """Types into a scratch TextEdit document with three methods and reads the window back
    after each one: tells which input route reaches apps from this terminal."""
    import pyautogui

    from .executor import _type_unicode, front_bundle, host_bundles

    hosts = ", ".join(sorted(h.rsplit("/", 1)[-1] for h in host_bundles())) or "unknown"
    print(f"launched from: {hosts}")
    try:
        from ApplicationServices import AXIsProcessTrusted

        if not AXIsProcessTrusted():
            print(f"ACCESSIBILITY MISSING for {hosts}: System Settings > Privacy & Security > "
                  "Accessibility, enable it, quit and reopen that app.")
            return 1
    except ImportError:
        pass

    sandbox = Path.home() / "mydive-sandbox"
    sandbox.mkdir(exist_ok=True)
    name = "typetest.txt"
    (sandbox / name).write_text("")
    subprocess.run(["open", "-a", "TextEdit", str(sandbox / name)])
    # TextEdit being frontmost is not enough: wait for this document's window to be in front.
    for _ in range(50):
        if "TextEdit" in (front_bundle() or "") and _textedit_text_quiet(name) is not None:
            break
        time.sleep(0.2)
    else:
        print("the TextEdit window of the test document did not come to the front")
        return 1
    time.sleep(0.5)

    stages = [
        ("pyautogui.write (US key codes)", "abc", lambda t: pyautogui.write(t, interval=0.02)),
        ("unicode key events", "-/~_@#é", _type_unicode),
        ("unicode, long and multi-line", " ~/mydive-sandbox/new-name.txt àèìòù €\nsecond line", _type_unicode),
    ]
    results, before = [], _textedit_text(name)
    if before is None:
        return 1
    for label, text, fn in stages:
        fn(text)
        time.sleep(0.4)
        now = _textedit_text(name) or ""
        # TextEdit may auto-capitalize what was typed earlier: compare only the new tail.
        added = now[len(before):]
        ok = added == text
        results.append(ok)
        print(f"{'OK  ' if ok else 'FAIL'} {label:32} sent {text!r:45} got {added!r}")
        before = now
    pyautogui.press("esc")
    try:
        subprocess.run(["osascript", "-e", f'tell application "TextEdit" to close document "{name}" saving no'],
                       capture_output=True, timeout=10)
    except subprocess.TimeoutExpired:
        print(f"  could not close {name} in TextEdit: close it without saving")
    if results[1] and results[2]:
        print("TYPING OK")
        return 0
    print("TYPING BROKEN")
    return 1


def cmd_axtest(args) -> int:
    """Writes into TextEdit through the Accessibility API (no synthetic keystrokes): checks
    whether a per-app grant is enough for AX-driven control."""
    from ApplicationServices import (
        AXUIElementCopyAttributeValue,
        AXUIElementCreateApplication,
        AXUIElementPerformAction,
        AXUIElementSetAttributeValue,
    )
    from AppKit import NSRunningApplication

    from .executor import front_bundle, host_bundles

    print("launched from:", ", ".join(sorted(h.rsplit("/", 1)[-1] for h in host_bundles())))
    sandbox = Path.home() / "mydive-sandbox"
    sandbox.mkdir(exist_ok=True)
    name = "axtest.txt"
    (sandbox / name).write_text("")
    subprocess.run(["open", "-a", "TextEdit", str(sandbox / name)])
    for _ in range(30):
        if "TextEdit" in (front_bundle() or ""):
            break
        time.sleep(0.1)
    time.sleep(0.8)
    apps = NSRunningApplication.runningApplicationsWithBundleIdentifier_("com.apple.TextEdit")
    if not apps:
        print("TextEdit not running")
        return 1
    app = AXUIElementCreateApplication(apps[0].processIdentifier())

    err, focused = AXUIElementCopyAttributeValue(app, "AXFocusedUIElement", None)
    print(f"read focused element: err={err} ({'OK' if err == 0 else 'denied or none'})")
    ok_set = False
    if err == 0 and focused is not None:
        text = "ax: -/~_@#é àèìòù €"
        err2 = AXUIElementSetAttributeValue(focused, "AXValue", text)
        time.sleep(0.3)
        got = _textedit_text(name)
        ok_set = err2 == 0 and got == text
        print(f"set AXValue: err={err2} | window now {got!r} -> {'OK' if ok_set else 'FAIL'}")

    # A press action: the File menu, via the menu bar (opens it), then cancel.
    err3, menubar = AXUIElementCopyAttributeValue(app, "AXMenuBar", None)
    ok_press = False
    if err3 == 0 and menubar is not None:
        _, items = AXUIElementCopyAttributeValue(menubar, "AXChildren", None)
        if items and len(items) > 1:
            err4 = AXUIElementPerformAction(items[1], "AXPress")
            time.sleep(0.4)
            AXUIElementPerformAction(items[1], "AXCancel")
            ok_press = err4 == 0
            print(f"press menu: err={err4} -> {'OK' if ok_press else 'FAIL'}")
    else:
        print(f"read menu bar: err={err3} -> FAIL")

    subprocess.run(["osascript", "-e", f'tell application "TextEdit" to close document "{name}" saving no'],
                   capture_output=True)
    print("AX CONTROL OK" if ok_set and ok_press else "AX CONTROL BROKEN")
    return 0 if ok_set and ok_press else 1


# --- knowledge --------------------------------------------------------------
def prepare_knowledge(args, task: str):
    """(context text, apps, lesson store or None) for one run."""
    if not (args.hints or args.learn):
        return "", [], None
    from . import knowledge

    front = ""
    try:
        from . import ax
        fa = ax.front_app()
        front = fa[1] if fa else ""
    except Exception:
        pass
    apps = knowledge.relevant_apps(task, front)
    parts = [knowledge.hints_text(apps)] if args.hints else []
    store = None
    if args.learn:
        store = knowledge.LessonStore(Path(args.lessons) if args.lessons else knowledge.LESSONS_FILE)
        parts.append(store.text(apps))
        store.save()  # use counters
    return "\n\n".join(p for p in parts if p), apps, store


def learn_after(args, provider, store, res, apps, feedback: str = "") -> int:
    if store is None:
        return 0
    from . import knowledge

    if not (feedback or knowledge.needs_reflection(res)):
        return 0
    try:
        added = knowledge.reflect(provider, store, res, apps, feedback)
    except Exception as e:  # reflection is best effort
        print(f"reflection failed: {type(e).__name__}: {e}")
        return 0
    for x in added:
        print(f"learned [{x.app}] {x.text}")
    return len(added)


def cmd_lessons(args) -> int:
    from . import knowledge

    store = knowledge.LessonStore(Path(args.lessons) if args.lessons else knowledge.LESSONS_FILE)
    if args.action == "clear":
        store.items = []
        store.save()
        print(f"cleared {store.path}")
    elif args.action == "remove":
        del store.items[args.index - 1]
        store.save()
    for i, x in enumerate(store.items, 1):
        print(f"{i:3}. [{x.app}] {x.text}  (used {x.uses}x)")
    if not store.items:
        print(f"no lessons in {store.path}")
    return 0


# --- run --------------------------------------------------------------------
def cmd_run(args) -> int:
    from .agent import run_task

    screen, executor, provider = build(args)
    log_dir = RUNS / f"{datetime.now():%Y%m%d-%H%M%S}-{slug(args.task)}"
    countdown(args.countdown)
    executor._remember_pos()
    context, apps, store = prepare_knowledge(args, args.task)
    res = run_task(args.task, provider, screen, executor, args.max_steps, log_dir, verify=args.verify,
                   context=context)
    print_result(res)
    learn_after(args, provider, store, res, apps)
    return 0 if res.status == "done" else 1


def print_result(res) -> None:
    avg = statistics.mean(res.model_ms_per_step) if res.model_ms_per_step else 0
    print(f"\n{res.status.upper()}: {res.message}")
    print(f"steps {res.steps} | actions {res.actions} | wall {res.wall_s:.1f}s | model {res.model_s:.1f}s "
          f"(avg {avg:.0f} ms/step) | exec {res.exec_s:.1f}s | capture {res.capture_s:.2f}s")
    u = res.usage
    print(f"tokens in {u.input_tokens} (+cache read {u.cache_read_tokens}, write {u.cache_write_tokens}) "
          f"out {u.output_tokens} | est. cost ${res.cost_usd:.4f}")
    print(f"log: {res.log_dir}")


def cmd_mcp(args) -> int:
    if args.provider == "ollama" and not args.model:
        args.model = "glm-5.4:cloud"  # best of the model comparison (docs/experiments.md)
    try:
        from .mcp_server import serve
    except ImportError as e:
        print(f"MCP support needs the mcp extra: uv sync --extra mcp ({e})", file=sys.stderr)
        return 2
    return serve(args)


# --- eval -------------------------------------------------------------------
def dry_run(args) -> int:
    """Try a suite's own commands with nobody doing the tasks: every setup must work and every check
    must say no. One that says yes would count a task as done whatever the agent did."""
    from types import SimpleNamespace

    spec = tomllib.loads(Path(args.tasks).read_text(encoding="utf-8"))
    sandbox = os.path.expanduser(spec.get("sandbox", "~/mydive-sandbox"))
    os.makedirs(sandbox, exist_ok=True)
    env_prefix = f'export SANDBOX="{Path(sandbox).as_posix()}"; '
    bad = 0
    for t in spec["task"]:
        t0 = time.perf_counter()
        if args.reset_apps:
            reset_apps()
        said = []
        r = sh(env_prefix + t["setup"]) if t.get("setup") else None
        if r and (r.returncode or r.stderr.strip()):
            said.append(f"setup {r.returncode}: {r.stderr.strip()[:300]}")
        success, how = judge(t, SimpleNamespace(message=""), env_prefix, True)
        if success or how.startswith("manual") or "command not found" in how:
            said.append(f"the check cannot tell ({how})")
        if t.get("teardown"):
            r = sh(env_prefix + t["teardown"])
            if r.returncode:
                said.append(f"teardown {r.returncode}: {r.stderr.strip()[:300]}")
        bad += bool(said)
        print(f"{'BAD ' if said else 'ok  '} {t['id']} {time.perf_counter() - t0:.1f}s [{how}] {' | '.join(said)}")
    return 1 if bad else 0


def cmd_eval(args) -> int:
    if args.dry_run:
        return dry_run(args)
    if not args.agent_bin:
        from .agent import run_task

    spec = tomllib.loads(Path(args.tasks).read_text(encoding="utf-8"))
    tasks = spec["task"]
    if args.only:
        wanted = set(args.only.split(","))
        tasks = [t for t in tasks if t["id"] in wanted]
    sandbox = os.path.expanduser(spec.get("sandbox", "~/mydive-sandbox"))
    os.makedirs(sandbox, exist_ok=True)
    # The shell takes / on Windows too; the prompts name the folder as that system writes it.
    env_prefix = f'export SANDBOX="{Path(sandbox).as_posix()}"; '
    sandbox = str(Path(sandbox))

    if args.agent_bin:
        from .external import label, run_external

        run_label = label(args)
    elif args.provider in RUST_ONLY:
        print(f"--provider {args.provider} runs only with --agent-bin (the Rust agent)", file=sys.stderr)
        return 2
    else:
        screen, executor, provider = build(args)
        run_label = provider.label
    out_dir = RUNS / f"eval-{datetime.now():%Y%m%d-%H%M%S}-{slug(run_label)}"
    out_dir.mkdir(parents=True)
    rows = []
    aborted = False

    for t in tasks:
        if aborted:
            break
        for rep in range(args.repeat):
            print(f"\n=== {t['id']} ({rep + 1}/{args.repeat}) — {t['prompt']}")
            if args.reset_apps:
                reset_apps()
            if t.get("setup"):
                r = sh(env_prefix + t["setup"])
                if r.returncode:
                    print(f"setup failed: {r.stderr.strip()}")
            prompt = t["prompt"].replace("$SANDBOX", sandbox)
            if args.agent_bin:
                # A task's profile (the user's instructions), unless the run measures without them.
                name = t.get("profile") or args.profile
                profile = ROOT / name if name and not args.no_profiles else None
                res = run_external(args, prompt, out_dir / f"{t['id']}-{rep + 1}", profile,
                                   t.get("choice", ""))
                print(f"-> {res.status}: {res.message[:200]}")
                store = None
                learned = 0
            else:
                screen, executor, provider = build(args)  # fresh conversation per run
                countdown(args.countdown)
                executor._remember_pos()
                context, apps, store = prepare_knowledge(args, prompt)
                res = run_task(prompt, provider, screen, executor, args.max_steps,
                               out_dir / f"{t['id']}-{rep + 1}", verify=args.verify, context=context)
                print_result(res)

            success, how = judge(t, res, env_prefix, args.no_manual)
            print(f"-> {'SUCCESS' if success else 'FAIL'} ({how})")
            # --learn-from-checks plays the user telling the agent it did not work.
            feedback = ("it did not work" + (f" ({how.split(': ', 1)[1]})" if ": " in how else "")
                        if args.learn_from_checks and not success else "")
            if not args.agent_bin:
                learned = learn_after(args, provider, store, res, apps, feedback)
            if store is not None:
                shutil.copy(store.path, out_dir / "lessons.json")
            if t.get("teardown"):
                sh(env_prefix + t["teardown"])
            avg = statistics.mean(res.model_ms_per_step) if res.model_ms_per_step else 0
            rows.append({
                "task": t["id"], "rep": rep + 1, "provider": res.provider, "status": res.status,
                "success": int(success), "judged_by": how, "steps": res.steps, "actions": res.actions,
                "wall_s": round(res.wall_s, 1), "model_s": round(res.model_s, 1),
                "verify_rounds": res.verify_rounds, "verify_acted": res.verify_acted,
                "action_errors": res.action_errors, "json_retries": res.json_retries,
                "learned": learned,
                "model_ms_avg": round(avg), "exec_s": round(res.exec_s, 1),
                "in_tokens": res.usage.input_tokens, "cache_read": res.usage.cache_read_tokens,
                "out_tokens": res.usage.output_tokens, "cost_usd": round(res.cost_usd, 4),
                "message": res.message[:200],
            })
            # The user stepping in ends the whole eval, not just this task.
            if res.status in ("takeover", "interrupted", "denied"):
                print(f"\nEval aborted ({res.status}): remaining tasks skipped.")
                aborted = True
                break

    if not rows:
        return 1

    with (out_dir / "results.csv").open("w", newline="") as f:
        w = csv.DictWriter(f, fieldnames=list(rows[0].keys()))
        w.writeheader()
        w.writerows(rows)

    n = len(rows)
    succ = sum(r["success"] for r in rows)
    print(f"\n##### {run_label}: {succ}/{n} succeeded")
    print(f"median wall per task {statistics.median(r['wall_s'] for r in rows):.1f}s | "
          f"median model latency per step {statistics.median(r['model_ms_avg'] for r in rows):.0f} ms | "
          f"total est. cost ${sum(r['cost_usd'] for r in rows):.3f}")
    print(f"results: {out_dir / 'results.csv'}")
    return 0


RESET_APPS = ["TextEdit", "Safari", "Calculator", "System Settings", "Maps", "Preview", "Notes", "Reminders", "Dictionary"]


WINDOWS_APPS = ["notepad.exe", "msedge.exe", "CalculatorApp.exe", "win32calc.exe", "SystemSettings.exe",
                "mspaint.exe", "Photos.exe"]


def reset_apps() -> None:
    """Quit the apps the suite uses and close Finder windows, so no task starts from the leftovers
    of the previous one. Destructive (unsaved documents are lost): only for throwaway VMs."""
    if WINDOWS:
        for exe in WINDOWS_APPS:
            subprocess.run(["taskkill", "/f", "/im", exe], capture_output=True)
        # Notepad keeps the texts nobody saved, and opens with them the next time.
        time.sleep(0.5)
        shutil.rmtree(Path(os.environ["LOCALAPPDATA"], "Packages", "Microsoft.WindowsNotepad_8wekyb3d8bbwe",
                           "LocalState", "TabState"), ignore_errors=True)
        # File Explorer's windows, not the program: it is the taskbar too.
        subprocess.run(["powershell", "-NoProfile", "-Command",
                        "(New-Object -ComObject Shell.Application).Windows() | % { $_.Quit() }"],
                       capture_output=True, timeout=30)
        # A task may have turned them on, and the next ones would be easier.
        subprocess.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
                        "scripts/hide-extensions.ps1"], capture_output=True, timeout=30)
        time.sleep(1.0)
        return
    for app in RESET_APPS:
        # No window restoration on relaunch, or a quit app would come back with its old windows.
        subprocess.run(["defaults", "write", f"com.apple.{app.replace(' ', '')}", "ApplePersistenceIgnoreState",
                        "-bool", "true"], capture_output=True)
    subprocess.run(["killall", *RESET_APPS], capture_output=True)
    try:
        subprocess.run(["osascript", "-e", 'tell application "Finder" to close every window'],
                       capture_output=True, timeout=10)
    except subprocess.TimeoutExpired:
        pass
    time.sleep(1.0)


def judge(t: dict, res, env_prefix: str, no_manual: bool) -> tuple[bool, str]:
    if t.get("check"):
        out = sh(env_prefix + t["check"])
        detail = (out.stdout + out.stderr).strip().splitlines()
        return out.returncode == 0, "check" + (f": {detail[-1][:200]}" if detail else "")
    expect = t.get("expect")
    if t.get("expect_cmd"):
        expect = sh(env_prefix + t["expect_cmd"]).stdout.strip()
    if expect:
        norm = lambda s: re.sub(r"[\s,.'’]", "", s.lower())
        return norm(expect) in norm(res.message), f"expect {expect!r}"
    if no_manual:
        return False, "manual (skipped)"
    ans = input(f"Did it succeed? ({t.get('hint', 'judge by eye')}) [y/N] ").strip().lower()
    return ans == "y", "manual"


def main() -> None:
    ap = argparse.ArgumentParser(prog="mydive-spike")
    sub = ap.add_subparsers(dest="cmd", required=True)

    d = sub.add_parser("doctor", help="check permissions, screen scaling, credentials, Ollama")
    d.add_argument("--width", type=int, default=1280)
    d.add_argument("--ollama-host", default=None)
    d.set_defaults(fn=cmd_doctor)

    t = sub.add_parser("typetest", help="type into a scratch TextEdit file and read it back")
    t.set_defaults(fn=cmd_typetest)

    x = sub.add_parser("axtest", help="write into TextEdit through the Accessibility API, no keystrokes")
    x.set_defaults(fn=cmd_axtest)

    r = sub.add_parser("run", help="run one task")
    r.add_argument("task")
    add_model_args(r)
    r.set_defaults(fn=cmd_run)

    e = sub.add_parser("eval", help="run the task suite and write results.csv")
    e.add_argument("--tasks", default=str(ROOT / "tasks.toml"))
    e.add_argument("--only", help="comma-separated task ids")
    e.add_argument("--agent-bin", help="run each task with this agent binary (the Rust `mydive`) instead "
                   "of the Python loop; same setup, checks and CSV")
    e.add_argument("--repeat", type=int, default=1)
    e.add_argument("--alone", type=int, metavar="MINUTES",
                   help="Rust agent only: at the step limit it takes stock and goes on, up to MINUTES per task")
    e.add_argument("--choices", action="store_true",
                   help="Rust agent only: the model may offer ways to go on; a task's `choice` is the answer, "
                        "without one nothing is picked and the run ends as not_chosen")
    e.add_argument("--spoken", action="store_true",
                   help="Rust agent only: the tasks count as said aloud (a question is answered at once)")
    e.add_argument("--profile", help="a profile (path from spike/) for tasks that name none")
    e.add_argument("--no-profiles", action="store_true",
                   help="run tasks without their profile (the baseline for a profile suite)")
    e.add_argument("--dry-run", action="store_true",
                   help="only try each task's setup and check, which must say no with nobody doing the task")
    e.add_argument("--no-manual", action="store_true", help="never ask; tasks without a check count as failed")
    e.add_argument("--reset-apps", action="store_true",
                   help="quit the suite's apps (unsaved work is lost) and close Finder windows before "
                        "every task: throwaway VMs only")
    e.add_argument("--learn-from-checks", action="store_true",
                   help="with --learn: a failed check counts as the user saying it did not work, "
                        "with the check's output (uses the ground truth: report it separately)")
    # The Rust agent has providers the Python loop does not: they need --agent-bin.
    add_model_args(e, extra_providers=RUST_ONLY)
    e.set_defaults(fn=cmd_eval)

    ls = sub.add_parser("lessons", help="list, clear or remove the lessons the agent wrote")
    ls.add_argument("action", nargs="?", default="list", choices=["list", "clear", "remove"])
    ls.add_argument("index", nargs="?", type=int, help="for remove: the number shown by list")
    ls.add_argument("--lessons", default=None)
    ls.set_defaults(fn=cmd_lessons)

    m = sub.add_parser("mcp", help="serve mydive over MCP (stdio) for Claude Code, Claude desktop and others")
    add_model_args(m, extra_providers=("none",))
    m.add_argument("--no-screenshot-after", dest="screenshot_after", action="store_false",
                   help="action tools return text only (frontmost app and window), no screenshot")
    m.set_defaults(fn=cmd_mcp, provider="ollama", confirm="none", takeover="batch")

    args = ap.parse_args()
    sys.exit(args.fn(args))


if __name__ == "__main__":
    main()
