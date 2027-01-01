"""Run a task with an external agent binary (the Rust `mydive run --json`), so the eval suite
measures the real app with the same setup, checks and CSV as the spike."""

from __future__ import annotations

import json
import subprocess
import time
from dataclasses import dataclass, field
from pathlib import Path

from .types import Usage


@dataclass
class ExternalResult:
    task: str
    provider: str
    status: str
    message: str
    steps: int = 0
    actions: int = 0
    wall_s: float = 0.0
    model_s: float = 0.0
    exec_s: float = 0.0
    model_ms_per_step: list[float] = field(default_factory=list)
    usage: Usage = field(default_factory=Usage)
    cost_usd: float = 0.0
    verify_rounds: int = 0
    verify_acted: int = 0
    action_errors: int = 0
    json_retries: int = 0


def label(args) -> str:
    fmt = getattr(args, "image_format", "png")
    pixels = ":no-controls" if getattr(args, "no_controls", False) else ""
    alone = ":alone" if getattr(args, "alone", None) else ""
    choices = ":choices" if getattr(args, "choices", False) else ""
    spoken = ":spoken" if getattr(args, "spoken", False) else ""
    return f"rust:{args.provider}:{args.model}" + ("" if fmt == "png" else f":{fmt}") + pixels + alone + choices + spoken


def run_external(args, prompt: str, log_dir: Path, profile: Path | None = None,
                 choice: str = "") -> ExternalResult:
    """`choice`: what the user says when asked which way to go (--choices); empty: picks nothing."""
    cmd = [args.agent_bin, "run", prompt, "--json", "--log-dir", str(log_dir),
           "--provider", args.provider, "--model", args.model, "--verify", str(args.verify),
           "--max-steps", str(args.max_steps), "--confirm", args.confirm, "--takeover", args.takeover,
           "--max-edge", str(args.width)]
    # Always passed: the binary's own default changed from png to jpeg (experiments section 30).
    cmd += ["--image-format", getattr(args, "image_format", "jpeg")]
    if getattr(args, "no_controls", False):
        cmd.append("--no-controls")
    if getattr(args, "alone", None):
        cmd += ["--alone", str(args.alone)]
    if getattr(args, "choices", False):
        cmd.append("--choices")
    if getattr(args, "spoken", False):
        cmd.append("--spoken")
    if args.ollama_host:
        cmd += ["--ollama-host", args.ollama_host]
    if args.allow_terminal:
        cmd.append("--allow-terminal")
    if profile:
        cmd += ["--profile", str(profile)]
    t0 = time.perf_counter()
    out = subprocess.run(cmd, input=choice + "\n", capture_output=True, text=True, encoding="utf-8", errors="replace")
    print(out.stderr, end="", flush=True)  # the agent's progress lines
    try:
        d = json.loads(out.stdout.strip().splitlines()[-1])
    except (IndexError, json.JSONDecodeError):
        return ExternalResult(prompt, label(args), "error",
                              f"agent exited {out.returncode} without a result: {out.stderr.strip()[-300:]}",
                              wall_s=time.perf_counter() - t0)
    u = d.get("usage") or {}
    return ExternalResult(
        task=prompt, provider=d.get("provider", label(args)), status=d["status"], message=d.get("message", ""),
        steps=d.get("steps", 0), actions=d.get("actions", 0), wall_s=d.get("wall_s", 0.0),
        model_s=d.get("model_s", 0.0), exec_s=d.get("exec_s", 0.0),
        model_ms_per_step=d.get("model_ms_per_step", []),
        usage=Usage(input_tokens=u.get("input_tokens", 0), output_tokens=u.get("output_tokens", 0),
                    cache_read_tokens=u.get("cache_read_tokens", 0)),
        cost_usd=d.get("cost_usd", 0.0), verify_rounds=d.get("verify_rounds", 0),
        verify_acted=d.get("verify_acted", 0), action_errors=d.get("action_errors", 0),
        json_retries=d.get("json_retries", 0))
