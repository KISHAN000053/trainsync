"""Capture the actual local Rust receiver UI using a synthetic PCM source.

Run from repository root after cargo build, and optionally set CHROMIUM_BIN.
Generated images/reports stay beside this script.
"""
from pathlib import Path
import subprocess
import re
import json
import os
import secrets
from playwright.sync_api import sync_playwright

out = Path(__file__).resolve().parent
root = out.parents[2]
source_sha = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root, text=True).strip()
token = secrets.token_hex(8)
host = subprocess.Popen(
    [str(root / "rust/target/debug/examples/sim_host"), token, "1800", "2"],
    stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, cwd=root,
)
report = {
    "source_sha": source_sha,
    "fixture": "actual Rust sim_host, generated PCM, two Chromium mobile viewports on loopback",
    "host_ready": False,
    "events": [],
}
try:
    line = host.stdout.readline()
    m = re.search(r"port=(\d+)", line)
    assert m, "Synthetic host did not report its listening port"
    url = f"http://127.0.0.1:{m.group(1)}/?t={token}"
    report["host_ready"] = True
    with sync_playwright() as pw:
        browser = pw.chromium.launch(
            executable_path=os.environ.get("CHROMIUM_BIN"), headless=True,
            args=["--no-sandbox", "--autoplay-policy=no-user-gesture-required", "--disable-dev-shm-usage"],
        )
        report["chromium_version"] = browser.version
        pages, errors = [], []
        for _ in range(2):
            ctx = browser.new_context(viewport={"width": 390, "height": 900},
                device_scale_factor=2, is_mobile=True, has_touch=True, locale="en-US")
            page = ctx.new_page()
            page.on("pageerror", lambda error: errors.append(str(error)))
            page.goto(url, wait_until="load")
            page.locator("#joinBtn").wait_for()
            pages.append(page)

        def snapshots(name):
            receivers = []
            for i, page in enumerate(pages):
                page.screenshot(path=str(out / f"{name}-{i+1}.png"), animations="disabled")
                row = {
                    "status": page.locator("#statusText").inner_text(),
                    "hint": page.locator("#heroHint").inner_text(),
                    "frames": page.locator("#metricFrames").inner_text(),
                    "format": page.locator("#metricFormat").inner_text(),
                    "lip": page.locator("#lipSyncValue").inner_text(),
                    "buffer": page.locator("#bufferTargetReadout").inner_text(),
                    "frame_sub": page.locator("#metricFrameSub").inner_text(),
                    "clock": page.locator("#metricClockSub").inner_text(),
                    "scrollWidth": page.evaluate("document.documentElement.scrollWidth"),
                    "clientWidth": page.evaluate("document.documentElement.clientWidth"),
                }
                assert row["scrollWidth"] == row["clientWidth"], row
                # Never put the temporary invitation token in published metadata.
                receivers.append(row)
            report["events"].append({"name": name, "receivers": receivers})
            return receivers

        snapshots("waiting")
        for page in pages:
            page.locator("#joinBtn").tap()
        for page in pages:
            page.wait_for_function(
                "document.getElementById('statusText').textContent === 'Live Synced' && "
                "Number(document.getElementById('metricFrames').textContent.replace(/,/g,''))>20 && "
                "document.getElementById('metricClockSub').textContent.includes('estimated')",
                timeout=15000,
            )
        for n in range(4):
            rows = snapshots(f"stream{n}")
            assert all(r["status"] == "Live Synced" and r["hint"] == "Receiving scheduled audio" for r in rows)
            pages[0].wait_for_timeout(400)
        pages[0].locator("#nudgeMinusBtn").tap()
        pages[1].locator("[data-mode-ms='180']").tap()
        for n in range(4):
            rows = snapshots(f"tune{n}")
            assert rows[0]["lip"] == "-50 ms" and rows[1]["buffer"] == "180 ms"
            assert all(r["status"] == "Live Synced" for r in rows)
            pages[0].wait_for_timeout(400)
        # The host finishes its finite synthetic stream but keeps its socket open.
        # Wait for the actual watchdog to distinguish silence from live PCM.
        for page in pages:
            page.wait_for_function(
                "document.getElementById('heroHint').textContent === 'Host reachable · waiting for audio'",
                timeout=30000,
            )
        rows = snapshots("idle")
        assert all(r["status"] == "Connecting" and "waiting for audio" in r["hint"] for r in rows)
        assert not errors, errors
        report["browser_errors"] = errors
        report["verified"] = True
        browser.close()
finally:
    host.terminate()
    try:
        host.wait(2)
    except subprocess.TimeoutExpired:
        host.kill()
        host.wait()
(out.parent / "capture-verification.json").write_text(json.dumps(report, indent=2) + "\n")
print(json.dumps(report, indent=2))
