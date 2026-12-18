// Herdr generation 1. Control messages and terminal input stay byte-for-byte intact.
use crate::preview::Preview;
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::io::{self, ErrorKind};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const DATA: u8 = 0;
const CREDIT: u8 = 1;
const CLOSE: u8 = 2;
const RESIZE: u8 = 3;
const LIMIT: usize = 16 << 20;
type Queue = VecDeque<u8>;

fn send(out: &mut Queue, ch: u32, kind: u8, data: &[u8]) {
    out.extend(ch.to_le_bytes());
    out.push_back(kind);
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(data);
}

struct View {
    agent: &'static str,
    rows: u16,
    cols: u16,
    preview: Option<Preview>,
    extra: u64,
    first_paint: bool,
    held: Option<(Instant, Vec<u8>)>,
}

impl View {
    fn reset(&mut self, enabled: bool) {
        self.preview = (enabled
            && (3..=512).contains(&self.rows)
            && (4..=1024).contains(&self.cols)
            && usize::from(self.rows) * usize::from(self.cols) <= 131072)
            .then(|| Preview::new(self.agent, "auto", self.rows, self.cols));
    }

    fn display(&mut self, out: &mut Queue, ch: u32, data: &[u8], original: usize) {
        self.extra += (data.len() - original) as u64;
        for chunk in data.chunks(LIMIT) {
            send(out, ch, DATA, chunk);
        }
    }

    fn flush_snapshot(&mut self, out: &mut Queue, ch: u32) {
        if let Some((_, bytes)) = self.held.take() {
            send(out, ch, DATA, &bytes);
            self.first_paint = false;
        }
    }

    fn clear(&mut self, out: &mut Queue, ch: u32) {
        self.flush_snapshot(out, ch);
        if let Some(p) = &mut self.preview {
            let restore = p.clear();
            self.display(out, ch, &restore, 0);
        }
    }
}

#[derive(Default)]
struct Link {
    requests: HashMap<String, (u16, u16)>,
    views: HashMap<u32, View>,
    local: Queue,
    remote: Queue,
    disabled: bool,
}

impl Link {
    fn control(&mut self, incoming: bool, data: &[u8]) -> Option<()> {
        // Large control payloads (e.g. file listings) do not need inspection.
        if data.len() > 1 << 20 || (incoming && self.requests.is_empty()) {
            return None;
        }
        let m: Value = serde_json::from_slice(data).ok()?;
        let id = m.get("id")?;
        if !(id.is_u64() || id.as_str().is_some_and(|s| s.len() <= 128)) {
            return None;
        }
        let id = id.to_string();
        if !incoming {
            self.requests.remove(&id);
            let args = &m["params"];
            if m["method"] == "terminal.attach"
                && self.requests.len() < 1024
                && matches!(args.get("observe"), None | Some(Value::Bool(false)))
            {
                self.requests.insert(
                    id,
                    (
                        args["rows"].as_u64()?.try_into().ok()?,
                        args["cols"].as_u64()?.try_into().ok()?,
                    ),
                );
            }
            return Some(());
        }
        let (rows, cols) = self.requests.remove(&id)?;
        let result = &m["result"];
        let ch = u32::try_from(result["channel"].as_u64()?).ok()?;
        if ch == 0
            || self.views.len() >= 128
            || self.views.contains_key(&ch)
            || !m["error"].is_null()
        {
            return None;
        }
        let terminal = &result["terminal"];
        // An immediate attach can precede the first agent status.
        let app = terminal["status"]["app"]
            .as_str()
            .or_else(|| terminal["argv"][0].as_str()?.rsplit('/').next())?;
        let agent = match app {
            "codex" => "codex",
            "claude-code" | "claude" => "claude",
            "agy" => "agy",
            _ => return None,
        };
        let mut view = View {
            agent,
            rows,
            cols,
            preview: None,
            extra: 0,
            first_paint: true,
            held: None,
        };
        view.reset(!self.disabled);
        self.views.insert(ch, view);
        Some(())
    }

