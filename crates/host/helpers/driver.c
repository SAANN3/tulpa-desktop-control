/* One-shot virtual pointer for the compositor that offers zwlr_virtual_pointer_v1.
   Commands: abs X Y EXTENT_W EXTENT_H | rel DX DY | down CODE | up CODE | scroll STEPS | tick */
#include <stdio.h>
#include <unistd.h>
#include <stdlib.h>
#include <string.h>
#include <wayland-client.h>
#include "pointer.h"

static struct zwlr_virtual_pointer_v1 *mouse;

static void global(void *data, struct wl_registry *registry, uint32_t id, const char *interface, uint32_t version) {
    (void)data;
    (void)version;
    if (strcmp(interface, "zwlr_virtual_pointer_manager_v1") == 0) {
        struct zwlr_virtual_pointer_manager_v1 *manager = wl_registry_bind(registry, id, &zwlr_virtual_pointer_manager_v1_interface, 1);
        mouse = zwlr_virtual_pointer_manager_v1_create_virtual_pointer(manager, NULL);
    }
}

static void removed(void *data, struct wl_registry *registry, uint32_t id) {
    (void)data;
    (void)registry;
    (void)id;
}

int main(int argc, char **argv) {
    struct wl_display *display = wl_display_connect(NULL);
    if (!display) {
        fprintf(stderr, "wayland display is not available\n");
        return 1;
    }
    static const struct wl_registry_listener listener = {global, removed};
    wl_registry_add_listener(wl_display_get_registry(display), &listener, NULL);
    wl_display_roundtrip(display);
    if (!mouse) {
        fprintf(stderr, "compositor has no zwlr_virtual_pointer_manager_v1\n");
        return 2;
    }
    uint32_t time = 1;
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "tick") == 0) {
            usleep(16000);
            continue;
        }
        if (strcmp(argv[i], "abs") == 0 && i + 4 < argc) {
            uint32_t x = (uint32_t)atoi(argv[++i]);
            uint32_t y = (uint32_t)atoi(argv[++i]);
            uint32_t w = (uint32_t)atoi(argv[++i]);
            uint32_t h = (uint32_t)atoi(argv[++i]);
            zwlr_virtual_pointer_v1_motion_absolute(mouse, time, x, y, w, h);
        } else if (strcmp(argv[i], "rel") == 0 && i + 2 < argc) {
            wl_fixed_t dx = wl_fixed_from_int(atoi(argv[++i]));
            wl_fixed_t dy = wl_fixed_from_int(atoi(argv[++i]));
            zwlr_virtual_pointer_v1_motion(mouse, time, dx, dy);
        } else if (strcmp(argv[i], "down") == 0 && i + 1 < argc) {
            zwlr_virtual_pointer_v1_button(mouse, time, (uint32_t)atoi(argv[++i]), 1);
        } else if (strcmp(argv[i], "up") == 0 && i + 1 < argc) {
            zwlr_virtual_pointer_v1_button(mouse, time, (uint32_t)atoi(argv[++i]), 0);
        } else if ((strcmp(argv[i], "scroll") == 0 || strcmp(argv[i], "scrollx") == 0) && i + 1 < argc) {
            uint32_t axis = strcmp(argv[i], "scrollx") == 0 ? WL_POINTER_AXIS_HORIZONTAL_SCROLL : WL_POINTER_AXIS_VERTICAL_SCROLL;
            int steps = atoi(argv[++i]);
            /* Each command is a wheel tick. Ending a continuous axis can replay the last delta in GTK. */
            zwlr_virtual_pointer_v1_axis_source(mouse, WL_POINTER_AXIS_SOURCE_WHEEL);
            zwlr_virtual_pointer_v1_axis_discrete(mouse, time, axis, wl_fixed_from_int(steps * 15), steps);
        } else {
            fprintf(stderr, "unknown pointer command\n");
            return 3;
        }
        zwlr_virtual_pointer_v1_frame(mouse);
        if (wl_display_roundtrip(display) < 0) {
            fprintf(stderr, "wayland roundtrip failed\n");
            return 4;
        }
        time += 16;
    }
    return 0;
}
