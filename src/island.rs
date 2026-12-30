//! The backend: takes the hooks' reports, and keeps the bubble, the notices
//! and the list in line with the sessions.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use mochi_sdk::{
    ActivityId, ActivitySpec, Area, Args, BubbleId, BubbleSpec, ModuleCommand, ModuleCtx,
    ModuleEvent, Priority, SamePriority, Value, json,
};
use serde::Deserialize;
use tokio::sync::mpsc;
use tokio::task::AbortHandle;
use tokio::time::Instant;

use crate::claude::{Claude, Link};
use crate::process::Process;
use crate::sessions::{Entered, Event, Report, Sessions, State};

/// How long a session waiting for you shows on the island.
const WAITING_NOTICE: Duration = Duration::from_secs(8);
/// How long a finished session shows.
const DONE_NOTICE: Duration = Duration::from_secs(4);
/// How long the word about Claude Code's hooks shows.
const LINK_NOTICE: Duration = Duration::from_secs(8);
/// How long the list stays open; the time stops while the pointer is on it.
const LIST: Duration = Duration::from_secs(10);
/// How often the open list looks whether its times are still right.
const AGES: Duration = Duration::from_secs(10);
/// The sessions, kept over a restart of the plugin or mochid, until logout.
const SAVED: &str = "sessions.json";

#[derive(Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
struct Settings {
    /// A notice when a session starts waiting for the user.
    waiting_notice: bool,
    /// A notice when a session finishes.
    done_notice: bool,
    /// Seconds a turn must have taken for its end to get a notice.
    min_seconds: u64,
    /// Where the bubble goes, unless Settings > Bubbles moves it.
    area: Area,
    /// Minutes a session without a known process is kept without news from
    /// it. 0 keeps it until it ends.
    stale_minutes: u64,
    /// Whether the plugin gives Claude Code the hooks itself.
    hooks: bool,
    /// The folders Claude Code keeps its settings in. None is the usual one.
    claude_dirs: Vec<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            waiting_notice: true,
            done_notice: true,
            min_seconds: 10,
            area: Area::CenterRight,
            stale_minutes: 60,
            hooks: true,
            claude_dirs: Vec::new(),
        }
    }
}

impl Settings {
    fn stale(&self) -> Option<Duration> {
        (self.stale_minutes > 0).then(|| Duration::from_secs(self.stale_minutes.saturating_mul(60)))
    }
}

pub async fn run(mut ctx: ModuleCtx) -> Result<(), mochi_sdk::Error> {
    let settings: Settings = ctx.settings()?;
    let (exits, mut exited) = mpsc::unbounded_channel();
    let mut island = Island::new(ctx.session_dir().join(SAVED), settings, exits);
    island.sync(&ctx, false);
    island.connect(&ctx);
    loop {
        let stale = island.settings.stale();
        let quiet = stale.and_then(|after| island.sessions.next_prune(after, SystemTime::now()));
        tokio::select! {
            event = ctx.next_event() => match event {
                None => return Ok(()),
                Some(ModuleEvent::Command(command)) => island.command(&ctx, command),
                Some(ModuleEvent::BubbleClicked(_)) => island.toggle_list(&ctx),
                Some(ModuleEvent::Clicked(activity)) if island.list != Some(activity) => {
                    // A notice: the list says more.
                    ctx.withdraw(activity);
                    island.open_list(&ctx);
                }
                Some(ModuleEvent::Ended { activity, .. }) => island.ended(activity),
                Some(_) => {}
            },
            Some(process) = exited.recv() => {
                island.sessions.exited(process);
                island.sync(&ctx, false);
            }
            () = tokio::time::sleep(quiet.unwrap_or_default()), if quiet.is_some() => {
                if let Some(after) = stale {
                    island.sessions.prune(after, SystemTime::now());
                    island.sync(&ctx, false);
                }
            }
            () = tokio::time::sleep_until(island.ages), if island.list.is_some() => {
                island.update_list(&ctx);
            }
        }
    }
}

