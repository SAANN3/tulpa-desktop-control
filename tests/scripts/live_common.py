"""Hyprland fixture lifecycle. Importing this module never connects to a session."""
from contextlib import ExitStack, contextmanager
from dataclasses import dataclass
from itertools import count
import json
import os
from pathlib import Path
import re
import socket
import subprocess
from tempfile import TemporaryDirectory
import time

ROOT = Path(__file__).resolve().parents[2]
APPS = ROOT / "tests/apps"
BINARY = ROOT / "target/debug/tulpa-desktop-control"


@dataclass(frozen=True)
class Output:
    name: str
    workspace: int
    x: int
    y: int
    width: int
    height: int

    @classmethod
    def from_monitor(cls, item):
        width, height = item["width"], item["height"]
        if item.get("transform", 0) % 2:
            width, height = height, width
        scale = item.get("scale", 1)
        if scale <= 0:
            raise ValueError("invalid output scale")
        left, top, right, bottom = item.get("reserved", [0] * 4)
        width = int(width / scale) - left - right
        height = int(height / scale) - top - bottom
        if min(width, height) <= 0:
            raise ValueError("output has no usable area")
        return cls(item["name"], item["activeWorkspace"]["id"], item["x"] + left,
                   item["y"] + top, width, height)

    def box(self, width, height, *, far=False):
        width, height = min(width, self.width), min(height, self.height)
        dx, dy = self.width - width, self.height - height
        return (self.x + (dx if far else dx // 4), self.y + (dy if far else dy // 4), width, height)


def layout(monitors):
    active = [m for m in monitors if not m.get("disabled") and m.get("mirrorOf") in (None, "", "none")]
    if not active:
        raise RuntimeError("no active Hyprland output")
    if any((m.get("specialWorkspace") or {}).get("id") for m in active):
        raise RuntimeError("close special workspaces before running live checks")
    # Restore the originally focused output last, even if an earlier switch fails.
    return [Output.from_monitor(m) for m in sorted(active, key=lambda m: not m.get("focused"))]


def norm(px, py, size):
    return (
        max(0, min(1000, round(px * 1000 / max(size[0] - 1, 1)))),
        max(0, min(1000, round(py * 1000 / max(size[1] - 1, 1)))),
    )


def query(command):
    return json.loads(subprocess.check_output(["hyprctl", "-j", command], timeout=4))


def clients():
    return query("clients")


def ipc(text):
    path = Path(os.environ["XDG_RUNTIME_DIR"]) / "hypr" / os.environ["HYPRLAND_INSTANCE_SIGNATURE"] / ".socket.sock"
    with socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(3)
        sock.connect(str(path))
        sock.sendall(text.encode())
        sock.shutdown(socket.SHUT_WR)
        with sock.makefile("rb") as stream:
            return stream.read().decode()


def show_workspace(name, workspace):
    ipc(f'eval hl.get_monitor({json.dumps(name, ensure_ascii=False)}):set_workspace({int(workspace)})')
    current = {item["name"]: item["activeWorkspace"]["id"] for item in query("monitors")}
    if current.get(name) != workspace:
        raise RuntimeError(f"{name} did not switch to workspace {workspace}")


@contextmanager
def workspaces():
    outputs = layout(query("monitors"))
    windows = clients()
    if any(item.get("pinned") for item in windows):
        raise RuntimeError("unpin windows before running live checks")
    used = {m.workspace for m in outputs}
    used.update(item["id"] for item in query("workspaces"))
    used.update(item["workspace"]["id"] for item in windows)
    free = (number for number in count(1) if number not in used)
    targets = {m.name: next(free) for m in outputs}
    with ExitStack() as restore:
        # A switch may succeed before the verification query fails.
        for m in outputs:
            restore.callback(show_workspace, m.name, m.workspace)
        for m in reversed(outputs):
            show_workspace(m.name, targets[m.name])
        if any(w["workspace"]["id"] in targets.values() for w in clients()):
            raise RuntimeError("a test workspace is occupied")
        yield outputs, targets


def send(path, body, timeout=25):
    with socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(timeout)
        sock.connect(str(path))
        sock.sendall((json.dumps(body) + "\n").encode())
        with sock.makefile("rb") as stream:
            return json.loads(stream.readline())


def host_socket():
    return Path(os.environ["XDG_RUNTIME_DIR"]) / "tulpa-desktop-control/host.sock"


def call(op, args=None, user=1, chat=4, timeout=25):
    body = {"v": 1, "id": f"{op}-{time.time_ns()}", "op": op, "user_id": user, "chat_id": chat, "args": args or {}}
    return send(host_socket(), body, timeout)


def terminate(proc):
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=2)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=2)


