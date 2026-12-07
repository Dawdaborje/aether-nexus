#!/usr/bin/env python3
"""The employee's leave self-service of the MyAether app, against a real server with the HRMS plugins (hr, hr_leave) installed:
sign in as an employee, see balances and leave types, ask for leave, see it, cancel it; then expenses, attendance and payslips. Plays the app's HTTP side (the engine's
own live check is crates/nexus_engine/examples/live.rs). Setup by hand, see the end of this file. AETHER_URL as for the e2e folder."""
import base64, hashlib, json, os, secrets, sys, urllib.error, urllib.request
from urllib.parse import parse_qs, urlparse

here = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.environ.get("AETHER_E2E", os.path.join(here, "../../aether/tests/e2e/api_tokens")))
import e2e_lib as L  # noqa: E402

API, REDIRECT = "/api/nexus/v1", "http://127.0.0.1:47123/cb"
check = L.check

def login(user):
    b = L.Browser(); b.call("GET", "/api/auth/methods"); b.call("POST", "/api/auth/login", {"username": user, "password": L.PASSWORD}); return b

def nx(method, path, token, body=None, headers=None):
    h = {"Content-Type": "application/json", "Authorization": f"Bearer {token}", **(headers or {})}
    req = urllib.request.Request(L.BASE + API + path, data=json.dumps(body).encode() if body is not None else None, method=method, headers=h)
    try:
        with urllib.request.urlopen(req) as r:
            return r.status, json.loads(r.read() or b"null")
    except urllib.error.HTTPError as e:
        raw = e.read()
        return e.code, (json.loads(raw) if raw else None)

def app_token(browser):
    verifier = secrets.token_urlsafe(48)
    challenge = base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).rstrip(b"=").decode()
    _, body = browser.call("POST", API + "/auth/authorize", {"code_challenge": challenge, "redirect_uri": REDIRECT, "state": "s"})
    code = parse_qs(urlparse(body["redirect"]).query)["code"][0]
    pub = base64.b64encode(bytes.fromhex("58" + "66" * 31)).decode()
    req = urllib.request.Request(L.BASE + API + "/auth/token", method="POST", headers={"Content-Type": "application/json"}, data=json.dumps({
        "grant_type": "authorization_code", "code": code, "code_verifier": verifier, "redirect_uri": REDIRECT,
        "device": {"name": "hrms check " + L.RUN, "platform": "linux", "app_version": "0.1.0", "public_key": pub}}).encode())
    return json.loads(urllib.request.urlopen(req).read())["access_token"]

owner, bob = login("owner"), login("bob")
bob_id = (lambda m: m.get("id") or m.get("user", {}).get("id"))(bob.call("GET", "/api/auth/me")[1])
call = lambda b, fn, body=None: b.call("POST", f"/api/plugins/{fn}", body or {})[1]

# --- setup, as HR: bob is an employee with ten days of annual leave
employee = call(bob, "hr/my_employee")
if not employee:
    employee = call(owner, "hr/hire_employee", {"first_name": "Bob", "last_name": "Test", "email": f"bob+{L.RUN}@test.local"})
    call(owner, "hr/link_user", {"employee": employee["id"], "user": bob_id})
    annual = next(t for t in call(owner, "hr_leave/list_leave_types") if t["code"] == "ANNUAL")
    call(owner, "hr_leave/allocate_leave", {"employee": employee["id"], "leave_type": annual["id"], "days": "10", "valid_from": "2026-01-01", "valid_to": "2026-12-31"})
check("(setup) bob is an employee", bool(call(bob, "hr/my_employee")), employee)

