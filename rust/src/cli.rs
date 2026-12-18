use crate::preview::Preview;
use signal_hook::{flag, low_level::pipe};
use std::fs::File;
use std::io::{self, IsTerminal, Read};
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::{Child, Command};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Instant;

const USAGE: &str = "Usage: sshift [--lang auto|en|ko] [--cwd DIR] [--no-predict | --show-pid]
              (HOST | --local) -- (codex | claude | agy) [ARG...]
  --no-predict  Run directly without a preview or local PTY relay
  --show-pid    Print the PID and acknowledge SIGUSR1 to disable prediction
  --cwd DIR     Start in DIR on the target machine
  At line start, ~. disconnects SSH. Enter may submit your prompt.";

struct Options {
    agent: String,
    lang: String,
    no_predict: bool,
    show_pid: bool,
    command: Command,
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.to_owned())
}

fn parse(args: Vec<String>) -> io::Result<Option<Options>> {
    let mut args = args.into_iter();
    let mut lang = String::from("auto");
    let mut cwd = None;
    let (mut local, mut no_predict, mut show_pid) = (false, false, false);
    let mut positional = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--" => {
                positional.push(args.next().ok_or_else(|| invalid("missing agent"))?);
                break;
            }
            "--help" | "-h" => return Ok(None),
            "--local" => local = true,
            "--no-predict" => no_predict = true,
            "--show-pid" => show_pid = true,
            "--lang" => lang = args.next().ok_or_else(|| invalid("missing language"))?,
            "--cwd" => cwd = Some(args.next().ok_or_else(|| invalid("missing directory"))?),
            _ if arg.starts_with("--lang=") => lang = arg[7..].into(),
            _ if arg.starts_with("--cwd=") => cwd = Some(arg[6..].to_owned()),
            _ if arg.starts_with('-') => return Err(invalid("unknown option, use --help")),
            _ => positional.push(arg),
        }
    }
    if !matches!(lang.as_str(), "auto" | "ko" | "en") {
        return Err(invalid("--lang must be auto, ko or en"));
    }
    if cwd.as_deref() == Some("") {
        return Err(invalid("--cwd requires a directory"));
    }
    if no_predict && show_pid {
        return Err(invalid("--no-predict conflicts with --show-pid"));
    }
    let agent = positional.pop().ok_or_else(|| invalid(USAGE))?;
    if !matches!(agent.as_str(), "codex" | "claude" | "agy") {
        return Err(invalid("expected codex, claude or agy"));
    }
    let command = if local {
        if !positional.is_empty() {
            return Err(invalid("--local takes no host"));
        }
        let mut cmd = Command::new(&agent);
        cmd.args(args);
        if let Some(path) = cwd {
            cmd.current_dir(path);
        }
        cmd
    } else {
        let [host] = positional.as_slice() else {
            return Err(invalid("specify an SSH host or use --local"));
        };
        if host.is_empty() || host.starts_with('-') || host.contains(char::is_whitespace) {
            return Err(invalid("invalid SSH host"));
        }
        let mut remote = shell_words::join(std::iter::once(agent.clone()).chain(args));
        if let Some(path) = cwd {
            let path = if path.starts_with('/') {
                path
            } else {
                format!("./{path}")
            };
            remote = format!("cd {} && exec {remote}", shell_words::quote(&path));
        }
        let mut cmd = Command::new("ssh");
        cmd.args([
            "-tt",
            "-e",
            "~",
            "-oServerAliveInterval=15",
            "-oServerAliveCountMax=3",
            "-oBatchMode=yes",
            "--",
            host,
            &remote,
        ]);
        cmd
    };
    Ok(Some(Options {
        agent,
        lang,
        no_predict,
        show_pid,
        command,
    }))
}

fn check(result: i32) -> io::Result<i32> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

fn size() -> io::Result<libc::winsize> {
    unsafe {
        let mut ws = std::mem::zeroed();
        check(libc::ioctl(0, libc::TIOCGWINSZ, &mut ws))?;
        Ok(ws)
    }
}

fn spawn(mut cmd: Command, mut ws: libc::winsize) -> io::Result<(Child, File)> {
    unsafe {
        let (mut master, mut slave) = (-1, -1);
        check(libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut ws,
        ))?;
        let master = File::from_raw_fd(master);
        let slave = File::from_raw_fd(slave);
        for fd in [&master, &slave] {
            check(libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC))?;
        }
        cmd.stdin(slave.try_clone()?)
            .stdout(slave.try_clone()?)
            .stderr(slave);
        cmd.pre_exec(|| {
            check(libc::setsid())?;
            check(libc::ioctl(0, libc::TIOCSCTTY as _, 0))?;
            Ok(())
        });
        Ok((cmd.spawn()?, master))
    }
}

