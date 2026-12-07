#!/usr/bin/env python3
"""Runs the engine (crates/nexus_engine/examples/live.rs) against a real Aether server and plays the browser for it.
Needs the throwaway instance of aether/tests/e2e/api_tokens (setup.sh, serve.sh). AETHER_URL as for that folder's scripts."""
import os, subprocess, sys
from urllib.parse import parse_qs, urlparse

here = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.environ.get("AETHER_E2E", os.path.join(here, "../../aether/tests/e2e/api_tokens")))
import e2e_lib  # noqa: E402

browser = e2e_lib.Browser()
browser.call("GET", "/api/auth/methods")  # sets the CSRF cookie
code, body = browser.call("POST", "/api/auth/login", {"username": e2e_lib.USER, "password": e2e_lib.PASSWORD})
print("web login:", code)
me = browser.call("GET", "/api/auth/me")[1] or {}
owner_id = me.get("id") or me.get("user", {}).get("id")
proc = subprocess.Popen(["cargo", "run", "-q", "-p", "nexus_engine", "--example", "live", "--", e2e_lib.BASE, owner_id], cwd=os.path.join(here, ".."),
                        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
failed = False
for line in proc.stdout:
    line = line.rstrip()
    if line.startswith("SIGNIN "):
        q = parse_qs(urlparse(line[7:]).query)
        status, answer = browser.call("POST", "/api/nexus/v1/auth/authorize", {"code_challenge": q["code_challenge"][0], "redirect_uri": q["redirect_uri"][0], "state": q["state"][0]})
        print("authorize:", status)
        proc.stdin.write(answer["redirect"] + "\n"); proc.stdin.flush()
        continue
    print(line)
    failed |= line.startswith("FAIL")
sys.exit(1 if failed or proc.wait() else 0)
