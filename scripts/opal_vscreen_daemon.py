"""
Opal Virtual Screen — Ultra-Fast 1920x1080 Background Browser Workspace.
- Headless mode: 1920x1080 virtual screen with live JPEG preview for Opal's Peek window
  (zero cursor steal, zero focus steal on the user's real monitors).
- Interactive login mode: Clean responsive window (no_viewport=True) with ZERO periodic
  screenshots so it NEVER flashes, flickers, or clips cookie banners.
"""
import argparse
import json
import os
import time
import urllib.parse
import uuid
from pathlib import Path
from playwright.sync_api import sync_playwright

LOCAL_APP_DATA = os.environ.get("LOCALAPPDATA", str(Path.home() / "AppData" / "Local"))
VSCREEN_DIR = Path(LOCAL_APP_DATA) / "Opal" / "VirtualScreen"
PROFILE_DIR = VSCREEN_DIR / "BrowserProfile"
UPLOADS_DIR = VSCREEN_DIR / "uploads"
OUT_DIR = VSCREEN_DIR / "out"
LIVE_FRAME = VSCREEN_DIR / "live_frame.jpg"
STATUS_JSON = VSCREEN_DIR / "status.json"

ALLOWED_ACTION_KINDS = frozenset({"goto", "click", "fill", "press", "wait", "upload"})


def validate_http_url(url: str, label: str = "url") -> str:
    """Allow ONLY http:// and https:// URLs with a non-empty host (blocks file://, javascript:, etc.)."""
    if not isinstance(url, str) or not url.strip():
        raise ValueError(f"Invalid {label}: URL must be a non-empty string")
    candidate = url.strip()
    if any(ch in candidate for ch in ("\r", "\n", "\x00")):
        raise ValueError(f"Invalid {label}: URL contains forbidden control characters")
    parsed = urllib.parse.urlparse(candidate)
    if parsed.scheme.lower() not in ("http", "https") or not parsed.netloc:
        raise ValueError(
            f"Blocked {label} '{candidate}': only http:// and https:// URLs with a non-empty host are allowed"
        )
    return candidate


def sanitize_url_for_status(url: str) -> str:
    """Strip query string, fragment, and embedded userinfo so OAuth tokens/codes never hit status.json."""
    if not isinstance(url, str) or not url:
        return ""
    parsed = urllib.parse.urlsplit(url)
    if parsed.scheme and parsed.netloc:
        hostname = parsed.hostname or ""
        if ":" in hostname and not hostname.startswith("["):
            hostname = f"[{hostname}]"
        netloc = f"{hostname}:{parsed.port}" if parsed.port else hostname
        return urllib.parse.urlunsplit((parsed.scheme, netloc, parsed.path, "", ""))
    return urllib.parse.urlunsplit((parsed.scheme, parsed.netloc, parsed.path, "", ""))


def resolve_confined_path(raw_path: str, allowed_root: Path, label: str, must_exist: bool = False) -> Path:
    """Confine a filesystem path strictly inside allowed_root (blocks traversal & symlink escapes)."""
    if not isinstance(raw_path, str) or not raw_path.strip():
        raise ValueError(f"Invalid {label}: path must be a non-empty string")
    if "\x00" in raw_path:
        raise ValueError(f"Invalid {label}: path contains null byte")
    allowed_root.mkdir(parents=True, exist_ok=True)
    root_resolved = allowed_root.resolve()
    candidate = Path(raw_path)
    if not candidate.is_absolute():
        candidate = root_resolved / candidate
    resolved = candidate.resolve()
    if not resolved.is_relative_to(root_resolved) or resolved == root_resolved:
        raise ValueError(
            f"Blocked {label} '{raw_path}': path must remain strictly inside '{root_resolved}'"
        )
    if must_exist and not resolved.is_file():
        raise FileNotFoundError(f"{label} file does not exist: {resolved}")
    return resolved