// stdin and stdout can share status flags. Save both before changing either.
struct Terminal {
    mode: libc::termios,
    flags: [i32; 2],
}

impl Terminal {
    fn raw(master: RawFd) -> io::Result<Self> {
        unsafe {
            let mut mode = std::mem::zeroed();
            check(libc::tcgetattr(0, &mut mode))?;
            let flags = [
                check(libc::fcntl(0, libc::F_GETFL))?,
                check(libc::fcntl(1, libc::F_GETFL))?,
            ];
            let saved = Self { mode, flags };
            libc::cfmakeraw(&mut mode);
            check(libc::tcsetattr(0, libc::TCSANOW, &mode))?;
            for fd in [0, 1, master] {
                let flags = check(libc::fcntl(fd, libc::F_GETFL))?;
                check(libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK))?;
            }
            Ok(saved)
        }
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        unsafe {
            for (fd, flags) in self.flags.iter().enumerate() {
                libc::fcntl(fd as i32, libc::F_SETFL, *flags);
            }
            libc::tcsetattr(0, libc::TCSANOW, &self.mode);
        }
    }
}

fn watch(wake: &UnixStream, signals: &[i32]) -> io::Result<Arc<AtomicBool>> {
    let pending = Arc::new(AtomicBool::new(false));
    for &signal in signals {
        flag::register(signal, pending.clone())?;
        pipe::register(signal, wake.try_clone()?)?;
    }
    Ok(pending)
}

fn pollfd(fd: RawFd, events: i16) -> libc::pollfd {
    libc::pollfd {
        fd: if events == 0 { -1 } else { fd },
        events,
        revents: 0,
    }
}

fn transfer(n: isize) -> io::Result<Option<usize>> {
    if n >= 0 {
        return Ok(Some(n as usize));
    }
    let err = io::Error::last_os_error();
    match err.kind() {
        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock => Ok(None),
        _ if err.raw_os_error() == Some(libc::EIO) => Ok(Some(0)),
        _ => Err(err),
    }
}

fn flush(fd: RawFd, bytes: &mut Vec<u8>) -> io::Result<bool> {
    match transfer(unsafe { libc::write(fd, bytes.as_ptr().cast(), bytes.len()) })? {
        Some(0) => return Ok(false),
        Some(n) => {
            bytes.drain(..n);
        }
        None => {}
    }
    Ok(true)
}

