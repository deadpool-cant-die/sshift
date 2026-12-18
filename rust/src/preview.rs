use regex::Regex;
use std::sync::LazyLock;
use std::time::{Duration, Instant};
use unicode_width::UnicodeWidthStr;
use vt100::{Color, Parser, Screen};

static REPORT: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    regex::bytes::Regex::new(concat!(
        r"(?-u)\x1b(?:\[(?:[IO]|<[0-9]+;[0-9]+;[0-9]+[Mm]|M...|",
        r"\??[0-9]+;[0-9]+R|[?>][0-9;]*c|\?[0-9;]+u|\?[0-9]+;[0-9]+\x24y)|",
        r"\]1[01];rgb:[a-fA-F0-9/]+(?:\x07|\x1b\\))"
    ))
    .unwrap()
});

static PARTIAL_MOUSE: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    regex::bytes::Regex::new(r"(?-u)\x1b(?:\[(?:<[0-9]*(?:;[0-9]*){0,2}|M.{0,2})?)?\z").unwrap()
});

fn sensitive(line: &str) -> bool {
    static WORD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
        r"(?i)(?:^|[^a-z0-9])(?:pass\s*(?:word|phrase|code)|pin|otp|totp|2fa|mfa|token|api[ _-]*key|",
        r"(?:access|secret|private)[ _-]*key|one[ -]*time(?:[ -]*code)?|",
        r"(?:verification|authentication|security|recovery|backup|login)[ -]*code)|",
        r"비밀\s*번호|패스워드|암호|토큰|핀\s*번호|(?:인증|보안|일회용)\s*(?:번호|코드|문자)|",
        r"(?:API|비밀|개인)\s*키"
    )).unwrap()
    });
    static REQUEST: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:enter|type|paste|provide|input|confirm|verify)\b").unwrap()
    });
    static PREFIX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)^(?:(?:access|secret|personal access|auth|security|login|user|your)[ _-]*)?$",
        )
        .unwrap()
    });
    static SUFFIX: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^([:：=]|(?:을|를)?\s*입력|for\b.*[:：])").unwrap());
    let line = line.trim();
    WORD.find_iter(line).any(|m| {
        let before = &line[..m.start()];
        let after = &line[m.end()..];
        !after.starts_with(|c: char| c.is_ascii_alphanumeric())
            && (SUFFIX.is_match(after.trim_start())
                || REQUEST.is_match(before)
                || (after.is_empty() && PREFIX.is_match(before.trim())))
    })
}

// vt100 keeps incomplete sequences internally. Never interleave an overlay with one.
#[derive(Default)]
enum Control {
    #[default]
    Text,
    Utf8(u8),
    Escape,
    Charset,
    Csi(u64),
    String,
    StringEscape,
}

#[derive(Default)]
struct Frame {
    control: Control,
    sync: bool,
    marker: bool,
    tail: u32,
}

impl Frame {
    fn feed(&mut self, bytes: &[u8], marker: u32) {
        use Control::*;
        for &b in bytes {
            self.tail = ((self.tail << 8) | u32::from(b)) & 0xffffff;
            self.marker |= self.tail == marker || (marker == 62 && b == b'>');
            self.control = match (&self.control, b) {
                (String, 27) => StringEscape,
                (StringEscape, b'\\') | (String, 7) => Text,
                (String | StringEscape, _) => String,
                (_, 27) => Escape,
                (Escape, b'[') => Csi(0),
                (Escape, b']' | b'P' | b'_' | b'^' | b'X') => String,
                (Escape, 0x20..=0x2f) => Charset,
                (Csi(n), 0x40..=0x7e) => {
                    if *n == 0x3f32303236 && matches!(b, b'h' | b'l') {
                        self.sync = b == b'h';
                    }
                    Text
                }
                (Csi(n), _) => Csi((n << 8) | u64::from(b)),
                (Utf8(n), 0x80..=0xbf) if *n > 1 => Utf8(n - 1),
                (_, 0xc2..=0xdf) => Utf8(1),
                (_, 0xe0..=0xef) => Utf8(2),
                (_, 0xf0..=0xf4) => Utf8(3),
                _ => Text,
            };
        }
    }
}

struct Draft {
    row: u16,
    text: String,
    hint: String,
}

pub struct Preview {
    parser: Parser,
    agent: String,
    korean: bool,
    frame: Frame,
    blocked: bool,
    ready: bool,
    draft: Option<Draft>,
    hint: String,
    keys: String,
    mouse: Vec<u8>,
    utf8: Vec<u8>,
    submitting: bool,
    restore: Vec<u8>,
    until: Option<Instant>,
}

