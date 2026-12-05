#!/usr/bin/env python3
"""End-to-end tests of Paper Plane against the fake TDLib.

Runs the Devel build of the application with libtdjson replaced by
tests/e2e/fake-tdjson (through LD_LIBRARY_PATH), drives it through the
automation actions (src/automation.rs) over D-Bus and checks both what the
UI shows (state.txt, chats.txt, screenshots) and what the application asked
"TDLib" for (the request log of the fake).

It needs a display and a session bus, so run it through run.sh, or as

    dbus-run-session -- xvfb-run -a python3 tests/e2e/run.py \
        --app PREFIX/bin/paper-plane --fake-lib PATH/libtdjson.so [--artifacts DIR]
"""

import argparse
import json
import os
import pathlib
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time

APP_ID = "app.drey.PaperPlane.Devel"
OBJECT_PATH = "/app/drey/PaperPlane/Devel"
SCENARIOS = pathlib.Path(__file__).resolve().parent / "scenarios"
# Criticals of any library, and warnings of GTK, libadwaita and GObject (a
# deprecated resource, a wrong property), fail a test. Warnings of GDK are
# about the test display and the portals of the test session.
GLIB_PROBLEMS = re.compile(r"[\w-]+-CRITICAL \*\*|\b(Gtk|Adwaita|GLib-GObject)-WARNING \*\*")


class Failure(Exception):
    pass


class App:
    """A running instance of the application with a fresh profile."""

    def __init__(self, args, scenario, name):
        self.args = args
        self.name = name
        self.root = pathlib.Path(tempfile.mkdtemp(prefix=f"pp-e2e-{name}-"))
        self.out = self.root / "automation"
        self.request_log = self.root / "requests.jsonl"
        # The dynamic loader looks the library up by the file name the
        # application was linked with, libtdjson.so.<TDLib version>.
        lib_dir = self.root / "lib"
        lib_dir.mkdir()
        shutil.copy(args.fake_lib, lib_dir / f"libtdjson.so.{args.tdlib_version}")
        env = dict(os.environ)
        for var, sub in [
            ("HOME", "home"),
            ("XDG_DATA_HOME", "data"),
            ("XDG_CONFIG_HOME", "config"),
            ("XDG_CACHE_HOME", "cache"),
        ]:
            (self.root / sub).mkdir()
            env[var] = str(self.root / sub)
        env.update(
            {
                "PAPER_PLANE_AUTOMATION_DIR": str(self.out),
                "FAKE_TDJSON_SCENARIO": str(scenario),
                "FAKE_TDJSON_LOG": str(self.request_log),
                "FAKE_TDJSON_FILES": str(self.root / "files"),
                "LD_LIBRARY_PATH": os.pathsep.join(
                    filter(None, [str(lib_dir), env.get("LD_LIBRARY_PATH")])
                ),
                "GSETTINGS_BACKEND": "memory",
                "GTK_A11Y": "none",
                "RUST_BACKTRACE": "1",
                "RUST_LOG": env.get("RUST_LOG", "info"),
            }
        )
        # A Devel build installed into a prefix finds
        # its compiled schema there.
        schemas = pathlib.Path(args.app).resolve().parent.parent / "share/glib-2.0/schemas"
        if (schemas / "gschemas.compiled").exists():
            env.setdefault("GSETTINGS_SCHEMA_DIR", str(schemas))
        self.env = env
        self.stderr_path = self.root / "app.log"
        self.stderr = open(self.stderr_path, "w")
        self.process = subprocess.Popen(
            [args.app], env=env, stdout=self.stderr, stderr=subprocess.STDOUT
        )

    def restart(self, scenario):
        """Starts the application again with the same profile, after it
        quit, with TDLib playing `scenario` (what the server has by then)."""
        if self.process.poll() is None:
            raise Failure("the application is still running")
        self.env["FAKE_TDJSON_SCENARIO"] = str(scenario)
        self.stderr.write("\n=== restart\n")
        self.stderr.flush()
        self.process = subprocess.Popen(
            [self.args.app], env=self.env, stdout=self.stderr, stderr=subprocess.STDOUT
        )

    # --- driving -----------------------------------------------------------

    def action(self, name, parameter=None):
        params = "[]" if parameter is None else f"[<{parameter}>]"
        result = subprocess.run(
            [
                "gdbus", "call", "--session", "--dest", APP_ID,
                "--object-path", OBJECT_PATH,
                "--method", "org.gtk.Actions.Activate", name, params, "{}",
            ],
            capture_output=True,
            text=True,
        )
        if result.returncode != 0:
            raise Failure(f"activating {name} failed: {result.stderr.strip()}")

    def wait_for(self, what, check, timeout=20):
        deadline = time.monotonic() + timeout
        last = None
        while time.monotonic() < deadline:
            self.assert_alive()
            try:
                last = check()
                if last:
                    return last
            except (Failure, FileNotFoundError):
                pass
            time.sleep(0.2)
        raise Failure(f"timed out waiting for {what} (last: {last!r})")

    def artifact(self, name):
        return (self.out / name).read_text()

    def state(self):
        """Refreshes and parses state.txt."""
        path = self.out / "state.txt"
        path.unlink(missing_ok=True)
        self.action("auto-state")
        text = self.wait_for("state.txt", lambda: path.exists() and path.read_text(), 5)
        state = {
            "messages": [], "reactions": {}, "can-edit": {}, "reply": [], "animations": {},
            "archive": {}, "gifs": {},
        }
        for line in text.splitlines():
            fields = line.split("\t")
            if fields[0] == "message":
                state["messages"].append((int(fields[1]), fields[2]))
            elif fields[0] in ("reactions", "can-edit"):
                state[fields[0]][int(fields[1])] = fields[2]
            elif fields[0] == "animation":
                state["animations"][int(fields[1])] = fields[2]
            elif fields[0] == "gif":
                state["gifs"][int(fields[1])] = fields[2]
                state.setdefault("gif-visibility", {})[int(fields[1])] = fields[3]
                state.setdefault("gif-shown", {})[int(fields[1])] = fields[4]
                state.setdefault("gif-preview-width", {})[int(fields[1])] = int(fields[5])
            elif fields[0] == "archive":
                state["archive"][int(fields[1])] = (fields[2], fields[3])
            elif fields[0] == "reply":
                state["reply"].append(fields[1])
            elif fields[0] == "search":
                state.setdefault("search-results", []).append(fields[1])
            else:
                state[fields[0]] = fields[1:]
        return state

    def screenshot(self, name):
        """Renders the window to <name>.png; retried, since a window that
        has not drawn a frame yet renders nothing."""
        path = self.out / f"{name}.png"

        def take():
            self.action("auto-screenshot", f"'{name}'")
            time.sleep(0.3)
            return path.exists() and path.read_bytes()

        return self.wait_for(f"the screenshot {name}", take)

    def assert_all_requests_supported(self):
        """Every request was handled by the fake, so the test exercised the
        normal path and not error handling by accident."""
        unsupported = sorted({r["request"]["@type"] for r in self.requests() if r.get("unsupported")})
        if unsupported:
            raise Failure(f"the fake does not implement {', '.join(unsupported)}")

    def requests(self, type_=None):
        if not self.request_log.exists():
            return []
        lines = []
        for line in self.request_log.read_text().splitlines():
            try:
                lines.append(json.loads(line))
            except json.JSONDecodeError:
                pass  # the fake is still writing this line
        return [l for l in lines if type_ is None or l["request"].get("@type") == type_]

    # --- lifecycle ---------------------------------------------------------

    def assert_alive(self):
        if self.process.poll() is not None:
            raise Failure(f"the application exited with {self.process.returncode}")

    def wait_until_logged_in(self):
        # The D-Bus name shows up once the application is registered.
        self.wait_for("the application on the bus", self._registered)
        self.wait_for(
            "the session",
            lambda: self.state().get("client-state", [""])[0] == "ClientStateSession",
        )

    def chat_rows(self):
        """The rows of the chat list (id, title, unread), as now loaded."""
        path = self.out / "chats.txt"
        path.unlink(missing_ok=True)
        self.action("auto-list-chats")
        self.wait_for("chats.txt", path.exists, 5)
        return [line.split("\t") for line in path.read_text().splitlines()]

    def open_chat(self, chat_id):
        """Opens a chat once the chat list has it, as a user would."""
        self.wait_for(
            f"chat {chat_id} in the chat list",
            lambda: any(row[0] == str(chat_id) for row in self.chat_rows()),
        )
        self.action("auto-open-chat", f"int64 {chat_id}")

    def _registered(self):
        try:
            self.action("auto-state")
            return True
        except Failure:
            return False

    def quit(self):
        """Quits through the application's own action and checks the exit."""
        self.assert_alive()
        self.action("quit")
        try:
            code = self.process.wait(timeout=15)
        except subprocess.TimeoutExpired:
            self.process.send_signal(signal.SIGKILL)
            raise Failure("the application did not quit")
        if code != 0:
            raise Failure(f"the application quit with {code}")

    def diagnostics(self):
        """The last reported state and requests, for a failure report."""
        parts = []
        state = self.out / "state.txt"
        if state.exists():
            lines = state.read_text().splitlines()
            parts.append("--- last state.txt (head)\n" + "\n".join(lines[:12]))
        if self.request_log.exists():
            requests = self.request_log.read_text().splitlines()[-8:]
            parts.append("--- last requests\n" + "\n".join(r[:200] for r in requests))
        return "\n".join(parts)

    def close(self, keep_to=None):
        if self.process.poll() is None:
            self.process.kill()
            self.process.wait()
        self.stderr.close()
        log = self.stderr_path.read_text(errors="replace")
        if keep_to:
            dest = pathlib.Path(keep_to) / self.name
            shutil.copytree(self.root, dest, dirs_exist_ok=True)
        shutil.rmtree(self.root, ignore_errors=True)
        return log


