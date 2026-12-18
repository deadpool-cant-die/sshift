# Transport

- `ssh.rs` builds OpenSSH commands. Keep standalone PTY handling in `pty.rs`, the Herdr process and poll loop in `herdr.rs`, and generation 1 frames in `protocol.rs`.
- Preserve input order, channel boundaries and original byte counts. Only local preview bytes consume extra display credit. Observers and unknown applications pass through.
- Check the active grant before processing each data frame. A timer alone cannot handle revocation between keystrokes.
- Run `cargo test --locked transport -- --include-ignored` and the PTY checks in the Rust README. Verify cleanup on EOF, resize and interrupted snapshots.