fn cells(screen: &Screen, row: u16, start: u16, end: u16) -> String {
    let mut s = String::with_capacity((end - start) as usize);
    for x in start..end {
        if let Some(c) = screen.cell(row, x) {
            if c.has_contents() {
                s.push_str(c.contents());
            } else if !c.is_wide_continuation() {
                s.push(' ');
            }
        }
    }
    s
}

fn background(color: Color) -> String {
    match color {
        Color::Default => "\x1b[49m".into(),
        Color::Idx(i) => format!("\x1b[48;5;{i}m"),
        Color::Rgb(r, g, b) => format!("\x1b[48;2;{r};{g};{b}m"),
    }
}

fn edit(s: &mut String, c: char) -> bool {
    if c == '\x7f' {
        s.pop().is_some()
    } else {
        s.push(c);
        true
    }
}

impl Preview {
    pub fn new(agent: &str, lang: &str, rows: u16, cols: u16) -> Self {
        Self {
            parser: Parser::new(rows.max(1), cols.max(1), 0),
            agent: agent.into(),
            korean: matches!(lang, "ko" | "auto"),
            frame: Frame::default(),
            blocked: false,
            ready: false,
            draft: None,
            hint: String::new(),
            keys: String::new(),
            mouse: Vec::new(),
            utf8: Vec::new(),
            submitting: false,
            restore: Vec::new(),
            until: None,
        }
    }

    pub fn recognized(&self) -> bool {
        self.ready
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.until
    }

    pub fn clear(&mut self) -> Vec<u8> {
        self.until = None;
        self.mouse.clear();
        self.utf8.clear();
        // A timeout cancels drawing, but those edits still need a remote echo.
        if self.keys.is_empty() {
            self.ready = false;
            self.draft = None;
        }
        std::mem::take(&mut self.restore)
    }

    fn supported(&self, c: char) -> bool {
        matches!(c, ' '..='~') || (self.korean && matches!(c, 'ㄱ'..='ㅣ' | '가'..='힣'))
    }

    pub fn synchronizing(&self) -> bool {
        self.frame.sync
    }

    fn prompt(&mut self) -> Option<Draft> {
        let s = self.parser.screen();
        let (y, x) = s.cursor_position();
        let (rows, cols) = s.size();
        if y == 0 || y + 1 >= rows || x < 2 || x >= cols || s.hide_cursor() {
            return None;
        }
        let row = |i| cells(s, i, 0, cols);
        let mut first = y;
        let mut head = row(y);
        while self.agent != "agy" && first > 1 && head.starts_with("  ") && !head.trim().is_empty()
        {
            first -= 1;
            head = row(first);
        }
        let above = row(first - 1);
        let below = row(y + 1);
        let bordered = above.starts_with("────────") && below.starts_with("────────");
        let plain_agy = self.agent == "agy"
            && y + 2 < rows
            && s.cell(y, 0)?.fgcolor() == Color::Default
            && row(y + 2).starts_with("? for shortcuts");
        let valid = match self.agent.as_str() {
            "claude" => bordered && (head.starts_with("❯ ") || head.starts_with("❯\u{a0}")),
            "agy" => {
                bordered
                    && head.starts_with("> ")
                    && (plain_agy || s.cell(y, 0)?.fgcolor() == Color::Idx(12))
            }
            "codex" => {
                head.starts_with("› ")
                    && (bordered || (above.trim().is_empty() && below.trim().is_empty()))
                    && (y + 2..rows.min(y.saturating_add(5))).any(|i| {
                        let status = row(i);
                        status.contains("for shortcuts")
                            || status.contains("tab to queue message")
                            || status.trim().to_ascii_lowercase().starts_with("gpt-")
                    })
            }
            _ => false,
        };
        if !valid {
            return None;
        }
        let text = cells(s, y, 2, x);
        let hint = cells(s, y, x, cols).trim_end().to_owned();
        if text.width() != usize::from(x - 2) || !text.chars().all(|c| self.supported(c)) {
            return None;
        }
        let placeholder = x == 2
            && match self.agent.as_str() {
                "codex" => hint == "Ask Codex to do anything",
                "claude" => hint.starts_with("Try \"") && hint.ends_with('"') && hint.len() > 6,
                "agy" => {
                    hint.starts_with("Auto mode:")
                        && (plain_agy || s.cell(y, 2)?.fgcolor() == Color::Idx(8))
                }
                _ => false,
            };
        if !hint.is_empty() && !placeholder {
            return None;
        }
        if text.is_empty() || first != y {
            self.hint.clone_from(&hint);
        }
        Some(Draft { row: y, text, hint })
    }

