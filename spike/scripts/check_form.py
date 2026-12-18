"""Exit 0 if <sandbox>/form.json holds the expected signup. Usage: check_form.py <sandbox>"""
import json, sys
from pathlib import Path
f = Path(sys.argv[1]).expanduser() / "form.json"
want = {"name": "Ada Lovelace", "email": "ada@example.com", "country": "Portugal", "plan": "team",
        "seats": "3", "newsletter": "yes", "notes": "Vegetarian lunch"}
got = json.loads(f.read_text()) if f.exists() else {}
bad = {k: got.get(k) for k, v in want.items() if str(got.get(k, "")).strip() != v}
print("form ok" if not bad else f"form mismatch: {bad}")
sys.exit(1 if bad else 0)
