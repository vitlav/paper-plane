#!/bin/bash
# Static analysis and sanitizer runs of Paper Plane.
#
#   build-aux/analyze.sh clippy      # clippy with pedantic and nursery (a report)
#   build-aux/analyze.sh panics      # unwrap/expect/indexing/panics (a report)
#   build-aux/analyze.sh audit       # cargo audit of Cargo.lock
#   build-aux/analyze.sh asan-unit   # unit and GTK tests under AddressSanitizer
#   build-aux/analyze.sh asan-e2e    # end-to-end tests with an ASan build
#   build-aux/analyze.sh glib-e2e    # end-to-end tests with G_DEBUG=fatal-criticals
#
# See "Static analysis and sanitizers" in tests/e2e/README.md. The variables:
#
#   BUILD        the Meson build directory of a Devel build installed into a
#                prefix (default _build); the tests take its resources and
#                schemas, the e2e tests its installed binary
#   PREFIX       that prefix (default _inst)
#   FEATURES     the Cargo features (default pkg-config,tlottie, as Meson's
#                default options)
#   ANALYZE_DIR  where the reports and the ASan build go (default _analyze)
#   FAKE_LIB     the fake libtdjson.so of tests/e2e/fake-tdjson
#   ASAN_RUNTIME the ASan runtime to link when the Rust toolchain has none of
#                its own (default: GCC's libasan)
set -eu

cd "$(dirname "$0")/.."
ROOT=$PWD
BUILD=$(realpath -m "${BUILD:-_build}")
PREFIX=$(realpath -m "${PREFIX:-_inst}")
FEATURES=${FEATURES:-pkg-config,tlottie}
ANALYZE_DIR=$(realpath -m "${ANALYZE_DIR:-_analyze}")
FAKE_LIB=${FAKE_LIB:-tests/e2e/fake-tdjson/target/debug/libtdjson.so}
ASAN_RUNTIME=${ASAN_RUNTIME:-asan}
TARGET=x86_64-unknown-linux-gnu
mkdir -p "$ANALYZE_DIR"
FEATURE_ARGS=(--no-default-features --features "$FEATURES")

# A toolchain built with the sanitizer runtimes has
# lib/rustlib/TARGET/lib/librustc-*_rt.asan.a; the toolchains of the
# distributions often do not, and then the ASan runtime of GCC is linked
# instead (the instrumentation of LLVM and the runtime of GCC share the ABI).
# The standard library is not instrumented (that needs -Zbuild-std and
# rust-src); the allocations and the accesses of Paper Plane and of the C
# libraries it calls through FFI are checked.
asan_rustflags() {
    local sysroot
    sysroot=$(rustc --print sysroot)
    if ls "$sysroot/lib/rustlib/$TARGET/lib/"librustc-*_rt.asan.a >/dev/null 2>&1; then
        echo "-Zsanitizer=address -Cforce-frame-pointers=yes"
    else
        echo "-Zsanitizer=address -Zexternal-clangrt" \
            "-Zpre-link-args=-Wl,--no-as-needed,-l$ASAN_RUNTIME,--as-needed" \
            "-Alinker_messages -Cforce-frame-pointers=yes"
    fi
}

asan_cargo() {
    RUSTC_BOOTSTRAP=1 RUSTFLAGS="$(asan_rustflags)" \
        cargo "$@" --target "$TARGET" --target-dir "$ANALYZE_DIR/asan-target" "${FEATURE_ARGS[@]}"
}

test_env() {
    export PAPER_PLANE_RESOURCES=$BUILD/data/resources/resources.gresource
    export PAPER_PLANE_UI_RESOURCES=$BUILD/src/ui/ui-resources.gresource
    export PAPER_PLANE_SCHEMA_DIR=$BUILD/data
    export GSETTINGS_SCHEMA_DIR=$BUILD/data GSETTINGS_BACKEND=memory
    export GDK_BACKEND=x11 GSK_RENDERER=cairo LIBGL_ALWAYS_SOFTWARE=1 GTK_A11Y=none
    export PAPER_PLANE_REQUIRE_DISPLAY=1
}

with_display() {
    dbus-run-session -- xvfb-run -a -s "-screen 0 1280x800x24" "$@"
}

e2e() {
    local app=$1
    shift
    GSETTINGS_SCHEMA_DIR=$PREFIX/share/glib-2.0/schemas \
        GDK_BACKEND=x11 GSK_RENDERER=cairo LIBGL_ALWAYS_SOFTWARE=1 \
        with_display python3 tests/e2e/run.py --app "$app" --fake-lib "$FAKE_LIB" "$@"
}

case ${1:-} in
clippy)
    cargo clippy --all-targets "${FEATURE_ARGS[@]}" --message-format=short -- \
        -W clippy::pedantic -W clippy::nursery 2>&1 | tee "$ANALYZE_DIR/clippy.txt" |
        grep -E '^src/' | sort -u | sed -E 's/^[^ ]+ //; s/`[^`]*`/X/g' | sort | uniq -c | sort -rn
    ;;
panics)
    cargo clippy "${FEATURE_ARGS[@]}" --message-format=short -- -A clippy::all \
        -W clippy::unwrap_used -W clippy::expect_used -W clippy::indexing_slicing \
        -W clippy::string_slice -W clippy::panic -W clippy::unreachable \
        -W clippy::unimplemented -W clippy::todo 2>&1 |
        grep -E '^src/' | sort -u | tee "$ANALYZE_DIR/panics.txt" | wc -l
    ;;
audit)
    cargo audit
    ;;
asan-unit)
    asan_cargo test --no-run
    test_env
    ASAN_OPTIONS=${ASAN_OPTIONS:-detect_leaks=1:fast_unwind_on_malloc=0:malloc_context_size=30} \
        LSAN_OPTIONS=${LSAN_OPTIONS:-suppressions=$ROOT/tests/lsan.supp:print_suppressions=0} \
        with_display env RUSTC_BOOTSTRAP=1 RUSTFLAGS="$(asan_rustflags)" \
        cargo test --target "$TARGET" --target-dir "$ANALYZE_DIR/asan-target" "${FEATURE_ARGS[@]}" \
        -- --test-threads=1
    ;;
asan-e2e)
    asan_cargo build
    # The application leaves with _exit() (src/main.rs), so LeakSanitizer
    # does not run at its exit; memory errors abort it and fail the test.
    ASAN_OPTIONS=${ASAN_OPTIONS:-detect_leaks=0:halt_on_error=1} \
        e2e "$ANALYZE_DIR/asan-target/$TARGET/debug/paper-plane" --artifacts "$ANALYZE_DIR/e2e-asan" "${@:2}"
    ;;
glib-e2e)
    # GDK_DEBUG=no-portals: the portals of a test session have no backend,
    # and GDK warns about it.
    G_DEBUG=${G_DEBUG:-fatal-criticals} GDK_DEBUG=no-portals \
        e2e "$PREFIX/bin/paper-plane" --artifacts "$ANALYZE_DIR/e2e-glib" "${@:2}"
    ;;
*)
    sed -n '2,24p' "$0" | sed 's/^# \{0,1\}//'
    exit 1
    ;;
esac
