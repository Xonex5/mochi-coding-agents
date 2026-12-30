//! The process behind a session, so a session whose agent was killed goes
//! away. A pid alone may be given to another program later, so the time the
//! process started, from `/proc`, goes with it.

use std::fmt;
use std::os::fd::OwnedFd;
use std::path::Path;
use std::str::FromStr;

use rustix::process::{Pid, PidfdFlags, pidfd_open};
use serde::{Deserialize, Serialize};
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;

/// How many processes up the hook looks for its agent: a shell or two may
/// sit in between.
const DEPTH: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Process {
    pid: i32,
    /// In clock ticks since boot, as `/proc/<pid>/stat` has it.
    started: u64,
}

/// `<pid>:<start>`, as the hook passes it on.
impl fmt::Display for Process {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}:{}", self.pid, self.started)
    }
}

impl FromStr for Process {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let parsed = text.split_once(':').and_then(|(pid, started)| {
            Some(Self {
                pid: pid.parse().ok().filter(|pid| *pid > 1)?,
                started: started.parse().ok()?,
            })
        });
        parsed.ok_or_else(|| "a process is <pid>:<start time>, or - when unknown".to_owned())
    }
}

/// What `/proc/<pid>/stat` says of a process.
#[derive(Debug, PartialEq)]
struct Stat {
    name: String,
    parent: i32,
    started: u64,
}

impl Stat {
    fn read(pid: i32) -> Option<Self> {
        Self::parse(&String::from_utf8_lossy(
            &std::fs::read(format!("/proc/{pid}/stat")).ok()?,
        ))
    }

    /// The name is in parentheses and may hold any character, spaces and
    /// parentheses included, so the fields count from the last one.
    fn parse(text: &str) -> Option<Self> {
        let (head, tail) = text.rsplit_once(')')?;
        let fields: Vec<&str> = tail.split_whitespace().collect();
        Some(Self {
            name: head.split_once('(')?.1.to_owned(),
            parent: fields.get(1)?.parse().ok()?,
            started: fields.get(19)?.parse().ok()?,
        })
    }
}

impl Process {
    /// The process `pid` names now.
    pub fn of(pid: i32) -> Option<Self> {
        Some(Self {
            pid,
            started: Stat::read(pid)?.started,
        })
    }

    /// The agent that ran this hook: the nearest parent that is Claude Code.
    /// `None` when none looks like it, rather than a guess that never ends,
    /// like the systemd a dead agent leaves its children to.
    pub fn agent() -> Option<Self> {
        let mut pid = rustix::process::getppid()?.as_raw_pid();
        for _ in 0..DEPTH {
            let stat = Stat::read(pid)?;
            let program = std::fs::read_link(format!("/proc/{pid}/exe")).unwrap_or_default();
            if is_agent(&stat.name, &program) {
                return Some(Self {
                    pid,
                    started: stat.started,
                });
            }
            pid = stat.parent;
            if pid <= 1 {
                return None;
            }
        }
        None
    }

    /// Something that turns readable when the process ends. `None` when it's
    /// gone already, or its pid belongs to another by now.
    pub fn watch(self) -> Option<AsyncFd<OwnedFd>> {
        let fd = pidfd_open(Pid::from_raw(self.pid)?, PidfdFlags::empty()).ok()?;
        // Read after opening: the descriptor stays on one process, so if the
        // start time is right now, it was right when it was opened.
        if Self::of(self.pid)? != self {
            return None;
        }
        // SAFETY: an `OwnedFd` is open, always the same descriptor, and the
        // `AsyncFd` owns it until it's dropped.
        unsafe { AsyncFd::register_with_interest(fd, Interest::READABLE) }.ok()
    }
}

/// Whether a process is Claude Code: the native program, by its name or by
/// a directory like `~/.local/share/claude/versions`, or the npm package,
/// which Node or Bun runs. Nix starts programs from a script, and renames
/// them like `.claude-wrapped`.
fn is_agent(name: &str, program: &Path) -> bool {
    let wrapped = name
        .strip_prefix('.')
        .and_then(|name| name.split_once("-wrapped"));
    let name = wrapped.map_or(name, |(name, _)| name);
    matches!(name, "claude" | "node" | "bun")
        || program
            .components()
            .any(|part| matches!(part.as_os_str().to_str(), Some("claude" | "claude-code")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_survives_odd_names() {
        let tail = "S 41 7 7 0 -1 4194560 1 2 3 4 5 6 7 8 20 0 1 0 987654 1 2 3";
        assert_eq!(
            Stat::parse(&format!("42 (a ) b(c) {tail}")),
            Some(Stat {
                name: "a ) b(c".into(),
                parent: 41,
                started: 987_654,
            })
        );
        assert_eq!(Stat::parse("42 (cut"), None);
        assert_eq!(Stat::parse("42 (cut) S 1"), None);
    }

    #[test]
    fn processes_go_over_the_wire() {
        let process = Process {
            pid: 42,
            started: 7,
        };
        assert_eq!(process.to_string().parse(), Ok(process));
        for bad in ["", "42", "42:", ":7", "1:7", "-5:7", "0:7", "x:y"] {
            assert!(bad.parse::<Process>().is_err(), "{bad}");
        }
    }

    #[test]
    fn claude_code_is_told_from_shells() {
        assert!(is_agent("claude", Path::new("/opt/claude-code/bin/claude")));
        assert!(is_agent(
            "2.1.346",
            Path::new("/home/me/.local/share/claude/versions/2.1.346")
        ));
        assert!(is_agent("node", Path::new("/usr/bin/node")));
        assert!(is_agent(
            ".claude-wrapped",
            Path::new("/nix/store/abc-claude-code-2.1.352/bin/.claude-wrapped")
        ));
        for (name, program) in [
            ("sh", "/usr/bin/bash"),
            ("systemd", "/usr/lib/systemd/systemd"),
            ("t3code", "/opt/t3code-bin/t3code"),
            (".foot-wrapped", "/nix/store/abc-foot/bin/.foot-wrapped"),
        ] {
            assert!(!is_agent(name, Path::new(program)), "{name}");
        }
    }

    #[tokio::test]
    async fn a_watch_sees_the_process_end_and_a_reused_pid() {
        let mut child = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let process = Process::of(child.id() as i32).unwrap();
        let watch = process.watch().unwrap();

        // The same pid, started at another time: not the process it was.
        let other = Process {
            started: process.started + 1,
            ..process
        };
        assert!(other.watch().is_none());

        child.kill().unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), watch.readable())
            .await
            .unwrap()
            .unwrap()
            .retain_ready();
        child.wait().unwrap();
        assert!(process.watch().is_none());
    }
}
