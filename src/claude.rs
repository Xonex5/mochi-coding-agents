//! Connects Claude Code to the plugin, with nothing for the user to do.
//!
//! Claude Code 2.1.157 and newer load every folder of `~/.claude/skills`
//! that has a plugin's manifest, its hooks included. So the backend keeps one
//! there, and leaves `settings.json` alone: that file is the user's, and on
//! NixOS home-manager often makes it a link to one nobody can write.
//!
//! The hooks run the plugin's program through a link in that folder, set
//! again at each start: where the program is depends on how Mochi installed
//! it, and with Nix it changes with every build. When the program is gone,
//! like once the plugin is removed, the hooks do nothing.

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

use mochi_sdk::{Value, json};

use crate::island::write;

/// The folder's name, and the plugin's in Claude Code.
const NAME: &str = "mochi-coding-agents";
/// The link to the program, in the folder.
const PROGRAM: &str = "coding-agents";
/// What every hook runs. Claude Code fills in where the folder is.
const COMMAND: &str = concat!(
    r#"program="${CLAUDE_PLUGIN_ROOT}/coding-agents"; "#,
    r#"[ -x "$program" ] || exit 0; exec "$program" hook"#,
);
/// The events the hook has a use for, see `hook.rs`, and what of them.
const EVENTS: [(&str, Option<&str>); 14] = [
    ("SessionStart", None),
    ("UserPromptSubmit", None),
    ("PreToolUse", Some("AskUserQuestion")),
    ("PostToolUse", None),
    ("PostToolUseFailure", None),
    ("PermissionRequest", None),
    ("PermissionDenied", None),
    (
        "Notification",
        Some("permission_prompt|elicitation_dialog|elicitation_url_dialog"),
    ),
    ("Elicitation", None),
    ("ElicitationResult", None),
    ("SubagentStop", None),
    ("Stop", None),
    ("StopFailure", None),
    ("SessionEnd", None),
];
/// The ones Claude Code only has since 2.1.335. An older one may refuse a
/// whole file for an event it doesn't know, so these have a file of their own.
const NEWER_EVENTS: [(&str, Option<&str>); 1] = [("Interrupt", None)];

/// How Claude Code's hooks reach the plugin.
#[derive(Debug, Clone, PartialEq)]
pub enum Link {
    /// Through the folder this plugin keeps. `new` when it wasn't there yet.
    Ours { new: bool },
    /// Through hooks the user wrote, in this file or folder.
    Theirs(PathBuf),
    /// Not at all: the setting says so.
    Off,
}

/// A folder Claude Code keeps its settings in, usually `~/.claude`.
#[derive(Debug, Clone, PartialEq)]
pub struct Claude {
    dir: PathBuf,
}

