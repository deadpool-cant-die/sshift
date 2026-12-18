"""Synthetic terminal replay. No agent process or user session required."""

import unittest
from contextlib import redirect_stderr
from io import StringIO
from itertools import product

import pyte

from sshift.cli import command
from sshift.languages import width
from sshift.prediction import make_view

ROWS, COLS = 10, 80
PLACEHOLDER = "Ask Codex to do anything"
AGENTS = ("codex", "claude")


def redraw(agent, text=""):
    if agent == "codex":
        body = "\033[6;1H  GPT-example\033[4;1H› " + (text or PLACEHOLDER)
    else:
        bar = "─" * 60
        body = "\033[3;1H" + bar + "\033[5;1H" + bar + "\033[6;1H? for shortcuts\033[4;1H❯\xa0" + text
    return (
        "\033[?2026h\033[?25l\033[2J"
        + body
        + f"\033[4;{3 + width(text)}H\033[?25h\033[?2026l"
    ).encode()


class Replay(unittest.TestCase):
    def assert_screen(self, screen, agent, text):
        expected = pyte.Screen(COLS, ROWS)
        pyte.ByteStream(expected).feed(redraw(agent, text))
        self.assertEqual(screen.display, expected.display)
        self.assertEqual((screen.cursor.y, screen.cursor.x), (3, 2 + width(text)))

    def test_prediction_and_acknowledgment(self):
        for agent, lang in product(AGENTS, ("auto", "ko", "en")):
            screen = pyte.Screen(COLS, ROWS)
            stream = pyte.ByteStream(screen)
            view = make_view(agent, lang, ROWS, COLS)
            stream.feed(view.screen(redraw(agent), COLS))
            text = ""
            keys = "abc" if lang == "en" else "a한bㄱㅏ"
            for key in keys + "\x7f" * len(keys):
                text = text[:-1] if key == "\x7f" else text + key
                stream.feed(view.key(key.encode(), COLS))
                self.assert_screen(screen, agent, text)
                stream.feed(view.screen(redraw(agent, text), COLS))
                self.assert_screen(screen, agent, text)

    def test_burst_and_correction(self):
        for agent in AGENTS:
            view = make_view(agent, "auto", ROWS, COLS)
            screen = pyte.Screen(COLS, ROWS)
            stream = pyte.ByteStream(screen)
            stream.feed(view.screen(redraw(agent), COLS))
            for k in "a한b":
                stream.feed(view.key(k.encode(), COLS))
            self.assert_screen(screen, agent, "a한b")
            stream.feed(view.screen(redraw(agent, "a한"), COLS))
            self.assert_screen(screen, agent, "a한b")
            stream.feed(view.screen(redraw(agent, "other"), COLS))
            self.assert_screen(screen, agent, "other")
            stream.feed(view.key(b"\x7f", COLS))
            stream.feed(view.clear())
            self.assert_screen(screen, agent, "other")

    def test_unknown_and_partial_contexts(self):
        for agent in AGENTS:
            for raw in [
                b"password: ",
                redraw(agent) + b"\033[?25l",
                redraw(agent) + b"\033[",
                redraw(agent) + b"\033[?2026h",
                redraw(agent) + b"\xea",
                redraw(agent, "abcd") + b"\033[4G",
                redraw(agent, "a" * 76),
            ]:
                view = make_view(agent, "auto", ROWS, COLS)
                self.assertEqual(view.screen(raw, COLS), raw)
                self.assertEqual(view.key(b"x", COLS), b"")
            for lang, key in [
                ("en", "한"),
                ("auto", "ᄀ"),
                ("ko", "🙂"),
                ("auto", "\033[200~paste\033[201~"),
            ]:
                view = make_view(agent, lang, ROWS, COLS)
                view.screen(redraw(agent), COLS)
                self.assertEqual(view.key(key.encode(), COLS), b"")

    def test_ssh_command(self):
        self.assertEqual(command(["--local", "--", "claude"])[1], ["claude"])
        self.assertEqual(
            command(["example", "--", "codex"])[1][-3:], ["--", "example", "codex"]
        )
        with redirect_stderr(StringIO()):
            for args in [
                ["--", "-oProxyCommand=foo", "agy"],
                ["host", "--", "bash"],
                ["--local", "host", "agy"],
            ]:
                with self.assertRaises(SystemExit):
                    command(args)
