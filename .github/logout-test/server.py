# TEST ONLY. usage: server.py <empty folder>: starts a local Synapse with generated rooms and messages, and leaves it running.
import concurrent.futures as cf, hashlib, hmac, io, json, os, random, subprocess, sys, time, http.client, urllib.parse
root = os.path.abspath(sys.argv[1]); os.makedirs(root, exist_ok=True); PORT = 8008; rnd = random.Random(7)
cfg = f"""
server_name: "localhost"
pid_file: {root}/synapse.pid
listeners: [{{port: {PORT}, type: http, bind_addresses: ['127.0.0.1'], resources: [{{names: [client], compress: false}}]}}]
database: {{name: sqlite3, args: {{database: {root}/homeserver.db}}}}
log_config: "{root}/log.yaml"
media_store_path: {root}/media
registration_shared_secret: "local-test"
report_stats: false
macaroon_secret_key: "a"
form_secret: "b"
signing_key_path: "{root}/signing.key"
trusted_key_servers: []
suppress_key_server_warning: true
presence: {{enabled: false}}
rc_message: {{per_second: 10000, burst_count: 100000}}
rc_registration: {{per_second: 10000, burst_count: 100000}}
rc_login: {{address: {{per_second: 10000, burst_count: 100000}}, account: {{per_second: 10000, burst_count: 100000}}, failed_attempts: {{per_second: 10000, burst_count: 100000}}}}
rc_joins: {{local: {{per_second: 10000, burst_count: 100000}}, remote: {{per_second: 10000, burst_count: 100000}}}}
rc_joins_per_room: {{per_second: 10000, burst_count: 100000}}
rc_invites: {{per_room: {{per_second: 10000, burst_count: 100000}}, per_user: {{per_second: 10000, burst_count: 100000}}, per_issuer: {{per_second: 10000, burst_count: 100000}}}}
rc_room_creation: {{per_second: 10000, burst_count: 100000}}
rc_presence: {{per_user: {{per_second: 10000, burst_count: 100000}}}}
"""
open(f"{root}/homeserver.yaml", "w").write(cfg)
open(f"{root}/log.yaml", "w").write("version: 1\nhandlers: {f: {class: logging.FileHandler, filename: %s/synapse.log, level: WARNING}}\nroot: {level: WARNING, handlers: [f]}\n" % root)
subprocess.run([sys.executable, "-m", "synapse.app.homeserver", "-c", f"{root}/homeserver.yaml", "--generate-keys"], check=True)
kw = dict(stdout=open(f"{root}/out.txt", "wb"), stderr=subprocess.STDOUT, start_new_session=True)
server = subprocess.Popen([sys.executable, "-m", "synapse.app.homeserver", "-c", f"{root}/homeserver.yaml"], **kw)
def call(method, path, body=None, token=None, ctype="application/json"):
    c = http.client.HTTPConnection("127.0.0.1", PORT, timeout=60)
    data = body if isinstance(body, bytes) else (json.dumps(body).encode() if body is not None else None)
    c.request(method, path, data, {"Content-Type": ctype, **({"Authorization": "Bearer " + token} if token else {})})
    r = c.getresponse(); out = json.loads(r.read() or b"{}"); c.close()
    if r.status >= 400: raise RuntimeError(f"{method} {path}: {r.status} {out}")
    return out
t0 = time.time()
while True:
    try: call("GET", "/_matrix/client/versions"); break
    except (OSError, RuntimeError):
        if time.time() > t0 + 60 or server.poll() is not None: print(open(f"{root}/out.txt").read()[-3000:]); sys.exit("Synapse didn't start")
        time.sleep(0.3)
print(f"Synapse is up after {time.time()-t0:.0f}s")
def register(name, admin=False):
    nonce = call("GET", "/_synapse/admin/v1/register")["nonce"]
    mac = hmac.new(b"local-test", "\0".join([nonce, name, "test-password", "admin" if admin else "notadmin"]).encode(), hashlib.sha1).hexdigest()
    return call("POST", "/_synapse/admin/v1/register", {"nonce": nonce, "username": name, "password": "test-password", "admin": admin, "mac": mac})["access_token"]
