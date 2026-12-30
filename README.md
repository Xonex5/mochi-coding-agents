# Coding agents

What each Claude Code session is doing, on [Mochi](https://github.com/DavidutzDev/mochi)'s island: working, waiting for you, or done. T3 Code runs Claude Code, so its sessions show too.

Created by [Xonex5](https://github.com/Xonex5), from Mochi's former builtin `agents` module.

## Features

- A bubble with a mark for each session, in the order they started: a robot in a wavy ring while it works, a raised hand while it waits for you, a green check once it's done. Past four sessions, the rest are counted. Resting the pointer on it names them.
- A notice when a session starts waiting for you, which goes once you answer, and one when a session finishes after at least `min_seconds`. Stopping a session yourself gives none.
- A click on the bubble or on a notice opens the list: each session's project folder, its state, and since when. In a git worktree, like the ones T3 Code makes, it's the repository's folder. The cross forgets a session, and Clear done the finished ones.
- A session goes when it closes, and when its process ends in any other way, like a killed terminal.

A click on a session does not focus its window. Mochi's SDK gives a window's title, app and position but not its process, and it can't focus one, so there is no reliable way to do it.

## Requirements

- Mochi 0.5.0 or newer. The last version for Mochi 0.4.8 is commit `23a996f`.
- Claude Code 2.1.157 or newer, from any source: Anthropic's installer, npm, your distribution or nixpkgs. Before 2.1.335 it doesn't say when you stop a session yourself, so that session shows as working until its next prompt ends.

## Installation

In `~/.config/mochi/plugins.toml`:

```toml
[plugins.coding-agents]
source = "git:github.com/Xonex5/mochi-coding-agents"
```

Add `"coding-agents"` to `modules` in `~/.config/mochi/config.toml`. The settings panel keeps its own copy of `modules` in `~/.config/mochi/changes.toml`: when that file has one, turn the plugin on in the panel instead. Then:

```sh
mochi plugins install coding-agents   # builds it
mochi reload
```

There is nothing to set up in Claude Code. The island says once that it's connected, and each session you start from then on shows. In one that already runs, type `/reload-plugins`.

### On NixOS

The same lines work. `mochi plugins install` builds the plugin with Nix when Rust isn't installed. With home-manager, this writes `plugins.toml`:

```nix
programs.mochi.plugins.coding-agents = "git:github.com/Xonex5/mochi-coding-agents";
```

To have Nix build it during the switch, add this repository as a flake input with `flake = false`, and give it as `src`:

```nix
programs.mochi.plugins.coding-agents.src = inputs.mochi-coding-agents;
```

The plugin only reads Claude Code's `settings.json`, so it may be a link into the Nix store. It has to be able to add a folder to `~/.claude/skills`. If home-manager makes `~/.claude/skills` itself a link, set `recursive = true` on it.

### Coming from 0.2

The hooks you pasted into `~/.claude/settings.json` still work, and the plugin adds none while they're there. Take them out and run `mochi ipc coding-agents hooks` to let it handle them.

## Claude Code's hooks

Claude Code tells the plugin what a session does through hooks. At each start, the plugin writes them to `~/.claude/skills/mochi-coding-agents`, a folder Claude Code loads by itself. They run the plugin's program through a link in that folder, which follows it when an update moves it.

```sh
mochi ipc coding-agents hooks   # put them in place again, and say where they are
```

This is the first thing to run when no session shows. It also names hooks in `settings.json` that run a program you don't have, and says when `disableAllHooks` turns every hook off. An organization that manages your Claude Code can block such folders too.

If you use another folder than `~/.claude`, the plugin takes `CLAUDE_CONFIG_DIR` when Mochi's service has it. Otherwise name your folders in `claude_dirs`.

Once you remove the plugin, the hooks do nothing. You can delete `~/.claude/skills/mochi-coding-agents` then.

What each event means:

| Event | The session |
|---|---|
| `SessionStart` | Shows nothing yet. Another session known in the same process goes, like after `/clear` |
| `UserPromptSubmit`, `PostToolUse`, `PostToolUseFailure`, `PermissionDenied`, `ElicitationResult` | works |
| `PreToolUse` for `AskUserQuestion`, `PermissionRequest`, `Elicitation`, `Notification` about a dialog | waits for you |
| `Stop`, `StopFailure` | is done. After a `Stop` with subagents or workflows still running in the background, it works on |
| `Interrupt` | is done, without a notice |
| `SubagentStop`, and tools a subagent uses | Changes nothing, unless the session waited for you because of that subagent |
| `SessionEnd` | goes |

The hook sends mochid the message `mochi ipc coding-agents report` would, over mochid's socket. That way it starts no second program for each tool call, there is no other socket to leave behind, and mochid already answers at once when the plugin isn't running. The hook prints nothing on stdout, always exits 0, and gives up after half a second in all, so it can't hold up or fail a session. When Mochi isn't running it does nothing. To see why a report doesn't arrive, run it by hand in the plugin's folder; it says on stderr what went wrong:

```sh
echo '{"session_id":"test","hook_event_name":"Stop","cwd":"/tmp/test"}' | bin/coding-agents hook
```

## Privacy

The island, `list` and the published state have the project folder's name, the state and the times, nothing else. To tell sessions apart and notice when one dies, the plugin also keeps the session's id, its process id with its start time, and the ids of subagents waiting for you. All of it is in memory and in `sessions.json` in Mochi's runtime directory, which logging out empties.

Claude Code passes hooks the prompt, tool inputs and the transcript's path too. The hook reads past them: it doesn't keep, send or log them.

## Actions

```sh
mochi ipc coding-agents status        # 1 waiting for you, 2 working
mochi ipc coding-agents list          # number, folder, state and time of each
mochi ipc coding-agents show          # open the list on the island
mochi ipc coding-agents clear         # forget the ones that are done
mochi ipc coding-agents clear all     # or all, or one by its number
mochi ipc coding-agents hooks         # check Claude Code's hooks
```

`report <session> <event> [process] [agent] [folder]` is what the hook sends. Another agent with hooks of its own can send it as well:

```sh
mochi ipc coding-agents report "$SESSION" working - - my-project
mochi ipc coding-agents report "$SESSION" done
```

Without a process, the session goes `stale_minutes` after its last news.

## Settings

```toml
[module.coding-agents]
# A notice when a session starts waiting for you: a question, or a permission
# to give.
# waiting_notice = true
# A notice when a session finishes.
# done_notice = true
# Seconds a session must have worked for its end to get a notice, so a quick
# answer doesn't. 0 announces every one.
# min_seconds = 10
# Where the bubble goes: left, center-left, center, center-right or right.
# Moving it in Settings > Bubbles wins over this.
# area = "center-right"
# Minutes without news from a session before it goes, when its process isn't
# known, like in a container. Otherwise it goes when its process ends. 0 keeps
# it.
# stale_minutes = 60
# Give Claude Code its hooks, in ~/.claude/skills/mochi-coding-agents. Off, the
# plugin takes that folder away. Hooks you wrote in Claude Code's settings.json
# yourself win over it.
# hooks = true
# The folders Claude Code keeps its settings in, like ["~/.claude-work"]. Empty
# is $CLAUDE_CONFIG_DIR, or ~/.claude.
# claude_dirs = []
```

## Known limits

- Claude Code has no hook for the moment you allow a tool. The session shows as waiting until that tool ends, so a long command you just allowed looks like it still needs you.
- When several tools of one session run at once and one of them needs a permission, another one ending can turn the mark back to working while the question is open.
- While Mochi or the plugin is stopped, the hooks go nowhere. A session that finished meanwhile shows its old state until its next event.