# --- the tests -------------------------------------------------------------


def test_chat_list_open_and_send(app):
    app.wait_until_logged_in()

    # The chats arrive with the updates of loadChats.
    rows = app.wait_for("both chats", lambda: (r := app.chat_rows()) and len(r) == 2 and r)
    assert [r[:2] for r in rows] == [["1001", "Alice Example"], ["1002", "Bob Example"]], rows
    assert rows[0][2] == "1", f"Alice's chat has one unread message: {rows}"

    app.open_chat(1001)
    state = app.wait_for(
        "the history of Alice's chat",
        lambda: (s := app.state()).get("open-chat", [None])[0] == "1001"
        and len(s["messages"]) == 3
        and s,
    )
    assert [m[0] for m in state["messages"]] == [3, 2, 1], state["messages"]
    assert app.requests("openChat"), "openChat was not requested"
    # The chat has an unread message, so the history is loaded around the
    # last read one (2), including newer messages (a negative offset), not
    # from the end (the message loading of aleks-demin/next@78359245).
    first = app.requests("getChatHistory")[0]["request"]
    assert first["chat_id"] == 1001 and first["from_message_id"] == 2, first
    assert first["offset"] < 0, first

    png = app.screenshot("chat")
    assert png.startswith(b"\x89PNG"), "the screenshot is not a PNG"

    app.action("auto-send-text", "'Hello from the e2e test'")
    state = app.wait_for(
        "the sent message in the history",
        lambda: (s := app.state())
        and any(
            text == "Hello from the e2e test" and 1 << 30 <= id_ < 1 << 40
            for id_, text in s["messages"]
        )
        and s,
    )
    sent = app.requests("sendMessage")
    assert len(sent) == 1, sent
    assert sent[0]["request"]["input_message_content"]["text"]["text"] == "Hello from the e2e test"
    # The pending copy was replaced by the sent message.
    assert not any(id_ >= 1 << 40 for id_, _ in state["messages"]), state["messages"]

    app.quit()
    assert app.requests("close"), "TDLib was not closed on quit"
    app.assert_all_requests_supported()


def composer(app):
    """The state of the composer: whether it has the focus, the heights of
    the whole field, of its scrolled part and of the text, the scroll
    position, range and page, the top and height of the cursor in the scrolled
    part, and the items of its open menu."""
    fields = app.state().get("composer")
    if not fields:
        return None
    focus, height, scrolled, text, value, upper, page, cursor_top, cursor_height, menu = fields
    return {
        "focus": focus == "true", "height": int(height), "scrolled": int(scrolled),
        "text": int(text), "value": float(value), "upper": float(upper), "page": float(page),
        "cursor-top": float(cursor_top), "cursor-height": int(cursor_height),
        "menu": menu.split(",") if menu else [],
    }


def type_into_composer(app, text):
    escaped = text.replace("\\", "\\\\").replace("'", "\\'").replace("\n", "\\n")
    app.action("auto-composer-text", f"'{escaped}'")


def test_composer_grows_with_the_text(app):
    app.wait_until_logged_in()
    app.wait_for("the chats", lambda: len(app.chat_rows()) == 2)
    app.open_chat(1002)
    app.wait_for("Bob's chat", lambda: app.state().get("open-chat", [None])[0] == "1002")

    # The cursor is in the composer of an opened chat.
    app.wait_for("the focus in the composer", lambda: (c := composer(app)) and c["focus"])

    # Each new line grows the field by a line, the text filling it from the
    # top edge to the bottom one, until the field is at its highest; the
    # text is then scrolled to keep the cursor in sight.
    previous = composer(app)
    for line in range(1, 16):
        type_into_composer(app, f"\nline {line}")
        app.wait_for(
            f"the composer with {line + 1} lines",
            lambda: (c := composer(app)) and c["upper"] > previous["upper"],
        )
        time.sleep(0.3)  # The field grows on the next frame.
        c = composer(app)
        assert c["upper"] == previous["upper"] + c["cursor-height"], (
            f"line {line}: the text did not grow by a line: {previous} -> {c}"
        )
        at_highest = c["upper"] > c["scrolled"]
        if not at_highest:
            assert c["value"] == 0, f"line {line}: the text is scrolled under the top edge: {c}"
            assert c["scrolled"] == c["upper"], f"line {line}: the field does not fit the text: {c}"
        else:
            assert c["scrolled"] == 200, f"line {line}: {c}"
            # Up to the last line, as GTK does without its bottom margin.
            end = c["upper"] - c["scrolled"]
            assert end - 6 <= c["value"] <= end, (
                f"line {line}: the text is not scrolled to its end: {c}"
            )
        # The cursor, at the end of the text, is in sight.
        assert 0 <= c["cursor-top"] <= c["scrolled"] - c["cursor-height"], f"line {line}: {c}"
        previous = c
    assert previous["upper"] > previous["scrolled"], f"the field never got to its highest: {previous}"
    app.screenshot("composer-full")

    # A long paragraph wraps into lines the same way. In another chat, whose
    # composer has the cursor as well.
    app.open_chat(1001)
    app.wait_for(
        "the empty composer of Alice's chat",
        lambda: app.state().get("open-chat", [None])[0] == "1001"
        and (c := composer(app)) and c["focus"] and c["upper"] < 30,
    )
    grown = 0
    previous = composer(app)
    for word in range(1, 160):
        type_into_composer(app, f"word{word} ")
        if word % 8:
            continue
        time.sleep(0.3)
        c = composer(app)
        if c["upper"] > previous["upper"]:
            grown += 1
        if c["upper"] <= 200:
            assert c["value"] == 0, f"word {word}: the text is scrolled under the top edge: {c}"
            assert c["scrolled"] == max(c["upper"], previous["scrolled"]), (
                f"word {word}: the field does not fit the text: {c}"
            )
        assert 0 <= c["cursor-top"] <= c["scrolled"] - c["cursor-height"], f"word {word}: {c}"
        previous = c
    assert grown >= 10, f"the paragraph did not wrap into lines: {previous}"
    app.screenshot("composer-paragraph")


def test_composer_menu_on_long_press(app):
    app.wait_until_logged_in()
    app.wait_for("the chats", lambda: len(app.chat_rows()) == 2)
    app.open_chat(1002)
    app.wait_for("the focus in the composer", lambda: (c := composer(app)) and c["focus"])
    type_into_composer(app, "Hello")

    # A long press opens the menu of the text, with paste and emoji, as a
    # right click does.
    app.action("auto-composer-menu")
    c = app.wait_for("the menu of the composer", lambda: (c := composer(app)) and c["menu"] and c)
    for item in ("Paste", "Insert Emoji"):
        assert item in c["menu"], f"no {item} in the menu: {c['menu']}"
    app.screenshot("composer-menu")


def test_login_with_phone_number(app):
    app.wait_for("the application on the bus", app._registered)
    app.wait_for(
        "the login screen",
        lambda: app.state().get("client-state", [""])[0] == "ClientStateAuth",
    )
    app.action("auto-submit-phone", "'9996612345'")
    app.wait_for("the code request", lambda: app.requests("setAuthenticationPhoneNumber"))
    app.action("auto-submit-code", "'00000'")
    app.wait_for("the rejected code", lambda: app.requests("checkAuthenticationCode"))
    app.assert_alive()
    app.action("auto-submit-code", "'12345'")
    app.wait_for(
        "the session",
        lambda: app.state().get("client-state", [""])[0] == "ClientStateSession",
    )
    app.quit()
    app.assert_all_requests_supported()


def test_survives_failing_view_messages(app):
    """TDLib may reject viewMessages; opening an unread chat must not crash."""
    app.wait_until_logged_in()
    app.open_chat(1001)
    app.wait_for("the viewMessages request", lambda: app.requests("viewMessages"), 30)
    time.sleep(1)
    app.assert_alive()
    app.quit()


def test_survives_failing_open_and_close_chat(app):
    """TDLib rejects openChat and closeChat for a chat it no longer knows;
    the result was unwrapped, so opening or leaving such a chat aborted."""
    app.wait_until_logged_in()
    app.open_chat(1001)
    app.wait_for("the openChat request", lambda: app.requests("openChat"))
    app.open_chat(1002)
    app.wait_for("the closeChat request", lambda: app.requests("closeChat"))
    time.sleep(1)
    app.assert_alive()
    app.quit()


def test_survives_failing_get_me(app):
    """TDLib rejects getMe after authorizationStateReady; its result was
    unwrapped, so the application aborted right after the start."""
    app.wait_for("the application on the bus", app._registered)
    app.wait_for("the getMe request", lambda: app.requests("getMe"))
    time.sleep(1)
    app.assert_alive()
    assert app.state().get("client-state", [""])[0] != "ClientStateSession"
    app.quit()