impl Claude {
    /// The folders of the settings, or the one Claude Code uses by itself.
    pub fn all(dirs: &[PathBuf]) -> Vec<Self> {
        let known = |dir: PathBuf| Self { dir };
        if !dirs.is_empty() {
            return dirs.iter().map(|dir| known(at_home(dir))).collect();
        }
        let named = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|dir| !dir.is_empty());
        let dir = named
            .map(PathBuf::from)
            .or_else(|| Some(std::env::home_dir()?.join(".claude")));
        dir.map(known).into_iter().collect()
    }

    fn folder(&self) -> PathBuf {
        self.dir.join("skills").join(NAME)
    }

    fn manifest(&self) -> PathBuf {
        self.folder().join(".claude-plugin/plugin.json")
    }

    fn settings(&self) -> PathBuf {
        self.dir.join("settings.json")
    }

    /// Brings the folder in line with `wanted`, for the plugin's `program`.
    /// Hooks the user already has in `settings.json` stay the only ones, or
    /// each event would run two.
    pub fn connect(&self, program: &Path, wanted: bool) -> io::Result<Link> {
        let folder = self.folder();
        if folder.is_symlink() {
            // Somebody else keeps it, like home-manager.
            return Ok(Link::Theirs(folder));
        }
        let theirs = self.by_hand().iter().any(|program| exists(program));
        if theirs || !wanted {
            // Only what this plugin made.
            if self.manifest().exists() {
                std::fs::remove_dir_all(&folder)?;
            }
            return Ok(if theirs {
                Link::Theirs(self.settings())
            } else {
                Link::Off
            });
        }
        let new = !self.manifest().exists();
        link(&folder.join(PROGRAM), program)?;
        put(&folder.join("hooks/hooks.json"), &hooks(&EVENTS))?;
        put(&folder.join("hooks/newer.json"), &hooks(&NEWER_EVENTS))?;
        // Last: without it Claude Code doesn't see the folder.
        put(&self.manifest(), &manifest())?;
        Ok(Link::Ours { new })
    }

    /// What `connect` came to, and what in `settings.json` gets in the way,
    /// a line each.
    pub fn lines(&self, link: &io::Result<Link>) -> Vec<String> {
        let folder = short(&self.folder());
        let settings = short(&self.settings());
        let mut lines = vec![match link {
            Ok(Link::Ours { .. }) => format!("Claude Code loads the hooks in {folder}"),
            Ok(Link::Theirs(place)) => {
                format!("{} has the hooks, so the plugin adds none", short(place))
            }
            Ok(Link::Off) => format!("No hooks in {folder}: the setting `hooks` is off"),
            Err(error) => format!("Cannot write the hooks in {folder}: {error}"),
        }];
        let mut missing = self.by_hand();
        missing.retain(|program| !exists(program));
        missing.dedup();
        for program in missing {
            lines.push(format!(
                "{settings} also has hooks for {}, which doesn't exist: take them out",
                short(&program)
            ));
        }
        if self.read_settings()["disableAllHooks"] == true {
            lines.push(format!(
                "{settings} turns every hook off, with disableAllHooks"
            ));
        }
        lines
    }

    /// The programs the user's own hooks run, for this plugin.
    fn by_hand(&self) -> Vec<PathBuf> {
        let settings = self.read_settings();
        let events = settings["hooks"].as_object().into_iter().flatten();
        events
            .flat_map(|(_, groups)| groups.as_array().into_iter().flatten())
            .flat_map(|group| group["hooks"].as_array().into_iter().flatten())
            .filter_map(program)
            .collect()
    }

    /// `null` when there's no such file, or it isn't JSON: Claude Code then
    /// runs no hook of it either.
    fn read_settings(&self) -> Value {
        let text = std::fs::read(self.settings()).unwrap_or_default();
        serde_json::from_slice(&text).unwrap_or_default()
    }
}

/// The program of a hook that runs `coding-agents hook`, as a program with
/// arguments or as a shell's line.
fn program(hook: &Value) -> Option<PathBuf> {
    let command = hook["command"].as_str()?.trim();
    let command = match hook["args"].as_array() {
        Some(args) if args.len() == 1 && args[0] == "hook" => command,
        Some(_) => return None,
        None => command.strip_suffix("hook")?.trim_end(),
    };
    let path = at_home(Path::new(command.trim_matches(['"', '\''])));
    (path.file_name() == Some(OsStr::new(PROGRAM))).then_some(path)
}

/// Whether a hook's program is there. One without a folder is looked for in
/// `PATH`, which may be another for Claude Code: it knows better.
fn exists(program: &Path) -> bool {
    program.is_file() || program.components().count() == 1
}

/// A path that starts at the home folder, written out.
fn at_home(path: &Path) -> PathBuf {
    let rest = ["~", "$HOME", "${HOME}"]
        .iter()
        .find_map(|home| path.strip_prefix(home).ok());
    match (rest, std::env::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => path.to_owned(),
    }
}

/// And the other way round, for messages.
fn short(path: &Path) -> String {
    let rest =
        std::env::home_dir().and_then(|home| path.strip_prefix(home).ok().map(Path::to_owned));
    rest.map_or_else(
        || path.display().to_string(),
        |rest| format!("~/{}", rest.display()),
    )
}

fn manifest() -> Value {
    json!({
        "name": NAME,
        "version": env!("CARGO_PKG_VERSION"),
        "description": "Tells Mochi's coding-agents plugin what each session is doing. \
            That plugin writes this folder: to be rid of it, set `hooks = false` there.",
        "hooks": "./hooks/newer.json",
    })
}