# --- the app
token = app_token(bob)
code, cat = nx("GET", "/catalog", token)
ids = [p["id"] for p in cat["pages"]] if code == 200 else []
check("the catalog offers the leave pages to an employee", "hr_leave.leave_self" in ids and "hr_leave.leave_ask" in ids, ids)
code, page = nx("GET", "/pages/hr_leave.leave_self", token)
check("the leave page opens, and says what it calls", code == 200 and {d["operation"] for d in page["data"]} == {"my_balances", "my_leave", "cancel_my_leave"}, (code, page))
code, bal = nx("GET", "/pages/hr_leave.leave_self/data/balances", token)
annual = [b for b in bal["data"] if b.get("name") == "Annual leave"] if code == 200 else []
check("balances: the employee's own, with the declared fields only", len(annual) == 1 and float(annual[0]["available"]) == 10 and set(annual[0]) <= {"leave_type", "name", "allocated", "spent", "pending", "available", "expiring_soon"}, (code, bal))
code, types = nx("GET", "/pages/hr_leave.leave_ask/data/types", token)
annual_id = next((t["id"] for t in types["data"] if t["name"] == "Annual leave"), None) if code == 200 else None
check("leave types for the picker (id and name only)", annual_id and all(set(t) <= {"id", "name"} for t in types["data"]), (code, types))

code, pre = nx("GET", f"/pages/hr_leave.leave_ask/data/preview?leave_type={annual_id}&start_date=2026-12-14&end_date=2026-12-15", token)
check("a leave can be previewed before asking: what it would cost, by the plugin's own rules", code == 200 and len(pre["data"]) == 1 and float(pre["data"][0]["days"]) > 0, (code, pre))
code, _ = nx("GET", f"/pages/hr_leave.leave_ask/data/preview?leave_type={annual_id}&start_date=14-12-2026", token)
check("a preview input of the wrong type is refused", code == 422, code)
code, _ = nx("GET", f"/pages/hr_leave.leave_ask/data/preview?employee=x", token)
check("and so is one the plugin did not declare", code == 422, code)

ask = {"input": {"leave_type": annual_id, "start_date": "2026-12-14", "end_date": "2026-12-15", "reason": f"hrms check {L.RUN}"}}
code, _ = nx("POST", "/pages/hr_leave.leave_ask/actions/submit", token, ask)
check("asking for leave needs an Idempotency-Key", code == 422, code)
code, made = nx("POST", "/pages/hr_leave.leave_ask/actions/submit", token, ask, {"Idempotency-Key": "ask-" + L.RUN})
req_id = made["data"]["id"] if code == 200 else None
check("asking for leave runs the plugin's own request_leave as the employee", code == 200 and req_id and made["data"]["state"] in ("pending", "approved", "requested", "submitted"), (code, made))
code, again = nx("POST", "/pages/hr_leave.leave_ask/actions/submit", token, ask, {"Idempotency-Key": "ask-" + L.RUN})
check("a retry with the same key is answered, not asked twice", code == 200 and again == made, (code, again))
code, mine = nx("GET", "/pages/hr_leave.leave_self/data/requests", token)
check("the request is in my requests, once", code == 200 and sum(r["id"] == req_id for r in mine["data"]) == 1, (code, mine))
code, bal = nx("GET", "/pages/hr_leave.leave_self/data/balances", token)
held = next((b for b in bal["data"] if b["name"] == "Annual leave"), {})
check("and the days are held against the balance, by the plugin's rules", float(held.get("pending", 0)) > 0 or float(held.get("available", 10)) < 10, held)

bad = {"input": {**ask["input"], "employee": "someone else"}}
code, _ = nx("POST", "/pages/hr_leave.leave_ask/actions/submit", token, bad, {"Idempotency-Key": "ask-b-" + L.RUN})
check("the app cannot ask for leave on someone else's behalf (`employee` is not an input)", code == 422, code)
code, body = nx("POST", "/pages/hr_leave.leave_ask/actions/submit", token, {"input": {**ask["input"], "leave_type": "mdl_nothing:none"}}, {"Idempotency-Key": "ask-c-" + L.RUN})
check("a refusal of the plugin comes back as its own message", code == 422 and body["error"]["message"], (code, body))

