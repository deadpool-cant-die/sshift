"""Antigravity synchronized-update predictor."""
import re
import time

from .languages import KOREAN as plain
from .languages import width

CSI = b'\033['
# The agent uses synchronized terminal updates. Only recognize a literal
# append after erase-to-end, with an optional explicit final cursor column.
append = re.compile(rb'\033\[\?2026h(?:\033\[\?7l)?\033\[K([^\x00-\x1f]+?)(?:\033\[\?7h\033\[(\d+)G)?\033\[\?2026l')
BEGIN = CSI + b'?2026h'
END = CSI + b'?2026l'
erase = re.compile(rb'(?:(\x08{1,128})|\033\[([1-9]\d{0,2})D)\033\[K')
delete = '\x7f'

# ASCII-only lines use plain writes and BS SPACE BS instead of absolute columns.
ascii_append = re.compile(rb'([ -~]+)(?:\033\[K)?')
prompt = re.compile(rb'\033\[94m>\033\[m ?(?:\033\[90m[^\r\n]*|([^\r\n\033]*)(?:\033\[\?7h\033\[\d+G)?)\r\n\033\[90m[^\r\n]+\r\n[^\r\n]*\r\033\[m\033\[2A\033\[(\d+)C\033\[\?25h\033\[\?2026l$')
footer = re.compile(rb'\n\n\033\[(\d+)C\033\[1K \033\[33ma\033\[m\033\[2A\033\[(\d+)D')

absolute_hint = re.compile(rb'\n\n\033\[\d+C\033\[1K \033\[33ma\033\[m\r\033\[2A\033\[(\d+)C')

# One repaint can replace the erased suffix with committed IME text.
replace_tail = re.compile(
    rb'(?:\033\[\?7l)?(?:(\x08{1,128})|\033\[([1-9]\d{0,2})D)'
    rb'\033\[K([^\x00-\x1f]+)(?:\033\[\?7h\033\[(\d+)G)?'
)