/// The sessions and what of them the island shows.
struct Island {
    sessions: Sessions,
    settings: Settings,
    /// This program, which the hooks run too. Read once: a new build in its
    /// place would change what the system calls it.
    program: io::Result<PathBuf>,
    /// Where the sessions are saved, and what's there.
    file: PathBuf,
    saved: Vec<u8>,
    bubble: Option<BubbleId>,
    list: Option<ActivityId>,
    /// What the open list shows, and when to look at its times again.
    listed: Value,
    ages: Instant,
    /// The sessions' notices, by the session's number, with its state.
    notices: HashMap<u64, (ActivityId, State)>,
    /// What waits for the end of the sessions' processes, and tells `exits`.
    watches: HashMap<Process, AbortHandle>,
    exits: mpsc::UnboundedSender<Process>,
    /// The payload last published, to leave the island alone when nothing
    /// changed.
    published: Value,
}

impl Island {
    /// Starts from the saved sessions, less the ones that ended meanwhile.
    fn new(file: PathBuf, settings: Settings, exits: mpsc::UnboundedSender<Process>) -> Self {
        let mut island = Self {
            sessions: load(&file),
            settings,
            program: std::env::current_exe(),
            file,
            saved: Vec::new(),
            bubble: None,
            list: None,
            listed: Value::Null,
            ages: Instant::now(),
            notices: HashMap::new(),
            watches: HashMap::new(),
            exits,
            published: Value::Null,
        };
        let processes: Vec<Process> = island.sessions.iter().filter_map(|s| s.process).collect();
        for process in processes {
            if !island.watch(process) {
                island.sessions.exited(process);
            }
        }
        island
    }

    /// Gives Claude Code the hooks, or takes them back. Says on the island
    /// that they're new, or can't be there. Returns where they are.
    fn connect(&self, ctx: &ModuleCtx) -> String {
        let program = match &self.program {
            Ok(program) => program,
            Err(error) => return format!("cannot tell where this program is: {error}"),
        };
        let mut lines = Vec::new();
        let mut news = None;
        for claude in Claude::all(&self.settings.claude_dirs) {
            let link = claude.connect(program, self.settings.hooks);
            let about = claude.lines(&link);
            match &link {
                Err(_) => {
                    eprintln!("{}", about[0]);
                    news = Some(("link_off", "could not be connected"));
                }
                Ok(Link::Ours { new: true }) if news.is_none() => {
                    news = Some(("link", "is connected, from its next session on"));
                }
                Ok(_) => {}
            }
            lines.extend(about);
        }
        if let Some((symbol, says)) = news {
            let spec = ActivitySpec::new("Link")
                .key("link")
                .passive()
                .timeout(LINK_NOTICE)
                .payload(json!({ "symbol": symbol, "says": says }));
            ctx.present(spec);
        }
        lines.join("\n")
    }

    fn command(&mut self, ctx: &ModuleCtx, command: ModuleCommand) {
        let now = SystemTime::now();
        let result = match command.action.as_str() {
            "status" => return command.answer(Ok(self.sessions.summary())),
            "list" => return command.answer(Ok(self.sessions.lines(now))),
            "hooks" => return command.answer(Ok(self.connect(ctx))),
            "report" => report(&command.args).map(|report| {
                let entered = self.sessions.report(report, now);
                self.watch_all();
                match entered {
                    Some((key, entered)) => self.entered(ctx, key, entered),
                    None => self.sync(ctx, false),
                }
            }),
            "clear" => self.clear(command.args.str("which")).map(|()| {
                self.sync(ctx, false);
            }),
            "show" if self.sessions.is_empty() => Err("no sessions to show".to_owned()),
            "show" => {
                self.open_list(ctx);
                Ok(())
            }
            other => Err(format!("coding-agents has no action {other}")),
        };
        command.reply(result);
    }

    fn clear(&mut self, which: Option<&str>) -> Result<(), String> {
        match which.unwrap_or("done").trim() {
            "done" => self.sessions.clear_done(),
            "all" => self.sessions.clear_all(),
            key => {
                let key = key.parse().map_err(|_| {
                    format!("clear takes done, all or a number from `list`, not {key:?}")
                })?;
                if !self.sessions.clear(key) {
                    return Err(format!(
                        "no session {key}: `mochi ipc coding-agents list` has their numbers"
                    ));
                }
            }
        }
        Ok(())
    }

