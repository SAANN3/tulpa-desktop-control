"""Offline Hyprland layout and cleanup checks. Never opens a real workspace."""
from contextlib import ExitStack
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import Mock, call, patch

import live_common as live


def monitor(name, workspace, **values):
    return {"name": name, "activeWorkspace": {"id": workspace},
            "x": 0, "y": 0, "width": 1366, "height": 768, **values}


class LayoutTests(unittest.TestCase):
    def test_one_output_and_ignored_mirrors(self):
        outputs = live.layout([monitor("panel", 34), monitor("copy", 34, mirrorOf="panel"),
                               monitor("off", 2, disabled=True)])
        session = live.Session(None, None, outputs, {})
        self.assertIsNone(session.secondary)
        self.assertEqual(session.primary.box(1600, 900), (0, 0, 1366, 768))
        self.assertNotEqual(session.primary.box(780, 520), session.primary.box(780, 520, far=True))

    def test_rotated_scaled_negative_origin_and_reserved_edges(self):
        first, second = live.layout([
            monitor("side", 4, x=-900, y=-1400, width=2160, height=1350,
                    scale=1.5, transform=3, reserved=[10, 30, 20, 40]),
            monitor("main", 58, focused=True),
        ])
        self.assertEqual(first.name, "main")
        self.assertEqual(second.box(1000, 2000), (-890, -1370, 870, 1370))
        self.assertEqual(second.box(640, 420, far=True), (-660, -420, 640, 420))

    def test_unsafe_layouts_are_rejected(self):
        for outputs in ([], [monitor("special", 1, specialWorkspace={"id": -4})],
                        [monitor("bad", 1, scale=0)]):
            with self.assertRaises((ValueError, RuntimeError)):
                live.layout(outputs)

    def test_fixture_identity_is_checked_again_before_moving(self):
        session = live.Session(None, None, live.layout([monitor("panel", 1)]), {"panel": 5})
        proc = Mock(pid=81)
        proc.poll.return_value = None
        own = dict(address="0xaa", title="TulpaFixture", pid=81, workspace={"id": 5})
        foreign = dict(own, pid=92, address="0xbb")
        with patch.object(live, "clients", return_value=[foreign, own]), patch.object(live, "ipc") as ipc:
            address = session.window(proc, "TulpaFixture")
            self.assertEqual(address, "0xaa")
            own["pid"] = 92
            with self.assertRaises(RuntimeError):
                session.place(address, (0, 0, 800, 600))
            ipc.assert_not_called()


class CleanupTests(unittest.TestCase):
    def setUp(self):
        self.data = {"monitors": [monitor("main", 1, focused=True), monitor("side", 3)],
                     "workspaces": [{"id": 2}], "clients": [{"workspace": {"id": 4}}]}
        self.enterContext(patch.object(live, "query", side_effect=self.data.__getitem__))
        self.switch = self.enterContext(patch.object(live, "show_workspace"))

    def test_existing_workspaces_are_reserved_and_restored(self):
        with self.assertRaises(KeyboardInterrupt):
            with live.workspaces() as (_, targets):
                self.assertEqual(targets, {"main": 5, "side": 6})
                raise KeyboardInterrupt
        self.assertEqual(self.switch.call_args_list[-2:], [call("side", 3), call("main", 1)])

    def test_partial_setup_failure_and_failed_restore_still_restore_primary(self):
        self.switch.side_effect = [None, RuntimeError("switch"), RuntimeError("restore"), None]
        with self.assertRaisesRegex(RuntimeError, "restore"):
            with live.workspaces():
                self.fail("unexpected setup success")
        self.assertEqual(self.switch.call_args_list, [
            call("side", 6), call("main", 5), call("side", 3), call("main", 1)])

    def test_host_startup_failure_cleans_up_directory_and_workspaces(self):
        with TemporaryDirectory() as tmp:
            binary = Path(tmp) / "host"
            binary.touch()
            env = dict(XDG_RUNTIME_DIR=tmp, WAYLAND_DISPLAY="test", HYPRLAND_INSTANCE_SIGNATURE="test")
            with patch.dict(live.os.environ, env), patch.object(live, "BINARY", binary), \
                    patch.object(live.subprocess, "Popen", side_effect=OSError("host")):
                with self.assertRaisesRegex(OSError, "host"):
                    with live.live_session():
                        self.fail("unexpected host startup")
            self.assertEqual(list(Path(tmp).iterdir()), [binary])
        self.assertEqual(self.switch.call_args_list[-2:], [call("side", 3), call("main", 1)])

    def test_child_process_is_reaped_on_failure(self):
        with patch.object(live.subprocess, "Popen") as start:
            proc = start.return_value
            proc.poll.return_value = None
            proc.wait.side_effect = [live.subprocess.TimeoutExpired("test", 2), 0]
            with self.assertRaises(RuntimeError), ExitStack() as stack:
                session = live.Session(stack, None, live.layout(self.data["monitors"]), {})
                session.start(["fixture"])
                raise RuntimeError("test failed")
            proc.terminate.assert_called_once()
            proc.kill.assert_called_once()
            self.assertEqual(proc.wait.call_count, 2)


if __name__ == "__main__":
    unittest.main()
