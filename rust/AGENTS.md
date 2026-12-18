# Native client

Run from this directory with stable Rust. The verification commands in `README.md` cover the release binary, extended relay stress test, PTY peers and Herdr mod. Also run `cargo fmt --check`.

- Keep the release version in sync across Cargo.toml, Cargo.lock and the release tag.
- Test the archive with a disposable HOME. The installer must leave existing binaries and mods untouched.
- Keep the archive self-contained with the binary, installer, README, mod, license and dependency notices. Exclude generated editor declarations and local paths.