    /// A session entered a state: its notice, and the island.
    fn entered(&mut self, ctx: &ModuleCtx, key: u64, entered: Entered) {
        if let Some((notice, _)) = self.notices.remove(&key) {
            ctx.withdraw(notice);
        }
        let least = Duration::from_secs(self.settings.min_seconds);
        // A turn whose start the plugin missed was a long one, or it would
        // have seen it.
        let long = |took: Option<Duration>| took.is_none_or(|took| took >= least);
        let notice = match entered {
            Entered::Waiting if self.settings.waiting_notice => {
                Some((State::Waiting, Priority::HIGH, WAITING_NOTICE))
            }
            Entered::Done(took) if self.settings.done_notice && long(took) => {
                Some((State::Done, Priority::NORMAL, DONE_NOTICE))
            }
            _ => None,
        };
        if let Some((state, priority, time)) = notice
            && let Some(session) = self.sessions.get(key)
        {
            let spec = ActivitySpec::new("Notice")
                .key(format!("notice/{key}"))
                .priority(priority)
                .passive()
                .timeout(time)
                .payload(session.payload());
            self.notices.insert(key, (ctx.present(spec), state));
        }
        // What gets a notice is news for the bubble too.
        self.sync(ctx, notice.is_some());
    }

    /// Brings the state, the bubble, the open list, the notices, the watches
    /// and the saved file in line with the sessions.
    fn sync(&mut self, ctx: &ModuleCtx, news: bool) {
        self.save();
        let payload = self.sessions.payload();
        if payload == self.published {
            return;
        }
        ctx.publish_state(payload.clone());
        self.published = payload.clone();

        let sessions = &self.sessions;
        // Nobody waits in a session that's gone. One that finished and
        // closed, like `claude -p`, still says so.
        self.notices.retain(|key, (notice, state)| {
            let stays = *state == State::Done || sessions.get(*key).is_some();
            if !stays {
                ctx.withdraw(*notice);
            }
            stays
        });
        self.watches.retain(|process, watch| {
            let used = sessions.iter().any(|s| s.process == Some(*process));
            if !used {
                watch.abort();
            }
            used
        });

        let Some(top) = sessions.top() else {
            if let Some(bubble) = self.bubble.take() {
                ctx.hide_bubble(bubble);
            }
            if let Some(list) = self.list.take() {
                ctx.withdraw(list);
            }
            return;
        };
        let priority = match top {
            State::Waiting => Priority::HIGH,
            State::Working => Priority::NORMAL,
            State::Done => Priority::LOW,
        };
        // Again over the one before, even when only the payload is new: the
        // tooltip is the bubble's, and an update leaves it.
        let spec = BubbleSpec::new("Bubble")
            .key("sessions")
            .wide("Wide")
            .area(self.settings.area)
            .priority(priority)
            .tooltip(sessions.tooltip())
            .payload(payload);
        let spec = if news { spec.news() } else { spec };
        self.bubble = Some(ctx.show_bubble(spec));
        self.update_list(ctx);
    }

    /// Gives the open list the sessions, with their times as they are now.
    fn update_list(&mut self, ctx: &ModuleCtx) {
        self.ages = Instant::now() + AGES;
        let Some(list) = self.list else {
            return;
        };
        let payload = self.sessions.list_payload(SystemTime::now());
        if payload != self.listed {
            ctx.update(list, payload.clone());
            self.listed = payload;
        }
    }

    /// Saves the sessions when something about them changed.
    fn save(&mut self) {
        let Ok(bytes) = serde_json::to_vec(&self.sessions) else {
            return;
        };
        if bytes == self.saved {
            return;
        }
        if let Err(error) = write(&self.file, &bytes) {
            eprintln!("cannot save the sessions: {error}");
        }
        // Also after a failure, so a full disk isn't in the log at every
        // tool call.
        self.saved = bytes;
    }

