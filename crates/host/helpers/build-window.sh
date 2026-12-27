#!/bin/sh
set -eu
out=$1
protocols=$(pkg-config --variable=pkgdatadir wayland-protocols)
generate() {
    wayland-scanner client-header "$1" "$out/$2.h"
    wayland-scanner private-code "$1" "$out/$2.c"
}
generate "$protocols/staging/ext-foreign-toplevel-list/ext-foreign-toplevel-list-v1.xml" foreign
generate hyprland-toplevel-mapping-v1.xml mapping
gcc -O2 -I"$out" window.c "$out/foreign.c" "$out/mapping.c" -lwayland-client -o "$out/window"