def test_survives_unsupported_auth_state(app):
    """TDLib asks for a login email address, which Paper Plane does not
    implement; it used to abort (unreachable!) and must keep running."""
    app.wait_for("the application on the bus", app._registered)
    app.wait_for("the tdlib parameters", lambda: app.requests("setTdlibParameters"))
    time.sleep(1)
    app.assert_alive()
    assert app.state().get("client-state", [""])[0] == "ClientStateAuth"
    app.stderr.flush()
    assert "Unsupported state during auth" in app.stderr_path.read_text(errors="replace"), (
        "the app did not get the email address state"
    )
    app.quit()


def test_media_replies_reactions_and_permissions(app):
    app.wait_until_logged_in()
    app.open_chat(1003)
    app.wait_for(
        "the history of Carol's chat",
        lambda: len(app.state()["messages"]) == 4,
    )

    # The photo is downloaded and shown once the download completes: the
    # progress and completion reach the waiting widget (7679e134).
    downloads = app.wait_for("the photo download", lambda: app.requests("downloadFile"))
    assert downloads[0]["request"]["file_id"] == 103001, downloads
    app.wait_for("the photo on screen", lambda: int(app.state()["pictures"][0]) >= 1)

    # The reply shows the message it replies to (78359245).
    app.wait_for(
        "the reply preview",
        lambda: any("Sunset at the lake" in r for r in app.state()["reply"]),
    )

    # A reaction is added and removed again through the model
    # (Message::toggle_reaction, 18fb29ce).
    # Custom emoji and paid reactions are shown too: the chip of the custom
    # emoji asks TDLib for its sticker.
    assert app.state()["reactions"][3] == "👍2,[ce137]3,⭐10"
    stickers = app.wait_for(
        "the sticker of the custom emoji",
        lambda: app.requests("getCustomEmojiStickers"),
    )
    assert stickers[0]["request"]["custom_emoji_ids"] in ([137], ["137"]), stickers
    app.action("auto-react", "(int64 3, '👍')")
    app.wait_for(
        "the added reaction",
        lambda: app.state()["reactions"][3] == "👍3*,[ce137]3,⭐10",
    )
    assert app.requests("addMessageReaction")[0]["request"]["message_id"] == 3
    app.action("auto-react", "(int64 3, '👍')")
    app.wait_for(
        "the removed reaction",
        lambda: app.state()["reactions"][3] == "👍2,[ce137]3,⭐10",
    )
    assert app.requests("removeMessageReaction"), "the reaction was not removed"
    # Paid reactions cost Telegram Stars and are never sent; a custom emoji
    # is sent as one.
    app.action("auto-react", "(int64 3, '⭐')")
    app.action("auto-react", "(int64 3, '[ce137]')")
    app.wait_for(
        "the added custom emoji",
        lambda: app.state()["reactions"][3] == "👍2,[ce137]4*,⭐10",
    )
    added = [r["request"]["reaction_type"] for r in app.requests("addMessageReaction")]
    assert len(added) == 2, added
    assert added[1]["@type"] == "reactionTypeCustomEmoji", added

    # Whether a message can be edited comes from getMessageProperties, which
    # is only fetched when its menu opens, not for every loaded message
    # (78359245, 1e1e3ad7).
    assert not app.requests("getMessageProperties"), "properties fetched before a menu opened"
    assert app.state()["can-edit"][4] == "false"
    app.action("auto-fetch-properties", "int64 4")
    app.action("auto-fetch-properties", "int64 3")
    app.wait_for(
        "the message properties",
        lambda: app.state()["can-edit"].get(4) == "true",
    )
    assert app.state()["can-edit"][3] == "false"
    asked = {r["request"]["message_id"] for r in app.requests("getMessageProperties")}
    assert {3, 4} <= asked, asked

    # A tap opens the menu of a message with its reactions first
    # (getMessageAvailableReactions).
    app.action("auto-message-menu", "int64 3")
    app.wait_for("the menu with its reactions", lambda: (app.out / "message-menu.png").exists())
    assert app.requests("getMessageAvailableReactions")[-1]["request"]["message_id"] == 3

    app.quit()
    app.assert_all_requests_supported()


def test_animated_emoji_have_skin_tones(app):
    """A single emoji with a skin tone modifier is the animation of the emoji
    without it, which TDLib sends with the Fitzpatrick type of the modifier
    (animatedEmoji.fitzpatrick_type); it is drawn with that skin tone, as
    Telegram Desktop does."""
    app.wait_until_logged_in()
    app.open_chat(1004)
    app.wait_for(
        "the animations of the three emoji",
        lambda: len(app.state()["animations"]) == 3,
    )
    assert app.state()["animations"] == {1: "none", 2: "Type6", 3: "Type3"}
    stickers = {r["request"]["file_id"] for r in app.requests("downloadFile")}
    assert len(stickers) == 3, stickers
    app.screenshot("animated-emoji")

    app.quit()
    app.assert_all_requests_supported()


def test_gifs_play_and_pause_on_click(app):
    """A GIF at the bottom of a scrolled chat is downloaded, then played
    inline by a click, paused by the next one and played again by a third
    (fix/gif-playback): the tile keeps its click handler once its stream is
    created, and counts as visible although the chat is scrolled. Before
    the click, the first frame of its MPEG4 thumbnail is the preview, not
    the blurred minithumbnail (fix/gif-thumbnail)."""
    app.wait_until_logged_in()
    app.open_chat(1005)
    app.wait_for("the GIF in the history", lambda: app.state()["gifs"].get(32) == "none")
    scroll = app.state()["scroll"]
    assert float(scroll[0]) > 0, f"the chat is not scrolled: {scroll}"
    def downloaded():
        return {d["request"]["file_id"] for d in app.requests("downloadFile")}

    app.wait_for("the GIF and its thumbnail downloaded", lambda: {105032, 1105032} <= downloaded())
    time.sleep(0.5)  # The download status reaches the tile.
    assert app.state()["gifs"][32] == "none", "played before a click"
    assert app.state()["gif-shown"][32] == "preview", "no preview before a click"
    # The MPEG4 thumbnail is 64 pixels wide, the minithumbnail 4: a GIF
    # used to be previewed by a smudge, as its thumbnail was decoded as an
    # image (fix/gif-thumbnail).
    app.wait_for(
        "the frame of the thumbnail as the preview",
        lambda: app.state()["gif-preview-width"].get(32) == 64,
    )
    app.screenshot("gif-preview")

    def gif():
        return app.state()["gifs"].get(32)

    def shown():
        return app.state()["gif-shown"].get(32)

    app.action("auto-click-animations")
    app.wait_for("the GIF playing after a click", lambda: gif() == "playing")
    app.screenshot("gif-playing")
    # The preview is an overlay above the stream: left in place, it hid the
    # playing GIF on the phone (fix/gif-playback).
    assert shown() == "stream", "the blurred preview hides the playing GIF"

    app.action("auto-click-animations")
    app.wait_for("the GIF paused by the second click", lambda: gif() == "paused")
    time.sleep(0.5)
    assert gif() == "paused", "the paused GIF resumed by itself"
    assert shown() == "stream", "the paused GIF is hidden by its preview"

    app.action("auto-click-animations")
    app.wait_for("the GIF playing again after the third click", lambda: gif() == "playing")
    assert shown() == "stream", "the blurred preview hides the playing GIF"

    app.quit()
    app.assert_all_requests_supported()


def test_photos_download_on_click_without_auto_download(app):
    """With automatic downloads off, a photo is not downloaded until it is
    clicked; then it is downloaded and shown (7679e134)."""
    app.wait_until_logged_in()
    app.action("auto-set-boolean", "('auto-download-media', false)")
    app.open_chat(1003)
    app.wait_for(
        "the photo offering a download",
        lambda: int(app.state().get("download-offers", ["0"])[0]) >= 1,
    )
    time.sleep(1)
    assert not app.requests("downloadFile"), "downloaded without a click"
    assert int(app.state()["pictures"][0]) == 0, "a photo is shown without its file"

    app.action("auto-download-media")
    downloads = app.wait_for("the photo download", lambda: app.requests("downloadFile"))
    assert downloads[0]["request"]["file_id"] == 103001, downloads
    app.wait_for(
        "the photo on screen",
        lambda: (s := app.state()) and int(s["pictures"][0]) >= 1
        and s["download-offers"] == ["0"] and s,
    )
    app.quit()
    app.assert_all_requests_supported()


def test_runs_in_the_background(app):
    """With run-in-background (the default), closing the window keeps the
    application running without an open chat; activating it again shows the
    window and reopens the chat (5418fc72)."""
    app.wait_until_logged_in()
    app.open_chat(1001)
    app.wait_for("the opened chat", lambda: app.requests("openChat"))
    opened = len(app.requests("openChat"))

    app.action("auto-close-window")
    app.wait_for("the hidden window", lambda: app.state()["window"][0] == "false")
    app.wait_for("the closed chat", lambda: app.requests("closeChat"))
    time.sleep(1)
    app.assert_alive()

    result = subprocess.run(
        ["gdbus", "call", "--session", "--dest", APP_ID, "--object-path", OBJECT_PATH,
         "--method", "org.freedesktop.Application.Activate", "{}"],
        capture_output=True, text=True,
    )
    assert result.returncode == 0, result.stderr
    app.wait_for("the window again", lambda: app.state()["window"][0] == "true")
    app.wait_for("the reopened chat", lambda: len(app.requests("openChat")) > opened)

    # Without run-in-background, closing the window quits.
    app.action("auto-set-boolean", "('run-in-background', false)")
    app.action("auto-close-window")
    try:
        code = app.process.wait(timeout=15)
    except subprocess.TimeoutExpired:
        raise Failure("closing the window did not quit")
    assert code == 0, code
    assert app.requests("close"), "TDLib was not closed"


