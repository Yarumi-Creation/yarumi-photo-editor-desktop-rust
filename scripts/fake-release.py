"""Serves a package on this computer as if it were a newer release, to try "Update now" before publishing.

    python scripts/fake-release.py 9.0.0 dist/yarumi-photo-<v>-windows-x64.zip (or ...-linux-x86_64.tar.gz)

Then start an installed Yarumi Photo with YARUMI_REPO_URL=http://127.0.0.1:8765
"""

import hashlib
import http.server
import io
import re
import sys
import tarfile
from pathlib import Path

version, package = sys.argv[1], Path(sys.argv[2])
name = re.sub(r"^yarumi-photo-[\d.]+-", f"yarumi-photo-{version}-", package.name)
data = package.read_bytes()
if name.endswith(".tar.gz"):
    # The top folder carries the version too.
    out = io.BytesIO()
    with tarfile.open(fileobj=io.BytesIO(data)) as src, tarfile.open(fileobj=out, mode="w:gz", compresslevel=1) as dst:
        for m in src:
            f = src.extractfile(m) if m.isfile() else None
            m.name = re.sub(r"^yarumi-photo-[\d.]+-", f"yarumi-photo-{version}-", m.name)
            dst.addfile(m, f)
    data = out.getvalue()
files = {name: data, "SHA256SUMS": f"{hashlib.sha256(data).hexdigest()}  {name}\n".encode()}


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        body = files.get(self.path.removeprefix(f"/releases/download/v{version}/"))
        if self.path == "/releases/latest":
            self.send_response(302)
            self.send_header("Location", f"/releases/tag/v{version}")
            body = b""
        elif self.path == f"/releases/tag/v{version}":
            self.send_response(200)
            body = b"ok"
        elif body is None:
            self.send_response(404)
            body = b""
        else:
            self.send_response(200)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


print(f"{version} at http://127.0.0.1:8765", flush=True)
http.server.ThreadingHTTPServer(("127.0.0.1", 8765), Handler).serve_forever()
