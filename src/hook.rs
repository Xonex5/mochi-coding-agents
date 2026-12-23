//! `coding-agents hook`: a Claude Code hook, passed on to the plugin.
//!
//! Claude Code runs it with a JSON object on stdin, which names the session,
//! its folder and the event. It turns that into one `report` command and
//! sends it to mochid's socket, the same message `mochi ipc coding-agents
//! report ...` sends, without starting `mochi` for each tool call.
//!
//! It must never hold up or fail the agent: it prints nothing on stdout,
//! always exits 0, and gives up after [`PATIENCE`] whatever it waits for.
//! What it doesn't need of the JSON, like the prompt, a tool's input or the
//! transcript's path, isn't even parsed into a value, and its messages never
//! quote the JSON.

use std::io::{BufRead, BufReader, IsTerminal, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use mochi_sdk::protocol::{self, ClientMessage, DaemonMessage, ErrorCode, MAX_LINE, Role};
use serde::Deserialize;

use crate::process::Process;
use crate::sessions::Event;

/// How long the whole hook may take. Claude Code gives the ones of a closing
/// session a second and a half together.
const PATIENCE: Duration = Duration::from_millis(500);
/// How long a folder's name gets.
const LONGEST_NAME: usize = 80;

/// What the hook reads of its JSON. Anything else is skipped.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Input {
    session_id: String,
    hook_event_name: String,
    cwd: Option<PathBuf>,
    /// The subagent the event happened in.
    agent_id: Option<String>,
    /// `Notification`: why it notifies.
    notification_type: Option<String>,
    /// `PreToolUse`: only to know a question to the user.
    tool_name: Option<String>,
    /// `PostToolUseFailure`: the user stopped the tool.
    is_interrupt: Option<bool>,
    /// `Stop`: what still runs.
    background_tasks: Option<Vec<Task>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Task {
    r#type: String,
    status: String,
}

impl Task {
    /// Whether the session goes on by itself once it's done. A shell command
    /// or a monitor in the background may run forever, like a dev server.
    fn wakes_the_session(&self) -> bool {
        matches!(self.r#type.as_str(), "subagent" | "workflow")
            && matches!(self.status.as_str(), "running" | "pending")
    }
}

impl Input {
    /// What the event means for its session: see Claude Code's hooks
    /// reference. `None` when it says nothing about its state.
    fn event(&self) -> Option<Event> {
        let of_agent = self.agent_id.as_deref().is_some_and(|id| !id.is_empty());
        Some(match self.hook_event_name.as_str() {
            "SessionStart" => Event::Started,
            "UserPromptSubmit" => Event::Prompt,
            "PreToolUse" if self.tool_name.as_deref() == Some("AskUserQuestion") => Event::Waiting,
            // The `Interrupt` that comes with it says the rest.
            "PostToolUseFailure" if self.is_interrupt == Some(true) => return None,
            "PreToolUse" | "PostToolUse" | "PostToolUseFailure" | "PermissionDenied"
            | "ElicitationResult" => Event::Working,
            "PermissionRequest" | "Elicitation" => Event::Waiting,
            // Only the ones about a dialog in this session: `idle_prompt`
            // comes a minute after a turn ended, and `agent_needs_input` is
            // about another session.
            "Notification" => match self.notification_type.as_deref()? {
                "permission_prompt" | "elicitation_dialog" | "elicitation_url_dialog" => {
                    Event::Reminder
                }
                _ => return None,
            },
            "SubagentStop" => Event::AgentDone,
            // A subagent's end is `SubagentStop`; never take one for the
            // session's.
            "Stop" | "StopFailure" | "Interrupt" | "SessionEnd" if of_agent => return None,
            "Stop" => {
                let tasks = self.background_tasks.as_deref().unwrap_or_default();
                if tasks.iter().any(Task::wakes_the_session) {
                    Event::Background
                } else {
                    Event::Done
                }
            }
            "StopFailure" => Event::Done,
            "Interrupt" => Event::Interrupted,
            "SessionEnd" => Event::Ended,
            _ => return None,
        })
    }

    /// The words of the `report` action for this event. `project` is
    /// `CLAUDE_PROJECT_DIR`, where the session started: `cwd` moves with
    /// every `cd`.
    fn report(&self, project: Option<PathBuf>, process: Option<Process>) -> Option<Vec<String>> {
        if self.session_id.trim().is_empty() {
            return None;
        }
        let event = self.event()?;
        let or_none = |text: Option<String>| {
            text.filter(|text| !text.is_empty())
                .unwrap_or_else(|| "-".to_owned())
        };
        let mut words = vec![
            self.session_id.clone(),
            event.name().to_owned(),
            or_none(process.map(|process| process.to_string())),
            or_none(self.agent_id.clone()),
        ];
        let project = project.filter(|project| !project.as_os_str().is_empty());
        words.extend(folder(project.as_deref().or(self.cwd.as_deref())));
        Some(words)
    }
}

/// The repository a git worktree belongs to. T3 Code names the worktrees it
/// makes like `t3-2845d81e-16588cf44ca42778`, which says nothing about the
/// project.
fn repository(worktree: &Path) -> Option<PathBuf> {
    // In a worktree `.git` is a file that says where its git directory is:
    // `gitdir: /home/me/code/mochi/.git/worktrees/fix`.
    let text = std::fs::read_to_string(worktree.join(".git")).ok()?;
    let gitdir = Path::new(text.strip_prefix("gitdir:")?.trim());
    let worktrees = gitdir.parent()?;
    let git = worktrees.parent()?;
    let known = worktrees.ends_with("worktrees") && git.ends_with(".git");
    known.then(|| git.parent().map(Path::to_owned)).flatten()
}

/// A project folder's own name, without anything that would break a line: the
/// repository's in a git worktree.
fn folder(path: Option<&Path>) -> Option<String> {
    let path = path?;
    let repository = repository(path);
    let name = repository
        .as_deref()
        .and_then(Path::file_name)
        .or_else(|| path.file_name())?
        .to_string_lossy();
    let name: String = name
        .chars()
        .filter(|char| !char.is_control())
        .take(LONGEST_NAME)
        .collect();
    Some(name).filter(|name| !name.trim().is_empty())
}

/// Runs the hook, and returns in time whatever happens. The caller then
/// exits 0, which also ends the thread if it's still waiting.
pub fn hook() {
    // A panic would print more than it should.
    std::panic::set_hook(Box::new(|_| {}));
    let (sender, receiver) = mpsc::channel();
    let started = std::thread::Builder::new().spawn(move || {
        let _ = sender.send(try_hook());
    });
    let problem = match started {
        Err(_) => Some("cannot start a thread"),
        Ok(_) => match receiver.recv_timeout(PATIENCE) {
            Ok(result) => result.err(),
            Err(_) => Some("gave up waiting"),
        },
    };
    if let Some(problem) = problem {
        // Claude Code only logs it, with `--debug`.
        let _ = writeln!(std::io::stderr(), "coding-agents hook: {problem}");
    }
}

fn try_hook() -> Result<(), &'static str> {
    let mut stdin = std::io::stdin();
    if stdin.is_terminal() {
        return Err("reads a hook's JSON on stdin; Claude Code passes it");
    }
    // All of it, so Claude Code never writes to a closed pipe.
    let mut json = Vec::new();
    stdin
        .read_to_end(&mut json)
        .map_err(|_| "cannot read stdin")?;
    let input: Input = serde_json::from_slice(&json).map_err(|_| "stdin isn't a hook's JSON")?;
    drop(json);

    let project = std::env::var_os("CLAUDE_PROJECT_DIR").map(PathBuf::from);
    match input.report(project, Process::agent()) {
        Some(words) => send(words),
        None => Ok(()),
    }
}

/// Sends the report to mochid and waits for its answer, so the next hook of
/// the session can't overtake this one.
fn send(args: Vec<String>) -> Result<(), &'static str> {
    let path = socket().ok_or("cannot find Mochi's socket: XDG_RUNTIME_DIR isn't set")?;
    let mut stream = UnixStream::connect(path).map_err(|_| "Mochi isn't running")?;
    let hello = ClientMessage::Hello {
        api: protocol::API,
        role: Role::Ctl,
    };
    let command = ClientMessage::Command {
        module: "coding-agents".into(),
        action: "report".into(),
        args,
    };
    let mut lines = Vec::new();
    for message in [&hello, &command] {
        lines.extend(protocol::encode(message).map_err(|_| "cannot write the report")?);
    }
    let lost = "Mochi closed the connection";
    stream.write_all(&lines).map_err(|_| lost)?;

    let mut reader = BufReader::new(stream.take(MAX_LINE as u64));
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).map_err(|_| lost)? == 0 {
            return Err(lost);
        }
        match protocol::decode(&line) {
            Ok(DaemonMessage::Hello { .. }) => {}
            Ok(DaemonMessage::Error { code, .. }) => {
                return Err(match code {
                    ErrorCode::UnknownModule => "the plugin isn't enabled in Mochi",
                    _ => "the plugin didn't take the report",
                });
            }
            Ok(_) => return Ok(()),
            Err(_) => return Err("Mochi's answer makes no sense"),
        }
    }
}

