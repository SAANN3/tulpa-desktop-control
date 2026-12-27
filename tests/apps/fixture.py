#!/usr/bin/env python3
"""GTK 4 window. The field and Submit are accessible. The canvas buttons exist only as pixels."""
import os
import sys

import gi

gi.require_version("Gtk", "4.0")
from gi.repository import GLib, Gtk

LOG = sys.argv[1] if len(sys.argv) > 1 else os.environ.get("FIXTURE_LOG")
CODE = os.environ.get("FIXTURE_CODE", "K7QM")


def log(line):
    if not LOG:
        print(line, flush=True)
        return
    with open(LOG, "a", encoding="utf-8") as handle:
        handle.write(line + "\n")
        handle.flush()


class App(Gtk.Application):
    def do_activate(self):
        window = Gtk.ApplicationWindow(application=self, title=os.environ.get("FIXTURE_TITLE", "TulpaFixture"))
        window.set_default_size(800, 600)
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        self.entry = Gtk.Entry()
        self.entry.set_placeholder_text("message")
        self.entry.update_property([Gtk.AccessibleProperty.LABEL], ["message"])
        self.entry.connect("changed", lambda entry: log("TEXT " + entry.get_text()))
        button = Gtk.Button(label="Submit")
        button.connect("clicked", self.submit)
        self.status = Gtk.Label(label="")
        self.canvas = Gtk.DrawingArea()
        self.canvas.set_content_height(420)
        self.canvas.set_draw_func(self.draw)
        click = Gtk.GestureClick()
        click.set_button(0)
        click.connect("pressed", self.pressed)
        self.canvas.add_controller(click)
        scroll = Gtk.EventControllerScroll.new(Gtk.EventControllerScrollFlags.BOTH_AXES)
        scroll.connect("scroll", self.scrolled)
        self.canvas.add_controller(scroll)
        drag = Gtk.GestureDrag()
        drag.connect("drag-update", self.dragged)
        self.canvas.add_controller(drag)
        box.append(self.entry)
        box.append(button)
        box.append(self.status)
        box.append(self.canvas)
        window.set_child(box)
        self.window = window
        window.connect("map", self.mapped)
        window.present()
        log("SHOWN")

    def mapped(self, _window):
        GLib.timeout_add(400, self.log_bounds)
        log("READY")

    def log_bounds(self):
        ok, bounds = self.canvas.compute_bounds(self.window)
        if ok:
            log(f"CANVAS {int(bounds.get_x())} {int(bounds.get_y())} {int(bounds.get_width())} {int(bounds.get_height())}")
        return False

    def submit(self, *_):
        log("SUBMIT " + self.entry.get_text())
        self.status.set_text("code " + CODE)
        log("CODE " + CODE)

    def draw(self, _area, context, _width, _height):
        context.set_source_rgb(0.08, 0.1, 0.16)
        context.paint()
        for x, y, label in ((40, 40, "Start"), (300, 160, "Inventory"), (560, 280, "Resume")):
            context.set_source_rgb(0.15, 0.35, 0.7)
            context.rectangle(x, y, 160, 48)
            context.fill()
            context.set_source_rgb(1, 1, 1)
            context.move_to(x + 16, y + 30)
            context.show_text(label)

    def pressed(self, gesture, n, x, y):
        log(f"PRESS {int(x)} {int(y)} {gesture.get_current_button()} {n}")
        for left, top, label in ((40, 40, "Start"), (300, 160, "Inventory"), (560, 280, "Resume")):
            if left <= x <= left + 160 and top <= y <= top + 48:
                self.status.set_text("opened " + label)
                log("OPEN " + label)

    def scrolled(self, _controller, dx, dy):
        log(f"SCROLL {dx} {dy}")
        return True

    def dragged(self, _gesture, x, y):
        log(f"DRAG {int(x)} {int(y)}")


if __name__ == "__main__":
    if LOG:
        open(LOG, "w").close()
    title = os.environ.get("FIXTURE_TITLE", "TulpaFixture")
    app = App(application_id="local.tulpa." + "".join(ch.lower() for ch in title if ch.isalnum()))
    app.run()
