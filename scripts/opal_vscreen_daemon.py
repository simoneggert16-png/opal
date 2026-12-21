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
    parser.add_argument("--url", default="https://www.instagram.com/")
    parser.add_argument("--actions", help="Optional JSON file with fast batch actions")
    parser.add_argument("--out", help="Optional output screenshot path")
    args = parser.parse_args()

    PROFILE_DIR.mkdir(parents=True, exist_ok=True)
    headless = (args.mode != "login")

    with sync_playwright() as p:
        if headless:
            ctx = p.chromium.launch_persistent_context(
                user_data_dir=str(PROFILE_DIR),
                headless=True,
                viewport={"width": 1920, "height": 1080},
                args=["--disable-blink-features=AutomationControlled"],
            )
        else:
            # Interactive login mode: native responsive window (NO 1920x1080 clip, NO screenshot flicker!)
            ctx = p.chromium.launch_persistent_context(
                user_data_dir=str(PROFILE_DIR),
                headless=False,
                no_viewport=True,
                args=[
                    "--disable-blink-features=AutomationControlled",
                    "--window-size=1280,820",
                    "--window-position=80,40",
                ],
            )

        page = ctx.pages[0] if ctx.pages else ctx.new_page()
        if args.mode == "login":
            write_status("Interactive login window open (smooth mode) — close browser when signed in", args.url, fps=0)
            page.goto("https://www.instagram.com/", wait_until="domcontentloaded", timeout=25000)
            for tab_url in [
                "https://business.facebook.com/overview",
                "https://signpath.org/apply",
            ]:
                try:
                    t = ctx.new_page()
                    t.goto(tab_url, wait_until="domcontentloaded", timeout=15000)
                except Exception:
                    pass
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

            if args.out:
                page.screenshot(path=args.out, full_page=False)
            snap_preview(page, f"Completed on Virtual Screen ({page.title()})")
            print(json.dumps({"ok": True, "url": page.url, "title": page.title()}))
        try:
            ctx.close()
        except Exception:
            pass


if __name__ == "__main__":
    main()
