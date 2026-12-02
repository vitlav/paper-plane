#!/usr/bin/env bash
# Builds the Devel profile with Meson and runs its tests under Xvfb, so that
# the GTK checks neither need nor disturb the desktop session.
#
#   build-aux/test-headless.sh                      # all the Meson tests
#   build-aux/test-headless.sh cargo-test clippy    # only these
#
# BUILD_DIR selects the build directory (default: _build). The script runs
# in the development shell of the flake.
set -euo pipefail

cd "$(dirname "$0")/.."

# The development shell of the flake, even from another Nix shell: one made
# before a change of the dependencies lacks the new ones.
if [ -z "${PAPER_PLANE_TEST_SHELL:-}" ] && command -v nix >/dev/null; then
    PAPER_PLANE_TEST_SHELL=1 exec nix develop --command "$0" "$@"
fi

build=${BUILD_DIR:-_build}

if command -v xvfb-run >/dev/null; then
    xvfb_run=xvfb-run
elif command -v nix >/dev/null; then
    xvfb_run="$(nix build --no-link --print-out-paths nixpkgs#xvfb-run)/bin/xvfb-run"
else
    echo "xvfb-run is needed" >&2
    exit 1
fi

if [ -d "$build" ]; then
    # Meson keeps the pkg-config path of the shell it was set up in, which
    # lacks the libraries added to the flake since.
    meson configure "$build" -Dpkg_config_path="${PKG_CONFIG_PATH:-}"
else
    meson setup "$build" -Dprofile=development
fi
meson compile -C "$build"

# GTK draws nothing on the default 8-bit screen of Xvfb, and without the
# variables of the desktop it cannot reach its display.
status=0
env -u WAYLAND_DISPLAY -u DISPLAY GDK_BACKEND=x11 GSK_RENDERER=cairo \
    "$xvfb_run" -a -s "-screen 0 1280x800x24" \
    meson test -C "$build" --print-errorlogs "$@" || status=$?

echo "Full log: $build/meson-logs/testlog.txt"
exit $status