fn relay(
    master: RawFd,
    mut view: Option<Preview>,
    new_view: impl Fn(libc::winsize) -> Preview,
    show_pid: bool,
    mut wake: UnixStream,
    [disable, resize, stop]: [Arc<AtomicBool>; 3],
) -> io::Result<()> {
    use libc::{POLLERR, POLLHUP, POLLIN, POLLOUT};
    const LIMIT: usize = 256 * 1024;
    let _terminal = Terminal::raw(master)?;
    let mut buf = [0u8; 65536];
    let mut input = Vec::new();
    let mut output = Vec::new();
    let mut active = true;
    while active || !output.is_empty() {
        let read = active && output.len() < LIMIT;
        let mut polls = [
            pollfd(wake.as_raw_fd(), POLLIN),
            pollfd(
                0,
                if read && input.len() < LIMIT {
                    POLLIN
                } else {
                    0
                },
            ),
            pollfd(
                master,
                (if read { POLLIN } else { 0 })
                    | (if active && !input.is_empty() {
                        POLLOUT
                    } else {
                        0
                    }),
            ),
            pollfd(1, if output.is_empty() { 0 } else { POLLOUT }),
        ];
        let deadline = view.as_ref().and_then(Preview::deadline);
        let timeout = deadline.map_or(-1, |t| {
            (t.saturating_duration_since(Instant::now()).as_millis() + 1).min(i32::MAX as u128)
                as i32
        });
        if let Err(err) =
            check(unsafe { libc::poll(polls.as_mut_ptr(), polls.len() as _, timeout) })
        {
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(err);
        }
        if polls[0].revents != 0 {
            let _ = wake.read(&mut buf)?;
        }
        if stop.load(Ordering::SeqCst) {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if disable.load(Ordering::SeqCst) {
            if let Some(mut old) = view.take() {
                output.extend(old.clear());
                if show_pid {
                    eprintln!("sshift prediction off\r");
                }
            }
        }
        if polls[3].revents != 0 && !flush(1, &mut output)? {
            break;
        }
        if !active {
            continue;
        }
        if resize.swap(false, Ordering::SeqCst) {
            let ws = size()?;
            check(unsafe { libc::ioctl(master, libc::TIOCSWINSZ, &ws) })?;
            if let Some(v) = &mut view {
                output.extend(v.clear());
                *v = new_view(ws);
            }
        }
        if deadline.is_some_and(|t| t <= Instant::now()) {
            if let Some(v) = &mut view {
                output.extend(v.clear());
            }
        }
        for index in [2, 1] {
            let poll = &polls[index];
            if poll.revents & (POLLIN | POLLHUP | POLLERR) == 0 {
                continue;
            }
            let Some(n) =
                transfer(unsafe { libc::read(poll.fd, buf.as_mut_ptr().cast(), buf.len()) })?
            else {
                continue;
            };
            if n == 0 {
                active = false;
                break;
            }
            let data = &buf[..n];
            if index == 2 {
                if let Some(v) = &mut view {
                    output.extend(v.screen(data));
                } else {
                    output.extend_from_slice(data);
                }
            } else {
                input.extend_from_slice(data);
                if !disable.load(Ordering::SeqCst) {
                    if let Some(v) = &mut view {
                        output.extend(v.key(data));
                    }
                }
            }
        }
        if active && !input.is_empty() && polls[2].revents & POLLHUP == 0 {
            active = flush(master, &mut input)?;
        }
        if !active {
            if let Some(mut old) = view.take() {
                output.extend(old.clear());
            }
        }
    }
    Ok(())
}

pub fn run(args: Vec<String>) -> io::Result<i32> {
    let Some(mut opts) = parse(args)? else {
        println!("{USAGE}");
        return Ok(0);
    };
    if opts.no_predict {
        return Err(opts.command.exec());
    }
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(invalid("sshift requires an interactive terminal"));
    }
    let (wake, sender) = UnixStream::pair()?;
    let disable = watch(&sender, &[libc::SIGUSR1])?;
    let resize = watch(&sender, &[libc::SIGWINCH])?;
    let stop = watch(
        &sender,
        &[libc::SIGTERM, libc::SIGHUP, libc::SIGINT, libc::SIGQUIT],
    )?;
    if opts.show_pid {
        eprintln!("sshift pid={}", std::process::id());
    }
    let ws = size()?;
    let new_view = |s: libc::winsize| Preview::new(&opts.agent, &opts.lang, s.ws_row, s.ws_col);
    let (mut child, master) = spawn(opts.command, ws)?;
    let result = relay(
        master.as_raw_fd(),
        Some(new_view(ws)),
        new_view,
        opts.show_pid,
        wake,
        [disable, resize, stop],
    );
    drop(master);
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    result?;
    Ok(status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(1)))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn options(args: &[&str]) -> io::Result<Options> {
        parse(args.iter().map(|x| x.to_string()).collect()).map(Option::unwrap)
    }

    #[test]
    fn passthrough() {
        let o = options(&[
            "--no-predict",
            "--cwd",
            "a b",
            "--local",
            "--",
            "claude",
            "--continue",
            "--lang",
            "other",
        ])
        .unwrap();
        assert!(o.no_predict);
        assert_eq!(
            o.command.get_current_dir().unwrap(),
            std::path::Path::new("a b")
        );
        assert_eq!(
            o.command.get_args().collect::<Vec<_>>(),
            ["--continue", "--lang", "other"]
        );
    }

    #[test]
    fn remote() {
        let o = options(&["server", "--cwd", "a'b", "--", "codex", "resume", "a b", ""]).unwrap();
        let args: Vec<_> = o.command.get_args().map(|a| a.to_str().unwrap()).collect();
        assert!(args.windows(2).any(|w| w == ["-e", "~"]));
        assert!(args.contains(&"-oServerAliveInterval=15"));
        assert_eq!(
            shell_words::split(args.last().unwrap()).unwrap(),
            ["cd", "./a'b", "&&", "exec", "codex", "resume", "a b", ""]
        );
    }

    #[test]
    fn reject_invalid_commands() {
        for args in [
            &["--local", "--", "bash"][..],
            &["--local", "host", "agy"],
            &["--local", "--show-pid", "--no-predict", "codex"],
            &["-oProxyCommand=bad", "--", "agy"],
        ] {
            assert!(options(args).is_err());
        }
    }
}