def atomic_replace_with_retry(tmp_path: Path, dest_path: Path, retries: int = 8, delay: float = 0.04) -> None:
    """Replace destination atomically with retry on Windows transient sharing/PermissionError."""
    last_err: Exception | None = None
    for attempt in range(retries):
        try:
            tmp_path.replace(dest_path)
            return
        except PermissionError as exc:
            last_err = exc
            if attempt < retries - 1:
                time.sleep(delay * (attempt + 1))
    try:
        tmp_path.unlink(missing_ok=True)
    except OSError:
        pass
    if last_err is not None:
        raise last_err


def write_status(status: str, target: str, fps: int = 12) -> None:
    VSCREEN_DIR.mkdir(parents=True, exist_ok=True)
    tmp = VSCREEN_DIR / f".status.{os.getpid()}.{uuid.uuid4().hex}.tmp"
    payload = json.dumps({
        "status": status,
        "target": sanitize_url_for_status(target),
        "fps": fps,
        "updated": time.time(),
    })
    try:
        tmp.write_text(payload, encoding="utf-8")
        atomic_replace_with_retry(tmp, STATUS_JSON)
    except Exception:
        try:
            tmp.unlink(missing_ok=True)
        except OSError:
            pass
        raise


def snap_preview(page, status: str) -> None:
    VSCREEN_DIR.mkdir(parents=True, exist_ok=True)
    tmp = VSCREEN_DIR / f".live_frame.{os.getpid()}.{uuid.uuid4().hex}.tmp.jpg"
    try:
        page.screenshot(path=str(tmp), type="jpeg", quality=78)
        atomic_replace_with_retry(tmp, LIVE_FRAME)
        write_status(status, page.url, fps=15)
    except Exception:
        try:
            tmp.unlink(missing_ok=True)
        except OSError:
            pass


def load_and_validate_actions(actions_arg: str | None) -> list[dict]:
    if actions_arg is None:
        return []
    actions_path = Path(actions_arg)
    if not actions_path.is_file():
        raise FileNotFoundError(f"Actions file not found: {actions_path}")
    raw_steps = json.loads(actions_path.read_text(encoding="utf-8"))
    if not isinstance(raw_steps, list):
        raise ValueError(f"Actions file must contain a JSON array of step objects: {actions_path}")

    validated_steps: list[dict] = []
    for idx, step in enumerate(raw_steps):
        if not isinstance(step, dict):
            raise ValueError(f"Invalid step[{idx}]: expected a JSON object")
        kind = step.get("kind")
        if kind not in ALLOWED_ACTION_KINDS:
            raise ValueError(f"Unsupported action step[{idx}].kind: {kind!r}")

        sanitized = dict(step)
        if kind == "goto":
            sanitized["url"] = validate_http_url(step.get("url", ""), f"step[{idx}].url")
        elif kind == "upload":
            raw_upload = step.get("path")
            if isinstance(raw_upload, str):
                sanitized["path"] = str(
                    resolve_confined_path(raw_upload, UPLOADS_DIR, f"step[{idx}].path", must_exist=True)
                )
            elif isinstance(raw_upload, list) and raw_upload and all(isinstance(x, str) for x in raw_upload):
                sanitized["path"] = [
                    str(resolve_confined_path(item, UPLOADS_DIR, f"step[{idx}].path[{sub_idx}]", must_exist=True))
                    for sub_idx, item in enumerate(raw_upload)
                ]
            else:
                raise ValueError(f"Invalid step[{idx}].path for upload: expected path string or list of path strings")
        validated_steps.append(sanitized)

    return validated_steps


