#!/usr/bin/env python3
"""Exercise SDL and a disposable Firefox window on Hyprland."""
import json
import subprocess
import time

from live_common import APPS, call, live_session, query, read_log, terminate


def main():
    report = {}
    with live_session() as session:
        game_bin = session.directory / "game"
        game_log = session.directory / "game.log"
        subprocess.run(["gcc", "-O2", "-o", game_bin, APPS / "game.c", "-lSDL2"], check=True)
        game = session.start([game_bin, game_log], SDL_VIDEODRIVER="wayland")
        game_address = session.window(game, "TulpaGame")
        session.place(game_address, session.primary.box(640, 480))
        report["game_focus"] = call("focus", {"window": game_address}).get("ok")
        # Mapping and moving the SDL window can finish after the focus acknowledgement.
        # Retry observation only, never replay a pointer action.
        deadline = time.monotonic() + 4
        report["startup_errors"] = []
        while time.monotonic() < deadline:
            if "RELATIVE on" in read_log(game_log):
                shot = call("screenshot", {"window": game_address})
                if shot.get("ok"):
                    break
                report["startup_errors"].append(shot.get("error"))
            time.sleep(0.1)
        else:
            raise RuntimeError(f"SDL capture unavailable: {report['startup_errors']}")
        frame = (shot.get("result") or {}).get("frame_id")
        report["game_shot"] = shot.get("ok")
        report["game_rel"] = call("mouse", {"dx": 15, "dy": -6}).get("ok")
        for _ in range(25):
            if "REL 15 -6" in read_log(game_log).splitlines():
                break
            time.sleep(0.02)
        report["relative_seen"] = "REL 15 -6" in read_log(game_log).splitlines()
        report["game_click"] = call("click", {"frame_id": frame, "x": 500, "y": 500, "button": "left"}).get("ok") if frame else False
        active = query("activewindow").get("address")
        report["focused_before_keys"] = active
        if active != game_address:
            report["game_hold"] = False
        else:
            held_once = call("keyboard", {"key": "w", "hold_ms": 400})
            report["game_hold"] = held_once.get("ok")
            report["game_hold_error"] = held_once.get("error")
        time.sleep(0.4)
        text = read_log(game_log)
        report["relative_on"] = "RELATIVE on" in text
        report["click_seen"] = "CLICK " in text
        ups = [int(line.split()[-1]) for line in text.splitlines() if line.startswith("W up ")]
        report["w_ups"] = ups
        report["hold_near_400"] = bool(ups) and 300 <= ups[0] <= 700
        terminate(game)
        profile = session.directory / "firefox"
        profile.mkdir()
        firefox = session.start(["firefox", "--profile", profile, "--no-remote", "--new-instance",
                                 APPS / "page.html"], MOZ_ENABLE_WAYLAND="1")
        page_address = session.window(firefox, "TulpaPage")
        session.place(page_address, (session.secondary or session.primary).box(900, 600))
        report["page_focus"] = call("focus", {"window": page_address}).get("ok")
        inspected = call("inspect", {"window": page_address, "depth": 6})
        report["firefox_tree"] = inspected.get("error") or [node.get("name") for node in inspected.get("result", {}).get("nodes", [])]
        for y in (350, 750):
            shot = call("screenshot", {"window": page_address})
            frame = shot["result"]["frame_id"]
            clicked = call("click", {"frame_id": frame, "x": 500, "y": y, "button": "left"})
            if not clicked["ok"]:
                raise RuntimeError(clicked["error"])
            if y == 350:
                report["typed"] = call("keyboard", {"text": "field 7"}).get("ok")
        time.sleep(0.4)
        report["submitted"] = session.get(page_address)["title"].startswith("sent field 7")
        print(json.dumps(report, ensure_ascii=False, indent=2))
        needed = ("game_focus", "game_shot", "game_rel", "relative_seen", "game_click", "game_hold", "click_seen", "hold_near_400",
                  "page_focus", "typed", "submitted")
        return 0 if all(report.get(key) for key in needed) else 1


if __name__ == "__main__":
    raise SystemExit(main())
