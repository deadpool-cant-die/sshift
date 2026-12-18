# sshift

Preview typed characters locally while Codex, Claude Code or agy runs over
SSH. The remote CLI receives the original input. When its display catches
up, sshift reconciles the preview with the terminal output.

**Experimental and under active development.** Prompt recognition depends
on the CLI version and terminal layout. Use a disposable workspace for your
first run. **Starting with 0.2.0, local predictions are off by default.**
Use `--predict` for non-sensitive typing. Keep previews off for authentication.

## Rust CLI and Herdr App on macOS

The native client and the Python prototype both install a command named
`sshift`. Choose one. The Rust installer stops if its destination already exists.

With a current Rust toolchain, OpenSSH and Herdr App installed, run these
commands in the repository root.

```sh
./rust/install.sh
~/.local/bin/sshift --version
```

Open the Herdr command palette and search for **sshift**. Add an SSH alias to
create a separate machine. After opening an agent terminal, choose
**15분 허용** to grant preview permission for 15 minutes. If you started the agent from a shell, reattach the tab first.
Use **허용 취소** to revoke access. The original machine stays available. See [setup, checks and removal](rust/README.md).

## Python CLI

Use Python 3.11+ on macOS or Linux with Git, pipx and OpenSSH. The remote
machine needs the selected CLI on its non-interactive PATH. No remote helper
or terminal manager is required.

```sh
pipx install 'git+https://github.com/justn-hyeok/sshift.git@v0.2.1'
sshift --help
```

## First Python session

Replace `my-host` with a known SSH host. Confirm that noninteractive SSH
authentication already works. Each invocation starts a new CLI process.

```sh
sshift --predict my-host -- codex
sshift --predict --lang ko my-host -- claude
sshift --predict --lang en my-host -- agy
```

To try a locally installed CLI without SSH, run `sshift --predict --local -- codex`.
SSH runs in batch mode. Existing sessions and automatic reconnection are
outside the scope of this release.

## Uninstall

```sh
pipx uninstall sshift
```

## Input

- `en` predicts printable ASCII.
- `ko` predicts ASCII, committed Korean syllables and compatibility jamo.
- `auto` defaults to the same mixed alphabet as `ko`. ASCII takes the single-cell path.

Your OS handles composition and keyboard switching. The relay forwards original
input bytes even when a preview is unavailable. Prediction depends on the CLI
version, terminal layout and prompt wording. It can fall back to remote echo,
particularly during partial repaints, edits inside a line or unsupported text.
It does not reduce network round-trip time.

## Sensitive input

Use `--no-predict` for sessions that may involve passwords, access tokens or
verification codes. This runs SSH or the local CLI directly without a preview
relay.

```sh
sshift --no-predict my-host -- codex
```

With prediction enabled, sshift checks visible terminal text for common
English and Korean credential prompts. It suppresses new previews during
incomplete screen updates. A matching label in ordinary conversation can
also suppress previews.

These checks are heuristic. A remote app can start accepting hidden input
before it sends any new screen content. A normal-looking input field can also
accept secrets. The remote app still controls its own display, history and
logging. Avoid entering secrets in a chat prompt.

### Turn off prediction during a session

Start with `sshift --predict --show-pid my-host -- claude`. From a second **local**
terminal, send `kill -USR1 PID` using the numeric sshift PID printed at launch.
Confirm the process is still the same running wrapper. Wait for
`sshift prediction off` on standard error before typing sensitive input.
If the message is obscured by a redraw, use a new session with
`--no-predict` instead. Prediction stays off until the wrapper exits.
