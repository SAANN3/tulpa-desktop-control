#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
case "${1:-}" in
    native)
        cargo build --release --locked --bin tulpa-desktop-control
        for helper in window pointer keys; do
            [[ -x crates/host/helpers/$helper ]] || { echo "Missing $helper helper. Check the build warnings." >&2; exit 1; }
        done
        grim -h 2>&1 | grep -q ' -T ' || { echo "Install grim with window capture (-T)." >&2; exit 1; }
        command -v wtype >/dev/null
        python3 -c 'import gi; gi.require_version("Atspi", "2.0"); from gi.repository import Atspi'
        ;;
    docker)
        docker/desktop build
        docker/activation install
        ;;
    remove-docker)
        exec docker/activation remove
        ;;
    *) echo "Usage: ./install.sh native | docker | remove-docker" >&2; exit 2 ;;
esac
python3 -B package.py
