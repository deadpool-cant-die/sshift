use super::Layout;
pub(super) fn matches(layout: &Layout<'_>) -> bool {
    layout.bordered
        && (layout.head.starts_with("❯ ") || layout.head.starts_with("❯\u{a0}"))
        && layout.footer.iter().any(|row| {
            let status = row.to_ascii_lowercase();
            status.contains("for shortcuts")
                || (status.contains("shift+tab")
                    && [
                        "auto mode",
                        "accept edits",
                        "plan mode",
                        "bypass permissions",
                    ]
                    .iter()
                    .any(|mode| status.contains(mode)))
        })
}

pub(super) fn placeholder(hint: &str) -> bool {
    hint.starts_with("Try \"") && hint.ends_with('"') && hint.len() > 6
}
