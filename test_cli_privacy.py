import os
import signal
import sys
import unittest
from contextlib import redirect_stderr
from io import StringIO
from unittest.mock import patch

from sshift import cli
from test_prediction import COLS, ROWS, redraw


class ManualPrivacy(unittest.TestCase):
    def setUp(self):
        self.stderr = StringIO()

    def test_no_predict_replaces_wrapper_with_target(self):
        for args in (["example", "--", "codex"], ["--local", "agy"]):
            _, argv = cli.command(args)
            with (
                patch.object(sys, "argv", ["sshift", "--no-predict", *args]),
                patch("os.execvp", side_effect=SystemExit(0)) as execute,
                patch("os.forkpty") as fork,
                self.assertRaises(SystemExit) as result,
            ):
                cli.main()
            self.assertEqual(result.exception.code, 0)
            execute.assert_called_once_with(argv[0], argv)
            fork.assert_not_called()

    def test_default_does_not_start_preview_relay(self):
        for argv in (["host", "--", "codex"], ["--local", "claude"], ["--local", "agy"]):
            with (
                patch.object(sys, "argv", ["sshift", *argv]),
                patch("os.execvp", side_effect=SystemExit(0)) as execute,
                patch("os.forkpty") as fork,
                self.assertRaises(SystemExit),
            ):
                cli.main()
            execute.assert_called_once()
            fork.assert_not_called()
        with redirect_stderr(self.stderr):
            for flags in (["--predict", "--no-predict"], ["--show-pid"]):
                with self.assertRaises(SystemExit):
                    cli.command([*flags, "--local", "codex"])

    def test_signal_handler_installed_before_pid_is_shown(self):
        original = signal.getsignal(signal.SIGUSR1)

        def interrupt():
            self.assertEqual(self.stderr.getvalue(), f"sshift pid={os.getpid()}\n")
            self.assertNotEqual(signal.getsignal(signal.SIGUSR1), signal.SIG_DFL)
            os.kill(os.getpid(), signal.SIGUSR1)
            raise RuntimeError("mock fork")

        try:
            with (
                patch.object(sys, "argv", ["sshift", "--predict", "--show-pid", "--local", "codex"]),
                redirect_stderr(self.stderr),
                patch("os.isatty", return_value=True),
                patch("termios.tcgetattr"),
                patch("termios.tcgetwinsize", return_value=(ROWS, COLS)),
                patch("os.forkpty", side_effect=interrupt),
                self.assertRaisesRegex(RuntimeError, "mock fork"),
            ):
                cli.main()
        finally:
            signal.signal(signal.SIGUSR1, original)

    def test_disable_during_input_survives_resize(self):
        args, _ = cli.command(["--predict", "--show-pid", "--local", "codex"])
        events = iter(
            [
                ([3], [], []),
                ([0], [1], []),
                ([4, 3, 0], [1], []),
                ([4, 3, 0], [1], []),
                ([3], [1], []),
            ]
        )
        prompt = redraw("codex", "a")
        received = [
            prompt,
            b"b",
            bytes([signal.SIGUSR1]),
            prompt,
            b"~",
            bytes([signal.SIGWINCH]),
            prompt,
            "힣".encode(),
            b"",
        ]
        output = {1: bytearray(), 3: bytearray()}

        def ready(*_):
            event = next(events)
            if 4 in event[0]:
                args.no_predict = True
            return event

        def write(fd, data):
            output[fd].extend(data)
            return len(data)

        with (
            redirect_stderr(self.stderr),
            patch("termios.tcgetwinsize", return_value=(ROWS, COLS)),
            patch("termios.tcsetwinsize"),
            patch("select.select", side_effect=ready),
            patch("os.read", side_effect=received),
            patch("os.write", side_effect=write),
        ):
            cli.relay(3, 4, args)

        self.assertEqual(output[3], "b~힣".encode())
        self.assertNotIn(b"~", output[1])
        self.assertNotIn("힣".encode(), output[1])
        self.assertIn(b"b", output[1])
        self.assertIn(b"\033[1X", output[1])
        self.assertEqual(output[1].count(prompt), 3)
        self.assertEqual(self.stderr.getvalue(), "sshift prediction off\n")
