import errno
import unittest
from types import SimpleNamespace
from unittest.mock import patch

import pyte

from sshift.cli import relay
from sshift.prediction import make_view
from test_prediction import COLS, ROWS, redraw

BEGIN, END = b"\033[?2026h", b"\033[?2026l"
TITLE = b"\033]0;session\007"
ACK = BEGIN + b"\033[?25l\033[4;4H" + "한".encode() + b"\033[4;6H\033[?25h" + END


class CodexFrames(unittest.TestCase):
    def setUp(self):
        self.view = make_view("codex", "auto", ROWS, COLS)
        self.screen = pyte.Screen(COLS, ROWS)
        self.feed = pyte.ByteStream(self.screen).feed
        self.feed(self.view.screen(redraw("codex", "a"), COLS))
        self.feed(self.view.key("한".encode(), COLS))

    def assert_preview(self):
        self.assertEqual(self.screen.display[3].rstrip(), "› a한")
        self.assertEqual((self.screen.cursor.y, self.screen.cursor.x), (3, 5))

    def test_split_title_and_redraw_preserve_preview(self):
        for byte in TITLE + ACK:
            self.feed(self.view.screen(bytes([byte]), COLS))
            self.assert_preview()
        self.feed(self.view.clear())
        self.assert_preview()

    def test_partial_redraw_abort_forwards_pending_output(self):
        data = BEGIN + b"\033[4;"
        output = self.view.screen(data, COLS) + self.view.clear()
        self.assertTrue(output.endswith(data))
        self.assertEqual(output.count(data), 1)
        self.feed(output + b"4H" + END)
        self.assertEqual(self.screen.display[3].rstrip(), "› a")

    def test_relay_flushes_incomplete_frame_on_disconnect(self):
        args = SimpleNamespace(agent="codex", lang="auto")
        partial = BEGIN + b"\033[4;"
        for end in (b"", OSError(errno.EIO, "closed")):
            received = [redraw("codex", "a"), b"b", partial, end]
            events = [
                ([3], [], []),
                ([0], [1], []),
                ([3], [1], []),
                ([3], [], []),
                ([], [1], []),
            ]
            output = bytearray()

            def write(fd, chunk, output=output):
                if fd == 1:
                    output.extend(chunk)
                return len(chunk)

            with (
                patch("termios.tcgetwinsize", return_value=(ROWS, COLS)),
                patch("select.select", side_effect=events),
                patch("os.read", side_effect=received),
                patch("os.write", side_effect=write),
            ):
                relay(3, 4, args)
            self.assertTrue(output.endswith(partial))
            self.assertEqual(output.count(partial), 1)
