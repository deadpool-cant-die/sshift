use super::protocol::{Link, Queue};
use std::io::{self, ErrorKind};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

fn nonblocking(fd: RawFd) -> io::Result<i32> {
    let old = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if old < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, old | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(old)
}

fn flush(fd: RawFd, q: &mut Queue) -> io::Result<()> {
    let data = q.as_slices().0;
    let n = unsafe { libc::write(fd, data.as_ptr().cast(), data.len()) };
    if n < 0 {
        let err = io::Error::last_os_error();
        if !matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) {
            return Err(err);
        }
    } else {
        q.drain(..n as usize);
    }
    Ok(())
}

fn watch(fd: RawFd, events: i16, active: bool) -> libc::pollfd {
    libc::pollfd {
        fd: if active { fd } else { -1 },
        events,
        revents: 0,
    }
}

fn relay(
    local_in: RawFd,
    local_out: RawFd,
    remote_in: RawFd,
    remote_out: RawFd,
    base: Option<PathBuf>,
) -> io::Result<bool> {
    let mut link = Link::new(base);
    let mut buf = [Vec::new(), Vec::new()];
    let mut eof = false;
    let mut bytes = [0u8; 65536];
    loop {
        if eof && link.local.is_empty() {
            link.flush_snapshots();
            if link.local.is_empty() {
                return Ok(true);
            }
        }
        let now = Instant::now();
        let until = link.tick(now, now + Duration::from_secs(1));
        let room = link.local.len() < 256 * 1024 && !eof;
        let mut fds = [
            watch(
                local_in,
                libc::POLLIN,
                room && link.remote.len() < 256 * 1024,
            ),
            watch(remote_out, libc::POLLIN, room),
            watch(local_out, libc::POLLOUT, !link.local.is_empty()),
            watch(remote_in, libc::POLLOUT, !eof && !link.remote.is_empty()),
        ];
        let timeout = until.saturating_duration_since(now).as_millis() as i32 + 1;
        if unsafe { libc::poll(fds.as_mut_ptr(), 4, timeout) } < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == ErrorKind::Interrupted {
                continue;
            }
            return Err(err);
        }
        if fds[2].revents != 0 {
            flush(local_out, &mut link.local)?
        }
        if fds[3].revents != 0 {
            flush(remote_in, &mut link.remote)?
        }
        // Update the credential guard before processing simultaneously ready keys.
        for i in [1, 0] {
            if fds[i].revents == 0 {
                continue;
            }
            let n = unsafe { libc::read(fds[i].fd, bytes.as_mut_ptr().cast(), bytes.len()) };
            if n < 0 {
                let err = io::Error::last_os_error();
                if matches!(err.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) {
                    continue;
                }
                return Err(err);
            }
            if n == 0 {
                if i == 0 {
                    return Ok(false);
                }
                eof = true;
                break;
            }
            buf[i].extend_from_slice(&bytes[..n as usize]);
            link.parse(i == 1, &mut buf[i])?;
        }
    }
}

pub fn run(args: Vec<String>) -> io::Result<i32> {
    let [target, command] = args.as_slice() else {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "expected herdr TARGET COMMAND",
        ));
    };
    if target.is_empty() || target.starts_with('-') || target.chars().any(char::is_whitespace) {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "invalid SSH target",
        ));
    }
    let mut ssh = super::ssh::herdr(target, command);
    if !command.ends_with(" connect'") && !command.contains(" connect --session ") {
        return Err(ssh.exec());
    }
    let base = if target
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"_.@-".contains(&b))
    {
        std::env::var_os("HOME").map(|home| {
            PathBuf::from(home)
                .join(".config/sshift")
                .join(format!("{target}.tabs"))
        })
    } else {
        None
    };
    let mut child = ssh.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    let input = child.stdin.take().unwrap();
    let output = child.stdout.take().unwrap();
    let result = (|| {
        nonblocking(input.as_raw_fd())?;
        let old = nonblocking(1)?;
        let result = relay(0, 1, input.as_raw_fd(), output.as_raw_fd(), base);
        unsafe {
            libc::fcntl(1, libc::F_SETFL, old);
        }
        result
    })();
    drop(input);
    drop(output);
    if !matches!(result, Ok(true)) {
        let _ = child.kill();
    }
    let status = child.wait()?;
    if !result? {
        return Ok(0);
    }
    Ok(status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or(1)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;

    #[test]
    fn slow_viewer_receives_all_frames_before_eof() {
        let (mut viewer, local) = UnixStream::pair().unwrap();
        let (mut peer, remote) = UnixStream::pair().unwrap();
        let mut data = b"{\"result\":{\"framed\":true}}\n".to_vec();
        data.extend([7, 0, 0, 0, 0]);
        const SIZE: u32 = 1 << 20;
        data.extend(SIZE.to_le_bytes());
        data.extend((0..SIZE).map(|i| (i % 251) as u8));
        let expected = data.clone();
        let writer = std::thread::spawn(move || {
            peer.write_all(&data).unwrap();
            peer.shutdown(std::net::Shutdown::Write).unwrap();
        });
        local.set_nonblocking(true).unwrap();
        viewer
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let worker = std::thread::spawn(move || {
            let fd = remote.as_raw_fd();
            relay(local.as_raw_fd(), local.as_raw_fd(), fd, fd, None).unwrap()
        });
        let mut received = Vec::new();
        let mut piece = [0; 1024];
        loop {
            let n = viewer.read(&mut piece).unwrap();
            if n == 0 {
                break;
            }
            received.extend_from_slice(&piece[..n]);
        }
        writer.join().unwrap();
        assert!(worker.join().unwrap());
        assert_eq!(received.len(), expected.len());
        assert!(received == expected);
    }
}
