# Agent layouts

Use `mod.rs` for shared cell extraction and the Agent and Draft types. Put markers, footer rules and placeholder recognition for each program in its matching module.

- Require a recognizable composer and supporting screen context. Reject ambiguous layouts.
- For a new layout, add a sanitized positive frame and a similar negative frame to `../prediction/tests.rs`.
- Check both single-width text and Korean input with `cargo test --locked prediction` from the Rust directory.
