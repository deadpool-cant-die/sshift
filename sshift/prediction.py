"""Predict only an unambiguous end-of-line edit in an agent's composer."""

import re
import time
from dataclasses import dataclass

import pyte

from . import agy
from .languages import PROFILES, width

SENSITIVE = re.compile(
    r"(?<![a-z0-9])(?:pass\s*(?:word|phrase|code|key)|pin|otp|totp|2fa|mfa|token|api[ _-]*key|"
    r"(?:access|secret|private)[ _-]*key|secret|one[ -]*time(?:[ -]*code)?|"
    r"(?:verification|authentication|security|recovery|backup|login|device|confirmation)[ -]*code)(?![a-z0-9])|"
    r"비밀\s*번호|패스키|패스워드|암호|토큰|핀\s*번호|(?:인증|보안|일회용)\s*(?:번호|코드|문자)|"
    r"(?:API|비밀|개인)\s*키",
    re.IGNORECASE,
)


REQUEST = re.compile(r"\b(?:enter|type|paste|provide|input|confirm|verify)\b", re.I)
PREFIX = re.compile(r"(?:(?:access|secret|personal access|auth|security|login|user|your)[ _-]*)?", re.I)
SUFFIX = re.compile(r"[:：=]|(?:을|를)?\s*입력|for\b.*[:：]", re.I)


def sensitive(line):
    line = line.strip()
    for match in SENSITIVE.finditer(line):
        before, after = line[:match.start()], line[match.end():]
        if (
            SUFFIX.match(after.lstrip())
            or REQUEST.search(before)
            or (not after and PREFIX.fullmatch(before.strip()))
        ):
            return True
    return False


@dataclass(frozen=True)
class Draft:
    row: int
    start: int
    text: str
    placeholder: str


def move(col):
    return f"\033[{col + 1}G".encode()


def edit(text, keys):
    for key in keys:
        if key == "\x7f":
            if not text:
                return None
            text = text[:-1]
        else:
            text += key
    return text


class ComposerScreen(pyte.Screen):
    marker_row = None

    def draw(self, data):
        if self.cursor.x == 0 and data.startswith(self.marker):
            self.marker_row = self.cursor.y
        super().draw(data)


