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
5. By default only remote output appears. To preview non-sensitive input,
   open **sshift · 입력 예측 설정** again and choose **15분 허용** for the
   intended agent terminal. This shows permission only. If the agent started
   inside a shell, reattach the tab. Wait for the agent to repaint its input area.
   **허용 취소** revokes the grant before the next input frame. A grant
   expires after 15 minutes and belongs to one host, terminal ID and creation
   time. Other viewers attached to that same terminal through this local
   relay share its setting. A different terminal starts with previews off.

Use the same sshift machine for ordinary shells, editors and agent terminals.
The relay identifies the application at attach time. A shell that later
starts an agent stays in pass-through mode until a new attachment.

The relay forwards input unchanged. Only use it with trusted hosts. Without
a grant the relay never passes typed bytes to its preview renderer. The
standalone CLI runs the underlying command directly unless you specify
`--predict`. That flag enables previews for the lifetime of that invocation.

After granting permission, resizing, or losing track of the input field,
the relay waits for the agent to redraw its prompt at the input position.
If only the cursor moves, you may see remote echo alone until the next redraw.

When previews are enabled, credential detection is heuristic. A hidden
input field can look identical to a normal prompt. Turn previews off before
entering secrets. Disabling previews cannot erase previously displayed
text or prevent the remote application from echoing or recording input.

After upgrading, restart older relay processes when their terminals are
idle. Old versions use different defaults and do not read per-terminal grants.

## Standalone examples

```sh
sshift devbox
sshift devbox -- vim notes.md
sshift --predict devbox -- codex resume
sshift --predict --cwd Dev devbox -- claude --continue
sshift --predict --local --lang ko -- agy
sshift --no-predict devbox -- codex
```

Remote commands use the noninteractive SSH PATH and a POSIX-compatible
shell. An initial tilde is an SSH escape. Type `~~` for a literal tilde
or `~.` at the start of a line to disconnect. Enter can submit a draft.
With `--predict --show-pid`, send SIGUSR1 to that local PID to disable previews
for the rest of the session.

## Verification

```sh
cargo fmt --check
cargo test --locked -- --include-ignored
cargo clippy --locked --all-targets -- -D warnings
cargo build --release --locked
python3 test_pty.py target/release/sshift
node test_mod.mjs
herdr-app check "$PWD/herdr/sshift"
```

The Python PTY test uses a temporary peer for each agent and needs no
login. The Rust tests include sparse updates from Codex 0.177.4 and
Claude Code 2.1.348. When Codex attaches during a synchronized repaint, the relay buffers up to
64 KiB of initial output for up to 120 ms. It never queues unrecognized
input for later display. Wide text wraps into blank or separator rows below the prompt. Previews
stop before overwriting other text or scrolling. The initial timeout is
six seconds. After a matching echo the next timeout uses twice the observed
delay, decays gradually and stays between five and fifteen seconds.
Unknown layouts, incomplete repaints and more than 256 pending characters
can fall back to remote echo.

## Remove

Close your sshift connections first. Forget only the added machine
(for example, `hc machine rm sshift-devbox`). Its remote terminals remain.
Remove the installed sshift mod folder and executable after all entries
using them are gone. Expired grants in `~/.config/sshift/<alias>.tabs/` can be removed.
