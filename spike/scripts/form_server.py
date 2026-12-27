"""Local signup form for the hard task suite: serves http://127.0.0.1:8765/ and writes each
submission to <sandbox>/form.json. Usage: form_server.py <sandbox dir>"""

import json
import socketserver
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from urllib.parse import parse_qs

OUT = Path(sys.argv[1]).expanduser() / "form.json"
COUNTRIES = ["Austria", "Belgium", "Croatia", "Denmark", "Finland", "France", "Germany", "Greece",
             "Ireland", "Italy", "Netherlands", "Norway", "Poland", "Portugal", "Spain", "Sweden",
             "Switzerland", "United Kingdom"]
PAGE = """<!doctype html><html><head><meta charset="utf-8"><title>Workshop signup</title>
<style>body{font:15px -apple-system;max-width:640px;margin:30px auto}label{display:block;margin:12px 0 4px}
input[type=text],input[type=email],input[type=number],select,textarea{width:100%%;padding:6px;font:inherit}
fieldset{margin-top:12px}</style></head><body>
<h1>Workshop signup</h1>
<form method="post" action="/submit">
<label for="name">Full name</label><input type="text" id="name" name="name">
<label for="email">Email</label><input type="email" id="email" name="email">
<label for="country">Country</label><select id="country" name="country"><option value="">Choose…</option>%s</select>
<fieldset><legend>Plan</legend>
<label><input type="radio" name="plan" value="free"> Free</label>
<label><input type="radio" name="plan" value="pro"> Pro</label>
<label><input type="radio" name="plan" value="team"> Team</label></fieldset>
<label for="seats">Seats</label><input type="number" id="seats" name="seats" min="1" max="50" value="1">
<label><input type="checkbox" name="newsletter" value="yes"> Send me the newsletter</label>
<label for="notes">Notes</label><textarea id="notes" name="notes" rows="3"></textarea>
<p><button type="submit">Sign up</button></p></form></body></html>""" % "".join(
    f'<option value="{c}">{c}</option>' for c in COUNTRIES)


class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def _send(self, body: str):
        data = body.encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        self._send(PAGE)

    def do_POST(self):
        raw = self.rfile.read(int(self.headers.get("Content-Length", 0))).decode()
        fields = {k: v[0] for k, v in parse_qs(raw, keep_blank_values=True).items()}
        OUT.write_text(json.dumps(fields, indent=1))
        self._send("<!doctype html><title>Thanks</title><h1>Thanks, you are signed up.</h1>")


# One thread per connection: a browser that keeps one open made the next browser wait for ever.
class Server(socketserver.ThreadingMixIn, HTTPServer):
    daemon_threads = True

    def server_bind(self):
        # HTTPServer.server_bind does a reverse DNS lookup (getfqdn) that can hang in a VM.
        socketserver.TCPServer.server_bind(self)
        self.server_name, self.server_port = "localhost", self.server_address[1]


Server(("127.0.0.1", 8765), H).serve_forever()
