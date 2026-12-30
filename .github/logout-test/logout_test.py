# TEST ONLY. usage: logout_test.py <results folder> <test server folder> <number of logouts> <name>=<robrix program>...
# Checks what Robrix says after logging out, and after its token is revoked, using compare.py's helpers.
import http.client, json, os, re, shutil, subprocess, sys, time

here, my_args = os.path.dirname(os.path.abspath(__file__)), sys.argv[1:]
sys.argv = [sys.argv[0], my_args[0], "0"]
exec(open(os.path.join(here, "compare.py")).read().split("\nhome = os.path.join(out")[0])
# The helpers set some of these too, so this comes after them.
out, server_dir, rounds, builds = os.path.abspath(my_args[0]), my_args[1], int(my_args[2]), [a.split("=", 1) for a in my_args[3:]]
HS = "http://127.0.0.1:8009"
FAIL_FILE = os.path.join(out, "fail_logout")
if os.path.exists(FAIL_FILE): os.remove(FAIL_FILE)
proxy = subprocess.Popen([sys.executable, os.path.join(here, "slow_proxy.py"), FAIL_FILE])
admin_token = open(os.path.join(server_dir, "admin_token")).read().strip()
INVALID, results = "no longer valid", []


def check(what, ok, note=""):
    results.append(bool(ok)); print(("PASS " if ok else "FAIL ") + what + (f"  ({note})" if note else ""), flush=True); return ok


def all_text(r): return " | ".join(s["t"].replace("\n", " ") for s in r.snap("") if s.get("t"))


def on_login_screen(r): return bool(r.find("login_button") or r.find("user_id_input"))


def is_synced(r): return r.find("synced_icon") and len(room_rows(r)) >= 5


def fresh(name, exe, tag):
    home = os.path.join(out, f"home_{name}_{tag}"); log_path = os.path.join(out, f"{name}_{tag}.log")
    if os.environ.get("QUIET_STATE"):
        d = f"{home}/Library/Application Support/rs.robius.robrix/alice_localhost/persistent_state"; os.makedirs(d); shutil.copy(os.environ["QUIET_STATE"], d + "/latest_app_state.json")
    p, r, _, log = start(exe, home, log_path, True)
    assert wait_for(lambda: is_synced(r), 60), "didn't sync"
    return p, r, home, log


def press_log_out(r):
    r.click_on(r.find("profile_icon")[0]); time.sleep(0.5)
    b = r.find("account_button"); b and r.click_on(b[0]); time.sleep(0.2)
    for _ in range(80):
        b = r.find("logout_button")
        if b and b[0]["r"][1] + b[0]["r"][3] < 760: break
        r.get("/m", k="scroll", x=660, y=500, dy=120, wait=1)
    r.click_on(b[0]); c = wait_for(lambda: r.find("confirm_button"), 10)
    assert "delete" not in (c[0].get("t") or "").lower()
    return c[0]


def revoke_token(home):
    paths = [os.path.join(d, f) for d, _, fs in os.walk(home) for f in fs if f == "session"]
    device = json.load(open(paths[0]))["user_session"]["device_id"]
    c = http.client.HTTPConnection("127.0.0.1", 8008, timeout=30)
    c.request("DELETE", f"/_synapse/admin/v2/users/%40alice%3Alocalhost/devices/{device}", headers={"Authorization": "Bearer " + admin_token})
    status = c.getresponse().status; assert status == 200, status


def shown_within(r, text, seconds): return wait_for(lambda: text in all_text(r), seconds, 0.1)


for name, exe in builds:
    exe = os.path.abspath(exe); print(f"\n=== {name}", flush=True); wrong = 0
    for i in range(rounds):
        p, r, home, log = fresh(name, exe, f"logout{i}")
        r.click_on(press_log_out(r)); assert wait_for(lambda: on_login_screen(r), 40), "never got to the login screen"
        bad = bool(shown_within(r, INVALID, 3)); wrong += bad
        if bad and wrong == 1: r.grab(f"{name}_after_logout")
        if i == rounds - 1:
            time.sleep(3)  # until the logout dialog is gone too
            rejected = sum("M_UNKNOWN_TOKEN" in l for l in log().splitlines()); print(f"INFO requests rejected during the last logout: {rejected}")
            ok = [s for s in r.snap("") if s["ty"] == "Button" and (s.get("t") or "").strip() == "Okay"]
            if ok: r.click_on(ok[0]); time.sleep(0.6)
            for wid, text in (("homeserver_input", HS), ("user_id_input", "@alice:localhost"), ("password_input", "test-password")):
                w = [s for s in r.snap(wid) if s["i"] == wid]; r.click_on(w[0]); r.get("/k", t=text, wait=1); time.sleep(0.2)
            time.sleep(2); r.click_on(r.find("login_button")[0]); again = wait_for(lambda: is_synced(r), 60)
            check("logging in again in the same window works", again); again or r.grab(f"{name}_second_login")
        code = stop(p, r); code == 0 or check("quits cleanly", False, code)
    check("no error after logging out", wrong == 0, f"wrong message after {wrong} of {rounds} logouts")

    p, r, home, log = fresh(name, exe, "revoked")
    revoke_token(home)
    try: open_room(r, "Room 09")  # causes a request, unless the login screen is already there
    except (IndexError, TypeError): pass
    check("a revoked token still asks to log in again", shown_within(r, INVALID, 45) and on_login_screen(r)); r.grab(f"{name}_revoked"); stop(p, r)

    p, r, home, log = fresh(name, exe, "revoked_during_failed_logout")
    confirm = press_log_out(r); open(FAIL_FILE, "w").close(); revoke_token(home); r.click_on(confirm)
    began = time.time(); ok = shown_within(r, INVALID, 110); took = time.time() - began; time.sleep(4); r.grab(f"{name}_revoked_during_failed_logout")
    check("so does one that's revoked while a logout fails", ok and on_login_screen(r), f"after {took:.0f}s"); os.remove(FAIL_FILE)
    lines = [re.sub(r"\x1b\[[0-9;]*m", "", l) for l in log().splitlines()]
    order = [("logout failed" if "-> Failed" in l else "token marked as expired") for l in lines if "-> Failed" in l or "Session token is no longer valid" in l]
    print("INFO order in the log:", order); stop(p, r)
    print("panics:", sum("panicked" in l for l in lines))
proxy.kill()
print(f"\n{sum(results)}/{len(results)} passed"); assert results, "nothing was tested"
