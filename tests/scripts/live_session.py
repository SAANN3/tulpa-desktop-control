#!/usr/bin/env python3
"""Exercise GTK input and occlusion on an isolated set of Hyprland workspaces."""
import json
import time

from live_common import APPS, call, live_session, norm, read_log, terminate


def main():
    report = {}
    with live_session() as session:
        primary, secondary = session.primary, session.secondary
        if primary.width < 504 or primary.height < 544:
            raise RuntimeError("GTK fixture needs at least 504 x 544 logical pixels")
        report["workspaces"] = session.targets
        fixture_log = session.directory / "fixture.log"
        other_log = session.directory / "other.log"
        app = APPS / "fixture.py"
        left = session.start(["python3", app, fixture_log], FIXTURE_TITLE="TulpaFixture", FIXTURE_CODE="ATSPI1")
        fixture = session.window(left, "TulpaFixture")
        right = session.start(["python3", app, other_log], FIXTURE_TITLE="TulpaOther", FIXTURE_CODE="OTHER")
        other = session.window(right, "TulpaOther")
        # On one output the other window stays tiled behind the floating fixture.
        session.place(other, secondary.box(640, 420) if secondary else None)
        session.place(fixture, primary.box(min(780, primary.width - 24), min(520, primary.height - 24)))
        time.sleep(0.4)
        focused = call("focus", {"window": fixture})
        report["focus"] = focused.get("ok")
        inspected = call("inspect", {"window": fixture, "depth": 6})
        nodes = inspected.get("result", {}).get("nodes", [])
        report["names"] = [node.get("name") for node in nodes]
        field = next(node["ref"] for node in nodes if node.get("name") == "message")
        submit = next(node["ref"] for node in nodes if node.get("name") == "Submit")
        report["set"] = call("keyboard", {"ref": field, "value": "AT-SPI test"}).get("result", {}).get("delivery")
        report["submit"] = call("click", {"ref": submit}).get("result", {}).get("delivery")
        time.sleep(0.3)
        text = read_log(fixture_log)
        report["atspi_once"] = text.count("SUBMIT AT-SPI test")
        shot = call("screenshot", {"window": fixture})
        report["shot"] = shot.get("ok")
        frame = (shot.get("result") or {}).get("frame_id")
        canvas = None
        for line in text.splitlines():
            if line.startswith("CANVAS "):
                canvas = [int(part) for part in line.split()[1:]]
        size = session.get(fixture)["size"]
        if not frame or not canvas:
            raise RuntimeError("missing fixture frame or canvas geometry")
        nx, ny = norm(canvas[0] + 380, canvas[1] + 184, size)
        crop = call("screenshot", {"window": fixture, "grid": True, "x": 0, "y": 0, "width": 500, "height": 500})
        assert crop["result"]["grid"] and crop["result"]["frame_id"] != frame
        feedback = call("click", {"frame_id": frame, "x": nx, "y": ny, "screenshot": True})["result"]
        assert feedback["completed"] == 2 and feedback["frame"]["last_click"] == {"x": nx, "y": ny}
        cursor = feedback["frame"]["cursor"]
        assert cursor and abs(cursor["x"] - nx) <= 3 and abs(cursor["y"] - ny) <= 3, cursor
        report["inventory"] = feedback["delivery"] == "sent"
        # A focus warp can leave GTK at the window center when the next
        # absolute pointer request repeats the last coordinates.
        if secondary:
            assert call("focus", {"window": other})["ok"]
            assert call("focus", {"window": fixture})["ok"]
            repeated = call("screenshot", {"window": fixture})["result"]["frame_id"]
            assert call("click", {"frame_id": repeated, "x": nx, "y": ny})["ok"]
        call("focus", {"window": fixture})
        shot = call("screenshot", {"window": fixture})
        frame = (shot.get("result") or {}).get("frame_id")
        ex, ey = norm(220, 36, size)
        report["type_click"] = call("click", {"frame_id": frame, "x": ex, "y": ey, "button": "left"}).get("ok")
        report["unicode"] = call("keyboard", {"text": "Check ✓ 123"}).get("ok")
        report["chord"] = call("keyboard", {"chord": "ctrl+a"}).get("ok")
        report["replace"] = call("keyboard", {"text": "Replacement 456"}).get("ok")
        fresh = call("screenshot", {"window": fixture})
        frame = (fresh.get("result") or {}).get("frame_id") or frame
        size = session.get(fixture)["size"]
        blank_x, blank_y = norm(canvas[0] + 20, canvas[1] + min(360, canvas[3] - 20), size)
        report["right"] = call("click", {"frame_id": frame, "x": blank_x, "y": blank_y, "button": "right"}).get("ok")
        frame = call("screenshot", {"window": fixture})["result"]["frame_id"]
        report["double"] = call("click", {"frame_id": frame, "x": blank_x, "y": blank_y, "button": "double"}).get("ok")
        report["scroll"] = call("mouse", {"scroll_x": 2, "scroll_y": -3}).get("ok")
        report["drag"] = call("mouse", {"button": "left", "dx": 40, "dy": 24}).get("ok")
        frame = call("screenshot", {"window": fixture})["result"]["frame_id"]
        start = len(read_log(fixture_log))
        x, y = norm(canvas[0] + 30, canvas[1] + 50, size)
        tx, ty = norm(canvas[0] + 140, canvas[1] + 90, size)
        sent = call("drag", {"frame_id": frame, "x": x, "y": y, "to_x": tx, "to_y": ty})
        time.sleep(0.2)
        offsets = [line.split()[1:] for line in read_log(fixture_log)[start:].splitlines() if line.startswith("DRAG ")]
        report["frame_drag"] = sent.get("ok") and any(
            abs(int(dx) - 110) <= 3 and abs(int(dy) - 40) <= 3 for dx, dy in offsets)
        frame = call("screenshot", {"window": fixture})["result"]["frame_id"]
        at = session.get(fixture)["at"]
        session.place(fixture, primary.box(*size, far=True))
        time.sleep(0.3)
        report["moved"] = session.get(fixture)["at"] != at
        stale = call("click", {"frame_id": frame, "x": blank_x, "y": blank_y, "button": "left"})
        report["stale"] = stale.get("error")
        again = call("screenshot", {"window": fixture})
        new_frame = (again.get("result") or {}).get("frame_id")
        report["fresh_click"] = call("click", {"frame_id": new_frame, "x": blank_x, "y": blank_y, "button": "left"}).get("ok") if new_frame else False
        # Float the neighbor first so tiling the fixture gives it the whole work area.
        session.place(other, (secondary or primary).box(640, 420))
        session.place(fixture)
        time.sleep(0.3)
        tiled = session.get(fixture)
        cover = session.place(other, (tiled["at"][0] + 8, tiled["at"][1] + 8, 140, 70))
        for name, window in (("tiled", tiled), ("cover", cover)):
            report[name] = {key: window[key] for key in ("at", "size", "floating")}
        time.sleep(0.3)
        call("focus", {"window": fixture})
        covered = call("screenshot", {"window": fixture})
        report["corner_blocked"] = covered.get("error")
        if secondary:
            session.place(other, secondary.box(640, 420))
        else:
            report["cross_monitor"] = "skipped: one output"
            terminate(right)
        time.sleep(0.3)
        call("focus", {"window": fixture})
        again = call("screenshot", {"window": fixture})
        report["uncovered_again"] = again.get("ok")
        report["uncovered_error"] = again.get("error")
        other_text = read_log(other_log)
        report["other_quiet"] = "PRESS" not in other_text and "TEXT" not in other_text and "SUBMIT" not in other_text
        fixture_text = read_log(fixture_log)
        report["unicode_seen"] = "Check ✓ 123" in fixture_text
        report["replaced"] = "Replacement 456" in fixture_text
        report["inventory_hit"] = fixture_text.count("OPEN Inventory") == (2 if secondary else 1)
        report["right_seen"] = any(line.startswith("PRESS ") and line.endswith(" 3 1")
                                   for line in fixture_text.splitlines())
        report["other_chat"] = call("windows", user=1, chat=9).get("ok") is True
        report["stale_rejected"] = "window moved" in str(report["stale"])
        report["cover_rejected"] = "another window covers" in str(report["corner_blocked"])
        if secondary:
            report["cross_monitor"] = session.get(other)["workspace"]["id"] == session.targets[secondary.name]
        print(json.dumps(report, ensure_ascii=False, indent=2))
        needed = ("inventory_hit", "unicode_seen", "replaced", "other_quiet",
                  "moved", "stale_rejected", "fresh_click", "cover_rejected", "uncovered_again",
                  "scroll", "drag", "frame_drag", "right_seen", "other_chat")
        if secondary:
            needed += ("cross_monitor",)
        return 0 if report.get("atspi_once") == 1 and all(report.get(key) for key in needed) else 1


if __name__ == "__main__":
    raise SystemExit(main())
