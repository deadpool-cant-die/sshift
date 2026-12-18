mod input;
mod latency;
mod reconcile;
mod render;
mod state;
#[cfg(test)]
mod tests;
use crate::{
    agents::{cells, Agent, Draft},
    security::sensitive,
};
use input::Fragments;
use state::{Pending, Prompt};
use std::time::Instant;
use vt100::Parser;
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

pub(crate) struct Preview {
    parser: Parser,
    agent: Agent,
    korean: bool,
    frame: Frame,
    prompt: Prompt,
    draft: Option<Draft>,
    hint: String,
    fragments: Fragments,
    pending: Pending,
    restore: Vec<u8>,
}

impl Preview {
    pub fn new(agent: Agent, lang: &str, rows: u16, cols: u16) -> Self {
        Self {
            parser: Parser::new(rows.max(1), cols.max(1), 0),
            agent,
            korean: matches!(lang, "ko" | "auto"),
            frame: Frame::default(),
            prompt: Prompt::Unknown,
            draft: None,
            hint: String::new(),
            fragments: Fragments::default(),
            pending: Pending::default(),
            restore: Vec::new(),
        }
    }

    pub fn recognized(&self) -> bool {
        self.prompt == Prompt::Ready
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.pending.deadline()
    }

    pub fn clear(&mut self) -> Vec<u8> {
        self.pending.cancel();
        self.fragments = Fragments::default();
        if self.pending.keys.is_empty() {
            if self.prompt == Prompt::Ready {
                self.prompt = Prompt::Unknown;
            }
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

    fn block(&mut self) -> Vec<u8> {
        self.prompt = Prompt::Blocked;
        self.pending = Pending::default();
        self.hint.clear();
        self.frame.marker = false;
        self.clear()
    }

    pub fn reset_input(&mut self) {
        self.pending = Pending::default();
        self.hint.clear();
        self.frame.marker = false;
        self.clear();
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        self.reset_input();
        self.parser.screen_mut().set_size(rows.max(1), cols.max(1));
    }

    pub fn observe(&mut self, data: &[u8]) {
        self.frame.feed(data, self.agent.marker());
        self.parser.process(data);
    }

    pub fn screen(&mut self, data: &[u8]) -> Vec<u8> {
        let mut out = std::mem::take(&mut self.restore);
        out.extend_from_slice(data);

        self.observe(data);
        if self.prompt == Prompt::Ready {
            self.prompt = Prompt::Unknown;
        }
        let s = self.parser.screen();
        let (rows, cols) = s.size();
        let (y, _) = s.cursor_position();
        if (y.saturating_sub(3)..rows.min(y.saturating_add(4)))
            .any(|i| sensitive(&cells(s, i, 0, cols)))
        {
            self.block();
            return out;
        }
        if !matches!(self.frame.control, Control::Text) || self.frame.sync || s.hide_cursor() {
            return out;
        }
        let repainted = std::mem::take(&mut self.frame.marker);

        if self.prompt == Prompt::Blocked && !repainted {
            return out;
        }
        let Some(current) = self.agent.prompt(s, |c| self.supported(c)) else {
            self.clear();
            return out;
        };
        self.prompt = Prompt::Ready;
        if current.text.is_empty() || !current.prior.is_empty() {
            self.hint.clone_from(&current.hint);
        }
        self.pending
            .reconcile(self.draft.as_ref(), &current, repainted, Instant::now());
        self.draft = Some(current);
        if self.deadline().is_some() {
            out.extend(self.draw(None));
        }
        out
    }
}
