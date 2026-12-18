use super::{reconcile::edit, Preview};
use crate::{
    agents::{cells, Agent},
    security::sensitive,
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
use vt100::Color;

fn background(color: Color) -> String {
    match color {
        Color::Default => "\x1b[49m".into(),
        Color::Idx(i) => format!("\x1b[48;5;{i}m"),
        Color::Rgb(r, g, b) => format!("\x1b[48;2;{r};{g};{b}m"),
    }
}

impl Preview {
    pub(super) fn draw(&mut self, append: Option<&str>) -> Vec<u8> {
        let Some(d) = &self.draft else {
            return Vec::new();
        };
        let mut line = d.text.clone();
        if !self.pending.keys.chars().all(|c| edit(&mut line, c)) {
            return self.clear();
        }
        if sensitive(&format!("› {line}")) {
            return self.block();
        }
        let s = self.parser.screen();
        let (rows, cols) = s.size();
        if line == d.text {
            return Vec::new();
        }
        if line.width() + 3 >= usize::from(cols) {
            // Use only the composer and blank or separator rows. Never scroll the terminal.
            let mut paint = std::mem::take(&mut self.restore);
            let mut row = d.row;
            let mut width = 0;
            let mut body = String::new();
            if cols < 7 {
                return paint;
            }
            for c in line.chars() {
                let n = c.width().unwrap_or(0);
                if width + n + 3 >= usize::from(cols) {
                    row += 1;
                    if row >= rows
                        || !cells(s, row, 0, cols)
                            .chars()
                            .all(|v| matches!(v, ' ' | '─'))
                    {
                        return paint;
                    }
                    body.push_str(&format!("\x1b[{};1H\x1b[2K  ", row + 1));
                    width = 0;
                }
                body.push(c);
                width += n;
            }
            let mut restore = Vec::new();
            for (r, bytes) in (d.row..=row).zip(s.rows_formatted(0, cols).skip(d.row.into())) {
                restore.extend(format!("\x1b[{};1H\x1b[m\x1b[2K", r + 1).bytes());
                restore.extend(bytes);
            }
            restore.extend(s.attributes_formatted());
            restore.extend(format!("\x1b[{};{}H", d.row + 1, s.cursor_position().1 + 1).bytes());
            self.restore = restore;
            paint.extend(format!("\x1b[{};3H\x1b[K{body}", d.row + 1).bytes());
            return paint;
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
        let bg = s
            .cell(d.row, col as u16)
            .map(|c| c.bgcolor())
            .unwrap_or_default();
        let (begin, end) = if self.agent == Agent::Codex && bg != s.bgcolor() {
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
}