def at_bottom(state):
    """Whether the history is filled and shown down to its bottom: an opened
    history is at the bottom of nothing before, and is then scrolled down
    while it is filled."""
    value, page, upper = (float(x) for x in state["scroll"])
    filling = state.get("filling", ["false"])[0] == "true"
    return not filling and upper > 0 and value + page >= upper - 2


def test_sending_reveals_the_message(app):
    """A message sent in a long chat with unread messages ends up in view at
    the bottom of the history, as in the official clients."""
    app.wait_until_logged_in()
    app.open_chat(1004)
    app.wait_for(
        "the history of Dave's chat",
        lambda: (s := app.state()).get("open-chat", [None])[0] == "1004"
        and len(s["messages"]) > 20 and "scroll" in s and s,
    )

    app.action("auto-send-text", "'Can you see this?'")
    state = app.wait_for(
        "the sent message at the bottom of the view",
        lambda: (s := app.state())
        and any(text == "Can you see this?" for _, text in s["messages"])
        and at_bottom(s)
        and s,
    )
    sent = [id_ for id_, text in state["messages"] if text == "Can you see this?"]
    assert len(sent) == 1, f"the sent message is shown {len(sent)} times"
    # At the sent message, the button is hidden, and shown above it.
    expect_corner(app, "no scroll-down button at the sent message", False, bottom=True)
    app.action("auto-scroll", "0.5")
    expect_corner(app, "the scroll-down button above the sent message", True, bottom=False)
    app.quit()
    app.assert_all_requests_supported()


def test_long_chat_opens_at_the_bottom(app):
    """A long chat without unread messages opens at its newest messages,
    loading a page, not the whole history; a sent message is shown once at
    the bottom."""
    app.wait_until_logged_in()
    app.open_chat(1005)
    state = app.wait_for(
        "the history of Erin's chat at the bottom",
        lambda: (s := app.state()).get("open-chat", [None])[0] == "1005"
        and "scroll" in s and float(s["scroll"][2]) > float(s["scroll"][1])
        and at_bottom(s) and s,
    )
    time.sleep(1)
    state = app.state()
    assert at_bottom(state), state["scroll"]
    ids = [id_ for id_, _ in state["messages"]]
    assert ids[0] == 300, ids[:3]
    assert len(ids) < 150, f"{len(ids)} of 300 messages loaded at once"

    app.action("auto-send-text", "'Hello Erin'")
    state = app.wait_for(
        "the sent message at the bottom",
        lambda: (s := app.state())
        and any(text == "Hello Erin" and 1 << 30 <= id_ < 1 << 40 for id_, text in s["messages"])
        and at_bottom(s) and s,
    )
    assert [t for _, t in state["messages"]].count("Hello Erin") == 1
    app.quit()
    app.assert_all_requests_supported()


def history_ids(app, chat_id):
    """The loaded message ids of the open chat, once it is chat_id."""
    s = app.state()
    if s.get("open-chat", [None])[0] != str(chat_id) or "scroll" not in s:
        return None
    return s, [id_ for id_, _ in s["messages"]]


def test_scrolling_loads_older_messages(app):
    """Scrolling to the top of a long chat loads older messages, and the
    scroll-down button brings the view back to the bottom."""
    app.wait_until_logged_in()
    app.open_chat(1005)
    state, ids = app.wait_for(
        "the history of Erin's chat at the bottom",
        lambda: (r := history_ids(app, 1005)) and r[1] and at_bottom(r[0]) and r,
    )
    oldest = min(ids)

    app.action("auto-scroll", "0.0")
    app.wait_for(
        "older messages loaded on scroll",
        lambda: (r := history_ids(app, 1005)) and min(r[1]) < oldest and r,
    )
    assert not at_bottom(app.state()), "scrolling up did not leave the bottom"

    app.action("auto-history-action", "('scroll-down', int64 0)")
    app.wait_for(
        "the view back at the bottom",
        lambda: (r := history_ids(app, 1005)) and at_bottom(r[0]) and r,
    )
    app.quit()
    app.assert_all_requests_supported()


def expect_corner(app, what, shown, unread=None, bottom=None):
    """Waits until the scroll-down button is shown or hidden (with `unread`
    on it, when given) and, when given, the view is at the bottom or not.
    Returns the state."""
    def ok(s):
        if "corner" not in s or "scroll" not in s:
            return None
        button, count, _ = corner(s)
        if button != shown or (unread is not None and count != unread):
            return None
        if bottom is not None and at_bottom(s) != bottom:
            return None
        return s
    return app.wait_for(what, lambda: ok(app.state()))


def test_scroll_down_button_follows_new_messages(app):
    """As in the official clients: a new message at the bottom is scrolled
    into view and read, and the button stays hidden; a new message while
    the view is above the bottom leaves the view where it is, and the
    button shows it as unread until it brings the view down to it."""
    app.wait_until_logged_in()
    app.open_chat(1005)
    expect_corner(app, "Erin's chat at the bottom", False, 0, bottom=True)

    app.action("auto-search", "'zzfirst'")
    app.wait_for(
        "the new message at the bottom, read",
        lambda: (r := history_ids(app, 1005)) and 301 in r[1] and at_bottom(r[0])
        and corner(r[0]) == (False, 0, 0)
        and {r[0]: r[2] for r in app.chat_rows()}.get("1005") == "0" and r,
    )

    app.action("auto-scroll", "0.5")
    expect_corner(app, "the button above the bottom", True, 0, bottom=False)
    app.action("auto-search", "'zzsecond'")
    state = expect_corner(app, "the new message counted on the button", True, 1, bottom=False)
    assert 302 in [i for i, _ in state["messages"]], "the new message is not loaded"

    app.action("auto-history-action", "('scroll-down', int64 0)")
    expect_corner(app, "the new message read at the bottom", False, 0, bottom=True)
    viewed = {i for r in app.requests("viewMessages") for i in r["request"]["message_ids"]}
    assert 302 in viewed, "the new message was not viewed"

    # Once more at the bottom, after the button brought the view there.
    app.action("auto-search", "'zzthird'")
    expect_corner(app, "the third message read at the bottom", False, 0, bottom=True)
    app.action("auto-scroll", "0.5")
    expect_corner(app, "the button above the bottom again", True, 0, bottom=False)
    app.quit()
    app.assert_all_requests_supported()


def test_scroll_down_button_after_switching_chats(app):
    """The button follows the open chat: away from the bottom in one chat,
    another read chat opens at the bottom without it, and the first one
    too, and scrolling up there shows it again."""
    app.wait_until_logged_in()
    app.open_chat(1005)
    expect_corner(app, "Erin's chat at the bottom", False, 0, bottom=True)
    app.action("auto-scroll", "0.5")
    expect_corner(app, "the button above the bottom", True, 0, bottom=False)

    app.open_chat(1002)
    app.wait_for(
        "Bob's chat without the button",
        lambda: (r := history_ids(app, 1002)) and 1 in r[1] and "corner" in r[0]
        and corner(r[0]) == (False, 0, 0) and r,
    )
    app.open_chat(1005)
    app.wait_for(
        "Erin's chat at the bottom again",
        lambda: (r := history_ids(app, 1005)) and 300 in r[1] and at_bottom(r[0])
        and corner(r[0]) == (False, 0, 0) and r,
    )
    app.action("auto-scroll", "0.5")
    expect_corner(app, "the button above the bottom of Erin's chat", True, 0, bottom=False)
    app.quit()
    app.assert_all_requests_supported()


def test_scroll_down_button_is_hidden_in_a_short_chat(app):
    """A chat whose messages fit in the view cannot be scrolled down, so the
    button is not shown, from the moment the chat is opened."""
    app.wait_until_logged_in()
    app.open_chat(1002)
    # Not even while the chat is loading: it would flash up on each opening.
    deadline = time.monotonic() + 3
    seen = []
    while time.monotonic() < deadline:
        s = app.state()
        if s.get("open-chat", [None])[0] == "1002" and "corner" in s:
            seen.append((corner(s), s.get("scroll")))
    assert seen and all(c == (False, 0, 0) for c, _ in seen), f"the button in a chat that fits: {seen}"
    assert float(seen[-1][1][1]) > 0, f"Bob's chat was not laid out: {seen[-1]}"
    app.quit()
    app.assert_all_requests_supported()


def test_scroll_down_button_is_shown_above_the_bottom(app):
    """In a read chat, the scroll-down button is shown whenever the view is
    not at the bottom, as in the official clients, also after the chat was
    opened at the bottom and the button was pressed there. Scrolling to the
    bottom used to leave a flag up when the view was already there, and the
    button then stayed hidden when the user scrolled up."""
    app.wait_until_logged_in()
    app.open_chat(1005)
    app.wait_for(
        "the history of Erin's chat at the bottom",
        lambda: (r := history_ids(app, 1005)) and r[1] and at_bottom(r[0]) and r,
    )
    for attempt in ("after opening", "after pressing the button at the bottom"):
        app.action("auto-scroll", "0.5")
        app.wait_for(
            f"the scroll-down button in the middle of the chat {attempt}",
            lambda: (s := app.state()) and not at_bottom(s) and "corner" in s
            and corner(s) == (True, 0, 0) and s,
        )
        app.action("auto-scroll", "1.0")
        app.wait_for(
            "no scroll-down button at the bottom",
            lambda: (s := app.state()) and at_bottom(s) and "corner" in s
            and corner(s)[0] is False and s,
        )
        app.action("auto-history-action", "('scroll-down', int64 0)")
        app.action("auto-history-action", "('scroll-down', int64 0)")
    app.quit()
    app.assert_all_requests_supported()