/// mochid's socket, also for an agent started without the session's
/// variables.
fn socket() -> Option<PathBuf> {
    protocol::socket_path().or_else(|| {
        let user = rustix::process::getuid().as_raw();
        Some(PathBuf::from(format!("/run/user/{user}/mochi/mochi.sock")))
    })
}

#[cfg(test)]
mod tests {
    use mochi_sdk::{Value, json};

    use super::*;

    /// A hook's JSON, with the private fields the hook must leave alone.
    fn input(event: &str, more: Value) -> Input {
        let mut input = json!({
            "session_id": "abc123",
            "transcript_path": "/home/me/.claude/projects/x/private.jsonl",
            "cwd": "/home/me/code/mochi-shell/src",
            "permission_mode": "default",
            "hook_event_name": event,
            "prompt": "private",
            "message": "private",
            "tool_input": { "command": "private" },
            "tool_response": { "stdout": "private" },
            "last_assistant_message": "private",
        });
        let fields = input.as_object_mut().unwrap();
        fields.extend(more.as_object().unwrap().clone());
        serde_json::from_value(input).unwrap()
    }

    fn event(event: &str, more: Value) -> Option<Event> {
        input(event, more).event()
    }

    #[test]
    fn events_map_to_what_the_session_does() {
        for (name, expected) in [
            ("SessionStart", Some(Event::Started)),
            ("UserPromptSubmit", Some(Event::Prompt)),
            ("PreToolUse", Some(Event::Working)),
            ("PostToolUse", Some(Event::Working)),
            ("PostToolUseFailure", Some(Event::Working)),
            ("PermissionDenied", Some(Event::Working)),
            ("PermissionRequest", Some(Event::Waiting)),
            ("Elicitation", Some(Event::Waiting)),
            ("ElicitationResult", Some(Event::Working)),
            ("Stop", Some(Event::Done)),
            ("StopFailure", Some(Event::Done)),
            ("Interrupt", Some(Event::Interrupted)),
            ("SubagentStop", Some(Event::AgentDone)),
            ("SessionEnd", Some(Event::Ended)),
            // Compacting by hand never ends with a Stop.
            ("PreCompact", None),
            ("SubagentStart", None),
            ("Whatever", None),
        ] {
            assert_eq!(event(name, json!({})), expected, "{name}");
        }
    }