    /// Watches the processes of sessions that aren't yet. One that can't be
    /// watched leaves its session to go by its age.
    fn watch_all(&mut self) {
        let mut sessions = std::mem::take(&mut self.sessions);
        sessions.unwatch(|process| self.watch(process));
        self.sessions = sessions;
    }

    /// Tells `exits` when the process ends. False when it has, already.
    fn watch(&mut self, process: Process) -> bool {
        if self.watches.contains_key(&process) {
            return true;
        }
        let Some(watch) = process.watch() else {
            return false;
        };
        let exits = self.exits.clone();
        let task = tokio::spawn(async move {
            if watch.readable().await.is_ok() {
                let _ = exits.send(process);
            }
        });
        self.watches.insert(process, task.abort_handle());
        true
    }

    fn toggle_list(&mut self, ctx: &ModuleCtx) {
        match self.list.take() {
            Some(list) => ctx.withdraw(list),
            None => self.open_list(ctx),
        }
    }

    fn open_list(&mut self, ctx: &ModuleCtx) {
        if self.sessions.is_empty() {
            return;
        }
        self.listed = self.sessions.list_payload(SystemTime::now());
        self.ages = Instant::now() + AGES;
        let spec = ActivitySpec::new("List")
            .key("list")
            .same_priority(SamePriority::Stack)
            .timeout(LIST)
            .payload(self.listed.clone());
        self.list = Some(ctx.present(spec));
    }

    fn ended(&mut self, activity: ActivityId) {
        if self.list == Some(activity) {
            self.list = None;
        }
        self.notices.retain(|_, (notice, _)| *notice != activity);
    }
}

/// The hook's words, as `Input::report` sends them.
fn report(args: &Args) -> Result<Report, String> {
    let word = |name| args.str(name).unwrap_or_default().trim();
    let known = |name| Some(word(name)).filter(|word| !matches!(*word, "" | "-"));
    let session = known("session").ok_or("a session needs an id")?.to_owned();
    let event = word("event");
    Ok(Report {
        session,
        event: Event::parse(event).ok_or_else(|| format!("no event is called {event:?}"))?,
        process: known("process").map(str::parse).transpose()?,
        agent: known("agent").unwrap_or_default().to_owned(),
        folder: word("folder").to_owned(),
    })
}

/// The saved sessions. None when there's no file or it's unreadable: the
/// hooks bring them back.
fn load(path: &Path) -> Sessions {
    let json = match std::fs::read(path) {
        Ok(json) => json,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Sessions::default(),
        Err(error) => {
            eprintln!("cannot read the saved sessions: {error}");
            return Sessions::default();
        }
    };
    serde_json::from_slice(&json).unwrap_or_else(|_| {
        eprintln!("the saved sessions are unreadable: starting without them");
        Sessions::default()
    })
}

/// Writes a new file and renames it over the old one, so a crash halfway
/// leaves the old one whole.
pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let new = path.with_extension("new");
    std::fs::write(&new, bytes)?;
    std::fs::rename(new, path)
}

