# Local preview engine

- The Preview facade coordinates screen updates and input. Decode fragments in `input.rs`, track pending edits in `state.rs`, reconcile echoes in `reconcile.rs` and keep timing in `latency.rs`.
- Cancelling an overlay preserves in-flight edits. Blocking a sensitive field discards them. Never delay input to the remote application.
- `render.rs` must restore cursor position and occupied cells before remote output. Avoid scrolling or overwriting unrelated rows.
- Test transitions with a terminal parser. Include fragmented UTF-8, mouse reports, partial echoes, Enter, wrapping, cancellation and delayed redraws. Keep time-based unit tests deterministic.