from PIL import Image, ImageDraw
def picture(w, h, seed, fmt="PNG"):
    q = random.Random(seed); im = Image.new("RGB", (w, h), tuple(q.randrange(40, 220) for _ in range(3))); d = ImageDraw.Draw(im)
    for _ in range(14): x, y = q.randrange(w), q.randrange(h); d.ellipse([x, y, x + q.randrange(10, w // 2), y + q.randrange(10, h // 2)], fill=tuple(q.randrange(256) for _ in range(3)))
    b = io.BytesIO(); im.save(b, fmt, **({"quality": 88} if fmt == "JPEG" else {})); return b.getvalue()
def upload(tok, data, ctype): return call("POST", "/_matrix/media/v3/upload?filename=pic", data, tok, ctype)["content_uri"]
names = ["alice", "bob", "carol", "dave", "erin", "frank", "grace", "heidi", "ivan"]
tok = {n: register(n) for n in names}
open(f"{root}/admin_token", "w").write(register("admin", True))
for i, n in enumerate(names):
    uid = urllib.parse.quote(f"@{n}:localhost")
    call("PUT", f"/_matrix/client/v3/profile/{uid}/displayname", {"displayname": n.capitalize() + " Tester"}, tok[n])
    call("PUT", f"/_matrix/client/v3/profile/{uid}/avatar_url", {"avatar_url": upload(tok[n], picture(256, 256, i), "image/png")}, tok[n])
words = "matrix client room message sync timeline widget robrix makepad encryption homeserver thread reply avatar render layout shader release update install package linux windows".split()
def sentence(n): return " ".join(rnd.choice(words) for _ in range(n)).capitalize() + "."
txn = [0]
def send(room, who, content, etype="m.room.message"):
    txn[0] += 1; return call("PUT", f"/_matrix/client/v3/rooms/{urllib.parse.quote(room)}/send/{etype}/t{txn[0]}{who}", content, tok[who])["event_id"]
def make_room(title, members, i):
    st = [{"type": "m.room.avatar", "state_key": "", "content": {"url": upload(tok["bob"], picture(128, 128, 1000 + i), "image/png")}}] if i % 3 else []
    room = call("POST", "/_matrix/client/v3/createRoom", {"name": title, "preset": "public_chat", "topic": sentence(9), "initial_state": st}, tok["bob"])["room_id"]
    for m in members:
        if m != "bob": call("POST", f"/_matrix/client/v3/join/{urllib.parse.quote(room)}", {}, tok[m])
    return room
def small(i):
    q = random.Random(i); room = make_room(f"Room {i:02} " + q.choice(words), ["alice", "carol", "dave"], i)
    for k in range(6): send(room, q.choice(["bob", "carol", "dave"]), {"msgtype": "m.text", "body": f"{k}: " + sentence(q.randrange(3, 14))})
with cf.ThreadPoolExecutor(6) as ex: list(ex.map(small, range(60)))
big = make_room("Big room", names, 999); pics = [upload(tok["carol"], picture(900, 560, 50 + i, "JPEG"), "image/jpeg") for i in range(12)]; ids = []
for i in range(700):
    who = rnd.choice(names[1:]); kind = i % 14; body = sentence(rnd.randrange(4, 40)); c = {"msgtype": "m.text", "body": body}
    if kind == 1: c.update(format="org.matrix.custom.html", formatted_body=f"<strong>{sentence(3)}</strong> <em>{body}</em> <code>let x = {i};</code>")
    if kind == 3: c.update(format="org.matrix.custom.html", formatted_body="<ul>" + "".join(f"<li>{sentence(5)}</li>" for _ in range(4)) + "</ul><blockquote>" + body + "</blockquote>")
    if kind == 5: c.update(format="org.matrix.custom.html", formatted_body=f"<pre><code class=\"language-rust\">fn main() {{\n    let n = {i};\n    println!(\"{{n}}\");\n}}</code></pre>")
    if kind == 6: c["body"] = body + " 😀🎉🚀👍🏽 你好，世界 " + sentence(4) + " 日本語のテキスト"
    if kind == 8 and ids: c["m.relates_to"] = {"m.in_reply_to": {"event_id": rnd.choice(ids[-30:])}}
    if kind == 10: c = {"msgtype": "m.image", "body": f"picture{i}.jpg", "url": pics[i % 12], "info": {"w": 900, "h": 560, "mimetype": "image/jpeg", "size": 90000}}
    if kind == 12: c["body"] = "See https://example.org/page/%d and https://matrix.org for more. " % i + body
    ids.append(send(big, who, c))
    if kind in (2, 7, 11):
        for w in rnd.sample(names[1:], 3): send(big, w, {"m.relates_to": {"rel_type": "m.annotation", "event_id": ids[-1], "key": rnd.choice("👍❤️🎉😂")}}, "m.reaction")
    if i in (200, 400, 600): time.sleep(0.1)
print(f"61 rooms and {len(ids) + 360} messages after {time.time()-t0:.0f}s, server pid {server.pid}")
