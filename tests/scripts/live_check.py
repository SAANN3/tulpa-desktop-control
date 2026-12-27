#!/usr/bin/env python3
"""Drive the Desktop Host against the TulpaFixture window and record what happened."""
import json
import os
from pathlib import Path
import time

from live_common import call, clients, norm, read_log


def main():
    if not os.environ.get("FIXTURE_LOG"):
        raise SystemExit("Set FIXTURE_LOG to the log of the running TulpaFixture")
    log = Path(os.environ["FIXTURE_LOG"])
    matches = [item["address"] for item in clients() if item.get("title") == "TulpaFixture"]
    if len(matches) != 1 or not log.is_file():
        raise SystemExit("Expected one TulpaFixture window and an existing fixture log")
    return check(log)


def check(log):
    report = {}
    windows = call("windows")
    report["windows_ok"] = windows.get("ok")
    listed = windows.get("result", {}).get("windows", [])
    fixture = next((item for item in listed if item.get("title") == "TulpaFixture"), None)
    report["fixture"] = fixture
    if not fixture:
        print(json.dumps(report, ensure_ascii=False, indent=2))
        return 1
    address = fixture["address"]
    inspected = call("inspect", {"window": address, "depth": 6})
    names = [node.get("name") for node in inspected.get("result", {}).get("nodes", [])]
    report["inspect_names"] = names
    field = next((node["ref"] for node in inspected.get("result", {}).get("nodes", []) if node.get("name") == "message"), None)
    submit = next((node["ref"] for node in inspected.get("result", {}).get("nodes", []) if node.get("name") == "Submit"), None)
    report["set"] = call("keyboard", {"ref": field, "value": "AT-SPI test"}) if field else {"ok": False, "error": "no field"}
    report["submit"] = call("click", {"ref": submit}) if submit else {"ok": False, "error": "no submit"}
    time.sleep(0.4)
    text = read_log(log)
    report["log_has_atspi"] = "SUBMIT AT-SPI test" in text
    shot = call("screenshot", {"window": address})
    report["shot_ok"] = shot.get("ok")
    frame = shot.get("result", {}).get("frame_id")
    width = fixture["width"]
    height = fixture["height"]
    canvas = None
    for line in text.splitlines():
        if line.startswith("CANVAS "):
            canvas = [int(part) for part in line.split()[1:]]
    if frame and canvas and width and height:
        cx = canvas[0] + 300 + 80
        cy = canvas[1] + 160 + 24
        nx, ny = norm(cx, cy, (width, height))
        report["canvas_click"] = call("click", {"frame_id": frame, "x": nx, "y": ny, "button": "left"})
        time.sleep(0.4)
        text = read_log(log)
        report["inventory_opened"] = "OPEN Inventory" in text
    call("focus", {"window": address})
    shot = call("screenshot", {"window": address})
    frame = shot.get("result", {}).get("frame_id") or frame
    if frame:
        call("click", {"frame_id": frame, "x": 400, "y": 20, "button": "left"})
    typed = call("keyboard", {"text": "Check ✓ 123"})
    report["typed"] = typed.get("ok")
    report["typed_error"] = typed.get("error")
    report["chord"] = call("keyboard", {"chord": "ctrl+a"}).get("ok")
    time.sleep(0.3)
    text = read_log(log)
    report["unicode_seen"] = "Check ✓ 123" in text
    other = call("windows", user=1, chat=9)
    report["other_chat_ok"] = other.get("ok") is True
    print(json.dumps({key: value for key, value in report.items() if key != "shot"}, ensure_ascii=False, indent=2))
    return 0 if report.get("log_has_atspi") and report.get("inventory_opened") else 1


if __name__ == "__main__":
    raise SystemExit(main())
