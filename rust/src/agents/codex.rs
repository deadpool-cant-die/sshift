use super::Layout;
pub(super) fn matches(layout: &Layout<'_>) -> bool {
    layout.head.starts_with("› ")
        && (layout.bordered || layout.blank_edges)
        && layout.footer.iter().any(|status| {
            status.contains("for shortcuts")
                || status.contains("tab to queue message")
                || status.trim().to_ascii_lowercase().starts_with("gpt-")
        })
}

pub(super) fn placeholder(hint: &str) -> bool {
    hint == "Ask Codex to do anything"
}
