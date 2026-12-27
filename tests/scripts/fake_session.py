#!/usr/bin/env python3
"""Drive `host run --fake` through its socket. It never opens a display or a GPU."""
import json
import os
import socket
import subprocess
import sys
import tempfile
import time


def send(path, body):
    data = (json.dumps(body) + "\n").encode()
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
        sock.settimeout(5)
        sock.connect(path)
        sock.sendall(data)
        chunks = []
        while b"\n" not in b"".join(chunks):
            piece = sock.recv(1 << 20)
            if not piece:
                break
            chunks.append(piece)
    return json.loads(b"".join(chunks).decode())


def check_disconnects(client, field, button):
    # The disconnected clients send a delayed fill, never a click: a completed
    # one proves the host waited for it, and the first real Submit in main()
    # below still fires exactly once.
    for mode in ("close", "half-close", "half-then-close"):
        half_only = mode == "half-close"
        step = {"op": "keyboard", "ref": field, "value": "ok", "pause_ms": 400}
        payload = {"v": 1, "id": mode, "op": "actions", "user_id": 1, "chat_id": 4, "args": {"steps": [step]}}
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
            sock.settimeout(3)
            sock.connect(client)
            sock.sendall((json.dumps(payload) + "\n").encode())
            for attempt in range(25):
                time.sleep(0.005)
                probe = send(client, {"v": 1, "id": f"{mode}-{attempt}", "op": "windows", "user_id": 1, "chat_id": 4, "args": {}})
                if "another desktop command" in probe.get("error", ""):
                    break
            else:
                raise AssertionError("the delayed action did not start")
            if mode != "close":
                sock.shutdown(socket.SHUT_WR)
                time.sleep(0.06)
            if half_only:
                with sock.makefile("rb") as reader:
                    assert json.loads(reader.readline())["result"]["completed"] == 1
        if not half_only:
            time.sleep(0.45)


def main():
    command = [sys.argv[1]] if sys.argv[2:] == ["--standalone"] else [sys.argv[1], "host"]
    runtime = tempfile.mkdtemp(prefix="tulpa-dc-fake-")
    env = os.environ.copy()
    for name in ("DISPLAY", "WAYLAND_DISPLAY", "HYPRLAND_INSTANCE_SIGNATURE", "DBUS_SESSION_BUS_ADDRESS"):
        env.pop(name, None)
    env["XDG_RUNTIME_DIR"] = runtime
    names = subprocess.check_output([*command, "desktops"], env=env, text=True).splitlines()
    assert {"fake", "hyprland"} <= set(names)
    for flags in ([ "--desktop", "fkae"], ["--desktop"], ["--fake", "--desktop", "fake"], ["--fkae"]):
        result = subprocess.run([*command, "run", *flags], env=env, capture_output=True, timeout=3)
        assert result.returncode != 0
        assert not os.listdir(runtime)
    proc = subprocess.Popen([*command, "run", "--fake"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)
    client = os.path.join(runtime, "tulpa-desktop-control", "host.sock")
    try:
        for _ in range(50):
            if os.path.exists(client):
                break
            if proc.poll() is not None:
                raise SystemExit(proc.stderr.read().decode())
            time.sleep(0.05)
        # Access is open as soon as the host listens; no grant step remains.
        listed = send(client, {"v": 1, "id": "w", "op": "windows", "user_id": 1, "chat_id": 4, "args": {}})
        assert listed["ok"] is True
        refused = send(client, {"v": 1, "id": "g", "op": "grant", "user_id": 1, "ttl_seconds": 30})
        assert refused["ok"] is False
        stopped = send(client, {"v": 1, "id": "stop-x", "op": "stop", "user_id": 1, "chat_id": 4, "args": {}})
        assert stopped["ok"] is False
        inspected = send(client, {"v": 1, "id": "i", "op": "inspect", "user_id": 1, "chat_id": 4, "args": {"window": "0xfixture"}})
        names = [node["name"] for node in inspected["result"]["nodes"]]
        assert "current password" not in names
        field = next(node["ref"] for node in inspected["result"]["nodes"] if node["name"] == "code")
        mixed = send(client, {"v": 1, "id": "m", "op": "keyboard", "user_id": 1, "chat_id": 4, "args": {"ref": field, "text": "no"}})
        assert mixed["ok"] is False
        typed = send(client, {"v": 1, "id": "k", "op": "keyboard", "user_id": 1, "chat_id": 4, "args": {"ref": field, "value": "Check ✓ 123"}})
        assert typed["result"]["delivery"] == "confirmed"
        button = next(node["ref"] for node in inspected["result"]["nodes"] if node["name"] == "Submit")
        check_disconnects(client, field, button)
        clicked = send(client, {"v": 1, "id": "s", "op": "click", "user_id": 1, "chat_id": 4, "args": {"ref": button}})
        assert clicked["ok"] is True
        again = send(client, {"v": 1, "id": "s", "op": "click", "user_id": 1, "chat_id": 4, "args": {"ref": button}})
        assert again["ok"] is False
        third = send(client, {"v": 1, "id": "s2", "op": "click", "user_id": 1, "chat_id": 4, "args": {"ref": button}})
        assert third["ok"] is False and "already submitted" in str(third.get("error", ""))
        partial = send(client, {"v": 1, "id": "r2", "op": "screenshot", "user_id": 1, "chat_id": 4, "args": {"y": 300, "height": 40}})
        assert partial["ok"] is False
        mixed_batch = send(client, {"v": 1, "id": "r3", "op": "actions", "user_id": 1, "chat_id": 4, "args": {"steps": [
            {"op": "focus", "window": "0xfixture"},
            {"op": "keyboard", "text": "hey", "ref": "bad"},
        ]}})
        assert mixed_batch["ok"] is False
        empty_click = send(client, {"v": 1, "id": "r3b", "op": "actions", "user_id": 1, "chat_id": 4, "args": {"steps": [
            {"op": "focus", "window": "0xfixture"},
            {"op": "click"},
        ]}})
        assert empty_click["ok"] is False
        observed = send(client, {"v": 1, "id": "r4", "op": "actions", "user_id": 1, "chat_id": 4, "args": {"steps": [
            {"op": "inspect", "window": "0xfixture"},
        ]}})
        assert observed["ok"] is True
        assert observed["result"]["steps"][0]["result"]["nodes"][0]["ref"]
        proc.terminate()
        assert proc.wait(timeout=3) == 0
        assert not os.path.exists(client)
        # A managed session must stop when its owner stops pulsing.
        proc = subprocess.Popen([*command, "managed", "--fake"], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        assert proc.stdout.readline() == b"READY\n"
        proc.stdin.write(b"\x01")
        proc.stdin.close()
        assert proc.wait(timeout=3) == 0
        assert not os.path.exists(client)
        print("fake-session ok")
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=2)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=2)
        subprocess.run(["rm", "-rf", runtime], check=False)


if __name__ == "__main__":
    main()