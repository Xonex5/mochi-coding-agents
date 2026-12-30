//! The sessions the plugin knows, in the order they first spoke, and what
//! each is doing. Nothing here touches the island: `island.rs` turns what
//! changed into notices and the bubble.

use std::collections::BTreeSet;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use mochi_sdk::{Value, json};
use serde::{Deserialize, Serialize};

use crate::process::Process;

/// How many letters of a folder's name the views have room for.
const NAME: f32 = 30.0;
/// And the wide bubble, which says what the session does after it.
const WIDE_NAME: f32 = 16.0;

/// What a session is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Working,
    /// Waiting for the user: a question, or a permission to give.
    Waiting,
    /// Finished its turn.
    Done,
}

/// What a hook says happened in a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// It opened, or another conversation opened in the same process.
    Started,
    /// It got a prompt.
    Prompt,
    /// It, or one of its subagents, went on working.
    Working,
    /// It, or one of its subagents, needs the user.
    Waiting,
    /// It says again that it needs the user, without saying which subagent.
    Reminder,
    /// It answered, but subagents it started still run: it goes on by itself
    /// once they're done.
    Background,
    /// It finished its turn.
    Done,
    /// The user stopped it.
    Interrupted,
    /// One of its subagents finished.
    AgentDone,
    /// It closed.
    Ended,
}

impl Event {
    /// The words of the `report` action, as the manifest lists them.
    pub const NAMES: [(&str, Self); 10] = [
        ("started", Self::Started),
        ("prompt", Self::Prompt),
        ("working", Self::Working),
        ("waiting", Self::Waiting),
        ("reminder", Self::Reminder),
        ("background", Self::Background),
        ("done", Self::Done),
        ("interrupted", Self::Interrupted),
        ("agent-done", Self::AgentDone),
        ("ended", Self::Ended),
    ];

    pub fn parse(name: &str) -> Option<Self> {
        let known = Self::NAMES.iter().find(|(known, _)| *known == name);
        known.map(|(_, event)| *event)
    }

    pub fn name(self) -> &'static str {
        let known = Self::NAMES.iter().find(|(_, event)| *event == self);
        known.map_or("", |(name, _)| name)
    }
}

/// One hook's news.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// The session's id.
    pub session: String,
    pub event: Event,
    /// The process the session runs in, when the hook found it.
    pub process: Option<Process>,
    /// The subagent it's about, or empty for the session itself.
    pub agent: String,
    /// The project folder's name. Empty keeps the one it had.
    pub folder: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    /// The agent's id for it. Not shown anywhere.
    id: String,
    /// The number `list` shows and `clear` takes.
    pub key: u64,
    /// The project folder's name.
    pub folder: String,
    pub state: State,
    /// When it entered its state.
    since: SystemTime,
    /// When its turn began, when the plugin saw it begin.
    turn: Option<SystemTime>,
    /// When it last said anything. Not saved: it changes with every tool
    /// call, and a session restored counts as heard then.
    #[serde(skip, default = "SystemTime::now")]
    heard: SystemTime,
    pub process: Option<Process>,
    /// Who in it waits for the user: subagents, or empty for the session
    /// itself. One of them going on doesn't answer for the others.
    waiting: BTreeSet<String>,
}

impl Session {
    /// What the views get.
    pub fn payload(&self) -> Value {
        let since = self.since.duration_since(UNIX_EPOCH).unwrap_or_default();
        json!({
            "key": self.key,
            "folder": self.folder,
            "name": shortened(self.name(), NAME),
            "state": self.state,
            "since": u64::try_from(since.as_millis()).unwrap_or(u64::MAX),
        })
    }

    /// What to call it: its project's folder.
    fn name(&self) -> &str {
        if self.folder.is_empty() {
            "Claude Code"
        } else {
            &self.folder
        }
    }

