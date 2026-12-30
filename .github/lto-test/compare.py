# TEST ONLY. usage: compare.py <results folder> <rounds> <name>=<robrix program> [<name>=<robrix program>]
# Runs each build through the main screens (fresh login to logout) against the local server, then compares CPU use and memory.
import http.client, json, os, re, shutil, statistics as st, subprocess, sys, time, urllib.parse
import psutil
out, rounds, builds = os.path.abspath(sys.argv[1]), int(sys.argv[2]), [a.split("=", 1) for a in sys.argv[3:]]
os.makedirs(out, exist_ok=True); HS = "http://127.0.0.1:8008"; WIN = sys.platform == "win32"; results = {}
class Remote:
    def __init__(self, port): self.port = port
    def get(self, route, **q):
        c = http.client.HTTPConnection("127.0.0.1", self.port, timeout=60); c.request("GET", route + ("?" + urllib.parse.urlencode(q) if q else ""))
        r = c.getresponse(); b = r.read(); c.close()
        try: return json.loads(b)
        except ValueError: return {"text": b.decode("utf8", "replace")}
    def snap(self, q=""): return self.get("/snap", q=q).get("s", [])
    def find(self, i): return [s for s in self.snap(i) if s["i"] == i]
    def click(self, x, y): self.get("/m", k="move", x=x, y=y, wait=1); self.get("/click", x=x, y=y, wait=1)
    def click_on(self, s): x, y, w, h = s["r"]; self.click(x + w / 2, y + h / 2)
    def key(self, c): self.get("/k", k="down", c=c); self.get("/k", k="up", c=c, wait=1)
    def grab(self, name):
        r = {}
        for _ in range(8):
            try: r = self.get("/g", scale=0.5)
            except OSError as e: r = {"err": str(e)}
            if "png" in r: shutil.copy(r["png"], os.path.join(out, name + ".png")); return True
            time.sleep(0.5)
        print("INFO no picture", name, str(r)[:120]); return False
def wait_for(cond, seconds, every=0.2):
    end = time.time() + seconds
    while time.time() < end:
        try:
            v = cond()
            if v: return v
        except (OSError, KeyError, IndexError): pass
        time.sleep(every)
def start(exe, home, log_path, login):
    env = {**os.environ, "MAKEPAD_REMOTE": "on", "NO_PROXY": "127.0.0.1"}
    if not WIN: env.update(HOME=home); [env.pop(k, None) for k in ("XDG_DATA_HOME", "XDG_CACHE_HOME", "XDG_CONFIG_HOME")]; os.makedirs(home, exist_ok=True)
    if sys.platform == "darwin":
        assert "/scratchpad/testapps/" in os.path.realpath(exe); env.update(CFFIXED_USER_HOME=home, MAKEPAD_HIDE_WINDOWS="1", TMPDIR=home + "/tmp/"); os.makedirs(home + "/tmp", exist_ok=True)
    p = subprocess.Popen([exe] + (["@alice:localhost", "test-password", HS] if login else []), stdout=open(log_path, "wb"), stderr=subprocess.STDOUT, env=env, cwd=os.path.dirname(exe))
    t0 = time.time(); text = lambda: open(log_path, encoding="utf8", errors="replace").read()
    m = wait_for(lambda: re.search(r"listening on 127\.0\.0\.1:(\d+)", text()), 90, 0.02)
    if not m: p.kill(); print(text()[-4000:]); raise SystemExit(f"FAIL {exe} didn't start (exit code {p.poll()})")
    return p, Remote(int(m[1])), t0, text
def cpu(p):
    ps = psutil.Process(p.pid); c = ps.cpu_times(); th = ps.threads() if sys.platform != "darwin" else []
    main = next((t for t in th if t.id == p.pid), th[0] if th else None)
    return c.user + c.system, (main.user_time + main.system_time) if main else 0
def memory(p):
    ps = psutil.Process(p.pid)
    try: return ps.memory_full_info().uss / 1e6
    except psutil.Error: return ps.memory_info().rss / 1e6
def stop(p, r):
    try: r.get("/quit")
    except OSError: pass
    try: return p.wait(40)
    except subprocess.TimeoutExpired: p.kill(); return "had to be killed"