    fn frame(&mut self, incoming: bool, ch: u32, kind: u8, data: &[u8]) {
        if incoming && kind != DATA {
            if let Some(view) = self.views.get_mut(&ch) {
                view.flush_snapshot(&mut self.local, ch);
            }
        }
        if kind == CLOSE {
            self.views.remove(&ch);
        }
        let dest = if incoming {
            &mut self.local
        } else {
            &mut self.remote
        };
        if ch == 0 {
            send(dest, ch, kind, data);
            if kind == DATA {
                self.control(incoming, data);
            }
            return;
        }
        let Some(view) = self.views.get_mut(&ch) else {
            return send(dest, ch, kind, data);
        };
        if !incoming && kind == CREDIT && data.len() == 4 && view.extra > 0 {
            // The viewer credits previews too. Only the balance belongs to SSH.
            let n = u32::from_le_bytes(data.try_into().unwrap());
            let local = view.extra.min(n as u64);
            view.extra -= local;
            if n as u64 > local {
                send(dest, ch, CREDIT, &(n - local as u32).to_le_bytes());
            }
            return;
        }
        if kind == DATA && !data.is_empty() {
            if let Some(p) = &mut view.preview {
                if incoming {
                    let rendered = p.screen(data);
                    // Herdr can attach mid-repaint. Hold only remote output until
                    // the prompt is usable, never keys typed into an unknown field.
                    if view.first_paint
                        && view.agent == "codex"
                        && p.synchronizing()
                        && view.held.as_ref().map_or(0, |(_, b)| b.len()) + rendered.len() <= 65536
                    {
                        let (_, bytes) = view.held.get_or_insert_with(|| {
                            (Instant::now() + Duration::from_millis(120), Vec::new())
                        });
                        bytes.extend(rendered);
                        return;
                    }
                    view.first_paint = false;
                    if let Some((_, mut bytes)) = view.held.take() {
                        let original = bytes.len() + data.len();
                        bytes.extend(rendered);
                        view.display(&mut self.local, ch, &bytes, original);
                    } else {
                        view.display(&mut self.local, ch, &rendered, data.len());
                    }
                } else {
                    send(&mut self.remote, ch, kind, data);
                    let preview = p.key(data);
                    view.display(&mut self.local, ch, &preview, 0);
                }
                return;
            }
        }
        send(dest, ch, kind, data);
        if kind == RESIZE && data.len() == 4 {
            let cols = u16::from_le_bytes([data[0], data[1]]);
            let rows = u16::from_le_bytes([data[2], data[3]]);
            if (cols, rows) == (view.cols, view.rows) {
                return;
            }
            view.clear(&mut self.local, ch);
            view.cols = cols;
            view.rows = rows;
            view.reset(!self.disabled);
        }
    }

    fn tick(&mut self, now: Instant, disabled: bool, mut next: Instant) -> Instant {
        for (&ch, view) in &mut self.views {
            if let Some((deadline, _)) = view.held {
                if deadline <= now {
                    view.flush_snapshot(&mut self.local, ch);
                } else {
                    next = next.min(deadline);
                }
            }
            if disabled != self.disabled {
                view.clear(&mut self.local, ch);
                view.reset(!disabled);
            }
            if let Some(deadline) = view.preview.as_ref().and_then(Preview::deadline) {
                if deadline <= now {
                    view.clear(&mut self.local, ch)
                } else {
                    next = next.min(deadline)
                }
            }
        }
        self.disabled = disabled;
        next
    }

    fn parse(&mut self, incoming: bool, buf: &mut Vec<u8>, framed: &mut bool) -> io::Result<()> {
        let mut rest = &buf[..];
        while !*framed {
            let Some(end) = rest.iter().position(|&b| b == b'\n') else {
                if rest.len() > 65536 {
                    return Err(io::Error::new(
                        ErrorKind::InvalidData,
                        "oversized Herdr hello",
                    ));
                }
                break;
            };
            let line = &rest[..=end];
            rest = &rest[end + 1..];
            // hc probes a new machine with an unframed hello before attaching.
            let (out, field) = if incoming {
                (&mut self.local, "result")
            } else {
                (&mut self.remote, "params")
            };
            out.extend(line);
            if let Ok(msg) = serde_json::from_slice::<Value>(line) {
                *framed = msg[field]["framed"] == true && (incoming || msg["method"] == "hello");
            }
        }
        while *framed && rest.len() >= 9 {
            let n = u32::from_le_bytes(rest[5..9].try_into().unwrap()) as usize;
            if n > LIMIT {
                return Err(io::Error::new(
                    ErrorKind::InvalidData,
                    "oversized Herdr frame",
                ));
            }
            if rest.len() < n + 9 {
                break;
            }
            self.frame(
                incoming,
                u32::from_le_bytes(rest[..4].try_into().unwrap()),
                rest[4],
                &rest[9..9 + n],
            );
            rest = &rest[9 + n..];
        }
        buf.drain(..buf.len() - rest.len());
        Ok(())
    }
}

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