    /// After its name, like "needs you".
    fn says(&self) -> &'static str {
        match self.state {
            State::Working => "is working",
            State::Waiting => "needs you",
            State::Done => "is done",
        }
    }

    /// Its line in the list on the island, like "Working for 5 min".
    fn line(&self, now: SystemTime) -> String {
        let time = now.duration_since(self.since).unwrap_or_default();
        let new = time < Duration::from_secs(60);
        let time = ago(time);
        match self.state {
            State::Working if new => "Working".to_owned(),
            State::Working => format!("Working for {time}"),
            State::Waiting if new => "Needs you".to_owned(),
            State::Waiting => format!("Needs you for {time}"),
            State::Done if new => "Done just now".to_owned(),
            State::Done => format!("Done {time} ago"),
        }
    }

    /// Like "waiting for 5 min".
    fn doing(&self, now: SystemTime) -> String {
        let time = ago(now.duration_since(self.since).unwrap_or_default());
        match self.state {
            State::Working => format!("working for {time}"),
            State::Waiting => format!("waiting for you for {time}"),
            State::Done => format!("done {time} ago"),
        }
    }
}

fn ago(time: Duration) -> String {
    match time.as_secs() / 60 {
        0 => format!("{} s", time.as_secs()),
        minutes @ 1..60 => format!("{minutes} min"),
        minutes => format!("{} h {} min", minutes / 60, minutes % 60),
    }
}

/// `text`, cut to about the width of `room` letters: a declarative view
/// draws a text that's too long over what's next to it.
fn shortened(text: &str, room: f32) -> String {
    let width = |c: char| match c {
        'f' | 'i' | 'j' | 'l' | 'r' | 't' | '.' | ',' | ':' | ' ' | '-' => 0.6,
        'm' | 'w' | 'M' | 'W' | '@' => 1.6,
        c if c.is_uppercase() => 1.3,
        // Chinese, Japanese and Korean, and emoji.
        c if c >= '\u{2e80}' => 1.9,
        _ => 1.0,
    };
    let mut left = room;
    for (at, c) in text.char_indices() {
        left -= width(c);
        if left < 0.0 {
            return format!("{}…", text[..at].trim_end());
        }
    }
    text.to_owned()
}

/// A session that entered another state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entered {
    Working,
    Waiting,
    /// With how long its turn took, when the plugin saw it begin.
    Done(Option<Duration>),
    /// Done because the user stopped it, so they know.
    Stopped,
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sessions {
    list: Vec<Session>,
    /// The last number given to a session.
    last: u64,
}

impl Sessions {
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Session> {
        self.list.iter()
    }

    pub fn get(&self, key: u64) -> Option<&Session> {
        self.list.iter().find(|session| session.key == key)
    }

    /// Takes a hook's news. Returns the session's number and the state it
    /// entered, or `None` when it stays as it was.
    pub fn report(&mut self, report: Report, now: SystemTime) -> Option<(u64, Entered)> {
        match report.event {
            Event::Ended => {
                self.list.retain(|session| session.id != report.session);
                return None;
            }
            Event::Started if report.process.is_some() => {
                // A process holds one conversation at a time: the one it had
                // is over, even when its end never came.
                self.list.retain(|session| {
                    session.id == report.session || session.process != report.process
                });
            }
            _ => {}
        }
        let mut known = self.list.iter();
        let index = known.position(|session| session.id == report.session);
        let before = index.map(|index| self.list[index].state);
        let session = match index {
            Some(index) => &mut self.list[index],
            None => {
                // An open session with nothing asked yet has nothing to show,
                // and a session forgotten by the user doesn't come back for a
                // subagent that goes on, or for being stopped.
                let shown = match report.event {
                    Event::Started | Event::Interrupted | Event::AgentDone => false,
                    Event::Working => report.agent.is_empty(),
                    _ => true,
                };
                if !shown {
                    return None;
                }
                self.last += 1;
                self.list.push(Session {
                    id: report.session,
                    key: self.last,
                    folder: String::new(),
                    state: State::Working,
                    since: now,
                    turn: None,
                    heard: now,
                    process: None,
                    waiting: BTreeSet::new(),
                });
                self.list.last_mut()?
            }
        };
        session.heard = now;
        if report.process.is_some() {
            session.process = report.process;
        }
        if !report.folder.is_empty() {
            session.folder = report.folder;
        }

        let waiting = &mut session.waiting;
        let state = match report.event {
            Event::Started | Event::Ended => return None,
            Event::Prompt | Event::Background => {
                waiting.remove("");
                State::Working
            }
            Event::Working if report.agent.is_empty() => {
                waiting.remove("");
                State::Working
            }
            // A subagent going on changes nothing, unless the session waited
            // for the user because of it.
            Event::Working | Event::AgentDone => {
                if !waiting.remove(&report.agent) {
                    return None;
                }
                State::Working
            }
            Event::Waiting => {
                waiting.insert(report.agent);
                State::Waiting
            }
            Event::Reminder => {
                if waiting.is_empty() {
                    waiting.insert(report.agent);
                }
                State::Waiting
            }
            Event::Done | Event::Interrupted => {
                waiting.clear();
                State::Done
            }
        };
        let state = if waiting.is_empty() {
            state
        } else {
            State::Waiting
        };

        if before == Some(state) {
            return None;
        }
        if before.is_none_or(|before| before == State::Done) {
            // The first news of a session is the start of its turn only when
            // it's a prompt: the plugin may have started halfway.
            let began = before.is_some() || report.event == Event::Prompt;
            session.turn = began.then_some(now);
        }
        session.state = state;
        session.since = now;
        let entered = match state {
            State::Working => Entered::Working,
            State::Waiting => Entered::Waiting,
            State::Done if report.event == Event::Interrupted => Entered::Stopped,
            State::Done => {
                Entered::Done(session.turn.and_then(|turn| now.duration_since(turn).ok()))
            }
        };
        Some((session.key, entered))
    }