    fn draw(&mut self, append: Option<&str>) -> Vec<u8> {
        let Some(d) = &self.draft else {
            return Vec::new();
        };
        let mut line = d.text.clone();
        if !self.keys.chars().all(|c| edit(&mut line, c))
            || line.width() + 3 >= usize::from(self.parser.screen().size().1)
        {
            return self.clear();
        }
        if line == d.text {
            return Vec::new();
        }
        let common: usize = line
            .chars()
            .zip(d.text.chars())
            .take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .sum();
        let col = line[..common].width() + 2;
        let old = if d.text.is_empty() {
            &d.hint
        } else {
            &d.text[common..]
        };
        let new = if line.is_empty() {
            &self.hint
        } else {
            &line[common..]
        };
        let s = self.parser.screen();
        let bg = s
            .cell(d.row, col as u16)
            .map(|c| c.bgcolor())
            .unwrap_or_default();
        let (begin, end) = if self.agent == "codex" && bg != s.bgcolor() {
            (background(bg), background(s.bgcolor()))
        } else {
            (String::new(), String::new())
        };
        let paint = |text: &str, prev: &str, empty: bool| {
            let mut out = format!("\x1b[{}G{begin}{text}", col + 1);
            if text.width() < prev.width() {
                out.push_str(&format!("\x1b[{}X", prev.width() - text.width()));
            }
            out.push_str(&end);
            if empty {
                out.push_str("\x1b[3G");
            }
            out.into_bytes()
        };
        self.restore = paint(old, new, d.text.is_empty());
        match append {
            Some(text) => format!("{begin}{text}{end}").into_bytes(),
            None => paint(new, old, line.is_empty()),
        }
    }

    pub fn key(&mut self, data: &[u8]) -> Vec<u8> {
        if !self.recognized() || self.submitting || data.is_empty() {
            return Vec::new();
        }
        // Only the preview joins split reports. SSH already received the original bytes.
        let mut prefix = std::mem::take(&mut self.mouse);
        let mut data = if prefix.is_empty() {
            data
        } else {
            prefix.extend_from_slice(data);
            &prefix
        };
        if let Some(part) = PARTIAL_MOUSE.find(data) {
            if part.len() <= 64 {
                self.mouse.extend_from_slice(part.as_bytes());
                data = &data[..part.start()];
            }
        }
        let input = REPORT.replace_all(data, &b""[..]);
        if input.is_empty() {
            return Vec::new();
        }
        let mut bytes = std::mem::take(&mut self.utf8);
        bytes.extend_from_slice(&input);
        let text = match std::str::from_utf8(&bytes) {
            Ok(t) => t,
            Err(e) if e.error_len().is_none() => {
                self.utf8.extend_from_slice(&bytes[e.valid_up_to()..]);
                std::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap()
            }
            Err(_) => return self.clear(),
        };
        if text.is_empty() {
            return Vec::new();
        }
        let submit = text.ends_with(['\r', '\n']);
        let text = if submit {
            &text[..text.len() - 1]
        } else {
            text
        };
        if !text.chars().all(|c| c == '\x7f' || self.supported(c)) {
            return self.clear();
        }
        self.submitting = submit;
        let deferred = !self.keys.is_empty() && self.until.is_none();
        if self.keys.chars().count() + text.chars().count() > 256 {
            return self.clear();
        }
        self.keys.push_str(text);
        if deferred || self.keys.chars().count() > 64 {
            return self.clear();
        }
        if !self.keys.is_empty() {
            self.until = Some(Instant::now() + Duration::from_secs(3));
        }
        if text.is_empty() {
            return Vec::new();
        }
        if !self.restore.is_empty() && !self.keys.contains('\x7f') {
            return self.draw(Some(text));
        }
        let mut out = std::mem::take(&mut self.restore);
        out.extend(self.draw(None));
        out
    }