def test_jump_to_message_and_back_to_the_newest(app):
    """Jumping to an old message (as a reply does) loads the history around
    it; the scroll-down button then re-opens the history at the newest
    message, at the bottom."""
    app.wait_until_logged_in()
    app.open_chat(1005)
    app.wait_for(
        "the history of Erin's chat",
        lambda: (r := history_ids(app, 1005)) and 300 in r[1] and r,
    )

    app.action("auto-history-action", "('jump-to-message', int64 5)")
    app.wait_for(
        "the history anchored at message 5",
        lambda: (r := history_ids(app, 1005)) and r[0]["history"][1] == "5" and 5 in r[1] and r,
    )
    expect_corner(app, "the scroll-down button at the old message", True, 0)

    app.action("auto-history-action", "('scroll-down', int64 0)")
    state, ids = app.wait_for(
        "the history at the newest message",
        lambda: (r := history_ids(app, 1005)) and 300 in r[1] and at_bottom(r[0]) and r,
    )
    assert 5 not in ids, "the old messages are still loaded"
    # Re-opened at the newest message: no anchor
    assert state["history"] == ["true", "0"], state["history"]
    expect_corner(app, "no scroll-down button at the newest message", False, 0, bottom=True)
    app.action("auto-scroll", "0.5")
    expect_corner(app, "the scroll-down button above the newest message", True, 0, bottom=False)
    app.quit()
    app.assert_all_requests_supported()


def corner(state):
    """The corner buttons: (scroll-down shown, its unread count, the unread
    mentions of the mention button, 0 when it is hidden)."""
    shown, unread, mentions = state["corner"]
    return shown == "true", int(unread), int(mentions)


def test_scroll_down_reaches_the_newest_and_reads_the_chat(app):
    """In a chat opened at its unread messages, the scroll-down button
    shows the newest message at the bottom, which is then viewed, so the
    unread count of the button goes away.

    It used to re-open the history at the first unread message, where the
    view already was: the button seemed to do nothing, and the count
    stayed."""
    app.wait_until_logged_in()
    app.open_chat(1004)
    # 100 of 151 messages are unread: the history is anchored at the last
    # read message, 51.
    state, _ = app.wait_for(
        "the history of Dave's chat at the first unread message",
        lambda: (r := history_ids(app, 1004)) and 51 in r[1] and "corner" in r[0] and r,
    )
    assert state["history"] == ["false", "51"], state["history"]
    shown, unread, _ = corner(state)
    assert shown, "the scroll-down button is hidden away from the bottom"
    assert unread > 0, state["corner"]

    app.action("auto-history-action", "('scroll-down', int64 0)")
    state, ids = app.wait_for(
        "the newest message at the bottom",
        lambda: (r := history_ids(app, 1004)) and 151 in r[1] and at_bottom(r[0]) and r,
    )
    assert state["history"] == ["true", "0"], state["history"]

    state = app.wait_for(
        "the chat read, the scroll-down button gone",
        lambda: (s := app.state()) and corner(s) == (False, 0, 0) and s,
    )
    viewed = {i for r in app.requests("viewMessages") for i in r["request"]["message_ids"]}
    assert 151 in viewed, "the newest message was not viewed"
    rows = {r[0]: r[2] for r in app.chat_rows()}
    assert rows["1004"] == "0", rows
    # Read, the button is back without a count above the bottom.
    app.action("auto-scroll", "0.5")
    expect_corner(app, "the scroll-down button above the bottom of the read chat", True, 0, bottom=False)
    app.quit()
    app.assert_all_requests_supported()


def test_mention_button_goes_to_the_unread_mentions(app):
    """A chat with unread mentions shows the mention button with their
    number beside the scroll-down button. It goes to the oldest unread
    mention, which is then read, then to the next one, and is hidden when
    none is left."""
    app.wait_until_logged_in()
    app.open_chat(1006)
    state = app.wait_for(
        "Frank's chat at the bottom with two mentions",
        lambda: (r := history_ids(app, 1006)) and 151 in r[1] and at_bottom(r[0])
        and "corner" in r[0] and corner(r[0])[2] == 2 and r[0],
    )
    assert 10 not in [i for i, _ in state["messages"]], "the old mention is loaded"

    for mention, left in ((10, 1), (100, 0)):
        app.action("auto-history-action", "('scroll-to-mention', int64 0)")
        app.wait_for(
            f"the history at the mention {mention}",
            lambda: (r := history_ids(app, 1006)) and r[0]["history"][1] == str(mention)
            and mention in r[1] and r,
        )
        app.wait_for(
            f"{left} unread mentions left",
            lambda: (s := app.state()) and corner(s)[2] == left and s,
        )

    searches = app.requests("searchChatMessages")
    assert searches and all(
        r["request"]["filter"]["@type"] == "searchMessagesFilterUnreadMention"
        for r in searches
    ), searches
    app.quit()
    app.assert_all_requests_supported()


def test_search_finds_chats_contacts_and_public_chats(app):
    """The sidebar search asks TDLib for local and server chats, contacts
    and public chats, and lists them by section (c7e6d966).

    The public chats are new to the app: as TDLib does, the fake sends their
    updateUser, updateSupergroup and updateNewChat right before the reply
    that names them, and all of them are listed (the reply used to overtake
    the updates, and a found chat was then left out)."""
    app.wait_until_logged_in()
    app.wait_for("the chats", lambda: len(app.chat_rows()) == 2)
    app.action("auto-search", "'alice'")
    state = app.wait_for(
        "the search results",
        lambda: (s := app.state()) and "#Global" in s.get("search-results", []) and s,
    )
    results = state["search-results"]
    assert "Alice News" in results, results
    assert "Alice Channel" in results, results
    assert "Alice Example" in results, results
    assert "Bob Example" not in results, results
    # Alice's chat is found locally, so the server and contact searches do
    # not list her again; the public chat is in its own section.
    assert results.count("Alice Example") == 1, results
    assert "#Global" in results, results
    assert results.index("#Global") < results.index("Alice News"), results
    for request in ("searchChats", "searchChatsOnServer", "searchContacts", "searchPublicChats"):
        assert app.requests(request), f"{request} was not requested"
        assert app.requests(request)[0]["request"]["query"] == "alice"
    app.quit()
    app.assert_all_requests_supported()


def test_new_group_and_channel(app):
    """A group is created with the chosen contacts and a channel with its
    description, from the dialog of the main menu; each new chat is opened.
    A contact whose privacy settings do not allow it is not added, and the
    app does not fail on it."""
    app.wait_until_logged_in()
    app.wait_for("the chats", lambda: len(app.chat_rows()) == 3)

    app.action("auto-new-chat", "'group'")
    app.wait_for(
        "the contacts in the dialog",
        lambda: app.state().get("new-chat") == ["Group", "members", "true"],
    )
    assert app.requests("getContacts"), "the contacts were not fetched"
    app.action("auto-new-chat-create", "('  Team  ', '', [int64 1002, 1003])")
    state = app.wait_for(
        "the new group opened",
        lambda: (s := app.state()).get("open-chat", [None, None])[1] == "Team"
        and "new-chat" not in s
        and s,
    )
    # Carol's privacy settings keep her out, which the user is told.
    app.wait_for(
        "the toast about Carol",
        lambda: "Carol Example was not added" in "".join(app.state().get("toast", [])),
    )
    created = app.requests("createNewBasicGroupChat")
    assert len(created) == 1, created
    assert created[0]["request"]["title"] == "Team", created
    assert created[0]["request"]["user_ids"] == [1002, 1003], created
    assert any(r[1] == "Team" for r in app.chat_rows()), "the group is not in the chat list"

    app.action("auto-new-chat", "'channel'")
    app.wait_for(
        "the channel dialog",
        lambda: (app.state().get("new-chat") or [None])[:2] == ["Channel", "details"],
    )
    app.action("auto-new-chat-create", "('News', 'What is new', @ax [])")
    app.wait_for(
        "the new channel opened",
        lambda: app.state().get("open-chat", [None, None])[1] == "News",
    )
    created = app.requests("createNewSupergroupChat")
    assert len(created) == 1, created
    request = created[0]["request"]
    assert request["title"] == "News" and request["description"] == "What is new", request
    assert request["is_channel"] is True and request["is_forum"] is False, request

    app.quit()
    app.assert_all_requests_supported()


def test_register_a_new_account(app):
    """A new account is registered with the name typed in (c7e6d966)."""
    app.wait_for("the application on the bus", app._registered)
    app.wait_for(
        "the registration",
        lambda: app.state().get("client-state", [""])[0] == "ClientStateAuth",
    )
    app.action("auto-submit-registration", "('Ada', 'Lovelace')")
    app.wait_for(
        "the session",
        lambda: app.state().get("client-state", [""])[0] == "ClientStateSession",
    )
    request = app.requests("registerUser")[0]["request"]
    assert (request["first_name"], request["last_name"]) == ("Ada", "Lovelace"), request
    app.quit()
    app.assert_all_requests_supported()