fn hooks(events: &[(&str, Option<&str>)]) -> Value {
    let events = events.iter().map(|(event, matcher)| {
        let mut group = json!({
            "hooks": [{ "type": "command", "command": COMMAND, "timeout": 2 }],
        });
        if let Some(matcher) = matcher {
            group["matcher"] = (*matcher).into();
        }
        ((*event).to_owned(), json!([group]))
    });
    json!({ "hooks": Value::Object(events.collect()) })
}

/// Writes a JSON file, unless it says the same already.
fn put(path: &Path, value: &Value) -> io::Result<()> {
    let text = format!("{value:#}\n");
    if std::fs::read(path).is_ok_and(|now| now == text.as_bytes()) {
        return Ok(());
    }
    write(path, text.as_bytes())
}

/// Points the link at `program`. A session may run a hook meanwhile, so the
/// new link takes the old one's place at once.
fn link(path: &Path, program: &Path) -> io::Result<()> {
    if std::fs::read_link(path).is_ok_and(|now| now == program) {
        return Ok(());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let new = path.with_extension("new");
    let _ = std::fs::remove_file(&new);
    std::os::unix::fs::symlink(program, &new)?;
    std::fs::rename(new, path)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Command, Stdio};

    use super::*;

    /// A `.claude` of its own for each test, with a program next to it.
    struct Home(PathBuf);

    impl Home {
        fn new(name: &str) -> Self {
            let name = format!("coding-agents-claude-{name}-{}", std::process::id());
            let home = std::env::temp_dir().join(name);
            let _ = std::fs::remove_dir_all(&home);
            std::fs::create_dir_all(home.join("with space")).unwrap();
            let home = Self(home);
            std::fs::write(home.program(), "#!/bin/sh\necho \"ran $1\"\n").unwrap();
            let runs = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(home.program(), runs).unwrap();
            home
        }

        fn program(&self) -> PathBuf {
            self.0.join("with space/coding-agents")
        }

        fn claude(&self) -> Claude {
            Claude {
                dir: self.0.join(".claude"),
            }
        }

        fn settings(&self, settings: &Value) {
            write(&self.claude().settings(), settings.to_string().as_bytes()).unwrap();
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn by_hand(command: &str) -> Value {
        json!({ "hooks": { "Stop": [
            { "hooks": [{ "type": "command", "command": "other-thing", "args": ["hook"] }] },
            { "hooks": [{ "type": "command", "command": command, "args": ["hook"] }] },
        ] } })
    }

    /// What a hook prints, run as Claude Code runs it.
    fn run_hook(claude: &Claude) -> String {
        let shell = Command::new("sh")
            .args(["-c", COMMAND])
            .env("CLAUDE_PLUGIN_ROOT", claude.folder())
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(shell.status.success(), "{shell:?}");
        assert!(shell.stderr.is_empty(), "{shell:?}");
        String::from_utf8(shell.stdout).unwrap()
    }

    #[test]
    fn the_folder_comes_once_and_follows_the_program() {
        let home = Home::new("comes");
        let claude = home.claude();
        let connect = || claude.connect(&home.program(), true).unwrap();
        // Also before Claude Code itself is there.
        assert_eq!(connect(), Link::Ours { new: true });
        assert_eq!(connect(), Link::Ours { new: false });
        assert_eq!(run_hook(&claude), "ran hook\n");

        let read = |file: &str| -> Value {
            serde_json::from_slice(&std::fs::read(claude.folder().join(file)).unwrap()).unwrap()
        };
        let manifest = read(".claude-plugin/plugin.json");
        assert_eq!(manifest["name"], NAME);
        let newer = manifest["hooks"].as_str().unwrap();
        assert_eq!(read(newer)["hooks"].as_object().unwrap().len(), 1);
        let known = read("hooks/hooks.json");
        assert_eq!(known["hooks"].as_object().unwrap().len(), EVENTS.len());
        assert_eq!(known["hooks"]["Interrupt"], Value::Null);
        assert_eq!(
            known["hooks"]["PreToolUse"][0]["matcher"],
            "AskUserQuestion"
        );

        // Built anew somewhere else, as Nix does.
        let moved = home.0.join("coding-agents");
        std::fs::rename(home.program(), &moved).unwrap();
        assert_eq!(run_hook(&claude), "", "a missing program is no error");
        claude.connect(&moved, true).unwrap();
        assert_eq!(run_hook(&claude), "ran hook\n");
    }

    #[test]
    fn turned_off_the_folder_goes_and_nothing_else() {
        let home = Home::new("off");
        let claude = home.claude();
        let other = claude.dir.join("skills/other/SKILL.md");
        write(&other, b"mine").unwrap();
        let off = |claude: &Claude| claude.connect(&home.program(), false).unwrap();
        assert_eq!(off(&claude), Link::Off);
        claude.connect(&home.program(), true).unwrap();
        assert_eq!(off(&claude), Link::Off);
        assert!(!claude.folder().exists());
        assert!(other.exists() && home.program().exists());
    }

    #[test]
    fn hooks_written_by_hand_stay_the_only_ones() {
        let home = Home::new("hand");
        let claude = home.claude();
        claude.connect(&home.program(), true).unwrap();
        let program = home.program();
        let program = program.to_str().unwrap();
        let line = json!({ "hooks": { "Stop": [{ "hooks": [
            { "type": "command", "command": format!("\"{program}\" hook") },
        ] }] } });
        for settings in [by_hand(program), line] {
            home.settings(&settings);
            assert_eq!(
                claude.connect(&home.program(), true).unwrap(),
                Link::Theirs(claude.settings()),
                "{settings}"
            );
            assert!(!claude.folder().exists());
        }
    }

    #[test]
    fn hooks_for_another_computer_dont_count() {
        let home = Home::new("elsewhere");
        let claude = home.claude();
        home.settings(&by_hand(
            "/home/you/plugins/coding-agents/bin/coding-agents",
        ));
        let link = claude.connect(&home.program(), true);
        assert_eq!(*link.as_ref().unwrap(), Link::Ours { new: true });
        let lines = claude.lines(&link);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(lines[1].contains("/home/you/plugins"), "{lines:?}");
    }

    #[test]
    fn a_settings_file_nobody_can_write_is_only_read() {
        let home = Home::new("nixos");
        let claude = home.claude();
        let store = home.0.join("store.json");
        std::fs::write(&store, r#"{ "disableAllHooks": true }"#).unwrap();
        std::fs::set_permissions(&store, std::fs::Permissions::from_mode(0o444)).unwrap();
        std::fs::create_dir_all(&claude.dir).unwrap();
        std::os::unix::fs::symlink(&store, claude.settings()).unwrap();
        let link = claude.connect(&home.program(), true);
        assert_eq!(*link.as_ref().unwrap(), Link::Ours { new: true });
        assert!(claude.settings().is_symlink());
        assert!(claude.lines(&link)[1].contains("disableAllHooks"));
    }

    #[test]
    fn a_folder_that_is_a_link_is_left_alone() {
        let home = Home::new("link");
        let claude = home.claude();
        let kept = home.0.join("kept");
        std::fs::create_dir_all(&kept).unwrap();
        std::fs::create_dir_all(claude.dir.join("skills")).unwrap();
        std::os::unix::fs::symlink(&kept, claude.folder()).unwrap();
        for wanted in [true, false] {
            let link = claude.connect(&home.program(), wanted).unwrap();
            assert_eq!(link, Link::Theirs(claude.folder()));
        }
        assert_eq!(std::fs::read_dir(&kept).unwrap().count(), 0);
    }

    #[test]
    fn a_place_nobody_can_write_is_an_error_that_says_where() {
        let home = Home::new("full");
        let claude = home.claude();
        // A file where the folder should be: root can't write there either.
        write(&claude.dir.join("skills"), b"").unwrap();
        let link = claude.connect(&home.program(), true);
        assert!(link.is_err());
        assert!(claude.lines(&link)[0].contains("skills/mochi-coding-agents"));
    }

    #[test]
    fn folders_come_from_the_settings_first() {
        let home = std::env::home_dir().unwrap();
        let dirs = [
            PathBuf::from("~/.claude-work"),
            PathBuf::from("/srv/claude"),
        ];
        let known: Vec<PathBuf> = Claude::all(&dirs).into_iter().map(|one| one.dir).collect();
        assert_eq!(known, [home.join(".claude-work"), "/srv/claude".into()]);
        assert_eq!(short(&known[0]), "~/.claude-work");
        assert_eq!(Claude::all(&[]).len(), 1);
    }
}
