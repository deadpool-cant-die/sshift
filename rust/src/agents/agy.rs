use super::{Color, Layout};
fn plain(layout: &Layout<'_>) -> bool {
    layout.cursor_color == Color::Default
        && layout
            .footer
            .first()
            .is_some_and(|row| row.starts_with("? for shortcuts"))
}

pub(super) fn matches(layout: &Layout<'_>) -> bool {
    layout.bordered
        && layout.head.starts_with("> ")
        && layout
            .footer
            .iter()
            .any(|row| row.contains("for shortcuts"))
        && (plain(layout) || layout.head_color == Color::Idx(12))
}

pub(super) fn placeholder(layout: &Layout<'_>, hint: &str) -> bool {
    hint.starts_with("Auto mode:") && (plain(layout) || layout.hint_color == Color::Idx(8))
}
