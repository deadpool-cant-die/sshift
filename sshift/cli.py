"""Local echo for interactive agent terminals."""

import argparse
import os
import select
import signal
import sys
import termios
import time
import tty

from .prediction import make_view


def command(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lang", choices=("auto", "en", "ko"), default="auto")
    parser.add_argument("--local", action="store_true", help="run the agent directly")
    privacy = parser.add_mutually_exclusive_group()
    privacy.add_argument(
        "--predict",
        dest="no_predict",
        action="store_false",
        help="preview non-sensitive input locally for this session",
    )
    privacy.add_argument(
        "--no-predict",
        action="store_true",
        help="exec the target without preview or a local PTY relay",
    )
    parser.set_defaults(no_predict=True)
    parser.add_argument(
        "--show-pid",
        action="store_true",
        help="print wrapper PID to stderr and acknowledge SIGUSR1 (turn prediction off for the session)",
    )
    parser.add_argument("host", nargs="?")
    parser.add_argument("agent", choices=("codex", "claude", "agy"))
    args = parser.parse_args(argv)
    if args.show_pid and args.no_predict:
        parser.error("--show-pid requires --predict")
    if args.local:
        if args.host is not None:
            parser.error("--local takes no host")
        return args, [args.agent]
    if (
        not args.host
        or args.host.startswith("-")
        or any(c.isspace() for c in args.host)
    ):
        parser.error("specify an SSH host or use --local")
    return args, [
        "ssh",
        "-tt",
        "-e",
        "none",
        "-oBatchMode=yes",
        "--",
        args.host,
        args.agent,
    ]


# Bound both queues while continuing to drain the opposite direction.
LIMIT = 256 * 1024
CHUNK = 65536


def receive(fd):
    try:
        return os.read(fd, CHUNK)
    except BlockingIOError:
        return None


def flush(fd, queue):
    try:
        sent = os.write(fd, queue)
    except BlockingIOError:
        return
    del queue[:sent]


def relay(fd, wake, args):
    import codecs
    import errno

    decoder = codecs.getincrementaldecoder("utf-8")(errors="replace")

    def new_view():
        return make_view(args.agent, args.lang, *termios.tcgetwinsize(0))

    view = new_view()
    to_child, to_screen = bytearray(), bytearray()

    def disable_if_requested():
        nonlocal view
        if view is not None and getattr(args, "no_predict", False):
            to_screen.extend(view.clear())
            view = None
            if args.show_pid:
                print("sshift prediction off", file=sys.stderr, flush=True)

    active = True
    disable_if_requested()
    while active or to_screen:
        reads = [wake]
        writes = []
        if active and len(to_screen) < LIMIT:
            reads.append(fd)
            if len(to_child) < LIMIT:
                reads.append(0)
        if active and to_child:
            writes.append(fd)
        if to_screen:
            writes.append(1)
        timeout = (
            max(0, view.until - time.monotonic())
            if active and view is not None and view.pending
            else None
        )
        ready, writable, _ = select.select(reads, writes, [], timeout)
        disable_if_requested()
        if 1 in writable:
            flush(1, to_screen)
        if not active:
            if wake in ready:
                receive(wake)
            continue
        if wake in ready:
            # Only this loop mutates Preview, even during a resize storm.
            receive(wake)
        size = termios.tcgetwinsize(0)
        try:
            if wake in ready:
                termios.tcsetwinsize(fd, size)
                if view is not None:
                    to_screen.extend(view.clear())
                    view.resize(*size)
            if view is not None and view.pending and time.monotonic() >= view.until:
                to_screen.extend(view.clear())
            if fd in ready:
                data = receive(fd)
                if data == b"":
                    if view is not None and args.agent in ("codex", "agy"):
                        to_screen.extend(view.clear())
                    active = False
                    continue
                if data:
                    to_screen.extend(
                        data if view is None else view.screen(data, size[1])
                    )
            if 0 in ready:
                data = receive(0)
                if data == b"":
                    break
                if data:
                    to_child.extend(data)
                    disable_if_requested()
                    if view is not None:
                        text = decoder.decode(data)
                        if text:
                            to_screen.extend(view.key(text.encode(), size[1]))
            if to_child and (fd in writable or 0 in ready):
                flush(fd, to_child)
        except OSError as exc:
            if exc.errno != errno.EIO:
                raise
            if view is not None and args.agent in ("codex", "agy"):
                to_screen.extend(view.clear())
            active = False


def main():
    args, argv = command(sys.argv[1:])
    if args.no_predict:
        try:
            os.execvp(argv[0], argv)
        except OSError as exc:
            sys.exit(str(exc))
    if sys.version_info < (3, 11) or not (os.isatty(0) and os.isatty(1)):
        sys.exit("sshift requires Python 3.11+ and an interactive terminal")
    mode = termios.tcgetattr(0)
    size = termios.tcgetwinsize(0)

    def disable(*_):
        # Keep the request even when the signal wake pipe is full.
        args.no_predict = True

    signal.signal(signal.SIGUSR1, disable)
    if args.show_pid:
        print(f"sshift pid={os.getpid()}", file=sys.stderr, flush=True)
    pid, fd = os.forkpty()
    if not pid:
        termios.tcsetwinsize(0, size)
        try:
            os.execvp(argv[0], argv)
        except OSError as exc:
            sys.exit(str(exc))

    def stop(*_):
        raise SystemExit(1)

    # stdin and stdout may share one open file description.
    blocking = [os.get_blocking(i) for i in (0, 1)]
    wake, notify = os.pipe()
    os.set_blocking(notify, False)
    previous = signal.set_wakeup_fd(notify, warn_on_full_buffer=False)
    try:
        signal.signal(signal.SIGWINCH, lambda *_: None)
        signal.signal(signal.SIGHUP, stop)
        signal.signal(signal.SIGTERM, stop)
        tty.setraw(0, termios.TCSANOW)
        for i in (0, 1, fd, wake):
            os.set_blocking(i, False)
        relay(fd, wake, args)
    finally:
        signal.set_wakeup_fd(previous)
        for i, value in enumerate(blocking):
            os.set_blocking(i, value)
        os.close(wake)
        os.close(notify)
        os.close(fd)
        termios.tcsetattr(0, termios.TCSANOW, mode)
    return os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1])


if __name__ == "__main__":
    sys.exit(main())
