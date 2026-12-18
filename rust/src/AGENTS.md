# Native entry points

- `main.rs` dispatches version requests, Herdr and standalone invocations. Parse standalone arguments in `cli.rs`. Direct execution is the default.
- Keep credential labels and grant checks in `security.rs`. A missing, expired, malformed or unreadable grant must leave prediction disabled.
- Transport owns raw bytes. Agents recognize remote layouts. Prediction decides what to draw locally. Keep those dependencies one-way.
- Test both allowed and denied input when changing the CLI or security boundary. Run the full Rust suite before release.
