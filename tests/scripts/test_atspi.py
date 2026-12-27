"""Exercise the accessibility helper without loading GI or opening a desktop connection."""
import io
import json
import runpy
import sys
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest.mock import Mock, patch

with patch.dict(sys.modules, {"gi": Mock(), "gi.repository": Mock()}):
    helper = runpy.run_path(str(Path(__file__).resolve().parents[2] / "crates" / "host" / "helpers" / "atspi_tree.py"))


def node(name, role, *children):
    item = Mock()
    item.get_name.return_value = name
    item.get_role_name.return_value = role
    item.get_process_id.return_value = 10
    item.get_child_count.return_value = len(children)
    item.get_child_at_index.side_effect = children.__getitem__
    item.get_action_iface.return_value = None
    item.get_editable_text_iface.return_value = None
    item.get_component_iface.return_value = None
    return item


class AccessibilityTests(unittest.TestCase):
    def setUp(self):
        self.first = node("Name", "entry")
        self.second = node("Name", "entry")
        self.frame = node("Inventory", "frame", self.first, self.second)
        self.token = helper["describe"](self.frame, 3)["nodes"][2]["id"]

    def test_equal_names_use_distinct_paths(self):
        self.assertIs(helper["resolve"](self.frame, self.token), self.second)
        self.second.get_name.return_value = "Different field"
        self.assertIsNone(helper["resolve"](self.frame, self.token))

    def test_replaced_process_is_rejected(self):
        self.frame.get_process_id.return_value = 11
        self.assertIsNone(helper["resolve"](self.frame, self.token))

    def test_ambiguous_or_partial_titles_are_rejected(self):
        desktop = node("", "desktop", self.frame, node("Inventory", "frame"))
        find = helper["find_frame"]
        with patch.dict(find.__globals__, init=lambda: desktop):
            self.assertIsNone(find("Invent"))
            with self.assertRaises(ValueError):
                find("Inventory")

    def invoke(self, op, value):
        main = helper["main"]
        output = io.StringIO()
        with patch.dict(main.__globals__, find_frame=lambda _: self.frame), redirect_stdout(output):
            with patch.object(sys, "argv", ["helper", op, "Inventory", self.token, value]):
                main()
        return json.loads(output.getvalue())

    def test_refused_text_is_not_confirmed(self):
        editable = Mock()
        editable.set_text_contents.return_value = False
        self.second.get_editable_text_iface.return_value = editable
        self.assertIn("error", self.invoke("set", "Check ✓ 123"))
        editable.set_text_contents.assert_called_once_with("Check ✓ 123")

    def test_focused_control_is_named_and_a_password_is_skipped(self):
        states = Mock()
        states.contains.return_value = True
        secret = node("current password", "password")
        secret.get_state_set.return_value = states
        self.second.get_state_set.return_value = states
        self.second.get_name.return_value = "code"
        frame = node("Inventory", "frame", secret, self.second)
        self.assertEqual(helper["focused_widget"](frame), {"name": "code", "role": "entry"})

    def test_focused_reply_preserves_a_button_even_without_a_name(self):
        self.first.get_role_name.return_value = "push button"
        self.first.get_name.return_value = ""
        self.first.get_state_set.return_value.contains.return_value = True
        self.assertEqual(self.invoke("focused", ""), {"ok": True, "role": "push button", "name": ""})

    def test_password_fields_are_omitted(self):
        secret = node("current password", "password")
        frame = node("Inventory", "frame", self.first, secret)
        names = [item["name"] for item in helper["describe"](frame, 3)["nodes"]]
        self.assertNotIn("current password", names)

    def test_missing_action_never_runs_the_first_action(self):
        action = Mock()
        action.get_n_actions.return_value = 1
        action.get_action_name.return_value = "delete"
        self.second.get_action_iface.return_value = action
        self.assertIn("error", self.invoke("press", "press"))
        action.do_action.assert_not_called()
        action.get_action_name.return_value = "click"
        self.assertEqual(self.invoke("press", "press"), {"ok": True})
        action.do_action.assert_called_once_with(0)


if __name__ == "__main__":
    unittest.main()
