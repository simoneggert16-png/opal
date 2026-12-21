"""
Opal Virtual Screen — Ultra-Fast 1920x1080 Background Browser Workspace.
Runs completely headless (zero cursor steal, zero focus steal on Simon's main monitors)
while streaming live JPEG preview frames to %LOCALAPPDATA%/Opal/VirtualScreen/live_frame.jpg
so the Opal Dynamic Island 'Peek Virtual Screen' window shows real-time progress.
Usage:
  python opal_vscreen_daemon.py run --url https://opalbridge.ch --actions actions.json
  python opal_vscreen_daemon.py login --url https://www.tiktok.com/login   (interactive sign-in once -> persists profile)
"""
import argparse
import json
import os
import sys
import time
from pathlib import Path
from playwright.sync_api import sync_playwright

LOCAL_APP_DATA = os.environ.get("LOCALAPPDATA", str(Path.home() / "AppData" / "Local"))
VSCREEN_DIR = Path(LOCAL_APP_DATA) / "Opal" / "VirtualScreen"
PROFILE_DIR = VSCREEN_DIR / "BrowserProfile"
LIVE_FRAME = VSCREEN_DIR / "live_frame.jpg"
STATUS_JSON = VSCREEN_DIR / "status.json"


def write_status(status: str, target: str, fps: int = 12):
    VSCREEN_DIR.mkdir(parents=True, exist_ok=True)
    tmp = STATUS_JSON.with_suffix(".tmp")
    tmp.write_text(json.dumps({
        "status": status,
        "target": target,
        "fps": fps,
        "updated": time.time(),
    }), encoding="utf-8")
    tmp.replace(STATUS_JSON)


def snap_preview(page, status: str):
    VSCREEN_DIR.mkdir(parents=True, exist_ok=True)
    tmp = LIVE_FRAME.with_suffix(".tmp.jpg")
    try:
        page.screenshot(path=str(tmp), type="jpeg", quality=78)
        tmp.replace(LIVE_FRAME)
        write_status(status, page.url, fps=15)
    except Exception:
        pass


def main():
    parser = argparse.ArgumentParser(description="Opal Virtual Screen Background Runner")
    parser.add_argument("mode", choices=["run", "login", "snap"], default="snap", nargs="?")
    parser.add_argument("--url", default="https://opalbridge.ch")
    parser.add_argument("--actions", help="Optional JSON file with fast batch actions")
    parser.add_argument("--out", help="Optional output screenshot path")
    args = parser.parse_args()

    PROFILE_DIR.mkdir(parents=True, exist_ok=True)
    headless = (args.mode != "login")

    with sync_playwright() as p:
        ctx = p.chromium.launch_persistent_context(
            user_data_dir=str(PROFILE_DIR),
            headless=headless,
            viewport={"width": 1920, "height": 1080},
            args=["--disable-blink-features=AutomationControlled"],
        )
        page = ctx.pages[0] if ctx.pages else ctx.new_page()
        write_status(f"Opening {args.url} in Virtual Screen...", args.url)
        page.goto(args.url, wait_until="domcontentloaded", timeout=30000)
        page.wait_for_timeout(1200)
        snap_preview(page, f"Loaded {page.title()}")

        if args.actions and Path(args.actions).exists():
            steps = json.loads(Path(args.actions).read_text(encoding="utf-8"))
            for idx, step in enumerate(steps):
                kind = step.get("kind")
                if kind == "goto":
                    page.goto(step["url"], wait_until="domcontentloaded", timeout=30000)
                elif kind == "click":
                    page.locator(step["selector"]).first.click(timeout=10000)
                elif kind == "fill":
                    page.locator(step["selector"]).first.fill(step["value"], timeout=10000)
                elif kind == "press":
                    page.keyboard.press(step["key"])
                elif kind == "wait":
                    page.wait_for_timeout(int(step.get("ms", 500)))
                elif kind == "upload":
                    page.locator(step["selector"]).first.set_input_files(step["path"])
                snap_preview(page, f"Step {idx + 1}/{len(steps)}: {kind}")

        if args.mode == "login":
            write_status("Interactive login window open — sign in once, then close browser for background mode", page.url, fps=5)
            extra_tabs = [
                "https://www.tiktok.com/tiktokstudio/upload",
                "https://www.instagram.com/",
                "https://business.facebook.com/overview",
                "https://about.signpath.io/product/open-source",
                "https://www.microsoft.com/en-us/wdsi/filesubmission",
            ]
            for tab_url in extra_tabs:
                try:
                    t = ctx.new_page()
                    t.goto(tab_url, wait_until="domcontentloaded", timeout=15000)
                except Exception:
                    pass
            page.bring_to_front()
            while ctx.pages:
                try:
                    snap_preview(ctx.pages[0], "Interactive Virtual Screen sign-in")
                except Exception:
                    break
                time.sleep(0.5)
        else:
            if args.out:
                page.screenshot(path=args.out, full_page=False)
            snap_preview(page, f"Completed on Virtual Screen ({page.title()})")
            print(json.dumps({"ok": True, "url": page.url, "title": page.title()}))
        ctx.close()


if __name__ == "__main__":
    main()