def png_file(directory):
    """Writes a small PNG image and returns its path."""
    import struct
    import zlib

    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    width, height = 4, 3
    raw = b"".join(b"\x00" + b"\xff\x80\x00" * width for _ in range(height))
    png = (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(raw))
        + chunk(b"IEND", b"")
    )
    path = pathlib.Path(directory) / "picture.png"
    path.write_bytes(png)
    return path


def test_replies_photos_and_files_are_sent(app):
    """A reply is sent with the message it replies to, and photos and files
    are sent as photos and documents (c7e6d966, 1e1e3ad7)."""
    app.wait_until_logged_in()
    app.open_chat(1001)
    app.wait_for("Alice's messages", lambda: len(app.state()["messages"]) == 3)

    app.action("auto-history-action", "('reply', int64 1)")
    app.action("auto-send-text", "'Replying to you'")
    sent = app.wait_for("the reply", lambda: app.requests("sendMessage"))
    reply_to = sent[0]["request"].get("reply_to") or {}
    assert reply_to.get("message_id") == 1, sent[0]["request"]
    app.wait_for(
        "the reply preview",
        lambda: any("Hi, this is Alice" in r for r in app.state()["reply"]),
    )

    picture = png_file(app.out)
    app.action("auto-send-file", f"('{picture}', false)")
    photos = app.wait_for(
        "the photo",
        lambda: [r for r in app.requests("sendMessage")
                 if r["request"]["input_message_content"]["@type"] == "inputMessagePhoto"],
    )
    content = photos[0]["request"]["input_message_content"]
    assert content["photo"]["photo"]["path"] == str(picture), content
    assert (content["photo"]["width"], content["photo"]["height"]) == (4, 3), content

    app.action("auto-send-file", f"('{picture}', true)")
    documents = app.wait_for(
        "the file",
        lambda: [r for r in app.requests("sendMessage")
                 if r["request"]["input_message_content"]["@type"] == "inputMessageDocument"],
    )
    content = documents[0]["request"]["input_message_content"]
    assert content["document"]["document"]["path"] == str(picture), content
    app.wait_for(
        "the sent photo and file in the history",
        lambda: (texts := [t for _, t in app.state()["messages"]])
        and any("picture.png" in t for t in texts) and len(texts) >= 6,
    )
    app.quit()
    app.assert_all_requests_supported()


def test_quits_although_tdlib_hangs_at_exit(app):
    """The teardown of libtdjson can hang the exit of the process; the
    application ends it with _exit after its run, so it quits anyway, with
    its exit code (7679e134)."""
    app.wait_until_logged_in()
    app.wait_for("the chats", lambda: len(app.chat_rows()) == 1)
    app.quit()
    app.assert_all_requests_supported()


def selection(app):
    """The selection of the open chat: whether it is active, and its ids."""
    active, ids = app.state()["selection"]
    return active == "true", [int(i) for i in ids.split(",") if i]


def select(app, *ids):
    """Toggles the messages like a long press or a Ctrl+click does."""
    for id in ids:
        app.action("auto-history-action", f"('toggle-selection', int64 {id})")
    app.wait_for(
        f"messages {ids} selected",
        lambda: set(ids) <= set(selection(app)[1]),
    )


def open_selection_chat(app, chat_id, count):
    app.wait_until_logged_in()
    app.open_chat(chat_id)
    app.wait_for(
        f"the history of chat {chat_id}",
        lambda: len(app.state()["messages"]) == count,
    )


def test_selection_copy_and_reply(app):
    """Selecting messages switches the header and the bottom bar, copying
    puts one line per message on the clipboard, and a single selected message
    shows its text in a selectable text view."""
    open_selection_chat(app, 1001, 4)
    state = app.state()
    assert state["selection"] == ["false", ""], state["selection"]
    assert state["bottom-bar"] == ["composer"], state["bottom-bar"]

    select(app, 1, 2)
    state = app.state()
    assert state["selection"] == ["true", "1,2"], state["selection"]
    assert state["selection-title"] == ["2 selected"], state["selection-title"]
    assert state["bottom-bar"] == ["selection"], state["bottom-bar"]
    # Only a single selected message gets a text view
    assert state["selected-text-view"] == ["0"], state["selected-text-view"]

    # Copy: "[HH:MM] Sender: text", oldest first (the time depends on the
    # time zone)
    (app.out / "copied.txt").unlink(missing_ok=True)
    app.action("auto-copy-selected")
    copied = app.wait_for("copied.txt", lambda: (app.out / "copied.txt").exists() and app.artifact("copied.txt"))
    lines = copied.splitlines()
    assert len(lines) == 2, copied
    # The sender is the chat partner for an incoming and the user for an
    # outgoing message
    assert re.fullmatch(r"\[\d\d:\d\d\] Alice Example: Alice first", lines[0]), lines
    assert re.fullmatch(r"\[\d\d:\d\d\] Test User: Me second", lines[1]), lines
    app.wait_for("the selection to end", lambda: not selection(app)[0])
    assert app.state()["bottom-bar"] == ["composer"]

    # One selected message: its text is selectable
    select(app, 3)
    state = app.state()
    assert state["selection"] == ["true", "3"], state["selection"]
    assert state["selection-title"] == ["1 selected"], state["selection-title"]
    app.wait_for(
        "the text view of the selected message",
        lambda: app.state()["selected-text-view"] == ["1"],
    )

    # Cancel brings the composer back
    app.action("auto-history-action", "('cancel-selection', int64 0)")
    app.wait_for("the composer", lambda: app.state()["bottom-bar"] == ["composer"])
    assert selection(app) == (False, [])
    app.wait_for(
        "the text view to be gone",
        lambda: app.state()["selected-text-view"] == ["0"],
    )

    # Reply: one selected message becomes the reply target, and the
    # selection ends
    select(app, 3)
    app.action("auto-history-action", "('reply-selected', int64 0)")
    app.wait_for("the selection to end", lambda: not selection(app)[0])
    assert app.state()["bottom-bar"] == ["composer"]
    app.action("auto-send-text", "'Replying to the selection'")
    sent = app.wait_for("the reply", lambda: app.requests("sendMessage"))
    reply_to = sent[0]["request"].get("reply_to") or {}
    assert reply_to.get("message_id") == 3, sent[0]["request"]

    app.quit()
    app.assert_all_requests_supported()


def test_selection_delete(app):
    """Deleting the selection is one request; deleting for everyone is only
    offered if every selected message allows it."""
    open_selection_chat(app, 1001, 4)

    def delete_options():
        (app.out / "delete-options.txt").unlink(missing_ok=True)
        app.action("auto-delete-options")
        text = app.wait_for(
            "delete-options.txt",
            lambda: (app.out / "delete-options.txt").exists() and app.artifact("delete-options.txt"),
        )
        return dict(line.split("\t") for line in text.splitlines())

    # One message that can't be deleted for everyone forbids it for all
    select(app, 2, 3)
    assert delete_options() == {"me": "true", "everyone": "false"}
    app.action("auto-history-action", "('cancel-selection', int64 0)")
    app.wait_for("the selection to end", lambda: not selection(app)[0])

    select(app, 1, 3)
    assert delete_options() == {"me": "true", "everyone": "true"}
    app.action("auto-delete-selected", "boolean true")
    app.wait_for(
        "the messages to be deleted",
        lambda: sorted(id for id, _ in app.state()["messages"]) == [2, 4],
    )
    request = app.requests("deleteMessages")[0]["request"]
    assert request["message_ids"] == [1, 3], request
    assert request["revoke"] is True, request
    assert request["chat_id"] == 1001, request
    assert not selection(app)[0]

    # Message 2 is not deletable for everyone
    select(app, 2)
    assert delete_options() == {"me": "true", "everyone": "false"}
    app.action("auto-delete-selected", "boolean false")
    app.wait_for(
        "the message to be deleted",
        lambda: sorted(id for id, _ in app.state()["messages"]) == [4],
    )
    request = app.requests("deleteMessages")[1]["request"]
    assert request["message_ids"] == [2], request
    assert request["revoke"] is False, request

    app.quit()
    app.assert_all_requests_supported()


def test_selection_forward(app):
    """Forwarding sends one forwardMessages request to the picked chat with
    the selected messages, and ends the selection."""
    open_selection_chat(app, 1001, 4)
    select(app, 1, 4)
    app.action("auto-forward-selected", "int64 1002")
    requests = app.wait_for("forwardMessages", lambda: app.requests("forwardMessages"))
    request = requests[0]["request"]
    assert request["chat_id"] == 1002, request
    assert request["from_chat_id"] == 1001, request
    assert request["message_ids"] == [1, 4], request
    assert request["send_copy"] is False, request
    app.wait_for("the selection to end", lambda: not selection(app)[0])

    # The forwarded messages arrive in the target chat
    app.open_chat(1002)
    app.wait_for(
        "the forwarded messages in Bob's chat",
        lambda: len(app.state()["messages"]) == 3,
    )
    texts = [text for _, text in sorted(app.state()["messages"])]
    assert texts[-2:] == ["Alice first", "Me fourth"], texts
    assert not selection(app)[0]

    app.quit()
    app.assert_all_requests_supported()