#[cfg(test)]
mod tests {
    use mochi_sdk::protocol::plugin::{CompositorState, FromPlugin, ToPlugin};
    use mochi_sdk::protocol::spec::EndReason;
    use mochi_sdk::protocol::{decode, encode};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
    use tokio::net::UnixStream;
    use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};

    use super::*;

    /// A directory of its own for each test, gone with it.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let name = format!("coding-agents-{name}-{}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// mochid's end of the talk with a running plugin.
    struct Mochid {
        lines: Lines<BufReader<OwnedReadHalf>>,
        writer: OwnedWriteHalf,
        plugin: tokio::task::JoinHandle<Result<(), String>>,
    }

    impl Mochid {
        /// Claude Code's folder is in `dir`, never the real one, and gets
        /// the hooks only when `settings` ask for them.
        async fn start(dir: &Dir, settings: Value) -> Self {
            let mut all = json!({ "hooks": false, "claude_dirs": [dir.0.join(".claude")] });
            let given = settings.as_object().unwrap().clone();
            all.as_object_mut().unwrap().extend(given);
            let settings = all;
            let (ours, theirs) = UnixStream::pair().unwrap();
            let (reader, writer) = ours.into_split();
            let mut mochid = Self {
                lines: BufReader::new(reader).lines(),
                writer,
                plugin: tokio::spawn(async {
                    let ctx = ModuleCtx::over(theirs).await.unwrap();
                    run(ctx).await.map_err(|error| error.to_string())
                }),
            };
            mochid
                .send(ToPlugin::Hello {
                    api: mochi_sdk::API,
                    version: "test".into(),
                    module: "coding-agents".into(),
                    settings,
                    data_dir: dir.0.clone(),
                    session_dir: dir.0.clone(),
                    compositor: CompositorState::default(),
                })
                .await;
            assert!(matches!(mochid.next().await, FromPlugin::Hello { .. }));
            mochid
        }

        async fn send(&mut self, message: ToPlugin) {
            let line = encode(&message).unwrap();
            self.writer.write_all(&line).await.unwrap();
        }

        async fn next(&mut self) -> FromPlugin {
            let line = tokio::time::timeout(Duration::from_secs(5), self.lines.next_line());
            decode(
                &line
                    .await
                    .expect("the plugin says something")
                    .unwrap()
                    .unwrap(),
            )
            .unwrap()
        }

        /// Runs an action, and gives its answer with what came before it.
        async fn run(
            &mut self,
            action: &str,
            args: Value,
        ) -> (Vec<FromPlugin>, Result<String, String>) {
            self.send(ToPlugin::Command {
                id: 1,
                action: action.into(),
                args: serde_json::from_value(args).unwrap(),
            })
            .await;
            let mut before = Vec::new();
            loop {
                match self.next().await {
                    FromPlugin::Reply { error: Some(e), .. } => return (before, Err(e)),
                    FromPlugin::Reply { output, .. } => {
                        return (before, Ok(output.unwrap_or_default()));
                    }
                    message => before.push(message),
                }
            }
        }

        async fn report(&mut self, event: &str, process: &str) -> Vec<FromPlugin> {
            let (messages, answer) = self
                .run(
                    "report",
                    json!({
                        "session": "abc", "event": event, "process": process,
                        "agent": "-", "folder": "mochi",
                    }),
                )
                .await;
            answer.unwrap();
            messages
        }
    }

    /// The notices among `messages`, as (id, state).
    fn notices(messages: &[FromPlugin]) -> Vec<(u64, String)> {
        let notice = |message: &FromPlugin| match message {
            FromPlugin::Present { id, spec } if spec.compact == "Notice" => {
                Some((*id, spec.payload["state"].as_str()?.to_owned()))
            }
            _ => None,
        };
        messages.iter().filter_map(notice).collect()
    }

    #[test]
    fn the_example_shows_the_defaults() {
        // Its settings are commented out, each with its default.
        let example = include_str!("../settings.toml");
        for line in [
            "# waiting_notice = true",
            "# done_notice = true",
            "# min_seconds = 10",
            "# area = \"center-right\"",
            "# stale_minutes = 60",
            "# hooks = true",
            "# claude_dirs = []",
        ] {
            assert!(example.lines().any(|known| known == line), "{line}");
        }
        assert_eq!(
            Settings::default(),
            serde_json::from_value(json!({
                "waiting_notice": true, "done_notice": true, "min_seconds": 10,
                "area": "center-right", "stale_minutes": 60,
                "hooks": true, "claude_dirs": [],
            }))
            .unwrap()
        );
    }

    #[test]
    fn the_manifest_lists_every_event() {
        let names: Vec<String> = Event::NAMES
            .iter()
            .map(|(name, _)| format!("{name:?}"))
            .collect();
        let choices = format!("choices = [{}]", names.join(", "));
        assert!(include_str!("../mochi-plugin.toml").contains(&choices));
    }

    #[tokio::test]
    async fn a_session_shows_its_states_notices_and_list() {
        let dir = Dir::new("states");
        let mut mochid = Mochid::start(&dir, json!({ "min_seconds": 0, "area": "right" })).await;
        assert!(matches!(
            mochid.next().await,
            FromPlugin::PublishState { .. }
        ));
        assert!(mochid.report("started", "-").await.is_empty());
        assert!(mochid.run("show", json!({})).await.1.is_err());

        let messages = mochid.report("prompt", "-").await;
        assert!(notices(&messages).is_empty());
        let FromPlugin::ShowBubble { spec, .. } = &messages[1] else {
            panic!("no bubble: {messages:?}");
        };
        assert_eq!(spec.area, Area::Right);
        assert_eq!(spec.payload["sessions"][0]["folder"], "mochi");
        assert_eq!(spec.tooltip.as_deref(), Some("mochi is working"));
        // More of the same is no news at all.
        assert!(mochid.report("working", "-").await.is_empty());

        let messages = mochid.report("waiting", "-").await;
        let [(waiting, state)] = &notices(&messages)[..] else {
            panic!("no notice: {messages:?}");
        };
        assert_eq!(state, "waiting");

        // The answer takes the notice away.
        let messages = mochid.report("working", "-").await;
        assert_eq!(messages[0], FromPlugin::Withdraw { id: *waiting });

        let messages = mochid.report("done", "-").await;
        let [(done, state)] = &notices(&messages)[..] else {
            panic!("no notice: {messages:?}");
        };
        assert_eq!(state, "done");

        // A click on the notice opens the list instead.
        mochid.send(ToPlugin::Clicked { activity: *done }).await;
        assert_eq!(mochid.next().await, FromPlugin::Withdraw { id: *done });
        let FromPlugin::Present { id: list, spec } = mochid.next().await else {
            panic!("no list");
        };
        assert_eq!(spec.compact, "List");
        assert_eq!(spec.payload["sessions"][0]["state"], "done");
        assert_eq!(spec.payload["sessions"][0]["doing"], "Done just now");
        // Closed by the user, a click on the bubble opens it again, and
        // another closes it.
        mochid
            .send(ToPlugin::Ended {
                activity: list,
                reason: EndReason::Dismissed,
            })
            .await;
        mochid.send(ToPlugin::BubbleClicked { bubble: 1 }).await;
        let FromPlugin::Present { id: list, .. } = mochid.next().await else {
            panic!("no list");
        };
        mochid.send(ToPlugin::BubbleClicked { bubble: 1 }).await;
        assert_eq!(mochid.next().await, FromPlugin::Withdraw { id: list });

        let (_, status) = mochid.run("status", json!({})).await;
        assert_eq!(status.unwrap(), "1 done");
        let (_, lines) = mochid.run("list", json!({})).await;
        assert!(lines.unwrap().starts_with("1  mochi  done "));

        for bad in ["7", "what"] {
            let (_, answer) = mochid.run("clear", json!({ "which": bad })).await;
            assert!(answer.is_err(), "{bad}");
        }
        let (messages, answer) = mochid.run("clear", json!({})).await;
        answer.unwrap();
        assert!(
            messages
                .iter()
                .any(|message| matches!(message, FromPlugin::HideBubble { .. }))
        );

        drop(mochid.writer);
        mochid.plugin.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn quick_answers_and_turned_off_notices_stay_quiet() {
        let dir = Dir::new("quiet");
        // A turn of no time at all, under the default ten seconds.
        let mut mochid = Mochid::start(&dir, json!({ "waiting_notice": false })).await;
        for event in ["prompt", "waiting", "working", "done"] {
            assert!(notices(&mochid.report(event, "-").await).is_empty());
        }
        // Stopped by the user, however long it took.
        let dir = Dir::new("stopped");
        let mut mochid = Mochid::start(&dir, json!({ "min_seconds": 0 })).await;
        for event in ["prompt", "interrupted"] {
            assert!(notices(&mochid.report(event, "-").await).is_empty());
        }
        let (_, status) = mochid.run("status", json!({})).await;
        assert_eq!(status.unwrap(), "1 done");
    }

    #[tokio::test]
    async fn a_killed_agent_takes_its_session_along() {
        let dir = Dir::new("killed");
        let mut agent = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let process = Process::of(agent.id() as i32).unwrap().to_string();

        let mut mochid = Mochid::start(&dir, json!({})).await;
        mochid.report("waiting", &process).await;
        drop(mochid.writer);
        mochid.plugin.await.unwrap().unwrap();

        // It comes back after a restart, since its process still runs.
        let mut mochid = Mochid::start(&dir, json!({})).await;
        let FromPlugin::PublishState { state } = mochid.next().await else {
            panic!("no state");
        };
        assert_eq!(state["sessions"][0]["state"], "waiting");
        assert!(matches!(mochid.next().await, FromPlugin::ShowBubble { .. }));

        agent.kill().unwrap();
        let FromPlugin::PublishState { state } = mochid.next().await else {
            panic!("no state");
        };
        assert_eq!(state["sessions"], json!([]));
        assert!(matches!(mochid.next().await, FromPlugin::HideBubble { .. }));
        agent.wait().unwrap();
    }

    #[tokio::test]
    async fn a_session_whose_process_ended_meanwhile_is_not_restored() {
        let dir = Dir::new("meanwhile");
        let mut agent = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let process = Process::of(agent.id() as i32).unwrap().to_string();
        let mut mochid = Mochid::start(&dir, json!({})).await;
        mochid.report("working", &process).await;
        drop(mochid.writer);
        mochid.plugin.await.unwrap().unwrap();
        agent.kill().unwrap();
        agent.wait().unwrap();

        let mut mochid = Mochid::start(&dir, json!({})).await;
        let (_, status) = mochid.run("status", json!({})).await;
        assert_eq!(status.unwrap(), "No sessions");
    }

    #[tokio::test]
    async fn bad_reports_and_settings_are_refused() {
        let dir = Dir::new("refused");
        let mut mochid = Mochid::start(&dir, json!({})).await;
        for args in [
            json!({ "session": "", "event": "done" }),
            json!({ "session": "a", "event": "sleeping" }),
            json!({ "session": "a", "event": "done", "process": "nonsense" }),
        ] {
            let (_, answer) = mochid.run("report", args.clone()).await;
            assert!(answer.is_err(), "{args}");
        }
        let mochid = Mochid::start(&dir, json!({ "minseconds": 3 })).await;
        assert!(mochid.plugin.await.unwrap().is_err());
    }

    #[tokio::test]
    async fn claude_code_gets_its_hooks_at_the_first_start() {
        let dir = Dir::new("hooks");
        let folder = dir.0.join(".claude/skills/mochi-coding-agents");
        let on = json!({ "hooks": true });
        let link = |messages: &[FromPlugin]| {
            messages.iter().find_map(|message| match message {
                FromPlugin::Present { spec, .. } if spec.compact == "Link" => {
                    Some(spec.payload["symbol"].as_str()?.to_owned())
                }
                _ => None,
            })
        };
        // It says so once.
        for expected in [Some("link".to_owned()), None] {
            let mut mochid = Mochid::start(&dir, on.clone()).await;
            let (messages, answer) = mochid.run("hooks", json!({})).await;
            assert_eq!(link(&messages), expected);
            assert!(answer.unwrap().starts_with("Claude Code loads the hooks"));
            assert_eq!(
                std::fs::read_link(folder.join("coding-agents")).unwrap(),
                std::env::current_exe().unwrap()
            );
        }
        let mut mochid = Mochid::start(&dir, json!({})).await;
        let (messages, answer) = mochid.run("hooks", json!({})).await;
        assert_eq!(link(&messages), None);
        assert!(answer.unwrap().contains("is off"));
        assert!(!folder.exists());

        // It says each time that it can't.
        std::fs::remove_dir_all(dir.0.join(".claude")).unwrap();
        std::fs::write(dir.0.join(".claude"), "").unwrap();
        let mut mochid = Mochid::start(&dir, on).await;
        let (messages, answer) = mochid.run("hooks", json!({})).await;
        assert_eq!(link(&messages).as_deref(), Some("link_off"));
        assert!(answer.unwrap().starts_with("Cannot write the hooks"));
    }

    #[test]
    fn an_unreadable_file_starts_empty() {
        let dir = Dir::new("unreadable");
        let file = dir.0.join(SAVED);
        assert!(load(&file).is_empty());
        std::fs::write(&file, "{\"list\": [").unwrap();
        assert!(load(&file).is_empty());
    }
}
