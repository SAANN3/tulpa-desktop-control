#!/usr/bin/env python3
"""Read or act on one window's AT-SPI tree. Prints JSON to stdout. No window text is logged."""
import json
import sys

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi


def init():
    Atspi.init()
    return Atspi.get_desktop(0)


def name_of(node):
    try:
        return node.get_name() or ""
    except Exception:
        return ""


def role_of(node):
    try:
        return node.get_role_name() or ""
    except Exception:
        return ""


def find_frame(title):
    if not title:
        return None
    desktop = init()
    matches = []

    def walk(node, depth):
        if node is None or depth < 0:
            return
        if role_of(node) in ("frame", "window", "dialog"):
            if name_of(node) == title:
                matches.append(node)
            return
        for index in range(node.get_child_count()):
            walk(node.get_child_at_index(index), depth - 1)

    for index in range(desktop.get_child_count()):
        walk(desktop.get_child_at_index(index), 8)
    if len(matches) > 1:
        raise ValueError("several accessible windows have this title")
    return matches[0] if matches else None


def identity(root, path, node):
    # Labels can be empty, repeated or contain the host protocol's delimiter.
    return json.dumps([root.get_process_id(), name_of(root), path, role_of(node), name_of(node)])


def resolve(root, token):
    path = json.loads(token)[2]
    node = root
    for index in path:
        if index < 0 or index >= node.get_child_count():
            return None
        node = node.get_child_at_index(index)
        if node is None:
            return None
    return node if identity(root, path, node) == token else None


def describe(root, depth_limit):
    nodes = []
    truncated = False

    def walk(node, depth, path):
        nonlocal truncated
        if node is None:
            return
        if len(nodes) >= 80:
            truncated = True
            return
        actions = []
        editable = False
        try:
            action = node.get_action_iface()
            if action is not None:
                for index in range(action.get_n_actions()):
                    actions.append(action.get_action_name(index) or "")
        except Exception:
            pass
        try:
            editable = node.get_editable_text_iface() is not None
        except Exception:
            pass
        rect = None
        try:
            component = node.get_component_iface()
            if component is not None:
                extents = component.get_extents(Atspi.CoordType.WINDOW)
                rect = [extents.x, extents.y, extents.width, extents.height]
        except Exception:
            pass
        label = name_of(node)
        role = role_of(node)
        secret = role.lower() in ("password", "password text")
        if not secret and (label or actions or editable):
            nodes.append({"id": identity(root, path, node), "role": role, "name": label, "actions": actions, "editable": editable, "rect": rect})
        if depth <= 0:
            truncated = True
            return
        try:
            count = node.get_child_count()
        except Exception:
            return
        for index in range(count):
            walk(node.get_child_at_index(index), depth - 1, path + [index])

    walk(root, depth_limit, [])
    return {"nodes": nodes, "truncated": truncated}


def focused_widget(root):
    """Return focus metadata without disclosing password names or field values."""
    found = []

    def walk(node):
        if node is None or found:
            return
        role = role_of(node).lower()
        if role in ("password", "password text"):
            return
        try:
            states = node.get_state_set()
            focused = states is not None and states.contains(Atspi.StateType.FOCUSED) is True
        except Exception:
            focused = False
        if focused:
            found.append({"name": name_of(node), "role": role})
            return
        try:
            count = node.get_child_count()
        except Exception:
            return
        for index in range(count):
            walk(node.get_child_at_index(index))

    walk(root)
    return found[0] if found else {"name": "", "role": ""}


def main():
    if len(sys.argv) < 3:
        print(json.dumps({"error": "usage: atspi_tree.py dump|set|press TITLE ..."}))
        return 2
    command, title = sys.argv[1], sys.argv[2]
    frame = find_frame(title)
    if frame is None:
        print(json.dumps({"error": f"AT-SPI has no window titled {title}"}))
        return 1
    if command == "dump":
        depth = int(sys.argv[3]) if len(sys.argv) > 3 else 4
        print(json.dumps(describe(frame, depth)))
        return 0
    if command == "focused":
        print(json.dumps({"ok": True, **focused_widget(frame)}))
        return 0
    if len(sys.argv) < 4:
        print(json.dumps({"error": "missing element identity"}))
        return 2
    node = resolve(frame, sys.argv[3])
    if node is None:
        print(json.dumps({"error": "element changed; inspect the window again"}))
        return 1
    if command == "set":
        raw = sys.argv[4] if len(sys.argv) > 4 else ""
        # The host passes "-" and writes the value to stdin, so it is not in the process arguments.
        text = sys.stdin.read() if raw == "-" else raw
        editable = node.get_editable_text_iface()
        if editable is None:
            print(json.dumps({"error": "that element is not editable"}))
            return 1
        if not editable.set_text_contents(text):
            print(json.dumps({"error": "AT-SPI refused the text"}))
            return 1
        print(json.dumps({"ok": True}))
        return 0
    if command == "press":
        action = node.get_action_iface()
        if action is None or action.get_n_actions() < 1:
            print(json.dumps({"error": "that element has no action"}))
            return 1
        want = sys.argv[4] if len(sys.argv) > 4 else ""
        names = [action.get_action_name(i) for i in range(action.get_n_actions())]
        if want == "press" and "press" not in names:
            want = "click"
        if want not in names:
            print(json.dumps({"error": "the requested action is unavailable"}))
            return 1
        index = names.index(want)
        if not action.do_action(index):
            print(json.dumps({"error": "AT-SPI refused the action"}))
            return 1
        print(json.dumps({"ok": True}))
        return 0
    print(json.dumps({"error": "unknown command"}))
    return 2


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Exception as error:
        print(json.dumps({"error": f"AT-SPI: {error}"}))
        sys.exit(1)
