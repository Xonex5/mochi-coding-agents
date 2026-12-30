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
- Claude Code 2.1.335 or newer, the first with the `Interrupt` hook. With an older one, leave `Interrupt` out of the hooks below: a session you stop then shows as working until its next prompt ends.

## Installation

In `~/.config/mochi/plugins.toml`:

```toml
[plugins.coding-agents]
source = "git:github.com/Xonex5/mochi-coding-agents"
```

Add `"coding-agents"` to `modules` in `~/.config/mochi/config.toml`. The settings panel keeps its own copy of `modules` in `~/.config/mochi/changes.toml`, so add it there when that file has one. Then:

```sh
mochi plugins install coding-agents   # builds it
mochi reload
```

## Claude Code's hooks

Merge this into `~/.claude/settings.json`. An event that has hooks already keeps them: add the new entry to its list. Put your home folder in place of `/home/you`: the path is where Mochi installs the plugin.

```json
{
  "hooks": {
    "SessionStart": [{ "hooks": [{"type": "command", "command": "/home/you/.local/share/mochi/plugins/coding-agents/bin/coding-agents", "args": ["hook"], "timeout": 2}] }],
    "UserPromptSubmit": [{ "hooks": [{"type": "command", "command": "/home/you/.local/share/mochi/plugins/coding-agents/bin/coding-agents", "args": ["hook"], "timeout": 2}] }],
    "PreToolUse": [{ "matcher": "AskUserQuestion", "hooks": [{"type": "command", "command": "/home/you/.local/share/mochi/plugins/coding-agents/bin/coding-agents", "args": ["hook"], "timeout": 2}] }],
    "PostToolUse": [{ "hooks": [{"type": "command", "command": "/home/you/.local/share/mochi/plugins/coding-agents/bin/coding-agents", "args": ["hook"], "timeout": 2}] }],
    "PostToolUseFailure": [{ "hooks": [{"type": "command", "command": "/home/you/.local/share/mochi/plugins/coding-agents/bin/coding-agents", "args": ["hook"], "timeout": 2}] }],
    "PermissionRequest": [{ "hooks": [{"type": "command", "command": "/home/you/.local/share/mochi/plugins/coding-agents/bin/coding-agents", "args": ["hook"], "timeout": 2}] }],
    "PermissionDenied": [{ "hooks": [{"type": "command", "command": "/home/you/.local/share/mochi/plugins/coding-agents/bin/coding-agents", "args": ["hook"], "timeout": 2}] }],
    "Notification": [{ "matcher": "permission_prompt|elicitation_dialog|elicitation_url_dialog", "hooks": [{"type": "command", "command": "/home/you/.local/share/mochi/plugins/coding-agents/bin/coding-agents", "args": ["hook"], "timeout": 2}] }],
    "Elicitation": [{ "hooks": [{"type": "command", "command": "/home/you/.local/share/mochi/plugins/coding-agents/bin/coding-agents", "args": ["hook"], "timeout": 2}] }],
    "ElicitationResult": [{ "hooks": [{"type": "command", "command": "/home/you/.local/share/mochi/plugins/coding-agents/bin/coding-agents", "args": ["hook"], "timeout": 2}] }],
    "SubagentStop": [{ "hooks": [{"type": "command", "command": "/home/you/.local/share/mochi/plugins/coding-agents/bin/coding-agents", "args": ["hook"], "timeout": 2}] }],
    "Stop": [{ "hooks": [{"type": "command", "command": "/home/you/.local/share/mochi/plugins/coding-agents/bin/coding-agents", "args": ["hook"], "timeout": 2}] }],
    "StopFailure": [{ "hooks": [{"type": "command", "command": "/home/you/.local/share/mochi/plugins/coding-agents/bin/coding-agents", "args": ["hook"], "timeout": 2}] }],
    "Interrupt": [{ "hooks": [{"type": "command", "command": "/home/you/.local/share/mochi/plugins/coding-agents/bin/coding-agents", "args": ["hook"], "timeout": 2}] }],
    "SessionEnd": [{ "hooks": [{"type": "command", "command": "/home/you/.local/share/mochi/plugins/coding-agents/bin/coding-agents", "args": ["hook"], "timeout": 2}] }]
  }
}
```

Sessions that already run may need a restart to pick the hooks up. Take the hooks out before you delete the plugin: Claude Code reports an error for each one whose program is missing.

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

The hook sends mochid the message `mochi ipc coding-agents report` would, over mochid's socket. That way it starts no second program for each tool call, there is no other socket to leave behind, and mochid already answers at once when the plugin isn't running. The hook prints nothing on stdout, always exits 0, and gives up after half a second in all, so it can't hold up or fail a session. When Mochi isn't running it does nothing. To see why a session doesn't show, run it by hand; it says on stderr what went wrong:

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
```

## Known limits

- Claude Code has no hook for the moment you allow a tool. The session shows as waiting until that tool ends, so a long command you just allowed looks like it still needs you.
- When several tools of one session run at once and one of them needs a permission, another one ending can turn the mark back to working while the question is open.
- While Mochi or the plugin is stopped, the hooks go nowhere. A session that finished meanwhile shows its old state until its next event.