def upper_edge(r): return max([s["r"][1] for s in r.snap("DockTab") if s["ty"] == "DockTab" and s["r"][1] > 200] or [9999])
def texts(r): y = upper_edge(r); return [s["t"] for s in r.snap("") if s["i"] in ("pt_label", "html") and s["r"][0] > 387 and s["r"][1] < y and s.get("t")]
def room_rows(r): return [s for s in r.snap("room_name") if s["i"] == "room_name" and s["r"][0] < 380]
def open_room(r, title):
    box = [s for s in r.snap("text_input") if s["i"] == "text_input" and s["r"][1] < 60][0]; r.click_on(box); r.get("/k", t=title, wait=1)
    row = wait_for(lambda: [s for s in room_rows(r) if (s.get("t") or "").startswith(title)], 10); n = len(room_rows(r)); r.click_on(row[0]); time.sleep(0.2); r.click_on(box)
    for _ in title: r.key("Backspace")
    return n
def fresh_start():
    # On Windows, every build shares one data folder. This only runs on GitHub's throwaway machine.
    if WIN and os.environ.get("GITHUB_ACTIONS") == "true":
        for base in ("APPDATA", "LOCALAPPDATA"): shutil.rmtree(os.path.join(os.environ[base], "robius"), ignore_errors=True)
def functional(name, exe, home):
    fresh_start()
    done = []
    def check(what, ok, note=""): done.append(bool(ok)); print(("PASS " if ok else "FAIL ") + what + (f"  ({note})" if note else ""), flush=True); return ok
    lp = os.path.join(out, name + "_test.log"); p, r, t0, text = start(exe, home, lp, True); check("starts", True, f"{time.time()-t0:.1f}s"); code = None
    try:
        ok = wait_for(lambda: r.find("synced_icon") and len(room_rows(r)) >= 5, float(os.environ.get("LOGIN_WAIT", 120))); check("logs in, syncs and lists rooms", ok, f"{time.time()-t0:.1f}s, CPU {cpu(p)[0]:.1f}s")
        if not ok:
            for q in ("/s", "/snap", "/activity", "/log?n=15"):
                try: print("DIAG", q, json.dumps(r.get(q))[:1500], flush=True)
                except Exception as e: print("DIAG", q, repr(e), flush=True)
            r.grab(name + "_failed"); return sum(done), len(done) + 1
        time.sleep(1); n = open_room(r, "Big room"); check("typing filters the room list", n == 1, f"{n} left"); check("the full list comes back", wait_for(lambda: len(room_rows(r)) >= 5, 10))
        check("the big room shows messages", wait_for(lambda: len(texts(r)) >= 1, 40)); time.sleep(1.5); r.grab(name + "_room"); seen = set(); t = time.time()
        while len(seen) < 60 and time.time() < t + 60:
            for _ in range(8): r.get("/m", k="scroll", x=830, y=250, dy=-120, wait=1)
            seen.update(x[:80] for x in texts(r))
        check("scrolling back loads older messages", len(seen) >= 60, f"{len(seen)} different ones in {time.time()-t:.0f}s"); time.sleep(1); r.grab(name + "_scrolled")
        open_room(r, "Room 07"); check("a second room shows messages", wait_for(lambda: len(texts(r)) >= 1, 30)); time.sleep(0.5)
        r.click_on([s for s in r.find("emoji_button")][0]); ok = wait_for(lambda: r.snap("emoji_picker") or r.snap("EmojiPicker"), 10); time.sleep(1); check("the emoji picker opens", ok); r.grab(name + "_emoji"); r.get("/k", t="cat", wait=1); time.sleep(0.6); r.grab(name + "_emoji_cat"); r.key("Escape"); time.sleep(0.4)
        r.click_on(r.find("profile_icon")[0]); time.sleep(1); pages = 0
        for tab in ["account", "appearance", "messaging", "media", "notifications", "privacy", "rooms", "encryption", "about"]:
            b = r.find(tab + "_button"); pages += bool(b)
            if b: r.click_on(b[0]); time.sleep(0.5); r.grab(f"{name}_settings_{tab}")
        check("all 9 settings pages open", pages == 9, f"{pages}"); r.click_on(r.find("account_button")[0]); time.sleep(0.5)
        for _ in range(80):
            b = r.find("logout_button")
            if b and b[0]["r"][1] + b[0]["r"][3] < 760: break
            r.get("/m", k="scroll", x=660, y=500, dy=120, wait=1)
        r.click_on(b[0]); c = wait_for(lambda: r.find("confirm_button"), 10)
        if check("asks before logging out", c and "delete" not in (c[0].get("t") or "").lower(), c and c[0].get("t")): r.click_on(c[0]); check("logs out to the login screen", wait_for(lambda: r.snap("LoginScreen") or r.snap("login_screen"), 40)); time.sleep(1); r.grab(name + "_logged_out")
    finally: code = stop(p, r)
    check("quits cleanly", code == 0, f"exit code {code}"); bad = sorted({l[:200] for l in text().splitlines() if "panicked" in l or l.startswith("[E]")}); check("no crash in the log", not any("panicked" in b for b in bad))
    for b in bad[:6]: print("LOG", b)
    print(f"{name}: {sum(done)}/{len(done)} passed", flush=True); return sum(done), len(done)
