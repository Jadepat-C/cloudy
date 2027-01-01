#!/usr/bin/env python3
"""End-to-end check against a real server on a throwaway database. Needs dev/compose.yaml up and `cargo build`.
Usage: python3 tests/e2e.py [big-upload-size-in-MB]"""
import urllib.parse, base64, hashlib, http.client, http.server, io, json, os, re, shutil, signal, socket, subprocess, sys, tempfile, threading, time, hmac, struct, zipfile, zlib

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PORT, ORIGIN, DB = 8091, "http://localhost:8091", "cloudy_e2e"
BIG = int(sys.argv[1]) if len(sys.argv) > 1 else 256
fails = []

# stand-ins for the document server (it serves "edited" files) and a mail server
DS_SECRET = "e2e-document-server-secret-0123456789"
edited, mails = {}, []
commanded = []
forgotten, live = {}, set()  # documents the server kept aside, and keys someone has open

class Edited(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/healthcheck":
            self.send_response(200)
            self.send_header("Content-Length", "4")
            self.end_headers()
            self.wfile.write(b"true")
            return
        body = edited.get(self.path)
        self.send_response(200 if body is not None else 404)
        self.send_header("Content-Length", str(len(body or b"")))
        self.end_headers()
        self.wfile.write(body or b"")
    def do_POST(self):
        r = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if self.path == "/converter":
            result = convert(r)
            body = json.dumps(result).encode()
            self.send_response(200 if result is not None else 504)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
            return
        key = r.get("key")
        if key: commanded.append(key)
        answer = {"error": 0}
        if r["c"] == "forcesave": answer = {"error": 4 if key in live else 1}
        elif r["c"] == "getForgottenList": answer["keys"] = list(forgotten)
        elif r["c"] == "getForgotten": answer["url"] = forgotten[key]
        elif r["c"] == "deleteForgotten": forgotten.pop(key, None)
        body = json.dumps(answer).encode()
        self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def log_message(self, *a): pass

converted, converter_down = [], []

def page_png(width=200, height=280):
    chunk = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    rows = b"".join(b"\x00" + b"\x20\x60\xc0" * width for _ in range(height))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")

def convert(r):
    """Stands in for the document server's converter: fetches the file as it does, and draws a page."""
    if converter_down: return {"error": -6}
    body, _, signature = r.pop("token", "").rpartition(".")
    expected = base64.urlsafe_b64encode(hmac.new(DS_SECRET.encode(), body.encode(), hashlib.sha256).digest()).rstrip(b"=").decode()
    if signature != expected: return {"error": -8}
    s, data, _ = req("GET", r["url"].removeprefix(ORIGIN), headers=as_server({"url": r["url"]}), origin=None)
    if s != 200: return {"error": -4}
    converted.append((r["title"], r["key"]))
    if r["title"].startswith("locked"): return {"error": -5}
    # one that the server falls over on: an HTTP error, though it is otherwise well
    if r["title"].startswith("heavy"): return None
    edited["/out/" + r["key"]] = page_png()
    return {"fileUrl": f"{DS}/out/{r['key']}", "endConvert": True}

def mail_server(s):
    while True:
        c, _ = s.accept()
        f = c.makefile("rwb")
        say = lambda t: (f.write(t.encode() + b"\r\n"), f.flush())
        say("220 hi")
        for line in f:
            word = line[:4].upper()
            if word == b"DATA":
                say("354 go")
                body = b""
                for l in f:
                    if l == b".\r\n": break
                    body += l
                mails.append(body.decode("utf-8", "replace"))
                say("250 ok")
            elif word == b"QUIT": say("221 bye"); break
            else: say("250 ok")
        c.close()

_ds = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Edited)
DS = f"http://127.0.0.1:{_ds.server_port}"
threading.Thread(target=_ds.serve_forever, daemon=True).start()
_smtp = socket.create_server(("127.0.0.1", 0))
SMTP = _smtp.getsockname()[1]
threading.Thread(target=mail_server, args=(_smtp,), daemon=True).start()

# the real worker, in its container (build it first: docker build --target worker -t cloudy-worker:local .)
WORKER = 8093
def start_worker():
    subprocess.run(["docker", "rm", "-f", "cloudy-e2e-worker"], capture_output=True)
    subprocess.run(["docker", "run", "-d", "--name", "cloudy-e2e-worker", "--network", "host", "--read-only", "--tmpfs", "/tmp:mode=1777",
                    "--cap-drop", "ALL", "-e", f"BIND_ADDR=127.0.0.1:{WORKER}", "cloudy-worker:local"], check=True, capture_output=True)

# a stand-in identity provider: the "code" it is given back says who signed in
class Provider(http.server.BaseHTTPRequestHandler):
    def answer(self, d, status=200):
        body = json.dumps(d).encode()
        self.send_response(status)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def do_GET(self):
        self.answer({"issuer": IDP, "authorization_endpoint": IDP + "/authorize", "token_endpoint": IDP + "/token"})
    def do_POST(self):
        form = dict(urllib.parse.parse_qsl(self.rfile.read(int(self.headers["Content-Length"])).decode()))
        if self.headers.get("Authorization") != "Basic " + base64.b64encode(b"cloudy:idp-secret").decode():
            return self.answer({"error": "invalid_client"}, 401)
        claims = json.loads(base64.urlsafe_b64decode(form["code"]))
        if claims.pop("challenge") != base64.urlsafe_b64encode(hashlib.sha256(form["code_verifier"].encode()).digest()).decode().rstrip("="):
            return self.answer({"error": "invalid_grant"}, 400)
        part = lambda d: base64.urlsafe_b64encode(json.dumps(d).encode()).decode().rstrip("=")
        self.answer({"id_token": f"{part({'alg': 'RS256'})}.{part(dict(claims, iss=IDP, aud='cloudy', exp=int(time.time()) + 60))}.sig"})
    def log_message(self, *a): pass

_idp = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Provider)
IDP = f"http://127.0.0.1:{_idp.server_port}"
threading.Thread(target=_idp.serve_forever, daemon=True).start()

# a stand-in for Google
DRIVE_FOLDER = "application/vnd.google-apps.folder"
def drive_file(i, name, parents, body=None, mime="text/plain", **more):
    e = dict(id=i, name=name, parents=parents, mimeType=mime, modifiedTime="2025-03-04T05:06:07.000Z", **more)
    if body is not None: e.update(size=str(len(body)), sha256Checksum=hashlib.sha256(body).hexdigest())
    return e, body

GDOC = "application/vnd.google-apps."
DRIVE = [drive_file("d2", "inner", ["d1"], mime=DRIVE_FOLDER), drive_file("d1", "Trips/2025", ["root"], mime=DRIVE_FOLDER),
         drive_file("f1", "note.txt", ["d2"], b"hello from drive"), drive_file("f2", "note.txt", ["d2"], b"a second one"),
         drive_file("f3", "Plan", ["d1"], mime=GDOC + "document"), drive_file("f4", "Survey", ["root"], mime=GDOC + "form"),
         drive_file("f5", "Huge", ["root"], mime=GDOC + "spreadsheet"), drive_file("f6", "bad.bin", ["root"], b"not what was promised")]
google_asked = []

class Google(http.server.BaseHTTPRequestHandler):
    def send(self, body, status=200):
        self.send_response(status)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def do_POST(self):
        google_asked.append(dict(urllib.parse.parse_qsl(self.rfile.read(int(self.headers["Content-Length"])).decode())))
        self.send(json.dumps({"access_token": "t", "refresh_token": "r", "expires_in": 3600}).encode())
    def do_GET(self):
        u = urllib.parse.urlsplit(self.path); q = dict(urllib.parse.parse_qsl(u.query))
        if self.headers.get("Authorization") != "Bearer t": return self.send(b"{}", 401)
        parts = u.path.split("/")[4:]
        if not parts:
            i = int(q.get("pageToken") or 0)
            page = {"files": [e for e, _ in DRIVE[i:i + 3]]}
            if i + 3 < len(DRIVE): page["nextPageToken"] = str(i + 3)
            return self.send(json.dumps(page).encode())
        e, body = next(x for x in DRIVE if x[0]["id"] == parts[0])
        if parts[1:] == ["export"]:
            if e["id"] == "f5": return self.send(json.dumps({"error": {"errors": [{"reason": "exportSizeLimitExceeded"}]}}).encode(), 403)
            return self.send(b"exported " + q["mimeType"].encode())
        self.send(b"something else entirely" if e["id"] == "f6" else body)
    def log_message(self, *a): pass

_google = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Google)
GOOGLE = f"http://127.0.0.1:{_google.server_port}"
threading.Thread(target=_google.serve_forever, daemon=True).start()

def check(name, ok, detail=""):
    print(("ok   " if ok else "FAIL ") + name + (f"  [{detail}]" if detail else ""))
    if not ok: fails.append(name)

def psql(sql):
    subprocess.run(["docker", "compose", "-f", f"{ROOT}/dev/compose.yaml", "exec", "-T", "db", "psql", "-qU", "cloudy", "-d", "cloudy", "-c", sql], check=True, stdout=subprocess.DEVNULL)

def start(data):
    env = dict(os.environ, DATABASE_URL=f"postgres://cloudy:cloudy@127.0.0.1:55433/{DB}", DATA_DIR=data, BIND_ADDR=f"127.0.0.1:{PORT}",
               PUBLIC_ORIGIN=ORIGIN, SETUP_CODE="e2e-code", SECRET_KEY="11" * 32, RUST_LOG="cloudy=warn",
               ONLYOFFICE_URL=DS, ONLYOFFICE_JWT_SECRET=DS_SECRET, SMTP_URL=f"smtp://127.0.0.1:{SMTP}", SMTP_FROM="Cloudy <cloudy@example.test>",
               WORKER_URL=f"http://127.0.0.1:{WORKER}", WORKER_CLOUDY_URL=f"http://127.0.0.1:{PORT}", INDEX_QUIET="0", INDEX_EVERY="1", VIDEO_CONVERT="true", GOOGLE_BASE_URL=GOOGLE, UPDATE_CHECK="false")
    p = subprocess.Popen([f"{ROOT}/backend/target/debug/cloudy", "serve"], env=env)
    for _ in range(12000):
        try:
            if req("GET", "/api/health")[0] == 200: return p
        except OSError: time.sleep(0.05)
    raise SystemExit("server did not start")

def req(method, path, body=None, cookie=None, headers=None, origin=ORIGIN):
    c = http.client.HTTPConnection("127.0.0.1", PORT, timeout=120)
    h = dict(headers or {})
    if origin: h["Origin"] = origin
    if cookie: h["Cookie"] = cookie
    if isinstance(body, dict):
        body = json.dumps(body); h["Content-Type"] = "application/json"
    c.request(method, path, body, h)
    r = c.getresponse()
    data = r.read(); c.close()
    return r.status, data, {k.lower(): v for k, v in r.getheaders()}

def session(path, body):
    s, d, h = req("POST", path, body)
    assert s == 200, (s, d)
    return h["set-cookie"].split(";")[0]

def listing(cookie, d=""):
    return json.loads(req("GET", f"/api/files?path={d}", cookie=cookie)[1])["entries"]

def create(cookie, path, length, root=None):
    meta = "path " + base64.b64encode(path.encode()).decode()
    if root: meta += ",root " + base64.b64encode(root.encode()).decode()
    s, d, h = req("POST", "/api/uploads", cookie=cookie, headers={"Upload-Length": str(length), "Upload-Metadata": meta, "Tus-Resumable": "1.0.0"})
    return s, h.get("location")

def send(cookie, loc, offset, data):
    return req("PATCH", loc, data, cookie, {"Upload-Offset": str(offset), "Content-Type": "application/offset+octet-stream", "Tus-Resumable": "1.0.0"})

def upload(cookie, path, data):
    s, loc = create(cookie, path, len(data))
    assert s == 201, s
    if data: assert send(cookie, loc, 0, data)[0] == 204

