import json
import unittest
from pathlib import Path

from sshift.agy import BEGIN, END
from sshift.prediction import make_view
from test_agy import prompt
from test_prediction import COLS, ROWS, redraw

SCREENS = {
    "codex": redraw("codex"),
    "claude": redraw("claude"),
    "agy": prompt(),
    "sync": BEGIN + prompt() + END,
}


def start(app):
    view = make_view("agy" if app == "sync" else app, "auto", ROWS, COLS)
    view.screen(SCREENS[app], COLS)
    return view


class Privacy(unittest.TestCase):
    def test_label_above_unchanged_composer(self):
        for app, screen in SCREENS.items():
            for label in (
                "Pass\033[32mword:",
                "Enter PIN",
                "PIN을 입력하세요",
                "OTP를 입력하세요",
                "2FA를 입력하세요",
                "Enter access_token:",
                "OTP:",
                "Verification code:",
                "API key:",
                "API_KEY:",
                "Access token",
                "Passphrase:",
                "비밀번호:",
                "인증 코드:",
                "암호 입력",
                "보안 문자:",
                "일회용 번호:",
                "API 키:",
                "토큰 입력:",
            ):
                with self.subTest(app=app, label=label):
                    view = start(app)
                    update = b"\033[1;1H" + label.encode() + b"\033[m\033[4;3H"
                    for byte in update:
                        view.screen(bytes([byte]), COLS)
                    self.assertEqual(view.key(b"~", COLS), b"")
                    if app in ("agy", "sync"):
                        view.screen(screen, COLS)
                        self.assertEqual(view.key("힣".encode(), COLS), b"")
                    view.screen(b"\033[2J" + screen, COLS)
                    self.assertIn(b"x", view.key(b"x", COLS))

    def test_partial_redraw_with_pending_edit(self):
        for app in SCREENS:
            for partial in (b"\033[", BEGIN, BEGIN + b"\033[?25l\r\033[KPassword: "):
                with self.subTest(app=app, partial=partial):
                    view = start(app)
                    self.assertIn(b"a", view.key(b"a", COLS))
                    output = view.screen(partial, COLS)
                    output += view.key(b"~", COLS)
                    output += view.key("힣".encode(), COLS)
                    output += view.clear()
                    self.assertNotIn(b"~", output)
                    self.assertNotIn("힣".encode(), output)
                    if len(partial) > 2:
                        self.assertEqual(output.count(partial), 1)

    def test_label_erasure_alone_does_not_rearm(self):
        for app, screen in SCREENS.items():
            with self.subTest(app=app):
                view = start(app)
                view.screen(b"\033[1;1HPassword: \033[4;3H", COLS)
                view.screen(b"\033[1;1H\033[K\033[4;3H", COLS)
                self.assertEqual(view.key(b"~", COLS), b"")
                view.screen(screen, COLS)
                self.assertIn(b"x", view.key(b"x", COLS))

    def test_label_in_same_redraw(self):
        for app, screen in SCREENS.items():
            with self.subTest(app=app):
                view = start(app)
                data = screen.replace(b"\033[3;1H", b"\033[1;1HPIN: \033[3;1H")
                if app == "codex":
                    data = data.replace(b"\033[6;1H", b"\033[1;1HPIN: \033[6;1H")
                view.screen(data, COLS)
                self.assertEqual(view.key(b"~", COLS), b"")

    def test_scrolled_row_rechecks_in_place_edits(self):
        view = start("claude")
        # Edit the same three cells, then scroll the label and composer up.
        view.screen(b"\033[2;1Hlog\033[4;3H", COLS)
        view.screen(b"\033[2;1HPIN\033[10;1H\n\033[3;3H", COLS)
        self.assertEqual(view.key(b"~", COLS), b"")
        view.screen(b"\033[1;1Hlog\033[3;3H", COLS)
        self.assertEqual(view.key(b"~", COLS), b"")
        view.screen("\033[3;1H❯\xa0".encode(), COLS)
        self.assertIn(b"x", view.key(b"x", COLS))

    def test_scrolled_sensitive_row_stays_protected(self):
        view = start("claude")
        view.screen(b"\033[2;1HPassword:\033[4;3H", COLS)
        view.screen(b"\033[10;1H\n\033[3;3H", COLS)
        self.assertEqual(view.key(b"~", COLS), b"")
        view.screen(b"\033[10;1H\n\033[2;3H", COLS)
        # Scrolling the label away does not redraw the composer.
        self.assertEqual(view.key(b"~", COLS), b"")
        view.screen(redraw("claude"), COLS)
        self.assertIn(b"x", view.key(b"x", COLS))

    def test_credential_and_code_context(self):
        cases = json.loads((Path(__file__).parent / "rust/credential_cases.json").read_text())
        for label in cases["block"]:
            with self.subTest(label=label):
                view = start("codex")
                view.screen(b"\033[1;1H" + label.encode() + b"\033[4;3H", COLS)
                self.assertEqual(view.key(b"x", COLS), b"")
        for code in cases["allow"]:
            view = start("codex")
            view.screen(redraw("codex", code), COLS)
            self.assertIn(b"x", view.key(b"x", COLS))
        for app in SCREENS:
            self.assertEqual(start(app).key(b"password: example", COLS), b"")

    def test_resize_keeps_visible_label(self):
        for app, frame in SCREENS.items():
            view = start(app)
            view.screen(b"\033[2;1HPassword:", COLS)
            view.clear()
            view.resize(ROWS, COLS + 1)
            view.screen(frame.replace(b"\033[2J", b""), COLS + 1)
            self.assertEqual(view.key(b"x", COLS + 1), b"")

    def test_claude_needs_footer(self):
        view = make_view("claude", "auto", ROWS, COLS)
        view.screen(redraw("claude").replace(b"? for shortcuts", b""), COLS)
        self.assertEqual(view.key(b"x", COLS), b"")

    def test_stale_composer_cannot_rearm_preview(self):
        for app, frame in SCREENS.items():
            for change in (b"\033[2;1HPIN:\033[4;3H", b"\033[8;1Hdialog", b"\033[?25l"):
                with self.subTest(app=app, change=change):
                    view = start(app)
                    view.screen(change, COLS)
                    self.assertEqual(view.key(b"x", COLS), b"")
                    view.screen(b"\033[?25h\033[2;1H\033[K\033[4;3H\033[K\033[4;3H", COLS)
                    self.assertEqual(view.key(b"q", COLS), b"")
                    view.screen(b"\033[2J" + frame, COLS)
                    self.assertIn(b"y", view.key(b"y", COLS))

    def test_resize_requires_fresh_composer(self):
        view = start("codex")
        view.clear()
        view.resize(ROWS, COLS + 1)
        view.screen(b"\033[4;3H", COLS + 1)
        self.assertEqual(view.key(b"x", COLS + 1), b"")
        view.screen(redraw("codex"), COLS + 1)
        self.assertIn(b"y", view.key(b"y", COLS + 1))