    /// Forgets one session, by its number. Whether it was there.
    pub fn clear(&mut self, key: u64) -> bool {
        let before = self.list.len();
        self.list.retain(|session| session.key != key);
        self.list.len() != before
    }

    pub fn clear_done(&mut self) {
        self.list.retain(|session| session.state != State::Done);
    }

    pub fn clear_all(&mut self) {
        self.list.clear();
    }

    /// Forgets the sessions of a process that ended.
    pub fn exited(&mut self, process: Process) {
        self.list.retain(|session| session.process != Some(process));
    }

    /// Goes through each session's process, for `watch` to say whether it
    /// can be watched. The ones that can't go by their age.
    pub fn unwatch(&mut self, mut watch: impl FnMut(Process) -> bool) {
        for session in &mut self.list {
            session.process = session.process.filter(|process| watch(*process));
        }
    }

    /// Forgets the sessions without a process nothing was heard from for
    /// `after`.
    pub fn prune(&mut self, after: Duration, now: SystemTime) {
        self.list.retain(|session| {
            session.process.is_some()
                || now
                    .duration_since(session.heard)
                    .is_ok_and(|quiet| quiet < after)
        });
    }

    /// How long until `prune` has something to forget.
    pub fn next_prune(&self, after: Duration, now: SystemTime) -> Option<Duration> {
        self.list
            .iter()
            .filter(|session| session.process.is_none())
            .map(|session| after.saturating_sub(now.duration_since(session.heard).unwrap_or(after)))
            .min()
    }

    /// The most pressing state: someone waiting, then working, then done.
    pub fn top(&self) -> Option<State> {
        [State::Waiting, State::Working, State::Done]
            .into_iter()
            .find(|state| self.count(*state) > 0)
    }

    fn count(&self, state: State) -> usize {
        self.list
            .iter()
            .filter(|session| session.state == state)
            .count()
    }

    /// What the views get: the sessions, oldest first, with `since` in
    /// milliseconds since the epoch, how many are done, and what the wide
    /// bubble says.
    pub fn payload(&self) -> Value {
        let sessions: Vec<Value> = self.list.iter().map(Session::payload).collect();
        json!({
            "sessions": sessions,
            "done": self.count(State::Done),
            "summary": self.wide(),
        })
    }

    /// The list's payload: `payload`, and in each session what it does since
    /// when, as `doing`. Only the list shows times, so only it gets a new
    /// payload when they change.
    pub fn list_payload(&self, now: SystemTime) -> Value {
        let mut payload = self.payload();
        for (at, session) in self.list.iter().enumerate() {
            payload["sessions"][at]["doing"] = session.line(now).into();
        }
        payload
    }