class Preview:
    def __init__(self):
        self.col = None
        self.pending = ''
        self.tail = ''
        self.partial = b''
        self.until = 0
        self.seed = ""
        self.paused = False
        self.placeholder = False
        self.redraw = b''

    def undo(self):
        # Only touch the suffix changed by unconfirmed keys.
        added = ''
        removed = ''
        for c in self.pending:
            if c != delete:
                added += c
            elif added:
                added = added[:-1]
            else:
                removed = self.tail[-len(removed)-1] + removed
        back = CSI + str(width(added)).encode() + b'D' if added else b''
        return back + CSI + b'K' + removed.encode() if added or removed else b''

    def clear(self):
        correction = self.undo() + self.partial
        self.__init__()
        return correction

    def key(self, data, cols):
        # Terminal focus notifications leave the prompt and its cursor alone.
        while data.startswith((CSI+b'I', CSI+b'O')):
            data = data[3:]
        if not data:
            return b''
        self.redraw = b""
        text = data.decode(errors='replace')
        if self.paused:
            return b''
        if self.col is None:
            self.seed = text if plain.fullmatch(text) and len(text)<=64 else ''
            return b''
        if not all(c == delete or plain.fullmatch(c) for c in text):
            if self.pending:
                self.paused = True
                return b''
            return self.clear()
        if len(self.pending)+len(text)>64:
            return self.clear()
        line = self.tail
        start = self.col - width(line)
        out = bytearray()
        for i, c in enumerate(self.pending + text):
            if c == delete:
                if not line:
                    return self.clear()
                op = b'\x08' * width(line[-1]) + CSI + b'K'
                line = line[:-1]
            else:
                line += c
                op = c.encode()
            if start + width(line) >= cols:
                return self.clear()
            if i >= len(self.pending):
                out.extend(op)
        if self.placeholder:
            out[:0] = CSI + b'K'
            self.placeholder = False
        self.pending += text
        self.until = time.monotonic()+1
        return bytes(out)

    def accept(self, frame, return_col=None):
        m = append.fullmatch(frame)
        body = frame[len(BEGIN):-len(END)]
        raw = ascii_append.fullmatch(body)
        if raw and self.pending:
            text, col = raw[1].decode(), None
        elif m:
            text = m[1].decode(errors='replace')
            if not plain.fullmatch(text):
                return False
            col = int(m[2]) if m[2] else None
        elif frame == BEGIN + CSI + b'C' + END and self.pending.startswith(' '):
            text, col = ' ', None
        else:
            replacement = replace_tail.fullmatch(body)
            d = replacement or erase.fullmatch(body)
            if return_col is not None:
                return False
            if d:
                cells = len(d[1]) if d[1] else int(d[2])
            elif body == b'\x08 \x08':
                cells = 1
            else:
                return False
            # The renderer may batch several deletes in one cursor move.
            end = len(self.tail)
            while cells > 0 and end:
                end -= 1
                cells -= width(self.tail[end])
            if cells or not self.pending:
                return False
            suffix = ''
            if replacement:
                suffix = replacement[3].decode(errors='replace')
                if not plain.fullmatch(suffix):
                    return False
                new_col = self.col-width(self.tail[end:])+width(suffix)
                if replacement[4] and int(replacement[4]) != new_col:
                    return False
            return self.confirm(self.tail[:end]+suffix)
        if not self.pending:
            if col and col >= 3 + width(text) and self.seed.endswith(text):
                self.col, self.tail = col, text[-64:]
            else:
                self.col, self.tail = None, ''
            self.seed = ''
            return False
        next_col = self.col + width(text)
        if (col and next_col != col) or (return_col and next_col != return_col):
            return False
        return self.confirm(self.tail + text)

    def confirm(self, target):
        # A key immediately erased before a redraw may never be echoed.
        # Commit only a real prefix of the pending edits, in order.
        line = self.tail
        for count, c in enumerate(self.pending, 1):
            line = line[:-1] if c == delete else line+c
            if line == target:
                self.col += width(line) - width(self.tail)
                self.tail = line[-64:]
                self.pending = self.pending[count:]
                return True
        return False

    def screen(self, data, cols):
        # A complete prompt redraw gives the column even for an existing draft.
        recent = (self.redraw + data)[-4096:]
        out = self.frames(data, cols)
        self.redraw = b'' if data.endswith(END) else recent
        p = prompt.search(recent) if data.endswith(END) else None
        if p:
            line = (p[1] or b'').decode(errors='replace')
            col = int(p[2])+1
            if (not line or plain.fullmatch(line)) and col == width(line)+3 and col < cols:
                self.clear()
                self.col, self.tail = col, line[-64:]
                self.placeholder = not line
        return out

    def frames(self, data, cols):
        data = self.partial + data
        self.partial = b''
        out = bytearray()
        while data:
            if not data.startswith(BEGIN):
                if self.pending and BEGIN.startswith(data):
                    self.partial = data
                    break
                return bytes(out) + self.clear() + data
            stop = data.find(END)
            if stop < 0:
                if self.pending and len(data)<4096:
                    self.partial = data
                    break
                return bytes(out) + self.clear() + data
            frame, data = data[:stop+len(END)], data[stop+len(END):]
            # On wide terminals the footer restores the input column explicitly.
            body = frame[len(BEGIN):-len(END)]
            # The first echo and the shortcut-hint redraw can share one frame.
            # Consume only the confirmed prefix. Keep drawing the hint itself.
            if self.pending and b'\n\n' in body:
                prefix, _, suffix = body.partition(b'\n\n')
                suffix = b'\n\n' + suffix
                rel = footer.fullmatch(suffix)
                pos = absolute_hint.fullmatch(suffix)
                if prefix and (pos or (rel and int(rel[1])+2 == int(rel[2]))):
                    return_col = int(pos[1])+1 if pos else None
                    if self.accept(BEGIN+prefix+END, return_col):
                        body = suffix
                        frame = BEGIN+body+END
                        if self.paused and not self.pending:
                            self.clear()
                            out.extend(frame)
                            continue
            hint = footer.fullmatch(body)
            absolute = absolute_hint.fullmatch(body)
            if absolute and not self.pending:
                col = int(absolute[1])+1
                if 3 <= col < cols:
                    if col != self.col:
                        self.tail = ''
                    self.col = col
                    out.extend(frame)
                    continue
            if self.col and ((hint and int(hint[1])+2 == int(hint[2]))
                             or (absolute and int(absolute[1])+1 == self.col)):
                if self.pending:
                    tail = self.tail
                    for c in self.pending:
                        tail = tail[:-1] if c == delete else tail+c
                    diff = width(tail)-width(self.tail)
                    out.extend(CSI+str(self.col).encode()+b'G'+frame+CSI+str(self.col+diff).encode()+b'G')
                else:
                    out.extend(frame)
                continue
            if self.accept(frame):
                if self.paused and not self.pending:
                    self.clear()
                continue
            if self.pending:
                return bytes(out) + self.clear() + frame + data
            if not append.fullmatch(frame):
                self.clear()
            out.extend(frame)
        return bytes(out)
