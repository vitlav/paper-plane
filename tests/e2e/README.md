# End-to-end tests

The application is run for real (the Devel build, under Xvfb and a private
D-Bus session), with TDLib replaced by a scripted fake, and driven through
automation actions over D-Bus. The tests check both what the UI shows and what
the application asked "TDLib" for.

The artifacts directory (`--artifacts`) holds, per test, the profile,
`app.log`, the request log of the fake (`requests.jsonl`) and the screenshots
(`automation/*.png`).

## Pieces

| Path | What |
| --- | --- |
| `fake-tdjson/` | `libtdjson.so.<version>` that implements `td_create_client_id`, `td_send`, `td_receive` on top of a scenario. Built from the `tdlib-rs` types, so its objects follow the TL schema the app is built against. |
| `scenarios/*.json` | Users, chats, messages, the login mode and injected failures (`"fail": {"viewMessages": {...}}`). |
| `../../src/automation.rs` | GActions of the Devel profile: `auto-state`, `auto-list-chats`, `auto-open-chat`, `auto-send-text`, `auto-screenshot`, `auto-submit-phone`, `auto-submit-code`. |
| `run.py` | Starts the app with the fake through `LD_LIBRARY_PATH`, drives it with `gdbus` and asserts. |

`build-aux/e2e.sh` does all of it: it builds the Devel profile, installs it
into `_inst`, builds the fake for the TDLib the app links and runs the tests
under Xvfb, keeping the artifacts in `_e2e` (`BUILD_DIR`, `PREFIX` and
`ARTIFACTS` change them); its arguments go to `run.py`:

```sh
build-aux/e2e.sh                  # all the tests
build-aux/e2e.sh -k new-group     # those whose name contains it
```

The same by hand, against a Devel build installed into a prefix:

```sh
meson setup _build -Dprofile=development -Dprefix=$PWD/_inst && meson install -C _build
glib-compile-schemas _inst/share/glib-2.0/schemas
# the fake is built with the schema of the TDLib the app is built against
(cd tests/e2e/fake-tdjson && TDLIB_RS_TL_FILE=tl/api_$(pkg-config --modversion tdjson).tl cargo build)
GDK_BACKEND=x11 GSK_RENDERER=cairo dbus-run-session -- \
  xvfb-run -a -s "-screen 0 1280x800x24" python3 tests/e2e/run.py \
  --app _inst/bin/paper-plane \
  --fake-lib tests/e2e/fake-tdjson/target/debug/libtdjson.so --artifacts /tmp/e2e
```

`xvfb-run`'s default screen (8-bit) is not enough for GTK to draw; use 24-bit.

The Meson tests (clippy, the unit tests and the GTK checks, which need a
display) of the same build, failing instead of skipping the GTK checks when
there is no display:

```sh
GDK_BACKEND=x11 GSK_RENDERER=cairo LIBGL_ALWAYS_SOFTWARE=1 GTK_A11Y=none PAPER_PLANE_REQUIRE_DISPLAY=1 \
  dbus-run-session -- xvfb-run -a meson test -C _build --print-errorlogs --num-processes 1
```

The packaging checks run with `meson test -C _build --setup packaging --suite packaging`.
The mutation check (`tests/mutations.py`) and the coverage map
(`tests/COVERAGE.md`, `tests/check_coverage.py`) run on the same build
directory.

## The current tests

- **chat-list-open-and-send**: the chat list of the session, opening a chat
  loads its history, a screenshot is rendered, text typed into the composer is
  sent (`sendMessage`), and the pending message is replaced by the sent one;
  quitting closes TDLib.
