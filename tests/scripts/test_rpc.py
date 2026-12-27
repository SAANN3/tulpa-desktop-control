"""Probe the built plugin via SDK stdio and a synthetic Unix peer. No desktop or model."""
import base64
import json
import os
from pathlib import Path
import select
import socket
import struct
import subprocess
import sys
import tempfile
import zlib


def synthetic_png():
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))

    header = struct.pack(">IIBBBBB", 2, 2, 8, 2, 0, 0, 0)
    pixels = zlib.compress(b"\x00\xff\x11\x77\xff\x00\x00" * 2)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", pixels) + chunk(b"IEND", b"")


def exercise(proc, listener, runtime):
    def write(**kwargs):
        proc.stdin.write(json.dumps({"jsonrpc": "2.0", **kwargs}) + "\n")
        proc.stdin.flush()

    def read():
        assert select.select([proc.stdout], [], [], 5)[0], "plugin did not respond"
        return json.loads(proc.stdout.readline())

    hello = read()
    assert hello["method"] == "hello"
    write(id=hello["id"], result={"data_dir": runtime})
    write(id=1, method="configure", params={"settings": {"socket": listener.getsockname()}})
    assert read()["result"] is None
    write(id=2, method="tools")
    tools = read()["result"]
    assert len({tool["name"] for tool in tools}) == len(tools) == 9

    write(id=100, method="enable")
    assert read()["result"] is None
    assert not select.select([listener], [], [], 0)[0]

    for index, case in enumerate(("refused", "corrupt", "batch", "single", "feedback"), start=3):
        single = case == "single"
        params = {
            "tool": "computer.screenshot" if single else "computer.actions",
            "ctx": {"chat_id": 4, "user_id": 2 if single else 1},
            "args": {} if single else {"steps": [{"op": "focus", "window": "fixture"}, {"op": "screenshot"}]},
        }
        if case == "feedback":
            params.update(tool="computer.click", args={"x": 400, "y": 900, "screenshot": True})
        write(id=index, method="call_tool", params=params)

        with listener.accept()[0] as peer:
            peer.settimeout(4)
            with peer.makefile("rb") as reader:
                request = json.loads(reader.readline())
            assert request["user_id"] == params["ctx"]["user_id"]
            reply = {"v": 1, "id": request["id"], "ok": case != "refused"}
            if case == "refused":
                reply["error"] = "denied"
            else:
                pixels = b"broken PNG" if case == "corrupt" else synthetic_png()
                encoded = base64.b64encode(pixels).decode()
                frame = {"frame_id": "test", "png_base64": encoded}
                if case == "feedback":
                    assert request["op"] == "click" and request["args"]["screenshot"]
                    frame.update(show_cursor=True, cursor={"x": 400, "y": 900}, last_click={"x": 400, "y": 900})
                reply["result"] = frame if single else {"completed": 2, "delivery": "sent", "frame": frame}
            peer.sendall((json.dumps(reply) + "\n").encode())
        answer = read()
        if case == "refused":
            assert "denied" in answer["error"]["message"]
            continue
        result = answer["result"]
        images = result.pop("attached_images", [])
        if case == "corrupt":
            assert result["image_error"] and result["completed"] == 2 and not images
        else:
            assert len(images) == 1 and base64.b64decode(images[0]).startswith(b"\xff\xd8")
        assert (result if single else result["frame"])["frame_id"] == "test"
        assert not any(key in json.dumps(result) for key in ["png_base64", "attached_images", encoded, *images])

    write(id=101, method="disable")
    assert read()["result"] is None
    write(id=102, method="call_tool", params={"tool": "computer.windows", "ctx": {"chat_id": 4, "user_id": 1}, "args": {}})
    assert "disabled" in read()["error"]["message"]
    assert not select.select([listener], [], [], 0)[0], "external host must remain untouched"


def main():
    with tempfile.TemporaryDirectory() as runtime, socket.socket(socket.AF_UNIX) as listener:
        listener.bind(str(Path(runtime) / "synthetic.sock"))
        listener.listen()
        listener.settimeout(5)
        env = {"PATH": os.environ["PATH"], "XDG_RUNTIME_DIR": runtime, "TMPDIR": runtime, "TOKIO_WORKER_THREADS": "1"}
        with subprocess.Popen([sys.argv[1], "plugin"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              text=True, env=env) as proc:
            try:
                exercise(proc, listener, runtime)
            finally:
                proc.terminate()
        print("plugin-rpc ok")


if __name__ == "__main__":
    main()