    #[test]
    fn a_question_waits_on_the_user() {
        let ask = json!({ "tool_name": "AskUserQuestion" });
        assert_eq!(event("PreToolUse", ask.clone()), Some(Event::Waiting));
        assert_eq!(event("PostToolUse", ask), Some(Event::Working));
    }

    #[test]
    fn only_notifications_about_a_dialog_count() {
        for (kind, expected) in [
            ("permission_prompt", Some(Event::Reminder)),
            ("elicitation_dialog", Some(Event::Reminder)),
            ("idle_prompt", None),
            ("agent_needs_input", None),
            ("auth_success", None),
        ] {
            let more = json!({ "notification_type": kind });
            assert_eq!(event("Notification", more), expected, "{kind}");
        }
        assert_eq!(event("Notification", json!({})), None);
    }

    #[test]
    fn a_stop_is_the_end_only_when_nothing_comes_after() {
        let tasks = |kind: &str, status: &str| {
            json!({ "background_tasks": [
                { "id": "1", "type": kind, "status": status, "description": "private" }
            ] })
        };
        for (more, expected) in [
            (json!({ "background_tasks": [] }), Some(Event::Done)),
            (tasks("subagent", "running"), Some(Event::Background)),
            (tasks("workflow", "running"), Some(Event::Background)),
            (tasks("subagent", "completed"), Some(Event::Done)),
            // A dev server.
            (tasks("shell", "running"), Some(Event::Done)),
            (json!({ "agent_id": "x" }), None),
        ] {
            assert_eq!(event("Stop", more.clone()), expected, "{more}");
        }
        let stopped = json!({ "is_interrupt": true });
        assert_eq!(event("PostToolUseFailure", stopped), None);
    }

    #[test]
    fn a_report_has_the_folder_and_nothing_private() {
        let input = input("PermissionRequest", json!({ "agent_id": "x" }));
        let words = input.report(
            Some("/home/me/code/mochi-shell".into()),
            "42:7".parse().ok(),
        );
        assert_eq!(
            words.unwrap(),
            ["abc123", "waiting", "42:7", "x", "mochi-shell"]
        );
        // Without the project's folder, the one it's in.
        let words = input.report(None, None).unwrap();
        assert_eq!(words, ["abc123", "waiting", "-", "x", "src"]);
        assert!(!format!("{input:?}").contains("private"));
    }

    #[test]
    fn a_session_needs_an_id() {
        let nameless = input("Stop", json!({ "session_id": " " }));
        assert_eq!(nameless.report(None, None), None);
    }

    #[test]
    fn folders_have_one_plain_line() {
        let folder = |path: &str| folder(Some(Path::new(path)));
        assert_eq!(folder("/a/two words").as_deref(), Some("two words"));
        assert_eq!(folder("/a/li\nne\u{1b}[1m").as_deref(), Some("line[1m"));
        assert_eq!(folder("/"), None);
        assert_eq!(folder(&"é".repeat(200)), Some("é".repeat(LONGEST_NAME)));
    }

    #[test]
    fn a_worktree_has_its_repositorys_name() {
        let worktree = std::env::temp_dir().join(format!("coding-agents-{}", std::process::id()));
        std::fs::create_dir_all(&worktree).unwrap();
        let named = |git: &str| {
            std::fs::write(worktree.join(".git"), git).unwrap();
            folder(Some(&worktree)).unwrap()
        };
        let own = worktree.file_name().unwrap().to_str().unwrap();
        assert_eq!(
            named("gitdir: /home/me/mochi/.git/worktrees/fix\n"),
            "mochi"
        );
        // A submodule's `.git` is a file too, and it keeps its own name.
        assert_eq!(named("gitdir: ../.git/modules/library\n"), own);
        assert_eq!(named("nonsense"), own);
        std::fs::remove_dir_all(&worktree).unwrap();
    }
}
