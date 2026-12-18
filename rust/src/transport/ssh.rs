use std::io::{self, IsTerminal};
use std::process::Command;

pub(crate) fn interactive(host: &str, command: &str, agent: bool, predict: bool) -> Command {
    let mut cmd = Command::new("ssh");
    if agent || (!command.is_empty() && io::stdin().is_terminal()) {
        cmd.arg("-tt");
    }
    cmd.args([
        "-e",
        "~",
        "-oServerAliveInterval=15",
        "-oServerAliveCountMax=3",
    ]);
    if predict {
        cmd.arg("-oBatchMode=yes");
    }
    cmd.args(["--", host]);
    if !command.is_empty() {
        cmd.arg(command);
    }
    cmd
}

pub(super) fn herdr(target: &str, command: &str) -> Command {
    let mut ssh = Command::new("/usr/bin/ssh");
    ssh.args([
        "-T",
        "-oBatchMode=yes",
        "-oConnectTimeout=15",
        "-oServerAliveInterval=5",
        "-oServerAliveCountMax=3",
        "--",
        target,
        command,
    ]);
    ssh
}