def test_forum_is_split_into_topics(app):
    app.wait_until_logged_in()
    app.open_chat(-1001370)

    # A forum shows its topics instead of the messages of all of them.
    state = app.wait_for(
        "the topics of the forum",
        lambda: (s := app.state()).get("content-page") == ["topics"]
        and s,
    )
    topics = app.wait_for("the topic list", lambda: topic_rows(app) or None)
    # The pinned topic first, then the topics with the newest messages.
    assert [t[1] for t in topics] == [
        "Announcements",
        "Bug Reports",
        "Off-topic",
        "General",
    ], topics
    assert not app.requests("getChatHistory"), "the messages of the whole forum were loaded"
    assert app.requests("getForumTopics"), "the topics were not requested"
    # The topic in which the user was mentioned is marked, and a topic with
    # a custom emoji as its icon shows it.
    rows = {t[1]: t for t in topics}
    assert rows["Bug Reports"][3] == "1", topics
    assert rows["Off-topic"][4] == "1370004", topics
    assert all(rows[name][4] == "0" for name in ("General", "Bug Reports")), topics
    app.wait_for(
        "the custom emoji of the topic icon",
        lambda: any(
            1370004 in [int(i) for i in r["request"]["custom_emoji_ids"]]
            for r in app.requests("getCustomEmojiStickers")
        ),
    )
    time.sleep(0.5)  # The crossfade from the spinner to the list.
    app.screenshot("forum-topics")

    app.action("auto-open-topic", "int32 3")
    state = app.wait_for(
        "the messages of the topic",
        lambda: (s := app.state()).get("open-topic", [None])[0] == "3"
        and [m[0] for m in s["messages"]] == [5, 3]
        and s,
    )
    assert state["content-page"] == ["history"], state
    history = app.requests("getForumTopicHistory")
    assert history and all(h["request"]["forum_topic_id"] == 3 for h in history), history
    app.screenshot("forum-topic")

    # The other topics are beside the messages: on the left with their names
    # when there is room, as icons at the top on a phone.
    def topics_bar(expected):
        return app.wait_for(
            f"the topics bar {expected}",
            lambda: (s := app.state()).get("topics-bar") == expected and s,
        )

    app.action("auto-window-size", "(1280, 800)")
    topics_bar(["left", "true"])
    time.sleep(0.5)
    app.screenshot("forum-topic-wide")
    app.action("auto-window-size", "(360, 720)")
    topics_bar(["top", "false"])
    time.sleep(0.5)
    app.screenshot("forum-topic-phone")

    # Or where the preferences say.
    app.action("auto-window-size", "(1280, 800)")
    app.action("auto-set-string", "('forum-topics-position', 'top')")
    topics_bar(["top", "true"])
    time.sleep(0.5)
    app.screenshot("forum-topic-wide-top")
    app.action("auto-set-string", "('forum-topics-position', 'hidden')")
    topics_bar(None)
    app.action("auto-set-string", "('forum-topics-position', 'auto')")
    topics_bar(["left", "true"])

    app.action("auto-send-text", "'Thanks for the fix'")
    app.wait_for(
        "the sent message in the topic",
        lambda: any(text == "Thanks for the fix" for _, text in app.state()["messages"]),
    )
    sent = app.requests("sendMessage")
    assert len(sent) == 1, sent
    assert sent[0]["request"]["topic_id"] == {
        "@type": "messageTopicForum",
        "forum_topic_id": 3,
    }, sent[0]["request"]

    # Back to the topic list, and into the General topic.
    app.action("auto-back")
    app.wait_for(
        "the topic list again",
        lambda: (s := app.state()).get("content-page") == ["topics"] and "open-topic" not in s,
    )
    app.action("auto-open-topic", "int32 1")
    app.wait_for(
        "the messages of the General topic",
        lambda: (s := app.state()).get("open-topic", [None])[0] == "1"
        and [m[0] for m in s["messages"]] == [1],
    )

    # A private chat still shows its messages directly.
    app.open_chat(1002)
    app.wait_for(
        "the history of Bob's chat",
        lambda: (s := app.state()).get("open-chat", [None])[0] == "1002"
        and s.get("content-page") == ["history"]
        and [m[0] for m in s["messages"]] == [1],
    )

    app.quit()
    app.assert_all_requests_supported()


def test_reading_a_topic_resets_its_unread_count(app):
    """The messages viewed in a forum topic are read in the topic, as in the
    official clients: its unread count in the topic list and in the corner
    goes to 0 and stays there when the history is scrolled back. They used
    to be reported without the topic as the source, and TDLib then reads
    the history of the whole chat and leaves the topic unread."""
    app.wait_until_logged_in()
    app.open_chat(-1001370)
    topics = app.wait_for("the topic list", lambda: topic_rows(app) or None)
    assert ["3", "Bug Reports", "1", "1", "0"] in topics, topics

    app.action("auto-open-topic", "int32 3")
    app.wait_for(
        "the topic read",
        lambda: (s := app.state()).get("open-topic", [None])[0] == "3"
        and "corner" in s and corner(s)[1] == 0 and s,
    )
    views = [
        r["request"] for r in app.requests("viewMessages")
        if r["request"]["chat_id"] == -1001370
    ]
    assert views and all(
        v["source"] and v["source"]["@type"] == "messageSourceForumTopicHistory"
        for v in views
    ), views
    app.wait_for(
        "the topic without unread messages and mentions in the list",
        lambda: ["3", "Bug Reports", "0", "0", "0"] in topic_rows(app),
    )
    app.quit()
    app.assert_all_requests_supported()


def topic_rows(app):
    """The topics of the open forum (id, name, unread, unread mentions, custom
    emoji of the icon), from state.txt."""
    path = app.out / "state.txt"
    path.unlink(missing_ok=True)
    app.action("auto-state")
    text = app.wait_for("state.txt", lambda: path.exists() and path.read_text(), 5)
    return [l.split("\t")[1:] for l in text.splitlines() if l.startswith("topic\t")]


def test_profile_shared_media_jumps_to_the_message(app):
    """The profile lists the shared media, files, links and voice messages of
    the chat in tabs, also at the width of a phone, and activating one shows
    it in the chat history."""
    app.wait_until_logged_in()
    app.open_chat(1006)
    app.wait_for(
        "the history of Frank's chat",
        lambda: (r := history_ids(app, 1006)) and 133 in r[1] and r,
    )

    app.action("auto-history-action", "('view-info', int64 0)")
    filters = app.wait_for(
        "the shared media searches",
        lambda: (
            f := {r["request"]["filter"]["@type"] for r in app.requests("searchChatMessages")}
        ) >= {
            "searchMessagesFilterPhotoAndVideo",
            "searchMessagesFilterDocument",
            "searchMessagesFilterUrl",
            "searchMessagesFilterVoiceNote",
            "searchMessagesFilterAudio",
        } and f,
    )
    assert filters, filters
    # Let the tiles download their thumbnails before the screenshots.
    time.sleep(1)
    app.screenshot("profile-desktop")

    # The newest photo is message 132.
    app.action("auto-info-activate", "('media', 0)")
    app.wait_for(
        "the history anchored at the photo",
        lambda: (r := history_ids(app, 1006)) and r[0]["history"][1] == "132" and 132 in r[1] and r,
    )

    # On a phone: the chat, then its profile, as a bottom sheet.
    app.action("auto-window-size", "(360, 720)")
    time.sleep(1)
    app.open_chat(1006)
    time.sleep(1)
    app.action("auto-history-action", "('view-info', int64 0)")
    time.sleep(1.5)
    app.screenshot("profile-phone")
    # Index -1 only shows the tab.
    app.action("auto-info-activate", "('files', -1)")
    time.sleep(0.5)
    app.screenshot("profile-phone-files")

    # The newest file is the slides, message 127.
    app.action("auto-info-activate", "('files', 0)")
    app.wait_for(
        "the history anchored at the file",
        lambda: (r := history_ids(app, 1006)) and r[0]["history"][1] == "127" and 127 in r[1] and r,
    )
    time.sleep(1)
    app.screenshot("profile-phone-jumped")
    # The file is in view, not pushed out by the photos below it.
    state = app.state()
    assert not at_bottom(state), f"the history is at the bottom: {state['scroll']}"
    app.quit()
    app.assert_all_requests_supported()


def edit_history(app, message_id):
    """The (text, time) of the versions that the edit history dialog of a
    shown message lists."""
    path = app.out / "edit-history.txt"
    path.unlink(missing_ok=True)
    app.action("auto-edit-history", f"int64 {message_id}")
    text = app.wait_for("edit-history.txt", lambda: path.exists() and path.read_text(), 10)
    return [tuple(line.split("\t", 1)) for line in text.splitlines()]


def open_archive_chat(app, count):
    app.wait_until_logged_in()
    # The setting lives in memory (GSETTINGS_BACKEND=memory), so it is set
    # again after every start, before the history is loaded.
    app.action("auto-set-boolean", "('keep-deleted-messages', true)")
    app.open_chat(1001)
    return app.wait_for(
        "the history of Alice's chat",
        lambda: (s := app.state()).get("open-chat", [None])[0] == "1001"
        and len(s["messages"]) >= count
        and s,
    )