def perf(name, exe, home, warm=False):
    p, r, t0, _ = start(exe, home, os.path.join(out, name + "_perf.log"), warm)
    try:
        assert wait_for(lambda: r.find("synced_icon") and len(room_rows(r)) >= 5, 120), "didn't sync"
        if warm: open_room(r, "Big room"); wait_for(lambda: texts(r), 30); [(r.get("/m", k="scroll", x=830, y=250, dy=-120, wait=1), i % 10 or time.sleep(0.05)) for i in range(900)]; time.sleep(4); return
        a = cpu(p); up = time.time() - t0; tab = [s for s in r.snap("DockTab") if s["ty"] == "DockTab" and "Big room" in (s.get("t") or "")]; r.click_on(tab[0]) if tab else open_room(r, "Big room")
        wait_for(lambda: texts(r), 30); time.sleep(1.5); [r.get("/m", k="scroll", x=830, y=250, dy=900, wait=1) for _ in range(40)]; time.sleep(1); b = cpu(p); t = time.time(); n = 0
        for dy in ([-40] * 150 + [40] * 150) * 2: r.get("/m", k="scroll", x=830, y=250, dy=dy, wait=1); n += 1
        c = cpu(p); wall = time.time() - t; time.sleep(0.5); d = cpu(p)
        for i in range(10, 22): open_room(r, f"Room {i}")
        time.sleep(1); e = cpu(p)
        return {"start until synced: CPU ms": a[0] * 1000, "start until synced: time ms": up * 1000, "scrolling: CPU ms per frame": (c[0] - b[0]) * 1000 / n, "scrolling: main thread ms per frame": (c[1] - b[1]) * 1000 / n, "scrolling: time ms per frame": wall * 1000 / n, "opening a room: CPU ms": (e[0] - d[0]) * 1000 / 12, "opening a room: main thread ms": (e[1] - d[1]) * 1000 / 12, "memory MB": memory(p)}
    finally: stop(p, r)
home = os.path.join(out, "home"); ok = True
for name, exe in ([] if os.environ.get("SKIP_TEST") else builds):
    print(f"\n=== {name}: {exe} ({os.path.getsize(exe)/1e6:.1f} MB)", flush=True); a, b = functional(name, os.path.abspath(exe), home + "_" + name); ok &= a == b
if rounds:
    fresh_start(); perf("warmup", os.path.abspath(builds[0][1]), home, warm=True); res = {n: [] for n, _ in builds}
    for i in range(rounds):
        for n, exe in (builds if i % 2 == 0 else builds[::-1]): res[n].append(perf(n, os.path.abspath(exe), home)); print(n, {k.split(":")[-1].strip() if 0 else k: round(v, 2) for k, v in res[n][-1].items()}, flush=True)
    print(f"\n{'median of ' + str(rounds):38}" + "".join(f"{n:>12}" for n, _ in builds) + f"{'change':>10}   spread within a build")
    for k in res[builds[0][0]][0]:
        v = [[x[k] for x in res[n]] for n, _ in builds]; m = [st.median(x) for x in v]
        if m[0]: print(f"{k:38}" + "".join(f"{x:12.2f}" for x in m) + (f"{(m[1]/m[0]-1)*100:+9.1f}%" if len(m) == 2 else "") + "   " + ", ".join(f"±{(max(x)-min(x))/2/st.median(x)*100:.0f}%" for x in v))
    json.dump(res, open(os.path.join(out, "perf.json"), "w"))
sys.exit(0 if ok else 1)
