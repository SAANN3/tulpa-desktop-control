/* Translate the exact Hyprland address to grim's foreign-toplevel identifier.
 * A title may belong to multiple windows or change between observations. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <wayland-client.h>
#include "foreign.h"
#include "mapping.h"

/* The protocol also supports wlr handles, which we never bind or request. */
const struct wl_interface zwlr_foreign_toplevel_handle_v1_interface = {0};

struct window {
    struct window *next;
    char *id;
    uint64_t address;
    int closed;
};
static struct window *windows;
static struct hyprland_toplevel_mapping_manager_v1 *mapper;

static void address(void *data, struct hyprland_toplevel_window_mapping_handle_v1 *h, uint32_t hi, uint32_t lo) {
    ((struct window *)data)->address = ((uint64_t)hi << 32) | lo;
}
static void failed(void *data, struct hyprland_toplevel_window_mapping_handle_v1 *h) {
    ((struct window *)data)->closed = 1;
}
static const struct hyprland_toplevel_window_mapping_handle_v1_listener mapping = {address, failed};

static void closed(void *data, struct ext_foreign_toplevel_handle_v1 *h) {
    ((struct window *)data)->closed = 1;
}
static void done(void *data, struct ext_foreign_toplevel_handle_v1 *h) {}
static void ignore(void *data, struct ext_foreign_toplevel_handle_v1 *h, const char *s) {}
static void identifier(void *data, struct ext_foreign_toplevel_handle_v1 *h, const char *s) {
    ((struct window *)data)->id = strdup(s);
}
static const struct ext_foreign_toplevel_handle_v1_listener handle = {
    .closed = closed, .done = done, .title = ignore, .app_id = ignore, .identifier = identifier
};
static void toplevel(void *data, struct ext_foreign_toplevel_list_v1 *list, struct ext_foreign_toplevel_handle_v1 *h) {
    struct window *w = calloc(1, sizeof(*w));
    if (!w || !mapper) exit(1);
    w->next = windows;
    windows = w;
    ext_foreign_toplevel_handle_v1_add_listener(h, &handle, w);
    struct hyprland_toplevel_window_mapping_handle_v1 *m =
        hyprland_toplevel_mapping_manager_v1_get_window_for_toplevel(mapper, h);
    hyprland_toplevel_window_mapping_handle_v1_add_listener(m, &mapping, w);
}
static void finished(void *data, struct ext_foreign_toplevel_list_v1 *list) {}
static const struct ext_foreign_toplevel_list_v1_listener entries = {toplevel, finished};
static void bind_global(void *data, struct wl_registry *r, uint32_t name, const char *iface, uint32_t v) {
    if (!strcmp(iface, hyprland_toplevel_mapping_manager_v1_interface.name))
        mapper = wl_registry_bind(r, name, &hyprland_toplevel_mapping_manager_v1_interface, 1);
    if (!strcmp(iface, ext_foreign_toplevel_list_v1_interface.name)) {
        struct ext_foreign_toplevel_list_v1 *list = wl_registry_bind(r, name, &ext_foreign_toplevel_list_v1_interface, 1);
        ext_foreign_toplevel_list_v1_add_listener(list, &entries, NULL);
    }
}
static void removed(void *data, struct wl_registry *r, uint32_t name) {}
static const struct wl_registry_listener registry = {bind_global, removed};

int main(int argc, char **argv) {
    if (argc != 2) return 1;
    char *end;
    uint64_t wanted = strtoull(argv[1], &end, 16);
    if (!wanted || *end) return 1;
    alarm(3);
    struct wl_display *d = wl_display_connect(NULL);
    if (!d) return 1;
    wl_registry_add_listener(wl_display_get_registry(d), &registry, NULL);
    /* Registry, handles, then the compositor replies to the mapping requests. */
    for (int i = 0; i < 3; ++i) if (wl_display_roundtrip(d) < 0) return 1;
    for (struct window *w = windows; w; w = w->next) {
        if (!w->closed && w->id && w->address == wanted) {
            puts(w->id);
            return 0;
        }
    }
    return 1;
}