def read_log(path):
    return path.read_text(encoding="utf-8") if path.exists() else ""


class Session:
    def __init__(self, stack, directory, outputs, targets):
        self.stack = stack
        self.directory = directory
        self.primary = outputs[0]
        self.secondary = outputs[1] if len(outputs) > 1 else None
        self.targets = targets
        self.owned = {}

    def start(self, command, **env):
        proc = subprocess.Popen(command, env={**os.environ, "XDG_SESSION_TYPE": "wayland", **env},
                                stdout=subprocess.DEVNULL)
        self.stack.callback(terminate, proc)
        return proc

    def window(self, proc, title):
        for _ in range(100):
            if proc.poll() is not None:
                raise RuntimeError(f"{title} exited before opening")
            for item in clients():
                if item.get("pid") != proc.pid or item["workspace"]["id"] not in self.targets.values():
                    continue
                actual = item.get("title", "")
                if actual == title or (title == "TulpaPage" and actual.startswith("TulpaPage — ")):
                    address = item["address"]
                    if not re.fullmatch("0x[0-9a-fA-F]+", address):
                        raise RuntimeError("invalid fixture address")
                    self.owned[address] = proc
                    return address
            time.sleep(0.1)
        raise RuntimeError(f"{title} did not open on a test workspace")

    def get(self, address):
        proc = self.owned[address]
        for item in clients():
            if (item["address"] == address and item["pid"] == proc.pid and proc.poll() is None
                    and item["workspace"]["id"] in self.targets.values()):
                return item
        raise RuntimeError("fixture window disappeared or left the test workspaces")

    def place(self, address, box=None):
        current = self.get(address)
        if box:
            x, y, w, h = box
            output = next(m for m in (self.primary, self.secondary) if m and
                          m.x <= x + w // 2 < m.x + m.width and m.y <= y + h // 2 < m.y + m.height)
            target = self.targets[output.name]
            if current["workspace"]["id"] != target:
                ipc(f'dispatch hl.dsp.window.move({{ workspace = "{target}", window = "address:{address}", silent = true }})')
                current = self.get(address)
        # Some Hyprland builds toggle even with an explicit set/unset action.
        if current["floating"] != bool(box):
            action = "set" if box else "unset"
            ipc(f'dispatch hl.dsp.window.float({{ action = "{action}", window = "address:{address}" }})')
        if box:
            # Resize before moving so the compositor uses the final dimensions.
            ipc(f'dispatch hl.dsp.window.resize({{ x = {w}, y = {h}, window = "address:{address}" }})')
            ipc(f'dispatch hl.dsp.window.move({{ x = {x}, y = {y}, window = "address:{address}" }})')
        return self.get(address)


@contextmanager
def live_session():
    for key in ("XDG_RUNTIME_DIR", "HYPRLAND_INSTANCE_SIGNATURE", "WAYLAND_DISPLAY"):
        if not os.environ.get(key):
            raise RuntimeError(f"run inside Hyprland with {key} set")
    if host_socket().exists():
        raise RuntimeError("desktop host socket already exists, refusing to use it")
    if not BINARY.is_file():
        raise RuntimeError("build the debug host with cargo build --locked first")
    with TemporaryDirectory(prefix="live-", dir=BINARY.parent) as tmp, workspaces() as (outputs, targets), ExitStack() as stack:
        session = Session(stack, Path(tmp), outputs, targets)
        host = session.start([BINARY, "host", "run"])
        for _ in range(80):
            if host.poll() is not None:
                raise RuntimeError("test host exited during startup")
            if host_socket().exists():
                yield session
                return
            time.sleep(0.05)
        raise RuntimeError("host socket did not appear")