    pub fn screen(&mut self, data: &[u8]) -> Vec<u8> {
        let mut out = std::mem::take(&mut self.restore);
        out.extend_from_slice(data);
        let marker = match self.agent.as_str() {
            "codex" => 0xe280ba,
            "claude" => 0xe29daf,
            _ => 62,
        };
        self.frame.feed(data, marker);
        self.parser.process(data);
        self.ready = false;
        let s = self.parser.screen();
        let (rows, cols) = s.size();
        let (y, _) = s.cursor_position();
        if (y.saturating_sub(3)..rows.min(y.saturating_add(4)))
            .any(|i| sensitive(&cells(s, i, 0, cols)))
        {
            self.blocked = true;
            self.keys.clear();
            self.submitting = false;
            self.hint.clear();
            self.frame.marker = false;
            self.clear();
            return out;
        }
        if !matches!(self.frame.control, Control::Text) || self.frame.sync || s.hide_cursor() {
            return out;
        }
        let repainted = std::mem::take(&mut self.frame.marker);
        if self.blocked && !repainted {
            return out;
        }
        let Some(current) = self.prompt() else {
            self.clear();
            return out;
        };
        self.ready = true;
        self.blocked = false;
        if self.submitting
            && current.text.is_empty()
            && (repainted || self.draft.as_ref().is_some_and(|d| !d.text.is_empty()))
        {
            self.submitting = false;
            self.keys.clear();
        }
        if !self.keys.is_empty() {
            let mut ack = None;
            if let Some(d) = &self.draft {
                if d.row == current.row {
                    let mut base = d.text.clone();
                    if base == current.text {
                        ack = Some(0);
                    }
                    for (i, c) in self.keys.char_indices() {
                        if !edit(&mut base, c) {
                            break;
                        }
                        if base == current.text {
                            ack = Some(i + c.len_utf8());
                        }
                    }
                }
            }
            match ack {
                Some(n) => {
                    self.keys.drain(..n);
                }
                None => self.keys.clear(),
            }
        }
        self.draft = Some(current);
        if self.keys.is_empty() {
            self.until = None;
        } else if self.until.is_some() {
            out.extend(self.draw(None));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prompt(agent: &str, text: &str) -> Vec<u8> {
        let head = match agent {
            "codex" => "› ",
            "claude" => "❯\u{a0}",
            _ => "\x1b[94m>\x1b[m ",
        };
        let hint = match agent {
            "codex" => "Ask Codex to do anything",
            "claude" => "Try \"run tests\"",
            _ => "\x1b[90mAuto mode: test\x1b[m",
        };
        let body = if text.is_empty() { hint } else { text };
        let col = 3 + text.width();
        format!("\x1b[?2026h\x1b[2J\x1b[3;1H────────\x1b[5;1H────────\x1b[6;1H? for shortcuts\x1b[4;1H{head}{body}\x1b[4;{col}H\x1b[?2026l").into_bytes()
    }

    #[test]
    fn startup_answers_do_not_cancel_prediction() {
        let mut p = Preview::new("codex", "auto", 10, 80);
        p.screen(&prompt("codex", ""));
        assert!(p
            .key(b"\x1b]11;rgb:0000/1111/aaaa\x1b\\\x1b[28;3R")
            .is_empty());
        assert!(!p.key(b"\x1b[?1;2ca").is_empty());
        assert_eq!(p.key(b"\x1b[?1ub"), b"b");
    }

    #[test]
    fn delayed_echo_after_cancellation() {
        for agent in ["codex", "claude", "agy"] {
            let mut p = Preview::new(agent, "auto", 10, 80);
            p.screen(&prompt(agent, ""));
            assert!(p.recognized(), "{agent}");
            assert!(!p.key(b"hello").is_empty());
            assert!(p.deadline().is_some());
            assert!(!p.clear().is_empty());
            assert!(p.deadline().is_none());
            p.screen(&prompt(agent, "h"));
            assert!(p.key(b"X").is_empty());
            p.screen(&prompt(agent, "hello"));
            assert!(p.key(b"Y").is_empty());
            p.screen(&prompt(agent, "helloXY"));
            assert!(!p.key(b"z").is_empty());
        }
    }

    #[test]
    fn split_mouse_keeps_the_next_preview() {
        for report in [b"\x1b[<35;3;4M".as_slice(), b"\x1b[<0;3;4m", b"\x1b[MABC"] {
            for split in 1..report.len() {
                let mut p = Preview::new("codex", "auto", 10, 80);
                p.screen(&prompt("codex", ""));
                assert!(!p.key(b"x").is_empty());
                assert!(p.key(&report[..split]).is_empty(), "split {split}");
                assert_eq!(p.key(&[&report[split..], b"Z"].concat()), b"Z");
            }
        }
    }

    #[test]
    fn motion_enter_and_split_frames() {
        for agent in ["codex", "claude", "agy"] {
            let mut p = Preview::new(agent, "auto", 10, 80);
            let mut terminal = Parser::new(10, 80, 0);
            terminal.process(&p.screen(&prompt(agent, "")));
            for b in "한".as_bytes() {
                terminal.process(&p.key(&[*b]));
            }
            assert!(p.key(b"\x1b[<35;4;5M").is_empty());
            terminal.process(&p.key(b"a\x1b[<35;5;5Mb\r"));
            assert!(terminal.screen().contents().contains("한ab"));
            for b in prompt(agent, "한") {
                let output = p.screen(&[b]);
                assert!(output.contains(&b));
                terminal.process(&output);
            }
            assert!(terminal.screen().contents().contains("한ab"));
            terminal.process(&p.screen(&prompt(agent, "")));
            assert!(!terminal.screen().contents().contains("한ab"));
            assert!(!p.key(b"x").is_empty());
        }
    }

    #[test]
    fn labels_block_until_prompt_repaint() {
        for label in [
            "Password:",
            "Enter access_token:",
            "PIN을 입력하세요",
            "인증 코드:",
            "API key:",
        ] {
            let mut p = Preview::new("codex", "auto", 10, 80);
            let frame = prompt("codex", "refresh token logic");
            p.screen(&frame);
            assert!(!p.key(b"x").is_empty());
            p.screen(format!("\x1b[1;1H{label}\x1b[4;22H").as_bytes());
            assert!(p.key(b"y").is_empty(), "{label}");
            assert!(p.keys.is_empty());
            p.screen(b"\x1b[1;1H\x1b[K\x1b[4;22H");
            assert!(p.key(b"z").is_empty());
            p.screen(&frame);
            assert!(!p.key(b"p").is_empty());
        }
    }

    #[test]
    fn append_and_sparse_submit() {
        let mut p = Preview::new("codex", "auto", 10, 80);
        p.screen(&prompt("codex", "a"));
        p.key(b"b");
        assert_eq!(p.key(b"c"), b"c");
        assert!(p.key(b"\r").is_empty());
        p.screen(b"\x1b[4;3H\x1b[K");
        assert!(!p.key(b"d").is_empty());
    }

    #[test]
    fn plain_agy_requires_shortcuts_below_the_composer() {
        let raw = "\x1b[21;1H────────\r\n> Auto mode: edits & safe commands auto-approved\r\n────────\r\n? for shortcuts\x1b[22;3H";
        let mut p = Preview::new("agy", "auto", 30, 120);
        p.screen(raw.replace("? for shortcuts", "").as_bytes());
        assert!(p.key(b"x").is_empty());
        p.screen(raw.as_bytes());
        assert!(p.recognized());
        let mut display = Parser::new(30, 120, 0);
        display.process(raw.as_bytes());
        display.process(&p.key("한abc".as_bytes()));
        assert!(display.screen().contents().contains("> 한abc"));
        display.process(&p.screen(b"\x1b[?25l\x1b[?7l\x1b[K\xed\x95\x9c\x1b[?7h\x1b[5G\x1b[?25h"));
        assert!(display.screen().contents().contains("> 한abc"));
    }

    #[test]
    fn wrapped_line_and_language() {
        let mut p = Preview::new("claude", "en", 10, 80);
        p.screen("\x1b[2;1H────────\x1b[3;1H❯ first\x1b[5;1H────────\x1b[4;1H  next".as_bytes());
        assert!(p.recognized());
        assert!(!p.key(b"a").is_empty());
        p.screen(&prompt("claude", "other"));
        assert!(p.key("한".as_bytes()).is_empty());
    }

    #[test]
    fn delayed_sparse_cli_echo() {
        // 120x30 PTY recordings. Keep only the composer changes, omitting titles.
        for (agent, ack) in [
            ("codex", b"\x1b[?2026h\x1b[?25l\x1b[27;4Hi\x1b[0m\x1b[27;5H\x1b[?25h\x1b[?2026l".as_slice()),
            ("claude", b"\x1b[?2026h\x1b[?25l\x1b[H\r\x1b[3C\x1b[26Bi\x1b[30;1H\x1b[27;5H\x1b[?25h\x1b[?2026l".as_slice()),
        ] {
            let mut p = Preview::new(agent, "auto", 30, 120);
            let mut display = Parser::new(30,120,0);
            let marker = if agent == "codex" { "› " } else { "❯\u{a0}" };
            let initial = format!("\x1b[26;1H────────\x1b[28;1H────────\x1b[30;3H? for shortcuts\x1b[27;1H{marker}h");
            display.process(&p.screen(initial.as_bytes()));
            for key in ["i", "\x1b[<35;5;6M", "한"] {
                display.process(&p.key(key.as_bytes()));
            }
            assert!(display.screen().contents().contains("hi한"));
            for part in ack.chunks(3) {
                display.process(&p.screen(part));
            }
            assert!(display.screen().contents().contains("hi한"));
            display.process(&p.clear());
            assert_eq!(display.screen().cursor_position(), (26,4));
            assert_eq!(display.screen().contents(), p.parser.screen().contents());
        }
    }
}
