# TEST ONLY: acts like a slow connection. The server's answer to a logout arrives 0.5 s late, so the app's other requests
# already get rejected while it's still logging out. They're 0.25 s late, so that some are always going.
import http.client, os, sys, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

FAIL_FILE = sys.argv[1]  # while this file exists, logging out fails after 1.5 s


class Proxy(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):
        pass

    def handle_any(self):
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        path = self.path.split("?")[0]
        if path.endswith("/logout") and os.path.exists(FAIL_FILE):
            time.sleep(1.5)
            data = b'{"errcode":"M_UNKNOWN","error":"Test: logging out fails"}'
            self.send_response(500)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
            return
        if not any(x in path for x in ("/logout", "/login", "/sync", "/versions", "/capabilities", "/keys/upload")):
            time.sleep(0.25)
        c = http.client.HTTPConnection("127.0.0.1", 8008, timeout=90)
        try:
            c.request(self.command, self.path, body or None, {k: v for k, v in self.headers.items() if k.lower() not in ("host", "connection", "accept-encoding")})
            r = c.getresponse()
            data = r.read()
        except OSError:
            self.close_connection = True
            return
        finally:
            c.close()
        if path.endswith("/logout"):
            time.sleep(0.5)
        self.send_response(r.status)
        for k, v in r.getheaders():
            if k.lower() not in ("transfer-encoding", "connection", "content-length", "server", "date"):
                self.send_header(k, v)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        try:
            self.wfile.write(data)
        except OSError:
            self.close_connection = True  # the app no longer wants the answer

    do_GET = do_POST = do_PUT = do_DELETE = do_OPTIONS = handle_any


ThreadingHTTPServer.daemon_threads = True
ThreadingHTTPServer.handle_error = lambda *args: None  # the app drops connections when it logs out or quits
ThreadingHTTPServer(("127.0.0.1", 8009), Proxy).serve_forever()
