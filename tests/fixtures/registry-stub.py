"""A registry on a loopback port for the CI push tests (unit/ci_registry_repush.bats). It takes any blob, and a
manifest for a new tag; a manifest for a tag it holds is refused with 403. With the argument `closed` every
manifest is, and with `flaky` the first HEAD gets no answer. Prints its port once bound."""
import hashlib
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer

closed = sys.argv[1:] == ["closed"]
drops = [1] if sys.argv[1:] == ["flaky"] else []
tags = {}


class Handler(BaseHTTPRequestHandler):
    def answer(self, code, **headers):
        self.send_response(code)
        for name, value in headers.items():
            self.send_header(name.replace("_", "-"), value)
        self.send_header("Content-Length", "0")
        self.end_headers()

    def do_HEAD(self):
        if drops:
            drops.pop()
            self.close_connection = True
            return
        digest = tags.get(self.path)
        self.answer(200, Docker_Content_Digest=digest) if digest else self.answer(404)

    def do_POST(self):
        self.rfile.read(int(self.headers.get("Content-Length") or 0))
        self.answer(202, Location="/v2/upload")

    def do_PUT(self):
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        if "/manifests/" not in self.path:
            self.answer(201)
        elif closed or self.path in tags:
            self.answer(403)
        else:
            tags[self.path] = "sha256:" + hashlib.sha256(body).hexdigest()
            self.answer(201)

    def log_message(self, *args):
        pass


server = HTTPServer(("127.0.0.1", 0), Handler)
print(server.server_port, flush=True)
server.serve_forever()