def code(secret):
    key = base64.b32decode(secret + "=" * (-len(secret) % 8))
    h = hmac.new(key, struct.pack(">Q", int(time.time()) // 30), "sha1").digest()
    o = h[-1] & 15
    return f"{(struct.unpack('>I', h[o:o+4])[0] & 0x7fffffff) % 1000000:06d}"

def wait(pred, seconds=20):
    end = time.time() + seconds
    while time.time() < end:
        if pred(): return True
        time.sleep(0.25)
    return False

def post(cookie, path, body=None, method="POST"):
    s, d, _ = req(method, path, {} if body is None else body, cookie)
    try: return s, json.loads(d)
    except ValueError: return s, d

def get(cookie, path):
    s, d, _ = req("GET", path, cookie=cookie)
    try: return s, json.loads(d)
    except ValueError: return s, d

def person(admin, name):
    assert post(admin, "/api/admin/users", {"username": name, "password": "password-" + name})[0] == 200
    return session("/api/login", {"username": name, "password": "password-" + name})

def node_id(cookie, folder, name):
    return next(n["id"] for n in listing(cookie, folder) if n["name"] == name)

def jwt(claims, secret=DS_SECRET, alg="HS256"):
    part = lambda b: base64.urlsafe_b64encode(b).rstrip(b"=").decode()
    body = part(json.dumps({"alg": alg, "typ": "JWT"}).encode()) + "." + part(json.dumps(claims).encode())
    return body + "." + part(hmac.new(secret.encode(), body.encode(), hashlib.sha256).digest())

def as_server(payload, **kw):
    return {"Authorization": "Bearer " + jwt({"payload": payload, "exp": int(time.time()) + 60}, **kw)}

def docx(text):
    z = io.BytesIO()
    with zipfile.ZipFile(z, "w") as f: f.writestr("word/document.xml", text)
    return z.getvalue()

def report(key, status, users, content=None, headers=None):
    data = {"key": key, "status": status, "users": users}
    if content is not None:
        edited["/out/" + key] = content
        data["url"] = f"{DS}/out/{key}"
    s, body, _ = req("POST", f"/office/callback/{key}", data, headers=headers if headers is not None else as_server(data), origin=None)
    return s, json.loads(body)

def recovery(alice, restart):
    """What the document server could not hand over is collected when Cloudy starts."""
    opened = {}
    for name in ["Lost", "Busy"]:
        made = post(alice, "/api/office/new", {"path": "", "name": name, "kind": "docx"})[1]
        cfg = get(alice, f"/api/office/{made['id']}")[1]["config"]
        key = cfg["document"]["key"]
        edited["/out/" + key] = docx(name + " recovered")
        forgotten[key] = f"{DS}/out/{key}"
        opened[name] = (made["id"], key, cfg["editorConfig"]["user"]["id"])
    live.add(opened["Busy"][1])
    forgotten["another-apps-key"] = f"{DS}/out/none"
    restart()
    read = lambda n: zipfile.ZipFile(f"{data}/files/alice/{n}.docx").read("word/document.xml")
    check("a forgotten save is stored", wait(lambda: b"Lost recovered" in read("Lost")) and wait(lambda: opened["Lost"][1] not in forgotten))
    check("an open document is left to save itself", opened["Busy"][1] in forgotten and b"recovered" not in read("Busy"))
    check("another app's documents get no commands", "another-apps-key" not in commanded and "another-apps-key" in forgotten)
    node, key, user = opened["Lost"]
    check("its old key is not handed out again", get(alice, f"/api/office/{node}")[1]["config"]["document"]["key"] != key)
    check("a late save with it still lands, beside the file", report(key, 2, [user], docx("late"))[1] == {"error": 0}
          and b"Lost recovered" in read("Lost") and any(n.startswith("Lost (conflict") for n in os.listdir(f"{data}/files/alice")))
    node, key, user = opened["Busy"]
    check("the open one saves as usual", report(key, 2, [user], docx("Busy typed"))[1] == {"error": 0} and b"Busy typed" in read("Busy"))
    forgotten.clear(); live.clear()

def office_and_news(alice):
    ed, com, look, out = (person(alice, n) for n in ["oed", "ocom", "olook", "oout"])
    check("set an email address", post(ed, "/api/me/email", {"email": "ed@example.test", "notify": True})[0] == 200
          and post(ed, "/api/me/email", {"email": "a@b\r\nBcc: x@y", "notify": True})[0] == 400)
    post(alice, "/api/folders", {"path": "office"}); folder = node_id(alice, "", "office")
    s, made = post(alice, "/api/office/new", {"path": "office", "name": "Plan", "kind": "docx"})
    disk = f"{data}/files/alice/office/Plan.docx"
    check("new document", s == 200 and zipfile.is_zipfile(disk))
    doc = made["id"]
    for name, perms in [("oed", ["read", "download", "comment", "write"]), ("ocom", ["read", "download", "comment"]), ("olook", ["read"])]:
        post(alice, f"/api/nodes/{folder}/shares", {"user": name, "perms": perms})
    check("sharing notifies", [i["kind"] for i in get(ed, "/api/notifications")[1]["items"]] == ["shared"] and wait(lambda: any("To: ed@example.test" in m for m in mails)))

    open_as = lambda who: get(who, f"/api/office/{doc}")
    s, o = open_as(alice); cfg = o["config"]; key = cfg["document"]["key"]
    head, claims, signature = cfg["token"].split(".")
    good = base64.urlsafe_b64encode(hmac.new(DS_SECRET.encode(), f"{head}.{claims}".encode(), hashlib.sha256).digest()).rstrip(b"=").decode()
    check("editor configuration is signed", s == 200 and signature == good and json.loads(base64.urlsafe_b64decode(claims + "=="))["document"]["key"] == key)
    check("everyone editing shares a session", open_as(ed)[1]["config"]["document"]["key"] == key)
    c = open_as(com)[1]["config"]
    check("comment role comments only", c["editorConfig"]["mode"] == "edit" and c["document"]["permissions"]["comment"] and not c["document"]["permissions"]["edit"])
    v = open_as(look)[1]["config"]
    check("view-only is view-only", v["editorConfig"]["mode"] == "view" and not v["document"]["permissions"]["download"])
    check("no access, no editor", open_as(out)[0] == 404)
    check("comment role can't write otherwise", post(com, "/api/trash", {"root": folder, "path": "Plan.docx"})[0] == 403)

    url = cfg["document"]["url"].replace(ORIGIN, "")
    fetch = lambda headers: req("GET", url, headers=headers, origin=None)
    check("the file address alone gives nothing", fetch({})[0] == 403)
    check("nor with the browser's token", fetch({"Authorization": "Bearer " + cfg["token"]})[0] == 403)
    check("nor signed with another secret", fetch(as_server({"url": cfg["document"]["url"]}, secret="x" * 40))[0] == 403)
    check("nor with alg none", fetch(as_server({"url": cfg["document"]["url"]}, alg="none"))[0] == 403)
    check("nor with a signature for another file", fetch(as_server({"url": f"{ORIGIN}/office/file/other"}))[0] == 403)
    check("the document server gets the file", fetch(as_server({"url": cfg["document"]["url"]}))[1] == open(disk, "rb").read())

    uid = lambda who: open_as(who)[1]["config"]["editorConfig"]["user"]["id"]
    editor_id = uid(ed)
    check("callback needs the server's signature", report(key, 2, [editor_id], docx("x"), headers={})[0] == 403
          and report(key, 2, [editor_id], docx("x"), headers={"Authorization": "Bearer " + cfg["token"]})[0] == 403)
    check("closing unchanged keeps the session", report(key, 4, [])[1] == {"error": 0} and open_as(alice)[1]["config"]["document"]["key"] == key)
    psql_e2e = lambda sql: subprocess.run(["docker", "compose", "-f", f"{ROOT}/dev/compose.yaml", "exec", "-T", "db", "psql", "-qU", "cloudy", "-d", DB, "-c", sql], check=True, stdout=subprocess.DEVNULL)
    psql_e2e("ALTER TABLE office_sessions RENAME TO office_sessions_away")
    s, r = report(key, 6, [editor_id], docx("first save"))
    psql_e2e("ALTER TABLE office_sessions_away RENAME TO office_sessions")
    check("a passing failure asks to be retried", s == 503 and r == {"error": 1})
    s, r = report(key, 6, [editor_id], docx("first save"))
    check("save while open", r == {"error": 0} and b"first save" in zipfile.ZipFile(disk).read("word/document.xml"))
    check("the session goes on", open_as(alice)[1]["config"]["document"]["key"] == key)
    s, r = report(key, 6, [editor_id], docx("second save"))
    s, r2 = report(key, 2, [editor_id], docx("final"))
    check("save on closing", r == {"error": 0} and r2 == {"error": 0} and zipfile.ZipFile(disk).read("word/document.xml") == b"final")
    check("one version per session", len(get(alice, f"/api/versions/{doc}")[1]) == 1)
    check("a closed session can't save again", report(key, 2, [editor_id], docx("replay")) == (200, {"error": 1}))

    key = open_as(ed)[1]["config"]["document"]["key"]
    check("an error page is not saved as a document", report(key, 2, [editor_id], b"<html>oops</html>")[1] == {"error": 1}
          and zipfile.ZipFile(disk).read("word/document.xml") == b"final")
    with open(disk, "wb") as f: f.write(docx("changed in the shell"))
    check("outside change: conflict copy", report(key, 2, [editor_id], docx("from the editor"))[1] == {"error": 0}
          and zipfile.ZipFile(disk).read("word/document.xml") == b"changed in the shell")
    copies = [n for n in os.listdir(f"{data}/files/alice/office") if "(conflict" in n]
    check("...beside the original", len(copies) == 1 and zipfile.ZipFile(f"{data}/files/alice/office/{copies[0]}").read("word/document.xml") == b"from the editor")

    copies = lambda: sorted(n for n in os.listdir(f"{data}/files/alice/office") if "(conflict" in n)
    before = copies()
    key = open_as(ed)[1]["config"]["document"]["key"]
    with open(disk, "wb") as f: f.write(docx("changed in the shell again"))
    report(key, 6, [editor_id], docx("minute one")); report(key, 6, [editor_id], docx("minute two"))
    new = [n for n in copies() if n not in before]
    check("repeated saves after an outside change: one copy", len(new) == 1 and zipfile.ZipFile(f"{data}/files/alice/office/{new[0]}").read("word/document.xml") == b"minute two", str(new))
    report(key, 2, [editor_id], docx("minute three"))
    check("...and closing updates that copy", [n for n in copies() if n not in before] == new and zipfile.ZipFile(f"{data}/files/alice/office/{new[0]}").read("word/document.xml") == b"minute three"
          and zipfile.ZipFile(disk).read("word/document.xml") == b"changed in the shell again")
    check("one activity line per spell of editing", sum(a["actor"] == "oed" and a["action"] == "edited" for a in get(alice, f"/api/activity/{doc}")[1]) == 1)

    time.sleep(3)  # let the watcher record the shell edit
    key = open_as(ed)[1]["config"]["document"]["key"]
    post(alice, "/api/move", {"from": "office/Plan.docx", "to": "office/Renamed.docx"})
    disk = f"{data}/files/alice/office/Renamed.docx"
    check("renamed while open: saved to the new name", report(key, 2, [editor_id], docx("after rename"))[1] == {"error": 0}
          and zipfile.ZipFile(disk).read("word/document.xml") == b"after rename")
    key = open_as(ed)[1]["config"]["document"]["key"]
    post(alice, "/api/trash", {"path": "office/Renamed.docx"})
    check("deleted while open: the work is kept", report(key, 2, [editor_id], docx("orphan"))[1] == {"error": 0} and not os.path.exists(disk))
    item = next(t for t in get(alice, "/api/trash")[1] if t["name"] == "Renamed.docx")
    post(alice, f"/api/trash/{item['id']}/restore")

    key = open_as(ed)[1]["config"]["document"]["key"]
    grant = next(g for g in get(alice, f"/api/nodes/{folder}/shares")[1]["grants"] if g["user"] == "oed")
    req("DELETE", f"/api/grants/{grant['id']}", cookie=alice)
    check("access removed while open: the shared file is left alone", report(key, 2, [editor_id], docx("too late"))[1] == {"error": 0}
          and zipfile.ZipFile(disk).read("word/document.xml") != b"too late")
    check("...and the work goes to its author", any("recovered" in n["name"] for n in listing(ed)))

    check("mention: only for people who can see it", get(out, f"/api/office/{doc}/users")[0] == 404 and get(look, f"/api/office/{doc}/users")[0] == 403
          and [u["name"] for u in get(com, f"/api/office/{doc}/users")[1]] == ["alice", "olook"])
    post(com, f"/api/office/{doc}/mention", {"emails": ["alice@cloudy.invalid", "oout@cloudy.invalid"]})
    check("mention notifies", any(i["kind"] == "mention" and i["actor"] == "ocom" for i in get(alice, "/api/notifications")[1]["items"]))
    check("...not outsiders", get(out, "/api/notifications")[1]["items"] == [])

    acts = get(alice, f"/api/activity/{folder}")[1]
    seen = {(a["actor"], a["action"]) for a in acts}
    check("activity: app, editor and shell", {("oed", "edited"), ("alice", "renamed"), ("alice", "deleted"), ("alice", "restored"), ("server", "updated")} <= seen, str(seen))
    check("activity: who has access is for managers", any(a["action"] == "shared" for a in acts) and not any(a["action"] == "shared" for a in get(com, f"/api/activity/{folder}")[1]))
    check("activity needs access", get(out, f"/api/activity/{doc}")[0] == 404)

    before = get(alice, "/api/notifications")[1]["unread"]
    post(alice, f"/api/nodes/{folder}/shares", {"user": "oed", "perms": ["read", "download", "write", "manage"]})
    for i in range(3): post(ed, "/api/move", {"root": folder, "from": "Renamed.docx" if i == 0 else f"n{i-1}.docx", "to": f"n{i}.docx"})
    news = get(alice, "/api/notifications")[1]
    check("others' changes to my files: one line", sum(i["kind"] == "changed" and i["actor"] == "oed" and i["name"] == "n2.docx" for i in news["items"]) == 1)
    post(ed, "/api/trash", {"root": folder, "path": "n2.docx"})
    check("a deletion by someone else shows", any(i.get("trashed") and i["name"] == "n2.docx" for i in get(alice, "/api/notifications")[1]["items"]))
    check("mark as read", post(alice, "/api/notifications/read")[0] == 200 and get(alice, "/api/notifications")[1]["unread"] == 0)

def find_and_view(alice):
    """Thumbnails, text and OCR search, photos, and who gets to see them."""
    mine, friend, out = alice, person(alice, "sfriend"), person(alice, "sout")
    home = f"{data}/files/alice"
    os.mkdir(f"{home}/find")
    fixtures = os.path.join(ROOT, "tests", "fixtures")
    shutil.copy(f"{fixtures}/thai-scan.pdf", f"{home}/find/scan.pdf")
    shutil.copy(f"{fixtures}/photo.heic", f"{home}/find/photo.heic")
    with open(f"{home}/find/old.txt", "wb") as f: f.write("บันทึกการประชุมเก่า".encode("cp874"))
    with open(f"{home}/find/report.docx", "wb") as f:
        z = io.BytesIO()
        with zipfile.ZipFile(z, "w", zipfile.ZIP_DEFLATED) as d: d.writestr("word/document.xml", "<w:p><w:r><w:t>Quarterly ele</w:t></w:r><w:r><w:t>phants</w:t></w:r></w:p>")
        f.write(z.getvalue())
    with open(f"{home}/find/broken.jpg", "wb") as f: f.write(b"this is not a picture")
    subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "testsrc=s=640x360:d=2", "-pix_fmt", "yuv420p", f"{home}/find/clip.mp4"], check=True)

    find = lambda who, q: get(who, "/api/search?q=" + urllib.parse.quote(q))[1]
    names = lambda who, q: sorted(r["name"] for r in find(who, q))
    check("a Thai phrase in a scanned PDF is found", wait(lambda: names(mine, "ผู้ใหญ่บ้าน") == ["photo.heic", "scan.pdf"], 90), str(find(mine, "ผู้ใหญ่บ้าน")))
    check("...(and in a photo of the same words)", "photo.heic" in names(mine, "ผู้ใหญ่บ้าน"))
    check("...with ำ and a tone mark, despite OCR", "scan.pdf" in names(mine, "ค่าน้ำประปา"), str(find(mine, "ค่าน้ำประปา")))
    check("...and shows where", "ผู้ใหญ่บ้าน" in find(mine, "ผู้ใหญ่บ้าน")[-1]["snippet"])
    check("old Thai encoding", wait(lambda: names(mine, "การประชุม") == ["old.txt"]))
    check("words split inside a Word file", wait(lambda: names(mine, "quarterly elephants") == ["report.docx"]))
    check("by name, in any case", names(mine, "SCAN.P") == ["scan.pdf"])
    check("% and _ mean themselves", names(mine, "%") == [] and names(mine, "s_an") == [])
    check("others find nothing", names(out, "ผู้ใหญ่บ้าน") == [] and names(out, "scan") == [] and names(friend, "scan") == [])

    listed = lambda: {e["name"]: e for e in get(mine, "/api/files?path=find")[1]["entries"]}
    check("thumbnails for pictures, PDF and video", wait(lambda: all(listed()[n]["thumb"] for n in ["photo.heic", "scan.pdf", "clip.mp4"]), 90))
    check("none for a broken file", not listed()["broken.jpg"]["thumb"])
    node = listed()["photo.heic"]["id"]
    s, body, h = req("GET", f"/api/thumb/{node}", cookie=mine)
    check("a thumbnail is a small WebP", s == 200 and body[8:12] == b"WEBP" and h["content-type"] == "image/webp" and len(body) < 60000)
    check("and a larger preview", req("GET", f"/api/thumb/{node}?size=preview", cookie=mine)[0] == 200)
    check("not for others", req("GET", f"/api/thumb/{node}", cookie=out)[0] == 404 and req("GET", f"/api/thumb/{node}")[0] == 401)
    photos = lambda who: sorted(p["name"] for p in get(who, "/api/photos")[1])
    videos = lambda who: sorted(p["name"] for p in get(who, "/api/videos")[1])
    check("files elsewhere are in neither gallery", "photo.heic" not in photos(mine) and "clip.mp4" not in videos(mine))
    for d in ["Photos", "Photos/trip", "Photos/x.jpg", "Videos", "Photos2"]: post(mine, "/api/folders", {"path": d})
    for p in ["Photos/trip/in.heic", "Photos2/no.heic"]: shutil.copy(f"{fixtures}/photo.heic", f"{home}/{p}")
    shutil.copy(f"{home}/find/clip.mp4", f"{home}/Videos/holiday.mp4")
    shutil.copy(f"{home}/find/clip.mp4", f"{home}/Photos/stray.mp4")
    upload(mine, "Photos/new.jpg", b"not yet drawn")
    check("Photos shows the pictures in its folder, drawn or not", wait(lambda: photos(mine) == ["in.heic", "new.jpg"]), str(photos(mine)))
    check("Videos shows the videos in its folder", wait(lambda: videos(mine) == ["holiday.mp4"]), str(videos(mine)))
    check("...only one's own", photos(out) == [] and videos(out) == [])
    check("the worker's file address is closed", req("GET", "/worker/file/" + "0" * 64)[0] == 404)

    subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "testsrc=s=320x240:d=2", "-c:v", "mpeg4", f"{home}/find/old.avi"], check=True)
    check("video to convert appears", wait(lambda: "old.avi" in listed()))
    video = listed()["old.avi"]["id"]
    check("nothing converted unasked", req("GET", f"/api/video/{video}", cookie=mine)[1] == b'{"state":"none"}')
    check("others can't ask", post(out, f"/api/video/{video}")[0] == 404)
    post(mine, f"/api/video/{video}")
    check("converted to a video browsers play", wait(lambda: req("GET", f"/api/video/{video}", cookie=mine)[0] == 200, 60))
    s, body, h = req("GET", f"/api/video/{video}", cookie=mine, headers={"Range": "bytes=0-31"})
    check("...served in ranges", s == 206 and b"ftyp" in body and len(body) == 32)

    folder = node_id(mine, "", "find")
    post(mine, f"/api/nodes/{folder}/shares", {"user": "sfriend", "perms": ["read"]})
    hit = find(friend, "ผู้ใหญ่บ้าน")
    check("shared: found, under the shared folder", sorted(r["path"] for r in hit) == ["photo.heic", "scan.pdf"] and all(r["root"] == folder for r in hit), str(hit))
    check("view-only sees reduced pictures, not the file", req("GET", f"/api/thumb/{node}?size=preview", cookie=friend)[0] == 200
          and req("GET", f"/api/content?root={folder}&path=photo.heic", cookie=friend)[0] == 403)
    check("...and search says so", not any(r["download"] for r in hit) and all(r["download"] for r in find(mine, "ผู้ใหญ่บ้าน")))
    check("what is shared stays out of Photos", get(friend, "/api/photos")[1] == [])
    grant = next(g for g in get(mine, f"/api/nodes/{folder}/shares")[1]["grants"] if g["user"] == "sfriend")
    req("DELETE", f"/api/grants/{grant['id']}", cookie=mine)
    check("unshared: gone again", names(friend, "ผู้ใหญ่บ้าน") == [] and req("GET", f"/api/thumb/{node}", cookie=friend)[0] == 404)

    with open(f"{home}/find/old.txt", "wb") as f: f.write("replaced with zebras".encode())
    check("a changed file is read again", wait(lambda: names(mine, "zebras") == ["old.txt"]) and names(mine, "การประชุม") == [])
    post(mine, "/api/trash", {"path": "find/scan.pdf"})
    check("trashed files are not found", "scan.pdf" not in names(mine, "ผู้ใหญ่บ้าน") and "photo.heic" in names(mine, "ผู้ใหญ่บ้าน"))
    post(mine, "/api/trash", {"path": "find"})

def sign_in_with(provider, claims, cookie=None, invite="", nonce=None, state=None):
    """Walks the whole redirect dance. Returns (where the browser ends up, the session cookie if one was set)."""
    if cookie:
        s, body, h = req("POST", "/api/me/sso", {"provider": provider}, cookie)
        url = json.loads(body)["url"]
    else:
        s, body, h = req("GET", f"/api/auth/sso/start?provider={provider}&invite={invite}")
        url = h["location"]
    if not url.startswith(IDP): return url, None
    flow = h["set-cookie"].split(";")[0]
    q = dict(urllib.parse.parse_qsl(urllib.parse.urlsplit(url).query))
    code = base64.urlsafe_b64encode(json.dumps(dict(claims, nonce=nonce or q["nonce"], challenge=q["code_challenge"])).encode()).decode()
    callback = "/api/auth/sso/callback?" + urllib.parse.urlencode({"code": code, "state": state or q["state"]})
    s, _, h = req("GET", callback, cookie=flow)
    # http.client folds repeated headers into the last one
    got = h.get("set-cookie", "")
    session = got.split(";")[0] if got.startswith("cloudy_session=") else None
    check("a sign-in link works once", req("GET", callback, cookie=flow)[2]["location"] == "/#/sso/expired")
    return h["location"], session