code, done = nx("POST", "/pages/hr_leave.leave_self/actions/cancel_request", token, {"id": req_id}, {"Idempotency-Key": "cancel-" + L.RUN})
check("cancelling the row's request goes through the plugin's cancel_leave", code == 200 and done["data"]["state"] in ("cancelled", "canceled"), (code, done))
code, bal = nx("GET", "/pages/hr_leave.leave_self/data/balances", token)
check("and the held days are given back", float(next(b for b in bal["data"] if b["name"] == "Annual leave")["available"]) == 10, bal)

# --- the same employee's expenses, attendance and payslips
for page_id in ("hr_expense.reports", "hr_expense.report_new", "hr_attendance.attendance_self", "hr_payroll.payslips"):
    check(f"the catalog offers {page_id}", page_id in [p["id"] for p in nx("GET", "/catalog", token)[1]["pages"]], page_id)
code, made = nx("POST", "/pages/hr_expense.report_new/actions/save", token, {"input": {"purpose": f"Trip {L.RUN}"}}, {"Idempotency-Key": "rep-" + L.RUN})
report = made["data"] if code == 200 else {}
check("a new expense report is created by the plugin's create_report", code == 200 and report.get("number") and report.get("state") == "draft", (code, made))
code, reports = nx("GET", "/pages/hr_expense.reports/data/reports", token)
check("it is in my reports", code == 200 and any(r["id"] == report.get("id") for r in reports["data"]) and all(set(r) <= {"id", "number", "purpose", "state", "claimed_total", "net_payable"} for r in reports["data"]), (code, reports))
code, sent = nx("POST", "/pages/hr_expense.reports/actions/send_row", token, {"id": report.get("id")}, {"Idempotency-Key": "send-" + L.RUN})
check("sending an empty report is refused by the plugin's own rules, with its message", code == 422 and sent["error"]["message"], (code, sent))
code, punch = nx("POST", "/pages/hr_attendance.attendance_self/actions/punch_now", token, {"input": {"direction": "in"}}, {"Idempotency-Key": "punch-" + L.RUN})
check("a punch is recorded by the plugin's punch, place and time taken by the server", code == 200 and "punch" in punch["data"], (code, punch))
code, days = nx("GET", "/pages/hr_attendance.attendance_self/data/days?from=2026-12-01&to=2026-12-31", token)
check("my attendance days answer for a date range", code == 200 and all(set(r) <= {"id", "work_date", "status", "first_in", "last_out", "worked_min", "late_min"} for r in days["data"]), (code, days))
code, _ = nx("GET", "/pages/hr_attendance.attendance_self/data/days?from=tomorrow", token)
check("and refuse a date that is not one", code == 422, code)
code, slips = nx("GET", "/pages/hr_payroll.payslips/data/slips", token)
check("payslips answer (none yet), never the lines they were worked out from", code == 200 and slips["data"] == [], (code, slips))

# someone who is not an employee gets nothing, and cannot cancel what is not theirs
other = app_token(owner)
code, mine_o = nx("GET", "/pages/hr_leave.leave_self/data/requests", other)
check("a person who is not an employee sees no requests", code == 200 and mine_o["data"] == [], (code, mine_o))
code, body = nx("POST", "/pages/hr_leave.leave_self/actions/cancel_request", other, {"id": req_id}, {"Idempotency-Key": "cancel-o-" + L.RUN})
check("and cannot cancel the employee's request", code in (403, 404, 422), (code, body))

print(f"{len(L.failures)} failure(s)")
sys.exit(1 if L.failures else 0)

# Setup: an instance made by aether/tests/e2e/api_tokens/setup.sh and ./serve.sh, then
#   aether -c aether.toml --load-plugins plugins/borjestech/base ; --load-plugins plugins/borjestech/hrms
#   --install-plugin <company country party currency calendar hr hr_compensation hr_config hr_leave> --org tok_org
#   --grant-role hr.hr_manager / hr.hr_user / hr_leave.leave_admin --username owner --org tok_org
