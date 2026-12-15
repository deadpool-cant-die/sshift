import unittest

import pyte

from sshift import agy
from sshift.prediction import make_view


def prompt(hint="", row=3):
    line = "─" * 70
    return (
        f"\033[?25l\033[{row};1H\033[90m{line}\033[m\r\n"
        f"\033[94m>\033[m \033[90m{hint}\033[m\r\n"
        f"\033[90m{line}\033[m\r\n\033[90m? for shortcuts"
        "\r\033[m\033[2A\033[2C\033[?25h"
    ).encode()


class AgYReplay(unittest.TestCase):
    def test_direct_edit_and_ack(self):
        for hint in ("", "Auto mode: edits & safe commands auto-approved"):
            view = make_view("agy", "auto", 20, 80)
            screen = pyte.Screen(80, 20)
            stream = pyte.ByteStream(screen)
            for byte in prompt(hint):
                stream.feed(view.screen(bytes([byte]), 80))
            for key, reply, line, col in [
                ("a", "a\033[K", "> a", 3),
                ("한", "\033[?7l\033[K한\033[?7h\033[6G", "> a한", 5),
                ("\x7f", "\x08\x08\033[K", "> a", 3),
            ]:
                stream.feed(view.key(key.encode(), 80))
                self.assertEqual((screen.display[3].rstrip(), screen.cursor.x), (line, col))
                stream.feed(view.screen(f"\033[?25l{reply}\033[?25h".encode(), 80))
                self.assertEqual((screen.display[3].rstrip(), screen.cursor.x), (line, col))

    def test_direct_split_ack(self):
        view = make_view("agy", "auto", 20, 80)
        screen = pyte.Screen(80, 20)
        stream = pyte.ByteStream(screen)
        stream.feed(view.screen(prompt(), 80))
        stream.feed(view.key("한".encode(), 80))
        frame = "\033[?25l\033[?7l\033[K한\033[?7h\033[5G\033[?25h".encode()
        for byte in frame:
            stream.feed(view.screen(bytes([byte]), 80))
            self.assertEqual((screen.display[3].rstrip(), screen.cursor.x), ("> 한", 4))
            self.assertFalse(screen.cursor.hidden)
        self.assertFalse(view.pending)

    def test_unsupported_context(self):
        for data, lang, key in [
            (prompt("Select login method"), "auto", b"a"),
            (prompt().replace(b"94m", b"90m"), "auto", b"a"),
            (prompt() + b"\033[?25l", "auto", b"a"),
            (prompt(), "en", "한".encode()),
        ]:
            view = make_view("agy", lang, 20, 80)
            view.screen(data, 80)
            self.assertEqual(view.key(key, 80), b"")

    def test_synchronized_append(self):
        view = make_view("agy", "auto", 20, 80)
        data = agy.BEGIN + prompt() + agy.END
        view.screen(data, 80)
        self.assertEqual(view.key(b"a", 80), b"\033[Ka")
        self.assertEqual(view.screen(agy.BEGIN + b"a" + agy.END, 80), b"")