- **login-with-phone-number**: phone number, a wrong code, the right code.
- **survives-unsupported-auth-state**: TDLib asks for a login email address,
  which the app does not implement (it aborted before vitlav's fix 74f246d0).
- **survives-failing-view-messages**: TDLib rejects `viewMessages`. This test
  found a crash (the result was unwrapped), fixed in consolidated@a8e73279.
- **animated-emoji-have-skin-tones**: messages of a single emoji with a skin
  tone modifier; as TDLib, the fake sends the animation of the emoji without
  the modifier and `animatedEmoji.fitzpatrick_type`, and the app draws it with
  that skin tone (`animation` lines of `auto-state`).
- **gifs-play-and-pause-on-click**: a GIF (the fake sends a two-second WebM,
  `fake-tdjson/data/animation.webm`) is downloaded but not played until a
  click; clicks on its tile (`auto-click-animations`, through the click
  gesture of the tile) play, pause and play it again (`gif` lines of
  `auto-state`). The tile used to lose its click handler once its stream
  was created, so the second click did nothing. As Telegram, the fake sends
  the thumbnail of the GIF as a video, whose first frame must be the preview
  instead of the blurred minithumbnail.
- **deleted-and-edited-messages-are-kept**: with `keep-deleted-messages` on,
  Alice edits and deletes her messages (the `remote` events of the scenario,
  played after the user sends a given text). The deleted message stays,
  marked as deleted, the edit history lists both versions, a message the
  user deletes is removed, and after a restart with the same profile (and
  the server state of `archive-after-restart.json`) the archive still shows
  both. The fake keeps a `td.binlog` in the database directory, as TDLib
  does, so the restarted application finds the session again.

- **new-group-and-channel**: a group is created from the dialog of the main
  menu with two contacts, one of whom the privacy settings keep out (the
  scenario's `uninvitable`, named in a toast), and a channel with a
  description; each new chat is opened and listed (`getContacts`,
  `createNewBasicGroupChat`, `createNewSupergroupChat`).

## Why a fake libtdjson (investigation, 2026-11)

Options that were considered:

1. **Telegram's test data centers.** Real servers that accept synthetic
   accounts: phone numbers `99966XYYYY` (X = DC 1–3), the login code is the DC
   digit five times; the app supports them with `--test-dc`. Real protocol and
   TDLib, but needs the network (not in a build sandbox), accounts are shared
   and reset, and timing is not deterministic. Good for a manual or nightly
   smoke test, not for CI. The automation actions work against them too.
2. **An open-source MTProto server** posing as Telegram:
   teamgram-server (Go, a full server with its own service dependencies),
   [gramsrv](https://github.com/iamxvbaba/gramsrv) (says it supports a TDLib
   fork), [telesrv](https://telesrv.net/) (experimental). TDLib only talks to
   Telegram's DC addresses and RSA keys, so these need a patched TDLib, and the
   server has to keep up with TDLib's layer (227 for TDLib 1.8.65). Not tried,
   so whether stock or patched TDLib connects to any of them is unverified; a
   full server is also more than UI tests need.
3. **A fake libtdjson** (chosen). The app only uses three C functions of
   TDLib's JSON interface, so a library with the same SONAME replaces it
   through `LD_LIBRARY_PATH`. Deterministic, offline, runs in a build sandbox,
   and failures can be injected per request. It does not test TDLib itself,
   and the fake has to grow with the requests the app makes (unknown requests
   are answered with an error and marked `"unsupported"` in the request log).

For driving the UI, the automation bridge (GActions, adapted from Yacha's
modernization branch) acts on the application's objects. Input-level tests
(clicks, keys) would need the accessibility tree:
[WayDriver](https://discourse.gnome.org/t/waydriver-playwright-style-functional-testing-for-gtk-apps/34836)
(Rust, headless Mutter, Playwright-style) or
Dogtail (AT-SPI, Wayland support since 1.0).
Both run headless; GTK 4 registers its accessibility tree only on the session
bus, which WayDriver works around. A next step could combine them with this
fake.

## Next steps

- Scenarios for messages in groups and channels, media (photos, albums, voice notes,
  stickers), reactions, edits and deletions.
- Replay a recorded `requests.jsonl` to check that a change does not alter
  what the app asks TDLib for.
- Input-level tests with WayDriver or Dogtail on top of the fake.

## Static analysis and sanitizers

`build-aux/analyze.sh` runs them on a Devel build installed into a prefix (the
`_build` and `_inst` of the commands above; `BUILD`, `PREFIX`, `FEATURES`,
`FAKE_LIB` and `ANALYZE_DIR` override the defaults, `CARGO_TARGET_DIR` the
target directory of clippy):

| Command | What |
| --- | --- |
| `clippy` | `cargo clippy --all-targets -W clippy::pedantic -W clippy::nursery`, a report counted by kind (`_analyze/clippy.txt`); the style lints are not meant to be fixed wholesale. |
| `panics` | Every `unwrap`, `expect`, unchecked indexing and slicing, `panic!`, `unreachable!` and `unimplemented!` of the application code (`_analyze/panics.txt`), to review the ones on data of TDLib, of the network and of files. |
| `audit` | `cargo audit` of `Cargo.lock` (the advisory database is fetched on the first run). |
| `asan-unit` | The unit tests and the GTK checks built with AddressSanitizer and run with LeakSanitizer, under Xvfb. |
| `asan-e2e` | The end-to-end tests against an AddressSanitizer build of the application (arguments go to `run.py`, e.g. `-k chat-list`). |
| `glib-e2e` | The end-to-end tests with `G_DEBUG=fatal-criticals`: a GLib critical aborts the application. |

AddressSanitizer needs a nightly feature, enabled with `RUSTC_BOOTSTRAP=1`.
When the Rust toolchain ships no sanitizer runtime
(`lib/rustlib/x86_64-unknown-linux-gnu/lib/librustc-*_rt.asan.a`, missing
in many distribution packages), the runtime of GCC (`libasan`) is linked
instead with `-Zexternal-clangrt`. The standard library is not instrumented
then (that needs `-Zbuild-std` and `rust-src`), but the heap of the whole
process is, so the code of Paper Plane and of the C libraries it calls
(libvpx, TDLib, GTK) is checked.

`tests/lsan.supp` suppresses the leaks of fontconfig, Pango, HarfBuzz, the
GObject type system, the process-wide objects of GTK and two leaks of gtk4-rs
(the closures of template callbacks and the parameters of closure
expressions), each with the reason.
The application leaves with `_exit()` (see `src/main.rs`), so leaks are only
checked in the unit tests, not in the end-to-end ones.

Besides the criticals, `run.py` fails a test when the application logs a
critical of any library or a warning of GTK, libadwaita or GObject.
`G_DEBUG=fatal-warnings` (with `GDK_DEBUG=no-portals`, as the portals of a
test session have no backend) also makes every warning fatal; GDK of the X11
backend still warns `gdk_frame_timings_submitted() called on submitted frame`
in `media-replies-reactions-and-permissions`, which is not an error of the
application.
