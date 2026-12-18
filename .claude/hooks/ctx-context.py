#!/usr/bin/env python3
"""PreToolUse hook: before Edit/Write on a documented file, remind its .ctx and project.ctx.

Warns, never blocks (ContextDoc is non-binding): always exits 0.
"""
import json
import sys
from pathlib import Path

try:
    data = json.load(sys.stdin)
except ValueError:
    sys.exit(0)

file_path = (data.get("tool_input") or {}).get("file_path")
if not file_path:
    sys.exit(0)

src = Path(file_path)
if src.suffix == ".ctx":
    sys.exit(0)

ctx = src.parent / (src.name + ".ctx")
root = Path(data.get("cwd") or ".")
notes = []
if ctx.exists():
    notes.append(f"{src.name} is documented by {ctx}: read its tensions and conceptualTests "
                 "before editing; if a tension must change, update the .ctx in the same commit.")
    if (root / "project.ctx").exists():
        notes.append("Project-wide constraints: project.ctx.")

if notes:
    print(json.dumps({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "additionalContext": " ".join(notes),
    }}))
sys.exit(0)