def signing_in(alice):
    """Single sign-on, and switching ways of signing in on and off."""
    setup = lambda: json.loads(req("GET", "/api/setup")[1])
    admin = lambda: get(alice, "/api/admin/signin")[1]
    check("password only, to begin with", setup()["password"] and setup()["providers"] == [] and admin()["totp"])
    olga = person(alice, "olga")
    check("only admins see or change sign-in", get(olga, "/api/admin/signin")[0] == 403 and post(olga, "/api/admin/signin", {"password": False})[0] == 403
          and post(olga, "/api/admin/sso", {"issuer": IDP, "client_id": "x"})[0] == 403)
    check("can't switch passwords off with nothing else", post(alice, "/api/admin/signin", {"password": False}) == (400, {"error": "would_lock_out"}) and setup()["password"])
    provider = {"enabled": True, "issuer": IDP, "client_id": "cloudy", "client_secret": "idp-secret", "label": "Test"}
    check("plain http only on this machine", post(alice, "/api/admin/sso", dict(provider, issuer="http://idp.lan"))[0] == 400)
    check("a provider is added", post(alice, "/api/admin/sso", provider)[0] == 200)
    pid = setup()["providers"][0]["id"]
    check("its secret never comes back", "idp-secret" not in json.dumps(admin()) and admin()["providers"][0]["has_secret"])

    stranger = {"sub": "s-1", "email": "Olga@example.test", "email_verified": True, "preferred_username": "Olga"}
    post(olga, "/api/me/email", {"email": "olga@example.test", "notify": False})
    where, session = sign_in_with(pid, stranger)
    check("a matching email address is not enough", where == "/#/sso/no_account" and not session, where)
    where, session = sign_in_with(pid, stranger, nonce="forged")
    check("a forged nonce is refused", where == "/#/sso/bad_nonce" and not session, where)
    where, session = sign_in_with(pid, stranger, state="forged")
    check("a forged state is refused", where == "/#/sso/invalid_state", where)
    where, _ = sign_in_with(pid, {"sub": "a-1"}, cookie=alice)
    check("connect from the account page", where == "/#/sso/linked", where)
    where, session = sign_in_with(pid, {"sub": "a-1"})
    check("then it signs in", where == "/" and get(session, "/api/me")[1]["username"] == "alice", where)
    check("one provider account, one user", sign_in_with(pid, {"sub": "a-1"}, cookie=olga)[0] == "/#/sso/linked_elsewhere")

    invite = post(alice, "/api/admin/invites")[1]
    token = json.loads(req("POST", "/api/admin/invites", {}, alice)[1])["token"]
    where, session = sign_in_with(pid, stranger, invite=token)
    me = get(session, "/api/me")[1] if session else {}
    check("an invite makes an account, under a free name", where == "/" and me.get("username") == "olga2" and not me.get("has_password"), f"{where} {me}")
    check("...once", sign_in_with(pid, {"sub": "s-2"}, invite=token)[0] == "/#/sso/no_account")
    check("a new password-less account can set a password", post(session, "/api/me/password", {"new": "password-olga2"})[0] == 200)

    post(alice, "/api/admin/signin", {"open_signup": True})
    change = lambda **c: req("POST", f"/api/admin/sso/{pid}", dict(provider, client_secret="", **c), alice)[0]
    change(allowed_domains=["corp.test"])
    check("domain rule", sign_in_with(pid, {"sub": "d-1", "email": "x@else.test", "email_verified": True})[0] == "/#/sso/domain_not_allowed"
          and sign_in_with(pid, {"sub": "d-2", "email": "x@corp.test"})[0] == "/#/sso/email_unverified"
          and sign_in_with(pid, {"sub": "d-3", "email": "Ann.B@corp.test", "email_verified": True})[0] == "/")
    change()
    ids = get(alice, "/api/me/sso")[1]["identities"]
    check("own connections listed", len(ids) == 1 and ids[0]["label"] == "Test")
    check("others can't remove them", req("DELETE", f"/api/me/sso/{ids[0]['id']}", cookie=olga)[0] == 404)

    check("passwords can be off once an admin has another way", post(alice, "/api/admin/signin", {"password": False})[0] == 200)
    s, body, _ = req("POST", "/api/login", {"username": "alice", "password": "password-1"})
    check("then passwords don't sign in", s == 400 and b"password_off" in body)
    check("...nor make accounts", req("POST", "/api/signup", {"username": "eve", "password": "password-3"})[0] == 403)
    check("the last way in can't be disconnected", req("DELETE", f"/api/me/sso/{ids[0]['id']}", cookie=alice)[0] == 400)
    check("the last provider can't be removed", req("DELETE", f"/api/admin/sso/{pid}", cookie=alice)[0] == 400 and change(enabled=False) == 400)
    subprocess.run([f"{ROOT}/backend/target/debug/cloudy", "reset-signin", "--database-url", f"postgres://cloudy:cloudy@127.0.0.1:55433/{DB}"], check=True, capture_output=True)
    check("the rescue command brings passwords back", setup()["password"])
    post(alice, "/api/admin/signin", {"totp": False, "invites": False, "open_signup": False})
    check("two-factor and invites can be switched off", post(olga, "/api/me/2fa/setup")[0] == 400 and post(alice, "/api/admin/invites")[0] == 400)
    post(alice, "/api/admin/signin", {"totp": True, "invites": True})
    check("the provider is removed", req("DELETE", f"/api/admin/sso/{pid}", cookie=alice)[0] == 200 and setup()["providers"] == [])

def accounts(alice):
    """Signing in with an email address, choosing a password from a link, and an admin managing accounts."""
    import email as email_lib
    def link(page):
        text = email_lib.message_from_string(mails[-1]).get_payload(decode=True).decode()
        return re.search(f"#/{page}/([0-9a-f]{{64}})", text).group(1)
    def arrives(count): return wait(lambda: len(mails) > count)
    me = lambda who: get(who, "/api/me")[1]
    login = lambda name, password: req("POST", "/api/login", {"username": name, "password": password})
    anon = lambda path, body: req("POST", path, body)
    admin_post = lambda path, body={}: post(alice, f"/api/admin/users{path}", body)

    mira = person(alice, "mira")
    post(mira, "/api/me/email", {"email": "mira@example.test", "notify": False})
    check("an address one typed is not a way in", me(mira)["email_verified"] is False and login("mira@example.test", "password-mira")[0] == 401)
    check("...until the emailed link is used", wait(lambda: any("To: mira@example.test" in m for m in mails)))
    token = link("confirm")
    check("confirming", anon("/api/auth/confirm-email", {"token": token})[0] == 200 and me(mira)["email_verified"] is True
          and anon("/api/auth/confirm-email", {"token": token})[0] == 400)
    check("then the address signs in, in any case", login("Mira@Example.test", "password-mira")[0] == 200)
    check("a confirmed address is one person's", admin_post("", {"username": "mira2", "password": "password-mira2", "email": "MIRA@example.test"}) == (409, {"error": "email_taken"}))

    before = len(mails)
    for who in ("nobody@example.test", "mira@example.test"):
        check(f"forgot answers alike for {who.split('@')[0]}", anon("/api/auth/forgot", {"login": who})[0] == 200)
    check("only a real account gets a link", arrives(before))
    time.sleep(0.5)
    check("...one of them", len(mails) == before + 1)
    token = link("reset")
    check("a short password keeps the link", anon("/api/auth/reset", {"token": token, "password": "short"})[0] == 400)
    old = session("/api/login", {"username": "mira", "password": "password-mira"})
    check("the link sets a password", anon("/api/auth/reset", {"token": token, "password": "password-new"})[0] == 200 and login("mira", "password-new")[0] == 200)
    check("and ends every session", get(old, "/api/me")[0] == 401)
    check("once", anon("/api/auth/reset", {"token": token, "password": "password-other"})[0] == 400)
    before = len(mails)
    check("an admin sends a link", admin_post("/mira/send-link")[0] == 200 and arrives(before))
    token = link("reset")
    admin_post("/mira", {"email": "mira@elsewhere.test"})
    check("a link to an old address is worth nothing", anon("/api/auth/reset", {"token": token, "password": "password-other"})[0] == 400)
    mira = session("/api/login", {"username": "mira@elsewhere.test", "password": "password-new"})
    check("only admins manage accounts", post(mira, "/api/admin/users/alice/send-link", {})[0] == 403 and post(mira, "/api/admin/users/alice/delete", {"give_to": "mira"})[0] == 403)

    before = len(mails)
    check("an account made by invitation", admin_post("", {"username": "nils", "email": "nils@example.test", "send_link": True})[0] == 200 and arrives(before))
    check("...chooses its own password", anon("/api/auth/reset", {"token": link("reset"), "password": "password-nils"})[0] == 200 and login("nils@example.test", "password-nils")[0] == 200)
    check("an invitation needs an address", admin_post("", {"username": "nobody", "send_link": True})[0] == 400)

    check("a password to be changed", admin_post("", {"username": "petra", "password": "password-petra", "must_change": True})[0] == 200)
    petra = session("/api/login", {"username": "petra", "password": "password-petra"})
    check("...allows nothing else first", me(petra)["must_change"] is True and get(petra, "/api/files?path=") == (403, {"error": "password_change_required"}))
    check("until it is", post(petra, "/api/me/password", {"new": "password-mine"})[0] == 200 and me(petra)["must_change"] is False and get(petra, "/api/files?path=")[0] == 200)
    check("signed out everywhere", admin_post("/petra", {"sign_out": True})[0] == 200 and get(petra, "/api/me")[0] == 401 and login("petra", "password-mine")[0] == 200)

    # sign-in with a provider, by address
    post(alice, "/api/admin/sso", {"enabled": True, "issuer": IDP, "client_id": "cloudy", "client_secret": "idp-secret", "label": "Test"})
    pid = get(alice, "/api/admin/signin")[1]["providers"][0]["id"]
    claims = {"sub": "m-1", "email": "Mira@elsewhere.test", "email_verified": True}
    check("not on an address the provider has not checked", sign_in_with(pid, dict(claims, email_verified=False))[0] == "/#/sso/no_account")
    where, signed = sign_in_with(pid, claims)
    check("a known address signs in to its account", where == "/" and me(signed)["username"] == "mira", where)
    check("not a second provider account on the same address", sign_in_with(pid, dict(claims, sub="m-2"))[0] == "/#/sso/no_account")
    req("DELETE", f"/api/admin/sso/{pid}", cookie=alice)

    # deleting keeps the files
    nils = session("/api/login", {"username": "nils", "password": "password-nils"})
    post(nils, "/api/folders", {"path": "work"})
    upload(nils, "work/plan.txt", b"the plan")
    upload(nils, "old.txt", b"thrown away")
    check("nils's files are there", wait(lambda: {e["name"] for e in listing(nils)} >= {"work", "old.txt"}))
    post(nils, "/api/trash", {"path": "old.txt"})
    check("not without an heir", admin_post("/nils/delete", {"give_to": "nils"})[0] == 400 and admin_post("/nils/delete", {"give_to": "ghost"})[0] == 400)
    check("nor oneself", admin_post("/alice/delete", {"give_to": "mira"})[0] == 400)
    s, done = admin_post("/nils/delete", {"give_to": "mira"})
    check("deleted", s == 200 and done["folder"] == "Files from nils" and get(nils, "/api/me")[0] == 401 and login("nils", "password-nils")[0] == 401, f"{s} {done}")
    check("their files are the heir's", open(f"{data}/files/mira/Files from nils/work/plan.txt").read() == "the plan" and not os.path.exists(f"{data}/files/nils")
          and "Files from nils" in [e["name"] for e in listing(mira)])
    item = next(t for t in get(mira, "/api/trash")[1] if t["name"] == "old.txt")
    check("with what they had thrown away", post(mira, f"/api/trash/{item['id']}/restore")[0] == 200
          and open(f"{data}/files/mira/Files from nils/old.txt").read() == "thrown away")
    check("the name can be used again", admin_post("", {"username": "nils", "password": "password-nils2"})[0] == 200)

def own_email(alice):
    """An admin may keep email addresses to themselves."""
    una = person(alice, "una")
    mail = lambda who, address: post(who, "/api/me/email", {"email": address, "notify": False})
    check("people may set their own address", mail(una, "una@example.test")[0] == 200 and get(una, "/api/me")[1]["own_email"])
    check("only an admin switches that off", post(una, "/api/admin/signin", {"own_email": False})[0] == 403
          and post(alice, "/api/admin/signin", {"own_email": False})[0] == 200)
    check("then it can't be changed", mail(una, "other@example.test")[0] == 400 and get(una, "/api/me")[1]["email"] == "una@example.test"
          and not get(una, "/api/me")[1]["own_email"])
    check("notifications can still be switched", post(una, "/api/me/email", {"email": "una@example.test", "notify": True})[0] == 200)
    check("an admin still sets it", post(alice, "/api/admin/users/una", {"email": "una2@example.test"})[0] == 200
          and get(una, "/api/me")[1]["email"] == "una2@example.test")
    post(alice, "/api/admin/signin", {"own_email": True})


def devices_and_server(alice):
    """Signed-in browsers and device passwords, emptying the trash, notifications, storage and system."""
    vic = person(alice, "vic")
    phone = req("POST", "/api/login", {"username": "vic", "password": "password-vic"}, headers={"User-Agent": "Phone/1.0"})[2]["set-cookie"].split(";")[0]
    req("POST", "/api/login", {"username": "vic", "password": "wrong-password"}, headers={"User-Agent": "Stranger/1.0"})
    seen = lambda who=vic: get(who, "/api/me/logins")[1]
    r = seen()
    check("signed-in browsers are listed", len(r["sessions"]) == 2 and [s["current"] for s in r["sessions"]].count(True) == 1 and "Phone/1.0" in [s["agent"] for s in r["sessions"]])
    check("with a history, failures included", ("sign_in_failed", "Stranger/1.0") in [(e["kind"], e["agent"]) for e in r["log"]]
          and ("sign_in", "Phone/1.0") in [(e["kind"], e["agent"]) for e in r["log"]])
    other = next(s["id"] for s in r["sessions"] if not s["current"])
    wes = person(alice, "wes")
    check("nobody else's can be ended", req("DELETE", f"/api/me/sessions/{other}", cookie=wes)[0] == 404
          and req("DELETE", f"/api/admin/users/vic/sessions/{other}", cookie=wes)[0] == 403 and get(wes, "/api/admin/users/vic/logins")[0] == 403)
    check("one browser is signed out", req("DELETE", f"/api/me/sessions/{other}", cookie=vic)[0] == 200 and get(phone, "/api/me")[0] == 401 and get(vic, "/api/me")[0] == 200)
    again = session("/api/login", {"username": "vic", "password": "password-vic"})
    check("or all the others", post(vic, "/api/me/sessions/end-others")[0] == 200 and get(again, "/api/me")[0] == 401 and get(vic, "/api/me")[0] == 200)

    first = post(vic, "/api/me/app-passwords", {"name": "laptop"})[1]["password"]
    post(vic, "/api/me/app-passwords", {"name": "tablet"})
    dav = lambda secret: req("PROPFIND", "/dav/", cookie=None, origin=None, headers={"Depth": "0", "Authorization": "Basic " + base64.b64encode(f"vic:{secret}".encode()).decode()})[0]
    check("a device password works", dav(first) == 207)
    theirs = get(alice, "/api/admin/users/vic/logins")[1]
    check("an admin sees the devices", [p["name"] for p in theirs["passwords"]] == ["laptop", "tablet"] and not any(s["current"] for s in theirs["sessions"]))
    check("and removes one", req("DELETE", f"/api/admin/users/vic/app-passwords/{theirs['passwords'][0]['id']}", cookie=alice)[0] == 200 and dav(first) == 401)
    check("and a session", req("DELETE", f"/api/admin/users/vic/sessions/{theirs['sessions'][0]['id']}", cookie=alice)[0] == 200 and get(vic, "/api/me")[0] == 401)
    vic = session("/api/login", {"username": "vic", "password": "password-vic"})
    check("all removed at once", req("DELETE", "/api/me/app-passwords", cookie=vic)[0] == 200 and seen(vic)["passwords"] == [])

    upload(vic, "one.txt", b"1"); upload(vic, "two.txt", b"22")
    check("files to throw away", wait(lambda: {e["name"] for e in listing(vic)} >= {"one.txt", "two.txt"}))
    upload(wes, "kept.txt", b"k"); wait(lambda: listing(wes) != [])
    post(vic, "/api/trash", {"path": "one.txt"}); post(vic, "/api/trash", {"path": "two.txt"}); post(wes, "/api/trash", {"path": "kept.txt"})
    check("the trash empties in one go", post(vic, "/api/trash/empty") == (200, {"ok": True, "removed": 2}) and get(vic, "/api/trash")[1] == [])
    check("only one's own", len(get(wes, "/api/trash")[1]) == 1)

    upload(vic, "news.txt", b"n"); wait(lambda: any(e["name"] == "news.txt" for e in listing(vic)))
    post(vic, f"/api/nodes/{node_id(vic, '', 'news.txt')}/shares", {"user": "wes", "perms": ["read"]})
    news = lambda: get(wes, "/api/notifications")[1]
    n = news()["items"][0]
    check("one notification is read", post(wes, "/api/notifications/read", {"id": n["id"]})[0] == 200 and news()["unread"] == 0)
    check("others' are untouched", post(vic, "/api/notifications/clear", {"id": n["id"]})[0] == 200 and len(news()["items"]) == 1)
    check("and dismissed", post(wes, "/api/notifications/clear", {})[0] == 200 and news()["items"] == [])

    s, st = get(alice, "/api/admin/storage")
    check("storage is reported", s == 200 and st["disk_total"] > st["disk_free"] > 0 and any(f["name"] == "vic" and f["files"] >= 1 for f in st["folders"]), f"{s}")
    s, sy = get(alice, "/api/admin/system")
    check("so is the system", s == 200 and sy["version"] and sy["latest"] is None and sy["users"] >= 3 and sy["office"] is True, f"{s} {sy}")
    check("only for admins", get(wes, "/api/admin/storage")[0] == 403 and get(wes, "/api/admin/system")[0] == 403
          and post(wes, "/api/admin/announcement", {"text": "x", "level": "info"})[0] == 403)
    say = lambda **a: post(alice, "/api/admin/announcement", a)[0]
    check("an announcement reaches everyone", say(text="Down at noon", level="warning") == 200 and get(wes, "/api/announcement")[1]["text"] == "Down at noon")
    check("until its time", say(text="old", level="info", until=1000) == 200 and get(wes, "/api/announcement")[1] is None)
    check("and comes down", say(text="", level="info") == 200 and get(wes, "/api/announcement")[1] is None and say(text="x", level="shout") == 400)

