use crate::agents::Draft;

pub(super) fn edit(s: &mut String, c: char) -> bool {
    if c == '\x7f' {
        s.pop().is_some()
    } else {
        s.push(c);
        true
    }
}

// Return a UTF-8 byte boundary in pending edits, including across a soft wrap.
pub(super) fn acknowledged(old: &Draft, current: &Draft, keys: &str) -> Option<usize> {
    let wrapped = current.prior.strip_prefix(&old.prior)?;
    let confirmed = format!("{wrapped}{}", current.text);
    let mut base = old.text.clone();
    let mut ack = (base == confirmed).then_some(0);
    for (i, c) in keys.char_indices() {
        if !edit(&mut base, c) {
            break;
        }
        if base == confirmed {
            ack = Some(i + c.len_utf8());
        }
    }
    ack
}
