"""Fast HTTP Range-capable + SPA-fallback local server for Opal Flagship Website (http://localhost:8420)
so all routes (/, /workflows, /architecture, /pricing, /docs), 10 60fps MP4 films, WebGL2 .glb models,
and Opal-Setup.exe serve cleanly with hardened path, dotfile, PDB, and Range protections."""
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import mimetypes
import os
import re
import stat
import sys
import urllib.parse

mimetypes.add_type("model/gltf-binary", ".glb")
mimetypes.add_type("video/mp4", ".mp4")
mimetypes.add_type("text/plain; charset=utf-8", ".ps1")

WEB_ROOT = Path(__file__).resolve().parent.parent / "website"
WEB_ROOT_RESOLVED = WEB_ROOT.resolve()
PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 8420
RANGE_RE = re.compile(r"^bytes=(\d+)-(\d*)$")


class RangeSPAHTTPRequestHandler(SimpleHTTPRequestHandler):
    def __init__(self, *args, **kwargs):
        super().__init__(*args, directory=str(WEB_ROOT_RESOLVED), **kwargs)

    def guess_type(self, path: str) -> str:
        if path.lower().endswith(".ps1"):
            return "text/plain; charset=utf-8"
        return super().guess_type(path)

    def list_directory(self, path):
        # Never expose directory listings when index.html is absent
        self.send_error(404, "File not found")
        return None

    def end_headers(self):
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("Cache-Control", "no-cache")
        super().end_headers()

    def _is_forbidden_target(self, target: Path) -> bool:
        try:
            rel = target.relative_to(WEB_ROOT_RESOLVED)
        except ValueError:
            return True
        if any(part.startswith(".") for part in rel.parts):
            return True
        if target.suffix.lower() == ".pdb":
            return True
        return False

    def _resolve_request_target(self) -> Path | None:
        raw_path = self.path.split("?", 1)[0].split("#", 1)[0]
        decoded = urllib.parse.unquote(raw_path)
        if "\x00" in decoded or "\\" in decoded:
            return None

        segments = [seg for seg in decoded.split("/") if seg]
        if any(seg.startswith(".") for seg in segments):
            return None
        if decoded.lower().endswith(".pdb"):
            return None

        candidate = WEB_ROOT_RESOLVED.joinpath(*segments) if segments else WEB_ROOT_RESOLVED
        resolved = candidate.resolve(strict=False)
        if not resolved.is_relative_to(WEB_ROOT_RESOLVED):
            return None
        if resolved != WEB_ROOT_RESOLVED and self._is_forbidden_target(resolved):
            return None

        if resolved.is_dir():
            index_file = (resolved / "index.html").resolve(strict=False)
            if not index_file.is_relative_to(WEB_ROOT_RESOLVED) or self._is_forbidden_target(index_file):
                return None
            if index_file.is_file():
                return index_file
            return None

        if not resolved.exists():
            # SPA client-side route fallback ONLY for extensionless routes (never dotfiles or .pdb)
            last_seg = segments[-1] if segments else ""
            if "." not in last_seg:
                spa_index = (WEB_ROOT_RESOLVED / "index.html").resolve(strict=False)
                if spa_index.is_relative_to(WEB_ROOT_RESOLVED) and spa_index.is_file():
                    return spa_index
            return None

        if self._is_forbidden_target(resolved):
            return None
        return resolved

    def _send_attachment_header_if_exe(self, target: Path) -> None:
        if target.suffix.lower() == ".exe":
            safe_name = re.sub(r'[^A-Za-z0-9._-]', "_", target.name) or "Opal-Setup.exe"
            self.send_header("Content-Disposition", f'attachment; filename="{safe_name}"')

    def send_head(self):
        self._range_remaining = None
        target = self._resolve_request_target()
        if target is None:
            self.send_error(404, "File not found")
            return None

        try:
            f = open(target, "rb")
        except OSError:
            self.send_error(404, "File not found")
            return None

        try:
            st = os.fstat(f.fileno())
            if not stat.S_ISREG(st.st_mode):
                f.close()
                self.send_error(404, "File not found")
                return None

            fsize = st.st_size
            ctype = self.guess_type(str(target))
            range_hdr = self.headers.get("Range")

            if range_hdr:
                m = RANGE_RE.match(range_hdr.strip())
                if m:
                    start = int(m.group(1))
                    end = int(m.group(2)) if m.group(2) else fsize - 1
                    if fsize == 0 or start >= fsize or start > end:
                        f.close()
                        self.send_response(416)
                        self.send_header("Content-Range", f"bytes */{fsize}")
                        self.send_header("Content-Length", "0")
                        self.end_headers()
                        return None

                    end = min(end, fsize - 1)
                    length = end - start + 1
                    f.seek(start)

                    self.send_response(206)
                    self.send_header("Content-Type", ctype)
                    self.send_header("Content-Range", f"bytes {start}-{end}/{fsize}")
                    self.send_header("Content-Length", str(length))
                    self.send_header("Last-Modified", self.date_time_string(st.st_mtime))
                    self._send_attachment_header_if_exe(target)
                    self.end_headers()
                    self._range_remaining = length
                    return f

            self.send_response(200)
            self.send_header("Content-Type", ctype)
            self.send_header("Content-Length", str(fsize))
            self.send_header("Last-Modified", self.date_time_string(st.st_mtime))
            self._send_attachment_header_if_exe(target)
            self.end_headers()
            return f
        except Exception:
            f.close()
            raise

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