def main() -> None:
    parser = argparse.ArgumentParser(description="Opal Virtual Screen Background Runner")
    parser.add_argument("mode", choices=["run", "login", "snap"], default="snap", nargs="?")
    parser.add_argument("--url", default="https://opalbridge.ch/")
    parser.add_argument("--actions", help="Optional JSON file with fast batch actions")
    parser.add_argument("--out", help="Optional output screenshot path (confined to VirtualScreen/out)")
    args = parser.parse_args()

    target_url = validate_http_url(args.url, "--url")
    out_path = resolve_confined_path(args.out, OUT_DIR, "--out", must_exist=False) if args.out else None
    steps = load_and_validate_actions(args.actions)

    PROFILE_DIR.mkdir(parents=True, exist_ok=True)
    headless = (args.mode != "login")

    with sync_playwright() as p:
        if headless:
            ctx = p.chromium.launch_persistent_context(
                user_data_dir=str(PROFILE_DIR),
                channel="chrome",
                headless=True,
                viewport={"width": 1920, "height": 1080},
            )
        else:
            # Interactive login mode: real installed Chrome binary + native responsive window (zero flicker/clip)
            ctx = p.chromium.launch_persistent_context(
                user_data_dir=str(PROFILE_DIR),
                channel="chrome",
                headless=False,
                no_viewport=True,
                args=[
                    "--window-size=1280,820",
                    "--window-position=80,40",
                ],
            )

        try:
            page = ctx.pages[0] if ctx.pages else ctx.new_page()
            if args.mode == "login":
                write_status(
                    "Interactive login window open (smooth mode) — close browser when signed in",
                    target_url,
                    fps=0,
                )
                page.goto(target_url, wait_until="domcontentloaded", timeout=25000)
                page.bring_to_front()
                # NEVER take screenshots in interactive mode (prevents tab switching / flashing!)
                while True:
                    try:
                        if len(ctx.pages) == 0:
                            break
                        time.sleep(0.5)
                    except Exception:
                        break
                write_status("Interactive sign-in closed — Virtual Screen ready", "https://opalbridge.ch", fps=0)
            else:
                safe_display_url = sanitize_url_for_status(target_url)
                write_status(f"Opening {safe_display_url} in Virtual Screen...", target_url)
                page.goto(target_url, wait_until="domcontentloaded", timeout=30000)
                page.wait_for_timeout(1200)
                snap_preview(page, f"Loaded {page.title()}")

                for idx, step in enumerate(steps):
                    kind = step["kind"]
                    if kind == "goto":
                        step_url = validate_http_url(step["url"], f"step[{idx}].url")
                        page.goto(step_url, wait_until="domcontentloaded", timeout=30000)
                    elif kind == "click":
                        page.locator(step["selector"]).first.click(timeout=10000)
                    elif kind == "fill":
                        page.locator(step["selector"]).first.fill(step["value"], timeout=10000)
                    elif kind == "press":
                        page.keyboard.press(step["key"])
                    elif kind == "wait":
                        page.wait_for_timeout(int(step.get("ms", 500)))
                    elif kind == "upload":
                        upload_files = step["path"]
                        if isinstance(upload_files, str):
                            checked_files: str | list[str] = str(
                                resolve_confined_path(upload_files, UPLOADS_DIR, f"step[{idx}].path", must_exist=True)
                            )
                        else:
                            checked_files = [
                                str(resolve_confined_path(f, UPLOADS_DIR, f"step[{idx}].path", must_exist=True))
                                for f in upload_files
                            ]
                        page.locator(step["selector"]).first.set_input_files(checked_files)
                    snap_preview(page, f"Step {idx + 1}/{len(steps)}: {kind}")

                if out_path is not None:
                    out_path.parent.mkdir(parents=True, exist_ok=True)
                    final_out = resolve_confined_path(str(out_path), OUT_DIR, "--out", must_exist=False)
                    page.screenshot(path=str(final_out), full_page=False)

                snap_preview(page, f"Completed on Virtual Screen ({page.title()})")
                print(json.dumps({
                    "ok": True,
                    "url": sanitize_url_for_status(page.url),
                    "title": page.title(),
                }))
        finally:
            try:
                ctx.close()
            except Exception:
                pass


if __name__ == "__main__":
    main()