class Composer:
    def __init__(self, agent, lang, rows, cols):
        self.agent = agent
        self.language = PROFILES[lang]
        self.terminal = ComposerScreen(cols, rows)
        self.terminal.marker = {"codex": "›", "claude": "❯", "agy": ">"}[agent]
        self.stream = pyte.ByteStream(self.terminal)
        self.draft = None
        self.pending = ""
        self.restore = b""
        self.until = 0
        self.placeholder = ""
        self.partial = bytearray()
        self.sensitive_rows = set()
        self.blocked = False
        self.incomplete = False

    def clear(self):
        restore = self.restore + self.partial
        self.partial.clear()
        self.restore = b""
        self.draft = None
        self.pending = ""
        return restore

    def resize(self, rows, cols):
        self.blocked = True
        self.terminal.marker_row = None
        self.terminal.resize(lines=rows, columns=cols)
        self.sensitive_rows.clear()
        self.terminal.dirty.update(range(rows))

    def draw(self):
        before = self.draft.text
        after = edit(before, self.pending)
        if after == before:
            self.restore = b""
            return b""
        offset = 0
        for old, new in zip(before, after):
            if old != new:
                break
            offset += 1
        start = self.draft.start + width(before[:offset])
        old, new = before[offset:], after[offset:]

        def paint(text, previous):
            diff = width(previous) - width(text)
            erase = (f"\033[{diff}X").encode() if diff > 0 else b""
            return move(start) + text.encode() + erase

        if not after and self.placeholder:
            self.restore = paint(old, self.placeholder)
            return paint(self.placeholder, old) + move(start)
        if self.draft.placeholder:
            old = self.draft.placeholder
            self.restore = paint(old, new) + move(start)
        else:
            self.restore = paint(old, new)
        return paint(new, old)

    def key(self, data, cols):
        if self.incomplete:
            self.blocked = True
            self.terminal.marker_row = None
            return self.clear()
        if not self.draft:
            return b""
        if data in (b"\033[I", b"\033[O"):
            return b""
        text = data.decode(errors="replace")
        if len(self.pending) + len(text) > 64 or any(
            k != "\x7f" and not self.language.fullmatch(k) for k in text
        ):
            return self.clear()
        self.pending += text
        line = edit(self.draft.text, self.pending)
        if line is None or self.draft.start + width(line) >= cols - 1:
            return self.clear()
        if sensitive("› " + line):
            self.blocked = True
            return self.clear()
        self.until = time.monotonic() + 1
        return self.restore + self.draw()

    @staticmethod
    def sensitive_line(line, columns):
        # pyte scrolls by moving the same mutable row objects, marking all rows
        # dirty. Compare an independent snapshot of immutable cells before reuse.
        saved = getattr(line, "_sshift_label", None)
        if saved is not None:
            size, default, cells, flagged = saved
            if size == columns and default == line.default and cells == line:
                return flagged
        text = "".join(line[i].data for i in range(columns))
        flagged = sensitive(text)
        line._sshift_label = (columns, line.default, line.copy(), flagged)
        return flagged

    def check_labels(self):
        screen = self.terminal
        for y in screen.dirty:
            if self.sensitive_line(screen.buffer[y], screen.columns):
                self.sensitive_rows.add(y)
            else:
                self.sensitive_rows.discard(y)
        if any(abs(y - screen.cursor.y) <= 3 for y in self.sensitive_rows):
            self.blocked = True
            screen.marker_row = None
        screen.dirty.clear()

    def screen(self, data, cols):
        if self.stream is None:
            return data
        try:
            self.stream.feed(data)
            self.check_labels()
            self.incomplete = (
                not self.stream._taking_plain_text
                or self.stream.utf8_decoder.getstate()[0]
                or 2026 << 5 in self.terminal.mode
                or self.terminal.cursor.hidden
            )
            if self.incomplete:
                if self.blocked:
                    return self.clear() + data
                # Direct agy hides its cursor for the duration of a repaint.
                # Keep the visible preview until the parser reaches a safe boundary.
                if (
                    self.agent in ("codex", "agy")
                    and self.pending
                    and len(self.partial) + len(data) <= 65536
                ):
                    self.partial.extend(data)
                    return b""
                return self.clear() + data
            current = self.read_prompt()
            marker = self.terminal.marker_row
            self.terminal.marker_row = None
            if not current or (self.blocked and marker != current.row):
                self.blocked = True
                return self.clear() + data
            self.blocked = False
        except (
            ValueError,
            TypeError,
            IndexError,
            KeyError,
            AttributeError,
            OverflowError,
        ):
            # Unknown control sequence: disable prediction without losing SSH.
            self.stream = None
            return self.clear() + data
        if self.partial:
            data = bytes(self.partial) + data
            self.partial.clear()
        restore = self.restore
        self.restore = b""
        if current and self.pending and current.row == self.draft.row:
            for i in range(len(self.pending) + 1):
                if edit(self.draft.text, self.pending[:i]) == current.text:
                    self.pending = self.pending[i:]
                    self.draft = current
                    redraw = self.draw() if self.pending else b""
                    if (
                        self.agent == "codex"
                        and data.startswith(agy.BEGIN)
                        and data.endswith(agy.END)
                    ):
                        body = data[len(agy.BEGIN) : -len(agy.END)]
                        return agy.BEGIN + restore + body + redraw + agy.END
                    return restore + data + redraw
        self.clear()
        self.draft = current
        return restore + data

    def read_prompt(self):
        screen = self.terminal
        cur = screen.cursor
        y = cur.y
        if cur.hidden or cur.x < 2 or not (0 < y < screen.lines - 1):
            return None

        def row(n):
            return "".join(screen.buffer[n][i].data for i in range(screen.columns))

        footer = [row(i).lower() for i in range(y + 2, min(y + 5, screen.lines))]
        line = row(y)
        above, below = row(y - 1), row(y + 1)
        if self.agent == "agy":
            if not (
                line.startswith("> ")
                and any("for shortcuts" in status for status in footer)
                and screen.buffer[y][0].fg == "brightblue"
                and above.startswith("─" * 8)
                and below.startswith("─" * 8)
            ):
                return None
        elif self.agent == "claude":
            modes = ("auto mode", "accept edits", "plan mode", "bypass permissions")
            if not (
                line.startswith(("❯\xa0", "❯ "))
                and any(
                    "for shortcuts" in status
                    or ("shift+tab" in status and any(mode in status for mode in modes))
                    for status in footer
                )
                and above.startswith("─" * 8)
                and below.startswith("─" * 8)
            ):
                return None
        else:
            if not (
                line.startswith("› ")
                and not above.strip()
                and not below.strip()
                and any(
                    "for shortcuts" in status
                    or "tab to queue message" in status
                    or status.strip().startswith("gpt-")
                    for status in footer
                )
            ):
                return None
        text = "".join(screen.buffer[y][i].data for i in range(2, cur.x))
        suffix = line[len(text) + 2 :].rstrip()
        if suffix and not (
            cur.x == 2
            and (
                (self.agent == "codex" and suffix == "Ask Codex to do anything")
                or (
                    self.agent == "agy"
                    and screen.buffer[y][2].fg == "brightblack"
                    and suffix.startswith("Auto mode:")
                )
            )
        ):
            return None
        if width(text) != cur.x - 2 or (text and not self.language.fullmatch(text)):
            return None
        if not text:
            self.placeholder = suffix
        return Draft(y, 2, text, suffix)


class EnglishAgy(agy.Preview):
    def key(self, data, cols):
        return super().key(data, cols) if data.isascii() else self.clear()


class AgyView:
    """Select the renderer when its first recognized prompt arrives."""

    def __init__(self, lang, rows, cols):
        self.view = EnglishAgy() if lang == "en" else agy.Preview()
        self.direct = Composer("agy", lang, rows, cols)
        self.synchronized = False

    def resize(self, rows, cols):
        self.direct.resize(rows, cols)

    def screen(self, data, cols):
        # Keep tracking visible labels even when legacy agy consumes its own ACKs.
        direct = self.direct.screen(data, cols)
        if self.view is self.direct:
            return direct
        if self.direct.stream is None or self.direct.blocked:
            return self.view.clear() + data
        out = self.view.screen(data, cols)
        if self.view.col is not None:
            self.synchronized = True
        elif not self.synchronized and self.direct.draft:
            self.view = self.direct
        return out

    @property
    def pending(self):
        return self.view.pending

    @property
    def until(self):
        return self.view.until

    def clear(self):
        return self.view.clear()

    def key(self, data, cols):
        if self.direct.incomplete:
            self.direct.blocked = True
            self.direct.terminal.marker_row = None
        if self.direct.stream is None or self.direct.blocked:
            return self.view.clear()
        if self.view is not self.direct:
            line = edit(self.view.tail, self.view.pending + data.decode(errors="replace"))
            if line and sensitive("› " + line):
                self.direct.blocked = True
                return self.view.clear()
        return self.view.key(data, cols)


def make_view(agent, lang, rows, cols):
    if agent == "agy":
        return AgyView(lang, rows, cols)
    if agent not in ("codex", "claude"):
        raise ValueError("unsupported agent")
    return Composer(agent, lang, rows, cols)