def custom_roles(alice):
    owner, guest, mid = person(alice, "rowner"), person(alice, "rguest"), person(alice, "rmid")
    home = f"{data}/files/rowner"
    os.mkdir(f"{home}/team"); open(f"{home}/team/a.txt", "w").write("hi")
    check("role test folder appears", wait(lambda: listing(owner) != [] and listing(owner, "team") != []))
    folder = node_id(owner, "", "team")
    role = {"name": "Reviewer", "perms": ["read", "download"]}
    check("only admins make roles", post(guest, "/api/admin/roles", role)[0] == 403)
    check("a role is made", post(alice, "/api/admin/roles", role)[0] == 200)
    check("names are unique", post(alice, "/api/admin/roles", role)[0] == 409)
    rid = get(guest, "/api/roles")[1][0]["id"]
    check("shared with a role", post(owner, f"/api/nodes/{folder}/shares", {"user": "rguest", "role": rid})[0] == 200)
    write = lambda who, name: create(who, name, 0, root=folder)[0]
    check("...which can't write yet", write(guest, "new.txt") == 403 and get(owner, f"/api/nodes/{folder}/shares")[1]["grants"][0]["role"] == "Reviewer")
    # someone who may view and share, but not write, passes the role on
    post(owner, f"/api/nodes/{folder}/shares", {"user": "rmid", "perms": ["read", "download", "share"]})
    other = person(alice, "rother")
    post(mid, f"/api/nodes/{folder}/shares", {"user": "rother", "role": rid})
    check("changing the role changes what holders can do", post(alice, "/api/admin/roles", dict(role, id=rid, perms=["read", "download", "write", "manage"]))[0] == 200
          and write(guest, "new.txt") == 201)
    check("...but never beyond what the sharer could give", write(other, "other.txt") == 403)
    req("DELETE", f"/api/admin/roles/{rid}", cookie=alice)
    check("a deleted role leaves access as it was", write(guest, "kept.txt") == 201 and get(owner, f"/api/nodes/{folder}/shares")[1]["grants"][0]["role"] is None)

