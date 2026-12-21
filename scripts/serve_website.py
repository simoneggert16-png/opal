"""Fast HTTP Range-capable + SPA-fallback local server for Opal Flagship Website (http://localhost:8420)
so all routes (/, /workflows, /architecture, /pricing, /docs), 10 60fps MP4 films, WebGL2 .glb models,
and Opal-Setup.exe serve cleanly."""
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import mimetypes
import os
import re
import sys

mimetypes.add_type("model/gltf-binary", ".glb")
mimetypes.add_type("video/mp4", ".mp4")

WEB_ROOT = Path(__file__).resolve().parent.parent / "website"
PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 8420


class RangeSPAHTTPRequestHandler(SimpleHTTPRequestHandler):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, directory=str(WEB_ROOT), **kwargs)

    def end_headers(self):
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("Cache-Control", "no-cache")
        if self.path.split("?")[0].endswith(".exe"):
            self.send_header("Content-Disposition", 'attachment; filename="Opal-Setup.exe"')
        super().end_headers()

    def send_head(self):
        clean_url = self.path.split("?", 1)[0].split("#", 1)[0]
        path = self.translate_path(self.path)
        if os.path.isdir(path):
            return super().send_head()
        if not os.path.exists(path):
            # SPA client-side route fallback for /workflows, /architecture, /pricing, /docs
            if "." not in Path(clean_url).name:
                self.path = "/index.html"
                path = str(WEB_ROOT / "index.html")
            else:
                self.send_error(404, "File not found")
                return None

        ctype = self.guess_type(path)
        fsize = os.path.getsize(path)
        range_hdr = self.headers.get("Range")
        if range_hdr:
            m = re.match(r"bytes=(\d+)-(\d*)", range_hdr)
            if m:
                start = int(m.group(1))
                end = int(m.group(2)) if m.group(2) else fsize - 1
                end = min(end, fsize - 1)
                if start <= end < fsize:
                    self.send_response(206)
                    self.send_header("Content-type", ctype)
                    self.send_header("Content-Range", f"bytes {start}-{end}/{fsize}")
                    self.send_header("Content-Length", str(end - start + 1))
                    self.end_headers()
                    f = open(path, "rb")
                    f.seek(start)
                    self._range_remaining = end - start + 1
                    return f

        self._range_remaining = None
        return super().send_head()

    def copyfile(self, source, outputfile):
        rem = getattr(self, "_range_remaining", None)
        if rem is None:
            return super().copyfile(source, outputfile)
        buf = 65536
        while rem > 0:
            chunk = source.read(min(buf, rem))
            if not chunk:
                break
            outputfile.write(chunk)
            rem -= len(chunk)

    def log_message(self, fmt, *args):
        pass


if __name__ == "__main__":
    srv = ThreadingHTTPServer(("127.0.0.1", PORT), RangeSPAHTTPRequestHandler)
    print(f"OPAL_SERVER_READY http://localhost:{PORT}", flush=True)
    srv.serve_forever()