fn relay(remote_in: RawFd, remote_out: RawFd, off: Option<PathBuf>) -> io::Result<bool> {
    let mut link = Link::default();
    let mut buf = [Vec::new(), Vec::new()];
    let mut framed = [false; 2];
    let mut next_check = Instant::now();
    let mut disabled = false;
    let mut eof = false;
    let mut bytes = [0u8; 65536];
    loop {
        if eof && link.local.is_empty() {
            for (&ch, view) in &mut link.views {
                view.flush_snapshot(&mut link.local, ch);
            }
            if link.local.is_empty() {
                return Ok(true);
            }
        }
        let now = Instant::now();
        if now >= next_check {
            disabled = off.as_ref().is_some_and(|p| p.try_exists().unwrap_or(true));
            next_check = now + Duration::from_secs(1);
        }
        let until = link.tick(now, disabled, next_check);
        let room = link.local.len() < 256 * 1024 && !eof;
        let mut fds = [
            watch(0, libc::POLLIN, room && link.remote.len() < 256 * 1024),
            watch(remote_out, libc::POLLIN, room),
            watch(1, libc::POLLOUT, !link.local.is_empty()),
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
            flush(1, &mut link.local)?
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
            link.parse(i == 1, &mut buf[i], &mut framed[i])?;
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
    let mut ssh = Command::new("/usr/bin/ssh");
    ssh.args([
        "-T",
        "-oBatchMode=yes",
        "-oConnectTimeout=10",
        "-oServerAliveInterval=15",
        "-oServerAliveCountMax=4",
        "--",
        target,
        command,
    ]);
    if !command.ends_with(" connect'") && !command.contains(" connect --session ") {
        return Err(ssh.exec());
    }
    let off = if target
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"_.@-".contains(&b))
    {
        std::env::var_os("HOME").map(|home| {
            PathBuf::from(home)
                .join(".config/sshift")
                .join(format!("{target}.off"))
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
        let result = relay(input.as_raw_fd(), output.as_raw_fd(), off);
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
    fn attach(link: &mut Link) {
        link.frame(
            false,
            0,
            DATA,
            br#"{"method":"terminal.attach","id":1,"params":{"rows":10,"cols":80}}"#,
        );
        link.frame(
            true,
            0,
            DATA,
            br#"{"id":1,"result":{"channel":2,"terminal":{"status":{"app":"claude-code"}}}}"#,
        );
        link.local.clear();
        link.remote.clear();
    }

    #[test]
    fn immediate_attach_before_status() {
        for (exe, active) in [("/opt/homebrew/bin/codex", true), ("/bin/zsh", false)] {
            let mut l = Link::default();
            l.frame(
                false,
                0,
                DATA,
                br#"{"method":"terminal.attach","id":1,"params":{"rows":30,"cols":120}}"#,
            );
            let reply = serde_json::json!({"id":1,"result":{"channel":2,"terminal":{"argv":[exe],"status":null}}});
            l.frame(true, 0, DATA, reply.to_string().as_bytes());
            assert_eq!(l.views.contains_key(&2), active);
        }
    }

    #[test]
    fn first_codex_paint_waits_for_the_complete_prompt() {
        let mut link = Link::default();
        attach(&mut link);
        let view = link.views.get_mut(&2).unwrap();
        view.agent = "codex";
        view.reset(true);
        let prompt =
            "\x1b[6;1H? for shortcuts\x1b[4;1H› Ask Codex to do anything\x1b[4;3H\x1b[?2026l";
        let snapshot = format!("{prompt}\x1b[=5;1u\x1b[?9001l\x1b[?2026h\x1b[1;1H\x1b[J");
        link.frame(true, 2, DATA, snapshot.as_bytes());
        assert!(link.local.is_empty());
        link.frame(false, 2, DATA, b"unconfirmed");
        assert!(link.local.is_empty());
        let mut expected = Queue::new();
        send(&mut expected, 2, DATA, b"unconfirmed");
        assert_eq!(link.remote, expected);
        link.frame(true, 2, DATA, prompt.as_bytes());
        expected.clear();
        send(
            &mut expected,
            2,
            DATA,
            format!("{snapshot}{prompt}").as_bytes(),
        );
        assert_eq!(link.local, expected);
        assert_eq!(link.views[&2].extra, 0);
        link.local.clear();
        link.frame(false, 2, DATA, "한abc".as_bytes());
        assert!(link.local.make_contiguous()[9..].starts_with("\x1b[3G한abc".as_bytes()));
    }

    #[test]
    fn interrupted_snapshot_is_forwarded_once() {
        for event in [Some(CLOSE), Some(RESIZE), None] {
            let mut link = Link::default();
            attach(&mut link);
            let view = link.views.get_mut(&2).unwrap();
            view.agent = "codex";
            view.reset(true);
            let prefix = b"\x1b[?2026h\x1b[1;1H\x1b[J";
            link.frame(true, 2, DATA, prefix);
            let mut expected = Queue::new();
            send(&mut expected, 2, DATA, prefix);
            if let Some(kind) = event {
                let payload = if kind == RESIZE {
                    &[80, 0, 10, 0][..]
                } else {
                    &[]
                };
                link.frame(true, 2, kind, payload);
                send(&mut expected, 2, kind, payload);
            }
            let later = Instant::now() + Duration::from_secs(1);
            link.tick(later, false, later);
            assert_eq!(link.local, expected);
        }
    }

    #[test]
    fn credit_and_resize() {
        let mut l = Link::default();
        attach(&mut l);
        let view = l.views.get_mut(&2).unwrap();
        assert_eq!(view.agent, "claude");
        assert!(view.preview.is_some());
        view.display(&mut l.local, 2, b"preview", 0);
        l.frame(false, 2, CREDIT, &4u32.to_le_bytes());
        assert!(l.remote.is_empty());
        l.frame(false, 2, CREDIT, &9u32.to_le_bytes());
        l.frame(false, 2, DATA, b"\xff\x00");
        let mut expected = Queue::new();
        send(&mut expected, 2, CREDIT, &6u32.to_le_bytes());
        send(&mut expected, 2, DATA, b"\xff\x00");
        assert_eq!(l.remote, expected);
        l.frame(false, 2, RESIZE, &[255; 4]);
        assert!(l.views[&2].preview.is_none());
        l.frame(true, 2, CLOSE, b"");
        assert!(l.views.is_empty());
    }

    #[test]
    fn timeout_and_live_disable_preserve_credit() {
        let mut l = Link::default();
        attach(&mut l);
        let frame = "\x1b[3;1H────────\x1b[5;1H────────\x1b[4;1H❯ ";
        l.frame(true, 2, DATA, frame.as_bytes());
        l.frame(false, 2, DATA, b"x");
        let deadline = l.views[&2].preview.as_ref().unwrap().deadline().unwrap();
        let painted = l.local.len();
        let delayed = Instant::now() + Duration::from_millis(1200);
        l.tick(delayed, false, delayed);
        assert_eq!(l.local.len(), painted, "preview erased before echo");
        l.frame(false, 2, RESIZE, &[80, 0, 10, 0]);
        assert_eq!(
            l.views[&2].preview.as_ref().unwrap().deadline(),
            Some(deadline)
        );
        l.tick(deadline, false, deadline + Duration::from_secs(1));
        assert!(l.local.len() > painted);
        l.tick(deadline, true, deadline);
        let before = l.local.len();
        l.frame(false, 2, DATA, b"y");
        assert_eq!(l.local.len(), before);
        assert_eq!(l.views[&2].extra as usize, before - frame.len() - 3 * 9);
        l.tick(deadline, false, deadline);
        assert!(!l.views[&2].preview.as_ref().unwrap().recognized());
    }

    #[test]
    fn malformed_and_observer_requests_are_transparent() {
        let mut l = Link::default();
        for params in [
            r#"{"rows":10,"cols":80,"observe":true}"#,
            r#"{"rows":10,"cols":80,"observe":0}"#,
            r#"{"rows":-1,"cols":80}"#,
            "null",
        ] {
            let msg = format!(r#"{{"method":"terminal.attach","id":1,"params":{params}}}"#);
            l.frame(false, 0, DATA, msg.as_bytes());
            assert!(l.requests.is_empty());
            assert_eq!(l.remote.len(), msg.len() + 9);
            l.remote.clear();
        }
    }

    #[test]
    fn unframed_machine_probe() {
        let mut link = Link::default();
        for incoming in [false, true] {
            let mut framed = false;
            let mut packet = b"{\"id\":1,\"result\":{}}\n".to_vec();
            let original = packet.clone();
            link.parse(incoming, &mut packet, &mut framed).unwrap();
            assert!(!framed);
            assert_eq!(if incoming { &link.local } else { &link.remote }, &original);
        }
    }

    #[test]
    fn fragmented_hello_and_frame() {
        let mut link = Link::default();
        let mut raw = Queue::from(b"{\"id\":1,\"result\":{\"framed\":true}}\n".to_vec());
        send(&mut raw, 7, DATA, b"\xff\x00\n");
        let mut buf = Vec::new();
        let mut framed = false;
        for &byte in &raw {
            buf.push(byte);
            link.parse(true, &mut buf, &mut framed).unwrap();
        }
        assert_eq!(link.local, raw);
        assert!(buf.is_empty());
        assert!(link.parse(true, &mut vec![255; 9], &mut framed).is_err());
    }
}
