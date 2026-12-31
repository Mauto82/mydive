#!/usr/bin/env python3
"""Drives a browser in the Linux desktop container from this side, over MCP: opens the signup form of
form_server.py, reads its controls, fills them by name, presses the button and looks at what the
server got. Started by `linux-desktop.sh mcp [Chromium|Firefox]`. Prints how long each call took."""

import json
import re
import subprocess
import sys
import time
from pathlib import Path

BOX, BROWSER = sys.argv[1], (sys.argv[2:] or ["Chromium"])[0]
HERE = Path(__file__).parent
FORM = "/tmp/mcp-form"
WANTED = {"name": "Niccolò D'Arrò", "email": "nico@example.org", "country": "Italy", "plan": "pro",
          "notes": "perché no? @ # { }"}


def box(*args: str, **kw) -> str:
    return subprocess.run(["docker", "exec", BOX, *args], check=True, text=True, capture_output=True,
                          **kw).stdout


class Server:
    """myDive's MCP server in the container, spoken to over its stdin and stdout."""

    def __init__(self) -> None:
        cmd = ["docker", "exec", "-i", BOX, "mydive", "mcp", "--no-delegate", "--confirm", "none"]
        self.p = subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                                  encoding="utf-8")
        self.n = 0
        self.ask("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                                "clientInfo": {"name": "check", "version": "0"}})
        self.send({"method": "notifications/initialized"})

    def send(self, message: dict) -> None:
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", **message}) + "\n")
        self.p.stdin.flush()

    def ask(self, method: str, params: dict) -> dict:
        self.n += 1
        self.send({"id": self.n, "method": method, "params": params})
        return json.loads(self.p.stdout.readline())

    def call(self, tool: str, **args) -> str:
        t0 = time.time()
        reply = self.ask("tools/call", {"name": tool, "arguments": args})
        result = reply.get("result", {})
        text = "\n".join(c.get("text", "[picture]") for c in result.get("content", [])) or str(reply)
        print(f"{(time.time() - t0) * 1000:6.0f} ms  {tool} {args or ''} -> {text.splitlines()[0][:110]}")
        if result.get("isError"):
            sys.exit(f"{tool} failed: {text}")
        return text

    def control(self, role: str, label: str) -> str:
        """The number of a control, once the page has it."""
        for _ in range(20):
            found = re.search(rf'(e\d+) {role} "{re.escape(label)}', self.call("controls"))
            if found:
                return found[1]
            time.sleep(0.5)
        sys.exit(f"no {role} {label!r}")

    def close(self) -> None:
        self.p.stdin.close()
        self.p.wait(20)


def main() -> None:
    box("mkdir", "-p", FORM)
    box("rm", "-f", f"{FORM}/form.json")
    subprocess.run(["docker", "cp", "-q", str(HERE / "form_server.py"), f"{BOX}:{FORM}/"], check=True)
    # One left by an earlier check already has the port: it serves the same page.
    subprocess.run(["docker", "exec", "-d", BOX, "python3", f"{FORM}/form_server.py", FORM], check=True)
    t0 = time.time()
    s = Server()
    s.call("open_app", name=BROWSER)
    s.call("press_key", keys="ctrl+l")
    s.call("type_text", text="http://127.0.0.1:8765/\n")
    s.call("set_value", element=s.control("text field", "Full name"), text=WANTED["name"])
    s.call("set_value", element=s.control("text field", "Email"), text=WANTED["email"])
    s.call("set_value", element=s.control("combo box", "Country"), text=WANTED["country"])
    s.call("press", element=s.control("radio button", "Pro"))
    s.call("set_value", element=s.control("text area", "Notes"), text=WANTED["notes"])
    s.call("scroll", x=600, y=500, direction="down", amount=30)
    s.call("press", element=s.control("button", "Sign up"))
    s.close()
    sent = json.loads(box("cat", f"{FORM}/form.json"))
    wrong = {k: sent.get(k) for k, v in WANTED.items() if sent.get(k) != v}
    if wrong:
        sys.exit(f"the server got something else: {wrong}")
    print(f"{BROWSER}: the form arrived as filled, {time.time() - t0:.1f} s in all")


main()
