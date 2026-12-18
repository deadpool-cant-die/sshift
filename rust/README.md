# sshift for Herdr

The Rust client runs on the Mac where you type. Herdr Core and the agent
run on the SSH host. The remote host does not need sshift. The standalone
CLI also runs without Herdr.

## Install on macOS

Use OpenSSH and Herdr App with Core 0.1.23. Run `./install.sh` from the
extracted macOS arm64 package. When installing from source, run the same
command in `rust/` with a current stable Rust toolchain. The installer leaves existing
installations untouched. It puts the executable in `~/.local/bin` and the
mod under `$HERDR_APP_HOME/mods` (default `~/.config/herdr-app/mods`).

1. Check that your SSH alias can connect without a password prompt and
   the remote machine already has a compatible Herdr Core.
2. Open the Herdr command palette and select **sshift · 입력 예측 설정**.
3. Enter the SSH alias, for example `devbox`, and select **머신 추가**.
4. Open a new terminal on **sshift-devbox**. Start Codex, Claude Code or agy.
   Existing tabs on **devbox** stay on their original connection. The new
   entry uses its own remote Core session named `sshift`.
5. Use **켜짐 · 끄기** to stop previews on that host. Allow one second.
   When you turn previews back on, the agent may need to repaint its prompt.

The relay observes interactive agent attachments. Shells, file transfers
and observer streams pass through. It forwards typed bytes unchanged and
only adds preview bytes to the local display. Only use it with trusted
hosts. Credential detection is heuristic. For sensitive input, use the
original connection or start the standalone CLI with `--no-predict`.

## Standalone examples

```sh
sshift devbox -- codex resume
sshift --cwd Dev devbox -- claude --continue
sshift --local --lang ko -- agy
sshift --no-predict devbox -- codex
```

Remote commands use the noninteractive SSH PATH and a POSIX-compatible
shell. An initial tilde is an SSH escape. Type `~~` for a literal tilde
or `~.` at the start of a line to disconnect. Enter can submit a draft.
With `--show-pid`, send SIGUSR1 to that local PID to disable previews
for the rest of the session.

## Verification

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo build --release --locked
python3 test_pty.py target/release/sshift
herdr-app check "$PWD/herdr/sshift"
```

The Python PTY test uses a temporary peer for each agent and needs no
login. The Rust tests include sparse updates from Codex 0.177.4 and
Claude Code 2.1.348. When Codex attaches during a synchronized repaint, the relay buffers up to
64 KiB of initial output for up to 120 ms. It never queues unrecognized
input for later display. A prompt in the middle of a repaint, a wrap boundary,
or an unfamiliar layout can fall back to remote echo.

## Remove

Close your sshift connections first. Forget only the added machine
(for example, `hc machine rm sshift-devbox`). Its remote terminals remain.
Remove the installed sshift mod folder and executable after all entries
using them are gone. Host preferences use `~/.config/sshift/<alias>.off`.