def webhooks(alice):
    got, failing = [], [False]
    class Hook(http.server.BaseHTTPRequestHandler):
        def do_POST(self):
            body = self.rfile.read(int(self.headers["Content-Length"]))
            got.append((dict(self.headers), body))
            self.send_response(500 if failing[0] else 200); self.send_header("Content-Length", "0"); self.end_headers()
        def log_message(self, *a): pass
    server_ = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Hook)
    threading.Thread(target=server_.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{server_.server_port}/hook"
    hana = person(alice, "hana")
    check("only admins add webhooks", post(hana, "/api/admin/webhooks", {"url": url})[0] == 403)
    check("only web addresses", post(alice, "/api/admin/webhooks", {"url": "file:///etc/passwd"})[0] == 400)
    secret = post(alice, "/api/admin/webhooks", {"url": url})[1]["secret"]
    hook = get(alice, "/api/admin/webhooks")[1][0]["id"]
    check("test message", post(alice, f"/api/admin/webhooks/{hook}/test")[1] == {"ok": True, "result": "delivered"})
    events = lambda: [json.loads(b) for _, b in got]
    upload(hana, "private-to-hana.txt", b"secret")
    upload(alice, "hooked.txt", b"x")
    check("a change is sent", wait(lambda: any(e.get("file", {}).get("name") == "hooked.txt" and e["event"] == "added" for e in events())), str(events()))
    time.sleep(3)
    check("other people's files are not mentioned", all("private-to-hana" not in json.dumps(e) for e in events()))
    h, body = got[-1]
    h = {k.lower(): v for k, v in h.items()}
    expected = "sha256=" + hmac.new(secret.encode(), f"{h['x-cloudy-timestamp']}.".encode() + body, "sha256").hexdigest()
    check("signed with the secret", h["x-cloudy-signature"] == expected)
    node = node_id(hana, "", "private-to-hana.txt")
    failing[0] = True
    post(hana, f"/api/nodes/{node}/shares", {"user": "alice", "perms": ["read"]})
    upload(alice, "hooked2.txt", b"y")
    check("a failure is noted and kept for later", wait(lambda: get(alice, "/api/admin/webhooks")[1][0]["last_result"] == "answered 500"))
    req("DELETE", f"/api/admin/webhooks/{hook}", cookie=alice)
    check("removed", get(alice, "/api/admin/webhooks")[1] == [])
    server_.shutdown()

def notes(alice):
    nina, reader = person(alice, "nina"), person(alice, "nread")
    home = f"{data}/files/nina"
    nid = post(nina, "/api/notes", {"name": "Shopping"})[1]["id"]
    check("a note is an ordinary file", os.path.exists(f"{home}/Notes/Shopping.md"))
    check("names can't be paths", post(nina, "/api/notes", {"name": "../x"})[0] == 400 and post(nina, "/api/notes", {"name": "Shopping"})[0] == 409)
    put = lambda who, text, rev: post(who, f"/api/notes/{nid}", {"text": text, "rev": rev}, "PUT")
    note = lambda who: get(who, f"/api/notes/{nid}")[1]
    versions = lambda: len(get(nina, f"/api/versions/{nid}")[1])
    rev = put(nina, "milk ข้าว", note(nina)["rev"])[1]["rev"]
    check("saved", open(f"{home}/Notes/Shopping.md").read() == "milk ข้าว" and note(nina)["rev"] == rev)
    for i in range(5): rev = put(nina, f"milk {i}", rev)[1]["rev"]
    check("typing does not pile up versions", versions() <= 1, str(versions()))
    old = rev
    with open(f"{home}/Notes/Shopping.md", "w") as f: f.write("changed in a shell")
    s, r = put(nina, "typed meanwhile", old)
    check("a change elsewhere is not overwritten", r.get("conflict") and open(f"{home}/Notes/Shopping.md").read() == "changed in a shell"
          and open(f"{home}/Notes/{r['name']}").read() == "typed meanwhile", str(r))
    check("listed", wait(lambda: {n["name"] for n in get(nina, "/api/notes")[1]} >= {"Shopping.md", r["name"]}))
    upload(nina, "elsewhere.md", b"not a note"); post(nina, "/api/folders", {"path": "Notes/sub"}); upload(nina, "Notes/sub/deep.md", b"x")
    names = {n["name"] for n in get(nina, "/api/notes")[1]}
    check("only the Notes folder is listed, subfolders too", "deep.md" in names and "elsewhere.md" not in names, str(names))
    check("not for others", get(reader, f"/api/notes/{nid}")[0] == 404 and get(reader, "/api/notes")[1] == [])
    post(nina, f"/api/nodes/{nid}/shares", {"user": "nread", "perms": ["read", "download"]})
    check("read-only share reads but can't save", note(reader)["writable"] is False and put(reader, "x", note(reader)["rev"])[0] == 403)
    # someone who may write this one file but not its folder
    post(nina, f"/api/nodes/{nid}/shares", {"user": "nread", "perms": ["read", "download", "write"]})
    stale = note(reader)["rev"]
    put(nina, "nina again", note(nina)["rev"])
    s, r = put(reader, "from the guest", stale)
    check("their conflict copy goes to their own notes", r.get("conflict") and open(f"{data}/files/nread/Notes/{r['name']}").read() == "from the guest", str(r))
    big = "ก" * 600_000
    check("a large Thai note saves", put(nina, big, note(nina)["rev"])[0] == 200)

def pdf_saves(alice):
    pia, guest = person(alice, "pia"), person(alice, "pguest")
    home = f"{data}/files/pia"
    upload(pia, "doc.pdf", b"%PDF-1.7 first")
    node = node_id(pia, "", "doc.pdf")
    rev = get(pia, f"/api/pdf/{node}")[1]["rev"]
    put = lambda who, body, rev: req("PUT", f"/api/pdf/{node}?rev={rev}", body, who)
    check("only a PDF is accepted", put(pia, b"<html>", rev)[0] == 400 and put(pia, b"", rev)[0] == 400)
    s, body, _ = put(pia, b"%PDF-1.7 second", rev)
    check("saved, the old one kept as a version", s == 200 and open(f"{home}/doc.pdf", "rb").read() == b"%PDF-1.7 second"
          and len(get(pia, f"/api/versions/{node}")[1]) == 1)
    s, body, _ = put(pia, b"%PDF-1.7 stale", rev)
    r = json.loads(body)
    check("a stale save goes beside it", r.get("conflict") and open(f"{home}/doc.pdf", "rb").read() == b"%PDF-1.7 second"
          and open(f"{home}/{r['name']}", "rb").read() == b"%PDF-1.7 stale", str(r))
    check("not for others", get(guest, f"/api/pdf/{node}")[0] == 404 and put(guest, b"%PDF-1.7", rev)[0] == 404)
    post(pia, f"/api/nodes/{node}/shares", {"user": "pguest", "perms": ["read", "download"]})
    check("nor for readers", get(guest, f"/api/pdf/{node}")[1]["writable"] is False and put(guest, b"%PDF-1.7", rev)[0] == 403)
    check("no leftovers", os.listdir(f"{data}/.cloudy/tmp") == [] or all(not open(f"{data}/.cloudy/tmp/{f}", "rb").read().startswith(b"<html") for f in os.listdir(f"{data}/.cloudy/tmp")))

    # in the document editor
    rights = lambda c: {k: c["config"]["document"]["permissions"][k] for k in ("edit", "fillForms", "comment")}
    everything, nothing = {"edit": True, "fillForms": True, "comment": True}, {"edit": False, "fillForms": False, "comment": False}
    mine = get(pia, f"/api/office/{node}")[1]
    check("the editor may change a PDF", rights(mine) == everything and mine["config"]["documentType"] == "pdf")
    check("readers may only look", rights(get(guest, f"/api/office/{node}")[1]) == nothing)
    post(pia, "/api/folders", {"path": "forms"}); upload(pia, "forms/f.pdf", b"%PDF-1.7 blank")
    visitor = {}
    for level in ["edit", "collect", "download"]:
        s, link = post(pia, f"/api/nodes/{node_id(pia, '', 'forms')}/links", {"access": level})
        token = link.get("token") or link["url"].rsplit("/", 1)[1]
        visitor[level] = rights(get("", f"/api/public/{token}/office?path=f.pdf")[1])
    check("an edit link may change a PDF", visitor["edit"] == everything, str(visitor))
    check("a fill-in link fills and signs but doesn't rewrite", visitor["collect"] == {"edit": False, "fillForms": True, "comment": True}, str(visitor))
    check("a download link may only look", visitor["download"] == nothing, str(visitor))
    key = mine["config"]["document"]["key"]
    check("something that isn't a PDF is not saved over one", report(key, 6, [mine["config"]["editorConfig"]["user"]["id"]], b"<html>")[1] == {"error": 1}
          and open(f"{home}/doc.pdf", "rb").read() == b"%PDF-1.7 second")
    check("the editor's PDF is saved", report(key, 2, [mine["config"]["editorConfig"]["user"]["id"]], b"%PDF-1.7 third")[1] == {"error": 0}
          and open(f"{home}/doc.pdf", "rb").read() == b"%PDF-1.7 third")

def google_import(alice):
    gail = person(alice, "gail")
    home = f"{data}/files/gail/Google Drive"
    check("import needs a Google client", post(gail, "/api/import/google")[0] == 400)
    check("only admins set it", post(gail, "/api/import/google/client", {"client_id": "x"})[0] == 403)
    post(alice, "/api/import/google/client", {"client_id": "cid", "client_secret": "shh"})
    st = get(gail, "/api/import/google")[1]
    check("others see neither id nor secret", st["configured"] and st["client_id"] is None and "shh" not in json.dumps(get(alice, "/api/import/google")[1]))
    def run():
        s, body, h = req("POST", "/api/import/google", {}, gail)
        url = json.loads(body)["url"]; q = dict(urllib.parse.parse_qsl(urllib.parse.urlsplit(url).query))
        check("asks only to read", q["scope"].endswith("/drive.readonly"))
        flow = h["set-cookie"].split(";")[0]
        check("a forged return is ignored", req("GET", "/api/import/google/callback?code=c&state=nope", cookie=flow)[2]["location"] == "/#/sso/cancelled")
        s, body, h = req("POST", "/api/import/google", {}, gail)
        q = dict(urllib.parse.parse_qsl(urllib.parse.urlsplit(json.loads(body)["url"]).query))
        s, _, h = req("GET", "/api/import/google/callback?code=c&state=" + q["state"], cookie=h["set-cookie"].split(";")[0])
        assert h["location"] == "/#/sso/import_started", h
        wait(lambda: get(gail, "/api/import/google")[1]["progress"]["running"] is False, 60)
        return get(gail, "/api/import/google")[1]["progress"]
    p = run()
    text = lambda path: open(f"{home}/{path}", "rb").read()
    check("folders and files arrive, with names a disk can hold", text("Trips_2025/inner/note.txt") == b"hello from drive"
          and text("Trips_2025/inner/note (2).txt") == b"a second one", str(p))
    check("Google documents become Office files", text("Trips_2025/Plan.docx").startswith(b"exported application/vnd.openxml"))
    said = " ".join(p["problems"])
    check("what couldn't be copied is listed", "Survey" in said and "Huge: too large" in said and "bad.bin: arrived" in said, said)
    check("a damaged file is not kept", not os.path.exists(f"{home}/bad.bin"))
    check("dates are kept", os.path.getmtime(f"{home}/Trips_2025/inner/note.txt") == 1741064767)
    check("counted", p["found"] == 6 and p["copied"] == 3, str(p))
    p = run()
    check("a second run copies nothing again", p["copied"] == 0 and p["already_there"] == 3, str(p))
    with open(f"{home}/Trips_2025/inner/note.txt", "wb") as f: f.write(b"edited in cloudy")
    p = run()
    check("an edit made here survives another import", text("Trips_2025/inner/note.txt") == b"edited in cloudy"
          and "note.txt: not copied" in " ".join(p["problems"]), str(p))

def private_folder(alice):
    vera, friend = person(alice, "vera"), person(alice, "vfriend")
    home, box = f"{data}/files/vera", "Private.encrypted"
    keys = json.dumps({"v": 1, "pass": {"iv": "a", "ct": "b"}, "recovery": {"iv": "c", "ct": "d"}})
    check("set up", post(vera, "/api/private", {"keys": keys, "create": True})[0] == 200)
    check("the keys are on disk too", open(f"{home}/{box}/keys.json").read() == keys and get(vera, "/api/private")[1]["keys"] == keys)
    other = keys.replace('"a"', '"other"')
    check("a second set-up does not replace the keys", post(vera, "/api/private", {"keys": other, "create": True})[0] == 409
          and open(f"{home}/{box}/keys.json").read() == keys)
    check("changing them needs the password", post(vera, "/api/private", {"keys": keys.replace('"a"', '"z"')})[0] != 200
          and open(f"{home}/{box}/keys.json").read() == keys)
    check("with it they change, leaving no older version", post(vera, "/api/private", {"keys": keys.replace('"a"', '"z"'), "password": "password-vera"})[0] == 200
          and '"z"' in open(f"{home}/{box}/keys.json").read() and not any('"a"' in open(os.path.join(d, f), errors="ignore").read()
          for d, _, fs in os.walk(f"{data}/.cloudy/versions") for f in fs))

    new = keys.replace('"a"', '"z"')
    sql = lambda q: subprocess.run(["docker", "compose", "-f", f"{ROOT}/dev/compose.yaml", "exec", "-T", "db", "psql", "-qU", "cloudy", "-d", DB, "-tAc", q], check=True, capture_output=True, text=True).stdout.strip()
    mine = "user_id = (SELECT id FROM users WHERE username = 'vera')"
    sql(f"UPDATE private_keys SET keys = '{keys}' WHERE {mine}")
    check("an older database does not bring the old passphrase back", get(vera, "/api/private")[1]["keys"] == new)
    sql(f"DELETE FROM private_keys WHERE {mine}")
    check("without the database row the folder still opens", get(vera, "/api/private")[1]["keys"] == new)
    check("and it can't be set up again over it", post(vera, "/api/private", {"keys": other, "create": True})[0] == 409
          and open(f"{home}/{box}/keys.json").read() == new)
    os.rename(f"{home}/{box}/keys.json", f"{home}/keys.aside")
    sql(f"INSERT INTO private_keys SELECT id, '{new}' FROM users WHERE username = 'vera'")
    check("without the file the database copy serves", get(vera, "/api/private")[1]["keys"] == new)
    os.rename(f"{home}/keys.aside", f"{home}/{box}/keys.json")

    secret = b"CLDYPRV1" + os.urandom(300)
    upload(vera, f"{box}/aaaa.enc", secret)
    check("an encrypted file goes in", open(f"{home}/{box}/aaaa.enc", "rb").read() == secret)
    def upload_status(path, body):
        s, loc = create(vera, path, len(body))
        return s if s != 201 else send(vera, loc, 0, body)[0]
    check("plain files do not", upload_status(f"{box}/plain.enc", b"my secrets") >= 400 and upload_status(f"{box}/notes.txt", secret) >= 400
          and upload_status(f"{box}/sub/x.enc", secret) >= 400 and sorted(os.listdir(f"{home}/{box}")) == ["aaaa.enc", "keys.json"], str(os.listdir(f"{home}/{box}")))
    upload(vera, "outside.txt", b"ordinary words")
    upload(vera, "cipher.enc", secret)
    rename = lambda a, b: post(vera, "/api/rename", {"from": {"path": a}, "to": {"path": b}})[0]
    said = [rename("cipher.enc", f"{box}/b.enc"), rename(f"{box}/aaaa.enc", "out.enc"), rename(box, "Other"),
            post(vera, "/api/trash", {"path": box})[0], post(vera, "/api/folders", {"path": f"{box}/sub"})[0]]
    check("nothing moves in or out, and the folder stays put", all(c >= 400 for c in said) and os.path.exists(f"{home}/{box}/aaaa.enc")
          and os.path.exists(f"{home}/cipher.enc"), str(said))

    s, made = post(vera, "/api/me/app-passwords", {"name": "dav"})
    assert s == 200, made
    auth = "Basic " + base64.b64encode(f"vera:{made['password']}".encode()).decode()
    dav = lambda method, path, body=None, **h: req(method, f"/dav/{path}", body, None, {"Authorization": auth, **h})[0]
    to = lambda path: {"Destination": f"{ORIGIN}/dav/{path}"}
    check("WebDAV reads the ciphertext and writes elsewhere", dav("GET", f"{box}/aaaa.enc") == 200 and dav("PUT", "davok.txt", b"x") == 201)
    check("WebDAV writes no plain files there", dav("PUT", f"{box}/n.enc", b"plain") >= 400 and dav("PUT", f"{box}/aaaa.enc", b"plain") >= 400
          and open(f"{home}/{box}/aaaa.enc", "rb").read() == secret)
    check("nor moves or copies across, either way", all(dav(m, a, **to(b)) >= 400 for m in ("MOVE", "COPY")
          for a, b in (("cipher.enc", f"{box}/c.enc"), (f"{box}/aaaa.enc", "leak.enc"), (box, "leakdir"))),
          str(os.listdir(home)))
    upload(vera, "stuff/x.txt", b"x") if post(vera, "/api/folders", {"path": "stuff"})[0] == 200 else None
    said = [dav("DELETE", f"{box}/keys.json"), post(vera, "/api/trash", {"path": f"{box}/keys.json"})[0]]
    check("the keys file can't be deleted", all(c >= 400 for c in said) and os.path.exists(f"{home}/{box}/keys.json"), str(said))
    said = [dav(m, src, Overwrite="T", **to(f"{box}/aaaa.enc")) for m in ("MOVE", "COPY") for src in ("cipher.enc", "stuff")]
    check("nothing overwrites a file there, or moves it aside", all(c >= 400 for c in said) and open(f"{home}/{box}/aaaa.enc", "rb").read() == secret
          and os.path.exists(f"{home}/stuff/x.txt") and os.path.exists(f"{home}/cipher.enc"), str(said))
    check("nothing leaked", not os.path.exists(f"{home}/leak.enc") and not os.path.exists(f"{home}/leakdir/aaaa.enc"))

    node = lambda: next(f["id"] for f in get(vera, "/api/private")[1]["files"] if f["name"] == "aaaa.enc")
    nid = node()
    folder = node_id(vera, "", box)
    check("not shared, inside or whole", all(post(vera, f"/api/nodes/{n}/shares", {"user": "vfriend", "perms": ["read"]})[0] == 400
          and post(vera, f"/api/nodes/{n}/links", {})[0] == 400 for n in (nid, folder)))
    check("others can't reach it", get(friend, f"/api/versions/{nid}")[0] == 404 and req("PUT", f"/api/private/{nid}", {"sealed": "x"}, friend)[0] == 404
          and get(friend, "/api/private")[1]["files"] == [])
    check("renaming stores only the sealed name", req("PUT", f"/api/private/{nid}", {"sealed": "SEALED"}, vera)[0] == 200
          and get(vera, "/api/private")[1]["files"][0]["sealed"] == "SEALED")
    time.sleep(3)
    check("not searched or indexed", get(vera, "/api/search?q=enc")[1] != [] and all(box not in f["path"] for f in get(vera, "/api/search?q=aaaa")[1]))
    post(vera, "/api/trash", {"path": f"{box}/aaaa.enc"})
    item = next(t for t in get(vera, "/api/trash")[1] if t["name"] == "aaaa.enc")
    check("a file is trashed and comes back with its name", post(vera, f"/api/trash/{item['id']}/restore")[0] == 200 and node() == nid
          and get(vera, "/api/private")[1]["files"][0]["sealed"] == "SEALED", str(get(vera, "/api/private")[1]["files"]))
    with open(f"{home}/{box}/dropped.txt", "w") as f: f.write("put here with a shell")
    check("a file put there by hand is listed", wait(lambda: any(f["name"] == "dropped.txt" for f in get(vera, "/api/private")[1]["files"])))
    nopw = person(alice, "vsso")
    sql("UPDATE users SET password_hash = NULL WHERE username = 'vsso'")
    check("nor for an account without a password", post(nopw, "/api/private", {"keys": keys, "create": True})[0] == 200
          and post(nopw, "/api/private", {"keys": other, "create": True})[0] == 409
          and open(f"{data}/files/vsso/{box}/keys.json").read() == keys)

ROLES = {"viewonly": ["read"], "viewer": ["read", "download"], "editor": ["read", "download", "write"],
         "manager": ["read", "download", "write", "manage"], "admin": ["read", "download", "write", "manage", "share"]}

def sharing(alice):
    who = {r: person(alice, r) for r in ROLES}
    who["stranger"] = person(alice, "stranger")
    post(alice, "/api/folders", {"path": "proj"}); post(alice, "/api/folders", {"path": "private"})
    upload(alice, "proj/f.txt", b"v1"); upload(alice, "proj/f.txt", b"v2"); upload(alice, "private/s.txt", b"secret")
    root, f = node_id(alice, "", "proj"), None
    f = node_id(alice, "proj", "f.txt")
    for r, perms in ROLES.items():
        assert post(alice, f"/api/nodes/{root}/shares", {"user": r, "perms": perms})[0] == 200
    version = get(alice, f"/api/versions/{f}")[1][0]["id"]
    ok = {"viewonly": "r", "viewer": "rd", "editor": "rdw", "manager": "rdwm", "admin": "rdwms", "stranger": ""}
    for name, cookie in who.items():
        have = ok[name]
        def expect(label, status, need):
            want_ok = all(c in have for c in need)
            good = status < 300 if want_ok else status in ((403,) if "r" in have else (404,))
            check(f"{name}: {label} -> {status}", good)
        expect("list", get(cookie, f"/api/files?root={root}")[0], "r")
        expect("download", req("GET", f"/api/content?root={root}&path=f.txt", cookie=cookie)[0], "rd")
        expect("folder zip", req("GET", f"/api/content?root={root}&path=", cookie=cookie)[0], "rd")
        expect("see versions", get(cookie, f"/api/versions/{f}")[0], "r")
        expect("download a version", req("GET", f"/api/versions/{f}/{version}/content", cookie=cookie)[0], "rd")
        expect("new folder", post(cookie, "/api/folders", {"root": root, "path": "by-" + name})[0], "rm")
        expect("upload", create(cookie, "up-" + name, 0, root)[0], "rm")
        expect("upload over a file", create(cookie, "f.txt", 2, root)[0], "rw")
        expect("restore a version", post(cookie, f"/api/versions/{f}/{version}/restore")[0], "rw")
        upload(alice, "proj/mv-" + name, b"m")
        expect("rename", post(cookie, "/api/move", {"root": root, "from": "mv-" + name, "to": "moved-" + name})[0], "rm")
        upload(alice, "proj/rm-" + name, b"r")
        expect("delete", post(cookie, "/api/trash", {"root": root, "path": "rm-" + name})[0], "rm")
        expect("see who has access", get(cookie, f"/api/nodes/{root}/shares")[0], "rs")
        expect("make a public link", post(cookie, f"/api/nodes/{root}/links", {})[0], "rds")
        expect("grant access", post(cookie, f"/api/nodes/{root}/shares", {"user": "stranger", "perms": []})[0] if "s" not in have else 200, "rs")
    check("the shared root can't be deleted by someone it is shared with", post(who["admin"], "/api/trash", {"root": root, "path": ""})[0] == 400)
    check("no way out of a shared folder", get(who["editor"], f"/api/files?root={root}&path=../private")[0] == 400)
    private = node_id(alice, "", "private")
    check("an id alone gives nothing", get(who["editor"], f"/api/files?root={private}")[0] == 404
          and post(who["editor"], f"/api/nodes/{private}/mark", {"favourite": True})[0] == 404)
    check("can't move someone's folder into one's own without download",
          post(who["viewonly"], "/api/move", {"root": root, "from": "f.txt", "to_home": True, "to": "stolen"})[0] == 403)
    deleted = [t for t in get(who["manager"], "/api/trash")[1] if t["name"] == "rm-manager"]
    check("a manager finds and restores what they deleted", len(deleted) == 1 and post(who["manager"], f"/api/trash/{deleted[0]['id']}/restore")[0] == 200)
    check("an editor sees no trash there", get(who["editor"], "/api/trash")[1] == [])
    upload(alice, "proj/keep-me", b"mine")
    post(who["manager"], "/api/trash", {"root": root, "path": "keep-me"})
    seen = lambda cookie, name: next(t for t in get(cookie, "/api/trash")[1] if t["name"] == name)
    for name in ["manager", "admin"]:
        item = seen(who[name], "keep-me")
        check(f"{name}: can't destroy what is in someone else's trash", not item["purge"] and post(who[name], f"/api/trash/{item['id']}", method="DELETE")[0] == 403)
    item = seen(alice, "keep-me")
    check("the owner can", item["purge"] and post(alice, f"/api/trash/{item['id']}", method="DELETE")[0] == 200)
    check("a viewer doesn't see that trash", get(who["viewer"], "/api/trash")[1] == [])

    # an upload that was allowed when it started
    s, loc = create(who["editor"], "late.bin", 4, root)
    grant = next(g for g in get(alice, f"/api/nodes/{root}/shares")[1]["grants"] if g["user"] == "editor")
    check("remove access", post(alice, f"/api/grants/{grant['id']}", method="DELETE")[0] == 200)
    check("an upload doesn't finish after access is removed", send(who["editor"], loc, 0, b"late")[0] == 404
          and not os.path.exists(f"{data}/files/alice/proj/late.bin"))

    # groups and team folders
    check("group", post(alice, "/api/groups", {"name": "crew", "members": ["stranger"]})[0] == 200)
    post(alice, f"/api/nodes/{private}/shares", {"group": "crew", "perms": ["read", "download"]})
    check("group members get access", req("GET", f"/api/content?root={private}&path=s.txt", cookie=who["stranger"])[1] == b"secret")
    check("shared with me", any(n["name"] == "private" and n["owner"] == "alice" for n in get(who["stranger"], "/api/shared")[1]))
    post(alice, "/api/groups", {"name": "crew", "members": []})
    check("leaving the group removes it", get(who["stranger"], f"/api/files?root={private}")[0] == 404)
    s, team = post(alice, "/api/admin/teams", {"name": "Family"})
    check("team folder", s == 200 and os.path.isdir(f"{data}/files/Shared/Family"))
    post(alice, f"/api/nodes/{team['id']}/shares", {"user": "viewer", "perms": ROLES["manager"]})
    s, loc = create(who["viewer"], "photo.txt", 5, team["id"])
    check("members add to a team folder", send(who["viewer"], loc, 0, b"photo")[0] == 204 and open(f"{data}/files/Shared/Family/photo.txt", "rb").read() == b"photo")
    check("outsiders don't", get(who["stranger"], f"/api/files?root={team['id']}")[0] == 404)
    # its own file and a passing manager: what follows counts the folder's size and who is in it
    post(alice, f"/api/nodes/{team['id']}/shares", {"user": "manager", "perms": ROLES["admin"]})
    s, loc = create(who["viewer"], "gone.txt", 4, team["id"])
    send(who["viewer"], loc, 0, b"gone")
    post(who["viewer"], "/api/trash", {"root": team["id"], "path": "gone.txt"})
    item = next(t for t in get(who["viewer"], "/api/trash")[1] if t["name"] == "gone.txt")
    check("a team folder's editor can't destroy its trash", not item["purge"] and post(who["viewer"], f"/api/trash/{item['id']}", method="DELETE")[0] == 403)
    check("its manager can", post(who["manager"], f"/api/trash/{item['id']}", method="DELETE")[0] == 200)
    grant = next(g for g in get(alice, f"/api/nodes/{team['id']}/shares")[1]["grants"] if g["user"] == "manager")
    post(alice, f"/api/grants/{grant['id']}", method="DELETE")

    # moving to another owner drops the shares
    post(alice, "/api/folders", {"path": "handover"}); hid = node_id(alice, "", "handover")
    post(alice, f"/api/nodes/{hid}/shares", {"user": "manager", "perms": ROLES["viewer"]})
    check("move into a team folder", post(alice, "/api/move", {"from": "handover", "to_root": team["id"], "to": "handover"})[0] == 200)
    check("which drops the old shares", get(who["manager"], f"/api/files?root={hid}")[0] == 404)

    # limits
    post(alice, "/api/admin/quota", {"top": "Shared/Family", "bytes": 20})
    check("over the limit is refused", create(who["viewer"], "big", 30, team["id"])[0] == 413)
    s1, l1 = create(who["viewer"], "one", 10, team["id"])
    check("uploads in progress count", s1 == 201 and create(who["viewer"], "two", 10, team["id"])[0] == 413)

    # favourites and tags are each person's own
    post(who["viewer"], f"/api/nodes/{f}/mark", {"favourite": True, "tags": ["ปี 2026"]})
    check("favourites", [n["name"] for n in get(who["viewer"], "/api/marked")[1]] == ["f.txt"] and get(alice, "/api/marked")[1] == [])
    check("tags", [n["name"] for n in get(who["viewer"], "/api/marked?tag=%E0%B8%9B%E0%B8%B5%202026")[1]] == ["f.txt"])

    # public links
    z = zipfile.ZipFile(io.BytesIO(req("GET", f"/api/content?root={root}&path=", cookie=who["viewer"])[1]))
    check("zip is valid", z.testzip() is None and z.read("proj/f.txt") in (b"v1", b"v2"))
    s, link = post(alice, f"/api/nodes/{root}/links", {"password": "open sesame"})
    base = f"/api/public/{link['token']}"
    check("a locked link says nothing", get(None, base)[1] == {"locked": True} and get(None, base + "/files")[0] == 401)
    check("wrong password", post(None, base + "/unlock", {"password": "nope"})[0] == 401)
    s, _, h = req("POST", base + "/unlock", {"password": "open sesame"}); guest = h["set-cookie"].split(";")[0]
    check("download through a link", req("GET", base + "/content?path=f.txt", cookie=guest)[1] in (b"v1", b"v2"))
    check("link can't reach outside", get(guest, base + "/files?path=../private")[0] == 404)
    s, up = post(alice, f"/api/nodes/{root}/links", {"access": "upload", "days": 1})
    base = f"/api/public/{up['token']}"
    check("upload-only link shows nothing", get(None, base + "/files")[0] == 403 and req("GET", base + "/content?path=f.txt")[0] == 403)
    before = open(f"{data}/files/alice/proj/f.txt", "rb").read()
    check("upload through a link", req("PUT", base + "/upload?name=f.txt", b"from a stranger")[0] == 201)
    check("which never overwrites", open(f"{data}/files/alice/proj/f.txt", "rb").read() == before
          and open(f"{data}/files/alice/proj/f (1).txt", "rb").read() == b"from a stranger")
    check("upload link rejects paths", req("PUT", base + "/upload?name=..%2Fx", b"x")[0] == 400)
    for l in get(alice, f"/api/nodes/{root}/shares")[1]["links"]: post(alice, f"/api/links/{l['id']}", method="DELETE")
    check("a removed link is dead", get(None, base)[0] == 404)

def hand_over(alice):
    """Someone taking another's things into their own folder leaves the originals in the owner's trash."""
    bob = person(alice, "taker")
    post(alice, "/api/folders", {"path": "lent"}); post(alice, "/api/folders", {"path": "lent/tree"}); post(alice, "/api/folders", {"path": "lent/tree/deep"})
    upload(alice, "lent/plan.txt", b"first"); upload(alice, "lent/plan.txt", b"second")
    upload(alice, "lent/tree/deep/a.txt", b"deep one"); upload(alice, "lent/dav.txt", b"over dav")
    upload(alice, "lent/mine.txt", b"one"); upload(alice, "lent/mine.txt", b"two")
    lent, plan = node_id(alice, "", "lent"), node_id(alice, "lent", "plan.txt")
    post(alice, f"/api/nodes/{lent}/shares", {"user": "taker", "perms": ["read", "download", "write", "manage"]})
    post(alice, f"/api/nodes/{plan}/shares", {"user": "taker", "perms": ["read"]})
    take = lambda name, to=None, **more: post(bob, "/api/move", {"root": lent, "from": name, "to_home": True, "to": to or name, **more})
    trashed = lambda who: {t["name"]: t for t in get(who, "/api/trash")[1]}
    home, mine = f"{data}/files/taker", f"{data}/files/alice/lent"
    # on disk and perhaps not yet in the index
    with open(f"{mine}/tree/just-written.txt", "w") as f: f.write("fresh")

    upload(bob, "plan.txt", b"taken name")
    before = sorted(trashed(alice))
    check("a taken name is refused", take("plan.txt")[0] == 409)
    check("and nothing is touched", open(f"{home}/plan.txt").read() == "taken name" and open(f"{mine}/plan.txt").read() == "second" and sorted(trashed(alice)) == before)
    check("nor over a taken folder name", post(bob, "/api/folders", {"path": "full"})[0] == 200 and take("tree", "full")[0] == 409
          and os.path.isdir(f"{home}/full") and os.path.exists(f"{mine}/tree/deep/a.txt"))
    post(alice, "/api/admin/quota", {"top": "taker", "bytes": 12})
    check("over the taker's limit leaves it where it is", take("plan.txt", "big.txt")[0] == 413 and os.path.exists(f"{mine}/plan.txt") and not os.path.exists(f"{home}/big.txt"))
    post(alice, "/api/admin/quota", {"top": "taker", "bytes": None})

    check("take a file", take("plan.txt", "taken.txt")[0] == 200 and open(f"{home}/taken.txt").read() == "second" and not os.path.exists(f"{mine}/plan.txt"))
    check("the owner finds it in the trash", "plan.txt" in trashed(alice))
    check("and is told", any(i["actor"] == "taker" and i["name"] == "plan.txt" for i in get(alice, "/api/notifications")[1]["items"]))
    check("the copy has no history of its own", get(bob, f"/api/versions/{node_id(bob, '', 'taken.txt')}")[1] == [])
    check("restoring it", post(alice, f"/api/trash/{trashed(alice)['plan.txt']['id']}/restore")[0] == 200 and open(f"{mine}/plan.txt").read() == "second")
    check("brings back versions and shares", node_id(alice, "lent", "plan.txt") == plan and len(get(alice, f"/api/versions/{plan}")[1]) == 1
          and [g["user"] for g in get(alice, f"/api/nodes/{plan}/shares")[1]["grants"]] == ["taker"])

    check("take a folder", take("tree")[0] == 200 and open(f"{home}/tree/deep/a.txt").read() == "deep one" and not os.path.exists(f"{mine}/tree"))
    check("with what the index had not seen", open(f"{home}/tree/just-written.txt").read() == "fresh")
    check("and the owner can put it back", post(alice, f"/api/trash/{trashed(alice)['tree']['id']}/restore")[0] == 200 and open(f"{mine}/tree/deep/a.txt").read() == "deep one")

    pw = post(bob, "/api/me/app-passwords", {"name": "t"})[1]["password"]
    auth = {"Authorization": "Basic " + base64.b64encode(f"taker:{pw}".encode()).decode()}
    status = req("MOVE", "/dav/Shared%20with%20me/lent/dav.txt", headers={**auth, "Destination": "/dav/dav.txt"}, origin=None)[0]
    check(f"the same over WebDAV -> {status}", status == 201 and open(f"{home}/dav.txt").read() == "over dav" and "dav.txt" in trashed(alice))

    kept = len(trashed(alice))
    check("moving within the shared folder is just a move", post(bob, "/api/move", {"root": lent, "from": "mine.txt", "to": "renamed.txt"})[0] == 200 and len(trashed(alice)) == kept)
    renamed = node_id(alice, "lent", "renamed.txt")
    check("an owner taking their own file out keeps its history and leaves nothing behind",
          post(alice, "/api/move", {"from": "lent/renamed.txt", "to_root": None, "to_home": True, "to": "back.txt"})[0] == 200
          and node_id(alice, "", "back.txt") == renamed and len(get(alice, f"/api/versions/{renamed}")[1]) == 1 and len(trashed(alice)) == kept)

def twice_at_once(alice):
    """A repeated request (a retry, a double click) while the first is still copying destroys nothing."""
    bob = person(alice, "doubler")
    post(alice, "/api/folders", {"path": "raced"}); raced = node_id(alice, "", "raced")
    post(alice, f"/api/nodes/{raced}/shares", {"user": "doubler", "perms": ["read", "download", "write", "manage"]})
    wrong = []
    for i in range(12):
        name, body = f"r{i}.bin", os.urandom(2_000_000)
        upload(alice, "raced/" + name, body)
        answers = []
        go = lambda: answers.append(post(bob, "/api/move", {"root": raced, "from": name, "to_home": True, "to": name})[0])
        both = [threading.Thread(target=go) for _ in range(2)]
        for t in both: t.start()
        for t in both: t.join()
        copy = f"{data}/files/doubler/{name}"
        if not (200 in answers and os.path.exists(copy) and open(copy, "rb").read() == body
                and len([t for t in get(alice, "/api/trash")[1] if t["name"] == name]) == 1):
            wrong.append((i, answers))
    check("two of the same move at once lose nothing", not wrong, str(wrong))

def no_flood(alice):
    before = len(get(alice, "/api/admin/audit?topic=failed")[1]["entries"])
    for _ in range(5): req("GET", "/api/auth/sso/callback", origin=None)
    check("a stranger calling the sign-on return address writes nothing", len(get(alice, "/api/admin/audit?topic=failed")[1]["entries"]) == before)

def document_thumbnails(alice):
    post(alice, "/api/folders", {"path": "drawn"})
    for name in ["report.docx", "sums.xlsx", "locked.docx"]:
        upload(alice, "drawn/" + name, docx(name))
    entry = lambda name: next(n for n in listing(alice, "drawn") if n["name"] == name)
    check("documents get a thumbnail", wait(lambda: entry("report.docx").get("thumb") and entry("sums.xlsx").get("thumb"), 60))
    s, picture, h = req("GET", f"/api/thumb/{entry('report.docx')['id']}", cookie=alice)
    check("which is a picture", s == 200 and picture[8:12] == b"WEBP")
    tries = lambda: [k for t, k in converted if t == "locked.docx"]
    check("one that can't be drawn is given up", wait(lambda: len(tries()) == 3, 60) and not wait(lambda: len(tries()) > 3, 4) and not entry("locked.docx").get("thumb"))
    first = next(k for t, k in converted if t == "report.docx")
    upload(alice, "drawn/report.docx", docx("changed"))
    check("a changed document is drawn again, under a new key", wait(lambda: any(t == "report.docx" and k != first for t, k in converted), 60)
          and first.startswith("cloudy-thumb-"))
    upload(alice, "drawn/fine.docx", docx("fine"))
    upload(alice, "drawn/heavy.xlsx", docx("heavy"))
    with open(f"{data}/files/alice/drawn/sealed.docx", "wb") as f: f.write(docx("sealed"))
    os.chmod(f"{data}/files/alice/drawn/sealed.docx", 0)
    check("one the server fails on, or that can't be read, holds up no other", wait(lambda: entry("fine.docx").get("thumb"), 40))
    check("and is given up", wait(lambda: len([1 for t, k in converted if t == "heavy.xlsx"]) == 3, 40))
    os.chmod(f"{data}/files/alice/drawn/sealed.docx", 0o644)
    converter_down.append(1)
    upload(alice, "drawn/later.docx", docx("later"))
    upload(alice, "drawn/words.txt", b"xylograph in a text file")
    check("with the document server away, other work goes on", wait(lambda: any(f["name"] == "words.txt" for f in get(alice, "/api/search?q=xylograph")[1]), 60))
    converter_down.clear()
    check("and documents are drawn once it is back", wait(lambda: entry("later.docx").get("thumb"), 120))

def audit_log(alice):
    bob = person(alice, "audited")
    log = lambda topic="", before="": get(alice, f"/api/admin/audit?topic={topic}&before={before}" if before else f"/api/admin/audit?topic={topic}")[1]
    check("only administrators read the log", get(bob, "/api/admin/audit")[0] == 403 and req("GET", "/api/admin/audit")[0] == 401)
    post(None, "/api/login", {"username": "audited", "password": "not-the-password-77"})
    post(None, "/api/login", {"username": "typed-a-secret-here-88", "password": "x" * 10})
    failed = log("failed")["entries"]
    check("a failed sign-in is noted with its address", any(e["target"] == "audited" and e["ip"] == "127.0.0.1" for e in failed))
    check("a name that is no account is not kept", any(e["target"] == "(no such account)" for e in failed))
    secret = post(bob, "/api/me/app-passwords", {"name": "laptop"})[1]["password"]
    req("MOVE", "/dav/x", headers={"Authorization": "Basic " + base64.b64encode(b"audited:wrong-app-password-99").decode(), "Destination": "/dav/y"}, origin=None)
    post(alice, "/api/folders", {"path": "watched"}); watched = node_id(alice, "", "watched")
    post(alice, f"/api/nodes/{watched}/shares", {"user": "audited", "perms": ["read"]})
    link = post(alice, f"/api/nodes/{watched}/links", {"password": "link-password-55"})[1]["token"]
    post(None, f"/api/public/{link}/unlock", {"password": "wrong-link-password-66"})
    grant = get(alice, f"/api/nodes/{watched}/shares")[1]["grants"][0]
    post(alice, f"/api/grants/{grant['id']}", method="DELETE")
    token = post(alice, "/api/admin/invites")[1]["token"]
    post(alice, "/api/groups", {"name": "seen", "members": ["audited"]})
    post(alice, "/api/admin/users/audited", {"disabled": True})
    post(alice, "/api/admin/quota", {"top": "audited", "bytes": 5000000})
    rows = log()["entries"]
    have = {(e["kind"], e["actor"], e["target"]) for e in rows}
    for kind, actor, target in [("user_created", "alice", "audited"), ("sign_in", "audited", "audited"), ("app_password_created", "audited", "laptop"),
                                ("sign_in_failed", "", "audited"), ("share_added", "alice", "alice/watched"), ("share_removed", "alice", "alice/watched"),
                                ("link_created", "alice", "alice/watched"), ("link_password_failed", "", "alice/watched"), ("invite_created", "alice", ""),
                                ("user_updated", "alice", "audited"), ("group_saved", "alice", "seen"), ("quota_set", "alice", "audited")]:
        check(f"log: {kind}", (kind, actor, target) in have)
    check("webdav failures are noted", any(e["detail"] == "WebDAV app password" for e in log("failed")["entries"]))
    everything, page = [], log()
    while True:
        everything += page["entries"]
        if not page["more"]: break
        page = log(before=page["entries"][-1]["id"])
    text = json.dumps(everything)
    leaked = [w for w in [secret, token, link, "password-audited", "not-the-password-77", "typed-a-secret-here-88", "wrong-app-password-99",
                          "link-password-55", "wrong-link-password-66", "password-1"] if w in text]
    check("no password, token or link is in the log", not leaked, str(leaked))
    check("pages don't repeat", len({e["id"] for e in everything}) == len(everything))

def tagging(alice):
    bob = person(alice, "tagger")
    post(alice, "/api/folders", {"path": "tagged"}); folder = node_id(alice, "", "tagged")
    upload(alice, "tagged/a.txt", b"a"); upload(alice, "tagged/b.txt", b"b"); upload(alice, "secret.txt", b"s")
    a, b, secret = node_id(alice, "tagged", "a.txt"), node_id(alice, "tagged", "b.txt"), node_id(alice, "", "secret.txt")
    apply = lambda who, nodes, add=[], remove=[]: post(who, "/api/tags/apply", {"nodes": nodes, "add": add, "remove": remove})[0]
    of = lambda who, i: sorted(t for n in get(who, f"/api/files?root={folder}")[1]["entries"] if n["id"] == i for t in n["tags"])
    labels = lambda who: {t["name"]: t["color"] for t in get(who, "/api/tags")[1]}
    check("a tag is added to several files", apply(alice, [a, b], ["Work"]) == 200 and of(alice, a) == ["Work"] == of(alice, b))
    check("adding keeps the others", apply(alice, [a], ["ปี 2026, a/b"]) == 200 and of(alice, a) == ["Work", "ปี 2026, a/b"])
    check("the same letters are the same tag", apply(alice, [b], ["work"]) == 200 and of(alice, b) == ["Work"])
    post(alice, f"/api/nodes/{folder}/shares", {"user": "tagger", "perms": ["read"]})
    check("seeing is enough to tag", apply(bob, [a], ["mine"]) == 200 and of(bob, a) == ["mine"])
    check("and tags are one's own", of(alice, a) == ["Work", "ปี 2026, a/b"] and "mine" not in labels(alice) and list(labels(bob)) == ["mine"])
    check("what can't be seen can't be tagged", apply(bob, [secret], ["mine"]) == 404)
    check("removing takes only that one", apply(alice, [a, b], [], ["Work"]) == 200 and of(alice, a) == ["ปี 2026, a/b"] and of(alice, b) == [])
    check("a tag stays without files", "Work" in labels(alice))
    check("twenty at most", apply(alice, [a], [f"n{i}" for i in range(20)]) == 400 and of(alice, a) == ["ปี 2026, a/b"] and "n0" not in labels(alice))
    change = lambda **r: post(alice, "/api/tags/change", r)[0]
    check("a colour", change(name="Work", color="red") == 200 and labels(alice)["Work"] == "red")
    check("only known colours", change(name="Work", color="url(x)") == 400)
    apply(alice, [a, b], ["Work"])
    check("renaming keeps files and colour", change(name="Work", to="Office") == 200 and labels(alice)["Office"] == "red" and "Office" in of(alice, b))
    check("to the same name in other letters", change(name="Office", to="OFFICE") == 200 and "OFFICE" in labels(alice))
    post(alice, "/api/tags", {"name": "Home", "color": "green"})
    check("no two of a name", post(alice, "/api/tags", {"name": "home"})[0] == 409 and change(name="OFFICE", to="home") == 409)
    check("unless they are to be joined", change(name="OFFICE", to="Home", merge=True) == 200 and "OFFICE" not in labels(alice)
          and "Home" in of(alice, b) and labels(alice)["Home"] == "green")
    check("deleting takes it off every file", post(alice, "/api/tags/delete", {"name": "Home"})[0] == 200 and of(alice, b) == [] and "Home" not in labels(alice))
    check("an empty name is refused", post(alice, "/api/tags", {"name": "  "})[0] == 400)

def recently(alice):
    bob = person(alice, "recent")
    check("nothing recent for a new account", get(bob, "/api/recent")[1] == [])
    upload(bob, "old.txt", b"one"); time.sleep(0.1); upload(bob, "new.txt", b"two")
    names = lambda who: [n["name"] for n in get(who, "/api/recent")[1]]
    check("newest first, only one's own", names(bob) == ["new.txt", "old.txt"])
    time.sleep(0.1); upload(bob, "old.txt", b"changed")
    check("a changed file comes to the top", names(bob) == ["old.txt", "new.txt"])
    time.sleep(0.1); post(bob, "/api/move", {"from": "new.txt", "to": "renamed.txt"})
    check("a rename doesn't", names(bob) == ["old.txt", "renamed.txt"])
    post(bob, "/api/trash", {"path": "old.txt"})
    check("nor is what was deleted shown", names(bob) == ["renamed.txt"])
    post(alice, "/api/folders", {"path": "news"}); upload(alice, "news/shared.txt", b"s"); upload(alice, "unshared.txt", b"u")
    post(alice, f"/api/nodes/{node_id(alice, '', 'news')}/shares", {"user": "recent", "perms": ["read"]})
    check("what is shared with one shows, nothing else", sorted(names(bob)) == ["renamed.txt", "shared.txt"])
    check("saying whose it is", {n["name"]: n.get("owner", "mine") for n in get(bob, "/api/recent")[1]} == {"renamed.txt": "mine", "shared.txt": "alice"})

def locking(alice):
    bob = person(alice, "locker")
    for p in ["keep", "keep/inner", "keep/inner/deep", "loose"]: post(alice, "/api/folders", {"path": p})
    upload(alice, "keep/inner/a.txt", b"one"); upload(alice, "loose/b.txt", b"b")
    inner, keep, a = node_id(alice, "keep", "inner"), node_id(alice, "", "keep"), node_id(alice, "keep/inner", "a.txt")
    lock = lambda who, n, on=True: post(who, f"/api/nodes/{n}/lock", {"locked": on})[0]
    home = f"{data}/files/alice"
    post(alice, f"/api/nodes/{keep}/shares", {"user": "locker", "perms": ["read", "download", "write", "manage"]})
    check("an editor can't lock", lock(bob, a) == 403)
    check("the owner locks a folder", lock(alice, inner) == 200 and next(n for n in listing(alice, "keep") if n["name"] == "inner")["locked"])
    trash = lambda who, **r: post(who, "/api/trash", r)[0]
    move = lambda who, **r: post(who, "/api/move", r)[0]
    check("it can't be deleted or moved, not even by the owner", trash(alice, path="keep/inner") == 409 and move(alice, **{"from": "keep/inner", "to": "elsewhere"}) == 409)
    check("nor what is inside it", trash(alice, path="keep/inner/a.txt") == 409 and move(alice, **{"from": "keep/inner/a.txt", "to": "a.txt"}) == 409
          and move(alice, **{"from": "keep/inner/deep", "to": "keep/inner/deeper"}) == 409)
    check("nor the folder around it", trash(alice, path="keep") == 409 and move(alice, **{"from": "keep", "to": "kept"}) == 409)
    check("nor by an editor, or taken to their own", trash(bob, root=keep, path="inner") == 409 and move(bob, root=keep, **{"from": "inner", "to_home": True, "to": "mine"}) == 409
          and not os.path.exists(f"{data}/files/locker/mine"))
    check("everything is still there", open(f"{home}/keep/inner/a.txt").read() == "one" and os.path.isdir(f"{home}/keep/inner/deep"))
    upload(alice, "keep/inner/a.txt", b"two")
    check("its content can still change", open(f"{home}/keep/inner/a.txt").read() == "two")
    pw = post(alice, "/api/me/app-passwords", {"name": "lock"})[1]["password"]
    auth = {"Authorization": "Basic " + base64.b64encode(f"alice:{pw}".encode()).decode()}
    dav = lambda m, p, to=None, body=None: req(m, "/dav/" + p, body, headers={**auth, **({"Destination": "/dav/" + to} if to else {})}, origin=None)[0]
    check("webdav can't delete or move it", dav("DELETE", "keep/inner/a.txt") == 409 and dav("MOVE", "keep/inner/a.txt", "a.txt") == 409 and dav("MOVE", "keep", "kept") == 409)
    dav("PUT", "keep/inner/~save.tmp", body=b"three")
    check("but can save through a temporary file", dav("MOVE", "keep/inner/~save.tmp", "keep/inner/a.txt") == 204 and open(f"{home}/keep/inner/a.txt").read() == "three"
          and not os.path.exists(f"{home}/keep/inner/~save.tmp"))
    check("but not move a file with a past over another", dav("MOVE", "keep/inner/a.txt", "loose/b.txt") == 409 and os.path.exists(f"{home}/keep/inner/a.txt"))
    check("unlocked, it goes", lock(alice, inner, False) == 200 and move(alice, **{"from": "keep/inner", "to": "keep/moved"}) == 200 and trash(alice, path="keep") == 200)
    b = node_id(alice, "loose", "b.txt")
    check("a single file locks too", lock(alice, b) == 200 and trash(alice, path="loose/b.txt") == 409 and trash(alice, path="loose") == 409 and lock(alice, b, False) == 200)
    check("and it is on record", {"locked", "unlocked"} <= {e["kind"] for e in get(alice, "/api/admin/audit?topic=sharing")[1]["entries"]})

def view_only(alice):
    bob = person(alice, "viewing")
    for p in ["frozen", "frozen/sub", "open"]: post(alice, "/api/folders", {"path": p})
    upload(alice, "frozen/a.txt", b"one"); upload(alice, "frozen/a.txt", b"two"); upload(alice, "open/b.txt", b"b"); upload(alice, "frozen/gone.txt", b"g")
    post(alice, "/api/trash", {"path": "frozen/gone.txt"})
    home = f"{data}/files/alice"
    frozen, a, b = node_id(alice, "", "frozen"), node_id(alice, "frozen", "a.txt"), node_id(alice, "open", "b.txt")
    lock = lambda n, on=True, view=True: post(alice, f"/api/nodes/{n}/lock", {"locked": on, "view_only": view})[0]
    check("a folder is made view only", lock(frozen) == 200)
    inside = get(alice, "/api/files?path=frozen")[1]
    check("and says so", inside["perms"] == ["read", "download", "share"] and next(n for n in listing(alice, "") if n["name"] == "frozen")["view_only"])
    refused = lambda r: r[0] == 409 and r[1]["error"] == "view_only"
    check("no new folder", refused(post(alice, "/api/folders", {"path": "frozen/new"})))
    check("no upload, new or over", create(alice, "frozen/new.txt", 1)[0] == 409 and create(alice, "frozen/a.txt", 1)[0] == 409 and create(alice, "frozen/sub/x", 0)[0] == 409)
    check("nothing moved in", post(alice, "/api/move", {"from": "open/b.txt", "to": "frozen/b.txt"})[0] == 409)
    check("nor out, nor deleted", post(alice, "/api/move", {"from": "frozen/a.txt", "to": "open/a.txt"})[0] == 409 and post(alice, "/api/trash", {"path": "frozen/a.txt"})[0] == 409)
    version = get(alice, f"/api/versions/{a}")[1][0]["id"]
    check("no version put back", post(alice, f"/api/versions/{a}/{version}/restore")[0] == 409)
    gone = next(t for t in get(alice, "/api/trash")[1] if t["name"] == "gone.txt")
    check("nothing restored into it", post(alice, f"/api/trash/{gone['id']}/restore")[0] == 409)
    check("still readable", req("GET", "/api/content?path=frozen/a.txt", cookie=alice)[1] == b"two")
    post(alice, f"/api/nodes/{frozen}/shares", {"user": "viewing", "perms": ["read", "download", "write", "manage", "share"]})
    check("an editor can only look", get(bob, f"/api/files?root={frozen}")[1]["perms"] == ["read", "download", "share"] and create(bob, "y.txt", 1, frozen)[0] == 409)
    pw = post(alice, "/api/me/app-passwords", {"name": "view"})[1]["password"]
    auth = {"Authorization": "Basic " + base64.b64encode(f"alice:{pw}".encode()).decode()}
    dav = lambda m, p, to=None, body=None: req(m, "/dav/" + p, body, headers={**auth, **({"Destination": "/dav/" + to} if to else {})}, origin=None)[0]
    said = [dav("PUT", "frozen/a.txt", body=b"x"), dav("PUT", "frozen/new", body=b"x"), dav("MKCOL", "frozen/dir"), dav("DELETE", "frozen/a.txt"),
            dav("COPY", "open/b.txt", "frozen/b.txt"), dav("MOVE", "open/b.txt", "frozen/a.txt")]
    check("webdav writes nothing there", all(s in (403, 409) for s in said), str(said))
    check("nothing changed on disk", sorted(os.listdir(f"{home}/frozen")) == ["a.txt", "sub"] and open(f"{home}/frozen/a.txt").read() == "two" and os.path.exists(f"{home}/open/b.txt"))
    check("a single file too", lock(b) == 200 and create(alice, "open/b.txt", 1)[0] == 409 and create(alice, "open/c.txt", 0)[0] == 201)
    check("eased to an ordinary lock it can be changed, not deleted", lock(b, True, False) == 200 and create(alice, "open/b.txt", 1)[0] == 201
          and post(alice, "/api/trash", {"path": "open/b.txt"})[0] == 409)
    check("unlocked, the editor writes again, with what was given", lock(frozen, False) == 200 and create(bob, "y.txt", 0, frozen)[0] == 201)

def links(alice):
    """What each level of public link may and may not do."""
    carol = person(alice, "lcarol")
    for p in ["shared", "shared/sub"]: post(alice, "/api/folders", {"path": p})
    upload(alice, "shared/a.txt", b"aaa"); upload(alice, "shared/sub/b.txt", b"bbb"); upload(alice, "shared/doc.docx", b"not really")
    root = node_id(alice, "", "shared")
    def make(level, node=None, **more):
        s, b = post(alice, f"/api/nodes/{node or root}/links", {"access": level, **more})
        return s, f"/api/public/{b['token']}" if s == 200 else b
    got = {level: make(level)[1] for level in ["view", "download", "upload", "contribute", "edit"]}
    put = lambda base, name, path="": req("PUT", f"{base}/upload?name={name}&path={path}", b"x")[0]
    said = lambda base: (req("GET", f"{base}/files")[0], req("GET", f"{base}/content?path=a.txt")[0], put(base, f"by-{len(os.listdir(data + '/files/alice/shared'))}.txt"))
    check("view: looks, no download, no upload", said(got["view"]) == (200, 403, 403) and req("GET", f"{got['view']}/content")[0] == 403)
    check("download: looks and downloads", said(got["download"]) == (200, 200, 403))
    check("upload only: adds and sees nothing", said(got["upload"]) == (403, 403, 201) and put(got["upload"], "n", "sub") == 403)
    check("download and upload: all three", said(got["contribute"]) == (200, 200, 201) and put(got["contribute"], "c.txt", "sub") == 201)
    check("an edit link looks and downloads, and adds nothing", said(got["edit"]) == (200, 200, 403))
    check("no link renames, deletes or makes folders", all(post(None, f"{got[l]}/{what}", {"path": "a.txt", "name": "z"})[0] in (404, 405) for l in got for what in ["delete", "rename", "folder"]))
    edit = got["edit"]
    info = lambda base: json.loads(req("GET", base)[1])
    check("what each may do is said", [(info(got[l])["write"], info(got[l])["add"]) for l in ["view", "download", "upload", "contribute", "edit"]]
          == [(False, False), (False, False), (False, True), (False, True), (True, False)])
    check("nothing outside the link", put(got["contribute"], "x", "../") == 404 and req("GET", f"{edit}/content?path=../shared")[0] == 404)
    form = make("collect")[1]
    seen = next(e for e in json.loads(req("GET", f"{form}/files")[1])["entries"] if e["name"] == "a.txt")
    check("fill in and upload: changes a file and adds one", req("PUT", f"{form}/replace?path=a.txt&rev={seen['rev']}", b"filled in")[0] == 200
          and put(form, "support.pdf") == 201 and (info(form)["write"], info(form)["add"]) == (True, True))
    check("...for folders only", make("collect", node_id(alice, "shared/sub", "b.txt"))[0] == 400)
    post(alice, f"/api/nodes/{root}/lock", {"locked": True, "view_only": True})
    check("view only: the links still open, without writing", info(edit)["write"] is False and info(got["contribute"])["add"] is False
          and said(edit)[:2] == (200, 200) and put(got["contribute"], "no.txt") == 409)
    post(alice, f"/api/nodes/{root}/lock", {"locked": False})
    f = node_id(alice, "shared/sub", "b.txt")
    check("a single file can't be uploaded to", make("contribute", f)[0] == 400 and make("upload", f)[0] == 400 and make("own")[0] == 400)
    one = make("edit", f)[1]
    seen = info(one)
    over = lambda base, rev, body, path="": req("PUT", f"{base}/replace?rev={rev}&path={path}", body)
    check("a single file can be changed through its own link", seen["write"] and over(one, seen["rev"], b"changed by a visitor")[0] == 200
          and open(f"{data}/files/alice/shared/sub/b.txt").read() == "changed by a visitor")
    check("...the old contents kept as a version", len(get(alice, f"/api/versions/{f}")[1]) == 1)
    check("...but not over a newer change", over(one, seen["rev"], b"stale")[0] == 409 and open(f"{data}/files/alice/shared/sub/b.txt").read() == "changed by a visitor")
    check("nothing else is reachable with it", over(one, "0-0", b"x", "a.txt")[0] == 404 and put(one, "n.txt") == 403)
    for level in ["view", "download"]:
        other = make(level, f)[1]
        check(f"{level}: can't replace", over(other, info(other).get("rev"), b"x")[0] == 403)
    check("nor can download and upload", over(got["contribute"], "0-0", b"x", "sub/b.txt")[0] == 403)

    s, named = make("view", name="  Family  ", password="link-pass-123", days=5)
    listed = lambda: get(alice, f"/api/nodes/{root}/shares")[1]["links"]
    before = next(l for l in listed() if l["name"] == "Family")
    check("a link has the name given", before["access"] == "view" and before["password"] and before["expires"])
    patch = lambda who, access, id=before["id"]: post(who, f"/api/links/{id}", {"access": access}, method="PATCH")[0]
    check("someone else can't change it", patch(carol, "edit") == 404)
    post(alice, f"/api/nodes/{root}/shares", {"user": "lcarol", "perms": ["read", "share"]})
    check("nor raise it past their own rights", patch(carol, "edit") == 403 and patch(carol, "download") == 403)
    check("its owner can, at the same address", patch(alice, "download") == 200)
    after = next(l for l in listed() if l["id"] == before["id"])
    check("...keeping name, password and end date", {**after, "access": "view"} == before)
    check("...and it still asks for the password", json.loads(req("GET", named)[1]) == {"locked": True} and req("GET", f"{named}/content")[0] == 401)
    for l in listed(): post(alice, f"/api/links/{l['id']}", method="DELETE")
    check("removed links stop working", req("GET", edit)[0] == 404)

def levels(alice):
    """"Can edit" changes what is in files, and nothing about which files there are."""
    ed = person(alice, "lvledit")
    for p in ["lv", "lv/sub"]: post(alice, "/api/folders", {"path": p})
    upload(alice, "lv/a.txt", b"one")
    root = node_id(alice, "", "lv")
    post(alice, f"/api/nodes/{root}/shares", {"user": "lvledit", "perms": ["read", "download", "comment", "write"]})
    pw = post(ed, "/api/me/app-passwords", {"name": "lv"})[1]["password"]
    auth = {"Authorization": "Basic " + base64.b64encode(f"lvledit:{pw}".encode()).decode()}
    dav = lambda m, p, body=None, **h: req(m, "/dav/" + p, body, headers={**auth, **h}, origin=None)[0]
    top = next(h for h in ["Shared with me/lv", "lv (alice)", "lv"] if dav("GET", urllib.parse.quote(h) + "/a.txt") == 200)
    top = urllib.parse.quote(top)
    check("can edit: overwrites over WebDAV", dav("PUT", f"{top}/a.txt", b"two") in (201, 204) and open(f"{data}/files/alice/lv/a.txt").read() == "two")
    check("...and creates nothing", [dav("PUT", f"{top}/new.txt", b"x"), dav("MKCOL", f"{top}/dir"), dav("DELETE", f"{top}/a.txt"),
          dav("MOVE", f"{top}/a.txt", Destination=f"/dav/{top}/b.txt"), dav("COPY", f"{top}/a.txt", Destination=f"/dav/{top}/c.txt"),
          dav("LOCK", f"{top}/l.txt", b'<D:lockinfo xmlns:D="DAV:"><D:lockscope><D:exclusive/></D:lockscope><D:locktype><D:write/></D:locktype></D:lockinfo>')] == [403] * 6)
    check("...on disk too", sorted(os.listdir(f"{data}/files/alice/lv")) == ["a.txt", "sub"])

def webdav(alice):
    pw = post(alice, "/api/me/app-passwords", {"name": "test"})[1]["password"]
    def dav(method, path, body=None, headers=None, user="alice", password=pw):
        h = {"Authorization": "Basic " + base64.b64encode(f"{user}:{password}".encode()).decode(), **(headers or {})}
        return req(method, "/dav/" + path, body, headers=h, origin=None)
    check("dav: needs a password", req("PROPFIND", "/dav/", headers={"Depth": "1"}, origin=None)[0] == 401)
    check("dav: not the account password", dav("PROPFIND", "", headers={"Depth": "0"}, password="password-1")[0] == 401)
    check("dav: not a cookie", req("PROPFIND", "/dav/", cookie=alice, headers={"Depth": "0"}, origin=None)[0] == 401)
    check("dav: mkcol and put", dav("MKCOL", "davdir")[0] == 201 and dav("PUT", "davdir/a.txt", b"one", {"X-OC-Mtime": "1000000000"})[0] == 201)
    check("dav: keeps the sent time", int(os.path.getmtime(f"{data}/files/alice/davdir/a.txt")) == 1000000000)
    check("dav: missing parent", dav("PUT", "nowhere/a.txt", b"x")[0] == 409)
    node = node_id(alice, "davdir", "a.txt")
    dav("PUT", "davdir/.tmp", b"two")
    check("dav: save by rename", dav("MOVE", "davdir/.tmp", headers={"Destination": f"{ORIGIN}/dav/davdir/a.txt"})[0] == 204)
    check("dav: ...keeps identity and history", node_id(alice, "davdir", "a.txt") == node
          and len(get(alice, f"/api/versions/{node}")[1]) == 1 and len(listing(alice, "davdir")) == 1)
    check("dav: listing", b"a.txt" in dav("PROPFIND", "davdir", headers={"Depth": "1"})[1])
    check("dav: infinite depth refused", dav("PROPFIND", "")[0] == 403)
    s, _, h = dav("LOCK", "davdir/a.txt", b'<D:lockinfo xmlns:D="DAV:"><D:lockscope><D:exclusive/></D:lockscope><D:locktype><D:write/></D:locktype></D:lockinfo>')
    check("dav: lock holds", s == 200 and dav("PUT", "davdir/a.txt", b"x")[0] == 423 and dav("DELETE", "davdir")[0] == 423
          and dav("PUT", "davdir/a.txt", b"three", {"If": f"({h['lock-token']})"})[0] == 204)
    check("dav: unlock", dav("UNLOCK", "davdir/a.txt", headers={"Lock-Token": h["lock-token"]})[0] == 204 and dav("PUT", "davdir/a.txt", b"four")[0] == 204)
    check("dav: copy a folder", dav("COPY", "davdir", headers={"Destination": "/dav/davcopy"})[0] == 201 and dav("GET", "davcopy/a.txt")[1] == b"four")
    check("dav: delete goes to trash", dav("DELETE", "davcopy")[0] == 204 and any(t["name"] == "davcopy" for t in get(alice, "/api/trash")[1]))
    for bad_path in ["..%2Fbob", "a%2F..%2F..", "davdir/%2E%2E/x"]:
        check(f"dav: no escape via {bad_path}", dav("GET", bad_path)[0] in (400, 404))

    # moving one file over another never loses history
    move = lambda a, b: dav("MOVE", a, headers={"Destination": f"/dav/{b}"})[0]
    in_trash = lambda name: [t for t in get(alice, "/api/trash")[1] if t["name"] == name]
    dav("PUT", "davdir/old.txt", b"first"); dav("PUT", "davdir/old.txt", b"second", {"X-OC-Mtime": "1100000000"})
    dav("PUT", "davdir/target.txt", b"target")
    check("dav: move a file with history over another", move("davdir/old.txt", "davdir/target.txt") == 204 and dav("GET", "davdir/target.txt")[1] == b"second")
    check("dav: ...which keeps the file's date", int(os.path.getmtime(f"{data}/files/alice/davdir/target.txt")) == 1100000000)
    check("dav: ...and its history stays in the trash", len(in_trash("old.txt")) == 1)
    dav("PUT", "davdir/scratch.tmp", b"saved")
    check("dav: a temporary file leaves no trash", move("davdir/scratch.tmp", "davdir/target.txt") == 204 and in_trash("scratch.tmp") == [])

    # how Finder and Windows create a file: lock or empty PUT first, then the content
    lockinfo = b'<D:lockinfo xmlns:D="DAV:"><D:lockscope><D:exclusive/></D:lockscope><D:locktype><D:write/></D:locktype></D:lockinfo>'
    s, _, h = dav("LOCK", "davdir/locked-new.txt", lockinfo)
    dav("PUT", "davdir/locked-new.txt", b"content", {"If": f"({h['lock-token']})"})
    dav("PUT", "davdir/empty-first.txt", b""); dav("PUT", "davdir/empty-first.txt", b"content")
    for name in ["locked-new.txt", "empty-first.txt"]:
        check(f"dav: no empty version for {name}", get(alice, f"/api/versions/{node_id(alice, 'davdir', name)}")[1] == [])

    bob = person(alice, "davbob")
    bpw = post(bob, "/api/me/app-passwords", {"name": "test"})[1]["password"]
    as_bob = lambda m, p, b=None, h=None: dav(m, p, b, h, "davbob", bpw)
    check("dav: others see nothing of mine", as_bob("GET", "davdir/a.txt")[0] == 404)
    post(alice, f"/api/nodes/{node_id(alice, '', 'davdir')}/shares", {"user": "davbob", "perms": ["read", "download"]})
    shared = "Shared%20with%20me/davdir/"
    check("dav: shared folder is there", b"davdir" in as_bob("PROPFIND", "Shared%20with%20me/", h={"Depth": "1"})[1] and as_bob("GET", shared + "a.txt")[1] == b"four")
    post(alice, "/api/folders", {"path": "davrw"}); upload(alice, "davrw/theirs.txt", b"alices")
    post(alice, f"/api/nodes/{node_id(alice, '', 'davrw')}/shares", {"user": "davbob", "perms": ["read", "download", "write", "manage"]})
    as_bob("PUT", "mine.txt", b"bobs")
    check("dav: moving someone's file over one's own", as_bob("MOVE", "Shared%20with%20me/davrw/theirs.txt", h={"Destination": "/dav/mine.txt"})[0] == 204)
    check("dav: ...leaves the owner a copy in the trash", len(in_trash("theirs.txt")) == 1)
    check("dav: view-only stays view-only", as_bob("PUT", shared + "a.txt", b"x")[0] == 403 and as_bob("DELETE", shared + "a.txt")[0] == 403
          and as_bob("MOVE", shared + "a.txt", h={"Destination": "/dav/stolen"})[0] == 403)

data = tempfile.mkdtemp(prefix="e2e-", dir=f"{ROOT}/backend/target")
psql(f"DROP DATABASE IF EXISTS {DB} WITH (FORCE)"); psql(f"CREATE DATABASE {DB}")
start_worker()
server = start(data)
try:
    check("anonymous is refused", req("GET", "/api/files")[0] == 401)
    check("wrong setup code", req("POST", "/api/setup", {"code": "no", "username": "alice", "password": "password-1"})[0] == 401)
    alice = session("/api/setup", {"code": "e2e-code", "username": "alice", "password": "password-1"})
    check("setup only once", req("POST", "/api/setup", {"code": "e2e-code", "username": "eve", "password": "password-1"})[0] == 409)
    check("cross-origin write refused", req("POST", "/api/folders", {"path": "x"}, alice, origin="https://evil.example")[0] == 403)
    check("admin adds a user", req("POST", "/api/admin/users", {"username": "bob", "password": "password-2"}, alice)[0] == 200)
    bob = session("/api/login", {"username": "bob", "password": "password-2"})
    check("non-admin can't add users", req("POST", "/api/admin/users", {"username": "eve", "password": "password-3"}, bob)[0] == 403)
    me = lambda who: json.loads(req("GET", "/api/me", cookie=who)[1])
    people = lambda: {p["username"]: p for p in json.loads(req("GET", "/api/users", cookie=alice)[1])}
    post_as = lambda who, path, body: req("POST", path, body, who)[0]
    email = lambda who=alice: json.loads(req("GET", "/api/admin/email", cookie=who)[1])
    test_mail = lambda who=alice: req("POST", "/api/admin/email/test", {"to": "t@example.test"}, who)
    smtp = {"enabled": True, "host": "127.0.0.1", "port": SMTP, "security": "none", "username": "", "from_email": "app@example.test", "from_name": "Cloudy, app"}
    check("email is the environment's until set up", email()["from_environment"] is True and email()["host"] == "")
    check("only admins see or set email", req("GET", "/api/admin/email", cookie=bob)[0] == 403 and post_as(bob, "/api/admin/email", smtp) == 403 and test_mail(bob)[0] == 403)
    check("off means off, whatever the environment says", post_as(alice, "/api/admin/email", {**smtp, "enabled": False}) == 200 and me(alice)["mail"] is False
          and json.loads(test_mail()[1])["ok"] is False)
    check("a wrong server is reported", post_as(alice, "/api/admin/email", {**smtp, "port": 1}) == 200 and json.loads(test_mail()[1])["ok"] is False)
    before = len(mails)
    check("saved settings send", post_as(alice, "/api/admin/email", smtp) == 200 and json.loads(test_mail()[1]) == {"ok": True}
          and len(mails) == before + 1 and "app@example.test" in mails[-1] and me(alice)["mail"] is True)
    secret = {**smtp, "host": "mail.example.test", "security": "starttls", "username": "app", "password": "hunter2-smtp"}
    check("the password is not given back", post_as(alice, "/api/admin/email", secret) == 200 and email()["has_password"] and "hunter2" not in json.dumps(email()))
    kept = {k: v for k, v in secret.items() if k != "password"}
    check("it is kept for the same server", post_as(alice, "/api/admin/email", {**kept, "from_name": "C"}) == 200 and email()["has_password"])
    check("and not sent anywhere else", post_as(alice, "/api/admin/email", {**kept, "host": "other.example.test"}) == 400
          and post_as(alice, "/api/admin/email", {**kept, "security": "none"}) == 400)
    check("nonsense is refused", post_as(alice, "/api/admin/email", {**smtp, "from_email": "x"}) == 400 and post_as(alice, "/api/admin/email", {**smtp, "from_name": "a\r\nBcc: b"}) == 400)
    check("restored", post_as(alice, "/api/admin/email", {**smtp, "password": ""}) == 200 and not email()["has_password"])
    check("a profile is saved", post_as(bob, "/api/me/profile", {"display_name": "  Bob Smith ", "color": "#2f5bd3", "theme": "dark"}) == 200
          and (me(bob)["display_name"], me(bob)["color"], me(bob)["theme"]) == ("Bob Smith", "#2f5bd3", "dark"))
    check("a colour is only a colour", post_as(bob, "/api/me/profile", {"color": "red;x:y"}) == 400 and post_as(bob, "/api/me/profile", {"theme": "pink"}) == 400
          and post_as(bob, "/api/me/profile", {"display_name": "a\nb"}) == 400)
    jpeg = b"\xff\xd8\xff\xe0" + b"0" * 100
    check("a picture is taken", req("PUT", "/api/me/avatar", jpeg, bob)[0] == 200 and me(bob)["avatar"])
    picture = f"/api/avatars/{me(bob)['avatar']}"
    s, body, h = req("GET", picture, cookie=alice)
    check("others signed in see it", s == 200 and body == jpeg and h["content-type"] == "image/jpeg")
    check("strangers don't", req("GET", picture)[0] == 401)
    check("only small JPEGs", req("PUT", "/api/me/avatar", b"<svg/>", bob)[0] == 400 and req("PUT", "/api/me/avatar", jpeg * 3000, bob)[0] in (400, 413))
    check("and removed", req("DELETE", "/api/me/avatar", cookie=bob)[0] == 200 and me(bob)["avatar"] is None and req("GET", picture, cookie=bob)[0] == 404)
    check("only admins see more than names", list(json.loads(req("GET", "/api/users", cookie=bob)[1])[0]) == ["username"] and people()["bob"]["display_name"] == "Bob Smith")
    check("a rename by an admin keeps them signed in", post_as(alice, "/api/admin/users/bob", {"display_name": "Robert"}) == 200 and me(bob)["display_name"] == "Robert")
    check("non-admins can't promote", post_as(bob, "/api/admin/users/alice", {"is_admin": False}) == 403)
    check("an admin makes and unmakes one", post_as(alice, "/api/admin/users/bob", {"is_admin": True}) == 200 and me(bob)["is_admin"]
          and post_as(alice, "/api/admin/users/bob", {"is_admin": False}) == 200 and not me(bob)["is_admin"])
    check("usernames can't be paths", req("POST", "/api/admin/users", {"username": "../x", "password": "password-3"}, alice)[0] == 400)

    req("POST", "/api/folders", {"path": "docs"}, alice)
    upload(alice, "docs/a.txt", b"first"); upload(alice, "docs/a.txt", b"second")
    disk = f"{data}/files/alice/docs/a.txt"
    check("cat shows an uploaded file", open(disk, "rb").read() == b"second")
    node = listing(alice, "docs")[0]
    versions = json.loads(req("GET", f"/api/versions/{node['id']}", cookie=alice)[1])
    check("overwriting keeps a version", len(versions) == 1)
    s, body, h = req("GET", "/api/content?path=docs/a.txt", cookie=alice)
    check("download", body == b"second" and h["content-disposition"].startswith("attachment") and h["x-content-type-options"] == "nosniff")
    s, body, h = req("GET", "/api/content?path=docs/a.txt", cookie=alice, headers={"Range": "bytes=1-3"})
    check("range download", s == 206 and body == b"eco" and h["content-range"] == "bytes 1-3/6")

    for path in ["../alice/docs/a.txt", "docs/a.txt"]:
        check(f"bob can't read alice's {path}", req("GET", f"/api/content?path={path}", cookie=bob)[0] in (400, 404))
    check("bob can't see versions by id", req("GET", f"/api/versions/{node['id']}", cookie=bob)[0] == 404)
    check("bob can't download a version", req("GET", f"/api/versions/{node['id']}/{versions[0]['id']}/content", cookie=bob)[0] == 404)
    s, loc = create(alice, "half.bin", 10)
    check("bob can't write alice's upload", send(bob, loc, 0, b"x" * 10)[0] == 403)
    check("wrong offset", send(alice, loc, 5, b"x" * 5)[0] == 409)
    check("too long", send(alice, loc, 0, b"x" * 11)[0] == 400)
    check("unfinished upload is not listed", all(n["name"] != "half.bin" for n in listing(alice)))
    check("no upload over the free space", create(alice, "huge.bin", 10**18)[0] == 413)

    with open(disk, "w") as f: f.write("edited in a shell")
    check("shell edit appears by itself", wait(lambda: listing(alice, "docs")[0]["size"] == 17))
    v = json.loads(req("GET", f"/api/versions/{node['id']}", cookie=alice)[1])[0]
    req("POST", f"/api/versions/{node['id']}/{v['id']}/restore", {}, alice)
    check("state before the shell edit restores", open(disk, "rb").read() == b"second")
    os.makedirs(f"{data}/files/alice/from-shell"); open(f"{data}/files/alice/from-shell/x", "w").write("x")
    check("new file in a new folder appears", wait(lambda: any(n["name"] == "x" for n in (listing(alice, "from-shell") if any(n["name"] == "from-shell" for n in listing(alice)) else []))))

    check("move", req("POST", "/api/move", {"from": "docs/a.txt", "to": "b.txt"}, alice)[0] == 200)
    check("delete", req("POST", "/api/trash", {"path": "b.txt"}, alice)[0] == 200)
    t = json.loads(req("GET", "/api/trash", cookie=alice)[1])[0]
    check("bob can't restore alice's trash", req("POST", f"/api/trash/{t['id']}/restore", {}, bob)[0] == 404)
    check("restore", req("POST", f"/api/trash/{t['id']}/restore", {}, alice)[0] == 200 and os.path.exists(f"{data}/files/alice/b.txt"))
    check("home itself can't be deleted", req("POST", "/api/trash", {"path": ""}, alice)[0] == 400)

    # a large upload with the server killed halfway
    block = os.urandom(8 << 20); blocks = max(2, BIG // 8); total = blocks * len(block)
    whole = hashlib.sha256()
    for i in range(blocks): whole.update(i.to_bytes(8, "big") + block[8:])
    chunk = lambda i: i.to_bytes(8, "big") + block[8:]
    s, loc = create(alice, "big.bin", total)
    for i in range(blocks // 2): assert send(alice, loc, i * len(block), chunk(i))[0] == 204
    c = http.client.HTTPConnection("127.0.0.1", PORT)
    c.putrequest("PATCH", loc)
    for k, v in {"Cookie": alice, "Origin": ORIGIN, "Upload-Offset": str(blocks // 2 * len(block)), "Content-Length": str(len(block))}.items(): c.putheader(k, v)
    c.endheaders(); c.send(chunk(blocks // 2)[:3_000_000]); time.sleep(1)
    server.send_signal(signal.SIGKILL); server.wait(); c.close()
    server = start(data)
    offset = int(req("HEAD", loc, cookie=alice)[2]["upload-offset"])
    check("upload resumes after the server is killed", offset > blocks // 2 * len(block), f"offset {offset} of {total}")
    while offset < total:
        i, within = divmod(offset, len(block))
        piece = chunk(i)[within:]
        assert send(alice, loc, offset, piece)[0] == 204
        offset += len(piece)
    got = hashlib.sha256()
    with open(f"{data}/files/alice/big.bin", "rb") as f:
        while b := f.read(1 << 20): got.update(b)
    check(f"{total >> 20} MB arrives intact", got.digest() == whole.digest())

    # the connection drops mid-chunk while the server keeps running (the common case)
    s, loc = create(alice, "drop.bin", 3 * len(block))
    send(alice, loc, 0, chunk(0))
    c = http.client.HTTPConnection("127.0.0.1", PORT)
    c.putrequest("PATCH", loc)
    for k, v in {"Cookie": alice, "Origin": ORIGIN, "Upload-Offset": str(len(block)), "Content-Length": str(2 * len(block))}.items(): c.putheader(k, v)
    c.endheaders(); c.send((chunk(1) + chunk(2))[:len(block) + 12345]); c.close()
    def head():
        s, _, h = req("HEAD", loc, cookie=alice)
        return int(h["upload-offset"]) if s == 200 else None
    check("dropped connection: offset is reported", wait(lambda: head() is not None))
    offset = head(); rest = (chunk(0) + chunk(1) + chunk(2))[offset:]
    check("dropped connection: resume", offset >= len(block) and send(alice, loc, offset, rest)[0] == 204, f"offset {offset}")
    check("dropped connection: file intact", open(f"{data}/files/alice/drop.bin", "rb").read() == chunk(0) + chunk(1) + chunk(2))

    # everything received, but the server died before saving it
    s, loc = create(alice, "late/done.bin", 5)
    with open(f"{data}/.cloudy/tmp/{loc.rsplit('/', 1)[1]}", "wb") as f: f.write(b"hello")
    server.send_signal(signal.SIGKILL); server.wait(); server = start(data)
    s, _, h = req("HEAD", loc, cookie=alice)
    check("asking about a finished upload saves it (in a folder that is gone)", s == 200 and h["upload-offset"] == "5"
          and open(f"{data}/files/alice/late/done.bin", "rb").read() == b"hello", f"status {s}")

    # a save that can't succeed must not look like success or lose the data
    s, loc = create(alice, "clash", 5)
    req("POST", "/api/folders", {"path": "clash"}, alice)
    check("save failure is a server error", send(alice, loc, 0, b"hello")[0] == 503)
    check("and stays one", req("HEAD", loc, cookie=alice)[0] == 503)
    req("POST", "/api/move", {"from": "clash", "to": "clash-folder"}, alice)
    check("then succeeds once possible", req("HEAD", loc, cookie=alice)[0] == 200 and open(f"{data}/files/alice/clash", "rb").read() == b"hello")

    os.makedirs(f"{data}/files/alice/locked"); os.chmod(f"{data}/files/alice/locked", 0)
    server.send_signal(signal.SIGKILL); server.wait(); server = start(data)
    with open(f"{data}/files/alice/seen.txt", "w") as f: f.write("x")
    check("an unreadable folder stops neither startup nor watching", wait(lambda: any(n["name"] == "seen.txt" for n in listing(alice))))
    os.chmod(f"{data}/files/alice/locked", 0o755)

    sharing(alice)
    hand_over(alice)
    audit_log(alice)
    tagging(alice)
    recently(alice)
    locking(alice)
    view_only(alice)
    links(alice)
    levels(alice)
    twice_at_once(alice)
    no_flood(alice)
    webdav(alice)
    office_and_news(alice)
    document_thumbnails(alice)
    def restart():
        global server
        server.kill(); server.wait(); server = start(data)
    recovery(alice, restart)
    find_and_view(alice)
    signing_in(alice)
    accounts(alice)
    own_email(alice)
    devices_and_server(alice)
    custom_roles(alice)
    webhooks(alice)
    notes(alice)
    pdf_saves(alice)
    google_import(alice)
    private_folder(alice)

    os.makedirs(f"{data}/files/alice/many")
    for i in range(5000): open(f"{data}/files/alice/many/file-{i:04}.txt", "w").write(str(i))
    check("5000 files appear", wait(lambda: any(n["name"] == "many" for n in listing(alice)) and len(listing(alice, "many")) == 5000, 90))
    t0 = time.time(); n = len(listing(alice, "many")); took = time.time() - t0
    check("5000-file folder lists in under 1 s", n == 5000 and took < 1, f"{took * 1000:.0f} ms")

    secret = json.loads(req("POST", "/api/me/2fa/setup", {}, bob)[1])["secret"]
    s, body, _ = req("POST", "/api/me/2fa/enable", {"code": code(secret)}, bob)
    recovery = json.loads(body)["recovery"]
    check("2FA turns on, with recovery codes", s == 200 and len(recovery) == 8)
    check("a recovery code signs in once",
          req("POST", "/api/login", {"username": "bob", "password": "password-2", "code": recovery[0]})[0] == 200
          and req("POST", "/api/login", {"username": "bob", "password": "password-2", "code": recovery[0]})[0] == 401)
    s, body, _ = req("POST", "/api/login", {"username": "bob", "password": "password-2"})
    check("password alone is no longer enough", s == 401 and b"totp_required" in body)
    time.sleep(31 - time.time() % 30)
    c1 = code(secret)
    check("sign in with a code", req("POST", "/api/login", {"username": "bob", "password": "password-2", "code": c1})[0] == 200)
    check("a code works once", req("POST", "/api/login", {"username": "bob", "password": "password-2", "code": c1})[0] == 401)
    check("sign-up is closed by default", req("POST", "/api/signup", {"username": "eve", "password": "password-3"})[0] == 403)
    token = json.loads(req("POST", "/api/admin/invites", {}, alice)[1])["token"]
    carol = session("/api/signup", {"username": "carol", "password": "password-4", "invite": token})
    check("an invite makes one account", req("POST", "/api/signup", {"username": "dave", "password": "password-5", "invite": token})[0] == 403)
    check("non-admin can't invite or change accounts", req("POST", "/api/admin/invites", {}, carol)[0] == 403
          and req("POST", "/api/admin/users/alice", {"disabled": True}, carol)[0] == 403)
    req("POST", "/api/admin/users/carol", {"disabled": True}, alice)
    check("a deactivated account is out", req("GET", "/api/me", cookie=carol)[0] == 401
          and req("POST", "/api/login", {"username": "carol", "password": "password-4"})[0] == 401)
    for _ in range(12): s = req("POST", "/api/login", {"username": "alice", "password": "wrong-password"})[0]
    check("password guessing is throttled", s == 429)
finally:
    server.kill(); server.wait()
    subprocess.run(["docker", "rm", "-f", "cloudy-e2e-worker"], capture_output=True)
    shutil.rmtree(data, ignore_errors=True)
    psql(f"DROP DATABASE IF EXISTS {DB} WITH (FORCE)")
print(f"\n{len(fails)} failed" if fails else "\nall passed")
sys.exit(1 if fails else 0)