    /// What the one session does, like "my-project needs you", or how many
    /// do what, like "1 waiting · 2 working".
    fn wide(&self) -> String {
        if let [session] = &self.list[..] {
            let name = shortened(session.name(), WIDE_NAME);
            return format!("{name} {}", session.says());
        }
        self.counts("waiting").join(" · ")
    }

    /// A line for each session, like "my-project needs you".
    pub fn tooltip(&self) -> String {
        let lines: Vec<String> = self
            .list
            .iter()
            .map(|session| format!("{} {}", session.name(), session.says()))
            .collect();
        lines.join("\n")
    }

    /// How many sessions are in each state, like "2 working", without the
    /// states nobody is in.
    fn counts(&self, waiting: &str) -> Vec<String> {
        [
            (self.count(State::Waiting), waiting),
            (self.count(State::Working), "working"),
            (self.count(State::Done), "done"),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, what)| format!("{count} {what}"))
        .collect()
    }

    /// Like "1 waiting for you, 2 working".
    pub fn summary(&self) -> String {
        let counts = self.counts("waiting for you");
        if counts.is_empty() {
            "No sessions".to_owned()
        } else {
            counts.join(", ")
        }
    }

    /// A line for each session, like "3  my-project  done 5 min ago".
    pub fn lines(&self, now: SystemTime) -> String {
        if self.is_empty() {
            return self.summary();
        }
        let width = self
            .list
            .iter()
            .map(|session| session.folder.chars().count());
        let width = width.max().unwrap_or(0);
        let lines: Vec<String> = self
            .list
            .iter()
            .map(|session| {
                let (key, folder) = (session.key, &session.folder);
                format!("{key}  {folder:width$}  {}", session.doing(now))
            })
            .collect();
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_000_000 + seconds)
    }

    fn report(session: &str, event: Event) -> Report {
        Report {
            session: session.into(),
            event,
            process: None,
            agent: String::new(),
            folder: "mochi".into(),
        }
    }

    fn agent(session: &str, event: Event, agent: &str) -> Report {
        Report {
            agent: agent.into(),
            ..report(session, event)
        }
    }

    fn within(session: &str, event: Event, process: &str) -> Report {
        Report {
            process: Some(process.parse().unwrap()),
            ..report(session, event)
        }
    }

    /// The states a session enters through `events`, one a second.
    fn entered(events: &[Event]) -> Vec<Option<Entered>> {
        let mut sessions = Sessions::default();
        (0..)
            .zip(events)
            .map(|(second, event)| {
                let entered = sessions.report(report("a", *event), at(second));
                entered.map(|(_, entered)| entered)
            })
            .collect()
    }

    fn state(sessions: &Sessions) -> State {
        sessions.list[0].state
    }

    #[test]
    fn a_turn_goes_through_its_states() {
        assert_eq!(
            entered(&[
                Event::Started,
                Event::Prompt,
                Event::Working,
                Event::Waiting,
                Event::Reminder,
                Event::Working,
                Event::Done,
                Event::Prompt,
                Event::Interrupted,
            ]),
            [
                None,
                Some(Entered::Working),
                None,
                Some(Entered::Waiting),
                None,
                Some(Entered::Working),
                // From the prompt, the wait included.
                Some(Entered::Done(Some(Duration::from_secs(5)))),
                Some(Entered::Working),
                Some(Entered::Stopped),
            ]
        );
    }

    #[test]
    fn a_turn_the_plugin_saw_halfway_has_no_length() {
        assert_eq!(
            entered(&[Event::Working, Event::Done]),
            [Some(Entered::Working), Some(Entered::Done(None))]
        );
        assert_eq!(entered(&[Event::Done]), [Some(Entered::Done(None))]);
    }

    #[test]
    fn opening_a_session_shows_nothing_and_compacting_changes_nothing() {
        let mut sessions = Sessions::default();
        sessions.report(report("a", Event::Started), at(0));
        assert!(sessions.is_empty());
        sessions.report(report("a", Event::Waiting), at(1));
        sessions.report(report("a", Event::Started), at(2));
        assert_eq!(state(&sessions), State::Waiting);
    }

    #[test]
    fn subagents_neither_finish_nor_wake_a_session() {
        let mut sessions = Sessions::default();
        sessions.report(report("a", Event::Prompt), at(0));
        assert_eq!(
            sessions.report(agent("a", Event::AgentDone, "x"), at(1)),
            None
        );
        assert_eq!(state(&sessions), State::Working);
        sessions.report(report("a", Event::Done), at(2));
        assert_eq!(
            sessions.report(agent("a", Event::Working, "x"), at(3)),
            None
        );
        assert_eq!(state(&sessions), State::Done);
        // Nor do they bring back one the user cleared.
        sessions.clear_done();
        sessions.report(agent("a", Event::Working, "x"), at(4));
        assert!(sessions.is_empty());
    }

    #[test]
    fn a_session_with_subagents_left_goes_on_working() {
        let mut sessions = Sessions::default();
        sessions.report(report("a", Event::Prompt), at(0));
        assert_eq!(sessions.report(report("a", Event::Background), at(5)), None);
        assert_eq!(state(&sessions), State::Working);
        // The subagent's report comes as a prompt.
        sessions.report(report("a", Event::Prompt), at(50));
        assert_eq!(
            sessions.report(report("a", Event::Done), at(60)),
            Some((1, Entered::Done(Some(Duration::from_secs(60)))))
        );
    }

    #[test]
    fn a_session_waits_until_everyone_in_it_was_answered() {
        let mut sessions = Sessions::default();
        sessions.report(report("a", Event::Prompt), at(0));
        assert_eq!(
            sessions.report(agent("a", Event::Waiting, "x"), at(1)),
            Some((1, Entered::Waiting))
        );
        // The reminder a few seconds later doesn't say it's about x.
        sessions.report(report("a", Event::Reminder), at(7));
        sessions.report(agent("a", Event::Waiting, "y"), at(8));
        sessions.report(report("a", Event::Working), at(9));
        sessions.report(agent("a", Event::Working, "z"), at(10));
        sessions.report(agent("a", Event::Working, "x"), at(11));
        assert_eq!(state(&sessions), State::Waiting);
        assert_eq!(
            sessions.report(agent("a", Event::AgentDone, "y"), at(12)),
            Some((1, Entered::Working))
        );
    }

    #[test]
    fn a_process_holds_one_session() {
        let mut sessions = Sessions::default();
        sessions.report(within("old", Event::Prompt, "42:7"), at(0));
        sessions.report(within("other", Event::Prompt, "43:7"), at(0));
        // `/clear`, with the end of the old one lost.
        sessions.report(within("new", Event::Started, "42:7"), at(1));
        let left: Vec<&str> = sessions.iter().map(|session| session.id.as_str()).collect();
        assert_eq!(left, ["other"]);

        sessions.exited("43:7".parse().unwrap());
        assert!(sessions.is_empty());
    }

    #[test]
    fn a_session_found_again_after_others_left_is_the_right_one() {
        let mut sessions = Sessions::default();
        sessions.report(within("a", Event::Prompt, "42:7"), at(0));
        sessions.report(within("b", Event::Waiting, "43:7"), at(0));
        // `b`, resumed in a's process.
        sessions.report(within("b", Event::Started, "42:7"), at(1));
        assert_eq!(sessions.list.len(), 1);
        assert_eq!(sessions.list[0].id, "b");
        assert_eq!(sessions.list[0].process, Some("42:7".parse().unwrap()));
    }

    #[test]
    fn sessions_without_a_process_go_by_their_age() {
        let hour = Duration::from_secs(3600);
        let mut sessions = Sessions::default();
        assert_eq!(sessions.next_prune(hour, at(0)), None);
        sessions.report(within("process", Event::Waiting, "42:7"), at(0));
        assert_eq!(sessions.next_prune(hour, at(0)), None);
        sessions.report(report("quiet", Event::Waiting), at(0));
        sessions.report(report("busy", Event::Working), at(0));
        sessions.report(report("busy", Event::Working), at(60));
        assert_eq!(
            sessions.next_prune(hour, at(60)),
            Some(Duration::from_secs(3540))
        );
        sessions.prune(hour, at(3600));
        let left: Vec<&str> = sessions.iter().map(|session| session.id.as_str()).collect();
        assert_eq!(left, ["process", "busy"]);
        // Its process turned out not to be watchable.
        sessions.unwatch(|_| false);
        sessions.prune(hour, at(3660));
        assert!(sessions.is_empty());
    }

    #[test]
    fn clearing_and_numbers() {
        let mut sessions = Sessions::default();
        sessions.report(report("a", Event::Done), at(0));
        sessions.report(report("b", Event::Working), at(0));
        assert!(!sessions.clear(3));
        assert!(sessions.clear(2));
        sessions.report(report("b", Event::Working), at(1));
        // A number isn't given twice.
        assert_eq!(sessions.get(3).unwrap().id, "b");
        sessions.clear_done();
        assert_eq!(sessions.list.len(), 1);
        sessions.clear_all();
        assert!(sessions.is_empty());
    }

    #[test]
    fn what_views_and_the_cli_get() {
        let mut sessions = Sessions::default();
        assert_eq!(sessions.summary(), "No sessions");
        assert_eq!(sessions.lines(at(0)), "No sessions");
        assert_eq!(sessions.top(), None);
        sessions.report(report("secret-id", Event::Done), at(0));
        sessions.report(
            Report {
                folder: "shell".into(),
                ..report("b", Event::Waiting)
            },
            at(60),
        );
        assert_eq!(
            sessions.payload(),
            json!({
                "sessions": [
                    {
                        "key": 1, "folder": "mochi", "name": "mochi",
                        "state": "done", "since": 1_000_000_000_u64,
                    },
                    {
                        "key": 2, "folder": "shell", "name": "shell",
                        "state": "waiting", "since": 1_000_060_000_u64,
                    },
                ],
                "done": 1,
                "summary": "1 waiting · 1 done",
            })
        );
        assert_eq!(sessions.tooltip(), "mochi is done\nshell needs you");
        assert_eq!(sessions.summary(), "1 waiting for you, 1 done");
        assert_eq!(
            sessions.lines(at(3 * 3600 + 65)),
            "1  mochi  done 3 h 1 min ago\n2  shell  waiting for you for 3 h 0 min"
        );
        assert_eq!(sessions.top(), Some(State::Waiting));
    }

    #[test]
    fn the_list_says_since_when() {
        let mut sessions = Sessions::default();
        let nameless = Report {
            folder: String::new(),
            ..report("a", Event::Prompt)
        };
        sessions.report(nameless, at(0));
        let lines = |sessions: &Sessions, now: u64| {
            let payload = sessions.list_payload(at(now));
            payload["sessions"][0]["doing"].as_str().unwrap().to_owned()
        };
        assert_eq!(sessions.payload()["summary"], "Claude Code is working");
        assert_eq!(lines(&sessions, 59), "Working");
        assert_eq!(lines(&sessions, 60), "Working for 1 min");
        sessions.report(report("a", Event::Waiting), at(100));
        assert_eq!(lines(&sessions, 100), "Needs you");
        assert_eq!(lines(&sessions, 100 + 3700), "Needs you for 1 h 1 min");
        sessions.report(report("a", Event::Done), at(200));
        assert_eq!(lines(&sessions, 200), "Done just now");
        assert_eq!(lines(&sessions, 330), "Done 2 min ago");
        // A clock set back.
        assert_eq!(lines(&sessions, 0), "Done just now");
    }

    #[test]
    fn long_names_are_cut() {
        assert_eq!(shortened("mochi", 5.0), "moch…");
        assert_eq!(shortened("mochi", 5.5), "mochi");
        assert_eq!(
            shortened("still fits: it's thin", 18.0),
            "still fits: it's thin"
        );
        assert_eq!(shortened("one two", 4.0), "one…");
        assert_eq!(shortened("日本語", 4.0), "日本…");
        assert_eq!(shortened("", 4.0), "");
    }

    #[test]
    fn events_go_by_their_names() {
        for (name, event) in Event::NAMES {
            assert_eq!(Event::parse(name), Some(event));
            assert_eq!(event.name(), name);
        }
        assert_eq!(Event::parse("sleeping"), None);
    }
}