def test_deleted_and_edited_messages_are_kept(app):
    """With keep-deleted-messages on, a message deleted by the other side
    stays in the chat, marked as deleted, an edited one keeps its earlier
    version, and both survive a restart; what the user deletes is gone."""
    open_archive_chat(app, 3)

    # Alice edits her first message.
    app.action("auto-send-text", "'edit please'")
    state = app.wait_for(
        "the edit of message 1",
        lambda: (s := app.state())["archive"].get(1, ("", ""))[1] == "edited" and s,
    )
    assert (1, "Alice first, edited") in state["messages"], state["messages"]

    # Alice deletes her third message: it stays, marked as deleted.
    app.action("auto-send-text", "'delete please'")
    state = app.wait_for(
        "message 3 marked as deleted",
        lambda: (s := app.state())["archive"].get(3, ("", ""))[0] == "deleted" and s,
    )
    assert (3, "Alice third") in state["messages"], state["messages"]
    assert state["deleted-rows"] == ["1"], state.get("deleted-rows")
    assert app.requests("deleteMessages") == [], "the app deleted something itself"
    # Before the edit history dialog, which would still fade out in it
    app.screenshot("deleted-and-edited")

    versions = app.wait_for(
        "both versions in the edit history",
        lambda: (v := edit_history(app, 1)) and len(v) == 2 and v,
    )
    assert [text for text, _ in versions] == ["Alice first", "Alice first, edited"], versions
    assert versions[1][1].startswith("Current version"), versions

    # What the user deletes is removed, as without the archive.
    select(app, 2)
    app.action("auto-delete-selected", "false")
    app.wait_for(
        "message 2 removed",
        lambda: 2 not in [id_ for id_, _ in app.state()["messages"]],
    )
    assert app.requests("deleteMessages")[0]["request"]["message_ids"] == [2]

    # After a restart, the server has neither message 2 nor 3; the archive
    # still shows 3 as deleted, and the earlier version of 1.
    app.quit()
    app.restart(SCENARIOS / "archive-after-restart.json")
    state = open_archive_chat(app, 2)
    ids = [id_ for id_, _ in state["messages"]]
    assert 3 in ids and 2 not in ids, state["messages"]
    assert state["archive"][3][0] == "deleted", state["archive"]
    assert state["archive"][1] == ("-", "edited"), state["archive"]
    app.screenshot("after-restart")
    versions = edit_history(app, 1)
    assert [text for text, _ in versions] == ["Alice first", "Alice first, edited"], versions

    app.quit()
    app.assert_all_requests_supported()


def test_auto_delete_notice_above_the_composer(app):
    app.wait_until_logged_in()
    app.wait_for("both chats", lambda: (r := app.chat_rows()) and len(r) == 2 and r)

    app.open_chat(1001)
    state = app.wait_for(
        "the auto-delete notice in Alice's chat",
        lambda: (s := app.state()).get("open-chat", [None])[0] == "1001"
        and len(s["messages"]) == 2
        and s.get("auto-delete-notice")
        and s,
    )
    assert state["auto-delete-notice"] == [
        "New messages are deleted automatically after 1 day"
    ], state["auto-delete-notice"]
    app.screenshot("auto-delete")

    # Bob's chat keeps its messages, so it has no notice.
    app.open_chat(1002)
    state = app.wait_for(
        "Bob's chat",
        lambda: (s := app.state()).get("open-chat", [None])[0] == "1002" and s,
    )
    assert "auto-delete-notice" not in state, state["auto-delete-notice"]


TESTS = [
    ("chat-list-open-and-send", "two-chats.json", test_chat_list_open_and_send),
    ("composer-grows-with-the-text", "two-chats.json", test_composer_grows_with_the_text),
    ("composer-menu-on-long-press", "two-chats.json", test_composer_menu_on_long_press),
    ("login-with-phone-number", "login.json", test_login_with_phone_number),
    ("survives-failing-view-messages", "view-messages-fails.json", test_survives_failing_view_messages),
    ("survives-failing-open-and-close-chat", "open-chat-fails.json", test_survives_failing_open_and_close_chat),
    ("survives-failing-get-me", "get-me-fails.json", test_survives_failing_get_me),
    ("survives-unsupported-auth-state", "email-login.json", test_survives_unsupported_auth_state),
    ("media-replies-reactions-and-permissions", "rich-chat.json", test_media_replies_reactions_and_permissions),
    ("photos-download-on-click-without-auto-download", "rich-chat.json", test_photos_download_on_click_without_auto_download),
    ("gifs-play-and-pause-on-click", "animation.json", test_gifs_play_and_pause_on_click),
    ("animated-emoji-have-skin-tones", "animated-emoji.json", test_animated_emoji_have_skin_tones),
    ("runs-in-the-background", "two-chats.json", test_runs_in_the_background),
    ("sending-reveals-the-message", "long-chat.json", test_sending_reveals_the_message),
    ("long-chat-opens-at-the-bottom", "long-read-chat.json", test_long_chat_opens_at_the_bottom),
    ("scrolling-loads-older-messages", "long-read-chat.json", test_scrolling_loads_older_messages),
    ("scroll-down-button-is-shown-above-the-bottom", "long-read-chat.json", test_scroll_down_button_is_shown_above_the_bottom),
    ("scroll-down-button-follows-new-messages", "scroll-button.json", test_scroll_down_button_follows_new_messages),
    ("scroll-down-button-after-switching-chats", "scroll-button.json", test_scroll_down_button_after_switching_chats),
    ("scroll-down-button-is-hidden-in-a-short-chat", "two-chats.json", test_scroll_down_button_is_hidden_in_a_short_chat),
    ("jump-to-message-and-back-to-the-newest", "long-read-chat.json", test_jump_to_message_and_back_to_the_newest),
    ("scroll-down-reaches-the-newest-and-reads-the-chat", "long-chat.json", test_scroll_down_reaches_the_newest_and_reads_the_chat),
    ("mention-button-goes-to-the-unread-mentions", "mentions.json", test_mention_button_goes_to_the_unread_mentions),
    ("search-finds-chats-contacts-and-public-chats", "search.json", test_search_finds_chats_contacts_and_public_chats),
    ("new-group-and-channel", "new-chats.json", test_new_group_and_channel),
    ("register-a-new-account", "registration.json", test_register_a_new_account),
    ("replies-photos-and-files-are-sent", "two-chats.json", test_replies_photos_and_files_are_sent),
    ("quits-although-tdlib-hangs-at-exit", "hang-at-exit.json", test_quits_although_tdlib_hangs_at_exit),
    ("selection-copy-and-reply", "selection.json", test_selection_copy_and_reply),
    ("selection-delete", "selection.json", test_selection_delete),
    ("selection-forward", "selection.json", test_selection_forward),
    ("profile-shared-media-jumps-to-the-message", "shared-media.json", test_profile_shared_media_jumps_to_the_message),
    ("forum-is-split-into-topics", "forum.json", test_forum_is_split_into_topics),
    ("reading-a-topic-resets-its-unread-count", "forum.json", test_reading_a_topic_resets_its_unread_count),
    ("deleted-and-edited-messages-are-kept", "archive.json", test_deleted_and_edited_messages_are_kept),
    ("auto-delete-notice-above-the-composer", "auto-delete.json", test_auto_delete_notice_above_the_composer),
]


def linked_tdlib_version(app):
    """The version in the libtdjson.so.<version> the binary needs, if found."""
    try:
        dynamic = subprocess.run(["readelf", "-d", app], capture_output=True, text=True).stdout
    except OSError:
        return None
    match = re.search(r"\[libtdjson\.so\.([0-9.]+)\]", dynamic)
    return match.group(1) if match else None


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--app", required=True, help="the Devel paper-plane binary")
    parser.add_argument("--fake-lib", required=True, help="the fake libtdjson.so")
    parser.add_argument("--tdlib-version", help="the TDLib the app links (default: from the binary, else 1.8.65)")
    parser.add_argument("--artifacts", help="keep profiles, logs and screenshots here")
    parser.add_argument("-k", help="only run tests whose name contains this")
    args = parser.parse_args()
    if not args.tdlib_version:
        args.tdlib_version = linked_tdlib_version(args.app) or "1.8.65"

    failed = []
    for name, scenario, test in TESTS:
        if args.k and args.k not in name:
            continue
        print(f"=== {name}", flush=True)
        app = App(args, SCENARIOS / scenario, name)
        error = None
        try:
            test(app)
        except (Failure, AssertionError) as e:
            error = e or "assertion failed"
        except Exception as e:  # noqa: BLE001 - a broken expectation fails the test
            error = f"{type(e).__name__}: {e}"
        diagnostics = app.diagnostics() if error else ""
        log = app.close(args.artifacts)
        panics = [l for l in log.splitlines() if "panicked" in l]
        if panics and not error:
            error = f"the application panicked: {panics[0]}"
        problems = [l for l in log.splitlines() if GLIB_PROBLEMS.search(l)]
        if problems and not error:
            error = f"the application logged a GLib problem: {problems[0]}"
        if error:
            failed.append(name)
            print(f"FAIL {name}: {error}")
            if diagnostics:
                print(diagnostics)
            print("--- application log (tail)")
            print("\n".join(log.splitlines()[-40:]))
        else:
            print(f"ok   {name}")

    total = sum(1 for n, _, _ in TESTS if not args.k or args.k in n)
    print(f"\n{total - len(failed)} passed, {len(failed)} failed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
