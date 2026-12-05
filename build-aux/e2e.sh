#!/usr/bin/env bash
# Builds the Devel profile, installs it into a prefix and runs the
# end-to-end tests (tests/e2e/run.py) against the fake libtdjson, under Xvfb
# and a private D-Bus session, so they neither need nor disturb the desktop.
#
#   build-aux/e2e.sh                        # all the end-to-end tests
#   build-aux/e2e.sh -k new-group           # those whose name contains it
#
# The arguments go to run.py. The variables:
#
#   BUILD_DIR  the Meson build directory (default _build)
#   PREFIX     the prefix the build is installed into (default _inst)
#   ARTIFACTS  where the profiles, logs, request logs and screenshots of the
#              tests are kept (default _e2e)
#
# The script runs in the development shell of the flake.
set -euo pipefail

cd "$(dirname "$0")/.."

# The development shell of the flake, even from another Nix shell: one made
# before a change of the dependencies lacks the new ones.
if [ -z "${PAPER_PLANE_TEST_SHELL:-}" ] && command -v nix >/dev/null; then
    PAPER_PLANE_TEST_SHELL=1 exec nix develop --command "$0" "$@"
fi

build=${BUILD_DIR:-_build}
prefix=$(realpath -m "${PREFIX:-_inst}")
artifacts=$(realpath -m "${ARTIFACTS:-_e2e}")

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
    meson configure "$build" -Dprefix="$prefix" -Dpkg_config_path="${PKG_CONFIG_PATH:-}"
else
    meson setup "$build" -Dprofile=development -Dprefix="$prefix"
fi
meson install -C "$build" --quiet
glib-compile-schemas "$prefix/share/glib-2.0/schemas"

# The fake is built with the schema of the TDLib the app is built against.
tdlib_version=$(pkg-config --modversion tdjson)
(cd tests/e2e/fake-tdjson &&
    TDLIB_RS_TL_FILE="tl/api_$tdlib_version.tl" cargo build --quiet)

# GTK draws nothing on the default 8-bit screen of Xvfb, and without the
# variables of the desktop it cannot reach its display.
env -u WAYLAND_DISPLAY -u DISPLAY GDK_BACKEND=x11 GSK_RENDERER=cairo \
    dbus-run-session -- "$xvfb_run" -a -s "-screen 0 1280x800x24" \
    python3 tests/e2e/run.py \
    --app "$prefix/bin/paper-plane" \
    --fake-lib tests/e2e/fake-tdjson/target/debug/libtdjson.so \
    --artifacts "$artifacts" "$@"
